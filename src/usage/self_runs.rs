//! Adapter for this tool's **own** runs.
//!
//! This tool writes its own usage into the normalized table while the
//! run happens (see [`crate::tool_loop`]) — the six token counters come
//! straight from the provider response, not from a later re-parse.
//!
//! This adapter is the **backfill** path: it reads the runs that were
//! stored before that write path existed (or that were stored by a
//! build without it) back out of `trace_json`. It is a supplement, not
//! the primary path.

use anyhow::{Context, Result};

use crate::llm::types::Usage;
use crate::store::Store;
use crate::trace::{Step, Trace};

use super::{AgentSource, UsageRecord, UsageSource};

/// Reads this tool's own runs back into normalized usage records.
#[derive(Debug, Clone)]
pub struct SelfRuns {
    store: Store,
}

impl SelfRuns {
    /// Read the runs of an open store.
    pub fn new(store: Store) -> Self {
        Self { store }
    }

    /// The session id used for a run's usage records.
    pub fn session_id_for_run(run_id: i64) -> String {
        format!("run-{run_id}")
    }

    /// Build the normalized record of one LLM call.
    ///
    /// This is the shape the runtime write path produces as well, so a
    /// backfill of an already-recorded run does not duplicate it.
    pub fn record_from_usage(
        run_id: i64,
        model: &str,
        step_index: usize,
        timestamp: &str,
        latency_ms: u64,
        usage: &Usage,
    ) -> UsageRecord {
        UsageRecord {
            source: AgentSource::SelfRuns,
            source_row_id: None,
            session_id: SelfRuns::session_id_for_run(run_id),
            turn_id: Some(format!("step-{step_index}")),
            agent_name: None,
            model: Some(model.to_string()),
            ts_ms: parse_timestamp_ms(timestamp),
            input_tokens: usage.input_tokens.map(|v| v as u64),
            output_tokens: usage.output_tokens.map(|v| v as u64),
            reasoning_tokens: usage.reasoning_tokens.map(|v| v as u64),
            cache_read_tokens: usage.cache_read_tokens.map(|v| v as u64),
            cache_write_tokens: usage.cache_write_tokens.map(|v| v as u64),
            latency_ms: Some(latency_ms),
        }
    }

    /// Build the normalized record of one recorded step.
    ///
    /// Returns `None` for steps that carry no usage at all (tool
    /// executions). Steps recorded before the six-counter split only
    /// have the three provider counters — the prompt then counts as
    /// new input, exactly like a provider that reported no cache split.
    pub fn record_from_step(run_id: i64, model: &str, step: &Step) -> Option<UsageRecord> {
        let has_usage = step.prompt_tokens.is_some()
            || step.completion_tokens.is_some()
            || step.input_tokens.is_some();
        if !has_usage {
            return None;
        }
        Some(UsageRecord {
            source: AgentSource::SelfRuns,
            source_row_id: None,
            session_id: SelfRuns::session_id_for_run(run_id),
            turn_id: Some(format!("step-{}", step.step_index)),
            agent_name: None,
            model: Some(model.to_string()),
            ts_ms: parse_timestamp_ms(&step.timestamp),
            input_tokens: step.input_tokens.or(step.prompt_tokens).map(|v| v as u64),
            output_tokens: step.completion_tokens.map(|v| v as u64),
            reasoning_tokens: step.reasoning_tokens.map(|v| v as u64),
            cache_read_tokens: step.cache_read_tokens.map(|v| v as u64),
            cache_write_tokens: step.cache_write_tokens.map(|v| v as u64),
            latency_ms: Some(step.latency_ms),
        })
    }
}

impl UsageSource for SelfRuns {
    fn id(&self) -> AgentSource {
        AgentSource::SelfRuns
    }

    fn scan(&self) -> Result<Vec<UsageRecord>> {
        let runs = self.store.list_runs(u32::MAX).context("listing runs")?;
        let mut out = Vec::new();
        for run in runs {
            // A row with an unreadable trace is skipped rather than
            // failing the whole backfill.
            let Ok(trace) = serde_json::from_str::<Trace>(&run.trace_json) else {
                continue;
            };
            for step in &trace.steps {
                if let Some(rec) = SelfRuns::record_from_step(run.id, &trace.model, step) {
                    out.push(rec);
                }
            }
        }
        Ok(out)
    }
}

/// Parse an ISO 8601 timestamp into milliseconds since the epoch.
pub fn parse_timestamp_ms(timestamp: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(timestamp)
        .map(|d| d.timestamp_millis())
        .unwrap_or(0)
}
