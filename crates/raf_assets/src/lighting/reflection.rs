//! One local radiance capture per bake region. Its alpha stores the visible
//! sky fraction so the sky can change without recapturing the room.
use super::{
    bvh::Bvh, indirect, scene_soup::SceneSoup, BakeControl, BakeError, BakeRegion, ProbeGrid,
};
use glam::{Vec3, Vec4};

const SIDE: usize = 16;
pub(super) const TEXELS: usize = 6 * (16 * 16 + 8 * 8 + 4 * 4);
pub(super) const RAYS: u64 = (6 * SIDE * SIDE * 2) as u64;

fn direction(face: usize, u: f32, v: f32) -> Vec3 {
    match face {
        0 => Vec3::new(1., v, -u),
        1 => Vec3::new(-1., v, u),
        2 => Vec3::new(u, 1., -v),
        3 => Vec3::new(u, -1., v),
        4 => Vec3::new(u, v, 1.),
        _ => Vec3::new(-u, v, -1.),
    }
}

fn texel(side: usize, index: usize) -> Vec3 {
    let uv = |x: usize| (x as f32 + 0.5) * (2. / side as f32) - 1.;
    direction(
        index / (side * side),
        uv(index % side),
        uv((index / side) % side),
    )
}

// Integrate the GGX lobe with the solid angle of each cube texel. This
// includes neighbouring faces and avoids extra BVH rays for rough surfaces.
fn prefilter(input: &[(Vec3, f32, Vec4)], axis: Vec3, roughness: f32) -> Vec4 {
    let a2 = roughness.powi(4);
    let mut total = Vec4::ZERO;
    let mut mass = 0.;
    for &(dir, area, color) in input {
        let nl = dir.dot(axis);
        if nl <= 0. {
            continue;
        }
        let denominator = 1. + (a2 - 1.) * (0.5 + 0.5 * nl);
        let weight = nl * area / (denominator * denominator);
        total += weight * color;
        mass += weight;
    }
    total / mass.max(1e-6)
}

pub(super) fn capture(
    grid: &ProbeGrid,
    region: &BakeRegion,
    soup: &SceneSoup,
    bvh: &Bvh,
    control: &BakeControl,
) -> Result<Vec<[f32; 4]>, BakeError> {
    let center = (Vec3::from(region.min) + Vec3::from(region.max)) * 0.5;
    let [nx, ny, _] = grid.dims;
    let origin = grid
        .records
        .iter()
        .enumerate()
        .filter(|(_, r)| r.valid)
        .map(|(i, _)| {
            let i = i as u32;
            Vec3::from(grid.position(i % nx, (i / nx) % ny, i / nx / ny))
        })
        .min_by(|a, b| {
            a.distance_squared(center)
                .total_cmp(&b.distance_squared(center))
        });
    let Some(origin) = origin else {
        return Ok(Vec::new());
    };
    let mut output = Vec::with_capacity(1 + TEXELS);
    output.push(origin.extend(1.).to_array());
    let mut source = Vec::with_capacity(6 * SIDE * SIDE);
    for i in 0..6 * SIDE * SIDE {
        if i % 64 == 0 {
            control.check()?;
        }
        let d = texel(SIDE, i);
        let dir = d.normalize();
        let color = match bvh.closest(origin, dir, f32::MAX) {
            Some(hit) => indirect::hit_radiance(soup, bvh, origin, dir, i as u32, None, hit)
                .clamp(Vec3::ZERO, Vec3::splat(64.))
                .extend(0.),
            None => Vec4::W,
        };
        output.push(color.to_array());
        source.push((dir, d.length().recip().powi(3), color));
    }
    for (side, roughness) in [(8, 0.45), (4, 0.9)] {
        for i in 0..6 * side * side {
            if i % 32 == 0 {
                control.check()?;
            }
            let color = prefilter(&source, texel(side, i).normalize(), roughness);
            output.push(
                color
                    .clamp(Vec4::ZERO, Vec4::new(64., 64., 64., 1.))
                    .to_array(),
            );
        }
    }
    Ok(output)
}

#[test]
fn reflection_roughness_spreads_an_emitter_and_preserves_a_constant_sky() {
    let mut image: Vec<_> = (0..6 * SIDE * SIDE)
        .map(|i| {
            let d = texel(SIDE, i);
            (d.normalize(), d.length().recip().powi(3), Vec4::W)
        })
        .collect();
    assert_eq!(prefilter(&image, Vec3::Y, 0.9), Vec4::W);
    image[8 * SIDE + 8].2 = Vec4::X;
    let sharp = prefilter(&image, Vec3::X, 0.45);
    let rough = prefilter(&image, Vec3::X, 0.9);
    assert!(sharp.x > rough.x && rough.x > 0.);
    assert_eq!(prefilter(&image, -Vec3::X, 0.45), Vec4::W);
}
