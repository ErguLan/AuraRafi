//! Rhai terrain authoring bridge.
//!
//! Rhai does not mutate terrain assets directly. It queues the exact command
//! name and JSON parameters that Console, CLI/MCP and Agent tools use. The
//! editor drains this thread-local queue and executes every request through
//! `raf_editor::commands::terrain`, so there is one validation and mutation
//! path rather than a second scripting implementation.
//!
//! Budgets are unlimited by default. Scripts can opt into explicit limits with
//! `terrain_set_budget(max_commands, max_bytes)`; any value `<= 0` means
//! unlimited for that dimension. `clear()` resets both the queue and the
//! budget, while `take_commands()` drains the queue and keeps the budget until
//! the next `clear()`.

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

#[derive(Debug, Clone, Copy, Default)]
struct TerrainScriptBudget {
    max_commands: Option<usize>,
    max_params_bytes: Option<usize>,
}

#[derive(Default)]
struct TerrainScriptState {
    queue: Vec<TerrainScriptCommand>,
    budget: TerrainScriptBudget,
    /// Commands queued since the budget was configured or cleared. Used by the
    /// optional `max_commands` ceiling so draining the queue does not reset it.
    queued_total: usize,
}

thread_local! {
    static STATE: RefCell<TerrainScriptState> = RefCell::new(TerrainScriptState::default());
}

fn runtime_error(message: impl Into<String>) -> Box<rhai::EvalAltResult> {
    let message: String = message.into();
    Box::new(rhai::EvalAltResult::ErrorRuntime(
        message.into(),
        rhai::Position::NONE,
    ))
}

/// Configure optional limits for the current script thread.
///
/// Negative or zero values mean unlimited for that dimension. The default
/// state is unlimited for both commands and parameter bytes.
pub fn set_budget(max_commands: i64, max_params_bytes: i64) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.budget = TerrainScriptBudget {
            max_commands: (max_commands > 0).then_some(max_commands as usize),
            max_params_bytes: (max_params_bytes > 0).then_some(max_params_bytes as usize),
        };
        state.queued_total = 0;
    });
}

fn queue(name: impl Into<String>, params_json: impl Into<String>) -> TerrainRhaiResult<()> {
    let name = name.into();
    let params_json = params_json.into();
    if !name.starts_with("terrain.") {
        return Err(runtime_error(format!(
            "terrain command '{name}' must start with terrain."
        )));
    }
    if serde_json::from_str::<serde_json::Value>(&params_json)
        .ok()
        .and_then(|value| value.as_object().cloned())
        .is_none()
    {
        return Err(runtime_error(
            "terrain command parameters must be a JSON object",
        ));
    }
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        if let Some(limit) = state.budget.max_params_bytes {
            if params_json.len() > limit {
                return Err(runtime_error(format!(
                    "terrain command parameters exceed the configured budget of {limit} bytes"
                )));
            }
        }
        if let Some(limit) = state.budget.max_commands {
            if state.queued_total >= limit {
                return Err(runtime_error(format!(
                    "terrain script command budget exceeded ({limit} commands)"
                )));
            }
        }
        state.queued_total = state.queued_total.saturating_add(1);
        state.queue.push(TerrainScriptCommand { name, params_json });
        Ok(())
    })
}

/// Drain requests queued by the current script thread. The configured budget
/// stays active until `clear()` resets it.
pub fn take_commands() -> Vec<TerrainScriptCommand> {
    STATE.with(|state| std::mem::take(&mut state.borrow_mut().queue))
}

/// Clear queued requests and reset the optional budget to unlimited.
pub fn clear() {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.queue.clear();
        state.budget = TerrainScriptBudget::default();
        state.queued_total = 0;
    });
}

pub fn pending_count() -> usize {
    STATE.with(|state| state.borrow().queue.len())
}

fn object(entries: Vec<(&str, serde_json::Value)>) -> String {
    let mut map = serde_json::Map::new();
    for (key, value) in entries {
        map.insert(key.to_string(), value);
    }
    serde_json::Value::Object(map).to_string()
}

fn json_object(
    params_json: &str,
    label: &str,
) -> TerrainRhaiResult<serde_json::Map<String, serde_json::Value>> {
    let value: serde_json::Value = serde_json::from_str(params_json)
        .map_err(|error| runtime_error(format!("{label} must be valid JSON: {error}")))?;
    match value {
        serde_json::Value::Object(map) => Ok(map),
        _ => Err(runtime_error(format!("{label} must be a JSON object"))),
    }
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
        "terrain_set_budget",
        |max_commands: i64, max_bytes: i64| {
            set_budget(max_commands, max_bytes);
        },
    );

    // Existing convenience helpers.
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

    // World, recipe, region and plan helpers.
    engine.register_fn(
        "terrain_world_create",
        |path: ImmutableString| -> TerrainRhaiResult<()> {
            queue(
                "terrain.world.create",
                object(vec![("path", path.to_string().into())]),
            )
        },
    );
    engine.register_fn(
        "terrain_world_create_recipe",
        |path: ImmutableString, recipe: ImmutableString| -> TerrainRhaiResult<()> {
            queue(
                "terrain.world.create",
                object(vec![
                    ("path", path.to_string().into()),
                    ("recipe", recipe.to_string().into()),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_world_resize",
        |path: ImmutableString, size_m: f64, extent: ImmutableString| -> TerrainRhaiResult<()> {
            queue(
                "terrain.world.resize",
                object(vec![
                    ("path", path.to_string().into()),
                    ("size_m", serde_json::json!(size_m)),
                    ("extent", extent.to_string().into()),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_recipe_list",
        || -> TerrainRhaiResult<()> {
            queue(
                "terrain.recipe",
                object(vec![("action", serde_json::json!("list"))]),
            )
        },
    );
    engine.register_fn(
        "terrain_recipe_inspect",
        |recipe: ImmutableString| -> TerrainRhaiResult<()> {
            queue(
                "terrain.recipe",
                object(vec![
                    ("action", serde_json::json!("inspect")),
                    ("recipe", recipe.to_string().into()),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_recipe_apply",
        |recipe: ImmutableString, path: ImmutableString| -> TerrainRhaiResult<()> {
            queue(
                "terrain.recipe",
                object(vec![
                    ("action", serde_json::json!("apply")),
                    ("recipe", recipe.to_string().into()),
                    ("path", path.to_string().into()),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_recipe_save",
        |recipe: ImmutableString, name: ImmutableString| -> TerrainRhaiResult<()> {
            queue(
                "terrain.recipe",
                object(vec![
                    ("action", serde_json::json!("save")),
                    ("recipe", recipe.to_string().into()),
                    ("name", name.to_string().into()),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_region_grid",
        |path: ImmutableString,
         rows: i64,
         columns: i64,
         prefix: ImmutableString| -> TerrainRhaiResult<()> {
            queue(
                "terrain.region.grid",
                object(vec![
                    ("path", path.to_string().into()),
                    ("rows", serde_json::json!(rows)),
                    ("columns", serde_json::json!(columns)),
                    ("prefix", prefix.to_string().into()),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_region_generate",
        |path: ImmutableString,
         region: ImmutableString,
         lod: i64| -> TerrainRhaiResult<()> {
            queue(
                "terrain.region.generate",
                object(vec![
                    ("path", path.to_string().into()),
                    ("region", region.to_string().into()),
                    ("lod", serde_json::json!(lod)),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_region_update",
        |path: ImmutableString,
         region: ImmutableString,
         params_json: ImmutableString| -> TerrainRhaiResult<()> {
            let params_text = params_json.to_string();
            let mut map = json_object(&params_text, "terrain_region_update params_json")?;
            map.insert("path".to_string(), serde_json::json!(path.to_string()));
            map.insert("region".to_string(), serde_json::json!(region.to_string()));
            queue(
                "terrain.region.update",
                serde_json::Value::Object(map).to_string(),
            )
        },
    );
    engine.register_fn(
        "terrain_apply_plan",
        |path: ImmutableString, plan_json: ImmutableString| -> TerrainRhaiResult<()> {
            let plan_text = plan_json.to_string();
            let value: serde_json::Value = serde_json::from_str(&plan_text).map_err(|error| {
                runtime_error(format!(
                    "terrain_apply_plan plan_json must be valid JSON: {error}"
                ))
            })?;
            let mut map = match value {
                serde_json::Value::Array(operations) => {
                    let mut map = serde_json::Map::new();
                    map.insert(
                        "operations".to_string(),
                        serde_json::Value::Array(operations),
                    );
                    map
                }
                serde_json::Value::Object(map) => map,
                _ => {
                    return Err(runtime_error(
                        "terrain_apply_plan plan_json must be a JSON array or object",
                    ))
                }
            };
            map.entry("path".to_string())
                .or_insert_with(|| serde_json::json!(path.to_string()));
            queue(
                "terrain.apply_plan",
                serde_json::Value::Object(map).to_string(),
            )
        },
    );

    // Perception, deformation and diagnostics helpers.
    engine.register_fn(
        "terrain_deform",
        |path: ImmutableString,
         x: f64,
         z: f64,
         radius: f64,
         kind: ImmutableString,
         amount: f64| -> TerrainRhaiResult<()> {
            queue(
                "terrain.deform",
                object(vec![
                    ("path", path.to_string().into()),
                    ("x", serde_json::json!(x)),
                    ("z", serde_json::json!(z)),
                    ("radius", serde_json::json!(radius)),
                    ("kind", kind.to_string().into()),
                    ("amount", serde_json::json!(amount)),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_sample",
        |path: ImmutableString, x: f64, z: f64| -> TerrainRhaiResult<()> {
            queue(
                "terrain.sample",
                object(vec![
                    ("path", path.to_string().into()),
                    ("x", serde_json::json!(x)),
                    ("z", serde_json::json!(z)),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_raycast",
        |path: ImmutableString,
         ox: f64,
         oy: f64,
         oz: f64,
         dx: f64,
         dy: f64,
         dz: f64| -> TerrainRhaiResult<()> {
            queue(
                "terrain.raycast",
                object(vec![
                    ("path", path.to_string().into()),
                    ("origin", serde_json::json!([ox, oy, oz])),
                    ("direction", serde_json::json!([dx, dy, dz])),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_stats",
        |path: ImmutableString| -> TerrainRhaiResult<()> {
            queue(
                "terrain.stats",
                object(vec![("path", path.to_string().into())]),
            )
        },
    );
    engine.register_fn(
        "terrain_map",
        |path: ImmutableString, output: ImmutableString| -> TerrainRhaiResult<()> {
            queue(
                "terrain.map",
                object(vec![
                    ("path", path.to_string().into()),
                    ("output", output.to_string().into()),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_cross_section",
        |path: ImmutableString, x1: f64, z1: f64, x2: f64, z2: f64| -> TerrainRhaiResult<()> {
            queue(
                "terrain.cross_section",
                object(vec![
                    ("path", path.to_string().into()),
                    ("x1", serde_json::json!(x1)),
                    ("z1", serde_json::json!(z1)),
                    ("x2", serde_json::json!(x2)),
                    ("z2", serde_json::json!(z2)),
                ]),
            )
        },
    );
    engine.register_fn(
        "terrain_sites",
        |path: ImmutableString, count: i64| -> TerrainRhaiResult<()> {
            queue(
                "terrain.sites",
                object(vec![
                    ("path", path.to_string().into()),
                    ("count", serde_json::json!(count)),
                ]),
            )
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budgets_are_unlimited_by_default_and_reset_only_on_clear() {
        clear();
        for index in 0..130 {
            queue(
                "terrain.info",
                format!("{{\"path\":\"terrain/{index}.rterrain\"}}"),
            )
            .unwrap();
        }
        assert_eq!(pending_count(), 130);
        assert_eq!(take_commands().len(), 130);
        assert!(queue("terrain.info", "[]").is_err());

        clear();
        set_budget(2, 1024);
        queue("terrain.info", "{}").unwrap();
        queue("terrain.info", "{}").unwrap();
        assert!(queue("terrain.info", "{}").is_err());
        assert_eq!(take_commands().len(), 2);
        // take_commands keeps the budget until clear resets it.
        assert!(queue("terrain.info", "{}").is_err());
        clear();
        queue("terrain.info", "{}").unwrap();
        assert_eq!(pending_count(), 1);

        clear();
        set_budget(-1, -1);
        for _ in 0..80 {
            queue("terrain.info", "{}").unwrap();
        }
        assert_eq!(take_commands().len(), 80);
        clear();
    }
}
