//! Deterministic terrain brush primitives shared by sculpt, presets, previews
//! and the common surface-deform API.
//!
//! The brush operates on heights only. Page ownership, quantization and I/O are
//! implemented in `raf_assets::terrain::edit`, so previews and real edits use
//! the same falloff and mode rules.

use serde::{Deserialize, Serialize};

use super::generator::value_noise;
use super::regions::TerrainRegionBounds;
use super::types::mix_seed;

/// Smallest accepted brush radius, in meters.
pub const TERRAIN_MIN_BRUSH_RADIUS_M: f32 = 0.01;
/// Largest accepted brush radius, in meters.
pub const TERRAIN_MAX_BRUSH_RADIUS_M: f32 = 4096.0;
/// Largest accepted raise/lower/noise amplitude, in meters.
pub const TERRAIN_MAX_BRUSH_STRENGTH_M: f32 = 1024.0;
/// Largest accepted custom falloff sample count.
pub const TERRAIN_MAX_FALLOFF_SAMPLES: usize = 64;
/// Largest accepted preset/stroke spacing, in meters.
pub const TERRAIN_MAX_BRUSH_SPACING_M: f32 = 256.0;
/// Largest accepted terrace step, in meters.
pub const TERRAIN_MAX_TERRACE_STEP_M: f32 = 2048.0;

/// Brush falloff curve. `Custom` samples are ordered from the brush edge
/// (t=0) to its center (t=1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TerrainBrushFalloff {
    Smooth,
    Linear,
    Sharp,
    Custom { samples: Vec<f32> },
}

impl Default for TerrainBrushFalloff {
    fn default() -> Self {
        Self::Smooth
    }
}

impl TerrainBrushFalloff {
    /// Weight for a normalized radial coordinate `t` in `[0, 1]`, where 1 is
    /// the brush center and 0 is its outer edge.
    pub fn weight(&self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Smooth => t * t * (3.0 - 2.0 * t),
            Self::Linear => t,
            Self::Sharp => t * t * t,
            Self::Custom { samples } => sample_table(samples, t),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Self::Custom { samples } = self {
            if samples.len() < 2 {
                return Err("Custom falloff needs at least 2 samples.".to_string());
            }
            if samples.len() > TERRAIN_MAX_FALLOFF_SAMPLES {
                return Err(format!(
                    "Custom falloff exceeds {TERRAIN_MAX_FALLOFF_SAMPLES} samples."
                ));
            }
            if samples
                .iter()
                .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
            {
                return Err("Custom falloff samples must be finite and within 0..=1.".to_string());
            }
        }
        Ok(())
    }
}

/// Symmetry planes applied around a stroke origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerrainBrushSymmetry {
    None,
    X,
    Z,
    Both,
}

impl Default for TerrainBrushSymmetry {
    fn default() -> Self {
        Self::None
    }
}

impl TerrainBrushSymmetry {
    pub fn mirrors_x(self) -> bool {
        matches!(self, Self::X | Self::Both)
    }

    pub fn mirrors_z(self) -> bool {
        matches!(self, Self::Z | Self::Both)
    }
}

/// One sculpt operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TerrainBrushMode {
    Raise,
    Lower,
    Smooth,
    Flatten {
        target_height_m: f32,
    },
    Noise {
        amplitude_m: f32,
        frequency: f32,
        seed: u64,
    },
    Erode {
        strength: f32,
    },
    Terrace {
        step_m: f32,
        strength: f32,
    },
    /// Paint is page-weight specific; this marker keeps every UI mode in one
    /// command vocabulary. Height brushes reject it.
    PaintLayer {
        layer: u16,
    },
}

impl Default for TerrainBrushMode {
    fn default() -> Self {
        Self::Raise
    }
}

impl TerrainBrushMode {
    pub fn slug(&self) -> &'static str {
        match self {
            Self::Raise => "raise",
            Self::Lower => "lower",
            Self::Smooth => "smooth",
            Self::Flatten { .. } => "flatten",
            Self::Noise { .. } => "noise",
            Self::Erode { .. } => "erode",
            Self::Terrace { .. } => "terrace",
            Self::PaintLayer { .. } => "paint_layer",
        }
    }

    pub fn is_height_mode(&self) -> bool {
        !matches!(self, Self::PaintLayer { .. })
    }

    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Raise | Self::Lower => Ok(()),
            Self::Smooth => Ok(()),
            Self::Flatten { target_height_m } => {
                if !target_height_m.is_finite() || target_height_m.abs() > 32_768.0 {
                    return Err(
                        "Flatten target height must be finite and within ±32768 m.".to_string()
                    );
                }
                Ok(())
            }
            Self::Noise {
                amplitude_m,
                frequency,
                ..
            } => {
                if !amplitude_m.is_finite()
                    || !(-TERRAIN_MAX_BRUSH_STRENGTH_M..=TERRAIN_MAX_BRUSH_STRENGTH_M)
                        .contains(amplitude_m)
                {
                    return Err(format!(
                        "Noise amplitude must be finite and within ±{TERRAIN_MAX_BRUSH_STRENGTH_M} m."
                    ));
                }
                if !frequency.is_finite() || !(0.0001..=2.0).contains(frequency) {
                    return Err(
                        "Noise frequency must be finite and within 0.0001..=2.0 cycles/m."
                            .to_string(),
                    );
                }
                Ok(())
            }
            Self::Erode { strength } => {
                if !strength.is_finite() || !(0.0..=1.0).contains(strength) {
                    return Err("Erode strength must be finite and within 0..=1.".to_string());
                }
                Ok(())
            }
            Self::Terrace { step_m, strength } => {
                if !step_m.is_finite() || !(0.01..=TERRAIN_MAX_TERRACE_STEP_M).contains(step_m) {
                    return Err(format!(
                        "Terrace step must be finite and within 0.01..={TERRAIN_MAX_TERRACE_STEP_M} m."
                    ));
                }
                if !strength.is_finite() || !(0.0..=1.0).contains(strength) {
                    return Err("Terrace strength must be finite and within 0..=1.".to_string());
                }
                Ok(())
            }
            Self::PaintLayer { layer } => {
                if usize::from(*layer) >= super::types::TERRAIN_MAX_LAYERS {
                    return Err(format!(
                        "Paint layer index must be within 0..{}.",
                        super::types::TERRAIN_MAX_LAYERS
                    ));
                }
                Ok(())
            }
        }
    }
}

/// One deterministic brush dab. A stroke is a sequence of dabs generated by the
/// editor/UI; presets are also expressed as dabs so no second stamp code path
/// exists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainBrushStroke {
    pub center_x: f32,
    pub center_z: f32,
    pub radius_m: f32,
    /// Meters for Raise/Lower/Noise, normalized 0..=1 for Smooth/Flatten/Erode/Terrace.
    pub strength: f32,
    pub mode: TerrainBrushMode,
    pub falloff: TerrainBrushFalloff,
    pub symmetry: TerrainBrushSymmetry,
    /// World/terrain-local XZ origin for symmetry planes.
    pub symmetry_origin: [f32; 2],
    /// Optional spacing used by path/line strokes; a single dab ignores it.
    pub spacing_m: f32,
    /// Snap the dab center to this grid; 0 disables snapping.
    pub grid_snap_m: f32,
    /// Optional clip rectangle. Samples outside are not evaluated.
    pub bounds: Option<TerrainRegionBounds>,
}

impl Default for TerrainBrushStroke {
    fn default() -> Self {
        Self {
            center_x: 0.0,
            center_z: 0.0,
            radius_m: 1.0,
            strength: 0.0,
            mode: TerrainBrushMode::Raise,
            falloff: TerrainBrushFalloff::default(),
            symmetry: TerrainBrushSymmetry::default(),
            symmetry_origin: [0.0, 0.0],
            spacing_m: 0.0,
            grid_snap_m: 0.0,
            bounds: None,
        }
    }
}

impl TerrainBrushStroke {
    pub fn raise(center_x: f32, center_z: f32, radius_m: f32, height_m: f32) -> Self {
        Self {
            center_x,
            center_z,
            radius_m,
            strength: height_m,
            mode: TerrainBrushMode::Raise,
            ..Self::default()
        }
    }

    pub fn lower(center_x: f32, center_z: f32, radius_m: f32, height_m: f32) -> Self {
        Self {
            center_x,
            center_z,
            radius_m,
            strength: height_m,
            mode: TerrainBrushMode::Lower,
            ..Self::default()
        }
    }

    pub fn smooth(center_x: f32, center_z: f32, radius_m: f32, strength: f32) -> Self {
        Self {
            center_x,
            center_z,
            radius_m,
            strength,
            mode: TerrainBrushMode::Smooth,
            ..Self::default()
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
            mode: TerrainBrushMode::Flatten { target_height_m },
            ..Self::default()
        }
    }

    pub fn with_falloff(mut self, falloff: TerrainBrushFalloff) -> Self {
        self.falloff = falloff;
        self
    }

    pub fn with_symmetry(mut self, symmetry: TerrainBrushSymmetry, origin: [f32; 2]) -> Self {
        self.symmetry = symmetry;
        self.symmetry_origin = origin;
        self
    }

    pub fn with_bounds(mut self, bounds: Option<TerrainRegionBounds>) -> Self {
        self.bounds = bounds;
        self
    }

    /// Centers after grid snap and symmetry expansion.
    pub fn dab_centers(&self) -> Vec<[f32; 2]> {
        let mut center = [self.center_x, self.center_z];
        if self.grid_snap_m.is_finite() && self.grid_snap_m > 0.0 {
            center[0] = (center[0] / self.grid_snap_m).round() * self.grid_snap_m;
            center[1] = (center[1] / self.grid_snap_m).round() * self.grid_snap_m;
        }
        let mut centers = vec![center];
        let origin = self.symmetry_origin;
        if self.symmetry.mirrors_x() {
            centers.push([origin[0] * 2.0 - center[0], center[1]]);
        }
        if self.symmetry.mirrors_z() {
            centers.push([center[0], origin[1] * 2.0 - center[1]]);
        }
        if self.symmetry.mirrors_x() && self.symmetry.mirrors_z() {
            centers.push([origin[0] * 2.0 - center[0], origin[1] * 2.0 - center[1]]);
        }
        centers.sort_by(|a, b| {
            a[0].partial_cmp(&b[0])
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a[1].partial_cmp(&b[1]).unwrap_or(std::cmp::Ordering::Equal))
        });
        centers.dedup_by(|a, b| a == b);
        centers
    }

    /// Brush weight at a sample position. When symmetry creates several dabs,
    /// the nearest dab wins so weights never add past 1.
    pub fn weight_at(&self, x: f32, z: f32) -> f32 {
        if let Some(bounds) = self.bounds {
            if !bounds.contains_point(x, z) {
                return 0.0;
            }
        }
        let radius = self.radius_m;
        if !radius.is_finite() || radius <= 0.0 {
            return 0.0;
        }
        let radius_squared = radius * radius;
        let mut best = 0.0f32;
        for center in self.dab_centers() {
            let dx = x - center[0];
            let dz = z - center[1];
            let distance_squared = dx * dx + dz * dz;
            if distance_squared > radius_squared {
                continue;
            }
            let t = 1.0 - (distance_squared.sqrt() / radius).clamp(0.0, 1.0);
            best = best.max(self.falloff.weight(t));
        }
        best
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.center_x.is_finite()
            || !self.center_z.is_finite()
            || self.center_x.abs() > 1_000_000.0
            || self.center_z.abs() > 1_000_000.0
        {
            return Err("Brush center must be finite and within ±1,000,000 m.".to_string());
        }
        if !self.radius_m.is_finite()
            || !(TERRAIN_MIN_BRUSH_RADIUS_M..=TERRAIN_MAX_BRUSH_RADIUS_M).contains(&self.radius_m)
        {
            return Err(format!(
                "Brush radius must be within {TERRAIN_MIN_BRUSH_RADIUS_M}..={TERRAIN_MAX_BRUSH_RADIUS_M} m."
            ));
        }
        if !self.strength.is_finite() {
            return Err("Brush strength must be finite.".to_string());
        }
        match &self.mode {
            TerrainBrushMode::Raise | TerrainBrushMode::Lower => {
                if !(-TERRAIN_MAX_BRUSH_STRENGTH_M..=TERRAIN_MAX_BRUSH_STRENGTH_M)
                    .contains(&self.strength)
                {
                    return Err(format!(
                        "Brush strength must be within ±{TERRAIN_MAX_BRUSH_STRENGTH_M} m."
                    ));
                }
            }
            TerrainBrushMode::Smooth
            | TerrainBrushMode::Flatten { .. }
            | TerrainBrushMode::Erode { .. }
            | TerrainBrushMode::Terrace { .. } => {
                if !(0.0..=1.0).contains(&self.strength) {
                    return Err("Brush strength must be within 0..=1 for this mode.".to_string());
                }
            }
            TerrainBrushMode::Noise { .. } => {}
            TerrainBrushMode::PaintLayer { .. } => {
                return Err(
                    "Paint layer mode must use terrain.paint, not a height brush.".to_string(),
                );
            }
        }
        self.mode.validate()?;
        self.falloff.validate()?;
        if !self.symmetry_origin[0].is_finite() || !self.symmetry_origin[1].is_finite() {
            return Err("Brush symmetry origin must be finite.".to_string());
        }
        if !self.spacing_m.is_finite()
            || !(0.0..=TERRAIN_MAX_BRUSH_SPACING_M).contains(&self.spacing_m)
        {
            return Err(format!(
                "Brush spacing must be finite and within 0..={TERRAIN_MAX_BRUSH_SPACING_M} m."
            ));
        }
        if !self.grid_snap_m.is_finite()
            || !(0.0..=TERRAIN_MAX_BRUSH_SPACING_M).contains(&self.grid_snap_m)
        {
            return Err(format!(
                "Brush grid snap must be finite and within 0..={TERRAIN_MAX_BRUSH_SPACING_M} m."
            ));
        }
        if let Some(bounds) = self.bounds {
            bounds.validate("Brush clip")?;
        }
        Ok(())
    }
}

/// Apply one brush dab to a float height grid. Used by preset previews and by
/// CPU-only tools. Returns the number of samples evaluated.
pub fn apply_height_brush(
    heights: &mut [f32],
    resolution: usize,
    origin_x: f32,
    origin_z: f32,
    step_m: f32,
    stroke: &TerrainBrushStroke,
) -> Result<usize, String> {
    stroke.validate()?;
    if resolution < 2
        || heights.len() != resolution * resolution
        || !step_m.is_finite()
        || step_m <= 0.0
        || !origin_x.is_finite()
        || !origin_z.is_finite()
    {
        return Err("Brush grid shape is inconsistent.".to_string());
    }
    let source = heights.to_vec();
    let radius = stroke.radius_m;
    let radius_squared = radius * radius;
    let centers = stroke.dab_centers();
    let mut evaluated = 0usize;
    for iz in 0..resolution {
        let z = origin_z + iz as f32 * step_m;
        for ix in 0..resolution {
            let x = origin_x + ix as f32 * step_m;
            if let Some(bounds) = stroke.bounds {
                if !bounds.contains_point(x, z) {
                    continue;
                }
            }
            let mut nearest: Option<(f32, f32, f32)> = None;
            for center in &centers {
                let dx = x - center[0];
                let dz = z - center[1];
                let distance_squared = dx * dx + dz * dz;
                if distance_squared > radius_squared {
                    continue;
                }
                let t = 1.0 - (distance_squared.sqrt() / radius).clamp(0.0, 1.0);
                let weight = stroke.falloff.weight(t);
                if weight > nearest.map_or(0.0, |(_, _, current)| current) {
                    nearest = Some((center[0], center[1], weight));
                }
            }
            let Some((center_x, center_z, weight)) = nearest else {
                continue;
            };
            if weight <= 0.0 {
                continue;
            }
            let index = iz * resolution + ix;
            let current = source[index];
            let target = match &stroke.mode {
                TerrainBrushMode::Raise => current + stroke.strength * weight,
                TerrainBrushMode::Lower => current - stroke.strength * weight,
                TerrainBrushMode::Smooth => {
                    let average = float_neighbor_average(&source, resolution, ix, iz);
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
                    let lowest = float_neighbor_min(&source, resolution, ix, iz);
                    let drop = (current - lowest).max(0.0);
                    current - drop * *strength * weight * 0.5
                }
                TerrainBrushMode::Terrace { step_m, strength } => {
                    let stepped = (current / *step_m).round() * *step_m;
                    current + (stepped - current) * *strength * weight
                }
                TerrainBrushMode::PaintLayer { .. } => current,
            };
            if target.is_finite() {
                heights[index] = target;
                evaluated += 1;
            }
            let _ = (center_x, center_z);
        }
    }
    Ok(evaluated)
}

fn sample_table(samples: &[f32], t: f32) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    if samples.len() == 1 {
        return samples[0].clamp(0.0, 1.0);
    }
    let position = t.clamp(0.0, 1.0) * (samples.len() - 1) as f32;
    let index = position.floor() as usize;
    let next = (index + 1).min(samples.len() - 1);
    let fraction = position - index as f32;
    let a = samples[index].clamp(0.0, 1.0);
    let b = samples[next].clamp(0.0, 1.0);
    a + (b - a) * fraction
}

fn float_neighbor_average(heights: &[f32], resolution: usize, ix: usize, iz: usize) -> f32 {
    let left = heights[iz * resolution + ix.saturating_sub(1)];
    let right = heights[iz * resolution + (ix + 1).min(resolution - 1)];
    let top = heights[iz.saturating_sub(1) * resolution + ix];
    let bottom = heights[(iz + 1).min(resolution - 1) * resolution + ix];
    (left + right + top + bottom) * 0.25
}

fn float_neighbor_min(heights: &[f32], resolution: usize, ix: usize, iz: usize) -> f32 {
    let left = heights[iz * resolution + ix.saturating_sub(1)];
    let right = heights[iz * resolution + (ix + 1).min(resolution - 1)];
    let top = heights[iz.saturating_sub(1) * resolution + ix];
    let bottom = heights[(iz + 1).min(resolution - 1) * resolution + ix];
    left.min(right).min(top).min(bottom)
}
