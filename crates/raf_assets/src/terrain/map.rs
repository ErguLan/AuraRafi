//! Deterministic CPU top-down terrain map rendering and PNG encoding.
//!
//! The renderer samples through [`TerrainSampler`] so authored disk pages,
//! flat region canvas, and procedural fallbacks stay identical to the runtime.

use std::collections::BTreeMap;
use std::io::Cursor;

use raf_core::terrain::TerrainRegionBounds;
use uuid::Uuid;

use super::evaluate::{TerrainSampleSource, TerrainSampler};

/// Options for one top-down terrain map render.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainMapOptions {
    pub width: u32,
    pub height: u32,
    pub bounds: TerrainRegionBounds,
    pub lod: u8,
    pub source: TerrainSampleSource,
    pub hillshade: bool,
    pub layers: bool,
    pub contours: bool,
    pub contour_interval_m: f32,
    pub region_outlines: bool,
    pub roads: bool,
    pub grid: bool,
}

impl Default for TerrainMapOptions {
    fn default() -> Self {
        Self {
            width: 512,
            height: 512,
            bounds: TerrainRegionBounds::default(),
            lod: 0,
            source: TerrainSampleSource::Auto,
            hillshade: true,
            layers: true,
            contours: true,
            contour_interval_m: 10.0,
            region_outlines: true,
            roads: true,
            grid: false,
        }
    }
}

/// One region bounds outline drawn over the map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainMapOverlay {
    pub bounds: TerrainRegionBounds,
    pub color: [u8; 4],
}

/// One road centerline drawn over the map in terrain-local XZ coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainMapRoad {
    pub points: Vec<[f32; 2]>,
    pub width_m: f32,
    pub color: [u8; 4],
}

/// Rendered map pixels plus deterministic metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainMapImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub min_height_m: f32,
    pub max_height_m: f32,
    pub covered: usize,
    pub missing: usize,
    pub hash: u64,
    pub encoded_png: Vec<u8>,
}

const MAX_MAP_DIMENSION: u32 = 4096;
const MISSING_COLOR: [u8; 3] = [18, 19, 24];
const NEUTRAL_LAYER_COLOR: [u8; 3] = [132, 132, 124];
const FALLBACK_LAYER_PALETTE: [[u8; 3]; 8] = [
    [92, 128, 84],
    [128, 112, 88],
    [122, 124, 132],
    [154, 142, 102],
    [78, 110, 102],
    [146, 126, 138],
    [106, 118, 94],
    [138, 136, 128],
];
const MAP_GRID_SPACING_M: f32 = 64.0;

/// Render a deterministic top-down RGBA map and encode it as PNG.
pub fn render_terrain_map(
    sampler: &mut TerrainSampler,
    options: &TerrainMapOptions,
    regions: &[TerrainMapOverlay],
    roads: &[TerrainMapRoad],
) -> Result<TerrainMapImage, String> {
    if options.width == 0 || options.height == 0 {
        return Err("Terrain map width and height must be greater than zero.".to_string());
    }
    if options.width > MAX_MAP_DIMENSION || options.height > MAX_MAP_DIMENSION {
        return Err(format!(
            "Terrain map dimensions must not exceed {MAX_MAP_DIMENSION} pixels per side."
        ));
    }
    options.bounds.validate("Terrain map")?;
    if options.contours
        && (!options.contour_interval_m.is_finite() || options.contour_interval_m <= 0.0)
    {
        return Err("Terrain map contour interval must be finite and positive.".to_string());
    }
    let max_lod = sampler.manifest().max_lod();
    if options.lod > max_lod {
        return Err(format!(
            "lod {} exceeds the available maximum {max_lod}.",
            options.lod
        ));
    }

    let width = options.width as usize;
    let height = options.height as usize;
    let total = width
        .checked_mul(height)
        .ok_or_else(|| "Terrain map dimensions overflow the pixel buffer.".to_string())?;
    let bounds = options.bounds;
    let pixel_w = bounds.width() / width as f32;
    let pixel_h = bounds.height() / height as f32;
    let pixel_w = if pixel_w.is_finite() && pixel_w > 0.0 {
        pixel_w
    } else {
        1.0
    };
    let pixel_h = if pixel_h.is_finite() && pixel_h > 0.0 {
        pixel_h
    } else {
        1.0
    };

    let manifest = sampler.manifest();
    let manifest_layers: Vec<[u8; 4]> = manifest
        .layers
        .iter()
        .map(|layer| layer.preview_color)
        .collect();
    let region_layers: BTreeMap<Uuid, Vec<[u8; 4]>> = manifest
        .regions
        .iter()
        .map(|region| {
            (
                region.uuid,
                region
                    .layers
                    .iter()
                    .map(|layer| layer.preview_color)
                    .collect(),
            )
        })
        .collect();

    let mut heights = vec![f32::NAN; total];
    let mut base_colors = vec![[0u8; 3]; total];
    let mut covered = 0usize;
    let mut missing = 0usize;
    let mut min_height = f32::INFINITY;
    let mut max_height = f32::NEG_INFINITY;

    for py in 0..height {
        let z = bounds.min_z + (py as f32 + 0.5) * pixel_h;
        for px in 0..width {
            let x = bounds.min_x + (px as f32 + 0.5) * pixel_w;
            let index = py * width + px;
            match sampler.sample(x, z, options.lod, options.source)? {
                Some(sample) => {
                    covered += 1;
                    heights[index] = sample.height_m;
                    if sample.height_m.is_finite() {
                        min_height = min_height.min(sample.height_m);
                        max_height = max_height.max(sample.height_m);
                    }
                    base_colors[index] = if options.layers {
                        map_layer_color(
                            sample.layer_index,
                            sample.region,
                            &manifest_layers,
                            &region_layers,
                        )
                    } else {
                        NEUTRAL_LAYER_COLOR
                    };
                }
                None => {
                    missing += 1;
                }
            }
        }
    }

    let min_height_m = if covered > 0 && min_height.is_finite() {
        min_height
    } else {
        0.0
    };
    let max_height_m = if covered > 0 && max_height.is_finite() {
        max_height
    } else {
        0.0
    };
    let height_range = (max_height_m - min_height_m).max(0.0);
    let azimuth = 315.0_f32.to_radians();
    let altitude = 45.0_f32.to_radians();
    let sun = [
        azimuth.sin() * altitude.cos(),
        altitude.sin(),
        -azimuth.cos() * altitude.cos(),
    ];

    let mut rgba = vec![0u8; total.saturating_mul(4)];
    for py in 0..height {
        for px in 0..width {
            let index = py * width + px;
            let offset = index * 4;
            let height_m = heights[index];
            if !height_m.is_finite() {
                rgba[offset] = MISSING_COLOR[0];
                rgba[offset + 1] = MISSING_COLOR[1];
                rgba[offset + 2] = MISSING_COLOR[2];
                rgba[offset + 3] = 255;
                continue;
            }
            let base = base_colors[index];
            let normalized_height = if height_range > 1.0e-4 {
                ((height_m - min_height_m) / height_range).clamp(0.0, 1.0)
            } else {
                0.5
            };
            let mut brightness = 0.78 + 0.32 * normalized_height;

            if options.hillshade {
                let left = if px > 0 && heights[index - 1].is_finite() {
                    heights[index - 1]
                } else {
                    height_m
                };
                let right = if px + 1 < width && heights[index + 1].is_finite() {
                    heights[index + 1]
                } else {
                    height_m
                };
                let up = if py > 0 && heights[index - width].is_finite() {
                    heights[index - width]
                } else {
                    height_m
                };
                let down = if py + 1 < height && heights[index + width].is_finite() {
                    heights[index + width]
                } else {
                    height_m
                };
                let slope_x = ((right - left) / (2.0 * pixel_w)).clamp(-64.0, 64.0);
                let slope_z = ((down - up) / (2.0 * pixel_h)).clamp(-64.0, 64.0);
                let length = (slope_x * slope_x + 1.0 + slope_z * slope_z).sqrt();
                let shade = if length > 1.0e-6 {
                    ((-slope_x * sun[0] + sun[1] - slope_z * sun[2]) / length).max(0.0)
                } else {
                    0.0
                };
                brightness *= 0.55 + 0.55 * shade;
            }

            let mut red = base[0] as f32 * brightness;
            let mut green = base[1] as f32 * brightness;
            let mut blue = base[2] as f32 * brightness;

            if options.contours && options.contour_interval_m.is_finite() && options.contour_interval_m > 0.0 {
                let interval = options.contour_interval_m;
                let level = (height_m / interval).floor() as i64;
                let mut on_contour = false;
                if px + 1 < width {
                    let right = heights[index + 1];
                    if right.is_finite() && (right / interval).floor() as i64 != level {
                        on_contour = true;
                    }
                }
                if !on_contour && py + 1 < height {
                    let down = heights[index + width];
                    if down.is_finite() && (down / interval).floor() as i64 != level {
                        on_contour = true;
                    }
                }
                if on_contour {
                    red *= 0.68;
                    green *= 0.68;
                    blue *= 0.68;
                }
            }

            rgba[offset] = red.round().clamp(0.0, 255.0) as u8;
            rgba[offset + 1] = green.round().clamp(0.0, 255.0) as u8;
            rgba[offset + 2] = blue.round().clamp(0.0, 255.0) as u8;
            rgba[offset + 3] = 255;
        }
    }

    if options.region_outlines && !regions.is_empty() {
        for overlay in regions {
            let region_bounds = overlay.bounds;
            if !region_bounds.is_finite()
                || !region_bounds.is_ordered()
                || !region_bounds.intersects(&bounds)
            {
                continue;
            }
            let x0 = map_edge_pixel(region_bounds.min_x, bounds.min_x, pixel_w, width);
            let x1 = map_edge_pixel(region_bounds.max_x, bounds.min_x, pixel_w, width);
            let z0 = map_edge_pixel(region_bounds.min_z, bounds.min_z, pixel_h, height);
            let z1 = map_edge_pixel(region_bounds.max_z, bounds.min_z, pixel_h, height);
            for x in [x0, x1].into_iter().flatten() {
                for py in 0..height {
                    blend_map_pixel(&mut rgba, width, x, py, overlay.color);
                }
            }
            for y in [z0, z1].into_iter().flatten() {
                for px in 0..width {
                    blend_map_pixel(&mut rgba, width, px, y, overlay.color);
                }
            }
        }
    }

    if options.grid {
        let grid_color = [236u8, 240, 246, 42];
        let first_x = (bounds.min_x / MAP_GRID_SPACING_M).ceil() as i64;
        let last_x = (bounds.max_x / MAP_GRID_SPACING_M).floor() as i64;
        if last_x >= first_x && last_x.saturating_sub(first_x) <= 65_536 {
            for cell in first_x..=last_x {
                let world_x = cell as f32 * MAP_GRID_SPACING_M;
                let raw = ((world_x - bounds.min_x) / pixel_w).round();
                if raw.is_finite() && raw >= 0.0 && raw < width as f32 {
                    let px = raw as usize;
                    for py in 0..height {
                        blend_map_pixel(&mut rgba, width, px, py, grid_color);
                    }
                }
            }
        }
        let first_z = (bounds.min_z / MAP_GRID_SPACING_M).ceil() as i64;
        let last_z = (bounds.max_z / MAP_GRID_SPACING_M).floor() as i64;
        if last_z >= first_z && last_z.saturating_sub(first_z) <= 65_536 {
            for cell in first_z..=last_z {
                let world_z = cell as f32 * MAP_GRID_SPACING_M;
                let raw = ((world_z - bounds.min_z) / pixel_h).round();
                if raw.is_finite() && raw >= 0.0 && raw < height as f32 {
                    let py = raw as usize;
                    for px in 0..width {
                        blend_map_pixel(&mut rgba, width, px, py, grid_color);
                    }
                }
            }
        }
    }

    if options.roads && !roads.is_empty() {
        for road in roads {
            if road.points.len() < 2
                || !road.width_m.is_finite()
                || road.width_m <= 0.0
                || road.color[3] == 0
            {
                continue;
            }
            let half_width = road.width_m * 0.5;
            let half_width_sq = half_width * half_width;
            for pair in road.points.windows(2) {
                let a = pair[0];
                let b = pair[1];
                if !a[0].is_finite()
                    || !a[1].is_finite()
                    || !b[0].is_finite()
                    || !b[1].is_finite()
                {
                    continue;
                }
                let min_world_x = a[0].min(b[0]) - half_width;
                let max_world_x = a[0].max(b[0]) + half_width;
                let min_world_z = a[1].min(b[1]) - half_width;
                let max_world_z = a[1].max(b[1]) + half_width;
                if max_world_x < bounds.min_x
                    || min_world_x > bounds.max_x
                    || max_world_z < bounds.min_z
                    || min_world_z > bounds.max_z
                {
                    continue;
                }
                let x0 = (((min_world_x - bounds.min_x) / pixel_w).floor() as i64)
                    .clamp(0, width as i64 - 1) as usize;
                let x1 = (((max_world_x - bounds.min_x) / pixel_w).ceil() as i64)
                    .clamp(0, width as i64 - 1) as usize;
                let y0 = (((min_world_z - bounds.min_z) / pixel_h).floor() as i64)
                    .clamp(0, height as i64 - 1) as usize;
                let y1 = (((max_world_z - bounds.min_z) / pixel_h).ceil() as i64)
                    .clamp(0, height as i64 - 1) as usize;
                for py in y0..=y1 {
                    let z = bounds.min_z + (py as f32 + 0.5) * pixel_h;
                    for px in x0..=x1 {
                        let x = bounds.min_x + (px as f32 + 0.5) * pixel_w;
                        if point_segment_distance_sq(x, z, a, b) <= half_width_sq {
                            blend_map_pixel(&mut rgba, width, px, py, road.color);
                        }
                    }
                }
            }
        }
    }

    let hash = fnv1a_64(&rgba);
    let encoded_png = encode_png(options.width, options.height, &rgba)?;
    Ok(TerrainMapImage {
        width: options.width,
        height: options.height,
        rgba,
        min_height_m,
        max_height_m,
        covered,
        missing,
        hash,
        encoded_png,
    })
}

fn map_layer_color(
    layer_index: Option<usize>,
    region: Option<Uuid>,
    manifest_layers: &[[u8; 4]],
    region_layers: &BTreeMap<Uuid, Vec<[u8; 4]>>,
) -> [u8; 3] {
    let Some(index) = layer_index else {
        return FALLBACK_LAYER_PALETTE[0];
    };
    let region_color = region
        .and_then(|uuid| region_layers.get(&uuid))
        .and_then(|layers| layers.get(index));
    let manifest_color = manifest_layers.get(index);
    let preview = region_color
        .filter(|color| color[3] > 0)
        .or_else(|| manifest_color.filter(|color| color[3] > 0));
    match preview {
        Some(color) => [color[0], color[1], color[2]],
        None => FALLBACK_LAYER_PALETTE[index % FALLBACK_LAYER_PALETTE.len()],
    }
}

fn map_edge_pixel(world: f32, origin: f32, pixel_size: f32, limit: usize) -> Option<usize> {
    if limit == 0 || !world.is_finite() || !pixel_size.is_finite() || pixel_size <= 0.0 {
        return None;
    }
    let raw = ((world - origin) / pixel_size).round();
    if !raw.is_finite() {
        return None;
    }
    Some(raw.clamp(0.0, limit.saturating_sub(1) as f32) as usize)
}

fn blend_map_pixel(rgba: &mut [u8], width: usize, x: usize, y: usize, color: [u8; 4]) {
    if color[3] == 0 {
        return;
    }
    let offset = (y * width + x) * 4;
    if offset + 3 >= rgba.len() {
        return;
    }
    if color[3] == 255 {
        rgba[offset] = color[0];
        rgba[offset + 1] = color[1];
        rgba[offset + 2] = color[2];
        rgba[offset + 3] = 255;
        return;
    }
    let alpha = color[3] as f32 / 255.0;
    for channel in 0..3 {
        let destination = rgba[offset + channel] as f32;
        let blended = destination * (1.0 - alpha) + color[channel] as f32 * alpha;
        rgba[offset + channel] = blended.round().clamp(0.0, 255.0) as u8;
    }
    rgba[offset + 3] = 255;
}

fn point_segment_distance_sq(px: f32, pz: f32, a: [f32; 2], b: [f32; 2]) -> f32 {
    let abx = b[0] - a[0];
    let abz = b[1] - a[1];
    let length_sq = abx * abx + abz * abz;
    if length_sq <= 1.0e-12 {
        let dx = px - a[0];
        let dz = pz - a[1];
        return dx * dx + dz * dz;
    }
    let t = (((px - a[0]) * abx + (pz - a[1]) * abz) / length_sq).clamp(0.0, 1.0);
    let closest_x = a[0] + abx * t;
    let closest_z = a[1] + abz * t;
    let dx = px - closest_x;
    let dz = pz - closest_z;
    dx * dx + dz * dz
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let image = image::RgbaImage::from_raw(width, height, rgba.to_vec())
        .ok_or_else(|| "Terrain map RGBA buffer does not match its dimensions.".to_string())?;
    let mut cursor = Cursor::new(Vec::new());
    image
        .write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|error| format!("Cannot encode terrain map PNG: {error}"))?;
    Ok(cursor.into_inner())
}
