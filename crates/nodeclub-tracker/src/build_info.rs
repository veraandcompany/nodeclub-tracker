//! Port of `AppInfo.swift`: build metadata surfaced in the popover footer
//! and the launch/shutdown log lines. Version comes from the workspace
//! `Cargo.toml`; the build number is compiled in by `package_app.sh`
//! (`NODECLUB_BUILD_NUMBER`), falling back to "dev" for bare `cargo run`.

#[allow(dead_code)] // popover footer (phase 3) and tray tooltip use this.
pub const NAME: &str = "NodeClub Tracker";

/// `CFBundleShortVersionString` equivalent: the workspace package version.
pub fn short_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// `CFBundleVersion` equivalent, stamped at compile time by
/// `package_app.sh`; bare `cargo run` reads "dev".
pub fn build() -> &'static str {
    option_env!("NODECLUB_BUILD_NUMBER").unwrap_or("dev")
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