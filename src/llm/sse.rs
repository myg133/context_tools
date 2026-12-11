//! Server-Sent Events (SSE) parsing for OpenAI-style streaming chat responses.
//!
//! The OpenAI Chat Completions streaming endpoint emits `text/event-stream`
//! frames of the form:
//!
//! ```text
//! data: {"id":"…","object":"chat.completion.chunk","choices":[{"index":0,"delta":{"role":"assistant","content":""}}]}
//!
//! data: {"id":"…","object":"chat.completion.chunk","choices":[{"index":0,"delta":{"content":"Hello"}}]}
//!
//! data: {"id":"…","object":"chat.completion.chunk","choices":[{"index":0,"delta":{"content":" there"},"finish_reason":"stop"}]}
//!
//! data: [DONE]
//! ```
//!
//! Lines are separated by `\n` or `\r\n`. Frames (events) are separated by
//! a blank line. `data:` is the only field we read; `event:`, `id:`,
//! `retry:`, and comments (`:prefix`) are tolerated and ignored.

use bytes::Bytes;
use futures::stream::{Stream, StreamExt};
use serde::{Deserialize, Serialize};

/// What we hand to consumers: either a single frame's raw JSON, or the
/// end-of-stream sentinel. We preserve the raw payload because callers
/// may want fields we don't model directly (e.g. `usage` if the provider
/// returns it as a separate final chunk).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StreamDelta {
    Chunk {
        #[serde(default)]
        raw: serde_json::Value,
    },
    Done,
}

/// One chunk's worth of `delta` updates from the OpenAI wire format.
/// Modeled for completeness even though most tooling only needs `content`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChatStreamDelta {
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub tool_calls: Option<Vec<ToolCallDelta>>,
    #[serde(default)]
    pub finish_reason: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToolCallDelta {
    #[serde(default)]
    pub index: usize,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub function: Option<ToolCallDeltaFunction>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToolCallDeltaFunction {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub arguments: Option<String>,
}

/// Wrap an SSE body byte stream and yield one [`StreamDelta`] per frame.
///
/// Lines may straddle chunk boundaries — we buffer the partial tail and
/// re-check on each new chunk. Empty lines are frame separators.
/// Non-`data:` lines (comments, `event:`/`id:`/`retry:`) are ignored.
///
/// Built on `async-stream` so callers get a clean `Pin<Box<dyn Stream>>`
/// regardless of whether the underlying body is `Unpin`.
pub fn sse_stream<S>(body: S) -> std::pin::Pin<
    Box<dyn Stream<Item = Result<StreamDelta, anyhow::Error>> + Send>,
>
where
    S: Stream<Item = Result<Bytes, reqwest::Error>> + Send + 'static,
{
    use async_stream::stream;
    // `body` may not be `Unpin` (e.g. reqwest's bytes_stream). Box-pin
    // it so the inner closure can drive it via `.next()`.
    let mut body = Box::pin(body);
    let s = stream! {
        let mut buf = String::new();
        loop {
            // 1. Try to grab a complete line out of the buffer.
            if let Some(idx) = buf.find('\n') {
                let raw: String = buf.drain(..=idx).collect();
                let line = raw.trim_end_matches('\n').trim_end_matches('\r');
                if let Some(delta_result) = parse_data_line(line) {
                    // `parse_data_line` maps the `data: [DONE]` sentinel
                    // to `StreamDelta::Done`; we forward it verbatim.
                    // Parsing stops when the body stream ends or errors.
                    yield delta_result;
                }
                // Empty / comment / unknown field — keep scanning.
                continue;
            }

            // 2. Need more bytes.
            match body.as_mut().next().await {
                Some(Ok(bytes)) => {
                    // From_utf8_lossy: an SSE stream is supposed to be
                    // UTF-8 but real providers occasionally slip a
                    // stray byte in. Show something rather than crash.
                    buf.push_str(&String::from_utf8_lossy(&bytes));
                    continue;
                }
                Some(Err(e)) => {
                    yield Err(e.into());
                    break;
                }
                None => {
                    // Stream closed. Flush any final line.
                    if buf.is_empty() {
                        break;
                    }
                    let rest = std::mem::take(&mut buf);
                    match parse_data_line(&rest) {
                        Some(d) => yield d,
                        None => break,
                    }
                }
            }
        }
    };
    Box::pin(s)
}

/// Parse one trimmed line. Returns `Some(...)` for `data:` lines
/// (including `[DONE]`), `None` for everything else (the caller keeps
/// scanning for the next line).
fn parse_data_line(line: &str) -> Option<Result<StreamDelta, anyhow::Error>> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    // SSE comment.
    if trimmed.starts_with(':') {
        return None;
    }
    let payload = trimmed.strip_prefix("data:")?.trim_start();
    if payload.is_empty() {
        return None;
    }
    if payload == "[DONE]" {
        return Some(Ok(StreamDelta::Done));
    }
    match serde_json::from_str::<serde_json::Value>(payload) {
        Ok(v) => Some(Ok(StreamDelta::Chunk { raw: v })),
        Err(e) => Some(Err(anyhow::anyhow!(
            "malformed SSE chunk JSON: {} — payload: {}",
            e,
            payload.chars().take(200).collect::<String>()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::stream::{self, StreamExt};

    fn one_chunk(
        s: &'static str,
    ) -> impl Stream<Item = Result<Bytes, reqwest::Error>> + Send + 'static {
        stream::once(async move {
            Ok::<_, reqwest::Error>(Bytes::from(s.to_string()))
        })
    }

    /// Split into per-byte chunks — exercises the line-buffer path.
    fn fragmented(
        s: &'static str,
    ) -> impl Stream<Item = Result<Bytes, reqwest::Error>> + Send + 'static {
        let v: Vec<_> = s
            .as_bytes()
            .iter()
            .map(|b| Ok::<_, reqwest::Error>(Bytes::copy_from_slice(&[*b])))
            .collect();
        stream::iter(v)
    }

    async fn collect(
        s: impl Stream<Item = Result<Bytes, reqwest::Error>> + Send + 'static,
    ) -> Vec<StreamDelta> {
        let mut out = Vec::new();
        let mut s = sse_stream(s);
        while let Some(item) = s.next().await {
            out.push(item.expect("chunk parse error"));
        }
        out
    }

    #[tokio::test]
    async fn parses_three_text_chunks_then_done() {
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}\n\n\
                    data: {\"choices\":[{\"delta\":{\"content\":\" there\"}}]}\n\n\
                    data: {\"choices\":[{\"delta\":{\"content\":\"!\"},\"finish_reason\":\"stop\"}]}\n\n\
                    data: [DONE]\n\n";
        let deltas = collect(one_chunk(body)).await;
        assert_eq!(deltas.len(), 4);
        assert!(matches!(deltas[3], StreamDelta::Done));

        let StreamDelta::Chunk { raw } = &deltas[0] else { panic!() };
        assert_eq!(raw["choices"][0]["delta"]["content"], "Hi");
        let StreamDelta::Chunk { raw } = &deltas[1] else { panic!() };
        assert_eq!(raw["choices"][0]["delta"]["content"], " there");
        let StreamDelta::Chunk { raw } = &deltas[2] else { panic!() };
        assert_eq!(raw["choices"][0]["finish_reason"], "stop");
    }

    #[tokio::test]
    async fn handles_fragmented_bytes() {
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"split\"}}]}\n\n\
                    data: [DONE]\n\n";
        let deltas = collect(fragmented(body)).await;
        assert_eq!(deltas.len(), 2);
        assert!(matches!(deltas[1], StreamDelta::Done));
        let StreamDelta::Chunk { raw } = &deltas[0] else { panic!() };
        assert_eq!(raw["choices"][0]["delta"]["content"], "split");
    }

    #[tokio::test]
    async fn ignores_comments_and_unknown_fields() {
        let body = ": this is a comment\n\
                    event: message\n\
                    id: 42\n\
                    retry: 1000\n\
                    data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n\
                    data: [DONE]\n\n";
        let deltas = collect(one_chunk(body)).await;
        assert_eq!(deltas.len(), 2);
    }

    #[tokio::test]
    async fn crlf_line_endings() {
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\r\n\r\n\
                    data: [DONE]\r\n\r\n";
        let deltas = collect(one_chunk(body)).await;
        assert_eq!(deltas.len(), 2);
    }

    #[tokio::test]
    async fn malformed_chunk_yields_err() {
        let body = "data: {not-json}\n\n\
                    data: [DONE]\n\n";
        let mut s = sse_stream(one_chunk(body));
        let first = s
            .next()
            .await
            .expect("a chunk")
            .expect_err("should error");
        assert!(first.to_string().contains("malformed SSE chunk"));
    }

    #[tokio::test]
    async fn empty_data_line_is_skipped() {
        let body = "data: \n\n\
                    data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n\
                    data: [DONE]\n\n";
        let deltas = collect(one_chunk(body)).await;
        assert_eq!(deltas.len(), 2);
    }

    #[tokio::test]
    async fn splits_mid_payload_across_chunks() {
        // The crucial case: a chunk's bytes cut a line in half.
        let body1 = "data: {\"choices\":[{\"delta\":{\"";
        let body2 = "content\":\"hello\"}}]}\n\ndata: [DONE]\n\n";
        let s = stream::iter(vec![
            Ok::<_, reqwest::Error>(Bytes::from(body1.to_string())),
            Ok::<_, reqwest::Error>(Bytes::from(body2.to_string())),
        ]);
        let deltas = collect(s).await;
        assert_eq!(deltas.len(), 2);
        let StreamDelta::Chunk { raw } = &deltas[0] else { panic!() };
        assert_eq!(raw["choices"][0]["delta"]["content"], "hello");
    }

    /// Regression guard: the `data: [DONE]` sentinel is forwarded to the
    /// consumer but does **not** terminate the parser — frames that follow
    /// it are still yielded. The parser stops when the body stream ends.
    #[tokio::test]
    async fn done_sentinel_does_not_stop_parsing() {
        let body = "data: {\"a\":1}\n\n\
                    data: [DONE]\n\n\
                    data: {\"b\":2}\n\n";
        let deltas = collect(one_chunk(body)).await;
        assert_eq!(deltas.len(), 3);
        assert!(matches!(deltas[1], StreamDelta::Done));
        let StreamDelta::Chunk { raw } = &deltas[2] else { panic!() };
        assert_eq!(raw["b"], 2);
    }

    /// Regression guard: a `data: [DONE]` sentinel that lands at EOF
    /// without a trailing newline is still flushed and yielded as `Done`.
    #[tokio::test]
    async fn done_sentinel_at_eof_without_trailing_newline() {
        let body = "data: {\"a\":1}\n\ndata: [DONE]";
        let deltas = collect(one_chunk(body)).await;
        assert_eq!(deltas.len(), 2);
        let StreamDelta::Chunk { raw } = &deltas[0] else { panic!() };
        assert_eq!(raw["a"], 1);
        assert!(matches!(deltas[1], StreamDelta::Done));
    }
}
