use super::*;

/// Applies the explicit manifest overrides shared by world creation and recipe
/// application. Recipe fields are applied before this so command arguments win.
pub(super) fn apply_manifest_overrides(
    command: &ParsedCommand,
    manifest: &mut TerrainManifest,
) -> Result<(), String> {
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
    if let Some(collision) = bool_arg(command, &["collision"])? {
        manifest.collision = collision;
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
    Ok(())
}

fn parse_pair_arg(command: &ParsedCommand, names: &[&str]) -> Result<Option<[f32; 2]>, String> {
    for name in names {
        if let Some(value) = command.structured_arg(name) {
            if let Some(array) = value.as_array().filter(|array| array.len() == 2) {
                let x = array[0].as_f64().unwrap_or(f64::NAN) as f32;
                let z = array[1].as_f64().unwrap_or(f64::NAN) as f32;
                if x.is_finite() && z.is_finite() {
                    return Ok(Some([x, z]));
                }
                return Err(format!("{name} must contain finite numbers."));
            }
        }
        if let Some(text) = command.arg(name) {
            let values: Vec<f32> = text
                .split(',')
                .filter_map(|value| value.trim().parse::<f32>().ok())
                .collect();
            if values.len() == 2 && values.iter().all(|value| value.is_finite()) {
                return Ok(Some([values[0], values[1]]));
            }
        }
    }
    Ok(None)
}

pub(super) fn parse_world_position(
    command: &ParsedCommand,
    size_m: f32,
) -> Result<[f32; 3], String> {
    if let Some(position) = parse_vec3_arg(command, &["position", "origin"])? {
        return Ok(position);
    }
    if let Some([x, z]) = parse_pair_arg(command, &["position", "origin"])? {
        return Ok([x, 0.0, z]);
    }
    let center = -size_m * 0.5;
    Ok([
        f32_arg(command, &["x"])?.unwrap_or(center),
        f32_arg(command, &["y"])?.unwrap_or(0.0),
        f32_arg(command, &["z"])?.unwrap_or(center),
    ])
}

pub(super) fn root_node_name(
    command: &ParsedCommand,
    manifest: &TerrainManifest,
    path: &Path,
) -> String {
    string_arg(command, &["node", "node_name", "root_name"]).unwrap_or_else(|| {
        if !manifest.name.trim().is_empty() {
            manifest.name.clone()
        } else {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("Terrain")
                .to_string()
        }
    })
}

pub(super) fn add_terrain_root_node(
    scene: &mut SceneGraph,
    root_name: &str,
    reference: &str,
    position: [f32; 3],
) -> SceneNodeId {
    let id = scene.add_root(root_name);
    if let Some(node) = scene.get_mut(id) {
        node.is_folder = true;
        node.locked = true;
        node.terrain_root = true;
        node.terrain = Some(raf_core::terrain::TerrainComponent::new(
            raf_core::terrain::TerrainAssetRef::new(reference.to_string()),
        ));
        node.position = glam::Vec3::from_array(position);
        node.source_asset = Some(reference.to_string());
        node.semantic_role = Some("terrain.root".to_string());
    }
    id
}

/// Synchronizes the region child nodes of a Terrain Root with the manifest:
/// stale region nodes are removed and every current region is ensured/updated.
pub(super) fn sync_region_nodes(
    scene: &mut SceneGraph,
    root: SceneNodeId,
    root_uuid: Uuid,
    regions: &[TerrainRegionRecord],
) {
    let wanted: BTreeSet<Uuid> = regions.iter().map(|region| region.uuid).collect();
    let stale: Vec<SceneNodeId> = scene
        .iter()
        .filter_map(|(id, node)| {
            if node.parent != Some(root) {
                return None;
            }
            let component = node.terrain_region?;
            (!wanted.contains(&component.region) || component.root != root_uuid).then_some(id)
        })
        .collect();
    for id in stale {
        scene.remove_node_forced(id);
    }
    for region in regions {
        ensure_region_node(scene, root, root_uuid, region);
    }
}

/// Resolves bake LODs: explicit `lods`/`bake_lods`, then `lod`, then
/// `all_lods`, then a recipe fallback list, finally LOD0.
pub(super) fn resolve_bake_lods(
    command: &ParsedCommand,
    manifest: &TerrainManifest,
    fallback_lods: &[u8],
) -> Result<Vec<u8>, String> {
    if let Some(lods) = parse_lods_list(command, &["lods", "bake_lods"], manifest)? {
        return Ok(lods);
    }
    if let Some(lod) = lod_arg(command)? {
        validate_lod(manifest, lod)?;
        return Ok(vec![lod]);
    }
    if bool_arg(command, &["all_lods"])?.unwrap_or(false) {
        return Ok(all_lods_for(manifest));
    }
    if !fallback_lods.is_empty() {
        let mut lods = Vec::new();
        for &lod in fallback_lods {
            validate_lod(manifest, lod)?;
            if !lods.contains(&lod) {
                lods.push(lod);
            }
        }
        lods.sort_unstable();
        return Ok(lods);
    }
    Ok(vec![0])
}

/// Generates height/layer pages for every region of a validated world through
/// the shared region generator. When `dry_run` is true nothing is written and
/// the manifest is left untouched.
pub(super) fn run_world_bake(
    world: &mut TerrainWorld,
    lods: Vec<u8>,
    include_layers: bool,
    max_pages: Option<usize>,
    dry_run: bool,
) -> Result<PageGenerationReport, String> {
    let targets: Vec<Uuid> = world
        .manifest
        .regions
        .iter()
        .map(|region| region.uuid)
        .collect();
    if targets.is_empty() {
        return Err("Terrain world has no regions to bake.".to_string());
    }
    let options = PageGenerationOptions {
        lods,
        include_layers,
        override_existing: true,
        max_pages,
        dry_run,
    };
    generate_pages_for_regions(world, &targets, None, &options)
}

pub(super) fn bake_summary_json(
    report: Option<&PageGenerationReport>,
    lods: Option<&[u8]>,
) -> Value {
    match report {
        Some(report) => {
            let mut value = report.summary_json();
            if let Some(object) = value.as_object_mut() {
                if let Some(lods) = lods {
                    object.insert("lods".to_string(), json!(lods));
                }
            }
            value
        }
        None => Value::Null,
    }
}

fn bake_top_level(report: Option<&PageGenerationReport>) -> (usize, usize, usize, u64) {
    match report {
        Some(report) => (
            report.height_pages,
            report.layer_pages,
            report.pages(),
            report.bytes(),
        ),
        None => (0, 0, 0, 0),
    }
}

pub(super) fn run_world_create(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let root = open_project(project_root)?;
    let scene_graph = require_scene_mut(scene, "terrain.world.create")?;
    let raw = required_reference(command)?;
    let (reference, path) = resolve_terrain_reference(root, raw)?;
    if let Some(existing) = find_root_for_asset(scene_graph, &reference) {
        return Err(format!(
            "Terrain '{reference}' already has a Terrain Root '{}'. Remove it with terrain.root.remove before recreating it.",
            scene_graph
                .get(existing)
                .map(|node| node.name.as_str())
                .unwrap_or("Terrain Root")
        ));
    }
    let overwrite = bool_arg(command, &["overwrite"])?.unwrap_or(false);
    let exists = path.is_file();
    if exists && !overwrite && !dry_run {
        return Err(format!(
            "Terrain asset '{reference}' already exists; pass overwrite=true to replace it."
        ));
    }
    let recipe = resolve_recipe_arg(root, command)?;
    let mut manifest = TerrainManifest::default();
    if let Some((recipe, _)) = &recipe {
        recipe.apply_manifest(&mut manifest)?;
    }
    manifest.name = string_arg(command, &["name"]).unwrap_or_else(|| {
        path.file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("Terrain")
            .to_string()
    });
    apply_manifest_overrides(command, &mut manifest)?;
    let starter_arg = bool_arg(command, &["starter_palette"])?;
    let recipe_starter = recipe
        .as_ref()
        .is_some_and(|(recipe, _)| recipe.starter_palette);
    let starter_palette = starter_arg.unwrap_or(recipe_starter);
    if starter_palette && manifest.layers.is_empty() {
        apply_starter_layers(&mut manifest);
    }
    let recipe_has_regions = recipe
        .as_ref()
        .is_some_and(|(recipe, _)| !recipe.regions.is_empty());
    let default_region_name =
        string_arg(command, &["region_name"]).unwrap_or_else(|| "Terrain Region".to_string());
    if recipe_has_regions {
        if let Some((recipe, _)) = &recipe {
            recipe.apply_regions(&mut manifest)?;
        }
    } else if let Some(regions) = parse_custom_regions(command, &manifest)? {
        if regions.is_empty() {
            manifest.ensure_default_region(default_region_name);
        } else {
            manifest.regions = regions;
        }
    } else {
        manifest.ensure_default_region(default_region_name);
    }
    manifest.region_model = true;
    manifest.procedural_surface = manifest.is_endless();
    manifest
        .validate()
        .map_err(|error| format!("Invalid terrain manifest: {error}"))?;
    let builder = TerrainPageBuilder::new(manifest.clone())
        .map_err(|error| format!("Invalid terrain manifest: {error}"))?;
    let chunks_per_side = builder.chunks_per_side();
    let max_lod = builder.max_lod();
    let root_name = root_node_name(command, &manifest, &path);
    let position = parse_world_position(command, manifest.size_m)?;
    let recipe_source = recipe.as_ref().map(|(_, source)| source.clone());
    let recipe_bake = recipe
        .as_ref()
        .is_some_and(|(recipe, _)| recipe.bake);
    let explicit_bake = bool_arg(command, &["bake"])?;
    let bake_requested = explicit_bake.unwrap_or(false) || recipe_bake;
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
    let preview_bake_report = if dry_run && bake_requested {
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
    let (height_pages, layer_pages, pages, bytes) = bake_top_level(preview_bake_report.as_ref());
    let preview_root_uuid = Uuid::new_v4();
    let mut data = json!({
        "ok": true,
        "path": reference,
        "dry_run": dry_run,
        "overwritten": exists && overwrite && !dry_run,
        "root_uuid": preview_root_uuid.to_string(),
        "root_name": root_name,
        "position": position,
        "size_m": manifest.size_m,
        "extent": manifest.extent.as_str(),
        "endless": manifest.is_endless(),
        "chunk_size_m": manifest.chunk_size_m,
        "height_resolution_m": manifest.height_resolution_m,
        "chunks_per_side": chunks_per_side,
        "max_lod": max_lod,
        "seed": manifest.seed,
        "generator": manifest.generator,
        "climate": manifest.climate,
        "starter_palette": starter_palette,
        "recipe": recipe_source,
        "region_model": manifest.region_model,
        "procedural_surface": manifest.procedural_surface,
        "region_count": manifest.regions.len(),
        "regions": region_rows(&manifest),
        "bake": bake_summary_json(preview_bake_report.as_ref(), lods.as_deref()),
        "baked": false,
        "height_pages": height_pages,
        "layer_pages": layer_pages,
        "pages": pages,
        "bytes": bytes,
        "lods": lods,
        "undo_token": Value::Null,
        "scene_changed": false,
    });
    if dry_run {
        let mut lines = vec![format!(
            "Would create terrain world '{}' for '{}' ({}x{} chunks, {} LOD, {} region(s), {}, closed={}).",
            root_name,
            reference,
            chunks_per_side,
            chunks_per_side,
            max_lod,
            manifest.regions.len(),
            manifest.extent.as_str(),
            if starter_palette { "starter palette" } else { "no starter palette" }
        )];
        if let Some(report) = &preview_bake_report {
            lines.push(format!(
                "Would bake {} height + {} layer page(s) for LOD(s) {:?}.",
                report.height_pages,
                report.layer_pages,
                lods.as_deref().unwrap_or(&[])
            ));
        }
        lines.push("Dry run: no manifest, pages, starter materials or scene nodes were written.".to_string());
        return Ok(CommandOutput::info(command.name.clone(), lines, data));
    }
    let before_manifest = if exists {
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("Cannot read existing terrain asset '{reference}': {error}"))?;
        String::from_utf8(bytes)
            .map_err(|_| format!("Existing terrain asset '{reference}' is not valid UTF-8."))?
    } else {
        String::new()
    };
    let before_scene = (*scene_graph).clone();
    let manifest_text = manifest_string(&manifest)?;
    if starter_palette {
        raf_assets::terrain::surface_palette::install_starter_surfaces(root)?;
    }
    let original_bytes = if exists {
        Some(before_manifest.as_bytes().to_vec())
    } else {
        None
    };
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
        let result = run_world_bake(
            &mut world,
            lods.clone().unwrap_or_else(|| vec![0]),
            include_layers,
            max_pages,
            false,
        );
        match result {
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
    let root_id = add_terrain_root_node(scene_graph, &root_name, &reference, position);
    let root_uuid = scene_graph
        .get(root_id)
        .map(|node| node.uuid)
        .unwrap_or_else(Uuid::new_v4);
    let regions = world.manifest.regions.clone();
    sync_region_nodes(scene_graph, root_id, root_uuid, &regions);
    let after_manifest = manifest_string(&world.manifest)?;
    let after_scene = (*scene_graph).clone();
    let scene_changed = before_scene.document_revision() != after_scene.document_revision();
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
        "terrain.world.create",
    );
    let (height_pages, layer_pages, pages, bytes) = bake_top_level(bake_report.as_ref());
    data["root_uuid"] = json!(root_uuid.to_string());
    data["bake"] = bake_summary_json(bake_report.as_ref(), lods.as_deref());
    data["baked"] = json!(bake_report.is_some());
    data["height_pages"] = json!(height_pages);
    data["layer_pages"] = json!(layer_pages);
    data["pages"] = json!(pages);
    data["bytes"] = json!(bytes);
    data["regions"] = json!(region_rows(&world.manifest));
    data["region_count"] = json!(world.manifest.regions.len());
    data["undo_token"] = json!(token);
    data["scene_changed"] = json!(scene_changed);
    let mut lines = vec![format!(
        "Created terrain world '{}' for '{}' ({}x{} chunks, {} LOD, {} region(s), {}).",
        root_name,
        reference,
        chunks_per_side,
        chunks_per_side,
        max_lod,
        world.manifest.regions.len(),
        world.manifest.extent.as_str()
    )];
    if let Some(report) = &bake_report {
        lines.push(format!(
            "Baked {} height + {} layer page(s) for LOD(s) {:?}.",
            report.height_pages,
            report.layer_pages,
            lods.as_deref().unwrap_or(&[])
        ));
    } else {
        lines.push("Regions own no pages until sculpted, painted, generated or baked.".to_string());
    }
    Ok(CommandOutput::changed(command.name.clone(), lines, data))
}

pub(super) fn run_world_resize(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let before_scene = scene.as_deref().cloned();
    let has_region_pages = world.manifest.all_region_pages().next().is_some();
    let has_page_files = chunks_dir_has_page_files(&world.manifest_path);
    let virgin_regions = world.manifest.regions.is_empty()
        || world
            .manifest
            .regions
            .iter()
            .all(|region| region.is_default && region.pages.is_empty());
    if has_region_pages || has_page_files || !virgin_regions {
        return Err(
            "terrain.world.resize only resizes a virgin terrain world; this world already has authored regions or terrain pages. Clear edits first or create a new terrain world."
                .to_string(),
        );
    }
    let previous_size_m = world.manifest.size_m;
    let previous_extent = world.manifest.extent;
    let size_arg = f32_arg(command, &["size", "size_m"])?;
    let extent_arg = parse_extent(command)?;
    if size_arg.is_none() && extent_arg.is_none() {
        return Err("terrain.world.resize needs size/size_m or extent.".to_string());
    }
    if let Some(size) = size_arg {
        world.manifest.size_m = size;
    }
    if let Some(extent) = extent_arg {
        world.manifest.extent = extent;
    }
    world.manifest.region_model = true;
    // Size and extent are authoring limits only. A virgin resize never
    // generates pages or turns on a procedural surface.
    world.manifest.procedural_surface = false;
    if world.manifest.regions.is_empty() {
        world.manifest.ensure_default_region("Terrain Region");
    } else {
        let size_m = world.manifest.size_m;
        for region in &mut world.manifest.regions {
            if region.is_default {
                region.bounds = TerrainRegionBounds::new(0.0, 0.0, size_m, size_m);
                region.shape = TerrainRegionShape::Rect;
            }
        }
    }
    world
        .manifest
        .validate()
        .map_err(|error| format!("Invalid terrain resize: {error}"))?;
    let root_position = [
        -world.manifest.size_m * 0.5,
        0.0,
        -world.manifest.size_m * 0.5,
    ];
    if dry_run {
        let data = json!({
            "ok": true,
            "dry_run": true,
            "path": world.reference,
            "previous_size_m": previous_size_m,
            "previous_extent": previous_extent.as_str(),
            "size_m": world.manifest.size_m,
            "extent": world.manifest.extent.as_str(),
            "endless": world.manifest.is_endless(),
            "procedural_surface": world.manifest.procedural_surface,
            "region_model": world.manifest.region_model,
            "root_uuid": world.root_uuid.map(|uuid| uuid.to_string()),
            "root_position": root_position,
            "regions": region_rows(&world.manifest),
            "undo_token": Value::Null,
            "scene_changed": false,
        });
        return Ok(CommandOutput::info(
            command.name.clone(),
            vec![format!(
                "Would resize terrain '{}' from {} m ({}) to {} m ({}).",
                world.reference,
                previous_size_m,
                previous_extent.as_str(),
                world.manifest.size_m,
                world.manifest.extent.as_str()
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
        if let Some(node) = scene_graph.get_mut(root_id) {
            node.position = glam::Vec3::from_array(root_position);
        }
        let regions = world.manifest.regions.clone();
        sync_region_nodes(scene_graph, root_id, root_uuid, &regions);
        scene_changed = true;
    }
    let after_scene = scene.as_deref().cloned();
    let token = record_operation_token(
        &world,
        &before_manifest,
        &after_manifest,
        before_scene,
        after_scene,
        Vec::new(),
        "terrain.world.resize",
    );
    let data = json!({
        "ok": true,
        "dry_run": false,
        "path": world.reference,
        "previous_size_m": previous_size_m,
        "previous_extent": previous_extent.as_str(),
        "size_m": world.manifest.size_m,
        "extent": world.manifest.extent.as_str(),
        "endless": world.manifest.is_endless(),
        "procedural_surface": world.manifest.procedural_surface,
        "region_model": world.manifest.region_model,
        "root_uuid": world.root_uuid.map(|uuid| uuid.to_string()),
        "root_position": root_position,
        "regions": region_rows(&world.manifest),
        "undo_token": token,
        "scene_changed": scene_changed,
    });
    Ok(CommandOutput::changed(
        command.name.clone(),
        vec![format!(
            "Resized terrain '{}' from {} m ({}) to {} m ({}).",
            world.reference,
            previous_size_m,
            previous_extent.as_str(),
            world.manifest.size_m,
            world.manifest.extent.as_str()
        )],
        data,
    ))
}
