//! Backend-neutral navigation contracts shared by every script tier.
//!
//! The script layer never mutates a navmesh directly. It validates script
//! arguments, converts the current scene into a bounded triangle soup and
//! forwards compact requests to a host implementation (`NavigationHost`).
//! `raf_runtime::navigation::RuntimeNavigation` is the runtime implementation;
//! tests can provide a small deterministic host without a renderer.

use std::sync::Mutex;

use glam::{Mat4, Vec3};
use raf_core::scene::{Primitive, SceneGraph};
use raf_navigation::{
    bake, AgentProfile, BakeSettings, NavDataSet, NavProfileId, NavSourceGeometry, PathOptions,
    PathStatus,
};
use uuid::Uuid;

/// Default agent profile id used by the script-facing convenience functions.
pub const NAV_DEFAULT_PROFILE: NavProfileId = NavProfileId(0);
/// Hard output cap for one path returned to a script.
pub const NAV_MAX_PATH_POINTS: usize = 512;
/// Hard cap on scene nodes converted into navigation geometry.
pub const NAV_MAX_SOURCE_NODES: usize = 2048;
/// Hard cap on navigation source vertices for one script bake.
pub const NAV_MAX_SOURCE_VERTICES: usize = 262_144;
/// Hard cap on navigation source triangles for one script bake.
pub const NAV_MAX_SOURCE_TRIANGLES: usize = 262_144;
/// Runtime crowd budget exposed to scripts.
pub const NAV_MAX_CROWD_AGENTS: usize = 128;
/// Runtime traffic budget exposed to scripts.
pub const NAV_MAX_TRAFFIC_AGENTS: usize = 128;

/// Validated bake sizing supplied by a script.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavBakeSettings {
    pub cell_size: f32,
    pub tile_size: f32,
}

impl Default for NavBakeSettings {
    fn default() -> Self {
        Self {
            cell_size: 0.4,
            tile_size: 16.0,
        }
    }
}

/// Where the installed navigation data came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavBakeSource {
    #[default]
    Baked,
    Persisted,
}

impl NavBakeSource {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Baked => "baked",
            Self::Persisted => "persisted",
        }
    }
}

/// Compact result of a bake request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavBakeInfo {
    pub profiles: usize,
    pub tiles: usize,
    pub polygons: usize,
    pub revision: u64,
    pub warnings: Vec<String>,
    pub source: NavBakeSource,
    /// Payload hash for persisted assets, or a scene fingerprint for the
    /// scene-only editor host. Empty when the host has no hash.
    pub hash: String,
    /// Project-relative `.rafnav` reference when the data came from an asset.
    pub asset_path: Option<String>,
    pub bytes: usize,
}

/// Path status reduced to stable, serializable fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavPathStatus {
    Complete,
    Partial,
    Failed,
}

impl NavPathStatus {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Partial => "partial",
            Self::Failed => "failed",
        }
    }
}

/// One path returned to a script. Points are already bounded by the caller.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavPathInfo {
    pub status: Option<NavPathStatus>,
    pub points: Vec<Vec3>,
    pub length: f32,
    pub expanded: u32,
    pub revision: u64,
}

/// Nearest navmesh point for a world position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavNearestInfo {
    pub position: Vec3,
    pub distance: f32,
    pub poly: raf_navigation::PolyRef,
}

/// Sampled navigation state at a world position.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NavSampleInfo {
    pub position: Vec3,
    pub walkable: bool,
    pub cost: Option<f32>,
    pub direction: Vec3,
}

/// Host-side navigation operations used by scripts.
///
/// Implementations must keep their own hard budgets. The script layer only
/// guarantees argument sanity and finite values before forwarding a request.
pub trait NavigationHost {
    fn nav_bake(
        &self,
        geometry: &NavSourceGeometry,
        settings: NavBakeSettings,
    ) -> Result<NavBakeInfo, String>;

    fn nav_path(
        &self,
        profile: NavProfileId,
        start: Vec3,
        goal: Vec3,
        max_points: usize,
    ) -> Result<NavPathInfo, String>;

    fn nav_nearest(
        &self,
        profile: NavProfileId,
        point: Vec3,
        max_distance: f32,
    ) -> Result<Option<NavNearestInfo>, String>;

    fn nav_sample(
        &self,
        profile: NavProfileId,
        point: Vec3,
    ) -> Result<Option<NavSampleInfo>, String>;

    fn crowd_spawn(
        &self,
        profile: NavProfileId,
        position: Vec3,
        target: Option<Vec3>,
    ) -> Result<u64, String>;

    fn crowd_set_target(&self, agent: u64, target: Vec3) -> Result<bool, String>;

    // --- Crowd/entity binding ----------------------------------------------
    // A bound agent drives one scene entity each fixed tick (position copied
    // from the crowd snapshot, yaw from velocity). Hosts without a live
    // simulation keep the explicit unavailable error; the defaults below
    // return it so existing implementations keep compiling unchanged.
    // `entity` is the stable `SceneNode.uuid` of the driven node.

    fn crowd_bind(&self, _agent: u64, _entity: Uuid) -> Result<bool, String> {
        Err(unavailable_error("crowd_bind"))
    }

    fn crowd_unbind(&self, _agent: u64) -> Result<bool, String> {
        Err(unavailable_error("crowd_unbind"))
    }

    fn crowd_bound_entity(&self, _agent: u64) -> Result<Option<Uuid>, String> {
        Err(unavailable_error("crowd_bound_entity"))
    }

    fn crowd_get_position(&self, _agent: u64) -> Result<Option<Vec3>, String> {
        Err(unavailable_error("crowd_get_position"))
    }

    /// Stable state slug (`idle`/`walking`/`blocked`/`arrived`) from the
    /// host crowd snapshot, or `None` when the agent does not exist.
    fn crowd_get_state(&self, _agent: u64) -> Result<Option<String>, String> {
        Err(unavailable_error("crowd_get_state"))
    }

    fn crowd_set_speed(&self, _agent: u64, _speed: f32) -> Result<bool, String> {
        Err(unavailable_error("crowd_set_speed"))
    }

    fn crowd_remove(&self, _agent: u64) -> Result<bool, String> {
        Err(unavailable_error("crowd_remove"))
    }

    fn traffic_spawn(&self, lane: u32, distance: f32, speed: f32) -> Result<u64, String>;

    fn traffic_request_crossing(&self, crossing: u32) -> Result<bool, String>;

    // --- Traffic authoring -------------------------------------------------
    // Hosts that own a full `TrafficSim` persist these edits in the authored
    // lane graph. Scene-only hosts return an explicit unavailable error.

    fn traffic_lane_create(
        &self,
        points: Vec<Vec3>,
        width: f32,
        speed_limit: f32,
    ) -> Result<u32, String>;

    fn traffic_lane_update(
        &self,
        lane: u32,
        points: Option<Vec<Vec3>>,
        width: Option<f32>,
        speed_limit: Option<f32>,
    ) -> Result<bool, String>;

    fn traffic_lane_connect(&self, from: u32, to: u32, stop_line: f32) -> Result<bool, String>;

    fn traffic_signal_create(
        &self,
        green_lanes: Vec<u32>,
        green: f32,
        yellow: f32,
        all_red: f32,
        pedestrian: f32,
        crossing: Option<u32>,
    ) -> Result<u32, String>;

    fn traffic_signal_set_phase(&self, signal: u32, phase: usize) -> Result<bool, String>;

    fn traffic_signal_set_duration(
        &self,
        signal: u32,
        phase: usize,
        duration: f32,
    ) -> Result<bool, String>;

    fn traffic_crossing_create(
        &self,
        position: Vec3,
        width: f32,
        length: f32,
        signal: Option<u32>,
    ) -> Result<u32, String>;

    fn traffic_crossing_set_signal(
        &self,
        crossing: u32,
        signal: Option<u32>,
    ) -> Result<bool, String>;
}

#[derive(Debug, Default)]
struct SceneNavigationState {
    data: Option<NavDataSet>,
    signature: u64,
}

/// Bounded scene-only navigation host used by editor `script.run`.
///
/// It bakes the cloned scene geometry on explicit `nav_bake`, caches the result
/// by geometry/settings signature and answers path/nearest/sample queries.
/// Crowd and traffic simulation are intentionally unavailable because the
/// editor command runs on a cloned scene outside Play; those calls return an
/// explicit error instead of pretending to simulate.
#[derive(Debug, Default)]
pub struct SceneNavigationHost {
    state: Mutex<SceneNavigationState>,
}

impl SceneNavigationHost {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_baked(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .data
            .as_ref()
            .is_some_and(|data| !data.is_empty())
    }

    pub fn tile_count(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .data
            .as_ref()
            .map(NavDataSet::tile_count)
            .unwrap_or(0)
    }

    /// Drops the cached bake. The next `nav_bake` re-bakes the scene.
    pub fn invalidate(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.data = None;
        state.signature = 0;
    }

    fn with_data<T>(&self, f: impl FnOnce(&NavDataSet) -> T) -> Option<T> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.data.as_ref().map(f)
    }
}

fn scene_signature(geometry: &NavSourceGeometry, settings: NavBakeSettings) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut mix = |value: u64| {
        hash ^= value;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    };
    mix(geometry.vertices.len() as u64);
    for vertex in &geometry.vertices {
        mix(u64::from(vertex.x.to_bits()));
        mix(u64::from(vertex.y.to_bits()));
        mix(u64::from(vertex.z.to_bits()));
    }
    mix(geometry.triangles.len() as u64);
    for triangle in &geometry.triangles {
        mix(u64::from(triangle.indices[0]));
        mix(u64::from(triangle.indices[1]));
        mix(u64::from(triangle.indices[2]));
        mix(u64::from(triangle.area_id));
    }
    mix(u64::from(settings.cell_size.to_bits()));
    mix(u64::from(settings.tile_size.to_bits()));
    hash
}

fn scene_nav_info(data: &NavDataSet, signature: u64) -> NavBakeInfo {
    NavBakeInfo {
        profiles: data.profile_count(),
        tiles: data.tile_count(),
        polygons: data.polygon_count(),
        revision: data
            .meshes
            .iter()
            .map(|mesh| mesh.revision)
            .max()
            .unwrap_or(0),
        warnings: data.warnings.iter().take(16).cloned().collect(),
        source: NavBakeSource::Baked,
        hash: format!("scene:{signature:016x}"),
        asset_path: None,
        bytes: 0,
    }
}

fn unavailable_error(operation: &str) -> String {
    format!(
        "{operation} is unavailable in the editor scene-only navigation host; \
         use Play or attach a runtime navigation host for crowd and traffic simulation"
    )
}

impl NavigationHost for SceneNavigationHost {
    fn nav_bake(
        &self,
        geometry: &NavSourceGeometry,
        settings: NavBakeSettings,
    ) -> Result<NavBakeInfo, String> {
        if geometry.is_empty() {
            return Err("navigation geometry is empty".into());
        }
        let signature = scene_signature(geometry, settings);
        {
            let state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(data) = state.data.as_ref().filter(|_| state.signature == signature) {
                return Ok(scene_nav_info(data, signature));
            }
        }
        let bake_settings = BakeSettings::new(settings.cell_size, settings.tile_size);
        let profile = AgentProfile::humanoid(NAV_DEFAULT_PROFILE);
        let data = bake(
            &bake_settings,
            std::slice::from_ref(&profile),
            geometry,
            &[],
        )
        .map_err(|error| error.to_string())?;
        let info = scene_nav_info(&data, signature);
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.data = Some(data);
        state.signature = signature;
        Ok(info)
    }

    fn nav_path(
        &self,
        profile: NavProfileId,
        start: Vec3,
        goal: Vec3,
        max_points: usize,
    ) -> Result<NavPathInfo, String> {
        let options = PathOptions {
            allow_partial: true,
            smooth: true,
            max_expansions: 32_768,
            ..PathOptions::default()
        };
        let path = self
            .with_data(|data| {
                data.mesh(profile)
                    .map(|mesh| mesh.find_path_with(start, goal, &options))
            })
            .flatten()
            .ok_or_else(|| {
                format!(
                    "navigation profile {} is not baked in this editor script run; call nav_bake first",
                    profile.0
                )
            })?;
        let status = match path.status {
            PathStatus::Complete => NavPathStatus::Complete,
            PathStatus::Partial => NavPathStatus::Partial,
            PathStatus::Failed => NavPathStatus::Failed,
        };
        Ok(NavPathInfo {
            status: Some(status),
            points: path
                .points
                .iter()
                .take(max_points.clamp(1, NAV_MAX_PATH_POINTS))
                .map(|point| point.position)
                .collect(),
            length: path.length,
            expanded: path.expanded,
            revision: path.revision,
        })
    }

    fn nav_nearest(
        &self,
        profile: NavProfileId,
        point: Vec3,
        max_distance: f32,
    ) -> Result<Option<NavNearestInfo>, String> {
        Ok(self
            .with_data(|data| {
                data.mesh(profile)
                    .and_then(|mesh| mesh.nearest_point(point, max_distance))
            })
            .flatten()
            .map(|nearest| NavNearestInfo {
                position: nearest.position,
                distance: nearest.distance,
                poly: nearest.poly,
            }))
    }

    fn nav_sample(
        &self,
        profile: NavProfileId,
        point: Vec3,
    ) -> Result<Option<NavSampleInfo>, String> {
        Ok(self
            .with_data(|data| {
                data.mesh(profile)
                    .map(|mesh| mesh.nearest_point(point, 4.0))
            })
            .flatten()
            .map(|nearest| NavSampleInfo {
                position: nearest.as_ref().map_or(point, |value| value.position),
                walkable: nearest.is_some(),
                cost: None,
                direction: Vec3::ZERO,
            }))
    }

    fn crowd_spawn(
        &self,
        _profile: NavProfileId,
        _position: Vec3,
        _target: Option<Vec3>,
    ) -> Result<u64, String> {
        Err(unavailable_error("crowd_spawn"))
    }

    fn crowd_set_target(&self, _agent: u64, _target: Vec3) -> Result<bool, String> {
        Err(unavailable_error("crowd_set_target"))
    }

    fn crowd_bind(&self, _agent: u64, _entity: Uuid) -> Result<bool, String> {
        Err(unavailable_error("crowd_bind"))
    }

    fn crowd_unbind(&self, _agent: u64) -> Result<bool, String> {
        Err(unavailable_error("crowd_unbind"))
    }

    fn crowd_bound_entity(&self, _agent: u64) -> Result<Option<Uuid>, String> {
        Err(unavailable_error("crowd_bound_entity"))
    }

    fn crowd_get_position(&self, _agent: u64) -> Result<Option<Vec3>, String> {
        Err(unavailable_error("crowd_get_position"))
    }

    fn crowd_get_state(&self, _agent: u64) -> Result<Option<String>, String> {
        Err(unavailable_error("crowd_get_state"))
    }

    fn crowd_set_speed(&self, _agent: u64, _speed: f32) -> Result<bool, String> {
        Err(unavailable_error("crowd_set_speed"))
    }

    fn crowd_remove(&self, _agent: u64) -> Result<bool, String> {
        Err(unavailable_error("crowd_remove"))
    }

    fn traffic_spawn(&self, _lane: u32, _distance: f32, _speed: f32) -> Result<u64, String> {
        Err(unavailable_error("traffic_spawn"))
    }

    fn traffic_request_crossing(&self, _crossing: u32) -> Result<bool, String> {
        Err(unavailable_error("traffic_request_crossing"))
    }

    fn traffic_lane_create(
        &self,
        _points: Vec<Vec3>,
        _width: f32,
        _speed_limit: f32,
    ) -> Result<u32, String> {
        Err(unavailable_error("traffic_lane_create"))
    }

    fn traffic_lane_update(
        &self,
        _lane: u32,
        _points: Option<Vec<Vec3>>,
        _width: Option<f32>,
        _speed_limit: Option<f32>,
    ) -> Result<bool, String> {
        Err(unavailable_error("traffic_lane_update"))
    }

    fn traffic_lane_connect(&self, _from: u32, _to: u32, _stop_line: f32) -> Result<bool, String> {
        Err(unavailable_error("traffic_lane_connect"))
    }

    fn traffic_signal_create(
        &self,
        _green_lanes: Vec<u32>,
        _green: f32,
        _yellow: f32,
        _all_red: f32,
        _pedestrian: f32,
        _crossing: Option<u32>,
    ) -> Result<u32, String> {
        Err(unavailable_error("traffic_signal_create"))
    }

    fn traffic_signal_set_phase(&self, _signal: u32, _phase: usize) -> Result<bool, String> {
        Err(unavailable_error("traffic_signal_set_phase"))
    }

    fn traffic_signal_set_duration(
        &self,
        _signal: u32,
        _phase: usize,
        _duration: f32,
    ) -> Result<bool, String> {
        Err(unavailable_error("traffic_signal_set_duration"))
    }

    fn traffic_crossing_create(
        &self,
        _position: Vec3,
        _width: f32,
        _length: f32,
        _signal: Option<u32>,
    ) -> Result<u32, String> {
        Err(unavailable_error("traffic_crossing_create"))
    }

    fn traffic_crossing_set_signal(
        &self,
        _crossing: u32,
        _signal: Option<u32>,
    ) -> Result<bool, String> {
        Err(unavailable_error("traffic_crossing_set_signal"))
    }
}

/// Bounded triangle soup derived from the live scene.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneNavigationGeometry {
    pub geometry: NavSourceGeometry,
    pub node_count: usize,
    pub warnings: Vec<String>,
}

const MAX_GEOMETRY_WARNINGS: usize = 16;

fn warn(warnings: &mut Vec<String>, message: impl Into<String>) {
    if warnings.len() < MAX_GEOMETRY_WARNINGS {
        warnings.push(message.into());
    }
}

fn local_quad(geometry: &mut NavSourceGeometry, world: Mat4, flip: bool, quad: [Vec3; 4]) -> bool {
    if geometry.vertices.len() + 4 > NAV_MAX_SOURCE_VERTICES
        || geometry.triangles.len() + 2 > NAV_MAX_SOURCE_TRIANGLES
    {
        return false;
    }
    let p: Vec<Vec3> = quad
        .iter()
        .map(|point| world.transform_point3(*point))
        .collect();
    let i0 = geometry.push_vertex(p[0]);
    let i1 = geometry.push_vertex(p[1]);
    let i2 = geometry.push_vertex(p[2]);
    let i3 = geometry.push_vertex(p[3]);
    if flip {
        geometry.push_triangle(i0, i2, i1);
        geometry.push_triangle(i0, i3, i2);
    } else {
        geometry.push_triangle(i0, i1, i2);
        geometry.push_triangle(i0, i2, i3);
    }
    true
}

fn local_box(geometry: &mut NavSourceGeometry, world: Mat4, flip: bool, half: Vec3) -> bool {
    let min = -half;
    let max = half;
    let p = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
    // Faces stay in local outward winding; mirrored world transforms swap the
    // second and third corner so the baked normal still points outside.
    let faces = [
        // Top.
        [
            p(min.x, max.y, min.z),
            p(min.x, max.y, max.z),
            p(max.x, max.y, max.z),
            p(max.x, max.y, min.z),
        ],
        // Bottom.
        [
            p(min.x, min.y, min.z),
            p(max.x, min.y, min.z),
            p(max.x, min.y, max.z),
            p(min.x, min.y, max.z),
        ],
        // -X.
        [
            p(min.x, min.y, min.z),
            p(min.x, min.y, max.z),
            p(min.x, max.y, max.z),
            p(min.x, max.y, min.z),
        ],
        // +X.
        [
            p(max.x, min.y, min.z),
            p(max.x, max.y, min.z),
            p(max.x, max.y, max.z),
            p(max.x, min.y, max.z),
        ],
        // -Z.
        [
            p(min.x, min.y, min.z),
            p(min.x, max.y, min.z),
            p(max.x, max.y, min.z),
            p(max.x, min.y, min.z),
        ],
        // +Z.
        [
            p(min.x, min.y, max.z),
            p(max.x, min.y, max.z),
            p(max.x, max.y, max.z),
            p(min.x, max.y, max.z),
        ],
    ];
    for face in faces {
        if !local_quad(geometry, world, flip, face) {
            return false;
        }
    }
    true
}

fn local_plane(geometry: &mut NavSourceGeometry, world: Mat4, flip: bool, half: Vec3) -> bool {
    let y = 0.0;
    local_quad(
        geometry,
        world,
        flip,
        [
            Vec3::new(-half.x, y, -half.z),
            Vec3::new(-half.x, y, half.z),
            Vec3::new(half.x, y, half.z),
            Vec3::new(half.x, y, -half.z),
        ],
    )
}

fn append_editable_mesh(
    geometry: &mut NavSourceGeometry,
    mesh: &raf_core::scene::EditableMeshData,
    world: Mat4,
    flip: bool,
    warnings: &mut Vec<String>,
) -> bool {
    if mesh.is_empty() {
        return true;
    }
    if mesh.validate().is_err() {
        warn(warnings, "editable mesh skipped: invalid topology");
        return true;
    }
    for triangle in mesh.indices.chunks_exact(3) {
        if geometry.vertices.len() + 3 > NAV_MAX_SOURCE_VERTICES
            || geometry.triangles.len() + 1 > NAV_MAX_SOURCE_TRIANGLES
        {
            return false;
        }
        let a = world.transform_point3(Vec3::from_array(mesh.vertices[triangle[0] as usize]));
        let b = world.transform_point3(Vec3::from_array(mesh.vertices[triangle[1] as usize]));
        let c = world.transform_point3(Vec3::from_array(mesh.vertices[triangle[2] as usize]));
        let ia = geometry.push_vertex(a);
        let ib = geometry.push_vertex(b);
        let ic = geometry.push_vertex(c);
        if flip {
            geometry.push_triangle(ia, ic, ib);
        } else {
            geometry.push_triangle(ia, ib, ic);
        }
    }
    true
}

/// Converts static, visible scene geometry into a bounded triangle soup.
///
/// Imported mesh assets are represented by their authoring box because the
/// script layer does not decode model files. Editable meshes are exported
/// exactly. Terrain is not baked here yet.
pub fn scene_navigation_geometry(scene: &SceneGraph) -> SceneNavigationGeometry {
    let mut result = SceneNavigationGeometry::default();
    let mut nodes = 0usize;
    for (id, node) in scene.iter() {
        if nodes >= NAV_MAX_SOURCE_NODES
            || result.geometry.vertices.len() >= NAV_MAX_SOURCE_VERTICES
            || result.geometry.triangles.len() >= NAV_MAX_SOURCE_TRIANGLES
        {
            warn(&mut result.warnings, "navigation geometry budget reached");
            break;
        }
        if !scene.is_valid_node(id)
            || !node.visible
            || node.is_folder
            || node.game_camera.is_some()
            || node.light.is_some()
            || node.particle_system.is_some()
            || (node.primitive == Primitive::Empty
                && node.editable_mesh.is_none()
                && node.mesh_asset.is_none())
        {
            continue;
        }
        let world = scene.world_matrix(id);
        if !world.is_finite() {
            warn(
                &mut result.warnings,
                "navigation geometry skipped a non-finite transform",
            );
            continue;
        }
        let flip = world.determinant() < 0.0;
        nodes += 1;
        result.node_count += 1;

        if let Some(mesh) = node.editable_mesh.as_ref() {
            if !append_editable_mesh(
                &mut result.geometry,
                mesh,
                world,
                flip,
                &mut result.warnings,
            ) {
                warn(&mut result.warnings, "navigation geometry budget reached");
                break;
            }
            continue;
        }

        if node.mesh_asset.is_some() {
            if !local_box(&mut result.geometry, world, flip, Vec3::splat(0.5)) {
                warn(&mut result.warnings, "navigation geometry budget reached");
                break;
            }
            warn(
                &mut result.warnings,
                "imported mesh assets use their authoring box until mesh baking is available",
            );
            continue;
        }

        let descriptor = node.primitive.descriptor();
        match node.primitive {
            Primitive::Empty => {}
            Primitive::Plane => {
                if !local_plane(&mut result.geometry, world, flip, descriptor.half_extents) {
                    warn(&mut result.warnings, "navigation geometry budget reached");
                    break;
                }
            }
            Primitive::Sphere2D => {
                // Camera-facing billboards are not walkable floors.
            }
            Primitive::Sphere
            | Primitive::Cylinder
            | Primitive::Capsule
            | Primitive::Torus
            | Primitive::Wedge
            | Primitive::Prism
            | Primitive::Cube => {
                if !local_box(&mut result.geometry, world, flip, descriptor.half_extents) {
                    warn(&mut result.warnings, "navigation geometry budget reached");
                    break;
                }
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use raf_core::scene::{Primitive, SceneGraph};

    #[test]
    fn scene_only_host_bakes_and_queries_without_runtime_simulation() {
        let mut scene = SceneGraph::new();
        let root = scene.add_root("World");
        let plane = scene.add_child_with_primitive(root, "Floor", Primitive::Plane);
        scene.get_mut(plane).unwrap().scale = Vec3::new(20.0, 1.0, 20.0);
        let geometry = scene_navigation_geometry(&scene);
        let host = SceneNavigationHost::new();
        let info = host
            .nav_bake(
                &geometry.geometry,
                NavBakeSettings {
                    cell_size: 0.5,
                    tile_size: 4.0,
                },
            )
            .unwrap();
        assert!(info.tiles > 0);
        assert!(info.hash.starts_with("scene:"));
        assert!(host.is_baked());
        // The same geometry/settings signature must not rebuild.
        let cached = host
            .nav_bake(
                &geometry.geometry,
                NavBakeSettings {
                    cell_size: 0.5,
                    tile_size: 4.0,
                },
            )
            .unwrap();
        assert_eq!(cached.hash, info.hash);
        let path = host
            .nav_path(
                NAV_DEFAULT_PROFILE,
                Vec3::new(-8.0, 0.0, -8.0),
                Vec3::new(8.0, 0.0, 8.0),
                512,
            )
            .unwrap();
        assert_eq!(path.status, Some(NavPathStatus::Complete));
        let nearest = host
            .nav_nearest(NAV_DEFAULT_PROFILE, Vec3::new(1.0, 0.0, 1.0), 2.0)
            .unwrap();
        assert!(nearest.is_some());
        let crowd = host
            .crowd_spawn(NAV_DEFAULT_PROFILE, Vec3::ZERO, None)
            .unwrap_err();
        assert!(crowd.contains("scene-only"));
        host.invalidate();
        assert!(!host.is_baked());
    }

    #[test]
    fn scene_geometry_is_bounded_and_ignores_groups_and_lights() {
        let mut scene = SceneGraph::new();
        let root = scene.add_root("World");
        let plane = scene.add_child_with_primitive(root, "Floor", Primitive::Plane);
        scene.get_mut(plane).unwrap().scale = Vec3::new(8.0, 1.0, 8.0);
        let mut light = raf_core::scene::SceneLight::default();
        light.enabled = true;
        let lamp = scene.add_child(root, "Lamp");
        scene.get_mut(lamp).unwrap().light = Some(light);
        let geometry = scene_navigation_geometry(&scene);
        assert!(geometry.geometry.triangle_count() >= 2);
        assert_eq!(geometry.node_count, 1);
        assert!(geometry.geometry.bounds().contains_xz(Vec3::ZERO));
    }
}
