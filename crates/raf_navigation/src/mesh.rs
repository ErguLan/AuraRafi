//! Triangle-soup input for the baker.
//!
//! The baker expects a conventional Y-up triangle soup. Upward-facing
//! triangles are walkable candidates; walls, ceilings and downward faces are
//! treated as blockers during clearance tests. Winding must be outward-facing
//! (counter-clockwise when viewed from the side the normal points to).

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::config::{AgentProfile, NavBounds};
use crate::error::NavError;

/// One indexed triangle with an optional area id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavTriangle {
    pub indices: [u32; 3],
    pub area_id: u32,
}

impl NavTriangle {
    pub const fn new(a: u32, b: u32, c: u32) -> Self {
        Self {
            indices: [a, b, c],
            area_id: 0,
        }
    }

    pub const fn with_area(a: u32, b: u32, c: u32, area_id: u32) -> Self {
        Self {
            indices: [a, b, c],
            area_id,
        }
    }
}

/// Serializable triangle-soup representation used by bakers and tools.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NavSourceGeometry {
    pub vertices: Vec<Vec3>,
    pub triangles: Vec<NavTriangle>,
}

impl NavSourceGeometry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty() || self.triangles.is_empty()
    }

    pub fn push_vertex(&mut self, position: Vec3) -> u32 {
        let index = self.vertices.len() as u32;
        self.vertices.push(position);
        index
    }

    pub fn push_triangle(&mut self, a: u32, b: u32, c: u32) {
        self.triangles.push(NavTriangle::new(a, b, c));
    }

    pub fn push_triangle_with_area(&mut self, a: u32, b: u32, c: u32, area_id: u32) {
        self.triangles
            .push(NavTriangle::with_area(a, b, c, area_id));
    }

    /// Adds a quad as two triangles. Vertices must be ordered counter-clockwise
    /// when the surface faces up.
    pub fn add_quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3) {
        let ia = self.push_vertex(a);
        let ib = self.push_vertex(b);
        let ic = self.push_vertex(c);
        let id = self.push_vertex(d);
        self.push_triangle(ia, ib, ic);
        self.push_triangle(ia, ic, id);
    }

    /// Adds a horizontal plane centred at `center` with the given size.
    pub fn add_ground_plane(&mut self, center: Vec3, half_x: f32, half_z: f32) {
        let y = center.y;
        self.add_quad(
            Vec3::new(center.x - half_x, y, center.z - half_z),
            Vec3::new(center.x - half_x, y, center.z + half_z),
            Vec3::new(center.x + half_x, y, center.z + half_z),
            Vec3::new(center.x + half_x, y, center.z - half_z),
        );
    }

    /// Adds a vertical wall between `a` and `b` from `bottom` to `top`.
    pub fn add_wall(&mut self, a: Vec3, b: Vec3, bottom: f32, top: f32) {
        let a0 = Vec3::new(a.x, bottom, a.z);
        let b0 = Vec3::new(b.x, bottom, b.z);
        let b1 = Vec3::new(b.x, top, b.z);
        let a1 = Vec3::new(a.x, top, a.z);
        self.add_quad(a0, b0, b1, a1);
    }

    /// Adds a closed axis-aligned box. The top face is an upward surface; the
    /// sides block movement and the underside is a ceiling.
    pub fn add_box(&mut self, center: Vec3, half_extents: Vec3) {
        let min = center - half_extents;
        let max = center + half_extents;
        let p = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
        // Top (CCW from above).
        self.add_quad(
            p(min.x, max.y, min.z),
            p(min.x, max.y, max.z),
            p(max.x, max.y, max.z),
            p(max.x, max.y, min.z),
        );
        // Bottom (normal points down).
        self.add_quad(
            p(min.x, min.y, min.z),
            p(max.x, min.y, min.z),
            p(max.x, min.y, max.z),
            p(min.x, min.y, max.z),
        );
        // Sides.
        self.add_quad(
            p(min.x, min.y, min.z),
            p(min.x, min.y, max.z),
            p(min.x, max.y, max.z),
            p(min.x, max.y, min.z),
        );
        self.add_quad(
            p(max.x, min.y, min.z),
            p(max.x, max.y, min.z),
            p(max.x, max.y, max.z),
            p(max.x, min.y, max.z),
        );
        self.add_quad(
            p(min.x, min.y, min.z),
            p(min.x, max.y, min.z),
            p(max.x, max.y, min.z),
            p(max.x, min.y, min.z),
        );
        self.add_quad(
            p(min.x, min.y, max.z),
            p(max.x, min.y, max.z),
            p(max.x, max.y, max.z),
            p(min.x, max.y, max.z),
        );
    }

    /// Adds a ramp quad rising from `y_start` at `start` to `y_end` at `end`.
    pub fn add_ramp(&mut self, start: Vec3, end: Vec3, width: f32, y_start: f32, y_end: f32) {
        let dir = Vec3::new(end.x - start.x, 0.0, end.z - start.z);
        let side = if dir.length_squared() > 1.0e-6 {
            Vec3::new(-dir.z, 0.0, dir.x).normalize() * (width * 0.5)
        } else {
            Vec3::Z
        };
        let a = Vec3::new(start.x, y_start, start.z) - side;
        let b = Vec3::new(start.x, y_start, start.z) + side;
        let c = Vec3::new(end.x, y_end, end.z) + side;
        let d = Vec3::new(end.x, y_end, end.z) - side;
        self.add_quad(a, b, c, d);
    }

    pub fn bounds(&self) -> NavBounds {
        let mut bounds = NavBounds::empty();
        for vertex in &self.vertices {
            bounds = bounds.union_point(*vertex);
        }
        bounds
    }

    pub fn validate(&self) -> Result<(), NavError> {
        if self.triangles.is_empty() {
            return Err(NavError::EmptyGeometry);
        }
        let vertex_count = self.vertices.len() as u32;
        for (index, triangle) in self.triangles.iter().enumerate() {
            for vertex in triangle.indices {
                if vertex >= vertex_count {
                    return Err(NavError::invalid_geometry(format!(
                        "triangle {index} references vertex {vertex} of {vertex_count}"
                    )));
                }
            }
            let a = self.vertices[triangle.indices[0] as usize];
            let b = self.vertices[triangle.indices[1] as usize];
            let c = self.vertices[triangle.indices[2] as usize];
            if !a.is_finite() || !b.is_finite() || !c.is_finite() {
                return Err(NavError::invalid_geometry(format!(
                    "triangle {index} contains non-finite vertices"
                )));
            }
        }
        Ok(())
    }

    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }

    pub fn triangle_normal(&self, triangle: &NavTriangle) -> Vec3 {
        let a = self.vertices[triangle.indices[0] as usize];
        let b = self.vertices[triangle.indices[1] as usize];
        let c = self.vertices[triangle.indices[2] as usize];
        (b - a).cross(c - a)
    }

    /// True when at least one upward face is steep enough to be walkable for
    /// the supplied profile.
    pub fn has_walkable_surface(&self, profile: &AgentProfile) -> bool {
        let min_y = crate::math::slope_cosine(profile.max_slope_deg);
        self.triangles.iter().any(|triangle| {
            let normal = self.triangle_normal(triangle);
            normal.length_squared() > 1.0e-8 && normal.normalize().y >= min_y
        })
    }

    /// True when the soup contains any upward-facing triangle. This is the
    /// bake-level sanity check; profile slope filtering can still reject all
    /// triangles afterwards.
    pub fn has_any_upward_surface(&self) -> bool {
        self.triangles.iter().any(|triangle| {
            let normal = self.triangle_normal(triangle);
            normal.length_squared() > 1.0e-8 && normal.normalize().y > 1.0e-4
        })
    }
}

/// Triangle-spatial index used by the baker. Bucket size is the tile size.
pub(crate) struct TriangleIndex {
    bucket_size: f32,
    buckets: std::collections::BTreeMap<(i32, i32), Vec<usize>>,
}

impl TriangleIndex {
    pub(crate) fn build(geometry: &NavSourceGeometry, bucket_size: f32) -> Self {
        let mut buckets: std::collections::BTreeMap<(i32, i32), Vec<usize>> =
            std::collections::BTreeMap::new();
        let inv = 1.0 / bucket_size;
        for (index, triangle) in geometry.triangles.iter().enumerate() {
            let a = geometry.vertices[triangle.indices[0] as usize];
            let b = geometry.vertices[triangle.indices[1] as usize];
            let c = geometry.vertices[triangle.indices[2] as usize];
            let min_x = a.x.min(b.x).min(c.x).floor() * inv;
            let max_x = a.x.max(b.x).max(c.x).floor() * inv;
            let min_z = a.z.min(b.z).min(c.z).floor() * inv;
            let max_z = a.z.max(b.z).max(c.z).floor() * inv;
            for z in min_z as i32..=max_z as i32 {
                for x in min_x as i32..=max_x as i32 {
                    buckets.entry((x, z)).or_default().push(index);
                }
            }
        }
        Self {
            bucket_size,
            buckets,
        }
    }

    /// Deterministic sorted triangle indices touching `bounds` plus padding.
    pub(crate) fn query(&self, bounds: NavBounds) -> Vec<usize> {
        let inv = 1.0 / self.bucket_size;
        let min_x = (bounds.min.x * inv).floor() as i32;
        let max_x = (bounds.max.x * inv).floor() as i32;
        let min_z = (bounds.min.z * inv).floor() as i32;
        let max_z = (bounds.max.z * inv).floor() as i32;
        let mut out = Vec::new();
        for z in min_z..=max_z {
            for x in min_x..=max_x {
                if let Some(bucket) = self.buckets.get(&(x, z)) {
                    out.extend_from_slice(bucket);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangle_soup_builders_produce_upward_normals() {
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, 4.0, 4.0);
        for triangle in &geometry.triangles {
            let normal = geometry.triangle_normal(triangle).normalize();
            assert!(normal.y > 0.99, "normal was {normal:?}");
        }
    }

    #[test]
    fn invalid_indices_are_rejected() {
        let mut geometry = NavSourceGeometry::new();
        geometry.vertices.push(Vec3::ZERO);
        geometry.push_triangle(0, 1, 2);
        assert!(geometry.validate().is_err());
    }

    #[test]
    fn index_queries_are_sorted_and_deduplicated() {
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, 20.0, 20.0);
        let index = TriangleIndex::build(&geometry, 8.0);
        let hits = index.query(NavBounds::from_xz(-1.0, -1.0, 1.0, 1.0));
        assert!(!hits.is_empty());
        let mut sorted = hits.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(hits, sorted);
    }
}
