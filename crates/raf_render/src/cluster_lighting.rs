//! Bounded CPU cluster grid for local point/spot light culling.
//!
//! The grid is camera-aligned: `x`/`y` are screen tiles and `z` is a
//! logarithmic view-depth slice. A cluster is culled against a conservative
//! world AABB built from its NDC corners, so a light sphere that touches the
//! AABB is kept even when the exact frustum wedge does not intersect it. This
//! over-inclusion is deliberate: the CPU path must never drop a light the GPU
//! path would keep.
//!
//! The same grid description and tables travel to the scene shader, which
//! selects the cell from the fragment depth with the identical
//! `[near, far, inv_log_ratio]` normalization. Spot lights are culled as
//! spheres of their authored range. The cone is only applied during shading; it
//! never shrinks the culling volume. Baked lights are excluded by the frame
//! collector before this module sees them.

use std::sync::Arc;

use glam::{Mat4, Vec3, Vec4};
use raf_agb::product::{ClusterGridUniform, ClusterLights, CLUSTER_INDEX_SENTINEL};

/// Hero lights are evaluated for every shaded sample.
pub const MAX_HERO_LIGHTS: usize = 16;
/// Hard bound for clustered candidate records in one frame (High tier).
pub const MAX_CLUSTER_CANDIDATES: usize = 112;
/// Hard bound for clustered lights assigned to one cluster.
pub const MAX_CLUSTER_LIGHTS_PER_CELL: usize = 12;
/// Hard bound for any supported cluster grid.
pub const MAX_CLUSTER_CELLS: usize = 13_824;

/// Cluster grid profile. Both profiles share the same camera-aligned layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClusterTier {
    /// 16 x 9 tiles, 16 depth slices, 0.5..128 m, 8 lights per cluster.
    Medium,
    /// 20 x 11 tiles, 24 depth slices, 0.5..256 m, 12 lights per cluster.
    High,
}
impl ClusterTier {
    pub const fn tiles(self) -> [u32; 2] {
        match self {
            Self::Medium => [16, 9],
            Self::High => [20, 11],
        }
    }

    pub const fn slices(self) -> u32 {
        match self {
            Self::Medium => 16,
            Self::High => 24,
        }
    }

    pub const fn max_per_cluster(self) -> u32 {
        match self {
            Self::Medium => 8,
            Self::High => 12,
        }
    }

    pub const fn candidate_budget(self) -> usize {
        match self {
            Self::Medium => 48,
            Self::High => MAX_CLUSTER_CANDIDATES,
        }
    }

    pub const fn depth_range(self) -> [f32; 2] {
        match self {
            Self::Medium => [0.5, 128.0],
            Self::High => [0.5, 256.0],
        }
    }

    pub const fn cells(self) -> usize {
        let [x, y] = self.tiles();
        x as usize * y as usize * self.slices() as usize
    }
}

/// Camera-aligned cluster grid description for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClusterGrid {
    pub tier: ClusterTier,
    pub tiles: [u32; 2],
    pub slices: u32,
    pub max_per_cluster: u32,
    pub depth_range: [f32; 2],
    pub view: Mat4,
    pub view_projection: Mat4,
    pub inverse_view_projection: Mat4,
    pub perspective: bool,
}

impl ClusterGrid {
    pub fn new(tier: ClusterTier, view: Mat4, projection: Mat4) -> Self {
        let tiles = tier.tiles();
        let slices = tier.slices();
        let [near, far] = tier.depth_range();
        let view_projection = projection * view;
        let inverse_view_projection = if view_projection.determinant().abs() > 1e-12 {
            view_projection.inverse()
        } else {
            Mat4::IDENTITY
        };
        Self {
            tier,
            tiles,
            slices,
            max_per_cluster: tier.max_per_cluster(),
            depth_range: [near, far],
            view,
            view_projection,
            inverse_view_projection,
            perspective: projection.w_axis.w.abs() <= 1e-6,
        }
    }

    pub const fn cells(&self) -> usize {
        self.tiles[0] as usize * self.tiles[1] as usize * self.slices as usize
    }

    /// `far / near`, the base of the logarithmic depth profile.
    pub fn log_ratio(&self) -> f32 {
        let [near, far] = self.depth_range;
        (far / near.max(f32::EPSILON)).max(1.0 + f32::EPSILON)
    }

    /// `1 / ln(far / near)`. Shared with the scene shader so both paths map a
    /// view depth to the same slice.
    pub fn inv_log_ratio(&self) -> f32 {
        1.0 / self.log_ratio().ln()
    }

    pub fn slice_for_depth(&self, depth: f32) -> u32 {
        let near = self.depth_range[0].max(f32::EPSILON);
        let t = ((depth.max(near) / near).ln() * self.inv_log_ratio()).clamp(0.0, 1.0);
        ((t * self.slices as f32).floor() as u32).min(self.slices - 1)
    }

    /// Grid parameters as the frame uniform and the shader see them.
    pub fn uniform(&self) -> ClusterGridUniform {
        ClusterGridUniform {
            tiles: [self.tiles[0], self.tiles[1], self.slices],
            near: self.depth_range[0],
            far: self.depth_range[1],
            inv_log_ratio: self.inv_log_ratio(),
            max_per_cluster: self.max_per_cluster,
            cluster_count: self.cells() as u32,
        }
    }

    /// Cluster index for a world position. Positions behind the camera or with
    /// a non-finite projection keep only the hero lights.
    ///
    /// Vertices of a visible triangle can sit outside the NDC rectangle after
    /// clipping; their tile coordinate is clamped to the nearest edge. That is
    /// a conservative per-vertex approximation, never a wider culling volume.
    pub fn cluster_index_at(&self, world: Vec3) -> Option<usize> {
        if !world.is_finite() {
            return None;
        }
        let view_position = self.view.transform_point3(world);
        if !view_position.is_finite() {
            return None;
        }
        let depth = -view_position.z;
        if !depth.is_finite() || depth <= 0.0 {
            return None;
        }
        let clip = self.view_projection * world.extend(1.0);
        if !clip.is_finite() || clip.w <= 1e-6 {
            return None;
        }
        let ndc_x = clip.x / clip.w;
        let ndc_y = clip.y / clip.w;
        if !ndc_x.is_finite() || !ndc_y.is_finite() {
            return None;
        }
        let [tiles_x, tiles_y] = self.tiles;
        let tile_x = tile_from_ndc(ndc_x, tiles_x);
        let tile_y = tile_from_ndc(ndc_y, tiles_y);
        let slice = self.slice_for_depth(depth.clamp(self.depth_range[0], self.depth_range[1]));
        Some(
            (slice as usize * tiles_y as usize + tile_y as usize) * tiles_x as usize
                + tile_x as usize,
        )
    }

    /// Conservative world AABB of one cluster, or `None` for a degenerate
    /// intersection matrix or an invalid index.
    pub fn cluster_bounds(&self, index: usize) -> Option<(Vec3, Vec3)> {
        if index >= self.cells() {
            return None;
        }
        let [tiles_x, tiles_y] = self.tiles;
        let tile_x = index % tiles_x as usize;
        let tile_y = (index / tiles_x as usize) % tiles_y as usize;
        let slice = index / (tiles_x as usize * tiles_y as usize);

        let x0 = -1.0 + 2.0 * tile_x as f32 / tiles_x as f32;
        let x1 = -1.0 + 2.0 * (tile_x + 1) as f32 / tiles_x as f32;
        let y0 = -1.0 + 2.0 * tile_y as f32 / tiles_y as f32;
        let y1 = -1.0 + 2.0 * (tile_y + 1) as f32 / tiles_y as f32;

        let [near, _far] = self.depth_range;
        let t0 = slice as f32 / self.slices as f32;
        let t1 = (slice + 1) as f32 / self.slices as f32;
        let ratio = self.log_ratio();
        let depth0 = near * ratio.powf(t0);
        let depth1 = near * ratio.powf(t1);
        let z0 = ndc_depth(self.view_projection, depth0);
        let z1 = ndc_depth(self.view_projection, depth1);

        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for x in [x0, x1] {
            for y in [y0, y1] {
                for z in [z0, z1] {
                    let corner = self.inverse_view_projection * Vec4::new(x, y, z, 1.0);
                    if !corner.is_finite() || corner.w.abs() <= 1e-6 {
                        return None;
                    }
                    let world = corner.truncate() / corner.w;
                    min = min.min(world);
                    max = max.max(world);
                }
            }
        }
        if !min.is_finite() || !max.is_finite() || min.cmpgt(max).any() {
            return None;
        }
        Some((min, max))
    }
}

/// One clustered light record in the same four-vec4 layout used by the hero
/// table: `[position.xyz, range]`, `[color.rgb, intensity]`,
/// `[direction.xyz, kind]` and `[inner_cos, outer_cos, falloff, 0]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClusterCandidate {
    pub record: [[f32; 4]; 4],
    pub center: Vec3,
    /// Conservative culling radius. Spot lights use their authored range.
    pub radius: f32,
}

/// Overflow and workload counters for the last cluster build.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClusterLightStats {
    /// Candidate records present in this frame.
    pub candidate_count: u32,
    /// Candidate records accepted by the tier budget.
    pub candidate_capacity: u32,
    /// Candidate records dropped because the tier budget was reached.
    pub candidate_overflow: u32,
    pub cluster_count: u32,
    pub clusters_with_lights: u32,
    /// Clusters whose candidate list exceeded `max_per_cluster`.
    pub overflow_clusters: u32,
    /// Candidate assignments dropped by the per-cluster top-N bound.
    pub dropped_assignments: u32,
    /// Largest number of lights stored in one cluster.
    pub max_assignments: u32,
}

/// CPU cluster payload carried by [`crate::entity_lights_frame::EntityLightFrame`].
///
/// `cluster_indices` is a fixed-stride table: cluster `i` owns
/// `cluster_indices[i * max_per_cluster ..][..cluster_counts[i]]`.
///
/// `gpu` is the same grid and tables in the frame-contract layout. The shader
/// reads only this bounded copy; sharing it through an `Arc` keeps a per-frame
/// uniform copy free of table duplication.
#[derive(Debug, Clone, Default)]
pub struct ClusterLightFrame {
    pub grid: Option<ClusterGrid>,
    pub lights: Vec<[[f32; 4]; 4]>,
    pub cluster_counts: Vec<u16>,
    pub cluster_indices: Vec<u16>,
    pub stats: ClusterLightStats,
    pub gpu: Arc<ClusterLights>,
}

impl ClusterLightFrame {
    pub fn is_empty(&self) -> bool {
        self.lights.is_empty()
    }

    pub fn counts_for(&self, cluster: usize) -> Option<&[u16]> {
        let grid = self.grid?;
        let max = grid.max_per_cluster as usize;
        let count = *self.cluster_counts.get(cluster)? as usize;
        let start = cluster.checked_mul(max)?;
        self.cluster_indices
            .get(start..start + count.min(max))
    }

    fn build(grid: ClusterGrid, candidates: &[ClusterCandidate]) -> Self {
        let budget = grid.tier.candidate_budget();
        let accepted = candidates.len().min(budget);
        let mut stats = ClusterLightStats {
            candidate_count: candidates.len().min(u32::MAX as usize) as u32,
            candidate_capacity: accepted as u32,
            candidate_overflow: candidates.len().saturating_sub(accepted) as u32,
            cluster_count: grid.cells() as u32,
            ..ClusterLightStats::default()
        };
        let cells = grid.cells();
        let max = grid.max_per_cluster as usize;
        let mut cluster_counts = vec![0u16; cells];
        let mut cluster_indices = vec![0u16; cells.saturating_mul(max)];
        let mut overflowed = vec![false; cells];
        // Cluster bounds are built lazily: a light range touches only a small
        // tile/slice window in the common case, so most of the grid never needs
        // an inverse view-projection pass.
        let mut bounds: Vec<Option<(Vec3, Vec3)>> = vec![None; cells];
        let mut bounds_ready = vec![false; cells];
        for (candidate_index, candidate) in candidates.iter().take(accepted).enumerate() {
            if !candidate.center.is_finite()
                || !candidate.radius.is_finite()
                || candidate.radius <= 0.0
                || candidate_index > u16::MAX as usize
            {
                continue;
            }
            let Some((x0, x1, y0, y1, z0, z1)) =
                light_cluster_ranges(&grid, candidate.center, candidate.radius)
            else {
                continue;
            };
            let [tiles_x, tiles_y] = grid.tiles;
            for z in z0..=z1 {
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        let cell =
                            (z as usize * tiles_y as usize + y as usize) * tiles_x as usize
                                + x as usize;
                        if !bounds_ready[cell] {
                            bounds_ready[cell] = true;
                            bounds[cell] = grid.cluster_bounds(cell);
                        }
                        let Some((min, max_bounds)) = bounds[cell] else {
                            continue;
                        };
                        if !sphere_intersects_aabb(candidate.center, candidate.radius, min, max_bounds)
                        {
                            continue;
                        }
                        let count = cluster_counts[cell] as usize;
                        if count < max {
                            cluster_indices[cell * max + count] = candidate_index as u16;
                            cluster_counts[cell] = (count + 1) as u16;
                            if count + 1 > stats.max_assignments as usize {
                                stats.max_assignments = (count + 1) as u32;
                            }
                        } else {
                            if !overflowed[cell] {
                                overflowed[cell] = true;
                                stats.overflow_clusters = stats.overflow_clusters.saturating_add(1);
                            }
                            stats.dropped_assignments =
                                stats.dropped_assignments.saturating_add(1);
                        }
                    }
                }
            }
        }
        stats.clusters_with_lights = cluster_counts.iter().filter(|count| **count > 0).count() as u32;
        let lights: Vec<[[f32; 4]; 4]> = candidates
            .iter()
            .take(accepted)
            .map(|candidate| candidate.record)
            .collect();
        // GPU-bound copy: u32 tables with a fixed stride and the sentinel in
        // every slot past the cell count.
        let mut indices = Vec::with_capacity(cells.saturating_mul(max));
        for (cell, count) in cluster_counts.iter().enumerate() {
            let count = *count as usize;
            let start = cell.saturating_mul(max);
            for slot in 0..max {
                indices.push(if slot < count {
                    u32::from(cluster_indices[start + slot])
                } else {
                    CLUSTER_INDEX_SENTINEL
                });
            }
        }
        let gpu = Arc::new(ClusterLights {
            lights: lights.clone(),
            counts: cluster_counts.iter().map(|count| u32::from(*count)).collect(),
            indices,
            grid: Some(grid.uniform()),
        });
        Self {
            grid: Some(grid),
            lights,
            cluster_counts,
            cluster_indices,
            stats,
            gpu,
        }
    }
}

fn tile_from_ndc(ndc: f32, tiles: u32) -> u32 {
    (((ndc + 1.0) * 0.5 * tiles as f32).floor() as i64)
        .clamp(0, i64::from(tiles) - 1) as u32
}

fn ndc_depth(view_projection: Mat4, depth: f32) -> f32 {
    let clip = view_projection * Vec4::new(0.0, 0.0, -depth, 1.0);
    if clip.w.abs() <= f32::EPSILON {
        clip.z
    } else {
        clip.z / clip.w
    }
}

/// Conservative cluster index ranges for a light sphere. The returned ranges
/// are inclusive and may include clusters the exact AABB test later rejects.
fn light_cluster_ranges(
    grid: &ClusterGrid,
    center: Vec3,
    radius: f32,
) -> Option<(u32, u32, u32, u32, u32, u32)> {
    let [near, far] = grid.depth_range;
    let view_center = grid.view.transform_point3(center);
    if !view_center.is_finite() {
        return None;
    }
    let depth = -view_center.z;
    if !depth.is_finite() || depth + radius < near || depth - radius > far {
        return None;
    }
    let depth_min = (depth - radius).max(near);
    let depth_max = (depth + radius).min(far);
    let z0 = grid.slice_for_depth(depth_min);
    let z1 = grid.slice_for_depth(depth_max);

    let [tiles_x, tiles_y] = grid.tiles;
    let all_tiles = (0, tiles_x - 1, 0, tiles_y - 1);
    let (x0, x1, y0, y1) = if depth - radius <= near {
        // The sphere reaches the camera/near plane: it can touch any tile.
        all_tiles
    } else {
        let clip = grid.view_projection * center.extend(1.0);
        if !clip.is_finite() || clip.w <= 1e-6 {
            all_tiles
        } else {
            let ndc = glam::Vec2::new(clip.x / clip.w, clip.y / clip.w);
            if !ndc.is_finite() {
                return None;
            }
            let nearest = (depth - radius).max(near);
            let (radius_x, radius_y) = if grid.perspective {
                (
                    radius * grid.view_projection.x_axis.x.abs() / nearest,
                    radius * grid.view_projection.y_axis.y.abs() / nearest,
                )
            } else {
                (
                    radius * grid.view_projection.x_axis.x.abs(),
                    radius * grid.view_projection.y_axis.y.abs(),
                )
            };
            if !radius_x.is_finite() || !radius_y.is_finite() {
                return None;
            }
            let x_range = tile_range(ndc.x - radius_x, ndc.x + radius_x, tiles_x)?;
            let y_range = tile_range(ndc.y - radius_y, ndc.y + radius_y, tiles_y)?;
            (x_range.0, x_range.1, y_range.0, y_range.1)
        }
    };
    Some((x0, x1, y0, y1, z0, z1))
}

fn tile_range(min_ndc: f32, max_ndc: f32, tiles: u32) -> Option<(u32, u32)> {
    if max_ndc < -1.0 || min_ndc > 1.0 {
        return None;
    }
    let min = ((min_ndc.clamp(-1.0, 1.0) + 1.0) * 0.5 * tiles as f32).floor();
    let max = (((max_ndc.clamp(-1.0, 1.0) + 1.0) * 0.5 * tiles as f32).ceil() - 1.0)
        .max(0.0);
    Some((
        (min as i64).clamp(0, i64::from(tiles) - 1) as u32,
        (max as i64).clamp(0, i64::from(tiles) - 1) as u32,
    ))
}

fn sphere_intersects_aabb(center: Vec3, radius: f32, min: Vec3, max: Vec3) -> bool {
    let closest = center.clamp(min, max);
    closest.distance_squared(center) <= radius * radius
}

/// Build the cluster payload from already-ordered candidates.
///
/// Candidates must arrive in priority order (influence descending, UUID
/// ascending) so the per-cluster top-N cap keeps the most important lights
/// without a per-cell sort.
pub fn build_cluster_frame(
    tier: ClusterTier,
    view: Mat4,
    projection: Mat4,
    candidates: &[ClusterCandidate],
) -> ClusterLightFrame {
    ClusterLightFrame::build(ClusterGrid::new(tier, view, projection), candidates)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> (Mat4, Mat4) {
        let view = Mat4::look_at_rh(Vec3::new(0.0, 0.0, 4.0), Vec3::ZERO, Vec3::Y);
        let projection = Mat4::perspective_rh(60f32.to_radians(), 16.0 / 9.0, 0.1, 1000.0);
        (view, projection)
    }

    fn point_record(position: Vec3, range: f32, color: [f32; 4]) -> [[f32; 4]; 4] {
        [
            [position.x, position.y, position.z, range],
            color,
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 2.0, 0.0],
        ]
    }

    #[test]
    fn lighting_hero_contract_is_sixteen_lights() {
        assert_eq!(raf_agb::product::MAX_LOCAL_LIGHTS, 16);
        assert_eq!(raf_agb::product::LOCAL_LIGHT_VECS, 64);
        assert_eq!(std::mem::size_of::<raf_agb::RasterUniforms>(), 1232);
        // Every native executor derives its uniform size from `RasterUniforms`;
        // Direct3D 12 rounds the constant-buffer view to 256 bytes.
        assert_eq!(1232 % 16, 0);
        assert_eq!(((1232u64 + 255) / 256) * 256, 1280);
        // The browser executor packs the same layout and cluster bounds.
        assert_eq!(raf_agb::product::MAX_CLUSTER_LIGHTS, 112);
        assert_eq!(raf_agb::product::MAX_CLUSTER_CELLS, 13_824);
        assert_eq!(raf_agb::product::MAX_CLUSTER_LIGHTS_PER_CELL, 12);
        let browser = include_str!("../../raf_agb/web/backend.js");
        assert!(browser.contains("const CAMERA_BYTES = 1232;"));
        assert!(browser.contains("const CLUSTER_LIGHT_BYTES = 112 * 64;"));
        assert!(browser.contains("const CLUSTER_COUNT_BYTES = 13824 * 4;"));
        assert!(browser.contains("const CLUSTER_INDEX_BYTES = 13824 * 12 * 4;"));
    }

    #[test]
    fn tier_budgets_fit_the_hard_bounds() {
        for tier in [ClusterTier::Medium, ClusterTier::High] {
            assert!(tier.cells() <= MAX_CLUSTER_CELLS);
            assert!(tier.candidate_budget() <= MAX_CLUSTER_CANDIDATES);
            assert!(tier.max_per_cluster() as usize <= MAX_CLUSTER_LIGHTS_PER_CELL);
            let [near, far] = tier.depth_range();
            assert!(near > 0.0 && far > near);
        }
        assert_eq!(ClusterTier::Medium.cells(), 16 * 9 * 16);
        assert_eq!(ClusterTier::High.cells(), 20 * 11 * 24);
    }

    #[test]
    fn lighting_center_position_lands_in_the_expected_cluster() {
        let (view, projection) = camera();
        let grid = ClusterGrid::new(ClusterTier::High, view, projection);
        // Off the centre plane so the sample is not on a slice boundary.
        let sample = Vec3::new(0.0, 0.0, 1.0);
        let index = grid.cluster_index_at(sample).expect("sample is visible");
        let [tiles_x, tiles_y] = grid.tiles;
        assert_eq!(index % tiles_x as usize, tiles_x as usize / 2);
        assert_eq!((index / tiles_x as usize) % tiles_y as usize, tiles_y as usize / 2);
        assert_eq!(
            index / (tiles_x as usize * tiles_y as usize),
            grid.slice_for_depth(3.0) as usize
        );
        assert!(grid.slice_for_depth(3.0) > 0, "log slices keep near cells thin");
        assert!(grid.cluster_bounds(index).is_some());
    }

    #[test]
    fn lighting_cluster_slice_profile_is_logarithmic() {
        let (view, projection) = camera();
        for tier in [ClusterTier::Medium, ClusterTier::High] {
            let grid = ClusterGrid::new(tier, view, projection);
            let [near, far] = grid.depth_range;
            assert_eq!(grid.slice_for_depth(near), 0);
            assert_eq!(grid.slice_for_depth(far), grid.slices - 1);
            let mut previous = 0;
            for step in 0..=64 {
                let depth = near + (far - near) * step as f32 / 64.0;
                let slice = grid.slice_for_depth(depth);
                assert!(slice >= previous, "slices must not move backwards");
                assert!(slice < grid.slices);
                // Just inside every boundary still lands in that slice.
                if slice > 0 {
                    let lower = near * grid.log_ratio().powf(slice as f32 / grid.slices as f32);
                    assert_eq!(grid.slice_for_depth(lower * 1.01), slice);
                }
                previous = slice;
            }
            let expected = 1.0 / (far / near).ln();
            assert!((grid.inv_log_ratio() - expected).abs() <= 1e-6);
            let uniform = grid.uniform();
            assert_eq!(uniform.tiles, [grid.tiles[0], grid.tiles[1], grid.slices]);
            assert_eq!(uniform.near, near);
            assert_eq!(uniform.far, far);
            assert!((uniform.inv_log_ratio - expected).abs() <= 1e-6);
            assert_eq!(uniform.max_per_cluster, grid.max_per_cluster);
            assert_eq!(uniform.cluster_count as usize, grid.cells());
        }
    }

    #[test]
    fn lighting_cluster_payload_packs_sentinels_and_the_bound_grid() {
        let (view, projection) = camera();
        let candidates: Vec<_> = (0..3)
            .map(|index| ClusterCandidate {
                record: point_record(
                    Vec3::new(index as f32, 0.0, 0.0),
                    12.0,
                    [1.0, index as f32 / 4.0, 0.0, 1.0],
                ),
                center: Vec3::new(index as f32, 0.0, 0.0),
                radius: 12.0,
            })
            .collect();
        let frame = build_cluster_frame(ClusterTier::Medium, view, projection, &candidates);
        let grid = frame.grid.expect("clustered frame owns a grid");
        let max = grid.max_per_cluster as usize;
        let gpu = frame.gpu.as_ref();

        let uniform = grid.uniform();
        assert_eq!(gpu.grid, Some(uniform));
        assert_eq!(gpu.cluster_count(), grid.cells() as u32);
        assert_eq!(gpu.counts.len(), grid.cells());
        assert_eq!(gpu.indices.len(), grid.cells() * max);
        assert_eq!(gpu.lights, frame.lights);
        assert_eq!(gpu.light_bytes().len(), gpu.lights.len() * 4 * 16);
        assert_eq!(gpu.count_bytes().len(), grid.cells() * 4);
        assert_eq!(gpu.index_bytes().len(), grid.cells() * max * 4);
        for (cell, count) in frame.cluster_counts.iter().enumerate() {
            assert_eq!(gpu.counts[cell], u32::from(*count));
            for slot in 0..max {
                let index = gpu.indices[cell * max + slot];
                if slot < *count as usize {
                    assert!((index as usize) < gpu.lights.len());
                } else {
                    assert_eq!(index, CLUSTER_INDEX_SENTINEL);
                }
            }
        }
        gpu.validate().expect("GPU cluster payload is valid");

        // The shader dispatch table must reproduce the familiar uniform rows.
        let (rendered_grid, rendered_params) = gpu.grid_rows();
        assert_eq!(rendered_grid, [16., 9., 16., 0.5]);
        assert_eq!(rendered_params[0], 128.0);
        assert_eq!(rendered_params[2], max as f32);
        assert_eq!(rendered_params[3], grid.cells() as f32);
    }

    #[test]
    fn lighting_cluster_view_depth_uses_the_camera_axis() {
        let (view, projection) = camera();
        let eye = Vec3::new(0.0, 0.0, 4.0);
        let sample = Vec3::new(0.0, 0.0, 1.0);
        // The shader derives the camera axis from the projection rows.
        let m = (projection * view).to_cols_array_2d();
        let forward = Vec3::new(m[0][3], m[1][3], m[2][3]).normalize();
        assert!(((sample - eye).dot(forward) - 3.0).abs() < 1e-4);
        // Orthographic projections keep a constant w row and expose the axis
        // through the third row instead.
        let ortho = Mat4::orthographic_rh(-10.0, 10.0, -10.0, 10.0, 0.1, 1000.0);
        let m = (ortho * view).to_cols_array_2d();
        let forward = Vec3::new(m[0][2], m[1][2], m[2][2]).normalize();
        assert!(((sample - eye).dot(forward) - 3.0).abs() < 1e-4);
    }

    #[test]
    fn lighting_cluster_zero_count_is_a_disabled_grid() {
        let frame = ClusterLightFrame::default();
        let gpu = frame.gpu.as_ref();
        assert!(frame.grid.is_none());
        assert!(gpu.lights.is_empty());
        assert!(gpu.counts.is_empty());
        assert!(gpu.indices.is_empty());
        assert_eq!(gpu.cluster_count(), 0);
        assert_eq!(gpu.grid_rows(), ([0.0; 4], [0.0; 4]));
        gpu.validate().expect("an empty payload needs no tables");
    }

    #[test]
    fn spot_lights_are_culled_as_spheres() {
        let (view, projection) = camera();
        let mut record = point_record(Vec3::new(0.0, 0.0, 0.0), 12.0, [1.0, 0.0, 0.0, 1.0]);
        // A spot pointing away from the centre would miss everything if the
        // cone were used during culling.
        record[2] = [0.0, 0.0, -1.0, 1.0];
        record[3] = [0.9999, 0.9998, 2.0, 0.0];
        let candidates = [ClusterCandidate {
            record,
            center: Vec3::ZERO,
            radius: 12.0,
        }];
        let frame = build_cluster_frame(ClusterTier::High, view, projection, &candidates);
        assert!(frame.stats.clusters_with_lights > 0, "sphere culling keeps the spot");
        let centre = frame.grid.unwrap().cluster_index_at(Vec3::ZERO).unwrap();
        assert!(frame.counts_for(centre).is_some_and(|indices| indices.contains(&0)));
    }

    #[test]
    fn per_cluster_top_n_counts_overflow() {
        let (view, projection) = camera();
        let candidates: Vec<_> = (0..24)
            .map(|index| ClusterCandidate {
                record: point_record(
                    Vec3::ZERO,
                    12.0,
                    [1.0, index as f32 / 24.0, 0.0, 1.0],
                ),
                center: Vec3::ZERO,
                radius: 12.0,
            })
            .collect();
        let frame = build_cluster_frame(ClusterTier::Medium, view, projection, &candidates);
        assert_eq!(frame.stats.candidate_count, 24);
        assert_eq!(frame.stats.candidate_capacity, 24);
        assert!(frame.stats.overflow_clusters > 0);
        assert!(frame.stats.dropped_assignments > 0);
        assert!(frame.stats.max_assignments <= ClusterTier::Medium.max_per_cluster());
        let max = frame.grid.unwrap().max_per_cluster as usize;
        for (cluster, count) in frame.cluster_counts.iter().enumerate() {
            assert!(*count as usize <= max);
            let indices = frame.counts_for(cluster).unwrap();
            assert_eq!(indices.len(), *count as usize);
            for index in indices {
                assert!((*index as usize) < frame.lights.len());
            }
        }
    }

    #[test]
    fn candidate_budget_truncates_high_and_medium() {
        let (view, projection) = camera();
        let candidates: Vec<_> = (0..MAX_CLUSTER_CANDIDATES + 10)
            .map(|index| ClusterCandidate {
                record: point_record(
                    Vec3::ZERO,
                    12.0,
                    [1.0, index as f32 / 200.0, 0.0, 1.0],
                ),
                center: Vec3::ZERO,
                radius: 12.0,
            })
            .collect();
        let high = build_cluster_frame(ClusterTier::High, view, projection, &candidates);
        assert_eq!(high.lights.len(), MAX_CLUSTER_CANDIDATES);
        assert_eq!(high.stats.candidate_overflow, 10);

        let medium = build_cluster_frame(ClusterTier::Medium, view, projection, &candidates);
        assert_eq!(medium.lights.len(), 48);
        assert_eq!(medium.stats.candidate_overflow, (MAX_CLUSTER_CANDIDATES + 10 - 48) as u32);
    }
}
