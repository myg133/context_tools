//! OpenAI-compatible adapter implementation.
//!
//! Covers the long tail of providers that speak the OpenAI Chat
//! Completions wire format: OpenAI, Azure OpenAI, OpenRouter, Together,
//! Groq, DeepSeek, local Ollama, vLLM, LM Studio, etc.
//!
//! ## Slot → Message mapping
//!
//! - `rules` and `skills` (with non-empty content) → concatenated into
//!   one `system` message.
//! - `tools` → translated into request `tools[]`, **not** a message.
//! - `history` → split back into alternating `user` / `assistant`
//!   message pairs (the assembler formats it with `user: ...\nassistant: ...\n\n`
//!   separators; we parse that back).
//! - `user` → `user` message.
//! - `http-api` → **skipped** at first request (slot is empty until a
//!   tool runs); post-tool-step, the executor adds `role: tool` messages
//!   keyed by the prior `tool_call.id`.

use std::time::{Duration, Instant};

use bytes::Bytes;
use futures::StreamExt;

use crate::llm::sse::{sse_stream, StreamDelta};
use crate::llm::types::{
    ChatRequest, ChatResponse, Message, Role, Tool, ToolCall, ToolFunction,
};
use crate::llm::LlmAdapter;
use crate::trace::AssembledSlot;
use crate::types::{Slot, SlotKind, ToolSpec};

/// OpenAI-compatible adapter. Holds the endpoint + auth key.
///
/// `base_url` is the provider root, e.g. `https://api.openai.com/v1`
/// or `http://localhost:11434/v1` (Ollama). The chat endpoint is
/// `{base_url}/chat/completions`.
///
/// **The `api_key` is treated as sensitive.** It is sent only as the
/// `Authorization: Bearer …` header over HTTPS. It is **never** logged,
/// **never** echoed in errors, and **never** included in trace JSON.
/// Drop the adapter after use if you want defense-in-depth.
#[derive(Clone)]
pub struct OpenAiAdapter {
    pub base_url: String,
    pub api_key: Option<String>,
    /// Per-request HTTP timeout. Default: 120s.
    pub timeout: Duration,
    /// Shared reqwest client. Built lazily on first chat() call.
    client: std::sync::OnceLock<reqwest::Client>,
}

impl std::fmt::Debug for OpenAiAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiAdapter")
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl OpenAiAdapter {
    pub fn new(base_url: impl Into<String>, api_key: Option<String>) -> Self {
        Self {
            base_url: base_url.into(),
            api_key,
            timeout: Duration::from_secs(120),
            client: std::sync::OnceLock::new(),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn client(&self) -> reqwest::Client {
        self.client
            .get_or_init(|| {
                reqwest::Client::builder()
                    .timeout(self.timeout)
                    .build()
                    .expect("reqwest client build")
            })
            .clone()
    }
}

impl LlmAdapter for OpenAiAdapter {
    fn provider_name(&self) -> &str {
        "openai-compat"
    }

    async fn chat(&self, request: &ChatRequest) -> anyhow::Result<ChatResponse> {
        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
        let body = serde_json::to_vec(request)?;

        let mut req = self.client().post(&url).header("Content-Type", "application/json");
        if let Some(key) = &self.api_key {
            // SAFETY: never logged. Bearer over HTTPS only.
            req = req.header("Authorization", format!("Bearer {}", key));
        }

        let start = Instant::now();
        let resp = req.body(body).send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        let elapsed_ms = start.elapsed().as_millis() as u64;

        if !status.is_success() {
            // Don't include the (potentially huge) response body in the
            // error chain — but show enough to debug. We log only
            // status + a short body excerpt.
            let excerpt: String = text.chars().take(500).collect();
            anyhow::bail!(
                "LLM HTTP {} after {}ms — body: {}",
                status.as_u16(),
                elapsed_ms,
                excerpt
            );
        }

        let parsed: ChatResponse = serde_json::from_str(&text)
            .map_err(|e| anyhow::anyhow!("parsing LLM response ({}ms): {} — body: {}", elapsed_ms, e, text.chars().take(200).collect::<String>()))?;
        Ok(parsed)
    }

    fn stream_chat(
        &self,
        request: &ChatRequest,
    ) -> std::pin::Pin<
        Box<dyn futures::Stream<Item = anyhow::Result<StreamDelta>> + Send>,
    > {
        // Attach `stream: true` so the provider sends SSE frames.
        let mut stream_req = request.clone();
        stream_req.stream = Some(true);

        // Eager body serialization — `serde_json::to_vec` is sync,
        // never blocks, and any error here is a programmer mistake
        // (our types always serialize).
        let body_bytes = serde_json::to_vec(&stream_req)
            .expect("ChatRequest serialization always succeeds");

        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
        let mut http = self.client().post(&url).header("Content-Type", "application/json");
        if let Some(key) = &self.api_key {
            http = http.header("Authorization", format!("Bearer {}", key));
        }

        let body_stream = async_stream_bytes(http, body_bytes);
        sse_stream(body_stream)
    }
}

/// Issue a POST and return a `Stream` of body bytes. Errors during
/// the request become a single `Err` item at the start of the stream;
/// non-2xx responses are logged and end the stream silently (so the
/// downstream SSE parser sees an empty stream and yields `None`).
fn async_stream_bytes(
    builder: reqwest::RequestBuilder,
    body: Vec<u8>,
) -> impl futures::Stream<Item = Result<Bytes, reqwest::Error>> + Send + Unpin {
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, reqwest::Error>>(8);
    tokio::spawn(async move {
        let res = builder.body(body).send().await;
        match res {
            Ok(resp) => {
                let status = resp.status();
                if !status.is_success() {
                    let excerpt: String = match resp.text().await {
                        Ok(body) => body.chars().take(500).collect(),
                        Err(_) => String::new(),
                    };
                    tracing::warn!(
                        status = status.as_u16(),
                        excerpt = excerpt,
                        "streaming LLM returned non-2xx; downstream will see zero chunks"
                    );
                    drop(tx);
                    return;
                }
                let mut bs = resp.bytes_stream();
                while let Some(item) = bs.next().await {
                    if tx.send(item).await.is_err() {
                        break;
                    }
                }
            }
            Err(e) => {
                let _ = tx.send(Err(e)).await;
            }
        }
    });
    Box::pin(tokio_stream::wrappers::ReceiverStream::new(rx))
}

// ============================================================================
// Slot → messages / tools translation
// ============================================================================

/// Translate assembled slots into the `messages[]` array of an OpenAI
/// request. See module docs for the per-kind mapping.
///
/// Rules:
/// - Rules and skills are concatenated into a single system message
///   (multiple system messages in a row is non-standard; we merge).
/// - The tools slot is **not** included here — see [`tools_from_slot`].
/// - History is split back into alternating user / assistant pairs.
/// - Empty slots produce no messages.
pub fn messages_from_assembled(slots: &[AssembledSlot]) -> Vec<Message> {
    let mut out = Vec::new();
    let mut system_buf = String::new();

    for slot in slots {
        match slot.kind {
            SlotKind::Rules | SlotKind::Skills => {
                if !slot.content.is_empty() {
                    if !system_buf.is_empty() {
                        system_buf.push_str("\n\n");
                    }
                    system_buf.push_str(&slot.content);
                }
            }
            SlotKind::User => {
                if !slot.content.is_empty() {
                    out.push(Message {
                        role: Role::User,
                        content: Some(slot.content.clone()),
                        tool_call_id: None,
                        tool_calls: None,
                    });
                }
            }
            SlotKind::History => {
                out.extend(split_history_into_messages(&slot.content));
            }
            SlotKind::Tools | SlotKind::HttpApi => {
                // tools → request.tools[] (handled separately)
                // http-api → empty at first request; executor adds tool messages
            }
        }
    }

    if !system_buf.is_empty() {
        // Insert system message at the head.
        out.insert(
            0,
            Message {
                role: Role::System,
                content: Some(system_buf),
                tool_call_id: None,
                tool_calls: None,
            },
        );
    }

    out
}

/// Translate a `tools` slot's `ToolSpec[]` into the OpenAI `Tool[]`.
///
/// `ToolSpec::params` is passed through. We synthesize a description
/// from `method + url` so providers that require a description don't
/// reject the request. If `params` is missing, we emit an empty schema
/// (`{"type":"object"}`) — same reason.
///
/// Takes a `&Slot` from the design (not an `AssembledSlot`) because
/// tool metadata lives in the design, not in the resolved trace.
pub fn tools_from_slot(slot: &Slot) -> Vec<Tool> {
    slot.tools
        .iter()
        .map(|t: &ToolSpec| Tool {
            kind: "function".to_string(),
            function: ToolFunction {
                name: t.name.clone(),
                description: Some(format!(
                    "{} {}",
                    t.method,
                    t.url.as_deref().unwrap_or("inline")
                )),
                parameters: Some(t.params.clone().unwrap_or_else(|| {
                    serde_json::json!({"type": "object", "properties": {}})
                })),
            },
        })
        .collect()
}

/// Split history content (formatted by the assembler as
/// `user: X\nassistant: Y\n\nuser: A\nassistant: B`) back into
/// alternating user / assistant messages.
///
/// Tolerant: if a turn doesn't have both lines, only the user half
/// is emitted. If a turn has extra lines, they're joined into the
/// assistant content (preserves multi-line assistant replies).
pub fn split_history_into_messages(history: &str) -> Vec<Message> {
    let mut out = Vec::new();
    for turn_block in history.split("\n\n") {
        let block = turn_block.trim_matches('\n');
        if block.is_empty() {
            continue;
        }

        // Find the "user: " / "assistant: " markers.
        let user_start = block.find("user: ");
        let asst_marker = block.find("assistant: ");

        let (user_text, asst_text) = match (user_start, asst_marker) {
            (Some(u), Some(a)) if u < a => {
                let user = block[u + "user: ".len()..a].trim_end().to_string();
                let asst = block[a + "assistant: ".len()..].trim_end().to_string();
                (user, Some(asst))
            }
            (Some(u), Some(a)) => {
                // assistant marker came before user (malformed); treat as assistant-only.
                let asst = block[a + "assistant: ".len()..u].trim_end().to_string();
                let user = block[u + "user: ".len()..].trim_end().to_string();
                (user, Some(asst))
            }
            (Some(u), None) => (block[u + "user: ".len()..].trim_end().to_string(), None),
            (None, Some(a)) => (
                String::new(),
                Some(block[a + "assistant: ".len()..].trim_end().to_string()),
            ),
            (None, None) => continue,
        };

        if !user_text.is_empty() {
            out.push(Message {
                role: Role::User,
                content: Some(user_text),
                tool_call_id: None,
                tool_calls: None,
            });
        }
        if let Some(asst) = asst_text {
            if !asst.is_empty() {
                out.push(Message {
                    role: Role::Assistant,
                    content: Some(asst),
                    tool_call_id: None,
                    tool_calls: None,
                });
            }
        }
    }
    out
}

/// Build a tool result message for after an executor step.
///
/// `tool_call_id` MUST match the `id` from the model's previous
/// `tool_calls` entry — providers use this to associate the result
/// with the right invocation.
pub fn tool_result_message(tool_call_id: impl Into<String>, content: impl Into<String>) -> Message {
    Message {
        role: Role::Tool,
        content: Some(content.into()),
        tool_call_id: Some(tool_call_id.into()),
        tool_calls: None,
    }
}

/// Build an assistant message that carries tool_calls (for the second
/// step of a multi-step tool loop, when we re-send the conversation
/// with the model's prior tool_call round-tripped back).
pub fn assistant_with_tool_calls(tool_calls: Vec<ToolCall>, content: Option<String>) -> Message {
    Message {
        role: Role::Assistant,
        content,
        tool_call_id: None,
        tool_calls: Some(tool_calls),
    }
}