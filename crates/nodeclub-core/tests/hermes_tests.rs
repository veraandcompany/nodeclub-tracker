//! 1:1 port of `HermesSessionReaderTests.swift` (behaviors H1–H8, D4).
//! Fixtures and schema are copied verbatim from the Swift tests.

use chrono::{DateTime, FixedOffset, TimeZone, Utc};
use nodeclub_core::hermes::{self, HermesAgent, database_urls, default_home, snapshot};
use nodeclub_core::pi_watcher::Status;
use nodeclub_core::usage::UsageSnapshot;
use rusqlite::{Connection, params};
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

/// 2026-09-16T12:00:00Z — same pinned `now` as the Swift tests.
const NOW_SECS: i64 = 1_789_560_000;
const NOW_EPOCH: f64 = NOW_SECS as f64;
// 2026-09-16T10:00:00Z (today) and 2026-09-15T09:00:00Z (yesterday), epoch seconds.
const TODAY_EPOCH: f64 = 1_789_552_800.0;
const YESTERDAY_EPOCH: f64 = 1_789_462_800.0;

fn now() -> DateTime<Utc> {
    Utc.timestamp_opt(NOW_SECS, 0).single().unwrap()
}

fn utc_offset() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap()
}

const NODE_CLUB_URL: &str = "https://api.nodeclub.ai/v1";
const OPEN_ROUTER_URL: &str = "https://openrouter.ai/api/v1";

// MARK: - Fixtures

fn make_home() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn make_database(dir: &Path, with_route_table: bool) -> PathBuf {
    let db_path = dir.join("state.db");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE sessions (
            id TEXT PRIMARY KEY,
            source TEXT NOT NULL,
            model TEXT,
            cwd TEXT,
            started_at REAL NOT NULL,
            ended_at REAL,
            end_reason TEXT,
            last_activity_at REAL,
            input_tokens INTEGER DEFAULT 0,
            output_tokens INTEGER DEFAULT 0,
            cache_read_tokens INTEGER DEFAULT 0,
            cache_write_tokens INTEGER DEFAULT 0,
            reasoning_tokens INTEGER DEFAULT 0,
            estimated_cost_usd REAL,
            api_call_count INTEGER DEFAULT 0,
            billing_provider TEXT,
            billing_base_url TEXT,
            billing_mode TEXT
        )",
    )
    .unwrap();
    conn.execute_batch(
        "CREATE TABLE messages (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id TEXT NOT NULL,
            role TEXT NOT NULL,
            content TEXT,
            timestamp REAL NOT NULL
        )",
    )
    .unwrap();
    if with_route_table {
        conn.execute_batch(
            "CREATE TABLE session_model_usage (
                session_id TEXT NOT NULL,
                model TEXT NOT NULL,
                billing_provider TEXT NOT NULL DEFAULT '',
                billing_base_url TEXT NOT NULL DEFAULT '',
                billing_mode TEXT NOT NULL DEFAULT '',
                task TEXT NOT NULL DEFAULT '',
                api_call_count INTEGER NOT NULL DEFAULT 0,
                input_tokens INTEGER NOT NULL DEFAULT 0,
                output_tokens INTEGER NOT NULL DEFAULT 0,
                cache_read_tokens INTEGER NOT NULL DEFAULT 0,
                cache_write_tokens INTEGER NOT NULL DEFAULT 0,
                reasoning_tokens INTEGER NOT NULL DEFAULT 0,
                estimated_cost_usd REAL NOT NULL DEFAULT 0,
                actual_cost_usd REAL NOT NULL DEFAULT 0,
                first_seen REAL,
                last_seen REAL,
                PRIMARY KEY (session_id, model, billing_provider, billing_base_url, billing_mode, task)
            )",
        )
        .unwrap();
    }
    db_path
}

#[allow(clippy::too_many_arguments)]
fn insert_session(
    conn: &Connection,
    id: &str,
    source: &str,
    model: Option<&str>,
    cwd: Option<&str>,
    started_at: f64,
    ended_at: Option<f64>,
    end_reason: Option<&str>,
    last_activity_at: Option<f64>,
    input: i64,
    output: i64,
    cost: f64,
    api_calls: i64,
    base_url: Option<&str>,
) {
    conn.execute(
        "INSERT INTO sessions (id, source, model, cwd, started_at, ended_at, end_reason,
                              last_activity_at, input_tokens, output_tokens,
                              estimated_cost_usd, api_call_count, billing_base_url)
         VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
        params![
            id,
            source,
            model,
            cwd,
            started_at,
            ended_at,
            end_reason,
            last_activity_at,
            input,
            output,
            cost,
            api_calls,
            base_url,
        ],
    )
    .unwrap();
}

#[allow(clippy::too_many_arguments)]
fn insert_route(
    conn: &Connection,
    session: &str,
    model: &str,
    base_url: &str,
    input: i64,
    output: i64,
    cache_read: i64,
    cache_write: i64,
    reasoning: i64,
    cost: f64,
    api_calls: i64,
) {
    let provider = if base_url.contains("nodeclub") {
        "custom:nodeclub"
    } else {
        "openrouter"
    };
    conn.execute(
        "INSERT INTO session_model_usage (session_id, model, billing_provider, billing_base_url,
                                         api_call_count, input_tokens, output_tokens,
                                         cache_read_tokens, cache_write_tokens, reasoning_tokens,
                                         estimated_cost_usd)
         VALUES (?,?,?,?,?,?,?,?,?,?,?)",
        params![
            session,
            model,
            provider,
            base_url,
            api_calls,
            input,
            output,
            cache_read,
            cache_write,
            reasoning,
            cost,
        ],
    )
    .unwrap();
}

fn insert_message(conn: &Connection, session: &str, ts: f64, role: &str) {
    conn.execute(
        "INSERT INTO messages (session_id, role, content, timestamp) VALUES (?,?,?,?)",
        params![session, role, format!("row for {session}"), ts],
    )
    .unwrap();
}

fn snapshot_of(db_path: &Path) -> UsageSnapshot {
    snapshot(&[db_path.to_path_buf()], now(), utc_offset())
}

// MARK: - Snapshot: provider filter

#[test]
fn only_node_club_routes_count() {
    let home = make_home();
    let db_path = make_database(home.path(), true);
    let conn = Connection::open(&db_path).unwrap();

    // ses_a: nodeclub (100/40) + openrouter (40/20) on the same session.
    insert_session(
        &conn,
        "ses_a",
        "cli",
        None,
        Some("/tmp/projA"),
        TODAY_EPOCH,
        None,
        None,
        None,
        0,
        0,
        0.0,
        0,
        None,
    );
    insert_route(
        &conn,
        "ses_a",
        "qwen3.8-27b",
        NODE_CLUB_URL,
        100,
        40,
        10,
        2,
        3,
        0.5,
        3,
    );
    insert_route(
        &conn,
        "ses_a",
        "deepseek-v4",
        OPEN_ROUTER_URL,
        40,
        20,
        0,
        0,
        0,
        0.1,
        2,
    );
    // ses_b: openrouter only → excluded entirely, projB must not appear.
    insert_session(
        &conn,
        "ses_b",
        "cli",
        None,
        Some("/tmp/projB"),
        TODAY_EPOCH,
        None,
        None,
        None,
        0,
        0,
        0.0,
        0,
        None,
    );
    insert_route(
        &conn,
        "ses_b",
        "deepseek-v4",
        OPEN_ROUTER_URL,
        50,
        10,
        0,
        0,
        0,
        0.0,
        2,
    );

    let snapshot = snapshot_of(&db_path);
    assert_eq!(snapshot.all_time.input, 100);
    assert_eq!(snapshot.all_time.output, 40);
    assert_eq!(snapshot.all_time.total_tokens, 140);
    assert_eq!(snapshot.all_time.cost, 0.5);
    assert_eq!(snapshot.all_time.turn_count, 3);
    assert_eq!(snapshot.today, snapshot.all_time);
    assert_eq!(snapshot.session_count, 1);
    let models: HashSet<&str> = snapshot.by_model.keys().map(String::as_str).collect();
    assert_eq!(models, HashSet::from(["qwen3.8-27b"]));
    let names: Vec<&str> = snapshot
        .by_project
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(names, ["projA"]);
    assert_eq!(snapshot.by_project[0].session_count, 1);
    assert_eq!(snapshot.by_project[0].usage.total_tokens, 140);
    assert_eq!(snapshot.by_day["2026-09-16"].total_tokens, 140);
}

// MARK: - Snapshot: day attribution

#[test]
fn day_attribution_uses_started_at() {
    let home = make_home();
    let db_path = make_database(home.path(), true);
    let conn = Connection::open(&db_path).unwrap();

    // Started today.
    insert_session(
        &conn,
        "ses_today",
        "cli",
        None,
        Some("/tmp/a"),
        TODAY_EPOCH,
        None,
        None,
        None,
        0,
        0,
        0.0,
        0,
        None,
    );
    insert_route(
        &conn,
        "ses_today",
        "m1",
        NODE_CLUB_URL,
        10,
        10,
        0,
        0,
        0,
        0.0,
        1,
    );
    // Started yesterday; its activity timestamps are also yesterday.
    insert_session(
        &conn,
        "ses_yesterday",
        "cli",
        None,
        Some("/tmp/b"),
        YESTERDAY_EPOCH,
        None,
        None,
        Some(YESTERDAY_EPOCH + 1800.0),
        0,
        0,
        0.0,
        0,
        None,
    );
    insert_route(
        &conn,
        "ses_yesterday",
        "m1",
        NODE_CLUB_URL,
        5,
        5,
        0,
        0,
        0,
        0.0,
        1,
    );
    insert_message(
        &conn,
        "ses_yesterday",
        YESTERDAY_EPOCH + 1800.0,
        "assistant",
    );

    let snapshot = snapshot_of(&db_path);
    assert_eq!(snapshot.by_day["2026-09-16"].total_tokens, 20);
    assert_eq!(snapshot.by_day["2026-09-15"].total_tokens, 10);
    assert_eq!(snapshot.today.total_tokens, 20);
    assert_eq!(snapshot.all_time.total_tokens, 30);
}

// MARK: - Snapshot: schema fallback

#[test]
fn fallback_to_sessions_rows_without_route_table() {
    let home = make_home();
    let db_path = make_database(home.path(), false);
    let conn = Connection::open(&db_path).unwrap();

    insert_session(
        &conn,
        "ses_a",
        "cli",
        Some("m1"),
        Some("/tmp/projC"),
        TODAY_EPOCH,
        None,
        None,
        None,
        70,
        30,
        0.2,
        4,
        Some(NODE_CLUB_URL),
    );
    insert_session(
        &conn,
        "ses_b",
        "cli",
        None,
        Some("/tmp/projD"),
        TODAY_EPOCH,
        None,
        None,
        None,
        10,
        10,
        0.0,
        1,
        Some(OPEN_ROUTER_URL),
    );

    let snapshot = snapshot_of(&db_path);
    assert_eq!(snapshot.all_time.input, 70);
    assert_eq!(snapshot.all_time.output, 30);
    assert_eq!(snapshot.all_time.cost, 0.2);
    assert_eq!(snapshot.session_count, 1);
    let models: HashSet<&str> = snapshot.by_model.keys().map(String::as_str).collect();
    assert_eq!(models, HashSet::from(["m1"]));
    let names: Vec<&str> = snapshot
        .by_project
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(names, ["projC"]);
}

// MARK: - Snapshot: resilience

#[test]
fn missing_database_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing-state.db");
    let snapshot = snapshot(&[missing], now(), utc_offset());
    assert_eq!(snapshot, UsageSnapshot::empty());
}

#[test]
fn corrupt_database_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("state.db");
    fs::write(&db_path, "this is not a sqlite database").unwrap();
    let snapshot = snapshot(&[db_path], now(), utc_offset());
    assert_eq!(snapshot, UsageSnapshot::empty());
}

// MARK: - Snapshot: projects

#[test]
fn gateway_sessions_without_cwd_use_fallback_project() {
    let home = make_home();
    let db_path = make_database(home.path(), true);
    let conn = Connection::open(&db_path).unwrap();

    insert_session(
        &conn,
        "ses_telegram",
        "telegram",
        None,
        None,
        TODAY_EPOCH,
        None,
        None,
        None,
        0,
        0,
        0.0,
        0,
        None,
    );
    insert_route(
        &conn,
        "ses_telegram",
        "m1",
        NODE_CLUB_URL,
        10,
        5,
        0,
        0,
        0,
        0.0,
        1,
    );

    let snapshot = snapshot_of(&db_path);
    assert_eq!(snapshot.all_time.total_tokens, 15);
    let names: Vec<&str> = snapshot
        .by_project
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(names, ["Hermes"]);
    assert_eq!(snapshot.by_project[0].path, "");
    assert_eq!(snapshot.by_project[0].session_count, 1);
}

#[test]
fn session_with_multiple_node_club_routes_counts_session_once() {
    let home = make_home();
    let db_path = make_database(home.path(), true);
    let conn = Connection::open(&db_path).unwrap();

    // Two models on the same NodeClub endpoint in one session.
    insert_session(
        &conn,
        "ses_a",
        "cli",
        None,
        Some("/tmp/multi"),
        TODAY_EPOCH,
        None,
        None,
        None,
        0,
        0,
        0.0,
        0,
        None,
    );
    insert_route(
        &conn,
        "ses_a",
        "model-a",
        NODE_CLUB_URL,
        10,
        10,
        0,
        0,
        0,
        0.0,
        1,
    );
    insert_route(
        &conn,
        "ses_a",
        "model-b",
        NODE_CLUB_URL,
        1,
        1,
        0,
        0,
        0,
        0.0,
        1,
    );

    let snapshot = snapshot_of(&db_path);
    assert_eq!(snapshot.all_time.total_tokens, 22);
    assert_eq!(snapshot.session_count, 1);
    assert_eq!(snapshot.by_project[0].session_count, 1);
    let models: HashSet<&str> = snapshot.by_model.keys().map(String::as_str).collect();
    assert_eq!(models, HashSet::from(["model-a", "model-b"]));
}

// MARK: - Database discovery

#[test]
fn profile_databases_are_discovered_and_aggregated() {
    let home = make_home();
    let main_db = make_database(home.path(), true);
    let profile_dir = home.path().join("profiles").join("coder");
    fs::create_dir_all(&profile_dir).unwrap();
    let profile_db = make_database(&profile_dir, true);
    // Non-DB clutter in the profile dir must be ignored.
    fs::write(profile_dir.join("notes.txt"), "junk").unwrap();

    let conn = Connection::open(&main_db).unwrap();
    insert_session(
        &conn,
        "ses_a",
        "cli",
        None,
        Some("/tmp/p1"),
        TODAY_EPOCH,
        None,
        None,
        None,
        0,
        0,
        0.0,
        0,
        None,
    );
    insert_route(&conn, "ses_a", "m1", NODE_CLUB_URL, 10, 10, 0, 0, 0, 0.0, 1);

    let conn = Connection::open(&profile_db).unwrap();
    insert_session(
        &conn,
        "ses_b",
        "cli",
        None,
        Some("/tmp/p2"),
        TODAY_EPOCH,
        None,
        None,
        None,
        0,
        0,
        0.0,
        0,
        None,
    );
    insert_route(&conn, "ses_b", "m1", NODE_CLUB_URL, 5, 5, 0, 0, 0, 0.0, 1);

    let urls = database_urls(home.path());
    assert_eq!(
        urls,
        vec![
            main_db.canonicalize().unwrap(),
            profile_db.canonicalize().unwrap()
        ]
    );

    let snapshot = snapshot(&urls, now(), utc_offset());
    assert_eq!(snapshot.all_time.total_tokens, 30);
    assert_eq!(snapshot.session_count, 2);
    let names: Vec<&str> = snapshot
        .by_project
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(names, ["p1", "p2"]);
}

// MARK: - Watcher

fn agents_of(db_path: &Path) -> Vec<HermesAgent> {
    hermes::find_agents_default_windows(&[db_path.to_path_buf()], now())
}

#[test]
fn watcher_lists_only_live_node_club_sessions() {
    let home = make_home();
    let db_path = make_database(home.path(), true);
    let conn = Connection::open(&db_path).unwrap();

    // Live, active 30s ago → working.
    insert_session(
        &conn,
        "s1",
        "cli",
        None,
        Some("/tmp/w1"),
        TODAY_EPOCH,
        None,
        None,
        None,
        0,
        0,
        0.0,
        0,
        Some(NODE_CLUB_URL),
    );
    insert_message(&conn, "s1", NOW_EPOCH - 30.0, "assistant");
    // Live, active 10 min ago → idle.
    insert_session(
        &conn,
        "s2",
        "cli",
        None,
        Some("/tmp/w2"),
        TODAY_EPOCH,
        None,
        None,
        Some(NOW_EPOCH - 600.0),
        0,
        0,
        0.0,
        0,
        Some(NODE_CLUB_URL),
    );
    // Live on OpenRouter → excluded (strict NodeClub-only).
    insert_session(
        &conn,
        "s3",
        "cli",
        None,
        Some("/tmp/w3"),
        TODAY_EPOCH,
        None,
        None,
        None,
        0,
        0,
        0.0,
        0,
        Some(OPEN_ROUTER_URL),
    );
    insert_message(&conn, "s3", NOW_EPOCH - 10.0, "assistant");
    // Ended → excluded even though recent.
    insert_session(
        &conn,
        "s4",
        "cli",
        None,
        Some("/tmp/w4"),
        TODAY_EPOCH,
        Some(NOW_EPOCH - 100.0),
        Some("cli_close"),
        None,
        0,
        0,
        0.0,
        0,
        Some(NODE_CLUB_URL),
    );
    insert_message(&conn, "s4", NOW_EPOCH - 100.0, "assistant");
    // Live but stale (no activity in 1 h) → excluded.
    insert_session(
        &conn,
        "s5",
        "cli",
        None,
        Some("/tmp/w5"),
        NOW_EPOCH - 7200.0,
        None,
        None,
        Some(NOW_EPOCH - 3600.0),
        0,
        0,
        0.0,
        0,
        Some(NODE_CLUB_URL),
    );

    let agents = agents_of(&db_path);
    let ids: Vec<&str> = agents.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["s1", "s2"]);
    let statuses: Vec<Status> = agents.iter().map(|a| a.status).collect();
    assert_eq!(statuses, vec![Status::Working, Status::Idle]);
    let projects: Vec<&str> = agents.iter().map(|a| a.project.as_str()).collect();
    assert_eq!(projects, ["w1", "w2"]);
}

#[test]
fn watcher_uses_freshest_message_when_heartbeat_lags() {
    let home = make_home();
    let db_path = make_database(home.path(), true);
    let conn = Connection::open(&db_path).unwrap();

    // Stale heartbeat (10 min) but a fresh message (30 s) → working.
    insert_session(
        &conn,
        "s1",
        "cli",
        None,
        Some("/tmp/w1"),
        TODAY_EPOCH,
        None,
        None,
        Some(NOW_EPOCH - 600.0),
        0,
        0,
        0.0,
        0,
        Some(NODE_CLUB_URL),
    );
    insert_message(&conn, "s1", NOW_EPOCH - 30.0, "assistant");

    let agents = agents_of(&db_path);
    let ids: Vec<&str> = agents.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["s1"]);
    let statuses: Vec<Status> = agents.iter().map(|a| a.status).collect();
    assert_eq!(statuses, vec![Status::Working]);
}

#[test]
fn watcher_missing_database_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing-state.db");
    assert!(agents_of(&missing).is_empty());
}

// MARK: - Default home (D4, env injected)

#[test]
fn default_home_env_override() {
    let home = tempfile::tempdir().unwrap();
    let env: BTreeMap<String, OsString> = BTreeMap::new();
    assert_eq!(
        default_home(home.path(), &|key| env.get(key).cloned()),
        home.path().join(".hermes")
    );

    let mut env = env.clone();
    env.insert("HERMES_HOME".into(), OsString::from("/tmp/hermes-home"));
    assert_eq!(
        default_home(home.path(), &|key| env.get(key).cloned()),
        Path::new("/tmp/hermes-home")
    );

    // Empty HERMES_HOME falls back to ~/.hermes (unlike PI_SESSION_DIR).
    env.insert("HERMES_HOME".into(), OsString::new());
    assert_eq!(
        default_home(home.path(), &|key| env.get(key).cloned()),
        home.path().join(".hermes")
    );
}
