//! Small, cacheable lighting study for the gallery. Never submits a scene frame.
use crate::optimized_lighting::ColorGrade;
use glam::Vec3;
use raf_core::environment::environment_presets;

pub(super) const SIZE: [u32; 2] = [112, 56];

pub(super) fn render(id: &str) -> Option<Vec<u8>> {
    let env = &environment_presets().iter().find(|p| p.id == id)?.settings;
    let grade = ColorGrade::new(env);
    let linear = |rgb: [u8; 3]| Vec3::from_array(rgb.map(|c| (c as f32 / 255.).powf(2.2)));
    let zenith = linear(env.sky.top_color) * env.sky.intensity;
    let horizon = linear(env.sky.horizon_color) * env.sky.intensity;
    let ambient = linear(env.ambient_color) * env.ambient_intensity;
    let sun = linear(env.sun.color) * env.sun.intensity;
    let (az, side) = env.sun.azimuth.sin_cos();
    let (elevation, reach) = env.sun.elevation.sin_cos();
    let light = Vec3::new(side * reach, elevation, az * reach);
    let half = (Vec3::Z + light).normalize_or_zero();
    let floor = (ambient + sun * elevation.max(0.)) * 0.52;
    let [w, h] = SIZE;
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for j in 0..h {
        let y = (j as f32 + 0.5) / h as f32;
        let sky = zenith.lerp(horizon, (1.65 * y).min(1.));
        for i in 0..w {
            let x = (i as f32 + 0.5) / h as f32;
            let mut c = sky;
            if y > 0.64 {
                let distance =
                    ((x - 1.21 + light.x * 0.19) * 2.6).powi(2) + ((y - 0.855) * 16.).powi(2);
                let shadow = if env.shadows.enabled {
                    (1. - distance).max(0.) * env.shadows.strength
                } else {
                    0.
                };
                c = floor * (1. - shadow * 0.86);
            } else {
                let d = (x - 1. - side * 0.78).powi(2) + (y - 0.46 + elevation * 0.34).powi(2);
                if env.sun.disk_visible {
                    c += sun
                        * (if d < 0.0025 {
                            2.
                        } else {
                            env.sun.halo * 0.006 / (0.006 + d)
                        });
                }
                if y > 0.35 + (x - 0.35).abs() * 0.38 || y > 0.40 + (x - 1.74).abs() * 0.53 {
                    c = (floor * 0.52).lerp(horizon, 0.32 + env.sky.haze * 0.36);
                }
            }
            // A folded wall and two skirting lights give night looks a reference white.
            if x > 0.18 && x < 0.83 {
                let face = x < 0.56;
                let slope = if face { 0.56 - x } else { (x - 0.56) * 1.5 };
                if y > 0.23 + slope * 0.24 && y < 0.79 - slope * 0.18 {
                    let cosine = if face { light.z } else { light.x };
                    c = (ambient + sun * cosine.max(0.)) * if face { 0.66 } else { 0.42 };
                    if y > 0.59 && y < 0.62 && face {
                        c += linear(env.sun.color) * (0.38 + env.bloom * 3.);
                    }
                }
            }
            let u = (x - 1.21) / 0.28;
            let v = (0.575 - y) / 0.28;
            let z = 1. - u * u - v * v;
            if z >= 0. {
                let n = Vec3::new(u, v, z.sqrt());
                let bounce = floor.lerp(sky, (v * 2. + 0.5).clamp(0., 1.));
                c = Vec3::new(0.84, 0.36, 0.13) * (ambient * 0.65 + sun * n.dot(light).max(0.))
                    + sun * n.dot(half).max(0.).powi(32)
                    + bounce * 0.19;
            }
            let rgb = grade.apply(c, env.exposure).clamp(Vec3::ZERO, Vec3::ONE);
            pixels.extend(rgb.to_array().map(|v| (255. * v.sqrt() + 0.5) as u8));
            pixels.push(255);
        }
    }
    Some(pixels)
}
