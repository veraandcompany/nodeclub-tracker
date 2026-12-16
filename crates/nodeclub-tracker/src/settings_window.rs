//! Port of `SettingsWindowController.swift` + `SettingsView.swift`
//! (behaviors S1–S6): single-instance "Settings" window with a grouped
//! General/About form, frame persistence, and `.regular` activation while
//! open (back to `.accessory` on close).

use std::path::Path;

use gpui::{Div, Pixels, SharedString, div, px};
use gpui::prelude::*;
use nodeclub_core::logger;

use crate::{build_info, dashboard, settings, theme};

// MARK: - Open / close lifecycle (S1, S2)

thread_local! {
    static SETTINGS_WINDOW: std::cell::RefCell<Option<gpui::AnyWindowHandle>> =
        const { std::cell::RefCell::new(None) };
}

/// Open the settings window: re-front the existing one (S1), or create it
/// at the persisted frame (or centered on first open), then enter `.regular`
/// activation so it can take focus (S2).
pub fn open(cx: &mut gpui::App) {
    if let Some(handle) = SETTINGS_WINDOW.with(|cell| *cell.borrow()) {
        let _ = handle.update(cx, |_, window, _| {
            window.activate_window();
        });
        // An Accessory app doesn't come forward on its own; force activation
        // so the window lands in front even when another app was frontmost.
        cx.activate(true);
        return;
    }

    let frame = cx
        .global::<crate::AppSettingsStore>()
        .0
        .lock()
        .ok()
        .and_then(|stored| stored.settings_window_frame);

    let size = gpui::size(px(640.0), px(560.0));
    let origin = match frame {
        Some([x, y, _, _]) => gpui::Point::new(px(x), px(y)),
        None => centered_origin(cx, size),
    };

    let options = gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds {
            origin,
            size,
        })),
        titlebar: Some(gpui::TitlebarOptions {
            title: Some(SharedString::from("Settings")),
            ..Default::default()
        }),
        window_background: gpui::WindowBackgroundAppearance::Opaque,
        focus: true,
        show: true,
        kind: gpui::WindowKind::Normal,
        is_movable: true,
        is_resizable: true,
        window_min_size: Some(gpui::size(px(480.0), px(420.0))),
        ..Default::default()
    };

    // S2: the settings window needs foreground activation.
    cx.set_activation_policy(gpui::ActivationPolicy::Regular);
    cx.activate(true);

    let task = cx.open_window(options, |window, cx| {
        window.activate_window();
        cx.new(|_| SettingsView)
    });
    cx.spawn(async move |cx| {
        match task.await {
            Ok(handle) => {
                let handle: gpui::AnyWindowHandle = handle.into();
                SETTINGS_WINDOW.with(|cell| *cell.borrow_mut() = Some(handle));
                let _ = cx;
            }
            Err(e) => eprintln!("failed to open settings window: {e}"),
        }
    })
    .detach();
}

fn centered_origin(cx: &gpui::App, size: gpui::Size<Pixels>) -> gpui::Point<Pixels> {
    let display = cx.displays().into_iter().next();
    let Some(display) = display else {
        return gpui::Point::new(px(100.0), px(100.0));
    };
    let bounds = display.bounds();
    gpui::Point::new(
        bounds.origin.x + (bounds.size.width - size.width) / 2.0,
        bounds.origin.y + (bounds.size.height - size.height) / 2.0,
    )
}

/// Leave `.regular` activation and drop the singleton (S2). Called from the
/// window's should-close hook.
fn close_cleanup(cx: &mut gpui::App) {
    let had = SETTINGS_WINDOW.with(|cell| cell.borrow_mut().take().is_some());
    if had {
        cx.set_activation_policy(gpui::ActivationPolicy::Accessory);
    }
}

// MARK: - Settings view (S3, S4)

/// Grouped General + About form. The SwiftUI grouped look is approximated
/// with semibold section headers and generous spacing (the phase-3 gate is
/// the side-by-side screenshot review).
pub struct SettingsView;

impl gpui::Render for SettingsView {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        // Persist the frame wherever the user drags/resizes (S1).
        cx.observe_window_bounds(window, |_, window, cx| {
            save_frame(window, cx);
        })
        .detach();

        // Closing via the window chrome: drop the singleton and leave
        // `.regular` activation (S2).
        window.on_window_should_close(cx, |_, cx| {
            close_cleanup(cx);
            true
        });

        let (refresh_interval, verbose) = cx
            .global::<crate::AppSettingsStore>()
            .0
            .lock()
            .map(|stored| (stored.effective_refresh_interval(), stored.verbose_logging))
            .unwrap_or((settings::DEFAULT_REFRESH_INTERVAL, false));

        let theme = theme::Theme::for_appearance(window.appearance());
        let home = dirs::home_dir().unwrap_or_default();

        let mut root = div()
            .id("settings-root")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .p(px(16.0))
            .overflow_y_scroll()
            .text_size(px(12.0))
            .text_color(theme.label_primary)
            .bg(theme.window_background);

        // General (S3).
        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_size(px(11.0))
                        .text_color(theme.label_secondary)
                        .child("General"),
                )
                .child(form_row(
                    &theme,
                    "Refresh",
                    refresh_picker(&theme, refresh_interval),
                ))
                .child(form_row(&theme, "Verbose logging", verbose_toggle(&theme, verbose)))
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(theme.label_tertiary)
                        .pt(px(2.0))
                        .child(
                            "How often the dashboard rescans pi sessions and OpenCode data. \
                             Verbose logging appends detailed refresh lines to the log file \
                             below, so the last lines show what the app was doing when it \
                             crashed. Crash backtraces are written to the log even when the \
                             toggle is off.",
                        ),
                ),
        );

        // About (S4). Paths are `~`-abbreviated and middle-truncated; the
        // footer omits Hermes today (kept 0.5.0 quirk, post-parity fix).
        let (sessions_dir, opencode_data_dir, _opencode_db) = crate::paths::scan_sources(&home);
        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_size(px(11.0))
                        .text_color(theme.label_secondary)
                        .child("About"),
                )
                .child(labeled_row(
                    &theme,
                    "Version",
                    &format!(
                        "{} ({})",
                        build_info::short_version(),
                        build_info::build()
                    ),
                ))
                .child(path_row(&theme, "Pi sessions", &sessions_dir))
                .child(path_row(&theme, "OpenCode data", &opencode_data_dir))
                .child(path_row(&theme, "Usage history", &crate::paths::history_file(&home)))
                .child(path_row(&theme, "Log file", &crate::paths::log_file(&home))),
        );

        root
    }
}

// MARK: - Form pieces

fn form_row(theme: &theme::Theme, label: &'static str, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.label_primary)
                .child(label),
        )
        .child(control)
}

fn labeled_row(theme: &theme::Theme, label: &'static str, value: &str) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.label_primary)
                .child(label),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.label_secondary)
                .child(value.to_string()),
        )
}

fn path_row(theme: &theme::Theme, label: &'static str, path: &Path) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.label_primary)
                .child(label),
        )
        .child(
            div()
                .max_w(px(320.0))
                .text_size(px(12.0))
                .text_color(theme.label_secondary)
                .child(abbreviate_path(path)),
        )
}

/// `~/`-abbreviation + middle truncation for path labels (S4).
pub fn abbreviate_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    let abbreviated = match dirs::home_dir() {
        Some(ref home) if text.starts_with(home.as_os_str().to_string_lossy().as_ref()) => {
            format!("~{}", &text[home.as_os_str().len().min(text.len())..])
        }
        _ => text.into_owned(),
    };
    middle_truncate(&abbreviated, 48)
}

/// Pure middle truncation: over `max` chars, keep a 30-char head + "…" +
/// the remaining tail.
pub fn middle_truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let head = 30.min(max.saturating_sub(1));
    let tail = max - head - 1;
    let head: String = text.chars().take(head).collect();
    let tail: String = text
        .chars()
        .rev()
        .take(tail)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    format!("{head}…{tail}")
}

/// Refresh picker (S3): the five options in a compact segmented row.
fn refresh_picker(theme: &theme::Theme, selected: f64) -> Div {
    let mut row = div().flex().gap(px(4.0));
    for seconds in settings::REFRESH_INTERVALS {
        let is_selected = (seconds - selected).abs() < f64::EPSILON;
        let mut segment = div()
            .id(("refresh-interval", seconds as u64))
            .px(px(6.0))
            .py(px(3.0))
            .rounded(px(5.0))
            .text_size(px(10.0))
            .cursor_pointer()
            .text_color(if is_selected {
                theme.label_primary
            } else {
                theme.label_secondary
            })
            .when(is_selected, |this| this.bg(theme.segment_selected_bg))
            .child(settings::AppSettings::refresh_label(seconds));
        segment = segment.on_click(move |_, _, cx| {
            cx.stop_propagation();
            set_refresh_interval(seconds, cx);
        });
        row = row.child(segment);
    }
    row
}

/// Changing the interval applies immediately (S5): persist, then stop +
/// restart auto-refresh so it refreshes immediately (R4).
fn set_refresh_interval(seconds: f64, cx: &mut gpui::App) {
    let store = cx.global::<crate::AppSettingsStore>().0.clone();
    if let Ok(mut stored) = store.lock() {
        stored.refresh_interval = seconds;
        let home = dirs::home_dir().unwrap_or_default();
        settings::write(&stored, &crate::paths::settings_file(&home));
    }
    let dashboard = cx.global::<dashboard::DashboardHandle>().0.clone();
    dashboard.update(cx, |dashboard, cx| {
        dashboard.start_auto_refresh(seconds, cx);
    });
    // Redraw so the picker marks the new selection immediately.
    cx.refresh_windows();
}

/// Verbose logging toggle (S3); flipping writes the marker line and applies
/// immediately (S5).
fn verbose_toggle(theme: &theme::Theme, on: bool) -> impl IntoElement {
    div()
        .id("verbose-toggle")
        .w(px(38.0))
        .h(px(22.0))
        .flex()
        .items_center()
        .rounded_full()
        .px(px(2.0))
        .cursor_pointer()
        .bg(if on { theme.toggle_track_on } else { theme.toggle_track_off })
        .when(!on, |this| this.justify_start())
        .child(
            div()
                .size(px(18.0))
                .rounded_full()
                .bg(theme.toggle_knob),
        )
        .on_click(|_, _, cx| {
            cx.stop_propagation();
            toggle_verbose(cx);
        })
}

fn toggle_verbose(cx: &mut gpui::App) {
    let store = cx.global::<crate::AppSettingsStore>().0.clone();
    let (enabled, persisted) = match store.lock() {
        Ok(mut stored) => {
            let enabled = !stored.verbose_logging;
            stored.verbose_logging = enabled;
            (enabled, Some(stored.clone()))
        }
        Err(_) => (false, None),
    };

    // Marker lines bypass the toggle (R8): the disable event is recorded
    // before the flag turns off.
    let home = dirs::home_dir().unwrap_or_default();
    let log_path = crate::paths::log_file(&home);
    let pid = std::process::id();
    if enabled {
        logger::log_enabled_marker(pid, &log_path);
    } else {
        logger::log_disabled_marker(pid, &log_path);
    }
    settings::set_verbose_enabled(enabled);
    if let Some(persisted) = persisted {
        settings::write(&persisted, &crate::paths::settings_file(&home));
    }
    // Redraw so the toggle knob flips immediately.
    cx.refresh_windows();
}

// MARK: - Frame persistence (S1)

fn save_frame(window: &gpui::Window, cx: &mut gpui::App) {
    let bounds = match window.window_bounds() {
        gpui::WindowBounds::Windowed(bounds) => bounds,
        _ => return,
    };
    let frame = [
        bounds.origin.x.as_f32(),
        bounds.origin.y.as_f32(),
        bounds.size.width.as_f32(),
        bounds.size.height.as_f32(),
    ];
    if let Ok(mut stored) = cx.global::<crate::AppSettingsStore>().0.lock() {
        if stored.settings_window_frame == Some(frame) {
            return;
        }
        stored.settings_window_frame = Some(frame);
        let persisted = stored.clone();
        drop(stored);
        let home = dirs::home_dir().unwrap_or_default();
        settings::write(&persisted, &crate::paths::settings_file(&home));
    }
}

/// Unit pins for the pure path helpers (S4 middle truncation).
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_middle_truncate_short_passes_through() {
        assert_eq!(middle_truncate("/Users/dev/.pi", 48), "/Users/dev/.pi");
    }

    #[test]
    fn test_middle_truncate_keeps_head_and_tail() {
        let long = format!("{}/a/very/deeply/nested/directory/structure/that/is/long.json", std::env::var("HOME").unwrap_or_default());
        let out = middle_truncate(&long, 48);
        assert!(out.chars().count() <= 49); // 30 head + … + tail
        assert!(out.contains('…'));
        assert!(out.starts_with(&long[..30]));
    }
}