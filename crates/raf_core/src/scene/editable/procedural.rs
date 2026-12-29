//! Bounded, deterministic solid modeling. Coordinates are local meters, Y is up.
use super::{EditableMeshData, MAX_EDITABLE_TRIANGLES, MAX_EDITABLE_VERTICES};
use glam::{Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};

pub mod schemas;

const MAX_PROFILE: usize = 128;
const MAX_PATH: usize = 128;
const EPS: f32 = 1e-6;
fn yes() -> bool {
    true
}
fn segments() -> u16 {
    32
}
fn corner_segments() -> u16 {
    4
}
fn spline_samples() -> u16 {
    8
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum MeshRecipe {
    /// Simple CCW XY outline, extruded along centered Z. Concave outlines are supported.
    Extrude {
        profile: Vec<[f32; 2]>,
        depth: f32,
        #[serde(default = "yes")]
        caps: bool,
        /// Optional clockwise or counter-clockwise hole outlines inside `profile`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        holes: Vec<Vec<[f32; 2]>>,
    },
    /// Radius/height profile, with strictly increasing height, revolved about Y.
    #[serde(alias = "lathe")]
    Revolve {
        profile: Vec<[f32; 2]>,
        #[serde(default = "segments")]
        segments: u16,
        #[serde(default = "yes")]
        caps: bool,
    },
    /// CCW section transported along a polyline without resetting its frame at every point.
    Sweep {
        profile: Vec<[f32; 2]>,
        path: Vec<[f32; 3]>,
        #[serde(default = "yes")]
        caps: bool,
        /// When true, `path` is treated as Catmull-Rom control points.
        #[serde(default)]
        spline: bool,
        /// Samples per spline span. Ignored when `spline` is false.
        #[serde(default = "spline_samples")]
        samples: u16,
    },
    /// A rounded solid, not an arbitrary-topology bevel modifier.
    RoundedBox {
        size: [f32; 3],
        radius: f32,
        #[serde(default = "corner_segments")]
        segments: u16,
    },
}

impl MeshRecipe {
    pub fn generate(&self) -> Result<EditableMeshData, String> {
        let mut builder = Builder::default();
        match self {
            Self::Extrude {
                profile,
                depth,
                caps,
                holes,
            } => extrude(&mut builder, profile, *depth, *caps, holes)?,
            Self::Revolve {
                profile,
                segments,
                caps,
            } => revolve(&mut builder, profile, *segments, *caps)?,
            Self::Sweep {
                profile,
                path,
                caps,
                spline,
                samples,
            } => {
                let path = if *spline {
                    densify_spline(path, *samples)?
                } else {
                    path.clone()
                };
                sweep(&mut builder, profile, &path, *caps)?
            }
            Self::RoundedBox {
                size,
                radius,
                segments,
            } => rounded_box(&mut builder, *size, *radius, *segments)?,
        }
        builder.mesh.recipe = Some(self.clone());
        builder.mesh.validate()?;
        if builder.mesh.triangle_count() == 0 {
            return Err("Recipe produced no surface.".into());
        }
        Ok(builder.mesh)
    }
}

#[derive(Default)]
struct Builder {
    mesh: EditableMeshData,
}
impl Builder {
    fn vertex(&mut self, p: Vec3, normal: Vec3, uv: [f32; 2]) -> Result<u32, String> {
        if self.mesh.vertices.len() >= MAX_EDITABLE_VERTICES || !p.is_finite() {
            return Err("Recipe exceeds the vertex or coordinate budget.".into());
        }
        let id = self.mesh.vertices.len() as u32;
        self.mesh.vertices.push(p.to_array());
        self.mesh
            .normals
            .push(normal.normalize_or_zero().to_array());
        self.mesh.uvs.push(uv);
        Ok(id)
    }
    fn triangle(&mut self, a: u32, b: u32, c: u32, group: &str) -> Result<(), String> {
        let point = |i: u32| Vec3::from_array(self.mesh.vertices[i as usize]);
        if (point(b) - point(a))
            .cross(point(c) - point(a))
            .length_squared()
            < 1e-14
        {
            return Ok(());
        }
        if self.mesh.triangle_count() >= MAX_EDITABLE_TRIANGLES {
            return Err("Recipe exceeds the triangle budget.".into());
        }
        let face = self.mesh.triangle_count() as u32;
        self.mesh.indices.extend_from_slice(&[a, b, c]);
        self.mesh
            .face_groups
            .entry(group.into())
            .or_default()
            .push(face);
        Ok(())
    }
    fn quad(
        &mut self,
        p: [Vec3; 4],
        normals: [Vec3; 4],
        uv: [[f32; 2]; 4],
        group: &str,
    ) -> Result<(), String> {
        let mut ids = [0; 4];
        for i in 0..4 {
            ids[i] = self.vertex(p[i], normals[i], uv[i])?;
        }
        self.triangle(ids[0], ids[1], ids[2], group)?;
        self.triangle(ids[0], ids[2], ids[3], group)
    }
}

fn finite_positive(v: f32, name: &str) -> Result<(), String> {
    if !v.is_finite() || v <= EPS || v > 100_000.0 {
        return Err(format!("{name} must be finite, positive and <= 100000."));
    }
    Ok(())
}

fn outline(raw: &[[f32; 2]]) -> Result<Vec<Vec2>, String> {
    if !(3..=MAX_PROFILE).contains(&raw.len()) {
        return Err("Profile requires 3..128 points without a repeated closing point.".into());
    }
    let mut p: Vec<_> = raw.iter().map(|v| Vec2::from_array(*v)).collect();
    if p.iter()
        .any(|v| !v.is_finite() || v.abs().max_element() > 100_000.0)
    {
        return Err("Profile coordinates exceed the finite local-meter budget.".into());
    }
    for i in 0..p.len() {
        if p[i].distance_squared(p[(i + 1) % p.len()]) <= EPS * EPS {
            return Err("Profile has a repeated adjacent point.".into());
        }
        for j in i + 1..p.len() {
            if j == i + 1 || (i == 0 && j == p.len() - 1) {
                continue;
            }
            if segments_intersect(p[i], p[(i + 1) % p.len()], p[j], p[(j + 1) % p.len()]) {
                return Err("Self-intersecting profiles are not supported.".into());
            }
        }
    }
    let area = (0..p.len())
        .map(|i| p[i].perp_dot(p[(i + 1) % p.len()]))
        .sum::<f32>();
    if area.abs() < EPS {
        return Err("Profile has no area.".into());
    }
    if area < 0.0 {
        p.reverse();
    }
    Ok(p)
}

fn segments_intersect(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let orient = |p: Vec2, q: Vec2, r: Vec2| (q - p).perp_dot(r - p);
    let on = |p: Vec2, q: Vec2, r: Vec2| {
        orient(p, q, r).abs() <= EPS
            && r.x >= p.x.min(q.x) - EPS
            && r.x <= p.x.max(q.x) + EPS
            && r.y >= p.y.min(q.y) - EPS
            && r.y <= p.y.max(q.y) + EPS
    };
    (orient(a, b, c) * orient(a, b, d) < 0.0 && orient(c, d, a) * orient(c, d, b) < 0.0)
        || on(a, b, c)
        || on(a, b, d)
        || on(c, d, a)
        || on(c, d, b)
}

pub(crate) fn triangulate(p: &[Vec2]) -> Result<Vec<[usize; 3]>, String> {
    let mut ring: Vec<_> = (0..p.len()).collect();
    let mut triangles = Vec::with_capacity(p.len() - 2);
    while ring.len() > 3 {
        let mut ear = None;
        for i in 0..ring.len() {
            let a = ring[(i + ring.len() - 1) % ring.len()];
            let b = ring[i];
            let c = ring[(i + 1) % ring.len()];
            if (p[b] - p[a]).perp_dot(p[c] - p[b]) <= EPS {
                continue;
            }
            let inside = |v: Vec2| {
                (p[b] - p[a]).perp_dot(v - p[a]) >= -EPS
                    && (p[c] - p[b]).perp_dot(v - p[b]) >= -EPS
                    && (p[a] - p[c]).perp_dot(v - p[c]) >= -EPS
            };
            if ring.iter().any(|&v| {
                let point = p[v];
                let coincident = point.distance_squared(p[a]) <= EPS * EPS
                    || point.distance_squared(p[b]) <= EPS * EPS
                    || point.distance_squared(p[c]) <= EPS * EPS;
                !coincident && inside(point)
            }) {
                continue;
            }
            ear = Some((i, [a, b, c]));
            break;
        }
        let Some((i, tri)) = ear else {
            if let Some(index) = (0..ring.len()).find(|&i| {
                let a = p[ring[(i + ring.len() - 1) % ring.len()]];
                let b = p[ring[i]];
                let c = p[ring[(i + 1) % ring.len()]];
                (b - a).perp_dot(c - b).abs() <= EPS
            }) {
                ring.remove(index);
                continue;
            }
            return Err(
                "Profile cannot be triangulated; remove collinear or intersecting edges.".into(),
            );
        };
        triangles.push(tri);
        ring.remove(i);
    }
    triangles.push([ring[0], ring[1], ring[2]]);
    Ok(triangles)
}

fn cap(
    b: &mut Builder,
    p: &[Vec2],
    origin: Vec3,
    u: Vec3,
    v: Vec3,
    forward: bool,
    group: &str,
) -> Result<(), String> {
    let n = u.cross(v).normalize() * if forward { 1.0 } else { -1.0 };
    let ids = p
        .iter()
        .map(|point| b.vertex(origin + u * point.x + v * point.y, n, point.to_array()))
        .collect::<Result<Vec<_>, _>>()?;
    for [a, mut c, mut d] in triangulate(p)? {
        if !forward {
            std::mem::swap(&mut c, &mut d);
        }
        b.triangle(ids[a], ids[c], ids[d], group)?;
    }
    Ok(())
}

fn extrude(
    b: &mut Builder,
    raw: &[[f32; 2]],
    depth: f32,
    caps: bool,
    holes: &[Vec<[f32; 2]>],
) -> Result<(), String> {
    finite_positive(depth, "depth")?;
    let p = outline(raw)?;
    let mut hole_rings = holes
        .iter()
        .map(|hole| outline(hole))
        .collect::<Result<Vec<_>, _>>()?;
    for hole in &mut hole_rings {
        hole.reverse();
        if hole.iter().any(|point| !point_in_ring(&p, *point)) {
            return Err("Each extrude hole must lie inside the outer profile.".into());
        }
    }
    emit_extrude_walls(b, &p, depth, "side")?;
    for (index, hole) in hole_rings.iter().enumerate() {
        emit_extrude_walls(b, hole, depth, &format!("hole_{index}"))?;
    }
    if caps {
        cap_with_holes(
            b,
            &p,
            &hole_rings,
            Vec3::Z * -depth * 0.5,
            false,
            "start_cap",
        )?;
        cap_with_holes(b, &p, &hole_rings, Vec3::Z * depth * 0.5, true, "end_cap")?;
    }
    Ok(())
}

fn emit_extrude_walls(b: &mut Builder, p: &[Vec2], depth: f32, group: &str) -> Result<(), String> {
    for i in 0..p.len() {
        let j = (i + 1) % p.len();
        let edge = p[j] - p[i];
        let n = Vec3::new(edge.y, -edge.x, 0.0).normalize();
        let a = p[i].extend(-depth * 0.5);
        let c = p[j].extend(-depth * 0.5);
        b.quad(
            [a, c, c + Vec3::Z * depth, a + Vec3::Z * depth],
            [n; 4],
            [
                [0.0, 0.0],
                [edge.length(), 0.0],
                [edge.length(), depth],
                [0.0, depth],
            ],
            group,
        )?;
    }
    Ok(())
}

fn cap_with_holes(
    b: &mut Builder,
    outer: &[Vec2],
    holes: &[Vec<Vec2>],
    origin: Vec3,
    forward: bool,
    group: &str,
) -> Result<(), String> {
    if holes.is_empty() {
        return cap(b, outer, origin, Vec3::X, Vec3::Y, forward, group);
    }
    let n = Vec3::Z * if forward { 1.0 } else { -1.0 };
    for tri in triangulate_with_holes(outer, holes)? {
        let mut ids = [0; 3];
        for (slot, point) in tri.iter().enumerate() {
            ids[slot] = b.vertex(
                origin + Vec3::X * point.x + Vec3::Y * point.y,
                n,
                point.to_array(),
            )?;
        }
        if !forward {
            ids.swap(1, 2);
        }
        b.triangle(ids[0], ids[1], ids[2], group)?;
    }
    Ok(())
}

fn triangulate_with_holes(outer: &[Vec2], holes: &[Vec<Vec2>]) -> Result<Vec<[Vec2; 3]>, String> {
    let mut ring = outer.to_vec();
    let mut pending = holes.to_vec();
    pending.sort_by(|a, b| {
        let ax = a.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
        let bx = b.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
        bx.partial_cmp(&ax).unwrap_or(std::cmp::Ordering::Equal)
    });
    for hole in pending {
        ring = bridge_hole(&ring, &hole)?;
    }
    let triangles = triangulate(&ring)?;
    Ok(triangles
        .into_iter()
        .map(|[a, b, c]| [ring[a], ring[b], ring[c]])
        .collect())
}

fn bridge_hole(outer: &[Vec2], hole: &[Vec2]) -> Result<Vec<Vec2>, String> {
    let (hi, _) = hole
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
        .ok_or_else(|| "Hole has no vertices.".to_string())?;
    let hole_point = hole[hi];
    let mut best: Option<(usize, f32)> = None;
    for (oi, outer_point) in outer.iter().enumerate() {
        if outer_point.x + EPS < hole_point.x {
            continue;
        }
        if !bridge_visible(outer, hole, hole_point, *outer_point) {
            continue;
        }
        let distance = hole_point.distance_squared(*outer_point);
        if best.is_none_or(|(_, current)| distance < current) {
            best = Some((oi, distance));
        }
    }
    let oi = best
        .map(|(index, _)| index)
        .ok_or_else(|| "Hole bridge could not find a visible outer vertex.".to_string())?;
    let mut ring = Vec::with_capacity(outer.len() + hole.len() + 2);
    ring.extend_from_slice(&outer[..=oi]);
    for offset in 0..hole.len() {
        ring.push(hole[(hi + offset) % hole.len()]);
    }
    ring.push(hole[hi]);
    ring.extend_from_slice(&outer[oi..]);
    Ok(ring)
}

fn point_in_ring(ring: &[Vec2], point: Vec2) -> bool {
    let mut inside = false;
    for i in 0..ring.len() {
        let a = ring[i];
        let b = ring[(i + 1) % ring.len()];
        let crosses = (a.y > point.y) != (b.y > point.y)
            && point.x < (b.x - a.x) * (point.y - a.y) / (b.y - a.y + EPS) + a.x;
        if crosses {
            inside = !inside;
        }
    }
    inside
}

fn bridge_visible(outer: &[Vec2], hole: &[Vec2], from: Vec2, to: Vec2) -> bool {
    let hits = |ring: &[Vec2]| {
        (0..ring.len()).any(|i| {
            let a = ring[i];
            let b = ring[(i + 1) % ring.len()];
            if a.distance_squared(from) <= EPS * EPS
                || b.distance_squared(from) <= EPS * EPS
                || a.distance_squared(to) <= EPS * EPS
                || b.distance_squared(to) <= EPS * EPS
            {
                return false;
            }
            segments_intersect(from, to, a, b)
        })
    };
    !hits(outer) && !hits(hole)
}

fn densify_spline(path: &[[f32; 3]], samples: u16) -> Result<Vec<[f32; 3]>, String> {
    if !(2..=MAX_PATH).contains(&path.len()) {
        return Err("Spline sweep requires 2..128 control points.".into());
    }
    if !(2..=32).contains(&samples) {
        return Err("Spline samples must be 2..=32 per span.".into());
    }
    let points: Vec<Vec3> = path.iter().copied().map(Vec3::from_array).collect();
    if points.iter().any(|point| !point.is_finite()) {
        return Err("Spline path contains a non-finite point.".into());
    }
    let mut dense = Vec::new();
    for i in 0..points.len() - 1 {
        let p0 = points[i.saturating_sub(1)];
        let p1 = points[i];
        let p2 = points[i + 1];
        let p3 = points[(i + 2).min(points.len() - 1)];
        for sample in 0..samples {
            let t = sample as f32 / samples as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let point = 0.5
                * ((2.0 * p1)
                    + (-p0 + p2) * t
                    + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
                    + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3);
            dense.push(point.to_array());
        }
    }
    dense.push(points[points.len() - 1].to_array());
    if dense.len() > 512 {
        return Err("Spline sweep exceeded 512 sampled path points.".into());
    }
    Ok(dense)
}

fn revolve(b: &mut Builder, raw: &[[f32; 2]], segments: u16, caps: bool) -> Result<(), String> {
    if !(2..=MAX_PROFILE).contains(&raw.len()) || !(3..=128).contains(&segments) {
        return Err("Revolve requires 2..128 radius/height points and 3..128 segments.".into());
    }
    if raw.iter().any(|p| {
        !p[0].is_finite()
            || !p[1].is_finite()
            || p[0] < 0.0
            || p[0] > 100_000.0
            || p[1].abs() > 100_000.0
    }) || raw.windows(2).any(|p| p[1][1] - p[0][1] <= EPS)
        || raw.iter().all(|p| p[0] <= EPS)
    {
        return Err("Revolve radii must be nonnegative and heights strictly increasing.".into());
    }
    for row in raw.windows(2) {
        let [r0, y0] = row[0];
        let [r1, y1] = row[1];
        for i in 0..segments {
            let angle = |i: u16| std::f32::consts::TAU * i as f32 / segments as f32;
            let position = |r: f32, y: f32, t: f32| Vec3::new(r * t.cos(), y, r * t.sin());
            let normal =
                |t: f32| Vec3::new((y1 - y0) * t.cos(), r0 - r1, (y1 - y0) * t.sin()).normalize();
            let t = angle(i);
            let next = angle(i + 1);
            b.quad(
                [
                    position(r0, y0, t),
                    position(r1, y1, t),
                    position(r1, y1, next),
                    position(r0, y0, next),
                ],
                [normal(t), normal(t), normal(next), normal(next)],
                [
                    [i as f32 / segments as f32, y0],
                    [i as f32 / segments as f32, y1],
                    [(i + 1) as f32 / segments as f32, y1],
                    [(i + 1) as f32 / segments as f32, y0],
                ],
                "side",
            )?;
        }
    }
    if caps {
        for (point, top, group) in [
            (raw[0], false, "start_cap"),
            (*raw.last().unwrap(), true, "end_cap"),
        ] {
            let [r, y] = point;
            if r <= EPS {
                continue;
            }
            let n = if top { Vec3::Y } else { Vec3::NEG_Y };
            let center = b.vertex(Vec3::new(0.0, y, 0.0), n, [0.5, 0.5])?;
            for i in 0..segments {
                let mut ids = [0; 2];
                for (slot, j) in [i, i + 1].into_iter().enumerate() {
                    let a = std::f32::consts::TAU * j as f32 / segments as f32;
                    ids[slot] = b.vertex(
                        Vec3::new(r * a.cos(), y, r * a.sin()),
                        n,
                        [0.5 + 0.5 * a.cos(), 0.5 + 0.5 * a.sin()],
                    )?;
                }
                if top {
                    ids.swap(0, 1);
                }
                b.triangle(center, ids[0], ids[1], group)?;
            }
        }
    }
    Ok(())
}

fn sweep(b: &mut Builder, raw: &[[f32; 2]], path: &[[f32; 3]], caps: bool) -> Result<(), String> {
    let p = outline(raw)?;
    if !(2..=512).contains(&path.len()) {
        return Err("Sweep requires 2..512 path points.".into());
    }
    let path: Vec<_> = path.iter().map(|p| Vec3::from_array(*p)).collect();
    if path
        .iter()
        .any(|p| !p.is_finite() || p.abs().max_element() > 100_000.0)
        || path
            .windows(2)
            .any(|p| p[0].distance_squared(p[1]) < EPS * EPS)
    {
        return Err("Sweep path contains invalid or repeated points.".into());
    }
    let tangent = |i: usize| {
        if i == 0 {
            path[1] - path[0]
        } else if i + 1 == path.len() {
            path[i] - path[i - 1]
        } else {
            path[i + 1] - path[i - 1]
        }
    };
    let mut previous = tangent(0).normalize();
    let axis = if previous.dot(Vec3::Y).abs() < 0.9 {
        Vec3::Y
    } else {
        Vec3::X
    };
    let mut u = axis.cross(previous).normalize();
    let mut v = previous.cross(u).normalize();
    let mut frames = Vec::with_capacity(path.len());
    let mut distances = vec![0.0];
    for i in 0..path.len() {
        let t = tangent(i).normalize_or_zero();
        if t == Vec3::ZERO || previous.dot(t) < -0.95 {
            return Err("Sweep cannot reverse direction at a single corner.".into());
        }
        let rotation = Quat::from_rotation_arc(previous, t);
        u = rotation * u;
        v = rotation * v;
        frames.push((u, v));
        previous = t;
        if i > 0 {
            distances.push(distances[i - 1] + path[i].distance(path[i - 1]));
        }
    }
    for row in 0..path.len() - 1 {
        let (u0, v0) = frames[row];
        let (u1, v1) = frames[row + 1];
        for i in 0..p.len() {
            let j = (i + 1) % p.len();
            let edge = p[j] - p[i];
            let normal = Vec2::new(edge.y, -edge.x).normalize();
            let point = |row: usize, u: Vec3, v: Vec3, p: Vec2| path[row] + u * p.x + v * p.y;
            let n0 = u0 * normal.x + v0 * normal.y;
            let n1 = u1 * normal.x + v1 * normal.y;
            b.quad(
                [
                    point(row, u0, v0, p[i]),
                    point(row, u0, v0, p[j]),
                    point(row + 1, u1, v1, p[j]),
                    point(row + 1, u1, v1, p[i]),
                ],
                [n0, n0, n1, n1],
                [
                    [0.0, distances[row]],
                    [edge.length(), distances[row]],
                    [edge.length(), distances[row + 1]],
                    [0.0, distances[row + 1]],
                ],
                "side",
            )?;
        }
    }
    if caps {
        cap(b, &p, path[0], frames[0].0, frames[0].1, false, "start_cap")?;
        let i = path.len() - 1;
        cap(b, &p, path[i], frames[i].0, frames[i].1, true, "end_cap")?;
    }
    Ok(())
}

fn rounded_box(b: &mut Builder, size: [f32; 3], radius: f32, segments: u16) -> Result<(), String> {
    for s in size {
        finite_positive(s, "size")?;
    }
    if !radius.is_finite()
        || radius <= EPS
        || radius > size.into_iter().fold(f32::INFINITY, f32::min) * 0.5
        || !(1..=12).contains(&segments)
    {
        return Err("Rounded box radius must be positive and <= half the smallest dimension; segments=1..12.".into());
    }
    let half = Vec3::from_array(size) * 0.5;
    let inner = half - Vec3::splat(radius);
    for (normal, u, v, group) in [
        (Vec3::X, Vec3::NEG_Z, Vec3::Y, "right"),
        (Vec3::NEG_X, Vec3::Z, Vec3::Y, "left"),
        (Vec3::Y, Vec3::X, Vec3::NEG_Z, "top"),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z, "bottom"),
        (Vec3::Z, Vec3::X, Vec3::Y, "front"),
        (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y, "back"),
    ] {
        let hu = u.abs().dot(half);
        let hv = v.abs().dot(half);
        let hn = normal.abs().dot(half);
        let coordinates = |h: f32| {
            let mut a = Vec::new();
            for i in 0..=segments {
                a.push(-h + radius * i as f32 / segments as f32);
            }
            for i in 0..=segments {
                a.push(h - radius + radius * i as f32 / segments as f32);
            }
            a.dedup_by(|a, b| (*a - *b).abs() < EPS);
            a
        };
        let xs = coordinates(hu);
        let ys = coordinates(hv);
        let base = b.mesh.vertices.len() as u32;
        for y in &ys {
            for x in &xs {
                let p = normal * hn + u * *x + v * *y;
                let q = p.clamp(-inner, inner);
                let n = (p - q).normalize();
                b.vertex(
                    q + n * radius,
                    n,
                    [(*x + hu) / (2.0 * hu), (*y + hv) / (2.0 * hv)],
                )?;
            }
        }
        for y in 0..ys.len() - 1 {
            for x in 0..xs.len() - 1 {
                let a = base + (y * xs.len() + x) as u32;
                let c = a + xs.len() as u32;
                b.triangle(a, a + 1, c + 1, group)?;
                b.triangle(a, c + 1, c, group)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recipes_are_bounded_uv_mapped_outward_and_round_trip() {
        let outline = vec![[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
        for recipe in [
            MeshRecipe::Extrude {
                profile: outline.clone(),
                depth: 0.4,
                caps: true,
                holes: Vec::new(),
            },
            MeshRecipe::Revolve {
                profile: vec![[0.7, 0.0], [0.7, 1.0], [0.2, 1.3], [0.2, 1.7]],
                segments: 24,
                caps: true,
            },
            MeshRecipe::Sweep {
                profile: outline,
                path: vec![[0.0, 0.0, 0.0], [0.0, 0.0, 2.0], [0.5, 0.0, 3.0]],
                caps: true,
                spline: false,
                samples: 8,
            },
            MeshRecipe::RoundedBox {
                size: [2.0, 1.0, 3.0],
                radius: 0.15,
                segments: 4,
            },
        ] {
            let mesh = recipe.generate().unwrap();
            mesh.validate().unwrap();
            assert_eq!(mesh.uvs.len(), mesh.vertices.len());
            for t in mesh.indices.chunks_exact(3) {
                let p = |i: u32| Vec3::from_array(mesh.vertices[i as usize]);
                let n = t
                    .iter()
                    .map(|i| Vec3::from_array(mesh.normals[*i as usize]))
                    .sum::<Vec3>();
                assert!((p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).dot(n) > 0.0);
            }
            let encoded = ron::to_string(&mesh).unwrap();
            let loaded: EditableMeshData = ron::from_str(&encoded).unwrap();
            assert_eq!(mesh, loaded);
        }
    }
    #[test]
    fn invalid_profiles_and_excessive_segments_are_rejected() {
        assert!(MeshRecipe::Extrude {
            profile: vec![[0.0, 0.0], [1.0, 1.0], [0.0, 1.0], [1.0, 0.0]],
            depth: 1.0,
            caps: true,
            holes: Vec::new(),
        }
        .generate()
        .is_err());
        assert!(MeshRecipe::Revolve {
            profile: vec![[1.0, 0.0], [1.0, 1.0]],
            segments: 65535,
            caps: true
        }
        .generate()
        .is_err());
    }

    #[test]
    fn extrude_with_a_rectangular_hole_builds_caps() {
        let mesh = MeshRecipe::Extrude {
            profile: vec![[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]],
            depth: 0.4,
            caps: true,
            holes: vec![vec![[-0.4, -0.4], [0.4, -0.4], [0.4, 0.4], [-0.4, 0.4]]],
        }
        .generate()
        .expect("holed extrusion");
        assert!(mesh.face_count() > 12);
        assert!(mesh.face_groups.contains_key("hole_0"));
    }
}
