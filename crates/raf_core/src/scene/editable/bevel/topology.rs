use super::{key, BevelOptions, EditableMeshData, EPS};
use glam::Vec3;
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Copy)]
pub(super) struct HalfEdge {
    pub(super) face: usize,
    pub(super) a: usize,
    pub(super) b: usize,
}
pub(super) struct Region {
    pub(super) faces: Vec<usize>,
    pub(super) corners: BTreeMap<usize, Vec3>,
    neighbors: BTreeMap<usize, (usize, usize)>,
    pub(super) normal: Vec3,
}
pub(super) struct Topology {
    pub(super) triangles: Vec<[usize; 3]>,
    pub(super) points: Vec<Vec3>,
    pub(super) edges: BTreeMap<(usize, usize), Vec<HalfEdge>>,
    pub(super) regions: Vec<Region>,
    pub(super) face_region: Vec<usize>,
    pub(super) cuts: BTreeSet<(usize, usize)>,
}
impl Topology {
    pub(super) fn new(
        mesh: &EditableMeshData,
        options: &BevelOptions,
        faces: &[u32],
    ) -> Result<Self, String> {
        let selected: BTreeSet<usize> = faces.iter().map(|f| *f as usize).collect();
        if selected.iter().any(|f| *f >= mesh.face_count()) {
            return Err("mesh.materials.invalid_selection".into());
        }
        let mut points = Vec::new();
        let mut buckets = BTreeMap::new();
        let remap: Vec<usize> = mesh
            .vertices
            .iter()
            .map(|p| {
                let bucket = p.map(|x| (x as f64 / EPS as f64).round() as i64);
                *buckets.entry(bucket).or_insert_with(|| {
                    points.push(Vec3::from_array(*p));
                    points.len() - 1
                })
            })
            .collect();
        let triangles: Vec<[usize; 3]> = mesh
            .indices
            .chunks_exact(3)
            .map(|t| {
                [
                    remap[t[0] as usize],
                    remap[t[1] as usize],
                    remap[t[2] as usize],
                ]
            })
            .collect();
        let normals: Vec<Vec3> = triangles
            .iter()
            .map(|t| {
                (points[t[1]] - points[t[0]])
                    .cross(points[t[2]] - points[t[0]])
                    .normalize_or_zero()
            })
            .collect();
        let mut edges: BTreeMap<(usize, usize), Vec<HalfEdge>> = BTreeMap::new();
        for (face, t) in triangles.iter().enumerate() {
            for i in 0..3 {
                let a = t[i];
                let b = t[(i + 1) % 3];
                edges
                    .entry(key(a, b))
                    .or_default()
                    .push(HalfEdge { face, a, b });
            }
        }
        if normals.iter().any(|n| *n == Vec3::ZERO)
            || edges
                .values()
                .any(|e| e.len() != 2 || e[0].a != e[1].b || e[0].b != e[1].a)
        {
            return Err("mesh.bevel.manifold_required".into());
        }
        let mut parents: Vec<usize> = (0..triangles.len()).collect();
        fn root(p: &[usize], mut i: usize) -> usize {
            while p[i] != i {
                i = p[i];
            }
            i
        }
        for e in edges.values() {
            let a = e[0].face;
            let b = e[1].face;
            if normals[a].dot(normals[b]) > 1.0 - EPS
                && mesh.face_material_slot(a) == mesh.face_material_slot(b)
            {
                let ra = root(&parents, a);
                let rb = root(&parents, b);
                parents[rb] = ra;
            }
        }
        let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for f in 0..triangles.len() {
            groups.entry(root(&parents, f)).or_default().push(f);
        }
        let mut regions = Vec::new();
        let mut face_region = vec![0; triangles.len()];
        for members in groups.into_values() {
            let members_set: BTreeSet<usize> = members.iter().copied().collect();
            let mut boundary = BTreeMap::new();
            for &f in &members {
                let t = triangles[f];
                for i in 0..3 {
                    let a = t[i];
                    let b = t[(i + 1) % 3];
                    if edges[&key(a, b)]
                        .iter()
                        .any(|e| !members_set.contains(&e.face))
                        && boundary.insert(a, b).is_some()
                    {
                        return Err("mesh.bevel.complex_region".into());
                    }
                }
            }
            // Independent boundary loops preserve holes and the source triangulation.
            let incoming: BTreeMap<_, _> = boundary.iter().map(|(&a, &b)| (b, a)).collect();
            if boundary.len() < 3 || !incoming.keys().eq(boundary.keys()) {
                return Err("mesh.bevel.complex_region".into());
            }
            let neighbors = boundary
                .into_iter()
                .map(|(v, b)| (v, (incoming[&v], b)))
                .collect();
            let normal = normals[members[0]];
            for &f in &members {
                face_region[f] = regions.len();
            }
            regions.push(Region {
                faces: members,
                neighbors,
                normal,
                corners: BTreeMap::new(),
            });
        }
        let threshold = options.angle_deg.to_radians().cos();
        let cut = |a: usize, b: usize| {
            let e = &edges[&key(a, b)];
            normals[e[0].face].dot(normals[e[1].face]) < threshold.min(1.0 - EPS)
                && face_region[e[0].face] != face_region[e[1].face]
                && (selected.is_empty()
                    || selected.contains(&e[0].face)
                    || selected.contains(&e[1].face))
        };
        if !edges.values().any(|e| cut(e[0].a, e[0].b)) {
            return Err("mesh.bevel.no_edges".into());
        }
        for region in &mut regions {
            for (&v, &(prev, next)) in &region.neighbors {
                let before = (points[v] - points[prev]).normalize();
                let after = (points[next] - points[v]).normalize();
                let n0 = region.normal.cross(before);
                let n1 = region.normal.cross(after);
                let w0 = if cut(prev, v) { options.width } else { 0.0 };
                let w1 = if cut(v, next) { options.width } else { 0.0 };
                let cosine = n0.dot(n1);
                let divisor = 1.0 - cosine * cosine;
                let offset = if divisor.abs() < EPS {
                    if cosine < 0.0 || w0 != w1 {
                        return Err("mesh.bevel.overlap".into());
                    }
                    n0 * w0
                } else {
                    n0 * ((w0 - cosine * w1) / divisor) + n1 * ((w1 - cosine * w0) / divisor)
                };
                if !offset.is_finite()
                    || offset.length()
                        > 0.45
                            * (points[v] - points[prev])
                                .length()
                                .min((points[next] - points[v]).length())
                {
                    return Err("mesh.bevel.overlap".into());
                }
                region.corners.insert(v, points[v] + offset);
            }
        }
        let cuts = edges.keys().copied().filter(|(a, b)| cut(*a, *b)).collect();
        Ok(Self {
            triangles,
            points,
            edges,
            regions,
            face_region,
            cuts,
        })
    }
}
