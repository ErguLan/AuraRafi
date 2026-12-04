//! Editor-session terrain authoring state.
//!
//! Owns the cached manifest/page summary, the interactive stroke lifecycle,
//! the bounded bake/summary/write workers and the debug flags. Commands and the
//! retained panel remain the only mutation entry points.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use raf_assets::terrain::TerrainManifest;
use raf_core::terrain::{TerrainAutoRule, TerrainLayerDef, TerrainRegionBounds, TerrainRegionShape};

use crate::commands::terrain::{
    TerrainAssetSummary, TerrainBakeApplyReport, TerrainBakePlan, TerrainBrushReport,
    TerrainPaintReport, TerrainRoadReport,
};
use crate::terrain_job::{
    TerrainJobFinished, TerrainJobState, TerrainJobStatus, TerrainStrokeCommitFinished,
    TerrainStrokeCommitState, TerrainSummaryFinished, TerrainSummaryPayload, TerrainSummaryState,
};

/// Dabs closer together than this belong to the same interactive stroke.
const TERRAIN_STROKE_CONTINUE_WINDOW: Duration = Duration::from_millis(650);
/// Commit an idle interactive stroke after this gap.
const TERRAIN_STROKE_IDLE_COMMIT: Duration = Duration::from_millis(320);
/// References whose cached summary is retained in memory.
const TERRAIN_SUMMARY_CACHE_LIMIT: usize = 8;

/// One material layer projected for the paint stack.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainLayerView {
    pub index: usize,
    pub name: String,
    pub material: String,
    pub preview_color: [u8; 4],
    pub tiling: f32,
}

/// One automatic rule projected for the paint stack.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainAutoRuleView {
    pub index: usize,
    pub layer: usize,
    pub min_slope_deg: f32,
    pub max_slope_deg: f32,
    pub min_height_m: f32,
    pub max_height_m: f32,
    pub feather: f32,
}

/// One logical region projected for the region tool and the hierarchy.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainRegionView {
    pub id: String,
    pub name: String,
    pub bounds: TerrainRegionBounds,
    pub shape: TerrainRegionShape,
    pub visible: bool,
    pub locked: bool,
    pub is_default: bool,
    pub layer_count: usize,
}

/// One compact operation result shown by the panel.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TerrainOperationSummary {
    pub kind: String,
    pub chunks: usize,
    pub samples: usize,
    pub changed_samples: usize,
    pub pages: usize,
    pub bytes: u64,
    pub min_height_m: Option<f32>,
    pub max_height_m: Option<f32>,
    pub message: String,
}

impl TerrainOperationSummary {
    pub fn from_sculpt(report: &TerrainBrushReport) -> Self {
        Self {
            kind: "sculpt".to_string(),
            chunks: report.chunks.len(),
            samples: report.samples_evaluated,
            changed_samples: report.samples_changed,
            pages: report.written_pages,
            bytes: report.written_bytes,
            min_height_m: Some(report.min_height_m),
            max_height_m: Some(report.max_height_m),
            message: format!("{} stroke", report.mode),
        }
    }

    pub fn from_paint(report: &TerrainPaintReport) -> Self {
        Self {
            kind: "paint".to_string(),
            chunks: report.chunks.len(),
            samples: report.samples_evaluated,
            changed_samples: report.samples_changed,
            pages: report.written_pages,
            bytes: report.written_bytes,
            min_height_m: None,
            max_height_m: None,
            message: format!("layer {}", report.layer_name),
        }
    }

    pub fn from_bake(report: &TerrainBakeApplyReport) -> Self {
        Self {
            kind: "bake".to_string(),
            chunks: report.chunks.len(),
            samples: 0,
            changed_samples: 0,
            pages: report.height_pages + report.layer_pages,
            bytes: report.height_bytes + report.layer_bytes,
            min_height_m: None,
            max_height_m: None,
            message: format!("{} LOD(s)", report.lods.len()),
        }
    }

    pub fn from_road(report: &TerrainRoadReport) -> Self {
        Self {
            kind: "road".to_string(),
            chunks: 0,
            samples: 0,
            changed_samples: 0,
            pages: 0,
            bytes: 0,
            min_height_m: None,
            max_height_m: None,
            message: format!(
                "{} added, {} updated, {} removed",
                report.added, report.updated, report.removed
            ),
        }
    }
}

/// Toggle state for terrain panel diagnostics. These flags never claim a 3D
/// overlay; they gate the live statistics rows the panel can actually render.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerrainDebugFlags {
    pub pages: bool,
    pub heights: bool,
    pub brush: bool,
    pub roads: bool,
}

impl Default for TerrainDebugFlags {
    fn default() -> Self {
        Self {
            pages: true,
            heights: true,
            brush: false,
            roads: false,
        }
    }
}

impl TerrainDebugFlags {
    pub const ALL: [&'static str; 4] = [
        "terrain.debug.pages",
        "terrain.debug.heights",
        "terrain.debug.brush",
        "terrain.debug.roads",
    ];

    pub fn get(&self, key: &str) -> Option<bool> {
        match key {
            "terrain.debug.pages" => Some(self.pages),
            "terrain.debug.heights" => Some(self.heights),
            "terrain.debug.brush" => Some(self.brush),
            "terrain.debug.roads" => Some(self.roads),
            _ => None,
        }
    }

    pub fn set(&mut self, key: &str, value: bool) -> bool {
        match key {
            "terrain.debug.pages" => self.pages = value,
            "terrain.debug.heights" => self.heights = value,
            "terrain.debug.brush" => self.brush = value,
            "terrain.debug.roads" => self.roads = value,
            _ => return false,
        }
        true
    }

    pub fn any(&self) -> bool {
        self.pages || self.heights || self.brush || self.roads
    }
}

/// Read-only projection consumed by the retained terrain surface.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TerrainRuntimeView {
    pub project_open: bool,
    pub reference: String,
    pub summary: Option<TerrainAssetSummary>,
    pub last_operation: Option<TerrainOperationSummary>,
    pub status: TerrainJobStatus,
    pub phase: crate::terrain_job::TerrainJobPhase,
    pub progress: f32,
    pub pages_done: usize,
    pub page_count: usize,
    pub elapsed_ms: u64,
    pub brush_chunks: usize,
    pub roads: Vec<crate::commands::terrain::TerrainRoadRow>,
    pub debug: TerrainDebugFlags,
    pub warnings: Vec<String>,
    pub error: Option<String>,
    pub layers: Vec<TerrainLayerView>,
    pub auto_rules: Vec<TerrainAutoRuleView>,
    pub regions: Vec<TerrainRegionView>,
}

/// Panel projection derived from one manifest parse.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TerrainManifestProjection {
    pub layers: Vec<TerrainLayerView>,
    pub auto_rules: Vec<TerrainAutoRuleView>,
    pub regions: Vec<TerrainRegionView>,
}

/// Project the paint stack and logical regions from a loaded manifest.
pub fn project_manifest(manifest: &TerrainManifest) -> TerrainManifestProjection {
    TerrainManifestProjection {
        layers: manifest
            .layers
            .iter()
            .enumerate()
            .map(|(index, layer)| layer_view(index, layer))
            .collect(),
        auto_rules: manifest
            .auto_rules
            .iter()
            .enumerate()
            .map(|(index, rule)| auto_rule_view(index, rule))
            .collect(),
        regions: manifest
            .regions
            .iter()
            .map(region_view)
            .collect(),
    }
}

fn region_view(region: &raf_core::terrain::TerrainRegionRecord) -> TerrainRegionView {
    TerrainRegionView {
        id: region.uuid.to_string(),
        name: region.name.clone(),
        bounds: region.bounds,
        shape: region.shape.clone(),
        visible: region.visible,
        locked: region.locked,
        is_default: region.is_default,
        layer_count: region.layers.len(),
    }
}

struct ActiveStroke {
    id: String,
    last_dab: Instant,
}

/// Session-local terrain authoring state stored beside the editor runtime.
#[derive(Default)]
pub struct EditorTerrainAuthoring {
    project_root: Option<PathBuf>,
    reference: String,
    summary: Option<TerrainAssetSummary>,
    last_operation: Option<TerrainOperationSummary>,
    roads: Vec<crate::commands::terrain::TerrainRoadRow>,
    jobs: TerrainJobState,
    summary_jobs: TerrainSummaryState,
    stroke_commits: TerrainStrokeCommitState,
    /// Last published summary per normalized reference, so entering sculpt mode
    /// shows the panel immediately instead of waiting for disk.
    summary_cache: BTreeMap<String, TerrainSummaryPayload>,
    stroke: Option<ActiveStroke>,
    debug: TerrainDebugFlags,
    last_error: Option<String>,
    warnings: Vec<String>,
    layers: Vec<TerrainLayerView>,
    auto_rules: Vec<TerrainAutoRuleView>,
    regions: Vec<TerrainRegionView>,
}

impl EditorTerrainAuthoring {
    pub fn set_project_root(&mut self, project_root: Option<&Path>) {
        let next = project_root.map(Path::to_path_buf);
        if self.project_root == next {
            return;
        }
        // Persist any in-flight stroke against the project that owns it before
        // the root changes underneath it.
        self.flush_all_strokes();
        self.project_root = next;
        self.reference.clear();
        self.roads.clear();
        self.summary = None;
        self.last_operation = None;
        self.last_error = None;
        self.warnings.clear();
        self.layers.clear();
        self.auto_rules.clear();
        self.regions.clear();
        self.jobs = TerrainJobState::default();
    }

    pub fn project_root(&self) -> Option<&Path> {
        self.project_root.as_deref()
    }

    pub fn reference(&self) -> &str {
        &self.reference
    }

    pub fn set_reference(&mut self, reference: impl Into<String>) {
        let reference = reference.into();
        if self.reference == reference {
            return;
        }
        self.flush_all_strokes();
        self.reference = reference;
        self.summary = None;
        self.last_operation = None;
        self.roads.clear();
        self.warnings.clear();
        self.last_error = None;
        self.layers.clear();
        self.auto_rules.clear();
        self.regions.clear();
        // A cached projection for this reference is adopted by refresh without
        // touching disk, so Ctrl+T and the shelf still paint immediately.
        if let Some(payload) = self.summary_cache.get(&self.cache_key()).cloned() {
            self.adopt_summary(&payload);
        }
    }

    /// Requests the manifest summary from the bounded worker.
    ///
    /// The redraw never parses the manifest or stats pages: a cached projection
    /// is adopted immediately and the fresh census is published on a later
    /// poll. Repeating the call while the worker is busy is a no-op.
    pub fn refresh(&mut self) -> Result<(), String> {
        let Some(root) = self.project_root.clone() else {
            self.summary = None;
            return Err("Terrain authoring requires an open project.".to_string());
        };
        if self.reference.trim().is_empty() {
            self.summary = None;
            return Err("Choose a .rterrain asset first.".to_string());
        }
        if let Some(payload) = self.summary_cache.get(&self.cache_key()).cloned() {
            self.adopt_summary(&payload);
        }
        match self.summary_jobs.submit(root, self.reference.clone()) {
            Ok(_) => Ok(()),
            Err(error) => {
                self.last_error = Some(error.clone());
                Err(error)
            }
        }
    }

    fn cache_key(&self) -> String {
        raf_assets::asset_paths::normalize_reference(self.reference.trim())
            .unwrap_or_else(|_| self.reference.trim().replace('\\', "/"))
    }

    fn adopt_summary(&mut self, payload: &TerrainSummaryPayload) {
        self.warnings = warnings_for(&payload.summary);
        self.summary = Some(payload.summary.clone());
        self.layers = payload.projection.layers.clone();
        self.auto_rules = payload.projection.auto_rules.clone();
        self.regions = payload.projection.regions.clone();
    }

    fn adopt_summary_result(&mut self, finished: TerrainSummaryFinished) {
        let current = self.cache_key();
        if finished.reference.trim().is_empty() {
            if let Err(error) = finished.payload {
                self.last_error = Some(error);
            }
            return;
        }
        if raf_assets::asset_paths::normalize_reference(finished.reference.trim())
            .unwrap_or_else(|_| finished.reference.trim().replace('\\', "/"))
            != current
        {
            return;
        }
        tracing::debug!(
            target: "terrain",
            reference = %finished.reference,
            elapsed_ms = finished.elapsed_ms,
            "terrain summary finished"
        );
        match finished.payload {
            Ok(payload) => {
                let key = payload.summary.reference.clone();
                let unchanged = self
                    .summary_cache
                    .get(&key)
                    .is_some_and(|cached| cached.key.is_same_file(&payload.key));
                self.summary_cache.insert(key, payload.clone());
                while self.summary_cache.len() > TERRAIN_SUMMARY_CACHE_LIMIT {
                    let Some(oldest) = self.summary_cache.keys().next().cloned() else {
                        break;
                    };
                    self.summary_cache.remove(&oldest);
                }
                if !unchanged {
                    self.adopt_summary(&payload);
                }
                self.last_error = None;
            }
            Err(error) => {
                self.last_error = Some(error);
            }
        }
    }

    /// Starts (or continues) the interactive sculpt stroke id used for dab
    /// coalescing. A gap longer than the continue window starts a new stroke.
    ///
    /// The new deadline is handed to the commit worker, so persistence never
    /// depends on the editor receiving another frame.
    pub fn interactive_sculpt_stroke_id(&mut self) -> String {
        let now = Instant::now();
        let continuing = self.stroke.as_ref().is_some_and(|active| {
            now.saturating_duration_since(active.last_dab) <= TERRAIN_STROKE_CONTINUE_WINDOW
        });
        let id = if continuing {
            let Some(active) = self.stroke.as_mut() else {
                return String::new();
            };
            active.last_dab = now;
            active.id.clone()
        } else {
            let id = uuid::Uuid::new_v4().to_string();
            self.stroke = Some(ActiveStroke {
                id: id.clone(),
                last_dab: now,
            });
            id
        };
        self.stroke_commits
            .schedule(&id, now + TERRAIN_STROKE_IDLE_COMMIT);
        id
    }

    /// Commits the open stroke and waits for its atomic writes.
    ///
    /// Called when another terrain action starts, so that action always reads
    /// the heights the stroke just authored. The wait is a user-action
    /// transition, never a dab or a frame.
    pub fn flush_stroke(&mut self) {
        if self.stroke.take().is_none() {
            return;
        }
        if let Err(error) = self.stroke_commits.commit_all_blocking() {
            self.last_error = Some(error);
        }
    }

    /// Commits every open stroke (project switch, asset switch, shutdown).
    pub fn flush_all_strokes(&mut self) {
        self.stroke = None;
        self.stroke_commits.commit_now(None);
    }

    pub fn has_open_stroke(&self) -> bool {
        self.stroke.is_some()
    }

    fn poll_summary(&mut self) {
        for finished in self.summary_jobs.poll() {
            self.adopt_summary_result(finished);
        }
    }

    fn poll_stroke_commits(&mut self) {
        for finished in self.stroke_commits.poll() {
            self.adopt_stroke_commit(finished);
        }
    }

    fn adopt_stroke_commit(&mut self, finished: TerrainStrokeCommitFinished) {
        if let Some(error) = finished.error {
            self.last_error = Some(error);
            return;
        }
        tracing::debug!(
            target: "terrain",
            reference = %finished.reference,
            label = %finished.label,
            pages = finished.pages,
            bytes = finished.bytes,
            token = finished.undo_token.as_deref().unwrap_or(""),
            elapsed_ms = finished.elapsed_ms,
            "terrain stroke committed"
        );
        if finished.pages == 0 {
            return;
        }
        self.last_operation = Some(TerrainOperationSummary {
            kind: "sculpt".to_string(),
            chunks: finished.chunks.len(),
            samples: 0,
            changed_samples: 0,
            pages: finished.pages,
            bytes: finished.bytes,
            min_height_m: Some(finished.min_height_m),
            max_height_m: Some(finished.max_height_m),
            message: finished.mode,
        });
        self.last_error = None;
        // The page census changed on disk; publish it from the worker.
        let _ = self.refresh();
    }

    /// Adopts a reference discovered from the selected node or asset list and
    /// refreshes when it points at an existing document.
    pub fn adopt_reference(&mut self, reference: &str) -> bool {
        if self.reference == reference {
            return false;
        }
        self.set_reference(reference);
        let _ = self.refresh();
        true
    }

    pub fn summary(&self) -> Option<&TerrainAssetSummary> {
        self.summary.as_ref()
    }

    pub fn set_last_operation(&mut self, operation: TerrainOperationSummary) {
        self.last_operation = Some(operation);
        self.last_error = None;
    }

    pub fn set_roads(&mut self, roads: Vec<crate::commands::terrain::TerrainRoadRow>) {
        self.roads = roads;
    }

    pub fn roads(&self) -> &[crate::commands::terrain::TerrainRoadRow] {
        &self.roads
    }

    pub fn set_error(&mut self, error: impl Into<String>) {
        self.last_error = Some(error.into());
    }

    pub fn clear_error(&mut self) {
        self.last_error = None;
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn debug_flags(&self) -> TerrainDebugFlags {
        self.debug
    }

    pub fn set_debug(&mut self, key: &str, value: bool) -> bool {
        self.debug.set(key, value)
    }

    pub fn cancel_job(&mut self) {
        self.jobs.cancel();
    }

    pub fn is_bake_running(&self) -> bool {
        self.jobs.is_running()
    }

    /// Submits a validated bake plan to the worker.
    pub fn start_bake(
        &mut self,
        reference: impl Into<String>,
        manifest_path: PathBuf,
        plan: TerrainBakePlan,
    ) -> Result<(), String> {
        // A bake rewrites pages; the open stroke must be on disk first so the
        // bake cannot overwrite heights it never saw. This explicit action is
        // the one place that waits for the commit worker.
        self.stroke = None;
        if let Err(error) = self.stroke_commits.commit_all_blocking() {
            self.last_error = Some(error.clone());
            return Err(error);
        }
        self.jobs.submit(reference, manifest_path, plan)
    }

    /// Polls the workers once and commits an idle stroke.
    ///
    /// Returns a finished bake so the host can invalidate the preview; queued
    /// stroke writes and summary refreshes are applied here without forcing a
    /// full preview reset.
    pub fn poll_job(&mut self) -> Option<TerrainJobFinished> {
        self.poll_summary();
        self.poll_stroke_commits();
        let finished = self.jobs.poll()?;
        if let Ok(report) = &finished.outcome {
            self.set_last_operation(TerrainOperationSummary::from_bake(report));
            if self.reference.trim().is_empty() {
                self.reference = finished.reference.clone();
            }
            let _ = self.refresh();
        } else if let Err(error) = &finished.outcome {
            self.last_error = Some(error.clone());
        }
        Some(finished)
    }

    pub fn job_snapshot(&self) -> crate::terrain_job::TerrainJobSnapshot {
        self.jobs.snapshot()
    }

    /// Read-only projection for the retained panel.
    pub fn panel_view(&self) -> TerrainRuntimeView {
        let job = self.jobs.snapshot();
        let brush_chunks = self
            .last_operation
            .as_ref()
            .filter(|operation| operation.kind == "sculpt" || operation.kind == "paint")
            .map_or(0, |operation| operation.chunks);
        TerrainRuntimeView {
            project_open: self.project_root.is_some(),
            reference: if self.reference.trim().is_empty() {
                self.summary
                    .as_ref()
                    .map(|summary| summary.reference.clone())
                    .unwrap_or_default()
            } else {
                self.reference.clone()
            },
            summary: self.summary.clone(),
            last_operation: self.last_operation.clone(),
            status: job.status,
            phase: job.phase,
            progress: job.progress,
            pages_done: job.pages_done,
            page_count: job.page_count,
            elapsed_ms: job.elapsed_ms,
            brush_chunks,
            roads: self.roads.clone(),
            debug: self.debug,
            warnings: self.warnings.clone(),
            error: self.last_error.clone().or(job.error),
            layers: self.layers.clone(),
            auto_rules: self.auto_rules.clone(),
            regions: self.regions.clone(),
        }
    }
}

impl Drop for EditorTerrainAuthoring {
    fn drop(&mut self) {
        // Commit before the writer field drops so no authored height is lost
        // when the editor closes the project or exits.
        self.flush_all_strokes();
    }
}

fn layer_view(index: usize, layer: &TerrainLayerDef) -> TerrainLayerView {
    let name = layer
        .material
        .rsplit('/')
        .next()
        .map(|stem| stem.trim_end_matches(".rafmat").to_string())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| format!("Layer {index}"));
    TerrainLayerView {
        index,
        name,
        material: layer.material.clone(),
        preview_color: layer.preview_color,
        tiling: layer.tiling,
    }
}

fn auto_rule_view(index: usize, rule: &TerrainAutoRule) -> TerrainAutoRuleView {
    TerrainAutoRuleView {
        index,
        layer: rule.layer as usize,
        min_slope_deg: rule.min_slope_deg,
        max_slope_deg: rule.max_slope_deg,
        min_height_m: rule.min_height_m,
        max_height_m: rule.max_height_m,
        feather: rule.feather,
    }
}

fn warnings_for(summary: &TerrainAssetSummary) -> Vec<String> {
    let mut warnings = Vec::new();
    if summary.missing_height_pages > 0 {
        warnings.push(format!(
            "{} height page(s) are not baked yet.",
            summary.missing_height_pages
        ));
    }
    if summary.layer_count > 0 && summary.missing_layer_pages > 0 {
        warnings.push(format!(
            "{} layer page(s) are not baked yet.",
            summary.missing_layer_pages
        ));
    }
    if summary.layer_count == 0 {
        warnings.push("This terrain has no material layers; paint is disabled.".to_string());
    }
    warnings
}

/// Resolves the manifest path used by bake jobs without exposing disk layout to
/// the panel.
pub fn manifest_path_for(root: &Path, reference: &str) -> Result<PathBuf, String> {
    let normalized = raf_assets::asset_paths::normalize_reference(reference)
        .map_err(|error| format!("Invalid terrain path '{reference}': {error}"))?;
    let path = raf_assets::asset_paths::join_normalized(&root.join("assets"), &normalized);
    if !path.is_file() {
        return Err(format!("Terrain asset '{reference}' was not found."));
    }
    Ok(path)
}

/// Loads a manifest for panel planning. Kept here so the surface does not
/// import asset internals directly.
pub fn load_manifest(root: &Path, reference: &str) -> Result<TerrainManifest, String> {
    let path = manifest_path_for(root, reference)?;
    TerrainManifest::load(&path)
        .map_err(|error| format!("Cannot load terrain '{reference}': {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain_job::TerrainJobStatus;
    use raf_assets::terrain::TerrainManifest;

    fn project() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "raf-editor-terrain-authoring-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(root.join("assets/terrain")).unwrap();
        root
    }

    #[test]
    fn terrain_authoring_panel_view_starts_without_a_project() {
        let authoring = EditorTerrainAuthoring::default();
        let view = authoring.panel_view();
        assert!(!view.project_open);
        assert!(view.reference.is_empty());
        assert_eq!(view.status, TerrainJobStatus::Idle);
        assert!(view.summary.is_none());
    }

    fn wait_for_summary(authoring: &mut EditorTerrainAuthoring) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while authoring.summary().is_none() {
            authoring.poll_job();
            assert!(
                std::time::Instant::now() < deadline,
                "terrain summary did not publish"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn terrain_authoring_refreshes_summary_and_debug_flags() {
        let root = project();
        let mut manifest = TerrainManifest::default();
        manifest.name = "Authoring".into();
        manifest.size_m = 32.0;
        manifest.chunk_size_m = 16.0;
        manifest.height_resolution_m = 4.0;
        manifest.height_scale_m = 4.0;
        std::fs::write(
            root.join("assets/terrain/a.rterrain"),
            manifest.to_json_string_pretty().unwrap(),
        )
        .unwrap();
        let mut authoring = EditorTerrainAuthoring::default();
        authoring.set_project_root(Some(root.as_path()));
        authoring.adopt_reference("terrain/a.rterrain");
        wait_for_summary(&mut authoring);
        let view = authoring.panel_view();
        assert!(view.project_open);
        assert_eq!(view.summary.as_ref().unwrap().chunks_per_side, 2);
        assert!(view.error.is_none(), "{:?}", view.error);
        assert!(authoring.set_debug("terrain.debug.pages", false));
        assert!(!authoring.debug_flags().pages);
        assert!(!authoring.set_debug("terrain.debug.unknown", true));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn terrain_authoring_reference_switch_reuses_the_cached_summary() {
        let root = project();
        let mut manifest = TerrainManifest::default();
        manifest.name = "Cache".into();
        manifest.size_m = 32.0;
        manifest.chunk_size_m = 16.0;
        manifest.height_resolution_m = 4.0;
        manifest.height_scale_m = 4.0;
        std::fs::write(
            root.join("assets/terrain/b.rterrain"),
            manifest.to_json_string_pretty().unwrap(),
        )
        .unwrap();
        let mut authoring = EditorTerrainAuthoring::default();
        authoring.set_project_root(Some(root.as_path()));
        authoring.adopt_reference("terrain/b.rterrain");
        wait_for_summary(&mut authoring);
        authoring.set_reference("terrain/other.rterrain");
        assert!(authoring.summary().is_none());
        // Switching back adopts the published projection without disk work.
        authoring.set_reference("terrain/b.rterrain");
        assert!(authoring.summary().is_some());
        let _ = std::fs::remove_dir_all(root);
    }
}
