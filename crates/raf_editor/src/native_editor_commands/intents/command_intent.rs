use super::*;

pub(super) fn apply_command_intent(
    command: String,
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    mesh_locked: bool,
    console_outputs: &mut Vec<CommandOutput>,
    saved_document: &mut bool,
) {
    if mesh_locked && mesh_locks_out_command(&command) {
        return;
    }
    if let Some(row) = command.strip_prefix("inline-palette.audio-new:") {
        inline_audio::handle_inline_audio_new(
            row,
            &command,
            runtime,
            scene,
            project,
            console_outputs,
        );
        return;
    }
    if let Some(raw) = command.strip_prefix("inline-palette.face-image:") {
        inline_face_image::handle_inline_face_image(
            raw,
            &command,
            runtime,
            scene,
            project,
            console_outputs,
        );
        return;
    }
    if command.starts_with("navigation.") {
        let parsed = crate::commands::parser::ParsedCommand {
            raw: format!("/{command}"),
            name: command.clone(),
            args: std::collections::BTreeMap::new(),
            positional: Vec::new(),
            structured_args: None,
        };
        console_outputs.push(crate::navigation::execute_editor_command(
            runtime, scene, &parsed,
        ));
        return;
    }
    if crate::native_billboard_ui::handle_command(
        runtime,
        scene,
        project,
        command.as_str(),
        console_outputs,
    ) {
        return;
    }
    if let Some(raw) = command.strip_prefix("inspector.attach-particle:") {
        let Some((raw_id, asset)) = raw.split_once(':') else {
            return;
        };
        let Ok(id) = raw_id.parse::<usize>() else {
            return;
        };
        let asset = asset.trim();
        let valid = !asset.is_empty()
            && asset.len() <= 256
            && asset.ends_with(".rafparticle")
            && !asset.starts_with('/')
            && !asset
                .split(['/', '\\'])
                .any(|part| part == ".." || part.is_empty());
        if !valid {
            console_outputs.push(CommandOutput::error(
                "Particles",
                "invalid particle asset path".to_string(),
            ));
            return;
        }
        if runtime.attach_particle_system(scene, SceneNodeId(id), asset) {
            console_outputs.push(CommandOutput::changed(
                "Particle System",
                vec![format!("{asset} -> {id}")],
                serde_json::json!({"entity": id, "asset": asset}),
            ));
        } else {
            console_outputs.push(CommandOutput::error(
                "Particle System",
                "target entity not found".to_string(),
            ));
        }
        return;
    }
    if let Some(raw) = command.strip_prefix("inspector.particle.") {
        let Some((action, raw_id)) = raw.rsplit_once(':') else {
            return;
        };
        let Ok(id) = raw_id.parse::<usize>() else {
            return;
        };
        let id = SceneNodeId(id);
        let (verb, slug) = action
            .split_once(':')
            .map_or((action, None), |(verb, slug)| (verb, Some(slug)));
        runtime.mutate_scene(scene, |scene| {
            let Some(node) = scene.get_mut(id) else {
                return;
            };
            let Some(component) = node.particle_system.as_mut() else {
                return;
            };
            match verb {
                "play" => component.playback = raf_core::scene::ParticlePlayback::Playing,
                "pause" => component.playback = raf_core::scene::ParticlePlayback::Paused,
                "freeze" => component.playback = raf_core::scene::ParticlePlayback::Frozen,
                "stop" => component.playback = raf_core::scene::ParticlePlayback::Stopped,
                "quality" => {
                    component.quality = match slug {
                        Some("potato") => raf_core::scene::ParticleQuality::Potato,
                        Some("low") => raf_core::scene::ParticleQuality::Low,
                        Some("medium") => raf_core::scene::ParticleQuality::Medium,
                        Some("high") => raf_core::scene::ParticleQuality::High,
                        Some("epic") => raf_core::scene::ParticleQuality::Epic,
                        _ => return,
                    }
                }
                _ => {}
            }
        });
        return;
    }
    if command_hierarchy::handle_command(&command, runtime, scene, project, console_outputs) {
        return;
    }
    if command_inspector_properties::handle_command(
        &command,
        runtime,
        scene,
        project,
        console_outputs,
    ) {
        return;
    }
    if command_inspector_controls::handle_command(
        &command,
        runtime,
        scene,
        project,
        console_outputs,
    ) {
        return;
    }
    if command_editor_actions::handle_command(
        &command,
        runtime,
        scene,
        project,
        console_outputs,
        saved_document,
    ) {
        return;
    }
    if command_assets::handle_command(&command, runtime, scene, project, console_outputs) {
        return;
    }
    if command_nodes::handle_command(&command, runtime, scene, project, console_outputs) {
        return;
    }
    tracing::debug!(command = %command, "native workbench command queued");
}
