use super::*;
use raf_assets::terrain::build_flat_height_page;
use raf_core::terrain::TERRAIN_PAGE_HALO;

pub(super) fn run_bake(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let lods = bake_lods_vec(command, &world.manifest)?;
    for lod in &lods {
        validate_lod(&world.manifest, *lod)?;
    }
    let include_layers = bool_arg(command, &["layers", "include_layers"])?.unwrap_or(true);
    let max_chunks = max_chunks_arg(command)?;
    let max_pages = usize_arg(command, &["max_pages", "budget"])?.map(|value| value.max(1));
    let radius = f32_arg(command, &["radius", "radius_m"])?;
    let radius_selection = if let Some(radius) = radius {
        let input_x = required_f32(command, &["x", "center_x"])?;
        let input_z = required_f32(command, &["z", "center_z"])?;
        let (x, z, _) = resolve_terrain_xz(command, &world, scene.as_deref(), input_x, input_z)?;
        Some(plan_brush_chunks(
            &world.manifest,
            x,
            z,
            radius,
            max_chunks,
        )?)
    } else {
        None
    };
    let bounds_filter = optional_bounds(command)?;
    let region_requested = region_reference(command).is_some();
    if world.manifest.is_endless()
        && !region_requested
        && radius_selection.is_none()
        && bounds_filter.is_none()
    {
        return Err(
            "Endless terrain bake requires a region, bounds or radius selection.".to_string(),
        );
    }
    if !world.manifest.regions.is_empty() {
        let has_point_selection = command.structured_arg("x").is_some()
            || command.structured_arg("center_x").is_some()
            || command.structured_arg("z").is_some()
            || command.structured_arg("center_z").is_some()
            || command.arg("x").is_some()
            || command.arg("center_x").is_some()
            || command.arg("z").is_some()
            || command.arg("center_z").is_some();
        let mut region_ids: Vec<Uuid> = if region_requested || has_point_selection {
            selected_regions(&world.manifest, command)?
        } else {
            world
                .manifest
                .regions
                .iter()
                .map(|region| region.uuid)
                .collect()
        };
        region_ids.sort_by_key(|uuid| {
            world
                .manifest
                .region(*uuid)
                .map(|region| (region.ordinal, region.uuid))
                .unwrap_or((u32::MAX, *uuid))
        });
        let mut chunks_by_region: Vec<(Uuid, Vec<ChunkCoord>)> = Vec::new();
        let mut total_chunks = 0usize;
        for region_uuid in region_ids {
            let Some(region) = world.manifest.region(region_uuid).cloned() else {
                continue;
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
            let mut chunks = Vec::new();
            for z in start_z..=end_z {
                for x in start_x..=end_x {
                    let chunk = ChunkCoord::new(x, z);
                    if !world.manifest.contains_chunk(chunk) {
                        continue;
                    }
                    let chunk_bounds = world.manifest.chunk_world_bounds(chunk);
                    if !effective_bounds.overlaps_area(
                        &chunk_bounds,
                        raf_core::terrain::TERRAIN_REGION_BOUNDS_EPSILON,
                    ) {
                        continue;
                    }
                    if let Some(selection) = &radius_selection {
                        if !selection.contains(&chunk) {
                            continue;
                        }
                    }
                    chunks.push(chunk);
                }
            }
            total_chunks = total_chunks.saturating_add(chunks.len());
            if total_chunks > max_chunks {
                return Err(format!(
                    "Region bake touches {total_chunks} chunks; the limit is {max_chunks}."
                ));
            }
            chunks_by_region.push((region_uuid, chunks));
        }
        if total_chunks == 0 {
            return Err("The bake selection does not touch any terrain region.".to_string());
        }
        let mut page_count = 0usize;
        for (region_uuid, chunks) in &chunks_by_region {
            let layer_pages_per = if include_layers
                && !world.manifest.region_layer_defs(*region_uuid).is_empty()
            {
                2
            } else {
                1
            };
            page_count = page_count.saturating_add(
                chunks
                    .len()
                    .saturating_mul(lods.len())
                    .saturating_mul(layer_pages_per),
            );
        }
        if let Some(max_pages) = max_pages {
            if page_count > max_pages {
                return Err(format!(
                    "Region bake would write {page_count} pages; max_pages is {max_pages}."
                ));
            }
        }
        let builder = TerrainPageBuilder::new(world.manifest.clone())
            .map_err(|error| format!("Invalid terrain manifest: {error}"))?;
        let chunks_dir = terrain_chunks_dir(&world.manifest_path);
        let mut height_pages = 0usize;
        let mut layer_pages = 0usize;
        let mut height_bytes = 0u64;
        let mut layer_bytes = 0u64;
        let mut deltas = Vec::new();
        let mut changed_chunks = Vec::new();
        let mut processed = std::collections::BTreeSet::new();
        for (region_uuid, chunks) in &chunks_by_region {
            let layer_defs = world.manifest.region_layer_defs(*region_uuid);
            let include_region_layers = include_layers && !layer_defs.is_empty();
            for lod in &lods {
                for chunk in chunks {
                    if !processed.insert((chunk.x, chunk.z, *lod)) {
                        continue;
                    }
                    let height = bake_region_height_page(
                        &builder,
                        &world.manifest,
                        *region_uuid,
                        *chunk,
                        *lod,
                    )?;
                    let height_path = height_page_path(&chunks_dir, *chunk, *lod);
                    let height_before = read_optional_file(&height_path);
                    let height_encoded = height
                        .to_bytes()
                        .map_err(|error| format!("Cannot encode height page: {error}"))?;
                    let layer = if include_region_layers {
                        Some(
                            TerrainLayerPage::from_height_page(
                                &height,
                                &layer_defs,
                                &world.manifest.auto_rules,
                            )
                            .map_err(|error| format!("Cannot build region layer page: {error}"))?,
                        )
                    } else {
                        None
                    };
                    let layer_encoded = layer
                        .as_ref()
                        .map(|layer| layer.to_bytes())
                        .transpose()
                        .map_err(|error| format!("Cannot encode layer page: {error}"))?;
                    let layer_path = layer_page_path(&chunks_dir, *chunk, *lod);
                    let layer_before = if layer_encoded.is_some() {
                        read_optional_file(&layer_path)
                    } else {
                        None
                    };
                    if !dry_run {
                        write_height_page(&height_path, &height)
                            .map_err(|error| format!("Cannot write height page: {error}"))?;
                        height_pages += 1;
                        height_bytes = height_bytes.saturating_add(height_encoded.len() as u64);
                        deltas.push(history::TerrainPageDelta {
                            path: height_path.clone(),
                            before: height_before,
                            after: Some(height_encoded.clone()),
                        });
                        if let (Some(layer), Some(layer_encoded)) = (&layer, &layer_encoded) {
                            write_layer_page(&layer_path, layer)
                                .map_err(|error| format!("Cannot write layer page: {error}"))?;
                            layer_pages += 1;
                            layer_bytes = layer_bytes.saturating_add(layer_encoded.len() as u64);
                            deltas.push(history::TerrainPageDelta {
                                path: layer_path.clone(),
                                before: layer_before,
                                after: Some(layer_encoded.clone()),
                            });
                        }
                        let existing = world
                            .manifest
                            .page_record(*region_uuid, *chunk, *lod)
                            .copied();
                        let record = TerrainRegionPage {
                            chunk_x: chunk.x,
                            chunk_z: chunk.z,
                            lod: *lod,
                            height_checksum: checksum32(
                                &height_encoded
                                    [raf_assets::terrain::TERRAIN_HEIGHT_PAGE_HEADER_BYTES..],
                            ),
                            layer_checksum: if include_region_layers {
                                layer_encoded.as_ref().map(|bytes| {
                                    checksum32(
                                        &bytes
                                            [raf_assets::terrain::TERRAIN_LAYER_PAGE_HEADER_BYTES..],
                                    )
                                })
                            } else {
                                existing.and_then(|page| page.layer_checksum)
                            },
                            height_bytes: height_encoded.len() as u64,
                            layer_bytes: if include_region_layers {
                                layer_encoded.as_ref().map_or(0, |bytes| bytes.len() as u64)
                            } else {
                                existing.map_or(0, |page| page.layer_bytes)
                            },
                            revision: existing.map_or(0, |page| page.revision).saturating_add(1),
                        };
                        world
                            .manifest
                            .register_page_everywhere(record)
                            .map_err(|error| {
                                format!("Cannot register shared baked page: {error}")
                            })?;
                    } else {
                        height_pages += 1;
                        height_bytes = height_bytes.saturating_add(height_encoded.len() as u64);
                        if let Some(layer_encoded) = &layer_encoded {
                            layer_pages += 1;
                            layer_bytes = layer_bytes.saturating_add(layer_encoded.len() as u64);
                        }
                    }
                    changed_chunks.push(json!({
                        "region": region_uuid.to_string(),
                        "x": chunk.x,
                        "z": chunk.z,
                        "lod": lod,
                    }));
                }
            }
        }
        let after_manifest = manifest_string(&world.manifest)?;
        let token = if !dry_run && (height_pages + layer_pages > 0 || before_manifest != after_manifest) {
            if before_manifest != after_manifest {
                world.manifest.validate().map_err(|error| {
                    format!("Baked terrain produced an invalid manifest: {error}")
                })?;
                world.save()?;
            }
            if height_pages + layer_pages > 0 {
                stroke::forget_pages(&world.manifest_path);
            }
            record_operation_token(
                &world,
                &before_manifest,
                &after_manifest,
                None,
                None,
                deltas,
                "terrain.bake",
            )
        } else {
            None
        };
        let changed = !dry_run && height_pages + layer_pages > 0;
        let data = json!({
            "ok": true,
            "path": world.reference,
            "dry_run": dry_run,
            "regions": region_rows(&world.manifest),
            "chunks": changed_chunks,
            "lods": lods,
            "height_pages": height_pages,
            "layer_pages": layer_pages,
            "height_bytes": height_bytes,
            "layer_bytes": layer_bytes,
            "pages": height_pages + layer_pages,
            "bytes": height_bytes + layer_bytes,
            "undo_token": token,
            "scene_changed": false,
        });
        let lines = vec![
            format!(
                "{} terrain '{}': {} height + {} layer region page(s)",
                if dry_run { "Would bake" } else { "Baked" },
                world.reference,
                height_pages,
                layer_pages
            ),
            format!(
                "{} chunk/LOD entries, {} bytes; empty regions remain at zero cost.",
                changed_chunks.len(),
                height_bytes + layer_bytes
            ),
        ];
        return Ok(CommandOutput::changed_or_info(
            command.name.clone(),
            lines,
            data,
            changed,
        ));
    }

    if let Some(reference) = region_reference(command) {
        find_region_record(&world.manifest, reference)?;
    }
    let chunks = match (&bounds_filter, &radius_selection) {
        (Some(bounds), Some(selection)) => {
            let mut selected = plan_fill_chunks(&world.manifest, bounds, max_chunks)?;
            selected.retain(|chunk| selection.contains(chunk));
            selected
        }
        (Some(bounds), None) => plan_fill_chunks(&world.manifest, bounds, max_chunks)?,
        (None, Some(selection)) => selection.clone(),
        (None, None) => plan_bake_chunks(&world.manifest, max_chunks)?,
    };
    if chunks.is_empty() {
        return Err("The bake selection does not touch the terrain.".to_string());
    }
    let plan = TerrainBakePlan {
        chunks,
        lods,
        include_layers,
    };
    let page_count = plan.page_count(&world.manifest);
    if let Some(max_pages) = max_pages {
        if page_count > max_pages {
            return Err(format!(
                "Bake would write {page_count} pages; max_pages is {max_pages}. Reduce the radius, LOD range or raise max_pages."
            ));
        }
    }
    let chunks_dir = terrain_chunks_dir(&world.manifest_path);
    let mut tracked_paths: Vec<PathBuf> = Vec::new();
    for lod in &plan.lods {
        for chunk in &plan.chunks {
            tracked_paths.push(height_page_path(&chunks_dir, *chunk, *lod));
            if plan.include_layers && !world.manifest.layers.is_empty() {
                tracked_paths.push(layer_page_path(&chunks_dir, *chunk, *lod));
            }
        }
    }
    let before_pages: Vec<(PathBuf, Option<Vec<u8>>)> = tracked_paths
        .into_iter()
        .map(|path| {
            let before = read_optional_file(&path);
            (path, before)
        })
        .collect();
    let report = bake_pages(
        &world.manifest,
        &chunks_dir,
        &plan,
        dry_run,
        &AtomicBool::new(false),
        &mut |_, _| {},
    )?;
    let mut deltas = Vec::new();
    if !dry_run {
        for (path, before) in before_pages {
            if let Some(after) = read_optional_file(&path) {
                if before.as_deref() != Some(after.as_slice()) {
                    deltas.push(history::TerrainPageDelta {
                        path,
                        before,
                        after: Some(after),
                    });
                }
            }
        }
    }
    let after_manifest = manifest_string(&world.manifest)?;
    let changed = !dry_run && (report.height_pages + report.layer_pages) > 0;
    if changed {
        stroke::forget_pages(&world.manifest_path);
    }
    let token = if !dry_run && !deltas.is_empty() {
        record_operation_token(
            &world,
            &before_manifest,
            &after_manifest,
            None,
            None,
            deltas,
            "terrain.bake",
        )
    } else {
        None
    };
    let data = json!({
        "ok": true,
        "path": world.reference,
        "dry_run": dry_run,
        "regions": region_rows(&world.manifest),
        "chunks": report.chunks.iter().map(chunk_coord_json).collect::<Vec<_>>(),
        "lods": report.lods,
        "height_pages": report.height_pages,
        "layer_pages": report.layer_pages,
        "height_bytes": report.height_bytes,
        "layer_bytes": report.layer_bytes,
        "pages": report.height_pages + report.layer_pages,
        "bytes": report.height_bytes + report.layer_bytes,
        "undo_token": token,
        "scene_changed": false,
    });
    let lines = vec![
        format!(
            "{} terrain '{}': {} height + {} layer page(s)",
            if dry_run { "Would bake" } else { "Baked" },
            world.reference,
            report.height_pages,
            report.layer_pages
        ),
        format!(
            "{} chunk(s), {} LOD(s), {} bytes",
            report.chunks.len(),
            report.lods.len(),
            report.height_bytes + report.layer_bytes
        ),
    ];
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        lines,
        data,
        changed,
    ))
}

/// Flat region-model worlds bake the authoring canvas, not procedural relief,
/// unless the region itself carries a generator override.
fn bake_region_height_page(
    builder: &TerrainPageBuilder,
    manifest: &TerrainManifest,
    region_uuid: Uuid,
    chunk: ChunkCoord,
    lod: u8,
) -> Result<TerrainHeightPage, String> {
    let region = manifest
        .region(region_uuid)
        .ok_or_else(|| format!("Region {region_uuid} does not exist."))?;
    let flat = !manifest.is_legacy_world()
        && !manifest.procedural_surface
        && region.generator.is_none();
    if flat {
        return build_flat_height_page(
            chunk,
            lod,
            manifest.chunk_size_m,
            manifest.height_resolution_m,
            manifest.base_height_m,
            manifest.height_scale_m,
            TERRAIN_PAGE_HALO,
        )
        .map_err(|error| {
            format!(
                "Cannot build flat region page ({}, {}) lod {lod}: {error}",
                chunk.x, chunk.z
            )
        });
    }
    builder
        .build_region_height_page(region_uuid, chunk, lod)
        .map_err(|error| {
            format!(
                "Cannot build region page ({}, {}) lod {lod}: {error}",
                chunk.x, chunk.z
            )
        })
}
