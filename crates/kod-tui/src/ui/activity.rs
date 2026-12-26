//! Activity rail for tool calls.
//!
//! Every tool message renders as one branch of a vertical trail:
//!
//! ```text
//! ├─ ✓ read_file  crates/kod-tui/src/ui/chat.rs            12ms
//! │     1  //! Chat message display widget.
//! │     2  ...
//! ├─ ◐ execute_command  cargo test -p kod-tui           running
//! ├─ ✗ patch_file  src/lib.rs  mismatch                    failed
//! ```
//!
//! State is carried by the glyph and its colour (running spinner in
//! accent, done check in success, failed cross in error), the tool name
//! is bold, the summary is muted, and the timing or live state is
//! right-aligned. Bodies keep the diff highlighter and the existing
//! four-line preview cap so long outputs stay collapsed.

use crate::app::{KodApp, Message};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::chat::{ChatWidget, TOOL_DISPLAY_LINES};

/// The body placeholder a live tool row carries until its result lands.
pub const LIVE_BODY: &str = "running…";

/// Visual state of one activity-rail step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolState {
    /// Still executing — glyph is the spinner frame.
    Running,
    /// Returned a result.
    Done,
    /// Returned an error.
    Failed,
}

/// A parsed tool message: header split into title / summary / duration,
/// plus the body and its state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolStep {
    /// Running, completed, or failed.
    pub state: ToolState,
    /// The tool name (first token of the header).
    pub title: String,
    /// The remaining header text (path, command, …), empty when absent.
    pub summary: String,
    /// The trailing `· 12ms` timing, when the engine stamped one.
    pub duration: Option<String>,
    /// The tool output body (already trimmed of blank edges).
    pub body: String,
}

impl ToolStep {
    /// Parse a `MessageRole::Tool` content string of the form
    /// `[header]\nbody`. A header without brackets is tolerated.
    #[must_use]
    pub fn parse(content: &str) -> Self {
        let mut parts = content.splitn(2, '\n');
        let first = parts.next().unwrap_or("").trim();
        let header = first
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(first);
        let rest_raw = parts.next().unwrap_or("");
        let body = KodApp::trim_blank_lines(rest_raw);
        let live = body.trim() == LIVE_BODY;
        let failed = body.trim_start().starts_with("Error:");
        let state = if live {
            ToolState::Running
        } else if failed {
            ToolState::Failed
        } else {
            ToolState::Done
        };

        let (head, duration) = match header.rsplit_once(" \u{00b7} ") {
            Some((head, suffix)) if looks_like_duration(suffix) => {
                (head, Some(suffix.trim().to_string()))
            }
            _ => (header, None),
        };
        let mut tokens = head.splitn(2, char::is_whitespace);
        let title = tokens.next().unwrap_or("").to_string();
        let summary = tokens.next().unwrap_or("").trim().to_string();
        Self {
            state,
            title,
            summary,
            duration,
            body,
        }
    }
}

/// A trailing header segment is a duration when it starts with a digit and
/// carries a time unit (`12ms`, `3.4s`, `1m05s`).
fn looks_like_duration(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_digit()) && chars.any(|c| matches!(c, 'm' | 's' | 'h'))
}

/// Truncate `s` to at most `max` display cells, ending in `…` when cut.
fn truncate_cells(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if Span::raw(s).width() <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0usize;
    for ch in s.chars() {
        let cw = Span::raw(ch.to_string()).width().max(1);
        if w + cw + 1 > max {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}

fn cells(s: &str) -> usize {
    Span::raw(s).width()
}

/// Render one tool message as an activity-rail branch.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn tool_lines(app: &KodApp, message: &Message, width: usize) -> Vec<Line<'static>> {
    let theme = app.theme();
    let step = ToolStep::parse(&message.content);
    let rail = Style::default().fg(theme.border);
    let mut lines: Vec<Line<'static>> = Vec::new();

    let (glyph, glyph_style, title_style) = match step.state {
        ToolState::Running => (
            app.spinner_frame().to_string(),
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
        ToolState::Done => (
            "✓".to_string(),
            Style::default()
                .fg(theme.success)
                .add_modifier(Modifier::BOLD),
            Style::default()
                .fg(theme.foreground)
                .add_modifier(Modifier::BOLD),
        ),
        ToolState::Failed => (
            "✗".to_string(),
            Style::default()
                .fg(theme.error)
                .add_modifier(Modifier::BOLD),
            Style::default()
                .fg(theme.error)
                .add_modifier(Modifier::BOLD),
        ),
    };

    // Right-aligned tail: live state while running, duration when known,
    // or a short failure marker.
    let (right_text, right_style) = match step.state {
        ToolState::Running => (
            "running".to_string(),
            Style::default()
                .fg(theme.warning)
                .add_modifier(Modifier::ITALIC),
        ),
        ToolState::Done => (
            step.duration.clone().unwrap_or_default(),
            Style::default().fg(theme.dim),
        ),
        ToolState::Failed => (
            step.duration
                .clone()
                .unwrap_or_else(|| "failed".to_string()),
            Style::default().fg(theme.error),
        ),
    };

    // Header: "├─ ✓ tool  summary ……………… 12ms", always one row.
    let width = width.max(1);
    let prefix_w = 3usize; // "├─ "
    let content_w = width.saturating_sub(prefix_w).max(1);
    let glyph_w = 2usize; // glyph + space
    let title = truncate_cells(&step.title, content_w.saturating_sub(glyph_w));
    let title_w = cells(&title);
    let right_w = cells(&right_text);
    // Room left for the summary once glyph, title, gap and the right
    // tail are accounted for.
    let min_gaps = if right_w > 0 { 2 } else { 0 };
    let summary_room = content_w
        .saturating_sub(glyph_w + title_w + min_gaps + right_w)
        .saturating_sub(2);
    let summary = if step.summary.is_empty() || summary_room < 3 {
        String::new()
    } else {
        truncate_cells(&step.summary, summary_room)
    };
    let summary_w = cells(&summary);

    let header_used =
        prefix_w + glyph_w + title_w + if summary.is_empty() { 0 } else { 2 + summary_w };
    let mut header_spans = vec![
        Span::styled("├─", rail),
        Span::raw(" "),
        Span::styled(format!("{glyph} "), glyph_style),
        Span::styled(title, title_style),
    ];
    if !summary.is_empty() {
        header_spans.push(Span::raw("  "));
        header_spans.push(Span::styled(summary, Style::default().fg(theme.muted)));
    }
    if right_w > 0 && header_used + 1 + right_w <= width {
        let pad = width - header_used - right_w;
        if pad > 0 {
            header_spans.push(Span::raw(" ".repeat(pad)));
        }
        header_spans.push(Span::styled(right_text, right_style));
    } else if right_w > 0 {
        let room = width.saturating_sub(header_used + 1);
        if room >= 2 {
            header_spans.push(Span::raw(" "));
            header_spans.push(Span::styled(truncate_cells(&right_text, room), right_style));
        }
    }
    lines.push(Line::from(header_spans));

    // Body: indented under the rail, diff-highlighted, preview-capped.
    let body_visible = step.state != ToolState::Running && !step.body.is_empty();
    if body_visible {
        let inner = width.saturating_sub(4).max(1);
        let base = match step.state {
            ToolState::Failed => Style::default().fg(theme.error),
            _ => Style::default().fg(theme.muted),
        };
        let rows: Vec<Line<'static>> = if step.state == ToolState::Failed {
            ChatWidget::wrap_text(&step.body, inner)
                .into_iter()
                .map(|r| Line::from(Span::styled(r, base)))
                .collect()
        } else {
            ChatWidget::body_rows(&step.body, inner, base, theme)
        };
        let total = rows.len();
        let expanded = app.is_tool_expanded(&message.id);
        let shown = if expanded {
            total
        } else {
            total.min(TOOL_DISPLAY_LINES)
        };
        for row in rows.into_iter().take(shown) {
            let mut spans = vec![Span::styled("│", rail), Span::raw("   ")];
            spans.extend(row.spans);
            lines.push(Line::from(spans));
        }
        if total > shown {
            lines.push(Line::from(vec![
                Span::styled("│", rail),
                Span::raw("   "),
                Span::styled(
                    format!("… +{} more lines (o expands)", total - shown),
                    Style::default()
                        .fg(theme.warning)
                        .add_modifier(Modifier::ITALIC),
                ),
            ]));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Message;
    use chrono::Utc;
    use kod_types::{MessageId, MessageMetadata, MessageRole};

    fn tool_message(content: &str) -> Message {
        Message {
            id: MessageId::new(),
            role: MessageRole::Tool,
            content: content.to_string(),
            timestamp: Utc::now(),
            metadata: MessageMetadata::default(),
            sequence: 0,
        }
    }

    fn render(app: &KodApp, content: &str, width: usize) -> String {
        let msg = tool_message(content);
        tool_lines(app, &msg, width)
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn parse_splits_title_summary_and_duration() {
        let step = ToolStep::parse("[read_file path=src/lib.rs · 12ms]\nfn main() {}");
        assert_eq!(step.state, ToolState::Done);
        assert_eq!(step.title, "read_file");
        assert_eq!(step.summary, "path=src/lib.rs");
        assert_eq!(step.duration.as_deref(), Some("12ms"));
        assert_eq!(step.body, "fn main() {}");
    }

    #[test]
    fn parse_marks_live_and_failed_rows() {
        assert_eq!(
            ToolStep::parse("[shell]\nrunning…").state,
            ToolState::Running
        );
        assert_eq!(
            ToolStep::parse("[shell]\nError: exit 1").state,
            ToolState::Failed
        );
    }

    #[test]
    fn duration_parse_rejects_non_time_suffixes() {
        assert!(!looks_like_duration("path=a.rs"));
        assert!(!looks_like_duration(""));
        assert!(looks_like_duration("12ms"));
        assert!(looks_like_duration("1m05s"));
    }

    #[test]
    fn done_row_renders_check_name_summary_and_duration() {
        let app = KodApp::new();
        let text = render(&app, "[read_file src/main.rs · 12ms]\nfn main() {}", 80);
        assert!(text.contains("✓"), "done glyph: {text}");
        assert!(text.contains("read_file"), "title: {text}");
        assert!(text.contains("src/main.rs"), "summary: {text}");
        assert!(text.contains("12ms"), "duration: {text}");
        assert!(text.contains("fn main() {}"), "body text: {text}");
    }

    #[test]
    fn running_row_uses_spinner_and_running_label() {
        let app = KodApp::new();
        let text = render(&app, "[shell cargo test]\nrunning…", 80);
        assert!(text.contains("running"), "running tail: {text}");
        assert!(text.contains("shell"), "title: {text}");
        // The placeholder body is never printed as a body row.
        assert_eq!(
            text.matches("running…").count(),
            0,
            "no raw placeholder: {text}"
        );
    }

    #[test]
    fn failed_row_is_red_and_fully_visible() {
        let mut app = KodApp::new();
        let msg = tool_message("[shell]\nError: exit 1");
        app.add_message(msg);
        let id = app.messages().last().unwrap().id.clone();
        app.toggle_tool_expanded(&id);
        let text = render(&app, "[shell]\nError: exit 1", 80);
        assert!(text.contains("✗"), "failure glyph: {text}");
        assert!(text.contains("exit 1"), "error body: {text}");
    }

    #[test]
    fn long_body_collapses_after_four_rows() {
        let app = KodApp::new();
        let body = (0..8)
            .map(|i| format!("row {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let text = render(&app, &format!("[shell]\n{body}"), 80);
        assert!(text.contains("row 3"), "fourth row visible: {text}");
        assert!(!text.contains("row 4"), "fifth row collapsed: {text}");
        assert!(text.contains("+4 more lines (o expands)"), "hint: {text}");
    }

    #[test]
    fn every_rendered_row_fits_the_width() {
        let app = KodApp::new();
        let msg = tool_message(
            "[a_very_long_tool_name_that_keeps_going src/deep/path/module.rs · 123ms]\nbody",
        );
        for width in [10usize, 20, 40, 80] {
            for line in tool_lines(&app, &msg, width) {
                assert!(
                    line.width() <= width,
                    "line {:?} is {} cells at width {width}",
                    line,
                    line.width()
                );
            }
        }
    }
}
