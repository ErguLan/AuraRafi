use super::*;

pub(super) fn run_bake(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let include_layers = bool_arg(command, &["layers", "include_layers"])?.unwrap_or(true);
    let explicit_lod = lod_arg(command)?;
    if let Some(lod) = explicit_lod {
        validate_lod(&world.manifest, lod)?;
    }
    let lods: Vec<u8> =
        explicit_lod.map_or_else(|| (0..=world.manifest.max_lod()).collect(), |lod| vec![lod]);
    let max_chunks = max_chunks_arg(command)?;
    let max_pages =
        usize_arg(command, &["max_pages", "budget"])?.unwrap_or(TERRAIN_COMMAND_DEFAULT_MAX_PAGES);
    let radius = f32_arg(command, &["radius", "radius_m"])?;
    let radius_selection = if let Some(radius) = radius {
        let x = required_f32(command, &["x", "center_x"])?;
        let z = required_f32(command, &["z", "center_z"])?;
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
    if !world.manifest.regions.is_empty() {
        let mut region_ids: Vec<Uuid> = if region_reference(command).is_some()
            || command.arg("x").is_some()
            || command.arg("center_x").is_some()
        {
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
            let Some(region) = world.manifest.region(region_uuid) else {
                continue;
            };
            let chunk_size = world.manifest.chunk_size_m;
            let start_x = (region.bounds.min_x / chunk_size).floor().max(0.0) as i32;
            let end_x = ((region.bounds.max_x - 1.0e-4) / chunk_size)
                .floor()
                .max(0.0) as i32;
            let start_z = (region.bounds.min_z / chunk_size).floor().max(0.0) as i32;
            let end_z = ((region.bounds.max_z - 1.0e-4) / chunk_size)
                .floor()
                .max(0.0) as i32;
            let side = world.manifest.chunks_per_side() as i32;
            let mut chunks = Vec::new();
            for z in start_z..=end_z.min(side - 1) {
                for x in start_x..=end_x.min(side - 1) {
                    let chunk = ChunkCoord::new(x, z);
                    let chunk_bounds = world.manifest.chunk_world_bounds(chunk);
                    if !region.bounds.overlaps_area(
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
        let page_count = total_chunks.saturating_mul(lods.len()).saturating_mul(
            if include_layers
                && world
                    .manifest
                    .regions
                    .iter()
                    .any(|region| !region.layers.is_empty())
            {
                2
            } else {
                1
            },
        );
        if page_count > max_pages {
            return Err(format!(
                "Region bake would write {page_count} pages; max_pages is {max_pages}."
            ));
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
                    let height = builder
                        .build_region_height_page(*region_uuid, *chunk, *lod)
                        .map_err(|error| {
                            format!(
                                "Cannot build region page ({}, {}) lod {lod}: {error}",
                                chunk.x, chunk.z
                            )
                        })?;
                    let height_path = height_page_path(&chunks_dir, *chunk, *lod);
                    let height_before = height_path
                        .is_file()
                        .then(|| std::fs::read(&height_path).ok())
                        .flatten();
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
                    let layer_before = layer_path
                        .is_file()
                        .then(|| std::fs::read(&layer_path).ok())
                        .flatten();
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
                                        &bytes[raf_assets::terrain::TERRAIN_LAYER_PAGE_HEADER_BYTES..],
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
        let token = if !dry_run {
            world.save()?;
            history::record_operation(
                &world.manifest_path,
                &world.manifest_path,
                before_manifest,
                after_manifest,
                None,
                None,
                deltas,
                "terrain.bake",
            )
            .ok()
            .map(|token| token.to_string())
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

    // Legacy world: preserve the original whole-grid bake path.
    let (lod, _all_lods) = bake_lods(command, &world.manifest)?;
    let (chunks, lods) = if let Some(radius) = radius {
        let x = required_f32(command, &["x", "center_x"])?;
        let z = required_f32(command, &["z", "center_z"])?;
        (
            plan_brush_chunks(&world.manifest, x, z, radius, max_chunks)?,
            lod.map_or_else(|| all_lods_for(&world.manifest), |lod| vec![lod]),
        )
    } else {
        (
            plan_bake_chunks(&world.manifest, max_chunks)?,
            lod.map_or_else(|| all_lods_for(&world.manifest), |lod| vec![lod]),
        )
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
    if page_count > max_pages {
        return Err(format!(
            "Bake would write {page_count} pages; max_pages is {max_pages}. Reduce the radius, LOD range or raise max_pages."
        ));
    }
    let chunks_dir = terrain_chunks_dir(&world.manifest_path);
    let report = bake_pages(
        &world.manifest,
        &chunks_dir,
        &plan,
        dry_run,
        &AtomicBool::new(false),
        &mut |_, _| {},
    )?;
    let changed = !dry_run && (report.height_pages + report.layer_pages) > 0;
    if changed {
        stroke::forget_pages(&world.manifest_path);
    }
    let data = json!({
        "ok": true,
        "path": world.reference,
        "dry_run": dry_run,
        "chunks": report.chunks.iter().map(chunk_coord_json).collect::<Vec<_>>(),
        "lods": report.lods,
        "height_pages": report.height_pages,
        "layer_pages": report.layer_pages,
        "height_bytes": report.height_bytes,
        "layer_bytes": report.layer_bytes,
        "pages": report.height_pages + report.layer_pages,
        "bytes": report.height_bytes + report.layer_bytes,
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
