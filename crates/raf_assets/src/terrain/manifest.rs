//! `.rterrain` asset manifest: JSON/RON-compatible terrain description.
//!
//! The document owns everything that must be shared between authoring, the
//! generator, page building, and runtime: seed, world size, sampling, height
//! range, noise parameters, layers, automatic material rules, and collision.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use raf_core::terrain::{
    chunk_cells, max_lod_for_cells, mix_seed, serde_support, validate_layers,
    validate_region_layout_for_extent, ChunkCoord, TerrainAutoRule, TerrainClimate,
    TerrainGeneratorParams, TerrainLayerDef, TerrainLayerPreset, TerrainRegionBounds,
    TerrainRegionPage, TerrainRegionRecord, TerrainRegionShape, TerrainWorldExtent,
    TERRAIN_ENDLESS_MAX_CHUNK_COORD, TERRAIN_GENERATOR_VERSION, TERRAIN_MAX_AUTO_RULES,
    TERRAIN_MAX_CHUNKS_PER_SIDE, TERRAIN_MAX_CHUNK_SIZE_M, TERRAIN_MAX_HEIGHT_RESOLUTION_M,
    TERRAIN_MAX_HEIGHT_SCALE_M, TERRAIN_MAX_LAYERS, TERRAIN_MAX_REGIONS, TERRAIN_MAX_REGION_PAGES,
    TERRAIN_MAX_SAMPLES_PER_CHUNK, TERRAIN_MAX_SIZE_M, TERRAIN_MIN_CHUNK_SIZE_M,
    TERRAIN_MIN_HEIGHT_RESOLUTION_M, TERRAIN_MIN_SIZE_M,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Current manifest schema version. Version 2 adds logical regions, climate,
/// layer presets and region-owned page records. Version 1 documents still load
/// and are migrated in memory.
pub const TERRAIN_MANIFEST_SCHEMA_VERSION: u32 = 2;
/// First supported schema version.
pub const TERRAIN_MANIFEST_MIN_SCHEMA_VERSION: u32 = 1;

/// Errors produced by manifest parsing, validation, and I/O.
#[derive(Debug)]
pub enum TerrainManifestError {
    Io(std::io::Error),
    Json(serde_json::Error),
    Ron(String),
    Invalid(String),
}

impl fmt::Display for TerrainManifestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "I/O error: {error}"),
            Self::Json(error) => write!(formatter, "JSON error: {error}"),
            Self::Ron(error) => write!(formatter, "RON error: {error}"),
            Self::Invalid(message) => write!(formatter, "Invalid terrain manifest: {message}"),
        }
    }
}

impl std::error::Error for TerrainManifestError {}

impl From<std::io::Error> for TerrainManifestError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<serde_json::Error> for TerrainManifestError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

/// Serializable terrain asset manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainManifest {
    pub schema_version: u32,
    /// Optional display name; the asset file name is authoritative.
    pub name: String,
    pub seed: u64,
    pub generator_version: u32,
    /// Total terrain edge length, in meters. In Endless worlds this stays the
    /// nominal/home extent used for initial positions and authored regions.
    pub size_m: f32,
    /// Bounded square world or infinite Endless streaming.
    #[serde(default)]
    pub extent: TerrainWorldExtent,
    /// Chunk edge length, in meters.
    pub chunk_size_m: f32,
    /// Height sample spacing, in meters.
    pub height_resolution_m: f32,
    /// Half-amplitude of generated heights around `base_height_m`.
    pub height_scale_m: f32,
    /// Vertical center of the generated height range.
    pub base_height_m: f32,
    pub generator: TerrainGeneratorParams,
    /// World fallback layer stack used by legacy manifests and by regions whose
    /// own stack is empty.
    pub layers: Vec<TerrainLayerDef>,
    pub auto_rules: Vec<TerrainAutoRule>,
    /// Whether runtime collision is allowed for this terrain.
    pub collision: bool,
    /// Global climate authored on the Terrain Root.
    #[serde(default)]
    pub climate: TerrainClimate,
    /// Reusable material presets offered to region layer stacks.
    #[serde(default)]
    pub layer_presets: Vec<TerrainLayerPreset>,
    /// Logical editable regions. Empty means a legacy world where the whole
    /// chunk grid is procedural, preserving old scenes.
    #[serde(default)]
    pub regions: Vec<TerrainRegionRecord>,
    /// Migrated v1 worlds keep the procedural whole-grid surface until the
    /// author bakes/sculpts region pages. New v2 roots start false so an empty
    /// region costs zero pages, render work and collision.
    #[serde(default)]
    pub procedural_surface: bool,
    /// True when this document uses the region authoring model even if all
    /// regions were explicitly removed. Older v2 documents that never had
    /// regions keep the legacy procedural interpretation.
    #[serde(default)]
    pub region_model: bool,
}

impl Default for TerrainManifest {
    fn default() -> Self {
        Self {
            schema_version: TERRAIN_MANIFEST_SCHEMA_VERSION,
            name: String::new(),
            seed: 0,
            generator_version: TERRAIN_GENERATOR_VERSION,
            size_m: 512.0,
            extent: TerrainWorldExtent::Bounded,
            chunk_size_m: raf_core::terrain::TERRAIN_CHUNK_SIZE_M,
            height_resolution_m: raf_core::terrain::TERRAIN_CHUNK_STEP_M,
            height_scale_m: 24.0,
            base_height_m: 0.0,
            generator: TerrainGeneratorParams::default(),
            layers: Vec::new(),
            auto_rules: Vec::new(),
            collision: true,
            climate: TerrainClimate::default(),
            layer_presets: Vec::new(),
            regions: Vec::new(),
            procedural_surface: false,
            region_model: false,
        }
    }
}

impl TerrainManifest {
    pub fn from_json_str(json: &str) -> Result<Self, TerrainManifestError> {
        let manifest: Self = serde_json::from_str(json)?;
        let manifest = manifest.migrated()?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Upgrade a parsed document in memory. Version 1 assets receive one
    /// full-world default region so old scenes immediately expose the same
    /// root+region authoring model.
    pub fn migrated(mut self) -> Result<Self, TerrainManifestError> {
        if self.schema_version == 1 {
            self.schema_version = TERRAIN_MANIFEST_SCHEMA_VERSION;
            self.procedural_surface = true;
            self.region_model = true;
            if self.regions.is_empty() {
                let region = self.default_region_record("Terrain Region");
                self.regions.push(region);
            }
        }
        Ok(self)
    }

    pub fn to_json_string_pretty(&self) -> Result<String, TerrainManifestError> {
        self.validate()?;
        Ok(serde_json::to_string_pretty(self)?)
    }

    pub fn from_ron_str(ron: &str) -> Result<Self, TerrainManifestError> {
        let manifest: Self = serde_support::from_ron_str(ron).map_err(TerrainManifestError::Ron)?;
        let manifest = manifest.migrated()?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn to_ron_string_pretty(&self) -> Result<String, TerrainManifestError> {
        self.validate()?;
        serde_support::to_ron_string_pretty(self).map_err(TerrainManifestError::Ron)
    }

    pub fn load_json(path: impl AsRef<Path>) -> Result<Self, TerrainManifestError> {
        let json = fs::read_to_string(path)?;
        Self::from_json_str(&json)
    }

    pub fn save_json(&self, path: impl AsRef<Path>) -> Result<(), TerrainManifestError> {
        let contents = self.to_json_string_pretty()?;
        write_manifest(path.as_ref(), contents.as_bytes())
    }

    pub fn load_ron(path: impl AsRef<Path>) -> Result<Self, TerrainManifestError> {
        let ron = fs::read_to_string(path)?;
        Self::from_ron_str(&ron)
    }

    pub fn save_ron(&self, path: impl AsRef<Path>) -> Result<(), TerrainManifestError> {
        let contents = self.to_ron_string_pretty()?;
        write_manifest(path.as_ref(), contents.as_bytes())
    }

    /// Load either JSON (`.rterrain` default) or RON by inspecting the first
    /// non-whitespace character.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, TerrainManifestError> {
        let contents = fs::read_to_string(path)?;
        if contents.trim_start().starts_with('(') {
            Self::from_ron_str(&contents)
        } else {
            Self::from_json_str(&contents)
        }
    }

    /// Save the canonical JSON form.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), TerrainManifestError> {
        self.save_json(path)
    }

    pub fn is_endless(&self) -> bool {
        self.extent.is_endless()
    }

    /// Number of chunks along one terrain axis.
    pub fn chunks_per_side(&self) -> u32 {
        if !self.chunk_size_m.is_finite() || self.chunk_size_m <= 0.0 {
            return 0;
        }
        (self.size_m / self.chunk_size_m).round().max(0.0) as u32
    }

    /// Samples per chunk edge, excluding halo.
    pub fn samples_per_chunk(&self) -> usize {
        chunk_cells(self.chunk_size_m, self.height_resolution_m)
            .map(|cells| cells + 1)
            .unwrap_or(0)
    }

    /// Highest valid LOD for this asset's chunk sampling.
    pub fn max_lod(&self) -> u8 {
        chunk_cells(self.chunk_size_m, self.height_resolution_m)
            .map(max_lod_for_cells)
            .unwrap_or(0)
    }

    /// Legacy worlds have no region records. They keep the original
    /// procedural whole-grid behavior for old scenes.
    pub fn is_legacy_world(&self) -> bool {
        self.regions.is_empty() && !self.region_model
    }

    pub fn region(&self, uuid: Uuid) -> Option<&TerrainRegionRecord> {
        self.regions.iter().find(|region| region.uuid == uuid)
    }

    pub fn region_mut(&mut self, uuid: Uuid) -> Option<&mut TerrainRegionRecord> {
        self.regions.iter_mut().find(|region| region.uuid == uuid)
    }

    pub fn region_index(&self, uuid: Uuid) -> Option<usize> {
        self.regions.iter().position(|region| region.uuid == uuid)
    }

    pub fn region_by_name(&self, name: &str) -> Option<&TerrainRegionRecord> {
        self.regions.iter().find(|region| region.name == name)
    }

    pub fn default_region(&self) -> Option<&TerrainRegionRecord> {
        self.regions
            .iter()
            .find(|region| region.is_default)
            .or_else(|| self.regions.first())
    }

    pub fn default_region_uuid(&self) -> Option<Uuid> {
        self.default_region().map(|region| region.uuid)
    }

    /// Deterministic UUID for a migrated/default region.
    pub fn deterministic_region_uuid(&self, ordinal: u32) -> Uuid {
        let high = mix_seed(
            self.seed ^ u64::from(self.schema_version),
            (self.size_m.to_bits() as u64) ^ u64::from(ordinal),
        );
        let low = mix_seed(high, 0x52_45_47_49_4F_4E);
        Uuid::from_u128(((high as u128) << 64) | low as u128)
    }

    /// Build the placeholder region created with a new Terrain Root.
    pub fn default_region_record(&self, name: impl Into<String>) -> TerrainRegionRecord {
        let bounds = TerrainRegionBounds::new(0.0, 0.0, self.size_m, self.size_m);
        let mut region = TerrainRegionRecord::new(name, bounds, 0);
        region.uuid = self.deterministic_region_uuid(0);
        region.shape = TerrainRegionShape::Rect;
        region.is_default = true;
        region.layers = self
            .layers
            .iter()
            .enumerate()
            .map(|(index, layer)| TerrainLayerPreset::from_def(index, layer))
            .collect();
        region
    }

    /// Ensure one default region exists and return its UUID. Existing region
    /// layouts are never modified.
    pub fn ensure_default_region(&mut self, name: impl Into<String>) -> Uuid {
        if let Some(uuid) = self.default_region_uuid() {
            return uuid;
        }
        let region = self.default_region_record(name);
        let uuid = region.uuid;
        self.regions.push(region);
        uuid
    }

    /// Replace the empty placeholder default region with the first authored
    /// region. Returns true when a placeholder was removed.
    pub fn replace_empty_default_region(&mut self) -> bool {
        let removable = self.regions.len() == 1
            && self.regions[0].is_default
            && self.regions[0].pages.is_empty();
        if removable {
            self.regions.clear();
        }
        removable
    }

    pub fn all_region_pages(&self) -> impl Iterator<Item = (Uuid, &TerrainRegionPage)> + '_ {
        self.regions
            .iter()
            .flat_map(|region| region.pages.iter().map(move |page| (region.uuid, page)))
    }

    /// First deterministic owner of a logical page, or None when the chunk has
    /// not been authored. Shared boundary chunks can have more than one record;
    /// use [`Self::page_owners`] for the complete set.
    pub fn page_owner(&self, chunk: ChunkCoord, lod: u8) -> Option<Uuid> {
        self.page_owners(chunk, lod).into_iter().next()
    }

    /// Every region that owns a record for a shared logical page.
    pub fn page_owners(&self, chunk: ChunkCoord, lod: u8) -> Vec<Uuid> {
        self.regions
            .iter()
            .filter(|region| region.page(chunk.x, chunk.z, lod).is_some())
            .map(|region| region.uuid)
            .collect()
    }

    pub fn page_owned_by(&self, region: Uuid, chunk: ChunkCoord, lod: u8) -> bool {
        self.region(region)
            .is_some_and(|region| region.page(chunk.x, chunk.z, lod).is_some())
    }

    pub fn chunk_world_bounds(&self, chunk: ChunkCoord) -> TerrainRegionBounds {
        let min_x = chunk.x as f32 * self.chunk_size_m;
        let min_z = chunk.z as f32 * self.chunk_size_m;
        TerrainRegionBounds::new(
            min_x,
            min_z,
            min_x + self.chunk_size_m,
            min_z + self.chunk_size_m,
        )
    }

    pub fn page_record(
        &self,
        region: Uuid,
        chunk: ChunkCoord,
        lod: u8,
    ) -> Option<&TerrainRegionPage> {
        self.region(region)?.page(chunk.x, chunk.z, lod)
    }

    /// Register or update one owned page. The caller is responsible for having
    /// written the page bytes first.
    pub fn register_page(
        &mut self,
        region: Uuid,
        page: TerrainRegionPage,
    ) -> Result<(), TerrainManifestError> {
        let chunk = ChunkCoord::new(page.chunk_x, page.chunk_z);
        if !self.contains_chunk(chunk) {
            return Err(TerrainManifestError::Invalid(format!(
                "Page chunk ({}, {}) is outside the terrain grid.",
                page.chunk_x, page.chunk_z
            )));
        }
        let max_lod = self.max_lod();
        if page.lod > max_lod {
            return Err(TerrainManifestError::Invalid(format!(
                "Page LOD {} exceeds the asset maximum {max_lod}.",
                page.lod
            )));
        }
        let Some(record) = self.region_mut(region) else {
            return Err(TerrainManifestError::Invalid(format!(
                "Region {region} does not exist."
            )));
        };
        if record.pages.len() >= TERRAIN_MAX_REGION_PAGES
            && record.page(page.chunk_x, page.chunk_z, page.lod).is_none()
        {
            return Err(TerrainManifestError::Invalid(format!(
                "Region '{}' exceeds {TERRAIN_MAX_REGION_PAGES} page records.",
                record.name
            )));
        }
        if let Some(existing) = record.page_mut(page.chunk_x, page.chunk_z, page.lod) {
            *existing = page;
        } else {
            record.pages.push(page);
            record
                .pages
                .sort_by_key(|page| (page.chunk_z, page.chunk_x, page.lod));
        }
        Ok(())
    }

    /// Register one physical page against every region whose bounds overlap
    /// the chunk. Adjacent regions share the page bytes; only lightweight page
    /// records are repeated, never the height field itself.
    pub fn register_page_everywhere(
        &mut self,
        page: TerrainRegionPage,
    ) -> Result<Vec<Uuid>, TerrainManifestError> {
        let chunk = ChunkCoord::new(page.chunk_x, page.chunk_z);
        let chunk_bounds = self.chunk_world_bounds(chunk);
        let owners: Vec<Uuid> = self
            .regions
            .iter()
            .filter(|region| {
                region.bounds.overlaps_area(
                    &chunk_bounds,
                    raf_core::terrain::TERRAIN_REGION_BOUNDS_EPSILON,
                )
            })
            .map(|region| region.uuid)
            .collect();
        if owners.is_empty() {
            return Err(TerrainManifestError::Invalid(format!(
                "Page chunk ({}, {}) is not covered by any terrain region.",
                page.chunk_x, page.chunk_z
            )));
        }
        for owner in &owners {
            self.register_page(*owner, page)?;
        }
        Ok(owners)
    }

    pub fn remove_page(
        &mut self,
        region: Uuid,
        chunk: ChunkCoord,
        lod: u8,
    ) -> Option<TerrainRegionPage> {
        let record = self.region_mut(region)?;
        let index = record.pages.iter().position(|page| {
            page.chunk_x == chunk.x && page.chunk_z == chunk.z && page.lod == lod
        })?;
        Some(record.pages.remove(index))
    }

    pub fn remove_region_pages(&mut self, region: Uuid) -> Vec<TerrainRegionPage> {
        self.region_mut(region)
            .map(|record| std::mem::take(&mut record.pages))
            .unwrap_or_default()
    }

    pub fn contains_chunk(&self, chunk: ChunkCoord) -> bool {
        if self.is_endless() {
            return chunk.x.unsigned_abs() <= TERRAIN_ENDLESS_MAX_CHUNK_COORD as u32
                && chunk.z.unsigned_abs() <= TERRAIN_ENDLESS_MAX_CHUNK_COORD as u32;
        }
        let side = self.chunks_per_side() as i32;
        chunk.x >= 0 && chunk.z >= 0 && chunk.x < side && chunk.z < side
    }

    pub fn chunk_center(&self, chunk: ChunkCoord) -> [f32; 2] {
        [
            (chunk.x as f32 + 0.5) * self.chunk_size_m,
            (chunk.z as f32 + 0.5) * self.chunk_size_m,
        ]
    }

    /// Smallest region whose bounds overlap a chunk. Used as the canonical
    /// generator when a boundary chunk is shared by adjacent regions.
    pub fn region_for_chunk(&self, chunk: ChunkCoord) -> Option<&TerrainRegionRecord> {
        let chunk_bounds = self.chunk_world_bounds(chunk);
        self.regions
            .iter()
            .filter(|region| {
                region.bounds.overlaps_area(
                    &chunk_bounds,
                    raf_core::terrain::TERRAIN_REGION_BOUNDS_EPSILON,
                )
            })
            .min_by(|left, right| {
                left.bounds
                    .area()
                    .partial_cmp(&right.bounds.area())
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| left.ordinal.cmp(&right.ordinal))
                    .then_with(|| left.uuid.cmp(&right.uuid))
            })
    }

    /// Reassign every page record to every region whose bounds overlap the
    /// chunk. Boundary chunks are shared by reference; the height field is not
    /// duplicated. Pages outside all regions are returned as orphans.
    pub fn reassign_pages_by_overlap(&mut self) -> Vec<(Uuid, TerrainRegionPage)> {
        let mut existing: BTreeMap<(i32, i32, u8), TerrainRegionPage> = BTreeMap::new();
        for region in &mut self.regions {
            for page in region.pages.drain(..) {
                let key = (page.chunk_x, page.chunk_z, page.lod);
                let replace = existing
                    .get(&key)
                    .map_or(true, |current| page.revision > current.revision);
                if replace {
                    existing.insert(key, page);
                }
            }
        }
        let mut orphaned = Vec::new();
        for ((chunk_x, chunk_z, lod), page) in existing {
            let chunk = ChunkCoord::new(chunk_x, chunk_z);
            let chunk_bounds = self.chunk_world_bounds(chunk);
            let owners: Vec<Uuid> = self
                .regions
                .iter()
                .filter(|region| {
                    region.bounds.overlaps_area(
                        &chunk_bounds,
                        raf_core::terrain::TERRAIN_REGION_BOUNDS_EPSILON,
                    )
                })
                .map(|region| region.uuid)
                .collect();
            if owners.is_empty() {
                orphaned.push((Uuid::nil(), page));
            } else {
                for owner in owners {
                    if let Some(region) = self.region_mut(owner) {
                        region.pages.push(page);
                    }
                }
            }
            let _ = lod;
        }
        for region in &mut self.regions {
            region
                .pages
                .sort_by_key(|page| (page.chunk_z, page.chunk_x, page.lod));
        }
        orphaned
    }

    /// Chunks that have authored pages. Empty legacy manifests return every
    /// chunk so old scenes keep streaming. Empty regions cost zero pages.
    pub fn authored_chunks(&self) -> BTreeSet<ChunkCoord> {
        if !self.is_endless() && (self.is_legacy_world() || self.procedural_surface) {
            let side = self.chunks_per_side() as i32;
            let mut chunks = BTreeSet::new();
            for z in 0..side {
                for x in 0..side {
                    chunks.insert(ChunkCoord::new(x, z));
                }
            }
            return chunks;
        }
        self.regions
            .iter()
            .filter(|region| region.visible)
            .flat_map(|region| {
                region
                    .pages
                    .iter()
                    .map(|page| ChunkCoord::new(page.chunk_x, page.chunk_z))
            })
            .collect()
    }

    pub fn chunk_is_authored(&self, chunk: ChunkCoord) -> bool {
        if !self.is_endless() && (self.is_legacy_world() || self.procedural_surface) {
            return self.contains_chunk(chunk);
        }
        self.regions.iter().any(|region| {
            region.visible
                && region
                    .pages
                    .iter()
                    .any(|page| page.chunk_x == chunk.x && page.chunk_z == chunk.z)
        })
    }

    /// Chunks covered by one region's bounds, clipped to the terrain grid.
    pub fn region_canvas_chunks(&self, region: &TerrainRegionRecord) -> BTreeSet<ChunkCoord> {
        let side = self.chunks_per_side() as i32;
        let mut chunks = BTreeSet::new();
        let chunk_size = self.chunk_size_m;
        if !chunk_size.is_finite() || chunk_size <= 0.0 || !region.visible {
            return chunks;
        }
        let (chunk_min, chunk_max) = if self.is_endless() {
            let limit = TERRAIN_ENDLESS_MAX_CHUNK_COORD;
            (-limit, limit)
        } else {
            if side <= 0 {
                return chunks;
            }
            (0, side - 1)
        };
        let bounds = region.bounds;
        if !bounds.is_finite() || !bounds.is_ordered() {
            return chunks;
        }
        let min = chunk_min as f32;
        let max = chunk_max as f32;
        let start_x = (bounds.min_x / chunk_size).floor().clamp(min, max) as i32;
        let end_x = (bounds.max_x / chunk_size).floor().clamp(min, max) as i32;
        let start_z = (bounds.min_z / chunk_size).floor().clamp(min, max) as i32;
        let end_z = (bounds.max_z / chunk_size).floor().clamp(min, max) as i32;
        for chunk_z in start_z..=end_z {
            for chunk_x in start_x..=end_x {
                let chunk = ChunkCoord::new(chunk_x, chunk_z);
                if bounds.overlaps_area(
                    &self.chunk_world_bounds(chunk),
                    raf_core::terrain::TERRAIN_REGION_BOUNDS_EPSILON,
                ) {
                    chunks.insert(chunk);
                }
            }
        }
        chunks
    }

    /// Chunks that belong to the rendered authored canvas.
    ///
    /// A visible region contributes to the canvas only after it owns at least
    /// one page record, so a brand-new project with an empty region costs zero
    /// pages, render work and collision. Once authored, the whole region
    /// footprint renders and collides as one continuous flat canvas at
    /// `base_height_m`: missing chunks resolve to the flat authoring page
    /// instead of procedural terrain, so sculpting deforms the ground under the
    /// brush instead of materializing isolated square slabs. Page records stay
    /// the authored storage unit; this set never writes them. Legacy and
    /// `procedural_surface` worlds return every chunk.
    pub fn canvas_chunks(&self) -> BTreeSet<ChunkCoord> {
        let side = self.chunks_per_side() as i32;
        let mut chunks = BTreeSet::new();
        if !self.is_endless() && side <= 0 {
            return chunks;
        }
        if !self.is_endless() && (self.is_legacy_world() || self.procedural_surface) {
            for z in 0..side {
                for x in 0..side {
                    chunks.insert(ChunkCoord::new(x, z));
                }
            }
            return chunks;
        }
        for region in self
            .regions
            .iter()
            .filter(|region| region.visible && !region.pages.is_empty())
        {
            chunks.extend(self.region_canvas_chunks(region));
        }
        chunks
    }

    /// Layer definitions used to build or interpret one region's weight pages.
    pub fn region_layer_defs(&self, region: Uuid) -> Vec<TerrainLayerDef> {
        let Some(record) = self.region(region) else {
            return self.layers.clone();
        };
        let defs = record.layer_defs();
        if defs.is_empty() {
            self.layers.clone()
        } else {
            defs
        }
    }

    pub fn layer_presets_from_world_layers(&mut self) {
        if self.layer_presets.is_empty() {
            self.layer_presets = self
                .layers
                .iter()
                .enumerate()
                .map(|(index, layer)| TerrainLayerPreset::from_def(index, layer))
                .collect();
        }
    }

    pub fn validate(&self) -> Result<(), TerrainManifestError> {
        if !(TERRAIN_MANIFEST_MIN_SCHEMA_VERSION..=TERRAIN_MANIFEST_SCHEMA_VERSION)
            .contains(&self.schema_version)
        {
            return Err(TerrainManifestError::Invalid(format!(
                "schema_version {} is not supported; expected {}..={TERRAIN_MANIFEST_SCHEMA_VERSION}.",
                self.schema_version, TERRAIN_MANIFEST_MIN_SCHEMA_VERSION
            )));
        }
        if self.generator_version != TERRAIN_GENERATOR_VERSION {
            return Err(TerrainManifestError::Invalid(format!(
                "generator_version {} is not supported; expected {TERRAIN_GENERATOR_VERSION}.",
                self.generator_version
            )));
        }
        if self.name.chars().count() > 128 {
            return Err(TerrainManifestError::Invalid(
                "name exceeds 128 characters.".to_string(),
            ));
        }
        if !self.size_m.is_finite()
            || !(TERRAIN_MIN_SIZE_M..=TERRAIN_MAX_SIZE_M).contains(&self.size_m)
        {
            return Err(TerrainManifestError::Invalid(format!(
                "size_m must be finite and within {TERRAIN_MIN_SIZE_M}..={TERRAIN_MAX_SIZE_M}."
            )));
        }
        if !self.chunk_size_m.is_finite()
            || !(TERRAIN_MIN_CHUNK_SIZE_M..=TERRAIN_MAX_CHUNK_SIZE_M).contains(&self.chunk_size_m)
        {
            return Err(TerrainManifestError::Invalid(format!(
                "chunk_size_m must be finite and within {TERRAIN_MIN_CHUNK_SIZE_M}..={TERRAIN_MAX_CHUNK_SIZE_M}."
            )));
        }
        let chunks = self.size_m / self.chunk_size_m;
        if (chunks.round() * self.chunk_size_m - self.size_m).abs()
            > 1e-3 * self.chunk_size_m.max(1.0)
        {
            return Err(TerrainManifestError::Invalid(format!(
                "size_m {} is not a multiple of chunk_size_m {}.",
                self.size_m, self.chunk_size_m
            )));
        }
        if chunks < 1.0 || chunks.round() > TERRAIN_MAX_CHUNKS_PER_SIDE as f32 {
            return Err(TerrainManifestError::Invalid(format!(
                "terrain must contain 1..={TERRAIN_MAX_CHUNKS_PER_SIDE} chunks per side."
            )));
        }
        if !self.height_resolution_m.is_finite()
            || !(TERRAIN_MIN_HEIGHT_RESOLUTION_M..=TERRAIN_MAX_HEIGHT_RESOLUTION_M)
                .contains(&self.height_resolution_m)
        {
            return Err(TerrainManifestError::Invalid(format!(
                "height_resolution_m must be finite and within {TERRAIN_MIN_HEIGHT_RESOLUTION_M}..={TERRAIN_MAX_HEIGHT_RESOLUTION_M}."
            )));
        }
        let cells = chunk_cells(self.chunk_size_m, self.height_resolution_m).ok_or_else(|| {
            TerrainManifestError::Invalid(format!(
                "height_resolution_m {} does not divide chunk_size_m {} or exceeds {} samples.",
                self.height_resolution_m, self.chunk_size_m, TERRAIN_MAX_SAMPLES_PER_CHUNK
            ))
        })?;
        if cells + 1 > TERRAIN_MAX_SAMPLES_PER_CHUNK {
            return Err(TerrainManifestError::Invalid(format!(
                "A chunk would contain {} samples; the maximum is {TERRAIN_MAX_SAMPLES_PER_CHUNK}.",
                cells + 1
            )));
        }
        if !self.height_scale_m.is_finite()
            || self.height_scale_m <= 0.0
            || self.height_scale_m > TERRAIN_MAX_HEIGHT_SCALE_M
        {
            return Err(TerrainManifestError::Invalid(format!(
                "height_scale_m must be finite and within 0.0..={TERRAIN_MAX_HEIGHT_SCALE_M}."
            )));
        }
        if !self.base_height_m.is_finite() || self.base_height_m.abs() > 32_768.0 {
            return Err(TerrainManifestError::Invalid(
                "base_height_m must be finite and within ±32768 m.".to_string(),
            ));
        }
        self.generator
            .validate()
            .map_err(TerrainManifestError::Invalid)?;
        if self.layers.len() > TERRAIN_MAX_LAYERS {
            return Err(TerrainManifestError::Invalid(format!(
                "layers exceed the {TERRAIN_MAX_LAYERS}-layer page format limit."
            )));
        }
        if self.auto_rules.len() > TERRAIN_MAX_AUTO_RULES {
            return Err(TerrainManifestError::Invalid(format!(
                "auto_rules exceed the {TERRAIN_MAX_AUTO_RULES}-rule limit."
            )));
        }
        validate_layers(&self.layers, &self.auto_rules).map_err(TerrainManifestError::Invalid)?;
        self.climate
            .validate()
            .map_err(TerrainManifestError::Invalid)?;
        if self.layer_presets.len() > TERRAIN_MAX_LAYERS {
            return Err(TerrainManifestError::Invalid(format!(
                "layer_presets exceed the {TERRAIN_MAX_LAYERS}-layer limit."
            )));
        }
        let mut preset_ids = BTreeSet::new();
        for (index, preset) in self.layer_presets.iter().enumerate() {
            preset
                .validate(index, "Layer preset")
                .map_err(TerrainManifestError::Invalid)?;
            if !preset.id.trim().is_empty() && !preset_ids.insert(preset.id.clone()) {
                return Err(TerrainManifestError::Invalid(format!(
                    "layer_presets duplicate id '{}'.",
                    preset.id
                )));
            }
        }
        if self.regions.len() > TERRAIN_MAX_REGIONS {
            return Err(TerrainManifestError::Invalid(format!(
                "regions exceed the {TERRAIN_MAX_REGIONS}-region limit."
            )));
        }
        if !self.regions.is_empty() {
            validate_region_layout_for_extent(&self.regions, self.size_m, self.extent)
                .map_err(TerrainManifestError::Invalid)?;
            let max_lod = self.max_lod();
            let mut page_checksums: BTreeMap<(i32, i32, u8), (u32, Option<u32>)> = BTreeMap::new();
            for region in &self.regions {
                for page in &region.pages {
                    let chunk = ChunkCoord::new(page.chunk_x, page.chunk_z);
                    if !self.contains_chunk(chunk) {
                        return Err(TerrainManifestError::Invalid(format!(
                            "Region '{}' owns page ({}, {}) outside the chunk grid.",
                            region.name, page.chunk_x, page.chunk_z
                        )));
                    }
                    if page.lod > max_lod {
                        return Err(TerrainManifestError::Invalid(format!(
                            "Region '{}' owns LOD {} but the asset maximum is {max_lod}.",
                            region.name, page.lod
                        )));
                    }
                    let chunk_bounds = self.chunk_world_bounds(chunk);
                    if !region.bounds.overlaps_area(
                        &chunk_bounds,
                        raf_core::terrain::TERRAIN_REGION_BOUNDS_EPSILON,
                    ) {
                        return Err(TerrainManifestError::Invalid(format!(
                            "Region '{}' owns page ({}, {}) that does not overlap its bounds.",
                            region.name, page.chunk_x, page.chunk_z
                        )));
                    }
                    let key = (page.chunk_x, page.chunk_z, page.lod);
                    let checksums = (page.height_checksum, page.layer_checksum);
                    if let Some(existing) = page_checksums.get(&key) {
                        if *existing != checksums {
                            return Err(TerrainManifestError::Invalid(format!(
                                "Shared page ({}, {}) lod {} has inconsistent checksums across regions.",
                                page.chunk_x, page.chunk_z, page.lod
                            )));
                        }
                    } else {
                        page_checksums.insert(key, checksums);
                    }
                }
            }
        }
        Ok(())
    }
}

fn write_manifest(path: &Path, contents: &[u8]) -> Result<(), TerrainManifestError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(path, contents)?;
    Ok(())
}
