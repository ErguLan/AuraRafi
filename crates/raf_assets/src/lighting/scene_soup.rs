//! Scene to world-space triangle soup conversion.
//!
//! The bake consumes visible scene nodes with an editable mesh, a static
//! `mesh_asset`, or a built-in primitive. Editable meshes win over imported
//! meshes, and imported meshes win over primitives, matching the scene
//! renderer's precedence. Node transforms and the authored pivot offset are
//! applied exactly once through `node_geometry_matrix`.

use std::collections::HashMap;
use std::path::Path;

use glam::{Mat3, Mat4, Vec3};
use raf_core::scene::geometry::node_geometry_matrix;
use raf_core::scene::{
    EditableMeshData, LightKind, MaterialAsset, Primitive, SceneGraph, SceneNode,
    SceneNodeId,
};
use uuid::Uuid;

use crate::asset_paths;
use crate::model_asset::{load_static_model, ImportedModel, ModelMaterial};
use crate::lighting::primitive_mesh::primitive_mesh;
use crate::lighting::{
    BakeBudgets, BakeControl, BakeError, BakePhase, BakeRegion, BakeSettings,
};

const MAX_CACHED_BAKE_MODELS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaterialSample {
    pub albedo: [f32; 3],
    pub emissive: [f32; 3],
}

impl Default for MaterialSample {
    fn default() -> Self {
        Self {
            albedo: [0.8, 0.8, 0.8],
            emissive: [0.0, 0.0, 0.0],
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SoupTriangle {
    pub positions: [Vec3; 3],
    pub normals: [Vec3; 3],
    pub uvs: [[f32; 2]; 3],
    pub material: MaterialSample,
    pub node: u32,
}

#[derive(Debug, Clone)]
pub struct SoupNode {
    pub uuid: Uuid,
    pub name: String,
    pub mesh_hash: String,
    pub material_hash: String,
    pub triangle_start: usize,
    pub triangle_count: usize,
    pub min: Vec3,
    pub max: Vec3,
}

#[derive(Debug, Clone, Copy)]
pub struct BakedLight {
    pub uuid: Uuid,
    pub position: Vec3,
    pub direction: Vec3,
    pub color: [f32; 3],
    pub intensity: f32,
    pub range: f32,
    pub kind: LightKind,
    pub inner_cos: f32,
    pub outer_cos: f32,
}

#[derive(Debug, Clone, Default)]
pub struct SceneSoup {
    pub triangles: Vec<SoupTriangle>,
    pub nodes: Vec<SoupNode>,
    pub lights: Vec<BakedLight>,
    pub bounds: Option<(Vec3, Vec3)>,
}

pub struct SoupBuildOptions<'a> {
    pub asset_root: Option<&'a Path>,
    pub region: Option<BakeRegion>,
    pub budgets: &'a BakeBudgets,
    pub control: &'a BakeControl,
}

impl SceneSoup {
    /// Deterministic hash of the bake inputs. Environment sun/ambient/sky
    /// values are deliberately absent: time-of-day changes must not invalidate
    /// a lightmap. Geometry, transforms, material factors and baked lights are
    /// included because all of them change the output.
    pub fn input_hash(&self, settings: &BakeSettings, region: Option<BakeRegion>) -> String {
        let mut hash = StableHash::new();
        hash.write(b"aura-rafi-light-bake-v1");
        hash.write_u32(settings.texels_per_meter.to_bits());
        hash.write_u32(settings.rays);
        hash.write_u32(settings.sky_rays);
        if settings.bounce_rays != 0 {
            hash.write(b"diffuse-bounce-v1");
            hash.write_u32(settings.bounce_rays);
        }
        hash.write_u32(settings.rgbm_range.to_bits());
        hash.write_u32(settings.atlas_page_size);
        hash.write_u32(settings.seam_dilation);
        hash.write_u8(match settings.visibility.encoding {
            crate::lighting::VisibilityEncoding::R8 => 0,
            crate::lighting::VisibilityEncoding::Rgba8 => 1,
        });
        hash.write_u8(settings.visibility.channel.index() as u8);
        hash.write_u32(settings.probe_spacing.to_bits());
        match region {
            Some(region) => {
                hash.write_u8(1);
                for value in region.min.into_iter().chain(region.max) {
                    hash.write_u32(value.to_bits());
                }
            }
            None => hash.write_u8(0),
        }

        for node in &self.nodes {
            hash.write(node.uuid.as_bytes());
            hash.write(node.mesh_hash.as_bytes());
            hash.write(node.material_hash.as_bytes());
        }
        for triangle in &self.triangles {
            for position in triangle.positions {
                hash.write_vec3(position);
            }
            for normal in triangle.normals {
                hash.write_vec3(normal);
            }
            for uv in triangle.uvs {
                hash.write_u32(uv[0].to_bits());
                hash.write_u32(uv[1].to_bits());
            }
            for value in triangle.material.albedo {
                hash.write_u32(value.to_bits());
            }
            for value in triangle.material.emissive {
                hash.write_u32(value.to_bits());
            }
        }
        for light in &self.lights {
            hash.write(light.uuid.as_bytes());
            hash.write_vec3(light.position);
            hash.write_vec3(light.direction);
            for value in light.color {
                hash.write_u32(value.to_bits());
            }
            hash.write_u32(light.intensity.to_bits());
            hash.write_u32(light.range.to_bits());
            hash.write_u8(matches!(light.kind, LightKind::Spot) as u8);
            hash.write_u32(light.inner_cos.to_bits());
            hash.write_u32(light.outer_cos.to_bits());
        }
        hash.finish_hex()
    }
}

pub fn build_soup(
    scene: &SceneGraph,
    options: &SoupBuildOptions<'_>,
) -> Result<SceneSoup, BakeError> {
    options.control.check()?;
    let mut ids: Vec<(Uuid, SceneNodeId)> = scene
        .iter()
        .filter(|(_, node)| {
            node.visible
                && !node.is_folder
                && !node.name.is_empty()
                && (node
                    .editable_mesh
                    .as_ref()
                    .is_some_and(|mesh| !mesh.is_empty())
                    || node.mesh_asset.is_some()
                    || node.primitive != Primitive::Empty)
        })
        .map(|(id, node)| (node.uuid, id))
        .collect();
    ids.sort_by(|left, right| left.0.cmp(&right.0).then(left.1 .0.cmp(&right.1 .0)));
    if ids.len() as u32 > options.budgets.max_nodes {
        return Err(BakeError::budget(format!(
            "Scene has {} bakeable nodes; the limit is {}.",
            ids.len(),
            options.budgets.max_nodes
        )));
    }

    let mut models: HashMap<ModelKey, ImportedModel> = HashMap::new();
    let mut soup = SceneSoup::default();
    for (index, (_, id)) in ids.iter().enumerate() {
        options.control.check()?;
        let node = scene
            .get(*id)
            .ok_or_else(|| BakeError::invalid("Scene node disappeared during soup collection."))?;
        let world = node_geometry_matrix(scene.world_matrix(*id), node);
        if !world.is_finite() {
            return Err(BakeError::invalid(format!(
                "Node '{}' has a non-finite world transform.",
                node.name
            )));
        }
        let mut local = build_node_triangles(node, world, options, &mut models)?;
        if local.is_empty() {
            continue;
        }
        let (min, max) = triangle_bounds(&local).ok_or_else(|| {
            BakeError::invalid(format!("Node '{}' produced no finite triangles.", node.name))
        })?;
        // Each copy differs only by world translation. Collect intersecting
        // offsets before allocating any triangles, even if the anchor is outside.
        let grid = raf_core::scene::instance_grid::InstanceGrid::from_node(node);
        let mut offsets = Vec::new();
        let intersects = |offset: Vec3| {
            options.region.is_none_or(|region| {
                region.intersects((min + offset).to_array(), (max + offset).to_array())
            })
        };
        if let Some(grid) = grid {
            for transform in grid.transforms(world) {
                let offset = (transform.w_axis - world.w_axis).truncate();
                if !offset.is_finite() {
                    return Err(BakeError::invalid("Non-finite instance translation."));
                }
                if intersects(offset) {
                    offsets.push(offset);
                }
            }
            if offsets.is_empty() {
                continue;
            }
        } else if !intersects(Vec3::ZERO) {
            continue;
        }
        let added = local.len().saturating_mul(offsets.len().max(1));
        let projected_triangles = soup.triangles.len().saturating_add(added);
        if projected_triangles > options.budgets.max_triangles as usize {
            return Err(BakeError::budget(format!(
                "Scene exceeds the {} triangle bake budget.",
                options.budgets.max_triangles
            )));
        }
        // Conservative transient estimate for the soup plus BVH. The atlas has
        // its own separate allocation check.
        let estimated_geometry_bytes = (projected_triangles as u64).saturating_mul(256);
        if estimated_geometry_bytes > options.budgets.max_memory_bytes {
            return Err(BakeError::budget(format!(
                "Geometry needs about {estimated_geometry_bytes} bytes; the limit is {}.",
                options.budgets.max_memory_bytes
            )));
        }

        let mut mesh_hash = StableHash::new();
        let mut material_hash = StableHash::new();
        for triangle in &local {
            for position in triangle.positions {
                mesh_hash.write_vec3(position);
            }
            for normal in triangle.normals {
                mesh_hash.write_vec3(normal);
            }
            for uv in triangle.uvs {
                mesh_hash.write_u32(uv[0].to_bits());
                mesh_hash.write_u32(uv[1].to_bits());
            }
            for value in triangle.material.albedo {
                material_hash.write_u32(value.to_bits());
            }
            for value in triangle.material.emissive {
                material_hash.write_u32(value.to_bits());
            }
        }
        let node_index = soup.nodes.len() as u32;
        for triangle in &mut local {
            triangle.node = node_index;
        }
        let triangle_start = soup.triangles.len();
        let triangle_count = local.len();
        let (min, max) = if offsets.is_empty() {
            soup.triangles.extend(local);
            (min, max)
        } else {
            // Keep one chart range for this UUID. Every copy participates in
            // visibility, indirect bounce and reflection rays via the BVH.
            soup.triangles.reserve(added);
            let mut lo = Vec3::splat(f32::INFINITY);
            let mut hi = Vec3::splat(f32::NEG_INFINITY);
            for offset in offsets {
                options.control.check()?;
                lo = lo.min(min + offset);
                hi = hi.max(max + offset);
                soup.triangles.extend(local.iter().copied().map(|mut tri| {
                    tri.positions = tri.positions.map(|p| p + offset);
                    tri
                }));
            }
            (lo, hi)
        };
        soup.nodes.push(SoupNode {
            uuid: node.uuid,
            name: node.name.clone(),
            mesh_hash: mesh_hash.finish_hex(),
            material_hash: material_hash.finish_hex(),
            triangle_start,
            triangle_count,
            min,
            max,
        });
        soup.bounds = Some(match soup.bounds {
            Some((current_min, current_max)) => (current_min.min(min), current_max.max(max)),
            None => (min, max),
        });
        options.control.report(
            BakePhase::Collecting,
            index as u64 + 1,
            ids.len() as u64,
        );
    }

    soup.lights = collect_lights(scene, options)?;
    if soup.triangles.is_empty() {
        return Err(BakeError::invalid(
            "Scene contains no bakeable geometry in the requested region.",
        ));
    }
    Ok(soup)
}

fn build_node_triangles(
    node: &SceneNode,
    world: Mat4,
    options: &SoupBuildOptions<'_>,
    models: &mut HashMap<ModelKey, ImportedModel>,
) -> Result<Vec<SoupTriangle>, BakeError> {
    let node_material = match node.material.as_ref() {
        Some(reference) => {
            reference
                .validate()
                .map_err(|error| BakeError::invalid(format!("Node '{}': {error}", node.name)))?;
            Some(material_from_asset(&reference.asset))
        }
        None => None,
    };
    let legacy_material = MaterialSample {
        albedo: [
            srgb8_to_linear(node.color.r),
            srgb8_to_linear(node.color.g),
            srgb8_to_linear(node.color.b),
        ],
        emissive: [0.0; 3],
    };

    if let Some(mesh) = node.editable_mesh.as_ref().filter(|mesh| !mesh.is_empty()) {
        mesh.validate()
            .map_err(|error| BakeError::invalid(format!("Node '{}': {error}", node.name)))?;
        return Ok(editable_triangles(
            mesh,
            world,
            node_material.unwrap_or(legacy_material),
        ));
    }

    if let Some(reference) = node.mesh_asset.as_ref() {
        reference
            .validate()
            .map_err(|error| BakeError::invalid(format!("Node '{}': {error}", node.name)))?;
        let asset_root = options.asset_root.ok_or_else(|| {
            BakeError::invalid(format!(
                "Node '{}' references '{}' but no project assets root was provided.",
                node.name, reference.path
            ))
        })?;
        let key = ModelKey {
            path: reference.path.clone(),
            content_hash: reference.content_hash.clone(),
            node: reference.node,
            scale_bits: reference.import_scale.to_bits(),
        };
        if !models.contains_key(&key) {
            if models.len() >= MAX_CACHED_BAKE_MODELS {
                return Err(BakeError::budget(format!(
                    "Bake references more than {MAX_CACHED_BAKE_MODELS} distinct mesh assets."
                )));
            }
            let path = asset_paths::resolve_confined(asset_root, &reference.path)
                .map_err(|error| BakeError::invalid(format!("Node '{}': {error}", node.name)))?;
            let model = load_static_model(&path).map_err(|error| {
                BakeError::invalid(format!(
                    "Node '{}' cannot load mesh asset '{}': {error}",
                    node.name, reference.path
                ))
            })?;
            let cached_triangles: usize = models.values().map(|model| model.triangles).sum();
            if cached_triangles.saturating_add(model.triangles)
                > options.budgets.max_triangles as usize
            {
                return Err(BakeError::budget(format!(
                    "Cached mesh assets exceed the {} triangle bake budget.",
                    options.budgets.max_triangles
                )));
            }
            models.insert(key.clone(), model);
        }
        let model = models.get(&key).ok_or_else(|| {
            BakeError::invalid(format!("Node '{}' could not cache its mesh asset.", node.name))
        })?;
        return model_triangles(
            node,
            model,
            reference.node,
            reference.import_scale,
            world,
            node_material,
        );
    }

    if node.primitive == Primitive::Empty {
        return Ok(Vec::new());
    }
    let mesh = primitive_mesh(node.primitive)
        .ok_or_else(|| BakeError::invalid(format!("Node '{}' has no bakeable primitive.", node.name)))?;
    let normal_matrix = Mat3::from_mat4(world).inverse().transpose();
    let material = node_material.unwrap_or(legacy_material);
    let mut output = Vec::with_capacity(mesh.indices.len() / 3);
    for indices in mesh.indices.chunks_exact(3) {
        let positions = [
            world.transform_point3(mesh.positions[indices[0] as usize]),
            world.transform_point3(mesh.positions[indices[1] as usize]),
            world.transform_point3(mesh.positions[indices[2] as usize]),
        ];
        if !triangle_is_valid(positions) {
            continue;
        }
        let face_normal = face_normal(positions);
        let mut normals = [face_normal; 3];
        for (slot, index) in indices.iter().enumerate() {
            let transformed = normal_matrix * mesh.normals[*index as usize];
            normals[slot] = if transformed.is_finite() && transformed.length_squared() > 1.0e-12 {
                transformed.normalize()
            } else {
                face_normal
            };
        }
        output.push(SoupTriangle {
            positions,
            normals,
            uvs: [
                mesh.uvs[indices[0] as usize],
                mesh.uvs[indices[1] as usize],
                mesh.uvs[indices[2] as usize],
            ],
            material,
            node: 0,
        });
    }
    Ok(output)
}

fn editable_triangles(mesh: &EditableMeshData, world: Mat4, material: MaterialSample) -> Vec<SoupTriangle> {
    let normal_matrix = Mat3::from_mat4(world).inverse().transpose();
    let vertex_normals = mesh.vertex_normals();
    let mut output = Vec::with_capacity(mesh.triangle_count());
    for indices in mesh.indices.chunks_exact(3) {
        let positions = [
            world.transform_point3(Vec3::from_array(mesh.vertices[indices[0] as usize])),
            world.transform_point3(Vec3::from_array(mesh.vertices[indices[1] as usize])),
            world.transform_point3(Vec3::from_array(mesh.vertices[indices[2] as usize])),
        ];
        if !triangle_is_valid(positions) {
            continue;
        }
        let face = face_normal(positions);
        let mut normals = [face; 3];
        for (slot, index) in indices.iter().enumerate() {
            let transformed = normal_matrix * vertex_normals[*index as usize];
            normals[slot] = if transformed.is_finite() && transformed.length_squared() > 1.0e-12 {
                transformed.normalize()
            } else {
                face
            };
        }
        // Editable meshes have no UV0 channel. The atlas packer detects this
        // and gives every triangle its own planar chart.
        output.push(SoupTriangle {
            positions,
            normals,
            uvs: [[0.0, 0.0]; 3],
            material,
            node: 0,
        });
    }
    output
}

#[allow(clippy::too_many_arguments)]
fn model_triangles(
    node: &SceneNode,
    model: &ImportedModel,
    node_filter: Option<usize>,
    import_scale: f32,
    world: Mat4,
    node_material: Option<MaterialSample>,
) -> Result<Vec<SoupTriangle>, BakeError> {
    let matrix = world * Mat4::from_scale(Vec3::splat(import_scale.max(f32::EPSILON)));
    let normal_matrix = Mat3::from_mat4(matrix).inverse().transpose();
    let fallback_material = MaterialSample {
        albedo: [
            srgb8_to_linear(node.color.r),
            srgb8_to_linear(node.color.g),
            srgb8_to_linear(node.color.b),
        ],
        emissive: [0.0; 3],
    };
    let mut output = Vec::new();
    let mut matched = false;
    for mesh in model
        .meshes
        .iter()
        .filter(|mesh| node_filter.is_none_or(|node| mesh.node == Some(node)))
    {
        matched = true;
        let material = node_material.unwrap_or_else(|| {
            mesh.material
                .and_then(|index| model.materials.get(index))
                .map(material_from_model)
                .unwrap_or(fallback_material)
        });
        for indices in mesh.indices.chunks_exact(3) {
            let positions = [
                matrix.transform_point3(Vec3::from_array(mesh.positions[indices[0] as usize])),
                matrix.transform_point3(Vec3::from_array(mesh.positions[indices[1] as usize])),
                matrix.transform_point3(Vec3::from_array(mesh.positions[indices[2] as usize])),
            ];
            if !triangle_is_valid(positions) {
                continue;
            }
            let face = face_normal(positions);
            let mut normals = [face; 3];
            for (slot, index) in indices.iter().enumerate() {
                let source = Vec3::from_array(mesh.normals[*index as usize]);
                let transformed = normal_matrix * source;
                normals[slot] =
                    if transformed.is_finite() && transformed.length_squared() > 1.0e-12 {
                        transformed.normalize()
                    } else {
                        face
                    };
            }
            output.push(SoupTriangle {
                positions,
                normals,
                uvs: [
                    mesh.uvs[indices[0] as usize],
                    mesh.uvs[indices[1] as usize],
                    mesh.uvs[indices[2] as usize],
                ],
                material,
                node: 0,
            });
        }
    }
    if !matched {
        return Err(BakeError::invalid(format!(
            "Node '{}' selected no triangles from mesh asset '{}'.",
            node.name,
            model
                .meshes
                .first()
                .map(|mesh| mesh.name.as_str())
                .unwrap_or("model")
        )));
    }
    Ok(output)
}

fn collect_lights(
    scene: &SceneGraph,
    options: &SoupBuildOptions<'_>,
) -> Result<Vec<BakedLight>, BakeError> {
    let mut pending = Vec::new();
    for (id, node) in scene.iter() {
        let Some(light) = node.light.as_ref() else {
            continue;
        };
        if node.name.is_empty() || !light.enabled || !light.baked || light.intensity <= 0.0 {
            continue;
        }
        light
            .validate()
            .map_err(|error| BakeError::invalid(format!("Node '{}': {error}", node.name)))?;
        let world = scene.world_matrix(id);
        let position = world.transform_point3(Vec3::ZERO);
        let direction = -world.z_axis.truncate().normalize_or_zero();
        if !position.is_finite() || !direction.is_finite() {
            return Err(BakeError::invalid(format!(
                "Baked light '{}' has a non-finite world transform.",
                node.name
            )));
        }
        pending.push(BakedLight {
            uuid: node.uuid,
            position,
            direction,
            color: light.color_linear(),
            intensity: light.intensity,
            range: light.range,
            kind: light.kind,
            inner_cos: light.inner_cone_degrees.to_radians().cos(),
            outer_cos: light.outer_cone_degrees.to_radians().cos(),
        });
    }
    pending.sort_by(|left, right| left.uuid.cmp(&right.uuid));
    if pending.len() as u32 > options.budgets.max_lights {
        return Err(BakeError::budget(format!(
            "Scene has {} baked lights; the limit is {}.",
            pending.len(),
            options.budgets.max_lights
        )));
    }
    Ok(pending)
}

/// Direct irradiance at `position` from baked static lights.
///
/// This intentionally does not trace local-light shadow rays: local-light
/// shadows are outside this pass. The result is linear RGB irradiance; the
/// lightmap multiplies it by the surface albedo.
pub fn evaluate_direct_light(lights: &[BakedLight], position: Vec3, normal: Vec3) -> [f32; 3] {
    let mut irradiance = [0.0f32; 3];
    for light in lights {
        let to_light = light.position - position;
        let distance_squared = to_light.length_squared();
        if !(distance_squared.is_finite() && distance_squared > 1.0e-8) {
            continue;
        }
        let distance = distance_squared.sqrt();
        if distance > light.range {
            continue;
        }
        let direction = to_light / distance;
        let attenuation = (1.0 - distance / light.range).clamp(0.0, 1.0).powi(2);
        let mut diffuse = normal.dot(direction).max(0.0);
        if light.kind == LightKind::Spot {
            let spot_cos = (-direction).dot(light.direction);
            diffuse *= smoothstep(light.outer_cos, light.inner_cos, spot_cos);
        }
        let magnitude = attenuation * light.intensity * diffuse;
        for channel in 0..3 {
            irradiance[channel] += light.color[channel] * magnitude;
        }
    }
    irradiance
}

fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    if (edge1 - edge0).abs() <= f32::EPSILON {
        return f32::from(value >= edge1);
    }
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn material_from_asset(asset: &MaterialAsset) -> MaterialSample {
    MaterialSample {
        albedo: [
            clamp_unit(asset.albedo[0]),
            clamp_unit(asset.albedo[1]),
            clamp_unit(asset.albedo[2]),
        ],
        emissive: asset.emissive.map(|v| clamp_unit(v) * asset.emissive_strength.clamp(0., 16.)),
    }
}

fn material_from_model(material: &ModelMaterial) -> MaterialSample {
    MaterialSample {
        albedo: [
            clamp_unit(material.base_color[0]),
            clamp_unit(material.base_color[1]),
            clamp_unit(material.base_color[2]),
        ],
        emissive: [
            clamp_unit(material.emissive[0]),
            clamp_unit(material.emissive[1]),
            clamp_unit(material.emissive[2]),
        ],
    }
}

fn clamp_unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn srgb8_to_linear(channel: u8) -> f32 {
    let value = f32::from(channel) / 255.0;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn triangle_is_valid(positions: [Vec3; 3]) -> bool {
    positions.iter().all(|position| position.is_finite())
        && (positions[1] - positions[0])
            .cross(positions[2] - positions[0])
            .length_squared()
            > 1.0e-12
}

fn face_normal(positions: [Vec3; 3]) -> Vec3 {
    (positions[1] - positions[0])
        .cross(positions[2] - positions[0])
        .normalize_or(Vec3::Y)
}

fn triangle_bounds(triangles: &[SoupTriangle]) -> Option<(Vec3, Vec3)> {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for triangle in triangles {
        for position in triangle.positions {
            if !position.is_finite() {
                return None;
            }
            min = min.min(position);
            max = max.max(position);
        }
    }
    (min.is_finite() && max.is_finite()).then_some((min, max))
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct ModelKey {
    path: String,
    content_hash: Option<String>,
    node: Option<usize>,
    scale_bits: u32,
}

/// Stable FNV-1a 128-bit hash. This is an invalidation token, not a security
/// primitive; it is deterministic across platforms and Rust releases.
pub(crate) struct StableHash(u128);

impl StableHash {
    const OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;

    pub(crate) fn new() -> Self {
        Self(Self::OFFSET)
    }

    pub(crate) fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u128::from(*byte);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    pub(crate) fn write_u8(&mut self, value: u8) {
        self.write(&[value]);
    }

    pub(crate) fn write_u32(&mut self, value: u32) {
        self.write(&value.to_le_bytes());
    }

    pub(crate) fn write_vec3(&mut self, value: Vec3) {
        self.write_u32(value.x.to_bits());
        self.write_u32(value.y.to_bits());
        self.write_u32(value.z.to_bits());
    }

    pub(crate) fn finish_hex(self) -> String {
        format!("{:032x}", self.0)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::lighting::{BakeSettings, VisibilityChannel, VisibilityEncoding};
    use raf_core::scene::{instance_grid::InstanceGrid, SceneLight};

    pub(crate) fn single_triangle_soup() -> SceneSoup {
        let material = MaterialSample::default();
        SceneSoup {
            triangles: vec![SoupTriangle {
                positions: [
                    Vec3::new(0.0, 0.0, 0.0),
                    Vec3::new(1.0, 0.0, 0.0),
                    Vec3::new(0.0, 1.0, 0.0),
                ],
                normals: [Vec3::Z; 3],
                uvs: [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
                material,
                node: 0,
            }],
            nodes: vec![SoupNode {
                uuid: Uuid::nil(),
                name: "Triangle".to_string(),
                mesh_hash: "0".repeat(32),
                material_hash: "0".repeat(32),
                triangle_start: 0,
                triangle_count: 1,
                min: Vec3::ZERO,
                max: Vec3::new(1.0, 1.0, 0.0),
            }],
            lights: Vec::new(),
            bounds: Some((Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0))),
        }
    }

    fn small_scene() -> (SceneGraph, SceneNodeId) {
        let mut scene = SceneGraph::new();
        let cube = scene.add_root_with_primitive("Cube", Primitive::Cube);
        let light = scene.add_root("Lamp");
        scene.get_mut(light).unwrap().light = Some(SceneLight {
            baked: true,
            ..SceneLight::default()
        });
        (scene, cube)
    }

    #[test]
    fn grid_bake_includes_copies_outside_the_anchor_and_respects_budget() {
        let (mut scene, cube) = small_scene();
        let control = BakeControl::new();
        let budgets = BakeBudgets::default();
        let options = SoupBuildOptions {
            asset_root: None,
            region: None,
            budgets: &budgets,
            control: &control,
        };
        let single = build_soup(&scene, &options).unwrap();
        let count = single.triangles.len();
        InstanceGrid::set(scene.get_mut(cube).unwrap(), "instance_columns", 3.);
        let grid = build_soup(&scene, &options).unwrap();
        assert_eq!(grid.triangles.len(), 3 * count);
        assert_eq!(grid.nodes.len(), 1);
        assert_eq!(grid.nodes[0].triangle_count, count);
        let mut limited = budgets.clone();
        limited.max_triangles = count as u64;
        assert!(build_soup(&scene, &SoupBuildOptions { budgets: &limited, ..options }).is_err());
        let last = build_soup(&scene, &SoupBuildOptions {
            region: Some(BakeRegion::new([3., -1., -1.], [5., 1., 1.])),
            budgets: &limited, ..options
        }).unwrap();
        assert_eq!(last.triangles.len(), count);
        assert!(last.bounds.unwrap().0.x > 3.);
    }

    #[test]
    fn hash_is_stable_and_ignores_environment_colors() {
        let (mut scene, cube) = small_scene();
        let budgets = BakeBudgets::default();
        let control = BakeControl::new();
        let options = SoupBuildOptions {
            asset_root: None,
            region: None,
            budgets: &budgets,
            control: &control,
        };
        let first = build_soup(&scene, &options).unwrap();
        let mut environment = scene.environment().clone();
        environment.ambient_color = [1, 2, 3];
        environment.sun.color = [4, 5, 6];
        environment.sun.intensity = 9.0;
        scene.set_environment(environment);
        let second = build_soup(&scene, &options).unwrap();
        let settings = BakeSettings::default();
        assert_eq!(
            first.input_hash(&settings, None),
            second.input_hash(&settings, None)
        );

        scene.get_mut(cube).unwrap().position.x = 2.0;
        let moved = build_soup(&scene, &options).unwrap();
        assert_ne!(
            first.input_hash(&settings, None),
            moved.input_hash(&settings, None)
        );
    }

    #[test]
    fn hash_changes_with_material_and_baked_light_intensity() {
        let (mut scene, cube) = small_scene();
        let budgets = BakeBudgets::default();
        let control = BakeControl::new();
        let options = SoupBuildOptions {
            asset_root: None,
            region: None,
            budgets: &budgets,
            control: &control,
        };
        let settings = BakeSettings::default();
        let first = build_soup(&scene, &options).unwrap();

        let mut material = MaterialAsset::default();
        material.albedo = [0.2, 0.4, 0.6, 1.0];
        scene.get_mut(cube).unwrap().material = Some(raf_core::scene::MaterialRef::inline(material));
        let albedo_changed = build_soup(&scene, &options).unwrap();
        assert_ne!(
            first.input_hash(&settings, None),
            albedo_changed.input_hash(&settings, None)
        );

        let mut light_node = SceneNodeId(0);
        for (id, node) in scene.iter() {
            if node.light.is_some() {
                light_node = id;
            }
        }
        scene.get_mut(light_node).unwrap().light.as_mut().unwrap().intensity = 4.0;
        let intensity_changed = build_soup(&scene, &options).unwrap();
        assert_ne!(
            albedo_changed.input_hash(&settings, None),
            intensity_changed.input_hash(&settings, None)
        );
    }

    #[test]
    fn settings_are_part_of_the_hash() {
        let (scene, _) = small_scene();
        let budgets = BakeBudgets::default();
        let control = BakeControl::new();
        let options = SoupBuildOptions {
            asset_root: None,
            region: None,
            budgets: &budgets,
            control: &control,
        };
        let soup = build_soup(&scene, &options).unwrap();
        let base = BakeSettings::default();
        let mut changed = base.clone();
        changed.sky_rays = 7;
        assert_ne!(soup.input_hash(&base, None), soup.input_hash(&changed, None));
        let mut changed = base.clone();
        changed.visibility.encoding = VisibilityEncoding::R8;
        changed.visibility.channel = VisibilityChannel::R;
        assert_ne!(soup.input_hash(&base, None), soup.input_hash(&changed, None));
    }
}
