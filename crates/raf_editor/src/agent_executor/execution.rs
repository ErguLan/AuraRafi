//! Parsed command execution for the Agent tool gateway.

use raf_core::scene::SceneGraph;
use raf_core::{CommandEndpoint, EngineCommandRequest, EngineCommandResponse, TransactionLedger};

use crate::commands::game::{
    self, GameCommandContext, GameViewportPort, HeadlessGameViewportPort, SceneSelectionState,
};
use crate::commands::gateway::{CommandGateway, ParsedCommandExecutor};
use crate::commands::output::CommandOutput;
use crate::commands::parser::ParsedCommand;
use crate::electronics_controller::NativeElectronicsEditor;
use serde_json::Value;

use super::scripting;
use super::{AgentEditorAction, AgentProjectContext};
pub(super) struct AgentParsedExecutor<'a> {
    pub(super) scene: &'a mut SceneGraph,
    pub(super) selection: &'a mut SceneSelectionState,
    pub(super) viewport: &'a mut dyn GameViewportPort,
    pub(super) electronics: Option<&'a mut NativeElectronicsEditor>,
    pub(super) project: Option<&'a AgentProjectContext>,
    pub(super) editor_actions: &'a mut Vec<AgentEditorAction>,
}

impl AgentParsedExecutor<'_> {
    fn execute_live(&mut self, command: &ParsedCommand) -> CommandOutput {
        let _project_root = crate::commands::game::bind_project_root(
            self.project.map(|project| project.root.clone()),
        );
        if command.name.starts_with("terrain.") {
            let root = self.project.map(|project| project.root.as_path());
            return crate::commands::terrain::execute_with_scene(command, root, self.scene);
        }
        if crate::commands::ui::supports(&command.name) {
            let assets = self.project.map(|p| p.root.join("assets"));
            return crate::commands::ui::execute(command, assets.as_deref(), false);
        }
        if command.name.starts_with("lighting.") {
            return crate::commands::lighting::execute(command, self.scene);
        }
        if command.name.starts_with("electronics.") || command.name.starts_with("pcb.") {
            return self
                .electronics
                .as_deref_mut()
                .map(|editor| editor.execute_catalog_command(&command.name, command))
                .unwrap_or_else(|| {
                    CommandOutput::error(
                        "Agent command",
                        "The native Electronics document is not mounted for this session.",
                    )
                });
        }
        if let Some(output) = scripting::execute(
            command,
            self.scene,
            self.project
                .map(|project| project.root.join("assets"))
                .as_deref(),
        ) {
            return output;
        }
        if game::supports(&command.name) || game::is_game_surface(&command.name) {
            let mut context = GameCommandContext {
                scene: self.scene,
                selection: self.selection,
                viewport: self.viewport as &mut dyn GameViewportPort,
            };
            return game::execute(&command.name, command, &mut context);
        }
        match command.name.as_str() {
            "undo" => {
                self.editor_actions.push(AgentEditorAction::Undo);
                CommandOutput::info(
                    "Undo",
                    vec!["Undo queued.".to_string()],
                    serde_json::json!({"ok": true, "queued": true}),
                )
            }
            "redo" => {
                self.editor_actions.push(AgentEditorAction::Redo);
                CommandOutput::info(
                    "Redo",
                    vec!["Redo queued.".to_string()],
                    serde_json::json!({"ok": true, "queued": true}),
                )
            }
            _ => {
                let details = match raf_core::capabilities::agent_mount(&command.name) {
                    raf_core::capabilities::AgentMount::Unavailable(reason) => format!(
                        "Command '{}' is not available from the in-editor Agent ({}). Call capabilities_search to see mounted capabilities.",
                        command.name, reason
                    ),
                    _ => format!(
                        "Command '{}' is not mounted in this executor. Call capabilities_search for mounted capabilities; no command was executed.",
                        command.name
                    ),
                };
                CommandOutput::error("Agent command", details)
            }
        }
    }
}

impl ParsedCommandExecutor for AgentParsedExecutor<'_> {
    fn scene_entity_count(&self) -> Option<usize> {
        Some(self.scene.all_live_ids().len())
    }

    fn execute_parsed(&mut self, command: &ParsedCommand) -> CommandOutput {
        self.execute_live(command)
    }

    fn preview_parsed(&mut self, command: &ParsedCommand) -> CommandOutput {
        let _project_root = crate::commands::game::bind_project_root(
            self.project.map(|project| project.root.clone()),
        );
        if command.name.starts_with("terrain.") {
            if matches!(command.name.as_str(), "terrain.undo" | "terrain.redo") {
                return CommandOutput::info(
                    format!("Preview {}", command.name),
                    vec!["No terrain pages or road nodes were changed.".to_string()],
                    serde_json::json!({
                        "ok": true,
                        "preview": true,
                        "changed": false,
                        "command": command.name,
                    }),
                );
            }
            let mut preview = command.clone();
            preview
                .args
                .insert("dry_run".to_string(), "true".to_string());
            if let Some(Value::Object(args)) = preview.structured_args.as_mut() {
                args.insert("dry_run".to_string(), Value::Bool(true));
            }
            let root = self.project.map(|project| project.root.as_path());
            let mut scene = (*self.scene).clone();
            return crate::commands::terrain::execute_with_scene(&preview, root, &mut scene);
        }
        if crate::commands::ui::supports(&command.name) {
            let assets = self.project.map(|p| p.root.join("assets"));
            return crate::commands::ui::execute(command, assets.as_deref(), true);
        }
        if command.name.starts_with("lighting.") {
            return crate::commands::lighting::execute(command, &mut self.scene.clone());
        }
        if let Some(output) = scripting::preview(
            command,
            self.scene,
            self.project
                .map(|project| project.root.join("assets"))
                .as_deref(),
        ) {
            return output;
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
                    "next": "Call scene_commit with Apply permission to execute the compiled plan.",
                }),
            );
        }
        if matches!(
            command.name.as_str(),
            "world.recipe" | "world.script" | "scene.visual_diff" | "game.visual_diff"
        ) {
            return CommandOutput::info(
                format!("Preview {}", command.name),
                vec!["No project state was changed.".to_string()],
                serde_json::json!({
                    "command": command.name,
                    "params": command.args,
                    "preview": true,
                    "would_change": true
                }),
            );
        }
        if command.name.starts_with("billboard.") || command.name.starts_with("inventory.") {
            let mut scene = self.scene.clone();
            let mut selection = self.selection.clone();
            let mut viewport = HeadlessGameViewportPort::default();
            viewport.set_selected_ids(selection.selected_nodes.clone());
            let mut context = GameCommandContext {
                scene: &mut scene,
                selection: &mut selection,
                viewport: &mut viewport,
            };
            game::execute_with_mode(&command.name, command, &mut context, true)
        } else if game::supports(&command.name) || game::is_game_surface(&command.name) {
            let mut scene = self.scene.clone();
            let mut selection = self.selection.clone();
            let mut viewport = HeadlessGameViewportPort::default();
            viewport.set_selected_ids(selection.selected_nodes.clone());
            let mut context = GameCommandContext {
                scene: &mut scene,
                selection: &mut selection,
                viewport: &mut viewport,
            };
            game::execute_with_mode(&command.name, command, &mut context, true)
        } else {
            CommandOutput::changed(
                format!("Preview {}", command.name),
                vec!["No project state was changed.".to_string()],
                serde_json::json!({
                    "command": command.name,
                    "params": command.args,
                    "preview": true
                }),
            )
        }
    }
}

/// Runs one structured catalog command through the same gateway and parsed
/// executor used by every Agent tool. Pilot shares this path so its edits keep
/// the same routing, validation, revision and undo semantics.
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_command_request(
    scene: &mut SceneGraph,
    selection: &mut SceneSelectionState,
    viewport: &mut dyn GameViewportPort,
    electronics: Option<&mut NativeElectronicsEditor>,
    project: Option<&AgentProjectContext>,
    editor_actions: &mut Vec<AgentEditorAction>,
    ledger: &mut TransactionLedger,
    request: EngineCommandRequest,
) -> EngineCommandResponse {
    let executor = AgentParsedExecutor {
        scene,
        selection,
        viewport,
        electronics,
        project,
        editor_actions,
    };
    let mut gateway = CommandGateway {
        executor,
        ledger: std::mem::take(ledger),
    };
    let response = gateway.execute(request);
    *ledger = gateway.ledger;
    response
}
