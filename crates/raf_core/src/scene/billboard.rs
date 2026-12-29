//! Data-driven camera-facing billboard assets and scene instances.
//!
//! A billboard descriptor is a portable, serializable payload stored in a
//! project `.rafbillboard` document. The scene component stores the resolved
//! snapshot so the renderer never reads disk during a frame and the scene
//! stays readable when the document is missing.

use serde::{Deserialize, Serialize};

use super::material::{
    MaterialAlphaMode, MaterialAsset, MaterialBillboardMode, MAX_MATERIAL_CONTENT_HASH_BYTES,
    MAX_MATERIAL_NAME_BYTES, MAX_MATERIAL_TEXTURE_PATH_BYTES,
};

/// Extension used by billboard documents under the project assets tree.
pub const BILLBOARD_DOCUMENT_EXTENSION: &str = "rafbillboard";
/// Maximum billboard width or height in metres.
pub const MAX_BILLBOARD_SIZE_METERS: f32 = 1000.0;
/// Maximum byte length of a billboard display name.
pub const MAX_BILLBOARD_NAME_BYTES: usize = MAX_MATERIAL_NAME_BYTES;
/// Maximum byte length of a billboard texture or document reference.
pub const MAX_BILLBOARD_TEXTURE_PATH_BYTES: usize = MAX_MATERIAL_TEXTURE_PATH_BYTES;
/// Maximum byte length of an opaque content hash.
pub const MAX_BILLBOARD_CONTENT_HASH_BYTES: usize = MAX_MATERIAL_CONTENT_HASH_BYTES;
/// Default starter texture copied into projects on first creation.
pub const BILLBOARD_STARTER_TEXTURE: &str = "billboards/textures/soft.png";

/// Portable billboard presentation descriptor.
///
/// The material conversion ([`Self::to_material`]) is the single mapping into
/// the existing Material v2 renderer contract, so billboards reuse the same
/// retained packet, texture ingress, CPU recovery and alpha queues as every
/// other scene surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BillboardAsset {
    /// Human-readable name. Never used as identity.
    pub name: String,
    /// Project-relative base-color image below the project assets folder.
    pub texture: String,
    /// Camera-facing orientation. Only `Camera` and `CameraYaw` are valid.
    pub facing: MaterialBillboardMode,
    /// Physical card dimensions in metres: `[width, height]`.
    pub size: [f32; 2],
    /// Normalized anchor inside the card. `[0.5, 0.0]` is bottom-center.
    pub pivot: [f32; 2],
    /// Linear RGBA tint multiplied with the texture and the instance tint.
    pub tint: [f32; 4],
    /// Alpha handling reused from Material v2.
    pub alpha_mode: MaterialAlphaMode,
    /// Alpha discard threshold used by `Mask`.
    pub alpha_cutoff: f32,
    /// Disable back-face culling. Billboards default to two-sided cards.
    pub double_sided: bool,
    /// Apply scene lighting. Unlit billboards keep their texture color.
    pub lit: bool,
    /// Mirror the card horizontally.
    pub flip_x: bool,
    /// Mirror the card vertically.
    pub flip_y: bool,
    /// Atlas columns for flipbook animation. `1` is a still card.
    pub atlas_columns: u32,
    /// Atlas rows for flipbook animation. `1` is a still card.
    pub atlas_rows: u32,
    /// Flipbook playback rate. `0` holds `atlas_frame`.
    pub atlas_fps: f32,
    /// Loop the flipbook. When false, playback holds the last frame.
    pub atlas_loop: bool,
    /// Still or starting atlas frame, zero-based.
    pub atlas_frame: u32,
    /// Draw order bucket. Higher layers paint after lower layers.
    pub sorting_layer: i32,
    /// Draw order inside a layer. Higher values paint later.
    pub sorting_order: i32,
    /// Participate in the depth test.
    pub depth_test: bool,
    /// Write depth for this card.
    pub depth_write: bool,
    /// Cast directional and local shadows when the node also enables shadows.
    pub casts_shadows: bool,
    /// Optional content hash of the source document.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
}

impl Default for BillboardAsset {
    fn default() -> Self {
        Self {
            name: "Billboard".to_string(),
            texture: String::new(),
            facing: MaterialBillboardMode::CameraYaw,
            size: [1.0, 1.0],
            pivot: [0.5, 0.0],
            tint: [1.0, 1.0, 1.0, 1.0],
            alpha_mode: MaterialAlphaMode::Mask,
            alpha_cutoff: 0.5,
            double_sided: true,
            lit: false,
            flip_x: false,
            flip_y: false,
            atlas_columns: 1,
            atlas_rows: 1,
            atlas_fps: 0.0,
            atlas_loop: true,
            atlas_frame: 0,
            sorting_layer: 0,
            sorting_order: 0,
            depth_test: true,
            depth_write: true,
            casts_shadows: false,
            content_hash: None,
        }
    }
}

impl BillboardAsset {
    /// Create a billboard with a display name and otherwise documented defaults.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// Validate finite/range values, facing mode, tint, pivot and texture path.
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() || self.name.len() > MAX_BILLBOARD_NAME_BYTES {
            return Err(format!(
                "Billboard name must be 1..={MAX_BILLBOARD_NAME_BYTES} bytes."
            ));
        }
        validate_billboard_texture_reference(&self.texture)?;
        if !matches!(
            self.facing,
            MaterialBillboardMode::Camera | MaterialBillboardMode::CameraYaw
        ) {
            return Err("Billboard facing must be camera or camera_yaw.".to_string());
        }
        if self
            .size
            .iter()
            .any(|value| !value.is_finite() || *value <= 0.0 || *value > MAX_BILLBOARD_SIZE_METERS)
        {
            return Err(format!(
                "Billboard size must be finite and within 0..{MAX_BILLBOARD_SIZE_METERS} metres."
            ));
        }
        if self
            .pivot
            .iter()
            .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
        {
            return Err("Billboard pivot must be finite and within 0..1.".to_string());
        }
        if self
            .tint
            .iter()
            .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
        {
            return Err("Billboard tint must be finite and within 0..1.".to_string());
        }
        if !self.alpha_cutoff.is_finite() || !(0.0..=1.0).contains(&self.alpha_cutoff) {
            return Err("Billboard alpha cutoff must be finite and within 0..1.".to_string());
        }
        if self.atlas_columns == 0
            || self.atlas_rows == 0
            || self.atlas_columns > 64
            || self.atlas_rows > 64
        {
            return Err("Billboard atlas size must be 1..=64 on each axis.".to_string());
        }
        if !self.atlas_fps.is_finite() || self.atlas_fps < 0.0 || self.atlas_fps > 120.0 {
            return Err("Billboard atlas fps must be finite and within 0..=120.".to_string());
        }
        if self.atlas_frame >= self.atlas_columns.saturating_mul(self.atlas_rows) {
            return Err("Billboard atlas frame is outside the atlas.".to_string());
        }
        if let Some(hash) = self.content_hash.as_deref() {
            if hash.is_empty()
                || hash.len() > MAX_BILLBOARD_CONTENT_HASH_BYTES
                || !hash.bytes().all(|byte| byte.is_ascii_graphic())
            {
                return Err(format!(
                    "Billboard content hash must be 1..={MAX_BILLBOARD_CONTENT_HASH_BYTES} printable ASCII bytes."
                ));
            }
        }
        Ok(())
    }

    /// Effective linear albedo after multiplying the instance tint.
    pub fn effective_albedo(&self, instance_tint: [u8; 4]) -> [f32; 4] {
        let channel = |value: u8| f32::from(value) / 255.0;
        let tint = |value: f32| {
            if value.is_finite() {
                value.clamp(0.0, 1.0)
            } else {
                1.0
            }
        };
        [
            (tint(self.tint[0]) * channel(instance_tint[0])).clamp(0.0, 1.0),
            (tint(self.tint[1]) * channel(instance_tint[1])).clamp(0.0, 1.0),
            (tint(self.tint[2]) * channel(instance_tint[2])).clamp(0.0, 1.0),
            (tint(self.tint[3]) * channel(instance_tint[3])).clamp(0.0, 1.0),
        ]
    }

    /// Convert into the existing Material v2 contract used by the renderer.
    pub fn to_material(&self, instance_tint: [u8; 4]) -> MaterialAsset {
        let mut material = MaterialAsset::new(self.name.clone());
        material.albedo = self.effective_albedo(instance_tint);
        material.base_color_texture =
            (!self.texture.trim().is_empty()).then(|| self.texture.trim().to_string());
        material.metallic = 0.0;
        material.roughness = 0.85;
        material.alpha_mode = self.alpha_mode;
        material.alpha_cutoff = self.alpha_cutoff;
        material.double_sided = self.double_sided;
        material.billboard_mode = self.facing;
        material
    }

    /// Frame count of the authored atlas.
    pub fn atlas_frame_count(&self) -> u32 {
        self.atlas_columns
            .max(1)
            .saturating_mul(self.atlas_rows.max(1))
    }

    /// Resolve the visible atlas frame for a clock and optional instance override.
    pub fn resolved_frame(&self, time_seconds: f32, instance_frame: Option<u32>) -> u32 {
        let count = self.atlas_frame_count();
        if let Some(frame) = instance_frame {
            return frame % count;
        }
        if self.atlas_fps <= 0.0 || count <= 1 {
            return self.atlas_frame % count;
        }
        let advanced = (time_seconds.max(0.0) * self.atlas_fps).floor() as u32;
        if self.atlas_loop {
            (self.atlas_frame + advanced) % count
        } else {
            (self.atlas_frame + advanced).min(count - 1)
        }
    }

    /// UV rectangle `[u0, v0, u1, v1]` for one atlas frame, including flips.
    pub fn atlas_uv_rect(&self, frame: u32) -> [f32; 4] {
        let columns = self.atlas_columns.max(1);
        let rows = self.atlas_rows.max(1);
        let count = columns.saturating_mul(rows);
        let frame = frame % count;
        let column = frame % columns;
        let row = frame / columns;
        let mut u0 = column as f32 / columns as f32;
        let mut v0 = row as f32 / rows as f32;
        let mut u1 = (column + 1) as f32 / columns as f32;
        let mut v1 = (row + 1) as f32 / rows as f32;
        if self.flip_x {
            std::mem::swap(&mut u0, &mut u1);
        }
        if self.flip_y {
            std::mem::swap(&mut v0, &mut v1);
        }
        [u0, v0, u1, v1]
    }
}

/// Validate a billboard texture reference shape without touching the disk.
pub fn validate_billboard_texture_reference(reference: &str) -> Result<(), String> {
    if reference.is_empty() {
        return Err("Billboard texture must not be empty.".to_string());
    }
    if reference.len() > MAX_BILLBOARD_TEXTURE_PATH_BYTES {
        return Err(format!(
            "Billboard texture reference exceeds {MAX_BILLBOARD_TEXTURE_PATH_BYTES} bytes."
        ));
    }
    if reference.chars().any(char::is_control) {
        return Err("Billboard texture reference contains control characters.".to_string());
    }
    if reference.starts_with("embedded:") {
        return Err(
            "Billboard texture must be an exported project image, not an embedded marker."
                .to_string(),
        );
    }
    validate_project_relative(reference, "Billboard texture")?;
    let extension = reference
        .rsplit_once('.')
        .map(|(_, value)| value)
        .unwrap_or("");
    if extension.is_empty() {
        return Err("Billboard texture reference requires a file extension.".to_string());
    }
    Ok(())
}

/// Validate a project-relative `.rafbillboard` document reference.
pub fn validate_billboard_reference(reference: &str) -> Result<(), String> {
    if reference.is_empty() {
        return Err("Billboard asset reference must not be empty.".to_string());
    }
    if reference.len() > MAX_BILLBOARD_TEXTURE_PATH_BYTES {
        return Err(format!(
            "Billboard asset reference exceeds {MAX_BILLBOARD_TEXTURE_PATH_BYTES} bytes."
        ));
    }
    if reference.chars().any(char::is_control) {
        return Err("Billboard asset reference contains control characters.".to_string());
    }
    validate_project_relative(reference, "Billboard asset")?;
    if !reference
        .to_ascii_lowercase()
        .ends_with(&format!(".{BILLBOARD_DOCUMENT_EXTENSION}"))
    {
        return Err(format!(
            "Billboard assets must use the .{BILLBOARD_DOCUMENT_EXTENSION} extension."
        ));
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

/// Scene instance of a billboard asset.
///
/// The snapshot stores the last resolved asset so the renderer stays
/// deterministic and never reads project files in the frame path. Stateful
/// per-instance overrides stay here and never mutate the shared asset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BillboardComponent {
    /// Project-relative `.rafbillboard` path under the project assets folder.
    pub asset: String,
    /// Last resolved document snapshot used by the renderer.
    pub snapshot: BillboardAsset,
    /// Hide this instance without deleting it or changing the asset.
    pub visible: bool,
    /// Multiplicative RGBA instance tint; white is the identity.
    pub tint: [u8; 4],
    /// Optional instance atlas frame. `None` uses the asset clock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<u32>,
    /// Optional instance sorting layer override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sorting_layer: Option<i32>,
    /// Optional instance sorting order override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sorting_order: Option<i32>,
}

impl Default for BillboardComponent {
    fn default() -> Self {
        Self {
            asset: String::new(),
            snapshot: BillboardAsset::default(),
            visible: true,
            tint: [255, 255, 255, 255],
            frame: None,
            sorting_layer: None,
            sorting_order: None,
        }
    }
}

impl BillboardComponent {
    /// Create a component referencing an unresolved asset path.
    pub fn new(asset: impl Into<String>) -> Self {
        Self {
            asset: asset.into(),
            ..Self::default()
        }
    }

    /// Create a component using a loaded document snapshot.
    pub fn resolved(asset: impl Into<String>, snapshot: BillboardAsset) -> Self {
        Self {
            asset: asset.into(),
            snapshot,
            visible: true,
            tint: [255, 255, 255, 255],
            frame: None,
            sorting_layer: None,
            sorting_order: None,
        }
    }

    /// Effective sorting pair used by the transparent draw order.
    pub fn sorting_key(&self) -> (i32, i32) {
        (
            self.sorting_layer.unwrap_or(self.snapshot.sorting_layer),
            self.sorting_order.unwrap_or(self.snapshot.sorting_order),
        )
    }

    /// Validate the reference shape and the snapshot payload.
    pub fn validate(&self) -> Result<(), String> {
        validate_billboard_reference(&self.asset)?;
        self.snapshot.validate()
    }

    /// Whether the renderer should draw this instance.
    pub fn is_active(&self) -> bool {
        self.visible
    }
}

#[cfg(test)]
mod tests {
    use super::super::material::{MaterialAlphaMode, MaterialBillboardMode};
    use super::*;

    #[test]
    fn defaults_validate_and_preserve_documented_values() {
        let billboard = BillboardAsset::default();
        assert_eq!(billboard.facing, MaterialBillboardMode::CameraYaw);
        assert_eq!(billboard.size, [1.0, 1.0]);
        assert_eq!(billboard.pivot, [0.5, 0.0]);
        assert_eq!(billboard.alpha_mode, MaterialAlphaMode::Mask);
        assert!(billboard.double_sided);
        assert!(!billboard.lit);
        let mut valid = BillboardAsset::new("Sign");
        valid.texture = "textures/sign.png".to_string();
        valid.validate().expect("valid billboard asset");
        let component = BillboardComponent::resolved("billboards/sign.rafbillboard", valid);
        component.validate().expect("valid billboard component");
        assert!(component.is_active());
    }

    #[test]
    fn validation_rejects_bad_facing_size_pivot_tint_and_paths() {
        let mut asset = BillboardAsset::new("Sign");
        asset.texture = "textures/sign.png".to_string();
        for invalid in [
            "../escape.png",
            "textures/../escape.png",
            "/absolute.png",
            "embedded:image/0",
        ] {
            asset.texture = invalid.to_string();
            assert!(asset.validate().is_err(), "{invalid} must be rejected");
        }
        asset.texture = "textures/sign.png".to_string();
        asset.facing = MaterialBillboardMode::None;
        assert!(asset.validate().is_err());
        asset.facing = MaterialBillboardMode::Camera;
        asset.size = [0.0, 1.0];
        assert!(asset.validate().is_err());
        asset.size = [1.0, 1.0];
        asset.pivot = [0.5, 1.5];
        assert!(asset.validate().is_err());
        asset.pivot = [0.5, 0.0];
        asset.tint = [1.2, 1.0, 1.0, 1.0];
        assert!(asset.validate().is_err());
    }

    #[test]
    fn material_conversion_and_instance_tint_are_multiplicative() {
        let mut asset = BillboardAsset::new("Card");
        asset.texture = "textures/sign.png".to_string();
        asset.tint = [0.5, 0.75, 1.0, 1.0];
        asset.facing = MaterialBillboardMode::Camera;
        asset.lit = true;
        let material = asset.to_material([255, 128, 255, 255]);
        assert_eq!(
            material.base_color_texture.as_deref(),
            Some("textures/sign.png")
        );
        assert_eq!(material.billboard_mode, MaterialBillboardMode::Camera);
        assert_eq!(material.alpha_mode, MaterialAlphaMode::Mask);
        assert!(material.albedo[1] < 0.75 && material.albedo[1] > 0.37);
    }
}
