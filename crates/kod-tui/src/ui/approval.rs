//! Approval dialog overlay: the write-approval prompt.
//!
//! Rendered as a centered modal on top of the chat when the engine has
//! paused one or more `write_file` / `patch_file` / `execute_command`
//! calls awaiting a yes/no. The items of a round are shown one at a
//! time with `n of N` in the title, and a compact list at the top so
//! the user knows how many decisions are left.
//!
//! A batch of one item renders exactly like the pre-batch single-item
//! modal: same layout, same diff preview, same key legend. The batch
//! machinery is only visible when there is more than one decision to
//! make.

use crate::app::KodApp;
use tuvix::buffer::Buffer;
use tuvix::geometry::Rect;
use tuvix::style::{Modifier, Style};
use tuvix::text::{Line, Span};
use tuvix::widget::Widget;
use tuvix::{Block, Borders, Clear, Paragraph};

/// Lines of the diff shown in the dialog. Beyond this, a
/// `… and N more lines` summary is printed — the user can approve,
/// deny, or inspect the full file after the fact via the tool row.
const MAX_DIFF_LINES: usize = 40;

/// Items listed in the header of a multi-item batch before the list is
/// truncated. A batch of more than a handful of writes is rare, and
/// the current item is always shown in full below.
const MAX_LISTED_ITEMS: usize = 6;

/// The approval-prompt widget.
pub struct ApprovalWidget;

impl ApprovalWidget {
    /// Build the approval widget.
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// Render the approval prompt.
    pub fn render(&self, app: &KodApp, area: Rect, buf: &mut Buffer) {
        let Some(batch) = app.pending_batch() else {
            return;
        };
        let Some(current) = batch.current_item() else {
            // The batch is exhausted but not yet cleared (a race
            // between decision dispatch and state cleanup). Render
            // nothing rather than a stale dialog.
            return;
        };
        let theme = app.theme();
        let title_style = Style::default()
            .fg(theme.warning)
            .add_modifier(Modifier::BOLD);
        let label_style = Style::default().fg(theme.accent);
        let diff_add_style = Style::default().fg(theme.user);
        let diff_del_style = Style::default().fg(theme.error);
        let diff_ctx_style = Style::default().fg(theme.foreground);
        let dim_style = Style::default().fg(theme.dim);

        // Popup geometry is decided up front so every content line can be
        // truncated to the inner width *before* it is pushed: an over-long
        // line would otherwise spill past the popup's right edge and push
        // the key legend below the popup bottom. Truncating first keeps
        // `lines.len()` equal to the visual height.
        let body_w = 84u16.min(area.width).max(20);
        let inner_w = body_w.saturating_sub(2) as usize; // 2 border cells

        let mut lines: Vec<Line> = Vec::new();

        // When the batch has more than one item, list them all at the
        // top so the user knows what is coming. The current item is
        // marked with `▸`.
        let total = batch.items.len();
        if total > 1 {
            for (i, item) in batch.items.iter().take(MAX_LISTED_ITEMS).enumerate() {
                let marker = if i == batch.current { "▸" } else { " " };
                let style = if i == batch.current {
                    Style::default()
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD)
                } else {
                    dim_style
                };
                lines.push(Line::from_spans(vec![
                    Span::styled(format!(" {marker} {:>2}. ", i + 1), style),
                    Span::styled(item.tool_name.clone(), style),
                    Span::styled(format!("  ({})", truncate(&item.summary, 40)), dim_style),
                ]));
            }
            if total > MAX_LISTED_ITEMS {
                lines.push(Line::from(Span::styled(
                    format!("    … and {} more", total - MAX_LISTED_ITEMS),
                    dim_style,
                )));
            }
            lines.push(Line::from(""));
        }

        lines.push(Line::from_spans(vec![
            Span::styled("tool:    ", label_style),
            Span::styled(
                truncate_width(&current.tool_name, inner_w.saturating_sub(9)),
                Style::default(),
            ),
        ]));
        lines.push(Line::from_spans(vec![
            Span::styled("summary: ", label_style),
            Span::styled(
                truncate_width(&current.summary, inner_w.saturating_sub(9)),
                Style::default(),
            ),
        ]));
        lines.push(Line::from(""));

        if let Some(diff) = &current.diff {
            let total_lines = diff.lines().count();
            let mut shown = 0usize;
            for l in diff.lines() {
                if shown >= MAX_DIFF_LINES {
                    break;
                }
                let style = if l.starts_with('+') {
                    diff_add_style
                } else if l.starts_with('-') {
                    diff_del_style
                } else {
                    diff_ctx_style
                };
                lines.push(Line::from_spans(vec![Span::styled(
                    truncate_width(l, inner_w),
                    style,
                )]));
                shown += 1;
            }
            if total_lines > shown {
                lines.push(Line::from_spans(vec![Span::styled(
                    format!("… and {} more line(s)", total_lines - shown),
                    Style::default()
                        .fg(theme.dim)
                        .add_modifier(Modifier::ITALIC),
                )]));
            }
        } else {
            lines.push(Line::from_spans(vec![Span::styled(
                "(no diff — the file does not exist yet, or the change is not text)",
                dim_style,
            )]));
        }

        lines.push(Line::from(""));
        if total > 1 {
            lines.push(Line::from_spans(vec![
                Span::styled("y", label_style.add_modifier(Modifier::BOLD)),
                Span::styled(" approve  ", Style::default()),
                Span::styled("n", label_style.add_modifier(Modifier::BOLD)),
                Span::styled(" deny  ", Style::default()),
                Span::styled("a", label_style.add_modifier(Modifier::BOLD)),
                Span::styled(" never  ", Style::default()),
                Span::styled("l", label_style.add_modifier(Modifier::BOLD)),
                Span::styled(" learn  ", Style::default()),
                Span::styled("e", label_style.add_modifier(Modifier::BOLD)),
                Span::styled(" edit  ", Style::default()),
                Span::styled("h", label_style.add_modifier(Modifier::BOLD)),
                Span::styled(" hunks  ", Style::default()),
                Span::styled("↑/↓", label_style.add_modifier(Modifier::BOLD)),
                Span::styled(" nav  ", Style::default()),
                Span::styled("Esc", label_style.add_modifier(Modifier::BOLD)),
                Span::styled(" deny all", Style::default()),
            ]));
        } else {
            lines.push(Line::from_spans(vec![
                Span::styled("y", label_style.add_modifier(Modifier::BOLD)),
                Span::styled(" approve   ", Style::default()),
                Span::styled("n / Esc", label_style.add_modifier(Modifier::BOLD)),
                Span::styled(" deny   ", Style::default()),
                Span::styled("a", label_style.add_modifier(Modifier::BOLD)),
                Span::styled(" never (session)   ", Style::default()),
                Span::styled("l", label_style.add_modifier(Modifier::BOLD)),
                Span::styled(" learn   ", Style::default()),
                Span::styled("e", label_style.add_modifier(Modifier::BOLD)),
                Span::styled(" edit  ", Style::default()),
                Span::styled("h", label_style.add_modifier(Modifier::BOLD)),
                Span::styled(" hunks", Style::default()),
            ]));
        }

        let title_text = if total > 1 {
            format!(" approval required ({} of {}) ", batch.current + 1, total)
        } else {
            " approval required ".to_string()
        };

        let body_h = u16::try_from(lines.len())
            .unwrap_or(u16::MAX)
            .saturating_add(2)
            .min(area.height);
        let x = area.x + area.width.saturating_sub(body_w) / 2;
        let y = area.y + area.height.saturating_sub(body_h) / 2;
        let popup = Rect::new(x, y, body_w, body_h);

        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.warning))
            .title(Span::styled(title_text, title_style));

        Widget::render(Clear, popup, buf);
        // Tuvix `Paragraph` has no `.block()`: paint the block first,
        // then the paragraph into the block's inner area. The inner
        // rect is computed before the block is moved into `render`.
        let inner = block.inner(popup);
        block.render(popup, buf);
        Paragraph::new(lines).render(inner, buf);
    }
}

impl Default for ApprovalWidget {
    fn default() -> Self {
        Self::new()
    }
}

/// Truncate to `max` display cells (not chars), appending `…` when cut.
/// Wide CJK cells count as 2, so the result never overflows the popup.
fn truncate_width(s: &str, max: usize) -> String {
    // `Span::width()` is `u16` in tuvix (it was `usize` before),
    // and `Span::raw` only takes `'static` borrows or owned strings —
    // a runtime `&str` goes through `Span::shared`.
    if usize::from(Span::shared(s, Style::default()).width()) <= max {
        return s.to_string();
    }
    let mut acc = String::new();
    let mut w = 0usize;
    for ch in s.chars() {
        let cw = usize::from(Span::raw(ch.to_string()).width().max(1));
        if w + cw > max.saturating_sub(1) {
            break;
        }
        acc.push(ch);
        w += cw;
    }
    acc.push('…');
    acc
}

/// Truncate to `max` chars, appending `…` when cut.
fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod popup_height_tests {
    /// A popup body with more lines than `u16::MAX` must clamp to
    /// `area.height` (the `.min()` intent), not wrap to a tiny value.
    /// Pre-fix `lines.len() as u16` truncated: `200_000 as u16` is
    /// 34464, so `+ 2` then `.min(area.height)` returned 34466, not
    /// `area.height`. On any terminal smaller than 34466 the popup
    /// rendered off-screen.
    #[test]
    fn popup_height_saturates_instead_of_wrapping() {
        let area_height = 40u16;
        // Small bodies: h = n + 2, not clamped by area_height.
        assert_eq!(
            u16::try_from(5)
                .unwrap_or(u16::MAX)
                .saturating_add(2)
                .min(area_height),
            7
        );
        // Bodies larger than area_height: h must equal area_height.
        // The pre-fix `n as u16` truncated in the 65534..=131070
        // window, so the clamp never fired.
        for n in [41usize, 65533, 65534, 65535, 65536, 100_000, usize::MAX] {
            let h = u16::try_from(n)
                .unwrap_or(u16::MAX)
                .saturating_add(2)
                .min(area_height);
            assert_eq!(h, area_height, "n={n} produced h={h}");
        }
    }
}
