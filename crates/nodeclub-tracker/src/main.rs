//! NodeClub Tracker — menu-bar app (phase 3: app shell + UI parity).
//!
//! Port of `TaskbarApp.swift` + `AppDelegate.swift`: install crash handlers →
//! load settings (one-time UserDefaults import) → launch log line → GPUI app
//! with the tray, the `Dashboard` state, the auto-refresh loop, the popover
//! (U3–U10), and the settings window (S1–S6).
//!
//! Run with `cargo run -p nodeclub-tracker` (needs a GUI session; the app is
//! menu-bar-only — `LSUIElement` comes from the packaged bundle in phase 4).

mod actions;
mod build_info;
mod card_png;
mod dashboard;
mod dashboard_view;
mod icon;
mod macos;
mod paths;
mod settings;
mod settings_window;
mod theme;
mod tray;
mod updater;
mod wrapped_prompt;
mod wrapped_theme;
mod wrapped_window;

use gpui::{App, AppContext, Global};
use gpui_platform::application;
use nodeclub_core::logger;

use crate::actions::{
    CheckForUpdates, DismissUpdate, InstallUpdate, OpenReleasePage, OpenSettings, OpenWrapped,
    PromptWrapped, Quit, SetUsagePeriod, SkipUpdate, TogglePopover,
};
use crate::settings::AppSettings;

fn main() {
    let home = dirs::home_dir().unwrap_or_default();
    let log_path = paths::log_file(&home);

    // 1. Crash capture first: everything after this can end abruptly.
    logger::install_crash_handlers(&log_path);

    // 2. Settings: load from ~/.nodeclub-tracker/settings.json, importing
    //    from UserDefaults on first run (macOS only).
    let settings = settings::load(&home);

    // 3. Launch line (verbose-gated like 0.5.0).
    settings::set_verbose_flag(settings.verbose_logging);
    if settings.verbose_logging {
        logger::append_line(
            logger::Level::Info,
            &build_info::launch_line(),
            &log_path,
            chrono::Utc::now(),
            chrono::Local::now().offset().to_owned(),
        );
    }

    let paths = std::sync::Arc::new(dashboard::Paths::from_home(&home));
    application()
        .with_quit_mode(gpui::QuitMode::Explicit)
        .run(move |cx: &mut App| {
            // U1: menu-bar-only app, no Dock icon, no app menu.
            cx.set_activation_policy(gpui::ActivationPolicy::Accessory);

            cx.set_global(macos::ActivationBridge);
            cx.set_global(AppSettingsStore(std::sync::Arc::new(
                std::sync::Mutex::new(settings.clone()),
            )));
            cx.set_global(dashboard::DashboardPaths(std::sync::Arc::clone(&paths)));
            cx.set_global(dashboard::PopoverState::default());
            cx.set_global(updater::UpdateStore(std::sync::Arc::new(
                std::sync::Mutex::new(updater::UpdateState::default()),
            )));
            cx.on_action(|_: &TogglePopover, cx| dashboard::toggle_popover(cx));
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.on_action(|_: &OpenSettings, cx| settings_window::open(cx));
            cx.on_action(|_: &OpenWrapped, cx| wrapped_window::open(cx));
            cx.on_action(|_: &CheckForUpdates, cx| updater::check(cx, true));
            cx.on_action(|_: &InstallUpdate, cx| updater::install(cx));
            cx.on_action(|_: &DismissUpdate, cx| updater::dismiss(cx));
            cx.on_action(|_: &SkipUpdate, cx| updater::skip(cx));
            cx.on_action(|_: &OpenReleasePage, cx| updater::open_release_page(cx));
            cx.on_action(|_: &PromptWrapped, cx| {
                // Only prompt when the deck isn't already open.
                if !wrapped_window::is_open() {
                    wrapped_prompt::open(cx);
                }
            });
            cx.on_action(|action: &SetUsagePeriod, cx| set_usage_period(action, cx));

            // 4. Tray (menu-less; primary click toggles the popover).
            let tray_icon = gpui_tray::Tray::builder()
                .icon(tray::build_tray_icon(false).expect("tray icon builds"))
                .tooltip("NodeClub Tracker")
                .on_activate(TogglePopover)
                .build(cx)
                .expect("tray builds");
            dashboard::register_tray(tray_icon);

            // 5. Dashboard state + auto-refresh with the stored interval.
            let dashboard = cx.new(|_| {
                dashboard::Dashboard::new(std::sync::Arc::clone(&paths), log_path.clone())
            });
            cx.set_global(dashboard::DashboardHandle(dashboard.clone()));
            dashboard::start(dashboard, cx);

            // 5b. Update checks: first one 5 s after launch (when due per
            // the persisted timestamp), then once per day.
            updater::start(cx, &log_path);

            // Test hook (off by default): auto-open the Wrapped window for
            // smoke runs (same pattern as the popover hook below).
            if std::env::var_os("NODECLUB_AUTOOPEN_WRAPPED").is_some() {
                cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(2))
                        .await;
                    cx.update(|app| app.dispatch_action(&actions::OpenWrapped));
                })
                .detach();
            }

            // Test hook (off by default): render the share-card pipeline
            // (SVG → resvg → PNG) to a temp file for verification.
            if std::env::var_os("NODECLUB_SMOKE_CARD").is_some() {
                let smoke_log = log_path.clone();
                cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(3))
                        .await;
                    cx.update(|app| {
                        let story = wrapped_window::compute_story(app);
                        let svg = nodeclub_core::wrapped::share_card_svg(&story);
                        let path = std::env::temp_dir().join("nodeclub_wrapped_smoke.png");
                        match card_png::render_png(&svg) {
                            Some(png) => match std::fs::write(&path, &png) {
                                Ok(()) => logger::append_line(
                                    logger::Level::Info,
                                    &format!("smoke: card rendered to {}", path.display()),
                                    &smoke_log,
                                    chrono::Utc::now(),
                                    chrono::Local::now().offset().to_owned(),
                                ),
                                Err(e) => eprintln!("smoke: card write failed: {e}"),
                            },
                            None => eprintln!("smoke: card render failed"),
                        }
                    });
                })
                .detach();
            }

            // Wrapped prompt: once per launch, shortly after the first
            // scan produces a story with content (poll — the scan is
            // async and may take a moment on cold start).
            cx.spawn(async move |cx| {
                for _ in 0..64 {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(700))
                        .await;
                    let has_story = cx.update(|app| {
                        let story = wrapped_window::compute_story(app);
                        !story.highlights.is_empty()
                    });
                    if has_story {
                        cx.update(|app| app.dispatch_action(&actions::PromptWrapped));
                        return;
                    }
                }
            })
            .detach();

            // Test hook (off by default): auto-open the popover shortly after
            // launch so headless-ish smoke runs can verify the UI renders.
            if std::env::var_os("NODECLUB_AUTOOPEN_POPOVER").is_some() {
                cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(2))
                        .await;
                    cx.update(|app| app.dispatch_action(&actions::TogglePopover));
                })
                .detach();
            }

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

/// U6: persist the usage-period selection and redraw open windows so the
/// segmented control and hero number update.
fn set_usage_period(action: &SetUsagePeriod, cx: &mut App) {
    let store = cx.global::<AppSettingsStore>().0.clone();
    if let Ok(mut stored) = store.lock() {
        stored.usage_period = action.0;
        let home = dirs::home_dir().unwrap_or_default();
        settings::write(&stored, &paths::settings_file(&home));
    }
    cx.refresh_windows();
}

/// Wrapper global so the settings are addressable by type; an `Arc<Mutex<…>>`
/// because the settings UI mutates them (S5) from event handlers.
#[derive(Clone)]
struct AppSettingsStore(std::sync::Arc<std::sync::Mutex<AppSettings>>);
impl Global for AppSettingsStore {}
