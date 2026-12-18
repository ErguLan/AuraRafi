//! Terrain render pass tests: chunk topology, skirts, colors, culling and
//! scene/material integration.

use std::sync::Arc;

use glam::{Mat4, Vec3};
use raf_assets::terrain::{TerrainHeightPage, TerrainLayerPage};
use raf_core::scene::{MaterialAsset, Primitive, SceneGraph};
use raf_core::terrain::{
    quantize_height_m, ChunkCoord, HeightField, RoadSpline, TerrainAssetRef, TerrainAutoRule,
    TerrainComponent, TerrainLayerDef,
};
use uuid::Uuid;

use crate::api_graphic_basic::command_list::{BasicCommandList, GraphicCommand};
use crate::api_graphic_basic::mesh::{BasicMesh, BasicVertex};
use crate::api_graphic_basic::pipeline::BasicPipelineKind;
use crate::api_graphic_basic::product_composition::ProductFrameBuilder;
use crate::camera::Camera;
use crate::math::frustum::Frustum;
use crate::scene_renderer::{FrameStats, RenderOptions, SceneRenderFrame, SceneRenderer};
use crate::terrain::{
    build_chunk_mesh, chunk_capacity, resolve_layer_materials, TerrainAsset, TerrainChunkPage,
    TerrainRenderFrame, TerrainRoad, TERRAIN_ROAD_UV_TILE_M, TERRAIN_SKIRT_HEIGHT_FRACTION,
    TERRAIN_SKIRT_MIN_DROP_M,
};

const CHUNK_SIZE_M: f32 = 64.0;
const BASE_RESOLUTION_M: f32 = 1.0;

fn layer(index: usize) -> TerrainLayerDef {
    TerrainLayerDef {
        material: format!("materials/layer{index}.rafmat"),
        tiling: 1.0 + index as f32,
        preview_color: if index == 0 {
            [80, 140, 60, 255]
        } else {
            [120, 120, 120, 255]
        },
        friction: 0.8,
        impact_sound: None,
    }
}

fn preview(color: [u8; 4]) -> [f32; 4] {
    [
        crate::texture::srgb_to_linear(color[0]),
        crate::texture::srgb_to_linear(color[1]),
        crate::texture::srgb_to_linear(color[2]),
        color[3] as f32 / 255.0,
    ]
}

fn make_page(
    chunk: ChunkCoord,
    lod: u8,
    base_height_m: f32,
    height_scale_m: f32,
    height: impl Fn(f32, f32) -> f32,
) -> TerrainHeightPage {
    let cells = 64usize;
    let samples = (cells >> lod) + 1;
    let step = (1u32 << lod) as f32 * BASE_RESOLUTION_M;
    let halo = 1usize;
    let grid = samples + halo * 2;
    let origin_x = chunk.x as f32 * CHUNK_SIZE_M - halo as f32 * step;
    let origin_z = chunk.z as f32 * CHUNK_SIZE_M - halo as f32 * step;
    let mut heights = Vec::with_capacity(grid * grid);
    for iz in 0..grid {
        for ix in 0..grid {
            let world_x = origin_x + ix as f32 * step;
            let world_z = origin_z + iz as f32 * step;
            heights.push(quantize_height_m(
                height(world_x, world_z),
                base_height_m,
                height_scale_m,
            ));
        }
    }
    let field = HeightField::new(
        origin_x,
        origin_z,
        grid,
        step,
        base_height_m,
        height_scale_m,
        heights,
    )
    .expect("test height field");
    TerrainHeightPage::from_field(chunk, lod, halo, &field).expect("test page")
}

fn flat_page(lod: u8, height_m: f32) -> TerrainHeightPage {
    make_page(ChunkCoord::new(0, 0), lod, 0.0, 64.0, move |_, _| height_m)
}

fn asset(node: Uuid, layers: Vec<TerrainLayerDef>) -> TerrainAsset {
    TerrainAsset::new(
        node,
        "terrain/test.rterrain",
        [0.0, 0.0],
        Mat4::IDENTITY,
        CHUNK_SIZE_M,
        BASE_RESOLUTION_M,
        layers,
    )
}

fn triangle_normal(vertices: &[BasicVertex], indices: &[u32], offset: usize) -> Vec3 {
    let a = vertices[indices[offset] as usize].position;
    let b = vertices[indices[offset + 1] as usize].position;
    let c = vertices[indices[offset + 2] as usize].position;
    (b - a).cross(c - a).normalize_or_zero()
}

#[test]
fn terrain_chunk_mesh_counts_follow_lod() {
    let node = Uuid::new_v4();
    let asset = asset(node, vec![layer(0)]);
    for lod in 0..=3 {
        let page = flat_page(lod, 4.0);
        let samples = (64usize >> lod) + 1;
        assert_eq!(page.samples as usize, samples, "LOD {lod} page samples");
        assert_eq!(page.step_m, (1u32 << lod) as f32, "LOD {lod} step");
        let built = build_chunk_mesh(&asset, &page, None).expect("chunk mesh");
        let cells = samples - 1;
        assert_eq!(
            built.mesh.vertices.len(),
            samples * samples + samples * 4,
            "terrain vertices at LOD {lod}"
        );
        assert_eq!(
            built.mesh.indices.len(),
            (2 * cells * cells + 8 * cells) * 3,
            "terrain triangles at LOD {lod}"
        );
        assert_eq!(
            built.mesh.colors.as_ref().map(|colors| colors.len()),
            Some(built.mesh.vertices.len())
        );
        // Interior sample 0 starts at the chunk origin, not at the halo.
        assert!((built.mesh.vertices[0].position.x - 0.0).abs() < 1e-4);
        assert!(
            (built.mesh.vertices[1].position.x - (1u32 << lod) as f32).abs() < 1e-4,
            "LOD {lod} must stride interior samples by its page step"
        );
    }
}

#[test]
fn terrain_chunk_mesh_uses_fixed_diagonal_and_ccw_winding() {
    let node = Uuid::new_v4();
    let asset = asset(node, vec![layer(0)]);
    let page = flat_page(0, 1.0);
    let built = build_chunk_mesh(&asset, &page, None).expect("chunk mesh");
    let samples = page.samples as usize;
    let p00 = 0u32;
    let p10 = 1u32;
    let p01 = samples as u32;
    let p11 = p01 + 1;
    assert_eq!(
        &built.mesh.indices[..6],
        &[p00, p11, p10, p00, p01, p11],
        "both triangles must share the p00-p11 diagonal"
    );
    for offset in [0usize, 3] {
        assert!(
            triangle_normal(&built.mesh.vertices, &built.mesh.indices, offset).y > 0.9,
            "terrain face {offset} must be counter-clockwise from +Y"
        );
    }
}

#[test]
fn terrain_chunk_skirts_extend_the_aabb() {
    let node = Uuid::new_v4();
    let asset = asset(node, vec![layer(0)]);
    let low = flat_page(0, 10.0);
    let built = build_chunk_mesh(&asset, &low, None).expect("low chunk mesh");
    let top_vertices = low.samples as usize * low.samples as usize;
    assert_eq!(
        built.mesh.vertices.len(),
        top_vertices + (low.samples as usize) * 4
    );
    let drop = (10.0f32 * TERRAIN_SKIRT_HEIGHT_FRACTION).max(TERRAIN_SKIRT_MIN_DROP_M);
    assert!((built.local_bounds.min[1] - (10.0 - drop)).abs() < 0.02);
    assert!((built.local_bounds.max[1] - 10.0).abs() < 0.02);
    assert!((built.local_bounds.min[0] - 0.0).abs() < 1e-4);
    assert!((built.local_bounds.max[0] - CHUNK_SIZE_M).abs() < 1e-4);
    assert!((built.local_bounds.min[2] - 0.0).abs() < 1e-4);
    assert!((built.local_bounds.max[2] - CHUNK_SIZE_M).abs() < 1e-4);
    assert!(built
        .mesh
        .indices
        .iter()
        .all(|index| (*index as usize) < built.mesh.vertices.len()));

    let tall_page = make_page(ChunkCoord::new(0, 0), 0, 1000.0, 1024.0, |_, _| 1000.0);
    let tall = build_chunk_mesh(&asset, &tall_page, None).expect("tall chunk mesh");
    let tall_drop = 1000.0 * TERRAIN_SKIRT_HEIGHT_FRACTION;
    assert!(
        (tall.local_bounds.min[1] - (1000.0 - tall_drop)).abs() < 0.05,
        "skirt drop must scale with tall terrain"
    );
}

#[test]
fn terrain_vertex_colors_blend_layer_previews() {
    let node = Uuid::new_v4();
    let layers = vec![layer(0), layer(1)];
    let asset = asset(node, layers.clone());
    let page = flat_page(0, 10.0);
    let rules = vec![TerrainAutoRule {
        layer: 1,
        min_slope_deg: 0.0,
        max_slope_deg: 90.0,
        min_height_m: -64.0,
        max_height_m: 64.0,
        feather: 0.0,
    }];
    let layer_page =
        TerrainLayerPage::from_height_page(&page, &layers, &rules).expect("layer page");
    let built = build_chunk_mesh(&asset, &page, Some(&layer_page)).expect("chunk mesh");
    let expected = [0usize, 1, 2, 3].map(|channel| {
        (preview(layers[0].preview_color)[channel] + preview(layers[1].preview_color)[channel])
            * 0.5
    });
    assert_eq!(
        built.mesh.colors.as_ref().unwrap().len(),
        built.mesh.vertices.len()
    );
    let actual = built.mesh.colors.as_ref().unwrap()[0];
    for channel in [0usize, 1, 2, 3] {
        assert!(
            (actual[channel] - expected[channel]).abs() < 1e-3,
            "layer preview blend channel {channel}: {actual:?} vs {expected:?}"
        );
    }

    // No weight page falls back to the default (first) layer.
    let fallback = build_chunk_mesh(&asset, &page, None).expect("fallback chunk mesh");
    assert_eq!(
        fallback.mesh.colors.as_ref().unwrap()[0],
        preview(layers[0].preview_color),
        "missing weights must use the default layer"
    );
}

#[test]
fn terrain_frame_sorts_and_culls_chunks_against_world_aabbs() {
    let node = Uuid::new_v4();
    let asset = asset(node, Vec::new());
    let chunk_one = make_page(ChunkCoord::new(1, 0), 0, 0.0, 64.0, |_, _| 0.0);
    let chunk_zero = make_page(ChunkCoord::new(0, 0), 0, 0.0, 64.0, |_, _| 0.0);
    let pages = [
        TerrainChunkPage::new(&chunk_one, None),
        TerrainChunkPage::new(&chunk_zero, None),
    ];
    let frame = TerrainRenderFrame::from_pages(&asset, &pages).expect("terrain frame");
    assert_eq!(frame.len(), 2);
    assert_eq!(frame.chunks()[0].chunk, ChunkCoord::new(0, 0));
    assert_eq!(frame.chunks()[1].chunk, ChunkCoord::new(1, 0));
    assert_eq!(frame.chunks()[0].node, node);
    assert_eq!(frame.chunks()[0].file.as_ref(), "terrain/test.rterrain");

    let view = Mat4::look_at_rh(
        Vec3::new(32.0, 100.0, 32.0),
        Vec3::new(32.0, 0.0, 32.0),
        Vec3::Z,
    );
    let projection = Mat4::orthographic_rh(-16.0, 16.0, -16.0, 16.0, 0.1, 500.0);
    let frustum = Frustum::from_matrix(&(projection * view));
    let visible: Vec<_> = frame.visible_chunks(&frustum).collect();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].chunk, ChunkCoord::new(0, 0));

    let away = Mat4::look_at_rh(
        Vec3::new(10_000.0, 100.0, 10_000.0),
        Vec3::new(10_000.0, 0.0, 10_000.0),
        Vec3::Z,
    );
    let outside = Frustum::from_matrix(&(projection * away));
    assert_eq!(frame.visible_chunks(&outside).count(), 0);

    let mut replacement = TerrainRenderFrame::builder(&asset);
    replacement
        .push_page(
            &make_page(ChunkCoord::new(0, 0), 0, 0.0, 64.0, |_, _| 0.0),
            None,
        )
        .expect("first page");
    replacement
        .push_page(
            &make_page(ChunkCoord::new(0, 0), 1, 0.0, 64.0, |_, _| 0.0),
            None,
        )
        .expect("replacement page");
    let replacement = replacement.build();
    assert_eq!(replacement.len(), 1, "a newer LOD replaces the chunk entry");
    assert_eq!(replacement.chunks()[0].lod, 1);
}

#[test]
fn terrain_frame_applies_the_node_transform() {
    let node = Uuid::new_v4();
    let transform = Mat4::from_translation(Vec3::new(10.0, 5.0, 20.0));
    let asset = TerrainAsset::new(
        node,
        "terrain/test.rterrain",
        [0.0, 0.0],
        transform,
        CHUNK_SIZE_M,
        BASE_RESOLUTION_M,
        Vec::new(),
    );
    let page = make_page(ChunkCoord::new(0, 0), 0, 0.0, 64.0, |_, _| 0.0);
    let frame = TerrainRenderFrame::from_pages(&asset, &[TerrainChunkPage::new(&page, None)])
        .expect("terrain frame");
    let entry = &frame.chunks()[0];
    assert_eq!(entry.model, transform);
    assert!((entry.world_origin[0] - 10.0).abs() < 1e-4);
    assert!((entry.world_origin[1] - 5.0).abs() < 0.01);
    assert!((entry.world_origin[2] - 20.0).abs() < 1e-4);
    assert!((entry.bounds.min[0] - 10.0).abs() < 1e-4);
    assert!((entry.bounds.max[0] - (10.0 + CHUNK_SIZE_M)).abs() < 1e-4);
    assert!((entry.bounds.min[2] - 20.0).abs() < 1e-4);
    assert!((entry.bounds.max[2] - (20.0 + CHUNK_SIZE_M)).abs() < 1e-4);
}

fn terrain_scene(node: Uuid) -> (SceneGraph, raf_core::scene::SceneNodeId) {
    let mut scene = SceneGraph::new();
    let id = scene.add_root("Terrain");
    let scene_node = scene.get_mut(id).expect("terrain node");
    scene_node.uuid = node;
    scene_node.terrain = Some(TerrainComponent::new(TerrainAssetRef::new(
        "terrain/test.rterrain",
    )));
    (scene, id)
}

fn one_chunk_frame(node: Uuid) -> TerrainRenderFrame {
    let asset = asset(node, vec![layer(0)]);
    let page = flat_page(0, 2.0);
    TerrainRenderFrame::from_pages(&asset, &[TerrainChunkPage::new(&page, None)])
        .expect("terrain frame")
}

fn draw_meshes(frame: &SceneRenderFrame) -> Vec<(usize, Option<usize>, Option<usize>, [u8; 4])> {
    frame
        .commands
        .commands()
        .iter()
        .filter_map(|command| match command {
            GraphicCommand::DrawMesh {
                mesh_id,
                material,
                texture_id,
                color,
                ..
            }
            | GraphicCommand::DrawMeshSlot {
                mesh_id,
                material,
                texture_id,
                color,
                ..
            } => Some((*mesh_id, *material, *texture_id, *color)),
            _ => None,
        })
        .collect()
}

/// Slot draws whose geometry contains at least one real triangle. Unassigned
/// predeclared slots submit a three-vertex degenerate mesh so the draw count
/// and packet topology stay fixed.
fn assigned_terrain_draws(
    frame: &SceneRenderFrame,
) -> Vec<(usize, Option<usize>, Option<usize>, [u8; 4])> {
    frame
        .commands
        .commands()
        .iter()
        .filter_map(|command| match command {
            GraphicCommand::DrawMeshSlot {
                mesh_id,
                material,
                texture_id,
                color,
                ..
            } => {
                let mesh = frame.commands.mesh_arc(*mesh_id)?;
                (mesh.indices.len() > 3).then_some((*mesh_id, *material, *texture_id, *color))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn terrain_nodes_without_a_frame_emit_no_terrain_jobs() {
    let node = Uuid::new_v4();
    let (scene, _) = terrain_scene(node);
    let camera = Camera::default();
    let mut renderer = SceneRenderer::new(64, 64);
    let options = RenderOptions {
        show_grid_3d: false,
        ..RenderOptions::default()
    };
    let frame = renderer.build_frame(
        &scene,
        &camera,
        64.0,
        64.0,
        &[],
        [20, 20, 20, 255],
        Vec3::Y,
        options.clone(),
        None,
    );
    assert!(
        draw_meshes(&frame).is_empty(),
        "a terrain node without pages must not submit a fallback mesh"
    );

    let empty = TerrainRenderFrame::new();
    let with_empty = renderer.build_frame_with_terrain(
        &scene,
        &camera,
        64.0,
        64.0,
        &[],
        [20, 20, 20, 255],
        Vec3::Y,
        options,
        None,
        Some(&empty),
    );
    assert!(draw_meshes(&with_empty).is_empty());
}

#[test]
fn terrain_frame_without_scene_nodes_emits_no_jobs() {
    let node = Uuid::new_v4();
    let frame = one_chunk_frame(node);
    let scene = SceneGraph::new();
    let camera = Camera::default();
    let mut renderer = SceneRenderer::new(64, 64);
    let built = renderer.build_frame_with_terrain(
        &scene,
        &camera,
        64.0,
        64.0,
        &[],
        [20, 20, 20, 255],
        Vec3::Y,
        RenderOptions {
            show_grid_3d: false,
            ..RenderOptions::default()
        },
        None,
        Some(&frame),
    );
    assert!(
        draw_meshes(&built).is_empty(),
        "terrain chunks require a matching visible terrain node"
    );
}

#[test]
fn terrain_visible_node_emits_one_opaque_white_chunk_job() {
    let node = Uuid::new_v4();
    let (scene, _) = terrain_scene(node);
    let frame = one_chunk_frame(node);
    let camera = Camera {
        position: Vec3::new(32.0, 40.0, 120.0),
        target: Vec3::new(32.0, 0.0, 32.0),
        ..Camera::default()
    };
    let mut renderer = SceneRenderer::new(64, 64);
    let built = renderer.build_frame_with_terrain(
        &scene,
        &camera,
        64.0,
        64.0,
        &[],
        [20, 20, 20, 255],
        Vec3::Y,
        RenderOptions {
            show_grid_3d: false,
            ..RenderOptions::default()
        },
        None,
        Some(&frame),
    );
    let draws = assigned_terrain_draws(&built);
    assert_eq!(draws.len(), 1, "one assigned draw for one resident chunk");
    assert_eq!(
        built.commands.mesh_slot_declarations().len(),
        81,
        "every terrain node predeclares its full 81-slot table"
    );
    let (mesh_id, material, texture_id, color) = draws[0];
    assert_eq!(material, None);
    assert_eq!(texture_id, None);
    assert_eq!(color, [255, 255, 255, 255]);
    let mesh = built
        .commands
        .mesh(mesh_id)
        .expect("registered terrain mesh");
    assert!(mesh.has_vertex_colors());
    assert_eq!(mesh.indices.len() / 3, frame.total_triangles() as usize);
    assert_eq!(built.stats.triangles_rendered, frame.total_triangles());
}

#[test]
fn terrain_invisible_node_is_not_submitted() {
    let node = Uuid::new_v4();
    let (mut scene, id) = terrain_scene(node);
    let frame = one_chunk_frame(node);
    scene.get_mut(id).expect("terrain node").visible = false;
    let camera = Camera {
        position: Vec3::new(32.0, 40.0, 120.0),
        target: Vec3::new(32.0, 0.0, 32.0),
        ..Camera::default()
    };
    let mut renderer = SceneRenderer::new(64, 64);
    let built = renderer.build_frame_with_terrain(
        &scene,
        &camera,
        64.0,
        64.0,
        &[],
        [20, 20, 20, 255],
        Vec3::Y,
        RenderOptions {
            show_grid_3d: false,
            ..RenderOptions::default()
        },
        None,
        Some(&frame),
    );
    assert!(draw_meshes(&built).is_empty());
}

#[test]
fn terrain_pass_preserves_material_v2_meshes() {
    let mut scene = SceneGraph::new();
    let cube = scene.add_root_with_primitive("Cube", Primitive::Cube);
    let mut material = MaterialAsset::default();
    material.albedo = [0.0, 0.0, 1.0, 1.0];
    scene.get_mut(cube).expect("cube").material =
        Some(raf_core::scene::MaterialRef::inline(material));
    let node = Uuid::new_v4();
    let frame = one_chunk_frame(node);
    let camera = Camera::default();
    let mut renderer = SceneRenderer::new(64, 64);
    let options = RenderOptions {
        show_grid_3d: false,
        ..RenderOptions::default()
    };
    let baseline = renderer.build_frame(
        &scene,
        &camera,
        64.0,
        64.0,
        &[],
        [20, 20, 20, 255],
        Vec3::Y,
        options.clone(),
        None,
    );
    let with_terrain = renderer.build_frame_with_terrain(
        &scene,
        &camera,
        64.0,
        64.0,
        &[],
        [20, 20, 20, 255],
        Vec3::Y,
        options,
        None,
        Some(&frame),
    );
    assert_eq!(
        baseline.commands.content_hash(),
        with_terrain.commands.content_hash(),
        "an unrelated terrain frame must not change material jobs"
    );
    let (mesh_id, material_id, texture_id, color) = draw_meshes(&with_terrain)[0];
    assert!(material_id.is_some());
    assert_eq!(texture_id, None);
    assert_eq!(color, [0, 0, 255, 255]);
    let mesh = with_terrain.commands.mesh(mesh_id).expect("cube mesh");
    assert!(!mesh.has_vertex_colors(), "material meshes keep flat tint");
}

#[test]
fn terrain_basic_mesh_rejects_mismatched_vertex_colors() {
    let vertices = vec![
        BasicVertex {
            position: Vec3::ZERO,
            normal: Vec3::Y,
            uv: [0.0; 2],
            uv1: [0.0; 2],
        },
        BasicVertex {
            position: Vec3::X,
            normal: Vec3::Y,
            uv: [1.0, 0.0],
            uv1: [1.0, 0.0],
        },
    ];
    let mesh = BasicMesh::new_with_colors(vertices, vec![0, 1, 0], vec![[1.0; 4]]);
    assert_eq!(mesh.colors, None);
    assert!(!mesh.has_vertex_colors());
}

#[test]
fn terrain_vertex_colors_reach_the_product_packet() {
    let vertices = vec![
        BasicVertex {
            position: Vec3::ZERO,
            normal: Vec3::Y,
            uv: [0.0, 0.0],
            uv1: [0.0, 0.0],
        },
        BasicVertex {
            position: Vec3::X,
            normal: Vec3::Y,
            uv: [1.0, 0.0],
            uv1: [1.0, 0.0],
        },
        BasicVertex {
            position: Vec3::Z,
            normal: Vec3::Y,
            uv: [0.0, 1.0],
            uv1: [0.0, 1.0],
        },
    ];
    let colors = vec![
        [0.2, 0.4, 0.6, 1.0],
        [0.6, 0.4, 0.2, 1.0],
        [0.1, 0.1, 0.1, 1.0],
    ];
    let mesh = Arc::new(BasicMesh::new_with_colors(
        vertices,
        vec![0, 1, 2],
        colors.clone(),
    ));
    let mut commands = BasicCommandList::new();
    commands.clear([0, 0, 0, 255]);
    commands.set_pipeline(BasicPipelineKind::FlatColor);
    let mesh_id = commands.register_mesh(mesh);
    commands.draw_mesh(mesh_id, Mat4::IDENTITY, [255; 4]);
    let frame = SceneRenderFrame {
        commands,
        view_proj: Mat4::IDENTITY,
        light_dir: Vec3::Y,
        width: 64,
        height: 64,
        texture_cache_budget_bytes: 0,
        stats: FrameStats::default(),
    };
    let mut builder = ProductFrameBuilder::new(raf_agb::product::PacketKey(9));
    builder.append_scene(&frame, 1).expect("product packet");
    let packet = builder.packet();
    assert_eq!(packet.meshes.len(), 1);
    let encoded: Vec<[f32; 4]> = packet.meshes[0]
        .vertices
        .iter()
        .map(|vertex| vertex.rgba)
        .collect();
    assert_eq!(encoded, colors);
}

#[test]
fn terrain_slot_geometry_updates_keep_the_retained_structure_hash() {
    let mesh = |x: f32| {
        Arc::new(BasicMesh::new(
            vec![
                BasicVertex {
                    position: Vec3::new(x, 0.0, 0.0),
                    normal: Vec3::Y,
                    uv: [0.0, 0.0],
                    uv1: [0.0, 0.0],
                },
                BasicVertex {
                    position: Vec3::new(x + 1.0, 0.0, 0.0),
                    normal: Vec3::Y,
                    uv: [1.0, 0.0],
                    uv1: [1.0, 0.0],
                },
                BasicVertex {
                    position: Vec3::new(x, 0.0, 1.0),
                    normal: Vec3::Y,
                    uv: [0.0, 1.0],
                    uv1: [0.0, 1.0],
                },
            ],
            vec![0, 1, 2],
        ))
    };
    let frame = |x: f32| {
        let mut commands = BasicCommandList::new();
        commands.clear([0, 0, 0, 255]);
        commands.set_pipeline(BasicPipelineKind::PbrLit);
        let mesh_id = commands.register_slot_mesh(7, mesh(x));
        commands.draw_mesh_slot(mesh_id, Mat4::IDENTITY, [255; 4], None, 7);
        commands
    };
    let first = frame(0.0);
    let second = frame(10.0);
    assert_eq!(
        first.structure_hash(),
        second.structure_hash(),
        "geometry-only slot updates must not rebuild the retained packet"
    );
    assert_ne!(
        first.content_hash(),
        second.content_hash(),
        "the full content hash still tracks the replacement mesh"
    );
}

#[test]
fn terrain_mesh_slot_patch_updates_geometry_without_a_packet_rebuild() {
    use raf_agb::product::FrameUniforms;
    use raf_agb::product::{
        Command, Material, MeshSlot, MeshSlotPatch, PacketKey, Pipeline, ProductDevice,
        ProductPacket,
    };
    use raf_agb::{AdapterInfo, Backend, Frame, FrameMetrics, FramePlan, Instance};

    struct SlotRecorder {
        info: AdapterInfo,
    }

    impl Backend for SlotRecorder {
        type Resident = u32;
        fn info(&self) -> &AdapterInfo {
            &self.info
        }
        fn supports_frame_mesh_patches(&self) -> bool {
            true
        }
        unsafe fn patch(
            &mut self,
            _: &mut u32,
            _: raf_agb::ResourcePatch<'_>,
        ) -> raf_agb::Result<()> {
            Ok(())
        }
        fn configure(&mut self, _: &FramePlan) -> raf_agb::Result<()> {
            Ok(())
        }
        fn upload(&mut self, _: &raf_agb::Workload) -> raf_agb::Result<u32> {
            Ok(0)
        }
        fn draw(&mut self, _: &u32, _: &FramePlan, _: &Frame) -> raf_agb::Result<FrameMetrics> {
            Ok(FrameMetrics::default())
        }
        fn wait(&mut self) -> raf_agb::Result<()> {
            Ok(())
        }
        fn capture(&mut self) -> raf_agb::Result<Vec<u8>> {
            Err(raf_agb::Error::Invalid("slot recorder has no pixels"))
        }
    }

    let vertex = |x: f32| raf_agb::Vertex {
        position: [x, 0.0, 0.0],
        uv: [0.0; 2],
        rgba: [1.0; 4],
        normal: [0.0, 1.0, 0.0],
        uv1: [0.0; 2],
        layer_weights: [0.0; 4],
    };
    let info = AdapterInfo {
        backend: "slot-recorder",
        name: "CPU".into(),
        driver: String::new(),
        hardware: false,
        max_texture: 16384,
        max_buffer: u32::MAX.into(),
        gpu_timestamps: false,
    };
    let backend = SlotRecorder { info };
    let mut device = ProductDevice::new(
        backend,
        raf_agb::capabilities::GraphicsMemoryBudget::potato(),
    )
    .unwrap();
    device
        .configure([64, 64], raf_agb::Output::Capture)
        .unwrap();
    let packet = ProductPacket {
        mesh_slots: vec![MeshSlot {
            key: 7,
            vertices: vec![vertex(-1.0), vertex(0.0), vertex(1.0)],
            indices: vec![0, 1, 2],
            capacity_vertices: 3,
            capacity_indices: 6,
        }],
        materials: vec![Material::default()],
        commands: vec![
            Command::Clear([0.0, 0.0, 0.0, 1.0]),
            Command::SetPipeline(Pipeline::SCENE),
            Command::DrawMeshSlot {
                slot: 0,
                material: 0,
                instance: Instance::new(Mat4::IDENTITY, [1.0; 4]),
            },
        ],
        ..ProductPacket::default()
    };
    let key = PacketKey(21);
    let handle = device.prepare(key, 1, || packet).unwrap();
    let replacement = [vertex(2.0), vertex(3.0), vertex(4.0)];
    device
        .patch_frame_meshes(
            handle,
            &[MeshSlotPatch {
                slot: 0,
                vertices: &replacement,
                indices: &[0, 1, 2],
            }],
        )
        .unwrap_or_else(|error| panic!("slot patch failed: {error:?}"));
    assert_eq!(
        device
            .prepare(key, 1, || panic!("slot updates must keep the packet"))
            .unwrap(),
        handle
    );
    let metrics = device.draw(handle, &FrameUniforms::default()).unwrap();
    assert_eq!(
        metrics.upload_bytes,
        (std::mem::size_of_val(&replacement) + 6 * std::mem::size_of::<u32>()) as u64
    );
    let too_many = [vertex(0.0), vertex(1.0), vertex(2.0), vertex(3.0)];
    assert!(device
        .patch_frame_meshes(
            handle,
            &[MeshSlotPatch {
                slot: 0,
                vertices: &too_many,
                indices: &[0, 1, 2],
            }],
        )
        .is_err());
}

// ---------------------------------------------------------------------------
// Layer weights, road ribbons, shadows and the stable slot table
// ---------------------------------------------------------------------------

fn temp_project(name: &str) -> std::path::PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "raf-terrain-{name}-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("temp project root");
    root
}

fn road_spline(from: [f32; 2], to: [f32; 2], width: f32, shoulder: f32) -> RoadSpline {
    RoadSpline {
        points: vec![from, to],
        width_m: width,
        shoulder_m: shoulder,
        sample_step_m: 1.0,
        ..RoadSpline::default()
    }
}

fn straight_road() -> TerrainRoad {
    TerrainRoad::new(
        road_spline([16.0, 32.0], [48.0, 32.0], 6.0, 2.0)
            .bake()
            .expect("baked road"),
    )
}

fn crossing_road() -> TerrainRoad {
    TerrainRoad::new(
        road_spline([32.0, 16.0], [32.0, 48.0], 6.0, 2.0)
            .bake()
            .expect("baked road"),
    )
}

#[test]
fn terrain_layer_weights_are_normalized_and_bounded_to_four_layers() {
    let node = Uuid::new_v4();
    let layers = vec![layer(0), layer(1)];
    let terrain_asset = asset(node, layers.clone());
    let page = flat_page(0, 10.0);
    let rules = vec![TerrainAutoRule {
        layer: 1,
        min_slope_deg: 0.0,
        max_slope_deg: 90.0,
        min_height_m: -64.0,
        max_height_m: 64.0,
        feather: 0.0,
    }];
    let layer_page =
        TerrainLayerPage::from_height_page(&page, &layers, &rules).expect("layer page");
    let built = build_chunk_mesh(&terrain_asset, &page, Some(&layer_page)).expect("chunk mesh");
    assert!(built.has_layer_weights);
    let weights = built
        .mesh
        .layer_weights
        .as_ref()
        .expect("layer weights reach the mesh");
    assert_eq!(weights.len(), built.mesh.vertices.len());
    for weight in weights {
        assert!((weight.iter().sum::<f32>() - 1.0).abs() < 1e-3);
        assert!(weight[2] == 0.0 && weight[3] == 0.0);
    }
    let first = weights[0];
    assert!(first[0] > 0.4 && first[1] > 0.4, "{first:?}");

    let textured = asset(node, layers).with_layer_materials(vec![
        super::TerrainLayerMaterial {
            base_color_texture: Some(Arc::from("terrain/grass.jpg")),
            tiling: 2.5,
        },
        super::TerrainLayerMaterial {
            base_color_texture: Some(Arc::from("terrain/earth.jpg")),
            tiling: 3.0,
        },
    ]);
    let unpainted = build_chunk_mesh(&textured, &page, None).expect("unpainted chunk mesh");
    assert!(unpainted.has_layer_weights);
    let weights = unpainted.mesh.layer_weights.expect("default layer weights");
    assert_eq!(weights[0], [1.0, 0.0, 0.0, 0.0]);

    // An asset above the four-texture bound must not silently lose layers: it
    // keeps the vertex-color preview path.
    let wide_layers: Vec<TerrainLayerDef> = (0..5).map(layer).collect();
    let wide_asset = asset(node, wide_layers.clone());
    let wide_page =
        TerrainLayerPage::from_height_page(&page, &wide_layers, &[]).expect("wide layer page");
    let wide = build_chunk_mesh(&wide_asset, &page, Some(&wide_page)).expect("wide chunk mesh");
    assert!(!wide.has_layer_weights);
    assert!(wide.mesh.layer_weights.is_none());
}

#[test]
fn terrain_layer_textures_resolve_through_rafmat_documents() {
    let root = temp_project("layers");
    let mut grass = MaterialAsset::default();
    grass.base_color_texture = Some("terrain/grass.png".to_string());
    raf_assets::material_document::save_material_document(
        &root,
        "materials/grass.rafmat",
        &raf_assets::material_document::MaterialDocument::new(grass),
    )
    .expect("grass document");
    let mut rock = MaterialAsset::default();
    rock.base_color_texture = Some("terrain/rock.png".to_string());
    raf_assets::material_document::save_material_document(
        &root,
        "materials/rock.rafmat",
        &raf_assets::material_document::MaterialDocument::new(rock),
    )
    .expect("rock document");

    let layers = vec![
        TerrainLayerDef {
            material: "materials/grass.rafmat".to_string(),
            tiling: 4.0,
            ..layer(0)
        },
        TerrainLayerDef {
            material: "materials/rock.rafmat".to_string(),
            tiling: 8.0,
            ..layer(1)
        },
    ];
    let materials = resolve_layer_materials(&root, &layers);
    assert_eq!(
        materials[0].base_color_texture.as_deref(),
        Some("terrain/grass.png")
    );
    assert_eq!(
        materials[1].base_color_texture.as_deref(),
        Some("terrain/rock.png")
    );
    let node = Uuid::new_v4();
    let resolved_asset = asset(node, layers).with_layer_materials(materials);
    assert!(resolved_asset.supports_layer_textures());
    let set = resolved_asset
        .layer_texture_set()
        .expect("four layer bindings");
    assert_eq!(set[0].as_ref(), "terrain/grass.png");
    assert_eq!(set[1].as_ref(), "terrain/rock.png");
    // Unused channels repeat the first texture so every binding is valid.
    assert_eq!(set[2].as_ref(), "terrain/grass.png");
    assert_eq!(resolved_asset.layer_tiling(), [4.0, 8.0, 1.0, 1.0]);

    let missing = resolve_layer_materials(
        &root,
        &[TerrainLayerDef {
            material: "materials/missing.rafmat".to_string(),
            ..layer(0)
        }],
    );
    assert!(missing[0].base_color_texture.is_none());
    let missing_asset = asset(node, vec![layer(0)]).with_layer_materials(missing);
    assert!(
        !missing_asset.supports_layer_textures(),
        "missing documents must keep the vertex-color path"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn terrain_road_ribbon_adds_arc_length_uvs_and_flat_weights() {
    let node = Uuid::new_v4();
    let layers = vec![layer(0)];
    let asset = asset(node, layers.clone()).with_roads(vec![straight_road()]);
    let page = flat_page(0, 0.0);
    let layer_page = TerrainLayerPage::from_height_page(&page, &layers, &[]).expect("layer page");
    let built = build_chunk_mesh(&asset, &page, Some(&layer_page)).expect("chunk mesh with road");
    assert!(built.road_quads > 0, "the road must reach the chunk mesh");
    let surface = page.samples as usize * page.samples as usize;
    let road_start = surface + page.samples as usize * 4;
    let road_vertices = &built.mesh.vertices[road_start..];
    assert!(!road_vertices.is_empty());
    assert_eq!(
        built.mesh.vertices.len() - road_start,
        built.road_quads as usize * 4
    );
    // Road vertices carry a flat authored color and zero layer weights.
    let weights = built
        .mesh
        .layer_weights
        .as_ref()
        .expect("terrain weights exist");
    for weight in &weights[road_start..] {
        assert_eq!(*weight, [0.0; 4]);
    }
    for vertex in road_vertices {
        assert!(vertex.normal.y > 0.99, "road faces point up");
    }
    let v_min = road_vertices
        .iter()
        .map(|vertex| vertex.uv[1])
        .fold(f32::INFINITY, f32::min);
    let v_max = road_vertices
        .iter()
        .map(|vertex| vertex.uv[1])
        .fold(f32::NEG_INFINITY, f32::max);
    let expected_span = 32.0 / TERRAIN_ROAD_UV_TILE_M;
    assert!(
        (v_max - v_min - expected_span).abs() < 0.5,
        "arc-length UV span {v_min}..{v_max} must cover the road length"
    );
    // The final quad is a road quad; both triangles must wind +Y.
    let offset = built.mesh.indices.len() - 6;
    assert!(triangle_normal(&built.mesh.vertices, &built.mesh.indices, offset).y > 0.9);
    assert!(built
        .mesh
        .indices
        .iter()
        .all(|index| (*index as usize) < built.mesh.vertices.len()));
}

#[test]
fn terrain_road_junctions_skip_interior_quads_and_warn() {
    let node = Uuid::new_v4();
    // Two short roads keep the total below the per-chunk quad budget so the
    // junction test observes skipped overlap, not overflow.
    let horizontal = TerrainRoad::new(
        road_spline([24.0, 32.0], [40.0, 32.0], 6.0, 2.0)
            .bake()
            .expect("baked road"),
    );
    let vertical = TerrainRoad::new(
        road_spline([32.0, 24.0], [32.0, 40.0], 6.0, 2.0)
            .bake()
            .expect("baked road"),
    );
    let asset = asset(node, vec![layer(0)]).with_roads(vec![horizontal, vertical]);
    let page = flat_page(0, 0.0);
    let built = build_chunk_mesh(&asset, &page, None).expect("junction chunk mesh");
    assert!(
        built
            .warnings
            .iter()
            .any(|warning| warning.contains("junction")),
        "skipped junction quads must be reported: {:?}",
        built.warnings
    );
    assert!(built.road_quads > 0);
}

#[test]
fn terrain_slot_capacity_covers_every_lod_with_the_road_budget() {
    let node = Uuid::new_v4();
    let asset = asset(node, vec![layer(0)]).with_roads(vec![straight_road(), crossing_road()]);
    for lod in 0..=3u8 {
        let page = flat_page(lod, 2.0);
        let built = build_chunk_mesh(&asset, &page, None).expect("chunk mesh");
        let (vertices, indices) = asset.slot_capacity(lod).expect("LOD capacity");
        assert!(
            built.mesh.vertices.len() <= vertices as usize,
            "LOD {lod} vertices {} exceed capacity {vertices}",
            built.mesh.vertices.len()
        );
        assert!(
            built.mesh.indices.len() <= indices as usize,
            "LOD {lod} indices {} exceed capacity {indices}",
            built.mesh.indices.len()
        );
        let cells = (CHUNK_SIZE_M / BASE_RESOLUTION_M) as usize;
        assert_eq!(chunk_capacity(cells, lod), Some((vertices, indices)));
    }
}

fn terrain_shadow_scene(node: Uuid) -> (SceneGraph, raf_core::scene::SceneNodeId) {
    let (mut scene, id) = terrain_scene(node);
    let mut environment = scene.environment().clone();
    environment.mode = raf_core::environment::EnvironmentMode::Scene;
    environment.shadows.enabled = true;
    environment.sun.enabled = true;
    environment.sun.color = [255; 3];
    environment.ambient_intensity = 0.2;
    scene.set_environment(environment);
    (scene, id)
}

fn terrain_camera() -> Camera {
    Camera {
        position: Vec3::new(32.0, 40.0, 120.0),
        target: Vec3::new(32.0, 0.0, 32.0),
        ..Camera::default()
    }
}

#[test]
fn terrain_lod0_chunks_join_shadows_only_when_the_node_allows_it() {
    let node = Uuid::new_v4();
    let (mut scene, id) = terrain_shadow_scene(node);
    let frame = one_chunk_frame(node);
    let camera = terrain_camera();
    let options = RenderOptions {
        show_grid_3d: false,
        selection_outline: false,
        ..RenderOptions::default()
    };
    let mut renderer = SceneRenderer::new(128, 128);
    let built = renderer.build_frame_with_terrain(
        &scene,
        &camera,
        128.0,
        128.0,
        &[],
        [20, 20, 20, 255],
        Vec3::Y,
        options.clone(),
        None,
        Some(&frame),
    );
    let shadows = built.commands.shadows.expect("terrain casts a shadow");
    assert_eq!(shadows.geometry.casters.len(), 1);

    scene.get_mut(id).expect("terrain node").casts_shadows = false;
    let off = renderer.build_frame_with_terrain(
        &scene,
        &camera,
        128.0,
        128.0,
        &[],
        [20, 20, 20, 255],
        Vec3::Y,
        options.clone(),
        None,
        Some(&frame),
    );
    assert!(
        off.commands.shadows.is_none(),
        "a terrain node with casts_shadows disabled must not cast"
    );

    scene.get_mut(id).expect("terrain node").casts_shadows = true;
    let asset = asset(node, vec![layer(0)]);
    let lod1 = flat_page(1, 2.0);
    let only_lod1 = TerrainRenderFrame::from_pages(&asset, &[TerrainChunkPage::new(&lod1, None)])
        .expect("lod1 frame");
    let built_lod1 = renderer.build_frame_with_terrain(
        &scene,
        &camera,
        128.0,
        128.0,
        &[],
        [20, 20, 20, 255],
        Vec3::Y,
        options,
        None,
        Some(&only_lod1),
    );
    assert!(
        built_lod1.commands.shadows.is_none(),
        "lower LODs stay visible-only and never join the shadow pass"
    );
}

#[test]
fn terrain_slots_predeclare_81_entries_and_patch_without_a_rebuild() {
    let node = Uuid::new_v4();
    let (scene, _) = terrain_scene(node);
    let asset = asset(node, vec![layer(0)]);
    let page = flat_page(0, 2.0);
    let with_chunk = TerrainRenderFrame::from_pages(&asset, &[TerrainChunkPage::new(&page, None)])
        .expect("resident frame");
    let empty = TerrainRenderFrame::builder(&asset).build();
    let camera = terrain_camera();
    let options = RenderOptions {
        show_grid_3d: false,
        selection_outline: false,
        ..RenderOptions::default()
    };
    let mut renderer = SceneRenderer::new(64, 64);
    let loaded = renderer.build_frame_with_terrain(
        &scene,
        &camera,
        64.0,
        64.0,
        &[],
        [20, 20, 20, 255],
        Vec3::Y,
        options.clone(),
        None,
        Some(&with_chunk),
    );
    let unloaded = renderer.build_frame_with_terrain(
        &scene,
        &camera,
        64.0,
        64.0,
        &[],
        [20, 20, 20, 255],
        Vec3::Y,
        options,
        None,
        Some(&empty),
    );
    assert_eq!(loaded.commands.mesh_slot_declarations().len(), 81);
    assert_eq!(unloaded.commands.mesh_slot_declarations().len(), 81);
    let loaded_summaries = loaded.commands.debug_command_summaries();
    let unloaded_summaries = unloaded.commands.debug_command_summaries();
    let first_diff = loaded_summaries
        .iter()
        .zip(&unloaded_summaries)
        .enumerate()
        .find(|(_, (a, b))| a != b)
        .map(|(index, (a, b))| format!("{index}:\n{a}\n{b}"))
        .unwrap_or_else(|| {
            format!(
                "counts {} vs {}",
                loaded_summaries.len(),
                unloaded_summaries.len()
            )
        });
    assert_eq!(
        loaded.commands.structure_hash(),
        unloaded.commands.structure_hash(),
        "a chunk unload must not change packet topology:\n{first_diff}"
    );
    assert_ne!(
        loaded.commands.content_hash(),
        unloaded.commands.content_hash()
    );

    let mut builder = ProductFrameBuilder::new(raf_agb::product::PacketKey(31));
    builder.append_scene(&loaded, 1).expect("product packet");
    assert_eq!(builder.packet().mesh_slots.len(), 81);
    let patches = builder
        .dynamic_mesh_slot_patches(&unloaded)
        .expect("slot patch topology")
        .expect("slot patch list");
    assert!(
        !patches.is_empty(),
        "unloading the chunk must produce an in-place slot patch"
    );
    builder.note_mesh_slot_patches(&unloaded, &patches);
    let idle = builder
        .dynamic_mesh_slot_patches(&unloaded)
        .expect("slot patch topology")
        .expect("slot patch list");
    assert!(idle.is_empty(), "an idle frame must not re-upload slots");
}

#[test]
fn terrain_slot_patch_rejects_geometry_above_its_declared_capacity() {
    let vertices = (0..4)
        .map(|index| BasicVertex {
            position: Vec3::new(index as f32, 0.0, 0.0),
            normal: Vec3::Y,
            uv: [0.0; 2],
            uv1: [0.0; 2],
        })
        .collect::<Vec<_>>();
    let mut commands = BasicCommandList::new();
    commands.clear([0, 0, 0, 255]);
    commands.set_pipeline(BasicPipelineKind::PbrLit);
    commands.declare_mesh_slot(11, 3, 3);
    let mesh_id =
        commands.register_slot_mesh(11, Arc::new(BasicMesh::new(vertices, vec![0, 1, 2])));
    commands.draw_mesh_slot(mesh_id, Mat4::IDENTITY, [255; 4], None, 11);
    let frame = SceneRenderFrame {
        commands,
        view_proj: Mat4::IDENTITY,
        light_dir: Vec3::Y,
        width: 64,
        height: 64,
        texture_cache_budget_bytes: 0,
        stats: FrameStats::default(),
    };
    let mut builder = ProductFrameBuilder::new(raf_agb::product::PacketKey(32));
    let error = builder
        .append_scene(&frame, 1)
        .expect_err("a slot must never grow past its declared capacity");
    assert!(error.contains("declared capacity"), "{error}");
}

#[test]
fn terrain_layer_material_encodes_textures_tiling_and_baked_slot() {
    use raf_agb::product::Command;

    let layer_texture = |name: &str| {
        Arc::new(crate::texture::CpuTexture {
            data: vec![120, 140, 90, 255].into(),
            width: 1,
            height: 1,
            source: std::path::PathBuf::from(name),
        })
    };
    let mut commands = BasicCommandList::new();
    commands.clear([0, 0, 0, 255]);
    commands.set_pipeline(BasicPipelineKind::PbrLit);
    let mesh = Arc::new(BasicMesh::new(
        vec![
            BasicVertex {
                position: Vec3::ZERO,
                normal: Vec3::Y,
                uv: [0.0; 2],
                uv1: [0.0; 2],
            },
            BasicVertex {
                position: Vec3::X,
                normal: Vec3::Y,
                uv: [1.0, 0.0],
                uv1: [1.0, 0.0],
            },
            BasicVertex {
                position: Vec3::Z,
                normal: Vec3::Y,
                uv: [0.0, 1.0],
                uv1: [0.0, 1.0],
            },
        ],
        vec![0, 1, 2],
    ));
    let layer_names = [
        "terrain/l0.png",
        "terrain/l1.png",
        "terrain/l2.png",
        "terrain/l3.png",
    ];
    let ids = layer_names.map(|name| commands.register_texture(layer_texture(name)));
    commands.set_terrain_layers(ids.map(Some));
    let material =
        commands.register_material(crate::api_graphic_basic::mesh_material::MeshMaterial {
            terrain_layers: true,
            terrain_tiling: [2.0, 4.0, 8.0, 16.0],
            ..Default::default()
        });
    let mesh_id = commands.register_slot_mesh(21, mesh);
    let index = commands.next_command_index();
    commands.draw_mesh_slot(mesh_id, Mat4::IDENTITY, [255; 4], Some(material), 21);
    commands.set_baked_slot(index, 3);
    let frame = SceneRenderFrame {
        commands,
        view_proj: Mat4::IDENTITY,
        light_dir: Vec3::Y,
        width: 64,
        height: 64,
        texture_cache_budget_bytes: 0,
        stats: FrameStats::default(),
    };
    let mut builder = ProductFrameBuilder::new(raf_agb::product::PacketKey(33));
    builder
        .append_scene(&frame, 1)
        .expect("terrain layer packet");
    let packet = builder.packet();
    assert!(packet.terrain_layers.is_some());
    let material = packet
        .materials
        .iter()
        .find(|material| material.terrain_layers)
        .expect("terrain material row");
    assert_eq!(material.terrain_tiling, [2.0, 4.0, 8.0, 16.0]);
    let mut baked = None;
    for command in &packet.commands {
        if let Command::DrawMeshSlot { instance, .. } = command {
            baked = Some(instance.baked_slot());
        }
    }
    assert_eq!(baked, Some(3), "baked slot selection stays untouched");
}

#[test]
fn terrain_layer_bindings_use_fresh_shader_bindings() {
    for binding in 21..=24 {
        assert!(
            raf_agb::SHADER.contains(&format!("@binding({binding})")),
            "terrain layer binding {binding} must exist"
        );
    }
    assert!(raf_agb::SHADER.contains("@location(11) layers"));
}
