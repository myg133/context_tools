//! Tool executor layer.
//!
//! A `ToolExecutor` takes a [`ToolInvocation`] (tool name + arguments)
//! and returns a [`ToolResult`] (the response content + success/failure
//! + latency). The executor owns how the tool is actually called —
//! HTTP fetch, subprocess, MCP, etc.
//!
//! Today the module ships:
//!
//! - [`MockExecutor`] — returns canned responses keyed by tool name.
//!   Used by tests and by `ct run --mock` for offline replay.
//! - [`HttpExecutor`] — builds the HTTP request for a bound tool
//!   (URL + method + headers + body) and (in a future iteration) fires
//!   it via reqwest. For now the actual fetch is stubbed; the request
//!   construction is testable.
//! - [`AuthResolver`] — resolves `api_key` / `bearer` auth headers
//!   from environment variables by convention.
//!
//! The HTTP fetch itself lands in the next iteration (D) once we wire
//! the full tool loop together.

pub mod auth;
pub mod http;
pub mod mock;
pub mod types;

pub use auth::{AuthHeader, AuthResolver};
pub use http::{HttpExecutor, HttpRequest};
pub use mock::MockExecutor;
pub use types::{ToolInvocation, ToolResult};

use anyhow::Result;

/// The contract every tool executor implements.
///
/// `execute` is async because most implementations do I/O (HTTP fetch,
/// subprocess spawn, MCP RPC, etc.). Mock implementations can return
/// `async {}` immediately.
pub trait ToolExecutor: Send + Sync {
    /// Provider name for logging / trace tagging
    /// (e.g. `"http"`, `"mock"`, `"mcp"`).
    fn name(&self) -> &str;

    /// Run the tool and return the result. Implementations must
    /// always return a [`ToolResult`] (not an `Err`) for tool-level
    /// failures (unknown tool, 4xx, etc.) — `Err` is reserved for
    /// executor-level failures (config bug, transport setup, etc.).
    fn execute(
        &self,
        invocation: &ToolInvocation,
    ) -> impl std::future::Future<Output = Result<ToolResult>> + Send;
}