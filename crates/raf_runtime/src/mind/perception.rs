//! Periodic visual focus scanning without physics raycasts.

use glam::Vec3;
use raf_core::scene::SceneGraph;

use super::agent::{FocusTarget, MindAgent};

/// Scan scene tags for the nearest focus entity inside distance and FOV.
///
/// Perception intentionally uses authored node positions, node tags, and the
/// agent's Euler yaw only. No occlusion or physics raycast is performed,
/// documented as the current runtime contract. Returns the focus and distance
/// when focus changes from `None` or a different entity.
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

/// Clear a focus target whose scene node was removed or retagged indirectly.
pub(crate) fn refresh_focus(agent: &mut MindAgent, scene: &SceneGraph) {
    let stale = match agent.focus.as_ref() {
        None => false,
        Some(focus) => match scene.get(focus.node) {
            Some(node) => node.uuid != focus.entity || node.name.is_empty(),
            None => true,
        },
    };
    if stale {
        agent.focus = None;
    }
}

/// Convert distance inside the vision cone to a bounded visual strength.
pub(crate) fn visual_strength(distance: f32, vision_distance: f32) -> f32 {
    if !distance.is_finite() || !vision_distance.is_finite() || vision_distance <= 0.0 {
        return 0.0;
    }
    let normalized = (distance / vision_distance).clamp(0.0, 1.0);
    (1.0 - normalized).clamp(0.1, 1.0)
}
