//! Brush configuration for the Terrain workspace.
//!
//! The editor owns the transient brush configuration and converts it into the
//! domain brush stroke. The stroke itself, its falloff, its symmetry planes
//! and its validation belong to `raf_core::terrain`: the workspace never
//! re-implements them.

use raf_core::terrain::{
    TerrainBrushFalloff, TerrainBrushMode, TerrainBrushStroke, TerrainBrushSymmetry,
};

/// Meters added or removed per unit of normalized strength and per meter of
/// brush radius for the height modes.
///
/// The default brush keeps the stroke magnitude the panel produced before the
/// workspace existed.
pub const TERRAIN_SCULPT_METERS_PER_RADIUS: f32 = 0.25;

/// Smallest brush diameter the editor accepts, in meters.
pub const TERRAIN_BRUSH_MIN_SIZE_M: f32 = 0.5;

/// Largest brush diameter the editor accepts, in meters.
pub const TERRAIN_BRUSH_MAX_SIZE_M: f32 = 512.0;

/// Default brush diameter, in meters.
pub const TERRAIN_BRUSH_DEFAULT_SIZE_M: f32 = 8.0;

/// Smallest accepted stamp spacing, in meters.
pub const TERRAIN_BRUSH_MIN_SPACING_M: f32 = 0.05;

/// Grid step used when the snap is enabled, in meters.
pub const TERRAIN_BRUSH_GRID_STEP_M: f32 = 0.5;

/// Frequency used by the noise tool, in cycles per meter.
pub const TERRAIN_BRUSH_NOISE_FREQUENCY: f32 = 0.05;

/// Default noise amplitude, in meters.
pub const TERRAIN_BRUSH_NOISE_AMPLITUDE_M: f32 = 1.0;

/// Smallest accepted noise amplitude, in meters.
pub const TERRAIN_BRUSH_MIN_NOISE_AMPLITUDE_M: f32 = 0.001;

/// Largest accepted noise amplitude, in meters.
pub const TERRAIN_BRUSH_MAX_NOISE_AMPLITUDE_M: f32 = 64.0;

/// Smallest accepted noise frequency, in cycles per meter.
pub const TERRAIN_BRUSH_MIN_NOISE_FREQUENCY: f32 = 0.0001;

/// Largest accepted noise frequency, in cycles per meter.
pub const TERRAIN_BRUSH_MAX_NOISE_FREQUENCY: f32 = 10.0;

/// Default terrace step, in meters.
pub const TERRAIN_BRUSH_TERRACE_STEP_M: f32 = 1.0;

/// Smallest accepted terrace step, in meters.
pub const TERRAIN_BRUSH_MIN_TERRACE_STEP_M: f32 = 0.01;

/// Largest accepted terrace step, in meters.
pub const TERRAIN_BRUSH_MAX_TERRACE_STEP_M: f32 = 64.0;

/// Mode-specific parameters offered by the brush bar.
///
/// The terrain domain owns the brush modes; this editor state only remembers
/// what the author typed beside the active mode so the panel and the viewport
/// shelf send exactly those values to `terrain.sculpt`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainSculptSettings {
    noise_amplitude_m: f32,
    noise_frequency: f32,
    noise_seed: u64,
    terrace_step_m: f32,
}

impl Default for TerrainSculptSettings {
    fn default() -> Self {
        Self {
            noise_amplitude_m: TERRAIN_BRUSH_NOISE_AMPLITUDE_M,
            noise_frequency: TERRAIN_BRUSH_NOISE_FREQUENCY,
            noise_seed: 0,
            terrace_step_m: TERRAIN_BRUSH_TERRACE_STEP_M,
        }
    }
}

impl TerrainSculptSettings {
    pub fn noise_amplitude_m(&self) -> f32 {
        self.noise_amplitude_m
    }

    pub fn set_noise_amplitude_m(&mut self, value: f32) -> bool {
        let next = if value.is_finite() {
            value.clamp(
                TERRAIN_BRUSH_MIN_NOISE_AMPLITUDE_M,
                TERRAIN_BRUSH_MAX_NOISE_AMPLITUDE_M,
            )
        } else {
            self.noise_amplitude_m
        };
        if (self.noise_amplitude_m - next).abs() <= f32::EPSILON {
            return false;
        }
        self.noise_amplitude_m = next;
        true
    }

    pub fn noise_frequency(&self) -> f32 {
        self.noise_frequency
    }

    pub fn set_noise_frequency(&mut self, value: f32) -> bool {
        let next = if value.is_finite() {
            value.clamp(
                TERRAIN_BRUSH_MIN_NOISE_FREQUENCY,
                TERRAIN_BRUSH_MAX_NOISE_FREQUENCY,
            )
        } else {
            self.noise_frequency
        };
        if (self.noise_frequency - next).abs() <= f32::EPSILON {
            return false;
        }
        self.noise_frequency = next;
        true
    }

    pub fn noise_seed(&self) -> u64 {
        self.noise_seed
    }

    pub fn set_noise_seed(&mut self, seed: u64) -> bool {
        if self.noise_seed == seed {
            return false;
        }
        self.noise_seed = seed;
        true
    }

    pub fn terrace_step_m(&self) -> f32 {
        self.terrace_step_m
    }

    pub fn set_terrace_step_m(&mut self, value: f32) -> bool {
        let next = if value.is_finite() {
            value.clamp(
                TERRAIN_BRUSH_MIN_TERRACE_STEP_M,
                TERRAIN_BRUSH_MAX_TERRACE_STEP_M,
            )
        } else {
            self.terrace_step_m
        };
        if (self.terrace_step_m - next).abs() <= f32::EPSILON {
            return false;
        }
        self.terrace_step_m = next;
        true
    }
}

/// Ready-made brush configurations offered by the brush bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrushPreset {
    Soft,
    Hard,
    Detail,
}

impl BrushPreset {
    pub const ALL: [Self; 3] = [Self::Soft, Self::Hard, Self::Detail];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Soft => "soft",
            Self::Hard => "hard",
            Self::Detail => "detail",
        }
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Soft => "terrain.brush.preset.soft",
            Self::Hard => "terrain.brush.preset.hard",
            Self::Detail => "terrain.brush.preset.detail",
        }
    }

    pub const fn command(self) -> &'static str {
        match self {
            Self::Soft => "terrain.brush.preset.soft",
            Self::Hard => "terrain.brush.preset.hard",
            Self::Detail => "terrain.brush.preset.detail",
        }
    }

    /// Falloff curve applied by this preset.
    pub fn falloff(self) -> TerrainBrushFalloff {
        match self {
            Self::Soft => TerrainBrushFalloff::Smooth,
            Self::Hard => TerrainBrushFalloff::Sharp,
            Self::Detail => TerrainBrushFalloff::Linear,
        }
    }

    /// Normalized strength applied by this preset.
    pub const fn strength(self) -> f32 {
        match self {
            Self::Soft => 0.5,
            Self::Hard => 0.9,
            Self::Detail => 0.35,
        }
    }

    /// Spacing applied by this preset, as a fraction of the brush size.
    pub const fn spacing_ratio(self) -> f32 {
        match self {
            Self::Soft => 0.12,
            Self::Hard => 0.2,
            Self::Detail => 0.06,
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        let normalized = slug.trim().to_ascii_lowercase();
        Self::ALL
            .iter()
            .copied()
            .find(|preset| preset.slug() == normalized)
    }
}

/// Editor-owned brush configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainBrushSettings {
    size_m: f32,
    strength: f32,
    falloff: TerrainBrushFalloff,
    spacing_m: f32,
    symmetry: TerrainBrushSymmetry,
    grid_snap_m: f32,
}

impl Default for TerrainBrushSettings {
    fn default() -> Self {
        Self {
            size_m: TERRAIN_BRUSH_DEFAULT_SIZE_M,
            strength: 0.5,
            falloff: TerrainBrushFalloff::Smooth,
            spacing_m: TERRAIN_BRUSH_DEFAULT_SIZE_M * 0.15,
            symmetry: TerrainBrushSymmetry::None,
            grid_snap_m: TERRAIN_BRUSH_GRID_STEP_M,
        }
    }
}

impl TerrainBrushSettings {
    pub fn size_m(&self) -> f32 {
        self.size_m
    }

    pub fn set_size_m(&mut self, value: f32) -> bool {
        let next = clamp_size(value);
        if (self.size_m - next).abs() <= f32::EPSILON {
            return false;
        }
        self.size_m = next;
        self.spacing_m = self.spacing_m.clamp(TERRAIN_BRUSH_MIN_SPACING_M, next);
        true
    }

    pub fn strength(&self) -> f32 {
        self.strength
    }

    pub fn set_strength(&mut self, value: f32) -> bool {
        let next = if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            self.strength
        };
        if (self.strength - next).abs() <= f32::EPSILON {
            return false;
        }
        self.strength = next;
        true
    }

    pub fn falloff(&self) -> &TerrainBrushFalloff {
        &self.falloff
    }

    pub fn set_falloff(&mut self, falloff: TerrainBrushFalloff) -> bool {
        if self.falloff == falloff {
            return false;
        }
        self.falloff = falloff;
        true
    }

    pub fn spacing_m(&self) -> f32 {
        self.spacing_m
    }

    pub fn set_spacing_m(&mut self, value: f32) -> bool {
        let next = if value.is_finite() {
            value.clamp(TERRAIN_BRUSH_MIN_SPACING_M, self.size_m)
        } else {
            self.spacing_m
        };
        if (self.spacing_m - next).abs() <= f32::EPSILON {
            return false;
        }
        self.spacing_m = next;
        true
    }

    pub fn symmetry(&self) -> TerrainBrushSymmetry {
        self.symmetry
    }

    /// True when the brush mirrors its dabs across the X axis.
    pub fn symmetry_x(&self) -> bool {
        self.symmetry.mirrors_x()
    }

    /// True when the brush mirrors its dabs across the Z axis.
    pub fn symmetry_z(&self) -> bool {
        self.symmetry.mirrors_z()
    }

    pub fn set_symmetry(&mut self, symmetry: TerrainBrushSymmetry) -> bool {
        if self.symmetry == symmetry {
            return false;
        }
        self.symmetry = symmetry;
        true
    }

    pub fn mirrors_x(&self) -> bool {
        self.symmetry.mirrors_x()
    }

    pub fn mirrors_z(&self) -> bool {
        self.symmetry.mirrors_z()
    }

    pub fn grid_snap_m(&self) -> f32 {
        self.grid_snap_m
    }

    pub fn set_grid_snap_m(&mut self, value: f32) -> bool {
        let next = if value.is_finite() {
            value.max(0.0)
        } else {
            self.grid_snap_m
        };
        if (self.grid_snap_m - next).abs() <= f32::EPSILON {
            return false;
        }
        self.grid_snap_m = next;
        true
    }

    pub fn grid_snap(&self) -> bool {
        self.grid_snap_m > 0.0
    }

    pub fn set_grid_snap(&mut self, value: bool) -> bool {
        self.set_grid_snap_m(if value {
            TERRAIN_BRUSH_GRID_STEP_M
        } else {
            0.0
        })
    }

    /// Applies a ready-made brush configuration.
    pub fn apply_preset(&mut self, preset: BrushPreset) -> bool {
        let spacing = self.size_m * preset.spacing_ratio();
        let changed = self.falloff != preset.falloff()
            || (self.strength - preset.strength()).abs() > f32::EPSILON
            || (self.spacing_m - spacing).abs() > f32::EPSILON;
        self.falloff = preset.falloff();
        self.strength = preset.strength();
        self.spacing_m = spacing.clamp(TERRAIN_BRUSH_MIN_SPACING_M, self.size_m);
        changed
    }

    /// Radius of the brush footprint, in meters.
    pub fn radius_m(&self) -> f32 {
        self.size_m * 0.5
    }

    /// Height delta applied by one raise or lower dab, in meters.
    pub fn sculpt_meters(&self) -> f32 {
        self.strength * self.size_m * TERRAIN_SCULPT_METERS_PER_RADIUS
    }

    /// Builds the domain stroke for one dab.
    ///
    /// The height modes receive meters and the normalized modes receive the
    /// blended strength, exactly as the domain brush validates them.
    pub fn stroke(&self, mode: &TerrainBrushMode, x: f32, z: f32) -> TerrainBrushStroke {
        let strength = match mode {
            TerrainBrushMode::Raise | TerrainBrushMode::Lower => self.sculpt_meters(),
            TerrainBrushMode::Noise { .. } => self.sculpt_meters(),
            _ => self.strength.clamp(0.0, 1.0),
        };
        TerrainBrushStroke {
            center_x: x,
            center_z: z,
            radius_m: self.radius_m(),
            strength,
            mode: mode.clone(),
            falloff: self.falloff.clone(),
            symmetry: self.symmetry,
            symmetry_origin: [0.0, 0.0],
            spacing_m: self.spacing_m,
            grid_snap_m: self.grid_snap_m,
            bounds: None,
        }
    }
}

/// Builds the noise mode for the current brush configuration.
pub fn noise_mode(settings: &TerrainBrushSettings, seed: u64) -> TerrainBrushMode {
    TerrainBrushMode::Noise {
        amplitude_m: settings.sculpt_meters(),
        frequency: TERRAIN_BRUSH_NOISE_FREQUENCY,
        seed,
    }
}

/// Builds the terrace mode for the current brush configuration.
pub fn terrace_mode(settings: &TerrainBrushSettings) -> TerrainBrushMode {
    TerrainBrushMode::Terrace {
        step_m: (settings.size_m() * 0.25).max(0.01),
        strength: settings.strength().clamp(0.0, 1.0),
    }
}

/// Builds the erosion mode for the current brush configuration.
pub fn erode_mode(settings: &TerrainBrushSettings) -> TerrainBrushMode {
    TerrainBrushMode::Erode {
        strength: settings.strength().clamp(0.0, 1.0),
    }
}

fn clamp_size(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(TERRAIN_BRUSH_MIN_SIZE_M, TERRAIN_BRUSH_MAX_SIZE_M)
    } else {
        TERRAIN_BRUSH_DEFAULT_SIZE_M
    }
}

/// Samples a stroke path into stamp positions spaced by `spacing_m`.
///
/// The sampler is pure: it never touches terrain data. The editor turns the
/// samples into bounded domain commands.
pub fn sample_stroke_path(path: &[(f32, f32)], spacing_m: f32) -> Vec<(f32, f32)> {
    let spacing = if spacing_m.is_finite() && spacing_m > 0.0 {
        spacing_m
    } else {
        TERRAIN_BRUSH_MIN_SPACING_M
    };
    let mut samples: Vec<(f32, f32)> = Vec::new();
    let mut last: Option<(f32, f32)> = None;
    for point in path {
        let Some(previous) = last else {
            samples.push(*point);
            last = Some(*point);
            continue;
        };
        let dx = point.0 - previous.0;
        let dz = point.1 - previous.1;
        let segment = (dx * dx + dz * dz).sqrt();
        if segment <= f32::EPSILON {
            continue;
        }
        let steps = (segment / spacing).floor().max(1.0) as usize;
        for step in 1..=steps {
            let amount = step as f32 / steps as f32;
            samples.push((previous.0 + dx * amount, previous.1 + dz * amount));
        }
        last = Some(*point);
    }
    samples
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_brush_keeps_the_previous_stroke_magnitude() {
        let brush = TerrainBrushSettings::default();
        assert!((brush.sculpt_meters() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn brush_size_is_clamped_to_the_supported_range() {
        let mut brush = TerrainBrushSettings::default();
        assert!(brush.set_size_m(0.01));
        assert_eq!(brush.size_m(), TERRAIN_BRUSH_MIN_SIZE_M);
        assert!(brush.set_size_m(10_000.0));
        assert_eq!(brush.size_m(), TERRAIN_BRUSH_MAX_SIZE_M);
        assert!(!brush.set_size_m(TERRAIN_BRUSH_MAX_SIZE_M));
    }

    #[test]
    fn the_stroke_carries_the_domain_falloff_and_symmetry() {
        let mut brush = TerrainBrushSettings::default();
        brush.set_symmetry(TerrainBrushSymmetry::Both);
        brush.set_grid_snap(true);
        let stroke = brush.stroke(&TerrainBrushMode::Raise, 3.0, 4.0);
        assert_eq!(stroke.mode.slug(), "raise");
        assert_eq!(stroke.symmetry, TerrainBrushSymmetry::Both);
        assert_eq!(stroke.dab_centers().len(), 4);
        assert!(stroke.validate().is_ok());
    }

    #[test]
    fn mode_specific_settings_clamp_to_the_supported_range() {
        let mut sculpt = TerrainSculptSettings::default();
        assert!(sculpt.set_noise_amplitude_m(0.0));
        assert_eq!(
            sculpt.noise_amplitude_m(),
            TERRAIN_BRUSH_MIN_NOISE_AMPLITUDE_M
        );
        assert!(sculpt.set_noise_frequency(100.0));
        assert_eq!(
            sculpt.noise_frequency(),
            TERRAIN_BRUSH_MAX_NOISE_FREQUENCY
        );
        assert!(sculpt.set_noise_seed(42));
        assert_eq!(sculpt.noise_seed(), 42);
        assert!(sculpt.set_terrace_step_m(0.0));
        assert_eq!(
            sculpt.terrace_step_m(),
            TERRAIN_BRUSH_MIN_TERRACE_STEP_M
        );
    }

    #[test]
    fn stroke_path_is_sampled_at_the_configured_spacing() {
        let samples = sample_stroke_path(&[(0.0, 0.0), (10.0, 0.0)], 2.0);
        assert!(samples.len() >= 5, "{}", samples.len());
        let last = samples[samples.len() - 1];
        assert!((last.0 - 10.0).abs() < 1e-4);
    }
}
