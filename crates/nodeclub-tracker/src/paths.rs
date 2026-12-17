//! Injected path resolution for the app shell: all env access goes through
//! the `&dyn Fn` closure convention from core (convention 2), and the real
//! `std::env` wrapper lives only here, at the boundary.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use nodeclub_core::{history, opencode, pi_watcher};

/// `~/.nodeclub-tracker` — the app's own writable state dir.
pub fn state_dir(home: &Path) -> PathBuf {
    home.join(".nodeclub-tracker")
}

/// The log file (D5): `PI_LOG_FILE` override, else the default location.
pub fn log_file(home: &Path) -> PathBuf {
    logger_path(home, &|key| std::env::var_os(key))
}

pub fn logger_path(home: &Path, env_get: &dyn Fn(&str) -> Option<OsString>) -> PathBuf {
    nodeclub_core::logger::default_log_file(home, env_get)
}

/// `~/.nodeclub-tracker/history.json`, `PI_HISTORY_FILE` override (D5).
pub fn history_file(home: &Path) -> PathBuf {
    history::default_history_file(home, &|key| std::env::var_os(key))
}

/// The pi sessions dir (D1), the OpenCode data dir + db (D3).
pub fn scan_sources(home: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let sessions_dir = pi_watcher::default_sessions_dir(home, &|key| std::env::var_os(key));
    let opencode_data_dir = opencode::default_data_dir(home, &|key| std::env::var_os(key));
    let opencode_db = opencode::default_database_path(&opencode_data_dir);
    (sessions_dir, opencode_data_dir, opencode_db)
}

/// The settings file: `~/.nodeclub-tracker/settings.json`.
pub fn settings_file(home: &Path) -> PathBuf {
    state_dir(home).join("settings.json")
}
