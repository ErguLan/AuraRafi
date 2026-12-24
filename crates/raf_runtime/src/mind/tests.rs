//! Standalone runtime tests for RafMind preparation, perception, actions, and commands.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use glam::Vec3;
use raf_core::mind::{
    AppraisalRule, EmotionChannelProfile, MindAction, MindActionsDocument, MindCommand,
    MindComponent, MindProfile, MindProfileDocument, MindStep, MindStepKind,
};
use raf_core::scene::{SceneGraph, SceneNodeId, VariableValue};

use super::agent::MindAgent;
use super::executor::action_utility;
use super::MindRuntime;

fn write_documents(root: &Path, profile: &MindProfile, actions: &[MindAction]) {
    let directory = root.join("assets/foundations/mind");
    std::fs::create_dir_all(&directory).unwrap();
    let profile_document = MindProfileDocument::new(profile.clone());
    let profile_text =
        ron::ser::to_string_pretty(&profile_document, ron::ser::PrettyConfig::default()).unwrap();
    std::fs::write(directory.join("test.rafmind"), profile_text).unwrap();
    let actions_document = MindActionsDocument::new(actions.to_vec());
    let actions_text =
        ron::ser::to_string_pretty(&actions_document, ron::ser::PrettyConfig::default()).unwrap();
    std::fs::write(directory.join("test.rafaction"), actions_text).unwrap();
}

fn sample_profile() -> MindProfile {
    MindProfile {
        name: "Test Citizen".to_string(),
        focus_tag: "player".to_string(),
        vision_distance: 12.0,
        vision_fov_degrees: 120.0,
        scan_hz: 10.0,
        hearing_radius: 6.0,
        social_radius: 3.0,
        social_susceptibility: 0.5,
        move_speed: 2.0,
        turn_speed_degrees: 180.0,
        emotions: vec![EmotionChannelProfile {
            name: "curiosity".to_string(),
            baseline: 0.2,
            min: 0.0,
            max: 1.0,
            decay_per_second: 0.1,
            weight: 1.0,
        }],
        appraisal: vec![AppraisalRule {
            stimulus: "visual".to_string(),
            channel: "curiosity".to_string(),
            gain: 0.5,
            decay_seconds: 1.0,
        }],
        actions: vec!["foundations/mind/test.rafaction".to_string()],
        ..MindProfile::default()
    }
}

fn sample_actions() -> Vec<MindAction> {
    vec![
        MindAction {
            name: "approach".to_string(),
            base_utility: 0.2,
            cooldown_seconds: 1.0,
            weights: BTreeMap::from([("curiosity".to_string(), 0.5)]),
            min_utility: 0.0,
            steps: vec![MindStep::new(MindStepKind::MoveToFocus {
                speed_scale: 1.0,
                arrival_distance: 1.0,
                timeout_seconds: 4.0,
            })],
            interruptible: true,
        },
        MindAction {
            name: "signal".to_string(),
            base_utility: 0.1,
            cooldown_seconds: 2.0,
            weights: BTreeMap::new(),
            min_utility: 0.0,
            steps: vec![
                MindStep::new(MindStepKind::EmitEvent {
                    name: "mind.signal".to_string(),
                    payload: "ok".to_string(),
                }),
                MindStep::new(MindStepKind::Stop),
            ],
            interruptible: false,
        },
        MindAction {
            name: "greet".to_string(),
            base_utility: -1.0,
            cooldown_seconds: 1.0,
            weights: BTreeMap::new(),
            min_utility: 0.0,
            steps: vec![MindStep::new(MindStepKind::InteractTarget)],
            interruptible: false,
        },
    ]
}

#[test]
fn prepare_reports_missing_profile_and_keeps_agent_inert() {
    let mut scene = SceneGraph::new();
    let node_id = scene.add_root("Agent");
    let entity = {
        let node = scene.get_mut(node_id).unwrap();
        node.mind = Some(MindComponent {
            profile: "missing.rafmind".to_string(),
        });
        node.uuid
    };
    let root = std::env::temp_dir().join(format!("rafmind-rt-missing-{}", uuid::Uuid::new_v4()));
    let (runtime, warnings) = MindRuntime::prepare(&scene, &root);
    assert!(!warnings.is_empty());
    assert!(!runtime.has_active());
    let view = runtime
        .state(entity)
        .expect("inert agent remains addressable");
    assert!(view.inert);
    assert!(view.profile.contains("missing.rafmind"));
    assert!(runtime.snapshot(&scene).is_array());
}

#[test]
fn tick_perceives_moves_appraises_and_forced_action_emits_event() {
    let root: PathBuf = std::env::temp_dir().join(format!("rafmind-rt-{}", uuid::Uuid::new_v4()));
    write_documents(&root, &sample_profile(), &sample_actions());

    let mut scene = SceneGraph::new();
    let agent_id = scene.add_root("Agent");
    let agent_uuid = {
        let node = scene.get_mut(agent_id).unwrap();
        node.mind = Some(MindComponent {
            profile: "assets/foundations/mind/test.rafmind".to_string(),
        });
        node.uuid
    };
    let focus_id = scene.add_root("Player");
    let focus_uuid = {
        let focus = scene.get_mut(focus_id).unwrap();
        focus.position = Vec3::new(0.0, 0.0, -4.0);
        focus.tags = vec!["player".to_string()];
        focus.set_variable("interactable", VariableValue::Bool(true));
        focus.set_variable("toggle", VariableValue::Bool(true));
        focus.set_variable("activated", VariableValue::Bool(false));
        focus.set_variable("interaction_count", VariableValue::Number(2.0));
        focus.set_variable("last_action", VariableValue::Text("old".to_string()));
        focus.set_variable("last_actor", VariableValue::Entity(None));
        focus.uuid
    };

    let (mut runtime, warnings) = MindRuntime::prepare(&scene, &root);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(runtime.has_active());

    let events = runtime.tick(0.1, &mut scene);
    assert!(events.is_empty());
    let view = runtime.state(agent_uuid).unwrap();
    assert_eq!(view.focus, Some(focus_uuid));
    assert_eq!(view.action.as_deref(), Some("approach"));
    assert!(view.emotions.get("curiosity").copied().unwrap_or(0.0) > 0.2);
    let z = scene.get(agent_id).unwrap().position.z;
    assert!((z + 0.2).abs() < 0.05, "unexpected z {z}");

    runtime
        .apply_command(
            MindCommand::ForceAction {
                actor: agent_uuid,
                action: "signal".to_string(),
            },
            &mut scene,
        )
        .unwrap();
    let events = runtime.tick(0.1, &mut scene);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].name, "mind.signal");
    assert_eq!(events[0].payload, "ok");
    let view = runtime.state(agent_uuid).unwrap();
    assert!(view.action.is_none());
    assert!(view.cooldown > 0.0);

    runtime
        .apply_command(
            MindCommand::ForceAction {
                actor: agent_uuid,
                action: "greet".to_string(),
            },
            &mut scene,
        )
        .unwrap();
    let _ = runtime.tick(0.1, &mut scene);
    let focus = scene.get(focus_id).unwrap();
    assert_eq!(
        focus.get_variable("toggle"),
        Some(&VariableValue::Bool(false))
    );
    assert_eq!(
        focus.get_variable("activated"),
        Some(&VariableValue::Bool(true))
    );
    assert_eq!(
        focus.get_variable("interaction_count"),
        Some(&VariableValue::Number(3.0))
    );
    assert_eq!(
        focus.get_variable("last_action"),
        Some(&VariableValue::Text("greet".to_string()))
    );
    assert_eq!(
        focus.get_variable("last_actor"),
        Some(&VariableValue::Entity(Some(agent_uuid)))
    );

    runtime
        .apply_command(
            MindCommand::EmitStimulus {
                kind: "sound".to_string(),
                strength: 0.5,
                position: [0.0, 0.0, -4.0],
                source: Some(focus_uuid),
                radius: 10.0,
            },
            &mut scene,
        )
        .unwrap();
    runtime
        .apply_command(MindCommand::ClearStimuli { actor: agent_uuid }, &mut scene)
        .unwrap();
    assert!(runtime
        .apply_command(
            MindCommand::EmitStimulus {
                kind: String::new(),
                strength: 1.0,
                position: [0.0, 0.0, 0.0],
                source: None,
                radius: 1.0,
            },
            &mut scene,
        )
        .is_err());

    let snapshot = runtime.snapshot(&scene);
    let entries = snapshot.as_array().expect("snapshot is an array");
    assert_eq!(entries.len(), 1);
    for key in [
        "uuid", "profile", "emotions", "weights", "action", "focus", "cooldown",
    ] {
        assert!(entries[0].get(key).is_some(), "snapshot missing {key}");
    }
    let _ = std::fs::remove_dir_all(root);
}

fn action(name: &str, base_utility: f32, cooldown_seconds: f32, steps: Vec<MindStep>) -> MindAction {
    MindAction {
        name: name.to_string(),
        base_utility,
        cooldown_seconds,
        weights: BTreeMap::new(),
        min_utility: 0.0,
        steps,
        interruptible: true,
    }
}

fn add_agent(scene: &mut SceneGraph, uuid: uuid::Uuid, position: Vec3) -> SceneNodeId {
    let id = scene.add_root("Agent");
    let node = scene.get_mut(id).unwrap();
    node.uuid = uuid;
    node.position = position;
    node.mind = Some(MindComponent {
        profile: "assets/foundations/mind/test.rafmind".to_string(),
    });
    id
}

fn add_starter_npc(scene: &mut SceneGraph, uuid: uuid::Uuid) -> SceneNodeId {
    let position = Vec3::new(2.0, 1.02, 2.0);
    let id = scene.add_root("Mind_NPC");
    let node = scene.get_mut(id).unwrap();
    node.uuid = uuid;
    node.position = position;
    node.rotation.y = position.x.atan2(position.z).to_degrees();
    node.tags.push("npc".to_string());
    node.mind = Some(MindComponent {
        profile: "foundations/mind/citizen.rafmind".to_string(),
    });
    id
}

#[test]
fn emotion_channel_weight_scales_action_utility_and_defaults_to_one() {
    let channel: EmotionChannelProfile = ron::from_str(
        "(name: \"curiosity\", baseline: 0.5, min: 0.0, max: 1.0, decay_per_second: 0.1)",
    )
    .unwrap();
    assert_eq!(channel.weight, 1.0);

    let mut profile = sample_profile();
    profile.emotions[0].baseline = 0.5;
    profile.emotions[0].weight = 2.0;
    let uuid = uuid::Uuid::new_v4();
    let mut agent = MindAgent::new(SceneNodeId(0), uuid, String::new());
    agent.emotions = MindAgent::initial_emotions(&profile);
    agent.profile = Some(Arc::new(profile.clone()));
    let weighted = MindAction {
        weights: BTreeMap::from([("curiosity".to_string(), 1.0)]),
        ..action("weighted", 0.25, 0.0, Vec::new())
    };
    let utility = action_utility(&weighted, &agent);
    assert!((utility - 1.25).abs() < 1.0e-5, "unexpected utility {utility}");

    profile.emotions[0].weight = 1.0;
    agent.profile = Some(Arc::new(profile));
    let utility = action_utility(&weighted, &agent);
    assert!((utility - 0.75).abs() < 1.0e-5, "unexpected utility {utility}");
}

#[test]
fn wander_moves_deterministically_without_focus_and_cycles_with_ponder() {
    let root: PathBuf =
        std::env::temp_dir().join(format!("rafmind-wander-{}", uuid::Uuid::new_v4()));
    let mut profile = sample_profile();
    profile.vision_distance = 12.0;
    profile.move_speed = 2.0;
    profile.actions = vec!["foundations/mind/test.rafaction".to_string()];
    let actions = vec![
        action(
            "wander_ambient",
            0.6,
            0.5,
            vec![
                MindStep::new(MindStepKind::EmitEvent {
                    name: "mind.thought".to_string(),
                    payload: "wander_started".to_string(),
                }),
                MindStep::new(MindStepKind::Wander {
                    radius: 2.0,
                    speed_scale: 1.0,
                    arrival_distance: 0.3,
                    timeout_seconds: 4.0,
                }),
            ],
        ),
        action(
            "ponder_existential",
            0.1,
            0.2,
            vec![
                MindStep::new(MindStepKind::EmitEvent {
                    name: "mind.thought".to_string(),
                    payload: "pondering_existence".to_string(),
                }),
                MindStep::new(MindStepKind::Wait { seconds: 1.0 }),
            ],
        ),
    ];
    write_documents(&root, &profile, &actions);

    let uuid = uuid::Uuid::from_u128(0x7a11_0000_0000_0000_0000_0000_0000_0001);
    let start = Vec3::new(0.0, 1.0, 0.0);
    let mut scene = SceneGraph::new();
    let agent_id = add_agent(&mut scene, uuid, start);
    let (mut runtime, warnings) = MindRuntime::prepare(&scene, &root);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(runtime.has_active());

    let mut positions = Vec::new();
    let mut events = Vec::new();
    let mut saw_ponder = false;
    let mut max_displacement = 0.0_f32;
    for _ in 0..80 {
        events.extend(runtime.tick(0.1, &mut scene));
        let view = runtime.state(uuid).unwrap();
        assert!(view.focus.is_none());
        if view.action.as_deref() == Some("ponder_existential") {
            saw_ponder = true;
        }
        let position = scene.get(agent_id).unwrap().position;
        assert!((position.y - start.y).abs() < 1.0e-4, "wander must keep Y");
        if let Some(previous) = positions.last() {
            let step_distance: f32 = (position - *previous).length();
            assert!(step_distance <= 0.21, "wander stepped too far: {step_distance}");
        }
        max_displacement = max_displacement.max((position - start).length());
        positions.push(position);
    }
    assert!(saw_ponder, "ponder action should run while wander cools down");
    assert!(events
        .iter()
        .any(|event| event.name == "mind.thought" && event.payload == "wander_started"));
    assert!(events
        .iter()
        .any(|event| event.name == "mind.thought" && event.payload == "pondering_existence"));
    assert!(
        max_displacement > 0.4,
        "agent should wander visibly: {max_displacement}"
    );

    let mut scene_mirror = SceneGraph::new();
    let mirror_id = add_agent(&mut scene_mirror, uuid, start);
    let (mut runtime_mirror, mirror_warnings) = MindRuntime::prepare(&scene_mirror, &root);
    assert!(mirror_warnings.is_empty(), "{mirror_warnings:?}");
    let mut mirror_positions = Vec::new();
    for _ in 0..80 {
        let _ = runtime_mirror.tick(0.1, &mut scene_mirror);
        mirror_positions.push(scene_mirror.get(mirror_id).unwrap().position);
    }
    for (a, b) in positions.iter().zip(mirror_positions.iter()) {
        assert!((*a - *b).length() < 1.0e-6, "wander must be deterministic");
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn wander_with_zero_speed_completes_on_timeout() {
    let root: PathBuf =
        std::env::temp_dir().join(format!("rafmind-wander-timeout-{}", uuid::Uuid::new_v4()));
    let mut profile = sample_profile();
    profile.actions = vec!["foundations/mind/test.rafaction".to_string()];
    let actions = vec![action(
        "wait_wander",
        0.0,
        0.0,
        vec![MindStep::new(MindStepKind::Wander {
            radius: 3.0,
            speed_scale: 0.0,
            arrival_distance: 0.25,
            timeout_seconds: 0.5,
        })],
    )];
    write_documents(&root, &profile, &actions);

    let uuid = uuid::Uuid::from_u128(0x7a11_0000_0000_0000_0000_0000_0000_0002);
    let start = Vec3::new(1.0, 1.5, -1.0);
    let mut scene = SceneGraph::new();
    let agent_id = add_agent(&mut scene, uuid, start);
    let (mut runtime, warnings) = MindRuntime::prepare(&scene, &root);
    assert!(warnings.is_empty(), "{warnings:?}");

    let _ = runtime.tick(0.1, &mut scene);
    assert_eq!(
        runtime.state(uuid).unwrap().action.as_deref(),
        Some("wait_wander")
    );
    for _ in 0..4 {
        let _ = runtime.tick(0.1, &mut scene);
    }
    let view = runtime.state(uuid).unwrap();
    assert!(view.action.is_none(), "wander should complete at timeout");
    let end = scene.get(agent_id).unwrap().position;
    assert!((end - start).length() < 1.0e-5, "zero speed must not move");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn bundled_starter_assets_tick_without_player_and_greet_with_player() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let npc_uuid = uuid::Uuid::from_u128(0x7a11_0000_0000_0000_0000_0000_0000_0011);

    let mut scene = SceneGraph::new();
    let npc_id = add_starter_npc(&mut scene, npc_uuid);
    let start = scene.get(npc_id).unwrap().position;
    let (mut runtime, warnings) = MindRuntime::prepare(&scene, &repo_root);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(runtime.has_active());
    let mut events = Vec::new();
    let mut actions_seen = BTreeSet::new();
    for _ in 0..150 {
        events.extend(runtime.tick(0.1, &mut scene));
        let view = runtime.state(npc_uuid).unwrap();
        assert!(view.focus.is_none());
        if let Some(name) = view.action {
            actions_seen.insert(name);
        }
    }
    assert!(
        actions_seen.contains("wander_ambient")
            || actions_seen.contains("ponder_existential")
            || actions_seen.contains("nervous_fidget"),
        "ambient actions should run without focus: {actions_seen:?}"
    );
    assert!(
        actions_seen.contains("nervous_fidget"),
        "nervous fidget should run without focus: {actions_seen:?}"
    );
    assert!(
        actions_seen.contains("ponder_existential")
            || actions_seen.contains("wander_ambient"),
        "ambient wander or ponder should run without focus: {actions_seen:?}"
    );
    assert!(
        (scene.get(npc_id).unwrap().position - start).length() > 0.2,
        "starter NPC should move without a player"
    );
    assert!(events.iter().any(|event| event.name == "mind.thought"));
    let view = runtime.state(npc_uuid).unwrap();
    assert!(view.weights.get("wonder").copied().unwrap_or(0.0) > 1.0);

    let player_uuid = uuid::Uuid::from_u128(0x7a11_0000_0000_0000_0000_0000_0000_0022);
    let npc_uuid_focus = uuid::Uuid::from_u128(0x7a11_0000_0000_0000_0000_0000_0000_0033);
    let mut focus_scene = SceneGraph::new();
    let _npc_id = add_starter_npc(&mut focus_scene, npc_uuid_focus);
    let player_id = focus_scene.add_root("Player");
    {
        let player = focus_scene.get_mut(player_id).unwrap();
        player.uuid = player_uuid;
        player.position = Vec3::new(0.0, 1.02, 0.0);
        player.tags.push("player".to_string());
    }
    let (mut focus_runtime, focus_warnings) = MindRuntime::prepare(&focus_scene, &repo_root);
    assert!(focus_warnings.is_empty(), "{focus_warnings:?}");
    let mut focus_seen = false;
    let mut approached = false;
    let mut greeted = false;
    for _ in 0..60 {
        for event in focus_runtime.tick(0.1, &mut focus_scene) {
            if event.name == "mind.greet" {
                greeted = true;
            }
        }
        let view = focus_runtime.state(npc_uuid_focus).unwrap();
        if view.focus == Some(player_uuid) {
            focus_seen = true;
        }
        if view.action.as_deref() == Some("approach_focus") {
            approached = true;
        }
    }
    assert!(focus_seen, "starter NPC should perceive the player tag");
    assert!(approached, "starter NPC should approach the player");
    assert!(greeted, "starter NPC should greet the player with mind.greet");
    assert!(
        (focus_scene.get(player_id).unwrap().position - Vec3::new(0.0, 1.02, 0.0)).length() < 1.0e-3,
        "RafMind must not move the player node"
    );
}
