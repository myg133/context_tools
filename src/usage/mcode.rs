//! Adapter for MCode's own runtime database.
//!
//! The source is `~/.minimax/v2/sqlite/runtime-state.sqlite`, whose
//! `local_runtime_token_usage` table carries one row per LLM call with
//! the six token counters already split apart (`input_tokens` and
//! `cache_read_tokens` are accounted separately there — unlike the
//! OpenAI-style `prompt_tokens`, which *includes* the cached part).
//! That is exactly why the imported numbers need no conversion: they
//! are one-to-one with the normalized model.
//!
//! ## Read-only guarantees
//!
//! The source is opened with [`rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY`]
//! and the adapter never issues a write statement. Two independent
//! pieces of evidence back this up: the source file's size and mtime
//! are unchanged after a scan, and a write statement on the very same
//! connection fails with SQLite's `ReadOnly` error.
//!
//! ## Columns that are never read
//!
//! * `raw` — may contain the request/response verbatim. The adapter
//!   only ever keeps usage numbers and metadata.
//! * the source's monetary column — this module is token-only and
//!   deliberately does not select it.
//!
//! ## Schema tolerance
//!
//! The source schema changes between MCode versions. A missing column
//! is not an error: the adapter substitutes `NULL` for it, so the
//! field lands as `None` instead of panicking.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags};

use super::{AgentSource, SessionRecord, UsageRecord, UsageSource};

/// The table holding one row per LLM call.
const USAGE_TABLE: &str = "local_runtime_token_usage";

/// The table holding session metadata.
const SESSIONS_TABLE: &str = "local_runtime_sessions";

/// The columns read from the usage table, in SELECT order.
///
/// ⚠ `raw` and the source's monetary column are deliberately absent:
/// neither the request/response text nor any monetary value ever
/// enters the normalized layer.
const USAGE_COLUMNS: &[&str] = &[
    "id",
    "session_id",
    "agent_name",
    "turn_id",
    "model",
    "ts",
    "input_tokens",
    "output_tokens",
    "reasoning_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
];

/// The columns read from the session table, in SELECT order.
const SESSION_COLUMNS: &[&str] = &[
    "session_id",
    "title",
    "workspace_dir",
    "agent_name",
    "created_at_ms",
];

/// Read-only adapter for MCode's runtime database.
#[derive(Debug, Clone)]
pub struct MCodeRuntimeDb {
    path: PathBuf,
}

impl MCodeRuntimeDb {
    /// Point the adapter at a database file.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The default location of MCode's runtime database.
    pub fn default_path() -> PathBuf {
        match dirs::home_dir() {
            Some(home) => home
                .join(".minimax")
                .join("v2")
                .join("sqlite")
                .join("runtime-state.sqlite"),
            None => PathBuf::from(".minimax/v2/sqlite/runtime-state.sqlite"),
        }
    }

    /// The database file this adapter reads.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Open the source database **read-only**.
    ///
    /// This is the only way the adapter opens the source — there is no
    /// read-write code path to fall into by accident.
    pub fn open_read_only(path: &Path) -> Result<Connection> {
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| format!("opening {} read-only", path.display()))
    }

    /// How many rows the source usage table holds.
    pub fn source_row_count(&self) -> Result<i64> {
        let conn = Self::open_read_only(&self.path)?;
        if table_columns(&conn, USAGE_TABLE)?.is_empty() {
            return Ok(0);
        }
        let n = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM {USAGE_TABLE}"),
                [],
                |r| r.get(0),
            )
            .context("counting source usage rows")?;
        Ok(n)
    }
}

impl UsageSource for MCodeRuntimeDb {
    fn id(&self) -> AgentSource {
        AgentSource::MCodeRuntimeDb
    }

    fn scan(&self) -> Result<Vec<UsageRecord>> {
        let conn = Self::open_read_only(&self.path)?;

        let present = table_columns(&conn, USAGE_TABLE)?;
        if present.is_empty() {
            // The source table does not exist (older/newer MCode
            // version) — there is nothing to import, and that is not
            // an error.
            return Ok(Vec::new());
        }

        // Build the SELECT, substituting NULL for absent columns so a
        // schema change degrades to "field unknown" instead of an
        // error.
        let mut select = Vec::with_capacity(USAGE_COLUMNS.len());
        for col in USAGE_COLUMNS {
            if present.iter().any(|c| c == col) {
                select.push((*col).to_string());
            } else {
                select.push(format!("NULL AS {col}"));
            }
        }
        let sql = format!("SELECT {} FROM {USAGE_TABLE}", select.join(", "));

        let mut stmt = conn.prepare(&sql).context("preparing usage scan")?;
        let mut rows = stmt.query([]).context("querying usage scan")?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().context("reading usage row")? {
            let id = opt_i64(&row.get::<_, Option<Value>>(0)?);
            let session_id = opt_string(&row.get::<_, Option<Value>>(1)?);
            let agent_name = opt_string(&row.get::<_, Option<Value>>(2)?);
            let turn_id = opt_string(&row.get::<_, Option<Value>>(3)?);
            let model = opt_string(&row.get::<_, Option<Value>>(4)?);
            let ts = opt_ts_ms(&row.get::<_, Option<Value>>(5)?);
            let input_tokens = opt_u64(&row.get::<_, Option<Value>>(6)?);
            let output_tokens = opt_u64(&row.get::<_, Option<Value>>(7)?);
            let reasoning_tokens = opt_u64(&row.get::<_, Option<Value>>(8)?);
            let cache_read_tokens = opt_u64(&row.get::<_, Option<Value>>(9)?);
            let cache_write_tokens = opt_u64(&row.get::<_, Option<Value>>(10)?);

            out.push(UsageRecord {
                source: AgentSource::MCodeRuntimeDb,
                source_row_id: id,
                session_id: session_id.unwrap_or_default(),
                turn_id,
                agent_name,
                model,
                ts_ms: ts,
                input_tokens,
                output_tokens,
                reasoning_tokens,
                cache_read_tokens,
                cache_write_tokens,
                latency_ms: None,
            });
        }
        Ok(out)
    }

    fn sessions(&self) -> Result<Vec<SessionRecord>> {
        let conn = Self::open_read_only(&self.path)?;

        let present = table_columns(&conn, SESSIONS_TABLE)?;
        if present.is_empty() {
            return Ok(Vec::new());
        }

        let mut select = Vec::with_capacity(SESSION_COLUMNS.len());
        for col in SESSION_COLUMNS {
            if present.iter().any(|c| c == col) {
                select.push((*col).to_string());
            } else {
                select.push(format!("NULL AS {col}"));
            }
        }
        let sql = format!("SELECT {} FROM {SESSIONS_TABLE}", select.join(", "));

        let mut stmt = conn.prepare(&sql).context("preparing session scan")?;
        let mut rows = stmt.query([]).context("querying session scan")?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().context("reading session row")? {
            let session_id = opt_string(&row.get::<_, Option<Value>>(0)?);
            let Some(session_id) = session_id else {
                // A session without an id cannot be keyed — skip it.
                continue;
            };
            let title = opt_string(&row.get::<_, Option<Value>>(1)?);
            let workspace_dir = opt_string(&row.get::<_, Option<Value>>(2)?);
            let agent_name = opt_string(&row.get::<_, Option<Value>>(3)?);
            let started_at_ms = opt_i64(&row.get::<_, Option<Value>>(4)?).unwrap_or(0);

            out.push(SessionRecord {
                source: AgentSource::MCodeRuntimeDb,
                session_id,
                title,
                workspace_dir,
                agent_name,
                started_at_ms,
            });
        }
        Ok(out)
    }
}

/// The column names of a table. An empty vec means the table does not
/// exist.
fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    // The name always comes from a constant in this module, but the
    // check keeps the PRAGMA interpolation obviously safe.
    debug_assert!(
        table
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_'),
        "table name must be a plain identifier"
    );
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .context("preparing table_info")?;
    let mut rows = stmt.query([]).context("querying table_info")?;
    let mut cols = Vec::new();
    while let Some(row) = rows.next().context("reading table_info row")? {
        let name: String = row.get(1).context("reading column name")?;
        cols.push(name);
    }
    Ok(cols)
}

/// Read an integer-ish column.
fn opt_i64(v: &Option<Value>) -> Option<i64> {
    match v {
        Some(Value::Integer(i)) => Some(*i),
        Some(Value::Real(f)) => Some(*f as i64),
        Some(Value::Text(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// Read a counter column (never negative).
fn opt_u64(v: &Option<Value>) -> Option<u64> {
    opt_i64(v).and_then(|i| u64::try_from(i).ok())
}

/// Read a text column.
fn opt_string(v: &Option<Value>) -> Option<String> {
    match v {
        Some(Value::Text(s)) => Some(s.clone()),
        Some(Value::Integer(i)) => Some(i.to_string()),
        _ => None,
    }
}

/// Read a timestamp column. The source stores epoch milliseconds; a
/// text timestamp (ISO 8601) is accepted as well.
fn opt_ts_ms(v: &Option<Value>) -> i64 {
    match v {
        Some(Value::Integer(i)) => *i,
        Some(Value::Real(f)) => *f as i64,
        Some(Value::Text(s)) => match s.trim().parse::<i64>() {
            Ok(ms) => ms,
            Err(_) => chrono::DateTime::parse_from_rfc3339(s)
                .map(|d| d.timestamp_millis())
                .unwrap_or(0),
        },
        _ => 0,
    }
}
