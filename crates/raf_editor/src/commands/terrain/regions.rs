use super::*;

pub(super) fn run_region_update(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let region_uuid = selected_regions(&world.manifest, command)?
        .into_iter()
        .next()
        .ok_or_else(|| "Select one region to update.".to_string())?;
    let before_manifest = manifest_string(&world.manifest)?;
    let before_scene = scene.as_deref().cloned();
    let mut changed = false;
    if let Some(value) = json_value_arg(command, &["layers", "layer_stack"])? {
        let layers: Vec<TerrainLayerPreset> = serde_json::from_value(value)
            .map_err(|error| format!("Invalid region layers array: {error}"))?;
        let region = world
            .manifest
            .region_mut(region_uuid)
            .ok_or_else(|| "Region no longer exists.".to_string())?;
        region.layers = layers;
        // Existing layer pages no longer describe the new stack. Height pages
        // stay valid; layer pages are marked for rebake instead of silently
        // rendering stale weights.
        for page in &mut region.pages {
            page.layer_checksum = None;
            page.layer_bytes = 0;
        }
        changed = true;
    }
    if let Some(name) = string_arg(command, &["region_name", "name"]) {
        world
            .manifest
            .region_mut(region_uuid)
            .ok_or_else(|| "Region no longer exists.".to_string())?
            .name = name;
        changed = true;
    }
    if let Some(seed) = u64_arg(command, &["region_seed", "seed"])? {
        world
            .manifest
            .region_mut(region_uuid)
            .ok_or_else(|| "Region no longer exists.".to_string())?
            .seed = seed;
        changed = true;
    }
    if let Some(generator_update) = parse_generator_update(command)? {
        world
            .manifest
            .region_mut(region_uuid)
            .ok_or_else(|| "Region no longer exists.".to_string())?
            .generator = generator_update;
        changed = true;
    }
    if let Some(climate_update) = parse_climate_update(command)? {
        world
            .manifest
            .region_mut(region_uuid)
            .ok_or_else(|| "Region no longer exists.".to_string())?
            .climate = climate_update;
        changed = true;
    }
    if let Some(visible) = bool_arg(command, &["visible"])? {
        world
            .manifest
            .region_mut(region_uuid)
            .ok_or_else(|| "Region no longer exists.".to_string())?
            .visible = visible;
        changed = true;
    }
    if let Some(locked) = bool_arg(command, &["locked"])? {
        world
            .manifest
            .region_mut(region_uuid)
            .ok_or_else(|| "Region no longer exists.".to_string())?
            .locked = locked;
        changed = true;
    }
    if !changed {
        return Err(
            "terrain.region.update needs name, seed, visible, locked, layers, generator or climate."
                .to_string(),
        );
    }
    raf_core::terrain::validate_region_layout_for_extent(
        &world.manifest.regions,
        world.manifest.size_m,
        world.manifest.extent,
    )
    .map_err(|error| format!("Invalid region update: {error}"))?;
    world
        .manifest
        .validate()
        .map_err(|error| format!("Invalid region update: {error}"))?;
    if !dry_run {
        world.save()?;
        if let (Some(scene), Some(root)) = (scene.as_deref_mut(), world.root) {
            if let Some(region) = world.manifest.region(region_uuid).cloned() {
                let root_uuid = world.root_uuid.unwrap_or_else(Uuid::nil);
                ensure_region_node(scene, root, root_uuid, &region);
            }
        }
    }
    let after_manifest = manifest_string(&world.manifest)?;
    let after_scene = scene.as_deref().cloned();
    let token = if dry_run {
        None
    } else {
        record_operation_token(
            &world,
            &before_manifest,
            &after_manifest,
            before_scene,
            after_scene,
            Vec::new(),
            "terrain.region.update",
        )
    };
    let region = world
        .manifest
        .region(region_uuid)
        .map(region_json)
        .unwrap_or(Value::Null);
    let data = json!({
        "ok": true,
        "dry_run": dry_run,
        "path": world.reference,
        "region": region,
        "regions": region_rows(&world.manifest),
        "undo_token": token,
        "scene_changed": !dry_run && world.root.is_some(),
    });
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        vec![format!(
            "{} region {} in '{}'.",
            if dry_run { "Would update" } else { "Updated" },
            region_uuid,
            world.reference
        )],
        data,
        !dry_run,
    ))
}

pub(super) fn run_region_create(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let before_scene = scene.as_deref().cloned();
    let points = parse_points(command)?;
    let mut bounds = if points.is_some() {
        let points = points.as_deref().unwrap_or_default();
        TerrainRegionShape::bounds_for_points(points)
    } else {
        parse_bounds(command)?
    };
    if points.is_none() {
        let snap = f32_arg(command, &["snap", "grid_snap"])?.unwrap_or(0.0);
        if snap > 0.0 {
            bounds = bounds.snapped(snap);
        }
    }
    bounds
        .validate("Region")
        .map_err(|error| format!("Invalid region bounds: {error}"))?;
    validate_bounds_for_manifest(&world.manifest, &bounds, "Region")?;
    let replace_default = bool_arg(command, &["replace_default"])?.unwrap_or(true);
    let default_uuid = world.manifest.default_region_uuid();
    let default_layers = world
        .manifest
        .default_region()
        .map(|region| region.layers.clone())
        .unwrap_or_default();
    let can_replace_default = replace_default
        && world.manifest.regions.len() == 1
        && world
            .manifest
            .default_region()
            .is_some_and(|region| region.is_default && region.pages.is_empty());
    if can_replace_default {
        world.manifest.regions.clear();
    } else {
        for region in &world.manifest.regions {
            if region
                .bounds
                .overlaps_area(&bounds, raf_core::terrain::TERRAIN_REGION_BOUNDS_EPSILON)
            {
                return Err(format!(
                    "Region bounds overlap '{}'. Split, resize or move it first.",
                    region.name
                ));
            }
        }
    }
    if world.manifest.regions.len() >= TERRAIN_MAX_REGIONS {
        return Err(format!(
            "Terrain worlds support at most {TERRAIN_MAX_REGIONS} regions."
        ));
    }
    let ordinal = world
        .manifest
        .regions
        .iter()
        .map(|region| region.ordinal)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let name = string_arg(command, &["region_name", "name"])
        .unwrap_or_else(|| format!("Terrain Region {}", ordinal + 1));
    if world
        .manifest
        .regions
        .iter()
        .any(|region| region.name == name)
    {
        return Err(format!("A terrain region named '{name}' already exists."));
    }
    let mut region = TerrainRegionRecord::new(name.clone(), bounds, ordinal);
    region.uuid = Uuid::new_v4();
    region.seed = u64_arg(command, &["region_seed", "seed"])?.unwrap_or(0);
    region.generator = parse_generator(command)?;
    region.climate = parse_climate(command)?;
    if let Some(points) = points {
        region.shape = if command.arg("lasso").is_some() {
            TerrainRegionShape::Lasso { points }
        } else {
            TerrainRegionShape::Polygon { points }
        };
    }
    let layer_source = if can_replace_default {
        default_layers.clone()
    } else {
        world
            .manifest
            .default_region()
            .map(|region| region.layers.clone())
            .unwrap_or_else(|| default_layers.clone())
    };
    region.layers = if layer_source.is_empty() {
        if !world.manifest.layer_presets.is_empty() {
            world.manifest.layer_presets.clone()
        } else {
            world
                .manifest
                .layers
                .iter()
                .enumerate()
                .map(|(index, layer)| TerrainLayerPreset::from_def(index, layer))
                .collect()
        }
    } else {
        layer_source
    };
    if let Some(value) = json_value_arg(command, &["layers"])? {
        if !value.is_null() {
            region.layers = serde_json::from_value(value)
                .map_err(|error| format!("Invalid region layers array: {error}"))?;
        }
    }
    region.visible = bool_arg(command, &["visible"])?.unwrap_or(true);
    region.locked = bool_arg(command, &["locked"])?.unwrap_or(false);
    world.manifest.regions.push(region.clone());
    raf_core::terrain::validate_region_layout_for_extent(
        &world.manifest.regions,
        world.manifest.size_m,
        world.manifest.extent,
    )
    .map_err(|error| format!("Invalid region layout: {error}"))?;
    world.manifest.procedural_surface = world.manifest.is_endless();
    world.manifest.region_model = true;
    if !dry_run {
        world.save()?;
        if let (Some(scene), Some(root)) = (scene.as_deref_mut(), world.root) {
            if can_replace_default {
                if let Some(default_uuid) = default_uuid {
                    if let Some(node) = scene_region_node(scene, root, default_uuid) {
                        scene.remove_node_forced(node);
                    }
                }
            }
            let root_uuid = world.root_uuid.unwrap_or_else(Uuid::nil);
            ensure_region_node(scene, root, root_uuid, &region);
        }
    }
    let after_manifest = manifest_string(&world.manifest)?;
    let after_scene = scene.as_deref().cloned();
    let token = if dry_run {
        None
    } else {
        record_operation_token(
            &world,
            &before_manifest,
            &after_manifest,
            before_scene,
            after_scene,
            Vec::new(),
            "terrain.region.create",
        )
    };
    let data = json!({
        "ok": true,
        "dry_run": dry_run,
        "path": world.reference,
        "root_uuid": world.root_uuid.map(|uuid| uuid.to_string()),
        "replaced_default": can_replace_default,
        "region": region_json(&region),
        "regions": region_rows(&world.manifest),
        "undo_token": token,
        "scene_changed": !dry_run && world.root.is_some(),
    });
    let lines = vec![
        format!(
            "{} region '{}' ({}x{} m) in '{}'",
            if dry_run { "Would create" } else { "Created" },
            region.name,
            region.bounds.width(),
            region.bounds.height(),
            world.reference
        ),
        format!(
            "{} page(s); {} additional page(s) are created only by sculpt/paint/bake.",
            region.pages.len(),
            if region.is_empty() {
                "No"
            } else {
                "Additional"
            }
        ),
    ];
    if dry_run {
        Ok(CommandOutput::info(command.name.clone(), lines, data))
    } else {
        Ok(CommandOutput::changed(command.name.clone(), lines, data))
    }
}

/// Split one region with a rectangle or a polygon/lasso selection.
///
/// Rectangle form (`axis=x|z`, `at` or `x`/`z`): the original region keeps the
/// low side and the created region owns the high side.
///
/// Polygon/lasso form: `points=[[x,z],...]` (also `polygon` or `lasso`) holds at
/// least 3 vertices in **terrain-local meters** — the same 0..=`size_m` space
/// used by region bounds, brushes, raycasts and page origins, not world/window
/// coordinates. `lasso=true` or `mode=lasso` stores the shape as
/// [`TerrainRegionShape::Lasso`]; otherwise it is stored as a Polygon. Every
/// vertex must stay inside the source region bounds. The selection is reduced
/// to its bounding slab on the longer axis, falling back to the other axis when
/// the selection starts exactly on the region's low edge. The created region
/// owns the high slab (`[selection.min_x, region.max_x]` for an X split) and
/// keeps the polygon for point selection and brushes. Page bytes are shared,
/// never duplicated.
pub(super) fn run_region_split(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let before_scene = scene.as_deref().cloned();
    let region_uuid = selected_regions(&world.manifest, command)?
        .into_iter()
        .next()
        .ok_or_else(|| "Select one region to split.".to_string())?;
    let created_name = string_arg(command, &["new_name", "region_name"])
        .unwrap_or_else(|| "Terrain Region Split".to_string());
    let points = parse_points(command)?;
    let lasso = split_points_are_lasso(command)?;
    if points.is_none() && lasso {
        return Err("A lasso split requires points=[[x,z],...].".to_string());
    }
    let point_count = points.as_ref().map_or(0, |points| points.len());
    let source_generator = world
        .manifest
        .region(region_uuid)
        .and_then(|region| region.generator);
    let source_climate = world
        .manifest
        .region(region_uuid)
        .and_then(|region| region.climate);
    let mut split = if let Some(points) = points {
        split_region_by_points(
            &mut world.manifest,
            region_uuid,
            points,
            lasso,
            created_name,
        )
        .map_err(|error| format!("Split failed: {error}"))?
    } else {
        let mut axis = string_arg(command, &["axis"])
            .and_then(|value| value.chars().next())
            .map(|value| value.to_ascii_lowercase());
        if axis.is_none() {
            axis = Some(
                if command.arg("x").or_else(|| command.arg("at_x")).is_some() {
                    'x'
                } else if command.arg("z").or_else(|| command.arg("at_z")).is_some() {
                    'z'
                } else {
                    'x'
                },
            );
        }
        let at = f32_arg(command, &["at", "coordinate", "split_at"])?
            .or_else(|| f32_arg(command, &["x", "at_x"]).ok().flatten())
            .or_else(|| f32_arg(command, &["z", "at_z"]).ok().flatten())
            .ok_or_else(|| "Split requires at=<coordinate> or x/z.".to_string())?;
        split_region_at(
            &mut world.manifest,
            region_uuid,
            axis.unwrap_or('x'),
            at,
            created_name,
        )
        .map_err(|error| format!("Split failed: {error}"))?
    };
    if let Some(created) = world.manifest.region_mut(split.created.uuid) {
        created.generator = source_generator;
        created.climate = source_climate;
        split.created = created.clone();
    }
    raf_core::terrain::validate_region_layout_for_extent(
        &world.manifest.regions,
        world.manifest.size_m,
        world.manifest.extent,
    )
    .map_err(|error| format!("Split produced an invalid layout: {error}"))?;
    if !dry_run {
        world.save()?;
        if let (Some(scene), Some(root)) = (scene.as_deref_mut(), world.root) {
            let root_uuid = world.root_uuid.unwrap_or_else(Uuid::nil);
            if let Some(remainder) = world.manifest.region(region_uuid).cloned() {
                ensure_region_node(scene, root, root_uuid, &remainder);
            }
            ensure_region_node(scene, root, root_uuid, &split.created);
        }
    }
    let after_manifest = manifest_string(&world.manifest)?;
    let after_scene = scene.as_deref().cloned();
    let token = if dry_run {
        None
    } else {
        record_operation_token(
            &world,
            &before_manifest,
            &after_manifest,
            before_scene,
            after_scene,
            Vec::new(),
            "terrain.region.split",
        )
    };
    let data = json!({
        "ok": true,
        "dry_run": dry_run,
        "path": world.reference,
        "remainder_uuid": split.remainder.to_string(),
        "created": region_json(&split.created),
        "points": point_count,
        "lasso": lasso,
        "coordinate_space": "terrain_local",
        "pages_moved": split.pages_moved,
        "regions": region_rows(&world.manifest),
        "undo_token": token,
        "scene_changed": !dry_run && world.root.is_some(),
    });
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        vec![format!(
            "{} region into '{}' + remainder; {} page ownership move(s), no heightfield duplication.",
            if dry_run { "Would split" } else { "Split" },
            split.created.name,
            split.pages_moved
        )],
        data,
        !dry_run,
    ))
}

pub(super) fn run_region_merge(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let before_scene = scene.as_deref().cloned();
    let target = selected_regions(&world.manifest, command)?
        .into_iter()
        .next()
        .ok_or_else(|| "Select a target region to merge into.".to_string())?;
    let mut sources = Vec::new();
    let sources_value = command
        .structured_arg("sources")
        .or_else(|| command.structured_arg("regions"))
        .or_else(|| command.structured_arg("merge"))
        .cloned()
        .or_else(|| {
            command
                .arg("sources")
                .or_else(|| command.arg("regions"))
                .or_else(|| command.arg("merge"))
                .and_then(|text| serde_json::from_str::<Value>(text).ok())
        });
    if let Some(value) = sources_value {
        let array = value
            .as_array()
            .ok_or_else(|| "sources must be an array of UUIDs or names.".to_string())?;
        for item in array {
            let reference = item
                .as_str()
                .map(str::to_string)
                .or_else(|| item.get("uuid").and_then(Value::as_str).map(str::to_string))
                .or_else(|| {
                    item.get("region")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .ok_or_else(|| {
                    "Each merge source must be a UUID/name string or object.".to_string()
                })?;
            sources.push(find_region_record(&world.manifest, &reference)?.uuid);
        }
    }
    if sources.is_empty() {
        for name in ["source", "from", "other"] {
            if let Some(reference) = command.arg(name) {
                for value in reference.split(',') {
                    if value.trim().is_empty() {
                        continue;
                    }
                    sources.push(find_region_record(&world.manifest, value.trim())?.uuid);
                }
            }
        }
    }
    if sources.is_empty() {
        return Err("Merge requires sources=[...] or source=<uuid,name>.".to_string());
    }
    let merge = merge_regions(&mut world.manifest, target, &sources)
        .map_err(|error| format!("Merge failed: {error}"))?;
    if let Some(new_name) = string_arg(command, &["name"]) {
        if let Some(region) = world.manifest.region_mut(target) {
            region.name = new_name;
        }
    }
    raf_core::terrain::validate_region_layout_for_extent(
        &world.manifest.regions,
        world.manifest.size_m,
        world.manifest.extent,
    )
    .map_err(|error| format!("Merge produced an invalid layout: {error}"))?;
    if !dry_run {
        world.save()?;
        if let (Some(scene), Some(root)) = (scene.as_deref_mut(), world.root) {
            for removed in &merge.removed {
                if let Some(node) = scene_region_node(scene, root, *removed) {
                    scene.remove_node_forced(node);
                }
            }
            if let Some(region) = world.manifest.region(target).cloned() {
                let root_uuid = world.root_uuid.unwrap_or_else(Uuid::nil);
                ensure_region_node(scene, root, root_uuid, &region);
            }
        }
    }
    let after_manifest = manifest_string(&world.manifest)?;
    let after_scene = scene.as_deref().cloned();
    let token = if dry_run {
        None
    } else {
        record_operation_token(
            &world,
            &before_manifest,
            &after_manifest,
            before_scene,
            after_scene,
            Vec::new(),
            "terrain.region.merge",
        )
    };
    let data = json!({
        "ok": true,
        "dry_run": dry_run,
        "path": world.reference,
        "target_uuid": target.to_string(),
        "removed": merge.removed.iter().map(Uuid::to_string).collect::<Vec<_>>(),
        "pages_moved": merge.pages_moved,
        "regions": region_rows(&world.manifest),
        "undo_token": token,
        "scene_changed": !dry_run && world.root.is_some(),
    });
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        vec![format!(
            "{} {} region(s) into {}; {} page(s) moved.",
            if dry_run { "Would merge" } else { "Merged" },
            merge.removed.len(),
            target,
            merge.pages_moved
        )],
        data,
        !dry_run,
    ))
}

pub(super) fn run_region_resize(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let before_scene = scene.as_deref().cloned();
    let region_uuid = selected_regions(&world.manifest, command)?
        .into_iter()
        .next()
        .ok_or_else(|| "Select one region to resize.".to_string())?;
    let bounds = parse_bounds(command)?;
    let change = resize_region_for_extent(&mut world.manifest, region_uuid, bounds)
        .map_err(|error| format!("Resize failed: {error}"))?;
    raf_core::terrain::validate_region_layout_for_extent(
        &world.manifest.regions,
        world.manifest.size_m,
        world.manifest.extent,
    )
    .map_err(|error| format!("Resize produced an invalid layout: {error}"))?;
    let mut page_deltas = Vec::new();
    for page in &change.orphaned_pages {
        for path in [
            height_page_path(
                &terrain_chunks_dir(&world.manifest_path),
                ChunkCoord::new(page.chunk_x, page.chunk_z),
                page.lod,
            ),
            layer_page_path(
                &terrain_chunks_dir(&world.manifest_path),
                ChunkCoord::new(page.chunk_x, page.chunk_z),
                page.lod,
            ),
        ] {
            if !path.is_file() {
                continue;
            }
            let before = std::fs::read(&path).ok();
            page_deltas.push(history::TerrainPageDelta {
                path,
                before,
                after: None,
            });
        }
    }
    if !dry_run {
        world.save()?;
        delete_journaled_pages(&page_deltas);
        if let (Some(scene), Some(root)) = (scene.as_deref_mut(), world.root) {
            if let Some(region) = world.manifest.region(region_uuid).cloned() {
                let root_uuid = world.root_uuid.unwrap_or_else(Uuid::nil);
                ensure_region_node(scene, root, root_uuid, &region);
            }
        }
    }
    let after_manifest = manifest_string(&world.manifest)?;
    let after_scene = scene.as_deref().cloned();
    let token = if dry_run {
        None
    } else {
        record_operation_token(
            &world,
            &before_manifest,
            &after_manifest,
            before_scene,
            after_scene,
            page_deltas,
            "terrain.region.resize",
        )
    };
    let data = json!({
        "ok": true,
        "dry_run": dry_run,
        "path": world.reference,
        "region_uuid": region_uuid.to_string(),
        "orphaned_pages": change.orphaned_pages.len(),
        "pages_reassigned": change.pages_reassigned,
        "regions": region_rows(&world.manifest),
        "undo_token": token,
        "scene_changed": !dry_run && world.root.is_some(),
    });
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        vec![format!(
            "{} region {}; {} page(s) reassigned, {} orphaned page(s) pruned.",
            if dry_run { "Would resize" } else { "Resized" },
            region_uuid,
            change.pages_reassigned,
            change.orphaned_pages.len()
        )],
        data,
        !dry_run,
    ))
}

pub(super) fn run_region_move(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let before_scene = scene.as_deref().cloned();
    let region_uuid = selected_regions(&world.manifest, command)?
        .into_iter()
        .next()
        .ok_or_else(|| "Select one region to move.".to_string())?;
    let mut dx = f32_arg(command, &["dx", "offset_x"])?.unwrap_or(0.0);
    let mut dz = f32_arg(command, &["dz", "offset_z"])?.unwrap_or(0.0);
    if dx == 0.0 && dz == 0.0 {
        if let (Ok(x), Ok(z)) = (
            required_f32(command, &["x", "center_x"]),
            required_f32(command, &["z", "center_z"]),
        ) {
            let center = world
                .manifest
                .region(region_uuid)
                .map(|region| region.bounds.center())
                .unwrap_or([0.0, 0.0]);
            dx = x - center[0];
            dz = z - center[1];
        }
    }
    let change = move_region_for_extent(&mut world.manifest, region_uuid, dx, dz)
        .map_err(|error| format!("Move failed: {error}"))?;
    raf_core::terrain::validate_region_layout_for_extent(
        &world.manifest.regions,
        world.manifest.size_m,
        world.manifest.extent,
    )
    .map_err(|error| format!("Move produced an invalid layout: {error}"))?;
    let mut page_deltas = Vec::new();
    for page in &change.orphaned_pages {
        for path in [
            height_page_path(
                &terrain_chunks_dir(&world.manifest_path),
                ChunkCoord::new(page.chunk_x, page.chunk_z),
                page.lod,
            ),
            layer_page_path(
                &terrain_chunks_dir(&world.manifest_path),
                ChunkCoord::new(page.chunk_x, page.chunk_z),
                page.lod,
            ),
        ] {
            if !path.is_file() {
                continue;
            }
            let before = std::fs::read(&path).ok();
            page_deltas.push(history::TerrainPageDelta {
                path,
                before,
                after: None,
            });
        }
    }
    if !dry_run {
        world.save()?;
        delete_journaled_pages(&page_deltas);
        if let (Some(scene), Some(root)) = (scene.as_deref_mut(), world.root) {
            if let Some(region) = world.manifest.region(region_uuid).cloned() {
                let root_uuid = world.root_uuid.unwrap_or_else(Uuid::nil);
                ensure_region_node(scene, root, root_uuid, &region);
            }
        }
    }
    let after_manifest = manifest_string(&world.manifest)?;
    let after_scene = scene.as_deref().cloned();
    let token = if dry_run {
        None
    } else {
        record_operation_token(
            &world,
            &before_manifest,
            &after_manifest,
            before_scene,
            after_scene,
            page_deltas,
            "terrain.region.move",
        )
    };
    let data = json!({
        "ok": true,
        "dry_run": dry_run,
        "path": world.reference,
        "region_uuid": region_uuid.to_string(),
        "offset": [dx, dz],
        "orphaned_pages": change.orphaned_pages.len(),
        "pages_reassigned": change.pages_reassigned,
        "regions": region_rows(&world.manifest),
        "undo_token": token,
        "scene_changed": !dry_run && world.root.is_some(),
    });
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        vec![format!(
            "{} region {} by ({dx}, {dz}); {} orphaned page(s) pruned.",
            if dry_run { "Would move" } else { "Moved" },
            region_uuid,
            change.orphaned_pages.len()
        )],
        data,
        !dry_run,
    ))
}

pub(super) fn run_region_duplicate(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let before_scene = scene.as_deref().cloned();
    let region_uuid = selected_regions(&world.manifest, command)?
        .into_iter()
        .next()
        .ok_or_else(|| "Select one region to duplicate.".to_string())?;
    let source_from_region_arg =
        command.arg("region").is_some() || command.arg("region_uuid").is_some();
    let name = string_arg(command, &["new_name", "name"]).or_else(|| {
        source_from_region_arg
            .then(|| string_arg(command, &["region_name"]))
            .flatten()
    });
    let explicit_offset = parse_point_arg(command, &["offset"])?;
    let offset = match explicit_offset {
        Some(offset) => Some(offset),
        None => {
            let dx = f32_arg(command, &["dx"])?;
            let dz = f32_arg(command, &["dz"])?;
            (dx.is_some() || dz.is_some()).then_some([dx.unwrap_or(0.0), dz.unwrap_or(0.0)])
        }
    };
    let duplicate = duplicate_region_for_extent(&mut world.manifest, region_uuid, name, offset)
        .map_err(|error| format!("Duplicate failed: {error}"))?;
    raf_core::terrain::validate_region_layout_for_extent(
        &world.manifest.regions,
        world.manifest.size_m,
        world.manifest.extent,
    )
    .map_err(|error| format!("Duplicate produced an invalid layout: {error}"))?;
    if !dry_run {
        world.save()?;
        if let (Some(scene), Some(root)) = (scene.as_deref_mut(), world.root) {
            let root_uuid = world.root_uuid.unwrap_or_else(Uuid::nil);
            ensure_region_node(scene, root, root_uuid, &duplicate);
        }
    }
    let after_manifest = manifest_string(&world.manifest)?;
    let after_scene = scene.as_deref().cloned();
    let token = if dry_run {
        None
    } else {
        record_operation_token(
            &world,
            &before_manifest,
            &after_manifest,
            before_scene,
            after_scene,
            Vec::new(),
            "terrain.region.duplicate",
        )
    };
    let data = json!({
        "ok": true,
        "dry_run": dry_run,
        "path": world.reference,
        "source_uuid": region_uuid.to_string(),
        "region": region_json(&duplicate),
        "regions": region_rows(&world.manifest),
        "undo_token": token,
        "scene_changed": !dry_run && world.root.is_some(),
    });
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        vec![format!(
            "{} region '{}' as '{}' with no copied pages.",
            if dry_run {
                "Would duplicate"
            } else {
                "Duplicated"
            },
            region_uuid,
            duplicate.name
        )],
        data,
        !dry_run,
    ))
}

pub(super) fn run_region_remove(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    if !dry_run && !confirm_arg(command)? {
        return Err(
            "terrain.region.remove requires confirm=true. Use dry_run=true to preview first."
                .to_string(),
        );
    }
    let region_uuid = selected_regions(&world.manifest, command)?
        .into_iter()
        .next()
        .ok_or_else(|| "Select one region to remove.".to_string())?;
    let region = world
        .manifest
        .region(region_uuid)
        .cloned()
        .ok_or_else(|| "Region no longer exists.".to_string())?;
    if !confirm_name_matches(command, &region.name)? {
        return Err(format!(
            "Confirmation text does not match region '{}'.",
            region.name
        ));
    }
    let before_manifest = manifest_string(&world.manifest)?;
    let before_scene = scene.as_deref().cloned();
    let pages = world.manifest.remove_region_pages(region_uuid);
    world
        .manifest
        .regions
        .retain(|entry| entry.uuid != region_uuid);
    let mut page_deltas = Vec::new();
    for page in &pages {
        // A boundary page shared with a neighboring region stays on disk.
        let shared = world
            .manifest
            .regions
            .iter()
            .any(|entry| entry.page(page.chunk_x, page.chunk_z, page.lod).is_some());
        if shared {
            continue;
        }
        let path = height_page_path(
            &terrain_chunks_dir(&world.manifest_path),
            ChunkCoord::new(page.chunk_x, page.chunk_z),
            page.lod,
        );
        let layer_path = layer_page_path(
            &terrain_chunks_dir(&world.manifest_path),
            ChunkCoord::new(page.chunk_x, page.chunk_z),
            page.lod,
        );
        if path.is_file() {
            page_deltas.push(history::TerrainPageDelta {
                path: path.clone(),
                before: std::fs::read(&path).ok(),
                after: None,
            });
        }
        if layer_path.is_file() {
            page_deltas.push(history::TerrainPageDelta {
                path: layer_path.clone(),
                before: std::fs::read(&layer_path).ok(),
                after: None,
            });
        }
    }
    if !world.manifest.regions.is_empty() {
        raf_core::terrain::validate_region_layout_for_extent(
            &world.manifest.regions,
            world.manifest.size_m,
            world.manifest.extent,
        )
        .map_err(|error| format!("Region removal produced an invalid layout: {error}"))?;
    }
    if !dry_run {
        world.save()?;
        delete_journaled_pages(&page_deltas);
        if let (Some(scene), Some(root)) = (scene.as_deref_mut(), world.root) {
            if let Some(node) = scene_region_node(scene, root, region_uuid) {
                scene.remove_node_forced(node);
            }
        }
    }
    let after_manifest = manifest_string(&world.manifest)?;
    let after_scene = scene.as_deref().cloned();
    let token = if dry_run {
        None
    } else {
        record_operation_token(
            &world,
            &before_manifest,
            &after_manifest,
            before_scene,
            after_scene,
            page_deltas,
            "terrain.region.remove",
        )
    };
    let data = json!({
        "ok": true,
        "dry_run": dry_run,
        "path": world.reference,
        "removed": region_json(&region),
        "removed_pages": pages.len(),
        "regions": region_rows(&world.manifest),
        "undo_token": token,
        "scene_changed": !dry_run && world.root.is_some(),
    });
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        vec![format!(
            "{} region '{}' and {} page record(s); undo restores both.",
            if dry_run { "Would remove" } else { "Removed" },
            region.name,
            pages.len()
        )],
        data,
        !dry_run,
    ))
}

pub(super) fn run_region_select(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: Option<&SceneGraph>,
) -> Result<CommandOutput, String> {
    let world = load_world(command, project_root, scene, false)?;
    let mut selected = Vec::new();
    let point = if let (Some(x), Some(z)) = (
        f32_arg(command, &["x", "center_x"])?,
        f32_arg(command, &["z", "center_z"])?,
    ) {
        Some([x, z])
    } else {
        parse_point_arg(command, &["point"])?
    };
    if let Some([x, z]) = point {
        if let Some(region) = region_at(&world.manifest.regions, x, z) {
            selected.push(region.uuid);
        }
    } else if let Some(reference) = region_reference(command) {
        selected.push(find_region_record(&world.manifest, reference)?.uuid);
    } else if command.structured_arg("bounds").is_some()
        || command.structured_arg("area").is_some()
        || command.arg("bounds").is_some()
        || command.arg("area").is_some()
    {
        let query = if let Some(value) = command.structured_arg("area") {
            parse_bounds_value(value)?
        } else if let Some(value) = command.structured_arg("bounds") {
            parse_bounds_value(value)?
        } else if let Some(value) = command.arg("area") {
            parse_bounds_value(&Value::String(value.to_string()))?
        } else {
            parse_bounds(command)?
        };
        query
            .validate("Region selection")
            .map_err(|error| format!("{error}"))?;
        for region in &world.manifest.regions {
            if region
                .bounds
                .overlaps_area(&query, raf_core::terrain::TERRAIN_REGION_BOUNDS_EPSILON)
            {
                selected.push(region.uuid);
            }
        }
    } else {
        selected = world
            .manifest
            .regions
            .iter()
            .map(|region| region.uuid)
            .collect();
    }
    selected.sort();
    selected.dedup();
    if selected.len() > TERRAIN_COMMAND_MAX_REGION_SELECTION {
        return Err(format!(
            "Selection has {} regions; the limit is {TERRAIN_COMMAND_MAX_REGION_SELECTION}.",
            selected.len()
        ));
    }
    let rows: Vec<Value> = world
        .manifest
        .regions
        .iter()
        .filter(|region| selected.contains(&region.uuid))
        .map(region_json)
        .collect();
    let data = json!({
        "ok": true,
        "path": world.reference,
        "selected": selected.iter().map(Uuid::to_string).collect::<Vec<_>>(),
        "regions": rows,
        "count": selected.len(),
        "scene_changed": false,
    });
    Ok(CommandOutput::info(
        command.name.clone(),
        vec![format!(
            "Selected {} region(s) in '{}'.",
            selected.len(),
            world.reference
        )],
        data,
    ))
}

pub(super) fn count_region_children(scene: &SceneGraph, root: SceneNodeId) -> usize {
    scene
        .iter()
        .filter(|(_, node)| node.parent == Some(root) && node.terrain_region.is_some())
        .count()
}
