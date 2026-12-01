//! Core terrain tests: determinism, shared edges, sampling, layers, and roads.

use super::*;
use uuid::Uuid;

fn test_generator(seed: u64) -> TerrainGenerator {
    TerrainGenerator::new(
        seed,
        TerrainGeneratorParams {
            kind: TerrainNoiseKind::Fbm,
            frequency: 0.03,
            octaves: 4,
            lacunarity: 2.0,
            gain: 0.5,
            warp: Some(TerrainWarpParams {
                amplitude_m: 12.0,
                frequency: 0.02,
            }),
            terrace: Some(TerrainTerraceParams {
                step_m: 3.0,
                strength: 0.35,
            }),
        },
        10.0,
        24.0,
    )
    .expect("valid generator")
}

#[test]
fn generated_chunks_are_deterministic_for_fixed_seed_and_coord() {
    let first = test_generator(0xA1B2_C3D4_E5F6_0718)
        .generate_chunk(ChunkCoord::new(2, -1), 64.0, 1.0, TERRAIN_PAGE_HALO)
        .expect("first chunk");
    let second = test_generator(0xA1B2_C3D4_E5F6_0718)
        .generate_chunk(ChunkCoord::new(2, -1), 64.0, 1.0, TERRAIN_PAGE_HALO)
        .expect("second chunk");

    assert_eq!(first.raw_heights(), second.raw_heights());
    assert_eq!(heightfield_hash(&first), heightfield_hash(&second));
    assert_eq!(heightfield_hash(&first), 0x64E0_5351_DB04_7FED);
}

#[test]
fn different_seeds_change_the_heightfield() {
    let a = test_generator(1)
        .generate_chunk(ChunkCoord::new(0, 0), 64.0, 1.0, 0)
        .expect("seed a");
    let b = test_generator(2)
        .generate_chunk(ChunkCoord::new(0, 0), 64.0, 1.0, 0)
        .expect("seed b");
    assert_ne!(heightfield_hash(&a), heightfield_hash(&b));
}

#[test]
fn edge_samples_are_shared_between_neighboring_chunks() {
    let generator = test_generator(77);
    let left = generator
        .generate_chunk(ChunkCoord::new(0, 0), 64.0, 1.0, TERRAIN_PAGE_HALO)
        .expect("left chunk");
    let right = generator
        .generate_chunk(ChunkCoord::new(1, 0), 64.0, 1.0, TERRAIN_PAGE_HALO)
        .expect("right chunk");
    let south = generator
        .generate_chunk(ChunkCoord::new(0, 1), 64.0, 1.0, TERRAIN_PAGE_HALO)
        .expect("south chunk");

    let interior_start = TERRAIN_PAGE_HALO;
    let interior_end = interior_start + TERRAIN_CHUNK_SAMPLES - 1;
    for row in interior_start..=interior_end {
        let left_east = left
            .raw_height(interior_end, row)
            .expect("left east sample");
        let right_west = right
            .raw_height(interior_start, row)
            .expect("right west sample");
        assert_eq!(
            left_east, right_west,
            "east/west edge differs at sample row {row}"
        );

        let left_south = left
            .raw_height(row, interior_end)
            .expect("left south sample");
        let south_north = south
            .raw_height(row, interior_start)
            .expect("south north sample");
        assert_eq!(
            left_south, south_north,
            "north/south edge differs at sample column {row}"
        );
    }
}

#[test]
fn fixed_diagonal_uses_p00_to_p11_only() {
    let heights = vec![
        quantize_height_m(0.0, 0.0, 100.0),
        quantize_height_m(100.0, 0.0, 100.0),
        quantize_height_m(0.0, 0.0, 100.0),
        quantize_height_m(0.0, 0.0, 100.0),
    ];
    let field = HeightField::new(0.0, 0.0, 2, 1.0, 0.0, 100.0, heights).expect("field");
    let center = field.sample_surface(0.5, 0.5);
    assert!(
        center.height_m.abs() < 0.01,
        "center should lie on the p00-p11 diagonal, got {}",
        center.height_m
    );
    assert!(center.normal[1] > 0.0);
    assert!(center.slope_degrees > 0.0 && center.slope_degrees < 90.0);
}

#[test]
fn surface_sampling_matches_the_fixed_triangle_split() {
    let quad = vec![
        quantize_height_m(0.0, 0.0, 100.0),
        quantize_height_m(10.0, 0.0, 100.0),
        quantize_height_m(20.0, 0.0, 100.0),
        quantize_height_m(30.0, 0.0, 100.0),
    ];
    let field = HeightField::new(0.0, 0.0, 2, 1.0, 0.0, 100.0, quad).expect("field");
    // First triangle (p00, p10, p11) covers fx >= fz.
    let lower = field.sample_surface(0.75, 0.25);
    let expected = 0.0 + 0.75 * (10.0 - 0.0) + 0.25 * (30.0 - 10.0);
    assert!((lower.height_m - expected).abs() < 0.02);
    // Second triangle (p00, p11, p01) covers fz >= fx.
    let upper = field.sample_surface(0.25, 0.75);
    let expected = 0.0 * (1.0 - 0.75) + 30.0 * 0.25 + 20.0 * (0.75 - 0.25);
    assert!((upper.height_m - expected).abs() < 0.02);
    // Cell corners must be exact grid samples.
    assert!((field.sample_surface(0.0, 1.0).height_m - 20.0).abs() < 0.02);
    assert!((field.sample_surface(1.0, 0.0).height_m - 10.0).abs() < 0.02);
}

#[test]
fn triangle_indices_use_counter_clockwise_winding_from_above() {
    let indices = triangle_indices_for_resolution(2);
    assert_eq!(indices, vec![0, 3, 1, 0, 2, 3]);
    let positions = [
        [0.0f32, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
    ];
    for triangle in indices.chunks(3) {
        let a = positions[triangle[0] as usize];
        let b = positions[triangle[1] as usize];
        let c = positions[triangle[2] as usize];
        let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let cross_y = ab[2] * ac[0] - ab[0] * ac[2];
        assert!(cross_y > 0.0, "triangle is not CCW from +Y");
    }
}

#[test]
fn flat_field_has_up_normals_and_zero_slope() {
    let sample = quantize_height_m(10.0, 0.0, 100.0);
    let field = HeightField::new(
        0.0,
        0.0,
        4,
        1.0,
        0.0,
        100.0,
        vec![sample; 16],
    )
    .expect("flat field");
    let normal = field.normal_at(2, 2).expect("normal");
    assert!((normal[1] - 1.0).abs() < 1e-5);
    assert!(field.slope_degrees_at(2, 2).unwrap().abs() < 1e-5);
    let surface = field.sample_surface(1.5, 1.5);
    assert!((surface.height_m - 10.0).abs() < 0.01);
    assert!(surface.slope_degrees < 0.01);
}

#[test]
fn quantization_roundtrips_within_one_step() {
    let base = -5.0f32;
    let scale = 32.0f32;
    let step = scale * 2.0 / u16::MAX as f32;
    for height in [-37.0f32, -5.0, 0.0, 12.5, 27.0] {
        let raw = quantize_height_m(height, base, scale);
        let decoded = dequantize_height_m(raw, base, scale);
        assert!(
            (decoded - height).abs() <= step,
            "height {height} decoded to {decoded}"
        );
    }
    assert_eq!(
        quantize_height_m(base - scale, base, scale),
        u16::MIN
    );
    assert_eq!(
        quantize_height_m(base + scale, base, scale),
        u16::MAX
    );
}

#[test]
fn chunk_coordinates_round_trip_through_world_space() {
    let coord = ChunkCoord::from_world(-0.25, 63.9, 64.0, [0.0, 0.0]);
    assert_eq!(coord, ChunkCoord::new(-1, 0));
    assert_eq!(coord.world_origin(64.0, [0.0, 0.0]), [-64.0, 0.0]);
    let shifted = ChunkCoord::from_world(10.0, 10.0, 64.0, [100.0, 100.0]);
    assert_eq!(shifted, ChunkCoord::new(-2, -2));
}

#[test]
fn lod_sample_counts_cover_sixty_four_meter_chunk() {
    let cells = chunk_cells(64.0, 1.0).expect("cells");
    assert_eq!(cells, 64);
    assert_eq!(max_lod_for_cells(cells), TERRAIN_MAX_LOD);
    assert_eq!(lod_samples(cells, 0), Some(65));
    assert_eq!(lod_samples(cells, 1), Some(33));
    assert_eq!(lod_samples(cells, 2), Some(17));
    assert_eq!(lod_samples(cells, 3), Some(9));
    assert_eq!(lod_samples(cells, 4), Some(5));
    assert_eq!(lod_samples(cells, 5), None);
    assert_eq!(chunk_cells(64.0, 3.0), None);
}

#[test]
fn terrain_component_validates_and_mixes_instance_seed() {
    let component = TerrainComponent::new(TerrainAssetRef::new("terrain/hills.rterrain"));
    component.validate().expect("valid component");
    assert_eq!(component.effective_seed(42), 42);
    assert_ne!(
        TerrainComponent {
            seed: 7,
            ..component.clone()
        }
        .effective_seed(42),
        42
    );
    assert!(
        TerrainComponent::new(TerrainAssetRef::new("assets/terrain/hills.rterrain"))
            .validate()
            .is_err()
    );
    assert!(
        TerrainComponent::new(TerrainAssetRef::new("../outside.rterrain"))
            .validate()
            .is_err()
    );
    assert!(
        TerrainComponent::new(TerrainAssetRef::new("terrain/hills.rth"))
            .validate()
            .is_err()
    );
    let mut invalid = component.clone();
    invalid.height_exaggeration = 0.0;
    assert!(invalid.validate().is_err());
    let mut invalid = component;
    invalid.view_distance_m = f32::INFINITY;
    assert!(invalid.validate().is_err());
}

#[test]
fn layer_rules_blend_and_quantize() {
    let layers = vec![
        TerrainLayerDef {
            material: "materials/grass.rafmat".to_string(),
            ..TerrainLayerDef::default()
        },
        TerrainLayerDef {
            material: "materials/rock.rafmat".to_string(),
            friction: 0.6,
            impact_sound: Some("audio/rock.wav".to_string()),
            ..TerrainLayerDef::default()
        },
    ];
    validate_layers(&layers, &[]).expect("valid layers");
    let rule = TerrainAutoRule {
        layer: 1,
        min_slope_deg: 20.0,
        max_slope_deg: 90.0,
        min_height_m: -100.0,
        max_height_m: 100.0,
        feather: 0.0,
    };
    validate_layers(&layers, &[rule.clone()]).expect("valid rule");
    let low = evaluate_layer_weights(2, &[rule.clone()], 0.0, 5.0);
    assert!((low[0] - 1.0).abs() < 1e-6);
    assert!(low[1].abs() < 1e-6);
    let high = evaluate_layer_weights(2, &[rule], 0.0, 45.0);
    assert!((high[0] - 0.5).abs() < 1e-5);
    assert!((high[1] - 0.5).abs() < 1e-5);

    let quantized = quantize_layer_weights(&high);
    assert_eq!(quantized.iter().map(|value| *value as u32).sum::<u32>(), 255);
    let decoded = decode_layer_weights(&quantized);
    assert!((decoded.iter().sum::<f32>() - 1.0).abs() < 1e-5);
}

#[test]
fn road_bakes_straight_arc_length_and_carves_with_shoulder() {
    let spline = RoadSpline {
        points: vec![[0.0, 0.0], [100.0, 0.0]],
        width_m: 6.0,
        shoulder_m: 2.0,
        priority: 4,
        sample_step_m: 1.0,
        ..RoadSpline::default()
    };
    let path = spline.bake().expect("baked road");
    assert!((path.total_length_m() - 100.0).abs() < 0.5);
    let center = path.carve_at(50.0, 0.0).expect("center carve");
    assert!((center.weight - 1.0).abs() < 1e-5);
    assert_eq!(center.priority, 4);
    let shoulder = path.carve_at(50.0, 3.5).expect("shoulder carve");
    assert!(shoulder.weight > 0.0 && shoulder.weight < 1.0);
    assert!(path.carve_at(50.0, 5.5).is_none());
    let midpoint = path.sample_at_distance(50.0).expect("midpoint");
    assert!((midpoint.position[0] - 50.0).abs() < 0.5);
    assert!((midpoint.position[1]).abs() < 1e-4);
}

#[test]
fn road_network_prefers_higher_priority() {
    let mut network = RoadNetwork::new();
    network
        .add(&RoadSpline {
            points: vec![[0.0, 0.0], [100.0, 0.0]],
            width_m: 8.0,
            shoulder_m: 1.0,
            priority: 1,
            sample_step_m: 1.0,
            ..RoadSpline::default()
        })
        .expect("low priority road");
    network
        .add(&RoadSpline {
            points: vec![[50.0, -50.0], [50.0, 50.0]],
            width_m: 4.0,
            shoulder_m: 1.0,
            priority: 9,
            sample_step_m: 1.0,
            ..RoadSpline::default()
        })
        .expect("high priority road");
    let carve = network.carve_at(50.0, 0.0).expect("intersection carve");
    assert_eq!(carve.priority, 9);
    let shaped = network.apply_to_height(20.0, 50.0, 0.0, 2.0);
    assert!((shaped - 18.0).abs() < 1e-5);
}

#[test]
fn road_component_roundtrips_and_defaults_are_serializable() {
    let component = RoadComponent::new(RoadSpline {
        points: vec![[0.0, 0.0], [10.0, 4.0]],
        width_m: 5.0,
        shoulder_m: 1.5,
        priority: 2,
        sample_step_m: 0.5,
        carve_depth_m: 1.25,
    });
    let json = serde_json::to_string(&component).expect("serialize road");
    let decoded: RoadComponent = serde_json::from_str(&json).expect("deserialize road");
    assert_eq!(decoded, component);
    let legacy: RoadSpline =
        serde_json::from_str(r#"{"points":[[0,0],[1,0]],"width_m":4.0}"#).expect("legacy");
    assert_eq!(legacy.carve_depth_m, 2.0);
    assert!(component.validate().is_ok());
    let mut invalid = component.clone();
    invalid.spline.priority = u16::MAX;
    assert!(invalid.validate().is_err());
    let mut invalid = component.clone();
    invalid.spline.width_m = 0.0;
    assert!(invalid.validate().is_err());

    let mut network = RoadNetwork::new();
    network
        .add(&RoadSpline {
            points: vec![[0.0, 0.0], [10.0, 0.0]],
            width_m: 4.0,
            shoulder_m: 2.0,
            ..RoadSpline::default()
        })
        .expect("road");
    let bounds = network.bounds().expect("bounds");
    assert!(bounds[0] <= -4.0 && bounds[2] >= 14.0);
    assert!(bounds[1] <= -4.0 && bounds[3] >= 4.0);
    let carve = network.carve_at(5.0, 0.0).expect("carve");
    assert_eq!(carve.depth_m, 2.0);
}

#[test]
fn curved_road_samples_are_finite_and_ordered() {
    let spline = RoadSpline {
        points: vec![
            [0.0, 0.0],
            [30.0, 10.0],
            [60.0, -15.0],
            [90.0, 5.0],
        ],
        ..RoadSpline::default()
    };
    let path = spline.bake().expect("curved road");
    assert!(path.total_length_m() > 90.0);
    let samples = path.table().samples();
    assert!(samples.len() > 8);
    for pair in samples.windows(2) {
        assert!(pair[0].distance_m <= pair[1].distance_m);
        assert!(pair[0].position[0].is_finite());
        assert!(pair[1].position[1].is_finite());
    }
    assert!(path.carve_at(30.0, 10.0).is_some());
}

#[test]
fn chunk_point_hash_is_stable() {
    let first = chunk_point_hash(9, ChunkCoord::new(-4, 7), 3);
    let second = chunk_point_hash(9, ChunkCoord::new(-4, 7), 3);
    assert_eq!(first, second);
    assert_ne!(first, chunk_point_hash(9, ChunkCoord::new(-4, 7), 2));
}


#[test]
fn region_bounds_shapes_and_point_selection_are_stable() {
    let bounds = TerrainRegionBounds::new(0.0, 0.0, 64.0, 64.0);
    assert!(bounds.contains_point(32.0, 32.0));
    assert!(!bounds.contains_point(65.0, 32.0));
    let polygon = TerrainRegionShape::Polygon {
        points: vec![[8.0, 8.0], [56.0, 8.0], [56.0, 56.0], [8.0, 56.0]],
    };
    polygon.validate(&bounds, "region").unwrap();
    assert!(polygon.contains(&bounds, 32.0, 32.0));
    assert!(!polygon.contains(&bounds, 2.0, 2.0));
    assert!(point_in_polygon(
        &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
        5.0,
        5.0
    ));

    let mut left = TerrainRegionRecord::new("left", TerrainRegionBounds::new(0.0, 0.0, 32.0, 64.0), 1);
    left.uuid = Uuid::from_u128(1);
    let mut right = TerrainRegionRecord::new("right", TerrainRegionBounds::new(32.0, 0.0, 64.0, 64.0), 2);
    right.uuid = Uuid::from_u128(2);
    validate_region_layout(&[left.clone(), right.clone()], 64.0).expect("touching regions");
    assert_eq!(region_at(&[left, right], 40.0, 10.0).unwrap().name, "right");
}

#[test]
fn brush_modes_falloff_symmetry_and_grid_snap_are_deterministic() {
    let stroke = TerrainBrushStroke::raise(8.0, 8.0, 4.0, 2.0)
        .with_falloff(TerrainBrushFalloff::Linear)
        .with_symmetry(TerrainBrushSymmetry::X, [8.0, 8.0]);
    stroke.validate().unwrap();
    assert!((stroke.weight_at(8.0, 8.0) - 1.0).abs() < 1.0e-6);
    assert!(stroke.weight_at(11.9, 8.0) < 0.1);
    let centers = stroke.dab_centers();
    assert_eq!(centers, vec![[8.0, 8.0]]);

    let mut heights = vec![0.0f32; 32 * 32];
    let edited = apply_height_brush(&mut heights, 32, 0.0, 0.0, 1.0, &stroke).unwrap();
    assert!(edited > 0);
    assert!(heights[8 * 32 + 8] > heights[8 * 32 + 4]);
    let mut second = vec![0.0f32; 32 * 32];
    apply_height_brush(&mut second, 32, 0.0, 0.0, 1.0, &stroke).unwrap();
    assert_eq!(heights, second);

    let snapped = TerrainBrushStroke {
        grid_snap_m: 2.0,
        ..TerrainBrushStroke::raise(3.2, 7.8, 2.0, 1.0)
    };
    assert_eq!(snapped.dab_centers(), vec![[4.0, 8.0]]);

    let mut terrace = vec![3.7f32; 16 * 16];
    let terrace_stroke = TerrainBrushStroke {
        center_x: 8.0,
        center_z: 8.0,
        radius_m: 6.0,
        strength: 1.0,
        mode: TerrainBrushMode::Terrace {
            step_m: 2.0,
            strength: 1.0,
        },
        ..TerrainBrushStroke::default()
    };
    apply_height_brush(&mut terrace, 16, 0.0, 0.0, 1.0, &terrace_stroke).unwrap();
    assert!((terrace[8 * 16 + 8] - 4.0).abs() < 0.05);
}

#[test]
fn presets_render_deterministic_shaded_relief_previews() {
    assert_eq!(terrain_presets().len(), TERRAIN_PRESET_IDS.len());
    for id in TERRAIN_PRESET_IDS {
        assert!(terrain_preset(id).is_some(), "missing preset {id}");
    }
    let first = render_preset_preview("mountain", 128).expect("preview");
    let second = render_preset_preview("mountain", 128).expect("preview");
    assert_eq!(first, second);
    assert_eq!(first.width, 128);
    assert_eq!(first.rgba.len(), 128 * 128 * 4);
    assert!(first.max_height_m > first.min_height_m);
    let unique = first
        .rgba
        .chunks_exact(4)
        .map(|pixel| (pixel[0], pixel[1], pixel[2], pixel[3]))
        .collect::<std::collections::BTreeSet<_>>();
    assert!(
        unique.len() > 64,
        "preview looks like a placeholder ({} unique colors)",
        unique.len()
    );
    assert!(terrain_preset("road").is_some());
    assert!(render_preset_preview("unknown", 128).is_err());
}

#[test]
fn terrain_root_and_region_nodes_reject_generic_deletion() {
    let mut scene = crate::scene::SceneGraph::new();
    let root = scene.add_root("Terrain Root");
    if let Some(node) = scene.get_mut(root) {
        node.terrain_root = true;
        node.locked = true;
        node.is_folder = true;
    }
    assert!(!scene.remove_node(root));
    assert!(scene
        .terrain_deletion_block_reason(root)
        .unwrap()
        .contains("terrain.root.remove"));
    let region = scene.add_child(root, "Region");
    let root_uuid = scene.get(root).unwrap().uuid;
    if let Some(node) = scene.get_mut(region) {
        node.terrain_region = Some(TerrainRegionComponent::new(
            root_uuid,
            uuid::Uuid::from_u128(9),
        ));
    }
    assert!(!scene.remove_node(region));
    assert!(!scene.remove_node(root), "parent deletion must be blocked");
    assert!(scene.remove_node_forced(region));
    assert!(scene.get(region).unwrap().name.is_empty());
}

#[test]
fn radial_deform_uses_shared_surface_identity() {
    let target = SurfaceTargetId::terrain(Uuid::from_u128(1), Uuid::from_u128(2));
    assert_eq!(target.kind, SurfaceTargetKind::TerrainRegion);
    let deform = RadialDeform {
        center: [0.0, 0.0, 0.0],
        radius_m: 10.0,
        amount_m: 2.0,
        falloff_power: 2.0,
        kind: RadialDeformKind::Raise,
        flatten_height_m: 0.0,
        max_samples: 1024,
    };
    deform.validate().unwrap();
    assert!((deform.weight_at(0.0, 0.0) - 1.0).abs() < 1.0e-6);
    assert!(deform.weight_at(9.0, 0.0) < 0.05);
    assert_eq!(deform.weight_at(20.0, 0.0), 0.0);
    assert!((deform.solve_height(3.0, 0.0, 0.0) - 5.0).abs() < 1.0e-6);
}

