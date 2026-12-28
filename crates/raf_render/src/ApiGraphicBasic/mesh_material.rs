//! Backend-neutral surface material recorded by a scene producer.
//!
//! The data core owns [`raf_core::scene::MaterialAsset`]; this type is the
//! frame-local form: texture references have already been resolved through the
//! budgeted ingress and registered as frame-local texture ids. Keeping it in
//! the command list lets the CPU recovery rasterizer and the product encoder
//! consume exactly the same factors.

use raf_core::scene::MaterialAlphaMode;

/// Texture slots carried by a material, in binding order.
pub const MATERIAL_TEXTURE_SLOTS: usize = 5;

/// Frame-local material parameters and texture ids.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeshMaterial {
    pub alpha_mode: MaterialAlphaMode,
    pub alpha_cutoff: f32,
    pub reflectance: f32,
    pub metallic: f32,
    pub roughness: f32,
    pub normal_scale: f32,
    pub emissive: [f32; 3],
    pub occlusion_strength: f32,
    /// UV multiplier applied to every texture slot.
    pub tiling: [f32; 2],
    pub double_sided: bool,
    /// Frame-local ids in [`MATERIAL_TEXTURE_SLOTS`] order:
    /// base color, normal, metallic-roughness, emissive, occlusion.
    pub textures: [Option<usize>; MATERIAL_TEXTURE_SLOTS],
    /// Selects the bounded terrain layer albedo path. The four layer textures
    /// come from the frame's fixed layer set; `terrain_tiling` supplies their
    /// world-space repeat.
    pub terrain_layers: bool,
    /// Per-layer terrain UV tiling in channel order. Zero is unused.
    pub terrain_tiling: [f32; 4],
}

impl MeshMaterial {
    pub fn base_texture(&self) -> Option<usize> {
        self.textures[0]
    }

    pub fn texture_slot(&self, slot: usize) -> Option<usize> {
        self.textures.get(slot).copied().flatten()
    }
}

/// Hash/equality key for material deduplication.
///
/// Floats are compared by bit pattern so two draws that encode the same
/// material share one table row and one bind group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct MeshMaterialKey {
    alpha_mode: u8,
    alpha_cutoff: u32,
    reflectance: u32,
    metallic: u32,
    roughness: u32,
    normal_scale: u32,
    emissive: [u32; 3],
    occlusion_strength: u32,
    tiling: [u32; 2],
    double_sided: bool,
    textures: [Option<usize>; MATERIAL_TEXTURE_SLOTS],
    terrain_layers: bool,
    terrain_tiling: [u32; 4],
}

impl From<&MeshMaterial> for MeshMaterialKey {
    fn from(material: &MeshMaterial) -> Self {
        Self {
            alpha_mode: match material.alpha_mode {
                MaterialAlphaMode::Opaque => 0,
                MaterialAlphaMode::Mask => 1,
                MaterialAlphaMode::Blend => 2,
            },
            alpha_cutoff: material.alpha_cutoff.to_bits(),
            reflectance: material.reflectance.to_bits(),
            metallic: material.metallic.to_bits(),
            roughness: material.roughness.to_bits(),
            normal_scale: material.normal_scale.to_bits(),
            emissive: material.emissive.map(f32::to_bits),
            occlusion_strength: material.occlusion_strength.to_bits(),
            tiling: material.tiling.map(f32::to_bits),
            double_sided: material.double_sided,
            textures: material.textures,
            terrain_layers: material.terrain_layers,
            terrain_tiling: material.terrain_tiling.map(f32::to_bits),
        }
    }
}

impl Default for MeshMaterial {
    fn default() -> Self {
        Self {
            alpha_mode: MaterialAlphaMode::Opaque,
            alpha_cutoff: 0.5,
            reflectance: 0.04,
            metallic: 0.0,
            roughness: 0.5,
            normal_scale: 1.0,
            emissive: [0.0; 3],
            occlusion_strength: 1.0,
            tiling: [1.0; 2],
            double_sided: false,
            textures: [None; MATERIAL_TEXTURE_SLOTS],
            terrain_layers: false,
            terrain_tiling: [0.0; 4],
        }
    }
}
