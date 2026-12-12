//! Material v2 data core.
//!
//! This module owns the portable, serializable material description consumed by
//! scenes, importers and authoring tools. It intentionally contains no GPU
//! types: the renderer receives a [`MaterialAsset`] and resolves textures
//! through the normal asset ingress. Channel-packed metallic/roughness data is
//! optional; scalar `metallic`/`roughness` factors are always sufficient.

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
/// Maximum UV tiling multiplier per axis.
pub const MAX_MATERIAL_TILING: f32 = 128.0;
/// Maximum absolute normal-map scale. Negative values flip the green channel
/// convention; the magnitude is still bounded.
pub const MAX_MATERIAL_NORMAL_SCALE: f32 = 100.0;
/// Maximum highlight intensity multiplier.
pub const MAX_MATERIAL_HIGHLIGHT_INTENSITY: f32 = 8.0;
/// Maximum highlight pulse speed in cycles per second.
pub const MAX_MATERIAL_HIGHLIGHT_PULSE_SPEED: f32 = 16.0;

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
        if self.color.iter().any(|value| !value.is_finite() || !(0.0..=1.0).contains(value)) {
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
        if self
            .texture_tiling
            .iter()
            .any(|value| !value.is_finite() || *value <= 0.0 || *value > MAX_MATERIAL_TILING)
        {
            return Err(format!(
                "Material texture tiling must be finite and within 0..{MAX_MATERIAL_TILING}."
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
