//! Host operations for wheeled bodies: controls, telemetry and reset.
//!
//! The component is `SceneNode.vehicle`; the mass is always
//! `RigidBody.mass`. These functions only validate and stage requests. The
//! fixed-step runtime applies them to the solver.

use crate::{
    NodeHandle, ScriptContext, ScriptError, ScriptResult,
};
use raf_core::scene::vehicle::{VehicleControls, VehicleState, VehicleTelemetry};
use raf_core::scene::{RigidBodyType, SceneNodeId};
use uuid::Uuid;

fn invalid(message: &str) -> ScriptError {
    ScriptError::InvalidArgument(message.into())
}

fn vehicle_target(ctx: &ScriptContext<'_>, owner: &NodeHandle) -> ScriptResult<(SceneNodeId, Uuid)> {
    let id = owner.resolve(ctx)?;
    let node = ctx
        .scene
        .get(id)
        .ok_or_else(|| invalid("Vehicle entity was deleted"))?;
    if node.vehicle.is_none() {
        return Err(invalid("Entity has no vehicle component"));
    }
    let body = &node.rigid_body;
    if !body.enabled
        || body.body_type != RigidBodyType::Dynamic
        || body.is_character
    {
        return Err(invalid(
            "Vehicle body must be an enabled dynamic rigid body",
        ));
    }
    if !body.mass.is_finite() || body.mass <= 0.0 {
        return Err(invalid(
            "Vehicle body requires a positive RigidBody.mass",
        ));
    }
    Ok((id, node.uuid))
}

impl NodeHandle {
    /// Stages a full control set for the next fixed tick. Values are validated,
    /// not clamped: out-of-range or non-finite input is an error.
    pub fn set_vehicle_controls(
        &self,
        ctx: &mut ScriptContext<'_>,
        controls: VehicleControls,
    ) -> ScriptResult<()> {
        controls.validate().map_err(invalid)?;
        let (_, uuid) = vehicle_target(ctx, self)?;
        ctx.view.vehicle.controls.insert(uuid, controls);
        Ok(())
    }

    /// Removes a script override so the generic input mapping applies again.
    pub fn clear_vehicle_controls(&self, ctx: &mut ScriptContext<'_>) -> ScriptResult<()> {
        let (_, uuid) = vehicle_target(ctx, self)?;
        ctx.view.vehicle.controls.remove(&uuid);
        Ok(())
    }

    /// Clears controls and asks the runtime to forget gear/steering/suspension
    /// history for this body at the next fixed tick.
    pub fn reset_vehicle(&self, ctx: &mut ScriptContext<'_>) -> ScriptResult<()> {
        let (_, uuid) = vehicle_target(ctx, self)?;
        ctx.view.vehicle.controls.remove(&uuid);
        if !ctx.view.vehicle.resets.contains(&uuid) {
            if ctx.view.vehicle.resets.len() >= 256 {
                return Err(invalid("Vehicle reset queue limit exceeded"));
            }
            ctx.view.vehicle.resets.push(uuid);
        }
        Ok(())
    }

    /// Last fixed-tick telemetry. Before the first tick this returns configured
    /// zero values with the single RigidBody mass source.
    pub fn vehicle_telemetry(&self, ctx: &ScriptContext<'_>) -> ScriptResult<VehicleTelemetry> {
        let (id, uuid) = vehicle_target(ctx, self)?;
        if let Some(telemetry) = ctx.view.vehicle.telemetry.get(&uuid) {
            return Ok(*telemetry);
        }
        let node = ctx
            .scene
            .get(id)
            .ok_or_else(|| invalid("Vehicle entity was deleted"))?;
        let wheel_count = node
            .vehicle
            .as_ref()
            .map(|vehicle| vehicle.wheels.len())
            .unwrap_or(0);
        let state = VehicleState {
            wheel_count,
            ..VehicleState::default()
        };
        Ok(VehicleTelemetry::from_state(
            uuid,
            node.rigid_body.mass,
            &state,
        ))
    }
}
