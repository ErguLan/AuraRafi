//! Mesh helpers for the transient PCB 3D projection.
//!
//! Outline extrusion, soldermask slabs and silkscreen strokes stay in
//! millimeters until the projector converts them to scene meters.

use glam::Vec2;
use raf_core::scene::EditableMeshData;

use super::scene_project::MM_TO_M;

const MAX_OUTLINE_POINTS: usize = 512;

/// Triangulates a closed simple contour and extrudes it between two heights.
pub fn extrude_outline_mm(
    closed: &[Vec2],
    y0_mm: f32,
    y1_mm: f32,
    origin: Vec2,
) -> Option<EditableMeshData> {
    let triangles = triangulate_closed(closed)?;
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let y0 = y0_mm * MM_TO_M;
    let y1 = y1_mm * MM_TO_M;

    let mut ring = closed.to_vec();
    if ring
        .first()
        .zip(ring.last())
        .is_some_and(|(a, b)| a.distance(*b) <= 0.01)
    {
        ring.pop();
    }
    let n = ring.len();
    if n < 3 {
        return None;
    }

    for point in &ring {
        vertices.push(local_vertex(*point, origin, y1));
    }
    for point in &ring {
        vertices.push(local_vertex(*point, origin, y0));
    }

    for [a, b, c] in &triangles {
        let ia = ring_index(&ring, *a)?;
        let ib = ring_index(&ring, *b)?;
        let ic = ring_index(&ring, *c)?;
        indices.extend_from_slice(&[ia as u32, ib as u32, ic as u32]);
        indices.extend_from_slice(&[(ia + n) as u32, (ic + n) as u32, (ib + n) as u32]);
    }

    for i in 0..n {
        let j = (i + 1) % n;
        let top_i = i as u32;
        let top_j = j as u32;
        let bot_i = (i + n) as u32;
        let bot_j = (j + n) as u32;
        indices.extend_from_slice(&[top_i, bot_i, top_j, top_j, bot_i, bot_j]);
    }

    EditableMeshData::new(vertices, indices).ok()
}

pub fn triangulate_closed(closed: &[Vec2]) -> Option<Vec<[Vec2; 3]>> {
    if closed.len() < 4
        || closed.len() > MAX_OUTLINE_POINTS + 1
        || closed.iter().any(|point| !point.is_finite())
        || closed.first()?.distance(*closed.last()?) > 0.01
    {
        return None;
    }
    let mut points = closed[..closed.len() - 1].to_vec();
    points.dedup_by(|a, b| a.distance_squared(*b) < 0.000001);
    let n = points.len();
    if n < 3 {
        return None;
    }
    for i in 0..n {
        for j in i + 1..n {
            if j == i + 1 || (i == 0 && j == n - 1) {
                continue;
            }
            let (a, b, c, d) = (
                points[i],
                points[(i + 1) % n],
                points[j],
                points[(j + 1) % n],
            );
            let bounds_overlap = a.min(b).cmple(c.max(d)).all() && c.min(d).cmple(a.max(b)).all();
            if bounds_overlap
                && cross(a, b, c) * cross(a, b, d) <= 0.0
                && cross(c, d, a) * cross(c, d, b) <= 0.0
            {
                return None;
            }
        }
    }
    let area = (0..n)
        .map(|i| points[i].perp_dot(points[(i + 1) % n]))
        .sum::<f32>();
    if area.abs() <= 0.000001 {
        return None;
    }
    let winding = area.signum();
    let mut remaining = (0..n).collect::<Vec<_>>();
    let mut triangles = Vec::with_capacity(n - 2);
    while remaining.len() > 3 {
        let mut ear = None;
        for k in 0..remaining.len() {
            let a = points[remaining[(k + remaining.len() - 1) % remaining.len()]];
            let b = points[remaining[k]];
            let c = points[remaining[(k + 1) % remaining.len()]];
            if cross(a, b, c) * winding <= 0.000001 {
                continue;
            }
            if remaining.iter().any(|&index| {
                let p = points[index];
                p != a
                    && p != b
                    && p != c
                    && cross(a, b, p) * winding >= -0.000001
                    && cross(b, c, p) * winding >= -0.000001
                    && cross(c, a, p) * winding >= -0.000001
            }) {
                continue;
            }
            ear = Some((k, [a, b, c]));
            break;
        }
        let (index, triangle) = ear?;
        triangles.push(triangle);
        remaining.remove(index);
    }
    triangles.push([
        points[remaining[0]],
        points[remaining[1]],
        points[remaining[2]],
    ]);
    Some(triangles)
}

fn local_vertex(point: Vec2, origin: Vec2, y: f32) -> [f32; 3] {
    [
        (point.x - origin.x) * MM_TO_M,
        y,
        (point.y - origin.y) * MM_TO_M,
    ]
}

fn ring_index(ring: &[Vec2], point: Vec2) -> Option<usize> {
    ring.iter()
        .position(|candidate| candidate.distance_squared(point) <= 0.000001)
}

fn cross(a: Vec2, b: Vec2, c: Vec2) -> f32 {
    (b - a).perp_dot(c - a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangle_outline_extrudes_to_a_closed_slab() {
        let outline = [
            Vec2::new(0.0, 0.0),
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(0.0, 10.0),
            Vec2::new(0.0, 0.0),
        ];
        let mesh = extrude_outline_mm(&outline, 0.0, 1.6, Vec2::new(10.0, 5.0)).unwrap();
        assert!(mesh.triangle_count() >= 12);
        let (min, max) = mesh.bounds().unwrap();
        assert!((max.y - min.y - 0.0016).abs() < 0.0002);
    }
}
