//! Bottom status line — the "what now?" strip.
//!
//! Priority order: confirmation prompts > search mode >
//! offline notice > generation progress > key hints.
//!
//! Errors are deliberately NOT shown here: they live in the chat
//! scroll view, never in a strip above the input box.

use crate::app::KodApp;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

/// Widget for the status bar, displayed just above the input
pub struct StatusWidget;

impl StatusWidget {
    /// Build the status widget.
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// Render the status bar.
    #[allow(clippy::too_many_lines)]
    pub fn render(&self, app: &KodApp, area: Rect, buf: &mut Buffer) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let theme = app.theme();
        let dim = Style::default().fg(theme.dim);

        // 1. Confirmation prompts win — they need an answer.
        if let Some(confirm) = app.pending_confirm() {
            let label = match confirm {
                crate::app::ConfirmKind::Clear => "Clear all messages? y = yes · n/Esc = keep",
                crate::app::ConfirmKind::Quit => {
                    "Quit with a generation running? y = quit · n/Esc = stay"
                }
                crate::app::ConfirmKind::ClearAll => {
                    "Clear chat + memory + checkpoints? Cannot be undone. y = yes · n/Esc = keep"
                }
            };
            Widget::render(
                Line::from(vec![
                    Span::styled(
                        " ! ",
                        Style::default()
                            .fg(theme.background)
                            .bg(theme.warning)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!(" {label}"),
                        Style::default()
                            .fg(theme.warning)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]),
                area,
                buf,
            );
            return;
        }

        // 2. Search mode shows the live query + match count. The
        // label is built in KodApp::search_status_label, which is
        // non-empty for every state where the search bar should be
        // visible — including "editing, empty query" (`/search` just
        // opened, user has not typed yet).
        let search_label = app.search_status_label();
        if !search_label.is_empty() {
            Widget::render(
                Line::from(vec![Span::styled(
                    format!("{search_label} "),
                    Style::default()
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD),
                )]),
                area,
                buf,
            );
            return;
        }

        // 3. No error banner here. Errors live only in the chat
        // scroll view (`fail_generation` pushes the friendly text as
        // a system message and pins the viewport to the bottom), so
        // nothing ever paints over or crowds the input box.
        // `last_error()` stays public for non-visual callers.

        // 4. Offline notice with a way back.
        if app.is_offline() {
            Widget::render(
                Line::from(vec![Span::styled(
                    " offline — provider unreachable · /retry to reconnect · /model to switch ",
                    Style::default()
                        .fg(theme.error)
                        .add_modifier(Modifier::BOLD),
                )]),
                area,
                buf,
            );
            return;
        }

        // 5. Live progress beats idle hints. Single source of truth:
        //    spinner + phase_label + live elapsed ("thinking… · 12s").
        //    The elapsed lives only here — the header carries the
        //    *finished* turn's figure (`took …`), so the two never
        //    duplicate.
        if app.is_generating() {
            let running = app.running_tool_count();
            let phase = if running > 1 {
                format!("⚙ {running} tools running…")
            } else if matches!(app.phase(), crate::app::GenPhase::ExecutingTool(_))
                && app.show_tools()
            {
                "working…".to_string()
            } else {
                app.phase_label().unwrap_or_else(|| "thinking…".to_string())
            };
            let mut spans = vec![
                Span::styled(
                    format!(" {} ", app.spinner_frame()),
                    Style::default()
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    phase,
                    Style::default()
                        .fg(theme.assistant)
                        .add_modifier(Modifier::BOLD),
                ),
            ];
            // Live wall-clock of the running turn. Empty when the turn
            // never started the spinner (e.g. a swarm drive that sets
            // `generating` directly) — then no span, not a dangling `·`.
            let elapsed = app.elapsed_label();
            if !elapsed.is_empty() {
                spans.push(Span::styled(format!(" · {elapsed}"), dim));
            }
            // Time-to-first-token appears the moment the model starts
            // answering. A per-turn measurement; it disappears when the
            // turn ends.
            if let Some(ms) = app.ttft_ms() {
                spans.push(Span::styled(format!(" · ttft {ms}ms"), dim));
            }
            // Streaming rate. Only appears once the second chunk lands.
            if let Some(rate) = app.tokens_per_sec() {
                spans.push(Span::styled(format!(" · {rate:.0} tok/s"), dim));
            }
            spans.push(Span::styled(" · Esc cancels", dim));
            Widget::render(Line::from(spans), area, buf);
            return;
        }

        Widget::render(
            Line::from(vec![Span::styled(format!(" {} ", app.hint_line()), dim)]),
            area,
            buf,
        );
    }
}

impl Default for StatusWidget {
    fn default() -> Self {
        Self::new()
    }
}
