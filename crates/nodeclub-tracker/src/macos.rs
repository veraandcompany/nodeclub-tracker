//! macOS platform hooks (plan's `app::macos`): the one-time UserDefaults
//! import and the reference-counted `.regular` activation for the settings
//! window (port of `AppActivationPolicy.swift`). The settings window itself
//! arrives in phase 3; the policy seam lands now so the popover/settings
//! chrome never needs a second pass.

#[cfg(target_os = "macos")]
use crate::settings::AppSettings;

// MARK: - Settings import (decision 5: one-time UserDefaults import)

/// Read 0.5.0's `refreshInterval` / `verboseLogging` from UserDefaults,
/// mapping missing values onto 0.5.0's own fallback rules:
/// `double(forKey:)` returns 0 when unset → default interval;
/// `bool(forKey:)` returns false when unset.
#[cfg(target_os = "macos")]
pub fn import_user_defaults() -> AppSettings {
    use objc2_foundation::{NSString, NSUserDefaults};

    let defaults = NSUserDefaults::standardUserDefaults();
    let refresh_key = NSString::from_str(crate::settings::REFRESH_INTERVAL_KEY);
    let verbose_key = NSString::from_str(crate::settings::VERBOSE_LOGGING_KEY);
    let period_key = NSString::from_str(crate::settings::USAGE_PERIOD_KEY);
    // "usagePeriod" was stored via @AppStorage as the PiUsagePeriod raw
    // value; absent ⇒ .day (Swift's default).
    let usage_period = defaults
        .objectForKey(&period_key)
        .and_then(|object| object.downcast::<NSString>().ok())
        .map(|s| s.to_string())
        .map(|label| AppSettings::usage_period_from_label(&label))
        .unwrap_or_default();
    AppSettings {
        refresh_interval: defaults.doubleForKey(&refresh_key),
        verbose_logging: defaults.boolForKey(&verbose_key),
        usage_period,
        settings_window_frame: None,
        update_last_check: None,
        update_skipped_version: None,
    }
}

// MARK: - Activation policy (port of AppActivationPolicy.swift, phase 3)

/// Marker global; phase 3's settings window uses it to enter/leave `.regular`
/// activation with a reference count. Kept here so the phase-3 window is
/// wiring, not a new subsystem.
pub struct ActivationBridge;

impl gpui::Global for ActivationBridge {}

/// Toggle Dock presence for the settings window. On macOS this drives
/// `NSApp.setActivationPolicy` (`.regular` + activate while a settings window
/// is open; back to `.accessory` when the last one closes).
///
/// NOTE: phase 3 calls this from the settings window controller. GPUI's own
/// `App::set_activation_policy` covers the accessory reset at launch; this
/// bridge exists because the ref-counted enter/leave needs the AppKit
/// `activate(ignoringOtherApps:)` the gpui API lacks.
#[cfg(target_os = "macos")]
#[allow(dead_code)]
pub fn activation_enter() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    if let Some(mtm) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(mtm);
        let _ = app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        #[allow(deprecated)] // the non-deprecated `activate` lacks ignoringOtherApps.
        app.activateIgnoringOtherApps(true);
    }
}

#[cfg(target_os = "macos")]
#[allow(dead_code)]
pub fn activation_leave() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    if let Some(mtm) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(mtm);
        let _ = app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    }
}

/// Cursor position in GPUI screen coordinates (origin top-left of the main
/// display). AppKit's `mouseLocation` is origin bottom-left; convert using
/// the main screen's full height. (Carried over from the phase-0 POC.)
#[cfg(target_os = "macos")]
pub fn cursor_screen_position() -> gpui::Point<gpui::Pixels> {
    use gpui::{Point, px};
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSEvent, NSScreen};
    let loc = NSEvent::mouseLocation();
    let main_height = MainThreadMarker::new()
        .and_then(NSScreen::mainScreen)
        .map(|screen| screen.frame().size.height as f32)
        .unwrap_or(0.0);
    Point::new(px(loc.x as f32), px(main_height - loc.y as f32))
}

#[cfg(not(target_os = "macos"))]
pub fn cursor_screen_position() -> gpui::Point<gpui::Pixels> {
    // Linux/Windows placement lands in phase 5; park on the primary display.
    use gpui::{Point, px};
    Point::new(px(400.0), px(30.0))
}
