//! Tool-execution rows on `KodApp`.
//!
//! Extracted from `app/mod.rs` (S9). Covers the lifecycle of a single
//! tool call's rendered row — start / update / complete / fail — plus
//! the expand/collapse state that decides whether its body is shown.
//!
//! Call-id keyed: the engine threads the provider's tool-call id through
//! every marker (protocol v2). The live path delegates to the
//! activity-group API (`start_activity_tool` / `update_activity_tool_args`
//! / `finish_activity_tool` in `activity.rs`), which owns the rendered
//! rows; this module keeps the `tool_executions` ledger (`/stats`) and
//! the `completed_calls` idempotency set.

use super::{GenPhase, KodApp, MessageId, MessageRole, ToolExecution, ToolStatus};

impl KodApp {
    /// Bound on `tool_executions`. A long session can mint hundreds
    /// of thousands of tool rows; `/stats` only shows recent history,
    /// and the ledger's only other use is "is any entry still
    /// Running?", which only the recent tail can answer. 512 is
    /// several sessions' worth of recent calls.
    pub(crate) const TOOL_EXECUTIONS_CAP: usize = 512;

    /// Bound on `completed_calls`. A duplicate `ToolCompleted` /
    /// `ToolFailed` for the same id is only meaningful within the
    /// same engine round (a few hundred calls); 4096 is comfortably
    /// beyond that and keeps the set from growing without limit.
    pub(crate) const COMPLETED_CALLS_CAP: usize = 4096;

    /// Record a call id in `completed_calls`, evicting the oldest if
    /// the cap is reached. The order queue mirrors the set's
    /// insertion order; both are kept in sync.
    fn record_completed_call(&mut self, id: &str) {
        let id = id.to_string();
        if !self.completed_calls.insert(id.clone()) {
            return;
        }
        self.completed_calls_order.push_back(id);
        while self.completed_calls_order.len() > Self::COMPLETED_CALLS_CAP {
            if let Some(old) = self.completed_calls_order.pop_front() {
                self.completed_calls.remove(&old);
            }
        }
    }

    /// Push a tool-execution ledger entry, evicting the oldest if the
    /// cap is reached. A still-Running entry in the eviction window
    /// is settled first (`Failed` with a "evicted" note) so the
    /// running-tool counter stays accurate.
    pub(super) fn push_tool_execution(&mut self, execution: ToolExecution) {
        if self.tool_executions.len() >= Self::TOOL_EXECUTIONS_CAP {
            // Find the oldest non-Running entry to evict. If every
            // entry is Running (pathological), evict the oldest
            // anyway after marking it settled so the counter is
            // honest.
            let evict_idx = self
                .tool_executions
                .iter()
                .position(|e| e.status != ToolStatus::Running)
                .unwrap_or(0);
            if self.tool_executions[evict_idx].status == ToolStatus::Running {
                self.tool_executions[evict_idx].status = ToolStatus::Failed;
                self.tool_executions[evict_idx].result =
                    Some("evicted from the execution ledger at the cap".to_string());
            }
            self.tool_executions.remove(evict_idx);
        }
        self.tool_executions.push(execution);
    }

    /// The name of the currently-running tool.
    #[must_use]
    pub fn current_tool(&self) -> Option<&String> {
        self.current_tool.as_ref()
    }

    /// The tool executions in the current transcript.
    #[must_use]
    pub fn tool_executions(&self) -> &[ToolExecution] {
        &self.tool_executions
    }

    /// Delta §11.4: number of tool rows still showing the live "running…"
    /// placeholder. Used by the status strip to render an aggregate when
    /// more than one call is in flight.
    #[must_use]
    pub fn running_tool_count(&self) -> usize {
        let grouped: usize = self
            .activity_groups
            .values()
            .map(super::activity::TurnActivityGroup::running_count)
            .sum();
        let legacy = self
            .messages
            .iter()
            .filter(|m| {
                !self.activity_groups.contains_key(&m.id)
                    && m.role == MessageRole::Tool
                    && m.content.split_once('\n').map_or("", |x| x.1).trim()
                        == Self::LIVE_TOOL_BODY_PLACEHOLDER
            })
            .count();
        grouped + legacy
    }

    /// Record the start of a tool execution.
    pub fn start_tool_execution(&mut self, id: &str, tool_name: &str) {
        if !id.is_empty() && self.completed_calls.contains(id) {
            return;
        }
        self.start_activity_tool(id, tool_name);
    }

    /// Refresh the live "running …" line with a one-line excerpt of what
    /// the tool is actually doing (`execute_command cargo test …`).
    /// Arrives from the engine after the call's arguments are assembled.
    pub fn update_tool_status(&mut self, id: &str, display: &str) {
        self.update_activity_tool_args(id, display);
    }

    /// Record a tool call completion.
    pub fn complete_tool_execution(&mut self, id: &str, tool_name: &str, result: &str) {
        self.complete_tool_execution_with_duration(id, tool_name, result, None);
    }

    /// Fill the addressed tool row with its result, stamping the header
    /// with wall time when `duration_ms` is present (`header · 1.2s`).
    ///
    /// Idempotent by call id: the task-end fallback for a call the live
    /// done-marker already completed is a no-op.
    pub fn complete_tool_execution_with_duration(
        &mut self,
        id: &str,
        tool_name: &str,
        result: &str,
        duration_ms: Option<u64>,
    ) {
        if !id.is_empty() && self.completed_calls.contains(id) {
            return;
        }
        if let Some(execution) = self.tool_executions.iter_mut().rev().find(|e| {
            e.status == ToolStatus::Running
                && (e.tool_name == tool_name
                    || tool_name.starts_with(&format!("{} ", e.tool_name))
                    || tool_name.contains(&e.tool_name))
        }) {
            execution.status = ToolStatus::Completed;
            execution.result = Some(result.to_string());
        }
        self.current_tool = None;
        self.set_phase(GenPhase::Summarizing);
        let body = Self::trim_blank_lines(result);
        let failed = body.trim_start().starts_with("Error:");
        self.finish_activity_tool(id, tool_name, &body, duration_ms, failed);
        if !id.is_empty() {
            self.record_completed_call(id);
        }
    }

    /// Record a tool call failure.
    pub fn fail_tool_execution(&mut self, id: &str, tool_name: &str, error: &str) {
        if !id.is_empty() && self.completed_calls.contains(id) {
            return;
        }
        if let Some(execution) = self.tool_executions.iter_mut().rev().find(|e| {
            e.status == ToolStatus::Running
                && (e.tool_name == tool_name
                    || tool_name.starts_with(&format!("{} ", e.tool_name))
                    || tool_name.contains(&e.tool_name))
        }) {
            execution.status = ToolStatus::Failed;
            execution.result = Some(error.to_string());
        }
        self.current_tool = None;
        let body = format!("Error: {}", error.trim());
        self.finish_activity_tool(id, tool_name, &body, None, true);
        if !id.is_empty() {
            self.record_completed_call(id);
        }
    }

    /// Toggle expansion of a tool result.
    pub fn toggle_tool_expanded(&mut self, id: &MessageId) -> bool {
        if self.expanded_tools.remove(id) {
            false
        } else {
            self.expanded_tools.insert(id.clone());
            true
        }
    }

    /// True when the tool result is expanded.
    #[must_use]
    pub fn is_tool_expanded(&self, id: &MessageId) -> bool {
        self.expanded_tools.contains(id)
    }

    /// True when tool rows are visible.
    #[must_use]
    pub fn show_tools(&self) -> bool {
        self.show_tools
    }

    /// Toggle tool-row visibility.
    pub fn toggle_show_tools(&mut self) -> bool {
        self.show_tools = !self.show_tools;
        self.show_tools
    }
}
