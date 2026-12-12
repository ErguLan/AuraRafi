use super::physics::PhysicsWorld;
use crate::world::RuntimeWorld;
use glam::Vec3;
use raf_core::runtime_config::RuntimePreferences;
use raf_core::scene::{Aabb, ColliderType, Primitive, RigidBodyType, SceneGraph, SceneNodeId};
use raf_script::physics_api::PhysicsEventKind as K;

#[test]
fn physics_dynamic_box_ignores_empty_corner_of_capsule_bounds() {
    let mut scene = SceneGraph::new();
    let character = collider(&mut scene, "Character", Vec3::ZERO);
    let node = scene.get_mut(character).unwrap();
    node.rigid_body.enabled = true;
    node.rigid_body.body_type = RigidBodyType::Dynamic;
    node.rigid_body.is_character = true;
    node.character_controller = Some(raf_core::scene::CharacterController::default());
    let id = collider(&mut scene, "Near miss", Vec3::new(0.44, 0.0, 0.7));
    let node = scene.get_mut(id).unwrap();
    node.scale = Vec3::splat(0.08);
    node.rigid_body.enabled = true;
    node.rigid_body.body_type = RigidBodyType::Dynamic;
    node.rigid_body.damping = 0.0;
    node.rigid_body.velocity = -Vec3::Z * 2.6;
    let mut physics = PhysicsWorld::prepare(&scene).unwrap();
    physics
        .step_with_gravity(&mut scene, 0.1, Vec3::ZERO)
        .unwrap();
    assert!((scene.get(id).unwrap().position.z - 0.44).abs() < 1e-4);
    assert!(physics.impacts().is_empty());
}

#[test]
fn physics_sleeping_body_falls_when_only_a_wall_remains() {
    let mut scene = SceneGraph::new();
    collider(&mut scene, "Wall", Vec3::X);
    let id = collider(&mut scene, "Body", Vec3::ZERO);
    let body = &mut scene.get_mut(id).unwrap().rigid_body;
    body.enabled = true;
    body.body_type = RigidBodyType::Dynamic;
    body.sleeping = true;
    body.sleep_gravity = Vec3::new(0.0, -9.81, 0.0);
    let mut physics = PhysicsWorld::prepare(&scene).unwrap();
    physics.step(&mut scene, 1.0 / 60.0).unwrap();
    assert!(scene.get(id).unwrap().position.y < 0.0);
}

#[test]
fn physics_capsule_pushes_dynamic_bodies_only_in_advanced_mode() {
    for advanced in [false, true] {
        let mut scene = SceneGraph::new();
        let character = collider(&mut scene, "Character", Vec3::ZERO);
        let node = scene.get_mut(character).unwrap();
        node.rigid_body.enabled = true;
        node.rigid_body.body_type = RigidBodyType::Dynamic;
        node.rigid_body.is_character = true;
        let mut controller = raf_core::scene::CharacterController::default();
        controller.state.desired_velocity = Vec3::X * 6.0;
        node.character_controller = Some(controller);
        let prop = collider(&mut scene, "Pushable", Vec3::X * 1.2);
        let node = scene.get_mut(prop).unwrap();
        node.rigid_body.enabled = true;
        node.rigid_body.body_type = RigidBodyType::Dynamic;
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        physics
            .step_with_settings(&mut scene, 0.1, Vec3::ZERO, advanced)
            .unwrap();
        let speed = scene.get(prop).unwrap().rigid_body.velocity.x;
        assert_eq!(speed > 0.0, advanced, "mode={advanced}, push speed={speed}");
    }
}

#[test]
fn physics_material_applies_bounce_friction_and_reports_impact() {
    let mut scene = SceneGraph::new();
    let floor = collider(&mut scene, "Rough floor", Vec3::ZERO);
    let floor = scene.get_mut(floor).unwrap();
    floor.scale = Vec3::new(8.0, 1.0, 8.0);
    floor.rigid_body.friction = 1.0;
    let id = collider(&mut scene, "Bouncing block", Vec3::Y * 1.25);
    let body = &mut scene.get_mut(id).unwrap().rigid_body;
    body.enabled = true;
    body.body_type = RigidBodyType::Dynamic;
    body.use_gravity = false;
    body.damping = 0.0;
    body.velocity = Vec3::new(2.0, -6.0, 0.0);
    body.friction = 1.0;
    body.restitution = 0.75;
    let mut physics = PhysicsWorld::prepare(&scene).unwrap();
    physics.step(&mut scene, 0.1).unwrap();
    let body = &scene.get(id).unwrap().rigid_body;
    assert!(body.velocity.y > 4.4, "{:?}", body.velocity);
    assert!(body.velocity.x < 1.9, "{:?}", body.velocity);
    assert!(physics
        .impacts()
        .iter()
        .any(|hit| hit.normal.y > 0.99 && hit.normal_impulse > 9.0));
}

#[test]
fn physics_compound_supports_parent_and_applies_angular_impulse() {
    let mut scene = SceneGraph::new();
    let floor = collider(&mut scene, "Floor", Vec3::ZERO);
    scene.get_mut(floor).unwrap().scale = Vec3::new(8.0, 1.0, 8.0);
    let owner = scene.add_root("Mass");
    let uuid = scene.get(owner).unwrap().uuid;
    let body = scene.get_mut(owner).unwrap();
    body.position.y = 4.0;
    body.rigid_body.enabled = true;
    body.rigid_body.body_type = RigidBodyType::Dynamic;
    let child = scene.add_child_with_primitive(owner, "Attached shape", Primitive::Cube);
    let node = scene.get_mut(child).unwrap();
    node.collider.collider_type = ColliderType::Aabb;
    node.collider.aabb = Aabb {
        min: Vec3::splat(-0.5),
        max: Vec3::splat(0.5),
    };
    node.collider.body_owner = Some(uuid);
    let mut physics = PhysicsWorld::prepare(&scene).unwrap();
    for _ in 0..90 {
        physics.step(&mut scene, 1.0 / 60.0).unwrap();
    }
    assert!((scene.get(owner).unwrap().position.y - 1.0).abs() < 0.001);
    scene.get_mut(owner).unwrap().rigid_body.angular_impulse = Vec3::Y * 0.5;
    physics.step(&mut scene, 1.0 / 60.0).unwrap();
    assert!(scene.get(owner).unwrap().rotation.y.abs() > 0.1);
}

#[test]
fn physics_swept_sensor_respects_layers() {
    let mut scene = SceneGraph::new();
    let sensor = collider(&mut scene, "Thin sensor", Vec3::ZERO);
    let runner = collider(&mut scene, "Fast body", -Vec3::X * 5.0);
    let node = scene.get_mut(sensor).unwrap();
    node.scale.x = 0.01;
    node.rigid_body.enabled = true;
    node.rigid_body.is_trigger = true;
    node.collider.collision_layer = 2;
    let node = scene.get_mut(runner).unwrap();
    node.rigid_body.enabled = true;
    node.rigid_body.body_type = RigidBodyType::Dynamic;
    node.rigid_body.use_gravity = false;
    node.rigid_body.damping = 0.0;
    node.rigid_body.velocity = Vec3::X * 100.0;
    node.collider.collision_mask = 1;
    let mut physics = PhysicsWorld::prepare(&scene).unwrap();
    physics.step(&mut scene, 0.1).unwrap();
    assert!(physics.events().is_empty());

    let node = scene.get_mut(runner).unwrap();
    node.position.x = -5.0;
    node.collider.collision_mask = 2;
    physics.step(&mut scene, 0.1).unwrap();
    let events: Vec<_> = physics.events().iter().map(|event| event.kind).collect();
    assert_eq!(
        events,
        vec![
            K::TriggerEnter,
            K::TriggerEnter,
            K::TriggerExit,
            K::TriggerExit
        ]
    );
}

fn collider(scene: &mut SceneGraph, name: &str, position: Vec3) -> SceneNodeId {
    let id = scene.add_root_with_primitive(name, Primitive::Cube);
    let node = scene.get_mut(id).unwrap();
    node.position = position;
    node.collider.collider_type = ColliderType::Aabb;
    node.collider.aabb = Aabb {
        min: Vec3::splat(-0.5),
        max: Vec3::splat(0.5),
    };
    id
}
#[test]
fn physics_trigger_lifecycle_roster_and_removed_identity() {
    let mut scene = SceneGraph::new();
    let mut physics = PhysicsWorld::prepare(&scene).unwrap();
    let zone = collider(&mut scene, "Zone", Vec3::ZERO);
    let other = collider(&mut scene, "Other", Vec3::ZERO);
    let body = &mut scene.get_mut(zone).unwrap().rigid_body;
    body.enabled = true;
    body.is_trigger = true;
    physics.step(&mut scene, 1.0 / 60.0).unwrap();
    assert_eq!(physics.events().len(), 2);
    assert!(physics.events().iter().all(|e| e.kind == K::TriggerEnter));
    physics.step(&mut scene, 1.0 / 60.0).unwrap();
    assert!(physics.events().iter().all(|e| e.kind == K::TriggerStay));
    let uuid = scene.get(other).unwrap().uuid;
    scene.remove_node(other);
    let replacement = collider(&mut scene, "Replacement", Vec3::splat(10.0));
    assert_ne!(uuid, scene.get(replacement).unwrap().uuid);
    physics.step(&mut scene, 1.0 / 60.0).unwrap();
    assert_eq!(physics.events().len(), 2);
    assert!(physics.events().iter().all(|e| e.kind == K::TriggerExit));
    assert!(physics.events().iter().any(|e| e.other == uuid));
    physics.step(&mut scene, 1.0 / 60.0).unwrap();
    assert!(physics.events().is_empty());
}
#[test]
fn physics_sweep_floor_parented_motion_and_initial_penetration() {
    let mut scene = SceneGraph::new();
    collider(&mut scene, "Floor", Vec3::ZERO);
    let id = collider(&mut scene, "Body", Vec3::Y * 2.0);
    let body = &mut scene.get_mut(id).unwrap().rigid_body;
    body.enabled = true;
    body.body_type = RigidBodyType::Dynamic;
    body.use_gravity = false;
    body.damping = 0.0;
    body.velocity = -Vec3::Y * 100.0;
    let mut physics = PhysicsWorld::prepare(&scene).unwrap();
    physics.step(&mut scene, 0.05).unwrap();
    assert!((scene.get(id).unwrap().position.y - 1.0).abs() < 1e-5);
    assert_eq!(scene.get(id).unwrap().rigid_body.velocity.y, 0.0);
    assert!(physics.events().iter().any(|e| e.kind == K::CollisionEnter));
    scene.get_mut(id).unwrap().position.y = 0.75;
    physics.step(&mut scene, 0.05).unwrap();
    assert!((scene.get(id).unwrap().position.y - 1.0).abs() < 1e-5);
    let parent = scene.add_root("Parent");
    scene.get_mut(parent).unwrap().scale = Vec3::splat(2.0);
    let moving = scene.add_child(parent, "Kinematic");
    let body = &mut scene.get_mut(moving).unwrap().rigid_body;
    body.enabled = true;
    body.body_type = RigidBodyType::Kinematic;
    body.velocity = Vec3::X * 4.0;
    physics.step(&mut scene, 0.25).unwrap();
    assert!((scene.world_matrix(moving).transform_point3(Vec3::ZERO).x - 1.0).abs() < 1e-5);
}
#[test]
fn dynamic_body_passes_through_an_enabled_static_trigger() {
    let mut scene = SceneGraph::new();
    let zone = collider(&mut scene, "Zone", Vec3::ZERO);
    let trigger = &mut scene.get_mut(zone).unwrap().rigid_body;
    trigger.enabled = true;
    trigger.body_type = RigidBodyType::Static;
    trigger.is_trigger = true;

    let id = collider(&mut scene, "Body", Vec3::Y * 3.0);
    let body = &mut scene.get_mut(id).unwrap().rigid_body;
    body.enabled = true;
    body.body_type = RigidBodyType::Dynamic;
    body.use_gravity = true;
    body.damping = 0.0;

    let mut physics = PhysicsWorld::prepare(&scene).unwrap();
    for _ in 0..120 {
        physics.step(&mut scene, 1.0 / 60.0).unwrap();
    }
    assert!(
        scene.get(id).unwrap().position.y < -5.0,
        "a dynamic body must not rest on an enabled static trigger"
    );
}

#[test]
fn physics_many_real_contacts_are_not_limited_to_128() {
    let mut scene = SceneGraph::new();
    for index in 0..18 {
        let id = collider(&mut scene, &format!("Zone{index}"), Vec3::ZERO);
        let body = &mut scene.get_mut(id).unwrap().rigid_body;
        body.enabled = true;
        body.is_trigger = true;
    }
    let mut physics = PhysicsWorld::prepare(&scene).unwrap();
    physics.step(&mut scene, 0.02).unwrap();
    assert_eq!(physics.events().len(), 18 * 17);
}

#[test]
fn physics_sparse_scene_exceeds_old_pair_product_limit() {
    let mut scene = SceneGraph::new();
    for i in 0..500 {
        collider(
            &mut scene,
            &format!("Wall{i}"),
            Vec3::new(i as f32 * 5.0, -10.0, 0.0),
        );
    }
    for i in 0..10 {
        let id = collider(
            &mut scene,
            &format!("Moving{i}"),
            Vec3::new(i as f32 * 5.0, 5.0, 0.0),
        );
        let body = &mut scene.get_mut(id).unwrap().rigid_body;
        body.enabled = true;
        body.body_type = RigidBodyType::Dynamic;
    }
    let mut physics = PhysicsWorld::prepare(&scene).unwrap();
    let start = std::time::Instant::now();
    for _ in 0..120 {
        physics.step(&mut scene, 1.0 / 60.0).unwrap();
    }
    let metrics = physics.spatial_metrics();
    assert_eq!(metrics.builds, 1, "{metrics:?}");
    assert!(metrics.visited < 500 * 10 * 120, "{metrics:?}");
    eprintln!(
        "500 fixed + 10 moving: 120 ticks in {:?}; {metrics:?}",
        start.elapsed()
    );
}

#[test]
fn physics_falls_inside_rotated_platform_broadphase_without_false_support() {
    let mut scene = SceneGraph::new();
    let platform = collider(&mut scene, "Ramp", Vec3::ZERO);
    let node = scene.get_mut(platform).unwrap();
    node.scale = Vec3::new(8.0, 0.2, 4.0);
    node.rotation.z = 30.0;
    let id = collider(&mut scene, "Player", Vec3::Y * 1.5);
    let body = &mut scene.get_mut(id).unwrap().rigid_body;
    body.enabled = true;
    body.body_type = RigidBodyType::Dynamic;
    body.use_gravity = false;
    body.damping = 0.0;
    body.velocity = -Vec3::Y * 2.0;
    let mut physics = PhysicsWorld::prepare(&scene).unwrap();
    physics.step(&mut scene, 0.1).unwrap();
    assert!((scene.get(id).unwrap().position.y - 1.3).abs() < 1e-4);
    assert!(physics.events().is_empty());
}

#[test]
fn physics_basic_mode_leaves_objects_fixed_and_simulates_character() {
    let mut scene = SceneGraph::new();
    let ordinary = collider(&mut scene, "Object", Vec3::Y * 10.0);
    let character = collider(&mut scene, "Character", Vec3::new(10.0, 10.0, 0.0));
    for id in [ordinary, character] {
        let body = &mut scene.get_mut(id).unwrap().rigid_body;
        body.enabled = true;
        body.body_type = RigidBodyType::Dynamic;
    }
    scene.get_mut(character).unwrap().rigid_body.is_character = true;
    let mut physics = PhysicsWorld::prepare(&scene).unwrap();
    physics
        .step_with_settings(&mut scene, 0.1, Vec3::new(0.0, -9.81, 0.0), false)
        .unwrap();
    assert_eq!(scene.get(ordinary).unwrap().position.y, 10.0);
    assert!(scene.get(character).unwrap().position.y < 10.0);
}

#[test]
fn physics_character_leaves_edge_and_falls_into_void() {
    let mut scene = SceneGraph::new();
    collider(&mut scene, "Platform", Vec3::ZERO);
    let id = collider(&mut scene, "Character", Vec3::Y);
    let body = &mut scene.get_mut(id).unwrap().rigid_body;
    body.enabled = true;
    body.body_type = RigidBodyType::Dynamic;
    body.is_character = true;
    body.use_gravity = true;
    body.damping = 0.0;
    body.velocity = Vec3::X * 3.0;
    let mut physics = PhysicsWorld::prepare(&scene).unwrap();
    for _ in 0..120 {
        physics
            .step_with_settings(&mut scene, 1.0 / 60.0, Vec3::new(0.0, -9.81, 0.0), false)
            .unwrap();
    }
    let node = scene.get(id).unwrap();
    assert!(node.position.x > 5.0, "horizontal movement should continue");
    assert!(
        node.position.y < -3.0,
        "body should fall after leaving the platform"
    );
    assert!(node.rigid_body.velocity.y < 0.0);
}

#[test]
fn terrain_dynamic_box_lands_on_the_surface() {
    let mut scene = SceneGraph::new();
    let id = collider(&mut scene, "Falling box", Vec3::Y * 4.0);
    let body = &mut scene.get_mut(id).unwrap().rigid_body;
    body.enabled = true;
    body.body_type = RigidBodyType::Dynamic;
    body.use_gravity = true;
    body.damping = 0.0;
    body.friction = 0.8;
    let terrain = TerrainTestPlane {
        base: 0.0,
        slope_x: 0.0,
        slope_z: 0.0,
        friction: 0.8,
    };
    let mut physics = PhysicsWorld::prepare(&scene).unwrap();
    for _ in 0..240 {
        physics
            .step_with_terrain(
                &mut scene,
                1.0 / 60.0,
                Vec3::new(0.0, -9.81, 0.0),
                true,
                Some(&terrain),
            )
            .unwrap();
    }
    let node = scene.get(id).unwrap();
    assert!(
        (node.position.y - 0.5).abs() < 0.05,
        "box should rest with its bottom on the terrain: {}",
        node.position.y
    );
    assert!(node.rigid_body.velocity.y.abs() < 0.25);
}

#[test]
fn terrain_dynamic_box_slides_downhill_on_a_steep_slope() {
    let mut scene = SceneGraph::new();
    let id = collider(&mut scene, "Sliding box", Vec3::new(0.0, 1.0, 0.0));
    let body = &mut scene.get_mut(id).unwrap().rigid_body;
    body.enabled = true;
    body.body_type = RigidBodyType::Dynamic;
    body.use_gravity = true;
    body.damping = 0.0;
    body.friction = 0.2;
    let terrain = TerrainTestPlane {
        base: 0.0,
        slope_x: 55.0f32.to_radians().tan(),
        slope_z: 0.0,
        friction: 0.2,
    };
    let mut physics = PhysicsWorld::prepare(&scene).unwrap();
    for _ in 0..180 {
        physics
            .step_with_terrain(
                &mut scene,
                1.0 / 60.0,
                Vec3::new(0.0, -9.81, 0.0),
                true,
                Some(&terrain),
            )
            .unwrap();
    }
    let node = scene.get(id).unwrap();
    assert!(
        node.rigid_body.velocity.x < -0.1,
        "downhill velocity {}",
        node.rigid_body.velocity.x
    );
    assert!(
        node.position.x < -0.05,
        "downhill displacement {}",
        node.position.x
    );
}

fn vehicle_test_scene() -> (SceneGraph, SceneNodeId) {
    let mut scene = SceneGraph::new();
    let floor = collider(&mut scene, "Floor", Vec3::new(0.0, -0.5, 0.0));
    let floor_node = scene.get_mut(floor).unwrap();
    floor_node.scale = Vec3::new(40.0, 1.0, 40.0);
    floor_node.uuid = uuid::Uuid::from_u128(1);
    // Deliberately not named or tagged "vehicle".
    let car = scene.add_root("Chassis");
    let node = scene.get_mut(car).unwrap();
    node.uuid = uuid::Uuid::from_u128(2);
    node.position = Vec3::new(0.0, 0.45, 0.0);
    node.rigid_body.enabled = true;
    node.rigid_body.body_type = RigidBodyType::Dynamic;
    node.rigid_body.mass = 1_200.0;
    node.rigid_body.damping = 0.0;
    node.vehicle = Some(raf_core::scene::joint::VehicleConfig::default());
    (scene, car)
}

fn vehicle_runtime_settings() -> raf_core::project::ProjectSettings {
    let mut settings = raf_core::project::ProjectSettings {
        enable_physics: true,
        enable_audio: false,
        ..Default::default()
    };
    settings.runtime.advanced_physics = true;
    settings.runtime.fixed_hz = 60;
    settings
        .runtime
        .input_actions
        .push(raf_core::runtime_config::RuntimeInputAction {
            name: "wheeled.throttle".into(),
            keys: vec!["w".into()],
        });
    settings
}

fn make_vehicle_world(
    scene: SceneGraph,
    settings: raf_core::project::ProjectSettings,
) -> (RuntimeWorld, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!("raf-vehicle-runtime-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let world = RuntimeWorld::prepare(
        uuid::Uuid::new_v4(),
        scene,
        &root,
        settings,
        RuntimePreferences {
            hot_reload: false,
            script_budget_ms: 100,
            ..Default::default()
        },
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        |_| {},
    )
    .unwrap_or_else(|errors| panic!("{errors:?}"));
    (world, root)
}

#[test]
fn physics_vehicle_action_mapping_never_guesses_keys() {
    let mapped = crate::physics::vehicle_controls_from_input;
    let mut input = raf_script::InputSnapshot::default();
    assert!(mapped(&input).is_zero());

    // A raw WASD key is not a vehicle binding by itself.
    input.keys_held.push("w".into());
    assert!(mapped(&input).is_zero());

    input.keys_held.push("action:wheeled.throttle".into());
    let controls = mapped(&input);
    assert_eq!(controls.throttle, 1.0);
    assert_eq!(controls.steer, 0.0);

    input.axes.insert("wheeled.steer".into(), -0.4);
    input.keys_held.push("action:wheeled.brake".into());
    input.keys_held.push("action:wheeled.handbrake".into());
    let controls = mapped(&input);
    assert_eq!(controls.steer, -0.4);
    assert_eq!(controls.brake, 1.0);
    assert_eq!(controls.handbrake, 1.0);

    // Analog values are clamped to their documented ranges.
    input = raf_script::InputSnapshot::default();
    input.axes.insert("wheeled.throttle".into(), 4.0);
    input.axes.insert("wheeled.steer".into(), 9.0);
    let controls = mapped(&input);
    assert_eq!(controls.throttle, 1.0);
    assert_eq!(controls.steer, 1.0);

    // Digital steering only responds to the explicit left/right actions.
    input = raf_script::InputSnapshot::default();
    input.keys_held.push("action:wheeled.steer_left".into());
    assert_eq!(mapped(&input).steer, -1.0);
    input.keys_held.clear();
    input.keys_held.push("action:wheeled.steer_right".into());
    assert_eq!(mapped(&input).steer, 1.0);
}

#[test]
fn physics_vehicle_auto_step_is_deterministic_and_exposes_telemetry() {
    let run = || {
        let (scene, car) = vehicle_test_scene();
        let (mut world, root) = make_vehicle_world(scene, vehicle_runtime_settings());
        world.start();
        let input = raf_script::InputSnapshot {
            keys_held: vec!["w".into()],
            ..Default::default()
        };
        assert!(world.advance_fixed(45, &input));
        let node = world.scene.get(car).expect("live chassis");
        let result = (
            node.position,
            node.rotation,
            node.rigid_body.velocity,
            node.rigid_body.angular_velocity,
            world.vehicle_telemetry().to_vec(),
        );
        drop(world);
        let _ = std::fs::remove_dir_all(root);
        result
    };
    let first = run();
    let second = run();
    assert_eq!(first.0, second.0);
    assert_eq!(first.1, second.1);
    assert_eq!(first.2, second.2);
    assert_eq!(first.3, second.3);
    assert_eq!(first.4, second.4);

    let telemetry = &first.4;
    assert_eq!(telemetry.len(), 1);
    let vehicle = telemetry[0];
    assert!(vehicle.valid, "{vehicle:?}");
    assert!(vehicle.is_finite());
    assert_eq!(vehicle.mass, 1_200.0);
    assert_eq!(vehicle.wheel_count, 4);
    assert!(vehicle.forward_speed.abs() > 0.1, "{vehicle:?}");
    assert!(vehicle.engine_rpm >= 800.0, "{vehicle:?}");
    assert!(vehicle.contact_count() > 0, "{vehicle:?}");
    assert!(
        first.2.z.abs() > 0.01,
        "vehicle did not move: {:?}",
        first.2
    );
}

#[test]
fn physics_vehicle_without_positive_mass_reports_telemetry_issue() {
    let (scene, car) = vehicle_test_scene();
    let (mut world, root) = make_vehicle_world(scene, vehicle_runtime_settings());
    world.start();
    world.scene.get_mut(car).unwrap().rigid_body.mass = 0.0;
    world.advance_fixed(1, &raf_script::InputSnapshot::default());
    let telemetry = world.vehicle_telemetry();
    assert_eq!(telemetry.len(), 1);
    assert!(!telemetry[0].valid);
    assert_eq!(
        telemetry[0].issue,
        Some(raf_core::scene::vehicle::VehicleIssue::InvalidMass)
    );
    assert_eq!(telemetry[0].mass, 0.0);
    drop(world);
    let _ = std::fs::remove_dir_all(root);
}

struct TerrainTestPlane {
    base: f32,
    slope_x: f32,
    slope_z: f32,
    friction: f32,
}

impl crate::terrain::TerrainQuery for TerrainTestPlane {
    fn sample_at(&self, x: f32, z: f32) -> Option<crate::terrain::TerrainSample> {
        let height = self.base + self.slope_x * x + self.slope_z * z;
        let normal = Vec3::new(-self.slope_x, 1.0, -self.slope_z).normalize();
        Some(crate::terrain::TerrainSample {
            height_m: height,
            normal,
            slope_degrees: normal.y.clamp(-1.0, 1.0).acos().to_degrees(),
            node: uuid::Uuid::nil(),
            chunk: raf_core::terrain::ChunkCoord::new(0, 0),
            lod: 0,
            layer_index: 0,
            layer_friction: self.friction,
            layer_restitution: 0.0,
        })
    }
}
