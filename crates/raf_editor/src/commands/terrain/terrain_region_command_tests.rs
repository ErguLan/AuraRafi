use super::*;
use crate::commands::parse_console_input;

fn project() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "raf-editor-terrain-region-command-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(root.join("assets/terrain")).unwrap();
    root
}

fn command(input: &str) -> ParsedCommand {
    match parse_console_input(input).unwrap() {
        crate::commands::ParsedInput::Command(command) => command,
        _ => panic!("expected command"),
    }
}

fn create_terrain_root(root: &Path, scene: &mut SceneGraph, path: &str) -> (Uuid, Uuid) {
    let output = execute_with_scene(
            &command(&format!(
                "/terrain.root.create path={path} name=World node=TerrainRoot size=64 chunk_size=32 resolution=8 height_scale=8 seed=11"
            )),
            Some(root),
            scene,
        );
    assert_eq!(
        output.level,
        crate::commands::CommandLevel::Info,
        "{output:?}"
    );
    assert!(output.changed, "{output:?}");
    let root_uuid = Uuid::parse_str(output.json["root_uuid"].as_str().unwrap()).unwrap();
    let region_uuid = Uuid::parse_str(output.json["region_uuid"].as_str().unwrap()).unwrap();
    (root_uuid, region_uuid)
}

#[test]
fn terrain_root_create_locks_and_protects_its_root_and_default_region() {
    let root = project();
    let mut scene = SceneGraph::new();
    let (root_uuid, region_uuid) = create_terrain_root(&root, &mut scene, "terrain/root.rterrain");
    let root_id = scene
        .all_live_ids()
        .into_iter()
        .find(|id| scene.get(*id).is_some_and(|node| node.uuid == root_uuid))
        .unwrap();
    let node = scene.get(root_id).unwrap();
    assert!(node.terrain_root);
    assert!(node.is_folder);
    assert!(node.locked);
    assert_eq!(
        node.terrain.as_ref().unwrap().asset.as_str(),
        "terrain/root.rterrain"
    );
    let region_node = scene
        .all_live_ids()
        .into_iter()
        .find(|id| {
            scene.get(*id).is_some_and(|node| {
                node.terrain_region
                    .is_some_and(|region| region.region == region_uuid)
            })
        })
        .unwrap();
    assert_eq!(scene.get(region_node).unwrap().parent, Some(root_id));
    assert!(
        !scene.remove_node(root_id),
        "generic deletion must reject terrain roots"
    );
    assert!(
        !scene.remove_node(region_node),
        "generic deletion must reject regions"
    );
    let without_confirm = execute_with_scene(
        &command("/terrain.root.remove path=terrain/root.rterrain"),
        Some(root.as_path()),
        &mut scene,
    );
    assert_eq!(without_confirm.level, crate::commands::CommandLevel::Error);
    let removed = execute_with_scene(
        &command("/terrain.root.remove path=terrain/root.rterrain confirm=true"),
        Some(root.as_path()),
        &mut scene,
    );
    assert!(removed.changed, "{removed:?}");
    assert!(!scene.get(root_id).unwrap().visible);
    let token = removed.json["undo_token"].as_str().unwrap().to_string();
    let undo = execute_with_scene(
        &command(&format!("/terrain.undo token={token}")),
        Some(root.as_path()),
        &mut scene,
    );
    assert!(undo.changed, "{undo:?}");
    assert!(scene.get(root_id).unwrap().visible);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn empty_region_has_no_pages_until_sculpt_and_undo_restores_page_delta() {
    let root = project();
    let mut scene = SceneGraph::new();
    let (_, region_uuid) = create_terrain_root(&root, &mut scene, "terrain/empty.rterrain");
    let info = execute(
        &command("/terrain.info path=terrain/empty.rterrain"),
        Some(root.as_path()),
    );
    assert_eq!(info.json["page_records"], json!(0));
    assert_eq!(info.json["region_count"], json!(1));
    assert_eq!(info.json["empty_region_count"], json!(1));
    let debug = execute_with_scene(
        &command("/terrain.debug path=terrain/empty.rterrain"),
        Some(root.as_path()),
        &mut scene,
    );
    assert_eq!(debug.json["inspected_pages"], json!(0));
    assert_eq!(debug.json["missing_pages"], json!(0));

    let sculpt = execute(
            &command(&format!(
                "/terrain.sculpt path=terrain/empty.rterrain region={region_uuid} mode=raise x=8 z=8 radius=4 strength=2 stroke_id=s1"
            )),
            Some(root.as_path()),
        );
    assert!(sculpt.changed, "{sculpt:?}");
    assert!(sculpt.json["written_pages"].as_u64().unwrap() > 0);
    let chunks_dir =
        raf_assets::terrain::terrain_chunks_dir(root.join("assets/terrain/empty.rterrain"));
    let page_path = height_page_path(&chunks_dir, ChunkCoord::new(0, 0), 0);
    assert!(page_path.is_file());
    let token = sculpt.json["undo_token"].as_str().unwrap().to_string();
    let undo = execute_with_scene(
        &command(&format!(
            "/terrain.undo path=terrain/empty.rterrain token={token}"
        )),
        Some(root.as_path()),
        &mut scene,
    );
    assert!(undo.changed, "{undo:?}");
    assert!(
        !page_path.exists(),
        "page delta undo must remove the new page"
    );
    let info = execute(
        &command("/terrain.info path=terrain/empty.rterrain"),
        Some(root.as_path()),
    );
    assert_eq!(info.json["page_records"], json!(0));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn terrain_pages_clear_removes_only_physical_pages_and_keeps_root_undoable() {
    let root = project();
    let mut scene = SceneGraph::new();
    let (root_uuid, region_uuid) = create_terrain_root(&root, &mut scene, "terrain/clear.rterrain");
    let sculpt = execute(
        &command(&format!(
            "/terrain.sculpt path=terrain/clear.rterrain region={region_uuid} mode=raise x=8 z=8 radius=4 strength=2 stroke_id=clear-s1"
        )),
        Some(root.as_path()),
    );
    assert!(sculpt.changed, "{sculpt:?}");
    let chunks_dir =
        raf_assets::terrain::terrain_chunks_dir(root.join("assets/terrain/clear.rterrain"));
    let chunk = ChunkCoord::new(0, 0);
    let height_path = height_page_path(&chunks_dir, chunk, 0);
    let layer_path = layer_page_path(&chunks_dir, chunk, 0);
    assert!(height_path.is_file());
    let height_before = std::fs::read(&height_path).unwrap();
    std::fs::write(&layer_path, b"layer-test-bytes").unwrap();
    let info_before = execute(
        &command("/terrain.info path=terrain/clear.rterrain"),
        Some(root.as_path()),
    );
    let records_before = info_before.json["page_records"].as_u64().unwrap();
    assert!(records_before > 0);
    let nodes_before = scene.len();

    let preview = execute(
        &command("/terrain.pages.clear path=terrain/clear.rterrain dry_run=true"),
        Some(root.as_path()),
    );
    assert_eq!(
        preview.level,
        crate::commands::CommandLevel::Info,
        "{preview:?}"
    );
    assert!(!preview.changed);
    assert_eq!(preview.json["dry_run"], json!(true));
    assert_eq!(preview.json["removed_page_records"], json!(records_before));
    assert!(preview.json["removed_files"].as_u64().unwrap() >= 2);
    assert!(height_path.is_file());
    assert!(layer_path.is_file());

    let no_confirm = execute_with_scene(
        &command("/terrain.pages.clear path=terrain/clear.rterrain"),
        Some(root.as_path()),
        &mut scene,
    );
    assert_eq!(
        no_confirm.level,
        crate::commands::CommandLevel::Error,
        "{no_confirm:?}"
    );
    assert!(height_path.is_file());

    let cleared = execute_with_scene(
        &command("/terrain.pages.clear path=terrain/clear.rterrain confirm=true"),
        Some(root.as_path()),
        &mut scene,
    );
    assert!(cleared.changed, "{cleared:?}");
    assert_eq!(cleared.json["removed_page_records"], json!(records_before));
    assert_eq!(cleared.json["root_preserved"], json!(true));
    assert_eq!(cleared.json["regions_preserved"], json!(true));
    assert_eq!(cleared.json["asset_preserved"], json!(true));
    assert_eq!(cleared.json["scene_changed"], json!(false));
    assert!(!height_path.exists());
    assert!(!layer_path.exists());
    assert_eq!(scene.len(), nodes_before);
    let root_id = scene
        .all_live_ids()
        .into_iter()
        .find(|id| scene.get(*id).is_some_and(|node| node.uuid == root_uuid))
        .expect("Terrain Root node is preserved");
    assert!(scene.get(root_id).unwrap().terrain_root);
    let region_id = scene
        .all_live_ids()
        .into_iter()
        .find(|id| {
            scene.get(*id).is_some_and(|node| {
                node.terrain_region
                    .is_some_and(|region| region.region == region_uuid)
            })
        })
        .expect("Terrain Region node is preserved");
    assert!(scene.get(region_id).unwrap().terrain_region.is_some());
    let info_after = execute(
        &command("/terrain.info path=terrain/clear.rterrain"),
        Some(root.as_path()),
    );
    assert_eq!(info_after.json["region_count"], json!(1));
    assert_eq!(info_after.json["page_records"], json!(0));
    assert_eq!(info_after.json["height_pages"], json!(0));

    let token = cleared.json["undo_token"]
        .as_str()
        .expect("undo token")
        .to_string();
    let undo = execute_with_scene(
        &command(&format!(
            "/terrain.undo path=terrain/clear.rterrain token={token}"
        )),
        Some(root.as_path()),
        &mut scene,
    );
    assert!(undo.changed, "{undo:?}");
    assert!(height_path.is_file());
    assert_eq!(std::fs::read(&height_path).unwrap(), height_before);
    assert_eq!(
        std::fs::read(&layer_path).unwrap(),
        b"layer-test-bytes".to_vec()
    );
    let info_restored = execute(
        &command("/terrain.info path=terrain/clear.rterrain"),
        Some(root.as_path()),
    );
    assert_eq!(info_restored.json["page_records"], json!(records_before));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn region_split_merge_moves_pages_without_duplicating_the_heightfield() {
    let root = project();
    let mut scene = SceneGraph::new();
    let (_, region_uuid) = create_terrain_root(&root, &mut scene, "terrain/regions.rterrain");
    let sculpt = execute(
            &command(&format!(
                "/terrain.sculpt path=terrain/regions.rterrain region={region_uuid} x=8 z=8 radius=4 strength=3"
            )),
            Some(root.as_path()),
        );
    assert!(sculpt.changed, "{sculpt:?}");
    let split = execute_with_scene(
            &command(&format!(
                "/terrain.region.split path=terrain/regions.rterrain region={region_uuid} axis=x at=16 new_name=East"
            )),
            Some(root.as_path()),
            &mut scene,
        );
    assert!(split.changed, "{split:?}");
    let created = split.json["created"]["uuid"].as_str().unwrap().to_string();
    // A split line inside chunk 0 shares that page record between both
    // regions without duplicating the physical height page.
    assert_eq!(split.json["pages_moved"], json!(1));
    assert_eq!(split.json["created"]["pages"], json!(1));
    let chunks_dir = terrain_chunks_dir(root.join("assets/terrain/regions.rterrain"));
    assert_eq!(
        std::fs::read_dir(&chunks_dir)
            .unwrap()
            .flatten()
            .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("rth"))
            .count(),
        1
    );
    let region_node = scene
        .all_live_ids()
        .into_iter()
        .find(|id| scene.get(*id).is_some_and(|node| node.name == "East"))
        .expect("created region node");
    assert!(scene.get(region_node).unwrap().terrain_region.is_some());

    let merge = execute_with_scene(
            &command(&format!(
                "/terrain.region.merge path=terrain/regions.rterrain region={region_uuid} sources=[\"{created}\"]"
            )),
            Some(root.as_path()),
            &mut scene,
        );
    assert!(merge.changed, "{merge:?}");
    assert_eq!(merge.json["removed"].as_array().unwrap().len(), 1);
    assert_eq!(merge.json["regions"].as_array().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn region_create_rejects_overlap_and_non_finite_bounds() {
    let root = project();
    let mut scene = SceneGraph::new();
    let (_, region_uuid) = create_terrain_root(&root, &mut scene, "terrain/overlap.rterrain");
    let first = execute_with_scene(
        &command(
            "/terrain.region.create path=terrain/overlap.rterrain bounds=0,0,16,16 name=North",
        ),
        Some(root.as_path()),
        &mut scene,
    );
    assert!(first.changed, "{first:?}");
    assert_eq!(first.json["replaced_default"], json!(true));
    let overlap = execute_with_scene(
        &command("/terrain.region.create path=terrain/overlap.rterrain bounds=8,8,24,24 name=Bad"),
        Some(root.as_path()),
        &mut scene,
    );
    assert_eq!(overlap.level, crate::commands::CommandLevel::Error);
    let non_finite = execute_with_scene(
        &command("/terrain.region.create path=terrain/overlap.rterrain bounds=nan,0,8,8"),
        Some(root.as_path()),
        &mut scene,
    );
    assert_eq!(non_finite.level, crate::commands::CommandLevel::Error);
    let _ = region_uuid;
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn first_brush_on_an_empty_authoring_region_starts_flat() {
    let root = project();
    let mut scene = SceneGraph::new();
    let create = execute_with_scene(
            &command(
                "/terrain.root.create path=terrain/flat.rterrain name=Flat node=TerrainRoot size=64 chunk_size=32 resolution=8 height_scale=8 seed=11",
            ),
            Some(root.as_path()),
            &mut scene,
        );
    assert!(create.changed, "{create:?}");
    let sculpt = execute_with_scene(
            &command(
                "/terrain.sculpt path=terrain/flat.rterrain mode=raise x=32 z=32 radius=6 strength=2 stroke_id=flat-first",
            ),
            Some(root.as_path()),
            &mut scene,
        );
    assert!(sculpt.changed, "{sculpt:?}");
    let center = execute(
        &command("/terrain.sample path=terrain/flat.rterrain x=32 z=32"),
        Some(root.as_path()),
    );
    let edge = execute(
        &command("/terrain.sample path=terrain/flat.rterrain x=56 z=32"),
        Some(root.as_path()),
    );
    assert_eq!(center.json["has_surface"], json!(true), "{center:?}");
    assert!(center.json["sample"]["height_m"].as_f64().unwrap() > 0.5);
    assert_eq!(edge.json["has_surface"], json!(true), "{edge:?}");
    assert!(
        edge.json["sample"]["height_m"].as_f64().unwrap().abs() < 0.01,
        "missing authored page must be flat, not procedural: {edge:?}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn brush_presets_preview_sample_raycast_and_deform_share_the_region_model() {
    let root = project();
    let mut scene = SceneGraph::new();
    let (_, region_uuid) = create_terrain_root(&root, &mut scene, "terrain/brush.rterrain");
    let preset = execute(
            &command(&format!(
                "/terrain.sculpt path=terrain/brush.rterrain region={region_uuid} preset=mountain x=16 z=16 radius=12 stroke_id=p1"
            )),
            Some(root.as_path()),
        );
    assert!(preset.changed, "{preset:?}");
    assert!(preset.json["changed_samples"].as_u64().unwrap() > 0);
    let sample = execute(
        &command("/terrain.sample path=terrain/brush.rterrain x=16 z=16"),
        Some(root.as_path()),
    );
    assert_eq!(sample.json["has_surface"], json!(true));
    assert!(sample.json["sample"]["height_m"].as_f64().unwrap() > 0.0);
    let ray = execute(
            &command("/terrain.raycast path=terrain/brush.rterrain origin=16,200,16 direction=0,-1,0 max_distance=512"),
            Some(root.as_path()),
        );
    assert_eq!(ray.json["hit"], json!(true), "{ray:?}");
    let deform = execute(
            &command(&format!(
                "/terrain.deform path=terrain/brush.rterrain region={region_uuid} x=16 z=16 y=0 radius=5 amount=-2 kind=lower"
            )),
            Some(root.as_path()),
        );
    assert!(deform.changed, "{deform:?}");
    assert_eq!(deform.json["target"]["kind"], json!("terrain_region"));

    let preview = execute(
        &command("/terrain.brush_preview size=128"),
        Some(root.as_path()),
    );
    assert_eq!(preview.json["count"], json!(10), "{preview:?}");
    for row in preview.json["previews"].as_array().unwrap() {
        let path = root.join(row["png_path"].as_str().unwrap());
        assert!(path.is_file(), "missing preview {}", path.display());
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn paint_uses_region_layer_stack_and_respects_locked_layers() {
    let root = project();
    let mut scene = SceneGraph::new();
    let (root_uuid, region_uuid) = create_terrain_root(&root, &mut scene, "terrain/paint.rterrain");
    let manifest_path = root.join("assets/terrain/paint.rterrain");
    let mut manifest = TerrainManifest::load(&manifest_path).unwrap();
    manifest.layers = vec![
        raf_core::terrain::TerrainLayerDef {
            material: "materials/grass.rafmat".into(),
            ..Default::default()
        },
        raf_core::terrain::TerrainLayerDef {
            material: "materials/rock.rafmat".into(),
            ..Default::default()
        },
    ];
    let layers: Vec<raf_core::terrain::TerrainLayerPreset> = manifest
        .layers
        .iter()
        .enumerate()
        .map(|(index, layer)| raf_core::terrain::TerrainLayerPreset::from_def(index, layer))
        .collect();
    manifest.region_mut(region_uuid).unwrap().layers = layers;
    std::fs::write(&manifest_path, manifest.to_json_string_pretty().unwrap()).unwrap();
    let paint = execute(
            &command(&format!(
                "/terrain.paint path=terrain/paint.rterrain region={region_uuid} x=8 z=8 radius=5 layer=1 strength=1"
            )),
            Some(root.as_path()),
        );
    assert!(paint.changed, "{paint:?}");
    let chunks_dir = raf_assets::terrain::terrain_chunks_dir(&manifest_path);
    let layer_page = read_baked_layer_page(&chunks_dir, ChunkCoord::new(0, 0), 0).unwrap();
    let gx = ((8.0 - layer_page.origin_x) / layer_page.step_m).round() as usize;
    let gz = ((8.0 - layer_page.origin_z) / layer_page.step_m).round() as usize;
    let center = layer_page.weights_at(gx, gz).unwrap();
    assert!(center[1] > 0.3, "{center:?}");

    let mut manifest = TerrainManifest::load(&manifest_path).unwrap();
    manifest.region_mut(region_uuid).unwrap().layers[1].locked = true;
    std::fs::write(&manifest_path, manifest.to_json_string_pretty().unwrap()).unwrap();
    let locked = execute(
            &command(&format!(
                "/terrain.paint path=terrain/paint.rterrain region={region_uuid} x=8 z=8 radius=5 layer=1"
            )),
            Some(root.as_path()),
        );
    assert_eq!(locked.level, crate::commands::CommandLevel::Error);
    let _ = root_uuid;
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn paint_fill_normalizes_region_weights_and_is_dry_run_bounded_and_undoable() {
    let root = project();
    let mut scene = SceneGraph::new();
    let (_, region_uuid) = create_terrain_root(&root, &mut scene, "terrain/fill.rterrain");
    let manifest_path = root.join("assets/terrain/fill.rterrain");
    let mut manifest = TerrainManifest::load(&manifest_path).unwrap();
    manifest.layers = vec![
        raf_core::terrain::TerrainLayerDef {
            material: "materials/grass.rafmat".into(),
            ..Default::default()
        },
        raf_core::terrain::TerrainLayerDef {
            material: "materials/rock.rafmat".into(),
            ..Default::default()
        },
    ];
    let layers: Vec<raf_core::terrain::TerrainLayerPreset> = manifest
        .layers
        .iter()
        .enumerate()
        .map(|(index, layer)| raf_core::terrain::TerrainLayerPreset::from_def(index, layer))
        .collect();
    manifest.region_mut(region_uuid).unwrap().layers = layers;
    std::fs::write(&manifest_path, manifest.to_json_string_pretty().unwrap()).unwrap();
    let chunks_dir = terrain_chunks_dir(&manifest_path);

    let preview = execute(
            &command(&format!(
                "/terrain.paint path=terrain/fill.rterrain region={region_uuid} fill=true layer=1 dry_run=true"
            )),
            Some(root.as_path()),
        );
    assert_eq!(
        preview.level,
        crate::commands::CommandLevel::Info,
        "{preview:?}"
    );
    assert!(!preview.changed);
    assert_eq!(preview.json["fill"], json!(true));
    assert_eq!(preview.json["mode"], json!("fill"));
    assert_eq!(preview.json["fill_scope"], json!("region"));
    assert_eq!(preview.json["layer"], json!(1));
    assert!(preview.json["samples"].as_u64().unwrap() > 0);
    assert!(preview.json["changed_samples"].as_u64().unwrap() > 0);
    assert_eq!(preview.json["written_pages"], json!(0));
    assert_eq!(preview.json["bounds"], json!([0.0, 0.0, 64.0, 64.0]));
    assert!(!layer_page_path(&chunks_dir, ChunkCoord::new(0, 0), 0).is_file());

    let fill = execute(
        &command(&format!(
            "/terrain.paint path=terrain/fill.rterrain region={region_uuid} fill=true layer=1"
        )),
        Some(root.as_path()),
    );
    assert!(fill.changed, "{fill:?}");
    assert_eq!(fill.json["written_pages"], json!(4));
    assert!(fill.json["undo_token"].is_string());
    let page = read_baked_layer_page(&chunks_dir, ChunkCoord::new(0, 0), 0).unwrap();
    let grid_index =
        |value: f32, origin: f32, step: f32| ((value - origin) / step).round() as usize;
    for (x, z) in [(1.0f32, 1.0f32), (16.0, 16.0), (32.0, 32.0)] {
        let ix = grid_index(x, page.origin_x, page.step_m);
        let iz = grid_index(z, page.origin_z, page.step_m);
        let weights = page.weights_at(ix, iz).unwrap();
        assert!(
            (weights[1] - 1.0).abs() <= 1.0e-4,
            "({x}, {z}): {weights:?}"
        );
        assert!((weights.iter().sum::<f32>() - 1.0).abs() <= 1.0e-5);
    }

    let token = fill.json["undo_token"].as_str().unwrap().to_string();
    let undo = execute_with_scene(
        &command(&format!(
            "/terrain.undo path=terrain/fill.rterrain token={token}"
        )),
        Some(root.as_path()),
        &mut scene,
    );
    assert!(undo.changed, "{undo:?}");
    let info = execute(
        &command("/terrain.info path=terrain/fill.rterrain"),
        Some(root.as_path()),
    );
    assert_eq!(info.json["page_records"], json!(0));
    assert!(!layer_page_path(&chunks_dir, ChunkCoord::new(0, 0), 0).is_file());

    let bounded = execute(
            &command(&format!(
                "/terrain.paint path=terrain/fill.rterrain region={region_uuid} fill=true layer=1 max_pages=1"
            )),
            Some(root.as_path()),
        );
    assert_eq!(bounded.level, crate::commands::CommandLevel::Error);

    // Layer 0 is already the generated default, but filling an empty
    // region with it must still author the pages instead of doing nothing.
    let default_fill = execute(
        &command(&format!(
            "/terrain.paint path=terrain/fill.rterrain region={region_uuid} fill=true layer=0"
        )),
        Some(root.as_path()),
    );
    assert!(default_fill.changed, "{default_fill:?}");
    assert_eq!(default_fill.json["written_pages"], json!(4));
    assert_eq!(default_fill.json["changed_samples"], json!(0));

    let radius = execute(
            &command(&format!(
                "/terrain.paint path=terrain/fill.rterrain region={region_uuid} fill=true x=8 z=8 radius=12 layer=1 strength=1"
            )),
            Some(root.as_path()),
        );
    assert!(radius.changed, "{radius:?}");
    assert_eq!(radius.json["fill_scope"], json!("radius"));
    assert_eq!(radius.json["radius_m"], json!(12.0));
    assert_eq!(radius.json["center"], json!([8.0, 8.0]));
    assert_eq!(radius.json["bounds"], json!([0.0, 0.0, 20.0, 20.0]));
    let page = read_baked_layer_page(&chunks_dir, ChunkCoord::new(0, 0), 0).unwrap();
    let ix = grid_index(8.0, page.origin_x, page.step_m);
    let iz = grid_index(8.0, page.origin_z, page.step_m);
    let center = page.weights_at(ix, iz).unwrap();
    assert!((center[1] - 1.0).abs() <= 1.0e-4, "{center:?}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn region_split_accepts_terrain_local_points_lasso_and_keeps_rectangle_form() {
    let root = project();
    let mut scene = SceneGraph::new();
    let (_, region_uuid) = create_terrain_root(&root, &mut scene, "terrain/points.rterrain");
    let split = execute_with_scene(
            &command(&format!(
                "/terrain.region.split path=terrain/points.rterrain region={region_uuid} points=[[8,8],[40,8],[40,24],[8,24]] new_name=Selected"
            )),
            Some(root.as_path()),
            &mut scene,
        );
    assert!(split.changed, "{split:?}");
    assert_eq!(split.json["points"], json!(4));
    assert_eq!(split.json["lasso"], json!(false));
    assert_eq!(split.json["coordinate_space"], json!("terrain_local"));
    assert_eq!(split.json["created"]["shape"], json!("polygon"));
    assert_eq!(
        split.json["created"]["bounds"],
        json!([8.0, 0.0, 64.0, 64.0])
    );
    assert_eq!(split.json["regions"].as_array().unwrap().len(), 2);
    let created = split.json["created"]["uuid"].as_str().unwrap().to_string();

    let merge = execute_with_scene(
            &command(&format!(
                "/terrain.region.merge path=terrain/points.rterrain region={region_uuid} sources=[\"{created}\"]"
            )),
            Some(root.as_path()),
            &mut scene,
        );
    assert!(merge.changed, "{merge:?}");

    let lasso = execute_with_scene(
            &command(&format!(
                "/terrain.region.split path=terrain/points.rterrain region={region_uuid} points=[[20,50],[44,52],[40,60]] lasso=true new_name=Lasso"
            )),
            Some(root.as_path()),
            &mut scene,
        );
    assert!(lasso.changed, "{lasso:?}");
    assert_eq!(lasso.json["lasso"], json!(true));
    assert_eq!(lasso.json["points"], json!(3));
    assert_eq!(lasso.json["created"]["shape"], json!("lasso"));
    let lasso_created = lasso.json["created"]["uuid"].as_str().unwrap().to_string();
    let merge = execute_with_scene(
            &command(&format!(
                "/terrain.region.merge path=terrain/points.rterrain region={region_uuid} sources=[\"{lasso_created}\"]"
            )),
            Some(root.as_path()),
            &mut scene,
        );
    assert!(merge.changed, "{merge:?}");

    let rect = execute_with_scene(
            &command(&format!(
                "/terrain.region.split path=terrain/points.rterrain region={region_uuid} axis=z at=32 new_name=South"
            )),
            Some(root.as_path()),
            &mut scene,
        );
    assert!(rect.changed, "{rect:?}");
    assert_eq!(rect.json["created"]["shape"], json!("rect"));
    assert_eq!(
        rect.json["created"]["bounds"],
        json!([0.0, 32.0, 64.0, 64.0])
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn legacy_terrain_node_migrates_to_root_and_region() {
    let root = project();
    let manifest_path = root.join("assets/terrain/legacy.rterrain");
    let mut manifest = TerrainManifest::default();
    manifest.name = "Legacy".into();
    manifest.size_m = 32.0;
    manifest.chunk_size_m = 16.0;
    manifest.height_resolution_m = 4.0;
    std::fs::write(&manifest_path, manifest.to_json_string_pretty().unwrap()).unwrap();
    let mut scene = SceneGraph::new();
    let node_id = scene.add_root("Legacy Terrain");
    scene.get_mut(node_id).unwrap().terrain = Some(raf_core::terrain::TerrainComponent::new(
        raf_core::terrain::TerrainAssetRef::new("terrain/legacy.rterrain"),
    ));
    let output = execute_with_scene(
        &command("/terrain.root.migrate"),
        Some(root.as_path()),
        &mut scene,
    );
    assert!(output.changed, "{output:?}");
    let node = scene.get(node_id).unwrap();
    assert!(node.terrain_root);
    assert!(node.locked);
    assert!(scene.all_live_ids().iter().any(|id| {
        scene
            .get(*id)
            .is_some_and(|child| child.parent == Some(node_id) && child.terrain_region.is_some())
    }));
    let migrated = TerrainManifest::load(&manifest_path).unwrap();
    assert_eq!(migrated.regions.len(), 1);
    assert!(migrated.procedural_surface);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn region_bake_is_scoped_records_pages_and_region_remove_undoes_bytes() {
    let root = project();
    let mut scene = SceneGraph::new();
    let (_, region_uuid) = create_terrain_root(&root, &mut scene, "terrain/region_bake.rterrain");
    let bake = execute(
        &command("/terrain.bake path=terrain/region_bake.rterrain lod=0 layers=false"),
        Some(root.as_path()),
    );
    assert!(bake.changed, "{bake:?}");
    assert_eq!(bake.json["height_pages"], json!(4));
    let info = execute(
        &command("/terrain.info path=terrain/region_bake.rterrain"),
        Some(root.as_path()),
    );
    assert_eq!(info.json["page_records"], json!(4));
    let chunks_dir = terrain_chunks_dir(root.join("assets/terrain/region_bake.rterrain"));
    let page_path = height_page_path(&chunks_dir, ChunkCoord::new(0, 0), 0);
    assert!(page_path.is_file());
    let remove = execute_with_scene(
            &command(&format!(
                "/terrain.region.remove path=terrain/region_bake.rterrain region={region_uuid} confirm=true"
            )),
            Some(root.as_path()),
            &mut scene,
        );
    assert!(remove.changed, "{remove:?}");
    assert_eq!(remove.json["removed_pages"], json!(4));
    assert!(!page_path.exists());
    let token = remove.json["undo_token"].as_str().unwrap().to_string();
    let undo = execute_with_scene(
        &command(&format!(
            "/terrain.undo path=terrain/region_bake.rterrain token={token}"
        )),
        Some(root.as_path()),
        &mut scene,
    );
    assert!(undo.changed, "{undo:?}");
    assert!(page_path.is_file());
    let info = execute(
        &command("/terrain.info path=terrain/region_bake.rterrain"),
        Some(root.as_path()),
    );
    assert_eq!(info.json["page_records"], json!(4));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn region_select_bounds_point_uuid_duplicate_and_remove_work() {
    let root = project();
    let mut scene = SceneGraph::new();
    let (_, default_region) =
        create_terrain_root(&root, &mut scene, "terrain/regions_tools.rterrain");
    let _ = default_region;
    let a = execute_with_scene(
        &command(
            "/terrain.region.create path=terrain/regions_tools.rterrain bounds=0,0,32,32 name=A",
        ),
        Some(root.as_path()),
        &mut scene,
    );
    assert!(a.changed, "{a:?}");
    let a_uuid = a.json["region"]["uuid"].as_str().unwrap().to_string();
    let b = execute_with_scene(
        &command(
            "/terrain.region.create path=terrain/regions_tools.rterrain bounds=32,0,64,32 name=B",
        ),
        Some(root.as_path()),
        &mut scene,
    );
    assert!(b.changed, "{b:?}");
    let point = execute(
        &command("/terrain.region.select path=terrain/regions_tools.rterrain point=10,10"),
        Some(root.as_path()),
    );
    assert_eq!(point.json["count"], json!(1));
    assert_eq!(point.json["regions"][0]["name"], json!("A"));
    let bounds = execute(
        &command("/terrain.region.select path=terrain/regions_tools.rterrain bounds=33,0,64,32"),
        Some(root.as_path()),
    );
    assert_eq!(bounds.json["regions"][0]["name"], json!("B"));
    let by_uuid = execute(
        &command(&format!(
            "/terrain.region.select path=terrain/regions_tools.rterrain region={a_uuid}"
        )),
        Some(root.as_path()),
    );
    assert_eq!(by_uuid.json["regions"][0]["uuid"], json!(a_uuid));

    let duplicate = execute_with_scene(
            &command(&format!(
                "/terrain.region.duplicate path=terrain/regions_tools.rterrain region={a_uuid} offset=0,32 new_name=A2"
            )),
            Some(root.as_path()),
            &mut scene,
        );
    assert!(duplicate.changed, "{duplicate:?}");
    let duplicate_uuid = duplicate.json["region"]["uuid"]
        .as_str()
        .unwrap()
        .to_string();
    let dup_select = execute(
        &command("/terrain.region.select path=terrain/regions_tools.rterrain bounds=0,33,32,64"),
        Some(root.as_path()),
    );
    assert_eq!(dup_select.json["regions"][0]["name"], json!("A2"));
    let remove = execute_with_scene(
            &command(&format!(
                "/terrain.region.remove path=terrain/regions_tools.rterrain region={duplicate_uuid} confirm=true"
            )),
            Some(root.as_path()),
            &mut scene,
        );
    assert!(remove.changed, "{remove:?}");
    let count = execute(
        &command("/terrain.info path=terrain/regions_tools.rterrain"),
        Some(root.as_path()),
    );
    assert_eq!(count.json["region_count"], json!(2));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn stroke_id_coalesces_samples_into_one_undo_step() {
    let root = project();
    let mut scene = SceneGraph::new();
    let (_, region_uuid) = create_terrain_root(&root, &mut scene, "terrain/stroke.rterrain");
    let first = execute(
            &command(&format!(
                "/terrain.sculpt path=terrain/stroke.rterrain region={region_uuid} x=8 z=8 radius=4 strength=2 stroke_id=coalesced"
            )),
            Some(root.as_path()),
        );
    assert!(first.changed, "{first:?}");
    let second = execute(
            &command(&format!(
                "/terrain.sculpt path=terrain/stroke.rterrain region={region_uuid} x=16 z=8 radius=4 strength=2 stroke_id=coalesced"
            )),
            Some(root.as_path()),
        );
    assert!(second.changed, "{second:?}");
    let token = second.json["undo_token"].as_str().unwrap().to_string();
    let undo = execute_with_scene(
        &command(&format!(
            "/terrain.undo path=terrain/stroke.rterrain token={token}"
        )),
        Some(root.as_path()),
        &mut scene,
    );
    assert!(undo.changed, "{undo:?}");
    let chunks_dir = terrain_chunks_dir(root.join("assets/terrain/stroke.rterrain"));
    assert!(!height_page_path(&chunks_dir, ChunkCoord::new(0, 0), 0).exists());
    let info = execute(
        &command("/terrain.info path=terrain/stroke.rterrain"),
        Some(root.as_path()),
    );
    assert_eq!(info.json["page_records"], json!(0));
    let _ = std::fs::remove_dir_all(root);
}
