//! Deterministic CPU terrain sampling shared by commands, maps and diagnostics.
//!
//! Resolution order matches the runtime canvas: authored on-disk pages win;
//! missing pages in a bounded region-model world resolve to the flat base
//! canvas; legacy, procedural-surface and Endless worlds fall back to the
//! deterministic generator (with optional per-region generator overrides).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use raf_core::terrain::{
    region_at, ChunkCoord, TerrainGenerator, TerrainLayerDef, TerrainRegionRecord,
    TERRAIN_PAGE_HALO,
};
use uuid::Uuid;

use super::disk::{read_baked_height_page, read_baked_layer_page, terrain_chunks_dir};
use super::io::{height_page_path, layer_page_path};
use super::manifest::TerrainManifest;
use super::page::{
    build_flat_height_page, TerrainHeightPage, TerrainLayerPage, TerrainPageError,
};
use super::stream::TerrainPageKey;
use super::TerrainPageDisk;

/// Which surface source a sample or raycast should consult.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerrainSampleSource {
    /// Authored page, else flat canvas or generated fallback.
    Auto,
    /// Authored on-disk page only.
    Disk,
    /// Deterministic procedural generator (ignores pages).
    Generated,
    /// Flat base-height canvas.
    Flat,
}

impl TerrainSampleSource {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" | "" => Ok(Self::Auto),
            "disk" | "page" | "pages" | "file" | "authored" => Ok(Self::Disk),
            "generated" | "generate" | "procedural" | "generator" => Ok(Self::Generated),
            "flat" | "canvas" | "plane" => Ok(Self::Flat),
            other => Err(format!(
                "Unknown terrain source '{other}'. Use auto, disk, generated or flat."
            )),
        }
    }
}

/// Terrain-local surface sample with provenance.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalTerrainSample {
    pub x: f32,
    pub z: f32,
    pub lod: u8,
    pub chunk: ChunkCoord,
    pub height_m: f32,
    pub normal: [f32; 3],
    pub slope_degrees: f32,
    /// "page", "flat" or "generated".
    pub source: &'static str,
    pub region: Option<Uuid>,
    pub layer_index: Option<usize>,
    pub layer_weights: Vec<f32>,
    pub layer_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct PageKey {
    x: i32,
    z: i32,
    lod: u8,
    kind: u8,
    region: Uuid,
}

impl PageKey {
    fn new(chunk: ChunkCoord, lod: u8, kind: u8, region: Option<Uuid>) -> Self {
        Self {
            x: chunk.x,
            z: chunk.z,
            lod,
            kind,
            region: region.unwrap_or_else(Uuid::nil),
        }
    }
}

/// Cached manifest-backed sampler. One instance may be reused for maps, stats,
/// site searches and cross-sections without re-reading pages per sample.
pub struct TerrainSampler {
    manifest: TerrainManifest,
    manifest_path: PathBuf,
    chunks_dir: PathBuf,
    disk_checked: BTreeSet<(i32, i32, u8)>,
    disk_layers_checked: BTreeSet<(i32, i32, u8)>,
    disk_heights: BTreeMap<(i32, i32, u8), Arc<TerrainHeightPage>>,
    disk_layers: BTreeMap<(i32, i32, u8), Arc<TerrainLayerPage>>,
    pages: BTreeMap<PageKey, Arc<TerrainHeightPage>>,
    layers: BTreeMap<PageKey, Option<Arc<TerrainLayerPage>>>,
    /// Chunk footprint of the active authored canvas (bounded region-model
    /// worlds only). Mirrors `TerrainManifest::canvas_chunks`: a region joins
    /// the canvas once it owns at least one page record.
    flat_canvas_chunks: BTreeSet<ChunkCoord>,
}

impl TerrainSampler {
    pub fn from_manifest_path(manifest_path: impl AsRef<Path>) -> Result<Self, String> {
        let manifest_path = manifest_path.as_ref().to_path_buf();
        let manifest = TerrainManifest::load(&manifest_path)
            .map_err(|error| format!("Cannot load terrain manifest: {error}"))?;
        Ok(Self::new(manifest, manifest_path))
    }

    pub fn new(manifest: TerrainManifest, manifest_path: impl AsRef<Path>) -> Self {
        let manifest_path = manifest_path.as_ref().to_path_buf();
        let chunks_dir = terrain_chunks_dir(&manifest_path);
        let flat_canvas_chunks = if !manifest.is_endless()
            && !manifest.is_legacy_world()
            && !manifest.procedural_surface
        {
            manifest.canvas_chunks()
        } else {
            BTreeSet::new()
        };
        Self {
            manifest,
            manifest_path,
            chunks_dir,
            disk_checked: BTreeSet::new(),
            disk_layers_checked: BTreeSet::new(),
            disk_heights: BTreeMap::new(),
            disk_layers: BTreeMap::new(),
            pages: BTreeMap::new(),
            layers: BTreeMap::new(),
            flat_canvas_chunks,
        }
    }

    pub fn manifest(&self) -> &TerrainManifest {
        &self.manifest
    }

    pub fn manifest_path(&self) -> &Path {
        &self.manifest_path
    }

    pub fn chunks_dir(&self) -> &Path {
        &self.chunks_dir
    }

    pub fn is_flat_canvas(&self) -> bool {
        !self.manifest.is_endless()
            && !self.manifest.is_legacy_world()
            && !self.manifest.procedural_surface
    }

    /// Visible region whose bounds cover a terrain-local point.
    pub fn region_bounds_owner(&self, x: f32, z: f32) -> Option<&TerrainRegionRecord> {
        self.manifest
            .regions
            .iter()
            .filter(|region| region.visible && region.bounds.contains_point(x, z))
            .min_by(|left, right| {
                left.bounds
                    .area()
                    .partial_cmp(&right.bounds.area())
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| left.uuid.cmp(&right.uuid))
            })
    }

    /// Region that owns the active flat canvas at a point. Empty regions do
    /// not contribute canvas until they own at least one page record, matching
    /// the runtime streamer mask.
    fn flat_canvas_owner(&self, x: f32, z: f32) -> Option<TerrainRegionRecord> {
        let point_region = region_at(&self.manifest.regions, x, z).cloned();
        if let Some(region) = point_region.filter(|region| !region.pages.is_empty()) {
            return Some(region);
        }
        self.manifest
            .regions
            .iter()
            .filter(|region| {
                region.visible
                    && !region.pages.is_empty()
                    && region.bounds.contains_point(x, z)
            })
            .min_by(|left, right| {
                left.bounds
                    .area()
                    .partial_cmp(&right.bounds.area())
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| left.uuid.cmp(&right.uuid))
            })
            .cloned()
    }

    /// True when the point's chunk belongs to the active authored canvas.
    pub fn chunk_in_flat_canvas(&self, chunk: ChunkCoord) -> bool {
        self.is_flat_canvas() && self.flat_canvas_chunks.contains(&chunk)
    }

    fn disk_page(&mut self, chunk: ChunkCoord, lod: u8) -> Result<Option<Arc<TerrainHeightPage>>, String> {
        let key = (chunk.x, chunk.z, lod);
        if !self.disk_checked.contains(&key) {
            self.disk_checked.insert(key);
            let path = height_page_path(&self.chunks_dir, chunk, lod);
            if path.is_file() {
                let page = read_baked_height_page(&self.chunks_dir, chunk, lod).map_err(|error| {
                    format!("Cannot read height page '{}': {error}", path.display())
                })?;
                self.disk_heights.insert(key, Arc::new(page));
            }
        }
        Ok(self.disk_heights.get(&key).cloned())
    }

    fn disk_layer_page(&mut self, chunk: ChunkCoord, lod: u8) -> Option<Arc<TerrainLayerPage>> {
        let key = (chunk.x, chunk.z, lod);
        if !self.disk_layers_checked.contains(&key) {
            self.disk_layers_checked.insert(key);
            let path = layer_page_path(&self.chunks_dir, chunk, lod);
            if path.is_file() {
                if let Ok(page) = read_baked_layer_page(&self.chunks_dir, chunk, lod) {
                    self.disk_layers.insert(key, Arc::new(page));
                }
            }
        }
        self.disk_layers.get(&key).cloned()
    }

    fn flat_page(&mut self, chunk: ChunkCoord, lod: u8) -> Result<Arc<TerrainHeightPage>, String> {
        let key = PageKey::new(chunk, lod, 1, None);
        if let Some(page) = self.pages.get(&key) {
            return Ok(Arc::clone(page));
        }
        let page = build_flat_height_page(
            chunk,
            lod,
            self.manifest.chunk_size_m,
            self.manifest.height_resolution_m,
            self.manifest.base_height_m,
            self.manifest.height_scale_m,
            TERRAIN_PAGE_HALO,
        )
        .map_err(|error| error.to_string())?;
        let page = Arc::new(page);
        self.pages.insert(key, Arc::clone(&page));
        Ok(page)
    }

    fn generated_page(
        &mut self,
        chunk: ChunkCoord,
        lod: u8,
        region: Option<&TerrainRegionRecord>,
    ) -> Result<Arc<TerrainHeightPage>, String> {
        if lod > self.manifest.max_lod() {
            return Err(format!(
                "lod {lod} exceeds the available maximum {}.",
                self.manifest.max_lod()
            ));
        }
        let region_uuid = region.map(|region| region.uuid);
        let key = PageKey::new(chunk, lod, 2, region_uuid);
        if let Some(page) = self.pages.get(&key) {
            return Ok(Arc::clone(page));
        }
        let (seed, params) = match region {
            Some(region) => (
                region.effective_seed(self.manifest.seed),
                region.generator_for(&self.manifest.generator),
            ),
            None => (self.manifest.seed, self.manifest.generator),
        };
        let generator = TerrainGenerator::new(
            seed,
            params,
            self.manifest.base_height_m,
            self.manifest.height_scale_m,
        )?;
        let field = generator
            .generate_chunk_lod(
                chunk,
                self.manifest.chunk_size_m,
                self.manifest.height_resolution_m,
                lod,
                TERRAIN_PAGE_HALO,
            )
            .map_err(|error| error.to_string())?;
        let page = TerrainHeightPage::from_field(chunk, lod, TERRAIN_PAGE_HALO, &field)
            .map_err(|error: TerrainPageError| error.to_string())?;
        let page = Arc::new(page);
        self.pages.insert(key, Arc::clone(&page));
        Ok(page)
    }

    fn page_layers(
        &mut self,
        chunk: ChunkCoord,
        lod: u8,
        kind: u8,
        height_page: &Arc<TerrainHeightPage>,
    ) -> Option<Arc<TerrainLayerPage>> {
        // The runtime renderer binds one terrain-node layer stack for every
        // chunk. Generated and sampled layer pages therefore mirror
        // `manifest.layers`; disk layer pages are accepted only with the same
        // layer count, exactly like `RuntimeTerrainPageLoader`.
        let key = PageKey::new(chunk, lod, kind, None);
        if let Some(cached) = self.layers.get(&key) {
            return cached.clone();
        }
        let defs: Vec<TerrainLayerDef> = self.manifest.layers.clone();
        if defs.is_empty() {
            self.layers.insert(key, None);
            return None;
        }
        let mut result = None;
        if kind == 0 {
            if let Some(page) = self.disk_layer_page(chunk, lod) {
                if page.layer_count as usize == defs.len() {
                    result = Some(page);
                }
            }
        }
        let page = result.or_else(|| {
            TerrainLayerPage::from_height_page(height_page, &defs, &self.manifest.auto_rules)
                .ok()
                .map(Arc::new)
        });
        self.layers.insert(key, page.clone());
        page
    }

    /// Sample one terrain-local XZ point with the requested source policy.
    pub fn sample(
        &mut self,
        x: f32,
        z: f32,
        lod: u8,
        source: TerrainSampleSource,
    ) -> Result<Option<LocalTerrainSample>, String> {
        if !x.is_finite() || !z.is_finite() {
            return Ok(None);
        }
        if lod > self.manifest.max_lod() {
            return Err(format!(
                "lod {lod} exceeds the available maximum {}.",
                self.manifest.max_lod()
            ));
        }
        let chunk = ChunkCoord::from_world(
            x,
            z,
            self.manifest.chunk_size_m,
            [0.0, 0.0],
        );
        if !self.manifest.contains_chunk(chunk) {
            return Ok(None);
        }
        let flat_canvas = self.is_flat_canvas();
        let canvas_chunk = flat_canvas && self.flat_canvas_chunks.contains(&chunk);
        let point_region = region_at(&self.manifest.regions, x, z).cloned();
        let canvas_region = if flat_canvas {
            self.flat_canvas_owner(x, z)
        } else {
            point_region.clone()
        };
        // Procedural pages are generated per chunk with the canonical
        // overlapping region chosen by the manifest (smallest bounds area,
        // then ordinal, then UUID), matching the runtime loader.
        let chunk_region = self.manifest.region_for_chunk(chunk).cloned();

        // Empty authored regions own no pages and cost no render/collision work.
        // Auto and Flat mirror that mask; explicit Disk/Generated remain
        // diagnostics that can inspect files or procedural output directly.
        if flat_canvas
            && matches!(
                source,
                TerrainSampleSource::Auto | TerrainSampleSource::Flat
            )
            && !canvas_chunk
        {
            return Ok(None);
        }

        let disk = self.disk_page(chunk, lod)?;
        let (height_page, _region_use, region_owner, page_source, kind) = match source {
            TerrainSampleSource::Disk => {
                let Some(page) = disk else {
                    return Ok(None);
                };
                let region = if flat_canvas {
                    canvas_region.clone().or(chunk_region.clone())
                } else {
                    point_region.clone().or(chunk_region.clone())
                };
                (page, region.clone(), region, "page", 0u8)
            }
            TerrainSampleSource::Auto => {
                if let Some(page) = disk {
                    let region = canvas_region.clone().or(chunk_region.clone());
                    (page, region.clone(), region, "page", 0u8)
                } else if flat_canvas {
                    let region = canvas_region.clone();
                    let page = self.flat_page(chunk, lod)?;
                    (page, region.clone(), region, "flat", 1u8)
                } else {
                    let page = self.generated_page(chunk, lod, chunk_region.as_ref())?;
                    (
                        page,
                        chunk_region.clone(),
                        point_region.clone().or(chunk_region.clone()),
                        "generated",
                        2u8,
                    )
                }
            }
            TerrainSampleSource::Generated => {
                let page = self.generated_page(chunk, lod, chunk_region.as_ref())?;
                (
                    page,
                    chunk_region.clone(),
                    point_region.clone().or(chunk_region.clone()),
                    "generated",
                    2u8,
                )
            }
            TerrainSampleSource::Flat => {
                let region = if flat_canvas {
                    canvas_region.clone()
                } else {
                    point_region.clone().or(chunk_region.clone())
                };
                let page = self.flat_page(chunk, lod)?;
                (page, region.clone(), region, "flat", 1u8)
            }
        };

        let field = height_page
            .to_height_field()
            .map_err(|error| error.to_string())?;
        let surface = field.sample_surface(x, z);
        let layer_page = self.page_layers(chunk, lod, kind, &height_page);
        let (layer_index, layer_weights, layer_count) = if let Some(layer_page) = layer_page {
            let grid = layer_page.grid();
            let gx = ((x - layer_page.origin_x) / layer_page.step_m)
                .round()
                .clamp(0.0, (grid.saturating_sub(1)) as f32) as usize;
            let gz = ((z - layer_page.origin_z) / layer_page.step_m)
                .round()
                .clamp(0.0, (grid.saturating_sub(1)) as f32) as usize;
            let weights = layer_page.weights_at(gx, gz).unwrap_or_default();
            let index = weights
                .iter()
                .enumerate()
                .max_by(|left, right| {
                    left.1
                        .partial_cmp(right.1)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| right.0.cmp(left.0))
                })
                .map(|(index, _)| index);
            (index, weights, layer_page.layer_count as usize)
        } else {
            (None, Vec::new(), 0)
        };
        Ok(Some(LocalTerrainSample {
            x,
            z,
            lod,
            chunk,
            height_m: surface.height_m,
            normal: surface.normal,
            slope_degrees: surface.slope_degrees,
            source: page_source,
            region: region_owner.map(|region| region.uuid),
            layer_index,
            layer_weights,
            layer_count,
        }))
    }

    /// Convenience height-only query.
    pub fn height_at(
        &mut self,
        x: f32,
        z: f32,
        lod: u8,
        source: TerrainSampleSource,
    ) -> Result<Option<f32>, String> {
        Ok(self.sample(x, z, lod, source)?.map(|sample| sample.height_m))
    }

    /// World layer stack bound by the runtime renderer. Region stacks remain
    /// authoring data and are not bound per chunk by the active renderer.
    pub fn layer_defs_at(&self, _x: f32, _z: f32) -> Vec<TerrainLayerDef> {
        self.manifest.layers.clone()
    }

}

/// Read one page from a temporary cache without holding it. Useful for batch
/// callers that already own a `TerrainPageDisk`.
pub fn read_page_direct(
    disk: &TerrainPageDisk,
    key: TerrainPageKey,
) -> Result<Option<Arc<TerrainHeightPage>>, String> {
    disk.try_read_height(key).map_err(|error| error.to_string())
}