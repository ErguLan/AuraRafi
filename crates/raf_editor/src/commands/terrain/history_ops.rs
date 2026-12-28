use super::*;

pub(super) fn run_terrain_undo(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    forward: bool,
) -> Result<CommandOutput, String> {
    let reference = command
        .arg("path")
        .or_else(|| command.arg("asset"))
        .or_else(|| command.arg("terrain"))
        .map(str::to_string);
    let asset_path = if let Some(reference) = reference {
        let root = open_project(project_root)?;
        let (_, path) = resolve_terrain_reference(root, &reference)?;
        Some(path)
    } else {
        None
    };
    let token = command
        .arg("token")
        .or_else(|| command.arg("undo_token"))
        .and_then(|value| Uuid::parse_str(value.trim()).ok());
    // Persist any open interactive stroke first so this undo addresses the
    // whole stroke as one record instead of missing its in-memory heights.
    let pending = stroke::commit_all();
    for commit in pending.commits {
        let (_, error) = stroke::write_commit(&commit);
        if let Some(error) = error {
            return Err(error);
        }
    }
    if let Some(error) = pending.errors.into_iter().next() {
        return Err(error);
    }
    let outcome = if forward {
        history::redo(token, asset_path.as_deref())
    } else {
        history::undo(token, asset_path.as_deref())
    }
    .map_err(|error| {
        format!(
            "Terrain {} failed: {error}",
            if forward { "redo" } else { "undo" }
        )
    })?;
    // Undo/redo rewrote pages outside the interactive cache.
    if let Some(path) = asset_path.as_deref() {
        stroke::forget_pages(path);
    }
    let mut restored_scene = false;
    if let Some(snapshot) = outcome.scene.clone() {
        if let Some(scene) = scene.as_deref_mut() {
            *scene = snapshot;
            restored_scene = true;
        }
    }
    let data = json!({
        "ok": true,
        "redo": forward,
        "token": outcome.token.to_string(),
        "label": outcome.label,
        "restored_pages": outcome.restored_pages,
        "removed_pages": outcome.removed_pages,
        "restored_manifest": outcome.restored_manifest,
        "restored_scene": restored_scene,
        "scene_changed": restored_scene,
    });
    Ok(CommandOutput::changed(
        command.name.clone(),
        vec![format!(
            "{} terrain '{}': {} page(s) restored, {} removed{}",
            if forward { "Redid" } else { "Undid" },
            outcome.label,
            outcome.restored_pages,
            outcome.removed_pages,
            if restored_scene {
                ", scene restored"
            } else {
                ""
            }
        )],
        data,
    ))
}
