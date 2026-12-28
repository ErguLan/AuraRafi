//! Allocation-free improved light response. Current technology bypasses all of this.
use glam::Vec3;

pub(crate) fn direct(shade: f32, steps: f32, softness: f32) -> f32 {
    if steps < 2.0 {
        return shade;
    }
    let x = shade * steps;
    let band = x.floor();
    let half = softness.clamp(0.0, 1.0) * 0.5;
    if half <= 0.0 {
        return (x + 0.5).floor() / steps;
    }
    let t = ((x - band - 0.5 + half) / (2.0 * half)).clamp(0.0, 1.0);
    ((band + t * t * (3.0 - 2.0 * t)) / steps).clamp(0.0, 1.0)
}
pub(crate) fn ambient(color: Vec3, normal_y: f32) -> Vec3 {
    let upper = normal_y.clamp(-1.0, 1.0) * 0.5 + 0.5;
    (color * Vec3::new(0.45, 0.50, 0.62)).lerp(color, upper)
}
/// A continuous highlight shoulder; no HDR framebuffer or extra tone-map pass.
pub(crate) fn expose(color: Vec3, exposure: f32) -> Vec3 {
    (color * exposure).map(|v| {
        if v <= 0.8 {
            v.max(0.0)
        } else {
            0.8 + 0.2 * (v - 0.8) / (v - 0.6)
        }
    })
}

/// Shared by the material inspector and the CPU rasterizer. Returns the
/// energy left for diffuse and the directional specular response times N.L.
pub(crate) fn ggx(
    n: Vec3,
    view: Vec3,
    light: Vec3,
    albedo: Vec3,
    metal: f32,
    roughness: f32,
    reflectance: f32,
) -> (Vec3, Vec3) {
    let h = (view + light).normalize_or_zero();
    let nl = n.dot(light).clamp(0.0, 1.0);
    let nv = n.dot(view).abs().clamp(0.0001, 1.0);
    let nh = n.dot(h).clamp(0.0, 1.0);
    let a2 = (roughness * roughness).max(0.025).powi(2);
    let d = a2 / (std::f32::consts::PI * (nh * nh * (a2 - 1.0) + 1.0).powi(2));
    let g = |v: f32| (v * v * (1.0 - a2) + a2).sqrt();
    let visibility = 0.5 / (nl * g(nv) + nv * g(nl)).max(0.0001);
    let f0 = Vec3::splat(reflectance).lerp(albedo, metal);
    let f = f0.lerp(Vec3::ONE, (1.0 - view.dot(h).clamp(0.0, 1.0)).powi(5));
    (
        albedo * (Vec3::ONE - f) * (1.0 - metal),
        f * (d * visibility * nl),
    )
}

/// Frame-local linear grading. The CPU reference shares the filmic shoulder
/// and artistic controls, excluding effects that sample neighboring pixels.
#[derive(Clone, Copy, Debug, Default)]
pub struct ColorGrade {
    enabled: bool,
    contrast: f32,
    saturation: f32,
    vibrance: f32,
    warmth: f32,
    lift: f32,
}
impl ColorGrade {
    pub fn new(s: &raf_core::environment::EnvironmentSettings) -> Self {
        Self {
            enabled: s.filmic,
            contrast: 2. * (s.contrast - 1.),
            saturation: s.saturation,
            vibrance: s.vibrance,
            warmth: 0.19 * s.warmth,
            lift: 0.055 * s.lift,
        }
    }
    #[inline]
    pub fn apply(self, color: Vec3, exposure: f32) -> Vec3 {
        if !self.enabled {
            return expose(color, exposure);
        }
        let mut rgb =
            (color * exposure).max(Vec3::ZERO) * Vec3::new(1. + self.warmth, 1., 1. - self.warmth);
        let peak = rgb.max_element();
        if peak > 0.58 {
            let over = peak - 0.58;
            rgb *= (0.58 + over * 0.42 / (0.42 + over)) / peak;
        }
        let l = rgb.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        let chroma = rgb.max_element() - rgb.min_element();
        let saturation = self.saturation * (1. + self.vibrance * (1. - chroma));
        let value = l
            + self.contrast * (l - 0.18) * (1. - l) * (l * 5.).min(1.)
            + self.lift * (1. - l) * (1. - l);
        let center = value.clamp(0., 1.);
        let delta = (rgb - Vec3::splat(l)) * saturation;
        let headroom = (1. - center) / delta.max_element().max(1e-6);
        let footroom = center / (-delta.min_element()).max(1e-6);
        Vec3::splat(center) + delta * headroom.min(footroom).min(1.)
    }
}

#[derive(Clone, Copy)]
pub struct SurfaceLighting {
    pub ambient: Vec3,
    pub sun: Vec3,
    pub steps: f32,
    pub softness: f32,
    pub exposure: f32,
    pub grade: ColorGrade,
}
impl SurfaceLighting {
    pub fn current(ambient: Vec3, sun: Vec3, steps: f32) -> Self {
        Self {
            ambient,
            sun,
            steps,
            softness: 0.0,
            exposure: 0.0,
            grade: ColorGrade::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn optimized_light_response_is_bounded_monotonic_and_preserves_midtones() {
        assert_eq!(ambient(Vec3::ONE, 1.0), Vec3::ONE);
        assert_eq!(ambient(Vec3::ONE, -1.0), Vec3::new(0.45, 0.50, 0.62));
        assert_eq!(expose(Vec3::splat(0.5), 1.0), Vec3::splat(0.5));
        let mut previous = Vec3::ZERO;
        for i in 0..1000 {
            let next = expose(Vec3::splat(i as f32 * 0.01), 4.0);
            assert!(
                next.is_finite()
                    && next.min_element() >= previous.min_element()
                    && next.max_element() <= 1.0
            );
            previous = next;
        }
        for steps in 2..=6 {
            let steps = steps as f32;
            assert_eq!(direct(0.0, steps, 0.35), 0.0);
            assert_eq!(direct(1.0, steps, 0.35), 1.0);
            for i in 0..steps as usize {
                let boundary = (i as f32 + 0.5) / steps;
                assert!(
                    (direct(boundary - 1e-5, steps, 0.35) - direct(boundary + 1e-5, steps, 0.35))
                        .abs()
                        < 0.001
                );
            }
            for i in 0..=100 {
                let s = i as f32 / 100.0;
                assert_eq!(direct(s, steps, 0.0), (s * steps + 0.5).floor() / steps);
            }
        }
    }
}
