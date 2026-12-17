//! Port of `PiUsage.swift` (behaviors A1, A2): additive usage totals, turn
//! and project rollups, and cross-source snapshot merging.

use std::collections::HashMap;
use std::ops::{Add, AddAssign};

use chrono::{DateTime, Datelike, FixedOffset, Utc};
use serde::{Deserialize, Serialize};

/// Additive token/cost totals from agent session data.
///
/// Serde is camelCase to match the persisted history file byte-for-byte
/// (A7): `cacheRead`, `totalTokens`, `turnCount`, …
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PiUsage {
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    pub reasoning: i64,
    pub total_tokens: i64,
    pub cost: f64,
    pub turn_count: i64,
}

impl PiUsage {
    pub const ZERO: Self = Self {
        input: 0,
        output: 0,
        cache_read: 0,
        cache_write: 0,
        reasoning: 0,
        total_tokens: 0,
        cost: 0.0,
        turn_count: 0,
    };
}

/// Sums all 8 fields (A1).
impl Add for PiUsage {
    type Output = Self;

    fn add(self, rhs: Self) -> Self {
        Self {
            input: self.input + rhs.input,
            output: self.output + rhs.output,
            cache_read: self.cache_read + rhs.cache_read,
            cache_write: self.cache_write + rhs.cache_write,
            reasoning: self.reasoning + rhs.reasoning,
            total_tokens: self.total_tokens + rhs.total_tokens,
            cost: self.cost + rhs.cost,
            turn_count: self.turn_count + rhs.turn_count,
        }
    }
}

impl AddAssign for PiUsage {
    fn add_assign(&mut self, rhs: Self) {
        *self = *self + rhs;
    }
}

/// One assistant turn with usage, as recorded in a session file.
#[derive(Debug, Clone, PartialEq)]
pub struct PiTurn {
    pub timestamp: DateTime<Utc>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub usage: PiUsage,
}

/// A project (working directory) rollup across its session files.
#[derive(Debug, Clone, PartialEq)]
pub struct PiProjectUsage {
    pub name: String,
    pub path: String,
    pub usage: PiUsage,
    pub session_count: i64,
    pub last_activity: Option<DateTime<Utc>>,
}

/// Aggregated usage snapshot across all tracked sessions, any source.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageSnapshot {
    pub all_time: PiUsage,
    pub today: PiUsage,
    pub by_model: HashMap<String, PiUsage>,
    pub today_by_model: HashMap<String, PiUsage>,
    /// Per-model usage bucketed by day key ("yyyy-MM-dd"), so the UI can
    /// slice the model split by calendar period (Today/Month/Year).
    pub by_model_by_day: HashMap<String, HashMap<String, PiUsage>>,
    pub by_day: HashMap<String, PiUsage>,
    /// Usage bucketed by local hour (`history::hour_key`), powering the
    /// Today view's hourly chart. Live-scan data only (history backfill is
    /// daily).
    pub by_hour: HashMap<String, PiUsage>,
    /// Per-project usage bucketed by day key, keyed by project path — the
    /// period-scoped Projects list (Today/Month/Year).
    pub by_project_by_day: HashMap<String, HashMap<String, PiUsage>>,
    pub by_project: Vec<PiProjectUsage>,
    pub session_count: i64,
    pub collected_at: DateTime<Utc>,
}

impl UsageSnapshot {
    /// The empty snapshot; `collected_at` mirrors Swift's `.distantPast`.
    pub fn empty() -> Self {
        Self {
            all_time: PiUsage::ZERO,
            today: PiUsage::ZERO,
            by_model: HashMap::new(),
            today_by_model: HashMap::new(),
            by_model_by_day: HashMap::new(),
            by_day: HashMap::new(),
            by_hour: HashMap::new(),
            by_project_by_day: HashMap::new(),
            by_project: Vec::new(),
            session_count: 0,
            collected_at: DateTime::<Utc>::MIN_UTC,
        }
    }

    /// Per-model usage within a calendar period, keyed by model — the same
    /// Today/Month/Year scopes as `history::period` (Month/Year are day-key
    /// prefix filters on the local date).
    pub fn by_model_for_period(
        &self,
        period: crate::history::PiUsagePeriod,
        now: DateTime<Utc>,
        offset: FixedOffset,
    ) -> HashMap<String, PiUsage> {
        use crate::history::PiUsagePeriod;
        match period {
            PiUsagePeriod::Day => self.today_by_model.clone(),
            PiUsagePeriod::Month | PiUsagePeriod::Year => {
                let local = now.with_timezone(&offset);
                let prefix = match period {
                    PiUsagePeriod::Month => format!("{:04}-{:02}", local.year(), local.month()),
                    _ => format!("{:04}", local.year()),
                };
                let mut out: HashMap<String, PiUsage> = HashMap::new();
                for (model, days) in &self.by_model_by_day {
                    for (day, usage) in days {
                        if day.starts_with(&prefix) {
                            *out.entry(model.clone()).or_default() += *usage;
                        }
                    }
                }
                out
            }
        }
    }

    /// Per-project usage within a calendar period (same scopes as
    /// `by_model_for_period`), sorted by tokens descending, zero-usage
    /// projects dropped.
    pub fn by_project_for_period(
        &self,
        period: crate::history::PiUsagePeriod,
        now: DateTime<Utc>,
        offset: FixedOffset,
    ) -> Vec<(String, PiUsage)> {
        use crate::history::PiUsagePeriod;
        let mut out: Vec<(String, PiUsage)> = Vec::new();
        for (path, days) in &self.by_project_by_day {
            let usage = match period {
                PiUsagePeriod::Day => {
                    let key = crate::history::day_key(now, offset);
                    days.get(&key).copied().unwrap_or(PiUsage::ZERO)
                }
                PiUsagePeriod::Month | PiUsagePeriod::Year => {
                    let local = now.with_timezone(&offset);
                    let prefix = match period {
                        PiUsagePeriod::Month => format!("{:04}-{:02}", local.year(), local.month()),
                        _ => format!("{:04}", local.year()),
                    };
                    days.iter()
                        .filter(|(day, _)| day.starts_with(&prefix))
                        .fold(PiUsage::ZERO, |acc, (_, usage)| acc + *usage)
                }
            };
            if usage.total_tokens > 0 || usage.cost > 0.0 {
                out.push((path.clone(), usage));
            }
        }
        out.sort_by_key(|(_, usage)| std::cmp::Reverse(usage.total_tokens));
        out
    }

    /// Combine snapshots from any number of sources (pi, OpenCode, Hermes, …).
    /// Projects sharing a path merge (usage and session counts summed,
    /// freshest activity kept), so the same working directory reports once
    /// across sources (A2).
    pub fn merged(snapshots: &[UsageSnapshot]) -> Self {
        let mut iter = snapshots.iter();
        let Some(first) = iter.next() else {
            return Self::empty();
        };
        iter.fold(first.clone(), |acc, snapshot| {
            merge_pair(acc, snapshot.clone())
        })
    }
}

fn merge_pair(a: UsageSnapshot, b: UsageSnapshot) -> UsageSnapshot {
    let mut by_model = a.by_model;
    for (model, usage) in b.by_model {
        *by_model.entry(model).or_default() += usage;
    }
    let mut today_by_model = a.today_by_model;
    for (model, usage) in b.today_by_model {
        *today_by_model.entry(model).or_default() += usage;
    }
    let mut by_model_by_day = a.by_model_by_day;
    for (model, days) in b.by_model_by_day {
        let entry = by_model_by_day.entry(model).or_default();
        for (day, usage) in days {
            *entry.entry(day).or_default() += usage;
        }
    }
    let mut by_day = a.by_day;
    for (day, usage) in b.by_day {
        *by_day.entry(day).or_default() += usage;
    }
    let mut by_hour = a.by_hour;
    for (hour, usage) in b.by_hour {
        *by_hour.entry(hour).or_default() += usage;
    }
    let mut by_project_by_day = a.by_project_by_day;
    for (path, days) in b.by_project_by_day {
        let entry = by_project_by_day.entry(path).or_default();
        for (day, usage) in days {
            *entry.entry(day).or_default() += usage;
        }
    }
    let mut projects = a.by_project;
    for project in b.by_project {
        match projects
            .iter_mut()
            .find(|existing| existing.path == project.path)
        {
            Some(existing) => {
                existing.usage += project.usage;
                existing.session_count += project.session_count;
                if let Some(last) = project.last_activity {
                    existing.last_activity =
                        Some(existing.last_activity.map_or(last, |m| m.max(last)));
                }
            }
            None => projects.push(project),
        }
    }
    UsageSnapshot {
        all_time: a.all_time + b.all_time,
        today: a.today + b.today,
        by_model,
        today_by_model,
        by_model_by_day,
        by_day,
        by_hour,
        by_project_by_day,
        by_project: sort_projects(projects),
        session_count: a.session_count + b.session_count,
        collected_at: a.collected_at.max(b.collected_at),
    }
}

/// Sorted by last activity descending (P11). Deliberate deviation from
/// Swift's unstable sort: ties are broken by path for deterministic output.
pub fn sort_projects(mut projects: Vec<PiProjectUsage>) -> Vec<PiProjectUsage> {
    projects.sort_by(|a, b| {
        b.last_activity
            .cmp(&a.last_activity)
            .then_with(|| a.path.cmp(&b.path))
    });
    projects
}
