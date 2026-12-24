//! CLI/MCP attached-command boundary for the native editor.
//!
//! Attached authoring commands enter through the same domain command gateway
//! used by the native editor. This module owns only transport adaptation and
//! revision responses; document mutation remains in the domain controllers.

pub(crate) mod batch;
mod project_settings;
mod runtime;
mod sessions;
mod documents;
mod performance;
mod tasks;
mod viewport_capture;
mod runtime_checks;

use self::runtime_checks::RuntimeCaptureChecks;
use raf_core::agent_context::{self, AgentObservationResult};
use raf_core::capabilities::{CapabilityCatalog, CapabilityDefinition};
use raf_core::config::EngineSettings;
use raf_core::i18n::t;
use raf_core::performance::{
    BenchmarkPhase, BenchmarkProject, BenchmarkStore, PerformanceEnvironment,
    DEFAULT_WINDOW_SECONDS,
};
use raf_core::project::{Project, ProjectType};
use raf_core::scene::ParticleQuality;
use raf_core::scene::{SceneGraph, SceneNodeId};
use raf_core::session::{ProjectSession, ProjectSessionRegistry, SessionId};
use raf_core::{
    ArtifactRef, CommandEndpoint, CommandSource, EngineCommandRequest, EngineCommandResponse,
    Language, TransactionId, TransactionLedger, UndoToken,
};
use raf_runtime::manifest::{RuntimeHostSettings, RuntimeManifest};
use raf_runtime::{RuntimeControl, RuntimeStatus};
use serde_json::{json, Value};
use std::io::Read;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::agent_artifacts::capture_viewport_artifact;
pub(super) use project_settings::apply_project_settings_patch;
use project_settings::project_settings_patch_is_object;
pub(crate) use runtime::{
    read_last_runtime_report, runtime_state_value, submit_headless_capture, RuntimeCaptureTicket,
};
use runtime::{defer_headless_runtime, execute_attached_runtime};
pub(crate) use sessions::AttachedSessionSwitch;
use sessions::{
    execute_attached_session_activation, execute_attached_session_write, is_asset_admin_command,
    is_attached_session_activation_command, is_attached_session_write_command,
};
use documents::{
    execute_attached_metadata, execute_attached_project_save, execute_attached_undo,
    is_attached_undo_command, is_editor_history_command, is_gameplay_audit_command,
    is_project_save_command, is_viewport_capture_command, is_visual_review_command,
};
use performance::{execute_attached_performance, graphics_status, is_performance_command};
use tasks::{execute_attached_task, execute_attached_visual_review, is_task_command};
use viewport_capture::execute_attached_viewport_capture;
use crate::agent_context::{resolve_target, AgentObservationContext};
use crate::agent_executor::{capture_request, capture_target_values};
use crate::agent_scene_capture::{capture_scene_angle, stitch_contact_sheet};
use crate::attached::{AttachedCommandHost, PendingAttachedCommand};
use crate::commands::game::{
    GameCommandContext, GameViewportPort, HeadlessGameViewportPort, SceneSelectionState,
};
use crate::commands::gateway::{response_from_output, CommandGateway, ParsedCommandExecutor};
use crate::commands::output::CommandOutput;
use crate::commands::parser::ParsedCommand;
use crate::commands::sessions::{SessionCommandContext, SessionCommandEvent};
use crate::electronics_controller::NativeElectronicsEditor;
use crate::native_editor_runtime::NativeEditorRuntime;
use crate::native_game_runtime::NativeRuntimeController;
use crate::native_project_controller::save_project_document;
use crate::native_runtime_log::{
    read_bounded_tail, resolve_player_executable, PlayerExecutableKind,
};
use crate::native_workbench::NativeGameWorkbench;
use crate::performance_telemetry;

struct NativeGameCommandExecutor<'a> {
    scene: &'a mut SceneGraph,
    selection: &'a mut SceneSelectionState,
    viewport: &'a mut dyn GameViewportPort,
    assets_root: Option<std::path::PathBuf>,
}

struct NativeElectronicsCommandExecutor<'a> {
    editor: &'a mut NativeElectronicsEditor,
}

struct NativeElectronicsUiCommandExecutor<'a> {
    editor: &'a mut NativeElectronicsEditor,
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AttachedPollResult {
    pub changed: bool,
    pub document_saved: bool,
    pub project_settings_changed: bool,
    pub open_project: Option<PathBuf>,
    /// Session the application still has to mount in its live document.
    pub session_switch: Option<AttachedSessionSwitch>,
    /// Fingerprint of the final scene when this packet changed it. Computed
    /// once per packet, not once per command, and reused by the ledger.
    pub document_fingerprint: Option<u64>,
}


impl ParsedCommandExecutor for NativeElectronicsUiCommandExecutor<'_> {
    fn execute_parsed(&mut self, command: &ParsedCommand) -> CommandOutput {
        let ui_command = command
            .structured_arg("ui_command")
            .and_then(Value::as_str)
            .unwrap_or_else(|| command.raw.trim_start_matches('/'));
        match ui_command {
            "electronics.analysis.drc" => {
                self.editor.start_drc_analysis();
                return CommandOutput::changed(
                    "Electronics DRC",
                    vec!["DRC started in the background".to_string()],
                    serde_json::json!({"ok": true, "command": command.name, "status": "running"}),
                );
            }
            "electronics.analysis.simulation" => {
                self.editor.start_simulation_analysis();
                return CommandOutput::changed(
                    "Electronics simulation",
                    vec!["DC simulation started in the background".to_string()],
                    serde_json::json!({"ok": true, "command": command.name, "status": "running"}),
                );
            }
            "electronics.analysis.cancel" => {
                self.editor.cancel_analysis();
                return CommandOutput::changed(
                    "Electronics analysis",
                    vec!["Analysis cancellation requested".to_string()],
                    serde_json::json!({"ok": true, "command": command.name, "status": "cancelled"}),
                );
            }
            _ => {}
        }
        if ui_command == "electronics.fabrication.deliver" {
            let Some(folder) = crate::folder_picker::pick_output_folder(&t(
                "electronics.fabrication.deliver",
                self.editor.language(),
            )) else {
                return CommandOutput::info(
                    "PCB",
                    Vec::new(),
                    serde_json::json!({"ok":true,"cancelled":true}),
                );
            };
            return match self.editor.deliver_fabrication_zip(&folder) {
                Ok(path) => CommandOutput::info(
                    "PCB",
                    vec![path.display().to_string()],
                    serde_json::json!({"ok":true,"path":path}),
                ),
                Err(error) => CommandOutput::error("PCB", error),
            };
        }
        if ui_command == "electronics.fabrication.export" {
            return match self.editor.export_physical_pcb() {
                Ok(path) => CommandOutput::info(
                    "PCB manufacturing files",
                    vec![path.display().to_string()],
                    serde_json::json!({"ok":true,"path":path,"format":"gerber-excellon","assembly_ready":false}),
                ),
                Err(error) => CommandOutput::error("PCB manufacturing files", error),
            };
        }
        if let Some(payload) = ui_command.strip_prefix("electronics.footprint.assign_for:") {
            return match self.editor.execute_footprint_assignment(payload) {
                Ok(changed) => {
                    let mut output = CommandOutput::info(
                        "PCB footprint",
                        Vec::new(),
                        serde_json::json!({"ok":true}),
                    );
                    output.changed = changed;
                    output
                }
                Err(error) => CommandOutput::error("PCB footprint", error),
            };
        }
        if self.editor.apply_ui_command(ui_command) {
            CommandOutput::changed(
                "Electronics UI command",
                vec![format!("Applied {ui_command}")],
                serde_json::json!({"ok": true, "command": ui_command}),
            )
        } else {
            CommandOutput::error(
                "Electronics UI command",
                format!("Unknown native Electronics UI command: {ui_command}"),
            )
        }
    }
}

pub(crate) fn execute_native_ui_intent(
    editor: &mut NativeElectronicsEditor,
    ledger: &mut TransactionLedger,
    command_name: &str,
) -> EngineCommandResponse {
    let executor = NativeElectronicsUiCommandExecutor { editor };
    let mut gateway = CommandGateway {
        executor,
        ledger: std::mem::take(ledger),
    };
    let response = gateway.execute(EngineCommandRequest::new(
        // Names carry verbs; data stays in structured arguments so spaces,
        // Unicode and capitalization in document identities survive transport.
        command_name.split(':').next().unwrap_or(command_name),
        serde_json::json!({"ui_command": command_name}),
        CommandSource::RafUi,
    ));
    *ledger = gateway.ledger;
    response
}

impl ParsedCommandExecutor for NativeElectronicsCommandExecutor<'_> {
    fn execute_parsed(&mut self, command: &ParsedCommand) -> CommandOutput {
        self.editor.execute_catalog_command(&command.name, command)
    }
}

impl ParsedCommandExecutor for NativeGameCommandExecutor<'_> {
    fn verify_output(
        &self,
        command: &ParsedCommand,
        output: &CommandOutput,
    ) -> Option<raf_core::VerificationSummary> {
        if !output.changed
            || !matches!(
                command.name.as_str(),
                "game.build"
                    | "game.batch"
                    | "game.reconcile"
                    | "game.repair"
                    | "game.add"
                    | "game.update"
            )
        {
            return None;
        }
        let params = command.structured_args.as_ref()?;
        let failures = crate::agent_executor::verify_postconditions(
            &command.name,
            params,
            &output.json,
            self.scene,
        );
        Some(raf_core::VerificationSummary {
            status: if failures.is_empty() {
                "passed"
            } else {
                "failed"
            }
            .into(),
            checks: vec!["Effective scene values checked against the requested operation.".into()],
            failures,
        })
    }

    fn scene_entity_count(&self) -> Option<usize> {
        Some(self.scene.all_live_ids().len())
    }

    fn execute_parsed(&mut self, command: &ParsedCommand) -> CommandOutput {
        let _project_root = crate::commands::game::bind_project_root(
            self.assets_root
                .as_deref()
                .and_then(|path| path.parent().map(Path::to_path_buf)),
        );
        if command.name.starts_with("lighting.") {
            return crate::commands::lighting::execute(command, self.scene);
        }
        if crate::commands::ui::supports(&command.name) {
            return crate::commands::ui::execute(command, self.assets_root.as_deref(), false);
        }
        if matches!(
            command.name.as_str(),
            "script.list"
                | "script.validate"
                | "script.run"
                | "script.compile_nodes"
                | "script.create"
                | "script.write"
                | "script.attach"
                | "script.detach"
        ) {
            let mut context = crate::commands::script::ScriptCommandContext {
                scene: self.scene,
                assets_root: self.assets_root.as_deref(),
                editor_view: None,
            };
            return crate::commands::script::execute(&command.name, command, &mut context);
        }
        if command.name.starts_with("behavior.")
            || command.name.starts_with("prefab.")
            || command.name.starts_with("assembly.")
        {
            let mut context = crate::commands::script::ScriptCommandContext {
                scene: self.scene,
                assets_root: self.assets_root.as_deref(),
                editor_view: None,
            };
            return crate::commands::behavior::execute(command, &mut context, false);
        }
        let mut context = GameCommandContext {
            scene: self.scene,
            selection: self.selection,
            viewport: self.viewport,
        };
        crate::commands::game::execute(&command.name, command, &mut context)
    }

    fn preview_parsed(&mut self, command: &ParsedCommand) -> CommandOutput {
        if command.name == "game.mesh" && command.arg("action") == Some("export") {
            let mut preview = command.clone();
            preview.args.insert("dry_run".into(), "true".into());
            let mut scene = self.scene.clone();
            let mut selection = SceneSelectionState::default();
            let mut viewport = crate::commands::game::HeadlessGameViewportPort::default();
            let _root = crate::commands::game::bind_project_root(
                self.assets_root
                    .as_deref()
                    .and_then(|p| p.parent().map(Path::to_path_buf)),
            );
            return crate::commands::game::execute(
                "game.mesh",
                &preview,
                &mut GameCommandContext {
                    scene: &mut scene,
                    selection: &mut selection,
                    viewport: &mut viewport,
                },
            );
        }
        let _project_root = crate::commands::game::bind_project_root(
            self.assets_root
                .as_deref()
                .and_then(|path| path.parent().map(Path::to_path_buf)),
        );
        let mut scene = self.scene.clone();
        if crate::commands::ui::supports(&command.name) {
            return crate::commands::ui::execute(command, self.assets_root.as_deref(), true);
        }
        if command.name.starts_with("lighting.") {
            return crate::commands::lighting::execute(command, &mut scene);
        }
        if matches!(
            command.name.as_str(),
            "script.list" | "script.validate" | "script.run" | "script.compile_nodes"
        ) {
            let mut context = crate::commands::script::ScriptCommandContext {
                scene: &mut scene,
                assets_root: self.assets_root.as_deref(),
                editor_view: None,
            };
            return crate::commands::script::execute(&command.name, command, &mut context);
        }
        if command.name == "script.write" {
            return crate::commands::script::preview_write(command);
        }
        if command.name.starts_with("world.brief") {
            let action = command
                .structured_arg("action")
                .and_then(Value::as_str)
                .unwrap_or_else(|| {
                    if command.name.ends_with(".write") {
                        "write"
                    } else {
                        "read"
                    }
                });
            if action.eq_ignore_ascii_case("write") || action.eq_ignore_ascii_case("set") {
                return CommandOutput::info(
                    "World brief preview",
                    vec!["No project file was written.".to_string()],
                    serde_json::json!({
                        "ok": true,
                        "preview": true,
                        "changed": false,
                        "action": "write",
                        "brief": command.structured_arg("brief").cloned().or_else(|| command.structured_arg("content").cloned()),
                    }),
                );
            }
        }
        if command.name.starts_with("world.recipe") {
            let action = command
                .structured_arg("action")
                .and_then(Value::as_str)
                .unwrap_or("list")
                .to_ascii_lowercase();
            if matches!(
                action.as_str(),
                "save" | "delete" | "remove" | "apply" | "instantiate"
            ) {
                return CommandOutput::info(
                    "World recipe preview",
                    vec!["No recipe file was written or removed.".to_string()],
                    serde_json::json!({
                        "ok": true,
                        "preview": true,
                        "changed": false,
                        "action": action,
                        "name": command.structured_arg("name").cloned(),
                    }),
                );
            }
        }
        if command.name == "game.commit" {
            let plan_id = command
                .structured_arg("plan_id")
                .and_then(Value::as_str)
                .or_else(|| command.arg("plan_id"))
                .unwrap_or_default();
            return CommandOutput::info(
                "World plan commit preview",
                vec![
                    "No scene state was changed.".to_string(),
                    format!("plan: {plan_id}"),
                ],
                serde_json::json!({
                    "ok": true,
                    "preview": true,
                    "changed": false,
                    "plan_id": plan_id,
                }),
            );
        }
        if command.name == "game.cancel" {
            let plan_id = command
                .structured_arg("plan_id")
                .and_then(Value::as_str)
                .or_else(|| command.arg("plan_id"))
                .unwrap_or_default();
            return CommandOutput::info(
                "World plan cancel preview",
                vec![
                    "No plan file was changed.".to_string(),
                    format!("plan: {plan_id}"),
                ],
                serde_json::json!({
                    "ok": true,
                    "preview": true,
                    "changed": false,
                    "plan_id": plan_id,
                }),
            );
        }
        if matches!(
            command.name.as_str(),
            "script.create" | "script.attach" | "script.detach"
        ) {
            let mut output = CommandOutput::changed(
                format!("Preview {}", command.name),
                vec!["No project script or file was written.".to_string()],
                serde_json::json!({
                    "command": command.name,
                    "params": command.args,
                    "preview": true
                }),
            );
            output.changed = false;
            return output;
        }
        if command.name.starts_with("behavior.")
            || command.name.starts_with("prefab.")
            || command.name.starts_with("assembly.")
        {
            let mut context = crate::commands::script::ScriptCommandContext {
                scene: &mut scene,
                assets_root: self.assets_root.as_deref(),
                editor_view: None,
            };
            return crate::commands::behavior::execute(command, &mut context, true);
        }
        let mut selection = self.selection.clone();
        let mut viewport = HeadlessGameViewportPort::default();
        viewport.set_selected_ids(selection.selected_nodes.clone());
        let mut context = GameCommandContext {
            scene: &mut scene,
            selection: &mut selection,
            viewport: &mut viewport,
        };
        crate::commands::game::execute_with_mode(&command.name, command, &mut context, true)
    }
}

pub(crate) fn poll_attached_commands(
    attached_host: &mut AttachedCommandHost,
    pending: Vec<PendingAttachedCommand>,
    attached_ledger: &mut TransactionLedger,
    runtime: Option<&mut NativeEditorRuntime>,
    game_runtime: Option<&mut NativeRuntimeController>,
    mut workbench: Option<&mut NativeGameWorkbench>,
    scene: &mut SceneGraph,
    electronics: &mut Option<NativeElectronicsEditor>,
    mut project: Option<&mut Project>,
    agents: &mut crate::agent_service::AgentService,
    project_assets: &[String],
    catalog_pending: bool,
    catalog_error: Option<&str>,
    language: Language,
    settings: &EngineSettings,
) -> AttachedPollResult {
    if pending.is_empty() {
        return AttachedPollResult::default();
    }
    let mut any_changed = false;
    let mut document_saved = false;
    let mut project_settings_changed = false;
    let mut open_project = None;
    let mut session_switch = None;
    let mut runtime = runtime;
    let mut game_runtime = game_runtime;
    let save_queue = workbench
        .as_deref()
        .map(NativeGameWorkbench::agent_save_queue);
    for command in pending {
        let request_id = command.request.id;
        if command.request.name.starts_with("runtime.") {
            let node_graph = runtime
                .as_deref()
                .map(|runtime| runtime.node_graph().clone());
            if defer_headless_runtime(
                &command.request,
                project.as_deref(),
                scene,
                node_graph.as_ref(),
                settings,
                attached_ledger.revision(),
                language,
                command.responder(),
            ) {
                continue;
            }
            let response = execute_attached_runtime(
                &command.request,
                project.as_deref(),
                scene,
                node_graph.as_ref(),
                None,
                None,
                settings,
                game_runtime.as_deref_mut(),
                attached_ledger.revision(),
                language,
            );
            attached_host.respond(command, response);
            continue;
        }
        if is_project_settings_command(&command.request.name) {
            let response = match project.as_deref_mut() {
                Some(project) => execute_attached_project_settings(
                    &command.request,
                    project,
                    scene,
                    attached_ledger.revision(),
                ),
                None => EngineCommandResponse::error(
                    request_id,
                    "Project settings",
                    "No project is open in the attached editor.",
                ),
            };
            project_settings_changed |= response.changed;
            attached_host.respond(command, response);
            continue;
        }
        if is_attached_session_write_command(&command.request.name) {
            let response = execute_attached_session_write(
                &command.request,
                project.as_deref(),
                attached_ledger.revision(),
            );
            attached_host.respond(command, response);
            continue;
        }
        if is_asset_admin_command(&command.request.name) {
            let response = execute_attached_asset_admin(
                &command.request,
                project.as_deref(),
                scene,
                workbench.as_deref_mut(),
                attached_ledger.revision(),
            );
            any_changed |= response.changed;
            attached_host.respond(command, response);
            continue;
        }
        if command
            .request
            .name
            .trim_start_matches('/')
            .eq_ignore_ascii_case("project.open")
        {
            let path = command
                .request
                .params
                .get("path")
                .and_then(Value::as_str)
                .map(PathBuf::from);
            let Some(path) = path else {
                attached_host.respond(
                    command,
                    EngineCommandResponse::error(request_id, "Project open", "path is required."),
                );
                continue;
            };
            if !path.join("project.ron").is_file() {
                attached_host.respond(
                    command,
                    EngineCommandResponse::error(
                        request_id,
                        "Project open",
                        format!("No AuraRafi project was found at {}.", path.display()),
                    ),
                );
                continue;
            }
            let mut response = metadata_response(
                request_id,
                "Project open queued",
                vec![format!("Opening {}.", path.display())],
                serde_json::json!({
                    "queued": true,
                    "path": path,
                }),
                attached_ledger.revision(),
            );
            response.ok = true;
            attached_host.respond(command, response);
            open_project = Some(path);
            continue;
        }
        let selected = runtime
            .as_deref()
            .map(|runtime| runtime.game_viewport().selected.clone())
            .unwrap_or_default();
        if is_project_save_command(&command.request.name) {
            let response = execute_attached_project_save(
                &command.request,
                project.as_deref(),
                runtime.as_deref(),
                scene,
                electronics.as_mut(),
                attached_ledger,
                language,
                save_queue.as_ref(),
            );
            document_saved |= response.ok
                && response
                    .data
                    .get("saved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            attached_host.respond(command, response);
            continue;
        }
        if is_attached_session_activation_command(&command.request.name) {
            let revision = attached_ledger.revision();
            let (response, switch) = execute_attached_session_activation(
                &command.request,
                project.as_deref(),
                scene,
                runtime.as_deref_mut(),
                electronics,
                agents,
                workbench.as_deref_mut(),
                attached_ledger,
                revision,
            );
            if let Some(switch) = switch {
                attached_host.update_session(
                    Some(switch.session_id.0),
                    Some(switch.session_name.clone()),
                );
                session_switch = Some(switch);
                any_changed = true;
            }
            attached_host.respond(command, response);
            continue;
        }
        if is_viewport_capture_command(&command.request.name) {
            let response = execute_attached_viewport_capture(
                &command.request,
                runtime.as_deref_mut(),
                scene,
                project.as_deref(),
                &selected,
                attached_ledger.revision(),
                language,
            );
            attached_host.respond(command, response);
            continue;
        }
        if is_visual_review_command(&command.request.name) {
            let response = execute_attached_visual_review(
                &command.request,
                project.as_deref(),
                settings,
                attached_ledger.revision(),
                language,
            );
            attached_host.respond(command, response);
            continue;
        }
        if is_performance_command(&command.request.name) {
            let response = execute_attached_performance(
                &command.request,
                runtime.as_deref_mut(),
                project.as_deref(),
                scene,
                attached_ledger.revision(),
            );
            attached_host.respond(command, response);
            continue;
        }
        if is_gameplay_audit_command(&command.request.name) {
            let selection = SceneSelectionState {
                selected_node: selected.first().copied(),
                selected_nodes: selected.clone(),
            };
            let context = AgentObservationContext {
                scene,
                selection: &selection,
                project: project.as_deref(),
                assets: project_assets,
                active_session: "attached",
                revision: attached_ledger.revision(),
                catalog_pending,
                catalog_error,
            };
            let result = context.game_completion_audit();
            let mut response = metadata_response(
                command.request.id,
                &result.summary,
                result.details.clone(),
                result.data.clone(),
                attached_ledger.revision(),
            );
            response.ok = result.ok;
            response.warnings = result.warnings;
            attached_host.respond(command, response);
            continue;
        }
        if is_task_command(&command.request.name) {
            let response = execute_attached_task(
                &command.request,
                workbench.as_deref_mut(),
                attached_ledger.revision(),
                language,
            );
            attached_host.respond(command, response);
            continue;
        }
        if command.request.name.starts_with("asset.") {
            let response = match workbench.as_deref_mut() {
                Some(workbench) => workbench.execute_asset_command(
                    &command.request,
                    project.as_deref(),
                    attached_ledger.revision(),
                ),
                None => EngineCommandResponse::error(
                    request_id,
                    "Assets unavailable",
                    "The native workbench is not ready",
                ),
            };
            attached_host.respond(command, response);
            continue;
        }
        let attached_revision = attached_ledger.revision();
        if let Some(mut response) = execute_attached_metadata(
            &command.request,
            project.as_deref(),
            scene,
            &selected,
            attached_ledger,
            attached_revision,
            project_assets,
            catalog_pending,
            catalog_error,
        ) {
            if matches!(
                command
                    .request
                    .name
                    .trim_start_matches('/')
                    .to_ascii_lowercase()
                    .as_str(),
                "engine.status" | "status"
            ) {
                response.data["graphics"] =
                    graphics_status(settings, project.as_deref(), scene, runtime.as_deref());
            }
            attached_host.respond(command, response);
            continue;
        }

        let Some(runtime) = runtime.as_deref_mut() else {
            attached_host.respond(
                command,
                EngineCommandResponse::error(
                    request_id,
                    "Editor unavailable",
                    "The native editor surface is not ready yet.",
                ),
            );
            continue;
        };

        if is_navigation_command(&command.request.name) {
            let response = execute_attached_navigation(
                &command.request,
                runtime,
                scene,
                attached_ledger.revision(),
            );
            attached_host.respond(command, response);
            continue;
        }

        if is_terrain_command(&command.request.name) {
            let response =
                execute_attached_terrain(&command.request, runtime, scene, attached_ledger);
            any_changed |= response.changed;
            attached_host.respond(command, response);
            continue;
        }

        if is_lighting_bake_command(&command.request.name) {
            let response = execute_attached_lighting_bake(
                &command.request,
                runtime,
                scene,
                project.as_deref(),
                attached_ledger.revision(),
            );
            attached_host.respond(command, response);
            continue;
        }

        if is_attached_undo_command(&command.request.name) {
            if project.is_none() {
                attached_host.respond(
                    command,
                    EngineCommandResponse::error(
                        request_id,
                        "No project is open",
                        "An attached undo token belongs to an open Game project.",
                    ),
                );
                continue;
            }
            let response = execute_attached_undo(&command.request, runtime, scene, attached_ledger);
            any_changed |= response.changed;
            if response.changed {
                runtime.graphics_mut().request_frame(
                    raf_render::api_graphic_basic::FrameInvalidation::DOCUMENT
                        | raf_render::api_graphic_basic::FrameInvalidation::UI,
                );
            }
            attached_host.respond(command, response);
            continue;
        }

        if is_editor_history_command(&command.request.name) {
            let normalized = command
                .request
                .name
                .trim_start_matches('/')
                .to_ascii_lowercase();
            let before = raf_core::agent_context::scene_fingerprint(scene);
            if normalized == "undo" {
                runtime.undo(scene);
            } else {
                runtime.redo(scene);
            }
            let after = raf_core::agent_context::scene_fingerprint(scene);
            let changed = before != after;
            if changed {
                attached_ledger.observe_document(crate::scene_history::scene_fingerprint(scene));
                runtime.graphics_mut().request_frame(
                    raf_render::api_graphic_basic::FrameInvalidation::DOCUMENT
                        | raf_render::api_graphic_basic::FrameInvalidation::UI,
                );
            }
            let revision = attached_ledger.revision();
            let mut response = metadata_response(
                command.request.id,
                if normalized == "undo" { "Undo" } else { "Redo" },
                vec![if changed {
                    format!("{normalized} applied to the document history.")
                } else {
                    format!("{normalized} had no document history entry to apply.")
                }],
                serde_json::json!({
                    "ok": true,
                    "history_action": normalized,
                    "changed": changed,
                    "revision": revision,
                }),
                revision,
            );
            response.changed = changed;
            any_changed |= changed;
            attached_host.respond(command, response);
            continue;
        }

        let mut game_before = None;
        let response = if project.is_none() {
            EngineCommandResponse::error(
                request_id,
                "No project is open",
                "Open a project before sending attached CLI/MCP authoring commands.",
            )
        } else if project.as_deref().is_some_and(|project| {
            project.project_type == raf_core::project::ProjectType::Electronics
        }) {
            let Some(editor) = electronics.as_mut() else {
                let response = EngineCommandResponse::error(
                    request_id,
                    "Electronics editor unavailable",
                    "The native Electronics document is not mounted yet.",
                );
                attached_host.respond(command, response);
                continue;
            };
            let executor = NativeElectronicsCommandExecutor { editor };
            let mut gateway = CommandGateway {
                executor,
                ledger: std::mem::take(attached_ledger),
            };
            let response = gateway.execute(command.request.clone());
            *attached_ledger = gateway.ledger;
            response
        } else {
            // One snapshot per game command feeds the editor history and the
            // attached undo token. The command gateway already reports whether
            // the graph changed, so no full-scene fingerprint is needed here.
            // A scene undo token cannot restore an asset on disk.
            let name = command
                .request
                .name
                .trim_start_matches('/')
                .to_ascii_lowercase();
            let file_only = matches!(
                name.as_str(),
                "particles.generate" | "particles.update" | "material.create"
            ) || (name == "game.material"
                && matches!(
                    command
                        .request
                        .params
                        .get("action")
                        .or_else(|| command.request.params.get("op"))
                        .and_then(serde_json::Value::as_str),
                    Some("create" | "create_from_texture" | "new")
                ));
            if !file_only && !command.request.dry_run {
                game_before = Some(scene.clone());
            }
            let current_selection = runtime.game_viewport().selected.clone();
            let mut selection = SceneSelectionState {
                selected_node: current_selection.first().copied(),
                selected_nodes: current_selection,
            };
            let executor = NativeGameCommandExecutor {
                scene,
                selection: &mut selection,
                viewport: runtime.game_viewport_mut(),
                assets_root: project.as_deref().map(|p| p.path.join("assets")),
            };
            let mut gateway = CommandGateway {
                executor,
                ledger: std::mem::take(attached_ledger),
            };
            let response = gateway.execute(command.request.clone());
            *attached_ledger = gateway.ledger;
            response
        };
        let mut response = response;
        if response.changed {
            if let (Some(transaction_id), Some(diff)) =
                (response.transaction_id, response.diff.clone())
            {
                attached_ledger.attach_diff(transaction_id, diff);
            }
            if let (Some(before), Some(transaction_id)) = (game_before, response.transaction_id) {
                if let Some(token) = runtime.record_attached_scene_change(
                    before,
                    scene,
                    attached_ledger.revision(),
                    response.changed,
                ) {
                    if attached_ledger.attach_undo_token(transaction_id, token) {
                        response.undo_token = Some(token);
                        response.undo_available = true;
                    }
                }
            }
        }
        any_changed |= response.changed;
        if response.changed {
            runtime.graphics_mut().request_frame(
                raf_render::api_graphic_basic::FrameInvalidation::DOCUMENT
                    | raf_render::api_graphic_basic::FrameInvalidation::UI,
            );
        }
        attached_host.respond(command, response);
    }
    attached_host.update_revision(attached_ledger.revision());
    AttachedPollResult {
        changed: any_changed,
        document_saved,
        project_settings_changed,
        open_project,
        session_switch,
        document_fingerprint: any_changed.then(|| crate::scene_history::scene_fingerprint(scene)),
    }
}

fn is_navigation_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "navigation.bake" | "navigation.info" | "navigation.debug"
    )
}

fn attached_param_string(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Routes CLI/MCP `navigation.*` through the same editor command surface used
/// by the console. The navigation owner is session-local; no scene mutation or
/// undo entry is created.
fn execute_attached_navigation(
    request: &EngineCommandRequest,
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    revision: u64,
) -> EngineCommandResponse {
    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    let mut args = std::collections::BTreeMap::new();
    if let Value::Object(params) = &request.params {
        for (key, value) in params {
            args.insert(key.clone(), attached_param_string(value));
        }
    }
    if request.dry_run {
        args.insert("dry_run".to_string(), "true".to_string());
    }
    let positional = ["action", "state", "mode"]
        .iter()
        .find_map(|key| args.get(*key).cloned())
        .into_iter()
        .collect();
    let parsed = ParsedCommand {
        raw: format!("/{normalized}"),
        name: normalized,
        args,
        positional,
        structured_args: Some(request.params.clone()),
    };
    let output = crate::navigation::execute_editor_command(runtime, scene, &parsed);
    let mut response = response_from_output(request.id, output);
    response.revision = revision;
    response.metrics = serde_json::json!({"attached": true, "navigation": true});
    response
}

fn is_terrain_command(name: &str) -> bool {
    name.trim_start_matches('/')
        .to_ascii_lowercase()
        .starts_with("terrain.")
}

fn is_lighting_bake_command(name: &str) -> bool {
    name.trim_start_matches('/').to_ascii_lowercase().as_str() == "lighting.bake"
}

fn parsed_attached_command(request: &EngineCommandRequest, normalized: String) -> ParsedCommand {
    let mut args = std::collections::BTreeMap::new();
    if let Value::Object(params) = &request.params {
        for (key, value) in params {
            args.insert(key.clone(), attached_param_string(value));
        }
    }
    let mut structured_args = request.params.clone();
    if request.dry_run {
        args.insert("dry_run".to_string(), "true".to_string());
        if let Value::Object(params) = &mut structured_args {
            params.insert("dry_run".to_string(), Value::Bool(true));
        }
    }
    let positional = ["path", "asset", "terrain", "action"]
        .iter()
        .find_map(|key| args.get(*key).cloned())
        .into_iter()
        .collect();
    ParsedCommand {
        raw: format!("/{normalized}"),
        name: normalized,
        args,
        positional,
        structured_args: Some(structured_args),
    }
}

/// Routes CLI/MCP terrain authoring through the same command surface as the
/// Console. Road edits mutate the live scene; asset commands write pages.
fn execute_attached_terrain(
    request: &EngineCommandRequest,
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    ledger: &mut TransactionLedger,
) -> EngineCommandResponse {
    if let Err(error) = ledger.check_expected(request.expected_revision) {
        let mut response = EngineCommandResponse::error(request.id, "Revision conflict", error);
        response.revision = ledger.revision();
        return response;
    }
    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    if !request.dry_run {
        if let Some(existing) = ledger.find_idempotency_key(request.idempotency_key.as_deref()) {
            let data = existing.diff.clone().unwrap_or(Value::Null);
            let terrain_token = data
                .get("undo_token")
                .and_then(Value::as_str)
                .and_then(|token| uuid::Uuid::parse_str(token.trim()).ok())
                .map(UndoToken);
            let mut response = metadata_response(
                request.id,
                "Terrain (replayed)",
                vec![
                    "The terrain command was already applied for this idempotency key.".to_string(),
                ],
                data,
                ledger.revision(),
            );
            response.changed = false;
            response.transaction_id = Some(existing.id);
            response.undo_token = terrain_token;
            response.metrics =
                serde_json::json!({"attached": true, "terrain": true, "replayed": true});
            return response;
        }
    }
    let parsed = parsed_attached_command(request, normalized);
    let root = runtime.terrain().project_root().map(Path::to_path_buf);
    let before = scene.clone();
    let output = crate::commands::terrain::execute_with_scene(&parsed, root.as_deref(), scene);
    let changed = output.changed;
    let terrain_token = output
        .json
        .get("undo_token")
        .and_then(Value::as_str)
        .and_then(|token| uuid::Uuid::parse_str(token.trim()).ok())
        .map(UndoToken);
    if changed && parsed.name == "terrain.road" {
        runtime.record_scene_change(before, scene);
        runtime.graphics_mut().request_frame(
            raf_render::api_graphic_basic::FrameInvalidation::DOCUMENT
                | raf_render::api_graphic_basic::FrameInvalidation::UI,
        );
    } else if changed {
        runtime.game_viewport_mut().invalidate_terrain_preview();
        runtime.request_canvas_frame();
    }
    let mut response = response_from_output(request.id, output);
    // Terrain pages are outside the scene graph, but the same revision clock
    // guards them so an agent can retry with expected_revision and an
    // idempotency key without duplicating a stamp or a road batch.
    let transaction = request.transaction_id.unwrap_or_else(TransactionId::new);
    let record = if changed && !request.dry_run {
        Some(ledger.record(
            transaction,
            true,
            Some(response.data.clone()),
            request.idempotency_key.clone(),
        ))
    } else if !request.dry_run && request.idempotency_key.is_some() {
        Some(ledger.record_without_undo(
            transaction,
            false,
            Some(response.data.clone()),
            request.idempotency_key.clone(),
        ))
    } else {
        None
    };
    if let Some(record) = record {
        response.transaction_id = Some(record.id);
    }
    response.revision = ledger.revision();
    response.undo_available = changed && !request.dry_run;
    response.undo_token = terrain_token;
    response.metrics = serde_json::json!({"attached": true, "terrain": true});
    response
}

/// Routes CLI/MCP lighting bakes to the bounded worker. Dry runs validate the
/// complete request without writing files.
fn execute_attached_lighting_bake(
    request: &EngineCommandRequest,
    runtime: &mut NativeEditorRuntime,
    scene: &SceneGraph,
    project: Option<&raf_core::project::Project>,
    revision: u64,
) -> EngineCommandResponse {
    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    let parsed = parsed_attached_command(request, normalized);
    let Some(project) = project else {
        let mut response = EngineCommandResponse::error(
            request.id,
            "lighting.bake",
            "Lighting bake requires an open project with an assets directory.",
        );
        response.revision = revision;
        return response;
    };
    if parsed
        .arg("dry_run")
        .is_some_and(|value| matches!(value, "true" | "1" | "yes" | "on"))
    {
        let output =
            crate::commands::lighting_bake::execute(&parsed, Some(project.path.as_path()), scene);
        let mut response = response_from_output(request.id, output);
        response.revision = revision;
        response.metrics = serde_json::json!({"attached": true, "lighting_bake": true});
        return response;
    }
    let request_bake = match crate::commands::lighting_bake::request_from_command(
        &parsed,
        Some(project.path.as_path()),
    ) {
        Ok(request) => request,
        Err(error) => {
            let mut response = EngineCommandResponse::error(request.id, "lighting.bake", error);
            response.revision = revision;
            return response;
        }
    };
    if request_bake.bakeset_path.is_file() && !request_bake.overwrite {
        let mut response = EngineCommandResponse::error(
            request.id,
            "lighting.bake",
            format!(
                "Bakeset '{}' already exists; pass overwrite=true to replace it.",
                request_bake.reference
            ),
        );
        response.revision = revision;
        return response;
    }
    if runtime.lighting_bake().is_running() {
        let mut response = EngineCommandResponse::error(
            request.id,
            "lighting.bake",
            "A lighting bake is already running.",
        );
        response.revision = revision;
        return response;
    }
    if let Err(error) = runtime
        .lighting_bake_mut()
        .start(request_bake.clone(), scene.clone())
    {
        let mut response = EngineCommandResponse::error(request.id, "lighting.bake", error);
        response.revision = revision;
        return response;
    }
    runtime
        .lighting_bake_mut()
        .set_reference(request_bake.reference.clone());
    runtime
        .lighting_bake_mut()
        .set_scene(request_bake.config.scene_name.clone());
    runtime.request_ui_frame();
    let output = CommandOutput::info(
        "lighting.bake",
        vec![format!(
            "Baking '{}' on a worker; progress is available in the Lighting Bake panel.",
            request_bake.reference
        )],
        serde_json::json!({
            "ok": true,
            "job": "lighting.bake",
            "started": true,
            "path": request_bake.reference,
            "request": request_bake.config_json(),
        }),
    );
    let mut response = response_from_output(request.id, output);
    response.revision = revision;
    response.metrics = serde_json::json!({"attached": true, "lighting_bake": true});
    response
}

fn is_project_settings_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "project.settings.set"
    )
}


fn execute_attached_project_settings(
    request: &EngineCommandRequest,
    project: &mut Project,
    scene: &SceneGraph,
    revision: u64,
) -> EngineCommandResponse {
    let patch =
        request.params.get("settings").cloned().unwrap_or_else(|| {
            Value::Object(request.params.as_object().cloned().unwrap_or_default())
        });
    if let Err(error) = project_settings_patch_is_object(&patch) {
        return EngineCommandResponse::error(request.id, "Project settings", error);
    }
    if request.dry_run {
        let mut response = metadata_response(
            request.id,
            "Project settings preview",
            vec!["No project file was written.".to_string()],
            serde_json::json!({"preview": true, "patch": patch, "changed": false}),
            revision,
        );
        response.diff = Some(serde_json::json!({
            "operation": "project.settings.set",
            "preview": true,
        }));
        return response;
    }
    if !request.confirm {
        return EngineCommandResponse::error(
            request.id,
            "Project settings",
            "project.settings.set requires confirm=true.",
        );
    }
    match apply_project_settings_patch(project, scene, &patch) {
        Ok(applied) => {
            let changed = applied
                .get("changed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut lines = vec![if changed {
                "Project settings were saved.".to_string()
            } else {
                "Project settings already matched the request.".to_string()
            }];
            if let Some(keys) = applied.get("changed_keys").and_then(Value::as_array) {
                if !keys.is_empty() {
                    lines.push(format!(
                        "changed: {}",
                        keys.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
            }
            let mut response = metadata_response(
                request.id,
                "Project settings",
                lines,
                applied.clone(),
                revision,
            );
            response.changed = changed;
            response.diff = changed.then(|| {
                serde_json::json!({
                    "operation": "project.settings.set",
                    "changed_keys": applied.get("changed_keys"),
                    "settings": applied.get("settings"),
                })
            });
            response
        }
        Err(error) => EngineCommandResponse::error(request.id, "Project settings", error),
    }
}

fn execute_attached_asset_admin(
    request: &EngineCommandRequest,
    project: Option<&Project>,
    scene: &SceneGraph,
    workbench: Option<&mut NativeGameWorkbench>,
    revision: u64,
) -> EngineCommandResponse {
    let Some(project) = project else {
        return EngineCommandResponse::error(
            request.id,
            "Assets",
            "No project is open in the attached editor.",
        );
    };
    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    if normalized == "assets.refresh" {
        let mut workbench = workbench;
        let refreshed = workbench
            .as_deref_mut()
            .map(|workbench| {
                workbench.refresh_asset_catalog();
                true
            })
            .unwrap_or(false);
        let count = workbench
            .as_deref()
            .map(|workbench| workbench.agent_assets().len())
            .unwrap_or_default();
        let mut response = metadata_response(
            request.id,
            "Asset catalog",
            vec![if refreshed {
                format!("Asset catalog refresh scheduled; {count} known asset(s).")
            } else {
                "The native workbench is not ready; the refresh was not scheduled.".to_string()
            }],
            serde_json::json!({
                "ok": true,
                "refreshed": refreshed,
                "assets": count,
                "catalog_pending": workbench
                    .as_deref()
                    .is_some_and(NativeGameWorkbench::agent_catalog_pending),
            }),
            revision,
        );
        response.warnings = (!refreshed)
            .then(|| "The asset catalog worker is unavailable in this host.".to_string())
            .into_iter()
            .collect();
        return response;
    }

    let target = request
        .params
        .get("path")
        .or_else(|| request.params.get("target"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let Some(target) = target else {
        return EngineCommandResponse::error(
            request.id,
            "Delete asset",
            "assets.delete requires path=<project-relative asset>.",
        );
    };
    let relative = match crate::commands::game::normalize_asset_reference(target) {
        Ok(relative) => relative,
        Err(error) => return EngineCommandResponse::error(request.id, "Delete asset", error),
    };
    if relative.starts_with('/') || relative.contains(':') {
        return EngineCommandResponse::error(
            request.id,
            "Delete asset",
            "Asset paths must be project-relative.",
        );
    }
    let assets_root = project.path.join("assets");
    let path = match raf_core::project_store::confined_path(&assets_root, Path::new(&relative)) {
        Ok(path) => path,
        Err(_) => {
            return EngineCommandResponse::error(
                request.id,
                "Delete asset",
                format!("Asset path '{target}' is outside the project assets directory."),
            )
        }
    };
    if !path.is_file() {
        return EngineCommandResponse::error(
            request.id,
            "Delete asset",
            format!(
                "Asset '{relative}' was not found under {}.",
                assets_root.display()
            ),
        );
    }
    let references = asset_scene_references(scene, &relative);
    let force = request
        .params
        .get("force")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !references.is_empty() && !force {
        return EngineCommandResponse::error(
            request.id,
            "Delete asset",
            format!(
                "Asset '{relative}' is still referenced by {} scene entit(ies): {}. Pass force=true to delete it anyway.",
                references.len(),
                references.join(", ")
            ),
        );
    }
    if request.dry_run {
        let mut response = metadata_response(
            request.id,
            "Delete asset preview",
            vec![format!("Would delete assets/{relative}.")],
            serde_json::json!({
                "ok": true,
                "preview": true,
                "path": relative,
                "references": references,
                "changed": false,
            }),
            revision,
        );
        response.diff = Some(serde_json::json!({
            "operation": "assets.delete",
            "path": relative,
            "preview": true,
        }));
        return response;
    }
    if !request.confirm {
        return EngineCommandResponse::error(
            request.id,
            "Delete asset",
            "assets.delete requires confirm=true.",
        );
    }
    if let Err(error) = std::fs::remove_file(&path) {
        return EngineCommandResponse::error(
            request.id,
            "Delete asset",
            format!("Could not delete assets/{relative}: {error}"),
        );
    }
    let refreshed = workbench
        .map(|workbench| {
            workbench.refresh_asset_catalog();
            true
        })
        .unwrap_or(false);
    let mut response = metadata_response(
        request.id,
        "Delete asset",
        vec![
            format!("Deleted assets/{relative}."),
            format!("Scene references: {}.", references.len()),
        ],
        serde_json::json!({
            "ok": true,
            "deleted": relative.clone(),
            "path": relative.clone(),
            "references": references,
            "catalog_refreshed": refreshed,
            "changed": true,
        }),
        revision,
    );
    response.changed = true;
    response.artifacts.push(ArtifactRef {
        id: relative.clone(),
        kind: "asset/deleted".to_string(),
        uri: format!("assets/{relative}"),
        label: Some("deleted_asset".to_string()),
    });
    response
}

/// Finds scene entities that still point at a project-relative asset.
pub(crate) fn asset_scene_references(scene: &SceneGraph, relative: &str) -> Vec<String> {
    let target = crate::commands::game::normalize_asset_reference(relative)
        .unwrap_or_else(|_| relative.replace('\\', "/"))
        .to_ascii_lowercase();
    let matches = |value: &str| {
        let value = crate::commands::game::normalize_asset_reference(value)
            .unwrap_or_else(|_| value.replace('\\', "/"))
            .to_ascii_lowercase();
        value == target || value.ends_with(&format!("/{target}"))
    };
    let mut references = Vec::new();
    for (_, node) in scene.iter() {
        let used = node
            .source_asset
            .as_deref()
            .is_some_and(|value| matches(value))
            || node
                .base_color_texture
                .as_deref()
                .is_some_and(|value| matches(value))
            || node
                .mesh_asset
                .as_ref()
                .is_some_and(|mesh| matches(&mesh.path))
            || node
                .animation_asset
                .as_deref()
                .is_some_and(|value| matches(value))
            || node
                .particle_system
                .as_ref()
                .is_some_and(|system| matches(&system.asset))
            || matches(&node.audio_source.clip)
            || node.scripts.iter().any(|script| matches(script));
        if used {
            references.push(node.name.clone());
        }
    }
    references.sort();
    references.dedup();
    references.truncate(64);
    references
}


/// Off-main-thread runner for bounded headless player captures.
///
/// A capture spawns a child process and waits up to 120 s. Doing that inside
/// the attached command turn froze the editor window and starved the agent
/// provider stream. The worker owns the wait; the UI only snapshots the inputs.
struct HeadlessRuntimeJob {
    request: EngineCommandRequest,
    project: Project,
    scene: SceneGraph,
    node_graph: Option<raf_nodes::NodeGraph>,
    session: Option<ProjectSession>,
    cancelled: Option<Arc<AtomicBool>>,
    settings: EngineSettings,
    revision: u64,
    language: Language,
    responder: Sender<EngineCommandResponse>,
}
struct RuntimeCaptureIdentity<'a> {
    id: raf_core::CommandId,
    revision: u64,
    session: Option<&'a ProjectSession>,
    cancelled: Option<&'a AtomicBool>,
}

fn metadata_response(
    id: raf_core::CommandId,
    title: &str,
    lines: Vec<String>,
    data: Value,
    revision: u64,
) -> EngineCommandResponse {
    EngineCommandResponse {
        protocol: raf_core::COMMAND_PROTOCOL_VERSION,
        id,
        ok: true,
        changed: false,
        title: title.to_string(),
        lines,
        data,
        warnings: Vec::new(),
        diff: None,
        undo_available: false,
        revision,
        transaction_id: None,
        undo_token: None,
        artifacts: Vec::new(),
        metrics: serde_json::json!({"attached": true}),
        verification: None,
    }
}

fn project_info_value(project: &Project) -> Value {
    serde_json::json!({
        "id": project.id,
        "name": project.name,
        "type": project_type_label(project.project_type),
        "path": project.path,
        "engine_version": project.engine_version,
        "created_at": project.created_at,
        "modified_at": project.modified_at,
        "settings": project.settings,
    })
}

fn project_type_label(project_type: ProjectType) -> &'static str {
    match project_type {
        ProjectType::Game => "game",
        ProjectType::Electronics => "electronics",
    }
}

fn normalize_asset_path(path: &str) -> String {
    path.trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_ascii_lowercase()
}

fn capability_matches(definition: &CapabilityDefinition, query: &str) -> bool {
    definition.domain.to_ascii_lowercase().contains(query)
        || definition.category.to_ascii_lowercase().contains(query)
        || definition
            .description_key
            .to_ascii_lowercase()
            .contains(query)
        || definition
            .aliases
            .iter()
            .any(|alias| alias.to_ascii_lowercase().contains(query))
        || definition
            .examples
            .iter()
            .any(|example| example.to_ascii_lowercase().contains(query))
}

fn capability_value(capability: &CapabilityDefinition) -> Value {
    serde_json::json!({
        "name": capability.name,
        "aliases": capability.aliases,
        "domain": capability.domain,
        "category": capability.category,
        "description_key": capability.description_key,
        "parameters": capability.parameters,
        "examples": capability.examples,
        "risk": capability.risk(),
        "read_only": capability.is_read_only(),
    })
}

fn count_workspace_entries(root: &Path) -> (usize, usize) {
    fn visit(path: &Path, files: &mut usize, directories: &mut usize, depth: u8) {
        if depth > 8 || *files + *directories >= 8_192 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if matches!(
                name.as_str(),
                ".git"
                    | ".aura_rafi"
                    | ".ai"
                    | ".codex"
                    | "target"
                    | "target_gnu"
                    | "node_modules"
                    | ".cache"
            ) || name == "agent_history.ron"
                || name == "agent_endpoint.json"
            {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                *directories += 1;
                visit(&entry.path(), files, directories, depth.saturating_add(1));
            } else if kind.is_file() {
                *files += 1;
            }
        }
    }
    let mut files = 0;
    let mut directories = 0;
    visit(root, &mut files, &mut directories, 0);
    (files, directories)
}

fn editor_status_response(
    id: raf_core::CommandId,
    project: Option<&Project>,
    entity_count: usize,
    capabilities: &[String],
    revision: u64,
) -> EngineCommandResponse {
    let active_session = project.and_then(|project| {
        ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type)
            .active()
            .map(|session| serde_json::json!({"id": session.id, "name": session.name, "kind": format!("{:?}", session.kind)}))
    });
    EngineCommandResponse {
        protocol: raf_core::COMMAND_PROTOCOL_VERSION,
        id,
        ok: true,
        changed: false,
        title: "Editor status".to_string(),
        lines: vec![match project {
            Some(project) => format!(
                "{} ({:?}) is open with {} entitie(s).",
                project.name, project.project_type, entity_count
            ),
            None => "Editor is at the Hub; no project is open.".to_string(),
        }],
        data: serde_json::json!({
            "attached": true,
            "editor_state": if project.is_some() { "project" } else { "hub" },
            "project": project.map(|project| serde_json::json!({
                "id": project.id,
                "name": project.name,
                "type": match project.project_type {
                    raf_core::project::ProjectType::Game => "game",
                    raf_core::project::ProjectType::Electronics => "electronics",
                },
                "path": project.path,
            })),
            "entity_count": entity_count,
            "capabilities": capabilities,
            "session": active_session,
            "runtime_enabled": true,
            "play_enabled": false,
            "runtime_access": "headless_capture_and_confirm_gated_control",
            "cursor_overlay": crate::attach_status::current_cursor_overlay_json(),
        }),
        warnings: Vec::new(),
        diff: None,
        undo_available: false,
        revision,
        transaction_id: None,
        undo_token: None,
        artifacts: Vec::new(),
        metrics: serde_json::Value::Null,
        verification: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use raf_core::project::ProjectType;
    use raf_core::scene::Primitive;

    fn test_project(name: &str) -> Project {
        let root = std::env::temp_dir().join(format!(
            "raf-runtime-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        Project::create(name, ProjectType::Game, &root).unwrap()
    }

    #[test]
    fn attached_navigation_commands_route_through_the_editor_surface() {
        assert!(is_navigation_command("navigation.bake"));
        assert!(is_navigation_command("/navigation.info"));
        assert!(is_navigation_command("navigation.debug"));
        assert!(!is_navigation_command("navigation.other"));
        let project = test_project("NavAttached");
        let mut runtime =
            NativeEditorRuntime::new(crate::editor_layout::EditorLayoutRequest::game([
                1280.0, 720.0,
            ]));
        runtime
            .navigation_mut()
            .set_project_root(Some(project.path.as_path()));
        let mut scene = SceneGraph::new();
        let floor = scene.add_root_with_primitive("Floor", Primitive::Plane);
        scene.get_mut(floor).unwrap().scale = Vec3::new(24.0, 1.0, 24.0);
        let mut request = EngineCommandRequest::new(
            "navigation.bake",
            json!({
                "path": "navigation/main.rafnav",
                "write": true,
                "overwrite": true,
                "cell_size": 0.5,
                "tile_size": 4.0,
            }),
            CommandSource::Mcp,
        );
        request.confirm = true;
        let response = execute_attached_navigation(&request, &mut runtime, &mut scene, 7);
        assert!(response.ok, "{response:?}");
        assert_eq!(response.data["written"], true);
        assert_eq!(response.data["source"], "baked");
        assert_eq!(response.revision, 7);
        assert!(runtime.navigation().runtime().is_baked());

        let info = execute_attached_navigation(
            &EngineCommandRequest::new("navigation.info", json!({}), CommandSource::Cli),
            &mut runtime,
            &mut scene,
            7,
        );
        assert!(info.ok);
        assert_eq!(info.data["baked"], true);
        assert_eq!(info.data["asset_loaded"], true);
        assert_eq!(
            info.data["asset_path"],
            serde_json::json!("navigation/main.rafnav")
        );
        let _ = std::fs::remove_dir_all(&project.path);
    }

    #[test]
    fn agent_harness_project_settings_apply_the_whitelist_and_report_state() {
        let mut project = test_project("Settings");
        let mut scene = SceneGraph::new();
        let camera = scene.add_root_with_primitive("Camera", Primitive::Empty);
        if let Some(node) = scene.get_mut(camera) {
            node.game_camera = Some(raf_core::runtime_config::GameCamera::default());
        }
        let patch = json!({
            "fixed_hz": 30,
            "enable_physics": false,
            "enable_audio": false,
            "active_camera": "Camera",
            "world_streaming_enabled": true,
            "particle_runtime": {"enabled": false, "quality": "high", "max_particles": 2500, "time_scale": 0.5, "wind": [1.0, 0.0, -1.0]},
            "render_profile": "efficient",
        });
        let applied = apply_project_settings_patch(&mut project, &scene, &patch).unwrap();
        assert_eq!(applied["changed"], true);
        assert_eq!(project.settings.runtime.fixed_hz, 30);
        assert!(!project.settings.enable_physics);
        assert!(!project.settings.enable_audio);
        assert!(project.settings.world_streaming_enabled);
        assert_eq!(
            project.settings.runtime.active_camera,
            scene.get(camera).map(|node| node.uuid)
        );
        assert_eq!(project.settings.particle_runtime.max_particles, 2_500);
        assert_eq!(
            project.settings.viewport_resolution,
            raf_core::project::ViewportResolutionMode::Efficient
        );
        let saved = Project::load(&project.path).expect("project settings must persist");
        assert_eq!(saved.settings.runtime.fixed_hz, 30);

        let before = project.settings.runtime.fixed_hz;
        let rejected =
            apply_project_settings_patch(&mut project, &scene, &json!({"fixed_hz": 240}))
                .expect_err("out-of-range fixed_hz must be rejected");
        assert!(rejected.contains("between 15 and 120"));
        assert_eq!(project.settings.runtime.fixed_hz, before);
        let unknown = apply_project_settings_patch(&mut project, &scene, &json!({"unknown": true}))
            .expect_err("unknown settings must be rejected");
        assert!(unknown.contains("Unsupported project setting"));

        let state = runtime_state_value(&project, &scene, None);
        assert_eq!(state["source"], "none");
        assert_eq!(state["entity_count"], 1);
        assert_eq!(state["active_camera"]["name"], "Camera");
        assert_eq!(state["budget"]["fixed_hz"], 30);
        let _ = std::fs::remove_dir_all(&project.path);
    }
}
