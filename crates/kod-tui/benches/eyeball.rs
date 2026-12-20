//! Eyeball screen dumps for `kod-tui` (tuvix 0.15.0).
//!
//! Renders key UI states through a `TestBackend` (144x44) and writes each
//! frame as three dumps into `/tmp/kod_tui_eyeball/`:
//! - `<name>.txt` — plain symbols, faithful (Nerd Font glyphs as-is).
//! - `<name>.ascii.txt` — same, but Nerd Font private-use glyphs replaced
//!   by placeholders (`(` / `)` for the Powerline caps, `◆` for icons),
//!   so the dump stays legible in any viewer.
//! - `<name>.ansi` — faithful symbols + ANSI true-color escapes, to view
//!   with `cat` in a terminal (`cat /tmp/kod_tui_eyeball/04-rail-expanded.ansi`).
//!
//! The dumps are for human review — Louis eyeballs them before any
//! commit — not assertions. Run:
//! `cargo bench --profile release -p kod-tui --bench eyeball`
//! (harness = false; the binary writes the dumps and exits).

use kod_tui::app::{KodApp, Message};
use kod_tui::ui::{ChatWidget, HeaderWidget, InputWidget, PaletteWidget, StatusWidget};
use kod_types::{MessageId, MessageMetadata, MessageRole};
use tuvix::backend::TestBackend;
use tuvix::buffer::Buffer;
use tuvix::cancellation::CancellationToken;
use tuvix::geometry::{Rect, Size};
use tuvix::layout::{Constraint, Layout};
use tuvix::style::{Color, Modifier};
use tuvix::terminal::Terminal;

const WIDTH: u16 = 144;
const HEIGHT: u16 = 44;
const OUT_DIR: &str = "/tmp/kod_tui_eyeball";

fn msg(role: MessageRole, content: String) -> Message {
    Message {
        id: MessageId::new(),
        role,
        content,
        timestamp: chrono::Utc::now(),
        metadata: MessageMetadata::default(),
        sequence: 0,
    }
}

fn assistant_body(i: usize) -> String {
    format!(
        "Here is the change for turn {i}:\n\n```rust\nfn handler_{i}() -> Result<()> {{\n    let v = compute_{i}(42)?;\n    Ok(v)\n}}\n```\n\nAnd the diff:\n\n```diff\n--- a/src/handler.rs\n+++ b/src/handler.rs\n@@ -1,3 +1,4 @@\n fn handler() {{\n+    let v = 1;\n     Ok(())\n }}\n```"
    )
}

fn build_transcript(n: usize) -> KodApp {
    let mut app = KodApp::new();
    for i in 0..n {
        if i % 2 == 0 {
            app.add_message(msg(
                MessageRole::User,
                format!("Turn {}: please refactor the handler to return early on error", i / 2),
            ));
        } else {
            app.add_message(msg(MessageRole::Assistant, assistant_body(i)));
        }
    }
    app
}

type BenchTerminal = Terminal<TestBackend>;

fn new_terminal() -> BenchTerminal {
    Terminal::new_persistent(TestBackend::new(Size::new(WIDTH, HEIGHT))).expect("test terminal")
}

/// One full frame, exactly as `TuiLoop::render` lays it out — but always
/// a full repaint (no persistent-gate skip), so the dump shows the
/// complete frame.
fn draw_frame(terminal: &mut BenchTerminal, app: &KodApp) {
    let token = CancellationToken::new();
    terminal
        .draw_persistent_cancellable(&token, |f| {
            let size = f.area();
            let input_height = app.input_height_rows(size.width);
            let chunks = Layout::vertical(vec![
                Constraint::Length(1),
                Constraint::Min(1),
                Constraint::Length(1),
                Constraint::Length(input_height),
            ])
            .split(size);
            HeaderWidget::new().render(app, chunks[0], f.buffer);
            ChatWidget::new().render(app, chunks[1], f.buffer);
            StatusWidget::new().render(app, chunks[2], f.buffer);
            InputWidget::new().render(app, chunks[3], f.buffer);
            if PaletteWidget::should_show(app) {
                let h = PaletteWidget::height(app)
                    .min(size.height.saturating_sub(3))
                    .max(1);
                let w = 64u16.min(size.width);
                let area = Rect::new(
                    size.x + size.width.saturating_sub(w) / 2,
                    size.y + 2,
                    w,
                    h,
                );
                PaletteWidget::new().render(app, area, f.buffer);
            }
        })
        .expect("draw");
}

fn color_rgb(c: Color) -> Option<(u8, u8, u8)> {
    match c {
        Color::Reset => None,
        Color::Black => Some((0, 0, 0)),
        Color::Red => Some((205, 0, 0)),
        Color::Green => Some((0, 205, 0)),
        Color::Yellow => Some((205, 205, 0)),
        Color::Blue => Some((0, 0, 238)),
        Color::Magenta => Some((205, 0, 205)),
        Color::Cyan => Some((0, 205, 205)),
        Color::Gray => Some((229, 229, 229)),
        Color::DarkGray => Some((127, 127, 127)),
        Color::LightRed => Some((255, 0, 0)),
        Color::LightGreen => Some((0, 255, 0)),
        Color::LightYellow => Some((255, 255, 0)),
        Color::LightBlue => Some((92, 92, 255)),
        Color::LightMagenta => Some((255, 0, 255)),
        Color::LightCyan => Some((0, 255, 255)),
        Color::White => Some((255, 255, 255)),
        Color::Rgb { r, g, b } => Some((r, g, b)),
        Color::Indexed(i) => Some(indexed_rgb(i)),
    }
}

fn indexed_rgb(i: u8) -> (u8, u8, u8) {
    match i {
        0..=15 => [
            (0, 0, 0),
            (205, 0, 0),
            (0, 205, 0),
            (205, 205, 0),
            (0, 0, 238),
            (205, 0, 205),
            (0, 205, 205),
            (229, 229, 229),
            (127, 127, 127),
            (255, 0, 0),
            (0, 255, 0),
            (255, 255, 0),
            (92, 92, 255),
            (255, 0, 255),
            (0, 255, 255),
            (255, 255, 255),
        ][i as usize],
        16..=231 => {
            let n = i - 16;
            let r = n / 36;
            let g = (n % 36) / 6;
            let b = n % 6;
            let conv = |v: u8| if v == 0 { 0 } else { 55 + 40 * v };
            (conv(r), conv(g), conv(b))
        }
        _ => {
            let v = 8 + 10 * (i - 232);
            (v, v, v)
        }
    }
}

/// Plain-text dump: one symbol per cell (`skip` cells — the trailing half
/// of a wide glyph — emit nothing, the glyph itself already spans two
/// columns). Trailing spaces trimmed per row.
fn dump_text(buf: &Buffer, ascii_safe: bool) -> String {
    let w = WIDTH as usize;
    let h = HEIGHT as usize;
    let mut out = String::new();
    for y in 0..h {
        let mut line = String::new();
        for x in 0..w {
            let cell = &buf.content[y * w + x];
            if cell.skip {
                continue;
            }
            let sym = cell.symbol.as_str();
            if sym.is_empty() {
                line.push(' ');
            } else if ascii_safe {
                for ch in sym.chars() {
                    line.push(ascii_placeholder(ch));
                }
            } else {
                line.push_str(sym);
            }
        }
        let trimmed = line.trim_end_matches(' ');
        out.push_str(trimmed);
        out.push('\n');
    }
    out
}

/// Replace Nerd Font private-use glyphs with legible placeholders so the
/// dump stays readable in viewers without a Nerd Font.
fn ascii_placeholder(ch: char) -> char {
    match ch {
        '\u{e0b6}' => '(',
        '\u{e0b4}' => ')',
        c if ('\u{e000}'..='\u{f8ff}').contains(&c) => '◆',
        c => c,
    }
}

/// ANSI dump: faithful symbols with true-color SGR escapes. A row keeps
/// cells up to the last cell that paints anything (non-empty symbol or a
/// set background, so full-width row highlights survive).
fn dump_ansi(buf: &Buffer) -> String {
    let w = WIDTH as usize;
    let h = HEIGHT as usize;
    let mut out = String::new();
    for y in 0..h {
        let mut last = 0usize;
        for x in 0..w {
            let cell = &buf.content[y * w + x];
            if !cell.symbol.as_str().is_empty() || cell.style.bg.is_some() {
                last = x + 1;
            }
        }
        let mut cur_fg: Option<(u8, u8, u8)> = None;
        let mut cur_bg: Option<(u8, u8, u8)> = None;
        let mut cur_bold = false;
        for x in 0..last {
            let cell = &buf.content[y * w + x];
            if cell.skip {
                continue;
            }
            let fg = cell.style.fg.and_then(color_rgb);
            let bg = cell.style.bg.and_then(color_rgb);
            let bold = cell.style.add_modifier.contains(Modifier::BOLD);
            if fg != cur_fg {
                match fg {
                    Some((r, g, b)) => out.push_str(&format!("\x1b[38;2;{r};{g};{b}m")),
                    None => out.push_str("\x1b[39m"),
                }
                cur_fg = fg;
            }
            if bg != cur_bg {
                match bg {
                    Some((r, g, b)) => out.push_str(&format!("\x1b[48;2;{r};{g};{b}m")),
                    None => out.push_str("\x1b[49m"),
                }
                cur_bg = bg;
            }
            if bold != cur_bold {
                out.push_str(if bold { "\x1b[1m" } else { "\x1b[22m" });
                cur_bold = bold;
            }
            let sym = cell.symbol.as_str();
            out.push_str(if sym.is_empty() { " " } else { sym });
        }
        out.push_str("\x1b[0m\n");
    }
    out
}

fn write_state(name: &str, terminal: &mut BenchTerminal, app: &KodApp) {
    draw_frame(terminal, app);
    let buf = terminal.backend().buffer().clone();
    let base = format!("{OUT_DIR}/{name}");
    std::fs::write(format!("{base}.txt"), dump_text(&buf, false)).expect("write txt");
    std::fs::write(format!("{base}.ascii.txt"), dump_text(&buf, true)).expect("write ascii");
    std::fs::write(format!("{base}.ansi"), dump_ansi(&buf)).expect("write ansi");
    println!("wrote {name}");
}

fn main() {
    std::fs::create_dir_all(OUT_DIR).expect("mkdir eyeball dir");

    // 1. Idle chat, 500-message transcript.
    let app = build_transcript(500);
    let mut terminal = new_terminal();
    write_state("01-idle", &mut terminal, &app);

    // 2. Streaming in progress.
    let mut app = build_transcript(20);
    app.begin_generation();
    app.start_response_stream();
    for i in 0..12 {
        app.add_response_chunk(&format!("token{i} "));
    }
    let mut terminal = new_terminal();
    write_state("02-streaming", &mut terminal, &app);

    // 3. Activity rail, collapsed: thinking + 7 tools, 4 done, tail running.
    let mut app = build_transcript(20);
    app.begin_generation();
    app.record_thinking_step();
    // Realistic tool names/args so the badges classify like production.
    let tools: [(&str, &str); 7] = [
        ("execute_command", "vitest run src/auth.test.ts"),
        ("execute_command", "eslint src/handler.ts"),
        ("execute_command", "go test ./pkg/auth/..."),
        ("execute_command", "cargo test -p kod-tui"),
        ("read_file", "src/handler.rs"),
        ("write_file", "src/handler.rs"),
        ("execute_command", "vitest run src/auth.test.ts"),
    ];
    for (i, (tool, args)) in tools.iter().enumerate() {
        app.start_activity_tool(&format!("call-{i}"), tool);
        app.update_activity_tool_args(&format!("call-{i}"), args);
    }
    for i in 0..4 {
        app.finish_activity_tool(
            &format!("call-{i}"),
            "",
            "--- a/src/handler.rs\n+++ b/src/handler.rs\n@@ -1,3 +1,4 @@\n fn handler() {\n+    let v = 1;\n     Ok(())\n }",
            Some(120 + i as u64 * 10),
            false,
        );
    }
    let mut terminal = new_terminal();
    write_state("03-rail-collapsed", &mut terminal, &app);

    // 4. Activity rail, expanded: one failed step (auto-expands and
    // selects it), plus completed and running steps.
    let mut app = build_transcript(20);
    app.begin_generation();
    app.record_thinking_step();
    let tools: [(&str, &str); 5] = [
        ("execute_command", "vitest run src/auth.test.ts"),
        ("execute_command", "eslint src/handler.ts"),
        ("read_file", "src/handler.rs"),
        ("execute_command", "cargo test -p kod-tui"),
        ("execute_command", "go test ./pkg/auth/..."),
    ];
    for (i, (tool, args)) in tools.iter().enumerate() {
        app.start_activity_tool(&format!("call-{i}"), tool);
        app.update_activity_tool_args(&format!("call-{i}"), args);
    }
    app.finish_activity_tool(
        "call-0",
        "",
        "--- a/src/handler.rs\n+++ b/src/handler.rs\n@@ -1,3 +1,4 @@\n fn handler() {\n+    let v = 1;\n     Ok(())\n }",
        Some(120),
        false,
    );
    app.finish_activity_tool("call-1", "", "src/handler.ts: no issues", Some(240), false);
    app.finish_activity_tool("call-2", "", "src/handler.rs", Some(85), false);
    app.finish_activity_tool(
        "call-3",
        "",
        "error[E0308]: mismatched types\n --> src/handler.rs:42:9\n  |\n42 |     Ok(v)\n  |     ^^^ expected `()`, found `i32`",
        Some(1830),
        true,
    );
    // call-4 (go) stays running.
    let mut terminal = new_terminal();
    write_state("04-rail-expanded", &mut terminal, &app);

    // 5. Command palette modal over a 200-message chat.
    let mut app = build_transcript(200);
    app.open_palette();
    let mut terminal = new_terminal();
    write_state("05-palette", &mut terminal, &app);

    // 6. Full scroll: append a message at the bottom of a 500-msg transcript.
    let mut app = build_transcript(500);
    let mut terminal = new_terminal();
    draw_frame(&mut terminal, &app); // warm-up so scroll state settles
    app.add_message(msg(MessageRole::Assistant, assistant_body(999)));
    write_state("06-full-scroll", &mut terminal, &app);

    println!("eyeball dumps written to {OUT_DIR}");
}
