use super::emit::Emitter;
use super::topology::{Region, Topology};
use super::{basis, key, BevelOptions, EditableMeshData, DEFAULT_SLOT, EPS};
use glam::Vec3;
use std::collections::BTreeMap;
pub(super) fn build(
    mesh: &EditableMeshData,
    options: &BevelOptions,
    topology: &Topology,
) -> Result<EditableMeshData, String> {
    let points = &topology.points;
    let regions = &topology.regions;
    let edges = &topology.edges;
    let face_region = &topology.face_region;
    let cut = |a, b| topology.cuts.contains(&key(a, b));
    let mut output = Emitter::new(mesh);
    let mut corners: Vec<Vec<(Vec3, Vec3)>> = vec![Vec::new(); points.len()];
    let mut corner_normals = vec![Vec3::ZERO; points.len()];
    let mut corner_slots = vec![DEFAULT_SLOT; points.len()];
    for region in regions {
        for (&vertex, &position) in &region.corners {
            corners[vertex].push((position, region.normal));
            corner_normals[vertex] += region.normal;
            corner_slots[vertex] = mesh.face_material_slot(region.faces[0]);
        }
        for &face in &region.faces {
            let p = topology.triangles[face]
                .map(|v| region.corners.get(&v).copied().unwrap_or(points[v]));
            if (p[1] - p[0]).cross(p[2] - p[0]).dot(region.normal) <= EPS * EPS {
                return Err("mesh.bevel.overlap".into());
            }
            output.triangle(
                p,
                [region.normal; 3],
                mesh.face_material_slot(face),
                Some(face),
                "surface",
            )?;
        }
    }
    for e in edges.values() {
        let a = e[0].a;
        let b = e[0].b;
        if !cut(a, b) {
            continue;
        }
        let ra = &regions[face_region[e[0].face]];
        let rb = &regions[face_region[e[1].face]];
        let at = |r: &Region, id| {
            r.corners
                .get(&id)
                .copied()
                .ok_or("mesh.bevel.complex_region")
        };
        let (a0, a1, b0, b1) = (at(ra, a)?, at(rb, a)?, at(ra, b)?, at(rb, b)?);
        let slot = options
            .material_slot
            .unwrap_or(mesh.face_material_slot(e[0].face));
        let arc = |p: Vec3, q: Vec3, c: Vec3, t: f32| {
            p * (1.0 - t) * (1.0 - t) + c * (2.0 * t * (1.0 - t)) + q * t * t
        };
        for s in 0..options.segments {
            let t0 = s as f32 / options.segments as f32;
            let t1 = (s + 1) as f32 / options.segments as f32;
            let pa = arc(a0, a1, points[a], t0);
            let qa = arc(a0, a1, points[a], t1);
            let pb = arc(b0, b1, points[b], t0);
            let qb = arc(b0, b1, points[b], t1);
            let n0 = ra.normal.lerp(rb.normal, t0).normalize_or_zero();
            let n1 = ra.normal.lerp(rb.normal, t1).normalize_or_zero();
            output.triangle([pa, pb, qb], [n0, n0, n1], slot, None, "bevel")?;
            output.triangle([pa, qb, qa], [n0, n1, n1], slot, None, "bevel")?;
            corners[a].extend([(pa, n0), (qa, n1)]);
            corners[b].extend([(pb, n0), (qb, n1)]);
        }
    }
    for (id, mut ring) in corners.into_iter().enumerate() {
        let n = corner_normals[id].normalize_or_zero();
        if n == Vec3::ZERO {
            continue;
        }
        let center = ring.iter().map(|p| p.0).sum::<Vec3>() / ring.len().max(1) as f32;
        let (u, v) = basis(n);
        ring.sort_by(|a, b| {
            let a = a.0 - center;
            let b = b.0 - center;
            a.dot(v)
                .atan2(a.dot(u))
                .total_cmp(&b.dot(v).atan2(b.dot(u)))
        });
        ring.dedup_by(|a, b| a.0.distance_squared(b.0) < EPS * EPS);
        if ring.len() < 3 {
            continue;
        }
        for i in 0..ring.len() {
            let j = (i + 1) % ring.len();
            output.triangle(
                [center, ring[i].0, ring[j].0],
                [n, ring[i].1, ring[j].1],
                options.material_slot.unwrap_or(corner_slots[id]),
                None,
                "bevel_corner",
            )?;
        }
    }
    output.mesh.revision = mesh.revision.wrapping_add(1).max(1);
    output.mesh.validate()?;
    require_closed(&output.mesh)?;
    Ok(output.mesh)
}
fn require_closed(mesh: &EditableMeshData) -> Result<(), String> {
    let mut counts = BTreeMap::new();
    let point = |i: u32| mesh.vertices[i as usize].map(|x| (x as f64 / EPS as f64).round() as i64);
    for t in mesh.indices.chunks_exact(3) {
        for i in 0..3 {
            let a = point(t[i]);
            let b = point(t[(i + 1) % 3]);
            if a == b {
                return Err("mesh.bevel.overlap".into());
            }
            let entry = counts.entry((a.min(b), a.max(b))).or_insert((0usize, 0i32));
            entry.0 += 1;
            entry.1 += if a < b { 1 } else { -1 };
        }
    }
    if counts
        .values()
        .any(|(count, balance)| *count != 2 || *balance != 0)
    {
        return Err("mesh.bevel.overlap".into());
    }
    Ok(())
}
