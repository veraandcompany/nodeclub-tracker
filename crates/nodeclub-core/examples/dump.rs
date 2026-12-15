//! Golden-diff dumper for the Rust side (master plan, phase 0 step 2;
//! deleted at cut-over along with the Swift `snapshot-dump` target).
//!
//! Scans the same fixtures the Swift dumper runs against and prints
//! canonical JSON — one pretty-printed document per section, keys sorted
//! (BTreeMap / serde default field order), timestamps as RFC 3339, floats
//! with 12 significant digits so Swift's `%g`-style shortest round-trip
//! values (`1e-314`, `4.9e-324`) survive serde's shorter `1e-313`/`5e-324`.
//!
//! Usage:
//!
//! ```sh
//! cargo run -q -p nodeclub-core --example dump -- \
//!     --sessions <dir> --opencode <db> --hermes <db[,db...]> \
//!     --history <file> --now <epoch-secs> [--utc-offset <secs>]
//! ```
//!
//! The history file is only *read*, never written: both dumpers load the
//! same copy so neither scan can mutate the other's inputs. The
//! conditional-save behavior (A8) is covered by the ported tests instead.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::time::SystemTime;

use chrono::{DateTime, FixedOffset, SecondsFormat, Utc};
use nodeclub_core::history::{self, PiUsageHistory};
use nodeclub_core::opencode;
use nodeclub_core::pi_reader;
use nodeclub_core::pi_watcher::{self, Status};
use nodeclub_core::usage::{PiProjectUsage, PiUsage, UsageSnapshot};

fn main() {
    let args = Args::parse(std::env::args().skip(1));
    let now = args.now_dt();
    let offset = FixedOffset::east_opt(args.utc_offset).expect("--utc-offset out of range");

    let providers: HashSet<String> = ["nodeclub".to_string()].into_iter().collect();

    let pi = pi_reader::snapshot(&args.sessions, &providers, now, offset);
    let open = opencode::snapshot(&args.opencode, &providers, now, offset);
    let hermes = nodeclub_core::hermes::snapshot(&args.hermes, now, offset);
    let merged = UsageSnapshot::merged(&[pi.clone(), open.clone(), hermes.clone()]);

    let persisted = history::load(&args.history);
    let live_days: BTreeMap<String, PiUsage> =
        merged.by_day.iter().map(|(k, v)| (k.clone(), *v)).collect();
    let merged_history = history::merged(&live_days, &persisted, 366, now, offset);

    println!("# pi");
    print_snapshot(&pi);
    println!("# opencode");
    print_snapshot(&open);
    println!("# hermes");
    print_snapshot(&hermes);
    println!("# merged");
    print_snapshot(&merged);
    println!("# history_persisted");
    print_history(&persisted);
    println!("# history_merged");
    print_history(&merged_history);
    println!("# agents");
    print_agents(&args);
}

// MARK: - Output

fn print_snapshot(snapshot: &UsageSnapshot) {
    println!(
        "{}",
        serde_json::to_string_pretty(&JsonSnapshot {
            all_time: &snapshot.all_time,
            today: &snapshot.today,
            by_model: sorted_map(&snapshot.by_model),
            today_by_model: sorted_map(&snapshot.today_by_model),
            by_day: sorted_map(&snapshot.by_day),
            by_project: snapshot
                .by_project
                .iter()
                .map(JsonProject::from)
                .collect::<Vec<_>>(),
            session_count: snapshot.session_count,
            collected_at: rfc3339(snapshot.collected_at),
        })
        .unwrap()
    );
}

/// RFC 3339 with millisecond precision — chrono's serializer otherwise
/// drops the trailing `.0` and Swift's `ISO8601DateFormatter` keeps it.
fn rfc3339(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn print_history(history: &PiUsageHistory) {
    println!(
        "{}",
        serde_json::to_string_pretty(&BTreeMap::from([("days", &history.days)])).unwrap()
    );
}

fn print_agents(args: &Args) {
    // pi watcher + hermes watcher, normalized into scan::run's order: most
    // recent first, ties broken by id (the documented stable-sort
    // deviation — the Swift dumper mirrors it).
    let mut agents: Vec<JsonAgent> = pi_watcher::find_agents(
        &args.sessions,
        SystemTime::from(args.now_dt()),
        pi_watcher::DEFAULT_WORKING_WINDOW,
        pi_watcher::DEFAULT_RECENT_WINDOW,
    )
    .into_iter()
    .map(|agent| JsonAgent {
        id: agent.id,
        project: agent.project,
        status: status_name(agent.status),
        last_activity: rfc3339(DateTime::<Utc>::from(agent.last_activity)),
    })
    .collect();
    agents.extend(
        nodeclub_core::hermes::find_agents(
            &args.hermes,
            args.now_dt(),
            nodeclub_core::hermes::DEFAULT_WORKING_WINDOW,
            nodeclub_core::hermes::DEFAULT_RECENT_WINDOW,
        )
        .into_iter()
        .map(|agent| JsonAgent {
            id: agent.id,
            project: agent.project,
            status: status_name(agent.status),
            last_activity: rfc3339(agent.last_activity),
        }),
    );
    agents.sort_by(|a, b| {
        b.last_activity.cmp(&a.last_activity).then_with(|| a.id.cmp(&b.id))
    });
    println!("{}", serde_json::to_string_pretty(&agents).unwrap());
}

fn status_name(status: Status) -> &'static str {
    match status {
        Status::Working => "working",
        Status::Idle => "idle",
    }
}

fn sorted_map(map: &HashMap<String, PiUsage>) -> BTreeMap<&str, &PiUsage> {
    map.iter().map(|(k, v)| (k.as_str(), v)).collect()
}

// MARK: - JSON shapes

#[derive(serde::Serialize)]
struct JsonSnapshot<'a> {
    all_time: &'a PiUsage,
    today: &'a PiUsage,
    by_model: BTreeMap<&'a str, &'a PiUsage>,
    today_by_model: BTreeMap<&'a str, &'a PiUsage>,
    by_day: BTreeMap<&'a str, &'a PiUsage>,
    by_project: Vec<JsonProject<'a>>,
    session_count: i64,
    collected_at: String,
}

#[derive(serde::Serialize)]
struct JsonProject<'a> {
    name: &'a str,
    path: &'a str,
    usage: &'a PiUsage,
    session_count: i64,
    last_activity: Option<String>,
}

impl<'a> From<&'a PiProjectUsage> for JsonProject<'a> {
    fn from(project: &'a PiProjectUsage) -> Self {
        Self {
            name: &project.name,
            path: &project.path,
            usage: &project.usage,
            session_count: project.session_count,
            last_activity: project.last_activity.map(rfc3339),
        }
    }
}

#[derive(serde::Serialize)]
struct JsonAgent {
    id: String,
    project: String,
    status: &'static str,
    last_activity: String,
}

// MARK: - Arguments

struct Args {
    sessions: PathBuf,
    opencode: PathBuf,
    hermes: Vec<PathBuf>,
    history: PathBuf,
    now: i64,
    utc_offset: i32,
}

impl Args {
    fn now_dt(&self) -> DateTime<Utc> {
        DateTime::<Utc>::from_timestamp(self.now, 0).unwrap()
    }

    fn parse(argv: impl Iterator<Item = String>) -> Self {
        let mut sessions = None;
        let mut opencode_db = None;
        let mut hermes = Vec::new();
        let mut history = None;
        let mut now = None;
        let mut utc_offset = 0;

        let mut argv = argv;
        while let Some(arg) = argv.next() {
            let mut value = |name: &str| {
                argv.next()
                    .unwrap_or_else(|| panic!("{name} requires a value"))
            };
            match arg.as_str() {
                "--sessions" => sessions = Some(PathBuf::from(value("--sessions"))),
                "--opencode" => opencode_db = Some(PathBuf::from(value("--opencode"))),
                "--hermes" => hermes = split_paths(&value("--hermes")),
                "--history" => history = Some(PathBuf::from(value("--history"))),
                "--now" => now = Some(value("--now").parse().expect("--now must be an integer")),
                "--utc-offset" => {
                    utc_offset = value("--utc-offset").parse().expect("--utc-offset must be an integer")
                }
                other => panic!("unknown argument: {other}"),
            }
        }

        Self {
            sessions: require("--sessions", sessions),
            opencode: require("--opencode", opencode_db),
            hermes,
            history: require("--history", history),
            now: now.expect("--now is required (pin it; both dumpers run at the same instant)"),
            utc_offset,
        }
    }
}

fn require(name: &str, value: Option<PathBuf>) -> PathBuf {
    value.unwrap_or_else(|| panic!("{name} is required"))
}

fn split_paths(value: &str) -> Vec<PathBuf> {
    value
        .split(',')
        .filter(|entry| !entry.is_empty())
        .map(PathBuf::from)
        .collect()
}