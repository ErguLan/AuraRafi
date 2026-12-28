use super::*;
use raf_core::scene::Primitive;

fn scene_with_wall() -> (SceneGraph, SceneNodeId, SceneNodeId) {
    let mut scene = SceneGraph::default();
    let mover = scene.add_root_with_primitive("Mover", Primitive::Cube);
    let wall = scene.add_root_with_primitive("Wall", Primitive::Cube);
    if let Some(node) = scene.get_mut(wall) {
        node.position = Vec3::new(3.0, 0.0, 0.0);
    }
    (scene, mover, wall)
}

#[test]
fn authoring_face_scaling_keeps_anchor_with_rotation_and_parent_scale() {
    let mut scene = SceneGraph::new();
    let parent = scene.add_root("Parent");
    scene.get_mut(parent).unwrap().scale = Vec3::new(2.0, 1.0, 3.0);
    scene.get_mut(parent).unwrap().rotation.y = 30.0;
    let id = scene.add_child_with_primitive(parent, "Capsule", Primitive::Capsule);
    scene.get_mut(id).unwrap().rotation.z = 90.0;
    let mut controller = organized_controller(id);
    controller.uniform_scale_by_default = false;
    controller.capture_gesture_start(&scene);
    let before = scene
        .world_matrix(id)
        .transform_point3(Vec3::new(0.0, -1.0, 0.0));
    scene.get_mut(id).unwrap().scale.y = 2.2;
    controller.constrain_axis_drag(&mut scene, GizmoMode::Scale, GizmoAxis::Y);
    let after = scene
        .world_matrix(id)
        .transform_point3(Vec3::new(0.0, -1.0, 0.0));
    assert!(
        (before - after).length() < 1e-4,
        "opposite face moved: {before:?} -> {after:?}"
    );
}

fn organized_controller(id: SceneNodeId) -> NativeGameViewportController {
    let mut controller = NativeGameViewportController::default();
    controller.selected = vec![id];
    controller.building_organized = true;
    controller.building_snap_step = 1.0;
    controller
}

#[test]
fn organized_translate_snaps_to_full_meters() {
    let mut scene = SceneGraph::default();
    let mover = scene.add_root_with_primitive("Mover", Primitive::Cube);
    let mut controller = organized_controller(mover);
    controller.capture_gesture_start(&scene);
    if let Some(node) = scene.get_mut(mover) {
        node.position.x = 2.37;
    }
    controller.constrain_axis_drag(&mut scene, GizmoMode::Translate, GizmoAxis::X);
    assert!(
        (scene.get(mover).unwrap().position.x - 2.0).abs() < 1e-4,
        "2.37 m of pointer motion must land on the 2 m grid line"
    );
}

#[test]
fn organized_translate_stops_flush_before_wall() {
    let (mut scene, mover, _wall) = scene_with_wall();
    let mut controller = organized_controller(mover);
    controller.capture_gesture_start(&scene);
    if let Some(node) = scene.get_mut(mover) {
        node.position.x = 7.4;
    }
    controller.constrain_axis_drag(&mut scene, GizmoMode::Translate, GizmoAxis::X);
    let x = scene.get(mover).unwrap().position.x;
    assert!(
        (x - 2.0).abs() < 1e-3,
        "mover must sit flush 1 m from the wall face, got {x}"
    );
    assert!(controller.collision_contact, "wall contact must be flagged");
}

#[test]
fn organized_translate_clamps_on_every_axis() {
    for (axis, wall_offset, drag_axis) in [
        (0usize, Vec3::new(3.0, 0.0, 0.0), GizmoAxis::X),
        (1usize, Vec3::new(0.0, 3.0, 0.0), GizmoAxis::Y),
        (2usize, Vec3::new(0.0, 0.0, 3.0), GizmoAxis::Z),
    ] {
        let mut scene = SceneGraph::default();
        let mover = scene.add_root_with_primitive("Mover", Primitive::Cube);
        let wall = scene.add_root_with_primitive("Wall", Primitive::Cube);
        if let Some(node) = scene.get_mut(wall) {
            node.position = wall_offset;
        }
        let mut controller = organized_controller(mover);
        controller.capture_gesture_start(&scene);
        let start = axis_of(scene.get(mover).unwrap().position, axis);
        if let Some(node) = scene.get_mut(mover) {
            set_axis_of(&mut node.position, axis, start + 6.4);
        }
        controller.constrain_axis_drag(&mut scene, GizmoMode::Translate, drag_axis);
        let final_value = axis_of(scene.get(mover).unwrap().position, axis);
        assert!(
            (final_value - 2.0).abs() < 1e-3,
            "axis {axis} must stop flush before the wall, got {final_value}"
        );
        assert!(
            controller.collision_contact,
            "axis {axis} must flag wall contact"
        );
    }
}

#[test]
fn organized_rotate_stays_free_without_live_walls() {
    let mut scene = SceneGraph::default();
    let mover = scene.add_root_with_primitive("Mover", Primitive::Cube);
    if let Some(node) = scene.get_mut(mover) {
        node.position = Vec3::new(6.0, 0.0, 0.0);
    }
    let wall = scene.add_root_with_primitive("Wall", Primitive::Cube);
    if let Some(node) = scene.get_mut(wall) {
        node.position = Vec3::new(0.0, 0.0, 0.0);
    }
    let mut controller = organized_controller(mover);
    controller.capture_gesture_start(&scene);
    if let Some(node) = scene.get_mut(mover) {
        node.rotation.y = 47.5;
    }
    controller.constrain_axis_drag(&mut scene, GizmoMode::Rotate, GizmoAxis::Y);
    let rotation = scene.get(mover).unwrap().rotation.y;
    assert!(
        (rotation - 45.0).abs() < 1e-3,
        "isolated entity must rotate to the 45-degree snap, got {rotation}"
    );
}

#[test]
fn organized_rotate_ignores_already_swallowed_walls() {
    // Mover resting half-inside a big floor slab: rotation must stay
    // possible because the overlap predates the gesture.
    let mut scene = SceneGraph::default();
    let mover = scene.add_root_with_primitive("Mover", Primitive::Cube);
    let floor = scene.add_root_with_primitive("Floor", Primitive::Plane);
    if let Some(node) = scene.get_mut(floor) {
        node.scale = Vec3::new(40.0, 1.0, 40.0);
    }
    let mut controller = organized_controller(mover);
    controller.capture_gesture_start(&scene);
    if let Some(node) = scene.get_mut(mover) {
        node.rotation.y = 90.0;
    }
    controller.constrain_axis_drag(&mut scene, GizmoMode::Rotate, GizmoAxis::Y);
    let rotation = scene.get(mover).unwrap().rotation.y;
    assert!(
        (rotation - 90.0).abs() < 1e-3,
        "pre-swallowed floor must not lock rotation, got {rotation}"
    );
}

#[test]
fn organized_scale_grows_in_meter_steps_and_stops_at_wall() {
    let (mut scene, mover, _wall) = scene_with_wall();
    let mut controller = organized_controller(mover);
    controller.capture_gesture_start(&scene);
    if let Some(node) = scene.get_mut(mover) {
        node.scale.x = 3.7;
    }
    controller.constrain_axis_drag(&mut scene, GizmoMode::Scale, GizmoAxis::X);
    let node = scene.get(mover).unwrap();
    // 3.7 snapped to 4.0 would reach x in [2, 6]; wall face at 2.5 caps
    // the +X face, so the allowed growth lands flush at 3.0 total size.
    assert!(
        (node.scale.x - 3.0).abs() < 1e-3,
        "scale must stop flush against the wall, got {}",
        node.scale.x
    );
}

#[test]
fn engine_settings_sync_wasd_navigation_preferences() {
    let mut controller = NativeGameViewportController::default();
    let mut settings = EngineSettings::default();
    settings.wasd_speed = 2.75;
    settings.invert_ws = true;
    settings.move_gizmo_sensitivity = 1.25;

    controller.apply_engine_settings(&settings);

    assert!((controller.wasd_speed - 2.75).abs() < f32::EPSILON);
    assert!(controller.invert_ws);
    assert!((controller.move_sensitivity - 1.25).abs() < f32::EPSILON);
}

#[test]
fn project_geometry_detail_reaches_the_viewport_renderer_options() {
    let mut controller = NativeGameViewportController::default();
    let mut settings = ProjectSettings::default();
    settings.geometry_detail = GeometryDetailMode::Detailed;

    controller.apply_project_settings(&settings);

    assert_eq!(
        controller.render_options().geometry_detail,
        GeometryDetailMode::Detailed
    );
}

#[test]
fn passive_cursor_motion_does_not_invalidate_the_viewport() {
    let mut controller = NativeGameViewportController::default();
    let mut router = InputRouter::default();
    let mut scene = SceneGraph::default();
    let mut input = InputSnapshot::default();
    input.pointer_position = Some([120.0, 80.0]);
    input.pointer_delta = [1.0, -1.0];

    let update = controller.process_input(
        &input,
        &mut router,
        ViewportInputRect::new(0.0, 0.0, 800.0, 600.0),
        &mut scene,
    );

    assert!(!update.camera_motion);
    assert!(!update.needs_redraw);
}

#[test]
fn tab_mesh_mode_converts_and_cancel_restores_the_primitive() {
    let mut scene = SceneGraph::default();
    let id = scene.add_root_with_primitive("Cube", Primitive::Cube);
    let mut controller = NativeGameViewportController::default();
    controller.selected = vec![id];

    assert!(controller.enter_mesh_edit(&mut scene));
    assert_eq!(controller.edit_mode, NativeViewportEditMode::Mesh);
    assert!(scene.get(id).unwrap().editable_mesh.is_some());

    assert!(controller.finish_mesh_edit(&mut scene, false));
    assert_eq!(controller.edit_mode, NativeViewportEditMode::Object);
    assert!(scene.get(id).unwrap().editable_mesh.is_none());
}

#[test]
fn tab_mesh_mode_apply_keeps_the_authored_topology() {
    let mut scene = SceneGraph::default();
    let id = scene.add_root_with_primitive("Cube", Primitive::Cube);
    let mut controller = NativeGameViewportController::default();
    controller.selected = vec![id];

    assert!(controller.enter_mesh_edit(&mut scene));
    controller.bridge.edit_session_mut().selected_faces = vec![0];
    assert!(controller.mesh_extrude(&mut scene));
    let faces = scene
        .get(id)
        .and_then(|node| node.editable_mesh.as_ref())
        .map(|mesh| mesh.face_count())
        .unwrap_or_default();
    assert!(faces > 12);

    assert!(!controller.finish_mesh_edit(&mut scene, true));
    assert_eq!(controller.edit_mode, NativeViewportEditMode::Object);
    assert_eq!(
        scene
            .get(id)
            .and_then(|node| node.editable_mesh.as_ref())
            .map(|mesh| mesh.face_count()),
        Some(faces)
    );
}

#[test]
fn double_right_click_adds_a_movable_point_on_the_clicked_face() {
    let mut scene = SceneGraph::default();
    let id = scene.add_root_with_primitive("Cube", Primitive::Cube);
    let mut controller = NativeGameViewportController::default();
    controller.selected = vec![id];
    assert!(controller.enter_mesh_edit(&mut scene));
    let view_proj = controller.bridge().view_projection(800.0, 600.0);
    let world = scene
        .world_matrix(id)
        .transform_point3(Vec3::new(0.0, 0.0, 0.5));
    let (pointer, _) = raf_render::math::transform::project_point(world, &view_proj, 800.0, 600.0)
        .expect("face projects on screen");
    let before = scene.get(id).unwrap().editable_mesh.as_ref().unwrap();
    let (faces, vertices) = (before.face_count(), before.vertices.len());
    assert!(controller.mesh_poke_at(&mut scene, &view_proj, [800.0, 600.0], pointer));
    let after = scene.get(id).unwrap().editable_mesh.as_ref().unwrap();
    assert_eq!(after.face_count(), faces + 2);
    assert_eq!(after.vertices.len(), vertices + 1);
    assert_eq!(
        controller.bridge.edit_session().selected_vertices.len(),
        1,
        "the inserted point becomes the active selection"
    );
}

#[test]
fn camera_navigation_reuses_the_scene_packet_with_many_objects() {
    let mut scene = SceneGraph::default();
    for index in 0..24 {
        let id = scene.add_root_with_primitive(&format!("Cube {index}"), Primitive::Cube);
        if let Some(node) = scene.get_mut(id) {
            let angle = index as f32 / 24.0 * std::f32::consts::TAU;
            node.position = Vec3::new(angle.cos() * 6.0, index as f32 * 0.1, angle.sin() * 6.0);
        }
    }
    let mut controller = NativeGameViewportController::default();
    controller.selected = vec![scene.iter().next().unwrap().0];
    controller.bridge.gizmo_mut().visible = true;
    controller.camera_navigation_active = true;

    let first = controller.build_scene_frame(&scene, [800, 600]);
    let first_hash = first.commands.content_hash();
    controller.bridge.set_orbit_angles(0.4, 0.2);
    controller.bridge.update_camera(false);
    let second = controller.build_scene_frame(&scene, [800, 600]);
    let second_hash = second.commands.content_hash();
    assert_eq!(
        first_hash, second_hash,
        "camera navigation must not invalidate the retained scene packet"
    );
}

#[test]
fn camera_navigation_keeps_the_scene_packet_content_stable() {
    let mut scene = SceneGraph::default();
    let id = scene.add_root_with_primitive("Cube", Primitive::Cube);
    let mut controller = NativeGameViewportController::default();
    controller.selected = vec![id];
    controller.bridge.gizmo_mut().visible = true;
    controller.camera_navigation_active = true;

    let first = controller.build_scene_frame(&scene, [800, 600]);
    let first_hash = first.commands.content_hash();
    controller.bridge.set_orbit_angles(0.4, 0.2);
    controller.bridge.update_camera(false);
    let second = controller.build_scene_frame(&scene, [800, 600]);
    let second_hash = second.commands.content_hash();
    assert_eq!(
        first_hash, second_hash,
        "camera navigation must not invalidate the retained scene packet"
    );
}

#[test]
fn viewport_without_terrain_keeps_the_scene_only_path() {
    let mut scene = SceneGraph::default();
    scene.add_root_with_primitive("Cube", Primitive::Cube);
    let mut controller = NativeGameViewportController::default();

    let frame = controller.build_scene_frame(&scene, [320, 200]);
    assert_eq!(frame.stats.total_entities, 1);
    assert!(
        controller
            .terrain_frame_cache
            .frame(&controller.terrain_preview)
            .is_none(),
        "a scene without terrain nodes must not build a terrain frame"
    );
}

/// Region-model terrain project: a Terrain Root document with one empty
/// default region. `with_region_pages` generates and registers the LOD0
/// region pages so the runtime preview has an authored surface to stream.
struct TerrainPreviewProject {
    root: PathBuf,
    manifest_path: PathBuf,
    region: uuid::Uuid,
}

impl TerrainPreviewProject {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "raf-editor-viewport-terrain-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(root.join("assets").join("terrain")).unwrap();
        let manifest_path = root.join("assets").join("terrain/preview.rterrain");
        let mut manifest = raf_assets::terrain::TerrainManifest {
            seed: 0x1234_5678_9ABC_DEF0,
            size_m: 128.0,
            chunk_size_m: 64.0,
            height_resolution_m: 1.0,
            height_scale_m: 8.0,
            base_height_m: 0.0,
            collision: false,
            region_model: true,
            procedural_surface: false,
            ..raf_assets::terrain::TerrainManifest::default()
        };
        let region = manifest.ensure_default_region("Preview Region");
        manifest.save_json(&manifest_path).unwrap();
        Self {
            root,
            manifest_path,
            region,
        }
    }

    fn with_region_pages() -> Self {
        let project = Self::new();
        let mut manifest =
            raf_assets::terrain::TerrainManifest::load(&project.manifest_path).unwrap();
        let builder = raf_assets::terrain::TerrainPageBuilder::new(manifest.clone()).unwrap();
        let chunks_dir = raf_assets::terrain::terrain_chunks_dir(&project.manifest_path);
        let side = manifest.chunks_per_side() as i32;
        for z in 0..side {
            for x in 0..side {
                let chunk = raf_core::terrain::ChunkCoord::new(x, z);
                let page = builder
                    .build_region_height_page(project.region, chunk, 0)
                    .unwrap();
                let bytes = page.to_bytes().unwrap();
                raf_assets::terrain::write_height_page(
                    raf_assets::terrain::height_page_path(&chunks_dir, chunk, 0),
                    &page,
                )
                .unwrap();
                manifest
                    .register_page(
                        project.region,
                        raf_core::terrain::TerrainRegionPage {
                            chunk_x: x,
                            chunk_z: z,
                            lod: 0,
                            height_checksum: raf_assets::terrain::checksum32(
                                &bytes[raf_assets::terrain::TERRAIN_HEIGHT_PAGE_HEADER_BYTES..],
                            ),
                            layer_checksum: None,
                            height_bytes: bytes.len() as u64,
                            layer_bytes: 0,
                            revision: 0,
                        },
                    )
                    .unwrap();
            }
        }
        manifest.save_json(&project.manifest_path).unwrap();
        project
    }

    fn with_single_region_page() -> Self {
        let project = Self::new();
        let mut manifest =
            raf_assets::terrain::TerrainManifest::load(&project.manifest_path).unwrap();
        let builder = raf_assets::terrain::TerrainPageBuilder::new(manifest.clone()).unwrap();
        let chunks_dir = raf_assets::terrain::terrain_chunks_dir(&project.manifest_path);
        let chunk = raf_core::terrain::ChunkCoord::new(0, 0);
        let page = builder
            .build_region_height_page(project.region, chunk, 0)
            .unwrap();
        let bytes = page.to_bytes().unwrap();
        raf_assets::terrain::write_height_page(
            raf_assets::terrain::height_page_path(&chunks_dir, chunk, 0),
            &page,
        )
        .unwrap();
        manifest
            .register_page(
                project.region,
                raf_core::terrain::TerrainRegionPage {
                    chunk_x: chunk.x,
                    chunk_z: chunk.z,
                    lod: 0,
                    height_checksum: raf_assets::terrain::checksum32(
                        &bytes[raf_assets::terrain::TERRAIN_HEIGHT_PAGE_HEADER_BYTES..],
                    ),
                    layer_checksum: None,
                    height_bytes: bytes.len() as u64,
                    layer_bytes: 0,
                    revision: 0,
                },
            )
            .unwrap();
        manifest.save_json(&project.manifest_path).unwrap();
        project
    }
}

impl Drop for TerrainPreviewProject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn scene_with_terrain_region(
    project: &TerrainPreviewProject,
) -> (SceneGraph, raf_core::scene::SceneNodeId) {
    use raf_core::terrain::{TerrainAssetRef, TerrainComponent, TerrainRegionComponent};

    let mut scene = SceneGraph::default();
    let id = scene.add_root("Terrain");
    if let Some(node) = scene.get_mut(id) {
        node.terrain = Some(TerrainComponent {
            asset: TerrainAssetRef::new("terrain/preview.rterrain"),
            view_distance_m: 96.0,
            collision: false,
            ..TerrainComponent::default()
        });
        node.terrain_root = true;
        node.is_folder = true;
        node.locked = true;
    }
    let root_uuid = scene.get(id).unwrap().uuid;
    let region_id = scene.add_child(id, "Preview Region");
    if let Some(node) = scene.get_mut(region_id) {
        node.is_folder = true;
        node.terrain_region = Some(TerrainRegionComponent::new(root_uuid, project.region));
        node.semantic_role = Some("terrain.region".to_string());
    }
    (scene, id)
}

fn wait_for_render_pages(
    preview: &mut RuntimeTerrainSet,
    scene: &SceneGraph,
    focus: Vec3,
    pages: usize,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        preview.update(scene, focus);
        if preview
            .render_nodes()
            .map(|node| node.page_count())
            .max()
            .unwrap_or(0)
            >= pages
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("render pages did not settle within the timeout");
}

#[test]
fn terrain_frame_cache_reuses_and_invalidates_resident_pages() {
    let project = TerrainPreviewProject::with_region_pages();
    let (mut scene, id) = scene_with_terrain_region(&project);
    let focus = Vec3::new(32.0, 0.0, 32.0);
    let mut preview = RuntimeTerrainSet::default();
    preview.prepare(&scene, &project.root, focus);
    wait_for_render_pages(&mut preview, &scene, focus, 1);
    let first_chunks = {
        let mut cache = TerrainFrameCache::default();
        let first = cache.frame(&preview).map(|frame| frame.len()).unwrap_or(0);
        assert!(first > 0, "resident pages must build a terrain frame");
        let repeated = cache.frame(&preview).map(|frame| frame.len()).unwrap_or(0);
        assert_eq!(repeated, first, "unchanged pages must reuse the frame");

        // A component edit reloads the runtime node and empties its
        // resident page map, which must invalidate the retained frame.
        scene
            .get_mut(id)
            .and_then(|node| node.terrain.as_mut())
            .unwrap()
            .view_distance_m = 2048.0;
        preview.update(&scene, focus);
        let changed = cache.frame(&preview).map(|frame| frame.len()).unwrap_or(0);
        assert_ne!(
            changed, first,
            "a reloaded terrain node must rebuild the frame"
        );
        first
    };
    assert!(first_chunks > 0);
}

#[test]
fn empty_region_preview_renders_no_flat_plane_until_authored() {
    let project = TerrainPreviewProject::new();
    let (scene, _) = scene_with_terrain_region(&project);
    let focus = Vec3::new(32.0, 0.0, 32.0);
    let mut preview = RuntimeTerrainSet::default();
    preview.prepare(&scene, &project.root, focus);
    for _ in 0..8 {
        preview.update(&scene, focus);
    }
    assert!(preview.has_nodes());
    let manifest =
        raf_assets::terrain::TerrainManifest::load(&project.manifest_path).expect("manifest");
    assert!(
        manifest.authored_chunks().is_empty(),
        "an empty region owns no page records"
    );
    assert!(manifest.canvas_chunks().is_empty());
    let page_count: usize = preview.render_nodes().map(|node| node.page_count()).sum();
    assert_eq!(page_count, 0, "an empty region renders as nothing");
    let mut cache = TerrainFrameCache::default();
    let chunks = cache.frame(&preview).map(|frame| frame.len()).unwrap_or(0);
    assert_eq!(chunks, 0, "no flat plane mesh is built for an empty region");
}

#[test]
fn authored_region_preview_streams_flat_canvas_around_written_page() {
    let project = TerrainPreviewProject::with_single_region_page();
    let (scene, _) = scene_with_terrain_region(&project);
    let focus = Vec3::new(32.0, 0.0, 32.0);
    let mut preview = RuntimeTerrainSet::default();
    preview.prepare(&scene, &project.root, focus);
    wait_for_render_pages(&mut preview, &scene, focus, 4);
    let manifest =
        raf_assets::terrain::TerrainManifest::load(&project.manifest_path).expect("manifest");
    assert_eq!(manifest.authored_chunks().len(), 1);
    let pages: Vec<_> = preview
        .render_nodes()
        .flat_map(|node| node.pages().cloned().collect::<Vec<_>>())
        .collect();
    assert_eq!(
        pages.len(),
        4,
        "the whole authored region streams as one flat canvas"
    );
    let flat_chunks = pages
        .iter()
        .filter(|page| {
            page.heights.iter().all(|raw| {
                let height = raf_core::terrain::dequantize_height_m(
                    *raw,
                    page.base_height_m,
                    page.height_scale_m,
                );
                height.abs() < 1.0e-2
            })
        })
        .count();
    assert!(
        flat_chunks >= 3,
        "untouched canvas chunks stay flat at the base height"
    );
    let mut cache = TerrainFrameCache::default();
    let frame = cache.frame(&preview).expect("the terrain node exists");
    assert!(frame.len() > 0, "the canvas builds chunk meshes");
}

#[test]
fn viewport_passes_resident_terrain_pages_to_the_renderer() {
    let project = TerrainPreviewProject::with_region_pages();
    let (scene, _) = scene_with_terrain_region(&project);
    let focus = Vec3::new(32.0, 0.0, 32.0);
    let mut controller = NativeGameViewportController::default();
    controller.set_project_asset_root(Some(&project.root));
    controller
        .terrain_preview
        .prepare(&scene, &project.root, focus);
    wait_for_render_pages(&mut controller.terrain_preview, &scene, focus, 1);
    assert!(
        controller
            .terrain_preview
            .render_nodes()
            .any(|node| node.page_count() > 0),
        "the preview must stream at least one render page"
    );
    controller.terrain_signature = terrain_preview_signature(&scene, &project.root);
    assert!(controller.terrain_signature.is_some());
    controller.terrain_last_update = Some(Instant::now());
    controller.bridge.set_camera_target(focus);
    controller.bridge.set_orbit_angles(0.0, 1.2);
    controller.bridge.set_orbit_distance(90.0);
    controller.bridge.update_camera(false);

    let mut without = NativeGameViewportController::default();
    let without_frame = without.build_scene_frame(&scene, [256, 256]);
    let with_frame = controller.build_scene_frame(&scene, [256, 256]);
    assert!(
        with_frame.stats.triangles_rendered > without_frame.stats.triangles_rendered,
        "resident terrain must add triangles to the editor viewport"
    );
}

#[test]
fn look_through_rejects_nodes_without_a_game_camera() {
    let mut scene = SceneGraph::default();
    let plain = scene.add_root_with_primitive("Plain", Primitive::Cube);
    let mut controller = NativeGameViewportController::default();

    controller.set_look_through(&scene, Some(plain));
    assert!(!controller.look_through_active());

    if let Some(node) = scene.get_mut(plain) {
        node.game_camera = Some(raf_core::runtime_config::GameCamera::default());
    }
    controller.set_look_through(&scene, Some(plain));
    assert!(controller.look_through_active());
    assert!(controller.look_through_camera(&scene).is_some());
}
