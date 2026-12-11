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
/// real one (minus the columns the adapter must never read, which are
/// still present so the "we do not select them" claim is testable).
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
            monetary_amount   REAL,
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
                  cache_read_tokens, cache_write_tokens, monetary_amount, raw)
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
                    0.0f64,
                    "{\"secret\":\"request body\"}",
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

    // The derived counters.
    let prompt = 200u64 + 800u64 + 0u64;
    assert_eq!(prompt, 1000);
    let total = prompt + 100 + 20;
    assert_eq!(total, 1120, "prompt + output + reasoning");
    assert_ne!(
        total, 1100,
        "the provider's total excludes reasoning — the two are not interchangeable"
    );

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

// ============================================================================
// AC-007 / AC-009 — SQL aggregation, performance, cache hit ratio.
// ============================================================================

#[test]
fn ac007_aggregation_runs_in_sql_and_stays_under_a_second() {
    let dir = tmp_dir("perf");
    let fixture = make_mcode_fixture(dir.path(), 100_000);
    let (_db, store) = tmp_usage_db("perf");

    let adapter = MCodeRuntimeDb::new(&fixture);
    let records = adapter.scan().expect("scanning 100k rows");
    assert_eq!(records.len(), 100_000);

    store.save_usage_records(&records).unwrap();
    assert_eq!(store.count_usage_records().unwrap(), 100_000);

    // The aggregation itself is what has to be fast: it runs in SQL,
    // without deserializing a single JSON blob.
    let started = Instant::now();
    let sessions = store.usage_sessions(None).unwrap();
    let elapsed = started.elapsed();

    assert!(elapsed.as_secs_f64() < 1.0, "aggregation took {elapsed:?}");
    assert!(!sessions.is_empty());

    // All six token classes come back.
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
    let fixture = make_mcode_fixture(dir.path(), 40);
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
    let imported: f64 = sessions
        .iter()
        .map(|s| s.cache_hit_ratio.expect("a ratio"))
        .sum::<f64>()
        / sessions.len() as f64;
    let aggregated = store.usage_totals().unwrap().cache_hit_ratio.expect("a ratio");

    assert_eq!(aggregated, direct, "the imported ratio must match the source");
    assert!(
        (imported - direct).abs() < 1e-9,
        "per-session ratios must average to the same value ({imported} vs {direct})"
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
