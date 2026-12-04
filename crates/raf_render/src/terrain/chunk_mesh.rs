//! Builds one terrain chunk mesh from a streamed height page.
//!
//! The visible surface uses interior samples only. Normals come from the full
//! page grid so the one-sample halo shared by neighboring chunks produces
//! matching edge normals. Four downward skirts cover cracks between chunks
//! with different LOD levels.
//!
//! Two optional surface features stay inside the same chunk mesh so a visible
//! chunk is still one draw:
//!
//! * Per-vertex RGBA layer weights from the `RTW1` page. The renderer samples
//!   up to four base-color layer textures; the CPU recovery path blends the
//!   layer preview colors and documents the approximation.
//! * Road ribbons built from the node's `RoadComponent` splines. Heights come
//!   from the page, which already contains the carve, so the ribbon never
//!   re-carves the surface.

use std::fmt;

use glam::Vec3;
use raf_assets::terrain::{TerrainHeightPage, TerrainLayerPage};
use raf_core::terrain::{TerrainBounds, TerrainLayerDef, RoadPath, TERRAIN_MAX_LOD};

use crate::api_graphic_basic::mesh::{BasicMesh, BasicVertex};
use crate::texture::srgb_to_linear;

use super::frame::{TerrainAsset, TerrainRoad};

/// Smallest downward skirt drop, in meters.
pub const TERRAIN_SKIRT_MIN_DROP_M: f32 = 1.0;
/// Fraction of the local vertex height added to the skirt drop.
pub const TERRAIN_SKIRT_HEIGHT_FRACTION: f32 = 0.01;
/// Neutral preview color used when a terrain asset declares no layers.
pub const TERRAIN_DEFAULT_PREVIEW_COLOR: [u8; 4] = [150, 150, 150, 255];
/// Highest number of base-color layer textures a chunk can address.
pub const TERRAIN_MAX_LAYER_TEXTURES: usize = 4;
/// Highest number of road quads one chunk may add to its mesh.
///
/// The stable slot capacities are sized with this budget. Additional quads are
/// skipped deterministically and reported as a frame warning.
pub const TERRAIN_MAX_ROAD_QUADS_PER_CHUNK: usize = 128;
/// Arc-length distance represented by one road UV tile, in meters.
pub const TERRAIN_ROAD_UV_TILE_M: f32 = 8.0;
/// Paved road surface color used when the component carries none.
pub const TERRAIN_ROAD_SURFACE_COLOR: [u8; 4] = [58, 58, 62, 255];
/// Shoulder color blended outside the paved width.
pub const TERRAIN_ROAD_SHOULDER_COLOR: [u8; 4] = [96, 90, 78, 255];
/// Lift applied to road vertices to avoid z-fighting with the carved ground.
pub const TERRAIN_ROAD_SURFACE_LIFT_M: f32 = 0.03;

/// Terrain chunk mesh construction error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerrainMeshError {
    Invalid(String),
}

impl fmt::Display for TerrainMeshError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => write!(formatter, "Invalid terrain chunk mesh: {message}"),
        }
    }
}

impl std::error::Error for TerrainMeshError {}

/// A rendered chunk mesh plus its local-space AABB, skirt vertices included.
#[derive(Debug, Clone)]
pub struct TerrainChunkMesh {
    pub mesh: BasicMesh,
    pub local_bounds: TerrainBounds,
    /// True when every vertex carries a normalized four-channel layer weight.
    pub has_layer_weights: bool,
    /// Road quads appended to the mesh after the terrain surface.
    pub road_quads: u32,
    /// Deterministic construction warnings, one per handled limitation.
    pub warnings: Vec<String>,
}

impl TerrainChunkMesh {
    pub fn triangle_count(&self) -> u32 {
        (self.mesh.indices.len() / 3).min(u32::MAX as usize) as u32
    }
}

/// Fixed geometry capacity for one chunk of `lod` at `cells` per edge.
///
/// The surface and skirt counts mirror the mesh builder exactly; the road
/// allowance is the bounded per-chunk worst case. Stable slot tables reserve
/// this capacity for every LOD slot.
pub fn chunk_capacity(cells: usize, lod: u8) -> Option<(u32, u32)> {
    if lod > TERRAIN_MAX_LOD || lod >= usize::BITS as u8 {
        return None;
    }
    let divisor = 1usize << lod;
    if cells < divisor || cells % divisor != 0 {
        return None;
    }
    let edge = cells / divisor;
    let samples = edge + 1;
    let vertices = samples
        .saturating_mul(samples)
        .saturating_add(samples.saturating_mul(4))
        .saturating_add(TERRAIN_MAX_ROAD_QUADS_PER_CHUNK * 4);
    let indices = edge
        .saturating_mul(edge)
        .saturating_mul(6)
        .saturating_add(edge.saturating_mul(24))
        .saturating_add(TERRAIN_MAX_ROAD_QUADS_PER_CHUNK * 6);
    Some((
        vertices.min(u32::MAX as usize) as u32,
        indices.min(u32::MAX as usize) as u32,
    ))
}

/// Build the mesh for one height page.
///
/// `page.lod` selects the page footprint: interior samples are
/// `(cells >> lod) + 1` at `height_resolution * 2^lod` spacing. The page
/// must have been produced by the same terrain asset; the frame builder
/// validates that relationship before calling this function.
pub fn build_chunk_mesh(
    asset: &TerrainAsset,
    page: &TerrainHeightPage,
    layer_page: Option<&TerrainLayerPage>,
) -> Result<TerrainChunkMesh, TerrainMeshError> {
    if page.lod > TERRAIN_MAX_LOD {
        return Err(TerrainMeshError::Invalid(format!(
            "lod {} exceeds the supported maximum {TERRAIN_MAX_LOD}",
            page.lod
        )));
    }
    let samples = page.samples as usize;
    let halo = page.halo as usize;
    let grid = page.grid();
    if samples < 2 || grid != samples + halo * 2 || page.heights.len() != grid * grid {
        return Err(TerrainMeshError::Invalid(
            "page grid does not match its sample and halo counts".to_string(),
        ));
    }
    if !page.step_m.is_finite()
        || page.step_m <= 0.0
        || !page.origin_x.is_finite()
        || !page.origin_z.is_finite()
    {
        return Err(TerrainMeshError::Invalid(
            "page origin or step is not finite".to_string(),
        ));
    }
    if !asset.origin[0].is_finite() || !asset.origin[1].is_finite() {
        return Err(TerrainMeshError::Invalid(
            "terrain origin is not finite".to_string(),
        ));
    }

    let compatible_layers = layer_page.filter(|layers| {
        layers.chunk == page.chunk
            && layers.lod == page.lod
            && layers.samples == page.samples
            && layers.halo == page.halo
            && layers.grid() == grid
            && (layers.step_m - page.step_m).abs() <= 1e-4
            && layers.layer_count as usize > 0
    });
    let tiling = asset
        .layers
        .first()
        .map(|layer| layer.tiling)
        .filter(|tiling| tiling.is_finite() && *tiling > 0.0)
        .unwrap_or(1.0);
    // One weight channel per layer. Assets above the shader's four-texture
    // bound keep the vertex-color preview blend instead of dropping layers.
    let layer_channels = (1..=TERRAIN_MAX_LAYER_TEXTURES)
        .contains(&asset.layers.len())
        .then_some(asset.layers.len());
    let weight_pages = compatible_layers.filter(|_| layer_channels.is_some());

    let local_x0 = page.origin_x - asset.origin[0] + halo as f32 * page.step_m;
    let local_z0 = page.origin_z - asset.origin[1] + halo as f32 * page.step_m;
    let vertex_count = samples * samples;
    let mut vertices = Vec::with_capacity(vertex_count + samples * 4);
    let mut colors = Vec::with_capacity(vertex_count + samples * 4);
    let mut weights = Vec::with_capacity(vertex_count + samples * 4);

    for iz in 0..samples {
        for ix in 0..samples {
            let height_m = page.interior_height_m(ix, iz).ok_or_else(|| {
                TerrainMeshError::Invalid("page is missing an interior height sample".to_string())
            })?;
            let normal = gradient_normal(page, ix, iz)?;
            let local_x = local_x0 + ix as f32 * page.step_m;
            let local_z = local_z0 + iz as f32 * page.step_m;
            let color = vertex_color(weight_pages, ix, iz, &asset.layers);
            // Terrain layer UVs are world/scene-local meters. The shader
            // divides by each layer's tiling, so one mesh serves every layer
            // set instead of one mesh variant per tiling.
            vertices.push(BasicVertex {
                position: Vec3::new(local_x, height_m, local_z),
                normal: Vec3::from_array(normal),
                uv: [local_x, local_z],
                uv1: [local_x / tiling, local_z / tiling],
            });
            colors.push(color);
            weights.push(vertex_weights(
                weight_pages,
                ix,
                iz,
                layer_channels.unwrap_or(0),
            ));
        }
    }

    let cells = samples - 1;
    let mut indices = Vec::with_capacity(cells * cells * 6 + cells * 4 * 6);
    for z in 0..cells {
        for x in 0..cells {
            let p00 = (z * samples + x) as u32;
            let p10 = p00 + 1;
            let p01 = p00 + samples as u32;
            let p11 = p01 + 1;
            // Fixed diagonal p00-p11, counter-clockwise from +Y.
            indices.extend_from_slice(&[p00, p11, p10, p00, p01, p11]);
        }
    }

    let south: Vec<u32> = (0..samples).map(|x| x as u32).collect();
    let north: Vec<u32> = (0..samples)
        .map(|x| (cells * samples + x) as u32)
        .collect();
    let west: Vec<u32> = (0..samples).map(|z| (z * samples) as u32).collect();
    let east: Vec<u32> = (0..samples)
        .map(|z| (z * samples + cells) as u32)
        .collect();
    append_skirt(
        &mut vertices,
        &mut colors,
        &mut weights,
        &mut indices,
        &south,
        [0.0, 0.0, -1.0],
        true,
    );
    append_skirt(
        &mut vertices,
        &mut colors,
        &mut weights,
        &mut indices,
        &north,
        [0.0, 0.0, 1.0],
        false,
    );
    append_skirt(
        &mut vertices,
        &mut colors,
        &mut weights,
        &mut indices,
        &west,
        [-1.0, 0.0, 0.0],
        false,
    );
    append_skirt(
        &mut vertices,
        &mut colors,
        &mut weights,
        &mut indices,
        &east,
        [1.0, 0.0, 0.0],
        true,
    );

    let mut warnings = Vec::new();
    let road_quads = append_road_ribbons(
        &mut vertices,
        &mut colors,
        &mut weights,
        &mut indices,
        page,
        &asset.roads,
        local_x0,
        local_z0,
        &mut warnings,
    );

    let local_bounds = bounds_of(&vertices)?;
    // Unpainted pages still carry the default base-layer weight at each vertex.
    let has_layer_weights = weight_pages.is_some() || asset.supports_layer_textures();
    let mut mesh = BasicMesh::new_with_colors(vertices, indices, colors);
    if has_layer_weights {
        mesh = mesh.with_layer_weights(weights);
    }
    Ok(TerrainChunkMesh {
        mesh,
        local_bounds,
        has_layer_weights,
        road_quads,
        warnings,
    })
}

/// Bilinear height of an interior sample position, in local page meters.
fn sample_height_m(page: &TerrainHeightPage, local_x: f32, local_z: f32) -> f32 {
    let step = page.step_m.max(1e-6);
    let origin_x = page.origin_x + page.halo as f32 * step;
    let origin_z = page.origin_z + page.halo as f32 * step;
    let last = page.samples.saturating_sub(1) as f32;
    let fx = ((local_x - origin_x) / step).clamp(0.0, last);
    let fz = ((local_z - origin_z) / step).clamp(0.0, last);
    let x0 = fx.floor() as usize;
    let z0 = fz.floor() as usize;
    let x1 = (x0 + 1).min(last as usize);
    let z1 = (z0 + 1).min(last as usize);
    let tx = fx - x0 as f32;
    let tz = fz - z0 as f32;
    let height = |ix: usize, iz: usize| page.interior_height_m(ix, iz).unwrap_or(0.0);
    let top = height(x0, z0) + (height(x1, z0) - height(x0, z0)) * tx;
    let bottom = height(x0, z1) + (height(x1, z1) - height(x0, z1)) * tx;
    top + (bottom - top) * tz
}

/// Append paved road strips and their shoulders for this chunk.
#[allow(clippy::too_many_arguments)]
fn append_road_ribbons(
    vertices: &mut Vec<BasicVertex>,
    colors: &mut Vec<[f32; 4]>,
    weights: &mut Vec<[f32; 4]>,
    indices: &mut Vec<u32>,
    page: &TerrainHeightPage,
    roads: &[TerrainRoad],
    local_x0: f32,
    local_z0: f32,
    warnings: &mut Vec<String>,
) -> u32 {
    if roads.is_empty() {
        return 0;
    }
    let chunk_max_x = local_x0 + (page.samples.saturating_sub(1)) as f32 * page.step_m;
    let chunk_max_z = local_z0 + (page.samples.saturating_sub(1)) as f32 * page.step_m;
    let mut quads = 0u32;
    let mut skipped = 0usize;
    let mut overflowed = false;
    for (road_index, road) in roads.iter().enumerate() {
        let road_bounds = road.bounds();
        if road_bounds[2] < local_x0
            || road_bounds[0] > chunk_max_x
            || road_bounds[3] < local_z0
            || road_bounds[1] > chunk_max_z
        {
            continue;
        }
        let spline = road.path.spline();
        let half_width = spline.width_m * 0.5;
        let shoulder = spline.shoulder_m.max(0.0);
        let margin = half_width + shoulder + 1.0;
        let samples = road.path.table().samples();
        let per_segment = 1 + usize::from(shoulder > 1e-3) * 2;
        for segment in samples.windows(2) {
            if quads as usize + per_segment > TERRAIN_MAX_ROAD_QUADS_PER_CHUNK {
                overflowed = true;
                break;
            }
            let [a, b] = [segment[0], segment[1]];
            let min_x = a.position[0].min(b.position[0]) - margin;
            let max_x = a.position[0].max(b.position[0]) + margin;
            let min_z = a.position[1].min(b.position[1]) - margin;
            let max_z = a.position[1].max(b.position[1]) + margin;
            if max_x < local_x0 || min_x > chunk_max_x || max_z < local_z0 || min_z > chunk_max_z {
                continue;
            }
            let center = [
                (a.position[0] + b.position[0]) * 0.5,
                (a.position[1] + b.position[1]) * 0.5,
            ];
            // One chunk owns each road segment so neighboring chunks never
            // draw the same quad twice.
            if center[0] < local_x0
                || center[0] > chunk_max_x
                || center[1] < local_z0
                || center[1] > chunk_max_z
            {
                continue;
            }
            // Interior junction quads belong to the road that wins the carve
            // (higher priority, then the earlier road for equal priorities).
            // Skipping the loser's quads keeps one surface per overlap instead
            // of z-fighting two ribbons. Only the losing side is skipped, so an
            // equal-priority crossing still has a continuous surface.
            let other_wins = |other_index: usize, other: &TerrainRoad| {
                if other_index == road_index {
                    return false;
                }
                let other_priority = other.path.spline().priority;
                let priority = spline.priority;
                if other_priority < priority
                    || (other_priority == priority && other_index > road_index)
                {
                    return false;
                }
                let bounds = other.bounds();
                if center[0] < bounds[0]
                    || center[0] > bounds[2]
                    || center[1] < bounds[1]
                    || center[1] > bounds[3]
                {
                    return false;
                }
                other
                    .path
                    .carve_at(center[0], center[1])
                    .is_some_and(|carve| carve.weight > 0.0)
            };
            if roads
                .iter()
                .enumerate()
                .any(|(other_index, other)| other_wins(other_index, other))
            {
                skipped += 1;
                continue;
            }
            let tangent = [b.position[0] - a.position[0], b.position[1] - a.position[1]];
            let length = (tangent[0] * tangent[0] + tangent[1] * tangent[1]).sqrt();
            if length <= 1e-4 {
                continue;
            }
            let tangent = [tangent[0] / length, tangent[1] / length];
            let side = [-tangent[1], tangent[0]];
            let lift = TERRAIN_ROAD_SURFACE_LIFT_M;
            let corner = |position: [f32; 2], offset: f32, color: [u8; 4]| {
                let x = position[0] + side[0] * offset;
                let z = position[1] + side[1] * offset;
                let height = sample_height_m(page, x, z) + lift;
                (
                    BasicVertex {
                        position: Vec3::new(x, height, z),
                        normal: Vec3::Y,
                        uv: [0.0, 0.0],
                        uv1: [0.0, 0.0],
                    },
                    preview_color(color),
                )
            };
            // One quad with a guaranteed left-to-right vertex order. Offsets
            // are sorted so the winding stays counter-clockwise from +Y on
            // both sides of the centerline.
            let quad = |vertices: &mut Vec<BasicVertex>,
                        colors: &mut Vec<[f32; 4]>,
                        weights: &mut Vec<[f32; 4]>,
                        indices: &mut Vec<u32>,
                        inner: f32,
                        outer: f32,
                        color: [u8; 4],
                        u_inner: f32,
                        u_outer: f32| {
                let (left_offset, left_u, right_offset, right_u) = if inner <= outer {
                    (inner, u_inner, outer, u_outer)
                } else {
                    (outer, u_outer, inner, u_inner)
                };
                let (mut a_left, sampled) = corner(a.position, left_offset, color);
                let (mut a_right, _) = corner(a.position, right_offset, color);
                let (mut b_left, _) = corner(b.position, left_offset, color);
                let (mut b_right, _) = corner(b.position, right_offset, color);
                let v_a = a.distance_m / TERRAIN_ROAD_UV_TILE_M.max(0.01);
                let v_b = b.distance_m / TERRAIN_ROAD_UV_TILE_M.max(0.01);
                a_left.uv = [left_u, v_a];
                a_right.uv = [right_u, v_a];
                b_left.uv = [left_u, v_b];
                b_right.uv = [right_u, v_b];
                a_left.uv1 = a_left.uv;
                a_right.uv1 = a_right.uv;
                b_left.uv1 = b_left.uv;
                b_right.uv1 = b_right.uv;
                let first = vertices.len() as u32;
                for vertex in [a_left, a_right, b_left, b_right] {
                    vertices.push(vertex);
                    colors.push(sampled);
                    weights.push([0.0; 4]);
                }
                indices.extend_from_slice(&[
                    first,
                    first + 3,
                    first + 2,
                    first,
                    first + 1,
                    first + 3,
                ]);
            };
            if shoulder > 1e-3 {
                quad(
                    vertices,
                    colors,
                    weights,
                    indices,
                    -half_width,
                    -(half_width + shoulder),
                    TERRAIN_ROAD_SHOULDER_COLOR,
                    0.0,
                    -shoulder / spline.width_m.max(0.01),
                );
            }
            quad(
                vertices,
                colors,
                weights,
                indices,
                -half_width,
                half_width,
                road.surface_color,
                0.0,
                1.0,
            );
            if shoulder > 1e-3 {
                quad(
                    vertices,
                    colors,
                    weights,
                    indices,
                    half_width,
                    half_width + shoulder,
                    TERRAIN_ROAD_SHOULDER_COLOR,
                    1.0,
                    1.0 + shoulder / spline.width_m.max(0.01),
                );
            }
            quads = quads.saturating_add(per_segment as u32);
        }
        if overflowed {
            break;
        }
    }
    if skipped > 0 {
        warnings.push(format!(
            "{skipped} road junction quads were skipped in chunk ({}, {})",
            page.chunk.x, page.chunk.z
        ));
    }
    if overflowed {
        warnings.push(format!(
            "road geometry in chunk ({}, {}) exceeded the {} quad budget",
            page.chunk.x, page.chunk.z, TERRAIN_MAX_ROAD_QUADS_PER_CHUNK
        ));
    }
    quads
}

/// Gradient normal at an interior sample using the full page grid, including
/// the halo. Interior chunk borders therefore use central differences exactly
/// like the neighboring chunk's shared edge samples.
fn gradient_normal(
    page: &TerrainHeightPage,
    sample_x: usize,
    sample_z: usize,
) -> Result<[f32; 3], TerrainMeshError> {
    let halo = page.halo as usize;
    let grid = page.grid();
    let x = sample_x + halo;
    let z = sample_z + halo;
    let x0 = x.saturating_sub(1);
    let x1 = (x + 1).min(grid - 1);
    let z0 = z.saturating_sub(1);
    let z1 = (z + 1).min(grid - 1);
    let height = |ix: usize, iz: usize| {
        page.height_m_at(ix, iz).ok_or_else(|| {
            TerrainMeshError::Invalid("page is missing a halo height sample".to_string())
        })
    };
    let left = height(x0, z)?;
    let right = height(x1, z)?;
    let back = height(x, z0)?;
    let front = height(x, z1)?;
    let span_x = (x1 - x0) as f32 * page.step_m;
    let span_z = (z1 - z0) as f32 * page.step_m;
    let dx = if span_x > 0.0 {
        (right - left) / span_x
    } else {
        0.0
    };
    let dz = if span_z > 0.0 {
        (front - back) / span_z
    } else {
        0.0
    };
    let normal = Vec3::new(-dx, 1.0, -dz).normalize_or_zero();
    Ok(normal.to_array())
}

/// Append the lowered duplicate vertices and wall indices for one chunk edge.
fn append_skirt(
    vertices: &mut Vec<BasicVertex>,
    colors: &mut Vec<[f32; 4]>,
    weights: &mut Vec<[f32; 4]>,
    indices: &mut Vec<u32>,
    top_indices: &[u32],
    normal: [f32; 3],
    forward: bool,
) {
    let first_bottom = vertices.len() as u32;
    for top_index in top_indices {
        let top = vertices[*top_index as usize];
        let drop = (top.position.y.abs() * TERRAIN_SKIRT_HEIGHT_FRACTION)
            .max(TERRAIN_SKIRT_MIN_DROP_M);
        vertices.push(BasicVertex {
            position: Vec3::new(top.position.x, top.position.y - drop, top.position.z),
            normal: Vec3::from_array(normal),
            uv: top.uv,
            uv1: top.uv1,
        });
        let color = colors[*top_index as usize];
        colors.push(color);
        let weight = weights[*top_index as usize];
        weights.push(weight);
    }
    for segment in 0..top_indices.len().saturating_sub(1) {
        let t0 = top_indices[segment];
        let t1 = top_indices[segment + 1];
        let b0 = first_bottom + segment as u32;
        let b1 = b0 + 1;
        if forward {
            indices.extend_from_slice(&[t0, t1, b0, t1, b1, b0]);
        } else {
            indices.extend_from_slice(&[t0, b0, t1, t1, b0, b1]);
        }
    }
}

/// Blend layer preview colors for one sample. All-zero or missing weights
/// fall back to the first (default) layer.
///
/// This is the documented CPU/fallback approximation: a flat blend of the
/// authored preview colors, not a sample of the layer's base-color texture.
/// The GPU material path replaces it with the weighted texture blend and the
/// CPU material rasterizer uses the same four textures when they are bound.
fn vertex_color(
    layer_page: Option<&TerrainLayerPage>,
    sample_x: usize,
    sample_z: usize,
    layers: &[TerrainLayerDef],
) -> [f32; 4] {
    let raw = layer_page.and_then(|page| {
        let halo = page.halo as usize;
        page.raw_weights_at(sample_x + halo, sample_z + halo)
    });
    let mut blended = [0.0f32; 4];
    let mut total = 0.0f32;
    if let Some(raw) = raw {
        for (index, weight) in raw.iter().enumerate() {
            let weight = *weight as f32;
            if weight <= 0.0 {
                continue;
            }
            let Some(layer) = layers.get(index) else {
                continue;
            };
            let color = preview_color(layer.preview_color);
            for channel in 0..4 {
                blended[channel] += color[channel] * weight;
            }
            total += weight;
        }
    }
    if total > 1e-6 {
        for channel in &mut blended {
            *channel /= total;
        }
        blended
    } else {
        layers
            .first()
            .map(|layer| preview_color(layer.preview_color))
            .unwrap_or_else(|| preview_color(TERRAIN_DEFAULT_PREVIEW_COLOR))
    }
}

/// Normalized four-channel weights for one sample.
///
/// Channel `i` addresses layer `i`. Layers outside the four-channel bound
/// never reach this function because the caller keeps the preview-color path
/// for those assets.
fn vertex_weights(
    layer_page: Option<&TerrainLayerPage>,
    sample_x: usize,
    sample_z: usize,
    layer_count: usize,
) -> [f32; 4] {
    let mut weights = [0.0f32; 4];
    if layer_count == 0 {
        return weights;
    }
    weights[0] = 1.0;
    let Some(raw) = layer_page.and_then(|page| {
        let halo = page.halo as usize;
        page.raw_weights_at(sample_x + halo, sample_z + halo)
    }) else {
        return weights;
    };
    let mut total = 0.0f32;
    for (index, weight) in raw.iter().take(weights.len()).enumerate() {
        let weight = *weight as f32;
        if weight > 0.0 {
            weights[index] = weight;
            total += weight;
        }
    }
    if total > 1e-6 {
        for weight in &mut weights {
            *weight /= total;
        }
        weights
    } else {
        [1.0, 0.0, 0.0, 0.0]
    }
}

fn preview_color(color: [u8; 4]) -> [f32; 4] {
    [
        srgb_to_linear(color[0]),
        srgb_to_linear(color[1]),
        srgb_to_linear(color[2]),
        color[3] as f32 / 255.0,
    ]
}

fn bounds_of(vertices: &[BasicVertex]) -> Result<TerrainBounds, TerrainMeshError> {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for vertex in vertices {
        let position = vertex.position;
        if !position.is_finite() {
            return Err(TerrainMeshError::Invalid(
                "mesh contains a non-finite vertex".to_string(),
            ));
        }
        for axis in 0..3 {
            min[axis] = min[axis].min(position.to_array()[axis]);
            max[axis] = max[axis].max(position.to_array()[axis]);
        }
    }
    if !min.iter().all(|value| value.is_finite()) || !max.iter().all(|value| value.is_finite()) {
        return Err(TerrainMeshError::Invalid(
            "mesh has no finite bounds".to_string(),
        ));
    }
    Ok(TerrainBounds { min, max })
}

/// Number of road quads appended for one road path, used by diagnostics.
pub fn road_quad_budget_per_segment(path: &RoadPath) -> u32 {
    let shoulder = path.spline().shoulder_m > 1e-3;
    let per_segment = if shoulder { 3 } else { 1 };
    (path.table().samples().len().saturating_sub(1) as u32).saturating_mul(per_segment)
}
