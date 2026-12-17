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
    /// Preformatted display value ("48.4M", "12.345", "14:00").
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

// MARK: - Share card (SVG)

/// The shareable artifact: a 1080×1350 (4:5, feed-friendly) poster of the
/// whole story — wordmark, title, hero token count, a 2×2 stat grid, the
/// persona reveal, and the nodeclub.ai footer. Pure string construction;
/// the tracker crate rasterizes it to PNG (resvg + system fonts).
///
/// Colors follow the Wrapped style guide (nodeclub.ai palette).
pub fn share_card_svg(story: &WrappedStory) -> String {
    const W: i32 = 1080;
    const H: i32 = 1350;
    const ACCENT: &str = "#2a5bd7";
    const SURFACE: &str = "#0a0a0b";
    const PANEL: &str = "#0f172a";
    const GRID_BORDER: &str = "#3f3f46";
    const GREEN: &str = "#22c55e";
    const ORANGE: &str = "#f97316";
    const TEXT_2ND: &str = "#a1a1aa";
    const TEXT_ON_ACCENT: &str = "#dce7ff";
    const DOT: &str = "#ffffff";
    const MONO: &str = "Menlo, Monaco, monospace";
    const SANS: &str = "Helvetica, Arial, sans-serif";

    let stats = &story.stats;
    let mut svg = String::with_capacity(4096);
    svg.push_str(&format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}">
<defs>
<radialGradient id="glow" cx="50%" cy="36%" r="55%">
<stop offset="0%" stop-color="{ACCENT}" stop-opacity="0.14"/>
<stop offset="100%" stop-color="{ACCENT}" stop-opacity="0"/>
</radialGradient>
<radialGradient id="hero" cx="50%" cy="50%" r="50%">
<stop offset="0%" stop-color="{ACCENT}" stop-opacity="0.22"/>
<stop offset="100%" stop-color="{ACCENT}" stop-opacity="0"/>
</radialGradient>
</defs>
<rect width="{W}" height="{H}" fill="{SURFACE}"/>
<rect width="{W}" height="{H}" fill="url(#glow)"/>
<ellipse cx="540" cy="495" rx="430" ry="230" fill="url(#hero)"/>
"#
    ));

    // Wordmark.
    text(
        &mut svg, 540.0, 100.0, 32.0, "bold", SANS, ACCENT, "middle", "NODECLUB",
    );

    // Title + active window (beat 1: setup).
    text(
        &mut svg,
        540.0,
        272.0,
        62.0,
        "bold",
        SANS,
        "#ffffff",
        "middle",
        &esc(&story.title),
    );
    if let Some(window) = &story.active_window {
        text(
            &mut svg,
            540.0,
            330.0,
            26.0,
            "normal",
            SANS,
            TEXT_2ND,
            "middle",
            &esc(window),
        );
    }

    // Hero number: total tokens.
    text(
        &mut svg,
        540.0,
        545.0,
        118.0,
        "bold",
        MONO,
        "#ffffff",
        "middle",
        &format::tokens(stats.tokens),
    );
    text(
        &mut svg,
        540.0,
        605.0,
        26.0,
        "normal",
        SANS,
        TEXT_2ND,
        "middle",
        "TOKENS GENERATED",
    );

    // Top model / project caption lines.
    if let Some((name, _, _)) = &stats.top_model {
        text(
            &mut svg,
            540.0,
            682.0,
            26.0,
            "normal",
            MONO,
            TEXT_2ND,
            "middle",
            &format!("top model · {}", esc(name)),
        );
    }
    if let Some((name, _, _)) = &stats.top_project {
        text(
            &mut svg,
            540.0,
            720.0,
            26.0,
            "normal",
            MONO,
            TEXT_2ND,
            "middle",
            &format!("top project · {}", esc(name)),
        );
    }

    // 2×2 stat grid (beat 2 highlights, condensed) inside a bordered dark
    // panel — the site dresses data in panel surfaces (style guide §4).
    // Values carry the accent semantics: green celebration, orange
    // superlative; conversation/active-day counts stay white like the
    // site's terminal numbers.
    let mut cells: Vec<(String, String, &str)> = vec![
        (count(stats.turns), "conversations".to_string(), "#ffffff"),
        (
            count(stats.active_days as i64),
            "active days".to_string(),
            "#ffffff",
        ),
    ];
    if stats.longest_streak >= 2 {
        cells.push((
            stats.longest_streak.to_string(),
            "day streak".to_string(),
            GREEN,
        ));
    }
    if let Some(hour) = stats.peak_hour {
        cells.push((format!("{hour:02}:00"), "peak hour".to_string(), ORANGE));
    }
    svg.push_str(&format!(
        r#"<rect x="120" y="780" width="840" height="300" rx="28" fill="{PANEL}" stroke="{GRID_BORDER}" stroke-width="1.5"/>
"#
    ));
    let xs = [330.0f32, 750.0];
    let ys = [880.0f32, 1010.0];
    for (i, (value, label, color)) in cells.iter().enumerate().take(4) {
        let x = xs[i % 2];
        let y = ys[i / 2];
        text(
            &mut svg,
            x,
            y,
            52.0,
            "bold",
            MONO,
            color,
            "middle",
            &esc(value),
        );
        text(
            &mut svg,
            x,
            y + 38.0,
            24.0,
            "normal",
            SANS,
            TEXT_2ND,
            "middle",
            &esc(label),
        );
    }

    // Persona reveal (beat 3) on a solid accent panel — the site uses flat
    // blue surface cards for its most celebratory moment (the Pro plan),
    // and the reveal is what people post.
    svg.push_str(&format!(
        r#"<rect x="120" y="1112" width="840" height="148" rx="28" fill="{ACCENT}"/>
"#
    ));
    // Decorative dot grid, top-right corner (the site's Pro-card texture).
    for row in 0..3 {
        for col in 0..4 {
            svg.push_str(&format!(
                r#"<circle cx="{}" cy="{}" r="3.5" fill="{DOT}" fill-opacity="0.3"/>
            "#,
                866 + col * 18,
                1140 + row * 16,
            ));
        }
    }
    text(
        &mut svg,
        540.0,
        1182.0,
        56.0,
        "bold",
        SANS,
        "#ffffff",
        "middle",
        story.persona.name(),
    );
    text(
        &mut svg,
        540.0,
        1228.0,
        26.0,
        "normal",
        SANS,
        TEXT_ON_ACCENT,
        "middle",
        story.persona.tagline(),
    );

    // Footer branding (beat 4: subtle, per the style guide).
    text(
        &mut svg,
        540.0,
        1300.0,
        24.0,
        "normal",
        SANS,
        ACCENT,
        "middle",
        "nodeclub.ai",
    );

    svg.push_str("</svg>");
    svg
}

/// One anchored SVG `<text>` element (all Wrapped card text is centered).
//
// Low-level SVG primitive for `share_card_svg`; the positional arguments
// mirror the SVG attributes one-to-one, so the call sites read like markup.
#[allow(clippy::too_many_arguments)]
fn text(
    svg: &mut String,
    x: f32,
    y: f32,
    size: f32,
    weight: &str,
    family: &str,
    fill: &str,
    anchor: &str,
    content: &str,
) {
    svg.push_str(&format!(
        r#"<text x="{x}" y="{y}" font-family="{family}" font-size="{size}" font-weight="{weight}" fill="{fill}" text-anchor="{anchor}">{content}</text>
"#
    ));
}

/// XML-escape user-derived strings (project/model names, titles).
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

// MARK: - Small formatting helpers

/// Thousands-separated integer ("12.345") — the site's European
/// convention (nodeclub.ai renders 48.392.117, not 48,392,117).
fn count(value: i64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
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
        assert_eq!(count(1_000), "1.000");
        assert_eq!(count(12_345), "12.345");
        assert_eq!(count(1_234_567), "1.234.567");
    }

    #[test]
    fn test_short_date_strips_leading_zero() {
        assert_eq!(short_date("2026-03-03").unwrap(), "Mar 3");
        assert_eq!(short_date("2026-12-17").unwrap(), "Dec 17");
    }
}
