//! Phase 3 theme: macOS semantic color tokens (light + dark) and the type
//! scale, per the master plan. The popover renders over a vibrant material,
//! so colors are taken with the same alpha semantics as SwiftUI's semantic
//! colors (label/secondary/tertiary, systemGreen, separator, secondary at
//! 40%/50%) rather than opaque literals.
//!
//! Reference-screenshot sampling is still pending (phase-0 step 3); these
//! values are the documented macOS system palette equivalents.

use gpui::{Hsla, Pixels, WindowAppearance, px};

/// All color tokens for one appearance.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub label_primary: Hsla,
    pub label_secondary: Hsla,
    pub label_tertiary: Hsla,
    /// systemGreen (U5/U8: working dots, "N working", today's bar).
    pub green: Hsla,
    /// Color.secondary at 50% (U5 idle dot).
    pub secondary_50: Hsla,
    /// Color.secondary at 40% (U8 non-today bars).
    pub secondary_40: Hsla,
    /// Divider between content and footer (U3).
    pub separator: Hsla,
    /// Selected segment background in the Today/Month/Year control (U6).
    pub segment_selected_bg: Hsla,
    /// Toggle track when on (systemGreen) / off (quaternary fill).
    pub toggle_track_on: Hsla,
    pub toggle_track_off: Hsla,
    pub toggle_knob: Hsla,
    /// Popover backdrop. GPUI's Blurred window leaves the backdrop
    /// transparent, so the root view paints a near-opaque fill (the blur
    /// shows through faintly).
    pub popover_background: Hsla,
    /// Solid backdrop for the opaque settings window.
    pub window_background: Hsla,
}

const LIGHT: Theme = Theme {
    label_primary: hsla(0.0, 0.0, 0.0, 1.0),
    label_secondary: hsla(0.0, 0.0, 0.0, 0.5),
    label_tertiary: hsla(0.0, 0.0, 0.0, 0.26),
    green: SYSTEM_GREEN_LIGHT,
    secondary_50: hsla(0.0, 0.0, 0.0, 0.25),
    secondary_40: hsla(0.0, 0.0, 0.0, 0.2),
    separator: hsla(0.0, 0.0, 0.0, 0.12),
    segment_selected_bg: hsla(0.0, 0.0, 1.0, 1.0),
    toggle_track_on: SYSTEM_GREEN_LIGHT,
    toggle_track_off: hsla(0.0, 0.0, 0.0, 0.16),
    toggle_knob: hsla(0.0, 0.0, 1.0, 1.0),
    popover_background: hsla(0.0, 0.0, 0.96, 0.92),
    window_background: hsla(0.0, 0.0, 0.93, 1.0),
};

const DARK: Theme = Theme {
    label_primary: hsla(0.0, 0.0, 1.0, 1.0),
    label_secondary: hsla(0.0, 0.0, 1.0, 0.55),
    label_tertiary: hsla(0.0, 0.0, 1.0, 0.25),
    green: SYSTEM_GREEN_DARK,
    secondary_50: hsla(0.0, 0.0, 1.0, 0.25),
    secondary_40: hsla(0.0, 0.0, 1.0, 0.2),
    separator: hsla(0.0, 0.0, 1.0, 0.12),
    segment_selected_bg: hsla(0.0, 0.0, 1.0, 0.17),
    toggle_track_on: SYSTEM_GREEN_DARK,
    toggle_track_off: hsla(0.0, 0.0, 1.0, 0.26),
    toggle_knob: hsla(0.0, 0.0, 1.0, 1.0),
    popover_background: hsla(0.0, 0.0, 0.14, 0.92),
    window_background: hsla(0.0, 0.0, 0.12, 1.0),
};

/// systemGreen: #34C759 light, #30D158 dark — hue 120° = 1/3 in gpui's
/// 0..1 hue range.
const SYSTEM_GREEN_LIGHT: Hsla = hsla(1.0 / 3.0, 0.49, 0.49, 1.0);
const SYSTEM_GREEN_DARK: Hsla = hsla(1.0 / 3.0, 0.56, 0.5, 1.0);

impl Theme {
    pub fn for_appearance(appearance: WindowAppearance) -> Self {
        let mut theme = match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => DARK,
            _ => LIGHT,
        };
        theme.green = match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => SYSTEM_GREEN_DARK,
            _ => SYSTEM_GREEN_LIGHT,
        };
        theme.toggle_track_on = theme.green;
        theme
    }
}

// MARK: - Type scale (U4–U10)

/// Headline: section headers ("Agents", "Usage", "Models", "History",
/// "Projects") and the Agents label — SwiftUI `.headline` = 13pt semibold.
pub const HEADLINE: Pixels = px(13.0);
/// Callout: agent project names, model names, cost — `.callout` = 12pt.
pub const CALLOUT: Pixels = px(12.0);
/// Caption: statuses, counts, detail lines — `.caption` = 10pt.
pub const CAPTION: Pixels = px(10.0);
/// Caption2: provider filter, history labels, footer — `.caption2` = 10pt.
pub const CAPTION_2: Pixels = px(10.0);
/// Hero number: 30pt semibold (U6). Rounded design pending the POC check;
/// falls back to the system font family on macOS.
pub const HERO: Pixels = px(30.0);

/// Popover width (U3).
pub const POPOVER_WIDTH: Pixels = px(340.0);
/// Segmented control width (U6).
pub const SEGMENTED_WIDTH: Pixels = px(190.0);
/// Right-aligned relative-time column in agent rows (U5).
pub const AGENT_TIME_WIDTH: Pixels = px(64.0);
/// Right-aligned percent column in model rows (U7).
pub const MODEL_PERCENT_WIDTH: Pixels = px(36.0);
/// History chart geometry (U8).
pub const CHART_HEIGHT: Pixels = px(28.0);
pub const CHART_BAR_GAP: Pixels = px(3.0);
pub const CHART_CORNER_RADIUS: Pixels = px(1.5);
/// Convenience constructor (`Hsla::new` doesn't exist in gpui 0.3.x).
const fn hsla(h: f32, s: f32, l: f32, a: f32) -> Hsla {
    Hsla { h, s, l, a }
}
