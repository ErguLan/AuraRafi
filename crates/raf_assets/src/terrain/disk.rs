//! On-disk `RTH1`/`RTW1` page cache and loaders.
//!
//! Pages live next to the `.rterrain` document in a `chunks/` directory. The
//! cache validates the header and checksum of every decoded page, keeps the
//! most recently used pages in memory, and writes baked/edited pages through
//! the project's atomic write helper.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use raf_core::terrain::{ChunkCoord, TerrainLayerDef};

use super::edit::{paint_layer_page, sculpt_height_page, TerrainEditError, TerrainSculptStroke};
use super::io::{
    height_page_path, layer_page_path, read_height_page, read_layer_page, write_height_page,
    write_layer_page, TerrainPageIoError,
};
use super::manifest::{TerrainManifest, TerrainManifestError};
use super::page::{
    TerrainHeightPage, TerrainLayerPage, TerrainPageBuilder, TerrainPageError,
    TERRAIN_HEIGHT_PAGE_HEADER_BYTES, TERRAIN_LAYER_PAGE_HEADER_BYTES, TERRAIN_MAX_PAGE_BYTES,
};
use super::stream::{TerrainPageData, TerrainPageKey, TerrainPageLoader};

/// Directory that stores baked chunk pages beside an `.rterrain` document.
pub const TERRAIN_CHUNKS_DIR: &str = "chunks";
/// Default in-memory page cache size.
pub const TERRAIN_DISK_DEFAULT_CACHED_PAGES: usize = 512;
/// Default in-memory page cache byte budget.
pub const TERRAIN_DISK_DEFAULT_CACHED_BYTES: usize = 64 * 1024 * 1024;
/// Default maximum number of pages written by one bake operation.
pub const TERRAIN_DISK_DEFAULT_BAKE_PAGE_LIMIT: usize = 100_000;
/// Maximum remembered missing page keys per page kind.
pub const TERRAIN_DISK_MAX_MISSING_KEYS: usize = 4096;

/// Chunk page directory for a terrain document.
pub fn terrain_chunks_dir(manifest_path: impl AsRef<Path>) -> PathBuf {
    manifest_path
        .as_ref()
        .parent()
        .map(|parent| parent.join(TERRAIN_CHUNKS_DIR))
        .unwrap_or_else(|| PathBuf::from(TERRAIN_CHUNKS_DIR))
}

/// In-memory cache limits for [`TerrainPageDisk`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerrainDiskConfig {
    pub max_cached_pages: usize,
    pub max_cached_bytes: usize,
}

impl Default for TerrainDiskConfig {
    fn default() -> Self {
        Self {
            max_cached_pages: TERRAIN_DISK_DEFAULT_CACHED_PAGES,
            max_cached_bytes: TERRAIN_DISK_DEFAULT_CACHED_BYTES,
        }
    }
}

impl TerrainDiskConfig {
    fn normalized(self) -> Self {
        Self {
            max_cached_pages: self.max_cached_pages.max(1),
            max_cached_bytes: self.max_cached_bytes.max(1024),
        }
    }
}

/// Disk cache and I/O counters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerrainDiskStats {
    pub hits: u64,
    pub misses: u64,
    pub errors: u64,
    pub evictions: u64,
    pub bytes_read: u64,
    pub bytes_written: u64,
    pub cached_height_pages: usize,
    pub cached_layer_pages: usize,
    pub cached_bytes: usize,
}

impl TerrainDiskStats {
    pub fn cached_pages(&self) -> usize {
        self.cached_height_pages + self.cached_layer_pages
    }
}

#[derive(Default)]
struct DiskState {
    heights: BTreeMap<TerrainPageKey, Arc<TerrainHeightPage>>,
    layers: BTreeMap<TerrainPageKey, Arc<TerrainLayerPage>>,
    missing_heights: BTreeSet<TerrainPageKey>,
    missing_layers: BTreeSet<TerrainPageKey>,
    height_bytes: usize,
    layer_bytes: usize,
    stats: TerrainDiskStats,
}

impl DiskState {
    fn refresh_cache_stats(&mut self) {
        self.stats.cached_height_pages = self.heights.len();
        self.stats.cached_layer_pages = self.layers.len();
        self.stats.cached_bytes = self.height_bytes + self.layer_bytes;
    }
}

/// Cache-backed page store rooted at a `chunks/` directory.
///
/// `TerrainPageDisk` is `Send + Sync`; worker threads and the fixed tick can
/// share one store without a page allocation per lookup. Cached pages are
/// returned as `Arc`s.
pub struct TerrainPageDisk {
    root: PathBuf,
    config: TerrainDiskConfig,
    state: Mutex<DiskState>,
}

impl fmt::Debug for TerrainPageDisk {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TerrainPageDisk")
            .field("root", &self.root)
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl TerrainPageDisk {
    pub fn new(root: impl Into<PathBuf>, config: TerrainDiskConfig) -> Self {
        Self {
            root: root.into(),
            config: config.normalized(),
            state: Mutex::new(DiskState::default()),
        }
    }

    /// Build a store for `<manifest parent>/chunks`.
    pub fn from_manifest(manifest_path: impl AsRef<Path>, config: TerrainDiskConfig) -> Self {
        Self::new(terrain_chunks_dir(manifest_path), config)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn config(&self) -> TerrainDiskConfig {
        self.config
    }

    pub fn height_path(&self, key: TerrainPageKey) -> PathBuf {
        height_page_path(&self.root, key.chunk, key.lod)
    }

    pub fn layer_path(&self, key: TerrainPageKey) -> PathBuf {
        layer_page_path(&self.root, key.chunk, key.lod)
    }

    pub fn stats(&self) -> TerrainDiskStats {
        let Ok(mut state) = self.state.lock() else {
            return TerrainDiskStats::default();
        };
        state.refresh_cache_stats();
        state.stats.clone()
    }

    /// Remove both cached representations for a key.
    pub fn invalidate(&self, key: TerrainPageKey) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if let Some(page) = state.heights.remove(&key) {
            state.height_bytes = state.height_bytes.saturating_sub(page.resident_bytes());
        }
        if let Some(page) = state.layers.remove(&key) {
            state.layer_bytes = state.layer_bytes.saturating_sub(page.resident_bytes());
        }
        state.missing_heights.remove(&key);
        state.missing_layers.remove(&key);
        state.refresh_cache_stats();
    }

    /// Forget negative cache entries so newly baked files are discovered.
    pub fn clear_missing(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.missing_heights.clear();
            state.missing_layers.clear();
        }
    }

    /// Remove only the layer-weight cache entry for a key.
    pub fn invalidate_layer(&self, key: TerrainPageKey) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if let Some(page) = state.layers.remove(&key) {
            state.layer_bytes = state.layer_bytes.saturating_sub(page.resident_bytes());
        }
        state.missing_layers.remove(&key);
        state.refresh_cache_stats();
    }

    /// Drop the cached layer-weight pages of one chunk across all LODs.
    ///
    /// Paint edits layer pages only. Height entries stay cached so an authored
    /// height whose atomic write is still queued is not replaced by the older
    /// on-disk surface during the reload.
    pub fn invalidate_layers(&self, chunk: ChunkCoord) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let layer_keys: Vec<TerrainPageKey> = state
            .layers
            .keys()
            .filter(|key| key.chunk == chunk)
            .copied()
            .collect();
        for key in layer_keys {
            if let Some(page) = state.layers.remove(&key) {
                state.layer_bytes = state.layer_bytes.saturating_sub(page.resident_bytes());
            }
        }
        state.missing_layers.retain(|key| key.chunk != chunk);
        state.refresh_cache_stats();
    }

    /// Store an already-built height page in the cache without writing disk.
    ///
    /// Interactive strokes publish their in-memory page immediately while the
    /// atomic file write is queued on a worker. Keeping the disk cache coherent
    /// with that page prevents a later reload from resurrecting the old one.
    pub fn insert_height(&self, page: &TerrainHeightPage) {
        self.insert_shared_height(Arc::new(page.clone()));
    }

    /// Share the immutable height data between preview and disk residency.
    pub fn insert_shared_height(&self, page: Arc<TerrainHeightPage>) {
        let key = TerrainPageKey::new(page.chunk, page.lod);
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        state.missing_heights.remove(&key);
        if let Some(previous) = state.heights.insert(key, Arc::clone(&page)) {
            state.height_bytes = state.height_bytes.saturating_sub(previous.resident_bytes());
        }
        state.height_bytes = state.height_bytes.saturating_add(page.resident_bytes());
        Self::evict_if_needed(&mut state, self.config);
        state.refresh_cache_stats();
    }

    /// Load a height page from cache or disk. `Ok(None)` means the file does
    /// not exist; malformed files return an error after checksum validation.
    pub fn try_read_height(
        &self,
        key: TerrainPageKey,
    ) -> Result<Option<Arc<TerrainHeightPage>>, TerrainPageIoError> {
        {
            let Ok(mut state) = self.state.lock() else {
                return Err(TerrainPageIoError::Write(
                    "terrain disk cache mutex is poisoned".to_string(),
                ));
            };
            let cached = state.heights.get(&key).cloned();
            if let Some(page) = cached {
                state.stats.hits = state.stats.hits.saturating_add(1);
                return Ok(Some(page));
            }
            if state.missing_heights.contains(&key) {
                return Ok(None);
            }
        }
        self.record_miss();
        let path = self.height_path(key);
        let bytes = match read_page_bytes(&path, TERRAIN_HEIGHT_PAGE_HEADER_BYTES) {
            Ok(bytes) => bytes,
            Err(ReadOutcome::Missing) => {
                self.remember_missing_height(key);
                return Ok(None);
            }
            Err(ReadOutcome::Error(error)) => {
                self.record_error();
                return Err(error);
            }
        };
        let page = match TerrainHeightPage::from_bytes(&bytes) {
            Ok(page) => page,
            Err(error) => {
                self.record_error();
                return Err(TerrainPageIoError::Page(error));
            }
        };
        if page.chunk != key.chunk || page.lod != key.lod {
            self.record_error();
            return Err(TerrainPageIoError::Page(TerrainPageError::Invalid(
                format!(
                    "file '{}' contains chunk ({}, {}) lod {}, expected ({}, {}) lod {}.",
                    path.display(),
                    page.chunk.x,
                    page.chunk.z,
                    page.lod,
                    key.chunk.x,
                    key.chunk.z,
                    key.lod
                ),
            )));
        }
        let page = Arc::new(page);
        let bytes = bytes.len() as u64;
        let Ok(mut state) = self.state.lock() else {
            return Err(TerrainPageIoError::Write(
                "terrain disk cache mutex is poisoned".to_string(),
            ));
        };
        state.stats.bytes_read = state.stats.bytes_read.saturating_add(bytes);
        state.height_bytes = state.height_bytes.saturating_add(page.resident_bytes());
        state.heights.insert(key, Arc::clone(&page));
        Self::evict_if_needed(&mut state, self.config);
        state.refresh_cache_stats();
        Ok(Some(page))
    }

    /// Load a layer-weight page from cache or disk.
    pub fn try_read_layer(
        &self,
        key: TerrainPageKey,
    ) -> Result<Option<Arc<TerrainLayerPage>>, TerrainPageIoError> {
        {
            let Ok(mut state) = self.state.lock() else {
                return Err(TerrainPageIoError::Write(
                    "terrain disk cache mutex is poisoned".to_string(),
                ));
            };
            let cached = state.layers.get(&key).cloned();
            if let Some(page) = cached {
                state.stats.hits = state.stats.hits.saturating_add(1);
                return Ok(Some(page));
            }
            if state.missing_layers.contains(&key) {
                return Ok(None);
            }
        }
        self.record_miss();
        let path = self.layer_path(key);
        let bytes = match read_page_bytes(&path, TERRAIN_LAYER_PAGE_HEADER_BYTES) {
            Ok(bytes) => bytes,
            Err(ReadOutcome::Missing) => {
                self.remember_missing_layer(key);
                return Ok(None);
            }
            Err(ReadOutcome::Error(error)) => {
                self.record_error();
                return Err(error);
            }
        };
        let page = match TerrainLayerPage::from_bytes(&bytes) {
            Ok(page) => page,
            Err(error) => {
                self.record_error();
                return Err(TerrainPageIoError::Page(error));
            }
        };
        if page.chunk != key.chunk || page.lod != key.lod {
            self.record_error();
            return Err(TerrainPageIoError::Page(TerrainPageError::Invalid(
                format!(
                    "file '{}' contains chunk ({}, {}) lod {}, expected ({}, {}) lod {}.",
                    path.display(),
                    page.chunk.x,
                    page.chunk.z,
                    page.lod,
                    key.chunk.x,
                    key.chunk.z,
                    key.lod
                ),
            )));
        }
        let page = Arc::new(page);
        let bytes = bytes.len() as u64;
        let Ok(mut state) = self.state.lock() else {
            return Err(TerrainPageIoError::Write(
                "terrain disk cache mutex is poisoned".to_string(),
            ));
        };
        state.stats.bytes_read = state.stats.bytes_read.saturating_add(bytes);
        state.layer_bytes = state.layer_bytes.saturating_add(page.resident_bytes());
        state.layers.insert(key, Arc::clone(&page));
        Self::evict_if_needed(&mut state, self.config);
        state.refresh_cache_stats();
        Ok(Some(page))
    }

    /// Encode and atomically write one height page, then update the cache.
    pub fn store_height(&self, page: &TerrainHeightPage) -> Result<usize, TerrainPageIoError> {
        let key = TerrainPageKey::new(page.chunk, page.lod);
        let path = self.height_path(key);
        let bytes = page.to_bytes()?;
        crate::asset_paths::write_atomic(&path, &bytes).map_err(TerrainPageIoError::Write)?;
        let bytes = bytes.len();
        let page = Arc::new(page.clone());
        let Ok(mut state) = self.state.lock() else {
            return Err(TerrainPageIoError::Write(
                "terrain disk cache mutex is poisoned".to_string(),
            ));
        };
        state.missing_heights.remove(&key);
        if let Some(previous) = state.heights.insert(key, Arc::clone(&page)) {
            state.height_bytes = state.height_bytes.saturating_sub(previous.resident_bytes());
        }
        state.height_bytes = state.height_bytes.saturating_add(page.resident_bytes());
        state.stats.bytes_written = state.stats.bytes_written.saturating_add(bytes as u64);
        Self::evict_if_needed(&mut state, self.config);
        state.refresh_cache_stats();
        Ok(bytes)
    }

    /// Encode and atomically write one layer page, then update the cache.
    pub fn store_layer(&self, page: &TerrainLayerPage) -> Result<usize, TerrainPageIoError> {
        let key = TerrainPageKey::new(page.chunk, page.lod);
        let path = self.layer_path(key);
        let bytes = page.to_bytes()?;
        crate::asset_paths::write_atomic(&path, &bytes).map_err(TerrainPageIoError::Write)?;
        let bytes = bytes.len();
        let page = Arc::new(page.clone());
        let Ok(mut state) = self.state.lock() else {
            return Err(TerrainPageIoError::Write(
                "terrain disk cache mutex is poisoned".to_string(),
            ));
        };
        state.missing_layers.remove(&key);
        if let Some(previous) = state.layers.insert(key, Arc::clone(&page)) {
            state.layer_bytes = state.layer_bytes.saturating_sub(previous.resident_bytes());
        }
        state.layer_bytes = state.layer_bytes.saturating_add(page.resident_bytes());
        state.stats.bytes_written = state.stats.bytes_written.saturating_add(bytes as u64);
        Self::evict_if_needed(&mut state, self.config);
        state.refresh_cache_stats();
        Ok(bytes)
    }

    /// Sculpt a height page, then write it atomically and refresh the cache.
    pub fn sculpt_height(
        &self,
        key: TerrainPageKey,
        stroke: &TerrainSculptStroke,
    ) -> Result<usize, TerrainPageIoError> {
        let Some(cached) = self.try_read_height(key)? else {
            return Err(TerrainPageIoError::Write(format!(
                "height page ({}, {}) lod {} does not exist on disk; bake it first.",
                key.chunk.x, key.chunk.z, key.lod
            )));
        };
        let mut page = cached.as_ref().clone();
        let edited = sculpt_height_page(&mut page, stroke).map_err(TerrainPageIoError::Page)?;
        self.store_height(&page)?;
        Ok(edited)
    }

    /// Paint layer weights, then write the page atomically.
    pub fn paint_layer(
        &self,
        key: TerrainPageKey,
        center_x: f32,
        center_z: f32,
        radius_m: f32,
        layer_index: usize,
        strength: f32,
    ) -> Result<usize, TerrainPageIoError> {
        let Some(cached) = self.try_read_layer(key)? else {
            return Err(TerrainPageIoError::Write(format!(
                "layer page ({}, {}) lod {} does not exist on disk; bake it first.",
                key.chunk.x, key.chunk.z, key.lod
            )));
        };
        let mut page = cached.as_ref().clone();
        let edited = paint_layer_page(
            &mut page,
            center_x,
            center_z,
            radius_m,
            layer_index,
            strength,
        )
        .map_err(TerrainPageIoError::Page)?;
        self.store_layer(&page)?;
        Ok(edited)
    }

    /// Bake every height (and optionally layer) page for a manifest.
    pub fn bake(
        &self,
        manifest: &TerrainManifest,
        options: TerrainBakeOptions,
    ) -> Result<TerrainBakeReport, TerrainBakeError> {
        let report = bake_manifest_pages_to(manifest, &self.root, options)?;
        self.clear_missing();
        if let Ok(mut state) = self.state.lock() {
            state.heights.clear();
            state.layers.clear();
            state.height_bytes = 0;
            state.layer_bytes = 0;
            state.refresh_cache_stats();
        }
        Ok(report)
    }

    fn remember_missing_height(&self, key: TerrainPageKey) {
        if let Ok(mut state) = self.state.lock() {
            if state.missing_heights.len() >= TERRAIN_DISK_MAX_MISSING_KEYS {
                state.missing_heights.clear();
            }
            state.missing_heights.insert(key);
        }
    }

    fn remember_missing_layer(&self, key: TerrainPageKey) {
        if let Ok(mut state) = self.state.lock() {
            if state.missing_layers.len() >= TERRAIN_DISK_MAX_MISSING_KEYS {
                state.missing_layers.clear();
            }
            state.missing_layers.insert(key);
        }
    }

    fn record_miss(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.stats.misses = state.stats.misses.saturating_add(1);
        }
    }

    fn record_error(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.stats.errors = state.stats.errors.saturating_add(1);
        }
    }

    fn evict_if_needed(state: &mut DiskState, config: TerrainDiskConfig) {
        loop {
            let pages = state.heights.len() + state.layers.len();
            let bytes = state.height_bytes + state.layer_bytes;
            if pages <= config.max_cached_pages && bytes <= config.max_cached_bytes {
                break;
            }
            // Deterministic eviction: the highest key goes first.
            let height_key = state.heights.keys().next_back().copied();
            let layer_key = state.layers.keys().next_back().copied();
            match (height_key, layer_key) {
                (Some(height), Some(layer)) if height >= layer => {
                    if let Some(page) = state.heights.remove(&height) {
                        state.height_bytes =
                            state.height_bytes.saturating_sub(page.resident_bytes());
                        state.stats.evictions = state.stats.evictions.saturating_add(1);
                    }
                }
                (Some(_), Some(layer)) => {
                    if let Some(page) = state.layers.remove(&layer) {
                        state.layer_bytes = state.layer_bytes.saturating_sub(page.resident_bytes());
                        state.stats.evictions = state.stats.evictions.saturating_add(1);
                    }
                }
                (Some(height), None) => {
                    if let Some(page) = state.heights.remove(&height) {
                        state.height_bytes =
                            state.height_bytes.saturating_sub(page.resident_bytes());
                        state.stats.evictions = state.stats.evictions.saturating_add(1);
                    }
                }
                (None, Some(layer)) => {
                    if let Some(page) = state.layers.remove(&layer) {
                        state.layer_bytes = state.layer_bytes.saturating_sub(page.resident_bytes());
                        state.stats.evictions = state.stats.evictions.saturating_add(1);
                    }
                }
                (None, None) => break,
            }
        }
        state.refresh_cache_stats();
    }
}

/// Options for one bake operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerrainBakeOptions {
    /// Highest LOD to write. `None` uses the manifest maximum.
    pub max_lod: Option<u8>,
    /// Write `RTW1` pages beside `RTH1` pages.
    pub include_layers: bool,
    /// Hard cap for pages written by this call.
    pub max_pages: usize,
}

impl Default for TerrainBakeOptions {
    fn default() -> Self {
        Self {
            max_lod: None,
            include_layers: true,
            max_pages: TERRAIN_DISK_DEFAULT_BAKE_PAGE_LIMIT,
        }
    }
}

/// Counters produced by one bake operation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerrainBakeReport {
    pub height_pages: usize,
    pub layer_pages: usize,
    pub height_bytes: u64,
    pub layer_bytes: u64,
    pub truncated: bool,
}

/// Bake every page for a manifest into a `chunks/` directory.
pub fn bake_manifest_pages(
    manifest: &TerrainManifest,
    chunks_dir: impl AsRef<Path>,
    options: TerrainBakeOptions,
) -> Result<TerrainBakeReport, TerrainBakeError> {
    bake_manifest_pages_to(manifest, chunks_dir.as_ref(), options)
}

fn bake_manifest_pages_to(
    manifest: &TerrainManifest,
    chunks_dir: &Path,
    options: TerrainBakeOptions,
) -> Result<TerrainBakeReport, TerrainBakeError> {
    let builder = TerrainPageBuilder::new(manifest.clone())?;
    let max_lod = options.max_lod.unwrap_or_else(|| builder.max_lod());
    if max_lod > builder.max_lod() {
        return Err(TerrainBakeError::Page(TerrainPageError::Invalid(format!(
            "bake max_lod {max_lod} exceeds the manifest maximum {}.",
            builder.max_lod()
        ))));
    }
    fs::create_dir_all(chunks_dir)?;
    let side = builder.chunks_per_side() as i32;
    let mut report = TerrainBakeReport::default();
    'chunks: for z in 0..side {
        for x in 0..side {
            for lod in 0..=max_lod {
                if report.height_pages + report.layer_pages >= options.max_pages.max(1) {
                    report.truncated = true;
                    break 'chunks;
                }
                let chunk = ChunkCoord::new(x, z);
                let height = builder.build_height_page(chunk, lod)?;
                let height_path = height_page_path(chunks_dir, chunk, lod);
                let height_bytes = height.to_bytes()?;
                write_height_page(&height_path, &height)?;
                report.height_pages += 1;
                report.height_bytes = report
                    .height_bytes
                    .saturating_add(height_bytes.len() as u64);
                if options.include_layers && !manifest.layers.is_empty() {
                    let layer = TerrainLayerPage::from_height_page(
                        &height,
                        &manifest.layers,
                        &manifest.auto_rules,
                    )?;
                    let layer_path = layer_page_path(chunks_dir, chunk, lod);
                    let layer_bytes = layer.to_bytes()?;
                    write_layer_page(&layer_path, &layer)?;
                    report.layer_pages += 1;
                    report.layer_bytes =
                        report.layer_bytes.saturating_add(layer_bytes.len() as u64);
                }
            }
        }
    }
    Ok(report)
}

/// Errors produced while baking a manifest.
#[derive(Debug)]
pub enum TerrainBakeError {
    Manifest(TerrainManifestError),
    Page(TerrainPageError),
    Io(TerrainPageIoError),
}

impl fmt::Display for TerrainBakeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Manifest(error) => write!(formatter, "Terrain bake manifest error: {error}"),
            Self::Page(error) => write!(formatter, "Terrain bake page error: {error}"),
            Self::Io(error) => write!(formatter, "Terrain bake I/O error: {error}"),
        }
    }
}

impl std::error::Error for TerrainBakeError {}

impl From<TerrainManifestError> for TerrainBakeError {
    fn from(value: TerrainManifestError) -> Self {
        Self::Manifest(value)
    }
}

impl From<TerrainPageError> for TerrainBakeError {
    fn from(value: TerrainPageError) -> Self {
        Self::Page(value)
    }
}

impl From<TerrainPageIoError> for TerrainBakeError {
    fn from(value: TerrainPageIoError) -> Self {
        Self::Io(value)
    }
}

impl From<std::io::Error> for TerrainBakeError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(TerrainPageIoError::Io(value))
    }
}

/// Height-only loader view over a shared [`TerrainPageDisk`].
#[derive(Debug, Clone)]
pub struct TerrainHeightPageDisk {
    disk: Arc<TerrainPageDisk>,
}

impl TerrainHeightPageDisk {
    pub fn new(disk: Arc<TerrainPageDisk>) -> Self {
        Self { disk }
    }

    pub fn disk(&self) -> &Arc<TerrainPageDisk> {
        &self.disk
    }
}

impl TerrainPageLoader for TerrainHeightPageDisk {
    type Page = Arc<TerrainHeightPage>;

    fn load(&self, key: TerrainPageKey) -> Result<Self::Page, String> {
        match self.disk.try_read_height(key) {
            Ok(Some(page)) => Ok(page),
            Ok(None) => Err(format!(
                "height page ({}, {}) lod {} is not baked.",
                key.chunk.x, key.chunk.z, key.lod
            )),
            Err(error) => Err(error.to_string()),
        }
    }
}

/// Layer-only loader view over a shared [`TerrainPageDisk`].
#[derive(Debug, Clone)]
pub struct TerrainLayerPageDisk {
    disk: Arc<TerrainPageDisk>,
}

impl TerrainLayerPageDisk {
    pub fn new(disk: Arc<TerrainPageDisk>) -> Self {
        Self { disk }
    }

    pub fn disk(&self) -> &Arc<TerrainPageDisk> {
        &self.disk
    }
}

impl TerrainPageLoader for TerrainLayerPageDisk {
    type Page = Arc<TerrainLayerPage>;

    fn load(&self, key: TerrainPageKey) -> Result<Self::Page, String> {
        match self.disk.try_read_layer(key) {
            Ok(Some(page)) => Ok(page),
            Ok(None) => Err(format!(
                "layer page ({}, {}) lod {} is not baked.",
                key.chunk.x, key.chunk.z, key.lod
            )),
            Err(error) => Err(error.to_string()),
        }
    }
}

enum ReadOutcome {
    Missing,
    Error(TerrainPageIoError),
}

fn read_page_bytes(path: &Path, header_bytes: usize) -> Result<Vec<u8>, ReadOutcome> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ReadOutcome::Missing)
        }
        Err(error) => return Err(ReadOutcome::Error(TerrainPageIoError::Io(error))),
    };
    let limit = TERRAIN_MAX_PAGE_BYTES as u64 + header_bytes as u64;
    if metadata.len() > limit {
        return Err(ReadOutcome::Error(TerrainPageIoError::TooLarge {
            bytes: metadata.len(),
            limit,
        }));
    }
    match fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(ReadOutcome::Missing),
        Err(error) => Err(ReadOutcome::Error(TerrainPageIoError::Io(error))),
    }
}

/// Read a baked page directly, bypassing the cache. Useful for tooling that
/// only needs header/checksum validation.
pub fn read_baked_height_page(
    chunks_dir: impl AsRef<Path>,
    chunk: ChunkCoord,
    lod: u8,
) -> Result<TerrainHeightPage, TerrainPageIoError> {
    read_height_page(height_page_path(chunks_dir, chunk, lod))
}

/// Read a baked layer page directly, bypassing the cache.
pub fn read_baked_layer_page(
    chunks_dir: impl AsRef<Path>,
    chunk: ChunkCoord,
    lod: u8,
) -> Result<TerrainLayerPage, TerrainPageIoError> {
    read_layer_page(layer_page_path(chunks_dir, chunk, lod))
}

/// Convenience: bake a manifest and validate a layer page's declared layer
/// count against the manifest.
pub fn validate_baked_layers(
    manifest: &TerrainManifest,
    page: &TerrainLayerPage,
) -> Result<(), TerrainEditError> {
    if page.layer_count as usize != manifest.layers.len() {
        return Err(TerrainEditError::Invalid(format!(
            "baked layer page has {} layers; manifest defines {}.",
            page.layer_count,
            manifest.layers.len()
        )));
    }
    Ok(())
}

/// Expose layer definitions for callers that generate pages from a manifest.
pub fn manifest_layers(manifest: &TerrainManifest) -> &[TerrainLayerDef] {
    &manifest.layers
}
