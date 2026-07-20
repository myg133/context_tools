//! `ct` — Context Tools CLI.
//!
//! Commands:
//! - `ct validate <file>` — load + structurally validate a design
//! - `ct trace --design <file> --turn "..."` — assemble one turn, dump JSON trace (no LLM call)
//! - `ct run --design <file> --turn "..."` — run a turn against a real (or mock) LLM + tools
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
use context_tools::tool_loop::ToolLoop;
use context_tools::{load_design, SlotKind};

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
        /// LLM endpoint. Defaults to env CT_BASE_URL or
        /// `http://localhost:11434/v1` (Ollama).
        #[arg(long, env = "CT_BASE_URL", default_value = "http://localhost:11434/v1")]
        base_url: String,
        /// LLM API key. Defaults to env CT_API_KEY. NEVER logged.
        #[arg(long, env = "CT_API_KEY")]
        api_key: Option<String>,
        /// Model id sent in the request body. Defaults to env CT_MODEL
        /// or the design's `model:` field.
        #[arg(long, env = "CT_MODEL")]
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
            pretty,
        } => cmd_trace(&design, &turn, history.as_deref(), tools.as_deref(), pretty),
        Command::Run {
            design,
            turn,
            history,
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
                    base_url: &base_url,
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
    }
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
    pretty: bool,
) -> Result<()> {
    use context_tools::assembler::assemble;
    use context_tools::trace::Turn;

    let design = load_design(design_path)?;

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
    base_url: &'a str,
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

    let design = load_design(args.design).context("loading design")?;

    let history: Vec<Turn> = match args.history {
        Some(s) => serde_json::from_str(s)
            .map_err(|e| anyhow::anyhow!("parsing --history JSON: {}", e))?,
        None => Vec::new(),
    };

    // Apply model override (CLI flag wins over design default).
    let mut design = design;
    if let Some(m) = args.model {
        design.model = m.to_string();
    }

    // Adapter.
    let adapter = OpenAiAdapter::new(args.base_url, args.api_key.map(String::from))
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