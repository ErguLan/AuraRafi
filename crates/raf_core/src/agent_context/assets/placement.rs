//! Suggestions use authored frames and actual support points, never guessed front axes.
use super::*;
use glam::{Quat, Vec3};
fn vector(value: &Value) -> Option<Vec3> {
    let a: [f32; 3] = serde_json::from_value(value.clone()).ok()?;
    let v = Vec3::from_array(a);
    (v.is_finite() && v.length_squared() > 1e-10).then(|| v.normalize())
}
pub(super) fn suggest(info: &AssetRecommendationMetadata, args: &Value) -> Option<Value> {
    let from = vector(&json!(info.up_axis?))?;
    let to = vector(args.get("surface_normal").or_else(|| args.get("up"))?)?;
    let mut rotation = Quat::from_rotation_arc(from, to);
    if let (Some(source), Some(target)) = (info.forward_axis, args.get("forward")) {
        let source = rotation * vector(&json!(source))?;
        let target = vector(target)?;
        let a = (source - to * source.dot(to)).normalize_or_zero();
        let b = (target - to * target.dot(to)).normalize_or_zero();
        if a != Vec3::ZERO && b != Vec3::ZERO {
            rotation = Quat::from_axis_angle(to, to.dot(a.cross(b)).atan2(a.dot(b))) * rotation;
        }
    }
    let dimensions = info.dimensions.map(|d| {
        let m = glam::Mat3::from_quat(rotation);
        (m.x_axis.abs() * d[0] + m.y_axis.abs() * d[1] + m.z_axis.abs() * d[2]).to_array()
    });
    let support: Vec<_> = info
        .support_points
        .iter()
        .map(|p| (rotation * Vec3::from_array(*p)).to_array())
        .collect();
    Some(
        json!({"rotation_xyzw":rotation.to_array(),"oriented_dimensions":dimensions,"support_points":support,"space":"asset_local","applied":false,"collision_verified":false}),
    )
}
