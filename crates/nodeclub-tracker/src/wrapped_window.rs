//! NodeClub Wrapped window: the card-deck year-in-review experience
//! (setup → highlights → persona reveal → share), following the four-beat
//! structure from the Wrapped research. Branded dark surface per the
//! Wrapped style guide (`wrapped_theme`), opened from the popover footer.
//!
//! State lives on the `WrappedView` entity; click handlers reach it through
//! the thread-local handle (same global-access pattern as the settings
//! window's store), mutate it, and `notify` for a redraw.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::Duration;

use chrono::Datelike;
use gpui::prelude::*;
use gpui::{Div, Pixels, SharedString, div, px};
use nodeclub_core::usage::PiUsage;
use nodeclub_core::wrapped::{self, HighlightKind, WrappedStory};

use crate::{card_png, dashboard, wrapped_theme};

// MARK: - Open / close lifecycle

thread_local! {
    static WRAPPED_WINDOW: RefCell<Option<gpui::AnyWindowHandle>> =
        const { RefCell::new(None) };
    static WRAPPED_VIEW: RefCell<Option<gpui::Entity<WrappedView>>> =
        const { RefCell::new(None) };
}

/// Open the Wrapped window: re-front the existing one, or create it
/// centered. `.regular` activation while open (the deck has buttons),
/// back to `.accessory` on close — same dance as the settings window.
pub fn open(cx: &mut gpui::App) {
    if let Some(handle) = WRAPPED_WINDOW.with(|cell| *cell.borrow()) {
        let _ = handle.update(cx, |_, window, _| {
            window.activate_window();
        });
        cx.activate(true);
        return;
    }

    let story = compute_story(cx);
    let size = gpui::size(px(480.0), px(640.0));
    let origin = centered_origin(cx, size);

    let options = gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds { origin, size })),
        titlebar: Some(gpui::TitlebarOptions {
            title: Some(SharedString::from("Wrapped")),
            ..Default::default()
        }),
        window_background: gpui::WindowBackgroundAppearance::Opaque,
        focus: true,
        show: true,
        kind: gpui::WindowKind::Normal,
        is_movable: true,
        is_resizable: false,
        ..Default::default()
    };

    cx.set_activation_policy(gpui::ActivationPolicy::Regular);
    cx.activate(true);

    let task = cx.open_window(options, move |window, cx| {
        window.activate_window();
        let view = cx.new(|_| WrappedView {
            story: story.clone(),
            page: 0,
            copied: false,
            card_saved: false,
            auto: true,
            epoch: 0,
            scheduled_page: None,
            auto_task: None,
        });
        WRAPPED_VIEW.with(|cell| *cell.borrow_mut() = Some(view.clone()));
        view
    });
    cx.spawn(async move |cx| {
        match task.await {
            Ok(handle) => {
                let handle: gpui::AnyWindowHandle = handle.into();
                WRAPPED_WINDOW.with(|cell| *cell.borrow_mut() = Some(handle));
            }
            Err(e) => eprintln!("failed to open wrapped window: {e}"),
        }
        let _ = cx;
    })
    .detach();
}

/// True while the Wrapped deck window exists (used to keep the launch
/// prompt from stealing focus from an already-open deck).
pub fn is_open() -> bool {
    WRAPPED_WINDOW.with(|cell| cell.borrow().is_some())
}

/// Leave `.regular` activation and drop the singletons. Called from the
/// window's should-close hook.
fn close_cleanup(cx: &mut gpui::App) {
    let had = WRAPPED_WINDOW.with(|cell| cell.borrow_mut().take().is_some());
    WRAPPED_VIEW.with(|cell| cell.borrow_mut().take());
    if had {
        cx.set_activation_policy(gpui::ActivationPolicy::Accessory);
    }
}

fn centered_origin(cx: &gpui::App, size: gpui::Size<Pixels>) -> gpui::Point<Pixels> {
    let Some(display) = cx.displays().into_iter().next() else {
        return gpui::Point::new(px(100.0), px(100.0));
    };
    let bounds = display.bounds();
    gpui::Point::new(
        bounds.origin.x + (bounds.size.width - size.width) / 2.0,
        bounds.origin.y + (bounds.size.height - size.height) / 2.0,
    )
}

/// The story from the live dashboard state, pinned at the current year.
pub fn compute_story(cx: &mut gpui::App) -> WrappedStory {
    let offset = *chrono::Local::now().offset();
    let handle = cx.global::<dashboard::DashboardHandle>().0.clone();
    cx.update_entity(&handle, |dashboard, _| {
        let data = dashboard.data();
        let snapshot = data.combined();
        let history: BTreeMap<String, PiUsage> = data.history.days.clone();
        wrapped::story(
            &snapshot,
            &history,
            wrapped::WrappedScope::Year,
            chrono::Utc::now(),
            offset,
        )
    })
}

// MARK: - View state

/// Page indices: 0 = setup, 1..=highlights.len() = highlight cards,
/// then reveal, then share. Auto-advance (Instagram-style) moves through
/// setup → highlights → reveal on timers; the share page is interactive
/// and stops the autoplay. `epoch` invalidates stale timers after manual
/// navigation; `scheduled_page` dedupes the per-page timer spawn.
struct WrappedView {
    story: WrappedStory,
    page: usize,
    /// "Copied!" feedback on the share card's button.
    copied: bool,
    /// "Saved ✓" feedback on the share card's download button.
    card_saved: bool,
    /// Autoplay on; manual Back pauses it (the user is browsing at their
    /// own pace).
    auto: bool,
    epoch: u64,
    scheduled_page: Option<usize>,
    /// The in-flight autoplay timer; dropped (cancelled) on view drop.
    auto_task: Option<gpui::Task<()>>,
}

impl WrappedView {
    fn total_pages(&self) -> usize {
        1 + self.story.highlights.len() + 2
    }

    /// Millis each page holds before auto-advancing (Instagram Stories
    /// pacing; the reveal lingers — it's the money shot).
    fn page_millis(&self) -> u64 {
        if !self.auto || self.page >= self.total_pages() - 1 {
            return 0; // share page (or paused): interactive, no timer
        }
        match self.page {
            0 => 2_200,                                     // setup
            p if p <= self.story.highlights.len() => 2_800, // highlight cards
            _ => 4_500,                                     // reveal
        }
    }

    /// True when there is no usage data at all: the deck is the start
    /// message alone, no navigation.
    fn is_empty_story(&self) -> bool {
        self.story.highlights.is_empty()
    }

    fn back(&mut self, cx: &mut gpui::Context<Self>) {
        self.auto = false; // browsing manually pauses autoplay
        self.epoch += 1;
        self.scheduled_page = None;
        self.page = self.page.saturating_sub(1);
        self.copied = false;
        cx.notify();
    }

    fn next(&mut self, cx: &mut gpui::Context<Self>) {
        self.epoch += 1;
        self.scheduled_page = None;
        if self.page + 1 < self.total_pages() {
            self.page += 1;
        }
        self.copied = false;
        cx.notify();
    }

    fn copy_summary(&mut self, cx: &mut gpui::Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(self.story.summary.clone()));
        self.copied = true;
        cx.notify();
    }

    /// Rasterize the SVG share card and save it to ~/Downloads (opened in
    /// the default viewer for immediate feedback). Degrades silently —
    /// the text summary stays available.
    fn download_card(&mut self, cx: &mut gpui::Context<Self>) {
        if self.card_saved {
            return;
        }
        let svg = nodeclub_core::wrapped::share_card_svg(&self.story);
        let Some(png) = card_png::render_png(&svg) else {
            return;
        };
        let year = self
            .story
            .scope_label
            .parse::<i32>()
            .unwrap_or_else(|_| chrono::Utc::now().year());
        if card_png::save_and_open(&png, year).is_some() {
            self.card_saved = true;
            cx.notify();
        }
    }

    /// Arm the autoplay timer for the current page (called from render).
    fn schedule_auto(&mut self, cx: &mut gpui::Context<Self>) {
        if self.is_empty_story() || !self.auto || self.scheduled_page == Some(self.page) {
            return;
        }
        self.scheduled_page = Some(self.page);
        let millis = self.page_millis();
        if millis == 0 {
            return; // share page: nothing to advance to
        }
        let epoch = self.epoch;
        // `Context::spawn` hands the closure a WeakEntity of this view +
        // the AsyncApp; the weak update no-ops if the window closed.
        self.auto_task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(millis))
                .await;
            // Weak update: no-ops (Err) if the window closed meanwhile.
            let _ = view.update(cx, |view, cx| {
                // Ignore stale timers (manual navigation since spawn).
                if view.epoch != epoch || !view.auto {
                    return;
                }
                view.page = (view.page + 1).min(view.total_pages() - 1);
                view.scheduled_page = None; // render re-arms for the new page
                cx.notify();
            });
        }));
    }
}

fn with_view(
    cx: &mut gpui::App,
    f: impl FnOnce(&mut WrappedView, &mut gpui::Context<WrappedView>),
) {
    if let Some(handle) = WRAPPED_VIEW.with(|cell| cell.borrow().clone()) {
        handle.update(cx, |view, ctx| f(view, ctx));
    }
}

fn navigate_back(cx: &mut gpui::App) {
    with_view(cx, |view, cx| view.back(cx));
}

fn navigate_next(cx: &mut gpui::App) {
    with_view(cx, |view, cx| view.next(cx));
}

fn copy_summary(cx: &mut gpui::App) {
    with_view(cx, |view, cx| view.copy_summary(cx));
}

fn download_card(cx: &mut gpui::App) {
    with_view(cx, |view, cx| view.download_card(cx));
}

// MARK: - Rendering

impl gpui::Render for WrappedView {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        // Closing via the window chrome: drop the singletons and leave
        // `.regular` activation (settings-window pattern).
        _window.on_window_should_close(cx, |_, cx| {
            close_cleanup(cx);
            true
        });

        // Instagram-style autoplay: arm the timer for this page.
        self.schedule_auto(cx);

        let mut root = div()
            .size_full()
            .bg(wrapped_theme::SURFACE)
            .flex()
            .flex_col();

        let content: Div = if self.is_empty_story() {
            empty_setup_page(&self.story)
        } else {
            match self.page {
                0 => setup_page(&self.story),
                p if p <= self.story.highlights.len() => {
                    highlight_page(&self.story, &self.story.highlights[p - 1])
                }
                p if p == self.story.highlights.len() + 1 => reveal_page(&self.story),
                _ => share_page(&self.story, self.copied, self.card_saved),
            }
        };

        root = root.child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .px(px(36.0))
                .child(content),
        );

        if !self.is_empty_story() {
            root = root.child(nav_bar(self.page, self.total_pages()));
        }
        root
    }
}

// MARK: - Pages (beat 1: setup)

fn setup_page(story: &WrappedStory) -> Div {
    let mut page = div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(14.0))
        .child(
            div()
                .text_size(wrapped_theme::CAPTION)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(wrapped_theme::ACCENT)
                .child("NODECLUB"),
        )
        .child(
            div()
                .text_size(wrapped_theme::TITLE)
                .font_weight(gpui::FontWeight::EXTRA_BOLD)
                .text_color(wrapped_theme::TEXT_PRIMARY)
                .text_align(gpui::TextAlign::Center)
                .child(story.title.clone()),
        );
    if let Some(window) = &story.active_window {
        page = page.child(
            div()
                .text_size(wrapped_theme::LABEL)
                .text_color(wrapped_theme::TEXT_SECONDARY)
                .child(window.clone()),
        );
    }
    page
}

/// No usage yet: the deck is just the start message.
fn empty_setup_page(story: &WrappedStory) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(14.0))
        .child(
            div()
                .text_size(wrapped_theme::CAPTION)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(wrapped_theme::ACCENT)
                .child("NODECLUB"),
        )
        .child(
            div()
                .text_size(wrapped_theme::TITLE)
                .font_weight(gpui::FontWeight::EXTRA_BOLD)
                .text_color(wrapped_theme::TEXT_PRIMARY)
                .text_align(gpui::TextAlign::Center)
                .child(story.title.clone()),
        )
        .child(
            div()
                .text_size(wrapped_theme::LABEL)
                .text_color(wrapped_theme::TEXT_SECONDARY)
                .text_align(gpui::TextAlign::Center)
                .child("Run some agents — your story starts with the first token."),
        )
}

// MARK: - Highlight cards (beat 2)

fn highlight_page(story: &WrappedStory, highlight: &wrapped::WrappedHighlight) -> Div {
    let accent = wrapped_theme::accent_color(highlight.accent);
    let is_numeric = matches!(
        highlight.kind,
        HighlightKind::Tokens
            | HighlightKind::Turns
            | HighlightKind::Sessions
            | HighlightKind::ActiveDays
            | HighlightKind::Streak
            | HighlightKind::PeakHour
    );

    let value = div()
        .text_size(if is_numeric {
            wrapped_theme::HERO
        } else {
            wrapped_theme::NAME
        })
        .font_weight(if is_numeric {
            gpui::FontWeight::EXTRA_BOLD
        } else {
            gpui::FontWeight::BOLD
        })
        .text_color(wrapped_theme::TEXT_PRIMARY)
        .text_align(gpui::TextAlign::Center);
    let value = if is_numeric {
        value
            .font(wrapped_theme::mono())
            .child(highlight.value.clone())
    } else {
        value.child(highlight.value.clone())
    };

    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(16.0))
        .child(
            div()
                .text_size(wrapped_theme::CAPTION)
                .text_color(wrapped_theme::TEXT_TERTIARY)
                .child(story.scope_label.clone()),
        )
        .child(value)
        .child(
            div()
                .text_size(wrapped_theme::LABEL)
                .text_color(wrapped_theme::TEXT_SECONDARY)
                .text_align(gpui::TextAlign::Center)
                .child(highlight.label.clone()),
        )
        // Accent bar under the card content (brand accent semantics).
        .child(div().w(px(48.0)).h(px(4.0)).rounded_full().bg(accent))
}

// MARK: - Persona reveal (beat 3)

fn reveal_page(story: &WrappedStory) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(12.0))
        .child(
            div()
                .text_size(wrapped_theme::LABEL)
                .text_color(wrapped_theme::TEXT_SECONDARY)
                .child("you're"),
        )
        .child(
            // Solid accent panel (the site's Pro-card treatment): the
            // reveal is the moment people post, so it gets the brand
            // surface, not just blue text on black.
            div()
                .w(px(340.0))
                .bg(wrapped_theme::ACCENT)
                .rounded(px(18.0))
                .px(px(24.0))
                .py(px(22.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(wrapped_theme::PERSONA)
                        .font_weight(gpui::FontWeight::EXTRA_BOLD)
                        .text_color(wrapped_theme::TEXT_PRIMARY)
                        .text_align(gpui::TextAlign::Center)
                        .child(story.persona.name()),
                )
                .child(
                    div()
                        .text_size(wrapped_theme::LABEL)
                        .text_color(wrapped_theme::ON_ACCENT)
                        .text_align(gpui::TextAlign::Center)
                        .child(story.persona.tagline()),
                ),
        )
}

// MARK: - Share card (beat 4)

fn share_page(story: &WrappedStory, copied: bool, card_saved: bool) -> Div {
    // The summary renders line-by-line: gpui text does not interpret
    // embedded newlines, so the card lays out each line itself.
    let mut card = div()
        .w(px(340.0))
        .bg(wrapped_theme::SURFACE_PANEL)
        .rounded(px(14.0))
        .border(px(1.0))
        .border_color(wrapped_theme::BORDER)
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(4.0));

    for (i, line) in story.summary.lines().enumerate() {
        let first = i == 0;
        let last = i + 1 == story.summary.lines().count();
        card = card.child(
            div()
                .text_size(wrapped_theme::CAPTION)
                .font_weight(if first {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::NORMAL
                })
                .text_color(if first {
                    wrapped_theme::TEXT_PRIMARY
                } else if last {
                    wrapped_theme::ACCENT
                } else {
                    wrapped_theme::TEXT_SECONDARY
                })
                .child(line.to_string()),
        );
    }

    let copy_label = if copied { "Copied ✓" } else { "Copy summary" };
    let copy_button = div()
        .id("wrapped-copy")
        .cursor_pointer()
        .px(px(18.0))
        .py(px(8.0))
        .rounded_full()
        .bg(if copied {
            wrapped_theme::GREEN
        } else {
            wrapped_theme::ACCENT
        })
        .text_size(px(13.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(wrapped_theme::TEXT_PRIMARY)
        .child(copy_label)
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            copy_summary(cx);
        });

    // The shareable artifact: a PNG poster in ~/Downloads (opened in the
    // default viewer on save).
    let download_label = if card_saved {
        "Saved ✓"
    } else {
        "Download card"
    };
    let download_button = div()
        .id("wrapped-download")
        .cursor_pointer()
        .px(px(18.0))
        .py(px(8.0))
        .rounded_full()
        .border(px(1.0))
        .border_color(if card_saved {
            wrapped_theme::GREEN
        } else {
            wrapped_theme::ACCENT
        })
        .text_size(px(13.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(if card_saved {
            wrapped_theme::GREEN
        } else {
            wrapped_theme::ACCENT
        })
        .child(download_label)
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            download_card(cx);
        });

    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(16.0))
        .child(
            div()
                .text_size(wrapped_theme::CAPTION)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(wrapped_theme::ACCENT)
                .child(story.persona.name()),
        )
        .child(card)
        .child(
            div()
                .flex()
                .gap(px(10.0))
                .child(copy_button)
                .child(download_button),
        )
}

// MARK: - Navigation bar

fn nav_bar(page: usize, total: usize) -> Div {
    let mut dots = div().flex().items_center().gap(px(6.0));
    for i in 0..total {
        dots = dots.child(div().size(px(6.0)).rounded_full().bg(if i == page {
            wrapped_theme::ACCENT
        } else {
            wrapped_theme::BORDER
        }));
    }

    let back: gpui::Stateful<Div> = if page == 0 {
        // Invisible placeholder keeps the dots centered.
        div().id("wrapped-back-slot").w(px(60.0))
    } else {
        div()
            .id("wrapped-back")
            .w(px(60.0))
            .cursor_pointer()
            .text_size(wrapped_theme::LABEL)
            .text_color(wrapped_theme::TEXT_SECONDARY)
            .child("Back")
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                navigate_back(cx);
            })
    };

    let last = page + 1 >= total;
    let next_label = if page == 0 {
        "Begin"
    } else if last {
        "Done"
    } else if page == total - 2 {
        "Share it"
    } else {
        "Next"
    };
    let next_btn = div()
        .id("wrapped-next")
        .cursor_pointer()
        .px(px(18.0))
        .py(px(8.0))
        .rounded_full()
        .bg(wrapped_theme::ACCENT)
        .text_size(px(13.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(wrapped_theme::TEXT_PRIMARY)
        .child(next_label);
    // "Done" closes the window; the should-close hook runs cleanup.
    let next_btn = if last {
        next_btn.on_click(move |_, window, _| {
            window.remove_window();
        })
    } else {
        next_btn.on_click(move |_, _, cx| {
            cx.stop_propagation();
            navigate_next(cx);
        })
    };

    div()
        .flex()
        .items_center()
        .justify_between()
        .px(px(24.0))
        .pt(px(8.0))
        .pb(px(20.0))
        .child(back)
        .child(dots)
        .child(div().w(px(60.0)).flex().justify_end().child(next_btn))
}
