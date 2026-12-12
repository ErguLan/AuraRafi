//! Binary terrain chunk pages: `RTH1` height pages and `RTW1` layer weights.
//!
//! Both formats use a fixed little-endian header, exact payload sizing, and a
//! 32-bit FNV-1a content checksum. Pages include a one-sample halo by default
//! so normals and material weights match across chunk boundaries.

use std::fmt;

use raf_core::terrain::{
    chunk_cells, decode_layer_weights, dequantize_height_m, evaluate_layer_weights,
    max_lod_for_cells, quantize_height_m, quantize_layer_weights,
    triangle_indices_for_resolution, ChunkCoord, HeightField, TerrainAutoRule, TerrainBounds,
    TerrainGenerator, TerrainLayerDef, TERRAIN_MAX_LAYERS,
};

use super::manifest::{TerrainManifest, TerrainManifestError};
use super::stream::{TerrainPageKey, TerrainPageLoader};

pub use raf_core::terrain::{
    TERRAIN_CHUNK_SAMPLES, TERRAIN_CHUNK_SIZE_M, TERRAIN_CHUNK_STEP_M, TERRAIN_MAX_LOD,
    TERRAIN_MAX_PAGE_GRID, TERRAIN_MAX_SAMPLES_PER_CHUNK, TERRAIN_PAGE_HALO,
};

/// Height page magic.
pub const TERRAIN_HEIGHT_PAGE_MAGIC: [u8; 4] = *b"RTH1";
/// Layer weight page magic.
pub const TERRAIN_LAYER_PAGE_MAGIC: [u8; 4] = *b"RTW1";
/// Current page format version shared by both page kinds.
pub const TERRAIN_PAGE_FORMAT_VERSION: u16 = 1;
/// Fixed height-page header size.
pub const TERRAIN_HEIGHT_PAGE_HEADER_BYTES: usize = 80;
/// Fixed layer-page header size.
pub const TERRAIN_LAYER_PAGE_HEADER_BYTES: usize = 72;
/// Maximum halo accepted by decoders.
pub const TERRAIN_MAX_PAGE_HALO: usize = 8;
/// Maximum decoded payload accepted from disk.
pub const TERRAIN_MAX_PAGE_BYTES: usize = 64 * 1024 * 1024;

/// Page validation or decode error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerrainPageError {
    Invalid(String),
    UnsupportedVersion(u16),
    ChecksumMismatch { expected: u32, actual: u32 },
}

impl fmt::Display for TerrainPageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => write!(formatter, "Invalid terrain page: {message}"),
            Self::UnsupportedVersion(version) => {
                write!(formatter, "Unsupported terrain page version {version}.")
            }
            Self::ChecksumMismatch { expected, actual } => write!(
                formatter,
                "Terrain page checksum mismatch: header {expected:#010x}, data {actual:#010x}."
            ),
        }
    }
}

impl std::error::Error for TerrainPageError {}

/// Height page for one chunk and LOD level.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainHeightPage {
    pub chunk: ChunkCoord,
    pub lod: u8,
    pub halo: u8,
    /// Interior samples per edge, excluding halo.
    pub samples: u16,
    pub step_m: f32,
    pub base_height_m: f32,
    pub height_scale_m: f32,
    pub origin_x: f32,
    pub origin_z: f32,
    pub bounds: TerrainBounds,
    /// Row-major quantized heights over the full grid, including halo.
    pub heights: Vec<u16>,
}

impl TerrainHeightPage {
    pub fn from_field(
        chunk: ChunkCoord,
        lod: u8,
        halo: usize,
        field: &HeightField,
    ) -> Result<Self, TerrainPageError> {
        if halo > TERRAIN_MAX_PAGE_HALO {
            return Err(TerrainPageError::Invalid(format!(
                "halo {halo} exceeds {TERRAIN_MAX_PAGE_HALO}"
            )));
        }
        if lod > TERRAIN_MAX_LOD {
            return Err(TerrainPageError::Invalid(format!(
                "lod {lod} exceeds {TERRAIN_MAX_LOD}"
            )));
        }
        let grid = field.resolution();
        if grid < 2 + halo * 2 {
            return Err(TerrainPageError::Invalid(format!(
                "grid {grid} cannot hold halo {halo}"
            )));
        }
        let samples = grid - halo * 2;
        if samples > TERRAIN_MAX_SAMPLES_PER_CHUNK {
            return Err(TerrainPageError::Invalid(format!(
                "samples {samples} exceed {TERRAIN_MAX_SAMPLES_PER_CHUNK}"
            )));
        }
        Ok(Self {
            chunk,
            lod,
            halo: halo as u8,
            samples: samples as u16,
            step_m: field.step_m(),
            base_height_m: field.base_height_m(),
            height_scale_m: field.height_scale_m(),
            origin_x: field.origin()[0],
            origin_z: field.origin()[1],
            bounds: field.bounds(),
            heights: field.raw_heights().to_vec(),
        })
    }

    pub fn grid(&self) -> usize {
        self.samples as usize + self.halo as usize * 2
    }

    pub fn height_m_at(&self, grid_x: usize, grid_z: usize) -> Option<f32> {
        let grid = self.grid();
        if grid_x >= grid || grid_z >= grid {
            return None;
        }
        self.heights
            .get(grid_z * grid + grid_x)
            .map(|raw| dequantize_height_m(*raw, self.base_height_m, self.height_scale_m))
    }

    /// Height of an interior sample, ignoring halo coordinates.
    pub fn interior_height_m(&self, sample_x: usize, sample_z: usize) -> Option<f32> {
        if sample_x >= self.samples as usize || sample_z >= self.samples as usize {
            return None;
        }
        self.height_m_at(sample_x + self.halo as usize, sample_z + self.halo as usize)
    }

    /// CCW triangle indices for a mesh built over the interior samples only.
    /// The halo is used for normals, not for additional visible vertices.
    pub fn interior_triangle_indices(&self) -> Vec<u32> {
        triangle_indices_for_resolution(self.samples as usize)
    }

    pub fn to_height_field(&self) -> Result<HeightField, TerrainPageError> {
        let grid = self.grid();
        HeightField::new(
            self.origin_x,
            self.origin_z,
            grid,
            self.step_m,
            self.base_height_m,
            self.height_scale_m,
            self.heights.clone(),
        )
        .map_err(|error| TerrainPageError::Invalid(error.to_string()))
    }

    /// Encode the page into its canonical `RTH1` byte representation.
    pub fn to_bytes(&self) -> Result<Vec<u8>, TerrainPageError> {
        self.validate()?;
        let payload: Vec<u8> = self
            .heights
            .iter()
            .flat_map(|height| height.to_le_bytes())
            .collect();
        let checksum = checksum32(&payload);
        let mut bytes = Vec::with_capacity(TERRAIN_HEIGHT_PAGE_HEADER_BYTES + payload.len());
        bytes.extend_from_slice(&TERRAIN_HEIGHT_PAGE_MAGIC);
        push_u16(&mut bytes, TERRAIN_PAGE_FORMAT_VERSION);
        push_u16(&mut bytes, 0); // flags
        push_i32(&mut bytes, self.chunk.x);
        push_i32(&mut bytes, self.chunk.z);
        push_u16(&mut bytes, u16::from(self.lod));
        bytes.push(self.halo);
        bytes.push(0);
        push_u16(&mut bytes, self.samples);
        push_u16(&mut bytes, self.grid() as u16);
        push_f32(&mut bytes, self.step_m);
        push_f32(&mut bytes, self.base_height_m);
        push_f32(&mut bytes, self.height_scale_m);
        push_f32(&mut bytes, self.origin_x);
        push_f32(&mut bytes, self.origin_z);
        push_f32(&mut bytes, self.bounds.min[0]);
        push_f32(&mut bytes, self.bounds.min[1]);
        push_f32(&mut bytes, self.bounds.min[2]);
        push_f32(&mut bytes, self.bounds.max[0]);
        push_f32(&mut bytes, self.bounds.max[1]);
        push_f32(&mut bytes, self.bounds.max[2]);
        push_u32(&mut bytes, payload.len() as u32);
        push_u32(&mut bytes, checksum);
        push_u32(&mut bytes, 0);
        bytes.extend_from_slice(&payload);
        Ok(bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, TerrainPageError> {
        if bytes.len() < TERRAIN_HEIGHT_PAGE_HEADER_BYTES {
            return Err(TerrainPageError::Invalid(format!(
                "height page is {} bytes; header needs {TERRAIN_HEIGHT_PAGE_HEADER_BYTES}.",
                bytes.len()
            )));
        }
        let mut reader = Reader::new(bytes);
        if reader.take(4)? != TERRAIN_HEIGHT_PAGE_MAGIC.as_slice() {
            return Err(TerrainPageError::Invalid(
                "expected RTH1 height page magic.".to_string(),
            ));
        }
        let version = reader.u16()?;
        if version != TERRAIN_PAGE_FORMAT_VERSION {
            return Err(TerrainPageError::UnsupportedVersion(version));
        }
        let _flags = reader.u16()?;
        let chunk_x = reader.i32()?;
        let chunk_z = reader.i32()?;
        let lod = reader.u16()?;
        let halo = reader.u8()?;
        let _reserved = reader.u8()?;
        let samples = reader.u16()?;
        let grid = reader.u16()?;
        let step_m = reader.f32()?;
        let base_height_m = reader.f32()?;
        let height_scale_m = reader.f32()?;
        let origin_x = reader.f32()?;
        let origin_z = reader.f32()?;
        let min = [reader.f32()?, reader.f32()?, reader.f32()?];
        let max = [reader.f32()?, reader.f32()?, reader.f32()?];
        let payload_bytes = reader.u32()? as usize;
        let checksum = reader.u32()?;
        let _tail = reader.u32()?;

        let halo = halo as usize;
        let samples = samples as usize;
        let grid = grid as usize;
        validate_page_shape(
            samples,
            halo,
            grid,
            step_m,
            base_height_m,
            height_scale_m,
            origin_x,
            origin_z,
            min,
            max,
        )?;
        if lod > TERRAIN_MAX_LOD as u16 {
            return Err(TerrainPageError::Invalid(format!(
                "lod {lod} exceeds {TERRAIN_MAX_LOD}"
            )));
        }
        let expected_bytes = grid
            .checked_mul(grid)
            .and_then(|samples| samples.checked_mul(2))
            .ok_or_else(|| TerrainPageError::Invalid("grid size overflow".to_string()))?;
        if payload_bytes != expected_bytes {
            return Err(TerrainPageError::Invalid(format!(
                "payload_bytes {payload_bytes} does not match grid {grid} (expected {expected_bytes})."
            )));
        }
        if payload_bytes > TERRAIN_MAX_PAGE_BYTES {
            return Err(TerrainPageError::Invalid(format!(
                "payload exceeds {TERRAIN_MAX_PAGE_BYTES} bytes."
            )));
        }
        if bytes.len() != TERRAIN_HEIGHT_PAGE_HEADER_BYTES + payload_bytes {
            return Err(TerrainPageError::Invalid(format!(
                "file length {} does not match header payload {}.",
                bytes.len(),
                payload_bytes
            )));
        }
        let payload = &bytes[TERRAIN_HEIGHT_PAGE_HEADER_BYTES..];
        let actual = checksum32(payload);
        if actual != checksum {
            return Err(TerrainPageError::ChecksumMismatch {
                expected: checksum,
                actual,
            });
        }
        let mut heights = Vec::with_capacity(grid * grid);
        for chunk in payload.chunks_exact(2) {
            heights.push(u16::from_le_bytes([chunk[0], chunk[1]]));
        }
        Ok(Self {
            chunk: ChunkCoord::new(chunk_x, chunk_z),
            lod: lod as u8,
            halo: halo as u8,
            samples: samples as u16,
            step_m,
            base_height_m,
            height_scale_m,
            origin_x,
            origin_z,
            bounds: TerrainBounds { min, max },
            heights,
        })
    }

    fn validate(&self) -> Result<(), TerrainPageError> {
        let grid = self.grid();
        if self.samples < 2
            || self.samples as usize > TERRAIN_MAX_SAMPLES_PER_CHUNK
            || self.halo as usize > TERRAIN_MAX_PAGE_HALO
            || grid > TERRAIN_MAX_PAGE_GRID
        {
            return Err(TerrainPageError::Invalid(format!(
                "samples {}, halo {}, grid {} are outside the supported range.",
                self.samples, self.halo, grid
            )));
        }
        if self.lod > TERRAIN_MAX_LOD {
            return Err(TerrainPageError::Invalid(format!(
                "lod {} exceeds {TERRAIN_MAX_LOD}.",
                self.lod
            )));
        }
        if self.heights.len() != grid * grid {
            return Err(TerrainPageError::Invalid(format!(
                "expected {} heights, got {}.",
                grid * grid,
                self.heights.len()
            )));
        }
        if !self.step_m.is_finite() || self.step_m <= 0.0 {
            return Err(TerrainPageError::Invalid(
                "step_m must be finite and positive.".to_string(),
            ));
        }
        if !self.base_height_m.is_finite()
            || !self.height_scale_m.is_finite()
            || self.height_scale_m <= 0.0
        {
            return Err(TerrainPageError::Invalid(
                "base/scale heights must be finite, with scale positive.".to_string(),
            ));
        }
        if !self.origin_x.is_finite() || !self.origin_z.is_finite() {
            return Err(TerrainPageError::Invalid(
                "origin must be finite.".to_string(),
            ));
        }
        if !self.bounds.min.iter().all(|value| value.is_finite())
            || !self.bounds.max.iter().all(|value| value.is_finite())
            || (0..3).any(|axis| self.bounds.min[axis] > self.bounds.max[axis])
        {
            return Err(TerrainPageError::Invalid(
                "bounds must be finite and ordered.".to_string(),
            ));
        }
        Ok(())
    }
}

/// Builds a flat height page at `base_height_m`.
///
/// This is the authoring base for missing pages in an authored region. It
/// uses the same chunk/LOD sampling and halo as a generated page, so brush
/// strokes, collision and the renderer agree on the grid without introducing
/// procedural terrain the author never asked for.
pub fn build_flat_height_page(
    chunk: ChunkCoord,
    lod: u8,
    chunk_size_m: f32,
    resolution_m: f32,
    base_height_m: f32,
    height_scale_m: f32,
    halo: usize,
) -> Result<TerrainHeightPage, TerrainPageError> {
    if halo > TERRAIN_MAX_PAGE_HALO {
        return Err(TerrainPageError::Invalid(format!(
            "halo {halo} exceeds {TERRAIN_MAX_PAGE_HALO}"
        )));
    }
    if lod > TERRAIN_MAX_LOD {
        return Err(TerrainPageError::Invalid(format!(
            "lod {lod} exceeds {TERRAIN_MAX_LOD}"
        )));
    }
    let cells = chunk_cells(chunk_size_m, resolution_m).ok_or_else(|| {
        TerrainPageError::Invalid(
            "chunk size and resolution do not produce whole cells".to_string(),
        )
    })?;
    if cells == 0 || cells % (1usize << lod) != 0 {
        return Err(TerrainPageError::Invalid(format!(
            "lod {lod} does not divide the {cells}-cell chunk"
        )));
    }
    let samples = (cells >> lod) + 1;
    if samples > TERRAIN_MAX_SAMPLES_PER_CHUNK {
        return Err(TerrainPageError::Invalid(format!(
            "{samples} samples exceed {TERRAIN_MAX_SAMPLES_PER_CHUNK}"
        )));
    }
    let step = resolution_m * (1u32 << lod) as f32;
    let grid = samples + halo * 2;
    if grid > TERRAIN_MAX_PAGE_GRID {
        return Err(TerrainPageError::Invalid(format!(
            "{grid}×{grid} grid exceeds {TERRAIN_MAX_PAGE_GRID}"
        )));
    }
    if !base_height_m.is_finite()
        || !height_scale_m.is_finite()
        || height_scale_m <= 0.0
    {
        return Err(TerrainPageError::Invalid(
            "base/scale heights must be finite, with scale positive".to_string(),
        ));
    }
    let origin_x = chunk.x as f32 * chunk_size_m - halo as f32 * step;
    let origin_z = chunk.z as f32 * chunk_size_m - halo as f32 * step;
    let quantized = quantize_height_m(base_height_m, base_height_m, height_scale_m);
    let heights = vec![quantized; grid * grid];
    let field = HeightField::new(
        origin_x,
        origin_z,
        grid,
        step,
        base_height_m,
        height_scale_m,
        heights,
    )
    .map_err(|error| TerrainPageError::Invalid(error.to_string()))?;
    TerrainHeightPage::from_field(chunk, lod, halo, &field)
}

/// Layer-weight page for one chunk and LOD level.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainLayerPage {
    pub chunk: ChunkCoord,
    pub lod: u8,
    pub halo: u8,
    pub samples: u16,
    pub step_m: f32,
    pub origin_x: f32,
    pub origin_z: f32,
    pub bounds: TerrainBounds,
    pub layer_count: u16,
    /// Row-major quantized weights, `layer_count` bytes per sample.
    pub weights: Vec<u8>,
}

impl TerrainLayerPage {
    pub fn from_height_page(
        page: &TerrainHeightPage,
        layers: &[TerrainLayerDef],
        rules: &[TerrainAutoRule],
    ) -> Result<Self, TerrainPageError> {
        if layers.is_empty() {
            return Err(TerrainPageError::Invalid(
                "layer pages require at least one material layer.".to_string(),
            ));
        }
        if layers.len() > TERRAIN_MAX_LAYERS {
            return Err(TerrainPageError::Invalid(format!(
                "layer count {} exceeds {}.",
                layers.len(),
                TERRAIN_MAX_LAYERS
            )));
        }
        let field = page.to_height_field()?;
        let grid = field.resolution();
        let mut weights = Vec::with_capacity(grid * grid * layers.len());
        for iz in 0..grid {
            for ix in 0..grid {
                let height = field.height_m(ix, iz).unwrap_or(page.base_height_m);
                let slope = field
                    .normal_at(ix, iz)
                    .map(|normal| normal[1].clamp(-1.0, 1.0).acos().to_degrees())
                    .unwrap_or(0.0);
                let sample = evaluate_layer_weights(layers.len(), rules, height, slope);
                weights.extend_from_slice(&quantize_layer_weights(&sample));
            }
        }
        Ok(Self {
            chunk: page.chunk,
            lod: page.lod,
            halo: page.halo,
            samples: page.samples,
            step_m: page.step_m,
            origin_x: page.origin_x,
            origin_z: page.origin_z,
            bounds: page.bounds,
            layer_count: layers.len() as u16,
            weights,
        })
    }

    pub fn grid(&self) -> usize {
        self.samples as usize + self.halo as usize * 2
    }

    pub fn raw_weights_at(&self, grid_x: usize, grid_z: usize) -> Option<&[u8]> {
        let grid = self.grid();
        let layers = self.layer_count as usize;
        if grid_x >= grid || grid_z >= grid || layers == 0 {
            return None;
        }
        let start = (grid_z * grid + grid_x) * layers;
        self.weights.get(start..start + layers)
    }

    pub fn weights_at(&self, grid_x: usize, grid_z: usize) -> Option<Vec<f32>> {
        self.raw_weights_at(grid_x, grid_z)
            .map(decode_layer_weights)
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, TerrainPageError> {
        self.validate()?;
        let payload = &self.weights;
        let checksum = checksum32(payload);
        let mut bytes = Vec::with_capacity(TERRAIN_LAYER_PAGE_HEADER_BYTES + payload.len());
        bytes.extend_from_slice(&TERRAIN_LAYER_PAGE_MAGIC);
        push_u16(&mut bytes, TERRAIN_PAGE_FORMAT_VERSION);
        push_u16(&mut bytes, self.layer_count);
        push_i32(&mut bytes, self.chunk.x);
        push_i32(&mut bytes, self.chunk.z);
        push_u16(&mut bytes, u16::from(self.lod));
        bytes.push(self.halo);
        bytes.push(0);
        push_u16(&mut bytes, self.samples);
        push_u16(&mut bytes, self.grid() as u16);
        push_f32(&mut bytes, self.step_m);
        push_f32(&mut bytes, self.origin_x);
        push_f32(&mut bytes, self.origin_z);
        push_f32(&mut bytes, self.bounds.min[0]);
        push_f32(&mut bytes, self.bounds.min[1]);
        push_f32(&mut bytes, self.bounds.min[2]);
        push_f32(&mut bytes, self.bounds.max[0]);
        push_f32(&mut bytes, self.bounds.max[1]);
        push_f32(&mut bytes, self.bounds.max[2]);
        push_u32(&mut bytes, payload.len() as u32);
        push_u32(&mut bytes, checksum);
        push_u32(&mut bytes, 0);
        bytes.extend_from_slice(payload);
        Ok(bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, TerrainPageError> {
        if bytes.len() < TERRAIN_LAYER_PAGE_HEADER_BYTES {
            return Err(TerrainPageError::Invalid(format!(
                "layer page is {} bytes; header needs {TERRAIN_LAYER_PAGE_HEADER_BYTES}.",
                bytes.len()
            )));
        }
        let mut reader = Reader::new(bytes);
        if reader.take(4)? != TERRAIN_LAYER_PAGE_MAGIC.as_slice() {
            return Err(TerrainPageError::Invalid(
                "expected RTW1 layer page magic.".to_string(),
            ));
        }
        let version = reader.u16()?;
        if version != TERRAIN_PAGE_FORMAT_VERSION {
            return Err(TerrainPageError::UnsupportedVersion(version));
        }
        let layer_count = reader.u16()?;
        let chunk_x = reader.i32()?;
        let chunk_z = reader.i32()?;
        let lod = reader.u16()?;
        let halo = reader.u8()?;
        let _reserved = reader.u8()?;
        let samples = reader.u16()?;
        let grid = reader.u16()?;
        let step_m = reader.f32()?;
        let origin_x = reader.f32()?;
        let origin_z = reader.f32()?;
        let min = [reader.f32()?, reader.f32()?, reader.f32()?];
        let max = [reader.f32()?, reader.f32()?, reader.f32()?];
        let payload_bytes = reader.u32()? as usize;
        let checksum = reader.u32()?;
        let _tail = reader.u32()?;

        let halo = halo as usize;
        let samples = samples as usize;
        let grid = grid as usize;
        let layers = layer_count as usize;
        if samples < 2
            || samples > TERRAIN_MAX_SAMPLES_PER_CHUNK
            || halo > TERRAIN_MAX_PAGE_HALO
            || grid != samples + halo * 2
            || grid > TERRAIN_MAX_PAGE_GRID
        {
            return Err(TerrainPageError::Invalid(format!(
                "samples {samples}, halo {halo}, grid {grid} are inconsistent."
            )));
        }
        if !(1..=TERRAIN_MAX_LAYERS).contains(&layers) {
            return Err(TerrainPageError::Invalid(format!(
                "layer_count {layers} is outside 1..={}.",
                TERRAIN_MAX_LAYERS
            )));
        }
        if lod > TERRAIN_MAX_LOD as u16 {
            return Err(TerrainPageError::Invalid(format!(
                "lod {lod} exceeds {TERRAIN_MAX_LOD}."
            )));
        }
        if !step_m.is_finite() || step_m <= 0.0 {
            return Err(TerrainPageError::Invalid(
                "step_m must be finite and positive.".to_string(),
            ));
        }
        if !origin_x.is_finite() || !origin_z.is_finite() {
            return Err(TerrainPageError::Invalid(
                "origin must be finite.".to_string(),
            ));
        }
        if !min.iter().all(|value| value.is_finite())
            || !max.iter().all(|value| value.is_finite())
            || (0..3).any(|axis| min[axis] > max[axis])
        {
            return Err(TerrainPageError::Invalid(
                "bounds must be finite and ordered.".to_string(),
            ));
        }
        let expected_bytes = grid
            .checked_mul(grid)
            .and_then(|samples| samples.checked_mul(layers))
            .ok_or_else(|| TerrainPageError::Invalid("layer payload overflow".to_string()))?;
        if payload_bytes != expected_bytes {
            return Err(TerrainPageError::Invalid(format!(
                "payload_bytes {payload_bytes} does not match grid {grid} × {layers} layers (expected {expected_bytes})."
            )));
        }
        if payload_bytes > TERRAIN_MAX_PAGE_BYTES {
            return Err(TerrainPageError::Invalid(format!(
                "payload exceeds {TERRAIN_MAX_PAGE_BYTES} bytes."
            )));
        }
        if bytes.len() != TERRAIN_LAYER_PAGE_HEADER_BYTES + payload_bytes {
            return Err(TerrainPageError::Invalid(format!(
                "file length {} does not match header payload {}.",
                bytes.len(),
                payload_bytes
            )));
        }
        let payload = &bytes[TERRAIN_LAYER_PAGE_HEADER_BYTES..];
        let actual = checksum32(payload);
        if actual != checksum {
            return Err(TerrainPageError::ChecksumMismatch {
                expected: checksum,
                actual,
            });
        }
        Ok(Self {
            chunk: ChunkCoord::new(chunk_x, chunk_z),
            lod: lod as u8,
            halo: halo as u8,
            samples: samples as u16,
            step_m,
            origin_x,
            origin_z,
            bounds: TerrainBounds { min, max },
            layer_count,
            weights: payload.to_vec(),
        })
    }

    fn validate(&self) -> Result<(), TerrainPageError> {
        let grid = self.grid();
        let layers = self.layer_count as usize;
        if self.samples < 2
            || self.samples as usize > TERRAIN_MAX_SAMPLES_PER_CHUNK
            || self.halo as usize > TERRAIN_MAX_PAGE_HALO
            || grid > TERRAIN_MAX_PAGE_GRID
        {
            return Err(TerrainPageError::Invalid(format!(
                "samples {}, halo {}, grid {} are outside the supported range.",
                self.samples, self.halo, grid
            )));
        }
        if !(1..=TERRAIN_MAX_LAYERS).contains(&layers) {
            return Err(TerrainPageError::Invalid(format!(
                "layer_count {layers} is outside the supported range."
            )));
        }
        if self.lod > TERRAIN_MAX_LOD {
            return Err(TerrainPageError::Invalid(format!(
                "lod {} exceeds {TERRAIN_MAX_LOD}.",
                self.lod
            )));
        }
        if !self.step_m.is_finite() || self.step_m <= 0.0 {
            return Err(TerrainPageError::Invalid(
                "step_m must be finite and positive.".to_string(),
            ));
        }
        if !self.origin_x.is_finite() || !self.origin_z.is_finite() {
            return Err(TerrainPageError::Invalid(
                "origin must be finite.".to_string(),
            ));
        }
        if !self.bounds.min.iter().all(|value| value.is_finite())
            || !self.bounds.max.iter().all(|value| value.is_finite())
            || (0..3).any(|axis| self.bounds.min[axis] > self.bounds.max[axis])
        {
            return Err(TerrainPageError::Invalid(
                "bounds must be finite and ordered.".to_string(),
            ));
        }
        if self.weights.len() != grid * grid * layers {
            return Err(TerrainPageError::Invalid(format!(
                "expected {} weight bytes, got {}.",
                grid * grid * layers,
                self.weights.len()
            )));
        }
        Ok(())
    }
}

/// Builds height and layer pages from a validated manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainPageBuilder {
    manifest: TerrainManifest,
    generator: TerrainGenerator,
}

impl TerrainPageBuilder {
    pub fn new(manifest: TerrainManifest) -> Result<Self, TerrainManifestError> {
        manifest.validate()?;
        Self::from_validated(manifest)
    }

    /// Build with an effective seed already resolved from an instance seed.
    pub fn new_with_seed(
        manifest: TerrainManifest,
        effective_seed: u64,
    ) -> Result<Self, TerrainManifestError> {
        manifest.validate()?;
        Self::from_validated_seed(manifest, effective_seed)
    }

    fn from_validated(manifest: TerrainManifest) -> Result<Self, TerrainManifestError> {
        let seed = manifest.seed;
        Self::from_validated_seed(manifest, seed)
    }

    fn from_validated_seed(
        manifest: TerrainManifest,
        effective_seed: u64,
    ) -> Result<Self, TerrainManifestError> {
        let generator = TerrainGenerator::new(
            effective_seed,
            manifest.generator,
            manifest.base_height_m,
            manifest.height_scale_m,
        )
        .map_err(TerrainManifestError::Invalid)?;
        Ok(Self {
            manifest,
            generator,
        })
    }

    pub fn manifest(&self) -> &TerrainManifest {
        &self.manifest
    }

    pub fn generator(&self) -> &TerrainGenerator {
        &self.generator
    }

    pub fn chunks_per_side(&self) -> u32 {
        self.manifest.chunks_per_side()
    }

    pub fn max_lod(&self) -> u8 {
        let cells =
            (self.manifest.chunk_size_m / self.manifest.height_resolution_m).round() as usize;
        max_lod_for_cells(cells).min(TERRAIN_MAX_LOD)
    }

    pub fn contains_chunk(&self, chunk: ChunkCoord) -> bool {
        let side = self.manifest.chunks_per_side() as i32;
        chunk.x >= 0 && chunk.z >= 0 && chunk.x < side && chunk.z < side
    }

    /// Builds a flat page at the manifest base height.
    ///
    /// Brush and paint authoring call this for missing pages: a new terrain
    /// region must start as an authored canvas, never as procedurally
    /// generated mountains that ignore the brush footprint. Explicit bakes
    /// still use [`Self::build_height_page`] to generate the world.
    pub fn build_flat_height_page(
        &self,
        chunk: ChunkCoord,
        lod: u8,
    ) -> Result<TerrainHeightPage, TerrainPageError> {
        if !self.contains_chunk(chunk) {
            return Err(TerrainPageError::Invalid(format!(
                "chunk ({}, {}) is outside the {}×{} chunk terrain.",
                chunk.x,
                chunk.z,
                self.manifest.chunks_per_side(),
                self.manifest.chunks_per_side()
            )));
        }
        if lod > self.max_lod() {
            return Err(TerrainPageError::Invalid(format!(
                "lod {lod} exceeds the available maximum {}.",
                self.max_lod()
            )));
        }
        build_flat_height_page(
            chunk,
            lod,
            self.manifest.chunk_size_m,
            self.manifest.height_resolution_m,
            self.manifest.base_height_m,
            self.manifest.height_scale_m,
            TERRAIN_PAGE_HALO,
        )
    }

    pub fn build_height_page(
        &self,
        chunk: ChunkCoord,
        lod: u8,
    ) -> Result<TerrainHeightPage, TerrainPageError> {
        if !self.contains_chunk(chunk) {
            return Err(TerrainPageError::Invalid(format!(
                "chunk ({}, {}) is outside the {}×{} chunk terrain.",
                chunk.x,
                chunk.z,
                self.manifest.chunks_per_side(),
                self.manifest.chunks_per_side()
            )));
        }
        if lod > self.max_lod() {
            return Err(TerrainPageError::Invalid(format!(
                "lod {lod} exceeds the available maximum {}.",
                self.max_lod()
            )));
        }
        let field = self
            .generator
            .generate_chunk_lod(
                chunk,
                self.manifest.chunk_size_m,
                self.manifest.height_resolution_m,
                lod,
                TERRAIN_PAGE_HALO,
            )
            .map_err(|error| TerrainPageError::Invalid(error.to_string()))?;
        TerrainHeightPage::from_field(chunk, lod, TERRAIN_PAGE_HALO, &field)
    }

    pub fn build_layer_page(
        &self,
        chunk: ChunkCoord,
        lod: u8,
    ) -> Result<TerrainLayerPage, TerrainPageError> {
        let height = self.build_height_page(chunk, lod)?;
        TerrainLayerPage::from_height_page(
            &height,
            &self.manifest.layers,
            &self.manifest.auto_rules,
        )
    }

    /// Build one page using a region's seed and layer stack.
    pub fn build_region_height_page(
        &self,
        region_uuid: uuid::Uuid,
        chunk: ChunkCoord,
        lod: u8,
    ) -> Result<TerrainHeightPage, TerrainPageError> {
        let region = self.manifest.region(region_uuid).ok_or_else(|| {
            TerrainPageError::Invalid(format!("Region {region_uuid} does not exist."))
        })?;
        if !self.contains_chunk(chunk) {
            return Err(TerrainPageError::Invalid(format!(
                "chunk ({}, {}) is outside the {}×{} chunk terrain.",
                chunk.x,
                chunk.z,
                self.manifest.chunks_per_side(),
                self.manifest.chunks_per_side()
            )));
        }
        if lod > self.max_lod() {
            return Err(TerrainPageError::Invalid(format!(
                "lod {lod} exceeds the available maximum {}.",
                self.max_lod()
            )));
        }
        let generator = TerrainGenerator::new(
            region.effective_seed(self.manifest.seed),
            self.manifest.generator,
            self.manifest.base_height_m,
            self.manifest.height_scale_m,
        )
        .map_err(TerrainPageError::Invalid)?;
        let field = generator
            .generate_chunk_lod(
                chunk,
                self.manifest.chunk_size_m,
                self.manifest.height_resolution_m,
                lod,
                TERRAIN_PAGE_HALO,
            )
            .map_err(|error| TerrainPageError::Invalid(error.to_string()))?;
        TerrainHeightPage::from_field(chunk, lod, TERRAIN_PAGE_HALO, &field)
    }

    /// Build one layer page using a region's layer stack. Empty region stacks
    /// fall back to the world layers.
    pub fn build_region_layer_page(
        &self,
        region_uuid: uuid::Uuid,
        chunk: ChunkCoord,
        lod: u8,
    ) -> Result<TerrainLayerPage, TerrainPageError> {
        let height = self.build_region_height_page(region_uuid, chunk, lod)?;
        let layers = self.manifest.region_layer_defs(region_uuid);
        TerrainLayerPage::from_height_page(&height, &layers, &self.manifest.auto_rules)
    }
}

impl TerrainPageLoader for TerrainPageBuilder {
    type Page = TerrainHeightPage;

    fn load(&self, key: TerrainPageKey) -> Result<Self::Page, String> {
        self.build_height_page(key.chunk, key.lod)
            .map_err(|error| error.to_string())
    }
}

/// Loader wrapper for layer-weight pages.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainLayerPageBuilder {
    builder: TerrainPageBuilder,
}

impl TerrainLayerPageBuilder {
    pub fn new(manifest: TerrainManifest) -> Result<Self, TerrainManifestError> {
        Ok(Self {
            builder: TerrainPageBuilder::new(manifest)?,
        })
    }

    pub fn build(&self, chunk: ChunkCoord, lod: u8) -> Result<TerrainLayerPage, TerrainPageError> {
        self.builder.build_layer_page(chunk, lod)
    }
}

impl TerrainPageLoader for TerrainLayerPageBuilder {
    type Page = TerrainLayerPage;

    fn load(&self, key: TerrainPageKey) -> Result<Self::Page, String> {
        self.build(key.chunk, key.lod)
            .map_err(|error| error.to_string())
    }
}

/// FNV-1a 32-bit content checksum. Cheap and deterministic; never used for
/// security decisions.
pub fn checksum32(bytes: &[u8]) -> u32 {
    let mut hash = 0x811c_9dc5u32;
    for byte in bytes {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

fn validate_page_shape(
    samples: usize,
    halo: usize,
    grid: usize,
    step_m: f32,
    base_height_m: f32,
    height_scale_m: f32,
    origin_x: f32,
    origin_z: f32,
    min: [f32; 3],
    max: [f32; 3],
) -> Result<(), TerrainPageError> {
    if samples < 2
        || samples > TERRAIN_MAX_SAMPLES_PER_CHUNK
        || halo > TERRAIN_MAX_PAGE_HALO
        || grid != samples + halo * 2
        || grid > TERRAIN_MAX_PAGE_GRID
    {
        return Err(TerrainPageError::Invalid(format!(
            "samples {samples}, halo {halo}, grid {grid} are inconsistent."
        )));
    }
    if !step_m.is_finite() || step_m <= 0.0 {
        return Err(TerrainPageError::Invalid(
            "step_m must be finite and positive.".to_string(),
        ));
    }
    if !base_height_m.is_finite() || !height_scale_m.is_finite() || height_scale_m <= 0.0 {
        return Err(TerrainPageError::Invalid(
            "base/scale heights must be finite, with scale positive.".to_string(),
        ));
    }
    if !origin_x.is_finite() || !origin_z.is_finite() {
        return Err(TerrainPageError::Invalid(
            "origin must be finite.".to_string(),
        ));
    }
    if !min.iter().all(|value| value.is_finite())
        || !max.iter().all(|value| value.is_finite())
        || (0..3).any(|axis| min[axis] > max[axis])
    {
        return Err(TerrainPageError::Invalid(
            "bounds must be finite and ordered.".to_string(),
        ));
    }
    Ok(())
}

fn push_u16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_i32(bytes: &mut Vec<u8>, value: i32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_f32(bytes: &mut Vec<u8>, value: f32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], TerrainPageError> {
        let end = self
            .offset
            .checked_add(count)
            .ok_or_else(|| TerrainPageError::Invalid("header offset overflow".to_string()))?;
        let slice = self.bytes.get(self.offset..end).ok_or_else(|| {
            TerrainPageError::Invalid("truncated terrain page header".to_string())
        })?;
        self.offset = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, TerrainPageError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, TerrainPageError> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, TerrainPageError> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn i32(&mut self) -> Result<i32, TerrainPageError> {
        self.u32().map(|value| value as i32)
    }

    fn f32(&mut self) -> Result<f32, TerrainPageError> {
        self.u32().map(f32::from_bits)
    }
}
