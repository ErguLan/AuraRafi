//! Deterministic crowd simulation with ORCA local avoidance.
//!
//! Agent order, neighbour order and LP constraint order are all explicit, so
//! two runs with identical inputs produce identical positions and velocities.
//! Navigation path following is separate from local avoidance; callers can
//! recompute paths when the navmesh revision or obstacle state changes.

use std::collections::BTreeMap;

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::config::{NavProfileId, PolyRef};
use crate::error::{NavError, NavResult};
use crate::flow::{FlowFieldId, FlowFieldSet};
use crate::math::{safe_normalize, safe_normalize3, xz};
use crate::navmesh::NavMesh;
use crate::path::{NavPath, PathOptions, PathStatus};
use crate::steering::{arrive, clamp_acceleration};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CrowdAgentId(pub u64);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrowdAgentDesc {
    pub profile: NavProfileId,
    pub position: Vec3,
    pub max_speed: f32,
    pub radius: f32,
    pub acceleration: f32,
    pub target: Option<Vec3>,
    pub neighbor_distance: f32,
    pub avoidance: bool,
    pub flow: Option<FlowFieldId>,
}

impl CrowdAgentDesc {
    pub fn humanoid(position: Vec3) -> Self {
        Self {
            profile: NavProfileId(0),
            position,
            max_speed: 3.5,
            radius: 0.4,
            acceleration: 12.0,
            target: None,
            neighbor_distance: 4.0,
            avoidance: true,
            flow: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CrowdAgentState {
    Idle,
    Moving,
    Arrived,
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrowdAgentSnapshot {
    pub id: CrowdAgentId,
    pub profile: NavProfileId,
    pub position: Vec3,
    pub velocity: Vec3,
    pub preferred_velocity: Vec3,
    pub target: Option<Vec3>,
    pub radius: f32,
    pub max_speed: f32,
    pub state: CrowdAgentState,
    pub path_polygon: Option<PolyRef>,
    pub path_status: Option<PathStatus>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CrowdStats {
    pub agents: usize,
    pub moving: usize,
    pub arrived: usize,
    pub idle: usize,
    pub average_speed: f32,
    pub maximum_speed: f32,
}

#[derive(Clone, Debug, PartialEq)]
struct Agent {
    id: CrowdAgentId,
    profile: NavProfileId,
    alive: bool,
    position: Vec3,
    velocity: Vec3,
    preferred_velocity: Vec3,
    max_speed: f32,
    radius: f32,
    acceleration: f32,
    target: Option<Vec3>,
    path_required: bool,
    neighbor_distance: f32,
    avoidance: bool,
    flow: Option<FlowFieldId>,
    path: Option<NavPath>,
    path_index: usize,
    state: CrowdAgentState,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CrowdSim {
    agents: Vec<Agent>,
    index: BTreeMap<CrowdAgentId, usize>,
    next_id: u64,
    time_horizon: f32,
    max_neighbors: usize,
    stats: CrowdStats,
}

impl Default for CrowdSim {
    fn default() -> Self {
        Self::new()
    }
}

impl CrowdSim {
    pub fn new() -> Self {
        Self {
            agents: Vec::new(),
            index: BTreeMap::new(),
            next_id: 1,
            time_horizon: 2.0,
            max_neighbors: 16,
            stats: CrowdStats::default(),
        }
    }

    pub fn with_options(time_horizon: f32, max_neighbors: usize) -> Self {
        let mut sim = Self::new();
        sim.time_horizon = time_horizon.max(0.05);
        sim.max_neighbors = max_neighbors.clamp(1, 128);
        sim
    }

    pub fn time_horizon(&self) -> f32 {
        self.time_horizon
    }

    pub fn set_time_horizon(&mut self, horizon: f32) {
        self.time_horizon = horizon.clamp(0.05, 60.0);
    }

    pub fn max_neighbors(&self) -> usize {
        self.max_neighbors
    }

    pub fn set_max_neighbors(&mut self, count: usize) {
        self.max_neighbors = count.clamp(1, 128);
    }

    pub fn len(&self) -> usize {
        self.agents.iter().filter(|agent| agent.alive).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn add_agent(&mut self, desc: CrowdAgentDesc) -> NavResult<CrowdAgentId> {
        if !desc.position.is_finite()
            || !desc.max_speed.is_finite()
            || desc.max_speed <= 0.0
            || !desc.radius.is_finite()
            || desc.radius <= 0.0
            || !desc.acceleration.is_finite()
            || desc.acceleration <= 0.0
        {
            return Err(NavError::InvalidRequest(
                "crowd agent descriptor is invalid".to_string(),
            ));
        }
        let id = CrowdAgentId(self.next_id);
        self.next_id += 1;
        let agent = Agent {
            id,
            profile: desc.profile,
            alive: true,
            position: desc.position,
            velocity: Vec3::ZERO,
            preferred_velocity: Vec3::ZERO,
            max_speed: desc.max_speed,
            radius: desc.radius,
            acceleration: desc.acceleration,
            target: desc.target,
            path_required: false,
            neighbor_distance: desc.neighbor_distance.max(desc.radius * 2.0),
            avoidance: desc.avoidance,
            flow: desc.flow,
            path: None,
            path_index: 0,
            state: CrowdAgentState::Idle,
        };
        let index = self.agents.len();
        self.agents.push(agent);
        self.index.insert(id, index);
        Ok(id)
    }

    pub fn remove_agent(&mut self, id: CrowdAgentId) -> bool {
        if let Some(index) = self.index.remove(&id) {
            if let Some(agent) = self.agents.get_mut(index) {
                agent.alive = false;
                agent.path = None;
                return true;
            }
        }
        false
    }

    pub fn set_target(&mut self, id: CrowdAgentId, target: Vec3) -> bool {
        if !target.is_finite() {
            return false;
        }
        let Some(agent) = self.agent_mut(id) else {
            return false;
        };
        agent.target = Some(target);
        agent.path = None;
        agent.path_index = 0;
        true
    }

    pub fn clear_target(&mut self, id: CrowdAgentId) -> bool {
        let Some(agent) = self.agent_mut(id) else {
            return false;
        };
        agent.target = None;
        agent.path = None;
        agent.path_index = 0;
        true
    }

    pub fn set_flow(&mut self, id: CrowdAgentId, flow: Option<FlowFieldId>) -> bool {
        let Some(agent) = self.agent_mut(id) else {
            return false;
        };
        agent.flow = flow;
        true
    }

    pub fn set_path(&mut self, id: CrowdAgentId, path: NavPath) -> bool {
        let Some(agent) = self.agent_mut(id) else {
            return false;
        };
        agent.path_index = 0;
        agent.path = Some(path);
        true
    }

    pub fn clear_path(&mut self, id: CrowdAgentId) -> bool {
        let Some(agent) = self.agent_mut(id) else {
            return false;
        };
        agent.path = None;
        agent.path_index = 0;
        true
    }

    /// Keeps an agent from falling back to direct steering when a caller has
    /// asked it to follow a navmesh path. This lets the owner mark unreachable
    /// targets as blocked instead of sending agents through geometry.
    pub fn set_path_required(&mut self, id: CrowdAgentId, required: bool) -> bool {
        let Some(agent) = self.agent_mut(id) else {
            return false;
        };
        agent.path_required = required;
        true
    }

    pub fn set_position(&mut self, id: CrowdAgentId, position: Vec3) -> bool {
        if !position.is_finite() {
            return false;
        }
        let Some(agent) = self.agent_mut(id) else {
            return false;
        };
        agent.position = position;
        agent.velocity = Vec3::ZERO;
        true
    }

    pub fn set_velocity(&mut self, id: CrowdAgentId, velocity: Vec3) -> bool {
        let Some(agent) = self.agent_mut(id) else {
            return false;
        };
        agent.velocity = Vec3::new(velocity.x, 0.0, velocity.z);
        true
    }

    /// Changes the cruise speed cap of one agent. Finite positive values
    /// only; the caller owns any gameplay-side bounds.
    pub fn set_max_speed(&mut self, id: CrowdAgentId, max_speed: f32) -> bool {
        if !max_speed.is_finite() || max_speed <= 0.0 {
            return false;
        }
        let Some(agent) = self.agent_mut(id) else {
            return false;
        };
        agent.max_speed = max_speed;
        true
    }

    fn agent_mut(&mut self, id: CrowdAgentId) -> Option<&mut Agent> {
        let index = *self.index.get(&id)?;
        self.agents.get_mut(index).filter(|agent| agent.alive)
    }

    pub fn snapshot(&self) -> Vec<CrowdAgentSnapshot> {
        self.agents
            .iter()
            .filter(|agent| agent.alive)
            .map(agent_snapshot)
            .collect()
    }

    pub fn snapshot_agent(&self, id: CrowdAgentId) -> Option<CrowdAgentSnapshot> {
        let index = *self.index.get(&id)?;
        self.agents
            .get(index)
            .filter(|agent| agent.alive)
            .map(agent_snapshot)
    }

    /// Replans every agent with a target against `nav`. Agents whose profile
    /// does not match the mesh are skipped.
    pub fn recompute_paths(&mut self, nav: &NavMesh, options: &PathOptions) -> usize {
        let mut count = 0;
        for agent in &mut self.agents {
            if !agent.alive || agent.profile != nav.profile.id {
                continue;
            }
            let Some(target) = agent.target else {
                continue;
            };
            let path = nav.find_path_with(agent.position, target, options);
            if path.status != PathStatus::Failed {
                agent.path = Some(path);
                agent.path_index = 0;
                count += 1;
            } else {
                agent.path = None;
                agent.path_index = 0;
            }
        }
        count
    }

    /// Replans only agents whose stored path came from an older navmesh
    /// revision. Call after `NavMesh::apply_obstacles`.
    pub fn refresh_stale_paths(&mut self, nav: &NavMesh, options: &PathOptions) -> usize {
        let mut count = 0;
        for agent in &mut self.agents {
            if !agent.alive || agent.profile != nav.profile.id {
                continue;
            }
            let Some(target) = agent.target else {
                continue;
            };
            let stale = agent
                .path
                .as_ref()
                .map(|path| path.revision != nav.revision)
                .unwrap_or(true);
            if !stale {
                continue;
            }
            let path = nav.find_path_with(agent.position, target, options);
            if path.status != PathStatus::Failed {
                agent.path = Some(path);
                agent.path_index = 0;
                count += 1;
            } else {
                agent.path = None;
                agent.path_index = 0;
            }
        }
        count
    }

    pub fn stats(&self) -> CrowdStats {
        self.stats.clone()
    }

    pub fn step(&mut self, dt: f32) {
        self.step_internal(dt, None);
    }

    pub fn step_with_flow(&mut self, dt: f32, flow_fields: &FlowFieldSet) {
        self.step_internal(dt, Some(flow_fields));
    }

    fn step_internal(&mut self, dt: f32, flow_fields: Option<&FlowFieldSet>) {
        let dt = dt.clamp(0.0, 0.25);
        if dt <= 1.0e-8 {
            return;
        }
        let alive_indices: Vec<usize> = self
            .agents
            .iter()
            .enumerate()
            .filter(|(_, agent)| agent.alive)
            .map(|(index, _)| index)
            .collect();
        if alive_indices.is_empty() {
            self.stats = CrowdStats::default();
            return;
        }

        // Fixed 4 m spatial hash. Neighbour lists are sorted by distance then
        // agent id, matching the documented determinism contract.
        let bucket_size = 4.0f32;
        let inv = 1.0 / bucket_size;
        let mut buckets: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
        for &index in &alive_indices {
            let position = self.agents[index].position;
            let key = (
                (position.x * inv).floor() as i32,
                (position.z * inv).floor() as i32,
            );
            buckets.entry(key).or_default().push(index);
        }

        let mut neighbours: Vec<Vec<usize>> = vec![Vec::new(); self.agents.len()];
        for &index in &alive_indices {
            let agent = &self.agents[index];
            let ring = ((agent.neighbor_distance / bucket_size).ceil() as i32).max(1);
            let key = (
                (agent.position.x * inv).floor() as i32,
                (agent.position.z * inv).floor() as i32,
            );
            let mut candidates: Vec<(f32, CrowdAgentId, usize)> = Vec::new();
            for dz in -ring..=ring {
                for dx in -ring..=ring {
                    if let Some(list) = buckets.get(&(key.0 + dx, key.1 + dz)) {
                        for &other in list {
                            if other == index {
                                continue;
                            }
                            let other_agent = &self.agents[other];
                            let distance_sq =
                                xz(agent.position - other_agent.position).length_squared();
                            let limit = agent.neighbor_distance + other_agent.radius;
                            if distance_sq <= limit * limit {
                                candidates.push((distance_sq, other_agent.id, other));
                            }
                        }
                    }
                }
            }
            candidates.sort_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then_with(|| a.1.cmp(&b.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            candidates.dedup_by_key(|candidate| candidate.2);
            candidates.truncate(self.max_neighbors);
            neighbours[index] = candidates
                .into_iter()
                .map(|candidate| candidate.2)
                .collect();
        }

        let mut preferred = vec![Vec3::ZERO; self.agents.len()];
        for &index in &alive_indices {
            advance_path_progress(&mut self.agents[index]);
            preferred[index] = preferred_velocity(&self.agents[index], flow_fields);
        }

        let mut lines: Vec<Vec<OrcaLine>> = vec![Vec::new(); self.agents.len()];
        for &index in &alive_indices {
            let agent = &self.agents[index];
            if !agent.avoidance {
                continue;
            }
            for &other_index in &neighbours[index] {
                let other = &self.agents[other_index];
                if let Some(line) = orca_line(
                    agent.position,
                    agent.velocity,
                    agent.radius,
                    other.position,
                    other.velocity,
                    other.radius,
                    self.time_horizon,
                    dt,
                ) {
                    lines[index].push(line);
                }
            }
        }

        let mut new_velocities = vec![Vec3::ZERO; self.agents.len()];
        for &index in &alive_indices {
            let agent = &self.agents[index];
            let desired = if agent.avoidance {
                choose_velocity(preferred[index], &lines[index], agent.max_speed)
            } else {
                let desired = preferred[index];
                let length = desired.length();
                if length > agent.max_speed {
                    desired / length * agent.max_speed
                } else {
                    desired
                }
            };
            let clamped = clamp_acceleration(agent.velocity, desired, agent.acceleration, dt);
            new_velocities[index] = Vec3::new(clamped.x, 0.0, clamped.z);
        }

        for &index in &alive_indices {
            let agent = &mut self.agents[index];
            agent.velocity = new_velocities[index];
            agent.preferred_velocity = preferred[index];
            agent.position += agent.velocity * dt;
            agent.position.y = 0.0;
            if let Some(target) = agent.target {
                let stop = agent.radius * 0.5 + 0.1;
                if xz(agent.position - target).length() <= stop {
                    agent.state = CrowdAgentState::Arrived;
                } else if agent.velocity.length() > 0.05 {
                    agent.state = CrowdAgentState::Moving;
                } else if agent.preferred_velocity.length() <= 0.05 {
                    agent.state = CrowdAgentState::Blocked;
                } else {
                    agent.state = CrowdAgentState::Idle;
                }
            } else if agent.velocity.length() > 0.05 {
                agent.state = CrowdAgentState::Moving;
            } else {
                agent.state = CrowdAgentState::Idle;
            }
        }

        self.update_stats();
    }

    fn update_stats(&mut self) {
        let mut stats = CrowdStats {
            agents: self.len(),
            ..CrowdStats::default()
        };
        let mut total_speed = 0.0;
        for agent in self.agents.iter().filter(|agent| agent.alive) {
            match agent.state {
                CrowdAgentState::Moving => stats.moving += 1,
                CrowdAgentState::Arrived => stats.arrived += 1,
                CrowdAgentState::Idle | CrowdAgentState::Blocked => stats.idle += 1,
            }
            let speed = agent.velocity.length();
            total_speed += speed;
            stats.maximum_speed = stats.maximum_speed.max(speed);
        }
        if stats.agents > 0 {
            stats.average_speed = total_speed / stats.agents as f32;
        }
        self.stats = stats;
    }
}

/// Advances the path cursor monotonically. A point is consumed when the agent
/// is within the advance radius of it or has projected beyond it on its
/// segment. This prevents seek/arrive oscillation around the start point.
fn advance_path_progress(agent: &mut Agent) {
    let Some(path) = &agent.path else {
        return;
    };
    if path.points.is_empty() {
        return;
    }
    let mut index = agent.path_index.min(path.points.len() - 1);
    while index + 1 < path.points.len() {
        let point = path.points[index].position;
        let next = path.points[index + 1].position;
        let segment = Vec3::new(next.x - point.x, 0.0, next.z - point.z);
        let length_sq = segment.length_squared();
        let near = xz(agent.position - point).length() < 0.6;
        let passed = if length_sq > 1.0e-8 {
            (agent.position - point).dot(segment) / length_sq > 1.0
        } else {
            true
        };
        if near || passed {
            index += 1;
        } else {
            break;
        }
    }
    agent.path_index = index;
}

fn preferred_velocity(agent: &Agent, flow_fields: Option<&FlowFieldSet>) -> Vec3 {
    if let (Some(flow_id), Some(fields)) = (agent.flow, flow_fields) {
        if let Some(velocity) = fields.sample_velocity(flow_id, agent.position, agent.max_speed) {
            if let Some(target) = agent.target {
                if xz(agent.position - target).length() <= agent.radius * 0.5 + 0.1 {
                    return Vec3::ZERO;
                }
            }
            return velocity;
        }
        if let Some(target) = agent.target {
            if xz(agent.position - target).length() <= agent.radius * 0.5 + 0.2 {
                return Vec3::ZERO;
            }
        }
    }

    if agent.path_required
        && agent
            .path
            .as_ref()
            .map_or(true, |path| path.points.is_empty())
    {
        return Vec3::ZERO;
    }

    if let Some(path) = &agent.path {
        if !path.points.is_empty() {
            let index = agent.path_index.min(path.points.len() - 1);
            let point = path.points[index].position;
            let last = index + 1 == path.points.len();
            if last {
                return arrive(
                    &crate::steering::SteeringContext::new(
                        agent.position,
                        agent.velocity,
                        agent.max_speed,
                        agent.acceleration,
                        1.0 / 60.0,
                    ),
                    point,
                    1.2,
                    agent.radius * 0.5 + 0.05,
                );
            }
            let direction = safe_normalize3(Vec3::new(
                point.x - agent.position.x,
                0.0,
                point.z - agent.position.z,
            ));
            return direction * agent.max_speed;
        }
    }

    if let Some(target) = agent.target {
        return arrive(
            &crate::steering::SteeringContext::new(
                agent.position,
                agent.velocity,
                agent.max_speed,
                agent.acceleration,
                1.0 / 60.0,
            ),
            target,
            1.5,
            agent.radius * 0.5 + 0.05,
        );
    }
    Vec3::ZERO
}

fn agent_snapshot(agent: &Agent) -> CrowdAgentSnapshot {
    CrowdAgentSnapshot {
        id: agent.id,
        profile: agent.profile,
        position: agent.position,
        velocity: agent.velocity,
        preferred_velocity: agent.preferred_velocity,
        target: agent.target,
        radius: agent.radius,
        max_speed: agent.max_speed,
        state: agent.state,
        path_polygon: agent
            .path
            .as_ref()
            .and_then(|path| path.polys.last().copied()),
        path_status: agent.path.as_ref().map(|path| path.status),
    }
}

#[derive(Clone, Copy, Debug)]
struct OrcaLine {
    point: Vec2,
    normal: Vec2,
}

impl OrcaLine {
    fn satisfied(&self, velocity: Vec2) -> bool {
        (velocity - self.point).dot(self.normal) >= -1.0e-4
    }
}

/// Port of the standard ORCA half-plane construction. `normal` points to the
/// admissible side and `point` is on the boundary.
fn orca_line(
    position: Vec3,
    velocity: Vec3,
    radius: f32,
    other_position: Vec3,
    other_velocity: Vec3,
    other_radius: f32,
    time_horizon: f32,
    dt: f32,
) -> Option<OrcaLine> {
    let position = Vec2::new(position.x, position.z);
    let velocity = Vec2::new(velocity.x, velocity.z);
    let other_position = Vec2::new(other_position.x, other_position.z);
    let other_velocity = Vec2::new(other_velocity.x, other_velocity.z);
    let relative_position = other_position - position;
    let relative_velocity = velocity - other_velocity;
    let dist_sq = relative_position.length_squared();
    let combined_radius = radius + other_radius;
    let combined_radius_sq = combined_radius * combined_radius;
    let inv_horizon = 1.0 / time_horizon.max(1.0e-3);

    let (direction, u) = if dist_sq > combined_radius_sq {
        let w = relative_velocity - inv_horizon * relative_position;
        let w_length_sq = w.length_squared();
        let dot_w = w.dot(relative_position);
        if dot_w < 0.0 && dot_w * dot_w > combined_radius_sq * w_length_sq {
            let w_length = w_length_sq.sqrt();
            if w_length <= 1.0e-8 {
                return None;
            }
            let unit_w = w / w_length;
            let direction = Vec2::new(unit_w.y, -unit_w.x);
            let u = (combined_radius * inv_horizon - w_length) * unit_w;
            (direction, u)
        } else {
            let leg = (dist_sq - combined_radius_sq).max(0.0).sqrt();
            let dist = dist_sq.sqrt().max(1.0e-8);
            let det = relative_position.x * w.y - relative_position.y * w.x;
            let direction = if det > 0.0 {
                Vec2::new(
                    relative_position.x * leg - relative_position.y * combined_radius,
                    relative_position.x * combined_radius + relative_position.y * leg,
                ) / dist_sq
            } else {
                -Vec2::new(
                    relative_position.x * leg + relative_position.y * combined_radius,
                    -relative_position.x * combined_radius + relative_position.y * leg,
                ) / dist_sq
            };
            let _ = dist;
            let u = relative_velocity.dot(direction) * direction - relative_velocity;
            (direction, u)
        }
    } else {
        let inv_dt = 1.0 / dt.max(1.0e-5);
        let w = relative_velocity - inv_dt * relative_position;
        let w_length = w.length();
        let unit_w = if w_length > 1.0e-8 {
            w / w_length
        } else {
            Vec2::new(1.0, 0.0)
        };
        let direction = Vec2::new(unit_w.y, -unit_w.x);
        let u = (combined_radius * inv_dt - w_length) * unit_w;
        (direction, u)
    };

    if u.length_squared() <= 1.0e-10 {
        return None;
    }
    let normal = safe_normalize(Vec2::new(-direction.y, direction.x));
    if normal.length_squared() <= 1.0e-8 {
        return None;
    }
    let point = velocity + u * 0.5;
    Some(OrcaLine { point, normal })
}

fn choose_velocity(preferred: Vec3, lines: &[OrcaLine], max_speed: f32) -> Vec3 {
    let preferred = Vec2::new(preferred.x, preferred.z);
    let max_speed = max_speed.max(0.0);
    let preferred = if preferred.length() > max_speed {
        safe_normalize(preferred) * max_speed
    } else {
        preferred
    };
    if lines.is_empty() || lines.iter().all(|line| line.satisfied(preferred)) {
        return Vec3::new(preferred.x, 0.0, preferred.y);
    }
    let result = linear_program(lines, preferred, max_speed)
        .or_else(|| sample_velocity(lines, preferred, max_speed))
        .unwrap_or(Vec2::ZERO);
    Vec3::new(result.x, 0.0, result.y)
}

fn linear_program(lines: &[OrcaLine], preferred: Vec2, max_speed: f32) -> Option<Vec2> {
    if max_speed <= 1.0e-8 {
        return Some(Vec2::ZERO);
    }
    let mut result = preferred;
    for index in 0..lines.len() {
        if lines[index].satisfied(result) {
            continue;
        }
        result = solve_on_line(lines[index], &lines[..index], preferred, max_speed)?;
    }
    let length = result.length();
    if length > max_speed + 1.0e-4 {
        return None;
    }
    if lines.iter().all(|line| line.satisfied(result)) {
        Some(result)
    } else {
        None
    }
}

fn solve_on_line(
    line: OrcaLine,
    previous: &[OrcaLine],
    preferred: Vec2,
    max_speed: f32,
) -> Option<Vec2> {
    let direction = Vec2::new(-line.normal.y, line.normal.x);
    let point = line.point;
    let dot = point.dot(direction);
    let discriminant = dot * dot + max_speed * max_speed - point.length_squared();
    if discriminant < -1.0e-6 {
        return None;
    }
    let sqrt = discriminant.max(0.0).sqrt();
    let mut lower = -dot - sqrt;
    let mut upper = -dot + sqrt;
    for other in previous {
        let a = direction.dot(other.normal);
        let b = (point - other.point).dot(other.normal);
        if a.abs() <= 1.0e-9 {
            if b < -1.0e-4 {
                return None;
            }
            continue;
        }
        let bound = -b / a;
        if a > 0.0 {
            lower = lower.max(bound);
        } else {
            upper = upper.min(bound);
        }
        if lower > upper + 1.0e-5 {
            return None;
        }
    }
    let target = (preferred - point).dot(direction);
    let t = target.clamp(lower, upper);
    Some(point + direction * t)
}

fn sample_velocity(lines: &[OrcaLine], preferred: Vec2, max_speed: f32) -> Option<Vec2> {
    let mut best: Option<(f32, Vec2)> = None;
    let candidates = 32usize;
    for index in 0..candidates {
        let angle = index as f32 * std::f32::consts::TAU / candidates as f32;
        let candidate = Vec2::new(angle.cos(), angle.sin()) * max_speed;
        if !lines.iter().all(|line| line.satisfied(candidate)) {
            continue;
        }
        let deviation = (candidate - preferred).length_squared();
        let better = best
            .map(|(best_deviation, _)| deviation < best_deviation - 1.0e-6)
            .unwrap_or(true);
        if better {
            best = Some((deviation, candidate));
        }
    }
    if lines.iter().all(|line| line.satisfied(preferred)) {
        return Some(preferred);
    }
    if lines.iter().all(|line| line.satisfied(Vec2::ZERO)) {
        let deviation = preferred.length_squared();
        if best
            .map(|(best_deviation, _)| deviation < best_deviation)
            .unwrap_or(true)
        {
            best = Some((deviation, Vec2::ZERO));
        }
    }
    best.map(|(_, velocity)| velocity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bake::bake;
    use crate::config::{AgentProfile, BakeSettings};

    fn simulate_crossing() -> Vec<CrowdAgentSnapshot> {
        let mut sim = CrowdSim::new();
        for index in 0..6 {
            let offset = (index as f32 - 2.5) * 1.2;
            let desc = CrowdAgentDesc {
                position: Vec3::new(-8.0, 0.0, offset),
                target: Some(Vec3::new(8.0, 0.0, offset + 0.3)),
                max_speed: 3.0,
                radius: 0.4,
                ..CrowdAgentDesc::humanoid(Vec3::ZERO)
            };
            sim.add_agent(desc).unwrap();
        }
        for index in 0..6 {
            let offset = (index as f32 - 2.5) * 1.2;
            let desc = CrowdAgentDesc {
                position: Vec3::new(8.0, 0.0, offset + 0.3),
                target: Some(Vec3::new(-8.0, 0.0, offset)),
                max_speed: 3.0,
                radius: 0.4,
                ..CrowdAgentDesc::humanoid(Vec3::ZERO)
            };
            sim.add_agent(desc).unwrap();
        }
        for _ in 0..500 {
            sim.step(1.0 / 60.0);
        }
        sim.snapshot()
    }

    #[test]
    fn crowd_is_deterministic() {
        let first = simulate_crossing();
        let second = simulate_crossing();
        assert_eq!(first, second);
    }

    #[test]
    fn agents_do_not_overlap_after_crossing() {
        let snapshot = simulate_crossing();
        for (index, a) in snapshot.iter().enumerate() {
            for b in snapshot.iter().skip(index + 1) {
                let distance = xz(a.position - b.position).length();
                let minimum = (a.radius + b.radius) * 0.5;
                assert!(
                    distance >= minimum,
                    "agents {} and {} overlapped: {distance}",
                    a.id.0,
                    b.id.0
                );
            }
        }
    }

    #[test]
    fn crowd_follows_a_navmesh_path() {
        let settings = BakeSettings::new(0.5, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let mut geometry = crate::mesh::NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, 8.0, 8.0);
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        let nav = data.mesh(profile.id).unwrap();
        let mut sim = CrowdSim::new();
        let id = sim
            .add_agent(CrowdAgentDesc {
                position: Vec3::new(-6.0, 0.0, -6.0),
                target: Some(Vec3::new(6.0, 0.0, 6.0)),
                max_speed: 4.0,
                ..CrowdAgentDesc::humanoid(Vec3::ZERO)
            })
            .unwrap();
        sim.recompute_paths(nav, &PathOptions::default());
        for _ in 0..1200 {
            sim.step(1.0 / 60.0);
        }
        let snapshot = sim.snapshot_agent(id).unwrap();
        assert!(
            xz(snapshot.position - Vec3::new(6.0, 0.0, 6.0)).length() < 0.6,
            "agent ended at {:?}",
            snapshot.position
        );
        assert_eq!(snapshot.state, CrowdAgentState::Arrived);
    }

    #[test]
    fn flow_field_drives_a_crowd() {
        let settings = BakeSettings::new(0.5, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let mut geometry = crate::mesh::NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, 8.0, 8.0);
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        let nav = data.mesh(profile.id).unwrap();
        let goal = Vec3::new(5.0, 0.0, 5.0);
        let mut fields = FlowFieldSet::new();
        let field = fields
            .build(nav, None, &[goal], &Default::default())
            .unwrap();
        let mut sim = CrowdSim::new();
        let id = sim
            .add_agent(CrowdAgentDesc {
                position: Vec3::new(-5.0, 0.0, -5.0),
                target: Some(goal),
                flow: Some(field),
                max_speed: 4.0,
                ..CrowdAgentDesc::humanoid(Vec3::ZERO)
            })
            .unwrap();
        assert!(sim.set_path_required(id, true));
        for _ in 0..1200 {
            sim.step_with_flow(1.0 / 60.0, &fields);
        }
        let snapshot = sim.snapshot_agent(id).unwrap();
        assert!(
            xz(snapshot.position - goal).length() < 1.0,
            "flow agent ended at {:?}",
            snapshot.position
        );
    }
}
