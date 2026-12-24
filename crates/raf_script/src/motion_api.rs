//! Language-neutral RafMotion and procedural script commands.

use crate::{NodeHandle, ScriptContext, ScriptError, ScriptResult};
use raf_assets::motion_asset::MAX_MOTION_REFERENCE_BYTES;
use raf_core::motion::{
    MotionCommand, MotionEasing, MotionTarget, ProceduralCommand, MAX_BODY_NAME_BYTES,
    MAX_MOTION_DURATION, MAX_MOTION_NAME_BYTES, MAX_MOTION_PROPERTY_BYTES,
};
use uuid::Uuid;

fn invalid(message: impl Into<String>) -> ScriptError {
    ScriptError::InvalidArgument(message.into())
}

/// Resolved procedural target supplied by a language adapter.
#[derive(Debug, Clone, Copy)]
pub enum ProceduralTarget {
    Entity(NodeHandle),
    Point([f32; 3]),
}

fn finite_f32(value: f64, message: &str) -> ScriptResult<f32> {
    let cast = value as f32;
    if value.is_finite() && cast.is_finite() {
        Ok(cast)
    } else {
        Err(invalid(message))
    }
}

fn finite_weight(weight: f64) -> ScriptResult<f32> {
    let weight = finite_f32(weight, "motion.weight_invalid: weight must be finite")?;
    Ok(weight.clamp(0.0, 1.0))
}

fn validate_body_name<'a>(value: &'a str, label: &str) -> ScriptResult<&'a str> {
    if value.trim().is_empty() || value.len() > MAX_BODY_NAME_BYTES {
        return Err(invalid(format!(
            "motion.name_invalid: {label} must contain 1..{MAX_BODY_NAME_BYTES} bytes"
        )));
    }
    Ok(value)
}

fn validate_reference<'a>(value: &'a str, label: &str) -> ScriptResult<&'a str> {
    if value.trim().is_empty() || value.len() > MAX_MOTION_REFERENCE_BYTES {
        return Err(invalid(format!(
            "motion.reference_invalid: {label} must contain 1..{MAX_MOTION_REFERENCE_BYTES} bytes"
        )));
    }
    Ok(value)
}

fn validate_ui_part(value: &str, label: &str) -> ScriptResult<()> {
    if value.trim().is_empty() || value.len() > MAX_MOTION_NAME_BYTES {
        return Err(invalid(format!(
            "motion.ui_name_invalid: {label} must contain 1..{MAX_MOTION_NAME_BYTES} bytes"
        )));
    }
    Ok(())
}

/// Validate and convert 1..=4 numbers into a tween value, padding zeros.
pub fn tween_values(values: &[f64]) -> ScriptResult<[f32; 4]> {
    if values.is_empty() || values.len() > 4 {
        return Err(invalid(
            "motion.tween_values_invalid: tween requires 1..=4 values",
        ));
    }
    let mut result = [0.0_f32; 4];
    for (index, value) in values.iter().copied().enumerate() {
        result[index] = finite_f32(
            value,
            "motion.tween_values_invalid: tween values must be finite",
        )?;
    }
    Ok(result)
}

fn parse_easing_numbers(value: &str, count: usize, label: &str) -> ScriptResult<Vec<f32>> {
    let parts: Vec<&str> = value.split(',').collect();
    if parts.len() != count {
        return Err(invalid(format!(
            "motion.easing_invalid: {label} requires {count} comma-separated numbers"
        )));
    }
    parts
        .into_iter()
        .map(|part| {
            let number: f32 = part.trim().parse().map_err(|_| {
                invalid(format!(
                    "motion.easing_invalid: {label} contains a non-number"
                ))
            })?;
            if !number.is_finite() {
                return Err(invalid(format!(
                    "motion.easing_invalid: {label} values must be finite"
                )));
            }
            Ok(number)
        })
        .collect()
}

/// Parse a script easing declaration into the shared motion easing enum.
pub fn parse_easing(value: &str) -> ScriptResult<MotionEasing> {
    let value = value.trim();
    let easing = match value {
        "linear" => MotionEasing::Linear,
        "ease_in" => MotionEasing::EaseIn,
        "ease_out" => MotionEasing::EaseOut,
        "ease_in_out" => MotionEasing::EaseInOut,
        "step" => MotionEasing::Step,
        _ => {
            if let Some(parts) = value.strip_prefix("bezier:") {
                let values = parse_easing_numbers(parts, 4, "bezier easing (x1,y1,x2,y2)")?;
                MotionEasing::CubicBezier {
                    x1: values[0],
                    y1: values[1],
                    x2: values[2],
                    y2: values[3],
                }
            } else if let Some(parts) = value.strip_prefix("spring:") {
                let values =
                    parse_easing_numbers(parts, 3, "spring easing (stiffness,damping,mass)")?;
                MotionEasing::Spring {
                    stiffness: values[0],
                    damping: values[1],
                    mass: values[2],
                }
            } else {
                return Err(invalid(format!(
                    "motion.easing_invalid: unsupported easing '{value}'"
                )));
            }
        }
    };
    easing
        .validate()
        .map_err(|error| invalid(format!("motion.easing_invalid: {error}")))?;
    Ok(easing)
}

fn validate_property(target: &MotionTarget, property: &str) -> ScriptResult<String> {
    let property = property.trim();
    if property.is_empty() || property.len() > MAX_MOTION_PROPERTY_BYTES {
        return Err(invalid(format!(
            "motion.property_invalid: property must contain 1..{MAX_MOTION_PROPERTY_BYTES} bytes"
        )));
    }
    if !target.supports_property(property) {
        return Err(invalid(format!(
            "motion.property_unsupported: property '{property}' is not supported for this target"
        )));
    }
    Ok(property.to_string())
}

fn target_parts(
    ctx: &ScriptContext<'_>,
    target: ProceduralTarget,
) -> ScriptResult<(Option<Uuid>, [f32; 3])> {
    match target {
        ProceduralTarget::Entity(handle) => Ok((Some(handle.uuid(ctx)?), [0.0; 3])),
        ProceduralTarget::Point(point) => {
            if point.iter().all(|value| value.is_finite()) {
                Ok((None, point))
            } else {
                Err(invalid(
                    "motion.target_invalid: target point must be finite",
                ))
            }
        }
    }
}

impl ScriptContext<'_> {
    /// Queue a .rafmotion clip playback command.
    pub fn play_motion_asset(&mut self, path: &str) -> ScriptResult<()> {
        let path = validate_reference(path, "motion path")?;
        self.view.motion_commands.push(MotionCommand::PlayAsset {
            path: path.to_string(),
        });
        Ok(())
    }

    fn queue_tween(
        &mut self,
        target: MotionTarget,
        property: &str,
        values: &[f64],
        duration: f64,
        easing: &str,
    ) -> ScriptResult<()> {
        let to = tween_values(values)?;
        let easing = parse_easing(easing)?;
        let property = validate_property(&target, property)?;
        if !duration.is_finite() || duration < 0.0 || duration > f64::from(MAX_MOTION_DURATION) {
            return Err(invalid(format!(
                "motion.duration_invalid: duration must be finite and in [0, {MAX_MOTION_DURATION}]"
            )));
        }
        self.view.motion_commands.push(MotionCommand::Tween {
            target,
            property,
            to,
            duration: duration as f32,
            easing,
        });
        Ok(())
    }

    /// Queue an entity property tween.
    pub fn tween_entity(
        &mut self,
        handle: NodeHandle,
        property: &str,
        values: &[f64],
        duration: f64,
        easing: &str,
    ) -> ScriptResult<()> {
        let uuid = handle.uuid(self)?;
        self.queue_tween(
            MotionTarget::Entity { uuid },
            property,
            values,
            duration,
            easing,
        )
    }

    /// Queue a RafUI node property tween.
    pub fn tween_ui(
        &mut self,
        instance: &str,
        node: &str,
        property: &str,
        values: &[f64],
        duration: f64,
        easing: &str,
    ) -> ScriptResult<()> {
        validate_ui_part(instance, "instance")?;
        validate_ui_part(node, "node")?;
        self.queue_tween(
            MotionTarget::Ui {
                instance: instance.to_string(),
                node: node.to_string(),
            },
            property,
            values,
            duration,
            easing,
        )
    }

    /// Queue a stop command for every timeline and tween.
    pub fn stop_motion(&mut self) {
        self.view
            .motion_commands
            .push(MotionCommand::Stop { target: None });
    }

    /// Bind a .rafbody profile to an actor entity.
    pub fn bind_procedural_body(&mut self, handle: NodeHandle, profile: &str) -> ScriptResult<()> {
        let actor = handle.uuid(self)?;
        let profile = validate_reference(profile, "body profile")?;
        self.view
            .procedural_commands
            .push(ProceduralCommand::BindBody {
                actor,
                profile: profile.to_string(),
            });
        Ok(())
    }

    /// Queue a procedural reach target on one body chain.
    pub fn procedural_reach(
        &mut self,
        handle: NodeHandle,
        chain: &str,
        target: ProceduralTarget,
        weight: f64,
    ) -> ScriptResult<()> {
        let actor = handle.uuid(self)?;
        let chain = validate_body_name(chain, "chain")?;
        let weight = finite_weight(weight)?;
        let (target_entity, target) = target_parts(self, target)?;
        self.view
            .procedural_commands
            .push(ProceduralCommand::Reach {
                actor,
                chain: chain.to_string(),
                target_entity,
                target,
                weight,
            });
        Ok(())
    }

    /// Queue a procedural look-at target for an actor.
    pub fn procedural_look_at(
        &mut self,
        handle: NodeHandle,
        target: ProceduralTarget,
        weight: f64,
    ) -> ScriptResult<()> {
        let actor = handle.uuid(self)?;
        let weight = finite_weight(weight)?;
        let (target_entity, target) = target_parts(self, target)?;
        self.view
            .procedural_commands
            .push(ProceduralCommand::LookAt {
                actor,
                target_entity,
                target,
                weight,
            });
        Ok(())
    }

    /// Queue a grip attachment of an item to an actor socket.
    pub fn procedural_grip(
        &mut self,
        handle: NodeHandle,
        item: NodeHandle,
        socket: &str,
    ) -> ScriptResult<()> {
        let actor = handle.uuid(self)?;
        let item = item.uuid(self)?;
        let socket = validate_body_name(socket, "socket")?;
        self.view.procedural_commands.push(ProceduralCommand::Grip {
            actor,
            item,
            socket: socket.to_string(),
        });
        Ok(())
    }

    /// Queue a grip release for an item held by an actor.
    pub fn procedural_release(&mut self, handle: NodeHandle, item: NodeHandle) -> ScriptResult<()> {
        let actor = handle.uuid(self)?;
        let item = item.uuid(self)?;
        self.view
            .procedural_commands
            .push(ProceduralCommand::Release { actor, item });
        Ok(())
    }

    /// Queue an active procedural avoidance task for an actor.
    pub fn procedural_avoid(
        &mut self,
        handle: NodeHandle,
        target: ProceduralTarget,
        radius: f64,
        strength: f64,
    ) -> ScriptResult<()> {
        let actor = handle.uuid(self)?;
        let (obstacle, point) = target_parts(self, target)?;
        let radius = finite_f32(
            radius,
            "motion.avoid_radius_invalid: avoid radius must be finite",
        )?;
        if radius < 0.0 {
            return Err(invalid(
                "motion.avoid_radius_invalid: avoid radius must be non-negative",
            ));
        }
        let strength = finite_f32(
            strength,
            "motion.avoid_strength_invalid: avoid strength must be finite",
        )?;
        self.view
            .procedural_commands
            .push(ProceduralCommand::Avoid {
                actor,
                obstacle,
                point,
                radius,
                strength,
                active: true,
            });
        Ok(())
    }

    /// Queue a clear command removing every procedural layer task for an actor.
    pub fn clear_procedural_body(&mut self, handle: NodeHandle) -> ScriptResult<()> {
        let actor = handle.uuid(self)?;
        self.view
            .procedural_commands
            .push(ProceduralCommand::Clear { actor });
        Ok(())
    }
}
