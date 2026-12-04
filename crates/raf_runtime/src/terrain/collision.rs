//! Runtime terrain collision queries.
//!
//! Sampling and raycasts use the same fixed `p00`-`p11` diagonal as
//! [`raf_core::terrain::HeightField::sample_surface`] and page triangle
//! indices. Only resident LOD0 pages participate: the critical ring near the
//! focus plus LOD0 pages produced by the streamer. Queries outside that set
//! return `None`; callers must treat a miss as "no terrain support" rather than
//! as a flat plane.

use glam::Vec3;
use raf_core::scene::Aabb;
use raf_core::terrain::{chunk_cells, ChunkCoord, TerrainSurfaceSample};
use uuid::Uuid;

use raf_assets::terrain::TerrainHeightPage;

use super::{RuntimeTerrainNode, RuntimeTerrainSet, TERRAIN_RAYCAST_MAX_CELLS};

/// One deterministic terrain surface sample.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainSample {
    pub height_m: f32,
    /// Unit face normal of the fixed-diagonal triangle, pointing up.
    pub normal: Vec3,
    pub slope_degrees: f32,
    /// Terrain scene node that produced the sample.
    pub node: Uuid,
    pub chunk: ChunkCoord,
    pub lod: u8,
    /// Dominant material layer index, or `0` when the asset has no layers.
    pub layer_index: usize,
    /// Weighted friction of the surface material.
    pub layer_friction: f32,
    /// Terrain layers do not author restitution yet; always `0.0`. Bodies use
    /// their own restitution and this value to approximate an inelastic ground.
    pub layer_restitution: f32,
}

/// Read-only height field access used by character and rigid-body contact.
///
/// Implemented by [`TerrainCollision`] and by test doubles. A `None` result is a
/// documented miss: the position has no resident LOD0 page.
pub trait TerrainQuery {
    fn sample_at(&self, world_x: f32, world_z: f32) -> Option<TerrainSample>;

    fn height_at(&self, world_x: f32, world_z: f32) -> Option<f32> {
        self.sample_at(world_x, world_z).map(|sample| sample.height_m)
    }
}

/// Collision aggregate over every terrain node in a [`RuntimeTerrainSet`].
pub struct TerrainCollision<'a> {
    set: &'a RuntimeTerrainSet,
}

impl<'a> TerrainCollision<'a> {
    pub(super) fn new(set: &'a RuntimeTerrainSet) -> Self {
        Self { set }
    }

    /// Highest terrain surface among collision-enabled nodes. Ties keep the
    /// lowest node UUID for deterministic layering.
    pub fn sample_at(&self, world_x: f32, world_z: f32) -> Option<TerrainSample> {
        if !world_x.is_finite() || !world_z.is_finite() {
            return None;
        }
        let mut best: Option<TerrainSample> = None;
        for node in self.set.nodes.values() {
            if !node.collision {
                continue;
            }
            let Some(sample) = node.sample_world(world_x, world_z) else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|current| sample.height_m > current.height_m + 1.0e-4)
            {
                best = Some(sample);
            }
        }
        best
    }

    pub fn height_at(&self, world_x: f32, world_z: f32) -> Option<f32> {
        self.sample_at(world_x, world_z)
            .map(|sample| sample.height_m)
    }

    /// Fixed-diagonal DDA raycast across resident LOD0 pages.
    ///
    /// The traversal is bounded to [`TERRAIN_RAYCAST_MAX_CELLS`] cells across
    /// all nodes. A miss means no resident page was hit within the budget, not
    /// that terrain exists there.
    pub fn raycast(
        &self,
        origin: Vec3,
        direction: Vec3,
        max_distance_m: f32,
    ) -> Option<TerrainRayHit> {
        if !origin.is_finite()
            || !direction.is_finite()
            || !max_distance_m.is_finite()
            || max_distance_m <= 0.0
        {
            return None;
        }
        let direction = direction.try_normalize()?;
        let mut budget = TERRAIN_RAYCAST_MAX_CELLS;
        let mut best: Option<TerrainRayHit> = None;
        for node in self.set.nodes.values() {
            if !node.collision || budget == 0 {
                continue;
            }
            let Some(hit) = node.raycast_lod0(origin, direction, max_distance_m, &mut budget)
            else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|current| hit.distance_m < current.distance_m)
            {
                best = Some(hit);
            }
        }
        best
    }

    /// Support information for a capsule bottom. Terrain collision is defined
    /// for the +Y up axis; other gravity directions return `None`.
    pub fn capsule_support(
        &self,
        center: Vec3,
        up: Vec3,
        height: f32,
        max_slope_degrees: f32,
        support_distance: f32,
    ) -> Option<TerrainSurfaceSupport> {
        capsule_support(
            self,
            center,
            up,
            height,
            max_slope_degrees,
            support_distance,
        )
    }

    /// Deepest bottom-corner penetration of an axis-aligned box against the
    /// resident terrain surface.
    pub fn box_penetration(&self, bounds: Aabb) -> Option<TerrainPenetration> {
        box_penetration(self, bounds)
    }

    /// Vertical correction that moves a box out of the terrain, with the
    /// deepest corner sample that produced it.
    pub fn resolve_box_penetration(&self, bounds: Aabb) -> Option<(Vec3, TerrainSample)> {
        self.box_penetration(bounds).map(|hit| {
            (
                Vec3::Y * (hit.depth_m + 1.0e-4),
                hit.sample,
            )
        })
    }
}

impl TerrainQuery for TerrainCollision<'_> {
    fn sample_at(&self, world_x: f32, world_z: f32) -> Option<TerrainSample> {
        TerrainCollision::sample_at(self, world_x, world_z)
    }
}

/// First terrain intersection along a ray.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainRayHit {
    pub distance_m: f32,
    pub point: Vec3,
    pub normal: Vec3,
    pub slope_degrees: f32,
    pub node: Uuid,
    pub chunk: ChunkCoord,
    pub layer_index: usize,
}

/// Terrain support under a capsule.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainSurfaceSupport {
    pub height_m: f32,
    /// Positive values place the capsule bottom above the surface.
    pub gap_m: f32,
    pub normal: Vec3,
    pub slope_degrees: f32,
    /// Within `support_distance` and below the slope limit.
    pub supported: bool,
    pub node: Uuid,
    pub layer_index: usize,
    pub layer_friction: f32,
}

/// Deepest box-corner terrain penetration.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainPenetration {
    pub depth_m: f32,
    pub normal: Vec3,
    /// World-space bottom corner that penetrated the most.
    pub corner: Vec3,
    pub sample: TerrainSample,
}

pub(crate) fn capsule_support(
    query: &dyn TerrainQuery,
    center: Vec3,
    up: Vec3,
    height: f32,
    max_slope_degrees: f32,
    support_distance: f32,
) -> Option<TerrainSurfaceSupport> {
    if !center.is_finite()
        || !up.is_finite()
        || (up.length_squared() - 1.0).abs() > 1.0e-3
        || !height.is_finite()
        || height <= 0.0
        || !max_slope_degrees.is_finite()
        || !support_distance.is_finite()
        || support_distance < 0.0
        || up.y < 0.5
    {
        return None;
    }
    let bottom = center - up * (height * 0.5);
    let sample = query.sample_at(bottom.x, bottom.z)?;
    let gap = bottom.y - sample.height_m;
    let min_up = max_slope_degrees.to_radians().cos();
    Some(TerrainSurfaceSupport {
        height_m: sample.height_m,
        gap_m: gap,
        normal: sample.normal,
        slope_degrees: sample.slope_degrees,
        supported: gap <= support_distance + 1.0e-3 && sample.normal.y >= min_up,
        node: sample.node,
        layer_index: sample.layer_index,
        layer_friction: sample.layer_friction,
    })
}

/// Deepest of the four AABB bottom corners. The AABB is the conservative box
/// extents, so rotated bodies may correct slightly early.
pub(crate) fn box_penetration(
    query: &dyn TerrainQuery,
    bounds: Aabb,
) -> Option<TerrainPenetration> {
    if !bounds.min.is_finite()
        || !bounds.max.is_finite()
        || bounds.min.x > bounds.max.x
        || bounds.min.y > bounds.max.y
        || bounds.min.z > bounds.max.z
    {
        return None;
    }
    let corners = [
        (bounds.min.x, bounds.min.z),
        (bounds.max.x, bounds.min.z),
        (bounds.min.x, bounds.max.z),
        (bounds.max.x, bounds.max.z),
    ];
    let mut best: Option<TerrainPenetration> = None;
    for (x, z) in corners {
        let Some(sample) = query.sample_at(x, z) else {
            continue;
        };
        let depth = sample.height_m - bounds.min.y;
        if depth <= 0.0 {
            continue;
        }
        if best
            .as_ref()
            .is_none_or(|current| depth > current.depth_m + 1.0e-5)
        {
            best = Some(TerrainPenetration {
                depth_m: depth,
                normal: sample.normal,
                corner: Vec3::new(x, bounds.min.y, z),
                sample,
            });
        }
    }
    best
}

impl RuntimeTerrainNode {
    /// DDA traversal over LOD0 pages. `budget` is shared across terrain nodes.
    pub(super) fn raycast_lod0(
        &self,
        origin: Vec3,
        direction: Vec3,
        max_distance_m: f32,
        budget: &mut usize,
    ) -> Option<TerrainRayHit> {
        let cells = chunk_cells(self.local_chunk_size_m, self.resolution_m)?;
        let step = self.resolution_m;
        if !step.is_finite() || step <= 0.0 {
            return None;
        }
        // Ray parameters stay in world meters because `local_origin + t *
        // local_direction` is the inverse-transformed world point at distance
        // `t`; the direction is intentionally not renormalized.
        let local_origin = self.placement.world_to_local(origin);
        let local_direction = self.placement.inverse.transform_vector3(direction);
        if !local_origin.is_finite()
            || !local_direction.is_finite()
            || local_direction.length_squared() <= 1.0e-12
        {
            return None;
        }
        let local_x = local_origin.x;
        let local_z = local_origin.z;
        let ray = local_direction;
        let mut cell_x = (local_x / step).floor() as i64;
        let mut cell_z = (local_z / step).floor() as i64;
        let sign_x = if ray.x > 1.0e-8 {
            1
        } else if ray.x < -1.0e-8 {
            -1
        } else {
            0
        };
        let sign_z = if ray.z > 1.0e-8 {
            1
        } else if ray.z < -1.0e-8 {
            -1
        } else {
            0
        };
        let delta_x = if sign_x != 0 {
            step / ray.x.abs()
        } else {
            f32::INFINITY
        };
        let delta_z = if sign_z != 0 {
            step / ray.z.abs()
        } else {
            f32::INFINITY
        };
        let boundary_x = |cell: i64| -> f32 {
            let boundary =
                (cell + if sign_x > 0 { 1i64 } else { 0 }) as f32 * step;
            (boundary - local_x) / ray.x
        };
        let boundary_z = |cell: i64| -> f32 {
            let boundary =
                (cell + if sign_z > 0 { 1i64 } else { 0 }) as f32 * step;
            (boundary - local_z) / ray.z
        };
        let mut next_x = if sign_x != 0 {
            boundary_x(cell_x).max(0.0)
        } else {
            f32::INFINITY
        };
        let mut next_z = if sign_z != 0 {
            boundary_z(cell_z).max(0.0)
        } else {
            f32::INFINITY
        };
        let mut entry_t = 0.0f32;
        while *budget > 0 {
            if entry_t > max_distance_m {
                break;
            }
            *budget -= 1;
            let chunk = ChunkCoord::new(
                cell_x.div_euclid(cells as i64) as i32,
                cell_z.div_euclid(cells as i64) as i32,
            );
            if let Some(page) = self.collision_page(chunk) {
                if page.lod == 0 {
                    let col = cell_x.rem_euclid(cells as i64) as usize;
                    let row = cell_z.rem_euclid(cells as i64) as usize;
                    if let Some((distance, local_normal)) =
                        intersect_page_cell(page, col, row, local_origin, local_direction)
                    {
                        if distance >= entry_t - 1.0e-4 && distance <= max_distance_m {
                            let world_direction = self
                                .placement
                                .world
                                .transform_vector3(local_direction)
                                .try_normalize()
                                .unwrap_or(direction);
                            let point = origin + world_direction * distance;
                            let local_point = local_origin + local_direction * distance;
                            let normal = self.placement.normal_to_world(local_normal);
                            let slope = normal
                                .y
                                .clamp(-1.0, 1.0)
                                .acos()
                                .to_degrees();
                            let local_slope = local_normal
                                .y
                                .clamp(-1.0, 1.0)
                                .acos()
                                .to_degrees();
                            let (layer_index, _, _) =
                                self.material_at(local_point.y, local_slope);
                            return Some(TerrainRayHit {
                                distance_m: distance,
                                point,
                                normal,
                                slope_degrees: slope,
                                node: self.uuid,
                                chunk,
                                layer_index,
                            });
                        }
                    }
                }
            }
            if next_x <= next_z {
                if !next_x.is_finite() || next_x > max_distance_m {
                    break;
                }
                cell_x += sign_x as i64;
                entry_t = next_x;
                next_x += delta_x;
            } else {
                if !next_z.is_finite() || next_z > max_distance_m {
                    break;
                }
                cell_z += sign_z as i64;
                entry_t = next_z;
                next_z += delta_z;
            }
        }
        None
    }
}

/// Sample a page with the core fixed-diagonal split without cloning its buffer.
pub(super) fn sample_page_surface(
    page: &TerrainHeightPage,
    world_x: f32,
    world_z: f32,
) -> TerrainSurfaceSample {
    let resolution = page.grid();
    let step = page.step_m;
    let max = (resolution - 1) as f32;
    let gx = if step > 0.0 {
        ((world_x - page.origin_x) / step).clamp(0.0, max)
    } else {
        0.0
    };
    let gz = if step > 0.0 {
        ((world_z - page.origin_z) / step).clamp(0.0, max)
    } else {
        0.0
    };
    let ix = (gx.floor() as usize).min(resolution - 2);
    let iz = (gz.floor() as usize).min(resolution - 2);
    let fx = gx - ix as f32;
    let fz = gz - iz as f32;
    let h00 = page
        .height_m_at(ix, iz)
        .unwrap_or(page.base_height_m);
    let h10 = page.height_m_at(ix + 1, iz).unwrap_or(h00);
    let h01 = page.height_m_at(ix, iz + 1).unwrap_or(h00);
    let h11 = page.height_m_at(ix + 1, iz + 1).unwrap_or(h00);
    let (height_m, normal) = if fx >= fz {
        let height = h00 + fx * (h10 - h00) + fz * (h11 - h10);
        let d10 = h10 - h00;
        let d11 = h11 - h00;
        (
            height,
            normalize3([
                -d10 * step,
                step * step,
                step * (d10 - d11),
            ]),
        )
    } else {
        let height = h00 * (1.0 - fz) + h11 * fx + h01 * (fz - fx);
        let d11 = h11 - h00;
        let d01 = h01 - h00;
        (
            height,
            normalize3([
                step * (d01 - d11),
                step * step,
                -step * d01,
            ]),
        )
    };
    TerrainSurfaceSample {
        height_m,
        normal,
        slope_degrees: normal[1].clamp(-1.0, 1.0).acos().to_degrees(),
    }
}

fn intersect_page_cell(
    page: &TerrainHeightPage,
    col: usize,
    row: usize,
    origin: Vec3,
    direction: Vec3,
) -> Option<(f32, Vec3)> {
    let halo = page.halo as usize;
    let step = page.step_m;
    let x0 = page.origin_x + (col + halo) as f32 * step;
    let z0 = page.origin_z + (row + halo) as f32 * step;
    let x1 = x0 + step;
    let z1 = z0 + step;
    let h00 = page.height_m_at(col + halo, row + halo)?;
    let h10 = page.height_m_at(col + halo + 1, row + halo)?;
    let h01 = page.height_m_at(col + halo, row + halo + 1)?;
    let h11 = page.height_m_at(col + halo + 1, row + halo + 1)?;
    let p00 = Vec3::new(x0, h00, z0);
    let p10 = Vec3::new(x1, h10, z0);
    let p01 = Vec3::new(x0, h01, z1);
    let p11 = Vec3::new(x1, h11, z1);
    let mut best: Option<(f32, Vec3)> = None;
    for (a, b, c) in [(p00, p11, p10), (p00, p01, p11)] {
        if let Some(distance) = ray_triangle(origin, direction, a, b, c) {
            let normal = (b - a).cross(c - a).try_normalize().unwrap_or(Vec3::Y);
            let normal = if normal.y < 0.0 { -normal } else { normal };
            if best
                .as_ref()
                .is_none_or(|current| distance < current.0)
            {
                best = Some((distance, normal));
            }
        }
    }
    best
}

fn ray_triangle(origin: Vec3, direction: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let edge1 = b - a;
    let edge2 = c - a;
    let p = direction.cross(edge2);
    let determinant = edge1.dot(p);
    if determinant.abs() <= 1.0e-8 {
        return None;
    }
    let inverse = 1.0 / determinant;
    let t = origin - a;
    let u = t.dot(p) * inverse;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = t.cross(edge1);
    let v = direction.dot(q) * inverse;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let distance = edge2.dot(q) * inverse;
    (distance >= 0.0).then_some(distance)
}

fn normalize3(value: [f32; 3]) -> [f32; 3] {
    let length_squared = value[0] * value[0] + value[1] * value[1] + value[2] * value[2];
    if length_squared <= f32::EPSILON || !length_squared.is_finite() {
        return [0.0, 1.0, 0.0];
    }
    let inverse = length_squared.sqrt().recip();
    [value[0] * inverse, value[1] * inverse, value[2] * inverse]
}
