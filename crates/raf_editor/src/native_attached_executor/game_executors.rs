use super::*;

impl ParsedCommandExecutor for NativeElectronicsCommandExecutor<'_> {
    fn execute_parsed(&mut self, command: &ParsedCommand) -> CommandOutput {
        self.editor.execute_catalog_command(&command.name, command)
    }

    fn preview_parsed(&mut self, command: &ParsedCommand) -> CommandOutput {
        let mut schematic = self.editor.schematic.clone();
        let mut pcb = self.editor.pcb.clone();
        let mut context = crate::commands::electronics::ElectronicsCommandContext {
            schematic_view: crate::commands::electronics::SchematicCommandView {
                schematic: &mut schematic,
                selected_component: None,
                selected_wire: None,
            },
            pcb_view: crate::commands::electronics::PcbCommandView {
                layout: &mut pcb,
                selected_component: None,
                selected_trace: None,
            },
        };
        crate::commands::electronics::execute(&command.name, command, &mut context)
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
