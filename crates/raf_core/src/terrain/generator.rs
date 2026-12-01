//! Deterministic integer-hash value noise and terrain height generation.
//!
//! Generation uses `f64` intermediates and integer lattice hashing so the same
//! seed, chunk, and generator version produce identical samples on every
//! platform. Heights are quantized into the shared `u16` page representation.

use super::heightfield::{
    chunk_cells, quantize_height_m, ChunkCoord, HeightField, HeightFieldError,
};
use super::types::{mix_seed, TerrainGeneratorParams, TerrainNoiseKind};

/// Current generator algorithm version. Changing the algorithm requires a
/// version bump so existing `.rterrain` assets keep their intended look.
pub const TERRAIN_GENERATOR_VERSION: u32 = 1;

/// Deterministic terrain height generator.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainGenerator {
    seed: u64,
    params: TerrainGeneratorParams,
    base_height_m: f32,
    height_scale_m: f32,
}

impl TerrainGenerator {
    pub fn new(
        seed: u64,
        params: TerrainGeneratorParams,
        base_height_m: f32,
        height_scale_m: f32,
    ) -> Result<Self, String> {
        params.validate()?;
        if !base_height_m.is_finite() {
            return Err("Terrain base height must be finite.".to_string());
        }
        if !height_scale_m.is_finite() || height_scale_m <= 0.0 {
            return Err("Terrain height scale must be finite and positive.".to_string());
        }
        Ok(Self {
            seed,
            params,
            base_height_m,
            height_scale_m,
        })
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn params(&self) -> &TerrainGeneratorParams {
        &self.params
    }

    pub fn base_height_m(&self) -> f32 {
        self.base_height_m
    }

    pub fn height_scale_m(&self) -> f32 {
        self.height_scale_m
    }

    /// Normalized terrain sample in `[-1, 1]`, before terrace shaping.
    pub fn normalized_height_at(&self, world_x: f32, world_z: f32) -> f32 {
        if !world_x.is_finite() || !world_z.is_finite() {
            return 0.0;
        }
        let mut x = world_x as f64;
        let mut z = world_z as f64;
        if let Some(warp) = self.params.warp {
            if warp.amplitude_m > 0.0 {
                let frequency = warp.frequency as f64;
                let amplitude = warp.amplitude_m as f64;
                let warp_x = value_noise(
                    x * frequency + 31.416,
                    z * frequency - 47.853,
                    mix_seed(self.seed, 0xA11C_E5E1),
                );
                let warp_z = value_noise(
                    x * frequency - 9.721,
                    z * frequency + 12.913,
                    mix_seed(self.seed, 0xB22D_F6F2),
                );
                x += warp_x * amplitude;
                z += warp_z * amplitude;
            }
        }
        let noise = match self.params.kind {
            TerrainNoiseKind::Fbm => self.fbm(x, z),
            TerrainNoiseKind::RidgedFbm => self.ridged_fbm(x, z),
        };
        noise.clamp(-1.0, 1.0) as f32
    }

    /// Final height in meters, including base offset and terrace shaping.
    ///
    /// The result is clamped to `[base - scale, base + scale]`, the exact range
    /// representable by the `u16` page format.
    pub fn height_at(&self, world_x: f32, world_z: f32) -> f32 {
        let normalized = self.normalized_height_at(world_x, world_z);
        let mut height = self.base_height_m + normalized * self.height_scale_m;
        if let Some(terrace) = self.params.terrace {
            if terrace.strength > 0.0 {
                let stepped = (height / terrace.step_m).round() * terrace.step_m;
                height += (stepped - height) * terrace.strength;
            }
        }
        let low = self.base_height_m - self.height_scale_m;
        let high = self.base_height_m + self.height_scale_m;
        height.clamp(low, high)
    }

    /// Generate a quantized grid over an arbitrary XZ rectangle.
    pub fn generate_grid(
        &self,
        origin_x: f32,
        origin_z: f32,
        samples: usize,
        step_m: f32,
    ) -> Result<HeightField, HeightFieldError> {
        if samples < 2 {
            return Err(HeightFieldError::Invalid(
                "samples must be at least 2".to_string(),
            ));
        }
        if samples > super::heightfield::TERRAIN_MAX_PAGE_GRID {
            return Err(HeightFieldError::Invalid(format!(
                "samples {samples} exceed {}",
                super::heightfield::TERRAIN_MAX_PAGE_GRID
            )));
        }
        if !step_m.is_finite() || step_m <= 0.0 {
            return Err(HeightFieldError::Invalid(
                "step_m must be finite and positive".to_string(),
            ));
        }
        let mut heights = Vec::with_capacity(samples * samples);
        for iz in 0..samples {
            let world_z = origin_z + iz as f32 * step_m;
            for ix in 0..samples {
                let world_x = origin_x + ix as f32 * step_m;
                let height = self.height_at(world_x, world_z);
                heights.push(quantize_height_m(
                    height,
                    self.base_height_m,
                    self.height_scale_m,
                ));
            }
        }
        HeightField::new(
            origin_x,
            origin_z,
            samples,
            step_m,
            self.base_height_m,
            self.height_scale_m,
            heights,
        )
    }

    /// Generate one chunk with an optional halo of shared samples.
    pub fn generate_chunk(
        &self,
        chunk: ChunkCoord,
        chunk_size_m: f32,
        resolution_m: f32,
        halo: usize,
    ) -> Result<HeightField, HeightFieldError> {
        let cells = chunk_cells(chunk_size_m, resolution_m).ok_or_else(|| {
            HeightFieldError::Invalid(format!(
                "chunk size {chunk_size_m} m is not divisible by resolution {resolution_m} m"
            ))
        })?;
        let samples = cells + 1;
        let step = resolution_m;
        self.generate_chunk_grid(chunk, chunk_size_m, samples, step, halo)
    }

    /// Generate one page grid for a LOD level. The footprint stays one chunk;
    /// the sample spacing doubles per level.
    pub fn generate_chunk_lod(
        &self,
        chunk: ChunkCoord,
        chunk_size_m: f32,
        base_resolution_m: f32,
        lod: u8,
        halo: usize,
    ) -> Result<HeightField, HeightFieldError> {
        let cells = chunk_cells(chunk_size_m, base_resolution_m).ok_or_else(|| {
            HeightFieldError::Invalid(format!(
                "chunk size {chunk_size_m} m is not divisible by resolution {base_resolution_m} m"
            ))
        })?;
        if lod > super::types::TERRAIN_MAX_LOD {
            return Err(HeightFieldError::Invalid(format!(
                "lod {lod} exceeds {}",
                super::types::TERRAIN_MAX_LOD
            )));
        }
        if cells % (1usize << lod) != 0 {
            return Err(HeightFieldError::Invalid(format!(
                "lod {lod} does not divide {cells} base cells exactly"
            )));
        }
        let lod_cells = cells >> lod as usize;
        if lod_cells < 1 {
            return Err(HeightFieldError::Invalid(format!(
                "lod {lod} has no cells for {cells} base cells"
            )));
        }
        let samples = lod_cells + 1;
        let step = base_resolution_m * (1u32 << lod) as f32;
        self.generate_chunk_grid(chunk, chunk_size_m, samples, step, halo)
    }

    fn generate_chunk_grid(
        &self,
        chunk: ChunkCoord,
        chunk_size_m: f32,
        samples: usize,
        step_m: f32,
        halo: usize,
    ) -> Result<HeightField, HeightFieldError> {
        if !chunk_size_m.is_finite() || chunk_size_m <= 0.0 {
            return Err(HeightFieldError::Invalid(
                "chunk_size_m must be finite and positive".to_string(),
            ));
        }
        if halo > 8 {
            return Err(HeightFieldError::Invalid(
                "halo must be within 0..=8".to_string(),
            ));
        }
        let grid = samples + halo * 2;
        let interior_span = (samples - 1) as f32 * step_m;
        if (interior_span - chunk_size_m).abs() > 1e-3 * chunk_size_m.max(1.0) {
            return Err(HeightFieldError::Invalid(format!(
                "sample span {interior_span} m does not cover chunk {chunk_size_m} m"
            )));
        }
        let origin_x = chunk.x as f32 * chunk_size_m - halo as f32 * step_m;
        let origin_z = chunk.z as f32 * chunk_size_m - halo as f32 * step_m;
        self.generate_grid(origin_x, origin_z, grid, step_m)
    }

    fn fbm(&self, x: f64, z: f64) -> f64 {
        let mut frequency = self.params.frequency as f64;
        let mut amplitude = 1.0f64;
        let mut sum = 0.0f64;
        let mut norm = 0.0f64;
        for octave in 0..self.params.octaves {
            let seed = mix_seed(self.seed, octave as u64 + 1);
            sum += value_noise(x * frequency, z * frequency, seed) * amplitude;
            norm += amplitude;
            amplitude *= self.params.gain as f64;
            frequency *= self.params.lacunarity as f64;
        }
        if norm > 0.0 {
            sum / norm
        } else {
            0.0
        }
    }

    fn ridged_fbm(&self, x: f64, z: f64) -> f64 {
        let mut frequency = self.params.frequency as f64;
        let mut amplitude = 1.0f64;
        let mut sum = 0.0f64;
        let mut norm = 0.0f64;
        for octave in 0..self.params.octaves {
            let seed = mix_seed(self.seed, 0x52_1D_6E as u64 + octave as u64);
            let sample = value_noise(x * frequency, z * frequency, seed);
            let ridge = 1.0 - sample.abs();
            sum += (ridge * ridge) * amplitude;
            norm += amplitude;
            amplitude *= self.params.gain as f64;
            frequency *= self.params.lacunarity as f64;
        }
        let value = if norm > 0.0 { sum / norm } else { 0.5 };
        value * 2.0 - 1.0
    }
}

/// Integer hash for one lattice point. Deterministic across platforms.
pub fn hash_lattice(seed: u64, x: i64, z: i64) -> u64 {
    let mut value = seed
        ^ (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (z as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    value ^= value >> 30;
    value = value.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value ^= value >> 27;
    value = value.wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^= value >> 31;
    value
}

/// Smooth value noise in `[-1, 1]`.
pub fn value_noise(x: f64, z: f64, seed: u64) -> f64 {
    if !x.is_finite() || !z.is_finite() {
        return 0.0;
    }
    let x0 = x.floor();
    let z0 = z.floor();
    let fx = x - x0;
    let fz = z - z0;
    let ix = x0 as i64;
    let iz = z0 as i64;
    let v00 = lattice_value(seed, ix, iz);
    let v10 = lattice_value(seed, ix + 1, iz);
    let v01 = lattice_value(seed, ix, iz + 1);
    let v11 = lattice_value(seed, ix + 1, iz + 1);
    let u = quintic(fx);
    let v = quintic(fz);
    let top = v00 + (v10 - v00) * u;
    let bottom = v01 + (v11 - v01) * u;
    top + (bottom - top) * v
}

fn lattice_value(seed: u64, x: i64, z: i64) -> f64 {
    let hash = hash_lattice(seed, x, z);
    let unit = (hash >> 11) as f64 * (1.0 / (1u64 << 53) as f64);
    unit * 2.0 - 1.0
}

fn quintic(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}
