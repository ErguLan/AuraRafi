//! Scene renderer: orchestrates the full render pipeline.
//!
//! Takes a scene graph, camera parameters, and viewport dimensions,
//! and produces an RGBA pixel buffer ready for display.
//!
//! Pipeline stages:
//! 1. Frustum cull (skip objects outside view)
//! 2. Select cached geometry detail per visible curved primitive
//! 3. Transform vertices: Object -> World -> Clip -> Screen
//! 4. Backface cull + clip against near plane
//! 5. Shade each triangle (flat shading)
//! 6. Rasterize with scanline + Z-buffer
//! 7. Output pixel buffer
//!
//! This module lives in raf_render and has no UI dependency.
//! The editor's viewport host consumes its scene output directly.

mod billboard;
mod hlod;
mod skinning;
mod face_materials;

use glam::{Mat4, Vec3, Vec4};
use raf_core::scene::instance_grid::InstanceGrid;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use crate::api_graphic_basic::asset_ingress::{TextureIngress, TextureLookup};
use crate::api_graphic_basic::command_list::{BasicCommandList, BasicLine, GraphicCommand};
use crate::api_graphic_basic::grid::{build_3d_grid, GridLineKind};
use crate::api_graphic_basic::mesh::BasicMesh;
use crate::api_graphic_basic::mesh_material::{MeshMaterial, MATERIAL_TEXTURE_SLOTS};
use crate::api_graphic_basic::pipeline::BasicPipelineKind;
use crate::bounded_cache::BoundedCache;
use crate::camera::{Camera, CameraMode};
use crate::geometry::mesh_data::MeshData;
use crate::geometry::primitives;
use crate::local_shadow_frame::{
    LocalShadowCasterFrame, MAX_LOCAL_SHADOW_CASTERS, MAX_LOCAL_SHADOW_MESH_BYTES,
    MAX_LOCAL_SHADOW_TRIANGLES,
};
use crate::math::clip::{clip_triangle_to_near, ClipVertex};
use crate::math::frustum::Frustum;
use crate::math::transform;
use crate::particles::{ParticlePreviewOverride, ParticleRenderOptions, ParticleRenderer};
use crate::render_pipeline::framebuffer::Framebuffer;
use crate::render_pipeline::rasterizer::{self, ScreenVertex};
use crate::render_pipeline::vertex_color::VertexColorScreenVertex;
use crate::scene_visibility::{
    SceneObjectBounds, SceneVisibility, SceneVisibilityPolicy, WorldStreamVisibility,
};
use crate::terrain::{TerrainRenderFrame, TerrainSlotTable, TERRAIN_MAX_SLOT_SHADOW_CASTERS};
use crate::texture::{linear_to_srgb, CpuTexture};

use raf_assets::ingress::{decode_texture, TextureDecodeLimits};
use raf_core::project::{GeometryDetailMode, TextureQualityMode};
use raf_core::scene::geometry::node_geometry_matrix;
use raf_core::scene::graph::{Primitive, SceneGraph, SceneNodeId};
use raf_core::scene::{
    HighlightSettings, MaterialAlphaMode, MaterialAsset, MaterialBillboardMode,
    WorldTransformCache,
};

/// Render statistics for the current frame.
#[derive(Debug, Clone, Default)]
pub struct FrameStats {
    /// Total entities in the scene.
    pub total_entities: u32,
    /// Entities visible after frustum cull.
    pub visible_entities: u32,
    /// Total triangles submitted to the rasterizer.
    pub triangles_rendered: u32,
    /// Triangles culled by backface test.
    pub triangles_culled: u32,
    /// Entities fully outside the camera frustum.
    pub frustum_culled_entities: u32,
    /// Entities outside the active streamed camera region.
    pub streaming_culled_entities: u32,
}

/// Per-frame renderer options supplied by the editor viewport.
///
/// These values keep the scene renderer independent from the UI while still
/// allowing the editor to control presentation details such as solid edges,
/// xray opacity, and selection highlighting.
#[derive(Debug, Clone)]
pub struct RenderOptions {
    pub environment_override: Option<raf_core::environment::EnvironmentSettings>,
    pub show_grid_3d: bool,
    pub grid_spacing: f32,
    pub grid_load_distance: f32,
    pub solid_show_surface_edges: bool,
    pub solid_xray_mode: bool,
    pub solid_face_tonality: bool,
    pub selection_outline: bool,
    pub selection_outline_color: [u8; 4],
    /// Outline color for secondary (non-primary) selected entities.
    /// Used when multiple entities are selected to distinguish the primary
    /// from the rest, like Unity/Blender do.
    pub secondary_selection_outline_color: [u8; 4],
    /// Entity ID of the primary selection (first in the multi-select list).
    /// When None or not found, all selected entities use the primary color.
    pub primary_selected: Option<u64>,
    pub grid_y: f32,
    pub grid_no_depth_test: bool,
    /// Enable region-based visibility before frustum culling and draw sorting.
    pub world_streaming_enabled: bool,
    /// Edge length in meters for a streamed world region.
    pub world_stream_region_size: f32,
    /// Visible region radius around the camera.
    pub world_stream_load_radius: u32,
    /// Tessellation policy for built-in curved meshes.
    pub geometry_detail: GeometryDetailMode,
    /// Hard CPU/GPU cache policy for project-owned base-color textures.
    pub texture_quality: TextureQualityMode,
    /// Particle preview/runtime controls and budgets.
    pub particles: ParticleRenderOptions,
    /// Frame delta used by the particle simulation. Clamped by the renderer.
    pub particle_dt: f32,
    /// True while the editor camera is navigating. Geometry selection and LOD
    /// stay frozen so the retained scene packet can be reused instead of
    /// re-uploading every texture and mesh on each orbit/pan frame.
    pub camera_navigation: bool,
    /// Keep camera-independent command streams for moderate scenes. When set,
    /// frustum culling and camera-derived LOD are skipped so orbit/pan frames
    /// reuse the retained packet. Huge scenes keep per-frame culling.
    pub stable_scene_packet: bool,
    /// Retains static scene resources across dynamic frames. When disabled,
    /// the compositor rebuilds the full scene packet for diagnostics.
    pub scene_packet_reuse: bool,
    /// Tab Mode focus: every other scene node is dimmed instead of hidden.
    pub focus_node: Option<u64>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            environment_override: None,
            show_grid_3d: true,
            grid_spacing: 1.0,
            grid_load_distance: 15.0,
            solid_show_surface_edges: false,
            solid_xray_mode: false,
            solid_face_tonality: true,
            selection_outline: true,
            selection_outline_color: [255, 160, 40, 255],
            secondary_selection_outline_color: [255, 120, 20, 180],
            primary_selected: None,
            grid_y: -0.02,
            grid_no_depth_test: false,
            world_streaming_enabled: false,
            world_stream_region_size: 128.0,
            world_stream_load_radius: 3,
            geometry_detail: GeometryDetailMode::Adaptive,
            texture_quality: TextureQualityMode::Adaptive,
            particles: ParticleRenderOptions::default(),
            particle_dt: 1.0 / 60.0,
            camera_navigation: false,
            stable_scene_packet: false,
            scene_packet_reuse: true,
            focus_node: None,
        }
    }
}

struct MeshDetailLevel {
    mesh: MeshData,
    basic_mesh: Arc<BasicMesh>,
    edges: Vec<[Vec3; 2]>,
}

impl MeshDetailLevel {
    fn new(mesh: MeshData) -> Self {
        Self {
            basic_mesh: Arc::new(mesh_to_basic(&mesh)),
            edges: primitives::extract_edges(&mesh),
            mesh,
        }
    }
}

/// Cached GPU-ready geometry for one persisted editable mesh.
struct EditableMeshEntry {
    material_tiling: [u32; 4],
    revision: u64,
    mesh: Arc<MeshData>,
    basic: Arc<BasicMesh>,
    edges: Arc<Vec<[Vec3; 2]>>,
    material_parts: Arc<Vec<face_materials::MaterialPart>>,
}

struct CurvedMeshDetail {
    levels: [MeshDetailLevel; 3],
}

impl CurvedMeshDetail {
    fn new(low: MeshData, medium: MeshData, high: MeshData) -> Self {
        Self {
            levels: [
                MeshDetailLevel::new(low),
                MeshDetailLevel::new(medium),
                MeshDetailLevel::new(high),
            ],
        }
    }

    fn level(&self, level: u8) -> &MeshDetailLevel {
        &self.levels[level.min(2) as usize]
    }

    fn medium(&self) -> &MeshDetailLevel {
        &self.levels[1]
    }
}

/// The CPU scene renderer.
///
/// Owns the framebuffer, mesh cache, and the budgeted texture ingress.
/// Retained state is limited to reusable allocations and budgeted caches.
pub struct SceneRenderer {
    /// The render target.
    framebuffer: Framebuffer,
    /// Cached mesh data per primitive and curved-mesh detail level.
    cube_mesh: MeshData,
    cube_basic_mesh: Arc<BasicMesh>,
    cube_edges: Vec<[Vec3; 2]>,
    cube_local_bounds: (Vec3, Vec3),
    capsule_detail: MeshDetailLevel,
    cylinder_detail: CurvedMeshDetail,
    cylinder_local_bounds: (Vec3, Vec3),
    sphere_detail: CurvedMeshDetail,
    sphere_local_bounds: (Vec3, Vec3),
    wedge_detail: MeshDetailLevel,
    wedge_local_bounds: (Vec3, Vec3),
    torus_detail: MeshDetailLevel,
    torus_local_bounds: (Vec3, Vec3),
    prism_detail: MeshDetailLevel,
    prism_local_bounds: (Vec3, Vec3),
    sphere2d_detail: MeshDetailLevel,
    sphere2d_local_bounds: (Vec3, Vec3),
    plane_mesh: MeshData,
    plane_basic_mesh: Arc<BasicMesh>,
    plane_edges: Vec<[Vec3; 2]>,
    plane_local_bounds: (Vec3, Vec3),
    billboard_basic_mesh: Arc<BasicMesh>,
    billboard_edges: Arc<Vec<[Vec3; 2]>>,
    billboard_local_bounds: (Vec3, Vec3),
    world_transforms: Option<(u64, WorldTransformCache)>,
    hlod: hlod::Groups,
    render_jobs: Vec<RenderJob>,
    selected_ids: HashSet<SceneNodeId>,
    /// Reusable visibility history for the region-culling hysteresis band.
    stream_visible_ids: HashSet<SceneNodeId>,
    stream_history_revision: u64,
    /// Last selected curved-mesh LOD, retained to avoid detail popping.
    geometry_lod_by_id: HashMap<SceneNodeId, u8>,
    geometry_lod_history_revision: u64,
    asset_root: Option<PathBuf>,
    /// Budgeted decode/residency cache for project base-color textures.
    texture_ingress: TextureIngress,
    /// Authored relative texture path -> confined project path resolution.
    texture_paths: HashMap<String, Option<PathBuf>>,
    /// Monotonic frame counter used by ingress LRU and per-frame admission.
    texture_frame: u64,
    /// Output dimension cap applied to the last texture-quality policy.
    texture_max_dimension: u32,
    shadow_geometry: Option<Arc<crate::shadow_frame::ShadowGeometry>>,
    shadow_budget_exceeded: bool,
    shadow_geometry_revision: u64,
    /// Retained identity of the LOD0 terrain chunks that were admitted as
    /// shadow casters. A distant LOD load must not invalidate the casters.
    shadow_terrain_key: u64,
    /// Retained 81-slot-per-node terrain table. Chunk residency changes patch
    /// slot geometry instead of rebuilding the retained packet.
    terrain_slots: TerrainSlotTable,
    /// Retained local-shadow caster list. Independent of the selected lights.
    local_shadow_casters: Option<Arc<LocalShadowCasterFrame>>,
    local_shadow_casters_revision: u64,
    local_shadow_casters_terrain_key: u64,
    local_shadow_budget_exceeded: bool,
    model_mesh_cache: crate::model_mesh_cache::ModelMeshCache,
    skinning: skinning::SkinCache,
    model_basic_cache: BoundedCache<u64, Arc<BasicMesh>>,
    /// Cached local-space bounds for imported/editable meshes. Imported nodes
    /// normally carry import metadata bounds; this table covers editable and
    /// legacy references without scanning every vertex each frame.
    mesh_bounds_cache: BoundedCache<(usize, usize), (std::sync::Weak<MeshData>, (Vec3, Vec3))>,
    /// Interned base-color texture paths for retained render jobs. The same
    /// path must not allocate a new `String` for every visible node per frame.
    texture_key_cache: BoundedCache<String, Arc<str>>,
    /// Last base-color path admitted for each scene node. While a replacement
    /// texture decodes on the ingress worker, the node keeps its previous
    /// resident texture visible instead of dropping to the placeholder.
    node_texture_paths: BoundedCache<SceneNodeId, Arc<str>>,
    /// Scene revision that last pruned the per-node texture bindings. Node
    /// ids are indices, so a deleted node must not lend its path to a reused
    /// id.
    node_texture_revision: u64,
    /// Bounded cache of primitives with tiled UVs, keyed by primitive, LOD and
    /// the authored tiling bits. Texture sampling stays per-instance; only the
    /// UV attribute is regenerated.
    primitive_tiling_cache: BoundedCache<PrimitiveTilingKey, Arc<BasicMesh>>,
    /// Persisted Tab Mode topology compiled once per authored revision.
    editable_meshes: BoundedCache<(uuid::Uuid, u32, u32), EditableMeshEntry>,
    editable_prune_revision: u64,
    /// Stats from the last frame.
    pub stats: FrameStats,
    /// Retained per-entity particle simulators and render batches.
    particles: ParticleRenderer,
    /// Bounded runtime cache for baked lightmaps and SH L1 probes.
    baked_lighting: crate::baked_lighting::BakedLightingCache,
    /// Monotonic clock feeding the frame time uniform (highlight pulse).
    /// Time never enters material rows or the retained packet hash.
    frame_clock: std::time::Instant,
}

#[derive(Debug, Clone)]
pub struct SceneRenderFrame {
    pub commands: BasicCommandList,
    pub view_proj: Mat4,
    pub light_dir: Vec3,
    pub width: u32,
    pub height: u32,
    pub texture_cache_budget_bytes: u64,
    pub stats: FrameStats,
}

/// Fixed height of the world grid plane. The grid is intentionally
/// detached from both the camera and the scene content: it never follows
/// the camera height, never stretches to cover the scene bounds, and never
/// rides along an object being dragged. It stays flat and quiet.
pub const GRID_Y: f32 = -0.02;

/// Legacy neutral environment shared by the editor and local Play.
/// Scene-authored lighting overrides it only in explicit Scene mode.
pub const SCENE_BACKGROUND: [u8; 4] = [240, 240, 242, 255];
pub const SCENE_LIGHT_DIRECTION: Vec3 = Vec3::new(0.4, 0.8, 0.6);

impl SceneRenderer {
    /// Create a new renderer with initial viewport dimensions.
    pub fn new(width: u32, height: u32) -> Self {
        let cube_mesh = primitives::cube(1);
        let plane_mesh = primitives::plane(1);
        let cylinder_detail = CurvedMeshDetail::new(
            primitives::cylinder(12),
            primitives::cylinder(32),
            primitives::cylinder(48),
        );
        let sphere_detail = CurvedMeshDetail::new(
            primitives::sphere(8, 12),
            primitives::sphere(16, 24),
            primitives::sphere(24, 36),
        );
        let wedge_detail = MeshDetailLevel::new(primitives::wedge(1));
        let torus_detail = MeshDetailLevel::new(primitives::torus(32, 16));
        let prism_detail = MeshDetailLevel::new(primitives::prism(24));
        let sphere2d_detail = MeshDetailLevel::new(primitives::sphere2d(32, 16));
        let cube_local_bounds = cube_mesh.aabb();
        let cylinder_local_bounds = cylinder_detail.medium().mesh.aabb();
        let sphere_local_bounds = sphere_detail.medium().mesh.aabb();
        let wedge_local_bounds = wedge_detail.mesh.aabb();
        let torus_local_bounds = torus_detail.mesh.aabb();
        let prism_local_bounds = prism_detail.mesh.aabb();
        let sphere2d_local_bounds = sphere2d_detail.mesh.aabb();
        let plane_local_bounds = plane_mesh.aabb();
        let billboard_mesh = primitives::billboard_quad();
        let billboard_basic_mesh = Arc::new(mesh_to_basic(&billboard_mesh));
        let billboard_edges = Arc::new(primitives::extract_edges(&billboard_mesh));
        let billboard_local_bounds = billboard_mesh.aabb();

        Self {
            framebuffer: Framebuffer::new(width.max(1), height.max(1)),
            frame_clock: std::time::Instant::now(),
            cube_basic_mesh: Arc::new(mesh_to_basic(&cube_mesh)),
            cube_edges: primitives::extract_edges(&cube_mesh),
            cube_local_bounds,
            cube_mesh,
            capsule_detail: MeshDetailLevel::new(primitives::capsule(16, 4)),
            cylinder_detail,
            cylinder_local_bounds,
            sphere_detail,
            sphere_local_bounds,
            wedge_detail,
            wedge_local_bounds,
            torus_detail,
            torus_local_bounds,
            prism_detail,
            prism_local_bounds,
            sphere2d_detail,
            sphere2d_local_bounds,
            plane_basic_mesh: Arc::new(mesh_to_basic(&plane_mesh)),
            plane_edges: primitives::extract_edges(&plane_mesh),
            plane_local_bounds,
            plane_mesh,
            billboard_basic_mesh,
            billboard_edges,
            billboard_local_bounds,
            world_transforms: None,
            hlod: hlod::Groups::default(),
            render_jobs: Vec::new(),
            selected_ids: HashSet::new(),
            stream_visible_ids: HashSet::new(),
            stream_history_revision: 0,
            geometry_lod_by_id: HashMap::new(),
            geometry_lod_history_revision: 0,
            asset_root: None,
            texture_ingress: TextureIngress::new(
                crate::api_graphic_basic::asset_ingress::DEFAULT_TEXTURE_INGRESS_BUDGET_BYTES,
            ),
            texture_paths: HashMap::new(),
            texture_frame: 0,
            texture_max_dimension: TextureQualityMode::default().max_dimension(),
            shadow_geometry: None,
            shadow_budget_exceeded: false,
            shadow_geometry_revision: 0,
            shadow_terrain_key: 0,
            terrain_slots: TerrainSlotTable::new(),
            local_shadow_casters: None,
            local_shadow_casters_revision: 0,
            local_shadow_casters_terrain_key: 0,
            local_shadow_budget_exceeded: false,
            model_mesh_cache: Default::default(),
            skinning: Default::default(),
            model_basic_cache: BoundedCache::new(MAX_MODEL_BASIC_CACHE_ENTRIES),
            mesh_bounds_cache: BoundedCache::new(MAX_MESH_BOUNDS_CACHE_ENTRIES),
            texture_key_cache: BoundedCache::new(MAX_TEXTURE_KEY_CACHE_ENTRIES),
            node_texture_paths: BoundedCache::new(MAX_NODE_TEXTURE_PATH_ENTRIES),
            node_texture_revision: 0,
            primitive_tiling_cache: BoundedCache::new(MAX_PRIMITIVE_TILING_CACHE_ENTRIES),
            editable_meshes: BoundedCache::new(MAX_EDITABLE_MESH_CACHE_ENTRIES),
            editable_prune_revision: 0,
            stats: FrameStats::default(),
            particles: ParticleRenderer::new(),
            baked_lighting: crate::baked_lighting::BakedLightingCache::new(),
        }
    }

    /// Runtime baked-lighting cache and diagnostics.
    pub fn baked_lighting(&self) -> &crate::baked_lighting::BakedLightingCache {
        &self.baked_lighting
    }

    /// Scene identity used to prefer a matching '.raflight.ron' document.
    /// Region matching stays active when no name is supplied.
    pub fn set_baked_scene_name(&mut self, name: Option<String>) {
        self.baked_lighting.set_scene_name(name);
    }

    /// Explicit project-relative bakeset override. 'None' restores discovery.
    pub fn set_baked_reference(&mut self, reference: Option<String>) {
        self.baked_lighting.set_reference(reference);
    }

    /// Deterministic terrain slot-table warnings from the last frame build.
    ///
    /// These cover capacity fallbacks (an over-capacity chunk or a fourth
    /// terrain node). Road junction and quad-budget warnings travel on
    /// [`TerrainRenderFrame::warnings`].
    pub fn terrain_warnings(&self) -> &[String] {
        self.terrain_slots.warnings()
    }

    /// Read-only particle state for authoring overlays and tests.
    pub fn particles(&self) -> &ParticleRenderer {
        &self.particles
    }

    /// Compile a persisted editable mesh to render geometry, reusing the
    /// compiled buffers until the authored revision or texture tiling changes.
    fn editable_geometry_in(
        cache: &mut BoundedCache<(uuid::Uuid, u32, u32), EditableMeshEntry>,
        node: &raf_core::scene::graph::SceneNode,
        tiling: [f32; 2],
    ) -> Option<(Arc<MeshData>, Arc<BasicMesh>, Arc<Vec<[Vec3; 2]>>)> {
        let data = node.editable_mesh.as_ref()?;
        let tiling = if data.material_slots.is_empty() { tiling } else { [1.0, 1.0] };
        if data.is_empty() {
            return None;
        }
        let revision = data.revision.max(1);
        let key = (node.uuid, tiling[0].to_bits(), tiling[1].to_bits());
        let fallback_tiling=if node.material.is_some(){[1.0,1.0]}else{sanitized_surface_tiling(node.surface.texture_tiling)};
        let shadow_tiling=node.material.as_ref().map_or([1.0,1.0],|m|m.asset.texture_tiling);
        let material_tiling=[fallback_tiling[0].to_bits(),fallback_tiling[1].to_bits(),shadow_tiling[0].to_bits(),shadow_tiling[1].to_bits()];
        if let Some(entry) = cache.get(&key) {
            if entry.revision == revision && entry.material_tiling==material_tiling {
                return Some((
                    Arc::clone(&entry.mesh),
                    Arc::clone(&entry.basic),
                    Arc::clone(&entry.edges),
                ));
            }
        }
        let editable = crate::editable::EditableMesh::from_scene_data(data);
        let mut mesh = editable.to_mesh_data_uv();
        // The flat fallback remains unchanged for old meshes. Recipe attributes
        // follow authored triangle indices through render-vertex duplication.
        for (corner, &index) in data.indices.iter().enumerate() {
            if let Some(uv) = data.uvs.get(index as usize) {
                mesh.uvs[corner] = *uv;
            }
            if let Some(uv)=data.uv1s.get(index as usize){mesh.uv1s[corner]=*uv;}
            if let Some(normal) = data.normals.get(index as usize) {
                mesh.normals[corner] = Vec3::from_array(*normal).normalize_or_zero();
            }
        }
        scale_mesh_uvs(&mut mesh, tiling);
        let mesh = Arc::new(mesh);
        // Wire edges come from the welded authored topology, not the
        // per-face render vertices, so the selection outline stays single.
        let edges = Arc::new(editable.wireframe_edges());
        let basic = Arc::new(mesh_to_basic(mesh.as_ref()));
        let material_parts = Arc::new(face_materials::partition(data, &mesh, fallback_tiling,node.material.as_ref().map(|r|&r.asset)));
        cache.insert(
            key,
            EditableMeshEntry {
                material_tiling,
                revision,
                mesh: Arc::clone(&mesh),
                basic: Arc::clone(&basic),
                edges: Arc::clone(&edges),
                material_parts,
            },
        );
        Some((mesh, basic, edges))
    }

    fn prune_editable_geometry(&mut self, scene: &SceneGraph) {
        if self.editable_prune_revision == scene.geometry_revision() {
            return;
        }
        self.editable_prune_revision = scene.geometry_revision();
        if self.editable_meshes.is_empty() {
            return;
        }
        let live = scene
            .iter()
            .filter(|(_, node)| node.editable_mesh.is_some())
            .map(|(_, node)| node.uuid)
            .collect::<HashSet<_>>();
        self.editable_meshes
            .retain(|(uuid, _, _), _| live.contains(uuid));
    }

    pub fn set_asset_root(&mut self, assets_root: Option<PathBuf>) {
        if self.asset_root != assets_root {
            self.baked_lighting.set_asset_root(assets_root.clone());
            self.asset_root = assets_root;
            self.texture_paths.clear();
            self.texture_ingress.clear();
            self.node_texture_paths.clear();
            self.node_texture_revision = 0;
            self.model_mesh_cache.clear();
            self.skinning = Default::default();
            self.model_basic_cache.clear();
            self.mesh_bounds_cache.clear();
            self.local_shadow_casters = None;
            self.local_shadow_casters_revision = 0;
        }
    }

    /// Installs or clears the editor particle draft preview snapshot.
    pub fn set_particle_preview_override(
        &mut self,
        preview: Option<ParticlePreviewOverride>,
    ) {
        self.particles.set_preview_override(preview);
    }

    /// Decodes every visible scene texture before the first frame.
    ///
    /// Called from the loading transition. Decoding runs on worker threads and
    /// the results are admitted into the same residency cache the first frame
    /// uses, so entering the city no longer stalls on PNG decode. Geometry
    /// conversion and the first packet upload stay on the first frame.
    pub fn prewarm_scene_textures(&mut self, scene: &SceneGraph, quality: TextureQualityMode) {
        let max_dimension = quality.max_dimension();
        // Keep the build/ingress configuration identical to the first frame so
        // the warm cache is not cleared when the real quality arrives.
        self.texture_max_dimension = max_dimension;
        self.texture_ingress
            .set_budget(quality.cache_budget_bytes());
        self.texture_ingress
            .set_frame_budget(quality.cache_budget_bytes());
        let Some(root) = self.asset_root.clone() else {
            return;
        };
        let mut paths = Vec::new();
        let mut seen = HashSet::new();
        for (_, node) in scene.iter() {
            if !node.visible {
                continue;
            }
            let references = node
                .base_color_texture
                .as_deref()
                .into_iter()
                .chain(
                    node.material
                        .as_ref()
                        .into_iter()
                        .flat_map(|reference| reference.asset.texture_references()),
                )
                .chain(
                    node.billboard
                        .as_ref()
                        .filter(|component| component.visible)
                        .map(|component| component.snapshot.texture.as_str()),
                );
            for reference in references {
                let Some(path) = resolve_texture_candidate(&root, reference) else {
                    continue;
                };
                if seen.insert(path.clone()) {
                    paths.push(path);
                }
            }
        }
        if paths.is_empty() {
            return;
        }
        let limits = TextureDecodeLimits {
            max_dimension,
            ..TextureDecodeLimits::default()
        };
        let workers = std::thread::available_parallelism()
            .map(|workers| workers.get())
            .unwrap_or(4)
            .clamp(1, 8)
            .min(paths.len());
        let next = std::sync::atomic::AtomicUsize::new(0);
        let results = std::sync::Mutex::new(Vec::with_capacity(paths.len()));
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(path) = paths.get(index) else {
                        break;
                    };
                    let decoded = decode_texture(path, &limits).map_err(|error| error.to_string());
                    results
                        .lock()
                        .expect("texture warmup result lock")
                        .push((path.clone(), decoded));
                });
            }
        });
        let frame = self.texture_frame.wrapping_add(1).max(1);
        let mut warmed = 0usize;
        for (path, decoded) in results.into_inner().expect("texture warmup result lock") {
            if let Ok(decoded) = decoded {
                if self
                    .texture_ingress
                    .admit_decoded(&path, &root, limits, decoded, frame)
                    .is_ok()
                {
                    warmed = warmed.saturating_add(1);
                }
            }
        }
        tracing::info!(
            textures = warmed,
            candidates = paths.len(),
            "prewarmed scene textures for the first frame"
        );
    }

    /// Resolve one authored texture path for the visible frame.
    ///
    /// Relative paths are normalized once and cached; a resident texture hit
    /// allocates no new path or pixel buffer on later frames. A miss is queued
    /// on the ingress worker and this frame keeps the resident placeholder, so
    /// the redraw never decodes on the calling thread. The caller passes the
    /// disjoint fields so mesh borrows stay alive during the scene loop without
    /// borrowing the whole renderer mutably.
    fn resolve_base_color_texture(
        asset_root: Option<&Path>,
        texture_paths: &mut HashMap<String, Option<PathBuf>>,
        texture_ingress: &mut TextureIngress,
        relative_path: &str,
        limits: TextureDecodeLimits,
        frame: u64,
    ) -> Result<Arc<CpuTexture>, String> {
        let root = asset_root.ok_or_else(|| "no project asset root is configured".to_string())?;
        let path = cached_texture_path(texture_paths, root, relative_path)
            .ok_or_else(|| "texture path is outside the project asset root".to_string())?;
        match texture_ingress.lookup_or_request(path, root, limits, frame) {
            TextureLookup::Resident(texture) => Ok(texture),
            TextureLookup::Pending => Ok(texture_ingress.placeholder_texture()),
            TextureLookup::Rejected(error) => Err(error),
        }
    }

    /// Resolve the base-color texture of one scene node for the visible frame.
    ///
    /// The node keeps its previous admitted texture visible while a replacement
    /// decodes, then switches to the new texture on the frame the worker
    /// admits it. That keeps one packet change when the replacement is ready
    /// and none on the decode frame. Without a previous resident variant the
    /// shared placeholder keeps the mesh textured until the decode lands.
    #[allow(clippy::too_many_arguments)]
    fn resolve_visible_texture(
        asset_root: Option<&Path>,
        texture_paths: &mut HashMap<String, Option<PathBuf>>,
        node_texture_paths: &mut BoundedCache<SceneNodeId, Arc<str>>,
        texture_key_cache: &mut BoundedCache<String, Arc<str>>,
        texture_ingress: &mut TextureIngress,
        node_id: SceneNodeId,
        relative_path: &str,
        limits: TextureDecodeLimits,
        frame: u64,
    ) -> Result<Arc<CpuTexture>, String> {
        let root = asset_root.ok_or_else(|| "no project asset root is configured".to_string())?;
        let path = cached_texture_path(texture_paths, root, relative_path)
            .ok_or_else(|| "texture path is outside the project asset root".to_string())?;
        match texture_ingress.lookup_or_request(path, root, limits, frame) {
            TextureLookup::Resident(texture) => {
                remember_node_texture(
                    node_texture_paths,
                    texture_key_cache,
                    node_id,
                    relative_path,
                );
                Ok(texture)
            }
            TextureLookup::Pending => Ok(previous_or_placeholder_texture(
                asset_root,
                texture_paths,
                node_texture_paths,
                texture_ingress,
                node_id,
                relative_path,
                limits,
                frame,
            )),
            TextureLookup::Rejected(error) => {
                // The authored path is not admissible. Forget the previous
                // binding so the failure is visible instead of masked.
                node_texture_paths.retain(|id, _| *id != node_id);
                Err(error)
            }
        }
    }

    /// Snapshot of texture ingress residency and cumulative counters.
    pub fn texture_ingress_metrics(
        &self,
    ) -> crate::api_graphic_basic::asset_ingress::TextureIngressMetrics {
        self.texture_ingress.metrics()
    }

    /// Whether a visible texture decode is still queued or in flight.
    ///
    /// The editor presentation is event-driven. While this is true, the host
    /// should schedule one redraw when the worker completes (or poll it on the
    /// next interaction) instead of waiting for unrelated input to reveal the
    /// texture that landed on a worker thread.
    pub fn texture_admission_pending(&self) -> bool {
        self.texture_ingress.visible_pending() > 0
    }

    fn mesh_bounds(&mut self, mesh: &Arc<MeshData>) -> (Vec3, Vec3) {
        let pointer = Arc::as_ptr(mesh) as *const () as usize;
        let key = (pointer, mesh.positions.len());
        if let Some((weak, bounds)) = self.mesh_bounds_cache.get(&key) {
            if weak
                .upgrade()
                .is_some_and(|current| Arc::as_ptr(&current) as *const () as usize == pointer)
            {
                return *bounds;
            }
        }
        let bounds = mesh.aabb();
        self.mesh_bounds_cache
            .insert(key, (Arc::downgrade(mesh), bounds));
        bounds
    }

    fn intern_texture_key(&mut self, path: &str) -> Arc<str> {
        if let Some(key) = self.texture_key_cache.get_borrowed(path) {
            return Arc::clone(key);
        }
        let key: Arc<str> = Arc::from(path);
        self.texture_key_cache
            .insert(path.to_owned(), Arc::clone(&key));
        key
    }

    fn local_bounds_for_primitive(&self, primitive: Primitive) -> (Vec3, Vec3) {
        match primitive {
            Primitive::Cube => self.cube_local_bounds,
            Primitive::Capsule => (-Vec3::new(0.5, 1.0, 0.5), Vec3::new(0.5, 1.0, 0.5)),
            Primitive::Cylinder => self.cylinder_local_bounds,
            Primitive::Sphere => self.sphere_local_bounds,
            Primitive::Wedge => self.wedge_local_bounds,
            Primitive::Torus => self.torus_local_bounds,
            Primitive::Prism => self.prism_local_bounds,
            Primitive::Sphere2D => self.sphere2d_local_bounds,
            Primitive::Plane => self.plane_local_bounds,
            Primitive::Empty => self.cube_local_bounds,
        }
    }

    fn collect_render_jobs(
        &mut self,
        scene: &SceneGraph,
        frustum: &Frustum,
        camera_position: Vec3,
        camera_mode: CameraMode,
        view: Mat4,
        projection_scale_y: f32,
        viewport_height: f32,
        selected: &[SceneNodeId],
        options: &RenderOptions,
        mesh_override: Option<(SceneNodeId, &MeshData)>,
        terrain: Option<&TerrainRenderFrame>,
        terrain_slots: &TerrainSlotTable,
    ) -> (Vec<RenderJob>, FrameStats) {
        self.selected_ids.clear();
        self.selected_ids.extend(selected.iter().copied());
        self.prune_editable_geometry(scene);
        let scene_revision = scene.geometry_revision();
        if self.node_texture_revision != scene_revision {
            self.node_texture_revision = scene_revision;
            self.node_texture_paths
                .retain(|id, _| scene.is_valid_node(*id));
        }
        if self
            .world_transforms
            .as_ref()
            .is_none_or(|(revision, _)| *revision != scene_revision)
        {
            let transforms = WorldTransformCache::build(scene);
            self.hlod.rebuild(scene, &transforms);
            self.world_transforms = Some((scene_revision, transforms));
        }
        let world_transforms = self
            .world_transforms
            .take()
            .expect("world transforms were initialized for the scene");
        let transforms = &world_transforms.1;
        self.hlod.update(camera_position, options.geometry_detail, options.camera_navigation,
            &self.selected_ids, mesh_override.map(|(id,_)|id));
        let visibility = SceneVisibilityPolicy {
            world_stream: WorldStreamVisibility {
                enabled: options.world_streaming_enabled,
                region_size: options.world_stream_region_size,
                load_radius: options.world_stream_load_radius,
            },
        };
        if !options.world_streaming_enabled {
            if self.stream_visible_ids.capacity() > 0 {
                self.stream_visible_ids = HashSet::new();
            }
            self.stream_history_revision = scene_revision;
        } else if self.stream_history_revision != scene_revision {
            self.stream_visible_ids
                .retain(|id| scene.is_valid_node(*id));
            self.stream_history_revision = scene_revision;
        }
        if options.geometry_detail != GeometryDetailMode::Adaptive {
            if self.geometry_lod_by_id.capacity() > 0 {
                self.geometry_lod_by_id = HashMap::new();
            }
            self.geometry_lod_history_revision = scene_revision;
        } else if self.geometry_lod_history_revision != scene_revision {
            self.geometry_lod_by_id
                .retain(|id, _| scene.is_valid_node(*id));
            self.geometry_lod_history_revision = scene_revision;
        }
        let mut jobs = std::mem::take(&mut self.render_jobs);
        jobs.clear();
        jobs.reserve(scene.len());
        let mut stats = FrameStats::default();
        let override_bounds = mesh_override.map(|(override_id, mesh)| (override_id, mesh.aabb()));
        let asset_root = self.asset_root.clone();

        for (id, node) in scene.iter() {
            let visible_billboard = node
                .billboard
                .as_ref()
                .is_some_and(|component| component.visible);
            if !node.visible
                || (node.billboard.is_some() && !visible_billboard)
                || (node.billboard.is_none()
                    && matches!(node.primitive, Primitive::Empty)
                    && node.mesh_asset.is_none()
                    && node.editable_mesh.is_none())
            {
                self.stream_visible_ids.remove(&id);
                if options.geometry_detail == GeometryDetailMode::Adaptive {
                    self.geometry_lod_by_id.remove(&id);
                }
                continue;
            }
            stats.total_entities += 1;
            if self.hlod.hidden(id) {continue;}
            let skinned = node.skin.is_some();
            // Material v2 is authoritative when present. Legacy `NodeColor` and
            // `base_color_texture` stay the fallback path only, and material
            // jobs leave UV tiling to the shader/rasterizer so one mesh can be
            // shared by materials with different tiling.
            let billboard_asset = node
                .billboard
                .as_ref()
                .filter(|component| component.visible)
                .map(|component| (&component.snapshot, component.tint));
            let mut job_material = if let Some((asset, tint)) = billboard_asset {
                Some(JobMaterial::from_billboard(asset, tint))
            } else {
                node.material
                    .as_ref()
                    .map(|reference| JobMaterial::from_asset(&reference.asset))
                    .or_else(|| {
                        (node.surface.alpha_mode != MaterialAlphaMode::Opaque).then(|| {
                            JobMaterial::from_surface(
                                &node.surface,
                                node.base_color_texture.as_deref(),
                            )
                        })
                    })
            };
            let tiling = job_material
                .as_ref()
                .map(|material| material.tiling)
                .unwrap_or_else(|| sanitized_surface_tiling(node.surface.texture_tiling));
            let mesh_tiling = if job_material.is_some() || node.editable_mesh.as_ref().is_some_and(|m| !m.material_slots.is_empty()) {
                [1.0, 1.0]
            } else {
                tiling
            };
            let editable = if billboard_asset.is_some() {
                None
            } else {
                Self::editable_geometry_in(&mut self.editable_meshes, node, mesh_tiling)
            };
            let custom_mesh = if billboard_asset.is_some() {
                None
            } else {
                editable
                    .as_ref()
                    .map(|(mesh, _, _)| Arc::clone(mesh))
                    .or_else(|| {
                        node.mesh_asset.as_ref().and_then(|reference| {
                            if let Some(binding) = &node.skin {
                                self.skinning.mesh(
                                    scene,
                                    transforms,
                                    id,
                                    asset_root.as_deref()?,
                                    reference,
                                    binding,
                                )
                            } else {
                                self.model_mesh_cache
                                    .get(asset_root.as_deref(), reference)
                                    .ok()
                            }
                        })
                    })
            };
            if billboard_asset.is_none()
                && matches!(node.primitive, Primitive::Empty)
                && custom_mesh.is_none()
            {
                continue;
            }

            let world_model = transforms
                .world_matrix(id)
                .unwrap_or_else(|| node.local_matrix());
            // Sphere2D is a camera-facing disc. Any node whose material
            // declares a billboard mode gets the same treatment: Camera
            // faces the full plane to the camera, CameraYaw only rotates
            // around Y so authored characters/sprites stay upright. The
            // rotation is composed around the node's world pivot, keeping
            // its position (no new pivot semantics on the retained path).
            // Data-driven billboard components override the presentation mesh
            // and derive size and pivot from their resolved asset snapshot.
            let billboard_mode = job_material
                .as_ref()
                .map(|material| material.billboard_mode)
                .unwrap_or(MaterialBillboardMode::None);
            let model = if let Some((asset, _)) = billboard_asset {
                billboard::billboard_model(world_model, camera_position, asset)
            } else {
                match billboard_mode {
                    MaterialBillboardMode::CameraYaw => {
                        billboard_yaw_model(world_model, camera_position)
                    }
                    MaterialBillboardMode::Camera => {
                        billboard_model(world_model, camera_position)
                    }
                    MaterialBillboardMode::None
                        if node.primitive == Primitive::Sphere2D && job_material.is_none() =>
                    {
                        billboard_model(world_model, camera_position)
                    }
                    MaterialBillboardMode::None => world_model,
                }
            };
            // The pivot only compensates the drawn geometry. The authored node
            // transform, gizmos, scripts and children stay on the node origin.
            let geometry_model = if billboard_asset.is_some() {
                model
            } else {
                node_geometry_matrix(model, node)
            };
            let custom_bounds = node.editable_mesh.as_ref().and_then(|m|m.bounds()).or_else(||node
                .mesh_asset
                .as_ref()
                .and_then(|reference| reference.bounds)
                .map(|bounds| {
                    (
                        Vec3::new(bounds[0], bounds[1], bounds[2]),
                        Vec3::new(bounds[3], bounds[4], bounds[5]),
                    )
                })
                .or_else(|| custom_mesh.as_ref().map(|mesh| self.mesh_bounds(mesh))));
            let billboard_bounds = billboard_asset.map(|_| self.billboard_local_bounds);
            let (local_min, local_max) = override_bounds
                .and_then(|(override_id, bounds)| (override_id == id).then_some(bounds))
                .or(custom_bounds)
                .or(billboard_bounds)
                .unwrap_or_else(|| self.local_bounds_for_primitive(node.primitive));
            let span = InstanceGrid::from_node(node).map_or(Vec3::ZERO,InstanceGrid::span);
            let bounds = SceneObjectBounds::from_local_aabb(
                local_min+span.min(Vec3::ZERO), local_max+span.max(Vec3::ZERO), geometry_model);


            let previously_in_stream =
                options.world_streaming_enabled && self.stream_visible_ids.contains(&id);
            let classification = if options.camera_navigation || options.stable_scene_packet {
                // A stable packet must not depend on which objects the moving
                // camera happens to keep inside the exact frustum. World
                // streaming still decides which regions are resident.
                if visibility.stream_allows(camera_position, bounds, previously_in_stream) {
                    SceneVisibility::Visible
                } else {
                    SceneVisibility::OutsideStream
                }
            } else {
                visibility.classify_with_hysteresis(
                    frustum,
                    camera_position,
                    bounds,
                    previously_in_stream,
                )
            };
            match classification {
                SceneVisibility::Visible => {
                    if options.world_streaming_enabled {
                        self.stream_visible_ids.insert(id);
                    }
                }
                SceneVisibility::OutsideFrustum => {
                    if options.world_streaming_enabled {
                        self.stream_visible_ids.insert(id);
                    }
                    // Decode offscreen base-color textures ahead of the camera.
                    // Speculative work fills unused residency only; it never
                    // evicts a resident texture and never delays the visible
                    // lane, which shares the same worker at higher priority.
                    if let (Some(root), Some(texture)) =
                        (asset_root.as_deref(), node.base_color_texture.as_deref())
                    {
                        if let Some(texture_path) = resolve_texture_candidate(root, texture) {
                            let limits = TextureDecodeLimits {
                                max_dimension: options.texture_quality.max_dimension(),
                                ..TextureDecodeLimits::default()
                            };
                            self.texture_ingress.prefetch(
                                &texture_path,
                                root,
                                limits,
                                self.texture_frame.wrapping_add(1),
                            );
                        }
                    }
                    stats.frustum_culled_entities += 1;
                    continue;
                }
                SceneVisibility::OutsideStream => {
                    self.stream_visible_ids.remove(&id);
                    stats.streaming_culled_entities += 1;
                    continue;
                }
            }

            stats.visible_entities += 1;
            let mut base_color = if let Some((asset, tint)) = billboard_asset {
                billboard::base_color(asset, tint)
            } else {
                match node.material.as_ref() {
                Some(reference) => {
                    // Material albedo is linear; the command color is the
                    // sRGB-encoded carrier used by both the CPU rasterizer and
                    // the product instance tint. Selection still brightens the
                    // final display color instead of multiplying NodeColor in.
                    let asset = &reference.asset;
                    let albedo = asset.albedo.map(|value| {
                        if value.is_finite() {
                            value.clamp(0.0, 1.0)
                        } else {
                            1.0
                        }
                    });
                    [
                        linear_to_srgb(albedo[0]),
                        linear_to_srgb(albedo[1]),
                        linear_to_srgb(albedo[2]),
                        (albedo[3] * 255.0).round() as u8,
                    ]
                }
                None => [node.color.r, node.color.g, node.color.b, node.color.a],
                }
            };
            if options.solid_xray_mode {
                base_color[3] = base_color[3].min(120);
                // X-Ray is a renderer-owned alpha override. An authored
                // Opaque/Mask material must blend for the diagnostic view to
                // remain visible; the authored document is never mutated.
                if let Some(material) = job_material.as_mut() {
                    material.alpha_mode = MaterialAlphaMode::Blend;
                }
            }
            if options.focus_node.is_some_and(|focus| focus != id.0 as u64) {
                for channel in &mut base_color[..3] {
                    *channel = ((*channel as f32) * 0.34) as u8;
                }
            }
            let center = bounds.center();
            let geometry_lod = if billboard_asset.is_some() {
                1
            } else if options.camera_navigation || options.stable_scene_packet {
                // Freeze LOD while navigating; recomputing it from the moving
                // projection would change mesh ids and invalidate the packet.
                self.geometry_lod_by_id.get(&id).copied().unwrap_or(1)
            } else if matches!(node.primitive, Primitive::Sphere | Primitive::Cylinder)
                && mesh_override.is_none_or(|(override_id, _)| override_id != id)
            {
                let lod = match options.geometry_detail {
                    GeometryDetailMode::Efficient => 0,
                    GeometryDetailMode::Adaptive => {
                        let projected_radius = projected_radius_pixels(
                            bounds,
                            camera_mode,
                            view,
                            projection_scale_y,
                            viewport_height,
                        );
                        adaptive_geometry_lod(
                            projected_radius,
                            self.geometry_lod_by_id.get(&id).copied(),
                        )
                    }
                    GeometryDetailMode::Detailed => 2,
                };
                if options.geometry_detail == GeometryDetailMode::Adaptive
                    && (self.geometry_lod_by_id.contains_key(&id)
                        || self.geometry_lod_by_id.len() < MAX_GEOMETRY_LOD_HISTORY_ENTRIES)
                {
                    self.geometry_lod_by_id.insert(id, lod);
                }
                lod
            } else if options.geometry_detail == GeometryDetailMode::Adaptive {
                self.geometry_lod_by_id.remove(&id);
                1
            } else {
                1
            };

            let mut custom_edges = editable.as_ref().map(|(_, _, edges)| Arc::clone(edges));
            let billboard_mesh = billboard_asset.and_then(|(asset, _)| {
                let component = node.billboard.as_ref()?;
                let frame = asset.resolved_frame(
                    self.frame_clock.elapsed().as_secs_f32(),
                    component.frame,
                );
                billboard::billboard_needs_unique_uv(asset)
                    .then(|| billboard::billboard_card_mesh(asset, frame))
            });
            let custom_basic = if let Some(mesh) = billboard_mesh.as_ref() {
                custom_edges = Some(Arc::new(primitives::extract_edges(mesh)));
                Some(Arc::new(mesh_to_basic(mesh)))
            } else if billboard_asset.is_some() {
                custom_edges = Some(Arc::clone(&self.billboard_edges));
                Some(Arc::clone(&self.billboard_basic_mesh))
            } else {
                editable
                    .as_ref()
                    .map(|(_, basic, _)| Arc::clone(basic))
                    .or_else(|| {
                        custom_mesh.as_ref().map(|mesh| {
                            if skinned {
                                return Arc::new(mesh_to_basic_with_tiling(mesh, mesh_tiling));
                            }
                            let key = node
                                .mesh_asset
                                .as_ref()
                                .map(|reference| model_basic_key(reference, mesh_tiling))
                                .unwrap_or_else(|| tiling_key(mesh_tiling));
                            if let Some(basic) = self.model_basic_cache.get(&key) {
                                Arc::clone(basic)
                            } else {
                                let basic = Arc::new(mesh_to_basic_with_tiling(mesh, mesh_tiling));
                                self.model_basic_cache.insert(key, Arc::clone(&basic));
                                basic
                            }
                        })
                    })
            };
            let has_material = job_material.is_some();
            let transparent = if billboard_asset.is_some() {
                // Camera-facing cards are inherently per-frame state: scripts
                // swap their bubble textures and visibility while NPCs move.
                // Keeping them in the ordered/dynamic packet lets the retained
                // world packet patch transforms instead of rebuilding for
                // every sprite change.
                true
            } else if node.material.is_some() {
                // Preserve MaterialAsset ordering, including its legacy base
                // alpha behavior.
                job_material
                    .as_ref()
                    .is_some_and(|material| material.alpha_mode == MaterialAlphaMode::Blend)
                    || base_color[3] < u8::MAX
            } else {
                match node.surface.alpha_mode {
                    MaterialAlphaMode::Opaque => base_color[3] < u8::MAX,
                    MaterialAlphaMode::Mask => false,
                    MaterialAlphaMode::Blend => true,
                }
            };
            let double_sided = job_material
                .as_ref()
                .map(|material| material.double_sided)
                .unwrap_or(node.surface.double_sided)
                || node.editable_mesh.is_some()
                || node.mesh_asset.is_some();
            let base_color_texture = if has_material {
                None
            } else {
                node.base_color_texture
                    .as_deref()
                    .map(|path| self.intern_texture_key(path))
            };
            let job = RenderJob {
                id,
                primitive: if billboard_asset.is_some() {
                    Primitive::Empty
                } else {
                    node.primitive
                },
                geometry_lod,
                model: geometry_model,
                base_color,
                is_selected: self.selected_ids.contains(&id),
                distance_squared: (center - camera_position).length_squared(),
                is_transparent: transparent
                    || node.billboard.as_ref().is_some_and(|component| {
                        !component.snapshot.depth_write || !component.snapshot.depth_test
                    }),
                base_color_texture,
                material: job_material,
                sorting_layer: node
                    .billboard
                    .as_ref()
                    .map(|component| component.sorting_key().0)
                    .unwrap_or(0),
                sorting_order: node
                    .billboard
                    .as_ref()
                    .map(|component| component.sorting_key().1)
                    .unwrap_or(0),
                depth_test: node
                    .billboard
                    .as_ref()
                    .map(|component| component.snapshot.depth_test)
                    .unwrap_or(true),
                unlit: node.surface.unlit
                    || billboard_asset.is_some_and(|(asset, _)| !asset.lit),
                // Authored topology has no canonical "outside": a face moved
                // through its own plane must stay visible instead of turning
                // black or disappearing. Tab Mode and imported static meshes
                // are always two-sided; the shader uses abs(N dot L) for them.
                double_sided,
                tiling,
                custom_basic,
                custom_edges,
                skinned,
                custom_key: custom_mesh
                    .as_ref()
                    .map(|mesh| Arc::as_ptr(mesh) as *const () as usize as u64)
                    .unwrap_or(0),
                custom_mesh,
                slot_key: None,
                terrain: None,
                editable_part:false,
            };
            let key = (node.uuid, mesh_tiling[0].to_bits(), mesh_tiling[1].to_bits());
            if let Some(parts) = self.editable_meshes.get(&key).map(|e| Arc::clone(&e.material_parts)).filter(|p| editable.is_some() && !p.is_empty()) {
                if let Some((_,override_mesh))=mesh_override.filter(|(i,m)|*i==id && node.editable_mesh.as_ref().is_some_and(|d|m.indices.len()==d.indices.len())) {
                    let data=node.editable_mesh.as_ref().expect("editable partitions");
                    let fallback_tiling=if node.material.is_some(){[1.0,1.0]}else{sanitized_surface_tiling(node.surface.texture_tiling)};
                    let updated=face_materials::partition(data,override_mesh,fallback_tiling,node.material.as_ref().map(|r|&r.asset));
                    let mut job=job;job.custom_edges=Some(Arc::new(primitives::extract_edges(override_mesh)));
                    face_materials::append_jobs(&mut jobs,job,node,&updated);
                }else{face_materials::append_jobs(&mut jobs, job, node, &parts);}
            } else { jobs.push(job); }
        }

        // Terrain chunks are separate from scene nodes: the runtime streamer
        // owns page residency, while this pass records one draw per
        // predeclared slot. All 81 slots of a node are submitted every frame,
        // including degenerate unassigned ones, so a chunk load, unload or LOD
        // upgrade never changes packet topology. Slot draws are intentionally
        // not frustum-culled: camera movement must not rebuild the packet, and
        // the fixed table bounds the vertex work.
        // An empty chunk set still owns its 81 slots: the node metadata keeps
        // the draws and declarations alive so the first resident page patches
        // geometry instead of changing topology.
        if let Some(terrain) = terrain.filter(|frame| !frame.slot_nodes().is_empty()) {
            let terrain_nodes: HashMap<uuid::Uuid, SceneNodeId> = scene
                .iter()
                .filter(|(_, node)| node.terrain.is_some())
                .map(|(id, node)| (node.uuid, id))
                .collect();
            let slot_nodes: HashMap<uuid::Uuid, &crate::terrain::TerrainNodeSlotInfo> = terrain
                .slot_nodes()
                .iter()
                .map(|info| (info.node, info))
                .collect();
            for draw in terrain_slots.draws() {
                let Some(&node_id) = terrain_nodes.get(&draw.node) else {
                    continue;
                };
                let Some(node) = scene.get(node_id) else {
                    continue;
                };
                if !node.visible {
                    continue;
                }
                let layer_job = slot_nodes.get(&draw.node).and_then(|info| {
                    info.layer_textures
                        .as_ref()
                        .map(|textures| TerrainLayerJob {
                            textures: textures.clone(),
                            tiling: info.layer_tiling,
                        })
                });
                jobs.push(RenderJob {
                    id: node_id,
                    primitive: Primitive::Empty,
                    geometry_lod: crate::terrain::lod_for_slot(draw.slot),
                    editable_part:false,
                    model: draw.model,
                    // Per-vertex preview-color blending carries the terrain
                    // material; the command tint stays white.
                    base_color: [u8::MAX; 4],
                    is_selected: self.selected_ids.contains(&node_id),
                    distance_squared: 0.0,
                    is_transparent: false,
                    sorting_layer: 0,
                    sorting_order: 0,
                    depth_test: true,
                    base_color_texture: None,
                    material: None,
                    unlit: false,
                    double_sided: false,
                    tiling: [1.0, 1.0],
                    custom_mesh: None,
                    custom_basic: Some(Arc::clone(&draw.mesh)),
                    custom_edges: None,
                    skinned: false,
                    custom_key: draw.key,
                    slot_key: Some(draw.key),
                    terrain: Some(TerrainJob {
                        layers: layer_job,
                        assigned: draw.assigned,
                    }),
                });
            }
            // Chunks that exceed the table remain visible through the ordinary
            // path. This is the documented capacity fallback and is reported
            // once per frame by the slot table.
            for entry in terrain_slots.fallback_chunks(terrain) {
                if !frustum.intersects_aabb(
                    Vec3::from_array(entry.bounds.min),
                    Vec3::from_array(entry.bounds.max),
                ) {
                    continue;
                }
                let Some(&node_id) = terrain_nodes.get(&entry.node) else {
                    continue;
                };
                let Some(node) = scene.get(node_id) else {
                    continue;
                };
                if !node.visible {
                    continue;
                }
                let layer_job = slot_nodes.get(&entry.node).and_then(|info| {
                    info.layer_textures
                        .as_ref()
                        .map(|textures| TerrainLayerJob {
                            textures: textures.clone(),
                            tiling: info.layer_tiling,
                        })
                });
                jobs.push(RenderJob {
                    id: node_id,
                    primitive: Primitive::Empty,
                    geometry_lod: entry.lod,
                    editable_part:false,
                    model: entry.model,
                    base_color: [u8::MAX; 4],
                    is_selected: self.selected_ids.contains(&node_id),
                    distance_squared: 0.0,
                    is_transparent: false,
                    sorting_layer: 0,
                    sorting_order: 0,
                    depth_test: true,
                    base_color_texture: None,
                    material: None,
                    unlit: false,
                    double_sided: false,
                    tiling: [1.0, 1.0],
                    custom_mesh: None,
                    custom_basic: Some(Arc::clone(&entry.mesh)),
                    custom_edges: None,
                    skinned: false,
                    custom_key: terrain_chunk_key(entry.node, entry.chunk),
                    slot_key: None,
                    terrain: Some(TerrainJob {
                        layers: layer_job,
                        assigned: true,
                    }),
                });
            }
        }

        // Opaque geometry is grouped by identical primitive/mesh/material so
        // the command list can batch draws. Its order stays camera-independent:
        // camera movement must not invalidate a retained scene packet, because
        // AGB packet replacement re-uploads geometry and textures. Transparent
        // material jobs are the exception: straight alpha is order dependent,
        // so they sort back-to-front by camera distance. Masked geometry stays
        // in the opaque bucket and discards in the shader/rasterizer.
        jobs.sort_by(|a, b| {
            if a.is_transparent != b.is_transparent {
                return a.is_transparent.cmp(&b.is_transparent);
            }
            if a.is_transparent {
                return a
                    .sorting_layer
                    .cmp(&b.sorting_layer)
                    .then_with(|| a.sorting_order.cmp(&b.sorting_order))
                    .then_with(|| b.distance_squared.total_cmp(&a.distance_squared))
                    .then_with(|| a.id.0.cmp(&b.id.0));
            }
            primitive_batch_key(a.primitive)
                .cmp(&primitive_batch_key(b.primitive))
                .then_with(|| a.custom_key.cmp(&b.custom_key))
                .then_with(|| a.geometry_lod.cmp(&b.geometry_lod))
                .then_with(|| {
                    a.tiling[0]
                        .to_bits()
                        .cmp(&b.tiling[0].to_bits())
                        .then_with(|| a.tiling[1].to_bits().cmp(&b.tiling[1].to_bits()))
                })
                .then_with(|| a.unlit.cmp(&b.unlit))
                .then_with(|| a.double_sided.cmp(&b.double_sided))
                .then_with(|| a.base_color_texture.cmp(&b.base_color_texture))
                .then_with(|| {
                    a.material.as_ref().map(|m| &m.textures)
                        .cmp(&b.material.as_ref().map(|m| &m.textures))
                })
                .then_with(|| a.id.0.cmp(&b.id.0))
        });

        self.world_transforms = Some(world_transforms);
        (jobs, stats)
    }

    fn build_shadows(
        &mut self,
        scene: &SceneGraph,
        camera: Vec3,
        environment: Option<&crate::environment_frame::EnvironmentFrame>,
        mesh_override: Option<(SceneNodeId, &MeshData)>,
        terrain: Option<&TerrainRenderFrame>,
    ) -> Option<crate::shadow_frame::ShadowFrame> {
        use crate::shadow_frame::*;
        self.shadow_budget_exceeded = false;
        let terrain_key = terrain.map_or(0, TerrainRenderFrame::shadow_signature);
        let Some(env) = environment.filter(|e| {
            e.settings.shadows.enabled
                && e.settings.shadows.strength > 0.0
                && e.sun.max_element() > 0.0
        }) else {
            self.shadow_geometry = None;
            return None;
        };
        let settings = env.settings.shadows;
        let resolution = settings.resolution as u32;
        let vp = if env.improved() {
            fitted_directional_projection(
                env.sun_direction,
                camera,
                env.inverse_view_projection,
                settings.distance,
                resolution,
            )
        } else {
            directional_projection(env.sun_direction, camera, settings.distance, resolution)
        };
        if mesh_override.is_none()
            && self.shadow_geometry_revision == scene.geometry_revision()
            && self.shadow_terrain_key == terrain_key
        {
            if let Some(geometry) = self
                .shadow_geometry
                .as_ref()
                .filter(|g| g.view_projection == vp && g.resolution == resolution)
            {
                return Some(ShadowFrame {
                    geometry: Arc::clone(geometry),
                    settings,
                    camera,
                    improved: env.improved(),
                    materials: Vec::new(),
                });
            }
        }
        let transforms = &self
            .world_transforms
            .as_ref()
            .expect("collected scene transforms")
            .1;
        let mut casters = Vec::new();
        let mut triangles: usize = 0;
        let mut unique_meshes = HashSet::new();
        let mut mesh_bytes = 0;
        for (id, node) in scene.iter() {
            if !node.visible
                || self.hlod.is_proxy(id)
                || !node.casts_shadows
                || node.terrain.is_some()
                || (node.billboard.is_some()
                    && !node
                        .billboard
                        .as_ref()
                        .is_some_and(|component| component.snapshot.casts_shadows))
                || node.color.a < 255
                || (node.primitive == Primitive::Empty
                    && node.billboard.is_none()
                    && node.mesh_asset.is_none()
                    && node.editable_mesh.is_none())
            {
                continue;
            }
            let model = transforms
                .world_matrix(id)
                .unwrap_or_else(|| node.local_matrix());
            let model = if let Some(component) = node.billboard.as_ref() {
                billboard::billboard_shadow_model(model, &component.snapshot)
            } else {
                node_geometry_matrix(model, node)
            };
            if !model.is_finite() {
                continue;
            }
            let editable = Self::editable_geometry_in(
                &mut self.editable_meshes,
                node,
                sanitized_surface_tiling(node.surface.texture_tiling),
            );
            let part_key=(node.uuid,1.0f32.to_bits(),1.0f32.to_bits());
            if let Some(parts)=self.editable_meshes.get(&part_key).map(|e|Arc::clone(&e.material_parts)).filter(|p|editable.is_some() && !p.is_empty() && mesh_override.is_none_or(|(i,_)|i!=id)) {
                if !face_materials::admit_shadows(&mut casters,face_materials::shadow_parts(node,model,&parts),&mut triangles,&mut mesh_bytes,&mut unique_meshes,[MAX_SHADOW_CASTERS,MAX_SHADOW_TRIANGLES,MAX_SHADOW_MESH_BYTES]) {
                    self.shadow_geometry=None;self.shadow_budget_exceeded=true;return None;
                }
                continue;
            }
            let mesh = if let Some((_, m)) = mesh_override.filter(|(i, _)| *i == id) {
                // Admission precedes copying editable geometry into a second frame mesh.
                let bytes = m
                    .positions
                    .len()
                    .saturating_mul(32)
                    .saturating_add(m.indices.len().saturating_mul(4));
                if bytes.saturating_add(mesh_bytes) > MAX_SHADOW_MESH_BYTES
                    || triangles.saturating_add(m.indices.len() / 3) > MAX_SHADOW_TRIANGLES
                {
                    self.shadow_geometry = None;
                    self.shadow_budget_exceeded = true;
                    return None;
                }
                Arc::new(mesh_to_basic(m))
            } else if node.billboard.is_some() {
                Arc::clone(&self.billboard_basic_mesh)
            } else if let Some((_, basic, _)) = editable {
                basic
            } else {
                match node.primitive {
                    Primitive::Plane => Arc::clone(&self.plane_basic_mesh),
                    Primitive::Capsule => Arc::clone(&self.capsule_detail.basic_mesh),
                    Primitive::Cylinder => Arc::clone(&self.cylinder_detail.level(1).basic_mesh),
                    Primitive::Sphere => Arc::clone(&self.sphere_detail.level(1).basic_mesh),
                    Primitive::Wedge => Arc::clone(&self.wedge_detail.basic_mesh),
                    Primitive::Torus => Arc::clone(&self.torus_detail.basic_mesh),
                    Primitive::Prism => Arc::clone(&self.prism_detail.basic_mesh),
                    Primitive::Sphere2D => Arc::clone(&self.sphere2d_detail.basic_mesh),
                    _ => Arc::clone(&self.cube_basic_mesh),
                }
            };
            let grid = InstanceGrid::from_node(node);
            let copies = grid.map_or(1,InstanceGrid::count) as usize;
            triangles += (mesh.indices.len() / 3)*copies;
            if unique_meshes.insert(Arc::as_ptr(&mesh) as usize) {
                mesh_bytes += mesh.vertices.len() * 32 + mesh.indices.len() * 4;
            }
            if casters.len()+copies > MAX_SHADOW_CASTERS
                || triangles > MAX_SHADOW_TRIANGLES
                || mesh_bytes > MAX_SHADOW_MESH_BYTES
            {
                // Never silently render a partial set, which would make shadows disappear arbitrarily.
                self.shadow_geometry = None;
                self.shadow_budget_exceeded = true;
                return None;
            }
            let caster = ShadowCaster {
                mesh,
                model,
                material: node
                    .material
                    .as_ref()
                    .map(|reference| &reference.asset)
                    .filter(|asset| asset.alpha_mode == MaterialAlphaMode::Mask)
                    .map(|asset| crate::shadow_frame::ShadowCasterMaterial {
                        alpha_cutoff: asset.alpha_cutoff,
                        base_color_texture: asset.base_color_texture.as_deref().map(Arc::from),
                    }),
            };
            if let Some(grid) = grid {
                casters.extend(grid.transforms(model).map(|model| ShadowCaster { model, ..caster.clone() }));
            } else {
                casters.push(caster);
            }
        }
        // Terrain chunks join the caster pass only when the owning terrain node
        // enables `casts_shadows`. Only LOD0 is admitted: the visible LOD0 set
        // is the 3x3 critical ring, so the bound is 9 nodes per terrain node
        // and shadow detail never degrades with distance. Lower LODs stay
        // visible-only; a distant chunk that has no LOD0 page casts no shadow.
        if let Some(terrain) = terrain {
            let terrain_nodes: HashMap<uuid::Uuid, SceneNodeId> = scene
                .iter()
                .filter(|(_, node)| node.terrain.is_some())
                .map(|(id, node)| (node.uuid, id))
                .collect();
            let mut terrain_casters = 0usize;
            for entry in terrain.chunks().iter().filter(|entry| entry.lod == 0) {
                let Some(&node_id) = terrain_nodes.get(&entry.node) else {
                    continue;
                };
                let Some(node) = scene.get(node_id) else {
                    continue;
                };
                if !node.visible || !node.casts_shadows || node.color.a < 255 {
                    continue;
                }
                if terrain_casters >= TERRAIN_MAX_SLOT_SHADOW_CASTERS {
                    self.shadow_geometry = None;
                    self.shadow_budget_exceeded = true;
                    return None;
                }
                let mesh = Arc::clone(&entry.mesh);
                let bytes = mesh.vertices.len() * 32 + mesh.indices.len() * 4;
                triangles = triangles.saturating_add(mesh.indices.len() / 3);
                mesh_bytes = mesh_bytes.saturating_add(bytes);
                if casters.len() >= MAX_SHADOW_CASTERS
                    || triangles > MAX_SHADOW_TRIANGLES
                    || mesh_bytes > MAX_SHADOW_MESH_BYTES
                {
                    self.shadow_geometry = None;
                    self.shadow_budget_exceeded = true;
                    return None;
                }
                casters.push(ShadowCaster {
                    mesh,
                    model: entry.model,
                    material: None,
                });
                terrain_casters += 1;
            }
        }
        if casters.is_empty() {
            self.shadow_geometry = None;
            return None;
        }
        let geometry = ShadowGeometry::new(vp, resolution, casters);
        if self
            .shadow_geometry
            .as_ref()
            .is_none_or(|old| old.key != geometry.key)
        {
            self.shadow_geometry = Some(Arc::new(geometry));
        }
        self.shadow_geometry_revision = if mesh_override.is_none() {
            scene.geometry_revision()
        } else {
            0
        };
        self.shadow_terrain_key = terrain_key;
        Some(ShadowFrame {
            geometry: Arc::clone(self.shadow_geometry.as_ref().unwrap()),
            settings,
            camera,
            improved: env.improved(),
            materials: Vec::new(),
        })
    }

    /// Collect the retained local-shadow caster list.
    ///
    /// The list is the union of scene casters admitted for any authored
    /// shadow-casting local light. It deliberately ignores which lights currently own
    /// an atlas slot, so a selection change is frame state only and never
    /// rebuilds packet topology. Terrain contributes only LOD0 chunks and Mask
    /// materials travel with their authored cutoff, exactly like the
    /// directional pass.
    fn build_local_shadow_casters(
        &mut self,
        scene: &SceneGraph,
        mesh_override: Option<(SceneNodeId, &MeshData)>,
        terrain: Option<&TerrainRenderFrame>,
    ) -> Option<Arc<LocalShadowCasterFrame>> {
        use crate::shadow_frame::ShadowCaster;
        self.local_shadow_budget_exceeded = false;
        let requested = scene.iter().any(|(_, node)| {
            node.light.as_ref().is_some_and(|light| {
                light.enabled
                    && !light.baked
                    && light.casts_shadows
                    && light.intensity > 0.0
                    && light.range > 0.05
                    && light.range <= crate::local_shadow_frame::LOCAL_SHADOW_MAX_RANGE
            })
        });
        if !requested {
            self.local_shadow_casters = None;
            return None;
        }
        let terrain_key = terrain.map_or(0, TerrainRenderFrame::shadow_signature);
        if mesh_override.is_none()
            && self.local_shadow_casters_revision == scene.geometry_revision()
            && self.local_shadow_casters_terrain_key == terrain_key
        {
            if let Some(frame) = &self.local_shadow_casters {
                return Some(Arc::clone(frame));
            }
        }
        let transforms = &self
            .world_transforms
            .as_ref()
            .expect("collected scene transforms")
            .1;
        let mut casters = Vec::new();
        let mut triangles = 0usize;
        let mut unique_meshes = HashSet::new();
        let mut mesh_bytes = 0usize;
        for (id, node) in scene.iter() {
            if !node.visible
                || self.hlod.is_proxy(id)
                || !node.casts_shadows
                || node.terrain.is_some()
                || (node.billboard.is_some()
                    && !node
                        .billboard
                        .as_ref()
                        .is_some_and(|component| component.snapshot.casts_shadows))
                || node.color.a < 255
                || (node.primitive == Primitive::Empty
                    && node.billboard.is_none()
                    && node.mesh_asset.is_none()
                    && node.editable_mesh.is_none())
            {
                continue;
            }
            let model = transforms
                .world_matrix(id)
                .unwrap_or_else(|| node.local_matrix());
            let model = if let Some(component) = node.billboard.as_ref() {
                billboard::billboard_shadow_model(model, &component.snapshot)
            } else {
                node_geometry_matrix(model, node)
            };
            if !model.is_finite() {
                continue;
            }
            let editable = Self::editable_geometry_in(
                &mut self.editable_meshes,
                node,
                sanitized_surface_tiling(node.surface.texture_tiling),
            );
            let part_key=(node.uuid,1.0f32.to_bits(),1.0f32.to_bits());
            if let Some(parts)=self.editable_meshes.get(&part_key).map(|e|Arc::clone(&e.material_parts)).filter(|p|editable.is_some() && !p.is_empty() && mesh_override.is_none_or(|(i,_)|i!=id)) {
                if !face_materials::admit_shadows(&mut casters,face_materials::shadow_parts(node,model,&parts),&mut triangles,&mut mesh_bytes,&mut unique_meshes,[MAX_LOCAL_SHADOW_CASTERS,MAX_LOCAL_SHADOW_TRIANGLES,MAX_LOCAL_SHADOW_MESH_BYTES]) {
                    self.local_shadow_casters=None;self.local_shadow_budget_exceeded=true;return None;
                }
                continue;
            }
            let mesh = if let Some((_, mesh)) = mesh_override.filter(|(i, _)| *i == id) {
                Arc::new(mesh_to_basic(mesh))
            } else if node.billboard.is_some() {
                Arc::clone(&self.billboard_basic_mesh)
            } else if let Some((_, basic, _)) = editable {
                basic
            } else {
                match node.primitive {
                    Primitive::Plane => Arc::clone(&self.plane_basic_mesh),
                    Primitive::Capsule => Arc::clone(&self.capsule_detail.basic_mesh),
                    Primitive::Cylinder => Arc::clone(&self.cylinder_detail.level(1).basic_mesh),
                    Primitive::Sphere => Arc::clone(&self.sphere_detail.level(1).basic_mesh),
                    Primitive::Wedge => Arc::clone(&self.wedge_detail.basic_mesh),
                    Primitive::Torus => Arc::clone(&self.torus_detail.basic_mesh),
                    Primitive::Prism => Arc::clone(&self.prism_detail.basic_mesh),
                    Primitive::Sphere2D => Arc::clone(&self.sphere2d_detail.basic_mesh),
                    _ => Arc::clone(&self.cube_basic_mesh),
                }
            };
            let grid = InstanceGrid::from_node(node);
            let copies = grid.map_or(1,InstanceGrid::count) as usize;
            triangles += (mesh.indices.len() / 3)*copies;
            if unique_meshes.insert(Arc::as_ptr(&mesh) as usize) {
                mesh_bytes += mesh.vertices.len() * 32 + mesh.indices.len() * 4;
            }
            if casters.len()+copies > MAX_LOCAL_SHADOW_CASTERS
                || triangles > MAX_LOCAL_SHADOW_TRIANGLES
                || mesh_bytes > MAX_LOCAL_SHADOW_MESH_BYTES
            {
                self.local_shadow_casters = None;
                self.local_shadow_budget_exceeded = true;
                return None;
            }
            let caster = ShadowCaster {
                mesh,
                model,
                material: node
                    .material
                    .as_ref()
                    .map(|reference| &reference.asset)
                    .filter(|asset| asset.alpha_mode == MaterialAlphaMode::Mask)
                    .map(|asset| crate::shadow_frame::ShadowCasterMaterial {
                        alpha_cutoff: asset.alpha_cutoff,
                        base_color_texture: asset.base_color_texture.as_deref().map(Arc::from),
                    }),
            };
            if let Some(grid) = grid {
                casters.extend(grid.transforms(model).map(|model| ShadowCaster { model, ..caster.clone() }));
            } else {
                casters.push(caster);
            }
        }
        if let Some(terrain) = terrain {
            let terrain_nodes: HashMap<uuid::Uuid, SceneNodeId> = scene
                .iter()
                .filter(|(_, node)| node.terrain.is_some())
                .map(|(id, node)| (node.uuid, id))
                .collect();
            let mut terrain_casters = 0usize;
            for entry in terrain.chunks().iter().filter(|entry| entry.lod == 0) {
                let Some(&node_id) = terrain_nodes.get(&entry.node) else {
                    continue;
                };
                let Some(node) = scene.get(node_id) else {
                    continue;
                };
                if !node.visible || !node.casts_shadows || node.color.a < 255 {
                    continue;
                }
                if terrain_casters >= TERRAIN_MAX_SLOT_SHADOW_CASTERS {
                    self.local_shadow_casters = None;
                    self.local_shadow_budget_exceeded = true;
                    return None;
                }
                let mesh = Arc::clone(&entry.mesh);
                triangles = triangles.saturating_add(mesh.indices.len() / 3);
                mesh_bytes =
                    mesh_bytes.saturating_add(mesh.vertices.len() * 32 + mesh.indices.len() * 4);
                if casters.len() >= MAX_LOCAL_SHADOW_CASTERS
                    || triangles > MAX_LOCAL_SHADOW_TRIANGLES
                    || mesh_bytes > MAX_LOCAL_SHADOW_MESH_BYTES
                {
                    self.local_shadow_casters = None;
                    self.local_shadow_budget_exceeded = true;
                    return None;
                }
                casters.push(ShadowCaster {
                    mesh,
                    model: entry.model,
                    material: None,
                });
                terrain_casters += 1;
            }
        }
        if casters.is_empty() {
            self.local_shadow_casters = None;
            return None;
        }
        let frame = Arc::new(LocalShadowCasterFrame::new(casters));
        if self
            .local_shadow_casters
            .as_ref()
            .is_none_or(|old| old.content_key != frame.content_key)
        {
            self.local_shadow_casters = Some(Arc::clone(&frame));
        }
        self.local_shadow_casters_revision = if mesh_override.is_none() {
            scene.geometry_revision()
        } else {
            0
        };
        self.local_shadow_casters_terrain_key = terrain_key;
        Some(frame)
    }

    /// Render the scene and return the pixel buffer.
    ///
    /// This is the main entry point. Call once per frame.
    pub fn render(
        &mut self,
        scene: &SceneGraph,
        camera: &Camera,
        vp_w: f32,
        vp_h: f32,
        selected: &[SceneNodeId],
        bg_color: [u8; 4],
        light_dir: Vec3,
        options: RenderOptions,
        mesh_override: Option<(SceneNodeId, &MeshData)>,
    ) -> &[u8] {
        let frame = self.build_frame(
            scene,
            camera,
            vp_w,
            vp_h,
            selected,
            bg_color,
            light_dir,
            options,
            mesh_override,
        );
        self.stats = frame.stats.clone();
        rasterize_basic_scene_frame(&frame, &mut self.framebuffer);
        self.framebuffer.pixels()
    }

    pub fn build_frame(
        &mut self,
        scene: &SceneGraph,
        camera: &Camera,
        vp_w: f32,
        vp_h: f32,
        selected: &[SceneNodeId],
        bg_color: [u8; 4],
        light_dir: Vec3,
        options: RenderOptions,
        mesh_override: Option<(SceneNodeId, &MeshData)>,
    ) -> SceneRenderFrame {
        self.build_frame_with_terrain(
            scene,
            camera,
            vp_w,
            vp_h,
            selected,
            bg_color,
            light_dir,
            options,
            mesh_override,
            None,
        )
    }

    /// Build a frame and append the fixed terrain slot table of a retained
    /// terrain frame.
    ///
    /// Every terrain node declares 81 slots and submits one draw per slot, so
    /// chunk residency changes patch geometry instead of packet topology.
    /// Chunks use the opaque scene path with a white command tint; layer
    /// textures and per-vertex preview colors carry the terrain albedo. LOD0
    /// chunks join the directional shadow pass when the terrain node enables
    /// `casts_shadows`.
    #[allow(clippy::too_many_arguments)]
    pub fn build_frame_with_terrain(
        &mut self,
        scene: &SceneGraph,
        camera: &Camera,
        vp_w: f32,
        vp_h: f32,
        selected: &[SceneNodeId],
        bg_color: [u8; 4],
        light_dir: Vec3,
        options: RenderOptions,
        mesh_override: Option<(SceneNodeId, &MeshData)>,
        terrain: Option<&TerrainRenderFrame>,
    ) -> SceneRenderFrame {
        let profile = scene_profile_enabled();
        let profile_started = std::time::Instant::now();
        let w = (vp_w as u32).max(1);
        let h = (vp_h as u32).max(1);

        let view = camera.view_matrix();
        let proj = camera.projection_matrix(vp_w, vp_h);
        let vp = proj * view;
        let frustum = Frustum::from_matrix(&vp);
        let environment = crate::environment_frame::EnvironmentFrame::new(
            options
                .environment_override
                .clone()
                .unwrap_or_else(|| scene.environment().clone()),
            vp,
        );
        let light_dir = environment
            .as_ref()
            .map(|env| env.sun_direction)
            .unwrap_or_else(|| light_dir.normalize());
        let cam_eye = camera.eye();
        let particle_options = options.particles.clone();
        let particle_dt = options.particle_dt.clamp(0.0, 0.1);
        let particle_asset_root = self.asset_root.clone();
        self.terrain_slots.update(terrain);
        let mut terrain_slots = std::mem::take(&mut self.terrain_slots);
        let (jobs, mut stats) = self.collect_render_jobs(
            scene,
            &frustum,
            cam_eye,
            camera.mode,
            view,
            proj.y_axis.y,
            h as f32,
            selected,
            &options,
            mesh_override,
            terrain,
            &terrain_slots,
        );
        let profile_collect_ms = profile_started.elapsed().as_secs_f64() * 1000.0;
        self.terrain_slots = std::mem::take(&mut terrain_slots);
        let shadows_started = std::time::Instant::now();
        let shadows =
            self.build_shadows(scene, cam_eye, environment.as_ref(), mesh_override, terrain);
        let profile_shadow_ms = shadows_started.elapsed().as_secs_f64() * 1000.0;
        let local_shadow_casters = self.build_local_shadow_casters(scene, mesh_override, terrain);
        let local_shadows = local_shadow_casters.as_ref().and_then(|casters| {
            let lights =
                crate::local_shadow_frame::select_local_shadow_lights(scene, cam_eye, &frustum);
            if lights.is_empty() {
                return None;
            }
            Some(Arc::new(
                crate::local_shadow_frame::build_local_shadow_frame(lights, casters.as_ref()),
            ))
        });

        // The residency cache uses the full project texture budget. The
        // per-frame admission cap only limits newly decoded bytes; resident
        // hits are free. Splitting the cache in half rejected textures that
        // were already decoded and caused decode/evict churn in textured
        // scenes.
        self.texture_frame = self.texture_frame.wrapping_add(1).max(1);
        let texture_frame = self.texture_frame;
        let texture_budget_bytes = options.texture_quality.cache_budget_bytes();
        // The full budget belongs to resident textures. The per-frame admission
        // cap is additional transient headroom, not a slice taken away from the
        // working set. Subtracting it made a city with ~27 facade textures
        // evict and re-decode the same pages every frame.
        let texture_resident_budget = texture_budget_bytes;
        let texture_frame_budget = texture_budget_bytes / 4;
        let texture_max_dimension = options.texture_quality.max_dimension();
        if texture_max_dimension != self.texture_max_dimension {
            self.texture_max_dimension = texture_max_dimension;
            self.texture_ingress.clear();
        }
        self.texture_ingress.set_budget(texture_resident_budget);
        self.texture_ingress.set_frame_budget(texture_frame_budget);
        let texture_limits = TextureDecodeLimits {
            max_dimension: texture_max_dimension,
            ..TextureDecodeLimits::default()
        };
        self.texture_ingress.poll_prefetch(texture_frame);

        let cube_mesh = &self.cube_mesh;
        let cube_basic_mesh = Arc::clone(&self.cube_basic_mesh);
        let cube_edges = self.cube_edges.as_slice();
        let capsule_detail = &self.capsule_detail;
        let cylinder_detail = &self.cylinder_detail;
        let sphere_detail = &self.sphere_detail;
        let wedge_detail = &self.wedge_detail;
        let torus_detail = &self.torus_detail;
        let prism_detail = &self.prism_detail;
        let sphere2d_detail = &self.sphere2d_detail;
        let plane_mesh = &self.plane_mesh;
        let plane_basic_mesh = Arc::clone(&self.plane_basic_mesh);
        let plane_edges = self.plane_edges.as_slice();
        let override_edges = mesh_override.map(|(_, mesh)| primitives::extract_edges(mesh));
        let override_basic_mesh = mesh_override.map(|(_, mesh)| Arc::new(mesh_to_basic(mesh)));
        let mut commands = BasicCommandList::with_capacity(
            jobs.len().saturating_add(6),
            4 + usize::from(override_basic_mesh.is_some()),
        );
        commands.time_seconds = self.frame_clock.elapsed().as_secs_f32();
        commands.clear(bg_color);
        // Baked resources are frame state: a new bake changes the fixed slot
        // table and instance bits, never the retained packet topology.
        let baked_frame = self.baked_lighting.frame(cam_eye.to_array());
        commands.set_baked_lighting(baked_frame.clone());
        commands.packet_reuse = options.scene_packet_reuse;
        commands.camera_eye = cam_eye;
        commands.environment = environment;
        commands.optimized_improved = options
            .environment_override
            .as_ref()
            .unwrap_or_else(|| scene.environment())
            .technology
            == raf_core::environment::LightingTechnology::OptimizedImproved;
        commands.shadows = shadows;
        commands.shadow_budget_exceeded = self.shadow_budget_exceeded;
        commands.local_shadow_casters = local_shadow_casters;
        commands.local_shadow_budget_exceeded = self.local_shadow_budget_exceeded;
        commands.local_shadows = local_shadows;
        commands.entity_lights = crate::entity_lights_frame::collect_entity_lights(
            scene,
            view,
            proj,
            cam_eye,
            crate::cluster_lighting::ClusterTier::High,
            commands.local_shadows.as_deref(),
        );
        commands.entity_lights.local_shadows = commands.local_shadows.clone();
        // Mask casters carry their authored cutoff and base-color texture into
        // the shadow pass. The frame-local material row is aligned with the
        // cached caster list so a packet patch can resolve it without touching
        // the shadow geometry identity.
        let caster_materials: Vec<Option<(f32, Option<Arc<str>>)>> = commands
            .shadows
            .as_ref()
            .map(|shadow| {
                shadow
                    .geometry
                    .casters
                    .iter()
                    .map(|caster| {
                        caster.material.as_ref().map(|material| {
                            (material.alpha_cutoff, material.base_color_texture.clone())
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut caster_material_rows = Vec::with_capacity(caster_materials.len());
        for material in caster_materials {
            let Some((alpha_cutoff, texture)) = material else {
                caster_material_rows.push(None);
                continue;
            };
            let texture_id = texture.and_then(|path| {
                Self::resolve_base_color_texture(
                    self.asset_root.as_deref(),
                    &mut self.texture_paths,
                    &mut self.texture_ingress,
                    &path,
                    texture_limits,
                    texture_frame,
                )
                .ok()
                .map(|texture| commands.register_texture(texture))
            });
            let mut textures = [None; MATERIAL_TEXTURE_SLOTS];
            textures[0] = texture_id;
            caster_material_rows.push(Some(commands.register_material(MeshMaterial {
                alpha_mode: MaterialAlphaMode::Mask,
                alpha_cutoff,
                textures,
                ..MeshMaterial::default()
            })));
            // (terrain fields keep their MeshMaterial::default values)
        }
        if let Some(shadow) = commands.shadows.as_mut() {
            shadow.materials = caster_material_rows;
        }
        // Local-shadow Mask casters need the same frame-local material rows as
        // the directional pass. The rows are aligned with the retained local
        // caster list, not with the selected atlas slots.
        let local_caster_materials: Vec<Option<(f32, Option<Arc<str>>)>> = commands
            .local_shadow_casters
            .as_ref()
            .map(|local| {
                local
                    .casters
                    .iter()
                    .map(|caster| {
                        caster.material.as_ref().map(|material| {
                            (material.alpha_cutoff, material.base_color_texture.clone())
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut local_material_rows = Vec::with_capacity(local_caster_materials.len());
        for material in local_caster_materials {
            let Some((alpha_cutoff, texture)) = material else {
                local_material_rows.push(None);
                continue;
            };
            let texture_id = texture.and_then(|path| {
                Self::resolve_base_color_texture(
                    self.asset_root.as_deref(),
                    &mut self.texture_paths,
                    &mut self.texture_ingress,
                    &path,
                    texture_limits,
                    texture_frame,
                )
                .ok()
                .map(|texture| commands.register_texture(texture))
            });
            let mut textures = [None; MATERIAL_TEXTURE_SLOTS];
            textures[0] = texture_id;
            local_material_rows.push(Some(commands.register_material(MeshMaterial {
                alpha_mode: MaterialAlphaMode::Mask,
                alpha_cutoff,
                textures,
                ..MeshMaterial::default()
            })));
        }
        commands.local_shadow_materials = local_material_rows;

        let commands_started = std::time::Instant::now();
        let mut profile_texture_ms = 0.0;
        let mut profile_draw_ms = 0.0;
        let mut profile_edge_ms = 0.0;
        let use_tonality = options.solid_face_tonality;
        let mut grid_drawn = false;
        // The slot table is packet topology and must exist before the first
        // chunk arrives. Declaring it here keeps chunk loads on
        // `patch_frame_meshes` with no packet key or command change. A slot
        // table for a node that the scene no longer contains is not declared,
        // so a scene without terrain keeps the scene-only packet unchanged.
        let scene_terrain_nodes: HashSet<uuid::Uuid> = scene
            .iter()
            .filter(|(_, node)| node.terrain.is_some())
            .map(|(_, node)| node.uuid)
            .collect();
        for draw in self.terrain_slots.draws() {
            if !scene_terrain_nodes.contains(&draw.node) {
                continue;
            }
            commands.declare_mesh_slot(draw.key, draw.capacity_vertices, draw.capacity_indices);
        }
        // A packet can bind one fixed terrain layer texture set. The lowest
        // node UUID with a fully resolved set owns it, which keeps the choice
        // independent of job ordering; any node with a different set keeps the
        // vertex-color preview blend.
        let canonical_terrain_layers = terrain.and_then(|frame| {
            frame
                .slot_nodes()
                .iter()
                .find_map(|info| info.layer_textures.clone())
        });
        let mut terrain_layers_bound = false;
        for job in &jobs {
            if job.is_transparent && !grid_drawn {
                // Keep back-to-front sorting, but let layered executors retain
                // the opaque geometry when the camera changes this order.
                commands.begin_ordered_draws();
                if options.show_grid_3d && matches!(camera.mode, CameraMode::Perspective) {
                    record_world_grid(
                        &mut commands,
                        options.grid_spacing,
                        options.grid_load_distance,
                        options.grid_y,
                        options.grid_no_depth_test,
                    );
                }
                grid_drawn = true;
            }

            let job_override_mesh = mesh_override.and_then(|(override_id, override_mesh)| {
                (override_id == job.id && !job.editable_part).then_some(override_mesh)
            });

            let mesh_tiling = if job.material.is_some() {
                // Material tiling is applied to every sampled slot by the
                // shader/CPU rasterizer. Baking it into the vertex UV would
                // double the repeat and force one mesh variant per material.
                [1.0, 1.0]
            } else {
                job.tiling
            };
            let (basic_mesh, triangle_count): (Arc<BasicMesh>, u32) =
                if let Some(job_override_mesh) = job_override_mesh {
                    let basic = if mesh_tiling == [1.0, 1.0] {
                        override_basic_mesh
                            .as_ref()
                            .map(Arc::clone)
                            .unwrap_or_else(|| Arc::new(mesh_to_basic(job_override_mesh)))
                    } else {
                        Arc::new(mesh_to_basic_with_tiling(job_override_mesh, mesh_tiling))
                    };
                    (basic, job_override_mesh.triangle_count() as u32)
                } else if let (Some(custom), Some(basic)) = (&job.custom_mesh, &job.custom_basic) {
                    (Arc::clone(basic), custom.triangle_count() as u32)
                } else if let Some(basic) = &job.custom_basic {
                    // BasicMesh-only producers such as terrain supply no
                    // MeshData companion. The index list is the submitted work.
                    (
                        Arc::clone(basic),
                        (basic.indices.len() / 3).min(u32::MAX as usize) as u32,
                    )
                } else {
                    let (mesh, base_basic) = match job.primitive {
                        Primitive::Capsule => {
                            (&capsule_detail.mesh, Arc::clone(&capsule_detail.basic_mesh))
                        }
                        Primitive::Cube => (cube_mesh, Arc::clone(&cube_basic_mesh)),
                        Primitive::Cylinder => {
                            let detail = cylinder_detail.level(job.geometry_lod);
                            (&detail.mesh, Arc::clone(&detail.basic_mesh))
                        }
                        Primitive::Sphere => {
                            let detail = sphere_detail.level(job.geometry_lod);
                            (&detail.mesh, Arc::clone(&detail.basic_mesh))
                        }
                        Primitive::Wedge => {
                            (&wedge_detail.mesh, Arc::clone(&wedge_detail.basic_mesh))
                        }
                        Primitive::Torus => {
                            (&torus_detail.mesh, Arc::clone(&torus_detail.basic_mesh))
                        }
                        Primitive::Prism => {
                            (&prism_detail.mesh, Arc::clone(&prism_detail.basic_mesh))
                        }
                        Primitive::Sphere2D => (
                            &sphere2d_detail.mesh,
                            Arc::clone(&sphere2d_detail.basic_mesh),
                        ),
                        Primitive::Plane => (plane_mesh, Arc::clone(&plane_basic_mesh)),
                        _ => (cube_mesh, Arc::clone(&cube_basic_mesh)),
                    };
                    let basic = tiled_primitive_basic(
                        &mut self.primitive_tiling_cache,
                        PrimitiveTilingKey {
                            primitive: primitive_batch_key(job.primitive),
                            lod: job.geometry_lod,
                            tiling: [mesh_tiling[0].to_bits(), mesh_tiling[1].to_bits()],
                        },
                        &base_basic,
                        mesh_tiling,
                    );
                    (basic, mesh.triangle_count() as u32)
                };

            let color = if job.is_selected {
                [
                    job.base_color[0].saturating_add(30),
                    job.base_color[1].saturating_add(30),
                    job.base_color[2].saturating_add(30),
                    job.base_color[3],
                ]
            } else {
                job.base_color
            };

            let texture_started = std::time::Instant::now();
            let texture_id = match (job.material.is_none(), job.base_color_texture.as_deref()) {
                // The visible node keeps its previous admitted texture (or the
                // resident placeholder) while a queued decode completes, so
                // this frame never blocks on PNG decode.
                (true, Some(path)) => Self::resolve_visible_texture(
                    self.asset_root.as_deref(),
                    &mut self.texture_paths,
                    &mut self.node_texture_paths,
                    &mut self.texture_key_cache,
                    &mut self.texture_ingress,
                    job.id,
                    path,
                    texture_limits,
                    texture_frame,
                )
                .ok()
                .map(|texture| commands.register_texture(texture)),
                _ => None,
            };
            // Terrain layer materials resolve their four base-color images
            // through the same budgeted ingress as scene base colors. If any
            // layer is missing, the chunk keeps the vertex-color preview.
            let terrain_material_id = job.terrain.as_ref().and_then(|terrain| {
                let layers = terrain.layers.as_ref()?;
                if canonical_terrain_layers.as_ref() != Some(&layers.textures) {
                    return None;
                }
                let mut texture_ids = [None; 4];
                for (slot, path) in layers.textures.iter().enumerate() {
                    let texture = Self::resolve_base_color_texture(
                        self.asset_root.as_deref(),
                        &mut self.texture_paths,
                        &mut self.texture_ingress,
                        path,
                        texture_limits,
                        texture_frame,
                    )
                    .ok()?;
                    texture_ids[slot] = Some(commands.register_texture(texture));
                }
                if !terrain_layers_bound {
                    terrain_layers_bound = true;
                    commands.set_terrain_layers(texture_ids);
                }
                Some(commands.register_material(MeshMaterial {
                    terrain_layers: true,
                    terrain_tiling: layers.tiling,
                    ..MeshMaterial::default()
                }))
            });
            let material_id = if let Some(job_material) = &job.material {
                let mut textures = [None; MATERIAL_TEXTURE_SLOTS];
                for (slot, path) in textures.iter_mut().zip(job_material.textures.iter()) {
                    let Some(path) = path else {
                        continue;
                    };
                    if let Ok(texture) = Self::resolve_base_color_texture(
                        self.asset_root.as_deref(),
                        &mut self.texture_paths,
                        &mut self.texture_ingress,
                        path,
                        texture_limits,
                        texture_frame,
                    ) {
                        *slot = Some(commands.register_texture(texture));
                    }
                }
                Some(commands.register_material(MeshMaterial {
                    alpha_mode: job_material.alpha_mode,
                    alpha_cutoff: job_material.alpha_cutoff,
                    metallic: job_material.metallic,
                    reflectance: job_material.reflectance,
                    roughness: job_material.roughness,
                    normal_scale: job_material.normal_scale,
                    emissive: job_material.emissive,
                    occlusion_strength: job_material.occlusion_strength,
                    tiling: job_material.tiling,
                    double_sided: job.double_sided,
                    textures,
                    terrain_layers: false,
                    // Non-terrain rows keep the terrain vec4 unused by the
                    // layer path, so it carries the packed highlight term
                    // (color xyz + bit-packed mode/intensity/pulse in w).
                    // The pulse phase itself comes from the frame time
                    // uniform, never from this row, so the retained packet
                    // hash stays stable while the highlight animates.
                    terrain_tiling: highlight_terrain_row(&job_material.highlight),
                }))
            } else {
                None
            };
            let material_id = terrain_material_id.or(material_id);
            profile_texture_ms += texture_started.elapsed().as_secs_f64() * 1000.0;
            let draw_started = std::time::Instant::now();

            let lit = use_tonality && !job.unlit;
            let two_sided =
                job.double_sided || matches!(job.primitive, Primitive::Plane | Primitive::Sphere2D);
            commands.set_pipeline(match (lit, two_sided) {
                (true, true) => BasicPipelineKind::PbrLitTwoSided,
                (true, false) => BasicPipelineKind::PbrLit,
                (false, true) => BasicPipelineKind::FlatColorTwoSided,
                (false, false) => BasicPipelineKind::FlatColor,
            });
            let mesh_id = if let Some(slot_key) = job.slot_key {
                commands.register_slot_mesh(slot_key, basic_mesh)
            } else if job_override_mesh.is_some() || job.skinned {
                commands.register_transient_mesh(basic_mesh)
            } else {
                commands.register_mesh(basic_mesh)
            };
            if commands.shadows.is_some() {
                commands.set_shadow_receiver(scene.get(job.id).is_some_and(|n| n.receives_shadows));
            }
            let _authored_depth_test = job.depth_test;
            // Static nodes with a valid chart use their lightmap; every other
            // node (dynamic, skinned, editable, terrain, or chart-less) uses
            // the probe fallback. Baked lights are excluded from the dynamic
            // frame by the light collector, so nothing is counted twice.
            let baked_slot = scene.get(job.id).map_or(0, |node| {
                let static_node = node.skin.is_none()
                    && node.editable_mesh.is_none()
                    && node.terrain.is_none()
                    && node.animation.is_none();
                baked_frame.slot_for_node(node.uuid, static_node)
            });
            if let Some(slot_key) = job.slot_key {
                let index = commands.next_command_index();
                commands.draw_mesh_slot(mesh_id, job.model, color, material_id, slot_key);
                commands.set_baked_slot(index, baked_slot);
            } else if let Some(grid) = scene.get(job.id).and_then(InstanceGrid::from_node)
                .filter(|_| !job.is_transparent && color[3] == u8::MAX)
            {
                let index = commands.next_command_index();
                commands.draw_grid_instances(mesh_id,grid,job.model,color,texture_id,material_id);
                // Never stretch the anchor's static lightmap over its copies.
                commands.set_baked_slot(index, baked_frame.probe_slot());
                stats.triangles_rendered = stats.triangles_rendered.saturating_add(
                    triangle_count.saturating_mul(grid.count()-1));
            } else if baked_slot == 0 && !job.is_transparent && color[3] == u8::MAX {
                commands.draw_opaque_instance(mesh_id, job.model, color, texture_id, material_id);
            } else {
                let index = commands.next_command_index();
                if let Some(material_id) = material_id {
                    commands.draw_mesh_with_material(mesh_id, job.model, color, material_id);
                } else {
                    commands.draw_mesh_tracked(mesh_id, job.model, color, texture_id);
                }
                commands.set_baked_slot(index, baked_slot);
            }
            // Unassigned predeclared slots submit one degenerate triangle so
            // the draw count stays fixed; it is not visible work and must not
            // inflate the triangle counter.
            let placeholder_slot = job
                .terrain
                .as_ref()
                .is_some_and(|terrain| !terrain.assigned);
            if !placeholder_slot {
                stats.triangles_rendered += triangle_count;
            }
            profile_draw_ms += draw_started.elapsed().as_secs_f64() * 1000.0;
        }

        // Edges are intentionally recorded after all mesh commands. Interleaving
        // one line command per object would split otherwise compatible mesh
        // runs and defeat instancing when surface edges are enabled.
        let edges_started = std::time::Instant::now();
        for job in &jobs {
            let draw_surface_edges = options.solid_show_surface_edges;
            if draw_surface_edges || (options.selection_outline && job.is_selected) {
                let edges = if let Some(custom_edges) = &job.custom_edges {
                    custom_edges.as_slice()
                } else if !job.editable_part && mesh_override.is_some_and(|(override_id, _)| override_id == job.id) {
                    override_edges.as_deref().unwrap_or(&[])
                } else {
                    match job.primitive {
                        Primitive::Capsule => capsule_detail.edges.as_slice(),
                        Primitive::Cube => cube_edges,
                        Primitive::Cylinder => {
                            cylinder_detail.level(job.geometry_lod).edges.as_slice()
                        }
                        Primitive::Sphere => sphere_detail.level(job.geometry_lod).edges.as_slice(),
                        Primitive::Wedge => wedge_detail.edges.as_slice(),
                        Primitive::Torus => torus_detail.edges.as_slice(),
                        Primitive::Prism => prism_detail.edges.as_slice(),
                        Primitive::Sphere2D => sphere2d_detail.edges.as_slice(),
                        Primitive::Plane => plane_edges,
                        Primitive::Empty => &[],
                    }
                };
                let edge_color = if job.is_selected && options.selection_outline {
                    let is_primary = options.primary_selected == Some(job.id.0 as u64);
                    if is_primary {
                        options.selection_outline_color
                    } else {
                        options.secondary_selection_outline_color
                    }
                } else {
                    surface_edge_color(job.base_color)
                };
                record_wireframe_overlay(&mut commands, edges, &job.model, edge_color);
            }
        }
        profile_edge_ms += edges_started.elapsed().as_secs_f64() * 1000.0;

        if !grid_drawn {
            if options.show_grid_3d && matches!(camera.mode, CameraMode::Perspective) {
                record_world_grid(
                    &mut commands,
                    options.grid_spacing,
                    options.grid_load_distance,
                    options.grid_y,
                    options.grid_no_depth_test,
                );
            }
        }

        let profile_job_count = jobs.len();
        self.render_jobs = jobs;
        self.render_jobs.clear();
        self.stats = stats.clone();

        // Keep particle sprites and transient overlays out of the retained
        // world topology even when no transparent mesh job opened the range.
        commands.ensure_ordered_draws();
        let particles_started = std::time::Instant::now();
        self.particles.update_and_draw(
            scene,
            camera,
            particle_asset_root.as_deref(),
            &particle_options,
            &mut commands,
            particle_dt,
        );
        let profile_particles_ms = particles_started.elapsed().as_secs_f64() * 1000.0;
        if profile {
            tracing::info!(
                collect_ms = profile_collect_ms,
                shadow_ms = profile_shadow_ms,
                texture_ms = profile_texture_ms,
                draw_ms = profile_draw_ms,
                edge_ms = profile_edge_ms,
                particles_ms = profile_particles_ms,
                commands_ms = commands_started.elapsed().as_secs_f64() * 1000.0,
                total_ms = profile_started.elapsed().as_secs_f64() * 1000.0,
                jobs = profile_job_count,
                "scene build profile"
            );
        }

        SceneRenderFrame {
            commands,
            view_proj: vp,
            light_dir,
            width: w,
            height: h,
            texture_cache_budget_bytes: options.texture_quality.cache_budget_bytes(),
            stats,
        }
    }

    /// Get the framebuffer dimensions.
    pub fn dimensions(&self) -> (u32, u32) {
        (self.framebuffer.width(), self.framebuffer.height())
    }
}

/// Resolve and cache one authored texture path inside the project asset root.
///
/// The map is keyed by the authored string, so the normalization runs once per
/// distinct reference instead of once per visible node per frame.
fn cached_texture_path<'a>(
    texture_paths: &'a mut HashMap<String, Option<PathBuf>>,
    root: &Path,
    relative_path: &str,
) -> Option<&'a Path> {
    if !texture_paths.contains_key(relative_path) {
        texture_paths.insert(
            relative_path.to_owned(),
            resolve_texture_candidate(root, relative_path),
        );
    }
    texture_paths
        .get(relative_path)
        .and_then(|path| path.as_deref())
}

/// Remember the base-color path a node currently renders with.
///
/// Only the path identity is stored. The pixels stay owned by the ingress, so
/// this table cannot keep an evicted texture resident.
fn remember_node_texture(
    node_texture_paths: &mut BoundedCache<SceneNodeId, Arc<str>>,
    texture_key_cache: &mut BoundedCache<String, Arc<str>>,
    node_id: SceneNodeId,
    relative_path: &str,
) {
    if node_texture_paths
        .get(&node_id)
        .is_some_and(|current| current.as_ref() == relative_path)
    {
        return;
    }
    let key = if let Some(key) = texture_key_cache.get_borrowed(relative_path) {
        Arc::clone(key)
    } else {
        let key: Arc<str> = Arc::from(relative_path);
        texture_key_cache.insert(relative_path.to_owned(), Arc::clone(&key));
        key
    };
    node_texture_paths.insert(node_id, key);
}

/// Texture kept visible while the node's current base-color decode is pending.
///
/// The previous admitted texture wins when the ingress still holds it
/// resident; otherwise the documented shared placeholder is used. This never
/// queues work, never touches the filesystem and never evicts.
#[allow(clippy::too_many_arguments)]
fn previous_or_placeholder_texture(
    asset_root: Option<&Path>,
    texture_paths: &mut HashMap<String, Option<PathBuf>>,
    node_texture_paths: &mut BoundedCache<SceneNodeId, Arc<str>>,
    texture_ingress: &mut TextureIngress,
    node_id: SceneNodeId,
    relative_path: &str,
    limits: TextureDecodeLimits,
    frame: u64,
) -> Arc<CpuTexture> {
    let previous = node_texture_paths.get(&node_id).map(Arc::clone);
    if let (Some(previous), Some(root)) = (previous, asset_root) {
        if previous.as_ref() != relative_path {
            if let Some(path) = cached_texture_path(texture_paths, root, previous.as_ref()) {
                if let Some(texture) =
                    texture_ingress.resident_texture(path, limits.max_dimension, frame)
                {
                    return texture;
                }
            }
        }
    }
    texture_ingress.placeholder_texture()
}

/// Normalize an authored texture path and confine it to the project asset root.
///
/// Traversal components, absolute paths, and drive prefixes are rejected before
/// the ingress ever touches the filesystem.
fn resolve_texture_candidate(root: &Path, relative_path: &str) -> Option<PathBuf> {
    let normalized = relative_path.replace('\\', "/");
    let mut relative = PathBuf::new();
    for component in Path::new(&normalized).components() {
        match component {
            Component::Normal(value) => relative.push(value),
            _ => return None,
        }
    }
    if relative.as_os_str().is_empty() {
        return None;
    }
    let resolved = root.join(relative);
    resolved.starts_with(root).then_some(resolved)
}

/// Build the CPU rasterizer view of one registered material.
fn material_sample<'a>(
    frame: &'a SceneRenderFrame,
    material: &MeshMaterial,
) -> rasterizer::MaterialSample<'a> {
    let texture = |slot: usize| {
        material
            .texture_slot(slot)
            .and_then(|id| frame.commands.texture(id))
            .map(Arc::as_ref)
    };
    // The CPU terrain path blends the same four base-color layer images as the
    // scene shader; when the frame binds no layer set the material keeps the
    // flat vertex-color path.
    let terrain = material
        .terrain_layers
        .then(|| {
            frame
                .commands
                .terrain_layers()
                .map(|layers| rasterizer::TerrainLayerSample {
                    textures: layers.map(|id| {
                        id.and_then(|id| frame.commands.texture(id))
                            .map(Arc::as_ref)
                    }),
                    tiling: material.terrain_tiling,
                })
        })
        .flatten();
    rasterizer::MaterialSample {
        textures: [texture(0), texture(1), texture(2), texture(3), texture(4)],
        metallic: material.metallic,
        reflectance: material.reflectance,
        roughness: material.roughness,
        normal_scale: material.normal_scale,
        emissive: material.emissive,
        occlusion_strength: material.occlusion_strength,
        alpha_mode: material.alpha_mode,
        alpha_cutoff: material.alpha_cutoff,
        tiling: material.tiling,
        two_sided: material.double_sided,
        terrain,
    }
}

pub(crate) fn rasterize_basic_scene_frame(frame: &SceneRenderFrame, framebuffer: &mut Framebuffer) {
    framebuffer.resize(frame.width, frame.height);
    let shadows = frame.commands.shadows.as_ref().filter(|s| {
        s.geometry.cpu_depth();
        !s.geometry.cpu_budget_exceeded()
    });
    let vp_w = frame.width as f32;
    let vp_h = frame.height as f32;
    // Baked lightmaps need a node UV rect that the CPU command stream does not
    // carry; the probe volume is the documented CPU approximation.
    let baked_probe = frame
        .commands
        .baked
        .set
        .as_ref()
        .and_then(|set| set.probe.as_ref());
    let mut current_pipeline = BasicPipelineKind::FlatColor;
    let mut receives_shadows = true;

    // Keep the frame command list borrowed; cloning a line batch here would
    // allocate on every CPU fallback frame.
    for command in frame.commands.commands() {
        match command {
            GraphicCommand::Clear { r, g, b, a } => {
                framebuffer.clear(*r, *g, *b, *a);
                if let Some(env) = &frame.commands.environment {
                    env.rasterize_sky(framebuffer);
                }
            }
            GraphicCommand::SetPipeline(pipeline) => current_pipeline = *pipeline,
            GraphicCommand::SetShadowReceiver(value) => receives_shadows = *value,
            GraphicCommand::DrawMesh {
                mesh_id,
                transform,
                color,
                texture_id,
                material,
            } => {
                let Some(mesh) = frame.commands.mesh(*mesh_id) else {
                    continue;
                };
                let texture = texture_id
                    .and_then(|id| frame.commands.texture(id))
                    .map(Arc::as_ref);
                let material =
                    material
                        .and_then(|id| frame.commands.material(id))
                        .map(|material| {
                            let mut sample = material_sample(frame, material);
                            sample.two_sided |= current_pipeline.is_two_sided();
                            sample
                        });
                rasterize_mesh_command(
                    framebuffer,
                    mesh,
                    &frame.view_proj,
                    transform,
                    frame.light_dir,
                    *color,
                    current_pipeline,
                    vp_w,
                    vp_h,
                    texture,
                    material.as_ref(),
                    frame.commands.camera_eye,
                    frame.commands.environment.as_ref(),
                    shadows.filter(|_| receives_shadows),
                    &frame.commands.entity_lights,
                    baked_probe,
                );
            }
            GraphicCommand::DrawMeshSlot {
                mesh_id,
                transform,
                color,
                texture_id,
                material,
                ..
            } => {
                let Some(mesh) = frame.commands.mesh(*mesh_id) else {
                    continue;
                };
                let texture = texture_id
                    .and_then(|id| frame.commands.texture(id))
                    .map(Arc::as_ref);
                let material =
                    material
                        .and_then(|id| frame.commands.material(id))
                        .map(|material| {
                            let mut sample = material_sample(frame, material);
                            sample.two_sided |= current_pipeline.is_two_sided();
                            sample
                        });
                rasterize_mesh_command(
                    framebuffer,
                    mesh,
                    &frame.view_proj,
                    transform,
                    frame.light_dir,
                    *color,
                    current_pipeline,
                    vp_w,
                    vp_h,
                    texture,
                    material.as_ref(),
                    frame.commands.camera_eye,
                    frame.commands.environment.as_ref(),
                    shadows.filter(|_| receives_shadows),
                    &frame.commands.entity_lights,
                    baked_probe,
                );
            }
            GraphicCommand::DrawMeshBatch {
                mesh_id,
                texture_id,
                material,
                instances,
            } => {
                let Some(mesh) = frame.commands.mesh(*mesh_id) else {
                    continue;
                };
                let texture = texture_id
                    .and_then(|id| frame.commands.texture(id))
                    .map(Arc::as_ref);
                let material = material
                    .and_then(|id| frame.commands.material(id))
                    .map(|material| material_sample(frame, material));
                for instance in instances {
                    rasterize_mesh_command(
                        framebuffer,
                        mesh,
                        &frame.view_proj,
                        &instance.transform,
                        frame.light_dir,
                        instance.color,
                        current_pipeline,
                        vp_w,
                        vp_h,
                        texture,
                        material.as_ref(),
                        frame.commands.camera_eye,
                        frame.commands.environment.as_ref(),
                        shadows.filter(|_| receives_shadows),
                        &frame.commands.entity_lights,
                        baked_probe,
                    );
                }
            }
            GraphicCommand::DrawLine {
                start,
                end,
                color,
                width,
                no_depth_test,
                depth_bias,
            } => {
                rasterize_world_line_command(
                    framebuffer,
                    &frame.view_proj,
                    *start,
                    *end,
                    vp_w,
                    vp_h,
                    *color,
                    *width,
                    *depth_bias,
                    *no_depth_test,
                );
            }
            GraphicCommand::DrawLineBatch {
                lines,
                no_depth_test,
            } => {
                for line in lines {
                    rasterize_world_line_command(
                        framebuffer,
                        &frame.view_proj,
                        line.start,
                        line.end,
                        vp_w,
                        vp_h,
                        line.color,
                        line.width,
                        line.depth_bias,
                        *no_depth_test,
                    );
                }
            }
            GraphicCommand::DrawScreenTriangleBatch { triangles } => {
                for triangle in triangles {
                    use crate::api_graphic_basic::command_list::ScreenCoverage;
                    match triangle.coverage {
                        ScreenCoverage::Stroke { start, end, width, second } => {
                            if !second {
                                let [r, g, b, a] = triangle.color;
                                rasterizer::rasterize_line_no_depth_width(
                                    framebuffer, start[0], start[1], end[0], end[1],
                                    r, g, b, a, width,
                                );
                            }
                        }
                        _ => rasterize_screen_triangle_no_depth(
                            framebuffer,
                            triangle.points,
                            triangle.color,
                            triangle.coverage == ScreenCoverage::Outline,
                        ),
                    }
                }
            }
            GraphicCommand::DrawGrid { .. } => {}
        }
    }
}

/// Intermediate struct to decouple scene traversal from framebuffer mutation.
#[derive(Clone)]
struct RenderJob {
    editable_part:bool,
    id: SceneNodeId,
    primitive: Primitive,
    geometry_lod: u8,
    model: Mat4,
    base_color: [u8; 4],
    is_selected: bool,
    distance_squared: f32,
    is_transparent: bool,
    sorting_layer: i32,
    sorting_order: i32,
    depth_test: bool,
    base_color_texture: Option<Arc<str>>,
    material: Option<JobMaterial>,
    unlit: bool,
    double_sided: bool,
    tiling: [f32; 2],
    custom_mesh: Option<Arc<MeshData>>,
    custom_basic: Option<Arc<BasicMesh>>,
    custom_edges: Option<Arc<Vec<[Vec3; 2]>>>,
    skinned: bool,
    custom_key: u64,
    /// Stable fixed-slot identity for terrain chunks.
    slot_key: Option<u64>,
    /// Terrain layer state. `None` for ordinary scene geometry.
    terrain: Option<TerrainJob>,
}

/// Terrain-specific job state.
#[derive(Debug, Clone, Default)]
struct TerrainJob {
    /// Resolved layer base-color references, when this node can use the
    /// bounded four-texture path.
    layers: Option<TerrainLayerJob>,
    /// True when a chunk currently owns the slot.
    assigned: bool,
}

/// Four base-color references plus their per-layer world-space tiling.
#[derive(Debug, Clone)]
struct TerrainLayerJob {
    textures: [Arc<str>; 4],
    tiling: [f32; 4],
}

/// Texture paths and scalar factors from a Material v2 asset or alpha-bearing
/// SurfaceStyle fallback.
///
/// Paths stay unresolved in the job so the retained visible-set projection does
/// not touch the filesystem. The draw loop resolves them through the same
/// budgeted ingress the legacy base-color path uses.
#[derive(Debug, Clone)]
struct JobMaterial {
    metallic: f32,
    reflectance: f32,
    roughness: f32,
    normal_scale: f32,
    emissive: [f32; 3],
    occlusion_strength: f32,
    alpha_mode: MaterialAlphaMode,
    alpha_cutoff: f32,
    double_sided: bool,
    tiling: [f32; 2],
    billboard_mode: MaterialBillboardMode,
    highlight: HighlightSettings,
    /// Base color, normal, metallic-roughness, emissive, occlusion.
    textures: [Option<Arc<str>>; MATERIAL_TEXTURE_SLOTS],
}

impl JobMaterial {
    fn from_asset(asset: &MaterialAsset) -> Self {
        let finite = |value: f32, fallback: f32| {
            if value.is_finite() {
                value
            } else {
                fallback
            }
        };
        let tiling = sanitized_material_tiling(asset.texture_tiling);
        Self {
            reflectance: finite(asset.reflectance, 0.04).clamp(0.0,1.0),
            metallic: finite(asset.metallic, 0.0).clamp(0.0, 1.0),
            roughness: finite(asset.roughness, 0.5).clamp(0.0, 1.0),
            normal_scale: finite(asset.normal_scale, 1.0).clamp(-100.0, 100.0),
            emissive: asset.emissive.map(|v| finite(v, 0.0).clamp(0., 1.)
                * finite(asset.emissive_strength, 1.).clamp(0., 16.)),
            occlusion_strength: finite(asset.occlusion_strength, 1.0).clamp(0.0, 1.0),
            alpha_mode: asset.alpha_mode,
            alpha_cutoff: finite(asset.alpha_cutoff, 0.5).clamp(0.0, 1.0),
            double_sided: asset.double_sided,
            tiling,
            billboard_mode: asset.billboard_mode,
            highlight: asset.highlight,
            textures: [
                asset.base_color_texture.as_deref(),
                asset.normal_texture.as_deref(),
                asset.metallic_roughness_texture.as_deref(),
                asset.emissive_texture.as_deref(),
                asset.occlusion_texture.as_deref(),
            ]
            .map(|texture| texture.map(Arc::from)),
        }
    }

    fn from_surface(
        surface: &raf_core::scene::SurfaceStyle,
        base_color_texture: Option<&str>,
    ) -> Self {
        let mut material = Self::from_asset(&MaterialAsset::default());
        material.alpha_mode = surface.alpha_mode;
        material.alpha_cutoff = if surface.alpha_cutoff.is_finite() {
            surface.alpha_cutoff.clamp(0.0, 1.0)
        } else {
            0.5
        };
        material.double_sided = surface.double_sided;
        material.tiling = sanitized_surface_tiling(surface.texture_tiling);
        material.textures[0] = base_color_texture.map(Arc::from);
        material
    }
}

fn sanitized_material_tiling(tiling: [f32; 2]) -> [f32; 2] {
    let axis = |value: f32| {
        if value.is_finite() && value > 0.0 {
            value.clamp(0.001, 128.0)
        } else {
            1.0
        }
    };
    [axis(tiling[0]), axis(tiling[1])]
}

/// Identity of a primitive mesh variant with tiled UVs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct PrimitiveTilingKey {
    primitive: u8,
    lod: u8,
    tiling: [u32; 2],
}

const MAX_PRIMITIVE_TILING_CACHE_ENTRIES: usize = 64;
const MAX_MODEL_BASIC_CACHE_ENTRIES: usize = 64;
const MAX_MESH_BOUNDS_CACHE_ENTRIES: usize = 256;
const MAX_TEXTURE_KEY_CACHE_ENTRIES: usize = 256;
/// Bounded per-node memory of the last admitted base-color path. It is a path
/// identity, not pixels: the previous texture stays visible only while the
/// ingress still holds it resident.
const MAX_NODE_TEXTURE_PATH_ENTRIES: usize = 512;
/// Hard cap for editable topology variants. The cache evicts only its least
/// recently used entry; a large authored scene must not rescan every editable
/// mesh whenever one new variant appears.
const MAX_EDITABLE_MESH_CACHE_ENTRIES: usize = 256;

const LOW_TO_MEDIUM_LOD_ENTER_RADIUS_PX: f32 = 18.0;
const MEDIUM_TO_LOW_LOD_EXIT_RADIUS_PX: f32 = 12.0;
const MEDIUM_TO_HIGH_LOD_ENTER_RADIUS_PX: f32 = 72.0;
const HIGH_TO_MEDIUM_LOD_EXIT_RADIUS_PX: f32 = 56.0;
const MAX_GEOMETRY_LOD_HISTORY_ENTRIES: usize = 16_384;

/// Rotate `model` so its local +Z axis points at the camera, using world up as
/// the vertical reference. Translation and scale are taken from the node model;
/// the authored rotation is overridden, as a billboard must always face the
/// camera, and the node keeps its world position.
fn billboard_model(model: Mat4, camera_position: Vec3) -> Mat4 {
    let pivot = model.w_axis.truncate();
    let forward = (camera_position - pivot).normalize_or_zero();
    if forward.length_squared() < 0.5 || !forward.is_finite() {
        return model;
    }
    let right = Vec3::Y.cross(forward);
    let right = if right.length_squared() < 1e-8 {
        // Camera is directly above or below: pick a stable tangent.
        Vec3::X
    } else {
        right.normalize()
    };
    let up = forward.cross(right).normalize_or_zero();
    if up.length_squared() < 0.5 {
        return model;
    }
    let scale = Vec3::new(
        model.x_axis.length(),
        model.y_axis.length(),
        model.z_axis.length(),
    );
    Mat4::from_cols(
        (right * scale.x).extend(0.0),
        (up * scale.y).extend(0.0),
        (forward * scale.z).extend(0.0),
        pivot.extend(1.0),
    )
}

/// Yaw-only billboard: rotate around world Y so the plane faces the camera
/// horizontally while the node stays upright (characters and sprites).
/// Translation and scale come from the node model, as in billboard_model.
fn billboard_yaw_model(model: Mat4, camera_position: Vec3) -> Mat4 {
    let pivot = model.w_axis.truncate();
    let to_camera = camera_position - pivot;
    let horizontal = Vec3::new(to_camera.x, 0.0, to_camera.z);
    if horizontal.length_squared() < 1e-8 || !horizontal.is_finite() {
        return model;
    }
    let forward = horizontal.normalize();
    let right = Vec3::Y.cross(forward);
    if right.length_squared() < 1e-8 {
        return model;
    }
    let right = right.normalize();
    let scale = Vec3::new(
        model.x_axis.length(),
        model.y_axis.length(),
        model.z_axis.length(),
    );
    Mat4::from_cols(
        (right * scale.x).extend(0.0),
        (Vec3::Y * scale.y).extend(0.0),
        (forward * scale.z).extend(0.0),
        pivot.extend(1.0),
    )
}

/// Pack highlight settings into the otherwise-unused terrain row of a
/// non-terrain material row: color in xyz, and mode (2 bits), intensity
/// (16 bits over 0..=8) and pulse speed (14 bits over 0..=16 cycles/s)
/// bit-packed into w. Disabled highlights pack to all zeros, which the
/// shader reads as mode 0 (no term).
fn highlight_terrain_row(highlight: &HighlightSettings) -> [f32; 4] {
    if !highlight.enabled {
        return [0.0; 4];
    }
    let mode_code: u32 = match highlight.mode {
        raf_core::scene::HighlightMode::Emissive => 1,
        raf_core::scene::HighlightMode::Rim => 2,
        raf_core::scene::HighlightMode::Hull => 3,
    };
    let intensity_q = (highlight.intensity.clamp(0.0, 8.0) / 8.0 * 65_535.0).round() as u32;
    let pulse_q = (highlight.pulse_speed.clamp(0.0, 16.0) / 16.0 * 16_383.0).round() as u32;
    let packed = mode_code | (intensity_q << 2) | (pulse_q << 18);
    [
        highlight.color[0].clamp(0.0, 1.0),
        highlight.color[1].clamp(0.0, 1.0),
        highlight.color[2].clamp(0.0, 1.0),
        f32::from_bits(packed),
    ]
}

fn projected_radius_pixels(
    bounds: SceneObjectBounds,
    camera_mode: CameraMode,
    view: Mat4,
    projection_scale_y: f32,
    viewport_height: f32,
) -> f32 {
    let view_center = view.transform_point3(bounds.center());
    let radius = (bounds.max - bounds.min).length() * 0.5;
    let view_depth = match camera_mode {
        CameraMode::Perspective => (-view_center.z).max(0.1),
        CameraMode::Orthographic => 1.0,
    };
    let projected = radius * projection_scale_y.abs() * viewport_height.max(1.0) * 0.5 / view_depth;
    if projected.is_finite() {
        projected.max(0.0)
    } else {
        0.0
    }
}

fn adaptive_geometry_lod(projected_radius_px: f32, previous_lod: Option<u8>) -> u8 {
    let radius = if projected_radius_px.is_finite() {
        projected_radius_px.max(0.0)
    } else {
        0.0
    };
    match previous_lod {
        Some(0) if radius < LOW_TO_MEDIUM_LOD_ENTER_RADIUS_PX => 0,
        Some(0) if radius >= MEDIUM_TO_HIGH_LOD_ENTER_RADIUS_PX => 2,
        Some(0) => 1,
        Some(1) if radius <= MEDIUM_TO_LOW_LOD_EXIT_RADIUS_PX => 0,
        Some(1) if radius >= MEDIUM_TO_HIGH_LOD_ENTER_RADIUS_PX => 2,
        Some(1) => 1,
        Some(2) if radius > HIGH_TO_MEDIUM_LOD_EXIT_RADIUS_PX => 2,
        Some(2) if radius <= MEDIUM_TO_LOW_LOD_EXIT_RADIUS_PX => 0,
        Some(2) => 1,
        _ if radius < LOW_TO_MEDIUM_LOD_ENTER_RADIUS_PX => 0,
        _ if radius < MEDIUM_TO_HIGH_LOD_ENTER_RADIUS_PX => 1,
        _ => 2,
    }
}

#[inline]
const fn primitive_batch_key(primitive: Primitive) -> u8 {
    match primitive {
        Primitive::Cube => 0,
        Primitive::Capsule => 5,
        Primitive::Cylinder => 1,
        Primitive::Sphere => 2,
        Primitive::Plane => 3,
        Primitive::Empty => 4,
        Primitive::Wedge => 6,
        Primitive::Torus => 7,
        Primitive::Prism => 8,
        Primitive::Sphere2D => 9,
    }
}

/// Opt-in scene profiling. The environment is read once so the hot path does
/// not touch the process environment on every frame.
fn scene_profile_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("RAF_SCENE_PROFILE").is_some())
}

fn model_basic_key(reference: &raf_core::scene::MeshAssetRef, tiling: [f32; 2]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in reference.path.as_bytes() {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    if let Some(content_hash) = reference.content_hash.as_deref() {
        hash = (hash ^ 1).wrapping_mul(0x0000_0100_0000_01b3);
        for byte in content_hash.as_bytes() {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash = (hash ^ reference.node.map_or(u64::MAX, |node| node as u64))
        .wrapping_mul(0x0000_0100_0000_01b3);
    hash = (hash ^ u64::from(reference.import_scale.to_bits())).wrapping_mul(0x0000_0100_0000_01b3);
    tiling_key_with_seed(hash, tiling)
}

fn tiling_key(tiling: [f32; 2]) -> u64 {
    tiling_key_with_seed(0xcbf2_9ce4_8422_2325_u64, tiling)
}

fn tiling_key_with_seed(mut hash: u64, tiling: [f32; 2]) -> u64 {
    hash = (hash ^ u64::from(tiling[0].to_bits())).wrapping_mul(0x0000_0100_0000_01b3);
    (hash ^ u64::from(tiling[1].to_bits())).wrapping_mul(0x0000_0100_0000_01b3)
}

/// Deterministic sort key for overflow terrain chunks that did not fit the
/// fixed slot table. The LOD is excluded so an upgrade keeps its order.
fn terrain_chunk_key(node: uuid::Uuid, chunk: raf_core::terrain::ChunkCoord) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in node.as_bytes() {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash = (hash ^ u64::from(chunk.x as u32)).wrapping_mul(0x0000_0100_0000_01b3);
    (hash ^ u64::from(chunk.z as u32)).wrapping_mul(0x0000_0100_0000_01b3)
}

fn mesh_to_basic(mesh: &MeshData) -> BasicMesh {
    BasicMesh::new(
        mesh.positions
            .iter()
            .enumerate()
            .map(
                |(index, position)| crate::api_graphic_basic::mesh::BasicVertex {
                    position: *position,
                    normal: mesh.normals.get(index).copied().unwrap_or(Vec3::Y),
                    uv: mesh.uvs.get(index).copied().unwrap_or([0.0, 0.0]),
                    uv1: mesh
                        .uv1s
                        .get(index)
                        .copied()
                        .unwrap_or_else(|| mesh.uvs.get(index).copied().unwrap_or([0.0, 0.0])),
                },
            )
            .collect(),
        mesh.indices.clone(),
    )
}

fn mesh_to_basic_with_tiling(mesh: &MeshData, tiling: [f32; 2]) -> BasicMesh {
    let mut basic = mesh_to_basic(mesh);
    if tiling != [1.0, 1.0] {
        for vertex in &mut basic.vertices {
            vertex.uv[0] *= tiling[0];
            vertex.uv[1] *= tiling[1];
            vertex.uv1[0] *= tiling[0];
            vertex.uv1[1] *= tiling[1];
        }
    }
    basic
}

fn scale_mesh_uvs(mesh: &mut MeshData, tiling: [f32; 2]) {
    if tiling == [1.0, 1.0] {
        return;
    }
    for uv in &mut mesh.uvs {
        uv[0] *= tiling[0];
        uv[1] *= tiling[1];
    }
    for uv in &mut mesh.uv1s {
        uv[0] *= tiling[0];
        uv[1] *= tiling[1];
    }
}

/// The authored surface may come from a hand-edited document. Keep the
/// renderer total: invalid tiling falls back to the identity repeat.
fn sanitized_surface_tiling(tiling: [f32; 2]) -> [f32; 2] {
    let axis = |value: f32| {
        if value.is_finite() && value > 0.0 {
            value.clamp(0.001, 128.0)
        } else {
            1.0
        }
    };
    [axis(tiling[0]), axis(tiling[1])]
}

fn tiled_primitive_basic(
    cache: &mut BoundedCache<PrimitiveTilingKey, Arc<BasicMesh>>,
    key: PrimitiveTilingKey,
    base: &Arc<BasicMesh>,
    tiling: [f32; 2],
) -> Arc<BasicMesh> {
    if tiling == [1.0, 1.0] {
        return Arc::clone(base);
    }
    if let Some(mesh) = cache.get(&key) {
        return Arc::clone(mesh);
    }
    let mut vertices = base.vertices.clone();
    for vertex in &mut vertices {
        vertex.uv[0] *= tiling[0];
        vertex.uv[1] *= tiling[1];
    }
    let mesh = Arc::new(BasicMesh::new(vertices, base.indices.clone()));
    cache.insert(key, Arc::clone(&mesh));
    mesh
}

fn record_wireframe_overlay(
    commands: &mut BasicCommandList,
    edges: &[[Vec3; 2]],
    model: &Mat4,
    color: [u8; 4],
) {
    commands.draw_line_batch(
        edges.iter().map(|edge| BasicLine {
            start: (*model * edge[0].extend(1.0)).truncate(),
            end: (*model * edge[1].extend(1.0)).truncate(),
            color,
            width: 1.0,
            depth_bias: -0.001,
        }),
        false,
    );
}

fn record_world_grid(
    commands: &mut BasicCommandList,
    spacing: f32,
    load_distance: f32,
    grid_y: f32,
    no_depth_test: bool,
) {
    const DEPTH_BIAS: f32 = 0.002;

    let base_spacing = spacing.max(0.25);
    let margin = load_distance.max(base_spacing);
    let min_x = (-margin / base_spacing).floor() * base_spacing;
    let max_x = (margin / base_spacing).ceil() * base_spacing;
    let min_z = (-margin / base_spacing).floor() * base_spacing;
    let max_z = (margin / base_spacing).ceil() * base_spacing;
    let bounds_min = Vec3::new(min_x, 0.0, min_z);
    let bounds_max = Vec3::new(max_x, 0.0, max_z);

    commands.draw_line_batch(
        build_3d_grid(bounds_min, bounds_max, base_spacing)
            .into_iter()
            .map(|line| BasicLine {
                start: Vec3::new(line.start.x, grid_y, line.start.z),
                end: Vec3::new(line.end.x, grid_y, line.end.z),
                color: match line.kind {
                    GridLineKind::Axis => [240, 146, 36, 255],
                    GridLineKind::Major => [200, 200, 206, 255],
                    GridLineKind::Minor => [224, 224, 228, 255],
                },
                width: 1.0,
                depth_bias: DEPTH_BIAS,
            }),
        no_depth_test,
    );
}

fn rasterize_clipped_triangle(
    framebuffer: &mut Framebuffer,
    triangle: [ClipVertex; 3],
    color: [u8; 4],
    texture: Option<&crate::texture::CpuTexture>,
    material: Option<&rasterizer::MaterialSample<'_>>,
    light_dir: Vec3,
    camera_eye: Vec3,
    lit: bool,
    two_sided: bool,
    colored: bool,
    vp_w: f32,
    vp_h: f32,
    environment: Option<(crate::optimized_lighting::SurfaceLighting, Mat4)>,
    shadows: Option<&crate::shadow_frame::ShadowFrame>,
    entity_lights: &crate::entity_lights_frame::EntityLightFrame,
    baked_probe: Option<&crate::baked_lighting::RuntimeProbeGrid>,
) -> u32 {
    let clipped = clip_triangle_to_near(triangle);
    let vertices = clipped.vertices();
    if vertices.len() < 3 {
        return 0;
    }

    let to_screen = |vertex: ClipVertex| -> Option<ScreenVertex> {
        if vertex.position.w <= 1.0e-6 {
            return None;
        }
        let inv_w = 1.0 / vertex.position.w;
        let ndc_x = vertex.position.x * inv_w;
        let ndc_y = vertex.position.y * inv_w;
        let ndc_z = vertex.position.z * inv_w;
        Some(ScreenVertex {
            x: (ndc_x + 1.0) * 0.5 * vp_w,
            y: (1.0 - ndc_y) * 0.5 * vp_h,
            z: ndc_z,
            shade: vertex.shade,
        })
    };

    let Some(first) = to_screen(vertices[0]) else {
        return 0;
    };
    let to_textured_screen = |vertex: ClipVertex| -> Option<rasterizer::TexturedScreenVertex> {
        if vertex.position.w <= 1.0e-6 {
            return None;
        }
        let inv_w = 1.0 / vertex.position.w;
        let ndc_x = vertex.position.x * inv_w;
        let ndc_y = vertex.position.y * inv_w;
        let ndc_z = vertex.position.z * inv_w;
        Some(rasterizer::TexturedScreenVertex {
            x: (ndc_x + 1.0) * 0.5 * vp_w,
            y: (1.0 - ndc_y) * 0.5 * vp_h,
            z: ndc_z,
            shade: vertex.shade,
            uv_over_w: [vertex.uv[0] * inv_w, vertex.uv[1] * inv_w],
            inv_w,
        })
    };
    let to_material_screen = |vertex: ClipVertex| -> Option<rasterizer::MaterialScreenVertex> {
        if vertex.position.w <= 1.0e-6 {
            return None;
        }
        let inv_w = 1.0 / vertex.position.w;
        let ndc_x = vertex.position.x * inv_w;
        let ndc_y = vertex.position.y * inv_w;
        let ndc_z = vertex.position.z * inv_w;
        Some(rasterizer::MaterialScreenVertex {
            x: (ndc_x + 1.0) * 0.5 * vp_w,
            y: (1.0 - ndc_y) * 0.5 * vp_h,
            z: ndc_z,
            uv_over_w: [vertex.uv[0] * inv_w, vertex.uv[1] * inv_w],
            uv1_over_w: [vertex.uv1[0] * inv_w, vertex.uv1[1] * inv_w],
            inv_w,
            world_over_w: vertex.world.map(|value| value * inv_w),
            normal_over_w: vertex.normal.map(|value| value * inv_w),
            layers_over_w: vertex.layers.map(|value| value * inv_w),
            color_over_w: vertex.color.map(|value| value * inv_w),
        })
    };
    let to_vertex_color_screen = |vertex: ClipVertex| -> Option<VertexColorScreenVertex> {
        if vertex.position.w <= 1.0e-6 {
            return None;
        }
        let inv_w = 1.0 / vertex.position.w;
        let ndc_x = vertex.position.x * inv_w;
        let ndc_y = vertex.position.y * inv_w;
        let ndc_z = vertex.position.z * inv_w;
        Some(VertexColorScreenVertex {
            x: (ndc_x + 1.0) * 0.5 * vp_w,
            y: (1.0 - ndc_y) * 0.5 * vp_h,
            z: ndc_z,
            shade: vertex.shade,
            color_over_w: vertex.color.map(|value| value * inv_w),
            inv_w,
        })
    };
    let mut rendered = 0u32;
    for index in 1..vertices.len() - 1 {
        let (Some(mut second), Some(mut third)) =
            (to_screen(vertices[index]), to_screen(vertices[index + 1]))
        else {
            continue;
        };
        if let Some(material) = material {
            let (Some(first), Some(second), Some(third)) = (
                to_material_screen(vertices[0]),
                to_material_screen(vertices[index]),
                to_material_screen(vertices[index + 1]),
            ) else {
                continue;
            };
            let albedo = [
                crate::texture::srgb_to_linear(color[0]),
                crate::texture::srgb_to_linear(color[1]),
                crate::texture::srgb_to_linear(color[2]),
            ];
            let lighting = environment.map(|(lighting, _)| lighting)
                .unwrap_or(crate::optimized_lighting::SurfaceLighting {
                    ambient: Vec3::splat(0.35),
                    sun: Vec3::splat(0.65),
                    steps: 0.0,
                    softness: 0.0,
                    exposure: 0.0,
                    grade: Default::default(),
                });
            rasterizer::rasterize_triangle_material_shadowed(
                framebuffer,
                [first, second, third],
                albedo,
                color[3] as f32 / 255.0,
                material,
                light_dir,
                camera_eye,
                lit,
                lighting,
                shadows,
                entity_lights,
                baked_probe,
            );
        } else if colored {
            let (Some(colored_first), Some(mut colored_second), Some(mut colored_third)) = (
                to_vertex_color_screen(vertices[0]),
                to_vertex_color_screen(vertices[index]),
                to_vertex_color_screen(vertices[index + 1]),
            ) else {
                continue;
            };
            let colored_area = (colored_second.x - colored_first.x)
                * (colored_third.y - colored_first.y)
                - (colored_third.x - colored_first.x) * (colored_second.y - colored_first.y);
            if two_sided && colored_area >= 0.0 {
                std::mem::swap(&mut colored_second, &mut colored_third);
            }
            crate::render_pipeline::vertex_color::rasterize_triangle_vertex_color_shadowed(
                framebuffer,
                [colored_first, colored_second, colored_third],
                color,
                environment.map(|(lighting, _)| lighting),
                shadows
                    .zip(environment.map(|(_, inverse)| inverse)),
            );
        } else if texture.is_some() || environment.is_some() {
            let (Some(textured_first), Some(mut textured_second), Some(mut textured_third)) = (
                to_textured_screen(vertices[0]),
                to_textured_screen(vertices[index]),
                to_textured_screen(vertices[index + 1]),
            ) else {
                continue;
            };
            let textured_area = (textured_second.x - textured_first.x)
                * (textured_third.y - textured_first.y)
                - (textured_third.x - textured_first.x) * (textured_second.y - textured_first.y);
            if two_sided && textured_area >= 0.0 {
                std::mem::swap(&mut textured_second, &mut textured_third);
            }
            rasterizer::rasterize_triangle_lighting_shadowed(
                framebuffer,
                [textured_first, textured_second, textured_third],
                texture,
                color,
                environment.map(|(lighting, _)| lighting),
                shadows
                    .zip(environment.map(|(_, inverse)| inverse)),
            );
        } else if color[3] < u8::MAX {
            let area = (second.x - first.x) * (third.y - first.y)
                - (third.x - first.x) * (second.y - first.y);
            if two_sided && area >= 0.0 {
                std::mem::swap(&mut second, &mut third);
            }
            rasterizer::rasterize_triangle_blended(
                framebuffer,
                first,
                second,
                third,
                color[0],
                color[1],
                color[2],
                color[3],
            );
        } else {
            let area = (second.x - first.x) * (third.y - first.y)
                - (third.x - first.x) * (second.y - first.y);
            if two_sided && area >= 0.0 {
                std::mem::swap(&mut second, &mut third);
            }
            rasterizer::rasterize_triangle(
                framebuffer,
                first,
                second,
                third,
                color[0],
                color[1],
                color[2],
                color[3],
            );
        }
        rendered += 1;
    }
    rendered
}

fn rasterize_mesh_command(
    fb: &mut Framebuffer,
    mesh: &BasicMesh,
    view_proj: &Mat4,
    model: &Mat4,
    light_dir: Vec3,
    color: [u8; 4],
    pipeline: BasicPipelineKind,
    vp_w: f32,
    vp_h: f32,
    texture: Option<&crate::texture::CpuTexture>,
    material: Option<&rasterizer::MaterialSample<'_>>,
    camera_eye: Vec3,
    environment: Option<&crate::environment_frame::EnvironmentFrame>,
    shadows: Option<&crate::shadow_frame::ShadowFrame>,
    entity_lights: &crate::entity_lights_frame::EntityLightFrame,
    baked_probe: Option<&crate::baked_lighting::RuntimeProbeGrid>,
) {
    let mvp = *view_proj * *model;
    let normal_mat = transform::normal_matrix(model);
    let shaded = pipeline.is_lit();
    // A cycle can own many phases and strings. Resolve it once per mesh
    // and pass only the small, copyable lighting payload through clipping.
    let lighting = environment.filter(|_| shaded).map(|env| {
        let surface = crate::optimized_lighting::SurfaceLighting {
            ambient: env.ambient,
            sun: env.sun,
            steps: env.settings.sun.shading_steps(),
            softness: env.softness(),
            exposure: env.exposure(),
            grade: env.grade,
        };
        (surface, env.inverse_view_projection, env.improved())
    });
    let two_sided = matches!(
        pipeline,
        BasicPipelineKind::FlatColorTwoSided
            | BasicPipelineKind::PbrLitTwoSided
            | BasicPipelineKind::Particle
    );
    let vertex_colors = mesh
        .colors
        .as_deref()
        .filter(|colors| colors.len() == mesh.vertices.len());
    let colored = vertex_colors.is_some();
    let color_at = |index: usize| {
        vertex_colors
            .and_then(|colors| colors.get(index))
            .copied()
            .unwrap_or([1.0; 4])
    };
    let layers_at = |index: usize| mesh.layer_weights_at(index).unwrap_or([0.0; 4]);
    let material_blend =
        material.is_some_and(|m| m.alpha_mode == raf_core::scene::MaterialAlphaMode::Blend);
    let diffuse = |normal: Vec3| {
        let value = normal.dot(light_dir);
        if two_sided {
            value.abs()
        } else {
            value.max(0.0)
        }
    };
    let authored_ui = matches!(
        pipeline,
        BasicPipelineKind::UiSurface | BasicPipelineKind::UiSurfaceOverlay
    );
    let mut restore_depth = false;
    if authored_ui {
        fb.set_depth_policy(pipeline != BasicPipelineKind::UiSurfaceOverlay, false);
        restore_depth = true;
    } else if pipeline == BasicPipelineKind::Particle {
        // Particle billboards read scene depth but never write it.
        fb.set_depth_policy(true, false);
        restore_depth = true;
    } else if material_blend {
        // Material Blend always tests depth and never writes it, even when the
        // authored alpha happens to reach 255.
        fb.set_depth_policy(true, false);
        restore_depth = true;
    }

    for tri_idx in (0..mesh.indices.len()).step_by(3) {
        let i0 = mesh.indices[tri_idx] as usize;
        let i1 = mesh.indices[tri_idx + 1] as usize;
        let i2 = mesh.indices[tri_idx + 2] as usize;

        let p0 = mesh.vertices[i0].position;
        let p1 = mesh.vertices[i1].position;
        let p2 = mesh.vertices[i2].position;

        let c0 = mvp * Vec4::new(p0.x, p0.y, p0.z, 1.0);
        let c1 = mvp * Vec4::new(p1.x, p1.y, p1.z, 1.0);
        let c2 = mvp * Vec4::new(p2.x, p2.y, p2.z, 1.0);
        let n0 = transform::transform_normal(mesh.vertices[i0].normal, &normal_mat);
        let n1 = transform::transform_normal(mesh.vertices[i1].normal, &normal_mat);
        let n2 = transform::transform_normal(mesh.vertices[i2].normal, &normal_mat);
        let w0 = model.transform_point3(p0);
        let w1 = model.transform_point3(p1);
        let w2 = model.transform_point3(p2);

        let shade0 = if shaded {
            0.3 + 0.7 * diffuse(n0) + entity_lights.shade(n0, w0)
        } else {
            1.0
        };
        let shade1 = if shaded {
            0.3 + 0.7 * diffuse(n1) + entity_lights.shade(n1, w1)
        } else {
            1.0
        };
        let shade2 = if shaded {
            0.3 + 0.7 * diffuse(n2) + entity_lights.shade(n2, w2)
        } else {
            1.0
        };

        let (shade0, shade1, shade2) = if environment.is_some() && shaded {
            // Reuse the Gouraud interpolator for N dot L; RGB light is applied in linear space.
            (
                diffuse(n0) + entity_lights.shade(n0, w0),
                diffuse(n1) + entity_lights.shade(n1, w1),
                diffuse(n2) + entity_lights.shade(n2, w2),
            )
        } else {
            (shade0, shade1, shade2)
        };
        let (shade0, shade1, shade2) = if two_sided {
            (shade0.max(0.35), shade1.max(0.35), shade2.max(0.35))
        } else {
            (shade0, shade1, shade2)
        };
        rasterize_clipped_triangle(
            fb,
            [
                ClipVertex {
                    position: c0,
                    shade: shade0,
                    uv: mesh.vertices[i0].uv,
                    uv1: mesh.vertices[i0].uv1,
                    world: w0.to_array(),
                    normal: n0.to_array(),
                    color: color_at(i0),
                    layers: layers_at(i0),
                },
                ClipVertex {
                    position: c1,
                    shade: shade1,
                    uv: mesh.vertices[i1].uv,
                    uv1: mesh.vertices[i1].uv1,
                    world: w1.to_array(),
                    normal: n1.to_array(),
                    color: color_at(i1),
                    layers: layers_at(i1),
                },
                ClipVertex {
                    position: c2,
                    shade: shade2,
                    uv: mesh.vertices[i2].uv,
                    uv1: mesh.vertices[i2].uv1,
                    world: w2.to_array(),
                    normal: n2.to_array(),
                    color: color_at(i2),
                    layers: layers_at(i2),
                },
            ],
            color,
            texture,
            material,
            light_dir,
            camera_eye,
            shaded,
            pipeline.is_two_sided(),
            colored,
            vp_w,
            vp_h,
            lighting.map(|(mut surface, inverse, improved)| {
                if improved {
                    let up = (n0.y + n1.y + n2.y) / 3.0;
                    surface.ambient = crate::optimized_lighting::ambient(surface.ambient, up);
                }
                (surface, inverse)
            }),
            shadows.filter(|_| shaded),
            entity_lights,
            baked_probe,
        );
    }
    if restore_depth {
        fb.set_depth_policy(true, true);
    }
}

fn rasterize_world_line_command(
    fb: &mut Framebuffer,
    view_proj: &Mat4,
    start: Vec3,
    end: Vec3,
    vp_w: f32,
    vp_h: f32,
    color: [u8; 4],
    width: f32,
    depth_bias: f32,
    no_depth_test: bool,
) {
    let line = crate::api_graphic_basic::command_list::BasicLine {
        start,
        end,
        color,
        width,
        depth_bias,
    };
    let Some(line) =
        crate::api_graphic_basic::line_projection::prepare_line(&line, view_proj, [vp_w, vp_h])
    else {
        return;
    };
    let c0 = *view_proj * line.start.extend(1.0);
    let c1 = *view_proj * line.end.extend(1.0);

    let x0 = (c0.x / c0.w + 1.0) * 0.5 * vp_w;
    let y0 = (1.0 - c0.y / c0.w) * 0.5 * vp_h;
    let z0 = crate::api_graphic_basic::line_projection::biased_depth(c0.z / c0.w, depth_bias);

    let x1 = (c1.x / c1.w + 1.0) * 0.5 * vp_w;
    let y1 = (1.0 - c1.y / c1.w) * 0.5 * vp_h;
    let z1 = crate::api_graphic_basic::line_projection::biased_depth(c1.z / c1.w, depth_bias);

    if no_depth_test {
        rasterizer::rasterize_line_no_depth_width(
            fb, x0, y0, x1, y1, color[0], color[1], color[2], color[3], width,
        );
    } else {
        rasterizer::rasterize_line_width(
            fb, x0, y0, z0, x1, y1, z1, color[0], color[1], color[2], color[3], width,
        );
    }
}

/// Rasterize a renderer-owned 2D overlay without touching the scene depth
/// buffer. This is the CPU counterpart of ApiGraphicBasic's overlay pipeline.
fn rasterize_screen_triangle_no_depth(fb: &mut Framebuffer, points: [[f32; 2]; 3], color: [u8; 4], analytic:bool) {
    let min_x = points
        .iter()
        .map(|point| point[0])
        .fold(f32::INFINITY, f32::min)
        .floor()
        .clamp(0.0, fb.width() as f32) as u32;
    let min_y = points
        .iter()
        .map(|point| point[1])
        .fold(f32::INFINITY, f32::min)
        .floor()
        .clamp(0.0, fb.height() as f32) as u32;
    let max_x = points
        .iter()
        .map(|point| point[0])
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil()
        .clamp(0.0, fb.width() as f32) as u32;
    let max_y = points
        .iter()
        .map(|point| point[1])
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil()
        .clamp(0.0, fb.height() as f32) as u32;

    if min_x >= max_x || min_y >= max_y {
        return;
    }

    let edge = |a: [f32; 2], b: [f32; 2], p: [f32; 2]| {
        (p[0] - a[0]) * (b[1] - a[1]) - (p[1] - a[1]) * (b[0] - a[0])
    };
    let area = edge(points[0], points[1], points[2]);
    if area.abs() <= f32::EPSILON {
        return;
    }

    let scale = if analytic {
        [1, 2, 0].map(|i| {
            let a = points[i];
            let b = points[(i + 1) % 3];
            area.signum() / (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-6)
        })
    } else {
        [0.; 3]
    };
    for y in min_y..max_y {
        for x in min_x..max_x {
            let point = [x as f32 + 0.5, y as f32 + 0.5];
            let w0 = edge(points[1], points[2], point);
            let w1 = edge(points[2], points[0], point);
            let w2 = edge(points[0], points[1], point);
            let inside = if area > 0.0 {
                w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0
            } else {
                w0 <= 0.0 && w1 <= 0.0 && w2 <= 0.0
            };
            if analytic{
                let edge = (w0 * scale[0]).min(w1 * scale[1]).min(w2 * scale[2]);
                let coverage = (0.5 + edge).clamp(0., 1.);
                if coverage > 0. {
                    let alpha = (color[3] as f32 * coverage).round() as u8;
                    fb.blend_pixel_no_depth(x, y, color[0], color[1], color[2], alpha);
                }
            }else if inside {
                fb.blend_pixel_no_depth(x, y, color[0], color[1], color[2], color[3]);
            }
        }
    }
}

fn surface_edge_color(base_color: [u8; 4]) -> [u8; 4] {
    [
        base_color[0].saturating_sub(70),
        base_color[1].saturating_sub(70),
        base_color[2].saturating_sub(70),
        255,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_config::RenderConfig;

    #[test]
    fn material_scene_shader_validates_with_naga() {
        let module =
            naga::front::wgsl::parse_str(raf_agb::SHADER).expect("material scene WGSL must parse");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("material scene WGSL must validate");
    }

    #[test]
    fn material_scene_shadow_shader_validates_with_naga() {
        let source = format!("{}\n{}", raf_agb::SHADER, raf_agb::SHADOW_SHADER);
        let module =
            naga::front::wgsl::parse_str(&source).expect("material shadow WGSL must parse");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("material shadow WGSL must validate");
    }

    fn inline_material() -> raf_core::scene::MaterialAsset {
        raf_core::scene::MaterialAsset::default()
    }

    fn drawn_material(frame: &SceneRenderFrame) -> (Option<usize>, [u8; 4], Option<usize>) {
        frame
            .commands
            .commands()
            .iter()
            .find_map(|command| match command {
                GraphicCommand::DrawMesh {
                    material,
                    color,
                    texture_id,
                    ..
                } => Some((*material, *color, *texture_id)),
                _ => None,
            })
            .expect("the scene must draw a mesh")
    }

    #[test]
    fn material_albedo_precedes_node_color_and_legacy_texture() {
        let mut scene = SceneGraph::new();
        let cube = scene.add_root_with_primitive("Cube", Primitive::Cube);
        {
            let node = scene.get_mut(cube).unwrap();
            node.color = raf_core::scene::NodeColor::rgb(255, 0, 0);
            node.base_color_texture = Some("legacy.png".to_string());
            let mut material = inline_material();
            material.albedo = [0.0, 0.0, 1.0, 1.0];
            node.material = Some(raf_core::scene::MaterialRef::inline(material));
        }
        let camera = Camera::default();
        let mut renderer = SceneRenderer::new(64, 64);
        let frame = renderer.build_frame(
            &scene,
            &camera,
            64.0,
            64.0,
            &[],
            [20, 20, 20, 255],
            Vec3::Y,
            RenderOptions {
                show_grid_3d: false,
                ..RenderOptions::default()
            },
            None,
        );

        let (material_id, color, texture_id) = drawn_material(&frame);
        assert_eq!(color, [0, 0, 255, 255], "material albedo must win");
        assert_eq!(
            texture_id, None,
            "the legacy base-color texture must be ignored"
        );
        let material = frame
            .commands
            .material(material_id.expect("material draw"))
            .expect("registered material");
        assert_eq!(material.base_texture(), None);
        assert_eq!(material.alpha_mode, MaterialAlphaMode::Opaque);
    }

    #[test]
    fn material_mask_stays_opaque_and_blend_sorts_after_it() {
        let mut scene = SceneGraph::new();
        let mask = scene.add_root_with_primitive("Mask", Primitive::Cube);
        let blend = scene.add_root_with_primitive("Blend", Primitive::Cube);
        for (id, mode) in [
            (mask, MaterialAlphaMode::Mask),
            (blend, MaterialAlphaMode::Blend),
        ] {
            let mut material = inline_material();
            material.alpha_mode = mode;
            material.alpha_cutoff = 0.4;
            scene.get_mut(id).unwrap().material =
                Some(raf_core::scene::MaterialRef::inline(material));
        }
        scene.get_mut(blend).unwrap().position = Vec3::new(4.0, 0.0, 0.0);
        let camera = Camera::default();
        let mut renderer = SceneRenderer::new(64, 64);
        let frame = renderer.build_frame(
            &scene,
            &camera,
            64.0,
            64.0,
            &[],
            [20, 20, 20, 255],
            Vec3::Y,
            RenderOptions {
                show_grid_3d: false,
                ..RenderOptions::default()
            },
            None,
        );

        let mut modes = Vec::new();
        for command in frame.commands.commands() {
            if let GraphicCommand::DrawMesh {
                material: Some(id), ..
            } = command
            {
                modes.push(
                    frame
                        .commands
                        .material(*id)
                        .expect("registered material")
                        .alpha_mode,
                );
            }
        }
        assert_eq!(
            modes,
            vec![MaterialAlphaMode::Mask, MaterialAlphaMode::Blend],
            "opaque masked geometry must be submitted before blended geometry"
        );
    }

    #[test]
    fn fallback_surface_alpha_maps_to_job_queue_and_material_cutoff() {
        let mut scene = SceneGraph::new();
        let mask = scene.add_root_with_primitive("Mask", Primitive::Cube);
        let blend = scene.add_root_with_primitive("Blend", Primitive::Cube);
        for (id, mode, cutoff) in [
            (mask, MaterialAlphaMode::Mask, 0.37),
            (blend, MaterialAlphaMode::Blend, 0.61),
        ] {
            let node = scene.get_mut(id).expect("surface node exists");
            node.surface.alpha_mode = mode;
            node.surface.alpha_cutoff = cutoff;
        }
        scene.get_mut(blend).unwrap().position = Vec3::new(4.0, 0.0, 0.0);

        let camera = Camera::default();
        let mut renderer = SceneRenderer::new(64, 64);
        let frame = renderer.build_frame(
            &scene,
            &camera,
            64.0,
            64.0,
            &[],
            [20, 20, 20, 255],
            Vec3::Y,
            RenderOptions {
                show_grid_3d: false,
                ..RenderOptions::default()
            },
            None,
        );

        let mut parameters = Vec::new();
        for command in frame.commands.commands() {
            let material_id = match command {
                GraphicCommand::DrawMesh {
                    material: Some(id), ..
                }
                | GraphicCommand::DrawMeshBatch {
                    material: Some(id), ..
                } => Some(*id),
                _ => None,
            };
            if let Some(material_id) = material_id {
                let material = frame
                    .commands
                    .material(material_id)
                    .expect("surface material is registered");
                parameters.push((material.alpha_mode, material.alpha_cutoff));
            }
        }

        assert_eq!(
            parameters,
            vec![
                (MaterialAlphaMode::Mask, 0.37),
                (MaterialAlphaMode::Blend, 0.61)
            ],
            "Mask remains in the opaque queue, while Blend is deferred and both modes carry their cutoff"
        );
    }

    #[test]
    fn material_tiling_is_not_baked_into_the_shared_mesh() {
        let mut scene = SceneGraph::new();
        let cube = scene.add_root_with_primitive("Cube", Primitive::Cube);
        {
            let mut material = inline_material();
            material.texture_tiling = [3.0, 2.0];
            scene.get_mut(cube).unwrap().material =
                Some(raf_core::scene::MaterialRef::inline(material));
        }
        let camera = Camera::default();
        let mut renderer = SceneRenderer::new(64, 64);
        let frame = renderer.build_frame(
            &scene,
            &camera,
            64.0,
            64.0,
            &[],
            [20, 20, 20, 255],
            Vec3::Y,
            RenderOptions {
                show_grid_3d: false,
                ..RenderOptions::default()
            },
            None,
        );

        let (material_id, ..) = drawn_material(&frame);
        let material = frame
            .commands
            .material(material_id.expect("material draw"))
            .expect("registered material");
        assert_eq!(material.tiling, [3.0, 2.0]);
        let mesh_id = frame
            .commands
            .commands()
            .iter()
            .find_map(|command| match command {
                GraphicCommand::DrawMesh { mesh_id, .. } => Some(*mesh_id),
                _ => None,
            })
            .expect("mesh draw");
        let mesh = frame.commands.mesh(mesh_id).expect("registered mesh");
        assert!(
            mesh.vertices
                .iter()
                .all(|vertex| vertex.uv[0] <= 1.0 + 1e-6 && vertex.uv[1] <= 1.0 + 1e-6),
            "material tiling must stay a shader parameter, not a mesh variant"
        );
    }

    #[test]
    fn material_changes_invalidate_the_render_fingerprint() {
        let mut scene = SceneGraph::new();
        let cube = scene.add_root_with_primitive("Cube", Primitive::Cube);
        let mut material = inline_material();
        scene.get_mut(cube).unwrap().material =
            Some(raf_core::scene::MaterialRef::inline(material.clone()));
        let initial = scene.render_fingerprint();
        material.albedo = [1.0, 0.0, 0.0, 1.0];
        scene.get_mut(cube).unwrap().material =
            Some(raf_core::scene::MaterialRef::inline(material.clone()));
        assert_ne!(scene.render_fingerprint(), initial);
        let albedo = scene.render_fingerprint();
        material.normal_texture = Some("textures/normal.png".to_string());
        scene.get_mut(cube).unwrap().material =
            Some(raf_core::scene::MaterialRef::inline(material));
        assert_ne!(scene.render_fingerprint(), albedo);
    }

    #[test]
    fn material_factors_match_the_prepared_gpu_parameter_table() {
        let mut material = MeshMaterial::default();
        material.alpha_mode = MaterialAlphaMode::Mask;
        material.alpha_cutoff = 0.37;
        material.metallic = 0.8;
        material.roughness = 0.25;
        material.normal_scale = -2.0;
        material.emissive = [0.1, 0.2, 0.3];
        material.occlusion_strength = 0.6;
        material.tiling = [2.0, 4.0];
        let product = raf_agb::product::Material {
            metallic: material.metallic,
            roughness: material.roughness,
            normal_scale: material.normal_scale,
            emissive: material.emissive,
            occlusion_strength: material.occlusion_strength,
            alpha_mode: raf_agb::product::MaterialAlphaMode::Mask,
            alpha_cutoff: material.alpha_cutoff,
            tiling: material.tiling,
            ..raf_agb::product::Material::default()
        };
        let [metallic, roughness, normal_scale, occlusion] = product.parameters().factors;
        assert_eq!(metallic, material.metallic);
        assert_eq!(roughness, material.roughness);
        assert_eq!(normal_scale, material.normal_scale);
        assert_eq!(occlusion, material.occlusion_strength);
        let [u, v, cutoff, mode] = product.parameters().params;
        assert_eq!([u, v], material.tiling);
        assert_eq!(cutoff, material.alpha_cutoff);
        assert_eq!(mode, 1.0);
    }

    #[test]
    fn plane_two_sided_rasterization_accepts_both_windings() {
        let vertices = [
            ClipVertex {
                position: Vec4::new(-0.8, -0.8, 0.0, 1.0),
                shade: 1.0,
                uv: [0.0, 0.0],
                ..ClipVertex::default()
            },
            ClipVertex {
                position: Vec4::new(0.8, -0.8, 0.0, 1.0),
                shade: 1.0,
                uv: [1.0, 0.0],
                ..ClipVertex::default()
            },
            ClipVertex {
                position: Vec4::new(0.8, 0.8, 0.0, 1.0),
                shade: 1.0,
                uv: [1.0, 1.0],
                ..ClipVertex::default()
            },
        ];

        let back_face = [vertices[0], vertices[2], vertices[1]];
        let mut culled_framebuffer = Framebuffer::new(32, 32);
        culled_framebuffer.clear(0, 0, 0, 255);
        rasterize_clipped_triangle(
            &mut culled_framebuffer,
            back_face,
            [255, 64, 32, 255],
            None,
            None,
            Vec3::Y,
            Vec3::ZERO,
            false,
            false,
            false,
            32.0,
            32.0,
            None,
            None,
            &crate::entity_lights_frame::EntityLightFrame::default(),
            None,
        );
        assert!(!culled_framebuffer
            .pixels()
            .chunks_exact(4)
            .any(|pixel| pixel[0] == 255));

        for triangle in [vertices, back_face] {
            let mut framebuffer = Framebuffer::new(32, 32);
            framebuffer.clear(0, 0, 0, 255);
            rasterize_clipped_triangle(
                &mut framebuffer,
                triangle,
                [255, 64, 32, 255],
                None,
                None,
                Vec3::Y,
                Vec3::ZERO,
                false,
                true,
                false,
                32.0,
                32.0,
                None,
                None,
                &crate::entity_lights_frame::EntityLightFrame::default(),
                None,
            );

            assert!(framebuffer
                .pixels()
                .chunks_exact(4)
                .any(|pixel| pixel[0] == 255));
        }
    }

    #[test]
    fn adaptive_geometry_lod_hysteresis_prevents_boundary_chatter() {
        assert_eq!(adaptive_geometry_lod(17.0, None), 0);
        assert_eq!(adaptive_geometry_lod(19.0, Some(0)), 1);
        assert_eq!(adaptive_geometry_lod(15.0, Some(1)), 1);
        assert_eq!(adaptive_geometry_lod(11.0, Some(1)), 0);
        assert_eq!(adaptive_geometry_lod(74.0, Some(1)), 2);
        assert_eq!(adaptive_geometry_lod(64.0, Some(2)), 2);
        assert_eq!(adaptive_geometry_lod(55.0, Some(2)), 1);
    }

    #[test]
    fn geometry_detail_modes_change_curved_mesh_work() {
        let mut scene = SceneGraph::new();
        scene.add_root_with_primitive("Sphere", Primitive::Sphere);
        let camera = Camera::default();
        let mut renderer = SceneRenderer::new(320, 240);

        let render_triangles = |renderer: &mut SceneRenderer, detail: GeometryDetailMode| {
            renderer
                .build_frame(
                    &scene,
                    &camera,
                    320.0,
                    240.0,
                    &[],
                    [20, 20, 20, 255],
                    Vec3::Y,
                    RenderOptions {
                        show_grid_3d: false,
                        geometry_detail: detail,
                        ..RenderOptions::default()
                    },
                    None,
                )
                .stats
                .triangles_rendered
        };

        let efficient = render_triangles(&mut renderer, GeometryDetailMode::Efficient);
        let adaptive = render_triangles(&mut renderer, GeometryDetailMode::Adaptive);
        let detailed = render_triangles(&mut renderer, GeometryDetailMode::Detailed);
        assert_eq!(efficient, (8 - 1) * 12 * 2);
        assert_eq!(detailed, (24 - 1) * 36 * 2);
        assert!(adaptive >= efficient && adaptive <= detailed);
    }

    #[test]
    fn lightweight_scene_submission_keeps_all_visible_geometry() {
        let mut scene = SceneGraph::new();
        for index in 0..4 {
            scene.add_root_with_primitive(&format!("Sphere {index}"), Primitive::Sphere);
        }
        let camera = Camera::default();
        let mut renderer = SceneRenderer::new(320, 240);
        let expected_triangles = renderer.sphere_detail.medium().mesh.triangle_count() as u32 * 4;

        let frame = renderer.build_frame(
            &scene,
            &camera,
            320.0,
            240.0,
            &[],
            [20, 20, 20, 255],
            Vec3::new(0.4, 1.0, 0.2),
            RenderOptions::default(),
            None,
        );

        assert!(expected_triangles > RenderConfig::editor_lightweight().max_triangles);
        assert_eq!(frame.stats.visible_entities, 4);
        assert_eq!(frame.stats.triangles_rendered, expected_triangles);
    }

    #[test]
    fn visual_grid_submits_one_material_batch() {
        let mut scene = SceneGraph::new();
        let id = scene.add_root_with_primitive("Shelf", Primitive::Cube);
        let node = scene.get_mut(id).unwrap();
        let mut asset = raf_core::scene::MaterialAsset::default();
        asset.apply_surface_look("glow");
        asset.reflectance = 0.21;
        node.material = Some(raf_core::scene::MaterialRef::inline(asset));
        InstanceGrid::set(node, "instance_columns", 8.);
        InstanceGrid::set(node, "instance_rows", 6.);
        let frame = SceneRenderer::new(320, 240).build_frame(
            &scene, &Camera::default(), 320., 240., &[], [20, 20, 20, 255],
            Vec3::new(0.4, 1., 0.2), RenderOptions::default(), None,
        );
        let mut batches = frame.commands.commands().iter().filter_map(|command| match command {
            GraphicCommand::DrawMeshBatch { instances, material: Some(m), .. } =>
                Some((instances.len(), frame.commands.material(*m).unwrap())),
            _ => None,
        });
        let (copies, material) = batches.next().unwrap();
        assert_eq!(copies, 48);
        assert_eq!(material.reflectance, 0.21);
        assert!(material.emissive.iter().any(|&c| c > 1.));
        assert!(batches.next().is_none());
    }

    #[test]
    fn opaque_meshes_batch_inside_the_same_depth_bucket() {
        let mut scene = SceneGraph::new();
        scene.add_root_with_primitive("Cube A", Primitive::Cube);
        scene.add_root_with_primitive("Sphere", Primitive::Sphere);
        scene.add_root_with_primitive("Cube B", Primitive::Cube);
        let camera = Camera::default();
        let mut renderer = SceneRenderer::new(320, 240);

        let frame = renderer.build_frame(
            &scene,
            &camera,
            320.0,
            240.0,
            &[],
            [20, 20, 20, 255],
            Vec3::new(0.4, 1.0, 0.2),
            RenderOptions::default(),
            None,
        );

        assert!(frame.commands.commands().iter().any(|command| matches!(
            command,
            GraphicCommand::DrawMeshBatch { instances, .. } if instances.len() == 2
        )));
    }

    #[test]
    fn stable_scene_packets_ignore_camera_culling_and_lod_changes() {
        let mut scene = SceneGraph::new();
        for index in 0..32 {
            let id = scene.add_root_with_primitive(&format!("Cube {index}"), Primitive::Cube);
            if let Some(node) = scene.get_mut(id) {
                let angle = index as f32 / 32.0 * std::f32::consts::TAU;
                node.position = Vec3::new(angle.cos() * 8.0, index as f32 * 0.2, angle.sin() * 8.0);
            }
        }
        let options = RenderOptions {
            stable_scene_packet: true,
            show_grid_3d: false,
            selection_outline: false,
            ..RenderOptions::default()
        };
        let mut renderer = SceneRenderer::new(320, 240);
        let first_camera = Camera {
            position: Vec3::new(0.0, 2.0, 12.0),
            ..Camera::default()
        };
        let second_camera = Camera {
            position: Vec3::new(8.0, 3.0, 9.0),
            ..Camera::default()
        };
        let first = renderer.build_frame(
            &scene,
            &first_camera,
            320.0,
            240.0,
            &[],
            [20, 20, 20, 255],
            Vec3::Y,
            options.clone(),
            None,
        );
        let second = renderer.build_frame(
            &scene,
            &second_camera,
            320.0,
            240.0,
            &[],
            [20, 20, 20, 255],
            Vec3::Y,
            options,
            None,
        );
        assert_eq!(
            first.commands.content_hash(),
            second.commands.content_hash(),
            "stable packets must be camera independent"
        );
    }

    #[test]
    fn camera_only_frames_reuse_world_transform_cache() {
        let mut scene = SceneGraph::new();
        let cube = scene.add_root_with_primitive("Cube", Primitive::Cube);
        let camera = Camera::default();
        let mut renderer = SceneRenderer::new(320, 240);

        let _ = renderer.build_frame(
            &scene,
            &camera,
            320.0,
            240.0,
            &[],
            [20, 20, 20, 255],
            Vec3::Y,
            RenderOptions::default(),
            None,
        );
        let cached_revision = renderer.world_transforms.as_ref().unwrap().0;
        let _ = renderer.build_frame(
            &scene,
            &camera,
            320.0,
            240.0,
            &[],
            [20, 20, 20, 255],
            Vec3::Y,
            RenderOptions::default(),
            None,
        );
        assert_eq!(
            renderer.world_transforms.as_ref().unwrap().0,
            cached_revision
        );

        scene.get_mut(cube).unwrap().position = Vec3::X;
        let _ = renderer.build_frame(
            &scene,
            &camera,
            320.0,
            240.0,
            &[],
            [20, 20, 20, 255],
            Vec3::Y,
            RenderOptions::default(),
            None,
        );
        assert_ne!(
            renderer.world_transforms.as_ref().unwrap().0,
            cached_revision
        );
    }

    #[test]
    fn shared_scene_environment_clears_empty_views_and_still_renders_geometry() {
        let mut scene = SceneGraph::new();
        let camera = Camera::default();
        let mut renderer = SceneRenderer::new(64, 64);
        let options = RenderOptions {
            show_grid_3d: false,
            selection_outline: false,
            ..RenderOptions::default()
        };
        let pixels = renderer.render(
            &scene,
            &camera,
            64.0,
            64.0,
            &[],
            SCENE_BACKGROUND,
            SCENE_LIGHT_DIRECTION,
            options.clone(),
            None,
        );
        assert!(pixels
            .chunks_exact(4)
            .all(|pixel| pixel == SCENE_BACKGROUND));
        scene.add_root_with_primitive("Cube", Primitive::Cube);
        let frame = renderer.build_frame(
            &scene,
            &camera,
            64.0,
            64.0,
            &[],
            SCENE_BACKGROUND,
            SCENE_LIGHT_DIRECTION,
            options,
            None,
        );
        assert!(matches!(
            frame.commands.commands().first(),
            Some(GraphicCommand::Clear {
                r: 240,
                g: 240,
                b: 242,
                a: 255
            })
        ));
        assert_eq!(frame.stats.visible_entities, 1);
        assert!(frame.commands.commands().iter().any(|command| matches!(
            command,
            GraphicCommand::DrawMesh { .. } | GraphicCommand::DrawMeshBatch { .. }
        )));
    }

    #[test]
    fn base_color_textures_enter_through_the_budgeted_ingress() {
        let root = std::env::temp_dir().join(format!(
            "raf-scene-texture-ingress-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).expect("create temporary asset root");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 40, 20, 255]))
            .save(root.join("base.png"))
            .expect("write temporary texture");

        let mut scene = SceneGraph::new();
        let cube = scene.add_root_with_primitive("Cube", Primitive::Cube);
        scene.get_mut(cube).unwrap().base_color_texture = Some("base.png".to_string());
        let camera = Camera::default();
        let mut renderer = SceneRenderer::new(64, 64);
        renderer.set_asset_root(Some(root.clone()));
        let options = RenderOptions {
            show_grid_3d: false,
            ..RenderOptions::default()
        };
        let build = |renderer: &mut SceneRenderer, scene: &SceneGraph| {
            renderer.build_frame(
                scene,
                &camera,
                64.0,
                64.0,
                &[],
                [20, 20, 20, 255],
                Vec3::Y,
                options.clone(),
                None,
            )
        };

        // The first visible frame must not decode the PNG inline. It registers
        // the documented resident placeholder and queues the decode.
        let first = build(&mut renderer, &scene);
        let first_texture = first
            .commands
            .commands()
            .iter()
            .find_map(|command| match command {
                GraphicCommand::DrawMesh {
                    texture_id: Some(texture_id),
                    ..
                } => first.commands.texture(*texture_id),
                _ => None,
            })
            .expect("the cube keeps a placeholder texture while the decode is queued");
        assert_eq!((first_texture.width, first_texture.height), (8, 8));
        assert_eq!(
            first_texture.source,
            PathBuf::from(crate::api_graphic_basic::asset_ingress::TEXTURE_PLACEHOLDER_SOURCE),
            "an unqueued inline decode would put the authored pixels on the first frame"
        );
        let metrics = renderer.texture_ingress_metrics();
        assert_eq!(metrics.misses, 0);
        assert_eq!(metrics.visible_requests, 1);

        // Each redraw keeps the placeholder until the worker admits the real
        // texture on a later frame.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while renderer.texture_ingress_metrics().misses == 0 && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
            let _ = build(&mut renderer, &scene);
        }
        assert_eq!(renderer.texture_ingress_metrics().misses, 1);

        let ready = build(&mut renderer, &scene);
        let texture_id = ready
            .commands
            .commands()
            .iter()
            .find_map(|command| match command {
                GraphicCommand::DrawMesh {
                    texture_id: Some(texture_id),
                    ..
                } => Some(*texture_id),
                _ => None,
            })
            .expect("the cube should render with its base-color texture");
        let texture = ready
            .commands
            .texture(texture_id)
            .expect("the texture should be registered for the frame");
        assert_eq!((texture.width, texture.height), (8, 8));
        assert!(texture
            .source
            .starts_with(root.canonicalize().expect("canonical asset root")));
        assert_eq!(&texture.data[..4], &[200, 40, 20, 255]);

        let metrics = renderer.texture_ingress_metrics();
        assert_eq!(metrics.misses, 1);
        assert_eq!(metrics.entries, 1);
        assert!(metrics.hits >= 1);

        scene.get_mut(cube).unwrap().base_color_texture = Some("../base.png".to_string());
        let escaped = build(&mut renderer, &scene);
        assert!(!escaped.commands.commands().iter().any(|command| matches!(
            command,
            GraphicCommand::DrawMesh {
                texture_id: Some(_),
                ..
            }
        )));
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_replacement_texture_keeps_the_previous_variant_until_the_decode_lands() {
        let root =
            std::env::temp_dir().join(format!("raf-scene-texture-swap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("create temporary asset root");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 40, 20, 255]))
            .save(root.join("a.png"))
            .expect("write the first texture");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([20, 40, 200, 255]))
            .save(root.join("b.png"))
            .expect("write the replacement texture");

        let mut scene = SceneGraph::new();
        let cube = scene.add_root_with_primitive("Cube", Primitive::Cube);
        scene.get_mut(cube).unwrap().base_color_texture = Some("a.png".to_string());
        let camera = Camera::default();
        let mut renderer = SceneRenderer::new(64, 64);
        renderer.set_asset_root(Some(root.clone()));
        renderer.prewarm_scene_textures(&scene, raf_core::project::TextureQualityMode::Adaptive);
        let options = RenderOptions {
            show_grid_3d: false,
            ..RenderOptions::default()
        };
        let build = |renderer: &mut SceneRenderer, scene: &SceneGraph| {
            renderer.build_frame(
                scene,
                &camera,
                64.0,
                64.0,
                &[],
                [20, 20, 20, 255],
                Vec3::Y,
                options.clone(),
                None,
            )
        };
        let drawn_texture_source = |frame: &SceneRenderFrame| -> Option<PathBuf> {
            frame
                .commands
                .commands()
                .iter()
                .find_map(|command| match command {
                    GraphicCommand::DrawMesh {
                        texture_id: Some(texture_id),
                        ..
                    } => frame
                        .commands
                        .texture(*texture_id)
                        .map(|texture| texture.source.clone()),
                    _ => None,
                })
        };

        let warm = build(&mut renderer, &scene);
        let source = drawn_texture_source(&warm).expect("the warmed texture is registered");
        assert!(source.ends_with("a.png"));
        let baseline_misses = renderer.texture_ingress_metrics().misses;

        // The replacement is queued, not decoded on the redraw: the node must
        // keep rendering its previous admitted texture this frame.
        scene.get_mut(cube).unwrap().base_color_texture = Some("b.png".to_string());
        let swapped = build(&mut renderer, &scene);
        let source = drawn_texture_source(&swapped).expect("the previous texture stays visible");
        assert!(
            source.ends_with("a.png"),
            "a queued replacement must not drop the previous visible texture"
        );
        let metrics = renderer.texture_ingress_metrics();
        assert_eq!(metrics.misses, baseline_misses, "the redraw decoded inline");
        assert_eq!(metrics.visible_requests, 1);

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while renderer.texture_ingress_metrics().misses == baseline_misses
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
            let _ = build(&mut renderer, &scene);
        }
        assert_eq!(
            renderer.texture_ingress_metrics().misses,
            baseline_misses + 1,
            "the replacement is admitted on a later frame"
        );

        let ready = build(&mut renderer, &scene);
        let source = drawn_texture_source(&ready).expect("the replacement is registered");
        assert!(source.ends_with("b.png"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn surface_edges_do_not_break_mesh_instancing() {
        let mut scene = SceneGraph::new();
        scene.add_root_with_primitive("Cube A", Primitive::Cube);
        scene.add_root_with_primitive("Cube B", Primitive::Cube);
        let camera = Camera::default();
        let mut renderer = SceneRenderer::new(320, 240);
        let options = RenderOptions {
            show_grid_3d: false,
            solid_show_surface_edges: true,
            ..RenderOptions::default()
        };

        let frame = renderer.build_frame(
            &scene,
            &camera,
            320.0,
            240.0,
            &[],
            [20, 20, 20, 255],
            Vec3::Y,
            options,
            None,
        );

        assert!(matches!(
            frame.commands.commands().first(),
            Some(GraphicCommand::Clear { .. })
        ));
        assert!(frame.commands.commands().iter().any(|command| matches!(
            command,
            GraphicCommand::DrawMeshBatch { instances, .. } if instances.len() == 2
        )));
        assert_eq!(
            frame
                .commands
                .commands()
                .iter()
                .filter(|command| matches!(command, GraphicCommand::DrawLineBatch { .. }))
                .count(),
            1
        );
    }

    #[test]
    fn new_primitives_render_their_cached_meshes_and_bounds() {
        let renderer = SceneRenderer::new(320, 240);
        assert_eq!(
            renderer.local_bounds_for_primitive(Primitive::Wedge),
            primitives::wedge(1).aabb()
        );
        assert_eq!(
            renderer.local_bounds_for_primitive(Primitive::Torus),
            primitives::torus(32, 16).aabb()
        );
        assert_eq!(
            renderer.local_bounds_for_primitive(Primitive::Prism),
            primitives::prism(24).aabb()
        );
        assert_eq!(
            renderer.local_bounds_for_primitive(Primitive::Sphere2D),
            primitives::sphere2d(32, 16).aabb()
        );

        let mut scene = SceneGraph::new();
        for primitive in [
            Primitive::Wedge,
            Primitive::Torus,
            Primitive::Prism,
            Primitive::Sphere2D,
        ] {
            scene.add_root_with_primitive(primitive.label(), primitive);
        }
        let expected_triangles = primitives::wedge(1).triangle_count()
            + primitives::torus(32, 16).triangle_count()
            + primitives::prism(24).triangle_count()
            + primitives::sphere2d(32, 16).triangle_count();
        let camera = Camera::default();
        let mut renderer = SceneRenderer::new(320, 240);
        let frame = renderer.build_frame(
            &scene,
            &camera,
            320.0,
            240.0,
            &[],
            [20, 20, 20, 255],
            Vec3::Y,
            RenderOptions {
                show_grid_3d: false,
                ..RenderOptions::default()
            },
            None,
        );

        assert_eq!(frame.stats.visible_entities, 4);
        assert_eq!(frame.stats.triangles_rendered as usize, expected_triangles);
    }

    #[test]
    fn sphere2d_billboards_toward_the_camera_and_renders_two_sided() {
        let position = Vec3::new(2.0, -1.0, 0.5);
        let mut scene = SceneGraph::new();
        let sphere2d = scene.add_root_with_primitive("Sphere 2D", Primitive::Sphere2D);
        scene.get_mut(sphere2d).unwrap().position = position;
        let camera = Camera::default();
        let mut renderer = SceneRenderer::new(320, 240);
        let frame = renderer.build_frame(
            &scene,
            &camera,
            320.0,
            240.0,
            &[],
            [20, 20, 20, 255],
            Vec3::Y,
            RenderOptions {
                show_grid_3d: false,
                ..RenderOptions::default()
            },
            None,
        );

        let mut pipeline = None;
        let mut drawn = None;
        for command in frame.commands.commands() {
            match command {
                GraphicCommand::SetPipeline(kind) => pipeline = Some(*kind),
                GraphicCommand::DrawMesh { transform, .. } => {
                    drawn = Some((pipeline, *transform));
                }
                GraphicCommand::DrawMeshBatch { instances, .. } => {
                    if let Some(instance) = instances.first() {
                        drawn = Some((pipeline, instance.transform));
                    }
                }
                _ => {}
            }
        }
        let (pipeline, transform) = drawn.expect("Sphere2D should be drawn");
        assert!(matches!(
            pipeline,
            Some(BasicPipelineKind::PbrLitTwoSided | BasicPipelineKind::FlatColorTwoSided)
        ));
        assert!((transform.w_axis.truncate() - position).length() < 1e-5);
        let forward = (camera.position - position).normalize();
        assert!((transform.z_axis.truncate().normalize() - forward).length() < 1e-5);
        let up = transform.y_axis.truncate().normalize();
        assert!(up.dot(Vec3::Y) > 0.0);
        assert!(up.dot(forward).abs() < 1e-5);
    }

    fn last_drawn_transform(frame: &SceneRenderFrame) -> Option<Mat4> {
        let mut transform = None;
        for command in frame.commands.commands() {
            match command {
                GraphicCommand::DrawMesh {
                    transform: draw, ..
                } => transform = Some(*draw),
                GraphicCommand::DrawMeshBatch { instances, .. } => {
                    if let Some(instance) = instances.first() {
                        transform = Some(instance.transform);
                    }
                }
                _ => {}
            }
        }
        transform
    }

    #[test]
    fn surface_unlit_and_double_sided_select_the_flat_two_sided_pipeline() {
        let mut scene = SceneGraph::new();
        let cube = scene.add_root_with_primitive("Unlit Cube", Primitive::Cube);
        {
            let node = scene.get_mut(cube).unwrap();
            node.surface.unlit = true;
            node.surface.double_sided = true;
        }
        let camera = Camera::default();
        let mut renderer = SceneRenderer::new(128, 128);
        let frame = renderer.build_frame(
            &scene,
            &camera,
            128.0,
            128.0,
            &[],
            [20, 20, 20, 255],
            Vec3::Y,
            RenderOptions {
                show_grid_3d: false,
                ..RenderOptions::default()
            },
            None,
        );

        let mut pipeline = None;
        let mut drawn_pipeline = None;
        for command in frame.commands.commands() {
            match command {
                GraphicCommand::SetPipeline(kind) => pipeline = Some(*kind),
                GraphicCommand::DrawMesh { .. } | GraphicCommand::DrawMeshBatch { .. } => {
                    drawn_pipeline = pipeline;
                }
                _ => {}
            }
        }
        assert_eq!(drawn_pipeline, Some(BasicPipelineKind::FlatColorTwoSided));
    }

    #[test]
    fn base_pivot_shifts_draw_geometry_without_moving_the_authored_origin() {
        let mut scene = SceneGraph::new();
        let cube = scene.add_root_with_primitive("Pivot Cube", Primitive::Cube);
        scene.get_mut(cube).unwrap().pivot = raf_core::scene::PivotMode::Base;
        let camera = Camera::default();
        let mut renderer = SceneRenderer::new(128, 128);
        let frame = renderer.build_frame(
            &scene,
            &camera,
            128.0,
            128.0,
            &[],
            [20, 20, 20, 255],
            Vec3::Y,
            RenderOptions {
                show_grid_3d: false,
                ..RenderOptions::default()
            },
            None,
        );

        assert!(
            (scene.world_matrix(cube).w_axis.truncate() - Vec3::ZERO).length() < 1e-6,
            "the authored node transform must keep the pivot origin"
        );
        let transform = last_drawn_transform(&frame).expect("cube should be drawn");
        assert!(
            (transform.w_axis.truncate() - Vec3::new(0.0, 0.5, 0.0)).length() < 1e-5,
            "unexpected drawn translation {:?}",
            transform.w_axis.truncate()
        );
    }

    #[test]
    fn primitive_tiling_cache_scales_uvs_and_stays_bounded() {
        let renderer = SceneRenderer::new(64, 64);
        let base = Arc::clone(&renderer.cube_basic_mesh);
        let mut cache = BoundedCache::new(MAX_PRIMITIVE_TILING_CACHE_ENTRIES);
        let key = PrimitiveTilingKey {
            primitive: primitive_batch_key(Primitive::Cube),
            lod: 1,
            tiling: [2.0_f32.to_bits(), 3.0_f32.to_bits()],
        };
        let tiled = tiled_primitive_basic(&mut cache, key, &base, [2.0, 3.0]);
        assert_eq!(tiled.vertices.len(), base.vertices.len());
        assert!(tiled
            .vertices
            .iter()
            .zip(&base.vertices)
            .all(
                |(tiled, base)| (tiled.uv[0] - base.uv[0] * 2.0).abs() < 1e-6
                    && (tiled.uv[1] - base.uv[1] * 3.0).abs() < 1e-6
            ));

        let cached = tiled_primitive_basic(&mut cache, key, &base, [2.0, 3.0]);
        assert!(Arc::ptr_eq(&tiled, &cached));

        for index in 0..(MAX_PRIMITIVE_TILING_CACHE_ENTRIES + 8) {
            let key = PrimitiveTilingKey {
                primitive: index as u8,
                lod: 1,
                tiling: [2.0_f32.to_bits(), 3.0_f32.to_bits()],
            };
            let _ = tiled_primitive_basic(&mut cache, key, &base, [2.0, 3.0]);
            assert!(cache.len() <= MAX_PRIMITIVE_TILING_CACHE_ENTRIES);
        }
    }
}
