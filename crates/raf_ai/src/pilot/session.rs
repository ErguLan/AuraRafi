//! Streaming Pilot session engine.
//!
//! The session stays provider-neutral and editor-independent. It owns message
//! history, the active streaming request, early tool-call requests and the
//! internal tool loop state. The editor binds world execution, risk holds and
//! presentation.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread;

use raf_core::capabilities::CapabilityCatalog;
use raf_core::Language;
use serde_json::{json, Value};

use super::tools::{command_hints, pilot_tools, system_prompt};
use super::types::{PilotEvent, PilotMode, PilotPhase, PilotToolRequest};
use crate::chat_media::ChatImage;
use crate::openai_client::{
    OpenAiClient, OpenAiConfig, OpenAiMessage, OpenAiTool, StreamDelta, ToolCall,
};

enum PilotStreamMessage {
    Delta(StreamDelta),
    ImagesRejected,
    Done(Result<OpenAiMessage, String>),
}

struct PilotRequestState {
    rx: Receiver<PilotStreamMessage>,
    stream_finished: bool,
    completed: Option<OpenAiMessage>,
    final_calls: Vec<ToolCall>,
    emitted_ids: HashSet<String>,
    results: BTreeMap<String, String>,
}

struct PilotStreamOutcome {
    events: Vec<PilotEvent>,
    failed: bool,
}

/// One real-time Pilot conversation. It is driven explicitly by the editor
/// frame loop through poll and never starts work on its own.
pub struct PilotSession {
    client: OpenAiClient,
    mode: PilotMode,
    language: Language,
    catalog_hints: String,
    system_prompt: String,
    tools: Vec<OpenAiTool>,
    messages: Vec<OpenAiMessage>,
    request: Option<PilotRequestState>,
    phase: PilotPhase,
    draft_text: String,
    draft_reasoning: String,
    last_text: String,
    failed: bool,
    /// Set when a provider explicitly rejects image content; subsequent
    /// requests in this session go out text-only with an honest note.
    image_input_supported: bool,
}

impl PilotSession {
    pub fn new(client: OpenAiClient, mode: PilotMode, language: Language) -> Self {
        let hints = command_hints(&CapabilityCatalog::builtin(), mode);
        let system_prompt = system_prompt(mode, &hints);
        let tools = pilot_tools(mode);
        Self {
            client,
            mode,
            language,
            catalog_hints: hints,
            system_prompt,
            tools,
            messages: Vec::new(),
            request: None,
            phase: PilotPhase::Idle,
            draft_text: String::new(),
            draft_reasoning: String::new(),
            last_text: String::new(),
            failed: false,
            image_input_supported: true,
        }
    }

    pub fn mode(&self) -> PilotMode {
        self.mode
    }

    pub fn config(&self) -> &OpenAiConfig {
        &self.client.config
    }

    pub fn phase(&self) -> PilotPhase {
        self.phase
    }

    pub fn draft_text(&self) -> &str {
        &self.draft_text
    }

    pub fn draft_reasoning(&self) -> &str {
        &self.draft_reasoning
    }

    pub fn last_text(&self) -> &str {
        &self.last_text
    }

    pub fn messages_len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_running(&self) -> bool {
        self.request.is_some()
    }

    pub fn is_stream_finished(&self) -> bool {
        self.request
            .as_ref()
            .is_some_and(|request| request.stream_finished)
    }

    pub fn is_failed(&self) -> bool {
        self.failed
    }

    pub fn set_language(&mut self, language: Language) {
        self.language = language;
    }

    /// Switches mode for the next request. An active request is cancelled so
    /// an old tool set never leaks into a new mode.
    pub fn set_mode(&mut self, mode: PilotMode) {
        if self.mode == mode {
            return;
        }
        if self.request.is_some() {
            self.interrupt();
        }
        self.mode = mode;
        self.catalog_hints = command_hints(&CapabilityCatalog::builtin(), mode);
        self.system_prompt = system_prompt(mode, &self.catalog_hints);
        self.tools = pilot_tools(mode);
    }

    /// Starts a new user intent. Images are project-relative artifacts under
    /// .aura_rafi/agent_artifacts or the agent media folders.
    pub fn submit_intent(
        &mut self,
        context: &str,
        text: &str,
        images: &[ChatImage],
        project_root: &Path,
    ) -> bool {
        let text = text.trim();
        if text.is_empty() {
            return false;
        }
        if self.request.is_some() {
            self.interrupt();
        }
        self.messages
            .push(build_user_message(project_root, context, text, images));
        self.draft_text.clear();
        self.draft_reasoning.clear();
        self.last_text.clear();
        self.failed = false;
        self.start_request();
        true
    }

    /// True when the provider finished a tool-calling turn and every final
    /// tool receipt is available, so the host can submit a fresh observation.
    pub fn can_continue(&self) -> bool {
        let Some(request) = self.request.as_ref() else {
            return false;
        };
        request.stream_finished
            && !request.final_calls.is_empty()
            && request
                .final_calls
                .iter()
                .all(|call| request.results.contains_key(&call.id))
    }

    /// Appends the assistant message, ordered tool receipts and a fresh
    /// observation, then starts the next provider request.
    pub fn continue_turn(
        &mut self,
        context: &str,
        images: &[ChatImage],
        project_root: &Path,
    ) -> bool {
        if !self.can_continue() {
            return false;
        }
        let Some(mut state) = self.request.take() else {
            return false;
        };
        let Some(message) = state.completed.take() else {
            self.request = Some(state);
            return false;
        };
        let calls = state.final_calls.clone();
        self.messages.push(message);
        for call in &calls {
            let content = state
                .results
                .remove(&call.id)
                .unwrap_or_else(|| "{\"ok\":false,\"summary\":\"Missing tool receipt.\"}".to_string());
            self.messages.push(tool_message(&call.id, content));
        }
        self.messages.push(build_user_message(
            project_root,
            context,
            "Continue the task from the latest [Pilot observation].",
            images,
        ));
        self.draft_text.clear();
        self.draft_reasoning.clear();
        self.start_request();
        true
    }

    /// Records a tool receipt while the model is still generating or after it
    /// finished. Early receipts are attached in order when the turn closes.
    pub fn submit_tool_result(&mut self, call_id: &str, result: Value) -> bool {
        let Some(request) = self.request.as_mut() else {
            return false;
        };
        if !request.emitted_ids.contains(call_id) {
            return false;
        }
        let content = serde_json::to_string(&result).unwrap_or_else(|_| {
            "{\"ok\":false,\"summary\":\"Tool receipt serialization failed.\"}".to_string()
        });
        request.results.insert(call_id.to_string(), content);
        true
    }

    /// Call ids that were requested from the host and have no receipt yet.
    pub fn pending_tool_ids(&self) -> Vec<String> {
        let Some(request) = self.request.as_ref() else {
            return Vec::new();
        };
        let mut ids = request
            .emitted_ids
            .iter()
            .filter(|id| !request.results.contains_key(*id))
            .cloned()
            .collect::<Vec<_>>();
        ids.sort();
        ids
    }

    pub fn call_count(&self) -> usize {
        self.request
            .as_ref()
            .map_or(0, |request| request.final_calls.len().max(request.emitted_ids.len()))
    }

    /// Cancels the current request and drops late stream messages. The
    /// provider thread ends on its own when the blocking read returns; no new
    /// tool call is executed after this point.
    pub fn interrupt(&mut self) {
        self.request = None;
        self.phase = PilotPhase::Idle;
        self.draft_text.clear();
        self.draft_reasoning.clear();
    }

    pub fn reset(&mut self) {
        self.interrupt();
        self.messages.clear();
        self.last_text.clear();
        self.failed = false;
    }

    /// Advances the session. Tool-call events are emitted as soon as their
    /// arguments close during the stream, not at stream completion.
    pub fn poll(&mut self) -> Vec<PilotEvent> {
        let Some(mut state) = self.request.take() else {
            return Vec::new();
        };
        let mut all_events = Vec::new();
        let mut finished = false;
        for _ in 0..256 {
            match state.rx.try_recv() {
                Ok(PilotStreamMessage::Delta(delta)) => {
                    let outcome = self.consume_delta(&mut state, delta);
                    all_events.extend(outcome.events);
                    if outcome.failed {
                        self.failed = true;
                        self.phase = PilotPhase::Error;
                        finished = true;
                        break;
                    }
                }
                Ok(PilotStreamMessage::ImagesRejected) => {
                    self.image_input_supported = false;
                }
                Ok(PilotStreamMessage::Done(result)) => {
                    let outcome = self.consume_done(&mut state, result);
                    all_events.extend(outcome.events);
                    if outcome.failed {
                        self.failed = true;
                        self.phase = PilotPhase::Error;
                        finished = true;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if !state.stream_finished && !self.failed {
                        self.failed = true;
                        self.phase = PilotPhase::Error;
                        all_events.push(PilotEvent::Failed(
                            "The Pilot provider worker ended without a completed response."
                                .to_string(),
                        ));
                        finished = true;
                    }
                    break;
                }
            }
        }
        // A completed response with no tool calls ends the user turn. Dropping
        // the request here makes is_running() false and releases stream state.
        if state.stream_finished && state.final_calls.is_empty() {
            finished = true;
        }
        if !finished {
            self.request = Some(state);
        }
        all_events
    }

    fn consume_delta(&mut self, state: &mut PilotRequestState, delta: StreamDelta) -> PilotStreamOutcome {
        let mut events = Vec::new();
        match delta {
            StreamDelta::Text(text) => {
                if !text.is_empty() {
                    self.draft_text.push_str(&text);
                    if self.phase == PilotPhase::Idle {
                        self.phase = PilotPhase::Thinking;
                    }
                    events.push(PilotEvent::TextDelta(text));
                }
            }
            StreamDelta::Reasoning(text) => {
                if !text.is_empty() {
                    self.draft_reasoning.push_str(&text);
                    if self.phase == PilotPhase::Idle {
                        self.phase = PilotPhase::Thinking;
                    }
                    events.push(PilotEvent::ReasoningDelta(text));
                }
            }
            StreamDelta::ToolCallReady(call) => {
                if call.function.name.trim().is_empty() || state.emitted_ids.contains(&call.id) {
                    return PilotStreamOutcome {
                        events,
                        failed: false,
                    };
                }
                let arguments = parse_arguments(&call.function.arguments);
                if state.emitted_ids.insert(call.id.clone()) {
                    self.phase = PilotPhase::Acting;
                    events.push(PilotEvent::ToolCallRequested(PilotToolRequest {
                        call_id: call.id,
                        name: call.function.name,
                        arguments,
                    }));
                }
            }
        }
        PilotStreamOutcome {
            events,
            failed: false,
        }
    }

    fn consume_done(
        &mut self,
        state: &mut PilotRequestState,
        result: Result<OpenAiMessage, String>,
    ) -> PilotStreamOutcome {
        let mut events = Vec::new();
        let message = match result {
            Ok(message) => message,
            Err(error) => {
                events.push(PilotEvent::Failed(error));
                return PilotStreamOutcome {
                    events,
                    failed: true,
                };
            }
        };
        if state.stream_finished {
            return PilotStreamOutcome {
                events,
                failed: false,
            };
        }
        state.stream_finished = true;
        let text = message_text(&message);
        if !text.is_empty() {
            self.draft_text = text.clone();
        }
        let calls = message.tool_calls.clone().unwrap_or_default();
        state.final_calls = calls.clone();
        state.completed = Some(message);
        events.push(PilotEvent::StreamCompleted {
            text: self.draft_text.clone(),
            tool_call_count: calls.len(),
        });
        for call in &calls {
            if state.emitted_ids.contains(&call.id) || call.function.name.trim().is_empty() {
                continue;
            }
            state.emitted_ids.insert(call.id.clone());
            self.phase = PilotPhase::Acting;
            events.push(PilotEvent::ToolCallRequested(PilotToolRequest {
                call_id: call.id.clone(),
                name: call.function.name.clone(),
                arguments: parse_arguments(&call.function.arguments),
            }));
        }
        if calls.is_empty() {
            self.phase = PilotPhase::Idle;
            self.last_text = self.draft_text.clone();
            events.push(PilotEvent::TurnDone {
                text: self.draft_text.clone(),
            });
        } else {
            self.phase = PilotPhase::Acting;
        }
        PilotStreamOutcome {
            events,
            failed: false,
        }
    }

    fn start_request(&mut self) {
        let mut request_messages = Vec::with_capacity(self.messages.len() + 1);
        request_messages.push(OpenAiMessage {
            role: "system".to_string(),
            content: Value::String(self.system_prompt.clone()),
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: None,
            reasoning: None,
            reasoning_details: Vec::new(),
            finish_reason: None,
        });
        request_messages.extend(self.messages.iter().cloned());
        if !self.image_input_supported {
            request_messages = strip_images(&request_messages);
        }
        let client = self.client.clone();
        let tools = self.tools.clone();
        let (tx, rx) = mpsc::channel::<PilotStreamMessage>();
        let _ = thread::Builder::new()
            .name("raf-pilot-request".to_string())
            .spawn(move || {
                let emitted = Arc::new(AtomicBool::new(false));
                let has_images = messages_have_images(&request_messages);
                let run = |messages: &[OpenAiMessage]| {
                    let tx = tx.clone();
                    let emitted = emitted.clone();
                    client.chat_stream_with_reasoning(
                        messages,
                        Some(&tools),
                        move |delta| {
                            emitted.store(true, Ordering::Relaxed);
                            let _ = tx.send(PilotStreamMessage::Delta(delta));
                        },
                    )
                };
                let result = match run(&request_messages) {
                    Err(error)
                        if has_images
                            && !emitted.load(Ordering::Relaxed)
                            && crate::model_capabilities::is_image_rejection(&error) =>
                    {
                        let _ = tx.send(PilotStreamMessage::ImagesRejected);
                        emitted.store(false, Ordering::Relaxed);
                        let sanitized = strip_images(&request_messages);
                        run(&sanitized).map_err(|retry| {
                            format!("{error} (text-only retry also failed: {retry})")
                        })
                    }
                    other => other,
                };
                let _ = tx.send(PilotStreamMessage::Done(result));
            });
        self.request = Some(PilotRequestState {
            rx,
            stream_finished: false,
            completed: None,
            final_calls: Vec::new(),
            emitted_ids: HashSet::new(),
            results: BTreeMap::new(),
        });
        self.phase = PilotPhase::Thinking;
        self.failed = false;
    }
}

fn messages_have_images(messages: &[OpenAiMessage]) -> bool {
    messages.iter().any(|message| {
        message.content.as_array().is_some_and(|parts| {
            parts.iter().any(|part| {
                part.get("type").and_then(Value::as_str) == Some("image_url")
                    || part.get("image_url").is_some()
            })
        })
    })
}

fn strip_images(messages: &[OpenAiMessage]) -> Vec<OpenAiMessage> {
    messages
        .iter()
        .cloned()
        .map(|mut message| {
            if let Value::Array(parts) = &message.content {
                let text = parts
                    .iter()
                    .filter_map(|part| {
                        part.get("text")
                            .or_else(|| part.get("content"))
                            .and_then(Value::as_str)
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                message.content = Value::String(format!(
                    "{text}\n[Image attachments omitted: the provider rejected image input in this session.]"
                ));
            }
            message
        })
        .collect()
}

fn parse_arguments(raw: &str) -> Result<Value, String> {
    if raw.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str::<Value>(raw)
        .map_err(|error| format!("Tool arguments are not valid JSON: {error}"))
}

fn message_text(message: &OpenAiMessage) -> String {
    match &message.content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| {
                part.get("text")
                    .or_else(|| part.get("content"))
                    .and_then(Value::as_str)
            })
            .collect::<Vec<_>>()
            .join(""),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn tool_message(call_id: &str, content: String) -> OpenAiMessage {
    OpenAiMessage {
        role: "tool".to_string(),
        content: Value::String(content),
        tool_calls: None,
        tool_call_id: Some(call_id.to_string()),
        reasoning_content: None,
        reasoning: None,
        reasoning_details: Vec::new(),
        finish_reason: None,
    }
}

fn build_user_message(
    project_root: &Path,
    context: &str,
    text: &str,
    images: &[ChatImage],
) -> OpenAiMessage {
    let mut full = String::new();
    if !context.trim().is_empty() {
        full.push_str("[Pilot observation]\n");
        full.push_str(context);
        full.push_str("\n\n");
    }
    full.push_str(text);
    let mut parts = vec![json!({"type": "text", "text": full})];
    let mut notes = Vec::new();
    for image in images.iter().take(crate::chat_media::MAX_IMAGES) {
        match crate::chat_media::image_part(project_root, image) {
            Ok(part) => parts.push(part),
            Err(error) => notes.push(format!("Image {} was not attached: {error}", image.file)),
        }
    }
    let content = if images.is_empty() {
        Value::String(full)
    } else {
        if !notes.is_empty() {
            parts.push(json!({
                "type": "text",
                "text": format!("Attachments: {}", notes.join("; "))
            }));
        }
        Value::Array(parts)
    };
    OpenAiMessage {
        role: "user".to_string(),
        content,
        tool_calls: None,
        tool_call_id: None,
        reasoning_content: None,
        reasoning: None,
        reasoning_details: Vec::new(),
        finish_reason: None,
    }
}
