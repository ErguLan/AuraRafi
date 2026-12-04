//! Interactive terrain sculpt stroke sessions.
//!
//! One pointer stroke emits many dabs, and the editor dispatches one command
//! per dab without stroke metadata. This module turns that stream into a real
//! stroke: the panel assigns one stable stroke id, the first dab loads the
//! manifest and every touched page once, later dabs sculpt the in-memory pages,
//! and committing the stroke encodes and writes each page once and records one
//! undo entry.
//!
//! Heights stay in memory until commit, so the runtime preview can show them
//! immediately through [`super::take_interactive_preview`]. Atomic page writes
//! are queued by the editor on its bounded writer worker, never in the redraw.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use raf_assets::terrain::{
    checksum32, height_page_path, sculpt_height_page_brush, terrain_chunks_dir, TerrainHeightPage,
    TerrainPageBuilder, TERRAIN_HEIGHT_PAGE_HEADER_BYTES,
};
use raf_core::scene::SceneGraph;
use raf_core::terrain::{ChunkCoord, TerrainBrushStroke, TerrainRegionPage};
use uuid::Uuid;

use super::history;
use super::{ParsedCommand, TerrainAffectedChunk, TerrainWorld};

/// Maximum pages kept in the cross-stroke edit cache.
const TERRAIN_STROKE_PAGE_CACHE_LIMIT: usize = 96;

/// One authored height page ready for the runtime preview.
#[derive(Debug, Clone)]
pub struct TerrainHeightPageEdit {
    pub chunk: ChunkCoord,
    pub lod: u8,
    pub page: TerrainHeightPage,
}

/// Result of one interactive dab.
#[derive(Debug, Clone)]
pub struct TerrainStrokeReport {
    pub reference: String,
    pub mode: String,
    pub region: Option<Uuid>,
    pub lod: u8,
    pub chunks: Vec<TerrainAffectedChunk>,
    pub samples_evaluated: usize,
    pub samples_changed: usize,
    pub dirty_pages: usize,
    pub min_height_m: f32,
    pub max_height_m: f32,
    pub warnings: Vec<String>,
}

/// One atomic write produced by a commit.
#[derive(Debug, Clone)]
pub struct TerrainStrokeWrite {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
}

/// Committed stroke handed to the editor writer queue.
#[derive(Debug, Clone)]
pub struct TerrainStrokeCommit {
    pub reference: String,
    pub label: String,
    pub mode: String,
    pub chunks: Vec<ChunkCoord>,
    pub pages: usize,
    pub bytes: u64,
    pub min_height_m: f32,
    pub max_height_m: f32,
    pub writes: Vec<TerrainStrokeWrite>,
    pub undo_token: Option<String>,
    pub elapsed_ms: u64,
}

/// Commits collected for one stroke id across every touched asset.
#[derive(Debug, Default)]
pub struct TerrainStrokeCommitOutcome {
    pub commits: Vec<TerrainStrokeCommit>,
    pub errors: Vec<String>,
}

struct StrokePage {
    page: TerrainHeightPage,
    existed: bool,
    before_bytes: Option<Vec<u8>>,
    changed: bool,
    /// Region that authored this page when it was first touched. A stroke that
    /// crosses regions registers each page with its own owner.
    region: Option<Uuid>,
}

struct StrokeSession {
    reference: String,
    manifest_path: PathBuf,
    chunks_dir: PathBuf,
    world: TerrainWorld,
    builder: TerrainPageBuilder,
    lod: u8,
    mode: String,
    label: String,
    before_manifest: String,
    started: Instant,
    pages: BTreeMap<ChunkCoord, StrokePage>,
    preview: Vec<TerrainHeightPageEdit>,
    min_height_m: f32,
    max_height_m: f32,
}

type StrokeKey = (PathBuf, String);

static SESSIONS: OnceLock<Mutex<BTreeMap<StrokeKey, StrokeSession>>> = OnceLock::new();
static PAGE_CACHE: OnceLock<Mutex<PageCache>> = OnceLock::new();
static MANIFEST_OVERLAY: OnceLock<Mutex<BTreeMap<PathBuf, ManifestOverlay>>> = OnceLock::new();

/// Manifest text queued for a write that has not landed yet.
struct ManifestOverlay {
    text: String,
    /// Identity of the file when the overlay was queued. Once the file changes
    /// (the atomic write lands or another command edits it), the disk is newer
    /// and the overlay must stop masking it.
    disk: Option<ManifestDiskIdentity>,
}

type ManifestDiskIdentity = (u64, Option<std::time::SystemTime>);

fn manifest_disk_identity(path: &Path) -> Option<ManifestDiskIdentity> {
    std::fs::metadata(path)
        .ok()
        .map(|meta| (meta.len(), meta.modified().ok()))
}

fn sessions() -> &'static Mutex<BTreeMap<StrokeKey, StrokeSession>> {
    SESSIONS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn page_cache() -> &'static Mutex<PageCache> {
    PAGE_CACHE.get_or_init(|| Mutex::new(PageCache::default()))
}

fn overlay() -> &'static Mutex<BTreeMap<PathBuf, ManifestOverlay>> {
    MANIFEST_OVERLAY.get_or_init(|| Mutex::new(BTreeMap::new()))
}

struct CachedStrokePage {
    page: TerrainHeightPage,
    bytes: Option<Vec<u8>>,
    existed: bool,
    path: PathBuf,
    used: u64,
}

#[derive(Default)]
struct PageCache {
    pages: BTreeMap<(PathBuf, ChunkCoord, u8), CachedStrokePage>,
    clock: u64,
}

impl PageCache {
    fn take(&mut self, manifest_path: &Path, chunk: ChunkCoord, lod: u8) -> Option<(TerrainHeightPage, Option<Vec<u8>>, bool, PathBuf)> {
        self.clock = self.clock.wrapping_add(1);
        let entry = self
            .pages
            .get_mut(&(manifest_path.to_path_buf(), chunk, lod))?;
        entry.used = self.clock;
        Some((
            entry.page.clone(),
            entry.bytes.clone(),
            entry.existed,
            entry.path.clone(),
        ))
    }

    fn put(
        &mut self,
        manifest_path: &Path,
        chunk: ChunkCoord,
        lod: u8,
        page: TerrainHeightPage,
        bytes: Option<Vec<u8>>,
        existed: bool,
    ) {
        self.clock = self.clock.wrapping_add(1);
        let path = height_page_path(terrain_chunks_dir(manifest_path), chunk, lod);
        self.pages.insert(
            (manifest_path.to_path_buf(), chunk, lod),
            CachedStrokePage {
                page,
                bytes,
                existed,
                path,
                used: self.clock,
            },
        );
        while self.pages.len() > TERRAIN_STROKE_PAGE_CACHE_LIMIT {
            let Some(oldest) = self
                .pages
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.pages.remove(&oldest);
        }
    }

    fn confirm_written(&mut self, path: &Path) {
        self.pages.retain(|_, entry| entry.path != path);
    }

    fn forget_manifest(&mut self, manifest_path: &Path) {
        self.pages
            .retain(|(path, _, _), _| path != manifest_path);
    }
}

/// Overlay text committed by a stroke whose atomic write is still queued.
///
/// Sculpt commands load the manifest through the shared loader; without this
/// overlay a second stroke could read the pre-edit manifest while the first
/// write is still in flight.
pub(crate) fn manifest_overlay(manifest_path: &Path) -> Option<String> {
    let mut map = overlay().lock().ok()?;
    let current = manifest_disk_identity(manifest_path);
    let stale = map
        .get(manifest_path)
        .is_some_and(|entry| entry.disk != current);
    if stale {
        map.remove(manifest_path);
        return None;
    }
    map.get(manifest_path).map(|entry| entry.text.clone())
}

/// Record a manifest text written by another terrain command.
pub(crate) fn note_manifest_saved(manifest_path: &Path, text: String) {
    if std::fs::read(manifest_path)
        .ok()
        .is_some_and(|bytes| bytes == text.as_bytes())
    {
        // The atomic write already landed. The disk is authoritative; keeping
        // the overlay would mask a later external edit (or a test fixture).
        if let Ok(mut map) = overlay().lock() {
            map.remove(manifest_path);
        }
        return;
    }
    set_manifest_overlay(manifest_path, text);
}

fn set_manifest_overlay(manifest_path: &Path, text: String) {
    let disk = manifest_disk_identity(manifest_path);
    if let Ok(mut map) = overlay().lock() {
        map.insert(manifest_path.to_path_buf(), ManifestOverlay { text, disk });
        if map.len() > 8 {
            if let Some(oldest) = map.keys().next().cloned() {
                map.remove(&oldest);
            }
        }
    }
}

/// Called by the editor once a queued manifest write landed.
pub fn confirm_manifest_written(manifest_path: &Path, text: &str) {
    if let Ok(mut map) = overlay().lock() {
        if map
            .get(manifest_path)
            .is_some_and(|entry| entry.text == text)
        {
            map.remove(manifest_path);
        }
    }
}

/// Called by the editor once queued page writes landed.
pub fn confirm_page_writes(paths: &[PathBuf]) {
    if let Ok(mut cache) = page_cache().lock() {
        for path in paths {
            cache.confirm_written(path);
        }
    }
}

/// Drop cached pages for an asset after a command rewrote them synchronously
/// (bake, undo/redo, create) so the next stroke reads the authored file.
pub fn forget_pages(manifest_path: &Path) {
    if let Ok(mut cache) = page_cache().lock() {
        cache.forget_manifest(manifest_path);
    }
}

/// Apply one interactive dab to its stroke session.
///
/// The first dab of a stroke loads the manifest and the touched pages once;
/// later dabs reuse them. No page is encoded or written here.
pub(super) fn apply_dab(
    manifest_path: &Path,
    reference: &str,
    stroke_id: &str,
    preloaded_world: Option<TerrainWorld>,
    command: &ParsedCommand,
    scene: Option<&SceneGraph>,
    project_root: &Path,
) -> Result<TerrainStrokeReport, String> {
    let key = (manifest_path.to_path_buf(), stroke_id.to_string());
    let mut guard = sessions()
        .lock()
        .map_err(|_| "terrain stroke state is poisoned".to_string())?;
    if !guard.contains_key(&key) {
        let world = match preloaded_world {
            Some(world) => world,
            None => super::load_world(command, Some(project_root), scene, false)?,
        };
        let before_manifest = super::manifest_string(&world.manifest)?;
        let builder = TerrainPageBuilder::new(world.manifest.clone())
            .map_err(|error| format!("Invalid terrain manifest: {error}"))?;
        let chunks_dir = terrain_chunks_dir(&world.manifest_path);
        let lod = super::lod_arg(command)?.unwrap_or(0);
        super::validate_lod(&world.manifest, lod)?;
        let plan = super::parse_sculpt_stroke(command, &world.manifest)?;
        let session = StrokeSession {
            reference: world.reference.clone(),
            manifest_path: world.manifest_path.clone(),
            chunks_dir,
            world,
            builder,
            lod,
            mode: plan.mode_label.clone(),
            label: format!("terrain.sculpt {}", plan.mode_label),
            before_manifest,
            started: Instant::now(),
            pages: BTreeMap::new(),
            preview: Vec::new(),
            min_height_m: f32::INFINITY,
            max_height_m: f32::NEG_INFINITY,
        };
        guard.insert(key.clone(), session);
    }
    let session = guard
        .get_mut(&key)
        .ok_or_else(|| "Terrain stroke session disappeared.".to_string())?;
    session.apply(command, reference)
}

impl StrokeSession {
    fn apply(
        &mut self,
        command: &ParsedCommand,
        reference: &str,
    ) -> Result<TerrainStrokeReport, String> {
        let plan = super::parse_sculpt_stroke(command, &self.world.manifest)?;
        let region = super::region_for_stroke(
            &self.world.manifest,
            command,
            plan.strokes
                .first()
                .ok_or_else(|| "Sculpt stroke is empty.".to_string())?,
        )?;
        let max_pages = super::max_stroke_pages_arg(command)?;
        let chunk_size = self.world.manifest.chunk_size_m;
        let mut planned = BTreeSet::new();
        for stroke in &plan.strokes {
            for chunk in super::plan_brush_chunks(
                &self.world.manifest,
                stroke.center_x,
                stroke.center_z,
                stroke.radius_m,
                max_pages,
            )? {
                if super::stroke_touches_chunk(stroke, chunk_size, chunk) {
                    planned.insert(chunk);
                }
            }
        }
        if planned.len() > max_pages {
            return Err(format!(
                "Brush touches {} pages; the stroke limit is {max_pages}.",
                planned.len()
            ));
        }
        if planned.is_empty() {
            return Err("The brush does not touch any authored terrain chunk.".to_string());
        }
        let mut report = TerrainStrokeReport {
            reference: reference.to_string(),
            mode: plan.mode_label.clone(),
            region,
            lod: self.lod,
            chunks: Vec::new(),
            samples_evaluated: 0,
            samples_changed: 0,
            dirty_pages: 0,
            min_height_m: f32::INFINITY,
            max_height_m: f32::NEG_INFINITY,
            warnings: Vec::new(),
        };
        for chunk in planned {
            if !super::page_region_allows_chunk(&self.world.manifest, region, chunk)? {
                report.warnings.push(format!(
                    "Chunk ({}, {}) is owned by another region and was skipped.",
                    chunk.x, chunk.z
                ));
                continue;
            }
            if !self.pages.contains_key(&chunk) {
                let page = self.load_page(chunk, region)?;
                self.pages.insert(chunk, page);
            }
            let Some(entry) = self.pages.get_mut(&chunk) else {
                continue;
            };
            let mut evaluated = 0usize;
            let mut changed_samples = 0usize;
            for stroke in &plan.strokes {
                if !super::stroke_touches_chunk(stroke, chunk_size, chunk) {
                    continue;
                }
                let outcome = sculpt_height_page_brush(&mut entry.page, stroke).map_err(|error| {
                    format!("Sculpt failed for chunk ({}, {}): {error}", chunk.x, chunk.z)
                })?;
                evaluated += outcome.samples_evaluated;
                changed_samples += outcome.samples_changed;
            }
            report.samples_evaluated += evaluated;
            report.samples_changed += changed_samples;
            let (min, max) = page_height_range(&entry.page);
            if min.is_finite() {
                self.min_height_m = self.min_height_m.min(min);
                self.max_height_m = self.max_height_m.max(max);
                report.min_height_m = report.min_height_m.min(min);
                report.max_height_m = report.max_height_m.max(max);
            }
            if changed_samples > 0 {
                entry.changed = true;
                self.preview.push(TerrainHeightPageEdit {
                    chunk,
                    lod: self.lod,
                    page: entry.page.clone(),
                });
                report.dirty_pages += 1;
            }
            report.chunks.push(TerrainAffectedChunk {
                x: chunk.x,
                z: chunk.z,
                lod: self.lod,
                path: height_page_path(&self.chunks_dir, chunk, self.lod)
                    .to_string_lossy()
                    .replace('\\', "/"),
                existed: entry.existed,
            });
        }
        if !report.min_height_m.is_finite() || !report.max_height_m.is_finite() {
            report.min_height_m = self.world.manifest.base_height_m;
            report.max_height_m = self.world.manifest.base_height_m;
        }
        Ok(report)
    }

    fn load_page(&self, chunk: ChunkCoord, region: Option<Uuid>) -> Result<StrokePage, String> {
        if let Ok(mut cache) = page_cache().lock() {
            if let Some((page, bytes, existed, _path)) =
                cache.take(&self.manifest_path, chunk, self.lod)
            {
                return Ok(StrokePage {
                    page,
                    existed,
                    before_bytes: bytes,
                    changed: false,
                    region,
                });
            }
        }
        let path = height_page_path(&self.chunks_dir, chunk, self.lod);
        match std::fs::read(&path) {
            Ok(bytes) => {
                let page = TerrainHeightPage::from_bytes(&bytes).map_err(|error| {
                    format!("Cannot read height page '{}': {error}", path.display())
                })?;
                if let Ok(mut cache) = page_cache().lock() {
                    cache.put(
                        &self.manifest_path,
                        chunk,
                        self.lod,
                        page.clone(),
                        Some(bytes.clone()),
                        true,
                    );
                }
                Ok(StrokePage {
                    page,
                    existed: true,
                    before_bytes: Some(bytes),
                    changed: false,
                    region,
                })
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let page = if let Some(region_uuid) = region {
                    self.builder
                        .build_region_height_page(region_uuid, chunk, self.lod)
                        .map_err(|error| {
                            format!(
                                "Cannot build region height page ({}, {}) lod {}: {error}",
                                chunk.x, chunk.z, self.lod
                            )
                        })?
                } else {
                    self.builder.build_height_page(chunk, self.lod).map_err(|error| {
                        format!(
                            "Cannot build height page ({}, {}) lod {}: {error}",
                            chunk.x, chunk.z, self.lod
                        )
                    })?
                };
                if let Ok(mut cache) = page_cache().lock() {
                    cache.put(
                        &self.manifest_path,
                        chunk,
                        self.lod,
                        page.clone(),
                        None,
                        false,
                    );
                }
                Ok(StrokePage {
                    page,
                    existed: false,
                    before_bytes: None,
                    changed: false,
                    region,
                })
            }
            Err(error) => Err(format!(
                "Cannot read height page '{}': {error}",
                path.display()
            )),
        }
    }

    fn commit(mut self, stroke_id: &str) -> Result<Option<TerrainStrokeCommit>, String> {
        let mut writes = Vec::new();
        let mut deltas = Vec::new();
        let mut chunks = Vec::new();
        let mut pages = 0usize;
        let mut bytes = 0u64;
        let mut manifest_changed = false;
        for (chunk, entry) in &mut self.pages {
            if !entry.changed {
                continue;
            }
            let after = entry.page.to_bytes().map_err(|error| {
                format!(
                    "Cannot encode height page ({}, {}) lod {}: {error}",
                    chunk.x, chunk.z, self.lod
                )
            })?;
            let path = height_page_path(&self.chunks_dir, *chunk, self.lod);
            deltas.push(history::TerrainPageDelta {
                path: path.clone(),
                before: entry.before_bytes.take(),
                after: Some(after.clone()),
            });
            if let Ok(mut cache) = page_cache().lock() {
                cache.put(
                    &self.manifest_path,
                    *chunk,
                    self.lod,
                    entry.page.clone(),
                    Some(after.clone()),
                    true,
                );
            }
            writes.push(TerrainStrokeWrite {
                path,
                bytes: after.clone(),
            });
            pages += 1;
            bytes = bytes.saturating_add(after.len() as u64);
            chunks.push(*chunk);
            if let Some(region_uuid) = entry.region {
                let checksum = after
                    .get(TERRAIN_HEIGHT_PAGE_HEADER_BYTES..)
                    .map(checksum32)
                    .unwrap_or(0);
                let existing = self
                    .world
                    .manifest
                    .page_record(region_uuid, *chunk, self.lod)
                    .copied();
                let record = TerrainRegionPage {
                    chunk_x: chunk.x,
                    chunk_z: chunk.z,
                    lod: self.lod,
                    height_checksum: checksum,
                    layer_checksum: existing.and_then(|page| page.layer_checksum),
                    height_bytes: after.len() as u64,
                    layer_bytes: existing.map_or(0, |page| page.layer_bytes),
                    revision: existing.map_or(0, |page| page.revision).saturating_add(1),
                };
                self.world
                    .manifest
                    .register_page_everywhere(record)
                    .map_err(|error| format!("Cannot register shared terrain page: {error}"))?;
                manifest_changed = true;
            }
        }
        if pages == 0 && !manifest_changed {
            return Ok(None);
        }
        let after_manifest = super::manifest_string(&self.world.manifest)?;
        if manifest_changed {
            self.world
                .manifest
                .validate()
                .map_err(|error| format!("Invalid terrain manifest: {error}"))?;
            let text = self
                .world
                .manifest
                .to_json_string_pretty()
                .map_err(|error| format!("Cannot serialize terrain manifest: {error}"))?;
            set_manifest_overlay(&self.manifest_path, text.clone());
            writes.push(TerrainStrokeWrite {
                path: self.manifest_path.clone(),
                bytes: text.into_bytes(),
            });
        }
        let undo_token = history::record_stroke(
            &self.manifest_path,
            &self.manifest_path,
            Some(stroke_id),
            self.before_manifest.clone(),
            after_manifest,
            deltas,
            self.label.clone(),
        )
        .ok()
        .map(|token| token.to_string());
        Ok(Some(TerrainStrokeCommit {
            reference: self.reference,
            label: self.label,
            mode: self.mode,
            chunks,
            pages,
            bytes,
            min_height_m: self.min_height_m,
            max_height_m: self.max_height_m,
            writes,
            undo_token,
            elapsed_ms: self.started.elapsed().as_millis() as u64,
        }))
    }
}

fn page_height_range(page: &TerrainHeightPage) -> (f32, f32) {
    page.heights
        .iter()
        .map(|raw| {
            raf_core::terrain::dequantize_height_m(
                *raw,
                page.base_height_m,
                page.height_scale_m,
            )
        })
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(min, max), height| {
            (min.min(height), max.max(height))
        })
}

/// Drain the pages edited by the current dab of one stroke for preview upload.
///
/// Pages are only returned for the requested asset: a stroke id can hold a
/// session per asset, and injecting another asset's pages into the live node
/// would corrupt its surface.
pub fn take_interactive_preview(
    stroke_id: &str,
    reference: &str,
) -> Vec<TerrainHeightPageEdit> {
    let Ok(mut guard) = sessions().lock() else {
        return Vec::new();
    };
    let reference = normalized_reference(reference);
    let mut edits = Vec::new();
    for ((_, id), session) in guard.iter_mut() {
        if id == stroke_id && normalized_reference(&session.reference) == reference {
            edits.append(&mut session.preview);
        }
    }
    edits
}

fn normalized_reference(reference: &str) -> String {
    let trimmed = reference.trim();
    raf_assets::asset_paths::normalize_reference(trimmed)
        .unwrap_or_else(|_| trimmed.replace('\\', "/"))
}

/// Write one committed stroke's files and confirm the editor caches.
///
/// Shared by the commit worker and the synchronous drain that runs before an
/// explicit terrain undo, so both paths persist and confirm identically.
pub(crate) fn write_commit(commit: &TerrainStrokeCommit) -> (usize, Option<String>) {
    let mut written: Vec<PathBuf> = Vec::with_capacity(commit.writes.len());
    let mut manifests: Vec<(PathBuf, String)> = Vec::new();
    let mut error = None;
    for write in &commit.writes {
        match raf_assets::asset_paths::write_atomic(&write.path, &write.bytes) {
            Ok(()) => {
                let is_manifest = write
                    .path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("rterrain"));
                if is_manifest {
                    manifests.push((
                        write.path.clone(),
                        String::from_utf8_lossy(&write.bytes).into_owned(),
                    ));
                }
                written.push(write.path.clone());
            }
            Err(failure) => {
                error = Some(format!(
                    "Cannot write '{}': {failure}",
                    write.path.display()
                ));
                break;
            }
        }
    }
    confirm_page_writes(&written);
    for (path, text) in manifests {
        confirm_manifest_written(&path, &text);
    }
    (written.len(), error)
}

/// Commit every session that belongs to `stroke_id`.
///
/// Each touched asset produces one commit, one history record and one writer
/// batch. Encoding happens here exactly once per page.
pub fn commit_stroke(stroke_id: &str) -> TerrainStrokeCommitOutcome {
    let mut outcome = TerrainStrokeCommitOutcome::default();
    // Take the sessions out under the lock, then encode/write-plan/history
    // without it: an interactive dab must never wait behind a commit.
    let sessions: Vec<StrokeSession> = {
        let Ok(mut guard) = sessions().lock() else {
            outcome
                .errors
                .push("terrain stroke state is poisoned".to_string());
            return outcome;
        };
        let keys: Vec<StrokeKey> = guard
            .keys()
            .filter(|(_, id)| id == stroke_id)
            .cloned()
            .collect();
        keys.into_iter()
            .filter_map(|key| guard.remove(&key))
            .collect()
    };
    for session in sessions {
        match session.commit(stroke_id) {
            Ok(Some(commit)) => outcome.commits.push(commit),
            Ok(None) => {}
            Err(error) => outcome.errors.push(error),
        }
    }
    outcome
}

/// Commit every open session. Used when the project or asset changes so no
/// authored height is lost by a reference switch.
pub fn commit_all() -> TerrainStrokeCommitOutcome {
    let ids: Vec<String> = sessions()
        .lock()
        .map(|guard| {
            let mut ids: Vec<String> = guard.keys().map(|(_, id)| id.clone()).collect();
            ids.sort();
            ids.dedup();
            ids
        })
        .unwrap_or_default();
    let mut outcome = TerrainStrokeCommitOutcome::default();
    for id in ids {
        let committed = commit_stroke(&id);
        outcome.commits.extend(committed.commits);
        outcome.errors.extend(committed.errors);
    }
    outcome
}
