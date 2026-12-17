//! Port of `PiDashboardSection.swift` (behaviors U4–U9): the dashboard
//! content blocks — Agents, Usage, Models, History, Projects — as plain
//! `div`s with the theme tokens. One function per block mirrors the
//! SwiftUI `MARK`s.

use gpui::prelude::*;
use gpui::{Div, Hsla, Pixels, div, px};
use nodeclub_core::format;
use nodeclub_core::history;
use nodeclub_core::pi_watcher::Status;
use nodeclub_core::usage::PiUsage;
use nodeclub_core::usage::{PiProjectUsage, UsageSnapshot};

use crate::dashboard::{DashboardData, Paths};
use crate::settings::UsagePeriod;
use crate::theme::{self, Theme};

/// The scrollable dashboard content (U4): section order Agents → Usage →
/// Models (only when today has tokens) → History → Projects, with 14 h /
/// 12 v padding and 12 pt between blocks.
pub fn dashboard_view(
    theme: &Theme,
    dashboard: &DashboardData,
    usage_period: UsagePeriod,
    paths: &Paths,
) -> Div {
    let now = dashboard.last_refresh.unwrap_or_else(chrono::Utc::now);
    let combined = dashboard.combined();

    let mut blocks: Vec<Div> = vec![agents_block(theme, dashboard, now)];
    if dashboard.last_refresh.is_some() {
        blocks.push(usage_block(
            theme,
            dashboard,
            usage_period,
            &combined,
            now,
            paths,
        ));
        if combined.today.total_tokens > 0 {
            blocks.push(models_block(theme, &combined, usage_period, now));
        }
        blocks.push(history_block(
            theme,
            dashboard,
            usage_period,
            &combined,
            now,
        ));
        blocks.push(projects_block(theme, &combined, usage_period, now));
    } else {
        blocks.push(
            div()
                .text_size(theme::CAPTION)
                .text_color(theme.label_secondary)
                .child("Loading pi stats…"),
        );
    }

    let mut root = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .px(px(14.0))
        .py(px(12.0));
    for block in blocks {
        root = root.child(block);
    }
    root
}

// MARK: - Agents (U5)

fn agents_block(
    theme: &Theme,
    dashboard: &DashboardData,
    now: chrono::DateTime<chrono::Utc>,
) -> Div {
    let agents = &dashboard.agents;
    let working_count = dashboard.working_count();

    let mut header = div().flex().items_end().flex_col();
    if working_count > 0 {
        header = header.child(
            div()
                .text_size(theme::CAPTION)
                .text_color(theme.green)
                .child(format!("{working_count} working")),
        );
    }
    if !agents.is_empty() {
        header = header.child(
            div()
                .text_size(theme::CAPTION)
                .text_color(theme.label_secondary)
                .child(format!("{} total", agents.len())),
        );
    }

    let mut block = div().flex().flex_col().gap(px(6.0)).child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(terminal_glyph(theme.label_primary))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_size(theme::HEADLINE)
                            .text_color(theme.label_primary)
                            .child("Agents"),
                    ),
            )
            .child(header),
    );

    if agents.is_empty() {
        block = block.child(
            div()
                .text_size(theme::CALLOUT)
                .text_color(theme.label_tertiary)
                .child("No agents detected"),
        );
    } else {
        for agent in agents {
            block = block.child(agent_row(theme, agent, now));
        }
    }
    block
}

fn agent_row(
    theme: &Theme,
    agent: &nodeclub_core::scan::ScanAgent,
    now: chrono::DateTime<chrono::Utc>,
) -> Div {
    let working = agent.status == Status::Working;
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .py(px(1.0))
        .child(div().size(px(7.0)).rounded_full().bg(if working {
            theme.green
        } else {
            theme.secondary_50
        }))
        .child(
            div()
                .flex_1()
                .truncate()
                .text_size(theme::CALLOUT)
                .text_color(theme.label_primary)
                .child(agent.project.clone()),
        )
        .child(
            div()
                .text_size(theme::CAPTION)
                .text_color(if working {
                    theme.green
                } else {
                    theme.label_secondary
                })
                .child(if working { "working" } else { "idle" }),
        )
        .child(
            div()
                .w(theme::AGENT_TIME_WIDTH)
                .text_right()
                .text_size(theme::CAPTION)
                .text_color(theme.label_tertiary)
                .child(format::relative_time(agent.last_activity, now)),
        )
}

/// The small terminal glyph next to the "Agents" header (Lucide `terminal`
/// stand-in per decision 3: rect + chevron + underscore, drawn in code).
fn terminal_glyph(color: Hsla) -> Div {
    div()
        .w(px(13.0))
        .h(px(13.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.0))
        .border(px(1.2))
        .border_color(color)
        .child(div().text_size(px(9.0)).text_color(color).child("›_"))
}

// MARK: - Usage (U6)

#[allow(clippy::too_many_arguments)]
fn usage_block(
    theme: &Theme,
    dashboard: &DashboardData,
    usage_period: UsagePeriod,
    combined: &UsageSnapshot,
    now: chrono::DateTime<chrono::Utc>,
    paths: &Paths,
) -> Div {
    let period = usage_period.core();
    // Hero number from history days for the period; per-source split from
    // each live source's byDay.
    let usage = history::period(
        period,
        &dashboard.history.days,
        now,
        chrono::Local::now().offset().to_owned(),
    );
    let source_tokens = |snapshot: &UsageSnapshot| {
        let days: std::collections::BTreeMap<String, PiUsage> = snapshot
            .by_day
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        history::period(period, &days, now, chrono::Local::now().offset().to_owned()).total_tokens
    };

    // Provider filter caption (U6).
    let provider_caption = if paths.providers == nodeclub_core::pi_reader::default_providers() {
        "NodeClub only (api.nodeclub.ai/v1 · flat rate)".to_string()
    } else {
        let mut providers: Vec<&String> = paths.providers.iter().collect();
        providers.sort();
        format!(
            "Providers: {}",
            providers
                .iter()
                .map(|p| p.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    };

    let mut block = div().flex().flex_col().gap(px(4.0));

    // Header row: "Usage" + segmented control (190 pt).
    block = block.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(theme::HEADLINE)
                    .text_color(theme.label_primary)
                    .child("Usage"),
            )
            .child(segmented_control(theme, usage_period)),
    );

    block = block
        .child(
            div()
                .text_size(theme::CAPTION_2)
                .text_color(theme.label_tertiary)
                .child(provider_caption),
        )
        .child(
            div()
                .text_size(theme::CAPTION_2)
                .text_color(theme.label_tertiary)
                .child(format!(
                    "pi {} · opencode {} · hermes {}",
                    format::tokens(source_tokens(&dashboard.pi_snapshot)),
                    format::tokens(source_tokens(&dashboard.opencode_snapshot)),
                    format::tokens(source_tokens(&dashboard.hermes_snapshot)),
                )),
        );

    // Hero number + tokens label + cost.
    let mut hero_row = div()
        .flex()
        .items_baseline()
        .gap(px(6.0))
        .child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_size(theme::HERO)
                .text_color(theme.label_primary)
                .child(format::tokens(usage.total_tokens)),
        )
        .child(
            div()
                .text_size(theme::CAPTION)
                .text_color(theme.label_secondary)
                .child("tokens"),
        );
    let cost_text = format::cost(usage.cost);
    if !cost_text.is_empty() {
        hero_row = hero_row.child(
            div()
                .flex_1()
                .text_size(theme::CALLOUT)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme.label_primary)
                .child(cost_text),
        );
    }
    block = block.child(hero_row);

    // Detail line: in · out [· cache] · turns.
    let mut parts = vec![
        format!("in {}", format::tokens(usage.input)),
        format!("out {}", format::tokens(usage.output)),
    ];
    if usage.cache_read + usage.cache_write > 0 {
        parts.push(format!(
            "cache {}",
            format::tokens(usage.cache_read + usage.cache_write)
        ));
    }
    parts.push(format!("{} turns", usage.turn_count));
    block = block.child(
        div()
            .text_size(theme::CAPTION)
            .text_color(theme.label_secondary)
            .child(parts.join(" · ")),
    );

    let _ = combined;
    block
}

/// The Today/Month/Year segmented control (U6) as plain divs; each segment
/// dispatches a `SetUsagePeriod` action.
fn segmented_control(theme: &Theme, selected: UsagePeriod) -> Div {
    let mut control = div()
        .w(theme::SEGMENTED_WIDTH)
        .flex()
        .rounded(px(5.0))
        .bg(theme.toggle_track_off)
        .p(px(1.0));
    for period in [UsagePeriod::Today, UsagePeriod::Month, UsagePeriod::Year] {
        let is_selected = period == selected;
        let mut segment = div()
            .id(format!("usage-period-{}", period.label()))
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .py(px(2.0))
            .text_size(theme::CAPTION)
            .cursor_pointer()
            .text_color(if is_selected {
                theme.label_primary
            } else {
                theme.label_secondary
            })
            .when(is_selected, |this| this.bg(theme.segment_selected_bg))
            .child(period.label());
        segment = segment.on_click(move |_, _, cx| {
            cx.stop_propagation();
            cx.dispatch_action(&crate::actions::SetUsagePeriod(period));
        });
        control = control.child(segment);
    }
    control
}

// MARK: - Models (U7)

fn models_block(
    theme: &Theme,
    combined: &UsageSnapshot,
    usage_period: UsagePeriod,
    now: chrono::DateTime<chrono::Utc>,
) -> Div {
    // Divergence from 0.5.0 (and from U7's letter): 0.5.0 lists only
    // today's models regardless of the period toggle. Follow the toggle
    // instead — the snapshot carries a per-model-by-day rollup, and
    // Month/Year are calendar scopes like `history::period`. Percentages
    // are of the selected period's tokens.
    let models_usage = combined.by_model_for_period(
        usage_period.core(),
        now,
        chrono::Local::now().offset().to_owned(),
    );
    let total = models_usage
        .values()
        .map(|usage| usage.total_tokens)
        .sum::<i64>()
        .max(1);
    let mut models: Vec<(&String, &PiUsage)> = models_usage.iter().collect();
    models.sort_by_key(|a| std::cmp::Reverse(a.1.total_tokens));

    let mut block = div().flex().flex_col().gap(px(6.0)).child(
        div()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_size(theme::HEADLINE)
            .text_color(theme.label_primary)
            .child("Models"),
    );
    for (name, usage) in models {
        let percent = (usage.total_tokens as f64 / total as f64 * 100.0).round() as i64;
        block = block.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .py(px(1.0))
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .text_size(theme::CALLOUT)
                        .text_color(theme.label_primary)
                        .child(name.clone()),
                )
                .child(
                    div()
                        .text_size(theme::CAPTION)
                        .text_color(theme.label_secondary)
                        .child(format::tokens(usage.total_tokens)),
                )
                .child(
                    div()
                        .w(theme::MODEL_PERCENT_WIDTH)
                        .text_right()
                        .text_size(theme::CAPTION)
                        .text_color(theme.label_secondary)
                        .child(format!("{percent}%")),
                ),
        );
    }
    block
}

// MARK: - History (U8)

fn history_block(
    theme: &Theme,
    dashboard: &DashboardData,
    usage_period: UsagePeriod,
    combined: &UsageSnapshot,
    now: chrono::DateTime<chrono::Utc>,
) -> Div {
    let offset = chrono::Local::now().offset().to_owned();
    let week = history::window(&dashboard.history.days, 7, now, offset);
    let month = history::window(&dashboard.history.days, 30, now, offset);

    // The chart follows the period toggle: Day → the 24 hourly buckets of
    // today; Month → one bar per day of the current calendar month; Year →
    // one bar per month of the current calendar year (0.6.0 divergence:
    // 0.5.0 always showed a rolling 14-day trend).
    let (points, center_label) =
        chart_points(&dashboard.history.days, combined, usage_period, now, offset);

    let mut block = div().flex().flex_col().gap(px(6.0));
    block = block.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(theme::HEADLINE)
                    .text_color(theme.label_primary)
                    .child("History"),
            )
            .child(
                div()
                    .text_size(theme::CAPTION)
                    .text_color(theme.label_secondary)
                    .child(format!(
                        "7d {} · 30d {}",
                        format::tokens(week.total_tokens),
                        format::tokens(month.total_tokens)
                    )),
            ),
    );

    // Chart bars: height max(2, ratio × 28), corner radius 1.5, the final
    // bucket (current hour / today / current month) green, others secondary
    // 40%. Every bar is hoverable: a tooltip shows its usage breakdown.
    let max_tokens = points
        .iter()
        .map(|point| point.usage.total_tokens)
        .max()
        .unwrap_or(0);
    let last = points.len().saturating_sub(1);
    let mut chart = div()
        .w_full()
        .h(theme::CHART_HEIGHT)
        .flex()
        .items_end()
        .gap(theme::CHART_BAR_GAP);
    for (ix, point) in points.iter().enumerate() {
        let ratio = if max_tokens == 0 {
            0.0
        } else {
            point.usage.total_tokens as f32 / max_tokens as f32
        };
        let height = (2.0f32).max(ratio * 28.0);
        let lines = point.tooltip.clone();
        chart = chart.child(
            div()
                .id(("chart-bar", ix))
                .flex_1()
                .h(px(height))
                .rounded(theme::CHART_CORNER_RADIUS)
                .bg(if ix == last {
                    theme.green
                } else {
                    theme.secondary_40
                })
                .tooltip(move |_, cx| cx.new(|_| ChartTooltip(lines.clone())).into()),
        );
    }
    block = block.child(chart);

    // Labels: first bucket / scope caption / last bucket.
    block = block.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .text_size(theme::CAPTION_2)
            .child(
                div()
                    .text_color(theme.label_secondary)
                    .child(points.first().map(|p| p.label.clone()).unwrap_or_default()),
            )
            .child(div().text_color(theme.label_tertiary).child(center_label))
            .child(
                div()
                    .text_color(theme.label_secondary)
                    .child(points.last().map(|p| p.label.clone()).unwrap_or_default()),
            ),
    );
    block
}

/// One chart bucket: axis label + tooltip lines.
struct ChartBucket {
    label: String,
    usage: nodeclub_core::usage::PiUsage,
    tooltip: Vec<String>,
}

/// Hover tooltip for a chart bar: bucket name, tokens, in/out split, cost.
/// gpui sizes tooltips to content (`layout_as_root` at min size) and flips
/// them at the window edge, so this only needs to paint the backdrop —
/// macOS-style: charcoal in light mode, lighter gray in dark.
struct ChartTooltip(Vec<String>);

impl gpui::Render for ChartTooltip {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        _: &mut Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::WindowAppearance;
        let background = match window.appearance() {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => gpui::Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.28,
                a: 1.0,
            },
            _ => gpui::Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.16,
                a: 1.0,
            },
        };
        let mut root = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(5.0))
            .bg(background)
            .text_size(px(11.0))
            .text_color(gpui::white());
        for (ix, line) in self.0.iter().enumerate() {
            let line = line.clone();
            root = root.child(
                div()
                    .when(ix == 0, |this| this.font_weight(gpui::FontWeight::SEMIBOLD))
                    .child(line),
            );
        }
        root
    }
}

/// Build tooltip lines for a bucket: "<name>", tokens, in/out, cost.
fn bucket_tooltip(name: &str, usage: &nodeclub_core::usage::PiUsage) -> Vec<String> {
    let mut lines = vec![
        name.to_string(),
        format!("{} tokens", format::tokens(usage.total_tokens)),
    ];
    let mut detail = format!(
        "in {} · out {}",
        format::tokens(usage.input),
        format::tokens(usage.output)
    );
    if usage.cache_read + usage.cache_write > 0 {
        detail.push_str(&format!(
            " · cache {}",
            format::tokens(usage.cache_read + usage.cache_write)
        ));
    }
    lines.push(detail);
    let cost = format::cost(usage.cost);
    if !cost.is_empty() {
        lines.push(cost);
    }
    lines
}

/// Bucket list for the chart, oldest first, plus the scope caption.
fn chart_points(
    days: &std::collections::BTreeMap<String, nodeclub_core::usage::PiUsage>,
    combined: &UsageSnapshot,
    usage_period: UsagePeriod,
    now: chrono::DateTime<chrono::Utc>,
    offset: chrono::FixedOffset,
) -> (Vec<ChartBucket>, &'static str) {
    use chrono::Datelike;
    let local = now.with_timezone(&offset);
    match usage_period {
        // Today: 24 hourly buckets from the live scan's by_hour rollup
        // (the persisted history backfill is daily-only, so hours before
        // this process's data exists read zero).
        UsagePeriod::Today => {
            let prefix = format!(
                "{:04}-{:02}-{:02}",
                local.year(),
                local.month(),
                local.day()
            );
            let mut points = Vec::with_capacity(24);
            for hour in 0..24 {
                let key = format!("{prefix} {hour:02}");
                let usage = combined.by_hour.get(&key).copied().unwrap_or_default();
                let label = match hour {
                    0 => "12a".to_string(),
                    1..=11 => format!("{hour}a"),
                    12 => "12p".to_string(),
                    _ => format!("{}p", hour - 12),
                };
                let name = match hour {
                    0 => "12 AM".to_string(),
                    1..=11 => format!("{hour} AM"),
                    12 => "12 PM".to_string(),
                    _ => format!("{} PM", hour - 12),
                };
                points.push(ChartBucket {
                    label,
                    usage,
                    tooltip: bucket_tooltip(&name, &usage),
                });
            }
            (points, "today")
        }
        UsagePeriod::Month => {
            let prefix = format!("{:04}-{:02}", local.year(), local.month());
            let mut points = Vec::new();
            for day in 1..=local.day() {
                let key = format!("{prefix}-{day:02}");
                let usage = days.get(&key).copied().unwrap_or_default();
                let name = local
                    .with_day(day)
                    .map_or_else(|| key.clone(), |d| d.format("%b %-d").to_string());
                points.push(ChartBucket {
                    label: format!("{day}"),
                    usage,
                    tooltip: bucket_tooltip(&name, &usage),
                });
            }
            (points, "this month")
        }
        UsagePeriod::Year => {
            let mut points = Vec::new();
            for month in 1..=local.month() {
                let prefix = format!("{:04}-{:02}", local.year(), month);
                let usage = days
                    .iter()
                    .filter(|(key, _)| key.starts_with(&prefix))
                    .fold(nodeclub_core::usage::PiUsage::ZERO, |acc, (_, u)| acc + *u);
                let label = local
                    .with_month(month)
                    .map_or(String::new(), |d| d.format("%b").to_string());
                let name = local
                    .with_month(month)
                    .map_or_else(|| prefix.clone(), |d| d.format("%B %Y").to_string());
                points.push(ChartBucket {
                    label,
                    usage,
                    tooltip: bucket_tooltip(&name, &usage),
                });
            }
            (points, "this year")
        }
    }
}

// MARK: - Projects (U9)

fn projects_block(
    theme: &Theme,
    combined: &UsageSnapshot,
    usage_period: UsagePeriod,
    now: chrono::DateTime<chrono::Utc>,
) -> Div {
    // Follows the period toggle (0.6.0 divergence: 0.5.0 lists the all-time
    // split regardless). The snapshot's per-project-by-day rollup supplies
    // the period's tokens; name/last-activity metadata comes from the
    // all-time entries. Projects with zero usage in the period are dropped.
    let offset = chrono::Local::now().offset().to_owned();
    let period_usage = combined.by_project_for_period(usage_period.core(), now, offset);

    let mut block = div().flex().flex_col().gap(px(6.0)).child(
        div()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_size(theme::HEADLINE)
            .text_color(theme.label_primary)
            .child("Projects"),
    );
    if period_usage.is_empty() {
        block = block.child(
            div()
                .text_size(theme::CALLOUT)
                .text_color(theme.label_tertiary)
                .child(match usage_period {
                    UsagePeriod::Today => "No usage today yet",
                    UsagePeriod::Month => "No usage this month yet",
                    UsagePeriod::Year => "No usage this year yet",
                }),
        );
        return block;
    }
    for (path, usage) in period_usage.iter().take(5) {
        let project = combined
            .by_project
            .iter()
            .find(|project| &project.path == path)
            .cloned()
            .unwrap_or_else(|| PiProjectUsage {
                name: nodeclub_core::util::last_path_component(path),
                path: path.clone(),
                usage: *usage,
                session_count: 0,
                last_activity: None,
            });
        block = block.child(project_row(theme, &project, now));
    }
    if period_usage.len() > 5 {
        block = block.child(
            div()
                .text_size(theme::CAPTION_2)
                .text_color(theme.label_tertiary)
                .child(format!("+{} more projects", period_usage.len() - 5)),
        );
    }
    block
}

fn project_row(theme: &Theme, project: &PiProjectUsage, now: chrono::DateTime<chrono::Utc>) -> Div {
    let mut row = div().flex().flex_col().gap(px(1.0)).py(px(1.0)).child(
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_size(theme::CALLOUT)
                    .text_color(theme.label_primary)
                    .child(project.name.clone()),
            )
            .child(
                div()
                    .text_size(theme::CAPTION)
                    .text_color(theme.label_secondary)
                    .child(format::tokens(project.usage.total_tokens)),
            ),
    );
    let cost_text = format::cost(project.usage.cost);
    if !cost_text.is_empty() {
        row = row.child(
            div()
                .text_size(theme::CAPTION)
                .text_color(theme.label_secondary)
                .child(cost_text),
        );
    }
    if let Some(last_activity) = project.last_activity {
        row = row.child(
            div()
                .text_size(theme::CAPTION_2)
                .text_color(theme.label_tertiary)
                .child(format::relative_time(last_activity, now)),
        );
    }
    row
}

/// Estimated dashboard content height for the popover (U3's sizing is
/// computed, not measured — GPUI 0.3.16 has no content-size API; pinned row
/// metrics per the phase-0 open question).
pub fn estimated_dashboard_height(dashboard: &DashboardData) -> Pixels {
    const BLOCK_GAP: f32 = 12.0;
    const PADDING: f32 = 24.0;
    let mut height = PADDING;

    // Agents: header + rows (or the empty line).
    height += 18.0 + 6.0;
    if dashboard.agents.is_empty() {
        height += 16.0;
    } else {
        height += dashboard.agents.len() as f32 * 22.0;
    }

    if dashboard.last_refresh.is_some() {
        // Usage block.
        height += BLOCK_GAP + 22.0 + 4.0 + 14.0 + 4.0 + 14.0 + 4.0 + 38.0 + 4.0 + 14.0;
        let combined = dashboard.combined();
        if combined.today.total_tokens > 0 {
            // Models: header + one row each.
            height += BLOCK_GAP + 18.0 + combined.today_by_model.len() as f32 * 19.0;
        }
        // History: header + chart + labels.
        height += BLOCK_GAP + 18.0 + 6.0 + 28.0 + 6.0 + 13.0;
        // Projects: header + top-5 rows + "+N more".
        let rows = combined.by_project.len().min(5) as f32;
        height += BLOCK_GAP + 18.0 + 6.0 + rows * 32.0;
        if combined.by_project.len() > 5 {
            height += 14.0;
        }
    } else {
        height += BLOCK_GAP + 14.0;
    }
    px(height)
}

/// Popover chrome height: divider + footer (U3/U10).
pub fn popover_chrome_height() -> Pixels {
    px(1.0 + 4.0 + 22.0 + 12.0)
}
