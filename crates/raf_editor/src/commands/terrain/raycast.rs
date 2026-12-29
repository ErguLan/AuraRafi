use super::*;
use raf_assets::terrain::{LocalTerrainSample, TerrainSampleSource, TerrainSampler};

fn terrain_raycast_source_label(source: TerrainSampleSource) -> &'static str {
    match source {
        TerrainSampleSource::Auto => "auto",
        TerrainSampleSource::Disk => "disk",
        TerrainSampleSource::Generated => "generated",
        TerrainSampleSource::Flat => "flat",
    }
}

pub(super) fn run_raycast(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: Option<&SceneGraph>,
) -> Result<CommandOutput, String> {
    let world = load_world(command, project_root, scene, false)?;
    let origin = match parse_vec3_arg(command, &["origin"])? {
        Some(origin) => origin,
        None => [
            required_f32(command, &["x", "origin_x"])?,
            required_f32(command, &["y", "origin_y"])?,
            required_f32(command, &["z", "origin_z"])?,
        ],
    };
    let direction = parse_vec3_arg(command, &["direction", "dir"])?.unwrap_or([
        f32_arg(command, &["dx", "dir_x"])?.unwrap_or(0.0),
        f32_arg(command, &["dy", "dir_y"])?.unwrap_or(-1.0),
        f32_arg(command, &["dz", "dir_z"])?.unwrap_or(0.0),
    ]);
    if !origin.iter().all(|value| value.is_finite()) {
        return Err("Raycast origin must be finite.".to_string());
    }
    let (local_x, local_z, _space) =
        resolve_terrain_xz(command, &world, scene, origin[0], origin[2])?;
    let origin = [local_x, origin[1], local_z];
    let max_distance = f32_arg(command, &["max_distance", "distance"])?.unwrap_or(1024.0);
    if !max_distance.is_finite() || max_distance <= 0.0 || max_distance > 1_000_000.0 {
        return Err(
            "Raycast max_distance must be finite, positive and at most 1000000.".to_string(),
        );
    }
    let length =
        (direction[0] * direction[0] + direction[1] * direction[1] + direction[2] * direction[2])
            .sqrt();
    if !length.is_finite() || length <= 1.0e-6 {
        return Err("Raycast direction must be a non-zero finite vector.".to_string());
    }
    let direction = [
        direction[0] / length,
        direction[1] / length,
        direction[2] / length,
    ];
    let lod = lod_arg(command)?.unwrap_or(0);
    validate_lod(&world.manifest, lod)?;
    let source_raw = string_arg(command, &["source"]).unwrap_or_else(|| "auto".to_string());
    let source = TerrainSampleSource::parse(&source_raw)?;
    let requested_source = terrain_raycast_source_label(source);
    let region_filter = region_reference(command)
        .map(|reference| find_region_record(&world.manifest, reference))
        .transpose()?
        .map(|region| region.uuid);
    let explicit_step = f32_arg(command, &["step"])?;
    let step = match explicit_step {
        Some(step) => {
            if !step.is_finite() || step <= 0.0 {
                return Err("Raycast step must be finite and positive.".to_string());
            }
            step
        }
        None => (world.manifest.chunk_size_m / 128.0).clamp(0.05, 0.5),
    };

    let mut sampler = TerrainSampler::new(world.manifest.clone(), &world.manifest_path);
    let mut sample_at = |x: f32, z: f32| -> Result<Option<LocalTerrainSample>, String> {
        let Some(sample) = sampler.sample(x, z, lod, source)? else {
            return Ok(None);
        };
        if region_filter.is_some_and(|region| sample.region != Some(region)) {
            return Ok(None);
        }
        Ok(Some(sample))
    };

    let mut hit: Option<(f32, f32, f32, LocalTerrainSample)> = None;
    let mut any_surface = false;
    let mut previous: Option<(f32, f32)> = None;
    let mut index: u64 = 0;
    loop {
        let t = ((index as f64) * (step as f64)).min(max_distance as f64) as f32;
        let x = origin[0] + direction[0] * t;
        let y = origin[1] + direction[1] * t;
        let z = origin[2] + direction[2] * t;
        let sample = sample_at(x, z)?;
        if let Some(sample) = sample {
            any_surface = true;
            let delta = y - sample.height_m;
            if hit.is_none() {
                if t <= 1.0e-6 && delta <= 0.0 {
                    hit = Some((t, x, z, sample));
                    break;
                }
                if let Some((prev_t, prev_delta)) = previous {
                    if prev_delta > 0.0 && delta <= 0.0 {
                        let mut low = prev_t;
                        let mut high = t;
                        for _ in 0..8 {
                            let middle = (low + high) * 0.5;
                            let middle_x = origin[0] + direction[0] * middle;
                            let middle_y = origin[1] + direction[1] * middle;
                            let middle_z = origin[2] + direction[2] * middle;
                            match sample_at(middle_x, middle_z)? {
                                Some(middle_sample)
                                    if middle_y - middle_sample.height_m <= 0.0 =>
                                {
                                    high = middle;
                                }
                                Some(_) => low = middle,
                                None => low = middle,
                            }
                        }
                        let hit_x = origin[0] + direction[0] * high;
                        let hit_z = origin[2] + direction[2] * high;
                        let hit_sample = sample_at(hit_x, hit_z)?.unwrap_or_else(|| sample.clone());
                        hit = Some((high, hit_x, hit_z, hit_sample));
                        break;
                    }
                }
            }
            previous = Some((t, delta));
        } else {
            previous = None;
        }
        if t >= max_distance {
            break;
        }
        index = index.saturating_add(1);
    }

    let data = if let Some((t, x, z, sample)) = hit {
        let point = [x, sample.height_m, z];
        json!({
            "ok": true,
            "path": world.reference.as_str(),
            "hit": true,
            "point": point,
            "normal": sample.normal,
            "height_m": sample.height_m,
            "distance_m": t,
            "region": sample.region.map(|uuid| uuid.to_string()),
            "chunk": {"x": sample.chunk.x, "z": sample.chunk.z},
            "lod": sample.lod,
            "source": sample.source,
            "requested_source": requested_source,
            "has_surface": true,
            "scene_changed": false,
        })
    } else {
        let has_authored_surface = any_surface || !world.manifest.authored_chunks().is_empty();
        json!({
            "ok": true,
            "path": world.reference.as_str(),
            "hit": false,
            "origin": origin,
            "direction": direction,
            "max_distance": max_distance,
            "has_surface": any_surface,
            "has_authored_surface": has_authored_surface,
            "lod": lod,
            "source": Value::Null,
            "requested_source": requested_source,
            "scene_changed": false,
        })
    };
    let lines = vec![if data["hit"] == json!(true) {
        format!(
            "Raycast hit terrain at {:.2} m ({} m height, source {}).",
            data["distance_m"].as_f64().unwrap_or(0.0),
            data["height_m"].as_f64().unwrap_or(0.0),
            data["source"].as_str().unwrap_or("unknown")
        )
    } else {
        format!("Raycast found no terrain surface within {:.2} m.", max_distance)
    }];
    Ok(CommandOutput::info(command.name.clone(), lines, data))
}
