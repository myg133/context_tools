//! HTTP executor — builds and fires HTTP requests for bound tools.
//!
//! ## Behavior
//!
//! - [`HttpExecutor::build_request`] produces a fully-resolved
//!   [`HttpRequest`] from a [`ToolInvocation`] — method, URL,
//!   headers, body. Pure logic, no network I/O.
//! - [`HttpExecutor::execute`] actually fires the request via reqwest
//!   and returns a [`ToolResult`]. Non-2xx responses and transport
//!   errors are mapped to `ToolResult::failure`.
//!
//! ## Method semantics
//!
//! - `GET`  → arguments become URL query parameters; body is `None`.
//! - `POST` → body is JSON-encoded arguments; URL has no query string.
//! - `INLINE` → not handled here; `build_request` returns an error.
//!
//! ## Headers
//!
//! - `Authorization: Bearer ...` when `auth` is `api_key` / `bearer`,
//!   resolved via [`AuthResolver`] from env vars.
//! - `Content-Type: application/json` for POST.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};

use super::auth::{AuthHeader, AuthResolver};
use super::types::{ToolInvocation, ToolResult};
use super::ToolExecutor;
use crate::types::ToolSpec;

/// One fully-resolved HTTP request, ready to send.
///
/// `headers` is a `Vec<(name, value)>` rather than a `HashMap` so
/// callers can preserve insertion order when serializing for logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

impl HttpRequest {
    /// Render as a curl-equivalent one-liner, for trace logging.
    pub fn to_curl(&self) -> String {
        let mut parts = vec![format!("curl -X {}", self.method)];
        for (k, v) in &self.headers {
            // Defang single quotes for shell safety.
            let safe = v.replace('\'', "'\\''");
            parts.push(format!("-H '{}: {}'", k, safe));
        }
        if let Some(body) = &self.body {
            let safe = body.replace('\'', "'\\''");
            parts.push(format!("--data-raw '{}'", safe));
        }
        parts.push(format!("'{}'", self.url));
        parts.join(" ")
    }
}

/// HTTP executor. Holds the tool specs declared in the design so
/// it can resolve a tool name to its URL / method / auth scheme.
#[derive(Clone)]
pub struct HttpExecutor {
    /// tool name → ToolSpec
    tools: HashMap<String, ToolSpec>,
    auth: AuthResolver,
    /// Per-request HTTP timeout. Default: 30s (tools should be snappy).
    timeout: Duration,
    client: std::sync::OnceLock<reqwest::Client>,
}

impl std::fmt::Debug for HttpExecutor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpExecutor")
            .field("tools", &self.tools.keys().collect::<Vec<_>>())
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl HttpExecutor {
    /// Build from the design's `tools` slot list. Tools that share
    /// a name with another tool (the yaml shouldn't allow it, but
    /// defense in depth) — last one wins.
    pub fn new(tools: Vec<ToolSpec>) -> Self {
        Self {
            tools: tools.into_iter().map(|t| (t.name.clone(), t)).collect(),
            auth: AuthResolver::new(),
            timeout: Duration::from_secs(30),
            client: std::sync::OnceLock::new(),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Look up the [`ToolSpec`] for a tool name.
    pub fn get_spec(&self, tool_name: &str) -> Option<&ToolSpec> {
        self.tools.get(tool_name)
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

    /// Build the HTTP request that would be sent for `invocation`.
    /// Does not touch the network — safe to call from tests.
    pub fn build_request(&self, invocation: &ToolInvocation) -> Result<HttpRequest> {
        let spec = self
            .tools
            .get(&invocation.tool_name)
            .with_context(|| format!("unknown tool: '{}'", invocation.tool_name))?;

        let base_url = spec
            .url
            .as_deref()
            .with_context(|| format!("tool '{}' has no URL (INLINE tools not handled here)", invocation.tool_name))?;

        let method = spec.method.to_uppercase();
        let mut headers = Vec::new();

        // Auth.
        let auth_kind = spec.auth.as_deref().unwrap_or("none");
        if let Some(AuthHeader { name, value }) = self.auth.resolve(&spec.name, auth_kind)? {
            headers.push((name, value));
        }

        // Method-specific body / URL.
        let (url, body) = match method.as_str() {
            "GET" => {
                let qs = build_query_string(&invocation.arguments);
                let url = if qs.is_empty() {
                    base_url.to_string()
                } else {
                    format!("{}?{}", base_url, qs)
                };
                (url, None)
            }
            "POST" => {
                headers.push(("Content-Type".to_string(), "application/json".to_string()));
                let body = serde_json::to_string(&invocation.arguments)
                    .context("serializing POST arguments")?;
                (base_url.to_string(), Some(body))
            }
            "INLINE" => {
                return Err(anyhow!(
                    "tool '{}' is INLINE; HttpExecutor cannot build an HTTP request for it",
                    invocation.tool_name
                ));
            }
            other => {
                return Err(anyhow!(
                    "unsupported HTTP method '{}' for tool '{}'",
                    other,
                    invocation.tool_name
                ));
            }
        };

        Ok(HttpRequest {
            method,
            url,
            headers,
            body,
        })
    }
}

impl ToolExecutor for HttpExecutor {
    fn name(&self) -> &str {
        "http"
    }

    async fn execute(&self, invocation: &ToolInvocation) -> Result<ToolResult> {
        let start = Instant::now();

        // Build the request. Build errors (unknown tool, INLINE tool)
        // are returned as executor-level failures since they signal
        // a design-vs-runtime mismatch that the caller should see.
        let req = match self.build_request(invocation) {
            Ok(r) => r,
            Err(e) => {
                return Ok(ToolResult::failure(
                    &invocation.tool_name,
                    format!("build_request failed: {}", e),
                    start.elapsed().as_millis() as u64,
                ));
            }
        };

        // Build the reqwest Request.
        let method = match req.method.as_str() {
            "GET" => reqwest::Method::GET,
            "POST" => reqwest::Method::POST,
            other => {
                return Ok(ToolResult::failure(
                    &invocation.tool_name,
                    format!("unsupported HTTP method: {}", other),
                    start.elapsed().as_millis() as u64,
                ));
            }
        };

        let mut rb = self.client().request(method, &req.url);
        for (k, v) in &req.headers {
            rb = rb.header(k, v);
        }
        if let Some(body) = &req.body {
            rb = rb.body(body.clone());
        }

        // Fire.
        let resp = match rb.send().await {
            Ok(r) => r,
            Err(e) => {
                return Ok(ToolResult::failure(
                    &invocation.tool_name,
                    format!("transport error: {}", e),
                    start.elapsed().as_millis() as u64,
                ));
            }
        };

        let status = resp.status();
        let text = match resp.text().await {
            Ok(t) => t,
            Err(e) => {
                return Ok(ToolResult::failure(
                    &invocation.tool_name,
                    format!("reading body: {}", e),
                    start.elapsed().as_millis() as u64,
                ));
            }
        };
        let elapsed = start.elapsed().as_millis() as u64;

        if status.is_success() {
            Ok(ToolResult::success(&invocation.tool_name, text, elapsed))
        } else {
            let excerpt: String = text.chars().take(500).collect();
            Ok(ToolResult::failure(
                &invocation.tool_name,
                format!("HTTP {} — body: {}", status.as_u16(), excerpt),
                elapsed,
            ))
        }
    }
}

/// Serialize a JSON object as `k1=v1&k2=v2`. Naive: no URL encoding,
/// no nested-object handling. MVP is fine for flat string/number/bool
/// arguments which cover the common case.
fn build_query_string(args: &serde_json::Value) -> String {
    let Some(obj) = args.as_object() else {
        return String::new();
    };
    let mut parts = Vec::with_capacity(obj.len());
    for (k, v) in obj {
        let val = match v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Bool(b) => b.to_string(),
            serde_json::Value::Null => String::new(),
            // For arrays/objects in query params, fall back to JSON.
            other => other.to_string(),
        };
        parts.push(format!("{}={}", k, val));
    }
    parts.join("&")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str, method: &str, url: Option<&str>, auth: Option<&str>) -> ToolSpec {
        ToolSpec {
            name: name.to_string(),
            method: method.to_string(),
            url: url.map(|s| s.to_string()),
            auth: auth.map(|s| s.to_string()),
            params: None,
            output: None,
        }
    }

    #[test]
    fn build_get_request_includes_query_string() {
        let exec = HttpExecutor::new(vec![tool(
            "weather-api",
            "GET",
            Some("https://api.weather.com/v1/current"),
            None,
        )]);
        let inv = ToolInvocation::new(
            "weather-api",
            serde_json::json!({"city": "Shanghai", "units": "metric"}),
        );
        let req = exec.build_request(&inv).unwrap();
        assert_eq!(req.method, "GET");
        assert_eq!(req.url, "https://api.weather.com/v1/current?city=Shanghai&units=metric");
        assert!(req.body.is_none());
    }

    #[test]
    fn build_get_request_with_no_args_has_no_query_string() {
        let exec = HttpExecutor::new(vec![tool(
            "ping",
            "GET",
            Some("https://example.com/ping"),
            None,
        )]);
        let inv = ToolInvocation::new("ping", serde_json::json!({}));
        let req = exec.build_request(&inv).unwrap();
        assert_eq!(req.url, "https://example.com/ping");
    }

    #[test]
    fn build_post_request_json_body_and_content_type() {
        let exec = HttpExecutor::new(vec![tool(
            "search",
            "POST",
            Some("https://api.search.com/query"),
            None,
        )]);
        let inv = ToolInvocation::new(
            "search",
            serde_json::json!({"q": "rust async", "limit": 5}),
        );
        let req = exec.build_request(&inv).unwrap();
        assert_eq!(req.method, "POST");
        assert_eq!(req.url, "https://api.search.com/query");
        assert!(req.headers.iter().any(|(k, v)| k == "Content-Type" && v == "application/json"));
        let body = req.body.unwrap();
        assert!(body.contains("\"q\":\"rust async\""));
        assert!(body.contains("\"limit\":5"));
    }

    #[test]
    fn build_request_resolves_auth_header_from_env() {
        std::env::set_var("WEATHER_API_API_KEY", "key-abc");
        let exec = HttpExecutor::new(vec![tool(
            "weather-api",
            "GET",
            Some("https://api.weather.com/v1/current"),
            Some("api_key"),
        )]);
        let inv = ToolInvocation::new("weather-api", serde_json::json!({}));
        let req = exec.build_request(&inv).unwrap();
        assert!(req.headers.iter().any(|(k, v)| k == "Authorization" && v == "Bearer key-abc"));
        std::env::remove_var("WEATHER_API_API_KEY");
    }

    #[test]
    fn build_request_unknown_tool_errors() {
        let exec = HttpExecutor::new(vec![tool("a", "GET", Some("https://a"), None)]);
        let inv = ToolInvocation::new("ghost", serde_json::json!({}));
        let err = exec.build_request(&inv).unwrap_err().to_string();
        assert!(err.contains("unknown tool"));
        assert!(err.contains("ghost"));
    }

    #[test]
    fn build_request_inline_tool_errors() {
        let exec = HttpExecutor::new(vec![tool("calc", "INLINE", None, None)]);
        let inv = ToolInvocation::new("calc", serde_json::json!({"expr": "1+1"}));
        let err = exec.build_request(&inv).unwrap_err().to_string();
        assert!(err.contains("INLINE"));
    }

    #[test]
    fn build_request_no_url_errors() {
        let exec = HttpExecutor::new(vec![tool("oops", "GET", None, None)]);
        let inv = ToolInvocation::new("oops", serde_json::json!({}));
        let err = exec.build_request(&inv).unwrap_err().to_string();
        assert!(err.contains("no URL"));
    }

    #[test]
    fn curl_string_includes_method_headers_body_and_url() {
        let exec = HttpExecutor::new(vec![tool("s", "POST", Some("https://x/y"), None)]);
        let inv = ToolInvocation::new("s", serde_json::json!({"a": 1}));
        let req = exec.build_request(&inv).unwrap();
        let curl = req.to_curl();
        assert!(curl.contains("curl -X POST"));
        assert!(curl.contains("-H 'Content-Type: application/json'"));
        assert!(curl.contains("--data-raw '{\"a\":1}'"));
        assert!(curl.contains("'https://x/y'"));
    }
}