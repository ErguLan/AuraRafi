//! Bounded, deterministic BVH used for occlusion and probe validity tests.
//!
//! Construction sorts triangle indices by centroid on the widest axis with the
//! source index as a stable tie-break. No parallel build is used, so two bakes
//! of the same triangle soup produce the same tree and the same ray results.

use glam::Vec3;

use super::scene_soup::SceneSoup;
use super::{BakeControl, BakeError, BakePhase};

const LEAF_SIZE: usize = 4;
const MAX_DEPTH: u32 = 64;
const RAY_EPSILON: f32 = 1.0e-4;

#[derive(Debug, Clone, Copy)]
struct BvhTriangle {
    positions: [Vec3; 3],
    min: Vec3,
    max: Vec3,
    centroid: Vec3,
    source: u32,
}

#[derive(Debug, Clone, Copy)]
struct BvhNode {
    min: Vec3,
    max: Vec3,
    left: u32,
    right: u32,
    start: u32,
    count: u32,
}

impl BvhNode {
    fn leaf() -> Self {
        Self {
            min: Vec3::ZERO,
            max: Vec3::ZERO,
            left: u32::MAX,
            right: u32::MAX,
            start: 0,
            count: 0,
        }
    }

    fn is_leaf(&self) -> bool {
        self.left == u32::MAX
    }
}

#[derive(Debug, Clone, Default)]
pub struct Bvh {
    triangles: Vec<BvhTriangle>,
    nodes: Vec<BvhNode>,
    order: Vec<u32>,
}

impl Bvh {
    pub fn build(soup: &SceneSoup, control: &BakeControl) -> Result<Self, BakeError> {
        control.check()?;
        let triangles: Vec<BvhTriangle> = soup
            .triangles
            .iter()
            .enumerate()
            .filter_map(|(source, triangle)| {
                let positions = triangle.positions;
                let min = positions[0].min(positions[1]).min(positions[2]);
                let max = positions[0].max(positions[1]).max(positions[2]);
                if !min.is_finite()
                    || !max.is_finite()
                    || (max - min).max_element() <= 1.0e-9
                {
                    return None;
                }
                Some(BvhTriangle {
                    positions,
                    min,
                    max,
                    centroid: (positions[0] + positions[1] + positions[2]) / 3.0,
                    source: source as u32,
                })
            })
            .collect();
        if triangles.is_empty() {
            return Ok(Self::default());
        }

        let mut indices: Vec<u32> = (0..triangles.len() as u32).collect();
        let mut builder = Builder {
            triangles: &triangles,
            nodes: Vec::with_capacity(triangles.len().saturating_mul(2)),
            order: Vec::with_capacity(triangles.len()),
        };
        builder.build(&mut indices, 0);
        let nodes = std::mem::take(&mut builder.nodes);
        let order = std::mem::take(&mut builder.order);
        drop(builder);
        control.report(
            BakePhase::BuildingBvh,
            triangles.len() as u64,
            triangles.len() as u64,
        );
        Ok(Self {
            triangles,
            nodes,
            order,
        })
    }

    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn source_triangle(&self, hit: usize) -> Option<u32> {
        self.triangles.get(hit).map(|triangle| triangle.source)
    }

    /// True when any triangle blocks the ray before `max_t`.
    pub fn occluded(&self, origin: Vec3, direction: Vec3, max_t: f32) -> bool {
        if self.nodes.is_empty() || !origin.is_finite() || !direction.is_finite() {
            return false;
        }
        let direction = direction.normalize_or_zero();
        if direction == Vec3::ZERO {
            return false;
        }
        let max_t = if max_t.is_finite() {
            max_t.max(RAY_EPSILON)
        } else {
            f32::MAX
        };
        let mut stack = [0u32; 128];
        let mut depth = 0usize;
        stack[depth] = 0;
        depth += 1;
        while depth > 0 {
            depth -= 1;
            let node = &self.nodes[stack[depth] as usize];
            if !slab_hit(node, origin, direction, max_t) {
                continue;
            }
            if node.is_leaf() {
                for slot in 0..node.count as usize {
                    let triangle = &self.triangles[self.order[(node.start as usize) + slot] as usize];
                    if ray_triangle(origin, direction, triangle, RAY_EPSILON, max_t).is_some() {
                        return true;
                    }
                }
            } else {
                if depth + 2 <= stack.len() {
                    stack[depth] = node.left;
                    stack[depth + 1] = node.right;
                    depth += 2;
                }
            }
        }
        false
    }

    /// Closest hit distance, used by diagnostics and tests.
    pub fn raycast(&self, origin: Vec3, direction: Vec3, max_t: f32) -> Option<f32> {
        self.closest(origin, direction, max_t).map(|hit| hit.0)
    }

    pub(super) fn closest(&self, origin: Vec3, direction: Vec3, max_t: f32) -> Option<(f32, usize)> {
        if self.nodes.is_empty() {
            return None;
        }
        let direction = direction.normalize_or_zero();
        if direction == Vec3::ZERO {
            return None;
        }
        let max_t = if max_t.is_finite() {
            max_t
        } else {
            f32::MAX
        };
        let mut best = max_t;
        let mut found = None;
        let mut stack = [0u32; 128];
        let mut depth = 0usize;
        stack[depth] = 0;
        depth += 1;
        while depth > 0 {
            depth -= 1;
            let node = &self.nodes[stack[depth] as usize];
            if !slab_hit(node, origin, direction, best) {
                continue;
            }
            if node.is_leaf() {
                for slot in 0..node.count as usize {
                    let triangle = &self.triangles[self.order[(node.start as usize) + slot] as usize];
                    if let Some(t) = ray_triangle(origin, direction, triangle, RAY_EPSILON, best) {
                        best = t;
                        found = Some(triangle.source as usize);
                    }
                }
            } else if depth + 2 <= stack.len() {
                stack[depth] = node.left;
                stack[depth + 1] = node.right;
                depth += 2;
            }
        }
        found.map(|index| (best, index))
    }

    /// Point-in-solid test with three fixed rays and a majority vote.
    ///
    /// Duplicate hits within a millimetre are treated as one crossing so
    /// shared triangle edges do not flip parity. A probe inside a closed mesh
    /// is marked invalid; open surfaces are intentionally conservative.
    pub fn point_inside(&self, point: Vec3) -> bool {
        if self.nodes.is_empty() || !point.is_finite() {
            return false;
        }
        let directions = [
            Vec3::new(1.0, 0.37, 0.19).normalize(),
            Vec3::new(0.13, 1.0, 0.41).normalize(),
            Vec3::new(0.29, 0.17, 1.0).normalize(),
        ];
        let mut inside_votes = 0u32;
        for direction in directions {
            if self.intersection_count(point, direction) % 2 == 1 {
                inside_votes += 1;
            }
        }
        inside_votes >= 2
    }

    fn intersection_count(&self, origin: Vec3, direction: Vec3) -> u32 {
        let mut hits = Vec::new();
        let mut stack = [0u32; 128];
        let mut depth = 0usize;
        stack[depth] = 0;
        depth += 1;
        while depth > 0 {
            depth -= 1;
            let node = &self.nodes[stack[depth] as usize];
            if !slab_hit(node, origin, direction, f32::MAX) {
                continue;
            }
            if node.is_leaf() {
                for slot in 0..node.count as usize {
                    let triangle = &self.triangles[self.order[(node.start as usize) + slot] as usize];
                    if let Some(t) = ray_triangle(origin, direction, triangle, RAY_EPSILON, f32::MAX)
                    {
                        hits.push(t);
                    }
                }
            } else if depth + 2 <= stack.len() {
                stack[depth] = node.left;
                stack[depth + 1] = node.right;
                depth += 2;
            }
        }
        hits.sort_by(f32::total_cmp);
        hits.dedup_by(|a, b| (*a - *b).abs() < 1.0e-3);
        hits.len() as u32
    }
}

struct Builder<'a> {
    triangles: &'a [BvhTriangle],
    nodes: Vec<BvhNode>,
    order: Vec<u32>,
}

impl Builder<'_> {
    fn build(&mut self, indices: &mut [u32], depth: u32) -> u32 {
        let node_index = self.nodes.len() as u32;
        self.nodes.push(BvhNode::leaf());

        let mut bounds_min = Vec3::splat(f32::INFINITY);
        let mut bounds_max = Vec3::splat(f32::NEG_INFINITY);
        let mut centroid_min = Vec3::splat(f32::INFINITY);
        let mut centroid_max = Vec3::splat(f32::NEG_INFINITY);
        for &index in indices.iter() {
            let triangle = &self.triangles[index as usize];
            bounds_min = bounds_min.min(triangle.min);
            bounds_max = bounds_max.max(triangle.max);
            centroid_min = centroid_min.min(triangle.centroid);
            centroid_max = centroid_max.max(triangle.centroid);
        }
        if indices.len() <= LEAF_SIZE || depth >= MAX_DEPTH {
            let start = self.order.len() as u32;
            self.order.extend_from_slice(indices);
            self.nodes[node_index as usize] = BvhNode {
                min: bounds_min,
                max: bounds_max,
                left: u32::MAX,
                right: u32::MAX,
                start,
                count: indices.len() as u32,
            };
            return node_index;
        }

        let extent = centroid_max - centroid_min;
        let axis = if extent.x >= extent.y && extent.x >= extent.z {
            0
        } else if extent.y >= extent.z {
            1
        } else {
            2
        };
        indices.sort_unstable_by(|a, b| {
            let left = &self.triangles[*a as usize];
            let right = &self.triangles[*b as usize];
            left.centroid[axis]
                .total_cmp(&right.centroid[axis])
                .then_with(|| left.source.cmp(&right.source))
        });
        let middle = indices.len() / 2;
        let (left_indices, right_indices) = indices.split_at_mut(middle);
        let left = self.build(left_indices, depth + 1);
        let right = self.build(right_indices, depth + 1);
        self.nodes[node_index as usize] = BvhNode {
            min: bounds_min,
            max: bounds_max,
            left,
            right,
            start: 0,
            count: 0,
        };
        node_index
    }
}

fn slab_hit(node: &BvhNode, origin: Vec3, direction: Vec3, max_t: f32) -> bool {
    let mut t_min = 0.0f32;
    let mut t_max = max_t;
    for axis in 0..3 {
        let inverse = 1.0 / direction[axis];
        if inverse.is_infinite() {
            if origin[axis] < node.min[axis] || origin[axis] > node.max[axis] {
                return false;
            }
            continue;
        }
        let mut first = (node.min[axis] - origin[axis]) * inverse;
        let mut second = (node.max[axis] - origin[axis]) * inverse;
        if first > second {
            std::mem::swap(&mut first, &mut second);
        }
        t_min = t_min.max(first);
        t_max = t_max.min(second);
        if t_min > t_max {
            return false;
        }
    }
    true
}

fn ray_triangle(
    origin: Vec3,
    direction: Vec3,
    triangle: &BvhTriangle,
    min_t: f32,
    max_t: f32,
) -> Option<f32> {
    let edge1 = triangle.positions[1] - triangle.positions[0];
    let edge2 = triangle.positions[2] - triangle.positions[0];
    let pvec = direction.cross(edge2);
    let determinant = edge1.dot(pvec);
    if determinant.abs() < 1.0e-9 {
        return None;
    }
    let inverse = 1.0 / determinant;
    let tvec = origin - triangle.positions[0];
    let u = tvec.dot(pvec) * inverse;
    if !(-1.0e-5..=1.0 + 1.0e-5).contains(&u) {
        return None;
    }
    let qvec = tvec.cross(edge1);
    let v = direction.dot(qvec) * inverse;
    if v < -1.0e-5 || u + v > 1.0 + 1.0e-5 {
        return None;
    }
    let t = edge2.dot(qvec) * inverse;
    (t > min_t && t < max_t).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bvh_blocks_a_ray_through_a_triangle() {
        let soup = crate::lighting::scene_soup::tests::single_triangle_soup();
        let bvh = Bvh::build(&soup, &BakeControl::new()).unwrap();
        assert!(bvh.occluded(
            Vec3::new(0.25, 0.25, 1.0),
            Vec3::NEG_Z,
            10.0
        ));
        assert!(!bvh.occluded(
            Vec3::new(1.25, 1.25, 1.0),
            Vec3::NEG_Z,
            10.0
        ));
    }
}
