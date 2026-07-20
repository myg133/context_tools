//! Tool executor wire types.

use serde::{Deserialize, Serialize};

/// A request to invoke a specific tool. The executor looks up the
/// tool by `tool_name` (matched against the design's `tools[]`
/// declarations) and uses `arguments` as the call parameters.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolInvocation {
    pub tool_name: String,
    /// Tool arguments as a JSON object, e.g.
    /// `{"city": "Shanghai", "units": "metric"}`.
    /// Always an object — even for tools with no parameters we send `{}`.
    pub arguments: serde_json::Value,
}

impl ToolInvocation {
    pub fn new(tool_name: impl Into<String>, arguments: serde_json::Value) -> Self {
        Self {
            tool_name: tool_name.into(),
            arguments,
        }
    }
}

/// The outcome of a tool invocation.
///
/// `success: false` means the tool ran but returned an error response
/// (4xx, malformed body, etc.). Executor-level failures (config bug,
/// transport setup, DNS) are returned as `Err` from `execute()` and
/// never reach this struct.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolResult {
    pub tool_name: String,
    /// The tool's response body as text. JSON responses are kept as
    /// the raw JSON string — downstream code (assembler) decides
    /// whether to parse or display.
    pub content: String,
    pub success: bool,
    /// Human-readable error description when `success` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Wall-clock latency in milliseconds. `0` for synchronous
    /// mocks or instant errors.
    pub latency_ms: u64,
}

impl ToolResult {
    pub fn success(tool_name: impl Into<String>, content: impl Into<String>, latency_ms: u64) -> Self {
        Self {
            tool_name: tool_name.into(),
            content: content.into(),
            success: true,
            error: None,
            latency_ms,
        }
    }

    pub fn failure(tool_name: impl Into<String>, error: impl Into<String>, latency_ms: u64) -> Self {
        Self {
            tool_name: tool_name.into(),
            content: String::new(),
            success: false,
            error: Some(error.into()),
            latency_ms,
        }
    }
}