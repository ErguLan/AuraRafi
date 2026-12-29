use super::*;

pub(super) fn handle_command(
    command: &String,
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    console_outputs: &mut Vec<CommandOutput>,
) -> bool {
    if let Some(target) =
        crate::panels::viewport_compass::ViewportCompassTarget::from_command(&command)
    {
        runtime.game_viewport_mut().snap_compass_target(target);
        runtime.request_canvas_frame();
        return true;
    }
    if command == "animations.redraw" {
        runtime.request_canvas_frame();
        return true;
    }
    if let Some(raw) = command.strip_prefix("animations.place-rig:") {
        let result = (|| -> Result<_, String> {
            let data: serde_json::Value =
                serde_json::from_str(raw).map_err(|error| error.to_string())?;
            let project = project.ok_or("A project is required to place a skeletal model")?;
            let asset = data["asset"].as_str().ok_or("Missing model asset")?;
            let parent = data["parent"].as_u64().map(|id| SceneNodeId(id as usize));
            let before = scene.clone();
            let (id, _) = crate::commands::game::mesh_asset::place_rig(
                scene,
                &project.path,
                asset,
                parent,
                None,
            )?;
            runtime.record_scene_change(before, scene);
            runtime.select_node(scene, id);
            Ok(())
        })();
        if let Err(error) = result {
            console_outputs.push(CommandOutput::error(
                raf_core::i18n::t("animation.import_rig", runtime.ui_language),
                error,
            ));
        }
        return true;
    }
    if let Some(data) = command.strip_prefix("animations.bind:") {
        if let Err(error) = bind_animation_asset(runtime, scene, project, data) {
            console_outputs.push(CommandOutput::error(
                raf_core::i18n::t("animation.tab", runtime.ui_language),
                error,
            ));
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("hierarchy.reorder:") {
        let parts = raw.split(':').collect::<Vec<_>>();
        if parts.len() == 3 {
            let ids = parts[0]
                .split(',')
                .filter_map(|id| id.parse::<usize>().ok().map(SceneNodeId))
                .collect::<Vec<_>>();
            let parent = parts[1].parse::<usize>().ok().map(SceneNodeId);
            let before_id = parts[2].parse::<usize>().ok().map(SceneNodeId);
            let before = scene.clone();
            if scene.reparent_nodes_before(&ids, parent, before_id) {
                runtime.record_scene_change(before, scene);
                runtime.request_document_frame();
            }
        }
        return true;
    }
    if let Some(raw_resize) = command.strip_prefix("layout.resize.") {
        if let Some((side, raw_value)) = raw_resize.split_once(':') {
            if let Ok(value) = raw_value.parse::<f32>() {
                match side {
                    "left" => runtime.resize_left_panel(value),
                    "right" => runtime.resize_right_panel(value),
                    "bottom" => runtime.resize_bottom_dock(value),
                    _ => {}
                }
            }
        }
        return true;
    }
    if let Some(value) = command.strip_prefix("viewport.lighting-neutral:") {
        runtime.game_viewport_mut().lighting_preview_neutral = value == "true";
        runtime.request_canvas_frame();
        return true;
    }
    if let Some(raw_command) = command.strip_prefix("console.submit:") {
        let before = scene.clone();
        let output = apply_console_command(runtime, scene, project, raw_command);
        let console_name = raw_command
            .trim_start_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or_default();
        if output.changed
            && (console_name.starts_with("game.")
                || console_name.starts_with("billboard.")
                || console_name.starts_with("inventory.")
                || console_name == "particles.attach")
        {
            runtime.record_scene_change(before, scene);
        }
        console_outputs.push(output);
        return true;
    }
    if command == "bottom.toggle-collapsed" {
        runtime.toggle_bottom_dock();
        return true;
    }
    if command == crate::application_menu::command::VIEW_HIERARCHY {
        runtime.toggle_left_panel();
        return true;
    }
    if command == crate::application_menu::command::VIEW_INSPECTOR {
        runtime.toggle_right_panel();
        return true;
    }
    if let Some(raw) = command.strip_prefix("hierarchy.select.range:") {
        let mut parts = raw.splitn(3, ':');
        let Some(anchor) = parts.next().and_then(|value| value.parse::<usize>().ok()) else {
            return true;
        };
        let Some(target) = parts.next().and_then(|value| value.parse::<usize>().ok()) else {
            return true;
        };
        let ordered = parts
            .next()
            .unwrap_or_default()
            .split(',')
            .filter_map(|value| value.parse::<usize>().ok())
            .map(SceneNodeId)
            .collect::<Vec<_>>();
        runtime.select_node_range(scene, &ordered, SceneNodeId(anchor), SceneNodeId(target));
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("hierarchy.select:") {
        let (raw_id, mode) = raw_id.split_once(':').unwrap_or((raw_id, "replace"));
        if let Ok(id) = raw_id.parse::<usize>() {
            runtime.select_node_with_modifier(scene, SceneNodeId(id), mode == "shift");
        }
        return true;
    }
    if command == "hierarchy.clear-selection" {
        runtime.game_viewport_mut().selected.clear();
        runtime.request_overlay_frame();
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("hierarchy.focus:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            runtime.select_node(scene, SceneNodeId(id));
            runtime.focus_selection(scene);
        }
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("hierarchy.delete:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            runtime.select_node(scene, SceneNodeId(id));
            runtime.delete_selected(scene);
        }
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("hierarchy.visibility:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            let id = SceneNodeId(id);
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(id) {
                    node.visible = !node.visible;
                }
            });
        }
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("hierarchy.lock:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            let id = SceneNodeId(id);
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(id) {
                    node.locked = !node.locked;
                }
            });
        }
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("hierarchy.copy:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            let id = SceneNodeId(id);
            runtime.copy_node(id);
            console_outputs.push(CommandOutput::info(
                raf_core::i18n::t("inline_palette.console.copied", runtime.ui_language),
                vec![format!("id: {}", id.0)],
                serde_json::json!({"ok": true, "action": "copy", "id": id.0}),
            ));
        }
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("hierarchy.paste:") {
        let parent = raw_id
            .parse::<usize>()
            .ok()
            .map(SceneNodeId)
            .filter(|id| scene.is_valid_node(*id));
        runtime.paste_into(scene, parent);
        console_outputs.push(CommandOutput::info(
            raf_core::i18n::t("inline_palette.console.pasted", runtime.ui_language),
            Vec::new(),
            serde_json::json!({"ok": true, "action": "paste"}),
        ));
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("hierarchy.select-children:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            runtime.select_children(scene, SceneNodeId(id));
        }
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("hierarchy.reparent-root:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            runtime.reparent_to_root(scene, SceneNodeId(id));
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("hierarchy.reparent:") {
        if let Some((raw_ids, raw_parent)) = raw.split_once(':') {
            let ids = raw_ids
                .split(',')
                .filter_map(|value| value.parse::<usize>().ok())
                .map(SceneNodeId)
                .collect::<Vec<_>>();
            if !ids.is_empty() {
                let parent = (raw_parent != "root")
                    .then(|| raw_parent.parse::<usize>().ok().map(SceneNodeId))
                    .flatten()
                    .filter(|id| scene.is_valid_node(*id));
                runtime.reparent_nodes(scene, &ids, parent);
            }
        }
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("hierarchy.ungroup:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            runtime.ungroup(scene, SceneNodeId(id));
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("hierarchy.create-primitive:root:") {
        if let Some(primitive) = parse_primitive_slug(raw) {
            runtime.create_primitive(scene, primitive);
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("hierarchy.create-primitive:") {
        if let Some((raw_id, raw_primitive)) = raw.split_once(':') {
            if let (Ok(id), Some(primitive)) =
                (raw_id.parse::<usize>(), parse_primitive_slug(raw_primitive))
            {
                runtime.create_primitive_under(scene, SceneNodeId(id), primitive);
            }
        }
        return true;
    }
    if let Some(parent) = command.strip_prefix("hierarchy.create-camera:") {
        let parent = if parent == "root" {
            Some("root".to_string())
        } else {
            parent
                .parse::<usize>()
                .ok()
                .and_then(|id| scene.get(SceneNodeId(id)))
                .map(|n| n.uuid.to_string())
        };
        if let Some(parent) = parent {
            let before = scene.clone();
            let output = apply_console_command(
                runtime,
                scene,
                project,
                &format!("/game.camera action=create parent={parent}"),
            );
            if output.changed {
                runtime.record_scene_change(before, scene);
            }
            console_outputs.push(output);
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("hierarchy.create-particle:") {
        let Some((row, parent)) = raw.rsplit_once(':') else {
            return true;
        };
        let valid = !row.is_empty()
            && row.len() <= 256
            && row.ends_with(".rafparticle")
            && !row.starts_with('/')
            && !row.split('/').any(|part| part == ".." || part.is_empty());
        if !valid {
            console_outputs.push(CommandOutput::error(
                "Particle system",
                "invalid particle asset path".to_string(),
            ));
            return true;
        }
        if parent == "root" {
            runtime.create_particle_system(scene, row);
        } else if let Ok(id) = parent.parse::<usize>() {
            runtime.create_particle_system_under(scene, SceneNodeId(id), row);
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("hierarchy.create-light:") {
        let (raw_parent, kind) = raw
            .split_once(':')
            .map(|(parent, kind)| (parent, kind))
            .unwrap_or(("root", raw));
        let parent = if raw_parent == "root" {
            None
        } else {
            raw_parent
                .parse::<usize>()
                .ok()
                .filter(|id| scene.get(SceneNodeId(*id)).is_some())
                .map(SceneNodeId)
        };
        let before = scene.clone();
        let name = if kind == "spot" {
            "Spot Light"
        } else {
            "Point Light"
        };
        let id = parent
            .map(|parent| scene.add_child(parent, name))
            .unwrap_or_else(|| scene.add_root(name));
        if let Some(node) = scene.get_mut(id) {
            let mut light = raf_core::scene::SceneLight::default();
            light.kind = if kind == "spot" {
                raf_core::scene::LightKind::Spot
            } else {
                raf_core::scene::LightKind::Point
            };
            light.color = [255, 226, 170];
            node.light = Some(light);
            node.position.y = 2.0;
            node.source_asset = Some(format!("builtin://light/{kind}"));
            node.color = raf_core::scene::NodeColor::rgb(255, 226, 170);
        }
        runtime.select_node(scene, id);
        runtime.record_scene_change(before, scene);
        console_outputs.push(CommandOutput::changed(
            raf_core::i18n::t("app.light_component", runtime.ui_language),
            vec![format!("created: {name}")],
            serde_json::json!({"id": id.0, "kind": kind}),
        ));
        return true;
    }
    if command == "hierarchy.create-entity:root" {
        runtime.create_entity(scene);
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("hierarchy.create-entity:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            runtime.create_entity_under(scene, SceneNodeId(id));
        }
        return true;
    }
    if command == "hierarchy.create-folder:root" {
        runtime.create_folder(scene);
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("hierarchy.create-folder:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            runtime.create_folder_under(scene, SceneNodeId(id));
        }
        return true;
    }
    false
}
