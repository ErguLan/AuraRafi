//! Rhai registration for the billboard node API.
//!
//! Global helpers (billboard_set_visible, billboard_set_tint) match the flat
//! style used by the scripting host. The static billboard module exposes the
//! billboard::set_visible(handle, value) and billboard::set_tint(handle, tint) forms.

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
    engine.register_static_module("billboard", module.into());
}
