//! Line-only wheel and suspension gizmos for authored vehicle components.
//!
//! This is a viewport overlay built on the existing `BasicLine` batch. It adds
//! no renderer pipeline and never mutates the scene.

use glam::Vec3;
use raf_core::scene::vehicle::VehicleTelemetry;
use raf_core::scene::{SceneGraph, SceneNodeId};
use raf_render::api_graphic_basic::command_list::BasicLine;

/// Hard cap shared by the editor overlay and its tests.
pub const MAX_VEHICLE_GIZMO_SEGMENTS: usize = 768;
/// Only the selected vehicles are drawn, and only up to this many bodies.
pub const MAX_VEHICLE_GIZMO_BODIES: usize = 64;
const WHEEL_SEGMENTS: usize = 12;

const SUSPENSION: [u8; 4] = [88, 166, 255, 255];
const WHEEL: [u8; 4] = [186, 198, 214, 255];
const CONTACT: [u8; 4] = [92, 210, 134, 255];
const COMPRESSED: [u8; 4] = [244, 184, 84, 255];
const AIRBORNE: [u8; 4] = [132, 140, 152, 210];

/// Appends bounded wheel/suspension lines for the selected vehicle bodies.
///
/// `telemetry` is optional because authoring frames usually have no runtime
/// snapshot. When present it colors each wheel by contact/compression.
pub fn build_vehicle_gizmos(
    scene: &SceneGraph,
    selected: &[SceneNodeId],
    telemetry: &[VehicleTelemetry],
    out: &mut Vec<BasicLine>,
) {
    let start = out.len();
    let limit = start.saturating_add(MAX_VEHICLE_GIZMO_SEGMENTS);
    let mut bodies = 0usize;
    for &id in selected {
        if bodies >= MAX_VEHICLE_GIZMO_BODIES || out.len() >= limit {
            break;
        }
        if !scene.is_valid_node(id) {
            continue;
        }
        let Some(node) = scene.get(id) else {
            continue;
        };
        let Some(vehicle) = node.vehicle.as_ref() else {
            continue;
        };
        let matrix = scene.world_matrix(id);
        let (scale, rotation, translation) = matrix.to_scale_rotation_translation();
        if !scale.is_finite() || !rotation.is_finite() || !translation.is_finite() {
            continue;
        }
        let rotation = rotation.normalize();
        let up = rotation * Vec3::Y;
        let axle = rotation * Vec3::X;
        let forward = rotation * Vec3::Z;
        let snapshot = telemetry.iter().find(|entry| entry.body == node.uuid);
        let mut drew_any = false;
        for (index, wheel) in vehicle
            .wheels
            .iter()
            .take(raf_core::scene::joint::MAX_VEHICLE_WHEELS)
            .enumerate()
        {
            if out.len() + WHEEL_SEGMENTS + 3 > limit {
                break;
            }
            let mount = matrix.transform_point3(wheel.local_position);
            let compression = snapshot
                .filter(|entry| entry.valid && index < entry.wheel_count)
                .map(|entry| entry.wheel_compression[index])
                .unwrap_or(0.0)
                .clamp(0.0, wheel.suspension_travel);
            let center = mount - up * (wheel.suspension_rest_length - compression);
            let contact = snapshot
                .filter(|entry| entry.valid && index < entry.wheel_count)
                .map(|entry| entry.wheel_contact[index])
                .unwrap_or(false);
            let wheel_color = if snapshot.is_some_and(|entry| entry.valid) {
                if !contact {
                    AIRBORNE
                } else if wheel.suspension_travel > 0.0
                    && compression >= wheel.suspension_travel * 0.85
                {
                    COMPRESSED
                } else {
                    CONTACT
                }
            } else {
                WHEEL
            };
            push_line(out, mount, center, SUSPENSION);
            circle(out, center, axle, forward, wheel.radius, wheel_color);
            let bottom = center - up * wheel.radius;
            push_line(out, bottom, bottom - up * 0.08, wheel_color);
            if contact {
                push_line(out, bottom, bottom + forward * 0.12, CONTACT);
            }
            drew_any = true;
        }
        if drew_any {
            bodies += 1;
        }
    }
}

fn push_line(out: &mut Vec<BasicLine>, start: Vec3, end: Vec3, color: [u8; 4]) {
    if !start.is_finite() || !end.is_finite() {
        return;
    }
    out.push(BasicLine {
        start,
        end,
        color,
        width: 1.25,
        depth_bias: 0.0,
    });
}

fn circle(
    out: &mut Vec<BasicLine>,
    center: Vec3,
    axis: Vec3,
    forward: Vec3,
    radius: f32,
    color: [u8; 4],
) {
    if !radius.is_finite() || radius <= 0.0 {
        return;
    }
    let mut previous = center + forward * radius;
    for step in 1..=WHEEL_SEGMENTS {
        let angle = step as f32 * std::f32::consts::TAU / WHEEL_SEGMENTS as f32;
        let point = center + (forward * angle.cos() + axis * angle.sin()) * radius;
        push_line(out, previous, point, color);
        previous = point;
    }
}

#[cfg(test)]
mod vehicle_gizmo_tests {
    use super::*;
    use raf_core::scene::joint::{VehicleConfig, WheelConfig};
    use raf_core::scene::Primitive;

    fn scene_with_vehicle(name: &str, wheel_count: usize) -> (SceneGraph, SceneNodeId) {
        let mut scene = SceneGraph::new();
        let id = scene.add_root_with_primitive(name, Primitive::Cube);
        let mut vehicle = VehicleConfig::default();
        vehicle.wheels = (0..wheel_count)
            .map(|index| WheelConfig {
                local_position: Vec3::new(
                    if index % 2 == 0 { -0.8 } else { 0.8 },
                    0.0,
                    (index / 2) as f32 * 0.5,
                ),
                ..WheelConfig::default()
            })
            .collect();
        scene.get_mut(id).unwrap().vehicle = Some(vehicle);
        (scene, id)
    }

    #[test]
    fn vehicle_gizmos_are_bounded_and_finite_without_runtime_telemetry() {
        let (mut scene, car) = scene_with_vehicle("Chassis", 8);
        let other = scene.add_root_with_primitive("Other", Primitive::Cube);
        scene.get_mut(other).unwrap().vehicle = Some(VehicleConfig::default());
        let mut lines = Vec::new();
        build_vehicle_gizmos(&scene, &[car, other], &[], &mut lines);
        assert!(!lines.is_empty());
        assert!(lines.len() <= MAX_VEHICLE_GIZMO_SEGMENTS);
        assert!(lines
            .iter()
            .all(|line| line.start.is_finite() && line.end.is_finite()));

        // Selection order is deterministic.
        let mut again = Vec::new();
        build_vehicle_gizmos(&scene, &[car, other], &[], &mut again);
        assert_eq!(lines, again);

        scene.get_mut(car).unwrap().vehicle = None;
        let mut without = Vec::new();
        build_vehicle_gizmos(&scene, &[car], &[], &mut without);
        assert!(without.is_empty());
    }

    #[test]
    fn vehicle_gizmos_use_telemetry_contact_and_compression() {
        let (scene, car) = scene_with_vehicle("Car", 4);
        let uuid = scene.get(car).unwrap().uuid;
        let mut telemetry = VehicleTelemetry::default();
        telemetry.body = uuid;
        telemetry.valid = true;
        telemetry.wheel_count = 4;
        telemetry.wheel_contact = [true, true, false, false, false, false, false, false];
        telemetry.wheel_compression = [0.0, 0.2, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let mut lines = Vec::new();
        build_vehicle_gizmos(&scene, &[car], &[telemetry], &mut lines);
        assert!(lines.iter().any(|line| line.color == CONTACT));
        assert!(lines.iter().any(|line| line.color == AIRBORNE));
        assert!(lines.len() <= MAX_VEHICLE_GIZMO_SEGMENTS);
    }

    #[test]
    fn vehicle_gizmos_stop_at_the_body_and_segment_budget() {
        let mut scene = SceneGraph::new();
        let mut selected = Vec::new();
        for index in 0..(MAX_VEHICLE_GIZMO_BODIES + 16) {
            let id = scene.add_root_with_primitive(&format!("Body {index}"), Primitive::Cube);
            scene.get_mut(id).unwrap().vehicle = Some(VehicleConfig::default());
            selected.push(id);
        }
        let mut lines = Vec::new();
        build_vehicle_gizmos(&scene, &selected, &[], &mut lines);
        assert!(!lines.is_empty());
        assert!(lines.len() <= MAX_VEHICLE_GIZMO_SEGMENTS);
    }
}
