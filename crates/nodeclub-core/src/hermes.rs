//! Port of `HermesSessionReader.swift` + `HermesSessionWatcher` (behaviors
//! H1–H8, D4).
//!
//! Read-only access to Hermes Agent's SQLite state (`~/.hermes/state.db`,
//! plus `~/.hermes/profiles/<name>/state.db` for named profiles).
//!
//! Hermes persists one row per session in `sessions` with session-cumulative
//! token/cost counters, and (schema ≥ 20) per-route attribution rows in
//! `session_model_usage` keyed by `(session, model, provider, base_url,
//! mode, task)`. Filtering route rows on the NodeClub host counts exactly
//! the tokens that went to `api.nodeclub.ai` — even for sessions that
//! switched providers mid-run. Sessions whose usage never touched NodeClub
//! are excluded entirely.
//!
//! Day attribution: session totals are bucketed by `started_at` — the same
//! convention Hermes' own insights engine uses. A session that starts
//! yesterday and runs past midnight is lumped on its start day.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, FixedOffset, Utc};

use crate::endpoint::is_node_club;
use crate::history::{day_key, hour_key, start_of_local_day};
use crate::pi_watcher::Status;
use crate::sqlite_util;
use crate::usage::{PiProjectUsage, PiUsage, UsageSnapshot, sort_projects};

/// Hermes home: `HERMES_HOME` if set and non-empty, else `~/.hermes` (D4).
pub fn default_home(home: &Path, env_get: &dyn Fn(&str) -> Option<OsString>) -> PathBuf {
    match env_get("HERMES_HOME") {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => home.join(".hermes"),
    }
}

/// `state.db` in the home dir plus one per named profile, in the most stable
/// order: profile entries sorted by name, **hidden entries included**. Each
/// path is symlink-resolved so `/var` vs `/private/var` compare equal; the
/// un-resolved path is kept if canonicalization fails (e.g. dangling
/// symlink — the file-exists check already passed, so this is rare).
pub fn database_urls(home: &Path) -> Vec<PathBuf> {
    let mut urls = Vec::new();
    let main = home.join("state.db");
    if main.exists() {
        urls.push(fs_canonicalize_or_self(&main));
    }
    let profiles = home.join("profiles");
    if let Ok(entries) = std::fs::read_dir(&profiles) {
        let mut names: Vec<(String, PathBuf)> = entries
            .flatten()
            .map(|entry| {
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    entry.path(),
                )
            })
            .collect();
        names.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, entry) in names {
            let db = entry.join("state.db");
            if db.exists() {
                urls.push(fs_canonicalize_or_self(&db));
            }
        }
    }
    urls
}

fn fs_canonicalize_or_self(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

// MARK: - Snapshot

/// Roll up NodeClub usage across the given databases (default: all
/// discovered Hermes databases via [`database_urls`]) into a
/// `UsageSnapshot`.
pub fn snapshot(
    db_paths: &[PathBuf],
    now: DateTime<Utc>,
    day_offset: FixedOffset,
) -> UsageSnapshot {
    let snapshots: Vec<UsageSnapshot> = db_paths
        .iter()
        .map(|path| snapshot_database(path, now, day_offset))
        .collect();
    UsageSnapshot::merged(&snapshots)
}

fn snapshot_database(db_path: &Path, now: DateTime<Utc>, day_offset: FixedOffset) -> UsageSnapshot {
    let Ok(conn) = sqlite_util::open_read_only(db_path) else {
        return UsageSnapshot::empty();
    };

    // Preferred: per-route rows (exact split for provider-switching
    // sessions). Fallback: session rows for pre-v20 databases without the
    // route table — then a session counts all-or-nothing by its stamped
    // billing route.
    let sql = if table_exists(&conn, "session_model_usage") {
        ROUTE_QUERY
    } else {
        SESSION_QUERY
    };
    let rows = match collect_route_rows(&conn, sql) {
        Some(rows) => rows,
        None => return UsageSnapshot::empty(),
    };
    rollup(&rows, now, day_offset)
}

fn table_exists(conn: &rusqlite::Connection, name: &str) -> bool {
    conn.prepare_cached("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1")
        .and_then(|mut stmt| stmt.exists(rusqlite::params![name]))
        .unwrap_or(false)
}

fn collect_route_rows(conn: &rusqlite::Connection, sql: &str) -> Option<Vec<RouteRow>> {
    let mut stmt = conn.prepare(sql).ok()?;
    let mut rows = stmt.query([]).ok()?;
    let mut result = Vec::new();
    while let Ok(Some(row)) = rows.next() {
        let (Some(session_id), Some(started_at)) = (
            sqlite_util::col_text(row, 9),
            sqlite_util::col_f64_opt(row, 11),
        ) else {
            continue;
        };
        let Some(started_at) = epoch_secs_to_datetime(started_at) else {
            continue;
        };
        let last_active = sqlite_util::col_f64_opt(row, 12).and_then(epoch_secs_to_datetime);
        result.push(RouteRow {
            model: sqlite_util::col_text(row, 0),
            base_url: sqlite_util::col_text(row, 1),
            input: sqlite_util::col_i64(row, 2),
            output: sqlite_util::col_i64(row, 3),
            cache_read: sqlite_util::col_i64(row, 4),
            cache_write: sqlite_util::col_i64(row, 5),
            reasoning: sqlite_util::col_i64(row, 6),
            cost: sqlite_util::col_f64(row, 7),
            api_calls: sqlite_util::col_i64(row, 8),
            session_id,
            cwd: sqlite_util::col_text(row, 10),
            started_at,
            last_active: last_active.unwrap_or(started_at),
        });
    }
    Some(result)
}

/// Per-route attribution (schema ≥ 20). One row per (session, model, route,
/// task); a session's NodeClub share is exactly its NodeClub rows. SQL
/// copied verbatim from HermesSessionReader.swift.
const ROUTE_QUERY: &str = "SELECT u.model,
           u.billing_base_url,
           u.input_tokens,
           u.output_tokens,
           u.cache_read_tokens,
           u.cache_write_tokens,
           u.reasoning_tokens,
           u.estimated_cost_usd,
           u.api_call_count,
           s.id,
           s.cwd,
           s.started_at,
           COALESCE((SELECT MAX(_freshest.v) FROM (
               SELECT s.last_activity_at AS v
               UNION ALL
               SELECT MAX(m.timestamp) AS v FROM messages m WHERE m.session_id = s.id
           ) _freshest), s.started_at)
    FROM session_model_usage AS u
    JOIN sessions AS s ON s.id = u.session_id";

/// Session-level fallback for databases without `session_model_usage`.
/// `last_activity_at` is a rate-limited heartbeat, so freshness is
/// freshest-of(activity, latest message, start) — Hermes' own pattern. SQL
/// copied verbatim from HermesSessionReader.swift.
const SESSION_QUERY: &str = "SELECT model,
           billing_base_url,
           input_tokens,
           output_tokens,
           cache_read_tokens,
           cache_write_tokens,
           reasoning_tokens,
           estimated_cost_usd,
           api_call_count,
           id,
           cwd,
           started_at,
           COALESCE((SELECT MAX(_freshest.v) FROM (
               SELECT sessions.last_activity_at AS v
               UNION ALL
               SELECT MAX(m.timestamp) AS v FROM messages m WHERE m.session_id = sessions.id
           ) _freshest), started_at)
    FROM sessions";

/// Aggregate NodeClub-routed rows into a snapshot. Sessions are bucketed on
/// `started_at`; project = `cwd` (gateway sessions have none → "Hermes").
fn rollup(rows: &[RouteRow], now: DateTime<Utc>, day_offset: FixedOffset) -> UsageSnapshot {
    let day_start = start_of_local_day(now, day_offset);
    let mut all_time = PiUsage::ZERO;
    let mut today = PiUsage::ZERO;
    let mut by_model: HashMap<String, PiUsage> = HashMap::new();
    let mut today_by_model: HashMap<String, PiUsage> = HashMap::new();
    let mut by_model_by_day: HashMap<String, HashMap<String, PiUsage>> = HashMap::new();
    let mut by_day: HashMap<String, PiUsage> = HashMap::new();
    let mut by_hour: HashMap<String, PiUsage> = HashMap::new();
    let mut by_project_by_day: HashMap<String, HashMap<String, PiUsage>> = HashMap::new();
    let mut projects: HashMap<String, PiProjectUsage> = HashMap::new();
    let mut project_sessions: HashMap<String, HashSet<String>> = HashMap::new();
    let mut session_ids: HashSet<String> = HashSet::new();

    for row in rows
        .iter()
        .filter(|row| is_node_club(row.base_url.as_deref()))
    {
        let usage = PiUsage {
            input: row.input,
            output: row.output,
            cache_read: row.cache_read,
            cache_write: row.cache_write,
            reasoning: row.reasoning,
            // Cache/reasoning tokens are *not* in the total (H1).
            total_tokens: row.input + row.output,
            cost: row.cost,
            turn_count: row.api_calls,
        };

        all_time += usage;
        let day = day_key(row.started_at, day_offset);
        *by_day.entry(day.clone()).or_default() += usage;
        *by_hour
            .entry(hour_key(row.started_at, day_offset))
            .or_default() += usage;
        let path = row
            .cwd
            .as_deref()
            .filter(|cwd| !cwd.is_empty())
            .unwrap_or("");
        *by_project_by_day
            .entry(path.to_string())
            .or_default()
            .entry(day.clone())
            .or_default() += usage;
        if row.started_at >= day_start && row.started_at <= now {
            today += usage;
        }
        if let Some(model) = row.model.as_deref().filter(|model| !model.is_empty()) {
            *by_model.entry(model.to_string()).or_default() += usage;
            *by_model_by_day
                .entry(model.to_string())
                .or_default()
                .entry(day.clone())
                .or_default() += usage;
            if row.started_at >= day_start && row.started_at <= now {
                *today_by_model.entry(model.to_string()).or_default() += usage;
            }
        }
        session_ids.insert(row.session_id.clone());

        let path = row
            .cwd
            .as_deref()
            .filter(|cwd| !cwd.is_empty())
            .unwrap_or("");
        let name = if path.is_empty() {
            "Hermes".to_string()
        } else {
            crate::util::last_path_component(path)
        };
        let project = projects
            .entry(path.to_string())
            .or_insert_with(|| PiProjectUsage {
                name,
                path: path.to_string(),
                usage: PiUsage::ZERO,
                session_count: 0,
                last_activity: None,
            });
        project.usage += usage;
        project.last_activity = Some(
            project
                .last_activity
                .map_or(row.last_active, |max| max.max(row.last_active)),
        );
        project_sessions
            .entry(path.to_string())
            .or_default()
            .insert(row.session_id.clone());
    }

    for (path, sessions) in &project_sessions {
        if let Some(project) = projects.get_mut(path) {
            project.session_count = sessions.len() as i64;
        }
    }

    let by_project = sort_projects(projects.into_values().collect());

    UsageSnapshot {
        all_time,
        today,
        by_model,
        today_by_model,
        by_model_by_day,
        by_day,
        by_hour,
        by_project_by_day,
        by_project,
        session_count: session_ids.len() as i64,
        collected_at: now,
    }
}

// MARK: - Watcher

/// Freshest activity within this window → working.
pub const DEFAULT_WORKING_WINDOW: Duration = Duration::from_secs(120);
/// Freshest activity within this window → idle; older sessions are not
/// listed.
pub const DEFAULT_RECENT_WINDOW: Duration = Duration::from_secs(30 * 60);

/// A live Hermes agent, identified by its session id and liveness.
///
/// Deliberate deviation from the pi watcher: Hermes agents have a real
/// session id (no file-name collision quirk), and `last_activity` is chrono
/// (new modules use chrono; `pi_watcher` keeps `SystemTime` until the
/// post-parity cleanup patch).
#[derive(Debug, Clone, PartialEq)]
pub struct HermesAgent {
    pub id: String,
    pub project: String,
    pub status: Status,
    pub last_activity: DateTime<Utc>,
}

/// Detect live Hermes agents across the given databases — NodeClub-routed
/// sessions only (strict: a live Hermes on any other endpoint is not
/// NodeClub activity). Most recent first; ties broken by session id
/// (deterministic-output convention).
///
/// Live = `ended_at IS NULL`, fresh by freshest-of(`last_activity_at`,
/// latest message timestamp, `started_at`) — the heartbeat alone is ~60s
/// rate-limited and must never be used by itself.
pub fn find_agents(
    db_paths: &[PathBuf],
    now: DateTime<Utc>,
    working_window: Duration,
    recent_window: Duration,
) -> Vec<HermesAgent> {
    let mut agents = Vec::new();
    for db_path in db_paths {
        agents.extend(find_agents_database(
            db_path,
            now,
            working_window,
            recent_window,
        ));
    }
    agents.sort_by(|a, b| {
        b.last_activity
            .cmp(&a.last_activity)
            .then_with(|| a.id.cmp(&b.id))
    });
    agents
}

/// Convenience wrapper with the default windows.
pub fn find_agents_default_windows(db_paths: &[PathBuf], now: DateTime<Utc>) -> Vec<HermesAgent> {
    find_agents(db_paths, now, DEFAULT_WORKING_WINDOW, DEFAULT_RECENT_WINDOW)
}

fn find_agents_database(
    db_path: &Path,
    now: DateTime<Utc>,
    working_window: Duration,
    recent_window: Duration,
) -> Vec<HermesAgent> {
    let Ok(conn) = sqlite_util::open_read_only(db_path) else {
        return Vec::new();
    };
    // SQL copied verbatim from HermesSessionWatcher.swift.
    let sql = "SELECT s.id,
               s.cwd,
               s.billing_base_url,
               COALESCE((SELECT MAX(_freshest.v) FROM (
                   SELECT s.last_activity_at AS v
                   UNION ALL
                   SELECT MAX(m.timestamp) AS v FROM messages m WHERE m.session_id = s.id
               ) _freshest), s.started_at)
        FROM sessions AS s
        WHERE s.ended_at IS NULL";
    let Ok(mut stmt) = conn.prepare(sql) else {
        return Vec::new();
    };
    let Ok(mut rows) = stmt.query([]) else {
        return Vec::new();
    };

    let mut agents = Vec::new();
    while let Ok(Some(row)) = rows.next() {
        let Some(session_id) = sqlite_util::col_text(row, 0) else {
            continue;
        };
        let last_activity = epoch_secs_to_datetime(sqlite_util::col_f64(row, 3))
            .unwrap_or(DateTime::<Utc>::MIN_UTC);
        let age = now
            .signed_duration_since(last_activity)
            .to_std()
            .unwrap_or(Duration::ZERO);
        if age > recent_window {
            continue;
        }
        // Strict NodeClub-only: the session's current billing route must be
        // the NodeClub endpoint (refreshed on every model switch).
        if !is_node_club(sqlite_util::col_text(row, 2).as_deref()) {
            continue;
        }
        let status = if age <= working_window {
            Status::Working
        } else {
            Status::Idle
        };
        let project = sqlite_util::col_text(row, 1)
            .filter(|cwd| !cwd.is_empty())
            .map(|cwd| crate::util::last_path_component(&cwd))
            .unwrap_or_else(|| "Hermes".to_string());
        agents.push(HermesAgent {
            id: session_id,
            project,
            status,
            last_activity,
        });
    }
    agents
}

// MARK: - Wire rows

struct RouteRow {
    model: Option<String>,
    base_url: Option<String>,
    input: i64,
    output: i64,
    cache_read: i64,
    cache_write: i64,
    reasoning: i64,
    cost: f64,
    api_calls: i64,
    session_id: String,
    cwd: Option<String>,
    started_at: DateTime<Utc>,
    last_active: DateTime<Utc>,
}

/// Epoch seconds (REAL column) → UTC datetime; out-of-range (unreachable
/// with real data) → `None`.
fn epoch_secs_to_datetime(secs: f64) -> Option<DateTime<Utc>> {
    if !secs.is_finite() {
        return None;
    }
    // Split so nanos stays in [0, 1e9) for both signs; clamp covers float
    // rounding at the boundary.
    let whole = secs.floor();
    let nanos = ((secs - whole) * 1e9).round().min(999_999_999.0) as u32;
    DateTime::from_timestamp(whole as i64, nanos)
}
