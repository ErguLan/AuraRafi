use super::*;

pub(super) fn apply_console_command(
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    raw: &str,
) -> CommandOutput {
    let parsed = match parse_console_input(raw) {
        Ok(ParsedInput::Command(command)) => command,
        Ok(ParsedInput::Message(message)) => {
            return CommandOutput::info(
                "Console",
                vec![message],
                serde_json::json!({"ok": true, "kind": "message"}),
            );
        }
        Err(error) => return CommandOutput::error("Console command", error),
    };

    if matches!(parsed.name.as_str(), "help" | "commands") {
        return CommandOutput::info(
            "Console commands",
            vec![
                "/game.describe_scene".to_string(),
                "/game.add primitive=cube".to_string(),
                "/game.camera action=create".to_string(),
                "/script.compile_nodes file=nodes.ron".to_string(),
                "/navigation.bake cell_size=0.4 tile_size=16".to_string(),
                "/terrain.bake path=terrain/hills.rterrain".to_string(),
                "/lighting.bake path=lightmaps/level.raflight.ron".to_string(),
                "/navigation.debug on".to_string(),
                "/game.select name=Player".to_string(),
                "/undo".to_string(),
                "/redo".to_string(),
            ],
            serde_json::json!({"ok": true}),
        );
    }

    let _project_root =
        crate::commands::game::bind_project_root(project.map(|project| project.path.clone()));
    let mut selection = SceneSelectionState {
        selected_node: runtime.game_viewport().selected.first().copied(),
        selected_nodes: runtime.game_viewport().selected.clone(),
    };
    let output = if crate::commands::ui::supports(&parsed.name) {
        let assets = project.map(|p| p.path.join("assets"));
        crate::commands::ui::execute(&parsed, assets.as_deref(), false)
    } else if parsed.name.starts_with("terrain.") {
        let root = project.map(|project| project.path.clone());
        let before = scene.clone();
        let output = crate::commands::terrain::execute_with_scene(&parsed, root.as_deref(), scene);
        if output.changed {
            if parsed.name == "terrain.road" {
                runtime.record_scene_change(before, scene);
            } else {
                runtime.game_viewport_mut().invalidate_terrain_preview();
                if let Some(path) = parsed
                    .arg("path")
                    .or_else(|| parsed.arg("asset"))
                    .or_else(|| parsed.arg("terrain"))
                {
                    runtime.terrain_mut().set_reference(path.to_string());
                    let _ = runtime.terrain_mut().refresh();
                }
            }
        } else if output.level == CommandLevel::Error {
            if let Some(message) = output.lines.first() {
                runtime.terrain_mut().set_error(message.clone());
            }
        }
        output
    } else if parsed.name == "lighting.bake" {
        apply_lighting_bake_command(runtime, scene, project, &parsed)
    } else if parsed.name.starts_with("lighting.") {
        let before = scene.clone();
        let output = crate::commands::lighting::execute(&parsed, scene);
        if output.changed {
            runtime.record_scene_change(before, scene);
        }
        output
    } else if parsed.name.starts_with("behavior.")
        || parsed.name.starts_with("prefab.")
        || parsed.name.starts_with("assembly.")
    {
        apply_behavior_command(runtime, scene, project, &parsed)
    } else if parsed.name.starts_with("game.")
        || parsed.name.starts_with("world.")
        || parsed.name.starts_with("particles.")
        || parsed.name.starts_with("billboard.")
        || parsed.name.starts_with("inventory.")
        || parsed.name == "material.create"
        || parsed.name == "scene.visual_diff"
    {
        let viewport = runtime.game_viewport_mut();
        let mut context = GameCommandContext {
            scene,
            selection: &mut selection,
            viewport: viewport as &mut dyn GameViewportPort,
        };
        crate::commands::game::execute(&parsed.name, &parsed, &mut context)
    } else if parsed.name.starts_with("navigation.") {
        crate::navigation::execute_editor_command(runtime, scene, &parsed)
    } else if matches!(
        parsed.name.as_str(),
        "script.compile_nodes" | "script.run" | "script.validate" | "script.list"
    ) {
        let assets = project.map(|p| p.path.join("assets"));
        let editor_view = Some(runtime.editor_view_mode());
        let mut context = crate::commands::script::ScriptCommandContext {
            scene,
            assets_root: assets.as_deref(),
            editor_view,
        };
        let output = crate::commands::script::execute(&parsed.name, &parsed, &mut context);
        if output.json.get("status").and_then(|value| value.as_str()) == Some("ok") {
            if let Some(mode) = output
                .json
                .get("editor_view")
                .and_then(|value| value.as_str())
                .and_then(EditorViewMode::from_slug)
            {
                runtime.set_editor_view_mode(mode);
            }
        }
        output
    } else {
        CommandOutput::error(
            "Console command",
            format!("Unknown command '{}'. Use /help.", parsed.name),
        )
    };

    runtime.game_viewport_mut().selected = selection.selected_nodes;
    if let Some(selected) = selection.selected_node {
        if runtime.game_viewport().selected.is_empty() {
            runtime.game_viewport_mut().selected.push(selected);
        }
    }
    if output.changed || !matches!(output.level, CommandLevel::Error) {
        if parsed.name != "game.describe_scene" {
            runtime.request_canvas_frame();
        } else {
            runtime.request_ui_frame();
        }
    }
    output
}
