use super::runtime::{camera_section, material_section, surface_section, terrain_section};
use super::*;
use raf_core::project::ProjectType;
use raf_core::scene::SceneGraph;

fn find_node<'a>(node: &'a UiNode, id: &str) -> Option<&'a UiNode> {
    if node.id == id {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|candidate| find_node(candidate, id))
}

#[test]
fn surface_inspector_exposes_render_controls() {
    let mut scene = SceneGraph::new();
    let part = scene.add_root_with_primitive("Part", Primitive::Cube);
    {
        let node = scene.get_mut(part).unwrap();
        node.surface.unlit = true;
        node.surface.double_sided = true;
        node.surface.texture_tiling = [2.0, 3.0];
        node.pivot = raf_core::scene::PivotMode::Base;
    }
    let section = surface_section(
        StudioUiPalette::IndustrialDark,
        part,
        scene.get(part).unwrap(),
    );

    assert!(find_node(&section, "inspector.surface.unlit").is_some());
    assert!(find_node(&section, "inspector.surface.double_sided").is_some());
    assert!(find_node(&section, "inspector.surface.tiling.x.plus").is_some());
    assert!(find_node(&section, "inspector.surface.tiling.y.minus").is_some());
    let pivot = find_node(&section, "inspector.surface.pivot.base").unwrap();
    assert_eq!(
        pivot.event_handlers[0].action,
        raf_ui::UiAction::Command {
            name: format!("inspector.pivot:base:{}", part.0)
        }
    );
    assert_eq!(pivot.accessibility_selected, Some(true));
    let tiling = find_node(&section, "inspector.surface.tiling.x.plus").unwrap();
    assert!(matches!(
        &tiling.event_handlers[0].action,
        raf_ui::UiAction::Command { name }
            if name.starts_with("inspector.range:inspector.surface.tiling.x:")
    ));
}

#[test]
fn terrain_inspector_exposes_attach_remove_and_json_commit() {
    let mut scene = SceneGraph::new();
    let part = scene.add_root_with_primitive("Ground", Primitive::Cube);
    let section = terrain_section(
        StudioUiPalette::IndustrialDark,
        part,
        scene.get(part).unwrap(),
    );

    let attach = find_node(&section, "inspector.terrain.attach").unwrap();
    assert!(matches!(
        &attach.event_handlers[0].action,
        raf_ui::UiAction::Command { name }
            if name == &format!("inspector.terrain.attach:{}", part.0)
    ));
    let remove = find_node(&section, "inspector.terrain.remove").unwrap();
    assert!(matches!(
        &remove.event_handlers[0].action,
        raf_ui::UiAction::Command { name }
            if name == &format!("inspector.terrain.remove:{}", part.0)
    ));
    let json = find_node(&section, "inspector.terrain.json").unwrap();
    assert!(json.focusable);
    let config = json.control.text_input().expect("terrain JSON input");
    assert_eq!(
        config.submit_command.as_deref(),
        Some("inspector.terrain.commit")
    );
    assert!(find_node(&section, "inspector.terrain.status").is_some());
    assert!(find_node(&section, "inspector.metadata.app.terrain_asset").is_none());

    scene.get_mut(part).unwrap().terrain = Some(raf_core::terrain::TerrainComponent::new(
        raf_core::terrain::TerrainAssetRef::new("terrain/hills.rterrain"),
    ));
    let section = terrain_section(
        StudioUiPalette::IndustrialDark,
        part,
        scene.get(part).unwrap(),
    );
    assert!(
        find_node(&section, "inspector.metadata.app.terrain_asset").is_some(),
        "the attached asset path must be visible"
    );
}

#[test]
fn camera_inspector_exposes_only_authored_component_controls() {
    let mut scene = SceneGraph::new();
    let part = scene.add_root_with_primitive("Part", Primitive::Cube);
    let section = camera_section(StudioUiPalette::IndustrialDark, scene.get(part).unwrap());
    assert!(find_node(&section, "inspector.camera.enabled").is_some());
    assert!(find_node(&section, "inspector.camera.startup").is_none());
    assert!(scene.get(part).unwrap().game_camera.is_none());
    scene.get_mut(part).unwrap().game_camera =
        Some(raf_core::runtime_config::GameCamera::default());
    let section = camera_section(StudioUiPalette::IndustrialDark, scene.get(part).unwrap());
    for field in ["fov_degrees", "near", "far", "ortho_scale"] {
        let input = find_node(&section, &format!("inspector.camera.{field}.text")).unwrap();
        assert!(input.focusable);
        assert_eq!(input.kind, UiNodeKind::TextInput);
        let config = input.control.text_input().expect("camera lens input");
        assert_eq!(
            config.submit_command.as_deref(),
            Some(format!("inspector.camera.commit:{field}").as_str())
        );
    }
    assert!(find_node(&section, "inspector.camera.startup").is_some());
    assert_eq!(scene.get(part).unwrap().primitive, Primitive::Cube);
}

#[test]
fn material_inspector_exposes_attach_remove_and_json_commit() {
    let mut scene = SceneGraph::new();
    let part = scene.add_root_with_primitive("Coated", Primitive::Cube);
    let section = material_section(
        StudioUiPalette::IndustrialDark,
        part,
        scene.get(part).unwrap(),
        &[],
        None,
        None,
    );

    let attach = find_node(&section, "inspector.material.attach").unwrap();
    assert_eq!(
        attach.event_handlers[0].action,
        raf_ui::UiAction::Command {
            name: format!("inspector.material.attach:{}", part.0)
        }
    );
    let remove = find_node(&section, "inspector.material.remove").unwrap();
    assert_eq!(
        remove.event_handlers[0].action,
        raf_ui::UiAction::Command {
            name: format!("inspector.material.remove:{}", part.0)
        }
    );
    let input = find_node(&section, "inspector.material.json").unwrap();
    assert_eq!(input.kind, UiNodeKind::TextInput);
    assert!(input.focusable);
    assert_eq!(
        input
            .control
            .text_input()
            .expect("material JSON input")
            .submit_command
            .as_deref(),
        Some("inspector.material.commit")
    );
    assert!(find_node(&section, "inspector.material.status").is_some());
    assert!(find_node(&section, "inspector.metadata.app.material_metallic").is_none());

    scene.get_mut(part).unwrap().material = Some(raf_core::scene::MaterialRef::inline(
        raf_core::scene::MaterialAsset {
            metallic: 0.75,
            roughness: 0.15,
            alpha_mode: raf_core::scene::MaterialAlphaMode::Mask,
            ..raf_core::scene::MaterialAsset::default()
        },
    ));
    let section = material_section(
        StudioUiPalette::IndustrialDark,
        part,
        scene.get(part).unwrap(),
        &[],
        None,
        None,
    );
    let metallic = find_node(&section, "inspector.material.factor.metallic.value").unwrap();
    assert_eq!(metallic.text_value.as_deref(), Some("0.75"));
    assert!(find_node(&section, "inspector.material.factor.roughness").is_some());
    assert!(find_node(&section, "inspector.material.factor.reflectance").is_some());
    assert!(find_node(&section, "inspector.material.look.glass").is_some());
    assert!(find_node(&section, "inspector.metadata.app.material_alpha_mode").is_some());
    assert!(find_node(&section, "inspector.material.preview.swatch").is_some());
    assert!(find_node(&section, "inspector.material.document.text").is_some());
    assert!(find_node(&section, "inspector.material.load").is_some());
    assert!(find_node(&section, "inspector.material.save").is_some());
    assert!(find_node(&section, "inspector.material.detach-document").is_some());
    assert!(find_node(&section, "inspector.material.texture.base_color.trigger").is_some());
    assert!(find_node(&section, "inspector.material.texture.occlusion.trigger").is_some());
    let source = find_node(&section, "inspector.metadata.app.material_source.value").unwrap();
    assert_eq!(
        source.text_key.as_deref(),
        Some("app.material_source_inline")
    );
}

#[test]
fn material_inspector_reports_document_source_and_document_picker() {
    let mut scene = SceneGraph::new();
    let part = scene.add_root_with_primitive("Shared", Primitive::Cube);
    scene.get_mut(part).unwrap().material = Some(raf_core::scene::MaterialRef {
        path: Some("materials/steel.rafmat".to_string()),
        asset: raf_core::scene::MaterialAsset::default(),
    });
    let resolution = MaterialSectionResolution {
        asset: raf_core::scene::MaterialAsset {
            metallic: 0.9,
            roughness: 0.25,
            ..raf_core::scene::MaterialAsset::default()
        },
        source: MaterialSourceView::Document,
        document: Some("materials/steel.rafmat".to_string()),
        diagnostic: None,
    };
    let assets = vec![
        "materials/steel.rafmat".to_string(),
        "materials/other.rafmat".to_string(),
        "materials/readme.txt".to_string(),
        "../escape.rafmat".to_string(),
        "textures/wall.png".to_string(),
    ];
    let section = material_section(
        StudioUiPalette::IndustrialDark,
        part,
        scene.get(part).unwrap(),
        &assets,
        Some(&resolution),
        Some(InspectorDropdown::MaterialDocument),
    );

    let source = find_node(&section, "inspector.metadata.app.material_source.value").unwrap();
    assert_eq!(
        source.text_key.as_deref(),
        Some("app.material_source_document")
    );
    let document = find_node(
        &section,
        "inspector.metadata.app.material_document_path.value",
    )
    .unwrap();
    assert_eq!(
        document.text_value.as_deref(),
        Some("materials/steel.rafmat")
    );
    let metallic = find_node(&section, "inspector.metadata.app.material_metallic.value").unwrap();
    assert_eq!(metallic.text_value.as_deref(), Some("0.90"));
    assert!(find_node(
        &section,
        "inspector.material.document.option.materials/steel.rafmat"
    )
    .is_some());
    assert!(find_node(
        &section,
        "inspector.material.document.option.materials/other.rafmat"
    )
    .is_some());
    assert!(find_node(
        &section,
        "inspector.material.document.option.materials/readme.txt"
    )
    .is_none());
    assert!(find_node(
        &section,
        "inspector.material.document.option.../escape.rafmat"
    )
    .is_none());

    let fallback = MaterialSectionResolution {
        asset: raf_core::scene::MaterialAsset::default(),
        source: MaterialSourceView::InlineFallback,
        document: Some("materials/steel.rafmat".to_string()),
        diagnostic: Some("document could not be loaded".to_string()),
    };
    let section = material_section(
        StudioUiPalette::IndustrialDark,
        part,
        scene.get(part).unwrap(),
        &assets,
        Some(&fallback),
        None,
    );
    let source = find_node(&section, "inspector.metadata.app.material_source.value").unwrap();
    assert_eq!(
        source.text_key.as_deref(),
        Some("app.material_source_inline_fallback")
    );
    assert!(find_node(&section, "inspector.material.document.warning").is_some());
}

#[test]
fn material_inspector_texture_slots_filter_images_and_show_embedded_provenance() {
    let mut scene = SceneGraph::new();
    let part = scene.add_root_with_primitive("Textured", Primitive::Cube);
    scene.get_mut(part).unwrap().material = Some(raf_core::scene::MaterialRef::inline(
        raf_core::scene::MaterialAsset {
            base_color_texture: Some("embedded:image/0".to_string()),
            normal_texture: Some("textures/normal.png".to_string()),
            ..raf_core::scene::MaterialAsset::default()
        },
    ));
    let assets = vec![
        "textures/wall.png".to_string(),
        "textures/normal.png".to_string(),
        "notes.txt".to_string(),
        "../outside.png".to_string(),
        "materials/steel.rafmat".to_string(),
    ];
    let resolution = MaterialSectionResolution {
        asset: raf_core::scene::MaterialAsset {
            base_color_texture: Some("embedded:image/0".to_string()),
            ..raf_core::scene::MaterialAsset::default()
        },
        source: MaterialSourceView::Inline,
        document: None,
        diagnostic: None,
    };
    let section = material_section(
        StudioUiPalette::IndustrialDark,
        part,
        scene.get(part).unwrap(),
        &assets,
        Some(&resolution),
        Some(InspectorDropdown::MaterialBaseColor),
    );

    assert!(find_node(&section, "inspector.material.texture.base_color.option.").is_some());
    assert!(find_node(
        &section,
        "inspector.material.texture.base_color.option.textures/wall.png"
    )
    .is_some());
    let embedded = find_node(
        &section,
        "inspector.material.texture.base_color.option.embedded:image/0",
    )
    .expect("embedded provenance marker should stay visible");
    assert!(
        embedded.disabled,
        "embedded provenance markers stay visible but are not pickable images"
    );
    assert!(find_node(
        &section,
        "inspector.material.texture.base_color.option.notes.txt"
    )
    .is_none());
    assert!(find_node(
        &section,
        "inspector.material.texture.base_color.option.../outside.png"
    )
    .is_none());
    assert!(find_node(&section, "inspector.material.texture.embedded-hint").is_some());
    assert!(find_node(&section, "inspector.material.texture.normal.trigger").is_some());
    assert!(find_node(&section, "inspector.material.texture.emissive.trigger").is_some());
}

#[test]
fn vehicle_inspector_removes_mass_json_and_shows_read_only_telemetry() {
    let mut scene = SceneGraph::new();
    let car = scene.add_root_with_primitive("Chassis", raf_core::scene::Primitive::Cube);
    let vehicle_json = {
        let node = scene.get_mut(car).unwrap();
        node.rigid_body.mass = 1_500.0;
        node.vehicle = Some(raf_core::scene::joint::VehicleConfig::default());
        serde_json::to_string(node.vehicle.as_ref().unwrap()).unwrap()
    };
    let sessions = ProjectSessionRegistry::new(ProjectType::Game);
    let surface = build_inspector_surface(
        StudioUiPalette::IndustrialDark,
        &scene,
        Some(car),
        &sessions,
        1.0,
        InspectorViewState {
            physics: true,
            ..InspectorViewState::default()
        },
    );

    assert!(find_node(&surface.root, "inspector.physics.vehicle.row").is_some());
    assert!(find_node(
        &surface.root,
        "inspector.metadata.runtime.vehicle_mass_source"
    )
    .is_some());
    assert!(find_node(
        &surface.root,
        "inspector.metadata.runtime.vehicle_wheels_count"
    )
    .is_some());
    assert!(find_node(&surface.root, "inspector.metadata.runtime.vehicle_velocity").is_some());
    assert!(
        !vehicle_json.contains("\"mass\""),
        "duplicate mass in vehicle JSON: {vehicle_json}"
    );
}

#[test]
fn inspector_properties_shows_compact_session_context() {
    let scene = SceneGraph::default();
    let sessions = ProjectSessionRegistry::new(ProjectType::Game);
    let surface = build_inspector_surface(
        StudioUiPalette::IndustrialDark,
        &scene,
        None,
        &sessions,
        1.0,
        InspectorViewState::default(),
    );

    let context = find_node(&surface.root, "inspector.session.context")
        .expect("session context bar should exist in properties");
    assert!(find_node(context, "inspector.session.context.manage").is_some());
}

#[test]
fn inspector_sessions_list_uses_compact_rows() {
    let sessions = ProjectSessionRegistry::new(ProjectType::Game);
    let list = sessions_content(StudioUiPalette::IndustrialDark, &sessions);
    let row = find_node(
        &list,
        &format!("inspector.session.row.{}", sessions.active_session.0),
    )
    .expect("active session row should exist");

    assert_eq!(row.layout.basis, [0.0, 28.0]);
}

#[test]
fn texture_dropdown_lists_only_safe_supported_project_images() {
    let mut scene = SceneGraph::new();
    let selected = scene.add_root_with_primitive("Textured", raf_core::scene::Primitive::Cube);
    let sessions = ProjectSessionRegistry::new(ProjectType::Game);
    let assets = vec![
        "textures/albedo.png".to_string(),
        "notes.txt".to_string(),
        "../outside.png".to_string(),
    ];
    let surface = build_inspector_surface_with_assets(
        StudioUiPalette::IndustrialDark,
        &scene,
        Some(selected),
        &sessions,
        1.0,
        InspectorViewState {
            dropdown: Some(InspectorDropdown::Texture),
            ..InspectorViewState::default()
        },
        DisplayUnit::Metric,
        &assets,
        None,
    );

    assert!(find_node(
        &surface.root,
        "inspector.base-color-texture.option.textures/albedo.png"
    )
    .is_some());
    assert!(find_node(
        &surface.root,
        "inspector.base-color-texture.option.notes.txt"
    )
    .is_none());
    assert!(find_node(
        &surface.root,
        "inspector.base-color-texture.option.../outside.png"
    )
    .is_none());
}
