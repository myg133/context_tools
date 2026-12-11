//! Chat Completions wire types — modeled on the OpenAI spec but
//! provider-agnostic. Any provider that speaks `/chat/completions`
//! (OpenAI, Azure, OpenRouter, Together, Groq, DeepSeek, Ollama,
//! vLLM, etc.) can be reached by serializing/deserializing these
//! types.
//!
//! Field naming follows OpenAI's snake_case convention. `Option`s are
//! skipped during serialization so the emitted JSON matches what
//! providers expect (no stray `null`s for fields the API doesn't
//! accept).
//!
//! Reference: <https://platform.openai.com/docs/api-reference/chat>

use serde::{Deserialize, Serialize};

/// A message role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
    /// Tool result message — paired with a `tool_call_id` from a
    /// previous assistant `tool_calls` entry.
    Tool,
}

/// One message in the conversation.
///
/// Field semantics by `role`:
/// - `System` / `User`: `content` set, `tool_call_id`/`tool_calls` absent.
/// - `Assistant` (no tool call): `content` set, `tool_calls` absent.
/// - `Assistant` (tool call): `content` may be null, `tool_calls` set.
/// - `Tool`: `content` set (the tool result), `tool_call_id` set,
///   `tool_calls` absent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
}

/// A tool invocation emitted by the assistant.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    /// Always `"function"` today; reserved for future tool kinds.
    #[serde(rename = "type", default = "default_tool_type")]
    pub kind: String,
    pub function: ToolCallFunction,
}

fn default_tool_type() -> String {
    "function".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallFunction {
    pub name: String,
    /// JSON-encoded argument object as a string.
    /// E.g. `{"city":"Shanghai"}`.
    pub arguments: String,
}

/// A function declaration made available to the model.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tool {
    /// Always `"function"` today.
    #[serde(rename = "type")]
    pub kind: String,
    pub function: ToolFunction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolFunction {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// JSON Schema describing the function's parameters.
    /// Free-form `serde_json::Value` so we don't have to mirror the
    /// entire JSON Schema spec in Rust types.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<serde_json::Value>,
}

/// A full Chat Completions request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<Message>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Tool>>,
    /// `"auto"` (model picks), `"none"`, `"required"`, or a specific tool.
    /// When unset, most providers default to `"auto"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    /// If `Some(true)`, the provider streams SSE chunks (this is what
    /// [`crate::llm::LlmAdapter::stream_chat`] sets). Stays `None` on
    /// the wire when omitted (most providers default to non-streaming).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<bool>,
}

impl ChatRequest {
    /// Create a minimal request with just model + messages.
    /// No tools, no temperature, no max_tokens.
    pub fn new(model: impl Into<String>, messages: Vec<Message>) -> Self {
        Self {
            model: model.into(),
            messages,
            tools: None,
            tool_choice: None,
            temperature: None,
            max_tokens: None,
            stream: None,
        }
    }

    /// Attach tools and force tool_choice to "auto".
    pub fn with_tools(mut self, tools: Vec<Tool>) -> Self {
        self.tools = Some(tools);
        self.tool_choice = Some("auto".to_string());
        self
    }
}

/// Provider-reported breakdown of the **prompt** side.
///
/// OpenAI-compatible responses carry this as
/// `prompt_tokens_details.cached_tokens` — the part of the prompt
/// that was served from the provider's cache.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PromptTokensDetails {
    /// Tokens served from the provider's prompt cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_tokens: Option<u32>,
}

/// Provider-reported breakdown of the **completion** side.
///
/// OpenAI-compatible responses carry this as
/// `completion_tokens_details.reasoning_tokens`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CompletionTokensDetails {
    /// Tokens spent on the model's reasoning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u32>,
}

/// The raw shape of a provider's `usage` object.
///
/// This is the *wire* view: the three OpenAI-compatible counters plus
/// the two optional breakdown sub-objects. Every optional field carries
/// `#[serde(default)]`, so a response that omits them still parses and
/// the missing half stays `None` (never silently `0`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageWire {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
    /// `prompt_tokens_details` — cached portion of the prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens_details: Option<PromptTokensDetails>,
    /// `completion_tokens_details` — reasoning portion of the output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_tokens_details: Option<CompletionTokensDetails>,
    /// Flattened normalized view. Accepted (and preferred when
    /// present) so a previously serialized [`Usage`] round-trips
    /// without losing the cache split.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u32>,
}

/// Token usage reported by the provider, when available.
///
/// **Wire compatibility is a hard constraint.** `prompt_tokens` /
/// `completion_tokens` / `total_tokens` keep their provider names, so
/// an OpenAI-compatible response parses exactly as before.
///
/// The five additional fields are the **normalized six-class view**
/// (input / output / reasoning / cache_read / cache_write) that makes
/// this tool's own runs comparable with imported external agent logs.
///
/// The provider semantics are mapped explicitly (see
/// [`UsageWire`] → [`Usage`]):
///
/// | field | value |
/// |---|---|
/// | `input_tokens` | `prompt_tokens − cached_tokens` (or `prompt_tokens` when the provider reported no cache split) |
/// | `output_tokens` | `completion_tokens` |
/// | `reasoning_tokens` | `completion_tokens_details.reasoning_tokens` |
/// | `cache_read_tokens` | `prompt_tokens_details.cached_tokens` |
/// | `cache_write_tokens` | `None` (the OpenAI protocol does not report cache writes) |
///
/// A field the provider did not report stays `None` — `0` and
/// "not reported" must remain distinguishable.
///
/// **How the values get filled in.** Deserialization goes through
/// [`UsageWire`] (see the `from` attribute below): the wire shape is
/// parsed there — every optional field carries `#[serde(default)]`, so
/// a response without a cache breakdown still parses — and the
/// conversion then computes the six normalized fields. A `Usage` that
/// was never round-tripped through a provider response therefore
/// keeps its `None`s instead of inventing zeros.
///
/// ⚠ **The field-level `#[serde(default)]` attributes below do not
/// take part in deserialization.** `#[serde(from = "UsageWire")]`
/// makes serde deserialize the *wire* type and convert it, so the
/// attributes that actually guarantee the wire compatibility are the
/// ones on [`UsageWire`] — the same field names, right below. The
/// attributes on this struct are kept so the shape stays obvious to
/// a reader (and for the serialization direction); adding a field
/// here is **not** enough on its own — the wire type needs it too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "UsageWire")]
pub struct Usage {
    /// Provider-reported prompt tokens. **OpenAI semantics: includes
    /// the cached portion** — not the same as `input_tokens`.
    pub prompt_tokens: u32,
    /// Provider-reported completion tokens (the model's output).
    pub completion_tokens: u32,
    /// Provider-reported total. ⚠ The provider's total **excludes**
    /// reasoning tokens, so it is *not* interchangeable with the
    /// derived `prompt + output + reasoning`.
    pub total_tokens: u32,
    /// New-input tokens (prompt minus the cached portion).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u32>,
    /// Output tokens (same as `completion_tokens`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u32>,
    /// Reasoning tokens, when the provider reported them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u32>,
    /// Tokens served from the provider's prompt cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u32>,
    /// Tokens written to the provider's cache. The OpenAI protocol
    /// does not report this — stays `None` rather than `0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u32>,
}

impl From<UsageWire> for Usage {
    fn from(w: UsageWire) -> Self {
        // The cached portion: prefer the explicit flat field, fall
        // back to the provider's nested breakdown object.
        let cached = w
            .cache_read_tokens
            .or_else(|| w.prompt_tokens_details.and_then(|d| d.cached_tokens));
        let reasoning = w
            .reasoning_tokens
            .or_else(|| w.completion_tokens_details.and_then(|d| d.reasoning_tokens));
        // OpenAI's `prompt_tokens` *includes* the cached portion, so
        // the uncached input is the difference. When the provider
        // reported no cache split at all, the whole prompt counts as
        // new input.
        let input = w
            .input_tokens
            .unwrap_or_else(|| w.prompt_tokens.saturating_sub(cached.unwrap_or(0)));

        Self {
            prompt_tokens: w.prompt_tokens,
            completion_tokens: w.completion_tokens,
            total_tokens: w.total_tokens,
            input_tokens: Some(input),
            output_tokens: w.output_tokens.or(Some(w.completion_tokens)),
            reasoning_tokens: reasoning,
            cache_read_tokens: cached,
            cache_write_tokens: w.cache_write_tokens,
        }
    }
}

impl Usage {
    /// Build a [`Usage`] from a provider's raw `usage` JSON object.
    ///
    /// Returns `None` when the object is not a complete usage report —
    /// a partial object is dropped rather than recorded as zeros, so
    /// "not reported" never masquerades as "reported as zero".
    pub fn from_json(value: &serde_json::Value) -> Option<Self> {
        let wire: UsageWire = serde_json::from_value(value.clone()).ok()?;
        Some(wire.into())
    }
}

/// The assistant's message in a response choice.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResponseMessage {
    pub role: Role,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
}

/// One entry in `choices[]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Choice {
    pub index: u32,
    pub message: ResponseMessage,
    /// `"stop"`, `"length"`, `"tool_calls"`, `"content_filter"`, etc.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
}

/// A parsed Chat Completions response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatResponse {
    pub id: String,
    pub model: String,
    pub choices: Vec<Choice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
}

impl ChatResponse {
    /// Convenience: the first choice's message, if any.
    pub fn first_message(&self) -> Option<&ResponseMessage> {
        self.choices.first().map(|c| &c.message)
    }

    /// Convenience: the first choice's `tool_calls`, if any.
    pub fn first_tool_calls(&self) -> Option<&[ToolCall]> {
        self.first_message()
            .and_then(|m| m.tool_calls.as_deref())
    }

    /// Convenience: the first choice's text content, if any.
    pub fn first_content(&self) -> Option<&str> {
        self.first_message().and_then(|m| m.content.as_deref())
    }
}