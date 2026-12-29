//! Periodic visual focus scanning with scene collider AABB line-of-sight.

use glam::Vec3;
use raf_core::scene::{ColliderType, SceneGraph, SceneNodeId};

use super::agent::{FocusTarget, MindAgent};

/// Scan scene tags for the nearest visible focus entity inside distance and FOV.
///
/// Candidate visibility is tested by intersecting the segment from the agent
/// node to the candidate against the world-space AABB of every other node that
/// has a non-trigger collider. When a scene carries no such colliders the
/// test is a no-op and behavior stays purely position/tag/FOV based. Returns
/// the focus and distance when focus changes from `None` or a different entity.
pub(crate) fn scan_focus(agent: &mut MindAgent, scene: &SceneGraph) -> Option<(uuid::Uuid, f32)> {
    let (focus_tag, vision_distance, vision_fov_degrees) = {
        let Some(profile) = agent.profile.as_deref() else {
            return None;
        };
        (
            profile.focus_tag.clone(),
            profile.vision_distance,
            profile.vision_fov_degrees,
        )
    };
    if focus_tag.trim().is_empty() || !vision_distance.is_finite() || vision_distance <= 0.0 {
        agent.focus = None;
        return None;
    }
    let Some(agent_node) = scene.get(agent.node) else {
        agent.focus = None;
        return None;
    };
    let agent_position = agent_node.position;
    let yaw_radians = agent_node.rotation.y.to_radians();
    // Scene forward follows the shared transform convention: yaw 0 looks -Z.
    let forward = Vec3::new(-yaw_radians.sin(), 0.0, -yaw_radians.cos());
    let fov_degrees = if vision_fov_degrees.is_finite() {
        vision_fov_degrees.clamp(0.0, 360.0)
    } else {
        0.0
    };
    let full_circle = fov_degrees >= 359.999;
    let half_fov = (fov_degrees * 0.5).to_radians();

    let mut best: Option<(raf_core::scene::SceneNodeId, uuid::Uuid, f32)> = None;
    for (node_id, node) in scene.iter() {
        if node_id == agent.node || node.uuid == agent.entity || node.name.is_empty() {
            continue;
        }
        if !node.tags.iter().any(|tag| tag == &focus_tag) {
            continue;
        }
        let delta = node.position - agent_position;
        let distance = delta.length();
        if !distance.is_finite() || distance > vision_distance {
            continue;
        }
        if !full_circle {
            let flat = Vec3::new(delta.x, 0.0, delta.z);
            if flat.length_squared() > 1.0e-8 {
                let direction = flat.normalize();
                let cos_angle = forward.dot(direction).clamp(-1.0, 1.0);
                let angle = cos_angle.acos();
                if angle > half_fov + 1.0e-4 {
                    continue;
                }
            }
        }
        if !has_line_of_sight(scene, agent.node, node_id, agent_position, node.position) {
            continue;
        }
        let better = match best {
            None => true,
            Some((_, _, best_distance)) => distance < best_distance,
        };
        if better {
            best = Some((node_id, node.uuid, distance));
        }
    }

    let previous = agent.focus.as_ref().map(|focus| focus.entity);
    match best {
        Some((node, entity, distance)) => {
            agent.focus = Some(FocusTarget { entity, node });
            if previous != Some(entity) {
                Some((entity, distance))
            } else {
                None
            }
        }
        None => {
            agent.focus = None;
            None
        }
    }
}

/// Clear a focus target whose scene node was removed, retagged indirectly, or
/// became occluded by collider geometry.
pub(crate) fn refresh_focus(agent: &mut MindAgent, scene: &SceneGraph) {
    let stale = match agent.focus.as_ref() {
        None => false,
        Some(focus) => match (scene.get(agent.node), scene.get(focus.node)) {
            (Some(agent_node), Some(node)) => {
                node.uuid != focus.entity
                    || node.name.is_empty()
                    || !has_line_of_sight(
                        scene,
                        agent.node,
                        focus.node,
                        agent_node.position,
                        node.position,
                    )
            }
            _ => true,
        },
    };
    if stale {
        agent.focus = None;
    }
}

fn has_line_of_sight(
    scene: &SceneGraph,
    agent_node: SceneNodeId,
    focus_node: SceneNodeId,
    from: Vec3,
    to: Vec3,
) -> bool {
    if !from.is_finite() || !to.is_finite() {
        return true;
    }
    for (node_id, node) in scene.iter() {
        if node_id == agent_node || node_id == focus_node || node.name.is_empty() {
            continue;
        }
        if node.collider.collider_type == ColliderType::None || node.rigid_body.is_trigger {
            continue;
        }
        let Some((min, max)) = occluder_world_bounds(scene, node_id) else {
            continue;
        };
        if segment_intersects_aabb(from, to, min, max) {
            return false;
        }
    }
    true
}

fn occluder_world_bounds(scene: &SceneGraph, node_id: SceneNodeId) -> Option<(Vec3, Vec3)> {
    let node = scene.get(node_id)?;
    let bounds = node.collider.aabb;
    if !bounds.min.is_finite() || !bounds.max.is_finite() || !node.collider.offset.is_finite() {
        return None;
    }
    if bounds.min.cmpgt(bounds.max).any() {
        return None;
    }
    let local_min = bounds.min + node.collider.offset;
    let local_max = bounds.max + node.collider.offset;
    let matrix = scene.world_matrix(node_id);
    let mut world_min = Vec3::splat(f32::INFINITY);
    let mut world_max = Vec3::splat(f32::NEG_INFINITY);
    for x in [local_min.x, local_max.x] {
        for y in [local_min.y, local_max.y] {
            for z in [local_min.z, local_max.z] {
                let corner = matrix.transform_point3(Vec3::new(x, y, z));
                if !corner.is_finite() {
                    return None;
                }
                world_min = world_min.min(corner);
                world_max = world_max.max(corner);
            }
        }
    }
    Some((world_min, world_max))
}

fn segment_intersects_aabb(start: Vec3, end: Vec3, min: Vec3, max: Vec3) -> bool {
    let direction = end - start;
    let mut t_min = 0.0_f32;
    let mut t_max = 1.0_f32;
    for axis in 0..3 {
        let origin = start[axis];
        let d = direction[axis];
        let lo = min[axis];
        let hi = max[axis];
        if d.abs() <= 1.0e-8 {
            if origin < lo || origin > hi {
                return false;
            }
            continue;
        }
        let inv = 1.0 / d;
        let mut near = (lo - origin) * inv;
        let mut far = (hi - origin) * inv;
        if near > far {
            std::mem::swap(&mut near, &mut far);
        }
        t_min = t_min.max(near);
        t_max = t_max.min(far);
        if t_min > t_max {
            return false;
        }
    }
    t_min <= 1.0 && t_max >= 0.0
}

/// Convert distance inside the vision cone to a bounded visual strength.
pub(crate) fn visual_strength(distance: f32, vision_distance: f32) -> f32 {
    if !distance.is_finite() || !vision_distance.is_finite() || vision_distance <= 0.0 {
        return 0.0;
    }
    let normalized = (distance / vision_distance).clamp(0.0, 1.0);
    (1.0 - normalized).clamp(0.1, 1.0)
}
