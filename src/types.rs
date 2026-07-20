//! Core type definitions for a Context Tools design file.
//!
//! A `Design` is the user-authored template: a list of typed `Slot`s,
//! each with a token budget and an optional overflow `Strategy`. The
//! runtime consumes this, fills empty slots via tool execution at
//! runtime, and produces a per-turn `Trace`.
//!
//! The schema is provider-agnostic — the same design works against
//! Anthropic, OpenAI, Azure, OpenRouter, local Ollama, etc. LLM-specific
//! concerns (model id, prompt format) live at the design root and in
//! the LLM adapter layer.

use serde::{Deserialize, Serialize};

/// Top-level design: one prompt/context template.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Design {
    /// Human-friendly name (used in trace file names, UI headers).
    pub name: String,
    /// Target LLM identifier. Provider-agnostic — the LLM adapter
    /// resolves this against the configured provider (OpenAI-compatible
    /// by default; Anthropic later).
    pub model: String,
    /// Total context window in tokens (e.g. 200_000 for sonnet-4.5).
    pub context_window: usize,
    /// Ordered list of slots. Array order is the *initial* assembly
    /// order; slots with `position: dynamic` may be reordered at runtime.
    pub slots: Vec<Slot>,
}

/// What kind of content a slot holds. Determines the runtime's
/// fill semantics (manual / tool-driven / inherited from history).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SlotKind {
    /// Static rules text (system prompt). Filled by user, never auto.
    Rules,
    /// Skills / personas. Reference-based, loaded from a skill registry
    /// (TBD) at runtime.
    Skills,
    /// Tool / function definitions made visible to the LLM.
    Tools,
    /// Catch-all slot for runtime tool-call results (HTTP-API tools).
    /// Tools write here as they execute during a turn.
    HttpApi,
    /// Conversation history. Append-only; trimmed by strategy when over.
    History,
    /// The current user input. Always positioned last; per-turn.
    User,
}

/// Position hint. The runtime uses this plus slot array order to
/// determine assembly order. `Dynamic` slots may move per-turn
/// (e.g. http-api content can be promoted closer to user when fresh).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Position {
    /// Top of the context. Reserved for rules.
    #[default]
    Anchor,
    /// Stays in array order, after the preceding slot.
    After,
    /// Runtime may reposition based on strategy / turn state.
    Dynamic,
    /// Always last (typically the user input).
    Last,
}

/// Overflow strategy. Each slot picks one; the runtime invokes it
/// when the slot's content would exceed its budget.
///
/// All strategies are designed to be **deterministic given the same
/// inputs** so traces are replayable.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Strategy {
    /// Hard ±N% elasticity around the budget target.
    /// E.g. budget 2000 with elasticity 5 → range [1900, 2100].
    Fixed {
        /// Percentage (0–100). 5 means ±5%.
        elasticity: u8,
    },
    /// Drop content by priority when over. Rules cannot be dropped;
    /// history/tool-results are dropped first.
    Priority,
    /// Keep only the latest N items. Good for history / tool results.
    Rolling {
        /// Maximum items to retain.
        n: usize,
    },
    /// When over, call a (small/fast) LLM to summarize oldest content.
    /// Most expensive strategy; preserves semantic continuity.
    Summary,
}

/// A bound tool inside a `tools` slot. Describes how to invoke an
/// HTTP-API or inline function. The actual execution is handled by
/// `executor.rs` (TBD).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolSpec {
    /// Unique tool name within the design. Used by `http-api` slots
    /// to declare which tools write into them.
    pub name: String,
    /// HTTP method: `GET`, `POST`, or `INLINE` for code-defined tools.
    pub method: String,
    /// Endpoint URL (omit for INLINE).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Auth scheme: `api_key`, `bearer`, `none`. Detail (key name,
    /// header) resolved at runtime from env / config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<String>,
    /// Parameter schema. Free-form JSON Schema for MVP; can be tightened
    /// later. Used by the LLM via the OpenAI `tools` field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
    /// Output mapping expression, e.g. `"http-api[weather-result]"`.
    /// Tells the runtime where to deposit the tool's response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

/// One slot in the design.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Slot {
    /// Stable id. Referenced by other slots (e.g. `output` mappings).
    pub id: String,
    /// Slot kind. Serializes as `type:` in YAML.
    #[serde(rename = "type")]
    pub kind: SlotKind,
    /// Target token count. Hard cap; runtime rejects over-budget writes
    /// unless a strategy allows elasticity.
    pub budget: usize,
    /// Overflow strategy. Required for slots whose content grows
    /// dynamically (history, http-api). Optional for static slots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy: Option<Strategy>,
    /// Position hint. See [`Position`].
    #[serde(default)]
    pub position: Position,
    /// Bound tools. Only meaningful for `tools` slots; ignored otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolSpec>,
    /// Static content. Used by `rules` slots and inline `user-input`
    /// templates. Runtime fills dynamic slots by leaving this empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// Tools that write into this slot. Only meaningful for `http-api`
    /// slots — these are the tools whose results land here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub writing_tools: Vec<String>,
    /// HTTP timeout in ms. Only for http-api slots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
    /// Retry count on tool failure. Only for http-api slots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<u32>,
}