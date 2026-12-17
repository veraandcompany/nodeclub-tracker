//! Shared SQLite helpers for the OpenCode and Hermes readers (behavior O4,
//! the sharp edge of the port).
//!
//! SQLite's C API (`sqlite3_column_int64`/`_double`/`_text`) coerces across
//! types silently: REAL 99.9 truncates to 99, TEXT "55" parses to 55, TEXT
//! "abc" is 0. rusqlite's typed `get::<i64>` instead *errors* on a REAL
//! column. The readers must behave exactly like the Swift C-API callers, so
//! these getters reimplement the coercion over `ValueRef`.
//!
//! Deviation (documented): SQLite links its own library; the readers open it
//! via rusqlite's `bundled` build — same schema, same SQL, hermetic builds
//! (approved in the handoff, convention 9).

use std::path::Path;

use rusqlite::{Connection, OpenFlags, Row, types::ValueRef};

/// Open a database strictly read-only (WAL-safe against concurrent writers,
/// same as the Swift `sqlite3_open_v2(..., SQLITE_OPEN_READONLY, ...)`).
/// A missing file or non-database content fails here; callers degrade to
/// an empty snapshot.
pub fn open_read_only(path: &Path) -> rusqlite::Result<Connection> {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
}

/// `sqlite3_column_int64` semantics: Integer as-is, Real truncated toward
/// zero, Text = longest valid integer prefix (no valid prefix ⇒ 0),
/// Null/Blob ⇒ 0.
pub fn col_i64(row: &Row<'_>, idx: usize) -> i64 {
    match row.get_ref_unwrap(idx) {
        ValueRef::Integer(value) => value,
        ValueRef::Real(value) => value as i64,
        ValueRef::Text(bytes) => parse_i64_prefix(&String::from_utf8_lossy(bytes)),
        ValueRef::Null | ValueRef::Blob(_) => 0,
    }
}

/// `sqlite3_column_double` semantics: Integer/Real as float, Text = longest
/// valid double prefix (no valid prefix ⇒ 0), Null/Blob ⇒ 0.
pub fn col_f64(row: &Row<'_>, idx: usize) -> f64 {
    coerce_f64(row.get_ref_unwrap(idx))
}

/// Like [`col_f64`], but NULL is `None` (Swift's `columnDouble` guard used
/// for the nullable `started_at` column). Blob still coerces to 0.0, as
/// SQLite's C API would.
pub fn col_f64_opt(row: &Row<'_>, idx: usize) -> Option<f64> {
    match row.get_ref_unwrap(idx) {
        ValueRef::Null => None,
        value => Some(coerce_f64(value)),
    }
}

fn coerce_f64(value: ValueRef<'_>) -> f64 {
    match value {
        ValueRef::Integer(value) => value as f64,
        ValueRef::Real(value) => value,
        ValueRef::Text(bytes) => parse_f64_prefix(&String::from_utf8_lossy(bytes)),
        ValueRef::Null | ValueRef::Blob(_) => 0.0,
    }
}

/// `sqlite3_column_text` semantics: Text as (lossy) UTF-8, Integer/Real
/// converted to their text form, Null/Blob ⇒ None. The Real→text form is
/// Rust's shortest round-trip rather than SQLite's 15-significant-digit
/// formatting — cosmetic for our use (ids, urls, paths are never Real).
pub fn col_text(row: &Row<'_>, idx: usize) -> Option<String> {
    match row.get_ref_unwrap(idx) {
        ValueRef::Text(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
        ValueRef::Integer(value) => Some(value.to_string()),
        ValueRef::Real(value) => Some(format!("{value}")),
        ValueRef::Null | ValueRef::Blob(_) => None,
    }
}

/// Longest valid `i64` prefix of `text` (optional sign, then digits),
/// mirroring SQLite's TEXT→INT cast. Shrinks the prefix on overflow rather
/// than clamping (unreachable with real data; keeps the result honest).
fn parse_i64_prefix(text: &str) -> i64 {
    let bytes = text.as_bytes();
    let mut start = 0;
    while start < bytes.len() && is_sqlite_space(bytes[start]) {
        start += 1;
    }
    let sign_len = usize::from(matches!(bytes.get(start), Some(b'+') | Some(b'-')));
    let mut end = start + sign_len;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    // Nothing but a lone sign (or nothing) ⇒ 0.
    if end == start {
        return 0;
    }
    let mut stop = end;
    while stop > start {
        if let Ok(value) = text[start..stop].parse::<i64>() {
            return value;
        }
        stop -= 1;
    }
    0
}

/// Longest valid `f64` prefix of `text` (optional sign, digits, optional
/// fraction, optional exponent), mirroring SQLite's TEXT→REAL cast.
fn parse_f64_prefix(text: &str) -> f64 {
    let bytes = text.as_bytes();
    let mut start = 0;
    while start < bytes.len() && is_sqlite_space(bytes[start]) {
        start += 1;
    }
    let mut end = start;
    if matches!(bytes.get(start), Some(b'+') | Some(b'-')) {
        end += 1;
    }
    let mut digits = 0;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
        digits += 1;
    }
    if end < bytes.len() && bytes[end] == b'.' {
        end += 1;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return 0.0;
    }
    if end < bytes.len() && (bytes[end] == b'e' || bytes[end] == b'E') {
        let mut cursor = end + 1;
        if cursor < bytes.len() && matches!(bytes[cursor], b'+' | b'-') {
            cursor += 1;
        }
        let mut exp_digits = 0;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
            exp_digits += 1;
        }
        if exp_digits > 0 {
            end = cursor;
        }
    }
    let mut stop = end;
    while stop > start {
        if let Ok(value) = text[start..stop].parse::<f64>() {
            return value;
        }
        stop -= 1;
    }
    0.0
}

/// The five whitespace bytes SQLite's numeric-cast scanner skips.
fn is_sqlite_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

#[cfg(test)]
mod tests {
    use super::{parse_f64_prefix, parse_i64_prefix};

    // MARK: - New tests (beyond the Swift suite: pin the O4 coercion rules)

    #[test]
    fn i64_prefix_parses_sqlite_text_cast_rules() {
        assert_eq!(parse_i64_prefix("55"), 55);
        assert_eq!(parse_i64_prefix("abc"), 0);
        assert_eq!(parse_i64_prefix(""), 0);
        assert_eq!(parse_i64_prefix("+"), 0);
        assert_eq!(parse_i64_prefix("55.9"), 55);
        assert_eq!(parse_i64_prefix(" 12"), 12); // leading whitespace is skipped, as in SQLite
        assert_eq!(parse_i64_prefix("-7x"), -7);
        assert_eq!(parse_i64_prefix("0012"), 12);
        assert_eq!(
            parse_i64_prefix("99999999999999999999999"),
            999_999_999_999_999_999
        ); // overflow shrinks the prefix
    }

    #[test]
    fn f64_prefix_parses_sqlite_text_cast_rules() {
        assert_eq!(parse_f64_prefix("99.9"), 99.9);
        assert_eq!(parse_f64_prefix("abc"), 0.0);
        assert_eq!(parse_f64_prefix(""), 0.0);
        assert_eq!(parse_f64_prefix("55"), 55.0);
        assert_eq!(parse_f64_prefix("1e3"), 1000.0);
        assert_eq!(parse_f64_prefix("1.5e-2x"), 0.015);
        assert_eq!(parse_f64_prefix(".5"), 0.5);
        assert_eq!(parse_f64_prefix("-.5abc"), -0.5);
        assert_eq!(parse_f64_prefix("1e"), 1.0); // no exponent digits → exponent ignored
    }
}
