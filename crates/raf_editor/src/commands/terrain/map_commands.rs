use super::*;
use glam::Vec3;
use raf_assets::terrain::{
    render_terrain_map, TerrainMapOptions, TerrainMapOverlay, TerrainMapRoad, TerrainSampleSource,
    TerrainSampler,
};
use raf_core::terrain::RoadSpline;

fn terrain_map_source_label(source: TerrainSampleSource) -> &'static str {
    match source {
        TerrainSampleSource::Auto => "auto",
        TerrainSampleSource::Disk => "disk",
        TerrainSampleSource::Generated => "generated",
        TerrainSampleSource::Flat => "flat",
    }
}

fn terrain_map_has_bounds_args(command: &ParsedCommand) -> bool {
    ["bounds", "min_x", "min_z", "max_x", "max_z"]
        .iter()
        .any(|name| command.structured_arg(name).is_some() || command.arg(name).is_some())
}

fn terrain_map_validate_output(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Terrain map output path must not be empty.".to_string());
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') || trimmed.starts_with('~') {
        return Err(format!(
            "Terrain map output '{raw}' must be project-relative, not absolute."
        ));
    }
    if trimmed.contains('\\') {
        return Err(format!(
            "Terrain map output '{raw}' must use forward slashes."
        ));
    }
    if trimmed.contains(':') {
        return Err(format!(
            "Terrain map output '{raw}' must not contain ':' or a drive prefix."
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(format!(
            "Terrain map output '{raw}' contains control characters."
        ));
    }
    let segments: Vec<&str> = trimmed.split('/').collect();
    if segments
        .iter()
        .any(|segment| segment.is_empty() || *segment == "." || *segment == "..")
    {
        return Err(format!(
            "Terrain map output '{raw}' contains empty or traversal components."
        ));
    }
    Ok(segments.join("/"))
}

fn terrain_map_default_output(reference: &str) -> String {
    let file_name = reference.rsplit('/').next().unwrap_or(reference);
    let stem = file_name
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or(file_name);
    let safe: String = stem
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' || character == '-' {
                character
            } else {
                '_'
            }
        })
        .collect();
    let safe = if safe.is_empty() {
        "terrain".to_string()
    } else {
        safe
    };
    format!(".aura_rafi/terrain/maps/{safe}.png")
}

fn terrain_map_region_color(index: usize) -> [u8; 4] {
    const PALETTE: [[u8; 4]; 8] = [
        [232, 176, 80, 210],
        [94, 176, 224, 210],
        [224, 112, 128, 210],
        [126, 204, 132, 210],
        [192, 148, 228, 210],
        [236, 204, 112, 210],
        [112, 208, 196, 210],
        [220, 140, 100, 210],
    ];
    PALETTE[index % PALETTE.len()]
}

fn terrain_map_asset_matches(raw: &str, reference: &str) -> bool {
    let normalized = asset_paths::normalize_reference(raw)
        .unwrap_or_else(|_| raw.trim().replace('\\', "/"));
    normalized == reference
}

fn terrain_map_terrain_ancestor(scene: &SceneGraph, start: SceneNodeId) -> Option<SceneNodeId> {
    let mut current = Some(start);
    let limit = scene.len().saturating_add(1);
    let mut visited = 0usize;
    while let Some(id) = current {
        if visited > limit {
            return None;
        }
        visited += 1;
        let node = scene.get(id)?;
        if node.terrain.is_some() {
            return Some(id);
        }
        current = node.parent;
    }
    None
}

fn terrain_map_scene_roads(scene: &SceneGraph, world: &TerrainWorld) -> Vec<TerrainMapRoad> {
    let mut roads = Vec::new();
    for (id, node) in scene.iter() {
        let Some(component) = node.road.as_ref() else {
            continue;
        };
        if !component.enabled || component.spline.points.len() < 2 {
            continue;
        }
        let Some(terrain_id) = terrain_map_terrain_ancestor(scene, id) else {
            continue;
        };
        let Some(terrain_node) = scene.get(terrain_id) else {
            continue;
        };
        let Some(terrain_component) = terrain_node.terrain.as_ref() else {
            continue;
        };
        if !terrain_map_asset_matches(
            terrain_component.asset.as_str(),
            world.reference.as_str(),
        ) {
            continue;
        }
        let terrain_matrix = scene.world_matrix(terrain_id);
        let road_matrix = scene.world_matrix(id);
        if !terrain_matrix.is_finite() || !road_matrix.is_finite() {
            continue;
        }
        let relative = terrain_matrix.inverse() * road_matrix;
        if !relative.is_finite() {
            continue;
        }
        let control_points: Vec<[f32; 2]> = component
            .spline
            .points
            .iter()
            .map(|point| {
                let world_point = relative.transform_point3(Vec3::new(point[0], 0.0, point[1]));
                [world_point.x, world_point.z]
            })
            .collect();
        if control_points
            .iter()
            .any(|point| !point[0].is_finite() || !point[1].is_finite())
        {
            continue;
        }
        let spline = RoadSpline {
            points: control_points.clone(),
            ..component.spline.clone()
        };
        let mut sampled = control_points;
        if let Ok(path) = spline.bake() {
            let table_samples = path.table().samples();
            if table_samples.len() >= 2 {
                let max_points = 2048usize;
                if table_samples.len() <= max_points {
                    sampled = table_samples
                        .iter()
                        .map(|sample| sample.position)
                        .collect();
                } else {
                    let last_index = table_samples.len() - 1;
                    let mut downsampled = Vec::with_capacity(max_points);
                    for step in 0..max_points {
                        let index = if step + 1 == max_points {
                            last_index
                        } else {
                            step * last_index / (max_points - 1)
                        };
                        downsampled.push(table_samples[index].position);
                    }
                    sampled = downsampled;
                }
            }
        }
        if sampled.len() < 2
            || sampled
                .iter()
                .any(|point| !point[0].is_finite() || !point[1].is_finite())
        {
            continue;
        }
        roads.push(TerrainMapRoad {
            points: sampled,
            width_m: component.spline.width_m,
            color: [node.color.r, node.color.g, node.color.b, 255],
        });
    }
    roads
}

pub(super) fn run_map(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: Option<&SceneGraph>,
) -> Result<CommandOutput, String> {
    let root = open_project(project_root)?;
    let world = load_world(command, project_root, scene, false)?;
    let source_raw = string_arg(command, &["source"]).unwrap_or_else(|| "auto".to_string());
    let source = TerrainSampleSource::parse(&source_raw)?;
    let source_name = terrain_map_source_label(source);
    let lod = lod_arg(command)?.unwrap_or(0);
    validate_lod(&world.manifest, lod)?;
    let base_size = usize_arg(command, &["size", "resolution", "pixels"])?.unwrap_or(512);
    let width_arg = usize_arg(command, &["width"])?.unwrap_or(base_size);
    let height_arg = usize_arg(command, &["height"])?.unwrap_or(base_size);
    if !(16..=4096).contains(&width_arg) {
        return Err(format!(
            "Terrain map width must be within 16..=4096 pixels; received {width_arg}."
        ));
    }
    if !(16..=4096).contains(&height_arg) {
        return Err(format!(
            "Terrain map height must be within 16..=4096 pixels; received {height_arg}."
        ));
    }

    let region_record = match region_reference(command) {
        Some(reference) => Some(find_region_record(&world.manifest, reference)?),
        None => None,
    };
    let bounds = if terrain_map_has_bounds_args(command) {
        let bounds = parse_bounds(command)?;
        bounds.validate("Terrain map bounds")?;
        bounds
    } else if let Some(region) = region_record {
        region.bounds.validate("Terrain map region bounds")?;
        region.bounds
    } else if world.manifest.is_endless() {
        return Err(
            "Endless terrain maps require explicit bounds or region=...; nominal home bounds are not assumed."
                .to_string(),
        );
    } else {
        let bounds = TerrainRegionBounds::new(0.0, 0.0, world.manifest.size_m, world.manifest.size_m);
        bounds.validate("Terrain map bounds")?;
        bounds
    };

    let include_hillshade = bool_arg(command, &["include_hillshade", "hillshade"])?.unwrap_or(true);
    let include_layers = bool_arg(command, &["include_layers", "layers"])?.unwrap_or(true);
    let include_regions = bool_arg(command, &["include_regions", "regions"])?.unwrap_or(true);
    let include_roads = bool_arg(command, &["include_roads", "roads"])?.unwrap_or(true);
    let include_contours = bool_arg(command, &["include_contours", "contours"])?.unwrap_or(true);
    let include_grid = bool_arg(command, &["include_grid", "grid"])?.unwrap_or(false);
    let contour_interval_m =
        f32_arg(command, &["contour_interval_m", "contour_interval", "contour_step"])?
            .unwrap_or(10.0);
    if !contour_interval_m.is_finite() || contour_interval_m <= 0.0 {
        return Err("contour_interval_m must be finite and positive.".to_string());
    }
    let save = bool_arg(command, &["save"])?.unwrap_or(true);
    let output_arg = string_arg(command, &["output", "out", "file"])?;
    let requested_output = output_arg
        .as_deref()
        .map(terrain_map_validate_output)
        .transpose()?;

    let mut overlays = Vec::new();
    if include_regions {
        for (index, region) in world.manifest.regions.iter().enumerate() {
            if !region.visible {
                continue;
            }
            overlays.push(TerrainMapOverlay {
                bounds: region.bounds,
                color: terrain_map_region_color(index),
            });
        }
    }
    let regions_included = overlays.len();
    let roads = if include_roads {
        scene
            .map(|scene| terrain_map_scene_roads(scene, &world))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let roads_included = roads.len();
    let layers_included = if include_layers {
        world
            .manifest
            .layers
            .len()
            .max(
                world
                    .manifest
                    .regions
                    .iter()
                    .map(|region| region.layers.len())
                    .max()
                    .unwrap_or(0),
            )
    } else {
        0
    };

    let options = TerrainMapOptions {
        width: width_arg as u32,
        height: height_arg as u32,
        bounds,
        lod,
        source,
        hillshade: include_hillshade,
        layers: include_layers,
        contours: include_contours,
        contour_interval_m,
        region_outlines: include_regions,
        roads: include_roads,
        grid: include_grid,
    };
    let mut sampler = TerrainSampler::new(world.manifest.clone(), &world.manifest_path);
    let image = render_terrain_map(&mut sampler, &options, &overlays, &roads)?;

    let relative = requested_output.unwrap_or_else(|| terrain_map_default_output(&world.reference));
    let saved_output = if save {
        let mut path = root.to_path_buf();
        for segment in relative.split('/') {
            path.push(segment);
        }
        raf_core::project_store::write_atomic(&path, &image.encoded_png)
            .map_err(|error| format!("Cannot write terrain map '{relative}': {error}"))?;
        Some(relative)
    } else {
        None
    };
    let min_height = json!(image.min_height_m);
    let max_height = json!(image.max_height_m);
    let data = json!({
        "ok": true,
        "path": world.reference.as_str(),
        "output": saved_output.clone(),
        "saved": save,
        "width": image.width,
        "height": image.height,
        "bounds": [
            bounds.min_x,
            bounds.min_z,
            bounds.max_x,
            bounds.max_z
        ],
        "source": source_name,
        "requested_source": source_name,
        "lod": lod,
        "covered": image.covered,
        "missing": image.missing,
        "min_height_m": min_height,
        "max_height_m": max_height,
        "png_bytes": image.encoded_png.len(),
        "hash": format!("{:016x}", image.hash),
        "regions": regions_included,
        "roads": roads_included,
        "layers": layers_included,
        "hillshade": include_hillshade,
        "contours": include_contours,
        "grid": include_grid,
        "scene_changed": false,
    });
    let target = match &saved_output {
        Some(output) => format!(" -> {output}"),
        None => " (not saved)".to_string(),
    };
    let lines = vec![format!(
        "Rendered terrain map {}x{} ({} bytes, {} hash){}: {} covered, {} missing, {} road(s), {} region outline(s).",
        image.width,
        image.height,
        image.encoded_png.len(),
        format!("{:016x}", image.hash),
        target,
        image.covered,
        image.missing,
        roads_included,
        regions_included
    )];
    Ok(CommandOutput::info(command.name.clone(), lines, data))
}
