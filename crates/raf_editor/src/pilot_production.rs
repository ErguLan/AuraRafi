//! Editor-side Studio production helpers: plan persistence, checkpoints,
//! milestone transitions and QA artifact memory for PilotWorkbench.

use std::path::Path;

use raf_ai::pilot::studio::{
    load_studio_plan, save_studio_plan, studio_plan_path, write_studio_checkpoint, StudioPlan,
    StudioPlanStatus,
};

use crate::pilot_controller::{PilotWorkbench, StudioTransition};

impl PilotWorkbench {
    /// Loads the persisted plan when the active project changes. Returns true
    /// when the visible studio state changed and should trigger a redraw.
    pub fn studio_ensure_loaded(&mut self, project_root: &Path, now_ms: u64) -> bool {
        if self.studio_project.as_deref() == Some(project_root) {
            return false;
        }
        self.studio_project = Some(project_root.to_path_buf());
        self.studio_plan = None;
        self.studio_transition = None;
        self.studio_continue_requested = false;
        self.studio_reset_requested = false;
        self.studio_save_requested = false;
        match load_studio_plan(project_root) {
            Ok(plan) => {
                self.studio_plan = plan;
                if let Some(plan) = self.studio_plan.as_ref() {
                    self.status_line = studio_status_line(self, plan, now_ms);
                    self.status_is_error = plan.status == StudioPlanStatus::Blocked;
                }
            }
            Err(error) => {
                self.set_status_text(error, true);
            }
        }
        true
    }

    pub fn studio_phase_uses_play(&self) -> bool {
        let Some(plan) = self.studio_plan.as_ref() else {
            return false;
        };
        if plan.status != StudioPlanStatus::Active {
            return false;
        }
        plan.current_phase().is_some_and(|phase| phase.play_phase)
    }

    pub fn studio_start_new_plan(
        &mut self,
        project_root: &Path,
        goal: &str,
        now_ms: u64,
    ) -> Result<(), String> {
        let plan = StudioPlan::new(goal.trim().to_string(), now_ms);
        save_studio_plan(project_root, &plan)?;
        self.studio_plan = Some(plan);
        self.studio_project = Some(project_root.to_path_buf());
        self.studio_transition = None;
        self.studio_continue_requested = false;
        self.studio_reset_requested = false;
        self.studio_save_requested = false;
        Ok(())
    }

    pub fn studio_add_note(
        &mut self,
        project_root: &Path,
        text: &str,
        now_ms: u64,
    ) -> Result<(), String> {
        let Some(plan) = self.studio_plan.as_mut() else {
            return Err("No Studio plan is loaded.".to_string());
        };
        plan.add_note(text, now_ms);
        save_studio_plan(project_root, plan)
    }

    pub fn studio_resume(
        &mut self,
        project_root: &Path,
        now_ms: u64,
    ) -> Result<bool, String> {
        let Some(plan) = self.studio_plan.as_mut() else {
            return Err("No Studio plan is loaded.".to_string());
        };
        let resumed = plan.resume(now_ms);
        if resumed {
            save_studio_plan(project_root, plan)?;
        }
        Ok(resumed)
    }

    pub fn studio_complete_current(
        &mut self,
        project_root: &Path,
        summary: &str,
        revision: u64,
        entities: usize,
        now_ms: u64,
    ) -> Result<StudioTransition, String> {
        let review_pauses = self.studio_review_pauses;
        let Some(plan) = self.studio_plan.as_mut() else {
            return Err("No Studio plan is loaded.".to_string());
        };
        if !plan.complete_current(summary, now_ms, review_pauses) {
            return Err("The current Studio milestone is already complete.".to_string());
        }
        let checkpoint = write_studio_checkpoint(project_root, plan, revision, entities, now_ms)?;
        if !plan.checkpoints.contains(&checkpoint) {
            plan.checkpoints.push(checkpoint);
        }
        save_studio_plan(project_root, plan)?;
        self.studio_save_requested = false;
        self.studio_transition = Some(StudioTransition::Completed);
        Ok(StudioTransition::Completed)
    }

    pub fn studio_pause_current(
        &mut self,
        project_root: &Path,
        reason: &str,
        revision: u64,
        entities: usize,
        now_ms: u64,
    ) -> Result<StudioTransition, String> {
        let Some(plan) = self.studio_plan.as_mut() else {
            return Err("No Studio plan is loaded.".to_string());
        };
        plan.pause_current(reason, now_ms);
        let checkpoint = write_studio_checkpoint(project_root, plan, revision, entities, now_ms)?;
        if !plan.checkpoints.contains(&checkpoint) {
            plan.checkpoints.push(checkpoint);
        }
        save_studio_plan(project_root, plan)?;
        self.studio_save_requested = false;
        self.studio_transition = Some(StudioTransition::Paused);
        Ok(StudioTransition::Paused)
    }

    pub fn studio_block_current(
        &mut self,
        project_root: &Path,
        reason: &str,
        revision: u64,
        entities: usize,
        now_ms: u64,
    ) -> Result<StudioTransition, String> {
        let Some(plan) = self.studio_plan.as_mut() else {
            return Err("No Studio plan is loaded.".to_string());
        };
        plan.block_current(reason, now_ms);
        let checkpoint = write_studio_checkpoint(project_root, plan, revision, entities, now_ms)?;
        if !plan.checkpoints.contains(&checkpoint) {
            plan.checkpoints.push(checkpoint);
        }
        save_studio_plan(project_root, plan)?;
        self.studio_save_requested = false;
        self.studio_transition = Some(StudioTransition::Blocked);
        Ok(StudioTransition::Blocked)
    }

    /// Records captured evidence paths in the persistent plan.
    pub fn studio_record_qa_artifacts(
        &mut self,
        project_root: &Path,
        artifacts: &[String],
        now_ms: u64,
    ) {
        let Some(plan) = self.studio_plan.as_mut() else {
            return;
        };
        let mut changed = false;
        for artifact in artifacts {
            if !artifact.trim().is_empty() && !plan.qa_artifacts.contains(artifact) {
                plan.qa_artifacts.push(artifact.clone());
                changed = true;
            }
        }
        if changed {
            plan.updated_at_ms = now_ms;
            let _ = save_studio_plan(project_root, plan);
        }
    }

    pub fn studio_persist_plan(&mut self, project_root: &Path) -> Result<(), String> {
        let Some(plan) = self.studio_plan.as_ref() else {
            return Ok(());
        };
        save_studio_plan(project_root, plan)?;
        self.studio_save_requested = false;
        Ok(())
    }

    /// Removes the active project plan so the next submitted brief starts a
    /// fresh production. Checkpoints already written stay in the project.
    pub fn studio_reset_plan(&mut self, project_root: &Path) -> Result<(), String> {
        let path = studio_plan_path(project_root);
        if path.is_file() {
            std::fs::remove_file(&path).map_err(|error| format!("Studio reset: {error}"))?;
        }
        self.studio_plan = None;
        self.studio_transition = None;
        self.studio_continue_requested = false;
        self.studio_reset_requested = false;
        self.studio_save_requested = false;
        Ok(())
    }
}

pub fn studio_status_line(pilot: &PilotWorkbench, plan: &StudioPlan, now_ms: u64) -> String {
    let language = pilot.language;
    let phase = plan
        .current_phase()
        .map(|phase| {
            format!(
                "{} · {}/{}",
                raf_core::i18n::t(phase.title_key, language),
                plan.phase_index() + 1,
                plan.phase_count()
            )
        })
        .unwrap_or_else(|| raf_core::i18n::t("pilot.studio.phase.complete", language));
    let state = raf_core::i18n::t(plan.status.label_key(), language);
    if plan.last_message.trim().is_empty() {
        return format!("{state} · {phase}");
    }
    let _ = now_ms;
    format!("{state} · {phase}")
}
