//! Boolean, UV and normal mutations on authored editable meshes.
use super::*;

pub(super) fn execute(
    action: &str,
    id: SceneNodeId,
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> Result<CommandOutput, String> {
    let node = ctx.scene.get(id).ok_or("mesh.target_missing")?;
    if node.locked {
        return Err("mesh.target_locked".into());
    }
    let mut mesh = node.editable_mesh.clone().ok_or("mesh.editable_required")?;
    match action {
        "boolean" => {
            let cutter_raw = text_argument(command, "cutter")
                .ok_or_else(|| "boolean requires cutter=<entity>.".to_string())?;
            let cutter_id = resolve_text_target(&cutter_raw, ctx.scene)
                .ok_or_else(|| format!("Boolean cutter '{cutter_raw}' not found."))?;
            if cutter_id == id {
                return Err("Boolean cutter must be a different entity.".into());
            }
            let cutter_node = ctx
                .scene
                .get(cutter_id)
                .ok_or("Boolean cutter is not a live node.")?;
            let cutter = if let Some(mesh) = cutter_node.editable_mesh.clone() {
                mesh
            } else if cutter_node.mesh_asset.is_some() {
                super::imported::copy(cutter_node)?
            } else {
                raf_render::editable::EditableMesh::from_primitive(cutter_node.primitive)
                    .to_scene_data()
            };
            let op = raf_core::scene::editable::boolean::BooleanOp::parse(
                &text_argument(command, "op").unwrap_or_else(|| "difference".into()),
            )?;
            let target_world = ctx.scene.world_matrix(id);
            let cutter_world = ctx.scene.world_matrix(cutter_id);
            let cutter_to_target = target_world.inverse() * cutter_world;
            mesh = raf_core::scene::editable::boolean::apply_boolean(
                &mesh,
                &cutter,
                cutter_to_target,
                op,
            )?;
            mesh.project_uvs()?;
        }
        "uv" => {
            let uvs: Vec<[f32; 2]> = json_argument(command, "uvs")?
                .ok_or_else(|| "uv requires uvs=[[u,v], ...].".to_string())?;
            mesh.set_uvs(uvs)?;
        }
        "normal" => {
            let normals: Vec<[f32; 3]> = json_argument(command, "normals")?
                .ok_or_else(|| "normal requires normals=[[x,y,z], ...].".to_string())?;
            mesh.set_normals(normals)?;
        }
        "project_uv" => mesh.project_uvs()?,
        other => return Err(format!("Unknown solid mesh action '{other}'.")),
    }
    mesh.touch();
    mesh.validate()
        .map_err(|error| format!("Mesh is invalid: {error}"))?;
    if let Some(node) = ctx.scene.get_mut(id) {
        node.editable_mesh = Some(mesh);
    }
    select_ids(ctx, vec![id]);
    let node = ctx.scene.get(id).expect("live mesh node");
    Ok(CommandOutput::changed(
        format!("Mesh {action}"),
        vec![format!("id: {}", id.0)],
        mesh_json(id, node, ctx.scene, false),
    ))
}
