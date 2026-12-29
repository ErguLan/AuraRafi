use super::*;

pub(super) fn run_debug(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: Option<&SceneGraph>,
) -> Result<CommandOutput, String> {
    let root = open_project(project_root)?;
    let world = load_world(command, project_root, scene, false)?;
    let summary = describe_asset(root, &world.reference)?;
    let max_pages = usize_arg(command, &["max_pages"])?
        .unwrap_or(TERRAIN_COMMAND_DEFAULT_DEBUG_PAGES)
        .max(1);
    let region_filter = if let Some(reference) = region_reference(command) {
        Some(find_region_record(&world.manifest, reference)?.uuid)
    } else {
        None
    };
    let lod_filter = lod_arg(command)?;
    if let Some(lod) = lod_filter {
        validate_lod(&world.manifest, lod)?;
    }
    let chunks_dir = terrain_chunks_dir(&world.manifest_path);
    let mut inspected = 0usize;
    let mut missing = 0usize;
    let mut min_height = f32::INFINITY;
    let mut max_height = f32::NEG_INFINITY;
    let mut height_samples = 0usize;
    let mut layer_samples = 0usize;
    let mut invalid_layer_samples = 0usize;
    let mut records: Vec<(Uuid, TerrainRegionPage)> = world
        .manifest
        .all_region_pages()
        .filter(|(_, page)| lod_filter.map_or(true, |lod| page.lod == lod))
        .filter(|(owner, _)| region_filter.map_or(true, |region| *owner == region))
        .map(|(region, page)| (region, *page))
        .collect();
    if records.is_empty()
        && region_filter.is_none()
        && (world.manifest.is_legacy_world() || world.manifest.procedural_surface)
    {
        // Legacy worlds have no page records. Inspect the bounded grid so old
        // diagnostics keep working.
        let builder = TerrainPageBuilder::new(world.manifest.clone())
            .map_err(|error| format!("Invalid terrain manifest: {error}"))?;
        let side = builder.chunks_per_side() as i32;
        let lods: Vec<u8> = match lod_filter {
            Some(lod) => vec![lod],
            None => (0..=builder.max_lod()).collect(),
        };
        'outer: for lod in lods {
            for z in 0..side {
                for x in 0..side {
                    if inspected >= max_pages {
                        break 'outer;
                    }
                    records.push((
                        Uuid::nil(),
                        TerrainRegionPage {
                            chunk_x: x,
                            chunk_z: z,
                            lod,
                            ..TerrainRegionPage::default()
                        },
                    ));
                }
            }
        }
    }
    records.sort_by_key(|(_, page)| (page.chunk_z, page.chunk_x, page.lod));
    for (_, record) in records.iter().take(max_pages) {
        let chunk = ChunkCoord::new(record.chunk_x, record.chunk_z);
        let path = height_page_path(&chunks_dir, chunk, record.lod);
        if !path.is_file() {
            missing += 1;
            inspected += 1;
            continue;
        }
        let page = read_baked_height_page(&chunks_dir, chunk, record.lod)
            .map_err(|error| format!("Cannot read page '{}': {error}", path.display()))?;
        inspected += 1;
        for height in page.heights.iter() {
            let value = raf_core::terrain::dequantize_height_m(
                *height,
                page.base_height_m,
                page.height_scale_m,
            );
            if value.is_finite() {
                min_height = min_height.min(value);
                max_height = max_height.max(value);
                height_samples += 1;
            }
        }
        if let Ok(layer_page) = read_baked_layer_page(&chunks_dir, chunk, record.lod) {
            let layers = layer_page.layer_count as usize;
            for sample in layer_page.weights.chunks_exact(layers.max(1)) {
                layer_samples += 1;
                let sum: i32 = sample.iter().map(|value| i32::from(*value)).sum();
                if sum.abs_diff(255) > 1 {
                    invalid_layer_samples += 1;
                }
            }
        }
    }
    let mut orphan_files = 0usize;
    if world.manifest.region_model {
        if let Ok(entries) = std::fs::read_dir(&chunks_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|extension| extension.to_str()) != Some("rth") {
                    continue;
                }
                let Some(name) = path.file_stem().and_then(|name| name.to_str()) else {
                    continue;
                };
                let mut parts = name.split('_');
                if parts.next() != Some("chunk") {
                    continue;
                }
                let x = parts.next().and_then(|value| value.parse::<i32>().ok());
                let z = parts.next().and_then(|value| value.parse::<i32>().ok());
                let lod = parts
                    .next()
                    .and_then(|value| value.strip_prefix("lod"))
                    .and_then(|value| value.parse::<u8>().ok());
                if let (Some(x), Some(z), Some(lod)) = (x, z, lod) {
                    let chunk = ChunkCoord::new(x, z);
                    if world.manifest.page_owner(chunk, lod).is_none() {
                        orphan_files += 1;
                    }
                }
            }
        }
    }
    let mut brush = Value::Null;
    if let (Ok(x), Ok(z)) = (
        required_f32(command, &["x", "center_x"]),
        required_f32(command, &["z", "center_z"]),
    ) {
        if let Some(radius) = f32_arg(command, &["radius", "radius_m"])? {
            let chunks =
                plan_brush_chunks(&world.manifest, x, z, radius, max_chunks_arg(command)?)?;
            brush = json!({
                "x": x,
                "z": z,
                "radius_m": radius,
                "chunks": chunks.iter().map(chunk_coord_json).collect::<Vec<_>>(),
            });
        }
    }
    let (undo_records, redo_records, history_bytes) = history::history_stats();
    let layout_error = if world.manifest.regions.is_empty() {
        None
    } else {
        raf_core::terrain::validate_region_layout_for_extent(
            &world.manifest.regions,
            world.manifest.size_m,
            world.manifest.extent,
        )
        .err()
    };
    let empty_regions = world
        .manifest
        .regions
        .iter()
        .filter(|region| region.pages.is_empty())
        .count();
    let lines = vec![
        format!(
            "Debug {}: {} page(s) inspected, {} missing, height {:.2}..{:.2} m",
            world.reference,
            inspected,
            missing,
            if min_height.is_finite() {
                min_height
            } else {
                0.0
            },
            if max_height.is_finite() {
                max_height
            } else {
                0.0
            }
        ),
        format!(
            "Regions: {} ({} empty), orphan files: {}, history {}+{} records/{} bytes",
            world.manifest.regions.len(),
            empty_regions,
            orphan_files,
            undo_records,
            redo_records,
            history_bytes
        ),
        format!(
            "Layer samples: {} ({invalid_layer_samples} invalid sums), expected pages {} / {}",
            layer_samples, summary.expected_height_pages, summary.expected_layer_pages
        ),
    ];
    let data = json!({
        "ok": true,
        "path": world.reference,
        "summary": summary_json(&summary),
        "regions": region_rows(&world.manifest),
        "empty_regions": empty_regions,
        "orphan_page_files": orphan_files,
        "extent": world.manifest.extent.as_str(),
        "endless": world.manifest.is_endless(),
        "region": region_filter.map(|uuid| uuid.to_string()),
        "lod": lod_filter,
        "layout_error": layout_error,
        "inspected_pages": inspected,
        "missing_pages": missing,
        "height_samples": height_samples,
        "height_min_m": if min_height.is_finite() { Some(min_height) } else { None },
        "height_max_m": if max_height.is_finite() { Some(max_height) } else { None },
        "layer_samples": layer_samples,
        "invalid_layer_samples": invalid_layer_samples,
        "history": {
            "undo": undo_records,
            "redo": redo_records,
            "bytes": history_bytes,
        },
        "brush": brush,
        "debug_viewport": "chunk-grid and brush gizmo require a viewport overlay hook; statistics are live.",
        "scene_changed": false,
    });
    Ok(CommandOutput::info(command.name.clone(), lines, data))
}

pub(super) fn run_brush_preview(
    command: &ParsedCommand,
    project_root: Option<&Path>,
) -> Result<CommandOutput, String> {
    let root = open_project(project_root)?;
    let size = usize_arg(command, &["size", "px", "resolution"])?
        .unwrap_or(TERRAIN_PREVIEW_DEFAULT_PX as usize)
        .clamp(
            TERRAIN_PREVIEW_MIN_PX as usize,
            TERRAIN_PREVIEW_MAX_PX as usize,
        ) as u32;
    let embed = bool_arg(command, &["embed", "embed_pixels"])?.unwrap_or(false);
    let requested: Vec<String> = if let Some(preset) = string_arg(command, &["preset", "id"]) {
        vec![preset]
    } else {
        raf_core::terrain::TERRAIN_PRESET_IDS
            .iter()
            .take(TERRAIN_COMMAND_MAX_PREVIEWS)
            .map(|id| (*id).to_string())
            .collect()
    };
    if requested.len() > TERRAIN_COMMAND_MAX_PREVIEWS {
        return Err(format!(
            "brush_preview supports at most {TERRAIN_COMMAND_MAX_PREVIEWS} previews per call."
        ));
    }
    let mut rows = Vec::new();
    let mut total_bytes = 0u64;
    for preset in requested {
        let encoded = render_and_cache_preview(root, &preset, size)
            .map_err(|error| format!("Preview '{preset}' failed: {error}"))?;
        total_bytes = total_bytes.saturating_add(encoded.png_bytes.len() as u64);
        let mut row = json!({
            "preset": encoded.preview.preset,
            "width": encoded.preview.width,
            "height": encoded.preview.height,
            "hash": format!("{:016x}", encoded.preview.hash),
            "min_height_m": encoded.preview.min_height_m,
            "max_height_m": encoded.preview.max_height_m,
            "png_path": preview_cache_relative_path(root, &encoded.png_path),
            "png_bytes": encoded.png_bytes.len(),
            "unique_colors": count_unique_rgba(&encoded.preview.rgba),
        });
        if embed {
            row["rgba_base64"] = Value::String(base64_encode(&encoded.preview.rgba));
        }
        rows.push(row);
    }
    let data = json!({
        "ok": true,
        "cache_dir": TERRAIN_PREVIEW_CACHE_DIR,
        "size": size,
        "count": rows.len(),
        "total_png_bytes": total_bytes,
        "previews": rows,
        "presets": terrain_preset_rows(),
        "scene_changed": false,
    });
    Ok(CommandOutput::info(
        command.name.clone(),
        vec![
            format!(
                "Generated {} shaded-relief preset preview(s) at {size}×{size} px.",
                data["count"].as_u64().unwrap_or(0)
            ),
            "Previews are CPU-rendered from the actual stamp dabs and cached by pixel hash."
                .to_string(),
        ],
        data,
    ))
}

pub(super) fn count_unique_rgba(rgba: &[u8]) -> usize {
    let mut colors = std::collections::BTreeSet::new();
    for pixel in rgba.chunks_exact(4) {
        colors.insert((pixel[0], pixel[1], pixel[2], pixel[3]));
        if colors.len() >= 4096 {
            break;
        }
    }
    colors.len()
}

pub(super) fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let value = (b0 << 16) | (b1 << 8) | b2;
        output.push(TABLE[((value >> 18) & 0x3f) as usize] as char);
        output.push(TABLE[((value >> 12) & 0x3f) as usize] as char);
        output.push(if chunk.len() > 1 {
            TABLE[((value >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            TABLE[(value & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    output
}
