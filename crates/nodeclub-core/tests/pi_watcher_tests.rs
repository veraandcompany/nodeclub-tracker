//! 1:1 port of `PiSessionWatcherTests.swift` (behaviors W1–W4, D1).

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use filetime::FileTime;
use nodeclub_core::pi_watcher::{self, Status};
use tempfile::TempDir;

/// 2026-09-16T12:00:00Z — same pinned `now` as the Swift tests.
const NOW: u64 = 1_789_560_000;

fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(NOW)
}

fn offset(secs: i64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs((NOW as i64 + secs) as u64)
}
fn write_session(
    dir: &Path,
    project: &str,
    file: &str,
    mtime: SystemTime,
    content: Option<&str>,
) {
    let project_dir = dir.join(format!("--Users-me-{project}--"));
    fs::create_dir_all(&project_dir).unwrap();
    let header = format!(
        r#"{{"type":"session","version":3,"id":"x","timestamp":"2026-09-16T10:00:00.000Z","cwd":"/Users/me/{project}"}}"#
    );
    let file_path = project_dir.join(file);
    fs::write(&file_path, content.unwrap_or(&header)).unwrap();
    let t = FileTime::from_system_time(mtime);
    filetime::set_file_mtime(&file_path, t).unwrap();
}

#[test]
fn working_idle_and_stale_classification() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    write_session(dir, "active", "a.jsonl", offset(-60), None);
    write_session(dir, "cooling", "b.jsonl", offset(-10 * 60), None);
    write_session(dir, "stale", "c.jsonl", offset(-2 * 3600), None);

    let agents = pi_watcher::find_agents_default_windows(dir, now());
    assert_eq!(agents.len(), 2);
    // Most recent first; stale file excluded.
    assert_eq!(agents[0].project, "active");
    assert_eq!(agents[0].status, Status::Working);
    assert_eq!(agents[1].project, "cooling");
    assert_eq!(agents[1].status, Status::Idle);
}

#[test]
fn multiple_sessions_in_same_project_are_separate_agents() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    write_session(dir, "nodebuildai", "a.jsonl", offset(-30), None);
    write_session(dir, "nodebuildai", "b.jsonl", offset(-90), None);

    let agents = pi_watcher::find_agents_default_windows(dir, now());
    assert_eq!(agents.len(), 2);
    let projects: Vec<&str> = agents.iter().map(|a| a.project.as_str()).collect();
    assert!(projects.iter().all(|p| *p == "nodebuildai"));
    assert!(agents.iter().all(|a| a.status == Status::Working));
}

#[test]
fn missing_directory_is_empty() {
    let agents =
        pi_watcher::find_agents_default_windows(Path::new("/nonexistent/sessions"), now());
    assert!(agents.is_empty());
}

#[test]
fn header_cwd_is_preferred_over_directory_name() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    write_session(dir, "realname", "a.jsonl", offset(-10), None);

    let agents = pi_watcher::find_agents_default_windows(dir, now());
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].project, "realname");
}

#[test]
fn unreadable_header_falls_back_to_directory_name() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    write_session(
        dir,
        "garbage",
        "a.jsonl",
        offset(-10),
        Some("not json at all"),
    );

    let agents = pi_watcher::find_agents_default_windows(dir, now());
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].project, "--Users-me-garbage--");
}

#[test]
fn agent_id_is_the_file_name() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    write_session(dir, "proj", "2026-09-16T10-00-00.jsonl", offset(-10), None);

    let agents = pi_watcher::find_agents_default_windows(dir, now());
    assert_eq!(agents[0].id, "2026-09-16T10-00-00.jsonl");
}

#[test]
fn sessions_dir_env_override_even_when_empty() {
    let home = Path::new("/home/tester");
    // Unset → default path (D1).
    let dir = pi_watcher::default_sessions_dir(home, &|_: &str| None);
    assert_eq!(dir, Path::new("/home/tester/.pi/agent/sessions"));
    // Set (even empty — kept quirk) → wins verbatim.
    let dir = pi_watcher::default_sessions_dir(home, &|key: &str| {
        (key == "PI_SESSION_DIR").then(|| OsString::from("/custom/dir"))
    });
    assert_eq!(dir, Path::new("/custom/dir"));
    let dir = pi_watcher::default_sessions_dir(home, &|key: &str| {
        (key == "PI_SESSION_DIR").then(OsString::new)
    });
    assert_eq!(dir, Path::new(""));
}
#[test]
fn only_jsonl_extension_counts() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    write_session(dir, "proj", "a.jsonl", offset(-10), None);
    write_session(dir, "proj", "b.json", offset(-10), None);
    write_session(dir, "proj", "c.JSONL", offset(-10), None);

    let agents = pi_watcher::find_agents_default_windows(dir, now());
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].id, "a.jsonl");
}

#[test]
fn equal_activity_sorts_deterministically_by_id() {
    // Deliberate deviation from Swift's unstable sort (plan: tie-order).
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    write_session(dir, "zeta", "z.jsonl", offset(-10), None);
    write_session(dir, "alpha", "a.jsonl", offset(-10), None);

    let agents = pi_watcher::find_agents_default_windows(dir, now());
    assert_eq!(agents.len(), 2);
    assert_eq!(agents[0].id, "a.jsonl");
    assert_eq!(agents[1].id, "z.jsonl");
}