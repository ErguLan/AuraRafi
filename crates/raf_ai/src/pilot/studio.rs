//! Persistent Studio production plan, milestones, roles and project memory.
//!
//! Studio mode runs one role-focused phase at a time, stores a checkpoint and
//! milestone summary in the project, then hands the next phase the accumulated
//! memory. The plan file lives under `.aura_rafi/pilot/studio/plan.json` so it
//! survives editor restarts and can be resumed later.

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};

pub const STUDIO_PLAN_VERSION: u32 = 1;
pub const STUDIO_DIR: &str = ".aura_rafi/pilot/studio";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StudioPlanStatus {
    #[default]
    Active,
    Paused,
    Review,
    Blocked,
    Complete,
}

impl StudioPlanStatus {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Review => "review",
            Self::Blocked => "blocked",
            Self::Complete => "complete",
        }
    }
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Active => "pilot.studio.status.active",
            Self::Paused => "pilot.studio.status.paused",
            Self::Review => "pilot.studio.status.review",
            Self::Blocked => "pilot.studio.status.blocked",
            Self::Complete => "pilot.studio.status.complete",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StudioMilestoneStatus {
    #[default]
    Pending,
    Active,
    Done,
    Blocked,
}

#[derive(Debug, Clone, Copy)]
pub struct StudioPhase {
    pub id: &'static str,
    pub role: &'static str,
    pub title_key: &'static str,
    pub role_title_key: &'static str,
    pub objective: &'static str,
    pub criteria: &'static str,
    pub review_pause: bool,
    pub play_phase: bool,
}

/// Ordered AAA production pipeline used by Studio mode. Every phase has one
/// lead role, a clear objective, acceptance criteria and an optional review
/// pause. The role prompts are model-facing; UI labels are localized keys.
pub const STUDIO_PHASES: [StudioPhase; 8] = [
    StudioPhase {
        id: "brief",
        role: "art_director",
        title_key: "pilot.studio.phase.brief",
        role_title_key: "pilot.studio.role.art_director",
        objective: "You are the art director and planner. Inspect the existing project, then lock the production brief: target experience, creative pillars, visual direction, gameplay loop, scope, technical constraints and measurable quality goals. Do not start heavy world edits in this phase; finish with a complete, concise brief recorded through pilot_studio complete.",
        criteria: "A concrete brief with pillars, visual direction, gameplay loop, scope, constraints and measurable quality goals exists in the milestone summary.",
        review_pause: false,
        play_phase: false,
    },
    StudioPhase {
        id: "blockout",
        role: "level_architect",
        title_key: "pilot.studio.phase.blockout",
        role_title_key: "pilot.studio.role.level_architect",
        objective: "You are the level architect. Build a complete playable blockout of the space: real geometry, terrain, scale and sightlines, traversal paths, landmarks, zones, spawn points and cameras. Use the existing scene instead of replacing it blindly. Keep dimensions and readability first-class. Record a plan-review summary when done.",
        criteria: "Playable blockout exists with real entities, usable scale, clear traversal, named zones and a composition that supports the brief.",
        review_pause: true,
        play_phase: false,
    },
    StudioPhase {
        id: "systems",
        role: "gameplay_programmer",
        title_key: "pilot.studio.phase.systems",
        role_title_key: "pilot.studio.role.gameplay_programmer",
        objective: "You are the gameplay programmer. Implement the real game systems: player flow, input, triggers, interactions, hazards, objectives, camera, UI documents and feedback. Write scripts with script.write, attach and validate them; use script.run or runtime checks where enabled. No placeholders or decorative fake systems.",
        criteria: "The gameplay loop is implemented with attached, validated scripts and/or engine systems; controls, objectives and feedback are wired to real entities.",
        review_pause: false,
        play_phase: false,
    },
    StudioPhase {
        id: "assets",
        role: "asset_modeler",
        title_key: "pilot.studio.phase.assets",
        role_title_key: "pilot.studio.role.asset_modeler",
        objective: "You are the asset modeler. Replace blockout placeholders where it matters with authored assets: procedural mesh recipes (extrude, revolve, sweep, rounded_box) with UVs, normals and face regions; editable mesh operations (bevel, extrude, inset, subdivide) on static meshes; reusable prefabs or assemblies; GLB/external studio imports when a higher-detail DCC asset is needed. Keep mesh budgets real and record what remains placeholder.",
        criteria: "Hero props, environment kit pieces and gameplay objects use deliberate authored or imported geometry with named reuse; known limitations are recorded honestly.",
        review_pause: true,
        play_phase: false,
    },
    StudioPhase {
        id: "lighting",
        role: "material_artist",
        title_key: "pilot.studio.phase.lighting",
        role_title_key: "pilot.studio.role.material_artist",
        objective: "You are the material and lighting artist. Do look development: create or update PBR materials (albedo, metallic-roughness, normal, emissive, occlusion, alpha and tiling), generated or project textures, lighting rigs, environment sky/fog/exposure, reflections, particle atmosphere and color hierarchy. Read existing materials and lights before overwriting. Verify the scene reads clearly before recording review summary.",
        criteria: "Materials, textures and lighting form a coherent look with clear focal hierarchy, readable shadows/reflections and no default-looking hero surfaces.",
        review_pause: true,
        play_phase: false,
    },
    StudioPhase {
        id: "composition",
        role: "art_director",
        title_key: "pilot.studio.phase.composition",
        role_title_key: "pilot.studio.role.art_director",
        objective: "You are the art director finishing composition. Tune cameras, framing, hero shots, UI presentation, audio cues, pacing and visual hierarchy. Use pilot_guide to mark important beats when useful. Check naming, hierarchy and scene organization. Keep the game readable for first-time players.",
        criteria: "Cameras, framing, UI, audio cues and hierarchy support the intended experience; the scene is organized and readable.",
        review_pause: false,
        play_phase: false,
    },
    StudioPhase {
        id: "testing",
        role: "visual_reviewer",
        title_key: "pilot.studio.phase.testing",
        role_title_key: "pilot.studio.role.visual_reviewer",
        objective: "You are the visual reviewer and QA tester. The runtime lane is active in this phase. Exercise the game with pilot_play_input horizons, inspect the live runtime frames and structured observation, use pilot_guide to point out issues, compare with the brief and fix concrete defects in authored content. Record what was verified and what remains limited. Host evidence is supplied in the observation.",
        criteria: "A real playtest/visual review pass was executed with observed issues fixed or explicitly recorded; gameplay and visuals match the brief as far as the engine allows.",
        review_pause: true,
        play_phase: true,
    },
    StudioPhase {
        id: "polish",
        role: "visual_reviewer",
        title_key: "pilot.studio.phase.polish",
        role_title_key: "pilot.studio.role.visual_reviewer",
        objective: "You are the finishing reviewer. Do final polish: fix loose ends, unify materials and naming, verify playability and performance, re-test the runtime, clean temporary artifacts and prepare the final delivery summary. Record remaining limitations honestly. Completing this milestone completes the Studio plan.",
        criteria: "Final runtime pass is verified, presentation is coherent, temporary artifacts are cleaned, and the final report lists what was built, verified and still limited.",
        review_pause: false,
        play_phase: true,
    },
];

pub fn studio_phase(id: &str) -> Option<&'static StudioPhase> {
    STUDIO_PHASES.iter().find(|phase| phase.id == id)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioMilestone {
    pub id: String,
    pub role: String,
    #[serde(default)]
    pub status: StudioMilestoneStatus,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub started_at_ms: u64,
    #[serde(default)]
    pub completed_at_ms: u64,
}

impl StudioMilestone {
    pub fn phase(&self) -> Option<&'static StudioPhase> {
        studio_phase(&self.id)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioPlan {
    pub version: u32,
    pub id: String,
    pub goal: String,
    pub created_at_ms: u64,
    #[serde(default)]
    pub updated_at_ms: u64,
    #[serde(default)]
    pub current: usize,
    #[serde(default)]
    pub status: StudioPlanStatus,
    #[serde(default)]
    pub last_message: String,
    #[serde(default)]
    pub checkpoints: Vec<String>,
    #[serde(default)]
    pub qa_artifacts: Vec<String>,
    #[serde(default)]
    pub milestones: Vec<StudioMilestone>,
}

impl StudioPlan {
    pub fn new(goal: impl Into<String>, now_ms: u64) -> Self {
        let goal = goal.into();
        let mut milestones: Vec<StudioMilestone> = STUDIO_PHASES
            .iter()
            .enumerate()
            .map(|(index, phase)| StudioMilestone {
                id: phase.id.to_string(),
                role: phase.role.to_string(),
                status: if index == 0 {
                    StudioMilestoneStatus::Active
                } else {
                    StudioMilestoneStatus::Pending
                },
                summary: String::new(),
                notes: Vec::new(),
                started_at_ms: if index == 0 { now_ms } else { 0 },
                completed_at_ms: 0,
            })
            .collect();
        if let Some(first) = milestones.first_mut() {
            first.status = StudioMilestoneStatus::Active;
        }
        Self {
            version: STUDIO_PLAN_VERSION,
            id: format!("studio-{now_ms}"),
            goal,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
            current: 0,
            status: StudioPlanStatus::Active,
            last_message: String::new(),
            checkpoints: Vec::new(),
            qa_artifacts: Vec::new(),
            milestones,
        }
    }

    pub fn current_phase(&self) -> Option<&'static StudioPhase> {
        self.milestones
            .get(self.current)
            .and_then(StudioMilestone::phase)
    }

    pub fn current_milestone(&self) -> Option<&StudioMilestone> {
        self.milestones.get(self.current)
    }

    pub fn current_milestone_mut(&mut self) -> Option<&mut StudioMilestone> {
        self.milestones.get_mut(self.current)
    }

    pub fn phase_index(&self) -> usize {
        self.current
    }

    pub fn phase_count(&self) -> usize {
        self.milestones.len().max(STUDIO_PHASES.len())
    }

    pub fn is_complete(&self) -> bool {
        self.status == StudioPlanStatus::Complete
    }

    pub fn review_or_blocked(&self) -> bool {
        matches!(
            self.status,
            StudioPlanStatus::Paused | StudioPlanStatus::Review | StudioPlanStatus::Blocked
        )
    }

    /// Append a user steering note or a pausing assistant note to the current
    /// milestone without advancing it.
    pub fn add_note(&mut self, text: impl Into<String>, now_ms: u64) {
        let text = text.into();
        if text.trim().is_empty() {
            return;
        }
        if let Some(milestone) = self.current_milestone_mut() {
            milestone.notes.push(text);
        }
        self.updated_at_ms = now_ms;
    }

    pub fn pause_current(&mut self, reason: impl Into<String>, now_ms: u64) {
        let reason = reason.into();
        self.status = StudioPlanStatus::Paused;
        self.last_message = reason.clone();
        self.add_note(reason, now_ms);
        self.updated_at_ms = now_ms;
    }

    pub fn block_current(&mut self, reason: impl Into<String>, now_ms: u64) {
        let reason = reason.into();
        if let Some(milestone) = self.current_milestone_mut() {
            milestone.status = StudioMilestoneStatus::Blocked;
            milestone.notes.push(reason.clone());
        }
        self.status = StudioPlanStatus::Blocked;
        self.last_message = reason;
        self.updated_at_ms = now_ms;
    }

    /// Resume the current milestone from a review pause, explicit pause or
    /// block. Does not advance the phase index.
    pub fn resume(&mut self, now_ms: u64) -> bool {
        if self.is_complete() {
            return false;
        }
        if let Some(milestone) = self.current_milestone_mut() {
            milestone.status = StudioMilestoneStatus::Active;
            if milestone.started_at_ms == 0 {
                milestone.started_at_ms = now_ms;
            }
        }
        self.status = StudioPlanStatus::Active;
        self.updated_at_ms = now_ms;
        true
    }

    /// Marks the current milestone done. Advances the phase pointer and either
    /// pauses for review or leaves the plan active for the next phase. The
    /// final milestone completes the plan.
    pub fn complete_current(
        &mut self,
        summary: impl Into<String>,
        now_ms: u64,
        review_pauses_enabled: bool,
    ) -> bool {
        let summary = summary.into();
        let Some(phase) = self.current_phase() else {
            return false;
        };
        let index = self.current;
        let done = {
            let Some(milestone) = self.milestones.get_mut(index) else {
                return false;
            };
            if milestone.status == StudioMilestoneStatus::Done {
                return false;
            }
            milestone.status = StudioMilestoneStatus::Done;
            milestone.summary = summary.clone();
            milestone.completed_at_ms = now_ms;
            if milestone.started_at_ms == 0 {
                milestone.started_at_ms = now_ms;
            }
            true
        };
        if !done {
            return false;
        }
        self.last_message = summary;
        let next_index = index + 1;
        if next_index >= self.milestones.len() {
            self.status = StudioPlanStatus::Complete;
        } else {
            self.current = next_index;
            if let Some(next) = self.milestones.get_mut(next_index) {
                next.status = StudioMilestoneStatus::Active;
                next.started_at_ms = now_ms;
            }
            self.status = if phase.review_pause && review_pauses_enabled {
                StudioPlanStatus::Review
            } else {
                StudioPlanStatus::Active
            };
        }
        self.updated_at_ms = now_ms;
        true
    }

    pub fn completed_memory(&self) -> String {
        let mut out = String::new();
        for milestone in &self.milestones {
            if milestone.status != StudioMilestoneStatus::Done {
                continue;
            }
            if !milestone.summary.trim().is_empty() {
                out.push_str("- [");
                out.push_str(&milestone.id);
                out.push_str("] ");
                out.push_str(milestone.summary.trim());
                out.push('\n');
            }
            for note in &milestone.notes {
                if !note.trim().is_empty() {
                    out.push_str("  note: ");
                    out.push_str(note.trim());
                    out.push('\n');
                }
            }
        }
        out
    }

    pub fn current_notes(&self) -> String {
        self.current_milestone()
            .map(|milestone| {
                milestone
                    .notes
                    .iter()
                    .filter(|note| !note.trim().is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    }

    /// Model-facing phase briefing and handoff context.
    pub fn phase_brief(&self) -> String {
        let Some(phase) = self.current_phase() else {
            return "Production plan is complete.".to_string();
        };
        let mut text = String::new();
        text.push_str("You are working in STUDIO production mode, one specialist role per phase.\n");
        text.push_str(&format!("Goal: {}\n", self.goal.trim()));
        text.push_str(&format!(
            "Phase {}/{}: {} ({})\n",
            self.current + 1,
            self.phase_count(),
            phase.id,
            phase.role
        ));
        text.push_str(&format!("Objective: {}\n", phase.objective));
        text.push_str(&format!("Acceptance criteria: {}\n", phase.criteria));
        if phase.review_pause {
            text.push_str("This phase can pause for user review after completion when review pauses are enabled.\n");
        }
        if phase.play_phase {
            text.push_str("The Play runtime lane is active in this phase: use pilot_play_input and pilot_guide to test and review the live experience.\n");
        }
        let memory = self.completed_memory();
        if !memory.trim().is_empty() {
            text.push_str("\nCompleted milestone memory (handoff from previous roles):\n");
            text.push_str(&memory);
        }
        let notes = self.current_notes();
        if !notes.trim().is_empty() {
            text.push_str("\nNotes for this phase:\n");
            text.push_str(&notes);
            text.push('\n');
        }
        if !self.qa_artifacts.is_empty() {
            text.push_str("\nVisual QA artifacts captured by the host:\n");
            for artifact in self.qa_artifacts.iter().rev().take(12) {
                text.push_str("- ");
                text.push_str(artifact);
                text.push('\n');
            }
        }
        text.push_str("\nUse the advertised tools to execute the phase. Do not stop at a prose answer. When the milestone meets the criteria, call pilot_studio with action='complete' and a concise summary of what was built/verified and what remains limited. Use action='pause' if you need a user decision, or action='block' with the concrete blocker. Do not invent results or skip verification.");
        text
    }

    pub fn checkpoint_snapshot(&self, revision: u64, entities: usize, now_ms: u64) -> serde_json::Value {
        json!({
            "saved_at_ms": now_ms,
            "revision": revision,
            "entities": entities,
            "plan": self,
        })
    }
}

pub fn studio_root(project_root: &Path) -> PathBuf {
    project_root.join(STUDIO_DIR)
}

pub fn studio_plan_path(project_root: &Path) -> PathBuf {
    studio_root(project_root).join("plan.json")
}

pub fn load_studio_plan(project_root: &Path) -> Result<Option<StudioPlan>, String> {
    let path = studio_plan_path(project_root);
    if !path.is_file() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(&path)
        .map_err(|error| format!("Studio plan read failed: {error}"))?;
    let plan: StudioPlan =
        serde_json::from_str(&raw).map_err(|error| format!("Studio plan parse failed: {error}"))?;
    Ok(Some(plan))
}

pub fn save_studio_plan(project_root: &Path, plan: &StudioPlan) -> Result<(), String> {
    let root = studio_root(project_root);
    std::fs::create_dir_all(&root).map_err(|error| format!("Studio folder: {error}"))?;
    let raw = serde_json::to_string_pretty(plan).map_err(|error| error.to_string())?;
    std::fs::write(root.join("plan.json"), raw).map_err(|error| format!("Studio plan save: {error}"))
}

/// Writes a project-relative checkpoint artifact for the current milestone.
pub fn write_studio_checkpoint(
    project_root: &Path,
    plan: &StudioPlan,
    revision: u64,
    entities: usize,
    now_ms: u64,
) -> Result<String, String> {
    let dir = studio_root(project_root).join("checkpoints");
    std::fs::create_dir_all(&dir).map_err(|error| format!("Studio checkpoint folder: {error}"))?;
    let phase_id = plan
        .current_phase()
        .map(|phase| phase.id)
        .unwrap_or("final");
    let file_name = format!("{}-{:02}-{}.json", plan.id, plan.current + 1, phase_id);
    let relative = format!("{STUDIO_DIR}/checkpoints/{file_name}");
    let snapshot = plan.checkpoint_snapshot(revision, entities, now_ms);
    let raw = serde_json::to_string_pretty(&snapshot).map_err(|error| error.to_string())?;
    std::fs::write(dir.join(&file_name), raw)
        .map_err(|error| format!("Studio checkpoint save: {error}"))?;
    Ok(relative)
}
