//! `nodeclub-core`: pure logic ported from `Sources/NodeClubTrackerCore`.
//!
//! No GPUI, no platform UI, no global environment reads (behaviors are pinned
//! by tests under `tests/`). Environment and paths are injected by callers.

pub mod endpoint;
pub mod format;
pub mod hermes;
pub mod history;
pub mod logger;
pub mod opencode;
pub mod pi_reader;
pub mod pi_watcher;
pub mod scan;
pub mod updater;
pub mod usage;
pub mod wrapped;

pub(crate) mod sqlite_util;
pub mod util;
