//! Local attached-agent bridge for the editor application.
//!
//! The listener owns no scene, UI, or renderer state. It only authenticates a
//! project-scoped client, queues command requests, and waits for the UI thread
//! to execute them through the native application boundary. This keeps all
//! document mutation on
//! the same thread that owns editor history and session state.

use raf_core::collab::{
    cursor_for, infer_resources, is_control_command, is_document_mutation, now_ms, AgentIdentity,
    CollabHub, JournalInput, AGENT_CURSORS_OVERRIDE_FILE, CURSOR_FEED_FILE, CURSOR_OVERLAY_FILE,
    JOURNAL_SNAPSHOT_FILE,
};
use raf_core::ipc::{
    decode_frame, encode_frame, validate_hello, AttachWelcome, EndpointDescriptor, IpcFrame,
};
use raf_core::{CommandSource, EngineCommandRequest, EngineCommandResponse};
use raf_core::{Project, Revision};
use serde_json::{json, Map, Value};
use std::fs;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use uuid::Uuid;
use winit::event_loop::EventLoopProxy;

use crate::attach_status::{self, AttachLastCommand, AttachStatus};

const ACCEPT_POLL: Duration = Duration::from_millis(20);
/// Idle timeout for a connection that stays open between two commands.
///
/// The per-command deadline is resolved from the request budget instead, so a
/// declared budget is never cut short by this value.
const ATTACH_IDLE_TIMEOUT: Duration = Duration::from_secs(300);

/// Connection activity shared with the listener and client threads. The Agent
/// surface only consumes the published snapshot; no scene state is involved.
#[derive(Default)]
struct AttachActivity {
    generation: u64,
    clients: AtomicUsize,
    last: Mutex<Option<AttachLastCommand>>,
    listening: AtomicBool,
}

impl AttachActivity {
    fn new(generation: u64) -> Self {
        Self {
            generation,
            ..Self::default()
        }
    }
}

#[derive(Debug)]
pub struct PendingAttachedCommand {
    pub project_id: Option<Uuid>,
    pub project_path: Option<PathBuf>,
    pub request: EngineCommandRequest,
    responder: Sender<EngineCommandResponse>,
}

struct AttachedState {
    descriptor: EndpointDescriptor,
    discovery_project: Option<PathBuf>,
    /// External agents may attach. Disabling removes the descriptor and
    /// rejects new clients without dropping the warm listener.
    enabled: bool,
    /// Main-thread wakeup for queued commands. The editor only pays attention
    /// when a client actually sends something; idle editors never poll.
    wakeup: Option<EventLoopProxy<()>>,
}

pub struct AttachedCommandHost {
    state: Arc<Mutex<AttachedState>>,
    requests: Receiver<PendingAttachedCommand>,
    activity: Arc<AttachActivity>,
    collab: Arc<Mutex<CollabHub>>,
    /// Number of queued commands. The UI thread drains a bounded batch per
    /// wakeup and asks for another frame while this is non-zero, instead of
    /// executing an unbounded backlog in one turn.
    pending: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    listener_thread: Option<JoinHandle<()>>,
}

impl PendingAttachedCommand {
    /// Cloneable response channel used by deferred workers that outlive the
    /// main-thread command turn.
    pub(crate) fn responder(&self) -> Sender<EngineCommandResponse> {
        self.responder.clone()
    }
}

impl AttachedCommandHost {
    pub fn start() -> Self {
        Self::start_with_enabled(true)
    }

    /// Binds the listener even when external agents are disabled so a later
    /// enable is immediate; no descriptor is published until enabled.
    pub fn start_with_enabled(enabled: bool) -> Self {
        match Self::try_start(enabled) {
            Ok(host) => host,
            Err(error) => {
                tracing::warn!(%error, "attached editor endpoint unavailable");
                Self::disabled()
            }
        }
    }

    fn try_start(enabled: bool) -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|error| format!("bind local attach endpoint: {error}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("configure attach endpoint: {error}"))?;
        let address = listener
            .local_addr()
            .map_err(|error| format!("read attach endpoint address: {error}"))?;
        let descriptor = EndpointDescriptor::new(address, Uuid::new_v4().to_string());
        let state = Arc::new(Mutex::new(AttachedState {
            descriptor,
            discovery_project: None,
            enabled,
            wakeup: None,
        }));
        let activity = Arc::new(AttachActivity::new(attach_status::next_generation()));
        activity.listening.store(true, Ordering::Release);
        let (request_sender, requests) = mpsc::channel();
        let pending = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let collab = Arc::new(Mutex::new(CollabHub::new()));
        let thread_state = Arc::clone(&state);
        let thread_activity = Arc::clone(&activity);
        let thread_collab = Arc::clone(&collab);
        let thread_stop = Arc::clone(&stop);
        let thread_pending = Arc::clone(&pending);
        let listener_thread = thread::Builder::new()
            .name("raf-editor-attach-listener".to_string())
            .spawn(move || {
                listener_loop(
                    listener,
                    thread_state,
                    thread_activity,
                    thread_collab,
                    request_sender,
                    thread_pending,
                    thread_stop,
                )
            })
            .map_err(|error| format!("start attach endpoint: {error}"))?;
        let host = Self {
            state,
            requests,
            activity,
            collab,
            pending,
            stop,
            listener_thread: Some(listener_thread),
        };
        host.publish_status();
        Ok(host)
    }

    fn disabled() -> Self {
        let descriptor = EndpointDescriptor::new(
            "127.0.0.1:0".parse().expect("loopback address is valid"),
            String::new(),
        );
        let (_sender, requests) = mpsc::channel();
        let host = Self {
            state: Arc::new(Mutex::new(AttachedState {
                descriptor,
                discovery_project: None,
                enabled: false,
                wakeup: None,
            })),
            requests,
            activity: Arc::new(AttachActivity::new(attach_status::next_generation())),
            collab: Arc::new(Mutex::new(CollabHub::new())),
            pending: Arc::new(AtomicUsize::new(0)),
            stop: Arc::new(AtomicBool::new(true)),
            listener_thread: None,
        };
        host.publish_status();
        host
    }

    pub fn is_available(&self) -> bool {
        let state = self.state.lock().expect("attach state lock poisoned");
        state.enabled
            && state.descriptor.address != "127.0.0.1:0"
            && !state.descriptor.token.is_empty()
    }

    pub fn is_enabled(&self) -> bool {
        self.state
            .lock()
            .map(|state| state.enabled)
            .unwrap_or(false)
    }

    /// Enables or disables external attachment without dropping the listener.
    /// Disabling removes the published descriptor and rejects new clients.
    pub fn set_enabled(&mut self, enabled: bool) {
        if self.is_enabled() == enabled {
            return;
        }
        if enabled && self.listener_thread.is_none() {
            let old = std::mem::replace(self, Self::start_with_enabled(true));
            drop(old);
            return;
        }
        let (discovery, descriptor) = {
            let mut state = self.state.lock().expect("attach state lock poisoned");
            state.enabled = enabled;
            (state.discovery_project.clone(), state.descriptor.clone())
        };
        if let Some(path) = discovery.as_deref() {
            if enabled {
                if let Err(error) = descriptor.write_for_project(path) {
                    tracing::warn!(%error, "could not publish editor attach descriptor");
                }
            } else {
                EndpointDescriptor::remove_for_project(path);
            }
        }
        self.publish_status();
    }

    /// Rebinds the loopback listener with a fresh port and token. The live
    /// project, session, revision and capabilities are retained so attached
    /// clients re-authenticate through their reconnect path.
    pub fn restart(&mut self) -> Result<(), String> {
        let (descriptor, discovery, wakeup, enabled) = {
            let mut state = self.state.lock().expect("attach state lock poisoned");
            (
                state.descriptor.clone(),
                state.discovery_project.clone(),
                state.wakeup.take(),
                state.enabled,
            )
        };
        let replacement = Self::try_start(enabled)?;
        {
            let mut state = replacement
                .state
                .lock()
                .expect("attach state lock poisoned");
            state.descriptor.project_id = descriptor.project_id;
            state.descriptor.project_path = descriptor.project_path.clone();
            state.descriptor.session_id = descriptor.session_id;
            state.descriptor.session_name = descriptor.session_name.clone();
            state.descriptor.project_type = descriptor.project_type.clone();
            state.descriptor.editor_state = descriptor.editor_state.clone();
            state.descriptor.revision = descriptor.revision;
            state.descriptor.capabilities = descriptor.capabilities.clone();
            state.discovery_project = discovery.clone();
            state.wakeup = wakeup;
        }
        let old = std::mem::replace(self, replacement);
        drop(old);
        if enabled {
            if let Some(path) = discovery.as_deref() {
                let descriptor = self.descriptor();
                if let Err(error) = descriptor.write_for_project(path) {
                    tracing::warn!(%error, "could not publish restarted attach descriptor");
                }
            }
        }
        self.publish_status();
        Ok(())
    }

    fn publish_status(&self) {
        publish_attach_status(&self.state, &self.activity);
    }

    pub fn descriptor(&self) -> EndpointDescriptor {
        self.state
            .lock()
            .expect("attach state lock poisoned")
            .descriptor
            .clone()
    }

    /// Wakes the winit event loop when a queued command needs the main
    /// thread. Called once per client setup; costs nothing while idle.
    pub fn set_wakeup(&self, wakeup: EventLoopProxy<()>) {
        let mut state = self.state.lock().expect("attach state lock poisoned");
        state.wakeup = Some(wakeup);
    }

    pub fn update_project(
        &self,
        project: Option<&Project>,
        revision: Revision,
        session_id: Option<Uuid>,
        session_name: Option<String>,
        capabilities: Vec<String>,
    ) {
        let (previous_discovery, discovery_project, descriptor, enabled) = {
            let mut state = self.state.lock().expect("attach state lock poisoned");
            let previous_discovery = state.discovery_project.clone();
            state.descriptor.project_id = project.map(|project| project.id);
            state.descriptor.project_path = project.map(|project| project.path.clone());
            state.descriptor.session_id = session_id;
            state.descriptor.session_name = session_name;
            state.descriptor.project_type = project.map(|project| match project.project_type {
                raf_core::project::ProjectType::Game => "game".to_string(),
                raf_core::project::ProjectType::Electronics => "electronics".to_string(),
            });
            state.descriptor.editor_state =
                Some(if project.is_some() { "project" } else { "hub" }.to_string());
            state.descriptor.revision = revision;
            state.descriptor.capabilities = capabilities;
            state.discovery_project = project.map(|project| project.path.clone());
            (
                previous_discovery,
                state.discovery_project.clone(),
                state.descriptor.clone(),
                state.enabled,
            )
        };

        // File I/O (potentially OneDrive-synced) runs OUTSIDE the state lock
        // so attached client threads never stall behind disk latency.
        if previous_discovery != discovery_project {
            if let Ok(mut hub) = self.collab.lock() {
                *hub = CollabHub::new();
            }
            if let Some(previous) = previous_discovery {
                EndpointDescriptor::remove_for_project(&previous);
            }
        }
        if enabled {
            if let Some(project_path) = discovery_project.as_deref() {
                if let Err(error) = descriptor.write_for_project(project_path) {
                    tracing::warn!(%error, "could not publish editor attach descriptor");
                }
            }
        }
        if discovery_project.is_some() {
            publish_collab_feed(&self.state, &self.collab);
            if self
                .collab
                .lock()
                .map(|hub| hub.overlay_enabled())
                .unwrap_or(false)
            {
                if let Some(project_path) = discovery_project.as_deref() {
                    ensure_cursor_overlay_process(project_path);
                }
            }
        }
        self.publish_status();
    }

    /// Synchronizes the optional agent cursor overlay with the general
    /// editor setting and republishes the collaboration feed.
    /// Registers, heartbeats, or removes the editor's built-in Pilot agent in
    /// the shared collaboration hub so CLI and MCP clients can see it in
    /// agent.status and the journal. Safe to call repeatedly on the UI thread.
    pub fn sync_local_pilot(&self, project_path: &Path, active: bool) {
        if !self.is_available() {
            return;
        }
        {
            let Ok(mut hub) = self.collab.lock() else {
                return;
            };
            let now = now_ms();
            if active {
                let identity = AgentIdentity {
                    id: "pilot".to_string(),
                    name: "Pilot".to_string(),
                    role: "operator".to_string(),
                    harness: "editor".to_string(),
                    lane: Some("pilot".to_string()),
                };
                hub.touch_agent(&identity, Some("editor"), now);
            } else {
                let _ = hub.remove_agent("pilot");
            }
        }
        // Point the feed at the active project before publishing. The state's
        // project is already set by update_project; publishing refreshes the
        // atomic cursor feed with the new agent roster.
        let _ = project_path;
        publish_collab_feed(&self.state, &self.collab);
    }

    pub fn set_agent_cursors_enabled(&self, enabled: bool) {
        if let Ok(mut hub) = self.collab.lock() {
            hub.set_overlay_enabled(enabled);
        }
        write_agent_cursor_override(&self.state, enabled);
        publish_collab_feed(&self.state, &self.collab);
        if enabled {
            if let Some(project_path) = project_path_from_state(&self.state) {
                ensure_cursor_overlay_process(&project_path);
            }
        }
    }

    pub fn update_revision(&self, revision: Revision) {
        let (discovery_project, descriptor, enabled) = {
            let mut state = self.state.lock().expect("attach state lock poisoned");
            if state.descriptor.revision == revision {
                return;
            }
            state.descriptor.revision = revision;
            (
                state.discovery_project.clone(),
                state.descriptor.clone(),
                state.enabled,
            )
        };
        if enabled {
            if let Some(project_path) = discovery_project.as_deref() {
                if let Err(error) = descriptor.write_for_project(project_path) {
                    tracing::debug!(%error, "could not refresh editor attach descriptor");
                }
            }
        }
        self.publish_status();
    }

    pub fn update_session(&self, session_id: Option<Uuid>, session_name: Option<String>) {
        let (discovery_project, descriptor, enabled) = {
            let mut state = self.state.lock().expect("attach state lock poisoned");
            state.descriptor.session_id = session_id;
            state.descriptor.session_name = session_name;
            (
                state.discovery_project.clone(),
                state.descriptor.clone(),
                state.enabled,
            )
        };
        if enabled {
            if let Some(project_path) = discovery_project.as_deref() {
                if let Err(error) = descriptor.write_for_project(project_path) {
                    tracing::debug!(%error, "could not refresh editor session descriptor");
                }
            }
        }
        self.publish_status();
    }

    pub fn drain(&self) -> Vec<PendingAttachedCommand> {
        self.drain_batch(usize::MAX)
    }

    /// Drains at most `max` commands. The rest stay queued so the main thread
    /// can return to input, rendering and the event loop between packets.
    pub fn drain_batch(&self, max: usize) -> Vec<PendingAttachedCommand> {
        let mut pending = Vec::new();
        while pending.len() < max {
            match self.requests.try_recv() {
                Ok(command) => {
                    self.pending.fetch_sub(1, Ordering::Relaxed);
                    pending.push(command);
                }
                Err(_) => break,
            }
        }
        pending
    }

    /// True while commands are waiting for the main thread.
    pub fn has_pending(&self) -> bool {
        self.pending.load(Ordering::Relaxed) > 0
    }

    pub fn respond(&self, command: PendingAttachedCommand, response: EngineCommandResponse) {
        let _ = command.responder.send(response);
    }
}

impl Drop for AttachedCommandHost {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.listener_thread.take() {
            let _ = thread.join();
        }
        if let Ok(state) = self.state.lock() {
            if let Some(project_path) = state.discovery_project.as_deref() {
                EndpointDescriptor::remove_for_project(project_path);
            }
        }
        self.activity.listening.store(false, Ordering::Release);
        self.publish_status();
    }
}

fn listener_loop(
    listener: TcpListener,
    state: Arc<Mutex<AttachedState>>,
    activity: Arc<AttachActivity>,
    collab: Arc<Mutex<CollabHub>>,
    request_sender: Sender<PendingAttachedCommand>,
    pending: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
) {
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _address)) => {
                let connection_state = Arc::clone(&state);
                let connection_activity = Arc::clone(&activity);
                let connection_collab = Arc::clone(&collab);
                let connection_sender = request_sender.clone();
                let connection_pending = Arc::clone(&pending);
                let connection_stop = Arc::clone(&stop);
                let _ = thread::Builder::new()
                    .name("raf-editor-attach-client".to_string())
                    .spawn(move || {
                        if let Err(error) = handle_connection(
                            stream,
                            connection_state,
                            connection_activity,
                            connection_collab,
                            connection_sender,
                            connection_pending,
                            connection_stop,
                        ) {
                            tracing::debug!(%error, "attached client disconnected");
                        }
                    });
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(ACCEPT_POLL);
            }
            Err(error) => {
                tracing::warn!(%error, "attached listener stopped");
                break;
            }
        }
    }
}

fn handle_connection(
    stream: TcpStream,
    state: Arc<Mutex<AttachedState>>,
    activity: Arc<AttachActivity>,
    collab: Arc<Mutex<CollabHub>>,
    request_sender: Sender<PendingAttachedCommand>,
    pending_count: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    // Accepted sockets inherit the listener's nonblocking flag on Windows.
    // The connection worker uses bounded blocking reads with a timeout, so
    // switch only this per-client stream back to blocking mode.
    stream
        .set_nonblocking(false)
        .map_err(|error| format!("configure attached blocking client: {error}"))?;
    stream
        .set_read_timeout(Some(ATTACH_IDLE_TIMEOUT))
        .map_err(|error| format!("configure attached client: {error}"))?;
    let reader_stream = stream
        .try_clone()
        .map_err(|error| format!("clone attached client: {error}"))?;
    let mut reader = BufReader::new(reader_stream);
    let mut writer = BufWriter::new(stream);
    let mut line = String::new();
    let bytes = reader
        .read_line(&mut line)
        .map_err(|error| format!("read attach hello: {error}"))?;
    if bytes == 0 {
        return Ok(());
    }
    let descriptor = state
        .lock()
        .map_err(|_| "attach state lock poisoned".to_string())?
        .descriptor
        .clone();
    let hello = match decode_frame(&line) {
        Ok(IpcFrame::Hello(hello)) => hello,
        Ok(_) => {
            write_frame(
                &mut writer,
                IpcFrame::Welcome(AttachWelcome::rejected(
                    &descriptor,
                    "First frame must be an attach hello.",
                )),
            )?;
            return Ok(());
        }
        Err(error) => {
            write_frame(
                &mut writer,
                IpcFrame::Welcome(AttachWelcome::rejected(&descriptor, error)),
            )?;
            return Ok(());
        }
    };
    if let Err(error) = validate_hello(&hello, &descriptor) {
        write_frame(
            &mut writer,
            IpcFrame::Welcome(AttachWelcome::rejected(&descriptor, error)),
        )?;
        return Ok(());
    }
    let enabled = state.lock().map(|state| state.enabled).unwrap_or(false);
    if !enabled {
        write_frame(
            &mut writer,
            IpcFrame::Welcome(AttachWelcome::rejected(
                &descriptor,
                "External agents are disabled in the editor.",
            )),
        )?;
        return Ok(());
    }
    write_frame(
        &mut writer,
        IpcFrame::Welcome(AttachWelcome::accepted(&descriptor)),
    )?;
    activity.clients.fetch_add(1, Ordering::AcqRel);
    let _client_guard = AttachClientGuard {
        state: Arc::clone(&state),
        activity: Arc::clone(&activity),
    };
    publish_attach_status(&state, &activity);
    let client_label = hello.client.clone();

    line.clear();
    while !stop.load(Ordering::Acquire) {
        if !state.lock().map(|state| state.enabled).unwrap_or(false) {
            let _ = write_frame(
                &mut writer,
                IpcFrame::Error {
                    message: "External agents are disabled in the editor.".to_string(),
                },
            );
            break;
        }
        line.clear();
        let bytes = reader
            .read_line(&mut line)
            .map_err(|error| format!("read attached command: {error}"))?;
        if bytes == 0 {
            break;
        }
        let mut request = match decode_frame(&line) {
            Ok(IpcFrame::Command(mut request)) => {
                request.source = CommandSource::Ipc;
                request
            }
            Ok(_) => {
                write_frame(
                    &mut writer,
                    IpcFrame::Error {
                        message: "Expected a command frame.".to_string(),
                    },
                )?;
                continue;
            }
            Err(error) => {
                write_frame(&mut writer, IpcFrame::Error { message: error })?;
                continue;
            }
        };
        let id = request.id;
        let original_command = request.name.clone();
        let normalized = original_command
            .trim()
            .trim_start_matches('/')
            .to_ascii_lowercase();
        if let Err(error) = request.validate() {
            write_frame(
                &mut writer,
                IpcFrame::Response(EngineCommandResponse::error(
                    id,
                    "Invalid attached command",
                    error,
                )),
            )?;
            continue;
        }
        let harness = harness_hint(&client_label);
        let session_hint = state
            .lock()
            .ok()
            .and_then(|state| state.descriptor.session_id.map(|id| id.to_string()));

        // Collaboration control commands answer directly from the listener
        // thread; they never occupy the editor's UI command queue.
        if is_control_command(&request.name) && normalized != "agent.undo" {
            let now = now_ms();
            let response = collab
                .lock()
                .ok()
                .and_then(|mut hub| hub.control_command(&request, harness, now));
            let Some(mut response) = response else {
                respond_collab_error(
                    &state,
                    &activity,
                    &collab,
                    &mut writer,
                    id,
                    "Collaboration",
                    json!({"error": "collab_unavailable", "retryable": true}),
                    "Collaboration state is unavailable.",
                    &original_command,
                    &client_label,
                )?;
                continue;
            };
            response.revision = state
                .lock()
                .map(|state| state.descriptor.revision)
                .unwrap_or(0);
            if normalized == "agent.cursors" {
                if let Some(enabled) = request.params.get("enabled").and_then(Value::as_bool) {
                    write_agent_cursor_override(&state, enabled);
                    if enabled {
                        if let Some(project_path) = project_path_from_state(&state) {
                            ensure_cursor_overlay_process(&project_path);
                        }
                    }
                }
            }
            publish_collab_feed(&state, &collab);
            update_last_activity(&activity, original_command, &client_label, response.ok);
            publish_attach_status(&state, &activity);
            write_frame(&mut writer, IpcFrame::Response(response))?;
            continue;
        }

        let agent_id = request
            .agent_id
            .clone()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let mut journal_command = original_command.clone();
        let mut undo_token_to_forget: Option<String> = None;
        let mut journal_resources: Option<Vec<String>> = None;

        if normalized == "agent.undo" {
            let Some(agent) = agent_id.clone() else {
                respond_collab_error(
                    &state,
                    &activity,
                    &collab,
                    &mut writer,
                    id,
                    "Agent undo",
                    json!({"error": "agent_required", "retryable": false}),
                    "agent.undo requires --agent <id>.",
                    &original_command,
                    &client_label,
                )?;
                continue;
            };
            let lookup = collab.lock().ok().and_then(|hub| {
                let token = hub.last_undo_token_for_agent(&agent)?;
                let resources = hub
                    .journal_tail(None, 200, Some(&agent))
                    .into_iter()
                    .rev()
                    .find(|entry| entry.undo_token.as_deref() == Some(token.as_str()))
                    .map(|entry| entry.resources)
                    .unwrap_or_default();
                Some((token, resources))
            });
            let Some((token, resources)) = lookup else {
                respond_collab_error(
                    &state,
                    &activity,
                    &collab,
                    &mut writer,
                    id,
                    "Agent undo",
                    json!({"error": "undo_unavailable", "agent": agent, "retryable": false}),
                    "No undoable transaction is recorded for this agent.",
                    &original_command,
                    &client_label,
                )?;
                continue;
            };
            undo_token_to_forget = Some(token.clone());
            journal_resources = Some(resources.clone());
            journal_command = "agent.undo".to_string();
            request.name = "transaction.undo".to_string();
            request.params = json!({ "token": token });
            request.resources = resources;
            request.expected_resources.clear();
        } else if normalized == "transaction.undo" {
            if let Some(agent) = agent_id.as_deref() {
                let rejection = collab.lock().ok().and_then(|hub| {
                    let token = request
                        .params
                        .get("token")
                        .or_else(|| request.params.get("undo_token"))
                        .and_then(Value::as_str);
                    if let Some(token) = token {
                        if let Some(owner) = hub.undo_owner_for_token(token) {
                            if owner != agent {
                                return Some(json!({
                                    "error": "undo_forbidden",
                                    "owner": owner,
                                    "agent": agent,
                                    "token": token,
                                    "retryable": false,
                                }));
                            }
                        }
                    }
                    let transaction = request.params.get("transaction_id").and_then(Value::as_str);
                    if let Some(transaction) = transaction {
                        if let Some(owner) = hub.undo_owner_for_transaction(transaction) {
                            if owner != agent {
                                return Some(json!({
                                    "error": "undo_forbidden",
                                    "owner": owner,
                                    "agent": agent,
                                    "transaction_id": transaction,
                                    "retryable": false,
                                }));
                            }
                        }
                    }
                    None
                });
                if let Some(data) = rejection {
                    respond_collab_error(
                        &state,
                        &activity,
                        &collab,
                        &mut writer,
                        id,
                        "Undo forbidden",
                        data,
                        "Another agent owns this undo token or transaction. Use your own token or raf agent undo.",
                        &original_command,
                        &client_label,
                    )?;
                    continue;
                }
            }
        }

        let resources =
            journal_resources.unwrap_or_else(|| infer_resources(&request, session_hint.as_deref()));
        let track = agent_id.is_some();
        let dry_run = request.dry_run;
        let request_lane = request.lane.clone();
        let mutation = is_document_mutation(&journal_command, dry_run)
            || is_document_mutation(&request.name, dry_run);
        let mut rejection: Option<EngineCommandResponse> = None;
        if track || !request.expected_resources.is_empty() {
            let now = now_ms();
            if let Ok(mut hub) = collab.lock() {
                if let Some(agent) = agent_id.as_deref() {
                    let identity = AgentIdentity {
                        id: agent.to_string(),
                        lane: request_lane.clone(),
                        ..AgentIdentity::default()
                    };
                    hub.touch_agent(&identity, harness, now);
                    if mutation {
                        if let Err(error) = hub.check_write_leases(agent, &resources, now) {
                            rejection = Some(error.into_response(id));
                        }
                    }
                }
                if rejection.is_none() && !request.expected_resources.is_empty() {
                    if let Err(error) = hub.check_expected_resources(
                        agent_id.as_deref(),
                        &request.expected_resources,
                        now,
                    ) {
                        rejection = Some(error.into_response(id));
                    }
                }
            }
        }
        if let Some(mut response) = rejection {
            response.revision = state
                .lock()
                .map(|state| state.descriptor.revision)
                .unwrap_or(0);
            publish_collab_feed(&state, &collab);
            update_last_activity(&activity, original_command, &client_label, false);
            publish_attach_status(&state, &activity);
            write_frame(&mut writer, IpcFrame::Response(response))?;
            continue;
        }

        // The transport waits for the semantic budget of this request plus a
        // small grace, so a declared budget is honored end to end instead of
        // being replaced by one fixed timeout.
        let command_deadline = raf_core::command_budget::transport_deadline(
            raf_core::command_budget::resolve_budget_ms(request.budget.as_ref()),
        );
        let (response_sender, response_receiver) = mpsc::channel();
        pending_count.fetch_add(1, Ordering::Relaxed);
        let queued = request_sender.send(PendingAttachedCommand {
            project_id: hello.project_id,
            project_path: hello.project_path.clone(),
            request,
            responder: response_sender,
        });
        if queued.is_err() {
            pending_count.fetch_sub(1, Ordering::Relaxed);
            return Err("editor command queue is unavailable".to_string());
        }
        // Wake the winit event loop so the main thread drains and answers
        // even when the editor is idle and rendering nothing.
        if let Ok(state) = state.lock() {
            if let Some(wakeup) = state.wakeup.as_ref() {
                let _ = wakeup.send_event(());
            }
        }
        let command_started = Instant::now();
        let mut response = loop {
            match response_receiver.recv_timeout(Duration::from_millis(200)) {
                Ok(response) => break response,
                Err(mpsc::RecvTimeoutError::Timeout)
                    if !stop.load(Ordering::Acquire)
                        && command_started.elapsed() < command_deadline =>
                {
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    break EngineCommandResponse::error(
                        id,
                        if stop.load(Ordering::Acquire) {
                            "Attached command interrupted"
                        } else {
                            "Attached command timeout"
                        },
                        if stop.load(Ordering::Acquire) {
                            "The editor attach endpoint is shutting down."
                        } else {
                            "The editor did not respond before the command budget expired."
                        },
                    )
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break EngineCommandResponse::error(
                        id,
                        "Attached command unavailable",
                        "The editor command queue is unavailable.",
                    )
                }
            }
        };
        if track && mutation {
            let now = now_ms();
            let mut stamps = Vec::new();
            let mut entry_seq = 0_u64;
            if let Ok(mut hub) = collab.lock() {
                if response.ok && response.changed {
                    stamps = hub.apply_success(&resources, now);
                }
                if let Some(agent) = agent_id.as_deref() {
                    let identity = AgentIdentity {
                        id: agent.to_string(),
                        lane: request_lane.clone(),
                        ..AgentIdentity::default()
                    };
                    hub.touch_agent(&identity, harness, now);
                }
                let transaction_id = if response.ok {
                    response.transaction_id.map(|tx| tx.0.to_string())
                } else {
                    None
                };
                let undo_token = if response.ok {
                    response.undo_token.map(|token| token.0.to_string())
                } else {
                    None
                };
                let summary = response
                    .lines
                    .first()
                    .map(|line| format!("{}: {}", response.title, line))
                    .unwrap_or_else(|| response.title.clone());
                let cursor = Some(cursor_for(&journal_command, &resources));
                let entry = hub.record_journal(JournalInput {
                    agent_id: agent_id.clone(),
                    lane: request_lane.clone(),
                    command: journal_command.clone(),
                    ok: response.ok,
                    changed: response.changed,
                    revision: response.revision,
                    summary,
                    transaction_id,
                    undo_token,
                    resources: resources.clone(),
                    stamps: stamps.clone(),
                    cursor,
                    now_ms: now,
                });
                entry_seq = entry.seq;
                if response.ok && journal_command == "agent.undo" {
                    if let Some(token) = undo_token_to_forget.as_deref() {
                        hub.forget_undo_token(token);
                    }
                }
            }
            let original_data = std::mem::replace(&mut response.data, Value::Null);
            let mut map = match original_data {
                Value::Object(map) => map,
                Value::Null => Map::new(),
                other => {
                    let mut map = Map::new();
                    map.insert("value".into(), other);
                    map
                }
            };
            map.insert(
                "collab".to_string(),
                json!({
                    "agent_id": agent_id.clone(),
                    "lane": request_lane.clone(),
                    "resources": resources.clone(),
                    "stamps": stamps,
                    "journal_seq": entry_seq,
                }),
            );
            response.data = Value::Object(map);
            publish_collab_feed(&state, &collab);
        } else if track {
            publish_collab_feed(&state, &collab);
        }
        update_last_activity(&activity, original_command, &client_label, response.ok);
        publish_attach_status(&state, &activity);
        write_frame(&mut writer, IpcFrame::Response(response))?;
    }
    Ok(())
}

struct AttachClientGuard {
    state: Arc<Mutex<AttachedState>>,
    activity: Arc<AttachActivity>,
}

impl Drop for AttachClientGuard {
    fn drop(&mut self) {
        let _ = self
            .activity
            .clients
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                count.checked_sub(1)
            });
        publish_attach_status(&self.state, &self.activity);
    }
}

fn publish_attach_status(state: &Arc<Mutex<AttachedState>>, activity: &Arc<AttachActivity>) {
    let Ok(state) = state.lock() else {
        return;
    };
    let last = activity.last.lock().ok().and_then(|last| last.clone());
    let descriptor = &state.descriptor;
    let endpoint = if descriptor.address != "127.0.0.1:0" && !descriptor.token.is_empty() {
        Some(descriptor.address.clone())
    } else {
        None
    };
    attach_status::publish(AttachStatus {
        generation: activity.generation,
        enabled: state.enabled,
        listening: activity.listening.load(Ordering::Acquire),
        clients: activity.clients.load(Ordering::Acquire),
        project_path: state
            .discovery_project
            .clone()
            .or_else(|| descriptor.project_path.clone()),
        endpoint,
        revision: descriptor.revision,
        last,
    });
    if let Some(wakeup) = state.wakeup.as_ref() {
        let _ = wakeup.send_event(());
    }
}

fn harness_hint(client: &str) -> Option<&'static str> {
    let lower = client.to_ascii_lowercase();
    if lower.contains("mcp") {
        Some("mcp")
    } else if lower.contains("cli") {
        Some("cli")
    } else if lower.contains("agent") {
        Some("agent")
    } else {
        None
    }
}

fn update_last_activity(
    activity: &Arc<AttachActivity>,
    name: String,
    client_label: &str,
    ok: bool,
) {
    if let Ok(mut last) = activity.last.lock() {
        *last = Some(AttachLastCommand {
            name,
            client: client_label.to_string(),
            ok,
            at: Instant::now(),
        });
    }
}

fn project_path_from_state(state: &Arc<Mutex<AttachedState>>) -> Option<PathBuf> {
    let state = state.lock().ok()?;
    state
        .discovery_project
        .clone()
        .or_else(|| state.descriptor.project_path.clone())
}

fn ensure_cursor_overlay_process(project_path: &Path) {
    static OVERLAY: OnceLock<Mutex<Option<(PathBuf, std::process::Child)>>> = OnceLock::new();
    let Some(executable) = std::env::current_exe().ok().and_then(|editor| {
        editor.parent().map(|directory| {
            directory.join(if cfg!(windows) {
                "raf-agent-cursors.exe"
            } else {
                "raf-agent-cursors"
            })
        })
    }) else {
        return;
    };
    if !executable.is_file() {
        return;
    }
    let slot = OVERLAY.get_or_init(|| Mutex::new(None));
    let Ok(mut slot) = slot.lock() else {
        return;
    };
    if let Some((path, child)) = slot.as_mut() {
        if path == project_path && child.try_wait().ok().flatten().is_none() {
            return;
        }
    }
    let mut command = Command::new(&executable);
    command
        .arg("--project")
        .arg(project_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    if let Ok(child) = command.spawn() {
        *slot = Some((project_path.to_path_buf(), child));
    }
}

fn write_agent_cursor_override(state: &Arc<Mutex<AttachedState>>, enabled: bool) {
    let Some(project_path) = project_path_from_state(state) else {
        return;
    };
    let directory = project_path.join(raf_core::ATTACH_DIRECTORY);
    if fs::create_dir_all(&directory).is_ok() {
        write_json_atomic(
            &directory.join(AGENT_CURSORS_OVERRIDE_FILE),
            &json!({ "enabled": enabled }),
        );
    }
}

fn write_json_atomic(path: &Path, value: &Value) {
    let Ok(bytes) = serde_json::to_vec_pretty(value) else {
        return;
    };
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    if fs::write(&temporary, &bytes).is_err() {
        return;
    }
    let _ = fs::remove_file(path);
    if fs::rename(&temporary, path).is_err() {
        let _ = fs::remove_file(&temporary);
    }
}

fn read_enabled_override(directory: &Path) -> Option<bool> {
    let bytes = fs::read(directory.join(AGENT_CURSORS_OVERRIDE_FILE)).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value.get("enabled").and_then(Value::as_bool)
}

fn read_overlay_detected(directory: &Path, now: u64) -> bool {
    let Some(bytes) = fs::read(directory.join(CURSOR_OVERLAY_FILE)).ok() else {
        return false;
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    let updated = value
        .get("updated_at_ms")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let pid = value
        .get("pid")
        .and_then(Value::as_u64)
        .filter(|pid| *pid > 0);
    pid.is_some() && now.saturating_sub(updated) <= 10_000
}

fn publish_collab_feed(state: &Arc<Mutex<AttachedState>>, collab: &Arc<Mutex<CollabHub>>) {
    static FEED_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let (project_path, descriptor) = {
        let Ok(state) = state.lock() else {
            return;
        };
        (
            state
                .discovery_project
                .clone()
                .or_else(|| state.descriptor.project_path.clone()),
            state.descriptor.clone(),
        )
    };
    let Some(project_path) = project_path else {
        return;
    };
    let directory = project_path.join(raf_core::ATTACH_DIRECTORY);
    if fs::create_dir_all(&directory).is_err() {
        return;
    }
    let guard = FEED_LOCK.get_or_init(|| Mutex::new(()));
    let Ok(_lock) = guard.lock() else {
        return;
    };
    let now = now_ms();
    let override_enabled = read_enabled_override(&directory);
    let overlay_detected = read_overlay_detected(&directory, now);
    let (feed, journal) = {
        let Ok(mut hub) = collab.lock() else {
            return;
        };
        if let Some(enabled) = override_enabled {
            hub.set_overlay_enabled(enabled);
        }
        let name = project_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("project");
        (
            hub.presence_json(now, name, descriptor.process_id, overlay_detected),
            hub.journal_snapshot_json(256),
        )
    };
    write_json_atomic(&directory.join(CURSOR_FEED_FILE), &feed);
    write_json_atomic(&directory.join(JOURNAL_SNAPSHOT_FILE), &journal);
}

#[allow(clippy::too_many_arguments)]
fn respond_collab_error(
    state: &Arc<Mutex<AttachedState>>,
    activity: &Arc<AttachActivity>,
    collab: &Arc<Mutex<CollabHub>>,
    writer: &mut impl Write,
    id: raf_core::CommandId,
    title: &str,
    data: Value,
    message: &str,
    command_name: &str,
    client_label: &str,
) -> Result<(), String> {
    let mut response = EngineCommandResponse::error(id, title, message);
    response.revision = state
        .lock()
        .map(|state| state.descriptor.revision)
        .unwrap_or(0);
    response.data = data;
    publish_collab_feed(state, collab);
    update_last_activity(activity, command_name.to_string(), client_label, false);
    publish_attach_status(state, activity);
    write_frame(writer, IpcFrame::Response(response))
}

fn write_frame(writer: &mut impl Write, frame: IpcFrame) -> Result<(), String> {
    let encoded = encode_frame(&frame)?;
    writer
        .write_all(encoded.as_bytes())
        .and_then(|_| writer.flush())
        .map_err(|error| format!("write attached frame: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use raf_core::{AttachHello, CommandSource, EngineCommandRequest, ProjectType};
    use serde_json::json;
    use std::io::{BufRead, BufReader, BufWriter};
    use std::net::TcpStream;
    use std::time::Instant;

    #[test]
    fn disabled_host_is_safe_for_startup_failure() {
        let host = AttachedCommandHost::disabled();
        assert!(!host.is_available());
        assert!(host.drain().is_empty());
    }

    #[test]
    fn loopback_handshake_queues_a_project_scoped_command() {
        let root = std::env::temp_dir().join(format!("raf-attached-test-{}", uuid::Uuid::new_v4()));
        let project = Project::create("Harness", ProjectType::Game, &root).unwrap();
        let host = AttachedCommandHost::try_start(true).unwrap();
        host.update_project(Some(&project), 7, None, None, vec!["game.add".to_string()]);
        let descriptor = host.descriptor();
        let stream =
            TcpStream::connect(descriptor.address.parse::<std::net::SocketAddr>().unwrap())
                .unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let reader_stream = stream.try_clone().unwrap();
        let mut writer = BufWriter::new(stream);
        let mut reader = BufReader::new(reader_stream);
        write_frame(
            &mut writer,
            IpcFrame::Hello(AttachHello::new("raf-test", &descriptor)),
        )
        .unwrap();
        assert!(
            matches!(read_test_frame(&mut reader).unwrap(), IpcFrame::Welcome(welcome) if welcome.accepted)
        );

        let request =
            EngineCommandRequest::new("game.describe_scene", json!({}), CommandSource::Ipc);
        let request_id = request.id;
        write_frame(&mut writer, IpcFrame::Command(request)).unwrap();
        let started = Instant::now();
        let pending = loop {
            if let Some(pending) = host.drain().into_iter().next() {
                break pending;
            }
            assert!(started.elapsed() < Duration::from_secs(2));
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(pending.project_id, Some(project.id));
        assert_eq!(pending.request.source, CommandSource::Ipc);
        host.respond(
            pending,
            EngineCommandResponse::error(request_id, "ok", "test"),
        );
        assert!(
            matches!(read_test_frame(&mut reader).unwrap(), IpcFrame::Response(response) if response.id == request_id)
        );
        drop(writer);
        drop(reader);
        drop(host);
        let _ = std::fs::remove_dir_all(root);
    }

    fn read_test_frame(reader: &mut impl BufRead) -> Result<IpcFrame, String> {
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .map_err(|error| error.to_string())?;
        decode_frame(&line)
    }
}
