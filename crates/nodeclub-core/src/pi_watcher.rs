//! Port of `PiSessionWatcher.swift` (behaviors W1–W4 of the migration plan).
//!
//! A pi agent is a session JSONL file touched recently: pi appends to its
//! session file as it works, so mtime liveness needs no subprocesses. Works
//! for pi inside herdr, in a bare terminal, or anywhere sessions are
//! persisted. Known limitation kept from Swift: during one very long tool
//! call (no writes) a working agent can briefly read as idle.
//!
//! Deliberate deviation from Swift (plan, "tie-order"): equal `lastActivity`
//! values sort stably, tie-broken by file name, so output is deterministic.

use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Deserialize;

/// mtime within this window → working.
pub const DEFAULT_WORKING_WINDOW: Duration = Duration::from_secs(120);
/// mtime within this window → idle; older files are not listed.
pub const DEFAULT_RECENT_WINDOW: Duration = Duration::from_secs(30 * 60);

/// Only the `cwd` field is mapped; unknown fields are ignored, and a type
/// mismatch makes the header unusable (whole-line skip semantics).
#[derive(Deserialize)]
struct Header {
    cwd: Option<String>,
}

/// A pi agent, identified by its session file and liveness (mtime activity).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PiAgent {
    /// Session file *name*, not path (W3: two files with the same name in
    /// different projects share an id — a known 0.5.0 quirk, kept verbatim).
    pub id: String,
    pub project: String,
    pub status: Status,
    pub last_activity: SystemTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Working,
    Idle,
}

/// Find agents with recent session activity, most recent first (W1, W5).
///
/// Not provider-filtered (W2) — this is pi liveness, not usage attribution.
pub fn find_agents(
    sessions_dir: &Path,
    now: SystemTime,
    working_window: Duration,
    recent_window: Duration,
) -> Vec<PiAgent> {
    let mut agents = Vec::new();
    collect(sessions_dir, now, working_window, recent_window, &mut agents);
    agents.sort_by(|a, b| {
        b.last_activity
            .cmp(&a.last_activity)
            .then_with(|| a.id.cmp(&b.id))
    });
    agents
}

/// Convenience wrapper with the default windows.
pub fn find_agents_default_windows(sessions_dir: &Path, now: SystemTime) -> Vec<PiAgent> {
    find_agents(
        sessions_dir,
        now,
        DEFAULT_WORKING_WINDOW,
        DEFAULT_RECENT_WINDOW,
    )
}

/// Recurse `dir` for `*.jsonl` files (P6 rules: hidden files included,
/// symlinked directories not followed, unreadable entries skipped).
fn collect(
    dir: &Path,
    now: SystemTime,
    working_window: Duration,
    recent_window: Duration,
    agents: &mut Vec<PiAgent>,
) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if file_type.is_symlink() {
            // Directory symlinks are not followed; file symlinks are skipped
            // (the Swift enumerator never surfaces them as session files).
            continue;
        }
        if file_type.is_dir() {
            collect(&path, now, working_window, recent_window, agents);
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        let mtime = match fs::metadata(&path).and_then(|m| m.modified()) {
            Ok(mtime) => mtime,
            Err(_) => continue,
        };
        // Future mtimes count as age 0 → working, matching Swift's
        // negative-age semantics.
        let age = now
            .duration_since(mtime)
            .unwrap_or(Duration::ZERO);
        let status = if age <= working_window {
            Status::Working
        } else if age <= recent_window {
            Status::Idle
        } else {
            continue;
        };
        agents.push(PiAgent {
            id: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            project: project_name(&path),
            status,
            last_activity: mtime,
        });
    }
}

/// Exact project name from the session header's `cwd` (first line, first
/// 4,096 bytes only — W4); falls back to the (lossy) parent directory name.
fn project_name(session_file: &Path) -> String {
    if let Some(cwd) = header_cwd(session_file) {
        return last_path_component(&cwd);
    }
    session_file
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Read the `cwd` of the first line within the first 4,096 bytes.
///
/// Any failure (unreadable file, no JSON, no cwd, type mismatch) → `None`.
fn header_cwd(session_file: &Path) -> Option<String> {
    let file = OpenOptions::new()
        .read(true)
        .open(session_file)
        .ok()?;
    let mut chunk = Vec::new();
    file.take(4096)
        .read_to_end(&mut chunk)
        .ok()?;
    // Lossy decode matches Swift's `String(decoding:as:)`; the first line is
    // re-parsed as JSON, so invalid UTF-8 fails JSON decoding → None.
    let text = String::from_utf8_lossy(&chunk);
    let first_line = text.split('\n').next()?;
    let header: Header = serde_json::from_str(first_line).ok()?;
    header.cwd
}

/// `NSString.lastPathComponent` semantics (P8): trailing `/` ignored, `"/"`
/// stays `"/"`, empty stays empty.
fn last_path_component(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    trimmed.rsplit('/').next().unwrap_or_default().to_string()
}

/// `PI_SESSION_DIR` if set (even empty — a kept 0.5.0 quirk, D1), else
/// `<home>/.pi/agent/sessions`. `env_get` is injected so tests never touch
/// process environment (Rust 2024 `set_var` is unsafe and racy).
pub fn default_sessions_dir(
    home: &Path,
    env_get: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> PathBuf {
    match env_get("PI_SESSION_DIR") {
        Some(value) => PathBuf::from(value),
        None => home.join(".pi").join("agent").join("sessions"),
    }
}
