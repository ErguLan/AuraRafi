//! Editor-session terrain authoring state.
//!
//! Owns the cached manifest/page summary, debug flags and the bounded bake job.
//! Commands and the retained panel remain the only mutation entry points.

use std::path::{Path, PathBuf};

use raf_assets::terrain::TerrainManifest;
use raf_core::terrain::{TerrainAutoRule, TerrainLayerDef, TerrainRegionBounds, TerrainRegionShape};

use crate::commands::terrain::{
    describe_asset, TerrainAssetSummary, TerrainBakeApplyReport, TerrainBakePlan,
    TerrainBrushReport, TerrainPaintReport, TerrainRoadReport,
};
use crate::terrain_job::{TerrainJobFinished, TerrainJobState, TerrainJobStatus};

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

/// Session-local terrain authoring state stored beside the editor runtime.
#[derive(Default)]
pub struct EditorTerrainAuthoring {
    project_root: Option<PathBuf>,
    reference: String,
    summary: Option<TerrainAssetSummary>,
    last_operation: Option<TerrainOperationSummary>,
    roads: Vec<crate::commands::terrain::TerrainRoadRow>,
    jobs: TerrainJobState,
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
        self.reference = reference;
        self.summary = None;
        self.last_operation = None;
        self.roads.clear();
        self.warnings.clear();
        self.last_error = None;
        self.layers.clear();
        self.auto_rules.clear();
        self.regions.clear();
    }

    /// Reloads the cached manifest/page counts. A missing asset is reported but
    /// leaves the path draft intact.
    pub fn refresh(&mut self) -> Result<(), String> {
        let Some(root) = self.project_root.clone() else {
            self.summary = None;
            return Err("Terrain authoring requires an open project.".to_string());
        };
        if self.reference.trim().is_empty() {
            self.summary = None;
            return Err("Choose a .rterrain asset first.".to_string());
        }
        match describe_asset(&root, &self.reference) {
            Ok(summary) => {
                self.warnings = warnings_for(&summary);
                self.summary = Some(summary);
                self.last_error = None;
                self.reload_manifest_projection(&root);
                Ok(())
            }
            Err(error) => {
                self.summary = None;
                self.last_error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Reloads the layer, auto-rule and region projections from the manifest.
    ///
    /// The manifest is the authored source of truth for the paint stack and
    /// the logical regions, so the panel never keeps its own copy.
    fn reload_manifest_projection(&mut self, root: &Path) {
        self.layers.clear();
        self.auto_rules.clear();
        self.regions.clear();
        let Ok(manifest) = crate::terrain_authoring::load_manifest(root, &self.reference) else {
            return;
        };
        self.layers = manifest
            .layers
            .iter()
            .enumerate()
            .map(|(index, layer)| layer_view(index, layer))
            .collect();
        self.auto_rules = manifest
            .auto_rules
            .iter()
            .enumerate()
            .map(|(index, rule)| auto_rule_view(index, rule))
            .collect();
        self.regions = manifest
            .regions
            .iter()
            .map(|region| TerrainRegionView {
                id: region.uuid.to_string(),
                name: region.name.clone(),
                bounds: region.bounds,
                shape: region.shape.clone(),
                visible: region.visible,
                locked: region.locked,
                is_default: region.is_default,
                layer_count: region.layers.len(),
            })
            .collect();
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
        self.jobs.submit(reference, manifest_path, plan)
    }

    /// Polls the worker once. A successful bake refreshes the page counters.
    pub fn poll_job(&mut self) -> Option<TerrainJobFinished> {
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
        let view = authoring.panel_view();
        assert!(view.project_open);
        assert_eq!(view.summary.as_ref().unwrap().chunks_per_side, 2);
        assert!(view.error.is_none(), "{:?}", view.error);
        assert!(authoring.set_debug("terrain.debug.pages", false));
        assert!(!authoring.debug_flags().pages);
        assert!(!authoring.set_debug("terrain.debug.unknown", true));
        let _ = std::fs::remove_dir_all(root);
    }
}
