//! Binary `.rafprobe` grids, probe baking and trilinear sampling.
//!
//! Layout (little endian):
//!
//! ```text
//! header 40 bytes: "RFPB" | version u32 | spacing f32 | dims [u32;3] | origin [f32;3] | count u32
//! record 64 bytes: SH L1 RGB [4 f32;3] | sky visibility f32 | valid u8 | diffuse sky transfer RGB8 | reserved [u8;8]
//! ```
//!
//! SH stores static direct and optional indirect radiance in `[Y00, Y1-1, Y10, Y11]` order.
//! Sky visibility is a scalar cosine-weighted fraction so the runtime can tint
//! it with the current sky colour without rebaking when time-of-day changes.

use std::path::Path;

use glam::Vec3;

use super::bvh::Bvh;
use super::sampling::{cosine_hemisphere, hammersley, sh_basis, sh_irradiance};
use super::scene_soup::{BakedLight, SceneSoup};
use super::{
    BakeBudgets, BakeControl, BakeError, BakePhase, BakeSettings, MAX_DOCUMENT_PROBES,
};
use crate::asset_paths;

pub const PROBE_FILE_VERSION: u32 = 1;
pub const PROBE_RECORD_BYTES: usize = 64;
const PROBE_MAGIC: [u8; 4] = *b"RFPB";
const HEADER_BYTES: usize = 40;
const MAX_PROBE_FILE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProbeRecord {
    pub sh: [[f32; 4]; 3],
    pub sky_visibility: f32,
    pub valid: bool,
    pub sky_transfer: [u8; 3],
}

impl Default for ProbeRecord {
    fn default() -> Self {
        Self {
            sh: [[0.0; 4]; 3],
            sky_visibility: 0.0,
            valid: false,
            sky_transfer: [0; 3],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProbeGrid {
    pub spacing: f32,
    pub dims: [u32; 3],
    pub origin: [f32; 3],
    pub records: Vec<ProbeRecord>,
}

impl ProbeGrid {
    pub fn validate(&self) -> Result<(), String> {
        if !self.spacing.is_finite() || self.spacing <= 0.0 {
            return Err("Probe spacing must be finite and greater than zero.".to_string());
        }
        if self.dims.iter().any(|dim| *dim == 0) {
            return Err("Probe dimensions must all be greater than zero.".to_string());
        }
        if !self.origin.iter().all(|value| value.is_finite()) {
            return Err("Probe origin must be finite.".to_string());
        }
        let count = self
            .dims
            .iter()
            .try_fold(1u64, |value, dim| value.checked_mul(u64::from(*dim)))
            .ok_or_else(|| "Probe grid dimensions overflow.".to_string())?;
        if count != self.records.len() as u64 {
            return Err(format!(
                "Probe grid declares {count} records but stores {}.",
                self.records.len()
            ));
        }
        for record in &self.records {
            if !record.sky_visibility.is_finite()
                || !(0.0..=1.0).contains(&record.sky_visibility)
                || !record
                    .sh
                    .iter()
                    .flatten()
                    .all(|coefficient| coefficient.is_finite())
            {
                return Err("Probe record contains non-finite or out-of-range values.".to_string());
            }
        }
        Ok(())
    }

    pub fn count(&self) -> usize {
        self.records.len()
    }

    pub fn position(&self, x: u32, y: u32, z: u32) -> [f32; 3] {
        [
            self.origin[0] + x as f32 * self.spacing,
            self.origin[1] + y as f32 * self.spacing,
            self.origin[2] + z as f32 * self.spacing,
        ]
    }

    /// Trilinear sample with validity-renormalized weights.
    ///
    /// Invalid records are ignored. Positions outside the grid clamp to the
    /// border. Returns `None` when none of the eight corners is valid, so the
    /// caller can apply its ambient fallback explicitly.
    pub fn sample_trilinear(&self, position: [f32; 3]) -> Option<ProbeSample> {
        if self.records.is_empty() || !position.iter().all(|value| value.is_finite()) {
            return None;
        }
        let xs = axis_sample(self.dims[0], self.origin[0], self.spacing, position[0]);
        let ys = axis_sample(self.dims[1], self.origin[1], self.spacing, position[1]);
        let zs = axis_sample(self.dims[2], self.origin[2], self.spacing, position[2]);
        let mut sh = [[0.0f32; 4]; 3];
        let mut visibility = 0.0f32;
        let mut weight_total = 0.0f32;
        for z in 0..2 {
            for y in 0..2 {
                for x in 0..2 {
                    let weight = [1.0 - xs.2, xs.2][x]
                        * [1.0 - ys.2, ys.2][y]
                        * [1.0 - zs.2, zs.2][z];
                    if weight <= 0.0 {
                        continue;
                    }
                    let index = [xs.0, xs.1][x] as usize
                        + [ys.0, ys.1][y] as usize * self.dims[0] as usize
                        + [zs.0, zs.1][z] as usize
                            * self.dims[0] as usize
                            * self.dims[1] as usize;
                    let Some(record) = self.records.get(index) else {
                        continue;
                    };
                    if !record.valid {
                        continue;
                    }
                    weight_total += weight;
                    visibility += record.sky_visibility * weight;
                    for channel in 0..3 {
                        for coefficient in 0..4 {
                            sh[channel][coefficient] +=
                                record.sh[channel][coefficient] * weight;
                        }
                    }
                }
            }
        }
        if weight_total <= 1.0e-6 {
            return None;
        }
        let inverse = 1.0 / weight_total;
        for channel in &mut sh {
            for coefficient in channel {
                *coefficient *= inverse;
            }
        }
        Some(ProbeSample {
            sh,
            sky_visibility: (visibility * inverse).clamp(0.0, 1.0),
            weight: weight_total,
        })
    }

    /// Irradiance at `position` for `normal`. `sky_radiance` is supplied by the
    /// runtime from the current environment, so sky colour is not baked.
    pub fn sample_irradiance(
        &self,
        position: [f32; 3],
        normal: [f32; 3],
        sky_radiance: [f32; 3],
        fallback: [f32; 3],
    ) -> [f32; 3] {
        let Some(sample) = self.sample_trilinear(position) else {
            return fallback;
        };
        let direct = sh_irradiance(sample.sh, Vec3::from(normal));
        [
            direct[0] + sample.sky_visibility * sky_radiance[0],
            direct[1] + sample.sky_visibility * sky_radiance[1],
            direct[2] + sample.sky_visibility * sky_radiance[2],
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProbeSample {
    pub sh: [[f32; 4]; 3],
    pub sky_visibility: f32,
    pub weight: f32,
}

fn axis_sample(dim: u32, origin: f32, spacing: f32, position: f32) -> (u32, u32, f32) {
    if dim <= 1 {
        return (0, 0, 0.0);
    }
    let coordinate = ((position - origin) / spacing).clamp(0.0, (dim - 1) as f32);
    let low = coordinate.floor() as u32;
    let high = (low + 1).min(dim - 1);
    (low, high, coordinate - low as f32)
}

pub fn bake_probes(
    soup: &SceneSoup,
    bvh: &Bvh,
    settings: &BakeSettings,
    budgets: &BakeBudgets,
    control: &BakeControl,
) -> Result<ProbeGrid, BakeError> {
    settings.validate().map_err(BakeError::invalid)?;
    budgets.validate().map_err(BakeError::invalid)?;
    let (min, max) = soup
        .bounds
        .ok_or_else(|| BakeError::invalid("Probe bake requires scene geometry bounds."))?;
    let mut dims = [1u32; 3];
    for axis in 0..3 {
        let extent = (max[axis] - min[axis]).max(0.0);
        if extent > 1.0e-6 {
            let cells = (extent / settings.probe_spacing).ceil();
            if !cells.is_finite() || cells >= u32::MAX as f32 {
                return Err(BakeError::budget("Probe grid dimensions overflow."));
            }
            dims[axis] = cells as u32 + 1;
        }
    }
    let count = dims
        .iter()
        .try_fold(1u64, |value, dim| value.checked_mul(u64::from(*dim)))
        .ok_or_else(|| BakeError::budget("Probe grid dimensions overflow."))?;
    if count > budgets.max_probes || count > MAX_DOCUMENT_PROBES {
        return Err(BakeError::budget(format!(
            "Probe grid contains {count} records; the limit is {}.",
            budgets.max_probes.min(MAX_DOCUMENT_PROBES)
        )));
    }
    let per_probe_rays =
        u64::from(settings.rays) + 3 * u64::from(settings.bounce_rays) + u64::from(soup.lights.len() as u32) + 3;
    let total_rays = count.saturating_mul(per_probe_rays);
    if total_rays > budgets.max_probe_rays {
        return Err(BakeError::budget(format!(
            "Probe bake would trace about {total_rays} rays; the limit is {}.",
            budgets.max_probe_rays
        )));
    }
    let memory = count.saturating_mul(PROBE_RECORD_BYTES as u64);
    if memory > budgets.max_memory_bytes {
        return Err(BakeError::budget(format!(
            "Probe records need {memory} bytes; the limit is {}.",
            budgets.max_memory_bytes
        )));
    }

    let mut accelerator = control.visibility.map(|open| open(soup)).transpose()?;
    let mut batch = Vec::new();
    let mut indices = Vec::new();
    let mut records = vec![ProbeRecord::default(); count as usize];
    let mut completed = 0u64;
    for z in 0..dims[2] {
        for y in 0..dims[1] {
            for x in 0..dims[0] {
                let index = x as usize
                    + y as usize * dims[0] as usize
                    + z as usize * dims[0] as usize * dims[1] as usize;
                let position = Vec3::new(
                    min[0] + x as f32 * settings.probe_spacing,
                    min[1] + y as f32 * settings.probe_spacing,
                    min[2] + z as f32 * settings.probe_spacing,
                );
                let valid = !bvh.point_inside(position);
                let mut record = ProbeRecord {
                    valid,
                    ..ProbeRecord::default()
                };
                if valid {
                    let sky_visibility = if settings.rays == 0 {
                        1.0
                    } else if accelerator.is_some() {
                        indices.push(index);
                        for ray in 0..settings.rays {
                            let d = cosine_hemisphere(hammersley(ray, settings.rays), Vec3::Y);
                            batch.push([position.x, position.y, position.z, 1., d.x, d.y, d.z, 0.]);
                        }
                        0.0
                    } else {
                        let mut visible = 0.0f32;
                        for ray in 0..settings.rays {
                            let direction =
                                cosine_hemisphere(hammersley(ray, settings.rays), Vec3::Y);
                            if !bvh.occluded(position, direction, f32::MAX) {
                                visible += 1.0;
                            }
                        }
                        visible / settings.rays as f32
                    };
                    record.sky_visibility = sky_visibility.clamp(0.0, 1.0);
                    add_light_sh(&mut record, &soup.lights, bvh, position);
                    record.sky_transfer = super::indirect::probe(soup, bvh, position, settings.bounce_rays, &mut record.sh);
                }
                records[index] = record;
                completed += 1;
                if let Some(trace) = &mut accelerator {
                    if !batch.is_empty() && (batch.len() + settings.rays as usize > 16384 || completed == count) {
                        control.check()?;
                        let visibility = trace(&batch)?;
                        if visibility.len() != batch.len() {
                            return Err(BakeError::invalid("Incomplete probe visibility batch"));
                        }
                        for (id, sky) in indices.drain(..).zip(visibility.chunks_exact(settings.rays as usize)) {
                            records[id].sky_visibility = sky.iter().filter(|&&hit| hit != 0).count() as f32 / settings.rays as f32;
                        }
                        batch.clear();
                    }
                }
                if completed % 64 == 0 {
                    control.check()?;
                    control.report(BakePhase::Probing, completed, count);
                }
            }
        }
    }
    let grid = ProbeGrid {
        spacing: settings.probe_spacing,
        dims,
        origin: min.to_array(),
        records,
    };
    grid.validate().map_err(BakeError::invalid)?;
    control.report(BakePhase::Probing, count, count);
    Ok(grid)
}

fn add_light_sh(
    record: &mut ProbeRecord,
    lights: &[BakedLight],
    bvh: &Bvh,
    position: Vec3,
) {
    for light in lights {
        let to_light = light.position - position;
        let distance_squared = to_light.length_squared();
        if !(distance_squared.is_finite() && distance_squared > 1.0e-8) {
            continue;
        }
        let distance = distance_squared.sqrt();
        if distance > light.range {
            continue;
        }
        let direction = to_light / distance;
        if bvh.occluded(
            position + direction * 1.0e-3,
            direction,
            (distance - 1.0e-3).max(0.0),
        ) {
            continue;
        }
        let attenuation = (1.0 - distance / light.range).clamp(0.0, 1.0).powi(2);
        let mut magnitude = attenuation * light.intensity;
        if light.kind == raf_core::scene::LightKind::Spot {
            let spot_cos = (-direction).dot(light.direction);
            magnitude *= smoothstep(light.outer_cos, light.inner_cos, spot_cos);
        }
        if magnitude <= 0.0 {
            continue;
        }
        let basis = sh_basis(direction);
        for channel in 0..3 {
            for coefficient in 0..4 {
                record.sh[channel][coefficient] +=
                    light.color[channel] * magnitude * basis[coefficient];
            }
        }
    }
}

fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    if (edge1 - edge0).abs() <= f32::EPSILON {
        return f32::from(value >= edge1);
    }
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn encode_probe_bytes(grid: &ProbeGrid) -> Result<Vec<u8>, BakeError> {
    grid.validate().map_err(BakeError::invalid)?;
    let count = grid.records.len();
    let capacity = HEADER_BYTES
        .checked_add(
            count
                .checked_mul(PROBE_RECORD_BYTES)
                .ok_or_else(|| BakeError::budget("Probe file size overflows."))?,
        )
        .ok_or_else(|| BakeError::budget("Probe file size overflows."))?;
    let mut bytes = Vec::with_capacity(capacity);
    bytes.extend_from_slice(&PROBE_MAGIC);
    bytes.extend_from_slice(&PROBE_FILE_VERSION.to_le_bytes());
    bytes.extend_from_slice(&grid.spacing.to_le_bytes());
    for dim in grid.dims {
        bytes.extend_from_slice(&dim.to_le_bytes());
    }
    for value in grid.origin {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&(count as u32).to_le_bytes());
    debug_assert_eq!(bytes.len(), HEADER_BYTES);
    for record in &grid.records {
        for channel in record.sh {
            for coefficient in channel {
                bytes.extend_from_slice(&coefficient.to_le_bytes());
            }
        }
        bytes.extend_from_slice(&record.sky_visibility.to_le_bytes());
        bytes.push(u8::from(record.valid));
        bytes.extend_from_slice(&record.sky_transfer);
        bytes.extend_from_slice(&[0u8; 8]);
    }
    if bytes.len() != capacity {
        return Err(BakeError::encode("Probe record encoding produced a wrong size."));
    }
    Ok(bytes)
}

fn decode_probe_bytes(bytes: &[u8]) -> Result<ProbeGrid, BakeError> {
    if bytes.len() < HEADER_BYTES {
        return Err(BakeError::invalid("Probe file is shorter than its header."));
    }
    if bytes[0..4] != PROBE_MAGIC[..] {
        return Err(BakeError::invalid("Probe file has an invalid magic value."));
    }
    let version = read_u32(bytes, 4)?;
    if version != PROBE_FILE_VERSION {
        return Err(BakeError::invalid(format!(
            "Unsupported probe file version {version}; expected {PROBE_FILE_VERSION}."
        )));
    }
    let spacing = read_f32(bytes, 8)?;
    let dims = [read_u32(bytes, 12)?, read_u32(bytes, 16)?, read_u32(bytes, 20)?];
    let origin = [
        read_f32(bytes, 24)?,
        read_f32(bytes, 28)?,
        read_f32(bytes, 32)?,
    ];
    let count = read_u32(bytes, 36)? as usize;
    let expected_count = dims
        .iter()
        .try_fold(1u64, |value, dim| value.checked_mul(u64::from(*dim)))
        .ok_or_else(|| BakeError::invalid("Probe dimensions overflow."))?;
    if expected_count as usize != count || expected_count > MAX_DOCUMENT_PROBES {
        return Err(BakeError::invalid(
            "Probe header count does not match its dimensions or exceeds the limit.",
        ));
    }
    let expected_bytes = HEADER_BYTES
        .checked_add(
            count
                .checked_mul(PROBE_RECORD_BYTES)
                .ok_or_else(|| BakeError::invalid("Probe file size overflows."))?,
        )
        .ok_or_else(|| BakeError::invalid("Probe file size overflows."))?;
    if bytes.len() != expected_bytes {
        return Err(BakeError::invalid(format!(
            "Probe file is {} bytes but its header requires {expected_bytes}.",
            bytes.len()
        )));
    }
    let mut records = Vec::with_capacity(count);
    let mut offset = HEADER_BYTES;
    for _ in 0..count {
        let mut sh = [[0.0f32; 4]; 3];
        for channel in &mut sh {
            for coefficient in channel {
                *coefficient = read_f32(bytes, offset)?;
                offset += 4;
            }
        }
        let sky_visibility = read_f32(bytes, offset)?;
        offset += 4;
        let valid = bytes
            .get(offset)
            .copied()
            .ok_or_else(|| BakeError::invalid("Probe record is truncated."))?
            != 0;
        let sky_transfer = [bytes[offset+1],bytes[offset+2],bytes[offset+3]];
        offset += 1 + 11;
        records.push(ProbeRecord {
            sky_transfer,
            sh,
            sky_visibility,
            valid,
        });
    }
    let grid = ProbeGrid {
        spacing,
        dims,
        origin,
        records,
    };
    grid.validate().map_err(BakeError::invalid)?;
    Ok(grid)
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, BakeError> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| BakeError::invalid("Probe file header is truncated."))?;
    let mut array = [0u8; 4];
    array.copy_from_slice(slice);
    Ok(u32::from_le_bytes(array))
}

fn read_f32(bytes: &[u8], offset: usize) -> Result<f32, BakeError> {
    Ok(f32::from_bits(read_u32(bytes, offset)?))
}

/// Atomically write a `.rafprobe` file below the assets root.
pub fn save_probe_grid(
    assets_root: &Path,
    reference: &str,
    grid: &ProbeGrid,
) -> Result<String, BakeError> {
    let normalized = asset_paths::normalize_reference(reference)
        .map_err(|error| BakeError::invalid(format!("Invalid probe path: {error}")))?;
    if !normalized.to_ascii_lowercase().ends_with(".rafprobe") {
        return Err(BakeError::invalid("Probe path must end with .rafprobe."));
    }
    let bytes = encode_probe_bytes(grid)?;
    let target = asset_paths::join_normalized(assets_root, &normalized);
    asset_paths::write_atomic(&target, &bytes)
        .map_err(|error| BakeError::io(format!("Cannot write probe file: {error}")))?;
    Ok(normalized)
}

pub fn load_probe_grid(
    assets_root: &Path,
    reference: &str,
) -> Result<(ProbeGrid, String), BakeError> {
    let normalized = asset_paths::normalize_reference(reference)
        .map_err(|error| BakeError::invalid(format!("Invalid probe path: {error}")))?;
    if !normalized.to_ascii_lowercase().ends_with(".rafprobe") {
        return Err(BakeError::invalid("Probe path must end with .rafprobe."));
    }
    let path = asset_paths::join_normalized(assets_root, &normalized);
    let metadata = std::fs::metadata(&path)
        .map_err(|error| BakeError::io(format!("Cannot read probe file: {error}")))?;
    if !metadata.is_file() || metadata.len() > MAX_PROBE_FILE_BYTES {
        return Err(BakeError::invalid(
            "Probe file is not a file or exceeds the 512 MiB limit.",
        ));
    }
    let bytes = std::fs::read(&path)
        .map_err(|error| BakeError::io(format!("Cannot read probe file: {error}")))?;
    let grid = decode_probe_bytes(&bytes)?;
    Ok((grid, normalized))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::scene_soup::{MaterialSample, SceneSoup, SoupNode, SoupTriangle};
    use crate::lighting::{BakeBudgets, BakeControl, BakeSettings};
    use uuid::Uuid;

    fn sample_grid() -> ProbeGrid {
        let mut records = vec![ProbeRecord::default(); 4];
        for (index, record) in records.iter_mut().enumerate() {
            record.valid = true;
            record.sh[0][0] = index as f32;
            record.sh[1][0] = index as f32 * 2.0;
            record.sh[2][0] = index as f32 * 3.0;
            record.sky_visibility = index as f32 / 3.0;
        }
        ProbeGrid {
            spacing: 1.0,
            dims: [2, 2, 1],
            origin: [0.0, 0.0, 0.0],
            records,
        }
    }

    #[test]
    fn probe_binary_roundtrip() {
        let root = std::env::temp_dir().join(format!("raf-probe-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let grid = sample_grid();
        let reference = save_probe_grid(&root, "lightmaps/test.rafprobe", &grid).unwrap();
        let (loaded, normalized) = load_probe_grid(&root, &reference).unwrap();
        assert_eq!(loaded, grid);
        assert_eq!(normalized, reference);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn trilinear_weights_are_renormalized_around_invalid_records() {
        let mut grid = sample_grid();
        grid.dims = [2, 1, 1];
        grid.records.truncate(2);
        grid.records[0].sh[0][0] = 1.0;
        grid.records[1].sh[0][0] = 3.0;
        let sample = grid.sample_trilinear([0.25, 0.0, 0.0]).unwrap();
        assert!((sample.sh[0][0] - 1.5).abs() < 1.0e-5);

        grid.records[1].valid = false;
        let sample = grid.sample_trilinear([0.25, 0.0, 0.0]).unwrap();
        assert!((sample.sh[0][0] - 1.0).abs() < 1.0e-5);
        assert!((sample.weight - 0.75).abs() < 1.0e-5);
    }

    #[test]
    fn invalid_probes_fall_back_to_the_explicit_ambient() {
        let mut grid = sample_grid();
        for record in &mut grid.records {
            record.valid = false;
        }
        assert!(grid.sample_trilinear([0.5, 0.5, 0.0]).is_none());
        let fallback = [0.2, 0.3, 0.4];
        let value = grid.sample_irradiance(
            [0.5, 0.5, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 1.0],
            fallback,
        );
        assert_eq!(value, fallback);
    }

    #[test]
    fn malformed_probe_files_are_rejected() {
        assert!(decode_probe_bytes(b"nope").is_err());
        let grid = sample_grid();
        let mut bytes = encode_probe_bytes(&grid).unwrap();
        bytes[0] = b'X';
        assert!(decode_probe_bytes(&bytes).is_err());
        let mut bytes = encode_probe_bytes(&grid).unwrap();
        bytes.truncate(bytes.len() - 1);
        assert!(decode_probe_bytes(&bytes).is_err());
    }

    #[test]
    fn probe_bake_marks_geometry_interior_invalid_and_uses_budget() {
        let soup = SceneSoup {
            triangles: vec![SoupTriangle {
                positions: [
                    Vec3::new(-1.0, -1.0, -1.0),
                    Vec3::new(1.0, -1.0, -1.0),
                    Vec3::new(0.0, 1.0, 0.0),
                ],
                normals: [Vec3::Y; 3],
                uvs: [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]],
                material: MaterialSample::default(),
                node: 0,
            }],
            nodes: vec![SoupNode {
                uuid: Uuid::from_u128(1),
                name: "Tri".to_string(),
                mesh_hash: "a".repeat(32),
                material_hash: "b".repeat(32),
                triangle_start: 0,
                triangle_count: 1,
                min: Vec3::new(-1.0, -1.0, -1.0),
                max: Vec3::new(1.0, 1.0, 0.0),
            }],
            lights: Vec::new(),
            bounds: Some((Vec3::splat(-1.0), Vec3::splat(1.0))),
        };
        let bvh = Bvh::build(&soup, &BakeControl::new()).unwrap();
        let mut settings = BakeSettings::default();
        settings.rays = 4;
        settings.probe_spacing = 1.0;
        let budgets = BakeBudgets {
            max_probes: 8,
            ..BakeBudgets::default()
        };
        let error = bake_probes(&soup, &bvh, &settings, &budgets, &BakeControl::new())
            .expect_err("probe grid exceeds the budget");
        assert_eq!(error.kind, crate::lighting::BakeErrorKind::BudgetExceeded);
    }
}
