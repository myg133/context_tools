//! SQLite-backed persistence for [`Trace`] runs.
//!
//! Each successful [`crate::tool_loop::ToolLoop::run`] invocation can
//! be saved as a `RunRecord`. The store keeps the full trace JSON
//! so the History panel can re-load any past run byte-for-byte
//! (minus the timestamp field, which is when the load happens).
//!
//! ## Storage location
//!
//! `~/.ct/runs.db` — cross-platform, local-first. The directory is
//! created on first open. To override (e.g. for tests or per-project
//! isolation) pass a custom path to [`Store::open`].
//!
//! ## Concurrency
//!
//! rusqlite is single-writer / many-reader at the SQLite level. We
//! enable WAL mode for better concurrent read performance and wrap
//! the `Connection` in a `std::sync::Mutex` so the store can be
//! cloned across threads (e.g. the Tauri command handler runs the
//! loop on a Tokio task; the `Future` must be `Send`). All locks
//! are short — a single statement or transaction — and never held
//! across an `.await`.
//!
//! ## API key safety
//!
//! The store deliberately does NOT persist the LLM API key. The
//! `RunRecord` schema has no place for it; the API key is in-process
//! only.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::trace::Trace;

/// Default location for the runs database.
pub fn default_db_path() -> PathBuf {
    if let Some(home) = dirs::home_dir() {
        home.join(".ct").join("runs.db")
    } else {
        PathBuf::from(".ct/runs.db")
    }
}

/// A denormalized record for one past run. The full `trace_json` is
/// stored as a string blob (rather than decomposed into columns) so
/// the History panel can load it byte-identical to the live trace.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: i64,
    pub design_name: String,
    pub design_path: String,
    pub model: String,
    pub user_input: String,
    pub final_response: String,
    pub total_tokens: u32,
    pub llm_total_tokens: u64,
    /// ISO 8601 UTC.
    pub timestamp: String,
    /// Full [`Trace`] serialized as JSON.
    pub trace_json: String,
}

/// Lightweight summary used for the conversations sidebar. Holds just
/// enough to render an item; turns are loaded on demand via
/// [`Store::get_turns`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationSummary {
    pub id: i64,
    pub design_path: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    pub model: String,
    /// Number of turns (user + assistant combined).
    pub turn_count: u32,
}

/// One turn in a conversation. `trace_json` is `Some` for assistant
/// turns (the full Trace at the time of the turn), `None` for user
/// turns.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TurnRecord {
    pub id: i64,
    pub conversation_id: i64,
    pub role: String,
    pub content: String,
    pub turn_index: u32,
    pub timestamp: String,
    pub trace_json: Option<String>,
}

/// SQLite-backed store. Clone is cheap: the underlying `Connection`
/// is wrapped in `Arc<Mutex<Connection>>` so multiple handles can share
/// one open DB across threads (the Tauri command handler runs on a
/// Tokio task; `Mutex<T>` is `Send + Sync` whenever `T` is `Send`,
/// which `Connection` is).
#[derive(Debug, Clone)]
pub struct Store {
    conn: std::sync::Arc<std::sync::Mutex<Connection>>,
    path: std::sync::Arc<PathBuf>,
}

impl Store {
    /// Open (or create) the database at `path`. Creates parent
    /// directories if needed. Enables WAL mode.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("creating parent dir for store at {}", path.display())
            })?;
        }
        let conn = Connection::open(&path)
            .with_context(|| format!("opening store at {}", path.display()))?;
        // WAL mode for better concurrent reads; safe for local-first
        // desktop use (no remote connections).
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;",
        )
        .context("setting pragmas")?;
        let store = Self {
            conn: std::sync::Arc::new(std::sync::Mutex::new(conn)),
            path: std::sync::Arc::new(path),
        };
        store.migrate()?;
        Ok(store)
    }

    /// Open the store at the default location (`~/.ct/runs.db`).
    pub fn open_default() -> Result<Self> {
        Self::open(default_db_path())
    }

    /// Where is this store on disk?
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Acquire the underlying connection lock. Used by [`crate::multi_turn`]
    /// internally and exposed as `pub(crate)` so callers in this crate
    /// can run raw SQL when the typed helpers aren't enough.
    ///
    /// Returns a `MutexGuard` that releases on drop. All internal
    /// query methods route through this. If another thread panicked
    /// while holding the lock, the poison is irrelevant here — SQLite
    /// rolls back any implicit transaction on panic, so we always see
    /// a clean connection.
    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Apply schema migrations. Idempotent. Currently only v1 exists.
    fn migrate(&self) -> Result<()> {
        self.lock()
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS runs (
                    id              INTEGER PRIMARY KEY AUTOINCREMENT,
                    design_name     TEXT    NOT NULL,
                    design_path     TEXT    NOT NULL,
                    model           TEXT    NOT NULL,
                    user_input      TEXT    NOT NULL,
                    final_response  TEXT    NOT NULL,
                    total_tokens    INTEGER NOT NULL,
                    llm_total_tokens INTEGER NOT NULL,
                    timestamp       TEXT    NOT NULL,
                    trace_json      TEXT    NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_runs_timestamp ON runs(timestamp DESC);

                -- Multi-turn conversations (one per design, multiple per design).
                -- v0.5.0: the REPL tab persists here so chats survive restarts.
                CREATE TABLE IF NOT EXISTS conversations (
                    id              INTEGER PRIMARY KEY AUTOINCREMENT,
                    design_path     TEXT    NOT NULL,
                    title           TEXT    NOT NULL,
                    created_at      TEXT    NOT NULL,
                    updated_at      TEXT    NOT NULL,
                    -- Snapshot of the model id used by the most recent turn.
                    -- Surfaced in the conversation list so users see which
                    -- model the chat was running against.
                    model           TEXT    NOT NULL DEFAULT ''
                );
                CREATE INDEX IF NOT EXISTS idx_conv_design_updated
                    ON conversations(design_path, updated_at DESC);

                -- Individual turns (user or assistant) within a conversation.
                -- `trace_json` is set on assistant turns when the loop completes,
                -- and is NULL on user turns. `turn_index` is 0-based and orders
                -- assistant + user pairs the way they happened.
                CREATE TABLE IF NOT EXISTS turns (
                    id              INTEGER PRIMARY KEY AUTOINCREMENT,
                    conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
                    role            TEXT    NOT NULL,
                    content         TEXT    NOT NULL,
                    turn_index      INTEGER NOT NULL,
                    timestamp       TEXT    NOT NULL,
                    -- Populated on assistant turns only — snapshot of the full
                    -- Trace at the time of this turn.
                    trace_json      TEXT
                );
                CREATE INDEX IF NOT EXISTS idx_turns_conv_index
                    ON turns(conversation_id, turn_index);",
            )
            .context("applying schema migrations")?;

        // Normalized token usage tables. These are **new** — the three
        // tables above keep their structure and meaning untouched.
        crate::usage::db::migrate(&self.lock())?;
        Ok(())
    }

    /// Save a completed run. Returns the newly-assigned `id`.
    ///
    /// - `design_path`: the file path the design was loaded from
    ///   (informational; the trace itself contains the resolved
    ///   design).
    /// - `final_response`: the model's last assistant message text.
    /// - `trace_json`: the full [`Trace`] serialized (typically via
    ///   `serde_json::to_string`).
    pub fn save_run(
        &self,
        design_name: &str,
        design_path: &str,
        model: &str,
        user_input: &str,
        final_response: &str,
        total_tokens: u32,
        llm_total_tokens: u64,
        timestamp: &str,
        trace_json: &str,
    ) -> Result<i64> {
        let new_id = {
            let conn = self.lock();
            conn.execute(
                "INSERT INTO runs (
                    design_name, design_path, model, user_input,
                    final_response, total_tokens, llm_total_tokens,
                    timestamp, trace_json
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    design_name,
                    design_path,
                    model,
                    user_input,
                    final_response,
                    total_tokens,
                    llm_total_tokens as i64,
                    timestamp,
                    trace_json,
                ],
            )
            .context("inserting run record")?;
            conn.last_insert_rowid()
        };
        Ok(new_id)
    }

    /// Convenience: save a [`Trace`] directly. Computes the
    /// denormalized fields from the trace.
    pub fn save_trace(
        &self,
        design_path: &str,
        final_response: &str,
        trace: &Trace,
    ) -> Result<i64> {
        let trace_json = serde_json::to_string(trace).context("serializing trace")?;
        self.save_run(
            &trace.design,
            design_path,
            &trace.model,
            &trace.user_input,
            final_response,
            trace.total_tokens as u32,
            trace.llm_total_tokens,
            &trace.timestamp,
            &trace_json,
        )
    }

    /// List the most recent `limit` runs (newest first). Returns
    /// denormalized [`RunRecord`]s; load the full trace via
    /// [`Store::get_run`].
    pub fn list_runs(&self, limit: u32) -> Result<Vec<RunRecord>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, design_name, design_path, model, user_input,
                        final_response, total_tokens, llm_total_tokens,
                        timestamp, trace_json
                 FROM runs
                 ORDER BY timestamp DESC
                 LIMIT ?1",
            )
            .context("preparing list_runs")?;
        let rows = stmt
            .query_map(params![limit as i64], |row| {
                let id: i64 = row.get(0)?;
                let design_name: String = row.get(1)?;
                let design_path: String = row.get(2)?;
                let model: String = row.get(3)?;
                let user_input: String = row.get(4)?;
                let final_response: String = row.get(5)?;
                let total_tokens: i64 = row.get(6)?;
                let llm_total_tokens: i64 = row.get(7)?;
                let timestamp: String = row.get(8)?;
                let trace_json: String = row.get(9)?;
                Ok(RunRecord {
                    id,
                    design_name,
                    design_path,
                    model,
                    user_input,
                    final_response,
                    total_tokens: total_tokens as u32,
                    llm_total_tokens: llm_total_tokens as u64,
                    timestamp,
                    trace_json,
                })
            })
            .context("querying list_runs")?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Fetch a single run by id. Returns `None` if no such row.
    pub fn get_run(&self, id: i64) -> Result<Option<RunRecord>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, design_name, design_path, model, user_input,
                        final_response, total_tokens, llm_total_tokens,
                        timestamp, trace_json
                 FROM runs
                 WHERE id = ?1",
            )
            .context("preparing get_run")?;
        let mut rows = stmt.query(params![id])?;
        if let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let design_name: String = row.get(1)?;
            let design_path: String = row.get(2)?;
            let model: String = row.get(3)?;
            let user_input: String = row.get(4)?;
            let final_response: String = row.get(5)?;
            let total_tokens: i64 = row.get(6)?;
            let llm_total_tokens: i64 = row.get(7)?;
            let timestamp: String = row.get(8)?;
            let trace_json: String = row.get(9)?;
            Ok(Some(RunRecord {
                id,
                design_name,
                design_path,
                model,
                user_input,
                final_response,
                total_tokens: total_tokens as u32,
                llm_total_tokens: llm_total_tokens as u64,
                timestamp,
                trace_json,
            }))
        } else {
            Ok(None)
        }
    }

    /// Delete a single run by id. Returns `true` if a row was
    /// removed. Used by the future "delete from history" UI.
    pub fn delete_run(&self, id: i64) -> Result<bool> {
        let n = self
            .lock()
            .execute("DELETE FROM runs WHERE id = ?1", params![id])
            .context("deleting run")?;
        Ok(n > 0)
    }

    /// How many runs are stored?
    pub fn count(&self) -> Result<i64> {
        let n: i64 = self
            .lock()
            .query_row("SELECT COUNT(*) FROM runs", [], |r| r.get(0))
            .context("counting runs")?;
        Ok(n)
    }

    // ========================================================================
    // Conversations + turns — multi-turn REPL persistence (v0.5.0).
    // ========================================================================

    /// Create a new conversation for the given design. Returns the
    /// newly-assigned id and the timestamp used for `updated_at`.
    pub fn create_conversation(
        &self,
        design_path: &str,
        title: &str,
        model: &str,
    ) -> Result<i64> {
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let conn = self.lock();
        conn.execute(
            "INSERT INTO conversations (design_path, title, created_at, updated_at, model)
             VALUES (?1, ?2, ?3, ?3, ?4)",
            params![design_path, title, now, model],
        )
        .context("creating conversation")?;
        Ok(conn.last_insert_rowid())
    }

    /// List conversations for a given design, most-recently-updated
    /// first. Returns an empty vec if no conversations exist (not an
    /// error) so callers don't have to special-case.
    pub fn list_conversations(
        &self,
        design_path: &str,
        limit: u32,
    ) -> Result<Vec<ConversationSummary>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT c.id, c.design_path, c.title, c.created_at, c.updated_at, c.model,
                    (SELECT COUNT(*) FROM turns t WHERE t.conversation_id = c.id) AS turn_count
             FROM conversations c
             WHERE c.design_path = ?1
             ORDER BY c.updated_at DESC
             LIMIT ?2",
        )
        .context("preparing list_conversations")?;
        let rows = stmt
            .query_map(params![design_path, limit as i64], |row| {
                let id: i64 = row.get(0)?;
                let design_path: String = row.get(1)?;
                let title: String = row.get(2)?;
                let created_at: String = row.get(3)?;
                let updated_at: String = row.get(4)?;
                let model: String = row.get(5)?;
                let turn_count: i64 = row.get(6)?;
                Ok(ConversationSummary {
                    id,
                    design_path,
                    title,
                    created_at,
                    updated_at,
                    model,
                    turn_count: turn_count as u32,
                })
            })
            .context("querying list_conversations")?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Delete a conversation (and all its turns via `ON DELETE CASCADE`).
    /// Returns `true` if a row was removed.
    pub fn delete_conversation(&self, id: i64) -> Result<bool> {
        let conn = self.lock();
        let n = conn
            .execute("DELETE FROM conversations WHERE id = ?1", params![id])
            .context("deleting conversation")?;
        Ok(n > 0)
    }

    /// Rename an existing conversation. Returns `false` if no such id.
    pub fn rename_conversation(&self, id: i64, new_title: &str) -> Result<bool> {
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let conn = self.lock();
        let n = conn
            .execute(
                "UPDATE conversations SET title = ?1, updated_at = ?2 WHERE id = ?3",
                params![new_title, now, id],
            )
            .context("renaming conversation")?;
        Ok(n > 0)
    }

    // ========================================================================
    // Normalized token usage.
    //
    // The usage table holds records from every source (this tool's own
    // runs and imported external agent logs) in one shape, so they can
    // be aggregated side by side. Token metrics only.
    // ========================================================================

    /// Write usage records into the normalized usage table.
    ///
    /// The write is idempotent: a record whose idempotency key is
    /// already present is skipped, so replaying the same import never
    /// grows the table.
    pub fn save_usage_records(
        &self,
        records: &[crate::usage::UsageRecord],
    ) -> Result<crate::usage::ImportStats> {
        let mut conn = self.lock();
        crate::usage::db::insert_records(&mut conn, records)
    }

    /// Write (or refresh) the session metadata of an import.
    pub fn save_usage_sessions(
        &self,
        sessions: &[crate::usage::SessionRecord],
    ) -> Result<usize> {
        let mut conn = self.lock();
        crate::usage::db::insert_sessions(&mut conn, sessions)
    }

    /// Per-session token usage, aggregated in SQL.
    pub fn usage_sessions(&self, limit: Option<u32>) -> Result<Vec<crate::usage::SessionUsage>> {
        let conn = self.lock();
        crate::usage::db::session_totals(&conn, limit)
    }

    /// Global token totals, aggregated in SQL.
    pub fn usage_totals(&self) -> Result<crate::usage::TokenTotals> {
        let conn = self.lock();
        crate::usage::db::global_totals(&conn)
    }

    /// Token usage broken down by day, model or agent — aggregated in
    /// SQL.
    pub fn usage_by_dimension(
        &self,
        dim: crate::usage::UsageDimension,
    ) -> Result<Vec<crate::usage::DimensionUsage>> {
        let conn = self.lock();
        crate::usage::db::dimension_totals(&conn, dim)
    }

    /// How many usage records are stored?
    pub fn count_usage_records(&self) -> Result<i64> {
        let conn = self.lock();
        crate::usage::db::count_records(&conn)
    }

    /// The source identifiers present in the usage table.
    pub fn usage_sources(&self) -> Result<Vec<String>> {
        let conn = self.lock();
        crate::usage::db::sources(&conn)
    }

    /// Append a turn (user or assistant) to a conversation. The
    /// conversation's `updated_at` is bumped. `trace_json` is set
    /// when the caller has a finished trace; pass `None` for user
    /// turns. Returns the newly-assigned turn id.
    pub fn add_turn(
        &self,
        conversation_id: i64,
        role: &str,
        content: &str,
        turn_index: u32,
        trace_json: Option<&str>,
    ) -> Result<i64> {
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let conn = self.lock();
        let new_id = {
            conn.execute(
                "INSERT INTO turns (conversation_id, role, content, turn_index, timestamp, trace_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![conversation_id, role, content, turn_index as i64, now, trace_json],
            )
            .context("adding turn")?;
            conn.last_insert_rowid()
        };
        // Bump the conversation's updated_at so the sidebar re-sorts.
        // Done outside the lock wait — separate connection lock would
        // be a footgun here. Use a fresh re-derive: drop the guard,
        // take a new one for the update.
        drop(conn);
        let conn2 = self.lock();
        conn2
            .execute(
                "UPDATE conversations SET updated_at = ?1 WHERE id = ?2",
                params![now, conversation_id],
            )
            .context("bumping conversation updated_at")?;
        Ok(new_id)
    }

    /// Fetch all turns for a conversation in display order (oldest
    /// first). Returns an empty vec if no turns (caller decides).
    pub fn get_turns(&self, conversation_id: i64) -> Result<Vec<TurnRecord>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, conversation_id, role, content, turn_index, timestamp, trace_json
                 FROM turns
                 WHERE conversation_id = ?1
                 ORDER BY turn_index ASC, id ASC",
            )
            .context("preparing get_turns")?;
        let rows = stmt
            .query_map(params![conversation_id], |row| {
                let id: i64 = row.get(0)?;
                let conversation_id: i64 = row.get(1)?;
                let role: String = row.get(2)?;
                let content: String = row.get(3)?;
                let turn_index: i64 = row.get(4)?;
                let timestamp: String = row.get(5)?;
                let trace_json: Option<String> = row.get(6)?;
                Ok(TurnRecord {
                    id,
                    conversation_id,
                    role,
                    content,
                    turn_index: turn_index as u32,
                    timestamp,
                    trace_json,
                })
            })
            .context("querying get_turns")?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// One-shot helper used by the chat command: append the
    /// assistant row matching `user_turn_index + 1` AND bump the
    /// conversation's `updated_at` to the same timestamp. Both
    /// writes happen on the same critical section so the sidebar
    /// re-sorts cleanly.
    pub fn append_assistant_turn(
        &self,
        conversation_id: i64,
        final_response: &str,
        user_turn_index: u32,
        trace_json: &str,
    ) -> Result<i64> {
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let conn = self.lock();
        let new_id = {
            conn.execute(
                "INSERT INTO turns (conversation_id, role, content, turn_index, timestamp, trace_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    conversation_id,
                    "assistant",
                    final_response,
                    user_turn_index as i64 + 1,
                    now,
                    trace_json,
                ],
            )
            .context("appending assistant turn")?;
            conn.last_insert_rowid()
        };
        let _ = conn.execute(
            "UPDATE conversations SET updated_at = ?1 WHERE id = ?2",
            params![now, conversation_id],
        );
        Ok(new_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_path() -> PathBuf {
        let mut p = std::env::temp_dir();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        p.push(format!("ct-store-test-{}.db", nanos));
        p
    }

    #[test]
    fn open_creates_db_and_parent_dir() {
        let path = tmp_path();
        let parent = path.parent().unwrap().to_path_buf();
        // Make sure parent exists fresh (it will, since temp dir exists).
        let store = Store::open(&path).unwrap();
        assert!(path.exists());
        assert_eq!(store.count().unwrap(), 0);
        drop(store);
        let _ = std::fs::remove_file(&path);
        let _ = parent; // silence unused
    }

    #[test]
    fn save_and_count_and_list_round_trip() {
        let path = tmp_path();
        let store = Store::open(&path).unwrap();

        let trace_json = r#"{"design":"t","model":"m","turn_number":1,"timestamp":"2026-06-24T00:00:00Z","user_input":"hi","slots":[],"steps":[],"total_tokens":10,"llm_total_tokens":20,"context_window":100000,"utilization":0.0001,"warnings":[]}"#;

        let id1 = store
            .save_run("test", "/tmp/x.yaml", "m", "hi", "hello", 10, 20u64, "2026-06-24T00:00:00Z", trace_json)
            .unwrap();
        let id2 = store
            .save_run("test", "/tmp/x.yaml", "m", "hi again", "hello2", 11, 21u64, "2026-06-24T00:01:00Z", trace_json)
            .unwrap();

        assert_ne!(id1, id2);
        assert_eq!(store.count().unwrap(), 2);

        let list = store.list_runs(10).unwrap();
        assert_eq!(list.len(), 2);
        // Newest first.
        assert_eq!(list[0].user_input, "hi again");
        assert_eq!(list[1].user_input, "hi");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn get_run_returns_none_for_missing_id() {
        let path = tmp_path();
        let store = Store::open(&path).unwrap();
        assert!(store.get_run(99999).unwrap().is_none());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn delete_run_removes_row() {
        let path = tmp_path();
        let store = Store::open(&path).unwrap();
        let trace_json = "{}";
        let id = store
            .save_run("t", "/x", "m", "hi", "yo", 1, 1u64, "2026-06-24T00:00:00Z", trace_json)
            .unwrap();
        assert!(store.delete_run(id).unwrap());
        assert_eq!(store.count().unwrap(), 0);
        // Deleting again is a no-op (returns false).
        assert!(!store.delete_run(id).unwrap());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn list_runs_respects_limit() {
        let path = tmp_path();
        let store = Store::open(&path).unwrap();
        let trace_json = "{}";
        for i in 0..5 {
            store
                .save_run(
                    "t",
                    "/x",
                    "m",
                    &format!("turn-{}", i),
                    "yo",
                    1,
                    1u64,
                    &format!("2026-06-24T00:00:0{}Z", i),
                    trace_json,
                )
                .unwrap();
        }
        let list = store.list_runs(3).unwrap();
        assert_eq!(list.len(), 3);
        // The latest three timestamps are 02, 03, 04; list is DESC.
        assert_eq!(list[0].user_input, "turn-4");
        assert_eq!(list[1].user_input, "turn-3");
        assert_eq!(list[2].user_input, "turn-2");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn migrate_is_idempotent() {
        let path = tmp_path();
        let _ = Store::open(&path).unwrap();
        // Open again — should not fail; schema is unchanged.
        let _ = Store::open(&path).unwrap();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn default_db_path_lives_under_home() {
        let p = default_db_path();
        // Should be inside `.ct/` under whatever the home dir is.
        assert!(p.to_string_lossy().contains(".ct"));
        assert!(p.to_string_lossy().ends_with("runs.db"));
    }
}
