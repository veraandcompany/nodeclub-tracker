//! Port of `PiDashboardModel.swift`'s app half (behaviors R1–R6): the
//! dashboard state entity, the re-entrancy guard, the auto-refresh loop,
//! the tray icon swap, and the popover window.
//!
//! `refresh()` runs `core::scan::run` off the UI thread with injected paths
//! and pinned time, then publishes the result together (R1) and logs the
//! per-source detail lines (R6) when verbose logging is on.

use gpui::{
    App, AppContext, Bounds, Context, Entity, Global, Pixels, Point, WindowBounds, WindowKind,
    WindowOptions, div, prelude::*, px, size,
};
use nodeclub_core::logger;
use nodeclub_core::pi_watcher::Status;
use nodeclub_core::scan::{self, ScanAgent, ScanOutput};
use nodeclub_core::usage::UsageSnapshot;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::{macos, settings, theme, tray};

thread_local! {
    /// The live tray handle, registered once from the main thread at launch
    /// and only ever touched from the main thread (entity updates and action
    /// handlers run there). `gpui_tray::Tray` wraps an `Rc`, so it is not
    /// Send; the thread-local keeps that invariant without `unsafe`.
    static TRAY: std::cell::RefCell<Option<gpui_tray::Tray>> = const { std::cell::RefCell::new(None) };
}

/// Fixed at launch; mirrors the plan's `Paths` resolved once from env.
/// Cloned for the views (provider filter caption, U6) and the scan.
#[derive(Clone)]
pub struct Paths {
    pub sessions_dir: PathBuf,
    pub history_file: PathBuf,
    pub providers: HashSet<String>,
    pub opencode_db: PathBuf,
    pub hermes_db_paths: Vec<PathBuf>,
}

impl Paths {
    pub fn from_home(home: &Path) -> Self {
        let (sessions_dir, _data_dir, opencode_db) = crate::paths::scan_sources(home);
        Self {
            sessions_dir,
            history_file: crate::paths::history_file(home),
            providers: nodeclub_core::pi_reader::providers_from_env(&|key| std::env::var_os(key)),
            opencode_db,
            hermes_db_paths: nodeclub_core::hermes::database_urls(
                &nodeclub_core::hermes::default_home(home, &|key| std::env::var_os(key)),
            ),
        }
    }
}

/// The dashboard state (port of `PiDashboardModel`'s published state).
///
/// `snapshot` is None until the first refresh completes (R2: the UI shows
/// "Loading pi stats…" — phase 3 renders that; the flag exists here).
pub struct Dashboard {
    data: DashboardData,
    /// Re-entrancy guard (R3): set for the duration of one scan.
    is_refreshing: bool,
    /// The auto-refresh loop task; GPUI tasks cancel on drop (R4).
    auto_refresh: Option<gpui::Task<()>>,
    /// The currently running interval, so `start` can no-op unchanged.
    running_interval: Option<f64>,
    paths: Arc<Paths>,
    log_path: PathBuf,
    /// Whether the tray currently shows the working icon (swap on crossing).
    tray_working: bool,
    /// Set when a scan finished and the tray icon may have crossed the
    /// working threshold; flushed by the `App::observe` seam with `&mut App`.
    pending_tray_swap: bool,
}

/// The published view state, cloned out of `Dashboard` for rendering.
///
/// `Default` yields the pre-first-refresh state (R2: the UI shows
/// "Loading pi stats…" until `last_refresh` is set).
#[derive(Clone)]
pub struct DashboardData {
    pub agents: Vec<ScanAgent>,
    pub pi_snapshot: UsageSnapshot,
    pub opencode_snapshot: UsageSnapshot,
    pub hermes_snapshot: UsageSnapshot,
    pub history: nodeclub_core::history::PiUsageHistory,
    pub last_refresh: Option<chrono::DateTime<chrono::Utc>>,
}

impl Default for DashboardData {
    fn default() -> Self {
        Self {
            agents: Vec::new(),
            pi_snapshot: UsageSnapshot::empty(),
            opencode_snapshot: UsageSnapshot::empty(),
            hermes_snapshot: UsageSnapshot::empty(),
            history: nodeclub_core::history::PiUsageHistory::default(),
            last_refresh: None,
        }
    }
}

impl DashboardData {
    /// Combined view of the three sources (R2: empty until first refresh).
    pub fn combined(&self) -> UsageSnapshot {
        UsageSnapshot::merged(&[
            self.pi_snapshot.clone(),
            self.opencode_snapshot.clone(),
            self.hermes_snapshot.clone(),
        ])
    }

    pub fn working_count(&self) -> usize {
        self.agents
            .iter()
            .filter(|agent| agent.status == Status::Working)
            .count()
    }
}

impl Dashboard {
    /// A clone of the published state for the views.
    pub fn data(&self) -> DashboardData {
        self.data.clone()
    }

    pub fn new(paths: Arc<Paths>, log_path: PathBuf) -> Self {
        Self {
            data: DashboardData {
                pi_snapshot: UsageSnapshot::empty(),
                opencode_snapshot: UsageSnapshot::empty(),
                hermes_snapshot: UsageSnapshot::empty(),
                ..Default::default()
            },
            is_refreshing: false,
            auto_refresh: None,
            running_interval: None,
            paths,
            log_path,
            tray_working: false,
            pending_tray_swap: false,
        }
    }

    /// Combined view of the three sources (None until first refresh, R2).
    #[allow(dead_code)] // phase 3's usage section reads this.
    pub fn combined(&self) -> UsageSnapshot {
        self.data.combined()
    }

    pub fn working_count(&self) -> usize {
        self.data.working_count()
    }

    /// Verbose-gated log line (R6/R8). The flag is the process-wide mirror
    /// the settings toggle writes (S5), not a per-call UserDefaults read.
    fn log(&self, message: &str) {
        if settings::verbose_enabled() {
            logger::append_line(
                logger::Level::Info,
                message,
                &self.log_path,
                chrono::Utc::now(),
                chrono::Local::now().offset().to_owned(),
            );
        }
    }

    /// One full refresh (R1): guard, scan off the UI thread, publish.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.is_refreshing {
            self.log("refresh: skipped, one already in flight");
            return;
        }
        self.is_refreshing = true;

        let paths = Arc::clone(&self.paths);
        let started = Instant::now();
        let now = chrono::Utc::now();
        let day_offset = chrono::Local::now().offset().to_owned();

        cx.spawn(async move |dashboard: gpui::WeakEntity<Self>, cx| {
            // The scan runs on a background thread. Paths are owned clones
            // (ScanInputs borrows them), so the closure captures owned data.
            let output = cx
                .background_executor()
                .spawn(async move {
                    let inputs = scan::ScanInputs {
                        sessions_dir: &paths.sessions_dir,
                        history_file: &paths.history_file,
                        providers: &paths.providers,
                        opencode_db: &paths.opencode_db,
                        hermes_db_paths: &paths.hermes_db_paths,
                        now,
                        day_offset,
                    };
                    scan::run(&inputs)
                })
                .await;

            let _ = dashboard.update(cx, |dashboard, cx| {
                dashboard.publish(output);
                dashboard.is_refreshing = false;
                dashboard.log(&format!(
                    "refresh: done in {} ms",
                    started.elapsed().as_millis()
                ));
                cx.notify();
            });
        })
        .detach();
    }

    /// Publish one scan result: state, R6 per-source log lines, and the
    /// tray icon swap on a working-count crossing.
    fn publish(&mut self, output: ScanOutput) {
        self.log(&scan::source_log_line("pi", &output.pi));
        self.log(&scan::source_log_line("opencode", &output.opencode));
        self.log(&scan::source_log_line("hermes", &output.hermes));
        self.log(&scan::agents_log_line(&output.agents));

        self.data = DashboardData {
            agents: output.agents,
            pi_snapshot: output.pi,
            opencode_snapshot: output.opencode,
            hermes_snapshot: output.hermes,
            history: output.history,
            last_refresh: Some(chrono::Utc::now()),
        };

        self.request_tray_swap();
    }

    /// Icon swap on idle/working crossings only (plan's tray design). The
    /// swap is deferred to an `App::observe` on this entity (registered at
    /// launch), which runs with `&mut App` on the main thread — no `unsafe`
    /// upcast needed.
    fn request_tray_swap(&mut self) {
        self.pending_tray_swap = true;
    }

    /// Run one pending icon swap; called from the tray observer with `App`.
    pub fn flush_tray_swap(&mut self, cx: &mut App) {
        if !std::mem::take(&mut self.pending_tray_swap) {
            return;
        }
        let working = self.working_count() > 0;
        if working == self.tray_working {
            return;
        }
        let Some(icon) = tray::build_tray_icon(working).ok() else {
            return;
        };
        TRAY.with(|tray| {
            if let Some(tray) = tray.borrow().as_ref() {
                let _ = tray.set_icon(icon, cx);
            }
        });
        // Record after the attempted swap so a failure retries next scan.
        self.tray_working = working;
    }

    /// Start auto-refresh (R4): refresh immediately, then sleep; changing
    /// the interval stops and restarts so it refreshes immediately.
    pub fn start_auto_refresh(&mut self, interval_seconds: f64, cx: &mut Context<Self>) {
        if self.running_interval == Some(interval_seconds) {
            return;
        }
        self.stop_auto_refresh(cx);
        self.running_interval = Some(interval_seconds);
        self.log(&format!(
            "auto-refresh: starting (interval: {} seconds)",
            interval_seconds
        ));

        let interval = Duration::from_secs_f64(interval_seconds);
        self.auto_refresh = Some(cx.spawn(async move |dashboard, cx| {
            loop {
                let _ = dashboard.update(cx, |dashboard, cx| {
                    dashboard.refresh(cx);
                });
                cx.background_executor().timer(interval).await;
            }
        }));
    }

    /// Stop the auto-refresh loop; GPUI tasks cancel on drop.
    pub fn stop_auto_refresh(&mut self, cx: &mut Context<Self>) {
        self.auto_refresh = None;
        self.running_interval = None;
        let _ = cx;
    }
}

/// Register the tray at launch (main thread only).
pub fn register_tray(tray: gpui_tray::Tray) {
    TRAY.with(|cell| *cell.borrow_mut() = Some(tray));
}

/// Global holding the dashboard entity for the popover toggle.
pub struct DashboardHandle(pub Entity<Dashboard>);
impl Global for DashboardHandle {}

/// Global holding the resolved scan paths for the views (U6 caption).
pub struct DashboardPaths(pub Arc<Paths>);
impl Global for DashboardPaths {}

/// Launch the auto-refresh loop with the stored interval, and wire the
/// tray-icon observer (entity notification → `flush_tray_swap` with `App`).
pub fn start(dashboard: Entity<Dashboard>, cx: &mut App) {
    // Tray swaps: publish() only flags; this observer does the actual
    // set_icon call, which needs &mut App (main thread by construction).
    let observed = dashboard.clone();
    cx.observe(&observed, |dashboard, cx| {
        dashboard.update(cx, |dashboard, cx| {
            dashboard.flush_tray_swap(cx);
        });
    })
    .detach();

    let interval = cx
        .global::<crate::AppSettingsStore>()
        .0
        .lock()
        .map(|stored| stored.effective_refresh_interval())
        .unwrap_or(settings::DEFAULT_REFRESH_INTERVAL);
    dashboard.update(cx, |dashboard, cx| {
        dashboard.start_auto_refresh(interval, cx);
    });
}

// MARK: - Popover (phase 3: U3, U10, R5)

#[derive(Default)]
pub struct PopoverState {
    window: Option<gpui::AnyWindowHandle>,
}
impl Global for PopoverState {}

/// Toggle the popover (tray click). Opening triggers a refresh (R5).
pub fn toggle_popover(cx: &mut App) {
    let existing = cx.global_mut::<PopoverState>().window.take();
    if let Some(window) = existing {
        let _ = window.update(cx, |_, window, _| {
            window.remove_window();
        });
        return;
    }

    let cursor = macos::cursor_screen_position();
    let display = cx
        .displays()
        .into_iter()
        .find(|d| {
            let b = d.bounds();
            cursor.x >= b.origin.x && cursor.x < b.origin.x + b.size.width
        })
        .or_else(|| cx.displays().into_iter().next());
    let Some(display) = display else {
        return;
    };
    let display_bounds = display.bounds();
    let menu_bar = display_bounds.size.height - display.visible_bounds().size.height;

    let dashboard = cx.global::<DashboardHandle>().0.clone();
    let height = popover_height(
        display.visible_bounds().size.height.as_f32(),
        &dashboard,
        cx,
    );
    let mut origin = Point::new(
        (cursor.x - theme::POPOVER_WIDTH / 2.0).max(display_bounds.origin.x),
        display_bounds.origin.y + menu_bar + px(4.0),
    );
    let max_x = display_bounds.origin.x + display_bounds.size.width - theme::POPOVER_WIDTH;
    origin.x = origin.x.min(max_x.max(display_bounds.origin.x));
    let max_y = display_bounds.origin.y + display_bounds.size.height - height;
    origin.y = origin.y.min(max_y.max(display_bounds.origin.y));

    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin,
            size: size(theme::POPOVER_WIDTH, height),
        })),
        titlebar: None,
        window_background: gpui::WindowBackgroundAppearance::Blurred,
        focus: true,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        ..Default::default()
    };

    let task = cx.open_window(options, |_, cx| {
        cx.new(|_| PopoverView {
            did_register: false,
            last_height: None,
        })
    });
    cx.spawn(async move |cx| match task.await {
        Ok(handle) => {
            let handle: gpui::AnyWindowHandle = handle.into();
            cx.update_global::<PopoverState, _>(|state, _| state.window = Some(handle));
        }
        Err(e) => eprintln!("failed to open popover: {e}"),
    })
    .detach();

    // R5: each popover open triggers a refresh.
    dashboard.update(cx, |dashboard, cx| {
        dashboard.refresh(cx);
    });
}

/// U3 sizing: content height up to `max(320, 0.75 × visibleFrame.height)`,
/// plus divider + footer. Computed from pinned row metrics (GPUI 0.3.16 has
/// no size-to-content — the phase-0 open question's computed fallback).
fn popover_height(visible_frame_height: f32, dashboard: &Entity<Dashboard>, cx: &App) -> Pixels {
    let content = dashboard.read_with(cx, |dashboard, _| {
        crate::dashboard_view::estimated_dashboard_height(&dashboard.data())
    });
    let cap = px((320.0f32).max(visible_frame_height * 0.75));
    let content = content.min(cap);
    let chrome = crate::dashboard_view::popover_chrome_height();
    // The update row (offer / busy / error) adds chrome while visible.
    let chrome = if update_row_visible(cx) {
        chrome + crate::updater::ROW_HEIGHT
    } else {
        chrome
    };
    (content + chrome).max(px(120.0))
}

/// Whether the popover's update row is showing (offer, busy, or error).
fn update_row_visible(cx: &App) -> bool {
    cx.global::<crate::updater::UpdateStore>()
        .0
        .lock()
        .map(|state| state.row_visible())
        .unwrap_or(false)
}

/// The popover content: scrollable dashboard (U4–U9) + divider + footer
/// (U10). Closes on deactivation after the first activation.
struct PopoverView {
    did_register: bool,
    /// Last height the window was sized to, so content changes resize it
    /// once instead of every frame.
    last_height: Option<Pixels>,
}

impl gpui::Render for PopoverView {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> impl gpui::IntoElement {
        if !self.did_register {
            self.did_register = true;
            // Close when the popover loses focus after being focused (the
            // freshly opened window can report inactive before AppKit
            // activates it, so the first observation must not close).
            let mut seen_active = false;
            cx.observe_window_activation(window, move |_, window, cx| {
                if window.is_window_active() {
                    seen_active = true;
                } else if seen_active {
                    window.remove_window();
                    cx.global_mut::<PopoverState>().window = None;
                }
            })
            .detach();
        }

        let theme = theme::Theme::for_appearance(window.appearance());
        let usage_period = cx
            .global::<crate::AppSettingsStore>()
            .0
            .lock()
            .map(|stored| stored.usage_period)
            .unwrap_or_default();
        let providers = cx.global::<crate::dashboard::DashboardPaths>().0.clone();
        let dashboard_handle = cx.global::<DashboardHandle>().0.clone();
        let data = dashboard_handle.read_with(cx, |dashboard, _| dashboard.data());

        // Resize the window when the computed content height changes (data
        // updates, period switches) — capped like the initial sizing.
        let visible_height: f32 = window
            .display(cx)
            .map(|display| display.visible_bounds().size.height.as_f32())
            .unwrap_or(800.0);
        let height = popover_height(visible_height, &dashboard_handle, cx);
        if self.last_height != Some(height) {
            self.last_height = Some(height);
            if let gpui::WindowBounds::Windowed(bounds) = window.window_bounds()
                && bounds.size.height != height
            {
                window.resize(size(theme::POPOVER_WIDTH, height));
            }
        }

        let content =
            crate::dashboard_view::dashboard_view(&theme, &data, usage_period, &providers);

        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .text_color(theme.label_primary)
            // GPUI's Blurred backdrop is transparent; paint a near-opaque
            // fill so text stays readable over any wallpaper.
            .bg(theme.popover_background);

        // Scrollable content (U3).
        root = root.child(
            // `.id()` upgrades the Div to a Stateful element, which is the
            // only kind gpui 0.3.x lets carry scroll overflow.
            div()
                .id("popover-scroll")
                .flex_1()
                .overflow_y_scroll()
                .child(content),
        );

        // Update row (offer / busy / error) above the divider; the row and
        // its height are gated by the same `row_visible` flag.
        let update_state = cx
            .global::<crate::updater::UpdateStore>()
            .0
            .lock()
            .ok()
            .filter(|state| state.row_visible())
            .map(|state| state.clone());
        if let Some(state) = update_state {
            root = root.child(crate::updater::row_view(&state, &theme));
        }

        // Divider (U3).
        root = root.child(div().h(px(1.0)).bg(theme.separator));

        // Footer (U10): version, spacer, Quit, gear.
        root = root.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(12.0))
                .pb(px(12.0))
                .pt(px(4.0))
                .child(
                    div()
                        .id("footer-version")
                        .flex_1()
                        .cursor_pointer()
                        .text_size(theme::CAPTION_2)
                        .text_color(theme.label_tertiary)
                        .tooltip(|_, cx| cx.new(|_| TooltipLabel("Check for Updates…")).into())
                        .child(format!(
                            "{} {} ({})",
                            crate::build_info::NAME,
                            crate::build_info::short_version(),
                            crate::build_info::build()
                        ))
                        .on_click(|_, _, cx| {
                            cx.dispatch_action(&crate::actions::CheckForUpdates);
                        }),
                )
                .child(
                    div()
                        .id("footer-wrapped")
                        .cursor_pointer()
                        .px(px(9.0))
                        .py(px(3.0))
                        .rounded_full()
                        .bg(crate::wrapped_theme::ACCENT)
                        .text_size(theme::CAPTION)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(crate::wrapped_theme::TEXT_PRIMARY)
                        .tooltip(|_, cx| cx.new(|_| TooltipLabel("Your NodeClub Wrapped")).into())
                        .child("✦ Wrapped")
                        .on_click(|_, _, cx| {
                            cx.dispatch_action(&crate::actions::OpenWrapped);
                        }),
                )
                .child(
                    div()
                        .id("footer-quit")
                        .cursor_pointer()
                        .text_size(theme::CAPTION)
                        .text_color(theme.label_secondary)
                        .tooltip(|_, cx| cx.new(|_| TooltipLabel("Quit NodeClub Tracker")).into())
                        .child("Quit")
                        .on_click(|_, _, cx| {
                            cx.quit();
                        }),
                )
                .child(
                    div()
                        .id("footer-gear")
                        .cursor_pointer()
                        .text_size(theme::CAPTION)
                        .text_color(theme.label_secondary)
                        .tooltip(|_, cx| cx.new(|_| TooltipLabel("Settings…")).into())
                        .child("⚙")
                        .on_click(|_, _, cx| {
                            cx.dispatch_action(&crate::actions::OpenSettings);
                        }),
                ),
        );
        root
    }
}

/// Minimal tooltip view (U10 accessibility labels double as hover hints).
/// Same backdrop treatment as the chart tooltips: gpui sizes to content,
/// the view paints the charcoal background.
pub(crate) struct TooltipLabel(pub(crate) &'static str);

impl gpui::Render for TooltipLabel {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        _: &mut Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::WindowAppearance;
        let background = match window.appearance() {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => gpui::Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.28,
                a: 1.0,
            },
            _ => gpui::Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.16,
                a: 1.0,
            },
        };
        div()
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(5.0))
            .bg(background)
            .text_size(px(11.0))
            .text_color(gpui::white())
            .child(self.0)
    }
}
