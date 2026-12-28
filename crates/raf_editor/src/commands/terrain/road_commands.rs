use super::*;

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
    let grades = road_grade_reports(command, project_root, scene, &reference, grade_limit);
    let changed = report.changed;
    let lines = vec![format!(
        "Applied {} road operation(s): {} added, {} updated, {} removed; {} road(s) in terrain{}",
        report.operations,
        report.added,
        report.updated,
        report.removed,
        report.roads.len(),
        grade_summary_line(&grades)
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
