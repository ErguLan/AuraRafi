use super::*;
use raf_assets::terrain::{TerrainSampleSource, TerrainSampler};

pub(super) fn sample_authored_surface(
    world: &TerrainWorld,
    chunks_dir: &Path,
    cache: &mut std::collections::BTreeMap<ChunkCoord, TerrainHeightPage>,
    x: f32,
    z: f32,
    lod: u8,
) -> Result<Option<(raf_core::terrain::TerrainSurfaceSample, Uuid, ChunkCoord)>, String> {
    if !x.is_finite() || !z.is_finite() {
        return Ok(None);
    }
    let chunk = ChunkCoord::from_world(x, z, world.manifest.chunk_size_m, [0.0, 0.0]);
    let owner = world.manifest.page_owner(chunk, lod);
    if world.manifest.region_model && owner.is_none() {
        return Ok(None);
    }
    let path = height_page_path(chunks_dir, chunk, lod);
    if !path.is_file() {
        return Ok(None);
    }
    if !cache.contains_key(&chunk) {
        let page = read_baked_height_page(chunks_dir, chunk, lod)
            .map_err(|error| format!("Cannot read height page '{}': {error}", path.display()))?;
        cache.insert(chunk, page);
    }
    let page = cache.get(&chunk).expect("cached page");
    let field = page
        .to_height_field()
        .map_err(|error| format!("Cannot decode height page '{}': {error}", path.display()))?;
    let sample = field.sample_surface(x, z);
    let owner = world
        .manifest
        .page_owners(chunk, lod)
        .into_iter()
        .find(|region| {
            world
                .manifest
                .region(*region)
                .is_some_and(|record| record.contains_point(x, z))
        })
        .or(owner)
        .unwrap_or(Uuid::nil());
    Ok(Some((sample, owner, chunk)))
}

fn terrain_sample_source_label(source: TerrainSampleSource) -> &'static str {
    match source {
        TerrainSampleSource::Auto => "auto",
        TerrainSampleSource::Disk => "disk",
        TerrainSampleSource::Generated => "generated",
        TerrainSampleSource::Flat => "flat",
    }
}

pub(super) fn run_sample(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: Option<&SceneGraph>,
) -> Result<CommandOutput, String> {
    let world = load_world(command, project_root, scene, false)?;
    let input_x = required_f32(command, &["x", "center_x"])?;
    let input_z = required_f32(command, &["z", "center_z"])?;
    let (x, z, space) = resolve_terrain_xz(command, &world, scene, input_x, input_z)?;
    let lod = lod_arg(command)?.unwrap_or(0);
    validate_lod(&world.manifest, lod)?;
    let source_raw = string_arg(command, &["source"]).unwrap_or_else(|| "auto".to_string());
    let source = TerrainSampleSource::parse(&source_raw)?;
    let requested_source = terrain_sample_source_label(source);
    let region_filter = region_reference(command)
        .map(|reference| find_region_record(&world.manifest, reference))
        .transpose()?
        .map(|region| region.uuid);
    let mut sampler = TerrainSampler::new(world.manifest.clone(), &world.manifest_path);
    let sample = sampler.sample(x, z, lod, source)?;
    let accepted = sample.filter(|sample| {
        region_filter.map_or(true, |region| sample.region == Some(region))
    });
    let has_surface = accepted.is_some();
    let (resolved_source, flat_canvas_fallback, sample_json, region_json) = match accepted.as_ref() {
        Some(sample) => {
            let owner = sample.region.map(|uuid| uuid.to_string());
            let source_name = sample.source;
            let sample_json = json!({
                "height_m": sample.height_m,
                "normal": sample.normal,
                "slope_degrees": sample.slope_degrees,
                "region": owner.clone(),
                "chunk": {"x": sample.chunk.x, "z": sample.chunk.z},
                "lod": sample.lod,
                "source": source_name,
                "layer_index": sample.layer_index,
                "layer_weights": sample.layer_weights,
                "layer_count": sample.layer_count,
            });
            (
                Value::String(source_name.to_string()),
                source_name == "flat",
                sample_json,
                owner,
            )
        }
        None => (Value::Null, false, Value::Null, None),
    };
    let data = json!({
        "ok": true,
        "path": world.reference.as_str(),
        "x": x,
        "z": z,
        "input_x": input_x,
        "input_z": input_z,
        "space": space,
        "lod": lod,
        "source": resolved_source,
        "requested_source": requested_source,
        "has_surface": has_surface,
        "sample": sample_json,
        "flat_canvas_fallback": flat_canvas_fallback,
        "region": region_json,
        "empty_region_costs_zero_pages": has_surface
            || world.manifest.regions.iter().all(|region| region.is_empty()),
        "scene_changed": false,
    });
    let lines = vec![match accepted.as_ref() {
        Some(sample) => format!(
            "Sampled terrain at local ({x}, {z}) from {space} ({input_x}, {input_z}) lod {lod}: {:.2} m via {} (slope {:.1} deg, {}).",
            sample.height_m,
            sample.source,
            sample.slope_degrees,
            if flat_canvas_fallback {
                "flat canvas fallback"
            } else {
                "surface"
            }
        ),
        None if region_filter.is_some() => format!(
            "No terrain surface owned by the selected region at ({x}, {z}) lod {lod}."
        ),
        None => format!("No terrain surface at ({x}, {z}) lod {lod}."),
    }];
    Ok(CommandOutput::info(command.name.clone(), lines, data))
}
