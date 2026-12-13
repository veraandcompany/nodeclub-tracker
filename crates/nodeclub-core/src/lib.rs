//! `nodeclub-core`: pure logic ported from `Sources/NodeClubTrackerCore`.
//!
//! No GPUI, no platform UI, no global environment reads (behaviors are pinned
//! by tests under `tests/`). Environment and paths are injected by callers.

pub mod pi_watcher;