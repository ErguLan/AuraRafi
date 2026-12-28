use super::*;
use raf_assets::terrain::{TerrainSampleSource, TerrainSampler};

fn terrain_stats_source_label(source: TerrainSampleSource) -> &'static str {
    match source {
        TerrainSampleSource::Auto => "auto",
        TerrainSampleSource::Disk => "disk",
        TerrainSampleSource::Generated => "generated",
        TerrainSampleSource::Flat => "flat",
    }
}

fn terrain_stats_has_bounds_args(command: &ParsedCommand) -> bool {
    ["bounds", "min_x", "min_z", "max_x", "max_z"]
        .iter()
        .any(|name| command.structured_arg(name).is_some() || command.arg(name).is_some())
}

fn terrain_stats_bounds(
    command: &ParsedCommand,
    manifest: &TerrainManifest,
    region: Option<&TerrainRegionRecord>,
) -> Result<(TerrainRegionBounds, &'static str, Option<String>), String> {
    if terrain_stats_has_bounds_args(command) {
        let bounds = parse_bounds(command)?;
        bounds.validate("Terrain stats bounds")?;
        return Ok((bounds, "explicit", None));
    }
    if let Some(region) = region {
        region.bounds.validate("Terrain stats region bounds")?;
        return Ok((region.bounds, "region", None));
    }
    let bounds = TerrainRegionBounds::new(0.0, 0.0, manifest.size_m, manifest.size_m);
    bounds.validate("Terrain stats bounds")?;
    if manifest.is_endless() {
        Ok((
            bounds,
            "endless_home",
            Some(
                "Endless world has no outer bounds; sampled the nominal home 0..size_m. Pass bounds or region to inspect another area."
                    .to_string(),
            ),
        ))
    } else {
        Ok((bounds, "world", None))
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct TerrainPageFileScan {
    height_pages: usize,
    layer_pages: usize,
    total_bytes: u64,
}

fn terrain_stats_scan_page_files(chunks_dir: &Path) -> TerrainPageFileScan {
    let mut scan = TerrainPageFileScan::default();
    let Ok(entries) = std::fs::read_dir(chunks_dir) else {
        return scan;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(is_height) = terrain_stats_page_kind(name) else {
            continue;
        };
        if is_height {
            scan.height_pages += 1;
        } else {
            scan.layer_pages += 1;
        }
        scan.total_bytes = scan.total_bytes.saturating_add(metadata.len());
    }
    scan
}

fn terrain_stats_page_kind(name: &str) -> Option<bool> {
    let (stem, is_height) = if let Some(stem) = name.strip_suffix(".rth") {
        (stem, true)
    } else if let Some(stem) = name.strip_suffix(".rtw") {
        (stem, false)
    } else {
        return None;
    };
    let rest = stem.strip_prefix("chunk_")?;
    let mut parts = rest.split('_');
    let x = parts.next()?.parse::<i32>().ok()?;
    let z = parts.next()?.parse::<i32>().ok()?;
    let lod = parts.next()?.strip_prefix("lod")?.parse::<u8>().ok()?;
    let _ = (x, z, lod);
    if parts.next().is_some() {
        return None;
    }
    Some(is_height)
}

pub(super) fn run_stats(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: Option<&SceneGraph>,
) -> Result<CommandOutput, String> {
    let world = load_world(command, project_root, scene, false)?;
    let source_raw = string_arg(command, &["source"]).unwrap_or_else(|| "auto".to_string());
    let source = TerrainSampleSource::parse(&source_raw)?;
    let requested_source = terrain_stats_source_label(source);
    let lod = lod_arg(command)?.unwrap_or(0);
    validate_lod(&world.manifest, lod)?;
    let resolution = usize_arg(command, &["samples", "resolution"])?.unwrap_or(96);
    if !(2..=2048).contains(&resolution) {
        return Err(format!(
            "Terrain stats samples must be within 2..=2048; received {resolution}."
        ));
    }
    let include_layers = bool_arg(command, &["include_layers"])?.unwrap_or(true);
    let region_record = match region_reference(command) {
        Some(reference) => Some(find_region_record(&world.manifest, reference)?),
        None => None,
    };
    let region_uuid = region_record.map(|record| record.uuid);
    let (bounds, bounds_origin, bounds_note) =
        terrain_stats_bounds(command, &world.manifest, region_record)?;
    let disk = terrain_stats_scan_page_files(&terrain_chunks_dir(&world.manifest_path));

    let width = resolution;
    let height = resolution;
    let total = width.saturating_mul(height);
    let span_x = bounds.width();
    let span_z = bounds.height();
    let mut covered = 0usize;
    let mut missing = 0usize;
    let mut source_counts = [0usize; 3];
    let mut min_height = f32::INFINITY;
    let mut max_height = f32::NEG_INFINITY;
    let mut sum_height = 0.0f64;
    let mut sum_height_sq = 0.0f64;
    let mut min_slope = f32::INFINITY;
    let mut max_slope = f32::NEG_INFINITY;
    let mut sum_slope = 0.0f64;
    let mut flat_count = 0usize;
    let mut layer_counts: std::collections::BTreeMap<usize, (u64, Option<String>)> =
        std::collections::BTreeMap::new();
    if include_layers {
        for (index, layer) in world.manifest.layers.iter().enumerate() {
            layer_counts.insert(index, (0, Some(layer.material.clone())));
        }
        for region in &world.manifest.regions {
            for (index, layer) in region.layers.iter().enumerate() {
                layer_counts
                    .entry(index)
                    .or_insert((0, Some(layer.material.clone())));
            }
        }
    }

    let mut sampler = TerrainSampler::new(world.manifest.clone(), &world.manifest_path);
    for iz in 0..height {
        let z = bounds.min_z + ((iz as f32 + 0.5) / height as f32) * span_z;
        for ix in 0..width {
            let x = bounds.min_x + ((ix as f32 + 0.5) / width as f32) * span_x;
            match sampler.sample(x, z, lod, source)? {
                Some(sample) => {
                    covered += 1;
                    if sample.height_m.is_finite() {
                        min_height = min_height.min(sample.height_m);
                        max_height = max_height.max(sample.height_m);
                        sum_height += sample.height_m as f64;
                        sum_height_sq += (sample.height_m as f64) * (sample.height_m as f64);
                    }
                    let slope = if sample.slope_degrees.is_finite() {
                        sample.slope_degrees
                    } else {
                        0.0
                    };
                    min_slope = min_slope.min(slope);
                    max_slope = max_slope.max(slope);
                    sum_slope += slope as f64;
                    if slope < 2.0 {
                        flat_count += 1;
                    }
                    match sample.source {
                        "page" => source_counts[0] += 1,
                        "flat" => source_counts[1] += 1,
                        "generated" => source_counts[2] += 1,
                        _ => {}
                    }
                    if include_layers {
                        if let Some(index) = sample.layer_index {
                            let entry = layer_counts.entry(index).or_insert((0, None));
                            entry.0 += 1;
                            if entry.1.is_none() {
                                entry.1 = sampler
                                    .layer_defs_at(x, z)
                                    .get(index)
                                    .map(|layer| layer.material.clone());
                            }
                        }
                    }
                }
                None => missing += 1,
            }
        }
    }

    let coverage_ratio = if total > 0 {
        covered as f64 / total as f64
    } else {
        0.0
    };
    let height_min_value = if covered > 0 && min_height.is_finite() {
        json!(min_height)
    } else {
        json!(0.0)
    };
    let height_max_value = if covered > 0 && max_height.is_finite() {
        json!(max_height)
    } else {
        json!(0.0)
    };
    let mean_height = if covered > 0 {
        sum_height / covered as f64
    } else {
        0.0
    };
    let mean_height_value = json!(mean_height);
    let stddev_height = if covered > 0 {
        (sum_height_sq / covered as f64 - mean_height * mean_height)
            .max(0.0)
            .sqrt()
    } else {
        0.0
    };
    let stddev_height_value = json!(stddev_height);
    let mean_slope = if covered > 0 {
        sum_slope / covered as f64
    } else {
        0.0
    };
    let slope_min_value = if covered > 0 && min_slope.is_finite() {
        json!(min_slope)
    } else {
        json!(0.0)
    };
    let slope_mean_value = json!(mean_slope);
    let slope_max_value = if covered > 0 && max_slope.is_finite() {
        json!(max_slope)
    } else {
        json!(0.0)
    };
    let flat_ratio = if covered > 0 {
        flat_count as f64 / covered as f64
    } else {
        0.0
    };
    let layer_histogram: Vec<Value> = if include_layers {
        layer_counts
            .iter()
            .map(|(index, (count, material))| {
                json!({
                    "index": index,
                    "count": count,
                    "ratio": if covered > 0 {
                        *count as f64 / covered as f64
                    } else {
                        0.0
                    },
                    "material": material,
                })
            })
            .collect()
    } else {
        Vec::new()
    };

    let manifest = &world.manifest;
    let layers_json: Vec<Value> = manifest
        .layers
        .iter()
        .enumerate()
        .map(|(index, layer)| {
            json!({
                "index": index,
                "material": layer.material.as_str(),
                "tiling": layer.tiling,
            })
        })
        .collect();
    let regions_json: Vec<Value> = manifest
        .regions
        .iter()
        .map(|region| {
            json!({
                "uuid": region.uuid.to_string(),
                "name": region.name.as_str(),
                "bounds": [
                    region.bounds.min_x,
                    region.bounds.min_z,
                    region.bounds.max_x,
                    region.bounds.max_z
                ],
                "seed": region.seed,
                "has_generator": region.generator.is_some(),
                "has_climate": region.climate.is_some(),
                "layers": region.layers.len(),
                "page_records": region.pages.len(),
            })
        })
        .collect();
    let generator_json = serde_json::to_value(&manifest.generator)
        .map_err(|error| format!("Cannot serialize terrain generator: {error}"))?;
    let climate_json = serde_json::to_value(&manifest.climate)
        .map_err(|error| format!("Cannot serialize terrain climate: {error}"))?;
    let page_records = manifest.all_region_pages().count();
    let flat_canvas = sampler.is_flat_canvas();
    let source_counts_json = json!({
        "page": source_counts[0],
        "flat": source_counts[1],
        "generated": source_counts[2],
    });
    let layer_histogram_json = Value::Array(layer_histogram);
    let sampled = json!({
        "grid": resolution,
        "width": width,
        "height": height,
        "covered": covered,
        "missing": missing,
        "coverage_ratio": coverage_ratio,
        "min_height_m": height_min_value.clone(),
        "max_height_m": height_max_value.clone(),
        "mean_height_m": mean_height_value.clone(),
        "stddev_height_m": stddev_height_value.clone(),
        "min_slope_deg": slope_min_value.clone(),
        "mean_slope_deg": slope_mean_value.clone(),
        "max_slope_deg": slope_max_value.clone(),
        "flat_ratio": flat_ratio,
        "source_counts": source_counts_json.clone(),
        "layer_histogram": layer_histogram_json.clone(),
    });
    let mut payload = json!({
        "path": world.reference.as_str(),
        "name": manifest.name.as_str(),
        "extent": manifest.extent.as_str(),
        "endless": manifest.is_endless(),
        "size_m": manifest.size_m,
        "chunk_size_m": manifest.chunk_size_m,
        "height_resolution_m": manifest.height_resolution_m,
        "base_height_m": manifest.base_height_m,
        "height_scale_m": manifest.height_scale_m,
        "seed": manifest.seed,
        "generator": generator_json,
        "climate": climate_json,
        "collision": manifest.collision,
        "flat_canvas": flat_canvas,
        "procedural_surface": manifest.procedural_surface,
        "region_model": manifest.region_model,
        "region_count": manifest.regions.len(),
        "page_records": page_records,
        "height_pages_on_disk": disk.height_pages,
        "layer_pages_on_disk": disk.layer_pages,
        "total_page_bytes": disk.total_bytes,
        "layers": layers_json,
        "regions": regions_json,
        "source": requested_source,
        "requested_source": requested_source,
        "lod": lod,
        "include_layers": include_layers,
        "region": region_uuid.map(|uuid| uuid.to_string()),
        "bounds": [
            bounds.min_x,
            bounds.min_z,
            bounds.max_x,
            bounds.max_z
        ],
        "sampled_bounds": [
            bounds.min_x,
            bounds.min_z,
            bounds.max_x,
            bounds.max_z
        ],
        "bounds_source": bounds_origin,
        "bounds_note": bounds_note.clone(),
        "sampled": sampled,
        "grid": resolution,
        "width": width,
        "height": height,
        "covered": covered,
        "missing": missing,
        "coverage_ratio": coverage_ratio,
        "min_height_m": height_min_value,
        "max_height_m": height_max_value,
        "mean_height_m": mean_height_value,
        "stddev_height_m": stddev_height_value,
        "min_slope_deg": slope_min_value,
        "mean_slope_deg": slope_mean_value,
        "max_slope_deg": slope_max_value,
        "flat_ratio": flat_ratio,
        "source_counts": source_counts_json,
        "layer_histogram": layer_histogram_json,
    });
    let mut data = payload.clone();
    data["ok"] = json!(true);
    data["stats"] = payload;
    data["scene_changed"] = json!(false);

    let height_summary = if covered > 0 && min_height.is_finite() && max_height.is_finite() {
        format!(
            "height {:.2}..{:.2} m (mean {:.2} m, stddev {:.2} m)",
            min_height, max_height, mean_height, stddev_height
        )
    } else {
        "no covered surface samples".to_string()
    };
    let mut lines = vec![
        format!(
            "Terrain '{}' [{}] with {} region(s): coverage {:.1}% ({}/{}), {}.",
            world.reference.as_str(),
            manifest.extent.as_str(),
            manifest.regions.len(),
            coverage_ratio * 100.0,
            covered,
            total,
            height_summary
        ),
        format!(
            "Pages on disk: {} height, {} layer ({} bytes); flat_canvas={}, procedural_surface={}, region_model={}.",
            disk.height_pages,
            disk.layer_pages,
            disk.total_bytes,
            flat_canvas,
            manifest.procedural_surface,
            manifest.region_model
        ),
    ];
    if let Some(note) = bounds_note {
        lines.push(note);
    }
    Ok(CommandOutput::info(command.name.clone(), lines, data))
}
