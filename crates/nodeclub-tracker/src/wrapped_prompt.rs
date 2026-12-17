//! The Wrapped prompt: a small "Your Wrapped is ready" popup shown once
//! per launch (after the first scan produces a story), nudging the user
//! into the deck. Instagram-style: the prompt is the invite, the deck is
//! the experience.

use std::cell::RefCell;

use gpui::prelude::*;
use gpui::{SharedString, div, px};

use crate::{wrapped_theme, wrapped_window};

thread_local! {
    static PROMPT_WINDOW: RefCell<Option<gpui::AnyWindowHandle>> =
        const { RefCell::new(None) };
}

/// Open the prompt window (re-fronts if already open). `.regular`
/// activation while open, back to `.accessory` on close — the same dance
/// as the deck and settings windows.
pub fn open(cx: &mut gpui::App) {
    if let Some(handle) = PROMPT_WINDOW.with(|cell| *cell.borrow()) {
        let _ = handle.update(cx, |_, window, _| {
            window.activate_window();
        });
        cx.activate(true);
        return;
    }

    // The prompt teases the deck's title ("Your 2026 with NodeClub")
    // without spoiling the persona reveal.
    let story = wrapped_window::compute_story(cx);

    let size = gpui::size(px(420.0), px(240.0));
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
        cx.new(|_| PromptView { title: story.title })
    });
    cx.spawn(async move |cx| {
        match task.await {
            Ok(handle) => {
                let handle: gpui::AnyWindowHandle = handle.into();
                PROMPT_WINDOW.with(|cell| *cell.borrow_mut() = Some(handle));
            }
            Err(e) => eprintln!("failed to open wrapped prompt: {e}"),
        }
        let _ = cx;
    })
    .detach();
}

fn close_cleanup(cx: &mut gpui::App) {
    let had = PROMPT_WINDOW.with(|cell| cell.borrow_mut().take().is_some());
    if had {
        cx.set_activation_policy(gpui::ActivationPolicy::Accessory);
    }
}

fn centered_origin(cx: &gpui::App, size: gpui::Size<gpui::Pixels>) -> gpui::Point<gpui::Pixels> {
    let Some(display) = cx.displays().into_iter().next() else {
        return gpui::Point::new(px(100.0), px(100.0));
    };
    let bounds = display.bounds();
    gpui::Point::new(
        bounds.origin.x + (bounds.size.width - size.width) / 2.0,
        bounds.origin.y + (bounds.size.height - size.height) / 2.0,
    )
}

struct PromptView {
    /// The deck's title for the current scope ("Your 2026 with NodeClub").
    title: String,
}

impl gpui::Render for PromptView {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        window.on_window_should_close(cx, |_, cx| {
            close_cleanup(cx);
            true
        });

        div()
            .size_full()
            .bg(wrapped_theme::SURFACE)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .px(px(28.0))
            .child(
                div()
                    .text_size(wrapped_theme::CAPTION)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(wrapped_theme::ACCENT)
                    .child("NODECLUB"),
            )
            .child(
                div()
                    .text_size(px(26.0))
                    .font_weight(gpui::FontWeight::EXTRA_BOLD)
                    .text_color(wrapped_theme::TEXT_PRIMARY)
                    .child("Your Wrapped is ready"),
            )
            .child(
                div()
                    .text_size(wrapped_theme::LABEL)
                    .text_color(wrapped_theme::TEXT_SECONDARY)
                    .child(self.title.clone()),
            )
            .child(div().h(px(6.0)))
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(
                        div()
                            .id("prompt-open")
                            .cursor_pointer()
                            .px(px(18.0))
                            .py(px(8.0))
                            .rounded_full()
                            .bg(wrapped_theme::ACCENT)
                            .text_size(px(13.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(wrapped_theme::TEXT_PRIMARY)
                            .child("Open my Wrapped")
                            .on_click(move |_, window, cx| {
                                // Close first: the prompt's close cleanup
                                // drops activation to Accessory, then the
                                // deck re-enters Regular for itself.
                                window.remove_window();
                                wrapped_window::open(cx);
                            }),
                    )
                    .child(
                        div()
                            .id("prompt-later")
                            .cursor_pointer()
                            .px(px(14.0))
                            .py(px(8.0))
                            .text_size(px(13.0))
                            .text_color(wrapped_theme::TEXT_TERTIARY)
                            .child("Not now")
                            .on_click(move |_, window, _| {
                                window.remove_window();
                            }),
                    ),
            )
    }
}
