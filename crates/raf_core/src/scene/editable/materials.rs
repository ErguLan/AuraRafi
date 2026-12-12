//! Face material identities belong to persisted topology, not the renderer.
use super::EditableMeshData;
use crate::scene::MaterialRef;
pub const MAX_MATERIAL_SLOTS: usize = 32;
pub const DEFAULT_SLOT: u16 = u16::MAX;

impl EditableMeshData {
    pub fn validate_materials(&self) -> Result<(), String> {
        if self.material_slots.len() > MAX_MATERIAL_SLOTS
            || (!self.face_materials.is_empty() && self.face_materials.len() != self.face_count())
            || self
                .face_materials
                .iter()
                .any(|s| *s != DEFAULT_SLOT && *s as usize >= self.material_slots.len())
        {
            return Err("mesh.materials.invalid_assignment".into());
        }
        for slot in &self.material_slots {
            slot.validate()?;
        }
        Ok(())
    }
    pub fn face_material_slot(&self, face: usize) -> u16 {
        self.face_materials
            .get(face)
            .copied()
            .unwrap_or(DEFAULT_SLOT)
    }
    /// The caller stages this payload before committing through scene history.
    pub fn assign_face_material(
        &mut self,
        faces: &[u32],
        material: Option<MaterialRef>,
    ) -> Result<(), String> {
        self.validate()?;
        if faces.is_empty() || faces.iter().any(|f| *f as usize >= self.face_count()) {
            return Err("mesh.materials.invalid_selection".into());
        }
        let slot = match material {
            None => DEFAULT_SLOT,
            Some(material) => {
                material.validate()?;
                match self.material_slots.iter().position(|m| *m == material) {
                    Some(i) => i as u16,
                    None if self.material_slots.len() < MAX_MATERIAL_SLOTS => {
                        self.material_slots.push(material);
                        (self.material_slots.len() - 1) as u16
                    }
                    None => return Err("mesh.materials.slot_budget".into()),
                }
            }
        };
        self.face_materials.resize(self.face_count(), DEFAULT_SLOT);
        for face in faces {
            self.face_materials[*face as usize] = slot;
        }
        self.touch();
        Ok(())
    }
}
