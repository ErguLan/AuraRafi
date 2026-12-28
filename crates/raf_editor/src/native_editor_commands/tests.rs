use super::*;

#[test]
fn asset_rows_follow_the_catalog_convention_shared_with_the_panel() {
    assert_eq!(asset_script_row("rust", "player"), "scripts/player.rs");
    assert_eq!(asset_script_row("cpp", "level"), "scripts/level.cpp");
    assert_eq!(asset_script_row("rhai", "loop"), "scripts/loop.rhai");
    assert_eq!(asset_file_row("data"), "data.txt");
    assert_eq!(
        asset_rename_row("scripts/player.rs", "hero.rs"),
        "scripts/hero.rs"
    );
    assert_eq!(asset_rename_row("notes.txt", "readme.txt"), "readme.txt");
}

#[test]
fn asset_creation_rows_sanitize_the_typed_name() {
    assert_eq!(asset_file_row("../evil name"), "evilname.txt");
    assert_eq!(asset_script_row("rust", "  "), "scripts/new_asset.rs");
}

#[test]
fn asset_duplicate_rows_append_copy_to_the_stem() {
    assert_eq!(
        asset_duplicate_row("scripts/player.rs"),
        "scripts/player_copy.rs"
    );
    assert_eq!(asset_duplicate_row("notes.txt"), "notes_copy.txt");
    assert_eq!(asset_duplicate_row("README"), "README_copy");
}

#[test]
fn builtin_rows_never_resolve_to_a_file_on_disk() {
    let root = std::path::Path::new("C:/project");
    assert!(asset_absolute_path_of(root, "builtin://primitive/cube").is_none());
    assert_eq!(
        asset_absolute_path_of(root, "scripts/player.rs"),
        Some(std::path::PathBuf::from(
            "C:/project/assets/scripts/player.rs"
        ))
    );
}

#[test]
fn inventory_inspector_preserves_valid_data_on_rejected_edits() {
    let mut runtime = NativeEditorRuntime::new(crate::editor_layout::EditorLayoutRequest::game([
        1280.0, 720.0,
    ]));
    let mut scene = SceneGraph::new();
    let target = scene.add_root_with_primitive("Cup", Primitive::Cube);
    let commit = |field: &str, value: &str| NativeWorkbenchIntent::InspectorCommit {
        target,
        field: format!("inventory.{field}"),
        value: value.to_string(),
    };
    apply_workbench_intents(
        &mut runtime,
        &mut scene,
        None,
        vec![
            commit("item.attach", ""),
            commit("definition", "cup"),
            commit("count", "2"),
            commit("container.attach", ""),
            commit("count", "-1"),
            commit("definition", "missing.rafitem"),
        ],
    );
    let node = scene.get(target).unwrap();
    let item = node.item.as_ref().unwrap();
    assert_eq!(item.definition, "cup");
    assert_eq!(item.count, 2);
    assert!(node.container.is_some());
    apply_workbench_intents(
        &mut runtime,
        &mut scene,
        None,
        vec![commit("item.remove", "")],
    );
    let node = scene.get(target).unwrap();
    assert!(node.item.is_none() && node.container.is_some());
}

#[test]
fn game_inspector_adds_every_joint_kind_and_toggles_vehicle() {
    let mut runtime = NativeEditorRuntime::new(crate::editor_layout::EditorLayoutRequest::game([
        1280.0, 720.0,
    ]));
    let mut scene = SceneGraph::new();
    let owner = scene.add_root_with_primitive("Owner", Primitive::Cube);
    let target = scene.add_root_with_primitive("Target", Primitive::Cube);

    let mut intents = raf_core::scene::joint::JointKind::ALL
        .iter()
        .map(|kind| {
            NativeWorkbenchIntent::Command(format!(
                "inspector.physics.joint.add:{}:{}:{}",
                owner.0,
                target.0,
                kind.slug()
            ))
        })
        .collect::<Vec<_>>();
    intents.push(NativeWorkbenchIntent::Command(format!(
        "inspector.physics.vehicle.attach:{}",
        owner.0
    )));
    apply_workbench_intents(&mut runtime, &mut scene, None, intents);

    let node = scene.get(owner).expect("owner exists");
    assert_eq!(
        node.physics_joints.len(),
        raf_core::scene::joint::JointKind::ALL.len()
    );
    for (joint, kind) in node
        .physics_joints
        .iter()
        .zip(raf_core::scene::joint::JointKind::ALL)
    {
        assert_eq!(joint.kind, kind);
    }
    assert_eq!(node.vehicle.as_ref().map(|v| v.wheels.len()), Some(4));

    apply_workbench_intents(
        &mut runtime,
        &mut scene,
        None,
        vec![NativeWorkbenchIntent::Command(format!(
            "inspector.physics.vehicle.remove:{}",
            owner.0
        ))],
    );
    assert!(scene.get(owner).unwrap().vehicle.is_none());

    let vehicle = raf_core::scene::joint::VehicleConfig::default();
    apply_workbench_intents(
        &mut runtime,
        &mut scene,
        None,
        vec![NativeWorkbenchIntent::InspectorCommit {
            target: owner,
            field: "physics.vehicle".to_string(),
            value: serde_json::to_string(&vehicle).unwrap(),
        }],
    );
    assert!(scene.get(owner).unwrap().vehicle.is_some());

    let (outputs, _) = apply_workbench_intents(
        &mut runtime,
        &mut scene,
        None,
        vec![NativeWorkbenchIntent::InspectorCommit {
            target: owner,
            field: "physics.vehicle".to_string(),
            value: serde_json::json!({"wheels": []}).to_string(),
        }],
    );
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs[0].level, CommandLevel::Error);
    assert!(scene.get(owner).unwrap().vehicle.is_some());
}

#[test]
fn game_inspector_attaches_removes_and_commits_terrain() {
    let mut runtime = NativeEditorRuntime::new(crate::editor_layout::EditorLayoutRequest::game([
        1280.0, 720.0,
    ]));
    let mut scene = SceneGraph::new();
    let owner = scene.add_root_with_primitive("Ground", Primitive::Cube);

    apply_workbench_intents(
        &mut runtime,
        &mut scene,
        None,
        vec![NativeWorkbenchIntent::Command(format!(
            "inspector.terrain.attach:{}",
            owner.0
        ))],
    );
    assert!(scene
        .get(owner)
        .and_then(|node| node.terrain.as_ref())
        .is_some());

    let payload = serde_json::json!({
        "asset": "assets/terrain/hills.rterrain",
        "seed": 11,
        "lod_bias": 0.5,
        "view_distance_m": 768.0,
        "collision": true,
        "height_exaggeration": 1.25
    });
    apply_workbench_intents(
        &mut runtime,
        &mut scene,
        None,
        vec![NativeWorkbenchIntent::InspectorCommit {
            target: owner,
            field: "terrain".to_string(),
            value: payload.to_string(),
        }],
    );
    let terrain = scene
        .get(owner)
        .and_then(|node| node.terrain.clone())
        .expect("terrain committed");
    assert_eq!(terrain.asset.as_str(), "terrain/hills.rterrain");
    assert_eq!(terrain.seed, 11);
    assert_eq!(terrain.view_distance_m, 768.0);
    assert_eq!(terrain.height_exaggeration, 1.25);

    let (outputs, _) = apply_workbench_intents(
        &mut runtime,
        &mut scene,
        None,
        vec![NativeWorkbenchIntent::InspectorCommit {
            target: owner,
            field: "terrain".to_string(),
            value: serde_json::json!({
                "asset": "terrain/hills.rterrain",
                "lod_bias": 12.0
            })
            .to_string(),
        }],
    );
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs[0].level, CommandLevel::Error);
    assert_eq!(
        scene
            .get(owner)
            .and_then(|node| node.terrain.as_ref())
            .map(|terrain| terrain.lod_bias),
        Some(0.5),
        "a rejected commit must not mutate the attached component"
    );

    apply_workbench_intents(
        &mut runtime,
        &mut scene,
        None,
        vec![NativeWorkbenchIntent::Command(format!(
            "inspector.terrain.remove:{}",
            owner.0
        ))],
    );
    assert!(scene.get(owner).unwrap().terrain.is_none());
}

#[test]
fn game_inspector_attaches_removes_and_commits_material() {
    let mut runtime = NativeEditorRuntime::new(crate::editor_layout::EditorLayoutRequest::game([
        1280.0, 720.0,
    ]));
    let mut scene = SceneGraph::new();
    let owner = scene.add_root_with_primitive("Coated", Primitive::Cube);

    apply_workbench_intents(
        &mut runtime,
        &mut scene,
        None,
        vec![NativeWorkbenchIntent::Command(format!(
            "inspector.material.attach:{}",
            owner.0
        ))],
    );
    let attached = scene
        .get(owner)
        .and_then(|node| node.material.clone())
        .expect("default material attached");
    assert!(attached.path.is_none());

    let payload = serde_json::json!({
        "path": "assets/materials/steel.rafmat",
        "asset": {
            "metallic": 0.8,
            "roughness": 0.2,
            "alpha_mode": "blend",
            "base_color_texture": "assets/textures/steel.png"
        }
    });
    apply_workbench_intents(
        &mut runtime,
        &mut scene,
        None,
        vec![NativeWorkbenchIntent::InspectorCommit {
            target: owner,
            field: "material".to_string(),
            value: payload.to_string(),
        }],
    );
    let material = scene
        .get(owner)
        .and_then(|node| node.material.clone())
        .expect("material committed");
    assert_eq!(material.path.as_deref(), Some("materials/steel.rafmat"));
    assert_eq!(
        material.asset.base_color_texture.as_deref(),
        Some("textures/steel.png")
    );
    assert_eq!(
        material.asset.alpha_mode,
        raf_core::scene::MaterialAlphaMode::Blend
    );

    let (outputs, _) = apply_workbench_intents(
        &mut runtime,
        &mut scene,
        None,
        vec![NativeWorkbenchIntent::InspectorCommit {
            target: owner,
            field: "material".to_string(),
            value: serde_json::json!({"metallic": 2.0}).to_string(),
        }],
    );
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs[0].level, CommandLevel::Error);
    assert!(scene.get(owner).unwrap().material.is_some());

    apply_workbench_intents(
        &mut runtime,
        &mut scene,
        None,
        vec![NativeWorkbenchIntent::Command(format!(
            "inspector.material.remove:{}",
            owner.0
        ))],
    );
    assert!(scene.get(owner).unwrap().material.is_none());
}
