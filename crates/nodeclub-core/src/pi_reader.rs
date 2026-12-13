//! Port of `PiSessionReader.swift` (behaviors P1–P11, D2).
//!
//! Read-only access to pi-agent session files. Parsing is pure (bytes in,
//! models out); environment and time are injected. Never write to the
//! sessions directory.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::Path;

use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, TimeZone, Utc};
use serde::Deserialize;

use crate::usage::{PiProjectUsage, PiTurn, PiUsage, UsageSnapshot};
use crate::util::{last_path_component, walk_jsonl};

/// `nodeclub` is the provider id in `~/.pi/agent/models.json` whose baseUrl
/// is `https://api.nodeclub.ai/v1`, so filtering on it means "tokens served
/// by NodeClub" — not tokens from any backend pi happens to use.
pub fn default_providers() -> HashSet<String> {
    HashSet::from(["nodeclub".to_string()])
}

/// `PI_PROVIDERS` (comma-separated ids, whitespace-trimmed, empties dropped);
/// blank or unset → default (D2).
pub fn providers_from_env(env_get: &dyn Fn(&str) -> Option<OsString>) -> HashSet<String> {
    if let Some(value) = env_get("PI_PROVIDERS") {
        let ids: HashSet<String> = value
            .to_string_lossy()
            .split(',')
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty())
            .collect();
        if !ids.is_empty() {
            return ids;
        }
    }
    default_providers()
}

/// A parsed session file: header cwd + assistant turns.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParsedSession {
    pub cwd: Option<String>,
    pub turns: Vec<PiTurn>,
}

// MARK: - Pure parsing

/// Parse one session file's JSONL bytes into its header cwd + assistant
/// turns. Malformed lines are skipped, never fatal (P1).
pub fn parse_session_bytes(data: &[u8]) -> ParsedSession {
    let text = String::from_utf8_lossy(data);
    let lines: Vec<&str> = text.split('\n').filter(|line| !line.is_empty()).collect();
    parse_session_lines(&lines)
}

/// Parse pre-split lines (the Swift tests call this variant directly).
pub fn parse_session_lines(lines: &[&str]) -> ParsedSession {
    let mut cwd: Option<String> = None;
    let mut turns: Vec<PiTurn> = Vec::new();
    for line in lines {
        // Any type mismatch in a mapped field (e.g. usage.input as a string)
        // fails the whole line (P2); unknown fields are ignored.
        let Ok(entry) = serde_json::from_str::<Entry>(line) else {
            continue;
        };
        // cwd = the first session entry that *has* one; an entry without cwd
        // doesn't lock it (P3).
        if entry.entry_type == "session" && cwd.is_none() {
            cwd = entry.cwd;
        }
        let Some(message) = entry.message else {
            continue;
        };
        if entry.entry_type != "message" || message.role != "assistant" {
            continue;
        }
        let Some(usage) = message.usage else {
            continue;
        };
        // P4: a turn needs a parseable ISO 8601 timestamp (with or without
        // fractional seconds, with a zone).
        let Some(timestamp) = entry
            .timestamp
            .as_deref()
            .and_then(parse_iso8601)
        else {
            continue;
        };
        let input = usage.input.unwrap_or(0);
        let output = usage.output.unwrap_or(0);
        turns.push(PiTurn {
            timestamp,
            provider: message.provider,
            model: message.model,
            usage: PiUsage {
                input,
                output,
                cache_read: usage.cache_read.unwrap_or(0),
                cache_write: usage.cache_write.unwrap_or(0),
                reasoning: usage.reasoning.unwrap_or(0),
                // P5: missing totalTokens → input + output.
                total_tokens: usage.total_tokens.unwrap_or(input + output),
                cost: usage.cost.and_then(|cost| cost.total).unwrap_or(0.0),
                turn_count: 1,
            },
        });
    }
    ParsedSession { cwd, turns }
}

/// ISO 8601 with internet date-time format, fractional seconds optional
/// (P4). Mirrors Swift's ISO8601DateFormatter [.withInternetDateTime] pair.
fn parse_iso8601(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .map(|dt| dt.with_timezone(&Utc))
        .ok()
}

// MARK: - Aggregation

/// Scan a sessions directory and roll up all-time / today / per-project
/// usage (P6–P11). `providers`, `now`, and the day offset are injected so
/// "today" and day keys are deterministic in tests.
pub fn snapshot(
    sessions_dir: &Path,
    providers: &HashSet<String>,
    now: DateTime<Utc>,
    day_offset: FixedOffset,
) -> UsageSnapshot {
    let day_start = start_of_local_day(now, day_offset);
    let mut all_time = PiUsage::ZERO;
    let mut today = PiUsage::ZERO;
    let mut by_model: HashMap<String, PiUsage> = HashMap::new();
    let mut today_by_model: HashMap<String, PiUsage> = HashMap::new();
    let mut by_day: HashMap<String, PiUsage> = HashMap::new();
    let mut projects: HashMap<String, PiProjectUsage> = HashMap::new();
    let mut session_count = 0i64;

    walk_jsonl(sessions_dir, &mut |path| {
        let Ok(data) = fs::read(path) else {
            return;
        };
        let session = parse_session_bytes(&data);
        // P7: sessions without cwd are skipped entirely.
        let Some(cwd) = session.cwd else {
            return;
        };
        // Inference-specific filter: keep only turns from configured
        // providers; provider-less turns never count (P7).
        let turns: Vec<PiTurn> = session
            .turns
            .into_iter()
            .filter(|turn| {
                turn.provider
                    .as_deref()
                    .is_some_and(|provider| providers.contains(provider))
            })
            .collect();
        // A session with zero kept turns is excluded entirely (P7).
        if turns.is_empty() {
            return;
        }
        session_count += 1;
        // P8: project keyed by the raw cwd string.
        let project = projects.entry(cwd.clone()).or_insert_with(|| PiProjectUsage {
            name: last_path_component(&cwd),
            path: cwd.clone(),
            usage: PiUsage::ZERO,
            session_count: 0,
            last_activity: None,
        });
        project.session_count += 1;

        for turn in turns {
            all_time += turn.usage;
            *by_day
                .entry(day_key(turn.timestamp, day_offset))
                .or_default() += turn.usage;
            // P9: today only for turns within [start of local day, now];
            // future turns still count in by_day/all_time.
            if turn.timestamp >= day_start && turn.timestamp <= now {
                today += turn.usage;
                if let Some(model) = &turn.model {
                    // P10: empty string is a valid model key.
                    *today_by_model.entry(model.clone()).or_default() += turn.usage;
                }
            }
            if let Some(model) = &turn.model {
                *by_model.entry(model.clone()).or_default() += turn.usage;
            }
            project.usage += turn.usage;
            project.last_activity = Some(
                project
                    .last_activity
                    .map_or(turn.timestamp, |max| max.max(turn.timestamp)),
            );
        }
    });

    UsageSnapshot {
        all_time,
        today,
        by_model,
        today_by_model,
        by_day,
        by_project: crate::usage::sort_projects(projects.into_values().collect()),
        session_count,
        collected_at: now,
    }
}

/// Local calendar date key `%04d-%02d-%02d` (A3), at the injected offset.
pub fn day_key(timestamp: DateTime<Utc>, offset: FixedOffset) -> String {
    let local = timestamp.with_timezone(&offset);
    format!(
        "{:04}-{:02}-{:02}",
        local.year(),
        local.month(),
        local.day()
    )
}

/// Start of the local calendar day containing `now`, at `offset` (DST-safe
/// via chrono's timezone conversion; a nonexistent local midnight — a DST
/// spring-forward at midnight — falls back to the earliest interpretation).
pub fn start_of_local_day(now: DateTime<Utc>, offset: FixedOffset) -> DateTime<Utc> {
    let local = now.with_timezone(&offset);
    NaiveDate::from_ymd_opt(local.year(), local.month(), local.day())
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .and_then(|midnight| offset.from_local_datetime(&midnight).earliest())
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or(now)
}

// MARK: - Wire format (subset of pi's session JSONL; private, maps only the
// fields we need)

#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "type")]
    entry_type: String,
    cwd: Option<String>,
    timestamp: Option<String>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    role: String,
    provider: Option<String>,
    model: Option<String>,
    usage: Option<Usage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Usage {
    input: Option<i64>,
    output: Option<i64>,
    cache_read: Option<i64>,
    cache_write: Option<i64>,
    reasoning: Option<i64>,
    total_tokens: Option<i64>,
    cost: Option<Cost>,
}

#[derive(Deserialize)]
struct Cost {
    total: Option<f64>,
}