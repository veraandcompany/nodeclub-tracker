//! Port of `AppSettings.swift` + the settings store from the master plan.
//!
//! Settings live in `~/.nodeclub-tracker/settings.json` (cross-platform, and
//! matches the "app state lives in `~/.nodeclub-tracker/`" rule). On macOS,
//! first run imports the two existing keys from `UserDefaults` (decision 5:
//! one-time import). The verbose flag is mirrored into a process-wide
//! `AtomicBool` that `dashboard::log` reads (the plan's replacement for the
//! per-call `UserDefaults` read).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::macos;

/// UserDefaults keys from 0.5.0 (import source; not written afterwards).
pub(crate) const REFRESH_INTERVAL_KEY: &str = "refreshInterval";
pub(crate) const VERBOSE_LOGGING_KEY: &str = "verboseLogging";

pub const DEFAULT_REFRESH_INTERVAL: f64 = 20.0;

/// Picker options for the refresh interval, in seconds (S3).
#[allow(dead_code)] // phase 3's settings window renders the picker.
pub const REFRESH_INTERVALS: [f64; 5] = [10.0, 20.0, 30.0, 60.0, 120.0];

/// The persisted settings. All fields have 0.5.0-compatible defaults, so a
/// missing/corrupt file degrades to defaults (degrade, don't fail).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// Dashboard auto-refresh cadence in seconds (R4).
    pub refresh_interval: f64,
    /// Verbose logging toggle (R8).
    pub verbose_logging: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            refresh_interval: DEFAULT_REFRESH_INTERVAL,
            verbose_logging: false,
        }
    }
}

impl AppSettings {
    /// `Every N seconds` / `Every minute` / `Every 2 minutes` (S3 labels).
    #[allow(dead_code)] // phase 3's settings window renders the picker.
    pub fn refresh_label(seconds: f64) -> String {
        match seconds as i64 {
            60 => "Every minute".to_string(),
            120 => "Every 2 minutes".to_string(),
            n => format!("Every {n} seconds"),
        }
    }

    /// The interval actually used; non-positive stored values fall back to
    /// the default (0.5.0's `stored > 0` check).
    pub fn effective_refresh_interval(&self) -> f64 {
        if self.refresh_interval > 0.0 {
            self.refresh_interval
        } else {
            DEFAULT_REFRESH_INTERVAL
        }
    }
}

/// Load settings: file first; on first run (no file at all) import from
/// UserDefaults on macOS and persist the imported copy.
pub fn load(home: &Path) -> AppSettings {
    let path = crate::paths::settings_file(home);
    if let Some(settings) = read_file(&path) {
        return settings;
    }
    #[cfg(target_os = "macos")]
    let imported = macos::import_user_defaults();
    #[cfg(not(target_os = "macos"))]
    let imported = AppSettings::default();
    // First run: persist whatever we resolved so the next launch is a plain
    // file read even before the user opens Settings.
    write(&imported, &path);
    imported
}

fn read_file(path: &Path) -> Option<AppSettings> {
    let data = std::fs::read(path).ok()?;
    serde_json::from_slice(&data).ok()
}

/// Persist atomically (temp sibling + rename), matching history saves.
pub fn write(settings: &AppSettings, path: &Path) {
    let Ok(data) = serde_json::to_vec_pretty(settings) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, data).is_ok() && std::fs::rename(&tmp, path).is_ok() {}
}

// MARK: - Verbose flag mirror (plan: process-wide AtomicBool)

static VERBOSE: AtomicBool = AtomicBool::new(false);

/// Install the initial verbose flag (called once from `main` before GPUI).
pub fn set_verbose_flag(enabled: bool) {
    VERBOSE.store(enabled, Ordering::Relaxed);
}

pub fn verbose_enabled() -> bool {
    VERBOSE.load(Ordering::Relaxed)
}

#[allow(dead_code)] // phase 3's settings toggle writes this (S5).
pub fn set_verbose_enabled(enabled: bool) {
    VERBOSE.store(enabled, Ordering::Relaxed);
}