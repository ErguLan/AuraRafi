//! CLI/MCP attached-command boundary for the native editor.
//!
//! Attached authoring commands enter through the same domain command gateway
//! used by the native editor. This module owns only transport adaptation and
//! revision responses; document mutation remains in the domain controllers.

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
    viewport: &'a mut crate::panels::viewport_controller::NativeGameViewportController,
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
            viewport: self.viewport as &mut dyn GameViewportPort,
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
    mut electronics: Option<&mut NativeElectronicsEditor>,
    mut project: Option<&mut Project>,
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
                electronics.as_deref_mut(),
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
        if let Some(response) = execute_attached_metadata(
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
            let Some(editor) = electronics.as_deref_mut() else {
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
            let name = command.request.name.trim_start_matches('/').to_ascii_lowercase();
            let file_only = matches!(name.as_str(), "particles.generate" | "particles.update" | "material.create")
                || (name == "game.material" && matches!(
                    command.request.params.get("action").or_else(|| command.request.params.get("op"))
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

fn is_attached_session_write_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "session.create" | "session.duplicate" | "session.rename" | "session.mount_ui"
    )
}

fn is_asset_admin_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "assets.delete" | "assets.refresh"
    )
}

fn execute_attached_session_write(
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

fn project_settings_patch_is_object(patch: &Value) -> Result<(), String> {
    if patch.is_object() {
        Ok(())
    } else {
        Err("settings must be a JSON object with whitelisted keys.".to_string())
    }
}

const PROJECT_SETTING_KEYS: &[&str] = &[
    "fixed_hz",
    "enable_physics",
    "enable_audio",
    "active_camera",
    "world_streaming_enabled",
    "particle_runtime",
    "render_profile",
];

/// Applies only the project-settings whitelist and persists `project.ron`.
///
/// `render_profile` is the one composite entry: it maps to the existing
/// viewport resolution, geometry detail and texture quality policies instead of
/// introducing a second, unused render setting.
pub(crate) fn apply_project_settings_patch(
    project: &mut Project,
    scene: &SceneGraph,
    patch: &Value,
) -> Result<Value, String> {
    let object = patch
        .as_object()
        .ok_or_else(|| "settings must be a JSON object.".to_string())?;
    if let Some(unknown) = object
        .keys()
        .find(|key| !PROJECT_SETTING_KEYS.contains(&key.as_str()))
    {
        return Err(format!(
            "Unsupported project setting '{unknown}'. Allowed: {}.",
            PROJECT_SETTING_KEYS.join(", ")
        ));
    }
    if object.is_empty() {
        return Err(format!(
            "At least one project setting is required. Allowed: {}.",
            PROJECT_SETTING_KEYS.join(", ")
        ));
    }
    let before = serde_json::to_value(&project.settings).unwrap_or(Value::Null);
    let mut changed_keys = Vec::new();

    if let Some(value) = object.get("fixed_hz") {
        let fixed_hz = value
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| "fixed_hz must be an integer from 15 to 120.".to_string())?;
        if !(15..=120).contains(&fixed_hz) {
            return Err(format!(
                "fixed_hz must be between 15 and 120, received {fixed_hz}."
            ));
        }
        if project.settings.runtime.fixed_hz != fixed_hz {
            project.settings.runtime.fixed_hz = fixed_hz;
            changed_keys.push("fixed_hz");
        }
    }
    for (key, changed_key) in [
        ("enable_physics", "enable_physics"),
        ("enable_audio", "enable_audio"),
        ("world_streaming_enabled", "world_streaming_enabled"),
    ] {
        let Some(value) = object.get(key) else {
            continue;
        };
        let value = value
            .as_bool()
            .ok_or_else(|| format!("{key} must be a boolean."))?;
        let changed = match key {
            "enable_physics" => std::mem::replace(&mut project.settings.enable_physics, value),
            "enable_audio" => std::mem::replace(&mut project.settings.enable_audio, value),
            _ => std::mem::replace(&mut project.settings.world_streaming_enabled, value),
        };
        if changed != value {
            changed_keys.push(changed_key);
        }
    }
    if let Some(value) = object.get("world_stream_region_size") {
        let value = value
            .as_f64()
            .ok_or_else(|| "world_stream_region_size must be a number.".to_string())?
            as f32;
        if !(8.0..=4096.0).contains(&value) {
            return Err(format!(
                "world_stream_region_size must be between 8 and 4096, received {value}."
            ));
        }
        let changed = std::mem::replace(&mut project.settings.world_stream_region_size, value);
        if (changed - value).abs() > f32::EPSILON {
            changed_keys.push("world_stream_region_size");
        }
    }
    if let Some(value) = object.get("world_stream_lod_bias") {
        let value = value
            .as_i64()
            .or_else(|| value.as_f64().map(|value| value.round() as i64))
            .ok_or_else(|| "world_stream_lod_bias must be an integer.".to_string())?;
        if !(-4..=4).contains(&value) {
            return Err(format!(
                "world_stream_lod_bias must be between -4 and 4, received {value}."
            ));
        }
        let value = value as i8;
        let changed = std::mem::replace(&mut project.settings.world_stream_lod_bias, value);
        if changed != value {
            changed_keys.push("world_stream_lod_bias");
        }
    }
    if let Some(value) = object.get("active_camera") {
        let target = match value {
            Value::Null => None,
            Value::String(value)
                if value.trim().is_empty()
                    || matches!(
                        value.trim().to_ascii_lowercase().as_str(),
                        "none" | "null" | "clear"
                    ) =>
            {
                None
            }
            Value::String(value) => Some(value.trim()),
            _ => {
                return Err(
                    "active_camera must be a camera target string, an empty string, or null."
                        .to_string(),
                )
            }
        };
        let camera = match target {
            Some(target) => {
                let id =
                    raf_core::agent_context::resolve_target(scene, target).ok_or_else(|| {
                        format!("active_camera target '{target}' was not found in the live scene.")
                    })?;
                let node = scene
                    .get(id)
                    .ok_or_else(|| "active_camera target is no longer valid.".to_string())?;
                if node.game_camera.is_none() {
                    return Err(format!(
                        "Entity '{}' has no Game camera component. Add one with game.camera action=add.",
                        node.name
                    ));
                }
                Some(node.uuid)
            }
            None => None,
        };
        if project.settings.runtime.active_camera != camera {
            project.settings.runtime.active_camera = camera;
            changed_keys.push("active_camera");
        }
    }
    if let Some(value) = object.get("particle_runtime") {
        if let Some(enabled) = value.as_bool() {
            if project.settings.particle_runtime.enabled != enabled {
                project.settings.particle_runtime.enabled = enabled;
                changed_keys.push("particle_runtime.enabled");
            }
        } else {
            let object = value.as_object().ok_or_else(|| {
                "particle_runtime must be a boolean or an object with enabled, quality, max_particles, time_scale and wind.".to_string()
            })?;
            let mut settings = project.settings.particle_runtime.clone();
            if let Some(value) = object.get("enabled") {
                settings.enabled = value
                    .as_bool()
                    .ok_or_else(|| "particle_runtime.enabled must be a boolean.".to_string())?;
            }
            if let Some(value) = object.get("quality") {
                let raw = value
                    .as_str()
                    .ok_or_else(|| "particle_runtime.quality must be a string.".to_string())?
                    .trim()
                    .to_ascii_lowercase();
                settings.quality =
                    match raw.as_str() {
                        "potato" => ParticleQuality::Potato,
                        "low" => ParticleQuality::Low,
                        "medium" | "adaptive" => ParticleQuality::Medium,
                        "high" => ParticleQuality::High,
                        "epic" | "detailed" => ParticleQuality::Epic,
                        _ => return Err(
                            "particle_runtime.quality must be potato, low, medium, high or epic."
                                .to_string(),
                        ),
                    };
            }
            if let Some(value) = object.get("max_particles") {
                let max_particles = value
                    .as_u64()
                    .and_then(|value| u32::try_from(value).ok())
                    .ok_or_else(|| {
                        "particle_runtime.max_particles must be an integer from 0 to 250000."
                            .to_string()
                    })?;
                if max_particles > 250_000 {
                    return Err(
                        "particle_runtime.max_particles must be between 0 and 250000.".to_string(),
                    );
                }
                settings.max_particles = max_particles;
            }
            if let Some(value) = object.get("time_scale") {
                let time_scale = value.as_f64().ok_or_else(|| {
                    "particle_runtime.time_scale must be a finite number.".to_string()
                })? as f32;
                if !time_scale.is_finite() || !(0.0..=4.0).contains(&time_scale) {
                    return Err("particle_runtime.time_scale must be between 0 and 4.".to_string());
                }
                settings.time_scale = time_scale;
            }
            if let Some(value) = object.get("wind") {
                let wind = value.as_array().ok_or_else(|| {
                    "particle_runtime.wind must be a three-number array.".to_string()
                })?;
                if wind.len() != 3 {
                    return Err("particle_runtime.wind must contain 3 numbers.".to_string());
                }
                for (index, value) in wind.iter().enumerate() {
                    let component = value.as_f64().ok_or_else(|| {
                        "particle_runtime.wind must contain finite numbers.".to_string()
                    })? as f32;
                    if !component.is_finite() || !(-20.0..=20.0).contains(&component) {
                        return Err(format!(
                            "particle_runtime.wind[{index}] must be between -20 and 20."
                        ));
                    }
                    settings.wind[index] = component;
                }
            }
            if settings != project.settings.particle_runtime {
                project.settings.particle_runtime = settings;
                changed_keys.push("particle_runtime");
            }
        }
    }
    if let Some(value) = object.get("render_profile") {
        let profile = value
            .as_str()
            .ok_or_else(|| "render_profile must be a string.".to_string())?
            .trim()
            .to_ascii_lowercase();
        let (resolution, detail, texture) = match profile.as_str() {
            "efficient" | "performance" | "low" => (
                raf_core::project::ViewportResolutionMode::Efficient,
                raf_core::project::GeometryDetailMode::Efficient,
                raf_core::project::TextureQualityMode::Efficient,
            ),
            "adaptive" | "balanced" | "medium" => (
                raf_core::project::ViewportResolutionMode::Adaptive,
                raf_core::project::GeometryDetailMode::Adaptive,
                raf_core::project::TextureQualityMode::Adaptive,
            ),
            "detailed" | "quality" | "high" => (
                raf_core::project::ViewportResolutionMode::FullResolution,
                raf_core::project::GeometryDetailMode::Detailed,
                raf_core::project::TextureQualityMode::Detailed,
            ),
            _ => return Err("render_profile must be efficient, adaptive or detailed.".to_string()),
        };
        let changed = project.settings.viewport_resolution != resolution
            || project.settings.geometry_detail != detail
            || project.settings.texture_quality != texture;
        project.settings.viewport_resolution = resolution;
        project.settings.geometry_detail = detail;
        project.settings.texture_quality = texture;
        if changed {
            changed_keys.push("render_profile");
        }
    }

    if changed_keys
        .iter()
        .any(|key| key.starts_with("particle_runtime"))
    {
        changed_keys.retain(|key| !key.starts_with("particle_runtime"));
        changed_keys.push("particle_runtime");
    }

    if !changed_keys.is_empty() {
        crate::native_project_controller::save_project_settings(project)
            .map_err(|error| format!("Could not save project.ron: {error}"))?;
    }
    let after = serde_json::to_value(&project.settings).unwrap_or(Value::Null);
    Ok(serde_json::json!({
        "ok": true,
        "changed": !changed_keys.is_empty(),
        "changed_keys": changed_keys,
        "before": before,
        "settings": after,
        "render_profile": render_profile_name(&project.settings),
    }))
}

fn render_profile_name(settings: &raf_core::project::ProjectSettings) -> &'static str {
    use raf_core::project::{GeometryDetailMode, TextureQualityMode, ViewportResolutionMode};
    match (
        settings.viewport_resolution,
        settings.geometry_detail,
        settings.texture_quality,
    ) {
        (
            ViewportResolutionMode::Efficient,
            GeometryDetailMode::Efficient,
            TextureQualityMode::Efficient,
        ) => "efficient",
        (
            ViewportResolutionMode::FullResolution,
            GeometryDetailMode::Detailed,
            TextureQualityMode::Detailed,
        ) => "detailed",
        _ => "adaptive",
    }
}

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

/// Off-main-thread runner for bounded headless player captures.
///
/// A capture spawns a child process and waits up to 120 s. Doing that inside
/// the attached command turn froze the editor window and starved the agent
/// provider stream. The worker owns the wait; the UI only snapshots the inputs.
fn runtime_capture_queue() -> Option<&'static Sender<HeadlessRuntimeJob>> {
    static QUEUE: OnceLock<Option<Sender<HeadlessRuntimeJob>>> = OnceLock::new();
    QUEUE
        .get_or_init(|| {
            let (sender, receiver) = mpsc::channel::<HeadlessRuntimeJob>();
            std::thread::Builder::new()
                .name("raf-runtime-capture".to_string())
                .spawn(move || {
                    while let Ok(job) = receiver.recv() {
                        let response = catch_unwind(AssertUnwindSafe(|| {
                            execute_attached_runtime(
                                &job.request,
                                Some(&job.project),
                                &job.scene,
                                job.node_graph.as_ref(),
                                job.session.as_ref(),
                                job.cancelled.as_deref(),
                                &job.settings,
                                None,
                                job.revision,
                                job.language,
                            )
                        }))
                        .unwrap_or_else(|_| {
                            EngineCommandResponse::error(
                                job.request.id,
                                "Runtime control",
                                "The headless runtime worker stopped unexpectedly.",
                            )
                        });
                        let _ = job.responder.send(response);
                    }
                })
                .ok()
                .map(|_| sender)
        })
        .as_ref()
}

/// Hands a headless play/capture to the runtime worker when the request can
/// run without live editor state. Returns false for previews, live play,
/// invalid domains and missing projects so the synchronous path can answer.
#[allow(clippy::too_many_arguments)]
fn defer_headless_runtime(
    request: &EngineCommandRequest,
    project: Option<&Project>,
    scene: &SceneGraph,
    node_graph: Option<&raf_nodes::NodeGraph>,
    settings: &EngineSettings,
    revision: u64,
    language: Language,
    responder: Sender<EngineCommandResponse>,
) -> bool {
    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    let headless = match normalized.as_str() {
        "runtime.capture" => true,
        "runtime.play" | "runtime.resume" | "runtime.step" => {
            request
                .params
                .get("headless")
                .and_then(Value::as_bool)
                .unwrap_or(true)
                && request.confirm
                && !request.dry_run
        }
        _ => false,
    };
    if !headless || request.dry_run {
        return false;
    }
    let Some(project) = project else {
        return false;
    };
    if project.project_type != ProjectType::Game {
        return false;
    }
    let Some(queue) = runtime_capture_queue() else {
        return false;
    };
    queue
        .send(HeadlessRuntimeJob {
            request: request.clone(),
            project: project.clone(),
            scene: scene.clone(),
            node_graph: node_graph.cloned(),
            session: None,
            cancelled: None,
            settings: settings.clone(),
            revision,
            language,
            responder,
        })
        .is_ok()
}

pub(crate) struct RuntimeCaptureTicket {
    pub job_id: String,
    pub output_dir: String,
    pub receiver: mpsc::Receiver<EngineCommandResponse>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for RuntimeCaptureTicket {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

/// Queues a headless capture for the internal agent and returns immediately.
///
/// The ticket delivers this job's response without consulting the project's
/// shared latest-report index.
#[allow(clippy::too_many_arguments)]
pub(crate) fn submit_headless_capture(
    project: &Project,
    scene: &SceneGraph,
    node_graph: Option<&raf_nodes::NodeGraph>,
    session: Option<&ProjectSession>,
    settings: &EngineSettings,
    revision: u64,
    mut params: Value,
) -> Result<RuntimeCaptureTicket, String> {
    if project.project_type != ProjectType::Game {
        return Err("Headless runtime capture is available only for Game projects.".to_string());
    }
    if !params.is_object() {
        return Err("Runtime capture arguments must be a JSON object.".into());
    }
    let mut request =
        EngineCommandRequest::new("runtime.capture", Value::Null, CommandSource::Agent);
    let job_id = request.id.0.simple().to_string();
    let output_root = params
        .get("out")
        .or_else(|| params.get("output"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(".aura_rafi/agent_artifacts");
    let output_dir = format!(
        "{}/runtime-{job_id}",
        output_root.replace('\\', "/").trim_end_matches('/')
    );
    params["out"] = json!(output_dir);
    request.params = params;
    let Some(queue) = runtime_capture_queue() else {
        return Err("The headless runtime worker is unavailable.".to_string());
    };
    let (responder, receiver) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    queue
        .send(HeadlessRuntimeJob {
            request,
            project: project.clone(),
            scene: scene.clone(),
            node_graph: node_graph.cloned(),
            session: session.cloned(),
            cancelled: Some(cancelled.clone()),
            settings: settings.clone(),
            revision,
            language: settings.language,
            responder,
        })
        .map_err(|_| "The headless runtime worker stopped unexpectedly.".to_string())?;
    Ok(RuntimeCaptureTicket {
        job_id,
        output_dir,
        receiver,
        cancelled,
    })
}

fn execute_attached_runtime(
    request: &EngineCommandRequest,
    project: Option<&Project>,
    scene: &SceneGraph,
    node_graph: Option<&raf_nodes::NodeGraph>,
    session: Option<&ProjectSession>,
    cancelled: Option<&AtomicBool>,
    settings: &EngineSettings,
    mut live: Option<&mut NativeRuntimeController>,
    revision: u64,
    _language: Language,
) -> EngineCommandResponse {
    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    match normalized.as_str() {
        "runtime.capture" => {
            let Some(project) = project else {
                return EngineCommandResponse::error(
                    request.id,
                    "Runtime capture",
                    "A Game project must be open for runtime.capture.",
                );
            };
            if project.project_type != ProjectType::Game {
                return EngineCommandResponse::error(
                    request.id,
                    "Runtime capture",
                    "runtime.capture is available only for Game projects.",
                );
            }
            if let Some(selected) = request.params.get("project").and_then(Value::as_str) {
                if !selected.trim().is_empty()
                    && selected
                        .trim()
                        .trim_end_matches(['/', '\\'])
                        .replace('\\', "/")
                        != project.path.to_string_lossy().replace('\\', "/")
                {
                    return EngineCommandResponse::error(
                        request.id,
                        "Runtime capture",
                        "runtime.capture operates on the attached project. The project parameter must match it or be omitted.",
                    );
                }
            }
            if request.dry_run {
                return metadata_response(
                    request.id,
                    "Runtime capture preview",
                    vec!["No player process was started.".to_string()],
                    json!({
                        "ok": true,
                        "preview": true,
                        "frames": request.params.get("frames").and_then(Value::as_u64).unwrap_or(1),
                    }),
                    revision,
                );
            }
            let identity = RuntimeCaptureIdentity {
                id: request.id,
                revision,
                session,
                cancelled,
            };
            match run_headless_capture(
                project,
                scene,
                node_graph,
                identity,
                settings,
                &request.params,
            ) {
                Ok(outcome) => {
                    let mut data = outcome.report.clone();
                    if let Some(object) = data.as_object_mut() {
                        object.insert(
                            "output_dir".into(),
                            Value::String(outcome.output_dir_uri.clone()),
                        );
                        object.insert(
                            "report_path".into(),
                            Value::String(outcome.report_uri.clone()),
                        );
                        object.insert("frames".into(), json!(outcome.frames.clone()));
                        object.insert("label".into(), json!(outcome.label.clone()));
                        object.insert("job_id".into(), json!(request.id.0.simple().to_string()));
                        object.insert("document_id".into(), json!(outcome.session_id.0));
                        object.insert("capture_revision".into(), json!(revision));
                        object.insert("width".into(), json!(outcome.width));
                        object.insert("height".into(), json!(outcome.height));
                        let hash = object
                            .get("last_frame_hash")
                            .cloned()
                            .unwrap_or(Value::Null);
                        object.insert("content_hash".into(), hash);
                    }
                    let mut response = metadata_response(
                        request.id,
                        "Runtime capture",
                        vec![
                            format!(
                                "{} frame(s) at {}x{}, {} fixed tick(s), camera_ready={}, backend={}.",
                                outcome.frame_count,
                                outcome.width,
                                outcome.height,
                                outcome.fixed_ticks,
                                outcome.camera_ready,
                                outcome.backend,
                            ),
                            format!(
                                "content hash: {} → {}",
                                outcome.first_frame_hash, outcome.last_frame_hash
                            ),
                            format!("Saved under {}.", outcome.output_dir_uri),
                        ],
                        data,
                        revision,
                    );
                    response.artifacts = outcome
                        .frames
                        .iter()
                        .enumerate()
                        .map(|(index, uri)| ArtifactRef {
                            id: format!("runtime-frame-{index}"),
                            kind: "image/png".to_string(),
                            uri: uri.clone(),
                            label: Some(
                                outcome
                                    .label
                                    .clone()
                                    .unwrap_or_else(|| "runtime_capture".to_string()),
                            ),
                        })
                        .collect();
                    response.metrics = json!({
                        "attached": true,
                        "observation": true,
                        "artifact": true,
                        "headless": true,
                        "frames": outcome.frame_count,
                    });
                    if response
                        .data
                        .pointer("/assertions/passed")
                        .and_then(Value::as_bool)
                        == Some(false)
                    {
                        response.warnings.push("Runtime assertions failed. Inspect assertions.checks in the capture report.".into());
                    }
                    response
                }
                Err(error) => EngineCommandResponse::error(request.id, "Runtime capture", error),
            }
        }
        "runtime.state" => {
            let Some(project) = project else {
                return EngineCommandResponse::error(
                    request.id,
                    "Runtime state",
                    "A Game project must be open for runtime.state.",
                );
            };
            let status = live
                .as_deref()
                .filter(|controller| controller.has_instances())
                .and_then(NativeRuntimeController::selected_status);
            let data = runtime_state_value(project, scene, status);
            let source = data.get("source").and_then(Value::as_str).unwrap_or("none");
            let fixed_ticks = data.get("fixed_ticks").and_then(Value::as_u64).unwrap_or(0);
            let camera_ready = data
                .get("camera_ready")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            metadata_response(
                request.id,
                "Runtime state",
                vec![format!(
                    "source={source}, fixed_ticks={fixed_ticks}, camera_ready={camera_ready}, entities={}.",
                    data.get("entity_count").and_then(Value::as_u64).unwrap_or(0)
                )],
                data,
                revision,
            )
        }
        "runtime.play" | "runtime.resume" | "runtime.pause" | "runtime.step" | "runtime.stop" => {
            let action = match normalized.as_str() {
                "runtime.pause" => "pause",
                "runtime.step" => "step",
                "runtime.stop" => "stop",
                _ => "play",
            };
            if request.dry_run {
                return metadata_response(
                    request.id,
                    "Runtime control preview",
                    vec![format!(
                        "Would apply runtime.{action}; no process was started."
                    )],
                    json!({"ok": true, "preview": true, "action": action}),
                    revision,
                );
            }
            if !request.confirm {
                return EngineCommandResponse::error(
                    request.id,
                    "Runtime control",
                    format!(
                        "runtime.{action} requires confirm=true because it starts or controls runtime execution."
                    ),
                );
            }
            let Some(project) = project else {
                return EngineCommandResponse::error(
                    request.id,
                    "Runtime control",
                    "A Game project must be open for runtime control.",
                );
            };
            if project.project_type != ProjectType::Game {
                return EngineCommandResponse::error(
                    request.id,
                    "Runtime control",
                    "Runtime control is available only for Game projects.",
                );
            }
            let headless = request
                .params
                .get("headless")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let mut warnings = Vec::new();
            let mut live_applied = false;
            let mut live_error = None;
            if !headless {
                if let Some(controller) = live.as_deref_mut() {
                    if controller.has_instances() {
                        let control = match action {
                            "pause" => Some(RuntimeControl::Pause),
                            "step" => Some(RuntimeControl::Step),
                            "stop" => Some(RuntimeControl::Stop),
                            _ => Some(RuntimeControl::Resume),
                        };
                        if let Some(control) = control {
                            match controller.control(control) {
                                Ok(()) => live_applied = true,
                                Err(error) => live_error = Some(error),
                            }
                        }
                    }
                }
                if !live_applied && live_error.is_none() {
                    if matches!(action, "play" | "step") {
                        warnings.push(
                            "No live editor runtime is active; a bounded headless player run was used instead."
                                .to_string(),
                        );
                    } else {
                        return EngineCommandResponse::error(
                            request.id,
                            "Runtime control",
                            "No live editor runtime is active for pause or stop. Start one with runtime.play, or set headless=true for a bounded capture.",
                        );
                    }
                }
            }
            if let Some(error) = live_error {
                return EngineCommandResponse::error(request.id, "Runtime control", error);
            }
            if live_applied {
                let status = live
                    .as_deref()
                    .and_then(NativeRuntimeController::selected_status);
                let data = runtime_state_value(project, scene, status);
                let phase = data
                    .get("phase")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                let mut response = metadata_response(
                    request.id,
                    "Runtime control",
                    vec![format!("Live runtime.{action} applied; phase={phase}.")],
                    json!({
                        "ok": true,
                        "action": action,
                        "mode": "live",
                        "applied": true,
                        "state": data,
                    }),
                    revision,
                );
                response.metrics = json!({"attached": true, "runtime": true, "live": true});
                return response;
            }
            if matches!(action, "pause" | "stop") {
                let status = live
                    .as_deref()
                    .and_then(NativeRuntimeController::selected_status);
                let data = runtime_state_value(project, scene, status);
                warnings.push(
                    "Headless execution is bounded; there is no persistent process to pause or stop."
                        .to_string(),
                );
                let mut response = metadata_response(
                    request.id,
                    "Runtime control",
                    vec![format!(
                        "runtime.{action} has no persistent headless process to control."
                    )],
                    json!({
                        "ok": true,
                        "action": action,
                        "mode": "headless",
                        "applied": false,
                        "state": data,
                    }),
                    revision,
                );
                response.warnings = warnings;
                return response;
            }
            let mut params = request.params.clone();
            if params.get("frames").is_none() {
                params["frames"] = json!(if action == "step" { 1 } else { 30 });
            }
            let identity = RuntimeCaptureIdentity {
                id: request.id,
                revision,
                session,
                cancelled,
            };
            match run_headless_capture(project, scene, node_graph, identity, settings, &params) {
                Ok(outcome) => {
                    let mut data = outcome.report.clone();
                    if let Some(object) = data.as_object_mut() {
                        object.insert(
                            "output_dir".into(),
                            Value::String(outcome.output_dir_uri.clone()),
                        );
                        object.insert("frames".into(), json!(outcome.frames.clone()));
                        object.insert("mode".into(), Value::String("headless".into()));
                        object.insert("action".into(), Value::String(action.into()));
                        object.insert("applied".into(), Value::Bool(true));
                    }
                    let mut response = metadata_response(
                        request.id,
                        "Runtime control",
                        vec![format!(
                            "Headless runtime.{action} executed {} frame(s); {} fixed tick(s), camera_ready={}.",
                            outcome.frame_count, outcome.fixed_ticks, outcome.camera_ready
                        )],
                        data,
                        revision,
                    );
                    response.warnings = warnings;
                    response.artifacts = outcome
                        .frames
                        .iter()
                        .enumerate()
                        .map(|(index, uri)| ArtifactRef {
                            id: format!("runtime-frame-{index}"),
                            kind: "image/png".to_string(),
                            uri: uri.clone(),
                            label: Some("runtime_control".to_string()),
                        })
                        .collect();
                    response.metrics = json!({
                        "attached": true,
                        "runtime": true,
                        "headless": true,
                        "frames": outcome.frame_count,
                    });
                    response
                }
                Err(error) => EngineCommandResponse::error(request.id, "Runtime control", error),
            }
        }
        other => EngineCommandResponse::error(
            request.id,
            "Runtime",
            format!("Unknown attached runtime command '{other}'."),
        ),
    }
}

#[derive(Debug, Clone)]
pub(crate) struct RuntimeCaptureOutcome {
    pub session_id: SessionId,
    pub report: Value,
    pub report_uri: String,
    pub output_dir_uri: String,
    pub frames: Vec<String>,
    pub frame_count: u32,
    pub width: u32,
    pub height: u32,
    pub fixed_ticks: u64,
    pub camera_ready: bool,
    pub backend: String,
    pub first_frame_hash: String,
    pub last_frame_hash: String,
    pub label: Option<String>,
}

/// Runs the real `aurarafi-player --headless` capture path for one bounded,
/// deterministic session. The live authoring scene is snapshotted; Play never
/// writes runtime changes back into the project document.
fn run_headless_capture(
    project: &Project,
    scene: &SceneGraph,
    node_graph: Option<&raf_nodes::NodeGraph>,
    identity: RuntimeCaptureIdentity<'_>,
    settings: &EngineSettings,
    params: &Value,
) -> Result<RuntimeCaptureOutcome, String> {
    if capture_cancelled(identity.cancelled) {
        return Err("Runtime capture cancelled.".into());
    }
    let checks = RuntimeCaptureChecks::parse(params)?;
    if project.project_type != ProjectType::Game {
        return Err("Headless runtime capture is available only for Game projects.".to_string());
    }
    let frames = parse_optional_u32(params, "frames")?.unwrap_or(1);
    if frames == 0 || frames > 100_000 {
        return Err("frames must be between 1 and 100000.".to_string());
    }
    let (width, height) = capture_size(params)?;
    if width == 0 || height == 0 || width > 3840 || height > 2160 {
        return Err("width and height must be between 1 and 3840x2160.".to_string());
    }
    let fixed_hz = parse_optional_u32(params, "fixed_hz")?
        .unwrap_or(project.settings.runtime.fixed_hz.clamp(15, 120));
    if !(15..=120).contains(&fixed_hz) {
        return Err("fixed_hz must be between 15 and 120.".to_string());
    }
    let label = params
        .get("label")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .map(str::to_string);
    let output_relative = params
        .get("out")
        .or_else(|| params.get("output"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .replace('\\', "/")
                .trim_start_matches("./")
                .to_string()
        })
        .unwrap_or_else(|| {
            format!(
                ".aura_rafi/agent_artifacts/runtime-{}",
                uuid::Uuid::new_v4().simple()
            )
        });
    let output_dir =
        raf_core::project_store::confined_path(&project.path, Path::new(&output_relative))
            .map_err(|_| {
                "out must be a project-relative directory without '.' or '..' components."
                    .to_string()
            })?;
    std::fs::create_dir_all(&output_dir)
        .map_err(|error| format!("runtime capture directory: {error}"))?;

    let session = match identity.session {
        Some(session) => session.clone(),
        None => runtime_capture_session(project)?,
    };
    let manifest_node_graph = match node_graph {
        Some(graph) => Some(graph.clone()),
        None => read_session_node_graph(project, &session)?,
    };
    let mut host_settings = RuntimeHostSettings::from_engine(settings);
    host_settings.language = settings.language;
    let manifest = RuntimeManifest {
        project_id: project.id,
        session_id: Some(session.id.0),
        development_slot: 0,
        save_root_grant: settings.runtime_save_roots.get(&project.id).cloned(),
        node_graph: manifest_node_graph,
        protocol: 1,
        instance: uuid::Uuid::new_v4(),
        project_root: project.path.clone(),
        project_name: project.name.clone(),
        ui_document_file: Some(session.ui_document_file.clone()),
        scene: scene.clone(),
        project_settings: project.settings.clone(),
        host_settings,
    };
    let manifest_path = output_dir.join("runtime.ron");
    manifest.write(&manifest_path)?;

    let input_path = write_capture_input(project, &output_dir, params)?;
    let report_path = output_dir.join("report.json");
    let stdout_path = output_dir.join("player.stdout.log");
    let stderr_path = output_dir.join("player.stderr.log");
    let player = headless_player_executable()?;
    let mut command = Command::new(&player);
    command
        .arg("--headless")
        .arg("--manifest")
        .arg(&manifest_path)
        .arg("--frames")
        .arg(frames.to_string())
        .arg("--size")
        .arg(format!("{width}x{height}"))
        .arg("--out")
        .arg(&output_dir)
        .arg("--report")
        .arg(&report_path)
        .arg("--fixed-hz")
        .arg(fixed_hz.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::from(
            std::fs::File::create(&stdout_path)
                .map_err(|error| format!("runtime stdout log: {error}"))?,
        ))
        .stderr(Stdio::from(
            std::fs::File::create(&stderr_path)
                .map_err(|error| format!("runtime stderr log: {error}"))?,
        ));
    if let Some(input_path) = &input_path {
        command.arg("--input").arg(input_path);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    run_player_with_timeout(
        &mut command,
        &stdout_path,
        &stderr_path,
        Duration::from_secs(120),
        identity.cancelled,
    )?;
    if capture_cancelled(identity.cancelled) {
        return Err("Runtime capture cancelled.".into());
    }

    let report_bytes = std::fs::read(&report_path).map_err(|error| {
        format!(
            "The headless player exited without a readable report ({error}). {}",
            player_log_tail(&stdout_path, &stderr_path)
        )
    })?;
    let mut report: Value = serde_json::from_slice(&report_bytes)
        .map_err(|error| format!("The headless report is not valid JSON: {error}"))?;
    if !report.is_object() {
        return Err("The headless report must be a JSON object.".into());
    }
    if let Some(verdict) = checks.evaluate(&report) {
        report["assertions"] = verdict;
    }
    let mut frame_paths = std::fs::read_dir(&output_dir)
        .map_err(|error| format!("runtime capture output: {error}"))?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let index = name
                .strip_prefix("frame_")?
                .strip_suffix(".png")?
                .parse::<u32>()
                .ok()?;
            (index < frames).then(|| (index, entry.path()))
        })
        .collect::<Vec<_>>();
    frame_paths.sort_by_key(|(index, _)| *index);
    if frame_paths.is_empty() {
        return Err(format!(
            "The headless player produced no PNG frames. {}",
            player_log_tail(&stdout_path, &stderr_path)
        ));
    }
    let frames_uri = frame_paths
        .iter()
        .take(frames as usize)
        .map(|(_, path)| project_relative_uri(&project.path, path))
        .collect::<Vec<_>>();
    let report_uri = project_relative_uri(&project.path, &report_path);
    let output_dir_uri = project_relative_uri(&project.path, &output_dir);
    let backend = report
        .get("backend")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let fixed_ticks = report
        .get("fixed_ticks")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let camera_ready = report
        .get("camera_ready")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let first_frame_hash = report
        .get("first_frame_hash")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let last_frame_hash = report
        .get("last_frame_hash")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let created_at = chrono::Utc::now().to_rfc3339();
    let last = json!({
        "protocol": "aurarafi.runtime.last/1",
        "project_id": project.id,
        "document_id": session.id.0,
        "capture_revision": identity.revision,
        "job_id": identity.id.0.simple().to_string(),
        "label": label.clone(),
        "created_at": created_at,
        "output_dir": output_dir_uri.clone(),
        "report_path": report_uri.clone(),
        "input_path": input_path.as_deref().map(|path| project_relative_uri(&project.path, path)),
        "frames": frames_uri.clone(),
        "report": report,
    });
    let last_bytes = serde_json::to_vec_pretty(&last)
        .map_err(|error| format!("runtime last report: {error}"))?;
    let last_path = project
        .path
        .join(".aura_rafi/agent_artifacts/runtime-last.json");
    raf_core::project_store::write_atomic(&output_dir.join("capture-receipt.json"), &last_bytes)?;
    raf_core::project_store::write_atomic(&last_path, &last_bytes)?;

    Ok(RuntimeCaptureOutcome {
        session_id: session.id,
        report: last["report"].clone(),
        report_uri,
        output_dir_uri,
        frames: frames_uri,
        frame_count: frames,
        width,
        height,
        fixed_ticks,
        camera_ready,
        backend,
        first_frame_hash,
        last_frame_hash,
        label,
    })
}

fn runtime_capture_session(project: &Project) -> Result<ProjectSession, String> {
    let registry = ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
    if let Some(id) = project.settings.runtime.startup_session {
        return registry
            .sessions
            .iter()
            .find(|session| session.id == SessionId(id))
            .cloned()
            .ok_or_else(|| "configured runtime startup session no longer exists".to_string());
    }
    registry
        .active()
        .cloned()
        .ok_or_else(|| "project has no active session".to_string())
}

fn read_session_node_graph(
    project: &Project,
    session: &ProjectSession,
) -> Result<Option<raf_nodes::NodeGraph>, String> {
    let path = session.path(&project.path, &session.nodes_file);
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = std::fs::read(&path).map_err(|error| format!("runtime node graph: {error}"))?;
    if bytes.len() > 1024 * 1024 {
        return Err("Runtime node graph exceeds 1 MiB.".to_string());
    }
    ron::de::from_bytes(&bytes)
        .map(Some)
        .map_err(|error| format!("runtime node graph: {error}"))
}

fn capture_size(params: &Value) -> Result<(u32, u32), String> {
    if let Some(value) = params.get("size").and_then(Value::as_str) {
        let (width, height) = value
            .split_once('x')
            .or_else(|| value.split_once('X'))
            .ok_or_else(|| "size must use WIDTHxHEIGHT, for example 640x360.".to_string())?;
        let width = width
            .trim()
            .parse::<u32>()
            .map_err(|_| "size width must be an integer.".to_string())?;
        let height = height
            .trim()
            .parse::<u32>()
            .map_err(|_| "size height must be an integer.".to_string())?;
        return Ok((width, height));
    }
    let width = parse_optional_u32(params, "width")?.unwrap_or(640);
    let height = parse_optional_u32(params, "height")?.unwrap_or(360);
    Ok((width, height))
}

fn parse_optional_u32(params: &Value, key: &str) -> Result<Option<u32>, String> {
    let Some(value) = params.get(key) else {
        return Ok(None);
    };
    value
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .map(Some)
        .ok_or_else(|| format!("{key} must be a non-negative integer."))
}

fn write_capture_input(
    project: &Project,
    output_dir: &Path,
    params: &Value,
) -> Result<Option<PathBuf>, String> {
    if let Some(path) = params.get("input_file").and_then(Value::as_str) {
        return snapshot_capture_input(project, output_dir, path).map(Some);
    }
    let Some(input) = params.get("input") else {
        return Ok(None);
    };
    let frames = match input {
        Value::String(text) if text.trim_start().starts_with('[') || text.trim_start().starts_with('{') => {
            serde_json::from_str::<Value>(text)
                .map_err(|error| format!("input is not valid JSON: {error}"))?
        }
        Value::String(path) => return snapshot_capture_input(project, output_dir, path).map(Some),
        Value::Array(_) => input.clone(),
        Value::Object(object) if object.get("frames").is_some_and(Value::is_array) => {
            object["frames"].clone()
        }
        Value::Object(_) => Value::Array(vec![input.clone()]),
        _ => {
            return Err(
                "input must be a JSON frame array, an object with frames, or a project-relative file path."
                    .to_string(),
            )
        }
    };
    let frames = match frames {
        Value::Array(frames) => frames,
        _ => return Err("input.frames must be an array.".to_string()),
    };
    if frames.len() > 100_000 {
        return Err("input exceeds 100000 frames.".to_string());
    }
    let bytes = serde_json::to_vec_pretty(&Value::Array(frames))
        .map_err(|error| format!("input frames: {error}"))?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err("input frames exceed the 4 MiB headless limit.".to_string());
    }
    let path = output_dir.join("input.json");
    std::fs::write(&path, bytes).map_err(|error| format!("input frames: {error}"))?;
    Ok(Some(path))
}

fn snapshot_capture_input(
    project: &Project,
    output_dir: &Path,
    path: &str,
) -> Result<PathBuf, String> {
    const MAX_INPUT_BYTES: u64 = 4 * 1024 * 1024;
    let source = resolve_capture_input_path(project, path)?;
    let mut bytes = Vec::new();
    std::fs::File::open(source)
        .and_then(|file| file.take(MAX_INPUT_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("Read capture input: {error}"))?;
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err("Input exceeds the 4 MiB headless limit.".into());
    }
    let target = output_dir.join("runtime-input-tape.json");
    raf_core::project_store::write_atomic(&target, &bytes)?;
    Ok(target)
}

fn resolve_capture_input_path(project: &Project, raw: &str) -> Result<PathBuf, String> {
    let relative = raw.trim().replace('\\', "/");
    let path = raf_core::project_store::confined_path(&project.path, Path::new(&relative))
        .map_err(|_| "input path must be project-relative.".to_string())?;
    if !path.is_file() {
        return Err(format!(
            "input file '{relative}' was not found in the project."
        ));
    }
    Ok(path)
}

fn headless_player_executable() -> Result<PathBuf, String> {
    if let Some(raw) = std::env::var_os("AURARAFI_PLAYER") {
        let path = PathBuf::from(raw);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!(
            "AURARAFI_PLAYER does not point to a file: {}",
            path.display()
        ));
    }
    let editor =
        std::env::current_exe().map_err(|error| format!("resolve editor executable: {error}"))?;
    let player = resolve_player_executable(&editor);
    if player.kind == PlayerExecutableKind::Dedicated && player.path.is_file() {
        Ok(player.path)
    } else {
        Err(format!(
            "aurarafi-player was not found beside the editor ({}). Build the player binary or set AURARAFI_PLAYER.",
            player.path.display()
        ))
    }
}

fn run_player_with_timeout(
    command: &mut Command,
    stdout_path: &Path,
    stderr_path: &Path,
    timeout: Duration,
    cancelled: Option<&AtomicBool>,
) -> Result<(), String> {
    let mut child = command
        .spawn()
        .map_err(|error| format!("start aurarafi-player: {error}"))?;
    let deadline = Instant::now() + timeout;
    let mut last_log_probe = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                return Err(format!(
                    "aurarafi-player exited with {status}. {}",
                    player_log_tail(stdout_path, stderr_path)
                ))
            }
            Ok(None) => {
                if capture_cancelled(cancelled) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("Runtime capture cancelled.".into());
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "aurarafi-player did not finish within {} seconds. {}",
                        timeout.as_secs(),
                        player_log_tail(stdout_path, stderr_path)
                    ));
                }
                // A native player can log a fatal composition error and still
                // linger in its present/shutdown path. Detect that from the
                // bounded log tail instead of holding the editor for the full
                // two-minute timeout.
                if last_log_probe.elapsed() >= Duration::from_millis(500) {
                    last_log_probe = Instant::now();
                    if let Some(tail) = player_log_fatal(stdout_path, stderr_path) {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(format!("aurarafi-player reported a fatal error: {tail}"));
                    }
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("aurarafi-player wait failed: {error}"));
            }
        }
    }
}

fn capture_cancelled(cancelled: Option<&AtomicBool>) -> bool {
    cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn player_log_fatal(stdout_path: &Path, stderr_path: &Path) -> Option<String> {
    let tail = player_log_tail(stdout_path, stderr_path);
    let lower = tail.to_ascii_lowercase();
    if lower.contains("player stopped with an error")
        || lower.contains("native editor composition failed")
        || lower.contains("panicked at")
        || lower.contains("thread 'main' panicked")
    {
        Some(tail)
    } else {
        None
    }
}

fn player_log_tail(stdout_path: &Path, stderr_path: &Path) -> String {
    let stdout = read_bounded_tail(stdout_path, 4 * 1024);
    let stderr = read_bounded_tail(stderr_path, 4 * 1024);
    let mut tail = String::new();
    if !stdout.trim().is_empty() {
        tail.push_str("stdout: ");
        tail.push_str(stdout.trim());
        tail.push(' ');
    }
    if !stderr.trim().is_empty() {
        tail.push_str("stderr: ");
        tail.push_str(stderr.trim());
    }
    if tail.chars().count() > 2048 {
        tail = tail.chars().take(2048).collect();
    }
    tail
}

fn project_relative_uri(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

pub(crate) fn read_last_runtime_report(project: &Project) -> Option<Value> {
    let path = project
        .path
        .join(".aura_rafi/agent_artifacts/runtime-last.json");
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > 1024 * 1024 {
        return None;
    }
    serde_json::from_slice::<Value>(&bytes).ok()
}

/// Compact runtime snapshot shared by attached `runtime.state` and the Agent
/// runtime tool. A live status wins; otherwise the newest headless report is
/// used without starting a process.
pub(crate) fn runtime_state_value(
    project: &Project,
    scene: &SceneGraph,
    status: Option<&RuntimeStatus>,
) -> Value {
    let last = read_last_runtime_report(project);
    let last_report = last
        .as_ref()
        .and_then(|value| value.get("report"))
        .cloned()
        .unwrap_or(Value::Null);
    let last_report_path = last
        .as_ref()
        .and_then(|value| value.get("report_path"))
        .cloned()
        .unwrap_or(Value::Null);
    let fixed_ticks = status
        .map(|status| status.fixed_ticks)
        .or_else(|| last_report.get("fixed_ticks").and_then(Value::as_u64))
        .unwrap_or(0);
    let camera_ready = status
        .map(|status| status.camera_ready)
        .or_else(|| last_report.get("camera_ready").and_then(Value::as_bool))
        .unwrap_or(false);
    let phase = status
        .map(|status| format!("{:?}", status.phase))
        .or_else(|| {
            last_report
                .get("phase")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| "not_started".to_string());
    let mut script_errors = Vec::new();
    if let Some(error) = status.and_then(|status| status.last_error.clone()) {
        script_errors.push(error);
    }
    if let Some(diagnostics) = last_report.get("diagnostics").and_then(Value::as_array) {
        for diagnostic in diagnostics.iter().filter_map(Value::as_str) {
            let lower = diagnostic.to_ascii_lowercase();
            if lower.starts_with("error:")
                || lower.contains(" error:")
                || lower.starts_with("panic")
            {
                script_errors.push(diagnostic.to_string());
            }
            if script_errors.len() >= 16 {
                break;
            }
        }
    }
    script_errors.truncate(16);
    let active_camera = active_camera_value(project, scene);
    let source = if status.is_some() {
        "live"
    } else if !last_report.is_null() {
        "headless"
    } else {
        "none"
    };
    let gameplay = last_report.get("gameplay").cloned().unwrap_or(Value::Null);
    json!({
        "ok": true,
        "source": source,
        "project_id": project.id,
        "project_name": project.name,
        "phase": phase,
        "fixed_ticks": fixed_ticks,
        "elapsed_seconds": status.map(|status| status.elapsed_seconds).unwrap_or(0.0),
        "script_instances": status.map(|status| status.script_instances).unwrap_or(0),
        "entity_count": scene.all_live_ids().len(),
        "active_camera": active_camera,
        "view_mode": project.settings.runtime.view_mode.slug(),
        "camera_2d_issue": raf_core::runtime_config::two_d_camera_issue(
            scene,
            &project.settings.runtime,
        )
        .map(|issue| json!({
            "code": issue.code(),
            "detail": issue.detail(),
        })),
        "script_errors": script_errors,
        "camera_ready": camera_ready,
        "budget": {
            "fixed_hz": project.settings.runtime.fixed_hz,
            "script_budget_ms": project.settings.runtime.script_budget_ms,
            "script_operation_limit": project.settings.runtime.script_operation_limit,
            "max_entities": project.settings.runtime.max_entities,
            "physics": project.settings.enable_physics,
            "audio": project.settings.enable_audio,
        },
        "backend": status
            .map(|_| Value::Null)
            .unwrap_or_else(|| last_report.get("backend").cloned().unwrap_or(Value::Null)),
        "last_report_path": last_report_path,
        "gameplay": gameplay,
        "last_report": last_report,
    })
}

fn active_camera_value(project: &Project, scene: &SceneGraph) -> Value {
    let Some(uuid) = project.settings.runtime.active_camera else {
        return Value::Null;
    };
    let Some((id, node)) = scene.iter().find(|(_, node)| node.uuid == uuid) else {
        return json!({"uuid": uuid, "exists": false});
    };
    json!({
        "id": id.0,
        "uuid": node.uuid,
        "name": node.name,
        "exists": true,
        "has_camera_component": node.game_camera.is_some(),
    })
}

/// Commands answered by the attached bridge itself. They describe the live
/// editor and must never fall through to a Game/Electronics domain parser.
fn is_metadata_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "engine.status"
            | "status"
            | "engine.doctor"
            | "doctor"
            | "engine.context"
            | "agent.context"
            | "project.summary"
            | "capabilities.list"
            | "capabilities.search"
            | "project.info"
            | "project.close"
            | "session.list"
            | "session.use"
            | "session.activate"
            | "undo"
            | "redo"
            | "workspace.describe"
            | "scene.outline"
            | "scene.digest"
            | "scene.query"
            | "scene.spatial_map"
            | "scene.spatial"
            | "scene.overlaps"
            | "scene.check_overlaps"
            | "scene.navigation_audit"
            | "scene.diff"
            | "scene.design_audit"
            | "scene.layout_audit"
            | "scene.design_check"
            | "scene.inspect"
            | "selection.get"
            | "viewport.capture"
            | "viewport.screenshot"
            | "assets.catalog"
            | "assets.search"
            | "assets.inspect"
            | "assets.recommend"
            | "scripts.catalog"
            | "scripts.search"
            | "project.health"
            | "scene.verify"
            | "game.validate_layout"
            | "project.save"
            | "project.checkpoint"
            | "checkpoint"
    )
}

fn is_project_save_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "project.save" | "project.checkpoint" | "checkpoint" | "save"
    )
}

fn is_attached_undo_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "transaction.undo" | "undo.token"
    )
}

fn is_editor_history_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "undo" | "redo"
    )
}

fn is_viewport_capture_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "viewport.capture" | "viewport.screenshot"
    )
}

fn is_visual_review_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "scene.visual_review" | "scene.vision" | "viewport.review"
    )
}

fn is_gameplay_audit_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "project.gameplay_audit" | "game.completion_audit" | "gameplay.audit"
    )
}

fn is_task_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "task.list" | "tasks" | "task.get" | "task.events" | "task.cancel"
    )
}

fn execute_attached_task(
    request: &EngineCommandRequest,
    workbench: Option<&mut NativeGameWorkbench>,
    revision: u64,
    language: Language,
) -> EngineCommandResponse {
    let Some(workbench) = workbench else {
        return EngineCommandResponse::error(
            request.id,
            t("agent.task.title", language),
            t("agent.task.workbench_unavailable", language),
        );
    };
    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    match normalized.as_str() {
        "task.list" | "tasks" => {
            let tasks = workbench
                .agent_task_snapshots()
                .into_iter()
                .map(|task| serde_json::to_value(task).unwrap_or(Value::Null))
                .collect::<Vec<_>>();
            metadata_response(
                request.id,
                &t("agent.task.title", language),
                vec![format!(
                    "{} {}",
                    tasks.len(),
                    t("agent.task.retained", language)
                )],
                serde_json::json!({"tasks": tasks, "durable": false}),
                revision,
            )
        }
        "task.get" => {
            let Some(id) = parse_task_id(&request.params) else {
                return EngineCommandResponse::error(
                    request.id,
                    t("agent.task.title", language),
                    t("agent.task.invalid_id", language),
                );
            };
            let task = workbench.agent_task_snapshot_by_id(id);
            let found = task.is_some();
            let mut response = metadata_response(
                request.id,
                &t("agent.task.title", language),
                vec![if task.is_some() {
                    t("agent.task.found", language)
                } else {
                    t("agent.task.not_found", language)
                }],
                serde_json::json!({"task": task}),
                revision,
            );
            response.ok = found;
            response
        }
        "task.events" => {
            let since = request
                .params
                .get("since")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let events = workbench
                .agent_task_events_since(since)
                .into_iter()
                .map(|event| serde_json::to_value(event).unwrap_or(Value::Null))
                .collect::<Vec<_>>();
            metadata_response(
                request.id,
                &t("agent.task.events_title", language),
                vec![format!(
                    "{} {} {} {}.",
                    events.len(),
                    t("agent.task.events_prefix", language),
                    t("agent.task.events_after", language),
                    since
                )],
                serde_json::json!({"events": events, "since": since}),
                revision,
            )
        }
        "task.cancel" => {
            let Some(id) = parse_task_id(&request.params) else {
                return EngineCommandResponse::error(
                    request.id,
                    t("agent.task.cancel_title", language),
                    t("agent.task.invalid_id", language),
                );
            };
            let cancelled = workbench.cancel_agent_task(id);
            let mut response = metadata_response(
                request.id,
                &t("agent.task.cancel_title", language),
                vec![if cancelled {
                    t("agent.task.cancel_requested", language)
                } else {
                    t("agent.task.not_active", language)
                }],
                serde_json::json!({"task_id": id, "cancelled": cancelled}),
                revision,
            );
            response.changed = cancelled;
            response.ok = cancelled;
            response
        }
        _ => unreachable!("is_task_command filtered this command"),
    }
}

fn parse_task_id(params: &Value) -> Option<raf_core::AgentTaskId> {
    let value = params.get("id").or_else(|| params.get("task_id"))?;
    let id = value.as_str()?;
    uuid::Uuid::parse_str(id).ok().map(raf_core::AgentTaskId)
}

fn execute_attached_visual_review(
    request: &EngineCommandRequest,
    project: Option<&Project>,
    settings: &EngineSettings,
    revision: u64,
    language: Language,
) -> EngineCommandResponse {
    let Some(project) = project else {
        return EngineCommandResponse::error(
            request.id,
            t("agent.viewport_capture.no_project", language),
            t("agent.viewport_capture.no_project_detail", language),
        );
    };
    let mut paths = request
        .params
        .get("images")
        .and_then(Value::as_array)
        .map(|images| {
            images
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if let Some(image) = request.params.get("image").and_then(Value::as_str) {
        paths.insert(0, image.to_string());
    }
    paths.truncate(raf_ai::chat_media::MAX_IMAGES);
    let mut images = Vec::new();
    let mut warnings = Vec::new();
    for path in &paths {
        let relative = path.replace('\\', "/");
        let safe = !relative.starts_with('/')
            && !relative.contains(':')
            && relative
                .split('/')
                .all(|component| !matches!(component, "" | "." | ".."))
            && relative.ends_with(".png");
        if !safe {
            warnings.push(format!("Ignored unsafe image reference: {path}"));
            continue;
        }
        match image::image_dimensions(project.path.join(&relative)) {
            Ok((width, height)) => images.push(raf_ai::chat_media::ChatImage {
                file: relative,
                width,
                height,
            }),
            Err(error) => warnings.push(format!("Could not read {path}: {error}")),
        }
    }
    let brief = request
        .params
        .get("brief")
        .cloned()
        .or_else(|| {
            std::fs::read(project.path.join(".aura_rafi/world/brief.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        })
        .unwrap_or(Value::Null);
    let focus = request
        .params
        .get("focus")
        .and_then(Value::as_str)
        .unwrap_or("");
    let reviewer = raf_ai::vision_bridge::select_reviewer(settings);
    let data = raf_ai::vision_bridge::review_images(
        reviewer.as_ref(),
        Some(project.path.as_path()),
        &images,
        &brief,
        focus,
    );
    let status = data
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("error")
        .to_string();
    let summary = match status.as_str() {
        "reviewed" => "Visual review completed.",
        "unavailable" => "Visual review unavailable; captures remain saved as project evidence.",
        "unstructured" => "The vision reviewer returned unstructured text; no score was accepted.",
        "invalid" => "The visual review request had no readable capture.",
        _ => "The visual review call failed.",
    };
    let mut response = metadata_response(request.id, summary, warnings.clone(), data, revision);
    response.ok = !matches!(status.as_str(), "error" | "invalid");
    response.warnings = warnings;
    if status == "unavailable" {
        response.warnings.push(
            "No enabled vision-capable model is configured; the captures were not interpreted."
                .to_string(),
        );
    }
    response.verification = Some(raf_core::VerificationSummary {
        status: match status.as_str() {
            "reviewed" => "reviewed",
            "unavailable" | "unstructured" => "not_checked",
            _ => "failed",
        }
        .to_string(),
        checks: vec![format!("{} capture(s) submitted.", images.len())],
        failures: if matches!(status.as_str(), "error" | "invalid") {
            vec!["The dedicated visual review did not complete.".to_string()]
        } else {
            Vec::new()
        },
    });
    for image in &images {
        response.artifacts.push(ArtifactRef {
            id: image.file.clone(),
            kind: "image/png".to_string(),
            uri: image.file.clone(),
            label: Some("vision_review_input".to_string()),
        });
    }
    response
}

fn execute_attached_viewport_capture(
    request: &EngineCommandRequest,
    mut runtime: Option<&mut NativeEditorRuntime>,
    scene: &SceneGraph,
    project: Option<&Project>,
    selected: &[SceneNodeId],
    revision: u64,
    language: Language,
) -> EngineCommandResponse {
    let mut view = request
        .params
        .get("view")
        .and_then(Value::as_str)
        .unwrap_or("current")
        .trim()
        .to_ascii_lowercase();
    let frame_scene = request
        .params
        .get("frame")
        .and_then(Value::as_str)
        .is_some_and(|value| value.eq_ignore_ascii_case("scene"))
        || request
            .params
            .get("target")
            .and_then(Value::as_str)
            .is_some_and(|value| value.eq_ignore_ascii_case("scene"));
    let requested_targets = capture_target_values(&request.params);
    let selection = SceneSelectionState {
        selected_node: selected.first().copied(),
        selected_nodes: selected.to_vec(),
    };
    let mut focus = Vec::new();
    let mut unresolved = Vec::new();
    if frame_scene {
        focus = scene.all_live_ids();
    } else {
        for target in &requested_targets {
            match resolve_target(scene, &selection, target) {
                Some(id) => focus.push(id),
                None => unresolved.push(target.clone()),
            }
        }
    }
    if !requested_targets.is_empty() && focus.is_empty() && !frame_scene {
        return EngineCommandResponse::error(
            request.id,
            "Viewport capture",
            format!("Capture targets were not found: {}.", unresolved.join(", ")),
        );
    }
    let top_down_map = request
        .params
        .get("preset")
        .and_then(Value::as_str)
        .is_some_and(|preset| {
            preset.eq_ignore_ascii_case("top_down_map")
                || preset.eq_ignore_ascii_case("top_down")
                || preset.eq_ignore_ascii_case("map")
        })
        || request
            .params
            .get("top_down")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    if top_down_map {
        let mut map_params = request.params.clone();
        if map_params.get("root").is_none() {
            if let Some(target) = requested_targets.first() {
                map_params["root"] = Value::String(target.clone());
            }
        }
        let result = crate::agent_map_capture::capture_top_down_map(
            scene,
            project,
            selected,
            &map_params,
            language,
        );
        let mut response = metadata_response(
            request.id,
            &result.summary,
            result.details.clone(),
            result.data.clone(),
            revision,
        );
        response.ok = result.ok;
        response.warnings = result.warnings;
        if let Some(artifact) = result.data.get("artifact").and_then(Value::as_object) {
            if let (Some(id), Some(kind), Some(uri)) = (
                artifact.get("id").and_then(Value::as_str),
                artifact.get("kind").and_then(Value::as_str),
                artifact.get("uri").and_then(Value::as_str),
            ) {
                response.artifacts.push(ArtifactRef {
                    id: id.to_string(),
                    kind: kind.to_string(),
                    uri: uri.to_string(),
                    label: artifact
                        .get("label")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                });
            }
        }
        response.metrics = serde_json::json!({
            "attached": true,
            "observation": true,
            "artifact": true,
            "top_down_map": true,
        });
        return response;
    }
    let contact_sheet = request
        .params
        .get("preset")
        .and_then(Value::as_str)
        .is_some_and(|preset| preset.eq_ignore_ascii_case("contact_sheet"))
        || request
            .params
            .get("contact_sheet")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    if contact_sheet {
        let Some(project) = project else {
            return EngineCommandResponse::error(
                request.id,
                "Viewport capture",
                "A contact sheet requires an active Game project.",
            );
        };
        let mut frames = Vec::new();
        let mut failures = Vec::new();
        for capture_view in ["isometric", "front", "right", "top"] {
            let capture = capture_request(&request.params, capture_view);
            let graphics = runtime.as_deref_mut().map(|runtime| runtime.graphics_mut());
            let result = capture_scene_angle(
                graphics,
                scene,
                Some(project),
                selected,
                &focus,
                &capture,
                language,
            );
            if result.ok {
                if let Some(uri) = result
                    .data
                    .get("artifact")
                    .and_then(Value::as_object)
                    .and_then(|artifact| artifact.get("uri"))
                    .and_then(Value::as_str)
                {
                    frames.push(uri.to_string());
                }
            } else {
                failures.push(format!("{capture_view}: {}", result.summary));
            }
        }
        let label = request
            .params
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("Contact sheet");
        let result = match stitch_contact_sheet(project, &frames, label) {
            Ok(result) => result,
            Err(error) => {
                return EngineCommandResponse::error(request.id, "Viewport capture", error)
            }
        };
        let mut response = metadata_response(
            request.id,
            &result.summary,
            result.details.clone(),
            result.data.clone(),
            revision,
        );
        response.ok = result.ok;
        response.warnings = result.warnings;
        response.warnings.extend(failures);
        if let Some(artifact) = result.data.get("artifact").and_then(Value::as_object) {
            if let (Some(id), Some(kind), Some(uri)) = (
                artifact.get("id").and_then(Value::as_str),
                artifact.get("kind").and_then(Value::as_str),
                artifact.get("uri").and_then(Value::as_str),
            ) {
                response.artifacts.push(ArtifactRef {
                    id: id.to_string(),
                    kind: kind.to_string(),
                    uri: uri.to_string(),
                    label: artifact
                        .get("label")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                });
            }
        }
        response.metrics = serde_json::json!({
            "attached": true,
            "observation": true,
            "artifact": true,
            "contact_sheet": true,
        });
        return response;
    }
    let angle_requested = view != "current"
        || frame_scene
        || !focus.is_empty()
        || request.params.get("yaw_deg").is_some()
        || request.params.get("pitch_deg").is_some()
        || request.params.get("distance").is_some();
    let refresh_requested = request
        .params
        .get("refresh")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let had_runtime = runtime.is_some();
    let result = if !angle_requested {
        match runtime.as_deref_mut() {
            Some(runtime) => {
                if refresh_requested {
                    // The command is serviced before the next compositor tick.
                    // Requesting the document frame makes the capture fresh on
                    // the following tick while preserving synchronous IPC.
                    runtime.request_canvas_frame();
                }
                capture_viewport_artifact(runtime.graphics(), project, language)
            }
            None => {
                view = "isometric".to_string();
                let capture = capture_request(&request.params, &view);
                capture_scene_angle(None, scene, project, selected, &focus, &capture, language)
            }
        }
    } else {
        if view == "current" {
            view = "isometric".to_string();
        }
        let capture = capture_request(&request.params, &view);
        let graphics = runtime.as_deref_mut().map(|runtime| runtime.graphics_mut());
        capture_scene_angle(
            graphics, scene, project, selected, &focus, &capture, language,
        )
    };
    let mut response = metadata_response(
        request.id,
        &result.summary,
        result.details.clone(),
        result.data.clone(),
        revision,
    );
    response.ok = result.ok;
    response.warnings = result.warnings;
    if !unresolved.is_empty() {
        response.warnings.push(format!(
            "Some capture targets were not found and were not framed: {}.",
            unresolved.join(", ")
        ));
    }
    if let Some(object) = response.data.as_object_mut() {
        object.insert(
            "refresh_requested".to_string(),
            Value::Bool(refresh_requested),
        );
        object.insert(
            "capture_is_last_completed_frame".to_string(),
            Value::Bool(refresh_requested && !angle_requested && had_runtime),
        );
    }
    if refresh_requested && !angle_requested && had_runtime {
        response.warnings.push(
            "A fresh viewport frame was requested; the artifact is the last completed frame available to this synchronous call.".to_string(),
        );
    }
    response.metrics = serde_json::json!({"attached": true, "observation": true, "artifact": true});
    if let Some(artifact) = result.data.get("artifact").and_then(Value::as_object) {
        if let (Some(id), Some(kind), Some(uri)) = (
            artifact.get("id").and_then(Value::as_str),
            artifact.get("kind").and_then(Value::as_str),
            artifact.get("uri").and_then(Value::as_str),
        ) {
            response.artifacts.push(ArtifactRef {
                id: id.to_string(),
                kind: kind.to_string(),
                uri: uri.to_string(),
                label: artifact
                    .get("label")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            });
        }
    }
    response
}

fn execute_attached_project_save(
    request: &EngineCommandRequest,
    project: Option<&Project>,
    runtime: Option<&NativeEditorRuntime>,
    scene: &SceneGraph,
    mut electronics: Option<&mut NativeElectronicsEditor>,
    ledger: &mut TransactionLedger,
    language: Language,
    save_queue: Option<&crate::agent_service::SharedSave>,
) -> EngineCommandResponse {
    if let Err(error) = ledger.check_expected(request.expected_revision) {
        let mut response = EngineCommandResponse::error(
            request.id,
            t("agent.project_save.title", language),
            error,
        );
        response.revision = ledger.revision();
        return response;
    }

    if !request.dry_run {
        if let Some(existing) = ledger.find_idempotency_key(request.idempotency_key.as_deref()) {
            let mut response = metadata_response(
                request.id,
                &t("agent.project_save.title", language),
                vec![t("agent.project_save.replayed", language)],
                serde_json::json!({"saved": true, "replayed": true}),
                ledger.revision(),
            );
            response.transaction_id = Some(existing.id);
            response.changed = existing.changed;
            return response;
        }
    }

    let Some(project) = project else {
        return EngineCommandResponse::error(
            request.id,
            t("agent.project_save.title", language),
            t("agent.project_save.no_project", language),
        );
    };
    if !request.dry_run && !request.confirm {
        let mut response = EngineCommandResponse::error(
            request.id,
            t("agent.project_save.title", language),
            t("agent.project_save.confirm_required", language),
        );
        response.revision = ledger.revision();
        return response;
    }

    let diff = serde_json::json!({
        "operation": "project.save",
        "path": project.path,
        "project_type": project_type_label(project.project_type),
    });
    if request.dry_run {
        let mut response = metadata_response(
            request.id,
            &t("agent.project_save.title", language),
            vec![t("agent.project_save.preview", language)],
            serde_json::json!({"preview": diff, "would_change_files": true}),
            ledger.revision(),
        );
        response.diff = Some(diff);
        return response;
    }

    let Some(runtime) = runtime else {
        let mut response = EngineCommandResponse::error(
            request.id,
            t("agent.project_save.title", language),
            t("agent.project_save.runtime_unavailable", language),
        );
        response.revision = ledger.revision();
        return response;
    };
    if project.project_type == ProjectType::Electronics && electronics.is_none() {
        let mut response = EngineCommandResponse::error(
            request.id,
            t("agent.project_save.title", language),
            t("agent.project_save.electronics_unavailable", language),
        );
        response.revision = ledger.revision();
        return response;
    }

    let save_result = if let Some(save_queue) = save_queue {
        let registry = raf_core::session::ProjectSessionRegistry::load_or_legacy(
            &project.path,
            project.project_type,
        );
        registry
            .active()
            .ok_or_else(|| "agent_workspace.document_missing".to_string())
            .and_then(|session| {
                let mut queue = save_queue.borrow_mut();
                queue.wait_for_save()?;
                queue.submit(crate::agent_project_store::DocumentSave::capture(
                    project,
                    session,
                    scene,
                    runtime.node_graph(),
                    electronics.as_deref(),
                    ledger,
                ));
                queue.wait_for_save()
            })
    } else {
        save_project_document(project, scene, runtime.node_graph()).and_then(|_| {
            if let Some(editor) = electronics.as_deref_mut() {
                editor.save(project)
            } else {
                Ok(())
            }
        })
    };
    if let Err(error) = save_result {
        let mut response = EngineCommandResponse::error(
            request.id,
            t("agent.project_save.title", language),
            format!("{}: {error}", t("agent.project_save.failure", language)),
        );
        response.revision = ledger.revision();
        return response;
    }

    // Saving writes the current document but does not create a new scene
    // revision. The transaction remains recorded for idempotency and audit.
    let record = ledger.record_without_undo(
        request.transaction_id.unwrap_or_else(TransactionId::new),
        false,
        Some(diff.clone()),
        request.idempotency_key.clone(),
    );
    let mut response = metadata_response(
        request.id,
        &t("agent.project_save.title", language),
        vec![t("agent.project_save.completed", language)],
        serde_json::json!({
            "saved": true,
            "path": project.path,
            "document_saved": true,
            "waited": request.params.get("wait").and_then(Value::as_bool).unwrap_or(false),
        }),
        record.revision_after,
    );
    response.transaction_id = Some(record.id);
    response.diff = Some(diff);
    response
}

fn execute_attached_undo(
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

    let token = request
        .params
        .get("token")
        .or_else(|| request.params.get("undo_token"))
        .cloned()
        .ok_or_else(|| "token is required for transaction.undo.".to_string())
        .and_then(|value| {
            serde_json::from_value::<UndoToken>(value)
                .map_err(|error| format!("token is invalid: {error}"))
        });
    let token = match token {
        Ok(token) => token,
        Err(error) => {
            let mut response = EngineCommandResponse::error(request.id, "Undo token", error);
            response.revision = ledger.revision();
            return response;
        }
    };

    let can_undo = runtime.can_undo_attached_scene(scene, token, ledger.revision());
    if request.dry_run {
        let mut response = metadata_response(
            request.id,
            "Undo preview",
            vec![if can_undo {
                "The attached scene edit can be rolled back.".to_string()
            } else {
                "The attached undo token is no longer valid.".to_string()
            }],
            serde_json::json!({"preview": true, "would_change": can_undo, "token_valid": can_undo}),
            ledger.revision(),
        );
        response.diff = Some(serde_json::json!({
            "preview": true,
            "would_change": can_undo,
            "operation": "transaction.undo",
        }));
        return response;
    }

    if !can_undo || !runtime.undo_attached_scene(scene, token, ledger.revision()) {
        let mut response = EngineCommandResponse::error(
            request.id,
            "Undo unavailable",
            "The token expired or the scene changed after the attached edit.",
        );
        response.revision = ledger.revision();
        return response;
    }

    let record = ledger.record_without_undo(
        request.transaction_id.unwrap_or_else(TransactionId::new),
        true,
        Some(serde_json::json!({"undone": true, "token": token})),
        request.idempotency_key.clone(),
    );
    EngineCommandResponse {
        protocol: raf_core::COMMAND_PROTOCOL_VERSION,
        id: request.id,
        ok: true,
        changed: true,
        title: "Undo applied".to_string(),
        lines: vec!["The attached scene edit was rolled back.".to_string()],
        data: serde_json::json!({"undone": true, "token": token}),
        warnings: Vec::new(),
        diff: Some(serde_json::json!({"undone": true})),
        undo_available: false,
        revision: record.revision_after,
        transaction_id: Some(record.id),
        undo_token: None,
        artifacts: Vec::new(),
        metrics: serde_json::json!({"attached": true, "undo": true}),
        verification: Some(raf_core::VerificationSummary {
            status: "passed".to_string(),
            checks: vec!["The scene fingerprint matches the pre-edit snapshot.".to_string()],
            failures: Vec::new(),
        }),
    }
}

fn execute_attached_metadata(
    request: &EngineCommandRequest,
    project: Option<&Project>,
    scene: &SceneGraph,
    selected: &[SceneNodeId],
    ledger: &TransactionLedger,
    revision: u64,
    project_assets: &[String],
    catalog_pending: bool,
    catalog_error: Option<&str>,
) -> Option<EngineCommandResponse> {
    if !is_metadata_command(&request.name) {
        return None;
    }

    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    let project_type = project.map(|project| project.project_type);
    let capabilities = project_type
        .map(crate::native_project_controller::project_capabilities)
        .unwrap_or_default();

    if project_type != Some(ProjectType::Game)
        && matches!(
            normalized.as_str(),
            "scene.outline"
                | "scene.digest"
                | "scene.query"
                | "scene.spatial_map"
                | "scene.spatial"
                | "scene.overlaps"
                | "scene.check_overlaps"
                | "scene.navigation_audit"
                | "scene.diff"
                | "scene.design_audit"
                | "scene.layout_audit"
                | "scene.design_check"
                | "scene.inspect"
                | "selection.get"
                | "scene.verify"
                | "game.validate_layout"
                | "project.health"
        )
    {
        return Some(EngineCommandResponse::error(
            request.id,
            "Project observation",
            "Scene perception is currently available only for an attached Game project.",
        ));
    }

    let response = match normalized.as_str() {
        "engine.status" | "status" => {
            let entity_count = project_type
                .filter(|project_type| *project_type == ProjectType::Game)
                .map(|_| scene.all_live_ids().len())
                .unwrap_or_default();
            editor_status_response(request.id, project, entity_count, &capabilities, revision)
        }
        "engine.doctor" | "doctor" => {
            let hardware = raf_core::hardware::report();
            let lines = vec![
                "Attached editor is responding.".to_string(),
                format!(
                    "{} {} · {} logical core(s) · {} MB RAM",
                    hardware.os,
                    hardware.os_version.clone().unwrap_or_default(),
                    hardware.cpu_cores,
                    hardware.ram_total_mb.unwrap_or(0)
                ),
            ];
            metadata_response(
                request.id,
                "Rafi doctor",
                lines,
                json!({
                    "attached": true,
                    "hardware": hardware,
                    "project": project.map(project_info_value),
                    "revision": revision,
                }),
                revision,
            )
        }
        "capabilities.list" | "capabilities.search" => {
            let query = request
                .params
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("");
            let catalog = CapabilityCatalog::builtin();
            let query = query.trim().to_ascii_lowercase();
            let entries: Vec<Value> = capabilities
                .iter()
                .filter(|name| {
                    query.is_empty()
                        || name.to_ascii_lowercase().contains(&query)
                        || catalog
                            .find(name)
                            .is_some_and(|definition| capability_matches(definition, &query))
                })
                .map(|name| {
                    catalog.find(name).map(capability_value).unwrap_or_else(|| {
                        serde_json::json!({
                            "name": name,
                            "aliases": [],
                            "domain": "shared",
                            "category": "inspection",
                            "description_key": "commands.attached_metadata.desc",
                            "parameters": [],
                            "examples": [],
                            "risk": "read",
                            "read_only": true,
                        })
                    })
                })
                .collect();
            metadata_response(
                request.id,
                if normalized == "capabilities.search" {
                    "Capabilities search"
                } else {
                    "Capabilities"
                },
                vec![format!("{} live capability(ies).", entries.len())],
                serde_json::json!({
                    "version": catalog.version,
                    "query": query,
                    "project_type": project_type.map(project_type_label),
                    "capabilities": entries,
                }),
                revision,
            )
        }
        "project.info" => {
            let Some(project) = project else {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Project info",
                    "No project is open in the attached editor.",
                ));
            };
            metadata_response(
                request.id,
                "Project info",
                vec![format!(
                    "{} ({}).",
                    project.name,
                    project_type_label(project.project_type)
                )],
                project_info_value(project),
                revision,
            )
        }
        "project.close" => {
            let Some(project) = project else {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Project close",
                    "No project is open in the attached editor.",
                ));
            };
            let mut response = metadata_response(
                request.id,
                "Project remains open",
                vec![
                    "The attached editor keeps the live document open; close it from the editor UI."
                        .to_string(),
                ],
                serde_json::json!({
                    "closed": false,
                    "detached": true,
                    "project": project.name,
                    "reason": "attached_editor_owns_document",
                }),
                revision,
            );
            response.changed = false;
            response
        }
        "session.use" | "session.activate" => {
            let Some(project) = project else {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Session use",
                    "No project is open in the attached editor.",
                ));
            };
            let target = request
                .params
                .get("id")
                .or_else(|| request.params.get("session"))
                .or_else(|| request.params.get("name"))
                .and_then(Value::as_str);
            let Some(target) = target else {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Session use",
                    "Provide id, session or name.",
                ));
            };
            let mut registry =
                ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
            let Some(session) = registry.sessions.iter().find(|session| {
                session.id.0.to_string() == target || session.name.eq_ignore_ascii_case(target)
            }) else {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Session use",
                    format!("Session '{target}' was not found."),
                ));
            };
            let selected = session.id;
            let name = session.name.clone();
            registry.active_session = selected;
            if let Err(error) = registry.save(&project.path) {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Session use",
                    error,
                ));
            }
            metadata_response(
                request.id,
                "Session activated",
                vec![format!("Active session: {name}.")],
                serde_json::json!({"active_session": selected, "name": name}),
                revision,
            )
        }
        "undo" | "redo" => {
            let mut response = EngineCommandResponse::error(
                request.id,
                "Document history",
                "Undo and redo require the attached runtime host; use transaction.undo with a scoped token or the editor history controls.",
            );
            response.revision = revision;
            response
        }
        "session.list" => {
            let Some(project) = project else {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Sessions",
                    "No project is open in the attached editor.",
                ));
            };
            let registry =
                ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
            let sessions: Vec<Value> = registry
                .sessions
                .iter()
                .map(|session| {
                    serde_json::json!({
                        "id": session.id,
                        "name": session.name,
                        "kind": format!("{:?}", session.kind),
                        "directory": session.directory,
                        "active": session.id == registry.active_session,
                    })
                })
                .collect();
            metadata_response(
                request.id,
                "Sessions",
                vec![format!("{} session(s).", sessions.len())],
                serde_json::json!({
                    "sessions": sessions,
                    "active_session": registry.active_session,
                }),
                revision,
            )
        }
        "workspace.describe" => {
            let Some(project) = project else {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Workspace",
                    "No project is open in the attached editor.",
                ));
            };
            let (files, directories) = count_workspace_entries(&project.path);
            metadata_response(
                request.id,
                "Workspace",
                vec![format!("{} files, {} directories.", files, directories)],
                serde_json::json!({
                    "path": project.path,
                    "files": files,
                    "directories": directories,
                    "internal_metadata_skipped": true,
                }),
                revision,
            )
        }
        "engine.context" | "agent.context" | "project.summary" => {
            let Some(project) = project else {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Project context",
                    "No project is open in the attached editor.",
                ));
            };
            let registry =
                ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
            let active_session = registry.active().map(|session| {
                serde_json::json!({"id": session.id, "name": session.name, "kind": format!("{:?}", session.kind)})
            });
            let (files, directories) = count_workspace_entries(&project.path);
            let scene_data = if project.project_type == ProjectType::Game {
                agent_context::scene_context(scene, selected)
            } else {
                serde_json::Value::Null
            };
            let used_assets = project_assets
                .iter()
                .filter(|asset| {
                    scene.iter().any(|(_, node)| {
                        node.source_asset.as_deref().is_some_and(|source| {
                            let asset = normalize_asset_path(asset);
                            let source = normalize_asset_path(source);
                            asset == source || asset.ends_with(&source) || source.ends_with(&asset)
                        })
                    })
                })
                .count();
            metadata_response(
                request.id,
                "Project context",
                vec![format!(
                    "Live {} context at revision {}.",
                    project_type_label(project.project_type),
                    revision
                )],
                serde_json::json!({
                    "project": project_info_value(project),
                    "session": active_session,
                    "revision": revision,
                    "capabilities": capabilities,
                    "workspace": {"files": files, "directories": directories, "internal_metadata_skipped": true},
                    "scene": scene_data,
                    "assets": {"imported": project_assets.len(), "used": used_assets, "unused": project_assets.len().saturating_sub(used_assets), "catalog_pending": catalog_pending},
                    "runtime_enabled": true,
                    "play_enabled": false,
                    "runtime_access": "headless_capture_and_confirm_gated_control",
                }),
                revision,
            )
        }
        "scene.outline" => observation_metadata_response(
            request.id,
            agent_context::scene_outline(scene, &request.params, selected),
            revision,
        ),
        "scene.digest" => observation_metadata_response(
            request.id,
            agent_context::scene_digest(scene, project_assets, &request.params, selected),
            revision,
        ),
        "scene.query" => observation_metadata_response(
            request.id,
            agent_context::scene_query(scene, &request.params, selected),
            revision,
        ),
        "scene.spatial_map" | "scene.spatial" => observation_metadata_response(
            request.id,
            agent_context::scene_spatial_map(scene, &request.params, selected),
            revision,
        ),
        "scene.overlaps" | "scene.check_overlaps" => observation_metadata_response(
            request.id,
            agent_context::scene_check_overlaps(scene, &request.params, selected),
            revision,
        ),
        "scene.navigation_audit" => observation_metadata_response(
            request.id,
            agent_context::scene_navigation_audit(scene, &request.params, selected),
            revision,
        ),
        "scene.diff" => {
            let from_revision = request
                .params
                .get("from_revision")
                .and_then(Value::as_u64)
                .unwrap_or_else(|| revision.saturating_sub(1));
            match ledger.diff_since(from_revision) {
                Ok(data) => metadata_response(
                    request.id,
                    "Scene diff",
                    vec![format!(
                        "Scene changes from revision {from_revision} to {revision}."
                    )],
                    data,
                    revision,
                ),
                Err(error) => {
                    let mut response =
                        EngineCommandResponse::error(request.id, "Scene diff", error);
                    response.revision = revision;
                    response
                }
            }
        }
        "scene.design_audit" | "scene.layout_audit" | "scene.design_check" => {
            observation_metadata_response(
                request.id,
                agent_context::scene_design_audit(scene, &request.params, selected),
                revision,
            )
        }
        "scene.inspect" => observation_metadata_response(
            request.id,
            agent_context::scene_inspect(scene, &request.params, selected),
            revision,
        ),
        "selection.get" => observation_metadata_response(
            request.id,
            agent_context::selection_info(scene, selected),
            revision,
        ),
        "assets.inspect" => observation_metadata_response(
            request.id,
            agent_context::asset_inspect(
                scene,
                project_assets,
                &request.params,
                catalog_pending,
                catalog_error,
            ),
            revision,
        ),
        "assets.catalog" | "assets.search" => observation_metadata_response(
            request.id,
            agent_context::assets_catalog(
                scene,
                project_assets,
                &request.params,
                catalog_pending,
                catalog_error,
            ),
            revision,
        ),
        "assets.recommend" => observation_metadata_response(
            request.id,
            agent_context::assets_recommend_with_metadata(
                scene,
                project_assets,
                &request.params,
                catalog_pending,
                catalog_error,
                &project
                    .map(|p| {
                        raf_assets::recommendation::recommendation_metadata(&p.path, project_assets)
                    })
                    .unwrap_or_default(),
            ),
            revision,
        ),
        "scripts.catalog" | "scripts.search" => observation_metadata_response(
            request.id,
            agent_context::scripts_catalog(scene, project_assets, &request.params),
            revision,
        ),
        "project.health" => observation_metadata_response(
            request.id,
            agent_context::project_health_scoped(scene, project_assets, &request.params),
            revision,
        ),
        "scene.verify" | "game.validate_layout" => observation_metadata_response(
            request.id,
            agent_context::scene_verify(scene, &request.params, selected),
            revision,
        ),
        _ => unreachable!("is_metadata_command filtered this command"),
    };
    Some(response)
}

fn observation_metadata_response(
    id: raf_core::CommandId,
    observation: AgentObservationResult,
    revision: u64,
) -> EngineCommandResponse {
    let ok = observation.is_success();
    let mut response = metadata_response(
        id,
        &observation.title,
        vec![observation.summary],
        observation.data,
        revision,
    );
    response.ok = ok;
    response.warnings = observation.warnings;
    response.verification = observation.verification;
    response.metrics = serde_json::json!({"attached": true, "observation": true});
    response
}

fn is_performance_command(name: &str) -> bool {
    name.starts_with("performance.")
}

/// Serves performance telemetry and benchmark lifecycles over the attached
/// boundary. Reads are provided by the same thread-local source used by the
/// native Agent; nothing here starts Play or the runtime.
fn execute_attached_performance(
    request: &EngineCommandRequest,
    runtime: Option<&mut NativeEditorRuntime>,
    project: Option<&Project>,
    scene: &SceneGraph,
    revision: u64,
) -> EngineCommandResponse {
    let no_viewport = || {
        EngineCommandResponse::error(
            request.id,
            "Performance",
            "Performance telemetry requires a live editor viewport. Open the project in an \
             editor window; the Hub and headless hosts have no frame loop to sample.",
        )
    };
    match request.name.as_str() {
        "performance.stats" => {
            let seconds = request
                .params
                .get("window_seconds")
                .and_then(Value::as_f64)
                .unwrap_or(DEFAULT_WINDOW_SECONDS as f64) as f32;
            let Some(runtime) = runtime else {
                return no_viewport();
            };
            let environment = performance_environment(runtime, scene, revision);
            let window = performance_telemetry::window(seconds, &environment);
            let mut lines = vec![format!(
                "{:.1} FPS avg (p95 frame {:.2} ms) | CPU {:.2} ms | GPU {:.2} ms | {}",
                window.fps.avg,
                window.frame_ms.p95,
                window.cpu_ms.avg,
                window.gpu_ms.avg,
                window.diagnosis.verdict
            )];
            lines.extend(window.diagnosis.evidence.iter().take(2).cloned());
            metadata_response(
                request.id,
                "Performance stats",
                lines,
                json!({"window": window}),
                revision,
            )
        }
        "performance.benchmark.start" => {
            let Some(project) = project else {
                return EngineCommandResponse::error(
                    request.id,
                    "Performance benchmark",
                    "Benchmarks require an open project.",
                );
            };
            let Some(runtime) = runtime else {
                return no_viewport();
            };
            let measured_seconds = request
                .params
                .get("seconds")
                .and_then(Value::as_f64)
                .unwrap_or(10.0)
                .clamp(1.0, 600.0) as f32;
            let warmup_seconds = request
                .params
                .get("warmup_seconds")
                .and_then(Value::as_f64)
                .unwrap_or(2.0)
                .clamp(0.0, 60.0) as f32;
            let label = request
                .params
                .get("label")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .unwrap_or("benchmark");
            let environment = performance_environment(runtime, scene, revision);
            let identity = BenchmarkProject {
                id: project.id.to_string(),
                path: project.path.display().to_string(),
                engine_version: project.engine_version.clone(),
            };
            match performance_telemetry::start_benchmark(
                label,
                warmup_seconds,
                measured_seconds,
                identity,
                environment.clone(),
            ) {
                Ok(id) => {
                    runtime.set_benchmark_sampling(true);
                    metadata_response(
                        request.id,
                        "Benchmark started",
                        vec![format!(
                            "Benchmark {id}: {warmup_seconds:.1}s warmup + {measured_seconds:.1}s \
                             measured. Keep the viewport active, then call \
                             performance.benchmark.status."
                        )],
                        json!({
                            "id": id,
                            "phase": "warmup",
                            "warmup_seconds": warmup_seconds,
                            "measured_seconds": measured_seconds,
                            "environment": environment,
                        }),
                        revision,
                    )
                }
                Err(error) => {
                    EngineCommandResponse::error(request.id, "Performance benchmark", error)
                }
            }
        }
        "performance.benchmark.status" => {
            let requested_id = request.params.get("id").and_then(Value::as_str);
            let Some(progress) = performance_telemetry::benchmark_progress() else {
                if let (Some(id), Some(project)) = (requested_id, project) {
                    let store = BenchmarkStore::for_project(&project.path);
                    if let Ok(report) = store.load(id) {
                        return metadata_response(
                            request.id,
                            "Benchmark report",
                            benchmark_report_lines(&report),
                            json!({"report": report}),
                            revision,
                        );
                    }
                }
                return EngineCommandResponse::error(
                    request.id,
                    "Performance benchmark",
                    "No benchmark is active. Start one with performance.benchmark.start.",
                );
            };
            if let Some(id) = requested_id {
                if !id.eq_ignore_ascii_case(&progress.id) {
                    return EngineCommandResponse::error(
                        request.id,
                        "Performance benchmark",
                        format!(
                            "Benchmark '{id}' is not active; '{}' is the current run.",
                            progress.id
                        ),
                    );
                }
            }
            if progress.phase == BenchmarkPhase::Completed {
                return finalize_attached_benchmark(request.id, project, runtime, revision);
            }
            metadata_response(
                request.id,
                "Benchmark status",
                vec![format!(
                    "{}: {} — {:.1}s measured, {:.1}s remaining, {:.1} FPS avg.",
                    progress.id,
                    progress.phase.as_str(),
                    progress.measured_seconds,
                    progress.remaining_seconds,
                    progress.fps_avg
                )],
                json!({"progress": progress}),
                revision,
            )
        }
        "performance.benchmark.stop" => {
            finalize_attached_benchmark(request.id, project, runtime, revision)
        }
        "performance.benchmark.cancel" => {
            if let Some(runtime) = runtime {
                runtime.set_benchmark_sampling(false);
            }
            match performance_telemetry::cancel_benchmark() {
                Some(id) => metadata_response(
                    request.id,
                    "Benchmark cancelled",
                    vec![format!("Cancelled benchmark {id}.")],
                    json!({"cancelled": id}),
                    revision,
                ),
                None => EngineCommandResponse::error(
                    request.id,
                    "Performance benchmark",
                    "No benchmark is active.",
                ),
            }
        }
        "performance.benchmark.list" => {
            let Some(project) = project else {
                return EngineCommandResponse::error(
                    request.id,
                    "Performance benchmark",
                    "Benchmarks require an open project.",
                );
            };
            match BenchmarkStore::for_project(&project.path).list() {
                Ok(reports) => {
                    let mut lines: Vec<String> = reports
                        .iter()
                        .take(6)
                        .map(|report| {
                            format!(
                                "{} — {:.1} FPS avg, p95 {:.2} ms ({})",
                                report.id, report.fps_avg, report.frame_p95, report.verdict
                            )
                        })
                        .collect();
                    if lines.is_empty() {
                        lines.push("No saved benchmarks yet.".to_string());
                    }
                    metadata_response(
                        request.id,
                        "Benchmarks",
                        lines,
                        json!({"count": reports.len(), "benchmarks": reports}),
                        revision,
                    )
                }
                Err(error) => {
                    EngineCommandResponse::error(request.id, "Performance benchmark", error)
                }
            }
        }
        "performance.benchmark.compare" => {
            let (Some(left), Some(right)) = (
                request.params.get("a").and_then(Value::as_str),
                request.params.get("b").and_then(Value::as_str),
            ) else {
                return EngineCommandResponse::error(
                    request.id,
                    "Performance benchmark",
                    "performance.benchmark.compare requires 'a' and 'b' benchmark ids.",
                );
            };
            let Some(project) = project else {
                return EngineCommandResponse::error(
                    request.id,
                    "Performance benchmark",
                    "Benchmarks require an open project.",
                );
            };
            match BenchmarkStore::for_project(&project.path).compare(left, right) {
                Ok(comparison) => {
                    let mut lines = vec![format!(
                        "{} → {}: {} | FPS {:+.1}% | p95 frame {:+.1}%",
                        comparison.left.id,
                        comparison.right.id,
                        comparison.verdict,
                        comparison.fps.delta_percent,
                        comparison.frame_p95.delta_percent
                    )];
                    lines.extend(comparison.warnings.clone());
                    metadata_response(
                        request.id,
                        "Benchmark comparison",
                        lines,
                        json!(comparison),
                        revision,
                    )
                }
                Err(error) => {
                    EngineCommandResponse::error(request.id, "Performance benchmark", error)
                }
            }
        }
        other => EngineCommandResponse::error(
            request.id,
            "Performance",
            format!("Unknown performance command '{other}'."),
        ),
    }
}

fn performance_environment(
    runtime: &NativeEditorRuntime,
    scene: &SceneGraph,
    revision: u64,
) -> PerformanceEnvironment {
    let snapshot = runtime.graphics().snapshot();
    let scheduler = snapshot.scheduler_metrics;
    let metrics = snapshot.last_frame_metrics;
    let backend = snapshot
        .capabilities
        .map(|capabilities| format!("{:?}", capabilities.backend))
        .unwrap_or_else(|| snapshot.status_badge());
    let gpu_hardware = snapshot
        .capabilities
        .is_some_and(|capabilities| capabilities.gpu_hardware);
    let gpu_timing_supported = snapshot
        .capabilities
        .is_some_and(|capabilities| capabilities.timestamp_queries)
        || metrics.gpu_timing_supported;
    let [width, height] = runtime.target_size();
    PerformanceEnvironment {
        backend,
        gpu_hardware,
        gpu_timing_supported,
        target_fps: scheduler.target_fps,
        requested_target_fps: scheduler.requested_target_fps,
        width,
        height,
        revision,
        scene_fingerprint: crate::scene_history::scene_fingerprint(scene),
    }
}

fn finalize_attached_benchmark(
    id: raf_core::CommandId,
    project: Option<&Project>,
    runtime: Option<&mut NativeEditorRuntime>,
    revision: u64,
) -> EngineCommandResponse {
    let Some(project) = project else {
        return EngineCommandResponse::error(
            id,
            "Performance benchmark",
            "Benchmarks require an open project.",
        );
    };
    match performance_telemetry::finish_benchmark() {
        Ok(report) => {
            if let Some(runtime) = runtime {
                runtime.set_benchmark_sampling(false);
            }
            let store = BenchmarkStore::for_project(&project.path);
            match store.save(&report) {
                Ok(path) => metadata_response(
                    id,
                    "Benchmark report",
                    benchmark_report_lines(&report),
                    json!({
                        "report": report,
                        "saved_path": path.display().to_string(),
                    }),
                    revision,
                ),
                Err(error) => EngineCommandResponse::error(
                    id,
                    "Performance benchmark",
                    format!("The benchmark finished but its report could not be saved: {error}"),
                ),
            }
        }
        Err(error) => EngineCommandResponse::error(id, "Performance benchmark", error),
    }
}

fn benchmark_report_lines(report: &raf_core::performance::BenchmarkReport) -> Vec<String> {
    vec![
        format!(
            "{:.1} FPS avg | p95 frame {:.2} ms | CPU {:.2} ms | GPU {:.2} ms | {}",
            report.window.fps.avg,
            report.window.frame_ms.p95,
            report.window.cpu_ms.avg,
            report.window.gpu_ms.avg,
            report.window.diagnosis.verdict
        ),
        format!(
            "{} sample(s) over {:.1}s in {}x{} on {}.",
            report.sample_count,
            report.measured_seconds,
            report.window.environment.width,
            report.window.environment.height,
            report.window.environment.backend
        ),
        format!("Saved as {}.", report.id),
    ]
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
