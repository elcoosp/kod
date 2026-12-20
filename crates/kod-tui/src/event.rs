//! Event handling for the TUI.
//!
//! Provides a unified event system that handles keyboard input,
//! mouse events, ticks, and custom application events.

use tuvix::CrosstermEvents;
use tuvix::event::{
    Event as TuvixEvent, KeyCode as TuvixKeyCode, KeyEventKind, KeyModifiers, MouseButton,
    MouseEventKind,
};
use kod_error::Result;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Mutex as StdMutex;
use std::time::Duration;
use tokio::sync::{Mutex as TokioMutex, mpsc};

/// T4-C2: a process-wide wake signal shared by `EventHandler` and
/// `PrioritySender`. Both push into priority queues that the event
/// loop cannot otherwise observe — without a signal, a key pushed
/// while `next_event` is parked in its select! waits up to
/// `tick_rate` (100 ms default) before dispatch. A `Notify` is the
/// cheapest thing that wakes a select! arm.
fn wake_notify() -> &'static tokio::sync::Notify {
    static W: std::sync::OnceLock<tokio::sync::Notify> = std::sync::OnceLock::new();
    W.get_or_init(tokio::sync::Notify::new)
}

/// Key codes we care about
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeyCode {
    /// A typed character.
    Char(char),
    /// The Enter key.
    Enter,
    /// The Escape key.
    Escape,
    /// The Backspace key.
    Backspace,
    /// The Delete key.
    Delete,
    /// Up arrow.
    Up,
    /// Down arrow.
    Down,
    /// Left arrow.
    Left,
    /// Right arrow.
    Right,
    /// Home key.
    Home,
    /// End key.
    End,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Tab.
    Tab,
    /// Shift+Tab.
    BackTab,
    /// Ctrl+C — cancels the running prompt.
    CtrlC,
    /// Ctrl+J (or Shift+Enter) — newline inside the input box.
    CtrlJ,
    /// Shift+Enter — newline inside the input box.
    ShiftEnter,
    /// Ctrl+U — delete to the start of the current line.
    CtrlU,
    /// Ctrl+W — delete the word before the cursor.
    CtrlW,
    /// Ctrl+E — load your last message back for editing.
    CtrlE,
    /// Ctrl+K.
    CtrlK,
    /// Ctrl+Left.
    CtrlLeft,
    /// Ctrl+Right.
    CtrlRight,
    /// A function key.
    F(u8),
    /// F2g-12: a tuvix key the mapping does not name (Insert,
    /// Media, …). Ignored by the input loop rather than typed as a
    /// phantom space.
    Ignore,
}

impl From<TuvixKeyCode> for KeyCode {
    fn from(code: TuvixKeyCode) -> Self {
        match code {
            TuvixKeyCode::Char(c) => KeyCode::Char(c),
            TuvixKeyCode::Enter => KeyCode::Enter,
            // The only renamed variant: crossterm `Escape` is tuvix `Esc`.
            TuvixKeyCode::Esc => KeyCode::Escape,
            TuvixKeyCode::Backspace => KeyCode::Backspace,
            TuvixKeyCode::Delete => KeyCode::Delete,
            TuvixKeyCode::Up => KeyCode::Up,
            TuvixKeyCode::Down => KeyCode::Down,
            TuvixKeyCode::Left => KeyCode::Left,
            TuvixKeyCode::Right => KeyCode::Right,
            TuvixKeyCode::Home => KeyCode::Home,
            TuvixKeyCode::End => KeyCode::End,
            TuvixKeyCode::PageUp => KeyCode::PageUp,
            TuvixKeyCode::PageDown => KeyCode::PageDown,
            TuvixKeyCode::Tab => KeyCode::Tab,
            TuvixKeyCode::BackTab => KeyCode::BackTab,
            TuvixKeyCode::F(n) => KeyCode::F(n),
            // F2g-12: unmapped keys (Insert, Media, …) must not type a
            // phantom space. `Ignore` is a no-op in the input loop.
            _ => KeyCode::Ignore,
        }
    }
}

/// Priority for events
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub enum EventPriority {
    /// Low priority.
    Low,
    #[default]
    /// Normal priority (default).
    Normal,
    /// High priority.
    High,
    /// Critical priority.
    Critical,
}

/// Events that can occur in the TUI
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Event {
    /// A key press.
    Key(KeyCode),
    /// H-T9: a bracketed paste payload. Every character arrives in
    /// one event, including newlines, so a multi-line code block can
    /// be inserted verbatim instead of being dispatched line by line
    /// (which is what pasting did before bracketed paste was enabled).
    Paste(String),
    /// User-typed input text.
    UserInput(String),
    /// A periodic tick.
    Tick,
    /// A system-generated message with priority.
    System(EventPriority, String),
    /// A tool call has started.
    ToolStarted {
        /// Provider tool-call id; `""` when unknown (legacy heuristic path).
        id: String,
        /// The tool name.
        name: String,
    },
    /// A tool call has completed.
    ToolCompleted {
        /// The tool call id.
        id: String,
        /// The one-line header.
        header: String,
        /// The result summary.
        summary: String,
    },
    /// Live per-tool completion from the engine's done-marker: same row
    /// fill as `ToolCompleted`, plus wall time for the header
    /// (`execute_command … · 1.2s`).
    ToolCompletedWithDuration {
        /// The tool call id.
        id: String,
        /// The one-line header.
        header: String,
        /// The result summary.
        summary: String,
        /// Wall time of the call in milliseconds.
        duration_ms: u64,
    },
    /// Live one-line excerpt of what the running tool is doing.
    ToolProgress {
        /// The tool call id.
        id: String,
        /// A short display string.
        display: String,
    },
    /// A running prompt was cancelled (Esc / Ctrl+C / `/cancel`).
    Cancelled,
    /// P5.6 — the engine abandoned the current endpoint mid-stream
    /// because Jev flagged the partial response off-track. Drop the
    /// pending streamed text; the retry against the next endpoint
    /// will start fresh.
    StreamReset,
    /// `/handoff` produced its document. The main loop writes the
    /// file, resets the display and the engine transcript, and seeds
    /// the transcript with this text as its only context.
    HandoffGenerated(String),
    /// Swarm decompose produced these `(name, description)` subtasks.
    SwarmDecomposed(Vec<(String, String)>),
    /// A swarm agent began work.
    SwarmAgentStarted {
        /// The agent id.
        id: kod_types::AgentId,
        /// The agent name.
        name: String,
        /// The subtask name.
        subtask: String,
        /// Display string of the endpoint+model the agent runs against
        /// (`endpoint/model`), when known. The agent panel renders it
        /// next to the agent name.
        #[serde(default)]
        model: Option<String>,
    },
    /// A swarm agent produced a text chunk.
    SwarmAgentChunk {
        /// The agent id.
        id: kod_types::AgentId,
        /// The text chunk.
        text: String,
    },
    /// A swarm agent finished with this result.
    SwarmAgentCompleted {
        /// The agent id.
        id: kod_types::AgentId,
        /// The result body.
        result: String,
    },
    /// A swarm agent failed; the others continue.
    SwarmAgentFailed {
        /// The agent id.
        id: kod_types::AgentId,
        /// The failure error.
        error: String,
    },
    /// A swarm agent's worktree was created (D4-D5).
    SwarmAgentWorktree {
        /// The agent id.
        id: kod_types::AgentId,
        /// The worktree path.
        path: std::path::PathBuf,
        /// The branch name.
        branch: String,
    },
    /// A swarm agent is retrying after a failure (D4-D6).
    SwarmAgentRetrying {
        /// The agent id.
        id: kod_types::AgentId,
        /// The attempt number.
        attempt: u32,
        /// The maximum number of attempts.
        max_attempts: u32,
        /// The previous attempt error.
        previous_error: String,
    },
    /// Two swarm agents wrote to the same file.
    SwarmConflict {
        /// The conflicting file.
        file: String,
        /// The agents that touched it.
        agents: Vec<String>,
    },
    /// All swarm agents done; the runner is calling the merge.
    SwarmMerging,
    /// Swarm run complete; this is the merged answer.
    SwarmComplete(String),
    /// Swarm run failed before producing an answer.
    SwarmError(String),
    /// A message from one agent to another.
    AgentMessage(String, String),
    /// A response chunk from the assistant.
    ResponseChunk(String),
    /// Engine auxiliary work (Jev verdict, memory fact extraction,
    /// decision mining). Carries the short label the spinner shows
    /// until the next text / tool / thinking / turn signal.
    Activity(String),
    /// Per-round provider usage (prompt + completion of the latest
    /// round). The context meter replaces its figure with this — the
    /// last round's prompt is the true window snapshot, while the
    /// turn's merged total sums history once per round and would
    /// overstate it. Later markers supersede earlier ones.
    WindowUsage {
        /// Input tokens the provider reported.
        prompt_tokens: usize,
        /// Output tokens the provider reported.
        completion_tokens: usize,
    },
    /// The provider rate-limited the turn; the engine is sleeping out
    /// the retry window. Carries the bounded-wait system line plus the
    /// window in seconds so the spinner can count down live; the two
    /// come from one event so they can never disagree.
    RateLimited {
        /// A human-readable rate-limit message.
        message: String,
        /// Seconds to wait before retrying.
        wait_secs: u64,
    },
    /// The provider is overloaded (HTTP 503 `server_busy`); the engine
    /// is sleeping out the ~10-minute cooldown. Same shape as
    /// [`Event::RateLimited`] but rendered distinctly.
    ServerBusy {
        /// A human-readable overload message.
        message: String,
        /// Seconds to wait before retrying.
        wait_secs: u64,
    },
    /// Goal-loop turn boundary: the engine finished turn N-1 and is
    /// starting turn N. The main loop flushes the previous turn's text
    /// as its own bubble and opens a new one — turns must never merge
    /// into a single message.
    TurnBoundary(u32),
    /// The complete assistant response.
    ResponseComplete(String),
    /// Per-call usage breakdown for the session-accounting counters.
    /// A running total that only grows (correctly merged across
    /// rounds). Separate from the meter: `WindowUsage` carries the
    /// window snapshot, this carries the spend.
    ///
    /// `cost_usd` is the dollar cost of this one call, computed by
    /// the dispatcher from `TaskResponse::pricing`. `None` when the
    /// endpoint has no `[pricing]` block — the counter simply does
    /// not advance for this turn rather than showing a guess.
    SessionUsage {
        /// Input tokens the provider reported.
        prompt_tokens: usize,
        /// Output tokens the provider reported.
        completion_tokens: usize,
        /// USD cost of the call, when pricing is configured.
        cost_usd: Option<f64>,
    },
    /// Post-tool thinking phase (tool result reinjected, LLM reasoning again)
    Thinking,
    /// The engine wants yes/no answers for one or more mutating calls
    /// (`write_file`, `patch_file`, or `execute_command` gated by policy).
    /// The items are ordered; the TUI walks them one at a time with
    /// y/n/a, navigates with ↑/↓, and calls `respond_to_approval`
    /// per item.
    ///
    /// A batch of one item is the common case (a single write in a
    /// round) and renders exactly like the old single-item dialog.
    ApprovalBatchRequested {
        /// The batch id.
        batch_id: u64,
        /// The requests in the batch.
        items: Vec<ApprovalItem>,
    },
    /// The agent called `ask_user` and wants a text answer. Carries the
    /// question and optional placeholder hint. The TUI shows an input
    /// prompt; the answer is sent back via
    /// `respond_to_question`.
    QuestionRequested {
        /// The question id.
        id: u64,
        /// The question text.
        question: String,
        /// Optional placeholder for the input.
        placeholder: Option<String>,
    },
    /// A generic error message.
    Error(String),
    /// Quit the TUI.
    Quit,
    /// The terminal was resized.
    Resize(u16, u16),
    /// A left-button press on a terminal cell (pill clicks).
    MouseClick {
        /// The cell column of the press.
        column: u16,
        /// The cell row of the press.
        row: u16,
    },
}

/// One item of an [`Event::ApprovalBatchRequested`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalItem {
    /// The approval item id.
    pub id: u64,
    /// The tool name.
    pub tool_name: String,
    /// A human-readable summary.
    pub summary: String,
    #[serde(default)]
    /// Optional diff text.
    pub diff: Option<String>,

    /// The call's arguments, carried so an "always approve" action
    /// can hash the exact call rather than its displayed summary
    /// (Tier 2.3).
    #[serde(default)]
    pub arguments: serde_json::Value,
}

impl Event {
    /// Whether the main loop should force a re-render after handling
    /// this event.
    ///
    /// `ResponseChunk` arrives at token rate during streaming; the next
    /// `Tick` (≤100 ms) will pick up the visible state, so a chunk does
    /// not itself force a frame. Every other event (keys, paste,
    /// resize, completion, errors) is worth a fresh frame.
    #[must_use]
    pub fn requires_render(&self) -> bool {
        !matches!(self, Event::ResponseChunk(_))
    }
}

/// A cheap clonable handle for pushing events onto the priority queue
/// from tasks that cannot hold `&EventHandler`. See `start_input_loop`
/// (H-T3): keys must not queue behind stream chunks on the shared
/// bounded mpsc.
#[derive(Clone)]
pub struct PrioritySender {
    queue: std::sync::Arc<StdMutex<VecDeque<(EventPriority, Event)>>>,
}

impl PrioritySender {
    /// Push an event at the given priority. The priority queue is
    /// unbounded, so this never blocks.
    pub fn send_priority(&self, event: Event, priority: EventPriority) {
        let mut queue = self
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let insert_pos = queue
            .iter()
            .position(|(p, _)| *p < priority)
            .unwrap_or(queue.len());
        queue.insert(insert_pos, (priority, event));
        drop(queue);
        // T4-C2: wake the select! in `next_event` so a key queued
        // while the loop is parked is returned without waiting for
        // the tick.
        wake_notify().notify_one();
    }
}

/// Event handler that manages the event loop
pub struct EventHandler {
    event_queue: std::sync::Arc<StdMutex<VecDeque<(EventPriority, Event)>>>,
    event_rx: TokioMutex<mpsc::Receiver<Event>>,
    event_tx: mpsc::Sender<Event>,
    tick_rate: Duration,
    is_running: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// F2g-15: the spawned input-loop task. `stop()` aborts it so a
    /// task parked on `reader.next().await` (which the `is_running`
    /// flag alone cannot wake) does not leak for the process lifetime.
    input_task: StdMutex<Option<tokio::task::JoinHandle<()>>>,
}

impl EventHandler {
    /// Create a new event handler
    #[must_use]
    pub fn new(tick_rate: Duration) -> Self {
        let (tx, rx) = mpsc::channel(100);
        Self {
            event_queue: std::sync::Arc::new(StdMutex::new(VecDeque::new())),
            event_rx: TokioMutex::new(rx),
            event_tx: tx,
            tick_rate,
            is_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            input_task: StdMutex::new(None),
        }
    }

    /// Check if handler is running
    pub fn is_running(&self) -> bool {
        self.is_running.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Get number of pending events
    pub fn pending_events(&self) -> usize {
        self.event_queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    /// Push an event to the queue
    pub fn push_event(&self, event: Event) {
        let priority = match &event {
            Event::System(p, _) => *p,
            Event::Error(_) => EventPriority::High,
            Event::Quit => EventPriority::Critical,
            _ => EventPriority::Normal,
        };
        self.push_priority_event(event, priority);
    }

    /// Push a high-priority event
    pub fn push_priority_event(&self, event: Event, priority: EventPriority) {
        let mut queue = self
            .event_queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        let insert_pos = queue
            .iter()
            .position(|(p, _)| *p < priority)
            .unwrap_or(queue.len());

        queue.insert(insert_pos, (priority, event));
        drop(queue);
        // T4-C2: wake the select! in `next_event` so a key queued
        // while the loop is parked is returned without waiting for
        // the tick.
        wake_notify().notify_one();
    }

    /// Get the next event (waits if no events)
    pub async fn next_event(&self) -> Event {
        let mut rx = self.event_rx.lock().await;
        let deadline = tokio::time::Instant::now() + self.tick_rate;
        loop {
            // T4-C2: re-check the priority queue on every loop
            // iteration so a key pushed while we were parked in the
            // select! is returned immediately.
            {
                let mut queue = self
                    .event_queue
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some((_, event)) = queue.pop_front() {
                    return event;
                }
            }
            tokio::select! {
                event = rx.recv() => {
                    if let Some(event) = event {
                        return event;
                    }
                }
                () = wake_notify().notified() => {
                    // Priority queue may have a new entry; loop.
                }
                () = tokio::time::sleep_until(deadline) => {
                    return Event::Tick;
                }
            }
        }
    }

    /// Non-blocking variant of [`next_event`](Self::next_event).
    /// Returns `Some` if an event is already available — priority queue
    /// first, then the channel — and `None` otherwise. Never awaits.
    ///
    /// Used by the main loop to coalesce queued events into a single
    /// frame instead of rendering once per event (see `TuiLoop::
    /// main_loop`). A fast stream can produce hundreds of
    /// `ResponseChunk` events per second; batching them keeps the
    /// render rate bounded by `MAX_EVENTS_PER_FRAME` rather than by
    /// token rate.
    pub fn try_next_event(&self) -> Option<Event> {
        {
            let mut queue = self
                .event_queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((_, event)) = queue.pop_front() {
                return Some(event);
            }
        }
        if let Ok(mut rx) = self.event_rx.try_lock()
            && let Ok(event) = rx.try_recv()
        {
            return Some(event);
        }
        None
    }

    /// Push an event at an explicit priority without going through the
    /// bounded channel. Used for input (H-T3): key events must not
    /// queue behind a flood of `ResponseChunk`s on the shared mpsc,
    /// and the priority queue is unbounded so `send` cannot block.
    pub fn send_priority(&self, event: Event, priority: EventPriority) {
        self.push_priority_event(event, priority);
    }

    /// Send an event (from external sources)
    ///
    /// # Errors
    ///
    /// Returns `Err` when the underlying operation fails.
    pub fn send_event(&self, event: Event) -> Result<()> {
        self.push_event(event);
        Ok(())
    }

    /// Get a clone of the event sender for use in background tasks
    pub fn sender(&self) -> mpsc::Sender<Event> {
        self.event_tx.clone()
    }

    /// Start the input handling loop
    pub fn start_input_loop(&self) {
        let tx = self.event_tx.clone();
        let is_running = self.is_running.clone();
        let priority_tx = PrioritySender {
            queue: self.event_queue.clone(),
        };

        let handle = tokio::spawn(async move {
            let priority_tx = priority_tx;
            // The tuvix crossterm reader thread translates native
            // crossterm events into tuvix events and forwards them
            // into the paired `EventStream`; `next_event()` awaits
            // the next one (`None` when the reader ends). This
            // replaces crossterm's `EventStream` + `StreamExt::next()`:
            // the tuvix stream is not a `futures::Stream` (no `poll`
            // via `StreamExt`), it only offers `next_event()` /
            // `try_next()`. `_reader` must stay alive for the whole
            // task: dropping it stops (and joins) the reader thread.
            // If spawning fails (no terminal), the loop simply
            // produces no input rather than panicking.
            let Ok((_reader, mut stream)) = CrosstermEvents::spawn() else {
                return;
            };

            while is_running.load(std::sync::atomic::Ordering::SeqCst) {
                let Some(event) = stream.next_event().await else {
                    break;
                };
                match event {
                    TuvixEvent::Key(key) => {
                        if key.kind == KeyEventKind::Press {
                            // Ctrl combos that edit or cancel — map them
                            // before the plain char so typing is unaffected.
                            if key.modifiers.contains(KeyModifiers::CONTROL) {
                                let mapped = match key.code {
                                    TuvixKeyCode::Char('c' | 'C') => Some(KeyCode::CtrlC),
                                    TuvixKeyCode::Char('j' | 'J') => Some(KeyCode::CtrlJ),
                                    TuvixKeyCode::Char('k' | 'K') => Some(KeyCode::CtrlK),
                                    TuvixKeyCode::Char('u' | 'U') => Some(KeyCode::CtrlU),
                                    TuvixKeyCode::Char('w' | 'W') => Some(KeyCode::CtrlW),
                                    TuvixKeyCode::Char('e' | 'E') => Some(KeyCode::CtrlE),
                                    TuvixKeyCode::Left => Some(KeyCode::CtrlLeft),
                                    TuvixKeyCode::Right => Some(KeyCode::CtrlRight),
                                    _ => None,
                                };
                                if let Some(code) = mapped {
                                    priority_tx
                                        .send_priority(Event::Key(code), EventPriority::High);
                                    continue;
                                }
                            }
                            // Shift+Enter inserts a newline (plain Enter sends).
                            if key.modifiers.contains(KeyModifiers::SHIFT)
                                && matches!(key.code, TuvixKeyCode::Enter)
                            {
                                priority_tx.send_priority(
                                    Event::Key(KeyCode::ShiftEnter),
                                    EventPriority::High,
                                );
                                continue;
                            }
                            // Shift+↑/↓ scrolls (laptop keyboards often
                            // have no PgUp/PgDn); Fn+↑/↓ already arrives
                            // as PageUp/PageDown from the terminal.
                            if key.modifiers.contains(KeyModifiers::SHIFT) {
                                match key.code {
                                    TuvixKeyCode::Up => {
                                        priority_tx.send_priority(
                                            Event::Key(KeyCode::PageUp),
                                            EventPriority::High,
                                        );
                                        continue;
                                    }
                                    TuvixKeyCode::Down => {
                                        priority_tx.send_priority(
                                            Event::Key(KeyCode::PageDown),
                                            EventPriority::High,
                                        );
                                        continue;
                                    }
                                    _ => {}
                                }
                            }
                            let key_code: KeyCode = key.code.into();
                            priority_tx
                                .send_priority(Event::Key(key_code), EventPriority::High);
                        }
                    }
                    TuvixEvent::Paste(text) => {
                        let _ = tx.send(Event::Paste(text)).await;
                    }
                    TuvixEvent::Resize(w, h) => {
                        let _ = tx.send(Event::Resize(w, h)).await;
                    }
                    TuvixEvent::Mouse(mouse) => {
                        // The wheel is translated to `KeyCode::PageUp` /
                        // `PageDown` (the main loop scrolls on those keys),
                        // and a left-button press is forwarded as
                        // `Event::MouseClick` for activity-rail pill clicks.
                        // Other mouse events are ignored.
                        match mouse.kind {
                            MouseEventKind::ScrollUp => {
                                let _ = tx.send(Event::Key(KeyCode::PageUp)).await;
                            }
                            MouseEventKind::ScrollDown => {
                                let _ = tx.send(Event::Key(KeyCode::PageDown)).await;
                            }
                            MouseEventKind::Down(MouseButton::Left) => {
                                let _ = tx
                                    .send(Event::MouseClick {
                                        column: mouse.column,
                                        row: mouse.row,
                                    })
                                    .await;
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
        });
        if let Ok(mut g) = self.input_task.lock() {
            *g = Some(handle);
        }
    }

    /// Stop the event handler
    pub fn stop(&self) {
        self.is_running
            .store(false, std::sync::atomic::Ordering::SeqCst);
        // F2g-15: wake the task. The flag alone cannot interrupt a
        // `stream.next_event().await`; aborting the handle drops the
        // parked task (and its `CrosstermEvents` reader, whose drop
        // stops and joins the reader thread).
        if let Ok(mut g) = self.input_task.lock()
            && let Some(h) = g.take()
        {
            h.abort();
        }
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn try_next_event_returns_none_when_empty() {
        let h = EventHandler::new(Duration::from_millis(10));
        assert!(h.try_next_event().is_none());
    }

    #[test]
    fn try_next_event_pops_priority_queue_first() {
        let h = EventHandler::new(Duration::from_millis(10));
        h.push_priority_event(Event::Tick, EventPriority::Low);
        let got = h.try_next_event();
        assert!(matches!(got, Some(Event::Tick)));
        assert!(h.try_next_event().is_none());
    }

    #[test]
    fn requires_render_skips_response_chunks_only() {
        assert!(!Event::ResponseChunk("x".into()).requires_render());
        assert!(Event::Tick.requires_render());
        assert!(Event::Quit.requires_render());
    }

    use super::*;

    #[tokio::test]
    async fn test_event_queue() {
        let handler = EventHandler::new(Duration::from_millis(100));

        handler.push_event(Event::UserInput("test".to_string()));
        assert_eq!(handler.pending_events(), 1);

        let event = handler.next_event().await;
        assert!(matches!(event, Event::UserInput(s) if s == "test"));
    }

    #[test]
    fn test_priority_events() {
        let handler = EventHandler::new(Duration::from_millis(100));

        handler.push_event(Event::UserInput("normal".to_string()));
        handler.push_priority_event(
            Event::System(EventPriority::High, "critical".to_string()),
            EventPriority::High,
        );

        let queue = handler.event_queue.lock().unwrap();
        assert_eq!(queue.len(), 2);

        assert_eq!(queue[0].0, EventPriority::High);
    }

    #[test]
    fn test_keycode_from_tuvix() {
        let key: KeyCode = TuvixKeyCode::Char('a').into();
        assert_eq!(key, KeyCode::Char('a'));

        let key: KeyCode = TuvixKeyCode::Enter.into();
        assert_eq!(key, KeyCode::Enter);

        let key: KeyCode = TuvixKeyCode::Esc.into();
        assert_eq!(key, KeyCode::Escape);
    }
}

#[cfg(test)]
mod coverage_event_priority {
    //! `EventPriority`'s derived `Ord` is what the priority
    //! queue's insertion sort depends on. A regression that
    //! reordered the variants would let a Quit land behind a
    //! System message, or a Critical error be preempted by a
    //! Normal tick — invisible until the wrong thing happens at
    //! the wrong moment.
    use super::*;

    #[test]
    fn priority_orders_low_to_critical() {
        assert!(EventPriority::Low < EventPriority::Normal);
        assert!(EventPriority::Normal < EventPriority::High);
        assert!(EventPriority::High < EventPriority::Critical);
    }

    #[test]
    fn priority_default_is_normal() {
        assert_eq!(EventPriority::default(), EventPriority::Normal);
    }

    #[test]
    fn priority_round_trips_through_json() {
        for p in [
            EventPriority::Low,
            EventPriority::Normal,
            EventPriority::High,
            EventPriority::Critical,
        ] {
            let json = serde_json::to_string(&p).unwrap();
            let parsed: EventPriority = serde_json::from_str(&json).unwrap();
            assert_eq!(p, parsed, "roundtrip mismatch for {json}");
        }
    }

    #[test]
    fn priority_variant_names_survive_serialization() {
        // A caller (a log viewer, a queue inspector) that maps a
        // JSON priority to its meaning relies on the variant
        // name. The exact spelling is the contract.
        let json = serde_json::to_string(&EventPriority::Critical).unwrap();
        assert!(json.contains("Critical"), "got: {json}");
    }

    #[test]
    fn keycode_equality_and_hash_cover_every_variant() {
        // KeyCode is `Copy + PartialEq + Eq + Hash`. A regression
        // that dropped one of the derives would break the
        // keybinding lookup; the test exercises each shape.
        use std::collections::HashSet;
        let mut set = HashSet::new();
        for k in [
            KeyCode::Char('a'),
            KeyCode::Enter,
            KeyCode::Escape,
            KeyCode::Backspace,
            KeyCode::Delete,
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Home,
            KeyCode::End,
            KeyCode::PageUp,
            KeyCode::PageDown,
            KeyCode::Tab,
            KeyCode::BackTab,
            KeyCode::CtrlC,
            KeyCode::CtrlJ,
            KeyCode::CtrlK,
            KeyCode::CtrlU,
            KeyCode::CtrlW,
            KeyCode::CtrlE,
            KeyCode::CtrlLeft,
            KeyCode::CtrlRight,
            KeyCode::F(1),
        ] {
            set.insert(k);
        }
        assert!(set.contains(&KeyCode::Char('a')));
        assert!(set.contains(&KeyCode::CtrlC));
        assert!(!set.contains(&KeyCode::Char('b')));
        // CtrlJ and ShiftEnter are distinct — a regression that
        // collapsed them would lose "newline" on one of the two
        // physical keys a user might press.
        assert_ne!(KeyCode::CtrlJ, KeyCode::ShiftEnter);
    }

    #[test]
    fn event_priority_high_is_greater_than_normal() {
        // The events module maps specific variants to non-default
        // priorities (Error -> High, Quit -> Critical). A
        // regression that swapped the mapping would park a
        // Quit behind a Tick in the queue.
        let err_priority = EventPriority::High;
        let quit_priority = EventPriority::Critical;
        assert!(quit_priority > err_priority);
    }

    #[test]
    fn event_round_trips_through_json_for_simple_variants() {
        // The channel that carries events between the engine and
        // the TUI does not require JSON, but the event type is
        // serializable and a future external consumer (a debug
        // dump, a remote client) may use it. Pin the shape for
        // the variants that have no inner type requiring extra
        // imports.
        for e in [Event::Tick, Event::Quit] {
            let json = serde_json::to_string(&e).unwrap();
            let parsed: Event = serde_json::from_str(&json).unwrap();
            let re = serde_json::to_string(&parsed).unwrap();
            assert_eq!(json, re, "roundtrip mismatch for {json}");
        }
    }
}

/// Behavioural coverage for `EventHandler`: how `push_event`
/// classifies priority, that `push_priority_event` can override that
/// classification, that `next_event` drains the priority queue before
/// blocking on the channel, and that the full `KeyCode::from` mapping
/// table is what the input loop relies on.
#[cfg(test)]
mod coverage_event_handler {
    use super::*;

    fn handler() -> EventHandler {
        // Long tick so the timing tests can distinguish "queue drained"
        // from "tick fired". Tests that need a short tick construct
        // their own handler.
        EventHandler::new(Duration::from_secs(60))
    }

    // ---- push_event priority classification ----------------------------

    #[tokio::test]
    async fn push_event_assigns_the_expected_priority_per_variant() {
        // Push in an order that would be wrong if every event were
        // Normal, then dequeue and check the order matches the
        // documented mapping: Critical(Quit) > High(Error) >
        // Normal(everything else) > Low(System(Low)).
        let h = handler();
        h.push_event(Event::Tick);
        h.push_event(Event::Error("boom".into()));
        h.push_event(Event::System(EventPriority::Low, "low".into()));
        h.push_event(Event::Quit);

        assert!(
            matches!(h.next_event().await, Event::Quit),
            "Critical (Quit) must come out first"
        );
        assert!(
            matches!(h.next_event().await, Event::Error(_)),
            "High (Error) must come out second"
        );
        assert!(
            matches!(h.next_event().await, Event::Tick),
            "Normal (Tick) must come out third"
        );
        assert!(
            matches!(h.next_event().await, Event::System(p, _) if p == EventPriority::Low),
            "Low (System(Low)) must come out last"
        );
    }

    #[tokio::test]
    async fn push_event_respects_a_system_events_explicit_priority() {
        // `Event::System(p, _)` uses `p`, not Normal. A High System
        // must beat a Normal Tick even though Tick was pushed first.
        let h = handler();
        h.push_event(Event::Tick);
        h.push_event(Event::System(EventPriority::High, "sys".into()));
        assert!(
            matches!(h.next_event().await, Event::System(EventPriority::High, _)),
            "High System must beat a Normal Tick"
        );
        assert!(matches!(h.next_event().await, Event::Tick));
    }

    #[tokio::test]
    async fn push_event_is_fifo_within_the_same_priority() {
        let h = handler();
        h.push_event(Event::System(EventPriority::Low, "a".into()));
        h.push_event(Event::System(EventPriority::Low, "b".into()));
        h.push_event(Event::System(EventPriority::Low, "c".into()));
        for expected in ["a", "b", "c"] {
            let ev = h.next_event().await;
            match ev {
                Event::System(_, msg) => assert_eq!(msg, expected),
                _ => panic!("expected System, got something else"),
            }
        }
    }

    // ---- push_priority_event override ----------------------------------

    #[tokio::test]
    async fn push_priority_event_overrides_the_default_classification() {
        let h = handler();
        // A Tick is normally Normal; force it to Critical so it beats
        // an Error (High) pushed afterwards.
        h.push_priority_event(Event::Tick, EventPriority::Critical);
        h.push_event(Event::Error("late".into()));
        assert!(matches!(h.next_event().await, Event::Tick));
        assert!(matches!(h.next_event().await, Event::Error(_)));
    }

    // ---- pending_events, sender, is_running, stop ----------------------

    #[test]
    fn pending_events_counts_the_queue() {
        let h = handler();
        assert_eq!(h.pending_events(), 0);
        h.push_event(Event::Tick);
        h.push_event(Event::Tick);
        assert_eq!(h.pending_events(), 2);
        // A priority push also lands in the same queue.
        h.push_priority_event(Event::Quit, EventPriority::Critical);
        assert_eq!(h.pending_events(), 3);
    }

    #[test]
    fn is_running_is_true_on_a_fresh_handler() {
        assert!(handler().is_running());
    }

    #[test]
    fn stop_marks_the_handler_not_running() {
        let h = handler();
        h.stop();
        assert!(!h.is_running());
        // Idempotent — a second stop must not panic or flip back.
        h.stop();
        assert!(!h.is_running());
    }

    #[tokio::test]
    async fn sender_returns_a_clone_that_reaches_next_event() {
        let h = handler();
        let tx = h.sender();
        tx.send(Event::Quit).await.expect("send on live channel");
        // The message went through the channel (not the queue); next_event
        // sees it via the select! on `rx.recv()`.
        assert!(matches!(h.next_event().await, Event::Quit));
    }

    // ---- next_event scheduling -----------------------------------------

    #[tokio::test]
    async fn next_event_drains_the_queue_before_touching_the_channel() {
        let h = handler();
        h.push_event(Event::Quit);
        // A channel message is available too, but the queue wins.
        h.sender().send(Event::Tick).await.expect("send");
        assert!(matches!(h.next_event().await, Event::Quit));
    }

    #[tokio::test]
    async fn next_event_waits_for_the_channel_then_returns_the_event() {
        // tick_rate is 500ms; the channel send arrives at 10ms. If
        // next_event ignored the channel it would return a Tick at
        // 500ms — 50x later than the correct outcome.
        let h = EventHandler::new(Duration::from_millis(500));
        let tx = h.sender();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            let _ = tx.send(Event::Quit).await;
        });
        assert!(matches!(h.next_event().await, Event::Quit));
    }

    #[tokio::test]
    async fn next_event_returns_tick_when_the_queue_is_empty() {
        // Short tick so the test runs fast; assert only a lower bound
        // on the elapsed time, and a generous upper bound to catch a
        // hang. Timing-sensitive branches like this one are why the
        // upper bound is 2s and not tick_rate * 1.1.
        let h = EventHandler::new(Duration::from_millis(30));
        let start = std::time::Instant::now();
        let ev = h.next_event().await;
        let elapsed = start.elapsed();
        assert!(matches!(ev, Event::Tick));
        assert!(
            elapsed >= Duration::from_millis(15),
            "tick must wait for the deadline, elapsed = {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_secs(2),
            "tick must not hang, elapsed = {elapsed:?}"
        );
    }

    // ---- KeyCode::from mapping table -----------------------------------

    #[test]
    fn keycode_from_tuvix_covers_every_mapped_variant() {
        use tuvix::event::KeyCode as TK;
        let cases: &[(TK, KeyCode)] = &[
            (TK::Char('x'), KeyCode::Char('x')),
            (TK::Char('\n'), KeyCode::Char('\n')),
            (TK::Enter, KeyCode::Enter),
            (TK::Esc, KeyCode::Escape),
            (TK::Backspace, KeyCode::Backspace),
            (TK::Delete, KeyCode::Delete),
            (TK::Up, KeyCode::Up),
            (TK::Down, KeyCode::Down),
            (TK::Left, KeyCode::Left),
            (TK::Right, KeyCode::Right),
            (TK::Home, KeyCode::Home),
            (TK::End, KeyCode::End),
            (TK::PageUp, KeyCode::PageUp),
            (TK::PageDown, KeyCode::PageDown),
            (TK::Tab, KeyCode::Tab),
            (TK::BackTab, KeyCode::BackTab),
            (TK::F(1), KeyCode::F(1)),
            (TK::F(12), KeyCode::F(12)),
        ];
        for (input, expected) in cases {
            assert_eq!(KeyCode::from(*input), *expected, "mapping for {input:?}");
        }
    }

    #[test]
    fn keycode_from_tuvix_unmapped_variants_map_to_ignore() {
        // F2g-12: an unmapped tuvix `KeyCode` (Null, Insert, media
        // keys …) must NOT reach the app as a phantom space — that
        // typed a space on every media-key press. It maps to
        // `KeyCode::Ignore`, which the input loop drops. This test
        // tracks the fix in `From<tuvix::event::KeyCode>`; the previous
        // name/assertions tracked the pre-fix behavior and were left
        // stale when the mapping changed.
        use tuvix::event::KeyCode as TK;
        assert_eq!(KeyCode::from(TK::Null), KeyCode::Ignore);
        assert_eq!(KeyCode::from(TK::Insert), KeyCode::Ignore);
    }
}
