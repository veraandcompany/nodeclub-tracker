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
pub(crate) const USAGE_PERIOD_KEY: &str = "usagePeriod";

/// Fallback cadence. 0.5.0 defaulted to 20 s, but 20 s is no longer a
/// picker option, so the fallback (and UserDefaults-imported values outside
/// the list) settle on the shortest offered cadence.
pub const DEFAULT_REFRESH_INTERVAL: f64 = 30.0;

/// Picker options for the refresh interval, in seconds (S3).
#[allow(dead_code)] // phase 3's settings window renders the picker.
/// Picker cadences: 30s, 5m, 30m, 1h, 5h (0.6.0 spans longer timelines;
/// 0.5.0 offered 10–120 s only).
pub const REFRESH_INTERVALS: [f64; 5] = [30.0, 300.0, 1800.0, 3600.0, 18000.0];

/// The persisted settings. All fields have 0.5.0-compatible defaults, so a
/// missing/corrupt file degrades to defaults (degrade, don't fail).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// Dashboard auto-refresh cadence in seconds (R4).
    pub refresh_interval: f64,
    /// Verbose logging toggle (R8).
    pub verbose_logging: bool,
    /// Persisted Usage period selection (U6): "Today" / "Month" / "Year".
    pub usage_period: UsagePeriod,
    /// Last settings-window frame as [x, y, width, height] in GPUI points
    /// (S1); None → centered on first open.
    pub settings_window_frame: Option<[f32; 4]>,
    /// Last automatic update check (UTC); None → never checked (the first
    /// launch checks immediately).
    pub update_last_check: Option<chrono::DateTime<chrono::Utc>>,
    /// Version the user chose to skip ("Skip This Version"); auto-checks
    /// stay quiet for it, manual checks still offer it.
    pub update_skipped_version: Option<String>,
}

/// The Usage period selection (U6), persisted as its raw label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UsagePeriod {
    #[default]
    Today,
    Month,
    Year,
}

impl AppSettings {
    /// Parse the persisted usage-period label ("Today"/"Month"/"Year").
    pub fn usage_period_from_label(label: &str) -> UsagePeriod {
        UsagePeriod::from_label(label)
    }
}

impl UsagePeriod {
    pub fn label(self) -> &'static str {
        match self {
            UsagePeriod::Today => "Today",
            UsagePeriod::Month => "Month",
            UsagePeriod::Year => "Year",
        }
    }

    pub fn from_label(label: &str) -> Self {
        match label {
            "Month" => UsagePeriod::Month,
            "Year" => UsagePeriod::Year,
            _ => UsagePeriod::Today,
        }
    }

    /// The core period enum for history/series math (U6).
    pub fn core(self) -> nodeclub_core::history::PiUsagePeriod {
        match self {
            UsagePeriod::Today => nodeclub_core::history::PiUsagePeriod::Day,
            UsagePeriod::Month => nodeclub_core::history::PiUsagePeriod::Month,
            UsagePeriod::Year => nodeclub_core::history::PiUsagePeriod::Year,
        }
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            refresh_interval: DEFAULT_REFRESH_INTERVAL,
            verbose_logging: false,
            usage_period: UsagePeriod::default(),
            settings_window_frame: None,
            update_last_check: None,
            update_skipped_version: None,
        }
    }
}

impl AppSettings {
    /// `Every N seconds` / `Every minute` / `Every 2 minutes` (S3 labels).
    #[allow(dead_code)] // phase 3's settings window renders the picker.
    /// Short picker label: "30s", "5m", "30m", "1h", "5h".
    pub fn refresh_label(seconds: f64) -> String {
        match seconds as i64 {
            n if n % 3600 == 0 => format!("{}h", n / 3600),
            n if n % 60 == 0 => format!("{}m", n / 60),
            n => format!("{n}s"),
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
    let mut settings: AppSettings = serde_json::from_slice(&data).ok()?;
    // Snap stored/imported cadences (0.5.0 wrote 10–120 s values) onto the
    // current picker options so the settings window always marks one.
    settings.refresh_interval = snap_interval(settings.refresh_interval);
    Some(settings)
}

/// Nearest offered interval; non-positive values fall back to the default.
fn snap_interval(seconds: f64) -> f64 {
    if seconds <= 0.0 {
        return DEFAULT_REFRESH_INTERVAL;
    }
    REFRESH_INTERVALS
        .iter()
        .copied()
        .reduce(|best, candidate| {
            if (candidate - seconds).abs() < (best - seconds).abs() {
                candidate
            } else {
                best
            }
        })
        .unwrap_or(DEFAULT_REFRESH_INTERVAL)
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

pub fn set_verbose_enabled(enabled: bool) {
    VERBOSE.store(enabled, Ordering::Relaxed);
}
