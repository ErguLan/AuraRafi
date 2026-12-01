//! PBR material system.
//!
//! Defines materials that describe how surfaces look under light.
//! Uses the metallic/roughness PBR workflow
//!
//! Today: CpuPainter ignores most of this - just uses base_color.
//! Tomorrow: the AGB executors use full PBR with textures and normal maps.
//! Future: RT backend uses this + subsurface scattering, anisotropy.
//!
//! Zero cost: just structs. No texture loading happens until a GPU backend is active.

use glam::{Vec3, Vec4};
use raf_core::config::Language;
use raf_core::i18n::t;
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Material
// ---------------------------------------------------------------------------

/// A PBR material. Describes how a surface looks.
/// Compatible with glTF metallic-roughness workflow.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Material {
    /// Unique ID (auto-incremented).
    pub id: u64,
    /// Display name.
    pub name: String,
    /// Base color (albedo). RGBA linear, alpha for transparency.
    pub base_color: Vec4,
    /// Metallic factor (0.0 = dielectric/plastic, 1.0 = metal).
    pub metallic: f32,
    /// Roughness factor (0.0 = mirror smooth, 1.0 = fully rough).
    pub roughness: f32,
    /// Emissive color (self-illumination). RGB linear.
    pub emissive: Vec3,
    /// Emissive intensity multiplier (for HDR bloom).
    pub emissive_intensity: f32,
    /// Normal map strength (0.0 = flat, 1.0 = full effect).
    pub normal_strength: f32,
    /// Ambient occlusion strength.
    pub ao_strength: f32,
    /// Alpha mode.
    pub alpha_mode: AlphaMode,
    /// Alpha cutoff threshold (for Mask mode).
    pub alpha_cutoff: f32,
    /// Whether this material is double-sided.
    pub double_sided: bool,
    /// Texture references (paths or asset IDs). Empty = no texture.
    pub textures: MaterialTextures,
    /// Physics properties for this material.
    pub physics: MaterialPhysics,
}

impl Default for Material {
    fn default() -> Self {
        static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            id: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            name: "Default Material".into(),
            base_color: Vec4::new(0.8, 0.8, 0.8, 1.0),
            metallic: 0.0,
            roughness: 0.5,
            emissive: Vec3::ZERO,
            emissive_intensity: 1.0,
            normal_strength: 1.0,
            ao_strength: 1.0,
            alpha_mode: AlphaMode::Opaque,
            alpha_cutoff: 0.5,
            double_sided: false,
            textures: MaterialTextures::default(),
            physics: MaterialPhysics::default(),
        }
    }
}

impl Material {
    /// Create a simple colored material.
    pub fn color(r: f32, g: f32, b: f32) -> Self {
        Self {
            base_color: Vec4::new(r, g, b, 1.0),
            ..Default::default()
        }
    }

    /// Create a metallic material (e.g., steel, gold).
    pub fn metal(r: f32, g: f32, b: f32, roughness: f32) -> Self {
        Self {
            base_color: Vec4::new(r, g, b, 1.0),
            metallic: 1.0,
            roughness,
            ..Default::default()
        }
    }

    /// Create a glass/transparent material.
    pub fn glass(opacity: f32) -> Self {
        Self {
            base_color: Vec4::new(0.9, 0.95, 1.0, opacity),
            metallic: 0.0,
            roughness: 0.05,
            alpha_mode: AlphaMode::Blend,
            ..Default::default()
        }
    }

    /// Create an emissive material (glowing).
    pub fn emissive(r: f32, g: f32, b: f32, intensity: f32) -> Self {
        Self {
            base_color: Vec4::new(r, g, b, 1.0),
            emissive: Vec3::new(r, g, b),
            emissive_intensity: intensity,
            ..Default::default()
        }
    }

    /// Display label.
    pub fn label(&self) -> &str {
        &self.name
    }
}

// ---------------------------------------------------------------------------
// Alpha mode
// ---------------------------------------------------------------------------

/// How transparency is handled for a material.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlphaMode {
    /// Fully opaque (fastest).
    Opaque,
    /// Binary transparent: alpha < cutoff = invisible (good for foliage).
    Mask,
    /// Smooth transparency (most expensive, requires sorting).
    Blend,
}

impl Default for AlphaMode {
    fn default() -> Self {
        Self::Opaque
    }
}

// ---------------------------------------------------------------------------
// Material textures (references, not loaded data)
// ---------------------------------------------------------------------------

/// Texture slot references for a material.
/// These are paths or asset IDs - the actual texture data is loaded
/// by the asset system and uploaded to GPU by the render backend.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MaterialTextures {
    /// Base color / albedo texture path.
    pub base_color_map: Option<String>,
    /// Normal map path.
    pub normal_map: Option<String>,
    /// Metallic-roughness map path (R=unused, G=roughness, B=metallic).
    pub metallic_roughness_map: Option<String>,
    /// Emissive map path.
    pub emissive_map: Option<String>,
    /// Ambient occlusion map path.
    pub ao_map: Option<String>,
    /// Height/displacement map path (for parallax or tessellation).
    pub height_map: Option<String>,
}

// ---------------------------------------------------------------------------
// Material physics (for simulation)
// ---------------------------------------------------------------------------

/// Physical properties of a material surface.
/// Used by physics engine and animation collision system.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MaterialPhysics {
    /// Friction coefficient (0.0 = ice, 1.0 = rubber).
    pub friction: f32,
    /// Restitution / bounciness (0.0 = no bounce, 1.0 = perfect bounce).
    pub restitution: f32,
    /// Density in kg/m^3 (affects mass calculation).
    pub density: f32,
    /// Whether this material is destructible.
    pub destructible: bool,
    /// Hardness (affects damage, deformation, sound on impact).
    pub hardness: f32,
    /// Sound type on impact (for audio system to pick the right sound).
    pub impact_sound: ImpactSoundType,
}

impl Default for MaterialPhysics {
    fn default() -> Self {
        Self {
            friction: 0.5,
            restitution: 0.3,
            density: 1000.0, // Water density as baseline
            destructible: false,
            hardness: 0.5,
            impact_sound: ImpactSoundType::Generic,
        }
    }
}

/// What sound to play when something hits this material.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImpactSoundType {
    Generic,
    Metal,
    Wood,
    Stone,
    Glass,
    Dirt,
    Water,
    Flesh,
    Cloth,
}

impl Default for ImpactSoundType {
    fn default() -> Self {
        Self::Generic
    }
}

impl ImpactSoundType {
    pub fn label(&self, lang: Language) -> String {
        match self {
            Self::Generic => t("impact.generic", lang),
            Self::Metal => t("impact.metal", lang),
            Self::Wood => t("impact.wood", lang),
            Self::Stone => t("impact.stone", lang),
            Self::Glass => t("impact.glass", lang),
            Self::Dirt => t("impact.dirt", lang),
            Self::Water => t("impact.water", lang),
            Self::Flesh => t("impact.flesh", lang),
            Self::Cloth => t("impact.cloth", lang),
        }
    }
}

// ---------------------------------------------------------------------------
// Material library (collection of materials)
// ---------------------------------------------------------------------------

/// A collection of materials for a project.
#[derive(Debug, Clone, Default)]
pub struct MaterialLibrary {
    /// All materials.
    pub materials: Vec<Material>,
}

impl MaterialLibrary {
    pub fn new() -> Self {
        Self {
            materials: vec![Material::default()],
        }
    }

    /// Get material by index.
    pub fn get(&self, idx: usize) -> Option<&Material> {
        self.materials.get(idx)
    }

    /// Add a material, returns its index.
    pub fn add(&mut self, mat: Material) -> usize {
        let idx = self.materials.len();
        self.materials.push(mat);
        idx
    }

    /// Find material by name.
    pub fn find_by_name(&self, name: &str) -> Option<usize> {
        self.materials.iter().position(|m| m.name == name)
    }

    /// Number of materials.
    pub fn len(&self) -> usize {
        self.materials.len()
    }

    /// Is empty.
    pub fn is_empty(&self) -> bool {
        self.materials.is_empty()
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_material() {
        let mat = Material::default();
        assert_eq!(mat.metallic, 0.0);
        assert_eq!(mat.alpha_mode, AlphaMode::Opaque);
    }

    #[test]
    fn metal_material() {
        let mat = Material::metal(1.0, 0.8, 0.2, 0.3);
        assert_eq!(mat.metallic, 1.0);
        assert_eq!(mat.roughness, 0.3);
    }

    #[test]
    fn material_library() {
        let mut lib = MaterialLibrary::new();
        let idx = lib.add(Material::metal(1.0, 0.0, 0.0, 0.5));
        assert!(lib.get(idx).is_some());
    }

    fn function_body<'a>(source: &'a str, name: &str) -> &'a str {
        let marker = format!("fn {name}");
        let start = source
            .find(marker.as_str())
            .unwrap_or_else(|| panic!("missing {name}"));
        let rest = &source[start..];
        let end = rest.find("\n}").unwrap_or(rest.len());
        &rest[..end]
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn material_shader_contract_validates_with_naga() {
        raf_agb::validate_shader_sources().expect("scene, shadow, filter and tonemap WGSL");
        assert!(raf_agb::SHADER.contains("fn paint_linear"));
        assert!(raf_agb::SHADOW_SHADER.contains("fn shadow_paint_linear"));
        assert!(raf_agb::TONEMAP_SHADER.contains("tonemap.params.x"));
    }

    #[test]
    fn material_hdr_tonemap_applies_exposure_once_and_keeps_the_unorm_fallback() {
        use raf_agb::{FramePlan, Output};

        let fallback = FramePlan::new([64, 64], Output::Capture, 1 << 24).unwrap();
        assert!(!fallback.hdr);
        assert_eq!(fallback.graph.order, vec![0, 1, 2]);
        let hdr = FramePlan::new_with_hdr([64, 64], Output::Capture, 1 << 24, true).unwrap();
        assert!(hdr.hdr);
        assert_eq!(hdr.graph.order, vec![0, 1, 2, 3]);
        assert!(hdr.target_bytes > fallback.target_bytes);

        // The scene entry points carry radiance; exposure and the sRGB encode
        // live exclusively in the shared tonemap module.
        let scene_linear = function_body(raf_agb::SHADER, "scene_linear");
        let paint_linear = function_body(raf_agb::SHADER, "paint_linear");
        assert!(!scene_linear.contains("expose_scene"));
        assert!(!paint_linear.contains("expose_scene"));
        assert!(!paint_linear.contains("linear_to_srgb"));
        let tonemap = function_body(raf_agb::TONEMAP_SHADER, "fs_main");
        assert_eq!(tonemap.matches("tonemap.params.x").count(), 1);
        assert!(tonemap.contains("linear_to_srgb"));
    }

    #[test]
    fn material_mask_caster_carries_alpha_cutoff_into_the_shadow_batch() {
        use crate::camera::Camera;
        use crate::scene_renderer::{
            RenderOptions, SceneRenderer, SCENE_BACKGROUND, SCENE_LIGHT_DIRECTION,
        };
        use crate::api_graphic_basic::product_composition::{
            ProductFrameBuilder, PRODUCT_SCENE_PACKET_KEY,
        };
        use raf_agb::product::Command;
        use raf_core::scene::{MaterialAlphaMode, MaterialAsset, MaterialRef};

        let (mut scene, _, cube) = crate::shadow_frame::tests::fixture();
        let mut material = MaterialAsset::default();
        material.alpha_mode = MaterialAlphaMode::Mask;
        material.alpha_cutoff = 0.2;
        scene.get_mut(cube).unwrap().material = Some(MaterialRef::inline(material));
        let mut renderer = SceneRenderer::new(128, 128);
        let frame = renderer.build_frame(
            &scene,
            &Camera::default(),
            128.0,
            128.0,
            &[],
            SCENE_BACKGROUND,
            SCENE_LIGHT_DIRECTION,
            RenderOptions {
                show_grid_3d: false,
                selection_outline: false,
                ..Default::default()
            },
            None,
        );
        let shadows = frame.commands.shadows.as_ref().expect("shadow frame");
        assert!(shadows.materials.iter().any(Option::is_some));
        let mut builder = ProductFrameBuilder::new(PRODUCT_SCENE_PACKET_KEY);
        builder.append_scene(&frame, 1).unwrap();
        let packet = builder.packet();
        let mask_index = packet
            .materials
            .iter()
            .position(|material| material.alpha_mode == raf_agb::product::MaterialAlphaMode::Mask)
            .expect("mask material row");
        assert_eq!(packet.materials[mask_index].alpha_cutoff, 0.2);
        let mut batch_count = 0;
        for command in &packet.commands {
            if let Command::DrawShadowBatch { material, .. } = command {
                assert_eq!(*material as usize, mask_index);
                batch_count += 1;
            }
        }
        assert!(batch_count > 0);
    }

    fn base64(bytes: &[u8]) -> String {
        const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut output = String::new();
        for chunk in bytes.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
            let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
            let value = (b0 << 16) | (b1 << 8) | b2;
            output.push(TABLE[((value >> 18) & 63) as usize] as char);
            output.push(TABLE[((value >> 12) & 63) as usize] as char);
            output.push(if chunk.len() > 1 {
                TABLE[((value >> 6) & 63) as usize] as char
            } else {
                '='
            });
            output.push(if chunk.len() > 2 {
                TABLE[(value & 63) as usize] as char
            } else {
                '='
            });
        }
        output
    }

    #[test]
    fn material_embedded_gltf_image_import_rewrites_paths_and_keeps_uv1() {
        use raf_assets::importer::import_model_package;
        use raf_assets::model_asset::load_static_model_with_embedded_images;
        use std::fs;

        let mut buffer = Vec::new();
        for value in [
            0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0,
        ] {
            buffer.extend_from_slice(&value.to_le_bytes());
        }
        buffer.extend_from_slice(&[0.0f32, 0.0, 1.0, 0.0, 0.0, 1.0].map(f32::to_le_bytes).concat());
        buffer.extend_from_slice(&[0.25f32, 0.75, 0.5, 0.5, 0.75, 0.25].map(f32::to_le_bytes).concat());
        let png = [
            0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0,
        ];
        let uri = format!("data:application/octet-stream;base64,{}", base64(&buffer));
        let image = format!("data:image/png;base64,{}", base64(&png));
        let document = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "uri": uri, "byteLength": buffer.len() }],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
                { "buffer": 0, "byteOffset": 36, "byteLength": 24 },
                { "buffer": 0, "byteOffset": 60, "byteLength": 24 }
            ],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 0.0] },
                { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2" },
                { "bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC2" }
            ],
            "images": [{ "uri": image, "mimeType": "image/png" }],
            "textures": [{ "source": 0 }],
            "materials": [{ "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } } }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0, "TEXCOORD_0": 1, "TEXCOORD_1": 2 }, "material": 0 }] }],
            "nodes": [{ "mesh": 0 }],
            "scenes": [{ "nodes": [0] }],
            "scene": 0
        });
        let root = std::env::temp_dir().join(format!(
            "raf-material-import-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&root).unwrap();
        let model_path = root.join("embedded.gltf");
        fs::write(&model_path, serde_json::to_vec(&document).unwrap()).unwrap();

        let model = load_static_model_with_embedded_images(&model_path).unwrap();
        assert_eq!(model.images.len(), 1);
        assert_eq!(model.meshes[0].uv1s[1], [0.5, 0.5]);
        let report = import_model_package(&model_path, &root.join("assets")).unwrap();
        let texture = report.metadata.materials[0]
            .base_color_texture
            .as_deref()
            .expect("rewritten base color texture");
        assert!(!texture.starts_with("embedded:"));
        assert!(texture.ends_with(".png"));
        assert!(root.join("assets").join(texture).is_file());
        assert!(report.copied_files.iter().any(|file| file.ends_with(".png")));

        let _ = fs::remove_dir_all(&root);
    }
}
