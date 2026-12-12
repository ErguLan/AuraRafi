//! Explicit editable override of the referenced static asset. Source stays available to revert.
use super::*;
pub(super) fn copy(
    node: &raf_core::scene::SceneNode,
) -> Result<raf_core::scene::EditableMeshData, String> {
    use raf_core::scene::editable::{
        materials::{DEFAULT_SLOT, MAX_MATERIAL_SLOTS},
        EditableMeshData, MAX_EDITABLE_TRIANGLES, MAX_EDITABLE_VERTICES,
    };
    if node.skin.is_some() || node.animation.is_some() {
        return Err("mesh.convert.animated".into());
    }
    let reference = node.mesh_asset.as_ref().ok_or("mesh.target_missing")?;
    reference.validate()?;
    let root = super::super::world::active_project_root().ok_or("mesh.project_required")?;
    let path = raf_assets::asset_paths::resolve_under_project(&root, &reference.path)?;
    let model = raf_assets::load_static_model(&path)?;
    let metadata = raf_assets::importer::ModelImportMetadata::read_for_asset_file(&path);
    let package = std::path::Path::new(&reference.path)
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let mut output = EditableMeshData::default();
    let mut slots = std::collections::BTreeMap::new();
    for part in model
        .meshes
        .iter()
        .filter(|m| reference.node.is_none_or(|id| m.node == Some(id)))
    {
        if output.vertices.len() + part.positions.len() > MAX_EDITABLE_VERTICES
            || output.face_count() + part.indices.len() / 3 > MAX_EDITABLE_TRIANGLES
        {
            return Err("mesh.convert.budget".into());
        }
        let slot = if let Some(index) = part.material {
            if let Some(&slot) = slots.get(&index) {
                slot
            } else {
                if slots.len() >= MAX_MATERIAL_SLOTS {
                    return Err("mesh.materials.slot_budget".into());
                }
                let material = metadata
                    .as_ref()
                    .and_then(|m| m.materials.get(index))
                    .or_else(|| model.materials.get(index))
                    .ok_or("mesh.materials.invalid_assignment")?;
                let material =
                    material.to_material_ref(if metadata.is_some() { "" } else { &package });
                if [
                    &material.asset.base_color_texture,
                    &material.asset.normal_texture,
                    &material.asset.metallic_roughness_texture,
                    &material.asset.emissive_texture,
                    &material.asset.occlusion_texture,
                ]
                .iter()
                .any(|p| p.as_ref().is_some_and(|p| p.starts_with("embedded:")))
                {
                    return Err("mesh.convert.package_required".into());
                }
                let slot = output.material_slots.len() as u16;
                output.material_slots.push(material);
                slots.insert(index, slot);
                slot
            }
        } else {
            DEFAULT_SLOT
        };
        let base = output.vertices.len() as u32;
        output.vertices.extend(
            part.positions
                .iter()
                .map(|p| (glam::Vec3::from_array(*p) * reference.import_scale).to_array()),
        );
        output.normals.extend_from_slice(&part.normals);
        output.uvs.extend_from_slice(&part.uvs);
        output.uv1s.extend_from_slice(&part.uv1s);
        let first = output.face_count() as u32;
        output
            .indices
            .extend(part.indices.iter().map(|i| base + *i));
        output
            .face_materials
            .extend(std::iter::repeat_n(slot, part.indices.len() / 3));
        let group = format!("source_part_{}", output.face_groups.len());
        output
            .face_groups
            .insert(group, (first..output.face_count() as u32).collect());
    }
    output.revision = 1;
    output.validate()?;
    Ok(output)
}
