//! Update check + install wiring for the app crate.
//!
//! Core (`nodeclub_core::updater`) owns the pure check logic (fetch, parse,
//! compare, digest verify); this module owns the app-side seams: the
//! background check scheduling, the `UpdateStore` global the popover renders,
//! settings persistence (last-check timestamp + skipped version), and the
//! macOS install flow (download → verify → bundle swap → relaunch).
//!
//! Design notes (see `notes/auto-update-approaches.md`):
//! - The feed is GitHub's `releases/latest`; discovery is one HTTP call.
//! - Auto-checks run once per day (5 s after launch, then daily); a manual
//!   check ignores the skip choice, auto-checks stay quiet for it.
//! - The swap needs the app to run from a real `.app` bundle on a writable
//!   volume; translocated or read-only installs fall back to the release
//!   page instead of attempting a swap.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{self, App, Global, prelude::*};
use nodeclub_core::logger;
use nodeclub_core::updater::{self, CheckOutcome, ReleaseAsset, ReleaseInfo};

use crate::{paths, settings};

/// The GitHub repo whose releases feed updates.
const REPO: &str = "veraandcompany/nodeclub-tracker";
/// Automatic check cadence while the app is running (24 h).
const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;
/// Delay after launch before the first automatic check.
const FIRST_CHECK_DELAY_SECS: u64 = 5;

/// Height of the popover update row (the popover sizing math reserves it
/// while the row is visible).
pub const ROW_HEIGHT: gpui::Pixels = gpui::px(34.0);

// MARK: - State

/// What the popover's update row shows. At most one of `available` /
/// `busy` / `error` is meaningful at a time; `row_visible` gates both the
/// row and the extra popover chrome height.
#[derive(Debug, Clone, Default)]
pub struct UpdateState {
    /// The offered update; `Some` → the install row with its buttons.
    pub available: Option<ReleaseInfo>,
    /// Transient user-initiated feedback ("Checking for updates…",
    /// "Downloading and installing…"); `None` → silent (auto-checks never
    /// flash a row at launch).
    pub busy: Option<String>,
    /// Last failure detail; shown with the release-page fallback until
    /// dismissed.
    pub error: Option<String>,
}

impl UpdateState {
    pub fn row_visible(&self) -> bool {
        self.available.is_some() || self.busy.is_some() || self.error.is_some()
    }
}

/// Wrapper global (same shape as `AppSettingsStore`): `Arc<Mutex<…>>` so
/// background tasks and the UI can address it by type.
#[derive(Clone)]
pub struct UpdateStore(pub Arc<Mutex<UpdateState>>);
impl Global for UpdateStore {}

// MARK: - Logging (verbose-gated, like the dashboard's)

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

fn log(message: &str) {
    if !settings::verbose_enabled() {
        return;
    }
    let Some(path) = LOG_PATH.get() else {
        return;
    };
    logger::append_line(
        logger::Level::Info,
        message,
        path,
        chrono::Utc::now(),
        chrono::Local::now().offset().to_owned(),
    );
}

// MARK: - Check scheduling

/// Launch the automatic check loop: first check 5 s after launch (when
/// due), then every 24 h while the app runs.
pub fn start(cx: &mut App, log_path: &Path) {
    let _ = LOG_PATH.set(log_path.to_path_buf());
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_secs(FIRST_CHECK_DELAY_SECS))
            .await;
        cx.update(|app| {
            if is_due(app) {
                check(app, false);
            }
        });
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(CHECK_INTERVAL_SECS))
                .await;
            cx.update(|app| {
                if is_due(app) {
                    check(app, false);
                }
            });
        }
    })
    .detach();
}

/// True when a check is due per the persisted last-check timestamp.
fn is_due(cx: &App) -> bool {
    let last = cx
        .global::<crate::AppSettingsStore>()
        .0
        .lock()
        .ok()
        .and_then(|stored| stored.update_last_check);
    let interval = chrono::Duration::try_hours((CHECK_INTERVAL_SECS / 3600) as i64)
        .unwrap_or(chrono::Duration::hours(24));
    updater::is_check_due(last, chrono::Utc::now(), interval)
}

/// Run one check. `manual` (the footer version click) shows busy feedback
/// and surfaces skipped versions; automatic checks stay silent.
pub fn check(cx: &mut App, manual: bool) {
    // Guard against overlapping checks (the loop + a manual click).
    {
        let store = cx.global::<UpdateStore>().0.clone();
        let Ok(mut state) = store.lock() else {
            return;
        };
        if state.busy.is_some() {
            return;
        }
        if manual {
            state.busy = Some("Checking for updates…".to_string());
            state.error = None;
        }
    }
    cx.refresh_windows();

    // Read the skip choice before the blocking fetch; the fetch itself runs
    // off the UI thread with the injected production fetcher.
    let skipped = cx
        .global::<crate::AppSettingsStore>()
        .0
        .lock()
        .ok()
        .and_then(|stored| stored.update_skipped_version.clone());

    cx.spawn(async move |cx| {
        let outcome = cx
            .background_executor()
            .spawn(async move {
                updater::run_check(
                    REPO,
                    crate::build_info::short_version(),
                    &updater::http_get,
                    skipped.as_deref(),
                )
            })
            .await;
        cx.update(|app| publish(app, outcome, manual));
    })
    .detach();
}

/// Fold one check outcome into the store: persist the check timestamp
/// (every attempt — a failing feed must not be retried more often than the
/// interval), then set/clear the offered update.
fn publish(cx: &mut App, outcome: CheckOutcome, manual: bool) {
    let now = chrono::Utc::now();
    {
        let store = cx.global::<crate::AppSettingsStore>().0.clone();
        if let Ok(mut stored) = store.lock() {
            stored.update_last_check = Some(now);
            let home = dirs::home_dir().unwrap_or_default();
            settings::write(&stored, &paths::settings_file(&home));
        }
    }
    {
        let store = cx.global::<UpdateStore>().0.clone();
        if let Ok(mut state) = store.lock() {
            state.busy = None;
            state.error = None;
            match &outcome {
                CheckOutcome::UpdateAvailable { release, skipped } => {
                    log(&format!(
                        "updater: check: update available v{} (skipped: {skipped})",
                        release.version
                    ));
                    // Auto-checks stay quiet for a version the user
                    // skipped; a manual check always surfaces it.
                    if !skipped || manual {
                        state.available = Some(release.clone());
                    }
                }
                // UpToDate / NoReleases / Failed: no row (auto-checks fail
                // silently; a manual check's failure shows via `error`
                // below only when there is something to report).
                CheckOutcome::UpToDate => log("updater: check: up to date"),
                CheckOutcome::NoReleases => log("updater: check: no releases yet"),
                CheckOutcome::Failed(msg) => {
                    log(&format!("updater: check: failed ({msg})"));
                    if manual {
                        state.error = Some(msg.clone());
                    }
                }
            }
        }
    }

    // Test hook (off by default, same pattern as the AUTOOPEN/SMOKE hooks
    // in main): when an update is on offer, install it immediately — for
    // verifying the full download/verify/swap/relaunch path end to end.
    // Deferred out of the settings/store locks onto the next loop turn.
    let smoke_install = cx
        .global::<UpdateStore>()
        .0
        .lock()
        .map(|state| state.available.is_some())
        .unwrap_or(false)
        && std::env::var_os("NODECLUB_UPDATE_SMOKE").is_some();
    if smoke_install {
        cx.spawn(async move |cx| {
            cx.update(|app| app.dispatch_action(&crate::actions::InstallUpdate));
        })
        .detach();
    }

    cx.refresh_windows();
}

// MARK: - Row actions

/// "Later": hide the row for this session (the next daily check may offer
/// it again).
pub fn dismiss(cx: &mut App) {
    let store = cx.global::<UpdateStore>().0.clone();
    if let Ok(mut state) = store.lock() {
        state.available = None;
        state.busy = None;
        state.error = None;
    }
    cx.refresh_windows();
}

/// "Skip This Version": persist the version so auto-checks stay quiet for
/// it, then dismiss. A manual check still offers it.
pub fn skip(cx: &mut App) {
    let version = cx
        .global::<UpdateStore>()
        .0
        .lock()
        .ok()
        .and_then(|state| state.available.as_ref().map(|r| r.version.clone()));
    if let Some(version) = version {
        let store = cx.global::<crate::AppSettingsStore>().0.clone();
        if let Ok(mut stored) = store.lock() {
            stored.update_skipped_version = Some(version);
            let home = dirs::home_dir().unwrap_or_default();
            settings::write(&stored, &paths::settings_file(&home));
        }
    }
    dismiss(cx);
}

/// Manual fallback: open the release page in the browser.
pub fn open_release_page(cx: &mut App) {
    let url = cx
        .global::<UpdateStore>()
        .0
        .lock()
        .ok()
        .and_then(|state| state.available.as_ref().map(|r| r.html_url.clone()));
    let Some(url) = url else {
        return;
    };
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(target_os = "linux")]
    let mut command = std::process::Command::new("xdg-open");
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let mut command = {
        let mut command = std::process::Command::new("cmd");
        command.arg("/C").arg("start").arg("").arg(&url);
        let _ = command.spawn();
        return;
    };
    command.arg(&url);
    let _ = command.spawn();
}

// MARK: - Install

/// Install the offered update: download → verify → swap → relaunch. On
/// success the relaunch script (spawned by `install_inner`) opens the new
/// bundle once this process exits, so the UI just quits. On any failure the
/// row shows the error with the release-page fallback.
pub fn install(cx: &mut App) {
    let release = cx
        .global::<UpdateStore>()
        .0
        .lock()
        .ok()
        .and_then(|state| state.available.clone());
    let Some(release) = release else {
        return;
    };
    let version = release.version.clone();
    {
        let store = cx.global::<UpdateStore>().0.clone();
        if let Ok(mut state) = store.lock() {
            state.busy = Some("Downloading and installing…".to_string());
            state.error = None;
        }
    }
    cx.refresh_windows();

    cx.spawn(async move |cx| {
        let result = cx
            .background_executor()
            .spawn(async move { install_inner(&release) })
            .await;
        cx.update(|app| match result {
            Ok(()) => {
                // The relaunch script waits for this pid to exit, then
                // opens the new bundle; quitting hands off to it.
                log(&format!("updater: installed v{version}, relaunching"));
                app.dispatch_action(&crate::actions::Quit);
            }
            Err(err) => {
                log(&format!("updater: install failed: {err}"));
                let store = app.global::<UpdateStore>().0.clone();
                if let Ok(mut state) = store.lock() {
                    state.busy = None;
                    state.error = Some(err);
                }
                app.refresh_windows();
            }
        });
    })
    .detach();
}

// MARK: - Update row (popover)

/// The popover's update row, rendered from a state snapshot: the offer
/// (version + Skip/Install/Later), transient busy feedback, or a failure
/// with the release-page fallback. Buttons dispatch the updater actions.
pub fn row_view(state: &UpdateState, theme: &crate::theme::Theme) -> impl gpui::IntoElement {
    let mut row = gpui::div()
        .id("update-row")
        .flex()
        .items_center()
        .gap(gpui::px(6.0))
        .px(gpui::px(12.0))
        .py(gpui::px(6.0))
        .text_size(crate::theme::CAPTION);

    if let Some(release) = state.available.as_ref() {
        row = row
            .child(
                gpui::div()
                    .flex_1()
                    .text_color(theme.label_primary)
                    .child(format!("Update available · v{}", release.version)),
            )
            .child(
                gpui::div()
                    .id("update-skip")
                    .cursor_pointer()
                    .px(gpui::px(4.0))
                    .text_color(theme.label_secondary)
                    .tooltip(|_, cx| {
                        cx.new(|_| crate::dashboard::TooltipLabel("Don't offer this version again"))
                            .into()
                    })
                    .child("Skip")
                    .on_click(|_, _, cx| {
                        cx.dispatch_action(&crate::actions::SkipUpdate);
                    }),
            )
            .child(
                gpui::div()
                    .id("update-install")
                    .cursor_pointer()
                    .px(gpui::px(9.0))
                    .py(gpui::px(3.0))
                    .rounded_full()
                    .bg(theme.green)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(gpui::white())
                    .tooltip(|_, cx| {
                        cx.new(|_| {
                            crate::dashboard::TooltipLabel(
                                "Download, verify, and install — the app relaunches itself",
                            )
                        })
                        .into()
                    })
                    .child("Install")
                    .on_click(|_, _, cx| {
                        cx.dispatch_action(&crate::actions::InstallUpdate);
                    }),
            )
            .child(
                gpui::div()
                    .id("update-dismiss")
                    .cursor_pointer()
                    .px(gpui::px(4.0))
                    .text_color(theme.label_secondary)
                    .tooltip(|_, cx| cx.new(|_| crate::dashboard::TooltipLabel("Later")).into())
                    .child("✕")
                    .on_click(|_, _, cx| {
                        cx.dispatch_action(&crate::actions::DismissUpdate);
                    }),
            );
    } else if let Some(busy) = state.busy.as_ref() {
        row = row.child(
            gpui::div()
                .flex_1()
                .text_color(theme.label_secondary)
                .child(busy.clone()),
        );
    } else if let Some(error) = state.error.as_ref() {
        row = row
            .child(
                gpui::div()
                    .flex_1()
                    .text_color(theme.label_secondary)
                    .child(truncate(error, 44)),
            )
            .child(
                gpui::div()
                    .id("update-release-page")
                    .cursor_pointer()
                    .px(gpui::px(4.0))
                    .text_color(theme.label_primary)
                    .child("Open Release Page")
                    .on_click(|_, _, cx| {
                        cx.dispatch_action(&crate::actions::OpenReleasePage);
                    }),
            )
            .child(
                gpui::div()
                    .id("update-dismiss-error")
                    .cursor_pointer()
                    .px(gpui::px(4.0))
                    .text_color(theme.label_secondary)
                    .child("✕")
                    .on_click(|_, _, cx| {
                        cx.dispatch_action(&crate::actions::DismissUpdate);
                    }),
            );
    }
    row
}

/// Clamp an error string to the row width (the full text stays in the log).
fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let cut: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

// MARK: - macOS install flow

/// The full install path, macOS only for now. Every step degrades to an
/// error value (the caller shows the release-page fallback); nothing here
/// panics, and a failed swap restores the old bundle.
#[cfg(target_os = "macos")]
fn install_inner(release: &ReleaseInfo) -> Result<(), String> {
    let asset = release
        .asset
        .as_ref()
        .ok_or_else(|| "release carries no zip asset — download manually".to_string())?;
    let bundle = running_bundle()
        .ok_or_else(|| "not running from a .app bundle — download manually".to_string())?;
    if bundle_string_contains_translocation(&bundle) {
        return Err(
            "app is running from a translocated location — move it to Applications first"
                .to_string(),
        );
    }
    let parent = bundle
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "cannot resolve the app's folder".to_string())?;
    ensure_writable(&parent)?;

    let bytes = updater::http_get(&asset.url).map_err(|err| format!("download failed: {err}"))?;

    // Same-volume temp folder (next to the app) so the final swap is a
    // rename, not a copy.
    let work = parent.join(format!(".nodeclub-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|err| format!("temp folder: {err}"))?;
    let result = try_install(&bundle, &work, release, asset, &bytes);
    let _ = std::fs::remove_dir_all(&work);
    result
}

#[cfg(not(target_os = "macos"))]
fn install_inner(_release: &ReleaseInfo) -> Result<(), String> {
    Err("auto-install is macOS-only for now — download manually".to_string())
}

#[cfg(target_os = "macos")]
fn try_install(
    bundle: &Path,
    work: &Path,
    release: &ReleaseInfo,
    asset: &ReleaseAsset,
    bytes: &[u8],
) -> Result<(), String> {
    // 1. Write + verify the download.
    let zip = work.join(&asset.name);
    std::fs::write(&zip, bytes).map_err(|err| format!("write download: {err}"))?;
    updater::verify_digest(&zip, asset.digest.as_deref())?;

    // 2. Extract with ditto — the same tool family that built the bundle,
    //    preserving structure and metadata.
    let extracted = work.join("extracted");
    std::fs::create_dir_all(&extracted).map_err(|err| format!("extract folder: {err}"))?;
    run_command(
        "/usr/bin/ditto",
        &[
            "-x",
            "-k",
            zip.to_str().unwrap_or_default(),
            extracted.to_str().unwrap_or_default(),
        ],
    )?;
    let new_app = extracted.join("NodeClubTracker.app");
    if !new_app.is_dir() {
        return Err("zip did not contain NodeClubTracker.app".to_string());
    }

    // 3. Identity + version checks (catches a wrong asset or a tag whose
    //    app version was never bumped).
    let new_id = plist_value(&new_app, "CFBundleIdentifier")?;
    let current_id = plist_value(bundle, "CFBundleIdentifier")?;
    if new_id != current_id {
        return Err(format!("bundle id mismatch: {new_id} vs {current_id}"));
    }
    let new_version = plist_value(&new_app, "CFBundleShortVersionString")?;
    if new_version != release.version {
        return Err(format!(
            "version mismatch: {} in zip vs {} in tag",
            new_version, release.version
        ));
    }

    // 4. Signature validity (same checks as `codesign --verify --deep
    //    --strict`; ad-hoc signatures pass — this proves bundle integrity,
    //    not a publisher identity we don't have yet).
    run_command(
        "/usr/bin/codesign",
        &[
            "--verify",
            "--deep",
            "--strict",
            new_app.to_str().unwrap_or_default(),
        ],
    )?;

    // 5. Swap: move the old bundle aside, rename the new one into place.
    //    A failed second rename restores the old bundle.
    let backup = backup_path(bundle);
    let _ = std::fs::remove_dir_all(&backup);
    std::fs::rename(bundle, &backup).map_err(|err| format!("cannot replace the app: {err}"))?;
    if let Err(err) = std::fs::rename(&new_app, bundle) {
        let _ = std::fs::rename(&backup, bundle);
        return Err(format!("swap failed: {err}"));
    }

    // 6. Relaunch: wait for this process to exit, open the new bundle,
    //    then clean up the old one.
    let script = r#"while kill -0 "$0" 2>/dev/null; do sleep 0.2; done; open "$1"; rm -rf "$2""#;
    std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .arg(std::process::id().to_string())
        .arg(bundle)
        .arg(&backup)
        .spawn()
        .map_err(|err| format!("relaunch: {err}"))?;
    Ok(())
}

/// The running `.app` bundle, when the process runs from one
/// (`…/NodeClubTracker.app/Contents/MacOS/<exe>`); `None` for bare
/// `cargo run` binaries.
#[cfg(target_os = "macos")]
fn running_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let macos_dir = exe.parent()?;
    let contents_dir = macos_dir.parent()?;
    let bundle = contents_dir.parent()?;
    if bundle.extension().and_then(|ext| ext.to_str()) == Some("app") {
        Some(bundle.to_path_buf())
    } else {
        None
    }
}

/// App Translocation runs the app from a random read-only
/// `/…/AppTranslocation/…` path; swapping there is impossible.
#[cfg(target_os = "macos")]
fn bundle_string_contains_translocation(bundle: &Path) -> bool {
    bundle.to_string_lossy().contains("AppTranslocation")
}

/// Probe that the app's folder accepts writes (a read-only `/Applications`
/// for a standard account fails here with a clear message).
#[cfg(target_os = "macos")]
fn ensure_writable(dir: &Path) -> Result<(), String> {
    let probe = dir.join(format!(".nodeclub-write-probe-{}", std::process::id()));
    std::fs::write(&probe, b"")
        .map_err(|_| "app folder is not writable — download manually".to_string())?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// `NodeClubTracker.app` → `NodeClubTracker.app.old` (a sibling, so the
/// swap renames stay on one volume).
#[cfg(target_os = "macos")]
fn backup_path(bundle: &Path) -> PathBuf {
    let mut name = bundle
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("app")
        .to_string();
    name.push_str(".old");
    bundle.with_file_name(name)
}

/// Read one key from a bundle's Info.plist via `plutil`.
#[cfg(target_os = "macos")]
fn plist_value(app: &Path, key: &str) -> Result<String, String> {
    let plist = app.join("Contents/Info.plist");
    run_command(
        "/usr/bin/plutil",
        &["-extract", key, "raw", plist.to_str().unwrap_or_default()],
    )
}

/// Run a command to completion; `Ok` carries trimmed stdout, `Err` carries
/// the command + stderr (never panics).
#[cfg(target_os = "macos")]
fn run_command(program: &str, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|err| format!("{program}: {err}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!("{program} failed: {}", stderr.trim()))
    }
}
