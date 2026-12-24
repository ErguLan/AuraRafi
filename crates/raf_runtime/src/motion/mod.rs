//! RafMotion runtime layer for AuraRafi.
//!
//! `MotionRuntime` owns timeline playback, entity/UI tweens and the procedural
//! body layer. Timelines and tweens run first; UI edits are batched through
//! `UiGameRuntime::edit`; procedural IK, look/avoid and grips run last so the
//! procedural layer has priority over timeline-driven transforms.

mod procedural;
mod timeline;
mod tween;
mod ui_apply;
mod util;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use raf_core::motion::{
    MotionCommand, MotionEvent, MotionTarget, ProceduralCommand, MAX_MOTION_DURATION,
};
use raf_core::scene::SceneGraph;
use raf_ui::game_ui::UiGameRuntime;
use serde_json::{json, Value};

use procedural::ProceduralLayer;
use timeline::TimelinePlayback;
use tween::EntityTween;
use ui_apply::{
    apply_pending_ui, queue_ui_property, read_ui_property, PendingUi, UiProperty, UiTweenState,
};
use util::{apply_entity_property, read_entity_property};

const MAX_ACTIVE_TIMELINES: usize = 16;
const MAX_ACTIVE_TWEENS: usize = 128;

/// Runtime motion owner. Prepared without loading mandatory assets; asset
/// references are resolved lazily against `project_root`.
///
/// `revision` advances whenever an accepted command, procedural command or
/// active tick mutates scene or UI state. Hosts combine it in their
/// presentation revision so retained packets rebuild during motion while idle
/// ticks keep the previous revision.
pub struct MotionRuntime {
    project_root: PathBuf,
    timelines: Vec<TimelinePlayback>,
    entity_tweens: Vec<EntityTween>,
    ui_tweens: Vec<UiTweenState>,
    procedural: ProceduralLayer,
    revision: u64,
}

impl MotionRuntime {
    /// Prepare an empty motion runtime bound to the project root.
    pub fn prepare(_scene: &SceneGraph, project_root: &Path) -> (Self, Vec<String>) {
        (
            Self {
                project_root: project_root.to_path_buf(),
                timelines: Vec::new(),
                entity_tweens: Vec::new(),
                ui_tweens: Vec::new(),
                procedural: ProceduralLayer::default(),
                revision: 0,
            },
            Vec::new(),
        )
    }

    /// Apply a timeline, tween or global stop command.
    pub fn apply_command(
        &mut self,
        cmd: MotionCommand,
        scene: &mut SceneGraph,
        ui: &mut UiGameRuntime,
    ) -> Result<(), String> {
        let result = self.apply_command_inner(cmd, scene, ui);
        if result.is_ok() {
            self.revision = self.revision.wrapping_add(1);
        }
        result
    }

    fn apply_command_inner(
        &mut self,
        cmd: MotionCommand,
        scene: &mut SceneGraph,
        ui: &mut UiGameRuntime,
    ) -> Result<(), String> {
        match cmd {
            MotionCommand::PlayAsset { path } => {
                if self.timelines.len() >= MAX_ACTIVE_TIMELINES {
                    return Err(format!(
                        "motion.timeline_budget: at most {MAX_ACTIVE_TIMELINES} active timelines are supported."
                    ));
                }
                let (reference, clip) =
                    raf_assets::motion_asset::load_motion(&self.project_root, &path)?;
                let playback = TimelinePlayback::new(reference, clip)?;
                self.timelines.push(playback);
                Ok(())
            }
            MotionCommand::Tween {
                target,
                property,
                to,
                duration,
                easing,
            } => {
                if !target.supports_property(&property) {
                    return Err(format!(
                        "motion.property_unsupported: property '{property}' is not supported for this target."
                    ));
                }
                if to.iter().any(|value| !value.is_finite()) {
                    return Err(
                        "motion.tween_value_invalid: tween target values must be finite."
                            .to_string(),
                    );
                }
                if !duration.is_finite() || duration < 0.0 || duration > MAX_MOTION_DURATION {
                    return Err(format!(
                        "motion.tween_duration_invalid: tween duration must be finite and in [0, {MAX_MOTION_DURATION}]."
                    ));
                }
                easing
                    .validate()
                    .map_err(|error| format!("motion.tween_easing_invalid: {error}"))?;
                match target {
                    MotionTarget::Entity { uuid } => {
                        let Some(start) = read_entity_property(scene, uuid, &property) else {
                            return Err(format!(
                                "motion.entity_missing: entity {uuid} was not found."
                            ));
                        };
                        if duration <= f32::EPSILON {
                            let _ = apply_entity_property(scene, uuid, &property, to);
                        } else {
                            if self.entity_tweens.len() >= MAX_ACTIVE_TWEENS {
                                return Err(format!(
                                    "motion.tween_budget: at most {MAX_ACTIVE_TWEENS} active tweens are supported."
                                ));
                            }
                            self.entity_tweens.push(EntityTween::new(
                                uuid, property, start, to, duration, easing,
                            ));
                        }
                        Ok(())
                    }
                    MotionTarget::Ui { instance, node } => {
                        let property = UiProperty::parse(&property).ok_or_else(|| {
                            "motion.property_unsupported: UI property is not supported."
                                .to_string()
                        })?;
                        let current = read_ui_property(ui, &instance, &node, property)?;
                        let value = to[0];
                        if duration <= f32::EPSILON {
                            let mut pending = PendingUi::new();
                            queue_ui_property(
                                &mut pending,
                                &instance,
                                &node,
                                property,
                                value,
                            );
                            apply_pending_ui(ui, pending);
                        } else {
                            if self.ui_tweens.len() >= MAX_ACTIVE_TWEENS {
                                return Err(format!(
                                    "motion.tween_budget: at most {MAX_ACTIVE_TWEENS} active tweens are supported."
                                ));
                            }
                            let tween = UiTweenState::new(
                                instance,
                                node,
                                property,
                                current,
                                value,
                                duration,
                                easing,
                            )?;
                            self.ui_tweens.push(tween);
                        }
                        Ok(())
                    }
                }
            }
            MotionCommand::Stop { target } => {
                match target {
                    None => {
                        self.timelines.clear();
                        self.entity_tweens.clear();
                        self.ui_tweens.clear();
                    }
                    Some(target) => {
                        self.timelines
                            .retain(|playback| !playback.has_target(&target));
                        self.entity_tweens
                            .retain(|tween| !tween.matches(&target));
                        self.ui_tweens.retain(|tween| !tween.matches(&target));
                    }
                }
                Ok(())
            }
        }
    }

    /// Apply one procedural command to the bound body layer.
    pub fn apply_procedural(
        &mut self,
        cmd: ProceduralCommand,
        scene: &mut SceneGraph,
    ) -> Result<(), String> {
        let result = self
            .procedural
            .apply_command(cmd, scene, &self.project_root);
        if result.is_ok() {
            self.revision = self.revision.wrapping_add(1);
        }
        result
    }

    /// Advance timelines, entity/UI tweens and procedural tasks by `dt`.
    ///
    /// Returns timed clip events whose crossing occurred during this tick,
    /// ordered by crossing time. Looping clips fire once per cycle crossing.
    pub fn tick(
        &mut self,
        dt: f32,
        scene: &mut SceneGraph,
        ui: &mut UiGameRuntime,
    ) -> Vec<MotionEvent> {
        let was_active = self.has_active();
        let dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
        let mut pending_ui: PendingUi = BTreeMap::new();
        let mut emitted: Vec<(f32, MotionEvent)> = Vec::new();

        let mut finished_timelines = Vec::new();
        for (index, playback) in self.timelines.iter_mut().enumerate() {
            let (events, finished) = playback.tick(dt, scene, &mut pending_ui);
            emitted.extend(events);
            if finished {
                finished_timelines.push(index);
            }
        }
        for index in finished_timelines.into_iter().rev() {
            self.timelines.remove(index);
        }

        let mut finished_entity = Vec::new();
        for (index, tween) in self.entity_tweens.iter_mut().enumerate() {
            tween.advance(dt, scene);
            if tween.is_finished() {
                finished_entity.push(index);
            }
        }
        for index in finished_entity.into_iter().rev() {
            self.entity_tweens.remove(index);
        }

        let mut finished_ui = Vec::new();
        for (index, tween) in self.ui_tweens.iter_mut().enumerate() {
            tween.advance(dt, &mut pending_ui);
            if tween.is_finished() {
                finished_ui.push(index);
            }
        }
        for index in finished_ui.into_iter().rev() {
            self.ui_tweens.remove(index);
        }

        apply_pending_ui(ui, pending_ui);
        self.procedural.tick(scene);

        emitted.sort_by(|left, right| {
            left.0
                .partial_cmp(&right.0)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if was_active || self.has_active() {
            self.revision = self.revision.wrapping_add(1);
        }
        emitted.into_iter().map(|(_, event)| event).collect()
    }

    /// Revision counter advanced by applied motion commands and active ticks.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// True when a timeline, tween, procedural task or grip is active.
    pub fn has_active(&self) -> bool {
        !self.timelines.is_empty()
            || !self.entity_tweens.is_empty()
            || !self.ui_tweens.is_empty()
            || self.procedural.has_active()
    }

    /// Deterministic diagnostic snapshot of all motion state.
    pub fn snapshot(&self) -> Value {
        let active = self.has_active();
        let timelines: Vec<Value> = self.timelines.iter().map(|item| item.snapshot()).collect();
        let entity_tweens: Vec<Value> =
            self.entity_tweens.iter().map(|item| item.snapshot()).collect();
        let ui_tweens: Vec<Value> = self.ui_tweens.iter().map(|item| item.snapshot()).collect();
        json!({
            "project_root": self.project_root.to_string_lossy().to_string(),
            "revision": self.revision,
            "active": active,
            "timelines": timelines,
            "entity_tweens": entity_tweens,
            "ui_tweens": ui_tweens,
            "procedural": self.procedural.snapshot(),
        })
    }
}