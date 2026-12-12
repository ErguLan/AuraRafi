//! Thin Rhai adapter for the inventory and grab Host API.
//! Validation and atomicity live in `inventory_api`; this file only
//! converts Rhai values and resolves path-string overloads.
use super::rhai_backend::{with_ctx, RhaiResult};
use crate::{NodeHandle, ScriptContext, ScriptError};
use rhai::{Dynamic, Engine, ImmutableString, Map, INT};
use std::collections::BTreeMap;

fn invalid(message: &str) -> Box<rhai::EvalAltResult> {
    message.to_owned().into()
}

fn count_value(count: INT) -> Result<u32, Box<rhai::EvalAltResult>> {
    u32::try_from(count).map_err(|_| invalid("Item count must be a non-negative integer"))
}

fn handle_from(ctx: &ScriptContext<'_>, reference: &str) -> crate::ScriptResult<NodeHandle> {
    ctx.entity(reference)
        .ok_or_else(|| ScriptError::InvalidArgument(format!("entity not found: {reference}")))
}

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn(
        "inv_count",
        |container: NodeHandle, definition: ImmutableString| -> RhaiResult<i64> {
            with_ctx(|ctx| Ok(i64::from(ctx.inv_count(container, &definition)?)))
        },
    );
    engine.register_fn(
        "inv_count",
        |container: ImmutableString, definition: ImmutableString| -> RhaiResult<i64> {
            with_ctx(|ctx| {
                let handle = handle_from(ctx, &container)?;
                Ok(i64::from(ctx.inv_count(handle, &definition)?))
            })
        },
    );
    engine.register_fn(
        "inv_has",
        |container: NodeHandle, definition: ImmutableString, count: INT| -> RhaiResult<bool> {
            let count = count_value(count)?;
            with_ctx(|ctx| ctx.inv_has(container, &definition, count))
        },
    );
    engine.register_fn(
        "inv_has",
        |container: ImmutableString, definition: ImmutableString, count: INT| -> RhaiResult<bool> {
            let count = count_value(count)?;
            with_ctx(|ctx| {
                let handle = handle_from(ctx, &container)?;
                ctx.inv_has(handle, &definition, count)
            })
        },
    );
    engine.register_fn(
        "inv_add",
        |container: NodeHandle, definition: ImmutableString, count: INT| -> RhaiResult<i64> {
            let count = count_value(count)?;
            with_ctx(|ctx| {
                Ok(i64::from(ctx.inv_add(
                    container,
                    &definition,
                    count,
                    1.0,
                )?))
            })
        },
    );
    engine.register_fn(
        "inv_add",
        |container: NodeHandle,
         definition: ImmutableString,
         count: INT,
         quality: f64|
         -> RhaiResult<i64> {
            let count = count_value(count)?;
            with_ctx(|ctx| {
                Ok(i64::from(ctx.inv_add(
                    container,
                    &definition,
                    count,
                    quality as f32,
                )?))
            })
        },
    );
    engine.register_fn(
        "inv_add",
        |container: ImmutableString, definition: ImmutableString, count: INT| -> RhaiResult<i64> {
            let count = count_value(count)?;
            with_ctx(|ctx| {
                let handle = handle_from(ctx, &container)?;
                Ok(i64::from(ctx.inv_add(handle, &definition, count, 1.0)?))
            })
        },
    );
    engine.register_fn(
        "inv_remove",
        |container: NodeHandle, definition: ImmutableString, count: INT| -> RhaiResult<bool> {
            let count = count_value(count)?;
            with_ctx(|ctx| ctx.inv_remove(container, &definition, count))
        },
    );
    engine.register_fn(
        "inv_remove",
        |container: ImmutableString, definition: ImmutableString, count: INT| -> RhaiResult<bool> {
            let count = count_value(count)?;
            with_ctx(|ctx| {
                let handle = handle_from(ctx, &container)?;
                ctx.inv_remove(handle, &definition, count)
            })
        },
    );
    engine.register_fn(
        "inv_transfer",
        |source: NodeHandle,
         target: NodeHandle,
         definition: ImmutableString,
         count: INT|
         -> RhaiResult<bool> {
            let count = count_value(count)?;
            with_ctx(|ctx| ctx.inv_transfer(source, target, &definition, count))
        },
    );
    engine.register_fn(
        "inv_transfer",
        |source: ImmutableString,
         target: ImmutableString,
         definition: ImmutableString,
         count: INT|
         -> RhaiResult<bool> {
            let count = count_value(count)?;
            with_ctx(|ctx| {
                let source = handle_from(ctx, &source)?;
                let target = handle_from(ctx, &target)?;
                ctx.inv_transfer(source, target, &definition, count)
            })
        },
    );
    engine.register_fn(
        "inv_scan",
        |barcode: ImmutableString| -> RhaiResult<Dynamic> {
            with_ctx(|ctx| {
                let Some(hit) = ctx.inv_scan(&barcode)? else {
                    return Ok(Dynamic::UNIT);
                };
                let mut map = Map::new();
                map.insert("entity".into(), Dynamic::from(hit.container));
                map.insert("definition".into(), hit.definition.into());
                map.insert("count".into(), Dynamic::from_int(i64::from(hit.count)));
                map.insert("barcode".into(), hit.barcode.into());
                Ok(Dynamic::from_map(map))
            })
        },
    );
    engine.register_fn(
        "inv_total_value",
        |container: NodeHandle| -> RhaiResult<f64> {
            with_ctx(|ctx| Ok(ctx.inv_total_value(container)?))
        },
    );
    engine.register_fn(
        "inv_total_value",
        |container: ImmutableString| -> RhaiResult<f64> {
            with_ctx(|ctx| {
                let handle = handle_from(ctx, &container)?;
                Ok(ctx.inv_total_value(handle)?)
            })
        },
    );
    engine.register_fn(
        "inv_save_progress",
        |container: NodeHandle| -> RhaiResult<i64> {
            with_ctx(|ctx| Ok(ctx.inv_save_progress(container)? as i64))
        },
    );
    engine.register_fn(
        "inv_load_counts",
        |container: NodeHandle| -> RhaiResult<Map> {
            with_ctx(|ctx| {
                let counts = ctx.inv_load_counts(container)?;
                let mut map = Map::new();
                for (definition, count) in counts {
                    map.insert(definition.into(), Dynamic::from_int(i64::from(count)));
                }
                Ok(map)
            })
        },
    );
    engine.register_fn(
        "inv_apply_counts",
        |container: NodeHandle, counts: Map| -> RhaiResult<()> {
            let mut parsed: BTreeMap<String, u32> = BTreeMap::new();
            for (definition, value) in counts {
                let count = if value.is::<INT>() {
                    count_value(value.cast::<INT>())?
                } else {
                    return Err(invalid("Loaded inventory counts must be integers"));
                };
                parsed.insert(definition.to_string(), count);
            }
            with_ctx(|ctx| ctx.inv_apply_counts(container, &parsed))
        },
    );
    engine.register_fn(
        "grab_attach",
        |holder: NodeHandle, socket: ImmutableString, item: NodeHandle| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.grab_attach(holder, &socket, item))
        },
    );
    engine.register_fn("grab_release", |item: NodeHandle| -> RhaiResult<()> {
        with_ctx(|ctx| ctx.grab_release(item))
    });
    engine.register_fn(
        "held_item",
        |holder: NodeHandle| -> RhaiResult<NodeHandle> {
            with_ctx(|ctx| Ok(ctx.held_item(holder)?.unwrap_or_else(NodeHandle::invalid)))
        },
    );
}
