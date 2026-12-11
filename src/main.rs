//! `ct` — Context Tools CLI.
//!
//! Commands:
//! - `ct validate <file>` — load + structurally validate a design
//! - `ct trace --design <file> --turn "..."` — assemble one turn, dump JSON trace (no LLM call)
//! - `ct run --design <file> --turn "..."` — run a turn against a real (or mock) LLM + tools
//! - `ct usage import|sessions|summary` — import external agent token
//!   usage and query the normalized usage table (token metrics only)
//!
//! The trace JSON includes a `steps[]` array (when produced via `run`)
//! recording each model call and tool execution.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

use context_tools::executor::{HttpExecutor, MockExecutor, ToolExecutor};
use context_tools::llm::{LlmAdapter, OpenAiAdapter};
use context_tools::provider_config::{
    default_config_path, load_config, resolve_endpoint, resolve_model, to_view, EndpointOverrides,
    ProcessEnv,
};
use context_tools::tool_loop::ToolLoop;
use context_tools::usage::{MCodeRuntimeDb, UsageSource};
use context_tools::{load_design, SlotKind, Store};

#[derive(Parser, Debug)]
#[command(
    name = "ct",
    version,
    about = "Context Tools — prompt/context runtime debugger",
    long_about = None
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Load and structurally validate a design YAML file.
    Validate {
        file: PathBuf,
    },

    /// Assemble a turn from a design + user input, output a JSON trace.
    /// Pure local logic — no LLM call, no tool execution.
    Trace {
        #[arg(long)]
        design: PathBuf,
        #[arg(long)]
        turn: String,
        #[arg(long)]
        history: Option<String>,
        #[arg(long)]
        tools: Option<String>,
        /// Provider name from ~/.ct/config.toml (picks the model /
        /// default model this trace is assembled for).
        #[arg(long)]
        provider: Option<String>,
        /// Model id override. Fallback order: this flag, the provider's
        /// `default_model`, its `models[0]`, env `CT_MODEL`, then the
        /// design's `model:` field.
        #[arg(long)]
        model: Option<String>,
        #[arg(long, default_value_t = true)]
        pretty: bool,
    },

    /// Run a single turn against an LLM, with tool execution.
    /// Prints the final assistant response to stdout and a JSON trace
    /// (with steps[]) to stderr — so piping `--out -` gives just text.
    Run {
        #[arg(long)]
        design: PathBuf,
        #[arg(long)]
        turn: String,
        /// Past turns as JSON: `[{"user":"...","assistant":"..."}, ...]`.
        #[arg(long)]
        history: Option<String>,
        /// Provider name from ~/.ct/config.toml. Defaults to the
        /// file's `default_provider`, then to its first provider.
        #[arg(long)]
        provider: Option<String>,
        /// LLM endpoint. Fallback order: this flag, the config file,
        /// env CT_BASE_URL, then `http://localhost:11434/v1` (Ollama).
        #[arg(long)]
        base_url: Option<String>,
        /// LLM API key. Fallback order: this flag, the config file,
        /// env CT_API_KEY. NEVER logged.
        #[arg(long)]
        api_key: Option<String>,
        /// Model id sent in the request body. Fallback order: this
        /// flag, the provider's `default_model`, its `models[0]`,
        /// env CT_MODEL, then the design's `model:` field.
        #[arg(long)]
        model: Option<String>,
        /// Use MockExecutor (canned tool responses) instead of HTTP.
        /// `--mock-responses <file>` points at a JSON object
        /// `{"tool-name": "response text", ...}`. Without it, an empty
        /// mock is used (every tool call fails — useful only with
        /// no-tool designs).
        #[arg(long)]
        mock: bool,
        /// Canned tool responses JSON. Only meaningful with --mock.
        #[arg(long)]
        mock_responses: Option<String>,
        /// Max tool-loop steps before bailing (default 8).
        #[arg(long, default_value_t = 8)]
        max_steps: usize,
        /// Per-LLM-call HTTP timeout in milliseconds (default 120000).
        #[arg(long, default_value_t = 120_000)]
        timeout_ms: u64,
        /// Write the full trace JSON here (instead of stderr).
        #[arg(long)]
        out: Option<PathBuf>,
    },

    /// Import external agent token usage and query the normalized
    /// usage table. Token metrics only.
    Usage {
        #[command(subcommand)]
        command: UsageCommand,
    },

    /// Inspect the shared provider configuration (~/.ct/config.toml).
    /// Secrets are never printed — only whether a key is configured.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
}

/// Sub-commands of `ct config`.
#[derive(Subcommand, Debug)]
enum ConfigCommand {
    /// Show the config file, its providers, and what a run would
    /// resolve to (key values are never displayed).
    Show {
        /// Resolve as if this provider had been selected.
        #[arg(long)]
        provider: Option<String>,
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },

    /// Print the config file path only.
    Path,
}

/// Sub-commands of `ct usage`.
#[derive(Subcommand, Debug)]
enum UsageCommand {
    /// Import token usage from an external agent runtime.
    ///
    /// The source is opened **read-only**; nothing is written to it.
    /// Importing the same source twice does not duplicate rows.
    Import {
        /// Source database. Defaults to MCode's runtime database
        /// (~/.minimax/v2/sqlite/runtime-state.sqlite).
        #[arg(long)]
        source: Option<PathBuf>,
        /// Usage database. Defaults to ~/.ct/runs.db.
        #[arg(long)]
        db: Option<PathBuf>,
    },

    /// Show the token usage of every session.
    Sessions {
        /// Usage database. Defaults to ~/.ct/runs.db.
        #[arg(long)]
        db: Option<PathBuf>,
        /// Only show the first N sessions.
        #[arg(long)]
        limit: Option<u32>,
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },

    /// Show the global token totals.
    Summary {
        /// Usage database. Defaults to ~/.ct/runs.db.
        #[arg(long)]
        db: Option<PathBuf>,
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let cli = Cli::parse();

    match cli.command {
        Command::Validate { file } => cmd_validate(&file),
        Command::Trace {
            design,
            turn,
            history,
            tools,
            provider,
            model,
            pretty,
        } => cmd_trace(
            &design,
            &turn,
            history.as_deref(),
            tools.as_deref(),
            provider.as_deref(),
            model.as_deref(),
            pretty,
        ),
        Command::Run {
            design,
            turn,
            history,
            provider,
            base_url,
            api_key,
            model,
            mock,
            mock_responses,
            max_steps,
            timeout_ms,
            out,
        } => {
            cmd_run(
                RunArgs {
                    design: &design,
                    turn: &turn,
                    history: history.as_deref(),
                    provider: provider.as_deref(),
                    base_url: base_url.as_deref(),
                    api_key: api_key.as_deref(),
                    model: model.as_deref(),
                    mock,
                    mock_responses: mock_responses.as_deref(),
                    max_steps,
                    timeout_ms,
                    out: out.as_deref(),
                },
            )
            .await
        }
        Command::Usage { command } => cmd_usage(command),
        Command::Config { command } => cmd_config(command),
    }
}

/// Dispatch the `ct usage` sub-commands.
fn cmd_usage(command: UsageCommand) -> Result<()> {
    match command {
        UsageCommand::Import { source, db } => cmd_usage_import(source.as_ref(), db.as_ref()),
        UsageCommand::Sessions { db, limit, json } => {
            cmd_usage_sessions(db.as_ref(), limit, json)
        }
        UsageCommand::Summary { db, json } => cmd_usage_summary(db.as_ref(), json),
    }
}

/// Resolve the usage database path (default: ~/.ct/runs.db).
fn usage_db_path(db: Option<&PathBuf>) -> PathBuf {
    db.cloned()
        .unwrap_or_else(context_tools::store::default_db_path)
}

/// Format a cache hit ratio. An unknown ratio (empty prompt) shows as
/// an em dash, never as 0%.
fn format_ratio(ratio: Option<f64>) -> String {
    match ratio {
        Some(r) => format!("{:.1}%", r * 100.0),
        None => "—".to_string(),
    }
}

/// `ct usage import` — import an external runtime's token usage.
fn cmd_usage_import(source: Option<&PathBuf>, db: Option<&PathBuf>) -> Result<()> {
    let source_path = source
        .cloned()
        .unwrap_or_else(MCodeRuntimeDb::default_path);
    let db_path = usage_db_path(db);

    let adapter = MCodeRuntimeDb::new(source_path.clone());
    let source_rows = adapter.source_row_count()?;
    let records = adapter.scan()?;
    let sessions = adapter.sessions()?;

    let store = Store::open(&db_path).context("opening usage database")?;
    let stats = store.save_usage_records(&records)?;
    let session_rows = store.save_usage_sessions(&sessions)?;

    println!("→ imported from {}", source_path.display());
    println!("  source rows      : {}", source_rows);
    println!("  scanned records  : {}", stats.scanned);
    println!("  inserted records : {}", stats.inserted);
    println!("  already present  : {}", stats.skipped);
    println!("  session rows     : {}", session_rows);
    println!("  usage db         : {}", db_path.display());
    Ok(())
}

/// `ct usage sessions` — per-session token usage.
fn cmd_usage_sessions(db: Option<&PathBuf>, limit: Option<u32>, json: bool) -> Result<()> {
    let db_path = usage_db_path(db);
    let store = Store::open(&db_path).context("opening usage database")?;
    let sessions = store.usage_sessions(limit)?;

    if json {
        println!("{}", serde_json::to_string_pretty(&sessions)?);
        return Ok(());
    }

    println!(
        "{:<26} {:<14} {:>6} {:>14} {:>14} {:>9}",
        "session", "source", "calls", "prompt tok", "total tok", "cache hit"
    );
    println!("{}", "-".repeat(88));
    for s in &sessions {
        let id: String = s.session_id.chars().take(26).collect();
        println!(
            "{:<26} {:<14} {:>6} {:>14} {:>14} {:>9}",
            id,
            s.source,
            s.llm_calls,
            s.prompt_tokens,
            s.total_tokens,
            format_ratio(s.cache_hit_ratio)
        );
    }
    println!();
    println!("  {} session(s)", sessions.len());
    Ok(())
}

/// `ct usage summary` — global token totals.
fn cmd_usage_summary(db: Option<&PathBuf>, json: bool) -> Result<()> {
    let db_path = usage_db_path(db);
    let store = Store::open(&db_path).context("opening usage database")?;
    let totals = store.usage_totals()?;

    if json {
        println!("{}", serde_json::to_string_pretty(&totals)?);
        return Ok(());
    }

    println!("token totals");
    println!("  llm calls         : {}", totals.llm_calls);
    println!("  input tokens      : {}", totals.input_tokens);
    println!("  output tokens     : {}", totals.output_tokens);
    println!("  reasoning tokens  : {}", totals.reasoning_tokens);
    println!("  cache read tokens : {}", totals.cache_read_tokens);
    println!("  cache write tokens: {}", totals.cache_write_tokens);
    println!("  prompt tokens     : {}", totals.prompt_tokens);
    println!("  total tokens      : {}", totals.total_tokens);
    println!("  cache hit ratio   : {}", format_ratio(totals.cache_hit_ratio));
    Ok(())
}

/// Dispatch the `ct config` sub-commands.
fn cmd_config(command: ConfigCommand) -> Result<()> {
    match command {
        ConfigCommand::Path => {
            println!("{}", default_config_path().display());
            Ok(())
        }
        ConfigCommand::Show { provider, json } => cmd_config_show(provider.as_deref(), json),
    }
}

/// `ct config show` — explicit evidence of whether the config file was
/// loaded and what a run would use. Never prints a key value.
fn cmd_config_show(provider: Option<&str>, json: bool) -> Result<()> {
    let path = default_config_path();
    let config = load_config(&path)?;
    let view = to_view(config.as_ref(), &path);

    // A bad credential reference (unset `api_key_env`) is reported
    // inline instead of aborting — this command is a diagnostic.
    let resolved = resolve_endpoint(
        config.as_ref(),
        Some(&path),
        &EndpointOverrides {
            provider,
            ..Default::default()
        },
        &ProcessEnv,
    );

    if json {
        let payload = serde_json::json!({
            "path": view.path,
            "exists": view.exists,
            "default_provider": view.default_provider,
            "providers": view.providers,
            "selected": resolved.as_ref().ok().map(|r| serde_json::json!({
                "provider": r.provider,
                "base_url": r.base_url,
                "model": r.model,
                "api_key": r.key_presence(),
            })),
            "error": resolved.as_ref().err().map(|e| e.to_string()),
        });
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }

    println!("config file : {}", view.path);
    println!(
        "status      : {}",
        if view.exists {
            format!("loaded ({} provider(s))", view.providers.len())
        } else {
            "not found — using built-in defaults".to_string()
        }
    );
    println!(
        "default     : {}",
        view.default_provider.as_deref().unwrap_or("<first provider>")
    );
    if view.providers.is_empty() {
        println!("providers   : <none>");
    } else {
        println!("providers   :");
        for p in &view.providers {
            let key = match p.key_mode.as_str() {
                "plain" => format!(
                    "plain ({})",
                    p.api_key_masked.as_deref().unwrap_or("••••")
                ),
                "env" => format!("env {}", p.api_key_env.as_deref().unwrap_or("?")),
                "conflict" => "conflict (api_key + api_key_env)".to_string(),
                _ => "none".to_string(),
            };
            println!(
                "  - {:<12} {:<32} models={}  key={}",
                p.name,
                p.base_url,
                p.models.len(),
                key
            );
        }
    }

    println!("--- resolved for this run ---");
    match resolved {
        Ok(r) => {
            println!("provider    : {}", r.provider.as_deref().unwrap_or("<none>"));
            println!("base_url    : {}", r.base_url);
            println!("api key     : {}", r.key_presence());
            println!(
                "model       : {}",
                r.model.as_deref().unwrap_or("<design YAML>")
            );
        }
        Err(e) => println!("error       : {}", e),
    }
    Ok(())
}

fn cmd_validate(file: &PathBuf) -> Result<()> {
    let design = load_design(file)?;

    println!("✓ loaded {}", design.name);
    println!("  model           : {}", design.model);
    println!("  context_window  : {} tokens", design.context_window);
    println!("  slots           : {}", design.slots.len());
    println!();

    println!(
        "  {:<14} {:<10} {:>8}  {:<14} {}",
        "id", "kind", "budget", "position", "strategy"
    );
    println!("  {}", "-".repeat(72));
    for slot in &design.slots {
        let kind = match slot.kind {
            SlotKind::Rules => "rules",
            SlotKind::Skills => "skills",
            SlotKind::Tools => "tools",
            SlotKind::HttpApi => "http-api",
            SlotKind::History => "history",
            SlotKind::User => "user",
        };
        let position = format!("{:?}", slot.position).to_lowercase();
        let strategy = slot
            .strategy
            .as_ref()
            .map(|s| format!("{:?}", s).to_lowercase())
            .unwrap_or_else(|| "-".to_string());

        println!(
            "  {:<14} {:<10} {:>8}  {:<14} {}",
            slot.id, kind, slot.budget, position, strategy
        );
    }

    println!();
    let tool_count: usize = design
        .slots
        .iter()
        .filter(|s| s.kind == SlotKind::Tools)
        .map(|s| s.tools.len())
        .sum();
    if tool_count > 0 {
        println!("  total bound tools: {}", tool_count);
    }
    let http_api_count = design
        .slots
        .iter()
        .filter(|s| s.kind == SlotKind::HttpApi)
        .count();
    if http_api_count > 0 {
        println!("  http-api slots   : {}", http_api_count);
    }

    Ok(())
}

fn cmd_trace(
    design_path: &PathBuf,
    user_input: &str,
    history_json: Option<&str>,
    tools_json: Option<&str>,
    provider: Option<&str>,
    model: Option<&str>,
    pretty: bool,
) -> Result<()> {
    use context_tools::assembler::assemble;
    use context_tools::trace::Turn;

    let design = load_design(design_path)?;

    // Same model chain as `ct run` (config file and providers are
    // shared), but the endpoint is irrelevant here: a trace is pure
    // local assembly, so no credential is ever resolved.
    let config_path = default_config_path();
    let config = load_config(&config_path)?;
    let resolved_model = resolve_model(
        config.as_ref(),
        Some(&config_path),
        provider,
        model,
        &ProcessEnv,
    )?;
    let mut design = design;
    if let Some(m) = resolved_model {
        design.model = m;
    }

    let history: Vec<Turn> = match history_json {
        Some(s) => serde_json::from_str(s)
            .map_err(|e| anyhow::anyhow!("parsing --history JSON: {}", e))?,
        None => Vec::new(),
    };

    let tool_outputs: HashMap<String, String> = match tools_json {
        Some(s) => serde_json::from_str(s)
            .map_err(|e| anyhow::anyhow!("parsing --tools JSON: {}", e))?,
        None => HashMap::new(),
    };

    // Pick a real tokenizer based on the design's model id. Falls
    // back to the rough `chars / 3` heuristic if tiktoken can't
    // initialize (very rare — would mean a corrupted install).
    let estimator: Box<dyn context_tools::assembler::TokenEstimator + Send + Sync> =
        match std::panic::catch_unwind(|| {
            context_tools::TiktokenEstimator::for_model(&design.model)
        }) {
            Ok(est) => Box::new(est),
            Err(_) => Box::new(context_tools::assembler::CharEstimator),
        };

    let trace = assemble(&design, &history, user_input, &tool_outputs, estimator.as_ref());

    let json = if pretty {
        serde_json::to_string_pretty(&trace)?
    } else {
        serde_json::to_string(&trace)?
    };
    println!("{}", json);

    eprintln!(
        "→ assembled {} slots, {} / {} tokens ({:.1}%), {} warning(s)",
        trace.slots.len(),
        trace.total_tokens,
        trace.context_window,
        trace.utilization * 100.0,
        trace.warnings.len(),
    );

    Ok(())
}

struct RunArgs<'a> {
    design: &'a PathBuf,
    turn: &'a str,
    history: Option<&'a str>,
    provider: Option<&'a str>,
    base_url: Option<&'a str>,
    api_key: Option<&'a str>,
    model: Option<&'a str>,
    mock: bool,
    mock_responses: Option<&'a str>,
    max_steps: usize,
    timeout_ms: u64,
    out: Option<&'a std::path::Path>,
}

async fn cmd_run(args: RunArgs<'_>) -> Result<()> {
    use context_tools::trace::Turn;

    let mut design = load_design(args.design).context("loading design")?;

    let history: Vec<Turn> = match args.history {
        Some(s) => serde_json::from_str(s)
            .map_err(|e| anyhow::anyhow!("parsing --history JSON: {}", e))?,
        None => Vec::new(),
    };

    // Endpoint / credential / model: explicit flag > config file >
    // environment > built-in default (see `provider_config`). A
    // missing or broken `~/.ct/config.toml` is reported with the file
    // path; it is never silently treated as empty.
    let config_path = default_config_path();
    let config = load_config(&config_path)?;
    let resolved = resolve_endpoint(
        config.as_ref(),
        Some(&config_path),
        &EndpointOverrides {
            provider: args.provider,
            base_url: args.base_url,
            api_key: args.api_key,
            model: args.model,
        },
        &ProcessEnv,
    )?;

    tracing::debug!(
        provider = resolved.provider.as_deref().unwrap_or("<none>"),
        base_url = %resolved.base_url,
        config_file = %config_path.display(),
        config_loaded = config.is_some(),
        api_key = resolved.key_presence(),
        "resolved LLM endpoint"
    );

    if let Some(model) = resolved.model.clone() {
        design.model = model;
    }

    // Adapter. The key travels only in the Authorization header.
    let adapter = OpenAiAdapter::new(resolved.base_url.clone(), resolved.api_key.clone())
        .with_timeout(Duration::from_millis(args.timeout_ms));

    // Executor: either Mock or HTTP.
    let tool_specs: Vec<_> = design
        .slots
        .iter()
        .filter(|s| s.kind == SlotKind::Tools)
        .flat_map(|s| s.tools.clone())
        .collect();

    let result = if args.mock {
        let mut exec = MockExecutor::new();
        if let Some(s) = args.mock_responses {
            let map: HashMap<String, String> = serde_json::from_str(s)
                .map_err(|e| anyhow::anyhow!("parsing --mock-responses: {}", e))?;
            for (k, v) in map {
                exec.register(k, v);
            }
        }
        run_loop(adapter, exec, &design, &history, args.turn, args.max_steps).await?
    } else {
        let exec = HttpExecutor::new(tool_specs)
            .with_timeout(Duration::from_millis(args.timeout_ms));
        run_loop(adapter, exec, &design, &history, args.turn, args.max_steps).await?
    };

    // Final response → stdout.
    println!("{}", result.final_response);

    // Full trace JSON → --out file or stderr.
    let json = serde_json::to_string_pretty(&result.trace)?;
    match args.out {
        Some(p) => std::fs::write(p, &json)
            .with_context(|| format!("writing trace to {}", p.display()))?,
        None => eprintln!("\n--- trace ---\n{}", json),
    }

    Ok(())
}

async fn run_loop<A: LlmAdapter, E: ToolExecutor>(
    adapter: A,
    executor: E,
    design: &context_tools::Design,
    history: &[context_tools::Turn],
    user_input: &str,
    max_steps: usize,
) -> Result<context_tools::LoopResult> {
    // Real tokenizer (BPE) picked from the resolved model id. Trace
    // tokens reported will match what the LLM provider charges for.
    let estimator: Box<dyn context_tools::assembler::TokenEstimator + Send + Sync> =
        match std::panic::catch_unwind(|| {
            context_tools::TiktokenEstimator::for_model(&design.model)
        }) {
            Ok(est) => Box::new(est),
            Err(_) => Box::new(context_tools::assembler::CharEstimator),
        };

    // Auto-save every run to ~/.ct/runs.db. Failure to open the store
    // is logged but doesn't block the run.
    let store = match context_tools::store::Store::open_default() {
        Ok(s) => Some(s),
        Err(e) => {
            tracing::warn!(error = %e, "could not open default store; runs will not be persisted");
            None
        }
    };

    let mut driver = ToolLoop::with_estimator(adapter, executor, design.clone(), estimator)
        .with_max_steps(max_steps);
    if let Some(s) = store {
        // We need the original design_path the user passed in.
        // It's stored in `config.design_path` upstream, but in this
        // CLI path we use the resolved path the design was loaded from.
        // For MVP we use the literal passed path; later we'll plumb
        // through the actual canonical path.
        driver = driver.with_store(s, "");
    }
    driver.run(history, user_input).await
}