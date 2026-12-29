//! rail_repro — reproduction harness for the activity-rail pixel bugs
//! (Louis's screenshots 13:41 + 13:50 + live verification 14:56, 2026-11-27).
//!
//! Round 2: the round-1 fixes (tuvix `Cell::set_style` replace +
//! `Paragraph::render_scrolled` clear) cleaned pure text, but the live
//! session still showed ghosts/overlaps exactly where tool rails, AI
//! prose and tool outputs mix, plus an input-box ghost and raw
//! `[activity:...]` tokens in restored history. The round-1 ghost check
//! (persistent DOM vs fresh render, same size) CANNOT catch a
//! systematic probe/paint row-count disagreement — both renders use
//! the same probe, so both show the same wrong screen. This harness
//! adds:
//!
//! 1. SCROLL CONSISTENCY: the same app state rendered TALL (no scroll)
//!    vs SHORT (scrolled to bottom) — the short chat rows must be a
//!    suffix of the tall chat rows. A probe/paint miscount shifts or
//!    overlaps rows only in the scrolled render.
//! 2. FULL-FRAME ghost check (header + chat + status + input), with
//!    the status row's live digits masked.
//! 3. CONTENT assertions: no raw `[activity:` token ever rendered;
//!    each expanded step label appears exactly once; input text never
//!    duplicated.
//! 4. Live-like states: restored history (group-less Tool messages),
//!    input typed then cleared, multi-rail interleaved structure
//!    (prose -> rail -> prose -> rail), `o` output expansion, scroll.
//!
//! Run: `cargo bench --profile release -p kod-tui --bench rail_repro`
//! Output: stdout report + frame dumps in /tmp/rail_repro/

use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

use kod_tui::app::{InputMode, KodApp, Message};
use kod_tui::ui::{ChatWidget, HeaderWidget, InputWidget, PaletteWidget, StatusWidget};
use kod_types::{MessageId, MessageMetadata, MessageRole};
use tuvix::CrosstermBackend;
use tuvix::backend::{Backend, TestBackend};
use tuvix::buffer::{Buffer, Cell};
use tuvix::cancellation::CancellationToken;
use tuvix::geometry::{Rect, Size};
use tuvix::layout::{Constraint, Layout};
use tuvix::style::Color;
use tuvix::terminal::{Frame, Terminal};

const OUT_DIR: &str = "/tmp/rail_repro";
const TALL_H: u16 = 200;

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

type BenchTerminal = Terminal<TestBackend>;

#[derive(Clone, Copy)]
struct Cfg {
    w: u16,
    h: u16,
}

fn new_terminal(cfg: Cfg) -> BenchTerminal {
    Terminal::new_persistent(TestBackend::new(Size::new(cfg.w, cfg.h))).expect("test terminal")
}

/// One full frame, exactly as `TuiLoop::render` lays it out — but always
/// a full repaint (no persistent-gate skip), so the dump shows the
/// complete frame.
fn paint(f: &mut Frame<'_>, app: &KodApp) {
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
        let area = Rect::new(size.x + size.width.saturating_sub(w) / 2, size.y + 2, w, h);
        PaletteWidget::new().render(app, area, f.buffer);
    }
}

fn draw_frame(terminal: &mut BenchTerminal, app: &KodApp) {
    let token = CancellationToken::new();
    terminal
        .draw_persistent_cancellable(&token, |f| paint(f, app))
        .expect("draw");
}

fn fresh_buffer(app: &KodApp, cfg: Cfg) -> Buffer {
    let mut t = new_terminal(cfg);
    draw_frame(&mut t, app);
    t.backend().buffer().clone()
}

fn dump_text(buf: &Buffer, w: usize, h: usize) -> String {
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

fn color_rgb(c: Color) -> Option<(u8, u8, u8)> {
    match c {
        Color::Rgb { r, g, b } => Some((r, g, b)),
        Color::Reset => None,
        _ => None,
    }
}

fn cell_desc(cell: &Cell) -> String {
    let sym = cell.symbol.as_str();
    let sym = if sym.is_empty() { "␣" } else { sym };
    let fg = cell
        .style
        .fg
        .and_then(color_rgb)
        .map(|(r, g, b)| format!("fg#{r:02x}{g:02x}{b:02x}"))
        .unwrap_or_else(|| "fg-".to_string());
    let bg = cell
        .style
        .bg
        .and_then(color_rgb)
        .map(|(r, g, b)| format!("bg#{r:02x}{g:02x}{b:02x}"))
        .unwrap_or_else(|| "bg-".to_string());
    format!("{sym:?} {fg} {bg}")
}

/// Compare the live persistent DOM against the fresh single-frame render
/// over the full frame EXCEPT the status row: it carries a live
/// elapsed-time timer whose digit count shifts the whole row between
/// renders (covered by the status widget's own tests). Returns
/// differing cells.
fn compare(name: &str, dom: &Buffer, fresh: &Buffer, cfg: Cfg, status_y: usize) -> usize {
    let w = cfg.w as usize;
    let h = cfg.h as usize;
    let mut diffs = 0usize;
    let mut shown = 0usize;
    let mut debugged = false;
    for y in 0..h {
        if y == status_y {
            continue;
        }
        for x in 0..w {
            let a = &dom.content[y * w + x];
            let b = &fresh.content[y * w + x];
            if a != b {
                diffs += 1;
                if !debugged {
                    println!("  first-diff debug: DOM {a:?} | FRESH {b:?}");
                    debugged = true;
                }
                if shown < 25 {
                    println!(
                        "  ghost y={y} x={x}: DOM {} | FRESH {}",
                        cell_desc(a),
                        cell_desc(b)
                    );
                    shown += 1;
                }
            }
        }
    }
    println!("FRAME {name}: {diffs} ghost cells");
    let mut row_counts = vec![0usize; h];
    let mut row_min = vec![u16::MAX; h];
    let mut row_max = vec![0u16; h];
    for y in 0..h {
        if y == status_y {
            continue;
        }
        for x in 0..w {
            let a = &dom.content[y * w + x];
            let b = &fresh.content[y * w + x];
            if a != b {
                row_counts[y] += 1;
                row_min[y] = row_min[y].min(x as u16);
                row_max[y] = row_max[y].max(x as u16);
            }
        }
    }
    for y in 0..h {
        if row_counts[y] > 0 {
            println!(
                "  row y={y}: {} cells x={}..{}",
                row_counts[y], row_min[y], row_max[y]
            );
        }
    }
    diffs
}

/// Draw one frame on the persistent terminal, dump it, and run both the
/// ghost check and the scroll-consistency check. Returns ghost cells.
fn check_frame(
    name: &str,
    terminal: &mut BenchTerminal,
    app: &KodApp,
    cfg: Cfg,
    report: &mut Report,
) -> usize {
    draw_frame(terminal, app);
    let dom = terminal.backend().buffer().clone();
    let w = cfg.w as usize;
    let h = cfg.h as usize;
    let text = dump_text(&dom, w, h);
    std::fs::write(format!("{OUT_DIR}/{name}.txt"), &text).expect("write dump");
    let input_h = app.input_height_rows(cfg.w) as usize;
    let status_y = h.saturating_sub(1 + input_h);
    let fresh = fresh_buffer(app, cfg);
    let ghosts = compare(name, &dom, &fresh, cfg, status_y);
    // Scroll consistency: same state rendered TALL (no scroll) must
    // show the same chat rows as the SHORT scrolled render. Both
    // renders paint content from the TOP of the chat area, so compare
    // content slices: the short render's content rows must appear as
    // one contiguous run inside the tall render's content rows.
    //
    // The tall render must use the SHORT render's text width, or the
    // wraps (and bubble-border lengths) differ by one cell and every
    // frame mismatches. The short render loses a column to the
    // scrollbar only when it scrolls: detect the scrollbar in the
    // short buffer (a full-height │/▌/▲/▼ run in the last column of
    // the chat area) — a bubble border only covers its own rows.
    // Rows are normalized from the buffers (last column dropped,
    // trailing spaces and one trailing bubble-border char stripped)
    // because the bubble border sits one column further right when
    // there is no scrollbar.
    let short_chat_h = h.saturating_sub(2 + input_h);
    let has_scrollbar = short_chat_h > 0
        && (1..1 + short_chat_h).all(|y| {
            let cell = &dom.content[y * w + (w - 1)];
            matches!(cell.symbol.as_str(), "│" | "▌" | "▲" | "▼")
        });
    let text_w = if has_scrollbar {
        w.saturating_sub(1)
    } else {
        w
    };
    let tall_cfg = Cfg {
        w: text_w as u16,
        h: TALL_H,
    };
    let tall = fresh_buffer(app, tall_cfg);
    let tall_w = text_w;
    let tall_input_h = app.input_height_rows(text_w as u16) as usize;
    let tall_chat_h = (TALL_H as usize).saturating_sub(2 + tall_input_h);
    // Row mapping bugs — wrong rows, duplicated rows, overlaps —
    // change non-whitespace content and survive the normalization.
    // `cols` is the text width to extract: exactly the columns the
    // widget painted into. Deriving it from `buf_w - 1` drops the
    // last CONTENT column of the tall render (its last column is
    // text, not the scrollbar), so a full-width separator loses its
    // last dash there and the run never matches. The short render's
    // last column is the scrollbar, so `cols` == text width excludes
    // it there too.
    let norm_rows = |buf: &Buffer, buf_w: usize, cols: usize, y0: usize, n: usize| -> Vec<String> {
        let mut out = Vec::new();
        for y in y0..y0 + n {
            let mut line = String::new();
            for x in 0..cols {
                let cell = &buf.content[y * buf_w + x];
                if cell.skip {
                    continue;
                }
                let sym = cell.symbol.as_str();
                if sym.is_empty() {
                    line.push(' ');
                } else {
                    line.push_str(sym);
                }
            }
            while line.ends_with(' ') {
                line.pop();
            }
            // Strip ONE trailing border char — the bubble's RIGHT
            // edge — but never a lone border: an empty bubble row
            // is just its LEFT "│" (the right edge was already
            // dropped by the last-column cut in the tall render),
            // and stripping it would turn a real row into "".
            if line.chars().count() > 1 && line.ends_with(['╮', '╯', '│']) {
                line.pop();
                while line.ends_with(' ') {
                    line.pop();
                }
            }
            out.push(line);
        }
        out
    };
    let trim_trailing_blanks = |rows: Vec<String>| -> Vec<String> {
        let mut rows = rows;
        while rows.last().map_or(false, |r| r.trim().is_empty()) {
            rows.pop();
        }
        rows
    };
    let tall_content = trim_trailing_blanks(norm_rows(&tall, tall_w, text_w, 1, tall_chat_h));
    let short_content = trim_trailing_blanks(norm_rows(&dom, w, text_w, 1, short_chat_h));
    // The short render's content rows must appear as one contiguous
    // run inside the tall render's content rows (bottom-anchored when
    // scrolled to the bottom, a middle slice when scrolled up). A
    // probe/paint row-count disagreement shifts or overlaps rows in
    // the scrolled render only, so the run will not match anywhere.
    let mut scroll_mismatch = 0usize;
    if !short_content.is_empty() {
        let mut found = false;
        if short_content.len() <= tall_content.len() {
            for start in 0..=(tall_content.len() - short_content.len()) {
                if tall_content[start..start + short_content.len()] == short_content[..] {
                    found = true;
                    break;
                }
            }
        }
        if !found {
            scroll_mismatch = short_content.len();
            println!(
                "  SCROLL-MISMATCH: short content rows not found as a contiguous run in the tall render"
            );
            std::fs::write(
                format!("{OUT_DIR}/{name}-short-rows.txt"),
                short_content.join("\n"),
            )
            .expect("write short rows");
            std::fs::write(
                format!("{OUT_DIR}/{name}-tall-rows.txt"),
                tall_content.join("\n"),
            )
            .expect("write tall rows");
            println!("  rows dumped to {OUT_DIR}/{name}-short-rows.txt and {name}-tall-rows.txt");
            for (i, row) in short_content.iter().enumerate().take(8) {
                println!("    short[{i}]: {row:?}");
            }
            for (i, row) in tall_content.iter().enumerate().take(8) {
                println!("    tall[{i}]: {row:?}");
            }
        }
    }
    if scroll_mismatch > 0 {
        println!("FRAME {name}: SCROLL CONSISTENCY: {scroll_mismatch} mismatched chat rows");
    } else {
        println!("FRAME {name}: scroll consistency OK");
    }
    report.ghosts += ghosts;
    report.scroll_mismatch += scroll_mismatch;
    content_assertions(name, &text, report);
    ghosts
}

#[derive(Default)]
struct Report {
    ghosts: usize,
    scroll_mismatch: usize,
    content_failures: usize,
}

fn content_failures(name: &str, report: &mut Report, failures: &[String]) {
    if failures.is_empty() {
        return;
    }
    report.content_failures += failures.len();
    for f in failures {
        println!("  CONTENT-FAIL {name}: {f}");
    }
}

/// Content assertions that hold for EVERY frame: never render a raw
/// activity rev token. (Input duplication is asserted separately on
/// the input-box rows, where the chat's user message cannot trip it.)
fn content_assertions(name: &str, text: &str, report: &mut Report) {
    let mut failures: Vec<String> = Vec::new();
    if text.contains("[activity:") {
        failures.push("raw [activity: rev token rendered".to_string());
    }
    content_failures(name, report, &failures);
}

#[derive(Clone)]
struct SharedWriter(Rc<RefCell<Vec<u8>>>);

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Diff the collapsed-rail DOM against blank and feed the runs to a real
/// CrosstermBackend: are the pill background SGR sequences emitted?
fn pill_bg_byte_check(dom: &Buffer, cfg: Cfg) {
    let blank = Buffer::empty(Rect::new(0, 0, cfg.w, cfg.h));
    let runs = blank.diff_runs(dom);
    let shared = Rc::new(RefCell::new(Vec::<u8>::new()));
    let mut backend = CrosstermBackend::new(SharedWriter(shared.clone()));
    backend.draw(runs).expect("crossterm draw");
    backend.flush().expect("crossterm flush");
    let bytes = shared.borrow().clone();
    let s = String::from_utf8_lossy(&bytes);
    let pill_bg = "48;2;30;32;48";
    let pill_bg_alt = "48;2;38;42;61";
    println!(
        "CROSSTERM BYTES: {} bytes; pill_bg #1E2030 {} ({}x); pill_bg_alt #262A3D {} ({}x)",
        bytes.len(),
        if s.contains(pill_bg) {
            "EMITTED"
        } else {
            "MISSING"
        },
        s.matches(pill_bg).count(),
        if s.contains(pill_bg_alt) {
            "EMITTED"
        } else {
            "MISSING"
        },
        s.matches(pill_bg_alt).count(),
    );
}

const DEMO_PROMPT: &str = "Explore this small project, summarize its structure, then run the test suite with python3 -m unittest -v and report which tests pass and which fail. Do not modify any files.";
const PROSE_1: &str = "I will explore the project directory and run the test suite to see the structure and test results.";
const PROSE_2: &str = "Once the directory listing and test results return, would you like me to:\n\n- Diagnose the root cause of any failing tests\n- Propose minimal fixes without modifying files yet";
const PROSE_3: &str = "The `kod-shot-demo` project consists of 4 files and has 5 passing tests and 1 failing test (test_factorial).\n\n#### Project Structure\n\n| File | Description |\n| --- | --- |\n| README.md | Notes that this is a scratch demo project created for kod TUI activity rail screenshots. |\n| calculator.py | Tiny arithmetic library defining add(a, b), subtract(a, b), multiply(a, b), divide(a, b), and factorial(n). |\n| utils.py | Small helper module defining clamp(value, low, high) and mean(values). |\n| test_calculator.py | Standard-library unittest suite (TestCalculator) covering the functions in calculator.py. |";
const TEST_FILE_BODY: &str = ".../kod-shot-demo/test_calculator.py · 30 lines · 805 chars\n\"\"\"Fast unit tests for calculator.py (stdlib unittest, no dependencies).\"\"\"\nimport unittest\nimport calculator\n\nclass TestCalculator(unittest.TestCase):\n    def test_add(self):\n        self.assertEqual(calculator.add(2, 3), 5)\n    def test_factorial(self):\n        self.assertEqual(calculator.factorial(5), 100)";

fn finish_tool(app: &mut KodApp, call: &str, output: &str, dur: u64) {
    app.finish_activity_tool(call, "", output, Some(dur), false);
}

/// The round-1 sequence (one 6-step rail + streaming prose), kept as a
/// regression: it was CLEAN after the tuvix fixes and must stay clean.
fn seq_round1(
    app: &mut KodApp,
    terminal: &mut BenchTerminal,
    cfg: Cfg,
    report: &mut Report,
    tag: &str,
) {
    app.add_message(msg(MessageRole::User, DEMO_PROMPT.to_string()));
    check_frame(&format!("{tag}-f0-user"), terminal, app, cfg, report);

    app.begin_generation();
    app.record_thinking_step();
    check_frame(&format!("{tag}-f1-thinking"), terminal, app, cfg, report);

    let tools: [(&str, &str); 6] = [
        ("execute_command", "ls -R ."),
        ("read_file", "README.md"),
        ("read_file", "calculator.py"),
        ("read_file", "utils.py"),
        ("execute_command", "python3 -m unittest -v"),
        ("read_file", "test_calculator.py"),
    ];
    for (i, (tool, args)) in tools.iter().enumerate() {
        app.start_activity_tool(&format!("call-{i}"), tool);
        app.update_activity_tool_args(&format!("call-{i}"), args);
    }
    check_frame(
        &format!("{tag}-f2-tools-running"),
        terminal,
        app,
        cfg,
        report,
    );

    for (i, dur) in [(0, 15u64), (1, 24), (2, 12), (3, 33)] {
        finish_tool(app, &format!("call-{i}"), "ok", dur);
    }
    check_frame(&format!("{tag}-f3-some-done"), terminal, app, cfg, report);

    finish_tool(app, "call-4", "Ran 6 tests in 0.402s\nOK", 402);
    finish_tool(app, "call-5", "ok", 39);
    check_frame(&format!("{tag}-f4-all-done"), terminal, app, cfg, report);

    let dom = terminal.backend().buffer().clone();
    pill_bg_byte_check(&dom, cfg);

    app.toggle_newest_activity_group();
    check_frame(&format!("{tag}-f5-expanded"), terminal, app, cfg, report);

    app.start_response_stream();
    app.add_response_chunk(PROSE_3);
    check_frame(&format!("{tag}-f6-streaming"), terminal, app, cfg, report);
    app.complete_response();
    check_frame(&format!("{tag}-f7-done"), terminal, app, cfg, report);
}

/// Round-2 sequence A: restored history — group-less Tool messages
/// carrying raw rev tokens, interleaved with System/User/Assistant
/// messages, exactly as `load_session` restores them today.
fn seq_restore(
    app: &mut KodApp,
    terminal: &mut BenchTerminal,
    cfg: Cfg,
    report: &mut Report,
    tag: &str,
) {
    app.push_system_message(
        "Connected · model google-ai-mode-chat · 84 skill(s) · type /help for commands",
    );
    // Simulated earlier turns, as saved by the old `save_session`:
    // Tool messages whose only content is the rev token (no group).
    for token in [
        "[activity:1:false:None]|Completed:Some(139)",
        "[activity:1:false:None]|Completed:Some(119)",
        "[activity:1:false:None]|Completed:Some(215)",
        "[activity:1:false:None]|Completed:Some(368)",
        "[activity:1:true:Some(0)]|Failed:Some(0)",
        "[activity:1:true:Some(0)]|Failed:Some(0)",
    ] {
        app.add_message(msg(MessageRole::Tool, token.to_string()));
    }
    app.push_system_message("Cancelled.");
    app.push_system_message("Restored 164 message(s) · model google-ai-mode-chat · 84 skill(s)");
    app.add_message(msg(MessageRole::User, DEMO_PROMPT.to_string()));
    check_frame(&format!("{tag}-r0-restored"), terminal, app, cfg, report);
    // Scroll up into the restored history and back: stale rows must
    // not appear when the window moves.
    app.scroll_up(6);
    check_frame(&format!("{tag}-r1-scrolled-up"), terminal, app, cfg, report);
    app.scroll_to_bottom();
    check_frame(
        &format!("{tag}-r2-scrolled-down"),
        terminal,
        app,
        cfg,
        report,
    );
}

/// Text of the input box only (last `input_height_rows` frame rows),
/// so assertions about the input do not trip on the same words in the
/// chat's user message above it.
fn input_box_text(dom: &Buffer, cfg: Cfg, app: &KodApp) -> String {
    let h = cfg.h as usize;
    let input_h = app.input_height_rows(cfg.w) as usize;
    let text = dump_text(dom, cfg.w as usize, h);
    text.lines()
        .skip(h.saturating_sub(input_h))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Round-2 sequence B: the input box — typed prompt (3 visual rows at
/// 120 cols), then cleared after send (hint). The 01b/07 ghosts.
fn seq_input(
    app: &mut KodApp,
    terminal: &mut BenchTerminal,
    cfg: Cfg,
    report: &mut Report,
    tag: &str,
) {
    app.add_message(msg(MessageRole::User, DEMO_PROMPT.to_string()));
    app.set_input(DEMO_PROMPT.to_string());
    check_frame(&format!("{tag}-i0-input-typed"), terminal, app, cfg, report);
    // The typed prompt must appear exactly once, with exactly one
    // cursor block, in the input box rows.
    let dom = terminal.backend().buffer().clone();
    let text = input_box_text(&dom, cfg, app);
    let mut failures = Vec::new();
    if text.matches("python3 -m unittest -v").count() > 1 {
        failures.push("input prompt fragment duplicated in frame".to_string());
    }
    if text.matches('▌').count() > 1 {
        failures.push("more than one input cursor block rendered".to_string());
    }
    content_failures(&format!("{tag}-i0-input-typed"), report, &failures);
    app.clear_input();
    check_frame(
        &format!("{tag}-i1-input-cleared"),
        terminal,
        app,
        cfg,
        report,
    );
    let dom = terminal.backend().buffer().clone();
    let text = input_box_text(&dom, cfg, app);
    let mut failures = Vec::new();
    if text.contains("which fail") || text.contains("Do not modi") {
        failures.push("old prompt text survives in the cleared input box".to_string());
    }
    content_failures(&format!("{tag}-i1-input-cleared"), report, &failures);
}

/// Round-2 sequence D: incremental typing — the 01b/07 input ghost.
/// The live user typed the demo prompt keystroke by keystroke; the
/// box grew 1 -> 2 -> 3 rows and the wrap shifted under the cursor,
/// so intermediate renders left stale fragments (an old row-2
/// "-m unittest ..." + old cursors) on the row the new row-3 now
/// occupies. `seq_input` jumps empty -> full in one frame and never
/// exercises those intermediate wraps. Here we type the prompt and
/// render at every 16 chars AND at every input-height change.
fn seq_type(
    app: &mut KodApp,
    terminal: &mut BenchTerminal,
    cfg: Cfg,
    report: &mut Report,
    tag: &str,
) {
    app.add_message(msg(MessageRole::User, DEMO_PROMPT.to_string()));
    app.set_input_mode(InputMode::Insert);
    let total = DEMO_PROMPT.chars().count();
    let mut last_h = app.input_height_rows(cfg.w);
    for (i, c) in DEMO_PROMPT.chars().enumerate() {
        app.add_char(c);
        let n = i + 1;
        let h = app.input_height_rows(cfg.w);
        if n % 16 == 0 || h != last_h || n == total {
            last_h = h;
            check_frame(&format!("{tag}-t{n:03}"), terminal, app, cfg, report);
            assert_input_clean(terminal, app, cfg, &format!("{tag}-t{n:03}"), report);
        }
    }
    app.clear_input();
    check_frame(&format!("{tag}-t-clear"), terminal, app, cfg, report);
    let dom = terminal.backend().buffer().clone();
    let text = input_box_text(&dom, cfg, app);
    let mut failures = Vec::new();
    if text.contains("which fail") || text.contains("Do not modi") {
        failures.push("old prompt text survives in the cleared input box".to_string());
    }
    content_failures(&format!("{tag}-t-clear"), report, &failures);
}

/// Input-box assertions: exactly one cursor block, and the prompt
/// fragment at most once (a stale intermediate wrap duplicates it).
fn assert_input_clean(
    terminal: &BenchTerminal,
    app: &KodApp,
    cfg: Cfg,
    name: &str,
    report: &mut Report,
) {
    let dom = terminal.backend().buffer().clone();
    let text = input_box_text(&dom, cfg, app);
    let mut failures = Vec::new();
    let cursors = text.matches('▌').count();
    if cursors != 1 {
        failures.push(format!("input cursor count is {cursors}, want 1"));
    }
    if text.matches("python3 -m unittest -v").count() > 1 {
        failures.push("input prompt fragment duplicated in frame".to_string());
    }
    content_failures(name, report, &failures);
}

/// Round-2 sequence C: the live 14:56 structure — prose bubbles and
/// single-step rails interleaved (each prose flush closes the rail, so
/// the next tool opens a new one), then `o` expands the newest rail
/// with a long file-content output body.
fn seq_multi_rail(
    app: &mut KodApp,
    terminal: &mut BenchTerminal,
    cfg: Cfg,
    report: &mut Report,
    tag: &str,
) {
    app.add_message(msg(MessageRole::User, DEMO_PROMPT.to_string()));
    app.begin_generation();

    // Prose burst 1, then the python tool in its own rail.
    app.start_response_stream();
    app.add_response_chunk(PROSE_1);
    app.complete_response();
    app.close_active_activity_group();
    app.record_thinking_step();
    app.start_activity_tool("call-py", "execute_command");
    app.update_activity_tool_args("call-py", "python3 -m unittest -v");
    finish_tool(app, "call-py", "Ran 6 tests in 0.402s\nOK", 291);
    check_frame(&format!("{tag}-m0-rail-python"), terminal, app, cfg, report);

    // Prose burst 2, then the README read in its own rail.
    app.start_response_stream();
    app.add_response_chunk(PROSE_2);
    app.complete_response();
    app.close_active_activity_group();
    app.record_thinking_step();
    app.start_activity_tool("call-readme", "read_file");
    app.update_activity_tool_args("call-readme", "README.md");
    finish_tool(app, "call-readme", "ok", 11);
    check_frame(&format!("{tag}-m1-rail-readme"), terminal, app, cfg, report);

    // Two more reads, each its own rail (prose flushes between them
    // in the live session; here the flush is the empty chunk).
    app.start_response_stream();
    app.add_response_chunk("");
    app.complete_response();
    app.close_active_activity_group();
    app.record_thinking_step();
    app.start_activity_tool("call-calc", "read_file");
    app.update_activity_tool_args("call-calc", "calculator.py");
    finish_tool(app, "call-calc", "ok", 17);
    app.close_active_activity_group();
    app.record_thinking_step();
    app.start_activity_tool("call-utils", "read_file");
    app.update_activity_tool_args("call-utils", "utils.py");
    finish_tool(app, "call-utils", "ok", 23);
    check_frame(
        &format!("{tag}-m2-rails-calc-utils"),
        terminal,
        app,
        cfg,
        report,
    );

    // Final read with a LONG output body, then `o` expands its rail.
    app.close_active_activity_group();
    app.record_thinking_step();
    app.start_activity_tool("call-test", "read_file");
    app.update_activity_tool_args("call-test", "test_calculator.py");
    finish_tool(app, "call-test", TEST_FILE_BODY, 29);
    check_frame(
        &format!("{tag}-m3-rail-test-collapsed"),
        terminal,
        app,
        cfg,
        report,
    );
    app.toggle_newest_activity_group();
    check_frame(
        &format!("{tag}-m4-rail-test-expanded"),
        terminal,
        app,
        cfg,
        report,
    );
    // The expanded trace must list each step exactly once as a trace
    // row (the collapsed header also shows the active label, so the
    // label itself legitimately appears twice in the frame).
    let dom = terminal.backend().buffer().clone();
    let text = dump_text(&dom, cfg.w as usize, cfg.h as usize);
    let mut failures = Vec::new();
    for label in [
        "Reading test_calculator.py",
        "Reading utils.py",
        "Reading calculator.py",
    ] {
        let trace_rows = text
            .lines()
            .filter(|row| (row.contains("├─") || row.contains("└─")) && row.contains(label))
            .count();
        if trace_rows > 1 {
            failures.push(format!(
                "expanded step {label:?} has {trace_rows} trace rows"
            ));
        }
    }
    // A trace row must never share its row with assistant prose.
    for row in text.lines() {
        if row.contains("Reading ") && row.contains("would you like me to") {
            failures.push(format!("trace row overlaps prose: {row:?}"));
        }
        if row.contains("Reading ") && row.contains("Diagnose the root cause") {
            failures.push(format!("trace row overlaps prose: {row:?}"));
        }
    }
    content_failures(&format!("{tag}-m4-rail-test-expanded"), report, &failures);

    // Final answer prose.
    app.start_response_stream();
    app.add_response_chunk(PROSE_3);
    app.complete_response();
    check_frame(
        &format!("{tag}-m5-final-answer"),
        terminal,
        app,
        cfg,
        report,
    );
}

/// Round-2 sequence E: long history + 9-step expanded rail, scrolled
/// mid-viewport - the 03b/06b overlaps. The live turn had 9 tool calls
/// (python + 2x README + 2x calculator + 2x utils + 2x test) in a long
/// (164-message) transcript; the expanded trace + long file-content
/// output body sat mid-viewport while scrolled. `seq_multi_rail`
/// covers the same structure at the bottom of a short transcript only.
fn seq_long(
    app: &mut KodApp,
    terminal: &mut BenchTerminal,
    cfg: Cfg,
    report: &mut Report,
    tag: &str,
) {
    // ~25 short exchanges: the transcript is far taller than the
    // viewport before the demo turn starts.
    for i in 0..25 {
        app.add_message(msg(
            MessageRole::User,
            format!("Question {i}: what does this do?"),
        ));
        app.add_message(msg(
            MessageRole::Assistant,
            "It does the thing you asked, briefly.".to_string(),
        ));
    }
    app.add_message(msg(MessageRole::User, DEMO_PROMPT.to_string()));
    app.begin_generation();
    app.record_thinking_step();
    // One 9-step group, the live 03b shape (durations from the capture).
    let steps: [(&str, &str, u64); 9] = [
        ("execute_command", "python3 -m unittest -v", 291),
        ("read_file", "README.md", 11),
        ("read_file", "README.md", 9),
        ("read_file", "calculator.py", 17),
        ("read_file", "calculator.py", 9),
        ("read_file", "utils.py", 23),
        ("read_file", "utils.py", 29),
        ("read_file", "test_calculator.py", 29),
        ("read_file", "test_calculator.py", 29),
    ];
    for (i, (tool, args, dur)) in steps.iter().enumerate() {
        app.start_activity_tool(&format!("call-{i}"), tool);
        app.update_activity_tool_args(&format!("call-{i}"), args);
        let output = if *tool == "read_file" && args.contains("test_calculator") {
            TEST_FILE_BODY
        } else {
            "ok"
        };
        finish_tool(app, &format!("call-{i}"), output, *dur);
    }
    check_frame(
        &format!("{tag}-l0-nine-collapsed"),
        terminal,
        app,
        cfg,
        report,
    );
    // Expand: trace + long file-content output body, at the bottom.
    app.toggle_newest_activity_group();
    check_frame(
        &format!("{tag}-l1-nine-expanded"),
        terminal,
        app,
        cfg,
        report,
    );
    assert_trace_clean(
        terminal,
        app,
        cfg,
        &format!("{tag}-l1-nine-expanded"),
        report,
    );
    // Scroll up so the expanded rail sits mid-viewport, then back.
    app.scroll_up(10);
    check_frame(
        &format!("{tag}-l2-nine-scrolled-up"),
        terminal,
        app,
        cfg,
        report,
    );
    assert_trace_clean(
        terminal,
        app,
        cfg,
        &format!("{tag}-l2-nine-scrolled-up"),
        report,
    );
    app.scroll_to_bottom();
    check_frame(
        &format!("{tag}-l3-nine-scrolled-down"),
        terminal,
        app,
        cfg,
        report,
    );
    assert_trace_clean(
        terminal,
        app,
        cfg,
        &format!("{tag}-l3-nine-scrolled-down"),
        report,
    );
}

/// Round-2 sequence G: incremental typing over a LONG restored
/// history - the literal 01b shape. `seq_type` types over a 1-message
/// chat (full paint path, no window); the live ghost appeared while
/// the chat held 164 restored messages, i.e. the windowed paint path
/// with the box growing under it.
fn seq_type_long(
    app: &mut KodApp,
    terminal: &mut BenchTerminal,
    cfg: Cfg,
    report: &mut Report,
    tag: &str,
) {
    // Restored history, as in seq_restore, plus a long tail so the
    // transcript is far taller than the viewport (windowed paint).
    app.push_system_message(
        "Connected · model google-ai-mode-chat · 84 skill(s) · type /help for commands",
    );
    for token in [
        "[activity:1:false:None]|Completed:Some(139)",
        "[activity:1:false:None]|Completed:Some(119)",
        "[activity:1:false:None]|Completed:Some(215)",
        "[activity:1:false:None]|Completed:Some(368)",
        "[activity:1:true:Some(0)]|Failed:Some(0)",
        "[activity:1:true:Some(0)]|Failed:Some(0)",
    ] {
        app.add_message(msg(MessageRole::Tool, token.to_string()));
    }
    app.push_system_message("Cancelled.");
    app.push_system_message("Restored 164 message(s) · model google-ai-mode-chat · 84 skill(s)");
    for i in 0..20 {
        app.add_message(msg(
            MessageRole::User,
            format!("Question {i}: what does this do?"),
        ));
        app.add_message(msg(
            MessageRole::Assistant,
            "It does the thing you asked, briefly.".to_string(),
        ));
    }
    // Type the demo prompt incrementally, as in seq_type.
    app.set_input_mode(InputMode::Insert);
    let total = DEMO_PROMPT.chars().count();
    let mut last_h = app.input_height_rows(cfg.w);
    for (i, c) in DEMO_PROMPT.chars().enumerate() {
        app.add_char(c);
        let n = i + 1;
        let h = app.input_height_rows(cfg.w);
        if n % 16 == 0 || h != last_h || n == total {
            last_h = h;
            check_frame(&format!("{tag}-u{n:03}"), terminal, app, cfg, report);
            assert_input_clean(terminal, app, cfg, &format!("{tag}-u{n:03}"), report);
        }
    }
    app.clear_input();
    check_frame(&format!("{tag}-u-clear"), terminal, app, cfg, report);
    let dom = terminal.backend().buffer().clone();
    let text = input_box_text(&dom, cfg, app);
    let mut failures = Vec::new();
    if text.contains("which fail") || text.contains("Do not modi") {
        failures.push("old prompt text survives in the cleared input box".to_string());
    }
    content_failures(&format!("{tag}-u-clear"), report, &failures);
}

/// Round-2 sequence F: nine SEPARATE single-step rails in a long
/// transcript, scrolled - the literal 03b shape. Each tool call is
/// its own group (the group is closed after each tool), so the screen
/// shows nine stacked collapsed headers; `seq_long` instead builds
/// one 9-step group, whose trace rows render cleanly.
fn seq_long2(
    app: &mut KodApp,
    terminal: &mut BenchTerminal,
    cfg: Cfg,
    report: &mut Report,
    tag: &str,
) {
    for i in 0..25 {
        app.add_message(msg(
            MessageRole::User,
            format!("Question {i}: what does this do?"),
        ));
        app.add_message(msg(
            MessageRole::Assistant,
            "It does the thing you asked, briefly.".to_string(),
        ));
    }
    app.add_message(msg(MessageRole::User, DEMO_PROMPT.to_string()));
    app.begin_generation();
    let steps: [(&str, &str, u64); 9] = [
        ("execute_command", "python3 -m unittest -v", 291),
        ("read_file", "README.md", 11),
        ("read_file", "README.md", 9),
        ("read_file", "calculator.py", 17),
        ("read_file", "calculator.py", 9),
        ("read_file", "utils.py", 23),
        ("read_file", "utils.py", 29),
        ("read_file", "test_calculator.py", 29),
        ("read_file", "test_calculator.py", 29),
    ];
    for (i, (tool, args, dur)) in steps.iter().enumerate() {
        app.record_thinking_step();
        app.start_activity_tool(&format!("call-{i}"), tool);
        app.update_activity_tool_args(&format!("call-{i}"), args);
        finish_tool(app, &format!("call-{i}"), "ok", *dur);
        app.close_active_activity_group();
    }
    check_frame(&format!("{tag}-n0-nine-rails"), terminal, app, cfg, report);
    assert_trace_clean(terminal, app, cfg, &format!("{tag}-n0-nine-rails"), report);
    app.scroll_up(10);
    check_frame(
        &format!("{tag}-n1-nine-rails-up"),
        terminal,
        app,
        cfg,
        report,
    );
    assert_trace_clean(
        terminal,
        app,
        cfg,
        &format!("{tag}-n1-nine-rails-up"),
        report,
    );
    app.scroll_to_bottom();
    check_frame(
        &format!("{tag}-n2-nine-rails-down"),
        terminal,
        app,
        cfg,
        report,
    );
    assert_trace_clean(
        terminal,
        app,
        cfg,
        &format!("{tag}-n2-nine-rails-down"),
        report,
    );
}

/// Trace assertions shared by the expanded-rail frames: the 03b
/// garbling, where one visual row carries two steps' durations and
/// chevrons ("Reading README.md · 11ms ⌄ms ⌄9ms ⌄"). A clean trace
/// or header row has at most one duration and at most one chevron.
/// (Counting rows per label is wrong here: the live turn legitimately
/// has two README / calculator / utils / test steps each.)
fn assert_trace_clean(
    terminal: &BenchTerminal,
    app: &KodApp,
    cfg: Cfg,
    name: &str,
    report: &mut Report,
) {
    let dom = terminal.backend().buffer().clone();
    let text = dump_text(&dom, cfg.w as usize, cfg.h as usize);
    let mut failures = Vec::new();
    for row in text.lines() {
        let is_trace = row.contains("├─") || row.contains("└─");
        let is_header = row.contains('⌄') || row.contains('⌃');
        if !is_trace && !is_header {
            continue;
        }
        let chevrons = row.matches('⌄').count() + row.matches('⌃').count();
        if chevrons > 1 {
            failures.push(format!("row has {chevrons} chevrons: {row:?}"));
        }
        // Durations render as "· 11ms"; the labels here never contain
        // "ms", so more than one hit means two steps on one row.
        let durations = row.matches("ms").count();
        if durations > 1 {
            failures.push(format!("row has {durations} durations: {row:?}"));
        }
        if row.contains("would you like me to") || row.contains("Diagnose the root cause") {
            failures.push(format!("trace row overlaps prose: {row:?}"));
        }
    }
    content_failures(name, report, &failures);
}

/// Round-2 sequence P: session persistence round-trip — a group saved
/// by `save_session` must come back via `load_session` and render as
/// a rail, never as a raw rev token.
fn seq_persist(terminal: &mut BenchTerminal, cfg: Cfg, report: &mut Report, tag: &str) {
    let state_dir = format!("{OUT_DIR}/state-{tag}");
    let _ = std::fs::remove_dir_all(&state_dir);
    std::fs::create_dir_all(&state_dir).expect("mkdir state dir");
    // SAFETY: single-threaded bench; no other thread reads the env here.
    unsafe { std::env::set_var("KOD_TUI_STATE_DIR", &state_dir) };
    let mut app = KodApp::new();
    app.add_message(msg(MessageRole::User, DEMO_PROMPT.to_string()));
    app.begin_generation();
    app.record_thinking_step();
    app.start_activity_tool("call-0", "read_file");
    app.update_activity_tool_args("call-0", "README.md");
    finish_tool(&mut app, "call-0", "ok", 24);
    app.start_activity_tool("call-1", "execute_command");
    app.update_activity_tool_args("call-1", "python3 -m unittest -v");
    finish_tool(&mut app, "call-1", "Ran 6 tests in 0.402s\nOK", 402);
    app.save_session();
    // Fresh app, same state dir: load must restore messages AND groups.
    let mut restored = KodApp::new();
    let n = restored.load_session();
    let mut failures = Vec::new();
    if n == 0 {
        failures.push("load_session restored 0 messages".to_string());
    }
    if restored
        .messages()
        .iter()
        .filter(|m| m.role == MessageRole::Tool)
        .count()
        == 0
    {
        failures.push("no Tool message restored".to_string());
    }
    content_failures(&format!("{tag}-p0-persist"), report, &failures);
    check_frame(
        &format!("{tag}-p0-restored-rail"),
        terminal,
        &restored,
        cfg,
        report,
    );
    let _ = std::fs::remove_dir_all(&state_dir);
}

fn run_at(cfg: Cfg, tag: &str) -> Report {
    let mut report = Report::default();
    println!("=== WIDTH {} HEIGHT {} ===", cfg.w, cfg.h);
    {
        let mut app = KodApp::new();
        let mut terminal = new_terminal(cfg);
        seq_round1(
            &mut app,
            &mut terminal,
            cfg,
            &mut report,
            &format!("{tag}1"),
        );
    }
    {
        let mut app = KodApp::new();
        let mut terminal = new_terminal(cfg);
        seq_restore(
            &mut app,
            &mut terminal,
            cfg,
            &mut report,
            &format!("{tag}r"),
        );
    }
    {
        let mut app = KodApp::new();
        let mut terminal = new_terminal(cfg);
        seq_input(
            &mut app,
            &mut terminal,
            cfg,
            &mut report,
            &format!("{tag}i"),
        );
    }
    {
        let mut app = KodApp::new();
        let mut terminal = new_terminal(cfg);
        seq_multi_rail(
            &mut app,
            &mut terminal,
            cfg,
            &mut report,
            &format!("{tag}m"),
        );
    }
    {
        let mut app = KodApp::new();
        let mut terminal = new_terminal(cfg);
        seq_type(
            &mut app,
            &mut terminal,
            cfg,
            &mut report,
            &format!("{tag}t"),
        );
    }
    {
        let mut app = KodApp::new();
        let mut terminal = new_terminal(cfg);
        seq_long(
            &mut app,
            &mut terminal,
            cfg,
            &mut report,
            &format!("{tag}L"),
        );
    }
    {
        let mut app = KodApp::new();
        let mut terminal = new_terminal(cfg);
        seq_long2(
            &mut app,
            &mut terminal,
            cfg,
            &mut report,
            &format!("{tag}N"),
        );
    }
    {
        let mut app = KodApp::new();
        let mut terminal = new_terminal(cfg);
        seq_type_long(
            &mut app,
            &mut terminal,
            cfg,
            &mut report,
            &format!("{tag}U"),
        );
    }
    {
        let mut terminal = new_terminal(cfg);
        seq_persist(&mut terminal, cfg, &mut report, &format!("{tag}p"));
    }
    report
}

fn main() {
    std::fs::create_dir_all(OUT_DIR).expect("mkdir repro dir");
    let mut total = Report::default();
    for (cfg, tag) in [
        (Cfg { w: 144, h: 44 }, "w144"),
        (Cfg { w: 120, h: 44 }, "w120"),
        // The live Zed pane measures ~94 columns (screenshots
        // 2026-11-27 14:56): the rail header is tight there and the
        // demo prompt wraps to 3 input rows.
        (Cfg { w: 94, h: 44 }, "w94"),
    ] {
        let r = run_at(cfg, tag);
        total.ghosts += r.ghosts;
        total.scroll_mismatch += r.scroll_mismatch;
        total.content_failures += r.content_failures;
    }
    println!("TOTAL GHOST CELLS: {}", total.ghosts);
    println!("TOTAL SCROLL MISMATCHES: {}", total.scroll_mismatch);
    println!("TOTAL CONTENT FAILURES: {}", total.content_failures);
    if total.ghosts == 0 && total.scroll_mismatch == 0 && total.content_failures == 0 {
        println!("RAIL REPRO: CLEAN");
    } else {
        println!("RAIL REPRO: DIRTY — see failures above");
    }
}
