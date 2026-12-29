//! Sandboxed Rhai execution with persistent per-attachment scopes.
use super::{ExecutionResult, LoadedScript, ScriptLogEntry, ScriptLogLevel, ScriptTier};
use crate::host_api::ScriptContext;
use crate::node_handle::NodeHandle;
use crate::value::ScriptValue;
use crate::{ScriptError, ScriptResult};
use raf_core::project::EditorViewMode;
use rhai::{Array, CallFnOptions, Dynamic, Engine, EvalAltResult, ImmutableString, Scope, INT};
use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};

pub(super) type RhaiResult<T> = Result<T, Box<EvalAltResult>>;
thread_local! {
    static CTX_PTR: Cell<*mut ()> = const { Cell::new(std::ptr::null_mut()) };
    static LOGS: RefCell<Vec<ScriptLogEntry>> = const { RefCell::new(Vec::new()) };
}

struct ContextGuard;
impl ContextGuard {
    fn enter(ctx: &mut ScriptContext<'_>) -> ScriptResult<Self> {
        CTX_PTR.with(|cell| {
            if !cell.get().is_null() {
                return Err(ScriptError::InvalidArgument(
                    "reentrant script execution is forbidden".into(),
                ));
            }
            cell.set(ctx as *mut ScriptContext<'_> as *mut ());
            LOGS.with(|logs| logs.borrow_mut().clear());
            Ok(Self)
        })
    }
}
impl Drop for ContextGuard {
    fn drop(&mut self) {
        CTX_PTR.with(|cell| cell.set(std::ptr::null_mut()));
    }
}
pub(super) fn with_ctx<R>(
    f: impl FnOnce(&mut ScriptContext<'_>) -> ScriptResult<R>,
) -> RhaiResult<R> {
    match with_context(|ctx| ctx.check_budget().and_then(|_| f(ctx))) {
        Some(result) => result.map_err(as_rhai),
        None => Err("script context unavailable".into()),
    }
}

fn with_context<R>(f: impl FnOnce(&mut ScriptContext<'_>) -> R) -> Option<R> {
    CTX_PTR.with(|cell| {
        let ptr = cell.replace(std::ptr::null_mut());
        if ptr.is_null() {
            return None;
        }
        struct Restore<'a>(&'a Cell<*mut ()>, *mut ());
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.0.set(self.1);
            }
        }
        let _restore = Restore(cell, ptr);
        // SAFETY: ContextGuard scopes synchronous execution to the live context.
        // Clearing the cell during this borrow rejects nested mutable access.
        let ctx = unsafe { &mut *(ptr as *mut ScriptContext<'_>) };
        Some(f(ctx))
    })
}
fn as_rhai(error: ScriptError) -> Box<EvalAltResult> {
    error.to_string().into()
}
fn capture(level: ScriptLogLevel, message: &str) {
    LOGS.with(|logs| {
        let mut logs = logs.borrow_mut();
        if logs.len() < 128 {
            let mut end = message.len().min(1024);
            while !message.is_char_boundary(end) {
                end -= 1;
            }
            logs.push(ScriptLogEntry {
                level,
                message: message[..end].to_owned(),
            });
        }
    });
}

fn capture_log(message: &str) {
    capture(ScriptLogLevel::Info, message);
}
fn channel(value: INT) -> ScriptResult<u8> {
    u8::try_from(value)
        .map_err(|_| ScriptError::InvalidArgument("color channels require 0..255".into()))
}
fn check_audio_queue(ctx: &ScriptContext<'_>) -> ScriptResult<()> {
    if ctx.audio.commands.len() >= 256 {
        Err(ScriptError::InvalidArgument(
            "audio command limit exceeded".into(),
        ))
    } else {
        Ok(())
    }
}
pub(super) fn to_dynamic(value: ScriptValue) -> Dynamic {
    match value {
        ScriptValue::None => Dynamic::UNIT,
        ScriptValue::Bool(v) => v.into(),
        ScriptValue::Int(v) => Dynamic::from_int(v),
        ScriptValue::Float(v) => Dynamic::from_float(v as f64),
        ScriptValue::String(v) => v.into(),
        ScriptValue::Vec3(v) => Dynamic::from_array(
            v.into_iter()
                .map(|v| Dynamic::from_float(v as f64))
                .collect(),
        ),
        ScriptValue::List(values) => {
            Dynamic::from_array(values.into_iter().map(to_dynamic).collect())
        }
        ScriptValue::Record(values) => Dynamic::from_map(
            values
                .into_iter()
                .map(|(key, value)| (key.into(), to_dynamic(value)))
                .collect(),
        ),
        value => Dynamic::from(value),
    }
}
pub(super) fn to_map(
    values: std::collections::BTreeMap<String, ScriptValue>,
) -> rhai::Map {
    values
        .into_iter()
        .map(|(key, value)| (key.into(), to_dynamic(value)))
        .collect()
}
pub(super) fn from_dynamic(value: Dynamic) -> ScriptResult<ScriptValue> {
    let value = from_dynamic_inner(value, 0, &mut 0)?;
    value.validate_event_payload()?;
    Ok(value)
}

fn from_dynamic_inner(
    value: Dynamic,
    depth: usize,
    count: &mut usize,
) -> ScriptResult<ScriptValue> {
    *count += 1;
    if depth > 8 || *count > 256 {
        return Err(ScriptError::InvalidArgument(
            "structured value exceeds depth/item budget".into(),
        ));
    }
    if value.is_unit() {
        return Ok(ScriptValue::None);
    }
    if value.is::<bool>() {
        return Ok(ScriptValue::Bool(value.cast()));
    }
    if value.is::<INT>() {
        return Ok(ScriptValue::Int(value.cast()));
    }
    if value.is::<f64>() {
        let v = value.cast::<f64>() as f32;
        if v.is_finite() {
            return Ok(ScriptValue::Float(v));
        }
    } else if value.is::<ImmutableString>() {
        return Ok(ScriptValue::String(
            value.cast::<ImmutableString>().to_string(),
        ));
    } else if value.is::<ScriptValue>() {
        return Ok(value.cast());
    } else if value.is::<Array>() {
        return Ok(ScriptValue::List(
            value
                .cast::<Array>()
                .into_iter()
                .map(|v| from_dynamic_inner(v, depth + 1, count))
                .collect::<ScriptResult<_>>()?,
        ));
    } else if value.is::<rhai::Map>() {
        return Ok(ScriptValue::Record(
            value
                .cast::<rhai::Map>()
                .into_iter()
                .map(|(key, v)| Ok((key.to_string(), from_dynamic_inner(v, depth + 1, count)?)))
                .collect::<ScriptResult<_>>()?,
        ));
    }
    Err(ScriptError::InvalidArgument(
        "unsupported property value".into(),
    ))
}

pub fn create_engine(max_operations: u64) -> Engine {
    create_engine_with_optional_budget(max_operations, None)
}

/// Runtime engine with the configured wall-time limit included in termination
/// reasons. Validation and one-shot callers can keep using `create_engine`.
pub fn create_engine_with_budget(max_operations: u64, max_time_ms: u64) -> Engine {
    create_engine_with_optional_budget(max_operations, Some(max_time_ms.clamp(1, 1000)))
}

fn create_engine_with_optional_budget(max_operations: u64, max_time_ms: Option<u64>) -> Engine {
    let mut engine = Engine::new();
    engine.set_max_operations(max_operations.max(1));
    engine.set_max_call_levels(64);
    engine.set_max_variables(8192);
    engine.set_max_functions(512);
    engine.set_max_string_size(65_536);
    engine.set_max_array_size(65_536);
    engine.set_max_map_size(4096);
    engine.set_max_expr_depths(128, 128);
    // Project scripts cannot import arbitrary host files or recursively evaluate code.
    engine.set_module_resolver(rhai::module_resolvers::StaticModuleResolver::new());
    engine.disable_symbol("eval");
    engine.on_progress(move |_| {
        let error = match with_context(|ctx| ctx.check_budget()) {
            Some(Ok(())) => return None,
            Some(Err(error)) => error,
            None => return Some(Dynamic::from("script context unavailable")),
        };
        let message = match error {
            ScriptError::Timeout => max_time_ms
                .map(|limit| {
                    format!("Script exceeded its wall-time budget (limit: {limit} ms)")
                })
                .unwrap_or_else(|| ScriptError::Timeout.to_string()),
            error => error.to_string(),
        };
        Some(Dynamic::from(message))
    });
    engine.on_print(capture_log);
    engine.on_debug(|message, _, _| capture_log(message));
    engine.register_fn("log", |message: ImmutableString| {
        capture(ScriptLogLevel::Info, message.as_str());
    });
    engine.register_fn("warn", |message: ImmutableString| {
        capture(ScriptLogLevel::Warning, message.as_str());
    });
    engine.register_fn("error", |message: ImmutableString| {
        capture(ScriptLogLevel::Error, message.as_str());
    });
    engine.register_type_with_name::<NodeHandle>("Handle");
    // Rhai exposes the two-argument arc-tangent only as `atan(y, x)`. Authored
    // gameplay conventionally uses `atan2(y, x)`; register the alias so scripts
    // do not fail a Play test over a naming difference.
    engine.register_fn("atan2", |y: f64, x: f64| y.atan2(x));
    super::rhai_behavior_api::register(&mut engine);
    super::rhai_environment_api::register(&mut engine);
    super::rhai_quality_api::register(&mut engine);
    engine.register_type_with_name::<ScriptValue>("Value");
    engine.register_fn("vec3", |x: f64, y: f64, z: f64| {
        ScriptValue::vec3(x as f32, y as f32, z as f32)
    });
    engine.register_fn(
        "color",
        |r: INT, g: INT, b: INT| -> RhaiResult<ScriptValue> {
            Ok(ScriptValue::color(
                channel(r).map_err(as_rhai)?,
                channel(g).map_err(as_rhai)?,
                channel(b).map_err(as_rhai)?,
                255,
            ))
        },
    );
    engine.register_fn(
        "color_rgba",
        |r: INT, g: INT, b: INT, a: INT| -> RhaiResult<ScriptValue> {
            Ok(ScriptValue::color(
                channel(r).map_err(as_rhai)?,
                channel(g).map_err(as_rhai)?,
                channel(b).map_err(as_rhai)?,
                channel(a).map_err(as_rhai)?,
            ))
        },
    );
    engine.register_fn("self_node", || -> RhaiResult<NodeHandle> {
        with_ctx(|ctx| Ok(ctx.self_node().unwrap_or_else(NodeHandle::invalid)))
    });
    engine.register_fn("viewport_size", || -> RhaiResult<Array> {
        with_ctx(|ctx| {
            let [width, height] = ctx.viewport_size();
            Ok(vec![Dynamic::from(width as INT), Dynamic::from(height as INT)])
        })
    });
    engine.register_fn("viewport_view_mode", || -> RhaiResult<String> {
        with_ctx(|ctx| Ok(ctx.viewport_view_mode()?.slug().to_string()))
    });
    engine.register_fn(
        "set_viewport_view_mode",
        |mode: ImmutableString| -> RhaiResult<()> {
            with_ctx(|ctx| {
                let mode = EditorViewMode::from_slug(mode.as_str()).ok_or_else(|| {
                    ScriptError::InvalidArgument("viewport view mode must be '2d' or '3d'".into())
                })?;
                ctx.set_viewport_view_mode(mode)
            })
        },
    );
    engine.register_fn(
        "emit_event",
        |name: ImmutableString, value: Dynamic| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.emit_event(None, &name, from_dynamic(value)?))
        },
    );
    engine.register_fn(
        "send_event",
        |target: NodeHandle, name: ImmutableString, value: Dynamic| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.emit_event(Some(target), &name, from_dynamic(value)?))
        },
    );
    engine.register_fn(
        "after",
        |delay: f64, name: ImmutableString, value: Dynamic| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.schedule_after(delay, &name, from_dynamic(value)?))
        },
    );
    engine.register_fn(
        "state_set",
        |key: ImmutableString, value: Dynamic| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.state_set(&key, from_dynamic(value)?))
        },
    );
    engine.register_fn(
        "state_get",
        |key: ImmutableString| -> RhaiResult<Dynamic> {
            with_ctx(|ctx| Ok(ctx.state_get(&key).map(|value| to_dynamic(value.clone())).unwrap_or(Dynamic::UNIT)))
        },
    );
    engine.register_fn(
        "state_get",
        |key: ImmutableString, fallback: Dynamic| -> RhaiResult<Dynamic> {
            with_ctx(|ctx| Ok(ctx.state_get(&key).map(|value| to_dynamic(value.clone())).unwrap_or(fallback)))
        },
    );
    engine.register_fn(
        "state_has",
        |key: ImmutableString| -> RhaiResult<bool> {
            with_ctx(|ctx| Ok(ctx.state_has(&key)))
        },
    );
    engine.register_fn(
        "state_remove",
        |key: ImmutableString| -> RhaiResult<bool> {
            with_ctx(|ctx| Ok(ctx.state_remove(&key)))
        },
    );
    engine.register_fn(
        "is_action_pressed",
        |name: ImmutableString| -> RhaiResult<bool> {
            with_ctx(|ctx| Ok(ctx.is_key_pressed(&format!("action:{name}"))))
        },
    );
    engine.register_fn(
        "was_action_just_pressed",
        |name: ImmutableString| -> RhaiResult<bool> {
            with_ctx(|ctx| Ok(ctx.was_key_just_pressed(&format!("action:{name}"))))
        },
    );
    engine.register_fn(
        "get_node",
        |name: ImmutableString| -> RhaiResult<NodeHandle> {
            with_ctx(|ctx| Ok(ctx.get_node(&name).unwrap_or_else(NodeHandle::invalid)))
        },
    );
    engine.register_fn("is_valid", |handle: NodeHandle| -> RhaiResult<bool> {
        with_ctx(|ctx| Ok(handle.is_valid(ctx)))
    });
    engine.register_fn(
        "find_child",
        |handle: NodeHandle, name: ImmutableString| -> RhaiResult<NodeHandle> {
            with_ctx(|ctx| {
                Ok(ctx
                    .find_child(handle, &name)?
                    .unwrap_or_else(NodeHandle::invalid))
            })
        },
    );
    engine.register_fn(
        "get_parent",
        |handle: NodeHandle| -> RhaiResult<NodeHandle> {
            with_ctx(|ctx| Ok(ctx.get_parent(handle)?.unwrap_or_else(NodeHandle::invalid)))
        },
    );
    engine.register_fn(
        "spawn_entity",
        |name: ImmutableString, primitive: ImmutableString| -> RhaiResult<NodeHandle> {
            with_ctx(|ctx| ctx.spawn_entity(&name, &primitive))
        },
    );
    engine.register_fn("destroy_entity", |handle: NodeHandle| -> RhaiResult<()> {
        with_ctx(|ctx| ctx.destroy_entity(handle))
    });
    // Mutable first arguments support method syntax without cloning entity state.
    engine.register_fn(
        "set_position",
        |handle: &mut NodeHandle, x: f64, y: f64, z: f64| -> RhaiResult<()> {
            with_ctx(|ctx| handle.set_position(ctx, x as f32, y as f32, z as f32))
        },
    );
    engine.register_fn(
        "set_rotation",
        |handle: &mut NodeHandle, x: f64, y: f64, z: f64| -> RhaiResult<()> {
            with_ctx(|ctx| handle.set_rotation(ctx, x as f32, y as f32, z as f32))
        },
    );
    engine.register_fn(
        "set_scale",
        |handle: &mut NodeHandle, x: f64, y: f64, z: f64| -> RhaiResult<()> {
            with_ctx(|ctx| handle.set_scale(ctx, x as f32, y as f32, z as f32))
        },
    );
    engine.register_fn(
        "move_by",
        |handle: &mut NodeHandle, x: f64, y: f64, z: f64| -> RhaiResult<()> {
            with_ctx(|ctx| handle.move_by(ctx, x as f32, y as f32, z as f32))
        },
    );
    engine.register_fn(
        "rotate_by",
        |handle: &mut NodeHandle, x: f64, y: f64, z: f64| -> RhaiResult<()> {
            with_ctx(|ctx| handle.rotate_by(ctx, x as f32, y as f32, z as f32))
        },
    );
    engine.register_fn(
        "get_position",
        |handle: &mut NodeHandle| -> RhaiResult<Array> {
            with_ctx(|ctx| {
                Ok(handle
                    .get_position(ctx)?
                    .into_iter()
                    .map(|v| Dynamic::from_float(v as f64))
                    .collect())
            })
        },
    );
    engine.register_fn(
        "get_rotation",
        |handle: &mut NodeHandle| -> RhaiResult<Array> {
            with_ctx(|ctx| {
                Ok(handle
                    .get_rotation(ctx)?
                    .into_iter()
                    .map(|v| Dynamic::from_float(v as f64))
                    .collect())
            })
        },
    );
    engine.register_fn(
        "get_scale",
        |handle: &mut NodeHandle| -> RhaiResult<Array> {
            with_ctx(|ctx| {
                Ok(handle
                    .get_scale(ctx)?
                    .into_iter()
                    .map(|v| Dynamic::from_float(v as f64))
                    .collect())
            })
        },
    );
    engine.register_fn(
        "set_color",
        |handle: &mut NodeHandle, r: INT, g: INT, b: INT, a: INT| -> RhaiResult<()> {
            with_ctx(|ctx| {
                handle.set_color(ctx, channel(r)?, channel(g)?, channel(b)?, channel(a)?)
            })
        },
    );
    engine.register_fn(
        "set_color_rgb",
        |handle: &mut NodeHandle, r: INT, g: INT, b: INT| -> RhaiResult<()> {
            with_ctx(|ctx| handle.set_color(ctx, channel(r)?, channel(g)?, channel(b)?, 255))
        },
    );
    engine.register_fn(
        "set_visible",
        |handle: &mut NodeHandle, visible: bool| -> RhaiResult<()> {
            with_ctx(|ctx| handle.set_visible(ctx, visible))
        },
    );
    engine.register_fn(
        "set_name",
        |handle: &mut NodeHandle, name: ImmutableString| -> RhaiResult<()> {
            with_ctx(|ctx| handle.set_name(ctx, &name))
        },
    );
    engine.register_fn(
        "get_property",
        |handle: &mut NodeHandle, name: ImmutableString| -> RhaiResult<Dynamic> {
            with_ctx(|ctx| handle.get_property(ctx, &name).map(to_dynamic))
        },
    );
    engine.register_fn(
        "set_property",
        |handle: &mut NodeHandle, name: ImmutableString, value: Dynamic| -> RhaiResult<()> {
            with_ctx(|ctx| handle.set_property(ctx, &name, from_dynamic(value)?))
        },
    );
    engine.register_fn(
        "is_key_pressed",
        |key: ImmutableString| -> RhaiResult<bool> { with_ctx(|ctx| Ok(ctx.is_key_pressed(&key))) },
    );
    engine.register_fn(
        "was_key_just_pressed",
        |key: ImmutableString| -> RhaiResult<bool> {
            with_ctx(|ctx| Ok(ctx.was_key_just_pressed(&key)))
        },
    );
    engine.register_fn("is_mouse_pressed", |button: INT| -> RhaiResult<bool> {
        with_ctx(|ctx| Ok(ctx.is_mouse_pressed(button as i32)))
    });
    engine.register_fn("play_audio", |name: ImmutableString| -> RhaiResult<()> {
        with_ctx(|ctx| {
            check_audio_queue(ctx)?;
            ctx.play_audio(&name);
            Ok(())
        })
    });
    engine.register_fn("stop_audio", |name: ImmutableString| -> RhaiResult<()> {
        with_ctx(|ctx| {
            check_audio_queue(ctx)?;
            ctx.stop_audio(&name);
            Ok(())
        })
    });
    engine.register_fn(
        "set_volume",
        |name: ImmutableString, volume: f64| -> RhaiResult<()> {
            with_ctx(|ctx| {
                check_audio_queue(ctx)?;
                if !volume.is_finite() {
                    return Err(ScriptError::InvalidArgument("volume must be finite".into()));
                }
                ctx.set_volume(&name, volume as f32);
                Ok(())
            })
        },
    );
    engine.register_fn("stop_all_audio", || -> RhaiResult<()> {
        with_ctx(|ctx| {
            check_audio_queue(ctx)?;
            ctx.stop_all_audio();
            Ok(())
        })
    });
    engine.register_fn(
        "set_audio_bus_volume",
        |bus: ImmutableString, volume: f64| -> RhaiResult<()> {
            with_ctx(|ctx| {
                check_audio_queue(ctx)?;
                if !volume.is_finite() {
                    return Err(ScriptError::InvalidArgument("volume must be finite".into()));
                }
                let bus = raf_core::scene::AudioBus::from_slug(&bus)
                    .ok_or_else(|| ScriptError::InvalidArgument("unknown audio bus".into()))?;
                ctx.set_audio_bus_volume(bus, volume as f32);
                Ok(())
            })
        },
    );
    engine.register_fn(
        "mesh_vertex_count",
        |handle: NodeHandle| -> RhaiResult<i64> { with_ctx(|ctx| ctx.mesh_vertex_count(handle)) },
    );
    engine.register_fn("mesh_face_count", |handle: NodeHandle| -> RhaiResult<i64> {
        with_ctx(|ctx| ctx.mesh_face_count(handle))
    });
    engine.register_fn("mesh_revision", |handle: NodeHandle| -> RhaiResult<i64> {
        with_ctx(|ctx| ctx.mesh_revision(handle))
    });
    engine.register_fn(
        "mesh_vertex",
        |handle: NodeHandle, index: INT| -> RhaiResult<Array> {
            with_ctx(|ctx| {
                let ScriptValue::Vec3(position) = ctx.mesh_vertex(handle, index)? else {
                    return Err(ScriptError::InvalidArgument(
                        "mesh vertex is not a vec3".into(),
                    ));
                };
                Ok(position
                    .into_iter()
                    .map(|value| Dynamic::from(value as f64))
                    .collect())
            })
        },
    );
    engine.register_fn(
        "mesh_set_vertex",
        |handle: &mut NodeHandle, index: INT, x: f64, y: f64, z: f64| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.mesh_set_vertex(*handle, index, x as f32, y as f32, z as f32))
        },
    );
    engine.register_fn(
        "mesh_move_vertex",
        |handle: &mut NodeHandle, index: INT, x: f64, y: f64, z: f64| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.mesh_move_vertex(*handle, index, x as f32, y as f32, z as f32))
        },
    );
    engine.register_fn(
        "mesh_extrude",
        |handle: &mut NodeHandle, face: INT, distance: f64| -> RhaiResult<i64> {
            with_ctx(|ctx| ctx.mesh_extrude(*handle, face, distance as f32))
        },
    );
    engine.register_fn(
        "mesh_inset",
        |handle: &mut NodeHandle, face: INT, amount: f64| -> RhaiResult<i64> {
            with_ctx(|ctx| ctx.mesh_inset(*handle, face, amount as f32))
        },
    );
    engine.register_fn(
        "mesh_subdivide",
        |handle: &mut NodeHandle, face: INT| -> RhaiResult<i64> {
            with_ctx(|ctx| ctx.mesh_subdivide(*handle, face))
        },
    );
    engine.register_fn(
        "mesh_delete_face",
        |handle: &mut NodeHandle, face: INT| -> RhaiResult<()> {
            with_ctx(|ctx| ctx.mesh_delete_face(*handle, face))
        },
    );
    engine.register_fn("mesh_reset", |handle: &mut NodeHandle| -> RhaiResult<()> {
        with_ctx(|ctx| ctx.mesh_reset(*handle))
    });
    engine.register_fn("get_delta_time", || -> RhaiResult<f64> {
        with_ctx(|ctx| Ok(ctx.get_delta_time() as f64))
    });
    engine.register_fn("get_elapsed_time", || -> RhaiResult<f64> {
        with_ctx(|ctx| Ok(ctx.get_elapsed_time() as f64))
    });
    super::rhai_scene_api::register(&mut engine);
    super::rhai_navigation_api::register(&mut engine);
    super::rhai_particle_api::register(&mut engine);
    super::rhai_billboard_api::register(&mut engine);
    super::rhai_physics_api::register(&mut engine);
    super::rhai_inventory_api::register(&mut engine);
    super::rhai_services_api::register(&mut engine);
    super::rhai_ui_api::register(&mut engine);
    super::rhai_material_api::register(&mut engine);
    super::rhai_mind_api::register(&mut engine);
    super::rhai_motion_api::register(&mut engine);
    crate::terrain_api::register(&mut engine);
    engine
}

#[derive(Clone)]
pub struct CompiledRhai {
    pub(crate) ast: rhai::AST,
    pub path: String,
    pub has_on_start: bool,
    pub has_on_update: bool,
    pub has_on_fixed_update: bool,
    pub has_on_destroy: bool,
    pub has_on_event: bool,
    pub has_on_late_update: bool,
    pub physics_hooks: [bool; 6],
    pub has_on_physics_event: bool,
}
pub fn compile_source(engine: &Engine, path: &str, source: &str) -> ScriptResult<CompiledRhai> {
    let mut ast = engine
        .compile(source)
        .map_err(|e| ScriptError::RhaiCompile(e.to_string()))?;
    ast.set_source(path);
    let mut hooks = [false; 6];
    let mut physics_hooks = [false; 6];
    let mut has_on_physics_event = false;
    for function in ast.iter_functions() {
        if let Some(index) = crate::physics_api::PhysicsEventKind::ALL
            .iter()
            .position(|kind| kind.hook() == function.name)
        {
            if function.params.len() != 1 || function.access != rhai::FnAccess::Public {
                return Err(ScriptError::RhaiCompile(format!(
                    "{path}: {} requires one parameter and public access",
                    function.name
                )));
            }
            physics_hooks[index] = true;
        }
        if function.name == "on_physics_event" {
            if function.params.len() != 1 || function.access != rhai::FnAccess::Public {
                return Err(ScriptError::RhaiCompile(format!(
                    "{path}: on_physics_event requires one parameter and public access"
                )));
            }
            has_on_physics_event = true;
        }
        let hook = match function.name {
            "on_start" => Some((0, 0)),
            "on_update" => Some((1, 1)),
            "on_fixed_update" => Some((2, 1)),
            "on_destroy" => Some((3, 0)),
            "on_event" => Some((4, 2)),
            "on_late_update" => Some((5, 1)),
            _ => None,
        };
        if let Some((index, arity)) = hook {
            if function.params.len() != arity || function.access != rhai::FnAccess::Public {
                return Err(ScriptError::RhaiCompile(format!(
                    "{path}: {} requires {arity} parameters and public access",
                    function.name
                )));
            }
            hooks[index] = true;
        }
    }
    Ok(CompiledRhai {
        ast,
        path: path.into(),
        has_on_start: hooks[0],
        has_on_update: hooks[1],
        has_on_fixed_update: hooks[2],
        has_on_destroy: hooks[3],
        has_on_event: hooks[4],
        has_on_late_update: hooks[5],
        physics_hooks,
        has_on_physics_event,
    })
}
pub fn call_physics_event(
    engine: &Engine,
    script: &CompiledRhai,
    ctx: &mut ScriptContext<'_>,
    scope: &mut Scope<'static>,
    hook: &str,
    value: Dynamic,
) -> ExecutionResult {
    evaluate(engine, ctx, || {
        engine
            .call_fn_with_options::<Dynamic>(
                CallFnOptions::new().eval_ast(false),
                scope,
                &script.ast,
                hook,
                (value,),
            )
            .map(|_| ())
    })
}
pub fn call_event(
    engine: &Engine,
    script: &CompiledRhai,
    ctx: &mut ScriptContext<'_>,
    scope: &mut Scope<'static>,
    name: &str,
    value: ScriptValue,
) -> ExecutionResult {
    if !script.has_on_event {
        return ExecutionResult::ok();
    }
    evaluate(engine, ctx, || {
        engine
            .call_fn_with_options::<Dynamic>(
                CallFnOptions::new().eval_ast(false),
                scope,
                &script.ast,
                "on_event",
                (name.to_owned(), to_dynamic(value)),
            )
            .map(|_| ())
    })
}
pub fn analyze_entry_points(source: &str) -> (bool, bool, bool) {
    compile_source(&create_engine(100_000), "validation.rhai", source)
        .map(|s| (s.has_on_start, s.has_on_update, s.has_on_destroy))
        .unwrap_or_default()
}
pub fn load_metadata(path: &str, source: &str) -> LoadedScript {
    let (has_on_start, has_on_update, has_on_destroy) = analyze_entry_points(source);
    LoadedScript {
        tier: ScriptTier::Rhai,
        path: path.into(),
        has_on_start,
        has_on_update,
        has_on_destroy,
    }
}

fn error_message(error: &EvalAltResult, operation_limit: u64) -> String {
    match error {
        EvalAltResult::ErrorTooManyOperations(_) => format!(
            "Script exceeded its operation budget (limit: {operation_limit} operations)"
        ),
        EvalAltResult::ErrorTerminated(reason, _) => reason
            .clone()
            .try_cast::<ImmutableString>()
            .map(|message| message.to_string())
            .unwrap_or_else(|| "Script was terminated by the runtime".into()),
        EvalAltResult::ErrorInFunctionCall(name, source, nested, _) => {
            format!("{source}::{name}: {}", error_message(nested, operation_limit))
        }
        EvalAltResult::ErrorInModule(module, nested, _) => {
            format!("module {module}: {}", error_message(nested, operation_limit))
        }
        _ => error.to_string(),
    }
}

fn evaluate(
    engine: &Engine,
    ctx: &mut ScriptContext<'_>,
    run: impl FnOnce() -> RhaiResult<()>,
) -> ExecutionResult {
    let _guard = match ContextGuard::enter(ctx) {
        Ok(guard) => guard,
        Err(error) => return ExecutionResult::from_error(&error),
    };
    let mut result = match catch_unwind(AssertUnwindSafe(run)) {
        Ok(Ok(())) => ExecutionResult::ok(),
        Ok(Err(error)) => ExecutionResult::error(error_message(&error, engine.max_operations())),
        Err(_) => ExecutionResult::error("script host panicked; attachment disabled"),
    };
    result.logs = LOGS.with(|logs| std::mem::take(&mut *logs.borrow_mut()));
    result
}
pub fn initialize_scope(
    engine: &Engine,
    script: &CompiledRhai,
    ctx: &mut ScriptContext<'_>,
    scope: &mut Scope<'static>,
) -> ExecutionResult {
    super::rhai_behavior_api::seed_scope(scope);
    evaluate(engine, ctx, || {
        engine
            .eval_ast_with_scope::<Dynamic>(scope, &script.ast)
            .map(|_| ())
    })
}
pub fn call_hook(
    engine: &Engine,
    script: &CompiledRhai,
    ctx: &mut ScriptContext<'_>,
    scope: &mut Scope<'static>,
    hook: &str,
    dt: f32,
) -> ExecutionResult {
    let enabled = match hook {
        "on_start" => script.has_on_start,
        "on_update" => script.has_on_update,
        "on_fixed_update" => script.has_on_fixed_update,
        "on_late_update" => script.has_on_late_update,
        "on_destroy" => script.has_on_destroy,
        _ => false,
    };
    if !enabled {
        return ExecutionResult::ok();
    }
    evaluate(engine, ctx, || {
        let options = CallFnOptions::new().eval_ast(false);
        if hook == "on_update" || hook == "on_fixed_update" || hook == "on_late_update" {
            engine
                .call_fn_with_options::<Dynamic>(options, scope, &script.ast, hook, (dt as f64,))
                .map(|_| ())
        } else {
            engine
                .call_fn_with_options::<Dynamic>(options, scope, &script.ast, hook, ())
                .map(|_| ())
        }
    })
}

// Compatibility helpers for one-shot callers; the runtime owns persistent scopes.
fn one_shot(
    engine: &Engine,
    script: &CompiledRhai,
    ctx: &mut ScriptContext<'_>,
    hook: &str,
    dt: f32,
) -> ExecutionResult {
    let mut scope = Scope::new();
    let mut initialized = initialize_scope(engine, script, ctx, &mut scope);
    if initialized.success {
        let called = call_hook(engine, script, ctx, &mut scope, hook, dt);
        initialized.logs.extend(called.logs);
        initialized.errors.extend(called.errors);
        initialized.success = called.success;
    }
    initialized
}
pub fn call_on_start(
    engine: &Engine,
    script: &CompiledRhai,
    ctx: &mut ScriptContext<'_>,
) -> ExecutionResult {
    one_shot(engine, script, ctx, "on_start", 0.0)
}
pub fn call_on_update(
    engine: &Engine,
    script: &CompiledRhai,
    ctx: &mut ScriptContext<'_>,
    dt: f32,
) -> ExecutionResult {
    one_shot(engine, script, ctx, "on_update", dt)
}
pub fn call_on_destroy(
    engine: &Engine,
    script: &CompiledRhai,
    ctx: &mut ScriptContext<'_>,
) -> ExecutionResult {
    one_shot(engine, script, ctx, "on_destroy", 0.0)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[test]
    fn hooks_are_validated_from_the_ast() {
        let engine = create_engine(100_000);
        let script = compile_source(
            &engine,
            "test.rhai",
            "// fn on_start() {}\n fn on_update ( dt ) {}",
        )
        .unwrap();
        assert!(!script.has_on_start);
        assert!(script.has_on_update);
        assert!(compile_source(&engine, "bad.rhai", "fn on_start(dt) {}").is_err());
        assert!(compile_source(&engine, "bad.rhai", "fn on_update(").is_err());
    }

    #[test]
    fn particle_module_compiles() {
        let engine = create_engine(100_000);
        compile_source(
            &engine,
            "particles.rhai",
            "fn on_update(dt) { let h = entity(\"Effect\"); particles::play(h); particles::emit(h, 8); particle_set_rate(h, 0.5); }",
        )
        .unwrap();
    }
}
