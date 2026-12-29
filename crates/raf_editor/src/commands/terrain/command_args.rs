use super::*;

pub(super) fn road_json_value(command: &ParsedCommand) -> Result<Value, String> {
    if let Some(value) = command
        .structured_arg("json")
        .or_else(|| command.structured_arg("operations"))
        .or_else(|| command.structured_arg("ops"))
    {
        return Ok(value.clone());
    }
    let raw = command
        .arg("json")
        .or_else(|| command.arg("operations"))
        .or_else(|| command.arg("ops"))
        .ok_or_else(|| "terrain.road requires a JSON operation batch (json=<...>).".to_string())?;
    serde_json::from_str(raw).map_err(|error| format!("Invalid road JSON: {error}"))
}

/// Command budget for chunks touched by one operation.
///
/// Commands have no implicit chunk cap: only an explicit `max_chunks` limits
/// the selection. UI callers that pass `TERRAIN_COMMAND_DEFAULT_MAX_CHUNKS`
/// keep their existing bounded planning behavior.
pub(super) fn max_chunks_arg(command: &ParsedCommand) -> Result<usize, String> {
    Ok(usize_arg(command, &["max_chunks"])?
        .map(|value| value.max(1))
        .unwrap_or(usize::MAX))
}

pub(super) fn parse_lods_list(
    command: &ParsedCommand,
    names: &[&str],
    manifest: &TerrainManifest,
) -> Result<Option<Vec<u8>>, String> {
    let value = names.iter().find_map(|name| command.structured_arg(name)).cloned();
    let raw = names.iter().find_map(|name| command.arg(name)).map(str::to_string);
    let parsed: Option<Value> = if let Some(value) = value {
        if value.is_null() {
            None
        } else if let Some(text) = value.as_str() {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(serde_json::from_str::<Value>(trimmed).map_err(|error| {
                    format!("{} must be a JSON array of LOD integers: {error}", names[0])
                })?)
            }
        } else {
            Some(value)
        }
    } else if let Some(raw) = raw {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            None
        } else if trimmed.starts_with('[') {
            Some(serde_json::from_str::<Value>(trimmed).map_err(|error| {
                format!("{} must be a JSON array of LOD integers: {error}", names[0])
            })?)
        } else {
            Some(Value::Array(
                trimmed
                    .split(',')
                    .filter(|part| !part.trim().is_empty())
                    .map(|part| {
                        part.trim()
                            .parse::<u64>()
                            .map(|value| json!(value))
                            .map_err(|_| {
                                format!("{} must contain integer LOD levels.", names[0])
                            })
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            ))
        }
    } else {
        None
    };
    let Some(parsed) = parsed else {
        return Ok(None);
    };
    let array = parsed
        .as_array()
        .ok_or_else(|| format!("{} must be an array of LOD integers.", names[0]))?;
    if array.is_empty() {
        return Err(format!("{} must contain at least one LOD.", names[0]));
    }
    let mut lods = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        let value = item
            .as_u64()
            .or_else(|| item.as_i64().filter(|value| *value >= 0).map(|value| value as u64))
            .ok_or_else(|| {
                format!("{}[{index}] must be a non-negative integer LOD.", names[0])
            })?;
        if value > TERRAIN_MAX_LOD as u64 {
            return Err(format!("{}[{index}] must be within 0..={TERRAIN_MAX_LOD}.", names[0]));
        }
        let lod = value as u8;
        validate_lod(manifest, lod)?;
        if !lods.contains(&lod) {
            lods.push(lod);
        }
    }
    lods.sort_unstable();
    Ok(Some(lods))
}

/// Resolves the LOD list for `terrain.bake`.
///
/// Explicit `lods=[...]` wins, then `lod`. `all_lods=true` expands the full
/// chain. With neither supplied the bake defaults to LOD 0 only (not the full
/// chain), so a plain `terrain.bake` authors the collision/base pages.
pub(super) fn bake_lods_vec(
    command: &ParsedCommand,
    manifest: &TerrainManifest,
) -> Result<Vec<u8>, String> {
    if let Some(lods) = parse_lods_list(command, &["lods"], manifest)? {
        return Ok(lods);
    }
    if let Some(lod) = lod_arg(command)? {
        validate_lod(manifest, lod)?;
        return Ok(vec![lod]);
    }
    if bool_arg(command, &["all_lods"])?.unwrap_or(false) {
        return Ok((0..=manifest.max_lod()).collect());
    }
    Ok(vec![0])
}

/// Legacy single-LOD parser kept for callers that only branch on one LOD.
pub(super) fn bake_lods(
    command: &ParsedCommand,
    manifest: &TerrainManifest,
) -> Result<(Option<u8>, bool), String> {
    if let Some(lod) = lod_arg(command)? {
        validate_lod(manifest, lod)?;
        return Ok((Some(lod), false));
    }
    let all_lods = bool_arg(command, &["all_lods"])?.unwrap_or(false);
    if all_lods {
        return Ok((None, true));
    }
    Ok((Some(0), false))
}

pub(super) fn validate_lod(manifest: &TerrainManifest, lod: u8) -> Result<(), String> {
    let builder = TerrainPageBuilder::new(manifest.clone())
        .map_err(|error| format!("Invalid terrain manifest: {error}"))?;
    if lod > builder.max_lod() {
        return Err(format!(
            "LOD {lod} exceeds the terrain maximum {}.",
            builder.max_lod()
        ));
    }
    Ok(())
}

pub(super) fn string_arg(command: &ParsedCommand, names: &[&str]) -> Option<String> {
    for name in names {
        if let Some(value) = command.structured_arg(name) {
            if let Some(text) = value.as_str() {
                let text = text.trim();
                if !text.is_empty() {
                    return Some(text.to_string());
                }
            }
        }
        if let Some(value) = command.arg(name) {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// Resolves a terrain X/Z pair.
///
/// `space=local` (default) treats the values as terrain-local meters.
/// `space=world` converts through the Terrain Root transform. Bounded worlds
/// reject points outside `0..=size_m` instead of sampling a different corner.
pub(super) fn resolve_terrain_xz(
    command: &ParsedCommand,
    world: &TerrainWorld,
    scene: Option<&SceneGraph>,
    x: f32,
    z: f32,
) -> Result<(f32, f32, &'static str), String> {
    if !x.is_finite() || !z.is_finite() {
        return Err("Terrain coordinates must be finite.".to_string());
    }
    let space = string_arg(command, &["space", "coords", "coordinate_space"])
        .unwrap_or_else(|| "local".to_string())
        .to_ascii_lowercase();
    let (local_x, local_z, space_label) = match space.as_str() {
        "local" | "terrain" => (x, z, "local"),
        "world" => {
            let scene = scene.ok_or_else(|| {
                "space=world needs the live scene so the Terrain Root transform is known."
                    .to_string()
            })?;
            let root = world.root.ok_or_else(|| {
                "space=world needs a Terrain Root node in the current scene.".to_string()
            })?;
            let inverse = scene.world_matrix(root).inverse();
            let local = inverse.transform_point3(glam::Vec3::new(x, 0.0, z));
            if !local.is_finite() {
                return Err("World terrain coordinates could not be transformed.".to_string());
            }
            (local.x, local.z, "world")
        }
        other => {
            return Err(format!(
                "Unknown terrain coordinate space '{other}'. Use space=local or space=world."
            ))
        }
    };
    if !world.manifest.is_endless() {
        let size = world.manifest.size_m;
        if local_x < 0.0 || local_z < 0.0 || local_x > size || local_z > size {
            return Err(format!(
                "Terrain point ({x}, {z}) in {space_label} space resolves to local ({local_x:.3}, {local_z:.3}), outside 0..={size}."
            ));
        }
    }
    Ok((local_x, local_z, space_label))
}

pub(super) fn required_f32(command: &ParsedCommand, names: &[&str]) -> Result<f32, String> {
    f32_arg(command, names)?.ok_or_else(|| format!("{} is required.", names[0]))
}

pub(super) fn f32_arg(command: &ParsedCommand, names: &[&str]) -> Result<Option<f32>, String> {
    for name in names {
        if let Some(value) = command.structured_arg(name) {
            if value.is_null() {
                continue;
            }
            if let Some(number) = value.as_f64() {
                return Ok(Some(number as f32));
            }
            if let Some(text) = value.as_str() {
                return text
                    .trim()
                    .parse::<f32>()
                    .map(Some)
                    .map_err(|_| format!("{name} must be a number."));
            }
            return Err(format!("{name} must be a number."));
        }
        if let Some(text) = command.arg(name) {
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            return text
                .parse::<f32>()
                .map(Some)
                .map_err(|_| format!("{name} must be a number."));
        }
    }
    Ok(None)
}

pub(super) fn u64_arg(command: &ParsedCommand, names: &[&str]) -> Result<Option<u64>, String> {
    for name in names {
        if let Some(value) = command.structured_arg(name) {
            if value.is_null() {
                continue;
            }
            if let Some(number) = value.as_u64() {
                return Ok(Some(number));
            }
            if let Some(text) = value.as_str() {
                return text
                    .trim()
                    .parse::<u64>()
                    .map(Some)
                    .map_err(|_| format!("{name} must be an unsigned integer."));
            }
            return Err(format!("{name} must be an unsigned integer."));
        }
        if let Some(text) = command.arg(name) {
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            return text
                .parse::<u64>()
                .map(Some)
                .map_err(|_| format!("{name} must be an unsigned integer."));
        }
    }
    Ok(None)
}

pub(super) fn usize_arg(command: &ParsedCommand, names: &[&str]) -> Result<Option<usize>, String> {
    Ok(u64_arg(command, names)?.map(|value| value.min(usize::MAX as u64) as usize))
}

pub(super) fn lod_arg(command: &ParsedCommand) -> Result<Option<u8>, String> {
    let Some(lod) = usize_arg(command, &["lod"])? else {
        return Ok(None);
    };
    if lod > TERRAIN_MAX_LOD as usize {
        return Err(format!("lod must be within 0..={TERRAIN_MAX_LOD}."));
    }
    Ok(Some(lod as u8))
}

pub(super) fn bool_arg(command: &ParsedCommand, names: &[&str]) -> Result<Option<bool>, String> {
    for name in names {
        if let Some(value) = command.structured_arg(name) {
            if value.is_null() {
                continue;
            }
            if let Some(flag) = value.as_bool() {
                return Ok(Some(flag));
            }
            if let Some(text) = value.as_str() {
                return parse_bool(name, text).map(Some);
            }
            return Err(format!("{name} must be a boolean."));
        }
        if let Some(text) = command.arg(name) {
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            return parse_bool(name, text).map(Some);
        }
    }
    Ok(None)
}

pub(super) fn parse_bool(name: &str, text: &str) -> Result<bool, String> {
    match text.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(format!("{name} must be true or false.")),
    }
}
