use super::*;

pub(super) fn run_root_create(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let root = open_project(project_root)?;
    let scene = require_scene_mut(scene, "terrain.root.create")?;
    let raw = required_reference(command)?;
    let (reference, path) = resolve_terrain_reference(root, raw)?;
    if let Some(existing) = find_root_for_asset(scene, &reference) {
        return Err(format!(
            "Terrain '{reference}' already has a Terrain Root '{}'. Remove it with terrain.root.remove before recreating it.",
            scene.get(existing).map(|node| node.name.as_str()).unwrap_or("Terrain Root")
        ));
    }
    let overwrite = bool_arg(command, &["overwrite"])?.unwrap_or(false);
    let exists = path.is_file();
    if exists && !overwrite && !dry_run {
        return Err(format!(
            "Terrain asset '{reference}' already exists; pass overwrite=true to replace it."
        ));
    }
    let mut manifest = TerrainManifest::default();
    let recipe = resolve_recipe_arg(root, command)?;
    if let Some((recipe, _)) = &recipe {
        recipe.apply_manifest(&mut manifest)?;
    }
    manifest.name = string_arg(command, &["name"]).unwrap_or_else(|| {
        path.file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("Terrain")
            .to_string()
    });
    if let Some(seed) = u64_arg(command, &["seed"])? {
        manifest.seed = seed;
    }
    if let Some(value) = f32_arg(command, &["size", "size_m"])? {
        manifest.size_m = value;
    }
    if let Some(value) = f32_arg(command, &["chunk_size", "chunk_size_m"])? {
        manifest.chunk_size_m = value;
    }
    if let Some(value) = f32_arg(
        command,
        &["resolution", "height_resolution", "height_resolution_m"],
    )? {
        manifest.height_resolution_m = value;
    }
    if let Some(value) = f32_arg(command, &["height_scale", "height_scale_m"])? {
        manifest.height_scale_m = value;
    }
    if let Some(value) = f32_arg(command, &["base_height", "base_height_m"])? {
        manifest.base_height_m = value;
    }
    if let Some(value) = bool_arg(command, &["collision"])? {
        manifest.collision = value;
    }
    if let Some(extent) = parse_extent(command)? {
        manifest.extent = extent;
    }
    if let Some(generator) = parse_generator(command)? {
        manifest.generator = generator;
    }
    if let Some(climate) = parse_climate(command)? {
        manifest.climate = climate;
    }
    if let Some(presets) = parse_layer_presets_arg(command)? {
        manifest.layer_presets = presets;
    }
    if let Some(layers) = parse_layers_arg(command)? {
        manifest.layers = layers;
        manifest.layer_presets_from_world_layers();
    }
    let starter_arg = bool_arg(command, &["starter_palette"])?;
    let recipe_starter = recipe
        .as_ref()
        .is_some_and(|(recipe, _)| recipe.starter_palette);
    let starter_palette = starter_arg.unwrap_or(recipe_starter);
    if starter_palette && manifest.layers.is_empty() {
        apply_starter_layers(&mut manifest);
    }
    let has_recipe_regions = recipe
        .as_ref()
        .is_some_and(|(recipe, _)| !recipe.regions.is_empty());
    if has_recipe_regions {
        if let Some((recipe, _)) = &recipe {
            recipe.apply_regions(&mut manifest)?;
        }
    } else {
        let region_name =
            string_arg(command, &["region_name"]).unwrap_or_else(|| "Terrain Region".to_string());
        manifest.ensure_default_region(region_name);
    }
    manifest.procedural_surface = manifest.is_endless();
    manifest.region_model = true;
    manifest
        .validate()
        .map_err(|error| format!("Invalid terrain manifest: {error}"))?;
    let manifest_text = manifest
        .to_json_string_pretty()
        .map_err(|error| format!("Cannot serialize terrain manifest: {error}"))?;
    let root_name = string_arg(command, &["node", "node_name", "root_name"])
        .unwrap_or_else(|| manifest.name.clone());
    let position = parse_world_position(command, manifest.size_m)?;
    let regions: Vec<TerrainRegionRecord> = manifest.regions.clone();
    let primary_region_uuid = manifest
        .default_region_uuid()
        .or_else(|| manifest.regions.first().map(|region| region.uuid))
        .unwrap_or_else(Uuid::nil);
    let bake_requested = bool_arg(command, &["bake"])?.unwrap_or(false)
        || recipe.as_ref().is_some_and(|(recipe, _)| recipe.bake);
    let include_layers = bool_arg(command, &["layers", "include_layers"])?.unwrap_or(true);
    let max_pages = usize_arg(command, &["max_pages"])?.map(|value| value.max(1));
    let recipe_bake_lods: &[u8] = recipe
        .as_ref()
        .map(|(recipe, _)| recipe.bake_lods.as_slice())
        .unwrap_or(&[]);
    let lods = if bake_requested {
        Some(resolve_bake_lods(command, &manifest, recipe_bake_lods)?)
    } else {
        None
    };
    let recipe_source = recipe.as_ref().map(|(_, source)| source.clone());
    let chunks = manifest.chunks_per_side();
    let max_lod = manifest.max_lod();
    if dry_run {
        let preview_bake = if bake_requested {
            let mut preview_world = TerrainWorld {
                reference: reference.clone(),
                manifest_path: path.clone(),
                manifest: manifest.clone(),
                root: None,
                root_uuid: None,
            };
            Some(run_world_bake(
                &mut preview_world,
                lods.clone().unwrap_or_else(|| vec![0]),
                include_layers,
                max_pages,
                true,
            )?)
        } else {
            None
        };
        let (height_pages, layer_pages, pages, bytes) = match &preview_bake {
            Some(report) => (
                report.height_pages,
                report.layer_pages,
                report.pages(),
                report.bytes(),
            ),
            None => (0, 0, 0, 0),
        };
        let data = json!({
            "ok": true,
            "path": reference,
            "dry_run": true,
            "root_uuid": Uuid::new_v4().to_string(),
            "root_name": root_name,
            "position": position,
            "region_uuid": primary_region_uuid.to_string(),
            "scene_changed": false,
            "regions": region_rows(&manifest),
            "empty_region_pages": 0,
            "extent": manifest.extent.as_str(),
            "endless": manifest.is_endless(),
            "procedural_surface": manifest.procedural_surface,
            "generator": manifest.generator,
            "recipe": recipe_source,
            "seed": manifest.seed,
            "size_m": manifest.size_m,
            "chunk_size_m": manifest.chunk_size_m,
            "chunks_per_side": chunks,
            "max_lod": max_lod,
            "bake": bake_summary_json(preview_bake.as_ref(), lods.as_deref()),
            "baked": false,
            "height_pages": height_pages,
            "layer_pages": layer_pages,
            "pages": pages,
            "bytes": bytes,
            "lods": lods,
            "undo_token": Value::Null,
        });
        let mut lines = vec![format!(
            "Would create Terrain Root '{}' for '{}' ({}x{} chunks, {} region(s), {})",
            root_name,
            reference,
            chunks,
            chunks,
            regions.len(),
            manifest.extent.as_str()
        )];
        if let Some(report) = &preview_bake {
            lines.push(format!(
                "Would bake {} height + {} layer page(s).",
                report.height_pages, report.layer_pages
            ));
        } else {
            lines.push(
                "Regions own no pages until sculpted, painted, generated or baked.".to_string(),
            );
        }
        lines.push("Dry run: no manifest, pages or scene nodes were written.".to_string());
        return Ok(CommandOutput::info(command.name.clone(), lines, data));
    }
    let before_scene = (*scene).clone();
    let before_manifest = if exists {
        std::fs::read_to_string(&path)
            .map_err(|error| format!("Cannot read existing terrain asset '{reference}': {error}"))?
    } else {
        String::new()
    };
    let original_bytes = if exists {
        Some(before_manifest.as_bytes().to_vec())
    } else {
        None
    };
    if starter_palette {
        raf_assets::terrain::surface_palette::install_starter_surfaces(root)?;
    }
    asset_paths::write_atomic(&path, manifest_text.as_bytes())
        .map_err(|error| format!("Cannot write terrain asset '{reference}': {error}"))?;
    stroke::note_manifest_saved(&path, manifest_text.clone());
    let mut world = TerrainWorld {
        reference: reference.clone(),
        manifest_path: path.clone(),
        manifest: manifest.clone(),
        root: None,
        root_uuid: None,
    };
    let bake_report = if bake_requested {
        match run_world_bake(
            &mut world,
            lods.clone().unwrap_or_else(|| vec![0]),
            include_layers,
            max_pages,
            false,
        ) {
            Ok(report) => {
                if report.manifest_changed {
                    if let Err(error) = world.save() {
                        if let Some(bytes) = &original_bytes {
                            let _ = asset_paths::write_atomic(&path, bytes);
                        } else {
                            let _ = std::fs::remove_file(&path);
                        }
                        return Err(error);
                    }
                }
                Some(report)
            }
            Err(error) => {
                if let Some(bytes) = &original_bytes {
                    let _ = asset_paths::write_atomic(&path, bytes);
                } else {
                    let _ = std::fs::remove_file(&path);
                }
                return Err(error);
            }
        }
    } else {
        None
    };
    let page_deltas = bake_report
        .as_ref()
        .map(|report| report.page_deltas.clone())
        .unwrap_or_default();
    let id = add_terrain_root_node(scene, &root_name, &reference, position);
    let root_uuid = scene
        .get(id)
        .map(|node| node.uuid)
        .unwrap_or_else(Uuid::new_v4);
    let final_regions = world.manifest.regions.clone();
    sync_region_nodes(scene, id, root_uuid, &final_regions);
    let after_manifest = manifest_string(&world.manifest)?;
    let after_scene = (*scene).clone();
    let scene_changed = before_scene.document_revision() != after_scene.document_revision();
    // Undo of a newly created asset must restore a valid initial manifest
    // (without baked page records); page deltas remove the baked page files.
    let before_for_history = if exists {
        before_manifest.as_str()
    } else {
        manifest_text.as_str()
    };
    let token = record_operation_token(
        &world,
        before_for_history,
        &after_manifest,
        Some(before_scene),
        Some(after_scene),
        page_deltas,
        "terrain.root.create",
    );
    let (height_pages, layer_pages, pages, bytes) = match &bake_report {
        Some(report) => (
            report.height_pages,
            report.layer_pages,
            report.pages(),
            report.bytes(),
        ),
        None => (0, 0, 0, 0),
    };
    let data = json!({
        "ok": true,
        "path": reference,
        "dry_run": false,
        "root_uuid": root_uuid.to_string(),
        "root_name": root_name,
        "position": position,
        "region_uuid": primary_region_uuid.to_string(),
        "scene_changed": scene_changed,
        "regions": region_rows(&world.manifest),
        "empty_region_pages": 0,
        "extent": world.manifest.extent.as_str(),
        "endless": world.manifest.is_endless(),
        "procedural_surface": world.manifest.procedural_surface,
        "generator": world.manifest.generator,
        "recipe": recipe_source,
        "seed": world.manifest.seed,
        "size_m": world.manifest.size_m,
        "chunk_size_m": world.manifest.chunk_size_m,
        "chunks_per_side": chunks,
        "max_lod": max_lod,
        "bake": bake_summary_json(bake_report.as_ref(), lods.as_deref()),
        "baked": bake_report.is_some(),
        "height_pages": height_pages,
        "layer_pages": layer_pages,
        "pages": pages,
        "bytes": bytes,
        "lods": lods,
        "undo_token": token,
    });
    let mut lines = vec![format!(
        "Created Terrain Root '{}' for '{}' ({}x{} chunks, {} region(s), {})",
        root_name,
        reference,
        chunks,
        chunks,
        world.manifest.regions.len(),
        world.manifest.extent.as_str()
    )];
    if let Some(report) = &bake_report {
        lines.push(format!(
            "Baked {} height + {} layer page(s).",
            report.height_pages, report.layer_pages
        ));
    } else {
        lines.push(
            "Regions own no pages until sculpted, painted, generated or baked.".to_string(),
        );
    }
    Ok(CommandOutput::changed(command.name.clone(), lines, data))
}

pub(super) fn run_root_remove(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let scene = require_scene_mut(scene, "terrain.root.remove")?;
    if !dry_run && !confirm_arg(command)? {
        return Err(
            "terrain.root.remove requires confirm=true. Use dry_run=true to preview first."
                .to_string(),
        );
    }
    let world = load_world(command, project_root, Some(&*scene), true)?;
    let root_id = world
        .root
        .ok_or_else(|| "Terrain Root node was not resolved.".to_string())?;
    let root_name = scene
        .get(root_id)
        .map(|node| node.name.clone())
        .unwrap_or_else(|| world.reference.clone());
    if !confirm_name_matches(command, &root_name)? {
        return Err(format!(
            "Confirmation text does not match Terrain Root '{root_name}'."
        ));
    }
    if !scene
        .get(root_id)
        .is_some_and(|node| node.terrain_root || node.terrain.is_some())
    {
        return Err("The selected node is not a Terrain Root.".to_string());
    }
    let before = scene.clone();
    let region_nodes = count_region_children(scene, root_id);
    if dry_run {
        return Ok(CommandOutput::info(
            command.name.clone(),
            vec![format!(
                "Would remove Terrain Root '{}' and {} region node(s); the .rterrain asset is preserved.",
                root_name, region_nodes
            )],
            json!({
                "ok": true,
                "dry_run": true,
                "root_uuid": world.root_uuid.map(|uuid| uuid.to_string()),
                "root_name": root_name,
                "region_nodes": region_nodes,
                "scene_changed": false,
            }),
        ));
    }
    if !scene.remove_node_forced(root_id) {
        return Err("Terrain Root could not be removed.".to_string());
    }
    let after = scene.clone();
    let token = record_operation_token(
        &world,
        &manifest_string(&world.manifest)?,
        &manifest_string(&world.manifest)?,
        Some(before),
        Some(after),
        Vec::new(),
        "terrain.root.remove",
    );
    let data = json!({
        "ok": true,
        "dry_run": false,
        "root_uuid": world.root_uuid.map(|uuid| uuid.to_string()),
        "root_name": root_name,
        "region_nodes": region_nodes,
        "asset_preserved": true,
        "undo_token": token,
        "scene_changed": true,
    });
    let lines = vec![
        format!(
            "Removed Terrain Root '{}' ({region_nodes} region node(s)).",
            root_name
        ),
        "The .rterrain asset was preserved; undo restores the root and region nodes.".to_string(),
    ];
    Ok(CommandOutput::changed(command.name.clone(), lines, data))
}

pub(super) fn run_root_migrate(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let scene = require_scene_mut(scene, "terrain.root.migrate")?;
    let root_path = open_project(project_root)?;
    let before_scene = scene.clone();
    let mut migrated = Vec::new();
    let mut warnings = Vec::new();
    let mut seen_assets = std::collections::BTreeSet::new();
    let ids: Vec<SceneNodeId> = scene
        .iter()
        .filter_map(|(id, node)| {
            (node.terrain.is_some() && !node.terrain_root && node.terrain_region.is_none())
                .then_some(id)
        })
        .collect();
    for id in ids {
        let Some(component) = scene.get(id).and_then(|node| node.terrain.clone()) else {
            continue;
        };
        let reference = component.asset.path.clone();
        if !seen_assets.insert(reference.clone()) {
            warnings.push(format!(
                "Skipped '{reference}': another legacy node already owns this terrain asset."
            ));
            continue;
        }
        let (reference, manifest_path) = match resolve_terrain_reference(root_path, &reference) {
            Ok(value) => value,
            Err(error) => {
                warnings.push(error);
                continue;
            }
        };
        let mut manifest = match TerrainManifest::load(&manifest_path) {
            Ok(manifest) => manifest,
            Err(error) => {
                warnings.push(format!("Cannot migrate '{reference}': {error}"));
                continue;
            }
        };
        let before_manifest = manifest_string(&manifest)?;
        manifest.procedural_surface = true;
        manifest.region_model = true;
        let region_uuid = manifest.ensure_default_region("Terrain Region");
        manifest
            .validate()
            .map_err(|error| format!("Migrated terrain '{reference}' is invalid: {error}"))?;
        let after_manifest = manifest_string(&manifest)?;
        if !dry_run && before_manifest != after_manifest {
            asset_paths::write_atomic(&manifest_path, after_manifest.as_bytes())
                .map_err(|error| format!("Cannot write migrated terrain '{reference}': {error}"))?;
        }
        let root_name = scene
            .get(id)
            .map(|node| node.name.clone())
            .unwrap_or_else(|| reference.clone());
        let root_uuid = scene
            .get(id)
            .map(|node| node.uuid)
            .unwrap_or_else(Uuid::new_v4);
        if !dry_run {
            if let Some(node) = scene.get_mut(id) {
                node.is_folder = true;
                node.locked = true;
                node.terrain_root = true;
                node.semantic_role = Some("terrain.root".to_string());
            }
            if let Some(region) = manifest.region(region_uuid).cloned() {
                ensure_region_node(scene, id, root_uuid, &region);
            }
        }
        migrated.push(json!({
            "path": reference,
            "root_uuid": root_uuid.to_string(),
            "root_name": root_name,
            "region_uuid": region_uuid.to_string(),
            "procedural_surface": true,
            "manifest_changed": before_manifest != after_manifest,
        }));
    }
    let after_scene = scene.clone();
    let scene_changed =
        !dry_run && before_scene.document_revision() != after_scene.document_revision();
    let data = json!({
        "ok": true,
        "dry_run": dry_run,
        "migrated": migrated,
        "count": migrated.len(),
        "warnings": warnings,
        "scene_changed": scene_changed,
    });
    let lines = vec![format!(
        "{} {} legacy terrain node(s) into Terrain Root + default region.",
        if dry_run { "Would migrate" } else { "Migrated" },
        migrated.len()
    )];
    if scene_changed {
        Ok(CommandOutput::changed(command.name.clone(), lines, data))
    } else {
        Ok(CommandOutput::info(command.name.clone(), lines, data))
    }
}

pub(super) fn json_value_arg(
    command: &ParsedCommand,
    names: &[&str],
) -> Result<Option<Value>, String> {
    for name in names {
        if let Some(value) = command.structured_arg(name) {
            return Ok(Some(value.clone()));
        }
        if let Some(text) = command.arg(name) {
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            return serde_json::from_str(text)
                .map(Some)
                .map_err(|error| format!("{name} must be valid JSON: {error}"));
        }
    }
    Ok(None)
}

pub(super) fn run_root_update(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let before_scene = scene.as_deref().cloned();
    let original_seed = world.manifest.seed;
    let original_generator = world.manifest.generator;
    let original_extent = world.manifest.extent;
    let original_size = world.manifest.size_m;
    let original_procedural = world.manifest.procedural_surface;
    let original_region_model = world.manifest.region_model;
    let has_page_records = world.manifest.all_region_pages().next().is_some();
    let has_page_files = chunks_dir_has_page_files(&world.manifest_path);
    let has_pages = has_page_records || has_page_files;
    let clear_pages = bool_arg(command, &["clear_pages"])?.unwrap_or(false);
    let mut changed = false;
    if let Some(true) = bool_arg(command, &["starter_palette"])? {
        if !world.manifest.layers.is_empty()
            || world
                .manifest
                .regions
                .iter()
                .any(|region| !region.layers.is_empty())
            || command.structured_arg("layers").is_some()
            || command.arg("layers").is_some()
            || command.structured_arg("layer_presets").is_some()
            || command.arg("layer_presets").is_some()
        {
            return Err(
                "A starter palette can only be installed on a terrain without layers.".into(),
            );
        }
        apply_starter_layers(&mut world.manifest);
        changed = true;
    }
    if let Some(name) = string_arg(command, &["name", "display_name"]) {
        world.manifest.name = name;
        changed = true;
    }
    if let Some(collision) = bool_arg(command, &["collision"])? {
        world.manifest.collision = collision;
        changed = true;
    }
    if let Some(climate_update) = parse_climate_update(command)? {
        world.manifest.climate = climate_update.unwrap_or_default();
        changed = true;
    }
    if let Some(presets) = parse_layer_presets_arg(command)? {
        world.manifest.layer_presets = presets;
        changed = true;
    }
    if let Some(layers) = parse_layers_arg(command)? {
        world.manifest.layers = layers;
        world.manifest.layer_presets_from_world_layers();
        for region in &mut world.manifest.regions {
            if region.layers.is_empty() {
                for page in &mut region.pages {
                    page.layer_checksum = None;
                    page.layer_bytes = 0;
                }
            }
        }
        changed = true;
    }
    if let Some(seed) = u64_arg(command, &["seed"])? {
        if world.manifest.seed != seed {
            world.manifest.seed = seed;
            changed = true;
        }
    }
    if let Some(generator_update) = parse_generator_update(command)? {
        let generator = generator_update.unwrap_or_default();
        if world.manifest.generator != generator {
            world.manifest.generator = generator;
            changed = true;
        }
    }
    if let Some(extent) = parse_extent(command)? {
        if world.manifest.extent != extent {
            world.manifest.extent = extent;
            changed = true;
        }
    }
    if let Some(mode_raw) = string_arg(command, &["mode", "surface_mode"]) {
        let requested = match mode_raw.to_ascii_lowercase().as_str() {
            "flat" | "flat_canvas" | "authoring" => false,
            "procedural" | "procedural_surface" => true,
            other => {
                return Err(format!(
                    "Unknown terrain mode '{other}'. Use flat or procedural."
                ))
            }
        };
        let final_procedural = requested || world.manifest.is_endless();
        if world.manifest.procedural_surface != final_procedural
            || !world.manifest.region_model
        {
            world.manifest.procedural_surface = final_procedural;
            world.manifest.region_model = true;
            if !changed {
                changed = true;
            }
        }
    }
    if let Some(size) = f32_arg(command, &["size", "size_m"])? {
        if (world.manifest.size_m - size).abs() > 1.0e-5 {
            world.manifest.size_m = size;
            if world.manifest.regions.len() == 1
                && world.manifest.regions[0].is_default
                && world.manifest.regions[0].pages.is_empty()
            {
                world.manifest.regions[0].bounds =
                    TerrainRegionBounds::new(0.0, 0.0, size, size);
            }
            changed = true;
        }
    }
    if world.manifest.is_endless() {
        if !world.manifest.procedural_surface {
            world.manifest.procedural_surface = true;
            changed = true;
        }
        if !world.manifest.region_model {
            world.manifest.region_model = true;
            changed = true;
        }
    }
    let invalidates_pages = world.manifest.seed != original_seed
        || world.manifest.generator != original_generator
        || world.manifest.extent != original_extent
        || (world.manifest.size_m - original_size).abs() > 1.0e-5
        || world.manifest.procedural_surface != original_procedural
        || world.manifest.region_model != original_region_model;
    if invalidates_pages && has_pages && !clear_pages {
        return Err(
            "Changing seed, generator, extent, mode or size would invalidate existing terrain pages. Pass clear_pages=true or clear them with terrain.pages.clear first."
                .to_string(),
        );
    }
    let mut page_deltas = Vec::new();
    let mut cleared_page_files = 0usize;
    let mut cleared_page_records = 0usize;
    if clear_pages && has_pages {
        cleared_page_records = world.manifest.all_region_pages().count();
        page_deltas = collect_and_clear_all_pages(&mut world.manifest, &world.manifest_path)?;
        cleared_page_files = page_deltas.len();
        if cleared_page_records > 0 || !page_deltas.is_empty() {
            changed = true;
        }
    }
    if !changed {
        return Err(
            "terrain.root.update needs name, collision, climate, layer_presets, layers, seed, generator, mode, extent, size, clear_pages or starter_palette."
                .to_string(),
        );
    }
    world
        .manifest
        .validate()
        .map_err(|error| format!("Invalid terrain update: {error}"))?;
    if !dry_run {
        if let Some(true) = bool_arg(command, &["starter_palette"])? {
            raf_assets::terrain::surface_palette::install_starter_surfaces(open_project(
                project_root,
            )?)?;
        }
        world.save()?;
        delete_delta_files(&page_deltas)?;
        if !page_deltas.is_empty() {
            stroke::forget_pages(&world.manifest_path);
        }
        if let (Some(scene), Some(root)) = (scene.as_deref_mut(), world.root) {
            if let Some(node) = scene.get_mut(root) {
                if let Some(name) = string_arg(command, &["node_name"]) {
                    node.name = name;
                }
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
            "terrain.root.update",
        )
    };
    let data = json!({
        "ok": true,
        "dry_run": dry_run,
        "path": world.reference,
        "name": world.manifest.name,
        "collision": world.manifest.collision,
        "seed": world.manifest.seed,
        "extent": world.manifest.extent.as_str(),
        "endless": world.manifest.is_endless(),
        "procedural_surface": world.manifest.procedural_surface,
        "region_model": world.manifest.region_model,
        "shape": {
            "extent": world.manifest.extent.as_str(),
            "procedural_surface": world.manifest.procedural_surface,
            "region_model": world.manifest.region_model,
        },
        "generator": world.manifest.generator,
        "size_m": world.manifest.size_m,
        "climate": {
            "enabled": world.manifest.climate.enabled,
            "temperature_c": world.manifest.climate.temperature_c,
            "moisture": world.manifest.climate.moisture,
            "wind_direction_deg": world.manifest.climate.wind_direction_deg,
            "wind_strength": world.manifest.climate.wind_strength,
            "snow_line_m": world.manifest.climate.snow_line_m,
            "fog_density": world.manifest.climate.fog_density,
        },
        "layer_presets": world.manifest.layer_presets.len(),
        "layers": world.manifest.layers.len(),
        "regions": region_rows(&world.manifest),
        "cleared_pages": cleared_page_records,
        "page_files_cleared": cleared_page_files,
        "undo_token": token,
        "scene_changed": !dry_run && world.root.is_some(),
    });
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        vec![format!(
            "{} terrain root '{}'.",
            if dry_run { "Would update" } else { "Updated" },
            world.reference
        )],
        data,
        !dry_run,
    ))
}
