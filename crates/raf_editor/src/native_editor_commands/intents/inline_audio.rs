use super::*;

pub(super) fn handle_inline_audio_new(
    row: &str,
    _command: &String,
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    console_outputs: &mut Vec<CommandOutput>,
) {
    let row = row.trim().to_string();
    let lower = row.to_ascii_lowercase();
    let valid_clip = !row.is_empty()
        && row.len() <= 256
        && !row.starts_with('/')
        && !row
            .split(['/', '\\'])
            .any(|part| part == ".." || part.is_empty())
        && [".wav", ".mp3", ".ogg", ".flac"]
            .iter()
            .any(|extension| lower.ends_with(extension));
    if !valid_clip {
        console_outputs.push(CommandOutput::error(
            "Audio",
            "invalid audio clip reference",
        ));
        return;
    }
    let before = scene.clone();
    let create = apply_console_command(
        runtime,
        scene,
        project,
        &format!(
            "/game.add {}",
            serde_json::json!({
                "primitive": "empty",
                "name": "Audio Source",
            })
        ),
    );
    if create.level == CommandLevel::Error {
        console_outputs.push(create);
        return;
    }
    let Some(new_id) = runtime.game_viewport().selected.first().copied() else {
        *scene = before;
        console_outputs.push(CommandOutput::error(
            "Audio",
            "new audio entity was not selected",
        ));
        return;
    };
    let Some(uuid) = scene.get(new_id).map(|node| node.uuid) else {
        *scene = before;
        console_outputs.push(CommandOutput::error("Audio", "new audio entity is missing"));
        return;
    };
    let attach = apply_console_command(
        runtime,
        scene,
        project,
        &format!(
            "/game.audio {}",
            serde_json::json!({
                "action": "attach",
                "target": uuid.to_string(),
                "clip": row,
            })
        ),
    );
    if attach.level == CommandLevel::Error {
        *scene = before;
        runtime.game_viewport_mut().selected.clear();
        console_outputs.push(attach);
        return;
    }
    if attach.changed || create.changed {
        runtime.record_scene_change(before, scene);
    }
    console_outputs.push(create);
    console_outputs.push(attach);
    return;
}
