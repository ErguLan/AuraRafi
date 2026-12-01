//! Editor-session baked-lighting state.
//!
//! Owns the worker job, the last successful output summary and the renderer
//! diagnostics snapshot shown by the retained Lighting Bake panel.

use std::path::{Path, PathBuf};

use raf_core::scene::SceneGraph;
use raf_render::baked_lighting::BakedLightingDiagnostics;

use crate::commands::lighting_bake::{
    LightingBakeQuality, LightingBakeRequest, LightingBakeSummary,
};
use crate::lighting_bake_job::{
    LightingBakeJobFinished, LightingBakeJobState, LightingBakeJobStatus,
};

/// Default path used when the panel opens without an authored reference.
pub const DEFAULT_LIGHTING_BAKE_REFERENCE: &str = "lightmaps/bake.raflight.ron";

/// Session-local lighting bake state.
#[derive(Default)]
pub struct EditorLightingBake {
    project_root: Option<PathBuf>,
    reference: String,
    scene: String,
    quality: LightingBakeQuality,
    last_summary: Option<LightingBakeSummary>,
    last_error: Option<String>,
    warnings: Vec<String>,
    renderer: BakedLightingDiagnostics,
    jobs: LightingBakeJobState,
}

impl EditorLightingBake {
    pub fn set_project_root(&mut self, project_root: Option<&Path>) {
        let next = project_root.map(|path| path.to_path_buf());
        if self.project_root == next {
            return;
        }
        self.project_root = next;
        self.reference.clear();
        self.scene.clear();
        self.last_summary = None;
        self.last_error = None;
        self.warnings.clear();
        self.renderer = BakedLightingDiagnostics::default();
        self.jobs = LightingBakeJobState::default();
    }

    pub fn project_root(&self) -> Option<&Path> {
        self.project_root.as_deref()
    }

    pub fn reference(&self) -> &str {
        if self.reference.trim().is_empty() {
            DEFAULT_LIGHTING_BAKE_REFERENCE
        } else {
            &self.reference
        }
    }

    pub fn set_reference(&mut self, reference: impl Into<String>) {
        let reference = reference.into();
        if self.reference != reference {
            self.reference = reference;
        }
    }

    pub fn scene(&self) -> &str {
        &self.scene
    }

    pub fn set_scene(&mut self, scene: impl Into<String>) {
        let scene = scene.into();
        if self.scene != scene {
            self.scene = scene;
        }
    }

    pub fn quality(&self) -> LightingBakeQuality {
        self.quality
    }

    pub fn set_quality(&mut self, quality: LightingBakeQuality) {
        self.quality = quality;
    }

    pub fn is_running(&self) -> bool {
        self.jobs.is_running()
    }

    pub fn start(&mut self, request: LightingBakeRequest, scene: SceneGraph) -> Result<(), String> {
        self.reference = request.reference.clone();
        self.scene = request.config.scene_name.clone();
        self.quality = request.quality;
        self.last_error = None;
        self.jobs.submit(request, scene)
    }

    pub fn cancel(&mut self) {
        self.jobs.cancel();
    }

    /// Polls the worker once and installs the successful summary.
    pub fn poll_job(&mut self) -> Option<LightingBakeJobFinished> {
        let finished = self.jobs.poll()?;
        match &finished.outcome {
            Ok(summary) => {
                self.reference = summary.reference.clone();
                self.scene = summary.scene.clone();
                self.warnings = summary.warnings.clone();
                self.last_summary = Some(summary.clone());
                self.last_error = None;
            }
            Err(error) => {
                self.last_error = Some(error.clone());
            }
        }
        Some(finished)
    }

    pub fn set_renderer_diagnostics(&mut self, diagnostics: BakedLightingDiagnostics) {
        self.renderer = diagnostics;
    }

    pub fn renderer_diagnostics(&self) -> &BakedLightingDiagnostics {
        &self.renderer
    }

    pub fn last_summary(&self) -> Option<&LightingBakeSummary> {
        self.last_summary.as_ref()
    }

    pub fn set_error(&mut self, error: impl Into<String>) {
        self.last_error = Some(error.into());
    }

    pub fn clear_error(&mut self) {
        self.last_error = None;
        self.jobs.clear_error();
    }

    pub fn panel_view(&self) -> LightingBakeRuntimeView {
        let job = self.jobs.snapshot();
        LightingBakeRuntimeView {
            project_open: self.project_root.is_some(),
            reference: self.reference().to_string(),
            scene: self.scene.clone(),
            quality: self.quality,
            status: job.status,
            phase: job.phase,
            progress: job.progress,
            completed: job.completed,
            total: job.total,
            elapsed_ms: job.elapsed_ms,
            summary: self.last_summary.clone(),
            renderer: self.renderer.clone(),
            warnings: self.warnings.clone(),
            error: self.last_error.clone().or(job.error),
        }
    }
}

/// Read-only projection consumed by the retained lighting bake surface.
#[derive(Debug, Clone, PartialEq)]
pub struct LightingBakeRuntimeView {
    pub project_open: bool,
    pub reference: String,
    pub scene: String,
    pub quality: LightingBakeQuality,
    pub status: LightingBakeJobStatus,
    pub phase: crate::lighting_bake_job::LightingBakePhase,
    pub progress: f32,
    pub completed: u64,
    pub total: u64,
    pub elapsed_ms: u64,
    pub summary: Option<LightingBakeSummary>,
    pub renderer: BakedLightingDiagnostics,
    pub warnings: Vec<String>,
    pub error: Option<String>,
}

impl Default for LightingBakeRuntimeView {
    fn default() -> Self {
        Self {
            project_open: false,
            reference: DEFAULT_LIGHTING_BAKE_REFERENCE.to_string(),
            scene: String::new(),
            quality: LightingBakeQuality::Medium,
            status: LightingBakeJobStatus::Idle,
            phase: crate::lighting_bake_job::LightingBakePhase::Idle,
            progress: 0.0,
            completed: 0,
            total: 0,
            elapsed_ms: 0,
            summary: None,
            renderer: BakedLightingDiagnostics::default(),
            warnings: Vec::new(),
            error: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting_bake_job::LightingBakeJobStatus;

    #[test]
    fn lighting_bake_authoring_starts_idle_without_a_project() {
        let state = EditorLightingBake::default();
        let view = state.panel_view();
        assert!(!view.project_open);
        assert_eq!(view.status, LightingBakeJobStatus::Idle);
        assert_eq!(view.reference, DEFAULT_LIGHTING_BAKE_REFERENCE);
        assert!(view.summary.is_none());
    }

    #[test]
    fn lighting_bake_authoring_keeps_draft_reference_and_quality() {
        let mut state = EditorLightingBake::default();
        state.set_reference("lightmaps/level.raflight.ron");
        state.set_scene("level");
        state.set_quality(LightingBakeQuality::High);
        let view = state.panel_view();
        assert_eq!(view.reference, "lightmaps/level.raflight.ron");
        assert_eq!(view.scene, "level");
        assert_eq!(view.quality, LightingBakeQuality::High);
    }
}
