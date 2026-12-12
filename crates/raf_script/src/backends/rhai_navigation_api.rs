//! Rhai registration for the navigation Host API.
//!
//! Every function validates its numeric arguments before forwarding a bounded
//! request to [`crate::navigation_api::NavigationHost`]. Return values are
//! compact maps or arrays so gameplay scripts do not receive host types.

use super::rhai_backend::{with_ctx, RhaiResult};
use crate::host_api::ScriptContext;
use crate::navigation_api::{
    NavBakeSettings, NavPathStatus, NAV_DEFAULT_PROFILE, NAV_MAX_PATH_POINTS,
};
use crate::NodeHandle;
use glam::Vec3;
use rhai::{Array, Dynamic, Engine, Map, INT};

const MAX_ABS_COORDINATE: f64 = 1.0e6;
const MIN_CELL_SIZE: f64 = 0.05;
const MAX_CELL_SIZE: f64 = 4.0;
const MIN_TILE_SIZE: f64 = 0.5;
const MAX_TILE_SIZE: f64 = 256.0;

fn finite(value: f64, name: &str) -> RhaiResult<f32> {
    if !value.is_finite() {
        return Err(format!("{name} must be finite").into());
    }
    let value = value as f32;
    if !value.is_finite() {
        return Err(format!("{name} is outside the supported numeric range").into());
    }
    Ok(value)
}

fn coordinate(value: f64, name: &str) -> RhaiResult<f32> {
    if !value.is_finite() || value.abs() > MAX_ABS_COORDINATE {
        return Err(format!("{name} must be finite and within ±1000000").into());
    }
    Ok(value as f32)
}

fn bounded(value: f64, name: &str, min: f32, max: f32) -> RhaiResult<f32> {
    let value = finite(value, name)?;
    if value < min || value > max {
        return Err(format!("{name} must be between {min} and {max}").into());
    }
    Ok(value)
}

fn positive_id(value: INT, name: &str) -> RhaiResult<u32> {
    let value = u32::try_from(value).map_err(|_| format!("{name} must be a positive integer"))?;
    if value == 0 {
        return Err(format!("{name} must be a positive integer").into());
    }
    Ok(value)
}

fn dynamic_number(value: &Dynamic) -> Option<f64> {
    if let Ok(value) = value.as_float() {
        return Some(value);
    }
    if let Ok(value) = value.as_int() {
        return Some(value as f64);
    }
    None
}

fn point_value(numbers: &[f64], name: &str) -> RhaiResult<Vec3> {
    let (x, y, z) = match numbers {
        [x, z] => (*x, 0.0, *z),
        [x, y, z] => (*x, *y, *z),
        _ => return Err(format!("{name} points must be [x, z] or [x, y, z]").into()),
    };
    Ok(Vec3::new(
        coordinate(x, "lane point x")?,
        if !y.is_finite() || y.abs() > MAX_ABS_COORDINATE {
            return Err("lane point y must be finite and within ±1000000".into());
        } else {
            y as f32
        },
        coordinate(z, "lane point z")?,
    ))
}

/// Accepts `[[x, z], [x, z], ...]`, `[[x, y, z], ...]` or a flat
/// `[x0, z0, x1, z1, ...]` numeric array.
fn lane_points(array: Array) -> RhaiResult<Vec<Vec3>> {
    let mut points = Vec::new();
    let flat = array.iter().all(|value| dynamic_number(value).is_some());
    if flat {
        if array.len() % 2 != 0 {
            return Err("flat lane points require an even number of coordinates".into());
        }
        for pair in array.chunks(2) {
            let numbers: Vec<f64> = pair.iter().filter_map(dynamic_number).collect();
            points.push(point_value(&numbers, "lane")?);
        }
    } else {
        for value in array {
            let numbers = value
                .try_cast::<Array>()
                .ok_or_else(|| "lane points must be arrays of numbers".to_string())?
                .iter()
                .filter_map(dynamic_number)
                .collect::<Vec<f64>>();
            points.push(point_value(&numbers, "lane")?);
        }
    }
    if points.len() < 2 || points.len() > raf_navigation::MAX_LANE_POINTS {
        return Err(format!(
            "a lane needs 2..={} points",
            raf_navigation::MAX_LANE_POINTS
        )
        .into());
    }
    Ok(points)
}

fn lane_ids(array: Array) -> RhaiResult<Vec<u32>> {
    if array.len() > raf_navigation::MAX_SIGNAL_GREEN_LANES {
        return Err(format!(
            "a signal phase supports at most {} green lanes",
            raf_navigation::MAX_SIGNAL_GREEN_LANES
        )
        .into());
    }
    array
        .iter()
        .map(|value| {
            let value = value
                .as_int()
                .map_err(|_| "green lane ids must be integers".to_string())?;
            positive_id(value, "traffic lane")
        })
        .collect()
}

fn optional_id(value: INT, name: &str) -> RhaiResult<Option<u32>> {
    if value == 0 {
        Ok(None)
    } else {
        positive_id(value, name).map(Some)
    }
}

fn phase_seconds(value: f64, name: &str) -> RhaiResult<f32> {
    bounded(
        value,
        name,
        raf_navigation::MIN_SIGNAL_PHASE_SECONDS,
        raf_navigation::MAX_SIGNAL_PHASE_SECONDS,
    )
}

fn bake_settings(cell_size: f64, tile_size: f64) -> RhaiResult<NavBakeSettings> {
    let cell_size = bounded(
        cell_size,
        "nav cell size",
        MIN_CELL_SIZE as f32,
        MAX_CELL_SIZE as f32,
    )?;
    let tile_size = bounded(
        tile_size,
        "nav tile size",
        MIN_TILE_SIZE as f32,
        MAX_TILE_SIZE as f32,
    )?;
    if tile_size < cell_size {
        return Err("nav tile size must be at least the cell size".into());
    }
    Ok(NavBakeSettings {
        cell_size,
        tile_size,
    })
}

fn dynamic_float(value: f32) -> Dynamic {
    Dynamic::from_float(value as f64)
}

fn script_error(message: String) -> crate::ScriptError {
    crate::ScriptError::InvalidArgument(message)
}

fn point_array(point: Vec3) -> Array {
    vec![
        dynamic_float(point.x),
        dynamic_float(point.y),
        dynamic_float(point.z),
    ]
}

fn bake_map(info: crate::navigation_api::NavBakeInfo) -> Map {
    let mut map = Map::new();
    map.insert("profiles".into(), Dynamic::from_int(info.profiles as INT));
    map.insert("tiles".into(), Dynamic::from_int(info.tiles as INT));
    map.insert("polygons".into(), Dynamic::from_int(info.polygons as INT));
    map.insert(
        "revision".into(),
        Dynamic::from_int(info.revision.min(i64::MAX as u64) as INT),
    );
    map.insert("source".into(), Dynamic::from(info.source.slug()));
    map.insert("hash".into(), Dynamic::from(info.hash.clone()));
    map.insert(
        "asset_path".into(),
        info.asset_path
            .as_ref()
            .map(|path| Dynamic::from(path.clone()))
            .unwrap_or(Dynamic::UNIT),
    );
    let warnings: Array = info
        .warnings
        .iter()
        .take(16)
        .map(|warning| Dynamic::from(warning.clone()))
        .collect();
    map.insert("warnings".into(), Dynamic::from_array(warnings));
    map
}

fn path_map(info: crate::navigation_api::NavPathInfo) -> Map {
    let mut map = Map::new();
    let status = info.status.unwrap_or(NavPathStatus::Failed).slug();
    map.insert("status".into(), Dynamic::from(status));
    map.insert("length".into(), dynamic_float(info.length));
    map.insert("expanded".into(), Dynamic::from_int(info.expanded as INT));
    map.insert(
        "revision".into(),
        Dynamic::from_int(info.revision.min(i64::MAX as u64) as INT),
    );
    let points: Array = info
        .points
        .iter()
        .take(NAV_MAX_PATH_POINTS)
        .map(|point| Dynamic::from_array(point_array(*point)))
        .collect();
    map.insert("points".into(), Dynamic::from_array(points));
    map
}

fn nearest_map(info: crate::navigation_api::NavNearestInfo) -> Map {
    let mut map = Map::new();
    map.insert("x".into(), dynamic_float(info.position.x));
    map.insert("y".into(), dynamic_float(info.position.y));
    map.insert("z".into(), dynamic_float(info.position.z));
    map.insert("distance".into(), dynamic_float(info.distance));
    map.insert("tile_x".into(), Dynamic::from_int(info.poly.tile.x as INT));
    map.insert("tile_z".into(), Dynamic::from_int(info.poly.tile.z as INT));
    map.insert("poly".into(), Dynamic::from_int(info.poly.index as INT));
    map
}

fn sample_map(info: crate::navigation_api::NavSampleInfo) -> Map {
    let mut map = Map::new();
    map.insert("x".into(), dynamic_float(info.position.x));
    map.insert("y".into(), dynamic_float(info.position.y));
    map.insert("z".into(), dynamic_float(info.position.z));
    map.insert("walkable".into(), Dynamic::from(info.walkable));
    map.insert(
        "cost".into(),
        info.cost.map(dynamic_float).unwrap_or(Dynamic::UNIT),
    );
    map.insert("dir_x".into(), dynamic_float(info.direction.x));
    map.insert("dir_z".into(), dynamic_float(info.direction.z));
    map
}

fn nav_bake() -> RhaiResult<Map> {
    nav_bake_with_size(0.4, 16.0)
}

fn nav_bake_with_size(cell_size: f64, tile_size: f64) -> RhaiResult<Map> {
    let settings = bake_settings(cell_size, tile_size)?;
    with_ctx(|ctx| {
        let geometry = crate::navigation_api::scene_navigation_geometry(ctx.scene);
        if geometry.geometry.is_empty() {
            return Err(script_error(
                "navigation geometry is empty; add walkable scene geometry first".into(),
            ));
        }
        let info = ctx
            .navigation()?
            .nav_bake(&geometry.geometry, settings)
            .map_err(script_error)?;
        Ok(bake_map(info))
    })
}

fn nav_path(start_x: f64, start_z: f64, goal_x: f64, goal_z: f64) -> RhaiResult<Map> {
    let start = Vec3::new(
        coordinate(start_x, "start x")?,
        0.0,
        coordinate(start_z, "start z")?,
    );
    let goal = Vec3::new(
        coordinate(goal_x, "goal x")?,
        0.0,
        coordinate(goal_z, "goal z")?,
    );
    with_ctx(|ctx| {
        let info = ctx
            .navigation()?
            .nav_path(NAV_DEFAULT_PROFILE, start, goal, NAV_MAX_PATH_POINTS)
            .map_err(script_error)?;
        Ok(path_map(info))
    })
}

fn nav_nearest(x: f64, z: f64) -> RhaiResult<Dynamic> {
    nav_nearest_with_distance(x, z, 4.0)
}

fn nav_nearest_with_distance(x: f64, z: f64, max_distance: f64) -> RhaiResult<Dynamic> {
    let point = Vec3::new(coordinate(x, "x")?, 0.0, coordinate(z, "z")?);
    let max_distance = bounded(max_distance, "max distance", 0.0, 1000.0)?;
    with_ctx(|ctx| {
        let info = ctx
            .navigation()?
            .nav_nearest(NAV_DEFAULT_PROFILE, point, max_distance)
            .map_err(script_error)?;
        Ok(match info {
            Some(info) => Dynamic::from_map(nearest_map(info)),
            None => Dynamic::UNIT,
        })
    })
}

fn nav_sample(x: f64, z: f64) -> RhaiResult<Dynamic> {
    let point = Vec3::new(coordinate(x, "x")?, 0.0, coordinate(z, "z")?);
    with_ctx(|ctx| {
        let info = ctx
            .navigation()?
            .nav_sample(NAV_DEFAULT_PROFILE, point)
            .map_err(script_error)?;
        Ok(match info {
            Some(info) => Dynamic::from_map(sample_map(info)),
            None => Dynamic::UNIT,
        })
    })
}

fn crowd_spawn(x: f64, z: f64) -> RhaiResult<INT> {
    let position = Vec3::new(coordinate(x, "x")?, 0.0, coordinate(z, "z")?);
    with_ctx(|ctx| {
        let id = ctx
            .navigation()?
            .crowd_spawn(NAV_DEFAULT_PROFILE, position, None)
            .map_err(script_error)?;
        Ok(id.min(INT::MAX as u64) as INT)
    })
}

fn crowd_spawn_with_target(x: f64, z: f64, target_x: f64, target_z: f64) -> RhaiResult<INT> {
    let position = Vec3::new(coordinate(x, "x")?, 0.0, coordinate(z, "z")?);
    let target = Vec3::new(
        coordinate(target_x, "target x")?,
        0.0,
        coordinate(target_z, "target z")?,
    );
    with_ctx(|ctx| {
        let id = ctx
            .navigation()?
            .crowd_spawn(NAV_DEFAULT_PROFILE, position, Some(target))
            .map_err(script_error)?;
        Ok(id.min(INT::MAX as u64) as INT)
    })
}

fn crowd_set_target(agent: INT, x: f64, z: f64) -> RhaiResult<bool> {
    let agent = u64::try_from(agent).map_err(|_| "crowd agent id must be a positive integer")?;
    if agent == 0 {
        return Err("crowd agent id must be a positive integer".into());
    }
    let target = Vec3::new(coordinate(x, "target x")?, 0.0, coordinate(z, "target z")?);
    with_ctx(|ctx| {
        ctx.navigation()?
            .crowd_set_target(agent, target)
            .map_err(script_error)
    })
}

fn crowd_agent_id(agent: INT) -> RhaiResult<u64> {
    let agent = u64::try_from(agent).map_err(|_| "crowd agent id must be a positive integer")?;
    if agent == 0 {
        return Err("crowd agent id must be a positive integer".into());
    }
    Ok(agent)
}

fn bound_entity_uuid(
    handle: NodeHandle,
    ctx: &ScriptContext<'_>,
) -> crate::ScriptResult<uuid::Uuid> {
    let id = handle.resolve(ctx)?;
    ctx.scene
        .get(id)
        .map(|node| node.uuid)
        .ok_or_else(|| script_error("crowd entity does not exist".into()))
}

fn crowd_bind_to_entity(agent: INT, entity: NodeHandle) -> RhaiResult<bool> {
    let agent = crowd_agent_id(agent)?;
    with_ctx(|ctx| {
        let entity = bound_entity_uuid(entity, ctx)?;
        ctx.navigation()?
            .crowd_bind(agent, entity)
            .map_err(script_error)
    })
}

/// Spawns an agent and binds it atomically: when the bind fails the fresh
/// agent is removed again before the error reaches the script.
fn crowd_spawn_bound(
    x: f64,
    z: f64,
    target_x: f64,
    target_z: f64,
    entity: NodeHandle,
) -> RhaiResult<INT> {
    let position = Vec3::new(coordinate(x, "x")?, 0.0, coordinate(z, "z")?);
    let target = Vec3::new(
        coordinate(target_x, "target x")?,
        0.0,
        coordinate(target_z, "target z")?,
    );
    with_ctx(|ctx| {
        let entity = bound_entity_uuid(entity, ctx)?;
        let host = ctx.navigation()?;
        let agent = host
            .crowd_spawn(NAV_DEFAULT_PROFILE, position, Some(target))
            .map_err(script_error)?;
        let failure = match host.crowd_bind(agent, entity) {
            Ok(true) => return Ok(agent.min(INT::MAX as u64) as INT),
            Ok(false) => "Crowd binding was rejected".to_string(),
            Err(error) => error,
        };
        match host.crowd_remove(agent) {
            Ok(true) => Err(script_error(failure)),
            _ => Err(script_error(format!("{failure}; could not remove crowd agent {agent}"))),
        }
    })
}

fn crowd_get_position(agent: INT) -> RhaiResult<Dynamic> {
    let agent = crowd_agent_id(agent)?;
    with_ctx(|ctx| {
        let position = ctx
            .navigation()?
            .crowd_get_position(agent)
            .map_err(script_error)?;
        Ok(match position {
            Some(position) => Dynamic::from_array(point_array(position)),
            None => Dynamic::UNIT,
        })
    })
}

/// State slug (`idle`/`walking`/`blocked`/`arrived`). A missing agent
/// returns an empty string so scripts can tell absence from `idle`.
fn crowd_get_state(agent: INT) -> RhaiResult<String> {
    let agent = crowd_agent_id(agent)?;
    with_ctx(|ctx| {
        Ok(ctx
            .navigation()?
            .crowd_get_state(agent)
            .map_err(script_error)?
            .unwrap_or_default())
    })
}

fn crowd_remove(agent: INT) -> RhaiResult<bool> {
    let agent = crowd_agent_id(agent)?;
    with_ctx(|ctx| ctx.navigation()?.crowd_remove(agent).map_err(script_error))
}

fn crowd_set_speed(agent: INT, speed: f64) -> RhaiResult<bool> {
    let agent = crowd_agent_id(agent)?;
    let speed = bounded(speed, "crowd speed", 0.01, 60.0)?;
    with_ctx(|ctx| {
        ctx.navigation()?
            .crowd_set_speed(agent, speed)
            .map_err(script_error)
    })
}

fn traffic_spawn(lane: INT, distance: f64, speed: f64) -> RhaiResult<INT> {
    let lane = positive_id(lane, "traffic lane")?;
    let distance = bounded(distance, "traffic distance", 0.0, 1_000_000.0)?;
    let speed = bounded(speed, "traffic speed", 0.0, 60.0)?;
    with_ctx(|ctx| {
        let id = ctx
            .navigation()?
            .traffic_spawn(lane, distance, speed)
            .map_err(script_error)?;
        Ok(id.min(INT::MAX as u64) as INT)
    })
}

fn traffic_request_crossing(crossing: INT) -> RhaiResult<bool> {
    let crossing = positive_id(crossing, "traffic crossing")?;
    with_ctx(|ctx| {
        ctx.navigation()?
            .traffic_request_crossing(crossing)
            .map_err(script_error)
    })
}

fn traffic_lane_create(points: Array, width: f64, speed_limit: f64) -> RhaiResult<INT> {
    let points = lane_points(points)?;
    let width = bounded(
        width,
        "traffic lane width",
        raf_navigation::MIN_LANE_WIDTH,
        raf_navigation::MAX_LANE_WIDTH,
    )?;
    let speed_limit = bounded(
        speed_limit,
        "traffic lane speed",
        raf_navigation::MIN_LANE_SPEED,
        raf_navigation::MAX_LANE_SPEED,
    )?;
    with_ctx(|ctx| {
        let id = ctx
            .navigation()?
            .traffic_lane_create(points, width, speed_limit)
            .map_err(script_error)?;
        Ok(id.min(INT::MAX as u32) as INT)
    })
}

fn traffic_lane_update(lane: INT, points: Array, width: f64, speed_limit: f64) -> RhaiResult<bool> {
    let lane = positive_id(lane, "traffic lane")?;
    let points = if points.is_empty() {
        None
    } else {
        Some(lane_points(points)?)
    };
    let width = if width == 0.0 {
        None
    } else {
        Some(bounded(
            width,
            "traffic lane width",
            raf_navigation::MIN_LANE_WIDTH,
            raf_navigation::MAX_LANE_WIDTH,
        )?)
    };
    let speed_limit = if speed_limit == 0.0 {
        None
    } else {
        Some(bounded(
            speed_limit,
            "traffic lane speed",
            raf_navigation::MIN_LANE_SPEED,
            raf_navigation::MAX_LANE_SPEED,
        )?)
    };
    with_ctx(|ctx| {
        ctx.navigation()?
            .traffic_lane_update(lane, points, width, speed_limit)
            .map_err(script_error)
    })
}

fn traffic_lane_set_points(lane: INT, points: Array) -> RhaiResult<bool> {
    traffic_lane_update(lane, points, 0.0, 0.0)
}

fn traffic_lane_set_width(lane: INT, width: f64) -> RhaiResult<bool> {
    traffic_lane_update(lane, Array::new(), width, 0.0)
}

fn traffic_lane_set_speed(lane: INT, speed_limit: f64) -> RhaiResult<bool> {
    traffic_lane_update(lane, Array::new(), 0.0, speed_limit)
}

fn traffic_lane_connect(from: INT, to: INT, stop_line: f64) -> RhaiResult<bool> {
    let from = positive_id(from, "traffic lane")?;
    let to = positive_id(to, "traffic lane")?;
    let stop_line = bounded(stop_line, "traffic stop line", 0.0, 1_000_000.0)?;
    with_ctx(|ctx| {
        ctx.navigation()?
            .traffic_lane_connect(from, to, stop_line)
            .map_err(script_error)
    })
}

fn traffic_signal_create(
    green_lanes: Array,
    green: f64,
    yellow: f64,
    all_red: f64,
    pedestrian: f64,
    crossing: INT,
) -> RhaiResult<INT> {
    let green_lanes = lane_ids(green_lanes)?;
    let green = phase_seconds(green, "traffic green duration")?;
    let yellow = phase_seconds(yellow, "traffic yellow duration")?;
    let all_red = phase_seconds(all_red, "traffic all-red duration")?;
    let pedestrian = if pedestrian == 0.0 {
        None
    } else {
        Some(phase_seconds(pedestrian, "traffic pedestrian duration")?)
    };
    let crossing = optional_id(crossing, "traffic crossing")?;
    if pedestrian.is_some() && crossing.is_none() {
        return Err("traffic pedestrian phase requires a crossing id".into());
    }
    with_ctx(|ctx| {
        let id = ctx
            .navigation()?
            .traffic_signal_create(
                green_lanes,
                green,
                yellow,
                all_red,
                pedestrian.unwrap_or(0.0),
                crossing,
            )
            .map_err(script_error)?;
        Ok(id.min(INT::MAX as u32) as INT)
    })
}

fn traffic_signal_set_phase(signal: INT, phase: INT) -> RhaiResult<bool> {
    let signal = positive_id(signal, "traffic signal")?;
    let phase = usize::try_from(phase)
        .map_err(|_| "traffic signal phase must be a non-negative integer")?;
    if phase >= raf_navigation::MAX_SIGNAL_PHASES {
        return Err(format!(
            "traffic signal phase must be below {}",
            raf_navigation::MAX_SIGNAL_PHASES
        )
        .into());
    }
    with_ctx(|ctx| {
        ctx.navigation()?
            .traffic_signal_set_phase(signal, phase)
            .map_err(script_error)
    })
}

fn traffic_signal_set_duration(signal: INT, phase: INT, duration: f64) -> RhaiResult<bool> {
    let signal = positive_id(signal, "traffic signal")?;
    let phase = usize::try_from(phase)
        .map_err(|_| "traffic signal phase must be a non-negative integer")?;
    if phase >= raf_navigation::MAX_SIGNAL_PHASES {
        return Err(format!(
            "traffic signal phase must be below {}",
            raf_navigation::MAX_SIGNAL_PHASES
        )
        .into());
    }
    let duration = phase_seconds(duration, "traffic phase duration")?;
    with_ctx(|ctx| {
        ctx.navigation()?
            .traffic_signal_set_duration(signal, phase, duration)
            .map_err(script_error)
    })
}

fn traffic_crossing_create(
    x: f64,
    z: f64,
    width: f64,
    length: f64,
    signal: INT,
) -> RhaiResult<INT> {
    let position = Vec3::new(
        coordinate(x, "crossing x")?,
        0.0,
        coordinate(z, "crossing z")?,
    );
    let width = bounded(width, "traffic crossing width", 0.5, 50.0)?;
    let length = bounded(length, "traffic crossing length", 0.5, 200.0)?;
    let signal = optional_id(signal, "traffic signal")?;
    with_ctx(|ctx| {
        let id = ctx
            .navigation()?
            .traffic_crossing_create(position, width, length, signal)
            .map_err(script_error)?;
        Ok(id.min(INT::MAX as u32) as INT)
    })
}

fn traffic_crossing_set_signal(crossing: INT, signal: INT) -> RhaiResult<bool> {
    let crossing = positive_id(crossing, "traffic crossing")?;
    let signal = optional_id(signal, "traffic signal")?;
    with_ctx(|ctx| {
        ctx.navigation()?
            .traffic_crossing_set_signal(crossing, signal)
            .map_err(script_error)
    })
}

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn("nav_bake", nav_bake);
    engine.register_fn("nav_bake", nav_bake_with_size);
    engine.register_fn("nav_path", nav_path);
    engine.register_fn("nav_nearest", nav_nearest);
    engine.register_fn("nav_nearest", nav_nearest_with_distance);
    engine.register_fn("nav_sample", nav_sample);
    engine.register_fn("crowd_spawn", crowd_spawn);
    engine.register_fn("crowd_spawn", crowd_spawn_with_target);
    engine.register_fn("crowd_set_target", crowd_set_target);
    engine.register_fn("crowd_bind_to_entity", crowd_bind_to_entity);
    engine.register_fn("crowd_spawn_bound", crowd_spawn_bound);
    engine.register_fn("crowd_get_position", crowd_get_position);
    engine.register_fn("crowd_get_state", crowd_get_state);
    engine.register_fn("crowd_remove", crowd_remove);
    engine.register_fn("crowd_set_speed", crowd_set_speed);
    engine.register_fn("traffic_spawn", traffic_spawn);
    engine.register_fn("traffic_request_crossing", traffic_request_crossing);
    engine.register_fn("traffic_lane_create", traffic_lane_create);
    engine.register_fn("traffic_lane_update", traffic_lane_update);
    engine.register_fn("traffic_lane_set_points", traffic_lane_set_points);
    engine.register_fn("traffic_lane_set_width", traffic_lane_set_width);
    engine.register_fn("traffic_lane_set_speed", traffic_lane_set_speed);
    engine.register_fn("traffic_lane_connect", traffic_lane_connect);
    engine.register_fn("traffic_signal_create", traffic_signal_create);
    engine.register_fn("traffic_signal_set_phase", traffic_signal_set_phase);
    engine.register_fn("traffic_signal_set_duration", traffic_signal_set_duration);
    engine.register_fn("traffic_crossing_create", traffic_crossing_create);
    engine.register_fn("traffic_crossing_set_signal", traffic_crossing_set_signal);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backends::rhai_backend::{call_on_start, compile_source, create_engine};
    use crate::host_api::{
        AudioCommandQueue, InputSnapshot, ScriptContext, ScriptEventQueue, TimeInfo,
    };
    use crate::navigation_api::{NavBakeInfo, NavNearestInfo, NavPathInfo, NavSampleInfo};
    use crate::view::RuntimeViewState;
    use raf_core::scene::SceneGraph;
    use raf_navigation::{NavProfileId, NavSourceGeometry, PolyRef, TileCoord};

    #[derive(Default)]
    struct FakeNavigation {
        bakes: std::sync::atomic::AtomicUsize,
        paths: std::sync::atomic::AtomicUsize,
        last_start: std::sync::Mutex<Vec3>,
        bindings: std::sync::Mutex<Vec<(u64, uuid::Uuid)>>,
        removals: std::sync::atomic::AtomicUsize,
        spawned: std::sync::atomic::AtomicU64,
    }

    impl crate::navigation_api::NavigationHost for FakeNavigation {
        fn nav_bake(
            &self,
            _geometry: &NavSourceGeometry,
            _settings: NavBakeSettings,
        ) -> Result<NavBakeInfo, String> {
            self.bakes
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(NavBakeInfo {
                profiles: 1,
                tiles: 1,
                polygons: 2,
                revision: 3,
                warnings: Vec::new(),
                source: crate::navigation_api::NavBakeSource::Baked,
                hash: "test".into(),
                asset_path: None,
                bytes: 0,
            })
        }

        fn nav_path(
            &self,
            _profile: NavProfileId,
            start: Vec3,
            goal: Vec3,
            max_points: usize,
        ) -> Result<NavPathInfo, String> {
            self.paths
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            *self.last_start.lock().unwrap() = start;
            Ok(NavPathInfo {
                status: Some(NavPathStatus::Complete),
                points: vec![start, goal].into_iter().take(max_points).collect(),
                length: start.distance(goal),
                expanded: 7,
                revision: 3,
            })
        }

        fn nav_nearest(
            &self,
            _profile: NavProfileId,
            point: Vec3,
            _max_distance: f32,
        ) -> Result<Option<NavNearestInfo>, String> {
            Ok(Some(NavNearestInfo {
                position: point,
                distance: 0.0,
                poly: PolyRef::new(TileCoord::new(0, 0), 1),
            }))
        }

        fn nav_sample(
            &self,
            _profile: NavProfileId,
            point: Vec3,
        ) -> Result<Option<NavSampleInfo>, String> {
            Ok(Some(NavSampleInfo {
                position: point,
                walkable: true,
                cost: Some(1.5),
                direction: Vec3::X,
            }))
        }

        fn crowd_spawn(
            &self,
            _profile: NavProfileId,
            _position: Vec3,
            _target: Option<Vec3>,
        ) -> Result<u64, String> {
            Ok(11 + self.spawned.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
        }

        fn crowd_set_target(&self, agent: u64, _target: Vec3) -> Result<bool, String> {
            Ok(agent == 11)
        }

        fn crowd_bind(&self, agent: u64, entity: uuid::Uuid) -> Result<bool, String> {
            let mut bindings = self.bindings.lock().unwrap();
            if bindings
                .iter()
                .any(|(id, bound)| *bound == entity && *id == agent)
            {
                return Ok(true);
            }
            if bindings.iter().any(|(_, bound)| *bound == entity) {
                return Err(format!("entity {entity} is already bound"));
            }
            bindings.push((agent, entity));
            Ok(true)
        }

        fn crowd_remove(&self, agent: u64) -> Result<bool, String> {
            self.removals
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.bindings.lock().unwrap().retain(|(id, _)| *id != agent);
            Ok(true)
        }

        fn crowd_get_position(&self, agent: u64) -> Result<Option<Vec3>, String> {
            Ok(if agent == 11 {
                Some(Vec3::new(1.0, 0.0, 1.0))
            } else {
                None
            })
        }

        fn crowd_get_state(&self, agent: u64) -> Result<Option<String>, String> {
            Ok(if agent == 11 {
                Some("walking".to_string())
            } else {
                None
            })
        }

        fn crowd_set_speed(&self, agent: u64, _speed: f32) -> Result<bool, String> {
            Ok(agent == 11)
        }

        fn traffic_spawn(&self, lane: u32, _distance: f32, _speed: f32) -> Result<u64, String> {
            Ok(u64::from(lane) + 100)
        }

        fn traffic_request_crossing(&self, crossing: u32) -> Result<bool, String> {
            Ok(crossing > 0)
        }

        fn traffic_lane_create(
            &self,
            _points: Vec<Vec3>,
            _width: f32,
            _speed_limit: f32,
        ) -> Result<u32, String> {
            Ok(7)
        }

        fn traffic_lane_update(
            &self,
            _lane: u32,
            _points: Option<Vec<Vec3>>,
            _width: Option<f32>,
            _speed_limit: Option<f32>,
        ) -> Result<bool, String> {
            Ok(true)
        }

        fn traffic_lane_connect(
            &self,
            _from: u32,
            _to: u32,
            _stop_line: f32,
        ) -> Result<bool, String> {
            Ok(true)
        }

        fn traffic_signal_create(
            &self,
            _green_lanes: Vec<u32>,
            _green: f32,
            _yellow: f32,
            _all_red: f32,
            _pedestrian: f32,
            _crossing: Option<u32>,
        ) -> Result<u32, String> {
            Ok(8)
        }

        fn traffic_signal_set_phase(&self, _signal: u32, _phase: usize) -> Result<bool, String> {
            Ok(true)
        }

        fn traffic_signal_set_duration(
            &self,
            _signal: u32,
            _phase: usize,
            _duration: f32,
        ) -> Result<bool, String> {
            Ok(true)
        }

        fn traffic_crossing_create(
            &self,
            _position: Vec3,
            _width: f32,
            _length: f32,
            _signal: Option<u32>,
        ) -> Result<u32, String> {
            Ok(9)
        }

        fn traffic_crossing_set_signal(
            &self,
            _crossing: u32,
            _signal: Option<u32>,
        ) -> Result<bool, String> {
            Ok(true)
        }
    }

    fn run_script(source: &str, host: &std::sync::Arc<FakeNavigation>) -> Vec<String> {
        let engine = create_engine(100_000);
        let script = compile_source(&engine, "navigation.rhai", source).unwrap();
        let mut scene = SceneGraph::new();
        let mut view = RuntimeViewState::default();
        let input = InputSnapshot::default();
        let mut audio = AudioCommandQueue::default();
        let mut events = ScriptEventQueue::default();
        let result = {
            let mut ctx = ScriptContext {
                scene: &mut scene,
                view: &mut view,
                input: &input,
                audio: &mut audio,
                events: &mut events,
                time: TimeInfo::default(),
                instance_id: 1,
                owner: None,
                behavior_source: None,
                entity_limit: 100,
                cancellation: None,
                deadline: None,
                navigation: Some(host.clone()),
            };
            call_on_start(&engine, &script, &mut ctx)
        };
        result.errors
    }

    #[test]
    fn nav_arguments_are_finite_and_bounded() {
        let host = std::sync::Arc::new(FakeNavigation::default());
        assert!(
            run_script("fn on_start() { nav_path(0.0, 0.0, 1e40, 0.0); }", &host)
                .iter()
                .any(|error| error.contains("finite"))
        );
        assert!(run_script("fn on_start() { nav_bake(0.0, 16.0); }", &host)
            .iter()
            .any(|error| error.contains("nav cell size")));
        assert!(
            run_script("fn on_start() { nav_nearest(0.0, 0.0, -1.0); }", &host)
                .iter()
                .any(|error| error.contains("max distance"))
        );
        assert!(
            run_script("fn on_start() { traffic_spawn(0, 0.0, 1.0); }", &host)
                .iter()
                .any(|error| error.contains("traffic lane"))
        );
        assert!(
            run_script("fn on_start() { traffic_spawn(1, 0.0, 120.0); }", &host)
                .iter()
                .any(|error| error.contains("traffic speed"))
        );
        assert!(
            run_script("fn on_start() { traffic_request_crossing(-2); }", &host)
                .iter()
                .any(|error| error.contains("traffic crossing"))
        );
        assert_eq!(host.paths.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert_eq!(host.bakes.load(std::sync::atomic::Ordering::Relaxed), 0);
    }

    #[test]
    fn traffic_authoring_arguments_are_validated_before_the_host() {
        let host = std::sync::Arc::new(FakeNavigation::default());
        let cases = [
            ("traffic_lane_create([[0, 0]], 3.5, 12.0);", "2..="),
            (
                "traffic_lane_create([[0, 0], [1, 0]], 0.0, 12.0);",
                "lane width",
            ),
            (
                "traffic_lane_create([[0, 0], [1, 0]], 3.5, 0.0);",
                "lane speed",
            ),
            (
                "traffic_lane_update(0, [[0, 0], [1, 0]], 3.5, 12.0);",
                "traffic lane",
            ),
            ("traffic_lane_connect(1, 2, -1.0);", "stop line"),
            (
                "traffic_signal_create([1], 0.0, 2.0, 1.0, 0.0, 0);",
                "green duration",
            ),
            (
                "traffic_signal_create([1], 8.0, 2.0, 1.0, 6.0, 0);",
                "crossing id",
            ),
            ("traffic_signal_set_phase(1, -1);", "phase"),
            ("traffic_signal_set_duration(1, 0, 0.0);", "phase duration"),
            (
                "traffic_crossing_create(1.0, 2.0, 0.0, 6.0, 0);",
                "crossing width",
            ),
        ];
        for (call, expected) in cases {
            let source = format!("fn on_start() {{ {call} }}");
            let errors = run_script(&source, &host);
            assert!(
                errors.iter().any(|error| error.contains(expected)),
                "{call} -> {errors:?}"
            );
        }
    }

    #[test]
    fn valid_calls_return_compact_values() {
        let host = std::sync::Arc::new(FakeNavigation::default());
        let errors = run_script(
            r#"
            fn on_start() {
                let path = nav_path(0.0, 0.0, 4.0, 4.0);
                if path.status != "complete" { throw "status"; }
                if path.points.len() != 2 { throw "points"; }
                let near = nav_nearest(1.0, 2.0);
                if near.tile_x != 0 { throw "tile"; }
                let sample = nav_sample(1.0, 2.0);
                if !sample.walkable { throw "walkable"; }
                let agent = crowd_spawn(1.0, 1.0);
                if agent != 11 { throw "crowd"; }
                if !crowd_set_target(agent, 2.0, 2.0) { throw "target"; }
                let car = traffic_spawn(2, 3.0, 4.0);
                if car != 102 { throw "traffic"; }
                if !traffic_request_crossing(1) { throw "crossing"; }
                let lane = traffic_lane_create([[0, 0], [10, 0]], 3.5, 12.0);
                if lane != 7 { throw "lane create"; }
                if !traffic_lane_update(lane, [[0, 0], [12, 0]], 4.0, 14.0) { throw "lane update"; }
                if !traffic_lane_set_width(lane, 4.5) { throw "lane width"; }
                if !traffic_lane_connect(lane, lane, 2.0) { throw "lane connect"; }
                let signal = traffic_signal_create([lane], 8.0, 2.0, 1.0, 6.0, 3);
                if signal != 8 { throw "signal"; }
                if !traffic_signal_set_phase(signal, 1) { throw "phase"; }
                if !traffic_signal_set_duration(signal, 1, 3.0) { throw "duration"; }
                let crossing = traffic_crossing_create(4.0, 2.0, 4.0, 6.0, signal);
                if crossing != 9 { throw "crossing create"; }
                if !traffic_crossing_set_signal(crossing, signal) { throw "crossing signal"; }
            }
            "#,
            &host,
        );
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(host.paths.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(*host.last_start.lock().unwrap(), Vec3::ZERO);
    }

    #[test]
    fn bound_crowd_calls_spawn_bind_and_roll_back() {
        let host = std::sync::Arc::new(FakeNavigation::default());
        let errors = run_script(
            r#"
            fn on_start() {
                let guard = spawn_entity("Guard", "cube");
                let agent = crowd_spawn_bound(0.0, 0.0, 4.0, 0.0, guard);
                if agent != 11 { throw "spawn bound"; }
                let pos = crowd_get_position(agent);
                if pos[0] != 1.0 || pos[2] != 1.0 { throw "position"; }
                if crowd_get_state(agent) != "walking" { throw "state"; }
                if crowd_get_state(99) != "" { throw "missing state"; }
                if !crowd_set_speed(agent, 2.0) { throw "speed"; }
                if !crowd_bind_to_entity(agent, guard) { throw "rebind"; }
            }
            "#,
            &host,
        );
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(host.bindings.lock().unwrap().len(), 1);
        let host = std::sync::Arc::new(FakeNavigation::default());
        // A second spawn_bound on the same entity must fail at bind time and
        // roll its fresh agent back instead of leaking it.
        let errors = run_script(
            r#"
            fn on_start() {
                let guard = spawn_entity("Guard", "cube");
                crowd_spawn_bound(0.0, 0.0, 4.0, 0.0, guard);
                crowd_spawn_bound(1.0, 0.0, 4.0, 0.0, guard);
            }
            "#,
            &host,
        );
        assert!(
            errors.iter().any(|error| error.contains("already bound")),
            "{errors:?}"
        );
        assert_eq!(host.removals.load(std::sync::atomic::Ordering::Relaxed), 1);
        let bindings = host.bindings.lock().unwrap();
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].0, 11);
    }
}
