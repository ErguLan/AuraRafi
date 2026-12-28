use super::*;

pub(super) struct PageGenerationOptions {
    pub(super) lods: Vec<u8>,
    pub(super) include_layers: bool,
    pub(super) override_existing: bool,
    pub(super) max_pages: Option<usize>,
    pub(super) dry_run: bool,
}

#[derive(Default)]
pub(super) struct PageGenerationReport {
    pub(super) height_pages: usize,
    pub(super) layer_pages: usize,
    pub(super) skipped: usize,
    pub(super) height_bytes: u64,
    pub(super) layer_bytes: u64,
    pub(super) chunks: Vec<Value>,
    pub(super) page_deltas: Vec<history::TerrainPageDelta>,
    pub(super) manifest_changed: bool,
    pub(super) legacy: bool,
}

impl PageGenerationReport {
    pub(super) fn pages(&self) -> usize {
        self.height_pages.saturating_add(self.layer_pages)
    }

    pub(super) fn bytes(&self) -> u64 {
        self.height_bytes.saturating_add(self.layer_bytes)
    }

    pub(super) fn summary_json(&self) -> Value {
        json!({
            "height_pages": self.height_pages,
            "layer_pages": self.layer_pages,
            "pages": self.pages(),
            "height_bytes": self.height_bytes,
            "layer_bytes": self.layer_bytes,
            "bytes": self.bytes(),
            "chunks": self.chunks,
            "chunk_count": self.chunks.len(),
            "skipped": self.skipped,
            "legacy": self.legacy,
        })
    }
}

pub(super) fn intersect_bounds(
    a: TerrainRegionBounds,
    b: TerrainRegionBounds,
) -> Option<TerrainRegionBounds> {
    let bounds = TerrainRegionBounds::new(
        a.min_x.max(b.min_x),
        a.min_z.max(b.min_z),
        a.max_x.min(b.max_x),
        a.max_z.min(b.max_z),
    );
    (bounds.width() > TERRAIN_REGION_BOUNDS_EPSILON
        && bounds.height() > TERRAIN_REGION_BOUNDS_EPSILON)
        .then_some(bounds)
}

pub(super) fn generate_pages_for_regions(
    world: &mut TerrainWorld,
    target_regions: &[Uuid],
    bounds_filter: Option<TerrainRegionBounds>,
    options: &PageGenerationOptions,
) -> Result<PageGenerationReport, String> {
    if target_regions.is_empty() {
        return Err("No terrain regions were selected for page generation.".to_string());
    }
    if options.lods.is_empty() {
        return Err("At least one LOD is required for page generation.".to_string());
    }
    for lod in &options.lods {
        validate_lod(&world.manifest, *lod)?;
    }
    let builder = TerrainPageBuilder::new(world.manifest.clone())
        .map_err(|error| format!("Invalid terrain manifest: {error}"))?;
    let chunks_dir = terrain_chunks_dir(&world.manifest_path);
    let mut items: Vec<(Uuid, ChunkCoord, u8)> = Vec::new();
    let mut seen: BTreeSet<(i32, i32, u8)> = BTreeSet::new();
    let mut skipped = 0usize;
    for region_uuid in target_regions {
        let Some(region) = world.manifest.region(*region_uuid).cloned() else {
            return Err(format!("Region {region_uuid} does not exist."));
        };
        let effective_bounds = match bounds_filter {
            Some(filter) => match intersect_bounds(region.bounds, filter) {
                Some(bounds) => bounds,
                None => continue,
            },
            None => region.bounds,
        };
        let Some((start_x, end_x, start_z, end_z)) =
            chunk_range_for_bounds(&world.manifest, &effective_bounds)?
        else {
            continue;
        };
        for chunk_z in start_z..=end_z {
            for chunk_x in start_x..=end_x {
                let chunk = ChunkCoord::new(chunk_x, chunk_z);
                if !world.manifest.contains_chunk(chunk) {
                    continue;
                }
                let chunk_bounds = world.manifest.chunk_world_bounds(chunk);
                if !region
                    .bounds
                    .overlaps_area(&chunk_bounds, TERRAIN_REGION_BOUNDS_EPSILON)
                {
                    continue;
                }
                if let Some(filter) = bounds_filter {
                    if !filter.overlaps_area(&chunk_bounds, TERRAIN_REGION_BOUNDS_EPSILON) {
                        continue;
                    }
                }
                for lod in &options.lods {
                    if !seen.insert((chunk.x, chunk.z, *lod)) {
                        continue;
                    }
                    if !options.override_existing
                        && world
                            .manifest
                            .page_record(*region_uuid, chunk, *lod)
                            .is_some()
                    {
                        skipped += 1;
                        continue;
                    }
                    items.push((*region_uuid, chunk, *lod));
                }
            }
        }
    }
    let planned_pages: usize = items
        .iter()
        .map(|(region, _, _)| {
            1 + usize::from(
                options.include_layers && !world.manifest.region_layer_defs(*region).is_empty(),
            )
        })
        .sum();
    if let Some(max_pages) = options.max_pages {
        if planned_pages > max_pages {
            return Err(format!(
                "Region generation would write {planned_pages} pages; max_pages is {max_pages}."
            ));
        }
    }
    let mut report = PageGenerationReport {
        skipped,
        ..PageGenerationReport::default()
    };
    for (region_uuid, chunk, lod) in items {
        let height = builder
            .build_region_height_page(region_uuid, chunk, lod)
            .map_err(|error| {
                format!(
                    "Cannot build region page ({}, {}) lod {lod}: {error}",
                    chunk.x, chunk.z
                )
            })?;
        let height_encoded = height
            .to_bytes()
            .map_err(|error| format!("Cannot encode height page: {error}"))?;
        let height_path = height_page_path(&chunks_dir, chunk, lod);
        let height_before = read_optional_file(&height_path);
        let layer_defs = world.manifest.region_layer_defs(region_uuid);
        let include_region_layers = options.include_layers && !layer_defs.is_empty();
        let layer_encoded = if include_region_layers {
            let layer = builder
                .build_region_layer_page(region_uuid, chunk, lod)
                .map_err(|error| {
                    format!(
                        "Cannot build region layer page ({}, {}) lod {lod}: {error}",
                        chunk.x, chunk.z
                    )
                })?;
            Some(
                layer
                    .to_bytes()
                    .map_err(|error| format!("Cannot encode layer page: {error}"))?,
            )
        } else {
            None
        };
        let layer_path = layer_page_path(&chunks_dir, chunk, lod);
        let layer_before = if layer_encoded.is_some() {
            read_optional_file(&layer_path)
        } else {
            None
        };
        if !options.dry_run {
            raf_assets::asset_paths::write_atomic(&height_path, &height_encoded)
                .map_err(|error| format!("Cannot write height page: {error}"))?;
            report.page_deltas.push(history::TerrainPageDelta {
                path: height_path.clone(),
                before: height_before,
                after: Some(height_encoded.clone()),
            });
            if let Some(layer_bytes) = &layer_encoded {
                raf_assets::asset_paths::write_atomic(&layer_path, layer_bytes)
                    .map_err(|error| format!("Cannot write layer page: {error}"))?;
                report.page_deltas.push(history::TerrainPageDelta {
                    path: layer_path.clone(),
                    before: layer_before,
                    after: Some(layer_bytes.clone()),
                });
            }
            let existing = world
                .manifest
                .page_record(region_uuid, chunk, lod)
                .copied();
            let record = TerrainRegionPage {
                chunk_x: chunk.x,
                chunk_z: chunk.z,
                lod,
                height_checksum: checksum32(
                    &height_encoded[raf_assets::terrain::TERRAIN_HEIGHT_PAGE_HEADER_BYTES..],
                ),
                layer_checksum: layer_encoded.as_ref().map_or_else(
                    || existing.and_then(|page| page.layer_checksum),
                    |bytes| {
                        Some(checksum32(
                            &bytes[raf_assets::terrain::TERRAIN_LAYER_PAGE_HEADER_BYTES..],
                        ))
                    },
                ),
                height_bytes: height_encoded.len() as u64,
                layer_bytes: layer_encoded
                    .as_ref()
                    .map_or_else(
                        || existing.map_or(0, |page| page.layer_bytes),
                        |bytes| bytes.len() as u64,
                    ),
                revision: existing.map_or(0, |page| page.revision).saturating_add(1),
            };
            world
                .manifest
                .register_page_everywhere(record)
                .map_err(|error| format!("Cannot register region page: {error}"))?;
            report.manifest_changed = true;
        }
        report.height_pages += 1;
        report.height_bytes = report
            .height_bytes
            .saturating_add(height_encoded.len() as u64);
        if let Some(layer_bytes) = &layer_encoded {
            report.layer_pages += 1;
            report.layer_bytes = report
                .layer_bytes
                .saturating_add(layer_bytes.len() as u64);
        }
        report.chunks.push(json!({
            "region": region_uuid.to_string(),
            "x": chunk.x,
            "z": chunk.z,
            "lod": lod,
        }));
    }
    Ok(report)
}

pub(super) fn generate_legacy_pages(
    world: &mut TerrainWorld,
    bounds: TerrainRegionBounds,
    options: &PageGenerationOptions,
) -> Result<PageGenerationReport, String> {
    if world.manifest.is_endless() {
        return Err("Endless terrain generation requires region or bounds selection.".to_string());
    }
    if options.lods.is_empty() {
        return Err("At least one LOD is required for page generation.".to_string());
    }
    for lod in &options.lods {
        validate_lod(&world.manifest, *lod)?;
    }
    bounds.validate("Generation bounds")?;
    let builder = TerrainPageBuilder::new(world.manifest.clone())
        .map_err(|error| format!("Invalid terrain manifest: {error}"))?;
    let chunks_dir = terrain_chunks_dir(&world.manifest_path);
    let Some((start_x, end_x, start_z, end_z)) =
        chunk_range_for_bounds(&world.manifest, &bounds)?
    else {
        return Err("The generation bounds do not touch the terrain.".to_string());
    };
    let include_layers = options.include_layers && !world.manifest.layers.is_empty();
    let mut items: Vec<(ChunkCoord, u8)> = Vec::new();
    let mut seen: BTreeSet<(i32, i32, u8)> = BTreeSet::new();
    let mut skipped = 0usize;
    for chunk_z in start_z..=end_z {
        for chunk_x in start_x..=end_x {
            let chunk = ChunkCoord::new(chunk_x, chunk_z);
            if !world.manifest.contains_chunk(chunk) {
                continue;
            }
            let chunk_bounds = world.manifest.chunk_world_bounds(chunk);
            if !bounds.overlaps_area(&chunk_bounds, TERRAIN_REGION_BOUNDS_EPSILON) {
                continue;
            }
            for lod in &options.lods {
                if !seen.insert((chunk.x, chunk.z, *lod)) {
                    continue;
                }
                if !options.override_existing
                    && height_page_path(&chunks_dir, chunk, *lod).is_file()
                {
                    skipped += 1;
                    continue;
                }
                items.push((chunk, *lod));
            }
        }
    }
    let planned_pages = items
        .len()
        .saturating_mul(if include_layers { 2 } else { 1 });
    if let Some(max_pages) = options.max_pages {
        if planned_pages > max_pages {
            return Err(format!(
                "Region generation would write {planned_pages} pages; max_pages is {max_pages}."
            ));
        }
    }
    let mut report = PageGenerationReport {
        skipped,
        legacy: true,
        ..PageGenerationReport::default()
    };
    for (chunk, lod) in items {
        let height = builder.build_height_page(chunk, lod).map_err(|error| {
            format!(
                "Cannot build height page ({}, {}) lod {lod}: {error}",
                chunk.x, chunk.z
            )
        })?;
        let height_encoded = height
            .to_bytes()
            .map_err(|error| format!("Cannot encode height page: {error}"))?;
        let height_path = height_page_path(&chunks_dir, chunk, lod);
        let height_before = read_optional_file(&height_path);
        let layer_encoded = if include_layers {
            let layer = builder.build_layer_page(chunk, lod).map_err(|error| {
                format!(
                    "Cannot build layer page ({}, {}) lod {lod}: {error}",
                    chunk.x, chunk.z
                )
            })?;
            Some(
                layer
                    .to_bytes()
                    .map_err(|error| format!("Cannot encode layer page: {error}"))?,
            )
        } else {
            None
        };
        let layer_path = layer_page_path(&chunks_dir, chunk, lod);
        let layer_before = if layer_encoded.is_some() {
            read_optional_file(&layer_path)
        } else {
            None
        };
        if !options.dry_run {
            raf_assets::asset_paths::write_atomic(&height_path, &height_encoded)
                .map_err(|error| format!("Cannot write height page: {error}"))?;
            report.page_deltas.push(history::TerrainPageDelta {
                path: height_path.clone(),
                before: height_before,
                after: Some(height_encoded.clone()),
            });
            if let Some(layer_bytes) = &layer_encoded {
                raf_assets::asset_paths::write_atomic(&layer_path, layer_bytes)
                    .map_err(|error| format!("Cannot write layer page: {error}"))?;
                report.page_deltas.push(history::TerrainPageDelta {
                    path: layer_path.clone(),
                    before: layer_before,
                    after: Some(layer_bytes.clone()),
                });
            }
        }
        report.height_pages += 1;
        report.height_bytes = report
            .height_bytes
            .saturating_add(height_encoded.len() as u64);
        if let Some(layer_bytes) = &layer_encoded {
            report.layer_pages += 1;
            report.layer_bytes = report
                .layer_bytes
                .saturating_add(layer_bytes.len() as u64);
        }
        report.chunks.push(json!({
            "x": chunk.x,
            "z": chunk.z,
            "lod": lod,
        }));
    }
    Ok(report)
}

pub(super) fn run_region_generate(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: Option<&SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene, false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let lods = bake_lods_vec(command, &world.manifest)?;
    for lod in &lods {
        validate_lod(&world.manifest, *lod)?;
    }
    let options = PageGenerationOptions {
        lods,
        include_layers: bool_arg(command, &["layers", "include_layers"])?.unwrap_or(true),
        override_existing: bool_arg(command, &["override_existing"])?.unwrap_or(true),
        max_pages: usize_arg(command, &["max_pages"])?.map(|value| value.max(1)),
        dry_run,
    };
    let bounds_filter = optional_bounds(command)?;
    let explicit_region = if let Some(reference) = region_reference(command) {
        Some(find_region_record(&world.manifest, reference)?.uuid)
    } else {
        None
    };
    let (report, region_value, legacy_mode) = if let Some(region_uuid) = explicit_region {
        let report =
            generate_pages_for_regions(&mut world, &[region_uuid], bounds_filter, &options)?;
        (report, json!(region_uuid.to_string()), false)
    } else if world.manifest.regions.is_empty() {
        if world.manifest.is_endless() {
            return Err(
                "Endless terrain generation requires a region or explicit bounds; this asset has no logical regions."
                    .to_string(),
            );
        }
        let bounds = bounds_filter.unwrap_or_else(|| {
            TerrainRegionBounds::new(0.0, 0.0, world.manifest.size_m, world.manifest.size_m)
        });
        let report = generate_legacy_pages(&mut world, bounds, &options)?;
        (report, Value::Null, true)
    } else {
        let mut targets: Vec<Uuid> = world
            .manifest
            .regions
            .iter()
            .filter(|region| region.visible)
            .map(|region| region.uuid)
            .collect();
        if let Some(filter) = bounds_filter {
            targets.retain(|uuid| {
                world.manifest.region(*uuid).is_some_and(|region| {
                    region
                        .bounds
                        .overlaps_area(&filter, TERRAIN_REGION_BOUNDS_EPSILON)
                })
            });
        }
        if targets.is_empty() {
            return Err(
                "No visible terrain regions overlap the page generation selection.".to_string(),
            );
        }
        let report = generate_pages_for_regions(&mut world, &targets, bounds_filter, &options)?;
        let region_value = if targets.len() == 1 {
            json!(targets[0].to_string())
        } else {
            Value::Null
        };
        (report, region_value, false)
    };
    if !dry_run && report.manifest_changed {
        world.save()?;
    }
    let after_manifest = manifest_string(&world.manifest)?;
    let token = if !dry_run && (report.manifest_changed || !report.page_deltas.is_empty()) {
        record_operation_token(
            &world,
            &before_manifest,
            &after_manifest,
            None,
            None,
            report.page_deltas.clone(),
            "terrain.region.generate",
        )
    } else {
        None
    };
    let data = json!({
        "ok": true,
        "path": world.reference,
        "dry_run": dry_run,
        "legacy": legacy_mode,
        "region": region_value,
        "lods": options.lods,
        "include_layers": options.include_layers,
        "override_existing": options.override_existing,
        "regions": region_rows(&world.manifest),
        "chunks": report.chunks,
        "height_pages": report.height_pages,
        "layer_pages": report.layer_pages,
        "pages": report.pages(),
        "height_bytes": report.height_bytes,
        "layer_bytes": report.layer_bytes,
        "bytes": report.bytes(),
        "skipped": report.skipped,
        "undo_token": token,
        "scene_changed": false,
    });
    let changed = !dry_run && (report.pages() > 0 || report.manifest_changed);
    let lines = vec![
        format!(
            "{} terrain '{}': {} height + {} layer page(s), {} skipped, {} bytes",
            if dry_run {
                "Would generate"
            } else {
                "Generated"
            },
            world.reference,
            report.height_pages,
            report.layer_pages,
            report.skipped,
            report.bytes()
        ),
        format!("LODs: {:?}; legacy whole-grid: {}", options.lods, legacy_mode),
    ];
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        lines,
        data,
        changed,
    ))
}
