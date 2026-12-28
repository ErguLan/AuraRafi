use super::*;

pub(super) fn handle_command(
    command: &String,
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    console_outputs: &mut Vec<CommandOutput>,
) -> bool {
    if let Some(path) = command.strip_prefix("assets.apply-texture:") {
        let selected = runtime.game_viewport().selected.clone();
        runtime.mutate_scene(scene, |scene| {
            for id in &selected {
                if let Some(node) = scene.get_mut(*id) {
                    if !node.locked
                        && !node.is_folder
                        && node.primitive != raf_core::scene::Primitive::Empty
                    {
                        node.base_color_texture = Some(path.to_string());
                    }
                }
            }
        });
        return true;
    }
    if let Some(slug) = command.strip_prefix("assets.create-primitive:") {
        if let Some(primitive) = parse_primitive_slug(slug) {
            runtime.create_primitive(scene, primitive);
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("assets.create-script:") {
        let mut parts = raw.splitn(2, ':');
        let language = parts.next().unwrap_or("rhai");
        let name = sanitize_asset_name(parts.next().unwrap_or("new_script"));
        if let Some(project) = project {
            if let Err(error) = create_asset_script(&project.path, language, &name) {
                tracing::warn!(%error, "native asset script creation failed");
                console_outputs.push(CommandOutput::error("Create script", error));
            }
        }
        return true;
    }
    if command == "assets.create-material" {
        if let Some(project) = project {
            let document = raf_assets::material_document::MaterialDocument::default();
            if let Err(error) = raf_assets::material_document::create_material_document(
                &project.path,
                "materials/material.rafmat",
                &document,
            ) {
                tracing::warn!(%error, "native material asset creation failed");
                console_outputs.push(CommandOutput::error(
                    raf_core::i18n::t("assets.create_material", runtime.ui_language),
                    error,
                ));
            }
        }
        return true;
    }
    if command == "assets.create-sprite" {
        runtime.mutate_scene(scene, |scene| {
            let id = scene.add_root_with_primitive("Sprite", raf_core::scene::Primitive::Sphere2D);
            if let Some(node) = scene.get_mut(id) {
                let mut reference = node.material.clone().unwrap_or_default();
                reference.asset.name = "Sprite".to_string();
                reference.asset.billboard_mode = raf_core::scene::MaterialBillboardMode::CameraYaw;
                if reference.asset.validate().is_ok() {
                    node.material = Some(reference);
                }
                node.position.y = 0.85;
            }
        });
        return true;
    }
    if let Some(raw) = command.strip_prefix("assets.create-billboard:") {
        let (raw_name, texture) = raw
            .rsplit_once(':')
            .map(|(name, texture)| (name, Some(texture)))
            .unwrap_or((raw, None));
        let name = sanitize_asset_name(raw_name);
        let texture = texture.filter(|value| !value.trim().is_empty());
        if let Some(project) = project {
            match crate::billboard_assets::create_billboard_asset(&project.path, &name, texture) {
                Ok(row) => console_outputs.push(CommandOutput::changed(
                    raf_core::i18n::t("assets.create_billboard", runtime.ui_language),
                    vec![row],
                    serde_json::json!({"ok": true}),
                )),
                Err(error) => {
                    tracing::warn!(%error, "native billboard asset creation failed");
                    console_outputs.push(CommandOutput::error(
                        raf_core::i18n::t("assets.create_billboard", runtime.ui_language),
                        error,
                    ));
                }
            }
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("assets.create-particle:") {
        let mut parts = raw.splitn(2, ':');
        let template = parts.next().unwrap_or("blank");
        let name = sanitize_asset_name(parts.next().unwrap_or("new_particle"));
        if let Some(project) = project {
            if let Err(error) =
                crate::particle_assets::create_particle_asset(&project.path, template, &name)
            {
                tracing::warn!(%error, "native particle asset creation failed");
                console_outputs.push(CommandOutput::error("Create particle asset", error));
            }
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("assets.create-file:") {
        if let Some(project) = project {
            let name = sanitize_asset_name(raw);
            let path = project.path.join("assets").join(format!("{name}.txt"));
            if let Err(error) = std::fs::create_dir_all(project.path.join("assets"))
                .and_then(|_| std::fs::write(&path, ""))
            {
                tracing::warn!(%error, path = %path.display(), "native asset file creation failed");
                console_outputs.push(CommandOutput::error("Create file", error.to_string()));
            }
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("assets.rename:") {
        let (row, new_name) = match raw.split_once(':') {
            Some((row, new_name)) => (row, new_name),
            None => (raw, ""),
        };
        if let Some(project) = project {
            let result = if animation_asset_in_use(scene, row) {
                Err(raf_core::i18n::t(
                    "animation.asset_in_use",
                    runtime.ui_language,
                ))
            } else if raf_assets::animation_asset::is_animation_asset(row)
                && !raf_assets::animation_asset::is_animation_asset(new_name)
            {
                Err(raf_core::i18n::t(
                    "animation.keep_extension",
                    runtime.ui_language,
                ))
            } else {
                rename_asset_file(&project.path, row, new_name)
            };
            if let Err(error) = result {
                tracing::warn!(%error, row, "native asset rename failed");
                console_outputs.push(CommandOutput::error("Rename asset", error));
            }
        }
        return true;
    }
    if let Some(row) = command.strip_prefix("assets.duplicate:") {
        if let Some(project) = project {
            if let Err(error) = duplicate_asset_file(&project.path, row) {
                tracing::warn!(%error, row, "native asset duplication failed");
                console_outputs.push(CommandOutput::error("Duplicate asset", error));
            }
        }
        return true;
    }
    if let Some(row) = command.strip_prefix("assets.delete:") {
        if let Some(project) = project {
            let result = if animation_asset_in_use(scene, row) {
                Err(raf_core::i18n::t(
                    "animation.asset_in_use",
                    runtime.ui_language,
                ))
            } else {
                delete_asset_file(&project.path, row)
            };
            if let Err(error) = result {
                tracing::warn!(%error, row, "native asset deletion failed");
                console_outputs.push(CommandOutput::error("Delete asset", error));
            }
        }
        return true;
    }
    if let Some(row) = command.strip_prefix("assets.reveal:") {
        if let Some(path) = project.and_then(|project| asset_absolute_path_of(&project.path, row)) {
            if !crate::script_support::open_path_in_file_manager(&path) {
                console_outputs.push(CommandOutput::error(
                    "Show in file manager",
                    "the system file manager could not be opened".to_string(),
                ));
            }
        }
        return true;
    }
    if let Some(row) = command.strip_prefix("assets.open.manager:") {
        if let Some(path) = project.and_then(|project| asset_absolute_path_of(&project.path, row)) {
            if !crate::script_support::open_path_in_file_manager(&path) {
                console_outputs.push(CommandOutput::error(
                    "Show in file manager",
                    "the system file manager could not be opened".to_string(),
                ));
            }
        }
        return true;
    }
    if let Some(row) = command.strip_prefix("assets.open.with:") {
        if let Some(path) = project.and_then(|project| asset_absolute_path_of(&project.path, row)) {
            if !crate::script_support::open_with_system_dialog(&path) {
                console_outputs.push(CommandOutput::error(
                    "Open with",
                    "no system application chooser is available".to_string(),
                ));
            }
        }
        return true;
    }
    if let Some(row) = command.strip_prefix("assets.open.editor:") {
        match project.and_then(|project| asset_absolute_path_of(&project.path, row)) {
            Some(path) if crate::script_support::open_script_in_external_editor(&path) => {}
            _ => console_outputs.push(CommandOutput::error(
                "Open in editor",
                "no external editor could be launched for this asset".to_string(),
            )),
        }
        return true;
    }
    if let Some(row) = command.strip_prefix("assets.open.yoll:") {
        let path = project.and_then(|project| asset_absolute_path_of(&project.path, row));
        if !crate::script_support::open_in_yoll_ide(path.as_deref()) {
            console_outputs.push(CommandOutput::error(
                "Open in Yoll IDE",
                "Yoll IDE is not installed; its documentation was opened instead".to_string(),
            ));
        }
        return true;
    }
    false
}
