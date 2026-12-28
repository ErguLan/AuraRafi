//! Material v2 data core.
//!
//! This module owns the portable, serializable material description consumed by
//! scenes, importers and authoring tools. It intentionally contains no GPU
//! types: the renderer receives a [`MaterialAsset`] and resolves textures
//! through the normal asset ingress. Channel-packed metallic/roughness data is
//! optional; scalar `metallic`/`roughness` factors are always sufficient.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Maximum number of texture slots a single material may reference.
///
/// Base color, metallic-roughness, normal, emissive and occlusion. A future
/// height map must raise this budget deliberately instead of growing silently.
pub const MAX_MATERIAL_TEXTURE_SLOTS: usize = 5;
/// Maximum byte length of a texture or material document reference.
pub const MAX_MATERIAL_TEXTURE_PATH_BYTES: usize = 512;
/// Maximum byte length of a material display name.
pub const MAX_MATERIAL_NAME_BYTES: usize = 128;
/// Maximum byte length of an opaque content hash.
pub const MAX_MATERIAL_CONTENT_HASH_BYTES: usize = 128;
/// Minimum UV tiling multiplier per axis.
pub const MIN_MATERIAL_TILING: f32 = 0.01;
/// Maximum UV tiling multiplier per axis.
pub const MAX_MATERIAL_TILING: f32 = 128.0;
/// Maximum absolute normal-map scale. Negative values flip the green channel
/// convention; the magnitude is still bounded.
pub const MAX_MATERIAL_NORMAL_SCALE: f32 = 100.0;
/// Maximum highlight intensity multiplier.
pub const MAX_MATERIAL_HIGHLIGHT_INTENSITY: f32 = 8.0;
/// Maximum highlight pulse speed in cycles per second.
pub const MAX_MATERIAL_HIGHLIGHT_PULSE_SPEED: f32 = 16.0;

/// Inspectable scalar parameter of a [`MaterialAsset`].
///
/// Inspector controls, script bridges and documentation read this schema so
/// ranges and defaults stay centralized. Boolean toggles are exposed as
/// `0`/`1` values in `min..=max`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaterialParameterSpec {
    /// Stable lower_snake_case parameter name.
    pub name: &'static str,
    /// Inclusive minimum accepted value.
    pub min: f32,
    /// Inclusive maximum accepted value.
    pub max: f32,
    /// Default value matching [`MaterialAsset::default`].
    pub default: f32,
}

static PARAMETER_SPECS: [MaterialParameterSpec; 23] = [
    MaterialParameterSpec {
        name: "albedo_r",
        min: 0.0,
        max: 1.0,
        default: 0.8,
    },
    MaterialParameterSpec {
        name: "albedo_g",
        min: 0.0,
        max: 1.0,
        default: 0.8,
    },
    MaterialParameterSpec {
        name: "albedo_b",
        min: 0.0,
        max: 1.0,
        default: 0.8,
    },
    MaterialParameterSpec {
        name: "albedo_a",
        min: 0.0,
        max: 1.0,
        default: 1.0,
    },
    MaterialParameterSpec {
        name: "metallic",
        min: 0.0,
        max: 1.0,
        default: 0.0,
    },
    MaterialParameterSpec {
        name: "roughness",
        min: 0.0,
        max: 1.0,
        default: 0.5,
    },
    MaterialParameterSpec {
        name: "reflectance",
        min: 0.0,
        max: 1.0,
        default: 0.04,
    },
    MaterialParameterSpec {
        name: "emissive_strength",
        min: 0.0,
        max: 16.0,
        default: 1.0,
    },
    MaterialParameterSpec {
        name: "normal_scale",
        min: -MAX_MATERIAL_NORMAL_SCALE,
        max: MAX_MATERIAL_NORMAL_SCALE,
        default: 1.0,
    },
    MaterialParameterSpec {
        name: "emissive_r",
        min: 0.0,
        max: 1.0,
        default: 0.0,
    },
    MaterialParameterSpec {
        name: "emissive_g",
        min: 0.0,
        max: 1.0,
        default: 0.0,
    },
    MaterialParameterSpec {
        name: "emissive_b",
        min: 0.0,
        max: 1.0,
        default: 0.0,
    },
    MaterialParameterSpec {
        name: "occlusion_strength",
        min: 0.0,
        max: 1.0,
        default: 1.0,
    },
    MaterialParameterSpec {
        name: "alpha_cutoff",
        min: 0.0,
        max: 1.0,
        default: 0.5,
    },
    MaterialParameterSpec {
        name: "double_sided",
        min: 0.0,
        max: 1.0,
        default: 0.0,
    },
    MaterialParameterSpec {
        name: "texture_tiling_u",
        min: MIN_MATERIAL_TILING,
        max: MAX_MATERIAL_TILING,
        default: 1.0,
    },
    MaterialParameterSpec {
        name: "texture_tiling_v",
        min: MIN_MATERIAL_TILING,
        max: MAX_MATERIAL_TILING,
        default: 1.0,
    },
    MaterialParameterSpec {
        name: "highlight_enabled",
        min: 0.0,
        max: 1.0,
        default: 0.0,
    },
    MaterialParameterSpec {
        name: "highlight_color_r",
        min: 0.0,
        max: 1.0,
        default: 1.0,
    },
    MaterialParameterSpec {
        name: "highlight_color_g",
        min: 0.0,
        max: 1.0,
        default: 1.0,
    },
    MaterialParameterSpec {
        name: "highlight_color_b",
        min: 0.0,
        max: 1.0,
        default: 1.0,
    },
    MaterialParameterSpec {
        name: "highlight_intensity",
        min: 0.0,
        max: MAX_MATERIAL_HIGHLIGHT_INTENSITY,
        default: 1.0,
    },
    MaterialParameterSpec {
        name: "highlight_pulse_speed",
        min: 0.0,
        max: MAX_MATERIAL_HIGHLIGHT_PULSE_SPEED,
        default: 1.0,
    },
];

/// How a material handles alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MaterialAlphaMode {
    /// Alpha is ignored; the surface is fully opaque.
    #[default]
    #[serde(alias = "Opaque", alias = "OPAQUE")]
    Opaque,
    /// Alpha below `alpha_cutoff` is discarded, the rest is opaque.
    #[serde(alias = "Mask", alias = "MASK")]
    Mask,
    /// Straight alpha blending, sorted after opaque geometry.
    #[serde(alias = "Blend", alias = "BLEND")]
    Blend,
}

impl MaterialAlphaMode {
    /// Parse a glTF `alphaMode` label (`OPAQUE`, `MASK`, `BLEND`).
    pub fn from_gltf_label(label: &str) -> Self {
        match label.to_ascii_lowercase().as_str() {
            "mask" => Self::Mask,
            "blend" => Self::Blend,
            _ => Self::Opaque,
        }
    }

    /// glTF `alphaMode` spelling for this mode.
    pub fn gltf_label(self) -> &'static str {
        match self {
            Self::Opaque => "OPAQUE",
            Self::Mask => "MASK",
            Self::Blend => "BLEND",
        }
    }
}

/// How a node's geometry orients toward the camera at render time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MaterialBillboardMode {
    /// Authored rotation is kept.
    #[default]
    None,
    /// The full plane faces the camera (spherical billboard).
    Camera,
    /// Only yaw rotates toward the camera; the node stays upright.
    CameraYaw,
}

impl MaterialBillboardMode {
    /// Stable slug used by commands, Inspector and scripting bridges.
    pub fn slug(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Camera => "camera",
            Self::CameraYaw => "camera_yaw",
        }
    }

    /// Parse a slug (`none`, `camera`, `camera_yaw`).
    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "none" => Some(Self::None),
            "camera" => Some(Self::Camera),
            "camera_yaw" | "camerayaw" | "yaw" => Some(Self::CameraYaw),
            _ => None,
        }
    }
}

/// Screen-space emphasis applied on top of the base shading of a material.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HighlightMode {
    /// Pulsing emissive addition driven by the frame time uniform.
    #[default]
    Emissive,
    /// Fresnel rim term from the existing PBR shading.
    Rim,
    /// Intended as an expanded back-face hull; see the renderer notes.
    Hull,
}

impl HighlightMode {
    /// Stable slug used by commands and the Inspector.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Emissive => "emissive",
            Self::Rim => "rim",
            Self::Hull => "hull",
        }
    }

    /// Parse a slug (`emissive`, `rim`, `hull`).
    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "emissive" => Some(Self::Emissive),
            "rim" => Some(Self::Rim),
            "hull" => Some(Self::Hull),
            _ => None,
        }
    }
}

/// Highlight settings carried by a material asset.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HighlightSettings {
    /// Master switch. Disabled highlights cost nothing in the shader.
    pub enabled: bool,
    /// Linear RGB highlight color in `0..=1`.
    pub color: [f32; 3],
    /// Multiplier in `0..=MAX_MATERIAL_HIGHLIGHT_INTENSITY`.
    pub intensity: f32,
    /// Pulse frequency in cycles per second for Emissive/Hull modes.
    pub pulse_speed: f32,
    /// Which highlight term the shader evaluates.
    pub mode: HighlightMode,
}

impl Default for HighlightSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            color: [1.0, 1.0, 1.0],
            intensity: 1.0,
            pulse_speed: 1.0,
            mode: HighlightMode::Emissive,
        }
    }
}

impl HighlightSettings {
    /// Validate finite/range values following the material asset rules.
    pub fn validate(&self) -> Result<(), String> {
        if self
            .color
            .iter()
            .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
        {
            return Err("Material highlight color must be finite and within 0..1.".to_string());
        }
        if !self.intensity.is_finite()
            || !(0.0..=MAX_MATERIAL_HIGHLIGHT_INTENSITY).contains(&self.intensity)
        {
            return Err(format!(
                "Material highlight intensity must be finite and within 0..{MAX_MATERIAL_HIGHLIGHT_INTENSITY}."
            ));
        }
        if !self.pulse_speed.is_finite()
            || !(0.0..=MAX_MATERIAL_HIGHLIGHT_PULSE_SPEED).contains(&self.pulse_speed)
        {
            return Err(format!(
                "Material highlight pulse speed must be finite and within 0..{MAX_MATERIAL_HIGHLIGHT_PULSE_SPEED}."
            ));
        }
        Ok(())
    }
}

/// Portable material description using the metallic/roughness workflow.
///
/// Texture references are project-relative paths below the project `assets`
/// directory, or `embedded:image/<index>` markers produced by glTF/GLB import.
/// Embedded markers are provenance only: a renderer must resolve them through
/// the source model package and may skip them when it cannot.
///
/// `metallic` and `roughness` are scalar factors. When
/// [`Self::metallic_roughness_texture`] is present, its glTF channels multiply
/// those factors (G = roughness, B = metallic). The packed file is optional and
/// never required for a valid material.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaterialAsset {
    /// Human-readable name. Never used as identity.
    pub name: String,
    /// Linear RGBA base color. Alpha participates only in `Mask`/`Blend`.
    pub albedo: [f32; 4],
    /// Project-relative base-color/albedo texture.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_color_texture: Option<String>,
    /// Metallic factor in `0..=1`.
    pub metallic: f32,
    /// Roughness factor in `0..=1`.
    pub roughness: f32,
    /// Dielectric reflectance at normal incidence, in linear space.
    pub reflectance: f32,
    /// HDR multiplier independent of the emissive map and color.
    pub emissive_strength: f32,
    /// Optional channel-packed metallic-roughness texture. glTF layout:
    /// G = roughness, B = metallic.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metallic_roughness_texture: Option<String>,
    /// Tangent-space normal map.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal_texture: Option<String>,
    /// Multiplier applied to sampled normals.
    pub normal_scale: f32,
    /// Linear RGB emissive color.
    pub emissive: [f32; 3],
    /// Emissive texture multiplied by [`Self::emissive`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emissive_texture: Option<String>,
    /// Ambient occlusion texture. glTF stores it in the R channel and uses UV
    /// set 1 by default; the data core only records the reference.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occlusion_texture: Option<String>,
    /// Occlusion strength in `0..=1`.
    pub occlusion_strength: f32,
    /// Alpha handling mode.
    pub alpha_mode: MaterialAlphaMode,
    /// Alpha discard threshold used by [`MaterialAlphaMode::Mask`].
    pub alpha_cutoff: f32,
    /// Disable back-face culling for this material.
    pub double_sided: bool,
    /// UV multiplier `[u, v]` applied to every texture slot.
    pub texture_tiling: [f32; 2],
    /// Optional content hash of the source material document or import.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    /// Camera-facing orientation applied by the renderer.
    pub billboard_mode: MaterialBillboardMode,
    /// Screen-space highlight evaluated by the renderer.
    pub highlight: HighlightSettings,
}

impl Default for MaterialAsset {
    fn default() -> Self {
        Self {
            name: "Material".to_string(),
            albedo: [0.8, 0.8, 0.8, 1.0],
            base_color_texture: None,
            metallic: 0.0,
            roughness: 0.5,
            reflectance: 0.04,
            emissive_strength: 1.0,
            metallic_roughness_texture: None,
            normal_texture: None,
            normal_scale: 1.0,
            emissive: [0.0, 0.0, 0.0],
            emissive_texture: None,
            occlusion_texture: None,
            occlusion_strength: 1.0,
            alpha_mode: MaterialAlphaMode::Opaque,
            alpha_cutoff: 0.5,
            double_sided: false,
            texture_tiling: [1.0, 1.0],
            content_hash: None,
            billboard_mode: MaterialBillboardMode::None,
            highlight: HighlightSettings::default(),
        }
    }
}

impl MaterialAsset {
    /// Create a default material with a display name.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// Every texture reference in slot order.
    pub fn texture_references(&self) -> impl Iterator<Item = &str> {
        [
            self.base_color_texture.as_deref(),
            self.metallic_roughness_texture.as_deref(),
            self.normal_texture.as_deref(),
            self.emissive_texture.as_deref(),
            self.occlusion_texture.as_deref(),
        ]
        .into_iter()
        .flatten()
    }

    /// Validate finite/range values, reference confinement and texture budget.
    pub fn validate(&self) -> Result<(), String> {
        if self.name.len() > MAX_MATERIAL_NAME_BYTES {
            return Err(format!(
                "Material name exceeds {MAX_MATERIAL_NAME_BYTES} bytes."
            ));
        }
        if !self.albedo.iter().all(|value| value.is_finite())
            || self.albedo.iter().any(|value| !(0.0..=1.0).contains(value))
        {
            return Err("Material albedo must be finite and within 0..1.".to_string());
        }
        if !self.metallic.is_finite() || !(0.0..=1.0).contains(&self.metallic) {
            return Err("Material metallic must be finite and within 0..1.".to_string());
        }
        if !self.roughness.is_finite() || !(0.0..=1.0).contains(&self.roughness) {
            return Err("Material roughness must be finite and within 0..1.".to_string());
        }
        if !(0.0..=1.0).contains(&self.reflectance) || !(0.0..=16.0).contains(&self.emissive_strength) {
            return Err("Invalid material reflectance or emissive strength.".into());
        }
        if !self.emissive.iter().all(|value| value.is_finite())
            || self
                .emissive
                .iter()
                .any(|value| !(0.0..=1.0).contains(value))
        {
            return Err("Material emissive must be finite and within 0..1.".to_string());
        }
        if !self.normal_scale.is_finite() || self.normal_scale.abs() > MAX_MATERIAL_NORMAL_SCALE {
            return Err(format!(
                "Material normal scale must be finite and within -{MAX_MATERIAL_NORMAL_SCALE}..{MAX_MATERIAL_NORMAL_SCALE}."
            ));
        }
        if !self.occlusion_strength.is_finite() || !(0.0..=1.0).contains(&self.occlusion_strength) {
            return Err("Material occlusion strength must be finite and within 0..1.".to_string());
        }
        if !self.alpha_cutoff.is_finite() || !(0.0..=1.0).contains(&self.alpha_cutoff) {
            return Err("Material alpha cutoff must be finite and within 0..1.".to_string());
        }
        if self.texture_tiling.iter().any(|value| {
            !value.is_finite() || *value < MIN_MATERIAL_TILING || *value > MAX_MATERIAL_TILING
        }) {
            return Err(format!(
                "Material texture tiling must be finite and within {MIN_MATERIAL_TILING}..{MAX_MATERIAL_TILING}."
            ));
        }

        self.highlight.validate()?;
        let textures: Vec<&str> = self.texture_references().collect();
        if textures.len() > MAX_MATERIAL_TEXTURE_SLOTS {
            return Err(format!(
                "Material references {} textures; the budget is {MAX_MATERIAL_TEXTURE_SLOTS}.",
                textures.len()
            ));
        }
        for texture in textures {
            validate_texture_reference(texture)?;
        }

        if let Some(hash) = self.content_hash.as_deref() {
            if hash.is_empty()
                || hash.len() > MAX_MATERIAL_CONTENT_HASH_BYTES
                || !hash.bytes().all(|byte| byte.is_ascii_graphic())
            {
                return Err(format!(
                    "Material content hash must be 1..={MAX_MATERIAL_CONTENT_HASH_BYTES} printable ASCII bytes."
                ));
            }
        }
        Ok(())
    }

    /// Scalar parameter schema for Inspector controls, scripting and docs.
    pub fn parameter_specs() -> &'static [MaterialParameterSpec] {
        &PARAMETER_SPECS
    }

    /// Read one scalar parameter by its stable name.
    ///
    /// Boolean parameters are returned as `0.0` or `1.0`. Unknown names return
    /// `None` instead of guessing a field.
    pub fn parameter(&self, name: &str) -> Option<f32> {
        Some(match name {
            "albedo_r" => self.albedo[0],
            "albedo_g" => self.albedo[1],
            "albedo_b" => self.albedo[2],
            "albedo_a" => self.albedo[3],
            "metallic" => self.metallic,
            "roughness" => self.roughness,
            "reflectance" => self.reflectance,
            "emissive_strength" => self.emissive_strength,
            "normal_scale" => self.normal_scale,
            "emissive_r" => self.emissive[0],
            "emissive_g" => self.emissive[1],
            "emissive_b" => self.emissive[2],
            "occlusion_strength" => self.occlusion_strength,
            "alpha_cutoff" => self.alpha_cutoff,
            "double_sided" => {
                if self.double_sided {
                    1.0
                } else {
                    0.0
                }
            }
            "texture_tiling_u" => self.texture_tiling[0],
            "texture_tiling_v" => self.texture_tiling[1],
            "highlight_enabled" => {
                if self.highlight.enabled {
                    1.0
                } else {
                    0.0
                }
            }
            "highlight_color_r" => self.highlight.color[0],
            "highlight_color_g" => self.highlight.color[1],
            "highlight_color_b" => self.highlight.color[2],
            "highlight_intensity" => self.highlight.intensity,
            "highlight_pulse_speed" => self.highlight.pulse_speed,
            _ => return None,
        })
    }

    /// Apply a surface finish without replacing the base tint, maps or UV data.
    pub fn apply_surface_look(&mut self, name: &str) -> bool {
        let (metal, rough, f0, alpha, glow) = match name {
            "glass" => (0., 0.08, 0.08, 0.24, 0.),
            "metal" => (1., 0.22, 0.04, 1., 0.),
            "matte" => (0., 0.86, 0.025, 1., 0.),
            "glow" => (0., 0.42, 0.04, 1., 4.),
            _ => return false,
        };
        self.metallic = metal;
        self.roughness = rough;
        self.reflectance = f0;
        self.albedo[3] = alpha;
        self.alpha_mode = if alpha < 1. { MaterialAlphaMode::Blend } else { MaterialAlphaMode::Opaque };
        self.emissive_strength = glow;
        if glow > 0. && self.emissive == [0.;3] {
            self.emissive = if self.emissive_texture.is_some() { [1.;3] }
                else { [self.albedo[0],self.albedo[1],self.albedo[2]] };
        }
        true
    }

    /// Set one scalar parameter after validating a copy of the whole asset.
    ///
    /// The asset is never partially mutated: unknown names, non-finite
    /// numbers, out-of-range values and non-binary toggle values leave `self`
    /// untouched. Boolean parameters accept exactly `0.0` or `1.0`.
    pub fn set_parameter(&mut self, name: &str, value: f32) -> Result<(), String> {
        let mut candidate = self.clone();
        candidate.write_validated_parameter(name, value)?;
        candidate.validate()?;
        *self = candidate;
        Ok(())
    }

    /// Apply a batch of scalar parameters atomically.
    ///
    /// Every entry is validated against the same schema as [`Self::set_parameter`]
    /// and the resulting asset is validated once before assignment. Any error
    /// leaves `self` untouched. The `BTreeMap` order is deterministic.
    pub fn apply_parameters_map(
        &mut self,
        parameters: &BTreeMap<String, f32>,
    ) -> Result<(), String> {
        let mut candidate = self.clone();
        for (name, value) in parameters {
            candidate.write_validated_parameter(name, *value)?;
        }
        candidate.validate()?;
        *self = candidate;
        Ok(())
    }

    fn write_validated_parameter(&mut self, name: &str, value: f32) -> Result<(), String> {
        let Some(spec) = PARAMETER_SPECS.iter().find(|spec| spec.name == name) else {
            return Err(format!("Unknown material parameter '{name}'."));
        };
        if !value.is_finite() {
            return Err(format!("Material parameter '{name}' must be finite."));
        }
        if value < spec.min || value > spec.max {
            return Err(format!(
                "Material parameter '{name}' must be within {}..{}.",
                spec.min, spec.max
            ));
        }
        if matches!(name, "double_sided" | "highlight_enabled") && value != 0.0 && value != 1.0 {
            return Err(format!("Material parameter '{name}' must be 0 or 1."));
        }
        let assigned = match name {
            "albedo_r" => {
                self.albedo[0] = value;
                true
            }
            "albedo_g" => {
                self.albedo[1] = value;
                true
            }
            "albedo_b" => {
                self.albedo[2] = value;
                true
            }
            "albedo_a" => {
                self.albedo[3] = value;
                true
            }
            "metallic" => {
                self.metallic = value;
                true
            }
            "reflectance" => {
                self.reflectance = value;
                true
            }
            "emissive_strength" => {
                self.emissive_strength = value;
                true
            }
            "roughness" => {
                self.roughness = value;
                true
            }
            "normal_scale" => {
                self.normal_scale = value;
                true
            }
            "emissive_r" => {
                self.emissive[0] = value;
                true
            }
            "emissive_g" => {
                self.emissive[1] = value;
                true
            }
            "emissive_b" => {
                self.emissive[2] = value;
                true
            }
            "occlusion_strength" => {
                self.occlusion_strength = value;
                true
            }
            "alpha_cutoff" => {
                self.alpha_cutoff = value;
                true
            }
            "double_sided" => {
                self.double_sided = value != 0.0;
                true
            }
            "texture_tiling_u" => {
                self.texture_tiling[0] = value;
                true
            }
            "texture_tiling_v" => {
                self.texture_tiling[1] = value;
                true
            }
            "highlight_enabled" => {
                self.highlight.enabled = value != 0.0;
                true
            }
            "highlight_color_r" => {
                self.highlight.color[0] = value;
                true
            }
            "highlight_color_g" => {
                self.highlight.color[1] = value;
                true
            }
            "highlight_color_b" => {
                self.highlight.color[2] = value;
                true
            }
            "highlight_intensity" => {
                self.highlight.intensity = value;
                true
            }
            "highlight_pulse_speed" => {
                self.highlight.pulse_speed = value;
                true
            }
            _ => false,
        };
        if !assigned {
            return Err(format!("Unknown material parameter '{name}'."));
        }
        Ok(())
    }
}

/// Stable scene reference to a material.
///
/// `path == None` means the asset is authored inline in the scene. `Some(path)`
/// points at a portable `.rafmat` document below the project `assets` folder;
/// `asset` then holds the last resolved snapshot so the scene stays readable
/// when the document is missing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaterialRef {
    /// Project-relative `.rafmat` document, when the material is shared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Inline payload or resolved snapshot.
    pub asset: MaterialAsset,
}

impl Default for MaterialRef {
    fn default() -> Self {
        Self {
            path: None,
            asset: MaterialAsset::default(),
        }
    }
}

impl MaterialRef {
    /// Material authored directly in the scene.
    pub fn inline(asset: MaterialAsset) -> Self {
        Self { path: None, asset }
    }

    /// Reference to a portable material document. The inline asset is the
    /// default until the document is resolved.
    pub fn at_path(path: impl Into<String>) -> Self {
        Self {
            path: Some(crate::scene::normalize_reference(path.into())),
            asset: MaterialAsset::default(),
        }
    }

    /// Resolved material payload, inline or from the last snapshot.
    pub fn material(&self) -> &MaterialAsset {
        &self.asset
    }

    /// Validate the document reference and the inline payload.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(path) = self.path.as_deref() {
            validate_material_document_path(path)?;
        }
        self.asset.validate()
    }
}

fn validate_texture_reference(reference: &str) -> Result<(), String> {
    if reference.is_empty() {
        return Err("Material texture reference must not be empty.".to_string());
    }
    if reference.len() > MAX_MATERIAL_TEXTURE_PATH_BYTES {
        return Err(format!(
            "Material texture reference exceeds {MAX_MATERIAL_TEXTURE_PATH_BYTES} bytes."
        ));
    }
    if reference.chars().any(char::is_control) {
        return Err("Material texture reference contains control characters.".to_string());
    }
    if let Some(index) = reference.strip_prefix("embedded:image/") {
        if index.is_empty() || !index.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(format!(
                "Embedded material texture reference '{reference}' must use embedded:image/<index>."
            ));
        }
        return Ok(());
    }
    if reference.starts_with("embedded:") {
        return Err(format!(
            "Embedded material texture reference '{reference}' is not a supported image marker."
        ));
    }
    validate_project_relative(reference, "Material texture")
}

fn validate_material_document_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("Material document path must not be empty.".to_string());
    }
    if path.len() > MAX_MATERIAL_TEXTURE_PATH_BYTES {
        return Err(format!(
            "Material document path exceeds {MAX_MATERIAL_TEXTURE_PATH_BYTES} bytes."
        ));
    }
    if path.chars().any(char::is_control) {
        return Err("Material document path contains control characters.".to_string());
    }
    validate_project_relative(path, "Material document")?;
    if !path.to_ascii_lowercase().ends_with(".rafmat") {
        return Err("Material documents must use the .rafmat extension.".to_string());
    }
    Ok(())
}

fn validate_project_relative(reference: &str, label: &str) -> Result<(), String> {
    if reference.starts_with('/')
        || reference.contains('\\')
        || reference.contains(':')
        || reference
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(format!(
            "{label} reference '{reference}' must be project-relative without traversal components."
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod parameter_tests {
    use super::*;

    const EXPECTED_PARAMETERS: [&str; 23] = [
        "albedo_r",
        "albedo_g",
        "albedo_b",
        "albedo_a",
        "metallic",
        "roughness",
        "reflectance",
        "emissive_strength",
        "normal_scale",
        "emissive_r",
        "emissive_g",
        "emissive_b",
        "occlusion_strength",
        "alpha_cutoff",
        "double_sided",
        "texture_tiling_u",
        "texture_tiling_v",
        "highlight_enabled",
        "highlight_color_r",
        "highlight_color_g",
        "highlight_color_b",
        "highlight_intensity",
        "highlight_pulse_speed",
    ];

    fn is_toggle(name: &str) -> bool {
        matches!(name, "double_sided" | "highlight_enabled")
    }

    fn sample_value(spec: &MaterialParameterSpec) -> f32 {
        if is_toggle(spec.name) {
            if spec.default == 0.0 {
                1.0
            } else {
                0.0
            }
        } else {
            (spec.min + spec.max) * 0.5
        }
    }

    #[test]
    fn parameter_specs_cover_the_documented_names_and_defaults() {
        let specs = MaterialAsset::parameter_specs();
        assert_eq!(specs.len(), EXPECTED_PARAMETERS.len());
        let material = MaterialAsset::default();
        for (spec, expected) in specs.iter().zip(EXPECTED_PARAMETERS) {
            assert_eq!(spec.name, expected);
            assert!(spec.min.is_finite());
            assert!(spec.max.is_finite());
            assert!(spec.default.is_finite());
            assert!(spec.min <= spec.default);
            assert!(spec.default <= spec.max);
            assert_eq!(
                material.parameter(spec.name),
                Some(spec.default),
                "{} default must match MaterialAsset::default",
                spec.name
            );
            assert!(
                material.validate().is_ok(),
                "default material must validate"
            );
        }
        assert_eq!(material.parameter("unknown"), None);
    }

    #[test]
    fn every_parameter_roundtrips_through_set_and_parameter() {
        let mut material = MaterialAsset::default();
        let specs = MaterialAsset::parameter_specs();
        for spec in specs {
            let target = sample_value(spec);
            material
                .set_parameter(spec.name, target)
                .unwrap_or_else(|error| panic!("{} failed: {error}", spec.name));
            assert_eq!(
                material.parameter(spec.name),
                Some(target),
                "{} readback",
                spec.name
            );
            material
                .validate()
                .unwrap_or_else(|error| panic!("{} invalidated asset: {error}", spec.name));
        }
    }

    #[test]
    fn parameter_name_coverage_matches_the_spec_schema() {
        let specs = MaterialAsset::parameter_specs();
        let material = MaterialAsset::default();
        for name in EXPECTED_PARAMETERS {
            assert!(
                specs.iter().any(|spec| spec.name == name),
                "{name} must have a parameter spec"
            );
            assert!(
                material.parameter(name).is_some(),
                "{name} must be readable"
            );
        }
    }

    #[test]
    fn set_parameter_rejects_unknown_non_finite_and_out_of_range_values() {
        let original = MaterialAsset::default();
        let invalid_cases: [(&str, f32); 14] = [
            ("unknown", 1.0),
            ("roughness", f32::NAN),
            ("metallic", f32::INFINITY),
            ("albedo_r", f32::NEG_INFINITY),
            ("albedo_r", 1.5),
            ("albedo_a", -0.1),
            ("normal_scale", MAX_MATERIAL_NORMAL_SCALE + 1.0),
            ("texture_tiling_u", 0.0),
            ("texture_tiling_v", MAX_MATERIAL_TILING + 1.0),
            (
                "highlight_intensity",
                MAX_MATERIAL_HIGHLIGHT_INTENSITY + 1.0,
            ),
            (
                "highlight_pulse_speed",
                MAX_MATERIAL_HIGHLIGHT_PULSE_SPEED + 1.0,
            ),
            ("double_sided", 0.5),
            ("double_sided", 2.0),
            ("highlight_enabled", -1.0),
        ];
        for (name, value) in invalid_cases {
            let mut material = original.clone();
            assert!(
                material.set_parameter(name, value).is_err(),
                "{name}={value} must be rejected"
            );
            assert_eq!(material, original, "{name}={value} must not mutate");
        }
    }

    #[test]
    fn boolean_toggles_accept_only_zero_or_one() {
        let mut material = MaterialAsset::default();
        material.set_parameter("double_sided", 1.0).unwrap();
        assert!(material.double_sided);
        assert_eq!(material.parameter("double_sided"), Some(1.0));
        material.set_parameter("double_sided", 0.0).unwrap();
        assert!(!material.double_sided);
        assert_eq!(material.parameter("double_sided"), Some(0.0));

        material.set_parameter("highlight_enabled", 1.0).unwrap();
        assert!(material.highlight.enabled);
        material.set_parameter("highlight_enabled", 0.0).unwrap();
        assert!(!material.highlight.enabled);
    }

    #[test]
    fn set_parameter_validates_the_whole_asset_on_a_copy() {
        let mut material = MaterialAsset::default();
        material.base_color_texture = Some("../escape.png".to_string());
        let before = material.clone();
        assert!(material.set_parameter("roughness", 0.25).is_err());
        assert_eq!(material, before);
    }

    #[test]
    fn apply_parameters_map_is_atomic_and_deterministic() {
        let mut material = MaterialAsset::default();
        let parameters = BTreeMap::from([
            ("double_sided".to_string(), 1.0),
            ("highlight_color_b".to_string(), 0.3),
            ("highlight_enabled".to_string(), 1.0),
            ("metallic".to_string(), 1.0),
            ("roughness".to_string(), 0.25),
        ]);
        material.apply_parameters_map(&parameters).unwrap();
        assert_eq!(material.metallic, 1.0);
        assert_eq!(material.roughness, 0.25);
        assert!(material.double_sided);
        assert!(material.highlight.enabled);
        assert_eq!(material.highlight.color, [1.0, 1.0, 0.3]);

        let before = material.clone();
        let invalid = BTreeMap::from([
            ("metallic".to_string(), 0.5),
            ("roughness".to_string(), 4.0),
        ]);
        assert!(material.apply_parameters_map(&invalid).is_err());
        assert_eq!(material, before);
    }
}
