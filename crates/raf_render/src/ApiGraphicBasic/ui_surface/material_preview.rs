//! Small analytic material study. The retained store owns the result, keyed
//! by factors only. No disk access, scene mutation or separate graphics device.
use glam::{Quat, Vec3};

pub(super) const PREFIX: &str = "builtin://material/";
pub(super) const SIZE: [u32; 2] = [128, 64];

pub(super) fn render(payload: &str) -> Option<Vec<u8>> {
    if payload.len() > 128 {
        return None;
    }
    let mut values = payload.split('/');
    let mut next = || values.next()?.parse::<f32>().ok().filter(|v| v.is_finite());
    let base = Vec3::new(next()?, next()?, next()?).clamp(Vec3::ZERO, Vec3::ONE);
    let metal = next()?.clamp(0., 1.);
    let rough = next()?.clamp(0., 1.);
    let emission = Vec3::new(next()?, next()?, next()?).clamp(Vec3::ZERO, Vec3::splat(64.));
    let reflectance = next().unwrap_or(0.04).clamp(0.,1.);
    if values.next().is_some() {
        return None;
    }
    let mut image = Vec::with_capacity((SIZE[0] * SIZE[1] * 4) as usize);
    let light = Vec3::new(-0.45, 0.8, 0.5).normalize();
    let rotation = Quat::from_rotation_x(0.36) * Quat::from_rotation_y(-0.57);
    let inv = rotation.conjugate();
    let dir = inv * -Vec3::Z;
    for y in 0..SIZE[1] {
        for x in 0..SIZE[0] {
            let u = x as f32 + 0.5;
            let v = 32.0 - (y as f32 + 0.5);
            let mut n = None;
            if u < 64.0 {
                let p = Vec3::new(u - 32., v, 0.) / 27.;
                let z2 = 1. - p.length_squared();
                if z2 >= 0. {
                    n = Some(p + Vec3::Z * z2.sqrt());
                }
            } else {
                let o = inv * Vec3::new(u - 96., v, 60.);
                let a = (Vec3::splat(-19.) - o) / dir;
                let b = (Vec3::splat(19.) - o) / dir;
                let t = a.min(b).max_element();
                if t <= a.max(b).min_element() {
                    let hit = o + dir * t;
                    let d = hit.abs();
                    let axis = if d.x > d.y && d.x > d.z {
                        Vec3::X
                    } else if d.y > d.z {
                        Vec3::Y
                    } else {
                        Vec3::Z
                    };
                    n = Some(rotation * (axis * hit.signum()));
                }
            }
            let rgb = if let Some(normal) = n {
                let (kd, ks) =
                    crate::optimized_lighting::ggx(normal, Vec3::Z, light, base, metal, rough, reflectance);
                let studio = 0.15 + 0.8 * (normal.y * 0.5 + 0.5).powi(2);
                let reflected = Vec3::splat(reflectance).lerp(base, metal) * studio * (1.0 - 0.65 * rough);
                kd * (0.24 + normal.dot(light).max(0.0)) + ks + reflected + emission
            } else {
                Vec3::splat(0.022 + (v + 32.) * 0.0005)
            };
            image.extend(
                crate::optimized_lighting::expose(rgb, 1.)
                    .to_array()
                    .map(crate::texture::linear_to_srgb),
            );
            image.push(255);
        }
    }
    Some(image)
}
