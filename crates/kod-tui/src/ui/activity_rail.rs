//! Activity rail: interlocking capsule pill rail + expandable trace drawer.
//!
//! Consecutive non-prose steps (thinking + tool calls) in a turn render
//! as a single 1-line header — a cluster of interlocking capsule pills
//! (Powerline rounded caps  / , zero gaps), each pill carrying its tool
//! icon + a short name and a running mark — followed by the active step's
//! concise label, its duration, a compact status summary (`✗n` failed,
//! `◌n` running) and a chevron. Expanding the group (o key, click, or
//! automatically on failure) opens a trace tree: one row per step with a
//! branch spine (`├─` / `└─`), a status glyph (`✓` / `◌` / `✗`), the tool
//! icon, the full label and a right-aligned duration; the selected (or
//! failed) step's output body is shown underneath, and a dim footer
//! totals the steps and time. The header is always exactly one line:
//! when the pills alone would overflow the width, the oldest pills drop
//! into the `+N` overflow pill (the painter and `pill_regions` share
//! that window computation, so click regions always match the paint).
use crate::app::activity::{ActivityKind, ActivityStatus, ActivityStep, TurnActivityGroup};
use crate::theme::Theme;
use crate::ui::activity_badge::{StepBadge, classify_tool, thinking_badge};
use crate::ui::chat::ChatWidget;
use tuvix::geometry::{Position, Rect};
use tuvix::style::{Color, Modifier, Style};
use tuvix::text::{Line, Span};
use unicode_width::UnicodeWidthStr;
const LEFT_CAP: &str = "\u{e0b6}"; // 
const RIGHT_CAP: &str = "\u{e0b4}"; // 
const MAX_VISIBLE_PILLS: usize = 5;
/// Minimum cells kept for the header's active-step label: the pill window
/// shrinks (oldest pills fall into `+N`) before the label is squeezed
/// below this.
const MIN_LABEL_BUDGET: usize = 24;

/// Clickable region ids for the activity pill rail, for the per-frame
/// `tuvix::hit::HitMap` the main loop owns. The payload is the pill's
/// global step index within its group — the same value
/// `TurnActivityGroup::selected_pill` holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitRegion {
    /// One pill in the rail header; payload = global step index.
    ActivityPill(usize),
}
struct Pill {
    text: String,
    fg: Color,
    bg: Color,
    bold: bool,
}
/// Render a TurnActivityGroup into styled lines (1 row when collapsed,
/// 1 + trace tree rows + footer when expanded).
#[must_use]
pub fn render_activity_group(
    group: &TurnActivityGroup,
    width: usize,
    theme: &Theme,
    nerd_fonts: bool,
) -> Vec<Line> {
    if group.steps.is_empty() {
        return Vec::new();
    }
    let total = group.steps.len();
    // Determine which pill is highlighted (selected pill when inspecting, otherwise the tail step)
    let active_global_idx = group
        .selected_pill
        .filter(|&i| i < total)
        .unwrap_or(total - 1);
    let pills = build_pills(group, width, theme, nerd_fonts, active_global_idx);
    let pills_w = pills_width(&pills, nerd_fonts);
    // Active step label + duration + status summary + chevron
    let active_step = &group.steps[active_global_idx];
    let active_badge = badge_for_step(active_step);
    let dur_w = match active_step.duration_ms {
        Some(ms) => 3 + kod_core::engine::format_duration_ms(ms).chars().count(),
        None => 0,
    };
    let failed_n = group
        .steps
        .iter()
        .filter(|s| s.status == ActivityStatus::Failed)
        .count();
    let running_n = group
        .steps
        .iter()
        .filter(|s| s.status == ActivityStatus::Running)
        .count();
    let summary_w = (if failed_n > 0 {
        2 + failed_n.to_string().chars().count()
    } else {
        0
    }) + (if running_n > 0 {
        2 + running_n.to_string().chars().count()
    } else {
        0
    });
    // Leading space + pills + "  " + label + " · dur" + summary + chevron.
    let label_max = width
        .saturating_sub(1 + pills_w + dur_w + summary_w + 2)
        .saturating_sub(2);
    let label_text = truncate(&active_badge.label, label_max);
    let mut header_spans: Vec<Span> = vec![Span::raw(" ")];
    if nerd_fonts {
        header_spans.extend(render_interlocking_pills(&pills, theme.background));
    } else {
        header_spans.extend(render_ascii_pills(&pills));
    }
    if !label_text.is_empty() {
        let label_style = if active_step.status == ActivityStatus::Failed {
            Style::default()
                .fg(theme.error)
                .add_modifier(Modifier::BOLD)
        } else if active_step.status == ActivityStatus::Running {
            Style::default().fg(theme.foreground)
        } else {
            Style::default().fg(theme.dim)
        };
        header_spans.push(Span::styled(format!("  {label_text}"), label_style));
    }
    if let Some(ms) = active_step.duration_ms {
        header_spans.push(Span::styled(
            format!(" · {}", kod_core::engine::format_duration_ms(ms)),
            Style::default().fg(theme.dim),
        ));
    }
    if failed_n > 0 {
        header_spans.push(Span::styled(
            format!(" ✗{failed_n}"),
            Style::default()
                .fg(theme.error)
                .add_modifier(Modifier::BOLD),
        ));
    }
    if running_n > 0 {
        header_spans.push(Span::styled(
            format!(" ◌{running_n}"),
            Style::default().fg(theme.warning),
        ));
    }
    let chevron = if group.expanded { " ⌃" } else { " ⌄" };
    let chevron_style = if group.expanded {
        Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.dim).add_modifier(Modifier::BOLD)
    };
    header_spans.push(Span::styled(chevron, chevron_style));
    let mut lines = vec![Line::from_spans(header_spans)];
    if !group.expanded {
        return lines;
    }
    // Expanded trace tree: one row per step, branch spine + status glyph
    // + tool icon + label, duration right-aligned.
    let inner_w = width.saturating_sub(6).max(16);
    let total_dur: u64 = group.steps.iter().filter_map(|s| s.duration_ms).sum();
    for (idx, step) in group.steps.iter().enumerate() {
        let is_selected = idx == active_global_idx;
        let is_last = idx + 1 == group.steps.len();
        let badge = badge_for_step(step);
        let row_bg = if is_selected {
            Some(theme.pill_bg)
        } else {
            None
        };
        let mut row_style = Style::default();
        if let Some(bg) = row_bg {
            row_style = row_style.bg(bg);
        }
        let (status_glyph, status_color) = match step.status {
            ActivityStatus::Completed => ("✓", theme.tool),
            ActivityStatus::Running => ("◌", theme.warning),
            ActivityStatus::Failed => ("✗", theme.error),
        };
        let dur_str = match step.duration_ms {
            Some(ms) => kod_core::engine::format_duration_ms(ms),
            None if step.status == ActivityStatus::Running => "running…".to_string(),
            None => String::new(),
        };
        let icon = badge.icon(nerd_fonts);
        // "  ├─ " / "  └─ " (5) + status glyph + " " (2) + icon + " " (2).
        let prefix_len = 9;
        let right_len = dur_str.chars().count();
        let label_budget = width.saturating_sub(prefix_len + right_len + 2);
        let label_trimmed = truncate(&badge.label, label_budget);
        let spacer_len = width
            .saturating_sub(prefix_len + label_trimmed.chars().count() + right_len + 1)
            .max(1);
        let spine = if is_last { "  └─ " } else { "  ├─ " };
        let mut spans = vec![
            Span::styled(spine, row_style.fg(theme.border)),
            Span::styled(
                format!("{status_glyph} "),
                row_style.fg(status_color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{icon} "),
                row_style.fg(badge.color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                label_trimmed,
                row_style.fg(if is_selected {
                    theme.foreground
                } else {
                    theme.dim
                }),
            ),
            Span::styled(" ".repeat(spacer_len), row_style),
        ];
        if !dur_str.is_empty() {
            spans.push(Span::styled(
                dur_str,
                row_style.fg(if step.status == ActivityStatus::Running {
                    theme.warning
                } else {
                    theme.dim
                }),
            ));
        }
        lines.push(Line::from_spans(spans));
        // Show detailed output body for the selected or failed step. The
        // spine continues under the body, except under the last row,
        // whose branch is already closed.
        if (is_selected || step.status == ActivityStatus::Failed) && !step.output.trim().is_empty()
        {
            let body_style = if step.status == ActivityStatus::Failed {
                Style::default().fg(theme.error)
            } else {
                Style::default().fg(theme.dim)
            };
            let body_lines = ChatWidget::render_step_body(&step.output, inner_w, body_style, theme);
            let body_spine = if is_last { "      " } else { "  │   " };
            for bl in body_lines.into_iter().take(12) {
                let mut bspans = vec![Span::styled(body_spine, Style::default().fg(theme.border))];
                bspans.extend(bl.spans);
                lines.push(Line::from_spans(bspans));
            }
        }
    }
    // Dim footer: step count, total time, and any failure/running counts.
    let mut footer = format!("{total} steps");
    if total_dur > 0 {
        footer.push_str(&format!(
            " · {}",
            kod_core::engine::format_duration_ms(total_dur)
        ));
    }
    if failed_n > 0 {
        footer.push_str(&format!(" · {failed_n} failed"));
    }
    if running_n > 0 {
        footer.push_str(&format!(" · {running_n} running"));
    }
    lines.push(Line::from_spans(vec![
        Span::raw("         "),
        Span::styled(footer, Style::default().fg(theme.dim)),
    ]));
    lines
}
/// Cell regions occupied by the visible pills of the header row, for
/// click resolution.
///
/// Returns `(HitRegion, rect)` per *step* pill, in paint order.
/// The rects are computed from exactly the same pill window the header
/// painter uses (`pill_window`), so a region always covers the cells
/// its pill painted:
///
/// * the header starts with one leading space at `origin.x`;
/// * Nerd Fonts: each pill is its left Powerline cap (1 cell) + its
///   icon + short name, and the last pill also owns the closing right
///   cap (1 cell). Caps interlock: the next pill's left cap starts
///   where the previous pill's text ended — there is no gap and no
///   overlap;
/// * ASCII fallback: each pill is `[` + icon + short name + `]`.
///
/// The `+N` overflow pill (shown when older steps are scrolled out of
/// the visible window) has no step behind it, so it gets **no** region:
/// clicking it cannot select a step. `origin` is the top-left cell of
/// the header row (the row `render_activity_group` paints first);
/// `width` is the same width passed to `render_activity_group` — the
/// pill window (and therefore the regions) shrinks with it, so regions
/// stay valid at any width. Regions are returned unclipped so the
/// caller can `push_clipped` them against the chat area it painted
/// into. The header row is 1 cell tall.
///
/// The caller registers the regions into a per-frame
/// `tuvix::hit::HitMap<HitRegion>` (paint order) and resolves a click
/// with `hit_test(Position)`: the returned id carries the global step
/// index, i.e. the value `TurnActivityGroup::selected_pill` holds, so
/// the handler can select that step (and expand the group, like
/// `step_newest_activity_pill` does) or toggle the group.
#[must_use]
pub fn pill_regions(
    group: &TurnActivityGroup,
    origin: Position,
    width: usize,
    nerd_fonts: bool,
) -> Vec<(HitRegion, Rect)> {
    if group.steps.is_empty() {
        return Vec::new();
    }
    let total = group.steps.len();
    let (texts, overflow, visible_start) = pill_window(group, width, nerd_fonts);
    // Pill text widths, in display cells, in paint order — overflow
    // first (no region), then one entry per visible step.
    let mut regions: Vec<(HitRegion, Rect)> = Vec::with_capacity(total - visible_start);
    // Cursor: one leading space, then pills back to back.
    let mut x = origin.x.saturating_add(1);
    let mut idx = 0usize; // index into `texts`
    if overflow > 0 {
        let w = if nerd_fonts {
            1 + texts[idx].as_str().width() // left cap + "+N"
        } else {
            texts[idx].as_str().width() + 2 // "[+N]"
        };
        x = x.saturating_add(u16::try_from(w).unwrap_or(u16::MAX));
        idx += 1;
    }
    let last = texts.len().saturating_sub(1);
    for step_i in visible_start..total {
        let text_w = texts[idx].as_str().width();
        let mut w = if nerd_fonts {
            1 + text_w // left cap + icon + short name
        } else {
            text_w + 2 // "[" + icon + short name + "]"
        };
        if nerd_fonts && idx == last {
            w += 1; // last pill owns the closing right cap
        }
        let w_u16 = u16::try_from(w).unwrap_or(u16::MAX);
        regions.push((
            HitRegion::ActivityPill(step_i),
            Rect::new(x, origin.y, w_u16, 1),
        ));
        x = x.saturating_add(w_u16);
        idx += 1;
    }
    regions
}

/// Short pill label for a badge: the tool's short name (`vitest`,
/// `eslint`, `read`, `edit`, `think`, …), derived from the badge label
/// so the rail needs no new per-tool table. Failed steps carry
/// `"Failed: <brief>"` — the tool identity is the brief's first word.
fn pill_short_label(badge: &StepBadge) -> String {
    let label = badge.label.as_str();
    let head_source = label.strip_prefix("Failed: ").unwrap_or(label);
    let head = head_source.split([':', ' ']).next().unwrap_or(head_source);
    let short = match head.to_ascii_lowercase().as_str() {
        "thinking..." | "thinking" => "think",
        "vitest" => "vitest",
        "eslint" | "lint" => "eslint",
        "jest" => "jest",
        "prettier" => "prettier",
        "vite" => "vite",
        "biome" => "biome",
        "test" => "test",
        "docker" => "docker",
        "k8s" => "k8s",
        "git" => "git",
        "search" | "searching" => "search",
        "http" => "http",
        "build" => "build",
        "db" => "db",
        "node" => "node",
        "bun" => "bun",
        "deno" => "deno",
        "ts" => "ts",
        "go" => "go",
        "cargo" => "cargo",
        "python" => "python",
        "reading" => "read",
        "editing" => "edit",
        "listing" => "list",
        "fetching" => "fetch",
        "run" => "run",
        "waiting" => "input",
        _ => head,
    };
    truncate(short, 8)
}

/// Pill text for one step: icon + short name; running steps carry a
/// trailing `…` (a static "still going" mark).
fn pill_text(step: &ActivityStep, nerd_fonts: bool) -> String {
    let badge = badge_for_step(step);
    let icon = badge.icon(nerd_fonts);
    let short = pill_short_label(&badge);
    if step.status == ActivityStatus::Running {
        format!("{icon} {short}…")
    } else {
        format!("{icon} {short}")
    }
}

/// Visible pill texts for a group, in paint order, plus the overflow
/// count and the global index of the first visible step. The window is
/// the last `MAX_VISIBLE_PILLS` steps; when the pills alone would leave
/// less than `MIN_LABEL_BUDGET` for the header label, the oldest pills
/// drop into the overflow count so the header always stays one line.
/// The painter and `pill_regions` both use this, so regions always
/// match the paint.
fn pill_window(
    group: &TurnActivityGroup,
    width: usize,
    nerd_fonts: bool,
) -> (Vec<String>, usize, usize) {
    let total = group.steps.len();
    let mut visible_start = total.saturating_sub(MAX_VISIBLE_PILLS);
    let mut overflow = visible_start;
    loop {
        let mut texts: Vec<String> = Vec::with_capacity(total - visible_start + 1);
        if overflow > 0 {
            texts.push(format!("+{overflow}"));
        }
        for step in &group.steps[visible_start..] {
            texts.push(pill_text(step, nerd_fonts));
        }
        let w = pill_texts_width(&texts, nerd_fonts);
        // Stop when it fits, or when only one step pill is left (the
        // last pill is never dropped into the overflow).
        if w + MIN_LABEL_BUDGET <= width || total - visible_start <= 1 {
            return (texts, overflow, visible_start);
        }
        visible_start += 1;
        overflow += 1;
    }
}

/// Display width of a pill list, caps included.
fn pill_texts_width(texts: &[String], nerd_fonts: bool) -> usize {
    if texts.is_empty() {
        return 0;
    }
    let text_w: usize = texts.iter().map(|t| t.as_str().width()).sum();
    if nerd_fonts {
        text_w + texts.len() + 1 // one left cap per pill + closing right cap
    } else {
        text_w + texts.len() * 2 // "[" + "]" per pill
    }
}

/// Styled pills for the header, in paint order (overflow pill first).
/// Failed steps always get the error background (errors are never
/// hidden); the active pill gets the accent background with dark ink;
/// the rest alternate the two pill surfaces. Active and running pills
/// are bold.
fn build_pills(
    group: &TurnActivityGroup,
    width: usize,
    theme: &Theme,
    nerd_fonts: bool,
    active_global_idx: usize,
) -> Vec<Pill> {
    let (texts, overflow, visible_start) = pill_window(group, width, nerd_fonts);
    let mut pills: Vec<Pill> = Vec::with_capacity(texts.len());
    let mut idx = 0usize;
    if overflow > 0 {
        pills.push(Pill {
            text: texts[idx].clone(),
            fg: theme.dim,
            bg: theme.pill_bg,
            bold: false,
        });
        idx += 1;
    }
    for (local_i, step) in group.steps[visible_start..].iter().enumerate() {
        let global_i = visible_start + local_i;
        let is_active = global_i == active_global_idx;
        let badge = badge_for_step(step);
        // The muted accent is light, so white ink on it is only 2.77:1 —
        // use dark ink (6.82:1) instead. Failed pills keep white on error.
        let (fg, bg) = if step.status == ActivityStatus::Failed {
            (Color::White, theme.error)
        } else if is_active {
            (theme.background, theme.accent)
        } else {
            (
                badge.color,
                if local_i % 2 == 0 {
                    theme.pill_bg
                } else {
                    theme.pill_bg_alt
                },
            )
        };
        pills.push(Pill {
            text: texts[idx].clone(),
            fg,
            bg,
            bold: is_active || step.status == ActivityStatus::Running,
        });
        idx += 1;
    }
    debug_assert_eq!(idx, texts.len());
    pills
}

/// Display width of styled pills, caps included (same as
/// `pill_texts_width`, kept for the header budget).
fn pills_width(pills: &[Pill], nerd_fonts: bool) -> usize {
    if pills.is_empty() {
        return 0;
    }
    let text_w: usize = pills.iter().map(|p| p.text.as_str().width()).sum();
    if nerd_fonts {
        text_w + pills.len() + 1
    } else {
        text_w + pills.len() * 2
    }
}

/// Build overlapping capsule spans where each pill's left cap transitions from prev_bg.
fn render_interlocking_pills(pills: &[Pill], canvas_bg: Color) -> Vec<Span> {
    let mut spans = Vec::with_capacity(pills.len() * 2 + 1);
    let mut prev_bg = canvas_bg;
    for pill in pills {
        spans.push(Span::styled(
            LEFT_CAP,
            Style::default().fg(pill.bg).bg(prev_bg),
        ));
        let mut text_style = Style::default().fg(pill.fg).bg(pill.bg);
        if pill.bold {
            text_style = text_style.add_modifier(Modifier::BOLD);
        }
        spans.push(Span::styled(pill.text.clone(), text_style));
        prev_bg = pill.bg;
    }
    if let Some(last) = pills.last() {
        spans.push(Span::styled(
            RIGHT_CAP,
            Style::default().fg(last.bg).bg(canvas_bg),
        ));
    }
    spans
}
fn render_ascii_pills(pills: &[Pill]) -> Vec<Span> {
    let mut spans = Vec::with_capacity(pills.len() * 3);
    for pill in pills {
        spans.push(Span::styled("[", Style::default().fg(pill.bg)));
        let mut text_style = Style::default().fg(pill.fg);
        if pill.bold {
            text_style = text_style.add_modifier(Modifier::BOLD);
        }
        spans.push(Span::styled(pill.text.clone(), text_style));
        spans.push(Span::styled("]", Style::default().fg(pill.bg)));
    }
    spans
}
fn badge_for_step(step: &ActivityStep) -> StepBadge {
    match &step.kind {
        ActivityKind::Thinking => thinking_badge(),
        ActivityKind::Tool {
            tool_name,
            command_or_path,
        } => classify_tool(
            tool_name,
            command_or_path,
            step.status == ActivityStatus::Failed,
        ),
    }
}
fn truncate(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_step(id: &str, kind: ActivityKind, status: ActivityStatus) -> ActivityStep {
        ActivityStep {
            id: id.to_string(),
            kind,
            status,
            duration_ms: Some(120),
            output: "ok".to_string(),
        }
    }

    #[test]
    fn collapsed_rail_renders_single_line_with_overflow_and_pills() {
        let theme = Theme::violet_obsidian();
        let mut group = TurnActivityGroup::new(sample_step(
            "0",
            ActivityKind::Thinking,
            ActivityStatus::Completed,
        ));
        for i in 1..=7 {
            group.steps.push(sample_step(
                &format!("c{i}"),
                ActivityKind::Tool {
                    tool_name: "execute_command".to_string(),
                    command_or_path: "vitest run".to_string(),
                },
                ActivityStatus::Completed,
            ));
        }
        group.steps.push(sample_step(
            "t-last",
            ActivityKind::Thinking,
            ActivityStatus::Running,
        ));

        let lines = render_activity_group(&group, 100, &theme, true);
        assert_eq!(lines.len(), 1);
        let text: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(text.contains("+4"));
        assert!(text.contains("vitest"));
        assert!(text.contains("think"));
        assert!(text.contains("Thinking..."));
        assert!(text.contains("⌄"));
    }

    #[test]
    fn expanded_rail_renders_trace_tree_with_latencies() {
        let theme = Theme::violet_obsidian();
        let mut group = TurnActivityGroup::new(sample_step(
            "c1",
            ActivityKind::Tool {
                tool_name: "execute_command".to_string(),
                command_or_path: "eslint src/".to_string(),
            },
            ActivityStatus::Completed,
        ));
        group.expanded = true;

        let lines = render_activity_group(&group, 100, &theme, true);
        assert!(lines.len() >= 3);
        let joined: String = lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("⌃"));
        assert!(joined.contains("ESLint: eslint src/"));
        assert!(joined.contains("120ms"));
        assert!(joined.contains("✓"));
        assert!(joined.contains("1 steps"));
    }

    #[test]
    fn expanded_rail_shows_failure_summary_and_error_pill() {
        let theme = Theme::violet_obsidian();
        let mut group = TurnActivityGroup::new(sample_step(
            "c1",
            ActivityKind::Tool {
                tool_name: "execute_command".to_string(),
                command_or_path: "cargo test -p kod-tui".to_string(),
            },
            ActivityStatus::Failed,
        ));
        group.steps[0].duration_ms = Some(1830);
        group.expanded = true;

        let lines = render_activity_group(&group, 100, &theme, true);
        let joined: String = lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("✗1"));
        assert!(joined.contains("Failed: cargo test -p kod-tui"));
        assert!(joined.contains("✗"));
        assert!(joined.contains("1 steps · 1.8s · 1 failed"));
    }

    #[test]
    fn header_never_wraps_at_narrow_width() {
        let theme = Theme::violet_obsidian();
        let mut group = TurnActivityGroup::new(sample_step(
            "0",
            ActivityKind::Thinking,
            ActivityStatus::Completed,
        ));
        for i in 1..=7 {
            group.steps.push(sample_step(
                &format!("c{i}"),
                ActivityKind::Tool {
                    tool_name: "execute_command".to_string(),
                    command_or_path: "vitest run".to_string(),
                },
                ActivityStatus::Completed,
            ));
        }
        group.steps.push(sample_step(
            "t-last",
            ActivityKind::Thinking,
            ActivityStatus::Running,
        ));

        // At width 40 the pill window shrinks until the header fits.
        let lines = render_activity_group(&group, 40, &theme, true);
        assert_eq!(lines.len(), 1);
        let width: usize = lines[0]
            .spans
            .iter()
            .map(|s| s.content.as_ref().width())
            .sum();
        assert!(width <= 40, "header is {width} cells wide at width 40");
        let text: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(text.contains("+8"));
    }

    #[test]
    fn pill_regions_nerd_match_the_painted_header_with_overflow() {
        let mut group = TurnActivityGroup::new(sample_step(
            "0",
            ActivityKind::Thinking,
            ActivityStatus::Completed,
        ));
        for i in 1..=7 {
            group.steps.push(sample_step(
                &format!("c{i}"),
                ActivityKind::Tool {
                    tool_name: "execute_command".to_string(),
                    command_or_path: "vitest run".to_string(),
                },
                ActivityStatus::Completed,
            ));
        }
        group.steps.push(sample_step(
            "t-last",
            ActivityKind::Thinking,
            ActivityStatus::Running,
        ));

        // 9 steps, 5 visible: overflow pill "+4" (cap + 2 cells) after
        // the leading space, then 4 "◆ vitest" pills (cap + 8 cells
        // each) and the running "◆ think…" pill (cap + 8 cells, plus
        // the closing right cap).
        let regions = pill_regions(&group, Position::new(0, 0), 100, true);
        assert_eq!(regions.len(), 5);
        let ids: Vec<usize> = regions
            .iter()
            .map(|(r, _)| match r {
                HitRegion::ActivityPill(i) => *i,
            })
            .collect();
        assert_eq!(ids, vec![4, 5, 6, 7, 8]);
        let rects: Vec<Rect> = regions.iter().map(|(_, r)| *r).collect();
        assert_eq!(rects[0], Rect::new(4, 0, 9, 1));
        assert_eq!(rects[1], Rect::new(13, 0, 9, 1));
        assert_eq!(rects[2], Rect::new(22, 0, 9, 1));
        assert_eq!(rects[3], Rect::new(31, 0, 9, 1));
        assert_eq!(rects[4], Rect::new(40, 0, 10, 1)); // + right cap
        // Regions are contiguous and start right after "+4" (x 1..4).
        assert_eq!(rects[0].x, 4);
    }

    #[test]
    fn pill_regions_ascii_single_pill_respects_origin() {
        let group = TurnActivityGroup::new(sample_step(
            "c1",
            ActivityKind::Thinking,
            ActivityStatus::Running,
        ));
        let regions = pill_regions(&group, Position::new(5, 3), 100, false);
        assert_eq!(regions.len(), 1);
        // "[◈ think…]": 10 cells wide, at origin + leading space.
        assert_eq!(
            regions[0],
            (HitRegion::ActivityPill(0), Rect::new(6, 3, 10, 1))
        );
    }

    #[test]
    fn pill_regions_empty_group_has_no_regions() {
        let mut group = TurnActivityGroup::new(sample_step(
            "c1",
            ActivityKind::Thinking,
            ActivityStatus::Completed,
        ));
        group.steps.clear();
        assert!(pill_regions(&group, Position::new(0, 0), 100, true).is_empty());
    }

    #[test]
    fn pill_short_labels_come_from_badge_labels() {
        assert_eq!(pill_short_label(&thinking_badge()), "think".to_string());
        assert_eq!(
            pill_short_label(&classify_tool("execute_command", "vitest run", false)),
            "vitest".to_string()
        );
        assert_eq!(
            pill_short_label(&classify_tool("read_file", "src/handler.rs", false)),
            "read".to_string()
        );
        assert_eq!(
            pill_short_label(&classify_tool(
                "execute_command",
                "cargo test -p kod-tui",
                true
            )),
            "cargo".to_string()
        );
    }
}
