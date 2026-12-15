//! Port of `AppInfo.swift`: build metadata surfaced in the popover footer
//! and the launch/shutdown log lines. Version comes from Cargo; the build
//! number is stamped by `package_app.sh` in phase 4 (until then "dev").

#[allow(dead_code)] // popover footer (phase 3) and tray tooltip use this.
pub const NAME: &str = "NodeClub Tracker";

/// `CFBundleShortVersionString` equivalent: the workspace package version.
pub fn short_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// `CFBundleVersion` equivalent; phase 4 stamps the real build number into
/// `Config/Info.plist` and this placeholder keeps the log lines stable.
pub fn build() -> &'static str {
    "dev"
}

/// `launch: version V build B, pid P` (R6).
pub fn launch_line() -> String {
    format!(
        "launch: version {} build {}, pid {}",
        short_version(),
        build(),
        std::process::id()
    )
}

/// `shutdown: clean termination, pid P` (R6).
pub fn shutdown_line() -> String {
    format!(
        "shutdown: clean termination, pid {}",
        std::process::id()
    )
}