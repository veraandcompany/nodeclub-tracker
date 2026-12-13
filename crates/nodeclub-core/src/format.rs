//! Port of the presentation formatters from `PiUsage.swift` (behaviors
//! A9–A11). Pure and testable; rounding verified against Swift's
//! `String(format:)` output on tie cases (2026-12-13): Rust's `{:.N}` and
//! C's `%.Nf` both round the exact binary value to nearest, ties-to-even.

use chrono::{DateTime, Utc};

/// "999", "1.2k", "1.5M" (A9). Trailing `.0` stripped, so 999,950 → "1000k".
pub fn tokens(count: i64) -> String {
    fn scaled(value: f64, suffix: &str) -> String {
        let mut text = format!("{value:.1}");
        if let Some(stripped) = text.strip_suffix(".0") {
            text = stripped.to_string();
        }
        format!("{text}{suffix}")
    }
    match count {
        ..=999 => format!("{count}"),
        ..=999_999 => scaled(count as f64 / 1_000.0, "k"),
        _ => scaled(count as f64 / 1_000_000.0, "M"),
    }
}

/// "$0.004" / "$1.23" / "" when free (A10).
pub fn cost(amount: f64) -> String {
    if amount <= 0.0 {
        return String::new();
    }
    if amount < 0.01 {
        format!("${amount:.3}")
    } else {
        format!("${amount:.2}")
    }
}

/// Small, deterministic relative-time strings (A11): "just now", "5m ago",
/// "2h ago", "3d ago". Truncating second difference (Swift `Int(_)`), so
/// future timestamps read "just now".
pub fn relative_time(from: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let seconds = (now - from).num_seconds();
    if seconds < 45 {
        return "just now".to_string();
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{}m ago", minutes.max(1));
    }
    let hours = minutes / 60;
    if hours < 24 {
        return format!("{hours}h ago");
    }
    format!("{}d ago", hours / 24)
}