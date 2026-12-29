use super::road_model::{road_operations, RoadOperation};
use super::*;
use raf_assets::terrain::build_flat_height_page;
use raf_core::terrain::TERRAIN_PAGE_HALO;

pub(super) fn run_road(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let root = open_project(project_root)?;
    let (reference, _) = if let Some(raw) = reference_arg(command) {
        let (reference, path) = resolve_terrain_reference(root, raw)?;
        if !path.is_file() {
            return Err(format!(
                "Terrain asset '{reference}' was not found under the project assets directory."
            ));
        }
        (reference, path)
    } else {
        (String::new(), PathBuf::new())
    };
    let Some(scene) = scene else {
        return Err("terrain.road requires a scene; run it from the editor.".to_string());
    };
    let value = road_json_value(command)?;
    let grade_limit = f32_arg(command, &["max_grade", "max_grade_percent", "grade_limit"])?;
    validate_road_points_in_terrain(project_root, scene, &reference, &value)?;
    if dry_run {
        let mut preview_scene = (*scene).clone();
        let report = apply_road_operations(&mut preview_scene, &reference, &value)?;
        let grades = road_grade_reports(
            command,
            project_root,
            &preview_scene,
            &reference,
            grade_limit,
        );
        let lines = vec![format!(
            "Would apply {} road operation(s): {} added, {} updated, {} removed{}",
            report.operations,
            report.added,
            report.updated,
            report.removed,
            grade_summary_line(&grades)
        )];
        return Ok(CommandOutput::info(
            command.name.clone(),
            lines,
            road_report_json(&report, true, &grades, grade_limit),
        ));
    }
    let report = apply_road_operations(scene, &reference, &value)?;
    let authored_pages = if report.changed {
        author_road_corridor_pages(project_root, scene, &reference)?
    } else {
        0
    };
    let grades = road_grade_reports(command, project_root, scene, &reference, grade_limit);
    let changed = report.changed;
    let lines = vec![format!(
        "Applied {} road operation(s): {} added, {} updated, {} removed; {} road(s) in terrain{}; {} corridor page(s) authored. Points are terrain-local meters.",
        report.operations,
        report.added,
        report.updated,
        report.removed,
        report.roads.len(),
        grade_summary_line(&grades),
        authored_pages
    )];
    if changed {
        Ok(CommandOutput::changed(
            command.name.clone(),
            lines,
            road_report_json(&report, false, &grades, grade_limit),
        ))
    } else {
        Ok(CommandOutput::info(
            command.name.clone(),
            lines,
            road_report_json(&report, false, &grades, grade_limit),
        ))
    }
}

/// Compact human-readable grade summary for road command lines.
pub(super) fn grade_summary_line(grades: &[Value]) -> String {
    let max = grades
        .iter()
        .filter_map(|grade| grade.get("max_grade_percent"))
        .filter_map(Value::as_f64)
        .fold(None::<f64>, |max, value| {
            Some(max.map_or(value, |max| max.max(value)))
        });
    match max {
        Some(max) => format!("; steepest sampled grade {max:.1}%"),
        None => String::new(),
    }
}

/// Samples the authored height field along every enabled road centerline.
///
/// Road carving happens on the rendered surface, but the grade of the carved
/// ribbon follows the authored terrain at the centerline. The report makes the
/// slope and collision state of a cut verifiable by the editor, CLI and agent.
pub(super) fn road_grade_reports(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &SceneGraph,
    reference: &str,
    grade_limit: Option<f32>,
) -> Vec<Value> {
    if reference.trim().is_empty() {
        return Vec::new();
    }
    let Ok(world) = load_world(command, project_root, Some(scene), false) else {
        return Vec::new();
    };
    let Ok(terrain) = find_terrain_node(scene, reference) else {
        return Vec::new();
    };
    let chunks_dir = terrain_chunks_dir(&world.manifest_path);
    let mut cache = std::collections::BTreeMap::new();
    let mut rows = Vec::new();
    for (_, node) in scene.iter() {
        if node.parent != Some(terrain) {
            continue;
        }
        let Some(road) = node.road.as_ref().filter(|road| road.enabled) else {
            continue;
        };
        let Ok(path) = road.spline.bake() else {
            continue;
        };
        let total = path.total_length_m().max(0.0);
        let step = road.spline.sample_step_m.max(2.0);
        let sample_count = ((total / step).floor() as usize + 1).clamp(2, 512);
        let mut heights: Vec<(f32, f32, f32)> = Vec::new();
        let mut missing = 0usize;
        for index in 0..sample_count {
            let distance = if sample_count > 1 {
                total * index as f32 / (sample_count - 1) as f32
            } else {
                0.0
            };
            let Some(sample) = path.sample_at_distance(distance) else {
                missing += 1;
                continue;
            };
            match sample_authored_surface(
                &world,
                &chunks_dir,
                &mut cache,
                sample.position[0],
                sample.position[1],
                0,
            ) {
                Ok(Some((surface, _, _))) => {
                    heights.push((distance, surface.height_m, surface.slope_degrees));
                }
                Ok(None) | Err(_) => missing += 1,
            }
        }
        let mut max_grade = 0.0f32;
        let mut grade_sum = 0.0f32;
        let mut grade_segments = 0usize;
        for pair in heights.windows(2) {
            let run = pair[1].0 - pair[0].0;
            if run <= 1.0e-3 {
                continue;
            }
            let grade = (pair[1].1 - pair[0].1) / run * 100.0;
            if grade.is_finite() {
                max_grade = max_grade.max(grade.abs());
                grade_sum += grade.abs();
                grade_segments += 1;
            }
        }
        let (height_min, height_max, slope_max) = heights.iter().fold(
            (f32::INFINITY, f32::NEG_INFINITY, 0.0f32),
            |(min, max, slope), sample| (min.min(sample.1), max.max(sample.1), slope.max(sample.2)),
        );
        let mean_grade = if grade_segments > 0 {
            grade_sum / grade_segments as f32
        } else {
            0.0
        };
        let grade_ok = grade_limit.map_or(true, |limit| {
            heights.len() >= 2 && max_grade <= limit.max(0.0)
        });
        rows.push(json!({
            "name": node.name,
            "uuid": node.uuid.to_string(),
            "length_m": total,
            "samples": heights.len(),
            "missing_samples": missing,
            "height_min_m": if height_min.is_finite() { height_min } else { 0.0 },
            "height_max_m": if height_max.is_finite() { height_max } else { 0.0 },
            "max_slope_degrees": slope_max,
            "max_grade_percent": max_grade,
            "mean_grade_percent": mean_grade,
            "grade_limit_percent": grade_limit,
            "grade_ok": grade_ok,
            "collision": world.manifest.collision,
        }));
    }
    rows
}

fn validate_road_points_in_terrain(
    project_root: Option<&Path>,
    scene: &SceneGraph,
    reference: &str,
    value: &Value,
) -> Result<(), String> {
    let world = load_world_for_roads(project_root, scene, reference)?;
    if world.manifest.is_endless() {
        return Ok(());
    }
    let size = world.manifest.size_m;
    for operation in road_operations(value)? {
        let points = match operation {
            RoadOperation::Add { component, .. } | RoadOperation::Update { component, .. } => {
                component.spline.points
            }
            RoadOperation::Remove { .. } | RoadOperation::List => continue,
        };
        for (index, point) in points.iter().enumerate() {
            if point[0] < 0.0 || point[1] < 0.0 || point[0] > size || point[1] > size {
                return Err(format!(
                    "Road point {index} ({}, {}) is outside terrain-local 0..={size}. Road points are terrain-local meters, not world meters.",
                    point[0], point[1]
                ));
            }
        }
    }
    Ok(())
}

fn load_world_for_roads(
    project_root: Option<&Path>,
    scene: &SceneGraph,
    reference: &str,
) -> Result<TerrainWorld, String> {
    let mut command = ParsedCommand {
        raw: String::new(),
        name: "terrain.road".to_string(),
        args: Default::default(),
        positional: Vec::new(),
        structured_args: None,
    };
    if !reference.trim().is_empty() {
        command
            .args
            .insert("path".to_string(), reference.to_string());
    }
    load_world(&command, project_root, Some(scene), true)
}

/// Writes flat pages under every enabled road so the ribbon has authored
/// ground. A road no longer depends on lighting the whole region canvas.
fn author_road_corridor_pages(
    project_root: Option<&Path>,
    scene: &SceneGraph,
    reference: &str,
) -> Result<usize, String> {
    let mut world = load_world_for_roads(project_root, scene, reference)?;
    let terrain = find_terrain_node(scene, world.reference.as_str())?;
    let mut chunks = BTreeSet::new();
    for (_, node) in scene.iter() {
        if node.parent != Some(terrain) {
            continue;
        }
        let Some(road) = node.road.as_ref().filter(|road| road.enabled) else {
            continue;
        };
        let margin = road.spline.width_m * 0.5 + road.spline.shoulder_m + 1.0;
        let mut min_x = f32::INFINITY;
        let mut min_z = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_z = f32::NEG_INFINITY;
        for point in &road.spline.points {
            min_x = min_x.min(point[0]);
            min_z = min_z.min(point[1]);
            max_x = max_x.max(point[0]);
            max_z = max_z.max(point[1]);
        }
        if !min_x.is_finite() {
            continue;
        }
        let bounds = TerrainRegionBounds::new(
            min_x - margin,
            min_z - margin,
            max_x + margin,
            max_z + margin,
        );
        let Some((start_x, end_x, start_z, end_z)) = chunk_range_for_bounds(&world.manifest, &bounds)?
        else {
            continue;
        };
        for z in start_z..=end_z {
            for x in start_x..=end_x {
                chunks.insert(ChunkCoord::new(x, z));
            }
        }
    }
    if chunks.is_empty() {
        return Ok(0);
    }
    let chunks_dir = terrain_chunks_dir(&world.manifest_path);
    let mut written = 0usize;
    for chunk in chunks {
        let region = world
            .manifest
            .region_for_chunk(chunk)
            .map(|region| region.uuid)
            .ok_or_else(|| {
                format!(
                    "Road corridor chunk ({}, {}) is outside every terrain region.",
                    chunk.x, chunk.z
                )
            })?;
        if world.manifest.page_record(region, chunk, 0).is_some()
            && height_page_path(&chunks_dir, chunk, 0).is_file()
        {
            continue;
        }
        let height = build_flat_height_page(
            chunk,
            0,
            world.manifest.chunk_size_m,
            world.manifest.height_resolution_m,
            world.manifest.base_height_m,
            world.manifest.height_scale_m,
            TERRAIN_PAGE_HALO,
        )
        .map_err(|error| format!("Cannot build road corridor page: {error}"))?;
        let height_encoded = height
            .to_bytes()
            .map_err(|error| format!("Cannot encode road corridor page: {error}"))?;
        write_height_page(height_page_path(&chunks_dir, chunk, 0), &height)
            .map_err(|error| format!("Cannot write road corridor page: {error}"))?;
        let layer_defs = world.manifest.region_layer_defs(region);
        let mut layer_checksum = None;
        let mut layer_bytes = 0u64;
        if !layer_defs.is_empty() {
            let layer = TerrainLayerPage::from_height_page(
                &height,
                &layer_defs,
                &world.manifest.auto_rules,
            )
            .map_err(|error| format!("Cannot build road corridor layers: {error}"))?;
            let layer_encoded = layer
                .to_bytes()
                .map_err(|error| format!("Cannot encode road corridor layers: {error}"))?;
            write_layer_page(layer_page_path(&chunks_dir, chunk, 0), &layer)
                .map_err(|error| format!("Cannot write road corridor layers: {error}"))?;
            layer_checksum = Some(checksum32(
                &layer_encoded[raf_assets::terrain::TERRAIN_LAYER_PAGE_HEADER_BYTES..],
            ));
            layer_bytes = layer_encoded.len() as u64;
        }
        let record = TerrainRegionPage {
            chunk_x: chunk.x,
            chunk_z: chunk.z,
            lod: 0,
            height_checksum: checksum32(
                &height_encoded[raf_assets::terrain::TERRAIN_HEIGHT_PAGE_HEADER_BYTES..],
            ),
            layer_checksum,
            height_bytes: height_encoded.len() as u64,
            layer_bytes,
            revision: 1,
        };
        world
            .manifest
            .register_page_everywhere(record)
            .map_err(|error| format!("Cannot register road corridor page: {error}"))?;
        written += 1;
    }
    if written > 0 {
        world
            .manifest
            .validate()
            .map_err(|error| format!("Road corridor manifest is invalid: {error}"))?;
        world.save()?;
    }
    Ok(written)
}
