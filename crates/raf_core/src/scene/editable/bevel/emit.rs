use super::{basis, EditableMeshData, EPS, MAX_EDITABLE_TRIANGLES, MAX_EDITABLE_VERTICES};
use glam::{Vec2, Vec3};
pub(super) struct Emitter<'a> {
    pub(super) mesh: EditableMeshData,
    source: &'a EditableMeshData,
    groups: Vec<Vec<&'a str>>,
}
impl<'a> Emitter<'a> {
    pub(super) fn new(source: &'a EditableMeshData) -> Self {
        let mut groups = vec![Vec::new(); source.face_count()];
        for (name, faces) in &source.face_groups {
            for &face in faces {
                groups[face as usize].push(name.as_str());
            }
        }
        Self {
            mesh: EditableMeshData {
                material_slots: source.material_slots.clone(),
                ..Default::default()
            },
            source,
            groups,
        }
    }
    pub(super) fn triangle(
        &mut self,
        mut p: [Vec3; 3],
        mut n: [Vec3; 3],
        slot: u16,
        source: Option<usize>,
        group: &str,
    ) -> Result<(), String> {
        let cross = (p[1] - p[0]).cross(p[2] - p[0]);
        if cross.length_squared() < EPS * EPS * EPS {
            return Ok(());
        }
        if cross.dot(n.iter().copied().sum::<Vec3>()) < 0.0 {
            p.swap(1, 2);
            n.swap(1, 2);
        }
        if self.mesh.vertices.len() + 3 > MAX_EDITABLE_VERTICES
            || self.mesh.face_count() >= MAX_EDITABLE_TRIANGLES
        {
            return Err("mesh.bevel.geometry_budget".into());
        }
        let face = self.mesh.face_count() as u32;
        for i in 0..3 {
            let uv = self.uv(p[i], n[i], source, &self.source.uvs);
            let uv1 = (!self.source.uv1s.is_empty())
                .then(|| self.uv(p[i], n[i], source, &self.source.uv1s));
            self.mesh.indices.push(self.mesh.vertices.len() as u32);
            self.mesh.vertices.push(p[i].to_array());
            self.mesh.normals.push(n[i].to_array());
            self.mesh.uvs.push(uv);
            if let Some(uv) = uv1 {
                self.mesh.uv1s.push(uv);
            }
        }
        self.mesh.face_materials.push(slot);
        self.mesh
            .face_groups
            .entry(group.into())
            .or_default()
            .push(face);
        if let Some(source) = source {
            for &name in &self.groups[source] {
                if name != group {
                    self.mesh
                        .face_groups
                        .entry(name.to_owned())
                        .or_default()
                        .push(face);
                }
            }
        }
        Ok(())
    }
    fn uv(&self, p: Vec3, n: Vec3, face: Option<usize>, uvs: &[[f32; 2]]) -> [f32; 2] {
        if let Some(face) = face.filter(|_| !uvs.is_empty()) {
            let t = &self.source.indices[face * 3..face * 3 + 3];
            let q = |i: usize| Vec3::from_array(self.source.vertices[t[i] as usize]);
            let (a, b, c) = (q(0), q(1), q(2));
            let (e, f, d) = (b - a, c - a, p - a);
            let det = e.dot(e) * f.dot(f) - e.dot(f).powi(2);
            if det.abs() > EPS * EPS {
                let x = (d.dot(e) * f.dot(f) - d.dot(f) * e.dot(f)) / det;
                let y = (d.dot(f) * e.dot(e) - d.dot(e) * e.dot(f)) / det;
                let uv = |i: usize| Vec2::from_array(uvs[t[i] as usize]);
                return (uv(0) * (1.0 - x - y) + uv(1) * x + uv(2) * y).to_array();
            }
        }
        let (u, v) = basis(n);
        [p.dot(u), p.dot(v)]
    }
}
