//! Stateless steering helpers used by runtime agents and the crowd simulator.
//!
//! Every function returns a desired velocity in world units per second. Local
//! avoidance is a separate stage ([`crate::crowd`]) so steering can also feed
//! traffic, scripted agents or custom controllers.

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::math::{safe_normalize3, xz};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SteeringNeighbor {
    pub position: Vec3,
    pub velocity: Vec3,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SteeringContext<'a> {
    pub position: Vec3,
    pub velocity: Vec3,
    pub max_speed: f32,
    pub max_acceleration: f32,
    pub dt: f32,
    pub neighbors: &'a [SteeringNeighbor],
}

impl<'a> SteeringContext<'a> {
    pub fn new(
        position: Vec3,
        velocity: Vec3,
        max_speed: f32,
        max_acceleration: f32,
        dt: f32,
    ) -> Self {
        Self {
            position,
            velocity,
            max_speed: max_speed.max(0.0),
            max_acceleration: max_acceleration.max(0.0),
            dt: dt.max(0.0),
            neighbors: &[],
        }
    }

    pub fn with_neighbors(mut self, neighbors: &'a [SteeringNeighbor]) -> Self {
        self.neighbors = neighbors;
        self
    }
}

pub fn seek(context: &SteeringContext<'_>, target: Vec3) -> Vec3 {
    let direction = safe_normalize3(Vec3::new(
        target.x - context.position.x,
        0.0,
        target.z - context.position.z,
    ));
    direction * context.max_speed
}

pub fn arrive(
    context: &SteeringContext<'_>,
    target: Vec3,
    slow_radius: f32,
    stop_radius: f32,
) -> Vec3 {
    let delta = Vec3::new(
        target.x - context.position.x,
        0.0,
        target.z - context.position.z,
    );
    let distance = delta.length();
    if distance <= stop_radius.max(0.0) {
        return Vec3::ZERO;
    }
    let slow_radius = slow_radius.max(stop_radius + 1.0e-3);
    let speed = context.max_speed
        * ((distance - stop_radius) / (slow_radius - stop_radius)).clamp(0.0, 1.0);
    safe_normalize3(delta) * speed
}

/// Push away from nearby agents. `radius_scale` expands each neighbour radius.
pub fn separation(context: &SteeringContext<'_>, radius_scale: f32) -> Vec3 {
    let mut force = Vec3::ZERO;
    for neighbour in context.neighbors {
        let dx = context.position.x - neighbour.position.x;
        let dz = context.position.z - neighbour.position.z;
        let distance_sq = dx * dx + dz * dz;
        let radius = (neighbour.radius * radius_scale.max(0.0)).max(0.05);
        if distance_sq >= radius * radius || distance_sq <= 1.0e-8 {
            continue;
        }
        let distance = distance_sq.sqrt();
        let weight = 1.0 - distance / radius;
        force += Vec3::new(dx / distance, 0.0, dz / distance) * weight;
    }
    safe_normalize3(force) * context.max_speed
}

pub fn cohesion(context: &SteeringContext<'_>, radius: f32) -> Vec3 {
    let mut sum = Vec3::ZERO;
    let mut count = 0u32;
    let radius_sq = radius.max(0.0).powi(2);
    for neighbour in context.neighbors {
        let delta = Vec3::new(
            neighbour.position.x - context.position.x,
            0.0,
            neighbour.position.z - context.position.z,
        );
        if delta.length_squared() <= radius_sq && delta.length_squared() > 1.0e-8 {
            sum += neighbour.position;
            count += 1;
        }
    }
    if count == 0 {
        return Vec3::ZERO;
    }
    seek(context, sum / count as f32)
}

pub fn alignment(context: &SteeringContext<'_>, radius: f32) -> Vec3 {
    let mut sum = Vec3::ZERO;
    let mut count = 0u32;
    let radius_sq = radius.max(0.0).powi(2);
    for neighbour in context.neighbors {
        let dx = neighbour.position.x - context.position.x;
        let dz = neighbour.position.z - context.position.z;
        if dx * dx + dz * dz <= radius_sq {
            sum += neighbour.velocity;
            count += 1;
        }
    }
    if count == 0 {
        return Vec3::ZERO;
    }
    let average = sum / count as f32;
    safe_normalize3(Vec3::new(average.x, 0.0, average.z)) * context.max_speed
}

/// Slows an agent behind a queue leader while keeping it aimed at the goal.
pub fn queueing(
    position: Vec3,
    goal: Vec3,
    leaders: &[Vec3],
    spacing: f32,
    max_speed: f32,
) -> Vec3 {
    let to_goal = Vec3::new(goal.x - position.x, 0.0, goal.z - position.z);
    let distance = to_goal.length();
    if distance <= 1.0e-5 {
        return Vec3::ZERO;
    }
    let forward = to_goal / distance;
    let right = Vec3::new(-forward.z, 0.0, forward.x);
    let spacing = spacing.max(0.05);
    let mut limit = max_speed.max(0.0);
    for leader in leaders {
        let delta = Vec3::new(leader.x - position.x, 0.0, leader.z - position.z);
        let ahead = delta.dot(forward);
        let lateral = delta.dot(right).abs();
        if ahead < -spacing || ahead > spacing * 3.0 || lateral > spacing * 0.8 {
            continue;
        }
        let desired_speed = max_speed.max(0.0) * ((ahead - spacing) / spacing).clamp(0.0, 1.0);
        limit = limit.min(desired_speed);
    }
    forward * limit
}

/// Follows a polyline lane at `desired_speed` with a fixed lookahead.
pub fn lane_follow(position: Vec3, lane: &[Vec3], lookahead: f32, desired_speed: f32) -> Vec3 {
    if lane.len() < 2 {
        return Vec3::ZERO;
    }
    let lookahead = lookahead.max(0.0);
    let mut best_distance = f32::INFINITY;
    let mut best_point = lane[0];
    let mut best_segment = 0usize;
    let mut best_t = 0.0f32;
    for index in 0..lane.len() - 1 {
        let a = lane[index];
        let b = lane[index + 1];
        let ab = Vec3::new(b.x - a.x, 0.0, b.z - a.z);
        let length_sq = ab.length_squared();
        if length_sq <= 1.0e-8 {
            continue;
        }
        let t = ((position - a).dot(ab) / length_sq).clamp(0.0, 1.0);
        let candidate = a + ab * t;
        let distance = xz(position - candidate).length_squared();
        if distance < best_distance {
            best_distance = distance;
            best_point = candidate;
            best_segment = index;
            best_t = t;
        }
    }
    let mut remaining = lookahead;
    let mut segment = best_segment;
    let mut t = best_t;
    let mut point = best_point;
    while remaining > 0.0 && segment < lane.len() - 1 {
        let a = if segment == best_segment {
            point
        } else {
            lane[segment]
        };
        let b = lane[segment + 1];
        let length = xz(b - a).length();
        if length <= 1.0e-6 {
            segment += 1;
            continue;
        }
        if remaining <= length {
            t = remaining / length;
            point = a.lerp(b, t);
            remaining = 0.0;
        } else {
            remaining -= length;
            point = b;
            segment += 1;
            t = 0.0;
        }
    }
    let _ = t;
    let direction = safe_normalize3(Vec3::new(point.x - position.x, 0.0, point.z - position.z));
    direction * desired_speed.max(0.0)
}

/// Clamps a desired velocity so the change over `dt` respects acceleration.
pub fn clamp_acceleration(current: Vec3, desired: Vec3, max_acceleration: f32, dt: f32) -> Vec3 {
    let max_delta = max_acceleration.max(0.0) * dt.max(0.0);
    let delta = desired - current;
    if delta.length() <= max_delta {
        desired
    } else if delta.length_squared() <= 1.0e-12 {
        current
    } else {
        current + delta / delta.length() * max_delta
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(position: Vec3) -> SteeringContext<'static> {
        SteeringContext::new(position, Vec3::ZERO, 4.0, 20.0, 1.0 / 60.0)
    }

    #[test]
    fn seek_points_at_target() {
        let velocity = seek(&context(Vec3::ZERO), Vec3::new(10.0, 0.0, 0.0));
        assert!((velocity - Vec3::new(4.0, 0.0, 0.0)).length() < 1.0e-4);
    }

    #[test]
    fn arrive_stops_at_goal() {
        let velocity = arrive(
            &context(Vec3::new(0.0, 0.0, 0.0)),
            Vec3::new(0.1, 0.0, 0.0),
            2.0,
            0.25,
        );
        assert_eq!(velocity, Vec3::ZERO);
    }

    #[test]
    fn separation_pushes_away() {
        let neighbours = [SteeringNeighbor {
            position: Vec3::new(0.2, 0.0, 0.0),
            velocity: Vec3::ZERO,
            radius: 0.5,
        }];
        let context = context(Vec3::ZERO).with_neighbors(&neighbours);
        let velocity = separation(&context, 1.5);
        assert!(velocity.x < -1.0, "velocity {velocity:?}");
    }

    #[test]
    fn queueing_slows_behind_a_leader() {
        let goal = Vec3::new(10.0, 0.0, 0.0);
        let leaders = [Vec3::new(1.0, 0.0, 0.0)];
        let velocity = queueing(Vec3::ZERO, goal, &leaders, 1.5, 4.0);
        assert!(velocity.length() < 4.0);
    }

    #[test]
    fn lane_follow_uses_lookahead() {
        let lane = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(20.0, 0.0, 0.0),
        ];
        let velocity = lane_follow(Vec3::new(2.0, 0.0, 0.0), &lane, 3.0, 6.0);
        assert!(velocity.x > 5.0);
        assert!(velocity.z.abs() < 1.0e-3);
    }
}
