//! Language-neutral RafMind script commands and state queries.

use crate::{NodeHandle, ScriptContext, ScriptError, ScriptResult, ScriptValue};
use raf_core::mind::MindCommand;
use raf_core::scene::VariableValue;
use std::collections::BTreeMap;

const MAX_STIMULUS_KIND_BYTES: usize = 64;
const MAX_ACTION_NAME_BYTES: usize = 128;

fn invalid(message: impl Into<String>) -> ScriptError {
    ScriptError::InvalidArgument(message.into())
}

fn finite_f32(value: f64, message: &str) -> ScriptResult<f32> {
    let cast = value as f32;
    if value.is_finite() && cast.is_finite() {
        Ok(cast)
    } else {
        Err(invalid(message))
    }
}

fn finite_position(position: [f64; 3]) -> ScriptResult<[f32; 3]> {
    Ok([
        finite_f32(position[0], "mind.stimulus position must be finite")?,
        finite_f32(position[1], "mind.stimulus position must be finite")?,
        finite_f32(position[2], "mind.stimulus position must be finite")?,
    ])
}

impl ScriptContext<'_> {
    /// Queue a spatial stimulus for the RafMind runtime.
    ///
    /// A radius of `0.0` means no explicit delivery radius; the runtime then
    /// falls back to each agent's `hearing_radius`. Positive radii cap
    /// delivery, and sound/alarm stimuli stay capped by `hearing_radius`.
    pub fn emit_mind_stimulus(
        &mut self,
        kind: &str,
        position: [f64; 3],
        strength: f64,
        radius: f64,
    ) -> ScriptResult<()> {
        let kind = kind.trim();
        if kind.is_empty() || kind.len() > MAX_STIMULUS_KIND_BYTES {
            return Err(invalid(format!(
                "mind.stimulus_kind_invalid: kind must contain 1..{MAX_STIMULUS_KIND_BYTES} bytes"
            )));
        }
        let position = finite_position(position)?;
        let strength = finite_f32(strength, "mind.stimulus strength must be finite")?;
        let radius = finite_f32(radius, "mind.stimulus radius must be finite")?;
        if radius < 0.0 {
            return Err(invalid(
                "mind.stimulus_radius_invalid: radius must be non-negative",
            ));
        }
        self.view.mind_commands.push(MindCommand::EmitStimulus {
            kind: kind.to_string(),
            strength,
            position,
            source: None,
            radius,
        });
        Ok(())
    }

    /// Queue a sound stimulus for the RafMind runtime.
    ///
    /// Queues kind `"sound"` with `loudness` as strength and radius `0.0`,
    /// which lets every agent within its own `hearing_radius` hear it.
    pub fn emit_mind_noise(&mut self, position: [f64; 3], loudness: f64) -> ScriptResult<()> {
        let position = finite_position(position)?;
        let strength = finite_f32(loudness, "mind noise loudness must be finite")?;
        self.view.mind_commands.push(MindCommand::EmitStimulus {
            kind: "sound".to_string(),
            strength,
            position,
            source: None,
            radius: 0.0,
        });
        Ok(())
    }
}

impl NodeHandle {
    /// Queue a forced action for this RafMind actor.
    pub fn force_mind_action(&self, ctx: &mut ScriptContext<'_>, action: &str) -> ScriptResult<()> {
        let actor = self.uuid(ctx)?;
        let action = action.trim();
        if action.is_empty() || action.len() > MAX_ACTION_NAME_BYTES {
            return Err(invalid(format!(
                "mind.action_invalid: action must contain 1..{MAX_ACTION_NAME_BYTES} bytes"
            )));
        }
        ctx.view.mind_commands.push(MindCommand::ForceAction {
            actor,
            action: action.to_string(),
        });
        Ok(())
    }

    /// Queue a pending-stimuli clear for this RafMind actor.
    pub fn clear_mind_stimuli(&self, ctx: &mut ScriptContext<'_>) -> ScriptResult<()> {
        let actor = self.uuid(ctx)?;
        ctx.view
            .mind_commands
            .push(MindCommand::ClearStimuli { actor });
        Ok(())
    }

    /// Read scene variables whose names start with "mind.".
    pub fn mind_state(
        &self,
        ctx: &ScriptContext<'_>,
    ) -> ScriptResult<BTreeMap<String, ScriptValue>> {
        let id = self.resolve(ctx)?;
        let node = ctx
            .scene
            .get(id)
            .ok_or(ScriptError::InvalidHandle(self.raw()))?;
        let mut state = BTreeMap::new();
        for variable in &node.variables {
            if !variable.name.starts_with("mind.") {
                continue;
            }
            let value = match &variable.value {
                VariableValue::Text(text) => ScriptValue::String(text.clone()),
                VariableValue::Number(number) => ScriptValue::Float(*number),
                VariableValue::Bool(flag) => ScriptValue::Bool(*flag),
                VariableValue::Entity(Some(uuid)) => ScriptValue::String(uuid.to_string()),
                VariableValue::Entity(None) => ScriptValue::None,
            };
            state.insert(variable.name.clone(), value);
        }
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host_api::ScriptEventQueue;
    use crate::view::RuntimeViewState;
    use crate::{AudioCommandQueue, InputSnapshot, TimeInfo};
    use raf_core::scene::SceneGraph;

    fn context(scene: &mut SceneGraph, run: impl FnOnce(&mut ScriptContext<'_>)) {
        let mut view = RuntimeViewState::default();
        let input = InputSnapshot::default();
        let mut audio = AudioCommandQueue::default();
        let mut events = ScriptEventQueue::default();
        run(&mut ScriptContext {
            scene,
            view: &mut view,
            input: &input,
            audio: &mut audio,
            events: &mut events,
            time: TimeInfo::default(),
            instance_id: 1,
            owner: None,
            behavior_source: None,
            entity_limit: 16,
            cancellation: None,
            deadline: None,
            navigation: None,
        });
    }

    #[test]
    fn emit_mind_noise_queues_sound_with_zero_radius_for_hearing_limit() {
        let mut scene = SceneGraph::new();
        context(&mut scene, |ctx| {
            ctx.emit_mind_noise([1.0, 2.0, 3.0], 0.75).unwrap();
            assert_eq!(
                ctx.view.mind_commands,
                vec![MindCommand::EmitStimulus {
                    kind: "sound".to_string(),
                    strength: 0.75,
                    position: [1.0, 2.0, 3.0],
                    source: None,
                    radius: 0.0,
                }]
            );
        });
    }

    #[test]
    fn emit_mind_stimulus_preserves_explicit_radius_and_validates() {
        let mut scene = SceneGraph::new();
        context(&mut scene, |ctx| {
            ctx.emit_mind_stimulus("alarm", [0.0, 1.0, -2.0], 0.5, 4.0)
                .unwrap();
            ctx.emit_mind_stimulus("visual", [0.0, 1.0, 0.0], 0.25, 0.0)
                .unwrap();
            assert_eq!(
                ctx.view.mind_commands,
                vec![
                    MindCommand::EmitStimulus {
                        kind: "alarm".to_string(),
                        strength: 0.5,
                        position: [0.0, 1.0, -2.0],
                        source: None,
                        radius: 4.0,
                    },
                    MindCommand::EmitStimulus {
                        kind: "visual".to_string(),
                        strength: 0.25,
                        position: [0.0, 1.0, 0.0],
                        source: None,
                        radius: 0.0,
                    },
                ]
            );
            assert!(ctx
                .emit_mind_stimulus("sound", [0.0, 0.0, 0.0], 1.0, -0.5)
                .is_err());
            assert!(ctx.emit_mind_noise([0.0, 0.0, f64::INFINITY], 1.0).is_err());
        });
    }
}
