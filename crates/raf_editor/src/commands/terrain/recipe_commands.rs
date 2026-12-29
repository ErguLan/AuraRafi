use super::*;

fn recipe_ref_from_command(
    root: &Path,
    command: &ParsedCommand,
    action: &str,
) -> Result<Option<(TerrainRecipe, String)>, String> {
    let save_as_present = ["save_as", "as"].iter().any(|name| {
        command.structured_arg(name).is_some()
            || command.arg(name).is_some_and(|value| !value.trim().is_empty())
    });
    for name in ["recipe", "recipe_id", "id", "name"] {
        if let Some(value) = command.structured_arg(name) {
            if value.is_null() {
                continue;
            }
            if name == "name" && action == "save" && save_as_present && value.is_string() {
                continue;
            }
            if let Some(resolved) = resolve_recipe_value(root, value, name)? {
                return Ok(Some(resolved));
            }
        }
        if let Some(text) = command.arg(name) {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            if name == "name" && action == "save" && !trimmed.starts_with('{') {
                continue;
            }
            return resolve_recipe_text(root, trimmed).map(Some);
        }
    }
    Ok(None)
}

fn recipe_slug(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Recipe name must not be empty.".to_string());
    }
    if trimmed.contains("..") || trimmed.contains('/') || trimmed.contains('\\') || trimmed.starts_with('.') {
        return Err(format!(
            "Invalid recipe name '{raw}': paths, dots and traversal are not allowed."
        ));
    }
    let mut slug = String::new();
    let mut last_separator = false;
    for character in trimmed.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
            last_separator = false;
        } else if character == '_' || character == '-' {
            if slug.is_empty() {
                return Err(format!(
                    "Invalid recipe name '{raw}': name must start with a letter or digit."
                ));
            }
            if !last_separator {
                slug.push(character);
                last_separator = true;
            }
        } else if character.is_whitespace() {
            if !slug.is_empty() && !last_separator {
                slug.push('_');
                last_separator = true;
            }
        } else {
            return Err(format!(
                "Invalid recipe name '{raw}': use lowercase letters, digits, '_' or '-'."
            ));
        }
    }
    let slug = slug
        .trim_end_matches(|character| character == '_' || character == '-')
        .to_string();
    if slug.is_empty() {
        return Err(format!("Invalid recipe name '{raw}': resulting name is empty."));
    }
    if slug.len() > 128 {
        return Err("Recipe name exceeds 128 characters.".to_string());
    }
    Ok(slug)
}

fn recipe_region_preview(recipe: &TerrainRecipe, size_m: f32) -> Result<Vec<Value>, String> {
    let mut rows = Vec::with_capacity(recipe.regions.len());
    for (index, region) in recipe.regions.iter().enumerate() {
        let bounds = if let Some(bounds) = region.bounds {
            bounds
        } else if let Some(fraction) = region.bounds_fraction {
            TerrainRegionBounds::new(
                fraction[0] * size_m,
                fraction[1] * size_m,
                fraction[2] * size_m,
                fraction[3] * size_m,
            )
        } else {
            return Err(format!(
                "Recipe region {index} '{}' has no bounds.",
                region.name
            ));
        };
        rows.push(json!({
            "name": region.name,
            "ordinal": index,
            "bounds": [bounds.min_x, bounds.min_z, bounds.max_x, bounds.max_z],
            "bounds_fraction": region.bounds_fraction,
            "seed": region.seed,
            "generator": region.generator,
            "has_generator": region.generator.is_some(),
            "climate": region.climate,
            "has_climate": region.climate.is_some(),
            "layers": region.layers.as_ref().map_or(0, Vec::len),
            "shape": region.shape,
        }));
    }
    Ok(rows)
}

fn list_recipes(root: &Path) -> Result<CommandOutput, String> {
    let mut rows = Vec::new();
    let builtin = builtin_recipes();
    let builtin_count = builtin.len();
    for recipe in builtin {
        let source = recipe.name.clone();
        let mut row = recipe_summary_json(&recipe, &source);
        if let Some(object) = row.as_object_mut() {
            object.insert("path".to_string(), Value::Null);
        }
        rows.push(row);
    }
    let mut warnings = Vec::new();
    let recipes_dir = root.join("assets").join("terrain").join("recipes");
    let mut files = Vec::new();
    if recipes_dir.is_dir() {
        if let Ok(entries) = std::fs::read_dir(&recipes_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if !file_type.is_file() {
                    continue;
                }
                if path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
                {
                    files.push(path);
                }
            }
        }
        files.sort();
    }
    let mut project_count = 0usize;
    for path in files {
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let reference = format!("terrain/recipes/{file_name}");
        match std::fs::read_to_string(&path) {
            Ok(raw) => match TerrainRecipe::from_json_str(&raw) {
                Ok(recipe) => {
                    let mut row = recipe_summary_json(&recipe, &reference);
                    if let Some(object) = row.as_object_mut() {
                        object.insert("path".to_string(), json!(reference));
                    }
                    rows.push(row);
                    project_count += 1;
                }
                Err(error) => warnings.push(format!("Skipped recipe '{reference}': {error}")),
            },
            Err(error) => warnings.push(format!("Cannot read recipe '{reference}': {error}")),
        }
    }
    let data = json!({
        "ok": true,
        "action": "list",
        "recipes": rows,
        "count": rows.len(),
        "builtin_count": builtin_count,
        "project_count": project_count,
        "warnings": warnings.clone(),
        "scene_changed": false,
    });
    let mut lines = vec![format!(
        "Found {} terrain recipe(s): {} built-in, {} project recipe(s).",
        data["count"].as_u64().unwrap_or(0),
        builtin_count,
        project_count
    )];
    for row in data["recipes"].as_array().into_iter().flatten() {
        let id = row["id"].as_str().unwrap_or("?");
        let source = row["source"].as_str().unwrap_or("?");
        let region_count = row["region_count"].as_u64().unwrap_or(0);
        lines.push(format!(
            "  {id} [{source}] - {region_count} region(s), {}",
            row["extent"].as_str().unwrap_or("bounded")
        ));
    }
    lines.extend(warnings.iter().cloned());
    Ok(CommandOutput::info("terrain.recipe", lines, data))
}

fn inspect_recipe(
    command: &ParsedCommand,
    recipe: &TerrainRecipe,
    source: &str,
) -> Result<CommandOutput, String> {
    let recipe_json = recipe.to_json_string_pretty()?;
    let projected = serde_json::to_value(recipe)
        .map_err(|error| format!("Cannot serialize recipe: {error}"))?;
    let summary = recipe_summary_json(recipe, source);
    let size_m = recipe.size_m.unwrap_or(512.0);
    let regions = recipe_region_preview(recipe, size_m)?;
    let builtin = !source.contains('/')
        && !source.contains('\\')
        && builtin_recipe(source).is_some();
    let extent = recipe
        .extent
        .map(TerrainWorldExtent::as_str)
        .unwrap_or("bounded");
    let generator_kind = recipe.generator.map(|generator| match generator.kind {
        raf_core::terrain::TerrainNoiseKind::Fbm => "fbm",
        raf_core::terrain::TerrainNoiseKind::RidgedFbm => "ridged_fbm",
    });
    let data = json!({
        "ok": true,
        "action": "inspect",
        "id": recipe.name,
        "name": recipe.name,
        "label": recipe.label,
        "description": recipe.description,
        "source": source,
        "builtin": builtin,
        "extent": extent,
        "generator_kind": generator_kind,
        "region_count": recipe.regions.len(),
        "bake": recipe.bake,
        "bake_lods": recipe.bake_lods,
        "recipe": projected,
        "summary": summary,
        "recipe_json": recipe_json.clone(),
        "json": recipe_json.clone(),
        "recipe_text": recipe_json,
        "regions": regions.clone(),
        "regions_preview": regions,
        "scene_changed": false,
    });
    Ok(CommandOutput::info(
        command.name.clone(),
        vec![
            format!(
                "Recipe '{}' ({}) - {} region(s), {}",
                recipe.name,
                source,
                recipe.regions.len(),
                recipe.extent.map(TerrainWorldExtent::as_str).unwrap_or("bounded")
            ),
            recipe.description.clone(),
        ],
        data,
    ))
}

fn save_recipe(
    root: &Path,
    command: &ParsedCommand,
    recipe: &TerrainRecipe,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let raw_name = string_arg(command, &["save_as", "as", "name"])
        .or_else(|| {
            if recipe.name.trim().is_empty() {
                None
            } else {
                Some(recipe.name.clone())
            }
        })
        .ok_or_else(|| "terrain.recipe action=save requires a recipe name.".to_string())?;
    let slug = recipe_slug(&raw_name)?;
    let reference = format!("terrain/recipes/{slug}.json");
    let normalized = asset_paths::normalize_reference(&reference)
        .map_err(|error| format!("Invalid recipe path '{reference}': {error}"))?;
    let path = asset_paths::join_normalized(&root.join("assets"), &normalized);
    let overwrite = bool_arg(command, &["overwrite"])?.unwrap_or(false);
    let exists = path.is_file();
    if exists && !overwrite && !dry_run {
        return Err(format!(
            "Terrain recipe '{reference}' already exists; pass overwrite=true to replace it."
        ));
    }
    let mut saved = recipe.clone();
    saved.name = slug.clone();
    if saved.label.trim().is_empty() {
        saved.label = slug.clone();
    }
    saved.validate()?;
    let text = saved.to_json_string_pretty()?;
    let data = json!({
        "ok": true,
        "action": "save",
        "dry_run": dry_run,
        "path": normalized,
        "slug": slug,
        "overwritten": exists && overwrite && !dry_run,
        "recipe": recipe_summary_json(&saved, &normalized),
        "recipe_json": text.clone(),
        "scene_changed": false,
    });
    if dry_run {
        return Ok(CommandOutput::info(
            command.name.clone(),
            vec![format!(
                "Would save terrain recipe '{}' to '{}'.",
                slug, normalized
            )],
            data,
        ));
    }
    asset_paths::write_atomic(&path, text.as_bytes())
        .map_err(|error| format!("Cannot write terrain recipe '{normalized}': {error}"))?;
    Ok(CommandOutput::changed(
        command.name.clone(),
        vec![format!(
            "Saved terrain recipe '{}' to '{}'.",
            slug, normalized
        )],
        data,
    ))
}

fn apply_recipe_data(
    reference: &str,
    recipe: &TerrainRecipe,
    source: &str,
    dry_run: bool,
    created: bool,
    updated: bool,
    manifest: &TerrainManifest,
    lods: Option<&[u8]>,
    bake_report: Option<&PageGenerationReport>,
    cleared_pages: usize,
    cleared_page_files: usize,
    undo_token: Option<String>,
    scene_changed: bool,
) -> Value {
    let (height_pages, layer_pages, pages, bytes) = match bake_report {
        Some(report) => (
            report.height_pages,
            report.layer_pages,
            report.pages(),
            report.bytes(),
        ),
        None => (0, 0, 0, 0),
    };
    json!({
        "ok": true,
        "action": "apply",
        "dry_run": dry_run,
        "path": reference,
        "recipe": recipe_summary_json(recipe, source),
        "source": source,
        "created": created,
        "updated": updated,
        "size_m": manifest.size_m,
        "extent": manifest.extent.as_str(),
        "endless": manifest.is_endless(),
        "procedural_surface": manifest.procedural_surface,
        "region_model": manifest.region_model,
        "region_count": manifest.regions.len(),
        "regions": region_rows(manifest),
        "baked": bake_report.is_some() && !dry_run,
        "bake": bake_summary_json(bake_report, lods),
        "lods": lods,
        "height_pages": height_pages,
        "layer_pages": layer_pages,
        "pages": pages,
        "bytes": bytes,
        "cleared_pages": cleared_pages,
        "cleared_page_files": cleared_page_files,
        "undo_token": undo_token,
        "scene_changed": scene_changed,
    })
}

pub(super) fn run_recipe(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let root = open_project(project_root)?;
    let recipe_present = ["recipe", "recipe_id", "id", "name"].iter().any(|name| {
        command.structured_arg(name).is_some()
            || command
                .arg(name)
                .is_some_and(|value| !value.trim().is_empty())
    });
    let action = string_arg(command, &["action"])
        .map(|value| value.to_ascii_lowercase())
        .unwrap_or_else(|| {
            if recipe_present {
                "inspect".to_string()
            } else {
                "list".to_string()
            }
        });
    match action.as_str() {
        "list" => list_recipes(root),
        "inspect" => {
            let (recipe, source) = recipe_ref_from_command(root, command, "inspect")?
                .ok_or_else(|| {
                    "terrain.recipe action=inspect requires recipe=<id|path|json> or name=<id>."
                        .to_string()
                })?;
            inspect_recipe(command, &recipe, &source)
        }
        "save" => {
            let (recipe, _) = recipe_ref_from_command(root, command, "save")?.ok_or_else(|| {
                "terrain.recipe action=save requires recipe=<id|path|json>.".to_string()
            })?;
            save_recipe(root, command, &recipe, dry_run)
        }
        "apply" => {
            let (recipe, source) = recipe_ref_from_command(root, command, "apply")?
                .ok_or_else(|| {
                    "terrain.recipe action=apply requires recipe=<id|path|json> or name=<id>."
                        .to_string()
                })?;
            apply_recipe(root, command, scene, dry_run, &recipe, &source)
        }
        other => Err(format!(
            "Unknown terrain.recipe action '{other}'. Use list, inspect, save or apply."
        )),
    }
}

fn apply_recipe(
    root: &Path,
    command: &ParsedCommand,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
    recipe: &TerrainRecipe,
    source: &str,
) -> Result<CommandOutput, String> {
    let explicit_ref = asset_reference_arg(command).map(str::to_string);
    let (reference, manifest_path, mut root_id) = if let Some(raw) = explicit_ref {
        let (reference, path) = resolve_terrain_reference(root, &raw)?;
        let root_id = scene
            .as_deref()
            .and_then(|scene_graph| find_root_for_asset(scene_graph, &reference));
        (reference, path, root_id)
    } else {
        let scene_ref = scene.as_deref().ok_or_else(|| {
            "terrain.recipe action=apply needs path=<terrain/file.rterrain> or a live Terrain Root."
                .to_string()
        })?;
        let (id, node) = find_scene_terrain_root(scene_ref, command)?;
        let raw = node
            .terrain
            .as_ref()
            .expect("terrain root")
            .asset
            .path
            .clone();
        let (reference, path) = resolve_terrain_reference(root, &raw)?;
        (reference, path, Some(id))
    };
    let exists = manifest_path.is_file();
    let starter_arg = bool_arg(command, &["starter_palette"])?;
    let install_surfaces = recipe.starter_palette || starter_arg.unwrap_or(false);
    let include_layers = bool_arg(command, &["layers", "include_layers"])?.unwrap_or(true);
    let max_pages = usize_arg(command, &["max_pages"])?.map(|value| value.max(1));
    let bake_requested = bool_arg(command, &["bake"])?.unwrap_or(false) || recipe.bake;

    if !exists {
        let create = bool_arg(command, &["create"])?.unwrap_or(true);
        if !create {
            return Err(format!(
                "Terrain asset '{reference}' does not exist; pass create=true to create it from recipe '{}'.",
                recipe.name
            ));
        }
        let scene_graph = require_scene_mut(scene, "terrain.recipe action=apply")?;
        if let Some(existing) = find_root_for_asset(scene_graph, &reference) {
            return Err(format!(
                "Terrain '{reference}' already has a Terrain Root '{}'. Remove it with terrain.root.remove before recreating it.",
                scene_graph
                    .get(existing)
                    .map(|node| node.name.as_str())
                    .unwrap_or("Terrain Root")
            ));
        }
        let mut manifest = TerrainManifest::default();
        recipe.apply_manifest(&mut manifest)?;
        manifest.name = string_arg(command, &["name"]).unwrap_or_else(|| {
            if !recipe.name.trim().is_empty() {
                recipe.name.clone()
            } else {
                manifest_path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("Terrain")
                    .to_string()
            }
        });
        apply_manifest_overrides(command, &mut manifest)?;
        if starter_arg.unwrap_or(recipe.starter_palette) && manifest.layers.is_empty() {
            apply_starter_layers(&mut manifest);
        }
        manifest.region_model = true;
        manifest.procedural_surface = manifest.is_endless();
        validate_recipe_for_world(recipe, &manifest)?;
        recipe.apply_regions(&mut manifest)?;
        manifest.region_model = true;
        manifest.procedural_surface = manifest.is_endless();
        manifest
            .validate()
            .map_err(|error| format!("Invalid terrain recipe world: {error}"))?;
        TerrainPageBuilder::new(manifest.clone())
            .map_err(|error| format!("Invalid terrain manifest: {error}"))?;
        let root_name = root_node_name(command, &manifest, &manifest_path);
        let position = parse_world_position(command, manifest.size_m)?;
        let lods = if bake_requested {
            Some(resolve_bake_lods(
                command,
                &manifest,
                recipe.bake_lods.as_slice(),
            )?)
        } else {
            None
        };
        if dry_run {
            let preview_bake = if bake_requested {
                let mut preview_world = TerrainWorld {
                    reference: reference.clone(),
                    manifest_path: manifest_path.clone(),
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
            let data = apply_recipe_data(
                &reference,
                recipe,
                source,
                true,
                true,
                false,
                &manifest,
                lods.as_deref(),
                preview_bake.as_ref(),
                0,
                0,
                None,
                false,
            );
            let mut data = data;
            if let Some(object) = data.as_object_mut() {
                object.insert("root_uuid".to_string(), json!(Uuid::new_v4().to_string()));
                object.insert("root_name".to_string(), json!(root_name));
                object.insert("position".to_string(), json!(position));
            }
            return Ok(CommandOutput::info(
                command.name.clone(),
                vec![
                    format!(
                        "Would create terrain world '{}' from recipe '{}' at '{}' ({} region(s)).",
                        root_name,
                        recipe.name,
                        reference,
                        manifest.regions.len()
                    ),
                    "Dry run: no manifest, pages, starter materials or scene nodes were written."
                        .to_string(),
                ],
                data,
            ));
        }
        let before_scene = (*scene_graph).clone();
        let manifest_text = manifest_string(&manifest)?;
        if install_surfaces {
            raf_assets::terrain::surface_palette::install_starter_surfaces(root)?;
        }
        asset_paths::write_atomic(&manifest_path, manifest_text.as_bytes())
            .map_err(|error| format!("Cannot write terrain asset '{reference}': {error}"))?;
        stroke::note_manifest_saved(&manifest_path, manifest_text.clone());
        let mut world = TerrainWorld {
            reference: reference.clone(),
            manifest_path: manifest_path.clone(),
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
                            let _ = std::fs::remove_file(&manifest_path);
                            return Err(error);
                        }
                    }
                    Some(report)
                }
                Err(error) => {
                    let _ = std::fs::remove_file(&manifest_path);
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
        let root_node_id = add_terrain_root_node(scene_graph, &root_name, &reference, position);
        let root_uuid = scene_graph
            .get(root_node_id)
            .map(|node| node.uuid)
            .unwrap_or_else(Uuid::new_v4);
        let regions = world.manifest.regions.clone();
        sync_region_nodes(scene_graph, root_node_id, root_uuid, &regions);
        let after_manifest = manifest_string(&world.manifest)?;
        let after_scene = (*scene_graph).clone();
        let scene_changed = before_scene.document_revision() != after_scene.document_revision();
        let token = record_operation_token(
            &world,
            manifest_text.as_str(),
            &after_manifest,
            Some(before_scene),
            Some(after_scene),
            page_deltas,
            "terrain.recipe",
        );
        let data = apply_recipe_data(
            &reference,
            recipe,
            source,
            false,
            true,
            false,
            &world.manifest,
            lods.as_deref(),
            bake_report.as_ref(),
            0,
            0,
            token.clone(),
            scene_changed,
        );
        let mut data = data;
        if let Some(object) = data.as_object_mut() {
            object.insert("root_uuid".to_string(), json!(root_uuid.to_string()));
            object.insert("root_name".to_string(), json!(root_name));
            object.insert("position".to_string(), json!(position));
            object.insert("baked".to_string(), json!(bake_report.is_some()));
        }
        let mut lines = vec![format!(
            "Created terrain world '{}' from recipe '{}' at '{}' ({} region(s)).",
            root_name,
            recipe.name,
            reference,
            world.manifest.regions.len()
        )];
        if let Some(report) = &bake_report {
            lines.push(format!(
                "Baked {} height + {} layer page(s).",
                report.height_pages, report.layer_pages
            ));
        }
        return Ok(CommandOutput::changed(command.name.clone(), lines, data));
    }

    let old_manifest = load_manifest_with_overlay(&manifest_path, &reference)?;
    let before_manifest = std::fs::read_to_string(&manifest_path)
        .unwrap_or(manifest_string(&old_manifest)?);
    let before_scene = scene.as_deref().cloned();
    let has_page_records = old_manifest.all_region_pages().next().is_some();
    let old_page_record_count = old_manifest.all_region_pages().count();
    let has_page_files = chunks_dir_has_page_files(&manifest_path);
    let clear_pages = bool_arg(command, &["clear_pages"])?.unwrap_or(false);
    if (has_page_records || has_page_files) && !clear_pages {
        return Err(format!(
            "Terrain '{reference}' already has authored pages or page files; pass clear_pages=true to replace them with recipe '{}'.",
            recipe.name
        ));
    }
    let mut clear_deltas = Vec::new();
    if clear_pages && (has_page_records || has_page_files) {
        let mut cleared_manifest = old_manifest.clone();
        clear_deltas = collect_and_clear_all_pages(&mut cleared_manifest, &manifest_path)?;
    }
    let cleared_page_files = clear_deltas.len();
    let mut manifest = old_manifest.clone();
    recipe.apply_manifest(&mut manifest)?;
    apply_manifest_overrides(command, &mut manifest)?;
    if starter_arg.unwrap_or(recipe.starter_palette) && manifest.layers.is_empty() {
        apply_starter_layers(&mut manifest);
    }
    manifest.region_model = true;
    manifest.procedural_surface = manifest.is_endless();
    validate_recipe_for_world(recipe, &manifest)?;
    recipe.apply_regions(&mut manifest)?;
    manifest.region_model = true;
    manifest.procedural_surface = manifest.is_endless();
    manifest
        .validate()
        .map_err(|error| format!("Invalid terrain recipe world: {error}"))?;
    TerrainPageBuilder::new(manifest.clone())
        .map_err(|error| format!("Invalid terrain manifest: {error}"))?;
    let lods = if bake_requested {
        Some(resolve_bake_lods(
            command,
            &manifest,
            recipe.bake_lods.as_slice(),
        )?)
    } else {
        None
    };
    if let Some(scene_graph) = scene.as_deref() {
        if root_id.is_none() {
            root_id = find_root_for_asset(scene_graph, &reference);
        }
    }
    let root_uuid = root_id.and_then(|id| {
        scene
            .as_deref()
            .and_then(|scene_graph| scene_graph.get(id))
            .map(|node| node.uuid)
    });
    let mut world = TerrainWorld {
        reference: reference.clone(),
        manifest_path: manifest_path.clone(),
        manifest,
        root: root_id,
        root_uuid,
    };
    if dry_run {
        let preview_bake = if bake_requested {
            let mut preview_world = TerrainWorld {
                reference: world.reference.clone(),
                manifest_path: world.manifest_path.clone(),
                manifest: world.manifest.clone(),
                root: world.root,
                root_uuid: world.root_uuid,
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
        let data = apply_recipe_data(
            &reference,
            recipe,
            source,
            true,
            false,
            true,
            &world.manifest,
            lods.as_deref(),
            preview_bake.as_ref(),
            old_page_record_count,
            cleared_page_files,
            None,
            false,
        );
        return Ok(CommandOutput::info(
            command.name.clone(),
            vec![
                format!(
                    "Would apply recipe '{}' to terrain '{}' ({} region(s)).",
                    recipe.name, reference, world.manifest.regions.len()
                ),
                "Dry run: no manifest, pages or scene nodes were written.".to_string(),
            ],
            data,
        ));
    }
    if install_surfaces {
        raf_assets::terrain::surface_palette::install_starter_surfaces(root)?;
    }
    let mut after_manifest = world.save()?;
    let mut bake_report = None;
    if bake_requested {
        match run_world_bake(
            &mut world,
            lods.clone().unwrap_or_else(|| vec![0]),
            include_layers,
            max_pages,
            false,
        ) {
            Ok(report) => {
                if report.manifest_changed {
                    match world.save() {
                        Ok(text) => after_manifest = text,
                        Err(error) => {
                            let _ = asset_paths::write_atomic(&manifest_path, before_manifest.as_bytes());
                            return Err(error);
                        }
                    }
                }
                bake_report = Some(report);
            }
            Err(error) => {
                let _ = asset_paths::write_atomic(&manifest_path, before_manifest.as_bytes());
                stroke::note_manifest_saved(&manifest_path, before_manifest.clone());
                return Err(error);
            }
        }
    }
    let mut all_deltas = clear_deltas;
    if let Some(report) = &bake_report {
        all_deltas.extend(report.page_deltas.iter().cloned());
    }
    let page_deltas = merge_page_deltas(all_deltas);
    delete_delta_files(&page_deltas)?;
    if !page_deltas.is_empty() || has_page_records || old_page_record_count > 0 {
        stroke::forget_pages(&world.manifest_path);
    }
    let mut scene_changed = false;
    if let (Some(scene_graph), Some(root_node)) = (scene.as_deref_mut(), world.root) {
        let root_uuid = world
            .root_uuid
            .or_else(|| scene_graph.get(root_node).map(|node| node.uuid))
            .unwrap_or_else(Uuid::nil);
        let regions = world.manifest.regions.clone();
        sync_region_nodes(scene_graph, root_node, root_uuid, &regions);
        scene_changed = before_scene
            .as_ref()
            .map(|before| before.document_revision() != scene_graph.document_revision())
            .unwrap_or(true);
    }
    let after_scene = scene.as_deref().cloned();
    let token = if !page_deltas.is_empty() || before_manifest != after_manifest || scene_changed {
        record_operation_token(
            &world,
            &before_manifest,
            &after_manifest,
            before_scene,
            after_scene,
            page_deltas,
            "terrain.recipe",
        )
    } else {
        None
    };
    let changed = before_manifest != after_manifest || scene_changed;
    let data = apply_recipe_data(
        &reference,
        recipe,
        source,
        false,
        false,
        true,
        &world.manifest,
        lods.as_deref(),
        bake_report.as_ref(),
        old_page_record_count,
        cleared_page_files,
        token,
        scene_changed,
    );
    let mut lines = vec![format!(
        "Applied recipe '{}' to terrain '{}' ({} region(s)).",
        recipe.name,
        reference,
        world.manifest.regions.len()
    )];
    if let Some(report) = &bake_report {
        lines.push(format!(
            "Baked {} height + {} layer page(s).",
            report.height_pages, report.layer_pages
        ));
    }
    if old_page_record_count > 0 || cleared_page_files > 0 {
        lines.push(format!(
            "Replaced {} page record(s) and {} page file(s).",
            old_page_record_count, cleared_page_files
        ));
    }
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        lines,
        data,
        changed,
    ))
}
