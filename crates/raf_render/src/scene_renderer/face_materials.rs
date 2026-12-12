//! Cached material partitions feed the same AGB jobs on native and CPU paths.
use super::*;
use raf_core::scene::editable::materials::DEFAULT_SLOT;
use raf_core::scene::{EditableMeshData, SceneNode};
pub(super) struct MaterialPart {
    pub slot: u16,
    pub mesh: Arc<MeshData>,
    pub basic: Arc<BasicMesh>,
    pub shadow_basic: Arc<BasicMesh>,
}

pub(super) fn partition(
    data: &EditableMeshData,
    mesh: &MeshData,
    tiling: [f32; 2],
    fallback: Option<&MaterialAsset>,
) -> Vec<MaterialPart> {
    if data.material_slots.is_empty() || data.face_materials.is_empty() {
        return Vec::new();
    }
    let mut indices: std::collections::BTreeMap<u16, Vec<u32>> = std::collections::BTreeMap::new();
    for (face, t) in mesh.indices.chunks_exact(3).enumerate() {
        indices
            .entry(data.face_material_slot(face))
            .or_default()
            .extend_from_slice(t);
    }
    indices
        .into_iter()
        .map(|(slot, indices)| {
            // Preserve the original render vertices and UV seams; only indices are partitioned.
            let mut subset = MeshData::with_capacity(indices.len(), indices.len());
            for index in indices {
                let index = index as usize;
                let uv = mesh.uvs.get(index).copied().unwrap_or_default();
                let uv = if slot == DEFAULT_SLOT {
                    [uv[0] * tiling[0], uv[1] * tiling[1]]
                } else {
                    uv
                };
                subset.push_vertex_uv(mesh.positions[index], mesh.normals[index], uv);
                if let Some(uv1) = mesh.uv1s.get(index) {
                    let last = subset.positions.len() - 1;
                    subset.uv1s[last] = *uv1;
                }
                subset.indices.push((subset.positions.len() - 1) as u32);
            }
            let basic = Arc::new(mesh_to_basic(&subset));
            let shadow_tiling = data
                .material_slots
                .get(slot as usize)
                .map(|r| &r.asset)
                .or(fallback)
                .map_or([1.0, 1.0], |m| m.texture_tiling);
            let shadow_basic = if shadow_tiling == [1.0, 1.0] {
                Arc::clone(&basic)
            } else {
                Arc::new(mesh_to_basic_with_tiling(&subset, shadow_tiling))
            };
            MaterialPart {
                slot,
                mesh: Arc::new(subset),
                basic,
                shadow_basic,
            }
        })
        .collect()
}

pub(super) fn append_jobs(
    jobs: &mut Vec<RenderJob>,
    original: RenderJob,
    node: &SceneNode,
    parts: &[MaterialPart],
) {
    for part in parts {
        let mut job = original.clone();
        job.custom_mesh = Some(Arc::clone(&part.mesh));
        job.custom_basic = Some(Arc::clone(&part.basic));
        job.custom_key = Arc::as_ptr(&part.mesh) as usize as u64;
        job.editable_part = true;
        if let Some(material) = node
            .editable_mesh
            .as_ref()
            .and_then(|m| m.material_slots.get(part.slot as usize))
        {
            let asset = &material.asset;
            job.material = Some(JobMaterial::from_asset(asset));
            job.base_color = [
                linear_to_srgb(asset.albedo[0]),
                linear_to_srgb(asset.albedo[1]),
                linear_to_srgb(asset.albedo[2]),
                (asset.albedo[3].clamp(0.0, 1.0) * 255.0).round() as u8,
            ];
            if job.is_selected {
                for c in &mut job.base_color[..3] {
                    *c = (*c as u16 + 40).min(255) as u8;
                }
            }
            job.base_color_texture = None;
            job.tiling = asset.texture_tiling;
            job.is_transparent = asset.alpha_mode == MaterialAlphaMode::Blend;
            job.double_sided = asset.double_sided;
        }
        // Draw selection wire only once, using the original topology.
        if jobs.last().is_some_and(|previous| previous.id == job.id) {
            job.custom_edges = None;
        }
        jobs.push(job);
    }
}

pub(super) fn shadow_parts(
    node: &SceneNode,
    model: Mat4,
    parts: &[MaterialPart],
) -> Vec<crate::shadow_frame::ShadowCaster> {
    parts
        .iter()
        .filter_map(|part| {
            let asset = node
                .editable_mesh
                .as_ref()
                .and_then(|m| m.material_slots.get(part.slot as usize))
                .or(node.material.as_ref())
                .map(|r| &r.asset);
            if asset.is_some_and(|a| a.alpha_mode == MaterialAlphaMode::Blend) {
                return None;
            }
            Some(crate::shadow_frame::ShadowCaster {
                mesh: Arc::clone(&part.shadow_basic),
                model,
                material: asset
                    .filter(|a| a.alpha_mode == MaterialAlphaMode::Mask)
                    .map(|a| crate::shadow_frame::ShadowCasterMaterial {
                        alpha_cutoff: a.alpha_cutoff,
                        base_color_texture: a.base_color_texture.as_deref().map(Arc::from),
                    }),
            })
        })
        .collect()
}

pub(super) fn admit_shadows(
    casters: &mut Vec<crate::shadow_frame::ShadowCaster>,
    parts: Vec<crate::shadow_frame::ShadowCaster>,
    triangles: &mut usize,
    bytes: &mut usize,
    unique: &mut HashSet<usize>,
    limits: [usize; 3],
) -> bool {
    for caster in parts {
        *triangles += caster.mesh.indices.len() / 3;
        if unique.insert(Arc::as_ptr(&caster.mesh) as usize) {
            *bytes += caster.mesh.vertices.len() * 32 + caster.mesh.indices.len() * 4;
        }
        if casters.len() >= limits[0] || *triangles > limits[1] || *bytes > limits[2] {
            return false;
        }
        casters.push(caster);
    }
    true
}
