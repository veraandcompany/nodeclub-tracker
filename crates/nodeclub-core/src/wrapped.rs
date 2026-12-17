//! NodeClub Wrapped: the year-in-review story, computed from usage data.
//!
//! Pure story math over a [`UsageSnapshot`] (+ optional history backfill
//! days), following the four-beat Wrapped structure from the research
//! (setup → highlights → persona reveal → share text; see
//! `notes/wrapped-style-guide.md`). Every function takes injected `now` /
//! `offset` — no global state, no environment reads.
//!
//! Persona rules carry minimum-sample gates on purpose: light users must
//! still get a flattering, positive reveal (Duolingo's lesson — design for
//! the least active user first).

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, Utc};

use crate::format;
use crate::history::PiUsagePeriod;
use crate::usage::{PiUsage, UsageSnapshot};

// MARK: - Scope

/// Which slice of usage the story covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WrappedScope {
    /// The calendar year containing `now` (the classic Wrapped).
    #[default]
    Year,
    /// Everything the tracker has ever seen.
    AllTime,
}

impl WrappedScope {
    /// Day-key prefix the scope filters on, at the injected offset
    /// (`None` = no filter). Mirrors `history::period`'s prefix filters.
    fn day_prefix(self, now: DateTime<Utc>, offset: FixedOffset) -> Option<String> {
        let local = now.with_timezone(&offset);
        match self {
            WrappedScope::Year => Some(format!("{:04}", local.year())),
            WrappedScope::AllTime => None,
        }
    }

    /// The period label used in titles ("2026" vs "all time").
    pub fn label(self, now: DateTime<Utc>, offset: FixedOffset) -> String {
        match self {
            WrappedScope::Year => format!("{:04}", now.with_timezone(&offset).year()),
            WrappedScope::AllTime => "all time".to_string(),
        }
    }
}

// MARK: - Story types

/// One highlight card (beat 2 of the four-beat structure): a single number
/// with a label, dressed with a brand accent.
#[derive(Debug, Clone, PartialEq)]
pub struct WrappedHighlight {
    pub kind: HighlightKind,
    /// Preformatted display value ("48.4M", "12,345", "14:00").
    pub value: String,
    pub label: String,
    /// Brand accent per the style guide: blue = brand highlights,
    /// green = celebration, orange = superlative.
    pub accent: Accent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HighlightKind {
    Tokens,
    Turns,
    Sessions,
    ActiveDays,
    Streak,
    PeakHour,
    TopModel,
    TopProject,
}

/// Brand accent semantics (style guide §4): maps to `#2a5bd7` / `#22c55e` /
/// `#f97316` in the Wrapped theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accent {
    Blue,
    Green,
    Orange,
}

/// The persona reveal (beat 3) — the card people actually post.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WrappedPersona {
    NightOwl,
    Streaker,
    DeepDiver,
    Explorer,
    Sprinter,
    ContextKeeper,
    Builder,
}

impl WrappedPersona {
    pub fn name(self) -> &'static str {
        match self {
            WrappedPersona::NightOwl => "The Night Owl",
            WrappedPersona::Streaker => "The Streaker",
            WrappedPersona::DeepDiver => "The Deep Diver",
            WrappedPersona::Explorer => "The Explorer",
            WrappedPersona::Sprinter => "The Sprinter",
            WrappedPersona::ContextKeeper => "The Context Keeper",
            WrappedPersona::Builder => "The Builder",
        }
    }

    pub fn tagline(self) -> &'static str {
        match self {
            WrappedPersona::NightOwl => "You build while the city sleeps.",
            WrappedPersona::Streaker => "Consistency is your superpower.",
            WrappedPersona::DeepDiver => "One codebase. Total mastery.",
            WrappedPersona::Explorer => "Many repos, zero limits.",
            WrappedPersona::Sprinter => "You ship whole days in a single sitting.",
            WrappedPersona::ContextKeeper => "You remember what others forget.",
            WrappedPersona::Builder => "Quietly shipping, day after day.",
        }
    }
}

/// Raw stats behind the cards — the UI can expand any card into detail
/// from these, and tests pin them directly.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WrappedStats {
    pub tokens: i64,
    pub turns: i64,
    /// `None` for the Year scope (session counts are all-time only).
    pub sessions: Option<i64>,
    pub active_days: usize,
    pub longest_streak: usize,
    /// Peak local hour of day (0–23), from `by_hour` buckets.
    pub peak_hour: Option<u32>,
    /// Share of tokens in local hours 0–5.
    pub night_share: f64,
    /// `cache_read / (total_tokens + cache_read)` — cache reads are not
    /// inside `total_tokens` (input+output), see `pi_reader`.
    pub cache_share: f64,
    /// Largest single-day share of the period's turns.
    pub max_day_turn_share: f64,
    pub top_model: Option<(String, i64, f64)>,
    pub top_project: Option<(String, i64, f64)>,
    pub project_count: usize,
    /// "Mar 3" style bounds of the first/last active day in scope.
    pub first_day: Option<String>,
    pub last_day: Option<String>,
}

/// The complete story: setup (title + active window), highlights, persona
/// reveal, and the share text (beat 4).
#[derive(Debug, Clone, PartialEq)]
pub struct WrappedStory {
    /// "Your 2026 with NodeClub" / "Your NodeClub story".
    pub title: String,
    pub scope_label: String,
    /// "from Mar 3 to Dec 17" when there is data.
    pub active_window: Option<String>,
    pub highlights: Vec<WrappedHighlight>,
    pub persona: WrappedPersona,
    pub stats: WrappedStats,
    /// Clipboard-ready recap text.
    pub summary: String,
}

// MARK: - Story computation

/// Compute the Wrapped story. `history_days` is the persisted history
/// backfill (may be empty); live scan days win where both have a key.
pub fn story(
    snapshot: &UsageSnapshot,
    history_days: &BTreeMap<String, PiUsage>,
    scope: WrappedScope,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> WrappedStory {
    let prefix = scope.day_prefix(now, offset);
    let days = filtered_days(&snapshot.by_day, history_days, prefix.as_deref());
    let hours = filtered_hours(&snapshot.by_hour, prefix.as_deref());

    let stats = compute_stats(snapshot, &days, &hours, scope, now, offset);
    let persona = persona_for(&stats);
    let highlights = highlights_for(&stats);
    let active_window = match (&stats.first_day, &stats.last_day) {
        (Some(first), Some(last)) if first != last => Some(format!("from {first} to {last}")),
        (Some(first), _) => Some(format!("since {first}")),
        _ => None,
    };
    let title = match scope {
        WrappedScope::Year => format!("Your {} with NodeClub", scope.label(now, offset)),
        WrappedScope::AllTime => "Your NodeClub story".to_string(),
    };
    let summary = summary_for(&title, &highlights, persona, &stats);

    WrappedStory {
        title,
        scope_label: scope.label(now, offset),
        active_window,
        highlights,
        persona,
        stats,
        summary,
    }
}

/// Live scan days overlaid on the history backfill (live wins), filtered
/// by the scope prefix and pruned to days with any usage.
fn filtered_days(
    live: &HashMap<String, PiUsage>,
    history: &BTreeMap<String, PiUsage>,
    prefix: Option<&str>,
) -> BTreeMap<String, PiUsage> {
    let mut days: BTreeMap<String, PiUsage> = BTreeMap::new();
    for (key, usage) in history {
        if in_prefix(key, prefix) && *usage != PiUsage::ZERO {
            days.insert(key.clone(), *usage);
        }
    }
    for (key, usage) in live {
        if in_prefix(key, prefix) && *usage != PiUsage::ZERO {
            days.insert(key.clone(), *usage);
        }
    }
    days
}

fn filtered_hours(live: &HashMap<String, PiUsage>, prefix: Option<&str>) -> HashMap<u32, PiUsage> {
    let mut hours: HashMap<u32, PiUsage> = HashMap::new();
    for (key, usage) in live {
        if !in_prefix(key, prefix) {
            continue;
        }
        // Hour keys are "yyyy-MM-dd HH"; the hour is the trailing pair.
        let Some(hour) = key
            .rsplit_once(' ')
            .and_then(|(_, h)| h.parse::<u32>().ok())
        else {
            continue;
        };
        if hour > 23 {
            continue;
        }
        *hours.entry(hour).or_default() += *usage;
    }
    hours
}

fn in_prefix(key: &str, prefix: Option<&str>) -> bool {
    prefix.is_none_or(|p| key.starts_with(p))
}

fn compute_stats(
    snapshot: &UsageSnapshot,
    days: &BTreeMap<String, PiUsage>,
    hours: &HashMap<u32, PiUsage>,
    scope: WrappedScope,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> WrappedStats {
    let period_total = days.values().fold(PiUsage::ZERO, |acc, u| acc + *u);

    // Top model: period-scoped map, share against the model map's own total.
    let models: HashMap<String, PiUsage> = match scope {
        WrappedScope::Year => snapshot.by_model_for_period(PiUsagePeriod::Year, now, offset),
        WrappedScope::AllTime => snapshot.by_model.clone(),
    };
    let top_model = top_entry(models.iter().map(|(k, v)| (k.as_str(), *v)));

    // Top project: period-scoped list; names come from the all-time project
    // rollup (the period list only carries paths).
    let projects: Vec<(String, PiUsage)> = match scope {
        WrappedScope::Year => snapshot.by_project_for_period(PiUsagePeriod::Year, now, offset),
        WrappedScope::AllTime => snapshot
            .by_project
            .iter()
            .map(|p| (p.path.clone(), p.usage))
            .collect(),
    };
    let top_project = projects
        .iter()
        .find_map(|(path, usage)| {
            (usage.total_tokens > 0 || usage.cost > 0.0).then(|| {
                let name = snapshot
                    .by_project
                    .iter()
                    .find(|p| p.path == *path)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(path).to_string());
                (name, usage.total_tokens)
            })
        })
        .map(|(name, tokens)| {
            let total: i64 = projects.iter().map(|(_, u)| u.total_tokens).sum();
            let share = if total > 0 {
                tokens as f64 / total as f64
            } else {
                0.0
            };
            (name, tokens, share)
        });

    let turns = period_total.turn_count;
    let total_tokens = period_total.total_tokens;

    // Night share: hours 0–5, from hour buckets (tokens).
    let night_tokens: i64 = (0..=5)
        .map(|h| hours.get(&h).map_or(0, |u| u.total_tokens))
        .sum();
    let hour_tokens: i64 = hours.values().map(|u| u.total_tokens).sum();
    let night_share = if hour_tokens > 0 {
        night_tokens as f64 / hour_tokens as f64
    } else {
        0.0
    };
    let peak_hour = hours
        .iter()
        .filter(|(_, u)| u.total_tokens > 0)
        .max_by_key(|(_, u)| u.total_tokens)
        .map(|(hour, _)| *hour);

    // Cache share: cache reads are outside total_tokens (input+output).
    let cache_denom = period_total.total_tokens + period_total.cache_read;
    let cache_share = if cache_denom > 0 {
        period_total.cache_read as f64 / cache_denom as f64
    } else {
        0.0
    };

    // Streak + busiest single day, from sorted day keys.
    let (longest_streak, max_day_turns) = streak_and_peak_day(days);
    let max_day_turn_share = if turns > 0 {
        max_day_turns as f64 / turns as f64
    } else {
        0.0
    };

    let day_keys: Vec<&String> = days.keys().collect();
    let (first_day, last_day) = (
        day_keys.first().and_then(|k| short_date(k)),
        day_keys.last().and_then(|k| short_date(k)),
    );

    let top_model = top_model.map(|(name, tokens)| {
        let total: i64 = models.values().map(|u| u.total_tokens).sum();
        let share = if total > 0 {
            tokens as f64 / total as f64
        } else {
            0.0
        };
        (name.to_string(), tokens, share)
    });

    WrappedStats {
        tokens: total_tokens,
        turns,
        sessions: match scope {
            WrappedScope::AllTime => Some(snapshot.session_count),
            WrappedScope::Year => None,
        },
        active_days: days.len(),
        longest_streak,
        peak_hour,
        night_share,
        cache_share,
        max_day_turn_share,
        top_model,
        top_project,
        project_count: projects.len(),
        first_day,
        last_day,
    }
}

/// `(name, tokens)` of the largest entry, deterministic on ties (name asc).
fn top_entry<'a, I>(entries: I) -> Option<(&'a str, i64)>
where
    I: IntoIterator<Item = (&'a str, PiUsage)>,
{
    entries
        .into_iter()
        .filter(|(_, usage)| usage.total_tokens > 0 || usage.cost > 0.0)
        .max_by(|a, b| {
            a.1.total_tokens
                .cmp(&b.1.total_tokens)
                .then_with(|| a.0.cmp(b.0).reverse())
        })
        .map(|(name, usage)| (name, usage.total_tokens))
}

/// Longest run of consecutive calendar days with usage, and the largest
/// single-day turn count. Day keys parse as "yyyy-MM-dd"; unparseable keys
/// are skipped (degrade, don't fail).
fn streak_and_peak_day(days: &BTreeMap<String, PiUsage>) -> (usize, i64) {
    let mut dates: Vec<NaiveDate> = days
        .keys()
        .filter_map(|key| NaiveDate::parse_from_str(key, "%Y-%m-%d").ok())
        .collect();
    dates.sort_unstable();
    dates.dedup();

    let mut longest = 0usize;
    let mut run = 0usize;
    let mut prev: Option<NaiveDate> = None;
    for date in &dates {
        // Dates are sorted and deduped: consecutive means exactly +1 day.
        run = match prev {
            Some(p) if p.succ_opt() == Some(*date) => run + 1,
            _ => 1,
        };
        longest = longest.max(run);
        prev = Some(*date);
    }

    let max_day_turns = days.values().map(|u| u.turn_count).max().unwrap_or(0);
    (longest, max_day_turns)
}

// MARK: - Persona reveal (beat 3)

/// Deterministic rule cascade — first match wins. Every rule has a
/// minimum-sample gate so noisy light-usage data can't trigger a reveal;
/// below all gates the flattering default applies.
fn persona_for(stats: &WrappedStats) -> WrappedPersona {
    if stats.turns >= 100 && stats.night_share >= 0.25 {
        return WrappedPersona::NightOwl;
    }
    if stats.longest_streak >= 7 {
        return WrappedPersona::Streaker;
    }
    if stats.turns >= 200
        && let Some((_, _, share)) = &stats.top_project
        && *share >= 0.7
        && stats.project_count <= 3
    {
        return WrappedPersona::DeepDiver;
    }
    if stats.project_count >= 5 && stats.turns >= 50 {
        return WrappedPersona::Explorer;
    }
    if stats.turns >= 100 && stats.max_day_turn_share >= 0.4 {
        return WrappedPersona::Sprinter;
    }
    if stats.turns >= 100 && stats.cache_share >= 0.5 {
        return WrappedPersona::ContextKeeper;
    }
    WrappedPersona::Builder
}

// MARK: - Highlights (beat 2)

fn highlights_for(stats: &WrappedStats) -> Vec<WrappedHighlight> {
    let mut cards = Vec::new();
    if stats.tokens == 0 && stats.turns == 0 {
        return cards; // empty story: the UI shows the "start" variant
    }
    cards.push(WrappedHighlight {
        kind: HighlightKind::Tokens,
        value: format::tokens(stats.tokens),
        label: "tokens generated".to_string(),
        accent: Accent::Blue,
    });
    cards.push(WrappedHighlight {
        kind: HighlightKind::Turns,
        value: count(stats.turns),
        label: "conversations".to_string(),
        accent: Accent::Green,
    });
    if let Some(sessions) = stats.sessions {
        cards.push(WrappedHighlight {
            kind: HighlightKind::Sessions,
            value: count(sessions),
            label: "sessions".to_string(),
            accent: Accent::Green,
        });
    }
    cards.push(WrappedHighlight {
        kind: HighlightKind::ActiveDays,
        value: count(stats.active_days as i64),
        label: "active days".to_string(),
        accent: Accent::Green,
    });
    if stats.longest_streak >= 2 {
        cards.push(WrappedHighlight {
            kind: HighlightKind::Streak,
            value: format!("{} days", stats.longest_streak),
            label: "longest streak".to_string(),
            accent: Accent::Green,
        });
    }
    if let Some(hour) = stats.peak_hour {
        cards.push(WrappedHighlight {
            kind: HighlightKind::PeakHour,
            value: format!("{hour:02}:00"),
            label: "your peak hour".to_string(),
            accent: Accent::Orange,
        });
    }
    if let Some((name, _, share)) = &stats.top_model {
        cards.push(WrappedHighlight {
            kind: HighlightKind::TopModel,
            value: name.clone(),
            label: format!("top model · {:.0}%", share * 100.0),
            accent: Accent::Blue,
        });
    }
    if let Some((name, _, share)) = &stats.top_project {
        cards.push(WrappedHighlight {
            kind: HighlightKind::TopProject,
            value: name.clone(),
            label: format!("top project · {:.0}%", share * 100.0),
            accent: Accent::Blue,
        });
    }
    cards
}

// MARK: - Share text (beat 4)

fn summary_for(
    title: &str,
    highlights: &[WrappedHighlight],
    persona: WrappedPersona,
    stats: &WrappedStats,
) -> String {
    if highlights.is_empty() {
        return "Nothing tracked yet — your NodeClub story starts with the first token."
            .to_string();
    }
    let mut lines = vec![title.to_string()];
    let headline = highlights
        .iter()
        .filter(|h| matches!(h.kind, HighlightKind::Tokens | HighlightKind::Turns))
        .map(|h| format!("{} {}", h.value, h.label))
        .collect::<Vec<_>>()
        .join(" · ");
    if !headline.is_empty() {
        lines.push(headline);
    }
    let extras = highlights
        .iter()
        .filter(|h| {
            matches!(
                h.kind,
                HighlightKind::Streak | HighlightKind::PeakHour | HighlightKind::ActiveDays
            )
        })
        .map(|h| format!("{} {}", h.value, h.label))
        .collect::<Vec<_>>()
        .join(" · ");
    if !extras.is_empty() {
        lines.push(extras);
    }
    if let Some((name, _, share)) = &stats.top_model {
        lines.push(format!("Top model: {name} ({:.0}%)", share * 100.0));
    }
    if let Some((name, _, share)) = &stats.top_project {
        lines.push(format!("Top project: {name} ({:.0}%)", share * 100.0));
    }
    lines.push(format!("I'm {} — {}", persona.name(), persona.tagline()));
    lines.push("nodeclub.ai".to_string());
    lines.join("\n")
}

// MARK: - Small formatting helpers

/// Thousands-separated integer ("12,345").
fn count(value: i64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// "2026-03-03" → "Mar 3" (no leading zero; month via chrono's `%b`).
fn short_date(key: &str) -> Option<String> {
    let date = NaiveDate::parse_from_str(key, "%Y-%m-%d").ok()?;
    Some(format!("{} {}", date.format("%b"), date.day()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_count_groups_thousands() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1_000), "1,000");
        assert_eq!(count(12_345), "12,345");
        assert_eq!(count(1_234_567), "1,234,567");
    }

    #[test]
    fn test_short_date_strips_leading_zero() {
        assert_eq!(short_date("2026-03-03").unwrap(), "Mar 3");
        assert_eq!(short_date("2026-12-17").unwrap(), "Dec 17");
    }
}
