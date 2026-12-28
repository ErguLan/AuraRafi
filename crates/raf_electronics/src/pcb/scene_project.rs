//! Projects a physical PCB document into a transient scene graph.
//!
//! The PCB layout remains the source of truth. This module only builds a
//! viewport scene in meters so the existing Game viewport can orbit, pick and
//! gizmo the board. Nothing here is saved as a Game `scene.ron`.

use std::collections::HashMap;

use glam::{Vec2, Vec3};
use raf_core::environment::{EnvironmentMode, EnvironmentSettings};
use raf_core::scene::{EditableMeshData, NodeColor, Primitive, SceneGraph, SceneNodeId};
use uuid::Uuid;

use super::footprint_asset::{
    FootprintGraphicGeometry, FootprintLayer, FootprintPadShape, PointMm,
};
use super::geometry::transform_footprint_point;
use super::layout::{PcbComponentPlacement, PcbLayer, PcbLayout};
use super::scene_mesh::extrude_outline_mm;

/// Millimeters to scene meters. The Game viewport camera is authored in meters.
pub const MM_TO_M: f32 = 0.001;
/// Typical two-layer FR4 thickness.
pub const BOARD_THICKNESS_MM: f32 = 1.6;
/// Finished copper thickness used for the 3D ribbon.
pub const COPPER_THICKNESS_MM: f32 = 0.035;
/// Soldermask film above and below the substrate.
pub const MASK_THICKNESS_MM: f32 = 0.02;
/// Silkscreen ink thickness.
pub const SILK_THICKNESS_MM: f32 = 0.015;
/// Default SMD body height when the footprint has no 3D model.
pub const DEFAULT_BODY_HEIGHT_MM: f32 = 1.2;

/// Identity of one projected scene node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PcbSceneTarget {
    Board,
    Mask,
    Silk,
    Component(Uuid),
    Trace(Uuid),
    Via(Uuid),
    Pad {
        component_id: Uuid,
        pad_index: usize,
    },
}

/// Transient viewport scene plus the identity map back to the PCB document.
#[derive(Debug, Clone)]
pub struct PcbProjectedScene {
    pub scene: SceneGraph,
    pub targets: HashMap<Uuid, PcbSceneTarget>,
    pub board_center_m: Vec3,
    pub board_extent_m: f32,
}

impl PcbProjectedScene {
    pub fn target_for_node(&self, scene: &SceneGraph, id: SceneNodeId) -> Option<PcbSceneTarget> {
        scene
            .get(id)
            .and_then(|node| self.targets.get(&node.uuid).copied())
    }

    pub fn node_count(&self) -> usize {
        self.scene.iter().count()
    }
}

/// Builds a meter-scale scene from the current PCB layout.
pub fn project_pcb_scene(layout: &PcbLayout) -> PcbProjectedScene {
    let mut scene = SceneGraph::new();
    let mut targets = HashMap::new();
    scene.set_environment(board_environment());

    let (board_min, board_max) = layout
        .board_outline
        .bounds()
        .unwrap_or((Vec2::ZERO, Vec2::new(100.0, 80.0)));
    let board_size = (board_max - board_min).max(Vec2::splat(1.0));
    let board_center = (board_min + board_max) * 0.5;
    let outline = closed_outline(layout);

    push_board_solids(&mut scene, &mut targets, &outline, board_center, board_size);

    for (component_index, component) in layout.components.iter().enumerate() {
        push_component_bodies(&mut scene, &mut targets, component);
        push_component_pads(&mut scene, &mut targets, layout, component_index, component);
        push_component_silk(&mut scene, &mut targets, layout, component);
    }

    for trace in &layout.traces {
        for (index, segment) in trace.points.windows(2).enumerate() {
            let delta = segment[1] - segment[0];
            let length = delta.length();
            if length <= 0.01 {
                continue;
            }
            let mid = (segment[0] + segment[1]) * 0.5;
            let y = copper_center_mm(trace.layer);
            let node = push_box(
                &mut scene,
                &mut targets,
                &format!("Trace {}.{index}", trace.net),
                pcb_to_scene(mid, y),
                Vec3::new(trace.width.max(0.1), COPPER_THICKNESS_MM, length) * MM_TO_M,
                NodeColor::rgb(196, 148, 58),
                PcbSceneTarget::Trace(trace.id),
                true,
            );
            if let Some(scene_node) = scene.get_mut(node) {
                scene_node.rotation.y = delta.x.atan2(delta.y).to_degrees();
            }
        }
    }

    for via in &layout.vias {
        let node = scene.add_root_with_primitive(&format!("Via {}", via.net), Primitive::Cylinder);
        if let Some(scene_node) = scene.get_mut(node) {
            scene_node.position = pcb_to_scene(via.position, BOARD_THICKNESS_MM * 0.5);
            scene_node.scale = Vec3::new(via.diameter, BOARD_THICKNESS_MM, via.diameter) * MM_TO_M;
            scene_node.color = NodeColor::rgb(188, 188, 196);
            scene_node.locked = true;
            targets.insert(scene_node.uuid, PcbSceneTarget::Via(via.id));
        }
    }

    PcbProjectedScene {
        scene,
        targets,
        board_center_m: pcb_to_scene(board_center, BOARD_THICKNESS_MM * 0.5),
        board_extent_m: board_size.max_element() * MM_TO_M,
    }
}

/// Writes a component pose from the projected scene back into the PCB layout.
pub fn apply_component_pose(
    layout: &mut PcbLayout,
    component_id: Uuid,
    position_m: Vec3,
    yaw_degrees: f32,
) -> bool {
    let Some(component) = layout
        .components
        .iter_mut()
        .find(|component| component.component_id == component_id)
    else {
        return false;
    };
    if component.locked {
        return false;
    }
    let next = scene_to_pcb(position_m);
    if !next.is_finite() || !yaw_degrees.is_finite() {
        return false;
    }
    let changed = component.position.distance(next) > 0.001
        || (component.rotation - yaw_degrees).abs() > 0.01;
    if changed {
        component.position = next;
        component.rotation = yaw_degrees;
        layout.rebuild_airwires();
    }
    changed
}

pub fn pcb_to_scene(point: Vec2, height_mm: f32) -> Vec3 {
    Vec3::new(point.x * MM_TO_M, height_mm * MM_TO_M, point.y * MM_TO_M)
}

pub fn scene_to_pcb(point: Vec3) -> Vec2 {
    Vec2::new(point.x / MM_TO_M, point.z / MM_TO_M)
}

fn push_board_solids(
    scene: &mut SceneGraph,
    targets: &mut HashMap<Uuid, PcbSceneTarget>,
    outline: &[Vec2],
    board_center: Vec2,
    board_size: Vec2,
) {
    if let Some(mesh) = extrude_outline_mm(outline, 0.0, BOARD_THICKNESS_MM, board_center) {
        push_mesh(
            scene,
            targets,
            "PCB Board",
            pcb_to_scene(board_center, 0.0),
            mesh,
            NodeColor::rgb(168, 132, 72),
            PcbSceneTarget::Board,
        );
    } else {
        push_box(
            scene,
            targets,
            "PCB Board",
            pcb_to_scene(board_center, BOARD_THICKNESS_MM * 0.5),
            Vec3::new(board_size.x, BOARD_THICKNESS_MM, board_size.y) * MM_TO_M,
            NodeColor::rgb(168, 132, 72),
            PcbSceneTarget::Board,
            true,
        );
    }

    let mask_top = BOARD_THICKNESS_MM + MASK_THICKNESS_MM;
    if let Some(mesh) = extrude_outline_mm(outline, BOARD_THICKNESS_MM, mask_top, board_center) {
        push_mesh(
            scene,
            targets,
            "PCB Mask Top",
            pcb_to_scene(board_center, 0.0),
            mesh,
            NodeColor::rgb(18, 92, 52),
            PcbSceneTarget::Mask,
        );
    }
    if let Some(mesh) = extrude_outline_mm(outline, -MASK_THICKNESS_MM, 0.0, board_center) {
        push_mesh(
            scene,
            targets,
            "PCB Mask Bottom",
            pcb_to_scene(board_center, 0.0),
            mesh,
            NodeColor::rgb(16, 78, 46),
            PcbSceneTarget::Mask,
        );
    }
}

fn push_component_bodies(
    scene: &mut SceneGraph,
    targets: &mut HashMap<Uuid, PcbSceneTarget>,
    component: &PcbComponentPlacement,
) {
    let target = PcbSceneTarget::Component(component.component_id);
    match component.footprint.as_str() {
        "0805" | "Raf_R_0805_Generic" | "Raf_LED_0805_Generic"
            if component.designator.starts_with('D')
                || component.value.eq_ignore_ascii_case("LED")
                || component.footprint == "Raf_LED_0805_Generic" =>
        {
            push_chip_0805(
                scene,
                targets,
                component,
                target,
                NodeColor::rgb(168, 36, 32),
            );
            let y = body_base_mm(component) + 0.7;
            let node = scene.add_root_with_primitive(
                &format!("{} lens", component.designator),
                Primitive::Cylinder,
            );
            if let Some(scene_node) = scene.get_mut(node) {
                scene_node.position = pcb_to_scene(component.position, y);
                scene_node.scale = Vec3::new(1.1, 0.8, 1.1) * MM_TO_M;
                scene_node.rotation.y = component.rotation;
                scene_node.color = NodeColor::rgb(220, 64, 48);
                scene_node.locked = component.locked;
                targets.insert(scene_node.uuid, target);
            }
        }
        "0805" | "Raf_R_0805_Generic" => {
            push_chip_0805(
                scene,
                targets,
                component,
                target,
                NodeColor::rgb(42, 42, 46),
            );
        }
        "BAT-18650" => {
            let node = scene.add_root_with_primitive(
                &format!("{} {}", component.designator, component.value),
                Primitive::Cylinder,
            );
            if let Some(scene_node) = scene.get_mut(node) {
                scene_node.position =
                    pcb_to_scene(component.position, body_base_mm(component) + 9.0);
                scene_node.scale = Vec3::new(18.0, 65.0, 18.0) * MM_TO_M;
                scene_node.rotation.y = component.rotation;
                scene_node.rotation.z = 90.0;
                scene_node.color = NodeColor::rgb(48, 48, 56);
                scene_node.locked = component.locked;
                targets.insert(scene_node.uuid, target);
            }
        }
        "MAG-10x5" => {
            let node = scene.add_root_with_primitive(
                &format!("{} {}", component.designator, component.value),
                Primitive::Cylinder,
            );
            if let Some(scene_node) = scene.get_mut(node) {
                scene_node.position =
                    pcb_to_scene(component.position, body_base_mm(component) + 2.5);
                scene_node.scale = Vec3::new(10.0, 5.0, 10.0) * MM_TO_M;
                scene_node.rotation.y = component.rotation;
                scene_node.color = NodeColor::rgb(92, 96, 104);
                scene_node.locked = component.locked;
                targets.insert(scene_node.uuid, target);
            }
        }
        "TP-GND" => {}
        _ => {
            let height = DEFAULT_BODY_HEIGHT_MM;
            let node = push_box(
                scene,
                targets,
                &format!("{} {}", component.designator, component.value),
                pcb_to_scene(component.position, body_base_mm(component) + height * 0.5),
                Vec3::new(2.0, height, 1.6) * MM_TO_M,
                component_color(&component.designator),
                target,
                component.locked,
            );
            if let Some(scene_node) = scene.get_mut(node) {
                scene_node.rotation.y = component.rotation;
            }
        }
    }
}

fn push_chip_0805(
    scene: &mut SceneGraph,
    targets: &mut HashMap<Uuid, PcbSceneTarget>,
    component: &PcbComponentPlacement,
    target: PcbSceneTarget,
    body: NodeColor,
) {
    let y = body_base_mm(component) + 0.45;
    let node = push_box(
        scene,
        targets,
        &format!("{} {}", component.designator, component.value),
        pcb_to_scene(component.position, y),
        Vec3::new(1.6, 0.7, 1.25) * MM_TO_M,
        body,
        target,
        component.locked,
    );
    if let Some(scene_node) = scene.get_mut(node) {
        scene_node.rotation.y = component.rotation;
    }
    for (suffix, offset) in [("cap-a", -0.85), ("cap-b", 0.85)] {
        let world = rotate_local(component, Vec2::new(offset, 0.0));
        let cap = push_box(
            scene,
            targets,
            &format!("{} {suffix}", component.designator),
            pcb_to_scene(world, y),
            Vec3::new(0.4, 0.75, 1.25) * MM_TO_M,
            NodeColor::rgb(188, 188, 196),
            target,
            true,
        );
        if let Some(scene_node) = scene.get_mut(cap) {
            scene_node.rotation.y = component.rotation;
        }
    }
}

fn push_component_pads(
    scene: &mut SceneGraph,
    targets: &mut HashMap<Uuid, PcbSceneTarget>,
    layout: &PcbLayout,
    component_index: usize,
    component: &PcbComponentPlacement,
) {
    let footprint = layout.resolved_footprint(component);
    let asset = layout.footprint_assets.get(&component.footprint);
    for (pad_index, pad) in footprint.pads.iter().enumerate() {
        let Some(world) = layout.pad_world_position(component_index, pad_index) else {
            continue;
        };
        let pad_y = copper_center_mm(component.layer);
        let circular = asset
            .and_then(|asset| asset.pads.get(pad_index))
            .is_some_and(|physical| matches!(physical.shape, FootprintPadShape::Circle));
        if circular {
            let node = scene.add_root_with_primitive(
                &format!("{} pad {}", component.designator, pad.name),
                Primitive::Cylinder,
            );
            if let Some(scene_node) = scene.get_mut(node) {
                scene_node.position = pcb_to_scene(world, pad_y);
                scene_node.scale = Vec3::new(
                    pad.size.x.max(0.3),
                    COPPER_THICKNESS_MM,
                    pad.size.y.max(0.3),
                ) * MM_TO_M;
                scene_node.color = NodeColor::rgb(212, 168, 72);
                scene_node.locked = true;
                targets.insert(
                    scene_node.uuid,
                    PcbSceneTarget::Pad {
                        component_id: component.component_id,
                        pad_index,
                    },
                );
            }
        } else {
            let node = push_box(
                scene,
                targets,
                &format!("{} pad {}", component.designator, pad.name),
                pcb_to_scene(world, pad_y),
                Vec3::new(
                    pad.size.x.max(0.3),
                    COPPER_THICKNESS_MM,
                    pad.size.y.max(0.3),
                ) * MM_TO_M,
                NodeColor::rgb(212, 168, 72),
                PcbSceneTarget::Pad {
                    component_id: component.component_id,
                    pad_index,
                },
                true,
            );
            if let Some(scene_node) = scene.get_mut(node) {
                scene_node.rotation.y = component.rotation;
            }
        }
    }
}

fn push_component_silk(
    scene: &mut SceneGraph,
    targets: &mut HashMap<Uuid, PcbSceneTarget>,
    layout: &PcbLayout,
    component: &PcbComponentPlacement,
) {
    let Some(asset) = layout.footprint_assets.get(&component.footprint) else {
        return;
    };
    let silk_layer = if component.layer == PcbLayer::BottomCopper {
        FootprintLayer::BackSilkscreen
    } else {
        FootprintLayer::FrontSilkscreen
    };
    let y = if component.layer == PcbLayer::BottomCopper {
        -MASK_THICKNESS_MM - SILK_THICKNESS_MM * 0.5
    } else {
        BOARD_THICKNESS_MM + MASK_THICKNESS_MM + SILK_THICKNESS_MM * 0.5
    };
    let mirror = layout.footprint_assets.contains_key(&component.footprint);
    for graphic in asset
        .graphics
        .iter()
        .filter(|graphic| graphic.layer == silk_layer)
    {
        for (start, end, width) in silk_segments(&graphic.geometry) {
            let a = transform_footprint_point(
                component,
                PointMm {
                    x: start.x as f64,
                    y: start.y as f64,
                },
                mirror,
            );
            let b = transform_footprint_point(
                component,
                PointMm {
                    x: end.x as f64,
                    y: end.y as f64,
                },
                mirror,
            );
            let delta = b - a;
            let length = delta.length();
            if length <= 0.02 {
                continue;
            }
            let node = push_box(
                scene,
                targets,
                &format!("{} silk", component.designator),
                pcb_to_scene((a + b) * 0.5, y),
                Vec3::new(width.max(0.08), SILK_THICKNESS_MM, length) * MM_TO_M,
                NodeColor::rgb(236, 236, 230),
                PcbSceneTarget::Silk,
                true,
            );
            if let Some(scene_node) = scene.get_mut(node) {
                scene_node.rotation.y = delta.x.atan2(delta.y).to_degrees();
            }
        }
    }
}

fn silk_segments(geometry: &FootprintGraphicGeometry) -> Vec<(Vec2, Vec2, f32)> {
    match geometry {
        FootprintGraphicGeometry::Line {
            start_mm,
            end_mm,
            width_mm,
        } => vec![(
            Vec2::new(start_mm.x as f32, start_mm.y as f32),
            Vec2::new(end_mm.x as f32, end_mm.y as f32),
            *width_mm as f32,
        )],
        FootprintGraphicGeometry::Rectangle {
            start_mm,
            end_mm,
            width_mm,
            ..
        } => {
            let a = Vec2::new(start_mm.x as f32, start_mm.y as f32);
            let b = Vec2::new(end_mm.x as f32, end_mm.y as f32);
            let width = *width_mm as f32;
            vec![
                (a, Vec2::new(b.x, a.y), width),
                (Vec2::new(b.x, a.y), b, width),
                (b, Vec2::new(a.x, b.y), width),
                (Vec2::new(a.x, b.y), a, width),
            ]
        }
        FootprintGraphicGeometry::Circle {
            center_mm,
            radius_mm,
            width_mm,
            ..
        } => {
            let center = Vec2::new(center_mm.x as f32, center_mm.y as f32);
            let radius = *radius_mm as f32;
            let width = *width_mm as f32;
            (0..16)
                .map(|i| {
                    let a0 = (i as f32) * std::f32::consts::TAU / 16.0;
                    let a1 = ((i + 1) as f32) * std::f32::consts::TAU / 16.0;
                    (
                        center + Vec2::new(a0.cos(), a0.sin()) * radius,
                        center + Vec2::new(a1.cos(), a1.sin()) * radius,
                        width,
                    )
                })
                .collect()
        }
        FootprintGraphicGeometry::Polygon {
            points_mm,
            width_mm,
            ..
        } => points_mm
            .windows(2)
            .map(|pair| {
                (
                    Vec2::new(pair[0].x as f32, pair[0].y as f32),
                    Vec2::new(pair[1].x as f32, pair[1].y as f32),
                    *width_mm as f32,
                )
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn closed_outline(layout: &PcbLayout) -> Vec<Vec2> {
    let mut points = layout.board_outline.points.clone();
    if points.len() >= 3
        && points
            .first()
            .zip(points.last())
            .is_some_and(|(a, b)| a.distance(*b) > 0.01)
    {
        points.push(points[0]);
    }
    points
}

fn copper_center_mm(layer: PcbLayer) -> f32 {
    if layer == PcbLayer::BottomCopper {
        -MASK_THICKNESS_MM - COPPER_THICKNESS_MM * 0.5
    } else {
        BOARD_THICKNESS_MM + MASK_THICKNESS_MM + COPPER_THICKNESS_MM * 0.5
    }
}

fn body_base_mm(component: &PcbComponentPlacement) -> f32 {
    if component.layer == PcbLayer::BottomCopper {
        -MASK_THICKNESS_MM
    } else {
        BOARD_THICKNESS_MM + MASK_THICKNESS_MM
    }
}

fn rotate_local(component: &PcbComponentPlacement, local: Vec2) -> Vec2 {
    transform_footprint_point(
        component,
        PointMm {
            x: local.x as f64,
            y: local.y as f64,
        },
        false,
    )
}

fn push_mesh(
    scene: &mut SceneGraph,
    targets: &mut HashMap<Uuid, PcbSceneTarget>,
    name: &str,
    position: Vec3,
    mesh: EditableMeshData,
    color: NodeColor,
    target: PcbSceneTarget,
) -> SceneNodeId {
    let id = scene.add_root_with_primitive(name, Primitive::Empty);
    if let Some(node) = scene.get_mut(id) {
        node.position = position;
        node.color = color;
        node.locked = true;
        node.editable_mesh = Some(mesh);
        targets.insert(node.uuid, target);
    }
    id
}

fn push_box(
    scene: &mut SceneGraph,
    targets: &mut HashMap<Uuid, PcbSceneTarget>,
    name: &str,
    position: Vec3,
    scale: Vec3,
    color: NodeColor,
    target: PcbSceneTarget,
    locked: bool,
) -> SceneNodeId {
    let id = scene.add_root_with_primitive(name, Primitive::Cube);
    if let Some(node) = scene.get_mut(id) {
        node.position = position;
        node.scale = scale.max(Vec3::splat(0.0002));
        node.color = color;
        node.locked = locked;
        targets.insert(node.uuid, target);
    }
    id
}

fn component_color(designator: &str) -> NodeColor {
    if designator.starts_with('D') {
        NodeColor::rgb(196, 64, 48)
    } else if designator.starts_with('V') {
        NodeColor::rgb(48, 48, 56)
    } else if designator.starts_with("GND") {
        NodeColor::rgb(72, 120, 88)
    } else {
        NodeColor::rgb(36, 36, 40)
    }
}

fn board_environment() -> EnvironmentSettings {
    let mut environment = EnvironmentSettings::default();
    environment.mode = EnvironmentMode::Scene;
    environment.ambient_intensity = 0.42;
    environment.sun.elevation = 0.85;
    environment.sun.azimuth = 0.55;
    environment
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::ElectronicComponent;
    use crate::schematic::Schematic;

    #[test]
    fn projected_board_uses_meters_and_keeps_component_identity() {
        let mut schematic = Schematic::new("Board3d");
        schematic.add_component(ElectronicComponent::resistor("1k"));
        schematic.add_component(ElectronicComponent::led());
        let mut layout = PcbLayout::new("Board3d");
        layout.sync_from_schematic(&schematic);
        let projected = project_pcb_scene(&layout);
        assert!(projected.node_count() >= 3);
        assert!(projected.board_extent_m < 1.0);
        let component = layout.components[0].component_id;
        assert!(projected
            .targets
            .values()
            .any(|target| *target == PcbSceneTarget::Component(component)));
        assert!(projected
            .targets
            .values()
            .any(|target| *target == PcbSceneTarget::Mask));
        assert!(projected
            .scene
            .iter()
            .any(|(_, node)| node.editable_mesh.is_some()));
        assert_eq!(projected.scene.environment().mode, EnvironmentMode::Scene);
    }

    #[test]
    fn moving_a_projected_component_writes_millimeters_back() {
        let mut schematic = Schematic::new("Move3d");
        schematic.add_component(ElectronicComponent::resistor("1k"));
        let mut layout = PcbLayout::new("Move3d");
        layout.sync_from_schematic(&schematic);
        let id = layout.components[0].component_id;
        assert!(apply_component_pose(
            &mut layout,
            id,
            pcb_to_scene(Vec2::new(24.0, 16.0), 2.0),
            90.0
        ));
        assert!((layout.components[0].position.x - 24.0).abs() < 0.01);
        assert!((layout.components[0].rotation - 90.0).abs() < 0.01);
    }
}
