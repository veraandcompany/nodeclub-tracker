//! Port of `VerboseLogger.swift` (behaviors R7–R9).
//!
//! File logger for troubleshooting crashes and misbehavior. Two
//! independent layers:
//!
//! 1. **Chatty logging** (toggle-gated, R8). The "Verbose logging" Settings
//!    switch gates [`log`]. While enabled, each dashboard refresh appends
//!    detail lines, so the last lines before a death show exactly what the
//!    app was doing. The flag is *injected* (the Swift `UserDefaults` suite
//!    never appears in core); markers bypass the gate so the disable event
//!    is recorded before the flag turns off.
//!
//! 2. **Crash capture** (always on once installed, R9).
//!    [`install_crash_handlers`] registers handlers for fatal signals that
//!    dump a backtrace to the same file *regardless* of the toggle — a
//!    crash dump is one event, not chatter. A Rust panic hook replaces the
//!    ObjC-exception handler. SIGKILL/SIGSTOP are uncatchable by design;
//!    for external kills the chatty layer plus the clean-shutdown line is
//!    the evidence.
//!
//! The log defaults to `~/.nodeclub-tracker/logs/nodeclub-tracker.log`,
//! overridable via `PI_LOG_FILE`. Past 2,000,000 bytes it rotates to
//! `nodeclub-tracker.log.old` (one generation). Logging must never crash
//! the app: every I/O failure is swallowed.

use std::ffi::{CStr, CString, OsString};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chrono::{DateTime, Datelike, FixedOffset, Timelike, Utc};

/// The Settings toggle key ("verboseLogging"); read by the app shell from
/// UserDefaults, injected here as a bool (R8).
#[allow(dead_code)]
pub const VERBOSE_LOGGING_KEY: &str = "verboseLogging";

const MAX_LOG_BYTES: u64 = 2_000_000;
const OLD_FILE_NAME: &str = "nodeclub-tracker.log.old";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Level {
    #[default]
    Info,
    Error,
    Fatal,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Info => "info",
            Level::Error => "error",
            Level::Fatal => "fatal",
        }
    }
}

/// `~/.nodeclub-tracker/logs/nodeclub-tracker.log`, overridable via
/// `PI_LOG_FILE` (env injected; D5-style).
pub fn default_log_file(home: &Path, env_get: &dyn Fn(&str) -> Option<OsString>) -> PathBuf {
    match env_get("PI_LOG_FILE") {
        Some(value) => PathBuf::from(value),
        None => home
            .join(".nodeclub-tracker")
            .join("logs")
            .join("nodeclub-tracker.log"),
    }
}

// MARK: - Chatty logging (toggle-gated)

/// Append one detail line at the current local time; a no-op unless
/// `verbose` is on (R8).
pub fn log(message: &str, level: Level, verbose: bool, path: &Path) {
    if !verbose {
        return;
    }
    let now = chrono::Local::now();
    append_line(level, message, path, now.with_timezone(&Utc), *now.offset());
}

/// Marker lines for toggle flips (R8): they bypass the gate so the
/// *disable* event is still recorded before the flag turns off.
pub fn log_enabled_marker(pid: u32, path: &Path) {
    append_line(
        Level::Info,
        &format!("verbose logging enabled (pid {pid})"),
        path,
        Utc::now(),
        chrono::Local::now().offset().to_owned(),
    );
}

pub fn log_disabled_marker(pid: u32, path: &Path) {
    append_line(
        Level::Info,
        &format!("verbose logging disabled (pid {pid})"),
        path,
        Utc::now(),
        chrono::Local::now().offset().to_owned(),
    );
}

// MARK: - Appending

/// Append a timestamped line: `yyyy-MM-dd HH:mm:ss [level] message\n`
/// (R7) in the injected local offset. Never throws; injected time makes it
/// pin-testable against a temp file.
pub fn append_line(
    level: Level,
    message: &str,
    path: &Path,
    now: DateTime<Utc>,
    offset: FixedOffset,
) {
    let line = format!(
        "{} [{}] {}\n",
        timestamp(now, offset),
        level.as_str(),
        message
    );
    // Logging must never take the app down with it: every failure ignored.
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    rotate_if_needed(path);
    let result = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| {
            file.write_all(line.as_bytes())?;
            file.sync_all()
        });
    let _ = result;
}

/// Past [`MAX_LOG_BYTES`], shift one generation: the fixed
/// `nodeclub-tracker.log.old` sibling is replaced by the current file
/// (verbatim from Swift — the old name does not track the file name).
fn rotate_if_needed(path: &Path) {
    let Ok(metadata) = fs::metadata(path) else {
        return;
    };
    if metadata.len() <= MAX_LOG_BYTES {
        return;
    }
    let Some(dir) = path.parent() else {
        return;
    };
    let old = dir.join(OLD_FILE_NAME);
    let _ = fs::remove_file(&old);
    let _ = fs::rename(path, &old);
}

/// "2026-07-03 14:22:31" in the given offset. Pure and pin-testable.
pub fn timestamp(now: DateTime<Utc>, offset: FixedOffset) -> String {
    let local = now.with_timezone(&offset);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        local.year(),
        local.month(),
        local.day(),
        local.hour(),
        local.minute(),
        local.second()
    )
}

// MARK: - Crash capture (R9)

/// Signal name for the crash header; unknown numbers are "UNKNOWN".
pub fn signal_name(signal_number: i32) -> &'static str {
    match signal_number {
        n if n == libc::SIGSEGV => "SIGSEGV",
        n if n == libc::SIGBUS => "SIGBUS",
        n if n == libc::SIGFPE => "SIGFPE",
        n if n == libc::SIGILL => "SIGILL",
        n if n == libc::SIGTRAP => "SIGTRAP",
        n if n == libc::SIGABRT => "SIGABRT",
        _ => "UNKNOWN",
    }
}

/// The crash header (R9): `\n=== FATAL SIGNAL n (NAME) pid P at <asctime>
/// ===\n`, with the asctime truncated to 24 chars (the full `asctime_r`
/// form "Thu Jul  3 14:22:31 2026\n" is exactly 24 chars before its
/// newline). Pure so the format is pin-testable.
pub fn crash_header(signal_number: i32, asctime: &str, pid: i32) -> String {
    let stamped: String = asctime.chars().take(24).collect();
    format!(
        "\n=== FATAL SIGNAL {} ({}) pid {} at {} ===\n",
        signal_number,
        signal_name(signal_number),
        pid,
        stamped
    )
}

/// Process-lifetime pinned log path; the signal handler must not touch
/// env or allocate, so it is captured at install time.
static CRASH_LOG_PATH: OnceLock<CString> = OnceLock::new();

/// Register handlers for fatal signals plus the panic hook. Call once at
/// launch. SIGKILL/SIGSTOP cannot be caught. The path is pinned up front;
/// the signal handler only does async-signal-safe-ish calls
/// (open/write/backtrace, no Foundation, no allocation).
pub fn install_crash_handlers(log_path: &Path) {
    if let Ok(c_string) = CString::new(log_path.to_string_lossy().as_bytes()) {
        let _ = CRASH_LOG_PATH.set(c_string);
    }
    for signal_number in [
        libc::SIGSEGV,
        libc::SIGBUS,
        libc::SIGFPE,
        libc::SIGILL,
        libc::SIGTRAP,
        libc::SIGABRT,
    ] {
        unsafe {
            // libc::signal takes the handler as a bare integer — the
            // function's own address (passing the address *of* a pointer
            // variable would make the kernel jump to the stack slot).
            // `libc::signal` takes the handler as a bare integer (the
            // function's own address); the cast is required by the C API.
            #[allow(function_casts_as_integer)]
            let handler = crash_signal_handler as usize;
            libc::signal(signal_number, handler);
        }
    }
    std::panic::set_hook(Box::new(|info| {
        // The panic hook replaces Swift's uncaught-ObjC-exception handler
        // (R9): one `[fatal]` line with message + location + backtrace,
        // then abort so the SIGABRT handler records a native dump too.
        let location = info
            .location()
            .map(|loc| format!("{}:{}", loc.file(), loc.line()))
            .unwrap_or_else(|| "<unknown>".to_string());
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "<no message>".to_string());
        if let Some(path) = CRASH_LOG_PATH.get() {
            let path = Path::new(path.to_str().unwrap_or_default());
            append_line(
                Level::Fatal,
                &format!(
                    "panic: {message} at {location}\n{}",
                    std::backtrace::Backtrace::force_capture()
                ),
                path,
                Utc::now(),
                chrono::Local::now().offset().to_owned(),
            );
        }
        std::process::abort();
    }));
}

unsafe extern "C" {
    fn backtrace(frames: *mut *mut std::ffi::c_void, size: libc::c_int) -> libc::c_int;
    fn backtrace_symbols_fd(
        frames: *const *mut std::ffi::c_void,
        size: libc::c_int,
        fd: libc::c_int,
    );
}

extern "C" fn crash_signal_handler(signal_number: libc::c_int) {
    // SAFETY: installed by us at launch; re-raises with the default
    // handler so the system still writes a crash report.
    unsafe { handle_fatal_signal(signal_number) }
}

/// Deliberately limited to async-signal-safe-ish calls (open/write/
/// backtrace, no allocator, no Foundation).
unsafe fn handle_fatal_signal(signal_number: libc::c_int) {
    unsafe {
        if let Some(path) = CRASH_LOG_PATH.get() {
            let fd = libc::open(
                path.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND,
                0o644,
            );
            if fd >= 0 {
                // asctime_r format: "Thu Jul  3 14:22:31 2026"; 24 chars used.
                let mut time_now: libc::time_t = 0;
                libc::time(&mut time_now);
                let mut time_info: libc::tm = std::mem::zeroed();
                let mut timestamp = [0i8; 64];
                if !libc::localtime_r(&time_now, &mut time_info).is_null() {
                    libc::asctime_r(&time_info, timestamp.as_mut_ptr());
                }
                // asctime_r writes 26 bytes (25 chars + NUL) into a 64-byte
                // zeroed buffer; stop at the first NUL instead of validating
                // the whole buffer (interior NULs would fail from_bytes_with_nul).
                let bytes =
                    std::slice::from_raw_parts(timestamp.as_ptr() as *const u8, timestamp.len());
                let asctime = bytes
                    .iter()
                    .position(|&b| b == 0)
                    .and_then(|nul| CStr::from_bytes_with_nul(&bytes[..nul + 1]).ok())
                    .map(|c| c.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let header = crash_header(signal_number, &asctime, std::process::id() as i32);
                libc::write(fd, header.as_ptr() as *const _, header.len());

                let mut frames: [*mut std::ffi::c_void; 128] = [std::ptr::null_mut(); 128];
                let frame_count = backtrace(frames.as_mut_ptr(), 128);
                if frame_count > 0 {
                    backtrace_symbols_fd(frames.as_ptr(), frame_count, fd);
                }

                let footer = "=== end of crash dump ===\n";
                libc::write(fd, footer.as_ptr() as *const _, footer.len());
                libc::fsync(fd);
                libc::close(fd);
            }
        }
        restore_and_reraise(signal_number);
    }
}

fn restore_and_reraise(signal_number: libc::c_int) {
    unsafe {
        libc::signal(signal_number, libc::SIG_DFL);
        libc::raise(signal_number);
        // Unreachable: raise with the default handler terminates the process.
        libc::_exit(128 + signal_number);
    }
}
