//! Rhai terrain authoring bridge.
//!
//! Rhai does not mutate terrain assets directly. It queues the exact command
//! name and JSON parameters that Console, CLI/MCP and Agent tools use. The
//! editor drains this thread-local queue and executes every request through
//! `raf_editor::commands::terrain`, so there is one validation and mutation
//! path rather than a second scripting implementation.

use std::cell::RefCell;

use rhai::{Engine, ImmutableString};

type TerrainRhaiResult<T> = Result<T, Box<rhai::EvalAltResult>>;

/// One queued terrain command request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerrainScriptCommand {
    pub name: String,
    /// JSON object with the same parameters accepted by the command parser.
    pub params_json: String,
}

thread_local! {
    static QUEUE: RefCell<Vec<TerrainScriptCommand>> = const { RefCell::new(Vec::new()) };
}

/// Hard cap for commands queued by one script run.
pub const TERRAIN_SCRIPT_MAX_COMMANDS: usize = 64;
/// Largest accepted parameter JSON payload.
pub const TERRAIN_SCRIPT_MAX_PARAMS_BYTES: usize = 64 * 1024;

fn queue(name: impl Into<String>, params_json: impl Into<String>) -> TerrainRhaiResult<()> {
    let name = name.into();
    let params_json = params_json.into();
    if !name.starts_with("terrain.") {
        return Err(Box::new(rhai::EvalAltResult::ErrorRuntime(
            format!("terrain command '{name}' must start with terrain.").into(),
            rhai::Position::NONE,
        )));
    }
    if params_json.len() > TERRAIN_SCRIPT_MAX_PARAMS_BYTES {
        return Err(Box::new(rhai::EvalAltResult::ErrorRuntime(
            "terrain command parameters exceed 64 KiB".into(),
            rhai::Position::NONE,
        )));
    }
    if serde_json::from_str::<serde_json::Value>(&params_json)
        .ok()
        .and_then(|value| value.as_object().cloned())
        .is_none()
    {
        return Err(Box::new(rhai::EvalAltResult::ErrorRuntime(
            "terrain command parameters must be a JSON object".into(),
            rhai::Position::NONE,
        )));
    }
    QUEUE.with(|queue| {
        let mut queue = queue.borrow_mut();
        if queue.len() >= TERRAIN_SCRIPT_MAX_COMMANDS {
            return Err(Box::new(rhai::EvalAltResult::ErrorRuntime(
                "terrain script command budget exceeded".into(),
                rhai::Position::NONE,
            )));
        }
        queue.push(TerrainScriptCommand { name, params_json });
        Ok(())
    })
}

/// Drain requests queued by the current script thread.
pub fn take_commands() -> Vec<TerrainScriptCommand> {
    QUEUE.with(|queue| std::mem::take(&mut *queue.borrow_mut()))
}

pub fn clear() {
    QUEUE.with(|queue| queue.borrow_mut().clear());
}

pub fn pending_count() -> usize {
    QUEUE.with(|queue| queue.borrow().len())
}

fn object(entries: Vec<(&str, serde_json::Value)>) -> String {
    let mut map = serde_json::Map::new();
    for (key, value) in entries {
        map.insert(key.to_string(), value);
    }
    serde_json::Value::Object(map).to_string()
}

/// Register the generic and convenience Rhai functions.
pub(crate) fn register(engine: &mut Engine) {
    engine.register_fn(
        "terrain_command",
        |name: ImmutableString, params_json: ImmutableString| -> TerrainRhaiResult<()> {
            queue(name.to_string(), params_json.to_string())
        },
    );
    engine.register_fn(
        "terrain_root_create",
        |path: ImmutableString| -> TerrainRhaiResult<()> {
            queue(
                "terrain.root.create",
                object(vec![("path", path.to_string().into())]),
            )
        },
    );
    engine.register_fn(
        "terrain_region_create",
        |path: ImmutableString,
         name: ImmutableString,
         min_x: f64,
         min_z: f64,
         max_x: f64,
         max_z: f64| {
            queue(
                "terrain.region.create",
                object(vec![
                    ("path", path.to_string().into()),
                    ("name", name.to_string().into()),
                    ("bounds", serde_json::json!([min_x, min_z, max_x, max_z])),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_region_split",
        |path: ImmutableString,
         region: ImmutableString,
         axis: ImmutableString,
         at: f64,
         new_name: ImmutableString| {
            queue(
                "terrain.region.split",
                object(vec![
                    ("path", path.to_string().into()),
                    ("region", region.to_string().into()),
                    ("axis", axis.to_string().into()),
                    ("at", serde_json::json!(at)),
                    ("new_name", new_name.to_string().into()),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_region_resize",
        |path: ImmutableString,
         region: ImmutableString,
         min_x: f64,
         min_z: f64,
         max_x: f64,
         max_z: f64| {
            queue(
                "terrain.region.resize",
                object(vec![
                    ("path", path.to_string().into()),
                    ("region", region.to_string().into()),
                    ("bounds", serde_json::json!([min_x, min_z, max_x, max_z])),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_region_move",
        |path: ImmutableString, region: ImmutableString, dx: f64, dz: f64| {
            queue(
                "terrain.region.move",
                object(vec![
                    ("path", path.to_string().into()),
                    ("region", region.to_string().into()),
                    ("dx", serde_json::json!(dx)),
                    ("dz", serde_json::json!(dz)),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_sculpt",
        |path: ImmutableString, x: f64, z: f64, radius: f64, strength: f64| {
            queue(
                "terrain.sculpt",
                object(vec![
                    ("path", path.to_string().into()),
                    ("x", serde_json::json!(x)),
                    ("z", serde_json::json!(z)),
                    ("radius", serde_json::json!(radius)),
                    ("strength", serde_json::json!(strength)),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_paint",
        |path: ImmutableString, x: f64, z: f64, radius: f64, layer: i64, strength: f64| {
            queue(
                "terrain.paint",
                object(vec![
                    ("path", path.to_string().into()),
                    ("x", serde_json::json!(x)),
                    ("z", serde_json::json!(z)),
                    ("radius", serde_json::json!(radius)),
                    ("layer", serde_json::json!(layer)),
                    ("strength", serde_json::json!(strength)),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_bake",
        |path: ImmutableString| -> TerrainRhaiResult<()> {
            queue(
                "terrain.bake",
                object(vec![("path", path.to_string().into())]),
            )
        },
    );
    engine.register_fn(
        "terrain_undo",
        |path: ImmutableString| -> TerrainRhaiResult<()> {
            queue(
                "terrain.undo",
                object(vec![("path", path.to_string().into())]),
            )
        },
    );
    engine.register_fn(
        "terrain_redo",
        |path: ImmutableString| -> TerrainRhaiResult<()> {
            queue(
                "terrain.redo",
                object(vec![("path", path.to_string().into())]),
            )
        },
    );
}
