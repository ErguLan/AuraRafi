//! Bounded manifold bevel. Topology, surface construction and emission share one staged payload.
use super::{
    materials::DEFAULT_SLOT, EditableMeshData, MAX_EDITABLE_TRIANGLES, MAX_EDITABLE_VERTICES,
};
use glam::Vec3;
mod emit;
mod surface;
mod topology;
const EPS: f32 = 1e-5;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BevelOptions {
    pub width: f32,
    pub segments: u16,
    pub angle_deg: f32,
    pub material_slot: Option<u16>,
}
impl Default for BevelOptions {
    fn default() -> Self {
        Self {
            width: 0.05,
            segments: 3,
            angle_deg: 30.0,
            material_slot: None,
        }
    }
}
fn key(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}
fn basis(n: Vec3) -> (Vec3, Vec3) {
    let axis = if n.x.abs() < 0.8 { Vec3::X } else { Vec3::Y };
    let u = n.cross(axis).normalize();
    (u, n.cross(u))
}

impl EditableMeshData {
    pub fn bevel(&mut self, options: &BevelOptions, faces: &[u32]) -> Result<(), String> {
        self.validate()?;
        if !options.width.is_finite()
            || options.width <= EPS
            || !(1..=8).contains(&options.segments)
            || !options.angle_deg.is_finite()
            || !(0.0..180.0).contains(&options.angle_deg)
            || options
                .material_slot
                .is_some_and(|s| s as usize >= self.material_slots.len())
        {
            return Err("mesh.bevel.invalid_options".into());
        }
        let topology = topology::Topology::new(self, options, faces)?;
        let result = surface::build(self, options, &topology)?;
        *self = result;
        Ok(())
    }
}
