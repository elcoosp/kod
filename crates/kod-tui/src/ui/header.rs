//! Top bar of the TUI — connects the engine state to visible feedback.
//!
//! A single aurora band: brand + model on the left, identity badges and
//! the active goal next, then a right-aligned telemetry cluster with the
//! context meter bar, session cost and last-turn wall-clock.

use crate::app::KodApp;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

/// Widget for the application header, displayed at the top of the terminal
pub struct HeaderWidget;

impl HeaderWidget {
    /// Build the header widget.
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// Render the header bar.
    #[allow(clippy::too_many_lines)]
    pub fn render(&self, app: &KodApp, area: Rect, buf: &mut Buffer) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let theme = app.theme();
        // The whole band shares a subtle elevated surface.
        buf.set_style(area, Style::default().bg(theme.surface));

        let paint = |fg: Color| Style::default().fg(fg).bg(theme.surface);
        let accent = paint(theme.accent).add_modifier(Modifier::BOLD);
        let bright = paint(theme.assistant).add_modifier(Modifier::BOLD);
        let dim = paint(theme.dim);
        let muted = paint(theme.muted);
        let chip = |fg: Color| {
            Style::default()
                .fg(fg)
                .bg(theme.surface_alt)
                .add_modifier(Modifier::BOLD)
        };

        let mut left: Vec<Span<'static>> = vec![
            Span::styled(" ◆ ", accent),
            Span::styled("kod", bright),
            Span::styled(" ", muted),
            Span::styled(
                format!(" {} ", app.model_label()),
                Style::default().fg(theme.foreground).bg(theme.surface_alt),
            ),
        ];

        if app.is_offline() {
            left.push(Span::styled(" ", muted));
            left.push(Span::styled(
                format!(" offline ×{} ", app.consecutive_failures()),
                chip(theme.error),
            ));
        }

        // The active goal identifies the work; it renders before the
        // state badges so narrow terminals clip the badges first.
        if let Some(goal) = app.goal() {
            const MAX_GOAL_DISPLAY_CHARS: usize = 40;
            let shown = if goal.chars().count() > MAX_GOAL_DISPLAY_CHARS {
                let truncated: String = goal.chars().take(MAX_GOAL_DISPLAY_CHARS).collect();
                format!("{truncated}…")
            } else {
                goal.to_string()
            };
            left.push(Span::styled(" │ ", dim));
            left.push(Span::styled(format!("◉ {shown}"), paint(theme.system)));
        }

        // Network indicator: visible whenever the effective network
        // access is enabled. Default is off, so this marks a wider
        // blast radius — it stays.
        if app.network_access_enabled() {
            left.push(Span::styled(" ", muted));
            left.push(Span::styled(" net:on ", chip(theme.warning)));
        }

        // Sandbox badge: `off` is rendered as nothing (an absence of a
        // sandbox is the quiet default); `require-missing` and an
        // active backend (bwrap/landlock/...) stay visible.
        let sandbox = app.sandbox_label();
        if !sandbox.is_empty() && sandbox != "off" {
            left.push(Span::styled(" ", muted));
            let (style, label) = if sandbox == "require-missing" {
                (chip(theme.error), " sandbox:require-missing ".to_string())
            } else {
                (chip(theme.user), format!(" sandbox:{sandbox} "))
            };
            left.push(Span::styled(label, style));
        }

        // Right cluster: context meter, cost, last turn.
        let mut right: Vec<Span<'static>> = Vec::new();
        let usage = app.context_usage();
        let meter_fg = if usage > 0.85 {
            theme.error
        } else if usage > 0.70 {
            theme.warning
        } else {
            theme.success
        };
        let meter_style = if usage > 0.85 {
            paint(theme.error).add_modifier(Modifier::BOLD)
        } else {
            paint(meter_fg)
        };
        let (bar, pct) = meter_parts(usage);
        right.push(Span::styled(" ctx ", dim));
        right.push(Span::styled(bar, meter_style));
        right.push(Span::styled(
            format!(
                " {pct}% {}/{} ",
                app.context_tokens_k(),
                app.context_limit_k()
            ),
            if usage > 0.70 { meter_style } else { muted },
        ));

        // USD cost, when the endpoint carries a `[pricing]` block. Not
        // shown at all when pricing is not configured — a fake
        // `$0.0000` teaches the user that the figure is meaningless.
        if app.cost_known() {
            right.push(Span::styled("· ", dim));
            right.push(Span::styled(
                format!("{} ", format_cost(app.session_cost_usd())),
                paint(theme.success),
            ));
        }

        // Wall-clock the last finished turn took. Lives here instead
        // of the transcript: a duration row per turn was tried and
        // removed as noise, but the figure itself is worth one header
        // slot. Cleared when the next turn begins.
        if app.has_last_turn_duration() {
            right.push(Span::styled("· ", dim));
            right.push(Span::styled(
                format!("took {}", app.last_turn_label()),
                muted,
            ));
        }
        if let Some(last) = right.last_mut() {
            // Trim the trailing pad cell so the cluster hugs the edge.
            let trimmed = last.content.trim_end().to_string();
            *last = Span::styled(trimmed, last.style);
        }

        let left_w = spans_width(&left);
        let right_w = spans_width(&right);
        let width = area.width as usize;
        if left_w + 1 + right_w <= width {
            left.push(Span::raw(" ".repeat(width - left_w - right_w)));
            left.extend(right);
        } else {
            left.push(Span::styled(" ", muted));
            left.extend(right);
        }

        Widget::render(Line::from(left), area, buf);
    }
}

fn spans_width(spans: &[Span<'_>]) -> usize {
    spans.iter().map(Span::width).sum()
}

const METER_CELLS: usize = 8;

/// The context meter: eight-cell bar plus rounded percentage.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn meter_parts(usage: f64) -> (String, u32) {
    let filled = ((usage.clamp(0.0, 1.0) * METER_CELLS as f64).round() as usize).min(METER_CELLS);
    let bar = format!("{}{}", "▰".repeat(filled), "▱".repeat(METER_CELLS - filled));
    let pct = (usage.clamp(0.0, 9.99) * 100.0).round() as u32;
    (bar, pct)
}

impl Default for HeaderWidget {
    fn default() -> Self {
        Self::new()
    }
}

/// Format a USD amount with adaptive precision.
///
/// A local model configured with a very cheap price (a tenth of a
/// cent per million tokens) would round to `$0.00` under two
/// decimals; the same figure shown to four decimals is honest about
/// the fact that a session's cost is, so far, negligibly small. The
/// inverse — printing `$0.0000000` for a real fifty-cent session —
/// is equally bad. Three tiers:
///
/// - `< $0.01` → 4 decimals (`$0.0025`)
/// - `< $1.00` → 3 decimals (`$0.245`)
/// - `>= $1.00` → 2 decimals (`$3.14`)
fn format_cost(usd: f64) -> String {
    if usd < 0.01 {
        format!("${usd:.4}")
    } else if usd < 1.0 {
        format!("${usd:.3}")
    } else {
        format!("${usd:.2}")
    }
}

#[cfg(test)]
mod tests {
    use super::format_cost;

    #[test]
    fn format_cost_picks_precision_by_magnitude() {
        assert_eq!(format_cost(0.0), "$0.0000");
        assert_eq!(format_cost(0.0025), "$0.0025");
        assert_eq!(format_cost(0.0099), "$0.0099");
        assert_eq!(format_cost(0.01), "$0.010");
        assert_eq!(format_cost(0.245), "$0.245");
        assert_eq!(format_cost(0.999), "$0.999");
        assert_eq!(format_cost(1.0), "$1.00");
        assert_eq!(format_cost(2.5), "$2.50");
        assert_eq!(format_cost(1234.5), "$1234.50");
    }
}
