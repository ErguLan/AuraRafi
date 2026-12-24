//! Shared scene, transform and node lookup helpers for the motion runtime.

use glam::{EulerRot, Mat4, Quat, Vec3};
use raf_core::scene::{NodeColor, SceneGraph, SceneNodeId};
use uuid::Uuid;

pub(crate) fn find_node_by_uuid(scene: &SceneGraph, uuid: Uuid) -> Option<SceneNodeId> {
    scene
        .iter()
        .find(|(_, node)| !node.name.is_empty() && node.uuid == uuid)
        .map(|(id, _)| id)
}

pub(crate) fn node_valid(scene: &SceneGraph, id: SceneNodeId, uuid: Uuid) -> bool {
    scene
        .get(id)
        .is_some_and(|node| !node.name.is_empty() && node.uuid == uuid)
}

pub(crate) fn world_position(scene: &SceneGraph, id: SceneNodeId) -> Vec3 {
    scene.world_matrix(id).transform_point3(Vec3::ZERO)
}

pub(crate) fn matrix_rotation(matrix: Mat4) -> Quat {
    let (scale, rotation, translation) = matrix.to_scale_rotation_translation();
    if !scale.is_finite() || !rotation.is_finite() || !translation.is_finite() {
        return Quat::IDENTITY;
    }
    let length = rotation.length();
    if length.is_finite() && length > f32::EPSILON {
        rotation.normalize()
    } else {
        Quat::IDENTITY
    }
}

pub(crate) fn quat_to_rotation_degrees(rotation: Quat) -> Vec3 {
    if !rotation.is_finite() {
        return Vec3::ZERO;
    }
    let normalized = if rotation.length_squared() > f32::EPSILON {
        rotation.normalize()
    } else {
        Quat::IDENTITY
    };
    let (yaw, pitch, roll) = normalized.to_euler(EulerRot::YXZ);
    let result = Vec3::new(pitch.to_degrees(), yaw.to_degrees(), roll.to_degrees());
    if result.is_finite() {
        result
    } else {
        Vec3::ZERO
    }
}

pub(crate) fn finite_vec3(value: [f32; 3]) -> Option<Vec3> {
    value
        .iter()
        .all(|component| component.is_finite())
        .then(|| Vec3::new(value[0], value[1], value[2]))
}

pub(crate) fn read_entity_property(
    scene: &SceneGraph,
    uuid: Uuid,
    property: &str,
) -> Option<[f32; 4]> {
    let id = find_node_by_uuid(scene, uuid)?;
    let node = scene.get(id)?;
    match property {
        "position" => Some([node.position.x, node.position.y, node.position.z, 0.0]),
        "rotation" => Some([node.rotation.x, node.rotation.y, node.rotation.z, 0.0]),
        "scale" => Some([node.scale.x, node.scale.y, node.scale.z, 0.0]),
        "color" => Some([
            f32::from(node.color.r),
            f32::from(node.color.g),
            f32::from(node.color.b),
            f32::from(node.color.a),
        ]),
        _ => None,
    }
}

pub(crate) fn apply_entity_property(
    scene: &mut SceneGraph,
    uuid: Uuid,
    property: &str,
    value: [f32; 4],
) -> bool {
    if !value.iter().all(|component| component.is_finite()) {
        return false;
    }
    if !matches!(property, "position" | "rotation" | "scale" | "color") {
        return false;
    }
    let Some(id) = find_node_by_uuid(scene, uuid) else {
        return false;
    };
    let Some(node) = scene.get_mut(id) else {
        return false;
    };
    match property {
        "position" => node.position = Vec3::new(value[0], value[1], value[2]),
        "rotation" => node.rotation = Vec3::new(value[0], value[1], value[2]),
        "scale" => node.scale = Vec3::new(value[0], value[1], value[2]),
        "color" => {
            node.color = NodeColor::rgba(
                clamp_color_channel(value[0]),
                clamp_color_channel(value[1]),
                clamp_color_channel(value[2]),
                clamp_color_channel(value[3]),
            );
        }
        _ => return false,
    }
    true
}

fn clamp_color_channel(value: f32) -> u8 {
    if !value.is_finite() {
        0
    } else {
        value.round().clamp(0.0, 255.0) as u8
    }
}