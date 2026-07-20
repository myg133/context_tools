//! LLM adapter layer.
//!
//! This module defines the abstract [`LlmAdapter`] trait and a concrete
//! implementation targeting the OpenAI Chat Completions API. The same
//! wire format is also served by Azure OpenAI, OpenRouter, Together,
//! Groq, DeepSeek, local Ollama, vLLM, and most other providers — so a
//! single adapter covers the long tail of "OpenAI-compatible" endpoints.
//!
//! Two flavours per adapter:
//! - [`LlmAdapter::chat`] — single request, returns the full response.
//! - [`LlmAdapter::stream_chat`] — single request, returns a `Stream`
//!   of [`StreamDelta`]s as they arrive. Consumers fold the chunks into
//!   the final message text (or tool_calls).
//!
//! Everything provider-specific (auth, base URL, retries) lives in the
//! impl. The trait surface is intentionally small.

pub mod openai_compat;
pub mod sse;
pub mod types;

pub use openai_compat::{
    assistant_with_tool_calls, messages_from_assembled, tool_result_message, tools_from_slot,
    OpenAiAdapter,
};
pub use sse::{sse_stream, ChatStreamDelta, StreamDelta, ToolCallDelta, ToolCallDeltaFunction};
pub use types::{
    ChatRequest, ChatResponse, Choice, Message, ResponseMessage, Role, Tool, ToolCall,
    ToolCallFunction, ToolFunction, Usage,
};

/// The contract every LLM provider adapter implements.
///
/// Keeping this minimal lets us swap providers without touching the
/// assembler or executor — they only see `ChatRequest` and
/// `ChatResponse`. Errors are surfaced via `anyhow::Result` for now;
/// we can move to a typed error enum once the failure modes stabilize.
pub trait LlmAdapter: Send + Sync {
    /// Provider name for logging / trace tagging (e.g. "openai", "anthropic").
    fn provider_name(&self) -> &str;

    /// Send a chat request and return the parsed response. Implementations
    /// may internally stream the response and rejoin chunks, or hit a
    /// non-streaming endpoint — both should be fine.
    ///
    /// `async fn` is stable since Rust 1.75. The trait stays
    /// object-safe via `async fn` in trait — no `async_trait` crate needed.
    fn chat(
        &self,
        request: &ChatRequest,
    ) -> impl std::future::Future<Output = anyhow::Result<ChatResponse>> + Send;

    /// Send a chat request and return a `Stream` of frame-by-frame
    /// deltas. Providers that don't support streaming should still
    /// implement this by hitting their non-streaming endpoint and
    /// emitting a single chunk followed by `Done` — that gives
    /// downstream a uniform code path.
    fn stream_chat(
        &self,
        request: &ChatRequest,
    ) -> std::pin::Pin<
        Box<dyn futures::Stream<Item = anyhow::Result<StreamDelta>> + Send>,
    >;
}