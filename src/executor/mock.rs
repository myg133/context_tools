//! Mock executor — returns canned responses keyed by tool name.
//!
//! Useful for:
//! - Tests that need deterministic tool output without standing up
//!   an HTTP server.
//! - `ct run --mock` for offline replay of a design.
//! - Trace replay — feeding canned tool outputs back through the
//!   assembler to regenerate a `Trace` without re-running the LLM.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::Result;

use super::types::{ToolInvocation, ToolResult};
use super::ToolExecutor;

/// In-memory executor with canned responses.
///
/// Construct with `MockExecutor::new()` and populate via
/// [`MockExecutor::with_response`]. Unknown tools return a failure
/// result (not an error) so the trace records the miss gracefully.
#[derive(Debug, Clone, Default)]
pub struct MockExecutor {
    responses: HashMap<String, String>,
    /// Synthetic latency added to every successful response. `0`
    /// means "instant" (tests usually want this).
    pub simulated_latency: Duration,
}

impl MockExecutor {
    pub fn new() -> Self {
        Self {
            responses: HashMap::new(),
            simulated_latency: Duration::ZERO,
        }
    }

    /// Register a canned response for a tool name. Builder-style.
    pub fn with_response(mut self, tool_name: impl Into<String>, content: impl Into<String>) -> Self {
        self.responses.insert(tool_name.into(), content.into());
        self
    }

    /// Register a canned response in-place.
    pub fn register(&mut self, tool_name: impl Into<String>, content: impl Into<String>) {
        self.responses.insert(tool_name.into(), content.into());
    }
}

impl ToolExecutor for MockExecutor {
    fn name(&self) -> &str {
        "mock"
    }

    async fn execute(&self, invocation: &ToolInvocation) -> Result<ToolResult> {
        let start = Instant::now();
        // Honor simulated latency (tests can set this if they want to
        // observe timing-sensitive behavior). Async-friendly version
        // uses tokio::time::sleep when available; the std version is
        // fine for short delays.
        if !self.simulated_latency.is_zero() {
            std::thread::sleep(self.simulated_latency);
        }

        let result = match self.responses.get(&invocation.tool_name) {
            Some(content) => ToolResult::success(
                &invocation.tool_name,
                content.clone(),
                start.elapsed().as_millis() as u64,
            ),
            None => ToolResult::failure(
                &invocation.tool_name,
                format!("no mock response registered for tool '{}'", invocation.tool_name),
                start.elapsed().as_millis() as u64,
            ),
        };
        Ok(result)
    }
}