//! Wrapped story tests: four-beat structure (setup → highlights → persona
//! reveal → share text), period scoping, streak/peak-hour math, and the
//! persona rule cascade with its minimum-sample gates.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, FixedOffset, TimeZone, Utc};
use nodeclub_core::usage::{PiProjectUsage, PiUsage, UsageSnapshot};
use nodeclub_core::wrapped::{Accent, HighlightKind, WrappedPersona, WrappedScope, story};

const UTC_ZERO: i64 = 0;
const OFFSET: FixedOffset = FixedOffset::east_opt(0).unwrap();

fn utc(secs: i64) -> DateTime<Utc> {
    Utc.timestamp_opt(secs, 0).single().unwrap()
}

/// Pinned "now" inside the fixtures' year (2026-12-17, local = UTC).
fn now_2026() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 17, 12, 0, 0).unwrap()
}

fn usage(total: i64, turns: i64) -> PiUsage {
    PiUsage {
        input: total / 2,
        output: total - total / 2,
        total_tokens: total,
        turn_count: turns,
        ..PiUsage::ZERO
    }
}

fn day_map(entries: &[(&str, PiUsage)]) -> HashMap<String, PiUsage> {
    entries.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

/// Leak a formatted key into a `&'static str` so fixture vectors stay
/// one-liners (tests are short-lived).
fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn snapshot(
    by_day: &[(&str, PiUsage)],
    by_hour: &[(&str, PiUsage)],
    by_model_by_day: &[(&str, &str, PiUsage)],
    by_project_by_day: &[(&str, &str, PiUsage)],
    by_project: Vec<PiProjectUsage>,
    session_count: i64,
) -> UsageSnapshot {
    let mut model_days: HashMap<String, HashMap<String, PiUsage>> = HashMap::new();
    for (model, day, u) in by_model_by_day {
        model_days
            .entry(model.to_string())
            .or_default()
            .insert(day.to_string(), *u);
    }
    let mut project_days: HashMap<String, HashMap<String, PiUsage>> = HashMap::new();
    for (path, day, u) in by_project_by_day {
        project_days
            .entry(path.to_string())
            .or_default()
            .insert(day.to_string(), *u);
    }
    // All-time model map: each model's days summed.
    let mut by_model: HashMap<String, PiUsage> = HashMap::new();
    for (model, days) in &model_days {
        for u in days.values() {
            *by_model.entry(model.clone()).or_default() += *u;
        }
    }
    let live_days = day_map(by_day);
    let all_time = live_days.values().fold(PiUsage::ZERO, |acc, u| acc + *u);
    UsageSnapshot {
        all_time,
        today: live_days
            .get("2026-12-17")
            .copied()
            .unwrap_or(PiUsage::ZERO),
        by_model,
        today_by_model: HashMap::new(),
        by_model_by_day: model_days,
        by_day: live_days,
        by_hour: day_map(by_hour),
        by_project_by_day: project_days,
        by_project,
        session_count,
        collected_at: utc(UTC_ZERO),
    }
}

// MARK: - Empty / degraded stories

#[test]
fn test_empty_snapshot_yields_start_story() {
    let snap = snapshot(&[], &[], &[], &[], vec![], 0);
    let story = story(
        &snap,
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    assert!(story.highlights.is_empty());
    assert_eq!(story.persona, WrappedPersona::Builder);
    assert!(story.active_window.is_none());
    assert_eq!(
        story.summary,
        "Nothing tracked yet — your NodeClub story starts with the first token."
    );
}

#[test]
fn test_year_scope_filters_out_other_years() {
    let snap = snapshot(
        &[
            ("2026-06-01", usage(1_000, 10)),
            ("2025-06-01", usage(9_000, 99)),
        ],
        &[],
        &[],
        &[],
        vec![],
        0,
    );
    // now = 2026-12-17 → only the 2026 day counts.
    let now = Utc.with_ymd_and_hms(2026, 12, 17, 12, 0, 0).unwrap();
    let story = story(&snap, &BTreeMap::new(), WrappedScope::Year, now, OFFSET);
    assert_eq!(story.title, "Your 2026 with NodeClub");
    assert_eq!(story.stats.tokens, 1_000);
    assert_eq!(story.stats.turns, 10);
    assert_eq!(story.stats.active_days, 1);
}

#[test]
fn test_history_backfill_merges_with_live_days() {
    let snap = snapshot(
        &[("2026-06-01", usage(1_000, 10))],
        &[],
        &[],
        &[],
        vec![],
        0,
    );
    let mut history: BTreeMap<String, PiUsage> = BTreeMap::new();
    // Backfill day only in history.
    history.insert("2026-06-02".to_string(), usage(500, 5));
    // Conflicting day: live wins over history.
    history.insert("2026-06-01".to_string(), usage(99_999, 999));
    let story = story(&snap, &history, WrappedScope::Year, now_2026(), OFFSET);
    assert_eq!(story.stats.tokens, 1_500);
    assert_eq!(story.stats.turns, 15);
    assert_eq!(story.stats.active_days, 2);
}

// MARK: - Streaks, peak hour, night share

#[test]
fn test_longest_streak_counts_consecutive_days() {
    // 3 consecutive days, gap, 2 more.
    let snap = snapshot(
        &[
            ("2026-06-01", usage(100, 1)),
            ("2026-06-02", usage(100, 1)),
            ("2026-06-03", usage(100, 1)),
            ("2026-06-05", usage(100, 1)),
            ("2026-06-06", usage(100, 1)),
        ],
        &[],
        &[],
        &[],
        vec![],
        0,
    );
    let story = story(
        &snap,
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    assert_eq!(story.stats.longest_streak, 3);
    assert_eq!(story.stats.active_days, 5);
}

#[test]
fn test_peak_hour_and_night_share_from_hour_buckets() {
    // Hour keys are "yyyy-MM-dd HH"; bucket by local hour across days.
    let snap = snapshot(
        &[("2026-06-01", usage(800, 10))],
        &[
            ("2026-06-01 02", usage(300, 3)),
            ("2026-06-02 02", usage(200, 2)),
            ("2026-06-03 14", usage(300, 3)),
        ],
        &[],
        &[],
        vec![],
        0,
    );
    let story = story(
        &snap,
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    // Hour 2 total 500 > hour 14 total 300.
    assert_eq!(story.stats.peak_hour, Some(2));
    // Night (0–5) = 500 of 800 tracked-hour tokens.
    assert!((story.stats.night_share - 0.625).abs() < 1e-9);
    // Peak-hour card renders 24h with orange accent.
    let peak = story
        .highlights
        .iter()
        .find(|h| h.kind == HighlightKind::PeakHour)
        .expect("peak hour card");
    assert_eq!(peak.value, "02:00");
    assert_eq!(peak.accent, Accent::Orange);
}

// MARK: - Top model / top project

#[test]
fn test_top_model_and_project_shares() {
    let snap = snapshot(
        &[
            ("2026-06-01", usage(1_000, 10)),
            ("2026-06-02", usage(1_000, 10)),
        ],
        &[],
        &[
            ("qwen4-35b-a3b", "2026-06-01", usage(1_200, 12)),
            ("qwen3.8-27b", "2026-06-02", usage(800, 8)),
        ],
        &[
            ("/home/user/app", "2026-06-01", usage(1_500, 15)),
            ("/home/user/other", "2026-06-02", usage(500, 5)),
        ],
        vec![
            PiProjectUsage {
                name: "app".to_string(),
                path: "/home/user/app".to_string(),
                usage: usage(1_500, 15),
                session_count: 2,
                last_activity: Some(utc(UTC_ZERO)),
            },
            PiProjectUsage {
                name: "other".to_string(),
                path: "/home/user/other".to_string(),
                usage: usage(500, 5),
                session_count: 1,
                last_activity: Some(utc(UTC_ZERO)),
            },
        ],
        3,
    );
    let story = story(
        &snap,
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    let (model, tokens, share) = story.stats.top_model.clone().unwrap();
    assert_eq!(model, "qwen4-35b-a3b");
    assert_eq!(tokens, 1_200);
    assert!((share - 0.6).abs() < 1e-9); // 1200 / 2000
    let (project, _, share) = story.stats.top_project.clone().unwrap();
    assert_eq!(project, "app");
    assert!((share - 0.75).abs() < 1e-9); // 1500 / 2000
}

#[test]
fn test_model_tie_breaks_on_name_ascending() {
    let snap = snapshot(
        &[("2026-06-01", usage(200, 2))],
        &[],
        &[
            ("zeta-model", "2026-06-01", usage(100, 1)),
            ("alpha-model", "2026-06-01", usage(100, 1)),
        ],
        &[],
        vec![],
        0,
    );
    let story = story(
        &snap,
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    assert_eq!(story.stats.top_model.unwrap().0, "alpha-model");
}

// MARK: - Share card SVG

#[test]
fn test_share_card_contains_hero_and_persona() {
    let snap = snapshot(
        &[
            ("2026-06-01", usage(2_500_000, 120)),
            ("2026-06-02", usage(1_000, 30)),
        ],
        &[("2026-06-01 09", usage(1_000, 10))],
        &[("qwen4-35b-a3b", "2026-06-01", usage(3_500_000, 150))],
        &[],
        vec![],
        9,
    );
    let story = story(
        &snap,
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    let svg = nodeclub_core::wrapped::share_card_svg(&story);
    assert!(svg.starts_with("<svg xmlns="));
    assert!(svg.ends_with("</svg>"));
    // Hero number: 2.5M tokens via the shared formatter.
    assert!(svg.contains("2.5M"), "hero tokens missing: {svg}");
    // Persona reveal + footer branding.
    assert!(svg.contains(story.persona.name()));
    assert!(svg.contains("nodeclub.ai"));
    // Top model line.
    assert!(svg.contains("top model · qwen4-35b-a3b"));
    // Accent semantics on the stat grid (streak green, peak hour orange),
    // the bordered panel surface, and the solid-blue persona panel.
    assert!(svg.contains("#22c55e"), "green celebration accent missing");
    assert!(svg.contains("#f97316"), "orange superlative accent missing");
    assert!(svg.contains("#0f172a"), "stat panel surface missing");
    assert!(svg.contains("#3f3f46"), "panel border missing");
}

#[test]
fn test_share_card_escapes_names() {
    let snap = snapshot(
        &[("2026-06-01", usage(10_000, 100))],
        &[],
        &[("m&d", "2026-06-01", usage(10_000, 100))],
        &[("/home/u/a&b", "2026-06-01", usage(10_000, 100))],
        vec![PiProjectUsage {
            name: "a&b".to_string(),
            path: "/home/u/a&b".to_string(),
            usage: usage(10_000, 100),
            session_count: 1,
            last_activity: Some(utc(UTC_ZERO)),
        }],
        1,
    );
    let story = story(
        &snap,
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    let svg = nodeclub_core::wrapped::share_card_svg(&story);
    assert!(svg.contains("a&amp;b"));
    assert!(svg.contains("m&amp;d"));
    // The unescaped forms must not appear.
    assert!(!svg.contains("· a&b"));
    assert!(!svg.contains("· m&d"));
}

// MARK: - Persona cascade

#[test]
fn test_share_card_empty_story_still_renders() {
    let snap = snapshot(&[], &[], &[], &[], vec![], 0);
    let story = story(
        &snap,
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    let svg = nodeclub_core::wrapped::share_card_svg(&story);
    assert!(svg.starts_with("<svg xmlns="));
    assert!(svg.contains("NODECLUB"));
    assert!(svg.contains("nodeclub.ai"));
}

fn night_owl_snapshot() -> UsageSnapshot {
    // 120 turns, 50% of hour-tracked tokens between 0–5.
    let by_day: Vec<(&str, PiUsage)> = (1..=3)
        .map(|d| (leak(format!("2026-06-0{d}")), usage(1_000, 40)))
        .collect();
    snapshot(
        &by_day,
        &[
            ("2026-06-01 03", usage(1_500, 30)),
            ("2026-06-02 14", usage(1_500, 30)),
        ],
        &[],
        &[],
        vec![],
        0,
    )
}

#[test]
fn test_persona_night_owl() {
    let story = story(
        &night_owl_snapshot(),
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    assert_eq!(story.persona, WrappedPersona::NightOwl);
}

#[test]
fn test_persona_streaker() {
    // 7 consecutive days, 70 turns (below the 100-turn gate for other rules).
    let days: Vec<(&str, PiUsage)> = (1..=7)
        .map(|d| (leak(format!("2026-06-0{d}")), usage(100, 10)))
        .collect();
    let story = story(
        &snapshot(&days, &[], &[], &[], vec![], 0),
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    assert_eq!(story.stats.longest_streak, 7);
    assert_eq!(story.persona, WrappedPersona::Streaker);
}

#[test]
fn test_persona_night_owl_beats_streaker() {
    // Both rules fire; the cascade order picks NightOwl.
    let mut days: Vec<(&str, PiUsage)> = (1..=7)
        .map(|d| (leak(format!("2026-06-0{d}")), usage(1_000, 40)))
        .collect();
    days.push((leak("2026-06-08".to_string()), usage(100, 10)));
    let story = story(
        &snapshot(
            &days,
            &[
                ("2026-06-01 02", usage(5_000, 50)),
                ("2026-06-03 14", usage(1_000, 10)),
            ],
            &[],
            &[],
            vec![],
            0,
        ),
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    assert_eq!(story.persona, WrappedPersona::NightOwl);
}

#[test]
fn test_persona_deep_diver() {
    // 240 turns, one project with ≥70% share, ≤3 projects.
    let days: Vec<(&str, PiUsage)> = (1..=4)
        .map(|d| (leak(format!("2026-07-0{d}")), usage(10_000, 60)))
        .collect();
    let model_days: Vec<(&str, &str, PiUsage)> = vec![("m", "2026-07-01", usage(40_000, 240))];
    let project_days: Vec<(&str, &str, PiUsage)> = vec![
        ("/home/u/main", "2026-07-01", usage(35_000, 210)),
        ("/home/u/other", "2026-07-02", usage(5_000, 30)),
    ];
    let story = story(
        &snapshot(
            &days,
            &[],
            &model_days,
            &project_days,
            vec![
                PiProjectUsage {
                    name: "main".to_string(),
                    path: "/home/u/main".to_string(),
                    usage: usage(35_000, 210),
                    session_count: 5,
                    last_activity: Some(utc(UTC_ZERO)),
                },
                PiProjectUsage {
                    name: "other".to_string(),
                    path: "/home/u/other".to_string(),
                    usage: usage(5_000, 30),
                    session_count: 1,
                    last_activity: Some(utc(UTC_ZERO)),
                },
            ],
            6,
        ),
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    assert_eq!(story.stats.turns, 240);
    assert_eq!(story.persona, WrappedPersona::DeepDiver);
}

#[test]
fn test_persona_explorer() {
    // 5 projects, 100 turns (below the DeepDiver 200-turn gate).
    let mut project_days: Vec<(&str, &str, PiUsage)> = Vec::new();
    let mut projects: Vec<PiProjectUsage> = Vec::new();
    for i in 0..5 {
        let path = format!("/home/u/p{i}");
        project_days.push((leak(path.clone()), "2026-08-01", usage(1_000, 20)));
        projects.push(PiProjectUsage {
            name: format!("p{i}"),
            path,
            usage: usage(1_000, 20),
            session_count: 1,
            last_activity: Some(utc(UTC_ZERO)),
        });
    }
    let story = story(
        &snapshot(
            &[("2026-08-01", usage(5_000, 100))],
            &[],
            &[],
            &project_days,
            projects,
            5,
        ),
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    assert_eq!(story.stats.project_count, 5);
    assert_eq!(story.persona, WrappedPersona::Explorer);
}

#[test]
fn test_persona_sprinter() {
    // 120 turns, one day carries 60 (50% ≥ 40% gate).
    let story = story(
        &snapshot(
            &[
                ("2026-09-01", usage(12_000, 60)),
                ("2026-09-05", usage(12_000, 60)),
            ],
            &[],
            &[],
            &[],
            vec![],
            0,
        ),
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    assert!((story.stats.max_day_turn_share - 0.5).abs() < 1e-9);
    assert_eq!(story.persona, WrappedPersona::Sprinter);
}

#[test]
fn test_persona_context_keeper() {
    // 150 turns spread over 3 days (no sprint), cache_read ≥ total.
    let story = story(
        &snapshot(
            &[
                (
                    "2026-10-01",
                    PiUsage {
                        total_tokens: 1_000,
                        cache_read: 2_000,
                        turn_count: 50,
                        ..PiUsage::ZERO
                    },
                ),
                (
                    "2026-10-02",
                    PiUsage {
                        total_tokens: 1_000,
                        cache_read: 2_000,
                        turn_count: 50,
                        ..PiUsage::ZERO
                    },
                ),
                (
                    "2026-10-03",
                    PiUsage {
                        total_tokens: 1_000,
                        cache_read: 2_000,
                        turn_count: 50,
                        ..PiUsage::ZERO
                    },
                ),
            ],
            &[],
            &[],
            &[],
            vec![],
            0,
        ),
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    // cache share = 6000 / (3000 + 6000) = 0.667.
    assert!((story.stats.cache_share - 2.0 / 3.0).abs() < 1e-9);
    assert_eq!(story.persona, WrappedPersona::ContextKeeper);
}

#[test]
fn test_light_user_gets_builder() {
    // A handful of turns: no rule's gates fire, default persona applies.
    let story = story(
        &snapshot(&[("2026-11-01", usage(500, 3))], &[], &[], &[], vec![], 1),
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    assert_eq!(story.persona, WrappedPersona::Builder);
}

// MARK: - Highlights, setup beat, share text

#[test]
fn test_highlight_order_and_accents() {
    // Non-consecutive days: streak stays 1, so no Streak card.
    let snap = snapshot(
        &[
            ("2026-06-01", usage(1_000, 10)),
            ("2026-06-05", usage(1_000, 10)),
        ],
        &[("2026-06-01 14", usage(1_000, 10))],
        &[],
        &[],
        vec![],
        7,
    );
    let story = story(
        &snap,
        &BTreeMap::new(),
        WrappedScope::AllTime,
        now_2026(),
        OFFSET,
    );
    let kinds: Vec<HighlightKind> = story.highlights.iter().map(|h| h.kind).collect();
    assert_eq!(
        kinds,
        vec![
            HighlightKind::Tokens,
            HighlightKind::Turns,
            HighlightKind::Sessions,
            HighlightKind::ActiveDays,
            HighlightKind::PeakHour,
        ]
    );
    assert_eq!(story.highlights[0].accent, Accent::Blue);
    assert_eq!(story.highlights[1].accent, Accent::Green);
    assert_eq!(story.highlights[2].value, "7");
    assert_eq!(story.highlights[4].value, "14:00");
}

#[test]
fn test_streak_card_requires_two_days() {
    let one_day = snapshot(&[("2026-06-01", usage(100, 1))], &[], &[], &[], vec![], 0);
    let story = story(
        &one_day,
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    assert!(
        !story
            .highlights
            .iter()
            .any(|h| h.kind == HighlightKind::Streak)
    );
}

#[test]
fn test_active_window_and_sessions_scope() {
    let snap = snapshot(
        &[("2026-03-03", usage(100, 1)), ("2026-12-17", usage(100, 1))],
        &[],
        &[],
        &[],
        vec![],
        4,
    );
    let year = story(
        &snap,
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    assert_eq!(year.active_window.as_deref(), Some("from Mar 3 to Dec 17"));
    assert_eq!(year.stats.sessions, None); // sessions are all-time only

    let all_time = story(
        &snap,
        &BTreeMap::new(),
        WrappedScope::AllTime,
        now_2026(),
        OFFSET,
    );
    assert_eq!(all_time.stats.sessions, Some(4));
    assert_eq!(all_time.title, "Your NodeClub story");
    assert_eq!(all_time.scope_label, "all time");
}

#[test]
fn test_summary_text_shape() {
    let snap = snapshot(
        &[
            ("2026-06-01", usage(2_500_000, 120)),
            ("2026-06-02", usage(1_000, 30)),
        ],
        &[("2026-06-01 09", usage(1_000, 10))],
        &[("qwen4-35b-a3b", "2026-06-01", usage(3_500_000, 150))],
        &[],
        vec![],
        9,
    );
    let story = story(
        &snap,
        &BTreeMap::new(),
        WrappedScope::Year,
        now_2026(),
        OFFSET,
    );
    let lines: Vec<&str> = story.summary.lines().collect();
    assert_eq!(lines[0], "Your 2026 with NodeClub");
    assert!(lines[1].contains("tokens generated"));
    assert!(lines[1].contains("conversations"));
    assert!(lines.iter().any(|l| l.contains("Top model: qwen4-35b-a3b")));
    assert!(lines.iter().any(|l| l.starts_with("I'm ")));
    assert_eq!(lines.last().copied(), Some("nodeclub.ai"));
}
