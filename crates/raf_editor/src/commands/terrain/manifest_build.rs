use super::*;

pub(super) fn parse_extent(command: &ParsedCommand) -> Result<Option<TerrainWorldExtent>, String> {
    let Some(raw) = string_arg(command, &["extent", "world_extent"]) else {
        return Ok(None);
    };
    TerrainWorldExtent::parse(&raw)
        .map(Some)
        .ok_or_else(|| format!("Unknown terrain extent '{raw}'. Use bounded or endless."))
}

pub(super) fn parse_generator(
    command: &ParsedCommand,
) -> Result<Option<TerrainGeneratorParams>, String> {
    let Some(value) = json_value_arg(command, &["generator", "generator_params"])? else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let generator: TerrainGeneratorParams = serde_json::from_value(value)
        .map_err(|error| format!("Invalid generator object: {error}"))?;
    generator
        .validate()
        .map_err(|error| format!("Invalid generator object: {error}"))?;
    Ok(Some(generator))
}

pub(super) fn parse_climate(command: &ParsedCommand) -> Result<Option<TerrainClimate>, String> {
    let Some(value) = json_value_arg(command, &["climate"])? else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let climate: TerrainClimate =
        serde_json::from_value(value).map_err(|error| format!("Invalid climate object: {error}"))?;
    climate
        .validate()
        .map_err(|error| format!("Invalid climate object: {error}"))?;
    Ok(Some(climate))
}

fn parse_clearable_text(text: &str) -> Result<Option<Option<&str>>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "none" || lower == "inherit" || lower == "null" {
        return Ok(Some(None));
    }
    if lower == "default" {
        return Ok(Some(None));
    }
    if trimmed.starts_with('{') {
        return Ok(Some(Some(trimmed)));
    }
    Ok(None)
}

pub(super) fn parse_generator_update(
    command: &ParsedCommand,
) -> Result<Option<Option<TerrainGeneratorParams>>, String> {
    for name in ["generator", "generator_params"] {
        if let Some(value) = command.structured_arg(name) {
            if value.is_null() {
                return Ok(Some(None));
            }
            if let Some(text) = value.as_str() {
                match parse_clearable_text(text)? {
                    Some(None) => return Ok(Some(None)),
                    Some(Some(json_text)) => {
                        let generator: TerrainGeneratorParams = serde_json::from_str(json_text)
                            .map_err(|error| format!("Invalid generator object: {error}"))?;
                        generator
                            .validate()
                            .map_err(|error| format!("Invalid generator object: {error}"))?;
                        return Ok(Some(Some(generator)));
                    }
                    None => {
                        if text.trim().is_empty() {
                            continue;
                        }
                        return Err(format!(
                            "{name} must be a JSON generator object, null, 'none' or 'inherit'."
                        ));
                    }
                }
            }
            let generator: TerrainGeneratorParams = serde_json::from_value(value.clone())
                .map_err(|error| format!("Invalid generator object: {error}"))?;
            generator
                .validate()
                .map_err(|error| format!("Invalid generator object: {error}"))?;
            return Ok(Some(Some(generator)));
        }
        if let Some(text) = command.arg(name) {
            match parse_clearable_text(text)? {
                Some(None) => return Ok(Some(None)),
                Some(Some(json_text)) => {
                    let generator: TerrainGeneratorParams = serde_json::from_str(json_text)
                        .map_err(|error| format!("Invalid generator object: {error}"))?;
                    generator
                        .validate()
                        .map_err(|error| format!("Invalid generator object: {error}"))?;
                    return Ok(Some(Some(generator)));
                }
                None => {
                    if text.trim().is_empty() {
                        continue;
                    }
                    return Err(format!(
                        "{name} must be a JSON generator object, null, 'none' or 'inherit'."
                    ));
                }
            }
        }
    }
    Ok(None)
}

pub(super) fn parse_climate_update(
    command: &ParsedCommand,
) -> Result<Option<Option<TerrainClimate>>, String> {
    for name in ["climate"] {
        if let Some(value) = command.structured_arg(name) {
            if value.is_null() {
                return Ok(Some(None));
            }
            if let Some(text) = value.as_str() {
                match parse_clearable_text(text)? {
                    Some(None) => return Ok(Some(None)),
                    Some(Some(json_text)) => {
                        let climate: TerrainClimate = serde_json::from_str(json_text)
                            .map_err(|error| format!("Invalid climate object: {error}"))?;
                        climate
                            .validate()
                            .map_err(|error| format!("Invalid climate object: {error}"))?;
                        return Ok(Some(Some(climate)));
                    }
                    None => {
                        if text.trim().is_empty() {
                            continue;
                        }
                        return Err(format!(
                            "{name} must be a JSON climate object, null, 'none' or 'inherit'."
                        ));
                    }
                }
            }
            let climate: TerrainClimate = serde_json::from_value(value.clone())
                .map_err(|error| format!("Invalid climate object: {error}"))?;
            climate
                .validate()
                .map_err(|error| format!("Invalid climate object: {error}"))?;
            return Ok(Some(Some(climate)));
        }
        if let Some(text) = command.arg(name) {
            match parse_clearable_text(text)? {
                Some(None) => return Ok(Some(None)),
                Some(Some(json_text)) => {
                    let climate: TerrainClimate = serde_json::from_str(json_text)
                        .map_err(|error| format!("Invalid climate object: {error}"))?;
                    climate
                        .validate()
                        .map_err(|error| format!("Invalid climate object: {error}"))?;
                    return Ok(Some(Some(climate)));
                }
                None => {
                    if text.trim().is_empty() {
                        continue;
                    }
                    return Err(format!(
                        "{name} must be a JSON climate object, null, 'none' or 'inherit'."
                    ));
                }
            }
        }
    }
    Ok(None)
}

pub(super) fn parse_layers_arg(
    command: &ParsedCommand,
) -> Result<Option<Vec<TerrainLayerDef>>, String> {
    let Some(value) = json_value_arg(command, &["layers"])? else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let layers: Vec<TerrainLayerDef> = serde_json::from_value(value)
        .map_err(|error| format!("Invalid layers array: {error}"))?;
    Ok(Some(layers))
}

pub(super) fn parse_layer_presets_arg(
    command: &ParsedCommand,
) -> Result<Option<Vec<TerrainLayerPreset>>, String> {
    let Some(value) = json_value_arg(command, &["layer_presets"])? else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let presets: Vec<TerrainLayerPreset> = serde_json::from_value(value)
        .map_err(|error| format!("Invalid layer_presets array: {error}"))?;
    Ok(Some(presets))
}

pub(super) fn apply_starter_layers(manifest: &mut TerrainManifest) {
    manifest.layers = raf_assets::terrain::surface_palette::starter_layers();
    manifest.layer_presets_from_world_layers();
}

pub(super) fn layout_layers_for_region(manifest: &TerrainManifest) -> Vec<TerrainLayerPreset> {
    if !manifest.layer_presets.is_empty() {
        manifest.layer_presets.clone()
    } else if !manifest.layers.is_empty() {
        manifest
            .layers
            .iter()
            .enumerate()
            .map(|(index, layer)| TerrainLayerPreset::from_def(index, layer))
            .collect()
    } else {
        manifest
            .default_region()
            .map(|region| region.layers.clone())
            .unwrap_or_default()
    }
}

pub(super) fn resolve_recipe_text(
    root: &Path,
    text: &str,
) -> Result<(TerrainRecipe, String), String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("Recipe reference must not be empty.".to_string());
    }
    if trimmed.starts_with('{') {
        let recipe = TerrainRecipe::from_json_str(trimmed)?;
        return Ok((recipe, "inline".to_string()));
    }
    resolve_recipe(root, trimmed)
}

pub(super) fn resolve_recipe_value(
    root: &Path,
    value: &Value,
    name: &str,
) -> Result<Option<(TerrainRecipe, String)>, String> {
    if value.is_null() {
        return Ok(None);
    }
    if let Some(text) = value.as_str() {
        return resolve_recipe_text(root, text).map(Some);
    }
    if value.is_object() {
        let recipe: TerrainRecipe = serde_json::from_value(value.clone())
            .map_err(|error| format!("Invalid inline recipe object: {error}"))?;
        recipe.validate()?;
        return Ok(Some((recipe, "inline".to_string())));
    }
    Err(format!(
        "{name} must be a builtin recipe id, a project recipe path or an inline recipe object."
    ))
}

pub(super) fn resolve_recipe_arg(
    root: &Path,
    command: &ParsedCommand,
) -> Result<Option<(TerrainRecipe, String)>, String> {
    for name in ["recipe", "recipe_id"] {
        if let Some(value) = command.structured_arg(name) {
            if let Some(resolved) = resolve_recipe_value(root, value, name)? {
                return Ok(Some(resolved));
            }
        }
        if let Some(text) = command.arg(name) {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return resolve_recipe_text(root, trimmed).map(Some);
            }
        }
    }
    Ok(None)
}

pub(super) fn recipe_summary_json(recipe: &TerrainRecipe, source: &str) -> Value {
    let builtin = !source.contains('/')
        && resolve_recipe_builtin(&recipe.name).is_some()
        && source.eq_ignore_ascii_case(&recipe.name);
    json!({
        "id": recipe.name,
        "name": recipe.name,
        "label": recipe.label,
        "description": recipe.description,
        "source": source,
        "builtin": builtin,
        "size_m": recipe.size_m,
        "extent": recipe.extent.map(TerrainWorldExtent::as_str).unwrap_or("bounded"),
        "starter_palette": recipe.starter_palette,
        "generator": recipe.generator,
        "generator_kind": recipe.generator.map(|generator| match generator.kind {
            raf_core::terrain::TerrainNoiseKind::Fbm => "fbm",
            raf_core::terrain::TerrainNoiseKind::RidgedFbm => "ridged_fbm",
        }),
        "region_count": recipe.regions.len(),
        "regions": recipe.regions.iter().map(|region| json!({
            "name": region.name,
            "bounds": region.bounds,
            "bounds_fraction": region.bounds_fraction,
            "generator": region.generator.is_some(),
            "climate": region.climate.is_some(),
        })).collect::<Vec<_>>(),
        "bake": recipe.bake,
        "bake_lods": recipe.bake_lods,
    })
}

fn resolve_recipe_builtin(name: &str) -> Option<TerrainRecipe> {
    builtin_recipe(name)
}

pub(super) fn validate_bounds_for_manifest(
    manifest: &TerrainManifest,
    bounds: &TerrainRegionBounds,
    label: &str,
) -> Result<(), String> {
    bounds.validate(label)?;
    if manifest.is_endless() {
        if bounds.min_x.abs() > TERRAIN_ENDLESS_MAX_COORD_M
            || bounds.max_x.abs() > TERRAIN_ENDLESS_MAX_COORD_M
            || bounds.min_z.abs() > TERRAIN_ENDLESS_MAX_COORD_M
            || bounds.max_z.abs() > TERRAIN_ENDLESS_MAX_COORD_M
        {
            return Err(format!(
                "{label} bounds must stay within ±{TERRAIN_ENDLESS_MAX_COORD_M} m in an Endless world."
            ));
        }
    } else if bounds.min_x < -TERRAIN_REGION_BOUNDS_EPSILON
        || bounds.min_z < -TERRAIN_REGION_BOUNDS_EPSILON
        || bounds.max_x > manifest.size_m + TERRAIN_REGION_BOUNDS_EPSILON
        || bounds.max_z > manifest.size_m + TERRAIN_REGION_BOUNDS_EPSILON
    {
        return Err(format!(
            "{label} bounds must stay inside the 0..={} m terrain.",
            manifest.size_m
        ));
    }
    Ok(())
}

fn bounds_args_present(command: &ParsedCommand) -> bool {
    const KEYS: &[&str] = &[
        "bounds", "min_x", "x0", "min_z", "z0", "max_x", "x1", "max_z", "z1",
    ];
    KEYS.iter()
        .any(|key| command.structured_arg(key).is_some() || command.arg(key).is_some())
}

pub(super) fn optional_bounds(
    command: &ParsedCommand,
) -> Result<Option<TerrainRegionBounds>, String> {
    if !bounds_args_present(command) {
        return Ok(None);
    }
    parse_bounds(command).map(Some)
}

fn parse_custom_bounds(value: &Value, label: &str) -> Result<TerrainRegionBounds, String> {
    if let Some(array) = value.as_array() {
        if array.len() == 4 {
            let values: Vec<f32> = array
                .iter()
                .map(|value| value.as_f64().map(|value| value as f32).unwrap_or(f32::NAN))
                .collect();
            return Ok(TerrainRegionBounds::new(
                values[0], values[1], values[2], values[3],
            ));
        }
    }
    if let Some(text) = value.as_str() {
        return parse_bounds_value(value).map_err(|_| format!("{label} bounds must be [min_x, min_z, max_x, max_z]."));
    }
    if let Some(object) = value.as_object() {
        let get = |names: &[&str]| -> Option<f32> {
            names
                .iter()
                .find_map(|name| object.get(*name).and_then(Value::as_f64))
                .map(|value| value as f32)
        };
        if let (Some(min_x), Some(min_z), Some(max_x), Some(max_z)) = (
            get(&["min_x", "x0"]),
            get(&["min_z", "z0"]),
            get(&["max_x", "x1"]),
            get(&["max_z", "z1"]),
        ) {
            return Ok(TerrainRegionBounds::new(min_x, min_z, max_x, max_z));
        }
        if let (Some(x), Some(z)) = (get(&["x", "center_x"]), get(&["z", "center_z"])) {
            let size_x = get(&["size_x", "width", "size"]).unwrap_or(64.0);
            let size_z = get(&["size_z", "depth", "height", "size"]).unwrap_or(size_x);
            return Ok(TerrainRegionBounds::from_center_size(x, z, size_x, size_z));
        }
    }
    Err(format!("{label} bounds must be [min_x, min_z, max_x, max_z]."))
}

fn parse_shape_value(
    value: Option<&Value>,
    points_value: Option<&Value>,
    label: &str,
) -> Result<TerrainRegionShape, String> {
    if let Some(shape) = value {
        if let Some(text) = shape.as_str() {
            match text.trim().to_ascii_lowercase().as_str() {
                "rect" | "rectangle" => return Ok(TerrainRegionShape::Rect),
                "polygon" => {
                    let points = points_value.ok_or_else(|| {
                        format!("{label} polygon shape requires points.")
                    })?;
                    return parse_points_value(points)
                        .map(|points| TerrainRegionShape::Polygon { points });
                }
                "lasso" | "freeform" => {
                    let points = points_value.ok_or_else(|| {
                        format!("{label} lasso shape requires points.")
                    })?;
                    return parse_points_value(points)
                        .map(|points| TerrainRegionShape::Lasso { points });
                }
                other => {
                    return Err(format!(
                        "{label} has unknown shape '{other}'; use rect, polygon or lasso."
                    ))
                }
            }
        }
        if shape.is_object() {
            let kind = shape
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("rect")
                .to_ascii_lowercase();
            if kind == "rect" {
                return Ok(TerrainRegionShape::Rect);
            }
            if let Ok(parsed) = serde_json::from_value::<TerrainRegionShape>(shape.clone()) {
                return Ok(parsed);
            }
            let points = shape
                .get("points")
                .or(points_value)
                .ok_or_else(|| format!("{label} {kind} shape requires points."))?;
            let points = parse_points_value(points)?;
            return match kind.as_str() {
                "polygon" => Ok(TerrainRegionShape::Polygon { points }),
                "lasso" | "freeform" => Ok(TerrainRegionShape::Lasso { points }),
                _ => Err(format!("{label} has unknown shape '{kind}'.")),
            };
        }
        if shape.is_array() {
            let points = parse_points_value(shape)?;
            return Ok(TerrainRegionShape::Polygon { points });
        }
    }
    Ok(TerrainRegionShape::Rect)
}

pub(super) fn parse_custom_regions(
    command: &ParsedCommand,
    manifest: &TerrainManifest,
) -> Result<Option<Vec<TerrainRegionRecord>>, String> {
    let Some(value) = json_value_arg(command, &["regions"])? else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let array = value
        .as_array()
        .ok_or_else(|| "regions must be an array of region objects.".to_string())?;
    if array.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let default_layers = layout_layers_for_region(manifest);
    let mut records: Vec<TerrainRegionRecord> = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        let object = item
            .as_object()
            .ok_or_else(|| format!("regions[{index}] must be an object."))?;
        let label = format!("regions[{index}]");
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| format!("{label}.name is required."))?
            .to_string();
        let shape = parse_shape_value(object.get("shape"), object.get("points"), &label)?;
        let bounds = if let Some(bounds_value) = object.get("bounds") {
            parse_custom_bounds(bounds_value, &label)?
        } else if let Some(fraction) = object.get("bounds_fraction") {
            let Some(array) = fraction.as_array().filter(|array| array.len() == 4) else {
                return Err(format!(
                    "{label}.bounds_fraction must be [min_x, min_z, max_x, max_z]."
                ));
            };
            let values: Vec<f32> = array
                .iter()
                .map(|value| value.as_f64().map(|value| value as f32).unwrap_or(f32::NAN))
                .collect();
            if values.iter().any(|value| !value.is_finite())
                || values[0] < 0.0
                || values[1] < 0.0
                || values[2] > 1.0
                || values[3] > 1.0
                || values[0] >= values[2]
                || values[1] >= values[3]
            {
                return Err(format!(
                    "{label}.bounds_fraction must be ordered within 0..=1."
                ));
            }
            TerrainRegionBounds::new(
                values[0] * manifest.size_m,
                values[1] * manifest.size_m,
                values[2] * manifest.size_m,
                values[3] * manifest.size_m,
            )
        } else if let Some(points) = object
            .get("points")
            .or_else(|| object.get("shape").and_then(|shape| shape.get("points")))
        {
            let points = parse_points_value(points)?;
            TerrainRegionShape::bounds_for_points(&points)
        } else {
            return Err(format!(
                "{label} needs bounds, bounds_fraction or points."
            ));
        };
        let mut record = TerrainRegionRecord::new(name, bounds, index as u32);
        record.uuid = object
            .get("uuid")
            .and_then(Value::as_str)
            .and_then(|text| Uuid::parse_str(text.trim()).ok())
            .unwrap_or_else(|| manifest.deterministic_region_uuid(index as u32));
        record.shape = shape;
        record.seed = object.get("seed").and_then(Value::as_u64).unwrap_or(0);
        if let Some(generator) = object.get("generator") {
            if !generator.is_null() {
                record.generator = Some(
                    serde_json::from_value(generator.clone())
                        .map_err(|error| format!("{label}.generator: {error}"))?,
                );
            }
        }
        if let Some(climate) = object.get("climate") {
            if !climate.is_null() {
                record.climate = Some(
                    serde_json::from_value(climate.clone())
                        .map_err(|error| format!("{label}.climate: {error}"))?,
                );
            }
        }
        if let Some(layers) = object.get("layers") {
            if !layers.is_null() {
                record.layers = serde_json::from_value(layers.clone())
                    .map_err(|error| format!("{label}.layers: {error}"))?;
            } else {
                record.layers = default_layers.clone();
            }
        } else {
            record.layers = default_layers.clone();
        }
        record.visible = object.get("visible").and_then(Value::as_bool).unwrap_or(true);
        record.locked = object.get("locked").and_then(Value::as_bool).unwrap_or(false);
        record.is_default = false;
        record.validate_with_extent(manifest.size_m, manifest.extent, &label)?;
        if records.iter().any(|existing| existing.uuid == record.uuid) {
            return Err(format!("{label}.uuid duplicates another region UUID."));
        }
        records.push(record);
    }
    Ok(Some(records))
}
