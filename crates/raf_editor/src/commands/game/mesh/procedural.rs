//! Shared recipe and asset-export adapters. The gateway owns scene history.
use super::*;
use raf_core::scene::editable::procedural::MeshRecipe;

#[cfg(test)]
mod tests;

pub(super) fn generate(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> Result<CommandOutput, String> {
    let recipe: MeshRecipe =
        json_argument(command, "recipe")?.ok_or("Recipe generation requires recipe={type,...}.")?;
    recipe.generate()?;
    let target = text_argument(command, "target");
    if let Some(target) = target.as_deref() {
        let id = if target == "selected" {
            ctx.selection.selected_node
        } else {
            resolve_text_target(target, ctx.scene)
        }
        .ok_or("Recipe target not found.")?;
        if ctx.scene.get(id).is_some_and(|n| n.locked) {
            return Err("Recipe target is locked.".into());
        }
    }
    let mut params = command.structured_args.clone().unwrap_or_else(|| json!({}));
    if !params.is_object() {
        return Err("Recipe arguments must be an object.".into());
    }
    for (key, value) in &command.args {
        if params.get(key).is_none() {
            params[key] = serde_json::from_str(value).unwrap_or_else(|_| json!(value));
        }
    }
    params["mesh_recipe"] = serde_json::to_value(&recipe).map_err(|e| e.to_string())?;
    params["primitive"] = json!("empty");
    if target.is_none() && text_argument(command, "name").is_none() {
        return Err("A new recipe mesh requires a descriptive name; use target to replace an existing editable entity.".into());
    }
    let command = super::super::query::parsed_command_from_params(
        if target.is_some() {
            "game.update"
        } else {
            "game.add"
        },
        params,
    );
    let mut output = if target.is_some() {
        super::super::entity::update_entity(&command, ctx)
    } else {
        super::super::entity::add_entity(&command, ctx)
    };
    if output.changed {
        output.json["modeling"] = json!({"source":"procedural","recipe":recipe,"quality":"authored_mesh","visual_status":"unverified"});
    }
    Ok(output)
}

pub(super) fn export(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> Result<CommandOutput, String> {
    let raw = text_argument(command, "target").unwrap_or_else(|| "selected".into());
    let id = if raw == "selected" {
        ctx.selection.selected_node
    } else {
        resolve_text_target(&raw, ctx.scene)
    }
    .ok_or("Export target not found.")?;
    let node = ctx.scene.get(id).ok_or("Export target no longer exists.")?;
    let mesh = node
        .editable_mesh
        .as_ref()
        .ok_or("Export requires an editable mesh; enter or generate it first.")?;
    let root =
        super::super::world::active_project_root().ok_or("Export requires an active project.")?;
    let path = text_argument(command, "path")
        .ok_or("Export requires path=generated/name.glb under assets.")?;
    let path = super::super::normalize_asset_reference(&path)?;
    if !path.to_ascii_lowercase().ends_with(".glb") {
        return Err("Mesh export supports .glb only.".into());
    }
    let destination = raf_assets::asset_paths::resolve_under_project(&root, &path)?;
    if destination.exists() {
        return Err("Export never overwrites an existing asset; choose a new path.".into());
    }
    let fallback = node
        .material
        .as_ref()
        .map(|r| r.asset.clone())
        .unwrap_or_else(|| {
            let linear = |c: u8| {
                let c = c as f32 / 255.0;
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            raf_core::scene::MaterialAsset {
                albedo: [
                    linear(node.color.r),
                    linear(node.color.g),
                    linear(node.color.b),
                    node.color.a as f32 / 255.0,
                ],
                alpha_mode: if node.color.a < 255 {
                    raf_core::scene::MaterialAlphaMode::Blend
                } else {
                    raf_core::scene::MaterialAlphaMode::Opaque
                },
                base_color_texture: node.base_color_texture.clone(),
                texture_tiling: node.surface.texture_tiling,
                double_sided: node.surface.double_sided,
                ..Default::default()
            }
        });
    let up: [f32; 3] = json_argument(command, "up_axis")?.unwrap_or([0.0, 1.0, 0.0]);
    let up = glam::Vec3::from_array(up).normalize_or_zero();
    if !up.is_finite() || up == glam::Vec3::ZERO {
        return Err("asset.metadata.invalid_axis".into());
    }
    let forward: Option<[f32; 3]> = json_argument(command, "forward_axis")?;
    if forward.is_some_and(|a| {
        let v = glam::Vec3::from_array(a);
        !v.is_finite() || v.cross(up).length_squared() < 1e-10
    }) {
        return Err("asset.metadata.invalid_axis".into());
    }
    let min = mesh
        .vertices
        .iter()
        .map(|p| glam::Vec3::from_array(*p).dot(up))
        .fold(f32::INFINITY, f32::min);
    let candidates: Vec<_> = mesh
        .vertices
        .iter()
        .copied()
        .filter(|p| (glam::Vec3::from_array(*p).dot(up) - min).abs() < 1e-4)
        .collect();
    let stride = candidates.len().div_ceil(32).max(1);
    let metadata = raf_core::agent_context::AssetRecommendationMetadata {
        dimensions: mesh.bounds().map(|(a, b)| (b - a).to_array()),
        triangles: Some(mesh.triangle_count()),
        semantic_role: node.semantic_role.clone(),
        tags: node.tags.clone(),
        up_axis: Some(up.to_array()),
        forward_axis: forward,
        support_points: candidates.into_iter().step_by(stride).take(32).collect(),
        materials: mesh
            .material_slots
            .iter()
            .map(|m| m.asset.name.clone())
            .collect(),
        ..Default::default()
    };
    let bytes =
        raf_assets::model_export::encode_glb_with_assets(mesh, &node.name, &root, Some(&fallback))?;
    if command.arg("dry_run") == Some("true") {
        return Ok(CommandOutput::info(
            "Mesh export preview",
            Vec::new(),
            json!({"ok":true,"preview":true,"asset_path":path,"bytes":bytes.len(),"scene_changed":false,"files_written":0}),
        ));
    }
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let destination = raf_assets::asset_paths::resolve_under_project(&root, &path)?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination)
        .map_err(|e| e.to_string())?;
    use std::io::Write;
    if let Err(error) = file.write_all(&bytes).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(&destination);
        return Err(error.to_string());
    }
    drop(file);
    let metadata_path = destination.with_extension("authoring.json");
    let metadata_saved = serde_json::to_vec_pretty(&metadata)
        .ok()
        .is_some_and(|bytes| {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&metadata_path)
                .and_then(|mut f| f.write_all(&bytes).and_then(|_| f.sync_all()))
                .is_ok()
        });
    Ok(CommandOutput::info(
        "Mesh asset exported",
        Vec::new(),
        json!({"ok":true,"asset_path":path,"bytes":bytes.len(),"geometry_space":"local","scene_changed":false,"metadata_saved":metadata_saved,"material_policy":"face_materials_with_embedded_project_textures","visual_status":"unverified","catalog_refresh_requested":true}),
    ))
}
