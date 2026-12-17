//! Integration coverage for the updater (GitHub-releases feed): parsing,
//! version comparison, check scheduling, digest verification, and the
//! `run_check` orchestration. The fetch seam is a closure over fixture
//! bytes — no test touches the network or user state.

use std::path::Path;

use nodeclub_core::updater::{self, CheckOutcome, FetchError, ReleaseAsset, ReleaseInfo};

/// A realistic (trimmed) `releases/latest` payload, zip asset included.
fn release_json(tag: &str, zip_digest: Option<&str>) -> Vec<u8> {
    let version = tag.strip_prefix('v').unwrap_or(tag);
    let digest_field = match zip_digest {
        Some(digest) => format!(r#""digest": "{digest}","#),
        None => String::new(),
    };
    format!(
        r#"{{
          "tag_name": "{tag}",
          "html_url": "https://github.com/owner/repo/releases/tag/{tag}",
          "body": "- One fix\n- Another fix",
          "draft": false,
          "prerelease": false,
          "assets": [
            {{
              "name": "NodeClubTracker-{version}.dmg",
              "browser_download_url": "https://github.com/owner/repo/releases/download/{tag}/NodeClubTracker-{version}.dmg",
              "size": 5377536
            }},
            {{
              "name": "NodeClubTracker-{version}.zip",
              "browser_download_url": "https://github.com/owner/repo/releases/download/{tag}/NodeClubTracker-{version}.zip",
              {digest_field}
              "size": 5831935
            }}
          ]
        }}"#
    )
    .into_bytes()
}

/// A fetcher that always returns the same bytes.
fn fixed_fetch(bytes: Vec<u8>) -> impl Fn(&str) -> Result<Vec<u8>, FetchError> {
    move |_| Ok(bytes.clone())
}

/// A fetcher that fails with a status code.
fn status_fetch(code: u16) -> impl Fn(&str) -> Result<Vec<u8>, FetchError> {
    move |_| Err(FetchError::Status(code))
}

#[cfg(test)]
mod feature_tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    // MARK: - parse_release

    #[test]
    fn test_parse_release_maps_fields() {
        let release = updater::parse_release(&release_json("v0.8.0", Some("sha256:abc123")))
            .expect("valid release JSON parses");
        assert_eq!(release.tag, "v0.8.0");
        assert_eq!(release.version, "0.8.0");
        assert_eq!(
            release.html_url,
            "https://github.com/owner/repo/releases/tag/v0.8.0"
        );
        assert_eq!(release.notes, "- One fix\n- Another fix");
        let asset = release.asset.expect("zip asset is picked");
        assert_eq!(asset.name, "NodeClubTracker-0.8.0.zip");
        assert!(asset.url.ends_with("NodeClubTracker-0.8.0.zip"));
        assert_eq!(asset.digest.as_deref(), Some("sha256:abc123"));
        assert_eq!(asset.size, 5831935);
    }

    #[test]
    fn test_parse_release_without_zip_asset() {
        let json = br#"{"tag_name": "v0.8.0", "assets": [
            {"name": "NodeClubTracker-0.8.0.dmg",
             "browser_download_url": "https://example.com/app.dmg", "size": 10}
        ]}"#;
        let release = updater::parse_release(json).expect("parses");
        assert_eq!(release.version, "0.8.0");
        assert!(release.asset.is_none());
        assert!(release.notes.is_empty());
        assert!(release.html_url.is_empty());
    }

    #[test]
    fn test_parse_release_tag_without_v_prefix() {
        let release =
            updater::parse_release(br#"{"tag_name": "0.8.0", "assets": []}"#).expect("parses");
        assert_eq!(release.version, "0.8.0");
    }

    #[test]
    fn test_parse_release_invalid_json_fails() {
        assert!(updater::parse_release(b"not json").is_err());
        // Missing tag_name is structural, not degradable.
        assert!(updater::parse_release(br#"{"body": "hi"}"#).is_err());
    }

    // MARK: - is_newer

    #[test]
    fn test_is_newer_compares_semantically() {
        assert!(updater::is_newer("1.0.10", "1.0.9"));
        assert!(updater::is_newer("0.8.0", "0.7.1"));
        assert!(updater::is_newer("v0.8.0", "0.7.1"));
        assert!(!updater::is_newer("0.7.1", "0.8.0"));
        assert!(!updater::is_newer("0.8.0", "0.8.0"));
        assert!(!updater::is_newer("0.8", "0.8.0"));
    }

    #[test]
    fn test_is_newer_unparseable_is_never_newer() {
        assert!(!updater::is_newer("not-a-version", "0.8.0"));
        assert!(!updater::is_newer("0.8.0", "garbage"));
        assert!(!updater::is_newer("", "0.8.0"));
    }

    // MARK: - is_check_due

    #[test]
    fn test_is_check_due_pinned_clock() {
        let now = Utc.with_ymd_and_hms(2026, 12, 17, 12, 0, 0).unwrap();
        let day = chrono::Duration::hours(24);
        // Never checked → due.
        assert!(updater::is_check_due(None, now, day));
        // Checked an hour ago → not due.
        let recent = now - chrono::Duration::hours(1);
        assert!(!updater::is_check_due(Some(recent), now, day));
        // Checked 25 hours ago → due.
        let stale = now - chrono::Duration::hours(25);
        assert!(updater::is_check_due(Some(stale), now, day));
        // Checked exactly 24 hours ago → due (>= boundary).
        assert!(updater::is_check_due(Some(now - day), now, day));
    }

    // MARK: - verify_digest

    #[test]
    fn test_verify_digest_accepts_matching_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("asset.zip");
        // "abc" → ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad
        std::fs::write(&path, b"abc").expect("write");
        updater::verify_digest(
            &path,
            Some("sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
        )
        .expect("matching digest verifies");
        // Uppercase hex and bare-hex forms both accept.
        updater::verify_digest(
            &path,
            Some("SHA256:BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"),
        )
        .expect("case-insensitive");
    }

    #[test]
    fn test_verify_digest_rejects_mismatch() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("asset.zip");
        std::fs::write(&path, b"abc").expect("write");
        let err = updater::verify_digest(&path, Some("sha256:0000")).expect_err("mismatch fails");
        assert!(err.contains("digest mismatch"), "got: {err}");
    }

    #[test]
    fn test_verify_digest_refuses_missing_digest() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("asset.zip");
        std::fs::write(&path, b"abc").expect("write");
        let err = updater::verify_digest(&path, None).expect_err("no digest refuses");
        assert!(err.contains("no digest"), "got: {err}");
    }

    #[test]
    fn test_verify_digest_missing_file_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing: &Path = &dir.path().join("nope.zip");
        assert!(updater::verify_digest(missing, Some("sha256:x")).is_err());
    }

    // MARK: - run_check orchestration

    #[test]
    fn test_run_check_update_available() {
        let fetch = fixed_fetch(release_json("v0.8.0", Some("sha256:abc")));
        match updater::run_check("owner/repo", "0.7.1", &fetch, None) {
            CheckOutcome::UpdateAvailable { release, skipped } => {
                assert_eq!(release.version, "0.8.0");
                assert!(!skipped);
                assert!(release.asset.is_some());
            }
            other => panic!("expected UpdateAvailable, got {other:?}"),
        }
    }

    #[test]
    fn test_run_check_up_to_date() {
        let fetch = fixed_fetch(release_json("v0.7.1", Some("sha256:abc")));
        assert_eq!(
            updater::run_check("owner/repo", "0.7.1", &fetch, None),
            CheckOutcome::UpToDate
        );
        // Older installed version than the feed also reads up-to-date (no
        // downgrade offers).
        assert_eq!(
            updater::run_check("owner/repo", "0.9.0", &fetch, None),
            CheckOutcome::UpToDate
        );
    }

    #[test]
    fn test_run_check_no_releases_on_404() {
        let fetch = status_fetch(404);
        assert_eq!(
            updater::run_check("owner/repo", "0.7.1", &fetch, None),
            CheckOutcome::NoReleases
        );
    }

    #[test]
    fn test_run_check_degrades_on_errors() {
        // Rate limit → Failed, never a panic or a bogus update.
        let fetch = status_fetch(403);
        match updater::run_check("owner/repo", "0.7.1", &fetch, None) {
            CheckOutcome::Failed(msg) => assert!(msg.contains("403"), "got: {msg}"),
            other => panic!("expected Failed, got {other:?}"),
        }
        // Transport failure.
        let fetch = |_: &str| Err(FetchError::Transport("dns".to_string()));
        assert!(matches!(
            updater::run_check("owner/repo", "0.7.1", &fetch, None),
            CheckOutcome::Failed(_)
        ));
        // Unparseable body.
        let fetch = fixed_fetch(b"<html>".to_vec());
        assert!(matches!(
            updater::run_check("owner/repo", "0.7.1", &fetch, None),
            CheckOutcome::Failed(_)
        ));
    }

    #[test]
    fn test_run_check_folds_in_skip_choice() {
        let fetch = fixed_fetch(release_json("v0.8.0", Some("sha256:abc")));
        match updater::run_check("owner/repo", "0.7.1", &fetch, Some("0.8.0")) {
            CheckOutcome::UpdateAvailable { skipped, .. } => assert!(skipped),
            other => panic!("expected UpdateAvailable, got {other:?}"),
        }
        // A different skip choice does not mark this version skipped.
        match updater::run_check("owner/repo", "0.7.1", &fetch, Some("0.9.0")) {
            CheckOutcome::UpdateAvailable { skipped, .. } => assert!(!skipped),
            other => panic!("expected UpdateAvailable, got {other:?}"),
        }
    }

    // MARK: - Feed URL

    #[test]
    fn test_latest_release_url() {
        assert_eq!(
            updater::latest_release_url("owner/repo"),
            "https://api.github.com/repos/owner/repo/releases/latest"
        );
    }

    // MARK: - Asset shape sanity (constructor-level)

    #[test]
    fn test_release_asset_equality() {
        let asset = ReleaseAsset {
            name: "a.zip".to_string(),
            url: "https://example.com/a.zip".to_string(),
            digest: None,
            size: 1,
        };
        assert_eq!(asset, asset.clone());
        let release = ReleaseInfo {
            tag: "v1.0.0".to_string(),
            version: "1.0.0".to_string(),
            html_url: String::new(),
            notes: String::new(),
            asset: Some(asset),
        };
        assert!(release.asset.is_some());
    }
}
