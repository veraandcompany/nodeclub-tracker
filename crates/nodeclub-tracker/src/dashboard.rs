//! Port of `PiDashboardModel.swift`'s app half (behaviors R1–R6): the
//! dashboard state entity, the re-entrancy guard, the auto-refresh loop,
//! the tray icon swap, and the popover window.
//!
//! `refresh()` runs `core::scan::run` off the UI thread with injected paths
//! and pinned time, then publishes the result together (R1) and logs the
//! per-source detail lines (R6) when verbose logging is on.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use gpui::{
    prelude::*, App, AppContext, Bounds, Context, Entity, Global, Pixels, Point, WindowBounds,
    WindowKind, WindowOptions, div, px, size,
};
use nodeclub_core::logger;
use nodeclub_core::pi_watcher::Status;
use nodeclub_core::scan::{self, ScanAgent, ScanOutput};
use nodeclub_core::usage::UsageSnapshot;

use crate::{macos, settings, tray};

thread_local! {
    /// The live tray handle, registered once from the main thread at launch
    /// and only ever touched from the main thread (entity updates and action
    /// handlers run there). `gpui_tray::Tray` wraps an `Rc`, so it is not
    /// Send; the thread-local keeps that invariant without `unsafe`.
    static TRAY: std::cell::RefCell<Option<gpui_tray::Tray>> = const { std::cell::RefCell::new(None) };
}

/// Fixed at launch; mirrors the plan's `Paths` resolved once from env.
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
            hermes_db_paths: nodeclub_core::hermes::database_urls(&nodeclub_core::hermes::default_home(
                home,
                &|key| std::env::var_os(key),
            )),
        }
    }
}

/// The dashboard state (port of `PiDashboardModel`'s published state).
///
/// `snapshot` is None until the first refresh completes (R2: the UI shows
/// "Loading pi stats…" — phase 3 renders that; the flag exists here).
pub struct Dashboard {
    pub agents: Vec<ScanAgent>,
    pub pi_snapshot: UsageSnapshot,
    pub opencode_snapshot: UsageSnapshot,
    pub hermes_snapshot: UsageSnapshot,
    pub history: nodeclub_core::history::PiUsageHistory,
    pub last_refresh: Option<chrono::DateTime<chrono::Utc>>,
    /// Re-entrancy guard (R3): set for the duration of one scan.
    is_refreshing: bool,
    /// The auto-refresh loop task; GPUI tasks cancel on drop (R4).
    auto_refresh: Option<gpui::Task<()>>,
    /// The currently running interval, so `start` can no-op unchanged.
    running_interval: Option<f64>,
    paths: Arc<Paths>,
    /// Held for phase 3's settings window (interval change, verbose toggle).
    #[allow(dead_code)]
    settings: Arc<settings::AppSettings>,
    log_path: PathBuf,
    /// Whether the tray currently shows the working icon (swap on crossing).
    tray_working: bool,
    /// Set when a scan finished and the tray icon may have crossed the
    /// working threshold; flushed by the `App::observe` seam with `&mut App`.
    pending_tray_swap: bool,
}

impl Dashboard {
    pub fn new(settings: Arc<settings::AppSettings>, log_path: PathBuf) -> Self {
        let home = dirs::home_dir().unwrap_or_default();
        Self {
            agents: Vec::new(),
            pi_snapshot: UsageSnapshot::empty(),
            opencode_snapshot: UsageSnapshot::empty(),
            hermes_snapshot: UsageSnapshot::empty(),
            history: nodeclub_core::history::PiUsageHistory::default(),
            last_refresh: None,
            is_refreshing: false,
            auto_refresh: None,
            running_interval: None,
            paths: Arc::new(Paths::from_home(&home)),
            settings,
            log_path,
            tray_working: false,
            pending_tray_swap: false,
        }
    }

    /// Combined view of the three sources (None until first refresh, R2).
    #[allow(dead_code)] // phase 3's usage section reads this.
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

        self.pi_snapshot = output.pi;
        self.opencode_snapshot = output.opencode;
        self.hermes_snapshot = output.hermes;
        self.history = output.history;
        self.agents = output.agents;
        self.last_refresh = Some(chrono::Utc::now());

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
        self.auto_refresh = Some(cx.spawn(async move |dashboard, cx| loop {
            let _ = dashboard.update(cx, |dashboard, cx| {
                dashboard.refresh(cx);
            });
            cx.background_executor().timer(interval).await;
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

/// Set the verbose flag mirror (called once from `main`).
pub fn set_verbose_flag(enabled: bool) {
    settings::set_verbose_flag(enabled);
}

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
        .effective_refresh_interval();
    dashboard.update(cx, |dashboard, cx| {
        dashboard.start_auto_refresh(interval, cx);
    });
}

// MARK: - Popover (POC-fidelity content until phase 3)

const POPOVER_WIDTH: Pixels = px(340.0);

#[derive(Default)]
pub struct PopoverState {
    window: Option<gpui::AnyWindowHandle>,
}
impl Global for PopoverState {}

/// Toggle the popover (tray click). Phase 3 replaces the POC content and the
/// hide-on-deactivation with the real dashboard view.
pub fn toggle_popover(cx: &mut App) {
    let existing = cx
        .global_mut::<PopoverState>()
        .window
        .take();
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

    let height = px(240.0);
    let mut origin = Point::new(
        (cursor.x - POPOVER_WIDTH / 2.0).max(display_bounds.origin.x),
        display_bounds.origin.y + menu_bar + px(4.0),
    );
    let max_x = display_bounds.origin.x + display_bounds.size.width - POPOVER_WIDTH;
    origin.x = origin.x.min(max_x.max(display_bounds.origin.x));
    let max_y = display_bounds.origin.y + display_bounds.size.height - height;
    origin.y = origin.y.min(max_y.max(display_bounds.origin.y));

    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin,
            size: size(POPOVER_WIDTH, height),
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

    let dashboard = cx.global::<DashboardHandle>().0.clone();
    let task = cx.open_window(
        options,
        move |_, cx| cx.new(|_| PopoverView {
            dashboard: dashboard.clone(),
            did_register_deactivation: false,
        }),
    );
    cx.spawn(async move |cx| {
        match task.await {
            Ok(handle) => {
                let handle: gpui::AnyWindowHandle = handle.into();
                cx.update_global::<PopoverState, _>(|state, _| state.window = Some(handle));
            }
            Err(e) => eprintln!("failed to open popover: {e}"),
        }
    })
    .detach();
}

/// Placeholder dashboard content — real UI arrives in phase 3.
struct PopoverView {
    dashboard: Entity<Dashboard>,
    /// Whether the deactivation observer is already registered (render runs
    /// repeatedly; registering per render would stack subscriptions).
    did_register_deactivation: bool,
}

impl gpui::Render for PopoverView {
    fn render(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        // POC check 4 / U3 seam: close when the popover loses focus *after*
        // it has been focused at least once. A freshly opened window can
        // report inactive before AppKit activates it, so the initial state
        // must not trigger a close. Phase 3 hides instead of destroying.
        if !self.did_register_deactivation {
            self.did_register_deactivation = true;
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

        let dashboard = self.dashboard.read(cx);
        let agents = dashboard.agents.clone();
        let loading = dashboard.last_refresh.is_none();

        let mut root = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .text_size(px(12.0))
            .text_color(gpui::white())
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_size(px(13.0))
                            .child("Agents"),
                    )
                    .when(!agents.is_empty(), |this| {
                        let working = dashboard.working_count();
                        this.when(working > 0, |this| {
                            this.child(
                                div()
                                    .text_color(gpui::rgba(0x30d158ff))
                                    .child(format!("{working} working")),
                            )
                        })
                    }),
            );

        if loading {
            root = root.child(
                div()
                    .text_color(gpui::rgba(0xffffff80))
                    .child("Loading pi stats…"),
            );
        } else if agents.is_empty() {
            root = root.child(
                div()
                    .text_color(gpui::rgba(0xffffff80))
                    .child("No agents detected"),
            );
        } else {
            root = root.children(agents.iter().map(agent_row));
        }

        root.child(
            div()
                .flex()
                .justify_between()
                .child(
                    div()
                        .id("quit")
                        .cursor_pointer()
                        .child("Quit")
                        .on_click(|_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| {
                            cx.quit();
                        }),
                )
                .child(format!("v{}", crate::build_info::short_version())),
        )
    }
}

/// One agent row: dot, project, spacer, status, relative time (U5 at POC
/// fidelity; phase 3 does the real layout).
fn agent_row(agent: &ScanAgent) -> impl gpui::IntoElement {
    let (dot_color, status_text, status_color) = match agent.status {
        Status::Working => (gpui::rgba(0x30d158ff), "working", gpui::rgba(0x30d158ff)),
        Status::Idle => (gpui::rgba(0xffffff66), "idle", gpui::rgba(0xffffff80)),
    };
    let now = chrono::Utc::now();
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .size(px(7.0))
                .rounded_full()
                .bg(dot_color),
        )
        .child(div().flex_1().truncate().child(agent.project.clone()))
        .child(div().text_color(status_color).child(status_text))
        .child(
            div()
                .text_color(gpui::rgba(0xffffff66))
                .child(nodeclub_core::format::relative_time(agent.last_activity, now)),
        )
}

