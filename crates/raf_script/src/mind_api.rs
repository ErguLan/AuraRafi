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
