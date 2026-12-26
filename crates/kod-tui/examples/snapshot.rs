//! Render a full-screen KOD TUI snapshot as JSON cells on stdout.
//!
//! Run with:
//! `cargo run -p kod-tui --example snapshot > snapshot.json`
//!
//! Used to generate documentation screenshots without a real terminal.

use chrono::Utc;
use kod_tui::app::{InputMode, KodApp, Message};
use kod_tui::theme::Theme;
use kod_tui::ui::{ChatWidget, HeaderWidget, InputWidget, StatusWidget};
use kod_types::{MessageId, MessageMetadata, MessageRole};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier};

fn push(app: &mut KodApp, role: MessageRole, content: &str, duration_ms: Option<u64>) {
    app.add_message(Message {
        id: MessageId::new(),
        role,
        content: content.to_string(),
        timestamp: Utc::now(),
        metadata: MessageMetadata {
            turn_duration_ms: duration_ms,
            ..Default::default()
        },
        sequence: 0,
    });
}

fn color_json(c: Color) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("[{r},{g},{b}]"),
        Color::Black => "[0,0,0]".to_string(),
        Color::Red => "[205,49,49]".to_string(),
        Color::Green => "[13,188,121]".to_string(),
        Color::Yellow => "[229,192,123]".to_string(),
        Color::Blue => "[36,114,200]".to_string(),
        Color::Magenta => "[188,90,188]".to_string(),
        Color::Cyan => "[23,180,190]".to_string(),
        Color::Gray => "[160,160,160]".to_string(),
        Color::DarkGray => "[100,100,100]".to_string(),
        Color::LightRed => "[255,100,100]".to_string(),
        Color::LightGreen => "[100,255,100]".to_string(),
        Color::LightYellow => "[255,255,100]".to_string(),
        Color::LightBlue => "[100,150,255]".to_string(),
        Color::LightMagenta => "[255,100,255]".to_string(),
        Color::LightCyan => "[100,255,255]".to_string(),
        Color::White => "[255,255,255]".to_string(),
        _ => "null".to_string(),
    }
}

fn main() {
    let width: u16 = 116;
    let height: u16 = 38;

    let mut app = KodApp::new();
    app.set_theme(Theme::dark());
    app.set_model_name("claude-sonnet-4-5");
    app.set_context_limit(200_000);
    app.note_real_usage(84_200);
    app.note_session_cost(0.042);
    app.set_goal("redesign the activity trail");
    app.set_network_access_enabled(false);

    push(
        &mut app,
        MessageRole::User,
        "Redesign the activity trail so tool calls read as one rail with state, timing and diffs.",
        None,
    );
    push(
        &mut app,
        MessageRole::Tool,
        "[read_file  crates/kod-tui/src/ui/chat.rs · 12ms]\n    1  //! Chat message display widget.\n    2  pub struct ChatWidget;",
        None,
    );
    push(
        &mut app,
        MessageRole::Tool,
        "[patch_file  src/ui/activity.rs · 28ms]\nsrc/ui/activity.rs:\n@@ -1,3 +1,4 @@\n use crate::app::KodApp;\n+use super::chat::ChatWidget;\n-let old = render_rows();\n+let trail = ActivityTrail::render();",
        None,
    );
    push(
        &mut app,
        MessageRole::Tool,
        "[execute_command  cargo test -p kod-tui · 3.4s]\ntest result: ok. 442 passed; 0 failed",
        None,
    );
    let reply = "**Activity trail, rebuilt.** The transcript now runs on one **spine**:\n\n- `✓` done, `✗` failed, spinner while running\n- timing right-aligned, status colored by outcome\n- diff bodies keep their syntax colors\n\n```rust\nfn rail(state: State) -> Line {\n    Line::from(format!(\"├─ {state} read_file\"))\n}\n```";
    push(&mut app, MessageRole::Assistant, reply, Some(4200));

    // A second turn in flight: user prompt + one running tool. The status
    // strip picks up the spinner and the live elapsed figure.
    app.set_input_mode(InputMode::Insert);
    app.set_input("Now tighten the header spacing".to_string());
    app.begin_generation();
    push(
        &mut app,
        MessageRole::User,
        "Now tighten the header spacing and show the context meter.",
        None,
    );
    app.start_tool_execution("snap-call-1", "execute_command");
    app.update_tool_status("snap-call-1", "execute_command  cargo check -p kod-tui");

    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal
        .draw(|f| {
            let size = f.area();
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(1),
                    Constraint::Min(1),
                    Constraint::Length(1),
                    Constraint::Length(3),
                ])
                .split(size);
            HeaderWidget::new().render(&app, chunks[0], f.buffer_mut());
            ChatWidget::new().render(&app, chunks[1], f.buffer_mut());
            StatusWidget::new().render(&app, chunks[2], f.buffer_mut());
            InputWidget::new().render(&app, chunks[3], f.buffer_mut());
        })
        .expect("draw");

    let buf = terminal.backend().buffer();
    let area = Rect::new(0, 0, width, height);
    let mut out = String::from("{");
    out.push_str(&format!(
        "\"width\":{},\"height\":{},\"cells\":[",
        area.width, area.height
    ));
    let mut first = true;
    for y in 0..height {
        for x in 0..width {
            let cell = &buf[(x, y)];
            if !first {
                out.push(',');
            }
            first = false;
            let sym = cell.symbol();
            let bold = cell.modifier.contains(Modifier::BOLD);
            let italic = cell.modifier.contains(Modifier::ITALIC);
            let dim = cell.modifier.contains(Modifier::DIM);
            let underline = cell.modifier.contains(Modifier::UNDERLINED);
            let reversed = cell.modifier.contains(Modifier::REVERSED);
            out.push_str(&format!(
                "{{\"s\":{},\"f\":{},\"b\":{},\"B\":{},\"I\":{},\"D\":{},\"U\":{},\"R\":{}}}",
                json_str(sym),
                color_json(cell.fg),
                color_json(cell.bg),
                bold,
                italic,
                dim,
                underline,
                reversed
            ));
        }
    }
    out.push_str("]}");
    println!("{out}");
}

fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
