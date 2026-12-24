use super::util::world_position;
use super::MotionRuntime;

use std::fs;
use std::path::PathBuf;

use glam::Vec3;
use raf_core::motion::{MotionCommand, MotionEasing, MotionTarget, ProceduralCommand};
use raf_core::scene::{SceneGraph, SceneNodeId};
use raf_ui::game_ui::{UiAnchoredRect, UiGameRuntime};
use raf_ui::{UiDocument, UiNode, UiNodeKind};
use uuid::Uuid;

fn temp_project(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "raf-motion-runtime-{label}-{}",
        Uuid::new_v4()
    ));
    fs::create_dir_all(root.join("assets/foundations/motion")).unwrap();
    root
}

fn ui_with_pulse_node() -> UiGameRuntime {
    let mut document = UiDocument::blank("HUD");
    let mut node = UiNode::new("pulse", UiNodeKind::Panel);
    node.layout.anchored = Some(UiAnchoredRect {
        anchor: [0.0, 0.0],
        pivot: [0.0, 0.0],
        relative_size: [0.0, 0.0],
        offset: [0.0, 0.0],
        size: [10.0, 10.0],
    });
    node.style.opacity = 1.0;
    document.add_node("root", node).unwrap();
    let mut ui = UiGameRuntime::default();
    ui.mount_document(&document).unwrap();
    ui
}

fn write_body(root: &PathBuf, reference: &str) {
    let body = r#"(
        format_version: 1,
        body: (
            name: "Stick",
            chains: [
                (
                    name: "LeftArm",
                    joints: ["LeftShoulder", "LeftElbow", "LeftHand"],
                    pole: [-0.7, -0.35, 0.25],
                ),
            ],
            look_chain: ["Spine", "Neck", "Head"],
            lean_chain: ["Body", "Spine"],
            sockets: [(name: "left_hand", node: "LeftHand")],
        ),
    )"#;
    fs::write(root.join("assets").join(reference), body).unwrap();
}

fn build_stick_scene() -> (SceneGraph, Uuid, Uuid, SceneNodeId) {
    let mut scene = SceneGraph::new();
    let actor = scene.add_root("Body");
    let spine = scene.add_child(actor, "Spine");
    let neck = scene.add_child(spine, "Neck");
    let _head = scene.add_child(neck, "Head");
    let shoulder = scene.add_child(spine, "LeftShoulder");
    let elbow = scene.add_child(shoulder, "LeftElbow");
    let hand = scene.add_child(elbow, "LeftHand");
    let item = scene.add_root("Item");
    scene.get_mut(spine).unwrap().position = Vec3::new(0.0, 0.6, 0.0);
    scene.get_mut(neck).unwrap().position = Vec3::new(0.0, 0.25, 0.0);
    scene.get_mut(shoulder).unwrap().position = Vec3::new(-0.04, 0.0, 0.0);
    scene.get_mut(elbow).unwrap().position = Vec3::new(0.0, -0.365, 0.0);
    scene.get_mut(hand).unwrap().position = Vec3::new(0.0, -0.365, 0.0);
    let actor_uuid = scene.get(actor).unwrap().uuid;
    let item_uuid = scene.get(item).unwrap().uuid;
    (scene, actor_uuid, item_uuid, hand)
}

#[test]
fn entity_and_ui_tweens_use_real_document_updates() {
    let root = temp_project("tweens");
    let mut scene = SceneGraph::new();
    let cube = scene.add_root("Cube");
    let cube_uuid = scene.get(cube).unwrap().uuid;
    let mut ui = ui_with_pulse_node();
    let (mut runtime, warnings) = MotionRuntime::prepare(&scene, &root);
    assert!(warnings.is_empty());
    assert!(!runtime.has_active());

    runtime
        .apply_command(
            MotionCommand::Tween {
                target: MotionTarget::Ui {
                    instance: "main".into(),
                    node: "pulse".into(),
                },
                property: "visible".into(),
                to: [0.0, 0.0, 0.0, 0.0],
                duration: 0.0,
                easing: MotionEasing::Linear,
            },
            &mut scene,
            &mut ui,
        )
        .unwrap();
    assert!(ui
        .instances()
        .get("main")
        .unwrap()
        .document
        .find_node("pulse")
        .unwrap()
        .hidden);

    runtime
        .apply_command(
            MotionCommand::Tween {
                target: MotionTarget::Ui {
                    instance: "main".into(),
                    node: "pulse".into(),
                },
                property: "visible".into(),
                to: [1.0, 0.0, 0.0, 0.0],
                duration: 0.0,
                easing: MotionEasing::Linear,
            },
            &mut scene,
            &mut ui,
        )
        .unwrap();

    runtime
        .apply_command(
            MotionCommand::Tween {
                target: MotionTarget::Entity { uuid: cube_uuid },
                property: "position".into(),
                to: [2.0, 0.0, 0.0, 0.0],
                duration: 1.0,
                easing: MotionEasing::Linear,
            },
            &mut scene,
            &mut ui,
        )
        .unwrap();
    runtime
        .apply_command(
            MotionCommand::Tween {
                target: MotionTarget::Ui {
                    instance: "main".into(),
                    node: "pulse".into(),
                },
                property: "opacity".into(),
                to: [0.25, 0.0, 0.0, 0.0],
                duration: 1.0,
                easing: MotionEasing::Linear,
            },
            &mut scene,
            &mut ui,
        )
        .unwrap();
    runtime
        .apply_command(
            MotionCommand::Tween {
                target: MotionTarget::Ui {
                    instance: "main".into(),
                    node: "pulse".into(),
                },
                property: "offset_x".into(),
                to: [24.0, 0.0, 0.0, 0.0],
                duration: 1.0,
                easing: MotionEasing::Linear,
            },
            &mut scene,
            &mut ui,
        )
        .unwrap();
    assert!(runtime.has_active());

    runtime.tick(0.5, &mut scene, &mut ui);
    assert!((scene.get(cube).unwrap().position.x - 1.0).abs() < 1e-4);
    let node = ui
        .instances()
        .get("main")
        .unwrap()
        .document
        .find_node("pulse")
        .unwrap();
    assert!((node.style.opacity - 0.625).abs() < 1e-4);
    let anchored = node.layout.anchored.as_ref().unwrap();
    assert!((anchored.offset[0] - 12.0).abs() < 1e-4);

    runtime.tick(0.5, &mut scene, &mut ui);
    assert!((scene.get(cube).unwrap().position.x - 2.0).abs() < 1e-4);
    let node = ui
        .instances()
        .get("main")
        .unwrap()
        .document
        .find_node("pulse")
        .unwrap();
    assert!((node.style.opacity - 0.25).abs() < 1e-4);
    assert!((node.layout.anchored.as_ref().unwrap().offset[0] - 24.0).abs() < 1e-4);
    assert!(!runtime.has_active());
    fs::remove_dir_all(&root).ok();
}

#[test]
fn timeline_samples_entity_and_ui_tracks_and_fires_events() {
    let root = temp_project("timeline");
    let mut scene = SceneGraph::new();
    let cube = scene.add_root("Cube");
    let cube_uuid = scene.get(cube).unwrap().uuid;
    let mut ui = ui_with_pulse_node();
    let document = format!(
        r#"(
            format_version: 1,
            clip: (
                name: "move",
                duration: 1.0,
                looping: false,
                tracks: [
                    (
                        target: Entity(uuid: "{cube_uuid}"),
                        property: "position",
                        keys: [
                            (time: 0.0, value: [0.0, 0.0, 0.0, 0.0]),
                            (time: 1.0, value: [2.0, 0.0, 0.0, 0.0]),
                        ],
                        easing: Linear,
                    ),
                    (
                        target: Ui(instance: "main", node: "pulse"),
                        property: "opacity",
                        keys: [
                            (time: 0.0, value: [1.0, 0.0, 0.0, 0.0]),
                            (time: 1.0, value: [0.5, 0.0, 0.0, 0.0]),
                        ],
                        easing: EaseInOut,
                    ),
                ],
                events: [
                    (time: 0.0, name: "start", payload: ""),
                    (time: 0.5, name: "half", payload: "ok"),
                    (time: 1.0, name: "end", payload: ""),
                ],
            ),
        )"#
    );
    fs::write(root.join("assets/move.rafmotion"), document).unwrap();
    let (mut runtime, _) = MotionRuntime::prepare(&scene, &root);
    runtime
        .apply_command(
            MotionCommand::PlayAsset {
                path: "move.rafmotion".into(),
            },
            &mut scene,
            &mut ui,
        )
        .unwrap();
    assert!(runtime.has_active());

    let events = runtime.tick(0.25, &mut scene, &mut ui);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].name, "start");
    assert!((scene.get(cube).unwrap().position.x - 0.5).abs() < 1e-4);
    let node = ui
        .instances()
        .get("main")
        .unwrap()
        .document
        .find_node("pulse")
        .unwrap();
    // EaseInOut at 0.25 is 0.0625: opacity 1.0 -> 0.5 gives 0.96875.
    assert!((node.style.opacity - 0.96875).abs() < 1e-3);

    let events = runtime.tick(0.25, &mut scene, &mut ui);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].name, "half");
    assert!((scene.get(cube).unwrap().position.x - 1.0).abs() < 1e-4);

    let events = runtime.tick(0.5, &mut scene, &mut ui);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].name, "end");
    assert!((scene.get(cube).unwrap().position.x - 2.0).abs() < 1e-4);
    let node = ui
        .instances()
        .get("main")
        .unwrap()
        .document
        .find_node("pulse")
        .unwrap();
    assert!((node.style.opacity - 0.5).abs() < 1e-4);
    assert!(!runtime.has_active());
    assert!(runtime.snapshot()["timelines"]
        .as_array()
        .unwrap()
        .is_empty());
    fs::remove_dir_all(&root).ok();
}

#[test]
fn looping_timeline_rearms_events_per_cycle() {
    let root = temp_project("loop");
    let mut scene = SceneGraph::new();
    let _cube = scene.add_root("Cube");
    let mut ui = ui_with_pulse_node();
    let document = r#"(
        format_version: 1,
        clip: (
            name: "loop",
            duration: 1.0,
            looping: true,
            tracks: [],
            events: [(time: 0.5, name: "beat", payload: "")],
        ),
    )"#;
    fs::write(root.join("assets/loop.rafmotion"), document).unwrap();
    let (mut runtime, _) = MotionRuntime::prepare(&scene, &root);
    runtime
        .apply_command(
            MotionCommand::PlayAsset {
                path: "loop.rafmotion".into(),
            },
            &mut scene,
            &mut ui,
        )
        .unwrap();
    assert!(runtime.tick(0.4, &mut scene, &mut ui).is_empty());
    let events = runtime.tick(0.2, &mut scene, &mut ui);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].name, "beat");
    let events = runtime.tick(1.0, &mut scene, &mut ui);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].name, "beat");
    assert!(runtime.has_active());
    fs::remove_dir_all(&root).ok();
}

#[test]
fn procedural_reach_look_avoid_grip_and_clear() {
    let root = temp_project("procedural");
    write_body(&root, "foundations/motion/stick.rafbody");
    let (mut scene, actor, item, hand) = build_stick_scene();
    let mut ui = ui_with_pulse_node();
    let (mut runtime, _) = MotionRuntime::prepare(&scene, &root);
    runtime
        .apply_procedural(
            ProceduralCommand::BindBody {
                actor,
                profile: "foundations/motion/stick.rafbody".into(),
            },
            &mut scene,
        )
        .unwrap();

    let target = [0.25, 0.35, 0.2];
    runtime
        .apply_procedural(
            ProceduralCommand::Reach {
                actor,
                chain: "LeftArm".into(),
                target_entity: None,
                target,
                weight: 1.0,
            },
            &mut scene,
        )
        .unwrap();
    runtime.tick(0.016, &mut scene, &mut ui);
    let hand_world = world_position(&scene, hand);
    let goal = Vec3::from(target);
    assert!(
        hand_world.distance(goal) < 0.02,
        "hand {hand_world:?} vs goal {goal:?}"
    );

    runtime
        .apply_procedural(
            ProceduralCommand::LookAt {
                actor,
                target_entity: None,
                target: [2.0, 1.0, 2.0],
                weight: 1.0,
            },
            &mut scene,
        )
        .unwrap();
    runtime.tick(0.016, &mut scene, &mut ui);
    let head = scene
        .iter()
        .find_map(|(_, node)| (node.name == "Head").then_some(node.rotation))
        .unwrap();
    assert!(head.y.abs() > 1.0);

    runtime
        .apply_procedural(
            ProceduralCommand::Avoid {
                actor,
                obstacle: None,
                point: [0.0, 0.0, 0.5],
                radius: 2.0,
                strength: 1.0,
                active: true,
            },
            &mut scene,
        )
        .unwrap();
    runtime.tick(0.016, &mut scene, &mut ui);
    let body = scene.get_mut(SceneNodeId(0)).unwrap();
    assert!(body.rotation.x.abs() > 0.1);

    runtime
        .apply_procedural(
            ProceduralCommand::Grip {
                actor,
                item,
                socket: "left_hand".into(),
            },
            &mut scene,
        )
        .unwrap();
    let hand_now = world_position(&scene, hand);
    let item_node = super::util::find_node_by_uuid(&scene, item).unwrap();
    let item_world = world_position(&scene, item_node);
    assert!(item_world.distance(hand_now) < 1e-3);
    assert!(scene.get(item_node).unwrap().visible);

    runtime
        .apply_procedural(ProceduralCommand::Release { actor, item }, &mut scene)
        .unwrap();
    let held_world = world_position(&scene, item_node);
    runtime
        .apply_procedural(
            ProceduralCommand::Reach {
                actor,
                chain: "LeftArm".into(),
                target_entity: None,
                target: [0.3, 0.25, 0.05],
                weight: 1.0,
            },
            &mut scene,
        )
        .unwrap();
    runtime.tick(0.016, &mut scene, &mut ui);
    assert!(world_position(&scene, item_node).distance(held_world) < 1e-5);

    runtime
        .apply_procedural(ProceduralCommand::Clear { actor }, &mut scene)
        .unwrap();
    let body = scene.get(SceneNodeId(0)).unwrap();
    assert_eq!(body.rotation, Vec3::ZERO);
    assert_eq!(body.position, Vec3::ZERO);
    assert!(!runtime.has_active());
    let snapshot = runtime.snapshot();
    let bodies = snapshot["procedural"]["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1);
    assert!(bodies[0]["reach"].as_array().unwrap().is_empty());
    assert!(bodies[0]["grips"].as_array().unwrap().is_empty());

    assert!(runtime
        .apply_procedural(
            ProceduralCommand::Reach {
                actor,
                chain: "Missing".into(),
                target_entity: None,
                target: [0.0, 0.0, 0.0],
                weight: 1.0,
            },
            &mut scene,
        )
        .is_err());
    fs::remove_dir_all(&root).ok();
}