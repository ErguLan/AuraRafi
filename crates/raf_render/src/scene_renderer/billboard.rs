//! Billboard job helpers shared by the retained scene renderer.
//!
//! Billboard cards reuse the existing Material v2 contract: the asset converts
//! into a material row and the shared billboard quad mesh is oriented and sized
//! from the asset descriptor around the authored node origin.

use glam::{Mat4, Vec3};
use raf_core::scene::billboard::BillboardAsset;
use raf_core::scene::MaterialBillboardMode;

use super::JobMaterial;
use crate::geometry::primitives;
use crate::geometry::MeshData;
use crate::texture::linear_to_srgb;
use std::sync::Arc;

/// Material row for a billboard instance. Goes through MaterialAsset conversion
/// so every renderer feature sees the same alpha, tint, facing and texture data.
impl JobMaterial {
    pub(super) fn from_billboard(asset: &BillboardAsset, instance_tint: [u8; 4]) -> Self {
        Self::from_asset(&asset.to_material(instance_tint))
    }
}

/// Display-space tint used by the product instance path.
pub(super) fn base_color(asset: &BillboardAsset, instance_tint: [u8; 4]) -> [u8; 4] {
    let albedo = asset.effective_albedo(instance_tint);
    [
        linear_to_srgb(albedo[0]),
        linear_to_srgb(albedo[1]),
        linear_to_srgb(albedo[2]),
        (albedo[3] * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

/// World-space transform for one billboard card.
///
/// The authored rotation is overridden so the card faces the active camera.
/// Translation comes from the node world origin, scale multiplies the asset
/// size, and the asset pivot offsets the card around that origin. The shared
/// unit quad keeps a [-0.5, 0.5] local extent before this transform.
pub(super) fn billboard_model(world: Mat4, camera_position: Vec3, asset: &BillboardAsset) -> Mat4 {
    let pivot_position = world.w_axis.truncate();
    if !pivot_position.is_finite() || !camera_position.is_finite() {
        return world;
    }
    let finite_positive = |value: f32, fallback: f32| {
        if value.is_finite() && value > 0.0 {
            value
        } else {
            fallback
        }
    };
    let scale = Vec3::new(
        finite_positive(world.x_axis.length(), 1.0),
        finite_positive(world.y_axis.length(), 1.0),
        finite_positive(world.z_axis.length(), 1.0),
    );
    let width = finite_positive(asset.size[0], 1.0) * scale.x;
    let height = finite_positive(asset.size[1], 1.0) * scale.y;
    let pivot = [
        if asset.pivot[0].is_finite() { asset.pivot[0].clamp(0.0, 1.0) } else { 0.5 },
        if asset.pivot[1].is_finite() { asset.pivot[1].clamp(0.0, 1.0) } else { 0.0 },
    ];
    let to_camera = camera_position - pivot_position;
    let (right, up, forward) = match asset.facing {
        MaterialBillboardMode::Camera => {
            let forward = to_camera.try_normalize().unwrap_or(Vec3::Z);
            let right = Vec3::Y.cross(forward).try_normalize().unwrap_or(Vec3::X);
            let up = forward.cross(right).try_normalize().unwrap_or(Vec3::Y);
            (right, up, forward)
        }
        _ => {
            let horizontal = Vec3::new(to_camera.x, 0.0, to_camera.z);
            let forward = horizontal.try_normalize().unwrap_or(Vec3::Z);
            let right = Vec3::Y.cross(forward).try_normalize().unwrap_or(Vec3::X);
            (right, Vec3::Y, forward)
        }
    };
    let origin = pivot_position
        + right * ((0.5 - pivot[0]) * width)
        + up * ((0.5 - pivot[1]) * height);
    Mat4::from_cols(
        (right * width).extend(0.0),
        (up * height).extend(0.0),
        (forward * scale.z).extend(0.0),
        origin.extend(1.0),
    )
}

/// Stable shadow transform for a billboard card. Camera facing is omitted so
/// the retained shadow caster list does not rebuild when the view moves.
pub(super) fn billboard_shadow_model(world: Mat4, asset: &BillboardAsset) -> Mat4 {
    let finite_positive = |value: f32, fallback: f32| {
        if value.is_finite() && value > 0.0 {
            value
        } else {
            fallback
        }
    };
    let scale = Vec3::new(
        finite_positive(world.x_axis.length(), 1.0),
        finite_positive(world.y_axis.length(), 1.0),
        finite_positive(world.z_axis.length(), 1.0),
    );
    let width = finite_positive(asset.size[0], 1.0) * scale.x;
    let height = finite_positive(asset.size[1], 1.0) * scale.y;
    let pivot = [
        if asset.pivot[0].is_finite() {
            asset.pivot[0].clamp(0.0, 1.0)
        } else {
            0.5
        },
        if asset.pivot[1].is_finite() {
            asset.pivot[1].clamp(0.0, 1.0)
        } else {
            0.0
        },
    ];
    let origin = world.w_axis.truncate()
        + world.x_axis.truncate().normalize_or_zero() * ((0.5 - pivot[0]) * width)
        + world.y_axis.truncate().normalize_or_zero() * ((0.5 - pivot[1]) * height);
    Mat4::from_cols(
        (world.x_axis.truncate().normalize_or_zero() * width).extend(0.0),
        (world.y_axis.truncate().normalize_or_zero() * height).extend(0.0),
        (world.z_axis.truncate().normalize_or_zero() * scale.z).extend(0.0),
        origin.extend(1.0),
    )
}

/// Card mesh whose UVs address one atlas frame, including authored flips.
pub(super) fn billboard_card_mesh(asset: &BillboardAsset, frame: u32) -> Arc<MeshData> {
    let mut mesh = primitives::billboard_quad();
    let [u0, v0, u1, v1] = asset.atlas_uv_rect(frame);
    // The shared quad stores bottom-left, bottom-right, top-right, top-left.
    let mapped = [[u0, v1], [u1, v1], [u1, v0], [u0, v0]];
    for (uv, mapped_uv) in mesh.uvs.iter_mut().zip(mapped) {
        *uv = mapped_uv;
    }
    for (uv, mapped_uv) in mesh.uv1s.iter_mut().zip(mapped) {
        *uv = mapped_uv;
    }
    Arc::new(mesh)
}

/// True when the card needs a unique UV mesh instead of the shared unit quad.
pub(super) fn billboard_needs_unique_uv(asset: &BillboardAsset) -> bool {
    asset.flip_x || asset.flip_y || asset.atlas_columns > 1 || asset.atlas_rows > 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use raf_core::scene::billboard::BillboardAsset;
    use raf_core::scene::MaterialBillboardMode;
    use super::super::JobMaterial;

    fn approx(left: Vec3, right: Vec3) -> bool {
        (left - right).length() < 1e-4
    }

    #[test]
    fn yaw_billboard_keeps_upright_scale_and_bottom_pivot() {
        let mut asset = BillboardAsset::new("Sign");
        asset.texture = "textures/sign.png".to_string();
        asset.size = [2.0, 1.0];
        asset.pivot = [0.5, 0.0];
        asset.facing = MaterialBillboardMode::CameraYaw;
        let world = Mat4::from_translation(Vec3::new(0.0, 2.0, 0.0));
        let model = billboard_model(world, Vec3::new(0.0, 2.0, 5.0), &asset);
        let origin = model.w_axis.truncate();
        assert!(approx(origin, Vec3::new(0.0, 2.5, 0.0)));
        assert!((model.x_axis.length() - 2.0).abs() < 1e-4);
        assert!((model.y_axis.length() - 1.0).abs() < 1e-4);
        assert!(approx(model.y_axis.truncate(), Vec3::Y));
        assert!(model.z_axis.z > 0.0);
    }

    #[test]
    fn spherical_billboard_faces_the_camera_and_material_uses_alpha_mode() {
        let mut asset = BillboardAsset::new("Sign");
        asset.texture = "textures/sign.png".to_string();
        asset.facing = MaterialBillboardMode::Camera;
        asset.alpha_mode = raf_core::scene::MaterialAlphaMode::Blend;
        let world = Mat4::from_translation(Vec3::new(1.0, 1.0, 0.0));
        let camera = Vec3::new(1.0, 3.0, 4.0);
        let model = billboard_model(world, camera, &asset);
        let expected_forward = (camera - Vec3::new(1.0, 1.0, 0.0)).normalize();
        assert!(approx(model.z_axis.truncate().normalize(), expected_forward));
        let material = JobMaterial::from_billboard(&asset, [255, 255, 255, 255]);
        assert_eq!(material.alpha_mode, raf_core::scene::MaterialAlphaMode::Blend);
        assert_eq!(material.billboard_mode, MaterialBillboardMode::Camera);
        assert!(material.textures[0].is_some());
    }
}
