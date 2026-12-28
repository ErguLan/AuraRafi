use super::*;
use raf_assets::terrain::{LocalTerrainSample, TerrainSampleSource, TerrainSampler};

fn terrain_sites_source_label(source: TerrainSampleSource) -> &'static str {
    match source {
        TerrainSampleSource::Auto => "auto",
        TerrainSampleSource::Disk => "disk",
        TerrainSampleSource::Generated => "generated",
        TerrainSampleSource::Flat => "flat",
    }
}

fn terrain_sites_has_bounds_args(command: &ParsedCommand) -> bool {
    ["bounds", "min_x", "min_z", "max_x", "max_z"]
        .iter()
        .any(|name| command.structured_arg(name).is_some() || command.arg(name).is_some())
}

fn terrain_sites_bounds(
    command: &ParsedCommand,
    manifest: &TerrainManifest,
    region: Option<&TerrainRegionRecord>,
) -> Result<(TerrainRegionBounds, &'static str, Option<String>), String> {
    if terrain_sites_has_bounds_args(command) {
        let bounds = parse_bounds(command)?;
        bounds.validate("Terrain site bounds")?;
        return Ok((bounds, "explicit", None));
    }
    if let Some(region) = region {
        region.bounds.validate("Terrain site region bounds")?;
        return Ok((region.bounds, "region", None));
    }
    let bounds = TerrainRegionBounds::new(0.0, 0.0, manifest.size_m, manifest.size_m);
    bounds.validate("Terrain site bounds")?;
    if manifest.is_endless() {
        Ok((
            bounds,
            "endless_home",
            Some(
                "Endless world has no outer bounds; searched the nominal home 0..size_m. Pass bounds or region to search another area."
                    .to_string(),
            ),
        ))
    } else {
        Ok((bounds, "world", None))
    }
}

fn terrain_sites_grid_values(min: f32, max: f32, step: f32) -> Result<Vec<f32>, String> {
    if !min.is_finite() || !max.is_finite() || !step.is_finite() || step <= 0.0 {
        return Err("Site grid_step must be finite and positive.".to_string());
    }
    let span = max - min;
    if span < 0.0 {
        return Err("Site bounds must be ordered.".to_string());
    }
    let steps = (span / step + 1.0e-4).floor();
    if !steps.is_finite() || steps < 0.0 || steps > 1_000_000.0 {
        return Err("Site grid_step yields too many candidate positions; increase grid_step.".to_string());
    }
    let last = steps as u64;
    let mut values = Vec::with_capacity(last as usize + 1);
    for index in 0..=last {
        let mut value = min + step * index as f32;
        if value > max {
            value = max;
        }
        if (max - value).abs() <= 1.0e-4 * step.max(1.0) {
            value = max;
        }
        values.push(value);
    }
    if values.is_empty() {
        values.push(min);
    }
    Ok(values)
}

fn terrain_sites_sample(
    sampler: &mut TerrainSampler,
    x: f32,
    z: f32,
    lod: u8,
    source: TerrainSampleSource,
    region: Option<Uuid>,
) -> Result<Option<LocalTerrainSample>, String> {
    let Some(sample) = sampler.sample(x, z, lod, source)? else {
        return Ok(None);
    };
    if region.is_some_and(|region| sample.region != Some(region)) {
        return Ok(None);
    }
    Ok(Some(sample))
}

#[derive(Debug, Clone)]
struct TerrainSiteCandidate {
    x: f32,
    z: f32,
    height_m: f32,
    slope_degrees: f32,
    score: f32,
    flatness_m: f32,
    region: Option<Uuid>,
    layer_index: Option<usize>,
    source: &'static str,
    normal: [f32; 3],
}

pub(super) fn run_sites(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: Option<&SceneGraph>,
) -> Result<CommandOutput, String> {
    let world = load_world(command, project_root, scene, false)?;
    let source_raw = string_arg(command, &["source"]).unwrap_or_else(|| "auto".to_string());
    let source = TerrainSampleSource::parse(&source_raw)?;
    let requested_source = terrain_sites_source_label(source);
    let lod = lod_arg(command)?.unwrap_or(0);
    validate_lod(&world.manifest, lod)?;
    let region_record = match region_reference(command) {
        Some(reference) => Some(find_region_record(&world.manifest, reference)?),
        None => None,
    };
    let region_uuid = region_record.map(|record| record.uuid);
    let (bounds, bounds_origin, bounds_note) =
        terrain_sites_bounds(command, &world.manifest, region_record)?;

    let count = usize_arg(command, &["count"])?.unwrap_or(5);
    if !(1..=256).contains(&count) {
        return Err(format!("Site count must be within 1..=256; received {count}."));
    }
    let grid_step = f32_arg(command, &["grid_step", "step", "grid_step_m"])?
        .unwrap_or_else(|| (world.manifest.chunk_size_m / 4.0).max(4.0));
    if !grid_step.is_finite() || grid_step <= 0.0 {
        return Err("Site grid_step must be finite and positive.".to_string());
    }
    let min_slope_deg = f32_arg(command, &["min_slope_deg", "min_slope"])?.unwrap_or(0.0);
    let max_slope_deg = f32_arg(command, &["max_slope_deg", "max_slope"])?.unwrap_or(12.0);
    if !min_slope_deg.is_finite() || !max_slope_deg.is_finite() {
        return Err("Site slope limits must be finite.".to_string());
    }
    if min_slope_deg < 0.0 || max_slope_deg < min_slope_deg || max_slope_deg > 90.0 {
        return Err(
            "Site slope limits must satisfy 0 <= min_slope_deg <= max_slope_deg <= 90."
                .to_string(),
        );
    }
    let min_height_m = f32_arg(command, &["min_height_m", "min_height"])?;
    let max_height_m = f32_arg(command, &["max_height_m", "max_height"])?;
    if min_height_m.is_some_and(|value| !value.is_finite())
        || max_height_m.is_some_and(|value| !value.is_finite())
    {
        return Err("Site height limits must be finite.".to_string());
    }
    if let (Some(minimum), Some(maximum)) = (min_height_m, max_height_m) {
        if minimum > maximum {
            return Err("min_height_m must not exceed max_height_m.".to_string());
        }
    }
    let target_height_m = f32_arg(command, &["target_height_m", "target_height"])?;
    if target_height_m.is_some_and(|value| !value.is_finite()) {
        return Err("target_height_m must be finite.".to_string());
    }
    let prefer_layer = usize_arg(command, &["prefer_layer", "prefer_layer_index"])?;
    let spacing_m = f32_arg(command, &["spacing_m", "spacing"])?.unwrap_or(0.0);
    if !spacing_m.is_finite() || spacing_m < 0.0 {
        return Err("Site spacing_m must be finite and non-negative.".to_string());
    }

    let grid_x = terrain_sites_grid_values(bounds.min_x, bounds.max_x, grid_step)?;
    let grid_z = terrain_sites_grid_values(bounds.min_z, bounds.max_z, grid_step)?;
    let total_candidates = grid_x
        .len()
        .checked_mul(grid_z.len())
        .ok_or_else(|| "Site candidate grid is too large.".to_string())?;
    if total_candidates > 4_000_000 {
        return Err(format!(
            "Site candidate grid has {total_candidates} points; increase grid_step or narrow bounds."
        ));
    }

    let mut sampler = TerrainSampler::new(world.manifest.clone(), &world.manifest_path);
    let neighbor_offset = grid_step * 0.25;
    let flatness_scale = neighbor_offset + 1.0;
    let mut candidates = Vec::new();
    for z in &grid_z {
        for x in &grid_x {
            let Some(sample) =
                terrain_sites_sample(&mut sampler, *x, *z, lod, source, region_uuid)?
            else {
                continue;
            };
            if !sample.height_m.is_finite() || !sample.slope_degrees.is_finite() {
                continue;
            }
            if sample.slope_degrees < min_slope_deg || sample.slope_degrees > max_slope_deg {
                continue;
            }
            if min_height_m.is_some_and(|minimum| sample.height_m < minimum) {
                continue;
            }
            if max_height_m.is_some_and(|maximum| sample.height_m > maximum) {
                continue;
            }
            let mut flatness_m = 0.0f32;
            let neighbors = [
                [*x + neighbor_offset, *z],
                [*x - neighbor_offset, *z],
                [*x, *z + neighbor_offset],
                [*x, *z - neighbor_offset],
            ];
            for [neighbor_x, neighbor_z] in neighbors {
                if let Some(neighbor) = terrain_sites_sample(
                    &mut sampler,
                    neighbor_x,
                    neighbor_z,
                    lod,
                    source,
                    region_uuid,
                )? {
                    if neighbor.height_m.is_finite() {
                        flatness_m = flatness_m.max((neighbor.height_m - sample.height_m).abs());
                    }
                }
            }
            let slope_ratio = if max_slope_deg > 0.0 {
                (sample.slope_degrees / max_slope_deg).clamp(0.0, 1.0)
            } else if sample.slope_degrees <= 1.0e-4 {
                0.0
            } else {
                1.0
            };
            let slope_score = 1.0 - slope_ratio;
            let flatness_score = 1.0 - (flatness_m / flatness_scale).clamp(0.0, 1.0);
            let height_score = match target_height_m {
                Some(target) => 1.0 / (1.0 + (sample.height_m - target).abs()),
                None => 0.5,
            };
            let layer_score = match prefer_layer {
                Some(layer) if sample.layer_index == Some(layer) => 1.0,
                Some(_) => 0.0,
                None => 0.5,
            };
            let raw_score = slope_score * 0.5
                + flatness_score * 0.2
                + height_score * 0.2
                + layer_score * 0.1;
            let score = (raw_score * 10_000.0).round() / 10_000.0;
            candidates.push(TerrainSiteCandidate {
                x: *x,
                z: *z,
                height_m: sample.height_m,
                slope_degrees: sample.slope_degrees,
                score,
                flatness_m,
                region: sample.region,
                layer_index: sample.layer_index,
                source: sample.source,
                normal: sample.normal,
            });
        }
    }
    let evaluated = candidates.len();
    candidates.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.z.total_cmp(&right.z))
            .then_with(|| left.x.total_cmp(&right.x))
    });
    let mut selected: Vec<TerrainSiteCandidate> = Vec::new();
    for candidate in candidates {
        if selected.len() >= count {
            break;
        }
        if spacing_m > 0.0 {
            let spacing_sq = spacing_m * spacing_m;
            let too_close = selected.iter().any(|chosen| {
                let dx = candidate.x - chosen.x;
                let dz = candidate.z - chosen.z;
                dx * dx + dz * dz < spacing_sq - 1.0e-6
            });
            if too_close {
                continue;
            }
        }
        selected.push(candidate);
    }
    let sites_json: Vec<Value> = selected
        .iter()
        .map(|site| {
            json!({
                "x": site.x,
                "z": site.z,
                "height_m": site.height_m,
                "slope_degrees": site.slope_degrees,
                "score": site.score,
                "flatness_m": site.flatness_m,
                "region": site.region.map(|uuid| uuid.to_string()),
                "layer_index": site.layer_index,
                "source": site.source,
                "normal": site.normal,
            })
        })
        .collect();
    let filters = json!({
        "min_slope_deg": min_slope_deg,
        "max_slope_deg": max_slope_deg,
        "min_height_m": min_height_m,
        "max_height_m": max_height_m,
        "target_height_m": target_height_m,
        "prefer_layer": prefer_layer,
        "spacing_m": spacing_m,
    });
    let data = json!({
        "ok": true,
        "path": world.reference.as_str(),
        "count": count,
        "returned": selected.len(),
        "total_candidates": total_candidates,
        "evaluated": evaluated,
        "grid_step_m": grid_step,
        "filters": filters,
        "sites": sites_json,
        "bounds": [
            bounds.min_x,
            bounds.min_z,
            bounds.max_x,
            bounds.max_z
        ],
        "bounds_source": bounds_origin,
        "bounds_note": bounds_note,
        "region": region_uuid.map(|uuid| uuid.to_string()),
        "source": requested_source,
        "requested_source": requested_source,
        "lod": lod,
        "scene_changed": false,
    });
    let lines = vec![format!(
        "Scored {} terrain site(s) in '{}': returned {} of {} requested from {} eligible candidate(s) ({} grid points, step {:.2} m).",
        evaluated,
        world.reference.as_str(),
        selected.len(),
        count,
        evaluated,
        total_candidates,
        grid_step
    )];
    Ok(CommandOutput::info(command.name.clone(), lines, data))
}
