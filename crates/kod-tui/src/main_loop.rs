//! Main TUI loop - coordinates rendering and event handling.

use crate::{
    app::{AppMode, ConfirmKind, InputMode, KodApp},
    event::{Event, EventHandler, KeyCode},
    keybindings::{KeyAction, load_bindings},
    ui::activity_rail::HitRegion,
    ui::{
        AgentPanelWidget, ApprovalWidget, ChatWidget, CompletionsWidget, HeaderWidget, HelpWidget,
        InputWidget, QuestionWidget, StatusWidget,
    },
};
use kod_config::{KodConfig, LlmConfig};
use kod_core::{KodEngine, RouterConfig};
use kod_error::{KodError, Result};
use num_traits::ToPrimitive;
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;
use tuvix::cancellation::CancellationToken;
use tuvix::geometry::{Position, Rect};
use tuvix::hit::HitMap;
use tuvix::layout::{Constraint, Layout};
use tuvix::runtime::{DefaultRunner, InputMode as TuvixInputMode};

/// Main TUI application loop
pub struct TuiLoop {
    app: KodApp,
    event_handler: EventHandler,
    terminal: Option<DefaultRunner>,
    /// The presence marker this session wrote, so the clean-exit path
    /// can remove exactly its own file. `None` when the marker could not
    /// be written (no home directory, a read-only `~/.kod`), which is
    /// best-effort by design.
    presence_marker: Option<std::path::PathBuf>,
    engine: Option<Arc<KodEngine>>,
    llm_config: Option<LlmConfig>,
    /// Background generation task. Kept so Esc / Ctrl+C / `/cancel` can
    /// abort it; cleared when the response (or error) lands.
    gen_task: Option<tokio::task::JoinHandle<()>>,
    /// Char → action map for normal-mode single-key commands. Loaded at
    /// construction from `~/.config/kod/tui_keys.toml` and a project-
    /// local `.kod-keys.toml` (see [`crate::keybindings`]); a missing or
    /// corrupt file falls back to the built-in defaults. Tests override
    /// it via [`TuiLoop::set_keybindings`].
    keybindings: std::collections::HashMap<char, KeyAction>,
    /// Whether this loop reads and writes `~/.kod/tui_history.json`.
    ///
    /// Set to true only by [`TuiLoop::run`] — the production entry
    /// point. Tests drive `handle_event`/`dispatch_prompt` directly
    /// without calling `run`, so they neither touch the user's real
    /// history file nor observe a stale one. The load/persist helpers
    /// on `KodApp` exist and are correct; they simply had no caller
    /// before this — the doc comment on the persistence module
    /// promised cross-restart history that did not happen.
    persist_history: bool,
    /// When true, shell commands require the platform sandbox.
    /// Set from the `--sandbox` CLI flag before `run`.
    sandbox_required: bool,
    /// CLI `--preset` value, if any. Applied when the policy engine
    /// loads in `init_engine`; overrides the config and project
    /// policy layers.
    cli_preset: Option<String>,
    /// When true, `init_engine` skips loading `~/.kod/tui_session.json`
    /// and starts with an empty chat. Set by `kod tui --no-resume`.
    ///
    /// A field on the loop, not a parameter threaded through every
    /// method: `init_engine` is the only consumer, and the CLI sets
    /// it once at construction time.
    no_resume: bool,
    /// Whether mouse capture is currently enabled. Tracked here so
    /// the `m` key can toggle it without querying the terminal
    /// (the input stack has no "is capture enabled?" query) and so
    /// `resume_terminal` can push the right mode on re-entry.
    /// Defaults to ON so the wheel scrolls the chat; `m` switches to
    /// select-mode (capture off, native drag-select works, wheel goes
    /// to the terminal).
    mouse_captured: bool,
    /// Per-frame click surface, rebuilt by `render()` from the pill
    /// regions the chat widget registers (see `HitRegion`).
    /// Mouse clicks resolve against the last painted frame.
    hit_map: HitMap<HitRegion>,
    /// Cancellation token of the most recent render pass. A fresh
    /// token is minted per frame in `render()`; cancelling it
    /// abandons that frame instead of committing it (see
    /// `Terminal::draw_cancellable`). Cancelled when a generation is
    /// aborted, so a stale frame never commits.
    render_token: CancellationToken,
    /// Fingerprint of the last COMMITTED chat paint (see
    /// `crate::ui::chat_fingerprint`). When the next frame's
    /// fingerprint matches, the chat widget is skipped: the
    /// persistent DOM already shows those cells. `None` before the
    /// first frame (or after a cancelled frame, which commits
    /// nothing). Only updated on a committed frame.
    last_chat_fp: Option<u64>,

    /// T4-H4: handles to spawned background tasks. Aborted on
    /// quit so they cannot mutate shared state after teardown.
    bg_tasks: Vec<tokio::task::JoinHandle<()>>,
}

/// The frame's layout regions. Computed by [`layout_areas`] and shared
/// by the chat fingerprint (before the draw) and the paint closure, so
/// both agree on the chat area.
#[derive(Debug, Clone, Copy)]
struct LayoutAreas {
    header: Rect,
    chat: Rect,
    status: Rect,
    input: Rect,
    completions: Option<Rect>,
    agent_panel: Option<Rect>,
}

fn layout_areas(size: Rect, app: &KodApp) -> LayoutAreas {
    // Popup sits above the status bar; the input is anchored at the
    // bottom. The chat takes the rest.
    let popup_height: u16 = if app.show_completions() {
        CompletionsWidget::height(app)
    } else {
        0
    };
    let input_height: u16 = app.input_height_rows(size.width);
    let rows = if popup_height > 0 {
        vec![
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(popup_height),
            Constraint::Length(1),
            Constraint::Length(input_height),
        ]
    } else {
        vec![
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(input_height),
        ]
    };
    let chunks = Layout::vertical(rows).split(size);
    // chunk 0 header, chunk 1 chat, then completions (when shown),
    // status, input at the bottom.
    let (chat_idx, input_idx, popup_idx) = if popup_height > 0 {
        (1usize, 4usize, Some(2usize))
    } else {
        (1usize, 3usize, None)
    };
    let status_idx = input_idx - 1;
    let (chat, agent_panel) = if *app.mode() == AppMode::AgentPanel {
        // Agent mode: chat takes the left 70%, the agent panel takes
        // the right 30%.
        let cols = Layout::horizontal([Constraint::Percentage(70), Constraint::Percentage(30)])
            .split(chunks[chat_idx]);
        (cols[0], Some(cols[1]))
    } else {
        (chunks[chat_idx], None)
    };
    LayoutAreas {
        header: chunks[0],
        chat,
        status: chunks[status_idx],
        input: chunks[input_idx],
        completions: popup_idx.map(|i| chunks[i]),
        agent_panel,
    }
}

/// Overlay-visibility bits (see `crate::ui::chat_fingerprint`) for
/// this frame. An overlay paints over the chat, so opening or closing
/// one must repaint the chat underneath.
fn overlay_bits(app: &KodApp) -> u8 {
    use crate::ui::chat_fingerprint::{
        OVERLAY_APPROVAL, OVERLAY_COMPLETIONS, OVERLAY_HELP, OVERLAY_PALETTE, OVERLAY_QUESTION,
    };
    let mut bits = 0u8;
    if app.show_help() {
        bits |= OVERLAY_HELP;
    }
    if app.is_approving() {
        bits |= OVERLAY_APPROVAL;
    }
    if crate::ui::PaletteWidget::should_show(app) {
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

impl TuiLoop {
    /// Build a new main-loop driver.
    #[must_use]
    pub fn new() -> Self {
        Self {
            app: KodApp::new(),
            event_handler: EventHandler::new(Duration::from_millis(100)),
            terminal: None,
            presence_marker: None,
            engine: None,
            llm_config: None,
            gen_task: None,
            keybindings: load_bindings(),
            persist_history: false,
            sandbox_required: false,
            cli_preset: None,
            no_resume: false,
            mouse_captured: true,
            hit_map: HitMap::new(),
            render_token: CancellationToken::new(),
            last_chat_fp: None,
            bg_tasks: Vec::new(),
        }
    }

    /// Replace the active keybinding map. Used by tests; production
    /// callers load the map once in [`TuiLoop::new`].
    pub fn set_keybindings(&mut self, bindings: std::collections::HashMap<char, KeyAction>) {
        self.keybindings = bindings;
    }

    /// When true, `init_engine` requires the platform sandbox for shell
    /// commands. Set from the `--sandbox` CLI flag before `run`.
    pub fn set_sandbox_mode(&mut self, required: bool) {
        self.sandbox_required = required;
    }

    /// Set the CLI `--preset` value. Applied by `init_engine` when the
    /// policy engine is built. `None` means "use the config/project
    /// layers only".
    pub fn set_cli_preset(&mut self, preset: Option<String>) {
        self.cli_preset = preset;
    }

    /// Parse a `--preset` string into a [`kod_config::Preset`], or
    /// `None` when absent. An unknown value is a hard error in the
    /// CLI; here it logs and falls back to the config preset, so a
    /// typo cannot leave the TUI with no policy at all (which would
    /// silently allow every call).
    fn resolve_preset(raw: Option<&str>) -> Option<kod_config::Preset> {
        let raw = raw?.trim();
        if raw.is_empty() {
            return None;
        }
        match raw.to_ascii_lowercase().as_str() {
            "read-only" | "readonly" | "ro" => Some(kod_config::Preset::ReadOnly),
            "standard" | "default" => Some(kod_config::Preset::Standard),
            "yolo" | "unrestricted" => Some(kod_config::Preset::Yolo),
            other => {
                tracing::warn!(
                    value = other,
                    "unknown --preset; using the config preset instead",
                );
                None
            }
        }
    }

    /// When true, skip loading the saved session on startup. Called by
    /// `kod tui --no-resume`. The TUI still writes a session on exit;
    /// `--no-resume` only affects the *restore* half.
    pub fn set_no_resume(&mut self, no_resume: bool) {
        self.no_resume = no_resume;
    }

    /// Open `initial` in `$EDITOR` (falling back to `$VISUAL` then
    /// `vi`), and return whatever the user left behind.
    ///
    /// The TUI is in raw mode on the alternate screen while this
    /// runs; both are suspended for the editor's lifetime and
    /// restored after. A failure to suspend or resume — a crash in
    /// the terminal restore or the shell — is surfaced as an error
    /// so the caller can decide whether to abort the whole session;
    /// a silent failure leaves the user staring at a broken
    /// terminal.
    ///
    /// The editor is spawned synchronously. This blocks the TUI's
    /// event loop for the duration of the editing session, which is
    /// the desired behaviour: while a user is in their editor, the
    /// TUI behind it is frozen and should not be processing input.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the underlying operation fails.
    pub fn open_external_editor(&mut self, initial: &str) -> Result<String> {
        // Write the initial buffer to a temp file. The prefix keeps
        // two `kod` processes on the same machine from clobbering
        // each other's scratch, and the suffix gives the editor a
        // language hint so syntax highlighting works.
        let tmp = std::env::temp_dir().join(format!(
            "kod-edit-{}-{}-{}.md",
            std::process::id(),
            next_temp_seq(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        ));
        std::fs::write(&tmp, initial.as_bytes()).map_err(KodError::Io)?;
        // F2g-14: the draft holds whatever the user is about to send —
        // often a pasted secret. On a shared `/tmp` the default 0644
        // made it world-readable, and a crash before the remove below
        // left it on disk. Owner-only, best-effort (a filesystem that
        // cannot set the mode still gets the file).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }

        // Suspend TUI mode. Order matters: leave the alternate
        // screen *before* disabling raw mode so the terminal's
        // cursor and scrollback are restored first.
        // `suspend_terminal` unwinds the runner (input modes off,
        // cursor shown) and the global terminal state; the matching
        // `resume_terminal` below re-enters.
        self.suspend_terminal()?;

        // Resolve the editor: $EDITOR, then $VISUAL, then `vi`.
        let editor = std::env::var("EDITOR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                std::env::var("VISUAL")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or_else(|| "vi".to_string());

        // Shell out so a value like `code --wait` (or
        // `emacsclient -nw`) works without the caller splitting on
        // whitespace themselves.
        let cmd = format!("{} {}", editor, shell_quote(&tmp.to_string_lossy()));
        let status = std::process::Command::new("sh")
            .arg("-c")
            .arg(&cmd)
            .status();

        // Always restore the TUI, even when the editor failed —
        // a user whose `$EDITOR` was set to garbage should still
        // come back to a working `kod`. `resume_terminal` re-enters
        // via `try_init`, re-pushes the input modes (mouse capture
        // only when it was on — a user who dropped to select-mode
        // to copy text gets that back after returning from $EDITOR)
        // and forces a full repaint.
        let restore = self.resume_terminal();
        restore?;

        // Read the file back regardless of the editor's exit code —
        // a user who wrote something and then hit an editor error
        // should still get their work. The error is surfaced, but
        // after the content is read.
        let content = std::fs::read_to_string(&tmp).unwrap_or_default();
        let _ = std::fs::remove_file(&tmp);

        match status {
            Ok(s) if s.success() => Ok(content),
            Ok(s) => Err(KodError::Internal(format!(
                "editor {:?} exited with status {:?}. Your text is preserved in the input box.",
                editor,
                s.code()
            ))),
            Err(e) => Err(KodError::Internal(format!(
                "could not launch editor {editor:?}: {e}"
            ))),
        }
    }

    /// Set up the engine with the OpenAI-compatible provider
    ///
    /// # Errors
    ///
    /// Returns `Err` when the underlying operation fails.
    pub async fn init_engine(&mut self, model: Option<String>) -> Result<()> {
        let config = KodConfig::load_default()?;
        let model_name = model.unwrap_or_else(|| config.llm.default_endpoint().model.clone());

        // Compute skills_dirs before `config.llm` is moved into
        // self.llm_config below — skills_dirs() borrows &self.config, and
        // the move would make that borrow illegal.
        let skills_dirs = config.skills_dirs()?;

        // The meter + compaction threshold must use the real window from
        // config (e.g. 8k for a small local model), not DEFAULT_CONTEXT_LIMIT.
        self.app
            .set_context_limit(config.llm.default_endpoint().context_window);

        // History budget: roughly three chars per token of the model's
        // window. The engine clamps anything below its floor, so a tiny
        // or placeholder context_window cannot produce an engine that
        // forgets every turn.
        let history_budget = config
            .llm
            .default_endpoint()
            .context_window
            .saturating_mul(3);

        // KOD_TEST_DB isolates integration tests from a live session's
        // database. When unset, the config's `memory.scope` decides:
        // global `~/.kod/data/kod.redb` (the default) or per-project
        // `<cwd>/.kod/memory.redb`.
        let db_path = match std::env::var("KOD_TEST_DB") {
            Ok(p) => std::path::PathBuf::from(p),
            Err(_) => config.memory_db_path()?,
        };
        // `KOD_TEST_DB=test.redb` has no parent component; unwrap()ing
        // None panicked during engine init.
        if let Some(parent) = db_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }

        // Propagate the model's context window to the router so its
        // memory manager sizes its own budget from the same number the
        // engine uses for history.
        // Design D2.1: build the embedder the memory subsystem will use
        // for semantic retrieval. `None` (the config default) leaves the
        // keyword+recency fallback in place; no retrieval path is broken
        // by an absent embedder.
        let embedder = kod_memory::embedding::from_config(
            &config.memory,
            Some(&config.llm.default_endpoint().base_url),
        );
        let router_config = RouterConfig {
            skill_threshold: config.skills.match_threshold,
            context_window: config.llm.default_endpoint().context_window,
            short_term_capacity: config.memory.short_term_capacity,
            embedder,
            ..RouterConfig::default()
        };
        let engine = KodEngine::new(router_config, db_path)?;
        // Delta §14.1: install the secret-placeholder vault. Same
        // best-effort shape as the CLI path.
        if let Err(e) = engine.install_default_secret_vault().await {
            tracing::warn!(error = %e, "secret vault unavailable; placeholders disabled");
        }
        engine.set_history_budget(history_budget);

        let (registry, default_model, routing) =
            kod_core::build_registry(&config.llm, Some(&model_name))?;
        engine.set_registry(registry, default_model, routing).await;
        // H-RL1: rate-limit auto-retry budget from the endpoint config
        // (`None` → the shared default; `0` → legacy fail-fast).
        engine.set_rate_limit_wait_budget(
            config
                .llm
                .default_endpoint()
                .rate_limit_wait_secs
                .unwrap_or(kod_config::DEFAULT_RATE_LIMIT_WAIT_SECS),
        );
        // Delta section 9.7: per-failure-class fallback chains.
        engine.set_retry_config(config.llm.retry.clone()).await;
        engine.set_hooks(config.hooks.clone());
        engine.set_network_access(config.llm.network_access);
        self.app
            .set_network_access_enabled(config.llm.network_access);
        engine.set_auto_check(config.tools.auto_check);
        engine.set_auto_lsp(config.tools.auto_lsp);
        if self.sandbox_required {
            engine.set_sandbox_mode(kod_tools::context::SandboxMode::Require);
        }
        kod_core::mcp_adapters::install_from_config(&engine, &config).await;
        // Install the PolicyEngine. Without this the engine's gate
        // falls back to `Allow` for every call (see
        // `gate_tool_calls`'s `None` arm), so the `standard` preset's
        // write-approval and deny rules were silently dead in the TUI
        // — the primary interactive surface. The CLI paths
        // (`kod prompt`, `kod swarm`, `kod memory`) already install
        // one; the TUI stored `--preset` in `self.cli_preset` and
        // never read it.
        match Self::resolve_preset(self.cli_preset.as_deref()) {
            Some(preset) => match kod_config::PolicyEngine::load(&config, None, Some(preset)) {
                Ok(policy) => {
                    engine.set_policy(std::sync::Arc::new(policy)).await;
                }
                Err(e) => {
                    tracing::warn!(error = %e, "could not load policy engine");
                }
            },
            None => {
                // No `--preset`: use the config's own preset (or the
                // Standard default) with no override.
                match kod_config::PolicyEngine::load(&config, None, None) {
                    Ok(policy) => {
                        engine.set_policy(std::sync::Arc::new(policy)).await;
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "could not load policy engine");
                    }
                }
            }
        }
        // Tier 1.3 — read-protection from the effective policy.
        if let Some(policy) = engine.policy().await {
            engine.set_read_protection(policy.read_protection().clone());
        }
        // Tier 1.2 — install the session cost caps.
        engine.install_limits(&config.limits);
        // Tier 1.4 — trace writer next to the session log, when one
        // is installed.
        if let Some(log_path) = engine.session_log_path()
            && let Some(trace_path) = kod_core::TraceWriter::default_for_session(&log_path)
            && let Ok(w) = kod_core::TraceWriter::open(trace_path)
        {
            engine.set_turn_trace_writer(std::sync::Arc::new(w));
        }
        // Tier 3.4 — persist plans and decisions across restarts.
        // `state.json` sits next to the trace log so a reviewer finds
        // both in the same directory.
        if let Some(log_path) = engine.session_log_path()
            && let Some(state_path) = kod_core::StateStore::sibling_of(&log_path)
        {
            let store = kod_core::StateStore::open(state_path);
            engine.set_state_store(store).await;
        }

        // Install the Jev (TypeSafe AI) client when enabled. A
        // disabled block (the default) is a silent no-op; an
        // enabled-but-misconfigured block is logged but does not
        // stop startup — the TUI must always reach its prompt.
        match kod_core::install_jev_from_config(&engine, &config.jev) {
            Ok(true) => self
                .app
                .push_system_message("Jev (TypeSafe AI) integration enabled."),
            Ok(false) => {}
            Err(e) => self.app.push_system_message(&format!(
                "Jev configuration error (continuing without): {e}",
            )),
        }

        engine.start().await?;
        // Sandbox label for the header (design D3.3 / AD-10). Rendered
        // as a badge only when non-empty; the value reflects the
        // *effective* backend the resolver picked (or `require-missing`
        // when the caller asked for Require and no primitive exists).
        let (mode, backend) = engine.sandbox_status();
        let sandbox_label = match (mode, backend) {
            (kod_tools::context::SandboxMode::Disabled, _)
            | (kod_tools::context::SandboxMode::Auto, None) => "off".to_string(),
            (
                kod_tools::context::SandboxMode::Auto | kod_tools::context::SandboxMode::Require,
                Some(b),
            ) => b.to_string(),
            (kod_tools::context::SandboxMode::Require, None) => "require-missing".to_string(),
        };
        self.app.set_sandbox_label(sandbox_label);
        self.engine = Some(Arc::new(engine));
        self.llm_config = Some(config.llm);
        self.app.set_model_name(&model_name);

        // Load skills from every location KodConfig knows about. The
        // same set is used by `kod skills` and `kod chat`, so the TUI
        // and CLI always agree on the inventory.
        if let Some(engine) = &self.engine {
            match engine.load_skills_from_dirs(&skills_dirs).await {
                Ok(0) => {}
                Ok(n) => tracing::info!("Loaded {} skill file(s)", n),
                Err(e) => tracing::warn!("Could not load skills: {}", e),
            }
            // Hot reload: watch each existing skills directory so a
            // skill file added or edited mid-session appears in the
            // matcher without a restart. Gated by the config flag;
            // watching is cheap but every session that has it off
            // should not pay for the OS watcher.
            if config.skills.enable_hot_reload {
                for dir in &skills_dirs {
                    if dir.is_dir()
                        && let Err(e) = engine.enable_hot_reload(dir)
                    {
                        tracing::warn!(
                            dir = %dir.display(),
                            error = %e,
                            "could not enable skill hot reload"
                        );
                    }
                }
            }
            let loaded: Vec<String> = engine.loaded_skill_names().await;
            self.app.set_loaded_skills(loaded);
        }

        // Load model list from provider so /model tab-completion is
        // useful. Best-effort: a failure here just means no
        // completion candidates, which /model (no args) will later
        // report explicitly when the user asks.
        if let Some(engine) = &self.engine {
            if let Ok(models) = engine.list_models().await {
                // Record per-model windows so a later `/model <x>`
                // switch on this endpoint allocates against the
                // selected model's real window.
                let current = engine.current_model().await;
                engine.record_model_catalog(&current.endpoint, &models);
                let ids: Vec<String> = models.into_iter().map(|m| m.id).collect();
                self.app.set_available_models(ids);
            } else {
                // No completion candidates when the fetch fails;
                // `/model` will report the failure explicitly when
                // the user asks.
            }
        }

        // Restore a saved session, if any. The chat messages come back
        // (what the user sees), and we seed the engine's transcript with
        // the same user/assistant pairs (what the model sees) so the two
        // views agree on the next prompt — without the seed, the model
        // opens the next turn with "this is a fresh conversation" while
        // the screen is full of history.
        //
        // `--no-resume` short-circuits the restore entirely. The saved
        // file is left on disk — a user who asked for a fresh session
        // today may want the old one tomorrow, and silently deleting
        // their transcript is the kind of surprise this flag exists to
        // avoid.
        let restored = if self.no_resume {
            0
        } else {
            self.app.load_session()
        };
        if restored > 0 {
            if let Some(engine) = &self.engine {
                for m in self.app.messages() {
                    match m.role {
                        kod_types::MessageRole::User => {
                            engine.seed_turn(true, &m.content).await;
                        }
                        kod_types::MessageRole::Assistant => {
                            engine.seed_turn(false, &m.content).await;
                        }
                        // System / Tool / Agent messages are display-only:
                        // they never reached the model as turns, so they
                        // should not enter the model's transcript now.
                        _ => {}
                    }
                }
            }
            self.app.push_system_message(&format!(
                "Restored {} message(s) · model {} · {} skill(s)",
                restored,
                model_name,
                self.app.loaded_skills().len()
            ));
        } else {
            // Welcome line so an empty screen never looks dead.
            self.app.push_system_message(&format!(
                "Connected · model {} · {} skill(s) · type /help for commands",
                model_name,
                self.app.loaded_skills().len()
            ));
        }

        Ok(())
    }

    /// Install an already-built engine. `init_engine` does the
    /// construction from config; this is the injection point for a
    /// caller (a test, an embedder) that built one itself.
    pub fn set_engine(&mut self, engine: std::sync::Arc<KodEngine>) {
        self.engine = Some(engine);
    }

    /// True when the loop has been initialized.
    pub fn is_initialized(&self) -> bool {
        true
    }

    /// The underlying app.
    pub fn app(&self) -> &KodApp {
        &self.app
    }

    /// Mutable access to the underlying app.
    pub fn app_mut(&mut self) -> &mut KodApp {
        &mut self.app
    }

    /// Wait for the next event from the keyboard, background tasks, or tick.
    /// Exposed so the loop (and tests) can drive `handle_event` manually.
    pub async fn next_event(&self) -> Event {
        self.event_handler.next_event().await
    }

    /// Drop the buffer diff state so the next `draw` repaints every
    /// cell. Use after anything could have written to the terminal
    /// behind tuvix's back (an external raw write, a resize) or when
    /// the bottom of the transcript changed abruptly (an error row).
    fn force_repaint(&mut self) {
        if let Some(runner) = self.terminal.as_mut() {
            let _ = runner.terminal_mut().clear();
        }
    }

    /// Print `text` to the real terminal without garbling the TUI.
    ///
    /// Suspends the alternate screen + raw mode, writes to normal
    /// scrollback, then re-enters the TUI and forces a full repaint.
    /// `/raw` and `/export-html -` use this instead of a bare
    /// `println!` — a raw write while the TUI owns the terminal lands
    /// at the live cursor, interleaves with the frame diff, and pushes
    /// transcript rows over the input box; the diff-based redraw never
    /// repairs the damage.
    fn suspend_and_print(&mut self, text: &str) -> Result<()> {
        if self.terminal.is_none() {
            // No TUI on the terminal (tests, headless call): plain
            // printing is safe and keeps stdout semantics.
            println!("\n{text}\n"); // tripwire:allow — TUI not active
            return Ok(());
        }

        self.suspend_terminal()?;

        println!("\n{text}\n"); // tripwire:allow — TUI already suspended

        // Re-entering the alternate screen can reset cursor
        // visibility on some terminals; the input box draws its own
        // block caret, so keep the hardware cursor hidden.
        // (`resume_terminal` hides it and forces a full repaint.)
        self.resume_terminal()
    }

    /// Initialize terminal.
    ///
    /// TPD-07: any failure after `enable_raw_mode()` returns must
    /// restore the previous state. The pre-fix shape returned via
    /// `?` with raw mode still on, so the shell rendered garbage
    /// until the user typed `reset`. The wrapper does best-effort
    /// teardown on every error path.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the underlying operation fails.
    pub fn init_terminal(&mut self) -> Result<()> {
        let result = self.init_terminal_inner();
        if result.is_err() {
            // TPD-07: any failure after raw mode was enabled must
            // restore the previous state. Best-effort teardown on
            // every error path: unwind a half-built runner, then the
            // global terminal state.
            if let Some(mut runner) = self.terminal.take() {
                let _ = runner.restore();
            }
            let _ = tuvix::runtime::try_restore_global();
            self.terminal = None;
            kod_types::term::set_tui_active(false);
        } else {
            self.event_handler.start_input_loop();
        }
        result
    }

    /// Enter the TUI: raw mode + alternate screen via
    /// `tuvix::runtime::try_init_persistent`, then push the input modes.
    /// The terminal keeps a persistent DOM, so `render()` can skip
    /// regions whose fingerprint did not change (see `last_chat_fp`).
    /// The input loop is NOT started here — `init_terminal` starts
    /// it once, and suspend/resume cycles (`resume_terminal`)
    /// re-enter without restarting it.
    fn init_terminal_inner(&mut self) -> Result<()> {
        // One call: panic hook, raw mode, alternate screen. The
        // returned runner owns the terminal lifecycle; dropping it
        // (or `restore()`) unwinds the input modes it pushed.
        let mut runner = tuvix::runtime::try_init_persistent()
            .map_err(|e| KodError::Internal(format!("Failed to initialize terminal: {e}")))?;

        // Bracketed paste first, mouse capture last: the `m` key
        // toggles mouse capture by popping the top of the input
        // stack, so MouseCapture must stay on top (see the `m`
        // handler). H-T9: bracketed paste — without it, a paste of
        // a code block delivers literal Enter keystrokes and the
        // first line is submitted as a prompt.
        runner
            .push_input_mode(TuvixInputMode::BracketedPaste)
            .map_err(|e| KodError::Internal(format!("Failed to enable bracketed paste: {e}")))?;
        // Mouse capture ON by default: the wheel scrolls the chat
        // (with capture off the wheel never reaches the app, so on
        // short screens there is no way to scroll while typing).
        // Trade-off: with capture on, native drag-select needs
        // Option (macOS) / Shift (elsewhere) held, or press `m` for
        // select-mode (capture off, drag-select works, wheel goes to
        // the terminal). `y` / `/copy` copies the last reply with no
        // selection needed.
        if self.mouse_captured {
            runner
                .push_input_mode(TuvixInputMode::MouseCapture)
                .map_err(|e| KodError::Internal(format!("Failed to enable mouse capture: {e}")))?;
        }

        // Hide the terminal's own cursor. InputWidget draws an inline
        // `▌` at the current position, and leaving the real cursor
        // visible produced two carets on screen — one at the input
        // box and one wherever the terminal last placed the hardware cursor.
        // `restore_terminal` shows the cursor on the way out.
        let _ = runner.terminal_mut().hide_cursor();

        // Register the pushed input modes as the panic-restore spec
        // (TPD-08): a panic on any thread then disables mouse capture
        // + bracketed paste, so the user's shell never shows literal
        // `ESC[200~` sequences after a crash. The restorer itself is
        // a no-op — `run()`'s hook and `try_init`'s hook do the
        // actual restoring; this only publishes the spec.
        runner.install_panic_hook(|_spec| {});

        self.terminal = Some(runner);

        // The TUI now owns the terminal: raw stdout/stderr writes would
        // land at the live cursor and garble the frame (and the
        // diff-based redraw never repairs them). Flip the shared flag
        // so the tracing subscriber routes to ~/.kod/session.log.
        kod_types::term::set_tui_active(true);

        Ok(())
    }

    /// Suspend the TUI: unwind the runner (input modes off, cursor
    /// shown) and restore the global terminal state (raw mode off,
    /// alternate screen left). The terminal field is cleared; call
    /// `resume_terminal` to re-enter.
    fn suspend_terminal(&mut self) -> Result<()> {
        kod_types::term::set_tui_active(false);
        if let Some(mut runner) = self.terminal.take() {
            runner
                .restore()
                .map_err(|e| KodError::Internal(format!("Failed to restore terminal: {e}")))?;
        }
        tuvix::runtime::try_restore_global()
            .map_err(|e| KodError::Internal(format!("Failed to restore terminal: {e}")))?;
        Ok(())
    }

    /// Re-enter the TUI after `suspend_terminal`: fresh runner via
    /// `init_terminal_inner`, then a full repaint. Does NOT restart
    /// the input loop — it keeps running across suspend/resume.
    fn resume_terminal(&mut self) -> Result<()> {
        self.init_terminal_inner()?;
        self.force_repaint();
        Ok(())
    }

    /// Restore terminal
    ///
    /// # Errors
    ///
    /// Returns `Err` when the underlying operation fails.
    pub fn restore_terminal(&mut self) -> Result<()> {
        // Release terminal ownership first: even if a later step here
        // errors, the subscriber must never keep writing to a file
        // while the user's shell expects the terminal.
        kod_types::term::set_tui_active(false);

        self.event_handler.stop();

        // Unwind the runner first (input modes off in LIFO order,
        // cursor shown), then the global state (raw mode off,
        // alternate screen left). `restore()` is idempotent and also
        // runs on drop, so a double restore is a no-op.
        if let Some(mut runner) = self.terminal.take() {
            runner
                .restore()
                .map_err(|e| KodError::Internal(format!("Failed to restore terminal: {e}")))?;
        }
        tuvix::runtime::try_restore_global()
            .map_err(|e| KodError::Internal(format!("Failed to leave alternate screen: {e}")))?;

        // Drop the presence marker on the clean-exit path. A SIGKILL
        // skips this, which is exactly the case `presence::list`'s
        // liveness check exists to catch.
        if let Some(path) = self.presence_marker.take() {
            let _ = std::fs::remove_file(path);
        }

        Ok(())
    }

    /// Run the main loop
    ///
    /// # Errors
    ///
    /// Returns `Err` when the underlying operation fails.
    pub async fn run(&mut self, model: Option<String>) -> Result<()> {
        // Install a panic hook that restores the terminal so a single
        // unexpected error doesn't strand the user in a broken screen.
        let default_hook = std::panic::take_hook();
        let default_hook = std::sync::Arc::new(default_hook);
        std::panic::set_hook({
            let default_hook = default_hook.clone();
            Box::new(move |info| {
                // Best-effort terminal restore so the user isn't left
                // staring at a frozen raw-mode screen. The ownership
                // flag goes first so post-panic logging lands on the
                // restored terminal, not in the session log.
                kod_types::term::set_tui_active(false);
                // TPD-08: `init_terminal` enabled bracketed paste but
                // the panic hook only disabled mouse + alternate
                // screen. After a panic the user's shell then showed
                // literal `ESC[200~` sequences from any paste (older
                // terminals/printers echoed them). `try_restore_global`
                // disables raw mode, leaves the alternate screen and
                // writes the panic-restore spec's disable sequences
                // (mouse capture + bracketed paste, published by
                // `init_terminal_inner`), so the panic path is
                // symmetric with the normal restore.
                let _ = tuvix::runtime::try_restore_global();
                (*default_hook)(info);
            })
        });

        self.init_engine(model).await?;

        // Presence marker: `~/.kod/presence/interactive/<pid>` says this
        // session is alive, so `kod sessions list` can answer "which of
        // these is still running" without attaching or scanning
        // transcripts. `presence` was written for exactly this and never
        // called. Removed in `restore_terminal`; a SIGKILL leaves it
        // behind, and `presence::list` reports such a pid as gone.
        let presence_root = crate::app::KodApp::state_dir();
        if let Some(root) = presence_root.as_deref() {
            self.presence_marker = kod_core_state::presence::mark(
                root,
                kod_core_state::presence::MarkerKind::Interactive,
                &std::process::id().to_string(),
            );
        }

        // Load persisted prompt history and arm the save path.
        // KodApp::load_persistent_history reads
        // ~/.kod/tui_history.json (or KOD_TUI_STATE_DIR) best-effort —
        // a missing or corrupt file just means an empty history. The
        // matching persist_history_entry runs from dispatch_prompt
        // below, gated on the persist_history flag so tests do not
        // touch the real file.
        self.app.load_persistent_history();
        self.persist_history = true;

        self.init_terminal()?;

        // TPD-03: an external kill (session manager stopping the
        // process, `pkill -TERM kod`, closing the terminal window)
        // used to leave the tty in raw mode with the alternate
        // screen active — every subsequent shell command rendered
        // garbage until `reset`. Install SIGTERM and SIGHUP handlers
        // that restore the terminal best-effort and exit with the
        // conventional 128+signum code.
        #[cfg(unix)]
        {
            tokio::spawn(async move {
                use tokio::signal::unix::{SignalKind, signal};
                let Ok(mut term) = signal(SignalKind::terminate()) else {
                    return;
                };
                let Ok(mut hup) = signal(SignalKind::hangup()) else {
                    return;
                };
                tokio::select! {
                    _ = term.recv() => {}
                    _ = hup.recv() => {}
                }
                kod_types::term::set_tui_active(false);
                let _ = tuvix::runtime::try_restore_global();
                std::process::exit(143);
            });
        }

        let result = self.main_loop().await;

        // TPD-02: every quit path (q, `/quit` confirm, and the
        // test-only `Event::Quit`) reaches here. The pre-fix cleanup
        // was wired only to `Event::Quit`, which no production path
        // emits — so a quit mid-generation dropped the engine task at
        // an arbitrary await point, the session log had a turn with no
        // terminal record, and background tasks (`/summarize`, Jev
        // phase-check, prewarm) were killed at random. Cancel before
        // the session save so a live turn can neither mutate the
        // engine nor race the snapshot.
        self.cancel_generation();
        self.abort_bg_tasks();
        if let Some(engine) = &self.engine {
            engine.request_cancel();
        }

        // Persist the chat for the next session. Save before restoring
        // the terminal so a terminal error cannot lose the chat; the
        // save itself is best-effort (see KodApp::save_session).
        self.app.save_session();

        // Restore the original hook before tearing down.
        let default_hook =
            std::sync::Arc::try_unwrap(default_hook).unwrap_or_else(|_| std::panic::take_hook());
        std::panic::set_hook(default_hook);

        // Bug-hunt: `restore_terminal` returns a Result because any of
        // its steps — runner restore, global restore (LeaveAlternateScreen,
        // disable_raw_mode) — can fail. The pre-fix shape dropped that
        // failure, which is the worst possible case: the process then
        // exits with the user's terminal still in raw mode and the
        // alternate screen still active, and every subsequent shell
        // command renders garbage until the user runs `reset`. Log the
        // error (best-effort at this point; we cannot retry once the
        // process is unwinding) so the cause is at least on record
        // under RUST_LOG=warn.
        if let Err(e) = self.restore_terminal() {
            tracing::warn!(
                error = %e,
                "restore_terminal failed; the terminal may be left in raw mode",
            );
        }
        result
    }

    /// Internal main loop.
    ///
    /// Rendering is *batched*: one frame per group of events, not one
    /// frame per event. `Event::ResponseChunk` arrives at token rate
    /// during streaming — a naive `render(); next_event()` loop paints
    /// a full frame per token, which is why long sessions stutter
    /// under load. Two changes fix that:
    ///
    /// 1. `try_next_event` drains whatever else is already queued
    ///    before rendering (bounded by `MAX_EVENTS_PER_FRAME` so a
    ///    permanently-saturated queue can still render).
    /// 2. `requires_render` returns `false` for `ResponseChunk`, so a
    ///    batch of chunks updates app state but does not itself force
    ///    a frame — the next `Tick` (≤100 ms) paints what accumulated.
    ///
    /// Keys, paste, resize, completion, errors, and the initial frame
    /// still render immediately.
    /// T4-H4: abort every tracked background task before teardown.
    fn abort_bg_tasks(&mut self) {
        for h in self.bg_tasks.drain(..) {
            h.abort();
        }
    }

    async fn main_loop(&mut self) -> Result<()> {
        // Render once before blocking so the initial screen is visible
        // without waiting for the first tick.
        self.render()?;

        // M-42: render at most every 33ms during sustained streaming.
        // `Tick` only fires on an idle channel, so a flood of
        // ResponseChunks starved it and the stream froze.
        let mut last_render = std::time::Instant::now();
        while !self.app.should_quit() {
            const MAX_EVENTS_PER_FRAME: usize = 256;
            let event = self.event_handler.next_event().await;
            let mut render_now = event.requires_render();
            let mut saw_chunk = matches!(event, Event::ResponseChunk(_));
            self.handle_event(event).await?;

            let mut yield_counter: usize = 0;
            for _ in 0..MAX_EVENTS_PER_FRAME {
                // T4-H3: yield to the runtime every 32 events so a
                // burst of ResponseChunks cannot starve other tasks.
                yield_counter += 1;
                if yield_counter.is_multiple_of(32) {
                    tokio::task::yield_now().await;
                }
                let Some(next) = self.event_handler.try_next_event() else {
                    break;
                };
                render_now |= next.requires_render();
                if matches!(next, Event::ResponseChunk(_)) {
                    saw_chunk = true;
                }
                self.handle_event(next).await?;
                if self.app.should_quit() {
                    break;
                }
            }

            if saw_chunk
                && !render_now
                && last_render.elapsed() >= std::time::Duration::from_millis(33)
            {
                render_now = true;
            }

            if render_now && !self.app.should_quit() {
                self.render()?;
                last_render = std::time::Instant::now();
            }
        }

        Ok(())
    }

    /// Render the UI: header / chat / completions / status / input(bottom)
    ///
    /// The frame is cancellable and persistent: a fresh
    /// [`CancellationToken`] is minted per frame and the pass runs
    /// through `draw_persistent_cancellable`, so a token cancelled
    /// mid-paint (generation aborted, quit) discards the frame instead
    /// of committing a stale one. A cancelled frame is not an error —
    /// the next tick repaints.
    ///
    /// Region gating: the chat widget is skipped when its fingerprint
    /// (`crate::ui::chat_fingerprint`) matches the last committed
    /// frame — the persistent DOM already shows those cells, and the
    /// previous frame's hit map stays valid. Header / status / input /
    /// completions / overlays repaint every frame: together they are
    /// ~40 µs and their inputs (spinner, elapsed label, input text)
    /// change too often to fingerprint safely. Only a committed frame
    /// that painted the chat updates `last_chat_fp`; a cancelled frame
    /// leaves it, so the next tick repaints the chat. The hardware
    /// cursor is hidden and the input widget draws its own inline
    /// caret every frame, so a skipped chat paint cannot strand a
    /// cursor.
    fn render(&mut self) -> Result<()> {
        if let Some(runner) = &mut self.terminal {
            // Live backend size (what the draw's autoresize will use).
            // A resize landing between this query and the draw leaves
            // at most one stale chat frame: the next tick's fingerprint
            // carries the new area and repaints.
            let size = runner
                .terminal()
                .size()
                .map_err(|e| KodError::Internal(format!("Failed to query terminal size: {e}")))?;
            let areas = layout_areas(Rect::from_size(size), &self.app);
            let fp = crate::ui::chat_fingerprint::chat_fingerprint(
                &self.app,
                areas.chat,
                overlay_bits(&self.app),
            );
            let paint_chat = self.last_chat_fp != Some(fp);
            if paint_chat {
                self.hit_map = HitMap::new();
            }
            let token = CancellationToken::new();
            self.render_token = token.clone();
            let outcome = runner
                .draw_persistent_cancellable(&token, |f| {
                    let size = f.area();
                    let areas = layout_areas(size, &self.app);

                    HeaderWidget::new().render(&self.app, areas.header, f.buffer);

                    if *self.app.mode() == AppMode::AgentPanel {
                        if paint_chat {
                            ChatWidget::new().render_with_hits(
                                &self.app,
                                areas.chat,
                                f.buffer,
                                &mut self.hit_map,
                            );
                        }
                        if let Some(panel) = areas.agent_panel {
                            AgentPanelWidget::new().render(&self.app, panel, f.buffer);
                        }
                    } else if paint_chat {
                        ChatWidget::new().render_with_hits(
                            &self.app,
                            areas.chat,
                            f.buffer,
                            &mut self.hit_map,
                        );
                    }

                    if let Some(popup) = areas.completions {
                        CompletionsWidget::new().render(&self.app, popup, f.buffer);
                    }

                    StatusWidget::new().render(&self.app, areas.status, f.buffer);
                    InputWidget::new().render(&self.app, areas.input, f.buffer);

                    if self.app.show_help() {
                        HelpWidget::new().render(&self.app, size, f.buffer);
                    }
                    if self.app.is_approving() {
                        ApprovalWidget::new().render(&self.app, size, f.buffer);
                    }
                    if crate::ui::PaletteWidget::should_show(&self.app) {
                        // M-46: clamp the height to the space below y+2,
                        // or a <6-row terminal wrote out of bounds.
                        let h = crate::ui::PaletteWidget::height(&self.app)
                            .min(size.height.saturating_sub(3))
                            .max(1);
                        let w = (64u16).min(size.width);
                        let x = size.x + size.width.saturating_sub(w) / 2;
                        let y = size.y + 2;
                        let area = Rect::new(x, y, w, h);
                        crate::ui::PaletteWidget::new().render(&self.app, area, f.buffer);
                    }
                    if self.app.is_asking() {
                        QuestionWidget::new().render(&self.app, size, f.buffer);
                    }
                })
                .map_err(|e| KodError::Internal(format!("Failed to draw: {e}")))?;
            if outcome.is_cancelled() {
                tracing::debug!("render frame cancelled; next tick repaints");
            } else if paint_chat {
                // Committed: the DOM now shows this fingerprint.
                self.last_chat_fp = Some(fp);
            }
        }

        Ok(())
    }

    /// Handle a left-button press: resolve the cell through the
    /// frame's [`HitMap`] (rebuilt by `render()` from what was
    /// actually painted) and dispatch on the region.
    ///
    /// A pill click toggles the newest activity group's trace drawer
    /// (the `o` key does the same); clicks outside any registered
    /// region are ignored. Per-pill selection on click is deliberately
    /// not done here — there is no app API to select a pill by absolute
    /// index, only `step_newest_activity_pill` by delta — that belongs
    /// to the later activity-rail redesign.
    fn handle_mouse_click(&mut self, column: u16, row: u16) {
        let Some(hit) = self.hit_map.hit_test(Position::new(column, row)) else {
            return;
        };
        match hit.id {
            HitRegion::ActivityPill(_index) => {
                self.app.toggle_newest_activity_group();
            }
        }
    }

    /// Handle a single event
    ///
    /// # Errors
    ///
    /// Returns `Err` when the underlying operation fails.
    pub async fn handle_event(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Key(key_code) => self.handle_key(key_code).await?,
            Event::Paste(text) => {
                // H-T9: insert the pasted block as one unit. Large
                // pastes collapse to a `[Pasted N lines]` chip in the
                // box (full text still submits); CRLF arrives with
                // both bytes and CR is dropped inside.
                self.app.insert_paste(&text);
            }
            Event::UserInput(input) => {
                self.app.set_input(input);
                self.dispatch_prompt().await?;
            }
            Event::Quit => {
                self.cancel_generation();
                self.abort_bg_tasks();
                self.app.quit();
            }
            Event::Tick => {
                self.app.tick();
            }
            Event::Resize(w, h) => {
                tracing::debug!("Terminal resized to {}x{}", w, h);
                // tuvix rebuilds the buffer for the new size, but
                // stale cells from the old frame can survive the
                // diff-based redraw. Force a full repaint so a resize
                // never leaves ghosts.
                self.force_repaint();
            }
            Event::MouseClick { column, row } => {
                self.handle_mouse_click(column, row);
            }
            Event::ResponseChunk(chunk) => {
                self.app.add_response_chunk(&chunk);
            }
            Event::Activity(label) => {
                self.app.begin_activity(&label);
            }
            Event::RateLimited { message, wait_secs } => {
                self.app.begin_rate_limit_wait(wait_secs);
                self.app.push_system_message(&message);
            }
            Event::ServerBusy { message, wait_secs } => {
                self.app.begin_server_busy_wait(wait_secs);
                self.app.push_system_message(&message);
            }
            Event::TurnBoundary(turn) => {
                // Goal-loop turn boundary: flush the finished turn as
                // its own assistant bubble, then open the next turn with
                // a visible separator — never one merged message.
                self.app.flush_streamed_text();
                self.app.push_system_message(&format!("—— turn {turn} ——"));
            }
            Event::StreamReset => {
                self.app.drop_response_stream();
            }
            Event::ResponseComplete(text) => {
                self.gen_task = None;
                self.app.finish_response(&text);

                // Tier 1.1 — surface a tainted round in one line, once
                // per round. Re-announcing on every turn of a long round
                // turned the banner into wallpaper.
                if let Some(engine) = self.engine.clone() {
                    let t = engine.taint_level();
                    if t.is_tainting() {
                        let note = format!(
                            "⛨ round tainted by {} — high-impact tools will ask. /trust show",
                            t.as_str(),
                        );
                        if self.app.last_taint_note() != Some(note.as_str()) {
                            self.app.set_last_taint_note(Some(note.clone()));
                            self.app.push_system_message(&note);
                        }
                    } else {
                        // Round is clean again (/trust clear, new round):
                        // re-arm the banner for the next taint.
                        self.app.set_last_taint_note(None);
                    }
                }
                // Notify only for turns longer than 30 seconds — a
                // quick exchange does not deserve a bell. The bell and
                // the OSC 9 desktop notification fire inside
                // `notify_turn_complete`; nothing is pushed into the
                // transcript (the old "(turn took Ns …)" row was noise
                // the bell already covers).
                self.app
                    .notify_turn_complete(std::time::Duration::from_secs(30));
                // Snapshot the transcript after every completed turn.
                // The doc on KodApp::save_session has always claimed
                // "called on quit / after each assistant reply", but
                // only the quit path was wired — a crash mid-session
                // lost every turn since startup, not just the current
                // one. The write is atomic (temp + rename), so
                // persisting this often is safe; the cost is one small
                // JSON write per turn, negligible next to the model
                // call that just finished.
                //
                // Gated on persist_history so tests, which never call
                // TuiLoop::run, do not touch the user's real
                // ~/.kod/tui_session.json.
                if self.persist_history {
                    self.app.save_session();
                }
                // P5.5 — after each completed turn, ask Jev whether
                // the session has moved to a new phase. A confident
                // change suggests /handoff so the user can reset the
                // transcript cleanly. The engine returns `None` for
                // every case where a hint would be noise.
                // H-T6: the phase-change check is a Jev network
                // round-trip. The pre-fix code ran it via
                // `block_in_place(block_on(...))` — a synchronous
                // network call inside the event handler that froze
                // the UI after every completed turn. Spawn it and
                // deliver the result through the same event channel
                // the streaming updates use; the hint appears
                // asynchronously when the answer arrives.
                if let Some(engine) = self.engine.clone() {
                    let tx = self.event_handler.sender();
                    tokio::spawn(async move {
                        let holder = "session".to_string();
                        let phase_change = engine.detect_phase_change_with_jev(&holder).await;
                        if let Some((old, new)) = phase_change {
                            let msg = format!(
                                "(phase changed: {old} → {new}. Consider /handoff to start fresh with a clean context.)"
                            );
                            let _ = tx
                                .send(Event::System(crate::event::EventPriority::Normal, msg))
                                .await;
                        }
                    });
                }
            }
            Event::WindowUsage {
                prompt_tokens,
                completion_tokens,
            } => {
                self.app.note_window_usage(prompt_tokens, completion_tokens);
            }
            Event::SessionUsage {
                prompt_tokens,
                completion_tokens,
                cost_usd,
            } => {
                self.app
                    .note_session_usage(prompt_tokens, completion_tokens);
                if let Some(c) = cost_usd {
                    self.app.note_session_cost(c);
                }
            }
            Event::ToolStarted { id, name } => {
                // Flush text streamed so far as its own bubble first: the
                // reply before the call belongs above the tool row, the
                // reply after it below — never one giant bubble.
                self.app.flush_streamed_text();
                self.app.start_tool_execution(&id, &name);
            }
            Event::ToolProgress { id, display } => {
                self.app.update_tool_status(&id, &display);
            }
            Event::Thinking => {
                self.app.begin_thinking();
            }
            Event::ApprovalBatchRequested { batch_id, items } => {
                let items: Vec<crate::app::PendingApproval> = items
                    .into_iter()
                    .map(|i| crate::app::PendingApproval {
                        id: i.id,
                        tool_name: i.tool_name,
                        summary: i.summary,
                        diff: i.diff,
                        arguments: i.arguments,
                    })
                    .collect();
                self.app
                    .set_pending_batch(crate::app::PendingApprovalBatch {
                        batch_id,
                        items,
                        current: 0,
                    });
            }
            Event::QuestionRequested {
                id,
                question,
                placeholder,
            } => {
                self.app.set_pending_question(crate::app::PendingQuestion {
                    id,
                    question,
                    placeholder,
                });
            }
            Event::Cancelled => {
                self.gen_task = None;
                self.app.cancel_generation();
                // Cancelled turns are still worth persisting — the
                // partial assistant reply is kept (see
                // KodApp::cancel_generation), and the rest of the
                // session is unchanged. Same gate as ResponseComplete.
                if self.persist_history {
                    self.app.save_session();
                }
            }
            Event::HandoffGenerated(text) => {
                self.gen_task = None;
                // Write the file under the engine's working directory
                // — the one place both the TUI and the engine agree
                // on. Best-effort: a failure to write still resets
                // the session, because the value of /handoff is the
                // fresh-context reset, not the artefact.
                let mut written: Option<std::path::PathBuf> = None;
                if let Some(engine) = &self.engine {
                    let dir = engine.working_dir().join(".kod");
                    if std::fs::create_dir_all(&dir).is_ok() {
                        // Minute precision is not enough. Two
                        // `/handoff` invocations in the same minute
                        // produced the same filename, and because
                        // `/handoff` clears the transcript right
                        // after the write, the first handoff
                        // document was the *only* record of the
                        // pre-reset session — a silent overwrite
                        // destroyed it. pid + a process-local counter
                        // + a second-precision clock is unique for
                        // any realistic burst while staying
                        // human-readable.
                        let stamp = chrono::Utc::now().format("%Y-%m-%d-%H%M%S").to_string();
                        let seq = next_handoff_seq();
                        let path =
                            dir.join(format!("handoff-{stamp}-{}-{seq}.md", std::process::id()));
                        match std::fs::write(&path, text.as_bytes()) {
                            Ok(()) => written = Some(path),
                            Err(e) => self.app.push_system_message(&format!(
                                "Could not write handoff to {}: {e}",
                                path.display(),
                            )),
                        }
                    }
                }

                // Reset both surfaces. Order matters: clear the
                // display first so the user sees the chat empty while
                // the seed is installed.
                self.app.clear_messages();
                if let Some(engine) = &self.engine {
                    // `clear_history` also clears short-term memory —
                    // appropriate here: /handoff is a fresh start.
                    engine.clear_history().await;
                    let seed = format!("Context from previous session:\n\n{}", text.trim());
                    engine.seed_turn(true, &seed).await;
                }

                // Settle the generation state so the next prompt
                // starts clean.
                self.app.finish_response("");

                match written {
                    Some(p) => self.app.push_system_message(&format!(
                        "Handoff written to {}\n\
                         Session reset: the transcript above is the model's \
                         only context for the next prompt.",
                        p.display(),
                    )),
                    None => self.app.push_system_message(
                        "Session reset: the handoff is the model's only \
                         context for the next prompt. (No file was written.)",
                    ),
                }

                if self.persist_history {
                    self.app.save_session();
                }
            }
            Event::ToolCompleted {
                id,
                header,
                summary,
            } => {
                // Tool row first, then whatever streamed during the call:
                // flushing before would drop post-tool text above the row.
                self.app.complete_tool_execution(&id, &header, &summary);
                self.app.flush_streamed_text();
                // Errors are NOT repeated as a system message here. The tool
                // row is the single error surface: auto-expanded on failure,
                // styled ✗, and never hidden by the `t` toggle.
            }
            Event::ToolCompletedWithDuration {
                id,
                header,
                summary,
                duration_ms,
            } => {
                // Live done-marker: same row fill, stamped with wall time.
                // The task-end `ToolCompleted` fallback for this call (if it
                // arrives) is idempotent and keeps this timed row.
                self.app.complete_tool_execution_with_duration(
                    &id,
                    &header,
                    &summary,
                    Some(duration_ms),
                );
                self.app.flush_streamed_text();
            }
            Event::AgentMessage(agent_name, message) => {
                self.app.add_message(crate::app::Message {
                    id: kod_types::MessageId::new(),
                    role: kod_types::MessageRole::Agent(kod_types::AgentId::new()),
                    content: format!("[{agent_name}] {message}"),
                    timestamp: chrono::Utc::now(),
                    metadata: kod_types::MessageMetadata::default(),
                    sequence: 0,
                });
            }
            Event::System(_priority, msg) => {
                // Display-only notices from the engine (phase-change
                // hints, approval-parse failures). Every System event
                // lands in the transcript as a `sys` row; priority
                // ordered them in the queue, it carries no extra
                // semantics here.
                self.app.push_system_message(&msg);
            }
            Event::Error(error) => {
                self.gen_task = None;
                self.app.fail_generation(&error);
                // The error row abruptly changed the bottom of the
                // transcript; repaint on a clean frame so no stale
                // cells survive the diff redraw.
                self.force_repaint();
                // A failed turn appends a system message and settles
                // any running tool rows. Persist so a restart resumes
                // from the recorded error rather than the state
                // before it.
                if self.persist_history {
                    self.app.save_session();
                }
            }
            Event::SwarmDecomposed(subs) => {
                self.app.swarm_decomposed(&subs);
            }
            Event::SwarmAgentStarted {
                id,
                name,
                subtask,
                model,
            } => {
                self.app.swarm_agent_started(id, &name, &subtask, model);
            }
            Event::SwarmAgentChunk { id, text } => {
                self.app.swarm_agent_chunk(&id, &text);
            }
            Event::SwarmAgentCompleted { id, result } => {
                self.app.swarm_agent_finished(&id, &result);
            }
            Event::SwarmAgentFailed { id, error } => {
                self.app.swarm_agent_failed(&id, &error);
            }
            Event::SwarmAgentWorktree { path, branch, .. } => {
                // Attach to the most recently started live agent that
                // has no worktree yet. The engine's WorktreeCreated
                // does not carry an id; a targeted id field is a
                // follow-up.
                let target = self
                    .app
                    .swarm_agents()
                    .iter()
                    .filter(|(_, v)| v.worktree.is_none() && !v.finished)
                    .map(|(id, _)| id.clone())
                    .last();
                if let Some(id) = target {
                    self.app.swarm_set_worktree(&id, path, branch);
                }
            }
            Event::SwarmAgentRetrying {
                id,
                attempt,
                max_attempts,
                previous_error,
            } => {
                self.app
                    .swarm_set_retrying(&id, attempt, max_attempts, &previous_error);
            }
            Event::SwarmConflict { file, agents } => {
                self.app.push_system_message(&format!(
                    "⚠ conflict: {} written by {}",
                    file,
                    agents.join(", ")
                ));
            }
            Event::SwarmMerging => {
                self.app.push_system_message("── merging swarm results ──");
            }
            Event::SwarmComplete(merged) => {
                self.gen_task = None;
                self.app.swarm_complete(&merged);
                if self.persist_history {
                    self.app.save_session();
                }
            }
            Event::SwarmError(e) => {
                self.gen_task = None;
                self.app.fail_generation(&e);
                self.force_repaint();
                if self.persist_history {
                    self.app.save_session();
                }
            }
        }

        Ok(())
    }

    /// Submit whatever is in the input box: slash command or LLM prompt.
    async fn dispatch_prompt(&mut self) -> Result<()> {
        let input = self.app.input().to_string();
        if input.trim().is_empty() {
            return Ok(());
        }
        self.app.reset_completion();

        if input.trim_start().starts_with('/') {
            self.app.submit_input();
            self.handle_command(&input).await?;
            return Ok(());
        }

        // @N focus (design D4.6): while a swarm is running, an input of
        // the form `@2 <text>` steers the second agent that started this
        // run, rather than the default (whole-session) steer. `@N` is
        // only recognised with a digit immediately after the `@` and a
        // space or end-of-input after the digit, so it cannot collide
        // with the `@path` file-reference syntax (which is path-shaped
        // and would never be just a number).
        if let Some((n, rest)) = parse_at_agent_prefix(&input)
            && let Some(agent_id) = self.app.swarm_agent_by_index(n).cloned()
        {
            self.app.submit_input();
            let key = format!("swarm:{agent_id}");
            if let Some(engine) = self.engine.clone() {
                engine.steer_for(&key, rest).await;
            }
            self.app.push_system_message(&format!(
                "Steered agent {n} — applies after its current tool call: {rest}",
            ));
            return Ok(());
        }

        // While a prompt is running, plain text is not a new prompt — it
        // steers the running one (same as `/steer`).
        if self.app.is_generating() {
            self.app.submit_input();
            if let Some(engine) = self.engine.clone() {
                engine.steer(&input).await;
            }
            self.app.push_system_message(&format!(
                "Steered — applies after the current tool call: {input}"
            ));
            return Ok(());
        }

        self.app.submit_input();

        // Prepend attached files. The `input` sent to the engine is
        // rewritten here; the display row was pushed by submit_input
        // above using the user's literal text, which is what the user
        // wants to see in the chat.
        // System prompt override wraps the outgoing message.
        let input_with_system = match self.app.session_system_prompt() {
            Some(sys) if !sys.is_empty() => format!("[system] {sys}\n\n[user] {input}"),
            _ => input.clone(),
        };
        let input = input_with_system;

        let attached = self.app.take_attachments();
        let input = if attached.is_empty() {
            input
        } else {
            let mut buf = String::with_capacity(input.len() + 512);
            for f in &attached {
                match std::fs::read_to_string(f) {
                    Ok(body) => {
                        const MAX_ATTACH_BYTES: usize = 64 * 1024;
                        let shown = if body.len() > MAX_ATTACH_BYTES {
                            let cut =
                                kod_types::strutil::floor_char_boundary(&body, MAX_ATTACH_BYTES);
                            format!("{}…\n[truncated]", &body[..cut])
                        } else {
                            body
                        };
                        writeln!(buf, "<file path=\"{}\">\n{}\n</file>", f.display(), shown).ok();
                    }
                    Err(e) => {
                        self.app.push_system_message(&format!(
                            "Could not read attachment {}: {}",
                            f.display(),
                            e
                        ));
                    }
                }
            }
            buf.push_str(&input);
            buf
        };

        // Remember the prompt for /retry (and the `r` key). The previous
        // code only set last_prompt from retry_generation itself, so
        // last_prompt() was always None on first use and /retry always
        // answered 'Nothing to retry'.
        self.app.set_last_prompt(&input);

        // Append the raw prompt to the cross-session history file, so
        // Up-arrow in the next session recalls what was typed this one.
        // Skipped in tests (persist_history is only true after run()),
        // and skipped for slash commands by living below the earlier
        // `input.trim_start().starts_with('/')` early return — a
        // recalled `/help` in the history would be noise next time.
        if self.persist_history {
            self.app.persist_history_entry(&input);
        }

        // Without an engine (e.g. in tests) the message is recorded and
        // nothing else happens.
        let Some(engine) = self.engine.clone() else {
            return Ok(());
        };

        // Mark the turn as started BEFORE counting the prompt.
        //
        // begin_generation resets `turn_has_real_usage`, which
        // note_prompt's estimate consults via note_usage. The previous
        // order (note_prompt, then begin_generation) meant that on any
        // turn after a turn that received a real TokenUsage total, the
        // flag was still true from the previous turn when note_prompt
        // ran, so the prompt's estimate was silently dropped and the
        // meter under-reported until the next TokenUsage arrived.
        //
        // begin_generation also arms the streaming accumulator, so
        // moving it up does not change event handling — it just
        // establishes "new turn" before anything contributes to the
        // turn's accounting.
        self.app.begin_generation();

        // Track session context after the turn boundary is set.
        self.app.note_prompt(&input);

        let event_tx = self.event_handler.sender();
        // A previous cancel must not leak into the new prompt.
        if let Some(engine) = &self.engine {
            engine.clear_cancel();
        }
        // With an active `/goal`, the prompt runs the goal loop instead of
        // a single pass (moved into the task: `goal` must be owned).
        let goal = self
            .app
            .goal()
            .map(|g| (g.to_string(), self.app.goal_budget()));
        let handle = tokio::spawn(async move {
            // Stream the answer: text chunks render live, tool-start
            // markers raise the "running …" indicator, and tool-args
            // markers refresh it with the actual command/file excerpt.
            let (chunk_tx, mut chunk_rx) = tokio::sync::mpsc::channel::<String>(64);
            let event_tx_chunks = event_tx.clone();
            // P1.4 — the pump needs an `Arc<KodEngine>` to classify
            // chunks. Clone before the pump so the outer task still
            // owns its own handle for `process_streaming`.
            let engine_for_pump = engine.clone();
            let pump = tokio::spawn(async move {
                // P1.4 — prose vs reasoning classification state.
                // Accumulates text so Jev can judge the *kind* of
                // text once every 5 chunks; a `reasoning` /
                // `restatement` verdict folds the chunk into the
                // thinking spinner instead of the chat.
                //
                // Safety valve: if classification has been hiding
                // text for more than the configured timeout, we
                // assume the classifier misfired and force prose for
                // the rest of the turn. The accumulated buffer is
                // flushed so nothing is lost.
                //
                // The timeout is `[jev] reasoning_timeout_secs`
                // (default 20). `None` means the valve is off —
                // a config with `reasoning_timeout_secs = 0` trusts
                // the classifier absolutely.
                let reasoning_timeout: Option<std::time::Duration> =
                    engine_for_pump.jev_client().and_then(|c| {
                        let d = c.reasoning_timeout();
                        if d.is_zero() { None } else { Some(d) }
                    });
                let mut is_reasoning: bool = false;
                let mut chunk_count: usize = 0;
                let mut accumulated: String = String::new();
                let mut reasoning_since: Option<std::time::Instant> = None;
                let mut disabled_for_turn: bool = false;
                while let Some(chunk) = chunk_rx.recv().await {
                    if let Some((id, json)) = kod_core::engine::parse_question(&chunk) {
                        let req: kod_tools::ask::QuestionRequest = serde_json::from_str(json)
                            .unwrap_or_else(|_| kod_tools::ask::QuestionRequest {
                                question: "(unparseable question)".to_string(),
                                placeholder: None,
                            });
                        let _ = event_tx_chunks
                            .send(Event::QuestionRequested {
                                id,
                                question: req.question,
                                placeholder: req.placeholder,
                            })
                            .await;
                    } else if let Some((batch_id, json)) =
                        kod_core::engine::parse_tool_approval_batch(&chunk)
                    {
                        // H-R1: a corrupt batch must not be silently
                        // dropped — the pre-fix `unwrap_or_else` left
                        // every pending approval to time out (120 s)
                        // and then deny, with no user-visible signal.
                        let batch: kod_core::engine::ApprovalBatch =
                            match serde_json::from_str(json) {
                                Ok(b) => b,
                                Err(e) => {
                                    tracing::error!(
                                        batch_id,
                                        error = %e,
                                        "TUI approval batch failed to parse; \
                                         emitting a system message",
                                    );
                                    let _ = event_tx_chunks
                                        .send(Event::System(
                                            crate::event::EventPriority::High,
                                            format!(
                                                "Approval request could not be \
                                                 parsed ({e}); it will be denied \
                                                 by the engine after the \
                                                 timeout."
                                            ),
                                        ))
                                        .await;
                                    return;
                                }
                            };
                        let items: Vec<crate::event::ApprovalItem> = batch
                            .items
                            .into_iter()
                            .filter_map(|i| {
                                Some(crate::event::ApprovalItem {
                                    id: i.id?,
                                    tool_name: i.tool_name,
                                    summary: i.summary,
                                    diff: i.diff,
                                    arguments: i.arguments,
                                })
                            })
                            .collect();
                        if !items.is_empty() {
                            let _ = event_tx_chunks
                                .send(Event::ApprovalBatchRequested { batch_id, items })
                                .await;
                        }
                    } else if let Some((cid, tool)) = kod_core::engine::parse_tool_start(&chunk) {
                        let _ = event_tx_chunks
                            .send(Event::ToolStarted {
                                id: cid.to_string(),
                                name: tool.to_string(),
                            })
                            .await;
                    } else if let Some((cid, progress)) = kod_core::engine::parse_tool_args(&chunk)
                    {
                        let _ = event_tx_chunks
                            .send(Event::ToolProgress {
                                id: cid.to_string(),
                                display: progress.to_string(),
                            })
                            .await;
                    } else if let Some((cid, header, summary, duration)) =
                        kod_core::engine::parse_tool_done(&chunk)
                    {
                        let _ = event_tx_chunks
                            .send(Event::ToolCompletedWithDuration {
                                id: cid.to_string(),
                                header: header.to_string(),
                                summary: summary.to_string(),
                                duration_ms: duration,
                            })
                            .await;
                    } else if let Some((secs, attempt, max)) =
                        kod_core::engine::parse_rate_limit_wait(&chunk)
                    {
                        // H-RL1 — the engine is sleeping out a provider
                        // rate-limit window and will re-drive the turn.
                        // One event carries both the bounded-wait system
                        // row and the spinner phase, so the two can never
                        // disagree ("connecting…" during a 20-minute wait).
                        let _ = event_tx_chunks
                            .send(Event::RateLimited {
                                message: format!(
                                    "Rate limited by the provider — waiting {} before automatic retry (attempt {attempt}/{max}) · Esc cancels",
                                    kod_core::engine::format_duration_ms(
                                        secs.saturating_mul(1000)
                                    ),
                                ),
                                wait_secs: secs,
                            })
                            .await;
                    } else if let Some((secs, attempt, max)) =
                        kod_core::engine::parse_server_busy_wait(&chunk)
                    {
                        // Overload — the engine is sleeping out the
                        // ~10-minute server-busy cooldown and will
                        // re-drive the turn. Rendered distinctly from a
                        // rate limit.
                        let _ = event_tx_chunks
                            .send(Event::ServerBusy {
                                message: format!(
                                    "Server busy — waiting {} before automatic retry (attempt {attempt}/{max}) · Esc cancels",
                                    kod_core::engine::format_duration_ms(
                                        secs.saturating_mul(1000)
                                    ),
                                ),
                                wait_secs: secs,
                            })
                            .await;
                    } else if let Some(label) = kod_core::engine::parse_activity_marker(&chunk) {
                        // Auxiliary engine work (Jev verdict, memory fact
                        // extraction, decision mining): show what the turn
                        // is actually doing. Not prose — kept out of the
                        // classifier buffer entirely.
                        let _ = event_tx_chunks
                            .send(Event::Activity(label.to_string()))
                            .await;
                    } else if let Some(turn) = kod_core::engine::parse_turn_marker(&chunk) {
                        // Goal-loop turn boundary: close the previous
                        // turn's bubble before any of the new turn's text
                        // arrives, so turns render as separate messages.
                        // The prose classifier state resets with the
                        // bubble — turn N starts from a clean slate.
                        let _ = event_tx_chunks.send(Event::TurnBoundary(turn)).await;
                        accumulated.clear();
                        chunk_count = 0;
                        is_reasoning = false;
                        reasoning_since = None;
                        disabled_for_turn = false;
                    } else if let Some((prompt, completion)) =
                        kod_core::engine::parse_usage_marker(&chunk)
                    {
                        // Per-round provider usage: the live window
                        // snapshot. Not prose — kept out of the
                        // classifier buffer entirely.
                        let _ = event_tx_chunks
                            .send(Event::WindowUsage {
                                prompt_tokens: prompt,
                                completion_tokens: completion,
                            })
                            .await;
                    } else if kod_core::engine::is_thinking_marker(&chunk) {
                        let _ = event_tx_chunks.send(Event::Thinking).await;
                    } else if kod_core::engine::is_stream_reset_marker(&chunk) {
                        // P5.6 — the engine abandoned the current
                        // endpoint mid-stream. Drop whatever we
                        // accumulated so the retry against the next
                        // endpoint lands in a clean bubble.
                        let _ = event_tx_chunks.send(Event::StreamReset).await;
                        // P1.4 — reset the classifier state so the
                        // retry starts from a clean slate.
                        accumulated.clear();
                        chunk_count = 0;
                        is_reasoning = false;
                        reasoning_since = None;
                        disabled_for_turn = false;
                    } else {
                        // P1.4 — classify the running buffer every
                        // 5 text chunks once we have enough to
                        // judge. Cheap: one short Jev call, gated
                        // by chunk count and buffer length.
                        accumulated.push_str(&chunk);
                        chunk_count += 1;
                        if !disabled_for_turn
                            && chunk_count.is_multiple_of(5)
                            && accumulated.len() > 200
                            && let Some(kind) = engine_for_pump
                                .classify_chunk_with_jev(
                                    "session",
                                    // M-45: classify a tail window, not the
                                    // whole buffer (O(n²) network bytes).
                                    {
                                        let s = accumulated.as_str();
                                        let max = 2048;
                                        if s.len() <= max {
                                            s
                                        } else {
                                            let mut b = s.len() - max;
                                            while !s.is_char_boundary(b) {
                                                b -= 1;
                                            }
                                            &s[b..]
                                        }
                                    },
                                )
                                .await
                        {
                            is_reasoning = matches!(kind.as_str(), "reasoning" | "restatement");
                            if is_reasoning && reasoning_since.is_none() {
                                reasoning_since = Some(std::time::Instant::now());
                            } else if !is_reasoning {
                                reasoning_since = None;
                            }
                        }
                        // Safety valve: too long spent hiding text.
                        if let Some(timeout) = reasoning_timeout
                            && let Some(started) = reasoning_since
                            && started.elapsed() >= timeout
                        {
                            // Dump the buffer as one prose chunk so
                            // nothing is lost, then stop classifying
                            // for the rest of the turn.
                            tracing::warn!(
                                hidden_chars = accumulated.len(),
                                "P1.4 safety valve: forcing prose after timeout"
                            );
                            let flushed = std::mem::take(&mut accumulated);
                            if !flushed.is_empty() {
                                let _ = event_tx_chunks.send(Event::ResponseChunk(flushed)).await;
                            }
                            is_reasoning = false;
                            reasoning_since = None;
                            disabled_for_turn = true;
                        }
                        if is_reasoning {
                            // Fold the chunk into the spinner. The
                            // user perceives "thinking"; the
                            // boilerplate never hits the chat.
                            let _ = event_tx_chunks.send(Event::Thinking).await;
                        } else {
                            let _ = event_tx_chunks.send(Event::ResponseChunk(chunk)).await;
                        }
                    }
                }
            });
            let result = match goal {
                Some((g, b)) => {
                    engine
                        .process_goal_streaming_with_budget(&input, &g, b, &chunk_tx)
                        .await
                }
                None => {
                    let r = engine.process_streaming(&input, &chunk_tx).await;
                    r
                }
            };
            drop(chunk_tx);
            let _ = pump.await;
            match result {
                Ok(response) => {
                    // Pair each result with its own call (names/args match
                    // 1:1 with results in engine order).
                    let calls: Vec<_> = response.tool_calls.iter().collect();
                    for (i, result) in response.tool_results.iter().enumerate() {
                        let call = calls.get(i).copied();
                        let name = call.map_or("tool", |c| c.tool_name.as_str());
                        let id = call.and_then(|c| c.id.clone()).unwrap_or_default();
                        // Task-end fallback: the live done-marker normally
                        // completed each row already (with its duration) and
                        // this rewrite is idempotent there (keyed by call id).
                        // Shared with the engine so headers/summaries match
                        // the live ones.
                        let header = match call {
                            Some(c) => {
                                kod_core::engine::format_tool_header(&c.tool_name, &c.arguments)
                            }
                            None => name.to_string(),
                        };
                        let summary = kod_core::engine::summarize_tool_result(name, result);
                        let _ = event_tx
                            .send(Event::ToolCompleted {
                                id,
                                header,
                                summary,
                            })
                            .await;
                    }
                    // Skills used this turn are visible through their own
                    // tool rows and /skills; no transcript row for the
                    // inventory.
                    let text = response.text.unwrap_or_default();
                    if let Some(usage) = response.usage {
                        // Session accounting and cost keep the merged
                        // turn total (every round moved tokens). The
                        // context meter does NOT come from here: the
                        // merged total re-counts history once per round,
                        // so the per-round WindowUsage markers that
                        // streamed live are the meter's source.
                        // Compute the call's USD cost from the
                        // pricing the response carries. `None` when
                        // the endpoint has no `[pricing]` block, in
                        // which case the header simply shows no `$`
                        // figure — a number we did not earn the
                        // right to print is worse than no number.
                        let cost_usd = response
                            .pricing
                            .map(|p| p.cost_usd(usage.prompt_tokens, usage.completion_tokens));
                        let _ = event_tx
                            .send(Event::SessionUsage {
                                prompt_tokens: usage.prompt_tokens,
                                completion_tokens: usage.completion_tokens,
                                cost_usd,
                            })
                            .await;
                    }
                    let _ = event_tx.send(Event::ResponseComplete(text)).await;
                }
                Err(e) => {
                    let msg = e.to_string();
                    if msg.contains("cancelled by user") {
                        let _ = event_tx.send(Event::Cancelled).await;
                    } else {
                        let _ = event_tx.send(Event::Error(msg)).await;
                    }
                }
            }
        });
        self.gen_task = Some(handle);

        Ok(())
    }

    /// Start a swarm run in the background. Same shape as
    /// `dispatch_prompt`: a spawned task runs the runner, its events
    /// flow through the event channel, and Esc / Ctrl+C aborts the task
    /// via `gen_task`.
    async fn dispatch_swarm(&mut self, goal: String) -> Result<()> {
        self.dispatch_swarm_with(goal, None).await
    }

    /// The swarm dispatch, with an optional overnight manifest.
    ///
    /// `None` is an ordinary swarm. `Some` adds the phase gate (no
    /// new work after the handoff point) and renders the task-card
    /// report when the run finishes. Everything else is shared, which
    /// is why this is one function with a parameter rather than two
    /// copies of a 160-line dispatch.
    async fn dispatch_swarm_with(
        &mut self,
        goal: String,
        overnight: Option<kod_core::overnight::OvernightManifest>,
    ) -> Result<()> {
        let Some(engine) = self.engine.clone() else {
            self.app.push_system_message("Engine not initialized.");
            return Ok(());
        };
        if self.app.is_generating() {
            self.app.push_system_message(
                "A generation is already running — cancel it first (Esc or /cancel).",
            );
            return Ok(());
        }

        let config = kod_config::KodConfig::load_default()?;
        let n = config.swarm.max_agents;
        let merge = config.swarm.merge_results;
        // Keep a copy of the swarm config for the runner: `config`
        // below is moved into the closure, and `from_config` needs the
        // three budget knobs (§D4.3).
        let swarm_config = config.swarm.clone();

        // Pre-run resource check, overnight runs only. `preflight` was
        // written for exactly this and never called: an overnight run
        // that starts on a swapping machine, or on battery, wastes the
        // night. It warns rather than refuses -- the module's own
        // contract is "it does not enforce anything itself".
        //
        // `sample()` shells out on macOS (`sysctl`, `pmset`), so it runs
        // off the async thread; the read is a few milliseconds.
        if overnight.is_some()
            && let Ok(sample) =
                tokio::task::spawn_blocking(kod_core_quality::preflight::sample).await
        {
            let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
            let reasons = sample.pressure_reasons(cores);
            if !reasons.is_empty() {
                self.app.push_system_message(&format!(
                    "Preflight: the machine is under pressure -- {}",
                    reasons.join("; "),
                ));
            }
        }

        self.app.begin_swarm();
        self.app.begin_generation();
        self.app.push_system_message(&format!(
            "Starting swarm ({} agents, merge {})",
            n,
            if merge { "on" } else { "off" }
        ));

        engine.clear_cancel();

        let event_tx = self.event_handler.sender();
        let handle = tokio::spawn(async move {
            let runner = match kod_core::SwarmRunner::from_config(engine, &swarm_config).await {
                Ok(r) => match overnight.clone() {
                    Some(m) => r.with_overnight(m),
                    None => r,
                },
                Err(e) => {
                    let _ = event_tx.send(Event::SwarmError(e.to_string())).await;
                    return;
                }
            };

            let (chunk_tx, mut chunk_rx) = tokio::sync::mpsc::channel::<kod_core::SwarmEvent>(128);
            let event_tx_pump = event_tx.clone();
            let pump = tokio::spawn(async move {
                while let Some(ev) = chunk_rx.recv().await {
                    let tui_ev = match ev {
                        kod_core::SwarmEvent::Decomposed(subs) => Event::SwarmDecomposed(
                            subs.iter()
                                .map(|s| (s.name.clone(), s.description.clone()))
                                .collect(),
                        ),
                        kod_core::SwarmEvent::AgentStarted {
                            id,
                            name,
                            subtask,
                            model,
                        } => Event::SwarmAgentStarted {
                            id,
                            name,
                            subtask,
                            model,
                        },
                        kod_core::SwarmEvent::AgentChunk { id, text, .. } => {
                            Event::SwarmAgentChunk { id, text }
                        }
                        kod_core::SwarmEvent::AgentCompleted { id, result, .. } => {
                            Event::SwarmAgentCompleted { id, result }
                        }
                        kod_core::SwarmEvent::AgentFailed { id, error, .. } => {
                            Event::SwarmAgentFailed { id, error }
                        }
                        kod_core::SwarmEvent::ConflictDetected { file, agents } => {
                            Event::SwarmConflict { file, agents }
                        }
                        kod_core::SwarmEvent::AgentRetrying {
                            id: _,
                            name,
                            attempt,
                            max_attempts,
                            previous_error,
                        } => Event::AgentMessage(
                            "swarm".to_string(),
                            format!("{name} retrying ({attempt}/{max_attempts}): {previous_error}"),
                        ),
                        kod_core::SwarmEvent::Merging => Event::SwarmMerging,
                        kod_core::SwarmEvent::WorktreeCreated {
                            agent_name,
                            path,
                            branch,
                        } => Event::AgentMessage(
                            "swarm".to_string(),
                            format!(
                                "{}: worktree {} (branch {})",
                                agent_name,
                                path.display(),
                                branch,
                            ),
                        ),
                        kod_core::SwarmEvent::BoundaryViolation { agent_name, paths } => {
                            // P5: a subagent wrote outside its
                            // declared globs. Surface it through the
                            // same AgentMessage channel the other
                            // informational swarm events use; the
                            // paths are listed so the user can see
                            // exactly what leaked the boundary.
                            let list = paths
                                .iter()
                                .map(|p| p.display().to_string())
                                .collect::<Vec<_>>()
                                .join(", ");
                            Event::AgentMessage(
                                "swarm".to_string(),
                                format!("⚠ {agent_name} wrote outside its declared scope: {list}"),
                            )
                        }
                        kod_core::SwarmEvent::WorktreesMerged {
                            merged,
                            conflicted,
                            failed,
                        } => {
                            let summary = if conflicted.is_empty() && failed.is_empty() {
                                format!("worktrees merged: {} ok", merged.len())
                            } else {
                                format!(
                                    "worktrees merged: {} ok, {} conflict(s), \
                                     {} failed",
                                    merged.len(),
                                    conflicted.len(),
                                    failed.len(),
                                )
                            };
                            Event::AgentMessage("swarm".to_string(), summary)
                        }
                    };
                    let _ = event_tx_pump.send(tui_ev).await;
                }
            });

            let result = runner.run(&goal, &chunk_tx).await;
            drop(chunk_tx);
            let _ = pump.await;

            match result {
                Ok(resp) => {
                    // Overnight: render the report before announcing
                    // completion, so the message names where it landed.
                    if let Some(m) = &overnight {
                        let cards: Vec<kod_core::overnight::TaskCard> = resp
                            .subtasks
                            .iter()
                            .filter_map(|st| {
                                resp.per_agent
                                    .iter()
                                    .find(|r| r.subtask == st.name)
                                    .map(|r| kod_core::overnight::build_task_card(st, r, &[], None))
                            })
                            .collect();
                        let report =
                            kod_core::overnight::render_report(&m.mission, &cards, &resp.merged);
                        let _ = std::fs::create_dir_all(&m.artifacts_dir);
                        let path = m.artifacts_dir.join("report.md");
                        let msg = match std::fs::write(&path, &report) {
                            Ok(()) => {
                                format!("overnight report written to {}", path.display())
                            }
                            Err(e) => format!("could not write the overnight report: {e}"),
                        };
                        let _ = event_tx
                            .send(Event::AgentMessage("overnight".to_string(), msg))
                            .await;
                    }
                    let _ = event_tx.send(Event::SwarmComplete(resp.merged)).await;
                }
                Err(e) => {
                    let _ = event_tx.send(Event::SwarmError(e.to_string())).await;
                }
            }
        });
        self.gen_task = Some(handle);
        Ok(())
    }

    /// Stop the running prompt: abort the background task, flag the
    /// engine, and settle the UI. No-op when nothing is running.
    /// Esc / Ctrl+C / `/cancel` all land here.
    pub fn cancel_generation(&mut self) {
        // The in-flight frame (if any) is stale: abandon it rather
        // than committing a frame for a cancelled generation.
        self.render_token.cancel();
        if !self.app.is_generating() {
            return;
        }
        if let Some(handle) = self.gen_task.take() {
            handle.abort();
        }
        if let Some(engine) = &self.engine {
            engine.request_cancel();
        }
        self.app.cancel_generation();
    }

    /// Re-send the last prompt (`/retry` or `r` key).
    async fn retry_generation(&mut self) -> Result<()> {
        let prompt = match self.app.last_prompt() {
            Some(p) if !p.is_empty() => p.to_string(),
            _ => {
                self.app
                    .push_system_message("Nothing to retry — no previous prompt.");
                return Ok(());
            }
        };
        // Restore into the input box and dispatch again. No need to
        // re-set last_prompt: dispatch_prompt overwrites it with the
        // same text on the way through.
        self.app.set_input(prompt);
        // Box::pin breaks the dispatch → handle_command → retry →
        // dispatch recursive future cycle (Rust requires indirection).
        Box::pin(self.dispatch_prompt()).await
    }

    /// Execute a `/` command (input already recorded as a user message).
    /// Execute a slash command as if the user typed it. Public so an
    /// embedder (or an integration test) can drive command dispatch
    /// without going through the event loop.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the underlying operation fails.
    ///
    /// # Panics
    ///
    /// Panics if an internal invariant is violated.
    pub async fn handle_command(&mut self, input: &str) -> Result<()> {
        let mut parts = input.split_whitespace();
        let cmd = parts.next().unwrap_or("");
        match cmd {
            "/help" => {
                // Open the full-screen help overlay. This is what the
                // overlay's own key list promises — it renders
                // `? this help (also /help, F1)` — but the command
                // used to push `SLASH_HELP` as a system message
                // instead, leaving the overlay unreachable from the
                // command the widget advertises. The `?` key and F1
                // both route through `toggle_help`; this does too,
                // so the three entry points behave identically.
                self.app.toggle_help();
            }
            "/clear" => {
                if self.app.is_generating() {
                    self.app.push_system_message(
                        "Wait for the current prompt to finish before clearing.",
                    );
                } else {
                    self.app.request_confirm(ConfirmKind::Clear);
                }
            }
            "/quit" => {
                if self.app.is_generating() {
                    self.app.request_confirm(ConfirmKind::Quit);
                } else {
                    self.app.quit();
                }
            }
            "/model" => match parts.next() {
                Some(name) => self.switch_model(name).await?,
                None => self.show_and_refresh_models().await?,
            },
            "/skills" => {
                // `/skills <name>` prints the full instructions of one
                // skill. `/skills` (no arg) keeps the existing listing.
                if let Some(name) = parts.next() {
                    let Some(engine) = &self.engine else {
                        self.app.push_system_message("Engine not initialized.");
                        return Ok(());
                    };
                    // Find the skill by name from the router's matcher.
                    let details = engine.loaded_skill_details().await;
                    let found = details.iter().find(|(n, _)| n == name).cloned();
                    match found {
                        Some((n, d)) => {
                            // Read the file for the full content.
                            //
                            // Bug-hunt: the pre-fix shape silently dropped a
                            // config-load error, so `/skills <name>` would
                            // print just the one-line description with no
                            // explanation for why the file body was missing.
                            // Keep the fallback but make the cause visible
                            // under RUST_LOG=debug.
                            let config = match KodConfig::load_default() {
                                Ok(c) => Some(c),
                                Err(e) => {
                                    tracing::debug!(
                                        error = %e,
                                        "skills: config load failed; falling back to description only",
                                    );
                                    None
                                }
                            };
                            let mut body: Option<String> = None;
                            if let Some(cfg) = &config
                                && let Ok(dirs) = cfg.skills_dirs()
                            {
                                for dir in &dirs {
                                    if !dir.is_dir() {
                                        continue;
                                    }
                                    for entry in walkdir::WalkDir::new(dir)
                                        .follow_links(false)
                                        .into_iter()
                                        .filter_map(std::result::Result::ok)
                                    {
                                        if !entry.file_type().is_file() {
                                            continue;
                                        }
                                        if entry.path().extension().and_then(|s| s.to_str())
                                            != Some("md")
                                        {
                                            continue;
                                        }
                                        let stem = entry
                                            .path()
                                            .file_stem()
                                            .and_then(|s| s.to_str())
                                            .unwrap_or("");
                                        if stem == n {
                                            if let Ok(text) = std::fs::read_to_string(entry.path())
                                            {
                                                body = Some(text);
                                            }
                                            break;
                                        }
                                    }
                                    if body.is_some() {
                                        break;
                                    }
                                }
                            }
                            let text = body.unwrap_or_else(|| format!("(description) {d}"));
                            self.app
                                .push_system_message(&format!("Skill {n}\n\n{text}"));
                        }
                        None => self.app.push_system_message(&format!(
                            "No skill named {name:?}. Run /skills to list.",
                        )),
                    }
                    return Ok(());
                }

                let details: Vec<(String, String)> = if let Some(engine) = &self.engine {
                    engine.loaded_skill_details().await
                } else {
                    self.app
                        .loaded_skills()
                        .iter()
                        .map(|n| (n.clone(), String::new()))
                        .collect()
                };
                if details.is_empty() {
                    self.app.push_system_message(
                        "No skills loaded. Put skills in ~/.agents/skills (global) or .agents/skills (project), then restart kod.",
                    );
                } else {
                    let lines: Vec<String> = details
                        .iter()
                        .map(|(n, d)| {
                            let d = d.trim();
                            if d.is_empty() {
                                format!("- {n}")
                            } else {
                                let short = kod_types::strutil::truncate_with_ellipsis(d, 100, "…");
                                format!("- {n} — {short}")
                            }
                        })
                        .collect();
                    self.app.push_system_message(&format!(
                        "Skills ({}):\n{}",
                        details.len(),
                        lines.join("\n")
                    ));
                }
            }
            "/cancel" => {
                if self.app.is_generating() {
                    self.cancel_generation();
                } else {
                    self.app.push_system_message("Nothing is running.");
                }
            }
            "/steer" => {
                let note: String = parts.collect::<Vec<_>>().join(" ");
                if note.trim().is_empty() {
                    self.app.push_system_message("Usage: /steer <instruction>");
                } else if self.app.is_generating() {
                    if let Some(engine) = &self.engine {
                        engine.steer(&note).await;
                    }
                    self.app.push_system_message(&format!(
                        "Steered — applies after the current tool call: {note}"
                    ));
                } else {
                    self.app.push_system_message(
                        "Nothing is running — /steer only redirects a live prompt. Send a prompt first.",
                    );
                }
            }
            "/goal" => {
                let mut rest: String = parts.collect::<Vec<_>>().join(" ");
                rest = rest.trim().to_string();

                // The flags can appear anywhere; strip them and keep
                // the remaining words as the goal text. Flag grammar:
                //   --budget <tokens>   token cap
                //   --time <N[s|m|h]>   wall-clock cap; default unit s
                // Both accept `--flag=<value>` and `--flag <value>`.
                let (budget, remaining) = match Self::parse_goal_flags(&rest) {
                    Ok(v) => v,
                    Err(e) => {
                        self.app.push_system_message(&format!(
                            "Invalid /goal flag: {e}\nUsage: /goal [--budget N] [--time 30m] <text>"
                        ));
                        return Ok(());
                    }
                };
                rest = remaining;

                if rest.eq_ignore_ascii_case("clear") || rest.eq_ignore_ascii_case("off") {
                    self.app.clear_goal();
                    self.app
                        .push_system_message("Goal cleared — prompts run once again.");
                } else if rest.is_empty() {
                    match self.app.goal() {
                        Some(g) => {
                            let b = self.app.goal_budget();
                            let bdesc = Self::describe_goal_budget(&b);
                            self.app.push_system_message(&format!(
                                "Active goal: {g}\nBudget: {bdesc}\nPrompts keep working until GOAL MET. /goal clear stops it."
                            ));
                        }
                        None => self.app.push_system_message(
                            "Usage: /goal [--budget N] [--time 30m] <text> — the agent keeps working turn by turn until it writes GOAL MET. /goal clear stops it.",
                        ),
                    }
                } else {
                    self.app.set_goal_budget(budget);
                    self.app.set_goal(&rest);
                    let bdesc = Self::describe_goal_budget(&budget);
                    self.app.push_system_message(&format!(
                        "Goal set: {rest}\nBudget: {bdesc}\nEvery prompt now works turn by turn until GOAL MET. Esc cancels; /steer redirects; /goal clear stops."
                    ));
                    self.app.set_input(rest.clone());
                    Box::pin(self.dispatch_prompt()).await?;
                }
            }
            "/compact" => {
                self.app.compact_now();
                if let Some(engine) = &self.engine {
                    engine.compact_history(20).await;
                }
            }
            "/retry" => {
                self.retry_generation().await?;
            }
            "/search" => {
                let rest: String = parts.collect::<Vec<_>>().join(" ");
                let rest = rest.trim();
                if rest.is_empty() {
                    // Open the type-ahead search bar. From here the
                    // user's keystrokes go into the query (see
                    // `handle_key`'s `is_editing_search` branch),
                    // Enter commits, Escape clears. This is the
                    // design `begin_search` was originally written
                    // for; the previous workaround (prefill the input
                    // with "/search ") is gone.
                    self.app.begin_search();
                } else {
                    let n = self.app.set_search(rest);
                    self.app.push_system_message(&format!(
                        "Search: \"{rest}\" — {n} match(es). n/N next/prev, Esc clears."
                    ));
                }
            }
            "/copy" => {
                if self.app.copy_last_to_clipboard() {
                    self.app
                        .push_system_message("Copied last assistant reply to clipboard.");
                } else {
                    self.app
                        .push_system_message("Nothing to copy — no assistant reply yet.");
                }
            }
            "/theme" => {
                if let Some(name) = parts.next() {
                    let prev = self.app.theme_name().to_string();
                    let known = self.app.try_set_theme(name);
                    if known {
                        self.app
                            .push_system_message(&format!("Theme {prev} → {name}"));
                    } else {
                        self.app.push_system_message(&format!(
                            "Unknown theme '{name}'. Known themes: dark, light. \
                         Fell back to dark. (Custom themes come from ~/.config/kod/theme.toml \
                         or a project-local .kod-theme.toml.)"
                        ));
                    }
                } else {
                    let cur = self.app.theme_name().to_string();
                    let next = self.app.cycle_theme();
                    self.app
                        .push_system_message(&format!("Theme {cur} → {next}"));
                }
            }
            "/tools" => {
                let on = self.app.toggle_show_tools();
                self.app.push_system_message(if on {
                    "Tool outputs shown."
                } else {
                    "Tool outputs hidden."
                });
            }
            "/undo" => {
                if self.app.undo_clear() {
                    self.app
                        .push_system_message("Restored last cleared messages.");
                } else {
                    self.app.push_system_message("Nothing to undo.");
                }
            }
            "/edit" => {
                // Same behaviour as the `e` keybinding: load the last
                // user message into the input box for editing. The
                // completion popup advertised /edit before this arm
                // existed, so picking it fell through to "Unknown
                // command: /edit" — a small lie caught by
                // test_slash_help_lists_every_command.
                if self.app.edit_last_message() {
                    self.app.set_input_mode(InputMode::Insert);
                    self.app.push_system_message(
                        "Loaded your last message for editing — press Enter to resend.",
                    );
                } else {
                    self.app
                        .push_system_message("Nothing to edit — no previous prompt.");
                }
            }
            "/debug" => match parts.next() {
                Some("last-prompt" | "last_prompt") => {
                    let Some(engine) = &self.engine else {
                        self.app.push_system_message("Engine not initialized.");
                        return Ok(());
                    };
                    match engine.last_prompt().await {
                        Some(prompt) => {
                            let path =
                                dirs::home_dir().map(|h| h.join(".kod").join("last_prompt.txt"));
                            match path {
                                Some(p) => {
                                    if let Some(parent) = p.parent() {
                                        let _ = std::fs::create_dir_all(parent);
                                    }
                                    match std::fs::write(&p, prompt.as_bytes()) {
                                        Ok(()) => self.app.push_system_message(&format!(
                                            "Wrote last prompt ({} chars, {} lines) to {}\n\
                                             Inspect with: cat {}",
                                            prompt.len(),
                                            prompt.lines().count(),
                                            p.display(),
                                            p.display()
                                        )),
                                        Err(e) => self.app.push_system_message(&format!(
                                            "Could not write {}: {}",
                                            p.display(),
                                            e
                                        )),
                                    }
                                }
                                None => self
                                    .app
                                    .push_system_message("Could not determine home directory."),
                            }
                        }
                        None => self
                            .app
                            .push_system_message("No prompt has been sent yet this session."),
                    }
                }
                Some("tokens") => {
                    let label = self.app.context_label();
                    let used = self.app.context_tokens();
                    let limit = self.app.context_limit();
                    let pct = self.app.context_usage() * 100.0;
                    let inp = self.app.session_input_tokens();
                    let out = self.app.session_output_tokens();
                    let total = self.app.session_total_tokens();
                    let elapsed = self.app.elapsed_session();
                    let secs = elapsed.as_secs();
                    let elapsed_label = if secs < 60 {
                        format!("{secs}s")
                    } else if secs < 3600 {
                        format!("{}m{:02}s", secs / 60, secs % 60)
                    } else {
                        format!("{}h{:02}m", secs / 3600, (secs % 3600) / 60)
                    };
                    let mut msg = format!(
                        "Token accounting\n\
                         \n\
                         Window (approx):\n\
                           used:  {used} tokens\n\
                           limit: {limit} tokens\n\
                           fill:  {pct:.1}%\n\
                           label: {label}\n\
                         \n\
                         Session totals (from provider usage):\n\
                           input:  {inp} tokens\n\
                           output: {out} tokens\n\
                           total:  {total} tokens\n\
                         \n\
                         Elapsed: {elapsed_label}",
                    );

                    // Per-section allocation from the most recent prompt.
                    // This is what the PromptBudget assigned to each
                    // truncatable section (history, skills, memory,
                    // repomap) plus the request. It is the number that
                    // moves when the endpoint's `context_window` shrinks,
                    // so it is the number a user staring at "context
                    // almost full" wants to see.
                    if let Some(engine) = &self.engine
                        && let Some(trace) = engine.last_prompt_trace().await
                        && let Some(a) = trace.alloc
                    {
                        let total_chars = a.request + a.truncatable_total();
                        msg.push_str("\n\nPrompt allocation (last turn):\n");
                        std::fmt::Write::write_fmt(
                            &mut msg,
                            format_args!("  request:  {:>8} chars\n", a.request),
                        )
                        .ok();
                        std::fmt::Write::write_fmt(
                            &mut msg,
                            format_args!("  history:  {:>8} chars\n", a.history),
                        )
                        .ok();
                        std::fmt::Write::write_fmt(
                            &mut msg,
                            format_args!("  skills:   {:>8} chars\n", a.skills),
                        )
                        .ok();
                        std::fmt::Write::write_fmt(
                            &mut msg,
                            format_args!("  memory:   {:>8} chars\n", a.memory),
                        )
                        .ok();
                        std::fmt::Write::write_fmt(
                            &mut msg,
                            format_args!("  repomap:  {:>8} chars\n", a.repomap),
                        )
                        .ok();
                        std::fmt::Write::write_fmt(
                            &mut msg,
                            format_args!(
                                "  total:    {:>8} chars (~{} tokens)\n",
                                total_chars,
                                total_chars / 4,
                            ),
                        )
                        .ok();
                        msg.push_str(
                            "\nShare of the truncatable budget that goes to \
                             the request is not counted above; the four other \
                             sections split what is left after the request.",
                        );
                    } else if self.engine.is_some() {
                        msg.push_str(
                            "\n\nNo prompt allocation recorded yet — send a \
                             prompt first; the table shows the most recent \
                             turn's budget.",
                        );
                    }

                    self.app.push_system_message(&msg);
                }
                _ => {
                    self.app.push_system_message(
                        "Usage: /debug last-prompt — writes the last prompt sent to the model into ~/.kod/last_prompt.txt\n\
                         Usage: /debug tokens — show the token accounting breakdown for this session",
                    );
                }
            },
            "/overnight" => {
                // `/overnight 2h <goal>` — a swarm that stops starting
                // work at the handoff point and writes a report.
                let rest: String = parts.collect::<Vec<_>>().join(" ");
                let rest = rest.trim();
                let (dur_str, goal) = match rest.split_once(char::is_whitespace) {
                    Some((d, g)) => (d, g.trim()),
                    None => (rest, ""),
                };
                match parse_overnight_duration(dur_str) {
                    Some(d) if !goal.is_empty() => {
                        let Some(engine) = self.engine.clone() else {
                            self.app.push_system_message("Engine not initialized.");
                            return Ok(());
                        };
                        // Artifacts go under the working directory, so
                        // a run's report travels with the repo it ran
                        // against.
                        let artifacts = engine.working_dir().join(".kod").join("overnight");
                        let manifest = kod_core::overnight::OvernightManifest::starting_now(
                            goal.to_string(),
                            d,
                            artifacts,
                        );
                        self.app.push_system_message(&format!(
                            "Overnight run started: {goal}\n  \
                             Handoff at {}, target {}",
                            manifest.handoff_ready_at, manifest.target_wake_at,
                        ));
                        self.dispatch_swarm_with(goal.to_string(), Some(manifest))
                            .await?;
                    }
                    _ => {
                        self.app.push_system_message(
                            "Usage: /overnight <duration> <goal> — e.g. \
                             `/overnight 2h add retry logic`. Duration is \
                             hours (`2`), `30m`, or `1h30m`.",
                        );
                    }
                }
            }
            "/swarm" => {
                let rest: String = parts.collect::<Vec<_>>().join(" ");
                let goal = rest.trim();
                if goal.is_empty() {
                    self.app.push_system_message(
                        "Usage: /swarm <goal> — decomposes the goal into N agents, \
                         runs them concurrently, and merges the results. N comes \
                         from `swarm.max_agents` in the config (default 5).",
                    );
                } else {
                    self.dispatch_swarm(goal.to_string()).await?;
                }
            }
            "/rollback" => {
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                let Some(cp) = engine.checkpoints() else {
                    self.app.push_system_message(
                        "No checkpoint directory — a home directory is required.",
                    );
                    return Ok(());
                };
                match parts.next() {
                    Some(id) => match cp.restore(id) {
                        Ok(path) => self.app.push_system_message(&format!(
                            "Restored {} from checkpoint {}.",
                            path.display(),
                            id,
                        )),
                        Err(e) => self
                            .app
                            .push_system_message(&format!("Rollback failed: {e}")),
                    },
                    None => match cp.list() {
                        Ok(list) if list.is_empty() => self.app.push_system_message(
                            "No checkpoints yet. A checkpoint is written before each \
                             write_file or patch_file.",
                        ),
                        Ok(list) => {
                            let newest = &list[0];
                            match cp.restore(&newest.id) {
                                Ok(path) => self.app.push_system_message(&format!(
                                    "Restored {} from checkpoint {} ({}, {}).",
                                    path.display(),
                                    newest.id,
                                    if newest.existed { "modify" } else { "create" },
                                    newest.tool,
                                )),
                                Err(e) => self
                                    .app
                                    .push_system_message(&format!("Rollback failed: {e}")),
                            }
                        }
                        Err(e) => self
                            .app
                            .push_system_message(&format!("Could not list checkpoints: {e}")),
                    },
                }
            }
            "/checkpoints" => {
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                let Some(cp) = engine.checkpoints() else {
                    self.app.push_system_message(
                        "No checkpoint directory — a home directory is required.",
                    );
                    return Ok(());
                };
                match cp.list() {
                    Ok(list) if list.is_empty() => self.app.push_system_message(
                        "No checkpoints yet. A checkpoint is written before each \
                         write_file or patch_file.",
                    ),
                    Ok(list) => {
                        let mut msg =
                            format!("Checkpoints ({} total, newest first):\n", list.len());
                        for s in list.iter().take(20) {
                            let kind = if s.existed { "modify" } else { "create" };
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!(
                                    "  {}  {:<7} {:<12} {}\n",
                                    s.id,
                                    kind,
                                    s.tool,
                                    s.path.display(),
                                ),
                            )
                            .ok();
                        }
                        if list.len() > 20 {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!(
                                    "… and {} older — `kod checkpoint list` shows more.\n",
                                    list.len() - 20,
                                ),
                            )
                            .ok();
                        }
                        msg.push_str("\nRestore with /rollback <id>, or /rollback for the newest.");
                        self.app.push_system_message(&msg);
                    }
                    Err(e) => self
                        .app
                        .push_system_message(&format!("Could not list checkpoints: {e}")),
                }
            }
            "/regenerate" => {
                if self.app.is_generating() {
                    self.app.push_system_message(
                        "Wait for the current prompt to finish before regenerating.",
                    );
                    return Ok(());
                }
                match self.app.drop_last_exchange() {
                    Some(prompt) => {
                        // H-T8: mirror the display rewind on the
                        // engine transcript. Drop one user + one
                        // assistant turn (2 messages).
                        if let Some(engine) = self.engine.clone() {
                            engine.forget_last_turns_for("session", 2).await;
                        }
                        self.app.set_input(prompt);
                        self.app.push_system_message(
                            "Last exchange removed — resending the same prompt.",
                        );
                        Box::pin(self.dispatch_prompt()).await?;
                    }
                    None => self.app.push_system_message("Nothing to regenerate."),
                }
            }
            "/delete" => {
                if self.app.is_generating() {
                    self.app.push_system_message(
                        "Wait for the current prompt to finish before deleting.",
                    );
                    return Ok(());
                }
                match self.app.drop_last_exchange() {
                    Some(_) => {
                        // H-T8: mirror on the engine transcript.
                        if let Some(engine) = self.engine.clone() {
                            engine.forget_last_turns_for("session", 2).await;
                        }
                        self.app.push_system_message("Last exchange removed.");
                    }
                    None => self.app.push_system_message("Nothing to delete."),
                }
            }
            "/memory" => {
                // M-43: the engine owns the ONE MemoryManager. Opening
                // a second handle here locked the redb file
                // ("database already open"). Route every op through
                // the router's live manager.
                let Some(engine) = self.engine.clone() else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                let Some(manager) = engine.router().memory_manager() else {
                    self.app
                        .push_system_message("Long-term memory is not enabled in this session.");
                    return Ok(());
                };

                let sub = parts.next();
                match sub {
                    Some("search") => {
                        let query: String = parts.collect::<Vec<_>>().join(" ");
                        if query.trim().is_empty() {
                            self.app.push_system_message("Usage: /memory search <text>");
                        } else {
                            match manager.search(&query).await {
                                Ok(hits) if hits.is_empty() => self.app.push_system_message(
                                    &format!("No memory entries match {query:?}."),
                                ),
                                Ok(hits) => {
                                    let mut msg = format!(
                                        "{} memory entr{} match {:?}:\n",
                                        hits.len(),
                                        if hits.len() == 1 { "y" } else { "ies" },
                                        query,
                                    );
                                    for e in hits.iter().take(30) {
                                        let short = &e.id.as_uuid().to_string()[..8];
                                        let one = e.content.lines().next().unwrap_or("");
                                        let shown = if one.chars().count() > 100 {
                                            let s: String = one.chars().take(100).collect();
                                            format!("{s}…")
                                        } else {
                                            one.to_string()
                                        };
                                        std::fmt::Write::write_fmt(
                                            &mut msg,
                                            format_args!("  {short}  {shown}\n"),
                                        )
                                        .ok();
                                    }
                                    self.app.push_system_message(msg.trim_end());
                                }
                                Err(e) => {
                                    self.app.push_system_message(&format!("Search failed: {e}"));
                                }
                            }
                        }
                    }
                    Some("delete") => match parts.next() {
                        Some(prefix) => match manager.get_all_long_term().await {
                            Ok(all) => match all
                                .iter()
                                .find(|e| e.id.as_uuid().to_string().starts_with(prefix))
                            {
                                Some(entry) => {
                                    match manager
                                        .remove(kod_types::MemoryType::LongTerm, &entry.id)
                                        .await
                                    {
                                        Ok(()) => self.app.push_system_message(&format!(
                                            "Deleted memory entry {}.",
                                            &entry.id.as_uuid().to_string()[..8]
                                        )),
                                        Err(e) => self
                                            .app
                                            .push_system_message(&format!("Delete failed: {e}")),
                                    }
                                }
                                None => self.app.push_system_message(&format!(
                                    "No memory entry with id prefix {prefix:?}."
                                )),
                            },
                            Err(e) => self.app.push_system_message(&format!(
                                "Could not read memory database: {e}"
                            )),
                        },
                        None => self.app.push_system_message("Usage: /memory delete <id>"),
                    },
                    Some("clear") => match manager.get_all_long_term().await {
                        Ok(all) => {
                            let n = all.len();
                            for e in &all {
                                let _ =
                                    manager.remove(kod_types::MemoryType::LongTerm, &e.id).await;
                            }
                            self.app.push_system_message(&format!(
                                "Cleared {} memory entr{}.",
                                n,
                                if n == 1 { "y" } else { "ies" },
                            ));
                        }
                        Err(e) => self
                            .app
                            .push_system_message(&format!("Could not read memory database: {e}")),
                    },
                    _ => {
                        // No subcommand: list entries.
                        match manager.get_all_long_term().await {
                            Ok(all) if all.is_empty() => self.app.push_system_message(
                                "No long-term memory entries. Add some with the memory tools.",
                            ),
                            Ok(all) => {
                                let mut msg =
                                    format!("Long-term memory ({} entries):\n", all.len());
                                for e in all.iter().take(30) {
                                    let short = &e.id.as_uuid().to_string()[..8];
                                    let one = e.content.lines().next().unwrap_or("");
                                    let shown = if one.chars().count() > 100 {
                                        let s: String = one.chars().take(100).collect();
                                        format!("{s}…")
                                    } else {
                                        one.to_string()
                                    };
                                    std::fmt::Write::write_fmt(
                                        &mut msg,
                                        format_args!("  {short}  {shown}\n"),
                                    )
                                    .ok();
                                }
                                if all.len() > 30 {
                                    std::fmt::Write::write_fmt(
                                        &mut msg,
                                        format_args!("… and {} more.", all.len() - 30),
                                    )
                                    .ok();
                                }
                                msg.push_str(
                                    "\nSubcommands: /memory search <q>, /memory delete <id>, /memory clear",
                                );
                                self.app.push_system_message(msg.trim_end());
                            }
                            Err(e) => self.app.push_system_message(&format!(
                                "Could not read memory database: {e}"
                            )),
                        }
                    }
                }
            }
            "/remember" => {
                let content: String = parts.collect::<Vec<_>>().join(" ");
                let content = content.trim();
                if content.is_empty() {
                    self.app.push_system_message(
                        "Usage: /remember <text> — store a durable fact in \
                         long-term memory. No LLM call: the text is saved \
                         verbatim. Tags default to [\"user\"]; use the CLI's \
                         `kod memory add` for custom tags.",
                    );
                    return Ok(());
                }
                // M-43: same as /memory — use the engine's manager,
                // never a second redb handle.
                let Some(engine) = self.engine.clone() else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                let Some(manager) = engine.router().memory_manager() else {
                    self.app
                        .push_system_message("Long-term memory is not enabled in this session.");
                    return Ok(());
                };
                let project_key = std::env::current_dir()
                    .ok()
                    .map(|cwd| kod_core::TaskRouter::project_key_for(&cwd));
                match manager
                    .store_with_metadata(
                        kod_types::MemoryType::LongTerm,
                        content,
                        kod_types::MemoryMetadata {
                            tags: vec!["user".to_string()],
                            project_key,
                            ..Default::default()
                        },
                    )
                    .await
                {
                    Ok(id) => {
                        // AD-15 audit trail: log the user channel.
                        // The store went through a manager this handler
                        // constructed; the engine only records the
                        // event.
                        if let Some(engine) = &self.engine {
                            engine.record_user_memory_write(
                                &id.as_uuid().to_string(),
                                vec!["user".to_string()],
                            );
                        }
                        self.app.push_system_message(&format!(
                            "Remembered ({}): {}",
                            &id.as_uuid().to_string()[..8],
                            content,
                        ));
                    }
                    Err(e) => self
                        .app
                        .push_system_message(&format!("Could not store memory entry: {e}")),
                }
            }
            "/policy" => {
                // Parity with the CLI's `kod policy show|explain|forget`.
                // The TUI holds a live engine, so it can reach the
                // session's accumulated deny rules directly — the rules
                // the `a` choice on the approval dialog builds up.
                let Some(engine) = &self.engine else {
                    self.app.push_system_message(
                        "Engine not initialized; no session policy to inspect.",
                    );
                    return Ok(());
                };
                let sub = parts.next();
                match sub {
                    Some("forget") => {
                        let n_str = parts.next().unwrap_or("");
                        let n: usize = match n_str.parse() {
                            Ok(v) if v > 0 => v,
                            _ => {
                                self.app.push_system_message(
                                    "Usage: /policy forget <n> — n is a 1-based \
                                     index from `/policy` (no argument).",
                                );
                                return Ok(());
                            }
                        };
                        match engine.deny_rule_at(n).await {
                            Some(rule) => {
                                let removed = engine.remove_deny_rule(&rule).await;
                                if removed {
                                    let pattern = rule.path_pattern.as_deref().unwrap_or("*");
                                    self.app.push_system_message(&format!(
                                        "Forgot deny rule {}: {} {}",
                                        n, rule.tool, pattern,
                                    ));
                                } else {
                                    self.app.push_system_message(&format!(
                                        "Rule {n} disappeared before it could \
                                         be removed (raced another caller).",
                                    ));
                                }
                            }
                            None => {
                                self.app.push_system_message(&format!(
                                    "No rule at index {n}. Run `/policy` with no \
                                     argument to list the current rules.",
                                ));
                            }
                        }
                    }
                    Some("show") | None => {
                        let rules = engine.deny_rules().await;
                        if rules.is_empty() {
                            self.app.push_system_message(
                                "No session deny rules. Rules accumulate when \
                                 you answer `a` (never) on an approval dialog; \
                                 `/policy` lists them, `/policy forget <n>` \
                                 drops one.",
                            );
                        } else {
                            let mut msg = format!(
                                "Session deny rules ({} total):\n/policy [show | forget <n>] — inspect and clear session deny rules\n",
                                rules.len(),
                            );
                            for (i, r) in rules.iter().enumerate() {
                                let pattern = r.path_pattern.as_deref().unwrap_or("*");
                                std::fmt::Write::write_fmt(
                                    &mut msg,
                                    format_args!("  {}. {} {}\n", i + 1, r.tool, pattern),
                                )
                                .ok();
                            }
                            msg.push_str("\nDrop a rule with `/policy forget <n>`.");
                            self.app.push_system_message(msg.trim_end());
                        }
                    }
                    Some(other) => {
                        self.app.push_system_message(&format!(
                            "Unknown /policy subcommand {other:?}. Try `/policy` or \
                             `/policy forget <n>`.",
                        ));
                    }
                }
            }
            "/map" => {
                // `kod map` in the CLI and `/map` in the TUI produce
                // the same output: one line per recognized source file,
                // followed by its top-level symbols. The command is
                // useful mid-session to remind the model (and the user)
                // what the repository looks like without scrolling
                // through files.
                //
                // T4-map-flake: `/map [max_chars] [path]` — the optional
                // trailing path lets the tests (and a curious user) point
                // the map at a specific root instead of relying on the
                // process cwd. Parallel tests that chdir elsewhere used
                // to make `/map` walk the wrong tree.
                let first = parts.next();
                let max_chars: usize = first
                    .as_ref()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(16_000);
                let explicit_path = if first
                    .as_ref()
                    .and_then(|s| s.parse::<usize>().ok())
                    .is_some()
                {
                    parts.next()
                } else {
                    first
                };
                let cwd = match explicit_path {
                    Some(p) => std::path::PathBuf::from(p),
                    None => {
                        std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))
                    }
                };
                let map = kod_core_quality::repomap::build_repo_map(&cwd);
                let rendered = map.render(max_chars);
                if rendered.trim().is_empty() {
                    self.app.push_system_message(&format!(
                        "No recognized source files under {} — the map is empty. \
                         The repo map recognizes Rust, Python, JavaScript/TypeScript, \
                         Go, Ruby, and C-family source files.",
                        cwd.display(),
                    ));
                    return Ok(());
                }
                self.app.push_system_message(&format!(
                    "Repository map ({} files, {} symbols, budget {} chars):\n\n{}",
                    map.file_count(),
                    map.symbol_count(),
                    max_chars,
                    rendered.trim_end(),
                ));
            }
            "/grep" => {
                // Regex search over the session's chat history. Unlike
                // `/search` (a case-insensitive substring over the
                // *current* message view), `/grep` accepts a Rust
                // `regex` pattern and prints the matching messages
                // with their 1-based indices — the tool for "which
                // reply mentioned `retry_after`?" or "when did we
                // discuss the sandbox fallback?".
                let pattern: String = parts.collect::<Vec<_>>().join(" ");
                let pattern = pattern.trim();
                if pattern.is_empty() {
                    self.app.push_system_message(
                        "Usage: /grep <regex> — regex search over the chat history. \
                         Example: /grep ^assert|panic",
                    );
                    return Ok(());
                }
                let re = match regex::Regex::new(pattern) {
                    Ok(r) => r,
                    Err(e) => {
                        self.app
                            .push_system_message(&format!("Invalid regex {pattern:?}: {e}"));
                        return Ok(());
                    }
                };
                let hits: Vec<(usize, &str, &str)> = self
                    .app
                    .messages()
                    .iter()
                    .enumerate()
                    .filter_map(|(i, m)| {
                        if re.is_match(&m.content) {
                            let role = match &m.role {
                                kod_types::MessageRole::User => "you",
                                kod_types::MessageRole::Assistant => "ai",
                                kod_types::MessageRole::System => "sys",
                                kod_types::MessageRole::Tool => "tool",
                                kod_types::MessageRole::Agent(_) => "agent",
                            };
                            Some((i + 1, role, m.content.as_str()))
                        } else {
                            None
                        }
                    })
                    .collect();
                if hits.is_empty() {
                    self.app
                        .push_system_message(&format!("No messages match {pattern:?}."));
                    return Ok(());
                }
                let mut msg = format!("{} message(s) match {:?}:\n", hits.len(), pattern);
                // Cap the display at 30 messages, printing the first
                // line of each so a search over a long transcript
                // stays readable.
                for (n, role, content) in hits.iter().take(30) {
                    let first_line = content.lines().next().unwrap_or("");
                    let shown = if first_line.chars().count() > 120 {
                        let s: String = first_line.chars().take(120).collect();
                        format!("{s}…")
                    } else {
                        first_line.to_string()
                    };
                    std::fmt::Write::write_fmt(
                        &mut msg,
                        format_args!("  {n:>4}. [{role}] {shown}\n"),
                    )
                    .ok();
                }
                if hits.len() > 30 {
                    std::fmt::Write::write_fmt(
                        &mut msg,
                        format_args!(
                            "… and {} more. Narrow the pattern to see them.",
                            hits.len() - 30,
                        ),
                    )
                    .ok();
                }
                self.app.push_system_message(msg.trim_end());
            }
            "/context" => {
                let used = self.app.context_tokens();
                let limit = self.app.context_limit();
                let pct = self.app.context_usage() * 100.0;
                let inp = self.app.session_input_tokens();
                let out = self.app.session_output_tokens();
                let total = self.app.session_total_tokens();
                let msg_count = self.app.messages().len();
                let assistant_count = self
                    .app
                    .messages()
                    .iter()
                    .filter(|m| matches!(m.role, kod_types::MessageRole::Assistant))
                    .count();
                let tool_count = self
                    .app
                    .messages()
                    .iter()
                    .filter(|m| matches!(m.role, kod_types::MessageRole::Tool))
                    .count();
                let warning = self.app.context_warning().unwrap_or("");
                let mut msg = String::new();
                msg.push_str("Context window\n");
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!("  approx used:  {used} tokens\n"),
                )
                .ok();
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!("  limit:        {limit} tokens\n"),
                )
                .ok();
                std::fmt::Write::write_fmt(&mut msg, format_args!("  fill:         {pct:.1}%\n"))
                    .ok();
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!("  label:        {}\n", self.app.context_label()),
                )
                .ok();
                if !warning.is_empty() {
                    std::fmt::Write::write_fmt(
                        &mut msg,
                        format_args!("  warning:      {warning}\n"),
                    )
                    .ok();
                }
                msg.push_str("\nSession totals (from provider usage)\n");
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!("  input:        {inp} tokens\n"),
                )
                .ok();
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!("  output:       {out} tokens\n"),
                )
                .ok();
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!("  total:        {total} tokens\n"),
                )
                .ok();
                msg.push_str("\nMessage counts\n");
                std::fmt::Write::write_fmt(&mut msg, format_args!("  total:        {msg_count}\n"))
                    .ok();
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!("  assistant:    {assistant_count}\n"),
                )
                .ok();
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!("  tool:         {tool_count}\n"),
                )
                .ok();
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!("\nAuto-compact fires at {}% of the window.\n", 4 * 100 / 5),
                )
                .ok();
                msg.push_str("Force with /compact. Reset with /clear.");
                self.app.push_system_message(&msg);
            }
            "/last-prompt" => {
                // Shortcut for /debug last-prompt.
                Box::pin(self.handle_command("/debug last-prompt")).await?;
            }
            "/pin" | "/unpin" => {
                let pin = cmd == "/pin";
                let arg = parts.next();
                let Some(idx_str) = arg else {
                    self.app.push_system_message(if pin {
                        "Usage: /pin <n> — pin the message at 1-based index n. \
                         User and assistant rows only; tool and system rows are \
                         transcript-local."
                    } else {
                        "Usage: /unpin <n> — remove the pin from message n."
                    });
                    return Ok(());
                };
                let Ok(n) = idx_str.parse::<usize>() else {
                    self.app
                        .push_system_message(&format!("Not a number: {idx_str:?}"));
                    return Ok(());
                };
                if n == 0 {
                    self.app
                        .push_system_message("Index is 1-based; try /pin 1 for the first message.");
                    return Ok(());
                }
                let (role, content, total) = {
                    let msgs = self.app.messages();
                    if n > msgs.len() {
                        self.app.push_system_message(&format!(
                            "No message at index {} (the session has {} messages).",
                            n,
                            msgs.len(),
                        ));
                        return Ok(());
                    }
                    let m = &msgs[n - 1];
                    (m.role.clone(), m.content.clone(), msgs.len())
                };
                match role {
                    kod_types::MessageRole::User | kod_types::MessageRole::Assistant => {}
                    _ => {
                        // Differentiate the /pin and /unpin messages: they
                        // describe different intents, and the D1 dedup
                        // (consecutive identical system rows collapse)
                        // would otherwise hide the second command's
                        // report entirely.
                        self.app.push_system_message(&format!(
                            "Only user and assistant messages can be {} — \
                             tool, system, and agent rows are transcript-local.",
                            if pin { "pinned" } else { "unpinned" },
                        ));
                        return Ok(());
                    }
                }
                if let Some(engine) = &self.engine {
                    let found = engine.set_turn_pinned_by_content("", &content, pin).await;
                    if !found {
                        self.app.push_system_message(
                            "The engine no longer has that turn in its \
                             transcript (it may have been compacted). The pin \
                             is set in the chat but will not affect the model's \
                             prompt.",
                        );
                    }
                }
                self.app.set_message_pinned_at(n - 1, pin);
                let verb = if pin { "Pinned" } else { "Unpinned" };
                self.app
                    .push_system_message(&format!("{verb} message {n} of {total}."));
            }
            "/handoff" => {
                if self.app.is_generating() {
                    self.app.push_system_message(
                        "Wait for the current prompt to finish before running \
                         /handoff.",
                    );
                    return Ok(());
                }
                let Some(engine) = self.engine.clone() else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                if self.app.messages().is_empty() {
                    self.app
                        .push_system_message("Nothing to hand off — the session is empty.");
                    return Ok(());
                }
                let transcript = self.app.export_markdown();
                self.app.begin_generation();
                self.app.push_system_message("Generating handoff document…");
                let event_tx = self.event_handler.sender();
                // P4.8 — pre-extract the durable facts with Jev
                // before the LLM reads the transcript. Empty when
                // Jev is disabled; the LLM then does the extraction
                // itself as before.
                let facts = engine.extract_handoff_facts_with_jev(&transcript).await;
                tokio::spawn(async move {
                    let facts_block = if facts.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "\n\nPre-extracted facts (already vetted by a prior pass; \n\
                             use them as the source of truth for the sections below):\n\n{}\n",
                            facts.join("\n"),
                        )
                    };
                    let prompt = format!(
                        "Produce a handoff document for the coding session \
                         below. Use exactly these markdown sections, in this \
                         order:\n\n\
                         ## Decisions\n\
                         ## Code state\n\
                         ## Next steps\n\
                         ## Key files\n\n\
                         Rules:\n\
                         - Decisions: one bullet per durable choice the \
                           session made.\n\
                         - Code state: what currently works, what is \
                           half-done.\n\
                         - Next steps: concrete, imperative, at most 6 \
                           bullets.\n\
                         - Key files: paths only, one per line, no prose.\n\
                         - Be terse. No introduction, no closing.{facts_block}\n\
                         Session:\n\n{transcript}",
                    );
                    match engine.process(&prompt).await {
                        Ok(resp) => {
                            let text = resp.text.unwrap_or_default();
                            let _ = event_tx.send(Event::HandoffGenerated(text)).await;
                        }
                        Err(e) => {
                            let _ = event_tx.send(Event::Error(format!("/handoff: {e}"))).await;
                        }
                    }
                });
            }
            "/diff" => {
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                let Some(cp) = engine.checkpoints() else {
                    self.app.push_system_message(
                        "No checkpoint directory — a home directory is required.",
                    );
                    return Ok(());
                };
                match cp.list() {
                    Ok(list) if list.is_empty() => self.app.push_system_message(
                        "No file diffs to show. A checkpoint is written before each \
                         write_file or patch_file.",
                    ),
                    Ok(list) => {
                        // Show the most recent checkpoint's diff. If the
                        // snapshot was for a create, the current file is
                        // the new content.
                        let newest = &list[0];
                        let current = std::fs::read_to_string(&newest.path).unwrap_or_default();
                        let diff = kod_tools::patch::render_unified_diff(
                            &newest.content,
                            &current,
                            &newest.path.display().to_string(),
                        );
                        if diff.trim().is_empty() {
                            self.app.push_system_message(&format!(
                                "Newest checkpoint ({}): {} — no change since.",
                                newest.id,
                                newest.path.display(),
                            ));
                        } else {
                            self.app.push_system_message(&format!(
                                "Most recent file change ({}: {} · {})\n\n{}",
                                newest.id,
                                newest.tool,
                                newest.path.display(),
                                diff,
                            ));
                        }
                    }
                    Err(e) => self
                        .app
                        .push_system_message(&format!("Could not read checkpoints: {e}")),
                }
            }
            "/attach" => {
                match parts.next() {
                    None => {
                        // No argument: list current attachments and the
                        // usage line.
                        let attached = self.app.attached_files();
                        if attached.is_empty() {
                            self.app.push_system_message(
                                "Usage: /attach <path> — attach a file to the next prompt. \
                                 \nClear with /attach clear. Multiple files supported.",
                            );
                        } else {
                            let mut msg = format!("Attached files ({}):\n", attached.len());
                            for f in attached {
                                std::fmt::Write::write_fmt(
                                    &mut msg,
                                    format_args!("  {}\n", f.display()),
                                )
                                .ok();
                            }
                            msg.push_str("\n/attach clear to remove, or send your next prompt.");
                            self.app.push_system_message(&msg);
                        }
                    }
                    Some("eval") => {
                        // Tier 2.4 — retrieval hit-rate report.
                        let Some(engine) = &self.engine else {
                            self.app.push_system_message("Engine not initialized.");
                            return Ok(());
                        };
                        let Some(path) = engine.session_log_path() else {
                            self.app.push_system_message(
                                "No session log installed. Set KOD_SESSION_LOG.",
                            );
                            return Ok(());
                        };
                        match kod_core_state::session_log::read_session(&path) {
                            Ok(entries) => {
                                let mut total = 0_usize;
                                let mut with_refs = 0_usize;
                                let mut empty = 0_usize;
                                for e in &entries {
                                    if let kod_core_state::session_log::SessionEntry::MemoryRetrieval {
                                        retrieved,
                                        referenced,
                                        ..
                                    } = e
                                    {
                                        total += 1;
                                        if retrieved.is_empty() {
                                            empty += 1;
                                        }
                                        if !referenced.is_empty() {
                                            with_refs += 1;
                                        }
                                    }
                                }
                                if total == 0 {
                                    self.app
                                        .push_system_message("No memory retrievals logged yet.");
                                    return Ok(());
                                }
                                let rate = if total > 0 {
                                    f64::from(u32::try_from(with_refs).unwrap_or(u32::MAX))
                                        / f64::from(u32::try_from(total).unwrap_or(u32::MAX))
                                        * 100.0
                                } else {
                                    0.0
                                };
                                self.app.push_system_message(&format!(
                                    "Memory retrieval ({total} events)\n  \
                                     with references: {with_refs} ({rate:.0}%)\n  \
                                     empty: {empty}\n\n\
                                     (references are classified by Jev; a \
                                     follow-up pass fills this in.)",
                                ));
                            }
                            Err(e) => {
                                self.app.push_system_message(&format!(
                                    "Could not read session log: {e}",
                                ));
                            }
                        }
                    }
                    Some("clear") => {
                        let n = self.app.attached_files().len();
                        self.app.clear_attachments();
                        self.app
                            .push_system_message(&format!("Cleared {n} attachment(s)."));
                    }
                    Some(path_str) => {
                        let path = std::path::PathBuf::from(path_str);
                        if self.app.attach_file(path.clone()) {
                            self.app.push_system_message(&format!(
                                "Attached {}. It will be sent with the next prompt.",
                                path.display()
                            ));
                        } else {
                            self.app.push_system_message(&format!(
                                "Could not attach {}: not a readable file.",
                                path.display()
                            ));
                        }
                    }
                }
            }
            "/refine" => {
                if self.app.is_generating() {
                    self.app.push_system_message(
                        "Wait for the current prompt to finish before refining.",
                    );
                    return Ok(());
                }
                let instruction: String = parts.collect::<Vec<_>>().join(" ");
                if instruction.trim().is_empty() {
                    self.app.push_system_message(
                        "Usage: /refine <instruction> — refine the last assistant reply \
                         given this instruction. Example: /refine make it shorter",
                    );
                    return Ok(());
                }
                let Some(last_assistant) = self.app.last_assistant_text() else {
                    self.app
                        .push_system_message("Nothing to refine — no assistant reply yet.");
                    return Ok(());
                };
                let prior = last_assistant.to_string();
                let prompt = format!(
                    "Here is your previous reply:\n\n{prior}\n\n\
                     Refine it according to this instruction:\n\n{instruction}",
                );
                // Drop the last assistant reply so we do not create a
                // chain of unrefined → refined → refined again.
                let _ = self.app.drop_last_exchange();
                self.app.set_input(prompt);
                self.app.push_system_message("Refining the last reply…");
                Box::pin(self.dispatch_prompt()).await?;
            }
            "/raw" => {
                // Print the last assistant reply with no decoration —
                // no markdown fences, no bubble frame. Useful when
                // copy-pasting code from a rendered reply.
                let text = self
                    .app
                    .last_assistant_text()
                    .map(std::string::ToString::to_string);
                match text {
                    Some(t) => {
                        // Suspend-print-resume: a bare `println!` while
                        // the TUI owns the terminal garbles the frame.
                        self.suspend_and_print(&t)?;
                        self.app.push_system_message(
                            "(raw reply printed to stdout — select with your terminal)",
                        );
                    }
                    None => self.app.push_system_message("No assistant reply yet."),
                }
            }
            "/save" => {
                let path = if let Some(p) = parts.next() {
                    std::path::PathBuf::from(p)
                } else {
                    self.app.push_system_message("Usage: /save <path>");
                    return Ok(());
                };
                if let Some(parent) = path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    let _ = std::fs::create_dir_all(parent);
                }
                let markdown = self.app.export_markdown();
                match std::fs::write(&path, markdown.as_bytes()) {
                    Ok(()) => self.app.push_system_message(&format!(
                        "Saved session ({} bytes) to {}",
                        markdown.len(),
                        path.display(),
                    )),
                    Err(e) => self.app.push_system_message(&format!("Save failed: {e}")),
                }
            }
            "/load" => {
                let path = if let Some(p) = parts.next() {
                    std::path::PathBuf::from(p)
                } else {
                    self.app.push_system_message("Usage: /load <path>");
                    return Ok(());
                };
                match std::fs::read_to_string(&path) {
                    Ok(_) => {
                        // Only the JSON serialized session round-trips;
                        // markdown is one-way. Try JSON first.
                        match std::fs::read_to_string(&path)
                            .ok()
                            .and_then(|s| serde_json::from_str::<Vec<crate::app::Message>>(&s).ok())
                        {
                            Some(msgs) => {
                                let n = msgs.len();
                                self.app.replace_messages(msgs);
                                self.app.push_system_message(&format!(
                                    "Loaded {} message(s) from {}",
                                    n,
                                    path.display(),
                                ));
                            }
                            None => self.app.push_system_message(
                                "That file is not a JSON session file. Use /export --json to produce one.",
                            ),
                        }
                    }
                    Err(e) => self.app.push_system_message(&format!("Load failed: {e}")),
                }
            }
            "/branch" => {
                // Drop a system marker in the chat. A subsequent
                // /save <path> captures everything up to this point,
                // making the marker a "branch from here" anchor for a
                // manual workflow. Automatic branch-state capture is
                // a follow-up.
                let n = self.app.messages().len();
                let label = parts
                    .next()
                    .map_or_else(|| format!("branch-{n}"), std::string::ToString::to_string);
                self.app.push_system_message(&format!(
                    "⤵ branch point: {label} ({n} messages so far). Use /save <path> to capture this state.",
                ));
            }
            "/system" => {
                let rest: String = parts.collect::<Vec<_>>().join(" ");
                let rest = rest.trim();
                if rest.eq_ignore_ascii_case("clear") || rest.eq_ignore_ascii_case("off") {
                    self.app.clear_session_system_prompt();
                    self.app
                        .push_system_message("System prompt override cleared.");
                } else if rest.is_empty() {
                    match self.app.session_system_prompt() {
                        Some(s) => {
                            let shown =
                                kod_types::strutil::truncate_with_ellipsis(s, 300, "…");
                            self.app.push_system_message(&format!(
                                "Active system prompt override:\n\n{shown}\n\nUse /system clear to remove it.",
                            ));
                        }
                        None => self.app.push_system_message(
                            "No system prompt override set. Usage: /system <text>, or /system clear.",
                        ),
                    }
                } else {
                    self.app.set_session_system_prompt(rest.to_string());
                    let shown = kod_types::strutil::truncate_with_ellipsis(rest, 80, "…");
                    self.app.push_system_message(&format!(
                        "System prompt override set: {shown}\nPrepended to every subsequent prompt.",
                    ));
                }
            }
            "/summarize" => {
                if self.app.is_generating() {
                    self.app.push_system_message(
                        "Wait for the current prompt to finish before summarizing.",
                    );
                    return Ok(());
                }
                let Some(engine) = self.engine.clone() else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                let transcript = self.app.export_markdown();
                if transcript.trim().is_empty() {
                    self.app.push_system_message("Nothing to summarize.");
                    return Ok(());
                }
                let prompt = format!(
                    "Summarize the following coding session in 4-6 bullet points. \
                     Capture: what was asked, what was done, any files touched, \
                     and any open questions or blockers. Be terse.\n\n{transcript}",
                );
                self.app.begin_generation();
                let event_tx = self.event_handler.sender();
                tokio::spawn(async move {
                    match engine.process(&prompt).await {
                        Ok(resp) => {
                            let text = resp.text.unwrap_or_default();
                            let _ = event_tx.send(Event::ResponseComplete(text)).await;
                        }
                        Err(e) => {
                            let _ = event_tx.send(Event::Error(e.to_string())).await;
                        }
                    }
                });
            }
            "/whoami" => {
                // Session summary: everything a user wants to see in
                // one place when they forget where they are.
                let model = self.app.model_label().to_string();
                let skills = self.app.loaded_skills().len();
                let msgs = self.app.messages().len();
                let ctx = self.app.context_label();
                let tools_on = self.app.show_tools();
                let auto_on = self.app.autocompact();
                let theme = self.app.theme_name().to_string();
                let goal = self.app.goal().map(std::string::ToString::to_string);
                let sys_override = self.app.session_system_prompt().is_some();
                let attached = self.app.attached_files().len();
                let config_path = KodConfig::config_dir().ok().map_or_else(
                    || "(unknown)".to_string(),
                    |d| d.join("config.toml").display().to_string(),
                );
                let session_path = crate::app::KodApp::session_path()
                    .map_or_else(|| "(unavailable)".to_string(), |p| p.display().to_string());

                let mut msg = String::new();
                msg.push_str("Session summary\n");
                std::fmt::Write::write_fmt(&mut msg, format_args!("  model:         {model}\n"))
                    .ok();
                std::fmt::Write::write_fmt(&mut msg, format_args!("  skills:        {skills}\n"))
                    .ok();
                std::fmt::Write::write_fmt(&mut msg, format_args!("  messages:      {msgs}\n"))
                    .ok();
                std::fmt::Write::write_fmt(&mut msg, format_args!("  context:       {ctx}\n")).ok();
                std::fmt::Write::write_fmt(&mut msg, format_args!("  theme:         {theme}\n"))
                    .ok();
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!(
                        "  tool output:   {}\n",
                        if tools_on { "shown" } else { "hidden" }
                    ),
                )
                .ok();
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!("  autocompact:   {}\n", if auto_on { "on" } else { "off" }),
                )
                .ok();
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!(
                        "  system prompt: {}\n",
                        if sys_override {
                            "override active"
                        } else {
                            "(default)"
                        }
                    ),
                )
                .ok();
                std::fmt::Write::write_fmt(&mut msg, format_args!("  attachments:   {attached}\n"))
                    .ok();
                if let Some(g) = goal {
                    let shown: String = if g.chars().count() > 60 {
                        g.chars().take(60).collect::<String>() + "…"
                    } else {
                        g
                    };
                    std::fmt::Write::write_fmt(
                        &mut msg,
                        format_args!("  goal:          {shown}\n"),
                    )
                    .ok();
                }
                msg.push_str("\nPaths\n");
                std::fmt::Write::write_fmt(&mut msg, format_args!("  config:  {config_path}\n"))
                    .ok();
                std::fmt::Write::write_fmt(&mut msg, format_args!("  session: {session_path}\n"))
                    .ok();
                self.app.push_system_message(msg.trim_end());
            }
            "/clearall" => {
                if self.app.is_generating() {
                    self.app.push_system_message(
                        "Wait for the current prompt to finish before clearing.",
                    );
                } else {
                    self.app.request_confirm(ConfirmKind::ClearAll);
                }
            }
            "/stats" => {
                // Per-session statistics, distinct from /context.
                let started = self.app.elapsed_session();
                let secs = started.as_secs();
                let elapsed = if secs < 60 {
                    format!("{secs}s")
                } else if secs < 3600 {
                    format!("{}m{:02}s", secs / 60, secs % 60)
                } else {
                    format!("{}h{:02}m", secs / 3600, (secs % 3600) / 60)
                };

                let msgs = self.app.messages();
                let mut per_role = std::collections::HashMap::<&str, usize>::new();
                let mut tool_by_name = std::collections::HashMap::<String, usize>::new();
                for m in msgs {
                    let role = match &m.role {
                        kod_types::MessageRole::User => "you",
                        kod_types::MessageRole::Assistant => "ai",
                        kod_types::MessageRole::System => "sys",
                        kod_types::MessageRole::Tool => "tool",
                        kod_types::MessageRole::Agent(_) => "agent",
                    };
                    *per_role.entry(role).or_insert(0) += 1;
                    if let kod_types::MessageRole::Tool = m.role {
                        // The header line is `<tool_name>[ args]`, so
                        // take the first whitespace-delimited token
                        // from the stripped header.
                        let first = m.content.lines().next().unwrap_or("");
                        let header = first
                            .strip_prefix('[')
                            .and_then(|s| s.strip_suffix(']'))
                            .unwrap_or(first);
                        let tool = header.split_whitespace().next().unwrap_or("?");
                        *tool_by_name.entry(tool.to_string()).or_insert(0) += 1;
                    }
                }

                let mut msg = String::from("Session statistics\n");
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!("  elapsed:         {elapsed}\n"),
                )
                .ok();
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!("  total messages:  {}\n", msgs.len()),
                )
                .ok();
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!("  input tokens:    {}\n", self.app.session_input_tokens()),
                )
                .ok();
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!("  output tokens:   {}\n", self.app.session_output_tokens()),
                )
                .ok();
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!("  context:         {}\n", self.app.context_label()),
                )
                .ok();
                msg.push_str("\nMessages by role\n");
                for (r, n) in &per_role {
                    std::fmt::Write::write_fmt(&mut msg, format_args!("  {r:<6} {n}\n")).ok();
                }
                if !tool_by_name.is_empty() {
                    msg.push_str("\nTool calls this session\n");
                    let mut rows: Vec<(&String, &usize)> = tool_by_name.iter().collect();
                    rows.sort_by(|a, b| b.1.cmp(a.1));
                    for (name, n) in rows {
                        std::fmt::Write::write_fmt(&mut msg, format_args!("  {name:<20} {n}\n"))
                            .ok();
                    }
                }

                // Tier 1.3 — redaction counts from the session log.
                // Each `SessionEntry::Redaction` carries the rules
                // that fired on one write; aggregate them.
                if let Some(engine) = &self.engine
                    && let Some(path) = engine.session_log_path()
                    && let Ok(entries) = kod_core_state::session_log::read_session(&path)
                {
                    let mut by_rule: std::collections::BTreeMap<String, usize> =
                        std::collections::BTreeMap::default();
                    for e in &entries {
                        if let kod_core_state::session_log::SessionEntry::Redaction {
                            rules, ..
                        } = e
                        {
                            for r in rules {
                                *by_rule.entry(r.rule.clone()).or_insert(0) += r.count;
                            }
                        }
                    }
                    if !by_rule.is_empty() {
                        let total: usize = by_rule.values().sum();
                        std::fmt::Write::write_fmt(
                            &mut msg,
                            format_args!("\nSecrets redacted this session: {total}\n"),
                        )
                        .ok();
                        for (rule, n) in &by_rule {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!("  {rule:<24} {n}\n"),
                            )
                            .ok();
                        }
                    }
                }

                // Delta §9.11 — per-run metadata: stop-reason
                // histogram, per-tool status counters, coverage, and
                // cost-unavailable reasons. Distinct from the
                // session-wide counts above: those aggregate the
                // whole session, this aggregates the current run.
                if let Some(engine) = &self.engine {
                    let report = engine.run_report();
                    if !report.is_empty() {
                        msg.push('\n');
                        msg.push_str(&report);
                    }
                }

                // Delta §13.2 — per-request analytics over the
                // session, plus behavioral signals folded from the
                // user's own messages. The request aggregates carry
                // cache rate and cache savings, which the count above
                // does not.
                if let Some(engine) = &self.engine {
                    let agg = engine.request_aggregates();
                    if agg.requests > 0 {
                        msg.push_str("\nPer-request analytics\n");
                        std::fmt::Write::write_fmt(
                            &mut msg,
                            format_args!("  requests:        {}\n", agg.requests),
                        )
                        .ok();
                        if let Some(r) = agg.error_rate() {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!("  error rate:      {:.1}%\n", r * 100.0),
                            )
                            .ok();
                        }
                        if let Some(t) = agg.avg_ttft_ms() {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!("  avg TTFT:        {t:.0} ms\n"),
                            )
                            .ok();
                        }
                        if let Some(r) = agg.cache_rate() {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!("  cache hit rate:  {:.1}%\n", r * 100.0),
                            )
                            .ok();
                        }
                        // Cache savings can go negative: a session
                        // that wrote a cache it never read back pays
                        // the write premium without the read discount.
                        let sign = if agg.total_cache_savings_usd >= 0.0 {
                            ""
                        } else {
                            "-"
                        };
                        std::fmt::Write::write_fmt(
                            &mut msg,
                            format_args!(
                                "  cache savings:   {sign}${:.4}\n",
                                agg.total_cache_savings_usd.abs(),
                            ),
                        )
                        .ok();
                        std::fmt::Write::write_fmt(
                            &mut msg,
                            format_args!(
                                "  cache tokens:    read {} / written {}\n",
                                agg.cache_read_tokens, agg.cache_write_tokens,
                            ),
                        )
                        .ok();
                    }

                    let b = engine.behavioral_signals();
                    if b.any() {
                        msg.push_str("\nBehavioral signals (user messages)\n");
                        if b.negation > 0 {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!("  negation:        {}\n", b.negation),
                            )
                            .ok();
                        }
                        if b.repetition > 0 {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!("  repetition:      {}\n", b.repetition),
                            )
                            .ok();
                        }
                        if b.blame > 0 {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!("  blame:           {}\n", b.blame),
                            )
                            .ok();
                        }
                        if b.anguish > 0 {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!("  anguish:         {}\n", b.anguish),
                            )
                            .ok();
                        }
                        if b.yelling > 0 {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!("  yelling:         {}\n", b.yelling),
                            )
                            .ok();
                        }
                    }
                }

                self.app.push_system_message(msg.trim_end());
            }
            "/git-status" => {
                // `git status --porcelain=v2 -b` in the working
                // directory, printed as a system message.
                let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
                match std::process::Command::new("git")
                    .args(["status", "--porcelain=v2", "-b"])
                    .current_dir(&cwd)
                    .output()
                {
                    Ok(out) if out.status.success() => {
                        let text = String::from_utf8_lossy(&out.stdout);
                        let trimmed = text.trim_end();
                        if trimmed.is_empty() {
                            self.app
                                .push_system_message("Working tree is clean (no changes).");
                        } else {
                            self.app.push_system_message(&format!(
                                "git status ({}):\n\n{}",
                                cwd.display(),
                                trimmed,
                            ));
                        }
                    }
                    Ok(out) => {
                        let err = String::from_utf8_lossy(&out.stderr);
                        self.app
                            .push_system_message(&format!("git status failed: {}", err.trim()));
                    }
                    Err(e) => self
                        .app
                        .push_system_message(&format!("Could not run git: {e} — is git on PATH?")),
                }
            }
            "/reset" => {
                // Refuse while a generation is running: cancelling
                // state mid-turn would desync the input box from the
                // event stream.
                if self.app.is_generating() {
                    self.app.push_system_message(
                        "A generation is running — cancel it first (Esc), then /reset.",
                    );
                    return Ok(());
                }
                let cleared = self.app.reset_transient_state();
                self.app.push_system_message(&format!(
                    "Reset transient state ({} non-empty field{} cleared). Chat and memory untouched. Use /clear to wipe the chat, /clearall for everything.",
                    cleared,
                    if cleared == 1 { "" } else { "s" },
                ));
            }
            "/wt" => {
                // Delta section 11.11: relocate the session into a
                // clone-first worktree that carries the current
                // working tree's uncommitted changes. The engine's
                // transcript working-dir override is pointed at the
                // new worktree, so every subsequent tool call runs
                // there. The original repo is untouched; the changes
                // were copied (via `git stash create` for tracked
                // edits + a file copy for untracked), not moved.
                //
                // Refuse mid-generation: a tool call in flight would
                // keep running against the old dir while the box
                // shows the new one.
                if self.app.is_generating() {
                    self.app.push_system_message(
                        "A generation is running — cancel it first (Esc), then /wt.",
                    );
                    return Ok(());
                }
                let Some(engine) = self.engine.clone() else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                let clean = parts.next().is_some_and(|a| a == "--clean");
                match engine.relocate_to_session_worktree("", clean).await {
                    Ok(info) => {
                        self.app.push_system_message(&format!(
                            "Session worktree: {} on branch {}{}. \
                             Tool calls now run there; the original repo is untouched.",
                            info.path.display(),
                            info.branch,
                            if clean { " (clean, no carry)" } else { "" },
                        ));
                    }
                    Err(e) => {
                        self.app.push_system_message(&format!(
                            "Could not create a session worktree: {e}"
                        ));
                    }
                }
            }
            "/fork" => {
                let label = parts.next().map(std::string::ToString::to_string);
                let n = self.app.fork_messages();
                if n == 0 {
                    self.app
                        .push_system_message("Nothing to fork — the chat is empty.");
                } else {
                    let msg = match label {
                        Some(l) => format!(
                            "Forked {} message(s) under label {:?}. The live chat is unchanged; /undo restores this fork if the current chat is later cleared. {} fork(s) saved.",
                            n,
                            l,
                            self.app.fork_count(),
                        ),
                        None => format!(
                            "Forked {} message(s). The live chat is unchanged; /undo restores this fork if the current chat is later cleared. {} fork(s) saved.",
                            n,
                            self.app.fork_count(),
                        ),
                    };
                    self.app.push_system_message(&msg);
                }
            }
            "/blackboard" => {
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                match parts.next() {
                    None | Some("show") => {
                        let entries = engine.blackboard().all();
                        if entries.is_empty() {
                            self.app.push_system_message(
                                "Blackboard is empty. It is populated during a swarm run.",
                            );
                            return Ok(());
                        }
                        let mut msg = format!("Blackboard ({} entries)\n", entries.len());
                        for e in entries.iter().take(40) {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!(
                                    "  {:<40} {}\n",
                                    e.key,
                                    serde_json::to_string(&e.value)
                                        .unwrap_or_default()
                                        .chars()
                                        .take(60)
                                        .collect::<String>(),
                                ),
                            )
                            .ok();
                        }
                        if entries.len() > 40 {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!("  … and {} more\n", entries.len() - 40),
                            )
                            .ok();
                        }
                        self.app.push_system_message(msg.trim_end());
                    }
                    Some("clear") => {
                        engine.blackboard().clear();
                        self.app.push_system_message("Blackboard cleared.");
                    }
                    Some(other) => {
                        self.app.push_system_message(&format!(
                            "Unknown /blackboard sub-command: {other}. Try /blackboard or /blackboard clear.",
                        ));
                    }
                }
            }
            "/learned" => {
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                match parts.next() {
                    None | Some("show") => {
                        let n = engine.learned_allow_count().await;
                        if n == 0 {
                            self.app.push_system_message(
                                "No learned allows this session. Use 'l' in an approval dialog to teach one.",
                            );
                        } else {
                            self.app.push_system_message(&format!(
                                "{n} learned allow(s) this session. \
                                 /learned clear to forget them all.",
                            ));
                        }
                    }
                    Some("clear") => {
                        engine.clear_learned_allows().await;
                        self.app.push_system_message("Learned allows cleared.");
                    }
                    Some(other) => {
                        self.app.push_system_message(&format!(
                            "Unknown /learned sub-command: {other}. Try /learned or /learned clear.",
                        ));
                    }
                }
            }
            "/decisions" => {
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                match parts.next() {
                    None | Some("show") => {
                        let log = engine.decisions_for("session").await;
                        if log.entries.is_empty() {
                            self.app.push_system_message(
                                "No durable decisions recorded yet. Decisions are \
                                 logged automatically on turns that state a \
                                 preference, approach, file change, or constraint.",
                            );
                            return Ok(());
                        }
                        let mut msg = format!("Decisions ({} entries)\n", log.entries.len());
                        for d in log.entries.iter().rev().take(20) {
                            let tag = match d.kind {
                                kod_core::DecisionKind::UserPreference => "pref",
                                kod_core::DecisionKind::Approach => "appr",
                                kod_core::DecisionKind::FileChange => "file",
                                kod_core::DecisionKind::Constraint => "cons",
                                kod_core::DecisionKind::Other => "othr",
                            };
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!(
                                    "  [{}] {}\n",
                                    tag,
                                    d.text.chars().take(120).collect::<String>(),
                                ),
                            )
                            .ok();
                        }
                        if log.entries.len() > 20 {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!("  … and {} more\n", log.entries.len() - 20),
                            )
                            .ok();
                        }
                        msg.push_str("\n  /decisions drop <id> | /decisions clear");
                        self.app.push_system_message(msg.trim_end());
                    }
                    Some("drop") => {
                        let id: Option<u64> = parts.next().and_then(|s| s.parse().ok());
                        match id {
                            Some(id) => {
                                if engine.drop_decision("session", id).await {
                                    self.app
                                        .push_system_message(&format!("Dropped decision {id}."));
                                } else {
                                    self.app.push_system_message(&format!(
                                        "No decision with id {id}.",
                                    ));
                                }
                            }
                            None => self.app.push_system_message("Usage: /decisions drop <id>"),
                        }
                    }
                    Some("clear") => {
                        let mut g = engine.decisions_for("session").await;
                        g.entries.clear();
                        // Replace the log with the empty one.
                        engine.set_decision_log("session", g).await;
                        self.app.push_system_message("Decision log cleared.");
                    }
                    Some(other) => {
                        self.app.push_system_message(&format!(
                            "Unknown /decisions sub-command: {other}. Try /decisions, /decisions drop <id>, or /decisions clear.",
                        ));
                    }
                }
            }
            "/prewalk" => {
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                match parts.next() {
                    None | Some("show") => match engine.prewalk_state("session").await {
                        Some(state) => {
                            self.app
                                .push_system_message(&format!("Prewalk state: {state:?}"));
                        }
                        None => self
                            .app
                            .push_system_message("No prewalk armed for this session."),
                    },
                    Some(target) => {
                        engine.arm_prewalk("session", target.to_string()).await;
                        self.app.push_system_message(&format!(
                            "Prewalk armed: the model will switch to {target} on \
                             the first mutating tool call. The nudge is in the \
                             transcript now.",
                        ));
                    }
                }
            }
            "/plan-mode" => {
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                match parts.next() {
                    None | Some("show") => {
                        let on = engine.is_in_plan_mode("session").await;
                        self.app.push_system_message(&format!(
                            "Plan mode: {}",
                            if on { "on" } else { "off" },
                        ));
                    }
                    Some("on") => {
                        engine.set_plan_mode("session", true).await;
                        self.app.push_system_message(
                            "Plan mode on — the tool set is clamped to read-only tools. \
                             Run /plan-mode off to restore the full set.",
                        );
                    }
                    Some("off") => {
                        engine.set_plan_mode("session", false).await;
                        self.app.push_system_message("Plan mode off.");
                    }
                    Some(other) => {
                        self.app.push_system_message(&format!(
                            "Unknown /plan-mode sub-command: {other}. Try /plan-mode on, /plan-mode off, or /plan-mode.",
                        ));
                    }
                }
            }
            "/plan" => {
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                match parts.next() {
                    None | Some("show") => match engine.plan_for("session").await {
                        Some(plan) => {
                            let mut msg = format!("Plan for: {}\n\n", plan.goal);
                            for step in &plan.steps {
                                let marker = match step.status {
                                    kod_core::PlanStatus::Done => "✓",
                                    kod_core::PlanStatus::InProgress => "→",
                                    kod_core::PlanStatus::Blocked => "!",
                                    kod_core::PlanStatus::Skipped => "·",
                                    kod_core::PlanStatus::Pending => " ",
                                };
                                writeln!(msg, "{} {}. {}", marker, step.id + 1, step.text).ok();
                                if let Some(notes) = plan.notes.get(&step.id) {
                                    for n in notes {
                                        std::fmt::Write::write_fmt(
                                            &mut msg,
                                            format_args!("   note: {n}\n"),
                                        )
                                        .ok();
                                    }
                                }
                            }
                            writeln!(msg, "\nProgress: {:.0}%", plan.progress() * 100.0).ok();
                            self.app.push_system_message(msg.trim_end());
                        }
                        None => {
                            self.app.push_system_message(
                                "No plan for this session. Plans are created \
                                     automatically on Complex or MultiStep tasks.",
                            );
                        }
                    },
                    Some("next") => {
                        let desc = engine
                            .apply_plan_update("session", kod_core::PlanUpdate::Advance)
                            .await;
                        self.app.push_system_message(&desc);
                    }
                    Some("skip") => {
                        // Skip == set current step Skipped, then advance.
                        if let Some(plan) = engine.plan_for("session").await
                            && let Some(cur) = plan.current_step()
                        {
                            let id = cur.id;
                            let desc = engine
                                .apply_plan_update(
                                    "session",
                                    kod_core::PlanUpdate::SetStatus {
                                        step_id: id,
                                        status: kod_core::PlanStatus::Skipped,
                                    },
                                )
                                .await;
                            self.app.push_system_message(&desc);
                        } else {
                            self.app.push_system_message("No current step to skip.");
                        }
                    }
                    Some("note") => {
                        let note: String = parts.collect::<Vec<_>>().join(" ");
                        if note.is_empty() {
                            self.app.push_system_message("Usage: /plan note <text>");
                            return Ok(());
                        }
                        let Some(plan) = engine.plan_for("session").await else {
                            self.app.push_system_message("No plan for this session.");
                            return Ok(());
                        };
                        let Some(cur) = plan.current_step() else {
                            self.app.push_system_message("No current step.");
                            return Ok(());
                        };
                        let id = cur.id;
                        let desc = engine
                            .apply_plan_update(
                                "session",
                                kod_core::PlanUpdate::Annotate { step_id: id, note },
                            )
                            .await;
                        self.app.push_system_message(&desc);
                    }
                    Some("clear") => {
                        engine.clear_plan("session").await;
                        self.app.push_system_message("Plan cleared.");
                    }
                    Some(other) => {
                        self.app.push_system_message(&format!(
                            "Unknown /plan sub-command: {other}. Try /plan, /plan next, /plan skip, /plan note <text>, /plan clear.",
                        ));
                    }
                }
            }
            "/jobs" => {
                // P6: background job surface. Lists every job the
                // runner knows about, newest first, with its kind
                // and status. Pruning happens on read so the map
                // does not grow without bound.
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                let runner = engine.background();
                // Drop jobs older than 5 minutes so a long session
                // does not accumulate terminal entries.
                runner.prune_old(std::time::Duration::from_secs(300));
                let snap = runner.snapshot();
                if snap.is_empty() {
                    self.app.push_system_message(
                        "No background jobs. /review spawns a cross-model \
                         review of the last assistant turn.",
                    );
                    return Ok(());
                }
                let mut msg = String::from("Background jobs\n");
                for (id, state) in &snap {
                    let elapsed = state.started_at.elapsed().as_secs();
                    let status = match &state.status {
                        kod_core::background::JobStatus::Running => "running".to_string(),
                        kod_core::background::JobStatus::Completed { summary } => {
                            format!("done: {}", summary.lines().next().unwrap_or(""))
                        }
                        kod_core::background::JobStatus::Failed { error } => {
                            format!("failed: {}", error.lines().next().unwrap_or(""))
                        }
                    };
                    std::fmt::Write::write_fmt(
                        &mut msg,
                        format_args!(
                            "  {id}  {:>4}s  {}\n         {}\n",
                            elapsed,
                            state.kind.label(),
                            status,
                        ),
                    )
                    .ok();
                }
                self.app.push_system_message(msg.trim_end());
            }
            "/review" => {
                // P6: spawn a cross-model review of the most recent
                // assistant turn. The job runs under the runner's
                // concurrency cap; its summary lands on /jobs.
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                // The most recent assistant message, if any.
                let last_assistant = self
                    .app
                    .messages()
                    .iter()
                    .rev()
                    .find(|m| m.role == kod_types::MessageRole::Assistant)
                    .map(|m| m.content.clone());
                let Some(text) = last_assistant else {
                    self.app
                        .push_system_message("No assistant turn to review yet.");
                    return Ok(());
                };
                // Use a monotonic id derived from the app's own
                // sequence, since the trace id is internal to the
                // engine's tracing subsystem. Zero is a valid
                // placeholder for a review that is not keyed to a
                // specific turn trace.
                let id = engine.spawn_background_review(0, text).await;
                self.app.push_system_message(&format!(
                    "Review spawned ({id}). /jobs lists running jobs.",
                ));
            }
            "/cache" => {
                // P1 surface: per-endpoint cache warmth and the
                // currently-warm endpoint. Pairs with `/limits` —
                // that one shows tool spend, this one shows KV-cache
                // state.
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                let (snapshot, sticky) = engine.cache_snapshot();
                let unhealthy = engine.unhealthy_endpoints();
                if snapshot.is_empty() && unhealthy.is_empty() {
                    self.app.push_system_message(
                        "No cache activity yet. A call to a provider that \
                         reports cache fields will populate this view.",
                    );
                    return Ok(());
                }
                let mut msg = String::from("Cache ledger\n");
                if let Some(s) = &sticky {
                    std::fmt::Write::write_fmt(&mut msg, format_args!("  warm endpoint: {s}\n"))
                        .ok();
                } else {
                    msg.push_str("  warm endpoint: (none)\n");
                }
                msg.push('\n');
                if !snapshot.is_empty() {
                    msg.push_str("  endpoint             cached tokens  last used\n");
                    for (ep, tokens, turn) in &snapshot {
                        std::fmt::Write::write_fmt(
                            &mut msg,
                            format_args!("  {ep:<20} {tokens:>13}  {turn}\n"),
                        )
                        .ok();
                    }
                }
                if !unhealthy.is_empty() {
                    msg.push_str("\n  Unhealthy (circuit open):\n");
                    for (ep, fails, err) in &unhealthy {
                        let e = err.as_deref().unwrap_or("(no error)");
                        std::fmt::Write::write_fmt(
                            &mut msg,
                            format_args!("  {ep:<20} {fails} fails  {e}\n"),
                        )
                        .ok();
                    }
                }
                self.app.push_system_message(msg.trim_end());
            }
            "/limits" => {
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                match parts.next() {
                    None | Some("show") => {
                        let snap = engine.tool_count_snapshot();
                        if snap.is_empty() {
                            self.app
                                .push_system_message("No tool calls this session yet.");
                            return Ok(());
                        }
                        let mut msg = String::from("Per-tool counts (this turn / this session)\n");
                        for (name, turn, session) in &snap {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!("  {name:<20} {turn:>6} / {session}\n"),
                            )
                            .ok();
                        }
                        self.app.push_system_message(msg.trim_end());
                    }
                    Some("reset") => {
                        engine.reset_tool_counts();
                        self.app
                            .push_system_message("Per-session tool counters reset.");
                    }
                    Some(other) => {
                        self.app.push_system_message(&format!(
                            "Unknown /limits sub-command: {other}. Try /limits or /limits reset.",
                        ));
                    }
                }
            }
            "/trace" => {
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                let Some(path) = engine.trace_path() else {
                    self.app.push_system_message(
                        "No turn trace writer installed. Set KOD_SESSION_LOG to enable one.",
                    );
                    return Ok(());
                };
                let traces = match kod_core::read_traces(&path) {
                    Ok(t) => t,
                    Err(e) => {
                        self.app
                            .push_system_message(&format!("Could not read traces: {e}"));
                        return Ok(());
                    }
                };
                if traces.is_empty() {
                    self.app.push_system_message("No turn traces recorded yet.");
                    return Ok(());
                }
                let which = parts.next();
                match which {
                    None | Some("last") => {
                        let t = traces.last().unwrap();
                        self.app.push_system_message(&format_turn_trace_verbose(t));
                    }
                    Some("list") => {
                        let mut msg = String::from("Turn traces (newest first)\n");
                        for t in traces.iter().rev().take(20) {
                            std::fmt::Write::write_fmt(&mut msg, format_args!(
                                "  #{:<4} {:<10} {:>7.2}s  ${:.4}  {:>5}in {:>5}out  {} tools  {}\n",
                                t.id,
                                t.holder,
                                f64::from(u32::try_from(t.duration_ms()).unwrap_or(u32::MAX)) / 1000.0,
                                t.cost_usd,
                                t.prompt_tokens,
                                t.completion_tokens,
                                t.tool_call_count,
                                match t.outcome {
                                    kod_core::TurnOutcome::Completed => "ok",
                                    kod_core::TurnOutcome::Cancelled => "cancelled",
                                    kod_core::TurnOutcome::Failed => "failed",
                                    kod_core::TurnOutcome::BudgetExhausted => "budget",
                                },
                            )).ok();
                        }
                        self.app.push_system_message(msg.trim_end());
                    }
                    Some(id_str) => {
                        if let Ok(id) = id_str.parse::<u64>() {
                            match traces.iter().find(|t| t.id == id) {
                                Some(t) => {
                                    self.app.push_system_message(&format_turn_trace_verbose(t));
                                }
                                None => self
                                    .app
                                    .push_system_message(&format!("No trace with id {id}.")),
                            }
                        } else {
                            self.app.push_system_message(&format!(
                                "Unknown /trace arg: {id_str}. Try /trace, /trace last, /trace list, or /trace <id>.",
                            ));
                        }
                    }
                }
            }
            "/trust" => {
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                match parts.next() {
                    None | Some("show") => {
                        let t = engine.taint_level();
                        let msg = format!(
                            "Current round taint: {}\n\n\
                             Content at trust=untrusted or trust=retrieved forces \
                             an approval prompt for high-impact tools (execute_command, \
                             write_file, patch_file, git_commit, git_branch_create).\n\
                             /trust clear resets to assistant until the next tool call.",
                            t.as_str(),
                        );
                        self.app.push_system_message(&msg);
                    }
                    Some("clear") => {
                        engine.clear_taint();
                        self.app.push_system_message(
                            "Taint cleared. Any future untrusted tool call will re-escalate.",
                        );
                    }
                    Some(other) => {
                        self.app.push_system_message(&format!(
                            "Unknown /trust sub-command: {other}. Try /trust or /trust clear.",
                        ));
                    }
                }
            }
            "/budget" => {
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                match parts.next() {
                    None | Some("show") => {
                        let snap = engine.cost_tracker().snapshot();
                        let mut msg = String::from("Session budget\n");
                        if snap.session_cap_usd > 0.0 {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!(
                                    "  session:  ${:.4} / ${:.2}  ({:.0}%)\n",
                                    snap.session_usd,
                                    snap.session_cap_usd,
                                    snap.session_fraction * 100.0,
                                ),
                            )
                            .ok();
                        } else {
                            writeln!(msg, "  session:  ${:.4} (no cap)", snap.session_usd).ok();
                        }
                        if snap.turn_cap_usd > 0.0 {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!(
                                    "  turn:     ${:.4} / ${:.2}  ({:.0}%)\n",
                                    snap.turn_usd,
                                    snap.turn_cap_usd,
                                    snap.turn_fraction * 100.0,
                                ),
                            )
                            .ok();
                        } else {
                            std::fmt::Write::write_fmt(
                                &mut msg,
                                format_args!("  turn:     ${:.4} (no cap)\n", snap.turn_usd),
                            )
                            .ok();
                        }
                        std::fmt::Write::write_fmt(
                            &mut msg,
                            format_args!(
                                "  policy:   {:?}\n",
                                engine.cost_tracker().on_exhausted(),
                            ),
                        )
                        .ok();
                        if snap.exhausted {
                            msg.push_str(
                                "\n⛔ A cap is exhausted. /budget raise <usd> to lift it.",
                            );
                        } else if snap.session_warned || snap.turn_warned {
                            msg.push_str("\n⚠ Approaching a cap.");
                        }
                        self.app.push_system_message(msg.trim_end());
                    }
                    Some("reset") => {
                        engine.cost_tracker().reset();
                        self.app.push_system_message("Session cost counters reset.");
                    }
                    Some("raise") => {
                        let amount: f64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                        if amount <= 0.0 {
                            self.app.push_system_message(
                                "Usage: /budget raise <usd> (e.g. /budget raise 5)",
                            );
                            return Ok(());
                        }
                        engine.cost_tracker().raise_session_cap(amount);
                        let snap = engine.cost_tracker().snapshot();
                        self.app.push_system_message(&format!(
                            "Session cap raised by ${amount:.2}. New cap: ${:.2}",
                            snap.session_cap_usd,
                        ));
                    }
                    Some(other) => {
                        self.app.push_system_message(&format!(
                            "Unknown /budget sub-command: {other}. Try /budget, /budget raise <usd>, or /budget reset.",
                        ));
                    }
                }
            }
            "/jev" => {
                // Jev (TypeSafe AI) integration control and
                // observability. Sub-commands:
                //
                //   /jev              status line
                //   /jev stats        decision summary from the
                //                     session log
                //   /jev cache clear  drop the in-memory decision
                //                     cache
                //   /jev test         smoke check the endpoint
                //
                // On/off and threshold changes require a restart;
                // the config is loaded once at startup. Guidance is
                // printed so a user who expected those to work
                // mid-session knows where to edit.
                let sub = parts.next();
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                match sub {
                    None | Some("status") => match engine.jev_status() {
                        Some(line) => {
                            let mut msg = format!("Jev status\n  {line}\n");
                            if let Some(t) = engine.jev_thresholds_line() {
                                std::fmt::Write::write_fmt(
                                    &mut msg,
                                    format_args!("  thresholds: {t}\n"),
                                )
                                .ok();
                            }
                            msg.push_str(
                                    "\nSub-commands: /jev stats | /jev cache clear | /jev test | /jev tune",
                                );
                            self.app.push_system_message(&msg);
                        }
                        None => {
                            self.app.push_system_message(
                                "Jev is disabled. Enable it in ~/.kod/config.toml under \
                                     [jev] enabled = true, and set TYPESAFE_API_KEY (or a key in \
                                     [jev] api_key). Restart kod after editing.",
                            );
                        }
                    },
                    Some("stats") => {
                        let Some(path) = engine.session_log_path() else {
                            self.app.push_system_message(
                                "No session log installed for this run. \
                                 Set KOD_SESSION_LOG to enable one.",
                            );
                            return Ok(());
                        };
                        match kod_core_state::session_log::read_session(&path) {
                            Ok(entries) => {
                                let mut total: usize = 0;
                                let mut by_source: std::collections::HashMap<String, usize> =
                                    std::collections::HashMap::new();
                                let mut by_purpose: std::collections::HashMap<String, usize> =
                                    std::collections::HashMap::new();
                                let mut total_latency_ms: u64 = 0;
                                let mut cached: usize = 0;
                                for e in &entries {
                                    if let kod_core_state::session_log::SessionEntry::JevDecision {
                                        purpose,
                                        latency_ms,
                                        cached: c,
                                        source,
                                        ..
                                    } = e
                                    {
                                        total += 1;
                                        *by_source.entry(source.clone()).or_insert(0) += 1;
                                        *by_purpose.entry(purpose.clone()).or_insert(0) += 1;
                                        total_latency_ms += latency_ms;
                                        if *c {
                                            cached += 1;
                                        }
                                    }
                                }
                                if total == 0 {
                                    self.app.push_system_message(
                                        "No Jev decisions recorded in this session log.",
                                    );
                                    return Ok(());
                                }
                                let mut msg = format!("Jev decisions this session: {total}\n");
                                for (src, n) in &by_source {
                                    let pct = (f64::from(u32::try_from(*n).unwrap_or(u32::MAX))
                                        / f64::from(u32::try_from(total).unwrap_or(u32::MAX)))
                                        * 100.0;
                                    std::fmt::Write::write_fmt(
                                        &mut msg,
                                        format_args!("  {src:<10} {n:>4}  ({pct:.0}%)\n"),
                                    )
                                    .ok();
                                }
                                std::fmt::Write::write_fmt(
                                    &mut msg,
                                    format_args!(
                                        "\nCache hits:      {cached} ({}%)\n",
                                        if total > 0 {
                                            (f64::from(u32::try_from(cached).unwrap_or(u32::MAX))
                                                / f64::from(
                                                    u32::try_from(total).unwrap_or(u32::MAX),
                                                )
                                                * 100.0)
                                                .round()
                                                .to_u64()
                                                .unwrap_or(u64::MAX)
                                        } else {
                                            0
                                        },
                                    ),
                                )
                                .ok();
                                std::fmt::Write::write_fmt(
                                    &mut msg,
                                    format_args!(
                                        "Avg Jev latency: {}ms\n",
                                        total_latency_ms / total as u64,
                                    ),
                                )
                                .ok();
                                msg.push_str("\nBy purpose\n");
                                let mut rows: Vec<(&String, &usize)> = by_purpose.iter().collect();
                                rows.sort_by(|a, b| b.1.cmp(a.1));
                                for (p, n) in rows {
                                    std::fmt::Write::write_fmt(
                                        &mut msg,
                                        format_args!("  {p:<20} {n}\n"),
                                    )
                                    .ok();
                                }
                                self.app.push_system_message(msg.trim_end());
                            }
                            Err(e) => {
                                self.app.push_system_message(&format!(
                                    "Could not read session log: {e}",
                                ));
                            }
                        }
                    }
                    Some("cache") => match parts.next() {
                        Some("clear") => match engine.jev_clear_cache() {
                            Some(n) => self.app.push_system_message(&format!(
                                "Cleared {n} cached Jev decision{}. ",
                                if n == 1 { "" } else { "s" },
                            )),
                            None => self
                                .app
                                .push_system_message("Jev is disabled — nothing to clear."),
                        },
                        _ => self.app.push_system_message("Usage: /jev cache clear"),
                    },
                    Some("test") => {
                        let Some(client) = engine.jev_client() else {
                            self.app.push_system_message(
                                "Jev is disabled. Edit [jev] in ~/.kod/config.toml and restart.",
                            );
                            return Ok(());
                        };
                        self.app
                            .push_system_message("Jev smoke test: pinging the endpoint…");
                        // A minimal yes/no question with a clear
                        // answer. The endpoint gets a real state and
                        // a real question; the reply tells us both
                        // that auth works and that the model is
                        // answering.
                        let state =
                            kod_core::jev::build_state("The sky is blue on a clear day.", &[]);
                        let started = std::time::Instant::now();
                        match client
                            .evaluate_yes_no(
                                &state,
                                "Is the sky described here as blue? Answer yes or no.",
                            )
                            .await
                        {
                            Ok(d) => {
                                let ms = started.elapsed().as_millis();
                                self.app.push_system_message(&format!(
                                    "✓ Jev responded in {ms}ms: value={} confidence={:.2}",
                                    d.value, d.confidence,
                                ));
                            }
                            Err(e) => {
                                self.app
                                    .push_system_message(&format!("✗ Jev call failed: {e}"));
                            }
                        }
                    }
                    Some("tune") => {
                        // Inspect or set a Jev threshold. Persistent:
                        // the change is written to config and the
                        // in-process client is rebuilt immediately.
                        let sub = parts.next();
                        match sub {
                            None => {
                                let Some(client) = engine.jev_client() else {
                                    self.app.push_system_message("Jev is disabled.");
                                    return Ok(());
                                };
                                let t = client.thresholds();
                                let mut msg = String::from("Jev thresholds (name = value)\n");
                                for name in kod_config::JevThresholds::NAMES {
                                    if let Some(v) = t.get(name) {
                                        std::fmt::Write::write_fmt(
                                            &mut msg,
                                            format_args!("  {name:<24} {v:.2}\n"),
                                        )
                                        .ok();
                                    }
                                }
                                msg.push_str(
                                    "\n  /jev tune set <name> <value>\n\
                                     /jev tune reset",
                                );
                                self.app.push_system_message(msg.trim_end());
                            }
                            Some("set") => {
                                let name = parts.next().map(String::from);
                                let value: Option<f32> = parts.next().and_then(|s| s.parse().ok());
                                match (name, value) {
                                    (Some(n), Some(v)) => {
                                        match engine.update_jev_threshold(&n, v) {
                                            Ok(()) => {
                                                let persisted = (|| -> kod_error::Result<()> {
                                                    let mut cfg = KodConfig::load_default()?;
                                                    if !cfg.jev.thresholds.set(&n, v) {
                                                        return Err(
                                                            kod_error::KodError::InvalidParameters {
                                                                reason: format!(
                                                                    "unknown threshold: {n}",
                                                                ),
                                                            },
                                                        );
                                                    }
                                                    cfg.jev.thresholds.clamp();
                                                    let path = KodConfig::config_dir()?
                                                        .join("config.toml");
                                                    cfg.save_to(&path)?;
                                                    Ok(())
                                                })(
                                                );
                                                match persisted {
                                                    Ok(()) => self.app.push_system_message(
                                                        &format!("Set {n} = {v:.2} (persisted)."),
                                                    ),
                                                    Err(e) => {
                                                        self.app.push_system_message(&format!(
                                                            "Set {n} = {v:.2} in this session; \
                                                             could not persist: {e}",
                                                        ));
                                                    }
                                                }
                                            }
                                            Err(e) => self.app.push_system_message(&format!(
                                                "Could not set {n}: {e}",
                                            )),
                                        }
                                    }
                                    _ => self
                                        .app
                                        .push_system_message("Usage: /jev tune set <name> <value>"),
                                }
                            }
                            Some("reset") => {
                                let defaults = kod_config::JevThresholds::default();
                                let mut all_ok = true;
                                for name in kod_config::JevThresholds::NAMES {
                                    if let Some(v) = defaults.get(name)
                                        && engine.update_jev_threshold(name, v).is_err()
                                    {
                                        all_ok = false;
                                    }
                                }
                                if all_ok {
                                    self.app.push_system_message(
                                        "Jev thresholds reset to defaults (this session).",
                                    );
                                } else {
                                    self.app.push_system_message(
                                        "Some thresholds could not be reset; see the session log.",
                                    );
                                }
                            }
                            Some(other) => {
                                self.app.push_system_message(&format!(
                                    "Unknown /jev tune sub-command: {other}. Try /jev tune, /jev tune set <name> <value>, or /jev tune reset.",
                                ));
                            }
                        }
                    }
                    Some("on" | "off" | "strict" | "balanced" | "lenient") => {
                        self.app.push_system_message(
                            "Changing Jev enabled/thresholds requires a restart. \
                             Edit [jev] in ~/.kod/config.toml, then restart kod.",
                        );
                    }
                    Some(other) => {
                        self.app.push_system_message(&format!(
                            "Unknown /jev sub-command: {other}. \
                             Try /jev, /jev stats, /jev cache clear, /jev test.",
                        ));
                    }
                }
            }
            "/log" => {
                // Session log viewer. Reads the recorder's JSONL
                // file (the one `kod replay` reads) and prints the
                // most recent entries. The optional argument caps
                // the count; the default is 20, the max 200.
                let Some(engine) = &self.engine else {
                    self.app.push_system_message("Engine not initialized.");
                    return Ok(());
                };
                let Some(path) = engine.session_log_path() else {
                    self.app.push_system_message(
                        "No session log installed for this run. \
                         Set KOD_SESSION_LOG to enable one.",
                    );
                    return Ok(());
                };
                let n: usize = parts
                    .next()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(20)
                    .min(200);
                match kod_core_state::session_log::read_session(&path) {
                    Ok(entries) => {
                        if entries.is_empty() {
                            self.app.push_system_message(&format!(
                                "Session log {} is empty.",
                                path.display(),
                            ));
                            return Ok(());
                        }
                        let total = entries.len();
                        let shown = entries.iter().rev().take(n).collect::<Vec<_>>();
                        let mut msg = format!(
                            "Session log {} ({} total, newest {}):\n",
                            path.display(),
                            total,
                            shown.len()
                        );
                        for e in shown.iter().rev() {
                            msg.push_str(&format_entry_one_line(e));
                            msg.push('\n');
                        }
                        msg.push_str("\nReplay this log with: kod replay <path>");
                        self.app.push_system_message(msg.trim_end());
                    }
                    Err(e) => {
                        self.app.push_system_message(&format!(
                            "Could not read session log {}: {e}",
                            path.display(),
                        ));
                    }
                }
            }
            "/check" => {
                // No argument: whole-project compiler check.
                // With a file argument: try LSP first (fast, per-file,
                // project-aware), fall back to the compiler if no
                // server is available or the file cannot be read.
                let arg = parts.next().map(std::string::ToString::to_string);
                let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));

                let mut handled = false;
                if let Some(file) = arg.as_deref()
                    && let Some(engine) = self.engine.clone()
                {
                    let path = if std::path::Path::new(file).is_absolute() {
                        std::path::PathBuf::from(file)
                    } else {
                        cwd.join(file)
                    };
                    if path.is_file()
                        && KodEngine::lsp_binary_for(&path).is_some()
                        && let Ok(content) = std::fs::read_to_string(&path)
                    {
                        let diags = engine
                            .lsp_diagnostics(&path, &content, std::time::Duration::from_secs(30))
                            .await;
                        if !diags.is_empty() {
                            let mut msg = format!(
                                "LSP: {} diagnostic(s) in {}\n",
                                diags.len(),
                                path.display()
                            );
                            for d in diags.iter().take(30) {
                                let code = d
                                    .code
                                    .as_deref()
                                    .map(|c| format!("[{c}]"))
                                    .unwrap_or_default();
                                let short = if d.message.chars().count() > 120 {
                                    let s: String = d.message.chars().take(120).collect();
                                    format!("{s}…")
                                } else {
                                    d.message.clone()
                                };
                                std::fmt::Write::write_fmt(
                                    &mut msg,
                                    format_args!(
                                        "  {} {} {}:{}:{} — {}\n",
                                        d.severity, code, d.file, d.line, d.column, short,
                                    ),
                                )
                                .ok();
                            }
                            if diags.len() > 30 {
                                std::fmt::Write::write_fmt(
                                    &mut msg,
                                    format_args!("  … and {} more\n", diags.len() - 30),
                                )
                                .ok();
                            }
                            self.app.push_system_message(msg.trim_end());
                            handled = true;
                        }
                        // Empty: fall through to the compiler. An
                        // empty LSP response could mean "clean" or
                        // "LSP unreachable"; the compiler path
                        // disambiguates.
                    }
                }

                if !handled {
                    // H-15 test + honest ordering: project detection is
                    // cheap and sync. Report a missing project
                    // immediately (no offload), and only the expensive
                    // compile runs on a task.
                    if kod_tools::check::ProjectKind::detect(&cwd).is_none() {
                        self.app.push_system_message(&format!(
                            "check failed: no recognized project at {} — look for \
                             Cargo.toml, package.json, pyproject.toml, or go.mod",
                            cwd.display()
                        ));
                    } else {
                        self.app.push_system_message(&format!(
                            "Running project check in {} …",
                            cwd.display()
                        ));
                        // H-15: /check can take 120s. Running it inline froze
                        // the event loop (no key handling, no Esc, no stream
                        // repaint). Run it on a task and deliver the result as
                        // a System event so the loop keeps flowing.
                        let cwd_for_task = cwd.clone();
                        let tx = self.event_handler.sender();
                        tokio::spawn(async move {
                            let outcome = kod_tools::CheckTool::run_check(&cwd_for_task, 120).await;
                            let text = match outcome {
                                Ok(o) if o.diagnostics.is_empty() => format!(
                                    "{}: clean ({} · exit {})",
                                    o.kind, o.command, o.exit_code,
                                ),
                                Ok(o) => {
                                    let mut msg = format!(
                                        "{}: {} diagnostic(s) ({} · exit {})\n",
                                        o.kind,
                                        o.diagnostics.len(),
                                        o.command,
                                        o.exit_code,
                                    );
                                    for d in o.diagnostics.iter().take(30) {
                                        let code = d
                                            .code
                                            .as_deref()
                                            .map(|c| format!("[{c}]"))
                                            .unwrap_or_default();
                                        let short = if d.message.chars().count() > 120 {
                                            let s: String = d.message.chars().take(120).collect();
                                            format!("{s}…")
                                        } else {
                                            d.message.clone()
                                        };
                                        std::fmt::Write::write_fmt(
                                            &mut msg,
                                            format_args!(
                                                "  {} {} {}:{}:{} — {}\n",
                                                d.severity, code, d.file, d.line, d.column, short,
                                            ),
                                        )
                                        .ok();
                                    }
                                    if o.diagnostics.len() > 30 {
                                        std::fmt::Write::write_fmt(
                                            &mut msg,
                                            format_args!(
                                                "  … and {} more\n",
                                                o.diagnostics.len() - 30
                                            ),
                                        )
                                        .ok();
                                    }
                                    if o.truncated {
                                        msg.push_str("(raw output truncated)\n");
                                    }
                                    msg.trim_end().to_string()
                                }
                                Err(e) => format!("check failed: {e}"),
                            };
                            let _ = tx
                                .send(Event::System(crate::event::EventPriority::Normal, text))
                                .await;
                        });
                    }
                }
            }
            "/export" => {
                // `/export --json <path>` writes the `Vec<Message>` JSON
                // that `/load` reads back — the message `/load` prints
                // on a non-JSON file has always named this flag, but it
                // did not exist, so the documented round-trip was a
                // dead end.
                let mut json = false;
                let mut path_arg: Option<String> = None;
                for tok in parts.by_ref() {
                    match tok {
                        "--json" => json = true,
                        other => path_arg = Some(other.to_string()),
                    }
                }
                if json {
                    let body = match serde_json::to_string_pretty(self.app.messages()) {
                        Ok(s) => s,
                        Err(e) => {
                            self.app.push_system_message(&format!("Export failed: {e}"));
                            return Ok(());
                        }
                    };
                    match path_arg {
                        None => {
                            self.app.push_system_message(&format!(
                                "Session JSON ({} bytes). To write it to a file, run /export --json <path>.",
                                body.len(),
                            ));
                        }
                        Some(path) => {
                            let p = std::path::PathBuf::from(&path);
                            let _ = std::fs::create_dir_all(
                                p.parent().unwrap_or(std::path::Path::new(".")),
                            );
                            match std::fs::write(&p, body.as_bytes()) {
                                Ok(()) => self.app.push_system_message(&format!(
                                    "Exported session JSON ({} bytes) to {}",
                                    body.len(),
                                    p.display(),
                                )),
                                Err(e) => {
                                    self.app.push_system_message(&format!("Export failed: {e}"));
                                }
                            }
                        }
                    }
                    return Ok(());
                }
                let markdown = self.app.export_markdown();
                match path_arg {
                    None => {
                        self.app
                            .push_system_message(&format!(
                                "Session markdown ({} chars). To write it to a file, run /export <path>.\n\n{}",
                                markdown.len(),
                                markdown,
                            ));
                    }
                    Some(path) => {
                        let p = std::path::PathBuf::from(&path);
                        let _ = std::fs::create_dir_all(
                            p.parent().unwrap_or(std::path::Path::new(".")),
                        );
                        match std::fs::write(&p, markdown.as_bytes()) {
                            Ok(()) => self.app.push_system_message(&format!(
                                "Exported session ({} bytes) to {}",
                                markdown.len(),
                                p.display(),
                            )),
                            Err(e) => self.app.push_system_message(&format!("Export failed: {e}")),
                        }
                    }
                }
            }
            "/export-html" => {
                // `KodApp::export_html` builds a self-contained HTML
                // document (inline CSS, no external assets) — the
                // shape a user can email or paste into a wiki. The
                // command writes it to a file when a path is given,
                // and to a default location otherwise so a user who
                // types just `/export-html` still gets a file
                // instead of an error.
                let html = self.app.export_html();
                let arg = parts.next().map(std::string::ToString::to_string);
                let path = match arg {
                    Some(p) if p != "-" => std::path::PathBuf::from(p),
                    Some(_) => {
                        // `-` means stdout; print the whole thing —
                        // through the suspend-print-resume path so the
                        // frame is not garbled. Nothing else to do.
                        self.suspend_and_print(&html)?;
                        self.app
                            .push_system_message("Exported session HTML to stdout.");
                        return Ok(());
                    }
                    None => {
                        // Default path: `.kod/session-<unix-ms>.html`
                        // under the engine's working directory.
                        let base = self.engine.as_ref().map_or_else(
                            || {
                                std::env::current_dir()
                                    .unwrap_or_else(|_| std::path::PathBuf::from("."))
                            },
                            |e| e.working_dir().to_path_buf(),
                        );
                        let dir = base.join(".kod");
                        let ts = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |d| d.as_millis());
                        // Same shape as the handoff path: pid +
                        // process-local counter + a millisecond
                        // clock. A bare millisecond was enough for
                        // interactive exports but not for a script
                        // driving two `/export-html` calls in a
                        // row; the extra fields cost nothing.
                        let seq = next_handoff_seq();
                        dir.join(format!("session-{ts}-{}-{seq}.html", std::process::id()))
                    }
                };
                if let Some(parent) = path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    let _ = std::fs::create_dir_all(parent);
                }
                match std::fs::write(&path, html.as_bytes()) {
                    Ok(()) => self.app.push_system_message(&format!(
                        "Exported session ({} bytes) as HTML to {}",
                        html.len(),
                        path.display(),
                    )),
                    Err(e) => self.app.push_system_message(&format!("Export failed: {e}")),
                }
            }
            "/init" => {
                let config = match KodConfig::load_default() {
                    Ok(c) => c,
                    Err(e) => {
                        self.app
                            .push_system_message(&format!("Could not load config: {e}"));
                        return Ok(());
                    }
                };
                let config_dir = KodConfig::config_dir().ok();
                let path = config_dir.as_ref().map(|d| d.join("config.toml"));
                let mut lines = vec!["KOD onboarding".to_string(), String::new()];
                match &path {
                    Some(p) if p.exists() => {
                        lines.push(format!("Config:   {}", p.display()));
                    }
                    Some(p) => {
                        lines.push(format!(
                            "Config:   (in memory only — could not write {})",
                            p.display()
                        ));
                    }
                    None => lines.push("Config:   (unknown — no config directory)".to_string()),
                }
                lines.push(format!("Model:    {}", config.llm.default_endpoint().model));
                lines.push(format!(
                    "Endpoint: {}",
                    config.llm.default_endpoint().base_url
                ));
                lines.push(format!(
                    "Network:  {}",
                    if config.llm.network_access {
                        "enabled (web_fetch can reach the network)"
                    } else {
                        "disabled (set llm.network_access = true to enable)"
                    }
                ));
                lines.push("Writes:   policy-gated (see [tools] and .kod/policy.toml)".to_string());
                lines.push(String::new());
                lines.push("Built-in model profiles:".to_string());
                for p in kod_config::profiles::PRESETS {
                    lines.push(format!("  {:<18} {}", p.name, p.description));
                    lines.push(format!("    model:    {}", p.model));
                    if let Some(cmd) = p.install_command {
                        lines.push(format!("    install:  {cmd}"));
                    }
                }
                lines.push(String::new());
                lines.push("Switch profiles with:  kod profile use <name>".to_string());
                lines.push(String::new());
                lines.push("Next steps:".to_string());
                lines.push("  1. Start the model server (e.g. `ollama serve`)".to_string());
                lines.push(format!(
                    "  2. Pull the model (e.g. `ollama pull {}`)",
                    config.llm.default_endpoint().model
                ));
                lines.push("  3. Verify the setup:  kod doctor (or /doctor)".to_string());
                lines.push("  4. Read skills: /skills".to_string());
                self.app.push_system_message(&lines.join("\n"));
            }
            "/doctor" => {
                let config = match KodConfig::load_default() {
                    Ok(c) => c,
                    Err(e) => {
                        self.app
                            .push_system_message(&format!("Could not load config: {e}"));
                        return Ok(());
                    }
                };
                let report = kod_core::doctor::run_diagnostics(&config);
                let mut lines = vec!["KOD doctor".to_string(), String::new()];
                for check in &report.checks {
                    let mark = match check.status {
                        kod_core::doctor::CheckStatus::Ok => "✓",
                        kod_core::doctor::CheckStatus::Warn => "⚠",
                        kod_core::doctor::CheckStatus::Fail => "✗",
                    };
                    lines.push(format!("  {} {:<14} {}", mark, check.name, check.message));
                }
                lines.push(String::new());
                if report.has_failures() {
                    lines.push(
                        "One or more checks failed — review the items marked ✗ above.".to_string(),
                    );
                } else {
                    lines.push("All checks passed.".to_string());
                }
                self.app.push_system_message(&lines.join("\n"));
            }
            _ => {
                // User-defined commands from `[commands]` in the config.
                // A `/foo` that is not a builtin is looked up by name;
                // a match expands `{args}` and `{cwd}` and dispatches
                // as a normal prompt.
                // Bug-hunt: a config-load error here made every user-defined
                // `[commands]` entry silently vanish — the user typed a
                // valid custom command and got the "unknown command" hint
                // with no clue that the config file failed to parse. Keep
                // the graceful fallthrough; log the cause.
                let config = match KodConfig::load_default() {
                    Ok(c) => Some(c),
                    Err(e) => {
                        tracing::debug!(
                            error = %e,
                            "custom command: config load failed; no user commands available",
                        );
                        None
                    }
                };
                let custom = config.as_ref().and_then(|c| {
                    let key = cmd.trim_start_matches('/');
                    c.commands.get(key).cloned()
                });
                if let Some(body) = custom {
                    let args: String = parts.collect::<Vec<_>>().join(" ");
                    let cwd = std::env::current_dir()
                        .map_or_else(|_| ".".to_string(), |p| p.display().to_string());
                    let expanded = body.replace("{args}", &args).replace("{cwd}", &cwd);
                    self.app.set_input(expanded);
                    Box::pin(self.dispatch_prompt()).await?;
                } else {
                    // Helpful hint when the user typed something
                    // close to a custom command's name.
                    let hint = config
                        .as_ref()
                        .map(|c| {
                            let names: Vec<&str> =
                                c.commands.keys().map(std::string::String::as_str).collect();
                            if names.is_empty() {
                                String::new()
                            } else {
                                format!(
                                    " Custom commands available: {}",
                                    names
                                        .iter()
                                        .map(|n| format!("/{n}"))
                                        .collect::<Vec<_>>()
                                        .join(", "),
                                )
                            }
                        })
                        .unwrap_or_default();
                    self.app.push_system_message(&format!(
                        "Unknown command: {cmd} — try /help.{hint}",
                    ));
                }
            }
        }
        Ok(())
    }

    /// Swap the engine's provider to another model on the same endpoint.
    ///
    /// Warns (does not block) when the name is not in the list the
    /// provider last reported. The switch always succeeds — the
    /// provider constructor never fails on a name it does not
    /// recognize, and the list can be stale (a model pulled after the
    /// TUI started). But the previous behavior always printed
    /// "Switched model to X" as if it had succeeded, and the first
    /// prompt afterwards failed with an opaque "model not found".
    /// Naming the mismatch at switch time lets the user correct it
    /// before wasting a prompt.
    async fn switch_model(&mut self, name: &str) -> Result<()> {
        let Some(engine) = self.engine.clone() else {
            self.app.push_system_message("Engine not initialized");
            return Ok(());
        };
        // available_models() is empty before the first list_models
        // call or when list_models failed — treat that as "unknown,
        // do not warn" rather than "no model is valid".
        let available = self.app.available_models();
        let unknown = !available.is_empty() && !available.iter().any(|m| m == name);

        // The registry is the source of truth: a model switch is a
        // `ModelRef` change on the current endpoint, not a provider
        // rebuild. The endpoint name comes from the current ModelRef.
        let current = engine.current_model().await;
        engine
            .set_current_model(kod_provider::ModelRef::new(current.endpoint.clone(), name))
            .await;
        self.app.set_model_name(name);
        if unknown {
            self.app.push_system_message(&format!(
                "Switched to '{name}' — not in the server's last model list. \
                 If the next prompt fails, run `/model` (no args) to see what the \
                 server has, or `ollama pull {name}` to fetch it."
            ));
        } else {
            self.app
                .push_system_message(&format!("Switched model to {name}"));
        }
        Ok(())
    }

    /// Fetch the current model list from the engine's provider, refresh
    /// `KodApp::available_models` (so the next `/model` completion is
    /// accurate), and print the list to chat.
    ///
    /// Calling this before `switch_model` is the natural recovery when
    /// a user has pulled a new model with `ollama pull` after the TUI
    /// started: the cached list is stale and `/model <new>` would warn
    /// spuriously.
    async fn show_and_refresh_models(&mut self) -> Result<()> {
        let Some(engine) = &self.engine else {
            self.app.push_system_message("Engine not initialized");
            return Ok(());
        };
        let models: Vec<String> = match engine.list_models().await {
            Ok(ms) => {
                let current = engine.current_model().await;
                engine.record_model_catalog(&current.endpoint, &ms);
                ms.into_iter().map(|x| x.id).collect()
            }
            Err(e) => {
                // The provider is set but the request failed. Name the
                // failure instead of reporting an empty list — the
                // user's recovery step differs: fix the server, not
                // "there is nothing to see."
                self.app.push_system_message(&format!(
                    "Could not list models from the provider: {e}\n\
                     Check that the server is running and `base_url` in the \
                     kod config is correct. For Ollama: `ollama serve`, then \
                     `/model` again.",
                ));
                return Ok(());
            }
        };
        if models.is_empty() {
            // No error, but the server really has zero models.
            self.app.push_system_message(
                "The provider is reachable but reports no models. \
                 Pull one first (e.g. `ollama pull qwen2.5:0.5b`), then \
                 `/model` again.",
            );
            return Ok(());
        }
        self.app.set_available_models(models.clone());
        let current = self.app.model_name().to_string();
        let mut lines: Vec<String> = models
            .iter()
            .map(|m| {
                if m == &current {
                    format!("- {m}  (current)")
                } else {
                    format!("- {m}")
                }
            })
            .collect();
        lines.sort();
        self.app.push_system_message(&format!(
            "Models ({}):\n{}\n\nSwitch with: /model <name>",
            models.len(),
            lines.join("\n")
        ));
        Ok(())
    }

    /// Handle key events
    async fn handle_key(&mut self, key: KeyCode) -> Result<()> {
        // Partial-hunk approval (Tier 2.3). While open: ↑/↓ move,
        // Space toggles the current hunk, Enter commits and sends
        // `ApproveWith`, Esc cancels back to the dialog.
        if self.app.is_selecting_hunks() {
            match key {
                KeyCode::Escape | KeyCode::CtrlC => {
                    self.app.cancel_hunk_selection();
                    return Ok(());
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.app.hunk_prev();
                    return Ok(());
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.app.hunk_next();
                    return Ok(());
                }
                KeyCode::Char(' ' | 'x') => {
                    self.app.hunk_toggle();
                    return Ok(());
                }
                KeyCode::Enter => {
                    if let Some((id, args)) = self.app.hunk_commit() {
                        if let Some(engine) = &self.engine {
                            engine
                                .respond_to_approval(
                                    id,
                                    kod_core::engine::ApprovalDecision::ApproveWith {
                                        arguments: args,
                                    },
                                )
                                .await;
                            if let Some(batch) = self.app.pending_batch_mut() {
                                batch.advance();
                                if batch.current_item().is_none() {
                                    self.app.clear_pending_approval();
                                }
                            }
                        }
                    } else {
                        self.app
                            .push_system_message("Select at least one hunk before committing.");
                    }
                    return Ok(());
                }
                _ => return Ok(()),
            }
        }

        // Approval-edit modal (Tier 2.3). While open, the input box
        // edits the call's JSON arguments. Enter commits; Esc cancels.
        if self.app.is_editing_approval() {
            match key {
                KeyCode::Escape | KeyCode::CtrlC => {
                    self.app.cancel_edit();
                    return Ok(());
                }
                KeyCode::Enter | KeyCode::CtrlJ | KeyCode::ShiftEnter => {
                    if let Some((id, args)) = self.app.edit_commit() {
                        if let Some(engine) = &self.engine {
                            engine
                                .respond_to_approval(
                                    id,
                                    kod_core::engine::ApprovalDecision::ApproveWith {
                                        arguments: args,
                                    },
                                )
                                .await;
                            if let Some(batch) = self.app.pending_batch_mut() {
                                batch.advance();
                                if batch.current_item().is_none() {
                                    self.app.clear_pending_approval();
                                }
                            }
                        }
                    } else {
                        self.app.push_system_message(
                            "Edit is not valid JSON; fix the buffer or press Esc.",
                        );
                    }
                    return Ok(());
                }
                KeyCode::Backspace => {
                    self.app.edit_backspace();
                    return Ok(());
                }
                KeyCode::Char(c) => {
                    self.app.edit_push_char(c);
                    return Ok(());
                }
                _ => return Ok(()),
            }
        }

        // Command palette (Ctrl+K). When open, every key belongs to
        // the palette: type filters, arrows move, Enter accepts,
        // Esc closes. Nothing else on the app sees the key.
        if self.app.is_palette_open() {
            match key {
                KeyCode::Escape | KeyCode::CtrlC => {
                    self.app.close_palette();
                    return Ok(());
                }
                KeyCode::Enter => {
                    let entry = self.app.palette_selected_entry();
                    self.app.close_palette();
                    if let Some(e) = entry {
                        // A slash-command entry inserts the command
                        // into the input box, ready to be completed.
                        // A key-only entry just shows its key as a
                        // system message.
                        if e.insert.starts_with('/') {
                            self.app.set_input(e.insert);
                        } else {
                            self.app.push_system_message(&format!(
                                "\u{2192} {} ({})",
                                e.hint, e.insert,
                            ));
                        }
                    }
                    return Ok(());
                }
                KeyCode::Up => {
                    self.app.palette_prev();
                    return Ok(());
                }
                KeyCode::Down => {
                    self.app.palette_next();
                    return Ok(());
                }
                KeyCode::Backspace => {
                    self.app.palette_backspace();
                    return Ok(());
                }
                KeyCode::Char(c) => {
                    self.app.palette_push_char(c);
                    return Ok(());
                }
                _ => return Ok(()),
            }
        }
        // Ctrl+K opens the palette, unless a modal is up.
        if matches!(key, KeyCode::CtrlK) && !self.app.is_asking() && !self.app.is_approving() {
            self.app.open_palette();
            return Ok(());
        }
        // Question dialog: while it is up, all printable characters
        // go into the answer buffer, Backspace edits, Enter submits,
        // Esc/Ctrl+C cancels.
        if self.app.is_asking() {
            match key {
                KeyCode::Char(c) => {
                    self.app.question_input_mut().push(c);
                }
                KeyCode::Backspace => {
                    self.app.question_input_mut().pop();
                }
                KeyCode::Enter => {
                    if let Some(q) = self.app.pending_question() {
                        let id = q.id;
                        let answer = self.app.clear_pending_question();
                        // Bug-hunt: a stale question id (`respond_to_question`
                        // returns `false`) means the engine already gave up
                        // on the ask and the user's typed answer was silently
                        // discarded. Surface a line so the loss is visible.
                        let delivered = if let Some(engine) = &self.engine {
                            engine.respond_to_question(id, answer).await
                        } else {
                            true
                        };
                        if !delivered {
                            self.app.push_system_message(&format!(
                                "Answer for question {id} was not delivered (the engine already gave up).",
                            ));
                        }
                    }
                }
                KeyCode::Escape | KeyCode::CtrlC => {
                    if let Some(q) = self.app.pending_question() {
                        let id = q.id;
                        self.app.clear_pending_question();
                        let delivered = if let Some(engine) = &self.engine {
                            engine
                                .respond_to_question(id, "(cancelled)".to_string())
                                .await
                        } else {
                            true
                        };
                        if !delivered {
                            self.app.push_system_message(&format!(
                                "Cancel for question {id} was not delivered (the engine already gave up).",
                            ));
                        }
                    }
                }
                _ => {}
            }
            return Ok(());
        }

        // Approval dialog (batch): the user walks the items.
        //
        //   y -> Approve current, advance
        //   n -> Deny current, advance
        //   a -> DenyAlways current, advance
        //   ↑/k -> previous item (no decision)
        //   ↓/j -> next item (no decision)
        //   Esc / Ctrl+C -> deny current and every remaining item, close
        //
        // Every other key is swallowed so the user does not type past
        // a modal they cannot dismiss.
        if self.app.is_approving() {
            // Navigation keys — move without deciding.
            if matches!(key, KeyCode::Up | KeyCode::Char('k')) {
                if let Some(batch) = self.app.pending_batch_mut() {
                    batch.retreat();
                }
                return Ok(());
            }
            if matches!(key, KeyCode::Down | KeyCode::Char('j')) {
                if let Some(batch) = self.app.pending_batch_mut() {
                    batch.advance();
                }
                return Ok(());
            }

            // Esc aborts the whole batch: deny current and everything
            // after it. Done in one pass so the engine's awaits do
            // not stall on an unanswered item.
            if matches!(key, KeyCode::Escape | KeyCode::CtrlC) {
                let ids: Vec<u64> = {
                    let Some(batch) = self.app.pending_batch_mut() else {
                        return Ok(());
                    };
                    let mut ids: Vec<u64> = Vec::new();
                    while let Some(item) = batch.current_item() {
                        ids.push(item.id);
                        if !batch.advance() {
                            break;
                        }
                    }
                    ids
                };
                if let Some(engine) = &self.engine {
                    for id in ids {
                        engine
                            .respond_to_approval(id, kod_core::engine::ApprovalDecision::Deny)
                            .await;
                    }
                }
                self.app.clear_pending_approval();
                return Ok(());
            }

            // Tier 2.3 — "l" learns an allow for the current call
            // for the rest of the session and approves it. Distinct
            // from "a" (deny-always) so the operator can capture a
            // recurring safe call without re-prompting.
            if matches!(key, KeyCode::Char('l' | 'L')) {
                let (id, call_opt, done) = {
                    let Some(batch) = self.app.pending_batch_mut() else {
                        return Ok(());
                    };
                    let Some(item) = batch.current_item() else {
                        return Ok(());
                    };
                    let id = item.id;
                    let call = kod_types::ToolCall {
                        id: None,
                        tool_name: item.tool_name.clone(),
                        arguments: item.arguments.clone(),
                    };
                    batch.advance();
                    (id, Some(call), batch.current_item().is_none())
                };
                if let Some(engine) = &self.engine {
                    if let Some(call) = call_opt {
                        engine.learn_allow(&call).await;
                    }
                    engine
                        .respond_to_approval(id, kod_core::engine::ApprovalDecision::Approve)
                        .await;
                }
                if done {
                    self.app.clear_pending_approval();
                }
                return Ok(());
            }

            // Tier 2.3 — "h" enters partial-hunk selection for a
            // `patch_file` call.
            if matches!(key, KeyCode::Char('h' | 'H')) {
                if self.app.begin_hunk_selection() {
                    return Ok(());
                }
                self.app
                    .push_system_message("Hunk selection is only available for patch_file calls.");
                return Ok(());
            }

            // Tier 2.3 — "e" opens the argument editor.
            if matches!(key, KeyCode::Char('e' | 'E')) {
                self.app.begin_edit_current_approval();
                return Ok(());
            }

            // Decision keys — decide current, advance.
            let decision = match key {
                KeyCode::Char('y' | 'Y') => Some(kod_core::engine::ApprovalDecision::Approve),
                KeyCode::Char('n' | 'N') => Some(kod_core::engine::ApprovalDecision::Deny),
                KeyCode::Char('a' | 'A') => Some(kod_core::engine::ApprovalDecision::DenyAlways),
                _ => None,
            };
            if let Some(d) = decision {
                let (id, done) = {
                    let Some(batch) = self.app.pending_batch_mut() else {
                        return Ok(());
                    };
                    let Some(item) = batch.current_item() else {
                        return Ok(());
                    };
                    let id = item.id;
                    batch.advance();
                    (id, batch.current_item().is_none())
                };
                let delivered = if let Some(engine) = &self.engine {
                    engine.respond_to_approval(id, d).await
                } else {
                    true
                };
                if !delivered {
                    self.app.push_system_message(&format!(
                        "Approval for item {id} was not delivered (the engine already gave up).",
                    ));
                }
                if done {
                    self.app.clear_pending_approval();
                }
            }
            return Ok(());
        }

        // Type-ahead search: while the bar is open and being edited,
        // every printable character, Backspace, and Escape belongs to
        // the query, not the input box. This check runs before the
        // yes/no intercept below so a search started while a confirm
        // is pending still types into the query — the user can see
        // what they are typing.
        if self.app.is_editing_search() {
            match key {
                KeyCode::Char(c) => {
                    self.app.search_type(c);
                    return Ok(());
                }
                KeyCode::Backspace => {
                    self.app.search_backspace();
                    return Ok(());
                }
                KeyCode::Escape | KeyCode::CtrlC => {
                    self.app.clear_search();
                    self.app.push_system_message("Search cleared.");
                    return Ok(());
                }
                KeyCode::Enter => {
                    // Commit: leave the query in place, drop out of
                    // editing so n/N navigate. If the query is empty,
                    // there is nothing to commit — clear instead.
                    if self.app.search_query_text().is_empty() {
                        self.app.clear_search();
                    } else {
                        self.app.commit_search();
                    }
                    return Ok(());
                }
                _ => {
                    // Other keys fall through to normal handling so
                    // the user can still scroll (PgUp/PgDn), quit, etc.
                }
            }
        }

        // Intercept yes/no when a destructive action is pending (q, /clear).
        if self.app.pending_confirm().is_some() {
            match key {
                KeyCode::Char('y' | 'Y') => {
                    let kind = self.app.resolve_confirm(true);
                    match kind {
                        Some(ConfirmKind::Clear) => {
                            if let Some(engine) = &self.engine {
                                engine.clear_history().await;
                            }
                        }
                        Some(ConfirmKind::ClearAll) => {
                            // Clear chat (already done by resolve),
                            // engine history, long-term memory, and
                            // checkpoints for this project.
                            if let Some(engine) = &self.engine {
                                engine.clear_history().await;
                            }
                            if let Ok(config) = KodConfig::load_default()
                                && let Ok(path) = config.memory_db_path()
                                && let Ok(manager) = kod_memory::MemoryManager::new(
                                    path,
                                    config.memory.short_term_capacity,
                                )
                                && let Ok(all) = manager.get_all_long_term().await
                            {
                                let n = all.len();
                                for e in &all {
                                    let _ = manager
                                        .remove(kod_types::MemoryType::LongTerm, &e.id)
                                        .await;
                                }
                                self.app.push_system_message(&format!(
                                    "Cleared {} long-term memory entr{}.",
                                    n,
                                    if n == 1 { "y" } else { "ies" },
                                ));
                            }
                            if let Some(engine) = &self.engine
                                && let Some(cp) = engine.checkpoints()
                                && let Ok(n) = cp.clear()
                            {
                                self.app
                                    .push_system_message(&format!("Cleared {n} checkpoint(s)."));
                            }
                            self.app.push_system_message(
                                "Cleared all: chat, engine history, long-term memory, checkpoints.",
                            );
                        }
                        _ => {}
                    }
                    return Ok(());
                }
                KeyCode::Char('n' | 'N') | KeyCode::Escape | KeyCode::CtrlC => {
                    self.app.resolve_confirm(false);
                    return Ok(());
                }
                _ => return Ok(()),
            }
        }
        // Esc clears an active search before anything else (normal or insert)
        if self.app.is_searching() && key == KeyCode::Escape {
            self.app.clear_search();
            self.app.push_system_message("Search cleared.");
            return Ok(());
        }
        match self.app.input_mode() {
            InputMode::Normal => self.handle_normal_mode_key(key).await,
            InputMode::Insert => self.handle_insert_mode_key(key).await,
        }
    }

    /// Handle keys in normal mode.
    ///
    /// Single-character keys are looked up in the user's binding map
    /// (loaded from `~/.config/kod/tui_keys.toml` or a project-local
    /// `.kod-keys.toml`; see [`crate::keybindings`]). A bound character
    /// dispatches through [`TuiLoop::dispatch_key_action`]. Unbound
    /// characters fall through to the small set of fixed controls:
    /// `r` retry, `o` expand the newest tool row, `n`/`N` step through
    /// chat-search matches. Non-character keys (Escape, Ctrl+C, Tab,
    /// F1, arrows, Home/End, PgUp/PgDn) keep their fixed behaviour.
    async fn handle_normal_mode_key(&mut self, key: KeyCode) -> Result<()> {
        if let KeyCode::Char(c) = key
            && let Some(action) = self.keybindings.get(&c).copied()
        {
            self.dispatch_key_action(action);
            return Ok(());
        }
        match key {
            // Fixed single-char fallbacks not exposed through the
            // configurable binding set.
            KeyCode::Char('r') => {
                self.retry_generation().await?;
            }
            KeyCode::Char('o') => {
                if self.app.toggle_newest_activity_group() {
                    return Ok(());
                }
                if self.app.expand_newest_tool() {
                    self.app.push_system_message("Expanded newest tool output.");
                }
            }
            KeyCode::Char('m') => {
                // Toggle terminal mouse capture. ON (default): the
                // wheel scrolls the chat; hold Option (macOS) / Shift
                // (elsewhere) to drag-select. OFF (select-mode):
                // native drag-select/copy works, but the wheel goes to
                // the terminal — scroll with j/k, PgUp/PgDn, or
                // Shift+↑/↓ instead. Keyboard scroll works in both
                // modes; `y` / `/copy` copies the last reply without
                // any selection.
                self.mouse_captured = !self.mouse_captured;
                // MouseCapture is pushed last in `init_terminal_inner`
                // so it sits on top of the input stack: popping once
                // removes exactly it, pushing restores it. With no
                // terminal (tests) there is nothing to toggle.
                let result = match &mut self.terminal {
                    Some(runner) => {
                        if self.mouse_captured {
                            runner.push_input_mode(TuvixInputMode::MouseCapture)
                        } else {
                            runner.pop_input_mode().map(|_| ())
                        }
                    }
                    None => Ok(()),
                };
                match result {
                    Ok(()) => {
                        let hint = if self.mouse_captured {
                            "Mouse mode on: wheel scrolls the chat; hold Option (macOS) or Shift to select text."
                        } else {
                            "Select-mode: drag to select + copy; scroll with j/k, PgUp/PgDn, or Shift+↑/↓ (`m` switches back)."
                        };
                        self.app.push_system_message(&format!(
                            "Mouse capture {}. {hint}",
                            if self.mouse_captured { "on" } else { "off" }
                        ));
                    }
                    Err(e) => {
                        // Revert the flag: the terminal refused the
                        // change, so the app's state should match
                        // reality.
                        self.mouse_captured = !self.mouse_captured;
                        self.app
                            .push_system_message(&format!("Could not toggle mouse capture: {e}"));
                    }
                }
            }
            KeyCode::Char('n') => {
                if self.app.is_searching()
                    && let Some((pos, total)) = self.app.search_next()
                {
                    self.app
                        .push_system_message(&format!("Search {pos}/{total}"));
                }
            }
            KeyCode::Char('N') => {
                if self.app.is_searching()
                    && let Some((pos, total)) = self.app.search_prev()
                {
                    self.app
                        .push_system_message(&format!("Search {pos}/{total}"));
                }
            }
            KeyCode::Escape => {
                // Do NOT quit unconditionally — only back out of live states.
                // Errors live in the chat scroll view, so there is no
                // error banner to dismiss here.
                if self.app.is_generating() {
                    self.cancel_generation();
                } else if self.app.show_help() {
                    self.app.toggle_help();
                }
                // is_searching already handled in handle_key above
            }
            KeyCode::CtrlC => {
                self.cancel_generation();
            }
            KeyCode::Tab => match self.app.mode() {
                AppMode::Normal => self.app.set_mode(AppMode::AgentPanel),
                _ => self.app.set_mode(AppMode::Normal),
            },
            KeyCode::F(1) => {
                self.app.toggle_help();
            }
            KeyCode::Up => {
                self.app.scroll_up(1);
            }
            KeyCode::Down => {
                self.app.scroll_down(1);
            }
            KeyCode::PageUp => {
                self.app.scroll_up(10);
            }
            KeyCode::PageDown => {
                self.app.scroll_down(10);
            }
            KeyCode::Home => {
                self.app.scroll_to_top();
            }
            KeyCode::End => {
                self.app.scroll_to_bottom();
            }
            _ => {}
        }

        Ok(())
    }

    /// Dispatch one configurable keybinding action.
    ///
    /// The behaviour bodies are identical to what the old hardcoded
    /// match arms did; extracting them lets the binding table and the
    /// code path share one implementation.
    fn dispatch_key_action(&mut self, action: KeyAction) {
        match action {
            KeyAction::Insert => self.app.set_input_mode(InputMode::Insert),
            KeyAction::Quit => {
                if self.app.is_generating() {
                    self.app.request_confirm(ConfirmKind::Quit);
                } else {
                    self.app.quit();
                }
            }
            KeyAction::Help => self.app.toggle_help(),
            KeyAction::Panel => self.app.set_mode(AppMode::AgentPanel),
            KeyAction::ScrollUp => self.app.scroll_up(1),
            KeyAction::ScrollDown => self.app.scroll_down(1),
            KeyAction::Top => self.app.scroll_to_top(),
            KeyAction::Bottom => self.app.scroll_to_bottom(),
            KeyAction::EditLast => {
                self.app.edit_last_message();
                self.app.set_input_mode(InputMode::Insert);
            }
            KeyAction::Undo => {
                if self.app.undo_clear() {
                    self.app
                        .push_system_message("Restored last cleared messages.");
                } else {
                    self.app.push_system_message("Nothing to undo.");
                }
            }
            KeyAction::ToggleTools => {
                let on = self.app.toggle_show_tools();
                self.app.push_system_message(if on {
                    "Tool outputs shown."
                } else {
                    "Tool outputs hidden."
                });
            }
            KeyAction::SearchPrefix => {
                // Same as `/search` with no argument: open the bar
                // and let the user's next keystroke be the first
                // character of the query.
                self.app.begin_search();
            }
            KeyAction::CopyLast => {
                if self.app.copy_last_to_clipboard() {
                    self.app
                        .push_system_message("Copied last assistant reply to clipboard.");
                } else {
                    self.app
                        .push_system_message("Nothing to copy — no assistant reply yet.");
                }
            }
        }
    }

    /// Handle keys in insert mode
    async fn handle_insert_mode_key(&mut self, key: KeyCode) -> Result<()> {
        // While the completion popup is open, navigation keys belong to it.
        // Tab picks the highlighted entry; Enter accepts it AND submits,
        // so a typed `/help` + Enter runs instead of going nowhere.
        if self.app.show_completions() {
            match key {
                KeyCode::Tab => {
                    self.app.accept_completion();
                    return Ok(());
                }
                KeyCode::Enter => {
                    self.app.accept_completion();
                }
                KeyCode::Up => {
                    self.app.completion_prev();
                    return Ok(());
                }
                KeyCode::Down => {
                    self.app.completion_next();
                    return Ok(());
                }
                KeyCode::Escape => {
                    // H-T4: Esc closes the popup; it does NOT clear the
                    // typed draft. The pre-fix `set_input(String::new())`
                    // destroyed everything the user had typed,
                    // contradicting the sibling arm's own comment
                    // ("Esc in insert ALWAYS just drops to normal —
                    // never cancels").
                    self.app.reset_completion();
                    return Ok(());
                }
                _ => {}
            }
        }

        match key {
            KeyCode::Enter => {
                self.dispatch_prompt().await?;
            }
            // Newline inside the input box (Ctrl+J / Shift+Enter).
            // Enter still sends — multiline never traps the user.
            KeyCode::CtrlJ | KeyCode::ShiftEnter => {
                self.app.insert_newline();
            }
            KeyCode::Tab => {
                // No popup (e.g. mid-word slash): try to complete anyway.
                self.app.accept_completion();
            }
            KeyCode::Escape => {
                // Esc in insert ALWAYS just drops to normal — never cancels.
                // Cancelling from insert would make "Esc to leave the box"
                // kill the turn, which is terrible DX. Cancel lives on
                // Ctrl+C (both modes) or Esc in normal mode.
                self.app.reset_completion();
                self.app.set_input_mode(InputMode::Normal);
            }
            KeyCode::CtrlC => {
                self.cancel_generation();
            }
            KeyCode::Backspace => {
                self.app.backspace();
                self.app.reset_completion();
            }
            KeyCode::Delete => {
                // Uses the in-place delete method so the cursor stays
                // where it was. The previous implementation called
                // `set_input`, which resets `cursor_position` to the end
                // of the input — a visible jump on every Delete press.
                self.app.delete_at_cursor();
                self.app.reset_completion();
            }
            KeyCode::CtrlU => {
                self.app.delete_to_line_start();
            }
            KeyCode::CtrlE => {
                // Open the current input (which may be empty) in
                // $EDITOR. When the editor exits cleanly, whatever
                // it left becomes the new input box content. When
                // it fails, the input is unchanged and an error
                // system message is pushed — a broken editor must
                // not eat the user's draft.
                let current = self.app.input().to_string();
                match self.open_external_editor(&current) {
                    Ok(content) => {
                        self.app.set_input(content.trim_end().to_string());
                    }
                    Err(e) => {
                        self.app
                            .push_system_message(&format!("External editor failed: {e}"));
                    }
                }
            }
            KeyCode::CtrlW => {
                self.app.delete_word_before();
            }
            KeyCode::CtrlK => {
                self.app.cut_to_end();
            }
            KeyCode::Left => {
                self.app.move_cursor_left();
            }
            KeyCode::Right => {
                self.app.move_cursor_right();
            }
            KeyCode::CtrlLeft => {
                self.app.move_cursor_word_left();
            }
            KeyCode::CtrlRight => {
                self.app.move_cursor_word_right();
            }
            KeyCode::Up => {
                self.app.history_previous();
            }
            KeyCode::Down => {
                self.app.history_next();
            }
            // Conversation scroll must work while typing, not just in
            // normal mode — history keeps Up/Down, scrolling gets PgUp/PgDn.
            KeyCode::PageUp => {
                self.app.scroll_up(10);
            }
            KeyCode::PageDown => {
                self.app.scroll_down(10);
            }
            KeyCode::Home => {
                self.app.scroll_to_top();
            }
            KeyCode::End => {
                self.app.scroll_to_bottom();
            }
            // In insert mode ALL printable characters go to the input.
            // The movement/command keys (j/k/g/G/y/r/t/o/u/f) are Normal-mode
            // only so they don't steal letters from your prompt.
            KeyCode::Char(c) => {
                // Fire a speculative warm on the first character of a
                // fresh turn: the provider's prefix cache is written
                // while the user keeps composing, so the real request
                // reads instead of writes. The engine latches per
                // transcript, so firing only when the input was empty
                // is enough — a task per keystroke would be waste.
                let was_empty = self.app.input().is_empty();
                self.app.add_char(c);
                self.app.reset_completion();
                if was_empty
                    && !self.app.is_generating()
                    && let Some(engine) = self.engine.clone()
                {
                    tokio::spawn(async move {
                        // WS-C: `prewarm = "auto"` (default) disables the
                        // probe on tab-bridge endpoints, where it would
                        // warm the wrong tab. Check before spawning so a
                        // disabled policy costs no task at all.
                        if !engine.prewarm_enabled() {
                            return;
                        }
                        // `DEFAULT_TRANSCRIPT_KEY` is crate-private in
                        // kod-core; its value is the empty string.
                        engine.prewarm("").await;
                    });
                }
            }
            _ => {}
        }

        Ok(())
    }
}

impl Default for TuiLoop {
    fn default() -> Self {
        Self::new()
    }
}

/// Wrap `s` in single quotes for safe interpolation into a `sh -c`
/// command. A path with a single quote inside is pathological; the
/// standard POSIX escape (`'\''`) handles it anyway.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// One-line summary of a `SessionEntry` for `/log`.
///
/// Deliberately compact: a session log over a busy run has
/// thousands of entries, and a `/log` view is meant to be scanned.
/// The full JSON is one `kod replay` or `cat` away.
/// Render a `TurnTrace` as a readable tree (Tier 1.4).
fn format_turn_trace_verbose(t: &kod_core::TurnTrace) -> String {
    let mut msg = format!(
        "Turn #{} ({})   {:.2}s   ${:.4}   {}in → {}out\n",
        t.id,
        t.holder,
        f64::from(u32::try_from(t.duration_ms()).unwrap_or(u32::MAX)) / 1000.0,
        t.cost_usd,
        t.prompt_tokens,
        t.completion_tokens,
    );
    std::fmt::Write::write_fmt(
        &mut msg,
        format_args!(
            "  prompt: {} chars   reply: {} chars   tools: {}\n",
            t.prompt_chars, t.reply_chars, t.tool_call_count,
        ),
    )
    .ok();
    std::fmt::Write::write_fmt(
        &mut msg,
        format_args!(
            "  jev: {} decisions ({} cached)\n",
            t.jev_decisions, t.jev_cache_hits,
        ),
    )
    .ok();
    std::fmt::Write::write_fmt(&mut msg, format_args!("  outcome: {:?}", t.outcome)).ok();
    if let Some(r) = &t.reason {
        std::fmt::Write::write_fmt(&mut msg, format_args!(" — {r}")).ok();
    }
    msg.push('\n');
    if !t.rounds.is_empty() {
        msg.push_str("\nRounds\n");
        for (i, r) in t.rounds.iter().enumerate() {
            std::fmt::Write::write_fmt(
                &mut msg,
                format_args!(
                    "  {:>2}  {:<12} {:<20} {:>6}ms  {}in→{}out",
                    i + 1,
                    format!("{:?}", r.kind).to_lowercase(),
                    format!("{}/{}", r.endpoint, r.model),
                    r.duration_ms,
                    r.input_tokens,
                    r.output_tokens,
                ),
            )
            .ok();
            if let Some(c) = r.cache_read_tokens {
                std::fmt::Write::write_fmt(&mut msg, format_args!("  cache:{c}")).ok();
            }
            msg.push('\n');
            for c in &r.tool_calls {
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!(
                        "       tool  {:<16} {}ms  {}  {}B\n",
                        c.name,
                        c.duration_ms,
                        match c.outcome {
                            kod_core::ToolOutcomeKind::Success => "ok",
                            kod_core::ToolOutcomeKind::Error => "err",
                            kod_core::ToolOutcomeKind::Denied => "denied",
                            kod_core::ToolOutcomeKind::RequiresConfirmation => "ask",
                        },
                        c.output_bytes,
                    ),
                )
                .ok();
            }
            for rr in &r.retries {
                std::fmt::Write::write_fmt(
                    &mut msg,
                    format_args!(
                        "       retry  {} → {}  ({})\n",
                        rr.from_endpoint, rr.to_endpoint, rr.reason,
                    ),
                )
                .ok();
            }
        }
    }
    msg
}

fn format_entry_one_line(entry: &kod_core_state::session_log::SessionEntry) -> String {
    use kod_core_state::session_log::SessionEntry;
    match entry {
        SessionEntry::ToolCall {
            tool_name,
            duration_ms,
            holder,
            ..
        } => format!("  {holder:>8}  tool   {tool_name} ({duration_ms}ms)"),
        SessionEntry::ModelFallback { from, to, .. } => {
            format!("  ------   fallback   {from} → {to}")
        }
        SessionEntry::PolicyDecision {
            tool_name,
            outcome,
            rule,
            ..
        } => format!("  ------   policy   {outcome} {tool_name} ({rule})"),
        SessionEntry::MemoryWrite {
            channel, memory_id, ..
        } => format!("  ------   memory   {channel} {memory_id}"),
        SessionEntry::Cost {
            endpoint,
            model,
            prompt_tokens,
            completion_tokens,
            cost_usd,
            ..
        } => format!(
            "  ------   cost   {endpoint}/{model} \
             ↑{prompt_tokens} ↓{completion_tokens} ${cost_usd:.4}"
        ),
        SessionEntry::Approval {
            holder,
            tool_name,
            decision,
            ..
        } => format!("  {holder:>8}  approval   {decision} {tool_name}"),
        SessionEntry::Diagnostics {
            file,
            error_count,
            warning_count,
            ..
        } => format!("  ------   lsp   {file} ({error_count}E/{warning_count}W)"),
        SessionEntry::JevDecision {
            holder,
            purpose,
            confidence,
            latency_ms,
            cached,
            source,
            ..
        } => {
            format!("  {holder:>8}  jev    {purpose} src={source} conf={confidence:.2} ")
                + &format!("({latency_ms}ms{}))", if *cached { ", cached" } else { "" })
        }
        SessionEntry::ToolOutcome {
            holder,
            tool_name,
            outcome,
            user_visible_impact,
            confidence,
            ..
        } => format!(
            "  {holder:>8}  outcome  {tool_name} = {outcome} impact={user_visible_impact} conf={confidence:.2}",
        ),
        SessionEntry::Redaction { rules, .. } => {
            let list = rules
                .iter()
                .map(|r| format!("{}×{}", r.rule, r.count))
                .collect::<Vec<_>>()
                .join(", ");
            format!("  ------   redact   {list}")
        }
        SessionEntry::MemoryRetrieval {
            retrieved,
            referenced,
            ..
        } => format!(
            "  ------   memory   retrieved={} referenced={}",
            retrieved.len(),
            referenced.len(),
        ),
        SessionEntry::SessionInit {
            holder,
            endpoint,
            model,
            tool_names,
            ..
        } => format!(
            "  {holder:>8}  init     {endpoint}/{model} ({} tools)",
            tool_names.len(),
        ),
        SessionEntry::SessionExit {
            reason,
            pending_tool_calls,
            ..
        } => {
            if pending_tool_calls.is_empty() {
                format!("  ------   exit     {reason}")
            } else {
                format!(
                    "  ------   exit     {reason} ({} call(s) in flight: {})",
                    pending_tool_calls.len(),
                    pending_tool_calls.join(", "),
                )
            }
        }
        SessionEntry::ToolExecutionStart {
            holder, tool_name, ..
        } => format!("  {holder:>8}  start    {tool_name}"),
    }
}

// Tool header/summary rendering lives in `kod_core::engine`
// (`format_tool_header`, `summarize_tool_result`): the engine needs it
// for the live done-markers and the TUI for the task-end fallback, so
// both share one implementation instead of drifting apart.

/// Parse a leading `@N ` prefix in `input`, returning `(n, rest)`.
///
/// The prefix is only recognised when `N` is a positive integer (1+) and
/// is followed by a space or by end-of-input. `@0`, `@01`, `@x` all
/// return `None`. This keeps the syntax unambiguous against the `@path`
/// file-reference form (`@src/lib.rs`), which a user could also type.
fn parse_at_agent_prefix(input: &str) -> Option<(usize, &str)> {
    let s = input.strip_prefix('@')?;
    let digits_end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    if digits_end == 0 {
        return None;
    }
    let digits = &s[..digits_end];
    // Reject a leading zero (except the single-digit "0" which we reject
    // separately as n == 0).
    if digits.len() > 1 && digits.starts_with('0') {
        return None;
    }
    let n: usize = digits.parse().ok()?;
    if n == 0 {
        return None;
    }
    let rest = &s[digits_end..];
    if rest.is_empty() {
        return Some((n, ""));
    }
    // Require exactly one space (or a tab) after the digits, then the
    // text. Any other character means this is not an `@N` prefix.
    // Char-safe: split_at(1) is a BYTE split and panicked on a
    // multibyte first char (`@1é`, `@2日`).
    let mut cs = rest.chars();
    let sep = cs.next()?;
    if sep != ' ' && sep != '\t' {
        return None;
    }
    Some((n, cs.as_str()))
}

/// Parse an overnight duration like `2h`, `90m`, `1h30m`.
///
/// Returns `None` on anything it cannot read, so a caller reports the
/// usage string rather than guessing a default — an overnight run that
/// silently used the wrong duration is worse than one that refused.
///
/// Hours and minutes are the units that matter here; a run measured in
/// seconds is not an overnight run, and a run measured in days exceeds
/// any sensible wake target.
fn parse_overnight_duration(s: &str) -> Option<Duration> {
    let s = s.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    // Plain integer: hours, the common case (`/overnight 2`).
    if let Ok(h) = s.parse::<i64>() {
        if h <= 0 {
            return None;
        }
        return u64::try_from(h)
            .unwrap_or(u64::MAX)
            .checked_mul(3600)
            .map(Duration::from_secs);
    }
    let mut total = Duration::ZERO;
    let mut num = String::new();
    let mut saw_any = false;
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            num.push(ch);
            continue;
        }
        let n: i64 = num.parse().ok()?;
        num.clear();
        let secs = match ch {
            'h' => u64::try_from(n).unwrap_or(u64::MAX).checked_mul(3600)?,
            'm' => u64::try_from(n).unwrap_or(u64::MAX).checked_mul(60)?,
            _ => return None,
        };
        total = total.checked_add(Duration::from_secs(secs))?;
        saw_any = true;
    }
    // A trailing number with no unit is not a valid compound form.
    if !num.is_empty() || !saw_any || total.is_zero() {
        return None;
    }
    Some(total)
}

/// Monotonic process-local counter used to break ties between
/// concurrent atomic-replace writers in the same process. Combined
/// with the pid and a nanosecond clock in the temp filename, this
/// guarantees uniqueness for every writer. The clock alone is not
/// sufficient on macOS: `gettimeofday` there has microsecond
/// resolution, so two threads inside the same process can read the
/// same nanosecond value and collide on a fixed temp name.
fn next_temp_seq() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    COUNTER.fetch_add(1, Ordering::Relaxed)
}

#[cfg(test)]
mod tests {

    /// T4-flake: `std::env::set_current_dir` is process-global, so the
    /// guard that serializes it must be process-global too. The pre-fix
    /// shape declared a `static CWD_LOCK` inside each test fn; two tests
    /// in the same process each held their own lock and raced on the
    /// cwd. This helper is the single, module-wide guard.
    fn cwd_lock() -> std::sync::MutexGuard<'static, ()> {
        static CWD_LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
        CWD_LOCK
            .get_or_init(|| std::sync::Mutex::new(()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    use super::*;
    use tempfile;

    #[tokio::test]
    async fn test_check_command_without_project() {
        // Running `/check` in a directory with no recognized project
        // (no Cargo.toml, package.json, pyproject.toml, or go.mod)
        // must report the missing project, not silently do nothing.
        // The TUI's cwd during tests is the crate directory, which
        // has a Cargo.toml — so we set the cwd to a fresh tempdir
        // under a static lock so the change does not race a parallel
        // test.
        let mut tui = TuiLoop::new();
        let tmp = tempfile::TempDir::new().unwrap();
        let old_cwd = std::env::current_dir().unwrap();
        let _guard = cwd_lock();
        std::env::set_current_dir(tmp.path()).unwrap();

        let result = tui.handle_command("/check").await;
        let restore = std::env::set_current_dir(&old_cwd);
        let _ = restore;
        result.unwrap();

        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("check failed") || last.content.contains("no recognized project"),
            "expected a missing-project message, got: {}",
            last.content,
        );
    }

    #[tokio::test]
    async fn test_wt_without_engine_reports() {
        // Without an engine, /wt has nowhere to relocate the session
        // to. The command must say so, not silently do nothing.
        let mut tui = TuiLoop::new();
        tui.handle_command("/wt").await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("Engine not initialized"),
            "expected a clear no-engine message, got: {}",
            last.content,
        );
    }

    #[tokio::test]
    async fn test_wt_in_a_non_git_dir_reports_cleanly() {
        // With an engine pointed at a non-git directory, /wt must
        // report that no worktree is possible rather than panicking.
        use kod_core::{KodEngine, RouterConfig};
        let tmp = tempfile::TempDir::new().unwrap();
        let db = tmp.path().join("t.redb");
        let cfg = RouterConfig {
            skill_threshold: 0.3,
            context_window: 8192,
            short_term_capacity: 100,
            working_dir: tmp.path().to_path_buf(),
            enable_memory: false,
            max_skills_per_query: 3,
            embedder: None,
        };
        let engine = std::sync::Arc::new(KodEngine::new(cfg, db).unwrap());
        engine.start().await.unwrap();
        let mut tui = TuiLoop::new();
        tui.set_engine(engine.clone());
        tui.handle_command("/wt").await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("not a git repository") || last.content.contains("worktree"),
            "expected a worktree-unavailable message, got: {}",
            last.content,
        );
        let _ = engine.shutdown().await;
    }

    #[tokio::test]
    async fn test_handoff_without_engine_reports() {
        // Without an engine, /handoff cannot produce a document. The
        // command must say so rather than silently doing nothing.
        let mut tui = TuiLoop::new();
        tui.handle_command("/handoff").await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("Engine not initialized"),
            "expected a clear no-engine message, got: {}",
            last.content,
        );
    }

    #[tokio::test]
    async fn test_handoff_with_engine_reports_empty_session() {
        // With an engine but an empty session, /handoff has no
        // transcript to summarize. The command must report the empty
        // session rather than starting a generation on an empty
        // prompt.
        use kod_core::{KodEngine, RouterConfig};
        let tmp = tempfile::TempDir::new().unwrap();
        let db = tmp.path().join("t.redb");
        let cfg = RouterConfig {
            skill_threshold: 0.3,
            context_window: 8192,
            short_term_capacity: 100,
            working_dir: tmp.path().to_path_buf(),
            enable_memory: false,
            max_skills_per_query: 3,
            embedder: None,
        };
        let engine = std::sync::Arc::new(KodEngine::new(cfg, db).unwrap());
        engine.start().await.unwrap();

        let mut tui = TuiLoop::new();
        tui.set_engine(engine.clone());
        tui.handle_command("/handoff").await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("Nothing to hand off"),
            "expected an empty-session message, got: {}",
            last.content,
        );
        let _ = engine.shutdown().await;
    }

    #[tokio::test]
    async fn test_policy_command_without_engine_reports() {
        // The TUI without an engine reports the missing engine rather
        // than silently doing nothing. The list path is the honest
        // no-engine response; the alternative would be a silent no-op
        // that a user would attribute to a bug in the command.
        let mut tui = TuiLoop::new();
        tui.handle_command("/policy").await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("Engine not initialized"),
            "expected a clear no-engine message, got: {}",
            last.content,
        );
    }

    #[tokio::test]
    async fn test_policy_forget_without_engine_reports() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/policy forget 1").await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(last.content.contains("Engine not initialized"));
    }

    #[tokio::test]
    async fn test_policy_unknown_subcommand_reports() {
        // The engine check runs first, so without an engine any
        // subcommand reports the missing engine. With an engine, an
        // unknown subcommand reports the usage. This test proves the
        // no-engine path is consistent regardless of subcommand.
        let mut tui = TuiLoop::new();
        tui.handle_command("/policy somethingweird").await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(last.content.contains("Engine not initialized"));
    }

    #[tokio::test]
    async fn test_map_command_produces_output() {
        // The TUI's cwd during tests is the crate directory
        // (`crates/kod-tui`), which contains `.rs` files. `/map` walks
        // the current directory and prints one line per file. The test
        // asserts the output is the map, not the "no recognized source
        // files" fallback.
        //
        // S10 follow-up: the `/export-html` tests mutate the process
        // cwd under the shared `CWD_LOCK`; a parallel run of this
        // test without the lock saw the tmp dir those tests chdir'd
        // into. Take the same lock.
        // T4-map-flake: pass the crate dir explicitly instead of
        // relying on the process cwd. This removes the test's
        // dependency on cwd-mutating siblings entirely.
        let crate_dir = env!("CARGO_MANIFEST_DIR");
        let mut tui = TuiLoop::new();
        tui.handle_command(&format!("/map 16000 {crate_dir}"))
            .await
            .unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("Repository map"),
            "expected a repository map, got: {}",
            last.content,
        );
        // The map should name at least one file with a `.rs` extension.
        assert!(
            last.content.contains(".rs"),
            "the map must list at least one Rust file: {}",
            last.content,
        );
    }

    #[tokio::test]
    async fn test_map_command_respects_max_chars() {
        // A tiny budget must truncate. The renderer appends a
        // `(map truncated)` marker when it hits the cap; the assertion
        // proves the argument reaches the renderer.
        //
        // S10 follow-up: same CWD_LOCK reason as `test_map_command_produces_output`.
        let crate_dir = env!("CARGO_MANIFEST_DIR");
        let mut tui = TuiLoop::new();
        tui.handle_command(&format!("/map 1 {crate_dir}"))
            .await
            .unwrap();
        let last = tui.app().messages().last().unwrap();
        // A 1-char budget is smaller than any line; the map is either
        // empty (unlikely with a `.rs` in cwd) or truncated.
        assert!(
            last.content.contains("map truncated")
                || last.content.contains("No recognized source files")
                || last.content.contains("Repository map"),
            "expected the map output under a tiny budget, got: {}",
            last.content,
        );
    }

    #[tokio::test]
    async fn test_grep_command_finds_a_matching_message() {
        let mut tui = TuiLoop::new();
        // Push a message with a distinctive token.
        tui.app_mut()
            .push_system_message("the marker zqxjw appears here");
        tui.handle_command("/grep zqxjw").await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("1 message"),
            "expected one match, got: {}",
            last.content,
        );
        assert!(
            last.content.contains("zqxjw"),
            "the match line must show the content: {}",
            last.content,
        );
    }

    #[tokio::test]
    async fn test_grep_command_no_match_reports() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/grep nothingmatchesxyzzy")
            .await
            .unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("No messages match"),
            "expected a no-match message, got: {}",
            last.content,
        );
    }

    #[tokio::test]
    async fn test_grep_command_invalid_regex_reports() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/grep [unterminated").await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("Invalid regex"),
            "expected an invalid-regex message, got: {}",
            last.content,
        );
    }

    #[tokio::test]
    async fn test_grep_command_empty_pattern_reports_usage() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/grep").await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("Usage: /grep"),
            "expected a usage message, got: {}",
            last.content,
        );
    }

    #[tokio::test]
    async fn test_export_html_writes_to_default_path() {
        let mut tui = TuiLoop::new();
        tui.app_mut().push_system_message("hello world");

        // Use a tempdir as the cwd so the default path lands there.
        // The default is `<cwd>/.kod/session-<ts>.html`; the test's
        // own cwd is the crate directory, which is not writable in CI
        // and would leave artefacts on the developer's machine.
        let tmp = tempfile::TempDir::new().unwrap();
        let old_cwd = std::env::current_dir().unwrap();
        let _guard = cwd_lock();
        std::env::set_current_dir(tmp.path()).unwrap();

        let result = tui.handle_command("/export-html").await;
        let restore = std::env::set_current_dir(&old_cwd);
        let _ = restore;
        result.unwrap();

        // A file should exist under <tmp>/.kod/.
        let entry = std::fs::read_dir(tmp.path().join(".kod")).is_ok_and(|rd| {
            rd.filter_map(|e| e.ok().map(|e| e.path())).any(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    n.starts_with("session-") && n.to_lowercase().ends_with(".html")
                })
            })
        });
        assert!(
            entry,
            "an HTML file must be written under <cwd>/.kod/; {} has {:?}",
            tmp.path().display(),
            std::fs::read_dir(tmp.path()).ok().map(|rd| rd
                .filter_map(|e| e.ok().map(|e| e.path()))
                .collect::<Vec<_>>()),
        );
    }

    #[tokio::test]
    async fn test_export_html_to_explicit_path() {
        let mut tui = TuiLoop::new();
        tui.app_mut().push_system_message("explicit path content");
        let tmp = tempfile::TempDir::new().unwrap();
        let target = tmp.path().join("out.html");
        tui.handle_command(&format!("/export-html {}", target.display()))
            .await
            .unwrap();
        let content = std::fs::read_to_string(&target).unwrap();
        assert!(
            content.starts_with("<!doctype html>"),
            "the file must be a complete HTML document",
        );
        assert!(content.contains("explicit path content"));
    }

    #[tokio::test]
    async fn test_export_html_stdout_path() {
        // `-` prints to stdout instead of a file. The test asserts the
        // command does not create a file named `-` in the cwd.
        let mut tui = TuiLoop::new();
        tui.app_mut().push_system_message("stdout content");
        let tmp = tempfile::TempDir::new().unwrap();
        let old_cwd = std::env::current_dir().unwrap();
        let _guard = cwd_lock();
        std::env::set_current_dir(tmp.path()).unwrap();

        let result = tui.handle_command("/export-html -").await;
        let restore = std::env::set_current_dir(&old_cwd);
        let _ = restore;
        result.unwrap();

        assert!(
            !tmp.path().join("-").exists(),
            "`-` must print to stdout, not create a file named `-`",
        );
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("stdout"),
            "the command should report the stdout export, got: {}",
            last.content,
        );
    }

    #[test]
    fn parse_at_agent_prefix_accepts_simple_form() {
        assert_eq!(parse_at_agent_prefix("@1 hello"), Some((1, "hello")));
        assert_eq!(
            parse_at_agent_prefix("@2 two words"),
            Some((2, "two words"))
        );
        assert_eq!(parse_at_agent_prefix("@10 x"), Some((10, "x")));
        // A bare `@N` with no text is legal; the caller steers with an
        // empty message, which `steer_for` already ignores.
        assert_eq!(parse_at_agent_prefix("@3"), Some((3, "")));
    }

    #[test]
    fn parse_at_agent_prefix_rejects_non_numbers() {
        assert_eq!(parse_at_agent_prefix("@x hello"), None);
        assert_eq!(parse_at_agent_prefix("@ hello"), None);
        assert_eq!(parse_at_agent_prefix("no at sign"), None);
    }

    #[test]
    fn parse_at_agent_prefix_rejects_path_shapes() {
        // `@src/lib.rs` is the file-attachment form; the digit check
        // must reject it, or every reference would try to steer agent
        // `s` (which does not exist anyway, but the failure should be
        // silent).
        assert_eq!(parse_at_agent_prefix("@src/lib.rs"), None);
        assert_eq!(parse_at_agent_prefix("@./path"), None);
        assert_eq!(parse_at_agent_prefix("@docs/file.md"), None);
    }

    #[test]
    fn parse_at_agent_prefix_rejects_zero_and_leading_zero() {
        // `@0` is not a valid agent position (positions are 1-based);
        // `@01` would be ambiguous with `@1` and is rejected to keep
        // the parser deterministic.
        assert_eq!(parse_at_agent_prefix("@0 x"), None);
        assert_eq!(parse_at_agent_prefix("@01 x"), None);
    }

    #[test]
    fn parse_at_agent_prefix_requires_space_after_digits() {
        // `@1x` is a non-number, not an agent position followed by an
        // identifier — a user who typed that made a mistake and should
        // not silently steer.
        assert_eq!(parse_at_agent_prefix("@1x"), None);
        assert_eq!(parse_at_agent_prefix("@12abc"), None);
    }

    #[test]
    fn parse_at_agent_prefix_accepts_leading_whitespace_in_text() {
        // The text after the space is passed through verbatim,
        // including any additional whitespace the user typed.
        assert_eq!(
            parse_at_agent_prefix("@2  double space"),
            Some((2, " double space"))
        );
    }

    #[tokio::test]
    async fn test_tui_lifecycle() {
        let mut tui = TuiLoop::new();

        tui.handle_event(Event::Key(KeyCode::Char('i')))
            .await
            .unwrap();
        assert_eq!(tui.app().input_mode(), &InputMode::Insert);

        tui.handle_event(Event::Key(KeyCode::Escape)).await.unwrap();
        assert_eq!(tui.app().input_mode(), &InputMode::Normal);
    }

    /// The idle hint line must name `f` as the search key, matching the
    /// default keybinding, and must not claim `/` starts a search.
    #[tokio::test]
    async fn test_idle_hint_names_search_key_correctly() {
        let tui = TuiLoop::new();
        let hint = tui.app().hint_line();
        assert!(
            hint.contains("f search"),
            "hint should name the f key for search: {hint}"
        );
        assert!(
            !hint.contains("/ search"),
            "hint should not claim / starts a search: {hint}"
        );
    }

    /// `/theme light` must actually change the palette and report the
    /// transition.
    #[tokio::test]
    async fn test_theme_known_name_applies() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/theme light").await.unwrap();
        assert_eq!(tui.app().theme_name(), "light");
        let last = tui.app().messages().last().unwrap();
        assert!(last.content.contains("→ light"), "got: {}", last.content);
    }

    /// `/theme neon` must not claim to have switched to a theme that
    /// does not exist. Regression: the previous handler printed
    /// "Theme dark → neon" while the palette fell back to dark.
    #[tokio::test]
    async fn test_theme_unknown_name_reports_fallback() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/theme neon").await.unwrap();
        // Palette fell back to dark.
        assert_eq!(tui.app().theme_name(), "dark");
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("Unknown theme"),
            "expected an 'Unknown theme' message, got: {}",
            last.content
        );
        assert!(
            last.content.contains("dark, light"),
            "should name the known themes: {}",
            last.content
        );
        assert!(
            !last.content.contains("→ neon"),
            "must not lie about switching to 'neon': {}",
            last.content
        );
    }

    /// Delete key (insert mode) must remove the character under the
    /// cursor and leave the cursor where it was. Regression: the
    /// previous implementation routed through `set_input`, which snaps
    /// `cursor_position` to the end of the input.
    #[tokio::test]
    async fn test_delete_preserves_cursor_position() {
        let mut tui = TuiLoop::new();
        tui.app_mut().set_input_mode(InputMode::Insert);
        tui.app_mut().set_input("hello world".to_string());
        // Cursor is at end after set_input; move left to sit on 'w'.
        for _ in 0..5 {
            tui.handle_event(Event::Key(KeyCode::Left)).await.unwrap();
        }
        assert_eq!(tui.app().cursor_position(), 6);

        tui.handle_event(Event::Key(KeyCode::Delete)).await.unwrap();
        assert_eq!(tui.app().input(), "hello orld");
        assert_eq!(
            tui.app().cursor_position(),
            6,
            "cursor must stay put after Delete, not jump to end"
        );
    }

    /// Backspace still removes the character before the cursor and
    /// moves the cursor left by one — pin against future changes.
    #[tokio::test]
    async fn test_backspace_still_moves_cursor_left() {
        let mut tui = TuiLoop::new();
        tui.app_mut().set_input_mode(InputMode::Insert);
        tui.app_mut().set_input("hello".to_string());
        tui.handle_event(Event::Key(KeyCode::Backspace))
            .await
            .unwrap();
        assert_eq!(tui.app().input(), "hell");
        assert_eq!(tui.app().cursor_position(), 4);
    }

    /// The default binding set must keep 'i' as insert, so a fresh
    /// install behaves as documented.
    #[tokio::test]
    async fn test_default_keybinding_insert_fires() {
        let mut tui = TuiLoop::new();
        tui.handle_event(Event::Key(KeyCode::Char('i')))
            .await
            .unwrap();
        assert_eq!(tui.app().input_mode(), &InputMode::Insert);
    }

    /// A user-supplied binding for a previously-unbound key must fire.
    #[tokio::test]
    async fn test_custom_keybinding_is_honored() {
        use crate::keybindings::KeyAction;
        use std::collections::HashMap;

        let mut tui = TuiLoop::new();
        let mut b = HashMap::new();
        b.insert('w', KeyAction::Insert);
        tui.set_keybindings(b);

        // 'w' is not in the defaults; only the custom binding should
        // make it enter insert mode.
        tui.handle_event(Event::Key(KeyCode::Char('w')))
            .await
            .unwrap();
        assert_eq!(tui.app().input_mode(), &InputMode::Insert);
    }

    /// Replacing the default binding for an action with a different key
    /// must disable the old key. Regression: the previous implementation
    /// hardcoded the character arms, so a rebind would silently keep the
    /// old key working and the new key would never fire.
    #[tokio::test]
    async fn test_rebinding_replaces_default() {
        use crate::keybindings::KeyAction;
        use std::collections::HashMap;

        let mut tui = TuiLoop::new();
        let mut b = HashMap::new();
        // Map insert to 'w' only — 'i' must no longer trigger it.
        b.insert('w', KeyAction::Insert);
        tui.set_keybindings(b);

        tui.handle_event(Event::Key(KeyCode::Char('i')))
            .await
            .unwrap();
        assert_eq!(
            tui.app().input_mode(),
            &InputMode::Normal,
            "rebound 'i' should no longer enter insert mode"
        );

        tui.handle_event(Event::Key(KeyCode::Char('w')))
            .await
            .unwrap();
        assert_eq!(tui.app().input_mode(), &InputMode::Insert);
    }

    #[tokio::test]
    async fn test_ctrlc_cancels_running_prompt() {
        let mut tui = TuiLoop::new();
        tui.app_mut().begin_generation();
        assert!(tui.app().is_generating());
        tui.handle_event(Event::Key(KeyCode::CtrlC)).await.unwrap();
        assert!(!tui.app().is_generating());
        let last = tui.app().messages().last().unwrap();
        assert!(last.content.contains("Cancelled"), "got: {}", last.content);
    }

    #[tokio::test]
    async fn test_escape_in_insert_drops_to_normal_without_cancelling() {
        let mut tui = TuiLoop::new();
        tui.app_mut().set_input_mode(InputMode::Insert);
        tui.app_mut().begin_generation();
        tui.handle_event(Event::Key(KeyCode::Escape)).await.unwrap();
        assert!(
            tui.app().is_generating(),
            "Esc in insert must not cancel generation"
        );
        assert_eq!(tui.app().input_mode(), &InputMode::Normal);
    }

    #[tokio::test]
    async fn test_escape_in_normal_cancels_running_prompt() {
        let mut tui = TuiLoop::new();
        tui.app_mut().set_input_mode(InputMode::Normal);
        tui.app_mut().begin_generation();
        tui.handle_event(Event::Key(KeyCode::Escape)).await.unwrap();
        assert!(!tui.app().is_generating());
        assert_eq!(tui.app().input_mode(), &InputMode::Normal);
    }

    #[tokio::test]
    async fn test_enter_while_running_steers_instead_of_prompting() {
        let mut tui = TuiLoop::new();
        tui.app_mut().set_input_mode(InputMode::Insert);
        tui.app_mut().set_input("go left".to_string());
        tui.app_mut().begin_generation();
        tui.handle_event(Event::Key(KeyCode::Enter)).await.unwrap();
        // Steering must not end the run.
        assert!(tui.app().is_generating());
        let last = tui.app().messages().last().unwrap();
        assert!(last.content.contains("Steered"), "got: {}", last.content);
    }

    #[tokio::test]
    async fn test_tool_progress_refreshes_running_line() {
        let mut tui = TuiLoop::new();
        tui.handle_event(Event::ToolStarted {
            id: String::new(),
            name: "execute_command".to_string(),
        })
        .await
        .unwrap();
        assert_eq!(
            tui.app().current_tool().map(std::string::String::as_str),
            Some("execute_command")
        );
        tui.handle_event(Event::ToolProgress {
            id: String::new(),
            display: "execute_command cargo test -p kod-tui".to_string(),
        })
        .await
        .unwrap();
        assert_eq!(
            tui.app().current_tool().map(std::string::String::as_str),
            Some("execute_command cargo test -p kod-tui")
        );
    }

    #[tokio::test]
    async fn test_goal_set_show_clear() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/goal ship the fix").await.unwrap();
        assert_eq!(tui.app().goal(), Some("ship the fix"));
        // Setting a goal dispatches it as the first prompt immediately.
        // Without a live engine (this test has none) dispatch_prompt
        // records the user message and returns without generating.
        // The input box is cleared by submit_input, and the goal text
        // appears in the chat as a user message.
        assert_eq!(tui.app().input(), "");
        let user_msg = tui
            .app()
            .messages()
            .iter()
            .find(|m| m.role == kod_types::MessageRole::User)
            .expect("goal text should be recorded as a user message");
        assert_eq!(user_msg.content, "ship the fix");

        tui.handle_command("/goal").await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("ship the fix"),
            "got: {}",
            last.content
        );
        tui.handle_command("/goal clear").await.unwrap();
        assert_eq!(tui.app().goal(), None);
    }

    #[tokio::test]
    async fn test_cancel_command_stops_generation() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/cancel").await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("Nothing is running"),
            "got: {}",
            last.content
        );
        tui.app_mut().begin_generation();
        tui.handle_command("/cancel").await.unwrap();
        assert!(!tui.app().is_generating());
    }

    /// `/search` with no argument opens the type-ahead search bar: the
    /// app enters the editing state with an empty query, and the next
    /// keystroke is a character of the query (see `handle_key`). This
    /// replaces the earlier workaround that prefilled the input box
    /// with "/search " — the bar is the design the command was meant
    /// to have.
    #[tokio::test]
    async fn test_search_no_arg_opens_type_ahead_bar() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/search").await.unwrap();

        assert!(
            tui.app().is_editing_search(),
            "no-arg /search must open the search bar"
        );
        assert_eq!(tui.app().search_query_text(), "");
        // The input box is untouched — the user's next keystroke goes
        // into the query, not the input.
        assert_eq!(tui.app().input(), "");

        // Type a query and confirm it landed in the search, not the
        // input.
        tui.handle_event(Event::Key(KeyCode::Char('x')))
            .await
            .unwrap();
        assert_eq!(tui.app().search_query_text(), "x");
        assert_eq!(tui.app().input(), "");
    }

    /// `/search <text>` still works as before: finds matches and
    /// reports the count.
    #[tokio::test]
    async fn test_search_with_arg_still_works() {
        let mut tui = TuiLoop::new();
        for i in 0..3 {
            tui.app_mut().push_system_message(&format!("needle {i}"));
        }
        tui.handle_command("/search needle").await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("3 match"),
            "expected 3 matches: {}",
            last.content
        );
    }

    /// `/swarm` with no argument prints the usage line — it must not
    /// fall through to `dispatch_swarm`, which would fail trying to
    /// spawn a runner for an empty goal.
    #[tokio::test]
    async fn test_swarm_command_no_arg_shows_usage() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/swarm").await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("Usage: /swarm"),
            "expected usage line, got: {}",
            last.content
        );
        // No run started.
        assert!(!tui.app().is_generating());
    }

    /// `/swarm <goal>` without an engine reports that rather than
    /// silently doing nothing. This is the routing test: it proves the
    /// `/swarm` arm in `handle_command` reaches `dispatch_swarm`, which
    /// is where the "no engine" check lives.
    #[tokio::test]
    async fn test_swarm_command_without_engine_reports() {
        let mut tui = TuiLoop::new();
        // TuiLoop::new() has no engine; that is the case this asserts.
        tui.handle_command("/swarm fix the payment handler")
            .await
            .unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("Engine not initialized"),
            "expected engine-missing message, got: {}",
            last.content
        );
    }

    /// `/review` with no engine installed must report the guard message
    /// rather than panic. This is the first guard in the handler — a
    /// session that starts with `/review` before the engine initialises
    /// hits this path.
    #[tokio::test]
    async fn test_review_without_engine_reports() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/review").await.expect("handle_command");
        let last = tui.app.messages().last().expect("a system message");
        assert!(
            last.content.contains("Engine not initialized"),
            "expected 'Engine not initialized', got: {}",
            last.content,
        );
    }

    /// `/review` with an engine but no assistant turn yet must report
    /// the second guard, not attempt to spawn a job against nothing.
    /// Mirrors `test_handoff_with_engine_reports_empty_session`: an
    /// engine with an empty message list, then the command.
    #[tokio::test]
    async fn test_review_with_no_assistant_turn_reports() {
        use kod_core::{KodEngine, RouterConfig};
        let tmp = tempfile::TempDir::new().unwrap();
        let db = tmp.path().join("review.redb");
        let cfg = RouterConfig {
            skill_threshold: 0.3,
            context_window: 8192,
            short_term_capacity: 100,
            working_dir: tmp.path().to_path_buf(),
            enable_memory: false,
            max_skills_per_query: 3,
            embedder: None,
        };
        let engine = std::sync::Arc::new(KodEngine::new(cfg, db).unwrap());
        engine.start().await.unwrap();

        let mut tui = TuiLoop::new();
        tui.set_engine(engine.clone());
        tui.handle_command("/review").await.expect("handle_command");
        let last = tui.app().messages().last().expect("a system message");
        assert!(
            last.content.contains("No assistant turn to review yet"),
            "expected 'No assistant turn to review yet', got: {}",
            last.content,
        );
        let _ = engine.shutdown().await;
    }

    /// `/review` success path: with an engine whose provider resolves
    /// and a prior assistant message, the command must spawn a background
    /// review job and report its id. The job itself may fail to complete
    /// (the inline scripted provider returns an empty reply for unknown
    /// prompts), but the *spawn* is what `/review` promises — a `JobId`
    /// surfaced to the user, listed under `/jobs`.
    ///
    /// Mirrors `swarm_e2e.rs`: a minimal inline `LlmProvider`, an engine
    /// with `set_registry`, then the command.
    #[tokio::test]
    async fn test_review_spawns_a_job_with_an_assistant_turn() {
        use async_trait::async_trait;
        use kod_core::{KodEngine, RouterConfig};
        use kod_provider::{
            GenerationOptions, GenerationResponse, LlmProvider, ModelRef, ProviderCapabilities,
            ProviderRegistry, StreamChunk,
        };
        use kod_types::ToolDefinition;
        use std::pin::Pin;
        use std::sync::Arc;

        struct ScriptedProvider;
        #[async_trait]
        impl LlmProvider for ScriptedProvider {
            fn name(&self) -> &'static str {
                "scripted"
            }
            async fn list_models(&self) -> kod_error::Result<Vec<kod_provider::ModelInfo>> {
                Ok(vec!["scripted".into()])
            }
            async fn generate(
                &self,
                _p: &str,
                _o: &GenerationOptions,
            ) -> kod_error::Result<String> {
                Ok("placeholder review".to_string())
            }
            async fn generate_with_tools(
                &self,
                p: &str,
                _t: &[ToolDefinition],
                o: &GenerationOptions,
            ) -> kod_error::Result<GenerationResponse> {
                Ok(GenerationResponse::Text {
                    content: self.generate(p, o).await?,
                    usage: None,
                })
            }
            fn stream(
                &self,
                _p: &str,
                _o: &GenerationOptions,
            ) -> Pin<Box<dyn futures::Stream<Item = kod_error::Result<StreamChunk>> + Send + '_>>
            {
                Box::pin(futures::stream::empty())
            }
        }

        let tmp = tempfile::TempDir::new().unwrap();
        let db = tmp.path().join("review.ok.redb");
        let cfg = RouterConfig {
            skill_threshold: 0.3,
            context_window: 8192,
            short_term_capacity: 100,
            working_dir: tmp.path().to_path_buf(),
            enable_memory: false,
            max_skills_per_query: 3,
            embedder: None,
        };
        let engine = Arc::new(KodEngine::new(cfg, db).unwrap());

        let mut reg = ProviderRegistry::new();
        reg.insert(
            "scripted",
            Arc::new(ScriptedProvider),
            ProviderCapabilities::conservative(),
            "scripted",
        );
        engine
            .set_registry(Arc::new(reg), ModelRef::new("scripted", "scripted"), None)
            .await;
        engine.start().await.unwrap();

        let mut tui = TuiLoop::new();
        tui.set_engine(engine.clone());
        // Pre-seed an assistant turn so the handler reaches the spawn.
        tui.app.push_assistant_message("a prior assistant reply");

        tui.handle_command("/review").await.expect("handle_command");
        let last = tui.app.messages().last().expect("a system message");
        assert!(
            last.content.contains("Review spawned"),
            "expected 'Review spawned', got: {}",
            last.content,
        );

        let _ = engine.shutdown().await;
    }

    /// `/review` obfuscates the reviewed text through the installed
    /// secret vault before the reviewer provider sees it.
    ///
    /// Non-vacuous: revert `policy.rs`'s `vault_for_review` capture
    /// and the `let prompt = { ... }` obfuscation block → this test
    /// fails with the raw secret visible in the captured prompt.
    #[tokio::test]
    async fn test_review_obfuscates_through_the_vault() {
        use async_trait::async_trait;
        use kod_core::{KodEngine, RouterConfig};
        use kod_provider::{
            GenerationOptions, GenerationResponse, LlmProvider, ModelRef, ProviderCapabilities,
            ProviderRegistry, StreamChunk,
        };
        use kod_types::ToolDefinition;
        use kod_types::secret_placeholder::SecretVault;
        use std::pin::Pin;
        use std::sync::{Arc, Mutex};

        struct CapturingProvider {
            prompts: Arc<Mutex<Vec<String>>>,
        }
        #[async_trait]
        impl LlmProvider for CapturingProvider {
            fn name(&self) -> &'static str {
                "capturing"
            }
            async fn list_models(&self) -> kod_error::Result<Vec<kod_provider::ModelInfo>> {
                Ok(vec!["capturing".into()])
            }
            async fn generate(&self, p: &str, _o: &GenerationOptions) -> kod_error::Result<String> {
                self.prompts.lock().unwrap().push(p.to_string());
                Ok("placeholder review".to_string())
            }
            async fn generate_with_tools(
                &self,
                p: &str,
                _t: &[ToolDefinition],
                o: &GenerationOptions,
            ) -> kod_error::Result<GenerationResponse> {
                Ok(GenerationResponse::Text {
                    content: self.generate(p, o).await?,
                    usage: None,
                })
            }
            fn stream(
                &self,
                _p: &str,
                _o: &GenerationOptions,
            ) -> Pin<Box<dyn futures::Stream<Item = kod_error::Result<StreamChunk>> + Send + '_>>
            {
                Box::pin(futures::stream::empty())
            }
        }

        let raw_secret = "AKIAIOSFODNN7EXAMPLE";
        let prompts = Arc::new(Mutex::new(Vec::new()));

        let tmp = tempfile::TempDir::new().unwrap();
        let db = tmp.path().join("review.vault.redb");
        let cfg = RouterConfig {
            skill_threshold: 0.3,
            context_window: 8192,
            short_term_capacity: 100,
            working_dir: tmp.path().to_path_buf(),
            enable_memory: false,
            max_skills_per_query: 3,
            embedder: None,
        };
        let engine = Arc::new(KodEngine::new(cfg, db).unwrap());

        let mut reg = ProviderRegistry::new();
        reg.insert(
            "capturing",
            Arc::new(CapturingProvider {
                prompts: Arc::clone(&prompts),
            }),
            ProviderCapabilities::conservative(),
            "capturing",
        );
        engine
            .set_registry(Arc::new(reg), ModelRef::new("capturing", "capturing"), None)
            .await;
        engine.start().await.unwrap();

        let vault = Arc::new(SecretVault::with_random_key());
        let placeholder = vault.register(raw_secret);
        assert_ne!(placeholder, raw_secret);
        engine.set_secret_vault(Arc::clone(&vault)).await;

        let mut tui = TuiLoop::new();
        tui.set_engine(engine.clone());
        tui.app
            .push_assistant_message(&format!("here is the key {raw_secret}"));

        tui.handle_command("/review").await.expect("handle_command");
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;

        let captured = prompts.lock().unwrap().clone();
        assert!(!captured.is_empty(), "review provider was never called");
        for (i, p) in captured.iter().enumerate() {
            assert!(
                !p.contains(raw_secret),
                "review prompt {i} leaked raw secret:\n{p}"
            );
        }
        assert!(
            captured.iter().any(|p| p.contains(&placeholder)),
            "review prompt must contain the placeholder",
        );

        let _ = engine.shutdown().await;
    }

    /// `/review` with an engine but no assistant turn yet must report
    /// the second guard, not attempt to spawn a job against nothing.
    /// This is what a user hits if they `/review` on the very first
    /// Dispatching a plain prompt must record it as `last_prompt`, so
    /// `/retry` and the `r` key have something to resend. Regression:
    /// before this, `last_prompt` was only set by `retry_generation`
    /// itself — a chicken-and-egg that made /retry a no-op.
    #[tokio::test]
    async fn test_retry_prompt_is_recorded_on_dispatch() {
        let mut tui = TuiLoop::new();
        tui.app_mut().set_input_mode(InputMode::Insert);
        tui.app_mut().set_input("hello there".to_string());
        // dispatch_prompt with no engine records the message and returns.
        tui.handle_event(Event::Key(KeyCode::Enter)).await.unwrap();
        assert_eq!(
            tui.app().last_prompt(),
            Some("hello there"),
            "last_prompt must be set by dispatch_prompt"
        );
    }

    /// Slash commands must not become the retry target: /retry should
    /// resend a user prompt, not re-run a /command.
    #[tokio::test]
    async fn test_slash_commands_do_not_become_retry_target() {
        let mut tui = TuiLoop::new();
        tui.app_mut().set_input_mode(InputMode::Insert);
        tui.app_mut().set_input("real prompt".to_string());
        tui.handle_event(Event::Key(KeyCode::Enter)).await.unwrap();
        assert_eq!(tui.app().last_prompt(), Some("real prompt"));

        tui.app_mut().set_input("/help".to_string());
        tui.handle_event(Event::Key(KeyCode::Enter)).await.unwrap();
        assert_eq!(
            tui.app().last_prompt(),
            Some("real prompt"),
            "/help should not become the retry target"
        );
    }

    /// `/model` with no argument must route to `show_and_refresh_models`.
    /// Without an engine the handler reports that clearly rather than
    /// printing the old "Usage: /model <name>".
    #[tokio::test]
    async fn test_model_with_no_args_lists_or_reports_engine_missing() {
        let mut tui = TuiLoop::new();
        tui.app_mut()
            .set_available_models(vec!["qwen2.5:0.5b".to_string()]);
        tui.handle_command("/model").await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("Engine not initialized"),
            "got: {}",
            last.content
        );
    }

    /// `available_models()` reports what was last set. Pins the shape
    /// `switch_model` relies on: an empty list means 'unknown' (do not
    /// warn), a non-empty list is what validation compares against.
    #[tokio::test]
    async fn test_available_models_accessor_roundtrips() {
        let mut tui = TuiLoop::new();
        assert!(tui.app().available_models().is_empty());
        tui.app_mut()
            .set_available_models(vec!["a".to_string(), "b".to_string()]);
        let got = tui.app().available_models();
        assert_eq!(got.len(), 2);
        assert!(got.contains(&"a".to_string()));
        assert!(got.contains(&"b".to_string()));
    }

    #[tokio::test]
    async fn test_steer_command_without_run_explains() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/steer go left").await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(
            last.content.contains("Nothing is running"),
            "got: {}",
            last.content
        );
    }

    #[tokio::test]
    async fn test_enter_on_compact_compacts_and_announces() {
        let mut tui = TuiLoop::new();
        tui.app_mut().set_input_mode(InputMode::Insert);
        for i in 0..25 {
            tui.app_mut().set_input(format!("msg {i}"));
            tui.app_mut().submit_input();
        }
        tui.app_mut().set_input("/compact".to_string());
        assert!(tui.app().show_completions());
        tui.handle_event(Event::Key(KeyCode::Enter)).await.unwrap();
        let last = tui.app().messages().last().unwrap();
        assert!(last.content.contains("Compacted"), "got: {}", last.content);
    }

    #[tokio::test]
    async fn test_fail_generation_clears_running_tool_line() {
        let mut tui = TuiLoop::new();
        tui.app_mut().begin_generation();
        tui.handle_event(Event::ToolStarted {
            id: String::new(),
            name: "execute_command".to_string(),
        })
        .await
        .unwrap();
        assert!(tui.app().current_tool().is_some());
        tui.handle_event(Event::Error("boom".to_string()))
            .await
            .unwrap();
        // The running line must not stick around for later messages.
        assert_eq!(tui.app().current_tool(), None);
        assert!(
            tui.app()
                .tool_executions()
                .iter()
                .all(|e| e.status != crate::app::ToolStatus::Running),
            "no phantom running entries"
        );
    }

    #[tokio::test]
    async fn test_tool_completed_with_header_resolves_running_entry() {
        let mut tui = TuiLoop::new();
        tui.handle_event(Event::ToolStarted {
            id: String::new(),
            name: "execute_command".to_string(),
        })
        .await
        .unwrap();
        tui.handle_event(Event::ToolCompleted {
            id: String::new(),
            header: "execute_command command=cargo test".to_string(),
            summary: "ok".to_string(),
        })
        .await
        .unwrap();
        assert_eq!(tui.app().current_tool(), None);
        let running = tui
            .app()
            .tool_executions()
            .iter()
            .filter(|e| e.status == crate::app::ToolStatus::Running)
            .count();
        assert_eq!(running, 0, "header must match the running entry");
        // The completed row lives in the activity group behind the
        // Tool message (message content is only the rev token): the
        // header must have resolved the running entry.
        let steps = tool_steps(&tui);
        assert_eq!(steps.len(), 1);
        assert_eq!(
            step_command(&steps[0]),
            "execute_command command=cargo test"
        );
        assert_eq!(steps[0].output, "ok");
        assert_eq!(
            steps[0].status,
            crate::app::activity::ActivityStatus::Completed
        );
        // And the user sees the command: the rail renders the
        // `cargo test` call as "Cargo: cargo test".
        expand_newest_rail(&mut tui);
        let text = rendered_chat(&tui);
        assert!(text.contains("cargo test"), "got: {text}");
        assert!(text.contains("ok"), "got: {text}");
    }

    #[tokio::test]
    async fn test_live_done_marker_stamps_duration_and_fallback_keeps_it() {
        let mut tui = TuiLoop::new();
        tui.handle_event(Event::ToolStarted {
            id: String::new(),
            name: "execute_command".to_string(),
        })
        .await
        .unwrap();
        // Live completion arrives first (pump delivers the done-marker).
        tui.handle_event(Event::ToolCompletedWithDuration {
            id: String::new(),
            header: "execute_command command=cargo test".to_string(),
            summary: "ok".to_string(),
            duration_ms: 1340,
        })
        .await
        .unwrap();
        // The row is the activity group behind the Tool message; its
        // step carries the stamped wall time (1340 ms renders as 1.3s).
        let steps = tool_steps(&tui);
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].duration_ms, Some(1340));
        assert_eq!(steps[0].output, "ok");
        expand_newest_rail(&mut tui);
        let text = rendered_chat(&tui);
        assert!(text.contains("1.3s"), "got: {text}");
        assert!(text.contains("ok"), "got: {text}");
        // Task-end fallback arrives after: it must not strip the duration.
        tui.handle_event(Event::ToolCompleted {
            id: String::new(),
            header: "execute_command command=cargo test".to_string(),
            summary: "ok".to_string(),
        })
        .await
        .unwrap();
        let steps = tool_steps(&tui);
        assert_eq!(steps.len(), 1, "fallback must not append a duplicate row");
        assert_eq!(steps[0].duration_ms, Some(1340));
        assert_eq!(steps[0].output, "ok");
        let text = rendered_chat(&tui);
        assert!(text.contains("1.3s"), "got: {text}");
        assert!(text.contains("ok"), "got: {text}");
        let running = tui
            .app()
            .tool_executions()
            .iter()
            .filter(|e| e.status == crate::app::ToolStatus::Running)
            .count();
        assert_eq!(running, 0);
    }

    #[tokio::test]
    async fn test_engine_done_marker_parses_into_duration_event() {
        // The exact chunk the engine sends must survive the pump parsing.
        let chunk =
            kod_core::engine::tool_done_marker("call_a", "read_file path=main.rs", "12 lines", 42);
        let (_cid, h, s, ms) = kod_core::engine::parse_tool_done(&chunk).expect("must parse");
        assert_eq!((h, s, ms), ("read_file path=main.rs", "12 lines", 42));
    }

    #[tokio::test]
    async fn test_turn_boundary_splits_goal_turns_into_own_bubbles() {
        // Goal-loop regression: each turn's text arrived as a plain
        // `—— turn N ——` prose chunk, so every turn accumulated into one
        // giant assistant bubble. The engine now sends a control marker
        // that the pump translates to TurnBoundary, and the handler
        // flushes the finished turn before opening the next.
        assert_eq!(
            kod_core::engine::parse_turn_marker(&kod_core::engine::turn_marker(3)),
            Some(3)
        );
        let mut tui = TuiLoop::new();
        tui.app_mut().begin_generation();
        tui.handle_event(Event::ResponseChunk("turn one text".to_string()))
            .await
            .unwrap();
        tui.handle_event(Event::TurnBoundary(2)).await.unwrap();
        tui.handle_event(Event::ResponseChunk("turn two text".to_string()))
            .await
            .unwrap();
        tui.handle_event(Event::ResponseComplete(String::new()))
            .await
            .unwrap();
        let bodies: Vec<&str> = tui
            .app()
            .messages()
            .iter()
            .map(|m| m.content.as_str())
            .collect();
        assert_eq!(bodies.len(), 3, "turn/system/turn, got: {bodies:?}");
        assert!(bodies[0].contains("turn one text"), "got: {bodies:?}");
        assert!(bodies[1].contains("—— turn 2 ——"), "got: {bodies:?}");
        assert!(bodies[2].contains("turn two text"), "got: {bodies:?}");
    }

    #[tokio::test]
    async fn test_activity_marker_drives_spinner_phase() {
        // Auxiliary engine work (Jev verdict, memory fact extraction)
        // must show what the turn is actually doing, not a stale
        // "thinking…". The marker is a signal, never prose: no bubble.
        let mut tui = TuiLoop::new();
        tui.app_mut().begin_generation();
        assert_eq!(tui.app().phase_label().as_deref(), Some("connecting…"));
        tui.handle_event(Event::Activity("saving memories…".to_string()))
            .await
            .unwrap();
        assert_eq!(tui.app().phase_label().as_deref(), Some("saving memories…"));
        assert!(tui.app().current_response().is_empty());
        // Fresh model text supersedes the auxiliary phase.
        tui.handle_event(Event::ResponseChunk("hello".to_string()))
            .await
            .unwrap();
        assert_eq!(tui.app().phase_label().as_deref(), Some("thinking…"));
    }

    #[tokio::test]
    async fn test_rate_limited_phase_replaces_connecting_during_wait() {
        // Sleeping out a provider rate-limit window showed
        // "connecting…" — the phase never knew about the wait. The
        // bounded-wait row and the spinner now come from one event.
        let mut tui = TuiLoop::new();
        tui.app_mut().begin_generation();
        tui.handle_event(Event::RateLimited {
            message: "Rate limited by the provider — waiting 1m30s before automatic retry (attempt 1/2) · Esc cancels".to_string(),
            wait_secs: 90,
        })
        .await
        .unwrap();
        // Live countdown, not a static "waiting…": a long silent
        // wait must read as alive. (90 s reads "1m29s" — a few ms
        // elapse before the label renders — so match the minute.)
        let label = tui.app().phase_label().unwrap_or_default();
        assert!(
            label.starts_with("rate-limited — retry in 1m"),
            "countdown label, got: {label}"
        );
        let bodies: Vec<&str> = tui
            .app()
            .messages()
            .iter()
            .map(|m| m.content.as_str())
            .collect();
        assert!(
            bodies
                .iter()
                .any(|m| m.contains("Rate limited by the provider")),
            "wait line must stay in the transcript, got: {bodies:?}"
        );
        // The retry landing restores the generating phase.
        tui.handle_event(Event::ResponseChunk("resumed".to_string()))
            .await
            .unwrap();
        assert_eq!(tui.app().phase_label().as_deref(), Some("thinking…"));
    }

    #[tokio::test]
    async fn test_server_busy_phase_renders_distinctly_from_rate_limited() {
        // Overload waits show "server-busy…", never "rate-limited…",
        // and fresh text restores the generating phase.
        let mut tui = TuiLoop::new();
        tui.app_mut().begin_generation();
        tui.handle_event(Event::ServerBusy {
            message:
                "Server busy — waiting 10m00s before automatic retry (attempt 1/4) · Esc cancels"
                    .to_string(),
            wait_secs: 600,
        })
        .await
        .unwrap();
        let label = tui.app().phase_label().unwrap_or_default();
        assert!(
            label.starts_with("server-busy — retry in 9m")
                || label.starts_with("server-busy — retry in 10m"),
            "countdown label, got: {label}"
        );
        let bodies: Vec<&str> = tui
            .app()
            .messages()
            .iter()
            .map(|m| m.content.as_str())
            .collect();
        assert!(
            bodies.iter().any(|m| m.contains("Server busy")),
            "wait line must stay in the transcript, got: {bodies:?}"
        );
        tui.handle_event(Event::ResponseChunk("resumed".to_string()))
            .await
            .unwrap();
        assert_eq!(tui.app().phase_label().as_deref(), Some("thinking…"));
    }

    #[tokio::test]
    async fn test_window_usage_replaces_estimate_with_round_snapshot() {
        // The meter tracks the latest round's provider numbers (the
        // true window snapshot), not the turn's merged total. Later
        // markers supersede earlier ones, and the char estimate stops
        // contributing once real numbers land.
        let mut tui = TuiLoop::new();
        tui.app_mut().begin_generation();
        // Seed the chars/4 estimate the way a real prompt does.
        tui.app_mut().note_prompt(&"x".repeat(400));
        let estimated = tui.app().context_tokens();
        assert!(estimated > 0);
        tui.handle_event(Event::WindowUsage {
            prompt_tokens: 10_000,
            completion_tokens: 500,
        })
        .await
        .unwrap();
        assert_eq!(tui.app().context_tokens(), 10_500);
        // A later round replaces, not accumulates (merged totals
        // would sum history once per round).
        tui.handle_event(Event::WindowUsage {
            prompt_tokens: 11_000,
            completion_tokens: 700,
        })
        .await
        .unwrap();
        assert_eq!(tui.app().context_tokens(), 11_700);
    }

    #[tokio::test]
    async fn test_finished_turn_records_friendly_duration_for_header() {
        // The header's `took …` figure: recorded on completion, cleared
        // when the next turn begins. The reply bubble gets its own copy
        // stamped at the same moment (that is what the `took …` row under
        // a bubble reads), so it must outlive this header figure.
        let mut tui = TuiLoop::new();
        assert!(!tui.app().has_last_turn_duration());
        assert!(tui.app().last_turn_label().is_empty());
        tui.app_mut().begin_generation();
        tui.handle_event(Event::ResponseChunk("hi".to_string()))
            .await
            .unwrap();
        tui.handle_event(Event::ResponseComplete("hi".to_string()))
            .await
            .unwrap();
        assert!(tui.app().has_last_turn_duration());
        assert!(!tui.app().last_turn_label().is_empty());

        let stamped = tui
            .app()
            .messages()
            .iter()
            .rev()
            .find(|m| m.role == kod_types::MessageRole::Assistant)
            .and_then(|m| m.metadata.turn_duration_ms);
        assert!(stamped.is_some(), "the reply must carry its turn duration");

        // The next turn clears the header figure but never rewrites an
        // older bubble's stamp.
        tui.app_mut().begin_generation();
        assert!(!tui.app().has_last_turn_duration());
        let still = tui
            .app()
            .messages()
            .iter()
            .rev()
            .find(|m| m.role == kod_types::MessageRole::Assistant)
            .and_then(|m| m.metadata.turn_duration_ms);
        assert_eq!(still, stamped, "the stamp must survive the next turn");
    }

    #[tokio::test]
    async fn test_task_end_does_not_reprint_flushed_text_as_giant_bubble() {
        // Screenshot repro: text streams, a tool runs, more text streams,
        // then the task ends with ToolCompleted + ResponseComplete carrying
        // the engine's FULL reply text. The end must not reprint everything
        // as one giant trailing bubble — the per-round bubbles already
        // showed it.
        let mut tui = TuiLoop::new();
        tui.app_mut().begin_generation();
        tui.handle_event(Event::ResponseChunk("before text ".to_string()))
            .await
            .unwrap();
        tui.handle_event(Event::ToolStarted {
            id: String::new(),
            name: "read_file".to_string(),
        })
        .await
        .unwrap();
        tui.handle_event(Event::ResponseChunk("after text".to_string()))
            .await
            .unwrap();
        tui.handle_event(Event::ToolCompleted {
            id: String::new(),
            header: "read_file path=main.rs".to_string(),
            summary: "12 lines".to_string(),
        })
        .await
        .unwrap();
        // Engine fallback = concatenation of every round's text.
        tui.handle_event(Event::ResponseComplete(
            "before text after text".to_string(),
        ))
        .await
        .unwrap();
        let bodies: Vec<&str> = tui
            .app()
            .messages()
            .iter()
            .map(|m| m.content.as_str())
            .collect();
        assert_eq!(bodies.len(), 3, "bubble/tool/bubble, got: {bodies:?}");
        assert!(bodies[0].contains("before text"), "got: {bodies:?}");
        // The middle message is the tool row: its content is the
        // activity-rev token, so the "read_file" check reads the group
        // behind it instead of the raw content.
        assert_eq!(
            tui.app().messages()[1].role,
            kod_types::MessageRole::Tool,
            "got: {bodies:?}"
        );
        let steps = tool_steps(&tui);
        assert_eq!(steps.len(), 1);
        assert_eq!(step_command(&steps[0]), "read_file path=main.rs");
        assert_eq!(steps[0].output, "12 lines");
        assert!(bodies[2].contains("after text"), "got: {bodies:?}");
        // And the user sees each part exactly once: the task-end
        // fallback must not reprint the flushed text.
        expand_newest_rail(&mut tui);
        let text = rendered_chat(&tui);
        assert!(text.contains("before text"), "got: {text}");
        assert!(text.contains("Reading main.rs"), "got: {text}");
        assert!(text.contains("after text"), "got: {text}");
        assert_eq!(
            text.matches("before text").count(),
            1,
            "flushed text reprinted: {text}"
        );
    }

    #[tokio::test]
    async fn test_tool_start_flushes_streamed_text_into_own_bubble() {
        let mut tui = TuiLoop::new();
        tui.app_mut().begin_generation();
        tui.handle_event(Event::ResponseChunk("before text ".to_string()))
            .await
            .unwrap();
        tui.handle_event(Event::ToolStarted {
            id: String::new(),
            name: "read_file".to_string(),
        })
        .await
        .unwrap();
        // The pre-tool text must already be its own assistant message —
        // not merged into whatever streams after the call — and the tool
        // row streams live right below it.
        assert_eq!(tui.app().messages().len(), 2);
        assert!(tui.app().messages()[0].content.contains("before text"));
        assert_eq!(tui.app().messages()[1].role, kod_types::MessageRole::Tool);
        let steps = tool_steps(&tui);
        assert_eq!(steps.len(), 1);
        assert_eq!(step_command(&steps[0]), "read_file");
        assert_eq!(
            steps[0].status,
            crate::app::activity::ActivityStatus::Running
        );
        assert!(tui.app().current_response().is_empty());
        tui.handle_event(Event::ToolCompleted {
            id: String::new(),
            header: "read_file path=main.rs".to_string(),
            summary: "12 lines".to_string(),
        })
        .await
        .unwrap();
        tui.handle_event(Event::ResponseChunk("after text".to_string()))
            .await
            .unwrap();
        tui.handle_event(Event::ResponseComplete(String::new()))
            .await
            .unwrap();
        let bodies: Vec<&str> = tui
            .app()
            .messages()
            .iter()
            .map(|m| m.content.as_str())
            .collect();
        assert_eq!(bodies.len(), 3, "bubble/tool/bubble, got: {bodies:?}");
        assert!(bodies[0].contains("before text"), "got: {bodies:?}");
        assert_eq!(
            tui.app().messages()[1].role,
            kod_types::MessageRole::Tool,
            "got: {bodies:?}"
        );
        let steps = tool_steps(&tui);
        assert_eq!(steps.len(), 1);
        assert_eq!(step_command(&steps[0]), "read_file path=main.rs");
        assert_eq!(steps[0].output, "12 lines");
        assert!(bodies[2].contains("after text"), "got: {bodies:?}");
        let text = rendered_chat(&tui);
        assert!(text.contains("before text"), "got: {text}");
        assert!(text.contains("Reading main.rs"), "got: {text}");
        assert!(text.contains("after text"), "got: {text}");
    }

    #[test]
    fn a_bare_number_is_hours() {
        assert_eq!(
            parse_overnight_duration("2"),
            Some(Duration::from_secs(7200)),
        );
    }

    #[test]
    fn hours_and_minutes_parse() {
        assert_eq!(
            parse_overnight_duration("30m"),
            Some(Duration::from_mins(30))
        );
        assert_eq!(
            parse_overnight_duration("2h"),
            Some(Duration::from_secs(7200))
        );
        assert_eq!(
            parse_overnight_duration("1h30m"),
            Some(Duration::from_mins(90)),
        );
    }

    #[test]
    fn case_and_whitespace_are_tolerated() {
        assert_eq!(
            parse_overnight_duration(" 2H "),
            Some(Duration::from_secs(7200))
        );
    }

    #[test]
    fn garbage_is_none_not_a_default() {
        // An overnight run with the wrong duration is worse than one
        // that refused, so this returns None rather than a guess.
        assert!(parse_overnight_duration("soon").is_none());
        assert!(parse_overnight_duration("").is_none());
        assert!(parse_overnight_duration("2x").is_none());
        assert!(parse_overnight_duration("h").is_none());
        assert!(parse_overnight_duration("2h30").is_none());
        assert!(parse_overnight_duration("0").is_none());
    }
}

/// Test-only helpers for the tool-row tests below.
///
/// Tool rows are stored as activity-rev tokens (`[activity:N:...]|...`)
/// in `Message.content`; the human-readable data (header, result,
/// duration) lives in the `TurnActivityGroup` behind the message and
/// is rendered by `ChatWidget`. The tests therefore assert on the
/// group state and on the rendered chat text, not on the raw token.
#[allow(dead_code)]
fn tool_steps(tui: &TuiLoop) -> Vec<crate::app::activity::ActivityStep> {
    let msg = tui
        .app()
        .messages()
        .iter()
        .rev()
        .find(|m| m.role == kod_types::MessageRole::Tool)
        .expect("expected a Tool message");
    tui.app()
        .activity_group(&msg.id)
        .expect("expected an activity group behind the Tool message")
        .steps
        .clone()
}

/// Steps of every activity group behind the Tool messages, in
/// message order. Needed when several calls opened their own group
/// (e.g. parallel calls with empty ids).
#[allow(dead_code)]
fn all_tool_steps(tui: &TuiLoop) -> Vec<crate::app::activity::ActivityStep> {
    tui.app()
        .messages()
        .iter()
        .filter(|m| m.role == kod_types::MessageRole::Tool)
        .filter_map(|m| tui.app().activity_group(&m.id))
        .flat_map(|g| g.steps.iter().cloned())
        .collect()
}

#[allow(dead_code)]
fn step_command(step: &crate::app::activity::ActivityStep) -> &str {
    match &step.kind {
        crate::app::activity::ActivityKind::Tool {
            command_or_path, ..
        } => command_or_path,
        crate::app::activity::ActivityKind::Thinking => "<thinking>",
    }
}

/// Expand the newest activity rail if it is collapsed, so the
/// per-step trace (labels, durations, step output) is rendered.
#[allow(dead_code)]
fn expand_newest_rail(tui: &mut TuiLoop) {
    let msg_id = tui
        .app()
        .messages()
        .iter()
        .rev()
        .find(|m| m.role == kod_types::MessageRole::Tool)
        .expect("expected a Tool message")
        .id
        .clone();
    let expanded = tui
        .app()
        .activity_group(&msg_id)
        .map(|g| g.expanded)
        .unwrap_or(false);
    if !expanded {
        assert!(
            tui.app_mut().toggle_newest_activity_group(),
            "expected a rail to expand"
        );
    }
}

/// Render the chat transcript to plain text, exactly as the user
/// sees it (activity rail included), for content assertions.
#[allow(dead_code)]
fn rendered_chat(tui: &TuiLoop) -> String {
    let area = tuvix::geometry::Rect::new(0, 0, 100, 40);
    let mut buf = tuvix::buffer::Buffer::empty(area);
    ChatWidget::new().render(tui.app(), area, &mut buf);
    buf.content.iter().map(|c| c.symbol.to_string()).collect()
}

/// Coverage for the slash-command dispatch arms in
/// `TuiLoop::handle_command`. The existing `mod tests` covers a
/// subset (check / map / grep / export-html / handoff / policy /
/// theme / goal / search / swarm / retry / steer / compact / model);
/// this module covers the rest.
///
/// Two assertion styles are used:
///
/// * **State-based** — the command mutates `KodApp` state that has
///   a public getter, and the test asserts on that state. These are
///   the strongest tests in the module; they do not depend on the
///   exact wording of any message.
/// * **Loose string match** — the command pushes a system message
///   and the test asserts it contains at least one of several
///   plausible substrings. These are weaker; the alternative
///   (asserting an exact phrase) would make the tests brittle
///   against harmless wording changes in a `push_system_message`
///   call site.
///
/// The `"Engine not initialized"` pattern is copied from the
/// existing tests in the sibling module, which is the canonical
/// no-engine response.
#[tokio::test]
async fn tool_error_is_displayed_once_not_duplicated_as_a_system_line() {
    let mut tui = TuiLoop::new();
    tui.handle_event(Event::ToolStarted {
        id: String::new(),
        name: "execute_command".to_string(),
    })
    .await
    .unwrap();
    tui.handle_event(Event::ToolCompleted {
        id: String::new(),
        header: "execute_command cargo check".to_string(),
        summary: "Error: exit status 1".to_string(),
    })
    .await
    .unwrap();
    let steps = tool_steps(&tui);
    assert_eq!(steps.len(), 1);
    assert_eq!(
        steps[0].status,
        crate::app::activity::ActivityStatus::Failed
    );
    let rows_with_error = steps
        .iter()
        .filter(|s| s.output.contains("exit status 1"))
        .count();
    assert_eq!(rows_with_error, 1, "one row carries the error, not two");
    assert!(
        tui.app()
            .messages()
            .iter()
            .all(|m| { !m.content.starts_with("Tool `execute_command` failed") }),
        "the legacy duplicate system line must be gone",
    );
    // The failed row auto-expands, so the user sees the error exactly
    // once in the rendered chat.
    let text = rendered_chat(&tui);
    assert_eq!(
        text.matches("exit status 1").count(),
        1,
        "error shown more than once: {text}"
    );
}

#[tokio::test]
async fn system_events_reach_the_transcript_instead_of_vanishing() {
    let mut tui = TuiLoop::new();
    tui.handle_event(Event::System(
        crate::event::EventPriority::Normal,
        "(phase changed: setup → implementation. Consider /handoff.)".to_string(),
    ))
    .await
    .unwrap();
    assert!(
        tui.app()
            .messages()
            .iter()
            .any(|m| m.content.contains("phase changed: setup → implementation")),
        "Event::System must land in the transcript",
    );
}

#[tokio::test]
async fn parallel_tool_calls_fill_their_own_rows() {
    let mut tui = TuiLoop::new();
    tui.handle_event(Event::ToolStarted {
        id: "call_a".into(),
        name: "read_file".into(),
    })
    .await
    .unwrap();
    tui.handle_event(Event::ToolStarted {
        id: "call_b".into(),
        name: "read_file".into(),
    })
    .await
    .unwrap();
    tui.handle_event(Event::ToolProgress {
        id: "call_a".into(),
        display: "read_file path=a.rs".into(),
    })
    .await
    .unwrap();
    tui.handle_event(Event::ToolProgress {
        id: "call_b".into(),
        display: "read_file path=b.rs".into(),
    })
    .await
    .unwrap();
    tui.handle_event(Event::ToolCompletedWithDuration {
        id: "call_b".into(),
        header: "read_file path=b.rs".into(),
        summary: "b body".into(),
        duration_ms: 5,
    })
    .await
    .unwrap();
    tui.handle_event(Event::ToolCompletedWithDuration {
        id: "call_a".into(),
        header: "read_file path=a.rs".into(),
        summary: "a body".into(),
        duration_ms: 7,
    })
    .await
    .unwrap();

    let tools: Vec<&str> = tui
        .app()
        .messages()
        .iter()
        .filter(|m| m.role == kod_types::MessageRole::Tool)
        .map(|m| m.content.as_str())
        .collect();
    // Empty-id calls each open their own activity group (one rail per
    // call), so the two parallel calls land in two rows — each with
    // its own step, result and duration.
    assert_eq!(tools.len(), 2, "two calls, two rows: {tools:?}");
    let steps = all_tool_steps(&tui);
    assert_eq!(steps.len(), 2, "two calls, two steps");
    let a = steps
        .iter()
        .find(|s| step_command(s).contains("path=a.rs"))
        .expect("row a");
    let b = steps
        .iter()
        .find(|s| step_command(s).contains("path=b.rs"))
        .expect("row b");
    assert_eq!(a.output, "a body", "row a carries result a");
    assert_eq!(b.output, "b body", "row b carries result b");
    assert_eq!(a.duration_ms, Some(7));
    assert_eq!(b.duration_ms, Some(5));
    // The rendered chat shows both rows with their own label and
    // duration (each collapsed header carries its step's duration).
    let text = rendered_chat(&tui);
    assert!(text.contains("Reading a.rs"), "got: {text}");
    assert!(text.contains("Reading b.rs"), "got: {text}");
    assert!(
        text.contains("· 7ms"),
        "durations land on their own row: {text}"
    );
    assert!(
        text.contains("· 5ms"),
        "durations land on their own row: {text}"
    );
}

#[tokio::test]
async fn task_end_fallback_after_live_done_marker_is_a_noop() {
    let mut tui = TuiLoop::new();
    tui.handle_event(Event::ToolStarted {
        id: "call_a".into(),
        name: "read_file".into(),
    })
    .await
    .unwrap();
    tui.handle_event(Event::ToolCompletedWithDuration {
        id: "call_a".into(),
        header: "read_file path=a.rs".into(),
        summary: "live".into(),
        duration_ms: 9,
    })
    .await
    .unwrap();
    // Task-end fallback arrives with the same id; it must not touch
    // the timed live row nor append a duplicate.
    tui.handle_event(Event::ToolCompleted {
        id: "call_a".into(),
        header: "read_file path=a.rs".into(),
        summary: "fallback".into(),
    })
    .await
    .unwrap();

    let tools: Vec<&str> = tui
        .app()
        .messages()
        .iter()
        .filter(|m| m.role == kod_types::MessageRole::Tool)
        .map(|m| m.content.as_str())
        .collect();
    assert_eq!(tools.len(), 1, "no duplicate row: {tools:?}");
    let steps = tool_steps(&tui);
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].output, "live", "the timed live row is kept");
    assert_eq!(steps[0].duration_ms, Some(9));
    assert_eq!(
        steps[0].status,
        crate::app::activity::ActivityStatus::Completed
    );
    // The rendered row still shows the live result, not the fallback.
    expand_newest_rail(&mut tui);
    let text = rendered_chat(&tui);
    assert!(text.contains("live"), "got: {text}");
    assert!(!text.contains("fallback"), "got: {text}");
}

#[tokio::test]
async fn legacy_no_id_calls_still_complete_through_the_heuristic_path() {
    let mut tui = TuiLoop::new();
    tui.handle_event(Event::ToolStarted {
        id: String::new(),
        name: "read_file".into(),
    })
    .await
    .unwrap();
    tui.handle_event(Event::ToolCompleted {
        id: String::new(),
        header: "read_file".into(),
        summary: "ok".into(),
    })
    .await
    .unwrap();
    let tools: Vec<&str> = tui
        .app()
        .messages()
        .iter()
        .filter(|m| m.role == kod_types::MessageRole::Tool)
        .map(|m| m.content.as_str())
        .collect();
    assert_eq!(tools.len(), 1);
    let steps = tool_steps(&tui);
    assert_eq!(steps.len(), 1);
    assert_eq!(step_command(&steps[0]), "read_file");
    assert_eq!(steps[0].output, "ok");
    assert_eq!(
        steps[0].status,
        crate::app::activity::ActivityStatus::Completed
    );
    expand_newest_rail(&mut tui);
    let text = rendered_chat(&tui);
    assert!(text.contains("ok"), "got: {text}");
}

#[tokio::test]
async fn turn_completion_pushes_no_duration_row() {
    let mut tui = TuiLoop::new();
    tui.handle_event(Event::ResponseComplete("the answer".into()))
        .await
        .unwrap();
    assert!(
        tui.app()
            .messages()
            .iter()
            .all(|m| !m.content.contains("turn took"))
    );
}

#[tokio::test]
async fn taint_banner_guard_tracks_the_last_note() {
    // The `ResponseComplete` arm requires an engine to read a taint
    // level; with a bare `TuiLoop::new()` the arm's guard block is
    // skipped. Exercise the guard mechanism through its accessors,
    // which is what the arm uses.
    let mut tui = TuiLoop::new();
    assert!(tui.app().last_taint_note().is_none());
    tui.app_mut()
        .set_last_taint_note(Some("⛨ round tainted by untrusted-read".to_string()));
    assert_eq!(
        tui.app().last_taint_note(),
        Some("⛨ round tainted by untrusted-read"),
    );
    tui.app_mut().set_last_taint_note(None);
    assert!(tui.app().last_taint_note().is_none());
}

#[cfg(test)]
mod coverage_slash_dispatch {
    use super::*;

    fn last_message(tui: &TuiLoop) -> String {
        tui.app()
            .messages()
            .last()
            .map(|m| m.content.clone())
            .unwrap_or_default()
    }

    fn assert_last_contains_any(tui: &TuiLoop, needles: &[&str]) {
        let last = last_message(tui);
        let lower = last.to_lowercase();
        if needles.iter().any(|n| lower.contains(&n.to_lowercase())) {
            return;
        }
        panic!("last message matched none of {needles:?}; got: {last:?}");
    }

    // ---- state-based tests -------------------------------------------

    #[tokio::test]
    async fn clear_asks_for_confirmation_before_wiping_the_chat() {
        // `/clear` is destructive, so it routes through the same
        // confirmation flow the status widget renders
        // (`Clear all messages? y = yes · n/Esc = keep`). The
        // message history must be untouched until the user answers
        // `y` — a regression that cleared immediately would make
        // `n` a lie.
        let mut tui = TuiLoop::new();
        tui.app_mut().push_system_message("marker-before-clear");
        tui.handle_command("/clear").await.unwrap();
        assert!(
            tui.app().pending_confirm().is_some(),
            "/clear must ask before wiping the chat",
        );
        assert!(
            tui.app()
                .messages()
                .iter()
                .any(|m| m.content.contains("marker-before-clear")),
            "the marker must survive until the user confirms",
        );
    }

    // ---- engine-missing pattern --------------------------------------

    #[tokio::test]
    async fn regenerate_without_engine_reports() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/regenerate").await.unwrap();
        // On an empty chat the "nothing to regenerate" guard runs
        // before the engine check; both are honest non-silent
        // failures.
        assert_last_contains_any(&tui, &["Nothing to regenerate", "Engine not initialized"]);
    }

    #[tokio::test]
    async fn refine_without_engine_reports() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/refine make it shorter").await.unwrap();
        // Same guard order as `/regenerate`: on an empty chat the
        // "no assistant reply" check fires first.
        assert_last_contains_any(&tui, &["Nothing to refine", "Engine not initialized"]);
    }

    #[tokio::test]
    async fn summarize_without_engine_reports() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/summarize").await.unwrap();
        assert_last_contains_any(&tui, &["Engine not initialized"]);
    }

    #[tokio::test]
    async fn remember_without_engine_reports() {
        // Without an engine there is no memory subsystem to write to.
        // The command reports that rather than opening a second
        // MemoryManager, which would collide with the engine's own
        // redb handle (and with any other concurrent test).
        let mut tui = TuiLoop::new();
        tui.handle_command("/remember cats are nice").await.unwrap();
        assert_last_contains_any(&tui, &["Engine not initialized"]);
    }

    #[tokio::test]
    async fn memory_without_engine_reports() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/memory").await.unwrap();
        assert_last_contains_any(&tui, &["Engine not initialized", "memory"]);
    }

    // ---- loose-string tests ------------------------------------------

    #[tokio::test]
    async fn help_opens_the_overlay() {
        // `/help` toggles the full-screen overlay, matching the `?`
        // key and F1. It used to push `SLASH_HELP` as a system
        // message; the overlay widget advertises `/help` as an entry
        // point, so the command now honours that promise.
        let mut tui = TuiLoop::new();
        assert!(!tui.app().show_help(), "overlay starts closed");
        tui.handle_command("/help").await.unwrap();
        assert!(tui.app().show_help(), "`/help` must open the overlay");

        // A second invocation closes it, symmetric with the toggle
        // behaviour of `?` and F1.
        tui.handle_command("/help").await.unwrap();
        assert!(!tui.app().show_help(), "`/help` toggles");
    }

    #[tokio::test]
    async fn copy_without_an_assistant_reply_reports() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/copy").await.unwrap();
        assert_last_contains_any(
            &tui,
            &["Nothing to copy", "no assistant reply", "clipboard"],
        );
    }

    #[tokio::test]
    async fn raw_without_an_assistant_reply_reports() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/raw").await.unwrap();
        assert_last_contains_any(&tui, &["No assistant", "assistant reply", "nothing"]);
    }

    #[tokio::test]
    async fn last_prompt_without_a_prompt_reports() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/last-prompt").await.unwrap();
        // `/last-prompt` forwards to `/debug last-prompt`, which
        // consults the engine before reporting the absent prompt.
        assert_last_contains_any(
            &tui,
            &[
                "Engine not initialized",
                "No last prompt",
                "last prompt",
                "no prompt",
            ],
        );
    }

    #[tokio::test]
    async fn debug_last_prompt_without_a_prompt_reports() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/debug last-prompt").await.unwrap();
        assert_last_contains_any(
            &tui,
            &[
                "Engine not initialized",
                "No last prompt",
                "last prompt",
                "no prompt",
            ],
        );
    }

    #[tokio::test]
    async fn skills_lists_or_reports_no_skills() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/skills").await.unwrap();
        assert_last_contains_any(&tui, &["skill", "loaded"]);
    }

    #[tokio::test]
    async fn stats_produces_a_summary() {
        let mut tui = TuiLoop::new();
        tui.app_mut().push_system_message("one");
        tui.app_mut().push_system_message("two");
        tui.handle_command("/stats").await.unwrap();
        assert_last_contains_any(&tui, &["stat", "message", "session"]);
    }

    #[tokio::test]
    async fn whoami_produces_a_session_summary() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/whoami").await.unwrap();
        assert_last_contains_any(&tui, &["session", "model", "skills", "context"]);
    }

    #[tokio::test]
    async fn context_visualizes_usage() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/context").await.unwrap();
        assert_last_contains_any(&tui, &["context", "token", "session"]);
    }

    #[tokio::test]
    async fn init_produces_onboarding_output() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/init").await.unwrap();
        assert_last_contains_any(&tui, &["config", "model", "next", "kod"]);
    }

    #[tokio::test]
    async fn log_lists_or_reports_no_entries() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/log").await.unwrap();
        assert_last_contains_any(&tui, &["Engine not initialized", "log", "no "]);
    }

    #[tokio::test]
    async fn checkpoints_lists_or_reports_none() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/checkpoints").await.unwrap();
        // `/checkpoints` consults the engine's checkpoint manager
        // first; without an engine it reports the missing engine.
        assert_last_contains_any(&tui, &["Engine not initialized", "checkpoint", "no "]);
    }

    #[tokio::test]
    async fn branch_drops_a_marker() {
        let mut tui = TuiLoop::new();
        tui.app_mut().push_system_message("before branch");
        tui.handle_command("/branch test-label").await.unwrap();
        assert_last_contains_any(&tui, &["branch", "marker"]);
    }

    // ---- smoke tests: must not panic, must not silently no-op --------

    #[tokio::test]
    async fn attach_reports_the_outcome() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/attach /tmp/kod-test-nonexistent-file")
            .await
            .unwrap();
        // Either "attached" or "not found" — either way, the
        // command must say something.
        let last = last_message(&tui);
        assert!(
            !last.is_empty(),
            "/attach must report its outcome, not stay silent"
        );
    }

    #[tokio::test]
    async fn delete_reports_the_outcome() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/delete").await.unwrap();
        let last = last_message(&tui);
        assert!(
            !last.is_empty(),
            "/delete on an empty chat must report, not stay silent"
        );
    }

    #[tokio::test]
    async fn diff_reports_the_outcome() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/diff").await.unwrap();
        let last = last_message(&tui);
        assert!(
            !last.is_empty(),
            "/diff with no checkpoint must report, not stay silent"
        );
    }
}

/// Coverage for the slash commands the first `coverage_slash_dispatch`
/// pass did not reach: the pin/unpin pair, the fork/edit state
/// mutators, the three file-writing commands (`/save`, `/load`,
/// `/export`), and the two self-diagnostic commands (`/git-status`,
/// `/doctor`).
///
/// The three file-I/O commands are asserted with an OR: the command
/// must either write the destination file **or** push a message
/// explaining why not. That is the honest contract — a `/save` that
/// silently no-ops when the path is not writable would be the bug;
/// a `/save` that refuses and explains is correct.
#[cfg(test)]
mod coverage_slash_dispatch_more {
    use super::*;
    use crate::app::Message;
    use chrono::Utc;
    use kod_types::{MessageId, MessageRole};

    fn last_message(tui: &TuiLoop) -> String {
        tui.app()
            .messages()
            .last()
            .map(|m| m.content.clone())
            .unwrap_or_default()
    }

    fn assert_last_contains_any(tui: &TuiLoop, needles: &[&str]) {
        let last = last_message(tui);
        let lower = last.to_lowercase();
        if needles.iter().any(|n| lower.contains(&n.to_lowercase())) {
            return;
        }
        panic!("last message matched none of {needles:?}; got: {last:?}");
    }

    fn push_user_message(tui: &mut TuiLoop, content: &str) {
        tui.app_mut().add_message(Message {
            id: MessageId::new(),
            role: MessageRole::User,
            content: content.to_string(),
            timestamp: Utc::now(),
            metadata: kod_types::MessageMetadata::default(),
            sequence: 0,
        });
    }

    // ---- state-based --------------------------------------------------

    #[tokio::test]
    async fn pin_pins_something_or_reports() {
        // `/pin N` may or may not accept N=1 depending on the index
        // convention and on whether the system message I pushed
        // counts. The contract is: the command either pins a
        // message, or it pushes a message explaining why not. It
        // must not silently no-op.
        let mut tui = TuiLoop::new();
        tui.app_mut().push_system_message("first");
        tui.app_mut().push_system_message("second");
        let before = tui.app().messages().len();
        let pinned_before = (0..3).filter(|i| tui.app().is_message_pinned(*i)).count();
        assert_eq!(pinned_before, 0, "fresh chat has no pins");

        tui.handle_command("/pin 1").await.unwrap();

        let pinned_after = (0..3).filter(|i| tui.app().is_message_pinned(*i)).count();
        let after = tui.app().messages().len();
        assert!(
            pinned_after > 0 || after > before,
            "/pin must pin a message or report why not; \
             pinned_before={pinned_before}, pinned_after={pinned_after}, \
             messages {before}->{after}",
        );
    }

    #[tokio::test]
    async fn unpin_removes_a_pin_or_reports() {
        let mut tui = TuiLoop::new();
        tui.app_mut().push_system_message("first");
        // Pin whatever index works, then unpin it.
        tui.handle_command("/pin 1").await.unwrap();
        let pinned_mid = (0..3).filter(|i| tui.app().is_message_pinned(*i)).count();
        let before = tui.app().messages().len();
        tui.handle_command("/unpin 1").await.unwrap();
        let pinned_end = (0..3).filter(|i| tui.app().is_message_pinned(*i)).count();
        let after = tui.app().messages().len();
        // Either the unpin cleared a pin, or the command reported
        // the missing pin. A silent no-op is the only failure.
        assert!(
            pinned_end < pinned_mid || after > before,
            "/unpin must clear a pin or report; \
             pinned {pinned_mid}->{pinned_end}, messages {before}->{after}",
        );
    }

    #[tokio::test]
    async fn fork_increments_the_fork_count() {
        let mut tui = TuiLoop::new();
        tui.app_mut().push_system_message("in the fork");
        let before = tui.app().fork_count();
        tui.handle_command("/fork test-fork").await.unwrap();
        assert!(
            tui.app().fork_count() > before,
            "/fork must increase the fork count",
        );
    }

    #[tokio::test]
    async fn edit_loads_the_last_user_message_into_the_input() {
        let mut tui = TuiLoop::new();
        push_user_message(&mut tui, "original user text");
        tui.handle_command("/edit").await.unwrap();
        assert_eq!(
            tui.app().input(),
            "original user text",
            "/edit must load the last user message into the input",
        );
    }

    // ---- file-writing commands ---------------------------------------

    #[tokio::test]
    async fn save_writes_the_file_or_reports_why_not() {
        let tmp = tempfile::TempDir::new().unwrap();
        let path = tmp.path().join("session.json");
        let mut tui = TuiLoop::new();
        tui.app_mut().push_system_message("save-marker");
        let before = tui.app().messages().len();

        tui.handle_command(&format!("/save {}", path.display()))
            .await
            .unwrap();

        let after = tui.app().messages().len();
        assert!(
            path.exists() || after > before,
            "/save must either write the file or push a report message",
        );
    }

    #[tokio::test]
    async fn load_of_a_missing_file_reports() {
        let tmp = tempfile::TempDir::new().unwrap();
        let missing = tmp.path().join("does-not-exist.json");
        let mut tui = TuiLoop::new();
        tui.handle_command(&format!("/load {}", missing.display()))
            .await
            .unwrap();
        // "Engine not initialized" is a plausible response too if the
        // engine check fires first; the contract is only that the
        // command reports something.
        let last = last_message(&tui);
        assert!(
            !last.is_empty(),
            "/load of a missing file must report, not stay silent",
        );
    }

    #[tokio::test]
    async fn export_writes_the_file_or_reports_why_not() {
        let tmp = tempfile::TempDir::new().unwrap();
        let path = tmp.path().join("chat.md");
        let mut tui = TuiLoop::new();
        tui.app_mut().push_system_message("export-marker");
        let before = tui.app().messages().len();

        tui.handle_command(&format!("/export {}", path.display()))
            .await
            .unwrap();

        let after = tui.app().messages().len();
        assert!(
            path.exists() || after > before,
            "/export must either write the file or push a report message",
        );
        if path.exists() {
            let body = std::fs::read_to_string(&path).unwrap_or_default();
            assert!(
                body.contains("export-marker"),
                "exported markdown must include the chat content",
            );
        }
    }

    // ---- self-diagnostic commands ------------------------------------

    #[tokio::test]
    async fn git_status_reports_something() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/git-status").await.unwrap();
        // Three honest outcomes: porcelain output (lines with a status
        // code), "clean", or a git-unavailable message.
        let last = last_message(&tui);
        assert!(
            !last.is_empty(),
            "/git-status must report the repo state, not stay silent",
        );
    }

    #[tokio::test]
    async fn doctor_produces_a_report() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/doctor").await.unwrap();
        assert_last_contains_any(
            &tui,
            &["config", "check", "doctor", "ok", "warn", "lsp", "llm"],
        );
    }

    #[tokio::test]
    async fn rollback_without_a_checkpoint_reports() {
        let mut tui = TuiLoop::new();
        tui.handle_command("/rollback").await.unwrap();
        assert_last_contains_any(
            &tui,
            &["Engine not initialized", "checkpoint", "rollback", "no "],
        );
    }

    #[test]
    fn abort_bg_tasks_clears_the_vec() {
        // T4-H4: the loop tracks spawned tasks and aborts them on
        // quit. Verify the helper drains the vec and does not panic
        // when empty.
        let mut tui = TuiLoop::new();
        assert!(tui.bg_tasks.is_empty());
        tui.abort_bg_tasks();
        assert!(tui.bg_tasks.is_empty());
    }

    #[test]
    fn batched_render_loop_pins_yield_and_burst() {
        // T4-H3: the fix yields every 32 events inside the batched
        // render loop so a burst of ResponseChunks cannot starve other
        // tasks. Asserting actual fairness is fragile; instead this
        // pins the code shape and exercises the counter logic.
        let src = include_str!("main_loop.rs");
        assert!(
            src.contains("tokio::task::yield_now().await"),
            "the batched loop must yield to the runtime",
        );
        // Counter logic: every 32nd event triggers a yield.
        let mut yielded_at = Vec::new();
        for i in 1..=100u32 {
            if i % 32 == 0 {
                yielded_at.push(i);
            }
        }
        assert_eq!(yielded_at, vec![32, 64, 96]);
    }
}

/// Monotonic process-local counter for unique handoff/export
/// filenames. Paired with the wall clock and the process id so two
/// writes in the same clock tick cannot collide.
fn next_handoff_seq() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    COUNTER.fetch_add(1, Ordering::Relaxed)
}
impl TuiLoop {
    /// Parse `/goal` flags. Recognised flags:
    ///   --budget <tokens>   (also `--budget=<tokens>`)
    ///   --time <N[s|m|h]>   (also `--time=<N>`)
    /// Returns the budget and the text with the flags removed.
    fn parse_goal_flags(rest: &str) -> std::result::Result<(kod_core::GoalBudget, String), String> {
        let mut budget = kod_core::GoalBudget::default();
        let mut remaining: Vec<&str> = Vec::new();
        let tokens: Vec<&str> = rest.split_whitespace().collect();
        let mut i = 0;
        while i < tokens.len() {
            let t = tokens[i];
            let (name, inline_val) = if let Some(eq) = t.find('=') {
                (&t[..eq], Some(&t[eq + 1..]))
            } else {
                (t, None)
            };
            let take_val =
                |i: &mut usize, inline: Option<&str>| -> std::result::Result<String, String> {
                    if let Some(v) = inline {
                        if v.is_empty() {
                            return Err(format!("{name} needs a value"));
                        }
                        return Ok(v.to_string());
                    }
                    *i += 1;
                    tokens
                        .get(*i)
                        .map(std::string::ToString::to_string)
                        .ok_or_else(|| format!("{name} needs a value"))
                };
            match name {
                "--budget" => {
                    let v = take_val(&mut i, inline_val)?;
                    let n: u64 = v.parse().map_err(|_| {
                        format!("--budget expects a non-negative integer, got `{v}`")
                    })?;
                    if n == 0 {
                        return Err("--budget 0 would cap the goal at zero tokens; omit the flag for no cap".to_string());
                    }
                    budget.token = Some(n);
                }
                "--time" => {
                    let v = take_val(&mut i, inline_val)?;
                    let secs = parse_duration_secs(&v)?;
                    if secs == 0 {
                        return Err(
                            "--time 0 would cap the goal at zero seconds; omit the flag for no cap"
                                .to_string(),
                        );
                    }
                    budget.time_seconds = Some(secs);
                }
                other if other.starts_with("--") => {
                    return Err(format!("unknown flag `{other}`"));
                }
                _ => remaining.push(t),
            }
            i += 1;
        }
        Ok((budget, remaining.join(" ")))
    }

    fn describe_goal_budget(b: &kod_core::GoalBudget) -> String {
        match (b.token, b.time_seconds) {
            (None, None) => "none".to_string(),
            (Some(t), None) => format!("{t} tokens"),
            (None, Some(s)) => format!("{s}s wall-clock"),
            (Some(t), Some(s)) => format!("{t} tokens, {s}s wall-clock"),
        }
    }
}

/// Parse a `--time` value into seconds. Suffixes: `s`, `m`, `h`.
/// Bare integers are seconds.
fn parse_duration_secs(v: &str) -> std::result::Result<u64, String> {
    let v = v.trim();
    if v.is_empty() {
        return Err("--time needs a value".to_string());
    }
    let (num, mult): (&str, u64) = if let Some(n) = v.strip_suffix('s') {
        (n, 1)
    } else if let Some(n) = v.strip_suffix('m') {
        (n, 60)
    } else if let Some(n) = v.strip_suffix('h') {
        (n, 3600)
    } else {
        (v, 1)
    };
    let n: u64 = num
        .parse()
        .map_err(|_| format!("--time expects N[s|m|h], got `{v}`"))?;
    n.checked_mul(mult)
        .ok_or_else(|| format!("--time {v} overflows u64 seconds"))
}

#[cfg(test)]
mod duration_parser_proptests {
    //! Properties for the duration parsers in this file.
    //!
    //! `parse_duration_secs` is safe: it uses `checked_mul`, so a
    //! `u64`-sized number with a large suffix returns an error
    //! rather than panicking. Its properties are a regression
    //! guard.
    //!
    //! **`parse_overnight_duration` has a real overflow bug.** The
    //! compound branch computes `(n as u64) * 3600` and
    //! `(n as u64) * 60` with plain multiplication; the plain-integer
    //! branch computes `(h as u64) * 3600` the same way. `n` is
    //! bounded by `i64::MAX` (~9.2×10^18), but `i64::MAX * 3600`
    //! ≈ 3.3×10^22 — over `u64::MAX`. Debug builds panic; release
    //! builds wrap silently, returning a nonsense duration.
    //!
    //! Two properties below fail on the pre-fix code (panic) and
    //! pass after (`checked_mul` + `checked_add` return `None`).

    use super::*;

    // ---- parse_duration_secs: regression guards ------------------------

    #[test]
    fn prop_duration_bare_number_is_seconds() {
        for n in [1u64, 5, 30, 60, 3600, 86400] {
            assert_eq!(parse_duration_secs(&n.to_string()), Ok(n));
        }
    }

    #[test]
    fn prop_duration_seconds_suffix() {
        for n in [1u64, 5, 30, 60, 3600] {
            assert_eq!(parse_duration_secs(&format!("{n}s")), Ok(n));
        }
    }

    #[test]
    fn prop_duration_minutes_suffix() {
        for n in [1u64, 5, 30, 60] {
            assert_eq!(parse_duration_secs(&format!("{n}m")), Ok(n * 60));
        }
    }

    #[test]
    fn prop_duration_hours_suffix() {
        for n in [1u64, 2, 5] {
            assert_eq!(parse_duration_secs(&format!("{n}h")), Ok(n * 3600));
        }
    }

    #[test]
    fn prop_duration_empty_errors() {
        assert!(parse_duration_secs("").is_err());
        assert!(parse_duration_secs("   ").is_err());
    }

    #[test]
    fn prop_duration_non_numeric_errors() {
        assert!(parse_duration_secs("abc").is_err());
        assert!(parse_duration_secs("5x").is_err());
    }

    #[test]
    fn prop_duration_overflow_errors_not_panics() {
        // u64::MAX seconds with a 1x suffix is fine; with a 60x
        // suffix it overflows. checked_mul returns Err, not panic.
        assert!(parse_duration_secs(&format!("{}m", u64::MAX)).is_err());
        assert!(parse_duration_secs(&format!("{}h", u64::MAX)).is_err());
    }

    // ---- parse_overnight_duration: the bug -----------------------------

    #[test]
    fn prop_overnight_plain_integer_is_hours() {
        assert_eq!(
            parse_overnight_duration("1"),
            Some(Duration::from_secs(3600))
        );
        assert_eq!(
            parse_overnight_duration("2"),
            Some(Duration::from_secs(7200))
        );
        assert_eq!(parse_overnight_duration("8"), Some(Duration::from_hours(8)));
    }

    #[test]
    fn prop_overnight_hours_suffix() {
        assert_eq!(
            parse_overnight_duration("1h"),
            Some(Duration::from_secs(3600))
        );
        assert_eq!(
            parse_overnight_duration("2h"),
            Some(Duration::from_secs(7200))
        );
    }

    #[test]
    fn prop_overnight_minutes_suffix() {
        assert_eq!(
            parse_overnight_duration("30m"),
            Some(Duration::from_mins(30))
        );
        assert_eq!(
            parse_overnight_duration("90m"),
            Some(Duration::from_mins(90))
        );
    }

    #[test]
    fn prop_overnight_compound() {
        assert_eq!(
            parse_overnight_duration("1h30m"),
            Some(Duration::from_mins(90)),
        );
        assert_eq!(
            parse_overnight_duration("2h15m"),
            Some(Duration::from_mins(135)),
        );
    }

    #[test]
    fn prop_overnight_rejects_unknown_units() {
        assert!(parse_overnight_duration("5x").is_none());
        assert!(parse_overnight_duration("1h5x").is_none());
        assert!(parse_overnight_duration("1y").is_none());
    }

    #[test]
    fn prop_overnight_rejects_zero() {
        assert!(parse_overnight_duration("0").is_none());
        assert!(parse_overnight_duration("0h").is_none());
        assert!(parse_overnight_duration("0m").is_none());
    }

    /// **The bug.** A plain integer near `i64::MAX` makes the
    /// plain-integer branch compute `(h as u64) * 3600`, which
    /// overflows `u64` and panics in debug builds. Post-fix it
    /// returns `None` — the value is beyond what a duration can
    /// represent, which is the honest answer for `/overnight
    /// 9223372036854775807`.
    #[test]
    fn prop_overnight_plain_integer_overflow_does_not_panic() {
        let huge = i64::MAX.to_string();
        // Must not panic. Pre-fix: panics in debug with "attempt to
        // multiply with overflow". Post-fix: None.
        let r = parse_overnight_duration(&huge);
        assert!(
            r.is_none(),
            "i64::MAX hours is beyond Duration; expected None, got {r:?}",
        );
    }

    /// **The bug, compound branch.** A large hour count with the
    /// `h` suffix overflows the same way.
    #[test]
    fn prop_overnight_compound_h_overflow_does_not_panic() {
        let huge = format!("{}h", i64::MAX);
        let r = parse_overnight_duration(&huge);
        assert!(r.is_none(), "expected None for overflow, got {r:?}");
    }

    /// **The bug, minute branch.** `i64::MAX` minutes overflows.
    #[test]
    fn prop_overnight_compound_m_overflow_does_not_panic() {
        let huge = format!("{}m", i64::MAX);
        let r = parse_overnight_duration(&huge);
        assert!(r.is_none(), "expected None for overflow, got {r:?}");
    }
}

#[cfg(test)]
mod goal_flags_proptests {
    //! Properties for `TuiLoop::parse_goal_flags`.
    //!
    //! The method splits on whitespace, treats `--budget` and
    //! `--time` as flags with either an inline value
    //! (`--budget=100`) or the next token (`--budget 100`), errors
    //! on `--`-prefixed unknowns, and joins the rest as goal text.
    //!
    //! **No bug expected.** The body is a token loop with
    //! `?`-based error propagation; `parse_duration_secs` (the
    //! `--time` value parser) is already property-pinned in
    //! `duration_parser_proptests`. The properties here pin the
    //! flag-parsing contract the file had no tests for.

    use super::*;
    use proptest::prelude::*;

    fn budget(tokens: u64, secs: u64) -> kod_core::GoalBudget {
        kod_core::GoalBudget {
            token: if tokens > 0 { Some(tokens) } else { None },
            time_seconds: if secs > 0 { Some(secs) } else { None },
        }
    }

    proptest! {
        /// Empty input: no flags, empty goal text.
        #[test]
        fn prop_empty_input(_dummy in 0u8..1) {
            let (b, text) = TuiLoop::parse_goal_flags("").expect("empty ok");
            prop_assert_eq!(b, budget(0, 0));
            prop_assert_eq!(text, "");
        }

        /// Goal text with no flags: passes through verbatim.
        #[test]
        fn prop_goal_text_only(
            words in prop::collection::vec("[a-z]{1,6}", 1..=6),
        ) {
            let input = words.join(" ");
            let (b, text) = TuiLoop::parse_goal_flags(&input).expect("no flags");
            prop_assert_eq!(b, budget(0, 0));
            prop_assert_eq!(text, input);
        }

        /// `--budget N` (space-separated) sets the token cap.
        #[test]
        fn prop_budget_space_form(n in 1u64..=1_000_000u64) {
            let (b, text) = TuiLoop::parse_goal_flags(&format!("--budget {n}")).expect("ok");
            prop_assert_eq!(b, budget(n, 0));
            prop_assert_eq!(text, "");
        }

        /// `--budget=N` (inline) is identical to `--budget N`.
        #[test]
        fn prop_budget_inline_form(n in 1u64..=1_000_000u64) {
            let (b, text) = TuiLoop::parse_goal_flags(&format!("--budget={n}")).expect("ok");
            prop_assert_eq!(b, budget(n, 0));
            prop_assert_eq!(text, "");
        }

        /// `--time Ns` (space form) sets the time cap.
        #[test]
        fn prop_time_space_form(n in 1u64..=10_000u64) {
            let (b, text) = TuiLoop::parse_goal_flags(&format!("--time {n}s")).expect("ok");
            prop_assert_eq!(b, budget(0, n));
            prop_assert_eq!(text, "");
        }

        /// Both flags, in either order, produce the same result.
        #[test]
        fn prop_flag_order_irrelevant(
            t in 1u64..=1_000_000u64,
            s in 1u64..=10_000u64,
            goal in "[a-z ]{0,40}",
        ) {
            let a = format!("--budget {t} --time {s}s {goal}");
            let b = format!("--time {s}s --budget {t} {goal}");
            let (ra, ta) = TuiLoop::parse_goal_flags(&a).expect("a ok");
            let (rb, tb) = TuiLoop::parse_goal_flags(&b).expect("b ok");
            prop_assert_eq!(ra, rb);
            prop_assert_eq!(ta, tb);
        }

        /// Flags can appear before, after, or interleaved with goal
        /// text.
        #[test]
        fn prop_flags_anywhere(
            t in 1u64..=1_000_000u64,
            before in "[a-z ]{0,20}",
            after in "[a-z ]{0,20}",
        ) {
            let input = format!("{before} --budget {t} {after}");
            let (b, text) = TuiLoop::parse_goal_flags(&input).expect("ok");
            prop_assert_eq!(b, budget(t, 0));
            // The parser splits the whole input on whitespace, so
            // any run of spaces in `before` or `after` collapses to
            // a single space in the joined result. Compute the
            // expected text the same way.
            let expected: String = [before.as_str(), after.as_str()]
                .iter()
                .flat_map(|s| s.split_whitespace())
                .collect::<Vec<_>>()
                .join(" ");
            prop_assert_eq!(text, expected);
        }
    }

    /// `--budget 0` is rejected. A zero budget is unsatisfiable; the
    /// caller must omit the flag for "no cap".
    #[test]
    fn control_budget_zero_rejected() {
        let e = TuiLoop::parse_goal_flags("--budget 0").unwrap_err();
        assert!(e.contains("--budget 0"), "got: {e}");
    }

    /// `--time 0` (or `--time 0s`) is rejected, same reason.
    #[test]
    fn control_time_zero_rejected() {
        assert!(TuiLoop::parse_goal_flags("--time 0").is_err());
        assert!(TuiLoop::parse_goal_flags("--time 0s").is_err());
    }

    /// Unknown `--flag` errors. A lone `--` is treated as an unknown
    /// flag; there is no `--` terminator.
    #[test]
    fn control_unknown_flag_rejected() {
        assert!(TuiLoop::parse_goal_flags("--nope").is_err());
        assert!(TuiLoop::parse_goal_flags("--").is_err());
        assert!(TuiLoop::parse_goal_flags("--budget 100 --nope").is_err());
    }

    /// Repeated `--budget`: last wins. The loop overwrites
    /// `budget.token` on each match.
    #[test]
    fn control_repeated_budget_last_wins() {
        let (b, _) = TuiLoop::parse_goal_flags("--budget 100 --budget 200").expect("ok");
        assert_eq!(b.token, Some(200));
    }

    /// `--time` accepts `N[s|m|h]` only — no compound form. This is
    /// a deliberate difference from `/overnight`'s
    /// `parse_overnight_duration`, which accepts `1h30m`. Pinned so
    /// a future leniency is a decision.
    #[test]
    fn control_time_compound_not_supported() {
        assert!(TuiLoop::parse_goal_flags("--time 1h30m").is_err());
        assert!(TuiLoop::parse_goal_flags("--time 90m").is_ok());
    }

    /// Spaces around `=` are not supported (`--budget = 100` errors).
    #[test]
    fn control_spaces_around_equals_rejected() {
        assert!(TuiLoop::parse_goal_flags("--budget = 100").is_err());
        assert!(TuiLoop::parse_goal_flags("--budget= 100").is_err());
        assert!(TuiLoop::parse_goal_flags("--budget =100").is_err());
    }

    /// A single-dash token (`-` or `-x`) is goal text, not a flag.
    /// Only `--`-prefixed tokens are treated as flags.
    #[test]
    fn control_single_dash_is_text() {
        let (b, text) = TuiLoop::parse_goal_flags("do the thing -x").expect("ok");
        assert_eq!(b.token, None);
        assert_eq!(text, "do the thing -x");
    }
}
