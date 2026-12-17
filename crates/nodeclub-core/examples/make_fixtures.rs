//! Golden-diff fixture generator: writes pi JSONL sessions, an OpenCode
//! database, and a Hermes database into a directory so both dumpers scan
//! byte-identical inputs (master plan, phase 1 gate).
//!
//! ```sh
//! cargo run -q -p nodeclub-core --example make_fixtures -- <fixture-dir>
//! ```

use std::fs;
use std::path::Path;

use rusqlite::{Connection, params};

/// 2026-09-16T10:00:00Z and 2026-09-15T09:00:00Z, epoch seconds / ms.
const TODAY_MS: i64 = 1_789_552_800_000;
const YESTERDAY_MS: i64 = 1_789_462_800_000;
const TODAY_EPOCH: f64 = 1_789_552_800.0;
const YESTERDAY_EPOCH: f64 = 1_789_462_800.0;
/// A stale-but-recent-enough mtime for the watcher: 10 min before the pinned
/// now, so the pi fixture agent classifies as idle, not stale.
const IDLE_MTIME_SECS: i64 = 1_789_559_400;

fn main() {
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| panic!("usage: make_fixtures <fixture-dir>"));
    let root = Path::new(&dir);
    fs::create_dir_all(root).unwrap();

    make_pi(root);
    make_opencode(root);
    make_hermes(root);
    println!("fixtures written to {}", root.display());
}

// MARK: - Pi

fn make_pi(root: &Path) {
    let sessions = root.join("sessions");
    fs::create_dir_all(sessions.join("project-a")).unwrap();
    fs::create_dir_all(sessions.join("project-b")).unwrap();

    // A nodeclub session with today + yesterday turns (kept), plus one
    // openrouter turn (filtered) and one malformed line (skipped).
    let project_a = sessions.join("project-a/sess_a.jsonl");
    fs::write(
        &project_a,
        concat!(
            "{\"type\":\"session\",\"cwd\":\"/tmp/fixture/project-a\"}\n",
            "{\"type\":\"message\",\"timestamp\":\"2026-09-16T10:00:00Z\",\"message\":{\"role\":\"assistant\",\"provider\":\"nodeclub\",\"model\":\"claude-x\",\"usage\":{\"input\":100,\"output\":50,\"totalTokens\":150,\"cost\":{\"total\":0.125}}}}\n",
            "{\"type\":\"message\",\"timestamp\":\"2026-09-16T11:30:00.500Z\",\"message\":{\"role\":\"assistant\",\"provider\":\"nodeclub\",\"model\":\"claude-y\",\"usage\":{\"input\":7,\"output\":3}}}\n",
            "{\"type\":\"message\",\"timestamp\":\"2026-09-15T09:00:00Z\",\"message\":{\"role\":\"assistant\",\"provider\":\"openrouter\",\"model\":\"gpt-z\",\"usage\":{\"input\":999}}}\n",
            "this is not json\n",
            "{\"type\":\"message\",\"timestamp\":\"2026-09-16T12:00:00Z\",\"message\":{\"role\":\"user\"}}\n",
        ),
    )
    .unwrap();

    // A nodeclub session with a subdirectory cwd; no cwd-bearing session entry
    // so P3's "first session entry with one" rule is exercised.
    let project_b = sessions.join("project-b/sess_b.jsonl");
    fs::write(
        &project_b,
        "{\"type\":\"message\",\"timestamp\":\"2026-09-16T09:59:00Z\",\"cwd\":\"/tmp/fixture/project-b/nested/\",\"message\":{\"role\":\"assistant\",\"provider\":\"nodeclub\",\"model\":\"claude-x\",\"usage\":{\"input\":10,\"output\":5,\"cacheRead\":1000,\"cacheWrite\":200,\"reasoning\":40,\"cost\":{\"total\":0.005}}}}\n",
    )
    .unwrap();

    // A session whose turns are all filtered out: excluded entirely (P7).
    let filtered = sessions.join("project-a/sess_c.jsonl");
    fs::write(
        &filtered,
        concat!(
            "{\"type\":\"session\",\"cwd\":\"/tmp/fixture/project-c\"}\n",
            "{\"type\":\"message\",\"timestamp\":\"2026-09-16T10:00:00Z\",\"message\":{\"role\":\"assistant\",\"provider\":\"anthropic\",\"model\":\"claude\",\"usage\":{\"input\":1}}}\n",
        ),
    )
    .unwrap();

    set_mtime(&project_a, IDLE_MTIME_SECS);
    set_mtime(&project_b, IDLE_MTIME_SECS - 600);
    set_mtime(&filtered, IDLE_MTIME_SECS - 1200);
}

fn set_mtime(path: &Path, secs: i64) {
    let file = std::fs::File::open(path).unwrap();
    file.set_modified(
        std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs.unsigned_abs()),
    )
    .unwrap();
}

// MARK: - OpenCode

fn make_opencode(root: &Path) {
    let conn = Connection::open(root.join("opencode.db")).unwrap();
    conn.execute_batch(
        "CREATE TABLE session (
            id text PRIMARY KEY,
            project_id text NOT NULL,
            directory text NOT NULL,
            time_created integer NOT NULL,
            time_updated integer NOT NULL
        );
        CREATE TABLE message (
            id text PRIMARY KEY,
            session_id text NOT NULL,
            time_created integer NOT NULL,
            time_updated integer NOT NULL,
            data text NOT NULL
        );",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session VALUES ('ses_a','proj_a','/tmp/fixture/oc-project',?,?)",
        params![TODAY_MS, TODAY_MS],
    )
    .unwrap();
    let messages = [
        (
            "msg_a1",
            "ses_a",
            TODAY_MS,
            "{\"role\":\"assistant\",\"providerID\":\"nodeclub\",\"modelID\":\"claude-x\",\"tokens\":{\"total\":1234,\"input\":900,\"output\":334,\"reasoning\":0,\"cache\":{\"read\":50,\"write\":10}},\"cost\":0.02,\"finish\":\"stop\"}",
        ),
        (
            "msg_a2",
            "ses_a",
            YESTERDAY_MS,
            "{\"role\":\"assistant\",\"providerID\":\"nodeclub\",\"modelID\":\"claude-y\",\"tokens\":{\"input\":100,\"output\":20},\"cost\":0.0,\"finish\":\"stop\"}",
        ),
        (
            "msg_a3",
            "ses_a",
            TODAY_MS,
            "{\"role\":\"assistant\",\"providerID\":\"openrouter\",\"modelID\":\"gpt-z\",\"tokens\":{\"total\":500},\"cost\":0.0,\"finish\":\"stop\"}",
        ),
    ];
    for (id, session, ts, data) in messages {
        conn.execute(
            "INSERT INTO message VALUES (?,?,?,?,?)",
            params![id, session, ts, ts, data],
        )
        .unwrap();
    }
}

// MARK: - Hermes

fn make_hermes(root: &Path) {
    let profiles = root.join("hermes").join("profiles").join("work");
    fs::create_dir_all(&profiles).unwrap();

    let main_db = root.join("hermes").join("state.db");
    create_hermes_schema(&main_db, true);
    let conn = Connection::open(&main_db).unwrap();
    insert_session(
        &conn,
        "ses_h1",
        Some("/tmp/fixture/hermes-project"),
        TODAY_EPOCH,
        None,
        TODAY_EPOCH + 60.0,
    );
    insert_session(
        &conn,
        "ses_h2",
        Some(""),
        YESTERDAY_EPOCH,
        Some(YESTERDAY_EPOCH + 300.0),
        YESTERDAY_EPOCH,
    );
    conn.execute(
        "INSERT INTO messages (session_id, role, content, timestamp) VALUES
            ('ses_h1','assistant','x',?),('ses_h2','assistant','y',?)",
        params![TODAY_EPOCH + 30.0, YESTERDAY_EPOCH + 10.0],
    )
    .unwrap();
    insert_route(
        &conn,
        "ses_h1",
        "claude-x",
        "https://api.nodeclub.ai/v1",
        500,
        200,
        0.01,
        2,
    );
    insert_route(
        &conn,
        "ses_h1",
        "gpt-z",
        "https://openrouter.ai/api/v1",
        999,
        999,
        0.9,
        5,
    );
    insert_route(
        &conn,
        "ses_h2",
        "claude-x",
        "https://api.nodeclub.ai/v1",
        10,
        5,
        0.0,
        1,
    );

    let profile_db = profiles.join("state.db");
    create_hermes_schema(&profile_db, false);
    let conn = Connection::open(&profile_db).unwrap();
    // No route table → this database exercises the session-row fallback
    // query (H1); cwd NULL → the "Hermes" fallback project (H6).
    insert_session(
        &conn,
        "ses_p1",
        None,
        TODAY_EPOCH - 100.0,
        None,
        TODAY_EPOCH - 100.0,
    );
}

fn create_hermes_schema(path: &Path, with_route_table: bool) {
    let conn = Connection::open(path).unwrap();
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
        );
        CREATE TABLE messages (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id TEXT NOT NULL,
            role TEXT NOT NULL,
            content TEXT,
            timestamp REAL NOT NULL
        );",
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
            );",
        )
        .unwrap();
    }
}

#[allow(clippy::too_many_arguments)]
fn insert_session(
    conn: &Connection,
    id: &str,
    cwd: Option<&str>,
    started_at: f64,
    ended_at: Option<f64>,
    last_activity_at: f64,
) {
    conn.execute(
        "INSERT INTO sessions (id, source, model, cwd, started_at, ended_at, last_activity_at, billing_base_url)
         VALUES (?, 'cli', 'claude-x', ?, ?, ?, ?, 'https://api.nodeclub.ai/v1')",
        params![id, cwd, started_at, ended_at, last_activity_at],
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
    cost: f64,
    api_calls: i64,
) {
    conn.execute(
        "INSERT INTO session_model_usage (session_id, model, billing_provider, billing_base_url,
                                          api_call_count, input_tokens, output_tokens, estimated_cost_usd)
         VALUES (?,?,?,?,?,?,?,?)",
        params![session, model, "custom:nodeclub", base_url, api_calls, input, output, cost],
    )
    .unwrap();
}
