use super::*;

pub(super) struct TerrainStrokeApplyReport {
    #[allow(dead_code)]
    pub(super) mode: String,
    #[allow(dead_code)]
    pub(super) region: Option<Uuid>,
    #[allow(dead_code)]
    pub(super) lod: u8,
    pub(super) chunks: Vec<TerrainAffectedChunk>,
    pub(super) samples_evaluated: usize,
    pub(super) samples_changed: usize,
    pub(super) written_pages: usize,
    pub(super) written_bytes: u64,
    pub(super) min_height_m: f32,
    pub(super) max_height_m: f32,
    pub(super) page_deltas: Vec<history::TerrainPageDelta>,
    pub(super) manifest_changed: bool,
    pub(super) warnings: Vec<String>,
}

pub(super) fn max_stroke_pages_arg(command: &ParsedCommand) -> Result<usize, String> {
    Ok(
        usize_arg(command, &["max_pages", "max_stroke_pages", "max_chunks"])?
            .map(|value| value.max(1))
            .unwrap_or(usize::MAX),
    )
}

pub(super) fn stroke_touches_chunk(
    stroke: &TerrainBrushStroke,
    chunk_size: f32,
    chunk: ChunkCoord,
) -> bool {
    let min_x = chunk.x as f32 * chunk_size;
    let min_z = chunk.z as f32 * chunk_size;
    let max_x = min_x + chunk_size;
    let max_z = min_z + chunk_size;
    for center in stroke.dab_centers() {
        let nearest_x = center[0].clamp(min_x, max_x);
        let nearest_z = center[1].clamp(min_z, max_z);
        let dx = center[0] - nearest_x;
        let dz = center[1] - nearest_z;
        if dx * dx + dz * dz <= stroke.radius_m * stroke.radius_m {
            return true;
        }
    }
    false
}

pub(super) fn page_region_allows_chunk(
    manifest: &TerrainManifest,
    region: Option<Uuid>,
    chunk: ChunkCoord,
) -> Result<bool, String> {
    if let Some(region_uuid) = region {
        let Some(record) = manifest.region(region_uuid) else {
            return Err(format!("Region {region_uuid} does not exist."));
        };
        // Boundary chunks are shared between adjacent regions. A brush may
        // edit any page whose chunk overlaps its selected region; all owners
        // receive the same updated page record.
        let chunk_bounds = manifest.chunk_world_bounds(chunk);
        return Ok(record.bounds.overlaps_area(
            &chunk_bounds,
            raf_core::terrain::TERRAIN_REGION_BOUNDS_EPSILON,
        ));
    }
    Ok(true)
}

/// Builds the page a brush or paint tool edits when it does not exist yet.
///
/// An authored region starts as a flat canvas at the manifest base height.
/// Procedural generation is reserved for legacy/`procedural_surface` assets
/// and for an explicit bake; otherwise the first brush dab would materialize
/// a whole generated mountain that the author never painted.
pub(super) fn build_authoring_height_page(
    builder: &TerrainPageBuilder,
    manifest: &TerrainManifest,
    region: Option<Uuid>,
    chunk: ChunkCoord,
    lod: u8,
) -> Result<TerrainHeightPage, String> {
    if manifest.is_legacy_world() || manifest.procedural_surface {
        if let Some(region_uuid) = region {
            builder
                .build_region_height_page(region_uuid, chunk, lod)
                .map_err(|error| {
                    format!(
                        "Cannot build region height page ({}, {}) lod {lod}: {error}",
                        chunk.x, chunk.z
                    )
                })
        } else {
            builder.build_height_page(chunk, lod).map_err(|error| {
                format!(
                    "Cannot build height page ({}, {}) lod {lod}: {error}",
                    chunk.x, chunk.z
                )
            })
        }
    } else {
        builder.build_flat_height_page(chunk, lod).map_err(|error| {
            format!(
                "Cannot build flat authoring page ({}, {}) lod {lod}: {error}",
                chunk.x, chunk.z
            )
        })
    }
}

pub(super) fn apply_height_strokes(
    world: &mut TerrainWorld,
    region: Option<Uuid>,
    lod: u8,
    strokes: &[TerrainBrushStroke],
    dry_run: bool,
    max_pages: usize,
) -> Result<TerrainStrokeApplyReport, String> {
    if strokes.is_empty() {
        return Err("The brush stroke is empty.".to_string());
    }
    validate_lod(&world.manifest, lod)?;
    let builder = TerrainPageBuilder::new(world.manifest.clone())
        .map_err(|error| format!("Invalid terrain manifest: {error}"))?;
    let chunks_dir = terrain_chunks_dir(&world.manifest_path);
    let mut planned = BTreeSet::new();
    let mut warnings = Vec::new();
    for stroke in strokes {
        for chunk in plan_brush_chunks(
            &world.manifest,
            stroke.center_x,
            stroke.center_z,
            stroke.radius_m,
            max_pages,
        )? {
            if stroke_touches_chunk(stroke, world.manifest.chunk_size_m, chunk) {
                planned.insert(chunk);
            }
        }
    }
    if planned.len() > max_pages {
        return Err(format!(
            "Brush touches {} pages; the stroke limit is {max_pages}.",
            planned.len()
        ));
    }
    if planned.is_empty() {
        return Err("The brush does not touch any authored terrain chunk.".to_string());
    }
    let mut report = TerrainStrokeApplyReport {
        mode: strokes
            .first()
            .map(|stroke| stroke.mode.slug().to_string())
            .unwrap_or_else(|| "raise".to_string()),
        region,
        lod,
        chunks: Vec::new(),
        samples_evaluated: 0,
        samples_changed: 0,
        written_pages: 0,
        written_bytes: 0,
        min_height_m: f32::INFINITY,
        max_height_m: f32::NEG_INFINITY,
        page_deltas: Vec::new(),
        manifest_changed: false,
        warnings: Vec::new(),
    };
    for chunk in planned {
        if !page_region_allows_chunk(&world.manifest, region, chunk)? {
            warnings.push(format!(
                "Chunk ({}, {}) is owned by another region and was skipped.",
                chunk.x, chunk.z
            ));
            continue;
        }
        let path = height_page_path(&chunks_dir, chunk, lod);
        let existed = path.is_file();
        let mut page = if existed {
            read_baked_height_page(&chunks_dir, chunk, lod)
                .map_err(|error| format!("Cannot read height page '{}': {error}", path.display()))?
        } else {
            build_authoring_height_page(&builder, &world.manifest, region, chunk, lod)?
        };
        let before_bytes = if existed {
            std::fs::read(&path).ok()
        } else {
            None
        };
        let mut evaluated = 0usize;
        let mut changed_samples = 0usize;
        for stroke in strokes {
            if !stroke_touches_chunk(stroke, world.manifest.chunk_size_m, chunk) {
                continue;
            }
            let outcome = sculpt_height_page_brush(&mut page, stroke).map_err(|error| {
                format!(
                    "Sculpt failed for chunk ({}, {}): {error}",
                    chunk.x, chunk.z
                )
            })?;
            evaluated += outcome.samples_evaluated;
            changed_samples += outcome.samples_changed;
        }
        report.samples_evaluated += evaluated;
        report.samples_changed += changed_samples;
        let min = page
            .heights
            .iter()
            .map(|raw| {
                raf_core::terrain::dequantize_height_m(
                    *raw,
                    page.base_height_m,
                    page.height_scale_m,
                )
            })
            .fold(f32::INFINITY, f32::min);
        let max = page
            .heights
            .iter()
            .map(|raw| {
                raf_core::terrain::dequantize_height_m(
                    *raw,
                    page.base_height_m,
                    page.height_scale_m,
                )
            })
            .fold(f32::NEG_INFINITY, f32::max);
        if min.is_finite() {
            report.min_height_m = report.min_height_m.min(min);
            report.max_height_m = report.max_height_m.max(max);
        }
        if changed_samples > 0 {
            let after_bytes = page.to_bytes().map_err(|error| {
                format!("Cannot encode height page '{}': {error}", path.display())
            })?;
            if !dry_run {
                write_height_page(&path, &page).map_err(|error| {
                    format!("Cannot write height page '{}': {error}", path.display())
                })?;
                report.written_pages += 1;
                report.written_bytes = report
                    .written_bytes
                    .saturating_add(after_bytes.len() as u64);
                if let Some(region_uuid) = region {
                    let existing = world.manifest.page_record(region_uuid, chunk, lod).copied();
                    let record = TerrainRegionPage {
                        chunk_x: chunk.x,
                        chunk_z: chunk.z,
                        lod,
                        height_checksum: checksum32(
                            &after_bytes[raf_assets::terrain::TERRAIN_HEIGHT_PAGE_HEADER_BYTES..],
                        ),
                        layer_checksum: existing.and_then(|page| page.layer_checksum),
                        height_bytes: after_bytes.len() as u64,
                        layer_bytes: existing.map_or(0, |page| page.layer_bytes),
                        revision: existing.map_or(0, |page| page.revision).saturating_add(1),
                    };
                    world
                        .manifest
                        .register_page_everywhere(record)
                        .map_err(|error| format!("Cannot register shared terrain page: {error}"))?;
                    report.manifest_changed = true;
                }
                report.page_deltas.push(history::TerrainPageDelta {
                    path: path.clone(),
                    before: before_bytes,
                    after: Some(after_bytes),
                });
            }
        }
        report.chunks.push(TerrainAffectedChunk {
            x: chunk.x,
            z: chunk.z,
            lod,
            path: path.to_string_lossy().replace('\\', "/"),
            existed,
        });
    }
    if !report.min_height_m.is_finite() || !report.max_height_m.is_finite() {
        report.min_height_m = world.manifest.base_height_m;
        report.max_height_m = world.manifest.base_height_m;
    }
    report.warnings = warnings;
    Ok(report)
}

/// How one layer paint operation selects the samples it edits.
pub(super) enum LayerPaintTarget<'a> {
    /// Circular/scripted brush with the normal falloff and symmetry rules.
    Brush(&'a TerrainBrushStroke),
    /// Polyline/scripted brush dabs applied with the normal paint rules.
    BrushStrokes(&'a [TerrainBrushStroke]),
    /// Hard-edged fill: a radius (dabs/symmetry matter, falloff does not) or a
    /// clipped terrain-local rectangle when `stroke` is absent.
    Fill {
        stroke: Option<&'a TerrainBrushStroke>,
        bounds: Option<TerrainRegionBounds>,
        strength: f32,
    },
    /// Hard-edged polygon/lasso mask fill.
    MaskedFill {
        bounds: TerrainRegionBounds,
        points: &'a [[f32; 2]],
        strength: f32,
    },
}

fn masked_layer_fill(
    page: &mut TerrainLayerPage,
    points: &[[f32; 2]],
    bounds: &TerrainRegionBounds,
    layer_index: usize,
    strength: f32,
) -> Result<raf_assets::terrain::TerrainPageEditOutcome, String> {
    let layers = page.layer_count as usize;
    if layers == 0 || layer_index >= layers {
        return Err(format!(
            "Paint layer {layer_index} is outside 0..{layers}."
        ));
    }
    let grid = page.grid();
    let step = page.step_m;
    let strength = strength.clamp(0.0, 1.0);
    let mut evaluated = 0usize;
    let mut changed = 0usize;
    for iz in 0..grid {
        let z = page.origin_z + iz as f32 * step;
        for ix in 0..grid {
            let x = page.origin_x + ix as f32 * step;
            if !bounds.contains_point(x, z)
                || !raf_core::terrain::point_in_polygon(points, x, z)
            {
                continue;
            }
            let start = (iz * grid + ix) * layers;
            let mut weights = raf_core::terrain::decode_layer_weights(
                &page.weights[start..start + layers],
            );
            evaluated += 1;
            let target = weights[layer_index].clamp(0.0, 1.0);
            let added = (1.0 - target) * strength;
            weights[layer_index] = target + added;
            let others_total: f32 = weights
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != layer_index)
                .map(|(_, value)| value.max(0.0))
                .sum();
            if others_total > 1e-6 {
                let scale = ((others_total - added) / others_total).clamp(0.0, 1.0);
                for (index, value) in weights.iter_mut().enumerate() {
                    if index != layer_index {
                        *value = (*value * scale).clamp(0.0, 1.0);
                    }
                }
            } else if added > 0.0 {
                weights.fill(0.0);
                weights[layer_index] = 1.0;
            }
            let total: f32 = weights
                .iter()
                .copied()
                .filter(|value| value.is_finite())
                .sum();
            if total > 1e-6 {
                for value in &mut weights {
                    *value = (*value / total).clamp(0.0, 1.0);
                }
            }
            let quantized = raf_core::terrain::quantize_layer_weights(&weights);
            let after = &mut page.weights[start..start + layers];
            if after != quantized.as_slice() {
                after.copy_from_slice(&quantized);
                changed += 1;
            }
        }
    }
    Ok(raf_assets::terrain::TerrainPageEditOutcome {
        samples_evaluated: evaluated,
        samples_changed: changed,
        min_height_m: 0.0,
        max_height_m: 0.0,
    })
}

pub(super) fn apply_layer_paint(
    world: &mut TerrainWorld,
    region: Option<Uuid>,
    lod: u8,
    target: LayerPaintTarget<'_>,
    layer_index: usize,
    dry_run: bool,
    max_pages: usize,
) -> Result<TerrainStrokeApplyReport, String> {
    validate_lod(&world.manifest, lod)?;
    let builder = TerrainPageBuilder::new(world.manifest.clone())
        .map_err(|error| format!("Invalid terrain manifest: {error}"))?;
    let chunks_dir = terrain_chunks_dir(&world.manifest_path);
    let mut planned: Vec<ChunkCoord> = match &target {
        LayerPaintTarget::Brush(stroke) => plan_brush_chunks(
            &world.manifest,
            stroke.center_x,
            stroke.center_z,
            stroke.radius_m,
            max_pages,
        )?
        .into_iter()
        .filter(|chunk| stroke_touches_chunk(stroke, world.manifest.chunk_size_m, *chunk))
        .collect(),
        LayerPaintTarget::BrushStrokes(strokes) => {
            let mut set = BTreeSet::new();
            for stroke in *strokes {
                for chunk in plan_brush_chunks(
                    &world.manifest,
                    stroke.center_x,
                    stroke.center_z,
                    stroke.radius_m,
                    max_pages,
                )? {
                    if stroke_touches_chunk(stroke, world.manifest.chunk_size_m, chunk) {
                        set.insert(chunk);
                    }
                }
            }
            set.into_iter().collect()
        }
        LayerPaintTarget::Fill {
            stroke: Some(stroke),
            ..
        } => plan_brush_chunks(
            &world.manifest,
            stroke.center_x,
            stroke.center_z,
            stroke.radius_m,
            max_pages,
        )?
        .into_iter()
        .filter(|chunk| stroke_touches_chunk(stroke, world.manifest.chunk_size_m, *chunk))
        .collect(),
        LayerPaintTarget::Fill {
            bounds: Some(bounds),
            ..
        } => plan_fill_chunks(&world.manifest, bounds, max_pages)?,
        LayerPaintTarget::Fill { bounds: None, .. } => {
            return Err("Fill requires a radius or region bounds.".to_string())
        }
        LayerPaintTarget::MaskedFill { bounds, .. } => {
            plan_fill_chunks(&world.manifest, bounds, max_pages)?
        }
    };
    planned.sort_by_key(|chunk| (chunk.z, chunk.x));
    if planned.len() > max_pages {
        return Err(format!(
            "Paint touches {} pages; the stroke limit is {max_pages}.",
            planned.len()
        ));
    }
    if planned.is_empty() {
        return Err(match &target {
            LayerPaintTarget::Brush(_) | LayerPaintTarget::BrushStrokes(_) => {
                "The paint brush does not touch any authored terrain chunk.".to_string()
            }
            LayerPaintTarget::Fill { .. } | LayerPaintTarget::MaskedFill { .. } => {
                "The fill area does not touch any authored terrain chunk.".to_string()
            }
        });
    }
    let mode = match &target {
        LayerPaintTarget::Brush(_) | LayerPaintTarget::BrushStrokes(_) => "paint",
        LayerPaintTarget::Fill { .. } | LayerPaintTarget::MaskedFill { .. } => "fill",
    };
    let mut report = TerrainStrokeApplyReport {
        mode: mode.to_string(),
        region,
        lod,
        chunks: Vec::new(),
        samples_evaluated: 0,
        samples_changed: 0,
        written_pages: 0,
        written_bytes: 0,
        min_height_m: 0.0,
        max_height_m: 0.0,
        page_deltas: Vec::new(),
        manifest_changed: false,
        warnings: Vec::new(),
    };
    for chunk in planned {
        if !page_region_allows_chunk(&world.manifest, region, chunk)? {
            report.warnings.push(format!(
                "Chunk ({}, {}) is owned by another region and was skipped.",
                chunk.x, chunk.z
            ));
            continue;
        }
        let height_path = height_page_path(&chunks_dir, chunk, lod);
        let height_existed = height_path.is_file();
        let height_page = if height_existed {
            read_baked_height_page(&chunks_dir, chunk, lod).map_err(|error| {
                format!(
                    "Cannot read height page '{}': {error}",
                    height_path.display()
                )
            })?
        } else {
            build_authoring_height_page(&builder, &world.manifest, region, chunk, lod)?
        };
        let layer_defs = region
            .map(|region_uuid| world.manifest.region_layer_defs(region_uuid))
            .unwrap_or_else(|| world.manifest.layers.clone());
        if layer_defs.is_empty() {
            return Err(
                "Terrain region defines no material layers to paint. Add a layer stack first."
                    .to_string(),
            );
        }
        if layer_index >= layer_defs.len() {
            return Err(format!(
                "Paint layer {layer_index} is outside 0..{}.",
                layer_defs.len()
            ));
        }
        let layer_path = layer_page_path(&chunks_dir, chunk, lod);
        let layer_existed = layer_path.is_file();
        let layer_before = layer_existed
            .then(|| std::fs::read(&layer_path).ok())
            .flatten();
        let mut layer_page = if layer_existed {
            read_baked_layer_page(&chunks_dir, chunk, lod).map_err(|error| {
                format!("Cannot read layer page '{}': {error}", layer_path.display())
            })?
        } else {
            TerrainLayerPage::from_height_page(
                &height_page,
                &layer_defs,
                &world.manifest.auto_rules,
            )
            .map_err(|error| format!("Cannot build layer page: {error}"))?
        };
        if layer_page.layer_count as usize != layer_defs.len() {
            layer_page = TerrainLayerPage::from_height_page(
                &height_page,
                &layer_defs,
                &world.manifest.auto_rules,
            )
            .map_err(|error| format!("Cannot rebuild layer page: {error}"))?;
        }
        let outcome = match &target {
            LayerPaintTarget::Brush(stroke) => {
                paint_layer_page_brush(&mut layer_page, stroke, layer_index)
                    .map_err(|error| error.to_string())?
            }
            LayerPaintTarget::BrushStrokes(strokes) => {
                let mut combined = raf_assets::terrain::TerrainPageEditOutcome {
                    samples_evaluated: 0,
                    samples_changed: 0,
                    min_height_m: 0.0,
                    max_height_m: 0.0,
                };
                for stroke in *strokes {
                    if !stroke_touches_chunk(stroke, world.manifest.chunk_size_m, chunk) {
                        continue;
                    }
                    let part = paint_layer_page_brush(&mut layer_page, stroke, layer_index)
                        .map_err(|error| error.to_string())?;
                    combined.samples_evaluated += part.samples_evaluated;
                    combined.samples_changed += part.samples_changed;
                }
                combined
            }
            LayerPaintTarget::Fill {
                stroke: Some(stroke),
                strength,
                ..
            } => fill_layer_page_brush(&mut layer_page, stroke, layer_index, *strength)
                .map_err(|error| error.to_string())?,
            LayerPaintTarget::Fill {
                bounds, strength, ..
            } => fill_layer_page(&mut layer_page, layer_index, *strength, bounds.as_ref())
                .map_err(|error| error.to_string())?,
            LayerPaintTarget::MaskedFill {
                bounds,
                points,
                strength,
            } => masked_layer_fill(&mut layer_page, points, bounds, layer_index, *strength)?,
        };
        report.samples_evaluated += outcome.samples_evaluated;
        report.samples_changed += outcome.samples_changed;
        report.chunks.push(TerrainAffectedChunk {
            x: chunk.x,
            z: chunk.z,
            lod,
            path: layer_path.to_string_lossy().replace('\\', "/"),
            existed: layer_existed,
        });
        // A fill is also the authoring action for an empty region: when the
        // generated default weights already match the requested layer (layer 0
        // is the implicit default), still persist the missing height/layer
        // pages so the region stops being empty.
        let author_missing_fill_pages =
            matches!(
                &target,
                LayerPaintTarget::Fill { .. } | LayerPaintTarget::MaskedFill { .. }
            ) && (!height_existed || !layer_existed);
        if outcome.samples_changed == 0 && !author_missing_fill_pages {
            continue;
        }
        let layer_after = layer_page
            .to_bytes()
            .map_err(|error| format!("Cannot encode layer page: {error}"))?;
        let height_after = if height_existed {
            None
        } else {
            Some(
                height_page
                    .to_bytes()
                    .map_err(|error| format!("Cannot encode height page: {error}"))?,
            )
        };
        if !dry_run {
            if let Some(bytes) = &height_after {
                write_height_page(&height_path, &height_page)
                    .map_err(|error| format!("Cannot write height page: {error}"))?;
                report.page_deltas.push(history::TerrainPageDelta {
                    path: height_path.clone(),
                    before: None,
                    after: Some(bytes.clone()),
                });
                report.written_bytes = report.written_bytes.saturating_add(bytes.len() as u64);
            }
            write_layer_page(&layer_path, &layer_page)
                .map_err(|error| format!("Cannot write layer page: {error}"))?;
            report.page_deltas.push(history::TerrainPageDelta {
                path: layer_path.clone(),
                before: layer_before,
                after: Some(layer_after.clone()),
            });
            report.written_pages += 1;
            report.written_bytes = report
                .written_bytes
                .saturating_add(layer_after.len() as u64);
            if let Some(region_uuid) = region {
                let existing = world.manifest.page_record(region_uuid, chunk, lod).copied();
                let height_bytes = height_after
                    .as_ref()
                    .map(|bytes| bytes.len() as u64)
                    .or_else(|| existing.map(|page| page.height_bytes))
                    .unwrap_or(0);
                let record = TerrainRegionPage {
                    chunk_x: chunk.x,
                    chunk_z: chunk.z,
                    lod,
                    height_checksum: height_after.as_ref().map_or_else(
                        || existing.map_or(0, |page| page.height_checksum),
                        |bytes| {
                            checksum32(
                                &bytes[raf_assets::terrain::TERRAIN_HEIGHT_PAGE_HEADER_BYTES..],
                            )
                        },
                    ),
                    layer_checksum: Some(checksum32(
                        &layer_after[raf_assets::terrain::TERRAIN_LAYER_PAGE_HEADER_BYTES..],
                    )),
                    height_bytes,
                    layer_bytes: layer_after.len() as u64,
                    revision: existing.map_or(0, |page| page.revision).saturating_add(1),
                };
                world
                    .manifest
                    .register_page_everywhere(record)
                    .map_err(|error| format!("Cannot register shared paint page: {error}"))?;
                report.manifest_changed = true;
            }
        }
    }
    Ok(report)
}

pub(super) fn region_for_point(
    manifest: &TerrainManifest,
    command: &ParsedCommand,
    x: f32,
    z: f32,
) -> Result<Option<Uuid>, String> {
    if manifest.is_legacy_world() {
        return Ok(None);
    }
    let regions = selected_regions(manifest, command)?;
    let region_uuid = if region_reference(command).is_some() {
        regions[0]
    } else {
        region_at(&manifest.regions, x, z)
            .map(|region| region.uuid)
            .ok_or_else(|| {
                format!("Brush center ({x}, {z}) is outside every terrain region.")
            })?
    };
    let region = manifest
        .region(region_uuid)
        .ok_or_else(|| format!("Region {region_uuid} does not exist."))?;
    if !region.contains_point(x, z) {
        return Err(format!(
            "Brush center ({x}, {z}) is outside region '{}'.",
            region.name
        ));
    }
    Ok(Some(region_uuid))
}

pub(super) fn region_for_stroke(
    manifest: &TerrainManifest,
    command: &ParsedCommand,
    stroke: &TerrainBrushStroke,
) -> Result<Option<Uuid>, String> {
    region_for_point(manifest, command, stroke.center_x, stroke.center_z)
}
