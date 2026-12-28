use super::*;

#[test]
fn project_settings_surface_orders_game_sections_and_links_lighting() {
    let surface = build_project_settings_surface(
        StudioUiPalette::IndustrialDark,
        &Project {
            id: uuid::Uuid::new_v4(),
            name: "Demo".to_string(),
            project_type: raf_core::project::ProjectType::Game,
            path: std::path::PathBuf::from("."),
            created_at: chrono::Utc::now(),
            modified_at: chrono::Utc::now(),
            engine_version: "0.9.0".to_string(),
            settings: Default::default(),
        },
        false,
        &ProjectSettingsTerrainState::default(),
        &[],
    );
    let scroll = &surface.root.children[1];
    let ids = scroll
        .children
        .iter()
        .map(|node| node.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        vec![
            "project-settings.overview",
            "project-settings.layout",
            "project-settings.saving",
            "project-settings.editor-view",
            "project-settings.game-camera",
            "project-settings.graphics",
            "project-settings.runtime",
            "project-settings.lighting",
            "project-settings.terrain",
            "project-settings.progress",
            "project-settings.scripting",
        ]
    );
    assert!(surface
        .root
        .find("project-settings.default-view.project-settings.default-view.2d")
        .is_some());
    assert!(surface
        .root
        .find("project-settings.default-view.project-settings.default-view.3d")
        .is_some());
    assert!(surface
        .root
        .find("project-settings.runtime-fps-limit.control")
        .is_some());
    assert!(surface
        .root
        .find("project-settings.open-lighting")
        .is_some());
}

#[test]
fn project_settings_cards_are_bounded_and_toggles_use_checkboxes() {
    let project = Project {
        id: uuid::Uuid::new_v4(),
        name: "Demo".to_string(),
        project_type: raf_core::project::ProjectType::Game,
        path: std::path::PathBuf::from("."),
        created_at: chrono::Utc::now(),
        modified_at: chrono::Utc::now(),
        engine_version: "0.9.0".to_string(),
        settings: Default::default(),
    };
    let surface = build_project_settings_surface(
        StudioUiPalette::IndustrialDark,
        &project,
        true,
        &ProjectSettingsTerrainState::default(),
        &[],
    );

    let overview = surface
        .root
        .find("project-settings.overview")
        .expect("overview section");
    assert_eq!(overview.layout.basis[0], CONTENT_WIDTH);
    assert_eq!(overview.layout.width_mode, UiSizeMode::Fixed);
    assert!(surface
        .root
        .find("project-settings.geometry-detail.control")
        .is_some());
    assert!(surface
        .root
        .find("project-settings.geometry-detail-description")
        .is_some());

    let toggle = surface
        .root
        .find("project-settings.show-hierarchy.control")
        .and_then(|node| node.control.toggle())
        .expect("project checkbox");
    assert_eq!(toggle.presentation, UiTogglePresentation::Checkbox);
    assert_eq!(
        surface
            .root
            .find("project-settings.show-hierarchy.control")
            .and_then(|node| node.accessibility_label_key.as_deref()),
        Some("app.show_hierarchy_panel")
    );
}

#[test]
fn the_game_camera_section_lists_readable_camera_options() {
    let mut scene = raf_core::scene::SceneGraph::new();
    let id = scene.add_root("Player Camera");
    scene.get_mut(id).unwrap().game_camera = Some(raf_core::runtime_config::GameCamera::two_d());
    let uuid = scene.get(id).unwrap().uuid;
    let mut project = Project {
        id: uuid::Uuid::new_v4(),
        name: "Demo".to_string(),
        project_type: raf_core::project::ProjectType::Game,
        path: std::path::PathBuf::from("."),
        created_at: chrono::Utc::now(),
        modified_at: chrono::Utc::now(),
        engine_version: "0.9.0".to_string(),
        settings: Default::default(),
    };
    project.settings.runtime.view_mode = RuntimeViewMode::TwoD;
    project.settings.runtime.active_camera = Some(uuid);
    let cameras = project_camera_options(&scene);
    assert_eq!(cameras.len(), 1);
    assert_eq!(cameras[0].name, "Player Camera");
    assert!(cameras[0].orthographic);

    let surface = build_project_settings_surface(
        StudioUiPalette::IndustrialDark,
        &project,
        true,
        &ProjectSettingsTerrainState::default(),
        &cameras,
    );
    assert!(surface.root.find("project-settings.game-camera").is_some());
    assert!(surface
        .root
        .find(&format!("project-settings.game-camera.option.{uuid}"))
        .is_some());
    assert!(surface
        .root
        .find("project-settings.game-view.project-settings.game-view.2d")
        .is_some());
    assert!(surface
        .root
        .find("project-settings.runtime-active_camera")
        .is_none());
}
