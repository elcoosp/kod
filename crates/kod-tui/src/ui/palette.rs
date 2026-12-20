//! Command palette overlay (Ctrl+K).
//!
//! A floating list of every slash command plus a small set of
//! key-only actions. Typing filters; Up/Down move; Enter accepts
//! (inserts the command into the input box); Escape closes.

use crate::app::KodApp;
use tuvix::{Block, Borders, Clear, List, ListItem, ListState};
use tuvix::buffer::Buffer;
use tuvix::geometry::Rect;
use tuvix::style::{Modifier, Style};
use tuvix::text::{Line, Span};
use tuvix::widget::{RenderWidget, Widget};

/// The command palette widget.
pub struct PaletteWidget;

impl PaletteWidget {
    /// Build the palette widget.
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// Should the palette be rendered?
    #[must_use]
    pub fn should_show(app: &KodApp) -> bool {
        app.is_palette_open()
    }

    /// Popup height: one line per candidate (bounded to 12) plus
    /// two for the border and one for the query line.
    #[must_use]
    pub fn height(app: &KodApp) -> u16 {
        let n = u16::try_from(app.palette_candidates().len().min(12)).unwrap_or(u16::MAX);
        (n + 4).min(20)
    }

    /// Render the command palette.
    pub fn render(&self, app: &KodApp, area: Rect, buf: &mut Buffer) {
        let theme = app.theme();
        let candidates = app.palette_candidates();
        let query = app.palette_query().unwrap_or("");
        let selected = app.palette_selected();

        let items: Vec<ListItem> = candidates
            .iter()
            .map(|e| {
                ListItem::new(Line::from_spans(vec![
                    Span::styled(
                        format!(" {:<24} ", e.label),
                        Style::default()
                            .fg(theme.accent)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(e.hint.clone(), Style::default().fg(theme.dim)),
                ]))
            })
            .collect();

        let mut state = ListState::default();
        if !items.is_empty() {
            state.select(Some(selected % items.len()));
        }

        let title = if query.is_empty() {
            " palette (Ctrl+K) ".to_string()
        } else {
            format!(" palette: {query} ")
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.accent))
            .title(Span::styled(
                title,
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ));

        let list = List::new(items)
            .block(block)
            .highlight_style(
                Style::default()
                    .bg(theme.accent)
                    .fg(theme.background)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▶ ");

        Widget::render(Clear, area, buf);
        // Tuvix lists render through the unified `RenderWidget`
        // contract (`render(self, area, buf, state)`), not the old
        // `StatefulWidget::render`.
        list.render(area, buf, &mut state);
        // Tuvix `Block` has no `title_bottom`: paint the hint onto
        // the bottom border row, exactly where the old
        // `title_bottom` put it (left-aligned, overwriting the border
        // glyphs underneath).
        if area.height > 0 && area.width > 2 {
            buf.set_stringn(
                area.x + 1,
                area.bottom() - 1,
                " type to filter · ⏎ accept · Esc close ",
                area.width.saturating_sub(2),
                Style::default().fg(theme.dim),
            );
        }
    }
}

impl Default for PaletteWidget {
    fn default() -> Self {
        Self::new()
    }
}
