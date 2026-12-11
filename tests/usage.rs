//! Acceptance tests for the token-usage analysis feature.
//!
//! Every fixture is built in the system temp directory and removed
//! again — the repository stays clean.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use context_tools::llm::types::{ChatResponse, Usage};
use context_tools::store::Store;
use context_tools::usage::{
    AgentSource, MCodeRuntimeDb, SessionUsage, TokenTotals, UsageDimension, UsageRecord, UsageSource,
};
use rusqlite::Connection;

// ============================================================================
// Helpers
// ============================================================================

/// A throwaway directory under the system temp dir.
///
/// The directory is removed when the test finishes — no fixture residue
/// is left behind.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let mut p = std::env::temp_dir();
        p.push(format!("ct-usage-test-{tag}-{nanos}"));
        std::fs::create_dir_all(&p).expect("creating temp dir");
        Self { path: p }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// A throwaway directory under the system temp dir.
fn tmp_dir(tag: &str) -> TempDir {
    TempDir::new(tag)
}

/// A usage database for the normalized records.
fn tmp_usage_db(tag: &str) -> (TempDir, Store) {
    let dir = tmp_dir(tag);
    let path = dir.path().join("runs.db");
    let store = Store::open(&path).expect("opening usage db");
    (dir, store)
}

/// Build a synthetic MCode runtime database with the same schema as the
/// real one — **including the columns the adapter must never read**
/// (`raw` and the monetary column). Their real names matter: a
/// fixture that renamed them would let an implementation that leaks
/// them into the normalized layer pass.
///
/// The two sensitive columns carry **sentinel values** so the test can
/// prove they never reach the normalized table:
///
/// * `raw` → `SENTINEL-RAW-<id>`
/// * the monetary column → `999.5` (non-zero, so it would visibly
///   change a total if it ever participated in a computation)
fn make_mcode_fixture(dir: &Path, rows: usize) -> PathBuf {
    let path = dir.join("runtime-state.sqlite");
    let conn = Connection::open(&path).expect("creating fixture");
    conn.execute_batch(
        "CREATE TABLE local_runtime_token_usage (
            id                INTEGER PRIMARY KEY,
            session_id        TEXT    NOT NULL,
            agent_name        TEXT    NOT NULL,
            framework_type    TEXT    NOT NULL,
            turn_id           TEXT,
            model             TEXT,
            ts                INTEGER NOT NULL,
            input_tokens      INTEGER NOT NULL,
            output_tokens     INTEGER NOT NULL,
            reasoning_tokens  INTEGER NOT NULL,
            cache_read_tokens INTEGER NOT NULL,
            cache_write_tokens INTEGER NOT NULL,
            cost_usd          REAL,
            raw               TEXT
        );
        CREATE TABLE local_runtime_sessions (
            session_id    TEXT PRIMARY KEY,
            title        TEXT,
            workspace_dir TEXT,
            agent_name   TEXT,
            created_at_ms INTEGER
        );",
    )
    .expect("creating fixture schema");

    let tx = conn.unchecked_transaction().expect("fixture tx");
    {
        let mut usage = tx
            .prepare(
                "INSERT INTO local_runtime_token_usage
                 (id, session_id, agent_name, framework_type, turn_id, model, ts,
                  input_tokens, output_tokens, reasoning_tokens,
                  cache_read_tokens, cache_write_tokens, cost_usd, raw)
                 VALUES (?1, ?2, ?3, 'pi-agent', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            )
            .expect("prepare fixture insert");
        let mut sessions = tx
            .prepare(
                "INSERT INTO local_runtime_sessions
                 (session_id, title, workspace_dir, agent_name, created_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .expect("prepare fixture session insert");
        for i in 0..rows {
            // Every third row has no model, like the real source.
            let model: Option<&str> = if i % 3 == 0 { None } else { Some("test-model") };
            let session = format!("session-{}", i % 4);
            usage
                .execute(rusqlite::params![
                    i as i64 + 1,
                    session,
                    "general",
                    format!("turn-{i}"),
                    model,
                    1_700_000_000_000i64 + i as i64,
                    100i64,
                    50i64,
                    10i64,
                    900i64,
                    0i64,
                    // The monetary column: non-zero, so it would show
                    // up in a total if it ever took part in one.
                    999.5f64,
                    // The raw column: a unique sentinel per row.
                    format!("SENTINEL-RAW-{}", i + 1),
                ])
                .expect("inserting fixture row");
            if i < 4 {
                // One session row per distinct session id.
                sessions
                    .execute(rusqlite::params![
                        session,
                        format!("Session {i}"),
                        "/tmp/workspace",
                        "general",
                        1_700_000_000_000i64,
                    ])
                    .expect("inserting fixture session");
            }
        }
    }
    tx.commit().expect("committing fixture");
    path
}

/// A synthetic MCode runtime database with the same schema as the real
/// one, but with **explicitly uneven sessions**: every session gets its
/// own number of calls and its own cache-hit profile.
///
/// AC-009 compares the *weighted* global ratio
/// (`SUM(cache_read) / SUM(prompt)`) with the value the tool computes.
/// An unweighted average of the per-session ratios coincides with the
/// weighted one only when every session has the same size *and* the
/// same profile — so an even fixture would let a wrong implementation
/// pass. This one breaks **both** properties on purpose.
///
/// The rows carry the same sensitive columns (`cost_usd`, `raw`) as
/// [`make_mcode_fixture`], so the whole fixture family stays consistent.
fn make_mcode_fixture_uneven(
    dir: &Path,
    sessions: &[(&str, usize, i64, i64)],
) -> PathBuf {
    let path = dir.join("runtime-state.sqlite");
    let conn = Connection::open(&path).expect("creating fixture");
    conn.execute_batch(
        "CREATE TABLE local_runtime_token_usage (
            id                INTEGER PRIMARY KEY,
            session_id        TEXT    NOT NULL,
            agent_name        TEXT    NOT NULL,
            framework_type    TEXT    NOT NULL,
            turn_id           TEXT,
            model             TEXT,
            ts                INTEGER NOT NULL,
            input_tokens      INTEGER NOT NULL,
            output_tokens     INTEGER NOT NULL,
            reasoning_tokens  INTEGER NOT NULL,
            cache_read_tokens INTEGER NOT NULL,
            cache_write_tokens INTEGER NOT NULL,
            cost_usd          REAL,
            raw               TEXT
        );
        CREATE TABLE local_runtime_sessions (
            session_id    TEXT PRIMARY KEY,
            title        TEXT,
            workspace_dir TEXT,
            agent_name   TEXT,
            created_at_ms INTEGER
        );",
    )
    .expect("creating fixture schema");

    let mut id = 0i64;
    for &(session, calls, input, cache_read) in sessions {
        for _ in 0..calls {
            id += 1;
            conn.execute(
                "INSERT INTO local_runtime_token_usage
                     (id, session_id, agent_name, framework_type, turn_id, model, ts,
                      input_tokens, output_tokens, reasoning_tokens,
                      cache_read_tokens, cache_write_tokens, cost_usd, raw)
                 VALUES (?1, ?2, ?3, 'pi-agent', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                rusqlite::params![
                    id,
                    session,
                    "general",
                    format!("turn-{id}"),
                    "test-model",
                    1_700_000_000_000i64 + id,
                    input,
                    50i64,
                    10i64,
                    cache_read,
                    0i64,
                    999.5f64,
                    format!("SENTINEL-RAW-{id}"),
                ],
            )
            .expect("inserting fixture row");
        }
        conn.execute(
            "INSERT INTO local_runtime_sessions
                 (session_id, title, workspace_dir, agent_name, created_at_ms)
             VALUES (?1, ?2, '/tmp/workspace', 'general', 1700000000000)",
            rusqlite::params![session, format!("Session {session}")],
        )
        .expect("inserting fixture session");
    }
    path
}

/// A synthetic run in the tool's own store.
fn make_self_run(store: &Store) -> i64 {
    let trace = serde_json::json!({
        "design": "test",
        "model": "test-model",
        "turn_number": 1,
        "timestamp": "2026-06-24T00:00:00Z",
        "user_input": "hi",
        "slots": [],
        "steps": [{
            "step_index": 1,
            "kind": "model_synthesis",
            "timestamp": "2026-06-24T00:00:00Z",
            "latency_ms": 12,
            "prompt_tokens": 1000,
            "completion_tokens": 100,
            "total_tokens": 1100,
            "input_tokens": 200,
            "reasoning_tokens": 20,
            "cache_read_tokens": 800,
            "cache_write_tokens": null
        }],
        "total_tokens": 10,
        "llm_total_tokens": 1100,
        "context_window": 100000,
        "utilization": 0.0001,
        "warnings": []
    });
    store
        .save_run(
            "test",
            "/tmp/x.yaml",
            "test-model",
            "hi",
            "hello",
            10,
            1100,
            "2026-06-24T00:00:00Z",
            &trace.to_string(),
        )
        .expect("saving run")
}

// ============================================================================
// AC-001 / AC-005 — the provider wire type and the semantic mapping.
// ============================================================================

/// The response body the acceptance criteria pin down.
const OPENAI_USAGE_BODY: &str = r#"{
    "id": "chatcmpl-1",
    "model": "gpt-4o-mini",
    "choices": [{
        "index": 0,
        "message": {"role": "assistant", "content": "hi"},
        "finish_reason": "stop"
    }],
    "usage": {
        "prompt_tokens": 1000,
        "completion_tokens": 100,
        "total_tokens": 1100,
        "prompt_tokens_details": {"cached_tokens": 800},
        "completion_tokens_details": {"reasoning_tokens": 20}
    }
}"#;

#[test]
fn ac001_usage_expresses_six_token_classes_and_stays_wire_compatible() {
    let resp: ChatResponse = serde_json::from_str(OPENAI_USAGE_BODY).expect("parsing response");
    let usage = resp.usage.expect("usage present");

    // The provider's own counters still parse under their own names.
    assert_eq!(usage.prompt_tokens, 1000);
    assert_eq!(usage.completion_tokens, 100);
    assert_eq!(usage.total_tokens, 1100);

    // The six normalized classes.
    assert_eq!(usage.input_tokens, Some(200));
    assert_eq!(usage.output_tokens, Some(100));
    assert_eq!(usage.reasoning_tokens, Some(20));
    assert_eq!(usage.cache_read_tokens, Some(800));
    assert_eq!(usage.cache_write_tokens, None);
}

#[test]
fn ac001_missing_breakdowns_stay_none_not_zero() {
    // A provider that reports no cache split: the whole prompt counts
    // as new input and the cache counters stay unknown.
    let resp: ChatResponse = serde_json::from_str(
        r#"{"id":"x","model":"m","choices":[],"usage":{"prompt_tokens":500,"completion_tokens":10,"total_tokens":510}}"#,
    )
    .expect("parsing response");
    let usage = resp.usage.expect("usage present");
    assert_eq!(usage.input_tokens, Some(500));
    assert_eq!(usage.output_tokens, Some(10));
    assert_eq!(usage.reasoning_tokens, None);
    assert_eq!(usage.cache_read_tokens, None);
    assert_eq!(usage.cache_write_tokens, None);

    // A response without any usage at all still parses.
    let resp: ChatResponse =
        serde_json::from_str(r#"{"id":"x","model":"m","choices":[]}"#).expect("parsing response");
    assert!(resp.usage.is_none());
}

#[test]
fn ac001_streaming_and_non_streaming_paths_report_the_same_six_values() {
    let body: serde_json::Value = serde_json::from_str(OPENAI_USAGE_BODY).unwrap();
    let usage_obj = body["usage"].clone();

    // The non-streaming path: the response body is deserialized.
    let resp: ChatResponse = serde_json::from_value(body).unwrap();
    let non_streaming = resp.usage.unwrap();

    // The streaming path: the same usage object, built from the raw
    // JSON chunk.
    let streaming = Usage::from_json(&usage_obj).expect("usage from chunk");

    assert_eq!(non_streaming, streaming);
    assert_eq!(streaming.input_tokens, Some(200));
    assert_eq!(streaming.cache_read_tokens, Some(800));
    assert_eq!(streaming.cache_write_tokens, None);
}

#[test]
fn ac005_provider_mapping_matches_the_documented_table() {
    let resp: ChatResponse = serde_json::from_str(OPENAI_USAGE_BODY).unwrap();
    let u = resp.usage.unwrap();

    assert_eq!(u.input_tokens, Some(200), "prompt - cached");
    assert_eq!(u.cache_read_tokens, Some(800));
    assert_eq!(u.cache_write_tokens, None, "the provider never reports cache writes");
    assert_eq!(u.output_tokens, Some(100));
    assert_eq!(u.reasoning_tokens, Some(20));

    // The derived counters — read from the **production** path:
    // response JSON → production type → production derived function.
    // (A local `200 + 800` would prove nothing: an implementation that
    // drops reasoning from the total would still pass it.)
    let record = context_tools::usage::SelfRuns::record_from_usage(
        1,
        "m",
        1,
        "2026-06-24T00:00:00Z",
        5,
        &u,
    );
    assert_eq!(record.prompt_tokens(), 1000, "input + cache_read + cache_write");
    assert_eq!(
        record.total_tokens(),
        1120,
        "prompt + output + reasoning"
    );
    assert_ne!(
        record.total_tokens(),
        1100,
        "the provider's total excludes reasoning — the two are not interchangeable"
    );

    // ... and the same values again, this time through the production
    // aggregation SQL.
    let (_db, store) = tmp_usage_db("ac005");
    store.save_usage_records(&[record]).unwrap();
    let sessions = store.usage_sessions(None).unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].prompt_tokens, 1000);
    assert_eq!(sessions[0].total_tokens, 1120);
    assert_eq!(sessions[0].cache_hit_ratio, Some(0.8));

    // The ratio is unknown when the prompt is empty.
    let empty = context_tools::usage::cache_hit_ratio(0, 0);
    assert_eq!(empty, None);
    assert_eq!(context_tools::usage::cache_hit_ratio(800, 1000), Some(0.8));
}

// ============================================================================
// AC-002 / AC-004 — the normalized model and the token-only contract.
// ============================================================================

#[test]
fn ac002_two_sources_produce_the_same_record_shape() {
    let dir = tmp_dir("shapes");
    let fixture = make_mcode_fixture(dir.path(), 1);
    let mcode = MCodeRuntimeDb::new(fixture);
    let mcode_records = mcode.scan().expect("scanning mcode");

    let (_db, store) = tmp_usage_db("shapes");
    // One run of our own, so the self source has something to produce.
    make_self_run(&store);
    let self_records = context_tools::usage::SelfRuns::new(store.clone())
        .scan()
        .expect("scanning self");
    assert_eq!(self_records.len(), 1);

    // Both sources hand back the same Rust type — the field set is
    // identical by construction.
    let m: &UsageRecord = &mcode_records[0];
    let s: &UsageRecord = &self_records[0];
    let field_names = |r: &UsageRecord| {
        serde_json::to_value(r).unwrap().as_object().unwrap().keys().cloned().collect::<Vec<_>>()
    };
    assert_eq!(field_names(m), field_names(s));

    // The module is named `usage`, never `cost`.
    assert_eq!(m.source, AgentSource::MCodeRuntimeDb);
    assert_eq!(s.source, AgentSource::SelfRuns);
}

#[test]
fn ac004_the_normalized_model_carries_no_monetary_field() {
    let record = UsageRecord {
        source: AgentSource::MCodeRuntimeDb,
        source_row_id: Some(1),
        session_id: "s".into(),
        turn_id: Some("t".into()),
        agent_name: Some("a".into()),
        model: Some("m".into()),
        ts_ms: 0,
        input_tokens: Some(1),
        output_tokens: Some(2),
        reasoning_tokens: Some(3),
        cache_read_tokens: Some(4),
        cache_write_tokens: Some(5),
        latency_ms: Some(6),
    };
    let json = serde_json::to_value(&record).unwrap();
    let mut keys: Vec<&str> = json.as_object().unwrap().keys().map(|k| k.as_str()).collect();
    keys.sort();
    assert_eq!(
        keys,
        vec![
            "agent_name",
            "cache_read_tokens",
            "cache_write_tokens",
            "input_tokens",
            "latency_ms",
            "model",
            "output_tokens",
            "reasoning_tokens",
            "session_id",
            "source",
            "source_row_id",
            "ts_ms",
            "turn_id",
        ]
    );

    // The aggregate type is token-only as well.
    let totals_json = serde_json::to_value(TokenTotals::default()).unwrap();
    let mut totals_keys: Vec<&str> = totals_json
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.as_str())
        .collect();
    totals_keys.sort();
    assert_eq!(
        totals_keys,
        vec![
            "cache_hit_ratio",
            "cache_read_tokens",
            "cache_write_tokens",
            "input_tokens",
            "llm_calls",
            "output_tokens",
            "prompt_tokens",
            "reasoning_tokens",
            "total_tokens",
        ]
    );
}

// ============================================================================
// AC-003 — the MCode adapter: read-only, complete, tolerant.
// ============================================================================

#[test]
fn ac003_import_is_read_only_and_complete() {
    let dir = tmp_dir("readonly");
    let fixture = make_mcode_fixture(dir.path(), 10);

    let before = std::fs::metadata(&fixture).unwrap();
    let before_len = before.len();
    let before_mtime = before.modified().unwrap();

    let adapter = MCodeRuntimeDb::new(&fixture);
    let source_rows = adapter.source_row_count().expect("counting source rows");
    let records = adapter.scan().expect("scanning source");

    // Every source row is imported — nothing is silently dropped.
    assert_eq!(source_rows, 10);
    assert_eq!(records.len() as i64, source_rows);

    // A row whose model is NULL lands as None.
    let null_model_rows = records.iter().filter(|r| r.model.is_none()).count();
    assert_eq!(null_model_rows, 4, "every third fixture row has no model");
    assert!(records.iter().any(|r| r.model == Some("test-model".to_string())));

    // Every record carries the session / agent / turn / timestamp.
    let r = &records[0];
    assert!(!r.session_id.is_empty());
    assert_eq!(r.agent_name.as_deref(), Some("general"));
    assert!(r.turn_id.is_some());
    assert!(r.ts_ms > 0);

    // The source file is untouched.
    let after = std::fs::metadata(&fixture).unwrap();
    assert_eq!(after.len(), before_len, "source size changed");
    assert_eq!(after.modified().unwrap(), before_mtime, "source mtime changed");

    // ... and a write on the very same connection fails.
    let conn = MCodeRuntimeDb::open_read_only(&fixture).expect("opening read-only");
    let err = conn.execute(
        "INSERT INTO local_runtime_token_usage (id, session_id, agent_name, framework_type, ts, input_tokens, output_tokens, reasoning_tokens, cache_read_tokens, cache_write_tokens)
         VALUES (999, 'x', 'x', 'x', 0, 0, 0, 0, 0, 0)",
        [],
    );
    assert!(err.is_err(), "a write must not succeed on a read-only connection");
}

/// The sentinel values prove that the sensitive source columns never
/// reach the normalized layer.
///
/// The fixture uses the **real column names** (`raw` / `cost_usd`), so
/// an implementation that leaks them into the SELECT would be caught
/// here — a renamed fixture column would not be.
#[test]
fn ac003_the_sensitive_source_columns_never_reach_the_normalized_layer() {
    let dir = tmp_dir("sentinel");
    let fixture = make_mcode_fixture(dir.path(), 12);
    let (_db, store) = tmp_usage_db("sentinel");

    // The fixture really carries the sentinel values.
    let source = Connection::open(&fixture).unwrap();
    let raw_hits: i64 = source
        .query_row(
            "SELECT COUNT(*) FROM local_runtime_token_usage WHERE raw LIKE '%SENTINEL-RAW%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let monetary: f64 = source
        .query_row(
            "SELECT SUM(cost_usd) FROM local_runtime_token_usage",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(raw_hits, 12, "the fixture must carry the sentinel");
    assert_eq!(monetary, 12.0 * 999.5, "the fixture must carry the non-zero value");

    // Import.
    let adapter = MCodeRuntimeDb::new(&fixture);
    let records = adapter.scan().unwrap();
    let sessions = adapter.sessions().unwrap();
    assert_eq!(records.len(), 12);
    store.save_usage_records(&records).unwrap();
    store.save_usage_sessions(&sessions).unwrap();

    // 1. No TEXT column of the normalized table carries the sentinel.
    let normalized = Connection::open(store.path()).unwrap();
    let mut stmt = normalized
        .prepare("PRAGMA table_info(usage_records)")
        .unwrap();
    let mut text_columns: Vec<String> = Vec::new();
    let mut rows = stmt.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        let name: String = row.get(1).unwrap();
        let decl: String = row.get(2).unwrap();
        if decl.to_uppercase().contains("TEXT") {
            text_columns.push(name);
        }
    }
    assert!(
        !text_columns.is_empty(),
        "the normalized table is expected to have TEXT columns"
    );
    for col in &text_columns {
        let hits: i64 = normalized
            .query_row(
                &format!("SELECT COUNT(*) FROM usage_records WHERE {col} LIKE '%SENTINEL-RAW%'"),
                [],
                |r| r.get(0),
            )
            .unwrap_or_else(|e| panic!("querying {col}: {e}"));
        assert_eq!(hits, 0, "the sentinel leaked into usage_records.{col}");
    }

    // 2. The token totals are exactly what the source's token columns
    //    say — the monetary value did not take part in any way.
    let totals = store.usage_totals().unwrap();
    assert_eq!(totals.input_tokens, 12 * 100);
    assert_eq!(totals.output_tokens, 12 * 50);
    assert_eq!(totals.reasoning_tokens, 12 * 10);
    assert_eq!(totals.cache_read_tokens, 12 * 900);
    assert_eq!(totals.cache_write_tokens, 0);
    assert_eq!(totals.prompt_tokens, 12 * 1000);
    assert_eq!(totals.total_tokens, 12 * 1060);

    // 3. The normalized tables have no such columns at all.
    for table in ["usage_records", "imported_sessions"] {
        let mut stmt = normalized
            .prepare(&format!("PRAGMA table_info({table})"))
            .unwrap();
        let mut cols: Vec<String> = Vec::new();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            cols.push(row.get::<_, String>(1).unwrap());
        }
        assert!(
            !cols.iter().any(|c| c == "raw"),
            "{table} must not have a raw column: {cols:?}"
        );
        assert!(
            !cols.iter().any(|c| c == "cost_usd"),
            "{table} must not have a monetary column: {cols:?}"
        );
    }
}

#[test]
fn ac003_missing_columns_degrade_to_none_instead_of_panicking() {
    let dir = tmp_dir("tolerant");
    let path = dir.path().join("runtime-state.sqlite");
    {
        let conn = Connection::open(&path).unwrap();
        // A source whose schema lost two of the counters.
        conn.execute_batch(
            "CREATE TABLE local_runtime_token_usage (
                id                INTEGER PRIMARY KEY,
                session_id        TEXT    NOT NULL,
                agent_name        TEXT    NOT NULL,
                turn_id           TEXT,
                model             TEXT,
                ts                INTEGER NOT NULL,
                input_tokens      INTEGER NOT NULL,
                output_tokens     INTEGER NOT NULL,
                cache_read_tokens INTEGER NOT NULL
            );",
        )
        .unwrap();
        for i in 0..5 {
            conn.execute(
                "INSERT INTO local_runtime_token_usage
                 (id, session_id, agent_name, turn_id, model, ts, input_tokens, output_tokens, cache_read_tokens)
                 VALUES (?1, 's', 'a', 't', 'm', 1, 2, 3, 4)",
                rusqlite::params![i],
            )
            .unwrap();
        }
    }

    let adapter = MCodeRuntimeDb::new(&path);
    let records = adapter.scan().expect("scanning a source with missing columns");
    assert_eq!(records.len(), 5, "no row is lost");
    assert!(records.iter().all(|r| r.reasoning_tokens.is_none()));
    assert!(records.iter().all(|r| r.cache_write_tokens.is_none()));
    assert_eq!(records[0].input_tokens, Some(2));
    assert_eq!(records[0].cache_read_tokens, Some(4));

    // A source without the table at all is not an error either.
    let empty = dir.path().join("empty.sqlite");
    Connection::open(&empty).unwrap();
    assert!(MCodeRuntimeDb::new(&empty).scan().unwrap().is_empty());
}

// ============================================================================
// Gate 7 — an empty usage table must behave like a populated one.
//
// This is the "brand new user" path: the usage table exists but holds
// zero rows. SQL's SUM() over an empty set is NULL, not 0, so an
// unguarded read used to fail here with
// `Invalid column type Null at index: 1` — and the desktop app's
// usage view then rendered nothing but an error.
// ============================================================================

#[test]
fn gate7_an_empty_usage_table_is_usable() {
    let (_db, store) = tmp_usage_db("empty");

    // The table exists and is empty.
    assert_eq!(store.count_usage_records().unwrap(), 0);

    // The global totals are all zero — and the cache hit ratio is
    // *unknown*, not 0%.
    let totals = store.usage_totals().expect("global totals on an empty table");
    assert_eq!(totals.llm_calls, 0);
    assert_eq!(totals.input_tokens, 0);
    assert_eq!(totals.output_tokens, 0);
    assert_eq!(totals.reasoning_tokens, 0);
    assert_eq!(totals.cache_read_tokens, 0);
    assert_eq!(totals.cache_write_tokens, 0);
    assert_eq!(totals.prompt_tokens, 0);
    assert_eq!(totals.total_tokens, 0);
    assert_eq!(totals.cache_hit_ratio, None);

    // The breakdowns are empty, not broken.
    assert!(store.usage_sessions(None).unwrap().is_empty());
    assert!(store
        .usage_by_dimension(UsageDimension::Day)
        .unwrap()
        .is_empty());
    assert!(store
        .usage_by_dimension(UsageDimension::Model)
        .unwrap()
        .is_empty());
    assert!(store
        .usage_by_dimension(UsageDimension::Agent)
        .unwrap()
        .is_empty());
}

#[test]
fn gate7_the_cli_works_on_a_fresh_empty_database() {
    let dir = tmp_dir("emptycli");
    let db = dir.path().join("usage.db");
    let bin = env!("CARGO_BIN_EXE_ct");

    for sub in ["summary", "sessions"] {
        let out = Command::new(bin)
            .args(["usage", sub, "--db", db.to_str().unwrap()])
            .output()
            .expect("running ct usage");
        assert!(
            out.status.success(),
            "ct usage {sub} on an empty database must exit 0, got {:?}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

// ============================================================================
// AC-006 — the import is idempotent and loses no row.
// ============================================================================

#[test]
fn ac006_repeated_imports_do_not_grow_the_table() {
    let dir = tmp_dir("idempotent");
    let fixture = make_mcode_fixture(dir.path(), 12);
    let (_db, store) = tmp_usage_db("idempotent");

    let adapter = MCodeRuntimeDb::new(&fixture);
    let source_rows = adapter.source_row_count().unwrap();
    let records = adapter.scan().unwrap();

    let first = store.save_usage_records(&records).unwrap();
    assert_eq!(first.scanned, 12);
    assert_eq!(first.inserted, 12);
    assert_eq!(first.skipped, 0);

    // ⚠ The absolute count matters: a broken key would make both
    // imports equal 0.
    assert_eq!(store.count_usage_records().unwrap(), source_rows);

    let second = store.save_usage_records(&records).unwrap();
    assert_eq!(second.inserted, 0, "a replay must not insert again");
    assert_eq!(second.skipped, 12);
    assert_eq!(store.count_usage_records().unwrap(), source_rows);

    // The content is unchanged as well.
    let sessions = store.usage_sessions(None).unwrap();
    assert_eq!(sessions.len(), 4, "four distinct sessions in the fixture");
    let total: u64 = sessions.iter().map(|s| s.llm_calls).sum();
    assert_eq!(total, source_rows as u64);
}

#[test]
fn ac006_idempotency_key_is_source_plus_row_id() {
    let record = UsageRecord {
        source: AgentSource::MCodeRuntimeDb,
        source_row_id: Some(4242),
        session_id: "s".into(),
        turn_id: Some("t".into()),
        agent_name: None,
        model: None,
        ts_ms: 17,
        input_tokens: None,
        output_tokens: None,
        reasoning_tokens: None,
        cache_read_tokens: None,
        cache_write_tokens: None,
        latency_ms: None,
    };
    // The key carries the source and the source's own row id.
    assert_eq!(record.source_key(), "row:4242");

    // A source without row ids falls back to session + turn + ts.
    let fallback = UsageRecord {
        source: AgentSource::SelfRuns,
        source_row_id: None,
        ..record.clone()
    };
    assert_eq!(fallback.source_key(), "s|t|17");
}

/// **F-05 regression guard** — the idempotency insert must use the
/// *targeted* `ON CONFLICT(source, source_key) DO NOTHING`, never a
/// blanket `INSERT OR IGNORE`.
///
/// The blanket form also swallows NOT NULL violations: the offending
/// row would disappear **without an error** and be reported as
/// "skipped" — exactly the "静默丢行并伪装成 skipped" that AC-006
/// forbids. Without a test, that regression is invisible: every other
/// usage test stays green (this is what QA's mutation test showed).
///
/// **How the non-uniqueness conflict is produced.** The production
/// `usage_records` DDL has `session_id TEXT NOT NULL`, but
/// `UsageRecord::session_id` is a `String`, so the production API
/// cannot hand a NULL to a NOT NULL column. The scenario is therefore
/// built with a **stricter variant of the very same table** —
/// identical columns and identical `UNIQUE(source, source_key)`,
/// except that `turn_id` is `NOT NULL` too. A record without a turn id
/// then violates a NOT NULL constraint that is *not* the idempotency
/// key's uniqueness constraint.
///
/// The insert goes through the production path
/// (`Store::save_usage_records` → `usage::db::insert_records`), so the
/// statement under test **is** the production statement.
#[test]
fn ac006_a_non_unique_constraint_violation_is_not_silently_skipped() {
    let dir = tmp_dir("n02-nonunique");
    let path = dir.path().join("runs.db");

    // 1. Let the production schema create the table ...
    {
        let store = Store::open(&path).expect("opening usage db");
        assert_eq!(store.count_usage_records().unwrap(), 0);
    }

    // 2. ... then re-create it with the stricter `turn_id` constraint.
    //    (Dropping the table also drops its indexes; `Store::open`
    //    recreates them, the schema is idempotent.)
    {
        let conn = Connection::open(&path).expect("reopening usage db");
        conn.execute_batch(
            "DROP TABLE usage_records;
             CREATE TABLE usage_records (
                 id                 INTEGER PRIMARY KEY AUTOINCREMENT,
                 source             TEXT    NOT NULL,
                 source_row_id      INTEGER,
                 source_key         TEXT    NOT NULL,
                 session_id         TEXT    NOT NULL,
                 turn_id            TEXT    NOT NULL,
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
             );",
        )
        .expect("reshaping the usage table");
    }

    let store = Store::open(&path).expect("reopening usage db");
    let before = store.count_usage_records().unwrap();

    let record = UsageRecord {
        source: AgentSource::SelfRuns,
        source_row_id: None,
        session_id: "session-n02".into(),
        turn_id: None, // violates the stricter NOT NULL
        agent_name: None,
        model: None,
        ts_ms: 1_700_000_000_000,
        input_tokens: Some(100),
        output_tokens: Some(50),
        reasoning_tokens: None,
        cache_read_tokens: None,
        cache_write_tokens: None,
        latency_ms: None,
    };

    // 3. The production insert must **fail**, not skip the row.
    match store.save_usage_records(&[record.clone()]) {
        Err(err) => {
            let chain: Vec<String> = err.chain().map(|c| c.to_string()).collect();
            let msg = chain.join(": ");
            assert!(
                msg.contains("NOT NULL"),
                "the failure must name the violated constraint, got: {msg}"
            );
        }
        Ok(stats) => panic!(
            "a NOT NULL violation must be reported as an error, not silently \
             skipped (inserted={}, skipped={}) — the blanket `INSERT OR IGNORE` \
             form is back",
            stats.inserted, stats.skipped
        ),
    }

    // 4. Nothing was written.
    assert_eq!(
        store.count_usage_records().unwrap(),
        before,
        "the rejected insert must not change the row count"
    );

    // 5. The contrast: the blanket form really does swallow the very
    //    same violation — this is *why* the targeted form is required.
    {
        let conn = Connection::open(&path).expect("reopening usage db");
        let changed = conn
            .execute(
                "INSERT OR IGNORE INTO usage_records
                     (source, source_key, session_id, turn_id, ts_ms)
                 VALUES ('self', 'row:999', 'session-n02', NULL, 1)",
                [],
            )
            .expect("INSERT OR IGNORE must not error — it skips the row instead");
        assert_eq!(
            changed, 0,
            "INSERT OR IGNORE skips the offending row instead of failing"
        );
    }
    assert_eq!(
        store.count_usage_records().unwrap(),
        before,
        "the silently skipped row must not be counted either"
    );

    // 6. The targeted form still ignores the conflict it is meant to
    //    ignore: a replay is skipped, never an error.
    let good = UsageRecord {
        turn_id: Some("turn-1".into()),
        ..record
    };
    let first = store
        .save_usage_records(&[good.clone()])
        .expect("a valid record inserts");
    assert_eq!((first.inserted, first.skipped), (1, 0));
    let replay = store
        .save_usage_records(&[good])
        .expect("a replay is skipped, not an error");
    assert_eq!((replay.inserted, replay.skipped), (0, 1));
}

// ============================================================================
// AC-007 / AC-009 — SQL aggregation, performance, cache hit ratio.
// ============================================================================

/// The performance budgets of AC-007, **separately** for the two
/// paths:
///
/// * the aggregation (the user-visible query path) — < 1s
/// * the import of 100k rows (a one-off bulk write) — < 2s
///
/// The acceptance defines the budget on the **release** profile, so
/// that is where the exact numbers are enforced. The debug profile is
/// several times slower (same code: debug 4.3s vs release 1.6s), so
/// it gets a proportionally looser ceiling — enough to catch a
/// regression, without making the default `cargo test` run flaky.
///
/// Verify the release numbers with:
/// `cargo test --release --offline --test usage -- --nocapture`
const AGGREGATE_BUDGET: std::time::Duration = if cfg!(debug_assertions) {
    std::time::Duration::from_secs(4)
} else {
    std::time::Duration::from_secs(1)
};
const IMPORT_BUDGET: std::time::Duration = if cfg!(debug_assertions) {
    std::time::Duration::from_secs(10)
} else {
    std::time::Duration::from_secs(2)
};

#[test]
fn ac007_aggregation_is_sql_only_and_meets_its_budget() {
    let dir = tmp_dir("perf");
    let fixture = make_mcode_fixture(dir.path(), 100_000);
    let (_db, store) = tmp_usage_db("perf");

    let adapter = MCodeRuntimeDb::new(&fixture);

    // --- the import path (read the source + write the normalized table)
    let started = Instant::now();
    let records = adapter.scan().expect("scanning 100k rows");
    let scan_elapsed = started.elapsed();
    let started = Instant::now();
    store.save_usage_records(&records).unwrap();
    let insert_elapsed = started.elapsed();
    let import_elapsed = scan_elapsed + insert_elapsed;

    assert_eq!(records.len(), 100_000);
    assert_eq!(store.count_usage_records().unwrap(), 100_000);
    assert!(
        import_elapsed < IMPORT_BUDGET,
        "import of 100k rows took {import_elapsed:?} (scan {scan_elapsed:?} + insert {insert_elapsed:?}), budget {IMPORT_BUDGET:?}"
    );

    // --- the aggregation path (runs in SQL, without deserializing a
    //     single JSON blob)
    let started = Instant::now();
    let sessions = store.usage_sessions(None).unwrap();
    let aggregate_elapsed = started.elapsed();

    assert!(
        aggregate_elapsed < AGGREGATE_BUDGET,
        "aggregation took {aggregate_elapsed:?}, budget {AGGREGATE_BUDGET:?}"
    );
    assert!(!sessions.is_empty());

    println!(
        "AC-007 timings ({}): import {import_elapsed:?} (scan {scan_elapsed:?} + insert {insert_elapsed:?}), aggregate {aggregate_elapsed:?}",
        if cfg!(debug_assertions) { "debug" } else { "release" }
    );

    // The 5 atomic token classes come back, plus the derived prompt
    // total.
    let s = &sessions[0];
    assert!(s.llm_calls > 0);
    assert_eq!(s.input_tokens, 100 * s.llm_calls);
    assert_eq!(s.output_tokens, 50 * s.llm_calls);
    assert_eq!(s.reasoning_tokens, 10 * s.llm_calls);
    assert_eq!(s.cache_read_tokens, 900 * s.llm_calls);
    assert_eq!(s.cache_write_tokens, 0);
    assert_eq!(s.prompt_tokens, 1000 * s.llm_calls);
    assert_eq!(s.total_tokens, 1060 * s.llm_calls);
    assert!(s.cache_hit_ratio.is_some());
}

#[test]
fn ac007_a_group_without_prompt_has_no_ratio() {
    let (_db, store) = tmp_usage_db("emptyprompt");
    let record = UsageRecord {
        source: AgentSource::SelfRuns,
        source_row_id: Some(1),
        session_id: "empty".into(),
        turn_id: Some("step-1".into()),
        agent_name: None,
        model: None,
        ts_ms: 0,
        input_tokens: Some(0),
        output_tokens: Some(0),
        reasoning_tokens: None,
        cache_read_tokens: Some(0),
        cache_write_tokens: Some(0),
        latency_ms: None,
    };
    store.save_usage_records(&[record]).unwrap();

    let sessions = store.usage_sessions(None).unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(
        sessions[0].cache_hit_ratio, None,
        "an empty prompt means an unknown ratio, not 0%"
    );
}

#[test]
fn ac009_cache_hit_ratio_matches_the_direct_source_computation() {
    let dir = tmp_dir("ratio");
    // The sessions are **uneven on purpose**: different sizes *and*
    // different cache-hit profiles. The global ratio is weighted
    // (`SUM(cache_read) / SUM(prompt)`); an unweighted average of the
    // per-session ratios only happens to agree with it when every
    // session has the same size *and* the same profile.
    let fixture = make_mcode_fixture_uneven(
        dir.path(),
        &[
            // session          calls  input  cache_read
            ("session-big",       30,   100,     1900),
            ("session-mid",       10,   100,      900),
            ("session-small",      3,   100,      100),
        ],
    );
    let (_db, store) = tmp_usage_db("ratio");

    let adapter = MCodeRuntimeDb::new(&fixture);
    let records = adapter.scan().unwrap();
    store.save_usage_records(&records).unwrap();

    // The same ratio, computed straight from the source table.
    let conn = Connection::open(&fixture).unwrap();
    let (cache_read, prompt): (i64, i64) = conn
        .query_row(
            "SELECT SUM(cache_read_tokens),
                    SUM(input_tokens + cache_read_tokens + cache_write_tokens)
             FROM local_runtime_token_usage",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let direct = cache_read as f64 / prompt as f64;

    // ... and computed from the imported records.
    let sessions = store.usage_sessions(None).unwrap();
    assert_eq!(sessions.len(), 3, "three sessions in the fixture");
    let aggregated = store.usage_totals().unwrap().cache_hit_ratio.expect("a ratio");

    // The global ratio is **weighted**: the summed cached prompt tokens
    // over the summed prompt tokens — *not* the mean of the per-session
    // ratios.
    assert_eq!(aggregated, direct, "the imported ratio must match the source");

    // Each session carries the ratio of its own rows.
    let ratio_of = |sid: &str| -> f64 {
        sessions
            .iter()
            .find(|s| s.session_id == sid)
            .expect("the session is there")
            .cache_hit_ratio
            .expect("a ratio")
    };
    assert!(
        (ratio_of("session-big") - 1900.0 / 2000.0).abs() < 1e-12,
        "the big session's ratio"
    );
    assert!(
        (ratio_of("session-mid") - 900.0 / 1000.0).abs() < 1e-12,
        "the mid session's ratio"
    );
    assert!(
        (ratio_of("session-small") - 100.0 / 200.0).abs() < 1e-12,
        "the small session's ratio"
    );

    // The fixture keeps its discriminating power: the *unweighted* mean
    // of the per-session ratios is a different number, so an
    // implementation that averages instead of weighting cannot pass the
    // assertion above.
    let unweighted: f64 = sessions
        .iter()
        .map(|s| s.cache_hit_ratio.expect("a ratio"))
        .sum::<f64>()
        / sessions.len() as f64;
    assert!(
        (unweighted - direct).abs() > 1e-3,
        "the fixture must tell weighted and unweighted apart \
         (unweighted {unweighted} vs weighted {direct})"
    );

    // The fixture is built with the real source's proportions, so the
    // ratio lands in the 90%–99% band.
    assert!(
        (0.90..=0.99).contains(&direct),
        "fixture ratio {direct} outside the expected band"
    );
}

// ============================================================================
// AC-008 — this tool's own runs and imported records share one table.
// ============================================================================

#[test]
fn ac008_self_and_imported_records_are_aggregated_side_by_side() {
    let dir = tmp_dir("shared");
    let fixture = make_mcode_fixture(dir.path(), 6);
    let (_db, store) = tmp_usage_db("shared");

    // This tool's own run.
    let run_id = make_self_run(&store);
    let self_source = context_tools::usage::SelfRuns::new(store.clone());
    let self_records = self_source.scan().expect("scanning own runs");
    assert_eq!(self_records.len(), 1);
    assert_eq!(self_records[0].session_id, format!("run-{run_id}"));
    store.save_usage_records(&self_records).unwrap();

    // An imported external record.
    let adapter = MCodeRuntimeDb::new(&fixture);
    let imported = adapter.scan().unwrap();
    store.save_usage_records(&imported).unwrap();

    // Both land in the same table and one query sees both.
    let sessions = store.usage_sessions(None).unwrap();
    let sources: Vec<&str> = sessions.iter().map(|s| s.source.as_str()).collect();
    assert!(sources.contains(&"self"), "the own run is missing: {sources:?}");
    assert!(sources.contains(&"mcode_runtime"), "the import is missing: {sources:?}");

    // The six counters of the own run come from the trace.
    let own = sessions.iter().find(|s| s.source == "self").unwrap();
    assert_eq!(own.input_tokens, 200);
    assert_eq!(own.output_tokens, 100);
    assert_eq!(own.reasoning_tokens, 20);
    assert_eq!(own.cache_read_tokens, 800);
    assert_eq!(own.cache_write_tokens, 0);
    assert_eq!(own.prompt_tokens, 1000);
    assert_eq!(own.total_tokens, 1120);
    assert_eq!(own.cache_hit_ratio, Some(0.8));

    // The pre-existing tables keep their structure.
    let conn = Connection::open(store.path()).unwrap();
    let mut stmt = conn.prepare("PRAGMA table_info(runs)").unwrap();
    let mut cols: Vec<String> = Vec::new();
    let mut rows = stmt.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        cols.push(row.get(1).unwrap());
    }
    assert_eq!(
        cols,
        vec![
            "id",
            "design_name",
            "design_path",
            "model",
            "user_input",
            "final_response",
            "total_tokens",
            "llm_total_tokens",
            "timestamp",
            "trace_json",
        ],
        "the runs table must not gain or lose columns"
    );
}

// ============================================================================
// AC-010 — the CLI works without the desktop app.
// ============================================================================

#[test]
fn ac010_cli_imports_and_queries_usage() {
    let dir = tmp_dir("cli");
    let fixture = make_mcode_fixture(dir.path(), 8);
    let db = dir.path().join("usage.db");

    let bin = env!("CARGO_BIN_EXE_ct");

    // `ct usage --help` lists the import and the query capability.
    let help = Command::new(bin)
        .args(["usage", "--help"])
        .output()
        .expect("running ct usage --help");
    assert!(help.status.success(), "usage --help must exit 0");
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(help_text.contains("import"), "no import sub-command: {help_text}");
    assert!(help_text.contains("sessions"), "no query sub-command: {help_text}");

    // Import from an explicit source into an explicit database.
    let import = Command::new(bin)
        .args([
            "usage",
            "import",
            "--source",
            fixture.to_str().unwrap(),
            "--db",
            db.to_str().unwrap(),
        ])
        .output()
        .expect("running ct usage import");
    assert!(import.status.success(), "import must exit 0");
    let import_text = String::from_utf8_lossy(&import.stdout);
    assert!(import_text.contains("inserted records : 8"), "{import_text}");

    // Query the sessions back.
    let sessions = Command::new(bin)
        .args(["usage", "sessions", "--db", db.to_str().unwrap()])
        .output()
        .expect("running ct usage sessions");
    assert!(sessions.status.success(), "sessions must exit 0");
    let text = String::from_utf8_lossy(&sessions.stdout);
    assert!(text.contains("prompt tok"), "{text}");
    assert!(text.contains("cache hit"), "{text}");

    // The summary reports token metrics only.
    let summary = Command::new(bin)
        .args(["usage", "summary", "--db", db.to_str().unwrap()])
        .output()
        .expect("running ct usage summary");
    assert!(summary.status.success(), "summary must exit 0");
    let text = String::from_utf8_lossy(&summary.stdout);
    assert!(text.contains("cache read tokens"), "{text}");
    for forbidden in ["usd", "price", "amount", "cost", "单价", "金额", "成本"] {
        assert!(
            !text.to_lowercase().contains(forbidden),
            "the CLI output must not mention {forbidden}: {text}"
        );
    }
}

// ============================================================================
// AC-012 — the compare mode carries a token dimension.
// ============================================================================

#[test]
fn ac012_diff_summary_carries_the_token_dimension() {
    use context_tools::compare::DiffSummary;
    use context_tools::trace::{AssembledSlot, SlotSource, Step, StepDetails, StepKind, Trace};

    let slot = |id: &str, tokens: usize, budget: usize| AssembledSlot {
        id: id.to_string(),
        kind: context_tools::types::SlotKind::Rules,
        position_index: 0,
        content: "x".into(),
        token_estimate: tokens,
        budget,
        strategy_applied: None,
        source: SlotSource::Static,
        notes: vec![],
    };

    let step = |prompt: u32, completion: u32| Step {
        step_index: 1,
        kind: StepKind::ModelSynthesis,
        timestamp: "2026-06-24T00:00:00Z".into(),
        latency_ms: 1,
        prompt_tokens: Some(prompt),
        completion_tokens: Some(completion),
        total_tokens: Some(prompt + completion),
        input_tokens: None,
        reasoning_tokens: None,
        cache_read_tokens: None,
        cache_write_tokens: None,
        details: Some(StepDetails::ModelSynthesis {
            content: "same".into(),
            finish_reason: None,
        }),
    };

    let mut left = Trace {
        design: "d".into(),
        model: "m".into(),
        turn_number: 1,
        timestamp: "2026-06-24T00:00:00Z".into(),
        user_input: "u".into(),
        slots: vec![slot("rules", 100, 500)],
        steps: vec![step(1000, 100)],
        total_tokens: 100,
        llm_total_tokens: 1100,
        context_window: 1000,
        utilization: 0.1,
        warnings: vec![],
    };
    let mut right = left.clone();
    // The right arm runs with a smaller budget for the same slot.
    right.slots = vec![slot("rules", 60, 300)];
    right.steps = vec![step(400, 40)];

    let summary = DiffSummary::compute(&left, &right);

    // The provider-level token dimension.
    assert_eq!(summary.prompt_tokens, (1000, 400));
    assert_eq!(summary.completion_tokens, (100, 40));

    // The slot-level token dimension.
    assert_eq!(summary.slot_usage.len(), 1);
    let s = &summary.slot_usage[0];
    assert_eq!(s.id, "rules");
    assert_eq!(s.left_tokens, 100);
    assert_eq!(s.right_tokens, 60);
    assert_eq!(s.left_budget, 500);
    assert_eq!(s.right_budget, 300);
    assert_eq!(s.token_delta(), -40);

    left.steps.clear();
    let _ = left;
}

// ============================================================================
// AC-013 — old traces still load.
// ============================================================================

#[test]
fn ac013_old_trace_json_still_deserializes() {
    // The exact shape stored before this change (see the fixture in
    // `src/store.rs`).
    let old = r#"{"design":"t","model":"m","turn_number":1,"timestamp":"2026-06-24T00:00:00Z","user_input":"hi","slots":[],"steps":[{"step_index":1,"kind":"model_synthesis","timestamp":"2026-06-24T00:00:00Z","latency_ms":5,"prompt_tokens":1000,"completion_tokens":100,"total_tokens":1100}],"total_tokens":10,"llm_total_tokens":20,"context_window":100000,"utilization":0.0001,"warnings":[]}"#;

    let trace: context_tools::trace::Trace = serde_json::from_str(old).expect("old trace parses");
    assert_eq!(trace.steps.len(), 1);
    let step = &trace.steps[0];
    assert_eq!(step.prompt_tokens, Some(1000));
    assert_eq!(step.completion_tokens, Some(100));
    assert_eq!(step.total_tokens, Some(1100));

    // The new fields are absent — and therefore None, never 0.
    assert_eq!(step.input_tokens, None);
    assert_eq!(step.reasoning_tokens, None);
    assert_eq!(step.cache_read_tokens, None);
    assert_eq!(step.cache_write_tokens, None);

    // A run stored in the old format still opens.
    let (_db, store) = tmp_usage_db("oldtrace");
    let id = store
        .save_run("t", "/x", "m", "hi", "yo", 10, 20, "2026-06-24T00:00:00Z", old)
        .unwrap();
    let run = store.get_run(id).unwrap().expect("the old run is there");
    let parsed: context_tools::trace::Trace =
        serde_json::from_str(&run.trace_json).expect("the stored trace parses");
    assert_eq!(parsed.steps.len(), 1);
}

// ============================================================================
// Dimension breakdown (the "time / model / agent" views).
// ============================================================================

#[test]
fn usage_breaks_down_by_day_model_and_agent() {
    let dir = tmp_dir("dims");
    let fixture = make_mcode_fixture(dir.path(), 12);
    let (_db, store) = tmp_usage_db("dims");

    let adapter = MCodeRuntimeDb::new(&fixture);
    store.save_usage_records(&adapter.scan().unwrap()).unwrap();

    let by_model = store.usage_by_dimension(UsageDimension::Model).unwrap();
    assert!(by_model.iter().any(|d| d.key == "test-model"));
    assert!(by_model.iter().any(|d| d.key == "(unknown)"));

    let by_agent = store.usage_by_dimension(UsageDimension::Agent).unwrap();
    assert!(by_agent.iter().any(|d| d.key == "general"));

    let by_day = store.usage_by_dimension(UsageDimension::Day).unwrap();
    assert_eq!(by_day.len(), 1, "the fixture lives on a single day");
    assert!(by_day[0].totals.llm_calls > 0);
}

/// The exact API the desktop app's commands use — kept compiling here
/// so the command surface cannot drift from the library.
#[test]
fn the_api_the_desktop_commands_use_is_covered() {
    // The default source path points at MCode's runtime database.
    let default_path = MCodeRuntimeDb::default_path();
    assert!(default_path.to_string_lossy().ends_with("runtime-state.sqlite"));

    // Import into a scratch database.
    let dir = tmp_dir("commands");
    let fixture = make_mcode_fixture(dir.path(), 4);
    let (_db, store) = tmp_usage_db("commands");

    let adapter = MCodeRuntimeDb::new(fixture);
    let records = adapter.scan().unwrap();
    let sessions = adapter.sessions().unwrap();
    let mut stats = store.save_usage_records(&records).unwrap();
    stats.sessions = store.save_usage_sessions(&sessions).unwrap();
    assert_eq!(stats.inserted, 4);
    assert_eq!(stats.sessions, 4);

    // The three queries the commands expose.
    let totals = store.usage_totals().unwrap();
    assert_eq!(totals.llm_calls, 4);
    let per_session = store.usage_sessions(Some(10)).unwrap();
    assert!(!per_session.is_empty());
    let per_model = store.usage_by_dimension(UsageDimension::Model).unwrap();
    assert!(!per_model.is_empty());
    let per_day = store.usage_by_dimension(UsageDimension::Day).unwrap();
    assert_eq!(per_day.len(), 1);
}

/// The session usage type is what the CLI and the UI render.
#[test]
fn session_usage_carries_the_six_classes() {    let s = SessionUsage {
        source: "mcode_runtime".into(),
        session_id: "s".into(),
        title: None,
        agent_name: None,
        llm_calls: 1,
        input_tokens: 1,
        output_tokens: 2,
        reasoning_tokens: 3,
        cache_read_tokens: 4,
        cache_write_tokens: 5,
        prompt_tokens: 10,
        total_tokens: 15,
        cache_hit_ratio: Some(0.4),
        first_ts_ms: 1,
        last_ts_ms: 2,
    };
    let json = serde_json::to_value(&s).unwrap();
    assert!(json.get("prompt_tokens").is_some());
    assert!(json.get("cache_hit_ratio").is_some());
    assert_eq!(json.as_object().unwrap().len(), 15);
}
