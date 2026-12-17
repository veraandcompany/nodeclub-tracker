//! Tray construction: pre-rendered idle/working icons swapped with
//! `set_icon` when `working_count` crosses zero (plan's `app::tray`).

use gpui_tray::Icon;

use crate::icon;

/// The two tray icons at 18 pt @2x template fidelity (POC check 5): the
/// phase-0 terminal glyph stands in for Lucide until phase 3.
pub fn build_tray_icon(working: bool) -> gpui_tray::Result<Icon> {
    Icon::from_rgba(icon::terminal_icon_rgba(working), 36, 36)
        .scale_factor(2.0)
        .template(true)
        .build()
}
