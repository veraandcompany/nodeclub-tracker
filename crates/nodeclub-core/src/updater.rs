//! `updater`: GitHub-releases-feed update checking (pure logic).
//!
//! The "release is the feed" pattern (see `notes/auto-update-approaches.md`):
//! discovery is one `releases/latest` API call, comparison is semver against
//! the installed version, and verification is the asset's upload-time
//! SHA-256 digest. Every I/O seam is injected — the fetch closure, the
//! digest input path, the clock — so tests never touch the network or user
//! state, and a failed check degrades to `CheckOutcome::Failed` instead of
//! propagating. The macOS-only install steps (bundle swap, relaunch) live in
//! the app crate; this module stops at "what to install and how to verify it".

use std::path::Path;

use serde::Deserialize;
use sha2::{Digest, Sha256};

// MARK: - Types

/// The fields of a GitHub release the updater cares about. Wire-format
/// structs stay private (pi_reader convention); only these mapped fields
/// cross the boundary.
#[derive(Debug, Clone, PartialEq)]
pub struct ReleaseInfo {
    /// Raw tag, e.g. `v0.8.0`.
    pub tag: String,
    /// Version with the leading `v` stripped, e.g. `0.8.0`.
    pub version: String,
    /// Release page URL (the manual-install fallback target).
    pub html_url: String,
    /// Release notes body, as published (markdown).
    pub notes: String,
    /// The zip asset to self-install from, if the release carries one.
    pub asset: Option<ReleaseAsset>,
}

/// One downloadable release asset.
#[derive(Debug, Clone, PartialEq)]
pub struct ReleaseAsset {
    pub name: String,
    /// `browser_download_url`.
    pub url: String,
    /// GitHub's upload-time digest, `sha256:<hex>`, when available.
    pub digest: Option<String>,
    /// Size in bytes (display only).
    pub size: u64,
}

/// Outcome of one update check. Failures are values, not errors: the UI
/// degrades silently and the next scheduled check tries again.
#[derive(Debug, Clone, PartialEq)]
pub enum CheckOutcome {
    /// Nothing newer than the installed version.
    UpToDate,
    /// The repository has no releases yet (API 404).
    NoReleases,
    /// A newer version exists. `skipped` reflects the persisted
    /// "Skip This Version" choice; the UI decides whether to surface it.
    UpdateAvailable { release: ReleaseInfo, skipped: bool },
    /// The check itself failed (network, rate limit, unparseable response).
    Failed(String),
}

/// Transport-level failure of the fetch seam. `Status` carries the HTTP
/// code (404 = no releases, 403/429 = rate limited); `Transport` is a
/// connection/TLS/read failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    Status(u16),
    Transport(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::Status(code) => write!(f, "HTTP {code}"),
            FetchError::Transport(msg) => write!(f, "{msg}"),
        }
    }
}

/// The injected fetch seam: URL → response body bytes. Production passes
/// [`http_get`]; tests pass closures over fixture bytes.
pub type Fetcher<'a> = &'a dyn Fn(&str) -> Result<Vec<u8>, FetchError>;

// MARK: - Wire format (private)

#[derive(Deserialize)]
struct WireRelease {
    #[serde(rename = "tag_name")]
    tag: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<WireAsset>,
}

#[derive(Deserialize)]
struct WireAsset {
    name: String,
    #[serde(default)]
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
    #[serde(default)]
    size: u64,
}

// MARK: - Feed endpoint and production fetcher

/// The `releases/latest` endpoint for a `owner/repo` slug. The endpoint
/// excludes drafts and prereleases and returns 404 when no release exists.
pub fn latest_release_url(repo: &str) -> String {
    format!("https://api.github.com/repos/{repo}/releases/latest")
}

/// The production fetch seam: GET a URL and return the body bytes. GitHub
/// requires a `User-Agent`; the Accept header pins the release JSON shape.
pub fn http_get(url: &str) -> Result<Vec<u8>, FetchError> {
    let response = ureq::get(url)
        .set(
            "User-Agent",
            concat!("NodeClubTracker/", env!("CARGO_PKG_VERSION")),
        )
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|err| match err {
            ureq::Error::Status(code, _) => FetchError::Status(code),
            other => FetchError::Transport(other.to_string()),
        })?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .read_to_end(&mut bytes)
        .map_err(|err| FetchError::Transport(err.to_string()))?;
    Ok(bytes)
}

// MARK: - Parse

/// Parse the GitHub release JSON into [`ReleaseInfo`]. Any structural
/// problem is an error (the caller degrades to `CheckOutcome::Failed`);
/// missing optional fields degrade to defaults, never to failure.
pub fn parse_release(json: &[u8]) -> Result<ReleaseInfo, String> {
    let wire: WireRelease =
        serde_json::from_slice(json).map_err(|err| format!("release JSON: {err}"))?;
    let version = wire.tag.strip_prefix('v').unwrap_or(&wire.tag).to_string();
    let asset = wire
        .assets
        .into_iter()
        .find(|asset| asset.name.ends_with(".zip"))
        .map(|asset| ReleaseAsset {
            name: asset.name,
            url: asset.browser_download_url,
            digest: asset.digest,
            size: asset.size,
        });
    Ok(ReleaseInfo {
        tag: wire.tag,
        version,
        html_url: wire.html_url,
        notes: wire.body.unwrap_or_default(),
        asset,
    })
}

// MARK: - Compare

/// True when `latest` is strictly newer than `current`. Tags may carry a
/// leading `v`; unparseable versions are never "newer" (a malformed tag
/// degrades to no-update, never to a broken prompt).
pub fn is_newer(latest: &str, current: &str) -> bool {
    let parse = |version: &str| semver::Version::parse(version.trim_start_matches('v')).ok();
    match (parse(latest), parse(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

/// True when a check is due: never checked before, or the last check is at
/// least `interval` old. Pure — the caller injects `now`.
pub fn is_check_due(
    last_check: Option<chrono::DateTime<chrono::Utc>>,
    now: chrono::DateTime<chrono::Utc>,
    interval: chrono::Duration,
) -> bool {
    match last_check {
        None => true,
        Some(last) => now.signed_duration_since(last) >= interval,
    }
}

// MARK: - Verify

/// SHA-256 of a file, read in 1 MiB chunks (the file is never fully
/// resident).
pub fn sha256_file(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut file =
        std::fs::File::open(path).map_err(|err| format!("open {}: {err}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|err| format!("read {}: {err}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Verify a downloaded file against GitHub's digest. A release without a
/// digest is refused: there is nothing to verify the download against, so
/// the caller falls back to manual download.
pub fn verify_digest(path: &Path, expected: Option<&str>) -> Result<(), String> {
    let Some(expected) = expected else {
        return Err("release carries no digest; refusing unverified install".to_string());
    };
    let expected = expected.to_lowercase();
    let expected = expected.strip_prefix("sha256:").unwrap_or(&expected);
    let actual = sha256_file(path)?;
    if actual == expected {
        Ok(())
    } else {
        Err(format!(
            "digest mismatch: expected {expected}, got {actual}"
        ))
    }
}

// MARK: - Check orchestration

/// Run one update check end-to-end: fetch the feed, parse, compare against
/// `current_version`, and fold in the persisted skip choice. `skipped`
/// marks an update the user explicitly skipped; the UI still surfaces it on
/// a manual check.
pub fn run_check(
    repo: &str,
    current_version: &str,
    fetch: Fetcher<'_>,
    skipped_version: Option<&str>,
) -> CheckOutcome {
    let url = latest_release_url(repo);
    let bytes = match fetch(&url) {
        Ok(bytes) => bytes,
        Err(FetchError::Status(404)) => return CheckOutcome::NoReleases,
        Err(err) => return CheckOutcome::Failed(format!("{url}: {err}")),
    };
    let release = match parse_release(&bytes) {
        Ok(release) => release,
        Err(err) => return CheckOutcome::Failed(err),
    };
    if !is_newer(&release.version, current_version) {
        return CheckOutcome::UpToDate;
    }
    // An update without an installable zip asset can't be self-installed;
    // it still counts as available (the UI falls back to the release page).
    let skipped = skipped_version == Some(release.version.as_str());
    CheckOutcome::UpdateAvailable { release, skipped }
}
