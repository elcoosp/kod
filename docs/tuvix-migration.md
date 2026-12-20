
# Mission: Migrate `kod-tui` from `ratatui` to `elcoosp/tuvix` & Benchmark Before vs. After

You are leading the full migration of `crates/kod-tui` from `ratatui` (`0.30.x`) + `crossterm` to **`tuvix`** (`git = "https://github.com"`, crate `tuvix`). Your goal is zero functional regressions, preservation of the **Violet Obsidian TUI** design system (including the interlocking Powerline capsule pill rail ``/``, syntax-highlighted unified diffs, and all modals), plus unlocking `tuvix`'s architectural advantages and delivering a **comprehensive benchmark report with concrete numbers**.

---

## Phase 1: Baseline Benchmarks (Capture Before Touching `Cargo.toml`)
Before modifying any code, record reproducible baseline metrics for `ratatui` in `/tmp/kod_tui_bench_before.txt`:
1. **Binary Size & Dependency Footprint:**
   - Run `cargo build --release -p kod-cli` and record exact binary size (`stat -f%z target/release/kod`), cold/incremental compile times (`cargo check -p kod-tui`), and `cargo tree -p kod-tui | wc -l`.
2. **Render & Layout Micro-Benchmarks (Criterion or `std::time::Instant` harness in `crates/kod-tui/benches/`):**
   - Measure **full-transcript frame render time** (`144x44` buffer) across:
     - **Idle tick** (spinner/status bar update on a 500-message transcript).
     - **Streaming token burst** (1,000 incremental `ResponseChunk` appends + re-renders).
     - **Active tool rail + expanded trace tree** (20 steps with `Vitest`/`ESLint`/`Go` Nerd Font badges + syntax-highlighted unified diff).
     - **Modal overlay render** (Approval modal / Command Palette over a populated 200-message chat).
   - Measure **diff bytes emitted to terminal backend** per frame (idle frame bytes, single-pill status update bytes, full-scroll frame bytes) and **peak RSS memory** (`getrusage` / `/usr/bin/time -l`).
   - Run `cargo test -p kod-tui --lib` and record exact test count + wall-clock runtime.

---

## Phase 2: Dependency & Core Adapter Migration (`Cargo.toml` → `elcoosp/tuvix`)
1. **Update Workspace & Crate Dependencies:**
   - Replace `ratatui`, `ratatui-core`, `ratatui-widgets`, `ratatui-crossterm`, `ratatui-macros` with `tuvix = { git = "https://github.com" }` (inspect `elcoosp/tuvix` `Cargo.toml` / `crates/tuvix` to pull the exact facade crate and features).
   - Remove unused `ratatui` / `crossterm` duplicate glue where `tuvix`'s terminal backend (`CrosstermBackend` / `Terminal`) supersedes it.
2. **Migrate Core Primitives (`theme.rs`, `highlight.rs`, `markdown.rs`, `render_cache.rs`):**
   - Port `Theme` (`Violet Obsidian` `#0F1117` / `#161922` / `#7C3AED` / `#8B5CF6` / `#34D399` / `#38BDF8`) to `tuvix::style::{Color, Modifier, Style}`.
   - Port `syntect` token-to-style mapping in `highlight.rs` to `tuvix::style::Style`.
   - Port `Line`, `Span`, `Text`, and `Rect` usages in `markdown.rs` and `render_cache.rs` to `tuvix`'s `Buffer`, `Span`, `Line`, and `FrameJournal` dirty-band tracking.

---

## Phase 3: Widget & Overlay Migration (Exploiting `tuvix` Native Capabilities)
Migrate every widget in `crates/kod-tui/src/ui/` cleanly—do **not** write a thin Ratatui shim; use `tuvix`'s native strengths:
1. **`ui/activity_rail.rs` + `HitMap` Interactive Pills:**
   - Render the interlocking Powerline capsule pills (`\u{e0b6}` / `\u{e0b4}`) and expanded trace drawer onto `tuvix::buffer::Buffer`.
   - Register each visible pill's `Rect` in `tuvix`'s **`HitMap` / `MouseMap`** so **clicking any pill (`+N`, `Vitest`, `ESLint`, `Go`, `Thinking`) directly selects and expands that step** in the trace drawer!
2. **`ui/chat.rs`, `ui/header.rs`, `ui/status.rs`, `ui/input.rs`:**
   - Port `ChatWidget` (`▎ you` frameless bar, `╭─ ✦ kod ─╮` frame, embedded unified diff cards with line numbers, and empty launchpad), `HeaderWidget`, `StatusWidget`, and `InputWidget` (`TextArea` / cursor rendering).
3. **`SurfaceStack` + `Overlay` for Modals (`approval.rs`, `palette.rs`, `question.rs`, `help.rs`, `completions.rs`, `agent_panel.rs`):**
   - Replace manual modal clearing and z-order drawing with `tuvix`'s **`SurfaceStack` + `Overlay` + `place`** so wide-glyph pair repair underneath popups is automatic and `Esc` cleanly pops the top surface via `close_top()`.
4. **Cooperative `Scheduler` & `CancellationToken` in `main_loop.rs`:**
   - Wire `tuvix`'s cooperative frame cancellation (`draw_cancellable`) so incoming keystrokes (`Esc` cancel, typing while streaming) immediately preempt in-flight frame renders with zero wasted terminal I/O.

---

## Phase 4: Verification & Post-Migration Benchmark Report
1. **Verify Everything:**
   - Run `cargo clippy -p kod-tui --all-targets -- -D warnings` (zero warnings).
   - Run `cargo test -p kod-tui` (ensure all 438+ unit & integration tests pass, plus add `HitMap` pill-click and `SurfaceStack` overlay tests).
   - Run `cargo install --path crates/kod-cli --force`.
2. **Re-run Identical Benchmarks (`/tmp/kod_tui_bench_after.txt`) & Output Final Comparison Table:**
   - Present a side-by-side **Markdown Comparison Table (`Ratatui 0.30` vs. `tuvix`)** covering:
     - Idle frame render latency (`µs` / `ns`) & diff bytes emitted (`B/frame`)
     - Streaming 1,000-chunk burst total time & p99 frame time
     - Active 20-step pill rail + unified diff render time
     - Modal overlay render time + wide-glyph repair correctness
     - Input-preemption latency (`Esc` / keypress during heavy render)
     - Release binary size (`MB`), dependency count, and peak RSS (`MB`)
     - Highlight the exact speedup multipliers (`Nx faster`, `% fewer bytes emitted`, `% smaller binary`).
