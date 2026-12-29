use super::*;

pub(super) fn run_region_grid(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let before_scene = scene.as_deref().cloned();
    let rows = usize_arg(command, &["rows"])?.unwrap_or(2);
    let columns = usize_arg(command, &["columns", "cols"])?.unwrap_or(2);
    if rows == 0 || rows > 64 {
        return Err("Region grid rows must be within 1..=64.".to_string());
    }
    if columns == 0 || columns > 64 {
        return Err("Region grid columns must be within 1..=64.".to_string());
    }
    let bounds_arg = optional_bounds(command)?;
    let source_uuid = if let Some(reference) = region_reference(command) {
        Some(find_region_record(&world.manifest, reference)?.uuid)
    } else {
        None
    };
    let source_record = source_uuid.and_then(|uuid| world.manifest.region(uuid).cloned().map(|region| (uuid, region)));
    let default_snapshot = world.manifest.default_region().cloned();
    let source_bounds = bounds_arg
        .or_else(|| source_record.as_ref().map(|(_, region)| region.bounds))
        .unwrap_or_else(|| {
            TerrainRegionBounds::new(0.0, 0.0, world.manifest.size_m, world.manifest.size_m)
        });
    validate_bounds_for_manifest(&world.manifest, &source_bounds, "Region grid")?;
    let replace_default = bool_arg(command, &["replace_default"])?.unwrap_or(true);
    let replace = bool_arg(command, &["replace"])?.unwrap_or(false);
    let mut removed_regions: Vec<TerrainRegionRecord> = Vec::new();
    if let Some((uuid, region)) = source_record.as_ref() {
        if !region.pages.is_empty() {
            return Err(format!(
                "Region '{}' owns {} page(s); clear pages before gridding it.",
                region.name,
                region.pages.len()
            ));
        }
        world.manifest.regions.retain(|entry| entry.uuid != *uuid);
        removed_regions.push(region.clone());
    } else if world.manifest.regions.len() == 1
        && replace_default
        && world
            .manifest
            .regions
            .first()
            .is_some_and(|region| region.is_default && region.pages.is_empty())
    {
        removed_regions.push(world.manifest.regions.remove(0));
    } else if replace {
        if world
            .manifest
            .regions
            .iter()
            .any(|region| !region.pages.is_empty())
        {
            return Err(
                "Region grid replacement requires every region to be page-free; clear pages first."
                    .to_string(),
            );
        }
        removed_regions.extend(world.manifest.regions.drain(..));
    } else if !world.manifest.regions.is_empty() {
        if world
            .manifest
            .regions
            .iter()
            .any(|region| !region.pages.is_empty())
        {
            return Err(
                "Region grid requires a page-free region or world; clear the region pages first."
                    .to_string(),
            );
        }
        return Err(format!(
            "Terrain '{}' already has {} region(s); pass region=<ref>, replace=true or replace_default=true to choose the grid source.",
            world.reference,
            world.manifest.regions.len()
        ));
    }
    let reference_region = source_record
        .as_ref()
        .map(|(_, region)| region.clone())
        .or_else(|| default_snapshot.clone())
        .or_else(|| world.manifest.default_region().cloned());
    let generator_override = parse_generator(command)?;
    let climate_override = parse_climate(command)?;
    let layers_override: Option<Vec<TerrainLayerPreset>> = match json_value_arg(command, &["layers"])? {
        Some(value) if !value.is_null() => Some(
            serde_json::from_value(value)
                .map_err(|error| format!("Invalid region layers array: {error}"))?,
        ),
        _ => None,
    };
    let base_generator = generator_override
        .or_else(|| reference_region.as_ref().and_then(|region| region.generator.clone()));
    let base_climate = climate_override
        .or_else(|| reference_region.as_ref().and_then(|region| region.climate.clone()));
    let base_layers = if let Some(layers) = layers_override {
        layers
    } else if let Some(region) = &reference_region {
        if region.layers.is_empty() {
            layout_layers_for_region(&world.manifest)
        } else {
            region.layers.clone()
        }
    } else {
        layout_layers_for_region(&world.manifest)
    };
    let seed_base = u64_arg(command, &["seed_base", "seed"])?;
    let source_seed = reference_region.as_ref().map(|region| region.seed).unwrap_or(0);
    let prefix = string_arg(command, &["prefix", "name_prefix"])
        .unwrap_or_else(|| "Sector".to_string());
    let x_edges: Vec<f32> = (0..=columns)
        .map(|column| {
            if column == columns {
                source_bounds.max_x
            } else {
                source_bounds.min_x
                    + (source_bounds.max_x - source_bounds.min_x) * (column as f32)
                        / (columns as f32)
            }
        })
        .collect();
    let z_edges: Vec<f32> = (0..=rows)
        .map(|row| {
            if row == rows {
                source_bounds.max_z
            } else {
                source_bounds.min_z
                    + (source_bounds.max_z - source_bounds.min_z) * (row as f32) / (rows as f32)
            }
        })
        .collect();
    let maximum_regions = world.manifest.regions.len().saturating_add(rows.saturating_mul(columns));
    if maximum_regions > TERRAIN_MAX_REGIONS {
        return Err(format!(
            "Region grid would exceed the {TERRAIN_MAX_REGIONS}-region limit."
        ));
    }
    let next_ordinal = world
        .manifest
        .regions
        .iter()
        .map(|region| region.ordinal)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let mut new_regions = Vec::new();
    for row in 0..rows {
        for column in 0..columns {
            let bounds = TerrainRegionBounds::new(
                x_edges[column],
                z_edges[row],
                x_edges[column + 1],
                z_edges[row + 1],
            );
            if !bounds.is_finite()
                || bounds.width() <= TERRAIN_REGION_BOUNDS_EPSILON
                || bounds.height() <= TERRAIN_REGION_BOUNDS_EPSILON
            {
                continue;
            }
            let name = format!("{prefix} {}-{}", row + 1, column + 1);
            if world
                .manifest
                .regions
                .iter()
                .chain(new_regions.iter())
                .any(|region| region.name == name)
            {
                return Err(format!(
                    "Region name '{name}' already exists; choose another prefix."
                ));
            }
            let ordinal = next_ordinal.saturating_add(new_regions.len() as u32);
            let mut region = TerrainRegionRecord::new(name, bounds, ordinal);
            let mut uuid = world.manifest.deterministic_region_uuid(ordinal);
            if world
                .manifest
                .regions
                .iter()
                .chain(new_regions.iter())
                .any(|existing| existing.uuid == uuid)
            {
                uuid = Uuid::new_v4();
            }
            region.uuid = uuid;
            let cell_index = row * columns + column;
            region.seed = seed_base
                .map(|base| base.saturating_add(cell_index as u64))
                .unwrap_or(source_seed);
            region.generator = base_generator;
            region.climate = base_climate;
            region.layers = base_layers.clone();
            region.shape = TerrainRegionShape::Rect;
            region.is_default = false;
            region.visible = true;
            region.locked = false;
            region.validate_with_extent(
                world.manifest.size_m,
                world.manifest.extent,
                &format!("Region grid cell '{}'", region.name),
            )?;
            for existing in &world.manifest.regions {
                if existing
                    .bounds
                    .overlaps_area(&bounds, TERRAIN_REGION_BOUNDS_EPSILON)
                {
                    return Err(format!(
                        "Region grid cell '{}' overlaps untouched region '{}'.",
                        region.name, existing.name
                    ));
                }
            }
            new_regions.push(region);
        }
    }
    if new_regions.is_empty() {
        return Err("Region grid produced no valid cells inside the bounds.".to_string());
    }
    world.manifest.regions.extend(new_regions.iter().cloned());
    world.manifest.region_model = true;
    if world.manifest.is_endless() {
        world.manifest.procedural_surface = true;
    }
    world
        .manifest
        .validate()
        .map_err(|error| format!("Invalid region grid layout: {error}"))?;
    let bounds_json = json!([
        source_bounds.min_x,
        source_bounds.min_z,
        source_bounds.max_x,
        source_bounds.max_z
    ]);
    if dry_run {
        let data = json!({
            "ok": true,
            "dry_run": true,
            "path": world.reference,
            "rows": rows,
            "columns": columns,
            "prefix": prefix,
            "bounds": bounds_json,
            "bounds_source": if bounds_arg.is_some() { "explicit" } else if source_record.is_some() { "region" } else { "world" },
            "root_uuid": world.root_uuid.map(|uuid| uuid.to_string()),
            "regions": region_rows(&world.manifest),
            "created_regions": new_regions.iter().map(region_json).collect::<Vec<_>>(),
            "removed_regions": removed_regions.iter().map(region_json).collect::<Vec<_>>(),
            "removed_count": removed_regions.len(),
            "undo_token": Value::Null,
            "scene_changed": false,
        });
        return Ok(CommandOutput::info(
            command.name.clone(),
            vec![format!(
                "Would partition {} into {}x{} = {} region(s) ({} removed).",
                world.reference,
                rows,
                columns,
                new_regions.len(),
                removed_regions.len()
            )],
            data,
        ));
    }
    let after_manifest = world.save()?;
    let mut scene_changed = false;
    if let (Some(scene_graph), Some(root_id)) = (scene.as_deref_mut(), world.root) {
        let root_uuid = world
            .root_uuid
            .or_else(|| scene_graph.get(root_id).map(|node| node.uuid))
            .unwrap_or_else(Uuid::nil);
        let regions = world.manifest.regions.clone();
        sync_region_nodes(scene_graph, root_id, root_uuid, &regions);
        scene_changed = before_scene
            .as_ref()
            .map(|before| before.document_revision() != scene_graph.document_revision())
            .unwrap_or(true);
    }
    let after_scene = scene.as_deref().cloned();
    let token = record_operation_token(
        &world,
        &before_manifest,
        &after_manifest,
        before_scene,
        after_scene,
        Vec::new(),
        "terrain.region.grid",
    );
    let data = json!({
        "ok": true,
        "dry_run": false,
        "path": world.reference,
        "rows": rows,
        "columns": columns,
        "prefix": prefix,
        "bounds": bounds_json,
        "bounds_source": if bounds_arg.is_some() { "explicit" } else if source_record.is_some() { "region" } else { "world" },
        "root_uuid": world.root_uuid.map(|uuid| uuid.to_string()),
        "regions": region_rows(&world.manifest),
        "created_regions": new_regions.iter().map(region_json).collect::<Vec<_>>(),
        "removed_regions": removed_regions.iter().map(region_json).collect::<Vec<_>>(),
        "removed_count": removed_regions.len(),
        "undo_token": token,
        "scene_changed": scene_changed,
    });
    Ok(CommandOutput::changed(
        command.name.clone(),
        vec![format!(
            "Partitioned {} into {} region(s) ({}x{}, {} removed).",
            world.reference,
            new_regions.len(),
            rows,
            columns,
            removed_regions.len()
        )],
        data,
    ))
}
