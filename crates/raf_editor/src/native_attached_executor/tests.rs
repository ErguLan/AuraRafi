use super::*;
use glam::Vec3;
use raf_core::project::ProjectType;
use raf_core::scene::Primitive;

fn test_project(name: &str) -> Project {
    let root = std::env::temp_dir().join(format!(
        "raf-runtime-{name}-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&root).unwrap();
    Project::create(name, ProjectType::Game, &root).unwrap()
}

#[test]
fn attached_navigation_commands_route_through_the_editor_surface() {
    assert!(is_navigation_command("navigation.bake"));
    assert!(is_navigation_command("/navigation.info"));
    assert!(is_navigation_command("navigation.debug"));
    assert!(!is_navigation_command("navigation.other"));
    let project = test_project("NavAttached");
    let mut runtime = NativeEditorRuntime::new(crate::editor_layout::EditorLayoutRequest::game([
        1280.0, 720.0,
    ]));
    runtime
        .navigation_mut()
        .set_project_root(Some(project.path.as_path()));
    let mut scene = SceneGraph::new();
    let floor = scene.add_root_with_primitive("Floor", Primitive::Plane);
    scene.get_mut(floor).unwrap().scale = Vec3::new(24.0, 1.0, 24.0);
    let mut request = EngineCommandRequest::new(
        "navigation.bake",
        json!({
            "path": "navigation/main.rafnav",
            "write": true,
            "overwrite": true,
            "cell_size": 0.5,
            "tile_size": 4.0,
        }),
        CommandSource::Mcp,
    );
    request.confirm = true;
    let response = execute_attached_navigation(&request, &mut runtime, &mut scene, 7);
    assert!(response.ok, "{response:?}");
    assert_eq!(response.data["written"], true);
    assert_eq!(response.data["source"], "baked");
    assert_eq!(response.revision, 7);
    assert!(runtime.navigation().runtime().is_baked());

    let info = execute_attached_navigation(
        &EngineCommandRequest::new("navigation.info", json!({}), CommandSource::Cli),
        &mut runtime,
        &mut scene,
        7,
    );
    assert!(info.ok);
    assert_eq!(info.data["baked"], true);
    assert_eq!(info.data["asset_loaded"], true);
    assert_eq!(
        info.data["asset_path"],
        serde_json::json!("navigation/main.rafnav")
    );
    let _ = std::fs::remove_dir_all(&project.path);
}

#[test]
fn agent_harness_project_settings_apply_the_whitelist_and_report_state() {
    let mut project = test_project("Settings");
    let mut scene = SceneGraph::new();
    let camera = scene.add_root_with_primitive("Camera", Primitive::Empty);
    if let Some(node) = scene.get_mut(camera) {
        node.game_camera = Some(raf_core::runtime_config::GameCamera::default());
    }
    let patch = json!({
        "fixed_hz": 30,
        "enable_physics": false,
        "enable_audio": false,
        "active_camera": "Camera",
        "world_streaming_enabled": true,
        "particle_runtime": {"enabled": false, "quality": "high", "max_particles": 2500, "time_scale": 0.5, "wind": [1.0, 0.0, -1.0]},
        "render_profile": "efficient",
    });
    let applied = apply_project_settings_patch(&mut project, &scene, &patch).unwrap();
    assert_eq!(applied["changed"], true);
    assert_eq!(project.settings.runtime.fixed_hz, 30);
    assert!(!project.settings.enable_physics);
    assert!(!project.settings.enable_audio);
    assert!(project.settings.world_streaming_enabled);
    assert_eq!(
        project.settings.runtime.active_camera,
        scene.get(camera).map(|node| node.uuid)
    );
    assert_eq!(project.settings.particle_runtime.max_particles, 2_500);
    assert_eq!(
        project.settings.viewport_resolution,
        raf_core::project::ViewportResolutionMode::Efficient
    );
    let saved = Project::load(&project.path).expect("project settings must persist");
    assert_eq!(saved.settings.runtime.fixed_hz, 30);

    let before = project.settings.runtime.fixed_hz;
    let rejected = apply_project_settings_patch(&mut project, &scene, &json!({"fixed_hz": 240}))
        .expect_err("out-of-range fixed_hz must be rejected");
    assert!(rejected.contains("between 15 and 120"));
    assert_eq!(project.settings.runtime.fixed_hz, before);
    let unknown = apply_project_settings_patch(&mut project, &scene, &json!({"unknown": true}))
        .expect_err("unknown settings must be rejected");
    assert!(unknown.contains("Unsupported project setting"));

    let state = runtime_state_value(&project, &scene, None);
    assert_eq!(state["source"], "none");
    assert_eq!(state["entity_count"], 1);
    assert_eq!(state["active_camera"]["name"], "Camera");
    assert_eq!(state["budget"]["fixed_hz"], 30);
    let _ = std::fs::remove_dir_all(&project.path);
}

#[test]
fn attached_command_confirmation_flag_reaches_parsed_arguments() {
    let mut request = EngineCommandRequest::new(
        "terrain.pages.clear",
        json!({"path": "terrain/terrain.rterrain"}),
        CommandSource::Mcp,
    );
    request.confirm = true;
    let parsed = parsed_attached_command(&request, "terrain.pages.clear".to_string());
    assert_eq!(parsed.arg("confirm"), Some("true"));
    assert_eq!(parsed.structured_arg("confirm"), Some(&json!(true)));
}
