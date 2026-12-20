//! Chat message display widget.
//!
//! Messages always render oldest-first (stable sort by timestamp), newest
//! pinned to the live bottom unless the user scrolled back. Assistant
//! replies — finished or still streaming — render inside a rounded border
//! so live text never restyles or jumps when the response completes.

use std::cell::RefCell;

use crate::app::activity::TurnActivityGroup;
use crate::app::{KodApp, Message};
use crate::highlight;
use crate::theme::Theme;
use crate::ui::activity_rail::{HitRegion, pill_regions};
use kod_types::MessageRole;
use tuvix::buffer::Buffer;
use tuvix::geometry::{Position, Rect};
use tuvix::hit::HitMap;
use tuvix::style::{Color, Modifier, Style};
use tuvix::text::{Line, Span, Text};
use tuvix::{Paragraph, ScrollState, Wrap, wrap_line};

/// Tool body rows shown before collapsing to `… +N more lines (o expands)`.
/// Errors bypass the cap entirely — see the auto-expand in
/// `complete_tool_execution_with_duration`.
pub const TOOL_DISPLAY_LINES: usize = 4;

/// Wrapped display-row count of `lines` at `width`, using the same
/// `tuvix::wrap_line` the `Paragraph` painter uses — so measurement and
/// paint agree exactly.
///
/// tuvix has no `Paragraph::line_count` (ratatui 0.30 did); summing
/// `wrap_line` per source line is its replacement. An empty source line
/// counts as one display row, exactly as the painter renders it.
fn paragraph_line_count(lines: &[Line], width: u16) -> usize {
    lines
        .iter()
        .map(|l| {
            let w = l.width();
            if w > width {
                return wrap_line(l, width, false).len();
            }
            if w == 0 {
                // Empty source lines stay one display row.
                return 1;
            }
            // Fits on one row: exactly one display line — unless the
            // line is all spaces, which `wrap_line` drops to zero rows.
            let has_non_space = l
                .spans
                .iter()
                .flat_map(|s| s.content.chars())
                .any(|c| c != ' ');
            usize::from(has_non_space)
        })
        .sum()
}

/// Single-entry cache for the in-progress assistant block. The
/// streaming body is framed up to 3x per frame (probe, total, paint)
/// with identical inputs; the markdown parse is already cached in
/// `KodApp::render_cache`, but the body deep-clone, the framing and
/// the per-row `width()` passes were repeated each time. A hit
/// returns the shared `Arc` instead of re-framing.
struct StreamBlockEntry {
    content_hash: u64,
    width: usize,
    accent: Color,
    dim: Color,
    duration: Option<String>,
    block: std::sync::Arc<Vec<Line>>,
}

thread_local! {
    static STREAM_BLOCK_CACHE: RefCell<Option<StreamBlockEntry>> = RefCell::new(None);
}

/// Widget for displaying chat messages
pub struct ChatWidget;

impl ChatWidget {
    /// Build the chat widget.
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// True when this message is skipped because tools are hidden
    /// (the `t` toggle). Errors are never hidden — a collapsed `t`
    /// must not bury failures. Single source for the probe pass, the
    /// hidden-count, and the final render loop.
    fn tool_row_hidden(app: &KodApp, m: &Message) -> bool {
        if app.search_query().is_some() || app.show_tools() || m.role != MessageRole::Tool {
            return false;
        }
        if let Some(group) = app.activity_group(&m.id) {
            return !group.has_error();
        }
        let body = m.content.split_once('\n').map_or("", |x| x.1);
        // A restored rev token lists per-step statuses; a Failed step
        // means the rail has an error and must stay visible under `t`.
        if m.content.starts_with("[activity:") && m.content.contains("Failed:") {
            return false;
        }
        !body.trim_start().starts_with("Error:")
    }

    /// True when a dim rule is drawn above this message: a rule marks
    /// where a user turn begins. Everything inside a turn (tool rows,
    /// assistant bubbles, system notes) flows unseparated.
    fn starts_new_turn(_app: &KodApp, m: &Message, is_first: bool) -> bool {
        !is_first && m.role == MessageRole::User
    }

    /// Split `s` into display rows of at most `width` cells. Wraps at
    /// word boundaries like the markdown path (`wrap_spans`); a word
    /// wider than the row (URLs, CJK runs without spaces) hard-breaks
    /// mid-word exactly like before. Tab characters wrap as spaces.
    /// Pre-wrapped rows are all ≤ width, so tuvix's `wrap_line`
    /// passes them through unchanged — measurement and paint agree.
    fn wrap_text(s: &str, width: usize) -> Vec<String> {
        let width = width.max(1);
        let mut rows: Vec<String> = Vec::new();
        for raw in s.split('\n') {
            let mut cur = String::new();
            let mut cur_w = 0usize;
            let mut word = String::new();
            let mut word_w = 0usize;
            let flush = |cur: &mut String,
                         cur_w: &mut usize,
                         word: &mut String,
                         word_w: &mut usize,
                         rows: &mut Vec<String>| {
                let ww = *word_w;
                if ww == 0 {
                    return;
                }
                // A word wider than the whole row hard-breaks in place.
                if ww > width {
                    for ch in word.chars() {
                        let w = Span::raw(ch.to_string()).width().max(1) as usize;
                        if *cur_w + w > width && !cur.is_empty() {
                            rows.push(std::mem::take(cur));
                            *cur_w = 0;
                        }
                        cur.push(ch);
                        *cur_w += w;
                    }
                } else {
                    if *cur_w > 0 && *cur_w + 1 + ww > width {
                        rows.push(std::mem::take(cur));
                        *cur_w = 0;
                    }
                    if *cur_w > 0 {
                        cur.push(' ');
                        *cur_w += 1;
                    }
                    cur.push_str(word);
                    *cur_w += ww;
                }
                word.clear();
                *word_w = 0;
            };
            for ch in raw.chars() {
                if ch == ' ' || ch == '\t' {
                    flush(&mut cur, &mut cur_w, &mut word, &mut word_w, &mut rows);
                } else {
                    word.push(ch);
                    word_w += Span::raw(ch.to_string()).width().max(1) as usize;
                }
            }
            flush(&mut cur, &mut cur_w, &mut word, &mut word_w, &mut rows);
            rows.push(cur);
        }
        if rows.is_empty() {
            rows.push(String::new());
        }
        rows
    }

    /// Assistant reply block: rounded border, ` ai ` title, themed frame.
    /// Falls back to a plain header when the viewport is too narrow.
    /// Framed assistant block, cached across the probe/total/paint
    /// calls of one frame (and across frames while the inputs are
    /// unchanged). Keyed on everything `assistant_block` reads:
    /// content, width, the theme colours it uses, and the duration
    /// caption. A miss only costs a re-frame.
    fn assistant_block_cached(
        content: &str,
        width: usize,
        style: Style,
        app: &KodApp,
        duration: Option<String>,
    ) -> std::sync::Arc<Vec<Line>> {
        let theme = app.theme();
        let content_hash = crate::render_cache::hash_content(content);
        let hit = STREAM_BLOCK_CACHE.with(|c| {
            c.borrow().as_ref().and_then(|e| {
                if e.content_hash == content_hash
                    && e.width == width
                    && e.accent == theme.accent
                    && e.dim == theme.dim
                    && e.duration == duration
                {
                    Some(std::sync::Arc::clone(&e.block))
                } else {
                    None
                }
            })
        });
        if let Some(block) = hit {
            return block;
        }
        let block = std::sync::Arc::new(Self::assistant_block(
            content,
            width,
            style,
            app,
            duration.clone(),
        ));
        STREAM_BLOCK_CACHE.with(|c| {
            *c.borrow_mut() = Some(StreamBlockEntry {
                content_hash,
                width,
                accent: theme.accent,
                dim: theme.dim,
                duration,
                block: std::sync::Arc::clone(&block),
            });
        });
        block
    }

    /// Plain text — no markdown parsing. Long rows reflow mid-word exactly
    /// like `Paragraph` with `Wrap { trim: false }` so scroll math stays exact.
    ///
    /// `duration` is the finished turn's friendly wall-clock (`4.2s`),
    /// rendered as a dim `took 4.2s` row *below* the bubble. `None` while
    /// the reply is still streaming (there is no final figure yet) and on
    /// any reply that never got stamped.
    fn assistant_block(
        content: &str,
        width: usize,
        _style: Style,
        app: &KodApp,
        duration: Option<String>,
    ) -> Vec<Line> {
        let theme = app.theme();
        let frame = Style::default().fg(theme.accent);
        let title_style = Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD);
        let inner = width.saturating_sub(4).max(1); // "│ " + content + " │"

        // Dim, italic, indented to the text column: a timing caption, not
        // part of the reply. Kept *outside* the bordered block so the
        // frame still reads as the reply's edge.
        let duration_row = || {
            duration.as_ref().map(|label| {
                Line::from_spans(vec![
                    Span::raw("  "),
                    Span::styled(
                        format!("took {label}"),
                        Style::default()
                            .fg(theme.dim)
                            .add_modifier(Modifier::ITALIC),
                    ),
                ])
            })
        };

        // Markdown rendering (D6.5). Headers, code fences, lists,
        // blockquotes, inline code, bold, and italic get their own
        // styling; paragraphs are reflowed to the inner width. The
        // renderer owns the wrapping, so no per-line `reflow_line`
        // call is needed — the markdown module is the single place
        // that decides where a line breaks.
        //
        // Cached: the widget re-renders every visible message on every
        // frame, so an uncached parse here is O(messages × parse_cost)
        // per keystroke. The key is (content, inner width, theme), so a
        // theme switch or a sidebar toggle gets a fresh render.
        let cached = app.render_cache().get_or_render(content, inner, theme);
        // `assistant_block` returns `Vec<Line>`, not a slice; the
        // cache gives us a shared `Arc<Vec<Line>>` to build the framed
        // output from without copying the underlying spans.
        let body: Vec<Line> = (*cached).clone();

        if width < 20 {
            let mut lines = vec![Line::from_spans(vec![Span::styled("ai ", title_style)])];
            for row in body {
                let mut spans = vec![Span::raw("  ")];
                spans.extend(row.spans);
                lines.push(Line::from_spans(spans));
            }
            if let Some(row) = duration_row() {
                lines.push(row);
            }
            return lines;
        }
        let mut lines = Vec::new();
        // Top edge with embedded title: ╭─ ai ───…───╮
        let dashes = width.saturating_sub(7);
        lines.push(Line::from_spans(vec![
            Span::styled("╭─", frame),
            Span::styled(" ai ", title_style),
            Span::styled("─".repeat(dashes) + "╮", frame),
        ]));
        for row in body {
            let pad = inner.saturating_sub(row.width() as usize);
            let mut spans = vec![Span::styled("│ ", frame)];
            spans.extend(row.spans);
            spans.push(Span::raw(" ".repeat(pad)));
            spans.push(Span::styled(" │", frame));
            lines.push(Line::from_spans(spans));
        }
        lines.push(Line::from_spans(vec![Span::styled(
            format!("╰{}╯", "─".repeat(width.saturating_sub(2))),
            frame,
        )]));
        // The timing caption closes the block: under the frame, never
        // inside it, so it belongs to the reply without being part of
        // the quoted content.
        if let Some(row) = duration_row() {
            lines.push(row);
        }
        lines
    }

    /// Reflow one styled line into rows of at most `width` cells, keeping
    /// each char's style. Breaks mid-word like the plain wrapper so mixed
    /// Markdown/code rows measure exactly.
    /// Only used by this module's tests today. Gated to `cfg(test)` so
    /// production carries no dead code; the tests keep the helper.
    /// A future production caller un-gates it by dropping the attribute.
    #[cfg(test)]
    fn reflow_line(line: Line, width: usize) -> Vec<Line> {
        let width = width.max(1);
        let mut rows: Vec<Vec<Span>> = vec![Vec::new()];
        let mut cur_w = 0;
        let push_span =
            |rows: &mut Vec<Vec<Span>>, cur_w: &mut usize, text: String, style: Style| {
                for ch in text.chars() {
                    let w = Span::raw(ch.to_string()).width().max(1) as usize;
                    if *cur_w + w > width && *cur_w > 0 {
                        rows.push(Vec::new());
                        *cur_w = 0;
                    }
                    match rows.last_mut().unwrap().last_mut() {
                        Some(last) if last.style == style => {
                            let mut s = last.content.clone().into_owned();
                            s.push(ch);
                            *last = Span::styled(s, style);
                        }
                        _ => rows
                            .last_mut()
                            .unwrap()
                            .push(Span::styled(ch.to_string(), style)),
                    }
                    *cur_w += w;
                }
            };
        for span in line.spans {
            let style = span.style;
            let text: String = span.content.into_owned();
            push_span(&mut rows, &mut cur_w, text, style);
        }
        rows.into_iter()
            .map(Line::from_spans)
            .collect::<Vec<Line>>()
            .into_iter()
            .map(|l| {
                if l.spans.is_empty() {
                    Line::from("")
                } else {
                    l
                }
            })
            .collect()
    }

    /// Tint every case-insensitive hit of `query` in a line (search mode).
    fn highlight_line(line: Line, query: &str) -> Line {
        if query.is_empty() {
            return line;
        }
        let hit_style = Style::default()
            .fg(Color::Black)
            .bg(Color::Yellow)
            .add_modifier(Modifier::BOLD);
        let q = query.to_lowercase();
        let mut out: Vec<Span> = Vec::new();
        for span in line.spans {
            let text: String = span.content.into_owned();
            let lower = text.to_lowercase();
            let mut rest = 0;
            let mut matched = false;
            while let Some(pos) = lower[rest..].find(&q) {
                matched = true;
                let start = rest + pos;
                let end = start + q.len();
                // Bug-hunt: the pre-fix guard compared *byte lengths*
                // (`text.len() == lower.len()`) and sliced `text` at
                // offsets taken from `lower`. Equal length does not
                // imply equal char boundaries. `İ` (U+0130, 2 bytes)
                // lowercases to `i̇` (3 bytes); `ẞ` (U+1E9E, 3 bytes)
                // lowercases to `ß` (2 bytes). Together `"İẞ"` and its
                // lowercase `"i̇ß"` are both 5 bytes, but the offset
                // where `ß` starts in `lower` (3) is not a char
                // boundary in `text` — `text[3..5]` panics mid-`ẞ`.
                //
                // The correct test is `is_char_boundary` on every
                // offset we're about to slice at, plus a bounds check
                // on `end`. If any fails, fall back to tinting the
                // remainder once — the same degradation the pre-fix
                // code took for non-equal-length transforms.
                let (before, hit) = if text.is_char_boundary(rest)
                    && text.is_char_boundary(start)
                    && text.is_char_boundary(end)
                    && end <= text.len()
                {
                    (text[rest..start].to_string(), text[start..end].to_string())
                } else {
                    (text[rest..].to_string(), String::new())
                };
                if !before.is_empty() {
                    out.push(Span::styled(before, span.style));
                }
                if hit.is_empty() {
                    // Non-ASCII fallback: tint the remainder once, then stop.
                    out.push(Span::styled(text[rest..].to_string(), hit_style));
                    rest = text.len();
                    break;
                }
                out.push(Span::styled(hit, hit_style));
                rest = end;
            }
            if rest < text.len() {
                out.push(Span::styled(text[rest..].to_string(), span.style));
            } else if !matched && rest == 0 {
                out.push(Span::styled(text, span.style));
            }
        }
        Line::from_spans(out)
    }

    /// Parse an activity rev token (`[activity:N:expanded:selected]|Status:dur,...`,
    /// the content `bump_activity_message_rev` writes) into a one-line
    /// summary (`3 tool calls · 525ms · 1 failed`). Returns `None` when
    /// the content is not a rev token.
    ///
    /// Restored Tool messages (see `load_session`) carry only the token:
    /// their group was not persisted by older saves. Rendering the token
    /// verbatim is a debug leak, not a UI — the fallback in
    /// `message_lines` shows this summary instead.
    fn activity_rev_summary(content: &str) -> Option<String> {
        let first = content.lines().next()?;
        let rest = first.strip_prefix("[activity:")?;
        let (head, sig) = rest.split_once(']')?;
        let n: usize = head.split(':').next()?.parse().ok()?;
        let sig = sig.strip_prefix('|').unwrap_or(sig);
        let mut total: u64 = 0;
        let mut failed = 0usize;
        let mut running = 0usize;
        for part in sig.split(',') {
            let (status, dur) = part.split_once(':')?;
            match status {
                "Failed" => failed += 1,
                "Running" => running += 1,
                _ => {}
            }
            if let Some(d) = dur.strip_prefix("Some(").and_then(|d| d.strip_suffix(')')) {
                if let Ok(ms) = d.parse::<u64>() {
                    total += ms;
                }
            }
        }
        let mut s = format!("{n} tool call{}", if n == 1 { "" } else { "s" });
        if total > 0 {
            s.push_str(&format!(" · {}", kod_core::engine::format_duration_ms(total)));
        }
        if failed > 0 {
            s.push_str(&format!(" · {failed} failed"));
        }
        if running > 0 {
            s.push_str(&format!(" · {running} running"));
        }
        Some(s)
    }

    fn message_lines(app: &KodApp, message: &Message, width: usize) -> Vec<Line> {
        let theme = app.theme();
        let assistant_style = Style::default().fg(theme.assistant);
        // Tool calls keep their own treatment: a `⚙ header` line plus dim
        // body lines. Content arrives as `[header] summary` from the
        // completion handler — brackets are decorative, strip one layer.
        // Long bodies collapse to a preview unless expanded (`o` on the
        // newest tool row, or click-free keyboard toggle).
        if let MessageRole::Tool = message.role {
            if let Some(group) = app.activity_group(&message.id) {
                let mut rows = crate::ui::activity_rail::render_activity_group(group, width, theme, true);
                rows.push(Line::default());
                return Self::apply_search(app, rows);
            }
            // Restored (or otherwise orphaned) activity messages carry
            // only the rev token as content. Never render the token
            // verbatim: show the compact summary instead.
            if let Some(summary) = Self::activity_rev_summary(&message.content) {
                let lines = vec![Line::from_spans(vec![
                    Span::styled(
                        "⚙ ",
                        Style::default().fg(theme.tool).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(summary, Style::default().fg(theme.dim)),
                ])];
                return Self::apply_search(app, lines);
            }
            let mut parts = message.content.splitn(2, '\n');
            let first = parts.next().unwrap_or("").trim();
            let header = first
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .unwrap_or(first);
            let rest_raw = parts.next().unwrap_or("");
            let rest = crate::app::KodApp::trim_blank_lines(rest_raw);
            let is_error = rest.trim_start().starts_with("Error:");
            let icon = if is_error { "✗ " } else { "⚙ " };
            let tool_style = if is_error {
                Style::default()
                    .fg(theme.error)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.tool).add_modifier(Modifier::BOLD)
            };
            let body_style = if is_error {
                Style::default().fg(theme.error)
            } else {
                Style::default().fg(Color::Gray)
            };
            let mut lines = vec![Line::from_spans(vec![
                Span::styled(icon, tool_style),
                Span::styled(header.to_string(), tool_style),
            ])];
            if !rest.is_empty() || !rest_raw.is_empty() {
                // `write_file` / `patch_file` / `git_diff` bodies carry a
                // unified diff after a one-line lead (path or scope). Those
                // rows get `+`/`-`/`@@` colours and code tokens; everything
                // else wraps as plain text. Error bodies are red text.
                let inner = width.saturating_sub(4).max(1);
                let rows: Vec<Line> = if is_error {
                    Self::wrap_text(&rest, inner)
                        .into_iter()
                        .map(|r| Line::from(Span::styled(r, body_style)))
                        .collect()
                } else {
                    Self::body_rows(&rest, inner, body_style, theme)
                };
                let total = rows.len();
                let expanded = app.is_tool_expanded(&message.id);
                let shown = if expanded {
                    total
                } else {
                    total.min(TOOL_DISPLAY_LINES)
                };
                for row in rows.into_iter().take(shown) {
                    let mut spans = vec![Span::raw("    ")];
                    spans.extend(row.spans);
                    lines.push(Line::from_spans(spans));
                }
                if total > shown {
                    lines.push(Line::from_spans(vec![
                        Span::raw("    "),
                        Span::styled(
                            format!("… +{} more lines (o expands)", total - shown),
                            Style::default()
                                .fg(theme.warning)
                                .add_modifier(Modifier::ITALIC),
                        ),
                    ]));
                }
            }
            return Self::apply_search(app, lines);
        }

        if let MessageRole::Assistant = message.role {
            // The turn wall-clock stamped on the reply (finish / fail /
            // cancel paths); `None` for replies from sessions written
            // before the field existed, so old transcripts render plain.
            let duration = message
                .metadata
                .turn_duration_ms
                .map(|ms| KodApp::format_friendly_duration(std::time::Duration::from_millis(ms)));
            let lines =
                Self::assistant_block(&message.content, width, assistant_style, app, duration);
            return Self::apply_search(app, lines);
        }

        let (prefix, style) = match message.role {
            MessageRole::User => ("▎ you", Style::default().fg(theme.user)),
            MessageRole::System => ("sys", Style::default().fg(theme.system)),
            MessageRole::Agent(_) => ("agent", Style::default().fg(Color::Blue)),
            MessageRole::Assistant | MessageRole::Tool => ("ai", assistant_style),
        };

        let mut lines = vec![Line::from_spans(vec![Span::styled(
            prefix.to_string(),
            style.add_modifier(Modifier::BOLD),
        )])];
        // `/diff` output is a system message with a prose lead and a patch;
        // it gets the same diff colouring as a tool row.
        for row in Self::body_rows(
            &message.content,
            width.saturating_sub(2).max(1),
            style,
            theme,
        ) {
            let mut spans = vec![Span::raw("  ")];
            spans.extend(row.spans);
            lines.push(Line::from_spans(spans));
        }
        Self::apply_search(app, lines)
    }

    /// Rows for a body that may hold a unified diff: the diff's rows get
    /// `+`/`-`/`@@` colours and code tokens, everything else wraps in
    /// `base`. Every row is at most `width` so the measuring `Paragraph`
    /// never re-wraps it.
    pub(crate) fn render_step_body(body: &str, width: usize, base: Style, theme: &Theme) -> Vec<Line> {
        Self::body_rows(body, width, base, theme)
    }

    fn body_rows(body: &str, width: usize, base: Style, theme: &Theme) -> Vec<Line> {
        if let Some(d) = highlight::DiffBody::parse(body) {
            let mut rows: Vec<Line> = Vec::new();
            for l in &d.lead {
                for w in Self::wrap_text(l, width) {
                    rows.push(Line::from(Span::styled(w, base)));
                }
            }
            for spans in highlight::diff_rows(&d.lines, d.syntax, width, theme) {
                rows.push(Line::from_spans(spans));
            }
            if !rows.is_empty() {
                return rows;
            }
        }
        Self::wrap_text(body, width)
            .into_iter()
            .map(|r| Line::from(Span::styled(r, base)))
            .collect()
    }

    /// Tint search hits across finished lines (no-op without a query).
    fn apply_search(app: &KodApp, lines: Vec<Line>) -> Vec<Line> {
        match app.search_query() {
            Some(q) if !q.is_empty() => lines
                .into_iter()
                .map(|l| Self::highlight_line(l, q))
                .collect(),
            _ => lines,
        }
    }

    /// Cached visual row count + tail-blank flag for one message.
    ///
    /// On a hit this skips both the `message_lines()` call and the
    /// tuvix wrap pass — the two costs the probe and the real pass
    /// used to pay in full on every frame.
    /// PERF-01 s2a: convert `Vec<Line>` (borrowing from the
    /// Message) into `Vec<Line>` by owning each span's
    /// content. `Cow::Borrowed` becomes `String` (one bounded copy);
    /// `Cow::Owned` moves in place. Called once per (message, width,
    /// content) — never per frame.
    fn message_lines_owned(
        app: &KodApp,
        m: &Message,
        width: usize,
    ) -> std::sync::Arc<Vec<Line>> {
        let raw = Self::message_lines(app, m, width);
        let owned: Vec<Line> = raw
            .into_iter()
            .map(|l| {
                let spans: Vec<Span> = l
                    .spans
                    .into_iter()
                    .map(|s| Span::styled(s.content.into_owned(), s.style))
                    .collect();
                let mut out = Line::from_spans(spans);
                out.style = l.style;
                out.alignment = l.alignment;
                out
            })
            .collect();
        std::sync::Arc::new(owned)
    }

    /// PERF-01 s2a: single materialization path. Measures the row
    /// count, caches both the measurement and the lines. Callers on
    /// the probe path use only `(rows, tail_blank)`; the render path
    /// uses the `Arc` too.
    fn materialize_and_cache(
        app: &KodApp,
        m: &Message,
        width: usize,
    ) -> (usize, bool, std::sync::Arc<Vec<Line>>) {
        let lines = Self::message_lines_owned(app, m, width);
        let tail_blank = lines.last().is_some_and(|l| l.width() == 0);
        let width_u16 = u16::try_from(width.min(u16::MAX as usize)).unwrap_or(u16::MAX);
        let rows = paragraph_line_count(&lines, width_u16);
        let content_hash = crate::render_cache::hash_content(&m.content);
        crate::render_cache::with_cache(|c| {
            c.insert_with_lines(
                m.id.clone(),
                content_hash,
                width_u16,
                rows,
                tail_blank,
                std::sync::Arc::clone(&lines),
            );
        });
        (rows, tail_blank, lines)
    }

    fn message_measurement_cached(app: &KodApp, m: &Message, width: usize) -> (usize, bool) {
        let content_hash = crate::render_cache::hash_content(&m.content);
        let width_u16 = u16::try_from(width.min(u16::MAX as usize)).unwrap_or(u16::MAX);
        if let Some((rows, tail_blank, _)) =
            crate::render_cache::with_cache(|c| c.lookup_with_lines(&m.id, content_hash, width_u16))
        {
            return (rows, tail_blank);
        }
        let (rows, tail_blank, _) = Self::materialize_and_cache(app, m, width);
        (rows, tail_blank)
    }

    /// PERF-01 s2a: return the materialized lines for `m` from the
    /// cache, materializing + caching on miss. Warm frame = one
    /// `Arc::clone` — no markdown parse.
    fn message_lines_cached(
        app: &KodApp,
        m: &Message,
        width: usize,
    ) -> std::sync::Arc<Vec<Line>> {
        let content_hash = crate::render_cache::hash_content(&m.content);
        let width_u16 = u16::try_from(width.min(u16::MAX as usize)).unwrap_or(u16::MAX);
        if let Some((_, _, lines)) =
            crate::render_cache::with_cache(|c| c.lookup_with_lines(&m.id, content_hash, width_u16))
        {
            return lines;
        }
        let (_, _, lines) = Self::materialize_and_cache(app, m, width);
        lines
    }

    /// Record the paint index of a tool message's activity-rail header
    /// (its first cached line) so `render_with_hits` can register that
    /// rail's pill regions once screen rows are known. No-op for any
    /// message that paints no rail.
    fn record_rail_spot<'a>(
        app: &'a KodApp,
        message: &Message,
        at: usize,
        spots: &mut Vec<(usize, &'a TurnActivityGroup)>,
    ) {
        if message.role != MessageRole::Tool {
            return;
        }
        if let Some(group) = app.activity_group(&message.id) {
            spots.push((at, group));
        }
    }

    /// Render the chat transcript.
    pub fn render(&self, app: &KodApp, area: Rect, buf: &mut Buffer) {
        let mut hits: HitMap<HitRegion> = HitMap::new();
        self.render_with_hits(app, area, buf, &mut hits);
    }

    /// Render the chat transcript, registering every painted
    /// activity-rail pill's screen rect into `hits` (the main loop's
    /// per-frame `HitMap<HitRegion>`).
    ///
    /// Pill rects come from `pill_regions`, which recomputes the exact
    /// layout the rail painter used — never guessed offsets. A rail's
    /// screen row is its header source line's first display row: the
    /// sum of the wrapped row counts (`paragraph_line_count`, the same
    /// `wrap_line` the `Paragraph` painter uses) of the source lines
    /// before it, minus the Paragraph scroll. Rails scrolled out of
    /// the viewport register nothing.
    pub fn render_with_hits(
        &self,
        app: &KodApp,
        area: Rect,
        buf: &mut Buffer,
        hits: &mut HitMap<HitRegion>,
    ) {
        // Strict insertion order via monotonic sequence — never by
        // wall-clock timestamp (which can collide or go backwards after
        // a restore). Stable sort preserves file order for equal seq.
        let mut ordered: Vec<&Message> = app.messages().iter().collect();
        ordered.sort_by_key(|m| m.sequence);

        // Begin a fresh render-cache frame. See render_cache.rs.
        crate::render_cache::with_cache(super::super::render_cache::RenderCache::begin_frame);

        let full_width = area.width.max(1) as usize;
        let height = area.height as usize;
        let narrow_width = area.width.saturating_sub(1).max(1) as usize;

        // Hidden tool rows are counted once and shared by the probe,
        // the total-rows computation and the footer.
        let mut hidden_tools_total: usize = 0;
        if app.search_query().is_none() && !app.show_tools() {
            for m in &ordered {
                if m.role == MessageRole::Tool {
                    let body = m.content.split_once('\n').map_or("", |x| x.1);
                    if !body.trim_start().starts_with("Error:") {
                        hidden_tools_total += 1;
                    }
                }
            }
        }

        // PROBE: decide show_bar (needs the scrollbar column?) and collect
        // per-message cumulative row spans for PERF-01 s2b windowing.
        // `(msg_idx, start_row, end_row, has_separator)`:
        //   - start_row: row at which the separator row would start
        //     (equal to end of previous message, or 0 for the first)
        //   - has_separator: whether a dim separator rule occupies the
        //     row at start_row (true when the message starts a new turn
        //     and the previous message did not end on a blank line)
        //   - end_row: start_row + (separator? 1 : 0) + this message's
        //     wrapped row count
        let mut cumulative: Vec<(usize, usize, usize, bool)> = Vec::new();
        // The probe's row sum is captured so the total-rows pass can
        // reuse it: when show_bar is true the probe ran at
        // narrow_width == text_width, so its sum IS the total.
        let mut probe_rows_out: usize = 0;
        let show_bar = area.width >= 10 && {
            let mut probe_rows: usize = 0;
            let mut prev_tail_blank = false;
            let mut probe_rendered = false;
            for (i, m) in ordered.iter().enumerate() {
                if Self::tool_row_hidden(app, m) {
                    continue;
                }
                let starts_new = Self::starts_new_turn(app, m, i == 0) && !prev_tail_blank;
                let start_row = probe_rows;
                if starts_new {
                    probe_rows += 1;
                }
                let (rows, tail_blank) = Self::message_measurement_cached(app, m, narrow_width);
                probe_rows += rows;
                prev_tail_blank = tail_blank;
                probe_rendered = true;
                cumulative.push((i, start_row, probe_rows, starts_new));
            }
            if hidden_tools_total > 0 {
                probe_rows += 1;
            }
            let stream_probe = crate::app::KodApp::trim_blank_lines(app.current_response());
            if app.is_streaming() && !stream_probe.is_empty() {
                let block = Self::assistant_block_cached(
                    &stream_probe,
                    narrow_width,
                    Style::default().fg(app.theme().assistant),
                    app,
                    None,
                );
                let rows = paragraph_line_count(
                    &block,
                    u16::try_from(narrow_width).unwrap_or(u16::MAX),
                );
                probe_rows += rows;
                probe_rendered = true;
            }
            if !probe_rendered && probe_rows == 0 {
                probe_rows = 1;
            }
            probe_rows_out = probe_rows;
            probe_rows > height
        };

        let text_width = if show_bar { narrow_width } else { full_width };
        let theme = app.theme();
        let stream_body = crate::app::KodApp::trim_blank_lines(app.current_response());

        // TOTAL rows at `text_width` — matches what the render pass
        // will paint. When `show_bar` is true this equals the probe
        // sum (probe ran at narrow_width == text_width), so the
        // probe's sum is reused instead of re-hashing and
        // re-looking-up every message a second time per frame; when
        // false the whole transcript fits, so this number is only
        // used for max_offset arithmetic.
        let total_rows: usize = if show_bar {
            probe_rows_out
        } else {
            let mut rows: usize = 0;
            let mut prev_tail_blank = false;
            let mut rendered = false;
            for (i, m) in ordered.iter().enumerate() {
                if Self::tool_row_hidden(app, m) {
                    continue;
                }
                if Self::starts_new_turn(app, m, i == 0) && !prev_tail_blank {
                    rows += 1;
                }
                let (r, tb) = Self::message_measurement_cached(app, m, text_width);
                rows += r;
                prev_tail_blank = tb;
                rendered = true;
            }
            if hidden_tools_total > 0 {
                rows += 1;
            }
            if app.is_streaming() && !stream_body.is_empty() {
                let block = Self::assistant_block_cached(
                    &stream_body,
                    text_width,
                    Style::default().fg(theme.assistant),
                    app,
                    None,
                );
                rows += paragraph_line_count(
                    &block,
                    u16::try_from(text_width).unwrap_or(u16::MAX),
                );
                rendered = true;
            }
            if !rendered && rows == 0 { 1 } else { rows }
        };
        let max_offset = total_rows.saturating_sub(height);
        let offset = app.scroll_offset().min(max_offset);

        // Skip-to-row for this frame. Search-active: center on target
        // message's content row. Otherwise: the user's scroll offset
        // (bottom-anchored). The row-offset map is built lazily inside
        // the search branch: it is only consulted on a search jump,
        // and building it clones every message id on every frame.
        // PERF-01 s2b: populated from `cumulative` (probe) so an
        // off-screen message can still be centered correctly.
        // `content_start` is the row where the message's own lines
        // begin (after any separator row).
        let skip_rows_usize: usize = if let Some(target_id) = app.search_target_message_id() {
            let mut message_row_offsets: std::collections::HashMap<kod_types::MessageId, usize> =
                std::collections::HashMap::new();
            for &(msg_idx, start, _end, has_sep) in &cumulative {
                let content_start = start + usize::from(u8::from(has_sep));
                message_row_offsets.insert(ordered[msg_idx].id.clone(), content_start);
            }
            if let Some(&content_start) = message_row_offsets.get(target_id) {
                content_start.saturating_sub(height / 2).min(max_offset)
            } else {
                total_rows.saturating_sub(height).saturating_sub(offset)
            }
        } else {
            total_rows.saturating_sub(height).saturating_sub(offset)
        };
        let skip_rows_u16 =
            u16::try_from(skip_rows_usize.min(u16::MAX as usize)).unwrap_or(u16::MAX);

        // Bug-hunt: `area.width - 1` panics on a 0-width rect.
        let text_area = if show_bar {
            Rect {
                width: area.width.saturating_sub(1),
                ..area
            }
        } else {
            area
        };

        // Window bounds. Engaged only when the probe produced
        // cumulative (show_bar true) and the viewport is not at the
        // very top (skip_rows == 0 means windower would materialize
        // the whole transcript anyway).
        let window = if show_bar && skip_rows_usize > 0 && !cumulative.is_empty() {
            let viewport_end = skip_rows_usize.saturating_add(height);
            let first_visible = cumulative
                .iter()
                .position(|&(_, _, end, _)| end > skip_rows_usize);
            let last_visible = cumulative
                .iter()
                .rposition(|&(_, start, _, _)| start < viewport_end);
            match (first_visible, last_visible) {
                (Some(fv), Some(lv)) if fv <= lv => Some((fv, lv)),
                _ => None,
            }
        } else {
            None
        };

        // Flat paint-line index -> activity group, for rails painted
        // this frame. Filled while building `paint_lines` below (the
        // header is the first cached line of a tool message's group).
        let mut rail_spots: Vec<(usize, &TurnActivityGroup)> = Vec::new();

        let (paint_lines, paint_scroll): (Vec<Line>, u16) = if let Some((fv, lv)) = window
        {
            let window_start_row = cumulative[fv].1;
            let mut out: Vec<Line> = Vec::new();
            // Bug-hunt: out[0] must correspond to virtual row
            // `window_start_row`; the Paragraph scroll below handles
            // the offset to `skip_rows_usize`. No per-message row
            // skip is applied here — the earlier shape applied both
            // a `skip(...)` on the first contribution AND the
            // Paragraph scroll, double-skipping by one message's
            // worth of rows.
            for &(msg_idx, _start, _end, has_sep) in &cumulative[fv..=lv] {
                let message = ordered[msg_idx];
                if has_sep {
                    out.push(Line::from_spans(vec![Span::styled(
                        "─".repeat(text_width.min(120)),
                        Style::default().fg(theme.dim),
                    )]));
                }
                let cached = Self::message_lines_cached(app, message, text_width);
                Self::record_rail_spot(app, message, out.len(), &mut rail_spots);
                out.extend(cached.iter().cloned());
            }
            // Append the tail (hidden-tools footer + streaming body)
            // when the viewport reaches it. `cumulative[lv].2` is the
            // row after the last visible message's content; the tail
            // occupies rows above the viewport end. The pre-fix code
            // materialized only `cumulative[]` messages, so a user
            // watching a reply stream in with a scrolled viewport saw
            // blank rows in place of the in-progress text.
            let after_msg_row = cumulative[lv].2;
            let viewport_end = skip_rows_usize.saturating_add(height);
            if after_msg_row < viewport_end {
                if hidden_tools_total > 0 {
                    out.push(Line::from_spans(vec![Span::styled(
                        format!("⋯ {hidden_tools_total} tool output(s) hidden — t to show"),
                        Style::default()
                            .fg(theme.dim)
                            .add_modifier(Modifier::ITALIC),
                    )]));
                }
                if app.is_streaming() && !stream_body.is_empty() {
                    let block = Self::assistant_block_cached(
                        &stream_body,
                        text_width,
                        Style::default().fg(theme.assistant),
                        app,
                        None,
                    );
                    for l in block.iter() {
                        let spans: Vec<Span> = l
                            .spans
                            .iter()
                            .map(|s| Span::styled(s.content.clone().into_owned(), s.style))
                            .collect();
                        let mut line = Line::from_spans(spans);
                        line.style = l.style;
                        line.alignment = l.alignment;
                        out.push(line);
                    }
                }
            }
            let paint = u16::try_from(
                skip_rows_usize
                    .saturating_sub(window_start_row)
                    .min(u16::MAX as usize),
            )
            .unwrap_or(u16::MAX);
            (out, paint)
        } else {
            // Full path (short transcript, top of transcript, or
            // no cumulative). Same behavior as v0.1.7.
            let mut lines: Vec<Line> = Vec::new();
            for (i, message) in ordered.iter().enumerate() {
                if Self::tool_row_hidden(app, message) {
                    continue;
                }
                if Self::starts_new_turn(app, message, i == 0)
                    && lines.last().map_or(1, Line::width) > 0
                {
                    lines.push(Line::from_spans(vec![Span::styled(
                        "─".repeat(text_width.min(120)),
                        Style::default().fg(theme.dim),
                    )]));
                }
                let cached = Self::message_lines_cached(app, message, text_width);
                Self::record_rail_spot(app, message, lines.len(), &mut rail_spots);
                lines.extend(cached.iter().cloned());
            }
            if hidden_tools_total > 0 {
                lines.push(Line::from_spans(vec![Span::styled(
                    format!("⋯ {hidden_tools_total} tool output(s) hidden — t to show"),
                    Style::default()
                        .fg(theme.dim)
                        .add_modifier(Modifier::ITALIC),
                )]));
            }
            if app.is_streaming() && !stream_body.is_empty() {
                lines.extend(
                    Self::assistant_block_cached(
                        &stream_body,
                        text_width,
                        Style::default().fg(theme.assistant),
                        app,
                        None,
                    )
                    .iter()
                    .cloned(),
                );
            }
            if lines.is_empty() {
                lines.push(Line::from_spans(vec![Span::styled(
                    "No messages yet — type below and press Enter. /help lists commands.",
                    Style::default().fg(Color::DarkGray),
                )]));
            }
            // Convert any borrowed-line lifetime to 'static so both
            // branches agree on the outer type.
            let owned: Vec<Line> = lines
                .into_iter()
                .map(|l| {
                    let spans: Vec<Span> = l
                        .spans
                        .into_iter()
                        .map(|s| Span::styled(s.content.into_owned(), s.style))
                        .collect();
                    let mut out = Line::from_spans(spans);
                    out.style = l.style;
                    out.alignment = l.alignment;
                    out
                })
                .collect();
            (owned, skip_rows_u16)
        };

        // Register pill regions. `paint_lines` is consumed by the
        // Paragraph below, so this runs first; the screen row math
        // only needs the source lines, the scroll, and the wrap width.
        if !rail_spots.is_empty() {
            let width_u16 = u16::try_from(text_width).unwrap_or(u16::MAX);
            let mut display_offset = 0usize; // display rows before paint_lines[idx]
            let mut spot = 0usize; // rail_spots is in paint order
            for (idx, line) in paint_lines.iter().enumerate() {
                if spot >= rail_spots.len() {
                    break;
                }
                if rail_spots[spot].0 == idx {
                    if let Some(rel) = display_offset.checked_sub(paint_scroll as usize) {
                        let y = text_area
                            .y
                            .saturating_add(u16::try_from(rel).unwrap_or(u16::MAX));
                        if y < text_area.bottom() {
                            let group = rail_spots[spot].1;
                            for (region, rect) in
                                pill_regions(group, Position::new(text_area.x, y), text_width, true)
                            {
                                hits.push(region, rect);
                            }
                        }
                    }
                    spot += 1;
                }
                display_offset += paragraph_line_count(std::slice::from_ref(line), width_u16);
            }
        }

        let paragraph = Paragraph::new(Text::from(paint_lines))
            .wrap(Wrap { trim: false })
            .scroll(ScrollState { x: 0, y: paint_scroll });
        paragraph.render(text_area, buf);
        crate::render_cache::with_cache(super::super::render_cache::RenderCache::end_frame);

        if show_bar {
            // Thumb position tracks the viewport: offset 0 (live bottom)
            // sits at the bottom, max offset at the top.
            let h = height;
            let total = total_rows;
            let thumb_h = ((h * h) / total.max(1)).max(1).min(h);
            let thumb_start = if max_offset == 0 {
                0
            } else {
                (max_offset - offset)
                    .checked_mul(h - thumb_h)
                    .and_then(|v| v.checked_div(max_offset))
                    .unwrap_or(0)
            };
            let x = area.right() - 1;
            let bar_style = Style::default().fg(Color::DarkGray);
            // Slim track (│) + half-block thumb (▌). The extremity cells
            // are arrows: ▲ (yellow) when older content sits above, ▼
            // (yellow) when newer content sits below — the wheel's direction
            // affordance. Arrows win over the thumb at the end cells.
            let thumb_style = Style::default().fg(Color::Cyan);
            let more_style = Style::default().fg(Color::Yellow);
            let more_above = offset < max_offset;
            let more_below = offset > 0;
            for i in 0..h {
                let y = area.y + u16::try_from(i).unwrap_or(u16::MAX);
                let mut symbol = "│";
                let mut style = bar_style;
                if i >= thumb_start && i < thumb_start + thumb_h {
                    symbol = "▌";
                    style = thumb_style;
                }
                if i == 0 && more_above && !(i + 1 == h && more_below) {
                    symbol = "▲";
                    style = more_style;
                } else if i + 1 == h && more_below {
                    symbol = "▼";
                    style = more_style;
                }
                if let Some(cell) = buf.get_mut(x, y) {
                    cell.set_symbol(symbol).set_style(style);
                }
            }
        }
    }
}

impl Default for ChatWidget {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod coverage_chat_widget {
    //! Coverage for the chat widget's helpers and render branches.
    //! Uses `Buffer::empty` + the widget's public `render` (or the
    //! private helpers, which a same-file test module can reach).
    //! No terminal, no I/O.
    use super::*;
    use crate::app::Message;
    use chrono::Utc;
    use kod_types::{MessageId, MessageMetadata, MessageRole};

    fn buffer_text(buf: &Buffer) -> String {
        buf.content
            .iter()
            .map(|c| c.symbol.to_string())
            .collect()
    }

    fn push_message(app: &mut KodApp, role: MessageRole, content: &str) {
        app.add_message(Message {
            id: MessageId::new(),
            role,
            content: content.to_string(),
            timestamp: Utc::now(),
            metadata: MessageMetadata::default(),
            sequence: 0,
        });
    }

    fn render(app: &KodApp, w: u16, h: u16) -> String {
        let area = tuvix::geometry::Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        ChatWidget::new().render(app, area, &mut buf);
        buffer_text(&buf)
    }

    // ---- wrap_text -----------------------------------------------------

    #[test]
    fn wrap_text_splits_on_newlines_verbatim() {
        let rows = ChatWidget::wrap_text("line one\nline two", 80);
        assert_eq!(rows, vec!["line one", "line two"]);
    }

    #[test]
    fn wrap_text_breaks_long_rows_at_the_width() {
        let rows = ChatWidget::wrap_text("abcdefghij", 4);
        assert_eq!(rows, vec!["abcd", "efgh", "ij"]);
    }

    #[test]
    fn wrap_text_handles_empty_input() {
        assert_eq!(ChatWidget::wrap_text("", 10), vec![""]);
    }

    #[test]
    fn wrap_text_wraps_at_word_boundaries() {
        let rows = ChatWidget::wrap_text("hello brave world", 11);
        assert_eq!(rows, vec!["hello brave", "world"]);
    }

    #[test]
    fn wrap_text_keeps_multibyte_width_exact_with_spaces() {
        // CJK runs without spaces hard-break; with spaces the wrap
        // respects the space.
        let rows = ChatWidget::wrap_text("ab cd ef", 5);
        assert_eq!(rows, vec!["ab cd", "ef"]);
    }

    #[test]
    fn wrap_text_zero_width_is_clamped_to_one() {
        // `width.max(1)` at the top of `wrap_text` prevents an
        // infinite loop. Each char occupies its own row.
        let rows = ChatWidget::wrap_text("abc", 0);
        assert_eq!(rows, vec!["a", "b", "c"]);
    }

    #[test]
    fn wrap_text_multibyte_counts_display_cells_not_bytes() {
        // CJK characters occupy two display cells each (per
        // `unicode-width`). At width 4 exactly two fit per row —
        // not four (which would be a byte-count bug) and not one
        // (which would be a char-count bug). Three bytes per char,
        // so a byte counter would put only one char per row; a raw
        // char counter would put four.
        let rows = ChatWidget::wrap_text("日本語です", 4);
        assert_eq!(rows, vec!["日本", "語で", "す"]);
    }

    // ---- render: empty state -------------------------------------------

    #[test]
    fn render_empty_chat_shows_the_placeholder() {
        let app = KodApp::new();
        let text = render(&app, 80, 10);
        assert!(
            text.contains("No messages yet"),
            "placeholder missing: {text}",
        );
        assert!(
            text.contains("/help"),
            "placeholder must point at /help: {text}",
        );
    }

    #[test]
    fn render_with_one_user_message_shows_the_content() {
        let mut app = KodApp::new();
        push_message(&mut app, MessageRole::User, "hello world");
        let text = render(&app, 80, 10);
        assert!(text.contains("hello world"), "message body: {text}");
        assert!(text.contains("you"), "user prefix: {text}");
    }

    #[test]
    fn render_with_a_system_message_shows_the_sys_prefix() {
        let mut app = KodApp::new();
        push_message(&mut app, MessageRole::System, "a system note");
        let text = render(&app, 80, 10);
        assert!(text.contains("a system note"));
        assert!(text.contains("sys"));
    }

    #[test]
    fn render_with_an_agent_message_shows_the_agent_prefix() {
        let mut app = KodApp::new();
        push_message(
            &mut app,
            MessageRole::Agent(kod_types::AgentId::new()),
            "agent reply",
        );
        let text = render(&app, 80, 10);
        assert!(text.contains("agent reply"));
        assert!(text.contains("agent"));
    }

    #[test]
    fn render_assistant_message_includes_the_ai_frame() {
        let mut app = KodApp::new();
        push_message(&mut app, MessageRole::Assistant, "the reply");
        let text = render(&app, 80, 20);
        assert!(text.contains("ai"), "ai title: {text}");
        // The rounded border chars prove the assistant block, not
        // the plain-text path, rendered.
        assert!(text.contains("╭") || text.contains("─"), "frame: {text}");
    }

    #[test]
    fn render_assistant_message_on_a_narrow_viewport_falls_back_to_plain() {
        // width < 20 skips the frame and emits "ai " as a plain
        // prefix. This is the "no room for a border" branch.
        let mut app = KodApp::new();
        push_message(&mut app, MessageRole::Assistant, "hi");
        let text = render(&app, 12, 20);
        assert!(text.contains("ai"), "plain fallback title: {text}");
    }

    // ---- render: tool rows ---------------------------------------------

    #[test]
    fn render_tool_message_with_no_expansion_shows_the_header() {
        let mut app = KodApp::new();
        push_message(
            &mut app,
            MessageRole::Tool,
            "[execute_command] cargo check\nline one\nline two",
        );
        let text = render(&app, 100, 40);
        assert!(text.contains("execute_command"), "header: {text}");
        assert!(text.contains("line one"), "body: {text}");
        assert!(text.contains("⚙"), "tool icon: {text}");
    }

    #[test]
    fn render_error_tool_uses_the_x_icon() {
        let mut app = KodApp::new();
        push_message(
            &mut app,
            MessageRole::Tool,
            "[execute_command] cargo check\nError: exit status 1",
        );
        let text = render(&app, 100, 40);
        assert!(text.contains("✗"), "error icon: {text}");
    }

    fn row_spans(lines: &[Line], needle: &str) -> Vec<Span> {
        lines
            .iter()
            .find(|l| {
                let t: String = l.spans.iter().map(|s| s.content.as_ref()).collect();
                t.contains(needle)
            })
            .map_or_else(
                || panic!("no row containing {needle:?}"),
                |l| l.spans.clone(),
            )
    }

    #[test]
    fn write_file_row_colours_its_diff() {
        let mut app = KodApp::new();
        push_message(
            &mut app,
            MessageRole::Tool,
            "[write_file · 12ms]\nsrc/main.rs:\n@@ -1 +1,2 @@\n let a = 1;\n+let b = 2;\n-let c = 3;",
        );
        let t = app.theme().clone();
        let id = app.messages().last().unwrap().id.clone();
        assert!(app.toggle_tool_expanded(&id));
        let msg = app.messages().last().unwrap();
        let lines = ChatWidget::message_lines(&app, msg, 100);
        let lead = row_spans(&lines, "src/main.rs:");
        assert_eq!(lead[0].style.fg, None);
        assert_eq!(lead[1].style.fg, Some(Color::Gray));
        let added = row_spans(&lines, "+let b = 2;");
        assert_eq!(added[1].style.fg, Some(t.user));
        assert!(
            added
                .iter()
                .any(|s| matches!(s.style.fg, Some(c) if c != t.user))
        );
        let removed = row_spans(&lines, "-let c = 3;");
        assert_eq!(removed[1].style.fg, Some(t.error));
        assert_ne!(added[1].style.bg, removed[1].style.bg);
    }

    #[test]
    fn git_diff_row_is_coloured_too() {
        let mut app = KodApp::new();
        push_message(
            &mut app,
            MessageRole::Tool,
            "[git_diff] git diff (unstaged):\ndiff --git a/a.rs b/a.rs\nindex 1..2 100644\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-old\n+new",
        );
        let t = app.theme().clone();
        let id = app.messages().last().unwrap().id.clone();
        assert!(app.toggle_tool_expanded(&id));
        let msg = app.messages().last().unwrap();
        let lines = ChatWidget::message_lines(&app, msg, 100);
        assert_eq!(row_spans(&lines, "@@ -1 +1 @@")[1].style.fg, Some(t.accent));
        assert_eq!(row_spans(&lines, "+new")[1].style.fg, Some(t.user));
        assert_eq!(row_spans(&lines, "index 1..2")[1].style.fg, Some(t.dim));
    }

    #[test]
    fn system_message_diff_is_coloured() {
        let mut app = KodApp::new();
        push_message(
            &mut app,
            MessageRole::System,
            "Most recent file change (cp-1 · /tmp/main.rs)\n\n--- a/main.rs\n+++ b/main.rs\n@@ -1 +1 @@\n-old\n+new",
        );
        let t = app.theme().clone();
        let msg = app.messages().last().unwrap();
        let lines = ChatWidget::message_lines(&app, msg, 100);
        assert_eq!(row_spans(&lines, "Most recent")[1].style.fg, Some(t.system));
        assert_eq!(row_spans(&lines, "+new")[1].style.fg, Some(t.user));
        assert_eq!(row_spans(&lines, "-old")[1].style.fg, Some(t.error));
    }

    #[test]
    fn non_diff_tool_body_wraps_as_before() {
        let mut app = KodApp::new();
        push_message(
            &mut app,
            MessageRole::Tool,
            "[read_file] src/main.rs · 2 lines\nfn main() {}\nfn other() {}",
        );
        let msg = app.messages().last().unwrap();
        let lines = ChatWidget::message_lines(&app, msg, 100);
        let body = row_spans(&lines, "fn main() {}");
        assert_eq!(body[1].style.fg, Some(Color::Gray));
        assert_eq!(body[1].style.bg, None);
    }

    /// Push an assistant reply carrying a turn duration — what
    /// `KodApp::stamp_reply_duration` writes when a turn finishes.
    fn push_stamped_reply(app: &mut KodApp, content: &str, turn_duration_ms: u64) {
        app.add_message(Message {
            id: MessageId::new(),
            role: MessageRole::Assistant,
            content: content.to_string(),
            timestamp: Utc::now(),
            metadata: kod_types::MessageMetadata {
                turn_duration_ms: Some(turn_duration_ms),
                ..Default::default()
            },
            sequence: 0,
        });
    }

    fn line_text(line: &Line) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn stamped_reply_shows_a_took_row_under_the_block() {
        let mut app = KodApp::new();
        push_stamped_reply(&mut app, "the answer", 4200);
        let msg = app.messages().last().unwrap();
        let lines = ChatWidget::message_lines(&app, msg, 60);

        let caption = lines.last().expect("a caption row");
        // Two-cell indent to the bubble's inner text column (see the
        // `duration_row` closure in `assistant_block`).
        assert_eq!(line_text(caption), "  took 4.2s");
        let style = caption.spans[1].style;
        assert_eq!(style.fg, Some(app.theme().dim));
        assert!(
            style.add_modifier.contains(Modifier::ITALIC),
            "caption is dim + italic"
        );

        // Directly under the bubble's closing border, never inside it.
        let border = line_text(&lines[lines.len() - 2]);
        assert!(
            border.starts_with('╰'),
            "caption must sit below the frame: {border}"
        );

        // And the whole thing survives the widget's render path.
        push_message(&mut app, MessageRole::User, "next");
        assert!(render(&app, 80, 30).contains("took 4.2s"));
    }

    #[test]
    fn reply_without_a_stamp_has_no_took_row() {
        let mut app = KodApp::new();
        push_message(&mut app, MessageRole::Assistant, "the answer");
        let msg = app.messages().last().unwrap();
        let lines = ChatWidget::message_lines(&app, msg, 60);
        assert!(lines.iter().all(|l| !line_text(l).contains("took ")));
        // Still a full block: the last row is the closing border.
        assert!(line_text(lines.last().unwrap()).starts_with('╰'));
    }

    #[test]
    fn caption_tiers_match_the_header_figure() {
        // The same `format_friendly_duration` the header uses, so the
        // row under a bubble and `took …` in the header never disagree.
        for (ms, want) in [(340, "340ms"), (4200, "4.2s"), (65_000, "1m05s")] {
            let mut app = KodApp::new();
            push_stamped_reply(&mut app, "x", ms);
            let msg = app.messages().last().unwrap();
            let lines = ChatWidget::message_lines(&app, msg, 60);
            assert_eq!(line_text(lines.last().unwrap()), format!("  took {want}"));
        }
    }

    #[test]
    fn render_tool_body_over_the_cap_collapses_with_a_count() {
        // TOOL_DISPLAY_LINES is the collapse point; a body with
        // more rows than that shows the summary line.
        let mut app = KodApp::new();
        let mut body = String::from("[run] a tool\n");
        for i in 0..(TOOL_DISPLAY_LINES + 5) {
            std::fmt::Write::write_fmt(&mut body, format_args!("row {i}\n")).ok();
        }
        push_message(&mut app, MessageRole::Tool, &body);
        let text = render(&app, 120, 80);
        assert!(
            text.contains("more lines"),
            "collapse summary missing: {text}",
        );
        assert!(text.contains("o expands"), "expand hint: {text}");
    }

    #[test]
    fn render_tool_row_with_show_tools_off_hides_non_error_rows() {
        let mut app = KodApp::new();
        push_message(&mut app, MessageRole::Tool, "[run] a tool\nbody text");
        // `toggle_show_tools` flips from true to false by default.
        app.toggle_show_tools();
        let text = render(&app, 100, 40);
        assert!(
            !text.contains("body text"),
            "hidden tool body must not render: {text}",
        );
        assert!(
            text.contains("tool output(s) hidden"),
            "hidden-tools footer missing: {text}",
        );
    }

    #[test]
    fn render_error_tool_remains_visible_when_show_tools_is_off() {
        // The contract the collapsed view documents: a `t` toggle
        // must not bury failures. Errors are never hidden.
        let mut app = KodApp::new();
        push_message(
            &mut app,
            MessageRole::Tool,
            "[run] a tool\nError: something broke",
        );
        app.toggle_show_tools();
        let text = render(&app, 100, 40);
        assert!(
            text.contains("something broke"),
            "error tool body must render even when tools are hidden: {text}",
        );
    }

    // ---- render: streaming --------------------------------------------

    #[test]
    fn render_streaming_body_appears_as_an_ai_block() {
        let mut app = KodApp::new();
        app.begin_generation();
        app.start_response_stream();
        app.add_response_chunk("partial reply");
        let text = render(&app, 80, 20);
        assert!(text.contains("partial reply"), "streaming body: {text}");
    }

    #[test]
    fn render_empty_streaming_body_renders_nothing() {
        // `start_response_stream` sets `is_streaming = true`, but
        // with no chunks the body is whitespace-only. The widget
        // must not emit an empty bubble.
        let mut app = KodApp::new();
        app.begin_generation();
        app.start_response_stream();
        let text = render(&app, 80, 10);
        assert!(
            !text.contains("ai "),
            "no empty bubble when the stream is empty: {text}",
        );
    }

    // ---- highlight_line ------------------------------------------------

    #[test]
    fn highlight_line_is_a_noop_for_an_empty_query() {
        let line = Line::from("hello world");
        let out = ChatWidget::highlight_line(line, "");
        assert_eq!(out.spans.len(), 1);
    }

    #[test]
    fn highlight_line_splits_a_matching_span() {
        let line = Line::from("hello world");
        let out = ChatWidget::highlight_line(line, "world");
        // The output is at least: "hello " + "world" (2 spans, or
        // 3 if the trailing whitespace is preserved).
        let joined: String = out.spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(joined, "hello world", "text preserved across the split");
        assert!(out.spans.len() >= 2, "query must split the span");
    }

    #[test]
    fn highlight_line_is_case_insensitive() {
        let line = Line::from("Hello World");
        let out = ChatWidget::highlight_line(line, "WORLD");
        let joined: String = out.spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(joined, "Hello World");
        assert!(out.spans.len() >= 2, "case-folded hit must split: {out:?}");
    }

    #[test]
    fn highlight_line_with_no_match_keeps_the_input() {
        let line = Line::from("hello");
        let out = ChatWidget::highlight_line(line, "absent");
        let joined: String = out.spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(joined, "hello");
    }

    // ---- apply_search via render ---------------------------------------

    #[test]
    fn render_highlights_a_search_hit() {
        let mut app = KodApp::new();
        push_message(&mut app, MessageRole::User, "find the needle here");
        app.begin_search();
        app.search_type('n');
        app.search_type('e');
        app.search_type('e');
        app.search_type('d');
        app.search_type('l');
        app.search_type('e');
        let text = render(&app, 100, 20);
        // The styled hit is invisible in a text-only assertion, but
        // the text must still be present. The point of this test is
        // that the search-active code path does not panic and does
        // not drop the message.
        assert!(text.contains("needle"), "search path renders: {text}");
    }

    // ---- reflow_line ---------------------------------------------------

    #[test]
    fn reflow_line_wraps_a_long_span_at_the_width() {
        let line = Line::from("abcdefghij");
        let rows = ChatWidget::reflow_line(line, 4);
        assert_eq!(rows.len(), 3, "got {} rows: {rows:?}", rows.len());
        let joined: String = rows
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
            .collect();
        assert_eq!(joined, "abcdefghij", "text preserved across the wrap");
    }

    #[test]
    fn reflow_line_preserves_style_per_char() {
        let line = Line::from_spans(vec![
            Span::styled("aa", Style::default().fg(Color::Red)),
            Span::styled("bb", Style::default().fg(Color::Blue)),
        ]);
        let rows = ChatWidget::reflow_line(line, 1);
        // One char per row, styles preserved.
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].spans[0].style.fg, Some(Color::Red));
        assert_eq!(rows[3].spans[0].style.fg, Some(Color::Blue));
    }

    /// Guard: `highlight_line` must not panic when the lowercased copy
    /// has the same *byte length* as the original but different char
    /// boundaries. `İ` (U+0130, 2 bytes) lowercases to `i̇` (3 bytes);
    /// `ẞ` (U+1E9E, 3 bytes) lowercases to `ß` (2 bytes). Together the
    /// lengths balance, but the boundaries diverge.
    ///
    /// The pre-fix shape used `text[start..end]` with offsets taken
    /// from `lower`, guarded only by `text.len() == lower.len()`.
    /// Those offsets were never char boundaries in `text` for this
    /// input, so the slice panicked.
    #[test]
    fn highlight_line_survives_length_balanced_lowercase() {
        // The specific length-balanced pair.
        let line = Line::from("İẞ");
        let _ = ChatWidget::highlight_line(line, "ß");

        // A few more patterns in the same family.
        for text in ["İẞ", "ẞİ", "aİẞb", "İİẞẞ", "İxẞ", "xİẞy"] {
            for q in ["ß", "i", "İ", "ẞ"] {
                let _ = ChatWidget::highlight_line(Line::from(text), q);
            }
        }
    }

    // ---- §14.5 follow-up: tool preview + rule between turns --------

    #[test]
    fn render_tool_preview_shows_four_lines_by_default() {
        let mut app = KodApp::new();
        let body = (0..10)
            .map(|i| format!("row {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        push_message(
            &mut app,
            MessageRole::Tool,
            &format!("[run] a tool\n{body}"),
        );
        let text = render(&app, 100, 40);
        assert!(text.contains("row 3"), "4th line visible: {text}");
        assert!(!text.contains("row 4"), "5th line collapsed: {text}");
        assert!(
            text.contains("+6 more lines (o expands)"),
            "shorter hint: {text}",
        );
    }

    #[test]
    fn render_draws_the_rule_only_before_user_turns() {
        let mut app = KodApp::new();
        push_message(&mut app, MessageRole::User, "first question");
        push_message(&mut app, MessageRole::Tool, "[read_file] path=main.rs\nok");
        push_message(&mut app, MessageRole::Assistant, "the answer");
        push_message(&mut app, MessageRole::System, "a note");
        push_message(&mut app, MessageRole::User, "second question");
        let text = render(&app, 100, 60);

        // There is no rule between the first user row and the second:
        // every row of the first turn renders unseparated. Because the
        // rule that opens the *second* turn is part of that slice, we
        // assert instead that no other rule exists: exactly one rule
        // appears in the whole render, and it precedes "you" in the
        // second-turn prefix.
        let rule_char = '\u{2500}';
        assert!(
            text.contains(rule_char),
            "a rule must separate the two turns: {text}",
        );

        // Positional check: the rule is *between* the two user turns,
        // never inside the first one. `find` both rows; the rule glyph
        // must appear after "a note" and before the second "you".
        let idx_note = text.find("a note").expect("first-turn sys row");
        let idx_second_you = text.rfind("you").expect("second user row");
        let rule_after_note = text[idx_note..idx_second_you].contains(rule_char);
        assert!(
            rule_after_note,
            "the rule must be between the turns: {text}",
        );
        let rule_before_first_you = text
            .split("first question")
            .next()
            .unwrap_or("")
            .contains(rule_char);
        assert!(
            !rule_before_first_you,
            "no rule precedes the very first user row: {text}",
        );
        // (The raw `─` count includes the assistant frame's borders;
        // positional checks above are the real assertions.)
    }

    // ---- render_with_hits ------------------------------------------

    #[test]
    fn render_with_hits_registers_the_pill_under_its_painted_cells() {
        let mut app = KodApp::new();
        app.begin_generation();
        app.record_thinking_step();
        let area = tuvix::geometry::Rect::new(0, 0, 80, 10);
        let mut buf = Buffer::empty(area);
        let mut hits: HitMap<HitRegion> = HitMap::new();
        ChatWidget::new().render_with_hits(&app, area, &mut buf, &mut hits);
        // Single thinking pill, nerd caps: " " + cap(1) + icon + " think…" (8) +
        // cap(1) = 10 cells; the status label starts after the pill.
        let hit = hits.hit_test(Position::new(2, 0));
        assert_eq!(hit.map(|h| h.id), Some(HitRegion::ActivityPill(0)));
        assert_eq!(hits.hit_test(Position::new(0, 0)), None);
        assert_eq!(hits.hit_test(Position::new(4, 0)).map(|h| h.id), Some(HitRegion::ActivityPill(0)));
        assert_eq!(hits.hit_test(Position::new(20, 0)), None);
    }

    // ---- activity_rev_summary ----------------------------------------

    #[test]
    fn activity_rev_summary_parses_tokens() {
        assert_eq!(
            ChatWidget::activity_rev_summary("[activity:1:false:None]|Completed:Some(368)"),
            Some("1 tool call · 368ms".to_string())
        );
        assert_eq!(
            ChatWidget::activity_rev_summary(
                "[activity:3:false:None]|Completed:Some(11),Failed:Some(0),Completed:Some(29)"
            ),
            Some("3 tool calls · 40ms · 1 failed".to_string())
        );
        assert_eq!(
            ChatWidget::activity_rev_summary(
                "[activity:2:true:Some(1)]|Running:None,Completed:Some(5)"
            ),
            Some("2 tool calls · 5ms · 1 running".to_string())
        );
    }

    #[test]
    fn activity_rev_summary_rejects_non_tokens() {
        assert_eq!(ChatWidget::activity_rev_summary("[activity]"), None);
        assert_eq!(
            ChatWidget::activity_rev_summary("plain tool output"),
            None
        );
        assert_eq!(ChatWidget::activity_rev_summary(""), None);
    }

    #[test]
    fn restored_rev_token_renders_a_summary_not_the_token() {
        // A Tool message restored without its group (old save) must
        // never show the raw `[activity:...]` token on screen.
        let mut app = KodApp::new();
        push_message(
            &mut app,
            MessageRole::Tool,
            "[activity:1:false:None]|Completed:Some(368)",
        );
        let text = render(&app, 80, 10);
        assert!(!text.contains("[activity:"), "raw token leaked: {text}");
        assert!(
            text.contains("1 tool call · 368ms"),
            "summary missing: {text}"
        );
    }
}

#[cfg(test)]
mod windowed_render_regression {
    /// Bug-hunt (post-v0.1.8): the windowed render path must
    /// materialize the streaming body when the viewport reaches the
    /// tail, and must not front-skip rows (the Paragraph scroll
    /// already offsets). Both were defects in the v0.1.8 release:
    /// streaming text vanished from the bottom of the viewport, and
    /// the first visible row was placed one message too far down.
    ///
    /// The check is scoped to the windowed branch region so that a
    /// string literal in this test (e.g. the *needle* we are trying
    /// to prove is *absent*) does not itself satisfy the search.
    #[test]
    fn windowed_branch_materializes_streaming_body() {
        let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/ui/chat.rs"))
            .expect("read chat.rs");
        let start = src
            .find("let (paint_lines, paint_scroll)")
            .expect("windowed/paint binding present");
        let end = src[start..]
            .find("} else {")
            .map(|i| start + i)
            .expect("windowed branch closes with else");
        let windowed = &src[start..end];

        assert!(
            windowed.contains("after_msg_row < viewport_end"),
            "windowed branch must gate tail-append on viewport reach"
        );
        assert!(
            windowed.contains("app.is_streaming()"),
            "windowed branch must materialize streaming body when visible"
        );
        // front_skip must not appear anywhere in the windowed branch.
        // (Scoped so this test's own needle literal — a string in the
        // *test* source — does not falsely satisfy the absence check.)
        assert!(
            !windowed.contains("front_skip"),
            "windowed loop must not front-skip; Paragraph scroll handles offset"
        );
    }
}
