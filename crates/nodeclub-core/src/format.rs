//! Port of the presentation formatters from `PiUsage.swift` (behaviors
//! A9–A11). Pure and testable; rounding verified against Swift's
//! `String(format:)` output on tie cases (2026-12-13): Rust's `{:.N}` and
//! C's `%.Nf` both round the exact binary value to nearest, ties-to-even.

use chrono::{DateTime, Utc};

/// "999", "1.2k", "19.9M", "1.15B", "2.33T" (A9, extended in 0.6.0).
/// Scaled values keep three significant digits — two decimals under 10
/// (`1.15B`), one at 10+ (`19.9M`) — with trailing zeros stripped, so
/// 999,950,000 → "1B" (never "1000M"). Deliberate divergences from Swift's
/// `PiUsageFormat.tokens` (which caps at M and always uses one decimal): the
/// B/T units and the extra precision. The k carry keeps the Swift quirk
/// (999,950 → "1000k") for log/parity stability.
pub fn tokens(count: i64) -> String {
    fn scaled(value: f64, suffix: &str) -> String {
        let decimals = if value < 10.0 { 2 } else { 1 };
        let mut text = format!("{value:.decimals$}");
        if text.contains('.') {
            // "1.10" → "1.1", "1.00" → "1".
            while text.ends_with('0') {
                text.pop();
            }
            if text.ends_with('.') {
                text.pop();
            }
        }
        format!("{text}{suffix}")
    }
    match count {
        ..=999 => format!("{count}"),
        ..=999_999 => scaled(count as f64 / 1_000.0, "k"),
        // 999,950,000 would render "1000M"; roll over to "1B" instead.
        ..=999_949_999 => scaled(count as f64 / 1_000_000.0, "M"),
        ..=999_999_999 => scaled(count as f64 / 1_000_000_000.0, "B"),
        ..=999_949_999_999 => scaled(count as f64 / 1_000_000_000.0, "B"),
        // T is the ceiling: anything past ~1000T keeps a long "T" number.
        _ => scaled(count as f64 / 1_000_000_000_000.0, "T"),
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
