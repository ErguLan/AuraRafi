//! Runtime terrain: per-node streaming, disk-first page loading, worker-backed
//! generation, a small LOD0 collision cache, and read-only surface snapshots.
//!
//! Each [`crate::raf_core::terrain::TerrainComponent`] scene node owns an
//! independent page source and streamer. Pages are generated in terrain-local
//! coordinates and transformed by the node's yaw/translation/uniform-XZ-scale
//! placement. The streamer provides render-oriented LOD pages; collision reads
//! LOD0 pages from the critical ring plus any resident LOD0 streamer page.
//!
//! Page generation runs on bounded workers. The fixed tick only admits page
//! requests (two per update across the whole terrain set), polls finished
//! pages, and applies road carve before pages leave the loader.

pub mod collision;

pub use collision::{
    TerrainCollision, TerrainPenetration, TerrainQuery, TerrainRayHit, TerrainSample,
    TerrainSurfaceSupport,
};

#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use glam::{Mat4, Vec3};
#[cfg(not(target_arch = "wasm32"))]
use raf_assets::terrain::NativeTerrainPageSource;
use raf_assets::terrain::SyncTerrainPageSource;
use raf_assets::terrain::{
    build_flat_height_page, ChunkBounds, TerrainDiskConfig, TerrainDiskStats, TerrainHeightPage,
    TerrainLayerPage, TerrainManifest, TerrainPageData, TerrainPageDisk, TerrainPageKey,
    TerrainPageLoad, TerrainPageLoader, TerrainPageSource, TerrainStreamEvent, TerrainStreamer,
    TerrainStreamerConfig, TerrainStreamerStats,
};
use raf_core::scene::{SceneGraph, SceneNodeId};
use raf_core::terrain::{
    chunk_cells, dequantize_height_m, evaluate_layer_weights, max_lod_for_cells, quantize_height_m,
    ChunkCoord, HeightField, RoadComponent, RoadNetwork, RoadPath, RoadSpline, TerrainAutoRule,
    TerrainComponent, TerrainGenerator, TerrainGeneratorParams, TerrainLayerDef,
    TerrainRegionBounds, TERRAIN_ENDLESS_MAX_CHUNK_COORD, TERRAIN_MAX_LOD, TERRAIN_PAGE_HALO,
    TERRAIN_REGION_BOUNDS_EPSILON,
};
use uuid::Uuid;

use collision::sample_page_surface;

/// Maximum page requests admitted per fixed update across the whole terrain
/// set. Critical LOD0 pages and streamer pages share this budget; nodes take
/// turns in a deterministic rotation.
pub const TERRAIN_MAX_PAGE_BUILDS_PER_UPDATE: usize = 2;
/// Chebyshev radius, in chunks, of the LOD0 collision cache.
pub const TERRAIN_CRITICAL_RADIUS_CHUNKS: i32 = 1;
/// Maximum critical chunks in the square ring (radius + one page slot).
const TERRAIN_CRITICAL_PAGE_SLOTS: usize =
    ((TERRAIN_CRITICAL_RADIUS_CHUNKS * 2 + 1) * (TERRAIN_CRITICAL_RADIUS_CHUNKS * 2 + 1)) as usize;
/// Hard cap for synchronous critical page generation during world preparation.
/// The focus chunk is built first; remaining pages stream in at the normal
/// per-update budget and the shortfall is reported.
pub const TERRAIN_CRITICAL_SPAWN_BUILD_LIMIT: usize = 4;
/// Maximum number of height-grid cells a single raycast may visit across all
/// terrain nodes.
pub const TERRAIN_RAYCAST_MAX_CELLS: usize = 512;
/// Slope above which dynamic bodies slide downhill, in degrees.
pub const TERRAIN_SLIDE_SLOPE_DEGREES: f32 = 40.0;
/// Friction used when a terrain asset declares no material layers.
pub const TERRAIN_DEFAULT_FRICTION: f32 = 0.8;
/// Worker threads used per terrain node for page generation.
pub const TERRAIN_PAGE_WORKERS: usize = 2;
/// In-flight page cap for one terrain node's worker source.
pub const TERRAIN_MAX_IN_FLIGHT_PAGES: usize = 8;
/// Maximum admitted page requests per source update.
pub const TERRAIN_SOURCE_REQUEST_BUDGET: usize = TERRAIN_MAX_PAGE_BUILDS_PER_UPDATE;

/// Runtime page unit: a height page plus its optional layer weights.
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeTerrainPage {
    pub height: Arc<TerrainHeightPage>,
    pub layers: Option<Arc<TerrainLayerPage>>,
}

impl RuntimeTerrainPage {
    pub fn new(height: Arc<TerrainHeightPage>, layers: Option<Arc<TerrainLayerPage>>) -> Self {
        Self { height, layers }
    }

    pub fn height_page(&self) -> &TerrainHeightPage {
        &self.height
    }

    pub fn layer_page(&self) -> Option<&TerrainLayerPage> {
        self.layers.as_deref()
    }
}

impl TerrainPageData for RuntimeTerrainPage {
    fn resident_bytes(&self) -> usize {
        self.height.resident_bytes()
            + self
                .layers
                .as_ref()
                .map_or(0, |layers| layers.resident_bytes())
    }
}

/// One authored height page pushed by the editor into the live preview.
///
/// Interactive sculpt keeps the edited surface in memory so the viewport shows
/// it before the atomic disk write lands. The runtime installs it in place of
/// the resident page; layer weights stay untouched because sculpt does not
/// modify them.
#[derive(Debug, Clone)]
pub struct RuntimeTerrainPageEdit {
    pub chunk: ChunkCoord,
    pub lod: u8,
    pub height: Arc<TerrainHeightPage>,
    pub layers: Option<Arc<TerrainLayerPage>>,
}

/// Terrain-local result of an asset-scoped raycast.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainAssetRayHit {
    pub point: Vec3,
    pub normal: Vec3,
    pub height_m: f32,
    pub distance_m: f32,
    pub chunk: ChunkCoord,
    pub layer_index: usize,
}

/// Asset-scoped raycast outcome.
///
/// `authoritative == false` means the asset has no warm critical LOD0 ring (or
/// no collision), so a miss is not proof that the authored surface is absent.
/// Hosts must fall back to the disk-backed query or to the empty-region base
/// plane.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainAssetRaycast {
    pub hit: Option<TerrainAssetRayHit>,
    pub authoritative: bool,
}

/// Runtime terrain state for one scene. Nodes are keyed by their stable UUID so
/// adding or removing scene-node indices never reorders terrain updates.
#[derive(Default)]
pub struct RuntimeTerrainSet {
    nodes: BTreeMap<Uuid, RuntimeTerrainNode>,
    failures: BTreeMap<Uuid, TerrainNodeFailure>,
    road_orphans: BTreeMap<Uuid, String>,
    root: Option<Arc<PathBuf>>,
    scene_revision: u64,
    revision: u64,
    /// Advances only when the renderable page set or node placement changes.
    render_revision: u64,
    update_index: u64,
}

impl RuntimeTerrainSet {
    /// Discover terrain nodes and generate the synchronous critical LOD0 ring.
    ///
    /// Missing or invalid assets are reported and skipped; they never abort the
    /// rest of the runtime. This runs once before the fixed tick starts.
    pub fn prepare(&mut self, scene: &SceneGraph, project_root: &Path, focus: Vec3) -> Vec<String> {
        self.root = Some(Arc::new(project_root.to_path_buf()));
        self.scene_revision = scene.document_revision();
        self.update_index = 0;
        self.revision = self.revision.wrapping_add(1);
        self.sync(scene, project_root, true, focus)
    }

    /// Advance every terrain node by one fixed tick.
    ///
    /// Nodes are processed in stable UUID order. The whole set may admit at
    /// most [`TERRAIN_MAX_PAGE_BUILDS_PER_UPDATE`] page requests per update; one
    /// node owns the request budget each tick in a deterministic rotation,
    /// while every node still polls completed pages and unloads. Page generation
    /// itself happens on workers, not inside this call.
    pub fn update(&mut self, scene: &SceneGraph, focus: Vec3) -> Vec<String> {
        self.update_index = self.update_index.wrapping_add(1);
        self.revision = self.revision.wrapping_add(1);
        let Some(root) = self.root.clone() else {
            return Vec::new();
        };
        let mut messages = Vec::new();
        let scene_revision = scene.document_revision();
        if scene_revision != self.scene_revision {
            self.scene_revision = scene_revision;
            messages.extend(self.sync(scene, root.as_path(), false, focus));
        }
        let count = self.nodes.len();
        let budget_owner = if count == 0 {
            None
        } else {
            self.nodes
                .keys()
                .nth(self.update_index as usize % count)
                .copied()
        };
        let mut render_changed = false;
        for (uuid, node) in self.nodes.iter_mut() {
            let budget = if Some(*uuid) == budget_owner {
                TERRAIN_SOURCE_REQUEST_BUDGET
            } else {
                0
            };
            node.streamer.source_mut().begin_update(budget);
            messages.extend(node.refresh_critical(focus));
            let events = node.streamer.update(focus.x, focus.z);
            render_changed |= node.apply_stream_events(events, &mut messages);
            node.sync_stats();
        }
        if render_changed {
            self.render_revision = self.render_revision.wrapping_add(1);
        }
        messages
    }

    /// Read-only collision view for physics and hosts.
    pub fn collision(&self) -> collision::TerrainCollision<'_> {
        collision::TerrainCollision::new(self)
    }

    pub fn update_index(&self) -> u64 {
        self.update_index
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Render-only revision.
    ///
    /// Increments when a resident render page is loaded, unloaded or upgraded,
    /// when a critical page appears or leaves the render view, or when a terrain
    /// node appears, disappears or is reloaded. It does not advance on fixed
    /// ticks that only update streamer bookkeeping.
    pub fn render_revision(&self) -> u64 {
        self.render_revision
    }

    /// Read-only view of each terrain node and its resident render pages.
    ///
    /// Hosts use this to build renderer-owned meshes without exposing or
    /// mutating the runtime's streaming maps. A render page shadows the critical
    /// page for the same chunk; layer pages are exposed beside height pages.
    pub fn render_nodes(&self) -> impl Iterator<Item = TerrainRenderNode<'_>> + '_ {
        self.nodes.values().map(RuntimeTerrainNode::render_view)
    }

    pub fn has_nodes(&self) -> bool {
        !self.nodes.is_empty()
    }

    /// Project root discovered by [`Self::prepare`]. Read-only: adapters use it
    /// to resolve layer `.rafmat` documents for the render frame.
    pub fn project_root(&self) -> Option<&Path> {
        self.root.as_deref().map(PathBuf::as_path)
    }

    /// Highest resident terrain surface at a world XZ position.
    pub fn height_at(&self, world_x: f32, world_z: f32) -> Option<f32> {
        self.collision().height_at(world_x, world_z)
    }

    pub fn sample_at(&self, world_x: f32, world_z: f32) -> Option<TerrainSample> {
        self.collision().sample_at(world_x, world_z)
    }

    pub fn raycast(
        &self,
        origin: Vec3,
        direction: Vec3,
        max_distance_m: f32,
    ) -> Option<TerrainRayHit> {
        self.collision().raycast(origin, direction, max_distance_m)
    }

    /// Raycast one terrain asset using terrain-local coordinates.
    ///
    /// This is the same resident-page traversal the sculpt brush cursor uses,
    /// scoped to the asset the panel is editing. `authoritative == false` tells
    /// the caller to fall back to the disk-backed query (headless tools, fresh
    /// nodes and empty regions before any page exists).
    pub fn raycast_asset_local(
        &self,
        asset: &str,
        origin: Vec3,
        direction: Vec3,
        max_distance_m: f32,
    ) -> TerrainAssetRaycast {
        let unavailable = TerrainAssetRaycast {
            hit: None,
            authoritative: false,
        };
        if !origin.is_finite()
            || !direction.is_finite()
            || !max_distance_m.is_finite()
            || max_distance_m <= 0.0
        {
            return unavailable;
        }
        let Some(reference) = normalize_asset_reference(asset) else {
            return unavailable;
        };
        let Some(node) = self
            .nodes
            .values()
            .find(|node| node_asset_matches(node, &reference))
        else {
            return unavailable;
        };
        if !node.collision || !node.has_collision_pages() {
            return unavailable;
        }
        let Some(direction) = direction.try_normalize() else {
            return unavailable;
        };
        let world_origin = node.placement.local_to_world(origin);
        let world_direction = node.placement.world.transform_vector3(direction);
        if !world_origin.is_finite() || !world_direction.is_finite() {
            return unavailable;
        }
        let mut budget = TERRAIN_RAYCAST_MAX_CELLS;
        let hit = node.raycast_lod0(world_origin, world_direction, max_distance_m, &mut budget);
        let Some(hit) = hit else {
            return TerrainAssetRaycast {
                hit: None,
                authoritative: true,
            };
        };
        let local_point = node.placement.world_to_local(hit.point);
        let local_normal = node.placement.normal_to_local(hit.normal);
        if !local_point.is_finite() || !local_normal.is_finite() {
            return TerrainAssetRaycast {
                hit: None,
                authoritative: true,
            };
        }
        TerrainAssetRaycast {
            hit: Some(TerrainAssetRayHit {
                point: local_point,
                normal: local_normal,
                height_m: local_point.y,
                distance_m: hit.distance_m,
                chunk: hit.chunk,
                layer_index: hit.layer_index,
            }),
            authoritative: true,
        }
    }

    /// Install authored height pages in the live preview.
    ///
    /// Resident layer weights are preserved. The render revision advances so
    /// the retained terrain frame rebuilds the affected surface, and the disk
    /// cache adopts the same page so a later reload cannot resurrect the
    /// pre-edit surface while the queued atomic write lands.
    pub fn apply_edited_pages(&mut self, asset: &str, edits: &[RuntimeTerrainPageEdit]) -> usize {
        if edits.is_empty() {
            return 0;
        }
        let Some(reference) = normalize_asset_reference(asset) else {
            return 0;
        };
        let mut applied = 0usize;
        for node in self.nodes.values_mut() {
            if !node_asset_matches(node, &reference) {
                continue;
            }
            for edit in edits {
                // The first interactive page authored in an empty region turns
                // that chunk on immediately, before the queued manifest write
                // reaches the next preview reload.
                node.activate_canvas_for_chunks(&[edit.chunk]);
                let layers = edit
                    .layers
                    .clone()
                    .or_else(|| {
                        node.render
                            .get(&edit.chunk)
                            .and_then(|page| page.layers.clone())
                    })
                    .or_else(|| {
                        node.critical
                            .get(&edit.chunk)
                            .and_then(|page| page.layers.clone())
                    });
                let page = Arc::new(RuntimeTerrainPage::new(Arc::clone(&edit.height), layers));
                node.loader
                    .disk
                    .insert_shared_height(Arc::clone(&edit.height));
                if edit.lod == 0 && node.critical.contains_key(&edit.chunk) {
                    node.critical.insert(edit.chunk, Arc::clone(&page));
                }
                node.render.insert(edit.chunk, page);
                applied += 1;
            }
            node.sync_stats();
        }
        if applied > 0 {
            self.render_revision = self.render_revision.wrapping_add(1);
        }
        applied
    }

    /// Reload specific chunks through the worker-first streaming path.
    ///
    /// The previous page stays visible until the replacement arrives; worker
    /// pools stay alive and no synchronous prepare runs. Used after paint,
    /// bake-adjacent writes and any authoring step that changed page files.
    pub fn refresh_chunks(&mut self, asset: &str, chunks: &[ChunkCoord]) -> usize {
        if chunks.is_empty() {
            return 0;
        }
        let Some(reference) = normalize_asset_reference(asset) else {
            return 0;
        };
        let mut touched = 0usize;
        for node in self.nodes.values_mut() {
            if !node_asset_matches(node, &reference) {
                continue;
            }
            // A synchronous paint or relief stamp authors the touched chunks.
            // Only those chunks join the canvas, so a small edit does not
            // materialize the rest of the region.
            node.activate_canvas_for_chunks(chunks);
            for chunk in chunks {
                // Paint rewrites layer weights. Height entries stay cached so a
                // queued sculpt write is not undone by a stale disk read.
                node.loader.disk.invalidate_layers(*chunk);
            }
            node.streamer.refresh_chunks(chunks.iter().copied());
            touched += chunks.len();
        }
        touched
    }

    /// Anonymous stable identity for a scene node UUID, used by support state.
    pub fn supports_collision(&self, uuid: Uuid) -> bool {
        self.nodes.get(&uuid).is_some_and(|node| node.collision)
    }

    pub fn snapshot(&self) -> TerrainSetSnapshot {
        TerrainSetSnapshot {
            revision: self.revision,
            update: self.update_index,
            nodes: self
                .nodes
                .values()
                .map(RuntimeTerrainNode::snapshot)
                .collect(),
            failures: self
                .failures
                .values()
                .map(TerrainNodeFailure::snapshot)
                .collect(),
        }
    }

    fn sync(
        &mut self,
        scene: &SceneGraph,
        project_root: &Path,
        spawn: bool,
        focus: Vec3,
    ) -> Vec<String> {
        struct Present {
            uuid: Uuid,
            node_id: SceneNodeId,
            name: String,
            component: TerrainComponent,
            matrix: Mat4,
            placement: TerrainPlacement,
            placement_error: Option<String>,
            finite: bool,
        }
        let mut present = Vec::new();
        for (id, node) in scene.iter() {
            if !scene.is_valid_node(id) {
                continue;
            }
            let Some(component) = node.terrain.clone() else {
                continue;
            };
            let matrix = scene.world_matrix(id);
            let position = matrix.transform_point3(Vec3::ZERO);
            let finite = position.is_finite() && matrix.is_finite();
            let placement = TerrainPlacement::from_matrix(matrix);
            let placement_error = placement.as_ref().err().cloned();
            let placement =
                placement.unwrap_or_else(|_| TerrainPlacement::fallback([position.x, position.z]));
            present.push(Present {
                uuid: node.uuid,
                node_id: id,
                name: node.name.clone(),
                component,
                matrix,
                placement,
                placement_error,
                finite,
            });
        }
        present.sort_by_key(|entry| entry.uuid);
        let ids: BTreeSet<Uuid> = present.iter().map(|entry| entry.uuid).collect();
        let mut render_changed = false;
        self.nodes.retain(|uuid, _| {
            let keep = ids.contains(uuid);
            render_changed |= !keep;
            keep
        });
        self.failures.retain(|uuid, _| ids.contains(uuid));

        // Resolve road nodes to their nearest ancestor terrain. The relative
        // matrix keeps road points in terrain-local space even when the road
        // node is offset, rotated or scaled under the terrain.
        let mut roads_by_terrain: BTreeMap<Uuid, Vec<RoadPresent>> = BTreeMap::new();
        let mut orphans: BTreeMap<Uuid, String> = BTreeMap::new();
        for (id, node) in scene.iter() {
            if !scene.is_valid_node(id) {
                continue;
            }
            let Some(component) = node.road.clone() else {
                continue;
            };
            match terrain_ancestor(scene, id) {
                Some(terrain_id) => {
                    let terrain_uuid = scene
                        .get(terrain_id)
                        .map(|terrain| terrain.uuid)
                        .unwrap_or(node.uuid);
                    roads_by_terrain
                        .entry(terrain_uuid)
                        .or_default()
                        .push(RoadPresent {
                            uuid: node.uuid,
                            name: node.name.clone(),
                            component,
                            world_matrix: scene.world_matrix(id),
                            surface_color: [node.color.r, node.color.g, node.color.b, 255],
                        });
                }
                None => {
                    orphans.insert(
                        node.uuid,
                        format!(
                            "Road '{}' ({}) is not parented to a terrain node.",
                            node.name,
                            component.spline.points.len()
                        ),
                    );
                }
            }
        }

        let mut messages = Vec::new();
        for (uuid, message) in &orphans {
            if self.road_orphans.get(uuid) != Some(message) {
                messages.push(message.clone());
            }
        }
        self.road_orphans = orphans;

        for entry in present {
            let mut roads = roads_by_terrain.remove(&entry.uuid).unwrap_or_default();
            roads.sort_by_key(|road| road.uuid);
            let roads_signature = roads_signature(&roads);
            let placement_error = if !entry.finite {
                Some("non-finite world transform.".to_string())
            } else {
                entry.placement_error.clone()
            };
            if let Some(error) = placement_error {
                let message = format!(
                    "Terrain '{}' ({}): invalid world transform: {}",
                    entry.name,
                    entry.component.asset.as_str(),
                    error
                );
                self.failures.insert(
                    entry.uuid,
                    TerrainNodeFailure {
                        uuid: entry.uuid,
                        name: entry.name,
                        component: entry.component,
                        matrix: entry.matrix,
                        origin: entry.placement.origin,
                        message: message.clone(),
                    },
                );
                render_changed |= self.nodes.remove(&entry.uuid).is_some();
                messages.push(message);
                continue;
            }
            let unchanged = self.nodes.get(&entry.uuid).is_some_and(|node| {
                node.node_id == entry.node_id
                    && node.component == entry.component
                    && node.placement_close(entry.placement)
                    && node.roads_signature == roads_signature
            });
            if unchanged {
                if let Some(node) = self.nodes.get_mut(&entry.uuid) {
                    node.node_id = entry.node_id;
                    node.name = entry.name;
                }
                continue;
            }
            let already_failed = self.failures.get(&entry.uuid).is_some_and(|failure| {
                failure.component == entry.component && failure.matrix_close(entry.matrix)
            });
            render_changed |= self.nodes.remove(&entry.uuid).is_some();
            if already_failed {
                continue;
            }
            self.failures.remove(&entry.uuid);
            match RuntimeTerrainNode::load(
                entry.node_id,
                entry.uuid,
                entry.name.clone(),
                entry.component.clone(),
                entry.placement,
                roads,
                roads_signature,
                project_root,
            ) {
                Ok((mut node, mut loaded_messages)) => {
                    if spawn {
                        loaded_messages.extend(node.build_spawn_critical(focus));
                    }
                    node.sync_stats();
                    self.nodes.insert(entry.uuid, node);
                    render_changed = true;
                    messages.extend(loaded_messages);
                }
                Err(error) => {
                    let message = format!(
                        "Terrain '{}' ({}): {}",
                        entry.name,
                        entry.component.asset.as_str(),
                        error
                    );
                    self.failures.insert(
                        entry.uuid,
                        TerrainNodeFailure {
                            uuid: entry.uuid,
                            name: entry.name,
                            component: entry.component,
                            matrix: entry.matrix,
                            origin: entry.placement.origin,
                            message: message.clone(),
                        },
                    );
                    messages.push(message);
                }
            }
        }
        if render_changed {
            self.render_revision = self.render_revision.wrapping_add(1);
        }
        messages
    }
}

/// Preferred streaming/collision focus: the first character, then the active
/// camera, then the first terrain node, then the world origin.
pub fn focus_from_scene(scene: &SceneGraph, active_camera: Option<Uuid>) -> Vec3 {
    let character = scene.iter().find_map(|(id, node)| {
        (scene.is_valid_node(id) && node.character_controller.is_some() && node.rigid_body.enabled)
            .then(|| scene.world_matrix(id).transform_point3(Vec3::ZERO))
    });
    if let Some(position) = character.filter(|position| position.is_finite()) {
        return position;
    }
    let camera = active_camera.and_then(|uuid| {
        scene.iter().find_map(|(id, node)| {
            (scene.is_valid_node(id) && node.uuid == uuid)
                .then(|| scene.world_matrix(id).transform_point3(Vec3::ZERO))
        })
    });
    if let Some(position) = camera.filter(|position| position.is_finite()) {
        return position;
    }
    let terrain = scene.iter().find_map(|(id, node)| {
        (scene.is_valid_node(id) && node.terrain.is_some())
            .then(|| scene.world_matrix(id).transform_point3(Vec3::ZERO))
    });
    terrain
        .filter(|position| position.is_finite())
        .unwrap_or(Vec3::ZERO)
}

/// Read-only terrain state snapshot for hosts and tests.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainSetSnapshot {
    pub revision: u64,
    pub update: u64,
    pub nodes: Vec<TerrainNodeSnapshot>,
    pub failures: Vec<TerrainNodeFailureSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TerrainNodeSnapshot {
    pub uuid: Uuid,
    pub name: String,
    pub asset: String,
    pub collision: bool,
    /// True for Endless worlds streaming signed chunks without a finite grid.
    pub endless: bool,
    pub origin: [f32; 2],
    pub chunks_per_side: u32,
    pub max_lod: u8,
    pub critical_pages: usize,
    pub resident_pages: usize,
    pub layer_pages: usize,
    pub in_flight: usize,
    pub builds_last_update: usize,
    pub spawn_critical_builds: usize,
    pub render_chunks: Vec<TerrainChunkSnapshot>,
    pub bytes: usize,
    pub page_bytes: usize,
    pub disk_hits: u64,
    pub disk_misses: u64,
    pub worker_queue: usize,
    pub workers: usize,
    pub roads: usize,
    pub last_error: Option<String>,
    pub stats: TerrainStreamerStats,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TerrainChunkSnapshot {
    pub chunk: ChunkCoord,
    pub lod: u8,
    pub bounds: raf_core::terrain::TerrainBounds,
    pub has_layers: bool,
}

/// Read-only render view of one terrain node.
///
/// Height pages are in terrain-local coordinates. `transform` is the full node
/// world matrix (Y translation, yaw rotation and uniform XZ scale included).
/// Layer-weight pages are exposed next to the height pages for future terrain
/// layer textures; the runtime does not create renderer resources.
#[derive(Debug, Clone)]
pub struct TerrainRenderNode<'a> {
    pub uuid: Uuid,
    pub node_id: SceneNodeId,
    /// Project-relative terrain document.
    pub file: &'a str,
    /// Terrain-local road centerlines, baked once per node load.
    roads: &'a [TerrainRenderRoad],
    /// Page-space XZ origin. Pages are terrain-local, so this is `[0, 0]`;
    /// hosts that subtract `origin` from page coordinates (the renderer mesh
    /// builder does) therefore keep local vertices.
    pub origin: [f32; 2],
    /// Terrain node world XZ origin, exposed for host diagnostics.
    pub world_origin: [f32; 2],
    /// Placement transform applied to local chunk meshes.
    pub transform: Mat4,
    /// Chunk edge in terrain-local meters.
    pub chunk_size_m: f32,
    pub resolution_m: f32,
    pub max_lod: u8,
    pub layers: &'a [TerrainLayerDef],
    critical: &'a BTreeMap<ChunkCoord, Arc<RuntimeTerrainPage>>,
    render: &'a BTreeMap<ChunkCoord, Arc<RuntimeTerrainPage>>,
}

impl<'a> TerrainRenderNode<'a> {
    /// Resident render height pages, ordered by chunk coordinate. Render pages
    /// shadow critical pages for the same chunk.
    pub fn pages(&self) -> impl Iterator<Item = &'a TerrainHeightPage> + '_ {
        let critical = self.critical;
        let render = self.render;
        critical
            .values()
            .filter(move |page| !render.contains_key(&page.height.chunk))
            .map(|page| page.height.as_ref())
            .chain(self.render.values().map(|page| page.height.as_ref()))
    }

    /// Resident layer-weight pages aligned with [`Self::pages`].
    pub fn layer_pages(&self) -> impl Iterator<Item = &'a TerrainLayerPage> + '_ {
        let critical = self.critical;
        let render = self.render;
        critical
            .values()
            .filter(move |page| !render.contains_key(&page.height.chunk))
            .filter_map(|page| page.layers.as_deref())
            .chain(
                self.render
                    .values()
                    .filter_map(|page| page.layers.as_deref()),
            )
    }

    /// Terrain-local baked road centerlines. The renderer builds ribbons from
    /// the arc-length tables; heights already include the runtime carve.
    pub fn roads(&self) -> &'a [TerrainRenderRoad] {
        self.roads
    }

    pub fn page(&self, chunk: ChunkCoord) -> Option<&'a TerrainHeightPage> {
        self.render
            .get(&chunk)
            .or_else(|| self.critical.get(&chunk))
            .map(|page| page.height.as_ref())
    }

    pub fn layer_page(&self, chunk: ChunkCoord) -> Option<&'a TerrainLayerPage> {
        self.render
            .get(&chunk)
            .or_else(|| self.critical.get(&chunk))
            .and_then(|page| page.layers.as_deref())
    }

    pub fn page_count(&self) -> usize {
        self.render.len()
            + self
                .critical
                .keys()
                .filter(|chunk| !self.render.contains_key(chunk))
                .count()
    }

    pub fn layer_page_count(&self) -> usize {
        let critical = self.critical;
        let render = self.render;
        critical
            .values()
            .filter(move |page| !render.contains_key(&page.height.chunk))
            .filter(|page| page.layers.is_some())
            .count()
            + self
                .render
                .values()
                .filter(|page| page.layers.is_some())
                .count()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TerrainNodeFailureSnapshot {
    pub uuid: Uuid,
    pub name: String,
    pub asset: String,
    pub origin: [f32; 2],
    pub message: String,
}

struct TerrainNodeFailure {
    uuid: Uuid,
    name: String,
    component: TerrainComponent,
    matrix: Mat4,
    origin: [f32; 2],
    message: String,
}

impl TerrainNodeFailure {
    fn matrix_close(&self, matrix: Mat4) -> bool {
        let a = self.matrix.to_cols_array();
        let b = matrix.to_cols_array();
        a.iter()
            .zip(b.iter())
            .all(|(a, b)| a.to_bits() == b.to_bits() || (a - b).abs() <= 1.0e-4)
    }

    fn snapshot(&self) -> TerrainNodeFailureSnapshot {
        TerrainNodeFailureSnapshot {
            uuid: self.uuid,
            name: self.name.clone(),
            asset: self.component.asset.path.clone(),
            origin: self.origin,
            message: self.message.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TerrainPlacement {
    world: Mat4,
    inverse: Mat4,
    origin: [f32; 2],
    scale_xz: f32,
}

impl TerrainPlacement {
    fn fallback(origin: [f32; 2]) -> Self {
        let origin = if origin[0].is_finite() && origin[1].is_finite() {
            origin
        } else {
            [0.0, 0.0]
        };
        let world = Mat4::from_translation(Vec3::new(origin[0], 0.0, origin[1]));
        Self {
            world,
            inverse: world.inverse(),
            origin,
            scale_xz: 1.0,
        }
    }

    /// Decompose a node world matrix. Terrain supports yaw rotation, a world Y
    /// translation, and a uniform positive scale. Non-uniform scale and
    /// pitch/roll are rejected explicitly instead of being silently ignored;
    /// vertical shaping belongs to `TerrainComponent::height_exaggeration`.
    fn from_matrix(world: Mat4) -> Result<Self, String> {
        if !world.is_finite() {
            return Err("world transform is not finite.".to_string());
        }
        let x_axis = world.x_axis.truncate();
        let y_axis = world.y_axis.truncate();
        let z_axis = world.z_axis.truncate();
        let scale_x = x_axis.length();
        let scale_y = y_axis.length();
        let scale_z = z_axis.length();
        if !scale_x.is_finite()
            || !scale_y.is_finite()
            || !scale_z.is_finite()
            || scale_x <= 1.0e-5
            || scale_y <= 1.0e-5
            || scale_z <= 1.0e-5
        {
            return Err("world transform has a degenerate scale.".to_string());
        }
        let tolerance = 1.0e-3 * scale_x.max(scale_z).max(scale_y);
        if (scale_x - scale_z).abs() > tolerance {
            return Err(format!(
                "non-uniform XZ scale ({scale_x:.4}, {scale_z:.4}) is not supported; terrain requires uniform XZ scale."
            ));
        }
        if (scale_y - scale_x).abs() > tolerance {
            return Err(format!(
                "non-uniform Y scale ({scale_y:.4} vs {scale_x:.4}) is not supported; use TerrainComponent::height_exaggeration for vertical shaping."
            ));
        }
        let nx = x_axis / scale_x;
        let ny = y_axis / scale_y;
        let nz = z_axis / scale_z;
        let yaw_only = nx.y.abs() <= 1.0e-3
            && nz.y.abs() <= 1.0e-3
            && ny.x.abs() <= 1.0e-3
            && ny.z.abs() <= 1.0e-3
            && ny.y >= 0.999;
        if !yaw_only {
            return Err(
                "terrain rotation must be yaw-only; pitch, roll and shear are not supported."
                    .to_string(),
            );
        }
        if ny.dot(-nx.cross(nz)) < 0.999 {
            return Err("terrain world transform is mirrored or has negative scale.".to_string());
        }
        let inverse = world.inverse();
        if !inverse.is_finite() {
            return Err("world transform is not invertible.".to_string());
        }
        let translation = world.w_axis.truncate();
        Ok(Self {
            world,
            inverse,
            origin: [translation.x, translation.z],
            scale_xz: scale_x,
        })
    }

    fn world_chunk_size(&self, local_chunk_size_m: f32) -> f32 {
        (local_chunk_size_m * self.scale_xz).max(1.0e-3)
    }

    fn world_to_local(&self, point: Vec3) -> Vec3 {
        self.inverse.transform_point3(point)
    }

    fn local_to_world(&self, point: Vec3) -> Vec3 {
        self.world.transform_point3(point)
    }

    fn normal_to_world(&self, normal: Vec3) -> Vec3 {
        self.inverse
            .transpose()
            .transform_vector3(normal)
            .try_normalize()
            .unwrap_or(Vec3::Y)
    }

    fn normal_to_local(&self, normal: Vec3) -> Vec3 {
        self.world
            .inverse()
            .transpose()
            .transform_vector3(normal)
            .try_normalize()
            .unwrap_or(Vec3::Y)
    }

    fn matrix_close(&self, other: Self) -> bool {
        let a = self.world.to_cols_array();
        let b = other.world.to_cols_array();
        a.iter().zip(b.iter()).all(|(a, b)| (a - b).abs() <= 1.0e-3)
    }
}

struct RuntimeTerrainNode {
    node_id: SceneNodeId,
    uuid: Uuid,
    name: String,
    component: TerrainComponent,
    placement: TerrainPlacement,
    local_chunk_size_m: f32,
    world_chunk_size_m: f32,
    resolution_m: f32,
    chunks_per_side: u32,
    /// Endless worlds stream signed chunk coordinates without a finite grid
    /// or authored canvas mask.
    endless: bool,
    max_lod: u8,
    collision: bool,
    layers: Vec<TerrainLayerDef>,
    auto_rules: Vec<TerrainAutoRule>,
    /// Rendering/collision canvas mask. Authored regions cover only chunks
    /// that already own a page record; `None` streams the whole grid.
    canvas_chunks: Option<BTreeSet<ChunkCoord>>,
    /// Flat LOD0 pages used when an authored canvas chunk has no resident
    /// page yet. Collision must match the visible flat canvas.
    flat_collision: BTreeMap<ChunkCoord, Arc<TerrainHeightPage>>,
    /// Per-region canvas footprints for authored region worlds. Lets the live
    /// preview expand the canvas when the first interactive page is created in
    /// an empty region before a manifest reload reaches the preview.
    region_canvas_chunks: Vec<(Uuid, BTreeSet<ChunkCoord>)>,
    /// Regions whose canvas footprint is currently enabled.
    active_canvas_regions: BTreeSet<Uuid>,
    loader: Arc<RuntimeTerrainPageLoader>,
    streamer: TerrainStreamer<RuntimeTerrainSource>,
    critical: BTreeMap<ChunkCoord, Arc<RuntimeTerrainPage>>,
    render: BTreeMap<ChunkCoord, Arc<RuntimeTerrainPage>>,
    pending_critical: BTreeSet<TerrainPageKey>,
    focus_chunk: Option<ChunkCoord>,
    spawn_critical_builds: usize,
    pending_reported: Option<ChunkCoord>,
    last_error: Option<String>,
    roads_signature: u64,
    road_count: usize,
    /// Terrain-local baked road centerlines exposed to the renderer.
    render_roads: Vec<TerrainRenderRoad>,
    stats: TerrainStreamerStats,
}

impl RuntimeTerrainNode {
    /// Adds only the touched chunks to the authored canvas. Returns true when
    /// the streamer mask changed.
    fn activate_canvas_for_chunks(&mut self, chunks: &[ChunkCoord]) -> bool {
        if !self.loader.flat_missing_pages || self.region_canvas_chunks.is_empty() {
            return false;
        }
        let mut activated = false;
        for chunk in chunks {
            let Some(uuid) = self.region_canvas_chunks.iter().find_map(|(uuid, region_chunks)| {
                region_chunks.contains(chunk).then_some(*uuid)
            }) else {
                continue;
            };
            self.active_canvas_regions.insert(uuid);
            if let Some(canvas) = self.canvas_chunks.as_mut() {
                if canvas.insert(*chunk) {
                    activated = true;
                }
            }
            self.ensure_flat_collision_page(*chunk);
        }
        if activated {
            if let Some(canvas) = self.canvas_chunks.clone() {
                self.streamer.set_authored_chunks(Some(canvas));
            }
        }
        activated
    }

    fn ensure_flat_collision_page(&mut self, chunk: ChunkCoord) {
        if !self.collision {
            return;
        }
        let Some(canvas) = self.canvas_chunks.as_ref() else {
            return;
        };
        if !canvas.contains(&chunk) || self.flat_collision.contains_key(&chunk) {
            return;
        }
        let key = TerrainPageKey::new(chunk, 0);
        if let Ok(page) = self.loader.build_height_page(key) {
            self.flat_collision.insert(chunk, Arc::new(page));
        }
    }

    fn seed_flat_collision(&mut self) {
        let Some(canvas) = self.canvas_chunks.clone() else {
            return;
        };
        for chunk in canvas {
            self.ensure_flat_collision_page(chunk);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn load(
        node_id: SceneNodeId,
        uuid: Uuid,
        name: String,
        component: TerrainComponent,
        placement: TerrainPlacement,
        roads: Vec<RoadPresent>,
        roads_signature: u64,
        project_root: &Path,
    ) -> Result<(Self, Vec<String>), String> {
        component.validate()?;
        let manifest_path =
            raf_assets::asset_paths::resolve_under_project(project_root, component.asset.as_str())?;
        let manifest = TerrainManifest::load(&manifest_path).map_err(|error| error.to_string())?;
        let chunks_per_side = manifest.chunks_per_side();
        if chunks_per_side == 0 {
            return Err("terrain manifest has no chunks per side".to_string());
        }
        let cells = chunk_cells(manifest.chunk_size_m, manifest.height_resolution_m)
            .ok_or_else(|| "terrain sampling does not fill a full chunk".to_string())?;
        let max_lod = max_lod_for_cells(cells).min(TERRAIN_MAX_LOD);
        let endless = manifest.is_endless();
        let effective_seed = component.effective_seed(manifest.seed);
        let generator = TerrainGenerator::new(
            effective_seed,
            manifest.generator,
            manifest.base_height_m,
            manifest.height_scale_m,
        )?;
        // Region generators are matched by the same overlap/order rule as
        // `TerrainManifest::region_for_chunk`: smallest bounds area first, then
        // authoring ordinal and UUID. Runtime applies region seeds and generator
        // overrides; region layer stacks stay authored data because the
        // renderer binds one node-wide layer stack per terrain node.
        let mut ordered_regions = manifest.regions.iter().collect::<Vec<_>>();
        ordered_regions.sort_by(|left, right| {
            left.bounds
                .area()
                .partial_cmp(&right.bounds.area())
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| left.ordinal.cmp(&right.ordinal))
                .then_with(|| left.uuid.cmp(&right.uuid))
        });
        let regions = ordered_regions
            .into_iter()
            .map(|region| RuntimeRegionGenerator {
                bounds: region.bounds,
                effective_seed: region.effective_seed(manifest.seed),
                params: region.generator,
                custom_seed: region.seed != 0,
            })
            .collect::<Vec<_>>();
        let (roads, render_roads, messages) = build_road_network(&name, placement, &roads)?;
        let road_count = roads.paths().len();
        // Disk pages are authored from the manifest alone. Instance seeds and
        // height exaggeration change the generated surface, so those instances
        // must generate. Roads do not: an authored page is loaded unchanged
        // and the road cut is applied to the loaded copy by the loader.
        let use_disk = component.seed == 0 && (component.height_exaggeration - 1.0).abs() <= 1.0e-6;
        // Authored regions render a flat base canvas. A missing page must
        // resolve to that canvas instead of generating procedural mountains the
        // author never painted, even on an instance that overrides seed or
        // exaggeration. Endless only removes the finite edge; generation stays
        // behind legacy worlds and an explicit procedural surface.
        let generates_surface = manifest.is_legacy_world() || manifest.procedural_surface;
        let flat_missing_pages = !generates_surface;
        let disk = Arc::new(TerrainPageDisk::from_manifest(
            &manifest_path,
            TerrainDiskConfig::default(),
        ));
        let loader = Arc::new(RuntimeTerrainPageLoader {
            generator,
            chunk_size_m: manifest.chunk_size_m,
            resolution_m: manifest.height_resolution_m,
            halo: TERRAIN_PAGE_HALO,
            exaggeration: component.height_exaggeration,
            base_height_m: manifest.base_height_m,
            height_scale_m: manifest.height_scale_m,
            chunks_per_side: chunks_per_side as i32,
            endless,
            regions,
            max_lod,
            layers: manifest.layers.clone(),
            auto_rules: manifest.auto_rules.clone(),
            road_bounds: roads.bounds(),
            roads,
            disk: Arc::clone(&disk),
            use_disk,
            flat_missing_pages,
        });
        let source = RuntimeTerrainSource::worker(
            Arc::clone(&loader),
            TERRAIN_PAGE_WORKERS,
            TERRAIN_MAX_IN_FLIGHT_PAGES,
        );
        let world_chunk_size = placement.world_chunk_size(manifest.chunk_size_m);
        // Streamer config accepts up to 512 ring chunks, so large view
        // distances (e.g. 8192 m with 64 m chunks => radius 128) are not
        // silently truncated.
        let max_ring_radius =
            ((component.view_distance_m / world_chunk_size).ceil() as u32).clamp(1, 512);
        let config = TerrainStreamerConfig {
            view_distance_m: component.view_distance_m,
            lod_bias: component.lod_bias,
            max_loads_per_update: TERRAIN_MAX_PAGE_BUILDS_PER_UPDATE,
            max_unloads_per_update: 2,
            max_in_flight: TERRAIN_MAX_IN_FLIGHT_PAGES,
            max_ring_radius,
            ..TerrainStreamerConfig::default()
        };
        // Empty authored regions render and collide as nothing. A region
        // contributes only the chunks that already own a page record, so a
        // few authored pages never light the whole region footprint. Missing
        // files inside those authored chunks resolve to the flat canvas.
        let (canvas_chunks, active_canvas_regions, region_canvas_chunks) =
            if generates_surface {
                (None, BTreeSet::new(), Vec::new())
            } else {
                let active = manifest
                    .regions
                    .iter()
                    .filter(|region| region.visible && !region.pages.is_empty())
                    .map(|region| region.uuid)
                    .collect::<BTreeSet<_>>();
                let region_canvas = manifest
                    .regions
                    .iter()
                    .filter(|region| region.visible)
                    .map(|region| (region.uuid, manifest.region_canvas_chunks(region)))
                    .filter(|(_, chunks)| !chunks.is_empty())
                    .collect::<Vec<_>>();
                (Some(manifest.canvas_chunks()), active, region_canvas)
            };
        let mut streamer = TerrainStreamer::new(source, config, world_chunk_size)?;
        if endless {
            streamer.set_chunk_bounds(None);
            streamer.set_authored_chunks(if generates_surface {
                None
            } else {
                canvas_chunks.clone()
            });
        } else {
            streamer.set_chunk_bounds(Some(ChunkBounds::square(chunks_per_side)));
            streamer.set_authored_chunks(canvas_chunks.clone());
        }
        streamer.set_origin(placement.origin);
        let mut node = Self {
            node_id,
            uuid,
            name,
            component: component.clone(),
            placement,
            local_chunk_size_m: manifest.chunk_size_m,
            world_chunk_size_m: world_chunk_size,
            resolution_m: manifest.height_resolution_m,
            chunks_per_side,
            endless,
            max_lod,
            collision: manifest.collision && component.collision,
            layers: manifest.layers.clone(),
            auto_rules: manifest.auto_rules.clone(),
            canvas_chunks,
            region_canvas_chunks,
            active_canvas_regions,
            flat_collision: BTreeMap::new(),
            loader,
            streamer,
            critical: BTreeMap::new(),
            render: BTreeMap::new(),
            pending_critical: BTreeSet::new(),
            focus_chunk: None,
            spawn_critical_builds: 0,
            pending_reported: None,
            last_error: None,
            roads_signature,
            road_count,
            render_roads,
            stats: TerrainStreamerStats::default(),
        };
        node.seed_flat_collision();
        Ok((node, messages))
    }

    fn placement_close(&self, placement: TerrainPlacement) -> bool {
        self.placement.matrix_close(placement)
    }

    fn build_spawn_critical(&mut self, focus: Vec3) -> Vec<String> {
        let mut messages = Vec::new();
        if !self.collision {
            return messages;
        }
        let (desired, desired_count) = self.critical_chunks(focus);
        let mut built = 0usize;
        for chunk in &desired[..desired_count] {
            if built >= TERRAIN_CRITICAL_SPAWN_BUILD_LIMIT {
                break;
            }
            if self.critical.contains_key(chunk) {
                continue;
            }
            let key = TerrainPageKey::new(*chunk, 0);
            match self.loader.load(key) {
                Ok(page) => {
                    self.critical.insert(*chunk, Arc::new(page));
                    built += 1;
                }
                Err(error) => {
                    self.last_error = Some(error.clone());
                    messages.push(format!(
                        "Terrain '{}': critical page ({}, {}) failed: {}",
                        self.name, chunk.x, chunk.z, error
                    ));
                }
            }
        }
        self.spawn_critical_builds = built;
        self.focus_chunk = self
            .focus_chunk_for(focus)
            .filter(|chunk| self.contains(*chunk));
        if built < desired_count {
            let message = format!(
                "Terrain '{}': generated {} of {} critical LOD0 pages at spawn; the rest will stream over the next ticks.",
                self.name,
                built,
                desired_count
            );
            self.pending_reported = self.focus_chunk;
            messages.push(message);
        }
        messages
    }

    fn refresh_critical(&mut self, focus: Vec3) -> Vec<String> {
        let mut messages = Vec::new();
        if !self.collision {
            self.critical.clear();
            self.pending_critical.clear();
            return messages;
        }
        let Some(center) = self
            .focus_chunk_for(focus)
            .filter(|chunk| self.contains(*chunk))
        else {
            self.critical.clear();
            self.pending_critical.clear();
            self.focus_chunk = None;
            return messages;
        };
        let keep_radius = TERRAIN_CRITICAL_RADIUS_CHUNKS + 1;
        self.critical
            .retain(|chunk, _| chebyshev(*chunk, center) <= keep_radius);
        self.pending_critical
            .retain(|key| chebyshev(key.chunk, center) <= keep_radius);
        let focus_changed = self.focus_chunk != Some(center);
        self.focus_chunk = Some(center);
        let (desired, desired_count) = self.critical_chunks(focus);
        let mut missing = 0usize;
        for chunk in desired[..desired_count].iter().copied() {
            if self.critical.contains_key(&chunk) {
                continue;
            }
            // A streamer LOD0 page already covers this critical chunk; reuse
            // the same Arc so collision and rendering share one page cache.
            if let Some(page) = self.render.get(&chunk).filter(|page| page.height.lod == 0) {
                self.critical.insert(chunk, Arc::clone(page));
                continue;
            }
            let key = TerrainPageKey::new(chunk, 0);
            if self.pending_critical.contains(&key) {
                missing += 1;
                continue;
            }
            let source = self.streamer.source_mut();
            if source.is_queued(key) {
                self.pending_critical.insert(key);
                missing += 1;
                continue;
            }
            if source.remaining() == 0 {
                missing += 1;
                continue;
            }
            if source.try_request(key) {
                self.pending_critical.insert(key);
            } else {
                missing += 1;
            }
        }
        if focus_changed && missing > 0 && self.pending_reported != Some(center) {
            self.pending_reported = Some(center);
            messages.push(format!(
                "Terrain '{}': {missing} critical LOD0 pages are still pending around chunk ({}, {}).",
                self.name, center.x, center.z
            ));
        }
        messages
    }

    fn focus_chunk_for(&self, focus: Vec3) -> Option<ChunkCoord> {
        focus.x.is_finite().then(|| {
            ChunkCoord::from_world(
                focus.x,
                focus.z,
                self.world_chunk_size_m,
                self.placement.origin,
            )
        })
    }

    fn critical_chunks(&self, focus: Vec3) -> ([ChunkCoord; TERRAIN_CRITICAL_PAGE_SLOTS], usize) {
        let Some(center) = self.focus_chunk_for(focus) else {
            return ([ChunkCoord::new(0, 0); TERRAIN_CRITICAL_PAGE_SLOTS], 0);
        };
        let radius = TERRAIN_CRITICAL_RADIUS_CHUNKS;
        let mut chunks = [ChunkCoord::new(0, 0); TERRAIN_CRITICAL_PAGE_SLOTS];
        let mut count = 0usize;
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let chunk = ChunkCoord::new(center.x + dx, center.z + dz);
                if self.contains(chunk) && count < chunks.len() {
                    chunks[count] = chunk;
                    count += 1;
                }
            }
        }
        chunks[..count].sort_by_key(|chunk| (chebyshev(*chunk, center), chunk.z, chunk.x));
        (chunks, count)
    }

    fn contains(&self, chunk: ChunkCoord) -> bool {
        let inside = if self.endless {
            chunk.x.unsigned_abs() <= TERRAIN_ENDLESS_MAX_CHUNK_COORD as u32
                && chunk.z.unsigned_abs() <= TERRAIN_ENDLESS_MAX_CHUNK_COORD as u32
        } else {
            chunk.x >= 0
                && chunk.z >= 0
                && chunk.x < self.chunks_per_side as i32
                && chunk.z < self.chunks_per_side as i32
        };
        inside
            && self
                .canvas_chunks
                .as_ref()
                .map_or(true, |canvas| canvas.contains(&chunk))
    }

    fn apply_stream_events(
        &mut self,
        events: Vec<TerrainStreamEvent<RuntimeTerrainPage>>,
        messages: &mut Vec<String>,
    ) -> bool {
        let mut render_changed = false;
        for event in events {
            match event {
                TerrainStreamEvent::Loaded { key, page }
                | TerrainStreamEvent::Upgraded { key, page, .. } => {
                    let mut page = Arc::new(page);
                    let pending = self.pending_critical.remove(&key);
                    let critical =
                        pending || (key.lod == 0 && self.critical.contains_key(&key.chunk));
                    if key.lod == 0 {
                        if let Some(existing) = self.critical.get(&key.chunk) {
                            if existing.height == page.height && existing.layers == page.layers {
                                page = Arc::clone(existing);
                            }
                        }
                    }
                    if critical {
                        self.critical.insert(key.chunk, Arc::clone(&page));
                    }
                    self.render.insert(key.chunk, page);
                    self.pending_reported = None;
                    render_changed = true;
                }
                TerrainStreamEvent::Unloaded { key } => {
                    let removed = self
                        .render
                        .get(&key.chunk)
                        .filter(|page| page.height.lod == key.lod)
                        .cloned();
                    if let Some(page) = removed {
                        self.render.remove(&key.chunk);
                        let still_visible = self
                            .critical
                            .get(&key.chunk)
                            .is_some_and(|critical| Arc::ptr_eq(critical, &page));
                        render_changed |= !still_visible;
                    }
                }
                TerrainStreamEvent::Failed { key, message } => {
                    self.pending_critical.remove(&key);
                    let message = format!(
                        "Terrain '{}': page ({}, {}) lod {} failed: {}",
                        self.name, key.chunk.x, key.chunk.z, key.lod, message
                    );
                    if self.last_error.as_deref() != Some(message.as_str()) {
                        self.last_error = Some(message.clone());
                        messages.push(message);
                    }
                }
                TerrainStreamEvent::Discarded { key } => {
                    self.pending_critical.remove(&key);
                }
            }
        }
        render_changed
    }

    fn page_bytes(&self) -> usize {
        let mut bytes: usize = self.render.values().map(|page| page.resident_bytes()).sum();
        for (chunk, page) in &self.critical {
            let shared = self
                .render
                .get(chunk)
                .is_some_and(|render| Arc::ptr_eq(render, page));
            if !shared {
                bytes = bytes.saturating_add(page.resident_bytes());
            }
        }
        bytes
    }

    fn layer_page_count(&self) -> usize {
        let render: usize = self
            .render
            .values()
            .filter(|page| page.layers.is_some())
            .count();
        let critical = self
            .critical
            .iter()
            .filter(|(chunk, page)| !self.render.contains_key(chunk) && page.layers.is_some())
            .count();
        render + critical
    }

    fn sync_stats(&mut self) {
        let disk = self.loader.disk_stats();
        self.stats = self.streamer.stats().clone();
        self.stats.disk_hits = disk.hits;
        self.stats.disk_misses = disk.misses;
        self.stats.worker_queue = self.streamer.source().queue_len();
        self.stats.page_bytes = self.page_bytes();
    }

    fn snapshot(&self) -> TerrainNodeSnapshot {
        let disk = self.loader.disk_stats();
        let mut render_chunks = Vec::with_capacity(self.render.len() + self.critical.len());
        for page in self.render.values() {
            render_chunks.push(TerrainChunkSnapshot {
                chunk: page.height.chunk,
                lod: page.height.lod,
                bounds: page.height.bounds,
                has_layers: page.layers.is_some(),
            });
        }
        for (chunk, page) in &self.critical {
            if self.render.contains_key(chunk) {
                continue;
            }
            render_chunks.push(TerrainChunkSnapshot {
                chunk: page.height.chunk,
                lod: page.height.lod,
                bounds: page.height.bounds,
                has_layers: page.layers.is_some(),
            });
        }
        render_chunks.sort_by_key(|chunk| (chunk.chunk.z, chunk.chunk.x, chunk.lod));
        let page_bytes = self.page_bytes();
        TerrainNodeSnapshot {
            uuid: self.uuid,
            name: self.name.clone(),
            asset: self.component.asset.path.clone(),
            collision: self.collision,
            endless: self.endless,
            origin: self.placement.origin,
            chunks_per_side: self.chunks_per_side,
            max_lod: self.max_lod,
            critical_pages: self.critical.len(),
            resident_pages: self.render.len()
                + self
                    .critical
                    .keys()
                    .filter(|chunk| !self.render.contains_key(chunk))
                    .count(),
            layer_pages: self.layer_page_count(),
            in_flight: self.streamer.stats().in_flight,
            builds_last_update: self.streamer.source().built_last_update(),
            spawn_critical_builds: self.spawn_critical_builds,
            render_chunks,
            bytes: page_bytes,
            page_bytes,
            disk_hits: disk.hits,
            disk_misses: disk.misses,
            worker_queue: self.streamer.source().queue_len(),
            workers: self.streamer.source().worker_count(),
            roads: self.road_count,
            last_error: self.last_error.clone(),
            stats: self.stats.clone(),
        }
    }

    fn render_view(&self) -> TerrainRenderNode<'_> {
        TerrainRenderNode {
            uuid: self.uuid,
            node_id: self.node_id,
            file: self.component.asset.as_str(),
            roads: &self.render_roads,
            origin: [0.0, 0.0],
            world_origin: self.placement.origin,
            transform: self.placement.world,
            chunk_size_m: self.local_chunk_size_m,
            resolution_m: self.resolution_m,
            max_lod: self.max_lod,
            layers: &self.layers,
            critical: &self.critical,
            render: &self.render,
        }
    }

    /// True when the critical LOD0 ring is populated.
    ///
    /// The ring is the warm, focus-local page set the brush cursor already
    /// trusts. A miss is only treated as authoritative while it is populated;
    /// a cold node keeps the disk-backed query as the fallback.
    fn has_collision_pages(&self) -> bool {
        !self.critical.is_empty() || !self.flat_collision.is_empty()
    }

    fn collision_page(&self, chunk: ChunkCoord) -> Option<&TerrainHeightPage> {
        if !self.collision {
            return None;
        }
        self.critical
            .get(&chunk)
            .map(|page| page.height.as_ref())
            .or_else(|| {
                self.render
                    .get(&chunk)
                    .filter(|page| page.height.lod == 0)
                    .map(|page| page.height.as_ref())
            })
            .or_else(|| {
                let canvas = self
                    .canvas_chunks
                    .as_ref()
                    .is_some_and(|chunks| chunks.contains(&chunk));
                canvas
                    .then(|| self.flat_collision.get(&chunk).map(|page| page.as_ref()))
                    .flatten()
            })
    }

    fn sample_world(&self, world_x: f32, world_z: f32) -> Option<TerrainSample> {
        if !world_x.is_finite() || !world_z.is_finite() {
            return None;
        }
        let local = self
            .placement
            .world_to_local(Vec3::new(world_x, 0.0, world_z));
        let chunk = ChunkCoord::from_world(local.x, local.z, self.local_chunk_size_m, [0.0, 0.0]);
        if !self.contains(chunk) {
            return None;
        }
        let page = self.collision_page(chunk)?;
        let surface = sample_page_surface(page, local.x, local.z);
        let local_point = Vec3::new(local.x, surface.height_m, local.z);
        let world_point = self.placement.local_to_world(local_point);
        let local_normal = Vec3::from_array(surface.normal);
        let world_normal = self.placement.normal_to_world(local_normal);
        let slope_degrees = world_normal.y.clamp(-1.0, 1.0).acos().to_degrees();
        let (layer_index, friction, restitution) =
            self.material_at(surface.height_m, surface.slope_degrees);
        Some(TerrainSample {
            height_m: world_point.y,
            normal: world_normal,
            slope_degrees,
            node: self.uuid,
            chunk,
            lod: page.lod,
            layer_index,
            layer_friction: friction,
            layer_restitution: restitution,
        })
    }

    fn material_at(&self, height_m: f32, slope_degrees: f32) -> (usize, f32, f32) {
        if self.layers.is_empty() {
            return (0, TERRAIN_DEFAULT_FRICTION, 0.0);
        }
        let weights =
            evaluate_layer_weights(self.layers.len(), &self.auto_rules, height_m, slope_degrees);
        let mut best = 0usize;
        let mut friction = 0.0f32;
        for (index, weight) in weights.iter().enumerate() {
            if *weight > weights.get(best).copied().unwrap_or(0.0) {
                best = index;
            }
            if let Some(layer) = self.layers.get(index) {
                friction += *weight * layer.friction;
            }
        }
        (best, friction.clamp(0.0, 2.0), 0.0)
    }
}

fn chebyshev(a: ChunkCoord, b: ChunkCoord) -> i32 {
    (a.x - b.x).abs().max((a.z - b.z).abs())
}

/// Normalize a terrain reference for asset-scoped lookups. Fallback keeps the
/// trimmed string so unusual but valid references still match themselves.
fn normalize_asset_reference(reference: &str) -> Option<String> {
    let trimmed = reference.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(
        raf_assets::asset_paths::normalize_reference(trimmed)
            .unwrap_or_else(|_| trimmed.replace('\\', "/")),
    )
}

fn node_asset_matches(node: &RuntimeTerrainNode, reference: &str) -> bool {
    let raw = node.component.asset.as_str();
    raw == reference
        || normalize_asset_reference(raw).is_some_and(|normalized| normalized == reference)
}

fn terrain_ancestor(scene: &SceneGraph, start: SceneNodeId) -> Option<SceneNodeId> {
    let mut current = Some(start);
    let mut visited = 0usize;
    while let Some(id) = current {
        if visited > scene.len() {
            return None;
        }
        visited += 1;
        let node = scene.get(id)?;
        if node.terrain.is_some() {
            return Some(id);
        }
        current = node.parent;
    }
    None
}

#[derive(Clone)]
struct RoadPresent {
    uuid: Uuid,
    name: String,
    component: RoadComponent,
    world_matrix: Mat4,
    /// Scene-node color, used as the rendered ribbon surface color.
    surface_color: [u8; 4],
}

/// One terrain-local road centerline exposed to the renderer.
#[derive(Debug, Clone)]
pub struct TerrainRenderRoad {
    pub path: RoadPath,
    /// Scene-node color used as the paved ribbon surface color.
    pub surface_color: [u8; 4],
}

fn roads_signature(roads: &[RoadPresent]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut push = |value: u64| {
        hash ^= value;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for road in roads {
        push(road.uuid.as_u128() as u64);
        push((road.uuid.as_u128() >> 64) as u64);
        push(u64::from(road.component.enabled));
        push(road.component.spline.width_m.to_bits() as u64);
        push(road.component.spline.shoulder_m.to_bits() as u64);
        push(u64::from(road.component.spline.priority));
        push(road.component.spline.sample_step_m.to_bits() as u64);
        push(road.component.spline.carve_depth_m.to_bits() as u64);
        for point in &road.component.spline.points {
            push(point[0].to_bits() as u64);
            push(point[1].to_bits() as u64);
        }
        for value in road.world_matrix.to_cols_array() {
            push(value.to_bits() as u64);
        }
    }
    hash
}

fn build_road_network(
    terrain_name: &str,
    placement: TerrainPlacement,
    roads: &[RoadPresent],
) -> Result<(RoadNetwork, Vec<TerrainRenderRoad>, Vec<String>), String> {
    let mut network = RoadNetwork::new();
    let mut render_roads = Vec::new();
    let mut messages = Vec::new();
    for road in roads {
        if !road.component.enabled {
            continue;
        }
        if let Err(error) = road.component.validate() {
            messages.push(format!(
                "Terrain '{}': road '{}' is invalid: {}",
                terrain_name, road.name, error
            ));
            continue;
        }
        let relative = placement.inverse * road.world_matrix;
        if !relative.is_finite() {
            messages.push(format!(
                "Terrain '{}': road '{}' has a non-finite relative transform.",
                terrain_name, road.name
            ));
            continue;
        }
        let points: Vec<[f32; 2]> = road
            .component
            .spline
            .points
            .iter()
            .map(|point| {
                let world = relative.transform_point3(Vec3::new(point[0], 0.0, point[1]));
                [world.x, world.z]
            })
            .collect();
        if points
            .iter()
            .any(|point| !point[0].is_finite() || !point[1].is_finite())
        {
            messages.push(format!(
                "Terrain '{}': road '{}' maps to non-finite terrain-local points.",
                terrain_name, road.name
            ));
            continue;
        }
        let spline = RoadSpline {
            points,
            ..road.component.spline.clone()
        };
        match network.add(&spline) {
            Ok(()) => {
                if let Some(path) = network.paths().last() {
                    render_roads.push(TerrainRenderRoad {
                        path: path.clone(),
                        surface_color: road.surface_color,
                    });
                }
            }
            Err(error) => messages.push(format!(
                "Terrain '{}': road '{}' is invalid: {}",
                terrain_name, road.name, error
            )),
        }
    }
    Ok((network, render_roads, messages))
}

/// Compact per-region generator data for procedural runtime pages.
#[derive(Debug, Clone)]
struct RuntimeRegionGenerator {
    bounds: TerrainRegionBounds,
    effective_seed: u64,
    params: Option<TerrainGeneratorParams>,
    custom_seed: bool,
}

/// Disk-first page generator shared by critical builds and workers.
#[derive(Debug)]
struct RuntimeTerrainPageLoader {
    generator: TerrainGenerator,
    chunk_size_m: f32,
    resolution_m: f32,
    halo: usize,
    exaggeration: f32,
    base_height_m: f32,
    height_scale_m: f32,
    chunks_per_side: i32,
    endless: bool,
    regions: Vec<RuntimeRegionGenerator>,
    max_lod: u8,
    layers: Vec<TerrainLayerDef>,
    auto_rules: Vec<TerrainAutoRule>,
    roads: RoadNetwork,
    road_bounds: Option<[f32; 4]>,
    disk: Arc<TerrainPageDisk>,
    use_disk: bool,
    /// Authored regions treat missing pages as a flat base canvas instead of
    /// generating procedural terrain the author never painted.
    flat_missing_pages: bool,
}

impl RuntimeTerrainPageLoader {
    fn disk_stats(&self) -> TerrainDiskStats {
        self.disk.stats()
    }

    fn carve_height(&self, x: f32, z: f32, height: f32) -> f32 {
        let Some(bounds) = self.road_bounds else {
            return height;
        };
        if x < bounds[0] || z < bounds[1] || x > bounds[2] || z > bounds[3] {
            return height;
        }
        match self.roads.carve_at(x, z) {
            Some(carve) => height - carve.depth_m.clamp(0.0, 1024.0) * carve.weight,
            None => height,
        }
    }

    /// Applies the authored road cut to a page loaded from disk.
    ///
    /// Generated pages already pass through [`Self::carve_height`]. Authored
    /// pages were written before the road existed, so loading them unchanged
    /// would render and collide against the uncut surface. The carve is done
    /// on the page copy; the source page on disk is never rewritten.
    fn carve_loaded_page(&self, page: &TerrainHeightPage) -> TerrainHeightPage {
        if self.road_bounds.is_none() {
            return page.clone();
        }
        let samples = page.samples as usize;
        let halo = page.halo as usize;
        let grid = samples + halo * 2;
        if grid == 0 || page.heights.len() != grid.saturating_mul(grid) {
            return page.clone();
        }
        let mut heights = page.heights.clone();
        for iz in 0..grid {
            let z = page.origin_z + iz as f32 * page.step_m;
            for ix in 0..grid {
                let index = iz * grid + ix;
                let height = dequantize_height_m(
                    page.heights[index],
                    page.base_height_m,
                    page.height_scale_m,
                );
                let x = page.origin_x + ix as f32 * page.step_m;
                heights[index] = quantize_height_m(
                    self.carve_height(x, z, height),
                    page.base_height_m,
                    page.height_scale_m,
                );
            }
        }
        TerrainHeightPage {
            heights,
            ..page.clone()
        }
    }

    /// Region generator for a chunk, or `None` when no overlapping region
    /// overrides the world generator or seed.
    ///
    /// Selection mirrors `TerrainManifest::region_for_chunk`: regions are
    /// pre-sorted by bounds area, ordinal and UUID, and the first whose bounds
    /// overlap the chunk wins.
    fn region_generator_for_chunk(
        &self,
        chunk: ChunkCoord,
    ) -> Result<Option<TerrainGenerator>, String> {
        let min_x = chunk.x as f32 * self.chunk_size_m;
        let min_z = chunk.z as f32 * self.chunk_size_m;
        let chunk_bounds = TerrainRegionBounds::new(
            min_x,
            min_z,
            min_x + self.chunk_size_m,
            min_z + self.chunk_size_m,
        );
        let Some(region) = self.regions.iter().find(|region| {
            region
                .bounds
                .overlaps_area(&chunk_bounds, TERRAIN_REGION_BOUNDS_EPSILON)
        }) else {
            return Ok(None);
        };
        if !region.custom_seed && region.params.is_none() {
            return Ok(None);
        }
        let params = region.params.unwrap_or_else(|| *self.generator.params());
        TerrainGenerator::new(
            region.effective_seed,
            params,
            self.generator.base_height_m(),
            self.generator.height_scale_m(),
        )
        .map(Some)
    }

    fn build_height_page(&self, key: TerrainPageKey) -> Result<TerrainHeightPage, String> {
        let chunk = key.chunk;
        if key.lod > self.max_lod {
            return Err(format!(
                "lod {} exceeds the available maximum {}",
                key.lod, self.max_lod
            ));
        }
        if self.endless {
            if chunk.x.unsigned_abs() > TERRAIN_ENDLESS_MAX_CHUNK_COORD as u32
                || chunk.z.unsigned_abs() > TERRAIN_ENDLESS_MAX_CHUNK_COORD as u32
            {
                return Err(format!(
                    "chunk ({}, {}) exceeds the Endless streaming range ±{}",
                    chunk.x, chunk.z, TERRAIN_ENDLESS_MAX_CHUNK_COORD
                ));
            }
        } else if chunk.x < 0
            || chunk.z < 0
            || chunk.x >= self.chunks_per_side
            || chunk.z >= self.chunks_per_side
        {
            return Err(format!(
                "chunk ({}, {}) is outside the {}x{} terrain",
                chunk.x, chunk.z, self.chunks_per_side, self.chunks_per_side
            ));
        }
        if self.flat_missing_pages {
            let page = build_flat_height_page(
                chunk,
                key.lod,
                self.chunk_size_m,
                self.resolution_m,
                self.base_height_m,
                self.height_scale_m,
                self.halo,
            )
            .map_err(|error| error.to_string())?;
            return Ok(if self.road_bounds.is_some() {
                self.carve_loaded_page(&page)
            } else {
                page
            });
        }
        let cells = chunk_cells(self.chunk_size_m, self.resolution_m)
            .ok_or_else(|| "terrain sampling does not fill a full chunk".to_string())?;
        if cells % (1usize << key.lod) != 0 {
            return Err(format!("lod {} does not divide {cells} cells", key.lod));
        }
        let samples = (cells >> key.lod) + 1;
        let step = self.resolution_m * (1u32 << key.lod) as f32;
        let grid = samples + self.halo * 2;
        let origin_x = chunk.x as f32 * self.chunk_size_m - self.halo as f32 * step;
        let origin_z = chunk.z as f32 * self.chunk_size_m - self.halo as f32 * step;
        let region_generator = self.region_generator_for_chunk(chunk)?;
        let generator = region_generator.as_ref().unwrap_or(&self.generator);
        let field = generator
            .generate_grid(origin_x, origin_z, grid, step)
            .map_err(|error| error.to_string())?;
        let needs_height_pass =
            (self.exaggeration - 1.0).abs() > 1.0e-6 || self.road_bounds.is_some();
        let field = if !needs_height_pass {
            field
        } else {
            let mut heights = Vec::with_capacity(grid * grid);
            for iz in 0..grid {
                let z = origin_z + iz as f32 * step;
                for ix in 0..grid {
                    let x = origin_x + ix as f32 * step;
                    let raw = field.raw_height(ix, iz).unwrap_or(u16::MAX / 2);
                    let height = dequantize_height_m(raw, self.base_height_m, self.height_scale_m);
                    let height =
                        self.base_height_m + (height - self.base_height_m) * self.exaggeration;
                    let height = self.carve_height(x, z, height);
                    heights.push(quantize_height_m(
                        height,
                        self.base_height_m,
                        self.height_scale_m,
                    ));
                }
            }
            HeightField::new(
                origin_x,
                origin_z,
                grid,
                step,
                self.base_height_m,
                self.height_scale_m,
                heights,
            )
            .map_err(|error| error.to_string())?
        };
        TerrainHeightPage::from_field(chunk, key.lod, self.halo, &field)
            .map_err(|error| error.to_string())
    }

    fn build_layer_page(
        &self,
        page: &TerrainHeightPage,
    ) -> Result<Option<TerrainLayerPage>, String> {
        if self.layers.is_empty() {
            return Ok(None);
        }
        TerrainLayerPage::from_height_page(page, &self.layers, &self.auto_rules)
            .map(Some)
            .map_err(|error| error.to_string())
    }

    fn expected_samples_and_step(&self, key: TerrainPageKey) -> Option<(usize, f32)> {
        let cells = chunk_cells(self.chunk_size_m, self.resolution_m)?;
        if key.lod > TERRAIN_MAX_LOD || cells % (1usize << key.lod) != 0 {
            return None;
        }
        Some((
            (cells >> key.lod) + 1,
            self.resolution_m * (1u32 << key.lod) as f32,
        ))
    }

    fn height_page_compatible(&self, page: &TerrainHeightPage, key: TerrainPageKey) -> bool {
        let Some((samples, step)) = self.expected_samples_and_step(key) else {
            return false;
        };
        let origin_x = key.chunk.x as f32 * self.chunk_size_m - self.halo as f32 * step;
        let origin_z = key.chunk.z as f32 * self.chunk_size_m - self.halo as f32 * step;
        page.chunk == key.chunk
            && page.lod == key.lod
            && page.halo as usize == self.halo
            && page.samples as usize == samples
            && (page.step_m - step).abs() <= 1.0e-4 * step.max(1.0)
            && (page.origin_x - origin_x).abs() <= 1.0e-3
            && (page.origin_z - origin_z).abs() <= 1.0e-3
    }

    fn layer_page_compatible(&self, page: &TerrainLayerPage, height: &TerrainHeightPage) -> bool {
        page.chunk == height.chunk
            && page.lod == height.lod
            && page.halo == height.halo
            && page.samples == height.samples
            && (page.step_m - height.step_m).abs() <= 1.0e-4 * height.step_m.max(1.0)
            && (page.origin_x - height.origin_x).abs() <= 1.0e-3
            && (page.origin_z - height.origin_z).abs() <= 1.0e-3
            && page.layer_count as usize == self.layers.len()
    }

    fn load_page(&self, key: TerrainPageKey) -> Result<RuntimeTerrainPage, String> {
        let cached_height = if self.use_disk {
            self.disk.try_read_height(key)
        } else {
            Ok(None)
        };
        let (height, from_disk) = match cached_height {
            Ok(Some(page)) if self.height_page_compatible(&page, key) => (page, true),
            Ok(Some(_)) => {
                // A stale page from a different manifest shape must not feed
                // rendering or collision; discard it and regenerate.
                self.disk.invalidate(key);
                (Arc::new(self.build_height_page(key)?), false)
            }
            Ok(None) | Err(_) => (Arc::new(self.build_height_page(key)?), false),
        };
        // Authored pages predate the road cut; carve the loaded copy so
        // rendering and collision see the same road surface as generated
        // pages.
        let height = if from_disk && self.road_bounds.is_some() {
            Arc::new(self.carve_loaded_page(&height))
        } else {
            height
        };
        let layers = if self.layers.is_empty() {
            None
        } else {
            let disk_layer = if from_disk {
                self.disk.try_read_layer(key).ok().flatten()
            } else {
                None
            };
            match disk_layer {
                Some(page) if self.layer_page_compatible(&page, &height) => Some(page),
                Some(_) => {
                    self.disk.invalidate_layer(key);
                    self.build_layer_page(&height)?.map(Arc::new)
                }
                None => self.build_layer_page(&height)?.map(Arc::new),
            }
        };
        Ok(RuntimeTerrainPage { height, layers })
    }
}

impl TerrainPageLoader for RuntimeTerrainPageLoader {
    type Page = RuntimeTerrainPage;

    fn load(&self, key: TerrainPageKey) -> Result<Self::Page, String> {
        self.load_page(key)
    }
}

/// Bounded source wrapper that admits at most the update budget in new
/// requests. It also deduplicates critical and streamer requests for the same
/// page key before they reach the worker pool.
struct RuntimeTerrainSource {
    inner: Box<dyn TerrainPageSource<Page = RuntimeTerrainPage> + Send>,
    budget: Cell<usize>,
    requested_last: Cell<usize>,
    queued: BTreeSet<TerrainPageKey>,
    max_in_flight: usize,
    worker_count: usize,
}

impl RuntimeTerrainSource {
    fn worker(loader: Arc<RuntimeTerrainPageLoader>, workers: usize, max_in_flight: usize) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let (inner, worker_count) = {
            let source = NativeTerrainPageSource::new(Arc::clone(&loader), workers.max(1));
            let count = source.worker_count();
            (
                Box::new(source) as Box<dyn TerrainPageSource<Page = RuntimeTerrainPage> + Send>,
                count,
            )
        };
        #[cfg(target_arch = "wasm32")]
        let (inner, worker_count) = {
            let _ = workers;
            (
                Box::new(SyncTerrainPageSource::new(Arc::clone(&loader), 16))
                    as Box<dyn TerrainPageSource<Page = RuntimeTerrainPage> + Send>,
                0,
            )
        };
        Self {
            inner,
            budget: Cell::new(0),
            requested_last: Cell::new(0),
            queued: BTreeSet::new(),
            max_in_flight: max_in_flight.max(1),
            worker_count,
        }
    }

    /// Synchronous source used by deterministic tests.
    #[allow(dead_code)]
    fn synchronous(
        loader: Arc<RuntimeTerrainPageLoader>,
        capacity: usize,
        max_in_flight: usize,
    ) -> Self {
        Self {
            inner: Box::new(SyncTerrainPageSource::new(loader, capacity)),
            budget: Cell::new(0),
            requested_last: Cell::new(0),
            queued: BTreeSet::new(),
            max_in_flight: max_in_flight.max(1),
            worker_count: 0,
        }
    }

    fn begin_update(&mut self, budget: usize) {
        self.budget.set(budget);
        self.requested_last.set(0);
    }

    fn remaining(&self) -> usize {
        self.budget.get()
    }

    fn built_last_update(&self) -> usize {
        self.requested_last.get()
    }

    fn queue_len(&self) -> usize {
        self.queued.len()
    }

    fn worker_count(&self) -> usize {
        self.worker_count
    }

    fn is_queued(&self, key: TerrainPageKey) -> bool {
        self.queued.contains(&key)
    }

    fn try_request(&mut self, key: TerrainPageKey) -> bool {
        if self.budget.get() == 0 || self.queued.contains(&key) {
            return false;
        }
        if self.queued.len() >= self.max_in_flight {
            return false;
        }
        if !self.inner.request(key) {
            return false;
        }
        self.queued.insert(key);
        self.budget.set(self.budget.get() - 1);
        self.requested_last.set(self.requested_last.get() + 1);
        true
    }
}

impl TerrainPageSource for RuntimeTerrainSource {
    type Page = RuntimeTerrainPage;

    fn request(&mut self, key: TerrainPageKey) -> bool {
        self.try_request(key)
    }

    fn poll(&mut self) -> Vec<TerrainPageLoad<Self::Page>> {
        let mut loads = self.inner.poll();
        for load in &loads {
            self.queued.remove(&load.key);
        }
        loads.sort_by_key(|load| load.key);
        loads
    }

    fn in_flight(&self) -> usize {
        self.queued.len()
    }
}
