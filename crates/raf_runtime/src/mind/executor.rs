//! Generic data-driven action selection and step execution.

use glam::Vec3;
use raf_core::mind::{
    MindAction, MindEvent, MindStepKind, MAX_MIND_EMOTION_WEIGHT, MAX_MIND_WANDER_RADIUS,
};
use raf_core::scene::{SceneGraph, SceneNode, SceneNodeId, VariableValue};
use uuid::Uuid;

use super::agent::{ActiveAction, MindAgent};

const INTERRUPT_UTILITY_MARGIN: f32 = 1.0e-4;
const YAW_TOLERANCE_DEGREES: f32 = 1.0;
const PITCH_TOLERANCE_DEGREES: f32 = 1.0;
const MAX_STEP_ITERATIONS_PER_TICK: usize = 256;

struct StepOutcome {
    completed: bool,
    consumed_dt: f32,
    stop_action: bool,
}

fn finished() -> StepOutcome {
    StepOutcome {
        completed: true,
        consumed_dt: 0.0,
        stop_action: false,
    }
}

fn cancelled() -> StepOutcome {
    StepOutcome {
        completed: false,
        consumed_dt: 0.0,
        stop_action: true,
    }
}

fn running(consumed_dt: f32) -> StepOutcome {
    StepOutcome {
        completed: false,
        consumed_dt,
        stop_action: false,
    }
}

/// Force an action on an active agent, bypassing utility, cooldown, and the
/// normal interruption gate until the forced action completes.
pub(crate) fn force_action(agent: &mut MindAgent, action_name: &str) -> Result<(), String> {
    if agent.profile.is_none() {
        return Err("Mind agent is inert because its profile did not load.".to_string());
    }
    let Some(index) = agent
        .actions
        .iter()
        .position(|action| action.name == action_name)
    else {
        return Err(format!("Mind action '{action_name}' is not available."));
    };
    if agent.active.is_some() {
        end_active_action(agent);
    }
    start_action(agent, index, true);
    Ok(())
}

pub(crate) fn action_utility(action: &MindAction, agent: &MindAgent) -> f32 {
    let mut utility = if action.base_utility.is_finite() {
        action.base_utility
    } else {
        0.0
    };
    for (channel, weight) in &action.weights {
        if !weight.is_finite() {
            continue;
        }
        let Some(state) = agent.emotions.get(channel) else {
            continue;
        };
        let value = state.value;
        if !value.is_finite() {
            continue;
        }
        let salience = agent
            .profile
            .as_deref()
            .and_then(|profile| profile.channel(channel))
            .map(|profile_channel| profile_channel.weight)
            .filter(|weight| weight.is_finite())
            .map(|weight| weight.clamp(0.0, MAX_MIND_EMOTION_WEIGHT))
            .unwrap_or(1.0);
        utility += weight * (value * salience);
    }
    if utility.is_finite() {
        utility
    } else {
        0.0
    }
}

fn best_eligible_action(
    agent: &MindAgent,
    exclude_index: Option<usize>,
    exclude_name: Option<&str>,
) -> Option<(usize, f32)> {
    let mut best: Option<(usize, f32)> = None;
    for (index, action) in agent.actions.iter().enumerate() {
        if Some(index) == exclude_index {
            continue;
        }
        if let Some(name) = exclude_name {
            if action.name == name {
                continue;
            }
        }
        if agent.cooldowns.get(&action.name).copied().unwrap_or(0.0) > 0.0 {
            continue;
        }
        let utility = action_utility(action, agent);
        if !utility.is_finite() || utility < action.min_utility {
            continue;
        }
        if best
            .map(|(_, best_utility)| utility > best_utility + 1.0e-6)
            .unwrap_or(true)
        {
            best = Some((index, utility));
        }
    }
    best
}

fn apply_cooldown_for_index(agent: &mut MindAgent, index: usize) {
    if let Some(action) = agent.actions.get(index) {
        let seconds = if action.cooldown_seconds.is_finite() {
            action.cooldown_seconds.max(0.0)
        } else {
            0.0
        };
        if seconds > 0.0 {
            agent.cooldowns.insert(action.name.clone(), seconds);
        }
    }
}

fn end_active_action(agent: &mut MindAgent) {
    if let Some(active) = agent.active.take() {
        apply_cooldown_for_index(agent, active.index);
    }
}

fn start_action(agent: &mut MindAgent, index: usize, forced: bool) {
    if let Some(action) = agent.actions.get(index) {
        agent.cooldowns.remove(&action.name);
    }
    agent.active = Some(ActiveAction {
        index,
        step_index: 0,
        step_elapsed: 0.0,
        step_target: None,
        forced,
    });
}

fn refresh_active_index(agent: &mut MindAgent) {
    let invalid = agent
        .active
        .as_ref()
        .is_some_and(|active| active.index >= agent.actions.len());
    if invalid {
        agent.active = None;
    }
}

pub(crate) fn tick_actions(
    agent: &mut MindAgent,
    dt: f32,
    scene: &mut SceneGraph,
    events: &mut Vec<MindEvent>,
) {
    if agent.profile.is_none() {
        return;
    }
    refresh_active_index(agent);
    if let Some(active) = agent.active.clone() {
        let current = agent.actions.get(active.index).map(|action| {
            (
                action.interruptible,
                action_utility(action, agent),
                action.name.clone(),
            )
        });
        match current {
            Some((interruptible, current_utility, current_name)) => {
                if !active.forced && interruptible {
                    if let Some((best_index, best_utility)) =
                        best_eligible_action(agent, Some(active.index), Some(&current_name))
                    {
                        if best_utility > current_utility + INTERRUPT_UTILITY_MARGIN {
                            end_active_action(agent);
                            start_action(agent, best_index, false);
                        }
                    }
                }
            }
            None => end_active_action(agent),
        }
    } else if let Some((best_index, _)) = best_eligible_action(agent, None, None) {
        start_action(agent, best_index, false);
    }
    execute_active_action(agent, dt, scene, events);
}

fn execute_active_action(
    agent: &mut MindAgent,
    dt: f32,
    scene: &mut SceneGraph,
    events: &mut Vec<MindEvent>,
) {
    let dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
    let Some(mut active) = agent.active.take() else {
        return;
    };
    let mut remaining_dt = dt;
    let mut executed_steps = 0usize;
    loop {
        if active.index >= agent.actions.len() {
            agent.active = None;
            return;
        }
        let step_count = agent.actions[active.index].steps.len();
        if active.step_index >= step_count {
            apply_cooldown_for_index(agent, active.index);
            agent.active = None;
            return;
        }
        executed_steps += 1;
        if executed_steps > MAX_STEP_ITERATIONS_PER_TICK {
            agent.active = Some(active);
            return;
        }
        let step_kind = agent.actions[active.index].steps[active.step_index]
            .kind
            .clone();
        let outcome = execute_step(agent, &mut active, &step_kind, remaining_dt, scene, events);
        let consumed = if outcome.consumed_dt.is_finite() {
            outcome.consumed_dt.clamp(0.0, remaining_dt)
        } else {
            0.0
        };
        if outcome.stop_action {
            apply_cooldown_for_index(agent, active.index);
            agent.active = None;
            return;
        }
        if outcome.completed {
            active.step_index += 1;
            active.step_elapsed = 0.0;
            active.step_target = None;
            remaining_dt = (remaining_dt - consumed).max(0.0);
            if active.step_index >= step_count {
                apply_cooldown_for_index(agent, active.index);
                agent.active = None;
                return;
            }
            continue;
        }
        agent.active = Some(active);
        return;
    }
}

fn execute_step(
    agent: &mut MindAgent,
    active: &mut ActiveAction,
    step: &MindStepKind,
    dt: f32,
    scene: &mut SceneGraph,
    events: &mut Vec<MindEvent>,
) -> StepOutcome {
    let Some(profile) = agent.profile.clone() else {
        return StepOutcome {
            completed: false,
            consumed_dt: 0.0,
            stop_action: true,
        };
    };
    let Some((node_position, node_rotation)) = read_node_pose(scene, agent.node) else {
        return StepOutcome {
            completed: false,
            consumed_dt: 0.0,
            stop_action: true,
        };
    };
    let move_speed = if profile.move_speed.is_finite() {
        profile.move_speed.max(0.0)
    } else {
        0.0
    };
    let turn_speed = if profile.turn_speed_degrees.is_finite() {
        profile.turn_speed_degrees.max(0.0)
    } else {
        0.0
    };

    match step {
        MindStepKind::Wait { seconds } => {
            let seconds = if seconds.is_finite() {
                seconds.max(0.0)
            } else {
                0.0
            };
            let remaining = (seconds - active.step_elapsed).max(0.0);
            if remaining <= 0.0 {
                active.step_elapsed = seconds;
                finished()
            } else if dt >= remaining {
                active.step_elapsed = seconds;
                StepOutcome {
                    completed: true,
                    consumed_dt: remaining,
                    stop_action: false,
                }
            } else {
                active.step_elapsed += dt;
                running(dt)
            }
        }
        MindStepKind::MoveToFocus {
            speed_scale,
            arrival_distance,
            timeout_seconds,
        } => {
            let target = focus_position(agent, scene);
            if target.is_none() {
                agent.focus = None;
                return cancelled();
            }
            move_step(
                active,
                scene,
                agent.node,
                node_position,
                node_rotation,
                target,
                *speed_scale,
                *arrival_distance,
                *timeout_seconds,
                dt,
                move_speed,
                turn_speed,
            )
        }
        MindStepKind::MoveToPoint {
            position,
            speed_scale,
            arrival_distance,
            timeout_seconds,
        } => {
            let target = if position.iter().all(|value| value.is_finite()) {
                Some(Vec3::new(position[0], position[1], position[2]))
            } else {
                None
            };
            move_step(
                active,
                scene,
                agent.node,
                node_position,
                node_rotation,
                target,
                *speed_scale,
                *arrival_distance,
                *timeout_seconds,
                dt,
                move_speed,
                turn_speed,
            )
        }
        MindStepKind::FaceFocus => {
            let target = focus_position(agent, scene);
            if target.is_none() {
                agent.focus = None;
                return cancelled();
            }
            face_step(
                active,
                scene,
                agent.node,
                node_position,
                node_rotation,
                target,
                dt,
                turn_speed,
            )
        }
        MindStepKind::FacePoint { position } => {
            let target = if position.iter().all(|value| value.is_finite()) {
                Some(Vec3::new(position[0], position[1], position[2]))
            } else {
                None
            };
            face_step(
                active,
                scene,
                agent.node,
                node_position,
                node_rotation,
                target,
                dt,
                turn_speed,
            )
        }
        MindStepKind::InteractTarget => {
            let focus_node = agent.focus.as_ref().and_then(|focus| {
                scene.get(focus.node).and_then(|node| {
                    if node.uuid == focus.entity && !node.name.is_empty() {
                        Some(focus.node)
                    } else {
                        None
                    }
                })
            });
            let Some(focus_node) = focus_node else {
                agent.focus = None;
                return cancelled();
            };
            let action_name = agent
                .actions
                .get(active.index)
                .map(|action| action.name.clone())
                .unwrap_or_default();
            let actor = agent.entity;
            if let Some(node) = scene.get_mut(focus_node) {
                apply_interaction(node, actor, &action_name);
            }
            finished()
        }
        MindStepKind::LookAtFocus => {
            let target = focus_position(agent, scene);
            if target.is_none() {
                agent.focus = None;
                return cancelled();
            }
            look_at_focus_step(
                active,
                scene,
                agent.node,
                node_position,
                node_rotation,
                target,
                dt,
                turn_speed,
            )
        }
        MindStepKind::EmitEvent { name, payload } => {
            events.push(MindEvent::new(name.clone(), payload.clone()));
            finished()
        }
        MindStepKind::FollowFocus {
            speed_scale,
            follow_distance,
            timeout_seconds,
        } => {
            let target = focus_position(agent, scene);
            if target.is_none() {
                agent.focus = None;
                return cancelled();
            }
            follow_step(
                active,
                scene,
                agent.node,
                node_position,
                node_rotation,
                target,
                *speed_scale,
                *follow_distance,
                *timeout_seconds,
                dt,
                move_speed,
                turn_speed,
            )
        }
        MindStepKind::Wander {
            radius,
            speed_scale,
            arrival_distance,
            timeout_seconds,
        } => {
            let target = wander_target(agent, active, node_position, *radius, *arrival_distance);
            move_step(
                active,
                scene,
                agent.node,
                node_position,
                node_rotation,
                Some(target),
                *speed_scale,
                *arrival_distance,
                *timeout_seconds,
                dt,
                move_speed,
                turn_speed,
            )
        }
        MindStepKind::InvestigateStimulus {
            speed_scale,
            arrival_distance,
            timeout_seconds,
            fallback_radius,
        } => {
            let target = investigate_target(
                agent,
                active,
                node_position,
                *fallback_radius,
                *arrival_distance,
            );
            move_step(
                active,
                scene,
                agent.node,
                node_position,
                node_rotation,
                Some(target),
                *speed_scale,
                *arrival_distance,
                *timeout_seconds,
                dt,
                move_speed,
                turn_speed,
            )
        }
        MindStepKind::FleeStimulus {
            distance,
            speed_scale,
            arrival_distance,
            timeout_seconds,
            fallback_radius,
        } => {
            let target = flee_target(
                agent,
                active,
                node_position,
                *distance,
                *fallback_radius,
                *arrival_distance,
            );
            move_step(
                active,
                scene,
                agent.node,
                node_position,
                node_rotation,
                Some(target),
                *speed_scale,
                *arrival_distance,
                *timeout_seconds,
                dt,
                move_speed,
                turn_speed,
            )
        }
        MindStepKind::Stop => StepOutcome {
            completed: true,
            consumed_dt: 0.0,
            stop_action: true,
        },
    }
}

fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn mix_u64(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e3779b97f4a7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
    value ^ (value >> 31)
}

fn wander_seed(entity: Uuid, action_name: &str, step_index: usize, sequence: u64) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    hash = fnv1a(hash, entity.as_bytes());
    hash = fnv1a(hash, action_name.as_bytes());
    hash = fnv1a(hash, &(step_index as u64).to_le_bytes());
    hash = fnv1a(hash, &sequence.to_le_bytes());
    hash
}

fn seeded_wander_parameters(agent: &mut MindAgent, active: &ActiveAction) -> (f32, f32) {
    agent.wander_sequence = agent.wander_sequence.wrapping_add(1);
    let sequence = agent.wander_sequence;
    let action_name = agent
        .actions
        .get(active.index)
        .map(|action| action.name.as_str())
        .unwrap_or("");
    let seed = wander_seed(agent.entity, action_name, active.step_index, sequence);
    let angle_bits = mix_u64(seed ^ 0x9e3779b97f4a7c15);
    let distance_bits = mix_u64(seed ^ 0xd1b54a32d192ed03);
    const DIRECTION_COUNT: u64 = 64;
    let angle =
        (angle_bits % DIRECTION_COUNT) as f32 / DIRECTION_COUNT as f32 * std::f32::consts::TAU;
    let fraction = 0.35 + 0.65 * ((distance_bits % 1024) as f32 / 1023.0);
    (angle, fraction)
}

fn deterministic_offset_target(
    agent: &mut MindAgent,
    active: &mut ActiveAction,
    origin: Vec3,
    radius: f32,
    arrival_distance: f32,
) -> Vec3 {
    let radius = if radius.is_finite() {
        radius.clamp(0.0, MAX_MIND_WANDER_RADIUS)
    } else {
        0.0
    };
    let arrival = if arrival_distance.is_finite() {
        arrival_distance.max(0.0)
    } else {
        0.0
    };
    if !origin.is_finite() || radius <= 0.0 {
        return origin;
    }
    let (angle, fraction) = seeded_wander_parameters(agent, active);
    let distance = (radius * fraction).max(arrival.min(radius));
    let candidate = Vec3::new(
        origin.x + angle.cos() * distance,
        origin.y,
        origin.z + angle.sin() * distance,
    );
    if candidate.is_finite() {
        candidate
    } else {
        origin
    }
}

fn wander_target(
    agent: &mut MindAgent,
    active: &mut ActiveAction,
    origin: Vec3,
    radius: f32,
    arrival_distance: f32,
) -> Vec3 {
    if let Some(existing) = active.step_target {
        let existing = Vec3::from_array(existing);
        if existing.is_finite() {
            return existing;
        }
    }
    let target = deterministic_offset_target(agent, active, origin, radius, arrival_distance);
    active.step_target = Some([target.x, target.y, target.z]);
    target
}

fn investigate_target(
    agent: &mut MindAgent,
    active: &mut ActiveAction,
    origin: Vec3,
    fallback_radius: f32,
    arrival_distance: f32,
) -> Vec3 {
    if let Some(position) = agent.last_noise {
        let target = Vec3::from_array(position);
        if target.is_finite() {
            return target;
        }
    }
    if let Some(existing) = active.step_target {
        let existing = Vec3::from_array(existing);
        if existing.is_finite() {
            return existing;
        }
    }
    let target =
        deterministic_offset_target(agent, active, origin, fallback_radius, arrival_distance);
    active.step_target = Some([target.x, target.y, target.z]);
    target
}

fn flee_target(
    agent: &mut MindAgent,
    active: &mut ActiveAction,
    origin: Vec3,
    distance: f32,
    fallback_radius: f32,
    arrival_distance: f32,
) -> Vec3 {
    if let Some(existing) = active.step_target {
        let existing = Vec3::from_array(existing);
        if existing.is_finite() {
            return existing;
        }
    }
    let max_distance = if distance.is_finite() {
        distance.clamp(0.0, MAX_MIND_WANDER_RADIUS)
    } else {
        0.0
    };
    let threat = agent.last_threat.and_then(|position| {
        let threat = Vec3::from_array(position);
        threat.is_finite().then_some(threat)
    });
    let target = if max_distance <= 0.0 || !origin.is_finite() {
        origin
    } else if let Some(threat) = threat {
        let delta = Vec3::new(origin.x - threat.x, 0.0, origin.z - threat.z);
        let length = delta.length();
        let direction = if length.is_finite() && length > 1.0e-4 {
            delta / length
        } else {
            let (angle, _) = seeded_wander_parameters(agent, active);
            Vec3::new(angle.cos(), 0.0, angle.sin())
        };
        Vec3::new(
            origin.x + direction.x * max_distance,
            origin.y,
            origin.z + direction.z * max_distance,
        )
    } else {
        deterministic_offset_target(agent, active, origin, fallback_radius, arrival_distance)
    };
    active.step_target = Some([target.x, target.y, target.z]);
    target
}

fn focus_position(agent: &MindAgent, scene: &SceneGraph) -> Option<Vec3> {
    let focus = agent.focus.as_ref()?;
    let node = scene.get(focus.node)?;
    if node.uuid != focus.entity || node.name.is_empty() {
        return None;
    }
    Some(node.position)
}

fn read_node_pose(scene: &SceneGraph, node_id: SceneNodeId) -> Option<(Vec3, Vec3)> {
    scene
        .get(node_id)
        .map(|node| (node.position, node.rotation))
}

fn write_node_transform(
    scene: &mut SceneGraph,
    node_id: SceneNodeId,
    position: Option<Vec3>,
    rotation: Option<Vec3>,
) {
    if let Some(node) = scene.get_mut(node_id) {
        if let Some(position) = position {
            if position.is_finite() {
                node.position = position;
            }
        }
        if let Some(rotation) = rotation {
            if rotation.is_finite() {
                node.rotation = rotation;
            }
        }
    }
}

fn apply_interaction(node: &mut SceneNode, actor: Uuid, action_name: &str) {
    if matches!(
        node.get_variable("interactable"),
        Some(VariableValue::Bool(false))
    ) {
        return;
    }
    let toggle = node.get_variable("toggle").cloned();
    if let Some(value) = toggle {
        let next = match value {
            VariableValue::Bool(value) => Some(VariableValue::Bool(!value)),
            VariableValue::Number(value) => {
                Some(VariableValue::Number(if value == 0.0 { 1.0 } else { 0.0 }))
            }
            _ => None,
        };
        if let Some(next) = next {
            node.set_variable("toggle", next);
        }
    }
    let activated = node.get_variable("activated").cloned();
    if let Some(value) = activated {
        let next = match value {
            VariableValue::Bool(value) => Some(VariableValue::Bool(!value)),
            VariableValue::Number(value) => {
                Some(VariableValue::Number(if value == 0.0 { 1.0 } else { 0.0 }))
            }
            _ => None,
        };
        if let Some(next) = next {
            node.set_variable("activated", next);
        }
    }
    if let Some(VariableValue::Number(value)) = node.get_variable("interaction_count").cloned() {
        node.set_variable("interaction_count", VariableValue::Number(value + 1.0));
    }
    if let Some(VariableValue::Text(_)) = node.get_variable("last_action").cloned() {
        node.set_variable("last_action", VariableValue::Text(action_name.to_string()));
    }
    if let Some(VariableValue::Entity(_)) = node.get_variable("last_actor").cloned() {
        node.set_variable("last_actor", VariableValue::Entity(Some(actor)));
    }
}

fn move_step(
    active: &mut ActiveAction,
    scene: &mut SceneGraph,
    node_id: SceneNodeId,
    from: Vec3,
    rotation: Vec3,
    target: Option<Vec3>,
    speed_scale: f32,
    arrival_distance: f32,
    timeout_seconds: f32,
    dt: f32,
    move_speed: f32,
    turn_speed: f32,
) -> StepOutcome {
    let Some(target) = target else {
        return finished();
    };
    if !target.is_finite() {
        return finished();
    }
    let scale = if speed_scale.is_finite() {
        speed_scale.max(0.0)
    } else {
        0.0
    };
    let arrival = if arrival_distance.is_finite() {
        arrival_distance.max(0.0)
    } else {
        0.0
    };
    let timeout = if timeout_seconds.is_finite() {
        timeout_seconds.max(0.0)
    } else {
        0.0
    };
    let speed = move_speed * scale;
    if !speed.is_finite() {
        return finished();
    }
    let delta = target - from;
    let distance = delta.length();
    if !distance.is_finite() {
        return finished();
    }
    if distance <= arrival {
        return finished();
    }

    let mut effective_dt = dt;
    let mut completed = false;
    if timeout > 0.0 {
        let remaining_timeout = (timeout - active.step_elapsed).max(0.0);
        if dt >= remaining_timeout {
            effective_dt = remaining_timeout;
            completed = true;
        }
    }
    if speed <= 0.0 {
        if timeout > 0.0 {
            active.step_elapsed += effective_dt;
            if active.step_elapsed >= timeout - 1.0e-5 {
                active.step_elapsed = timeout;
                return StepOutcome {
                    completed: true,
                    consumed_dt: effective_dt,
                    stop_action: false,
                };
            }
            return running(effective_dt);
        }
        return finished();
    }

    let needed = (distance - arrival).max(0.0);
    let mut consumed = effective_dt;
    let mut new_position = from;
    if effective_dt > 0.0 {
        let max_move = speed * effective_dt;
        let moved = max_move.min(needed);
        if distance > 1.0e-6 {
            new_position = from + delta / distance * moved;
        } else {
            new_position = target;
        }
        if moved >= needed - 1.0e-5 {
            let time_needed = needed / speed;
            consumed = time_needed.min(effective_dt);
            completed = true;
        }
    }
    let mut new_rotation = rotation;
    if turn_speed > 0.0 {
        if let Some(desired_yaw) = desired_yaw_degrees(from, target) {
            let new_yaw = turn_yaw_partial(rotation.y, desired_yaw, turn_speed * consumed);
            new_rotation.y = new_yaw;
        }
    }
    active.step_elapsed += consumed;
    if timeout > 0.0 && active.step_elapsed >= timeout - 1.0e-5 {
        active.step_elapsed = timeout;
        completed = true;
    }
    write_node_transform(scene, node_id, Some(new_position), Some(new_rotation));
    StepOutcome {
        completed,
        consumed_dt: consumed,
        stop_action: false,
    }
}

fn face_step(
    active: &mut ActiveAction,
    scene: &mut SceneGraph,
    node_id: SceneNodeId,
    from: Vec3,
    rotation: Vec3,
    target: Option<Vec3>,
    dt: f32,
    turn_speed: f32,
) -> StepOutcome {
    let Some(target) = target else {
        return finished();
    };
    let Some(desired_yaw) = desired_yaw_degrees(from, target) else {
        return finished();
    };
    if turn_speed <= 0.0 {
        return finished();
    }
    let delta = wrap_degrees(desired_yaw - rotation.y);
    if delta.abs() <= YAW_TOLERANCE_DEGREES {
        let new_rotation = Vec3::new(rotation.x, normalize_degrees(desired_yaw), rotation.z);
        write_node_transform(scene, node_id, None, Some(new_rotation));
        return finished();
    }
    let needed_degrees = (delta.abs() - YAW_TOLERANCE_DEGREES).max(0.0);
    let time_needed = needed_degrees / turn_speed;
    if dt >= time_needed {
        let new_rotation = Vec3::new(rotation.x, normalize_degrees(desired_yaw), rotation.z);
        write_node_transform(scene, node_id, None, Some(new_rotation));
        active.step_elapsed += time_needed;
        StepOutcome {
            completed: true,
            consumed_dt: time_needed,
            stop_action: false,
        }
    } else {
        let new_yaw = turn_yaw_partial(rotation.y, desired_yaw, turn_speed * dt);
        let new_rotation = Vec3::new(rotation.x, new_yaw, rotation.z);
        write_node_transform(scene, node_id, None, Some(new_rotation));
        active.step_elapsed += dt;
        running(dt)
    }
}

fn look_at_focus_step(
    active: &mut ActiveAction,
    scene: &mut SceneGraph,
    node_id: SceneNodeId,
    from: Vec3,
    rotation: Vec3,
    target: Option<Vec3>,
    dt: f32,
    turn_speed: f32,
) -> StepOutcome {
    let Some(target) = target else {
        return finished();
    };
    let delta = target - from;
    let distance = delta.length();
    if !distance.is_finite() || distance <= 1.0e-6 || turn_speed <= 0.0 {
        return finished();
    }
    let horizontal = (delta.x * delta.x + delta.z * delta.z).sqrt();
    let desired_pitch = delta.y.atan2(horizontal).to_degrees();
    let desired_yaw = if horizontal > 1.0e-6 {
        (-delta.x).atan2(-delta.z).to_degrees()
    } else {
        rotation.y
    };
    let yaw_delta = wrap_degrees(desired_yaw - rotation.y);
    let pitch_delta = desired_pitch - rotation.x;
    let yaw_needed = (yaw_delta.abs() - YAW_TOLERANCE_DEGREES).max(0.0);
    let pitch_needed = (pitch_delta.abs() - PITCH_TOLERANCE_DEGREES).max(0.0);
    if yaw_needed <= 1.0e-5 && pitch_needed <= 1.0e-5 {
        let new_rotation = Vec3::new(
            desired_pitch.clamp(-90.0, 90.0),
            normalize_degrees(desired_yaw),
            rotation.z,
        );
        write_node_transform(scene, node_id, None, Some(new_rotation));
        return finished();
    }
    let time_needed = yaw_needed.max(pitch_needed) / turn_speed;
    if dt >= time_needed {
        let new_rotation = Vec3::new(
            desired_pitch.clamp(-90.0, 90.0),
            normalize_degrees(desired_yaw),
            rotation.z,
        );
        write_node_transform(scene, node_id, None, Some(new_rotation));
        active.step_elapsed += time_needed;
        StepOutcome {
            completed: true,
            consumed_dt: time_needed,
            stop_action: false,
        }
    } else {
        let max_turn = turn_speed * dt;
        let yaw_step = yaw_delta.signum() * max_turn.min(yaw_needed);
        let pitch_step = pitch_delta.signum() * max_turn.min(pitch_needed);
        let new_rotation = Vec3::new(
            (rotation.x + pitch_step).clamp(-90.0, 90.0),
            normalize_degrees(rotation.y + yaw_step),
            rotation.z,
        );
        write_node_transform(scene, node_id, None, Some(new_rotation));
        active.step_elapsed += dt;
        running(dt)
    }
}

fn follow_step(
    active: &mut ActiveAction,
    scene: &mut SceneGraph,
    node_id: SceneNodeId,
    from: Vec3,
    rotation: Vec3,
    target: Option<Vec3>,
    speed_scale: f32,
    follow_distance: f32,
    timeout_seconds: f32,
    dt: f32,
    move_speed: f32,
    turn_speed: f32,
) -> StepOutcome {
    let Some(target) = target else {
        return finished();
    };
    let timeout = if timeout_seconds.is_finite() {
        timeout_seconds.max(0.0)
    } else {
        0.0
    };
    let mut effective_dt = dt;
    let mut completed = false;
    if timeout > 0.0 {
        let remaining_timeout = (timeout - active.step_elapsed).max(0.0);
        if dt >= remaining_timeout {
            effective_dt = remaining_timeout;
            completed = true;
        }
    }
    let scale = if speed_scale.is_finite() {
        speed_scale.max(0.0)
    } else {
        0.0
    };
    let keep_distance = if follow_distance.is_finite() {
        follow_distance.max(0.0)
    } else {
        0.0
    };
    let speed = move_speed * scale;
    let delta = target - from;
    let distance = delta.length();
    if distance.is_finite() && speed > 0.0 && effective_dt > 0.0 {
        let needed = (distance - keep_distance).max(0.0);
        let moved = (speed * effective_dt).min(needed);
        if moved > 0.0 && distance > 1.0e-6 {
            let new_position = from + delta / distance * moved;
            write_node_transform(scene, node_id, Some(new_position), None);
        }
    }
    if turn_speed > 0.0 && effective_dt > 0.0 {
        if let Some(desired_yaw) = desired_yaw_degrees(from, target) {
            let new_rotation = Vec3::new(
                rotation.x,
                turn_yaw_partial(rotation.y, desired_yaw, turn_speed * effective_dt),
                rotation.z,
            );
            write_node_transform(scene, node_id, None, Some(new_rotation));
        }
    }
    active.step_elapsed += effective_dt;
    if timeout > 0.0 && active.step_elapsed >= timeout - 1.0e-5 {
        active.step_elapsed = timeout;
        completed = true;
    }
    StepOutcome {
        completed,
        consumed_dt: effective_dt,
        stop_action: false,
    }
}

fn desired_yaw_degrees(from: Vec3, to: Vec3) -> Option<f32> {
    let dx = to.x - from.x;
    let dz = to.z - from.z;
    if !dx.is_finite() || !dz.is_finite() || dx * dx + dz * dz <= 1.0e-8 {
        return None;
    }
    Some((-dx).atan2(-dz).to_degrees())
}

fn normalize_degrees(degrees: f32) -> f32 {
    if !degrees.is_finite() {
        return 0.0;
    }
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

fn wrap_degrees(degrees: f32) -> f32 {
    normalize_degrees(degrees)
}

fn turn_yaw_partial(current: f32, target: f32, max_turn: f32) -> f32 {
    if !max_turn.is_finite() || max_turn <= 0.0 {
        return normalize_degrees(current);
    }
    let delta = wrap_degrees(target - current);
    if delta.abs() <= max_turn {
        normalize_degrees(target)
    } else {
        normalize_degrees(current + delta.signum() * max_turn)
    }
}
