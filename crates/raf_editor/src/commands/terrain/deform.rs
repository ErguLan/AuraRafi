use super::*;

pub(super) fn run_deform(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let mut world = load_world(command, project_root, scene.as_deref(), false)?;
    let before_manifest = manifest_string(&world.manifest)?;
    let center = match parse_vec3_arg(command, &["center", "origin"])? {
        Some(center) => center,
        None => [
            required_f32(command, &["x", "center_x"])?,
            f32_arg(command, &["y", "center_y"])?.unwrap_or(world.manifest.base_height_m),
            required_f32(command, &["z", "center_z"])?,
        ],
    };
    let radius = required_f32(command, &["radius", "radius_m"])?;
    let amount = f32_arg(command, &["amount", "amount_m", "strength"])?.unwrap_or(1.0);
    let kind_raw = string_arg(command, &["kind", "mode"]).unwrap_or_else(|| "raise".to_string());
    let kind = match kind_raw.to_ascii_lowercase().as_str() {
        "raise" | "up" => RadialDeformKind::Raise,
        "lower" | "down" | "excavate" => RadialDeformKind::Lower,
        "flatten" | "plane" => RadialDeformKind::Flatten,
        other => {
            return Err(format!(
                "Unknown deform kind '{other}'. Use raise, lower or flatten."
            ))
        }
    };
    let power = f32_arg(command, &["falloff_power", "power"])?.unwrap_or(2.0);
    let deform = RadialDeform {
        center,
        radius_m: radius,
        amount_m: amount,
        falloff_power: power,
        kind,
        flatten_height_m: f32_arg(command, &["flatten_height", "target_height"])?
            .unwrap_or(center[1]),
        max_samples: usize_arg(command, &["max_samples"])?.unwrap_or(65_536),
    };
    deform.validate()?;
    if radius > TERRAIN_COMMAND_MAX_BRUSH_RADIUS_M {
        return Err(format!(
            "Radial deform radius {radius} exceeds the {TERRAIN_COMMAND_MAX_BRUSH_RADIUS_M} m budget."
        ));
    }
    let region = if world.manifest.is_legacy_world() {
        None
    } else if let Some(reference) = region_reference(command) {
        Some(find_region_record(&world.manifest, reference)?.uuid)
    } else {
        Some(
            region_at(&world.manifest.regions, center[0], center[2])
                .map(|region| region.uuid)
                .ok_or_else(|| {
                    format!(
                        "Radial deform center ({}, {}) is outside every terrain region.",
                        center[0], center[2]
                    )
                })?,
        )
    };
    let mut samples = Vec::with_capacity(33);
    for index in 0..=32 {
        let t = index as f32 / 32.0;
        samples.push(t.powf(power));
    }
    let mode = match kind {
        RadialDeformKind::Raise => TerrainBrushMode::Raise,
        RadialDeformKind::Lower => TerrainBrushMode::Lower,
        RadialDeformKind::Flatten => TerrainBrushMode::Flatten {
            target_height_m: deform.flatten_height_m,
        },
    };
    let stroke = TerrainBrushStroke {
        center_x: center[0],
        center_z: center[2],
        radius_m: radius,
        strength: match kind {
            RadialDeformKind::Flatten => 1.0,
            RadialDeformKind::Raise => amount,
            RadialDeformKind::Lower => amount.abs(),
        },
        mode,
        falloff: TerrainBrushFalloff::Custom { samples },
        symmetry: TerrainBrushSymmetry::None,
        symmetry_origin: [center[0], center[2]],
        spacing_m: 0.0,
        grid_snap_m: 0.0,
        bounds: region
            .and_then(|uuid| world.manifest.region(uuid))
            .map(|region| region.bounds),
    };
    stroke.validate()?;
    let max_pages = max_stroke_pages_arg(command)?;
    let report = apply_height_strokes(
        &mut world,
        region,
        lod_arg(command)?.unwrap_or(0),
        &[stroke],
        dry_run,
        max_pages,
    )?;
    let after_manifest = manifest_string(&world.manifest)?;
    let changed = !dry_run && report.written_pages > 0;
    if changed {
        stroke::forget_pages(&world.manifest_path);
    }
    let target =
        region.map(|region_uuid| SurfaceTargetId::terrain(world.root_uuid_or_nil(), region_uuid));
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
            "terrain.deform",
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
        "target": target.map(|target| json!({
            "kind": "terrain_region",
            "owner_uuid": target.owner_uuid.to_string(),
            "target_uuid": target.target_uuid.to_string(),
        })),
        "region": region.map(|uuid| uuid.to_string()),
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
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        vec![format!(
            "{} radial {} deform at ({:.2}, {:.2}); {} sample(s) changed.",
            if dry_run { "Would apply" } else { "Applied" },
            kind_raw,
            center[0],
            center[2],
            report.samples_changed
        )],
        data,
        changed,
    ))
}
