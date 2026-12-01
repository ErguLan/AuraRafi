//! Small deterministic geometry helpers shared by baking, queries and traffic.
//!
//! All ground-plane reasoning happens in XZ with Y up. Functions avoid
//! iterating hash containers and never depend on wall-clock time or external
//! state, so repeated calls with the same inputs produce identical results.

use glam::{Vec2, Vec3};

pub(crate) const EPS: f32 = 1.0e-5;

#[inline]
pub(crate) fn xz(v: Vec3) -> Vec2 {
    Vec2::new(v.x, v.z)
}

#[inline]
pub(crate) fn cross2(a: Vec2, b: Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}

#[inline]
pub(crate) fn tri_area2(a: Vec2, b: Vec2, c: Vec2) -> f32 {
    cross2(b - a, c - a)
}

#[inline]
pub(crate) fn safe_normalize(v: Vec2) -> Vec2 {
    let len = v.length();
    if len > EPS {
        v / len
    } else {
        Vec2::ZERO
    }
}

#[inline]
pub(crate) fn safe_normalize3(v: Vec3) -> Vec3 {
    let len = v.length();
    if len > EPS {
        v / len
    } else {
        Vec3::ZERO
    }
}

/// Squared distance from `p` to the segment `a..b` on the XZ plane.
pub(crate) fn dist_sq_point_segment_xz(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let denom = ab.length_squared();
    if denom <= EPS {
        return (p - a).length_squared();
    }
    let t = ((p - a).dot(ab) / denom).clamp(0.0, 1.0);
    (p - (a + ab * t)).length_squared()
}

pub(crate) fn closest_point_on_segment_xz(p: Vec2, a: Vec2, b: Vec2) -> Vec2 {
    let ab = b - a;
    let denom = ab.length_squared();
    if denom <= EPS {
        return a;
    }
    let t = ((p - a).dot(ab) / denom).clamp(0.0, 1.0);
    a + ab * t
}

/// Even-odd ray cast for an arbitrary simple polygon.
pub(crate) fn point_in_polygon_xz(p: Vec2, vertices: &[Vec3]) -> bool {
    if vertices.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = vertices.len() - 1;
    for i in 0..vertices.len() {
        let a = xz(vertices[i]);
        let b = xz(vertices[j]);
        let intersects = ((a.y > p.y) != (b.y > p.y))
            && (p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y + f32::EPSILON) + a.x);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub(crate) fn polygon_area_xz(vertices: &[Vec3]) -> f32 {
    if vertices.len() < 3 {
        return 0.0;
    }
    let mut area = 0.0;
    let mut prev = xz(vertices[vertices.len() - 1]);
    for v in vertices {
        let p = xz(*v);
        area += cross2(prev, p);
        prev = p;
    }
    area.abs() * 0.5
}

pub(crate) fn polygon_centroid_xz(vertices: &[Vec3]) -> Vec3 {
    if vertices.is_empty() {
        return Vec3::ZERO;
    }
    let mut sum = Vec3::ZERO;
    for v in vertices {
        sum += *v;
    }
    sum / vertices.len() as f32
}

pub(crate) fn closest_point_on_polygon_xz(p: Vec3, vertices: &[Vec3]) -> Vec3 {
    if vertices.len() < 3 {
        return Vec3::ZERO;
    }
    if point_in_polygon_xz(xz(p), vertices) {
        let height = polygon_centroid_xz(vertices).y;
        return Vec3::new(p.x, height, p.z);
    }
    let mut best = vertices[0];
    let mut best_sq = f32::INFINITY;
    for i in 0..vertices.len() {
        let a = vertices[i];
        let b = vertices[(i + 1) % vertices.len()];
        let candidate = closest_point_on_segment_xz(xz(p), xz(a), xz(b));
        let sq = (xz(p) - candidate).length_squared();
        if sq < best_sq {
            best_sq = sq;
            let t = if (xz(b) - xz(a)).length_squared() > EPS {
                ((xz(p) - xz(a)).dot(xz(b) - xz(a)) / (xz(b) - xz(a)).length_squared())
                    .clamp(0.0, 1.0)
            } else {
                0.0
            };
            best = a.lerp(b, t);
        }
    }
    best
}

pub(crate) fn interval_overlap(a0: f32, a1: f32, b0: f32, b1: f32) -> Option<(f32, f32)> {
    let lo = a0.max(b0);
    let hi = a1.min(b1);
    if hi > lo + EPS {
        Some((lo, hi))
    } else {
        None
    }
}

pub(crate) fn approx_eq_vec3(a: Vec3, b: Vec3) -> bool {
    (a - b).length_squared() <= EPS * EPS
}

/// Slopes are compared in cosine space so the bake never calls acos per
/// triangle.
pub(crate) fn slope_cosine(degrees: f32) -> f32 {
    degrees.clamp(0.0, 89.9).to_radians().cos()
}

pub(crate) fn tan_slope(degrees: f32) -> f32 {
    degrees.clamp(0.0, 89.9).to_radians().tan()
}

pub(crate) fn path_length(points: &[Vec3]) -> f32 {
    let mut total = 0.0;
    for pair in points.windows(2) {
        total += pair[0].distance(pair[1]);
    }
    total
}
