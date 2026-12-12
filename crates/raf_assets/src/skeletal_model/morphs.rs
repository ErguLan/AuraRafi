use glam::Vec3;
use raf_core::scene::mesh_asset::{MorphBinding, MAX_MORPH_TARGETS, MAX_MORPH_WEIGHT};
use std::collections::HashSet;

// Shared across all primitives and meshes in one loaded model.
const MAX_VERTEX_DELTAS: usize = 1_000_000;

#[derive(Default)]
pub struct MorphDeltas {
    pub(super) positions: Vec<Vec3>,
    pub(super) normals: Vec<Vec3>,
}

pub(super) fn valid_weight(weight: f32) -> bool {
    (-MAX_MORPH_WEIGHT..=MAX_MORPH_WEIGHT).contains(&weight)
}

pub(super) fn bindings(
    node: &gltf::Node<'_>,
    mesh: &gltf::Mesh<'_>,
) -> Result<Vec<MorphBinding>, String> {
    let count = mesh
        .primitives()
        .next()
        .map_or(0, |part| part.morph_targets().len());
    if count > MAX_MORPH_TARGETS
        || mesh
            .primitives()
            .any(|part| part.morph_targets().len() != count)
    {
        return Err("Mesh has inconsistent or too many morph targets".into());
    }
    let defaults = node.weights().or_else(|| mesh.weights());
    if defaults
        .is_some_and(|weights| weights.len() != count || !weights.iter().copied().all(valid_weight))
    {
        return Err("Mesh default morph weights are invalid".into());
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    #[derive(serde::Deserialize, Default)]
    struct Extras {
        #[serde(default, rename = "targetNames")]
        target_names: Vec<String>,
    }
    let names = mesh
        .extras()
        .as_ref()
        .and_then(|raw| serde_json::from_str::<Extras>(raw.get()).ok())
        .unwrap_or_default()
        .target_names;
    let mut seen = HashSet::new();
    let valid_names = names.len() == count
        && names.iter().all(|name| {
            !name.trim().is_empty()
                && name.len() <= 128
                && !name.chars().any(char::is_control)
                && seen.insert(name)
        });
    Ok((0..count)
        .map(|slot| MorphBinding {
            name: if valid_names {
                names[slot].clone()
            } else {
                format!("#{}", slot + 1)
            },
            weight: defaults.map_or(0.0, |weights| weights[slot]),
        })
        .collect())
}

pub(super) fn append<'a, 's, F>(
    primitive: &gltf::Primitive<'a>,
    reader: gltf::mesh::util::ReadMorphTargets<'a, 's, F>,
    vertices: usize,
    output: &mut [MorphDeltas],
    total: &mut usize,
) -> Result<(), String>
where
    F: Clone + Fn(gltf::Buffer<'a>) -> Option<&'s [u8]>,
{
    let needed = vertices.saturating_mul(output.len());
    if needed > MAX_VERTEX_DELTAS - *total {
        return Err("Model exceeds its morph vertex delta budget".into());
    }
    *total += needed;
    for ((target, (positions, normals, _)), deltas) in
        primitive.morph_targets().zip(reader).zip(output)
    {
        append_channel(
            &mut deltas.positions,
            positions,
            target.positions().is_some(),
            vertices,
        )?;
        append_channel(
            &mut deltas.normals,
            normals,
            target.normals().is_some(),
            vertices,
        )?;
    }
    Ok(())
}

fn append_channel(
    output: &mut Vec<Vec3>,
    values: Option<impl Iterator<Item = [f32; 3]>>,
    expected: bool,
    vertices: usize,
) -> Result<(), String> {
    let start = output.len();
    match values {
        Some(values) => output.extend(values.take(vertices + 1).map(Vec3::from_array)),
        None if !expected => output.resize(start + vertices, Vec3::ZERO),
        None => return Err("Cannot decode a morph target accessor".into()),
    }
    if output.len() != start + vertices || output[start..].iter().any(|value| !value.is_finite()) {
        return Err("Morph target deltas do not match the primitive".into());
    }
    Ok(())
}
