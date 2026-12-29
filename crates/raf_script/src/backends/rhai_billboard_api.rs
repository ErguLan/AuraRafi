//! Rhai registration for the billboard node API.
//!
//! Global helpers match the flat style used by the scripting host. The static
//! billboard module exposes the same operations as billboard::set_*.

use super::rhai_backend::{with_ctx, RhaiResult};
use crate::NodeHandle;
use rhai::{Engine, Module};

fn tint_array(values: rhai::Array) -> RhaiResult<[u8; 4]> {
    if values.len() != 4 {
        return Err("billboard tint must be [r, g, b, a] with channels 0..=255".into());
    }
    let mut tint = [0u8; 4];
    for (index, value) in values.iter().enumerate() {
        let channel = value
            .as_int()
            .ok()
            .or_else(|| value.as_float().ok().map(|number| number.round() as i64))
            .ok_or("billboard tint channels must be numbers 0..=255")?;
        if !(0..=255).contains(&channel) {
            return Err("billboard tint channels must be between 0 and 255".into());
        }
        tint[index] = channel as u8;
    }
    Ok(tint)
}

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn(
        "billboard_set_visible",
        |handle: NodeHandle, visible: bool| -> RhaiResult<()> {
            with_ctx(|ctx| handle.billboard_set_visible(ctx, visible))
        },
    );
    engine.register_fn(
        "billboard_set_tint",
        |handle: NodeHandle, tint: rhai::Array| -> RhaiResult<()> {
            let tint = tint_array(tint)?;
            with_ctx(|ctx| handle.billboard_set_tint(ctx, tint))
        },
    );
    engine.register_fn(
        "billboard_set_frame",
        |handle: NodeHandle, frame: i64| -> RhaiResult<()> {
            if frame < 0 {
                return Err("billboard frame must be >= 0".into());
            }
            with_ctx(|ctx| handle.billboard_set_frame(ctx, Some(frame as u32)))
        },
    );
    engine.register_fn(
        "billboard_clear_frame",
        |handle: NodeHandle| -> RhaiResult<()> {
            with_ctx(|ctx| handle.billboard_set_frame(ctx, None))
        },
    );
    engine.register_fn(
        "billboard_set_sorting",
        |handle: NodeHandle, layer: i64, order: i64| -> RhaiResult<()> {
            with_ctx(|ctx| handle.billboard_set_sorting(ctx, layer as i32, order as i32))
        },
    );
    engine.register_fn(
        "billboard_set_texture",
        |handle: NodeHandle, texture: &str| -> RhaiResult<()> {
            with_ctx(|ctx| handle.billboard_set_texture(ctx, texture))
        },
    );

    let mut module = Module::new();
    module.set_native_fn(
        "set_visible",
        |handle: NodeHandle, visible: bool| -> RhaiResult<()> {
            with_ctx(|ctx| handle.billboard_set_visible(ctx, visible))
        },
    );
    module.set_native_fn(
        "set_tint",
        |handle: NodeHandle, tint: rhai::Array| -> RhaiResult<()> {
            let tint = tint_array(tint)?;
            with_ctx(|ctx| handle.billboard_set_tint(ctx, tint))
        },
    );
    module.set_native_fn(
        "set_frame",
        |handle: NodeHandle, frame: i64| -> RhaiResult<()> {
            if frame < 0 {
                return Err("billboard frame must be >= 0".into());
            }
            with_ctx(|ctx| handle.billboard_set_frame(ctx, Some(frame as u32)))
        },
    );
    module.set_native_fn("clear_frame", |handle: NodeHandle| -> RhaiResult<()> {
        with_ctx(|ctx| handle.billboard_set_frame(ctx, None))
    });
    module.set_native_fn(
        "set_sorting",
        |handle: NodeHandle, layer: i64, order: i64| -> RhaiResult<()> {
            with_ctx(|ctx| handle.billboard_set_sorting(ctx, layer as i32, order as i32))
        },
    );
    module.set_native_fn(
        "set_texture",
        |handle: NodeHandle, texture: &str| -> RhaiResult<()> {
            with_ctx(|ctx| handle.billboard_set_texture(ctx, texture))
        },
    );
    engine.register_static_module("billboard", module.into());
}
