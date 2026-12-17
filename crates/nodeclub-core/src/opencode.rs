//! Port of `OpencodeSessionReader.swift` (behaviors O1–O5, D3).
//!
//! Read-only access to OpenCode's SQLite store (`~/.local/share/opencode/
//! opencode.db`). OpenCode persists every message as a row in `message`
//! whose `data` column is JSON carrying `role`, `providerID`, `modelID`,
//! `tokens`, and `cost`; `session` carries the working directory. We roll
//! up assistant turns with the same provider-filter discipline as
//! `PiSessionReader`: only turns whose `providerID` is in the configured
//! set count, so OpenCode sessions on other backends never pollute
//! NodeClub numbers.
//!
//! SQLite is opened read-only (WAL-safe while OpenCode writes), and a
//! missing file, corrupt file, or schema drift degrades to an empty
//! snapshot instead of failing. Column reads go through `sqlite_util`'s
//! lenient getters (O4: `time_created` is epoch **ms**; REAL/TEXT token
//! values coerce like `sqlite3_column_int64`).

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset, Utc};

use crate::history::{day_key, hour_key, start_of_local_day};
use crate::pi_reader::default_providers;
use crate::sqlite_util;
use crate::usage::{PiProjectUsage, PiUsage, UsageSnapshot, sort_projects};

/// OpenCode data root: `OPENCODE_DATA_DIR` (comma-separated; first non-empty
/// trimmed entry) or `${XDG_DATA_HOME:-~/.local/share}/opencode` (D3).
pub fn default_data_dir(home: &Path, env_get: &dyn Fn(&str) -> Option<OsString>) -> PathBuf {
    if let Some(override_value) = env_get("OPENCODE_DATA_DIR") {
        // Swift's `split(separator: ",")` drops *empty* segments (not
        // whitespace-only ones): the first non-empty segment is taken, then
        // trimmed; if the result is blank we fall through to XDG.
        let first = override_value
            .to_string_lossy()
            .split(',')
            .find(|segment| !segment.is_empty())
            .unwrap_or_default()
            .trim()
            .to_string();
        if !first.is_empty() {
            return PathBuf::from(first);
        }
    }
    let base = match env_get("XDG_DATA_HOME") {
        Some(value) => PathBuf::from(value),
        None => home.join(".local/share"),
    };
    base.join("opencode")
}

/// The OpenCode database inside a data dir.
pub fn default_database_path(data_dir: &Path) -> PathBuf {
    data_dir.join("opencode.db")
}

/// Roll up OpenCode assistant turns into a `UsageSnapshot`. Only turns whose
/// `providerID` is in `providers` count; rows without a usable directory are
/// skipped. `providers` defaults to [`default_providers`].
pub fn snapshot(
    db_path: &Path,
    providers: &HashSet<String>,
    now: DateTime<Utc>,
    day_offset: FixedOffset,
) -> UsageSnapshot {
    let providers = if providers.is_empty() {
        &default_providers()
    } else {
        providers
    };
    let Ok(conn) = sqlite_util::open_read_only(db_path) else {
        return UsageSnapshot::empty();
    };

    let mut all_time = PiUsage::ZERO;
    let mut today = PiUsage::ZERO;
    let mut by_model: HashMap<String, PiUsage> = HashMap::new();
    let mut today_by_model: HashMap<String, PiUsage> = HashMap::new();
    let mut by_model_by_day: HashMap<String, HashMap<String, PiUsage>> = HashMap::new();
    let mut by_day: HashMap<String, PiUsage> = HashMap::new();
    let mut by_hour: HashMap<String, PiUsage> = HashMap::new();
    let mut by_project_by_day: HashMap<String, HashMap<String, PiUsage>> = HashMap::new();
    let mut projects: HashMap<String, PiProjectUsage> = HashMap::new();
    let mut sessions_by_project: HashMap<String, HashSet<String>> = HashMap::new();
    let mut session_ids: HashSet<String> = HashSet::new();
    let day_start = start_of_local_day(now, day_offset);

    // SQL copied verbatim from OpencodeSessionReader.swift.
    let sql = "SELECT m.time_created,
               m.session_id,
               s.directory,
               json_extract(m.data, '$.providerID'),
               json_extract(m.data, '$.modelID'),
               COALESCE(json_extract(m.data, '$.tokens.total'),
                        COALESCE(json_extract(m.data, '$.tokens.input'), 0)
                        + COALESCE(json_extract(m.data, '$.tokens.output'), 0)),
               COALESCE(json_extract(m.data, '$.tokens.input'), 0),
               COALESCE(json_extract(m.data, '$.tokens.output'), 0),
               COALESCE(json_extract(m.data, '$.tokens.reasoning'), 0),
               COALESCE(json_extract(m.data, '$.tokens.cache.read'), 0),
               COALESCE(json_extract(m.data, '$.tokens.cache.write'), 0),
               COALESCE(json_extract(m.data, '$.cost'), 0)
        FROM message AS m
        JOIN session AS s ON s.id = m.session_id
        WHERE json_extract(m.data, '$.role') = 'assistant'";
    let Ok(mut stmt) = conn.prepare(sql) else {
        return UsageSnapshot::empty();
    };
    let Ok(mut rows) = stmt.query([]) else {
        return UsageSnapshot::empty();
    };

    while let Ok(Some(row)) = rows.next() {
        // time_created is epoch milliseconds (O4).
        let Some(timestamp) = epoch_ms_to_datetime(sqlite_util::col_i64(row, 0)) else {
            continue;
        };
        let (Some(session_id), Some(directory)) =
            (sqlite_util::col_text(row, 1), sqlite_util::col_text(row, 2))
        else {
            continue;
        };
        if directory.is_empty() {
            continue;
        }
        let Some(provider) = sqlite_util::col_text(row, 3) else {
            continue;
        };
        if !providers.contains(&provider) {
            continue;
        }

        let usage = PiUsage {
            input: sqlite_util::col_i64(row, 6),
            output: sqlite_util::col_i64(row, 7),
            cache_read: sqlite_util::col_i64(row, 9),
            cache_write: sqlite_util::col_i64(row, 10),
            reasoning: sqlite_util::col_i64(row, 8),
            total_tokens: sqlite_util::col_i64(row, 5),
            cost: sqlite_util::col_f64(row, 11),
            turn_count: 1,
        };

        all_time += usage;
        let day = day_key(timestamp, day_offset);
        *by_day.entry(day.clone()).or_default() += usage;
        *by_hour.entry(hour_key(timestamp, day_offset)).or_default() += usage;
        *by_project_by_day
            .entry(directory.clone())
            .or_default()
            .entry(day.clone())
            .or_default() += usage;
        if timestamp >= day_start && timestamp <= now {
            today += usage;
        }
        if let Some(model) = sqlite_util::col_text(row, 4) {
            *by_model.entry(model.clone()).or_default() += usage;
            *by_model_by_day
                .entry(model.clone())
                .or_default()
                .entry(day.clone())
                .or_default() += usage;
            if timestamp >= day_start && timestamp <= now {
                *today_by_model.entry(model).or_default() += usage;
            }
        }
        session_ids.insert(session_id.clone());
        sessions_by_project
            .entry(directory.clone())
            .or_default()
            .insert(session_id);

        let project = projects
            .entry(directory.clone())
            .or_insert_with(|| PiProjectUsage {
                name: crate::util::last_path_component(&directory),
                path: directory.clone(),
                usage: PiUsage::ZERO,
                session_count: 0,
                last_activity: None,
            });
        project.usage += usage;
        project.last_activity = Some(
            project
                .last_activity
                .map_or(timestamp, |max| max.max(timestamp)),
        );
    }

    let by_project = projects
        .into_values()
        .map(|mut project| {
            project.session_count = sessions_by_project
                .get(&project.path)
                .map(|sessions| sessions.len() as i64)
                .unwrap_or(1);
            project
        })
        .collect::<Vec<PiProjectUsage>>();

    UsageSnapshot {
        all_time,
        today,
        by_model,
        today_by_model,
        by_model_by_day,
        by_day,
        by_hour,
        by_project_by_day,
        by_project: sort_projects(by_project),
        session_count: session_ids.len() as i64,
        collected_at: now,
    }
}

/// Epoch-milliseconds → UTC datetime. Out-of-range values (unreachable with
/// real data) skip the row rather than fabricating a date.
fn epoch_ms_to_datetime(millis: i64) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_millis(millis)
}
