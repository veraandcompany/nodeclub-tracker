//! 1:1 port of `PiHistoryTests.swift` (behaviors A3–A8, D5), with the
//! environment-injected equivalent of the Swift store tests.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;

use chrono::{DateTime, FixedOffset, TimeZone, Utc};
use nodeclub_core::history::{
    PiUsageHistory, PiUsagePeriod, day_key, default_history_file, load, merged, period, save,
    series, window,
};
use nodeclub_core::usage::PiUsage;

/// 2026-09-16T12:00:00Z — same pinned `now` as the Swift tests.
const NOW_SECS: i64 = 1_789_560_000;

fn now() -> DateTime<Utc> {
    Utc.timestamp_opt(NOW_SECS, 0).single().unwrap()
}

/// UTC day offset, mirroring the Swift tests' UTC calendar.
fn utc_offset() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap()
}

fn tokens(count: i64) -> PiUsage {
    PiUsage {
        total_tokens: count,
        turn_count: 1,
        ..PiUsage::ZERO
    }
}

fn days(pairs: &[(&str, i64)]) -> BTreeMap<String, PiUsage> {
    pairs
        .iter()
        .map(|(key, count)| (key.to_string(), tokens(*count)))
        .collect()
}

// MARK: - Day keys

#[test]
fn day_key_format() {
    // 2026-09-06T00:00:00Z
    let date = Utc.timestamp_opt(1_788_652_800, 0).single().unwrap();
    assert_eq!(day_key(date, utc_offset()), "2026-09-06");
}

// MARK: - Series / window

#[test]
fn series_is_old_to_new_and_zero_filled() {
    let days = days(&[("2026-09-16", 100)]);
    let points = series(&days, 3, now(), utc_offset());
    let keys: Vec<&str> = points.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(keys, ["2026-09-14", "2026-09-15", "2026-09-16"]);
    let labels: Vec<&str> = points.iter().map(|p| p.label.as_str()).collect();
    assert_eq!(labels, ["9/14", "9/15", "9/16"]);
    assert_eq!(points[0].usage.total_tokens, 0);
    assert_eq!(points[2].usage.total_tokens, 100);
}

#[test]
fn window_sums_only_recent_days() {
    let days = days(&[
        ("2026-09-16", 10),
        ("2026-09-10", 20), // exactly 7 days back: inside 7d window
        ("2026-09-09", 40), // 8 days back: outside 7d, inside 30d
    ]);
    let week = window(&days, 7, now(), utc_offset());
    let month = window(&days, 30, now(), utc_offset());
    assert_eq!(week.total_tokens, 30);
    assert_eq!(month.total_tokens, 70);
}

// MARK: - Period (day / month / year)

#[test]
fn period_day_returns_current_day_only() {
    let days = days(&[("2026-09-16", 100), ("2026-09-15", 50)]);
    let day = period(PiUsagePeriod::Day, &days, now(), utc_offset());
    assert_eq!(day.total_tokens, 100);
}

#[test]
fn period_month_sums_current_month_only() {
    let days = days(&[
        ("2026-09-16", 10),
        ("2026-09-06", 20),  // same month
        ("2026-08-30", 100), // previous month: excluded
    ]);
    let month = period(PiUsagePeriod::Month, &days, now(), utc_offset());
    assert_eq!(month.total_tokens, 30);
}

#[test]
fn period_year_sums_current_year_only() {
    let days = days(&[
        ("2026-09-16", 10),
        ("2026-08-30", 20),
        ("2025-12-31", 500), // previous year: excluded
    ]);
    let year = period(PiUsagePeriod::Year, &days, now(), utc_offset());
    assert_eq!(year.total_tokens, 30);
}

#[test]
fn period_empty_history_is_zero() {
    let days: BTreeMap<String, PiUsage> = BTreeMap::new();
    assert_eq!(
        period(PiUsagePeriod::Day, &days, now(), utc_offset()),
        PiUsage::ZERO
    );
    assert_eq!(
        period(PiUsagePeriod::Month, &days, now(), utc_offset()),
        PiUsage::ZERO
    );
    assert_eq!(
        period(PiUsagePeriod::Year, &days, now(), utc_offset()),
        PiUsage::ZERO
    );
}

// MARK: - Merge

#[test]
fn merged_live_wins_and_prunes_old() {
    let persisted = PiUsageHistory::new(days(&[
        ("2026-09-16", 10), // stale live day
        ("2026-09-15", 50),
        ("2026-07-01", 999), // outside 30d retention
    ]));
    let live = days(&[("2026-09-16", 100)]);
    let merged = merged(&live, &persisted, 30, now(), utc_offset());
    assert_eq!(merged.days["2026-09-16"].total_tokens, 100);
    assert_eq!(merged.days["2026-09-15"].total_tokens, 50);
    assert!(!merged.days.contains_key("2026-07-01"));
}

#[test]
fn merged_drops_zero_days() {
    // Swift uses `.zero` here — tokens(0) would differ (turnCount 1).
    let live: BTreeMap<String, PiUsage> = [("2026-09-16".to_string(), PiUsage::ZERO)]
        .into_iter()
        .collect();
    let merged = merged(&live, &PiUsageHistory::default(), 30, now(), utc_offset());
    assert!(merged.days.is_empty());
}

// MARK: - Store round trip

#[test]
fn store_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("history.json");
    let history = PiUsageHistory::new(days(&[("2026-09-16", 42)]));
    save(&history, &file);
    let loaded = load(&file);
    assert_eq!(loaded, history);
    // Atomic write: the temp sibling must not linger.
    assert!(!dir.path().join("history.json.tmp").exists());
}

#[test]
fn store_missing_file_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let loaded = load(&dir.path().join("missing.json"));
    assert!(loaded.days.is_empty());
}

#[test]
fn store_corrupt_file_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("history.json");
    fs::write(&file, "not json").unwrap();
    let loaded = load(&file);
    assert!(loaded.days.is_empty());
}

/// A history file as 0.5.0 wrote it (Swift `JSONEncoder`, camelCase keys,
/// all 8 usage fields): loads with unchanged values (A7).
#[test]
fn store_loads_real_0_5_0_history_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("history.json");
    fs::write(
        &file,
        r#"{"days":{"2026-09-16":{"input":60,"output":40,"cacheRead":10,"cacheWrite":2,"reasoning":3,"totalTokens":103,"cost":0.5,"turnCount":3},"2026-09-15":{"input":5,"output":5,"cacheRead":0,"cacheWrite":0,"reasoning":0,"totalTokens":10,"cost":0,"turnCount":1}}}"#,
    )
    .unwrap();
    let loaded = load(&file);
    assert_eq!(loaded.days.len(), 2);
    assert_eq!(
        loaded.days["2026-09-16"],
        PiUsage {
            input: 60,
            output: 40,
            cache_read: 10,
            cache_write: 2,
            reasoning: 3,
            total_tokens: 103,
            cost: 0.5,
            turn_count: 3,
        }
    );
    assert_eq!(
        loaded.days["2026-09-15"],
        PiUsage {
            input: 5,
            output: 5,
            total_tokens: 10,
            turn_count: 1,
            ..PiUsage::ZERO
        }
    );
}

#[test]
fn store_save_creates_parent_directories() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("nested").join("deep").join("history.json");
    save(&PiUsageHistory::new(days(&[("2026-09-16", 7)])), &file);
    assert_eq!(load(&file).days["2026-09-16"].total_tokens, 7);
}

// MARK: - Default file (D5, env injected)

#[test]
fn default_history_file_env_override() {
    let home = tempfile::tempdir().unwrap();
    let env: BTreeMap<String, OsString> = [(
        "PI_HISTORY_FILE".to_string(),
        OsString::from("/tmp/override.json"),
    )]
    .into_iter()
    .collect();
    assert_eq!(
        default_history_file(home.path(), &|key| env.get(key).cloned()),
        std::path::Path::new("/tmp/override.json")
    );
    assert_eq!(
        default_history_file(home.path(), &|_: &str| None),
        home.path().join(".nodeclub-tracker").join("history.json")
    );
}
