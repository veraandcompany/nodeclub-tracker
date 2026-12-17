//! Port of `PiDashboardModelTests.swift` (behaviors R1, A8) against
//! `scan::run` with injected paths — no global env mutation, per the core
//! design rules. Plus R6 log-line format pins.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

use chrono::{DateTime, FixedOffset, Utc};
use nodeclub_core::scan::{ScanAgent, ScanInputs, agents_log_line, run, source_log_line};
use nodeclub_core::usage::{PiUsage, UsageSnapshot};

/// UTC day offset, mirroring the Swift tests' current calendar.
fn utc_offset() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap()
}

fn providers() -> HashSet<String> {
    nodeclub_core::pi_reader::default_providers()
}

struct Fixture {
    #[allow(dead_code)]
    dir: tempfile::TempDir,
    sessions_dir: PathBuf,
    history_file: PathBuf,
    opencode_db: PathBuf,
}

fn make_fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let sessions_dir = dir.path().join("sessions");
    fs::create_dir_all(&sessions_dir).unwrap();
    let history_file = dir.path().join("history.json");
    let opencode_db = dir.path().join("missing-opencode.db");
    Fixture {
        dir,
        sessions_dir,
        history_file,
        opencode_db,
    }
}

impl Fixture {
    fn inputs<'a>(&'a self, now: DateTime<Utc>, providers: &'a HashSet<String>) -> ScanInputs<'a> {
        ScanInputs {
            sessions_dir: &self.sessions_dir,
            history_file: &self.history_file,
            providers,
            opencode_db: &self.opencode_db,
            hermes_db_paths: &[],
            now,
            day_offset: utc_offset(),
        }
    }

    /// One session file with a single NodeClub assistant turn timestamped
    /// `now`, so it lands on the current day key (same helper shape as the
    /// Swift tests).
    fn write_session(&self, name: &str, input: i64, output: i64, now: DateTime<Utc>) {
        let iso = now.to_rfc3339();
        let lines = [
            format!(
                r#"{{"type":"session","version":3,"id":"{name}","timestamp":"{iso}","cwd":"/tmp/model-test-proj"}}"#
            ),
            format!(
                r#"{{"type":"message","id":"m-{name}","parentId":null,"timestamp":"{iso}","message":{{"role":"assistant","content":[],"provider":"nodeclub","model":"qwen3.8-27b","usage":{{"input":{input},"output":{output},"cacheRead":0,"cacheWrite":0,"reasoning":0,"totalTokens":{},"cost":{{"total":0}}}},"stopReason":"stop"}}}}"#,
                input + output
            ),
        ];
        fs::write(
            self.sessions_dir.join(format!("{name}.jsonl")),
            lines.join("\n"),
        )
        .unwrap();
    }

    fn mtime(&self) -> SystemTime {
        fs::metadata(&self.history_file)
            .unwrap()
            .modified()
            .unwrap()
    }
}

// MARK: - Tests

#[test]
fn refresh_writes_history_then_skips_unchanged_write() {
    let fixture = make_fixture();
    let now = Utc::now();
    fixture.write_session("s1", 100, 50, now);

    let output = run(&fixture.inputs(now, &providers()));
    assert!(fixture.history_file.exists());
    // The fixture turn landed on today's day key (no live OpenCode/Hermes
    // data here, so the total is exact).
    let today = fixture
        .output_today(&output)
        .expect("history should have today");
    assert!(today.total_tokens >= 150);
    let bytes1 = fs::read(&fixture.history_file).unwrap();
    let mtime1 = fixture.mtime();

    // No new data → the idempotent merge must not rewrite the file.
    let now2 = Utc::now();
    let output2 = run(&fixture.inputs(now2, &providers()));
    let bytes2 = fs::read(&fixture.history_file).unwrap();
    let mtime2 = fixture.mtime();
    assert_eq!(bytes1, bytes2);
    assert_eq!(mtime1, mtime2);
    assert_eq!(output.history, output2.history);
}

#[test]
fn refresh_rewrites_history_when_sessions_change() {
    let fixture = make_fixture();
    let now = Utc::now();
    fixture.write_session("s1", 100, 50, now);

    run(&fixture.inputs(now, &providers()));
    let bytes1 = fs::read(&fixture.history_file).unwrap();

    let now2 = Utc::now();
    fixture.write_session("s2", 500, 500, now2);
    let output = run(&fixture.inputs(now2, &providers()));
    let bytes2 = fs::read(&fixture.history_file).unwrap();
    assert_ne!(bytes1, bytes2);
    let today = output
        .history
        .days
        .get(&nodeclub_core::history::day_key(now2, utc_offset()))
        .expect("today");
    assert!(today.total_tokens >= 1150);
}

impl Fixture {
    fn output_today<'a>(&self, output: &'a nodeclub_core::scan::ScanOutput) -> Option<&'a PiUsage> {
        let key = nodeclub_core::history::day_key(Utc::now(), utc_offset());
        output.history.days.get(&key)
    }
}

// MARK: - New tests (R6 log-line formats)

#[test]
fn source_log_line_pins_format() {
    let snapshot = UsageSnapshot {
        session_count: 3,
        by_project: vec![
            nodeclub_core::usage::PiProjectUsage {
                name: "a".into(),
                path: "/a".into(),
                usage: PiUsage::ZERO,
                session_count: 1,
                last_activity: None,
            },
            nodeclub_core::usage::PiProjectUsage {
                name: "b".into(),
                path: "/b".into(),
                usage: PiUsage::ZERO,
                session_count: 1,
                last_activity: None,
            },
        ],
        today: PiUsage {
            total_tokens: 1_500,
            ..PiUsage::ZERO
        },
        ..UsageSnapshot::empty()
    };
    assert_eq!(
        source_log_line("pi", &snapshot),
        "refresh: pi 3 sessions, 2 projects, today 1.5k tokens"
    );
}

#[test]
fn agents_log_line_pins_format() {
    let agents = vec![
        ScanAgent {
            id: "a".into(),
            project: "p".into(),
            status: nodeclub_core::pi_watcher::Status::Working,
            last_activity: Utc::now(),
        },
        ScanAgent {
            id: "b".into(),
            project: "p".into(),
            status: nodeclub_core::pi_watcher::Status::Working,
            last_activity: Utc::now(),
        },
        ScanAgent {
            id: "c".into(),
            project: "p".into(),
            status: nodeclub_core::pi_watcher::Status::Idle,
            last_activity: Utc::now(),
        },
    ];
    assert_eq!(
        agents_log_line(&agents),
        "refresh: 3 agents, 2 working, 1 idle"
    );
}
