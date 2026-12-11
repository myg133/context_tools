//! Per-turn trace data model.
//!
//! The trace is the user's window into "what happened this turn" — every
//! slot's resolved content, token 用量, and which strategy (if any) ran.
//! Designed to be replayed, diffed across variants, and serialized as
//! JSON for the UI to consume.
//!
//! The shape is **provider-agnostic** — populated the same way whether
//! the LLM call went to Anthropic, OpenAI, or local Ollama.

use serde::{Deserialize, Serialize};

use crate::types::SlotKind;

/// One past turn, used for history assembly and trace replay.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Turn {
    pub user: String,
    pub assistant: String,
}

/// Top-level trace: one user turn → one assembled context.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trace {
    /// Design name (from design.yaml).
    pub design: String,
    /// Target model id.
    pub model: String,
    /// 1-based turn number (1 = first user turn).
    pub turn_number: usize,
    /// ISO 8601 UTC timestamp, e.g. "2026-06-24T00:08:56Z".
    pub timestamp: String,
    /// The user input that triggered this turn.
    pub user_input: String,
    /// Resolved slot assembly, in final order.
    pub slots: Vec<AssembledSlot>,
    /// Per-step execution record (model decisions + tool executions + syntheses).
    /// Empty for traces produced by the assembler alone (no LLM call yet).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
    /// Sum of all slot token estimates (final assembled context).
    pub total_tokens: usize,
    /// Sum of `total_tokens` across all model calls in this turn.
    /// Distinct from `total_tokens` which is for the *context window*.
    #[serde(default)]
    pub llm_total_tokens: u64,
    /// The design's configured context window.
    pub context_window: usize,
    /// total_tokens / context_window, clamped to [0.0, 1.0].
    pub utilization: f32,
    /// Cross-slot warnings surfaced during assembly (overflows, budget
    /// misses, strategy stubs, etc). UI surfaces these prominently.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// One resolved slot in the trace. This is what the LLM would actually
/// see at the corresponding position in the assembled context.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssembledSlot {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: SlotKind,
    /// 0-based assembly position (matches the order rendered to the model).
    pub position_index: usize,
    /// Resolved content (post-strategy, ready to ship).
    pub content: String,
    /// Token estimate of the resolved content.
    pub token_estimate: usize,
    /// Slot's configured budget.
    pub budget: usize,
    /// Strategy applied (if any), formatted for display
    /// (e.g. "fixed ±5%", "rolling n=3").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy_applied: Option<String>,
    /// Where the content came from.
    pub source: SlotSource,
    /// Per-slot notes: overflow warnings, strategy stubs, elastic hits.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// Provenance of a slot's content. UI uses this to color-code slots
/// (e.g. user input vs tool output vs history) and to drive trace
/// explanations.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum SlotSource {
    /// Static content authored in the design (`rules`, `skills`, etc).
    Static,
    /// Current-turn user input.
    UserInput,
    /// Past conversation. `turn_count` is how many turns fit after the
    /// strategy was applied (may be less than input history).
    History { turn_count: usize },
    /// A tool's execution result. `tool_name` identifies which tool.
    ToolOutput { tool_name: String },
}

// ============================================================================
// Steps — per-step execution record within a turn.
// ============================================================================

/// One step in the tool loop. Recorded chronologically as the model
/// decides, tools execute, and the model synthesizes.
///
/// The sequence for a typical turn is:
/// 1. `ModelDecision` (the model emits tool_calls)
/// 2. `ToolExecution` (×N, one per tool_call)
/// 3. `ModelDecision` (the model re-decides with tool results)
/// 4. ... or `ModelSynthesis` (the model returns a final response)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Step {
    /// 1-based step index within the turn.
    pub step_index: usize,
    pub kind: StepKind,
    /// ISO 8601 timestamp.
    pub timestamp: String,
    pub latency_ms: u64,
    /// Token usage reported by the LLM for this step (when available).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u32>,
    /// New-input tokens — the prompt minus the cached portion. `None`
    /// when the provider reported no cache split (and for traces
    /// recorded before this field existed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u32>,
    /// Reasoning tokens, when the provider reported them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u32>,
    /// Tokens served from the provider's prompt cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u32>,
    /// Tokens written to the provider's prompt cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u32>,
    #[serde(default, flatten, skip_serializing_if = "Option::is_none")]
    pub details: Option<StepDetails>,
}

/// What kind of step this is. Drives the shape of `details`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    /// The model was called and produced `tool_calls` (so we'll execute them next).
    ModelDecision,
    /// A tool was invoked.
    ToolExecution,
    /// The model was called and produced a final assistant message
    /// (no `tool_calls`); the loop is done.
    ModelSynthesis,
}

/// Per-kind details. Serialized as a flat object inside the parent
/// `Step` JSON for readability.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "details_kind")]
pub enum StepDetails {
    ModelDecision {
        /// Number of messages sent in this call (helps users see context growth).
        messages_count: usize,
        /// Number of tool_calls the model emitted (0 if it returned text instead).
        tool_calls_count: usize,
        /// Finish reason reported by the provider (`"tool_calls"` / `"stop"` / etc).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        finish_reason: Option<String>,
    },
    ToolExecution {
        tool_name: String,
        arguments: serde_json::Value,
        success: bool,
        /// First ~500 chars of the tool's response body (for trace display).
        content_preview: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        /// Method + URL the request was sent to (HTTP only; absent for INLINE).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        http_method: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        http_url: Option<String>,
    },
    ModelSynthesis {
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        finish_reason: Option<String>,
    },
}

// ============================================================================
// Streaming events — emitted incrementally as the tool loop runs.
// ============================================================================

/// Incremental update emitted by [`crate::tool_loop::ToolLoop::run_streaming`].
///
/// The frontend listens for these to render a "typewriter" effect on
/// the final synthesis step (text appears chunk-by-chunk as the model
/// emits it) and to show what's happening before the full trace
/// arrives.
///
/// The terminal event is always [`TraceEvent::Complete`] carrying the
/// final aggregated `Trace` (same shape as the non-streaming path).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TraceEvent {
    /// The initial slot assembly is ready (after assembler + strategies).
    Assembled {
        /// Slots in final assembly order.
        slots: Vec<AssembledSlot>,
        /// Token estimate of the assembled context (after strategies).
        total_tokens: usize,
        /// Sum of `total_tokens` across model calls so far (0 at start).
        #[serde(default)]
        llm_total_tokens: u64,
    },
    /// A new step is starting.
    StepStart {
        /// 1-based step index.
        step_index: usize,
        kind: StepKind,
    },
    /// Token delta for the currently-running synthesis step (content).
    /// Emitted **only** for synthesis steps that stream from the LLM —
    /// model-decision tool_call streams don't surface in v0.4 (we read
    /// the full tool_calls payload before the executor runs).
    StepChunk {
        step_index: usize,
        /// Incremental text the model just emitted.
        delta: String,
    },
    /// The currently-running step finished. The Step it points to has
    /// been recorded; clients update their view.
    StepEnd {
        step_index: usize,
        /// Snapshot of the finalized Step (same shape as `Trace.steps[]`).
        step: Step,
    },
    /// Everything done. Final aggregated trace — same as the
    /// non-streaming return value.
    Complete {
        trace: Trace,
        /// Total wall-clock.
        elapsed_ms: u64,
    },
    /// Something went wrong. The `error` message is short and safe to
    /// surface to users (no API keys, no auth headers).
    Error {
        message: String,
        /// Step index where the error originated, if mid-run.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step_index: Option<usize>,
    },
}

// ============================================================================
// Compare-mode events (v0.6.0).
// ============================================================================

/// Which side of a comparison an event comes from. Keeps the
/// frontend logic simple — match on the variant + tag, then forward
/// the inner `TraceEvent` to the matching pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareSide {
    Left,
    Right,
}

/// One event the compare command sends to the frontend. The
/// `TraceEvent` is wrapped so the renderer always knows which arm
/// the event belongs to.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CompareEvent {
    /// A `TraceEvent` from one side of the comparison.
    Update {
        side: CompareSide,
        event: TraceEvent,
    },
    /// Both arms have completed. Carries the two final traces so
    /// the frontend can render the side-by-side summary without
    /// having to track parallel state machines.
    Complete {
        left: Box<Trace>,
        right: Box<Trace>,
        left_elapsed_ms: u64,
        right_elapsed_ms: u64,
    },
    /// The whole comparison aborted (e.g. one arm panicked). The
    /// `side` is the arm that triggered the abort; `Both` if it's
    /// not attributable.
    Error {
        side: Option<CompareSide>,
        message: String,
    },
}

impl CompareEvent {
    pub fn tag(&self) -> &'static str {
        match self {
            CompareEvent::Update { .. } => "update",
            CompareEvent::Complete { .. } => "complete",
            CompareEvent::Error { .. } => "error",
        }
    }
}

impl TraceEvent {
    /// Tag for fast routing in the frontend without matching the full enum.
    /// (Frontend matching is via the `kind` discriminator anyway; this is
    /// here for completeness.)
    pub fn tag(&self) -> &'static str {
        match self {
            TraceEvent::Assembled { .. } => "assembled",
            TraceEvent::StepStart { .. } => "step_start",
            TraceEvent::StepChunk { .. } => "step_chunk",
            TraceEvent::StepEnd { .. } => "step_end",
            TraceEvent::Complete { .. } => "complete",
            TraceEvent::Error { .. } => "error",
        }
    }
}