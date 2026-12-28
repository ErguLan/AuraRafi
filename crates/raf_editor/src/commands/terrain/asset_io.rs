use super::*;

pub(super) fn list_terrain_assets(root: &Path) -> Result<CommandOutput, String> {
    let assets = terrain_assets(root);
    let lines = if assets.is_empty() {
        vec!["No .rterrain assets found under the project.".to_string()]
    } else {
        assets
            .iter()
            .take(16)
            .map(|asset| format!("  {asset}"))
            .collect()
    };
    Ok(CommandOutput::info(
        "terrain.info",
        lines,
        json!({"ok": true, "assets": assets, "count": assets.len()}),
    ))
}

pub(super) fn open_project(project_root: Option<&Path>) -> Result<&Path, String> {
    project_root.ok_or_else(|| {
        "Terrain commands require an open project with an assets directory.".to_string()
    })
}

pub(super) fn resolve_terrain_reference(
    root: &Path,
    raw: &str,
) -> Result<(String, PathBuf), String> {
    let normalized = asset_paths::normalize_reference(raw)
        .map_err(|error| format!("Invalid terrain path '{raw}': {error}"))?;
    if !normalized
        .to_ascii_lowercase()
        .ends_with(raf_core::terrain::TERRAIN_MANIFEST_EXTENSION)
    {
        return Err(format!(
            "Terrain path '{raw}' must end with {}.",
            raf_core::terrain::TERRAIN_MANIFEST_EXTENSION
        ));
    }
    let path = asset_paths::join_normalized(&root.join("assets"), &normalized);
    Ok((normalized, path))
}

/// True when a raw/structured value is an inline JSON array/object payload
/// rather than a terrain asset path. Shape inputs (polyline/polygon) may use
/// the `path` parameter without clobbering the legacy `path=<file.rterrain>`
/// asset reference.
pub(super) fn is_json_payload_text(text: &str) -> bool {
    let trimmed = text.trim();
    trimmed.starts_with('[') || trimmed.starts_with('{')
}

fn reference_value_is_shape(command: &ParsedCommand, name: &str) -> bool {
    if let Some(value) = command.structured_arg(name) {
        if value.is_array() || value.is_object() {
            return true;
        }
        if value
            .as_str()
            .is_some_and(|text| is_json_payload_text(text))
        {
            return true;
        }
    }
    command
        .arg(name)
        .is_some_and(|text| is_json_payload_text(text))
}

/// Resolves the asset reference from path/asset/terrain while ignoring shape
/// arrays passed through `path` (e.g. `path=[[0,0],[4,4]]`).
pub(super) fn asset_reference_arg(command: &ParsedCommand) -> Option<&str> {
    for name in ["path", "asset", "terrain"] {
        if name == "path" && reference_value_is_shape(command, name) {
            continue;
        }
        if let Some(value) = command.structured_arg(name) {
            if let Some(text) = value.as_str() {
                let text = text.trim();
                if !text.is_empty() && !is_json_payload_text(text) {
                    return Some(text);
                }
            }
        }
        if let Some(text) = command.arg(name) {
            let text = text.trim();
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

pub(super) fn required_reference(command: &ParsedCommand) -> Result<&str, String> {
    reference_arg(command).ok_or_else(|| {
        "A project-relative .rterrain path is required (path=<terrain/file.rterrain>).".to_string()
    })
}

pub(super) fn reference_arg(command: &ParsedCommand) -> Option<&str> {
    asset_reference_arg(command)
        .or_else(|| command.first_positional())
        .map(str::trim)
        .filter(|value| !value.is_empty() && !is_json_payload_text(value))
}
