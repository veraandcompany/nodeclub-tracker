//! Port of `PiDashboardModel.swift`'s I/O half (behaviors R1, A8).
//!
//! One scan runs all sources in order — pi → OpenCode → Hermes snapshots →
//! merged → load history → merge (366-day retention) → conditional save →
//! agents — and publishes the results together. Every path, time, and
//! offset is injected; the app shell decides where to run it (off the UI
//! thread) and turns the results into UI state.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, FixedOffset, Utc};

use crate::format;
use crate::hermes::{self, HermesAgent};
use crate::history::{self, PiUsageHistory};
use crate::opencode;
use crate::pi_reader;
use crate::pi_watcher::{self, Status};
use crate::usage::{PiUsage, UsageSnapshot};

/// All injected inputs of one scan (R1). `opencode_db` and the Hermes
/// database list may point at missing paths — readers degrade to empty
/// snapshots, so a scan never fails wholesale (best-effort per source).
pub struct ScanInputs<'a> {
    pub sessions_dir: &'a Path,
    pub history_file: &'a Path,
    pub providers: &'a HashSet<String>,
    pub opencode_db: &'a Path,
    pub hermes_db_paths: &'a [PathBuf],
    pub now: DateTime<Utc>,
    pub day_offset: FixedOffset,
}

/// One live agent from either watcher, in scan-local time. The two
/// watchers disagree on the underlying clock type (`SystemTime` vs chrono);
/// the scan is where they meet, so agents are normalized here.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanAgent {
    pub id: String,
    pub project: String,
    pub status: Status,
    pub last_activity: DateTime<Utc>,
}

/// Everything one refresh produces; published together (R1/R2).
#[derive(Debug, Clone, PartialEq)]
pub struct ScanOutput {
    pub pi: UsageSnapshot,
    pub opencode: UsageSnapshot,
    pub hermes: UsageSnapshot,
    pub history: PiUsageHistory,
    pub agents: Vec<ScanAgent>,
}

/// History retention: 366 days so the "Year" window stays complete; the
/// JSON stays ~40 KB (A8).
const RETAINED_DAYS: usize = 366;

/// Run one full scan, in the Swift order. Pure with respect to global
/// state: everything comes from `inputs`.
pub fn run(inputs: &ScanInputs<'_>) -> ScanOutput {
    let pi = pi_reader::snapshot(
        inputs.sessions_dir,
        inputs.providers,
        inputs.now,
        inputs.day_offset,
    );
    let opencode = opencode::snapshot(
        inputs.opencode_db,
        inputs.providers,
        inputs.now,
        inputs.day_offset,
    );
    let hermes = hermes::snapshot(inputs.hermes_db_paths, inputs.now, inputs.day_offset);

    let combined = UsageSnapshot::merged(&[pi.clone(), opencode.clone(), hermes.clone()]);
    let persisted = history::load(inputs.history_file);
    // UsageSnapshot rollups are HashMaps; the history store is a BTreeMap.
    let live_days: BTreeMap<String, PiUsage> = combined
        .by_day
        .iter()
        .map(|(key, value)| (key.clone(), *value))
        .collect();
    let merged = history::merged(
        &live_days,
        &persisted,
        RETAINED_DAYS,
        inputs.now,
        inputs.day_offset,
    );
    // The merge is idempotent, so rewriting the same bytes every cycle is
    // pure disk wear: save only when something changed (A8).
    if merged != persisted {
        history::save(&merged, inputs.history_file);
    }

    ScanOutput {
        pi,
        opencode,
        hermes,
        history: merged,
        agents: collect_agents(inputs),
    }
}

/// pi agents + Hermes agents, most recent first (ties broken by id for
/// deterministic output — the deliberate stable-sort deviation).
fn collect_agents(inputs: &ScanInputs<'_>) -> Vec<ScanAgent> {
    let mut agents: Vec<ScanAgent> = pi_watcher::find_agents(
        inputs.sessions_dir,
        SystemTime::from(inputs.now),
        pi_watcher::DEFAULT_WORKING_WINDOW,
        pi_watcher::DEFAULT_RECENT_WINDOW,
    )
    .into_iter()
    .map(|agent| ScanAgent {
        id: agent.id,
        project: agent.project,
        status: agent.status,
        last_activity: DateTime::<Utc>::from(agent.last_activity),
    })
    .collect();
    agents.extend(
        hermes::find_agents(
            inputs.hermes_db_paths,
            inputs.now,
            hermes::DEFAULT_WORKING_WINDOW,
            hermes::DEFAULT_RECENT_WINDOW,
        )
        .into_iter()
        .map(ScanAgent::from),
    );
    agents.sort_by(|a, b| {
        b.last_activity
            .cmp(&a.last_activity)
            .then_with(|| a.id.cmp(&b.id))
    });
    agents
}

impl From<HermesAgent> for ScanAgent {
    fn from(agent: HermesAgent) -> Self {
        ScanAgent {
            id: agent.id,
            project: agent.project,
            status: agent.status,
            last_activity: agent.last_activity,
        }
    }
}

// MARK: - Log line formats (R6)

/// `refresh: pi N sessions, M projects, today X tokens` — same shape for
/// `opencode` and `hermes` (R6). Token counts go through the shared
/// formatter so the log matches the popover exactly.
pub fn source_log_line(source: &str, snapshot: &UsageSnapshot) -> String {
    format!(
        "refresh: {source} {} sessions, {} projects, today {} tokens",
        snapshot.session_count,
        snapshot.by_project.len(),
        format::tokens(snapshot.today.total_tokens)
    )
}

/// `refresh: N agents, W working, I idle` (R6).
pub fn agents_log_line(agents: &[ScanAgent]) -> String {
    let working = agents
        .iter()
        .filter(|agent| agent.status == Status::Working)
        .count();
    let idle = agents.len() - working;
    format!(
        "refresh: {} agents, {working} working, {idle} idle",
        agents.len()
    )
}
