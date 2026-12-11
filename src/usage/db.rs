//! Storage + SQL aggregation for normalized usage records.
//!
//! The two tables below are **new** — the existing `runs` /
//! `conversations` / `turns` tables keep their structure and meaning
//! untouched.
//!
//! ```sql
//! CREATE TABLE usage_records (
//!   id                 INTEGER PRIMARY KEY AUTOINCREMENT,
//!   source             TEXT    NOT NULL,
//!   source_row_id      INTEGER,
//!   source_key         TEXT    NOT NULL,
//!   session_id         TEXT    NOT NULL,
//!   turn_id            TEXT,
//!   agent_name         TEXT,
//!   model              TEXT,
//!   ts_ms              INTEGER NOT NULL,
//!   input_tokens       INTEGER,
//!   output_tokens      INTEGER,
//!   reasoning_tokens   INTEGER,
//!   cache_read_tokens  INTEGER,
//!   cache_write_tokens INTEGER,
//!   latency_ms         INTEGER,
//!   UNIQUE(source, source_key)
//! );
//! ```
//!
//! The token columns are nullable on purpose: a source that did not
//! report a counter stores `NULL`, which stays distinguishable from a
//! reported `0`. Aggregations therefore wrap every counter in
//! `COALESCE(col, 0)`.
//!
//! `source_key` holds the **source-local** half of the idempotency key
//! (`row:<id>` when the source has a unique row id, otherwise
//! `session|turn|ts`). The `UNIQUE(source, source_key)` constraint
//! turns that into `source + source-local key`, which is exactly the
//! idempotency key the requirement asks for.

use anyhow::{Context, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use super::metrics::TokenTotals;
use super::{AgentSource, SessionRecord, UsageRecord};

/// The normalized usage table.
pub const USAGE_RECORDS_TABLE: &str = "usage_records";

/// The imported session metadata table.
pub const IMPORTED_SESSIONS_TABLE: &str = "imported_sessions";

/// DDL for the two new tables. Applied by [`crate::store::Store`] on
/// open; creating them does not touch the pre-existing tables.
pub(crate) const USAGE_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS usage_records (
        id                 INTEGER PRIMARY KEY AUTOINCREMENT,
        source             TEXT    NOT NULL,
        source_row_id      INTEGER,
        source_key         TEXT    NOT NULL,
        session_id         TEXT    NOT NULL,
        turn_id            TEXT,
        agent_name         TEXT,
        model              TEXT,
        ts_ms              INTEGER NOT NULL,
        input_tokens       INTEGER,
        output_tokens      INTEGER,
        reasoning_tokens   INTEGER,
        cache_read_tokens  INTEGER,
        cache_write_tokens INTEGER,
        latency_ms         INTEGER,
        UNIQUE(source, source_key)
    );
    CREATE INDEX IF NOT EXISTS idx_usage_session ON usage_records(session_id);
    CREATE INDEX IF NOT EXISTS idx_usage_ts ON usage_records(ts_ms);
    CREATE INDEX IF NOT EXISTS idx_usage_model ON usage_records(model);
    CREATE INDEX IF NOT EXISTS idx_usage_source ON usage_records(source);

    CREATE TABLE IF NOT EXISTS imported_sessions (
        source         TEXT    NOT NULL,
        session_id     TEXT    NOT NULL,
        title          TEXT,
        workspace_dir  TEXT,
        agent_name     TEXT,
        started_at_ms  INTEGER,
        imported_at_ms INTEGER NOT NULL,
        PRIMARY KEY (source, session_id)
    );
";

/// What one import did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportStats {
    /// Records the source produced.
    pub scanned: usize,
    /// Records newly written.
    pub inserted: u64,
    /// Records skipped because the idempotency key was already there.
    pub skipped: u64,
    /// Session metadata rows written.
    pub sessions: usize,
}

/// Usage of one session, aggregated in SQL.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionUsage {
    /// The source identifier (see [`AgentSource::as_str`]).
    pub source: String,
    pub session_id: String,
    /// Title, when the source provided session metadata.
    pub title: Option<String>,
    /// Agent name, when the source provided one.
    pub agent_name: Option<String>,
    /// Number of LLM calls in the session.
    pub llm_calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// input + cache_read + cache_write.
    pub prompt_tokens: u64,
    /// prompt + output + reasoning.
    pub total_tokens: u64,
    /// cache_read / prompt; `None` when the prompt is empty.
    pub cache_hit_ratio: Option<f64>,
    /// First and last call timestamp (milliseconds since the epoch).
    pub first_ts_ms: i64,
    pub last_ts_ms: i64,
}

/// Which dimension to break the usage down by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageDimension {
    /// Per calendar day (UTC).
    Day,
    /// Per model id.
    Model,
    /// Per agent name.
    Agent,
}

impl UsageDimension {
    fn key_expr(&self) -> &'static str {
        match self {
            UsageDimension::Day => {
                "strftime('%Y-%m-%d', u.ts_ms / 1000, 'unixepoch')"
            }
            UsageDimension::Model => "COALESCE(u.model, '(unknown)')",
            UsageDimension::Agent => "COALESCE(u.agent_name, '(unknown)')",
        }
    }
}

/// One bucket of a dimension breakdown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DimensionUsage {
    /// The bucket key (a date, a model id, an agent name).
    pub key: String,
    pub totals: TokenTotals,
}

/// The aggregate expressions every aggregation query shares.
///
/// `cache_hit_ratio` divides by `NULLIF(prompt, 0)`, so a group with
/// an empty prompt yields SQL `NULL` → `None` in Rust (never `0`).
///
/// The **double** `COALESCE` matters: the inner one makes every
/// *row* contribute a number instead of NULL, the outer one makes
/// the *aggregate* a number even when the table has **zero rows**
/// (SQL's `SUM()` of an empty set is NULL, not 0). Without the outer
/// one, a fresh install — whose usage table is empty — would fail to
/// read the global totals at all.
const AGG_EXPR: &str = "
    COUNT(*) AS llm_calls,
    COALESCE(SUM(COALESCE(u.input_tokens, 0)), 0) AS input_tokens,
    COALESCE(SUM(COALESCE(u.output_tokens, 0)), 0) AS output_tokens,
    COALESCE(SUM(COALESCE(u.reasoning_tokens, 0)), 0) AS reasoning_tokens,
    COALESCE(SUM(COALESCE(u.cache_read_tokens, 0)), 0) AS cache_read_tokens,
    COALESCE(SUM(COALESCE(u.cache_write_tokens, 0)), 0) AS cache_write_tokens,
    COALESCE(MIN(u.ts_ms), 0) AS first_ts_ms,
    COALESCE(MAX(u.ts_ms), 0) AS last_ts_ms,
    CAST(COALESCE(SUM(COALESCE(u.cache_read_tokens, 0)), 0) AS REAL) /
        NULLIF(COALESCE(SUM(COALESCE(u.input_tokens, 0)
                           + COALESCE(u.cache_read_tokens, 0)
                           + COALESCE(u.cache_write_tokens, 0)), 0), 0) AS cache_hit_ratio
";

/// Build the [`TokenTotals`] of an aggregate row.
fn totals_from_row(
    llm_calls: u64,
    input: u64,
    output: u64,
    reasoning: u64,
    cache_read: u64,
    cache_write: u64,
    ratio: Option<f64>,
) -> TokenTotals {
    let mut t = TokenTotals::new(
        llm_calls, input, output, reasoning, cache_read, cache_write,
    );
    // The ratio comes from the SQL expression (ratio of the summed
    // counters, not an average of per-row ratios).
    t.cache_hit_ratio = ratio;
    t
}

/// Apply the schema. Idempotent.
pub(crate) fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(USAGE_SCHEMA)
        .context("applying usage schema")?;
    Ok(())
}

/// Insert usage records, skipping the ones already present.
///
/// The idempotency key is `source + source_key` (enforced by the
/// table's unique constraint), so replaying the same import never
/// grows the table.
///
/// The conflict handling is **targeted** (`ON CONFLICT(source,
/// source_key) DO NOTHING`) rather than a blanket `INSERT OR IGNORE`:
/// the latter would also swallow NOT NULL violations, which would
/// silently drop rows and then count them as "already present" —
/// exactly the "静默丢行" the idempotency requirement forbids. With
/// the targeted form, any other constraint violation still errors
/// out.
pub(crate) fn insert_records(conn: &mut Connection, records: &[UsageRecord]) -> Result<ImportStats> {
    let mut stats = ImportStats {
        scanned: records.len(),
        ..Default::default()
    };
    if records.is_empty() {
        return Ok(stats);
    }

    let tx = conn.transaction().context("starting usage import")?;
    {
        let mut stmt = tx
            .prepare(
                "INSERT INTO usage_records (
                    source, source_row_id, source_key, session_id, turn_id,
                    agent_name, model, ts_ms,
                    input_tokens, output_tokens, reasoning_tokens,
                    cache_read_tokens, cache_write_tokens, latency_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT(source, source_key) DO NOTHING",
            )
            .context("preparing usage insert")?;
        for rec in records {
            let changed = stmt
                .execute(params![
                    rec.source.as_str(),
                    rec.source_row_id,
                    rec.source_key(),
                    rec.session_id,
                    rec.turn_id,
                    rec.agent_name,
                    rec.model,
                    rec.ts_ms,
                    rec.input_tokens.map(|v| v as i64),
                    rec.output_tokens.map(|v| v as i64),
                    rec.reasoning_tokens.map(|v| v as i64),
                    rec.cache_read_tokens.map(|v| v as i64),
                    rec.cache_write_tokens.map(|v| v as i64),
                    rec.latency_ms.map(|v| v as i64),
                ])
                .context("inserting usage record")?;
            if changed > 0 {
                stats.inserted += 1;
            } else {
                stats.skipped += 1;
            }
        }
    }
    tx.commit().context("committing usage import")?;
    Ok(stats)
}

/// Insert (or refresh) the session metadata of an import.
pub(crate) fn insert_sessions(conn: &mut Connection, sessions: &[SessionRecord]) -> Result<usize> {
    if sessions.is_empty() {
        return Ok(0);
    }
    let now = chrono::Utc::now().timestamp_millis();
    let tx = conn.transaction().context("starting session import")?;
    {
        let mut stmt = tx
            .prepare(
                "INSERT OR REPLACE INTO imported_sessions (
                    source, session_id, title, workspace_dir, agent_name,
                    started_at_ms, imported_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .context("preparing session insert")?;
        for s in sessions {
            stmt.execute(params![
                s.source.as_str(),
                s.session_id,
                s.title,
                s.workspace_dir,
                s.agent_name,
                s.started_at_ms,
                now,
            ])
            .context("inserting session record")?;
        }
    }
    tx.commit().context("committing session import")?;
    Ok(sessions.len())
}

/// Per-session usage, aggregated in SQL.
pub(crate) fn session_totals(conn: &Connection, limit: Option<u32>) -> Result<Vec<SessionUsage>> {
    let sql = format!(
        "SELECT u.source, u.session_id, s.title, s.agent_name, {AGG_EXPR}
         FROM usage_records u
         LEFT JOIN imported_sessions s
           ON s.source = u.source AND s.session_id = u.session_id
         GROUP BY u.source, u.session_id
         ORDER BY SUM(COALESCE(u.input_tokens, 0)
                      + COALESCE(u.cache_read_tokens, 0)
                      + COALESCE(u.cache_write_tokens, 0)
                      + COALESCE(u.output_tokens, 0)
                      + COALESCE(u.reasoning_tokens, 0)) DESC, u.session_id ASC"
    );
    let mut stmt = conn.prepare(&sql).context("preparing session totals")?;
    let rows = stmt
        .query_map([], |row| {
            let source: String = row.get(0)?;
            let session_id: String = row.get(1)?;
            let title: Option<String> = row.get(2)?;
            let agent_name: Option<String> = row.get(3)?;
            let llm_calls: i64 = row.get(4)?;
            let input: i64 = row.get(5)?;
            let output: i64 = row.get(6)?;
            let reasoning: i64 = row.get(7)?;
            let cache_read: i64 = row.get(8)?;
            let cache_write: i64 = row.get(9)?;
            let first_ts_ms: i64 = row.get(10)?;
            let last_ts_ms: i64 = row.get(11)?;
            let ratio: Option<f64> = row.get(12)?;
            Ok(SessionUsage {
                source,
                session_id,
                title,
                agent_name,
                llm_calls: llm_calls as u64,
                input_tokens: input as u64,
                output_tokens: output as u64,
                reasoning_tokens: reasoning as u64,
                cache_read_tokens: cache_read as u64,
                cache_write_tokens: cache_write as u64,
                prompt_tokens: 0,
                total_tokens: 0,
                cache_hit_ratio: ratio,
                first_ts_ms,
                last_ts_ms,
            })
        })
        .context("querying session totals")?;

    let mut out: Vec<SessionUsage> = Vec::new();
    for r in rows {
        let mut s = r?;
        let prompt = super::metrics::prompt_tokens(
            s.input_tokens,
            s.cache_read_tokens,
            s.cache_write_tokens,
        );
        s.total_tokens = super::metrics::total_tokens(prompt, s.output_tokens, s.reasoning_tokens);
        s.prompt_tokens = prompt;
        out.push(s);
    }
    if let Some(limit) = limit {
        out.truncate(limit as usize);
    }
    Ok(out)
}

/// Global usage totals, aggregated in SQL.
pub(crate) fn global_totals(conn: &Connection) -> Result<TokenTotals> {
    let sql = format!("SELECT {AGG_EXPR} FROM usage_records u");
    let mut stmt = conn.prepare(&sql).context("preparing global totals")?;
    let mut rows = stmt.query([]).context("querying global totals")?;
    let totals = match rows.next()? {
        Some(row) => {
            let llm_calls: i64 = row.get(0)?;
            let input: i64 = row.get(1)?;
            let output: i64 = row.get(2)?;
            let reasoning: i64 = row.get(3)?;
            let cache_read: i64 = row.get(4)?;
            let cache_write: i64 = row.get(5)?;
            let ratio: Option<f64> = row.get(8)?;
            totals_from_row(
                llm_calls as u64,
                input as u64,
                output as u64,
                reasoning as u64,
                cache_read as u64,
                cache_write as u64,
                ratio,
            )
        }
        None => TokenTotals::default(),
    };
    Ok(totals)
}

/// Usage broken down by day, model or agent — aggregated in SQL.
pub(crate) fn dimension_totals(
    conn: &Connection,
    dim: UsageDimension,
) -> Result<Vec<DimensionUsage>> {
    let sql = format!(
        "SELECT {key} AS bucket, {AGG_EXPR}
         FROM usage_records u
         GROUP BY bucket
         ORDER BY bucket ASC",
        key = dim.key_expr()
    );
    let mut stmt = conn.prepare(&sql).context("preparing dimension totals")?;
    let rows = stmt
        .query_map([], |row| {
            let key: String = row.get(0)?;
            let llm_calls: i64 = row.get(1)?;
            let input: i64 = row.get(2)?;
            let output: i64 = row.get(3)?;
            let reasoning: i64 = row.get(4)?;
            let cache_read: i64 = row.get(5)?;
            let cache_write: i64 = row.get(6)?;
            let ratio: Option<f64> = row.get(9)?;
            Ok(DimensionUsage {
                key,
                totals: totals_from_row(
                    llm_calls as u64,
                    input as u64,
                    output as u64,
                    reasoning as u64,
                    cache_read as u64,
                    cache_write as u64,
                    ratio,
                ),
            })
        })
        .context("querying dimension totals")?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

/// How many usage records are stored?
pub(crate) fn count_records(conn: &Connection) -> Result<i64> {
    let n = conn
        .query_row(&format!("SELECT COUNT(*) FROM {USAGE_RECORDS_TABLE}"), [], |r| {
            r.get(0)
        })
        .context("counting usage records")?;
    Ok(n)
}

/// The source identifiers currently present in the table.
pub(crate) fn sources(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT DISTINCT source FROM {USAGE_RECORDS_TABLE} ORDER BY source ASC"
        ))
        .context("preparing sources query")?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .context("querying sources")?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

/// The `AgentSource` matching a stored source id, if any.
pub fn agent_source_from_id(id: &str) -> Option<AgentSource> {
    match id {
        "mcode_runtime" => Some(AgentSource::MCodeRuntimeDb),
        "self" => Some(AgentSource::SelfRuns),
        _ => None,
    }
}

