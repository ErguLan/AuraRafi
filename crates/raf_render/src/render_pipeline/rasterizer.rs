//! Scanline triangle rasterizer with edge-walking.
//!
//! Rasterizes triangles defined in screen-space coordinates into the
//! framebuffer using the classic scanline algorithm with edge walking.
//!
//! Why scanline instead of the old barycentric brute-force:
//! - The old approach iterated every pixel in the bounding box and tested
//!   3 edge functions per pixel. For a triangle covering 10% of its bbox,
//!   90% of those tests were wasted.
//! - Scanline edge-walking only visits pixels actually inside the triangle.
//!   The slopes are computed once per edge, then incremented per scanline.
//!   This is 5-20x fewer operations for typical triangles.
//!
//! Algorithm:
//! 1. Sort triangle vertices by Y (top, mid, bottom)
//! 2. Split into upper and lower halves at the middle vertex
//! 3. For each scanline Y, compute left/right X boundaries by edge walking
//! 4. Fill pixels between left and right, interpolating Z for depth test

use super::framebuffer::Framebuffer;
use crate::texture::{linear_to_srgb, srgb_to_linear, CpuTexture};

#[cfg(test)]
mod optimized_coverage_tests {
    use super::*;
    use crate::optimized_lighting::SurfaceLighting;
    #[test]
    fn optimized_center_coverage_fills_thin_triangles_and_shared_edges_without_holes() {
        let vertex = |x, y| TexturedScreenVertex {
            x,
            y,
            z: 0.5,
            shade: 1.0,
            uv_over_w: [0.0; 2],
            inv_w: 1.0,
        };
        let light = SurfaceLighting {
            ambient: glam::Vec3::ONE,
            sun: glam::Vec3::ZERO,
            steps: 0.0,
            softness: 0.0,
            exposure: 1.0,
            grade: Default::default(),
        };
        let mut fb = Framebuffer::new(8, 8);
        fb.clear(0, 0, 0, 255);
        for triangle in [
            [vertex(0.1, 0.1), vertex(0.1, 7.9), vertex(7.9, 0.1)],
            [vertex(7.9, 0.1), vertex(0.1, 7.9), vertex(7.9, 7.9)],
        ] {
            rasterize_triangle_lighting_shadowed(
                &mut fb,
                triangle,
                None,
                [200, 200, 200, 255],
                Some(light),
                None,
            );
        }
        assert!(
            fb.pixels().chunks_exact(4).all(|p| p[0] > 190),
            "shared edge coverage must not leave clear pixels"
        );
        fb.clear(0, 0, 0, 255);
        rasterize_triangle_lighting_shadowed(
            &mut fb,
            [vertex(0.0, 0.4), vertex(7.9, 0.6), vertex(7.9, 0.4)],
            None,
            [200, 200, 200, 255],
            Some(light),
            None,
        );
        assert!(
            fb.pixels().chunks_exact(4).any(|p| p[0] > 190),
            "subpixel height can still cover pixel centers"
        );
    }
}

/// A screen-space vertex ready for rasterization.
#[derive(Debug, Clone, Copy)]
pub struct ScreenVertex {
    /// Screen X (pixels, 0 = left).
    pub x: f32,
    /// Screen Y (pixels, 0 = top).
    pub y: f32,
    /// Normalized depth (0.0 = near, 1.0 = far). Used for Z-buffer.
    pub z: f32,
    /// Per-vertex lighting factor for Gouraud shading.
    pub shade: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct TexturedScreenVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub shade: f32,
    pub uv_over_w: [f32; 2],
    pub inv_w: f32,
}

impl TexturedScreenVertex {
    fn lerp(self, other: Self, amount: f32) -> Self {
        Self {
            x: self.x + (other.x - self.x) * amount,
            y: self.y + (other.y - self.y) * amount,
            z: self.z + (other.z - self.z) * amount,
            shade: self.shade + (other.shade - self.shade) * amount,
            uv_over_w: [
                self.uv_over_w[0] + (other.uv_over_w[0] - self.uv_over_w[0]) * amount,
                self.uv_over_w[1] + (other.uv_over_w[1] - self.uv_over_w[1]) * amount,
            ],
            inv_w: self.inv_w + (other.inv_w - self.inv_w) * amount,
        }
    }
}

/// Textured counterpart to `rasterize_triangle`. Scanline edge walking keeps
/// work proportional to covered pixels; UVs are perspective-correct and
/// bilinearly filtered in linear light to match the GPU sRGB path.
pub fn rasterize_triangle_textured(
    fb: &mut Framebuffer,
    vertices: [TexturedScreenVertex; 3],
    texture: &CpuTexture,
    tint: [u8; 4],
) {
    rasterize_triangle_lighting(fb, vertices, Some(texture), tint, None);
}

/// Shared scanline path for colored directional/ambient light, with optional base texture.
pub fn rasterize_triangle_lighting(
    fb: &mut Framebuffer,
    vertices: [TexturedScreenVertex; 3],
    texture: Option<&CpuTexture>,
    tint: [u8; 4],
    lighting: Option<(glam::Vec3, glam::Vec3)>,
) {
    rasterize_triangle_lighting_shadowed(
        fb,
        vertices,
        texture,
        tint,
        lighting.map(|(a, s)| crate::optimized_lighting::SurfaceLighting::current(a, s, 0.0)),
        None,
    )
}

pub fn rasterize_triangle_lighting_shadowed(
    fb: &mut Framebuffer,
    vertices: [TexturedScreenVertex; 3],
    texture: Option<&CpuTexture>,
    tint: [u8; 4],
    lighting: Option<crate::optimized_lighting::SurfaceLighting>,
    shadows: Option<(&crate::shadow_frame::ShadowFrame, glam::Mat4)>,
) {
    let [v0, v1, v2] = vertices;
    let improved = lighting.is_some_and(|l| l.exposure > 0.0);
    let center_offset = if improved { 0.5 } else { 0.0 };
    let minimum_span = if improved { f32::EPSILON } else { 0.5 };
    let area = (v1.x - v0.x) * (v2.y - v0.y) - (v2.x - v0.x) * (v1.y - v0.y);
    if area >= 0.0 {
        return;
    }

    let mut sorted = vertices;
    if sorted[0].y > sorted[1].y {
        sorted.swap(0, 1);
    }
    if sorted[1].y > sorted[2].y {
        sorted.swap(1, 2);
    }
    if sorted[0].y > sorted[1].y {
        sorted.swap(0, 1);
    }
    let [top, mid, bot] = sorted;
    let total_height = bot.y - top.y;
    if total_height < minimum_span {
        return;
    }
    let fb_h = fb.height() as f32;
    let tint_linear = [
        srgb_to_linear(tint[0]),
        srgb_to_linear(tint[1]),
        srgb_to_linear(tint[2]),
    ];
    let alpha_tint = tint[3] as f32 / 255.0;
    let y_start = (top.y - center_offset).ceil().max(0.0) as u32;
    let y_end = (bot.y - center_offset).ceil().min(fb_h) as u32;
    let inv_total_height = 1.0 / total_height;

    for y in y_start..y_end {
        let sample_y = y as f32 + 0.5;
        let long = top.lerp(bot, (sample_y - top.y) * inv_total_height);
        let short = if sample_y < mid.y {
            let segment_height = mid.y - top.y;
            if segment_height < minimum_span {
                continue;
            }
            top.lerp(mid, (sample_y - top.y) / segment_height)
        } else {
            let segment_height = bot.y - mid.y;
            if segment_height < minimum_span {
                continue;
            }
            mid.lerp(bot, (sample_y - mid.y) / segment_height)
        };
        let (left, right) = if long.x < short.x {
            (long, short)
        } else {
            (short, long)
        };
        let span = right.x - left.x;
        if span < minimum_span {
            continue;
        }
        let x_start = (left.x - center_offset).ceil().max(0.0) as u32;
        let x_end = (right.x - center_offset).ceil().min(fb.width() as f32) as u32;
        for x in x_start..x_end {
            let t = ((x as f32 + 0.5) - left.x) / span;
            let inv_w = left.inv_w + (right.inv_w - left.inv_w) * t;
            if inv_w.abs() <= f32::EPSILON {
                continue;
            }
            let u = (left.uv_over_w[0] + (right.uv_over_w[0] - left.uv_over_w[0]) * t) / inv_w;
            let v = (left.uv_over_w[1] + (right.uv_over_w[1] - left.uv_over_w[1]) * t) / inv_w;
            let z = left.z + (right.z - left.z) * t;
            let shade = (left.shade + (right.shade - left.shade) * t).clamp(0.0, 1.0);
            let sampled = texture
                .map(|texture| texture.sample_uv_linear(u, v))
                .unwrap_or([1.0; 4]);
            let light = lighting
                .map(|lighting| {
                    let crate::optimized_lighting::SurfaceLighting {
                        ambient,
                        sun,
                        steps,
                        softness,
                        ..
                    } = lighting;
                    let visibility = shadows
                        .map(|(shadow, inverse)| {
                            // CPU and GPU depth both use the zero-to-one NDC convention.
                            let world = inverse.project_point3(glam::Vec3::new(
                                (x as f32 + 0.5) / fb.width() as f32 * 2.0 - 1.0,
                                1.0 - (y as f32 + 0.5) / fb.height() as f32 * 2.0,
                                z,
                            ));
                            shadow.visibility(world, shade)
                        })
                        .unwrap_or(1.0);
                    let direct = if lighting.exposure > 0.0 {
                        crate::optimized_lighting::direct(shade, steps, softness)
                    } else if steps >= 2.0 {
                        (shade * steps + 0.5).floor() / steps
                    } else {
                        shade
                    };
                    (ambient + sun * (direct * visibility)).to_array()
                })
                .unwrap_or([shade; 3]);
            let alpha = (sampled[3] * alpha_tint * 255.0).round().clamp(0.0, 255.0) as u8;
            let mut rgb = glam::Vec3::from_array(std::array::from_fn(|i| {
                sampled[i] * tint_linear[i] * light[i]
            }));
            if let Some(l) = lighting.filter(|l| l.exposure > 0.0) {
                rgb = l.grade.apply(rgb, l.exposure);
            }
            let [red, green, blue] = rgb.to_array().map(linear_to_srgb);
            fb.blend_pixel(x, y, z, red, green, blue, alpha);
        }
    }
}

/// CPU-side material description consumed by the recovery rasterizer.
///
/// Texture slots use the same order as the AGB contract and the GPU shader:
/// base color, normal, metallic-roughness, emissive, occlusion.
#[derive(Clone, Copy)]
pub struct MaterialSample<'a> {
    pub textures: [Option<&'a CpuTexture>; 5],
    pub metallic: f32,
    pub reflectance: f32,
    pub roughness: f32,
    pub normal_scale: f32,
    pub emissive: [f32; 3],
    pub occlusion_strength: f32,
    pub alpha_mode: raf_core::scene::MaterialAlphaMode,
    pub alpha_cutoff: f32,
    pub tiling: [f32; 2],
    pub two_sided: bool,
    /// Bounded terrain layer albedo, when the material selects that path.
    pub terrain: Option<TerrainLayerSample<'a>>,
}

/// Four base-color layer textures plus per-layer world-space tiling.
///
/// The CPU recovery path blends their linear samples with the interpolated
/// vertex weights. This is the same weighted base color the scene shader
/// produces, so the software fallback documents no color-system difference.
#[derive(Clone, Copy)]
pub struct TerrainLayerSample<'a> {
    pub textures: [Option<&'a CpuTexture>; 4],
    pub tiling: [f32; 4],
}

/// Perspective-correct carrier for one material-shaded screen vertex.
#[derive(Clone, Copy)]
pub struct MaterialScreenVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub uv_over_w: [f32; 2],
    pub uv1_over_w: [f32; 2],
    pub inv_w: f32,
    pub world_over_w: [f32; 3],
    pub normal_over_w: [f32; 3],
    /// Per-vertex terrain layer weights, perspective correct.
    pub layers_over_w: [f32; 4],
    /// Per-vertex linear color, used by flat road ribbons inside a terrain
    /// chunk. White for ordinary material meshes.
    pub color_over_w: [f32; 4],
}

impl MaterialScreenVertex {
    fn lerp(self, other: Self, amount: f32) -> Self {
        Self {
            x: self.x + (other.x - self.x) * amount,
            y: self.y + (other.y - self.y) * amount,
            z: self.z + (other.z - self.z) * amount,
            uv_over_w: [
                self.uv_over_w[0] + (other.uv_over_w[0] - self.uv_over_w[0]) * amount,
                self.uv_over_w[1] + (other.uv_over_w[1] - self.uv_over_w[1]) * amount,
            ],
            uv1_over_w: [
                self.uv1_over_w[0] + (other.uv1_over_w[0] - self.uv1_over_w[0]) * amount,
                self.uv1_over_w[1] + (other.uv1_over_w[1] - self.uv1_over_w[1]) * amount,
            ],
            inv_w: self.inv_w + (other.inv_w - self.inv_w) * amount,
            world_over_w: std::array::from_fn(|axis| {
                self.world_over_w[axis]
                    + (other.world_over_w[axis] - self.world_over_w[axis]) * amount
            }),
            normal_over_w: std::array::from_fn(|axis| {
                self.normal_over_w[axis]
                    + (other.normal_over_w[axis] - self.normal_over_w[axis]) * amount
            }),
            layers_over_w: std::array::from_fn(|channel| {
                self.layers_over_w[channel]
                    + (other.layers_over_w[channel] - self.layers_over_w[channel]) * amount
            }),
            color_over_w: std::array::from_fn(|channel| {
                self.color_over_w[channel]
                    + (other.color_over_w[channel] - self.color_over_w[channel]) * amount
            }),
        }
    }

    fn world(self) -> glam::Vec3 {
        glam::Vec3::from_array(self.world_over_w) / self.inv_w.max(f32::EPSILON)
    }

    fn uv(self) -> [f32; 2] {
        [
            self.uv_over_w[0] / self.inv_w.max(f32::EPSILON),
            self.uv_over_w[1] / self.inv_w.max(f32::EPSILON),
        ]
    }

}

/// Material-shaded CPU triangle path.
///
/// Normal mapping derives a tangent frame from triangle position/UV
/// derivatives because the basic vertex layout carries no tangents. This is the
/// same cotangent-frame fallback the scene shader uses on the GPU.
#[allow(clippy::too_many_arguments)]
pub fn rasterize_triangle_material_shadowed(
    fb: &mut Framebuffer,
    vertices: [MaterialScreenVertex; 3],
    albedo: [f32; 3],
    albedo_alpha: f32,
    material: &MaterialSample<'_>,
    light_dir: glam::Vec3,
    camera_eye: glam::Vec3,
    lit: bool,
    lighting: crate::optimized_lighting::SurfaceLighting,
    shadows: Option<&crate::shadow_frame::ShadowFrame>,
    entity_lights: &crate::entity_lights_frame::EntityLightFrame,
    baked_probe: Option<&crate::baked_lighting::RuntimeProbeGrid>,
) {
    let mut vertices = vertices;
    let area = (vertices[1].x - vertices[0].x) * (vertices[2].y - vertices[0].y)
        - (vertices[2].x - vertices[0].x) * (vertices[1].y - vertices[0].y);
    if area >= 0.0 {
        if !material.two_sided {
            return;
        }
        vertices.swap(1, 2);
    }
    let [v0, v1, v2] = vertices;
    let world0 = v0.world();
    let world1 = v1.world();
    let world2 = v2.world();
    let uv0 = v0.uv();
    let uv1 = v1.uv();
    let uv2 = v2.uv();
    let mut normal0 =
        glam::Vec3::from_array(v0.normal_over_w) / v0.inv_w.max(f32::EPSILON);
    let mut normal1 =
        glam::Vec3::from_array(v1.normal_over_w) / v1.inv_w.max(f32::EPSILON);
    let mut normal2 =
        glam::Vec3::from_array(v2.normal_over_w) / v2.inv_w.max(f32::EPSILON);
    let geometric = (world1 - world0).cross(world2 - world0).normalize_or_zero();
    if material.two_sided {
        let to_eye = (camera_eye - (world0 + world1 + world2) / 3.0).normalize_or_zero();
        if geometric.dot(to_eye) < 0.0 {
            normal0 = -normal0;
            normal1 = -normal1;
            normal2 = -normal2;
            vertices[0].normal_over_w = normal0.to_array().map(|value| value * v0.inv_w);
            vertices[1].normal_over_w = normal1.to_array().map(|value| value * v1.inv_w);
            vertices[2].normal_over_w = normal2.to_array().map(|value| value * v2.inv_w);
        }
    }
    let base_normal = (normal0 + normal1 + normal2).normalize_or_zero();
    let base_normal = if base_normal.length_squared() > 0.5 {
        base_normal
    } else {
        geometric
    };
    // Cotangent frame from the triangle's world/UV edges.
    let edge1 = world1 - world0;
    let edge2 = world2 - world0;
    let duv1 = [uv1[0] - uv0[0], uv1[1] - uv0[1]];
    let duv2 = [uv2[0] - uv0[0], uv2[1] - uv0[1]];
    let determinant = duv1[0] * duv2[1] - duv2[0] * duv1[1];
    let (tangent, bitangent) = if determinant.abs() > 1e-8 {
        let raw_tangent = (edge1 * duv2[1] - edge2 * duv1[1]) / determinant;
        let tangent = raw_tangent - base_normal * base_normal.dot(raw_tangent);
        if tangent.length_squared() > 1e-6 {
            let tangent = tangent.normalize();
            let bitangent = base_normal.cross(tangent).normalize_or_zero();
            (tangent, bitangent)
        } else {
            fallback_tangent(base_normal)
        }
    } else {
        fallback_tangent(base_normal)
    };

    let mut sorted = vertices;
    if sorted[0].y > sorted[1].y {
        sorted.swap(0, 1);
    }
    if sorted[1].y > sorted[2].y {
        sorted.swap(1, 2);
    }
    if sorted[0].y > sorted[1].y {
        sorted.swap(0, 1);
    }
    let [top, mid, bot] = sorted;
    let total_height = bot.y - top.y;
    if total_height < f32::EPSILON {
        return;
    }
    let fb_w = fb.width() as f32;
    let fb_h = fb.height() as f32;
    let alpha_tint = albedo_alpha.clamp(0.0, 1.0);
    let base_alpha_mode = material.alpha_mode;
    let blend = base_alpha_mode == raf_core::scene::MaterialAlphaMode::Blend;
    let mask = base_alpha_mode == raf_core::scene::MaterialAlphaMode::Mask;
    let texture_scale = [
        material.tiling[0].max(0.001),
        material.tiling[1].max(0.001),
    ];
    let y_start = (top.y - 0.5).ceil().max(0.0) as u32;
    let y_end = (bot.y - 0.5).ceil().min(fb_h) as u32;
    let inv_total_height = 1.0 / total_height;

    for y in y_start..y_end {
        let sample_y = y as f32 + 0.5;
        let long = top.lerp(bot, (sample_y - top.y) * inv_total_height);
        let short = if sample_y < mid.y {
            let segment_height = mid.y - top.y;
            if segment_height < f32::EPSILON {
                continue;
            }
            top.lerp(mid, (sample_y - top.y) / segment_height)
        } else {
            let segment_height = bot.y - mid.y;
            if segment_height < f32::EPSILON {
                continue;
            }
            mid.lerp(bot, (sample_y - mid.y) / segment_height)
        };
        let (left, right) = if long.x < short.x {
            (long, short)
        } else {
            (short, long)
        };
        let span = right.x - left.x;
        if span < f32::EPSILON {
            continue;
        }
        let x_start = (left.x - 0.5).ceil().max(0.0) as u32;
        let x_end = (right.x - 0.5).ceil().min(fb_w) as u32;
        for x in x_start..x_end {
            let t = ((x as f32 + 0.5) - left.x) / span;
            let inv_w = left.inv_w + (right.inv_w - left.inv_w) * t;
            if inv_w.abs() <= f32::EPSILON {
                continue;
            }
            let uv = [
                (left.uv_over_w[0] + (right.uv_over_w[0] - left.uv_over_w[0]) * t) / inv_w,
                (left.uv_over_w[1] + (right.uv_over_w[1] - left.uv_over_w[1]) * t) / inv_w,
            ];
            let uv = [uv[0] * texture_scale[0], uv[1] * texture_scale[1]];
            let uv1 = [
                (left.uv1_over_w[0] + (right.uv1_over_w[0] - left.uv1_over_w[0]) * t) / inv_w,
                (left.uv1_over_w[1] + (right.uv1_over_w[1] - left.uv1_over_w[1]) * t) / inv_w,
            ];
            let uv1 = [uv1[0] * texture_scale[0], uv1[1] * texture_scale[1]];
            let z = left.z + (right.z - left.z) * t;
            let world = glam::Vec3::from_array(std::array::from_fn(|axis| {
                (left.world_over_w[axis]
                    + (right.world_over_w[axis] - left.world_over_w[axis]) * t)
                    / inv_w
            }));
            let interpolated_normal = glam::Vec3::from_array(std::array::from_fn(|axis| {
                (left.normal_over_w[axis]
                    + (right.normal_over_w[axis] - left.normal_over_w[axis]) * t)
                    / inv_w
            }))
            .normalize_or_zero();
            let interpolated_normal = if interpolated_normal.length_squared() > 0.5 {
                interpolated_normal
            } else {
                geometric
            };
            let base = material.textures[0]
                .map(|texture| texture.sample_uv_linear(uv[0], uv[1]))
                .unwrap_or([1.0; 4]);
            let sampled_alpha = base[3] * alpha_tint;
            if mask && sampled_alpha < material.alpha_cutoff {
                continue;
            }
            let alpha = if blend {
                (sampled_alpha * 255.0).round().clamp(0.0, 255.0) as u8
            } else {
                255
            };
            if alpha == 0 {
                continue;
            }
            // Terrain layer path: blend up to four weighted base-color
            // textures. A zero weight sum is the road/flat-surface marker and
            // keeps the interpolated vertex color instead.
            let terrain_rgb = material.terrain.map(|terrain| {
                let layers = [0usize, 1, 2, 3].map(|channel| {
                    (left.layers_over_w[channel]
                        + (right.layers_over_w[channel] - left.layers_over_w[channel]) * t)
                        / inv_w
                });
                let total: f32 = layers.iter().copied().filter(|w| *w > 0.0).sum();
                let vertex_color = glam::Vec3::new(
                    (left.color_over_w[0] + (right.color_over_w[0] - left.color_over_w[0]) * t)
                        / inv_w,
                    (left.color_over_w[1] + (right.color_over_w[1] - left.color_over_w[1]) * t)
                        / inv_w,
                    (left.color_over_w[2] + (right.color_over_w[2] - left.color_over_w[2]) * t)
                        / inv_w,
                );
                if total <= 1e-4 {
                    return vertex_color;
                }
                let mut blended = glam::Vec3::ZERO;
                for (channel, weight) in layers.iter().enumerate() {
                    if *weight <= 0.0 {
                        continue;
                    }
                    let Some(texture) = terrain.textures[channel] else {
                        continue;
                    };
                    let tiling = terrain.tiling[channel].max(0.001);
                    let sample = texture.sample_uv_linear(uv[0] / tiling, uv[1] / tiling);
                    blended += glam::Vec3::new(sample[0], sample[1], sample[2])
                        * (*weight / total);
                }
                blended
            });
            let base_rgb = match terrain_rgb {
                Some(rgb) => rgb * glam::Vec3::from_array(albedo),
                None => {
                    glam::Vec3::new(base[0], base[1], base[2])
                        * glam::Vec3::from_array(albedo)
                }
            };
            let normal = material.textures[1]
                .map(|texture| {
                    let sample = texture.sample_uv_linear_raw(uv[0], uv[1]);
                    let magnitude = material.normal_scale.abs();
                    let green_sign = if material.normal_scale < 0.0 { -1.0 } else { 1.0 };
                    let x = (sample[0] * 2.0 - 1.0) * magnitude;
                    let y = (sample[1] * 2.0 - 1.0) * magnitude * green_sign;
                    let z = (sample[2] * 2.0 - 1.0).max(0.0);
                    let tangent_normal = glam::Vec3::new(x, y, z).normalize_or_zero();
                    (tangent * tangent_normal.x
                        + bitangent * tangent_normal.y
                        + interpolated_normal * tangent_normal.z)
                        .normalize_or_zero()
                })
                .unwrap_or(interpolated_normal);
            let (metallic, roughness) = material.textures[2]
                .map(|texture| {
                    let sample = texture.sample_uv_linear_raw(uv[0], uv[1]);
                    (
                        material.metallic * sample[2],
                        material.roughness * sample[1],
                    )
                })
                .unwrap_or((material.metallic, material.roughness));
            let occlusion = material.textures[4]
                .map(|texture| {
                    let sample = texture.sample_uv_linear_raw(uv1[0], uv1[1]);
                    1.0 - (1.0 - sample[0]) * material.occlusion_strength
                })
                .unwrap_or(1.0);
            let emissive_sample = material.textures[3]
                .map(|texture| {
                    let sample = texture.sample_uv_linear(uv[0], uv[1]);
                    glam::Vec3::new(sample[0], sample[1], sample[2])
                })
                .unwrap_or(glam::Vec3::ONE);
            let emissive =
                glam::Vec3::from_array(material.emissive) * emissive_sample;
            let ndl = normal.dot(light_dir);
            let ndl = if material.two_sided { ndl.abs() } else { ndl.max(0.0) };
            let mut color = base_rgb + emissive;
            if lit {
                let half_lambert = ndl * 0.5 + 0.5;
                let direct = crate::optimized_lighting::direct(
                    half_lambert,
                    lighting.steps,
                    lighting.softness,
                );
                let visibility = shadows
                    .map(|shadow| shadow.visibility(world, ndl))
                    .unwrap_or(1.0);
                let sun = lighting.sun * (direct * visibility);
                // CPU parity with the GPU probe path: static baked local-light
                // radiance plus the authored ambient, scaled by AO. The CPU
                // stream has no node identity, so a lightmap chart is not
                // reachable here; the probe is the documented approximation.
                let baked = baked_probe
                    .and_then(|probe| {
                        probe.sample_irradiance(world.to_array(), normal.to_array())
                    })
                    .map(glam::Vec3::from_array)
                    .unwrap_or(glam::Vec3::ZERO);
                let ambient = (lighting.ambient + baked) * occlusion;
                let local = entity_lights.shade(normal, world);
                let view = (camera_eye - world).normalize_or_zero();
                if lighting.exposure > 0.0 {
                    let (kd, ks) = crate::optimized_lighting::ggx(normal, view, light_dir, base_rgb, metallic, roughness, material.reflectance);
                    let solar = crate::optimized_lighting::direct(ndl, lighting.steps, lighting.softness);
                    let f0 = glam::Vec3::splat(material.reflectance).lerp(base_rgb, metallic);
                    color = kd * (ambient + lighting.sun * (solar * visibility) + glam::Vec3::splat(local))
                        + ks * lighting.sun * visibility + f0 * ambient * (1.0 - 0.65 * roughness) + emissive;
                } else {
                    let diffuse =
                        base_rgb * (ambient + sun + glam::Vec3::splat(local)) * (1.0 - metallic);
                    let half_vector = (light_dir + view).normalize_or_zero();
                    let shininess = 4.0 + (1.0 - roughness.clamp(0.0, 1.0)).powi(2) * 124.0;
                    let specular_strength = (0.04 + 0.96 * metallic.clamp(0.0, 1.0))
                        * (0.25 + 0.75 * (1.0 - roughness.clamp(0.0, 1.0)));
                    let specular_tint = glam::Vec3::from_array(albedo)
                        .lerp(glam::Vec3::ONE, metallic.clamp(0.0, 1.0));
                    let specular = specular_tint
                        * lighting.sun
                        * (normal
                            .dot(half_vector)
                            .max(0.0)
                            .powf(shininess)
                            * (specular_strength * visibility));
                    color = diffuse + specular + emissive;
                }
            }
            if lighting.exposure > 0.0 {
                color = lighting.grade.apply(color, lighting.exposure);
            }
            let [red, green, blue] = color.to_array().map(linear_to_srgb);
            if blend {
                fb.blend_pixel(x, y, z, red, green, blue, alpha);
            } else {
                fb.write_pixel(x, y, z, red, green, blue, alpha);
            }
        }
    }
}

fn fallback_tangent(normal: glam::Vec3) -> (glam::Vec3, glam::Vec3) {
    let normal = if normal.length_squared() > 0.5 {
        normal.normalize()
    } else {
        glam::Vec3::Y
    };
    let reference = if normal.y.abs() < 0.9 {
        glam::Vec3::Y
    } else {
        glam::Vec3::X
    };
    let tangent = reference.cross(normal).normalize_or_zero();
    let bitangent = normal.cross(tangent).normalize_or_zero();
    (tangent, bitangent)
}

/// Rasterize a single triangle into the framebuffer.
///
/// Vertices must be in screen space (pixels, top-left origin).
/// The triangle is filled with a flat color and Z values are interpolated
/// linearly for depth testing.
///
/// Backface culling: if the signed area is <= 0 (clockwise in screen space),
/// the triangle is skipped. Front faces are CCW in screen space.
pub fn rasterize_triangle(
    fb: &mut Framebuffer,
    v0: ScreenVertex,
    v1: ScreenVertex,
    v2: ScreenVertex,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    // Backface cull: compute signed area (2x cross product in screen space).
    // In screen space Y points DOWN, so the sign is inverted compared to
    // math convention. Negative area = CCW visually = front face.
    let area = (v1.x - v0.x) * (v2.y - v0.y) - (v2.x - v0.x) * (v1.y - v0.y);
    if area >= 0.0 {
        return; // Backface or degenerate
    }

    // Sort vertices by Y (top to bottom: smallest Y first).
    let mut sorted = [v0, v1, v2];
    if sorted[0].y > sorted[1].y {
        sorted.swap(0, 1);
    }
    if sorted[1].y > sorted[2].y {
        sorted.swap(1, 2);
    }
    if sorted[0].y > sorted[1].y {
        sorted.swap(0, 1);
    }

    let [top, mid, bot] = sorted;

    let fb_w = fb.width() as f32;
    let fb_h = fb.height() as f32;

    // Upper half: top -> mid
    let height_upper = mid.y - top.y;
    if height_upper > 0.5 {
        fill_scanlines(
            fb,
            &top,
            &mid,
            &bot,
            height_upper,
            true,
            fb_w,
            fb_h,
            r,
            g,
            b,
            a,
        );
    }

    // Lower half: mid -> bot
    let height_lower = bot.y - mid.y;
    if height_lower > 0.5 {
        fill_scanlines(
            fb,
            &top,
            &mid,
            &bot,
            height_lower,
            false,
            fb_w,
            fb_h,
            r,
            g,
            b,
            a,
        );
    }
}

/// Fill scanlines for one half of the triangle (upper or lower).
fn fill_scanlines(
    fb: &mut Framebuffer,
    top: &ScreenVertex,
    mid: &ScreenVertex,
    bot: &ScreenVertex,
    _half_height: f32,
    is_upper: bool,
    fb_w: f32,
    fb_h: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    let total_height = bot.y - top.y;
    if total_height < 0.5 {
        return;
    }
    let inv_total = 1.0 / total_height;

    let (y_start, y_end) = if is_upper {
        (top.y.ceil().max(0.0) as u32, mid.y.ceil().min(fb_h) as u32)
    } else {
        (mid.y.ceil().max(0.0) as u32, bot.y.ceil().min(fb_h) as u32)
    };

    for y in y_start..y_end {
        let yf = y as f32 + 0.5;

        // Long edge: top -> bot (spans the full triangle height)
        let t_long = (yf - top.y) * inv_total;
        let x_long = top.x + (bot.x - top.x) * t_long;
        let z_long = top.z + (bot.z - top.z) * t_long;
        let shade_long = top.shade + (bot.shade - top.shade) * t_long;

        // Short edge: depends on upper/lower half
        let (x_short, z_short, shade_short) = if is_upper {
            let seg_h = mid.y - top.y;
            if seg_h < 0.5 {
                continue;
            }
            let t_short = (yf - top.y) / seg_h;
            (
                top.x + (mid.x - top.x) * t_short,
                top.z + (mid.z - top.z) * t_short,
                top.shade + (mid.shade - top.shade) * t_short,
            )
        } else {
            let seg_h = bot.y - mid.y;
            if seg_h < 0.5 {
                continue;
            }
            let t_short = (yf - mid.y) / seg_h;
            (
                mid.x + (bot.x - mid.x) * t_short,
                mid.z + (bot.z - mid.z) * t_short,
                mid.shade + (bot.shade - mid.shade) * t_short,
            )
        };

        // Determine left and right X
        let (xl, xr, zl, zr, shade_l, shade_r) = if x_long < x_short {
            (x_long, x_short, z_long, z_short, shade_long, shade_short)
        } else {
            (x_short, x_long, z_short, z_long, shade_short, shade_long)
        };

        let x_start = xl.ceil().max(0.0) as u32;
        let x_end = xr.ceil().min(fb_w) as u32;

        if x_start >= x_end {
            continue;
        }

        let span = xr - xl;
        if span < 0.5 {
            // Single pixel span
            let z = (zl + zr) * 0.5;
            let shade = ((shade_l + shade_r) * 0.5).clamp(0.0, 1.0);
            let packed = pack_rgba_inline(
                (r as f32 * shade).min(255.0) as u8,
                (g as f32 * shade).min(255.0) as u8,
                (b as f32 * shade).min(255.0) as u8,
                a,
            );
            let idx = (y * fb.width() + x_start) as usize;
            fb.write_pixel_unchecked(idx, z, packed);
            continue;
        }

        let inv_span = 1.0 / span;
        let rf = r as f32;
        let gf = g as f32;
        let bf = b as f32;
        let rl = rf * shade_l;
        let gl = gf * shade_l;
        let bl = bf * shade_l;
        let dr = rf * (shade_r - shade_l);
        let dg = gf * (shade_r - shade_l);
        let db = bf * (shade_r - shade_l);
        let row_base = (y * fb.width()) as usize;

        for x in x_start..x_end {
            let t = ((x as f32 + 0.5) - xl) * inv_span;
            let z = zl + (zr - zl) * t;
            let packed = pack_rgba_inline(
                (rl + dr * t).min(255.0) as u8,
                (gl + dg * t).min(255.0) as u8,
                (bl + db * t).min(255.0) as u8,
                a,
            );
            fb.write_pixel_unchecked(row_base + x as usize, z, packed);
        }
    }
}

/// Rasterize a triangle with alpha blending (for transparent objects).
///
/// Same algorithm as rasterize_triangle but uses blend_pixel for compositing.
/// Kept as a separate function to avoid branching overhead in the opaque path.
pub fn rasterize_triangle_blended(
    fb: &mut Framebuffer,
    v0: ScreenVertex,
    v1: ScreenVertex,
    v2: ScreenVertex,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    // Backface cull (same Y-down convention)
    let area = (v1.x - v0.x) * (v2.y - v0.y) - (v2.x - v0.x) * (v1.y - v0.y);
    if area >= 0.0 {
        return;
    }

    let mut sorted = [v0, v1, v2];
    if sorted[0].y > sorted[1].y {
        sorted.swap(0, 1);
    }
    if sorted[1].y > sorted[2].y {
        sorted.swap(1, 2);
    }
    if sorted[0].y > sorted[1].y {
        sorted.swap(0, 1);
    }

    let [top, mid, bot] = sorted;
    let fb_w = fb.width() as f32;
    let fb_h = fb.height() as f32;

    let total_height = bot.y - top.y;
    if total_height < 0.5 {
        return;
    }
    let inv_total = 1.0 / total_height;

    // Upper half
    let y_start = top.y.ceil().max(0.0) as u32;
    let y_mid = mid.y.ceil().min(fb_h) as u32;
    let y_end = bot.y.ceil().min(fb_h) as u32;

    for y in y_start..y_mid {
        let yf = y as f32 + 0.5;
        let t_long = (yf - top.y) * inv_total;
        let x_long = top.x + (bot.x - top.x) * t_long;
        let z_long = top.z + (bot.z - top.z) * t_long;
        let shade_long = top.shade + (bot.shade - top.shade) * t_long;

        let seg_h = mid.y - top.y;
        if seg_h < 0.5 {
            continue;
        }
        let t_short = (yf - top.y) / seg_h;
        let x_short = top.x + (mid.x - top.x) * t_short;
        let z_short = top.z + (mid.z - top.z) * t_short;
        let shade_short = top.shade + (mid.shade - top.shade) * t_short;

        fill_span_blended(
            fb,
            y,
            x_long,
            z_long,
            shade_long,
            x_short,
            z_short,
            shade_short,
            fb_w,
            r,
            g,
            b,
            a,
        );
    }

    // Lower half
    for y in y_mid..y_end {
        let yf = y as f32 + 0.5;
        let t_long = (yf - top.y) * inv_total;
        let x_long = top.x + (bot.x - top.x) * t_long;
        let z_long = top.z + (bot.z - top.z) * t_long;
        let shade_long = top.shade + (bot.shade - top.shade) * t_long;

        let seg_h = bot.y - mid.y;
        if seg_h < 0.5 {
            continue;
        }
        let t_short = (yf - mid.y) / seg_h;
        let x_short = mid.x + (bot.x - mid.x) * t_short;
        let z_short = mid.z + (bot.z - mid.z) * t_short;
        let shade_short = mid.shade + (bot.shade - mid.shade) * t_short;

        fill_span_blended(
            fb,
            y,
            x_long,
            z_long,
            shade_long,
            x_short,
            z_short,
            shade_short,
            fb_w,
            r,
            g,
            b,
            a,
        );
    }
}

/// Fill a single scanline span with alpha blending.
#[inline]
fn fill_span_blended(
    fb: &mut Framebuffer,
    y: u32,
    x_a: f32,
    z_a: f32,
    shade_a: f32,
    x_b: f32,
    z_b: f32,
    shade_b: f32,
    fb_w: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    let (xl, xr, zl, zr, shade_l, shade_r) = if x_a < x_b {
        (x_a, x_b, z_a, z_b, shade_a, shade_b)
    } else {
        (x_b, x_a, z_b, z_a, shade_b, shade_a)
    };

    let x_start = xl.ceil().max(0.0) as u32;
    let x_end = xr.ceil().min(fb_w) as u32;
    if x_start >= x_end {
        return;
    }

    let span = xr - xl;
    if span < 0.5 {
        let shade = ((shade_l + shade_r) * 0.5).clamp(0.0, 1.0);
        let [pr, pg, pb] = apply_shade([r, g, b], shade);
        fb.blend_pixel(x_start, y, (zl + zr) * 0.5, pr, pg, pb, a);
        return;
    }

    let inv_span = 1.0 / span;
    for x in x_start..x_end {
        let t = ((x as f32 + 0.5) - xl) * inv_span;
        let z = zl + (zr - zl) * t;
        let shade = (shade_l + (shade_r - shade_l) * t).clamp(0.0, 1.0);
        let [pr, pg, pb] = apply_shade([r, g, b], shade);
        fb.blend_pixel(x, y, z, pr, pg, pb, a);
    }
}

#[inline]
fn apply_shade(color: [u8; 3], shade: f32) -> [u8; 3] {
    [
        (color[0] as f32 * shade).min(255.0) as u8,
        (color[1] as f32 * shade).min(255.0) as u8,
        (color[2] as f32 * shade).min(255.0) as u8,
    ]
}

#[inline(always)]
fn pack_rgba_inline(r: u8, g: u8, b: u8, a: u8) -> u32 {
    #[cfg(target_endian = "little")]
    {
        u32::from_ne_bytes([r, g, b, a])
    }
    #[cfg(target_endian = "big")]
    {
        u32::from_ne_bytes([a, b, g, r])
    }
}

/// Rasterize an edge (line) into the framebuffer with a given color.
///
/// Uses Bresenham's line algorithm for clean 1-pixel-wide lines.
/// Depth is linearly interpolated along the line.
pub fn rasterize_line(
    fb: &mut Framebuffer,
    x0: f32,
    y0: f32,
    z0: f32,
    x1: f32,
    y1: f32,
    z1: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    rasterize_line_width(fb, x0, y0, z0, x1, y1, z1, r, g, b, a, 1.0);
}

/// Rasterize an edge with a pixel width shared by the CPU and GPU paths.
pub fn rasterize_line_width(
    fb: &mut Framebuffer,
    x0: f32,
    y0: f32,
    z0: f32,
    x1: f32,
    y1: f32,
    z1: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
    line_width: f32,
) {
    let dx = (x1 - x0).abs();
    let dy = (y1 - y0).abs();
    let steps = dx.max(dy).ceil() as u32;
    let radius = (line_width.max(1.0) * 0.5).max(0.5);
    let radius_i = radius.ceil() as i32;

    if steps == 0 {
        write_thick_pixel(fb, x0, y0, z0, radius, radius_i, r, g, b, a);
        return;
    }

    let inv_steps = 1.0 / steps as f32;
    for i in 0..=steps {
        let t = i as f32 * inv_steps;
        let x = x0 + (x1 - x0) * t;
        let y = y0 + (y1 - y0) * t;
        let z = z0 + (z1 - z0) * t;
        write_thick_pixel(fb, x, y, z, radius, radius_i, r, g, b, a);
    }
}

pub fn rasterize_line_no_depth(
    fb: &mut Framebuffer,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    rasterize_line_no_depth_width(fb, x0, y0, x1, y1, r, g, b, a, 1.0);
}

/// Rasterize a line over existing depth using a pixel width.
pub fn rasterize_line_no_depth_width(
    fb: &mut Framebuffer,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
    line_width: f32,
) {
    let dx = (x1 - x0).abs();
    let dy = (y1 - y0).abs();
    let steps = dx.max(dy).ceil() as u32;
    let radius = (line_width.max(1.0) * 0.5).max(0.5);
    let radius_i = radius.ceil() as i32;

    if steps == 0 {
        write_thick_pixel_no_depth(fb, x0, y0, radius, radius_i, r, g, b, a);
        return;
    }

    let inv_steps = 1.0 / steps as f32;
    for i in 0..=steps {
        let t = i as f32 * inv_steps;
        let x = x0 + (x1 - x0) * t;
        let y = y0 + (y1 - y0) * t;
        write_thick_pixel_no_depth(fb, x, y, radius, radius_i, r, g, b, a);
    }
}

fn write_thick_pixel(
    fb: &mut Framebuffer,
    x: f32,
    y: f32,
    z: f32,
    radius: f32,
    radius_i: i32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    let center_x = x.round() as i32;
    let center_y = y.round() as i32;
    if radius <= 0.5 {
        if center_x >= 0 && center_y >= 0 {
            fb.write_pixel(center_x as u32, center_y as u32, z, r, g, b, a);
        }
        return;
    }
    let radius_squared = radius * radius;
    for offset_y in -radius_i..=radius_i {
        for offset_x in -radius_i..=radius_i {
            if (offset_x * offset_x + offset_y * offset_y) as f32 > radius_squared {
                continue;
            }
            let px = center_x + offset_x;
            let py = center_y + offset_y;
            if px >= 0 && py >= 0 {
                fb.write_pixel(px as u32, py as u32, z, r, g, b, a);
            }
        }
    }
}

fn write_thick_pixel_no_depth(
    fb: &mut Framebuffer,
    x: f32,
    y: f32,
    radius: f32,
    radius_i: i32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    let center_x = x.round() as i32;
    let center_y = y.round() as i32;
    if radius <= 0.5 {
        if center_x >= 0 && center_y >= 0 {
            let _ = fb.write_pixel_no_depth(center_x as u32, center_y as u32, r, g, b, a);
        }
        return;
    }
    let radius_squared = radius * radius;
    for offset_y in -radius_i..=radius_i {
        for offset_x in -radius_i..=radius_i {
            if (offset_x * offset_x + offset_y * offset_y) as f32 > radius_squared {
                continue;
            }
            let px = center_x + offset_x;
            let py = center_y + offset_y;
            if px >= 0 && py >= 0 {
                let _ = fb.write_pixel_no_depth(px as u32, py as u32, r, g, b, a);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cull_backface() {
        let mut fb = Framebuffer::new(100, 100);
        fb.clear(0, 0, 0, 255);

        // CW-visual triangle in screen space (backface) -- should be culled.
        // v0=(50,10), v1=(90,90), v2=(10,90) in CW order visually.
        let v0 = ScreenVertex {
            x: 50.0,
            y: 10.0,
            z: 0.5,
            shade: 1.0,
        };
        let v1 = ScreenVertex {
            x: 90.0,
            y: 90.0,
            z: 0.5,
            shade: 1.0,
        };
        let v2 = ScreenVertex {
            x: 10.0,
            y: 90.0,
            z: 0.5,
            shade: 1.0,
        };
        rasterize_triangle(&mut fb, v0, v1, v2, 255, 0, 0, 255);

        // Check a pixel that would be inside -- should still be black
        let check_idx = (60 * 100 + 50) * 4;
        assert_eq!(fb.pixels()[check_idx], 0, "backface should be culled");
    }

    #[test]
    fn render_front_face() {
        let mut fb = Framebuffer::new(100, 100);
        fb.clear(0, 0, 0, 255);

        // CCW triangle (front face) - large, centered
        let v0 = ScreenVertex {
            x: 50.0,
            y: 10.0,
            z: 0.5,
            shade: 1.0,
        };
        let v1 = ScreenVertex {
            x: 10.0,
            y: 90.0,
            z: 0.5,
            shade: 1.0,
        };
        let v2 = ScreenVertex {
            x: 90.0,
            y: 90.0,
            z: 0.5,
            shade: 1.0,
        };
        rasterize_triangle(&mut fb, v0, v1, v2, 255, 0, 0, 255);

        // Check a pixel well inside the triangle (y=60 is safely between top and bottom)
        let check_idx = (60 * 100 + 50) * 4;
        assert_eq!(fb.pixels()[check_idx], 255, "interior pixel should be red");
    }

    #[test]
    fn depth_ordering() {
        let mut fb = Framebuffer::new(100, 100);
        fb.clear(0, 0, 0, 255);

        // Red triangle at z=0.8 (far)
        let v0 = ScreenVertex {
            x: 50.0,
            y: 10.0,
            z: 0.8,
            shade: 1.0,
        };
        let v1 = ScreenVertex {
            x: 10.0,
            y: 90.0,
            z: 0.8,
            shade: 1.0,
        };
        let v2 = ScreenVertex {
            x: 90.0,
            y: 90.0,
            z: 0.8,
            shade: 1.0,
        };
        rasterize_triangle(&mut fb, v0, v1, v2, 255, 0, 0, 255);

        // Green triangle at z=0.3 (near) -- should overwrite red
        let v3 = ScreenVertex {
            x: 50.0,
            y: 10.0,
            z: 0.3,
            shade: 1.0,
        };
        let v4 = ScreenVertex {
            x: 10.0,
            y: 90.0,
            z: 0.3,
            shade: 1.0,
        };
        let v5 = ScreenVertex {
            x: 90.0,
            y: 90.0,
            z: 0.3,
            shade: 1.0,
        };
        rasterize_triangle(&mut fb, v3, v4, v5, 0, 255, 0, 255);

        // Check at y=60 (well inside both triangles)
        let check_idx = (60 * 100 + 50) * 4;
        assert_eq!(fb.pixels()[check_idx], 0, "red should be overwritten");
        assert_eq!(fb.pixels()[check_idx + 1], 255, "green should win");
    }

    #[test]
    fn line_rasterization() {
        let mut fb = Framebuffer::new(100, 100);
        fb.clear(0, 0, 0, 255);

        rasterize_line(
            &mut fb, 10.0, 50.0, 0.5, 90.0, 50.0, 0.5, 255, 255, 255, 255,
        );

        // Check midpoint
        let mid_idx = (50 * 100 + 50) * 4;
        assert_eq!(fb.pixels()[mid_idx], 255, "midpoint should be white");
    }

    #[test]
    fn textured_front_face_samples_base_color() {
        let mut fb = Framebuffer::new(100, 100);
        fb.clear(0, 0, 0, 255);
        let vertex = |x, y| TexturedScreenVertex {
            x,
            y,
            z: 0.5,
            shade: 1.0,
            uv_over_w: [0.5, 0.5],
            inv_w: 1.0,
        };
        let texture = CpuTexture {
            data: vec![80, 120, 160, 255].into(),
            width: 1,
            height: 1,
            source: std::path::PathBuf::from("test-texture"),
        };

        rasterize_triangle_textured(
            &mut fb,
            [vertex(50.0, 10.0), vertex(10.0, 90.0), vertex(90.0, 90.0)],
            &texture,
            [255; 4],
        );

        let center = (60 * 100 + 50) * 4;
        assert_eq!(&fb.pixels()[center..center + 4], &[80, 120, 160, 255]);
    }

    fn material_vertex(x: f32, y: f32, uv: [f32; 2]) -> MaterialScreenVertex {
        MaterialScreenVertex {
            x,
            y,
            z: 0.5,
            uv_over_w: uv,
            uv1_over_w: uv,
            inv_w: 1.0,
            world_over_w: [x / 32.0, y / 32.0, 0.0],
            normal_over_w: [0.0, 1.0, 0.0],
            layers_over_w: [0.0; 4],
            color_over_w: [1.0; 4],
        }
    }

    fn material_triangle() -> [MaterialScreenVertex; 3] {
        [
            material_vertex(2.0, 2.0, [0.0, 0.0]),
            material_vertex(2.0, 30.0, [0.0, 1.0]),
            material_vertex(30.0, 2.0, [1.0, 0.0]),
        ]
    }

    fn material_sample<'a>(
        textures: [Option<&'a CpuTexture>; 5],
        mode: raf_core::scene::MaterialAlphaMode,
        cutoff: f32,
        tiling: [f32; 2],
    ) -> MaterialSample<'a> {
        MaterialSample {
            textures,
            metallic: 0.0,
            reflectance: 0.04,
            roughness: 0.5,
            normal_scale: 1.0,
            emissive: [0.0; 3],
            occlusion_strength: 1.0,
            alpha_mode: mode,
            alpha_cutoff: cutoff,
            tiling,
            two_sided: true,
            terrain: None,
        }
    }

    fn unlit() -> crate::optimized_lighting::SurfaceLighting {
        crate::optimized_lighting::SurfaceLighting {
            ambient: glam::Vec3::ZERO,
            sun: glam::Vec3::ZERO,
            steps: 0.0,
            softness: 0.0,
            exposure: 0.0,
            grade: Default::default(),
        }
    }

    #[test]
    fn material_mask_discards_below_the_cutoff() {
        let texture = |alpha| CpuTexture {
            data: vec![255, 255, 255, alpha].into(),
            width: 1,
            height: 1,
            source: std::path::PathBuf::from("mask"),
        };
        for (alpha, expect_pixels) in [(100, false), (200, true)] {
            let texture = texture(alpha);
            let material = material_sample(
                [Some(&texture), None, None, None, None],
                raf_core::scene::MaterialAlphaMode::Mask,
                0.5,
                [1.0; 2],
            );
            let mut fb = Framebuffer::new(32, 32);
            fb.clear(0, 0, 0, 255);
            rasterize_triangle_material_shadowed(
                &mut fb,
                material_triangle(),
                [1.0; 3],
                1.0,
                &material,
                glam::Vec3::Y,
                glam::Vec3::new(16.0, 16.0, 16.0),
                false,
                unlit(),
                None,
                &crate::entity_lights_frame::EntityLightFrame::default(),
                None,
            );
            let written = fb
                .pixels()
                .chunks_exact(4)
                .any(|pixel| pixel[0] > 200);
            assert_eq!(written, expect_pixels, "alpha {alpha}");
        }
    }

    #[test]
    fn material_tiling_changes_the_sampled_texel() {
        let mut data = Vec::new();
        for index in 0..8u8 {
            data.extend_from_slice(&[index.saturating_mul(32), 0, 0, 255]);
        }
        let texture = CpuTexture {
            data: data.into(),
            width: 8,
            height: 1,
            source: std::path::PathBuf::from("gradient"),
        };
        let sample = |tiling: [f32; 2]| {
            let material = material_sample(
                [Some(&texture), None, None, None, None],
                raf_core::scene::MaterialAlphaMode::Opaque,
                0.5,
                tiling,
            );
            let mut fb = Framebuffer::new(32, 32);
            fb.clear(0, 0, 0, 255);
            rasterize_triangle_material_shadowed(
                &mut fb,
                material_triangle(),
                [1.0; 3],
                1.0,
                &material,
                glam::Vec3::Y,
                glam::Vec3::new(16.0, 16.0, 16.0),
                false,
                unlit(),
                None,
                &crate::entity_lights_frame::EntityLightFrame::default(),
                None,
            );
            fb.pixels()[(4 * 32 + 4) * 4]
        };
        let untiled = sample([1.0, 1.0]);
        let tiled = sample([4.0, 1.0]);
        assert_ne!(untiled, tiled, "material tiling must change the sample");
    }

    #[test]
    fn material_occlusion_samples_uv1_not_uv0() {
        // Left half black, right half white. UV0 points at the black side and
        // UV1 at the white side; the lit result must follow UV1.
        let mut data = Vec::new();
        for index in 0..8 {
            let value = if index < 4 { 0 } else { 255 };
            data.extend_from_slice(&[value, value, value, 255]);
        }
        let occlusion = CpuTexture {
            data: data.into(),
            width: 8,
            height: 1,
            source: std::path::PathBuf::from("ao-uv1"),
        };
        let lighting = crate::optimized_lighting::SurfaceLighting {
            ambient: glam::Vec3::splat(0.5),
            sun: glam::Vec3::ZERO,
            steps: 0.0,
            softness: 0.0,
            exposure: 0.0,
            grade: Default::default(),
        };
        let sample = |uv0: [f32; 2], uv1: [f32; 2]| {
            let material = material_sample(
                [None, None, None, None, Some(&occlusion)],
                raf_core::scene::MaterialAlphaMode::Opaque,
                0.5,
                [1.0; 2],
            );
            let mut vertices = material_triangle();
            for vertex in &mut vertices {
                vertex.uv_over_w = uv0;
                vertex.uv1_over_w = uv1;
            }
            let mut fb = Framebuffer::new(32, 32);
            fb.clear(0, 0, 0, 255);
            rasterize_triangle_material_shadowed(
                &mut fb,
                vertices,
                [1.0; 3],
                1.0,
                &material,
                glam::Vec3::Y,
                glam::Vec3::new(16.0, 16.0, 16.0),
                true,
                lighting,
                None,
                &crate::entity_lights_frame::EntityLightFrame::default(),
                None,
            );
            fb.pixels()[(10 * 32 + 10) * 4]
        };
        let uv0_black_uv1_white = sample([0.1, 0.5], [0.9, 0.5]);
        let uv0_black_uv1_black = sample([0.1, 0.5], [0.1, 0.5]);
        assert!(
            uv0_black_uv1_white > uv0_black_uv1_black + 20,
            "AO must sample UV1, not UV0: {uv0_black_uv1_white} vs {uv0_black_uv1_black}"
        );
    }

    #[test]
    fn material_normal_map_perturbs_the_cpu_lighting() {
        let flat = CpuTexture {
            data: vec![128, 128, 255, 255].into(),
            width: 1,
            height: 1,
            source: std::path::PathBuf::from("flat-normal"),
        };
        let tilted = CpuTexture {
            data: vec![255, 128, 128, 255].into(),
            width: 1,
            height: 1,
            source: std::path::PathBuf::from("tilted-normal"),
        };
        let lighting = crate::optimized_lighting::SurfaceLighting {
            ambient: glam::Vec3::ZERO,
            sun: glam::Vec3::ONE,
            steps: 0.0,
            softness: 0.0,
            exposure: 0.0,
            grade: Default::default(),
        };
        let sample = |normal: &CpuTexture| {
            let material =
                material_sample([None, Some(normal), None, None, None], raf_core::scene::MaterialAlphaMode::Opaque, 0.5, [1.0; 2]);
            let mut fb = Framebuffer::new(32, 32);
            fb.clear(0, 0, 0, 255);
            rasterize_triangle_material_shadowed(
                &mut fb,
                material_triangle(),
                [1.0; 3],
                1.0,
                &material,
                glam::Vec3::Y,
                glam::Vec3::new(16.0, 16.0, 16.0),
                true,
                lighting,
                None,
                &crate::entity_lights_frame::EntityLightFrame::default(),
                None,
            );
            fb.pixels()[(10 * 32 + 10) * 4]
        };
        assert_ne!(
            sample(&flat),
            sample(&tilted),
            "a normal map must perturb the shaded result"
        );
    }
}

