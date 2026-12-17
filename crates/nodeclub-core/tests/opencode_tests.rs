//! 1:1 port of `OpencodeSessionReaderTests.swift` (behaviors O1–O5, D3),
//! plus the O4 REAL/TEXT coercion test the handoff calls for. Fixtures and
//! schema are copied verbatim from the Swift tests.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset, TimeZone, Utc};
use nodeclub_core::opencode::{default_data_dir, default_database_path, snapshot};
use nodeclub_core::usage::UsageSnapshot;
use rusqlite::Connection;

/// 2026-09-16T12:00:00Z — same pinned `now` as the Swift tests.
const NOW_SECS: i64 = 1_789_560_000;

fn now() -> DateTime<Utc> {
    Utc.timestamp_opt(NOW_SECS, 0).single().unwrap()
}

fn utc_offset() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap()
}

fn providers(ids: &[&str]) -> HashSet<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

fn default_providers() -> HashSet<String> {
    nodeclub_core::pi_reader::default_providers()
}

// 2026-09-16T10:00:00Z and 2026-09-15T09:00:00Z, in epoch ms.
const TODAY_MS: i64 = 1_789_552_800_000;
const YESTERDAY_MS: i64 = 1_789_462_800_000;

// MARK: - Fixtures

fn exec(conn: &Connection, sql: &str) {
    conn.execute_batch(sql).unwrap();
}

fn create_schema(conn: &Connection) {
    exec(
        conn,
        "CREATE TABLE session (
            id text PRIMARY KEY,
            project_id text NOT NULL,
            directory text NOT NULL,
            time_created integer NOT NULL,
            time_updated integer NOT NULL
        )",
    );
    exec(
        conn,
        "CREATE TABLE message (
            id text PRIMARY KEY,
            session_id text NOT NULL,
            time_created integer NOT NULL,
            time_updated integer NOT NULL,
            data text NOT NULL
        )",
    );
}

fn insert_session(conn: &Connection, id: &str, directory: &str) {
    conn.execute(
        "INSERT INTO session (id, project_id, directory, time_created, time_updated) VALUES (?,?,?,?,?)",
        rusqlite::params![id, format!("proj_{id}"), directory, TODAY_MS, TODAY_MS],
    )
    .unwrap();
}

fn insert_message(conn: &Connection, id: &str, session: &str, ts: i64, data: &str) {
    conn.execute(
        "INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES (?,?,?,?,?)",
        rusqlite::params![id, session, ts, ts, data],
    )
    .unwrap();
}

/// Raw JSON `tokens` object body (keys/values verbatim, no braces).
fn assistant(provider: &str, model: &str, tokens_body: &str, cost: &str) -> String {
    format!(
        "{{\"role\":\"assistant\",\"providerID\":\"{provider}\",\"modelID\":\"{model}\",\"tokens\":{{{tokens_body}}},\"cost\":{cost},\"time\":{{\"created\":0}},\"finish\":\"stop\"}}"
    )
}

/// The Swift test database: ses_a (nodeclub today + openrouter today + user
/// row), ses_b (nodeclub yesterday), ses_c (openrouter only).
fn make_database() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("opencode.db");
    let conn = Connection::open(&db_path).unwrap();
    create_schema(&conn);
    insert_session(&conn, "ses_a", "/tmp/projA");
    insert_session(&conn, "ses_b", "/tmp/projB");
    insert_session(&conn, "ses_c", "/tmp/projC");

    // projA / ses_a: nodeclub today (100), openrouter today (40 — filtered), user row (ignored)
    insert_message(
        &conn,
        "m1",
        "ses_a",
        TODAY_MS,
        &assistant(
            "nodeclub",
            "qwen3.8-27b",
            "\"total\":100,\"input\":60,\"output\":40,\"reasoning\":2,\"cacheRead\":0,\"cacheWrite\":0",
            "0",
        ),
    );
    insert_message(
        &conn,
        "m2",
        "ses_a",
        TODAY_MS,
        &assistant(
            "openrouter",
            "deepseek-v4",
            "\"total\":40,\"input\":20,\"output\":20",
            "0.05",
        ),
    );
    insert_message(
        &conn,
        "m3",
        "ses_a",
        TODAY_MS,
        "{\"role\":\"user\",\"providerID\":\"nodeclub\",\"modelID\":\"qwen3.8-27b\",\"tokens\":{\"total\":999,\"input\":999,\"output\":0}}",
    );

    // projB / ses_b: nodeclub yesterday (10)
    insert_message(
        &conn,
        "m4",
        "ses_b",
        YESTERDAY_MS,
        &assistant(
            "nodeclub",
            "qwen3.8-27b",
            "\"total\":10,\"input\":5,\"output\":5",
            "0",
        ),
    );

    // projC / ses_c: openrouter only → project must not appear (slightly earlier ts)
    insert_message(
        &conn,
        "m5",
        "ses_c",
        TODAY_MS - 1_000,
        &assistant(
            "openrouter",
            "deepseek-v4",
            "\"total\":7,\"input\":3,\"output\":4",
            "0",
        ),
    );
    (dir, db_path)
}

// MARK: - Tests

#[test]
fn snapshot_rolls_up_with_provider_filter() {
    let (_dir, db_path) = make_database();
    let snapshot = snapshot(&db_path, &default_providers(), now(), utc_offset());
    // openrouter (40 + 7) and the user row (999) are excluded.
    assert_eq!(snapshot.all_time.total_tokens, 110);
    assert_eq!(snapshot.all_time.cost, 0.0);
    assert_eq!(snapshot.today.total_tokens, 100);
    assert_eq!(snapshot.session_count, 2);
    let models: HashSet<&str> = snapshot.by_model.keys().map(String::as_str).collect();
    assert_eq!(models, HashSet::from(["qwen3.8-27b"]));
    assert_eq!(snapshot.by_model["qwen3.8-27b"].total_tokens, 110);
    assert_eq!(snapshot.today_by_model["qwen3.8-27b"].total_tokens, 100);
    assert_eq!(snapshot.by_day["2026-09-16"].total_tokens, 100);
    assert_eq!(snapshot.by_day["2026-09-15"].total_tokens, 10);
    // projC (openrouter-only) is absent; per-project session counts are 1 each.
    let names: Vec<&str> = snapshot
        .by_project
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(names, ["projA", "projB"]);
    assert_eq!(snapshot.by_project[0].session_count, 1);
    assert_eq!(snapshot.by_project[0].usage.total_tokens, 100);
    assert_eq!(snapshot.by_project[1].usage.total_tokens, 10);
}

#[test]
fn snapshot_provider_override() {
    let (_dir, db_path) = make_database();
    let filtered = snapshot(&db_path, &providers(&["openrouter"]), now(), utc_offset());
    assert_eq!(filtered.all_time.total_tokens, 47);
    assert_eq!(filtered.all_time.cost, 0.05);
    let names: Vec<&str> = filtered
        .by_project
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(names, ["projA", "projC"]);

    // New: an empty provider set falls back to the default provider set.
    let fallback = snapshot(&db_path, &HashSet::new(), now(), utc_offset());
    assert_eq!(fallback.all_time.total_tokens, 110);
}

#[test]
fn missing_database_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing-opencode.db");
    let snapshot = snapshot(&missing, &default_providers(), now(), utc_offset());
    assert_eq!(snapshot, UsageSnapshot::empty());
}

#[test]
fn corrupt_database_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("opencode.db");
    fs::write(&db_path, "this is not a sqlite database").unwrap();
    let snapshot = snapshot(&db_path, &default_providers(), now(), utc_offset());
    assert_eq!(snapshot, UsageSnapshot::empty());
}

#[test]
fn default_data_dir_env_override() {
    let home = tempfile::tempdir().unwrap();
    let env: BTreeMap<String, OsString> = BTreeMap::new();

    // Default: <home>/.local/share/opencode
    assert_eq!(
        default_data_dir(home.path(), &|key| env.get(key).cloned()),
        home.path().join(".local/share").join("opencode")
    );

    // OPENCODE_DATA_DIR override wins.
    let mut env = env.clone();
    env.insert("OPENCODE_DATA_DIR".into(), OsString::from("/tmp/oc-dir"));
    assert_eq!(
        default_data_dir(home.path(), &|key| env.get(key).cloned()),
        Path::new("/tmp/oc-dir")
    );
    assert_eq!(
        default_database_path(&default_data_dir(home.path(), &|key| env.get(key).cloned())),
        Path::new("/tmp/oc-dir/opencode.db")
    );

    // Comma-separated: Swift drops empty segments, then takes the first and
    // trims it. A whitespace-only first segment falls through to XDG.
    env.insert("OPENCODE_DATA_DIR".into(), OsString::from(", /tmp/second"));
    assert_eq!(
        default_data_dir(home.path(), &|key| env.get(key).cloned()),
        Path::new("/tmp/second")
    );
    env.insert("OPENCODE_DATA_DIR".into(), OsString::from(" , /tmp/third"));
    assert_eq!(
        default_data_dir(home.path(), &|key| env.get(key).cloned()),
        home.path().join(".local/share").join("opencode")
    );

    // All entries empty → falls through to XDG.
    env.insert("OPENCODE_DATA_DIR".into(), OsString::from(" , "));
    assert_eq!(
        default_data_dir(home.path(), &|key| env.get(key).cloned()),
        home.path().join(".local/share").join("opencode")
    );

    // XDG_DATA_HOME overrides the base.
    env.clear();
    env.insert("XDG_DATA_HOME".into(), OsString::from("/tmp/xdg"));
    assert_eq!(
        default_data_dir(home.path(), &|key| env.get(key).cloned()),
        Path::new("/tmp/xdg/opencode")
    );
}

// MARK: - New tests (beyond the Swift suite)

/// O4: rusqlite must coerce like `sqlite3_column_int64` — REAL truncates,
/// TEXT parses a longest valid integer prefix, garbage is 0.
#[test]
fn snapshot_coerces_real_and_text_columns() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("opencode.db");
    let conn = Connection::open(&db_path).unwrap();
    create_schema(&conn);
    insert_session(&conn, "ses_a", "/tmp/projA");
    // total is REAL 99.9, input is TEXT "55", output is TEXT "abc".
    insert_message(
        &conn,
        "m1",
        "ses_a",
        TODAY_MS,
        &assistant(
            "nodeclub",
            "m",
            "\"total\":99.9,\"input\":\"55\",\"output\":\"abc\"",
            "0",
        ),
    );

    let snapshot = snapshot(&db_path, &default_providers(), now(), utc_offset());
    let usage = snapshot.by_model["m"];
    assert_eq!(usage.total_tokens, 99); // REAL 99.9 truncates
    assert_eq!(usage.input, 55); // TEXT "55" parses
    assert_eq!(usage.output, 0); // TEXT "abc" → 0
}
