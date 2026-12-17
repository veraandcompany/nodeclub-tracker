//! 1:1 port of `VerboseLoggerTests.swift` (behaviors R7–R8), plus the R8
//! marker bypass and R9 crash-header format pins. The Swift `UserDefaults`
//! suite is replaced by the injected verbose flag.

use std::fs;

use chrono::{DateTime, FixedOffset, TimeZone, Utc};
use nodeclub_core::logger::{
    Level, append_line, crash_header, default_log_file, log, log_disabled_marker,
    log_enabled_marker, timestamp,
};

/// 2026-07-03T14:22:31Z — the Swift tests' pinned date.
fn fixed() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 7, 3, 14, 22, 31).unwrap()
}

/// UTC offset, mirroring the Swift tests' pinned UTC calendar.
fn utc_offset() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap()
}

fn temp_log() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nodeclub-tracker.log");
    (dir, path)
}

fn old_log(dir: &tempfile::TempDir) -> std::path::PathBuf {
    dir.path().join("nodeclub-tracker.log.old")
}

// MARK: - Toggle gating (R8)

#[test]
fn log_is_no_op_when_toggle_off() {
    let (_dir, path) = temp_log();
    log("silent", Level::Info, false, &path);
    assert!(!path.exists());
}

#[test]
fn log_writes_timestamped_line_when_toggle_on() {
    let (_dir, path) = temp_log();
    log("hello world", Level::Info, true, &path);
    let content = fs::read_to_string(&path).unwrap();
    // Pattern: \d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2} \[info\] hello world\n
    let suffix = " [info] hello world\n";
    assert!(
        content.ends_with(suffix),
        "unexpected log format: {content:?}"
    );
    let stamp = &content[..content.len() - suffix.len()];
    assert_eq!(stamp.len(), 19);
    for (index, byte) in stamp.chars().enumerate() {
        let digit_slot = !matches!(index, 4 | 7 | 10 | 13 | 16);
        if digit_slot {
            assert!(byte.is_ascii_digit(), "unexpected log format: {content:?}");
        } else {
            let expected = match index {
                4 | 7 => '-',
                10 => ' ',
                _ => ':',
            };
            assert_eq!(byte, expected, "unexpected log format: {content:?}");
        }
    }
}

#[test]
fn markers_bypass_the_toggle_gate() {
    let (_dir, path) = temp_log();
    // Swift writes these unconditionally (the disable event must be
    // recorded before the flag turns off).
    log_enabled_marker(4242, &path);
    log_disabled_marker(4242, &path);
    let content = fs::read_to_string(&path).unwrap();
    assert!(content.contains("verbose logging enabled (pid 4242)\n"));
    assert!(content.contains("verbose logging disabled (pid 4242)\n"));
}

// MARK: - Appending (R7)

#[test]
fn append_line_pins_timestamp() {
    let (_dir, path) = temp_log();
    append_line(Level::Error, "boom", &path, fixed(), utc_offset());
    let content = fs::read_to_string(&path).unwrap();
    assert_eq!(content, "2026-07-03 14:22:31 [error] boom\n");
}

#[test]
fn append_line_appends_to_existing_file() {
    let (_dir, path) = temp_log();
    let midnight = Utc.with_ymd_and_hms(2026, 7, 3, 0, 0, 0).unwrap();
    append_line(Level::Info, "first", &path, midnight, utc_offset());
    append_line(Level::Error, "second", &path, midnight, utc_offset());
    let content = fs::read_to_string(&path).unwrap();
    assert_eq!(
        content,
        "2026-07-03 00:00:00 [info] first\n2026-07-03 00:00:00 [error] second\n"
    );
}

#[test]
fn rotation_shifts_one_generation() {
    let (_dir, path) = temp_log();
    fs::write(&path, "x".repeat(2_000_001)).unwrap();
    append_line(Level::Info, "new", &path, fixed(), utc_offset());
    let rotated = fs::read_to_string(old_log(&_dir)).unwrap();
    assert_eq!(rotated.len(), 2_000_001);
    let fresh = fs::read_to_string(&path).unwrap();
    assert!(
        fresh.ends_with("[info] new\n"),
        "unexpected fresh log: {fresh}"
    );
    assert!(fresh.len() < 2_000);
}

#[test]
fn rotation_is_no_op_under_limit() {
    let (_dir, path) = temp_log();
    fs::write(&path, "small\n").unwrap();
    append_line(Level::Info, "new", &path, fixed(), utc_offset());
    assert!(!old_log(&_dir).exists());
    let content = fs::read_to_string(&path).unwrap();
    assert!(
        content.starts_with("small\n"),
        "existing content must survive"
    );
    assert!(content.ends_with("[info] new\n"));
}

// MARK: - Timestamp

#[test]
fn timestamp_pins_format() {
    let date = Utc.with_ymd_and_hms(2026, 1, 9, 5, 7, 8).unwrap();
    assert_eq!(timestamp(date, utc_offset()), "2026-01-09 05:07:08");
}

// MARK: - Default log file (env injected)

#[test]
fn default_log_file_env_override() {
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    let home = tempfile::tempdir().unwrap();
    let env: BTreeMap<String, OsString> = BTreeMap::new();
    assert_eq!(
        default_log_file(home.path(), &|key| env.get(key).cloned()),
        home.path()
            .join(".nodeclub-tracker")
            .join("logs")
            .join("nodeclub-tracker.log")
    );
    let mut env = env.clone();
    env.insert("PI_LOG_FILE".into(), OsString::from("/tmp/nc.log"));
    assert_eq!(
        default_log_file(home.path(), &|key| env.get(key).cloned()),
        std::path::Path::new("/tmp/nc.log")
    );
}

// MARK: - New tests (R9 crash header format pin)

#[test]
fn crash_header_pins_format() {
    // asctime_r form: "Thu Jul  3 14:22:31 2026\n" — 24 chars before the
    // newline; the header keeps exactly those 24.
    let header = crash_header(11, "Thu Jul  3 14:22:31 2026\n", 4242);
    assert_eq!(
        header,
        "\n=== FATAL SIGNAL 11 (SIGSEGV) pid 4242 at Thu Jul  3 14:22:31 2026 ===\n"
    );
    // Longer asctime is truncated to 24 chars, per the Swift header.
    let truncated = crash_header(6, "Thu Jul  3 14:22:31 2026 EXTRA-LONG", 1);
    assert!(truncated.contains("at Thu Jul  3 14:22:31 2026 ==="));
}

#[test]
fn signal_name_covers_all_handled_signals() {
    assert_eq!(nodeclub_core::logger::signal_name(libc::SIGSEGV), "SIGSEGV");
    assert_eq!(nodeclub_core::logger::signal_name(libc::SIGBUS), "SIGBUS");
    assert_eq!(nodeclub_core::logger::signal_name(libc::SIGFPE), "SIGFPE");
    assert_eq!(nodeclub_core::logger::signal_name(libc::SIGILL), "SIGILL");
    assert_eq!(nodeclub_core::logger::signal_name(libc::SIGTRAP), "SIGTRAP");
    assert_eq!(nodeclub_core::logger::signal_name(libc::SIGABRT), "SIGABRT");
    assert_eq!(nodeclub_core::logger::signal_name(999), "UNKNOWN");
}
