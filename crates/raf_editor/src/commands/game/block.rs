//! Material-bound primitive block creation.

use raf_core::scene::{MaterialRef, Primitive};

use super::material::{load_material_for_node, material_string_arg};
use super::query::select_ids;
use super::*;

fn block_primitive(command: &ParsedCommand) -> Result<Primitive, String> {
    let raw = material_string_arg(command, &["primitive"]).unwrap_or_else(|| "cube".to_string());
    let trimmed = raw.trim();
    let primitive = Primitive::from_slug(trimmed).ok_or_else(|| {
        format!(
            "Unsupported block primitive '{trimmed}'; use cube, plane, sphere, capsule or cylinder."
        )
    })?;
    if !matches!(
        primitive,
        Primitive::Cube
            | Primitive::Plane
            | Primitive::Sphere
            | Primitive::Capsule
            | Primitive::Cylinder
    ) {
        return Err(format!(
            "Unsupported block primitive '{trimmed}'; use cube, plane, sphere, capsule or cylinder."
        ));
    }
    Ok(primitive)
}

/// Create one primitive entity and assign an existing project .rafmat material.
///
/// The material document is loaded and validated before the scene is touched,
/// so a missing or invalid .rafmat leaves the scene unchanged. The entity is
/// created through the existing game.add entity pipeline and selected at the
/// end. No project files are written, so gateway preview/dry-run can execute
/// the same handler on a disposable scene.
pub(super) fn create_block(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
    _preview: bool,
) -> CommandOutput {
    let primitive = match block_primitive(command) {
        Ok(primitive) => primitive,
        Err(error) => return CommandOutput::error("material.create_block", error),
    };
    let reference = match material_string_arg(command, &["material", "reference"])
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    {
        Some(reference) => reference,
        None => {
            return CommandOutput::error(
                "material.create_block",
                "material=<project-relative .rafmat> is required; inline materials are not accepted by this command.",
            )
        }
    };
    let root = match super::world::active_project_root() {
        Some(root) => root,
        None => {
            return CommandOutput::error(
                "material.create_block",
                "material.create_block requires an active project so .rafmat documents stay project-relative.",
            )
        }
    };
    let (path, asset) = match load_material_for_node(&root, &reference) {
        Ok(result) => result,
        Err(error) => return CommandOutput::error("material.create_block", error),
    };

    // Reuse game.add for primitive instantiation and transform parsing while
    // keeping the material argument out of its component parser; the .rafmat
    // document is attached explicitly below.
    let mut add_command = command.clone();
    add_command.args.remove("material");
    add_command.args.remove("reference");
    add_command.args.insert(
        "primitive".to_string(),
        primitive.descriptor().slug.to_string(),
    );
    if let Some(Value::Object(object)) = add_command.structured_args.as_mut() {
        object.remove("material");
        object.remove("reference");
        object.insert(
            "primitive".to_string(),
            Value::String(primitive.descriptor().slug.to_string()),
        );
    }
    let created = super::entity::add_entity(&add_command, ctx);
    if matches!(created.level, crate::commands::output::CommandLevel::Error) {
        let message = created
            .lines
            .first()
            .cloned()
            .unwrap_or_else(|| created.title.clone());
        return CommandOutput::error("material.create_block", message);
    }
    let Some(id) = ctx.selection.selected_node else {
        return CommandOutput::error(
            "material.create_block",
            "The primitive entity was created but not selected; inspect the scene before retrying.",
        );
    };
    if let Some(node) = ctx.scene.get_mut(id) {
        node.material = Some(MaterialRef {
            path: Some(path.clone()),
            asset: asset.clone(),
        });
    }
    select_ids(ctx, vec![id]);
    let node = ctx.scene.get(id).expect("created block exists");
    CommandOutput::changed(
        format!("Created material block {}", node.name),
        vec![
            format!("uuid: {}", node.uuid),
            format!("primitive: {}", node.primitive.label()),
            format!("material: {path}"),
            format!(
                "position: [{:.3}, {:.3}, {:.3}]",
                node.position.x, node.position.y, node.position.z
            ),
        ],
        serde_json::json!({
            "ok": true,
            "root_ids": [id.0],
            "uuid": node.uuid.to_string(),
            "material": {
                "path": path,
                "asset": asset,
            },
        }),
    )
}
