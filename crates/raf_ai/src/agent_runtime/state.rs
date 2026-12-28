//! Shared Agent runtime state types: status, activity, events and pending calls.

use crate::chat::ChatMessage;
use raf_core::AgentTaskSnapshot;
use serde_json::Value;
use super::AgentToolResult;

/// Runtime status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentStatus {
    /// Agent finished or not started.
    Done,
    /// Agent finished with non-fatal warnings (for example an unavailable
    /// visual reviewer or a runtime capture without behavior assertions).
    CompletedWithWarnings,
    /// Agent stopped because a deterministic gate or repeated-failure breaker
    /// could not make progress. The reason is in `last_error`.
    Blocked,
    /// Waiting for user to approve/deny tool calls.
    AwaitingApproval,
    /// Waiting for a structured answer to an `ask_user` tool call.
    AwaitingInput,
    /// Waiting for the LLM API response.
    Thinking,
    /// Applying one approved tool call at a time on the editor thread.
    ExecutingTools,
    /// Hit an error.
    Error,
}

/// Lightweight live activity projected by native UI, CLI, and MCP clients.
/// Elapsed time is derived on demand and is not emitted as a task event every
/// second, keeping the shared lifecycle stream bounded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentActivitySnapshot {
    pub status: AgentStatus,
    pub elapsed_seconds: u64,
    pub current_tool: Option<String>,
    pub completed_tools: usize,
    pub pending_tools: usize,
    pub total_tools: usize,
    pub turn: usize,
    pub turn_limit: Option<usize>,
    pub tool_call_limit: Option<usize>,
}

/// Optional harness constraints. All fields are opt-in: the default value is
/// unlimited/no-gate, and the editor maps Settings > AI Providers > Agent >
/// Harness limits (advanced) onto this structure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryCompaction {
    pub max_bytes: usize,
    pub max_messages: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessOptions {
    pub max_turns: Option<usize>,
    pub max_tool_calls: Option<usize>,
    pub max_result_chars: Option<usize>,
    pub history_compaction: Option<HistoryCompaction>,
    /// Optional project-contract character ceiling. None loads the complete
    /// contract and all matching skill bodies.
    pub max_contract_chars: Option<usize>,
    pub strict_evidence_gate: bool,
    pub strict_visual_gate: bool,
    pub strict_build_contract: bool,
    pub repeated_call_guard: bool,
    /// 0 means unlimited retries.
    pub provider_retry_limit: usize,
    /// 0 means unlimited corrective retries for text-serialized tool calls.
    pub text_tool_call_retry_limit: usize,
    pub request_timeout_seconds: u64,
}

impl Default for HarnessOptions {
    fn default() -> Self {
        Self {
            max_turns: None,
            max_tool_calls: None,
            max_result_chars: None,
            history_compaction: None,
            max_contract_chars: None,
            strict_evidence_gate: false,
            strict_visual_gate: false,
            strict_build_contract: false,
            repeated_call_guard: false,
            provider_retry_limit: 0,
            text_tool_call_retry_limit: 0,
            request_timeout_seconds: 1_800,
        }
    }
}

impl AgentStatus {
    /// Whether the agent currently owns the input flow.
    pub fn blocks_input(&self) -> bool {
        matches!(
            self,
            Self::Thinking
                | Self::ExecutingTools
                | Self::AwaitingApproval
                | Self::AwaitingInput
        )
    }

    /// Whether the editor must keep presenting frames without user input.
    /// Awaiting approval blocks submission but is event-driven, so it must not
    /// keep the whole editor in a continuous repaint loop.
    pub fn needs_continuous_frame(&self) -> bool {
        matches!(self, Self::Thinking | Self::ExecutingTools)
    }
}

/// Events emitted for UI observation.
#[derive(Debug, Clone)]
pub enum AgentEvent {
    MessageAdded(ChatMessage),
    ToolCallsRequested(Vec<PendingToolCall>),
    ToolResult { id: String, result: String },
    StatusChanged(AgentStatus, Option<String>),
    TaskProgress(AgentTaskSnapshot),
}

/// A tool call waiting for approval or execution.
#[derive(Debug, Clone)]
pub struct PendingToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
    /// Set when the provider did not return valid JSON for this call. The
    /// request remains visible, but it is never sent to the editor executor.
    pub argument_error: Option<String>,
    pub approved: Option<bool>,
    pub result: Option<String>,
    pub expected_revision: Option<u64>,
    pub review_preview: Option<AgentToolResult>,
}

impl PendingToolCall {
    pub fn new(id: impl Into<String>, name: impl Into<String>, arguments: Value) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            arguments,
            argument_error: None,
            approved: None,
            result: None,
            expected_revision: None,
            review_preview: None,
        }
    }
}

/// One selectable answer offered by an `ask_user` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionOption {
    pub label: String,
    pub value: String,
}

/// A structured question the Agent is waiting on. It is a real tool call, so
/// the provider conversation stays well-formed when the answer resumes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingQuestion {
    pub id: String,
    pub question: String,
    pub reason: Option<String>,
    pub options: Vec<QuestionOption>,
}
