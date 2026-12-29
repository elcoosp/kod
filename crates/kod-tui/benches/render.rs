//! Render micro-benchmarks for `kod-tui` (post-migration, tuvix 0.15.0).
//!
//! `std::time::Instant` harness, no extra dependencies. It replicates
//! `TuiLoop::render` in `main_loop.rs` (header / chat / status / input
//! layout, plus palette overlay when open) — including its persistent
//! gate: the chat widget is skipped when its fingerprint matches the
//! last committed frame, and the terminal is a persistent one — and
//! draws through a `TestBackend` with a fixed 144x44 viewport. The diff
//! metric is changed cells per frame (what the backend streams as ANSI),
//! counted by comparing `Buffer.content` cell by cell — the same method
//! used for the ratatui baseline (`Buffer::diff`), so the comparison is
//! fair.
//!
//! Run: `cargo bench --profile release -p kod-tui --bench render --
//! /tmp/kod_tui_bench_render_opt.txt`. Output goes to stdout and, when
//! a path is passed as the first argument, to that file as well.
//!
//! Same 5 scenarios, same viewport, same transcripts as the Phase 1
//! baseline — only the backend / widget imports changed — so the
//! before/after table is apples-to-apples.

use std::io::Write;
use std::time::{Duration, Instant};

use kod_tui::app::{KodApp, Message};
use kod_tui::ui::chat_fingerprint::{
    OVERLAY_APPROVAL, OVERLAY_COMPLETIONS, OVERLAY_HELP, OVERLAY_PALETTE, OVERLAY_QUESTION,
    chat_fingerprint,
};
use kod_tui::ui::{ChatWidget, HeaderWidget, InputWidget, PaletteWidget, StatusWidget};
use kod_types::{MessageId, MessageMetadata, MessageRole};
use tuvix::backend::TestBackend;
use tuvix::buffer::Buffer;
use tuvix::cancellation::CancellationToken;
use tuvix::geometry::{Rect, Size};
use tuvix::layout::{Constraint, Layout};
use tuvix::terminal::Terminal;

const BACKEND: &str = "tuvix 0.15.0";
const WIDTH: u16 = 144;
const HEIGHT: u16 = 44;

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
                format!(
                    "Turn {}: please refactor the handler to return early on error",
                    i / 2
                ),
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

/// Overlay-visibility bits, mirroring `TuiLoop::render` (see
/// `main_loop::overlay_bits`): the bench only ever opens the palette,
/// but the same bit computation keeps the fingerprint identical to
/// production.
fn overlay_bits(app: &KodApp) -> u8 {
    let mut bits = 0u8;
    if app.show_help() {
        bits |= OVERLAY_HELP;
    }
    if app.is_approving() {
        bits |= OVERLAY_APPROVAL;
    }
    if PaletteWidget::should_show(app) {
        bits |= OVERLAY_PALETTE;
    }
    if app.is_asking() {
        bits |= OVERLAY_QUESTION;
    }
    if app.show_completions() {
        bits |= OVERLAY_COMPLETIONS;
    }
    bits
}

/// One full frame, exactly as `TuiLoop::render` lays it out — including
/// its persistent gate: the chat widget is skipped when the fingerprint
/// matches the last committed frame (`last_fp`), so idle / modal /
/// tool-rail frames that change nothing in the chat cost only the
/// chrome repaint. Returns (render time, changed cells vs the previous
/// frame). Changed cells are the diff the backend would stream: the ANSI
/// byte count is proportional to them, and the same counting method is
/// used on both sides of the migration, so the comparison stays fair.
/// (tuvix has no `Buffer::diff`; cells are compared directly through
/// the public `Buffer.content` field, which is exactly what the
/// ratatui `Buffer::diff` call in the baseline counted.)
fn render_frame(
    terminal: &mut BenchTerminal,
    app: &KodApp,
    last_fp: &mut Option<u64>,
) -> (Duration, usize) {
    let prev: Buffer = terminal.backend().buffer().clone();
    let start = Instant::now();
    // Same gate as `TuiLoop::render`: fingerprint from the live size,
    // skip the chat widget when nothing it reads changed.
    let size = terminal.size().expect("terminal size");
    let area = Rect::from_size(size);
    let input_height = app.input_height_rows(area.width);
    let chunks = Layout::vertical(vec![
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(input_height),
    ])
    .split(area);
    let fp = chat_fingerprint(app, chunks[1], overlay_bits(app));
    let paint_chat = *last_fp != Some(fp);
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
            if paint_chat {
                ChatWidget::new().render(app, chunks[1], f.buffer);
            }
            StatusWidget::new().render(app, chunks[2], f.buffer);
            InputWidget::new().render(app, chunks[3], f.buffer);
            if PaletteWidget::should_show(app) {
                let h = PaletteWidget::height(app)
                    .min(size.height.saturating_sub(3))
                    .max(1);
                let w = 64u16.min(size.width);
                let area = Rect::new(size.x + size.width.saturating_sub(w) / 2, size.y + 2, w, h);
                PaletteWidget::new().render(app, area, f.buffer);
            }
        })
        .expect("draw");
    if paint_chat {
        *last_fp = Some(fp);
    }
    let elapsed = start.elapsed();
    let cur = terminal.backend().buffer();
    let changed = prev
        .content
        .iter()
        .zip(cur.content.iter())
        .filter(|(a, b)| a != b)
        .count();
    (elapsed, changed)
}

fn stats(mut xs: Vec<Duration>) -> (Duration, Duration, Duration) {
    xs.sort_unstable();
    let mean = xs.iter().sum::<Duration>() / (xs.len().max(1) as u32);
    let p50 = xs[xs.len() / 2];
    let p99 = xs[(xs.len() * 99 / 100).min(xs.len().saturating_sub(1))];
    (mean, p50, p99)
}

fn fmt(d: Duration) -> String {
    format!("{:.1} µs", d.as_secs_f64() * 1_000_000.0)
}

fn main() {
    let mut out = String::new();
    let mut line = |s: &str| {
        println!("{s}");
        out.push_str(s);
        out.push('\n');
    };
    line(&format!("backend: {BACKEND}  viewport: {WIDTH}x{HEIGHT}"));

    // 1. Idle tick on a 500-message transcript.
    let mut app = build_transcript(500);
    let mut terminal = new_terminal();
    let mut last_fp = None;
    let _ = render_frame(&mut terminal, &app, &mut last_fp); // warm-up: full frame
    let mut times = Vec::new();
    let mut bytes = Vec::new();
    for _ in 0..50 {
        app.tick();
        let (t, b) = render_frame(&mut terminal, &app, &mut last_fp);
        times.push(t);
        bytes.push(b);
    }
    let (mean, p50, p99) = stats(times);
    let idle_bytes = bytes.iter().sum::<usize>() / bytes.len().max(1);
    line(&format!(
        "idle_tick_500msg: mean={} p50={} p99={} changed_cells_per_frame={}",
        fmt(mean),
        fmt(p50),
        fmt(p99),
        idle_bytes
    ));

    // 2. Streaming burst: 1,000 chunks, one re-render per chunk.
    let mut app = build_transcript(20);
    app.begin_generation();
    app.start_response_stream();
    let mut terminal = new_terminal();
    let mut last_fp = None;
    let _ = render_frame(&mut terminal, &app, &mut last_fp);
    let mut times = Vec::new();
    let total_start = Instant::now();
    for i in 0..1000 {
        app.add_response_chunk(&format!("token{i} "));
        let (t, _) = render_frame(&mut terminal, &app, &mut last_fp);
        times.push(t);
    }
    let total = total_start.elapsed();
    let (mean, p50, p99) = stats(times);
    line(&format!(
        "streaming_1000_chunks: total={:.1} ms mean={} p50={} p99={}",
        total.as_secs_f64() * 1000.0,
        fmt(mean),
        fmt(p50),
        fmt(p99)
    ));

    // 3. Active tool rail + expanded trace tree, 20 steps with badges + diff.
    let mut app = build_transcript(20);
    app.begin_generation();
    app.record_thinking_step();
    let tools = [
        "vitest",
        "eslint",
        "go",
        "cargo",
        "read_file",
        "write_file",
        "vitest",
        "eslint",
        "go",
        "cargo",
        "read_file",
        "write_file",
        "vitest",
        "eslint",
        "go",
        "cargo",
        "read_file",
        "write_file",
        "vitest",
        "eslint",
    ];
    for (i, tool) in tools.iter().enumerate() {
        app.start_activity_tool(&format!("call-{i}"), tool);
        app.update_activity_tool_args(
            &format!("call-{i}"),
            &format!("{tool} src/handler.rs --fix"),
        );
    }
    for i in 0..10 {
        app.finish_activity_tool(
            &format!("call-{i}"),
            tools[i],
            "--- a/src/handler.rs\n+++ b/src/handler.rs\n@@ -1,3 +1,4 @@\n fn handler() {\n+    let v = 1;\n     Ok(())\n }",
            Some(120 + i as u64 * 10),
            false,
        );
    }
    app.toggle_newest_activity_group();
    let mut terminal = new_terminal();
    let mut last_fp = None;
    let _ = render_frame(&mut terminal, &app, &mut last_fp);
    let mut times = Vec::new();
    let mut bytes = Vec::new();
    for _ in 0..20 {
        app.tick();
        let (t, b) = render_frame(&mut terminal, &app, &mut last_fp);
        times.push(t);
        bytes.push(b);
    }
    let (mean, p50, p99) = stats(times);
    line(&format!(
        "tool_rail_20_steps_expanded: mean={} p50={} p99={} changed_cells_per_frame={}",
        fmt(mean),
        fmt(p50),
        fmt(p99),
        bytes.iter().sum::<usize>() / bytes.len().max(1)
    ));

    // 4. Modal overlay (command palette) over a 200-message chat.
    let mut app = build_transcript(200);
    app.open_palette();
    let mut terminal = new_terminal();
    let mut last_fp = None;
    let _ = render_frame(&mut terminal, &app, &mut last_fp);
    let mut times = Vec::new();
    let mut bytes = Vec::new();
    for _ in 0..20 {
        let (t, b) = render_frame(&mut terminal, &app, &mut last_fp);
        times.push(t);
        bytes.push(b);
    }
    let (mean, p50, p99) = stats(times);
    line(&format!(
        "modal_palette_200msg: mean={} p50={} p99={} changed_cells_per_frame={}",
        fmt(mean),
        fmt(p50),
        fmt(p99),
        bytes.iter().sum::<usize>() / bytes.len().max(1)
    ));

    // 5. Full-scroll frame: append a message at the bottom of a 500-msg transcript.
    let mut app = build_transcript(500);
    let mut terminal = new_terminal();
    let mut last_fp = None;
    let _ = render_frame(&mut terminal, &app, &mut last_fp);
    app.add_message(msg(MessageRole::Assistant, assistant_body(999)));
    let (t, b) = render_frame(&mut terminal, &app, &mut last_fp);
    line(&format!(
        "full_scroll_frame_500msg: time={} changed_cells={}",
        fmt(t),
        b
    ));

    if let Some(path) = std::env::args().nth(1) {
        let mut f = std::fs::File::create(&path).expect("bench output file");
        f.write_all(out.as_bytes()).expect("write bench output");
        println!("wrote {path}");
    }
}
