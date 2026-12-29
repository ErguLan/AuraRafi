use super::*;

fn parse_center_pair(command: &ParsedCommand) -> Result<Option<[f32; 2]>, String> {
    for name in ["center", "origin"] {
        if let Some(value) = command.structured_arg(name) {
            if let Some(array) = value.as_array().filter(|array| array.len() == 2) {
                let x = array[0].as_f64().unwrap_or(f64::NAN) as f32;
                let z = array[1].as_f64().unwrap_or(f64::NAN) as f32;
                if x.is_finite() && z.is_finite() {
                    return Ok(Some([x, z]));
                }
                return Err(format!("{name} must contain finite numbers."));
            }
        }
        if let Some(text) = command.arg(name) {
            let values: Vec<f32> = text
                .split(',')
                .filter_map(|value| value.trim().parse::<f32>().ok())
                .collect();
            if values.len() == 2 && values.iter().all(|value| value.is_finite()) {
                return Ok(Some([values[0], values[1]]));
            }
        }
    }
    Ok(None)
}

fn radial_falloff(power: f32) -> TerrainBrushFalloff {
    let mut samples = Vec::with_capacity(33);
    for index in 0..=32 {
        let t = index as f32 / 32.0;
        samples.push(t.powf(power));
    }
    TerrainBrushFalloff::Custom { samples }
}

fn ring_falloff() -> TerrainBrushFalloff {
    let peak = 0.35f32;
    let mut samples = Vec::with_capacity(33);
    for index in 0..=32 {
        let t = index as f32 / 32.0;
        let s = if t <= peak {
            t / peak
        } else {
            (1.0 - t) / (1.0 - peak)
        }
        .clamp(0.0, 1.0);
        samples.push(s * s * (3.0 - 2.0 * s));
    }
    TerrainBrushFalloff::Custom { samples }
}

#[allow(clippy::too_many_arguments)]
fn stroke_with(
    center_x: f32,
    center_z: f32,
    radius: f32,
    strength: f32,
    mode: TerrainBrushMode,
    falloff: TerrainBrushFalloff,
    bounds: Option<TerrainRegionBounds>,
) -> TerrainBrushStroke {
    TerrainBrushStroke {
        center_x,
        center_z,
        radius_m: radius,
        strength,
        mode,
        falloff,
        symmetry: TerrainBrushSymmetry::None,
        symmetry_origin: [center_x, center_z],
        spacing_m: 0.0,
        grid_snap_m: 0.0,
        bounds,
    }
}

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
        None => match parse_center_pair(command)? {
            Some([x, z]) => [x, world.manifest.base_height_m, z],
            None => [
                required_f32(command, &["x", "center_x"])?,
                f32_arg(command, &["y", "center_y"])?.unwrap_or(world.manifest.base_height_m),
                required_f32(command, &["z", "center_z"])?,
            ],
        },
    };
    if !center.iter().all(|value| value.is_finite())
        || center[0].abs() > 1_000_000.0
        || center[2].abs() > 1_000_000.0
    {
        return Err("Radial deform center must be finite and within the authored range.".to_string());
    }
    let radius = required_f32(command, &["radius", "radius_m"])?;
    if !radius.is_finite() || radius <= 0.0 {
        return Err("Deform radius must be finite and positive.".to_string());
    }
    let power = f32_arg(command, &["falloff_power", "power"])?.unwrap_or(2.0);
    if !power.is_finite() || !(0.1..=16.0).contains(&power) {
        return Err("Deform falloff_power must be finite and within 0.1..=16.".to_string());
    }
    let kind_raw = string_arg(command, &["kind", "mode"]).unwrap_or_else(|| "raise".to_string());
    let kind = kind_raw.to_ascii_lowercase();
    let amount_arg = f32_arg(command, &["amount", "amount_m"])?;
    let strength_arg = f32_arg(command, &["strength"])?;
    let flatten_target = f32_arg(command, &["flatten_height", "target_height"])?
        .unwrap_or(center[1]);
    if !flatten_target.is_finite() || flatten_target.abs() > 32_768.0 {
        return Err("Flatten target height must be finite and within ±32768 m.".to_string());
    }
    let amount = amount_arg.or(strength_arg).unwrap_or(1.0);
    if !amount.is_finite() || amount.abs() > 32_768.0 {
        return Err("Deform amount must be finite and within ±32768.".to_string());
    }
    let noise_amplitude = f32_arg(command, &["amplitude", "amplitude_m"])?
        .or(amount_arg)
        .or(strength_arg)
        .unwrap_or(1.0);
    let noise_frequency = f32_arg(command, &["frequency"])?.unwrap_or(0.05);
    let noise_seed = u64_arg(command, &["noise_seed", "seed"])?.unwrap_or(0);
    let terrace_step = f32_arg(command, &["terrace_step", "step_m", "step"])?.unwrap_or(1.0);
    let terrace_strength = f32_arg(command, &["terrace_strength"])?
        .or(strength_arg)
        .or(amount_arg)
        .unwrap_or(0.6)
        .clamp(0.0, 1.0);
    let smooth_strength = strength_arg
        .or(amount_arg)
        .unwrap_or(0.5)
        .clamp(0.0, 1.0);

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
    let bounds = region
        .and_then(|uuid| world.manifest.region(uuid))
        .map(|region| region.bounds);
    let standard = radial_falloff(power);
    let mut strokes: Vec<TerrainBrushStroke> = Vec::new();
    let mut kind_slug = kind.clone();
    match kind.as_str() {
        "raise" | "up" => {
            let falloff = standard.clone();
            strokes.push(stroke_with(
                center[0],
                center[2],
                radius,
                amount,
                TerrainBrushMode::Raise,
                falloff,
                bounds,
            ));
        }
        "lower" | "down" | "excavate" => {
            let falloff = standard.clone();
            strokes.push(stroke_with(
                center[0],
                center[2],
                radius,
                amount.abs(),
                TerrainBrushMode::Lower,
                falloff,
                bounds,
            ));
        }
        "flatten" | "plane" => {
            let falloff = standard.clone();
            strokes.push(stroke_with(
                center[0],
                center[2],
                radius,
                strength_arg.unwrap_or(1.0).clamp(0.0, 1.0),
                TerrainBrushMode::Flatten {
                    target_height_m: flatten_target,
                },
                falloff,
                bounds,
            ));
        }
        "smooth" => {
            let falloff = standard.clone();
            strokes.push(stroke_with(
                center[0],
                center[2],
                radius,
                smooth_strength,
                TerrainBrushMode::Smooth,
                falloff,
                bounds,
            ));
        }
        "noise" => {
            let falloff = standard.clone();
            strokes.push(stroke_with(
                center[0],
                center[2],
                radius,
                noise_amplitude,
                TerrainBrushMode::Noise {
                    amplitude_m: noise_amplitude,
                    frequency: noise_frequency,
                    seed: noise_seed,
                },
                falloff,
                bounds,
            ));
        }
        "terrace" => {
            let falloff = standard.clone();
            strokes.push(stroke_with(
                center[0],
                center[2],
                radius,
                terrace_strength,
                TerrainBrushMode::Terrace {
                    step_m: terrace_step,
                    strength: terrace_strength,
                },
                falloff,
                bounds,
            ));
        }
        "crater" => {
            let depth = amount.abs();
            let falloff = standard.clone();
            strokes.push(stroke_with(
                center[0],
                center[2],
                radius,
                depth,
                TerrainBrushMode::Lower,
                falloff,
                bounds,
            ));
            strokes.push(stroke_with(
                center[0],
                center[2],
                radius,
                depth,
                TerrainBrushMode::Raise,
                ring_falloff(),
                bounds,
            ));
            kind_slug = "crater".to_string();
        }
        "ridge" => {
            let length = f32_arg(command, &["ridge_length", "length"])?
                .unwrap_or(radius * 2.0);
            if !length.is_finite() || length <= 0.0 {
                return Err("Ridge length must be finite and positive.".to_string());
            }
            let angle = f32_arg(command, &["angle_deg", "angle"])?
                .unwrap_or(0.0)
                .to_radians();
            let direction = [angle.cos(), angle.sin()];
            let spacing = (radius * 0.5).max(0.01);
            let count = ((length / spacing).ceil() as usize + 1).max(2);
            let dab_radius = (radius * 0.6).max(0.01);
            let strength = amount.abs();
            let falloff = radial_falloff(power);
            for index in 0..count {
                let t = if count == 1 {
                    0.0
                } else {
                    index as f32 / (count - 1) as f32 - 0.5
                };
                let offset = t * length;
                strokes.push(stroke_with(
                    center[0] + direction[0] * offset,
                    center[2] + direction[1] * offset,
                    dab_radius,
                    strength,
                    TerrainBrushMode::Raise,
                    falloff.clone(),
                    bounds,
                ));
            }
            kind_slug = "ridge".to_string();
        }
        other => {
            return Err(format!(
                "Unknown deform kind '{other}'. Use raise, lower, flatten, smooth, noise, terrace, crater or ridge."
            ));
        }
    }
    for stroke in &strokes {
        stroke.validate()?;
    }
    let max_pages = max_stroke_pages_arg(command)?;
    let report = apply_height_strokes(
        &mut world,
        region,
        lod_arg(command)?.unwrap_or(0),
        &strokes,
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
        "kind": kind_slug,
        "center": center,
        "radius_m": radius,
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
            "{} radial {} deform at ({:.2}, {:.2}); {} sample(s) changed across {} page(s).",
            if dry_run { "Would apply" } else { "Applied" },
            kind_slug,
            center[0],
            center[2],
            report.samples_changed,
            report.written_pages
        )],
        data,
        changed,
    ))
}
