//! Port of `NodeClubEndpoint.swift` (behavior D6).
//!
//! The NodeClub inference endpoint — the single source of truth for what
//! counts as NodeClub traffic across all data sources. Hermes has no
//! provider id, so its rows are matched on this host.

/// The NodeClub API host (D6).
pub const HOST: &str = "api.nodeclub.ai";

/// The NodeClub base URL configured as pi/OpenCode provider `nodeclub`.
pub const BASE_URL: &str = "https://api.nodeclub.ai/v1";

/// Whether a recorded endpoint URL routes to NodeClub.
///
/// Host-only on purpose: any scheme/path/port on `api.nodeclub.ai` counts,
/// and a future `/v2` path change won't silently stop tracking. Hand-rolled
/// host parse (no `url` crate): a string without a `scheme://` separator or
/// with an empty host never matches — the same `false` Swift's failing
/// `URL(string:)` produces.
pub fn is_node_club(url_string: Option<&str>) -> bool {
    let Some(url) = url_string else {
        return false;
    };
    match host_of(url) {
        Some(host) => host.eq_ignore_ascii_case(HOST),
        None => false,
    }
}

/// Extract the host from `scheme://[userinfo@]host[:port][/path]`.
/// IPv6 literals (`[::1]`) keep the brackets and are never the NodeClub
/// host, so they just fail the comparison.
fn host_of(url: &str) -> Option<&str> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme.is_empty() {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let hostport = match authority.rfind('@') {
        Some(i) => &authority[i + 1..],
        None => authority,
    };
    if let Some(rest) = hostport.strip_prefix('[') {
        return rest.split_once(']').map(|(host, _)| host);
    }
    Some(hostport.split(':').next().unwrap_or_default())
}
