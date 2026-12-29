//! Runtime terrain integration tests: determinism, shared edges, LOD0 miss
//! behavior, budgets, and raycasts.

use super::*;
use raf_assets::terrain::{
    bake_manifest_pages, height_page_path, terrain_chunks_dir, write_height_page,
    TerrainBakeOptions, TerrainDiskConfig, TerrainPageDisk,
};
use raf_core::terrain::{
    quantize_height_m, RoadComponent, RoadSpline, TerrainAssetRef, TerrainAutoRule,
    TerrainGeneratorParams, TerrainLayerDef, TerrainNoiseKind, TerrainRegionBounds,
    TerrainRegionRecord, TerrainWorldExtent, TERRAIN_ENDLESS_MAX_CHUNK_COORD,
};
use raf_core::SceneGraph;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const TEST_ASSET: &str = "terrain/test.rterrain";

struct Project {
    root: PathBuf,
}

impl Project {
    fn empty() -> Self {
        let root = std::env::temp_dir().join(format!(
            "raf-runtime-terrain-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        fs::create_dir_all(root.join("assets")).unwrap();
        Self { root }
    }

    fn with_manifest(manifest: &TerrainManifest) -> Self {
        let project = Self::empty();
        let path = project.root.join("assets").join(TEST_ASSET);
        manifest.save_json(&path).unwrap();
        project
    }

    fn root(&self) -> &Path {
        &self.root
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn test_manifest(size_m: f32, chunk_size_m: f32) -> TerrainManifest {
    TerrainManifest {
        seed: 0x1234_5678_9ABC_DEF0,
        size_m,
        chunk_size_m,
        height_resolution_m: 1.0,
        height_scale_m: 8.0,
        base_height_m: 2.0,
        generator: TerrainGeneratorParams {
            frequency: 0.06,
            octaves: 3,
            lacunarity: 2.0,
            gain: 0.5,
            ..TerrainGeneratorParams::default()
        },
        collision: true,
        ..TerrainManifest::default()
    }
}

fn terrain_component(collision: bool) -> TerrainComponent {
    TerrainComponent {
        asset: TerrainAssetRef::new(TEST_ASSET),
        view_distance_m: 96.0,
        collision,
        height_exaggeration: 1.0,
        ..TerrainComponent::default()
    }
}

fn scene_with_terrain(component: TerrainComponent) -> SceneGraph {
    let mut scene = SceneGraph::new();
    let id = scene.add_root("Terrain");
    scene.get_mut(id).unwrap().terrain = Some(component);
    scene
}

fn scene_with_terrain_transform(
    component: TerrainComponent,
    position: Vec3,
    rotation: Vec3,
    scale: Vec3,
) -> (SceneGraph, SceneNodeId) {
    let mut scene = SceneGraph::new();
    let id = scene.add_root("Terrain");
    let node = scene.get_mut(id).unwrap();
    node.terrain = Some(component);
    node.position = position;
    node.rotation = rotation;
    node.scale = scale;
    (scene, id)
}

fn layered_manifest() -> TerrainManifest {
    let mut manifest = test_manifest(128.0, 64.0);
    manifest.layers = vec![
        TerrainLayerDef {
            material: "materials/grass.rafmat".to_string(),
            ..TerrainLayerDef::default()
        },
        TerrainLayerDef {
            material: "materials/rock.rafmat".to_string(),
            friction: 0.6,
            ..TerrainLayerDef::default()
        },
    ];
    manifest.auto_rules = vec![TerrainAutoRule {
        layer: 1,
        min_slope_deg: 15.0,
        max_slope_deg: 90.0,
        min_height_m: -100.0,
        max_height_m: 100.0,
        feather: 2.0,
    }];
    manifest
}

fn wait_for_pages(terrain: &mut RuntimeTerrainSet, scene: &SceneGraph, focus: Vec3, pages: usize) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        terrain.update(scene, focus);
        let snapshot = terrain.snapshot();
        if snapshot
            .nodes
            .first()
            .is_some_and(|node| node.resident_pages >= pages)
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("terrain pages did not settle within the timeout");
}

fn wait_for_render_pages(
    terrain: &mut RuntimeTerrainSet,
    scene: &SceneGraph,
    focus: Vec3,
    pages: usize,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        terrain.update(scene, focus);
        if terrain
            .nodes
            .values()
            .any(|node| node.render.len() >= pages)
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("render pages did not settle within the timeout");
}

#[test]
fn runtime_terrain_missing_asset_is_reported_without_collision() {
    let project = Project::empty();
    let scene = scene_with_terrain(terrain_component(true));
    let mut terrain = RuntimeTerrainSet::default();
    let messages = terrain.prepare(&scene, project.root(), Vec3::new(32.0, 0.0, 32.0));
    assert!(!messages.is_empty());
    let snapshot = terrain.snapshot();
    assert!(snapshot.nodes.is_empty());
    assert_eq!(snapshot.failures.len(), 1);
    assert!(terrain.height_at(32.0, 32.0).is_none());
    assert!(!terrain.has_nodes());
}

#[test]
fn runtime_terrain_height_sampling_matches_page_triangles_and_is_deterministic() {
    let manifest = test_manifest(128.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let mut first = RuntimeTerrainSet::default();
    let messages = first.prepare(&scene, project.root(), Vec3::new(32.0, 0.0, 32.0));
    assert!(messages.is_empty(), "{messages:?}");
    let mut second = RuntimeTerrainSet::default();
    second.prepare(&scene, project.root(), Vec3::new(32.0, 0.0, 32.0));

    let generator = TerrainGenerator::new(
        manifest.seed,
        manifest.generator,
        manifest.base_height_m,
        manifest.height_scale_m,
    )
    .unwrap();
    let field = generator
        .generate_chunk(ChunkCoord::new(0, 0), 64.0, 1.0, TERRAIN_PAGE_HALO)
        .unwrap();
    let page =
        TerrainHeightPage::from_field(ChunkCoord::new(0, 0), 0, TERRAIN_PAGE_HALO, &field).unwrap();
    let field = page.to_height_field().unwrap();
    let points = [
        (0.5f32, 0.5f32),
        (10.25, 20.75),
        (32.0, 32.0),
        (63.5, 1.25),
        (1.0, 63.0),
        (40.0, 12.0),
    ];
    for (x, z) in points {
        let expected = field.sample_surface(x, z);
        let actual = first.height_at(x, z).expect("resident critical page");
        assert!(
            (actual - expected.height_m).abs() < 1.0e-4,
            "({x}, {z}): runtime {actual} vs page {}",
            expected.height_m
        );
        let repeated = first.height_at(x, z).unwrap();
        assert_eq!(actual, repeated);
        let other = second.height_at(x, z).expect("deterministic second set");
        assert_eq!(actual, other);
    }
}

#[test]
fn runtime_terrain_shared_chunk_edges_match_with_a_translated_origin() {
    let manifest = test_manifest(128.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let (scene, _) = scene_with_terrain_transform(
        terrain_component(true),
        Vec3::new(10.0, 0.0, -20.0),
        Vec3::ZERO,
        Vec3::ONE,
    );
    let mut terrain = RuntimeTerrainSet::default();
    let focus = Vec3::new(10.0 + 64.0, 0.0, -20.0 + 32.0);
    terrain.prepare(&scene, project.root(), focus);
    let node = terrain.nodes.values().next().expect("terrain node");
    let left = node
        .critical
        .get(&ChunkCoord::new(0, 0))
        .expect("left critical page");
    let right = node
        .critical
        .get(&ChunkCoord::new(1, 0))
        .expect("right critical page");
    for row in 0..=64 {
        assert_eq!(
            left.height.interior_height_m(64, row),
            right.height.interior_height_m(0, row),
            "edge row {row}"
        );
    }
}

#[test]
fn runtime_terrain_height_exaggeration_is_baked_into_pages() {
    let manifest = test_manifest(128.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let mut plain = RuntimeTerrainSet::default();
    plain.prepare(&scene, project.root(), Vec3::new(32.0, 0.0, 32.0));

    let mut stretched_component = terrain_component(true);
    stretched_component.height_exaggeration = 2.0;
    let stretched_scene = scene_with_terrain(stretched_component);
    let mut stretched = RuntimeTerrainSet::default();
    stretched.prepare(&stretched_scene, project.root(), Vec3::new(32.0, 0.0, 32.0));

    for (x, z) in [(4.0f32, 6.0f32), (32.0, 32.0), (60.0, 20.0)] {
        let plain_height = plain.height_at(x, z).expect("plain page");
        let doubled = stretched.height_at(x, z).expect("stretched page");
        let expected = manifest.base_height_m + (plain_height - manifest.base_height_m) * 2.0;
        assert!(
            (doubled - expected).abs() < 0.02,
            "exaggeration mismatch: {doubled} vs {expected}"
        );
    }
}

#[test]
fn runtime_terrain_raycast_hits_and_misses_are_bounded() {
    let manifest = test_manifest(128.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let mut terrain = RuntimeTerrainSet::default();
    terrain.prepare(&scene, project.root(), Vec3::new(32.0, 0.0, 32.0));

    let height = terrain.height_at(32.0, 32.0).unwrap();
    let down = terrain
        .raycast(Vec3::new(32.0, 100.0, 32.0), Vec3::NEG_Y, 200.0)
        .expect("downward ray hits the resident page");
    assert!((down.distance_m - (100.0 - height)).abs() < 1.0e-2);
    assert!((down.point.y - height).abs() < 1.0e-2);
    assert!(down.normal.y > 0.5);
    assert_eq!(down.chunk, ChunkCoord::new(0, 0));

    assert!(terrain
        .raycast(Vec3::new(32.0, 100.0, 32.0), Vec3::Y, 200.0)
        .is_none());
    assert!(terrain
        .raycast(Vec3::new(400.0, 100.0, 400.0), Vec3::NEG_Y, 200.0)
        .is_none());
    assert!(terrain
        .raycast(Vec3::new(32.0, 100.0, 32.0), Vec3::NEG_Y, 10.0)
        .is_none());
}

#[test]
fn runtime_terrain_missing_page_is_a_none_result_not_a_flat_plane() {
    let manifest = test_manifest(256.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let mut terrain = RuntimeTerrainSet::default();
    terrain.prepare(&scene, project.root(), Vec3::new(32.0, 0.0, 32.0));
    for _ in 0..3 {
        terrain.update(&scene, Vec3::new(32.0, 0.0, 32.0));
    }
    assert!(terrain.height_at(200.0, 200.0).is_none());
    assert!(terrain.sample_at(200.0, 200.0).is_none());
    assert!(terrain
        .raycast(Vec3::new(200.0, 100.0, 200.0), Vec3::NEG_Y, 200.0)
        .is_none());
}

#[test]
fn runtime_terrain_page_builds_are_capped_per_update() {
    let manifest = test_manifest(256.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let mut component = terrain_component(true);
    component.view_distance_m = 256.0;
    let scene = scene_with_terrain(component);
    let mut terrain = RuntimeTerrainSet::default();
    let messages = terrain.prepare(&scene, project.root(), Vec3::new(96.0, 0.0, 96.0));
    assert!(!messages.is_empty(), "spawn must report the critical cap");
    let snapshot = terrain.snapshot();
    let node = &snapshot.nodes[0];
    assert!(node.spawn_critical_builds <= TERRAIN_CRITICAL_SPAWN_BUILD_LIMIT);
    assert!(node.critical_pages <= TERRAIN_CRITICAL_SPAWN_BUILD_LIMIT);

    for step in 0..6 {
        let focus = Vec3::new(160.0 + step as f32, 0.0, 160.0);
        terrain.update(&scene, focus);
        let snapshot = terrain.snapshot();
        for node in &snapshot.nodes {
            assert!(
                node.builds_last_update <= TERRAIN_MAX_PAGE_BUILDS_PER_UPDATE,
                "builds {} at step {step}",
                node.builds_last_update
            );
        }
    }
}

#[test]
fn runtime_terrain_capsule_support_and_box_penetration_resolve_vertically() {
    let manifest = test_manifest(128.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let mut terrain = RuntimeTerrainSet::default();
    terrain.prepare(&scene, project.root(), Vec3::new(32.0, 0.0, 32.0));
    let collision = terrain.collision();
    let height = collision.height_at(32.0, 32.0).unwrap();
    let sample = collision.sample_at(32.0, 32.0).unwrap();
    assert!(sample.slope_degrees.is_finite());
    assert!((0.0..=90.0).contains(&sample.slope_degrees));
    assert!(sample.normal.is_finite());

    let center = Vec3::new(32.0, height + 1.0 + 1.0, 32.0);
    let support = collision
        .capsule_support(center, Vec3::Y, 2.0, 45.0, 0.1)
        .expect("resident page support");
    assert!(!support.supported);
    assert!((support.gap_m - 1.0).abs() < 1.0e-2);
    let touching = collision
        .capsule_support(center - Vec3::Y * 1.05, Vec3::Y, 2.0, 45.0, 0.1)
        .expect("resident page support");
    assert!(touching.supported);

    let corners = [(31.0f32, 31.0f32), (33.0, 31.0), (31.0, 33.0), (33.0, 33.0)];
    let min_corner = corners
        .iter()
        .filter_map(|(x, z)| collision.height_at(*x, *z))
        .fold(f32::INFINITY, f32::min);
    assert!(min_corner.is_finite());
    let bounds = raf_core::scene::Aabb {
        min: Vec3::new(31.0, min_corner - 0.5, 31.0),
        max: Vec3::new(33.0, min_corner + 0.5, 33.0),
    };
    let penetration = collision.box_penetration(bounds).expect("box penetrates");
    assert!(penetration.depth_m >= 0.5 - 1.0e-3);
    let (correction, _) = collision
        .resolve_box_penetration(bounds)
        .expect("box correction");
    assert!((correction.y - penetration.depth_m - 1.0e-4).abs() < 1.0e-5);
    assert!(correction.x.abs() < 1.0e-6 && correction.z.abs() < 1.0e-6);
}

#[test]
fn runtime_terrain_without_nodes_is_a_noop() {
    let mut terrain = RuntimeTerrainSet::default();
    assert!(terrain.update(&SceneGraph::new(), Vec3::ZERO).is_empty());
    let snapshot = terrain.snapshot();
    assert!(snapshot.nodes.is_empty());
    assert!(snapshot.failures.is_empty());
    assert!(terrain.height_at(0.0, 0.0).is_none());
    assert!(!terrain.has_nodes());
}

#[test]
fn runtime_terrain_unloads_nodes_that_disappear() {
    let manifest = test_manifest(128.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let mut scene = scene_with_terrain(terrain_component(true));
    let mut terrain = RuntimeTerrainSet::default();
    terrain.prepare(&scene, project.root(), Vec3::new(32.0, 0.0, 32.0));
    assert_eq!(terrain.snapshot().nodes.len(), 1);
    let id = scene
        .iter()
        .find(|(_, node)| node.terrain.is_some())
        .map(|(id, _)| id)
        .unwrap();
    scene.remove_node(id);
    terrain.update(&scene, Vec3::new(32.0, 0.0, 32.0));
    assert!(terrain.snapshot().nodes.is_empty());
    assert!(terrain.height_at(32.0, 32.0).is_none());
}

#[test]
fn runtime_terrain_global_build_budget_is_shared_between_nodes() {
    let manifest = test_manifest(256.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let mut scene = SceneGraph::new();
    for name in ["Terrain A", "Terrain B"] {
        let id = scene.add_root(name);
        scene.get_mut(id).unwrap().terrain = Some(terrain_component(true));
    }
    let mut terrain = RuntimeTerrainSet::default();
    terrain.prepare(&scene, project.root(), Vec3::new(96.0, 0.0, 96.0));
    let snapshot = terrain.snapshot();
    assert_eq!(snapshot.nodes.len(), 2);
    assert!(snapshot.nodes[0].uuid < snapshot.nodes[1].uuid);
    for _ in 0..6 {
        terrain.update(&scene, Vec3::new(128.0, 0.0, 128.0));
        let snapshot = terrain.snapshot();
        let total: usize = snapshot
            .nodes
            .iter()
            .map(|node| node.builds_last_update)
            .sum();
        assert!(
            total <= TERRAIN_MAX_PAGE_BUILDS_PER_UPDATE,
            "global builds {total}"
        );
    }
}

#[test]
fn runtime_terrain_respects_asset_and_component_collision_flags() {
    for (manifest_collision, component_collision) in [(true, false), (false, true), (false, false)]
    {
        let mut manifest = test_manifest(128.0, 64.0);
        manifest.collision = manifest_collision;
        let project = Project::with_manifest(&manifest);
        let scene = scene_with_terrain(terrain_component(component_collision));
        let mut terrain = RuntimeTerrainSet::default();
        terrain.prepare(&scene, project.root(), Vec3::new(32.0, 0.0, 32.0));
        assert!(terrain.has_nodes());
        assert!(terrain.height_at(32.0, 32.0).is_none());
    }
}

fn resident_render_pages(terrain: &RuntimeTerrainSet) -> usize {
    terrain.render_nodes().map(|node| node.page_count()).sum()
}

#[test]
fn runtime_terrain_render_revision_tracks_render_pages_only() {
    let manifest = test_manifest(128.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let mut terrain = RuntimeTerrainSet::default();
    terrain.prepare(&scene, project.root(), Vec3::new(32.0, 0.0, 32.0));
    let after_prepare = terrain.render_revision();
    assert_eq!(terrain.render_nodes().count(), 1);

    // Critical pages are already renderable; streamer ticks then install their
    // LOD0 render pages and keep the revision moving.
    wait_for_render_pages(&mut terrain, &scene, Vec3::new(32.0, 0.0, 32.0), 1);
    assert!(
        resident_render_pages(&terrain) > 0,
        "streamer should install render pages"
    );
    assert!(
        terrain.render_revision() > after_prepare,
        "loading render pages must advance the render revision"
    );

    // A fixed focus converges; once nothing loads, unloads or upgrades, the
    // revision must stop moving even though update() keeps running.
    let mut stable_ticks = 0;
    for _ in 0..64 {
        let before = terrain.render_revision();
        terrain.update(&scene, Vec3::new(32.0, 0.0, 32.0));
        if terrain.render_revision() == before {
            stable_ticks += 1;
            if stable_ticks >= 3 {
                break;
            }
        } else {
            stable_ticks = 0;
        }
    }
    assert!(
        stable_ticks >= 3,
        "terrain render pages should settle at a fixed focus"
    );
    let settled = terrain.render_revision();
    terrain.update(&scene, Vec3::new(32.0, 0.0, 32.0));
    assert_eq!(
        terrain.render_revision(),
        settled,
        "a no-op tick must not advance the render revision"
    );

    // Leaving the terrain unloads its pages; that is a render change.
    let before_unload = terrain.render_revision();
    let far = Vec3::new(10_000.0, 0.0, 10_000.0);
    for _ in 0..64 {
        terrain.update(&scene, far);
        if resident_render_pages(&terrain) == 0 {
            break;
        }
    }
    assert_eq!(
        resident_render_pages(&terrain),
        0,
        "pages outside the view should unload"
    );
    assert!(
        terrain.render_revision() > before_unload,
        "unloading render pages must advance the render revision"
    );
}

#[test]
fn runtime_terrain_render_view_exposes_metadata_and_resident_pages() {
    let manifest = test_manifest(128.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let mut terrain = RuntimeTerrainSet::default();
    terrain.prepare(&scene, project.root(), Vec3::new(32.0, 0.0, 32.0));
    for _ in 0..32 {
        terrain.update(&scene, Vec3::new(32.0, 0.0, 32.0));
        if resident_render_pages(&terrain) > 0 {
            break;
        }
    }

    let snapshot = terrain.snapshot();
    let expected: std::collections::BTreeSet<(i32, i32, u8)> = snapshot.nodes[0]
        .render_chunks
        .iter()
        .map(|chunk| (chunk.chunk.x, chunk.chunk.z, chunk.lod))
        .collect();
    assert!(!expected.is_empty());
    let mut visited = std::collections::BTreeSet::new();
    let views: Vec<_> = terrain.render_nodes().collect();
    assert_eq!(views.len(), 1);
    let view = &views[0];
    assert_eq!(view.uuid, snapshot.nodes[0].uuid);
    assert_eq!(view.file, TEST_ASSET);
    assert_eq!(view.origin, [0.0, 0.0]);
    assert_eq!(view.chunk_size_m, manifest.chunk_size_m);
    assert_eq!(view.resolution_m, manifest.height_resolution_m);
    assert_eq!(view.layers, manifest.layers.as_slice());
    assert_eq!(view.max_lod, snapshot.nodes[0].max_lod);
    assert_eq!(view.transform, Mat4::IDENTITY);
    assert_eq!(view.page_count(), expected.len());
    for page in view.pages() {
        visited.insert((page.chunk.x, page.chunk.z, page.lod));
    }
    assert_eq!(visited, expected);
}

#[test]
fn runtime_terrain_transform_matches_page_sampling_and_raycast() {
    let manifest = test_manifest(128.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let position = Vec3::new(10.0, 5.0, -20.0);
    let rotation = Vec3::new(0.0, 90.0, 0.0);
    let scale = Vec3::new(2.0, 2.0, 2.0);
    let (scene, terrain_id) =
        scene_with_terrain_transform(terrain_component(true), position, rotation, scale);
    let world = scene.world_matrix(terrain_id);
    let focus = world.transform_point3(Vec3::new(32.0, 0.0, 32.0));
    let mut terrain = RuntimeTerrainSet::default();
    let messages = terrain.prepare(&scene, project.root(), focus);
    assert!(messages.is_empty(), "{messages:?}");

    let generator = TerrainGenerator::new(
        manifest.seed,
        manifest.generator,
        manifest.base_height_m,
        manifest.height_scale_m,
    )
    .unwrap();
    let field = generator
        .generate_chunk(ChunkCoord::new(0, 0), 64.0, 1.0, TERRAIN_PAGE_HALO)
        .unwrap();
    let local = field.sample_surface(32.0, 32.0);
    let expected_y = position.y + scale.y * local.height_m;
    let actual = terrain
        .height_at(focus.x, focus.z)
        .expect("transformed page");
    assert!(
        (actual - expected_y).abs() < 0.02,
        "transformed sampling mismatch: {actual} vs {expected_y}"
    );
    let sample = terrain.sample_at(focus.x, focus.z).expect("sample");
    assert!(sample.normal.y > 0.0);
    assert!(sample.normal.is_finite());

    let down = terrain
        .raycast(
            Vec3::new(focus.x, expected_y + 50.0, focus.z),
            Vec3::NEG_Y,
            100.0,
        )
        .expect("transformed raycast");
    assert!(
        (down.point.y - expected_y).abs() < 0.02,
        "raycast y {} vs {expected_y}",
        down.point.y
    );

    let mut second = RuntimeTerrainSet::default();
    second.prepare(&scene, project.root(), focus);
    assert_eq!(
        terrain.height_at(focus.x, focus.z),
        second.height_at(focus.x, focus.z)
    );
}

#[test]
fn runtime_terrain_rejects_non_uniform_xz_scale_and_pitch() {
    let manifest = test_manifest(128.0, 64.0);
    let project = Project::with_manifest(&manifest);
    for (rotation, scale) in [
        (Vec3::ZERO, Vec3::new(2.0, 1.0, 1.5)),
        (Vec3::ZERO, Vec3::new(2.0, 3.0, 2.0)),
        (Vec3::new(20.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)),
        (Vec3::new(0.0, 0.0, 20.0), Vec3::new(1.0, 1.0, 1.0)),
    ] {
        let (scene, _) = scene_with_terrain_transform(
            terrain_component(true),
            Vec3::new(4.0, 0.0, 4.0),
            rotation,
            scale,
        );
        let mut terrain = RuntimeTerrainSet::default();
        let messages = terrain.prepare(&scene, project.root(), Vec3::new(32.0, 0.0, 32.0));
        assert!(!messages.is_empty(), "invalid transform must be reported");
        assert!(terrain.snapshot().nodes.is_empty());
        assert_eq!(terrain.snapshot().failures.len(), 1);
        assert!(terrain.height_at(32.0, 32.0).is_none());
    }
}

#[test]
fn runtime_terrain_road_carve_applies_to_critical_and_render_pages() {
    let mut manifest = test_manifest(256.0, 64.0);
    manifest.height_scale_m = 24.0;
    let project = Project::with_manifest(&manifest);
    let mut component = terrain_component(true);
    component.view_distance_m = 160.0;
    let mut scene = scene_with_terrain(component.clone());
    let terrain_id = scene
        .iter()
        .find(|(_, node)| node.terrain.is_some())
        .map(|(id, _)| id)
        .unwrap();
    let road_id = scene.add_child(terrain_id, "Road");
    scene.get_mut(road_id).unwrap().road = Some(RoadComponent::new(RoadSpline {
        points: vec![[-16.0, 128.0], [272.0, 128.0]],
        width_m: 8.0,
        shoulder_m: 2.0,
        priority: 3,
        sample_step_m: 1.0,
        carve_depth_m: 3.0,
    }));

    let plain_scene = scene_with_terrain(component);
    let focus = Vec3::new(128.0, 0.0, 128.0);
    let mut plain = RuntimeTerrainSet::default();
    plain.prepare(&plain_scene, project.root(), focus);
    wait_for_pages(&mut plain, &plain_scene, focus, 16);

    let mut carved = RuntimeTerrainSet::default();
    let messages = carved.prepare(&scene, project.root(), focus);
    assert!(
        !messages.iter().any(|message| message.contains("road")),
        "{messages:?}"
    );
    assert_eq!(carved.snapshot().nodes[0].roads, 1);

    wait_for_pages(&mut carved, &scene, focus, 16);
    let plain_center = plain.height_at(128.0, 128.0).expect("plain center");
    let carved_center = carved.height_at(128.0, 128.0).expect("carved center");
    assert!(
        (plain_center - carved_center - 3.0).abs() < 0.05,
        "center carve {} vs {}",
        plain_center,
        carved_center
    );
    let plain_far = plain.height_at(32.0, 128.0).expect("plain far");
    let carved_far = carved.height_at(32.0, 128.0).expect("carved far");
    assert!(
        (plain_far - carved_far - 3.0).abs() < 0.05,
        "render-page carve {} vs {}",
        plain_far,
        carved_far
    );
    // The carve function is continuous across the chunk edge.
    let left = carved.height_at(63.999, 128.0).expect("left edge");
    let right = carved.height_at(64.001, 128.0).expect("right edge");
    assert!(
        (left - right).abs() < 0.01,
        "edge discontinuity {left} vs {right}"
    );
}

#[test]
fn runtime_terrain_invalid_and_orphan_roads_are_reported() {
    let manifest = test_manifest(128.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let mut scene = scene_with_terrain(terrain_component(true));
    let terrain_id = scene
        .iter()
        .find(|(_, node)| node.terrain.is_some())
        .map(|(id, _)| id)
        .unwrap();
    let invalid_id = scene.add_child(terrain_id, "Invalid Road");
    scene.get_mut(invalid_id).unwrap().road = Some(RoadComponent::new(RoadSpline {
        points: vec![[0.0, 0.0]],
        ..RoadSpline::default()
    }));
    let orphan_id = scene.add_root("Orphan Road");
    scene.get_mut(orphan_id).unwrap().road = Some(RoadComponent::new(RoadSpline {
        points: vec![[0.0, 0.0], [10.0, 0.0]],
        ..RoadSpline::default()
    }));
    let mut terrain = RuntimeTerrainSet::default();
    let messages = terrain.prepare(&scene, project.root(), Vec3::new(32.0, 0.0, 32.0));
    assert!(
        terrain.has_nodes(),
        "invalid roads must not remove the terrain"
    );
    assert_eq!(terrain.snapshot().nodes[0].roads, 0);
    assert!(
        messages.iter().any(|message| message.contains("invalid")),
        "{messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("not parented")),
        "{messages:?}"
    );
    assert!(terrain.height_at(32.0, 32.0).is_some());
}

#[test]
fn runtime_terrain_generates_layer_pages_beside_height_pages() {
    let manifest = layered_manifest();
    let project = Project::with_manifest(&manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let focus = Vec3::new(32.0, 0.0, 32.0);
    let mut terrain = RuntimeTerrainSet::default();
    terrain.prepare(&scene, project.root(), focus);
    wait_for_pages(&mut terrain, &scene, focus, 4);
    let snapshot = terrain.snapshot();
    let node = &snapshot.nodes[0];
    assert!(node.layer_pages > 0, "runtime must generate RTW1 pages");
    assert!(node.page_bytes > node.stats.resident_bytes);
    let view = terrain.render_nodes().next().expect("render node");
    assert!(view.layer_page_count() > 0);
    let page = view
        .layer_page(ChunkCoord::new(0, 0))
        .expect("layer page for chunk 0");
    assert_eq!(page.layer_count as usize, manifest.layers.len());
    let weights = page
        .weights_at(page.halo as usize, page.halo as usize)
        .unwrap();
    assert!((weights.iter().sum::<f32>() - 1.0).abs() < 1.0e-4);
}

#[test]
fn runtime_terrain_prefers_baked_disk_pages() {
    let manifest = test_manifest(128.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let manifest_path = project.root().join("assets").join(TEST_ASSET);
    let chunks = terrain_chunks_dir(&manifest_path);
    let report = bake_manifest_pages(
        &manifest,
        &chunks,
        TerrainBakeOptions {
            max_lod: Some(0),
            include_layers: true,
            max_pages: 64,
        },
    )
    .expect("bake");
    assert_eq!(report.height_pages, 4);
    assert_eq!(report.layer_pages, 0);

    let scene = scene_with_terrain(terrain_component(true));
    let focus = Vec3::new(32.0, 0.0, 32.0);
    let mut terrain = RuntimeTerrainSet::default();
    terrain.prepare(&scene, project.root(), focus);
    let snapshot = terrain.snapshot();
    assert!(snapshot.nodes[0].disk_misses >= 4);
    assert!(snapshot.nodes[0].page_bytes > 0);
    wait_for_render_pages(&mut terrain, &scene, focus, 4);
    let snapshot = terrain.snapshot();
    assert!(snapshot.nodes[0].disk_hits >= 4);

    let disk = TerrainPageDisk::new(&chunks, TerrainDiskConfig::default());
    let expected = disk
        .try_read_height(TerrainPageKey::new(ChunkCoord::new(0, 0), 0))
        .expect("read")
        .expect("baked page");
    let field = expected.to_height_field().unwrap();
    let expected_height = field.sample_surface(32.0, 32.0).height_m;
    let actual = terrain.height_at(32.0, 32.0).expect("disk-backed height");
    assert!((actual - expected_height).abs() < 1.0e-4);
}

#[test]
fn runtime_terrain_async_pages_are_deterministic() {
    let manifest = test_manifest(128.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let focus = Vec3::new(32.0, 0.0, 32.0);
    let mut first = RuntimeTerrainSet::default();
    let mut second = RuntimeTerrainSet::default();
    first.prepare(&scene, project.root(), focus);
    second.prepare(&scene, project.root(), focus);
    wait_for_render_pages(&mut first, &scene, focus, 4);
    wait_for_render_pages(&mut second, &scene, focus, 4);
    for (x, z) in [(0.5f32, 0.5f32), (32.0, 32.0), (63.5, 20.25), (110.0, 60.0)] {
        assert_eq!(first.height_at(x, z), second.height_at(x, z));
    }
    let a = first.snapshot();
    let b = second.snapshot();
    assert_eq!(a.nodes[0].render_chunks, b.nodes[0].render_chunks);
    assert_eq!(a.nodes[0].page_bytes, b.nodes[0].page_bytes);
    assert_eq!(a.nodes[0].disk_hits, b.nodes[0].disk_hits);
    assert_eq!(a.nodes[0].disk_misses, b.nodes[0].disk_misses);
}

#[test]
fn runtime_terrain_shares_lod0_pages_between_critical_and_render_caches() {
    let manifest = test_manifest(128.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let focus = Vec3::new(32.0, 0.0, 32.0);
    let mut terrain = RuntimeTerrainSet::default();
    terrain.prepare(&scene, project.root(), focus);
    wait_for_render_pages(&mut terrain, &scene, focus, 4);
    let node = terrain.nodes.values().next().expect("terrain node");
    for (chunk, critical) in &node.critical {
        if let Some(render) = node.render.get(chunk) {
            if render.height.lod == 0 {
                assert!(
                    Arc::ptr_eq(critical, render),
                    "LOD0 page for chunk {chunk:?} is cached twice"
                );
            }
        }
    }
}

#[test]
fn empty_region_streams_no_canvas_until_authored() {
    let mut manifest = test_manifest(128.0, 64.0);
    manifest.region_model = true;
    manifest.procedural_surface = false;
    manifest.ensure_default_region("Empty Region");
    manifest.regions[0].pages.clear();
    assert!(manifest.authored_chunks().is_empty());
    assert!(manifest.canvas_chunks().is_empty());
    let project = Project::with_manifest(&manifest);
    let mut set = RuntimeTerrainSet::default();
    let messages = set.prepare(
        &scene_with_terrain(terrain_component(true)),
        project.root(),
        Vec3::new(32.0, 0.0, 32.0),
    );
    assert!(messages.is_empty(), "{messages:?}");
    let snapshot = set.snapshot();
    assert_eq!(snapshot.nodes.len(), 1);
    let node = &snapshot.nodes[0];
    assert_eq!(node.resident_pages, 0);
    assert_eq!(node.critical_pages, 0);
    assert!(node.render_chunks.is_empty());
    assert!(set.height_at(32.0, 32.0).is_none());
    assert!(set
        .raycast(Vec3::new(32.0, 100.0, 32.0), Vec3::NEG_Y, 200.0)
        .is_none());
}

#[test]
fn authored_region_streams_flat_canvas_around_written_page() {
    let mut manifest = test_manifest(128.0, 64.0);
    manifest.region_model = true;
    manifest.procedural_surface = false;
    manifest.ensure_default_region("Authored Region");
    manifest.regions[0]
        .pages
        .push(raf_core::terrain::TerrainRegionPage {
            chunk_x: 0,
            chunk_z: 0,
            lod: 0,
            ..raf_core::terrain::TerrainRegionPage::default()
        });
    assert_eq!(manifest.canvas_chunks().len(), 1);
    let project = Project::with_manifest(&manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let focus = Vec3::new(32.0, 0.0, 32.0);
    let mut set = RuntimeTerrainSet::default();
    set.prepare(&scene, project.root(), focus);
    wait_for_render_pages(&mut set, &scene, focus, 1);
    let height = set
        .height_at(32.0, 32.0)
        .expect("the authored chunk collides on the flat canvas");
    assert!((height - manifest.base_height_m).abs() < 1.0e-2);
    assert!(
        set.height_at(96.0, 96.0).is_none(),
        "an untouched chunk stays outside the authored canvas"
    );
    assert_eq!(
        manifest.authored_chunks().len(),
        1,
        "canvas streaming must never write page records"
    );
}

#[test]
fn first_interactive_page_activates_the_empty_region_canvas() {
    let mut manifest = test_manifest(128.0, 64.0);
    manifest.region_model = true;
    manifest.procedural_surface = false;
    manifest.ensure_default_region("Empty Region");
    manifest.regions[0].pages.clear();
    let project = Project::with_manifest(&manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let focus = Vec3::new(32.0, 0.0, 32.0);
    let mut set = RuntimeTerrainSet::default();
    set.prepare(&scene, project.root(), focus);
    assert!(set.snapshot().nodes[0].render_chunks.is_empty());
    let height = build_flat_height_page(
        ChunkCoord::new(0, 0),
        0,
        manifest.chunk_size_m,
        manifest.height_resolution_m,
        manifest.base_height_m,
        manifest.height_scale_m,
        TERRAIN_PAGE_HALO,
    )
    .expect("flat page");
    let applied = set.apply_edited_pages(
        TEST_ASSET,
        &[RuntimeTerrainPageEdit {
            chunk: ChunkCoord::new(0, 0),
            lod: 0,
            height: Arc::new(height),
            layers: None,
        }],
    );
    assert_eq!(applied, 1);
    wait_for_render_pages(&mut set, &scene, focus, 1);
    assert!(
        set.height_at(32.0, 32.0).is_some(),
        "the edited chunk must collide immediately"
    );
    assert!(
        set.height_at(96.0, 96.0).is_none(),
        "untouched chunks stay outside the authored canvas"
    );
    assert!(manifest.authored_chunks().is_empty());
}

#[test]
fn endless_limit_without_procedural_surface_streams_no_generated_terrain() {
    let mut manifest = test_manifest(128.0, 64.0);
    manifest.extent = TerrainWorldExtent::Endless;
    manifest.region_model = true;
    manifest.procedural_surface = false;
    manifest.ensure_default_region("Empty Region");
    manifest.regions[0].pages.clear();
    let project = Project::with_manifest(&manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let focus = Vec3::new(-32.0, 0.0, 32.0);
    let mut terrain = RuntimeTerrainSet::default();
    terrain.prepare(&scene, project.root(), focus);
    let snapshot = terrain.snapshot();
    assert_eq!(snapshot.nodes.len(), 1);
    assert!(snapshot.nodes[0].endless);
    assert!(snapshot.nodes[0].render_chunks.is_empty());
    assert_eq!(snapshot.nodes[0].critical_pages, 0);
    assert!(terrain.height_at(-32.0, 32.0).is_none());
    let node = terrain.nodes.values().next().expect("terrain node");
    assert!(node.loader.flat_missing_pages);
    assert!(node
        .canvas_chunks
        .as_ref()
        .is_some_and(|chunks| chunks.is_empty()));
    assert!(!node.contains(ChunkCoord::new(-1, 0)));
}

#[test]
fn endless_terrain_streams_signed_chunks_around_negative_and_positive_focus() {
    let mut manifest = test_manifest(128.0, 64.0);
    manifest.extent = TerrainWorldExtent::Endless;
    let project = Project::with_manifest(&manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let negative_focus = Vec3::new(-96.0, 0.0, -32.0);
    let mut terrain = RuntimeTerrainSet::default();
    let messages = terrain.prepare(&scene, project.root(), negative_focus);
    assert!(
        !messages.iter().any(|message| message.contains("invalid")),
        "{messages:?}"
    );
    let snapshot = terrain.snapshot();
    assert_eq!(snapshot.nodes.len(), 1);
    assert!(snapshot.nodes[0].endless);
    assert_eq!(snapshot.nodes[0].chunks_per_side, 2);
    assert!(snapshot.nodes[0].critical_pages > 0);
    {
        let node = terrain.nodes.values().next().expect("terrain node");
        assert!(node.canvas_chunks.is_none());
        assert!(!node.loader.flat_missing_pages);
        let center = ChunkCoord::new(-2, -1);
        assert!(node.contains(center));
        assert!(node.contains(ChunkCoord::new(0, 0)));
        assert!(node.critical.contains_key(&center));
        let signed = node
            .loader
            .build_height_page(TerrainPageKey::new(ChunkCoord::new(-1, -1), 0))
            .expect("negative chunk generates in Endless");
        assert_eq!(signed.chunk, ChunkCoord::new(-1, -1));
        assert!(node
            .loader
            .build_height_page(TerrainPageKey::new(
                ChunkCoord::new(TERRAIN_ENDLESS_MAX_CHUNK_COORD + 1, 0),
                0,
            ))
            .is_err());
    }

    let generator = TerrainGenerator::new(
        manifest.seed,
        manifest.generator,
        manifest.base_height_m,
        manifest.height_scale_m,
    )
    .unwrap();
    let expected = generator.height_at(-96.0, -32.0);
    let actual = terrain
        .height_at(-96.0, -32.0)
        .expect("negative chunk critical page");
    assert!(
        (actual - expected).abs() < 0.02,
        "endless generated height {actual} vs {expected}"
    );
    let sample = terrain.sample_at(-96.0, -32.0).expect("endless sample");
    assert_eq!(sample.chunk, ChunkCoord::new(-2, -1));
    assert!(sample.normal.is_finite());
    let hit = terrain
        .raycast(Vec3::new(-96.0, actual + 50.0, -32.0), Vec3::NEG_Y, 200.0)
        .expect("endless negative-chunk raycast");
    assert_eq!(hit.chunk, ChunkCoord::new(-2, -1));

    wait_for_render_pages(&mut terrain, &scene, negative_focus, 4);
    let snapshot = terrain.snapshot();
    assert!(
        snapshot.nodes[0]
            .render_chunks
            .iter()
            .any(|chunk| chunk.chunk.x < 0 || chunk.chunk.z < 0),
        "streamer must expose signed negative render chunks"
    );

    let positive_focus = Vec3::new(160.0, 0.0, 100.0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && terrain.height_at(160.0, 100.0).is_none() {
        terrain.update(&scene, positive_focus);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        terrain.height_at(160.0, 100.0).is_some(),
        "Endless streaming must cross into positive signed chunks"
    );
    let snapshot = terrain.snapshot();
    assert!(snapshot.nodes[0]
        .render_chunks
        .iter()
        .any(|chunk| chunk.chunk.x > 0 && chunk.chunk.z > 0));
}

#[test]
fn endless_terrain_prefers_signed_disk_pages_over_generated() {
    let mut manifest = test_manifest(128.0, 64.0);
    manifest.extent = TerrainWorldExtent::Endless;
    let project = Project::with_manifest(&manifest);
    let manifest_path = project.root().join("assets").join(TEST_ASSET);
    let chunks_dir = terrain_chunks_dir(&manifest_path);
    fs::create_dir_all(&chunks_dir).unwrap();
    let chunk = ChunkCoord::new(-1, -1);
    let target_height = 9.0;
    let mut disk_page = build_flat_height_page(
        chunk,
        0,
        manifest.chunk_size_m,
        manifest.height_resolution_m,
        manifest.base_height_m,
        manifest.height_scale_m,
        TERRAIN_PAGE_HALO,
    )
    .expect("disk page");
    let target_raw = quantize_height_m(
        target_height,
        manifest.base_height_m,
        manifest.height_scale_m,
    );
    for height in &mut disk_page.heights {
        *height = target_raw;
    }
    write_height_page(height_page_path(&chunks_dir, chunk, 0), &disk_page).expect("write page");

    let scene = scene_with_terrain(terrain_component(true));
    let focus = Vec3::new(-32.0, 0.0, -32.0);
    let mut terrain = RuntimeTerrainSet::default();
    terrain.prepare(&scene, project.root(), focus);
    let height = terrain
        .height_at(-32.0, -32.0)
        .expect("disk-backed signed height");
    assert!(
        (height - target_height).abs() < 0.02,
        "disk page must win over generated terrain: {height}"
    );
    let snapshot = terrain.snapshot();
    assert!(snapshot.nodes[0].disk_hits >= 1);
}

#[test]
fn runtime_terrain_region_generator_override_changes_generated_pages_deterministically() {
    let world_manifest = test_manifest(128.0, 64.0);
    let world_project = Project::with_manifest(&world_manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let focus = Vec3::new(32.0, 0.0, 32.0);
    let mut world = RuntimeTerrainSet::default();
    world.prepare(&scene, world_project.root(), focus);

    let mut manifest = test_manifest(128.0, 64.0);
    manifest.region_model = true;
    manifest.procedural_surface = true;
    let mut region = TerrainRegionRecord::new(
        "Highlands",
        TerrainRegionBounds::new(0.0, 0.0, 128.0, 128.0),
        0,
    );
    region.seed = 0x5EED;
    let override_params = TerrainGeneratorParams {
        kind: TerrainNoiseKind::RidgedFbm,
        frequency: 0.21,
        octaves: 2,
        lacunarity: 2.0,
        gain: 0.4,
        ..TerrainGeneratorParams::default()
    };
    region.generator = Some(override_params);
    manifest.regions.push(region.clone());
    let project = Project::with_manifest(&manifest);

    let mut first = RuntimeTerrainSet::default();
    let messages = first.prepare(&scene, project.root(), focus);
    assert!(messages.is_empty(), "{messages:?}");
    let mut second = RuntimeTerrainSet::default();
    second.prepare(&scene, project.root(), focus);

    let region_generator = TerrainGenerator::new(
        region.effective_seed(manifest.seed),
        override_params,
        manifest.base_height_m,
        manifest.height_scale_m,
    )
    .unwrap();
    let field = region_generator
        .generate_chunk(
            ChunkCoord::new(0, 0),
            manifest.chunk_size_m,
            manifest.height_resolution_m,
            TERRAIN_PAGE_HALO,
        )
        .unwrap();
    let expected_page =
        TerrainHeightPage::from_field(ChunkCoord::new(0, 0), 0, TERRAIN_PAGE_HALO, &field).unwrap();
    let expected = expected_page
        .to_height_field()
        .unwrap()
        .sample_surface(32.0, 32.0)
        .height_m;
    let actual = first.height_at(32.0, 32.0).expect("region page");
    assert!(
        (actual - expected).abs() < 1.0e-4,
        "region override page mismatch: {actual} vs {expected}"
    );
    assert_eq!(first.height_at(32.0, 32.0), second.height_at(32.0, 32.0));

    let world_height = world.height_at(32.0, 32.0).expect("world page");
    assert!(
        (actual - world_height).abs() > 0.05,
        "region override must change generated heights: {actual} vs {world_height}"
    );
}

#[test]
fn endless_terrain_region_override_applies_on_signed_chunks() {
    let mut manifest = test_manifest(128.0, 64.0);
    manifest.extent = TerrainWorldExtent::Endless;
    manifest.region_model = true;
    manifest.procedural_surface = true;
    let override_params = TerrainGeneratorParams {
        kind: TerrainNoiseKind::RidgedFbm,
        frequency: 0.17,
        octaves: 3,
        lacunarity: 2.0,
        gain: 0.5,
        ..TerrainGeneratorParams::default()
    };
    let mut region = TerrainRegionRecord::new(
        "West",
        TerrainRegionBounds::new(-128.0, -128.0, 0.0, 0.0),
        0,
    );
    region.generator = Some(override_params);
    manifest.regions.push(region.clone());
    let project = Project::with_manifest(&manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let focus = Vec3::new(-32.0, 0.0, -32.0);
    let mut terrain = RuntimeTerrainSet::default();
    terrain.prepare(&scene, project.root(), focus);

    let region_generator = TerrainGenerator::new(
        region.effective_seed(manifest.seed),
        override_params,
        manifest.base_height_m,
        manifest.height_scale_m,
    )
    .unwrap();
    let field = region_generator
        .generate_chunk(
            ChunkCoord::new(-1, -1),
            manifest.chunk_size_m,
            manifest.height_resolution_m,
            TERRAIN_PAGE_HALO,
        )
        .unwrap();
    let expected_page =
        TerrainHeightPage::from_field(ChunkCoord::new(-1, -1), 0, TERRAIN_PAGE_HALO, &field)
            .unwrap();
    let expected = expected_page
        .to_height_field()
        .unwrap()
        .sample_surface(-32.0, -32.0)
        .height_m;
    let actual = terrain.height_at(-32.0, -32.0).expect("signed region page");
    assert!(
        (actual - expected).abs() < 1.0e-4,
        "signed region override mismatch: {actual} vs {expected}"
    );
}

#[test]
fn bounded_terrain_loader_rejects_signed_and_out_of_grid_chunks() {
    let manifest = test_manifest(128.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let scene = scene_with_terrain(terrain_component(true));
    let mut terrain = RuntimeTerrainSet::default();
    terrain.prepare(&scene, project.root(), Vec3::new(32.0, 0.0, 32.0));
    assert!(!terrain.snapshot().nodes[0].endless);
    let node = terrain.nodes.values().next().expect("terrain node");
    assert!(node
        .loader
        .build_height_page(TerrainPageKey::new(ChunkCoord::new(-1, 0), 0))
        .is_err());
    assert!(node
        .loader
        .build_height_page(TerrainPageKey::new(ChunkCoord::new(2, 0), 0))
        .is_err());
    assert!(node
        .loader
        .build_height_page(TerrainPageKey::new(ChunkCoord::new(1, 1), 0))
        .is_ok());
}

#[test]
fn runtime_terrain_ring_radius_is_not_clamped_to_64() {
    let manifest = test_manifest(128.0, 64.0);
    let project = Project::with_manifest(&manifest);
    let mut component = terrain_component(true);
    component.view_distance_m = 8192.0;
    let scene = scene_with_terrain(component);
    let mut terrain = RuntimeTerrainSet::default();
    terrain.prepare(&scene, project.root(), Vec3::new(32.0, 0.0, 32.0));
    let node = terrain.nodes.values().next().expect("terrain node");
    let config = node.streamer.config();
    assert_eq!(config.max_ring_radius, 128);
    assert!(config.validate().is_ok());
}
