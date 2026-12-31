//! Structured turn-activity state (thinking + tool calls) on KodApp.
//!
//! Groups consecutive non-prose steps within a turn into a single
//! TurnActivityGroup attached to a MessageId, enabling live in-place
//! updates with zero duplicate rows.
use super::{
    GenPhase, KodApp, Message, MessageId, MessageMetadata, MessageRole, ToolExecution, ToolStatus,
    Utc,
};
use serde::{Deserialize, Serialize};
/// Execution status of a single step in the activity rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActivityStatus {
    /// The step is still running.
    Running,
    /// The step finished successfully.
    Completed,
    /// The step finished with an error.
    Failed,
}
/// Kind of step in the activity rail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActivityKind {
    /// A model thinking interval.
    Thinking,
    /// A tool invocation, with its tool name and command/path brief.
    Tool {
        /// The tool's registry name (e.g. `read_file`).
        tool_name: String,
        /// The command or path shown in the rail pill.
        command_or_path: String,
    },
}
/// One step in a turn's activity rail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityStep {
    /// Stable step id (provider call id for tools, `think-N` for thinking).
    pub id: String,
    /// What kind of step this is.
    pub kind: ActivityKind,
    /// Current execution status.
    pub status: ActivityStatus,
    /// Wall-clock duration once the step completed, in milliseconds.
    pub duration_ms: Option<u64>,
    /// Captured tool output, when the step produced one.
    pub output: String,
}
/// A contiguous group of thinking + tool steps rendered as a 1-line pill rail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnActivityGroup {
    /// Ordered steps in the rail.
    pub steps: Vec<ActivityStep>,
    /// Whether the trace drawer is expanded.
    pub expanded: bool,
    /// Index of the selected pill, if any.
    pub selected_pill: Option<usize>,
}
impl TurnActivityGroup {
    /// Create a group seeded with its first step.
    #[must_use]
    pub fn new(first: ActivityStep) -> Self {
        Self {
            steps: vec![first],
            expanded: false,
            selected_pill: None,
        }
    }
    #[must_use]
    pub fn has_error(&self) -> bool {
        self.steps
            .iter()
            .any(|s| s.status == ActivityStatus::Failed)
    }
    #[must_use]
    pub fn running_count(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| s.status == ActivityStatus::Running)
            .count()
    }
}
impl KodApp {
    /// Look up the activity group attached to a message, if any.
    #[must_use]
    pub fn activity_group(&self, msg_id: &MessageId) -> Option<&TurnActivityGroup> {
        self.activity_groups.get(msg_id)
    }
    /// Record or coalesce a Thinking step into the active turn's activity rail.
    pub fn record_thinking_step(&mut self) {
        if !self.generating {
            return;
        }
        self.current_tool = None;
        self.set_phase(GenPhase::Summarizing);
        // Settle any previous running thinking step; coalesce if tail is already Thinking
        if let Some(group_id) = self.active_activity_group_id.clone()
            && let Some(group) = self.activity_groups.get_mut(&group_id)
        {
            if let Some(last) = group.steps.last_mut()
                && last.kind == ActivityKind::Thinking
            {
                last.status = ActivityStatus::Running;
                self.bump_activity_message_rev(&group_id);
                return;
            }
            for step in &mut group.steps {
                if step.kind == ActivityKind::Thinking && step.status == ActivityStatus::Running {
                    step.status = ActivityStatus::Completed;
                }
            }
            let seq = group.steps.len();
            group.steps.push(ActivityStep {
                id: format!("think-{seq}"),
                kind: ActivityKind::Thinking,
                status: ActivityStatus::Running,
                duration_ms: None,
                output: String::new(),
            });
            group.selected_pill = None;
            self.bump_activity_message_rev(&group_id);
            return;
        }
        // Open a new activity group message
        let msg = Message {
            id: MessageId::new(),
            role: MessageRole::Tool,
            content: "[activity]".to_string(),
            timestamp: Utc::now(),
            metadata: MessageMetadata::default(),
            sequence: 0,
        };
        let msg_id = msg.id.clone();
        self.activity_groups.insert(
            msg_id.clone(),
            TurnActivityGroup::new(ActivityStep {
                id: "think-0".to_string(),
                kind: ActivityKind::Thinking,
                status: ActivityStatus::Running,
                duration_ms: None,
                output: String::new(),
            }),
        );
        self.active_activity_group_id = Some(msg_id);
        self.add_message(msg);
    }
    /// Mark any active thinking step in the current rail as completed when prose or a tool starts.
    pub fn settle_active_thinking(&mut self) {
        if let Some(group_id) = self.active_activity_group_id.clone()
            && let Some(group) = self.activity_groups.get_mut(&group_id)
        {
            let mut changed = false;
            for step in &mut group.steps {
                if step.kind == ActivityKind::Thinking && step.status == ActivityStatus::Running {
                    step.status = ActivityStatus::Completed;
                    changed = true;
                }
            }
            if changed {
                self.bump_activity_message_rev(&group_id);
            }
        }
    }
    /// Close the active activity rail when an assistant prose bubble is flushed,
    /// so subsequent tool calls open a new rail below the prose.
    pub fn close_active_activity_group(&mut self) {
        self.settle_active_thinking();
        self.active_activity_group_id = None;
    }
    /// Start or update a tool step inside the active turn's activity rail.
    pub fn start_activity_tool(&mut self, call_id: &str, tool_name: &str) {
        self.settle_active_thinking();
        self.current_tool = Some(tool_name.to_string());
        self.set_phase(GenPhase::ExecutingTool(tool_name.to_string()));
        // If this call_id already exists in a group, refresh in place
        if !call_id.is_empty()
            && let Some(group_id) = self.tool_rows_by_call.get(call_id).cloned()
            && let Some(group) = self.activity_groups.get_mut(&group_id)
            && let Some(step) = group.steps.iter_mut().find(|s| s.id == call_id)
        {
            step.kind = ActivityKind::Tool {
                tool_name: tool_name.to_string(),
                command_or_path: tool_name.to_string(),
            };
            self.bump_activity_message_rev(&group_id);
            return;
        }
        self.push_tool_execution(ToolExecution {
            tool_name: tool_name.to_string(),
            status: ToolStatus::Running,
            start_time: Utc::now(),
            result: None,
        });
        let step = ActivityStep {
            id: call_id.to_string(),
            kind: ActivityKind::Tool {
                tool_name: tool_name.to_string(),
                command_or_path: tool_name.to_string(),
            },
            status: ActivityStatus::Running,
            duration_ms: None,
            output: String::new(),
        };
        if let Some(group_id) = self.active_activity_group_id.clone()
            && let Some(group) = self.activity_groups.get_mut(&group_id)
        {
            group.steps.push(step);
            group.selected_pill = None;
            if !call_id.is_empty() {
                self.tool_rows_by_call
                    .insert(call_id.to_string(), group_id.clone());
            }
            self.bump_activity_message_rev(&group_id);
            return;
        }
        let msg = Message {
            id: MessageId::new(),
            role: MessageRole::Tool,
            content: "[activity]".to_string(),
            timestamp: Utc::now(),
            metadata: MessageMetadata::default(),
            sequence: 0,
        };
        let msg_id = msg.id.clone();
        self.activity_groups
            .insert(msg_id.clone(), TurnActivityGroup::new(step));
        self.active_activity_group_id = Some(msg_id.clone());
        if !call_id.is_empty() {
            self.tool_rows_by_call.insert(call_id.to_string(), msg_id);
        }
        self.add_message(msg);
    }
    /// Update a running tool step's command/path brief in place (upgrades generic icon to Go/Vitest/ESLint).
    pub fn update_activity_tool_args(&mut self, call_id: &str, display: &str) {
        let display = display.trim();
        if display.is_empty() {
            return;
        }
        self.current_tool = Some(display.to_string());
        self.set_phase(GenPhase::ExecutingTool(display.to_string()));
        let target_group = if !call_id.is_empty() {
            self.tool_rows_by_call.get(call_id).cloned()
        } else {
            self.active_activity_group_id.clone()
        };
        if let Some(group_id) = target_group
            && let Some(group) = self.activity_groups.get_mut(&group_id)
        {
            let step_opt = if !call_id.is_empty() {
                group.steps.iter_mut().rev().find(|s| s.id == call_id)
            } else {
                group.steps.iter_mut().rev().find(|s| {
                    matches!(s.kind, ActivityKind::Tool { .. })
                        && s.status == ActivityStatus::Running
                })
            };
            if let Some(step) = step_opt {
                if let ActivityKind::Tool {
                    command_or_path, ..
                } = &mut step.kind
                {
                    *command_or_path = display.to_string();
                }
                self.bump_activity_message_rev(&group_id);
            }
        }
    }
    /// Complete or fail a tool step inside its activity rail.
    pub fn finish_activity_tool(
        &mut self,
        call_id: &str,
        header: &str,
        output: &str,
        duration_ms: Option<u64>,
        failed: bool,
    ) {
        let target_group = if !call_id.is_empty() {
            self.tool_rows_by_call.remove(call_id)
        } else {
            self.active_activity_group_id.clone()
        };
        let Some(group_id) = target_group else {
            return;
        };
        let Some(group) = self.activity_groups.get_mut(&group_id) else {
            return;
        };
        let step_idx = if !call_id.is_empty() {
            group.steps.iter().rposition(|s| s.id == call_id)
        } else {
            group.steps.iter().rposition(|s| {
                matches!(s.kind, ActivityKind::Tool { .. }) && s.status == ActivityStatus::Running
            })
        };
        if let Some(idx) = step_idx {
            let step = &mut group.steps[idx];
            if let ActivityKind::Tool {
                command_or_path, ..
            } = &mut step.kind
                && !header.trim().is_empty()
            {
                *command_or_path = header.trim().to_string();
            }
            step.status = if failed {
                ActivityStatus::Failed
            } else {
                ActivityStatus::Completed
            };
            step.duration_ms = duration_ms;
            step.output = Self::trim_blank_lines(output);
            if failed {
                group.expanded = true;
                group.selected_pill = Some(idx);
            }
            self.bump_activity_message_rev(&group_id);
        }
    }
    /// Toggle expansion on the newest activity group (o key).
    pub fn toggle_newest_activity_group(&mut self) -> bool {
        let target = self
            .messages
            .iter()
            .rev()
            .find(|m| self.activity_groups.contains_key(&m.id))
            .map(|m| m.id.clone());
        if let Some(id) = target
            && let Some(group) = self.activity_groups.get_mut(&id)
        {
            group.expanded = !group.expanded;
            self.bump_activity_message_rev(&id);
            return true;
        }
        false
    }
    /// Cycle selected pill left (-1) or right (1) on the newest activity group ([ / ]).
    pub fn step_newest_activity_pill(&mut self, delta: isize) -> bool {
        let target = self
            .messages
            .iter()
            .rev()
            .find(|m| self.activity_groups.contains_key(&m.id))
            .map(|m| m.id.clone());
        if let Some(id) = target
            && let Some(group) = self.activity_groups.get_mut(&id)
            && !group.steps.is_empty()
        {
            let len = group.steps.len() as isize;
            let cur = group.selected_pill.unwrap_or(group.steps.len() - 1) as isize;
            let next = (cur + delta).rem_euclid(len) as usize;
            group.selected_pill = Some(next);
            group.expanded = true;
            self.bump_activity_message_rev(&id);
            return true;
        }
        false
    }
    /// Update Message.content revision token so RenderCache invalidates cleanly on state change.
    pub(crate) fn bump_activity_message_rev(&mut self, msg_id: &MessageId) {
        if let Some(group) = self.activity_groups.get(msg_id) {
            let rev = format!(
                "[activity:{}:{}:{:?}]",
                group.steps.len(),
                group.expanded,
                group.selected_pill
            );
            let status_sig: String = group
                .steps
                .iter()
                .map(|s| format!("{:?}:{:?}", s.status, s.duration_ms))
                .collect::<Vec<_>>()
                .join(",");
            if let Some(m) = self.messages.iter_mut().find(|m| m.id == *msg_id) {
                m.content = format!("{rev}|{status_sig}");
            }
        }
    }
}
