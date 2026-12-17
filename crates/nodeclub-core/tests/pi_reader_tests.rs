//! 1:1 port of `PiSessionReaderTests.swift` (behaviors P1–P11, D2), with the
//! environment-injected equivalents of the Swift `setenv` tests (no process
//! env mutation, per the core design rules).

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::path::Path;

use chrono::{DateTime, FixedOffset, TimeZone, Utc};
use nodeclub_core::pi_reader::{
    self, default_providers, parse_session_bytes, parse_session_lines, providers_from_env, snapshot,
};

/// 2026-09-16T12:00:00Z — same pinned `now` as the Swift tests.
const NOW_SECS: i64 = 1_789_560_000;

fn now() -> DateTime<Utc> {
    Utc.timestamp_opt(NOW_SECS, 0).single().unwrap()
}

/// UTC day offset, mirroring the Swift tests' UTC calendar.
fn utc_offset() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap()
}

fn providers(ids: &[&str]) -> HashSet<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

// 2026-09-16T10:00:xx (today) and 2026-09-15T09:00:00 (yesterday).
const FIXTURE_LINES: &[&str] = &[
    r#"{"type":"session","version":3,"id":"s1","timestamp":"2026-09-16T10:00:00.000Z","cwd":"/tmp/projA"}"#,
    r#"{"type":"message","id":"m1","parentId":null,"timestamp":"2026-09-16T10:00:01.000Z","message":{"role":"user","content":"hi"}}"#,
    r#"{"type":"message","id":"m2","parentId":"m1","timestamp":"2026-09-16T10:00:02.000Z","message":{"role":"assistant","content":[],"provider":"nodeclub","model":"qwen3.8-27b","usage":{"input":100,"output":50,"cacheRead":10,"cacheWrite":5,"reasoning":3,"totalTokens":150,"cost":{"input":0.1,"output":0.2,"cacheRead":0,"cacheWrite":0,"total":0.3}},"stopReason":"stop"}}"#,
    r#"{"type":"message","id":"m3","parentId":"m2","timestamp":"2026-09-15T09:00:00.000Z","message":{"role":"assistant","content":[],"provider":"nodeclub","model":"other-model","usage":{"input":7,"output":3,"cacheRead":0,"cacheWrite":0,"totalTokens":10,"cost":{"total":0}},"stopReason":"stop"}}"#,
    "this line is not json",
    r#"{"type":"compaction","id":"c1","parentId":"m3","timestamp":"2026-09-16T10:05:00.000Z","summary":"sum"}"#,
];

/// Session dir layout: <dir>/<encoded-cwd>/<n>.jsonl (same as Swift helper).
fn make_temp_sessions_dir(sessions: &[(&str, &[String])]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (cwd, contents) in sessions {
        let encoded = cwd.replace('/', "-");
        let project_dir = dir.path().join(encoded);
        fs::create_dir_all(&project_dir).unwrap();
        for (index, content) in contents.iter().enumerate() {
            fs::write(project_dir.join(format!("{index}.jsonl")), content).unwrap();
        }
    }
    dir
}

fn session_json(cwd: &str, timestamp: &str, total_tokens: i64, provider: &str) -> String {
    format!(
        "{{\"type\":\"session\",\"version\":3,\"id\":\"s-{total_tokens}\",\"timestamp\":\"{timestamp}\",\"cwd\":\"{cwd}\"}}\n\
         {{\"type\":\"message\",\"id\":\"m-{total_tokens}\",\"parentId\":null,\"timestamp\":\"{timestamp}\",\"message\":{{\"role\":\"assistant\",\"content\":[],\"provider\":\"{provider}\",\"model\":\"qwen3.8-27b\",\"usage\":{{\"input\":{},\"output\":{},\"totalTokens\":{total_tokens},\"cost\":{{\"total\":0}}}},\"stopReason\":\"stop\"}}}}",
        total_tokens / 2,
        total_tokens - total_tokens / 2,
    )
}

const DEFAULT_PROVIDER: &str = "nodeclub";

#[test]
fn parse_session_extracts_cwd_and_assistant_turns_only() {
    let session = parse_session_lines(FIXTURE_LINES);
    assert_eq!(session.cwd.as_deref(), Some("/tmp/projA"));
    assert_eq!(session.turns.len(), 2);
    assert_eq!(session.turns[0].model.as_deref(), Some("qwen3.8-27b"));
    assert_eq!(session.turns[0].usage.input, 100);
    assert!((session.turns[0].usage.cost - 0.3).abs() < 0.0001);
}

#[test]
fn parse_session_skips_malformed_lines() {
    // 2 assistant turns despite the garbage line + user + compaction entries.
    let session = parse_session_lines(FIXTURE_LINES);
    assert_eq!(session.turns.len(), 2);
}

#[test]
fn parse_session_empty_data() {
    let session = parse_session_bytes(b"");
    assert_eq!(session.cwd, None);
    assert!(session.turns.is_empty());
}

#[test]
fn snapshot_aggregates_today_and_all_time() {
    let file = FIXTURE_LINES.join("\n");
    let files = [file];
    let tmp = make_temp_sessions_dir(&[("/tmp/projA", &files)]);

    let snap = snapshot(tmp.path(), &providers(&["nodeclub"]), now(), utc_offset());
    // All time: 150 + 10 tokens; cost 0.3.
    assert_eq!(snap.all_time.total_tokens, 160);
    assert!((snap.all_time.cost - 0.3).abs() < 0.0001);
    // Today: only the 2026-09-16 turn.
    assert_eq!(snap.today.total_tokens, 150);
    assert_eq!(snap.today.turn_count, 1);
    // Per model.
    assert_eq!(snap.by_model["qwen3.8-27b"].total_tokens, 150);
    assert_eq!(snap.by_model["other-model"].total_tokens, 10);
    // Today-only per model: the yesterday turn is excluded.
    assert_eq!(snap.today_by_model["qwen3.8-27b"].total_tokens, 150);
    assert!(snap.today_by_model.get("other-model").is_none());
    // Per day.
    assert_eq!(snap.by_day["2026-09-16"].total_tokens, 150);
    assert_eq!(snap.by_day["2026-09-15"].total_tokens, 10);
    // One project.
    assert_eq!(snap.by_project.len(), 1);
    assert_eq!(snap.by_project[0].name, "projA");
    assert_eq!(snap.by_project[0].session_count, 1);
    assert_eq!(snap.session_count, 1);
}

#[test]
fn snapshot_groups_by_project() {
    let a = vec![session_json(
        "/tmp/projA",
        "2026-09-16T10:00:00.000Z",
        100,
        DEFAULT_PROVIDER,
    )];
    let b = vec![
        session_json(
            "/tmp/projB",
            "2026-09-16T11:00:00.000Z",
            10,
            DEFAULT_PROVIDER,
        ),
        session_json(
            "/tmp/projB",
            "2026-09-16T12:00:00.000Z",
            5,
            DEFAULT_PROVIDER,
        ),
    ];
    let tmp = make_temp_sessions_dir(&[("/tmp/projA", &a), ("/tmp/projB", &b)]);

    let snap = snapshot(tmp.path(), &providers(&["nodeclub"]), now(), utc_offset());
    assert_eq!(snap.by_project.len(), 2);
    // Sorted by last activity desc: projB (12:00) before projA (10:00).
    assert_eq!(snap.by_project[0].name, "projB");
    assert_eq!(snap.by_project[0].session_count, 2);
    assert_eq!(snap.by_project[0].usage.total_tokens, 15);
    assert_eq!(snap.by_project[1].name, "projA");
    assert_eq!(snap.session_count, 3);
}

#[test]
fn snapshot_missing_directory_is_empty() {
    let snap = snapshot(
        Path::new("/nonexistent/definitely-missing"),
        &default_providers(),
        now(),
        utc_offset(),
    );
    assert_eq!(snap.all_time, nodeclub_core::usage::PiUsage::ZERO);
    assert!(snap.by_project.is_empty());
}

#[test]
fn snapshot_only_counts_configured_providers() {
    let mixed = [
        r#"{"type":"session","version":3,"id":"s-mix","timestamp":"2026-09-16T10:00:00.000Z","cwd":"/tmp/projA"}"#,
        r#"{"type":"message","id":"m-nc","parentId":null,"timestamp":"2026-09-16T10:00:01.000Z","message":{"role":"assistant","content":[],"provider":"nodeclub","model":"qwen3.8-27b","usage":{"input":60,"output":40,"totalTokens":100,"cost":{"total":0}},"stopReason":"stop"}}"#,
        r#"{"type":"message","id":"m-ls","parentId":"m-nc","timestamp":"2026-09-16T10:00:02.000Z","message":{"role":"assistant","content":[],"provider":"lmstudio","model":"qwen-local","usage":{"input":20,"output":20,"totalTokens":40,"cost":{"total":0}},"stopReason":"stop"}}"#,
    ]
    .join("\n");
    let other_only = vec![session_json(
        "/tmp/projB",
        "2026-09-16T11:00:00.000Z",
        15,
        "lmstudio",
    )];
    let tmp = make_temp_sessions_dir(&[("/tmp/projA", &[mixed]), ("/tmp/projB", &other_only)]);

    let snap = snapshot(tmp.path(), &providers(&["nodeclub"]), now(), utc_offset());
    // The lmstudio turn is excluded, and the lmstudio-only file is skipped entirely.
    assert_eq!(snap.all_time.total_tokens, 100);
    assert_eq!(snap.session_count, 1);
    let names: Vec<&str> = snap.by_project.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["projA"]);
    assert_eq!(snap.by_model.keys().collect::<Vec<_>>(), ["qwen3.8-27b"]);
}

#[test]
fn snapshot_excludes_turns_without_provider() {
    let providerless = r#"{"type":"message","id":"m-x","parentId":null,"timestamp":"2026-09-16T10:00:03.000Z","message":{"role":"assistant","content":[],"model":"qwen3.8-27b","usage":{"input":10,"output":10,"totalTokens":20,"cost":{"total":0}},"stopReason":"stop"}}"#;
    let mut file = FIXTURE_LINES.join("\n");
    file.push('\n');
    file.push_str(providerless);
    let tmp = make_temp_sessions_dir(&[("/tmp/projA", &[file])]);

    let snap = snapshot(tmp.path(), &providers(&["nodeclub"]), now(), utc_offset());
    // The provider-less turn (20 tokens) does not count.
    assert_eq!(snap.all_time.total_tokens, 160);
}

#[test]
fn providers_env_override_changes_filter() {
    // Port of test_providersEnvOverrideChangesFilter without setenv: the
    // parsing function is injected, and snapshot takes providers explicitly.
    let env = |key: &str| (key == "PI_PROVIDERS").then(|| OsString::from("lmstudio, nodeclub"));
    let ids = providers_from_env(&env);
    assert_eq!(ids, providers(&["lmstudio", "nodeclub"]));

    let mixed = [
        r#"{"type":"session","version":3,"id":"s-mix","timestamp":"2026-09-16T10:00:00.000Z","cwd":"/tmp/projA"}"#,
        r#"{"type":"message","id":"m-nc","parentId":null,"timestamp":"2026-09-16T10:00:01.000Z","message":{"role":"assistant","content":[],"provider":"nodeclub","model":"qwen3.8-27b","usage":{"input":60,"output":40,"totalTokens":100,"cost":{"total":0}},"stopReason":"stop"}}"#,
        r#"{"type":"message","id":"m-ls","parentId":"m-nc","timestamp":"2026-09-16T10:00:02.000Z","message":{"role":"assistant","content":[],"provider":"lmstudio","model":"qwen-local","usage":{"input":20,"output":20,"totalTokens":40,"cost":{"total":0}},"stopReason":"stop"}}"#,
    ]
    .join("\n");
    let tmp = make_temp_sessions_dir(&[("/tmp/projA", &[mixed])]);

    // Explicit parameter beats the env var.
    let nodeclub_only = snapshot(tmp.path(), &providers(&["nodeclub"]), now(), utc_offset());
    assert_eq!(nodeclub_only.all_time.total_tokens, 100);
    // Default (env-driven) now includes both providers.
    let both = snapshot(tmp.path(), &ids, now(), utc_offset());
    assert_eq!(both.all_time.total_tokens, 140);
}

#[test]
fn providers_env_blank_falls_back_to_default() {
    // Port of test_providersEnvBlankFallsBackToDefault.
    let blank = |key: &str| (key == "PI_PROVIDERS").then(|| OsString::from("   "));
    assert_eq!(providers_from_env(&blank), default_providers());
    let unset = |_: &str| None;
    assert_eq!(providers_from_env(&unset), default_providers());
}

// MARK: - New tests beyond the Swift suite (plan: P2, P3, P8 edge cases)

#[test]
fn parse_session_skips_line_on_field_type_mismatch() {
    // P2: usage.input as a string fails the whole line.
    let bad = r#"{"type":"message","timestamp":"2026-09-16T10:00:01.000Z","message":{"role":"assistant","provider":"nodeclub","usage":{"input":"100","output":50}}}"#;
    let session = parse_session_lines(&[bad]);
    assert!(session.turns.is_empty());

    // A non-string role also fails the line.
    let bad_role =
        r#"{"type":"message","timestamp":"2026-09-16T10:00:01.000Z","message":{"role":42}}"#;
    assert!(parse_session_lines(&[bad_role]).turns.is_empty());
}

#[test]
fn parse_session_cwd_from_first_session_entry_that_has_one() {
    // P3: a session entry without cwd doesn't lock it.
    let lines = [
        r#"{"type":"session","id":"s1","timestamp":"2026-09-16T10:00:00.000Z"}"#,
        r#"{"type":"session","id":"s2","timestamp":"2026-09-16T10:00:00.000Z","cwd":"/tmp/late"}"#,
        r#"{"type":"session","id":"s3","timestamp":"2026-09-16T10:00:00.000Z","cwd":"/tmp/ignored"}"#,
    ];
    let session = parse_session_lines(&lines);
    assert_eq!(session.cwd.as_deref(), Some("/tmp/late"));
}

#[test]
fn parse_session_missing_total_tokens_falls_back_to_sum() {
    // P5.
    let line = r#"{"type":"message","timestamp":"2026-09-16T10:00:01.000Z","message":{"role":"assistant","provider":"nodeclub","usage":{"input":7,"output":3}}}"#;
    let session = parse_session_lines(&[line]);
    assert_eq!(session.turns[0].usage.total_tokens, 10);
    assert_eq!(session.turns[0].usage.turn_count, 1);
}

#[test]
fn snapshot_empty_model_string_is_a_valid_key() {
    // P10: empty string is a valid pi model key.
    let line =
        r#"{"type":"session","id":"s1","timestamp":"2026-09-16T10:00:00.000Z","cwd":"/tmp/projA"}"#;
    let turn = r#"{"type":"message","timestamp":"2026-09-16T10:00:01.000Z","message":{"role":"assistant","provider":"nodeclub","model":"","usage":{"totalTokens":5}}}"#;
    let tmp = make_temp_sessions_dir(&[("/tmp/projA", &[format!("{line}\n{turn}")])]);

    let snap = snapshot(tmp.path(), &providers(&["nodeclub"]), now(), utc_offset());
    assert_eq!(snap.by_model[""].total_tokens, 5);
}

#[test]
fn snapshot_future_turns_count_in_all_time_not_today() {
    // P9: a turn after `now` is in byDay/allTime but not today.
    let line =
        r#"{"type":"session","id":"s1","timestamp":"2026-09-16T10:00:00.000Z","cwd":"/tmp/projA"}"#;
    let future = r#"{"type":"message","timestamp":"2026-09-16T13:00:00.000Z","message":{"role":"assistant","provider":"nodeclub","model":"m","usage":{"totalTokens":9}}}"#;
    let tmp = make_temp_sessions_dir(&[("/tmp/projA", &[format!("{line}\n{future}")])]);

    // now = 2026-09-16T12:00:00Z.
    let snap = snapshot(tmp.path(), &providers(&["nodeclub"]), now(), utc_offset());
    assert_eq!(snap.all_time.total_tokens, 9);
    assert_eq!(snap.today.total_tokens, 0);
    assert_eq!(snap.by_day["2026-09-16"].total_tokens, 9);
}
