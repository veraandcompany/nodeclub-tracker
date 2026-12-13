//! Phase-0 POC for the GPUI migration (see notes/gpui-migration-plan.md).
//!
//! Proves the riskiest platform hooks before the port starts:
//! 1. Menu-less tray; primary click toggles a borderless blurred PopUp window.
//! 2. `.accessory` activation policy (no Dock icon) — via GPUI's native
//!    `App::set_activation_policy`, no objc2 hook needed on gpui-pre 0.3.16.
//! 3. Cursor-anchored placement clamped to the display's bounds.
//! 4. Hide on deactivation.
//! 5. Template icon in both menu-bar appearances (built into gpui-tray 0.3).
//! 6. Icon swap from a timer (idle/working).
//! 7. A 340-wide window sized to fixed content (height-to-content later).
//! 8. System font rendering.
//!
//! This is deliberately throwaway: it will be replaced by the real
//! `nodeclub-tracker` app in phase 2. Run with `cargo run -p nodeclub-tracker`.

mod icon;

use gpui::{
    prelude::*, AnyWindowHandle, App, AsyncApp, Bounds, Global, Pixels, Point, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, actions, div, px, size,
};
use gpui_platform::application;
use gpui_tray::{Icon, Tray};
use nodeclub_core::pi_watcher::{self, PiAgent, Status};

actions!(poc, [TogglePopover, Quit]);

const POPOVER_WIDTH: Pixels = px(340.0);
const AGENT_REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(10);

fn main() {
    application()
        .with_quit_mode(gpui::QuitMode::Explicit)
        .run(|cx: &mut App| {
            // POC check 2: menu-bar-only app, no Dock icon.
            cx.set_activation_policy(gpui::ActivationPolicy::Accessory);

            cx.set_global(Popover::default());
            cx.set_global(Agents::default());
            cx.set_global(WorkingFlag(false));
            cx.on_action(|_: &TogglePopover, cx| toggle_popover(cx));
            cx.on_action(|_: &Quit, cx| cx.quit());

            let tray = Tray::builder()
                // POC checks 5 + 8: 18pt @2x template icon, adapts to the
                // menu-bar appearance automatically.
                .icon(
                    Icon::from_rgba(icon::terminal_icon_rgba(false), 36, 36)
                        .scale_factor(2.0)
                        .template(true)
                        .build()
                        .expect("valid icon"),
                )
                .tooltip("NodeClub Tracker POC")
                // POC check 1: no menu; primary click fires this action.
                .on_activate(TogglePopover)
                .build(cx)
                .expect("tray builds");
            cx.set_global(TrayHolder(tray));

            // Agent detection: refresh now, then on a timer (mirrors the
            // real app's refresh loop; the plan pins 20 s, POC uses 10 s so
            // status changes are visible quickly).
            refresh_agents(cx);
            start_agent_refresh_loop(cx);
        });
}

struct TrayHolder(#[allow(dead_code)] Tray);
impl Global for TrayHolder {}

/// Global holding the latest pi agent scan.
#[derive(Default)]
struct Agents(Vec<PiAgent>);
impl Global for Agents {}

/// Whether the tray currently shows the working icon (swap on crossing).
#[derive(Default)]
struct WorkingFlag(bool);
impl Global for WorkingFlag {}

/// Estimated content height for the popover (POC stand-in for measurement —
/// GPUI has no size-to-content; phase 3 either computes per-section heights
/// or measures via layout). Rows: header + agents + note + footer + padding.
fn popover_height(agents: &[PiAgent]) -> Pixels {
    let rows = agents.len() as f32;
    px(190.0 + rows * 24.0).max(px(240.0))
}

/// Scan the pi sessions dir off the UI thread and republish the result.
fn refresh_agents(cx: &mut App) {
    cx.spawn(async move |cx| {
        let agents = cx.background_executor().spawn(scan_agents()).await;
        apply_agent_scan(cx, agents);
    })
    .detach();
}

fn start_agent_refresh_loop(cx: &mut App) {
    cx.spawn(async move |cx| loop {
        cx.background_executor()
            .timer(AGENT_REFRESH_INTERVAL)
            .await;
        let agents = cx.background_executor().spawn(scan_agents()).await;
        apply_agent_scan(cx, agents);
    })
    .detach();
}

/// Publish a scan result: agent list, tray icon swap (POC check 6), and
/// popover resize to the new content height (POC check 7).
fn apply_agent_scan(cx: &mut AsyncApp, agents: Vec<PiAgent>) {
    eprintln!("poc: {} agents detected", agents.len());
    cx.update_global::<Agents, _>(|state, _| state.0 = agents.clone());

    let working = agents.iter().any(|agent| agent.status == Status::Working);
    let previous = cx.read_global::<WorkingFlag, bool>(|flag, _| flag.0);
    cx.update_global::<WorkingFlag, _>(|flag, _| flag.0 = working);
    if previous != working {
        eprintln!("poc: tray icon swap -> {}", if working { "working" } else { "idle" });
        if let Ok(icon) = Icon::from_rgba(icon::terminal_icon_rgba(working), 36, 36)
            .scale_factor(2.0)
            .template(true)
            .build()
        {
            cx.update_global::<TrayHolder, _>(|holder, cx| {
                let _ = holder.0.set_icon(icon, cx);
            });
        }
    }

    let height = popover_height(&agents);
    cx.update_global::<Popover, _>(|state, cx| {
        if let Some(handle) = state.0 {
            let _ = handle.update(cx, |_, window, _| {
                window.resize(size(POPOVER_WIDTH, height));
            });
        }
    });

    cx.refresh();
}

/// Pure core scan; injected env + injected now (core design rules).
async fn scan_agents() -> Vec<PiAgent> {
    let home = dirs::home_dir().unwrap_or_default();
    let sessions_dir = pi_watcher::default_sessions_dir(&home, &|key| std::env::var_os(key));
    pi_watcher::find_agents_default_windows(&sessions_dir, std::time::SystemTime::now())
}

/// Global holding the live popover window, if any.
#[derive(Default)]
struct Popover(Option<AnyWindowHandle>);
impl Global for Popover {}

fn toggle_popover(cx: &mut App) {
    let state = cx.global_mut::<Popover>();
    if let Some(handle) = state.0.take() {
        // POC simplification: close/recreate instead of hide + reposition.
        // The real app hides (not destroys) and repositions; the window API
        // for that is verified in the POC but kept simpler here.
        let _ = handle.update(cx, |_, window, _| {
            window.remove_window();
        });
        return;
    }

    // POC check 3: anchor at the cursor x-position, just below the menu bar,
    // clamped to the display that contains the cursor.
    let cursor = cursor_screen_position();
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

    let height = popover_height(&cx.global::<Agents>().0);
    let mut origin = Point::new(
        (cursor.x - POPOVER_WIDTH / 2.0).max(display_bounds.origin.x),
        display_bounds.origin.y + menu_bar + px(4.0),
    );
    // Clamp so the window stays on-screen.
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
        window_background: WindowBackgroundAppearance::Blurred,
        focus: true,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        ..Default::default()
    };

    let task = cx.open_window(options, |_, cx| cx.new(|_| PopoverView::new()));
    cx.spawn(async move |cx| {
        match task.await {
            Ok(handle) => {
                cx.update_global::<Popover, _>(|state, _| state.0 = Some(handle.into()));
            }
            Err(e) => eprintln!("poc: failed to open popover: {e}"),
        }
    })
    .detach();
}

/// Cursor position in GPUI screen coordinates (origin top-left of the main
/// display). AppKit's `mouseLocation` is origin bottom-left; convert using
/// the main screen's full height.
#[cfg(target_os = "macos")]
fn cursor_screen_position() -> Point<Pixels> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSEvent, NSScreen};
    let loc = NSEvent::mouseLocation();
    let main_height = MainThreadMarker::new()
        .and_then(|mtm| NSScreen::mainScreen(mtm))
        .map(|screen| screen.frame().size.height as f32)
        .unwrap_or(0.0);
    Point::new(px(loc.x as f32), px(main_height - loc.y as f32))
}

#[cfg(not(target_os = "macos"))]
fn cursor_screen_position() -> Point<Pixels> {
    // Linux/Windows placement lands in phase 5; park the POC on the primary
    // display rather than pulling in a cursor API now.
    Point::new(px(400.0), px(30.0))
}

/// POC check 6 timer variant removed: the icon now swaps from real
/// working-count crossings in `apply_agent_scan`, which is the plan's design.

/// Placeholder dashboard content — real UI arrives in phase 3.
struct PopoverView {
    did_register_activation: bool,
    #[allow(dead_code)]
    activation_subscription: Option<gpui::Subscription>,
}

impl PopoverView {
    fn new() -> Self {
        Self {
            did_register_activation: false,
            activation_subscription: None,
        }
    }
}

impl Render for PopoverView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        if !self.did_register_activation {
            self.did_register_activation = true;
            // POC check 4: close when the popover loses focus. The real app
            // hides instead; the observer seam is what matters here.
            self.activation_subscription = Some(cx.observe_window_activation(window, |_, window, cx| {
                if !window.is_window_active() {
                    window.remove_window();
                    cx.global_mut::<Popover>().0 = None;
                }
            }));
        }
        let agents = cx.global::<Agents>().0.clone();
        let working_count = agents
            .iter()
            .filter(|agent| agent.status == Status::Working)
            .count();
        div()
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
                    .when(working_count > 0, |this| {
                        this.child(
                            div()
                                .text_color(gpui::rgba(0x30d158ff))
                                .child(format!("{working_count} working")),
                        )
                    }),
            )
            .when(agents.is_empty(), |this| {
                this.child(
                    div()
                        .text_color(gpui::rgba(0xffffff80))
                        .child("No agents detected"),
                )
            })
            .children(agents.iter().map(agent_row))
            .child(
                div()
                    .text_color(gpui::rgba(0xffffff80))
                    .child("POC: tray + PopUp window"),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(
                        div()
                            .id("quit")
                            .cursor_pointer()
                            .child("Quit")
                            .on_click(|_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                                cx.quit();
                            }),
                    )
                    .child("340 × auto"),
            )
    }
}

/// One agent row: dot, project, spacer, status, relative time.
/// Mirrors the 0.5.0 row layout (U5) at POC fidelity.
fn agent_row(agent: &PiAgent) -> impl IntoElement {
    let (dot_color, status_text, status_color) = match agent.status {
        Status::Working => (gpui::rgba(0x30d158ff), "working", gpui::rgba(0x30d158ff)),
        Status::Idle => (gpui::rgba(0xffffff66), "idle", gpui::rgba(0xffffff80)),
    };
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
                .child(relative_time(agent.last_activity)),
        )
}

/// Minimal port of the Swift relative-time rules (A11): < 45 s just now,
/// < 60 min Nm ago (min 1), < 24 h Nh ago, else Nd ago.
fn relative_time(last_activity: std::time::SystemTime) -> String {
    let age = std::time::SystemTime::now()
        .duration_since(last_activity)
        .unwrap_or_default()
        .as_secs();
    if age < 45 {
        "just now".to_string()
    } else if age < 3600 {
        format!("{}m ago", (age / 60).max(1))
    } else if age < 86_400 {
        format!("{}h ago", age / 3600)
    } else {
        format!("{}d ago", age / 86_400)
    }
}