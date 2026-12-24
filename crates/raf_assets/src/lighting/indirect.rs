//! One diffuse path vertex. Only runs in the bake worker. Radiance uses the
//! same artist-normalized Lambert convention as direct light in scene_soup.
use super::{
    bvh::Bvh,
    sampling::{cosine_hemisphere, hammersley, sh_basis},
    scene_soup::{evaluate_direct_light, SceneSoup},
};
use glam::Vec3;

fn incoming(soup: &SceneSoup, bvh: &Bvh, origin: Vec3, dir: Vec3, sample: u32, sky: Option<&mut Vec3>) -> Vec3 {
    let Some((distance, index)) = bvh.closest(origin, dir, f32::MAX) else {
        return Vec3::ZERO;
    };
    hit_radiance(soup, bvh, origin, dir, sample, sky, (distance, index))
}

pub(super) fn hit_radiance(
    soup: &SceneSoup, bvh: &Bvh, origin: Vec3, dir: Vec3, sample: u32,
    sky: Option<&mut Vec3>, (distance, index): (f32, usize),
) -> Vec3 {
    let face = &soup.triangles[index];
    let [a, b, c] = face.positions;
    let mut normal = (b - a).cross(c - a).normalize_or_zero();
    if normal.dot(dir) > 0.0 {
        normal = -normal;
    }
    let emission = Vec3::from_array(face.material.emissive);
    let point = origin + dir * distance + normal * 0.001;
    // Diffuse transfer from the sky. The term stores reflectance, not a
    // static sky color, so the same probe follows changes in time of day.
    if let Some(transfer) = sky {
        let u = super::sampling::radical_inverse_vdc(sample.wrapping_mul(1973).wrapping_add(17));
        let v = super::sampling::radical_inverse_vdc(sample.wrapping_mul(907).wrapping_add(31));
        let toward_sky = cosine_hemisphere([u,v],normal);
        if toward_sky.y > 0.0 && !bvh.occluded(point,toward_sky,f32::MAX) {
            *transfer += Vec3::from_array(face.material.albedo);
        }
    }
    // Weight the reservoir by incident irradiance. A single visibility query
    // bounds the ray count even in a room with hundreds of baked lights.
    let mut total = 0.0;
    let mut chosen = Vec3::ZERO;
    let mut delta = Vec3::ZERO;
    let mut state = sample.wrapping_mul(747796405).wrapping_add(2891336453);
    for light in &soup.lights {
        let offset = light.position - point;
        if offset.length_squared() >= light.range * light.range || normal.dot(offset) <= 0.0 {
            continue;
        }
        let direct = Vec3::from_array(evaluate_direct_light(
            std::slice::from_ref(light),
            point,
            normal,
        ));
        let weight = direct.max_element();
        if weight <= 0.0 {
            continue;
        }
        total += weight;
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        if (state as f64) * (total as f64) < (weight as f64) * 4294967296.0 {
            chosen = direct / weight;
            delta = offset;
        }
    }
    if total <= 0.0 || bvh.occluded(point, delta.normalize_or_zero(), delta.length() - 0.001) {
        return emission;
    }
    emission + chosen * total * Vec3::from_array(face.material.albedo)
}

pub(super) fn diffuse(soup: &SceneSoup, bvh: &Bvh, point: Vec3, normal: Vec3, count: u32) -> Vec3 {
    let mut sum = Vec3::ZERO;
    for i in 0..count {
        let dir = cosine_hemisphere(hammersley(i, count), normal);
        sum += incoming(soup, bvh, point + normal * 0.001, dir, i, None);
    }
    sum / count.max(1) as f32
}

pub(super) fn probe(soup: &SceneSoup, bvh: &Bvh, point: Vec3, count: u32, sh: &mut [[f32; 4]; 3]) -> [u8; 3] {
    let mut transfer = Vec3::ZERO;
    // Uniform full sphere, including the floor. SH irradiance convolution is
    // applied at lookup. The Lambert 1/pi cancels pi in the sampling PDF.
    for i in 0..count {
        let [u, v] = hammersley(i, count);
        let y = 1.0 - 2.0 * (u + 0.5 / count as f32);
        let r = (1.0 - y * y).max(0.0).sqrt();
        let (s, c) = (v * std::f32::consts::TAU).sin_cos();
        let dir = Vec3::new(c * r, y, s * r);
        let radiance = incoming(soup, bvh, point, dir, i, Some(&mut transfer)) * (4.0 / count as f32);
        let basis = sh_basis(dir);
        for (channel, coefficients) in sh.iter_mut().enumerate() {
            for (coefficient, weight) in coefficients.iter_mut().zip(basis) {
                *coefficient += weight * radiance[channel];
            }
        }
    }
    (transfer / count.max(1) as f32).to_array().map(|v| (v * 255.).round() as u8)
}

#[test]
fn graphics_bounce_sees_colored_emission_only_on_the_visible_side() {
    let mut soup = crate::lighting::scene_soup::tests::single_triangle_soup();
    soup.triangles[0].material.emissive = [0.75, 0., 0.];
    let bvh = Bvh::build(&soup, &super::BakeControl::new()).unwrap();
    let origin = Vec3::new(0.25, 0.25, 1.);
    assert_eq!(
        diffuse(&soup, &bvh, origin, Vec3::NEG_Z, 1),
        Vec3::new(0.75, 0., 0.)
    );
    assert_eq!(diffuse(&soup, &bvh, origin, Vec3::Z, 1), Vec3::ZERO);
    assert_eq!(diffuse(&soup, &bvh, origin, Vec3::NEG_Z, 0), Vec3::ZERO);
}
