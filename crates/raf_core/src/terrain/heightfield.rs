//! Quantized terrain height fields, fixed-diagonal sampling, and normals.
//!
//! Heights are stored as `u16` samples over the symmetric range
//! `[base_height_m - height_scale_m, base_height_m + height_scale_m]`. The
//! quantization is shared by generated pages and runtime queries so a page
//! decoded from disk produces exactly the same surface as the generator.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::types::{mix_seed, TERRAIN_MAX_LOD, TERRAIN_MAX_SAMPLES_PER_CHUNK};

/// Default chunk edge, in meters.
pub const TERRAIN_CHUNK_SIZE_M: f32 = 64.0;
/// Default sample spacing, in meters.
pub const TERRAIN_CHUNK_STEP_M: f32 = 1.0;
/// Default number of samples along one chunk edge (64 cells plus one).
pub const TERRAIN_CHUNK_SAMPLES: usize = 65;
/// One extra sample around a page for seamless normals and skirts.
pub const TERRAIN_PAGE_HALO: usize = 1;
/// Upper bound for one page edge, including the maximum halo.
pub const TERRAIN_MAX_PAGE_GRID: usize = TERRAIN_MAX_SAMPLES_PER_CHUNK + 8 * 2;

/// Integer chunk coordinates on the terrain XZ plane.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct ChunkCoord {
    pub x: i32,
    pub z: i32,
}

impl ChunkCoord {
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    /// Chunk containing a world position with an optional terrain origin.
    pub fn from_world(world_x: f32, world_z: f32, chunk_size_m: f32, origin: [f32; 2]) -> Self {
        let size = chunk_size_m.max(f32::EPSILON);
        Self {
            x: ((world_x - origin[0]) / size).floor() as i32,
            z: ((world_z - origin[1]) / size).floor() as i32,
        }
    }

    pub fn world_origin(self, chunk_size_m: f32, origin: [f32; 2]) -> [f32; 2] {
        [
            origin[0] + self.x as f32 * chunk_size_m,
            origin[1] + self.z as f32 * chunk_size_m,
        ]
    }
}

/// Axis-aligned world bounds for a height field or page.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TerrainBounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl TerrainBounds {
    pub fn center(&self) -> [f32; 3] {
        [
            (self.min[0] + self.max[0]) * 0.5,
            (self.min[1] + self.max[1]) * 0.5,
            (self.min[2] + self.max[2]) * 0.5,
        ]
    }
}

/// Surface sample produced by the fixed-diagonal triangle split.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainSurfaceSample {
    pub height_m: f32,
    pub normal: [f32; 3],
    pub slope_degrees: f32,
}

/// Errors produced when constructing a height field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeightFieldError {
    Invalid(String),
}

impl fmt::Display for HeightFieldError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => write!(formatter, "Invalid height field: {message}"),
        }
    }
}

impl std::error::Error for HeightFieldError {}

/// A quantized grid of heights over an XZ rectangle.
#[derive(Debug, Clone, PartialEq)]
pub struct HeightField {
    resolution: usize,
    step_m: f32,
    origin_x: f32,
    origin_z: f32,
    base_height_m: f32,
    height_scale_m: f32,
    heights: Vec<u16>,
}

impl HeightField {
    /// Build a height field from already-quantized samples.
    pub fn new(
        origin_x: f32,
        origin_z: f32,
        resolution: usize,
        step_m: f32,
        base_height_m: f32,
        height_scale_m: f32,
        heights: Vec<u16>,
    ) -> Result<Self, HeightFieldError> {
        if resolution < 2 || resolution > TERRAIN_MAX_PAGE_GRID {
            return Err(HeightFieldError::Invalid(format!(
                "resolution must be within 2..={TERRAIN_MAX_PAGE_GRID}"
            )));
        }
        if !step_m.is_finite() || step_m <= 0.0 {
            return Err(HeightFieldError::Invalid(
                "step_m must be finite and positive".to_string(),
            ));
        }
        if !origin_x.is_finite() || !origin_z.is_finite() {
            return Err(HeightFieldError::Invalid(
                "origin coordinates must be finite".to_string(),
            ));
        }
        if !base_height_m.is_finite() || !height_scale_m.is_finite() || height_scale_m <= 0.0 {
            return Err(HeightFieldError::Invalid(
                "base_height_m and height_scale_m must be finite, with scale positive".to_string(),
            ));
        }
        if heights.len() != resolution * resolution {
            return Err(HeightFieldError::Invalid(format!(
                "expected {} samples, got {}",
                resolution * resolution,
                heights.len()
            )));
        }
        Ok(Self {
            resolution,
            step_m,
            origin_x,
            origin_z,
            base_height_m,
            height_scale_m,
            heights,
        })
    }

    pub fn resolution(&self) -> usize {
        self.resolution
    }

    pub fn step_m(&self) -> f32 {
        self.step_m
    }

    pub fn origin(&self) -> [f32; 2] {
        [self.origin_x, self.origin_z]
    }

    pub fn base_height_m(&self) -> f32 {
        self.base_height_m
    }

    pub fn height_scale_m(&self) -> f32 {
        self.height_scale_m
    }

    pub fn raw_heights(&self) -> &[u16] {
        &self.heights
    }

    pub fn into_heights(self) -> Vec<u16> {
        self.heights
    }

    fn index(&self, ix: usize, iz: usize) -> Option<usize> {
        if ix >= self.resolution || iz >= self.resolution {
            None
        } else {
            Some(iz * self.resolution + ix)
        }
    }

    pub fn raw_height(&self, ix: usize, iz: usize) -> Option<u16> {
        self.index(ix, iz).map(|index| self.heights[index])
    }

    /// Exact grid sample height, or `None` outside the grid.
    pub fn height_m(&self, ix: usize, iz: usize) -> Option<f32> {
        self.raw_height(ix, iz)
            .map(|raw| dequantize_height_m(raw, self.base_height_m, self.height_scale_m))
    }

    pub fn world_x(&self, ix: usize) -> f32 {
        self.origin_x + ix as f32 * self.step_m
    }

    pub fn world_z(&self, iz: usize) -> f32 {
        self.origin_z + iz as f32 * self.step_m
    }

    /// Sample the surface at a world XZ position using the fixed diagonal.
    ///
    /// Each cell is split from its minimum corner `p00` to its opposite
    /// corner `p11`; the two triangles are `(p00, p10, p11)` and
    /// `(p00, p11, p01)`. The same split is used for rendering and collision.
    pub fn sample_surface(&self, world_x: f32, world_z: f32) -> TerrainSurfaceSample {
        let max = (self.resolution - 1) as f32;
        let gx = if self.step_m > 0.0 {
            ((world_x - self.origin_x) / self.step_m).clamp(0.0, max)
        } else {
            0.0
        };
        let gz = if self.step_m > 0.0 {
            ((world_z - self.origin_z) / self.step_m).clamp(0.0, max)
        } else {
            0.0
        };
        let ix = (gx.floor() as usize).min(self.resolution - 2);
        let iz = (gz.floor() as usize).min(self.resolution - 2);
        let fx = gx - ix as f32;
        let fz = gz - iz as f32;

        let p00 = self.raw_height(ix, iz).unwrap_or(0);
        let p10 = self.raw_height(ix + 1, iz).unwrap_or(p00);
        let p01 = self.raw_height(ix, iz + 1).unwrap_or(p00);
        let p11 = self.raw_height(ix + 1, iz + 1).unwrap_or(p00);

        let h00 = dequantize_height_m(p00, self.base_height_m, self.height_scale_m);
        let h10 = dequantize_height_m(p10, self.base_height_m, self.height_scale_m);
        let h01 = dequantize_height_m(p01, self.base_height_m, self.height_scale_m);
        let h11 = dequantize_height_m(p11, self.base_height_m, self.height_scale_m);

        // The fixed diagonal runs from p00 to p11. The lower-right triangle
        // (p00, p10, p11) covers `fx >= fz`; the upper-left triangle
        // (p00, p11, p01) covers `fz >= fx`. Using `fx + fz <= 1` here would
        // sample the wrong triangle near cell corners.
        let (height_m, normal) = if fx >= fz {
            // Triangle (p00, p10, p11): h = h00 + fx*(h10-h00) + fz*(h11-h10).
            let height = h00 + fx * (h10 - h00) + fz * (h11 - h10);
            let d10 = h10 - h00;
            let d11 = h11 - h00;
            let normal = normalize3([
                -d10 * self.step_m,
                self.step_m * self.step_m,
                self.step_m * (d10 - d11),
            ]);
            (height, normal)
        } else {
            // Triangle (p00, p11, p01):
            // h = h00*(1-fz) + h11*fx + h01*(fz-fx).
            let height = h00 * (1.0 - fz) + h11 * fx + h01 * (fz - fx);
            let d11 = h11 - h00;
            let d01 = h01 - h00;
            let normal = normalize3([
                self.step_m * (d01 - d11),
                self.step_m * self.step_m,
                -self.step_m * d01,
            ]);
            (height, normal)
        };

        TerrainSurfaceSample {
            height_m,
            normal,
            slope_degrees: slope_degrees_from_normal(normal),
        }
    }

    /// Convenience wrapper around [`Self::sample_surface`] for physics.
    pub fn height_world(&self, world_x: f32, world_z: f32) -> f32 {
        self.sample_surface(world_x, world_z).height_m
    }

    /// Gradient normal at one grid sample. Border samples use one-sided
    /// differences; interior samples use central differences so neighboring
    /// chunks produce identical edge normals when they share edge heights.
    pub fn normal_at(&self, ix: usize, iz: usize) -> Option<[f32; 3]> {
        if ix >= self.resolution || iz >= self.resolution {
            return None;
        }
        let x0 = ix.saturating_sub(1);
        let x1 = (ix + 1).min(self.resolution - 1);
        let z0 = iz.saturating_sub(1);
        let z1 = (iz + 1).min(self.resolution - 1);
        let span_x = (x1 - x0) as f32 * self.step_m;
        let span_z = (z1 - z0) as f32 * self.step_m;
        let h_left = self.height_m(x0, iz).unwrap_or(0.0);
        let h_right = self.height_m(x1, iz).unwrap_or(h_left);
        let h_back = self.height_m(ix, z0).unwrap_or(0.0);
        let h_front = self.height_m(ix, z1).unwrap_or(h_back);
        let dx = if span_x > 0.0 {
            (h_right - h_left) / span_x
        } else {
            0.0
        };
        let dz = if span_z > 0.0 {
            (h_front - h_back) / span_z
        } else {
            0.0
        };
        Some(normalize3([-dx, 1.0, -dz]))
    }

    pub fn slope_degrees_at(&self, ix: usize, iz: usize) -> Option<f32> {
        self.normal_at(ix, iz).map(slope_degrees_from_normal)
    }

    /// Normals for every sample, in row-major `z * resolution + x` order.
    pub fn build_normals(&self) -> Vec<[f32; 3]> {
        let mut normals = Vec::with_capacity(self.heights.len());
        for iz in 0..self.resolution {
            for ix in 0..self.resolution {
                normals.push(self.normal_at(ix, iz).unwrap_or([0.0, 1.0, 0.0]));
            }
        }
        normals
    }

    pub fn build_slopes_degrees(&self) -> Vec<f32> {
        self.build_normals()
            .into_iter()
            .map(slope_degrees_from_normal)
            .collect()
    }

    pub fn bounds(&self) -> TerrainBounds {
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for raw in &self.heights {
            let height = dequantize_height_m(*raw, self.base_height_m, self.height_scale_m);
            min_y = min_y.min(height);
            max_y = max_y.max(height);
        }
        if !min_y.is_finite() || !max_y.is_finite() {
            min_y = self.base_height_m;
            max_y = self.base_height_m;
        }
        let span = (self.resolution - 1) as f32 * self.step_m;
        TerrainBounds {
            min: [self.origin_x, min_y, self.origin_z],
            max: [self.origin_x + span, max_y, self.origin_z + span],
        }
    }

    /// Triangle indices for a full grid using the fixed diagonal split with
    /// counter-clockwise winding when viewed from +Y.
    pub fn triangle_indices(&self) -> Vec<u32> {
        triangle_indices_for_resolution(self.resolution)
    }
}

/// Build triangle indices for a square grid of `resolution` samples.
pub fn triangle_indices_for_resolution(resolution: usize) -> Vec<u32> {
    if resolution < 2 || resolution > TERRAIN_MAX_PAGE_GRID {
        return Vec::new();
    }
    let cells = resolution - 1;
    let mut indices = Vec::with_capacity(cells * cells * 6);
    for z in 0..cells {
        for x in 0..cells {
            let p00 = (z * resolution + x) as u32;
            let p10 = p00 + 1;
            let p01 = p00 + resolution as u32;
            let p11 = p01 + 1;
            // (p00, p11, p10) and (p00, p01, p11) are CCW from +Y.
            indices.extend_from_slice(&[p00, p11, p10, p00, p01, p11]);
        }
    }
    indices
}

/// Quantize a height in meters into the `base ± scale` range.
pub fn quantize_height_m(height_m: f32, base_height_m: f32, height_scale_m: f32) -> u16 {
    let low = base_height_m - height_scale_m;
    let span = height_scale_m * 2.0;
    let normalized = if span > 0.0 && height_m.is_finite() {
        ((height_m - low) / span).clamp(0.0, 1.0)
    } else {
        0.5
    };
    (normalized * u16::MAX as f32).round() as u16
}

/// Decode a quantized height back to meters.
pub fn dequantize_height_m(raw: u16, base_height_m: f32, height_scale_m: f32) -> f32 {
    let normalized = raw as f32 / u16::MAX as f32;
    (base_height_m - height_scale_m) + normalized * (height_scale_m * 2.0)
}

/// Number of cells from a chunk size and sample spacing.
pub fn chunk_cells(chunk_size_m: f32, step_m: f32) -> Option<usize> {
    if !chunk_size_m.is_finite() || !step_m.is_finite() || step_m <= 0.0 {
        return None;
    }
    let cells = (chunk_size_m / step_m).round();
    if cells < 1.0 {
        return None;
    }
    let reconstructed = cells * step_m;
    if (reconstructed - chunk_size_m).abs() > 1e-3 * chunk_size_m.max(1.0) {
        return None;
    }
    let cells = cells as usize;
    if cells + 1 > TERRAIN_MAX_SAMPLES_PER_CHUNK {
        return None;
    }
    Some(cells)
}

/// Largest LOD that still keeps the chunk footprint exact. The cell count must
/// be divisible by `2^lod` so coarse pages do not leave a strip uncovered.
pub fn max_lod_for_cells(cells: usize) -> u8 {
    if cells == 0 {
        return 0;
    }
    cells.trailing_zeros().min(u32::from(TERRAIN_MAX_LOD)) as u8
}

/// Page grid resolution for a chunk at a LOD level.
pub fn lod_samples(cells: usize, lod: u8) -> Option<usize> {
    if lod > max_lod_for_cells(cells) {
        return None;
    }
    let shift = lod as usize;
    if cells >> shift < 1 {
        return None;
    }
    Some((cells >> shift) + 1)
}

/// Deterministic height-field fingerprint, used by tests and cache checks.
pub fn heightfield_hash(field: &HeightField) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for value in field.raw_heights() {
        hash ^= u64::from(*value);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Stable chunk point hash used by cache keys.
pub fn chunk_point_hash(seed: u64, chunk: ChunkCoord, lod: u8) -> u64 {
    mix_seed(
        mix_seed(
            seed,
            ((chunk.x as i64 as u64) << 32) | (chunk.z as i64 as u32 as u64),
        ),
        lod as u64,
    )
}

pub(crate) fn normalize3(value: [f32; 3]) -> [f32; 3] {
    let length_squared = value[0] * value[0] + value[1] * value[1] + value[2] * value[2];
    if length_squared <= f32::EPSILON || !length_squared.is_finite() {
        return [0.0, 1.0, 0.0];
    }
    let inverse = length_squared.sqrt().recip();
    [value[0] * inverse, value[1] * inverse, value[2] * inverse]
}

pub(crate) fn slope_degrees_from_normal(normal: [f32; 3]) -> f32 {
    let y = normal[1].clamp(-1.0, 1.0);
    y.acos().to_degrees()
}
