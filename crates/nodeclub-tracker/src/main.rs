//! NodeClub Tracker — menu-bar app (phase 2 app shell).
//!
//! Port of `TaskbarApp.swift` + `AppDelegate.swift`: install crash handlers →
//! load settings (one-time UserDefaults import) → launch log line → GPUI app
//! with the tray, the `Dashboard` state, and the auto-refresh loop. The
//! popover content stays at POC fidelity until phase 3 (UI parity).
//!
//! Run with `cargo run -p nodeclub-tracker` (needs a GUI session; the app is
//! menu-bar-only — `LSUIElement` comes from the packaged bundle in phase 4).

mod build_info;
mod dashboard;
mod icon;
mod macos;
mod paths;
mod settings;
mod tray;

use gpui::{actions, App, AppContext, Global};
use gpui_platform::application;
use nodeclub_core::logger;


// GPUI actions (mirrors the plan: tray click, footer quit).
actions!(nodeclub_tracker, [TogglePopover, Quit]);

fn main() {
    let home = dirs::home_dir().unwrap_or_default();
    let log_path = paths::log_file(&home);

    // 1. Crash capture first: everything after this can end abruptly.
    logger::install_crash_handlers(&log_path);

    // 2. Settings: load from ~/.nodeclub-tracker/settings.json, importing
    //    from UserDefaults on first run (macOS only).
    let settings = settings::load(&home);

    // 3. Launch line (verbose-gated like 0.5.0).
    dashboard::set_verbose_flag(settings.verbose_logging);
    if settings.verbose_logging {
        logger::append_line(
            logger::Level::Info,
            &build_info::launch_line(),
            &log_path,
            chrono::Utc::now(),
            chrono::Local::now().offset().to_owned(),
        );
    }

    let settings = std::sync::Arc::new(settings);
    application()
        .with_quit_mode(gpui::QuitMode::Explicit)
        .run(move |cx: &mut App| {
            cx.set_global(macos::ActivationBridge);
            cx.set_global(AppSettingsStore(std::sync::Arc::clone(&settings)));
            cx.set_global(dashboard::PopoverState::default());
            cx.on_action(|_: &TogglePopover, cx| dashboard::toggle_popover(cx));
            cx.on_action(|_: &Quit, cx| cx.quit());

            // 4. Tray (menu-less; primary click toggles the popover).
            let tray_icon = gpui_tray::Tray::builder()
                .icon(
                    tray::build_tray_icon(false).expect("tray icon builds"),
                )
                .tooltip("NodeClub Tracker")
                .on_activate(TogglePopover)
                .build(cx)
                .expect("tray builds");
            dashboard::register_tray(tray_icon);

            // 5. Dashboard state + auto-refresh with the stored interval.
            let dashboard = cx.new(|_| dashboard::Dashboard::new(settings, log_path.clone()));
            cx.set_global(dashboard::DashboardHandle(dashboard.clone()));
            dashboard::start(dashboard, cx);

            // 6. Clean shutdown line distinguishes clean quits from kills.
            let shutdown_path = log_path.clone();
            let _shutdown_subscription = cx.on_app_quit(move |_cx| {
                let shutdown_path = shutdown_path.clone();
                async move {
                    logger::append_line(
                        logger::Level::Info,
                        &build_info::shutdown_line(),
                        &shutdown_path,
                        chrono::Utc::now(),
                        chrono::Local::now().offset().to_owned(),
                    );
                }
            });
        });
}

/// Wrapper global so `AppSettings` (an Arc) is addressable by type.
struct AppSettingsStore(std::sync::Arc<settings::AppSettings>);
impl Global for AppSettingsStore {}