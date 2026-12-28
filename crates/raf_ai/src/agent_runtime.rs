//! Agent runtime - planning, tool-calling loop, and event generation.
//!
//! The runtime is non-blocking: HTTP requests run on a background thread
//! so the UI stays responsive. The caller calls `poll()` each frame to
//! advance the state machine.

mod request_history;
mod media;
mod evidence_gate;
mod diagnostics;
mod text_tool_calls;
mod tool_result;
mod state;
use self::evidence_gate::{
    effective_tool_target, visual_evidence_from_result, TurnEvidence, EVIDENCE_GATE_DEMAND,
    MAX_EVIDENCE_GATE_PROMPTS,
};
#[cfg(test)]
use self::evidence_gate::tool_reports_runtime_evidence;
pub use self::state::{
    AgentActivitySnapshot, AgentEvent, AgentStatus, HarnessOptions, HistoryCompaction,
    PendingQuestion, PendingToolCall, QuestionOption,
};
pub use self::tool_result::AgentToolResult;
use self::diagnostics::RunDiagnostics;
use self::media::prepare_media;
use self::text_tool_calls::detect_text_tool_call;
use self::tool_result::truncate_tool_result;
mod visual_completion;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::chat::{ChatMessage, MessageRole, ProviderReasoning};
use crate::chat_media::ImageDeliveryState;
use crate::openai_client::{
    FunctionCall, OpenAiClient, OpenAiConfig, OpenAiMessage, OpenAiTool, StreamDelta, ToolCall,
};
use chrono::Utc;
use raf_core::{AgentTaskEvent, AgentTaskId, AgentTaskManager, AgentTaskSnapshot, AgentTaskStatus};
use serde_json::Value;
use uuid::Uuid;

/// Whether a tool observes state or can mutate the open project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentToolKind {
    Read,
    Mutation,
}

/// Execution policy selected by the editor for the current Agent run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolExecutionMode {
    /// Only native read tools may run.
    Inspect,
    /// Reads run normally; mutations execute against a disposable preview.
    Preview,
    /// Mutations are applied to the active project.
    Apply,
}

/// Executor for tools invoked by the agent.
pub trait ToolExecutor {
    fn revision(&self) -> Option<u64> {
        None
    }
    fn preview_for_review(
        &mut self,
        _id: &str,
        _name: &str,
        _arguments: Value,
    ) -> Option<AgentToolResult> {
        None
    }
    /// An asynchronous tool has started, but has not produced its final result.
    fn is_pending(&self, _call_id: &str) -> bool {
        false
    }

    /// Poll existing work without re-executing the tool or issuing another request.
    fn poll_pending(&mut self, _call_id: &str) -> Option<Result<AgentToolResult, String>> {
        None
    }

    fn kind(&self, _name: &str) -> AgentToolKind {
        AgentToolKind::Mutation
    }

    fn execute(
        &mut self,
        call_id: &str,
        name: &str,
        arguments: Value,
        mode: ToolExecutionMode,
    ) -> Result<AgentToolResult, String>;

    fn describe(&self, name: &str) -> String {
        format!("Execute {}", name)
    }
}

/// Shared cell for passing background-thread results back to the runtime.
struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.0)
    }
}

impl Drop for CancelToken {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

struct PendingResponse {
    image_delivery: Arc<Mutex<Vec<media::PreparedDelivery>>>,
    result: Arc<Mutex<Option<Result<OpenAiMessage, String>>>>,
    stream_rx: mpsc::Receiver<StreamDelta>,
    _cancel: CancelToken,
    _handle: JoinHandle<()>,
    tools: Vec<OpenAiTool>,
    execution_mode: ToolExecutionMode,
}

/// A queued sequence of tool calls that must preserve editor mutation order.
struct PendingToolExecution {
    tools: Vec<OpenAiTool>,
    execution_mode: ToolExecutionMode,
}

/// The Agent runtime with non-blocking design.
pub struct AgentRuntime {
    pub client: OpenAiClient,
    pub messages: Vec<ChatMessage>,
    pub pending_calls: Vec<PendingToolCall>,
    /// Active structured question. It blocks execution until answered or
    /// dismissed and is never persisted as a fake user turn.
    pub pending_question: Option<PendingQuestion>,
    /// First-turn build contract. It is set only by the native Agent panel
    /// after a Hub Build session seeds `.aura_rafi/world/brief.json`.
    pub build_contract: raf_core::agent_contract::BuildContractState,
    pub status: AgentStatus,
    pub last_error: Option<String>,
    pub events: Vec<AgentEvent>,
    max_turns: Option<usize>,
    turn_count: usize,
    /// Optional per-run tool-call budget. `None` is the user-facing
    /// unlimited mode; the turn guard still protects the editor from a
    /// provider that loops forever without producing a final answer.
    max_tool_calls: Option<usize>,
    tool_calls_executed: usize,
    questions_asked: usize,
    max_tool_result_chars: Option<usize>,
    tool_execution_interval: Duration,
    last_tool_execution: Option<Instant>,
    run_started_at: Option<Instant>,
    pending: Option<PendingResponse>,
    pending_tool_execution: Option<PendingToolExecution>,
    /// Ephemeral provider context loaded through a native read tool before a
    /// run starts. It is sent once to the provider and is intentionally not
    /// persisted as a fake chat exchange.
    request_context: Vec<OpenAiMessage>,
    /// Project-scoped PNG evidence produced by observation tools. It is sent
    /// once on the next provider request and never persisted as user content.
    evidence_images: Vec<crate::chat_media::ChatImage>,
    pub image_attachment_limit: Option<usize>,
    pub vision_provider: String,
    pub media_root: Option<std::path::PathBuf>,
    streaming_message_index: Option<usize>,
    message_revision: u64,
    task_manager: AgentTaskManager,
    task_id: Option<AgentTaskId>,
    task_event_cursor: u64,
    review_mutations: bool,
    /// Deterministic completion-gate state for the current run. It is set only
    /// from executed tools and real results, never from model prose.
    turn_mutated_gameplay: bool,
    turn_runtime_evidence: bool,
    turn_runtime_revision: Option<u64>,
    /// True when the current pack advertises a tool that can produce runtime
    /// evidence. Electronics and Inspect packs never set it, so the gate cannot
    /// block a project that cannot execute the runtime.
    runtime_evidence_available: bool,
    /// Bounded number of gate demands already injected into this run.
    evidence_gate_prompts: usize,
    visual_completion: visual_completion::VisualCompletion,
    language: raf_core::Language,
    /// Non-fatal completion warnings accumulated for the current run.
    run_warnings: Vec<String>,
    /// Bounded, redacted provider diagnostics for the current and last run.
    diagnostics: RunDiagnostics,
    /// Corrective retries spent after the provider serialized a tool call as text.
    text_tool_call_retries: usize,
    /// Optional history compaction policy. None sends the complete history.
    history_compaction: Option<HistoryCompaction>,
    /// Optional strict completion gates. Disabled by default.
    strict_evidence_gate: bool,
    strict_visual_gate: bool,
    strict_build_contract: bool,
    /// Optional repeated-call breaker. Disabled by default.
    repeated_call_guard: bool,
    /// 0 means unlimited provider transient retries.
    provider_retry_limit: usize,
    /// 0 means unlimited corrective retries for text-serialized tool calls.
    text_tool_call_retry_limit: usize,
    request_timeout_seconds: u64,
    /// Per-run repeated-call counters keyed by tool, arguments and revision.
    tool_call_counts: HashMap<String, usize>,
    /// True when runtime assertions (expect checks) passed for this revision.
    turn_runtime_assertions: bool,
    /// Last revision reported by the executor during the run.
    last_known_revision: Option<u64>,
}

impl AgentRuntime {
    pub fn new(config: OpenAiConfig) -> Self {
        let mut client = OpenAiClient::new(config);
        client.set_request_timeout_seconds(1_800);
        Self {
            client,
            messages: Vec::new(),
            pending_calls: Vec::new(),
            pending_question: None,
            build_contract: raf_core::agent_contract::BuildContractState::default(),
            status: AgentStatus::Done,
            last_error: None,
            events: Vec::new(),
            max_turns: None,
            turn_count: 0,
            max_tool_calls: None,
            tool_calls_executed: 0,
            questions_asked: 0,
            max_tool_result_chars: None,
            // Give the editor a presentation frame between consecutive
            // scene/asset mutations requested by the model.
            tool_execution_interval: Duration::from_millis(40),
            last_tool_execution: None,
            run_started_at: None,
            pending: None,
            pending_tool_execution: None,
            request_context: Vec::new(),
            evidence_images: Vec::new(),
            image_attachment_limit: None,
            vision_provider: String::new(),
            media_root: None,
            streaming_message_index: None,
            message_revision: 0,
            task_manager: AgentTaskManager::new(),
            task_id: None,
            task_event_cursor: 0,
            review_mutations: false,
            turn_mutated_gameplay: false,
            turn_runtime_evidence: false,
            turn_runtime_revision: None,
            runtime_evidence_available: false,
            evidence_gate_prompts: 0,
            visual_completion: visual_completion::VisualCompletion::default(),
            language: raf_core::Language::default(),
            run_warnings: Vec::new(),
            diagnostics: RunDiagnostics::default(),
            text_tool_call_retries: 0,
            history_compaction: None,
            strict_evidence_gate: false,
            strict_visual_gate: false,
            strict_build_contract: false,
            repeated_call_guard: false,
            provider_retry_limit: 0,
            text_tool_call_retry_limit: 0,
            request_timeout_seconds: 1_800,
            tool_call_counts: HashMap::new(),
            turn_runtime_assertions: false,
            last_known_revision: None,
        }
    }

    pub fn set_language(&mut self, language: raf_core::Language) {
        self.language = language;
    }

    pub fn clear(&mut self) {
        let had_messages = !self.messages.is_empty();
        self.cancel_background();
        self.messages.clear();
        self.pending_calls.clear();
        self.pending_question = None;
        self.build_contract = raf_core::agent_contract::BuildContractState::default();
        self.questions_asked = 0;
        self.status = AgentStatus::Done;
        self.last_error = None;
        self.events.clear();
        self.turn_count = 0;
        self.tool_calls_executed = 0;
        self.last_tool_execution = None;
        self.run_started_at = None;
        self.pending_tool_execution = None;
        self.request_context.clear();
        self.evidence_images.clear();
        self.streaming_message_index = None;
        self.run_warnings.clear();
        self.text_tool_call_retries = 0;
        self.tool_call_counts.clear();
        self.last_known_revision = None;
        self.diagnostics = RunDiagnostics::default();
        self.reset_evidence_gate();
        self.cancel_active_task();
        if had_messages {
            self.bump_message_revision();
        }
    }

    pub fn set_system_prompt(&mut self, prompt: impl Into<String>) {
        let prompt = prompt.into();
        if let Some(first) = self.messages.first_mut() {
            if first.role == MessageRole::System {
                if first.content == prompt {
                    return;
                }
                first.content = prompt;
                self.bump_message_revision();
                return;
            }
        }
        self.messages.insert(0, ChatMessage::system(&prompt));
        self.bump_message_revision();
    }

    /// Seed the next provider request with the result of a native read tool.
    ///
    /// The project snapshot is therefore represented as an actual tool
    /// exchange instead of being duplicated in the system prompt or rendered
    /// as a user-visible chat message. The context is consumed by the first
    /// request of the run and is not persisted in the chat history.
    pub fn set_initial_tool_context(
        &mut self,
        name: impl Into<String>,
        arguments: Value,
        result: AgentToolResult,
    ) {
        let call_id = format!("context-{}", Uuid::new_v4());
        let arguments = serde_json::to_string(&arguments).unwrap_or_else(|_| "{}".to_string());
        let assistant = OpenAiMessage {
            role: "assistant".to_string(),
            content: serde_json::json!(" "),
            tool_calls: Some(vec![ToolCall {
                id: call_id.clone(),
                call_type: "function".to_string(),
                function: FunctionCall {
                    name: name.into(),
                    arguments,
                },
            }]),
            tool_call_id: None,
            reasoning_content: None,
            reasoning: None,
            reasoning_details: Vec::new(),
            finish_reason: None,
        };
        let tool = OpenAiMessage {
            role: "tool".to_string(),
            content: Value::String(result.render(self.max_tool_result_chars)),
            tool_calls: None,
            tool_call_id: Some(call_id),
            reasoning_content: None,
            reasoning: None,
            reasoning_details: Vec::new(),
            finish_reason: None,
        };
        self.request_context = vec![assistant, tool];
    }

    /// Start a new agent run. The user message is added immediately and a
    /// background thread is spawned for the first API call. Returns immediately.
    /// Call `poll()` each frame to advance the state machine.
    pub fn start_run(
        &mut self,
        user_message: impl Into<String>,
        tools: &[OpenAiTool],
        execution_mode: ToolExecutionMode,
    ) {
        self.start_run_with_images(user_message, Vec::new(), tools, execution_mode);
    }

    pub fn start_run_with_images(
        &mut self,
        user_message: impl Into<String>,
        images: Vec<crate::chat_media::ChatImage>,
        tools: &[OpenAiTool],
        execution_mode: ToolExecutionMode,
    ) {
        let content = user_message.into();
        self.cancel_background();
        self.pending_calls.clear();
        self.pending_question = None;
        self.pending_tool_execution = None;
        self.last_error = None;
        self.events.clear();
        self.turn_count = 0;
        self.tool_calls_executed = 0;
        self.questions_asked = 0;
        self.last_tool_execution = None;
        self.run_started_at = Some(Instant::now());
        self.streaming_message_index = None;
        self.evidence_images.clear();
        self.reset_evidence_gate();
        self.run_warnings.clear();
        self.text_tool_call_retries = 0;
        self.tool_call_counts.clear();
        self.last_known_revision = None;
        self.diagnostics
            .begin(&self.client.config.base_url, &self.client.config.model);
        self.start_task();
        self.repair_orphaned_tool_call_history();
        let mut user = ChatMessage::user(&content);
        user.images = images;
        self.push_message(user);
        self.spawn_next_request(tools, execution_mode);
        self.sync_task();
    }

    /// Applies the opt-in harness configuration. Every field defaults to
    /// unlimited/no-gate in [`HarnessOptions::default`].
    pub fn configure_harness(&mut self, options: &HarnessOptions) {
        self.max_turns = options.max_turns.map(|limit| limit.max(1));
        self.max_tool_calls = options.max_tool_calls.map(|limit| limit.max(1));
        self.max_tool_result_chars = options.max_result_chars.map(|limit| limit.max(256));
        self.history_compaction = options.history_compaction.clone();
        self.strict_evidence_gate = options.strict_evidence_gate;
        self.strict_visual_gate = options.strict_visual_gate;
        self.strict_build_contract = options.strict_build_contract;
        self.repeated_call_guard = options.repeated_call_guard;
        self.provider_retry_limit = options.provider_retry_limit;
        self.text_tool_call_retry_limit = options.text_tool_call_retry_limit;
        self.request_timeout_seconds = options.request_timeout_seconds.max(1);
        self.client
            .set_request_timeout_seconds(self.request_timeout_seconds);
    }

    fn reset_evidence_gate(&mut self) {
        self.visual_completion = visual_completion::VisualCompletion::default();
        self.turn_mutated_gameplay = false;
        self.turn_runtime_evidence = false;
        self.turn_runtime_revision = None;
        self.turn_runtime_assertions = false;
        self.runtime_evidence_available = false;
        self.evidence_gate_prompts = 0;
    }

    fn push_run_warning(&mut self, warning: impl Into<String>) {
        let warning = warning.into();
        if !self.run_warnings.iter().any(|existing| existing == &warning) {
            self.run_warnings.push(warning);
        }
    }

    /// Current run warnings. Non-empty after a `CompletedWithWarnings` run.
    pub fn run_warnings(&self) -> &[String] {
        &self.run_warnings
    }

    /// Bounded, redacted provider and harness diagnostics for the current run.
    pub fn diagnostics_snapshot(&self) -> serde_json::Value {
        self.diagnostics.snapshot()
    }

    /// Fold one executed tool outcome into the run's evidence state.
    ///
    /// A new gameplay mutation invalidates earlier evidence: a capture taken
    /// before the last scene change cannot prove the current state.
    fn record_turn_evidence(&mut self, evidence: TurnEvidence) {
        if evidence.mutated_gameplay {
            self.turn_mutated_gameplay = true;
        }
        if evidence.mutated_gameplay || evidence.runtime_rejected {
            self.turn_runtime_evidence = false;
            self.turn_runtime_revision = None;
            self.turn_runtime_assertions = false;
        }
        if evidence.runtime_evidence {
            self.turn_runtime_evidence = true;
            self.turn_runtime_revision = evidence.runtime_revision;
        }
        if evidence.runtime_assertions {
            self.turn_runtime_assertions = true;
        }
    }

    /// Deterministic completion gate for gameplay runs.
    ///
    /// This is not a prompt suggestion. It runs exactly where the runtime
    /// decides Done: the text-only branch of handle_assistant_message, which
    /// is the only real completion boundary. The defensive branch in
    /// execute_next_tool that finishes without a continuation cannot request
    /// another provider turn, so it does not consume the gate.
    ///
    /// It fires only when every condition is real:
    /// - an Apply-mode gameplay/scene/script mutation reported a project change;
    /// - no runtime capture or play/step run produced visual evidence after it;
    /// - the current pack advertises runtime_capture or runtime_control, so the
    ///   demand can actually be executed. Electronics, none-project and
    ///   Inspect-only packs never set that capability, so read-only turns are
    ///   never blocked.
    ///
    /// The demand is bounded by MAX_EVIDENCE_GATE_PROMPTS so a provider that
    /// ignores it cannot loop forever inside the existing turn budget.
    fn evidence_gate(&mut self) -> Option<String> {
        if !self.strict_evidence_gate
            || !self.turn_mutated_gameplay
            || self.turn_runtime_evidence
        {
            return None;
        }
        if !self.runtime_evidence_available
            || self.evidence_gate_prompts >= MAX_EVIDENCE_GATE_PROMPTS
        {
            return None;
        }
        self.evidence_gate_prompts += 1;
        Some(EVIDENCE_GATE_DEMAND.to_string())
    }

    /// Controls the minimum interval between editor-thread tool mutations.
    /// A zero duration is useful for deterministic headless callers.
    pub fn set_tool_execution_interval(&mut self, interval: Duration) {
        self.tool_execution_interval = interval;
    }

    /// Poll the runtime to advance the state machine. Must be called each frame.
    /// `executor` is only needed when tool calls must be executed (active mode).
    /// Returns the current `AgentStatus`.
    pub fn poll(&mut self, executor: Option<&mut dyn ToolExecutor>) -> AgentStatus {
        let status = match self.status {
            AgentStatus::Thinking => self.check_pending(executor),
            AgentStatus::ExecutingTools => self.execute_next_tool(executor),
            AgentStatus::AwaitingApproval
            | AgentStatus::AwaitingInput
            | AgentStatus::Done
            | AgentStatus::CompletedWithWarnings
            | AgentStatus::Blocked
            | AgentStatus::Error => self.status.clone(),
        };
        self.sync_task();
        status
    }

    /// Check if the background thread is done and process the response.
    fn check_pending(&mut self, executor: Option<&mut dyn ToolExecutor>) -> AgentStatus {
        const MAX_DELTAS_PER_POLL: usize = 32;
        if self.pending.is_none() {
            self.status = AgentStatus::Done;
            return AgentStatus::Done;
        }
        let mut stream_ended = false;
        for _ in 0..MAX_DELTAS_PER_POLL {
            match self.pending.as_ref().unwrap().stream_rx.try_recv() {
                Ok(StreamDelta::Text(text)) => self.append_stream_delta(&text),
                Ok(StreamDelta::Reasoning(text)) => self.append_reasoning_delta(&text),
                // The chat runtime keeps its existing approval contract and
                // consumes the completed message, while the real-time Pilot
                // session consumes ready calls before the stream ends.
                Ok(StreamDelta::ToolCallReady(_)) => {}
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    stream_ended = true;
                    break;
                }
            }
        }
        let delivery = self
            .pending
            .as_ref()
            .and_then(|pending| pending.image_delivery.lock().ok())
            .map(|mut receipts| std::mem::take(&mut *receipts))
            .unwrap_or_default();
        self.record_image_delivery(delivery);
        if !stream_ended {
            return AgentStatus::Thinking;
        }
        let pending = self.pending.as_ref().unwrap();

        let result_lock = pending.result.lock().unwrap();
        let result = match result_lock.as_ref() {
            Some(r) => r.clone(),
            None => return AgentStatus::Thinking, // still running
        };
        drop(result_lock);

        // Thread is done; take ownership of the pending data.
        let PendingResponse {
            image_delivery,
            tools,
            execution_mode,
            ..
        } = self.pending.take().unwrap();

        if let Ok(mut receipts) = image_delivery.lock() {
            self.record_image_delivery(std::mem::take(&mut *receipts));
        }
        match result {
            Ok(message) => {
                self.diagnostics.finish_turn(
                    message.finish_reason.as_deref(),
                    message.tool_calls.is_some(),
                );
                self.handle_assistant_message(message, executor, &tools, execution_mode)
            }
            Err(error) => {
                let error = friendly_provider_error(error);
                self.diagnostics.record_http_error(&error);
                self.last_error = Some(error.clone());
                self.status = AgentStatus::Error;
                let error_message = format!("Error: {}", error);
                if let Some(index) = self.streaming_message_index.take() {
                    let updated = if let Some(message) = self.messages.get_mut(index) {
                        message.content = error_message;
                        message.tool_calls = None;
                        message.reasoning = None;
                        true
                    } else {
                        false
                    };
                    if updated {
                        self.bump_message_revision();
                    }
                } else {
                    self.push_message(ChatMessage::assistant(&error_message));
                }
                self.emit(AgentEvent::StatusChanged(AgentStatus::Error, Some(error)));
                AgentStatus::Error
            }
        }
    }

    /// Process an assistant message (text or tool calls).
    fn handle_assistant_message(
        &mut self,
        message: OpenAiMessage,
        executor: Option<&mut dyn ToolExecutor>,
        tools: &[OpenAiTool],
        execution_mode: ToolExecutionMode,
    ) -> AgentStatus {
        let reasoning_text = message
            .reasoning_content
            .clone()
            .or(message.reasoning.clone())
            .unwrap_or_else(|| {
                message
                    .reasoning_details
                    .iter()
                    .filter_map(|detail| {
                        detail
                            .get("text")
                            .or_else(|| detail.get("summary"))
                            .and_then(Value::as_str)
                    })
                    .collect::<Vec<_>>()
                    .join("")
            });
        let completed_reasoning = (!reasoning_text.is_empty()
            || !message.reasoning_details.is_empty())
        .then(|| ProviderReasoning {
            endpoint: self.client.config.base_url.clone(),
            model: self.client.config.model.clone(),
            transport: self.client.config.reasoning_transport(),
            text: reasoning_text,
            details: message.reasoning_details.clone(),
        });
        let text = match &message.content {
            Value::String(text) => text.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };

        if let Some(tool_calls) = message.tool_calls.clone() {
            self.upsert_assistant_message(
                text,
                Some(serde_json::to_value(&tool_calls).unwrap_or_else(|_| serde_json::Value::Null)),
            );
            self.set_last_reasoning(completed_reasoning);

            if let Some(max_tool_calls) = self.max_tool_calls {
                let remaining_calls = max_tool_calls.saturating_sub(self.tool_calls_executed);
                if tool_calls.len() > remaining_calls {
                    let error = format!(
                        "The agent requested {} tool calls, but this run has a remaining budget of {}.",
                        tool_calls.len(),
                        remaining_calls
                    );
                    let requested_calls = tool_calls.len();
                    // Keep the provider conversation well-formed even when the
                    // model proposes a plan larger than the remaining budget.
                    // An assistant tool-call message must be followed by one
                    // tool result per call; otherwise a later "continue" sends
                    // an orphaned tool-call message and providers reject it with
                    // errors such as "tool call result does not follow tool call".
                    self.pending_calls = tool_calls
                        .into_iter()
                        .map(|call| {
                            let mut pending = PendingToolCall::new(
                                call.id,
                                call.function.name,
                                Value::Null,
                            );
                            pending.result = Some(
                                serde_json::json!({
                                    "ok": false,
                                    "summary": "Tool call rejected because the run budget was exceeded.",
                                    "error": {
                                        "code": "tool_call_budget_exceeded",
                                        "message": error.as_str(),
                                        "remaining_calls": remaining_calls,
                                        "requested_calls": requested_calls
                                    }
                                })
                                .to_string(),
                            );
                            pending
                        })
                        .collect();
                    self.flush_pending_as_tool_messages();
                    self.pending_calls.clear();
                    self.last_error = Some(error.clone());
                    self.status = AgentStatus::Error;
                    self.push_message(ChatMessage::assistant(&error));
                    self.emit(AgentEvent::StatusChanged(AgentStatus::Error, Some(error)));
                    return AgentStatus::Error;
                }
            }

            let pending: Vec<PendingToolCall> = tool_calls
                .into_iter()
                .map(
                    |call| match serde_json::from_str(&call.function.arguments) {
                        Ok(arguments) => {
                            PendingToolCall::new(call.id, call.function.name, arguments)
                        }
                        Err(error) => {
                            let mut pending = PendingToolCall::new(
                                call.id,
                                call.function.name,
                                serde_json::Value::Null,
                            );
                            pending.argument_error =
                                Some(format!("Tool arguments are not valid JSON: {error}"));
                            pending
                        }
                    },
                )
                .collect();

            self.pending_calls = pending.clone();
            self.emit(AgentEvent::ToolCallsRequested(pending));

            if executor.is_some() {
                self.begin_tool_execution(tools, execution_mode);
                AgentStatus::ExecutingTools
            } else {
                let error = "No native tool executor is available for this Agent run.".to_string();
                self.last_error = Some(error.clone());
                self.status = AgentStatus::Error;
                self.emit(AgentEvent::StatusChanged(AgentStatus::Error, Some(error)));
                AgentStatus::Error
            }
        } else {
            // The provider may serialize a tool call as plain assistant text
            // (XML envelopes, JSON invocations or vendor markers). Never
            // execute it implicitly and never mark it as a completed answer:
            // record the anomaly, retry once with a corrective system message
            // and stop as Blocked when the provider keeps doing it.
            if let Some(anomaly) = detect_text_tool_call(&text, tools) {
                let excerpt: String = text
                    .chars()
                    .rev()
                    .take(160)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect::<String>()
                    .replace('\n', " ")
                    .replace('\r', " ");
                self.diagnostics
                    .record_anomaly(format!("{anomaly}; tail: {excerpt}"));
                let retry_allowed = self.text_tool_call_retry_limit == 0
                    || self.text_tool_call_retries < self.text_tool_call_retry_limit;
                if retry_allowed {
                    self.text_tool_call_retries += 1;
                    self.discard_streaming_completion();
                    self.push_message(ChatMessage::system(
                        "Your previous response serialized a tool call as plain text and it was NOT executed. Do not print tool names, XML, JSON tool envelopes or provider markers in assistant content. Call tools only through the structured tool-calling interface using the advertised tool schemas.",
                    ));
                    self.spawn_next_request(tools, execution_mode);
                    return self.status.clone();
                }
                self.discard_streaming_completion();
                let error = raf_core::i18n::t("agent.run.text_tool_call_blocked", self.language);
                self.last_error = Some(error.clone());
                self.push_message(ChatMessage::assistant(&error));
                self.status = AgentStatus::Blocked;
                self.emit(AgentEvent::StatusChanged(
                    AgentStatus::Blocked,
                    Some(error),
                ));
                return AgentStatus::Blocked;
            }
            if let (Some(verified), Some(current)) = (
                self.turn_runtime_revision,
                executor.as_ref().and_then(|executor| executor.revision()),
            ) {
                if verified != current {
                    self.turn_runtime_evidence = false;
                    self.turn_runtime_revision = None;
                    self.turn_runtime_assertions = false;
                }
            }
            // Done boundary: the model answered without tool calls. The build
            // contract is checked first: missing required tools keep the run
            // alive with a bounded demand, independent of model prose.
            let language = self.language;
            if let Some(demand) = (self.strict_build_contract
                && execution_mode == ToolExecutionMode::Apply)
                .then(|| self.build_contract.gate_demand(language))
                .flatten()
            {
                self.discard_streaming_completion();
                self.push_message(ChatMessage::system(&demand));
                self.spawn_next_request(tools, execution_mode);
                return self.status.clone();
            }
            if self.strict_build_contract
                && execution_mode == ToolExecutionMode::Apply
                && self.build_contract.is_active()
                && !self.build_contract.is_complete()
            {
                self.discard_streaming_completion();
                let error = raf_core::i18n::t("agent.contract.incomplete", self.language);
                self.last_error = Some(error.clone());
                self.status = AgentStatus::Blocked;
                self.emit(AgentEvent::StatusChanged(
                    AgentStatus::Blocked,
                    Some(error),
                ));
                return AgentStatus::Blocked;
            }
            // A run that changed gameplay state without runtime evidence may
            // not finish here; the gate injects one deterministic demand and
            // keeps the same tool pack, so the model can still capture and
            // inspect.
            if let Some(demand) = self.evidence_gate() {
                self.discard_streaming_completion();
                self.push_message(ChatMessage::system(&demand));
                self.spawn_next_request(tools, execution_mode);
                return self.status.clone();
            }
            if self.strict_evidence_gate
                && self.turn_mutated_gameplay
                && !self.turn_runtime_evidence
                && self.evidence_gate_prompts > 0
            {
                self.discard_streaming_completion();
                let error = raf_core::i18n::t("agent.run.runtime_evidence_blocked", self.language);
                self.last_error = Some(error.clone());
                self.push_message(ChatMessage::assistant(&error));
                self.status = AgentStatus::Blocked;
                self.emit(AgentEvent::StatusChanged(
                    AgentStatus::Blocked,
                    Some(error),
                ));
                return AgentStatus::Blocked;
            }
            if self.strict_visual_gate {
                match self
                    .visual_completion
                    .completion(executor.as_ref().and_then(|e| e.revision()))
                {
                    visual_completion::Decision::Ready => {}
                    visual_completion::Decision::ReadyUnverified => {
                        let warning =
                            raf_core::i18n::t("agent.visual.unverified_warning", self.language);
                        self.push_run_warning(warning);
                    }
                    visual_completion::Decision::Demand(demand) => {
                        self.discard_streaming_completion();
                        self.push_message(ChatMessage::system(demand));
                        self.spawn_next_request(tools, execution_mode);
                        return self.status.clone();
                    }
                    visual_completion::Decision::Unverified => {
                        self.discard_streaming_completion();
                        let error =
                            raf_core::i18n::t("app.agent_visual_unverified", self.language);
                        self.last_error = Some(error.clone());
                        self.push_message(ChatMessage::assistant(&error));
                        self.status = AgentStatus::Blocked;
                        self.emit(AgentEvent::StatusChanged(
                            AgentStatus::Blocked,
                            Some(error),
                        ));
                        return AgentStatus::Blocked;
                    }
                }
            }
            if self.strict_evidence_gate
                && self.turn_mutated_gameplay
                && self.turn_runtime_evidence
                && !self.turn_runtime_assertions
            {
                let warning =
                    raf_core::i18n::t("agent.runtime.capture_only_warning", self.language);
                self.push_run_warning(warning);
            }
            self.upsert_assistant_message(text, None);
            self.set_last_reasoning(completed_reasoning);
            let final_status = if self.run_warnings.is_empty() {
                AgentStatus::Done
            } else {
                AgentStatus::CompletedWithWarnings
            };
            self.status = final_status.clone();
            let detail = (!self.run_warnings.is_empty()).then(|| self.run_warnings.join(" | "));
            self.emit(AgentEvent::StatusChanged(final_status.clone(), detail));
            final_status
        }
    }

    /// Spawn a background thread for the next API request.
    fn spawn_next_request(&mut self, tools: &[OpenAiTool], execution_mode: ToolExecutionMode) {
        // Only a pack that can actually execute the runtime may be asked for
        // runtime evidence. Game packs advertise these tools; Electronics,
        // none-project and Inspect-only turns do not.
        self.runtime_evidence_available = tools.iter().any(|tool| {
            matches!(
                tool.function.name.as_str(),
                "runtime_capture" | "runtime_control"
            )
        });
        self.turn_count += 1;
        if let Some(max_turns) = self.max_turns {
            if self.turn_count > max_turns {
                let error =
                    raf_core::i18n::t("agent.run.turn_limit_blocked", self.language).replace(
                        "{limit}",
                        &max_turns.to_string(),
                    );
                self.last_error = Some(error.clone());
                self.push_message(ChatMessage::assistant(&error));
                self.status = AgentStatus::Blocked;
                self.emit(AgentEvent::StatusChanged(
                    AgentStatus::Blocked,
                    Some(error),
                ));
                return;
            }
        }
        self.diagnostics.start_turn();

        let history =
            request_history::provider_history(&self.messages, self.history_compaction.as_ref());
        let mut openai_messages: Vec<OpenAiMessage> = history
            .iter()
            .map(|&index| {
                let message = &self.messages[index];
                let mut outbound = message_to_openai(message);
                if message.reasoning.as_ref().is_some_and(|reasoning| {
                    reasoning.endpoint != self.client.config.base_url
                        || reasoning.model != self.client.config.model
                        || reasoning.transport != self.client.config.reasoning_transport()
                }) {
                    outbound.reasoning_content = None;
                    outbound.reasoning = None;
                    outbound.reasoning_details.clear();
                }
                outbound
            })
            .collect();
        openai_messages.extend(std::mem::take(&mut self.request_context));
        if self.client.is_deepseek() && !tools.is_empty() {
            for message in &mut openai_messages {
                if message.role == "assistant" && message.reasoning_content.is_none() {
                    message.reasoning_content = Some(String::new());
                }
            }
        }

        let client = self.client.clone();
        let media_root = self.media_root.clone();
        let vision_scope = crate::model_capabilities::vision_scope(
            &self.vision_provider,
            &client.config.base_url,
            if client.config.chatgpt_plan { "account-responses" } else { "chat-completions" },
            &client.config.model,
        );
        let limit = self.image_attachment_limit;
        let last_images = crate::chat_media::latest_user_images(&self.messages)
            .and_then(|(index, images)| history.binary_search(&index).ok().map(|outbound| (outbound, images)));
        let evidence_images = std::mem::take(&mut self.evidence_images);
        let provider_retry_limit = self.provider_retry_limit;
        let image_delivery = Arc::new(Mutex::new(Vec::new()));
        let delivery_worker = Arc::clone(&image_delivery);
        let result = Arc::new(Mutex::new(None));
        let result_clone = result.clone();
        let (stream_tx, stream_rx) = mpsc::sync_channel(128);
        let tools_owned = tools.to_vec();
        let cancel = CancelToken::new();
        let cancelled = cancel.flag();

        let handle = std::thread::Builder::new()
            .name("agent-api-call".into())
            .spawn(move || {
                if let Some(root) = media_root.as_deref() {
                    crate::model_capabilities::load_project_observations(root);
                }
                let vision_allowed = crate::model_capabilities::vision_support_for(
                    &vision_scope, &client.config.model,
                ).allows_attempt();
                let mut delivery = prepare_media(
                    &mut openai_messages, media_root.as_deref(), last_images,
                    evidence_images, vision_allowed, limit,
                );
                let request = |messages: &[OpenAiMessage], delivery: &[media::PreparedDelivery], emitted: &mut bool| {
                    if client.config.streaming || client.config.chatgpt_plan {
                        client.chat_stream_with_reasoning(messages, Some(&tools_owned), |delta| {
                            if !*emitted && matches!(&delta, StreamDelta::Text(text) | StreamDelta::Reasoning(text) if !text.is_empty()) {
                                *emitted = true;
                                if let Ok(mut receipts) = delivery_worker.lock() {
                                    *receipts = delivery.to_vec();
                                }
                            }
                            let _ = stream_tx.send(delta);
                        })
                    } else {
                        client.chat(messages, Some(&tools_owned))
                    }
                };
                let mut emitted_output = false;
                let mut response = request(&openai_messages, &delivery, &mut emitted_output);
                // Transient provider failures (rate limits, gateway errors and
                // timeouts) are retried before the task is marked failed. Never
                // retry after streamed text: that would duplicate visible output.
                let mut transient_attempts = 0usize;
                while response.is_err()
                    && !emitted_output
                    && !cancelled.load(Ordering::Relaxed)
                    && (provider_retry_limit == 0 || transient_attempts < provider_retry_limit)
                {
                    let transient = response
                        .as_ref()
                        .err()
                        .is_some_and(|error| is_transient_provider_error(error));
                    if !transient {
                        break;
                    }
                    transient_attempts += 1;
                    let delay = 500u64.saturating_mul(transient_attempts.min(10) as u64);
                    let mut waited = 0u64;
                    while waited < delay && !cancelled.load(Ordering::Relaxed) {
                        let step = (delay - waited).min(100);
                        std::thread::sleep(std::time::Duration::from_millis(step));
                        waited += step;
                    }
                    if cancelled.load(Ordering::Relaxed) {
                        break;
                    }
                    response = request(&openai_messages, &delivery, &mut emitted_output);
                }
                loop {
                    let Err(error) = &response else { break };
                    if emitted_output
                        || !media::retry_with_fewer_images(
                            error,
                            &mut openai_messages,
                            &mut delivery,
                        )
                    {
                        break;
                    }
                    response = request(&openai_messages, &delivery, &mut emitted_output);
                }
                // A provider can reject an image even when the local family
                // heuristic or catalog metadata said otherwise. Retry once
                // without pixels and learn the capability, instead of failing
                // the whole task.
                if let Err(error) = &response {
                    if !emitted_output && crate::model_capabilities::is_image_rejection(error)
                        && strip_image_parts(&mut openai_messages) {
                        if let Some(root) = media_root.as_deref() {
                            crate::model_capabilities::mark_project_observed_text_only(
                                root,
                                &vision_scope,
                            );
                        } else {
                            crate::model_capabilities::mark_observed_text_only(
                                &vision_scope,
                            );
                        }
                        for (_, receipt) in &mut delivery {
                            if receipt.state == ImageDeliveryState::Sent {
                                receipt.state = ImageDeliveryState::Rejected;
                            }
                        }
                        response = request(&openai_messages, &delivery, &mut emitted_output);
                    }
                }
                if response.is_err() && !emitted_output {
                    delivery.retain(|(_, receipt)| receipt.state != ImageDeliveryState::Sent);
                }
                if let Ok(mut receipts) = delivery_worker.lock() {
                    *receipts = delivery;
                }
                *result_clone.lock().unwrap() = Some(response);
            })
            .expect("failed to spawn agent api thread");

        self.pending = Some(PendingResponse {
            image_delivery,
            result,
            stream_rx,
            _cancel: cancel,
            _handle: handle,
            tools: tools.to_vec(),
            execution_mode,
        });
        self.status = AgentStatus::Thinking;
    }

    fn record_image_delivery(&mut self, delivery: Vec<media::PreparedDelivery>) {
        if delivery.is_empty() {
            return;
        }
        let latest_user = self.messages.iter().rposition(|message| message.role == MessageRole::User);
        for (source, receipt) in delivery {
            let target = if source == MessageRole::User {
                latest_user.filter(|&index| self.messages[index].images.iter().any(|image| image.file == receipt.image.file))
            } else {
                self.messages.iter().rposition(|message| {
                    message.role == MessageRole::Tool && message.content.contains(&receipt.image.file)
                })
            };
            if let Some(index) = target {
                let receipts = &mut self.messages[index].image_delivery;
                receipts.retain(|item| item.image.file != receipt.image.file);
                receipts.push(receipt);
            }
        }
        self.bump_message_revision();
    }

    /// Queue bounded visual evidence for the next provider request. Returns the
    /// files that did not fit so the tool result can report the eviction instead
    /// of silently dropping evidence.
    fn enqueue_evidence_images(
        &mut self,
        images: Vec<crate::chat_media::ChatImage>,
    ) -> Vec<String> {
        let mut evicted = Vec::new();
        for image in images {
            if self
                .evidence_images
                .iter()
                .any(|existing| existing.file == image.file)
            {
                continue;
            }
            if self.evidence_images.len() >= crate::chat_media::MAX_IMAGES {
                evicted.push(image.file);
                continue;
            }
            self.evidence_images.push(image);
        }
        evicted
    }

    /// Cancel any running background request.
    fn cancel_background(&mut self) {
        self.pending.take();
    }

    /// Approve pending tool calls and continue the run.
    /// Returns the new status; call `poll()` next frame to continue.
    pub fn approve_pending(&mut self, tools: &[OpenAiTool], _executor: &mut dyn ToolExecutor) {
        if self.status != AgentStatus::AwaitingApproval {
            return;
        }
        for call in &mut self.pending_calls {
            call.approved = Some(true);
        }
        self.begin_tool_execution(tools, ToolExecutionMode::Apply);
    }

    /// Deny pending tool calls and continue the run.
    pub fn deny_pending(
        &mut self,
        reason: impl Into<String>,
        tools: &[OpenAiTool],
        _executor: &mut dyn ToolExecutor,
    ) {
        if self.status != AgentStatus::AwaitingApproval {
            return;
        }
        let reason = reason.into();
        for call in &mut self.pending_calls {
            call.approved = Some(false);
            call.result = Some(reason.clone());
        }
        self.flush_pending_as_tool_messages();
        self.pending_calls.clear();
        self.spawn_next_request(tools, ToolExecutionMode::Inspect);
    }

    /// Resumes the paused `ask_user` call with the selected value. Returns
    /// false when no question is active or the call no longer exists.
    pub fn set_build_contract_state(
        &mut self,
        state: raf_core::agent_contract::BuildContractState,
    ) {
        self.build_contract = state;
    }

    pub fn has_build_contract(&self) -> bool {
        self.build_contract.is_active()
    }

    pub fn build_contract_prompt(&self, language: raf_core::Language) -> Option<String> {
        self.build_contract.prompt(language)
    }

    pub fn build_contract_checklist(&self) -> Vec<raf_core::agent_contract::ChecklistItem> {
        self.build_contract.checklist()
    }

    pub fn answer_question(&mut self, value: impl Into<String>) -> bool {
        let Some(question) = self.pending_question.take() else {
            return false;
        };
        let id = question.id.clone();
        let max_chars = self.max_tool_result_chars;
        let result = serde_json::json!({
            "ok": true,
            "summary": "The user answered the question.",
            "data": {
                "question": question.question,
                "answer": value.into(),
            }
        });
        self.complete_question(&id, result, max_chars);
        true
    }

    /// Dismisses the active question and lets the run continue with the
    /// structured "user dismissed" tool result.
    pub fn dismiss_question(&mut self) -> bool {
        let Some(question) = self.pending_question.take() else {
            return false;
        };
        let id = question.id.clone();
        let max_chars = self.max_tool_result_chars;
        let result = serde_json::json!({
            "ok": false,
            "summary": "The user dismissed the question.",
            "data": {"question": question.question}
        });
        self.complete_question(&id, result, max_chars);
        true
    }

    fn complete_question(&mut self, id: &str, result: Value, max_chars: Option<usize>) {
        let text = match max_chars {
            Some(limit) => truncate_tool_result(result.to_string(), limit),
            None => result.to_string(),
        };
        if let Some(call) = self.pending_calls.iter_mut().find(|call| call.id == id) {
            call.result = Some(text.clone());
        }
        self.emit(AgentEvent::ToolResult {
            id: id.to_string(),
            result: text,
        });
        if self.pending_calls.iter().any(|call| call.result.is_none()) {
            self.status = AgentStatus::ExecutingTools;
            self.emit(AgentEvent::StatusChanged(AgentStatus::ExecutingTools, None));
            self.sync_task();
            return;
        }
        let Some(continuation) = self.pending_tool_execution.take() else {
            self.status = AgentStatus::Done;
            self.emit(AgentEvent::StatusChanged(AgentStatus::Done, None));
            self.sync_task();
            return;
        };
        self.flush_pending_as_tool_messages();
        self.pending_calls.clear();
        self.spawn_next_request(&continuation.tools, continuation.execution_mode);
        self.sync_task();
    }

    pub fn cancel(&mut self) {
        self.cancel_with_summary(true);
    }

    fn cancel_with_summary(&mut self, with_summary: bool) {
        if with_summary && (self.turn_count > 0 || self.tool_calls_executed > 0) {
            let summary = raf_core::i18n::t("agent.run.cancelled_summary", self.language)
                .replace("{steps}", &self.tool_calls_executed.to_string())
                .replace(
                    "{revision}",
                    &self.last_known_revision.unwrap_or_default().to_string(),
                );
            self.push_message(ChatMessage::assistant(&summary));
        }
        self.cancel_background();
        self.pending_calls.clear();
        self.pending_question = None;
        self.pending_tool_execution = None;
        self.request_context.clear();
        self.status = AgentStatus::Done;
        self.turn_count = 0;
        self.tool_calls_executed = 0;
        self.last_tool_execution = None;
        self.run_started_at = None;
        self.streaming_message_index = None;
        self.reset_evidence_gate();
        self.cancel_active_task();
        self.sync_task_events();
    }

    /// Close the interrupted tool exchange before a replacement prompt.
    /// The host must wait for any started tool and its save receipt first.
    pub fn redirect_at_boundary(&mut self) {
        if !self.pending_calls.is_empty() {
            for call in &mut self.pending_calls {
                if call.result.is_none() {
                    call.result = Some(serde_json::json!({
                        "ok": false,
                        "summary": "Superseded by the user's correction."
                    }).to_string());
                }
            }
            self.flush_pending_as_tool_messages();
        }
        // Keep any already streamed reply as part of the conversation.
        self.cancel_with_summary(false);
    }

    pub fn set_review_mutations(&mut self, required: bool) {
        self.review_mutations = required;
        // Disabling review must also release an already suspended queue.
        // Discard only unapproved review snapshots; explicit decisions retain
        // their revision guard and denied operations remain denied.
        if !required && self.status == AgentStatus::AwaitingApproval {
            for call in &mut self.pending_calls {
                if call.result.is_none() && call.approved.is_none() {
                    call.expected_revision = None;
                    call.review_preview = None;
                }
            }
            self.status = AgentStatus::ExecutingTools;
            self.emit(AgentEvent::StatusChanged(AgentStatus::ExecutingTools, None));
            self.sync_task();
        }
    }

    /// Resume the retained operation queue after one scoped decision.
    pub fn decide_call(&mut self, id: &str, approved: bool) {
        if let Some(call) = self
            .pending_calls
            .iter_mut()
            .find(|call| call.id == id && call.result.is_none())
        {
            call.approved = Some(approved);
            if self.status == AgentStatus::AwaitingApproval {
                self.status = AgentStatus::ExecutingTools;
                self.emit(AgentEvent::StatusChanged(AgentStatus::ExecutingTools, None));
            }
        }
    }

    fn append_stream_delta(&mut self, delta: &str) {
        if delta.is_empty() {
            return;
        }
        let index = if let Some(index) = self.streaming_message_index {
            index
        } else {
            self.push_message(ChatMessage::assistant(""));
            let index = self.messages.len().saturating_sub(1);
            self.streaming_message_index = Some(index);
            index
        };
        let changed = if let Some(message) = self.messages.get_mut(index) {
            message.content.push_str(delta);
            true
        } else {
            false
        };
        if changed {
            self.bump_message_revision();
        }
    }

    fn append_reasoning_delta(&mut self, delta: &str) {
        if delta.is_empty() {
            return;
        }
        let index = if let Some(index) = self.streaming_message_index {
            index
        } else {
            self.push_message(ChatMessage::assistant(""));
            let index = self.messages.len().saturating_sub(1);
            self.streaming_message_index = Some(index);
            index
        };
        if let Some(message) = self.messages.get_mut(index) {
            let reasoning = message.reasoning.get_or_insert_with(|| ProviderReasoning {
                endpoint: self.client.config.base_url.clone(),
                model: self.client.config.model.clone(),
                transport: self.client.config.reasoning_transport(),
                text: String::new(),
                details: Vec::new(),
            });
            reasoning.text.push_str(delta);
            self.bump_message_revision();
        }
    }

    fn set_last_reasoning(&mut self, reasoning: Option<ProviderReasoning>) {
        if let Some(message) = self.messages.last_mut() {
            if message.role == MessageRole::Assistant && message.reasoning != reasoning {
                message.reasoning = reasoning;
                self.bump_message_revision();
            }
        }
    }

    fn upsert_assistant_message(&mut self, text: String, tool_calls: Option<Value>) {
        if let Some(index) = self.streaming_message_index.take() {
            if index < self.messages.len() {
                let changed = {
                    let message = &mut self.messages[index];
                    let changed = message.content != text || message.tool_calls != tool_calls;
                    message.content = text;
                    message.tool_calls = tool_calls;
                    changed
                };
                if changed {
                    self.bump_message_revision();
                }
                return;
            }
        }

        self.push_message(ChatMessage {
            id: Uuid::new_v4(),
            role: MessageRole::Assistant,
            content: text,
            images: Vec::new(),
            image_delivery: Vec::new(),
            reasoning: None,
            timestamp: Utc::now(),
            tool_calls,
        });
    }

    fn discard_streaming_completion(&mut self) {
        if let Some(index) = self.streaming_message_index.take() {
            if self
                .messages
                .get(index)
                .is_some_and(|message| message.role == MessageRole::Assistant)
            {
                self.messages.remove(index);
                self.bump_message_revision();
            }
        }
    }

    fn begin_tool_execution(&mut self, tools: &[OpenAiTool], execution_mode: ToolExecutionMode) {
        self.pending_tool_execution = Some(PendingToolExecution {
            tools: tools.to_vec(),
            execution_mode,
        });
        self.last_tool_execution = None;
        self.status = AgentStatus::ExecutingTools;
        self.emit(AgentEvent::StatusChanged(AgentStatus::ExecutingTools, None));
    }

    /// Executes at most one tool call per scheduling interval so scene
    /// mutations cannot monopolize consecutive UI frames. Calls remain
    /// ordered because they share the editor executor.
    fn execute_next_tool(&mut self, executor: Option<&mut dyn ToolExecutor>) -> AgentStatus {
        let Some(executor) = executor else {
            let error = "No tool executor is available for queued agent work.".to_string();
            self.last_error = Some(error.clone());
            self.status = AgentStatus::Error;
            self.emit(AgentEvent::StatusChanged(AgentStatus::Error, Some(error)));
            return AgentStatus::Error;
        };

        if self
            .last_tool_execution
            .is_some_and(|last| last.elapsed() < self.tool_execution_interval)
        {
            return AgentStatus::ExecutingTools;
        }

        let max_tool_result_chars = self.max_tool_result_chars;
        let execution_mode = self
            .pending_tool_execution
            .as_ref()
            .map(|pending| pending.execution_mode)
            .unwrap_or(ToolExecutionMode::Inspect);
        // Structured questions are handled by the runtime, not by the editor
        // executor: the run pauses until the UI answers, then the answer is
        // delivered as the tool result for this call.
        let question_call = self
            .pending_calls
            .iter()
            .find(|call| call.result.is_none())
            .filter(|call| {
                call.name == "ask_user"
                    && call.argument_error.is_none()
                    && call.approved != Some(false)
            })
            .map(|call| (call.id.clone(), call.arguments.clone()));
        if let Some((id, arguments)) = question_call {
                if let Some(question) = parse_question(&id, &arguments) {
                    self.questions_asked = self.questions_asked.saturating_add(1);
                    self.pending_question = Some(question);
                    self.status = AgentStatus::AwaitingInput;
                    self.emit(AgentEvent::StatusChanged(AgentStatus::AwaitingInput, None));
                    self.sync_task();
                    return AgentStatus::AwaitingInput;
                }
                let invalid = serde_json::json!({
                    "ok": false,
                    "summary": "ask_user arguments are invalid.",
                    "error": {
                        "code": "invalid_question",
                        "message": "Provide a non-empty question and 2-4 options with label/value."
                    }
                })
                .to_string();
                if let Some(call) = self.pending_calls.iter_mut().find(|call| call.id == id) {
                    call.result = Some(match max_tool_result_chars {
                        Some(limit) => truncate_tool_result(invalid, limit),
                        None => invalid,
                    });
                }
                return AgentStatus::ExecutingTools;
        }
        if self.review_mutations && execution_mode == ToolExecutionMode::Apply {
            if self
                .pending_calls
                .iter()
                .find(|call| call.result.is_none())
                .is_some_and(|call| {
                    call.argument_error.is_none()
                        && call.approved.is_none()
                        && executor.kind(&call.name) == AgentToolKind::Mutation
                })
            {
                if let Some(call) = self
                    .pending_calls
                    .iter_mut()
                    .find(|call| call.result.is_none())
                {
                    call.expected_revision = executor.revision();
                    call.review_preview =
                        executor.preview_for_review(&call.id, &call.name, call.arguments.clone());
                }
                self.status = AgentStatus::AwaitingApproval;
                self.emit(AgentEvent::StatusChanged(
                    AgentStatus::AwaitingApproval,
                    None,
                ));
                return AgentStatus::AwaitingApproval;
            }
        }
        self.last_tool_execution = Some(Instant::now());
        let current_revision = executor.revision();
        let mut blocked_results: HashMap<usize, String> = HashMap::new();
        if self.repeated_call_guard {
            if let Some(index) = self
                .pending_calls
                .iter()
                .position(|call| call.result.is_none())
            {
                let call = &self.pending_calls[index];
                let args = serde_json::to_string(&call.arguments).unwrap_or_default();
                let is_pending = executor.is_pending(&call.id);
                let durable_expectation =
                    call.approved != Some(false) && call.argument_error.is_none() && !is_pending;
                let repeat_key = format!(
                    "{}|{}|{}",
                    call.name,
                    args,
                    current_revision.unwrap_or_default()
                );
                let repetitions = if durable_expectation {
                    let counter = self.tool_call_counts.entry(repeat_key).or_insert(0);
                    *counter += 1;
                    *counter
                } else {
                    1
                };
                if durable_expectation
                    && repetitions > 3
                    && executor.kind(&call.name) == AgentToolKind::Mutation
                {
                    let blocked = serde_json::json!({
                        "ok": false,
                        "summary": "Repeated identical call blocked: this exact tool call already ran three times with the same arguments and revision. Change the approach, inspect current state, or report the blocker.",
                        "error": {
                            "code": "repeated_call_blocked",
                            "message": "The same mutation was proposed more than three times without a revision or argument change.",
                            "suggestion": "Inspect the latest result/revision, adjust parameters, or finish with a clear blocker."
                        }
                    });
                    let serialized = match max_tool_result_chars {
                        Some(limit) => truncate_tool_result(blocked.to_string(), limit),
                        None => blocked.to_string(),
                    };
                    blocked_results.insert(index, serialized);
                }
            }
        }
        let executed = self
            .pending_calls
            .iter_mut()
            .enumerate()
            .find(|(_, call)| call.result.is_none())
            .and_then(|(index, call)| {
                if let Some(blocked) = blocked_results.get(&index) {
                    call.result = Some(blocked.clone());
                    return Some((
                        call.id.clone(),
                        call.name.clone(),
                        false,
                        blocked.clone(),
                        Vec::new(),
                        TurnEvidence::default(),
                    ));
                }
                let (result, images, evidence) = if call.approved == Some(false) {
                    (
                        "Denied by user.".to_string(),
                        Vec::new(),
                        TurnEvidence::default(),
                    )
                } else if let Some(error) = call.argument_error.as_deref() {
                    (
                        serde_json::json!({
                            "ok": false,
                            "summary": "The provider returned malformed tool arguments.",
                            "error": {
                                "code": "invalid_tool_json",
                                "message": error,
                                "suggestion": "Retry the tool call with one JSON object that matches the advertised schema."
                            }
                        })
                        .to_string(),
                        Vec::new(),
                        TurnEvidence::default(),
                    )
                } else {
                    if execution_mode == ToolExecutionMode::Inspect
                        && executor.kind(&call.name) == AgentToolKind::Mutation
                    {
                        (
                            format!(
                                "{{\"ok\":false,\"summary\":\"Tool '{}' is not available in Inspect mode.\"}}",
                                call.name
                            ),
                            Vec::new(),
                            TurnEvidence::default(),
                        )
                    } else {
                        let output = if executor.is_pending(&call.id) {
                            executor.poll_pending(&call.id)?
                        } else if call.expected_revision.is_some() && call.expected_revision != executor.revision() {
                            Ok(AgentToolResult { ok: false,
                                summary: "The document changed after review. Inspect the current revision before proposing another operation.".into(),
                                data: serde_json::json!({"error": {"code": "revision_conflict"}, "expected_revision": call.expected_revision, "current_revision": executor.revision()}),
                                references: Vec::new(), changed: false, revision: executor.revision(), diff: None,
                                verification: None, warnings: Vec::new(), details: Vec::new(), preview: false,
                                partial: false, artifacts: Vec::new() })
                        } else {
                            let output = executor.execute(&call.id, &call.name, call.arguments.clone(), execution_mode);
                            if executor.is_pending(&call.id) { return None; }
                            output
                        };
                        match output {
                            Ok(output) => {
                                if execution_mode == ToolExecutionMode::Apply
                                    && output.ok && !output.preview && !output.partial
                                    && (executor.kind(&call.name) == AgentToolKind::Read || output.changed)
                                {
                                    let name = effective_tool_target(&call.name, &call.arguments);
                                    let args = if call.name == "capabilities_call" {
                                        call.arguments.get("params").unwrap_or(&call.arguments)
                                    } else {
                                        &call.arguments
                                    };
                                    self.build_contract.observe(&name.replace('.', "_"), args, &output.data);
                                }
                                self.visual_completion.observe(&call.name,&call.arguments,executor.kind(&call.name),execution_mode,&output);
                                (
                                output.render(max_tool_result_chars),
                                visual_evidence_from_result(&output),
                                TurnEvidence::from_result(
                                    &call.name,
                                    &call.arguments,
                                    executor.kind(&call.name),
                                    execution_mode,
                                    &output,
                                ),
                                )
                            },
                            Err(error) => {
                                let result = AgentToolResult {
                                    ok: false,
                                    summary: "Tool execution failed.".to_string(),
                                    data: serde_json::json!({
                                        "error": {
                                            "code": "tool_execution_failed",
                                            "message": error,
                                            "suggestion": "Inspect the tool schema and current scene revision, then retry only this call."
                                        }
                                    }),
                                    references: Vec::new(),
                                    changed: false,
                                    revision: executor.revision(),
                                    diff: None,
                                    verification: None,
                                    warnings: Vec::new(),
                                    details: Vec::new(),
                                    preview: false,
                                    partial: false,
                                    artifacts: Vec::new(),
                                };
                                (
                                    result.render(max_tool_result_chars),
                                    Vec::new(),
                                    TurnEvidence::default(),
                                )
                            }
                        }
                    }
                };
                let result = match max_tool_result_chars {
                    Some(limit) => truncate_tool_result(result, limit),
                    None => result,
                };
                let ok = serde_json::from_str::<AgentToolResult>(&result)
                    .map(|parsed| parsed.ok)
                    .unwrap_or(true);
                call.result = Some(result.clone());
                Some((
                    call.id.clone(),
                    call.name.clone(),
                    ok,
                    result,
                    images,
                    evidence,
                ))
            });
        if let Some((id, _name, _ok, mut result, images, evidence)) = executed {
            self.record_turn_evidence(evidence);
            self.diagnostics.tool_call();
            self.tool_calls_executed = self.tool_calls_executed.saturating_add(1);
            match serde_json::from_str::<AgentToolResult>(&result) {
                Ok(parsed) => {
                    self.last_known_revision = parsed
                        .revision
                        .or(current_revision)
                        .or(self.last_known_revision);
                }
                Err(_) => {
                    self.last_known_revision = current_revision.or(self.last_known_revision);
                }
            }
            let evicted = self.enqueue_evidence_images(images);
            if !evicted.is_empty() {
                if let Ok(mut parsed) = serde_json::from_str::<AgentToolResult>(&result) {
                    parsed.warnings.push(format!(
                        "Visual evidence budget kept the first {} image(s); not delivered: {}.",
                        crate::chat_media::MAX_IMAGES,
                        evicted.join(", ")
                    ));
                    result = parsed.render(self.max_tool_result_chars);
                    if let Some(call) = self.pending_calls.iter_mut().find(|call| call.id == id) {
                        call.result = Some(result.clone());
                    }
                }
            }
            self.emit(AgentEvent::ToolResult { id, result });
            return AgentStatus::ExecutingTools;
        }
        if self.pending_calls.iter().any(|call| call.result.is_none()) {
            return AgentStatus::ExecutingTools;
        }

        let Some(continuation) = self.pending_tool_execution.take() else {
            self.status = AgentStatus::Done;
            return AgentStatus::Done;
        };
        self.flush_pending_as_tool_messages();
        self.pending_calls.clear();
        // The gate is deliberately not injected here. This point requests the
        // next model step, not completion; injecting after every tool batch
        // would spend the bounded gate budget before the run actually closes.
        // Completion is gated where Done is decided: a text-only answer.
        self.spawn_next_request(&continuation.tools, continuation.execution_mode);
        self.status.clone()
    }

    fn flush_pending_as_tool_messages(&mut self) {
        let entries: Vec<(String, String, String)> = self
            .pending_calls
            .iter()
            .map(|call| {
                (
                    call.id.clone(),
                    call.name.clone(),
                    call.result
                        .clone()
                        .unwrap_or_else(|| "No result recorded.".to_string()),
                )
            })
            .collect();
        for (id, name, result) in entries {
            let image_delivery = if name == "scene_visual_review" {
                serde_json::from_str::<AgentToolResult>(&result)
                    .ok()
                    .map(|result| media::review_deliveries(&result.data))
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            self.push_message(ChatMessage {
                id: Uuid::new_v4(),
                role: MessageRole::Tool,
                content: result,
                images: Vec::new(),
                image_delivery,
                reasoning: None,
                timestamp: Utc::now(),
                tool_calls: Some(serde_json::json!({
                    "tool_call_id": id,
                    "name": name,
                })),
            });
        }
    }

    /// Remove invalid tool-call exchanges retained by older runs.
    ///
    /// A provider requires every assistant tool call to be followed by one
    /// matching tool result. Older runtime versions could persist the
    /// assistant message before rejecting an oversized plan, leaving a
    /// conversation that fails again when the user presses Continue. Before a
    /// new request, preserve valid exchanges and neutralize incomplete ones.
    fn repair_orphaned_tool_call_history(&mut self) {
        let original = std::mem::take(&mut self.messages);
        let mut repaired = Vec::with_capacity(original.len());
        let mut index = 0;
        let mut changed = false;

        while index < original.len() {
            let message = original[index].clone();
            if message.role == MessageRole::Assistant {
                if let Some(calls) = message
                    .tool_calls
                    .as_ref()
                    .and_then(|value| serde_json::from_value::<Vec<ToolCall>>(value.clone()).ok())
                {
                    let mut following_tools = Vec::new();
                    while index + 1 + following_tools.len() < original.len()
                        && original[index + 1 + following_tools.len()].role == MessageRole::Tool
                    {
                        following_tools.push(original[index + 1 + following_tools.len()].clone());
                    }

                    let expected_ids = calls
                        .iter()
                        .map(|call| call.id.clone())
                        .collect::<HashSet<_>>();
                    let actual_ids = following_tools
                        .iter()
                        .filter_map(|tool| {
                            tool.tool_calls
                                .as_ref()
                                .and_then(|value| value.get("tool_call_id"))
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        })
                        .collect::<HashSet<_>>();
                    let valid = following_tools.len() == calls.len()
                        && actual_ids.len() == calls.len()
                        && actual_ids == expected_ids;

                    if valid {
                        repaired.push(message);
                        repaired.extend(following_tools);
                        index += 1 + calls.len();
                        continue;
                    }

                    let mut sanitized = message;
                    sanitized.tool_calls = None;
                    repaired.push(sanitized);
                    index += 1 + following_tools.len();
                    changed = true;
                    continue;
                }
            }

            if message.role == MessageRole::Tool {
                changed = true;
                index += 1;
                continue;
            }

            repaired.push(message);
            index += 1;
        }

        if changed {
            self.messages = repaired;
            self.bump_message_revision();
        } else {
            self.messages = original;
        }
    }

    fn push_message(&mut self, message: ChatMessage) {
        self.messages.push(message.clone());
        self.bump_message_revision();
        self.emit(AgentEvent::MessageAdded(message));
    }

    pub fn message_revision(&self) -> u64 {
        self.message_revision
    }

    /// Returns the current bounded lifecycle state for the active run.
    ///
    /// The snapshot is transport-neutral and can be exposed by native UI,
    /// attached CLI, or MCP without exposing the provider thread internals.
    pub fn task_snapshot(&self) -> Option<AgentTaskSnapshot> {
        self.task_id.and_then(|id| self.task_manager.snapshot(id))
    }

    pub fn task_id(&self) -> Option<AgentTaskId> {
        self.task_id
    }

    /// Returns a retained task by id, including a completed or cancelled
    /// run. External attached clients use this with `task.list` pagination
    /// without being limited to the currently active run.
    pub fn task_snapshot_by_id(&self, id: AgentTaskId) -> Option<AgentTaskSnapshot> {
        self.task_manager.snapshot(id)
    }

    /// Returns task lifecycle events retained after `sequence`.
    pub fn task_events_since(&self, sequence: u64) -> Vec<AgentTaskEvent> {
        self.task_manager.events_since(sequence)
    }

    pub fn task_snapshots(&self) -> Vec<AgentTaskSnapshot> {
        self.task_manager.list()
    }

    /// Current user-visible work state. Terminal runs return `None` so idle
    /// editor frames do not keep rebuilding the Agent surface.
    pub fn activity_snapshot(&self) -> Option<AgentActivitySnapshot> {
        if !matches!(
            self.status,
            AgentStatus::Thinking | AgentStatus::ExecutingTools | AgentStatus::AwaitingApproval
        ) {
            return None;
        }
        let pending_tools = self
            .pending_calls
            .iter()
            .filter(|call| call.result.is_none())
            .count();
        Some(AgentActivitySnapshot {
            status: self.status.clone(),
            elapsed_seconds: self
                .run_started_at
                .map(|started| started.elapsed().as_secs())
                .unwrap_or(0),
            current_tool: self
                .pending_calls
                .iter()
                .find(|call| call.result.is_none())
                .map(|call| call.name.clone()),
            completed_tools: self.tool_calls_executed,
            pending_tools,
            total_tools: self.tool_calls_executed.saturating_add(pending_tools),
            turn: self.turn_count,
            turn_limit: self.max_turns,
            tool_call_limit: self.max_tool_calls,
        })
    }

    fn start_task(&mut self) {
        self.cancel_active_task();
        self.task_event_cursor = self
            .task_manager
            .events_since(0)
            .last()
            .map_or(0, |event| event.sequence);
        let handle = self
            .task_manager
            .start_running("agent.run", "Agent run", None, true);
        self.task_id = Some(handle.id());
        self.task_event_cursor = self
            .task_manager
            .snapshot(handle.id())
            .map_or(self.task_event_cursor, |snapshot| {
                snapshot.sequence.saturating_sub(1)
            });
    }

    fn cancel_active_task(&mut self) {
        if let Some(id) = self.task_id {
            let _ = self.task_manager.cancel(id);
        }
    }

    fn sync_task(&mut self) {
        let Some(id) = self.task_id else {
            return;
        };

        let (status, stage, completed, total, message) = match self.status {
            AgentStatus::Thinking => (
                AgentTaskStatus::Running,
                "thinking",
                self.turn_count.saturating_sub(1) as u32,
                None,
                "Waiting for the model response.".to_string(),
            ),
            AgentStatus::ExecutingTools => (
                AgentTaskStatus::Running,
                "executing_tools",
                self.tool_calls_executed as u32,
                Some(
                    self.tool_calls_executed.saturating_add(
                        self.pending_calls
                            .iter()
                            .filter(|call| call.result.is_none())
                            .count(),
                    ) as u32,
                ),
                self.pending_calls
                    .iter()
                    .find(|call| call.result.is_none())
                    .map(|call| {
                        format!(
                            "Using {}; {} tool call(s) completed, {} pending.",
                            call.name,
                            self.tool_calls_executed,
                            self.pending_calls
                                .iter()
                                .filter(|call| call.result.is_none())
                                .count()
                        )
                    })
                    .unwrap_or_else(|| {
                        format!("{} tool call(s) completed.", self.tool_calls_executed)
                    }),
            ),
            AgentStatus::AwaitingApproval => (
                AgentTaskStatus::WaitingApproval,
                "waiting_approval",
                0,
                Some(self.pending_calls.len() as u32),
                "Waiting for tool approval.".to_string(),
            ),
            AgentStatus::AwaitingInput => (
                AgentTaskStatus::WaitingApproval,
                "waiting_input",
                self.questions_asked as u32,
                None,
                "Waiting for the user's answer.".to_string(),
            ),
            AgentStatus::Done => (
                AgentTaskStatus::Completed,
                "completed",
                self.turn_count as u32,
                None,
                "Agent run completed.".to_string(),
            ),
            AgentStatus::CompletedWithWarnings => (
                AgentTaskStatus::Completed,
                "completed_with_warnings",
                self.turn_count as u32,
                None,
                if self.run_warnings.is_empty() {
                    "Agent run completed with warnings.".to_string()
                } else {
                    format!(
                        "Agent run completed with warnings: {}",
                        self.run_warnings.join(" | ")
                    )
                },
            ),
            AgentStatus::Blocked => (
                AgentTaskStatus::Failed,
                "blocked",
                self.tool_calls_executed as u32,
                None,
                self.last_error
                    .clone()
                    .unwrap_or_else(|| "Agent run blocked.".to_string()),
            ),
            AgentStatus::Error => (
                AgentTaskStatus::Failed,
                "failed",
                self.tool_calls_executed as u32,
                None,
                self.last_error
                    .clone()
                    .unwrap_or_else(|| "Agent run failed.".to_string()),
            ),
        };

        let current = self.task_manager.snapshot(id);
        if current.as_ref().is_some_and(|snapshot| {
            snapshot.status == status
                && snapshot.progress.stage == stage
                && snapshot.progress.completed == completed
                && snapshot.progress.total == total
                && snapshot.progress.message == message
        }) {
            self.sync_task_events();
            return;
        }

        match status {
            AgentTaskStatus::Completed => {
                if current
                    .as_ref()
                    .is_some_and(|snapshot| !snapshot.status.is_terminal())
                {
                    let _ = self.task_manager.complete(
                        id,
                        Some(serde_json::json!({
                            "turns": self.turn_count,
                            "tool_calls": self.tool_calls_executed,
                            "messages": self.messages.len(),
                        })),
                    );
                }
            }
            AgentTaskStatus::Failed => {
                if current
                    .as_ref()
                    .is_some_and(|snapshot| !snapshot.status.is_terminal())
                {
                    let _ = self.task_manager.fail(id, message);
                }
            }
            AgentTaskStatus::WaitingApproval => {
                let _ = self.task_manager.set_status(id, status);
                let _ = self
                    .task_manager
                    .update_progress(id, stage, completed, total, message);
            }
            AgentTaskStatus::Running => {
                let _ = self.task_manager.set_status(id, status);
                let _ = self
                    .task_manager
                    .update_progress(id, stage, completed, total, message);
            }
            AgentTaskStatus::Queued | AgentTaskStatus::Cancelled => {}
        }
        self.sync_task_events();
    }

    fn sync_task_events(&mut self) {
        let events = self.task_manager.events_since(self.task_event_cursor);
        for event in events {
            self.task_event_cursor = self.task_event_cursor.max(event.sequence);
            self.emit(AgentEvent::TaskProgress(event.task));
        }
    }

    fn bump_message_revision(&mut self) {
        self.message_revision = self.message_revision.wrapping_add(1);
    }

    fn emit(&mut self, event: AgentEvent) {
        self.events.push(event);
    }
}

fn message_to_openai(message: &ChatMessage) -> OpenAiMessage {
    let role = match message.role {
        MessageRole::User => "user",
        MessageRole::Assistant => "assistant",
        MessageRole::System => "system",
        MessageRole::Tool => "tool",
    }
    .to_string();

    let content = if message.content.is_empty() && message.role == MessageRole::Assistant {
        serde_json::json!(" ")
    } else {
        serde_json::json!(&message.content)
    };

    let (tool_calls, tool_call_id) = match message.role {
        MessageRole::Assistant => {
            let calls = message
                .tool_calls
                .as_ref()
                .and_then(|value| serde_json::from_value::<Vec<ToolCall>>(value.clone()).ok());
            (calls, None)
        }
        MessageRole::Tool => {
            let id = message
                .tool_calls
                .as_ref()
                .and_then(|value| value.get("tool_call_id"))
                .and_then(|value| value.as_str())
                .map(String::from);
            (None, id)
        }
        _ => (None, None),
    };

    OpenAiMessage {
        role,
        content,
        tool_calls,
        tool_call_id,
        reasoning_content: message
            .reasoning
            .as_ref()
            .filter(|r| {
                (r.endpoint
                    .trim_end_matches('/')
                    .starts_with("https://api.deepseek.com")
                    || r.endpoint.starts_with("https://opencode.ai/inference/"))
                    && r.details.is_empty()
            })
            .map(|r| r.text.clone()),
        reasoning: message
            .reasoning
            .as_ref()
            .filter(|r| r.endpoint.starts_with("https://openrouter.ai/") && r.details.is_empty())
            .map(|r| r.text.clone()),
        reasoning_details: message
            .reasoning
            .as_ref()
            .map(|r| r.details.clone())
            .unwrap_or_default(),
        finish_reason: None,
    }
}

fn is_transient_provider_error(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    [
        "429",
        "rate limit",
        "too many requests",
        "500",
        "502",
        "503",
        "504",
        "internal server error",
        "bad gateway",
        "service unavailable",
        "gateway timeout",
        "timed out",
        "timeout",
        "connection reset",
        "connection closed",
        "temporarily unavailable",
        "overloaded",
    ]
    .iter()
    .any(|marker| error.contains(marker))
}

fn friendly_provider_error(error: String) -> String {
    if crate::model_capabilities::is_image_rejection(&error) {
        format!(
            "The selected model rejected image input. Structural tools and artifacts remain available; choose a vision-capable model to inspect captures. Provider detail: {error}"
        )
    } else {
        error
    }
}

/// Replace provider-shaped image parts with a textual placeholder. Returns
/// true when at least one part was changed, so the caller can retry exactly
/// once without images.
fn strip_image_parts(messages: &mut [OpenAiMessage]) -> bool {
    let mut changed = false;
    for message in messages {
        let Value::Array(parts) = &mut message.content else {
            continue;
        };
        if parts.iter().any(|part| part["type"] == "image_url") {
            let text = parts.iter().filter_map(|part| match part["type"].as_str() {
                Some("image_url") => Some("[image omitted: the provider rejected image input for this model]"),
                Some("text") => part["text"].as_str(),
                _ => None,
            }).collect::<Vec<_>>().join("\n");
            message.content = Value::String(text);
            changed = true;
        }
    }
    changed
}

fn parse_question(id: &str, arguments: &Value) -> Option<PendingQuestion> {
    let question = arguments
        .get("question")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let raw_options = arguments.get("options")?.as_array()?;
    if raw_options.len() < 2 || raw_options.len() > 4 {
        return None;
    }
    let mut options = Vec::with_capacity(raw_options.len());
    for option in raw_options {
        let label = option
            .get("label")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())?;
        let value = option
            .get("value")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(label);
        options.push(QuestionOption {
            label: label.to_string(),
            value: value.to_string(),
        });
    }
    let reason = arguments
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    Some(PendingQuestion {
        id: id.to_string(),
        question: question.to_string(),
        reason,
        options,
    })
}

pub fn assistant_with_tool_calls(text: &str, calls: &[ToolCall]) -> OpenAiMessage {
    OpenAiMessage {
        role: "assistant".to_string(),
        content: serde_json::json!(text),
        tool_calls: Some(calls.to_vec()),
        tool_call_id: None,
        reasoning_content: None,
        reasoning: None,
        reasoning_details: Vec::new(),
        finish_reason: None,
    }
}

#[cfg(test)]
mod tests;
