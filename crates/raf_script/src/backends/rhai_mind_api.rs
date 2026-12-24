//! Thin Rhai adapter; validation and command queues live in mind_api.
use super::rhai_backend::{to_map, with_ctx, RhaiResult};
use crate::NodeHandle;
use rhai::{Engine, ImmutableString, Map};

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn(
        "mind_emit_stimulus",
        |kind: ImmutableString, x: f64, y: f64, z: f64, strength: f64| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.emit_mind_stimulus(&kind, [x, y, z], strength, 0.0))
        },
    );
    engine.register_fn(
        "mind_emit_stimulus",
        |kind: ImmutableString,
         x: f64,
         y: f64,
         z: f64,
         strength: f64,
         radius: f64|
         -> RhaiResult<()> {
            with_ctx(|ctx| ctx.emit_mind_stimulus(&kind, [x, y, z], strength, radius))
        },
    );
    engine.register_fn(
        "mind_emit_noise",
        |x: f64, y: f64, z: f64, loudness: f64| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.emit_mind_noise([x, y, z], loudness))
        },
    );
    engine.register_fn(
        "mind_force_action",
        |handle: NodeHandle, action: ImmutableString| -> RhaiResult<()> {
            with_ctx(|ctx| handle.force_mind_action(ctx, &action))
        },
    );
    engine.register_fn("mind_clear", |handle: NodeHandle| -> RhaiResult<()> {
        with_ctx(|ctx| handle.clear_mind_stimuli(ctx))
    });
    engine.register_fn("mind_state", |handle: NodeHandle| -> RhaiResult<Map> {
        with_ctx(|ctx| handle.mind_state(&*ctx).map(to_map))
    });
}
