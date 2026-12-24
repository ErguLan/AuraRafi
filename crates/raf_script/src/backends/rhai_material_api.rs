//! Thin Rhai adapter; validation and material contracts live in material_api.
use super::rhai_backend::{to_map, with_ctx, RhaiResult};
use crate::{material_api, NodeHandle, ScriptValue};
use rhai::{Array, Dynamic, Engine, ImmutableString, Map};
use std::collections::BTreeMap;

fn map_array(records: Vec<BTreeMap<String, ScriptValue>>) -> Array {
    records
        .into_iter()
        .map(|record| Dynamic::from_map(to_map(record)))
        .collect()
}

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn(
        "set_material",
        |handle: &mut NodeHandle, reference: ImmutableString| -> RhaiResult<()> {
            with_ctx(|ctx| handle.set_material(ctx, &reference))
        },
    );
    engine.register_fn("get_material", |handle: NodeHandle| -> RhaiResult<Map> {
        with_ctx(|ctx| handle.get_material(&*ctx).map(to_map))
    });
    engine.register_fn(
        "clear_material",
        |handle: &mut NodeHandle| -> RhaiResult<()> { with_ctx(|ctx| handle.clear_material(ctx)) },
    );
    engine.register_fn(
        "set_material_parameter",
        |handle: &mut NodeHandle, name: ImmutableString, value: f64| -> RhaiResult<()> {
            with_ctx(|ctx| handle.set_material_parameter(ctx, &name, value))
        },
    );
    engine.register_fn("material_parameters", || -> RhaiResult<Array> {
        with_ctx(|_| Ok(map_array(material_api::material_parameters())))
    });
    engine.register_fn("material_list", || -> RhaiResult<Array> {
        with_ctx(|ctx| material_api::list_materials(&*ctx).map(map_array))
    });
    engine.register_fn(
        "set_material_texture",
        |handle: &mut NodeHandle,
         slot: ImmutableString,
         reference: ImmutableString|
         -> RhaiResult<()> {
            with_ctx(|ctx| handle.set_material_texture(ctx, &slot, &reference))
        },
    );
}
