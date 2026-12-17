//! 1:1 port of `NodeClubEndpointTests` (which lives in
//! HermesSessionReaderTests.swift), behavior D6.

use nodeclub_core::endpoint::is_node_club;

#[test]
fn is_node_club_matches_host_only() {
    assert!(is_node_club(Some("https://api.nodeclub.ai/v1")));
    assert!(is_node_club(Some("https://api.nodeclub.ai")));
    assert!(is_node_club(Some("https://api.nodeclub.ai/v2/anything")));
    assert!(is_node_club(Some("HTTPS://API.NodeClub.AI/v1")));
    assert!(!is_node_club(Some("https://openrouter.ai/api/v1")));
    assert!(!is_node_club(Some("https://api.nodeclub.ai.evil.com/v1")));
    assert!(!is_node_club(Some("https://notapi.nodeclub.ai/v1")));
    assert!(!is_node_club(None));
    assert!(!is_node_club(Some("")));
    assert!(!is_node_club(Some("not a url")));
}

// MARK: - New tests (beyond the Swift suite)

#[test]
fn port_and_userinfo_never_change_the_host() {
    assert!(is_node_club(Some("http://api.nodeclub.ai:8443/v1")));
    assert!(is_node_club(Some("https://user@api.nodeclub.ai/v1")));
    assert!(!is_node_club(Some("https://api.nodeclub.ai@evil.com/v1")));
}
