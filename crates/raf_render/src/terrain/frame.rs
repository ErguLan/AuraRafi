//! Retained terrain render frame: stable chunk entries plus frustum culling.
//!
//! The renderer does not own streaming or page I/O. A runtime or editor front
//! hands over the pages it already has, and this module turns them into
//! [`BasicMesh`] entries keyed by node UUID and chunk coordinate. Frame builds
//! happen when pages change, not once per rendered frame.
//!
//! ## Stable slot table
//!
//! Each terrain node owns `81` predeclared geometry slots: 9 LOD0, 16 LOD1, 24
//! LOD2 and 32 LOD3. The table is packet topology, so a chunk load, unload or
//! LOD upgrade patches an existing slot instead of rebuilding the retained
//! packet. Capacities are fixed per LOD by [`chunk_capacity`]; a chunk that
//! would exceed its slot capacity stays on the ordinary mesh path and the
//! frame reports a warning.
//!
//! ## Layer materials
//!
//! Layer definitions name a project-relative `.rafmat` document. The adapter
//! resolves the document's base-color texture once per frame build with
//! [`resolve_layer_materials`]; the renderer never re-reads materials per
//! frame and never mutates the document.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::sync::Arc;

use glam::{Mat4, Vec3};
use raf_assets::terrain::{TerrainHeightPage, TerrainLayerPage, TerrainManifest};
use raf_core::terrain::{
    chunk_cells, lod_samples, ChunkCoord, RoadPath, RoadSpline, TerrainBounds, TerrainLayerDef,
    TERRAIN_MAX_LOD,
};
use uuid::Uuid;

use crate::api_graphic_basic::mesh::BasicMesh;
use crate::math::frustum::Frustum;

use super::chunk_mesh::{
    build_chunk_mesh, chunk_capacity, TerrainMeshError, TERRAIN_MAX_LAYER_TEXTURES,
};

/// Fixed slot count for each LOD level. Indices are cumulative in LOD order.
pub const TERRAIN_SLOTS_PER_LOD: [usize; 4] = [9, 16, 24, 32];
/// Total predeclared slots per terrain node.
pub const TERRAIN_TOTAL_SLOTS: usize = 81;
/// Maximum terrain nodes that fit the packet's fixed mesh-slot table
/// (`MAX_PACKET_MESH_SLOTS == 256`). Extra nodes keep the ordinary draw path.
pub const TERRAIN_MAX_SLOTTED_NODES: usize = 3;
/// Maximum LOD0 terrain chunks admitted to the directional shadow pass.
///
/// The LOD0 ring is 3x3 chunks per node; the budget covers the full slot table
/// and never degrades with distance. Lower LODs stay visible-only.
pub const TERRAIN_MAX_SLOT_SHADOW_CASTERS: usize = 9 * TERRAIN_MAX_SLOTTED_NODES;
/// Highest number of roads a node may contribute to chunk meshes.
pub const TERRAIN_MAX_RENDER_ROADS: usize = 8;
/// Maximum warnings retained by one frame build.
pub const TERRAIN_MAX_FRAME_WARNINGS: usize = 64;

/// Render-side base-color binding resolved from one layer's `.rafmat`.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainLayerMaterial {
    /// Project-relative base-color image below the assets root.
    pub base_color_texture: Option<Arc<str>>,
    /// World-space UV repeat, in meters per tile.
    pub tiling: f32,
}

impl TerrainLayerMaterial {
    pub fn new(base_color_texture: Option<impl Into<Arc<str>>>, tiling: f32) -> Self {
        Self {
            base_color_texture: base_color_texture.map(Into::into),
            tiling: if tiling.is_finite() && tiling > 0.0 {
                tiling.clamp(0.01, 512.0)
            } else {
                1.0
            },
        }
    }
}

/// One baked road surface in terrain-local coordinates.
#[derive(Debug, Clone)]
pub struct TerrainRoad {
    /// Arc-length table baked once by the runtime; cloning shares the table.
    pub path: RoadPath,
    /// Authored surface color. The component has no color field, so callers
    /// use [`super::chunk_mesh::TERRAIN_ROAD_SURFACE_COLOR`] by default.
    pub surface_color: [u8; 4],
    /// Inclusive terrain-local bounds `[min_x, min_z, max_x, max_z]` of the
    /// paved surface plus shoulders. Cached so the per-chunk builder can
    /// reject a road without walking its arc-length table.
    bounds: [f32; 4],
}

impl TerrainRoad {
    pub fn new(path: RoadPath) -> Self {
        let margin = path.spline().width_m * 0.5 + path.spline().shoulder_m;
        let mut bounds = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        for sample in path.table().samples() {
            bounds[0] = bounds[0].min(sample.position[0] - margin);
            bounds[1] = bounds[1].min(sample.position[1] - margin);
            bounds[2] = bounds[2].max(sample.position[0] + margin);
            bounds[3] = bounds[3].max(sample.position[1] + margin);
        }
        Self {
            path,
            surface_color: super::chunk_mesh::TERRAIN_ROAD_SURFACE_COLOR,
            bounds,
        }
    }

    /// Inclusive terrain-local bounds of the paved surface plus shoulders.
    pub fn bounds(&self) -> [f32; 4] {
        self.bounds
    }

    pub fn with_surface_color(mut self, color: [u8; 4]) -> Self {
        self.surface_color = color;
        self
    }
}

/// Render-side description of one terrain instance.
///
/// This is intentionally smaller than the asset manifest: it carries only the
/// values the mesh builder needs plus the node identity and world transform.
/// Pages are supplied separately and may already include instance exaggeration.
#[derive(Debug, Clone)]
pub struct TerrainAsset {
    /// Stable scene-node UUID that owns these chunks.
    pub node: Uuid,
    /// Project-relative document reference, used for stable sorting/debug.
    pub file: Arc<str>,
    /// Terrain node world XZ origin. Page origins include this offset.
    pub origin: [f32; 2],
    /// Terrain node world transform (translation, rotation and scale).
    pub transform: Mat4,
    /// Chunk edge length, in meters.
    pub chunk_size_m: f32,
    /// Base height sample spacing, in meters.
    pub height_resolution_m: f32,
    /// Layer definitions in material order. Preview colors feed vertex colors.
    pub layers: Vec<TerrainLayerDef>,
    /// Base-color bindings resolved from each layer's `.rafmat` document.
    pub layer_materials: Vec<TerrainLayerMaterial>,
    /// Terrain-local road splines baked by the runtime.
    pub roads: Vec<TerrainRoad>,
}

impl TerrainAsset {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        node: Uuid,
        file: impl Into<Arc<str>>,
        origin: [f32; 2],
        transform: Mat4,
        chunk_size_m: f32,
        height_resolution_m: f32,
        layers: Vec<TerrainLayerDef>,
    ) -> Self {
        Self {
            node,
            file: file.into(),
            origin,
            transform,
            chunk_size_m,
            height_resolution_m,
            layers,
            layer_materials: Vec::new(),
            roads: Vec::new(),
        }
    }

    /// Build the render description from a validated manifest.
    pub fn from_manifest(
        node: Uuid,
        file: impl Into<Arc<str>>,
        origin: [f32; 2],
        transform: Mat4,
        manifest: &TerrainManifest,
    ) -> Self {
        Self::new(
            node,
            file,
            origin,
            transform,
            manifest.chunk_size_m,
            manifest.height_resolution_m,
            manifest.layers.clone(),
        )
    }

    /// Attach the base-color bindings resolved from the layer documents.
    pub fn with_layer_materials(mut self, materials: Vec<TerrainLayerMaterial>) -> Self {
        self.layer_materials = materials;
        self
    }

    /// Attach terrain-local road surfaces.
    pub fn with_roads(mut self, roads: Vec<TerrainRoad>) -> Self {
        self.roads = roads.into_iter().take(TERRAIN_MAX_RENDER_ROADS).collect();
        self
    }

    /// True when this asset can address layer textures at all.
    pub fn supports_layer_textures(&self) -> bool {
        (1..=TERRAIN_MAX_LAYER_TEXTURES).contains(&self.layers.len())
            && self.layer_materials.len() == self.layers.len()
            && self
                .layer_materials
                .iter()
                .all(|material| material.base_color_texture.is_some())
    }

    /// Four fixed base-color references, or `None` when the asset must keep
    /// the vertex-color preview path. Unused channels repeat the first layer
    /// so every binding is valid; their weights are zero.
    pub fn layer_texture_set(&self) -> Option<[Arc<str>; TERRAIN_MAX_LAYER_TEXTURES]> {
        if !self.supports_layer_textures() {
            return None;
        }
        let textures: Vec<Arc<str>> = self
            .layer_materials
            .iter()
            .filter_map(|material| material.base_color_texture.clone())
            .collect();
        let first = textures.first()?.clone();
        Some(std::array::from_fn(|index| {
            textures.get(index).cloned().unwrap_or_else(|| first.clone())
        }))
    }

    /// Per-channel terrain UV tiling matching [`Self::layer_texture_set`].
    pub fn layer_tiling(&self) -> [f32; 4] {
        std::array::from_fn(|index| {
            self.layer_materials
                .get(index)
                .map(|material| material.tiling)
                .or_else(|| self.layers.get(index).map(|layer| layer.tiling))
                .filter(|tiling| tiling.is_finite() && *tiling > 0.0)
                .unwrap_or(1.0)
        })
    }

    /// Fixed slot capacity for one LOD, or `None` when the sampling does not
    /// divide the chunk at that LOD.
    pub fn slot_capacity(&self, lod: u8) -> Option<(u32, u32)> {
        let cells = chunk_cells(self.chunk_size_m, self.height_resolution_m)?;
        chunk_capacity(cells, lod)
    }
}

/// Resolve the four base-color bindings for a layer set from `.rafmat`
/// documents.
///
/// Read-only: the loader returns a validated document and this helper copies
/// only the base-color reference and the layer tiling. Missing or invalid
/// documents resolve to `None` for that layer, which keeps the node on the
/// vertex-color path. Adapters call this once per frame rebuild, never per
/// rendered frame.
pub fn resolve_layer_materials(
    project_root: &Path,
    layers: &[TerrainLayerDef],
) -> Vec<TerrainLayerMaterial> {
    layers
        .iter()
        .map(|layer| {
            let texture = raf_assets::material_document::load_material_document(
                project_root,
                &layer.material,
            )
            .ok()
            .and_then(|document| document.asset.base_color_texture)
            .filter(|texture| !texture.trim().is_empty())
            .map(Arc::from);
            TerrainLayerMaterial {
                base_color_texture: texture,
                tiling: if layer.tiling.is_finite() && layer.tiling > 0.0 {
                    layer.tiling.clamp(0.01, 512.0)
                } else {
                    1.0
                },
            }
        })
        .collect()
}

/// Per-node data the fixed slot table needs even while a LOD has no resident
/// chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainNodeSlotInfo {
    pub node: Uuid,
    pub transform: Mat4,
    /// Fixed slot capacity per LOD, in LOD order. Zero when that LOD does not
    /// divide the chunk sampling.
    pub capacities: [(u32, u32); 4],
    /// Four base-color references for the bounded layer path, when resolved.
    pub layer_textures: Option<[Arc<str>; 4]>,
    /// Per-layer UV tiling aligned with `layer_textures`.
    pub layer_tiling: [f32; 4],
}

/// One height page and its optional layer-weight page.
#[derive(Debug, Clone, Copy)]
pub struct TerrainChunkPage<'a> {
    pub height: &'a TerrainHeightPage,
    pub layers: Option<&'a TerrainLayerPage>,
}

impl<'a> TerrainChunkPage<'a> {
    pub fn new(
        height: &'a TerrainHeightPage,
        layers: Option<&'a TerrainLayerPage>,
    ) -> Self {
        Self { height, layers }
    }
}

/// One visible candidate in a [`TerrainRenderFrame`].
#[derive(Debug, Clone)]
pub struct TerrainChunkEntry {
    /// Terrain node that owns the chunk.
    pub node: Uuid,
    /// Project-relative terrain document.
    pub file: Arc<str>,
    pub chunk: ChunkCoord,
    pub lod: u8,
    /// World-space origin of the chunk's first interior sample.
    pub world_origin: [f32; 3],
    /// Transform applied to the local mesh.
    pub model: Mat4,
    pub mesh: Arc<BasicMesh>,
    /// World-space AABB including skirts and road ribbons.
    pub bounds: TerrainBounds,
    /// Local-space AABB including skirts and road ribbons.
    pub local_bounds: TerrainBounds,
    /// True when the mesh carries four-channel layer weights.
    pub has_layer_weights: bool,
    /// Road quads embedded in the chunk mesh.
    pub road_quads: u32,
}

impl TerrainChunkEntry {
    pub fn triangle_count(&self) -> u32 {
        (self.mesh.indices.len() / 3).min(u32::MAX as usize) as u32
    }

    /// Stable deterministic order: node, then chunk Z/X, then LOD.
    fn sort_key(&self) -> (Uuid, i32, i32, u8) {
        (self.node, self.chunk.z, self.chunk.x, self.lod)
    }
}

/// One retained terrain frame, ready for scene submission.
#[derive(Debug, Clone, Default)]
pub struct TerrainRenderFrame {
    chunks: Vec<TerrainChunkEntry>,
    nodes: Vec<TerrainNodeSlotInfo>,
    warnings: Vec<String>,
}

impl TerrainRenderFrame {
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a complete frame from the pages a streamer currently owns.
    pub fn from_pages(
        asset: &TerrainAsset,
        pages: &[TerrainChunkPage<'_>],
    ) -> Result<Self, TerrainFrameError> {
        let mut builder = TerrainFrameBuilder::new(asset);
        for page in pages {
            builder.push_page(page.height, page.layers)?;
        }
        Ok(builder.build())
    }

    pub fn builder(asset: &TerrainAsset) -> TerrainFrameBuilder<'_> {
        TerrainFrameBuilder::new(asset)
    }

    pub fn chunks(&self) -> &[TerrainChunkEntry] {
        &self.chunks
    }

    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// Deterministic construction warnings gathered across pages.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Per-node slot metadata, sorted by node UUID.
    pub fn slot_nodes(&self) -> &[TerrainNodeSlotInfo] {
        &self.nodes
    }

    /// Stable identity of the highest-detail chunks only. Shadow casters use
    /// LOD0, so a distant LOD load does not invalidate the caster topology.
    pub fn shadow_signature(&self) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut mix = |value: u64| {
            hash = (hash ^ value).wrapping_mul(0x0000_0100_0000_01b3);
        };
        for chunk in self.chunks.iter().filter(|chunk| chunk.lod == 0) {
            mix(chunk.node.as_u128() as u64);
            mix((chunk.node.as_u128() >> 64) as u64);
            mix(chunk.chunk.x as u32 as u64);
            mix(chunk.chunk.z as u32 as u64);
            mix(Arc::as_ptr(&chunk.mesh) as *const () as usize as u64);
        }
        hash
    }

    /// Stable identity of the retained geometry. Page loads, unloads and LOD
    /// upgrades change it; camera movement does not. The shadow cache uses it
    /// to avoid rebuilding caster topology while only the light moved.
    pub fn signature(&self) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut mix = |value: u64| {
            hash = (hash ^ value).wrapping_mul(0x0000_0100_0000_01b3);
        };
        mix(self.chunks.len() as u64);
        for chunk in &self.chunks {
            mix(chunk.node.as_u128() as u64);
            mix((chunk.node.as_u128() >> 64) as u64);
            mix(chunk.chunk.x as u32 as u64);
            mix(chunk.chunk.z as u32 as u64);
            mix(u64::from(chunk.lod));
            mix(Arc::as_ptr(&chunk.mesh) as *const () as usize as u64);
        }
        hash
    }

    /// Append the chunks of another terrain node's frame.
    ///
    /// Multi-node scenes build one frame per node because each node owns its
    /// own asset description, then merge them here. Stable chunk order is
    /// restored so packet topology stays deterministic.
    pub fn extend(&mut self, other: TerrainRenderFrame) {
        self.chunks.extend(other.chunks);
        self.chunks.sort_by_key(TerrainChunkEntry::sort_key);
        self.nodes.extend(other.nodes);
        self.nodes.sort_by(|a, b| a.node.cmp(&b.node));
        for warning in other.warnings {
            self.push_warning(warning);
        }
    }

    fn push_warning(&mut self, warning: String) {
        if self.warnings.len() < TERRAIN_MAX_FRAME_WARNINGS
            && !self.warnings.iter().any(|existing| *existing == warning)
        {
            self.warnings.push(warning);
        }
    }

    /// Chunks whose world AABB intersects the view frustum, in stable order.
    pub fn visible_chunks<'a>(
        &'a self,
        frustum: &'a Frustum,
    ) -> impl Iterator<Item = &'a TerrainChunkEntry> + 'a {
        self.chunks.iter().filter(move |chunk| {
            frustum.intersects_aabb(
                Vec3::from_array(chunk.bounds.min),
                Vec3::from_array(chunk.bounds.max),
            )
        })
    }

    pub fn total_triangles(&self) -> u32 {
        self.chunks
            .iter()
            .map(TerrainChunkEntry::triangle_count)
            .sum()
    }
}

/// Slot index range owned by one LOD in the per-node table.
pub fn terrain_slot_range(lod: u8) -> std::ops::Range<usize> {
    let lod = usize::from(lod.min(3));
    let start: usize = TERRAIN_SLOTS_PER_LOD[..lod].iter().sum();
    start..start + TERRAIN_SLOTS_PER_LOD[lod]
}

/// Stable packet slot key for one terrain node and table index.
pub fn terrain_slot_key(node: Uuid, slot: usize) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in node.as_bytes() {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash = (hash ^ slot as u64).wrapping_mul(0x0000_0100_0000_01b3);
    hash = (hash ^ 0x7e11_7a11).wrapping_mul(0x0000_0100_0000_01b3);
    hash
}

/// Incremental frame builder used by streaming fronts that already own pages.
pub struct TerrainFrameBuilder<'a> {
    asset: &'a TerrainAsset,
    chunks: BTreeMap<ChunkCoord, TerrainChunkEntry>,
    warnings: Vec<String>,
}

impl<'a> TerrainFrameBuilder<'a> {
    pub fn new(asset: &'a TerrainAsset) -> Self {
        Self {
            asset,
            chunks: BTreeMap::new(),
            warnings: Vec::new(),
        }
    }

    /// Add or replace one chunk. Replacing keeps one draw per chunk when a
    /// stream event delivers a newer LOD for an existing coordinate.
    pub fn push_page(
        &mut self,
        page: &TerrainHeightPage,
        layer_page: Option<&TerrainLayerPage>,
    ) -> Result<(), TerrainFrameError> {
        self.validate_page(page)?;
        let built = build_chunk_mesh(self.asset, page, layer_page)?;
        let world_bounds = transform_bounds(&built.local_bounds, &self.asset.transform)?;
        let halo = page.halo as usize;
        let local_origin = Vec3::new(
            page.origin_x - self.asset.origin[0] + halo as f32 * page.step_m,
            page.interior_height_m(0, 0).unwrap_or(0.0),
            page.origin_z - self.asset.origin[1] + halo as f32 * page.step_m,
        );
        let world_origin = self.asset.transform.transform_point3(local_origin);
        if !world_origin.is_finite() {
            return Err(TerrainFrameError::Invalid(format!(
                "chunk ({}, {}) has a non-finite world origin",
                page.chunk.x, page.chunk.z
            )));
        }
        for warning in built.warnings {
            if self.warnings.len() < TERRAIN_MAX_FRAME_WARNINGS
                && !self.warnings.iter().any(|existing| *existing == warning)
            {
                self.warnings.push(warning);
            }
        }
        let entry = TerrainChunkEntry {
            node: self.asset.node,
            file: Arc::clone(&self.asset.file),
            chunk: page.chunk,
            lod: page.lod,
            world_origin: world_origin.to_array(),
            model: self.asset.transform,
            mesh: Arc::new(built.mesh),
            bounds: world_bounds,
            local_bounds: built.local_bounds,
            has_layer_weights: built.has_layer_weights,
            road_quads: built.road_quads,
        };
        self.chunks.insert(page.chunk, entry);
        Ok(())
    }

    pub fn build(self) -> TerrainRenderFrame {
        let mut chunks: Vec<TerrainChunkEntry> = self.chunks.into_values().collect();
        chunks.sort_by_key(TerrainChunkEntry::sort_key);
        let capacities = std::array::from_fn(|lod| {
            self.asset
                .slot_capacity(lod as u8)
                .unwrap_or((0, 0))
        });
        let node = TerrainNodeSlotInfo {
            node: self.asset.node,
            transform: self.asset.transform,
            capacities,
            layer_textures: self.asset.layer_texture_set(),
            layer_tiling: self.asset.layer_tiling(),
        };
        TerrainRenderFrame {
            chunks,
            nodes: vec![node],
            warnings: self.warnings,
        }
    }

    fn validate_page(&self, page: &TerrainHeightPage) -> Result<(), TerrainFrameError> {
        if page.lod > TERRAIN_MAX_LOD {
            return Err(TerrainFrameError::Invalid(format!(
                "lod {} exceeds {TERRAIN_MAX_LOD}",
                page.lod
            )));
        }
        if !self.asset.chunk_size_m.is_finite()
            || self.asset.chunk_size_m <= 0.0
            || !self.asset.height_resolution_m.is_finite()
            || self.asset.height_resolution_m <= 0.0
        {
            return Err(TerrainFrameError::Invalid(
                "terrain chunk size or height resolution is invalid".to_string(),
            ));
        }
        if !self.asset.transform.is_finite() {
            return Err(TerrainFrameError::Invalid(
                "terrain node transform is not finite".to_string(),
            ));
        }
        let cells = chunk_cells(self.asset.chunk_size_m, self.asset.height_resolution_m)
            .ok_or_else(|| {
                TerrainFrameError::Invalid(
                    "terrain sampling does not fill a whole chunk".to_string(),
                )
            })?;
        let expected_samples = lod_samples(cells, page.lod).ok_or_else(|| {
            TerrainFrameError::Invalid(format!(
                "lod {} does not divide the chunk's {cells} cells",
                page.lod
            ))
        })?;
        if page.samples as usize != expected_samples {
            return Err(TerrainFrameError::Invalid(format!(
                "lod {} page has {} samples, expected {expected_samples}",
                page.lod, page.samples
            )));
        }
        let expected_step = self.asset.height_resolution_m * (1u32 << page.lod) as f32;
        if !page.step_m.is_finite()
            || (page.step_m - expected_step).abs() > 1e-3 * expected_step.max(1.0)
        {
            return Err(TerrainFrameError::Invalid(format!(
                "lod {} page step {} does not match {expected_step}",
                page.lod, page.step_m
            )));
        }
        Ok(())
    }
}

/// Transform a local AABB by enumerating its eight corners.
fn transform_bounds(
    local: &TerrainBounds,
    transform: &Mat4,
) -> Result<TerrainBounds, TerrainFrameError> {
    if !transform.is_finite() {
        return Err(TerrainFrameError::Invalid(
            "terrain transform is not finite".to_string(),
        ));
    }
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for corner in 0..8 {
        let point = Vec3::new(
            if corner & 1 == 0 {
                local.min[0]
            } else {
                local.max[0]
            },
            if corner & 2 == 0 {
                local.min[1]
            } else {
                local.max[1]
            },
            if corner & 4 == 0 {
                local.min[2]
            } else {
                local.max[2]
            },
        );
        let world = transform.transform_point3(point);
        if !world.is_finite() {
            return Err(TerrainFrameError::Invalid(
                "terrain bounds are not finite after transform".to_string(),
            ));
        }
        min = min.min(world);
        max = max.max(world);
    }
    Ok(TerrainBounds {
        min: min.to_array(),
        max: max.to_array(),
    })
}

/// Terrain frame construction error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerrainFrameError {
    Mesh(TerrainMeshError),
    Invalid(String),
}

impl fmt::Display for TerrainFrameError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mesh(error) => write!(formatter, "{error}"),
            Self::Invalid(message) => write!(formatter, "Invalid terrain render frame: {message}"),
        }
    }
}

impl std::error::Error for TerrainFrameError {}

impl From<TerrainMeshError> for TerrainFrameError {
    fn from(value: TerrainMeshError) -> Self {
        Self::Mesh(value)
    }
}

/// Runtime helper: bake a terrain-local spline into a render road surface.
pub fn terrain_road_from_spline(
    spline: &RoadSpline,
    surface_color: Option<[u8; 4]>,
) -> Option<TerrainRoad> {
    let path = spline.bake().ok()?;
    let mut road = TerrainRoad::new(path);
    if let Some(color) = surface_color {
        road = road.with_surface_color(color);
    }
    Some(road)
}
