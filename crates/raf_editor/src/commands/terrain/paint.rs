use super::*;

fn paint_shape_clip(manifest: &TerrainManifest, region: Option<Uuid>) -> TerrainRegionBounds {
    if let Some(region_uuid) = region {
        if let Some(record) = manifest.region(region_uuid) {
            return record.bounds;
        }
    }
    if manifest.is_endless() {
        TerrainRegionBounds::new(
            -TERRAIN_ENDLESS_MAX_COORD_M,
            -TERRAIN_ENDLESS_MAX_COORD_M,
            TERRAIN_ENDLESS_MAX_COORD_M,
            TERRAIN_ENDLESS_MAX_COORD_M,
        )
    } else {
        TerrainRegionBounds::new(0.0, 0.0, manifest.size_m, manifest.size_m)
    }
}

pub(super) fn run_paint(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    if let Some(shape) = detect_polygon_shape(command)? {
        return run_paint_polygon(command, project_root, scene, dry_run, shape);
    }
    if let Some(shape) = detect_path_shape(command)? {
        return run_paint_path(command, project_root, scene, dry_run, shape);
    }
    if bool_arg(command, &["fill"])?.unwrap_or(false) {
        run_paint_fill(command, project_root, scene, dry_run)
    } else {
        run_paint_brush(command, project_root, scene, dry_run)
    }
}

pub(super) fn run_paint_path(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
    shape: ShapeInput,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let lod = lod_arg(command)?.unwrap_or(0);
    validate_lod(&world.manifest, lod)?;
    let region = region_for_shape_points(&world.manifest, command, &shape.points)?;
    let clip = paint_shape_clip(&world.manifest, region);
    let mut strength = f32_arg(command, &["strength"])?.unwrap_or(0.5);
    if !(0.0..=1.0).contains(&strength) {
        return Err("Paint strength must be within 0..=1.".to_string());
    }
    strength = strength.clamp(0.0, 1.0);
    let radius = f32_arg(command, &["radius", "radius_m"])?.unwrap_or(2.0);
    let first = shape
        .points
        .first()
        .copied()
        .ok_or_else(|| "Polyline path has no points.".to_string())?;
    let base = build_brush_stroke(
        command,
        &world.manifest,
        first[0],
        first[1],
        radius,
        TerrainBrushMode::Raise,
        strength,
    )?;
    let spacing = f32_arg(command, &["spacing", "spacing_m"])?
        .map(|value| {
            if value.is_finite() && value > 0.0 {
                Ok(value)
            } else {
                Err("spacing must be finite and positive.".to_string())
            }
        })
        .transpose()?
        .unwrap_or_else(|| (radius * 0.25).max(0.05));
    let dabs = path_dab_points(&shape.points, shape.closed, spacing);
    if dabs.is_empty() {
        return Err("The paint path has no usable segments.".to_string());
    }
    let mut strokes = Vec::with_capacity(dabs.len());
    for dab in dabs {
        if !clip.contains_point(dab[0], dab[1]) {
            continue;
        }
        let mut stroke = base.clone();
        stroke.center_x = dab[0];
        stroke.center_z = dab[1];
        stroke.bounds = Some(match stroke.bounds {
            Some(existing) => intersect_bounds(existing, clip).ok_or_else(|| {
                "stroke_bounds does not overlap the selected terrain region.".to_string()
            })?,
            None => clip,
        });
        stroke.validate()?;
        strokes.push(stroke);
    }
    if strokes.is_empty() {
        return Err("The paint path does not touch the editable terrain region.".to_string());
    }
    let (layer_index, layer_id, layer_name) =
        paint_layer_selection(command, &world.manifest, region)?;
    let max_pages = max_stroke_pages_arg(command)?;
    let mut report = apply_layer_paint(
        &mut world,
        region,
        lod,
        LayerPaintTarget::BrushStrokes(&strokes),
        layer_index,
        dry_run,
        max_pages,
    )?;
    if lod > 0 {
        report.warnings.push(
            "Only the requested LOD layer page was edited; LOD0 paint was not rebuilt.".to_string(),
        );
    }
    let after_manifest = manifest_string(&world.manifest)?;
    let changed = !dry_run && report.written_pages > 0;
    let token = if changed {
        if report.manifest_changed {
            world.save()?;
        }
        history::record_stroke(
            &world.manifest_path,
            &world.manifest_path,
            string_arg(command, &["stroke_id", "stroke"]).as_deref(),
            before_manifest,
            after_manifest,
            report.page_deltas.clone(),
            format!("terrain.paint path {layer_name}"),
        )
        .ok()
        .map(|token| token.to_string())
    } else {
        None
    };
    if changed {
        stroke::forget_pages(&world.manifest_path);
    }
    let data = json!({
        "ok": true,
        "path": world.reference,
        "dry_run": dry_run,
        "fill": false,
        "mode": "brush",
        "shape": shape.json(),
        "lod": lod,
        "region": region.map(|uuid| uuid.to_string()),
        "layer": layer_index,
        "layer_id": layer_id,
        "layer_name": layer_name,
        "strength": strength,
        "radius_m": radius,
        "center": first,
        "chunks": report.chunks.iter().map(chunk_json).collect::<Vec<_>>(),
        "samples": report.samples_evaluated,
        "changed_samples": report.samples_changed,
        "written_pages": report.written_pages,
        "written_bytes": report.written_bytes,
        "undo_token": token,
        "warnings": report.warnings,
        "scene_changed": false,
    });
    let lines = vec![format!(
        "{} layer '{}' along a {} point path on {}: {} page(s), {} samples changed",
        if dry_run { "Previewed paint" } else { "Painted" },
        layer_name,
        shape.points.len(),
        world.reference,
        report.chunks.len(),
        report.samples_changed
    )];
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        lines,
        data,
        changed,
    ))
}

pub(super) fn run_paint_polygon(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
    shape: ShapeInput,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let lod = lod_arg(command)?.unwrap_or(0);
    validate_lod(&world.manifest, lod)?;
    validate_polygon_points(
        &shape.points,
        if shape.mode == "lasso" {
            "Paint lasso"
        } else {
            "Paint polygon"
        },
    )?;
    let region = region_for_shape_points(&world.manifest, command, &shape.points)?;
    let clip = paint_shape_clip(&world.manifest, region);
    let clip_bounds = clip_polygon_bounds(
        &shape.points,
        clip,
        if shape.mode == "lasso" {
            "Paint lasso"
        } else {
            "Paint polygon"
        },
    )?;
    let strength = f32_arg(command, &["fill_strength", "strength"])?.unwrap_or(1.0);
    if !(0.0..=1.0).contains(&strength) {
        return Err("Fill strength must be within 0..=1.".to_string());
    }
    let strength = strength.clamp(0.0, 1.0);
    let (layer_index, layer_id, layer_name) =
        paint_layer_selection(command, &world.manifest, region)?;
    let max_pages = max_stroke_pages_arg(command)?;
    let mut report = apply_layer_paint(
        &mut world,
        region,
        lod,
        LayerPaintTarget::MaskedFill {
            bounds: clip_bounds,
            points: &shape.points,
            strength,
        },
        layer_index,
        dry_run,
        max_pages,
    )?;
    if lod > 0 {
        report.warnings.push(
            "Only the requested LOD layer page was edited; LOD0 fill was not rebuilt.".to_string(),
        );
    }
    let after_manifest = manifest_string(&world.manifest)?;
    let changed = !dry_run && report.written_pages > 0;
    let token = if changed {
        if report.manifest_changed {
            world.save()?;
        }
        history::record_stroke(
            &world.manifest_path,
            &world.manifest_path,
            string_arg(command, &["stroke_id", "stroke"]).as_deref(),
            before_manifest,
            after_manifest,
            report.page_deltas.clone(),
            format!("terrain.paint {} {layer_name}", shape.mode),
        )
        .ok()
        .map(|token| token.to_string())
    } else {
        None
    };
    if changed {
        stroke::forget_pages(&world.manifest_path);
    }
    let region_row = region
        .and_then(|uuid| world.manifest.region(uuid))
        .map(region_json);
    let data = json!({
        "ok": true,
        "path": world.reference,
        "dry_run": dry_run,
        "fill": true,
        "mode": "fill",
        "fill_scope": shape.mode,
        "shape": shape.json(),
        "lod": lod,
        "region": region.map(|uuid| uuid.to_string()),
        "region_info": region_row,
        "layer": layer_index,
        "layer_id": layer_id,
        "layer_name": layer_name,
        "strength": strength,
        "bounds": [
            clip_bounds.min_x,
            clip_bounds.min_z,
            clip_bounds.max_x,
            clip_bounds.max_z
        ],
        "chunks": report.chunks.iter().map(chunk_json).collect::<Vec<_>>(),
        "samples": report.samples_evaluated,
        "changed_samples": report.samples_changed,
        "written_pages": report.written_pages,
        "written_bytes": report.written_bytes,
        "undo_token": token,
        "warnings": report.warnings,
        "scene_changed": false,
    });
    let lines = vec![format!(
        "{} layer '{}' inside a {} mask on {}: {} page(s), {} samples evaluated, {} changed",
        if dry_run {
            "Previewed masked fill"
        } else {
            "Filled"
        },
        layer_name,
        shape.mode,
        world.reference,
        report.chunks.len(),
        report.samples_evaluated,
        report.samples_changed
    )];
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        lines,
        data,
        changed,
    ))
}

pub(super) fn run_paint_brush(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let lod = lod_arg(command)?.unwrap_or(0);
    validate_lod(&world.manifest, lod)?;
    let x = required_f32(command, &["x", "center_x"])?;
    let z = required_f32(command, &["z", "center_z"])?;
    let radius = f32_arg(command, &["radius", "radius_m"])?.unwrap_or(2.0);
    let mut strength = f32_arg(command, &["strength"])?.unwrap_or(0.5);
    if !(0.0..=1.0).contains(&strength) {
        return Err("Paint strength must be within 0..=1.".to_string());
    }
    strength = strength.clamp(0.0, 1.0);
    let base_stroke = build_brush_stroke(
        command,
        &world.manifest,
        x,
        z,
        radius,
        TerrainBrushMode::Raise,
        strength,
    )?;
    let region = region_for_stroke(&world.manifest, command, &base_stroke)?;
    let (layer_index, layer_id, layer_name) =
        paint_layer_selection(command, &world.manifest, region)?;
    let max_pages = max_stroke_pages_arg(command)?;
    let mut report = apply_layer_paint(
        &mut world,
        region,
        lod,
        LayerPaintTarget::Brush(&base_stroke),
        layer_index,
        dry_run,
        max_pages,
    )?;
    if lod > 0 {
        report.warnings.push(
            "Only the requested LOD layer page was edited; LOD0 paint was not rebuilt.".to_string(),
        );
    }
    let after_manifest = manifest_string(&world.manifest)?;
    let changed = !dry_run && report.written_pages > 0;
    let token = if changed {
        if report.manifest_changed {
            world.save()?;
        }
        history::record_stroke(
            &world.manifest_path,
            &world.manifest_path,
            string_arg(command, &["stroke_id", "stroke"]).as_deref(),
            before_manifest,
            after_manifest,
            report.page_deltas.clone(),
            format!("terrain.paint {layer_name}"),
        )
        .ok()
        .map(|token| token.to_string())
    } else {
        None
    };
    let data = json!({
        "ok": true,
        "path": world.reference,
        "dry_run": dry_run,
        "fill": false,
        "mode": "brush",
        "shape": Value::Null,
        "lod": lod,
        "region": region.map(|uuid| uuid.to_string()),
        "layer": layer_index,
        "layer_id": layer_id,
        "layer_name": layer_name,
        "strength": strength,
        "radius_m": radius,
        "center": [x, z],
        "chunks": report.chunks.iter().map(chunk_json).collect::<Vec<_>>(),
        "samples": report.samples_evaluated,
        "changed_samples": report.samples_changed,
        "written_pages": report.written_pages,
        "written_bytes": report.written_bytes,
        "undo_token": token,
        "warnings": report.warnings,
        "scene_changed": false,
    });
    let lines = vec![format!(
        "{} layer '{}' on {}: {} page(s), {} samples evaluated, {} changed",
        if dry_run {
            "Previewed paint"
        } else {
            "Painted"
        },
        layer_name,
        world.reference,
        report.chunks.len(),
        report.samples_evaluated,
        report.samples_changed
    )];
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        lines,
        data,
        changed,
    ))
}

/// Fill one layer with hard-edged normalized weights.
///
/// Exact contract (also reported to UI callers):
///
/// * `fill=true` without `x`/`z`/`radius` fills the whole selected region. A
///   legacy world with no region records fills the whole terrain.
/// * `fill=true` with `x`, `z` and `radius` fills a circular area. The area is
///   clipped to the selected region and to `stroke_bounds` when provided.
/// * `strength` is the normalized blend toward one-hot weights for the chosen
///   layer and defaults to `1` (full fill).
/// * `max_pages` bounds every fill only when explicitly supplied; omit it to
///   cover the full selection without an implicit cap.
/// * Filling an empty region authors missing height/layer pages even when the
///   requested layer already matches the generated default (layer 0).
///
/// The result reports `fill=true`, `mode="fill"`, `fill_scope` (`region`,
/// `world` or `radius`), `center`, `radius_m`, the clipped `clip_bounds`, the
/// effective `bounds` (circle bounding box for a radius fill, region/world
/// bounds otherwise), the layer identity, page/sample counters and an
/// `undo_token`.
pub(super) fn run_paint_fill(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let lod = lod_arg(command)?.unwrap_or(0);
    validate_lod(&world.manifest, lod)?;
    let strength = f32_arg(command, &["fill_strength", "strength"])?.unwrap_or(1.0);
    if !(0.0..=1.0).contains(&strength) {
        return Err("Fill strength must be within 0..=1.".to_string());
    }
    let strength = strength.clamp(0.0, 1.0);
    let max_pages = usize_arg(command, &["max_pages", "max_stroke_pages"])?
        .map(|value| value.max(1))
        .unwrap_or(usize::MAX);
    let x = f32_arg(command, &["x", "center_x"])?;
    let z = f32_arg(command, &["z", "center_z"])?;
    let radius = f32_arg(command, &["radius", "radius_m"])?;
    let terrain_bounds = if world.manifest.is_endless() {
        TerrainRegionBounds::new(
            -TERRAIN_ENDLESS_MAX_COORD_M,
            -TERRAIN_ENDLESS_MAX_COORD_M,
            TERRAIN_ENDLESS_MAX_COORD_M,
            TERRAIN_ENDLESS_MAX_COORD_M,
        )
    } else {
        TerrainRegionBounds::new(0.0, 0.0, world.manifest.size_m, world.manifest.size_m)
    };
    let mut stroke = None;
    let region;
    let fill_scope;
    let center;
    let radius_m;
    let fill_bounds;
    if radius.is_some() || x.is_some() || z.is_some() {
        let Some(radius) = radius else {
            return Err(
                "fill=true with a brush requires x, z and radius=<meters>; omit x/z/radius to fill the whole selected region."
                    .to_string(),
            );
        };
        let (Some(x), Some(z)) = (x, z) else {
            return Err("fill=true with radius requires both x and z.".to_string());
        };
        let mut base = build_brush_stroke(
            command,
            &world.manifest,
            x,
            z,
            radius,
            TerrainBrushMode::Raise,
            1.0,
        )?;
        region = region_for_stroke(&world.manifest, command, &base)?;
        let clip = region
            .and_then(|uuid| world.manifest.region(uuid))
            .map(|record| record.bounds)
            .unwrap_or(terrain_bounds);
        let clipped = match base.bounds {
            Some(bounds) => intersect_fill_bounds(bounds, clip),
            None => Some(clip),
        };
        let Some(clipped) = clipped else {
            return Err("The fill radius and clip bounds do not overlap the region.".to_string());
        };
        base.bounds = Some(clipped);
        fill_bounds = clipped;
        center = Some([x, z]);
        radius_m = Some(radius);
        fill_scope = "radius";
        stroke = Some(base);
    } else {
        region = if world.manifest.is_legacy_world() {
            if world.manifest.is_endless() {
                return Err(
                    "Endless terrain fill requires region, bounds or x/z/radius selection."
                        .to_string(),
                );
            }
            None
        } else {
            let mut regions = selected_regions(&world.manifest, command)?;
            if regions.len() != 1 {
                return Err(
                    "Fill exactly one region at a time: pass region=<uuid|name> or x/z with a radius."
                        .to_string(),
                );
            }
            Some(regions.remove(0))
        };
        fill_bounds = region
            .and_then(|uuid| world.manifest.region(uuid))
            .map(|record| record.bounds)
            .unwrap_or(terrain_bounds);
        center = None;
        radius_m = None;
        fill_scope = if region.is_some() { "region" } else { "world" };
    }
    if !fill_bounds.is_finite()
        || fill_bounds.width() <= TERRAIN_REGION_BOUNDS_EPSILON
        || fill_bounds.height() <= TERRAIN_REGION_BOUNDS_EPSILON
    {
        return Err("The fill area is empty.".to_string());
    }
    let (layer_index, layer_id, layer_name) =
        paint_layer_selection(command, &world.manifest, region)?;
    let layer_count = region
        .map(|uuid| world.manifest.region_layer_defs(uuid).len())
        .filter(|count| *count > 0)
        .unwrap_or(world.manifest.layers.len());
    let target = LayerPaintTarget::Fill {
        stroke: stroke.as_ref(),
        bounds: if stroke.is_some() {
            None
        } else {
            Some(fill_bounds)
        },
        strength,
    };
    let mut report = apply_layer_paint(
        &mut world,
        region,
        lod,
        target,
        layer_index,
        dry_run,
        max_pages,
    )?;
    if lod > 0 {
        report.warnings.push(
            "Only the requested LOD layer page was edited; LOD0 fill was not rebuilt.".to_string(),
        );
    }
    let after_manifest = manifest_string(&world.manifest)?;
    let changed = !dry_run && report.written_pages > 0;
    let token = if changed {
        if report.manifest_changed {
            world.save()?;
        }
        history::record_stroke(
            &world.manifest_path,
            &world.manifest_path,
            string_arg(command, &["stroke_id", "stroke"]).as_deref(),
            before_manifest,
            after_manifest,
            report.page_deltas.clone(),
            format!("terrain.paint fill {layer_name}"),
        )
        .ok()
        .map(|token| token.to_string())
    } else {
        None
    };
    if changed {
        stroke::forget_pages(&world.manifest_path);
    }
    let region_row = region
        .and_then(|uuid| world.manifest.region(uuid))
        .map(region_json);
    let effective_bounds = match (center, radius_m) {
        (Some(center), Some(radius)) => intersect_fill_bounds(
            TerrainRegionBounds::from_center_size(center[0], center[1], radius * 2.0, radius * 2.0),
            fill_bounds,
        )
        .unwrap_or(fill_bounds),
        _ => fill_bounds,
    };
    let data = json!({
        "ok": true,
        "path": world.reference,
        "dry_run": dry_run,
        "fill": true,
        "mode": "fill",
        "fill_scope": fill_scope,
        "shape": Value::Null,
        "lod": lod,
        "region": region.map(|uuid| uuid.to_string()),
        "region_info": region_row,
        "layer": layer_index,
        "layer_id": layer_id,
        "layer_name": layer_name,
        "layer_count": layer_count,
        "strength": strength,
        "radius_m": radius_m,
        "center": center,
        "bounds": [effective_bounds.min_x, effective_bounds.min_z, effective_bounds.max_x, effective_bounds.max_z],
        "clip_bounds": [fill_bounds.min_x, fill_bounds.min_z, fill_bounds.max_x, fill_bounds.max_z],
        "chunks": report.chunks.iter().map(chunk_json).collect::<Vec<_>>(),
        "samples": report.samples_evaluated,
        "changed_samples": report.samples_changed,
        "written_pages": report.written_pages,
        "written_bytes": report.written_bytes,
        "undo_token": token,
        "warnings": report.warnings,
        "scene_changed": false,
    });
    let lines = vec![
        format!(
            "{} layer '{}' on {} ({} fill): {} page(s), {} samples evaluated, {} changed",
            if dry_run { "Previewed fill" } else { "Filled" },
            layer_name,
            world.reference,
            fill_scope,
            report.chunks.len(),
            report.samples_evaluated,
            report.samples_changed
        ),
        format!(
            "Fill bounds [{:.2}, {:.2}]..[{:.2}, {:.2}] m; {} page(s), {} bytes written",
            fill_bounds.min_x,
            fill_bounds.min_z,
            fill_bounds.max_x,
            fill_bounds.max_z,
            report.written_pages,
            report.written_bytes
        ),
    ];
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        lines,
        data,
        changed,
    ))
}

/// Intersect two terrain-local rectangles; `None` means no positive-area
/// overlap. Used to keep a radius fill inside its owning region.
pub(super) fn intersect_fill_bounds(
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

pub(super) fn paint_layer_selection(
    command: &ParsedCommand,
    manifest: &TerrainManifest,
    region: Option<Uuid>,
) -> Result<(usize, String, String), String> {
    let layers: Vec<TerrainLayerPreset> = if let Some(region_uuid) = region {
        manifest
            .region(region_uuid)
            .map(|record| record.layers.clone())
            .filter(|layers| !layers.is_empty())
            .unwrap_or_else(|| {
                manifest
                    .layers
                    .iter()
                    .enumerate()
                    .map(|(index, layer)| TerrainLayerPreset::from_def(index, layer))
                    .collect()
            })
    } else {
        manifest
            .layers
            .iter()
            .enumerate()
            .map(|(index, layer)| TerrainLayerPreset::from_def(index, layer))
            .collect()
    };
    if layers.is_empty() {
        return Err("Terrain has no material layers to paint.".to_string());
    }
    let raw = command
        .arg("layer_id")
        .or_else(|| command.arg("layer_name"))
        .or_else(|| command.arg("layer"))
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let index = if let Some(raw) = raw {
        if let Ok(index) = raw.parse::<usize>() {
            if index >= layers.len() {
                return Err(format!(
                    "Paint layer {index} is outside 0..{}.",
                    layers.len()
                ));
            }
            index
        } else {
            layers
                .iter()
                .position(|layer| layer.id == raw || layer.name == raw || layer.material == raw)
                .ok_or_else(|| {
                    format!(
                        "Paint layer '{raw}' does not exist. Available: {}.",
                        layers
                            .iter()
                            .enumerate()
                            .map(|(index, layer)| format!("{index}:{}", layer.name))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })?
        }
    } else {
        0
    };
    let layer = layers
        .get(index)
        .ok_or_else(|| format!("Paint layer {index} does not exist."))?;
    if !layer.visible {
        return Err(format!("Paint layer '{}' is hidden.", layer.name));
    }
    if layer.locked {
        return Err(format!("Paint layer '{}' is locked.", layer.name));
    }
    Ok((index, layer.id.clone(), layer.name.clone()))
}
