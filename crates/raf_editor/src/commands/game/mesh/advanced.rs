//! Geometry and material mutations stage a complete payload before history applies it.
use super::*;
pub(super) fn execute(
    action: &str,
    id: raf_core::scene::SceneNodeId,
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> Result<CommandOutput, String> {
    let node = ctx.scene.get(id).ok_or("mesh.target_missing")?;
    if node.locked {
        return Err("mesh.target_locked".into());
    }
    let mut mesh = node.editable_mesh.clone().ok_or("mesh.editable_required")?;
    let explicit = json_argument::<Vec<u32>>(command, "faces")?;
    let selector = json_argument(command, "selector")?;
    if explicit.is_some() && selector.is_some() {
        return Err("mesh.selection_conflict".into());
    }
    let (explicit_selection, has_selector) = (explicit.is_some(), selector.is_some());
    let faces = match selector {
        Some(selector) => mesh.select_faces(&selector)?,
        None => explicit.unwrap_or_default(),
    };
    if (explicit_selection || has_selector) && faces.is_empty() {
        return Err("mesh.materials.invalid_selection".into());
    }
    match action {
        "bevel" => {
            let options = if let Some(value) = json_argument(command, "bevel")? {
                value
            } else {
                let mut value = raf_core::scene::editable::bevel::BevelOptions::default();
                if let Some(raw) = command.arg("width") {
                    value.width = raw.parse().map_err(|_| "mesh.bevel.invalid_options")?;
                }
                if let Some(raw) = command.arg("segments") {
                    value.segments = raw.parse().map_err(|_| "mesh.bevel.invalid_options")?;
                }
                value
            };
            mesh.bevel(&options, &faces)?;
        }
        "material" => {
            if command.structured_arg("material").is_none() && command.arg("material").is_none() {
                return Err("mesh.materials.material_required".into());
            }
            let mut material = if command
                .structured_arg("material")
                .is_some_and(serde_json::Value::is_null)
                || command.arg("material") == Some("null")
            {
                None
            } else {
                json_argument::<raf_core::scene::MaterialRef>(command, "material")?
            };
            if let Some(reference) = &mut material {
                if reference.path.is_some() {
                    let root = super::super::world::active_project_root()
                        .ok_or("mesh.project_required")?;
                    let resolved =
                        raf_assets::material_document::upgrade_material_ref(&root, reference);
                    if let Some(error) = resolved.diagnostic {
                        return Err(error);
                    }
                }
            }
            mesh.assign_face_material(&required_faces(command, &faces)?, material)?;
        }
        _ => return Err("mesh.action_invalid".into()),
    }
    mesh.validate()?;
    ctx.scene
        .get_mut(id)
        .ok_or("mesh.target_missing")?
        .editable_mesh = Some(mesh);
    select_ids(ctx, vec![id]);
    let node = ctx.scene.get(id).ok_or("mesh.target_missing")?;
    let title = if action == "bevel" {
        "commands.mesh_bevel.done"
    } else {
        "commands.mesh_material.done"
    };
    Ok(CommandOutput::changed(
        title,
        Vec::new(),
        mesh_json(id, node, ctx.scene, false),
    ))
}
