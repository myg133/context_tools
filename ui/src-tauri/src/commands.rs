//! Tauri commands exposed to the Svelte frontend.
//!
//! These are thin wrappers over the `context-tools` library:
//! - load / save design YAML
//! - run a turn and return a trace + final response
//! - load an existing trace.json for the Trace view
//!
//! All paths are user-provided (via dialog or text input). API keys
//! pass through from the frontend without ever being logged.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::command;
use tracing;

use context_tools::executor::{HttpExecutor, MockExecutor, ToolExecutor};
use context_tools::llm::{LlmAdapter, OpenAiAdapter};
use context_tools::provider_config::{
    self, default_config_path, load_config, resolve_api_key, resolve_endpoint, to_view,
    ConnectionProbe, EndpointOverrides, ProcessEnv, ProviderConfigView, ProviderDraft,
    ResolvedEndpoint,
};
use context_tools::tool_loop::ToolLoop;
use context_tools::trace::Turn;
use context_tools::usage::UsageSource;
use context_tools::Design;

/// `None` for empty/whitespace — the UI sends `""` for "not set".
fn non_empty(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

/// Resolve endpoint + credential + model for one run.
///
/// Same chain as `ct run`: explicit (UI "this run only" fields) >
/// `~/.ct/config.toml` > `CT_*` environment > built-in default. A
/// broken config file surfaces as a string error, never a panic and
/// never a silent fallback.
fn resolve_for_run(
    provider: Option<&str>,
    base_url: Option<&str>,
    api_key: Option<&str>,
    model: Option<&str>,
) -> Result<ResolvedEndpoint, String> {
    let path = default_config_path();
    let config = load_config(&path).map_err(|e| e.to_string())?;
    resolve_endpoint(
        config.as_ref(),
        Some(&path),
        &EndpointOverrides {
            provider,
            base_url,
            api_key,
            model,
        },
        &ProcessEnv,
    )
    .map_err(|e| e.to_string())
}

/// One saved turn from the frontend, mirroring the Rust Turn type
/// (kept separate so the frontend can send history as JSON without
/// depending on the Rust serde representation).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TurnDto {
    pub user: String,
    pub assistant: String,
}

/// RunConfig as sent from the frontend. Fields mirror the `ct run`
/// CLI args; the UI assembles this and we translate it into a
/// ToolLoop + executor pair.
///
/// `provider` names an entry in `~/.ct/config.toml`; `base_url` /
/// `api_key` / `model` are the "this run only" overrides (an explicit
/// override always outranks the config file). Empty/absent means
/// "resolve from the config file, then the environment".
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunConfig {
    pub design_path: String,
    pub turn: String,
    #[serde(default)]
    pub history: Vec<TurnDto>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub mock: bool,
    #[serde(default)]
    pub mock_responses: HashMap<String, String>,
    #[serde(default = "default_max_steps")]
    pub max_steps: usize,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
}

fn default_max_steps() -> usize {
    8
}
fn default_timeout_ms() -> u64 {
    120_000
}

/// The shape returned to the frontend. `final_response` is what the
/// model said; `trace` is the full per-turn trace JSON ready for the
/// Trace view.
#[derive(Debug, Serialize, Deserialize)]
pub struct RunResult {
    pub final_response: String,
    pub trace: serde_json::Value,
}

/// Load a design YAML from disk and return it as JSON.
#[command]
pub async fn load_design(path: String) -> Result<Design, String> {
    let p = PathBuf::from(&path);
    context_tools::load_design(&p).map_err(|e| format!("load_design failed: {}", e))
}

/// Save a design to disk as YAML. Round-trips through the typed
/// `Design` struct so we get validation for free.
#[command]
pub async fn save_design(path: String, design: Design) -> Result<(), String> {
    let yaml = serde_yml::to_string(&design)
        .map_err(|e| format!("serializing design: {}", e))?;
    std::fs::write(&path, yaml).map_err(|e| format!("writing {}: {}", path, e))
}

/// Run one turn against an LLM. Returns the final response + full trace.
#[command]
pub async fn run_turn(config: RunConfig) -> Result<RunResult, String> {
    let design_path = PathBuf::from(&config.design_path);
    let mut design = context_tools::load_design(&design_path)
        .map_err(|e| format!("loading design: {}", e))?;

    // Endpoint / credential / model: explicit > config file > env >
    // built-in default.
    let resolved = resolve_for_run(
        config.provider.as_deref(),
        config.base_url.as_deref(),
        config.api_key.as_deref(),
        non_empty(&config.model),
    )?;
    if let Some(model) = resolved.model.clone() {
        design.model = model;
    }

    // Translate DTO history into the library's Turn type.
    let history: Vec<Turn> = config
        .history
        .into_iter()
        .map(|t| Turn {
            user: t.user,
            assistant: t.assistant,
        })
        .collect();

    // Adapter — API key is forwarded but never logged.
    let adapter = OpenAiAdapter::new(resolved.base_url.clone(), resolved.api_key.clone())
        .with_timeout(std::time::Duration::from_millis(config.timeout_ms));

    // Executor — Mock or HTTP depending on the config.
    let tool_specs: Vec<_> = design
        .slots
        .iter()
        .filter(|s| s.kind == context_tools::SlotKind::Tools)
        .flat_map(|s| s.tools.clone())
        .collect();

    let result = if config.mock {
        let mut exec = MockExecutor::new();
        for (k, v) in config.mock_responses {
            exec.register(k, v);
        }
        run_with_executor(adapter, exec, &design, &history, &config.turn, config.max_steps, &config.design_path).await?
    } else {
        let exec = HttpExecutor::new(tool_specs)
            .with_timeout(std::time::Duration::from_millis(config.timeout_ms));
        run_with_executor(adapter, exec, &design, &history, &config.turn, config.max_steps, &config.design_path).await?
    };

    let trace_json = serde_json::to_value(&result.trace)
        .map_err(|e| format!("serializing trace: {}", e))?;

    Ok(RunResult {
        final_response: result.final_response,
        trace: trace_json,
    })
}

/// Streaming variant of [`run_turn`]. Same logic but emits
/// [`TraceEvent`]s incrementally via the Tauri [`Channel`] passed as
/// `on_event`. The frontend listens for these to render the synthesis
/// step with a "typewriter" effect — content deltas arrive as they're
/// generated.
///
/// The final `RunResult` carries the same data the non-streaming path
/// produces; the channel only adds incremental updates along the way.
#[command]
pub async fn run_turn_stream(
    config: RunConfig,
    on_event: tauri::ipc::Channel<context_tools::trace::TraceEvent>,
) -> Result<RunResult, String> {
    let design_path = PathBuf::from(&config.design_path);
    let mut design = context_tools::load_design(&design_path)
        .map_err(|e| format!("loading design: {}", e))?;
    let resolved = resolve_for_run(
        config.provider.as_deref(),
        config.base_url.as_deref(),
        config.api_key.as_deref(),
        non_empty(&config.model),
    )?;
    if let Some(model) = resolved.model.clone() {
        design.model = model;
    }
    let history: Vec<Turn> = config
        .history
        .into_iter()
        .map(|t| Turn {
            user: t.user,
            assistant: t.assistant,
        })
        .collect();

    let adapter = OpenAiAdapter::new(resolved.base_url.clone(), resolved.api_key.clone())
        .with_timeout(std::time::Duration::from_millis(config.timeout_ms));

    let result = if config.mock {
        let mut exec = MockExecutor::new();
        for (k, v) in config.mock_responses {
            exec.register(k, v);
        }
        run_with_executor_streaming(
            adapter,
            exec,
            &design,
            &history,
            &config.turn,
            config.max_steps,
            &config.design_path,
            |evt| {
                let _ = on_event.send(evt);
            },
        )
        .await?
    } else {
        let tool_specs: Vec<_> = design
            .slots
            .iter()
            .filter(|s| s.kind == context_tools::SlotKind::Tools)
            .flat_map(|s| s.tools.clone())
            .collect();
        let exec = HttpExecutor::new(tool_specs)
            .with_timeout(std::time::Duration::from_millis(config.timeout_ms));
        run_with_executor_streaming(
            adapter,
            exec,
            &design,
            &history,
            &config.turn,
            config.max_steps,
            &config.design_path,
            |evt| {
                let _ = on_event.send(evt);
            },
        )
        .await?
    };

    let trace_json = serde_json::to_value(&result.trace)
        .map_err(|e| format!("serializing trace: {}", e))?;

    Ok(RunResult {
        final_response: result.final_response,
        trace: trace_json,
    })
}

/// Streaming version of `run_with_executor`. The caller is expected
/// to have already configured the adapter (e.g. set the timeout). We
/// pick the real tokenizer for the resolved model id, attach the
/// auto-save sink if a store is available, and invoke `run_streaming`
/// with the supplied event-forwarding callback.
async fn run_with_executor_streaming<A, E, F>(
    adapter: A,
    executor: E,
    design: &Design,
    history: &[Turn],
    turn: &str,
    max_steps: usize,
    design_path: &str,
    mut on_event: F,
) -> Result<context_tools::LoopResult, String>
where
    A: LlmAdapter,
    E: ToolExecutor,
    F: FnMut(context_tools::trace::TraceEvent) + Send,
{
    let estimator: Box<dyn context_tools::assembler::TokenEstimator + Send + Sync> =
        match std::panic::catch_unwind(|| {
            context_tools::TiktokenEstimator::for_model(&design.model)
        }) {
            Ok(est) => Box::new(est),
            Err(_) => Box::new(context_tools::assembler::CharEstimator),
        };
    let mut driver = ToolLoop::with_estimator(adapter, executor, design.clone(), estimator)
        .with_max_steps(max_steps);

    // Auto-save to ~/.ct/runs.db (best-effort).
    match context_tools::store::Store::open_default() {
        Ok(store) => {
            driver = driver.with_store(store, design_path);
        }
        Err(e) => {
            tracing::warn!(error = %e, "could not open default store; runs will not be persisted");
        }
    }

    driver
        .run_streaming(history, turn, |evt| on_event(evt))
        .await
        .map_err(|e| format!("run failed: {}", e))
}

/// Load an existing trace.json file from disk (for offline viewing).
#[command]
pub async fn load_trace(path: String) -> Result<serde_json::Value, String> {
    let bytes = std::fs::read(&path)
        .map_err(|e| format!("reading trace {}: {}", path, e))?;
    let v: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("parsing trace {}: {}", path, e))?;
    Ok(v)
}

/// List the most recent `limit` runs from the SQLite history store.
/// Returns denormalized records — call [`get_run`] for the full
/// trace JSON.
#[command]
pub async fn list_runs(limit: Option<u32>) -> Result<Vec<context_tools::store::RunRecord>, String> {
    let store = context_tools::store::Store::open_default()
        .map_err(|e| format!("opening store: {}", e))?;
    store
        .list_runs(limit.unwrap_or(20))
        .map_err(|e| format!("list_runs: {}", e))
}

/// Fetch a single run by id and return the full trace JSON parsed
/// back into a value (so the frontend can render it directly).
#[command]
pub async fn get_run(id: i64) -> Result<Option<serde_json::Value>, String> {
    let store = context_tools::store::Store::open_default()
        .map_err(|e| format!("opening store: {}", e))?;
    match store
        .get_run(id)
        .map_err(|e| format!("get_run: {}", e))?
    {
        Some(record) => {
            let v: serde_json::Value = serde_json::from_str(&record.trace_json)
                .map_err(|e| format!("parsing trace_json: {}", e))?;
            Ok(Some(v))
        }
        None => Ok(None),
    }
}

/// Delete a run by id. Used by the future "delete from history"
/// button in the UI.
#[command]
pub async fn delete_run(id: i64) -> Result<bool, String> {
    let store = context_tools::store::Store::open_default()
        .map_err(|e| format!("opening store: {}", e))?;
    store
        .delete_run(id)
        .map_err(|e| format!("delete_run: {}", e))
}

// =============================================================================
// Multi-turn REPL commands (v0.5.0).
// =============================================================================

/// Parameters for [`send_message_stream`]. Mirrors `RunConfig` but
/// adds the conversation id and the user_input as a separate top-level
/// field (it's the new turn, after all).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SendMessageArgs {
    pub conversation_id: i64,
    pub design_path: String,
    pub turn: String,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    #[serde(default)]
    pub model: String,
    pub mock: bool,
    #[serde(default)]
    pub mock_responses: HashMap<String, String>,
    #[serde(default = "default_max_steps")]
    pub max_steps: usize,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
}

/// Send a user message into a multi-turn REPL conversation. The
/// conversation id is the SQLite row id returned by
/// [`create_conversation`] / [`list_conversations`].
///
/// Behaviour:
/// 1. Look up the conversation's design path; persist a user row.
/// 2. Rehydrate the prior turn history from the store.
/// 3. Build the right executor (mock or HTTP) and run the loop with
///    the streaming sink that forwards [`TraceEvent`]s to the Tauri
///    channel.
/// 4. After the loop completes, persist the assistant turn with
///    the full Trace JSON so it can be re-loaded on app restart.
#[command]
pub async fn send_message_stream(
    args: SendMessageArgs,
    on_event: tauri::ipc::Channel<context_tools::trace::TraceEvent>,
) -> Result<RunResult, String> {
    // Load the design.
    let design_path = PathBuf::from(&args.design_path);
    let mut design = context_tools::load_design(&design_path)
        .map_err(|e| format!("loading design: {}", e))?;
    let resolved = resolve_for_run(
        args.provider.as_deref(),
        args.base_url.as_deref(),
        args.api_key.as_deref(),
        non_empty(&args.model),
    )?;
    if let Some(model) = resolved.model.clone() {
        design.model = model;
    }

    // Open the store and the session.
    let store = context_tools::store::Store::open_default()
        .map_err(|e| format!("opening store: {}", e))?;
    let session = context_tools::multi_turn::MultiTurnSession::open(store, args.conversation_id)
        .map_err(|e| format!("opening conversation: {}", e))?
        .ok_or_else(|| format!("conversation {} not found", args.conversation_id))?;

    // Persist the user turn up front (turn_index = current length of
    // history). Use the same logic as the streaming run: pull
    // history → append user → run.
    let user_input = args.turn.clone();
    let history = session
        .load_history()
        .map_err(|e| format!("loading history: {}", e))?;
    let user_index = history.len() as u32;
    session
        .append_user_turn(&user_input, user_index)
        .map_err(|e| format!("persisting user turn: {}", e))?;

    let tool_specs: Vec<_> = design
        .slots
        .iter()
        .filter(|s| s.kind == context_tools::SlotKind::Tools)
        .flat_map(|s| s.tools.clone())
        .collect();

    let adapter = OpenAiAdapter::new(resolved.base_url.clone(), resolved.api_key.clone())
        .with_timeout(std::time::Duration::from_millis(args.timeout_ms));

    let result = if args.mock {
        let mut exec = MockExecutor::new();
        for (k, v) in &args.mock_responses {
            exec.register(k.clone(), v.clone());
        }
        chat_run_loop::<_, _, _>(
            design.clone(), adapter, exec, &history, &user_input, args.max_steps,
            &session, user_index, |evt| { let _ = on_event.send(evt); },
        )
        .await?
    } else {
        let exec = HttpExecutor::new(tool_specs)
            .with_timeout(std::time::Duration::from_millis(args.timeout_ms));
        chat_run_loop::<_, _, _>(
            design.clone(), adapter, exec, &history, &user_input, args.max_steps,
            &session, user_index, |evt| { let _ = on_event.send(evt); },
        )
        .await?
    };

    let trace_json = serde_json::to_value(&result.trace)
        .map_err(|e| format!("serializing trace: {}", e))?;
    Ok(RunResult {
        final_response: result.final_response,
        trace: trace_json,
    })
}

/// Generic helper that runs the streaming loop and persists the
/// assistant turn. Lives here rather than in `multi_turn.rs` so it
/// can hold the borrowed `MultiTurnSession` while the loop runs.
async fn chat_run_loop<A, E, F>(
    design: context_tools::Design,
    adapter: A,
    executor: E,
    history: &[context_tools::trace::Turn],
    user_input: &str,
    max_steps: usize,
    session: &context_tools::multi_turn::MultiTurnSession,
    user_index: u32,
    mut on_event: F,
) -> Result<context_tools::LoopResult, String>
where
    A: LlmAdapter,
    E: ToolExecutor,
    F: FnMut(context_tools::trace::TraceEvent) + Send,
{
    let estimator: Box<dyn context_tools::assembler::TokenEstimator + Send + Sync> =
        match std::panic::catch_unwind(|| {
            context_tools::TiktokenEstimator::for_model(&design.model)
        }) {
            Ok(est) => Box::new(est),
            Err(_) => Box::new(context_tools::assembler::CharEstimator),
        };
    let driver = ToolLoop::with_estimator(adapter, executor, design, estimator)
        .with_max_steps(max_steps);

    // Capture the trace JSON from the Complete event so we can
    // persist the assistant turn after the loop.
    let mut trace_json_capture: Option<String> = None;
    let result = driver
        .run_streaming(history, user_input, |evt| {
            if let context_tools::trace::TraceEvent::Complete { trace, .. } = &evt {
                if let Ok(s) = serde_json::to_string(trace) {
                    trace_json_capture = Some(s);
                }
            }
            on_event(evt);
        })
        .await
        .map_err(|e| format!("chat run failed: {}", e))?;

    // Persist the assistant turn (turn_index = user_index + 1).
    if let Some(trace_json) = trace_json_capture {
        let _ = session.store().append_assistant_turn(
            session.conversation_id(),
            &result.final_response,
            user_index,
            &trace_json,
        );
    }

    Ok(result)
}

/// List conversations for a given design, most-recently-updated
/// first.
#[command]
pub async fn list_conversations(
    design_path: String,
    limit: Option<u32>,
) -> Result<Vec<context_tools::store::ConversationSummary>, String> {
    let store = context_tools::store::Store::open_default()
        .map_err(|e| format!("opening store: {}", e))?;
    store
        .list_conversations(&design_path, limit.unwrap_or(50))
        .map_err(|e| format!("list_conversations: {}", e))
}

/// Create a new conversation row and return its id. The frontend
/// immediately adds it to its sidebar list.
#[command]
pub async fn create_conversation(
    design_path: String,
    title: String,
    model: String,
) -> Result<i64, String> {
    let store = context_tools::store::Store::open_default()
        .map_err(|e| format!("opening store: {}", e))?;
    store
        .create_conversation(&design_path, &title, &model)
        .map_err(|e| format!("create_conversation: {}", e))
}

/// Delete a conversation (and all its turns via `ON DELETE CASCADE`).
#[command]
pub async fn delete_conversation(id: i64) -> Result<bool, String> {
    let store = context_tools::store::Store::open_default()
        .map_err(|e| format!("opening store: {}", e))?;
    store
        .delete_conversation(id)
        .map_err(|e| format!("delete_conversation: {}", e))
}

/// Load all turns in a conversation in display order. The frontend
/// uses this to populate the chat thread when switching
/// conversations.
#[command]
pub async fn get_conversation_turns(
    id: i64,
) -> Result<Vec<context_tools::store::TurnRecord>, String> {
    let store = context_tools::store::Store::open_default()
        .map_err(|e| format!("opening store: {}", e))?;
    store
        .get_turns(id)
        .map_err(|e| format!("get_turns: {}", e))
}

/// Rename an existing conversation.
#[command]
pub async fn rename_conversation(id: i64, title: String) -> Result<bool, String> {
    let store = context_tools::store::Store::open_default()
        .map_err(|e| format!("opening store: {}", e))?;
    store
        .rename_conversation(id, &title)
        .map_err(|e| format!("rename_conversation: {}", e))
}

// =============================================================================
// Token usage commands.
//
// Token metrics only — no monetary value is read, stored or shown.
// =============================================================================

/// Global token totals across every source (this tool's own runs and
/// imported external agent logs).
#[command]
pub async fn usage_totals() -> Result<context_tools::usage::TokenTotals, String> {
    let store = context_tools::store::Store::open_default()
        .map_err(|e| format!("opening store: {}", e))?;
    store.usage_totals().map_err(|e| format!("usage_totals: {}", e))
}

/// Per-session token usage, aggregated in SQL.
#[command]
pub async fn usage_sessions(
    limit: Option<u32>,
) -> Result<Vec<context_tools::usage::SessionUsage>, String> {
    let store = context_tools::store::Store::open_default()
        .map_err(|e| format!("opening store: {}", e))?;
    store
        .usage_sessions(limit)
        .map_err(|e| format!("usage_sessions: {}", e))
}

/// Token usage broken down by day, model or agent.
///
/// `dimension` is one of `day`, `model`, `agent`.
#[command]
pub async fn usage_by_dimension(
    dimension: String,
) -> Result<Vec<context_tools::usage::DimensionUsage>, String> {
    let dim = match dimension.as_str() {
        "day" => context_tools::usage::UsageDimension::Day,
        "model" => context_tools::usage::UsageDimension::Model,
        "agent" => context_tools::usage::UsageDimension::Agent,
        other => return Err(format!("unknown usage dimension: {other}")),
    };
    let store = context_tools::store::Store::open_default()
        .map_err(|e| format!("opening store: {}", e))?;
    store
        .usage_by_dimension(dim)
        .map_err(|e| format!("usage_by_dimension: {}", e))
}

/// Import token usage from an external agent runtime.
///
/// The source is opened **read-only**; nothing is written to it. The
/// import is idempotent — importing the same source twice does not
/// duplicate rows.
#[command]
pub async fn usage_import(
    source: Option<String>,
) -> Result<context_tools::usage::ImportStats, String> {
    let path = match source {
        Some(p) if !p.trim().is_empty() => std::path::PathBuf::from(p),
        _ => context_tools::usage::MCodeRuntimeDb::default_path(),
    };
    let adapter = context_tools::usage::MCodeRuntimeDb::new(path);
    let records = adapter
        .scan()
        .map_err(|e| format!("scanning source: {}", e))?;
    let sessions = adapter
        .sessions()
        .map_err(|e| format!("scanning source sessions: {}", e))?;

    let store = context_tools::store::Store::open_default()
        .map_err(|e| format!("opening store: {}", e))?;
    let mut stats = store
        .save_usage_records(&records)
        .map_err(|e| format!("saving usage records: {}", e))?;
    stats.sessions = store
        .save_usage_sessions(&sessions)
        .map_err(|e| format!("saving session records: {}", e))?;
    Ok(stats)
}

// =============================================================================
// Compare-mode command (v0.6.0).
// =============================================================================

/// One side of a comparison. Carries everything `run_compare`
/// needs to run one arm in parallel with the other.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct CompareArmConfig {
    pub design_path: String,
    pub model: String,
    pub mock: bool,
    #[serde(default)]
    pub mock_responses: HashMap<String, String>,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct RunCompareArgs {
    pub left: CompareArmConfig,
    pub right: CompareArmConfig,
    pub turn: String,
    pub history: Vec<TurnDto>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    #[serde(default = "default_max_steps")]
    pub max_steps: usize,
}

/// Compare two configurations against the same user input. Runs
/// them in parallel and streams [`CompareEvent`] updates via the
/// Tauri [`Channel`], each event tagged with `left` or `right` so
/// the UI knows which arm produced it. The terminal event carries
/// both final traces so the side-by-side summary can be rendered
/// without further round-trips.
#[command]
pub async fn run_compare_stream(
    args: RunCompareArgs,
    on_event: tauri::ipc::Channel<context_tools::trace::CompareEvent>,
) -> Result<(), String> {
    // Resolve the shared endpoint once; each arm may still pin its own
    // model (`left.model` / `right.model`), which the chain treats as
    // an explicit override.
    let resolved = resolve_for_run(
        args.provider.as_deref(),
        args.base_url.as_deref(),
        args.api_key.as_deref(),
        None,
    )?;

    // Resolve the two designs.
    let left_design = {
        let p = PathBuf::from(&args.left.design_path);
        let mut d = context_tools::load_design(&p)
            .map_err(|e| format!("loading left design {}: {}", args.left.design_path, e))?;
        if let Some(model) = non_empty(&args.left.model) {
            d.model = model.to_string();
        } else if let Some(model) = resolved.model.clone() {
            d.model = model;
        }
        d
    };
    let right_design = {
        let p = PathBuf::from(&args.right.design_path);
        let mut d = context_tools::load_design(&p)
            .map_err(|e| format!("loading right design {}: {}", args.right.design_path, e))?;
        if let Some(model) = non_empty(&args.right.model) {
            d.model = model.to_string();
        } else if let Some(model) = resolved.model.clone() {
            d.model = model;
        }
        d
    };

    // Translate DTO history into Vec<Turn>.
    let history: Vec<Turn> = args
        .history
        .into_iter()
        .map(|t| Turn {
            user: t.user,
            assistant: t.assistant,
        })
        .collect();

    let user_input = args.turn.clone();

    // Build adapters + executors for both arms. Because `ToolExecutor`
    // is not dyn-compatible (uses Rust's stable `async fn`), we unify
    // Mock + Http into a single concrete `CompareExecutor` enum that
    // implements the trait once.
    let left_adapter = OpenAiAdapter::new(resolved.base_url.clone(), resolved.api_key.clone())
        .with_timeout(std::time::Duration::from_millis(args.left.timeout_ms));
    let left_exec = build_compare_executor(&left_design, &args.left);

    let right_adapter = OpenAiAdapter::new(resolved.base_url.clone(), resolved.api_key.clone())
        .with_timeout(std::time::Duration::from_millis(args.right.timeout_ms));
    let right_exec = build_compare_executor(&right_design, &args.right);

    let left_spec = context_tools::compare::CompareArmSpec {
        design: left_design,
        adapter: left_adapter,
        executor: left_exec,
        history: history.clone(),
        user_input: user_input.clone(),
        max_steps: args.max_steps,
    };
    let right_spec = context_tools::compare::CompareArmSpec {
        design: right_design,
        adapter: right_adapter,
        executor: right_exec,
        history,
        user_input,
        max_steps: args.max_steps,
    };

    context_tools::compare::run_compare(left_spec, right_spec, move |evt| {
        let _ = on_event.send(evt);
    })
    .await
    .map_err(|e| format!("run_compare failed: {}", e))
}

/// Tiny helper to keep `run_turn` readable.
async fn run_with_executor<A: LlmAdapter, E: ToolExecutor>(
    adapter: A,
    executor: E,
    design: &Design,
    history: &[Turn],
    turn: &str,
    max_steps: usize,
    design_path: &str,
) -> Result<context_tools::LoopResult, String> {
    // Real tokenizer picked from the resolved model id. Trace token
    // counts will match what the LLM provider charges for.
    let estimator: Box<dyn context_tools::assembler::TokenEstimator + Send + Sync> =
        match std::panic::catch_unwind(|| {
            context_tools::TiktokenEstimator::for_model(&design.model)
        }) {
            Ok(est) => Box::new(est),
            Err(_) => Box::new(context_tools::assembler::CharEstimator),
        };

    let mut driver = ToolLoop::with_estimator(adapter, executor, design.clone(), estimator)
        .with_max_steps(max_steps);

    // Auto-save to ~/.ct/runs.db (best-effort).
    match context_tools::store::Store::open_default() {
        Ok(store) => {
            driver = driver.with_store(store, design_path);
        }
        Err(e) => {
            tracing::warn!(error = %e, "could not open default store; runs will not be persisted");
        }
    }

    driver
        .run(history, turn)
        .await
        .map_err(|e| format!("run failed: {}", e))
}

/// Concrete `ToolExecutor` that wraps either a `MockExecutor` or an
/// `HttpExecutor`. We can't Box<dyn ToolExecutor> directly because
/// the trait uses Rust's stable `async fn` (not `async_trait`), which
/// is not dyn-compatible. The enum lets us carry the same trait
/// surface across both variants without resorting to `async_trait`.
enum CompareExecutor {
    Mock(MockExecutor),
    Http(HttpExecutor),
}

impl context_tools::executor::ToolExecutor for CompareExecutor {
    fn name(&self) -> &str {
        match self {
            CompareExecutor::Mock(m) => m.name(),
            CompareExecutor::Http(h) => h.name(),
        }
    }
    async fn execute(
        &self,
        invocation: &context_tools::executor::ToolInvocation,
    ) -> anyhow::Result<context_tools::executor::ToolResult> {
        match self {
            CompareExecutor::Mock(m) => m.execute(invocation).await,
            CompareExecutor::Http(h) => h.execute(invocation).await,
        }
    }
}

fn build_compare_executor(
    design: &context_tools::Design,
    cfg: &CompareArmConfig,
) -> CompareExecutor {
    if cfg.mock {
        let mut exec = MockExecutor::new();
        for (k, v) in cfg.mock_responses.clone() {
            exec.register(k, v);
        }
        CompareExecutor::Mock(exec)
    } else {
        let tool_specs: Vec<_> = design
            .slots
            .iter()
            .filter(|s| s.kind == context_tools::SlotKind::Tools)
            .flat_map(|s| s.tools.clone())
            .collect();
        CompareExecutor::Http(
            HttpExecutor::new(tool_specs)
                .with_timeout(std::time::Duration::from_millis(cfg.timeout_ms)),
        )
    }
}

// =============================================================================
// Provider configuration commands (REQ-003).
//
// The UI never receives a key value: `load_provider_config` returns
// `ProviderView`, which carries a mask at most. Saves merge by name, so
// an untouched key field is carried over verbatim.
// =============================================================================

/// Read `~/.ct/config.toml` for the Providers page.
///
/// A missing file is not an error (`exists: false`); a broken file is
/// (`Err` with the path and, for syntax errors, the line). Keys are
/// returned masked only.
#[command]
pub async fn load_provider_config() -> Result<ProviderConfigView, String> {
    let path = default_config_path();
    let config = load_config(&path).map_err(|e| e.to_string())?;
    Ok(to_view(config.as_ref(), &path))
}

/// Payload of [`save_provider_config`].
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ConfigSaveRequest {
    #[serde(default)]
    pub default_provider: Option<String>,
    pub providers: Vec<ProviderDraft>,
}

/// Validate and atomically write `~/.ct/config.toml`, returning the
/// refreshed view. Validation failing means nothing is written.
#[command]
pub async fn save_provider_config(
    request: ConfigSaveRequest,
) -> Result<ProviderConfigView, String> {
    let path = default_config_path();
    let existing = load_config(&path).map_err(|e| e.to_string())?;
    let merged = provider_config::apply_drafts(
        existing.as_ref(),
        request.default_provider,
        &request.providers,
    );
    provider_config::save_config(&path, &merged).map_err(|e| e.to_string())?;
    Ok(to_view(Some(&merged), &path))
}

/// Payload of [`test_provider_connection`]: the unsaved draft, so a
/// provider can be tried before it is stored.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct TestConnectionRequest {
    pub provider: ProviderDraft,
    #[serde(default = "default_probe_timeout_ms")]
    pub timeout_ms: u64,
}

fn default_probe_timeout_ms() -> u64 {
    10_000
}

/// Probe `GET {base_url}/models` for a provider draft.
///
/// A 404 is reported as `endpoint_unavailable` ("cannot verify via
/// /models"), explicitly **not** as a configuration error — some
/// OpenAI-compatible servers do not implement `/models`.
#[command]
pub async fn test_provider_connection(
    request: TestConnectionRequest,
) -> Result<ConnectionProbe, String> {
    let path = default_config_path();
    let existing = load_config(&path).map_err(|e| e.to_string())?;
    let merged = provider_config::apply_drafts(
        existing.as_ref(),
        None,
        std::slice::from_ref(&request.provider),
    );
    let provider = merged
        .providers
        .first()
        .ok_or_else(|| "no provider supplied".to_string())?;

    // Resolve the key exactly like a run would (env refs included).
    let api_key = resolve_api_key(provider, &ProcessEnv).map_err(|e| e.to_string())?;

    Ok(provider_config::probe_connection(
        &provider.base_url,
        api_key.as_deref(),
        std::time::Duration::from_millis(request.timeout_ms),
    )
    .await)
}