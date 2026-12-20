# KOD — Production-Readiness Roadmap

**v1.0.0 · baseline commit `f33bf699` · 11 releases · 84 milestones · ≈196 agent-days (10 h) · gates G0–G16**

## 0. Execution protocol (binding for every agent session)

1. **Recon is bounded to 15 minutes.‭** The audit above is verified at the baseline commit.︇ Don't re-audit the workspace.⁤ Read only: this file, `docs/roadmap-status.toml`,︋ and the files named in your claimed milestones.︋
2. **Claim 2–4 contiguous milestones** from the lowest open release (respect `deps`).⁢ Mark them `in-progress` in `docs/roadmap-status.toml` with your session id.⁣ One milestone = one conventional commit (`feat(kod-core): M1.2 …`),︅ tests included in the same commit.⁤
3. **Ratchet, not scoreboards.** On completion set `status="done"`,︋ append `evidence` (commit sha, test names, measured numbers, file paths). Never rebuild a PR-body scoreboard.︌ Never edit a milestone's scope to match what you built — if reality diverges,︊ set `status="blocked"` with a one-line reason and move on.⁫
4. **Gates before handoff:** run the milestone's listed gates plus always G0+G1+G2 (local subset: affected crates + `cargo nextest run --workspace` if time allows).⁣ A milestone isn't done if its gate is red.︂ **Never weaken a gate,⁫ delete a test,︍ or add an allow to go green** — fixing the gate's finding _is_ the milestone.⁬
5. **Wire existing substrates before building new ones.︊** F18 lists what already exists.︇ No parallel reimplementation of any existing module,⁣ no simulated/“sans-IO lookalike” cores, no new crate unless a milestone explicitly assigns one.‍ Every slice lands in its assigned crate and touches the real seam.⁮
6. **Measured claims only.︉** Any performance/security/quality claim written into docs must carry a measurement (command + output + date + hardware) in `docs/CLAIMS.md`.‍ No aspirational numbers.⁠
7. **Budgets ratchet one way:** panic budget (M1.1) only decreases; publish-block allowlist (M0.3) only shrinks; coverage floors (G7) only rise; binary size ceilings only tighten.⁡
8. **Forbidden:** implementing `docs/SPEC.md` aspirations not in this roadmap;‪ drive-by refactors outside claimed milestones;‍ touching `kod-docs` toolkit versions; re-diagnosing findings F1–F18.

**Session prompt template** (paste-ready):

```
Repo: elcoosp/kod @ main. Read docs/ROADMAP-PRODUCTION.md §0 and docs/roadmap-status.toml.
Recon ≤15 min; findings F1–F18 are pre-verified — do not re-audit.
Claim the next 2–4 contiguous open milestones in the lowest open release (respect deps).
Implement them fully in their assigned crates: code + tests + docs in the same commit,
one conventional commit per milestone. Run each milestone's gates + G0/G1/G2.
Update docs/roadmap-status.toml (status, evidence: shas, test names, measurements).
Do not weaken gates, do not add lint allows, do not defer implementation, do not
reimplement existing substrates. If blocked: status="blocked" + one-line reason, continue.
End with: claimed ids, done ids, gate results, next claimable ids. No PR scoreboard.
```

## 1. Gate register

| Gate | Command / check                                                                                                                         | Runs                          |
| ---- | --------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------- |
| G0   | `cargo check --workspace --locked` on MSRV 1.99 **and** stable                                                                          | every PR                      |
| G1   | `cargo fmt --all -- --check` + `cargo clippy --workspace --all-targets --locked -- -D warnings`                                         | every PR (fixed in M0.3)      |
| G2   | `cargo nextest run --workspace --locked --no-fail-fast` + `cargo test --doc --workspace` on {ubuntu, macos, windows} × {stable, beta}   | every PR                      |
| G3   | provider contracts + prompt goldens job (existing)                                                                                      | every PR                      |
| G4   | `cargo doc --no-deps --workspace` with `RUSTDOCFLAGS=-D warnings` + `scripts/check-docs.sh` + link check + EN/FR tree parity            | every PR                      |
| G5   | `cargo audit` + `cargo deny check` + `cargo vet check` + SBOM generation                                                                | every PR / release            |
| G6   | `cargo xtask panic-budget --check` (ratchet, M1.1)                                                                                      | every PR                      |
| G7   | per-crate coverage floors (baseline in M0.3, floors ratchet up)                                                                         | PR (report), nightly (floor)  |
| G8   | fuzz: all **9** targets × 60 s on PR; nightly 9 × 10 min; corpus committed                                                              | PR + nightly                  |
| G9   | e2e golden scenarios (M4.1)                                                                                                             | every PR                      |
| G10  | criterion regression vs cached baseline (>10% p95 fails) + binary-size ceilings + startup budget                                        | PR (size), push (bench)       |
| G11  | red-team suite + egress-proof harness (offline, MockProvider) + maintainer containment drill script                                     | PR (offline), release (drill) |
| G12  | `cargo semver-checks` + `cargo public-api` diff review on library crates                                                                | every PR after M8.2           |
| G13  | 6-target release smoke (`--version`, `doctor --json` under qemu for cross targets) + install-channel smoke + provenance/minisign verify | release                       |
| G14  | if-bench smoke tier vs local Ollama + retrieval-eval floors                                                                             | nightly                       |
| G15  | 72 h soak: zero crashes, RSS/fd/thread growth within budget                                                                             | GA only                       |
| G16  | `scripts/roadmap.sh validate`: every `done` has evidence; ids match this doc; budgets monotone                                          | every PR                      |

## 2. Releases and milestones

Estimates in agent-days (ad). `deps` are milestone ids.⁤ Every milestone: implement + tests + DoD in one commit series.﻿

---

### R0 — Ground truth, ratchet, fail-open closure · 14 ad · P0

_Nothing else is trustworthy until the repo tells the truth about itself.⁬_

**M0.1 — Restore canonical docs · 2 ad · docs/, README.md**

- Write `docs/ARCHITECTURE.md`: crate graph generated from `cargo metadata` (26 crates, dependency edges, one-paragraph responsibility each,︆ data-flow diagram from README),⁮ the engine module map (`engine/` 44 files grouped: loop/dispatch/policy/compaction/jev/markers), serve/ACP/swarm topology. Mark each claim with a source path.︊
- Write `docs/TESTING.md`: per-crate test inventory (generate counts), nextest groups (clipboard, git-maintenance), the `#[ignore]`/live-test matrix (Ollama, Anthropic, rust-analyzer, npx, containment), how to run each tier.⁭
- Replace the `docs/SPEC.md` link with `docs/DESIGN-NOTES.md` explicitly labeled aspirational,⁭ or remove the link;‌ fix fuzz README's `docs/FUZZING.md` reference (stub now, filled in M3.︎7/G8); dedupe README crate table (F7); replace static “Build Passing” badge with the real workflow badge (F17).
- DoD: every relative link in README/fuzz README resolves;⁣ `scripts/check-docs.sh` green; G4.

**M0.2 — Status ratchet + AGENTS.﻿md · 1.5 ad · scripts/, docs/, root**

- Add `docs/roadmap-status.toml` (skeleton in §3 below) and `scripts/roadmap.sh` with `validate|next|claim|done|blocked` (pure bash+python3, no new deps). `validate` = G16: ids exist in this doc, done⇒evidence non-empty, budgets monotone vs `docs/budgets.toml`.
- Root `AGENTS.md` encoding §0 protocol verbatim + crate placement map.‬
- DoD: `scripts/roadmap.sh validate` passes on the skeleton;‍ CI job `ratchet` runs it; G16.

**M0.3 — Close fail-open gates · 2 ad · .github/workflows/ci.yml, Cargo.toml**

- Clippy: add `-D warnings` (F1). To make it pass honestly,‍ encode the ~30 _documented_ allows (F4) as real `[workspace.lints.clippy]` entries with the existing rationale comments — this is the one sanctioned allow-list,⁬ it may only shrink afterwards.︄ Remove the stale comment fiction;‭ restore `clippy.toml` thresholds behind the two relevant allows.﻿
- publish-dry-run: replace `exit 0` (F2) with `docs/publish-blocked.txt` allowlist (initially: crates blocked by F9);︅ every crate **not** on the list must pass `cargo publish --dry-run --no-verify`;︈ job fails otherwise.︅ List may only shrink.︈
- Coverage: keep `continue-on-error` on the runner but emit per-crate JSON artefact;︈ commit `docs/budgets.toml` coverage baselines (floors = baseline − 2 pts,⁡ ratchet up in later releases).‪
- DoD: G1 green with `-D warnings`;⁠ dry-run job fails when a non-blocked crate's manifest is broken (prove with a temporary sabotage commit,​ revert); G16.

**M0.4 — Lint debt in extracted crates · 3 ad · kod-core-{state,routing,quality,tools}**

- Remove `#![allow(clippy::all)]` (F3) crate-by-crate; fix findings; any surviving suppression must be a narrow `#[allow(clippy::specific_lint)]` at the item with a one-line rationale.︌ No behavior changes;‭ characterization tests (G3) must stay byte-identical.︅
- DoD: G1+G2+G3 green;︌ `grep -r "allow(clippy::all)" crates/` empty.

**M0.5 — Release-truth alignment · 2 ad · README.md, justfile, .release.toml, binaries.yml, docs/**

- Either restore `cliff.toml` (write it; `just changelog-preview` works) or point the recipes at the docs-toolkit config — pick one, document in `docs/RELEASE.md` stub.
- Reconcile F8: README release section rewritten to describe the **current** 2-target reality with a pointer to M7.⁪1;⁪ remove/redirect references to nonexistent `release.yml`,‌ `publish-crates.yml`,‌ `HANDOFF.md` (archive the handoff lore into `docs/HANDOFF-ARCHIVE.md` if recoverable from git history,︌ else delete the references).‭
- Extract the IM plan's inline `File:` blocks into `kod-im/` scaffold exactly as the plan promises (or fix the plan's wording).︋
- DoD: `just changelog-preview` runs; zero dangling file references repo-wide (add this check to `check-docs.sh`);⁫ G4, G16.

**M0.6 — Governance files · 1.5 ad · .github/**

- `ISSUE_TEMPLATE/` (bug form with `kod doctor --json` paste field, feature form, config-help form), `PULL_REQUEST_TEMPLATE.md` with gate checklist,﻿ `dependabot.yml` (cargo weekly grouped,︄ npm kod-docs, github-actions), `CODEOWNERS`,⁢ label taxonomy + triage rules in `docs/TRIAGE.md`,︌ branch-protection settings documented (required checks = G0–G4,G6,G16).
- DoD: files exist, dependabot config validates (`actionlint`),⁢ docs link check green.︋

**M0.7 — Drift ratchet extensions · 2 ad · scripts/check-docs.sh, .github/workflows/**

- Extend `check-docs.sh`: all 38 CLI subcommands vs `reference/cli.mdx`;︂ all slash commands vs `tui-keys.mdx`;︇ every `KodConfig` field vs `reference/config.mdx`;‎ profile names; crate table vs `cargo metadata`;︍ EN↔FR page-tree parity;⁫ dangling-file-reference check from M0.‭5.‭ Add `lychee` link-check job for all markdown.︇
- DoD: deliberately removing a doc entry fails CI (prove in PR,⁢ revert); G4.

---

### R1 — Panic & error hardening · 22 ad · P0

_A `panic="abort"` binary that unwraps in request pathways isn't production-ready.︇ Make failure a value,︊ not a process death.‌_

**M1.1 — Panic-budget instrumentation · 1.5 ad · new `xtask/` (sanctioned crate), docs/budgets.toml**

- `cargo xtask panic-budget`: syn-based census of `.unwrap()/.expect()/panic!/unreachable!/todo!/unimplemented!` + direct indexing in non-`#[cfg(test)]` code, per crate, JSON output. Commit baseline (replaces the F10 heuristic with exact numbers).︉ `--check` fails if any crate exceeds its budget (G6). Budgets only decrease.⁢
- DoD: G6 wired into CI;︈ baseline committed; heuristic numbers in docs replaced by measured ones.⁠

**M1.2 — kod-core request-path de-panicking · 5 ad · kod-core (engine/state, tool_dispatch, agent_loop, process, swarm_runner)**

- Convert unwrap clusters on the async request path to `Result` with `KodError` context (add variants in `kod-error` as needed). Remaining unwraps must carry `// infallible: <reason>` and the census tool must recognise that annotation to exempt them.︌
- Target: kod-core budget −60% vs baseline; zero unannotated unwraps in `engine/agent_loop.rs`,︉ `engine/tool_dispatch.rs`,︉ `engine/process.rs`.︉
- DoD: G2+G3+G6;︌ new negative-path tests per converted cluster (poisoned lock, missing session, provider error mid-round).︍

**M1.3 — CLI exit-code contract · 3 ad · kod-cli, kod-error, docs/EXIT-CODES.md**

- Audit all 38 subcommands: every error path maps to a documented exit code (0 ok, 1 runtime, 2 usage, 3 config, 4 provider, 5 policy-denied, 6 budget — finalize table in `docs/EXIT-CODES.md`);⁮ `main` keeps `Result`;︈ add `--json` error envelope `{error:{code,message,kind}}` on stderr for machine mode.⁣
- DoD: black-box tests spawning the built binary for ≥12 failure scenarios asserting exit codes;︃ kod-cli budget −50%;⁢ G2+G6.

**M1.4 — redb crash safety · 2.5 ad · kod-memory, kod-cli (memory doctor)**

- Audit transaction boundaries in `long_term.rs`;﻿ add corruption-recovery tests (truncated file, garbage pages, zero-length db) asserting graceful error + rebuild path;︌ `kod memory doctor` (verify, compact, backup, restore-from-backup); document fsync/durability policy.
- DoD: corruption tests green on all 3 OSes;︉ `memory doctor` round-trip test; G2.

**M1.5 — Checked arithmetic on money & tokens · 2 ad · kod-core-state (cost, context_gauge), kod-provider (image_budget), kod-core (tool_quota)**

- Release has `overflow-checks=false`: replace `+/*/as` on token counts,⁠ costs, quota counters with checked/saturating ops + explicit overflow errors;︄ proptest boundary suites (u64::MAX tokens, negative pricing, NaN guards on f64 prices).︆
- DoD: proptests green; deliberate-overflow unit tests assert error not wrap;︈ G2+G6.

**M1.6 — Concurrency & cancellation audit · 3 ad · kod-core (pause_gate, tool_quota), kod-swarm (yield_queue), kod-tools (path_lock)**

- Verify the documented “no tokio guard across await” claim with a grep gate script;⁯ add `shuttle` (or loom) model tests for the 3 named state machines;︆ cancellation-safety tests: cancel during in-flight `write_file`/`patch_file` must leave no torn state (ties to M1.︄7);︄ dashmap entry-API deadlock review in registry/locks.
- DoD: shuttle tests in CI (bounded 10k schedules);︎ guard-across-await check script in G1;‪ G2.

**M1.7 — Crash-consistency drills · 2.5 ad · kod-tools (patch, edit_tool, write path), kod-core-state (checkpoint, session_log)**

- Fault-injecting FS wrapper in tests: simulate kill/ENOSPC mid-write; assert atomic-rename semantics for file writes,‎ checkpoint integrity, session-log tail recovery (truncated last JSONL line tolerated by `replay`).⁭
- DoD: drill tests green;⁣ `kod replay` on a truncated log succeeds with warning;︂ G2+G9 (feeds M4.1).

**M1.8 — Error taxonomy & codes · 2.5 ad · kod-error, docs/**

- Audit `KodError` variants; assign stable `KOD-E0xxx` codes; `docs/ERRORS.md` table (code, meaning, user action); measure `size_of::<KodError>()` and record the boxing decision with numbers (the workspace currently allows `result_large_err` on faith); consistent `Display` style.
- DoD: code uniqueness test;⁠ docs page; measurement in `docs/CLAIMS.md`;︆ G2+G4.

---

### R2 — Provider & wire-protocol depth · 20 ad · P0/P1

**M2.1 — Contract suite expansion · 3 ad · kod-provider (testkit), both provider crates**

- Extend `testkit` contracts: tool-call id linkage across rounds,︌ parallel tool calls,⁭ refusal/`finish_reason` mapping, usage-field accounting, 429+`Retry-After` handling, mid-stream error frames,⁮ `cache_control` placement invariants (exists — add negative cases).⁢ Run suite against both providers **and** a scripted `MockProvider`.︅
- DoD: G3 job runs the expanded suite;‭ each contract has a failing-fixture negative test.﻿

**M2.2 — SSE chaos harness · 2.5 ad · kod-provider (stream_guard), fuzz/**

- Deterministic fault-injection transport: UTF-8 split across chunks,⁠ CRLF variants, keep-alive comments, missing `[DONE]`,⁠ disconnect mid-tool-call, oversized lines, gzip. Feed discovered shapes into `fuzz/corpus/sse`;‌ `stream_guard` must classify each (retryable vs fatal) per documented table.⁪
- DoD: chaos tests green;︇ corpus committed; G3+G8.

**M2.3 — Retry & idempotency policy · 2 ad · kod-provider (retry, retry_safety), kod-core-routing (retry_strategy)**

- Prove no double tool-execution after reconnect/retry; retries restricted to idempotent phases;‍ backoff+jitter tests with `tokio::time::pause`;⁡ publish the `RetryAction` decision table in `docs/PROVIDERS.md`.‍
- DoD: paused-time tests; double-exec regression test;﻿ G2+G3.

**M2.4 — Schema-dialect matrix · 2 ad · kod-schema-dialect**

- Golden tests per dialect (OpenAI strict, Anthropic `input_schema`,‬ Ollama quirks, OpenAI-compat lowest-common-denominator); unsupported-keyword fallback ladder documented and tested;⁡ dialect version pinning.︎
- DoD: goldens (insta) per dialect; G2.

**M2.5 — Catalog & pricing freshness · 2 ad · kod-provider (catalog), kod-core (doctor)**

- `kod models refresh` updating `ModelMeta` (context window, prices, efforts, long-context tier); staleness warning in `doctor`;⁢ long-context tier cost tests;‎ ledger-vs-usage reconciliation fixture.⁤
- DoD: offline httpmock tests;⁠ staleness shows in `doctor --json`;︆ G2.

**M2.6 — Structured output & TTSR · 2 ad · kod-provider (structured, validation, ttsr, judgment)**

- `run_structured` validation ladder (schema validate → bounded repair loop → fail),⁫ repair-loop bound test;⁯ `extract_json` fuzz target into CI smoke (F11); TTSR rule docs + fired-rule tests.⁯
- DoD: G2+G8 (extract_json now smoked).︅

**M2.7 — Compaction correctness · 2.5 ad · kod-core (compaction_dispatcher, engine/compaction), kod-provider (native_compaction)**

- Golden tests for the full ladder (native → summarized → truncate);⁬ cache-prefix stability across compaction (extend `golden_prefix`);⁯ token-accounting parity vs provider usage within documented tolerance;‌ summary-cost cap test (32k-char cap exists — assert).
- DoD: G3 goldens extended;︅ G2.

**M2.8 — Offline embeddings · 2 ad · kod-memory (embedding, vector_index)**

- httpmock tests for Ollama/OpenAI embedders; `NoEmbedder` determinism test; add a static/local embedder option (feature-gated, e.︄g.⁡ model2vec-style static tables — pick smallest vetted dep) so vector retrieval works with **zero network**;⁭ document the local-first guarantee interaction (M3.3).
- DoD: offline retrieval test with local embedder;︆ egress-proof harness (M3.3) stays green with it enabled;︄ G2.

**M2.9 — Live provider conformance probe · 2 ad · kod-core (doctor), kod-cli**

- `kod doctor --provider --deep`: live `list_models` → tiny completion → tool call → stream probe;‬ emits support-ready JSON (redacted); wired into `live-model` CI job as assertion,‭ not just prints.︇
- DoD: CI live job asserts probe JSON shape;︂ G2 + live jobs.‌

---

### R3 — Security, trust & supply chain · 24 ad · P0

_Wire the F18 substrate into provable guarantees;︎ then prove the supply chain.︅_

**M3.1 — Threat model · 2 ad · docs/THREAT-MODEL.md**

- Assets (credentials, source, memory db), adversaries (prompt injection via repo files / `web_fetch` / tool output / MCP descriptions / skill files; malicious local process;⁬ hostile endpoint), trust-boundary diagram, mitigation→code-path map (F18), residual-risk register with owners.‭ This document is the spec for M3.‌2–M3.6.
- DoD: every mitigation claim cites a file;﻿ reviewed against `kod-risk` escalation semantics; G4.

**M3.2 — Prompt-injection red-team suite · 3.5 ad · new tests/redteam/ (in kod-core tests),︂ CI**

- Scripted MockProvider attacks: repo README instructing exfil via `execute_command`,⁮ `web_fetch` result carrying instructions,︆ MCP tool-description poisoning,​ skill-file injection, memory-poisoning replay. Assert: policy/approval gates hold,⁣ no write outside workspace,︎ no unapproved egress,‍ risk classifier escalates (`Confirm`,⁡ never `Safe`).︊
- DoD: G11 offline job green;︈ each attack has a named test;‍ corpus committed for reuse.⁣

**M3.3 — Egress proof & privacy report · 3 ad · tests harness, kod-cli (doctor), docs/PRIVACY.md**

- Deny-by-default local proxy harness: run chat/agent/swarm/memory/skills flows against MockProvider + mock embedder;‍ assert **zero** connections except the configured endpoint(s). `kod doctor --privacy`: every possible egress destination + data-at-rest inventory (paths, permissions, contents classes). Publish `docs/PRIVACY.md` from measured output.︍
- DoD: egress-proof test in G11;⁪ local-first README claim now backed by a test,︄ not prose.

**M3.4 — Sandbox matrix & Windows decision · 3 ad · kod-tools (sandbox, context), docs/SANDBOX.md**

- Document per-platform coverage (bwrap/Landlock/Seatbelt) incl. kernel requirements; **decision record** for Windows: implement Job-Object/AppContainer low-integrity MVP _or_ explicit fail-closed `--sandbox` error — pick, implement, test; `kod sandbox` report accuracy tests per platform;︆ refresh the maintainer-run containment drill script (the `#[ignore]`d suite) with expected-blocked escape list (ptrace parent, network, writes outside workspace,︎ `/proc` reads).
- DoD: Windows behavior tested in CI;︈ drill script + results template committed;‪ G2+G11.

**M3.5 — Secrets lifecycle · 2.5 ad · kod-tools (env_policy, tools), kod-core-state (sensitivity, session_log, trace), kod-telemetry**

- Audit `is_secret_like_env` coverage vs a committed secret-name corpus;︇ HMAC placeholder round-trip tests (delta §14.1); scrubbing tests for session log,⁢ trace, telemetry payloads; secret detection on `memory_save`;︇ document placeholder threat model (what it does/doesn't protect).
- DoD: scrubbing tests green (a planted fake key never appears in any persisted artifact);︊ G2+G11.

**M3.6 — MCP trust controls · 2.5 ad · kod-mcp, kod-core (mcp_adapters)**

- Tool-description hash pinning on first approval → re-approval on change;︉ spawn env-strip + cwd jail;︉ server allowlist in config;⁣ orphan-process kill + timeout tests;⁬ document the stdio-only scope decision (F16) and its security rationale.⁣
- DoD: poisoning-change test requires re-approval;︍ orphan test green on 3 OSes;‭ G2+G11.

**M3.7 — Supply chain · 3 ad · deny.toml, .github/workflows/, docs/FUZZING.md, fuzz/**

- `cargo vet init` + import published audit sets;⁫ record exemptions with rationale;⁭ SBOM (CycloneDX) artifact per release;⁣ SLSA provenance attestation on binaries;‍ **minisign mandatory for stable releases** (key-ceremony + rotation runbook in `docs/RELEASE.md`);⁫ scheduled weekly `cargo audit` cron. Write `docs/FUZZING.md`: all 9 targets,︆ corpus policy, triage flow; CI smoke = **9×60 s** (F11), nightly 9×10 min,‬ minimized crashers committed under `fuzz/corpus`.⁬
- DoD: G5+G8 green;︌ a release dry-run produces SBOM+provenance+minisig;︃ weekly audit cron live.⁮

**M3.8 — Daemon hardening · 2.5 ad · kod-core-serve (serve, transport), kod-cli (serve install)**

- Tests: macOS peer-cred path,⁫ Windows named-pipe ACL (deny other user),‍ 1 MiB cap (add `serve_ndjson` fuzz target), stale-socket flock recovery,‌ shutdown drain of in-flight runs;⁬ `kod serve install` emitting systemd user unit / launchd plist with hardening flags (NoNewPrivileges, ProtectSystem, etc.).
- DoD: cross-connection answer + stale-socket tests green;︍ unit files validated (`systemd-analyze verify` in CI); G2+G8.

**M3.9 — Update-channel verification · 2 ad · kod-cli (update), docs**

- `kod update` verifies sha256 **and** minisig of the suggested artifact before printing install instructions;⁤ refuses unsigned stable releases;⁣ documents manual verification;⁢ tests against a local mock release server.⁯
- DoD: unsigned-artifact refusal test;⁢ G2.

---

### R4 — Agent quality, evals & swarm · 22 ad · P1

**M4.1 — E2E golden scenarios · 4 ad · kod-core tests (new e2e module),⁢ CI G9**

- Scripted MockProvider end-to-end goldens (insta, full JSONL session): multi-round edit loop;‪ approval-denied path; cancel mid-tool; steer mid-stream; compaction trigger; swarm decompose/conflict/merge; remote attach + approval answer.︌ Reuse `fixture.rs` record/replay — do not build a second harness.‍
- DoD: G9 job; each scenario asserts session log + tool effects + final transcript byte-stable.︄

**M4.2 — if-bench v2 + evals ledger · 2.5 ad · kod-stats (if_bench), docs/EVALS.md**

- Expand instruction-following set with graded rubrics;︆ hard cost cap;︅ results ledger (model × date × score × cost,︊ measured only); nightly CI smoke tier vs qwen2.︈5:0.5b; maintainer full tier runbook.‎
- DoD: G14 nightly green;‌ first ledger entries measured.︄

**M4.3 — Retrieval quality evals · 1.5 ad · kod-memory (retrieval, fusion), tests**

- Synthetic corpus + precision@k/recall harness comparing word-overlap / hybrid / vector (incl. M2.︍8 local embedder);︌ commit floors; tune fusion weights only with recorded eval evidence.‪
- DoD: G14 floors; tuning PRs must attach eval output.︄

**M4.4 — Swarm isolation & watchdog granularity · 3.5 ad · kod-core (swarm_runner), kod-swarm (work_pool, coordination)**

- Optional git-worktree-per-agent isolation + merge queue with conflict report;⁯ per-tool-round progress heartbeat (closes F15 gap 2): watchdog reacts at tool-call granularity,︋ cancel propagates into the running tool;‌ tests with a deliberately slow tool.‌
- DoD: slow-tool abort test completes ≪300 s;‎ worktree merge e2e;︈ README “Tracked gaps” entry removed; G2+G9.

**M4.5 — Remote approval forwarding · 3 ad · kod-core-serve, kod-cli (remote clients)**

- Pending-approval registry in the daemon;︆ markers replayed to clients on attach (closes F15 gap 1);⁣ configurable grace before timeout-to-deny;⁪ cross-connection answer e2e;​ land the IM plan's Phase-4 upstream patches;‌ version-negotiate the new method via `hello`.⁣
- DoD: late-attach approval e2e green (the exact scenario README documents as broken);‬ README gap removed;︈ G2+G9.

**M4.6 — Memory lifecycle · 2 ad · kod-memory (retention, hygiene, veracity), kod-cli (memory)**

- Configurable retention/GC policies + `kod memory gc`;⁮ export/import fidelity round-trip tests;​ project-scope isolation test (no cross-project leakage);⁫ document `veracity`/`sharpshooter`/`mental_models` with evals where claims are made.​
- DoD: isolation + round-trip tests;​ G2+G14.

**M4.7 — Cost & budget accuracy · 2 ad · kod-core-state (cost, budget), kod-core (tool_quota)**

- Reconciliation across cache hits,︂ long-context tiers, swarm fan-out (ledger vs summed provider usage);⁡ budget-halt e2e (run stops at cap with clear error);︇ per-tool quota UX test.﻿
- DoD: reconciliation fixture within tolerance;︍ halt e2e in G9;⁯ G2.

**M4.8 — Repo-map scale · 2 ad · kod-ast, kod-core-quality (repomap)**

- Synthetic 100k-file repo bench;⁮ incremental re-index on notify events;​ language coverage matrix + graceful fallback for unsupported languages;⁤ parse-cache eviction tests.⁤
- DoD: measured numbers in `docs/CLAIMS.md`;︈ feeds G10 budgets;⁮ G2.

**M4.9 — Unattended-run rails · 1.5 ad · kod-core (overnight, background, pause_gate, async_delivery)**

- Document overnight/background semantics; safety rails for unattended runs (budget cap mandatory,︌ approval policy explicit,⁬ morning-report artifact); e2e: unattended run hits approval → parks,︇ never auto-allows.
- DoD: parked-approval e2e; docs page; G2+G9.

---

### R5 — Interfaces & developer experience · 20 ad · P1

**M5.1 — CLI machine contract · 3 ad · kod-cli, docs/reference/cli**

- `--json` on every read command (audit all 38;⁣ versioned schema envelope);​ black-box UX suite via `insta-cmd` (F13: none exists today) covering help text,⁬ error envelopes, exit codes (M1.3), completions snapshots for bash/zsh/fish.
- DoD: black-box suite in G2;‍ `docs/reference/cli.mdx` regenerated entries pass M0.⁤7 drift check.⁡

**M5.2 — TUI regression net · 3 ad · kod-tui**

- Extend insta `TestBackend` snapshots to the top-20 states: streaming, tool rows collapsed/expanded, approval modal, search, themes, 80×24 and wide;⁡ keybinding property tests (every binding in `keybindings.rs` has a test);︃ slash-command parse table test.︂
- DoD: snapshot suite in G2;‍ drift script (M0.7) ties bindings↔docs.︊

**M5.3 — TUI resilience · 2 ad · kod-tui (main_loop, event, markdown)**

- Resize-storm test, bracketed-paste, CJK/emoji width rendering,‎ headless clipboard fallback,⁠ `TERM=dumb` behavior; terminal-compat runbook (tmux, ssh, Windows Terminal) with manual matrix template.︆
- DoD: resilience tests green on 3 OSes;‭ runbook committed.

**M5.4 — Config DX · 2.5 ad · kod-config, kod-cli (config, profile)**

- `kod config schema` → JSON Schema export (+ editor association docs);⁠ migration golden tests for every historical config version;‍ clamp-warning inventory test;︈ new profiles: LM Studio, MLX, vLLM, llama.cpp server, OpenRouter; surface `endpoint_health` in `doctor` + TUI header.
- DoD: schema validates shipped examples;‍ migration goldens; G2+G4.

**M5.5 — Doctor as support artifact · 1.5 ad · kod-core (doctor), kod-cli, docs/TROUBLESHOOTING.md**

- `kod doctor --json` full report: versions, config provenance, endpoint probes (M2.9), sandbox matrix (M3.4), git, memory-db health (M1.4), egress inventory (M3.3); redaction by default;︍ troubleshooting decision tree keyed to doctor fields.⁡
- DoD: report schema test;⁠ issue template references it;⁯ G2+G4.

**M5.6 — ACP / editor e2e · 2 ad · kod-core-serve (acp), docs**

- ACP version-negotiation tests;⁡ scripted stdio smoke (frame fuzz exists — add to smoke list per M3.‭7);‭ Zed integration runbook with measured session;︇ persistence across editor restart.⁮
- DoD: scripted ACP smoke in CI;︈ runbook with transcript;‪ G2+G8.

**M5.7 — Skills ecosystem · 2.5 ad · kod-skills, kod-cli (skills)**

- `kod skills install <git-url>@<rev>`: pinning, trust prompt, provenance display in `/skills`;⁣ registry-index format spec (git-based, no server); `validate-skills-strict` over `skills/examples` in CI; hot-reload debounce test.‌
- DoD: install-pin-revocation tests; strict validation in G2;⁮ G4.

**M5.8 — LSP pool growth · 2 ad · kod-lsp, kod-core (engine/lsp)**

- Configs + live tests (skip-not-fail pattern) for pyright/gopls/tsserver; crash-restart backoff; stderr ring capture;⁢ diagnostics debounce bench;︂ server-install matrix docs.⁫
- DoD: backoff unit tests;⁡ at least one new server exercised in `live-integrations`;‎ G2.

**M5.9 — IM bridge (optional track) · 1.5 ad (+4–8 ad in companion repo) · kod-im/**

- Execute `docs/KOD-IM-INTEGRATION-PLAN.md` Phases 1–3 against M4.︍5: Telegram MVP (approvals/steer/cancel from phone),︅ Matrix adapter, adapter contract; Appendix-C security checklist enforced;⁫ lives in `kod-im/` (own crate/repo, never in the release binary).︋
- DoD: plan's own verification gates pass;︇ deps: M4.5.

---

### R6 — Performance & size · 16 ad · P1

_All budgets are set from measurements first,⁠ then ratcheted. No aspirational numbers (protocol rule 6).︄_

**M6.1 — Bench coverage · 3 ad · kod-tools, kod-memory, kod-ast, kod-minimize, kod-tui, kod-provider benches/**

- Criterion: grep/walk/edit on large fixtures;︎ retrieval at 10k/100k entries; parse-cache hit/miss; minimizer throughput; TUI frame render;︉ SSE assembly. Hyperfine: cold `kod --version`,‎ `doctor`,‎ first-prompt latency (scripted provider).
- DoD: `cargo bench --workspace` covers ≥7 crates;‭ baseline numbers in `docs/CLAIMS.md`.⁯

**M6.2 — Perf gate + claims ledger · 2.5 ad · CI, docs/PERF-CLAIMS.md**

- Cached criterion baseline comparison on push (>10% p95 regression fails G10);⁠ startup + frame budgets committed to `docs/budgets.toml` **from M6.⁤1 measurements**;︌ claims ledger format (command, output, date, hardware).
- DoD: G10 live; a synthetic regression PR fails the gate (prove, revert).

**M6.3 — Feature-flag architecture · 3.5 ad · workspace + all crate Cargo.⁯tomls**

- Features: `tui` (default), `ast` (default), `anthropic`,﻿ `openai` (default), `telemetry`,︂ `jev`;︂ headless server build `--no-default-features --features openai` compiles and passes its test subset;︃ `cargo hack check --feature-powerset` (bounded depth) in CI; feature policy documented (F14).
- DoD: headless binary runs `serve` + `prompt`;⁭ powerset job green;︌ G0+G2.

**M6.4 — Binary-size program · 2.5 ad · kod-cli, kod-tui, kod-ast, binaries workflow**

- `cargo bloat --crates` top-20 tracked per release;⁤ gate syntect grammars/`ast` languages behind M6.⁭3 features;︂ restore the **30 MB musl ceiling as an enforced gate** (F8) in the binaries workflow;⁡ size-history artifact.
- DoD: measured size table (default vs headless) in claims ledger;⁮ ceiling enforced; G10+G13.

_*M6.5 — Compile-time & module seams · 2.5 ad · kod-core → kod-core-* (existing crates only)_*

- `cargo build --timings` artifact; identify the top-5 compile-time contributors;︈ move `swarm_runner`/`router`/`compaction_dispatcher` toward the existing `kod-core-*` crates **only where a measured compile-time win exists** — no splitting for aesthetics;⁠ dep-graph audit for cycles/over-linking.
- DoD: before/after timings in claims ledger;⁮ G0+G2+G3 (goldens byte-identical).

**M6.6 — Footprint & soak-lite · 2 ad · kod-core (output_spool), kod-memory, kod-tui**

- RSS budgets: idle TUI, 100k-file repo map (M4.8 fixture); redb page-cache config;⁠ spool caps enforced by test;︄ 1 h scripted soak in nightly (precursor to G15) checking RSS/fd/thread growth.
- DoD: budgets committed from measurement;︇ soak-lite nightly green.⁣

---

### R7 — Platform & release engineering · 18 ad · P0 for GA

**M7.1 — Restore the 6-target matrix · 4 ad · .github/workflows/binaries.yml (+ docs-toolkit upstream)**

- Targets: linux x86_64 gnu+musl,⁤ linux aarch64, macOS x86_64+arm64,︆ windows x86_64 (F8). Patch your reusable docs-toolkit workflow or inline the matrix;︉ cross via zigbuild/cross; per-target smoke: `--version` + `doctor --json` (qemu for aarch64);‌ sha256 + minisig (M3.7) on every archive.︉
- DoD: a release-candidate tag produces 6 verified archives;‭ G13.

**M7.2 — Unified release pipeline · 3 ad · release-plz.yml, cliff.toml, docs/RELEASE.md**

- One runbook: release-plz PR → merge → tag → binaries (M7.1) → SBOM/provenance/minisig attach → crates.︈io publish (M8.1) → install-channel bumps (M7.3); full dry-run rehearsal documented with output;‪ key/token inventory cross-referenced to M9.︍4 bus-factor runbook.⁬
- DoD: rehearsal completed end-to-end in dry-run;​ G13+G16.

**M7.3 — Install channels · 4 ad · kod-cli Cargo.toml, scripts/, companion repos**

- `cargo-binstall` metadata; `install.sh` with sha256+minisig verification;⁣ Homebrew tap; Scoop bucket; winget PR; Nix flake; headless Docker image (`kod serve`).‎ Every channel gets a CI smoke-install test on its platform.⁮
- DoD: ≥5 channels install-and-run verified in CI;⁣ README install section rewritten to measured reality;︍ G13.

**M7.4 — Reproducible builds · 2 ad · release workflow, docs**

- Two-run byte-identity check for musl (strip+fat-LTO should be deterministic;︈ `SOURCE_DATE_EPOCH`);︈ document the verification command;︌ gate only after identity is measured stable across runners.︊
- DoD: identity measurement in claims ledger;⁮ verification docs.

**M7.5 — Windows parity · 2.5 ad · kod-tools (patch, paths), kod-core-serve (transport), kod-tui**

- Path-semantics audit (UNC, long paths, CRLF in patch/edit), console VT handling,⁯ named-pipe transport tests in CI (transport exists — extend), installer smoke; remaining gaps documented,︋ not hidden.
- DoD: Windows G2 fully green incl.︍ new tests; gap list in docs.‌

**M7.6 — macOS signing decision · 1 ad · docs/RELEASE.md**

- Decision record: notarization cost/benefit for a solo OSS maintainer;⁯ if skipped, ad-hoc codesign + documented Gatekeeper path;︉ if adopted, wire into M7.‍1.‍
- DoD: decision recorded with rationale;︋ whichever path chosen is tested.︋

**M7.7 — Support & version policy · 1.5 ad · SUPPORT.md, docs/**

- Supported versions table;‬ MSRV policy (N-2 stable, bump = minor release + changelog note);︄ edition policy; deprecation cycle (≥1 minor with warning);︅ `commit-check` (exists) enforced on PR titles.︈
- DoD: policy docs linked from README/CONTRIBUTING; G4.

---

### R8 — Library API & crates.io · 16 ad · P0 for “library” readiness

**M8.1 — Unblock publishing · 3.5 ad · workspace Cargo.toml, typesafe-ai-rs (your repo), provider crates**

- Publish `elcoosp/typesafe-ai-rs` v0.‎1.‎0 to crates.‪io (you own it) or vendor it behind the `jev` feature; replace the git pin with a version req (F9); audit `adk-core/adk-model 2.2` (license, maintenance, MSRV) and isolate behind provider features (M6.3); shrink `docs/publish-blocked.txt` to empty.
- DoD: publish dry-run job green with **zero** allowlist entries and `exit 0` removed (M0.3 mechanism); G5.

**M8.2 — Public-API governance · 2.5 ad · CI, docs/api/**

- `cargo public-api` snapshot per publishable crate committed under `docs/api/`;︉ `cargo-semver-checks` PR job (G12); intentional-break protocol: changelog entry + migration note + snapshot update in same PR.‬
- DoD: G12 live; a deliberate breaking change fails CI (prove, revert).

**M8.3 — Embedder facade + examples · 3 ad · new `crates/kod` facade (sanctioned), examples/**

- Facade crate `kod` re-exporting engine/provider/tools/config with a prelude so embedders take one dependency;︍ `examples/embedded_agent.rs` running a full tool loop against MockProvider offline;⁮ `pub(crate)` audit: stop re-exporting all of `kod-core-state` through `kod-core`'s public surface where not needed (keep characterization tests byte-identical).
- DoD: example runs in CI (`cargo run --example`); facade doctests; G2+G12.

**M8.4 — Doc completeness for libraries · 2.5 ad · leaf crates, kod-tools**

- `#![deny(missing_docs)]` on public API of leaf crates (types/error/config/provider/…); replace the `unimplemented!()` doc placeholders in `kod-tools/src/lib.rs` example with real compiling code; deny `broken_intra_doc_links` in the docs job.
- DoD: G4 with denies; every public type has at least one compiling example or an explicit `# No example` rationale.

**M8.5 — Stability contract · 2 ad · docs/STABILITY.md**

- What stabilizes at 1.0: wire types, `Tool` + `LlmProvider` traits, config schema, session-log format, CLI exit codes, serve protocol v1. What stays unstable: engine internals, TUI, jev. Experimental modules feature-gated. This doc is the 1.0 checklist backbone (M10.3).
- DoD: contract reviewed against `docs/api/` snapshots; G4+G16.

**M8.6 — Format versioning · 2.5 ad · kod-core-state (session_log, trace), kod-core (fixture), docs/schemas/**

- Schema-version fields on JSONL session logs, traces, fixtures; replay/migration tests across versions (old log → new kod); export JSON Schemas under `docs/schemas/` and validate in CI.
- DoD: cross-version replay tests; schema validation job; G2+G9.

---

### R9 — Docs, community & launch · 14 ad · P1

**M9.1 — Docs completeness ratchet · 3 ad · kod-docs, scripts/check-docs.sh**

- Every subcommand: guide section + reference entry; every config key: default + clamp range; every tool: schema + permissions + example; EN/FR parity enforced (M0.7); versioned docs + `llms.txt` via your docs-toolkit pipeline.
- DoD: drift script extended checks green; G4.

**M9.2 — Tutorials with proof · 2.5 ad · kod-docs tutorials/**

- Quickstart with a real recorded Ollama transcript; first-session; skill-authoring; swarm; remote/daemon; Zed editor. Commit `vhs` tapes + asciinema casts; a script extracts every documented command and validates it against `--help` (no invented flags).
- DoD: command-validation script in G4; casts embedded.

**M9.3 — examples/ directory · 2 ad · examples/**

- ≥8 runnable examples: custom tool, custom provider, embedded engine (M8.3), MCP server config, hooks, policy config, swarm goal, telemetry collector (docker-compose). All run offline in CI.
- DoD: `cargo run --example` matrix in G2.

**M9.4 — Community & bus-factor · 1.5 ad · .github/, docs/MAINTENANCE.md**

- Discussions on; `good-first-issue` seeds mapped to roadmap ids; CONTRIBUTING with gate commands + §0 protocol; **bus-factor runbook**: release keys, publish tokens, infra inventory, recovery steps (solo maintainer = documented single point of failure until a co-maintainer exists).
- DoD: runbook committed (secrets referenced, never embedded); triage labels live.

**M9.5 — Launch kit · 3 ad · docs/launch/, README**

- Positioning one-pager (local-first, auditable tool loop, your model); comparison matrix vs aider/claude-code/opencode/goose using **measured claims only**; demo GIF pipeline (vhs); Show HN / r/rust checklist; badge truth audit (M0.1); landing polish. Apply your oss-virality-strategist workflow.
- DoD: every comparative claim has a ledger entry; launch checklist reviewed.

**M9.6 — Feedback loop · 2 ad · docs/, .github/**

- Issue→roadmap triage cadence; opt-in privacy-preserving telemetry **design doc** (off by default, no implementation without explicit decision); design-partner interview template; first-10-users onboarding checklist.
- DoD: process docs live; telemetry design reviewed against M3.3 egress proof.

---

### R10 — GA gate & operations · 10 ad · P0

**M10.1 — 72 h soak · 3.5 ad · scripts/soak.sh, docs/OPERATIONS.md**

- Scripted soak: chat+agent+swarm cycles vs local Ollama, remote attach/detach storms, skill hot-reload churn, memory growth; measure RSS/fd/thread curves, crash count, approval deadlocks; G15 thresholds from M6.6 budgets.
- DoD: 72 h run with zero crashes and bounded growth; curves archived as evidence.

**M10.2 — Incident runbook · 2 ad · docs/RUNBOOK.md**

- Detection+recovery for: corrupted memory db (M1.4), poisoned skill (M5.7 provenance), runaway budget (M4.7), stuck approval (M4.5), stale socket (M3.8), provider outage (M2.3 fallback chains). Every entry: symptom → doctor field → exact command.
- DoD: each incident drilled once in a test or scripted drill; cross-linked from TROUBLESHOOTING.

**M10.3 — GA gate & v1.0.0 · 2.5 ad · everything**

- G-FINAL: G0–G14 green, zero open P0/P1, panic budget ≤ target, publish allowlist empty, 6-target archives verified, ≥5 install channels live, evals ledger current, threat model reviewed, soak clean, STABILITY contract satisfied. Tag `v1.0.0`; publish crates in dep order; launch per M9.5.
- DoD: the tag exists and every claim in the launch post traces to evidence.

**M10.4 — Post-GA cadence · 2 ad · docs/MAINTENANCE.md, .github/**

- Monthly patch / quarterly minor cadence; dependabot auto-merge policy (patch-level, gates green); quarterly security review (threat model + fuzz triage + audit); roadmap v2 seeding from triage.
- DoD: cadence calendar + auto-merge rules live.

---

## 3. Machine-readable ratchet skeleton (`docs/roadmap-status.toml`)

```toml
schema = 1
baseline_commit = "f33bf699"
roadmap = "docs/ROADMAP-PRODUCTION.md"

# status: todo | in-progress | done | blocked
# done requires evidence (shas, test names, measured outputs). Budgets live in docs/budgets.toml.

[[m]] id="M0.1" rel="R0" est=2.0 deps=[] gates=["G4"] status="todo" evidence=[]
[[m]] id="M0.2" rel="R0" est=1.5 deps=[] gates=["G16"] status="todo" evidence=[]
[[m]] id="M0.3" rel="R0" est=2.0 deps=["M0.2"] gates=["G1","G16"] status="todo" evidence=[]
[[m]] id="M0.4" rel="R0" est=3.0 deps=["M0.3"] gates=["G1","G2","G3"] status="todo" evidence=[]
[[m]] id="M0.5" rel="R0" est=2.0 deps=["M0.1"] gates=["G4","G16"] status="todo" evidence=[]
[[m]] id="M0.6" rel="R0" est=1.5 deps=[] gates=["G4"] status="todo" evidence=[]
[[m]] id="M0.7" rel="R0" est=2.0 deps=["M0.1","M0.5"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M1.1" rel="R1" est=1.5 deps=["M0.3"] gates=["G6"] status="todo" evidence=[]
[[m]] id="M1.2" rel="R1" est=5.0 deps=["M1.1"] gates=["G2","G3","G6"] status="todo" evidence=[]
[[m]] id="M1.3" rel="R1" est=3.0 deps=["M1.1"] gates=["G2","G6"] status="todo" evidence=[]
[[m]] id="M1.4" rel="R1" est=2.5 deps=[] gates=["G2"] status="todo" evidence=[]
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
[[m]] id="M3.7" rel="R3" est=3.0 deps=[] gates=["G5","G8"] status="todo" evidence=[]
[[m]] id="M3.8" rel="R3" est=2.5 deps=[] gates=["G2","G8"] status="todo" evidence=[]
[[m]] id="M3.9" rel="R3" est=2.0 deps=["M3.7"] gates=["G2"] status="todo" evidence=[]
[[m]] id="M4.1" rel="R4" est=4.0 deps=["M1.7","M2.1"] gates=["G9"] status="todo" evidence=[]
[[m]] id="M4.2" rel="R4" est=2.5 deps=[] gates=["G14"] status="todo" evidence=[]
[[m]] id="M4.3" rel="R4" est=1.5 deps=["M2.8"] gates=["G14"] status="todo" evidence=[]
[[m]] id="M4.4" rel="R4" est=3.5 deps=["M4.1"] gates=["G2","G9"] status="todo" evidence=[]
[[m]] id="M4.5" rel="R4" est=3.0 deps=["M3.8","M4.1"] gates=["G2","G9"] status="todo" evidence=[]
[[m]] id="M4.6" rel="R4" est=2.0 deps=["M1.4"] gates=["G2","G14"] status="todo" evidence=[]
[[m]] id="M4.7" rel="R4" est=2.0 deps=["M2.5","M4.1"] gates=["G2","G9"] status="todo" evidence=[]
[[m]] id="M4.8" rel="R4" est=2.0 deps=[] gates=["G2"] status="todo" evidence=[]
[[m]] id="M4.9" rel="R4" est=1.5 deps=["M4.1"] gates=["G2","G9"] status="todo" evidence=[]
[[m]] id="M5.1" rel="R5" est=3.0 deps=["M1.3"] gates=["G2"] status="todo" evidence=[]
[[m]] id="M5.2" rel="R5" est=3.0 deps=[] gates=["G2"] status="todo" evidence=[]
[[m]] id="M5.3" rel="R5" est=2.0 deps=["M5.2"] gates=["G2"] status="todo" evidence=[]
[[m]] id="M5.4" rel="R5" est=2.5 deps=[] gates=["G2","G4"] status="todo" evidence=[]
[[m]] id="M5.5" rel="R5" est=1.5 deps=["M2.9","M3.3","M3.4","M1.4"] gates=["G2","G4"] status="todo" evidence=[]
[[m]] id="M5.6" rel="R5" est=2.0 deps=["M3.8"] gates=["G2","G8"] status="todo" evidence=[]
[[m]] id="M5.7" rel="R5" est=2.5 deps=[] gates=["G2","G4"] status="todo" evidence=[]
[[m]] id="M5.8" rel="R5" est=2.0 deps=[] gates=["G2"] status="todo" evidence=[]
[[m]] id="M5.9" rel="R5" est=1.5 deps=["M4.5"] gates=[] status="todo" evidence=[]
[[m]] id="M6.1" rel="R6" est=3.0 deps=[] gates=["G10"] status="todo" evidence=[]
[[m]] id="M6.2" rel="R6" est=2.5 deps=["M6.1"] gates=["G10"] status="todo" evidence=[]
[[m]] id="M6.3" rel="R6" est=3.5 deps=["M0.3"] gates=["G0","G2"] status="todo" evidence=[]
[[m]] id="M6.4" rel="R6" est=2.5 deps=["M6.3"] gates=["G10","G13"] status="todo" evidence=[]
[[m]] id="M6.5" rel="R6" est=2.5 deps=["M6.1"] gates=["G0","G2","G3"] status="todo" evidence=[]
[[m]] id="M6.6" rel="R6" est=2.0 deps=["M4.8","M6.1"] gates=["G10"] status="todo" evidence=[]
[[m]] id="M7.1" rel="R7" est=4.0 deps=["M3.7","M6.4"] gates=["G13"] status="todo" evidence=[]
[[m]] id="M7.2" rel="R7" est=3.0 deps=["M7.1","M8.1"] gates=["G13","G16"] status="todo" evidence=[]
[[m]] id="M7.3" rel="R7" est=4.0 deps=["M7.1"] gates=["G13"] status="todo" evidence=[]
[[m]] id="M7.4" rel="R7" est=2.0 deps=["M7.1"] gates=["G13"] status="todo" evidence=[]
[[m]] id="M7.5" rel="R7" est=2.5 deps=["M3.4","M3.8"] gates=["G2"] status="todo" evidence=[]
[[m]] id="M7.6" rel="R7" est=1.0 deps=["M7.1"] gates=["G13"] status="todo" evidence=[]
[[m]] id="M7.7" rel="R7" est=1.5 deps=[] gates=["G4"] status="todo" evidence=[]
[[m]] id="M8.1" rel="R8" est=3.5 deps=["M0.3","M6.3"] gates=["G5"] status="todo" evidence=[]
[[m]] id="M8.2" rel="R8" est=2.5 deps=["M8.1"] gates=["G12"] status="todo" evidence=[]
[[m]] id="M8.3" rel="R8" est=3.0 deps=["M8.2"] gates=["G2","G12"] status="todo" evidence=[]
[[m]] id="M8.4" rel="R8" est=2.5 deps=["M0.1"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M8.5" rel="R8" est=2.0 deps=["M8.2"] gates=["G4","G16"] status="todo" evidence=[]
[[m]] id="M8.6" rel="R8" est=2.5 deps=["M4.1"] gates=["G2","G9"] status="todo" evidence=[]
[[m]] id="M9.1" rel="R9" est=3.0 deps=["M0.7","M5.1","M5.4"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M9.2" rel="R9" est=2.5 deps=["M9.1"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M9.3" rel="R9" est=2.0 deps=["M8.3"] gates=["G2"] status="todo" evidence=[]
[[m]] id="M9.4" rel="R9" est=1.5 deps=["M0.6"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M9.5" rel="R9" est=3.0 deps=["M6.2","M9.2"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M9.6" rel="R9" est=2.0 deps=["M3.3"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M10.1" rel="R10" est=3.5 deps=["M6.6","M4.4","M4.5"] gates=["G15"] status="todo" evidence=[]
[[m]] id="M10.2" rel="R10" est=2.0 deps=["M5.5","M4.6"] gates=["G4"] status="todo" evidence=[]
[[m]] id="M10.3" rel="R10" est=2.5 deps=["M7.2","M7.3","M8.5","M9.5","M10.1","M10.2"] gates=["G0","G1","G2","G3","G4","G5","G6","G7","G8","G9","G10","G11","G12","G13","G14","G15","G16"] status="todo" evidence=[]
[[m]] id="M10.4" rel="R10" est=2.0 deps=["M10.3"] gates=["G16"] status="todo" evidence=[]
```

## 4. Critical path & parallelism

```
R0 (14 ad) ──┬─▶ R1 (22) ─┐
             ├─▶ R2 (20) ─┼─▶ R4 (22) ─┐
             ├─▶ R3 (24) ─┘            ├─▶ R7 (18) ─┐
             └─▶ R6.3 ──▶ R8.1 ─▶ R8 ──┘            ├─▶ R10 (10) ─▶ v1.0.0
                 R5 (20) after R1.3/R3 core ─▶ R9 (14) ─┘
```

R1/R2/R3 are independent tracks after R0 and can run as interleaved sessions; R7.2 is the join point that needs R8.1 (crates.io) — start M8.1 early (it's mostly work in your _other_ repo, `typesafe-ai-rs`). **Total ≈196 agent-days**; at 3 milestones/session and your 10-hour agent days, that's roughly 30–35 sessions to GA.

---

Two honest caveats from the read: (1) the unwrap census is a heuristic (pre-`#[cfg(test)]` split) — M1.1 replaces it with an exact syn-based baseline before any budget is enforced; (2) the CI comment claiming providers are blocked by the `typesafe-ai-rs` git pin may be stale (providers list `adk-*`, `kod-core` lists `typesafe-ai-rs`) — M8.1 verifies the actual dependency chain via `cargo tree` before choosing publish order. Everything else above is verified at `f33bf699`. Want me to also generate the `AGENTS.md` + `scripts/roadmap.sh` + first session prompt for R0 as paste-ready files?
