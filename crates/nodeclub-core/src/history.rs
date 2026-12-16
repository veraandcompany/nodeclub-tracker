//! Port of `PiHistory.swift` (behaviors A3–A8, D5).
//!
//! Daily usage rollup ("yyyy-MM-dd" -> usage), persisted across launches.
//! The live session scan is the source of truth for days that still have
//! session files; this file is a backfill so charts survive deleted
//! sessions.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, Timelike, TimeZone, Utc};
use serde::{Deserialize, Serialize};

use crate::usage::PiUsage;

// MARK: - Day keys (moved from `pi_reader`, matching Swift where
// `PiDayKey` lives in `PiHistory.swift` and the reader consumes it)

/// Local calendar date key `%04d-%02d-%02d` (A3), at the injected offset.
pub fn day_key(timestamp: DateTime<Utc>, offset: FixedOffset) -> String {
    let local = timestamp.with_timezone(&offset);
    format!(
        "{:04}-{:02}-{:02}",
        local.year(),
        local.month(),
        local.day()
    )
}

/// Local hour key `%04d-%02d-%02d %H` (0.6.0: hourly chart granularity for
/// the Today view), at the injected offset.
pub fn hour_key(timestamp: DateTime<Utc>, offset: FixedOffset) -> String {
    let local = timestamp.with_timezone(&offset);
    format!(
        "{:04}-{:02}-{:02} {:02}",
        local.year(),
        local.month(),
        local.day(),
        local.hour()
    )
}

/// Start of the local calendar day containing `now`, at `offset` (DST-safe
/// via chrono's timezone conversion; a nonexistent local midnight — a DST
/// spring-forward at midnight — falls back to the earliest interpretation).
pub fn start_of_local_day(now: DateTime<Utc>, offset: FixedOffset) -> DateTime<Utc> {
    let local = now.with_timezone(&offset);
    NaiveDate::from_ymd_opt(local.year(), local.month(), local.day())
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .and_then(|midnight| offset.from_local_datetime(&midnight).earliest())
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or(now)
}

// MARK: - Types

/// Daily usage rollup ("yyyy-MM-dd" -> usage), persisted across launches.
///
/// Serde is strict: any missing key or type mismatch in the file makes the
/// whole file corrupt (loads empty), matching Swift's `JSONDecoder`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PiUsageHistory {
    pub days: BTreeMap<String, PiUsage>,
}

impl PiUsageHistory {
    pub fn new(days: BTreeMap<String, PiUsage>) -> Self {
        Self { days }
    }
}

/// One bar of the history chart.
#[derive(Debug, Clone, PartialEq)]
pub struct PiDayPoint {
    pub key: String,
    pub label: String,
    pub usage: PiUsage,
}

/// Usage window selectable in the popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PiUsagePeriod {
    #[default]
    Day,
    Month,
    Year,
}

// MARK: - Pure history math

/// Last `length` days old-to-new, zero-filled for days without data.
pub fn series(
    days: &BTreeMap<String, PiUsage>,
    length: usize,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> Vec<PiDayPoint> {
    let start_date = start_of_local_day(now, offset)
        .with_timezone(&offset)
        .date_naive();
    let mut points = Vec::with_capacity(length);
    for back in (0..length).rev() {
        let Some(date) = start_date.checked_sub_days(chrono::naive::Days::new(back as u64))
        else {
            continue;
        };
        let key = format!(
            "{:04}-{:02}-{:02}",
            date.year(),
            date.month(),
            date.day()
        );
        points.push(PiDayPoint {
            label: format!("{}/{}", date.month(), date.day()),
            usage: days.get(&key).copied().unwrap_or(PiUsage::ZERO),
            key,
        });
    }
    points
}

/// Summed usage over the last `length` days (including today).
pub fn window(
    days: &BTreeMap<String, PiUsage>,
    length: usize,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> PiUsage {
    series(days, length, now, offset)
        .iter()
        .fold(PiUsage::ZERO, |acc, point| acc + point.usage)
}

/// Summed usage for the current day/month/year. Day keys are "yyyy-MM-dd",
/// so month/year scopes are simple prefix filters.
pub fn period(
    period: PiUsagePeriod,
    days: &BTreeMap<String, PiUsage>,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> PiUsage {
    match period {
        PiUsagePeriod::Day => days
            .get(&day_key(now, offset))
            .copied()
            .unwrap_or(PiUsage::ZERO),
        PiUsagePeriod::Month => {
            let local = now.with_timezone(&offset);
            let prefix = format!("{:04}-{:02}", local.year(), local.month());
            days.iter()
                .filter(|(key, _)| key.starts_with(&prefix))
                .fold(PiUsage::ZERO, |acc, (_, usage)| acc + *usage)
        }
        PiUsagePeriod::Year => {
            let local = now.with_timezone(&offset);
            let prefix = format!("{:04}", local.year());
            days.iter()
                .filter(|(key, _)| key.starts_with(&prefix))
                .fold(PiUsage::ZERO, |acc, (_, usage)| acc + *usage)
        }
    }
}

/// Merge the live per-day rollup over persisted history, pruned to the
/// last `retained_days` days. Live non-zero values win for days present in
/// both; zero-usage days are dropped (A8).
pub fn merged(
    live: &BTreeMap<String, PiUsage>,
    persisted: &PiUsageHistory,
    retained_days: usize,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> PiUsageHistory {
    let mut days = persisted.days.clone();
    for (key, usage) in live {
        if *usage != PiUsage::ZERO {
            days.insert(key.clone(), *usage);
        }
    }
    let pruned = series(&days, retained_days, now, offset)
        .into_iter()
        .filter(|point| point.usage != PiUsage::ZERO)
        .map(|point| (point.key, point.usage))
        .collect();
    PiUsageHistory { days: pruned }
}

// MARK: - Store

/// `~/.nodeclub-tracker/history.json`, overridable via `PI_HISTORY_FILE`
/// (D5). `env_get` is injected so tests never touch process environment.
pub fn default_history_file(
    home: &Path,
    env_get: &dyn Fn(&str) -> Option<OsString>,
) -> PathBuf {
    match env_get("PI_HISTORY_FILE") {
        Some(value) => PathBuf::from(value),
        None => home
            .join(".nodeclub-tracker")
            .join("history.json"),
    }
}

/// Load the history file. Missing or corrupt files yield empty history
/// (degrade, don't fail).
pub fn load(path: &Path) -> PiUsageHistory {
    fs::read(path)
        .ok()
        .and_then(|data| serde_json::from_slice::<PiUsageHistory>(&data).ok())
        .unwrap_or_default()
}

/// Save the history file: create parent dirs, write a temp sibling, then
/// atomic rename (Swift's `Data.write(options: .atomic)`). Any failure is
/// silently ignored, matching Swift's `try?`.
pub fn save(history: &PiUsageHistory, path: &Path) {
    let Ok(data) = serde_json::to_vec(history) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "history.json".to_string());
    let tmp = path.with_file_name(format!("{file_name}.tmp"));
    if fs::write(&tmp, data).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
}