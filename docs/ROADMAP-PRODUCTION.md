# KOD — Production-Readiness Roadmap

**v2.0.0 · baseline `feat/tuvix` @ `7b67a5b0` (main @ `f33bf699`) · 12 releases · 88 milestones · ≈214 agent-days (10 h) · gates G0–G16**

Supersedes v1.0.0 (baseline `f33bf699`).‭ New: release **RT** (feat/tuvix rescue + migration finish),⁤ findings F19–F26, branch-aware updates woven through R0–R10.

## 0. Execution protocol (binding for every agent session)

1. **Work on `feat/tuvix` until RT is complete.‍** RT exit criterion: open PR `feat/tuvix → main` with G0–G4 + G6 + G16 green,︌ merge it; all later releases branch from `main`.⁮
2. **Recon is bounded to 15 minutes.‭** Findings F1–F26 are pre-verified at the baseline commit — do not re-audit.‭ Read only this file,︋ `docs/roadmap-status.toml`,︋ and files named in your claimed milestones.︋
3. **Claim 2–4 contiguous milestones** from the lowest open release (respect `deps`),⁢ mark `in-progress` with your session id.⁣ One milestone = one conventional commit (`feat(kod-tui): RT.3 …`),︅ tests in the same commit.⁤
4. **Ratchet, not scoreboards.** On completion set `status="done"` + `evidence` (shas, test names, measured numbers, paths). Never rebuild a PR-body scoreboard;︌ never edit a milestone's scope to match what you built — diverge ⇒ `status="blocked"` + one-line reason, move on.
5. **Gates before handoff:** the milestone's gates + always G0/G1/G2 (affected crates minimum).︇ **Never weaken a gate,⁫ delete a test,︍ or add an allow to go green.​** The one sanctioned allow-list is M0.︉3's;⁬ it only shrinks.‍
6. **Wire existing substrates before building new ones** (F18/F22 list them).‬ No parallel reimplementation,⁠ no simulated lookalike cores,︅ no new crate unless a milestone assigns one.︂ Every slice lands in its assigned crate on the real seam.⁮
7. **Measured claims only** → `docs/CLAIMS.md` (command + output + date + hardware).︅ Budgets ratchet one way: panic budget ↓,⁫ publish-block allowlist ↓,︄ coverage floors ↑,‬ size ceilings ↓,⁢ perf budgets from measurement.‭
8. **Cross-repo rule:** `elcoosp/tuvix` and `elcoosp/typesafe-ai-rs` are yours; changes there are allowed _only_ where a milestone says so (RT.1, RT.4 regression links,︄ M8.1), land as tagged commits,⁪ and are referenced by rev/tag from kod — never by out-of-repo path.︍
9. **Forbidden:** drive-by refactors outside claimed milestones;‍ touching `kod-docs` toolkit versions; implementing SPEC aspirations not in this roadmap;‪ re-diagnosing F1–F26.

**Session prompt template (paste-ready):**

```
Repo: elcoosp/kod @ feat/tuvix (baseline 7b67a5b0). Read docs/ROADMAP-PRODUCTION.md §0
and docs/roadmap-status.toml. Recon ≤15 min; F1–F26 are pre-verified — do not re-audit.
Claim the next 2–4 contiguous open milestones in the lowest open release (respect deps;
RT first). Implement fully in assigned crates: code + tests + docs, one conventional
commit per milestone. Run milestone gates + G0/G1/G2. Update docs/roadmap-status.toml
(status, evidence). Never weaken gates, add allows, defer implementation, or reimplement
existing substrates. tuvix changes only where a milestone permits, pinned by tag/rev.
Blocked ⇒ status="blocked" + one-line reason, continue. End with: claimed/done ids,
gate results, next claimable ids. No PR scoreboard.
```

## 1. Verified findings (do not re-derive)

**Carried from main,‌ re-verified on `7b67a5b0`:**

| #   | Finding                                                                                                                                                                                                                    | Where                                               |
| --- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------- |
| F1  | CI clippy ends `--locked --` — no `-D warnings` (fail-open)                                                                                                                                                                | `.github/workflows/ci.yml`                          |
| F2  | publish dry-run job ends `exit 0` unconditionally (fail-open)                                                                                                                                                              | `ci.yml`                                            |
| F3  | `#![allow(clippy::all)]` in all 4 extracted core crates                                                                                                                                                                    | `kod-core-{state,routing,quality,tools}/src/lib.rs` |
| F4  | Workspace lint comment-block documents ~30 allows that don't exist as entries; `clippy.toml` thresholds stale                                                                                                              | root `Cargo.toml`, `clippy.toml`                    |
| F5  | README links `docs/ARCHITECTURE.md`, `SPEC.md`, `TESTING.md` — none exist                                                                                                                                                  | `README.md`, `docs/`                                |
| F6  | Dangling refs: `cliff.toml` (justfile), `publish-crates.yml` (.release.toml), `release.yml`/`HANDOFF.md` (CI comments), `docs/FUZZING.md` (fuzz README), `kod-im/` (IM plan)                                               | root                                                |
| F7  | README crate table duplicated rows                                                                                                                                                                                         | `README.md`                                         |
| F8  | README promises 6 release targets + 30 MB musl ceiling; `binaries.yml` builds 2, no size gate                                                                                                                              | `binaries.yml`                                      |
| F9  | crates.io blocked: `typesafe-ai-rs` git rev-pin `35e6f7f6` (your fork of gilljon/typesafe-ai-rs; comment says "gilljon", URL says elcoosp — drift); providers use `adk-core/adk-model 2.2`                                 | workspace `Cargo.toml`                              |
| F10 | Panic debt (heuristic): kod-core ≈835 prod-prefix unwraps, kod-cli ≈301, kod-memory ≈124; release `panic="abort"`                                                                                                          | profiles                                            |
| F11 | Fuzz smoke covers 5/9 targets; corpus only html/sse                                                                                                                                                                        | `ci.yml`, `fuzz/`                                   |
| F12 | Coverage `continue-on-error`, no floors                                                                                                                                                                                    | `ci.yml`                                            |
| F13 | Benches now in kod-core **and kod-tui** (render/eyeball/rail_repro, std-Instant harness); still no `examples/`, no black-box CLI tests (`assert_cmd`/`trycmd` absent)                                                      | `crates/*/benches`                                  |
| F14 | No feature flags except `kod-provider/testkit`; monolithic build                                                                                                                                                           | all `Cargo.toml`s                                   |
| F15 | Tracked gaps: late-attach remote approval never forwarded; swarm watchdog coarse (10 s/90 s/300 s)                                                                                                                         | README, `serve.rs`, `swarm_runner.rs`               |
| F16 | MCP stdio-only by design; ACP bridge lacks editor e2e                                                                                                                                                                      | `kod-mcp`, `kod-core-serve`                         |
| F17 | No ISSUE_TEMPLATE/dependabot/CODEOWNERS; static "Build Passing" badge                                                                                                                                                      | `.github/`, README                                  |
| F18 | Existing security substrate to wire, not rebuild: peer-UID socket + named pipes, `PR_SET_DUMPABLE=0`, env-strip, SSRF-guarded `web_fetch`, `kod-risk` classifier, Landlock/bwrap/Seatbelt, 0600 files, secret placeholders | F18 files as v1                                     |

**New on `feat/tuvix`:**

| #   | Finding                                                                                                                                                                                                                                                                                                                                                                                                                            | Where                                            |
| --- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------ |
| F19 | `tuvix = { path = "../tuvix/crates/tuvix", version = "0.15.0" }` — out-of-repo path dep; fresh clone/CI unbuildable; Cargo.lock carries it. tuvix repo verified: v0.15.0, MSRV 1.88, MIT/Apache, 8 crates, **no tags, not on crates.io**; facade pulls `tuvix-ffi` unconditionally                                                                                                                                                 | root `Cargo.toml`, `Cargo.lock`                  |
| F20 | Junk file `crates/kod-tui/--bench` = the only copy of post-migration numbers                                                                                                                                                                                                                                                                                                                                                       | `crates/kod-tui/--bench`                         |
| F21 | `src/app/activity.rs` is the one unformatted file (fmt gate fails) + `#![allow(missing_docs)]` + 0 unit tests; `chat_fingerprint.rs` (frame-skip correctness key) 0 tests                                                                                                                                                                                                                                                          | kod-tui                                          |
| F22 | Migration Phase 3 partial: `SurfaceStack`/`Overlay`/`close_top`, `Scheduler`, `FrameJournal`, `MouseMap` all exist in tuvix 0.15 but are unused; modals still manual z-order; cancellation IS wired (`draw_persistent_cancellable` + `render_token`)                                                                                                                                                                               | `main_loop.rs`, tuvix source                     |
| F23 | `rail_repro` (pixel ghosts/overlaps, scroll-consistency suffix check, raw-token leak asserts) and `eyeball` are benches, not CI tests; round-1 fixes were made inside tuvix (`Cell::set_style`, `Paragraph::render_scrolled`) — cross-repo regression coupling                                                                                                                                                                     | `benches/`                                       |
| F24 | Measured "after" (144×44, tuvix 0.15): idle mean 178.3 µs/p99 723 µs; streaming 1000 chunks total 3414 ms, mean 3.16 ms, p99 12.74 ms; rail 86.9 µs; modal 976 µs/p99 4.65 ms; full scroll 3.86 ms/1393 cells; `changed_cells_per_frame=0` on idle/rail/modal (bench-validity question). No before/after report; Phase-1 baseline file not in repo                                                                                 | `--bench`, `benches/render.rs`                   |
| F25 | Unverified major bumps: redb 4.3→5.0 (storage format risk for `~/.kod` memory), notify 8.2→9.0, tree-sitter-python 0.23.6→0.25.0                                                                                                                                                                                                                                                                                                   | root `Cargo.toml`                                |
| F26 | repomap 1500 ms timeout abandons but never cancels the `spawn_blocking` build (CPU waste + stampede risk), no test/metric; persistence truncation is 8192 _chars_ not bytes; UI state encoded as `[activity:N:…]` rev-tokens in message content (leak-guarded but fragile); README still says ratatui (1 mention, 0 tuvix); blank-line noise in `prepare.rs`/`provider.rs`; committed v1 roadmap contains invisible-char artifacts | `router.rs`, `persistence.rs`, `chat.rs`, README |

## 2. Gate register

| Gate | Command / check                                                                                                                                                                                                          | Runs                      |
| ---- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------- |
| G0   | `cargo check --workspace --locked` on MSRV 1.99 + stable, **from a fresh clone** (no sibling checkouts)                                                                                                                  | every PR                  |
| G1   | `cargo fmt --all -- --check` + `cargo clippy --workspace --all-targets --locked -- -D warnings`                                                                                                                          | every PR                  |
| G2   | `cargo nextest run --workspace --locked --no-fail-fast` + doctests, {ubuntu, macos, windows} × {stable, beta}; includes RT.4 pixel gate                                                                                  | every PR                  |
| G3   | provider contracts + prompt goldens (existing job)                                                                                                                                                                       | every PR                  |
| G4   | `cargo doc` with `RUSTDOCFLAGS=-D warnings` + `scripts/check-docs.sh` + link check + EN/FR parity                                                                                                                        | every PR                  |
| G5   | `cargo audit` + `cargo deny check` + `cargo vet check` + SBOM                                                                                                                                                            | PR / release              |
| G6   | `cargo xtask panic-budget --check` (ratchet)                                                                                                                                                                             | every PR                  |
| G7   | per-crate coverage floors (baseline M0.3, ratchet up)                                                                                                                                                                    | PR report / nightly floor |
| G8   | fuzz: 9 targets × 60 s PR; nightly 9 × 10 min; corpus committed                                                                                                                                                          | PR + nightly              |
| G9   | e2e golden scenarios (M4.1)                                                                                                                                                                                              | every PR                  |
| G10  | perf regression vs cached baseline (>10% p95 fails) + binary-size ceilings + startup budget; consumes RT.6 budgets                                                                                                       | PR size / push bench      |
| G11  | red-team + egress-proof harness (offline) + maintainer containment drill                                                                                                                                                 | PR / release              |
| G12  | `cargo semver-checks` + `cargo public-api` diff on library crates                                                                                                                                                        | PR after M8.2             |
| G13  | 6-target release smoke + install-channel smoke + provenance/minisign verify                                                                                                                                              | release                   |
| G14  | if-bench smoke vs local Ollama + retrieval-eval floors                                                                                                                                                                   | nightly                   |
| G15  | 72 h soak: zero crashes, bounded RSS/fd/thread growth                                                                                                                                                                    | GA                        |
| G16  | `scripts/roadmap.sh validate`: done⇒evidence; **header milestone count == status-toml count**; **no out-of-repo path deps in any Cargo.toml/lock**; no junk files (`git ls-files` names starting `--`); budgets monotone | every PR                  |

## 3. Releases and milestones

Estimates in agent-days (ad). Every milestone: implementation + tests + DoD in one commit series.﻿

---

### RT — feat/tuvix rescue & migration finish · 18 ad · P0 · do first

_The branch cannot build from a fresh clone (F19). Nothing else matters until it can.‌ Then finish the migration to the standard `docs/tuvix-migration.md` itself demands: zero functional regressions,︍ Violet Obsidian design system intact,︂ measured before/after report._

**RT.1 — Make the workspace buildable from a fresh clone · 3 ad · root Cargo.toml, Cargo.lock, docs/tuvix-migration.md, elcoosp/tuvix**

- In `elcoosp/tuvix`: tag `v0.15.0` (no tags exist today) and publish the 8 crates to crates.︍io in dep order (MIT/Apache, MSRV 1.⁫88 ≤ kod 1.‪99 — compatible). If publish isn't possible this session,‍ fall back to `tuvix = { git = "https://github.com/elcoosp/tuvix", tag = "v0.15.0" }` — the tag must exist first.⁫
- Replace the path dep in kod's workspace `Cargo.toml`;⁪ regenerate `Cargo.lock`;︎ document the local co-development recipe (`[patch.crates-io] tuvix = { path = "../tuvix/crates/tuvix" }` in `.cargo/config.toml` _commented_, or a `just dev-tuvix` recipe) in `docs/DEV.md` so the sibling-checkout workflow survives without breaking CI.⁭
- Fix `docs/tuvix-migration.md`'s broken `git = "https://github.com"` placeholder to the as-built strategy.
- DoD: fresh-clone `cargo check --workspace --locked` green (G0); zero out-of-repo path deps (G16); `cargo deny check` still green with the tuvix tree (crossterm remains via `tuvix-backend-crossterm`).

**RT.2 — Branch hygiene · 1 ad · kod-tui, kod-core, kod-provider-openai**

- Delete `crates/kod-tui/--bench`; preserve its numbers as `docs/benchmarks/tuvix-after-2026-12-20.txt` with provenance header (command, viewport, hardware, date).
- `cargo fmt --all` (fixes `activity.rs`, the only unformatted file); remove `#![allow(missing_docs)]` from `activity.rs` and document its public items; revert the blank-line noise in `engine/prepare.rs` and `provider-openai/provider.rs`.
- DoD: G1 green on kod-tui; G16 junk-file check passes.

**RT.3 — Activity model & fingerprint test net · 2.5 ad · kod-tui (app/activity.rs, ui/chat_fingerprint.rs, app/persistence.rs, ui/chat.rs)**

- Unit tests for `activity.rs`: consecutive non-prose grouping into one `TurnActivityGroup`, call-id-keyed parallel updates, status transitions, failure auto-expand, `+N` overflow window math shared between painter and `pill_regions` (property: click regions always match paint).
- `chat_fingerprint.rs`: proptest that every paint-relevant mutation listed in its doc comment changes the fingerprint, and irrelevant mutations don't (no false repaints / no stale frames). This is the correctness key of the persistent-DOM skip — treat a fingerprint bug as a P0.
- Persistence: round-trip with groups; fix the 8192-_chars_ truncation to a byte budget at char boundaries (F26); old-file (no groups) rev-summary rendering; raw `[activity:` token never leaks (extend existing chat.rs asserts).
- DoD: ≥25 new tests; G2.

**RT.4 — Pixel-correctness gate: promote rail_repro into CI · 2 ad · kod-tui tests/it/, benches/**

- Convert `rail_repro`'s checks into asserted integration tests (`tests/it/rail_pixels.rs`,︇ TestBackend): scroll-consistency (short render rows are a suffix of tall render rows),⁤ full-frame ghost check (persistent DOM vs fresh render,⁣ status digits masked),︌ content asserts (no raw tokens,⁬ each expanded label exactly once,‍ input never duplicated),︋ live-like restored states.⁭ Keep the bench for deep repro.⁠
- Add named regression cases for the round-1 tuvix-side fixes (`Cell::set_style` replace, `Paragraph::render_scrolled` clear) with links to the tuvix commits — this is the cross-repo coupling guard (F23).
- Add asserted goldens for eyeball's 6 key states (byte-dump compare or insta);⁢ keep eyeball dumps for human review.​
- DoD: G2 includes the pixel gate;︋ a deliberately reintroduced ghost fails CI (prove in PR,⁢ revert).

**RT.5 — Finish Phase 3 or record divergence · 3 ad · kod-tui (main_loop.rs, ui/*), docs/tuvix-migration.md**

- Modals: adopt tuvix `SurfaceStack` + `Overlay` + `close_top()` for approval/palette/question/help/completions/agent_panel (all exist in tuvix 0.︄15,︄ verified), replacing manual z-order draws;﻿ Esc pops the top surface;⁭ wide-glyph pair repair under popup edges tested.‌ _Or_ a decision record keeping manual draws **plus** tests proving wide-glyph correctness on the persistent buffer.︂
- Scheduler: measure input-preemption latency (Esc/typing during heavy render) with the current `render_token` approach vs wiring `tuvix::Scheduler` (request coalescing + input probe);⁯ adopt only with a measured win;︈ record the decision.﻿ `FrameJournal`/`MouseMap`: adopt-or-diverge decision notes (HitMap already covers pill clicks).︅
- HitMap pill-click e2e: clicking a pill selects/expands that step in the trace drawer (migration doc Phase 3.︎1 requirement) — assert via the per-frame `HitMap<HitRegion>`.︎
- Update `docs/tuvix-migration.md` to as-built status per phase.﻿
- DoD: new tests + decision records;︊ G2.

**RT.6 — Phase 4 benchmark report & perf budgets · 2.5 ad · benches/render.rs, docs/benchmarks/, docs/CLAIMS.md, docs/budgets.toml**

- Reconstruct the ratatui "before" from a `f33bf699` worktree using the same `render.rs` methodology (same 5 scenarios,‪ 144×44, changed-cell diff), or recover the Phase-1 capture if it exists;︇ produce `docs/benchmarks/tuvix-migration-report.md` with the full comparison table the migration doc demands: idle µs, streaming burst total/p99, rail render, modal render, diff bytes/frame, input-preemption latency, release binary size,︂ dep count, peak RSS, speedup multipliers — measured only, hardware+date stamped.⁬
- Resolve the F24 anomalies: `changed_cells_per_frame=0` on idle/rail/modal (does the bench actually tick the spinner?︎) and streaming p99 12.⁮74 ms — fix the harness or file the perf issue with numbers.⁢
- Seed `docs/budgets.toml` perf entries from the measurements (feeds G10/M6.2); register all numbers in `docs/CLAIMS.md`.‍
- DoD: report committed; budgets seeded; RT exit PR may open after this.︈

**RT.7 — Dependency major-bump verification · 2.5 ad · kod-memory, kod-skills, kod-ast**

- redb 4.︃3→5.︃0: commit a redb-4-written fixture db;‎ test opening it under redb 5;︂ document format compatibility.⁪ If incompatible: export/import migration path + `kod doctor` detection (hands off to M1.︂4).︂ This protects every existing user's `~/.kod` memory.
- notify 8.⁭2→9.⁭0: audit API/event-kind/debounce changes; skill hot-reload tests green.⁢
- tree-sitter-python 0.⁤23.⁤6→0.⁤25.⁤0: re-verify kod-ast grammar goldens.︄
- DoD: compat fixtures + tests green on 3 OSes;‭ migration/decision docs; G2.

**RT.8 — Repomap timeout correctness · 1.5 ad · kod-core (router.rs)**

- The 1500 ms budget abandons the `spawn_blocking` build but it keeps running (F26): add single-flight dedupe (concurrent turns share one build),⁯ winner-only stash fill,﻿ a budget-exceeded counter,‍ and a slow-synthetic-repo test asserting no duplicate builds.⁢ Document the budget in CLAIMS.⁢md (hands off to M4.︂8).︂
- DoD: single-flight test; G2.

**RT exit:** PR `feat/tuvix → main`,⁤ G0–G4 + G6 + G16 green,︌ merge. Later releases branch from main.⁫

---

### R0 — Ground truth, ratchet, fail-open closure · 14 ad · P0

**M0.1 — Restore canonical docs · 2 ad · docs/, README.md**

- Write `docs/ARCHITECTURE.md` (crate graph from `cargo metadata`,‎ engine module map,︍ serve/ACP/swarm topology, **and the tuvix TUI stack**: persistent runner, fingerprint skip, HitMap, activity rail) and `docs/TESTING.md` (per-crate inventory, nextest groups, live-test matrix, the new pixel gate).︆ Replace the `docs/SPEC.md` link with a labeled aspirational `docs/DESIGN-NOTES.md` or remove it;⁯ fix fuzz README's `docs/FUZZING.md` ref (stub; filled in M3.︎7);︎ dedupe README crate table (F7); real CI badge (F17); **README ratatui→tuvix** (F26). Replace the v1 roadmap file with this v2 wholesale (strip invisible-char artifacts).⁤
- DoD: every relative link resolves;︅ `check-docs.sh` green; G4.

**M0.2 — Status ratchet + AGENTS.﻿md · 1.5 ad · scripts/, docs/, root**

- `docs/roadmap-status.toml` (skeleton §4) + `scripts/roadmap.sh` (`validate|next|claim|done|blocked`, bash+python3). `validate` = G16 incl. header-count==toml-count, no-out-of-repo-path-deps, junk-file check, monotone budgets. Root `AGENTS.md` = §0 verbatim + crate placement map.
- DoD: `validate` passes on skeleton;︈ CI `ratchet` job; G16.

**M0.3 — Close fail-open gates · 2 ad · ci.yml, Cargo.toml**

- Clippy `-D warnings` (F1); encode the ~30 _documented_ allows (F4) as real workspace entries with rationale (the one sanctioned list,⁯ shrink-only); restore `clippy.toml` thresholds. publish-dry-run: replace `exit 0` (F2) with `docs/publish-blocked.txt` allowlist (initially F9-blocked crates;⁯ RT.1 removes tuvix from consideration);‬ non-listed crates must pass dry-run.︉ Coverage: emit per-crate JSON;‬ commit `docs/budgets.toml` baselines (floors = baseline − 2 pts).⁡
- DoD: G1 green; dry-run fails on a sabotaged non-blocked manifest (prove, revert); G16.

**M0.4 — Lint debt in extracted crates · 3 ad · kod-core-{state,routing,quality,tools}**

- Remove the 4 `#![allow(clippy::all)]` (F3); fix findings; surviving suppressions narrow + item-level + rationale.⁠ Characterization tests (G3) byte-identical.
- DoD: G1+G2+G3;︌ `grep -r "allow(clippy::all)" crates/` empty.

**M0.5 — Release-truth alignment · 2 ad · README, justfile, .release.toml, binaries.yml, docs/**

- Restore `cliff.toml` or point recipes at the toolkit config (document in `docs/RELEASE.md` stub). Reconcile F8 (README describes current 2-target reality,︉ pointer to M7.⁪1).⁪ Remove/redirect `release.yml`/`publish-crates.yml`/`HANDOFF.md` refs (archive recoverable lore to `docs/HANDOFF-ARCHIVE.md`).​ Extract IM-plan `File:` blocks into `kod-im/` or fix the plan wording.︄ Fix the typesafe comment drift (gilljon vs elcoosp,︆ F9).
- DoD: `just changelog-preview` runs; zero dangling file refs (check added to `check-docs.sh`);︅ G4+G16.

**M0.6 — Governance files · 1.5 ad · .github/**

- ISSUE_TEMPLATE (bug form with `kod doctor --json` field), PR template with gate checklist,﻿ `dependabot.yml` (cargo/npm/actions), CODEOWNERS, `docs/TRIAGE.md`,﻿ branch-protection doc (required checks G0–G4, G6, G16).
- DoD: files validate; G4.

**M0.7 — Drift ratchet extensions · 2 ad · scripts/check-docs.sh, CI**

- Extend drift checks: 38 CLI subcommands,︍ all slash commands **incl.⁣ new activity-rail bindings (o key, pill click)** vs `tui-keys.mdx`,︆ config fields, profiles, crate table vs metadata,︄ EN/FR parity, dangling refs; `lychee` link-check job.
- DoD: removing a doc entry fails CI (prove, revert); G4.

---

### R1 — Panic & error hardening · 22 ad · P0

**M1.1 — Panic-budget instrumentation · 1.5 ad · new xtask/ (sanctioned), docs/budgets.toml**

- `cargo xtask panic-budget`: syn-based census (unwrap/expect/panic/unreachable/todo/unimplemented + direct indexing) per crate, non-test code, JSON; `// infallible: <reason>` exemption annotation. Commit exact baseline (replaces F10 heuristic;︎ kod-tui is already clean at 5 prod unwraps — keep it that way).︎ `--check` = G6, budgets decrease only.︎
- DoD: G6 in CI;⁢ measured baseline committed.︋

**M1.2 — kod-core request-path de-panicking · 5 ad · kod-core (engine/state, tool_dispatch, agent_loop, process, swarm_runner)**

- Unwrap clusters on the async path → `Result` with `KodError` context; remaining unwraps annotated `// infallible:`.︉ Target: kod-core budget −60%;⁭ zero unannotated in agent_loop/tool_dispatch/process. Negative-path tests per cluster.︂
- DoD: G2+G3+G6.︌

**M1.3 — CLI exit-code contract · 3 ad · kod-cli, kod-error, docs/EXIT-CODES.md**

- Audit 38 subcommands;⁤ documented exit table (0 ok / 1 runtime / 2 usage / 3 config / 4 provider / 5 policy-denied / 6 budget); `--json` error envelope on stderr.⁠ Black-box tests spawning the binary,︍ ≥12 failure scenarios.‌ kod-cli budget −50%.⁢
- DoD: G2+G6.

**M1.4 — redb crash safety · 2.5 ad · kod-memory, kod-cli**

- On redb 5 (post-RT.7): transaction-boundary audit; corruption tests (truncated/garbage/zero-length db) with graceful error + rebuild;⁮ `kod memory doctor` (verify/compact/backup/restore); durability policy docs.‎
- DoD: corruption tests on 3 OSes;︌ doctor round-trip; G2.

**M1.5 — Checked arithmetic on money & tokens · 2 ad · kod-core-state, kod-provider (image_budget), kod-core (tool_quota)**

- `overflow-checks=false` in release: checked/saturating ops on tokens/costs/quotas; proptest boundaries (u64::MAX, negative pricing, NaN).
- DoD: overflow tests assert error not wrap;︈ G2+G6.

**M1.6 — Concurrency & cancellation audit · 3 ad · kod-core (pause_gate, tool_quota), kod-swarm (yield_queue), kod-tools (path_lock)**

- Grep gate for tokio guards across await;⁢ shuttle/loom model tests for the 3 state machines;⁮ cancel-during-write leaves no torn state;⁤ dashmap entry-API deadlock review.‭
- DoD: bounded shuttle tests in CI;‪ guard check in G1;⁢ G2.

**M1.7 — Crash-consistency drills · 2.5 ad · kod-tools (patch/edit/write), kod-core-state (checkpoint, session_log)**

- Fault-injecting FS: kill/ENOSPC mid-write; atomic-rename asserts; checkpoint integrity; truncated JSONL tail tolerated by `kod replay`.‌
- DoD: drills green; feeds G9; G2.

**M1.8 — Error taxonomy & codes · 2.5 ad · kod-error, docs/ERRORS.md**

- Stable `KOD-E0xxx` codes; docs table; measure `size_of::<KodError>()`,︌ record boxing decision with numbers;︋ consistent Display.
- DoD: uniqueness test; CLAIMS entry; G2+G4.

---

### R2 — Provider & wire-protocol depth · 20 ad · P0/P1

**M2.1 — Contract suite expansion · 3 ad · kod-provider testkit, both providers**

- Contracts: tool-call id linkage,⁬ parallel calls, refusal/finish_reason mapping, usage accounting, 429+Retry-After, mid-stream error frames,⁮ cache_control placement negatives;︄ run vs both providers + MockProvider.‎
- DoD: G3 runs expanded suite;︌ each contract has a failing-fixture negative.︃

**M2.2 — SSE chaos harness · 2.5 ad · kod-provider (stream_guard), fuzz/**

- Deterministic fault transport: UTF-8 splits, CRLF variants, keep-alives, missing [DONE], disconnect mid-tool-call, oversized lines, gzip; shapes into `fuzz/corpus/sse`;︈ stream_guard retryable-vs-fatal table.︆
- DoD: chaos tests; corpus committed; G3+G8.

**M2.3 — Retry & idempotency policy · 2 ad · retry/retry_safety, kod-core-routing**

- No double tool-execution after reconnect;︃ idempotent-phase-only retries; backoff+jitter under `tokio::time::pause`;‌ RetryAction table in docs/PROVIDERS.md.
- DoD: double-exec regression test;﻿ G2+G3.

**M2.4 — Schema-dialect matrix · 2 ad · kod-schema-dialect**

- Goldens per dialect (OpenAI strict, Anthropic input_schema, Ollama, compat LCD); unsupported-keyword fallback ladder tested;⁠ version pinning.
- DoD: insta goldens; G2.

**M2.5 — Catalog & pricing freshness · 2 ad · kod-provider catalog, doctor**

- `kod models refresh`;⁮ staleness warning in doctor;﻿ long-context tier cost tests;‎ ledger-vs-usage fixture.
- DoD: httpmock tests; doctor --json shows staleness;︋ G2.

**M2.6 — Structured output & TTSR · 2 ad · structured/validation/ttsr/judgment**

- Validation ladder (validate → bounded repair → fail) with bound test;⁭ `extract_json` into fuzz smoke (F11); TTSR docs + fired-rule tests.⁯
- DoD: G2+G8.

**M2.7 — Compaction correctness · 2.5 ad · compaction_dispatcher, engine/compaction, native_compaction**

- Full-ladder goldens; cache-prefix stability across compaction;⁠ token parity within tolerance;︈ 32k summary-cap assert.︃
- DoD: G3 goldens extended;︅ G2.

**M2.8 — Offline embeddings · 2 ad · kod-memory (embedding, vector_index)**

- httpmock embedder tests;︇ NoEmbedder determinism; feature-gated static/local embedder (smallest vetted dep) so vector retrieval needs zero network;⁤ local-first interaction documented (M3.3).
- DoD: offline retrieval test;⁬ egress-proof stays green;︃ G2.

**M2.9 — Live provider conformance probe · 2 ad · doctor, kod-cli**

- `kod doctor --provider --deep`: models → tiny completion → tool call → stream probe;‬ redacted support JSON;︃ asserted in live-model CI.︈
- DoD: CI asserts probe shape;⁡ G2 + live jobs.‌

---

### R3 — Security, trust & supply chain · 24 ad · P0

**M3.1 — Threat model · 2 ad · docs/THREAT-MODEL.md**

- Assets/adversaries/trust boundaries; prompt injection via repo files,︋ web_fetch, tool output, MCP descriptions, skill files, memory poisoning; mitigation→code map (F18); residual-risk register. Spec for M3.⁠2–M3.6.
- DoD: every claim cites a file;﻿ G4.

**M3.2 — Prompt-injection red-team suite · 3.5 ad · kod-core tests/redteam/, CI**

- Scripted attacks (repo README exfil,⁮ web_fetch instructions, MCP description poisoning,︄ skill injection, memory replay); assert policy/approval gates hold,⁣ no out-of-workspace writes,⁪ no unapproved egress,‍ risk classifier escalates.⁡
- DoD: G11 offline job;⁤ named tests; corpus committed.

**M3.3 — Egress proof & privacy report · 3 ad · tests harness, doctor, docs/PRIVACY.md**

- Deny-by-default proxy harness: all flows vs MockProvider + mock embedder ⇒ zero connections except configured endpoints;︌ `kod doctor --privacy` (egress inventory + data-at-rest paths/permissions); publish PRIVACY.︎md from measured output.︍
- DoD: egress-proof in G11;︎ local-first claim test-backed.⁢

**M3.4 — Sandbox matrix & Windows decision · 3 ad · kod-tools sandbox/context, docs/SANDBOX.md**

- Per-platform coverage docs (bwrap/Landlock/Seatbelt + kernel reqs);⁢ Windows decision record: Job-Object/AppContainer MVP _or_ fail-closed `--sandbox` error — implement + test; `kod sandbox` report accuracy; refresh containment drill (escape list).
- DoD: Windows behavior in CI;⁢ drill script + results template;‎ G2+G11.

**M3.5 — Secrets lifecycle · 2.5 ad · env_policy, sensitivity/session_log/trace, kod-telemetry**

- Secret-name corpus audit;⁭ HMAC placeholder round-trips;︌ scrubbing tests for log/trace/telemetry; memory_save secret detection;⁯ placeholder threat model docs.︉
- DoD: planted fake key never persists anywhere;︂ G2+G11.

**M3.6 — MCP trust controls · 2.5 ad · kod-mcp, mcp_adapters**

- Tool-description hash pinning → re-approval on change;︉ spawn env-strip + cwd jail;︉ server allowlist; orphan-kill + timeout tests;⁬ stdio-only scope rationale.⁮
- DoD: poisoning-change re-approval test;‪ orphan tests 3 OSes;︊ G2+G11.

**M3.7 — Supply chain · 3 ad · deny.toml, CI, docs/FUZZING.md, fuzz/**

- cargo-vet + audit-set imports;︉ CycloneDX SBOM per release;︄ SLSA provenance; minisign mandatory for stable (key ceremony + rotation runbook);‌ weekly audit cron;⁠ FUZZING.‭md for all 9 targets;⁬ smoke = 9×60 s (F11), nightly 9×10 min;‬ crashers committed.
- DoD: G5+G8; release dry-run produces SBOM+provenance+minisig.︃

**M3.8 — Daemon hardening · 2.5 ad · kod-core-serve, kod-cli**

- macOS peer-cred + Windows pipe-ACL tests;⁠ 1 MiB cap (+ `serve_ndjson` fuzz target); stale-socket flock recovery;‌ shutdown drain; `kod serve install` (systemd user unit / launchd plist with hardening flags).‌
- DoD: cross-connection + stale-socket tests;︌ `systemd-analyze verify`;︌ G2+G8.

**M3.9 — Update-channel verification · 2 ad · kod-cli update**

- sha256 + minisig verification before install instructions;︊ refuse unsigned stable;︍ mock-release-server tests.
- DoD: unsigned-refusal test; G2.

---

### R4 — Agent quality, evals & swarm · 22 ad · P1

**M4.1 — E2E golden scenarios · 4 ad · kod-core tests, G9**

- MockProvider full-session goldens: multi-round edit loop,‪ approval-denied, cancel mid-tool, steer mid-stream, compaction, swarm decompose/conflict/merge, remote attach + approval.⁢ Reuse fixture.︄rs record/replay.
- DoD: G9; byte-stable logs/effects/transcripts.

**M4.2 — if-bench v2 + evals ledger · 2.5 ad · kod-stats, docs/EVALS.md**

- Graded rubrics; hard cost cap;︅ model×date×score×cost ledger;︂ nightly smoke vs qwen2.︋5:0.5b; full-tier runbook.
- DoD: G14; measured ledger entries.︌

**M4.3 — Retrieval quality evals · 1.5 ad · kod-memory**

- Synthetic corpus precision@k/recall: word-overlap vs hybrid vs vector (incl. M2.︍8 local embedder);︌ commit floors; tune only with recorded evidence.‪
- DoD: G14 floors.

**M4.4 — Swarm isolation & watchdog granularity · 3.5 ad · swarm_runner, kod-swarm**

- Optional worktree-per-agent + merge queue with conflict report;⁯ per-tool-round heartbeat (closes F15 gap 2);⁣ cancel propagates into running tool;︅ slow-tool test.
- DoD: abort ≪300 s;︃ worktree merge e2e;︈ README gap removed;︈ G2+G9.

**M4.5 — Remote approval forwarding · 3 ad · kod-core-serve, remote clients**

- Pending-approval registry; marker replay on attach (closes F15 gap 1);⁣ configurable grace; cross-connection answer e2e;​ IM-plan Phase-4 upstream patches;‌ hello version negotiation.︂
- DoD: late-attach e2e green;︄ README gap removed;︈ G2+G9.

**M4.6 — Memory lifecycle · 2 ad · kod-memory, kod-cli**

- Retention/GC + `kod memory gc`;︉ export/import fidelity; project-scope isolation test;︍ document veracity/sharpshooter/mental_models with evals.⁭
- DoD: isolation + round-trip tests;​ G2+G14.

**M4.7 — Cost & budget accuracy · 2 ad · kod-core-state, tool_quota**

- Reconciliation across cache hits/long-context/swarm fan-out; budget-halt e2e; quota UX test.﻿
- DoD: fixture within tolerance;︍ halt e2e in G9;⁯ G2.

**M4.8 — Repo-map scale · 2 ad · kod-ast, kod-core-quality**

- 100k-file synthetic bench;⁯ incremental re-index; language coverage matrix + fallback;︃ parse-cache eviction; **harden RT.8's single-flight 1500 ms budget under load** (measure exceed rate,︇ tune with evidence).︃
- DoD: CLAIMS numbers; feeds G10; G2.

**M4.9 — Unattended-run rails · 1.5 ad · overnight/background/pause_gate**

- Semantics docs; mandatory budget cap + explicit approval policy for unattended runs;⁬ morning-report artifact; parked-approval e2e (never auto-allows).
- DoD: e2e; docs; G2+G9.

---

### R5 — Interfaces & developer experience · 20 ad · P1

**M5.1 — CLI machine contract · 3 ad · kod-cli, docs/reference/cli**

- `--json` on every read command (38 audited), versioned envelope; black-box UX suite via insta-cmd (F13): help texts, error envelopes, exit codes, completion snapshots bash/zsh/fish.
- DoD: suite in G2;‍ drift check passes.︌

**M5.2 — TUI regression net beyond the rail · 3 ad · kod-tui**

- Extend asserted snapshots (RT.4 established the pattern) to the top-20 states: streaming, search, themes, agent panel, 80×24 + wide;︇ keybinding property tests (every binding in keybindings.︃rs tested,⁭ incl. rail `o`/click); slash-command parse table.︈
- DoD: G2; bindings↔docs drift tied to M0.‭7.‭

**M5.3 — TUI resilience on tuvix · 2 ad · kod-tui, docs**

- Resize-storm (fingerprint carries new area — test the one-stale-frame bound),‭ bracketed paste (`InputMode::BracketedPaste`),︋ CJK/emoji widths under persistent DOM,︃ `TERM=dumb`,︃ headless clipboard; `try_restore_global` re-entry drills (suspend/resume, panic hook restore);⁢ backend choice doc (crossterm default; termion/ANSI options) + terminal-compat runbook (tmux, ssh, Windows Terminal).
- DoD: resilience tests 3 OSes;⁭ runbook.

**M5.4 — Config DX · 2.5 ad · kod-config, kod-cli**

- `kod config schema` (JSON Schema + editor docs);︅ migration goldens per historical version;⁮ clamp-warning inventory; profiles LM Studio/MLX/vLLM/llama.cpp/OpenRouter; endpoint_health in doctor + TUI header.︆
- DoD: schema validates examples;‍ goldens; G2+G4.

**M5.5 — Doctor as support artifact · 1.5 ad · doctor, docs/TROUBLESHOOTING.md**

- Full `--json`: versions, config provenance, provider probes (M2.9), sandbox matrix (M3.4), git, memory-db health (M1.4/RT.7), egress inventory (M3.3); redaction default; troubleshooting tree keyed to fields.⁤
- DoD: schema test; issue template references it;⁯ G2+G4.

**M5.6 — ACP / editor e2e · 2 ad · kod-core-serve acp, docs**

- Version-negotiation tests; scripted stdio smoke (acp_frame fuzz into smoke per M3.⁬7);⁬ Zed runbook with measured session;︇ restart persistence.
- DoD: smoke in CI;︈ transcript; G2+G8.

**M5.7 — Skills ecosystem · 2.5 ad · kod-skills, kod-cli**

- `kod skills install <git-url>@<rev>` (pinning, trust prompt, provenance in /skills); git-based registry-index spec;︊ validate-skills-strict over examples in CI;﻿ hot-reload debounce test (notify 9 post-RT.︉7).
- DoD: pin-revocation tests; strict validation; G2+G4.

**M5.8 — LSP pool growth · 2 ad · kod-lsp**

- pyright/gopls/tsserver configs + skip-not-fail live tests;︋ crash-restart backoff; stderr ring; diagnostics debounce bench;︂ install matrix docs.⁫
- DoD: backoff tests; one new server in live-integrations;‬ G2.

**M5.9 — IM bridge (optional) · 1.5 ad (+4–8 in companion repo) · kod-im/**

- IM plan Phases 1–3 against M4.︍5: Telegram MVP (approve/steer/cancel from phone),︅ Matrix adapter, Appendix-C security checklist;︉ separate crate/repo, never in the release binary.︋
- DoD: plan's gates pass;⁫ deps M4.5.

---

### R6 — Performance & size · 16 ad · P1

**M6.1 — Bench coverage · 3 ad · kod-tools/memory/ast/minimize/provider benches/**

- kod-tui already has render/eyeball/rail_repro (std-Instant harness — keep, G10 parses it).︂ Add criterion: grep/walk/edit large fixtures;⁫ retrieval 10k/100k; parse-cache hit/miss; minimizer throughput; SSE assembly. Hyperfine: cold `--version`,‎ doctor, first-prompt latency.
- DoD: ≥7 crates benched;‌ baselines in CLAIMS.︃

**M6.2 — Perf gate + claims ledger · 2.5 ad · CI, docs/PERF-CLAIMS.md**

- Cached-baseline comparison (>10% p95 fails G10) incl. the TUI harness numbers from RT.︎6; startup/frame budgets in docs/budgets.︄toml from measurement;⁡ ledger format.
- DoD: G10 live; synthetic regression fails gate (prove, revert).

**M6.3 — Feature-flag architecture · 3.5 ad · workspace + crate manifests**

- Features: tui (default), ast (default), anthropic, openai (default), telemetry, jev; headless `--no-default-features --features openai` builds + passes subset;⁯ bounded `cargo hack --feature-powerset` in CI; policy docs. Evaluate making `tuvix-ffi` optional upstream (facade pulls it unconditionally — F19) as a tuvix-side change pinned by tag.⁪
- DoD: headless runs serve+prompt;︇ powerset green; G0+G2.

**M6.4 — Binary-size program · 2.5 ad · kod-cli, kod-tui, kod-ast, binaries workflow**

- `cargo bloat --crates` top-20 tracked; gate syntect/ast languages behind features;⁭ enforce 30 MB musl ceiling (F8); size history artifact;︆ record tuvix-vs-ratatui size delta from RT.⁪6 report.
- DoD: measured default-vs-headless table;⁣ ceiling enforced; G10+G13.

_*M6.5 — Compile-time & module seams · 2.5 ad · kod-core → existing kod-core-* crates_*

- `cargo build --timings`;﻿ top-5 contributors; move swarm_runner/router/compaction_dispatcher toward existing core-* crates **only with measured compile-time win**;⁢ dep-graph cycle audit.‌
- DoD: before/after timings in CLAIMS;︄ goldens byte-identical; G0+G2+G3.︌

**M6.6 — Footprint & soak-lite · 2 ad · output_spool, kod-memory, kod-tui**

- RSS budgets: idle TUI (persistent DOM), 100k-file repomap; redb page-cache config;⁠ spool caps tested;︈ 1 h nightly soak (RSS/fd/thread) precursor to G15.⁫
- DoD: measured budgets; soak-lite green.

---

### R7 — Platform & release engineering · 18 ad · P0 for GA

**M7.1 — Restore the 6-target matrix · 4 ad · binaries.yml (+ docs-toolkit upstream)**

- linux x64 gnu+musl,⁤ linux aarch64, macOS x64+arm64,︆ windows x64 (F8); patch your reusable workflow or inline;⁮ zigbuild/cross; per-target smoke (`--version`,‪ `doctor --json`,‪ qemu for aarch64);‌ sha256+minisig on all.⁭
- DoD: RC tag produces 6 verified archives;‭ G13.

**M7.2 — Unified release pipeline · 3 ad · release-plz, cliff.toml, docs/RELEASE.md**

- Runbook: release-plz PR → merge → tag → binaries → SBOM/provenance/minisig → crates.io (M8.1; tuvix already published per RT.︎1) → channel bumps; dry-run rehearsal with output;⁤ key/token inventory cross-ref M9.︌4.︌
- DoD: rehearsal complete; G13+G16.

**M7.3 — Install channels · 4 ad · manifests, scripts/, companion repos**

- cargo-binstall metadata; install.︎sh with sha256+minisig;︂ Homebrew tap; Scoop; winget; Nix flake; headless Docker (`kod serve`);︇ CI smoke-install per channel.︊
- DoD: ≥5 channels verified;⁢ README install rewritten to reality;︆ G13.

**M7.4 — Reproducible builds · 2 ad · release workflow, docs**

- Two-run byte-identity for musl (SOURCE_DATE_EPOCH); verification command docs;︆ gate after measured stability.︌
- DoD: identity in CLAIMS;︅ docs.

**M7.5 — Windows parity · 2.5 ad · kod-tools paths/patch, transport, kod-tui**

- UNC/long paths/CRLF in patch/edit; VT console; **tuvix crossterm backend on Windows Terminal** (render + mouse + paste smoke);⁪ named-pipe tests; installer smoke; gap list documented.︇
- DoD: Windows G2 green incl.⁭ new tests.

**M7.6 — macOS signing decision · 1 ad · docs/RELEASE.md**

- Notarization cost/benefit record for solo OSS;⁫ skipped ⇒ ad-hoc codesign + Gatekeeper path docs;‌ adopted ⇒ wire into M7.‍1.‍
- DoD: decision recorded; chosen path tested.⁮

**M7.7 — Support & version policy · 1.5 ad · SUPPORT.md, docs/**

- Supported-versions table; MSRV N-2 policy (bump = minor + changelog);︂ edition policy; deprecation ≥1 minor with warning;︅ commit-check enforced on PR titles.︈
- DoD: policies linked; G4.

---

### R8 — Library API & crates.io · 16 ad · P0 for library readiness

**M8.1 — Unblock publishing · 3.5 ad · workspace Cargo.toml, typesafe-ai-rs fork, providers**

- Publish chain: tuvix done (RT.1) → resolve `typesafe-ai-rs` (your fork of gilljon/typesafe-ai-rs, rev 35e6f7f6): publish fork under a distinct name,⁡ vendor behind `jev` feature, or upstream publish — pick, document; replace git pin with version req;⁢ audit adk-core/adk-model 2.2 (license/maintenance/MSRV), isolate behind provider features;︋ shrink publish-blocked.︎txt to empty.⁫
- DoD: dry-run green, zero allowlist, `exit 0` gone; G5.

**M8.2 — Public-API governance · 2.5 ad · CI, docs/api/**

- cargo-public-api snapshots per publishable crate;⁮ cargo-semver-checks PR job (G12); intentional-break protocol (changelog + migration + snapshot in same PR).‬
- DoD: G12 live; deliberate break fails CI (prove, revert).

**M8.3 — Embedder facade + examples · 3 ad · new crates/kod facade (sanctioned), examples/**

- Facade re-exporting engine/provider/tools/config + prelude; `examples/embedded_agent.rs` full offline tool loop;﻿ pub(crate) audit of kod-core's re-exports (characterization byte-identical).
- DoD: example runs in CI;⁪ doctests; G2+G12.

**M8.4 — Doc completeness for libraries · 2.5 ad · leaf crates, kod-tools**

- `#![deny(missing_docs)]` on leaf-crate public APIs;⁠ replace unimplemented!() doc placeholders with compiling code;‭ deny broken_intra_doc_links.
- DoD: G4 with denies;︌ every public type has an example or explicit rationale.⁯

**M8.5 — Stability contract · 2 ad · docs/STABILITY.md**

- Stabilize at 1.‭0: wire types, Tool + LlmProvider traits,‭ config schema, session-log format (incl. SessionSnapshot activity_groups), CLI exit codes,︊ serve protocol v1.︃ Unstable: engine internals, TUI, jev. Experimental behind features.︊
- DoD: reviewed vs docs/api snapshots; G4+G16.

**M8.6 — Format versioning · 2.5 ad · session_log/trace/fixture, docs/schemas/**

- Schema-version fields on JSONL logs/traces/fixtures; cross-version replay tests;‬ exported JSON Schemas validated in CI (SessionSnapshot already has schema_version + serde defaults — extend the pattern).‎
- DoD: cross-version tests; schema job; G2+G9.

---

### R9 — Docs, community & launch · 14 ad · P1

**M9.1 — Docs completeness ratchet · 3 ad · kod-docs, check-docs.sh**

- Every subcommand/config key/tool documented; **activity rail user docs** (pills, click, o key, trace drawer, +N overflow) in guides + tui-keys reference;‪ EN/FR parity; versioned docs + llms.‍txt via toolkit.︎
- DoD: extended drift checks green;⁬ G4.

**M9.2 — Tutorials with proof · 2.5 ad · kod-docs tutorials/**

- Quickstart with recorded Ollama transcript;⁠ first-session; skill-authoring; swarm; remote/daemon; Zed; vhs tapes + asciinema;︈ command-extraction validator vs --help.
- DoD: validator in G4;⁪ casts embedded.

**M9.3 — examples/ directory · 2 ad · examples/**

- ≥8 runnable: custom tool, custom provider, embedded engine, MCP config, hooks, policy, swarm goal, telemetry collector; all offline in CI.⁣
- DoD: example matrix in G2.‪

**M9.4 — Community & bus-factor · 1.5 ad · .github/, docs/MAINTENANCE.md**

- Discussions; good-first-issue seeds mapped to roadmap ids;‌ CONTRIBUTING with gates + §0; bus-factor runbook (release keys incl.‍ tuvix publish tokens,‭ infra inventory, recovery).
- DoD: runbook committed (secrets referenced, never embedded).

**M9.5 — Launch kit · 3 ad · docs/launch/, README**

- Local-first positioning; comparison vs aider/claude-code/opencode/goose with measured claims only (TUI perf table from RT.︂6 is a launch asset);︃ demo GIFs (vhs) showing the activity rail;‍ Show HN / r/rust checklist; badge truth; oss-virality-strategist workflow.
- DoD: every comparative claim ledger-backed.︈

**M9.6 — Feedback loop · 2 ad · docs/, .github/**

- Issue→roadmap triage cadence;⁤ opt-in telemetry design doc (off by default,⁮ no implementation without decision,‌ reviewed against M3.⁣3);⁣ design-partner template; first-10-users checklist.
- DoD: process live.

---

### R10 — GA gate & operations · 10 ad · P0

**M10.1 — 72 h soak · 3.5 ad · scripts/soak.sh, docs/OPERATIONS.md**

- Chat+agent+swarm cycles vs local Ollama;︅ remote attach/detach storms; skill hot-reload churn;︇ memory growth; **TUI left running with streaming + rail expansion cycles** (persistent-DOM leak check);‬ RSS/fd/thread curves; G15 thresholds from M6.⁭6.⁭
- DoD: 72 h, zero crashes, bounded growth; curves archived.

**M10.2 — Incident runbook · 2 ad · docs/RUNBOOK.md**

- Corrupted memory db,‬ poisoned skill, runaway budget, stuck approval, stale socket, provider outage, **ghosted TUI frame** (RT.4 repro + fingerprint invalidation);︆ each: symptom → doctor field → exact command.⁣
- DoD: each drilled once;⁮ cross-linked.

**M10.3 — GA gate & v1.0.0 · 2.5 ad · everything**

- G-FINAL: G0–G14 green; RT merged; migration report current;︊ zero open P0/P1; panic budget ≤ target;︄ allowlist empty; 6 archives verified;︄ ≥5 channels; evals ledger current;⁢ threat model reviewed;⁬ soak clean; STABILITY satisfied. Tag v1.0.0; publish in dep order;︂ launch per M9.︎5.︎
- DoD: tag exists; every launch claim traces to evidence.⁢

**M10.4 — Post-GA cadence · 2 ad · docs/MAINTENANCE.md, .github/**

- Monthly patch / quarterly minor; dependabot auto-merge (patch, gates green); quarterly security review;⁬ roadmap v2 from triage.‪
- DoD: cadence + rules live.⁪

## 4. Machine-readable ratchet skeleton (`docs/roadmap-status.toml`)

```toml
schema = 2
baseline_commit = "7b67a5b01b4fb8af40816a676458c7e3a1325909"
baseline_branch = "feat/tuvix"
roadmap = "docs/ROADMAP-PRODUCTION.md"
supersedes = "v1.0.0 (baseline f33bf699)"

# status: todo | in-progress | done | blocked. done requires evidence.
# R0-R10 ids carried from v1; RT is new. Header count must equal row count (G16).

[[m]] id="RT.1" rel="RT" est=3.0 deps=[] gates=["G0","G16"] status="todo" evidence=[]
[[m]] id="RT.2" rel="RT" est=1.0 deps=[] gates=["G1","G16"] status="todo" evidence=[]
[[m]] id="RT.3" rel="RT" est=2.5 deps=["RT.2"] gates=["G2"] status="todo" evidence=[]
[[m]] id="RT.4" rel="RT" est=2.0 deps=["RT.3"] gates=["G2"] status="todo" evidence=[]
[[m]] id="RT.5" rel="RT" est=3.0 deps=["RT.1","RT.4"] gates=["G2"] status="todo" evidence=[]
[[m]] id="RT.6" rel="RT" est=2.5 deps=["RT.1","RT.5"] gates=["G10"] status="todo" evidence=[]
[[m]] id="RT.7" rel="RT" est=2.5 deps=["RT.1"] gates=["G2"] status="todo" evidence=[]
[[m]] id="RT.8" rel="RT" est=1.5 deps=[] gates=["G2"] status="todo" evidence=[]
[[m]] id="M0.1" rel="R0" est=2.0 deps=["RT.6"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M0.2" rel="R0" est=1.5 deps=[] gates=["G16"] status="todo" evidence=[]
[[m]] id="M0.3" rel="R0" est=2.0 deps=["M0.2","RT.2"] gates=["G1","G16"] status="todo" evidence=[]
[[m]] id="M0.4" rel="R0" est=3.0 deps=["M0.3"] gates=["G1","G2","G3"] status="todo" evidence=[]
[[m]] id="M0.5" rel="R0" est=2.0 deps=["M0.1"] gates=["G4","G16"] status="todo" evidence=[]
[[m]] id="M0.6" rel="R0" est=1.5 deps=[] gates=["G4"] status="todo" evidence=[]
[[m]] id="M0.7" rel="R0" est=2.0 deps=["M0.1","M0.5"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M1.1" rel="R1" est=1.5 deps=["M0.3"] gates=["G6"] status="todo" evidence=[]
[[m]] id="M1.2" rel="R1" est=5.0 deps=["M1.1"] gates=["G2","G3","G6"] status="todo" evidence=[]
[[m]] id="M1.3" rel="R1" est=3.0 deps=["M1.1"] gates=["G2","G6"] status="todo" evidence=[]
[[m]] id="M1.4" rel="R1" est=2.5 deps=["RT.7"] gates=["G2"] status="todo" evidence=[]
[[m]] id="M1.5" rel="R1" est=2.0 deps=[] gates=["G2","G6"] status="todo" evidence=[]
[[m]] id="M1.6" rel="R1" est=3.0 deps=[] gates=["G1","G2"] status="todo" evidence=[]
[[m]] id="M1.7" rel="R1" est=2.5 deps=[] gates=["G2","G9"] status="todo" evidence=[]
[[m]] id="M1.8" rel="R1" est=2.5 deps=[] gates=["G2","G4"] status="todo" evidence=[]
[[m]] id="M2.1" rel="R2" est=3.0 deps=["M0.3"] gates=["G3"] status="todo" evidence=[]
[[m]] id="M2.2" rel="R2" est=2.5 deps=["M2.1"] gates=["G3","G8"] status="todo" evidence=[]
[[m]] id="M2.3" rel="R2" est=2.0 deps=["M2.1"] gates=["G2","G3"] status="todo" evidence=[]
[[m]] id="M2.4" rel="R2" est=2.0 deps=[] gates=["G2"] status="todo" evidence=[]
[[m]] id="M2.5" rel="R2" est=2.0 deps=[] gates=["G2"] status="todo" evidence=[]
[[m]] id="M2.6" rel="R2" est=2.0 deps=[] gates=["G2","G8"] status="todo" evidence=[]
[[m]] id="M2.7" rel="R2" est=2.5 deps=["M2.1"] gates=["G2","G3"] status="todo" evidence=[]
[[m]] id="M2.8" rel="R2" est=2.0 deps=[] gates=["G2"] status="todo" evidence=[]
[[m]] id="M2.9" rel="R2" est=2.0 deps=["M2.5"] gates=["G2"] status="todo" evidence=[]
[[m]] id="M3.1" rel="R3" est=2.0 deps=["M0.1"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M3.2" rel="R3" est=3.5 deps=["M3.1"] gates=["G11"] status="todo" evidence=[]
[[m]] id="M3.3" rel="R3" est=3.0 deps=["M3.1"] gates=["G11"] status="todo" evidence=[]
[[m]] id="M3.4" rel="R3" est=3.0 deps=["M3.1"] gates=["G2","G11"] status="todo" evidence=[]
[[m]] id="M3.5" rel="R3" est=2.5 deps=["M3.1"] gates=["G2","G11"] status="todo" evidence=[]
[[m]] id="M3.6" rel="R3" est=2.5 deps=["M3.1"] gates=["G2","G11"] status="todo" evidence=[]
[[m]] id="M3.7" rel="R3" est=3.0 deps=["RT.1"] gates=["G5","G8"] status="todo" evidence=[]
[[m]] id="M3.8" rel="R3" est=2.5 deps=[] gates=["G2","G8"] status="todo" evidence=[]
[[m]] id="M3.9" rel="R3" est=2.0 deps=["M3.7"] gates=["G2"] status="todo" evidence=[]
[[m]] id="M4.1" rel="R4" est=4.0 deps=["M1.7","M2.1"] gates=["G9"] status="todo" evidence=[]
[[m]] id="M4.2" rel="R4" est=2.5 deps=[] gates=["G14"] status="todo" evidence=[]
[[m]] id="M4.3" rel="R4" est=1.5 deps=["M2.8"] gates=["G14"] status="todo" evidence=[]
[[m]] id="M4.4" rel="R4" est=3.5 deps=["M4.1"] gates=["G2","G9"] status="todo" evidence=[]
[[m]] id="M4.5" rel="R4" est=3.0 deps=["M3.8","M4.1"] gates=["G2","G9"] status="todo" evidence=[]
[[m]] id="M4.6" rel="R4" est=2.0 deps=["M1.4"] gates=["G2","G14"] status="todo" evidence=[]
[[m]] id="M4.7" rel="R4" est=2.0 deps=["M2.5","M4.1"] gates=["G2","G9"] status="todo" evidence=[]
[[m]] id="M4.8" rel="R4" est=2.0 deps=["RT.8"] gates=["G2"] status="todo" evidence=[]
[[m]] id="M4.9" rel="R4" est=1.5 deps=["M4.1"] gates=["G2","G9"] status="todo" evidence=[]
[[m]] id="M5.1" rel="R5" est=3.0 deps=["M1.3"] gates=["G2"] status="todo" evidence=[]
[[m]] id="M5.2" rel="R5" est=3.0 deps=["RT.4"] gates=["G2"] status="todo" evidence=[]
[[m]] id="M5.3" rel="R5" est=2.0 deps=["RT.5","M5.2"] gates=["G2"] status="todo" evidence=[]
[[m]] id="M5.4" rel="R5" est=2.5 deps=[] gates=["G2","G4"] status="todo" evidence=[]
[[m]] id="M5.5" rel="R5" est=1.5 deps=["M2.9","M3.3","M3.4","M1.4"] gates=["G2","G4"] status="todo" evidence=[]
[[m]] id="M5.6" rel="R5" est=2.0 deps=["M3.8"] gates=["G2","G8"] status="todo" evidence=[]
[[m]] id="M5.7" rel="R5" est=2.5 deps=["RT.7"] gates=["G2","G4"] status="todo" evidence=[]
[[m]] id="M5.8" rel="R5" est=2.0 deps=[] gates=["G2"] status="todo" evidence=[]
[[m]] id="M5.9" rel="R5" est=1.5 deps=["M4.5"] gates=[] status="todo" evidence=[]
[[m]] id="M6.1" rel="R6" est=3.0 deps=["RT.6"] gates=["G10"] status="todo" evidence=[]
[[m]] id="M6.2" rel="R6" est=2.5 deps=["M6.1"] gates=["G10"] status="todo" evidence=[]
[[m]] id="M6.3" rel="R6" est=3.5 deps=["M0.3","RT.1"] gates=["G0","G2"] status="todo" evidence=[]
[[m]] id="M6.4" rel="R6" est=2.5 deps=["M6.3"] gates=["G10","G13"] status="todo" evidence=[]
[[m]] id="M6.5" rel="R6" est=2.5 deps=["M6.1"] gates=["G0","G2","G3"] status="todo" evidence=[]
[[m]] id="M6.6" rel="R6" est=2.0 deps=["M4.8","M6.1"] gates=["G10"] status="todo" evidence=[]
[[m]] id="M7.1" rel="R7" est=4.0 deps=["M3.7","M6.4"] gates=["G13"] status="todo" evidence=[]
[[m]] id="M7.2" rel="R7" est=3.0 deps=["M7.1","M8.1"] gates=["G13","G16"] status="todo" evidence=[]
[[m]] id="M7.3" rel="R7" est=4.0 deps=["M7.1"] gates=["G13"] status="todo" evidence=[]
[[m]] id="M7.4" rel="R7" est=2.0 deps=["M7.1"] gates=["G13"] status="todo" evidence=[]
[[m]] id="M7.5" rel="R7" est=2.5 deps=["M3.4","M3.8","RT.5"] gates=["G2"] status="todo" evidence=[]
[[m]] id="M7.6" rel="R7" est=1.0 deps=["M7.1"] gates=["G13"] status="todo" evidence=[]
[[m]] id="M7.7" rel="R7" est=1.5 deps=[] gates=["G4"] status="todo" evidence=[]
[[m]] id="M8.1" rel="R8" est=3.5 deps=["M0.3","M6.3","RT.1"] gates=["G5"] status="todo" evidence=[]
[[m]] id="M8.2" rel="R8" est=2.5 deps=["M8.1"] gates=["G12"] status="todo" evidence=[]
[[m]] id="M8.3" rel="R8" est=3.0 deps=["M8.2"] gates=["G2","G12"] status="todo" evidence=[]
[[m]] id="M8.4" rel="R8" est=2.5 deps=["M0.1"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M8.5" rel="R8" est=2.0 deps=["M8.2"] gates=["G4","G16"] status="todo" evidence=[]
[[m]] id="M8.6" rel="R8" est=2.5 deps=["M4.1"] gates=["G2","G9"] status="todo" evidence=[]
[[m]] id="M9.1" rel="R9" est=3.0 deps=["M0.7","M5.1","M5.4","RT.5"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M9.2" rel="R9" est=2.5 deps=["M9.1"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M9.3" rel="R9" est=2.0 deps=["M8.3"] gates=["G2"] status="todo" evidence=[]
[[m]] id="M9.4" rel="R9" est=1.5 deps=["M0.6"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M9.5" rel="R9" est=3.0 deps=["M6.2","M9.2","RT.6"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M9.6" rel="R9" est=2.0 deps=["M3.3"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M10.1" rel="R10" est=3.5 deps=["M6.6","M4.4","M4.5","RT.4"] gates=["G15"] status="todo" evidence=[]
[[m]] id="M10.2" rel="R10" est=2.0 deps=["M5.5","M4.6"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M10.3" rel="R10" est=2.5 deps=["M7.2","M7.3","M8.5","M9.5","M10.1","M10.2"] gates=["G0","G1","G2","G3","G4","G5","G6","G7","G8","G9","G10","G11","G12","G13","G14","G15","G16"] status="todo" evidence=[]
[[m]] id="M10.4" rel="R10" est=2.0 deps=["M10.3"] gates=["G16"] status="todo" evidence=[]
```

## 5. Critical path

```
RT (18 ad, feat/tuvix) ──merge──▶ R0 (14) ──┬─▶ R1 (22) ─┐
                                          ├─▶ R2 (20) ─┼─▶ R4 (22) ─┐
                                          ├─▶ R3 (24) ─┘            ├─▶ R7 (18) ─┐
                                          └─▶ R6.3 ─▶ R8.1 ─▶ R8 ───┘            ├─▶ R10 (10) ─▶ v1.0.0
                                              R5 (20) after RT/R1.3 ─▶ R9 (14) ──┘
```

**Total: 88 milestones, 214 agent-days** (RT 18 + R0 14 + R1 22 + R2 20 + R3 24 + R4 22 + R5 20 + R6 16 + R7 18 + R8 16 + R9 14 + R10 10).︎ At 2–4 milestones/session ≈ 30–35 sessions to GA.‬ First session: **RT.1 + RT.2 + RT.8** (unblocks CI immediately;‌ RT.8 is independent).︅ The two cross-repo actions only you can do are in RT.⁬1 (tag/publish tuvix) and M8.1 (typesafe-ai-rs fork decision) — everything else is agent-executable.⁯
