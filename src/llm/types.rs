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

/// Token usage reported by the provider, when available.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Usage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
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