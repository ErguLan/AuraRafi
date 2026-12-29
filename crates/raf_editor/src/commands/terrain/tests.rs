use super::*;
use crate::commands::parse_console_input;
use raf_core::scene::Primitive;

fn project() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "raf-editor-terrain-command-{}",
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

fn create_small_terrain(root: &Path) -> (String, TerrainManifest) {
    let output = execute(
            &command(
                "/terrain.create path=terrain/test.rterrain seed=7 size=32 chunk_size=16 resolution=4 height_scale=4 name=Test",
            ),
            Some(root),
        );
    assert!(output.json["ok"] == true);
    assert_eq!(output.level, crate::commands::CommandLevel::Info);
    let manifest = TerrainManifest::load(root.join("assets/terrain/test.rterrain")).unwrap();
    ("terrain/test.rterrain".to_string(), manifest)
}

fn bake_all(root: &Path) {
    let output = execute(
        &command("/terrain.bake path=terrain/test.rterrain layers=false all_lods=true"),
        Some(root),
    );
    assert_eq!(
        output.level,
        crate::commands::CommandLevel::Info,
        "{output:?}"
    );
    assert!(output.changed, "{output:?}");
}

fn sculpt_command(dry_run: bool) -> ParsedCommand {
    command(&format!(
            "/terrain.sculpt path=terrain/test.rterrain mode=raise x=8 z=8 radius=5 strength=2 lod=0 dry_run={dry_run}"
        ))
}

#[test]
fn terrain_create_validates_paths_and_dry_run_does_not_write() {
    let root = project();
    let output = execute(
            &command("/terrain.create path=terrain/test.rterrain seed=3 size=32 chunk_size=16 resolution=4 dry_run=true"),
            Some(root.as_path()),
        );
    assert!(output.json["dry_run"].as_bool().unwrap());
    assert!(!root.join("assets/terrain/test.rterrain").exists());
    assert_eq!(output.json["chunks_per_side"], json!(2));

    let bad = execute(
        &command("/terrain.create path=terrain/test.json"),
        Some(root.as_path()),
    );
    assert_eq!(bad.level, crate::commands::CommandLevel::Error);
    assert!(!root.join("assets/terrain/test.json").exists());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn terrain_sculpt_dry_run_reports_chunks_and_apply_writes_a_page() {
    let root = project();
    let (reference, manifest) = create_small_terrain(&root);
    bake_all(&root);
    let chunks_dir = raf_assets::terrain::terrain_chunks_dir(root.join("assets").join(&reference));
    let page_path = height_page_path(&chunks_dir, ChunkCoord::new(0, 0), 0);
    let before = read_baked_height_page(&chunks_dir, ChunkCoord::new(0, 0), 0).unwrap();
    let preview = execute(&sculpt_command(true), Some(root.as_path()));
    assert!(!preview.changed);
    assert!(preview.json["changed_samples"].as_u64().unwrap() > 0);
    assert!(!preview.json["chunks"].as_array().unwrap().is_empty());
    let unchanged = read_baked_height_page(&chunks_dir, ChunkCoord::new(0, 0), 0).unwrap();
    assert_eq!(before.heights, unchanged.heights);

    let applied = execute(&sculpt_command(false), Some(root.as_path()));
    assert!(applied.changed, "{applied:?}");
    let after = read_baked_height_page(&chunks_dir, ChunkCoord::new(0, 0), 0).unwrap();
    assert_ne!(before.heights, after.heights);
    assert!(page_path.is_file());
    assert!(manifest.chunks_per_side() == 2);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn interactive_sculpt_stroke_defers_until_commit_and_writes_one_page() {
    let root = project();
    let (reference, _manifest) = create_small_terrain(&root);
    bake_all(&root);
    let chunks_dir = raf_assets::terrain::terrain_chunks_dir(root.join("assets").join(&reference));
    let before = read_baked_height_page(&chunks_dir, ChunkCoord::new(0, 0), 0).unwrap();
    let first = execute(
            &command(
                "/terrain.sculpt path=terrain/test.rterrain mode=raise x=8 z=8 radius=5 strength=2 lod=0 interactive=true stroke_id=stroke-a",
            ),
            Some(root.as_path()),
        );
    assert_eq!(first.json["interactive"], json!(true), "{first:?}");
    assert_eq!(first.json["dirty_pages"], json!(1), "{first:?}");
    assert_eq!(first.json["written_pages"], json!(0));
    let second = execute(
            &command(
                "/terrain.sculpt path=terrain/test.rterrain mode=raise x=10 z=8 radius=5 strength=2 lod=0 interactive=true stroke_id=stroke-a",
            ),
            Some(root.as_path()),
        );
    assert!(
        second.json["dirty_pages"].as_u64().unwrap_or(0) >= 1,
        "{second:?}"
    );
    let preview = take_interactive_preview("stroke-a", "terrain/test.rterrain");
    assert!(
        preview
            .iter()
            .any(|edit| edit.chunk == ChunkCoord::new(0, 0) && edit.lod == 0),
        "the dab must publish its edited page to the preview"
    );
    // Dabs never touch the file; only the commit encodes/writes.
    let unchanged = read_baked_height_page(&chunks_dir, ChunkCoord::new(0, 0), 0).unwrap();
    assert_eq!(before.heights, unchanged.heights);
    let outcome = commit_interactive_stroke("stroke-a");
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(outcome.commits.len(), 1);
    let commit = outcome.commits.into_iter().next().expect("commit");
    assert_eq!(commit.pages, 1);
    assert_eq!(commit.chunks, vec![ChunkCoord::new(0, 0)]);
    assert!(commit.undo_token.is_some());
    for write in &commit.writes {
        std::fs::write(&write.path, &write.bytes).unwrap();
    }
    let after = read_baked_height_page(&chunks_dir, ChunkCoord::new(0, 0), 0).unwrap();
    assert_ne!(before.heights, after.heights);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn terrain_paint_sets_layer_weights_and_rejects_bad_layers() {
    let root = project();
    let mut manifest = TerrainManifest::default();
    manifest.name = "Paint".into();
    manifest.size_m = 32.0;
    manifest.chunk_size_m = 16.0;
    manifest.height_resolution_m = 4.0;
    manifest.height_scale_m = 4.0;
    manifest.layers = vec![
        raf_core::terrain::TerrainLayerDef {
            material: "terrain/grass.rafmat".into(),
            ..Default::default()
        },
        raf_core::terrain::TerrainLayerDef {
            material: "terrain/rock.rafmat".into(),
            ..Default::default()
        },
    ];
    manifest.validate().unwrap();
    std::fs::write(
        root.join("assets/terrain/paint.rterrain"),
        manifest.to_json_string_pretty().unwrap(),
    )
    .unwrap();
    let bake = execute(
        &command("/terrain.bake path=terrain/paint.rterrain"),
        Some(root.as_path()),
    );
    assert!(bake.changed, "{bake:?}");
    let paint = execute(
        &command(
            "/terrain.paint path=terrain/paint.rterrain x=8 z=8 radius=4 layer=1 strength=1 lod=0",
        ),
        Some(root.as_path()),
    );
    assert!(paint.changed, "{paint:?}");
    assert_eq!(paint.json["layer"], json!(1));
    let chunks_dir =
        raf_assets::terrain::terrain_chunks_dir(root.join("assets/terrain/paint.rterrain"));
    let page = read_baked_layer_page(&chunks_dir, ChunkCoord::new(0, 0), 0).unwrap();
    let center = page.weights_at(page.grid() / 2, page.grid() / 2).unwrap();
    assert!(center[1] > 0.45, "center weights {center:?}");
    let bad = execute(
        &command("/terrain.paint path=terrain/paint.rterrain x=8 z=8 radius=4 layer=9"),
        Some(root.as_path()),
    );
    assert_eq!(bad.level, crate::commands::CommandLevel::Error);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn terrain_bake_radius_writes_only_touched_chunks_and_respects_budget() {
    let root = project();
    let (_reference, manifest) = create_small_terrain(&root);
    let output = execute(
        &command("/terrain.bake path=terrain/test.rterrain x=8 z=8 radius=2 lod=0 layers=false"),
        Some(root.as_path()),
    );
    assert!(output.changed, "{output:?}");
    assert_eq!(output.json["height_pages"], json!(1));
    assert_eq!(output.json["chunks"].as_array().unwrap().len(), 1);
    let chunks_dir =
        raf_assets::terrain::terrain_chunks_dir(root.join("assets/terrain/test.rterrain"));
    assert!(height_page_path(&chunks_dir, ChunkCoord::new(0, 0), 0).is_file());
    let over_budget = execute(
        &command("/terrain.bake path=terrain/test.rterrain max_pages=1"),
        Some(root.as_path()),
    );
    assert_eq!(over_budget.level, crate::commands::CommandLevel::Error);
    assert!(manifest.chunks_per_side() >= 2);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn terrain_info_and_debug_report_pages() {
    let root = project();
    let _ = create_small_terrain(&root);
    bake_all(&root);
    let info = execute(
        &command("/terrain.info path=terrain/test.rterrain"),
        Some(root.as_path()),
    );
    assert!(info.json["height_pages"].as_u64().unwrap() > 0);
    assert_eq!(info.json["missing_height_pages"], json!(0));
    let debug = execute(
        &command("/terrain.debug path=terrain/test.rterrain max_pages=8"),
        Some(root.as_path()),
    );
    assert!(debug.json["inspected_pages"].as_u64().unwrap() > 0);
    assert!(debug.json["height_min_m"].is_number());
    assert!(debug.json["height_max_m"].is_number());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn terrain_road_json_adds_updates_lists_and_removes_a_road() {
    let root = project();
    let (reference, _) = create_small_terrain(&root);
    let mut scene = SceneGraph::new();
    let terrain = scene.add_root("Terrain");
    scene.get_mut(terrain).unwrap().terrain = Some(raf_core::terrain::TerrainComponent {
        asset: raf_core::terrain::TerrainAssetRef::new(reference.clone()),
        ..Default::default()
    });
    let add = execute_with_scene(
            &command(&format!(
                "/terrain.road path={reference} json='[{{\"op\":\"add\",\"name\":\"Main\",\"points\":[[0,0],[12,0]],\"width_m\":6}}]'"
            )),
            Some(root.as_path()),
            &mut scene,
        );
    assert!(add.changed, "{add:?}");
    assert_eq!(add.json["roads"].as_array().unwrap().len(), 1);
    let update = execute_with_scene(
            &command(&format!(
                "/terrain.road path={reference} json='[{{\"op\":\"update\",\"name\":\"Main\",\"points\":[[0,0],[20,0]],\"width_m\":8}}]'"
            )),
            Some(root.as_path()),
            &mut scene,
        );
    assert!(update.changed, "{update:?}");
    assert_eq!(update.json["roads"][0]["width_m"], json!(8.0));
    let list = execute_with_scene(
        &command(&format!(
            "/terrain.road path={reference} json='[{{\"op\":\"list\"}}]'"
        )),
        Some(root.as_path()),
        &mut scene,
    );
    assert!(!list.changed);
    assert_eq!(list.json["roads"].as_array().unwrap().len(), 1);
    let remove = execute_with_scene(
        &command(&format!(
            "/terrain.road path={reference} json='[{{\"op\":\"remove\",\"name\":\"Main\"}}]'"
        )),
        Some(root.as_path()),
        &mut scene,
    );
    assert!(remove.changed, "{remove:?}");
    assert_eq!(remove.json["roads"].as_array().unwrap().len(), 0);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn terrain_road_reports_centerline_grade_and_collision() {
    let root = project();
    let (reference, _) = create_small_terrain(&root);
    bake_all(&root);
    let mut scene = SceneGraph::new();
    let terrain = scene.add_root("Terrain");
    scene.get_mut(terrain).unwrap().terrain = Some(raf_core::terrain::TerrainComponent {
        asset: raf_core::terrain::TerrainAssetRef::new(reference.clone()),
        ..Default::default()
    });
    let road = execute_with_scene(
            &command(&format!(
                "/terrain.road path={reference} max_grade=12 json='[{{\"op\":\"add\",\"name\":\"Grade\",\"points\":[[2,2],[2,24]],\"width_m\":4}}]'"
            )),
            Some(root.as_path()),
            &mut scene,
        );
    assert!(road.changed, "{road:?}");
    let grades = road.json["grades"].as_array().expect("grade rows");
    assert_eq!(grades.len(), 1, "{road:?}");
    assert!(grades[0]["samples"].as_u64().unwrap_or(0) >= 2, "{road:?}");
    assert!(grades[0]["max_grade_percent"].is_number(), "{road:?}");
    assert!(grades[0]["collision"].is_boolean(), "{road:?}");
    assert!(road.json.get("grade_ok").is_some(), "{road:?}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn terrain_road_json_rejects_invalid_splines_without_mutating_the_scene() {
    let root = project();
    let (reference, _) = create_small_terrain(&root);
    let mut scene = SceneGraph::new();
    let terrain = scene.add_root("Terrain");
    scene.get_mut(terrain).unwrap().terrain = Some(raf_core::terrain::TerrainComponent {
        asset: raf_core::terrain::TerrainAssetRef::new(reference.clone()),
        ..Default::default()
    });
    let before = scene.clone();
    let invalid = execute_with_scene(
            &command(&format!(
                "/terrain.road path={reference} json='[{{\"op\":\"add\",\"name\":\"Bad\",\"points\":[[0,0]],\"width_m\":6}}]'"
            )),
            Some(root.as_path()),
            &mut scene,
        );
    assert_eq!(invalid.level, crate::commands::CommandLevel::Error);
    assert_eq!(
        before.all_live_ids().len(),
        scene.all_live_ids().len(),
        "invalid road batch must not mutate the scene"
    );
    let bad_json = execute_with_scene(
        &command(&format!("/terrain.road path={reference} json='not-json'")),
        Some(root.as_path()),
        &mut scene,
    );
    assert_eq!(bad_json.level, crate::commands::CommandLevel::Error);
    let _ = std::fs::remove_dir_all(root);
    let _ = Primitive::Empty;
}
