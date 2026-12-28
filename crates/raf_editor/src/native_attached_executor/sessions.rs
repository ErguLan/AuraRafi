//! Session commands of the attached boundary.
//!
//! The registry decides which session is active, but the live document
//! belongs to the editor. Activating a session therefore reloads the scene,
//! the node graph, the electronics documents and the undo ledger, so the next
//! command observes the session it asked for.

use super::*;

/// A session change the application still has to apply to its live document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttachedSessionSwitch {
    pub session_id: SessionId,
    pub session_name: String,
}

/// Commands that activate a session in the registry and in the live document.

pub(super) fn execute_attached_session_write(
    request: &EngineCommandRequest,
    project: Option<&Project>,
    revision: u64,
) -> EngineCommandResponse {
    let Some(project) = project else {
        return EngineCommandResponse::error(
            request.id,
            "Session command",
            "No project is open in the attached editor.",
        );
    };
    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    let mut registry = ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
    let mut events = Vec::new();
    let parsed = ParsedCommand {
        raw: normalized.clone(),
        name: normalized.clone(),
        args: std::collections::BTreeMap::new(),
        positional: Vec::new(),
        structured_args: Some(request.params.clone()),
    };
    let output = crate::commands::sessions::execute(
        &normalized,
        &parsed,
        &mut SessionCommandContext {
            project: Some(project),
            registry: &mut registry,
            events: &mut events,
        },
    );
    for event in events {
        let SessionCommandEvent::Activate(id) = event;
        registry.set_active(id);
    }
    let ok = !matches!(output.level, crate::commands::output::CommandLevel::Error);
    let mut response = metadata_response(
        request.id,
        &output.title,
        output.lines,
        output.json,
        revision,
    );
    response.ok = ok;
    // Session registry and UI-document changes are project files, not scene
    // history. The attached scene revision intentionally stays unchanged.
    response.changed = false;
    if let Some(object) = response.data.as_object_mut() {
        object.insert("browser_changed".to_string(), Value::Bool(output.changed));
    }
    response
}

pub(super) fn is_attached_session_activation_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "session.open" | "session.use" | "session.activate"
    )
}

/// Activates a session in the registry, reloads the live document through
/// the shared session-switch path and reports the switch so the application
/// can drop chrome state belonging to the previous session.
#[allow(clippy::too_many_arguments)]
pub(super) fn execute_attached_session_activation(
    request: &EngineCommandRequest,
    project: Option<&Project>,
    scene: &mut SceneGraph,
    runtime: Option<&mut NativeEditorRuntime>,
    electronics: &mut Option<NativeElectronicsEditor>,
    _agents: &mut crate::agent_service::AgentService,
    workbench: Option<&mut NativeGameWorkbench>,
    ledger: &mut TransactionLedger,
    revision: u64,
) -> (EngineCommandResponse, Option<AttachedSessionSwitch>) {
    let Some(project) = project else {
        return (
            EngineCommandResponse::error(
                request.id,
                "Session command",
                "No project is open in the attached editor.",
            ),
            None,
        );
    };
    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    let mapped = if normalized == "session.use" || normalized == "session.activate" {
        "session.open".to_string()
    } else {
        normalized.clone()
    };
    let mut registry = ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
    let previous = registry.active_session;
    let mut events = Vec::new();
    let parsed = ParsedCommand {
        raw: normalized.clone(),
        name: mapped.clone(),
        args: std::collections::BTreeMap::new(),
        positional: Vec::new(),
        structured_args: Some(request.params.clone()),
    };
    let output = crate::commands::sessions::execute(
        &mapped,
        &parsed,
        &mut SessionCommandContext {
            project: Some(project),
            registry: &mut registry,
            events: &mut events,
        },
    );
    let ok = !matches!(output.level, crate::commands::output::CommandLevel::Error);
    let mut switch = None;
    for event in events {
        let SessionCommandEvent::Activate(id) = event;
        if registry.set_active(id) {
            switch = Some(id);
        }
    }
    if !ok || switch.is_none() {
        let mut response = metadata_response(
            request.id,
            &output.title,
            output.lines,
            output.json,
            revision,
        );
        response.ok = false;
        return (response, None);
    }
    let id = switch.unwrap();
    if let Err(error) = registry.save(&project.path) {
        return (
            EngineCommandResponse::error(request.id, "Session command", error),
            None,
        );
    }
    let session_name = registry
        .sessions
        .iter()
        .find(|session| session.id == id)
        .map(|session| session.name.clone())
        .unwrap_or_default();
    let reloaded = previous != id;
    if reloaded {
        let Some(runtime) = runtime else {
            return (
                EngineCommandResponse::error(
                    request.id,
                    "Session command",
                    "The native editor runtime is not ready to switch sessions.",
                ),
                None,
            );
        };
        if let Err(error) = crate::native_session_switch::reload_session_documents(
            project,
            previous,
            id,
            scene,
            runtime,
            electronics,
            ledger,
        ) {
            return (
                EngineCommandResponse::error(request.id, "Session command", error),
                None,
            );
        }
    }
    if let Some(workbench) = workbench {
        workbench.set_agent_sessions(project, registry.clone());
    }
    let mut response = metadata_response(
        request.id,
        &output.title,
        output.lines,
        output.json,
        revision,
    );
    response.ok = true;
    response.changed = reloaded;
    (
        response,
        Some(AttachedSessionSwitch {
            session_id: id,
            session_name,
        }),
    )
}

/// Activates a session and reloads the live document.
///
/// The registry is the bookkeeping; the editor document is the truth an agent
/// observes. A registry-only switch would leave the editor showing the
/// previous session and every following command reading the wrong scene.
#[allow(clippy::too_many_arguments)]
pub(super) fn is_asset_admin_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "assets.delete" | "assets.refresh"
    )
}

pub(super) fn is_attached_session_write_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "session.create" | "session.duplicate" | "session.rename" | "session.mount_ui"
    )
}
