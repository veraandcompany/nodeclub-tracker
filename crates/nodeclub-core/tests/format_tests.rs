//! Token formatting incl. the 0.6.0 B/T extension and 3-significant-digit
//! precision (deliberate divergences from Swift's `PiUsageFormat.tokens`,
//! which caps at M and always uses one decimal).

use nodeclub_core::format;

#[test]
fn test_token_plain_and_k() {
    assert_eq!(format::tokens(0), "0");
    assert_eq!(format::tokens(999), "999");
    assert_eq!(format::tokens(1_000), "1k");
    assert_eq!(format::tokens(1_500), "1.5k");
    assert_eq!(format::tokens(9_500), "9.5k");
    // Swift parity carry: 999,950 rounds up inside k.
    assert_eq!(format::tokens(999_950), "1000k");
}

#[test]
fn test_token_megillions() {
    assert_eq!(format::tokens(1_000_000), "1M");
    assert_eq!(format::tokens(1_150_000), "1.15M");
    assert_eq!(format::tokens(19_900_000), "19.9M");
    assert_eq!(format::tokens(999_949_999), "999.9M");
}

#[test]
fn test_token_billions_and_trillions() {
    // 999,950,000 would be "1000M" under the old formatter; roll to B.
    assert_eq!(format::tokens(999_950_000), "1B");
    assert_eq!(format::tokens(1_100_000_000), "1.1B");
    assert_eq!(format::tokens(1_150_000_000), "1.15B");
    assert_eq!(format::tokens(1_234_567_890), "1.23B");
    assert_eq!(format::tokens(19_900_000_000), "19.9B");
    assert_eq!(format::tokens(999_949_999_999), "999.9B");
    assert_eq!(format::tokens(999_950_000_000), "1T");
    assert_eq!(format::tokens(2_330_000_000_000), "2.33T");
    assert_eq!(format::tokens(2_500_000_000_000), "2.5T");
}

#[test]
fn test_token_cost_and_relative_time() {
    assert_eq!(format::cost(0.0), "");
    assert_eq!(format::cost(0.004), "$0.004");
    assert_eq!(format::cost(1.234), "$1.23");

    let base = chrono::DateTime::parse_from_rfc3339("2026-12-16T12:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    assert_eq!(
        format::relative_time(base, base + chrono::Duration::seconds(10)),
        "just now"
    );
    assert_eq!(
        format::relative_time(base, base + chrono::Duration::seconds(300)),
        "5m ago"
    );
    assert_eq!(
        format::relative_time(base, base + chrono::Duration::hours(3)),
        "3h ago"
    );
    assert_eq!(
        format::relative_time(base, base + chrono::Duration::days(2)),
        "2d ago"
    );
}
