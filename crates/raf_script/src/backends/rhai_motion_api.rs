//! Thin Rhai adapter; motion command validation lives in motion_api.
use super::rhai_backend::{with_ctx, RhaiResult};
use super::rhai_scene_api::vector;
use crate::motion_api::ProceduralTarget;
use crate::{NodeHandle, ScriptError};
use rhai::{Array, Dynamic, Engine, ImmutableString, INT};

fn parse_values(values: Array) -> crate::ScriptResult<Vec<f64>> {
    values
        .into_iter()
        .map(|value| {
            if value.is::<f64>() {
                Ok(value.cast::<f64>())
            } else if value.is::<INT>() {
                Ok(value.cast::<INT>() as f64)
            } else {
                Err(ScriptError::InvalidArgument(
                    "motion.tween_values_invalid: values must contain finite numbers".into(),
                ))
            }
        })
        .collect()
}

fn parse_target(target: Dynamic) -> crate::ScriptResult<ProceduralTarget> {
    if target.is::<NodeHandle>() {
        Ok(ProceduralTarget::Entity(target.cast::<NodeHandle>()))
    } else if target.is::<Array>() {
        Ok(ProceduralTarget::Point(
            vector(target.cast::<Array>())?.to_array(),
        ))
    } else {
        Err(ScriptError::InvalidArgument(
            "motion.target_invalid: expected an entity handle or [x, y, z]".into(),
        ))
    }
}

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn("motion_play", |path: ImmutableString| -> RhaiResult<()> {
        with_ctx(|ctx| ctx.play_motion_asset(&path))
    });
    engine.register_fn(
        "motion_tween_entity",
        |handle: NodeHandle,
         property: ImmutableString,
         values: Array,
         duration: f64,
         easing: ImmutableString|
         -> RhaiResult<()> {
            with_ctx(|ctx| {
                let values = parse_values(values)?;
                ctx.tween_entity(handle, &property, &values, duration, &easing)
            })
        },
    );
    engine.register_fn(
        "motion_tween_ui",
        |instance: ImmutableString,
         node: ImmutableString,
         property: ImmutableString,
         values: Array,
         duration: f64,
         easing: ImmutableString|
         -> RhaiResult<()> {
            with_ctx(|ctx| {
                let values = parse_values(values)?;
                ctx.tween_ui(&instance, &node, &property, &values, duration, &easing)
            })
        },
    );
    engine.register_fn("motion_stop", || -> RhaiResult<()> {
        with_ctx(|ctx| {
            ctx.stop_motion();
            Ok(())
        })
    });
    engine.register_fn(
        "procedural_bind",
        |handle: NodeHandle, profile: ImmutableString| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.bind_procedural_body(handle, &profile))
        },
    );
    engine.register_fn(
        "procedural_reach",
        |handle: NodeHandle,
         chain: ImmutableString,
         target: Dynamic,
         weight: f64|
         -> RhaiResult<()> {
            with_ctx(|ctx| {
                let target = parse_target(target)?;
                ctx.procedural_reach(handle, &chain, target, weight)
            })
        },
    );
    engine.register_fn(
        "procedural_look_at",
        |handle: NodeHandle, target: Dynamic, weight: f64| -> RhaiResult<()> {
            with_ctx(|ctx| {
                let target = parse_target(target)?;
                ctx.procedural_look_at(handle, target, weight)
            })
        },
    );
    engine.register_fn(
        "procedural_grip",
        |handle: NodeHandle, item: NodeHandle, socket: ImmutableString| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.procedural_grip(handle, item, &socket))
        },
    );
    engine.register_fn(
        "procedural_release",
        |handle: NodeHandle, item: NodeHandle| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.procedural_release(handle, item))
        },
    );
    engine.register_fn(
        "procedural_avoid",
        |handle: NodeHandle, target: Dynamic, radius: f64, strength: f64| -> RhaiResult<()> {
            with_ctx(|ctx| {
                let target = parse_target(target)?;
                ctx.procedural_avoid(handle, target, radius, strength)
            })
        },
    );
    engine.register_fn("procedural_clear", |handle: NodeHandle| -> RhaiResult<()> {
        with_ctx(|ctx| ctx.clear_procedural_body(handle))
    });
}
