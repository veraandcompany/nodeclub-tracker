//! NodeClub Wrapped brand palette — the Wrapped style guide as gpui
//! constants. Extracted from nodeclub.ai's production CSS (hex → HSLA, hue
//! 0..1 per gpui convention); full rationale in `notes/wrapped-style-guide.md`.
//!
//! These are branded-artifact colors, not macOS semantic chrome: Wrapped
//! renders identically in light and dark macOS appearance (unlike `theme`,
//! which follows the system for popover/settings chrome).

use gpui::{Font, Hsla, Pixels, px};

use nodeclub_core::wrapped::Accent;

// MARK: - Core brand tokens (site `:root`)

/// `--accent` #2a5bd7 — the NodeClub blue: brand highlights, reveals.
pub const ACCENT: Hsla = hsla(0.619, 0.684, 0.504, 1.0);
/// Light periwinkle tint for secondary text on solid blue panels (the
/// site's Pro-card treatment — white-on-blue needs a softened caption).
pub const ON_ACCENT: Hsla = hsla(0.608, 1.0, 0.91, 1.0);
/// `--accent-hover` #1e46b0 — pressed states, gradient deep stop.
#[allow(dead_code)] // palette reference; not every token is used yet
pub const ACCENT_DEEP: Hsla = hsla(0.621, 0.709, 0.404, 1.0);
/// Secondary bright blue #0b5ce3 (site GPU-cell glow).
#[allow(dead_code)] // palette reference; not every token is used yet
pub const BLUE_BRIGHT: Hsla = hsla(0.604, 0.908, 0.467, 1.0);

// MARK: - Surfaces (dark, appearance-independent)

/// `--foreground` #0a0a0b — the near-black card surface.
pub const SURFACE: Hsla = hsla(0.667, 0.048, 0.041, 1.0);
/// #0f172a slate-900 — panel depth (summary card, insets).
pub const SURFACE_PANEL: Hsla = hsla(0.617, 0.474, 0.112, 1.0);
/// #3f3f46 (site neutral scale) — card borders on dark.
pub const BORDER: Hsla = hsla(0.667, 0.083, 0.263, 1.0);

// MARK: - Celebration accents (site semantics)

/// #22c55e — the site's "online" green: celebration stats (streaks, days).
pub const GREEN: Hsla = hsla(0.395, 0.706, 0.453, 1.0);
/// #f97316 — the site's "full" orange: superlatives only (peak hour).
pub const ORANGE: Hsla = hsla(0.068, 0.950, 0.531, 1.0);

// MARK: - Text on dark

/// White — primary text.
pub const TEXT_PRIMARY: Hsla = hsla(0.0, 0.0, 1.0, 1.0);
/// #a1a1aa zinc-400 — secondary text.
pub const TEXT_SECONDARY: Hsla = hsla(0.667, 0.050, 0.649, 1.0);
/// #71717a — tertiary text / footers.
pub const TEXT_TERTIARY: Hsla = hsla(0.667, 0.039, 0.459, 1.0);

/// Map a core highlight accent to its brand color (style guide §4).
pub fn accent_color(accent: Accent) -> Hsla {
    match accent {
        Accent::Blue => ACCENT,
        Accent::Green => GREEN,
        Accent::Orange => ORANGE,
    }
}

// MARK: - Type scale

/// Card title ("Your 2026 with NodeClub") — site headline weight 800.
pub const TITLE: Pixels = px(30.0);
/// Hero number on a highlight card.
pub const HERO: Pixels = px(54.0);
/// Persona name on the reveal card.
pub const PERSONA: Pixels = px(40.0);
/// Name values on Top model / Top project cards.
pub const NAME: Pixels = px(24.0);
/// Card labels and body.
pub const LABEL: Pixels = px(15.0);
/// Captions, wordmark, summary text.
pub const CAPTION: Pixels = px(12.0);

/// Mono face for data values — the site's terminal aesthetic. Geist Mono
/// is the brand face but isn't guaranteed installed; Menlo ships with every
/// Mac and reads as the same monospace family.
pub fn mono() -> Font {
    Font {
        family: "Menlo".into(),
        ..Font::default()
    }
}

/// Convenience constructor (same as `theme.rs` — gpui 0.3 has no
/// `Hsla::new`).
const fn hsla(h: f32, s: f32, l: f32, a: f32) -> Hsla {
    Hsla { h, s, l, a }
}
