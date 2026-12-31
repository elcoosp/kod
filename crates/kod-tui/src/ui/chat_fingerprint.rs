//! Fingerprint of everything the chat paint reads.
//!
//! Two frames with the same fingerprint paint identical chat cells,
//! so the render loop may skip the chat widget (the persistent DOM
//! keeps the old cells) and keep the previous frame's hit map.
//!
//! Inputs (must match `ChatWidget::render_with_hits` exactly):
//! - the chat area (wrapping, the scrollbar and the hit rects depend
//!   on it)
//! - the theme name (all colours) and the app mode (AgentPanel
//!   narrows the chat column)
//! - per message, in paint order: id, role, sequence, content hash
//! - scroll offset, show_tools, search query + search target
//! - streaming state + the current response body
//! - per tool message with an activity group: expanded, selected
//!   pill, and every step (id, kind, status, duration, output)
//! - which overlays are visible (`overlays` bitmask below: an overlay
//!   paints over the chat, so opening or closing one must repaint the
//!   chat underneath)

use crate::app::activity::{ActivityKind, ActivityStatus};
use crate::app::{KodApp, Message};
use kod_types::MessageRole;
use tuvix::geometry::Rect;

/// Overlay-visibility bits for [`chat_fingerprint`]: each set bit
/// means that overlay is painted over the chat this frame.
pub const OVERLAY_HELP: u8 = 1 << 0;
pub const OVERLAY_APPROVAL: u8 = 1 << 1;
pub const OVERLAY_PALETTE: u8 = 1 << 2;
pub const OVERLAY_QUESTION: u8 = 1 << 3;
pub const OVERLAY_COMPLETIONS: u8 = 1 << 4;

fn fp_u64(h: &mut xxhash_rust::xxh3::Xxh3, v: u64) {
    h.update(&v.to_le_bytes());
}

fn fp_bool(h: &mut xxhash_rust::xxh3::Xxh3, v: bool) {
    h.update(&[u8::from(v)]);
}

fn fp_str(h: &mut xxhash_rust::xxh3::Xxh3, s: &str) {
    fp_u64(h, s.len() as u64);
    h.update(s.as_bytes());
}

/// Fingerprint of everything the chat paint reads. See the module
/// docs for the input list.
#[must_use]
pub fn chat_fingerprint(app: &KodApp, area: Rect, overlays: u8) -> u64 {
    let mut h = xxhash_rust::xxh3::Xxh3::new();
    // Area + overlays + theme + mode.
    fp_u64(&mut h, area.x as u64);
    fp_u64(&mut h, area.y as u64);
    fp_u64(&mut h, area.width as u64);
    fp_u64(&mut h, area.height as u64);
    fp_u64(&mut h, overlays as u64);
    fp_str(&mut h, app.theme_name());
    let mode = match app.mode() {
        crate::app::AppMode::Normal => 0u8,
        crate::app::AppMode::AgentPanel => 1u8,
        crate::app::AppMode::ToolExecution => 2u8,
        crate::app::AppMode::Help => 3u8,
        _ => 0xffu8,
    };
    h.update(&[mode]);
    // Scroll / tools / search / streaming.
    fp_u64(&mut h, app.scroll_offset() as u64);
    fp_bool(&mut h, app.show_tools());
    match app.search_query() {
        Some(q) => {
            fp_bool(&mut h, true);
            fp_str(&mut h, q);
        }
        None => fp_bool(&mut h, false),
    }
    match app.search_target_message_id() {
        Some(id) => {
            fp_bool(&mut h, true);
            h.update(id.as_uuid().as_bytes());
        }
        None => fp_bool(&mut h, false),
    }
    fp_bool(&mut h, app.is_streaming());
    fp_str(&mut h, app.current_response());
    // Messages, in paint order.
    let mut ordered: Vec<&Message> = app.messages().iter().collect();
    ordered.sort_by_key(|m| m.sequence);
    fp_u64(&mut h, ordered.len() as u64);
    for m in &ordered {
        h.update(m.id.as_uuid().as_bytes());
        let role = match m.role {
            MessageRole::User => 0u8,
            MessageRole::Assistant => 1u8,
            MessageRole::System => 2u8,
            MessageRole::Tool => 3u8,
            _ => 0xffu8,
        };
        h.update(&[role]);
        fp_u64(&mut h, m.sequence);
        fp_u64(&mut h, crate::render_cache::hash_content(&m.content));
        // Tool messages paint their activity group as a rail header.
        if m.role == MessageRole::Tool {
            if let Some(group) = app.activity_group(&m.id) {
                fp_bool(&mut h, true);
                fp_bool(&mut h, group.expanded);
                match group.selected_pill {
                    Some(i) => {
                        fp_bool(&mut h, true);
                        fp_u64(&mut h, i as u64);
                    }
                    None => fp_bool(&mut h, false),
                }
                fp_u64(&mut h, group.steps.len() as u64);
                for step in &group.steps {
                    fp_str(&mut h, &step.id);
                    match &step.kind {
                        ActivityKind::Thinking => h.update(&[0u8]),
                        ActivityKind::Tool {
                            tool_name,
                            command_or_path,
                        } => {
                            h.update(&[1u8]);
                            fp_str(&mut h, tool_name);
                            fp_str(&mut h, command_or_path);
                        }
                    }
                    let status = match step.status {
                        ActivityStatus::Running => 0u8,
                        ActivityStatus::Completed => 1u8,
                        ActivityStatus::Failed => 2u8,
                    };
                    h.update(&[status]);
                    match step.duration_ms {
                        Some(d) => {
                            fp_bool(&mut h, true);
                            fp_u64(&mut h, d);
                        }
                        None => fp_bool(&mut h, false),
                    }
                    fp_str(&mut h, &step.output);
                }
            } else {
                fp_bool(&mut h, false);
            }
        }
    }
    h.digest()
}
