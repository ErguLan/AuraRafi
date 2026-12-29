use super::*;

pub(super) fn manifest_string(manifest: &TerrainManifest) -> Result<String, String> {
    manifest
        .to_json_string_pretty()
        .map_err(|error| format!("Cannot serialize terrain manifest: {error}"))
}

pub(super) fn parse_vec3_arg(
    command: &ParsedCommand,
    names: &[&str],
) -> Result<Option<[f32; 3]>, String> {
    for name in names {
        if let Some(value) = command.structured_arg(name) {
            if let Some(array) = value.as_array().filter(|array| array.len() == 3) {
                let values: Vec<f32> = array
                    .iter()
                    .map(|value| value.as_f64().map(|value| value as f32).unwrap_or(f32::NAN))
                    .collect();
                if values.iter().all(|value| value.is_finite()) {
                    return Ok(Some([values[0], values[1], values[2]]));
                }
                return Err(format!("{name} must contain finite numbers."));
            }
        }
        if let Some(text) = command.arg(name) {
            let values: Vec<f32> = text
                .split(',')
                .filter_map(|value| value.trim().parse::<f32>().ok())
                .collect();
            if values.len() == 3 && values.iter().all(|value| value.is_finite()) {
                return Ok(Some([values[0], values[1], values[2]]));
            }
            return Err(format!("{name} must be x,y,z."));
        }
    }
    Ok(None)
}

pub(super) fn run_info(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: Option<&SceneGraph>,
) -> Result<CommandOutput, String> {
    let root = open_project(project_root)?;
    let reference = reference_arg(command).map(str::to_string).or_else(|| {
        scene.and_then(|scene| {
            scene.iter().find_map(|(_, node)| {
                node.terrain
                    .as_ref()
                    .map(|terrain| terrain.asset.path.clone())
            })
        })
    });
    let Some(reference) = reference else {
        return list_terrain_assets(root);
    };
    let summary = describe_asset(root, &reference)?;
    let lines = vec![
        format!(
            "{}: {} m [{}], {}x{} chunks, {} LOD, {} layer(s), flat_canvas={}",
            summary.reference,
            summary.size_m,
            summary.extent.as_str(),
            summary.chunks_per_side,
            summary.chunks_per_side,
            summary.max_lod,
            summary.layer_count,
            summary.flat_canvas
        ),
        format!(
            "Pages: {} height, {} layer, {} bytes; missing {} height / {} layer",
            summary.height_pages,
            summary.layer_pages,
            summary.page_bytes,
            summary.missing_height_pages,
            summary.missing_layer_pages
        ),
        format!(
            "Regions: {} ({} empty, {} page record(s), procedural surface: {})",
            summary.region_count,
            summary.empty_region_count,
            summary.page_records,
            summary.procedural_surface
        ),
    ];
    Ok(CommandOutput::info(
        command.name.clone(),
        lines,
        summary_json(&summary),
    ))
}
