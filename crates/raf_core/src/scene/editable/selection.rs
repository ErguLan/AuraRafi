//! Geometric face selection for deterministic mesh editing.
use super::EditableMeshData;
use glam::Vec3;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceSelector {
    pub group: Option<String>,
    pub normal: Option<[f32; 3]>,
    pub angle_deg: Option<f32>,
    pub min: Option<[f32; 3]>,
    pub max: Option<[f32; 3]>,
}

impl EditableMeshData {
    pub fn select_faces(&self, selector: &FaceSelector) -> Result<Vec<u32>, String> {
        let normal = selector.normal.map(Vec3::from_array);
        let min = selector.min.map(Vec3::from_array);
        let max = selector.max.map(Vec3::from_array);
        let angle = selector.angle_deg.unwrap_or(15.0);
        if !angle.is_finite()
            || !(0.0..=180.0).contains(&angle)
            || normal.is_some_and(|n| !n.is_finite() || n.length_squared() < 1e-12)
            || min.is_some_and(|n| !n.is_finite())
            || max.is_some_and(|n| !n.is_finite())
            || min.zip(max).is_some_and(|(a, b)| a.cmpgt(b).any())
        {
            return Err("Face selector has invalid local bounds, normal or angle.".into());
        }
        let group = selector
            .group
            .as_ref()
            .map(|name| {
                self.face_groups.get(name).ok_or_else(|| {
                    format!("Unknown face group '{name}'. Inspect the mesh groups first.")
                })
            })
            .transpose()?;
        let cosine = angle.to_radians().cos();
        Ok((0..self.face_count() as u32)
            .filter(|face| {
                if group.is_some_and(|g| !g.contains(face)) {
                    return false;
                }
                let Some(center) = self.face_center(*face) else {
                    return false;
                };
                if min.is_some_and(|v| center.cmplt(v).any())
                    || max.is_some_and(|v| center.cmpgt(v).any())
                {
                    return false;
                }
                normal.is_none_or(|n| {
                    self.face_normal(*face)
                        .is_some_and(|f| f.dot(n.normalize()) >= cosine - 1e-6)
                })
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::super::procedural::MeshRecipe;
    use super::*;
    #[test]
    fn region_and_normal_filters_intersect() {
        let mesh = MeshRecipe::Extrude {
            profile: vec![[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]],
            depth: 2.0,
            caps: true,
            holes: Vec::new(),
        }
        .generate()
        .unwrap();
        let faces = mesh
            .select_faces(&FaceSelector {
                group: Some("end_cap".into()),
                normal: Some([0.0, 0.0, 1.0]),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(faces.len(), 2);
        assert!(mesh
            .select_faces(&FaceSelector {
                group: Some("missing".into()),
                ..Default::default()
            })
            .is_err());
    }
}
