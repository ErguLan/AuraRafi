use super::*;

pub(super) fn handle_command(
    command: &String,
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    console_outputs: &mut Vec<CommandOutput>,
    saved_document: &mut bool,
) -> bool {
    if command == crate::application_menu::command::EDIT_UNDO {
        runtime.undo_prefer_terrain(scene);
        return true;
    }
    if command == crate::application_menu::command::EDIT_REDO {
        runtime.redo_prefer_terrain(scene);
        return true;
    }
    if command == crate::application_menu::command::EDIT_DUPLICATE {
        runtime.duplicate_selected(scene);
        return true;
    }
    if command == crate::application_menu::command::EDIT_COPY {
        runtime.copy_selected();
        return true;
    }
    if command == crate::application_menu::command::EDIT_PASTE {
        runtime.paste_selected(scene);
        return true;
    }
    if command == crate::application_menu::command::EDIT_DELETE {
        runtime.delete_selected(scene);
        return true;
    }
    if command == crate::application_menu::command::EDIT_SELECT_ALL {
        runtime.select_all(scene);
        return true;
    }
    if command == crate::application_menu::command::PROJECT_SAVE {
        if let Some(project) = project {
            if let Err(error) = save_project_document(project, scene, runtime.node_graph()) {
                tracing::warn!(%error, "native project save failed");
            } else {
                *saved_document = true;
            }
        }
        return true;
    }
    if command == crate::application_menu::command::VIEW_GRID {
        let viewport = runtime.game_viewport_mut();
        viewport.grid_visible = !viewport.grid_visible;
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("hierarchy.duplicate:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            runtime.select_node(scene, SceneNodeId(id));
            runtime.duplicate_selected(scene);
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("authoring.asset:") {
        if let (Ok(args), Some(project)) = (serde_json::from_str::<serde_json::Value>(raw), project)
        {
            let path = args["path"].as_str().unwrap_or("");
            let parent = args["parent"].as_u64().map(|id| SceneNodeId(id as usize));
            match crate::authoring_placement::AssetPlacement::prepare(
                path,
                &project.path,
                parent,
                args["drag"].as_bool().unwrap_or(false),
            ) {
                Ok(placement) => {
                    runtime.game_viewport_mut().placement = Some(placement);
                    runtime.request_canvas_frame();
                }
                Err(key) => console_outputs.push(CommandOutput::error(
                    raf_core::i18n::t("assets.insert", runtime.ui_language),
                    raf_core::i18n::t(&key, runtime.ui_language),
                )),
            }
        }
        return true;
    }
    false
}
