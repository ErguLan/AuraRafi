//! Deterministic sculpt and paint page edits.
//!
//! These helpers are renderer/editor agnostic: they mutate one decoded page in
//! place. Persistence wrappers live in [`super::disk`], where the atomic write
//! and cache update can share one code path.

use std::fmt;

use raf_core::terrain::{
    decode_layer_weights, dequantize_height_m, mix_seed, quantize_height_m, quantize_layer_weights,
    value_noise, TerrainBrushMode, TerrainBrushStroke, TerrainRegionBounds,
};

use super::page::{TerrainHeightPage, TerrainLayerPage, TerrainPageError};

/// Largest accepted sculpt/paint radius, in meters.
pub const TERRAIN_MAX_EDIT_RADIUS_M: f32 = 4096.0;
/// Smallest accepted sculpt/paint radius, in meters.
pub const TERRAIN_MIN_EDIT_RADIUS_M: f32 = 0.01;
/// Largest accepted raise/lower strength, in meters.
pub const TERRAIN_MAX_SCULPT_STRENGTH_M: f32 = 1024.0;

/// Compact per-page result shared by sculpt/paint commands and undo records.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainPageEditOutcome {
    pub samples_evaluated: usize,
    pub samples_changed: usize,
    pub min_height_m: f32,
    pub max_height_m: f32,
}

/// Sculpt operation applied inside one circular brush.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TerrainSculptMode {
    Raise,
    Lower,
    /// Blend each sample toward the average of its four grid neighbors.
    Smooth,
    /// Blend each sample toward an explicit height.
    Flatten {
        target_height_m: f32,
    },
}

/// One deterministic sculpt stroke in page-local XZ coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainSculptStroke {
    pub center_x: f32,
    pub center_z: f32,
    pub radius_m: f32,
    /// Meters for Raise/Lower; normalized `0..=1` blend for Smooth/Flatten.
    pub strength: f32,
    pub mode: TerrainSculptMode,
}

impl TerrainSculptStroke {
    pub fn raise(center_x: f32, center_z: f32, radius_m: f32, height_m: f32) -> Self {
        Self {
            center_x,
            center_z,
            radius_m,
            strength: height_m,
            mode: TerrainSculptMode::Raise,
        }
    }

    pub fn lower(center_x: f32, center_z: f32, radius_m: f32, height_m: f32) -> Self {
        Self {
            center_x,
            center_z,
            radius_m,
            strength: height_m,
            mode: TerrainSculptMode::Lower,
        }
    }

    pub fn smooth(center_x: f32, center_z: f32, radius_m: f32, strength: f32) -> Self {
        Self {
            center_x,
            center_z,
            radius_m,
            strength,
            mode: TerrainSculptMode::Smooth,
        }
    }

    pub fn flatten(
        center_x: f32,
        center_z: f32,
        radius_m: f32,
        target_height_m: f32,
        strength: f32,
    ) -> Self {
        Self {
            center_x,
            center_z,
            radius_m,
            strength,
            mode: TerrainSculptMode::Flatten { target_height_m },
        }
    }

    pub fn validate(&self) -> Result<(), TerrainEditError> {
        if !self.center_x.is_finite()
            || !self.center_z.is_finite()
            || self.center_x.abs() > 1_000_000.0
            || self.center_z.abs() > 1_000_000.0
        {
            return Err(TerrainEditError::Invalid(
                "Sculpt center must be finite and within ±1,000,000 m.".to_string(),
            ));
        }
        if !self.radius_m.is_finite()
            || !(TERRAIN_MIN_EDIT_RADIUS_M..=TERRAIN_MAX_EDIT_RADIUS_M).contains(&self.radius_m)
        {
            return Err(TerrainEditError::Invalid(format!(
                "Sculpt radius must be within {TERRAIN_MIN_EDIT_RADIUS_M}..={TERRAIN_MAX_EDIT_RADIUS_M} m."
            )));
        }
        match self.mode {
            TerrainSculptMode::Raise | TerrainSculptMode::Lower => {
                if !self.strength.is_finite()
                    || !(-TERRAIN_MAX_SCULPT_STRENGTH_M..=TERRAIN_MAX_SCULPT_STRENGTH_M)
                        .contains(&self.strength)
                {
                    return Err(TerrainEditError::Invalid(format!(
                        "Sculpt strength must be finite and within ±{TERRAIN_MAX_SCULPT_STRENGTH_M} m."
                    )));
                }
            }
            TerrainSculptMode::Smooth => {
                if !self.strength.is_finite() || !(0.0..=1.0).contains(&self.strength) {
                    return Err(TerrainEditError::Invalid(
                        "Smooth strength must be finite and within 0..=1.".to_string(),
                    ));
                }
            }
            TerrainSculptMode::Flatten { target_height_m } => {
                if !target_height_m.is_finite() || target_height_m.abs() > 32_768.0 {
                    return Err(TerrainEditError::Invalid(
                        "Flatten target height must be finite and within ±32,768 m.".to_string(),
                    ));
                }
                if !self.strength.is_finite() || !(0.0..=1.0).contains(&self.strength) {
                    return Err(TerrainEditError::Invalid(
                        "Flatten strength must be finite and within 0..=1.".to_string(),
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Sculpt one height page in place. Returns the number of samples inside the
/// brush that were evaluated (including samples whose quantized value did not
/// change).
pub fn sculpt_height_page(
    page: &mut TerrainHeightPage,
    stroke: &TerrainSculptStroke,
) -> Result<usize, TerrainPageError> {
    stroke
        .validate()
        .map_err(|error| TerrainPageError::Invalid(error.to_string()))?;
    let grid = page.grid();
    let step = page.step_m;
    if grid < 2 || step <= 0.0 || !step.is_finite() || page.heights.len() != grid * grid {
        return Err(TerrainPageError::Invalid(
            "height page shape is inconsistent.".to_string(),
        ));
    }
    let source = page.heights.clone();
    let base = page.base_height_m;
    let scale = page.height_scale_m;
    let radius = stroke.radius_m;
    let radius_squared = radius * radius;
    let mut edited = 0usize;
    for iz in 0..grid {
        let z = page.origin_z + iz as f32 * step;
        let dz = z - stroke.center_z;
        for ix in 0..grid {
            let x = page.origin_x + ix as f32 * step;
            let dx = x - stroke.center_x;
            let distance_squared = dx * dx + dz * dz;
            if distance_squared > radius_squared {
                continue;
            }
            let distance = distance_squared.sqrt();
            let weight = brush_weight(distance, radius);
            if weight <= 0.0 {
                continue;
            }
            let index = iz * grid + ix;
            let current = dequantize_height_m(source[index], base, scale);
            let target = match stroke.mode {
                TerrainSculptMode::Raise => current + stroke.strength * weight,
                TerrainSculptMode::Lower => current - stroke.strength * weight,
                TerrainSculptMode::Smooth => {
                    let average = neighbor_average(&source, grid, ix, iz, base, scale);
                    current + (average - current) * stroke.strength * weight
                }
                TerrainSculptMode::Flatten { target_height_m } => {
                    current + (target_height_m - current) * stroke.strength * weight
                }
            };
            page.heights[index] = quantize_height_m(target, base, scale);
            edited += 1;
        }
    }
    Ok(edited)
}

/// Paint one layer index inside a circular brush. Weights stay normalized and
/// sum to 255 after quantization. Returns the number of evaluated samples.
pub fn paint_layer_page(
    page: &mut TerrainLayerPage,
    center_x: f32,
    center_z: f32,
    radius_m: f32,
    layer_index: usize,
    strength: f32,
) -> Result<usize, TerrainPageError> {
    if !center_x.is_finite() || !center_z.is_finite() {
        return Err(TerrainPageError::Invalid(
            "Paint center must be finite.".to_string(),
        ));
    }
    if !radius_m.is_finite()
        || !(TERRAIN_MIN_EDIT_RADIUS_M..=TERRAIN_MAX_EDIT_RADIUS_M).contains(&radius_m)
    {
        return Err(TerrainPageError::Invalid(format!(
            "Paint radius must be within {TERRAIN_MIN_EDIT_RADIUS_M}..={TERRAIN_MAX_EDIT_RADIUS_M} m."
        )));
    }
    if !strength.is_finite() || !(0.0..=1.0).contains(&strength) {
        return Err(TerrainPageError::Invalid(
            "Paint strength must be finite and within 0..=1.".to_string(),
        ));
    }
    let layers = page.layer_count as usize;
    if layer_index >= layers {
        return Err(TerrainPageError::Invalid(format!(
            "Paint layer {layer_index} is outside 0..{layers}."
        )));
    }
    let grid = page.grid();
    let step = page.step_m;
    if grid < 2 || step <= 0.0 || !step.is_finite() || page.weights.len() != grid * grid * layers {
        return Err(TerrainPageError::Invalid(
            "layer page shape is inconsistent.".to_string(),
        ));
    }
    let radius_squared = radius_m * radius_m;
    let mut edited = 0usize;
    for iz in 0..grid {
        let z = page.origin_z + iz as f32 * step;
        let dz = z - center_z;
        for ix in 0..grid {
            let x = page.origin_x + ix as f32 * step;
            let dx = x - center_x;
            let distance_squared = dx * dx + dz * dz;
            if distance_squared > radius_squared {
                continue;
            }
            let distance = distance_squared.sqrt();
            let weight = brush_weight(distance, radius_m);
            if weight <= 0.0 {
                continue;
            }
            let start = (iz * grid + ix) * layers;
            let mut weights = decode_layer_weights(&page.weights[start..start + layers]);
            let blend = (strength * weight).clamp(0.0, 1.0);
            weights[layer_index] += (1.0 - weights[layer_index]) * blend;
            let total: f32 = weights
                .iter()
                .copied()
                .filter(|value| value.is_finite())
                .sum();
            if total > 1e-6 {
                for value in &mut weights {
                    *value = (*value / total).clamp(0.0, 1.0);
                }
            } else {
                weights.fill(0.0);
                weights[layer_index] = 1.0;
            }
            let quantized = quantize_layer_weights(&weights);
            page.weights[start..start + layers].copy_from_slice(&quantized);
            edited += 1;
        }
    }
    Ok(edited)
}

/// Apply one brush dab with the full mode/falloff/symmetry vocabulary to a
/// quantized height page. Only samples inside the stroke and page are touched.
pub fn sculpt_height_page_brush(
    page: &mut TerrainHeightPage,
    stroke: &TerrainBrushStroke,
) -> Result<TerrainPageEditOutcome, TerrainPageError> {
    stroke
        .validate()
        .map_err(|error| TerrainPageError::Invalid(error.to_string()))?;
    if !stroke.mode.is_height_mode() {
        return Err(TerrainPageError::Invalid(
            "Paint layer mode must be applied to a layer page.".to_string(),
        ));
    }
    let grid = page.grid();
    let step = page.step_m;
    if grid < 2 || step <= 0.0 || !step.is_finite() || page.heights.len() != grid * grid {
        return Err(TerrainPageError::Invalid(
            "height page shape is inconsistent.".to_string(),
        ));
    }
    // Only neighborhood modes need a snapshot of samples already visited by
    // the brush. Every other mode reads each sample before writing it once.
    let neighborhood = matches!(
        stroke.mode,
        TerrainBrushMode::Smooth | TerrainBrushMode::Erode { .. }
    )
    .then(|| page.heights.to_vec());
    let radius = stroke.radius_m;
    let radius_squared = radius * radius;
    let centers = stroke.dab_centers();
    let scan_axis = |axis: usize, origin: f32| {
        let mut candidates = (0..grid).filter(|&index| {
            let coordinate = origin + index as f32 * step;
            centers.iter().any(|center| {
                let delta = coordinate - center[axis];
                delta * delta <= radius_squared
            })
        });
        // The full two-dimensional distance test still decides coverage.
        // A sample outside either projection cannot pass that test.
        let Some(first) = candidates.next() else {
            return 0..0;
        };
        first..candidates.next_back().unwrap_or(first) + 1
    };
    let columns = scan_axis(0, page.origin_x);
    let rows = scan_axis(1, page.origin_z);
    let mut evaluated = 0usize;
    let mut changed = 0usize;
    let mut min_height = f32::INFINITY;
    let mut max_height = f32::NEG_INFINITY;
    for iz in rows {
        let z = page.origin_z + iz as f32 * step;
        if let Some(bounds) = stroke.bounds {
            if z < bounds.min_z - 1.0e-4 || z > bounds.max_z + 1.0e-4 {
                continue;
            }
        }
        for ix in columns.clone() {
            let x = page.origin_x + ix as f32 * step;
            if let Some(bounds) = stroke.bounds {
                if x < bounds.min_x - 1.0e-4 || x > bounds.max_x + 1.0e-4 {
                    continue;
                }
            }
            let mut nearest: Option<f32> = None;
            for center in &centers {
                let dx = x - center[0];
                let dz = z - center[1];
                let distance_squared = dx * dx + dz * dz;
                if distance_squared > radius_squared {
                    continue;
                }
                let t = 1.0 - (distance_squared.sqrt() / radius).clamp(0.0, 1.0);
                let weight = stroke.falloff.weight(t);
                if weight > nearest.unwrap_or(0.0) {
                    nearest = Some(weight);
                }
            }
            let Some(weight) = nearest else {
                continue;
            };
            if weight <= 0.0 {
                continue;
            }
            let index = iz * grid + ix;
            let current =
                dequantize_height_m(page.heights[index], page.base_height_m, page.height_scale_m);
            let target = match &stroke.mode {
                TerrainBrushMode::Raise => current + stroke.strength * weight,
                TerrainBrushMode::Lower => current - stroke.strength * weight,
                TerrainBrushMode::Smooth => {
                    let average = neighbor_average(
                        neighborhood.as_deref().expect("smooth snapshot"),
                        grid,
                        ix,
                        iz,
                        page.base_height_m,
                        page.height_scale_m,
                    );
                    current + (average - current) * stroke.strength * weight
                }
                TerrainBrushMode::Flatten { target_height_m } => {
                    current + (target_height_m - current) * stroke.strength * weight
                }
                TerrainBrushMode::Noise {
                    amplitude_m,
                    frequency,
                    seed,
                } => {
                    let noise = value_noise(
                        x as f64 * *frequency as f64,
                        z as f64 * *frequency as f64,
                        mix_seed(*seed, 0xB8_2F_01),
                    ) as f32;
                    current + *amplitude_m * noise * weight
                }
                TerrainBrushMode::Erode { strength } => {
                    let lowest = neighbor_min(
                        neighborhood.as_deref().expect("erosion snapshot"),
                        grid,
                        ix,
                        iz,
                        page.base_height_m,
                        page.height_scale_m,
                    );
                    current - (current - lowest).max(0.0) * *strength * weight * 0.5
                }
                TerrainBrushMode::Terrace { step_m, strength } => {
                    let stepped = (current / *step_m).round() * *step_m;
                    current + (stepped - current) * *strength * weight
                }
                TerrainBrushMode::PaintLayer { .. } => current,
            };
            let quantized = quantize_height_m(target, page.base_height_m, page.height_scale_m);
            if quantized != page.heights[index] {
                changed += 1;
            }
            page.heights[index] = quantized;
            evaluated += 1;
            let height = dequantize_height_m(quantized, page.base_height_m, page.height_scale_m);
            if height.is_finite() {
                min_height = min_height.min(height);
                max_height = max_height.max(height);
            }
        }
    }
    if !min_height.is_finite() || !max_height.is_finite() {
        min_height = page.base_height_m;
        max_height = page.base_height_m;
    }
    Ok(TerrainPageEditOutcome {
        samples_evaluated: evaluated,
        samples_changed: changed,
        min_height_m: min_height,
        max_height_m: max_height,
    })
}

/// Apply a brush falloff/symmetry dab to one layer page. Weights remain
/// normalized and sum to 255 after quantization.
pub fn paint_layer_page_brush(
    page: &mut TerrainLayerPage,
    stroke: &TerrainBrushStroke,
    layer_index: usize,
) -> Result<TerrainPageEditOutcome, TerrainPageError> {
    stroke
        .falloff
        .validate()
        .map_err(|error| TerrainPageError::Invalid(error.to_string()))?;
    if !stroke.radius_m.is_finite() || stroke.radius_m <= 0.0 {
        return Err(TerrainPageError::Invalid(
            "Paint radius must be finite and positive.".to_string(),
        ));
    }
    if !stroke.strength.is_finite() || !(0.0..=1.0).contains(&stroke.strength) {
        return Err(TerrainPageError::Invalid(
            "Paint strength must be finite and within 0..=1.".to_string(),
        ));
    }
    let layers = page.layer_count as usize;
    if layer_index >= layers {
        return Err(TerrainPageError::Invalid(format!(
            "Paint layer {layer_index} is outside 0..{layers}."
        )));
    }
    let grid = page.grid();
    let step = page.step_m;
    if grid < 2 || step <= 0.0 || !step.is_finite() || page.weights.len() != grid * grid * layers {
        return Err(TerrainPageError::Invalid(
            "layer page shape is inconsistent.".to_string(),
        ));
    }
    let source = page.weights.clone();
    let mut evaluated = 0usize;
    let mut changed = 0usize;
    for iz in 0..grid {
        let z = page.origin_z + iz as f32 * step;
        for ix in 0..grid {
            let x = page.origin_x + ix as f32 * step;
            let weight = stroke.weight_at(x, z);
            if weight <= 0.0 {
                continue;
            }
            let start = (iz * grid + ix) * layers;
            let mut weights = decode_layer_weights(&source[start..start + layers]);
            let blend = (stroke.strength * weight).clamp(0.0, 1.0);
            weights[layer_index] += (1.0 - weights[layer_index]) * blend;
            let total: f32 = weights
                .iter()
                .copied()
                .filter(|value| value.is_finite())
                .sum();
            if total > 1e-6 {
                for value in &mut weights {
                    *value = (*value / total).clamp(0.0, 1.0);
                }
            } else {
                weights.fill(0.0);
                weights[layer_index] = 1.0;
            }
            let quantized = quantize_layer_weights(&weights);
            if page.weights[start..start + layers] != quantized {
                changed += 1;
            }
            page.weights[start..start + layers].copy_from_slice(&quantized);
            evaluated += 1;
        }
    }
    Ok(TerrainPageEditOutcome {
        samples_evaluated: evaluated,
        samples_changed: changed,
        min_height_m: 0.0,
        max_height_m: 0.0,
    })
}

/// Fill one layer across a whole page or a clipped terrain-local rectangle.
///
/// `bounds` is `[min_x, min_z, max_x, max_z]` in terrain-local meters; `None`
/// fills the whole page. Every evaluated sample is blended toward one-hot
/// weights for `layer_index` by `strength` and then normalized/quantized, so
/// the stored weights always sum to 255. Rows are visited in a fixed order, so
/// identical pages and bounds always produce identical bytes.
pub fn fill_layer_page(
    page: &mut TerrainLayerPage,
    layer_index: usize,
    strength: f32,
    bounds: Option<&TerrainRegionBounds>,
) -> Result<TerrainPageEditOutcome, TerrainPageError> {
    validate_fill(page, layer_index, strength)?;
    if let Some(bounds) = bounds {
        bounds
            .validate("Fill bounds")
            .map_err(TerrainPageError::Invalid)?;
    }
    let layers = page.layer_count as usize;
    let grid = page.grid();
    let step = page.step_m;
    let mut evaluated = 0usize;
    let mut changed = 0usize;
    for iz in 0..grid {
        let z = page.origin_z + iz as f32 * step;
        if let Some(bounds) = bounds {
            if z < bounds.min_z - 1.0e-4 || z > bounds.max_z + 1.0e-4 {
                continue;
            }
        }
        for ix in 0..grid {
            let x = page.origin_x + ix as f32 * step;
            if let Some(bounds) = bounds {
                if x < bounds.min_x - 1.0e-4 || x > bounds.max_x + 1.0e-4 {
                    continue;
                }
            }
            let start = (iz * grid + ix) * layers;
            evaluated += 1;
            if blend_layer_one_hot(page, start, layers, layer_index, strength) {
                changed += 1;
            }
        }
    }
    Ok(TerrainPageEditOutcome {
        samples_evaluated: evaluated,
        samples_changed: changed,
        min_height_m: 0.0,
        max_height_m: 0.0,
    })
}

/// Fill one layer across the hard-edged area of a brush stroke.
///
/// The fill uses the stroke's dab centers, radius, symmetry and clip bounds,
/// but ignores the falloff curve: every sample inside the area (`weight_at`
/// returns a positive value) receives the same blend. This keeps `fill`
/// deterministic and independent from the sculpt falloff vocabulary.
pub fn fill_layer_page_brush(
    page: &mut TerrainLayerPage,
    stroke: &TerrainBrushStroke,
    layer_index: usize,
    strength: f32,
) -> Result<TerrainPageEditOutcome, TerrainPageError> {
    stroke
        .validate()
        .map_err(|error| TerrainPageError::Invalid(error.to_string()))?;
    validate_fill(page, layer_index, strength)?;
    let layers = page.layer_count as usize;
    let grid = page.grid();
    let step = page.step_m;
    let mut evaluated = 0usize;
    let mut changed = 0usize;
    for iz in 0..grid {
        let z = page.origin_z + iz as f32 * step;
        for ix in 0..grid {
            let x = page.origin_x + ix as f32 * step;
            if stroke.weight_at(x, z) <= 0.0 {
                continue;
            }
            let start = (iz * grid + ix) * layers;
            evaluated += 1;
            if blend_layer_one_hot(page, start, layers, layer_index, strength) {
                changed += 1;
            }
        }
    }
    Ok(TerrainPageEditOutcome {
        samples_evaluated: evaluated,
        samples_changed: changed,
        min_height_m: 0.0,
        max_height_m: 0.0,
    })
}

fn validate_fill(
    page: &TerrainLayerPage,
    layer_index: usize,
    strength: f32,
) -> Result<(), TerrainPageError> {
    if !strength.is_finite() || !(0.0..=1.0).contains(&strength) {
        return Err(TerrainPageError::Invalid(
            "Fill strength must be finite and within 0..=1.".to_string(),
        ));
    }
    let layers = page.layer_count as usize;
    if layer_index >= layers {
        return Err(TerrainPageError::Invalid(format!(
            "Fill layer {layer_index} is outside 0..{layers}."
        )));
    }
    let grid = page.grid();
    let step = page.step_m;
    if grid < 2 || step <= 0.0 || !step.is_finite() || page.weights.len() != grid * grid * layers {
        return Err(TerrainPageError::Invalid(
            "layer page shape is inconsistent.".to_string(),
        ));
    }
    Ok(())
}

/// Blend one sample toward one-hot weights for `layer_index` and store the
/// quantized, normalized result. Returns true when the stored bytes changed.
fn blend_layer_one_hot(
    page: &mut TerrainLayerPage,
    start: usize,
    layers: usize,
    layer_index: usize,
    strength: f32,
) -> bool {
    let mut weights = decode_layer_weights(&page.weights[start..start + layers]);
    let target = weights[layer_index].clamp(0.0, 1.0);
    let added = (1.0 - target) * strength.clamp(0.0, 1.0);
    weights[layer_index] = target + added;
    // Keep the sample normalized by taking the added coverage from the other
    // layers proportionally. A full-strength fill therefore becomes one-hot
    // instead of being rescaled back toward the previous weights.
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
    } else {
        weights.fill(0.0);
        weights[layer_index] = 1.0;
    }
    let quantized = quantize_layer_weights(&weights);
    let changed = page.weights[start..start + layers] != quantized;
    page.weights[start..start + layers].copy_from_slice(&quantized);
    changed
}

fn neighbor_min(heights: &[u16], grid: usize, ix: usize, iz: usize, base: f32, scale: f32) -> f32 {
    let left = heights[iz * grid + ix.saturating_sub(1)];
    let right = heights[iz * grid + (ix + 1).min(grid - 1)];
    let top = heights[iz.saturating_sub(1) * grid + ix];
    let bottom = heights[(iz + 1).min(grid - 1) * grid + ix];
    dequantize_height_m(left, base, scale)
        .min(dequantize_height_m(right, base, scale))
        .min(dequantize_height_m(top, base, scale))
        .min(dequantize_height_m(bottom, base, scale))
}

/// Edit a height page and write it atomically to `path`.
pub fn sculpt_height_page_to_path(
    path: impl AsRef<std::path::Path>,
    page: &mut TerrainHeightPage,
    stroke: &TerrainSculptStroke,
) -> Result<usize, TerrainEditError> {
    let edited = sculpt_height_page(page, stroke)?;
    super::io::write_height_page(path, page)?;
    Ok(edited)
}

/// Edit a layer page and write it atomically to `path`.
pub fn paint_layer_page_to_path(
    path: impl AsRef<std::path::Path>,
    page: &mut TerrainLayerPage,
    center_x: f32,
    center_z: f32,
    radius_m: f32,
    layer_index: usize,
    strength: f32,
) -> Result<usize, TerrainEditError> {
    let edited = paint_layer_page(page, center_x, center_z, radius_m, layer_index, strength)?;
    super::io::write_layer_page(path, page)?;
    Ok(edited)
}

/// Sculpt/paint validation or I/O error.
#[derive(Debug)]
pub enum TerrainEditError {
    Page(TerrainPageError),
    Io(super::io::TerrainPageIoError),
    Invalid(String),
}

impl fmt::Display for TerrainEditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Page(error) => write!(formatter, "{error}"),
            Self::Io(error) => write!(formatter, "{error}"),
            Self::Invalid(message) => write!(formatter, "Invalid terrain edit: {message}"),
        }
    }
}

impl std::error::Error for TerrainEditError {}

impl From<TerrainPageError> for TerrainEditError {
    fn from(value: TerrainPageError) -> Self {
        Self::Page(value)
    }
}

impl From<super::io::TerrainPageIoError> for TerrainEditError {
    fn from(value: super::io::TerrainPageIoError) -> Self {
        Self::Io(value)
    }
}

fn brush_weight(distance: f32, radius: f32) -> f32 {
    if radius <= 0.0 {
        return 0.0;
    }
    let t = (1.0 - distance / radius).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn neighbor_average(
    heights: &[u16],
    grid: usize,
    ix: usize,
    iz: usize,
    base: f32,
    scale: f32,
) -> f32 {
    let left = heights[iz * grid + ix.saturating_sub(1)];
    let right = heights[iz * grid + (ix + 1).min(grid - 1)];
    let top = heights[iz.saturating_sub(1) * grid + ix];
    let bottom = heights[(iz + 1).min(grid - 1) * grid + ix];
    let sum = dequantize_height_m(left, base, scale)
        + dequantize_height_m(right, base, scale)
        + dequantize_height_m(top, base, scale)
        + dequantize_height_m(bottom, base, scale);
    sum * 0.25
}
