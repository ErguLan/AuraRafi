//! Deterministic low-discrepancy sampling and SH L1 helpers.
//!
//! Every ray direction is derived from a fixed Hammersley sequence, so baking
//! the same scene twice produces bit-identical images on the same platform.

use glam::Vec3;

pub const SH_Y00: f32 = 0.282_094_79;
pub const SH_Y1: f32 = 0.488_602_52;

/// Van der Corput radical inverse in base 2.
pub fn radical_inverse_vdc(mut bits: u32) -> f32 {
    bits = bits.reverse_bits();
    bits as f32 * 2.328_306_4e-10
}

/// One point in the two-dimensional Hammersley set.
pub fn hammersley(index: u32, count: u32) -> [f32; 2] {
    let count = count.max(1);
    let index = index.min(count.saturating_sub(1));
    [index as f32 / count as f32, radical_inverse_vdc(index)]
}

/// Orthonormal tangent frame around `normal` (Duff et al., branchless).
pub fn tangent_frame(normal: Vec3) -> (Vec3, Vec3) {
    let n = normal.normalize_or(Vec3::Y);
    let sign = if n.z >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (sign + n.z);
    let b = n.x * n.y * a;
    (
        Vec3::new(1.0 + sign * n.x * n.x * a, sign * b, -sign * n.x),
        Vec3::new(b, sign + n.y * n.y * a, -n.y),
    )
}

/// Cosine-weighted hemisphere direction around `normal`.
///
/// `sample.x` selects the azimuth and `sample.y` the cosine-weighted polar
/// angle. The returned direction is unit length and lies in the hemisphere.
pub fn cosine_hemisphere(sample: [f32; 2], normal: Vec3) -> Vec3 {
    let phi = std::f32::consts::TAU * sample[0];
    let cos_theta = (1.0 - sample[1]).max(0.0).sqrt();
    let sin_theta = sample[1].max(0.0).sqrt();
    let (tangent, bitangent) = tangent_frame(normal);
    (tangent * (phi.cos() * sin_theta)
        + bitangent * (phi.sin() * sin_theta)
        + normal.normalize_or(Vec3::Y) * cos_theta)
        .normalize_or(normal)
}

/// SH L1 basis in `[Y00, Y1-1, Y10, Y11]` order.
pub fn sh_basis(direction: Vec3) -> [f32; 4] {
    [
        SH_Y00,
        SH_Y1 * direction.y,
        SH_Y1 * direction.z,
        SH_Y1 * direction.x,
    ]
}

/// Irradiance from radiance SH L1 coefficients (Lambert convolution).
pub fn sh_irradiance(sh: [[f32; 4]; 3], normal: Vec3) -> [f32; 3] {
    let normal = normal.normalize_or(Vec3::Y);
    let basis = sh_basis(normal);
    let a0 = std::f32::consts::PI;
    let a1 = 2.0 * std::f32::consts::PI / 3.0;
    let weights = [a0 * basis[0], a1 * basis[1], a1 * basis[2], a1 * basis[3]];
    let mut result = [0.0; 3];
    for (channel, output) in result.iter_mut().enumerate() {
        *output = sh[channel][0] * weights[0]
            + sh[channel][1] * weights[1]
            + sh[channel][2] * weights[2]
            + sh[channel][3] * weights[3];
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hammersley_points_are_bounded_and_deterministic() {
        for index in 0..64 {
            let point = hammersley(index, 64);
            assert!((0.0..=1.0).contains(&point[0]));
            assert!((0.0..=1.0).contains(&point[1]));
            assert_eq!(point, hammersley(index, 64));
        }
    }

    #[test]
    fn cosine_hemisphere_stays_above_the_normal_plane() {
        let normal = Vec3::new(0.3, 0.9, -0.2).normalize();
        for index in 0..128 {
            let direction = cosine_hemisphere(hammersley(index, 128), normal);
            assert!((direction.length() - 1.0).abs() < 1.0e-4);
            assert!(direction.dot(normal) >= -1.0e-5);
        }
    }
}
