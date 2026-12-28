use super::*;

/// Parsed dab set for one sculpt command.
pub(super) struct SculptStrokePlan {
    pub(super) strokes: Vec<TerrainBrushStroke>,
    pub(super) mode_label: String,
    pub(super) preset_id: Option<String>,
}

/// Reads the mode/preset/brush parameters shared by the immediate and the
/// interactive sculpt paths.
pub(super) fn parse_sculpt_stroke(
    command: &ParsedCommand,
    manifest: &TerrainManifest,
) -> Result<SculptStrokePlan, String> {
    let x = required_f32(command, &["x", "center_x"])?;
    let z = required_f32(command, &["z", "center_z"])?;
    let preset_id = string_arg(command, &["preset", "stamp"]);
    let (strokes, mode_label) = if let Some(preset_id) = preset_id.as_deref() {
        let preset = terrain_preset(preset_id)
            .ok_or_else(|| format!("Unknown terrain preset '{preset_id}'."))?;
        let radius = f32_arg(command, &["radius", "radius_m"])?.unwrap_or(preset.default_radius_m);
        (
            preset.stamp_at(x, z, radius, manifest.base_height_m),
            format!("preset:{preset_id}"),
        )
    } else {
        let mode = brush_mode_arg(command, manifest)?;
        if !mode.is_height_mode() {
            return Err("paint mode must use terrain.paint.".to_string());
        }
        let radius = f32_arg(command, &["radius", "radius_m"])?.unwrap_or(2.0);
        let samples = brush_samples(command, manifest, mode.clone(), radius, [x, z])?;
        (samples, mode.slug().to_string())
    };
    Ok(SculptStrokePlan {
        strokes,
        mode_label,
        preset_id,
    })
}

fn shape_clip_bounds(
    manifest: &TerrainManifest,
    region: Option<Uuid>,
) -> TerrainRegionBounds {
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

pub(super) fn region_for_shape_points(
    manifest: &TerrainManifest,
    command: &ParsedCommand,
    points: &[[f32; 2]],
) -> Result<Option<Uuid>, String> {
    if manifest.is_legacy_world() {
        if manifest.is_endless() {
            return Err(
                "Endless terrain sculpt requires a logical region or bounds selection.".to_string(),
            );
        }
        return Ok(None);
    }
    if let Some(reference) = region_reference(command) {
        return Ok(Some(find_region_record(manifest, reference)?.uuid));
    }
    let anchor = points
        .first()
        .copied()
        .or_else(|| {
            let count = points.len().max(1) as f32;
            (!points.is_empty()).then_some([
                points.iter().map(|point| point[0]).sum::<f32>() / count,
                points.iter().map(|point| point[1]).sum::<f32>() / count,
            ])
        })
        .ok_or_else(|| "The shape has no points.".to_string())?;
    if let Some(region) = region_at(&manifest.regions, anchor[0], anchor[1]) {
        return Ok(Some(region.uuid));
    }
    let count = points.len().max(1) as f32;
    let centroid = [
        points.iter().map(|point| point[0]).sum::<f32>() / count,
        points.iter().map(|point| point[1]).sum::<f32>() / count,
    ];
    if let Some(region) = region_at(&manifest.regions, centroid[0], centroid[1]) {
        return Ok(Some(region.uuid));
    }
    if manifest.regions.len() == 1 {
        return Ok(Some(manifest.regions[0].uuid));
    }
    Err("The shape does not start inside any terrain region; pass region=<uuid|name>.".to_string())
}

fn template_stroke(
    command: &ParsedCommand,
    manifest: &TerrainManifest,
    center: [f32; 2],
    clip: Option<TerrainRegionBounds>,
) -> Result<TerrainBrushStroke, String> {
    let mode = brush_mode_arg(command, manifest)?;
    if !mode.is_height_mode() {
        return Err("paint mode must use terrain.paint.".to_string());
    }
    let radius = f32_arg(command, &["radius", "radius_m"])?.unwrap_or(2.0);
    let strength = brush_strength_arg(command, &mode)?;
    let mut stroke = build_brush_stroke(
        command,
        manifest,
        center[0],
        center[1],
        radius,
        mode,
        strength,
    )?;
    if let Some(clip) = clip {
        let bounds = match stroke.bounds {
            Some(existing) => intersect_bounds(existing, clip).ok_or_else(|| {
                "stroke_bounds does not overlap the selected terrain region.".to_string()
            })?,
            None => clip,
        };
        stroke.bounds = Some(bounds);
        stroke.validate()?;
    }
    Ok(stroke)
}

pub(super) fn parse_sculpt_shape(
    command: &ParsedCommand,
    manifest: &TerrainManifest,
    shape: &ShapeInput,
    region: Option<Uuid>,
) -> Result<SculptStrokePlan, String> {
    let clip = shape_clip_bounds(manifest, region);
    let preset_id = string_arg(command, &["preset", "stamp"]);
    let mut strokes = Vec::new();
    let mode_label;
    if let Some(preset_id) = preset_id.as_deref() {
        let preset = terrain_preset(preset_id)
            .ok_or_else(|| format!("Unknown terrain preset '{preset_id}'."))?;
        let radius = f32_arg(command, &["radius", "radius_m"])?.unwrap_or(preset.default_radius_m);
        if !radius.is_finite() || radius <= 0.0 {
            return Err("Brush radius must be finite and positive.".to_string());
        }
        let spacing = f32_arg(command, &["spacing", "spacing_m"])?
            .map(|value| {
                if value.is_finite() && value > 0.0 {
                    Ok(value)
                } else {
                    Err("spacing must be finite and positive.".to_string())
                }
            })
            .transpose()?
            .unwrap_or_else(|| {
                if shape.mode == "path" {
                    (radius * 0.25).max(0.05)
                } else {
                    (radius * 0.5).max(0.05)
                }
            });
        let dabs = if shape.mode == "path" {
            path_dab_points(&shape.points, shape.closed, spacing)
        } else {
            validate_polygon_points(&shape.points, "Sculpt polygon")?;
            let bounds = clip_polygon_bounds(&shape.points, clip, "Sculpt polygon")?;
            polygon_dab_points(&shape.points, spacing)
                .into_iter()
                .filter(|point| bounds.contains_point(point[0], point[1]))
                .collect()
        };
        if dabs.is_empty() {
            return Err("The sculpt shape does not cover any terrain samples.".to_string());
        }
        for dab in dabs {
            if !clip.contains_point(dab[0], dab[1]) {
                continue;
            }
            for mut stroke in preset.stamp_at(dab[0], dab[1], radius, manifest.base_height_m) {
                stroke.bounds = Some(match stroke.bounds {
                    Some(existing) => intersect_bounds(existing, clip).unwrap_or(clip),
                    None => clip,
                });
                stroke.validate()?;
                strokes.push(stroke);
            }
        }
        mode_label = format!("preset:{preset_id}");
    } else {
        let anchor = shape.points.first().copied().unwrap_or([0.0, 0.0]);
        let base = template_stroke(command, manifest, anchor, Some(clip))?;
        let radius = base.radius_m;
        let spacing = f32_arg(command, &["spacing", "spacing_m"])?
            .map(|value| {
                if value.is_finite() && value > 0.0 {
                    Ok(value)
                } else {
                    Err("spacing must be finite and positive.".to_string())
                }
            })
            .transpose()?
            .unwrap_or_else(|| {
                if shape.mode == "path" {
                    (radius * 0.25).max(0.05)
                } else {
                    (radius * 0.5).max(0.05)
                }
            });
        let dabs = if shape.mode == "path" {
            path_dab_points(&shape.points, shape.closed, spacing)
        } else {
            validate_polygon_points(&shape.points, "Sculpt polygon")?;
            let bounds = clip_polygon_bounds(&shape.points, clip, "Sculpt polygon")?;
            polygon_dab_points(&shape.points, spacing)
                .into_iter()
                .filter(|point| bounds.contains_point(point[0], point[1]))
                .collect()
        };
        for dab in dabs {
            if !clip.contains_point(dab[0], dab[1]) {
                continue;
            }
            let mut stroke = base.clone();
            stroke.center_x = dab[0];
            stroke.center_z = dab[1];
            stroke.validate()?;
            strokes.push(stroke);
        }
        if strokes.is_empty() {
            return Err("The sculpt shape does not cover any terrain samples.".to_string());
        }
        mode_label = base.mode.slug().to_string();
    }
    Ok(SculptStrokePlan {
        strokes,
        mode_label,
        preset_id,
    })
}

pub(super) fn run_sculpt(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    // Interactive dabs arrive once per brush spacing sample. They join the
    // open stroke session so a page is read, encoded and written once per
    // stroke instead of once per sample.
    if !dry_run && bool_arg(command, &["interactive", "coalesce"])?.unwrap_or(false) {
        if let Some(stroke_id) =
            string_arg(command, &["stroke_id", "stroke"]).filter(|id| !id.trim().is_empty())
        {
            return run_interactive_sculpt(command, project_root, scene.as_deref(), &stroke_id);
        }
    }
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let lod = lod_arg(command)?.unwrap_or(0);
    validate_lod(&world.manifest, lod)?;
    let polygon_shape = detect_polygon_shape(command)?;
    let shape = if polygon_shape.is_some() {
        polygon_shape
    } else {
        detect_path_shape(command)?
    };
    let region = if let Some(shape) = &shape {
        region_for_shape_points(&world.manifest, command, &shape.points)?
    } else {
        None
    };
    let plan = if let Some(shape) = &shape {
        parse_sculpt_shape(command, &world.manifest, shape, region)?
    } else {
        parse_sculpt_stroke(command, &world.manifest)?
    };
    let strokes = plan.strokes;
    let mode_label = plan.mode_label;
    let preset_id = plan.preset_id;
    let region = if shape.is_some() {
        region
    } else {
        region_for_stroke(
            &world.manifest,
            command,
            strokes
                .first()
                .ok_or_else(|| "Sculpt stroke is empty.".to_string())?,
        )?
    };
    let max_pages = max_stroke_pages_arg(command)?;
    let mut report = apply_height_strokes(&mut world, region, lod, &strokes, dry_run, max_pages)?;
    if lod > 0 {
        report.warnings.push(
            "Only the requested LOD was edited; collision/LOD0 was not rebuilt for this stroke."
                .to_string(),
        );
    }
    let after_manifest = manifest_string(&world.manifest)?;
    let changed = !dry_run && report.written_pages > 0;
    let token = if changed {
        if report.manifest_changed {
            world.save()?;
        }
        let stroke_id = string_arg(command, &["stroke_id", "stroke"]);
        history::record_stroke(
            &world.manifest_path,
            &world.manifest_path,
            stroke_id.as_deref(),
            before_manifest,
            after_manifest,
            report.page_deltas.clone(),
            format!("terrain.sculpt {mode_label}"),
        )
        .ok()
        .map(|token| token.to_string())
    } else {
        None
    };
    if changed {
        // A synchronous write bypasses the interactive page cache; a later
        // stroke must read the authored file instead of a cached surface.
        stroke::forget_pages(&world.manifest_path);
    }
    let region_row = region
        .and_then(|uuid| world.manifest.region(uuid))
        .map(region_json);
    let data = json!({
        "ok": true,
        "path": world.reference,
        "dry_run": dry_run,
        "lod": lod,
        "mode": mode_label.clone(),
        "preset": preset_id,
        "shape": shape.as_ref().map(ShapeInput::json),
        "region": region.map(|uuid| uuid.to_string()),
        "region_info": region_row,
        "chunks": report.chunks.iter().map(chunk_json).collect::<Vec<_>>(),
        "samples": report.samples_evaluated,
        "changed_samples": report.samples_changed,
        "written_pages": report.written_pages,
        "written_bytes": report.written_bytes,
        "min_height_m": report.min_height_m,
        "max_height_m": report.max_height_m,
        "undo_token": token,
        "warnings": report.warnings,
        "scene_changed": false,
    });
    let lines = vec![
        format!(
            "{} {} stroke on {}: {} page(s), {} samples evaluated, {} changed",
            if dry_run { "Previewed" } else { "Applied" },
            mode_label,
            world.reference,
            report.chunks.len(),
            report.samples_evaluated,
            report.samples_changed
        ),
        format!(
            "Height range {:.2}..{:.2} m; {} page(s), {} bytes written",
            report.min_height_m, report.max_height_m, report.written_pages, report.written_bytes
        ),
    ];
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        lines,
        data,
        changed,
    ))
}

/// Applies one interactive dab to its stroke session and reports the deferred
/// write. The editor injects the returned in-memory pages into the preview and
/// commits the stroke once the pointer leaves the canvas.
pub(super) fn run_interactive_sculpt(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: Option<&SceneGraph>,
    stroke_id: &str,
) -> Result<CommandOutput, String> {
    let root = open_project(project_root)?;
    let (reference, manifest_path, preloaded) = match required_reference(command) {
        Ok(raw) => {
            let (reference, manifest_path) = resolve_terrain_reference(root, raw)?;
            (reference, manifest_path, None)
        }
        Err(_) => {
            let world = load_world(command, Some(root), scene, false)?;
            (
                world.reference.clone(),
                world.manifest_path.clone(),
                Some(world),
            )
        }
    };
    let report = stroke::apply_dab(
        &manifest_path,
        &reference,
        stroke_id,
        preloaded,
        command,
        scene,
        root,
    )?;
    let data = json!({
        "ok": true,
        "path": report.reference,
        "dry_run": false,
        "interactive": true,
        "deferred": true,
        "lod": report.lod,
        "mode": report.mode,
        "preset": string_arg(command, &["preset", "stamp"]),
        "region": report.region.map(|uuid| uuid.to_string()),
        "chunks": report.chunks.iter().map(chunk_json).collect::<Vec<_>>(),
        "samples": report.samples_evaluated,
        "changed_samples": report.samples_changed,
        "dirty_pages": report.dirty_pages,
        "written_pages": 0,
        "written_bytes": 0,
        "min_height_m": report.min_height_m,
        "max_height_m": report.max_height_m,
        "undo_token": Value::Null,
        "stroke_id": stroke_id,
        "warnings": report.warnings,
        "scene_changed": false,
    });
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        vec![format!(
            "{} stroke on {}: {} page(s) deferred, {} samples evaluated",
            report.mode, report.reference, report.dirty_pages, report.samples_evaluated
        )],
        data,
        report.dirty_pages > 0,
    ))
}
