//! Token usage analysis — one normalized model for "how many tokens did
//! this agent session burn, and where did they go".
//!
//! # Scope
//!
//! This module is **token-only**. There is deliberately no monetary
//! field, no unit-value table and no value-weighted aggregation
//! anywhere in it — the metric set is fixed to the six token classes
//! plus the derived prompt/total counters and the cache hit ratio.
//!
//! # Layers
//!
//! ```text
//! external source (read-only)      normalized layer        storage
//! ─────────────────────────────     ────────────────────    ─────────────
//! MCode runtime-state.sqlite  ┐
//!   local_runtime_token_usage  │   UsageRecord / SessionRecord   usage_records
//!   local_runtime_sessions     ├──► UsageSource trait ──►        imported_sessions
//! this tool's own runs       ──┘                                (SQL aggregation)
//! ```
//!
//! Every source produces the **same** [`UsageRecord`] shape, so
//! "my own sessions" and "imported sessions" land in one table and can
//! be aggregated side by side.

pub mod db;
pub mod mcode;
pub mod metrics;
pub mod self_runs;

use anyhow::Result;
use serde::{Deserialize, Serialize};

pub use db::{DimensionUsage, ImportStats, SessionUsage, UsageDimension};
pub use mcode::MCodeRuntimeDb;
pub use metrics::{cache_hit_ratio, prompt_tokens, total_tokens, TokenTotals};
pub use self_runs::SelfRuns;

/// Which agent runtime a usage record came from.
///
/// The variant's `as_str` form is the stable identifier written to the
/// database and used as the first half of every idempotency key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentSource {
    /// MCode's own runtime database (`runtime-state.sqlite`).
    MCodeRuntimeDb,
    /// This tool's own runs (`~/.ct/runs.db`).
    SelfRuns,
}

impl AgentSource {
    /// Stable identifier used in the database and in idempotency keys.
    pub fn as_str(&self) -> &'static str {
        match self {
            AgentSource::MCodeRuntimeDb => "mcode_runtime",
            AgentSource::SelfRuns => "self",
        }
    }
}

impl std::fmt::Display for AgentSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One LLM call's token usage, normalized across sources.
///
/// Every source (this tool's own runs, MCode's runtime database, …)
/// produces records with **exactly** this field set, so they can be
/// stored in one table and compared directly.
///
/// The five token fields are `Option`: `None` means "the source did not
/// report this", which is deliberately different from `Some(0)`
/// ("the source reported zero"). Collapsing the two would make the
/// cache hit ratio meaningless.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageRecord {
    /// Which runtime produced this record.
    pub source: AgentSource,
    /// The source database's own row id, when it has one. It is the
    /// second half of the idempotency key (MCode's usage table has a
    /// unique `id`).
    pub source_row_id: Option<i64>,
    /// The session this call belongs to.
    pub session_id: String,
    /// The turn (or LLM call) within the session.
    pub turn_id: Option<String>,
    /// The agent that made the call, when the source names one.
    pub agent_name: Option<String>,
    /// The model id, when the source names one. External sources may
    /// report `NULL` here.
    pub model: Option<String>,
    /// Timestamp in milliseconds since the epoch.
    pub ts_ms: i64,
    /// New input tokens — the part of the prompt that was *not* served
    /// from a cache.
    pub input_tokens: Option<u64>,
    /// Output tokens.
    pub output_tokens: Option<u64>,
    /// Reasoning tokens.
    pub reasoning_tokens: Option<u64>,
    /// Tokens served from the provider's prompt cache.
    pub cache_read_tokens: Option<u64>,
    /// Tokens written to the provider's prompt cache.
    pub cache_write_tokens: Option<u64>,
    /// Round-trip latency, when the source measures it.
    pub latency_ms: Option<u64>,
}

impl UsageRecord {
    /// The idempotency key of this record.
    ///
    /// Sources with a unique row id use `source + row id`; sources
    /// without one fall back to `source + session + turn + timestamp`.
    /// The `source` half is applied by the database's unique
    /// constraint, so [`UsageRecord::source_key`] carries only the
    /// source-local part.
    pub fn source_key(&self) -> String {
        match self.source_row_id {
            Some(id) => format!("row:{id}"),
            None => format!(
                "{}|{}|{}",
                self.session_id,
                self.turn_id.as_deref().unwrap_or(""),
                self.ts_ms
            ),
        }
    }

    /// Prompt tokens = input + cache_read + cache_write.
    pub fn prompt_tokens(&self) -> u64 {
        metrics::prompt_tokens(
            self.input_tokens.unwrap_or(0),
            self.cache_read_tokens.unwrap_or(0),
            self.cache_write_tokens.unwrap_or(0),
        )
    }

    /// Total tokens = prompt + output + reasoning.
    pub fn total_tokens(&self) -> u64 {
        metrics::total_tokens(
            self.prompt_tokens(),
            self.output_tokens.unwrap_or(0),
            self.reasoning_tokens.unwrap_or(0),
        )
    }

    /// cache_read / prompt. `None` when the prompt is empty — an
    /// unknown ratio must not be reported as 0%.
    pub fn cache_hit_ratio(&self) -> Option<f64> {
        metrics::cache_hit_ratio(self.cache_read_tokens.unwrap_or(0), self.prompt_tokens())
    }
}

/// A session's metadata. The usage itself is aggregated from
/// [`UsageRecord`]s — it is not duplicated here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionRecord {
    pub source: AgentSource,
    pub session_id: String,
    /// Human-readable session title, when the source has one.
    pub title: Option<String>,
    /// The workspace the session ran in, when the source has one.
    pub workspace_dir: Option<String>,
    pub agent_name: Option<String>,
    /// When the session started (milliseconds since the epoch).
    pub started_at_ms: i64,
}

/// A source of token usage records.
///
/// Implementations **must** be read-only with respect to the source
/// they read: scanning must never write to the source database or its
/// directory.
pub trait UsageSource {
    /// Which runtime this source is.
    fn id(&self) -> AgentSource;

    /// Scan the source and produce normalized records.
    fn scan(&self) -> Result<Vec<UsageRecord>>;

    /// Optional session metadata. Sources without it return an empty
    /// list.
    fn sessions(&self) -> Result<Vec<SessionRecord>> {
        Ok(Vec::new())
    }
}
