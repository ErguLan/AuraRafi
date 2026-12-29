//! Bounded local shadows. Sixteen spot views or up to four tetrahedral point
//! lights share one fixed depth atlas. No faces are allocated for unselected
//! lights.
//!
//! The atlas is a fixed 2048 squared depth image split into sixteen 512 squared
//! tiles. Slot order is the deterministic priority order (influence, then
//! node UUID), so the same authored scene always produces the same allocation.
//! Selection is frame state and never part of the retained packet; only the
//! caster list is retained, which is why changing the selected lights does not
//! rebuild packet topology.
//!
//! CPU recovery builds a bounded 128 squared copy of each active tile and uses
//! one nearest tap with the same cone, range and bias math as the shader. The
//! GPU path uses four PCF taps. Mask casters are submitted with their authored
//! cutoff on the GPU; the CPU recovery treats them as opaque and documents the
//! cutout difference instead of decoding textures on the shading path.

use std::sync::{Arc, OnceLock};

use glam::{Mat4, Vec3};
use raf_core::scene::{LightKind, SceneGraph};
use uuid::Uuid;

use crate::math::frustum::Frustum;
use crate::shadow_frame::ShadowCaster;

/// Maximum number of local shadow maps the atlas can hold.
pub const MAX_LOCAL_SHADOW_LIGHTS: usize = 16;
/// Side of the fixed atlas in texels.
pub const LOCAL_SHADOW_ATLAS_SIDE: u32 = 2048;
/// Tiles per atlas row.
pub const LOCAL_SHADOW_TILE_GRID: u32 = 4;
/// Side of one atlas tile in texels.
pub const LOCAL_SHADOW_TILE_SIDE: u32 = 512;
/// Bounded PCF taps used by the shader. The CPU recovery path uses one tap.
pub const LOCAL_SHADOW_PCF_TAPS: u32 = 4;
/// Authored lights farther than this cannot justify a 512 squared tile.
pub const LOCAL_SHADOW_MAX_RANGE: f32 = 256.0;
/// Hard bound on retained local shadow casters.
pub const MAX_LOCAL_SHADOW_CASTERS: usize = 256;
/// Hard bound on triangles submitted to all sixteen atlas tiles.
pub const MAX_LOCAL_SHADOW_TRIANGLES: usize = 96_000;
/// Hard bound on unique caster mesh bytes.
pub const MAX_LOCAL_SHADOW_MESH_BYTES: usize = 8 * 1024 * 1024;
/// CPU recovery side per tile. Deliberately smaller than the GPU tile so a
/// parity test never depends on a multi-megabyte CPU depth build.
pub const CPU_LOCAL_SHADOW_TILE_SIDE: u32 = 128;
/// CPU pixel tests across all sixteen tiles before the recovery path bails out.
pub const MAX_CPU_LOCAL_SHADOW_PIXEL_TESTS: usize = 4_194_304;
/// Maximum casters the CPU recovery copies from the retained caster list.
pub const MAX_CPU_LOCAL_SHADOW_CASTERS: usize = 96;
/// Base normalized depth bias. Slope adds at most 0.002 in the shader and CPU.
pub const LOCAL_SHADOW_BASE_BIAS: f32 = 0.0016;
/// Vec4 words per light record: matrix, tile, position/range, direction/outer,
/// inner/enabled.
pub const LOCAL_SHADOW_RECORD_VECS: usize = 8;

/// One selected spot light with its tile and light-space matrix.
#[derive(Debug, Clone)]
pub struct LocalShadowLight {
    pub uuid: Uuid,
    pub slot: u32,
    pub view_projection: Mat4,
    pub position: Vec3,
    pub direction: Vec3,
    pub range: f32,
    pub inner_cos: f32,
    pub outer_cos: f32,
}

impl LocalShadowLight {
    /// Tile origin in normalized atlas coordinates: a 4 x 4 grid.
    pub fn tile_origin(slot: u32) -> [f32; 2] {
        let grid = LOCAL_SHADOW_TILE_GRID as f32;
        [
            (slot % LOCAL_SHADOW_TILE_GRID) as f32 / grid,
            ((slot / LOCAL_SHADOW_TILE_GRID) % LOCAL_SHADOW_TILE_GRID) as f32 / grid,
        ]
    }

    /// Clamps one atlas texel to the slot's tile. The shader applies the same
    /// clamp to all four PCF taps so a tap can never read a neighbouring tile.
    pub fn clamp_tile_pixel(slot: u32, x: i32, y: i32) -> (i32, i32) {
        let [origin_x, origin_y, width, height] = Self::tile_rect(slot);
        (
            x.clamp(origin_x as i32, (origin_x + width - 1) as i32),
            y.clamp(origin_y as i32, (origin_y + height - 1) as i32),
        )
    }

    /// Texel rectangle `[x, y, width, height]` for one slot.
    pub fn tile_rect(slot: u32) -> [u32; 4] {
        let [x, y] = Self::tile_origin(slot);
        [
            (x * LOCAL_SHADOW_ATLAS_SIDE as f32) as u32,
            (y * LOCAL_SHADOW_ATLAS_SIDE as f32) as u32,
            LOCAL_SHADOW_TILE_SIDE,
            LOCAL_SHADOW_TILE_SIDE,
        ]
    }

    /// Eight vec4 words consumed by the shader and the CPU sampler.
    pub fn record(&self) -> [[f32; 4]; LOCAL_SHADOW_RECORD_VECS] {
        let columns = self.view_projection.to_cols_array_2d();
        let [offset_u, offset_v] = Self::tile_origin(self.slot);
        let direction = self.direction.normalize_or_zero();
        [
            columns[0],
            columns[1],
            columns[2],
            columns[3],
            [offset_u, offset_v, 0.5, LOCAL_SHADOW_BASE_BIAS],
            [self.position.x, self.position.y, self.position.z, self.range],
            [direction.x, direction.y, direction.z, self.outer_cos],
            [self.inner_cos, 1.0, 0.0, 0.0],
        ]
    }
}

/// Retained local-shadow caster list.
///
/// This list is independent of the selected lights so a light-selection change
/// never changes packet topology. It is bounded and rebuilt only with scene
/// geometry.
#[derive(Debug, Clone)]
pub struct LocalShadowCasterFrame {
    pub casters: Vec<ShadowCaster>,
    pub content_key: u64,
    /// Cached world spheres for CPU parity culling. Built once with the
    /// retained caster list instead of scanning every mesh per frame.
    spheres: Vec<Option<(Vec3, f32)>>,
}

impl LocalShadowCasterFrame {
    pub fn new(casters: Vec<ShadowCaster>) -> Self {
        let content_key = caster_content_key(&casters);
        let spheres = casters.iter().map(caster_sphere).collect();
        Self {
            casters,
            content_key,
            spheres,
        }
    }
}

/// Stable hash of caster topology and transforms, used by the atlas
/// invalidation key and the retained packet identity.
pub fn caster_content_key(casters: &[ShadowCaster]) -> u64 {
    let mut key = 0xcbf29ce484222325u64;
    let mut mix = |value: u64| {
        key = (key ^ value).wrapping_mul(0x100000001b3);
    };
    mix(casters.len() as u64);
    for caster in casters {
        mix(Arc::as_ptr(&caster.mesh) as usize as u64);
        for value in caster.model.to_cols_array() {
            mix(value.to_bits() as u64);
        }
        if let Some(material) = &caster.material {
            mix(material.alpha_cutoff.to_bits() as u64);
            if let Some(texture) = &material.base_color_texture {
                for byte in texture.as_bytes() {
                    mix(u64::from(*byte));
                }
            }
        }
    }
    key
}

struct CpuTiles {
    side: u32,
    values: Vec<f32>,
    budget_exceeded: bool,
}

/// Frame state for the bounded local shadow atlas.
pub struct LocalShadowFrame {
    pub lights: Vec<LocalShadowLight>,
    pub atlas_side: u32,
    pub tile_side: u32,
    pub records: [[f32; 4]; 1 + MAX_LOCAL_SHADOW_LIGHTS * LOCAL_SHADOW_RECORD_VECS],
    /// Hash of the light matrices/parameters and the caster transforms.
    pub content_key: u64,
    cpu_casters: Vec<ShadowCaster>,
    cpu_tiles: OnceLock<CpuTiles>,
}

impl std::fmt::Debug for LocalShadowFrame {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LocalShadowFrame")
            .field("lights", &self.lights)
            .field("atlas_side", &self.atlas_side)
            .field("tile_side", &self.tile_side)
            .field("content_key", &self.content_key)
            .finish()
    }
}

impl LocalShadowFrame {
    pub fn is_empty(&self) -> bool {
        self.lights.is_empty()
    }

    pub fn count(&self) -> u32 {
        self.lights.len() as u32
    }

    /// Whether the bounded CPU recovery depth was built. Diagnostics only.
    pub fn cpu_ready(&self) -> bool {
        self.cpu_tiles.get().is_some()
    }

    pub fn cpu_budget_exceeded(&self) -> bool {
        self.cpu_tiles
            .get()
            .is_some_and(|tiles| tiles.budget_exceeded)
    }

    /// One-tap CPU visibility for one atlas slot.
    ///
    /// Returns one outside the authored range/cone, outside the light frustum
    /// and for back-facing samples. The tap uses the same tile mapping and
    /// slope bias as `local_shadow_visibility` in `draw.wgsl`.
    pub fn visibility(&self, slot: u32, world: Vec3, normal: Vec3) -> f32 {
        let Some(light) = self.lights.get(slot as usize) else {
            return 1.0;
        };
        let to_surface = world - light.position;
        let distance = to_surface.length();
        if distance > light.range || distance <= 0.0001 {
            return 1.0;
        }
        let direction = light.direction.normalize_or_zero();
        let cosine = (to_surface / distance).dot(direction);
        if cosine < light.outer_cos {
            return 1.0;
        }
        let clip = light.view_projection * world.extend(1.0);
        if clip.w <= 0.00001 {
            return 1.0;
        }
        let ndc = glam::Vec2::new(clip.x / clip.w, clip.y / clip.w);
        if ndc.x.abs() > 1.0 || ndc.y.abs() > 1.0 {
            return 1.0;
        }
        let reference = clip.z / clip.w;
        if !(0.0..=1.0).contains(&reference) {
            return 1.0;
        }
        let unit_normal = normal.normalize_or_zero();
        let inward = unit_normal.dot(-direction).max(0.0);
        let slope = (1.0 - inward).clamp(0.0, 1.0);
        let bias = (LOCAL_SHADOW_BASE_BIAS + slope * 0.002).clamp(0.0, 0.02);
        let compare = reference - bias;
        let tiles = self.cpu_tiles();
        if tiles.budget_exceeded || slot as usize >= self.lights.len() {
            return 1.0;
        }
        let side = tiles.side as i32;
        // Atlas rows follow the rendered image: top-left origin, y down. The
        // GPU atlas pass and this nearest tap therefore share one orientation.
        let x = ((ndc.x * 0.5 + 0.5) * side as f32)
            .floor()
            .clamp(0.0, (side - 1) as f32) as i32;
        let y = ((0.5 - ndc.y * 0.5) * side as f32)
            .floor()
            .clamp(0.0, (side - 1) as f32) as i32;
        let index = slot as usize * (side * side) as usize + y as usize * side as usize
            + x as usize;
        let depth = tiles.values.get(index).copied().unwrap_or(1.0);
        if compare <= depth {
            1.0
        } else {
            0.0
        }
    }

    fn cpu_tiles(&self) -> &CpuTiles {
        self.cpu_tiles.get_or_init(|| self.build_cpu_tiles())
    }

    /// Bounded nearest-tap recovery atlas. One document-level approximation
    /// applies: Mask casters keep their full silhouette here because the CPU
    /// path never decodes the authored cutout texture.
    fn build_cpu_tiles(&self) -> CpuTiles {
        let side = CPU_LOCAL_SHADOW_TILE_SIDE;
        let tile_pixels = (side * side) as usize;
        let mut values = vec![1.0f32; tile_pixels * self.lights.len().max(1)];
        let mut pixel_tests = 0usize;
        for (slot, light) in self.lights.iter().enumerate() {
            let base = slot * tile_pixels;
            for caster in &self.cpu_casters {
                let mvp = light.view_projection * caster.model;
                for triangle in caster.mesh.indices.chunks_exact(3) {
                    // The spot matrix is a perspective transform, so divide by
                    // w explicitly; `transform_point3` assumes an affine matrix.
                    let points = [triangle[0], triangle[1], triangle[2]].map(|index| {
                        let clip = mvp * caster.mesh.vertices[index as usize].position.extend(1.0);
                        clip.truncate() / clip.w
                    });
                    let screen = points.map(|point| {
                        Vec3::new(
                            (point.x * 0.5 + 0.5) * side as f32,
                            (0.5 - point.y * 0.5) * side as f32,
                            point.z,
                        )
                    });
                    let [a, b, c] = screen;
                    let edge = |a: Vec3, b: Vec3, x: f32, y: f32| {
                        (b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x)
                    };
                    let area = edge(a, b, c.x, c.y);
                    if area.abs() < 1e-8 {
                        continue;
                    }
                    let minimum = a.min(b).min(c).floor().max(Vec3::ZERO);
                    let maximum = a
                        .max(b)
                        .max(c)
                        .ceil()
                        .min(Vec3::splat(side as f32));
                    pixel_tests += ((maximum.x - minimum.x).max(0.0) as usize)
                        * ((maximum.y - minimum.y).max(0.0) as usize);
                    if pixel_tests > MAX_CPU_LOCAL_SHADOW_PIXEL_TESTS {
                        values.fill(1.0);
                        return CpuTiles {
                            side,
                            values,
                            budget_exceeded: true,
                        };
                    }
                    for y in minimum.y as usize..maximum.y as usize {
                        for x in minimum.x as usize..maximum.x as usize {
                            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                            let w0 = edge(b, c, px, py) / area;
                            let w1 = edge(c, a, px, py) / area;
                            let w2 = 1.0 - w0 - w1;
                            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                                continue;
                            }
                            let z = w0 * a.z + w1 * b.z + w2 * c.z;
                            if (0.0..=1.0).contains(&z) {
                                values[base + y * side as usize + x] =
                                    values[base + y * side as usize + x].min(z);
                            }
                        }
                    }
                }
            }
        }
        CpuTiles {
            side,
            values,
            budget_exceeded: false,
        }
    }
}

// The closest of the four tetrahedral directions has cosine >= 1/3.
// A 144 degree square perspective therefore covers the complete spherical
// cell, including a small guard band for filtering at the boundaries.
fn point_faces(light: &LocalShadowLight) -> Vec<LocalShadowLight> {
    let near = (light.range * 0.006).clamp(0.001, 0.05);
    let projection = Mat4::perspective_rh(144f32.to_radians(), 1., near, light.range);
    [
        Vec3::new(1.,1.,1.), Vec3::new(1.,-1.,-1.),
        Vec3::new(-1.,1.,-1.), Vec3::new(-1.,-1.,1.),
    ].into_iter().enumerate().map(|(slot, axis)| {
        let direction = axis.normalize();
        LocalShadowLight {
            slot: slot as u32,
            direction,
            view_projection: projection * Mat4::look_to_rh(light.position, direction, Vec3::Y),
            outer_cos: 0.32,
            inner_cos: 1.,
            ..light.clone()
        }
    }).collect()
}

pub(crate) fn point_face(v: Vec3) -> u32 {
    let scores = [v.x+v.y+v.z, v.x-v.y-v.z, -v.x+v.y-v.z, -v.x-v.y+v.z];
    let mut slot = 0;
    for i in 1..4 {
        if scores[i] > scores[slot] { slot = i; }
    }
    slot as u32
}

/// Pack shadowed lights into the atlas by influence. A point light consumes
/// four tetrahedral tiles; a spot consumes one. UUID breaks ties.
pub fn select_local_shadow_lights(
    scene: &SceneGraph,
    camera: Vec3,
    frustum: &Frustum,
) -> Vec<LocalShadowLight> {
    struct Candidate {
        uuid: Uuid,
        point: bool,
        influence: f32,
        light: LocalShadowLight,
    }

    let mut candidates = Vec::new();
    for (id, node) in scene.iter() {
        let Some(light) = node.light.as_ref() else {
            continue;
        };
        if !light.enabled
            || light.baked
            || !light.casts_shadows
            || light.intensity <= 0.0
            || light.range <= 0.05
            || light.range > LOCAL_SHADOW_MAX_RANGE
        {
            continue;
        }
        let world = scene.world_matrix(id);
        let position = world.transform_point3(Vec3::ZERO);
        let direction = -world.z_axis.truncate().normalize_or_zero();
        if !position.is_finite() || direction.length_squared() <= 1e-8 {
            continue;
        }
        if !frustum.intersects_sphere(position, light.range.max(0.5)) {
            continue;
        }
        let distance = position.distance(camera);
        let camera_priority = if distance <= light.range { 2.0 } else { 1.0 };
        let influence =
            light.intensity * light.range / (1.0 + distance * distance) * camera_priority;
        if !influence.is_finite() {
            continue;
        }
        let outer = light.outer_cone_degrees.to_radians();
        let inner = light.inner_cone_degrees.to_radians();
        let fov = (outer * 2.0 + 4f32.to_radians()).clamp(10f32.to_radians(), 170f32.to_radians());
        let near = (light.range * 0.02).max(0.05);
        let far = light.range.max(near + 0.01);
        let up = if direction.y.abs() > 0.95 {
            Vec3::Z
        } else {
            Vec3::Y
        };
        let view = Mat4::look_to_rh(position, direction, up);
        let projection = Mat4::perspective_rh(fov, 1.0, near, far);
        candidates.push(Candidate {
            point: light.kind == LightKind::Point,
            uuid: node.uuid,
            influence,
            light: LocalShadowLight {
                uuid: node.uuid,
                slot: 0,
                view_projection: projection * view,
                position,
                direction,
                range: light.range,
                inner_cos: inner.cos(),
                outer_cos: outer.cos(),
            },
        });
    }
    candidates.sort_by(|a, b| {
        b.influence
            .total_cmp(&a.influence)
            .then_with(|| a.uuid.cmp(&b.uuid))
    });
    let mut selected = Vec::new();
    let mut slot = 0u32;
    for candidate in candidates {
        if candidate.point {
            if slot + 4 > MAX_LOCAL_SHADOW_LIGHTS as u32 {
                continue;
            }
            for mut face in point_faces(&candidate.light) {
                face.slot = slot;
                selected.push(face);
                slot += 1;
            }
        } else if slot < MAX_LOCAL_SHADOW_LIGHTS as u32 {
            let mut light = candidate.light;
            light.slot = slot;
            selected.push(light);
            slot += 1;
        }
        if slot >= MAX_LOCAL_SHADOW_LIGHTS as u32 {
            break;
        }
    }
    selected
}

/// Build the frame records and bounded CPU recovery casters.
pub fn build_local_shadow_frame(
    lights: Vec<LocalShadowLight>,
    caster_frame: &LocalShadowCasterFrame,
) -> LocalShadowFrame {
    let lights: Vec<LocalShadowLight> = lights
        .into_iter()
        .take(MAX_LOCAL_SHADOW_LIGHTS)
        .enumerate()
        .map(|(slot, mut light)| {
            light.slot = slot as u32;
            light
        })
        .collect();
    let mut records =
        [[0.0f32; 4]; 1 + MAX_LOCAL_SHADOW_LIGHTS * LOCAL_SHADOW_RECORD_VECS];
    records[0] = [
        lights.len() as f32,
        LOCAL_SHADOW_ATLAS_SIDE as f32,
        LOCAL_SHADOW_TILE_SIDE as f32,
        LOCAL_SHADOW_PCF_TAPS as f32,
    ];
    let mut key = 0xcbf29ce484222325u64;
    let mut mix = |value: u64| {
        key = (key ^ value).wrapping_mul(0x100000001b3);
    };
    mix(caster_frame.content_key);
    for light in &lights {
        let record = light.record();
        let base = 1 + light.slot as usize * LOCAL_SHADOW_RECORD_VECS;
        records[base..base + LOCAL_SHADOW_RECORD_VECS].copy_from_slice(&record);
        mix(light.uuid.as_u128() as u64);
        mix((light.uuid.as_u128() >> 64) as u64);
        for row in record {
            for value in row {
                mix(value.to_bits() as u64);
            }
        }
    }
    let mut cpu_casters = Vec::new();
    for (caster, sphere) in caster_frame.casters.iter().zip(&caster_frame.spheres) {
        if cpu_casters.len() >= MAX_CPU_LOCAL_SHADOW_CASTERS {
            break;
        }
        let Some((center, radius)) = sphere else {
            continue;
        };
        if lights
            .iter()
            .any(|light| caster_intersects_light(*center, *radius, light))
        {
            cpu_casters.push(caster.clone());
        }
    }
    LocalShadowFrame {
        lights,
        atlas_side: LOCAL_SHADOW_ATLAS_SIDE,
        tile_side: LOCAL_SHADOW_TILE_SIDE,
        records,
        content_key: key,
        cpu_casters,
        cpu_tiles: OnceLock::new(),
    }
}

fn caster_sphere(caster: &ShadowCaster) -> Option<(Vec3, f32)> {
    let vertices = &caster.mesh.vertices;
    if vertices.is_empty() {
        return None;
    }
    let mut minimum = Vec3::splat(f32::INFINITY);
    let mut maximum = Vec3::splat(f32::NEG_INFINITY);
    for vertex in vertices {
        let position = vertex.position;
        minimum = minimum.min(position);
        maximum = maximum.max(position);
    }
    if !minimum.is_finite() || !maximum.is_finite() {
        return None;
    }
    let local_center = (minimum + maximum) * 0.5;
    let local_radius = (maximum - minimum).length() * 0.5;
    let scale = caster
        .model
        .x_axis
        .truncate()
        .length()
        .max(caster.model.y_axis.truncate().length())
        .max(caster.model.z_axis.truncate().length());
    Some((caster.model.transform_point3(local_center), local_radius * scale))
}

fn caster_intersects_light(center: Vec3, radius: f32, light: &LocalShadowLight) -> bool {
    let to_center = center - light.position;
    let distance = to_center.length();
    if distance - radius > light.range {
        return false;
    }
    if distance <= radius {
        return true;
    }
    let cosine = (to_center / distance).dot(light.direction.normalize_or_zero());
    let angle = cosine.clamp(-1.0, 1.0).acos();
    let limit = light
        .outer_cos
        .clamp(-1.0, 1.0)
        .acos()
        .max(0.0)
        + (radius / distance).clamp(0.0, 1.0).asin();
    angle <= limit
}

#[cfg(test)]
mod local_shadow_tests {
    use super::*;
    use crate::api_graphic_basic::mesh::{BasicMesh, BasicVertex};
    use crate::camera::Camera;
    use crate::math::frustum::Frustum;
    use crate::shadow_frame::ShadowCasterMaterial;
    use raf_core::scene::{LightKind, Primitive, SceneLight, SceneGraph};
    use std::sync::Arc;

    fn camera() -> Camera {
        Camera::default()
    }

    fn spot(scene: &mut SceneGraph, name: &str, position: Vec3, range: f32, casts: bool) -> raf_core::scene::SceneNodeId {
        let id = scene.add_root(name);
        let node = scene.get_mut(id).expect("light node");
        node.position = position;
        // Look straight down so the authored -Z spot axis points at the floor.
        // Scene rotations are Euler degrees in YXZ order.
        node.rotation = Vec3::new(-90.0, 0.0, 0.0);
        node.light = Some(SceneLight {
            kind: LightKind::Spot,
            range,
            intensity: 4.0,
            outer_cone_degrees: 60.0,
            inner_cone_degrees: 30.0,
            casts_shadows: casts,
            ..SceneLight::default()
        });
        id
    }

    fn frustum() -> Frustum {
        let camera = camera();
        Frustum::from_matrix(&camera.view_projection(128.0, 128.0))
    }

    #[test]
    fn default_lights_do_not_cast_local_shadows() {
        let mut scene = SceneGraph::new();
        spot(&mut scene, "Spot", Vec3::new(0.0, 4.0, 0.0), 12.0, false);
        let lights = select_local_shadow_lights(&scene, Camera::default().position, &frustum());
        assert!(lights.is_empty());
    }

    #[test]
    fn strongest_spots_receive_deterministic_slots() {
        let mut scene = SceneGraph::new();
        let mut expected = Vec::new();
        for index in 0..20 {
            let id = spot(
                &mut scene,
                &format!("Spot {index}"),
                Vec3::new(index as f32 - 9.5, 4.0, 0.0),
                10.0 + index as f32,
                index >= 4,
            );
            if index >= 4 {
                expected.push(scene.get(id).unwrap().uuid);
            }
        }
        let first = select_local_shadow_lights(&scene, Camera::default().position, &frustum());
        let second = select_local_shadow_lights(&scene, Camera::default().position, &frustum());
        assert_eq!(first.len(), MAX_LOCAL_SHADOW_LIGHTS);
        assert_eq!(
            first.iter().map(|light| light.uuid).collect::<Vec<_>>(),
            second.iter().map(|light| light.uuid).collect::<Vec<_>>()
        );
        let mut selected: Vec<_> = first.iter().map(|light| light.uuid).collect();
        selected.sort();
        expected.sort();
        assert_eq!(selected, expected);
        for (slot, light) in first.iter().enumerate() {
            assert_eq!(light.slot, slot as u32);
            assert!(light.uuid != Uuid::nil());
        }
    }

    #[test]
    fn point_shadow_covers_all_directions_and_stays_in_four_tiles() {
        let mut scene = SceneGraph::new();
        let id = spot(&mut scene, "Point", Vec3::new(0., 2., 0.), 16., true);
        scene.get_mut(id).unwrap().light.as_mut().unwrap().kind = LightKind::Point;
        let faces = select_local_shadow_lights(&scene, Camera::default().position, &frustum());
        assert_eq!(faces.len(), 4);
        for i in -5..=5 {
            for j in -5..=5 {
                for k in -5..=5 {
                    let v = Vec3::new(i as f32,j as f32,k as f32).normalize_or_zero();
                    if v == Vec3::ZERO { continue; }
                    let face = &faces[point_face(v) as usize];
                    let xy = face.view_projection.project_point3(face.position+v).truncate();
                    assert!(v.dot(face.direction) >= face.outer_cos && xy.abs().max_element() <= 1.);
                }
            }
        }
    }

    #[test]
    fn atlas_tiles_are_disjoint_and_inside_the_fixed_image() {
        let mut rects: Vec<[u32; 4]> = Vec::new();
        for slot in 0..MAX_LOCAL_SHADOW_LIGHTS as u32 {
            let [x, y, width, height] = LocalShadowLight::tile_rect(slot);
            assert_eq!(width, LOCAL_SHADOW_TILE_SIDE);
            assert_eq!(height, LOCAL_SHADOW_TILE_SIDE);
            assert!(x + width <= LOCAL_SHADOW_ATLAS_SIDE);
            assert!(y + height <= LOCAL_SHADOW_ATLAS_SIDE);
            for previous in &rects {
                let overlap_x = x < previous[0] + previous[2] && previous[0] < x + width;
                let overlap_y = y < previous[1] + previous[3] && previous[1] < y + height;
                assert!(!(overlap_x && overlap_y), "slot {slot} overlaps");
            }
            rects.push([x, y, width, height]);
        }
        assert_eq!(rects.len(), MAX_LOCAL_SHADOW_LIGHTS);
    }

    fn single_spot_frame(casts: bool) -> (LocalShadowFrame, Vec3, Vec3) {
        let mut scene = SceneGraph::new();
        let ground = scene.add_root_with_primitive("Ground", Primitive::Plane);
        scene.get_mut(ground).unwrap().casts_shadows = false;
        let caster = scene.add_root_with_primitive("Caster", Primitive::Cube);
        scene.get_mut(caster).unwrap().position = Vec3::new(0.0, 1.0, 0.0);
        scene.get_mut(caster).unwrap().scale = Vec3::splat(2.0);
        spot(&mut scene, "Spot", Vec3::new(0.0, 5.0, 0.0), 12.0, casts);
        let lights = select_local_shadow_lights(&scene, Camera::default().position, &frustum());
        let caster_mesh: Arc<BasicMesh> = Arc::new(BasicMesh::new(
            vec![
                BasicVertex {
                    position: Vec3::new(-1.0, 0.0, -1.0),
                    ..BasicVertex::default()
                },
                BasicVertex {
                    position: Vec3::new(1.0, 0.0, -1.0),
                    ..BasicVertex::default()
                },
                BasicVertex {
                    position: Vec3::new(0.0, 0.0, 2.0),
                    ..BasicVertex::default()
                },
            ],
            vec![0, 1, 2],
        ));
        let world = scene.world_matrix(caster);
        let casters = vec![ShadowCaster {
            mesh: caster_mesh,
            model: world,
            material: None,
        }];
        let caster_frame = LocalShadowCasterFrame::new(casters);
        (
            build_local_shadow_frame(lights, &caster_frame),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::Y,
        )
    }

    #[test]
    fn range_and_cone_reject_samples_outside_the_spot() {
        let (frame, inside, normal) = single_spot_frame(true);
        assert_eq!(frame.count(), 1);
        let first = frame.lights[0].clone();
        // Inside the cone and range, directly under the caster.
        assert!(frame.visibility(0, inside, normal) <= 1.0);
        // Beyond the authored range is fully lit even if the atlas has depth.
        let outside_range = first.position + first.direction * (first.range + 3.0);
        assert_eq!(frame.visibility(0, outside_range, normal), 1.0);
        // A point behind the light is outside the cone.
        let behind = first.position - first.direction * 4.0 + Vec3::X;
        assert_eq!(frame.visibility(0, behind, normal), 1.0);
        // No slot beyond the selected count.
        assert_eq!(frame.visibility(3, inside, normal), 1.0);
    }

    #[test]
    fn cpu_recovery_shadows_the_plane_under_a_cube_caster() {
        let (frame, inside, normal) = single_spot_frame(true);
        let before = frame.visibility(0, inside, normal);
        assert!(frame.cpu_ready());
        assert!(!frame.cpu_budget_exceeded());
        // The caster sits between the spot and the origin, so the one-tap CPU
        // sample must be occluded while a point beside the cone stays lit.
        assert!(before < 0.5);
        let to_the_side = Vec3::new(8.0, 0.0, 0.0);
        assert_eq!(frame.visibility(0, to_the_side, normal), 1.0);
    }

    #[test]
    fn mask_casters_keep_their_cutoff_in_the_retained_list() {
        let (frame, _, _) = single_spot_frame(true);
        let casters = frame.cpu_casters;
        assert_eq!(casters.len(), 1);
        let material = ShadowCasterMaterial {
            alpha_cutoff: 0.35,
            base_color_texture: Some(Arc::from("generated/leaves.png")),
        };
        let with_mask = ShadowCaster {
            material: Some(material.clone()),
            ..casters[0].clone()
        };
        let plain = caster_content_key(&casters);
        let masked = caster_content_key(&[with_mask]);
        assert_ne!(plain, masked);
    }

    #[test]
    fn pcf_tap_budget_matches_the_shader_constant() {
        assert_eq!(LOCAL_SHADOW_PCF_TAPS, raf_agb::LOCAL_SHADOW_PCF_TAPS);
        assert_eq!(
            LOCAL_SHADOW_RECORD_VECS,
            raf_agb::LOCAL_SHADOW_VECS_PER_LIGHT as usize
        );
        let (frame, _, _) = single_spot_frame(true);
        assert_eq!(frame.records[0][3], LOCAL_SHADOW_PCF_TAPS as f32);
        assert_eq!(frame.records[0][1], LOCAL_SHADOW_ATLAS_SIDE as f32);
        assert_eq!(frame.records[0][2], LOCAL_SHADOW_TILE_SIDE as f32);
        // Every PCF corner stays inside the owning tile.
        for slot in 0..MAX_LOCAL_SHADOW_LIGHTS as u32 {
            let [x, y, width, height] = LocalShadowLight::tile_rect(slot);
            assert_eq!(
                LocalShadowLight::clamp_tile_pixel(slot, -100, -100),
                (x as i32, y as i32)
            );
            assert_eq!(
                LocalShadowLight::clamp_tile_pixel(slot, 10_000, 10_000),
                ((x + width - 1) as i32, (y + height - 1) as i32)
            );
        }
    }

    #[test]
    fn scene_and_shadow_sources_validate_with_the_atlas_bindings() {
        let module = naga::front::wgsl::parse_str(raf_agb::SHADER)
            .expect("scene shader with local atlas must parse");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("scene shader with local atlas must validate");
        let combined = format!("{}{}", raf_agb::SHADER, raf_agb::SHADOW_SHADER);
        let module = naga::front::wgsl::parse_str(&combined)
            .expect("shadow shader with local caster entries must parse");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("shadow shader with local caster entries must validate");
    }

    #[test]
    fn entity_light_cpu_shading_consumes_the_same_atlas_slot() {
        let (frame, inside, normal) = single_spot_frame(true);
        let light = frame.lights[0].clone();
        let mut entities = crate::entity_lights_frame::EntityLightFrame::default();
        entities.count = 1;
        entities.words[0] = [light.position.x, light.position.y, light.position.z, light.range];
        entities.words[1] = [1.0, 1.0, 1.0, 3.0];
        entities.words[2] = [light.direction.x, light.direction.y, light.direction.z, 1.0];
        entities.words[3] = [light.inner_cos, light.outer_cos, 2.0, 1.0];
        entities.local_shadows = Some(Arc::new(frame));
        let shadowed = entities.shade(normal, inside);
        entities.local_shadows = None;
        let unshadowed = entities.shade(normal, inside);
        assert!(shadowed < unshadowed, "CPU raster shading must sample the atlas");
        assert!(shadowed >= 0.0);
    }

    #[test]
    fn sun_and_local_shadows_coexist_and_local_survives_without_sun() {
        let (mut scene, _, _) = crate::shadow_frame::tests::fixture();
        let spot = spot(&mut scene, "Local Spot", Vec3::new(2.0, 5.0, 2.0), 10.0, true);
        scene.get_mut(spot).unwrap().rotation = Vec3::new(-90.0, 0.0, 0.0);
        let mut renderer = crate::scene_renderer::SceneRenderer::new(128, 128);
        let frame = crate::shadow_frame::tests::frame(&mut renderer, &scene);
        assert!(frame.commands.shadows.is_some(), "sun shadows must remain");
        assert!(
            frame.commands.local_shadows.is_some(),
            "local shadows must coexist with the sun map"
        );
        assert!(frame.commands.local_shadow_casters.is_some());

        let mut environment = scene.environment().clone();
        environment.sun.enabled = false;
        scene.set_environment(environment);
        let frame = crate::shadow_frame::tests::frame(&mut renderer, &scene);
        assert!(frame.commands.shadows.is_none());
        assert!(
            frame.commands.local_shadows.is_some(),
            "local shadows must not depend on the sun pass"
        );
    }
}
