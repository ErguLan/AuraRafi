use super::*;
use raf_assets::terrain::{TerrainSampleSource, TerrainSampler};

fn terrain_cross_source_label(source: TerrainSampleSource) -> &'static str {
    match source {
        TerrainSampleSource::Auto => "auto",
        TerrainSampleSource::Disk => "disk",
        TerrainSampleSource::Generated => "generated",
        TerrainSampleSource::Flat => "flat",
    }
}

fn terrain_cross_from(command: &ParsedCommand) -> Result<[f32; 2], String> {
    if let Some(point) = parse_point_arg(command, &["from", "origin", "start", "from_point"])? {
        return Ok(point);
    }
    let x = f32_arg(command, &["x1", "from_x"])?;
    let z = f32_arg(command, &["z1", "from_z"])?;
    match (x, z) {
        (Some(x), Some(z)) => Ok([x, z]),
        _ => Err(
            "Cross-section 'from' requires [x,z] or x1/z1 (from_x/from_z).".to_string(),
        ),
    }
}

fn terrain_cross_to(command: &ParsedCommand) -> Result<[f32; 2], String> {
    if let Some(point) = parse_point_arg(
        command,
        &["to", "destination", "end", "to_point"],
    )? {
        return Ok(point);
    }
    let x = f32_arg(command, &["x2", "to_x"])?;
    let z = f32_arg(command, &["z2", "to_z"])?;
    match (x, z) {
        (Some(x), Some(z)) => Ok([x, z]),
        _ => Err(
            "Cross-section 'to' requires [x,z] or x2/z2 (to_x/to_z).".to_string(),
        ),
    }
}

pub(super) fn run_cross_section(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: Option<&SceneGraph>,
) -> Result<CommandOutput, String> {
    let world = load_world(command, project_root, scene, false)?;
    let from = terrain_cross_from(command)?;
    let to = terrain_cross_to(command)?;
    if !from[0].is_finite() || !from[1].is_finite() || !to[0].is_finite() || !to[1].is_finite()
    {
        return Err("Cross-section endpoints must be finite.".to_string());
    }
    let dx = to[0] - from[0];
    let dz = to[1] - from[1];
    let length_m = (dx * dx + dz * dz).sqrt();
    if !length_m.is_finite() || length_m <= 1.0e-6 {
        return Err("Cross-section endpoints must differ to define a positive length.".to_string());
    }
    let samples = usize_arg(command, &["samples", "resolution", "sample_count"])?.unwrap_or(64);
    if !(2..=4096).contains(&samples) {
        return Err(format!(
            "Cross-section samples must be within 2..=4096; received {samples}."
        ));
    }
    let lod = lod_arg(command)?.unwrap_or(0);
    validate_lod(&world.manifest, lod)?;
    let source_raw = string_arg(command, &["source"]).unwrap_or_else(|| "auto".to_string());
    let source = TerrainSampleSource::parse(&source_raw)?;
    let requested_source = terrain_cross_source_label(source);
    let region_filter = region_reference(command)
        .map(|reference| find_region_record(&world.manifest, reference))
        .transpose()?
        .map(|region| region.uuid);

    let mut sampler = TerrainSampler::new(world.manifest.clone(), &world.manifest_path);
    let divisor = (samples - 1) as f32;
    let mut covered = 0usize;
    let mut missing = 0usize;
    let mut min_height = f32::INFINITY;
    let mut max_height = f32::NEG_INFINITY;
    let mut sum_height = 0.0f64;
    let mut ascent_m = 0.0f32;
    let mut descent_m = 0.0f32;
    let mut max_step_change_m = 0.0f32;
    let mut max_grade_deg = 0.0f32;
    let mut grade_sum_deg = 0.0f64;
    let mut grade_segments = 0usize;
    let mut previous: Option<(f32, f32, f32)> = None;
    let mut points = Vec::with_capacity(samples);

    for index in 0..samples {
        let t = index as f32 / divisor;
        let x = from[0] + dx * t;
        let z = from[1] + dz * t;
        let distance_m = length_m * t;
        let sample = match sampler.sample(x, z, lod, source)? {
            Some(sample)
                if region_filter.map_or(true, |region| sample.region == Some(region)) =>
            {
                Some(sample)
            }
            _ => None,
        };
        match sample {
            Some(sample) => {
                covered += 1;
                if sample.height_m.is_finite() {
                    min_height = min_height.min(sample.height_m);
                    max_height = max_height.max(sample.height_m);
                    sum_height += sample.height_m as f64;
                }
                if let Some((prev_x, prev_z, prev_height)) = previous {
                    let delta = sample.height_m - prev_height;
                    if delta.is_finite() {
                        if delta > 0.0 {
                            ascent_m += delta;
                        } else {
                            descent_m += -delta;
                        }
                        max_step_change_m = max_step_change_m.max(delta.abs());
                        let horizontal =
                            ((x - prev_x).powi(2) + (z - prev_z).powi(2)).sqrt();
                        if horizontal > 1.0e-6 {
                            let grade = delta.abs().atan2(horizontal).to_degrees();
                            if grade.is_finite() {
                                max_grade_deg = max_grade_deg.max(grade);
                                grade_sum_deg += grade as f64;
                                grade_segments += 1;
                            }
                        }
                    }
                }
                previous = Some((x, z, sample.height_m));
                points.push(json!({
                    "index": index,
                    "t": t,
                    "distance_m": distance_m,
                    "x": x,
                    "z": z,
                    "has_surface": true,
                    "height_m": sample.height_m,
                    "slope_degrees": sample.slope_degrees,
                    "source": sample.source,
                    "region": sample.region.map(|uuid| uuid.to_string()),
                    "layer_index": sample.layer_index,
                }));
            }
            None => {
                missing += 1;
                previous = None;
                points.push(json!({
                    "index": index,
                    "t": t,
                    "distance_m": distance_m,
                    "x": x,
                    "z": z,
                    "has_surface": false,
                }));
            }
        }
    }

    let min_height_value = if covered > 0 && min_height.is_finite() {
        json!(min_height)
    } else {
        json!(0.0)
    };
    let max_height_value = if covered > 0 && max_height.is_finite() {
        json!(max_height)
    } else {
        json!(0.0)
    };
    let mean_height_value = if covered > 0 {
        json!(sum_height / covered as f64)
    } else {
        json!(0.0)
    };
    let mean_abs_grade_deg = if grade_segments > 0 {
        (grade_sum_deg / grade_segments as f64) as f32
    } else {
        0.0
    };
    let summary = json!({
        "covered": covered,
        "missing": missing,
        "min_height_m": min_height_value.clone(),
        "max_height_m": max_height_value.clone(),
        "mean_height_m": mean_height_value.clone(),
        "ascent_m": ascent_m,
        "descent_m": descent_m,
        "max_grade_deg": max_grade_deg,
        "mean_abs_grade_deg": mean_abs_grade_deg,
        "max_step_change_m": max_step_change_m,
        "length_m": length_m,
    });
    let data = json!({
        "ok": true,
        "path": world.reference.as_str(),
        "from": from,
        "to": to,
        "samples": samples,
        "lod": lod,
        "source": requested_source,
        "requested_source": requested_source,
        "region": region_filter.map(|uuid| uuid.to_string()),
        "length_m": length_m,
        "points": points,
        "summary": summary,
        "covered": covered,
        "missing": missing,
        "min_height_m": min_height_value,
        "max_height_m": max_height_value,
        "mean_height_m": mean_height_value,
        "ascent_m": ascent_m,
        "descent_m": descent_m,
        "max_grade_deg": max_grade_deg,
        "mean_abs_grade_deg": mean_abs_grade_deg,
        "max_step_change_m": max_step_change_m,
        "scene_changed": false,
    });

    let height_line = if covered > 0 && min_height.is_finite() && max_height.is_finite() {
        format!(
            "height {:.2}..{:.2} m, ascent {:.2} m, descent {:.2} m, max grade {:.1} deg",
            min_height, max_height, ascent_m, descent_m, max_grade_deg
        )
    } else {
        "no covered surface".to_string()
    };
    let lines = vec![format!(
        "Cross-section {} -> {} ({:.2} m, {} samples): {} covered, {} missing; {}.",
        format_point_pair(from),
        format_point_pair(to),
        length_m,
        samples,
        covered,
        missing,
        height_line
    )];
    Ok(CommandOutput::info(command.name.clone(), lines, data))
}

fn format_point_pair(point: [f32; 2]) -> String {
    format!("({:.2}, {:.2})", point[0], point[1])
}
