//! Rhai syntax only; all validation and scope rules live in the shared Host API.
use super::rhai_backend::{from_dynamic, to_dynamic, with_ctx, RhaiResult};
use crate::ScriptValue;
use rhai::{Dynamic, Engine, ImmutableString};
pub(super) fn register(engine: &mut Engine) {
    engine.register_fn(
        "get_environment",
        |path: ImmutableString| -> RhaiResult<Dynamic> {
            with_ctx(|ctx| ctx.get_environment(&path).map(to_dynamic))
        },
    );
    engine.register_fn(
        "set_environment",
        |path: ImmutableString, value: Dynamic| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.set_environment(&path, from_dynamic(value)?))
        },
    );
    engine.register_fn(
        "set_environment_batch",
        |patch: rhai::Map| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.set_environment_batch(from_dynamic(Dynamic::from_map(patch))?))
        },
    );
    engine.register_fn(
        "get_view_environment",
        |path: ImmutableString| -> RhaiResult<Dynamic> {
            with_ctx(|ctx| ctx.get_view_environment(&path).map(to_dynamic))
        },
    );
    engine.register_fn(
        "set_view_environment",
        |path: ImmutableString, value: Dynamic| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.set_view_environment(&path, from_dynamic(value)?))
        },
    );
    // Phase at the current sun elevation. The sky.phase_changed event is
    // NOT emitted here: detection belongs to the runtime tick that advances
    // the environment, which is outside this backend file.
    engine.register_fn(
        "environment_phase",
        || -> RhaiResult<Dynamic> {
            with_ctx(|ctx| {
                let env = ctx.scene.environment().clone();
                let info = env.cycle_phase_info();
                Ok(to_dynamic(ScriptValue::Record(
                    std::collections::BTreeMap::from([
                        (
                            "phase_index".to_string(),
                            ScriptValue::Int(info.phase_index as i64),
                        ),
                        (
                            "phase_name_key".to_string(),
                            ScriptValue::String(info.phase_name_key),
                        ),
                        (
                            "day_progress".to_string(),
                            ScriptValue::Float(info.day_progress),
                        ),
                        (
                            "sun_elevation".to_string(),
                            ScriptValue::Float(info.sun_elevation),
                        ),
                        ("is_night".to_string(), ScriptValue::Bool(info.is_night)),
                    ]),
                )))
            })
        },
    );
    engine.register_fn("clear_view_environment", || -> RhaiResult<()> {
        with_ctx(|ctx| ctx.clear_view_environment(None))
    });
    engine.register_fn(
        "clear_view_environment",
        |path: ImmutableString| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.clear_view_environment(Some(&path)))
        },
    );
}
