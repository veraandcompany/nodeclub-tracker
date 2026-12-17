//! 1:1 port of `PiUsageTests.swift` (behaviors A1, A2, A9–A11), plus the
//! rounding-tie cases the plan asked to pin (1,250 / 2,250 / 999,950 /
//! 0.125) with values verified against Swift's `String(format:)` output.

use std::collections::HashMap;

use chrono::{DateTime, TimeZone, Utc};
use nodeclub_core::format::{cost, relative_time, tokens};
use nodeclub_core::usage::{PiProjectUsage, PiUsage, UsageSnapshot};

fn utc(secs: i64) -> DateTime<Utc> {
    Utc.timestamp_opt(secs, 0).single().unwrap()
}

fn usage_map(entries: &[(&str, PiUsage)]) -> HashMap<String, PiUsage> {
    entries.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

#[test]
fn addition_sums_all_fields() {
    let a = PiUsage {
        input: 10,
        output: 5,
        cache_read: 1,
        cache_write: 2,
        reasoning: 3,
        total_tokens: 15,
        cost: 0.5,
        turn_count: 1,
    };
    let b = PiUsage {
        input: 1,
        output: 1,
        total_tokens: 2,
        cost: 0.25,
        turn_count: 2,
        ..PiUsage::ZERO
    };
    let sum = a + b;
    assert_eq!(sum.input, 11);
    assert_eq!(sum.output, 6);
    assert_eq!(sum.cache_read, 1);
    assert_eq!(sum.cache_write, 2);
    assert_eq!(sum.reasoning, 3);
    assert_eq!(sum.total_tokens, 17);
    assert!((sum.cost - 0.75).abs() < 0.0001);
    assert_eq!(sum.turn_count, 3);
}

#[test]
fn tokens_formatting() {
    assert_eq!(tokens(0), "0");
    assert_eq!(tokens(999), "999");
    assert_eq!(tokens(1_000), "1k");
    assert_eq!(tokens(1_234), "1.23k"); // <10 keeps two decimals (0.6.0)
    assert_eq!(tokens(150_000), "150k");
    assert_eq!(tokens(1_500_000), "1.5M");
}

#[test]
fn tokens_formatting_ties_and_carry() {
    // Swift String(format:"%.1f") tie behavior applied where one decimal
    // still rules (≥10); <10 values use two decimals since 0.6.0.
    assert_eq!(tokens(2_250), "2.25k"); // two decimals: no tie rounding
    assert_eq!(tokens(12_500), "12.5k"); // tie → even, one decimal
    assert_eq!(tokens(35_000), "35k");
    assert_eq!(tokens(999_950), "1000k"); // .0 stripped after rounding up
    assert_eq!(tokens(1_044_999), "1.04M");
    assert_eq!(tokens(1_050_000), "1.05M"); // two decimals under 10
    assert_eq!(tokens(9_999_999), "10M");
    assert_eq!(tokens(12_300_000), "12.3M");
    assert_eq!(tokens(999_950_000), "1B"); // rolls over instead of 1000M
    assert_eq!(tokens(1_150_000_000), "1.15B");
    assert_eq!(tokens(2_330_000_000_000), "2.33T");
}

#[test]
fn cost_formatting() {
    assert_eq!(cost(0.0), "");
    assert_eq!(cost(-1.0), "");
    assert_eq!(cost(0.0041), "$0.004");
    assert_eq!(cost(0.5), "$0.50");
    assert_eq!(cost(12.345), "$12.35");
}

#[test]
fn cost_formatting_matches_swift_on_ties() {
    // Pinned against Swift String(format:"%.Nf") output, 2026-12-13.
    assert_eq!(cost(0.0049), "$0.005");
    assert_eq!(cost(0.0099), "$0.010");
    assert_eq!(cost(0.015), "$0.01"); // binary value below the tie
    assert_eq!(cost(0.025), "$0.03"); // binary value above the tie
    assert_eq!(cost(0.125), "$0.12"); // exact tie → even
}

#[test]
fn relative_time_boundaries() {
    let now = utc(1_000_000);
    assert_eq!(relative_time(utc(1_000_000 - 10), now), "just now");
    assert_eq!(relative_time(utc(1_000_000 - 5 * 60), now), "5m ago");
    assert_eq!(relative_time(utc(1_000_000 - 2 * 3600), now), "2h ago");
    assert_eq!(relative_time(utc(1_000_000 - 3 * 86_400), now), "3d ago");
    // A11 edges: future reads "just now"; <45 s "just now"; 45–59 s → "1m ago".
    assert_eq!(relative_time(utc(1_000_000 + 60), now), "just now");
    assert_eq!(relative_time(utc(1_000_000 - 44), now), "just now");
    assert_eq!(relative_time(utc(1_000_000 - 50), now), "1m ago");
}

#[test]
fn merged_sums_sources_and_merges_shared_projects() {
    let t1 = utc(1_000_000);
    let t2 = utc(2_000_000);
    let t3 = utc(3_000_000);
    let a = UsageSnapshot {
        all_time: PiUsage {
            input: 10,
            output: 10,
            total_tokens: 20,
            turn_count: 2,
            ..PiUsage::ZERO
        },
        today: PiUsage {
            input: 10,
            output: 10,
            total_tokens: 20,
            turn_count: 2,
            ..PiUsage::ZERO
        },
        by_model: usage_map(&[(
            "m1",
            PiUsage {
                total_tokens: 20,
                turn_count: 2,
                ..PiUsage::ZERO
            },
        )]),
        today_by_model: usage_map(&[(
            "m1",
            PiUsage {
                total_tokens: 20,
                turn_count: 2,
                ..PiUsage::ZERO
            },
        )]),
        by_model_by_day: HashMap::new(),
        by_hour: HashMap::new(),
        by_project_by_day: HashMap::new(),
        by_day: usage_map(&[(
            "2026-09-16",
            PiUsage {
                total_tokens: 20,
                turn_count: 2,
                ..PiUsage::ZERO
            },
        )]),
        by_project: vec![PiProjectUsage {
            name: "projA".into(),
            path: "/tmp/projA".into(),
            usage: PiUsage {
                total_tokens: 20,
                turn_count: 2,
                ..PiUsage::ZERO
            },
            session_count: 1,
            last_activity: Some(t1),
        }],
        session_count: 1,
        collected_at: t1,
    };
    let b = UsageSnapshot {
        all_time: PiUsage {
            input: 5,
            output: 5,
            total_tokens: 10,
            turn_count: 1,
            ..PiUsage::ZERO
        },
        today: PiUsage::ZERO,
        by_model: HashMap::new(),
        today_by_model: HashMap::new(),
        by_model_by_day: HashMap::new(),
        by_hour: HashMap::new(),
        by_project_by_day: HashMap::new(),
        by_day: HashMap::new(),
        by_project: vec![PiProjectUsage {
            name: "projA".into(),
            path: "/tmp/projA".into(),
            usage: PiUsage {
                total_tokens: 10,
                turn_count: 1,
                ..PiUsage::ZERO
            },
            session_count: 2,
            last_activity: Some(t3),
        }],
        session_count: 2,
        collected_at: t2,
    };
    let c = UsageSnapshot {
        all_time: PiUsage {
            input: 1,
            output: 1,
            total_tokens: 2,
            turn_count: 1,
            ..PiUsage::ZERO
        },
        today: PiUsage::ZERO,
        by_model: HashMap::new(),
        today_by_model: HashMap::new(),
        by_model_by_day: HashMap::new(),
        by_hour: HashMap::new(),
        by_project_by_day: HashMap::new(),
        by_day: HashMap::new(),
        by_project: vec![PiProjectUsage {
            name: "other".into(),
            path: "/tmp/other".into(),
            usage: PiUsage {
                total_tokens: 2,
                turn_count: 1,
                ..PiUsage::ZERO
            },
            session_count: 1,
            last_activity: Some(t2),
        }],
        session_count: 1,
        collected_at: t1,
    };

    let merged = UsageSnapshot::merged(&[a, b, c]);
    assert_eq!(merged.all_time.total_tokens, 32);
    assert_eq!(merged.session_count, 4);
    assert_eq!(merged.collected_at, t2);
    // Same path across sources: one entry, summed usage/sessions, freshest activity.
    let paths: Vec<&str> = merged.by_project.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(paths, ["/tmp/projA", "/tmp/other"]);
    assert_eq!(merged.by_project[0].usage.total_tokens, 30);
    assert_eq!(merged.by_project[0].session_count, 3);
    assert_eq!(merged.by_project[0].last_activity, Some(t3));
}

#[test]
fn merged_empty_array_is_empty() {
    assert_eq!(UsageSnapshot::merged(&[]), UsageSnapshot::empty());
}
#[test]
fn by_model_for_period_follows_calendar_scopes() {
    let mut by_model_by_day: std::collections::HashMap<
        String,
        std::collections::HashMap<String, PiUsage>,
    > = std::collections::HashMap::new();
    let mut days = std::collections::HashMap::new();
    days.insert(
        "2026-12-16".to_string(),
        PiUsage {
            total_tokens: 100,
            ..PiUsage::ZERO
        },
    );
    days.insert(
        "2026-12-01".to_string(),
        PiUsage {
            total_tokens: 50,
            ..PiUsage::ZERO
        },
    );
    days.insert(
        "2025-11-30".to_string(),
        PiUsage {
            total_tokens: 7,
            ..PiUsage::ZERO
        },
    );
    by_model_by_day.insert("m1".to_string(), days);

    let mut today_by_model = std::collections::HashMap::new();
    today_by_model.insert(
        "m1".to_string(),
        PiUsage {
            total_tokens: 100,
            ..PiUsage::ZERO
        },
    );

    let snapshot = UsageSnapshot {
        by_model_by_day: by_model_by_day.clone(),
        today_by_model: today_by_model.clone(),
        ..UsageSnapshot::empty()
    };
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-16T12:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    let utc = chrono::FixedOffset::east_opt(0).unwrap();

    // Day scope mirrors today_by_model.
    assert_eq!(
        snapshot.by_model_for_period(nodeclub_core::history::PiUsagePeriod::Day, now, utc)["m1"]
            .total_tokens,
        100
    );
    // Month scope: current calendar month only (50 + 100, not last year's 7).
    assert_eq!(
        snapshot.by_model_for_period(nodeclub_core::history::PiUsagePeriod::Month, now, utc)["m1"]
            .total_tokens,
        150
    );
    // Year scope: current calendar year.
    assert_eq!(
        snapshot.by_model_for_period(nodeclub_core::history::PiUsagePeriod::Year, now, utc)["m1"]
            .total_tokens,
        150
    );
}
