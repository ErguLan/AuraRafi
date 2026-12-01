//! CPU per-vertex color rasterization for meshes that carry an RGBA attribute.
//!
//! This is a separate path from the flat command-color rasterizer and from the
//! material rasterizer. Meshes without a color attribute never enter it, so
//! Material v2 alpha, cutoff, normal-map and two-sided behavior stay on their
//! existing code path.

use super::framebuffer::Framebuffer;
use crate::optimized_lighting::SurfaceLighting;
use crate::shadow_frame::ShadowFrame;
use crate::texture::{linear_to_srgb, srgb_to_linear};

/// One perspective-correct screen vertex carrying a linear RGBA color.
#[derive(Debug, Clone, Copy)]
pub struct VertexColorScreenVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub shade: f32,
    pub color_over_w: [f32; 4],
    pub inv_w: f32,
}

impl VertexColorScreenVertex {
    fn lerp(self, other: Self, amount: f32) -> Self {
        Self {
            x: self.x + (other.x - self.x) * amount,
            y: self.y + (other.y - self.y) * amount,
            z: self.z + (other.z - self.z) * amount,
            shade: self.shade + (other.shade - self.shade) * amount,
            color_over_w: std::array::from_fn(|channel| {
                self.color_over_w[channel]
                    + (other.color_over_w[channel] - self.color_over_w[channel]) * amount
            }),
            inv_w: self.inv_w + (other.inv_w - self.inv_w) * amount,
        }
    }
}

/// Rasterize one triangle whose base color varies per vertex.
///
/// `tint` is the command tint (white for terrain). Lighting follows the same
/// ambient/sun/exposure rules as the textured CPU path; when `lighting` is
/// absent the interpolated shade is the only multiplier, matching the flat
/// recovery rasterizer.
pub fn rasterize_triangle_vertex_color_shadowed(
    fb: &mut Framebuffer,
    vertices: [VertexColorScreenVertex; 3],
    tint: [u8; 4],
    lighting: Option<SurfaceLighting>,
    shadows: Option<(&ShadowFrame, glam::Mat4)>,
) {
    let [v0, v1, v2] = vertices;
    let improved = lighting.is_some_and(|light| light.exposure > 0.0);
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
    let fb_w = fb.width() as f32;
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
        let x_end = (right.x - center_offset)
            .ceil()
            .min(fb_w) as u32;
        for x in x_start..x_end {
            let t = ((x as f32 + 0.5) - left.x) / span;
            let inv_w = left.inv_w + (right.inv_w - left.inv_w) * t;
            if inv_w.abs() <= f32::EPSILON {
                continue;
            }
            let color: [f32; 4] = std::array::from_fn(|channel| {
                (left.color_over_w[channel]
                    + (right.color_over_w[channel] - left.color_over_w[channel]) * t)
                    / inv_w
            });
            let color = color.map(|channel| channel.clamp(0.0, 1.0));
            let z = left.z + (right.z - left.z) * t;
            let shade = (left.shade + (right.shade - left.shade) * t).clamp(0.0, 1.0);
            let light = lighting
                .map(|lighting| {
                    let SurfaceLighting {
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
                                (x as f32 + 0.5) / fb_w * 2.0 - 1.0,
                                1.0 - (y as f32 + 0.5) / fb_h * 2.0,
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
            let alpha = (color[3] * alpha_tint * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            let mut rgb = glam::Vec3::new(
                color[0] * tint_linear[0] * light[0],
                color[1] * tint_linear[1] * light[1],
                color[2] * tint_linear[2] * light[2],
            );
            if let Some(lighting) = lighting.filter(|lighting| lighting.exposure > 0.0) {
                rgb = crate::optimized_lighting::expose(rgb, lighting.exposure);
            }
            let [red, green, blue] = rgb.to_array().map(linear_to_srgb);
            fb.blend_pixel(x, y, z, red, green, blue, alpha);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vertex(x: f32, y: f32, color: [f32; 4]) -> VertexColorScreenVertex {
        VertexColorScreenVertex {
            x,
            y,
            z: 0.5,
            shade: 1.0,
            color_over_w: color,
            inv_w: 1.0,
        }
    }

    #[test]
    fn terrain_vertex_color_rasterizer_interpolates_rgba() {
        let mut fb = Framebuffer::new(32, 32);
        fb.clear(0, 0, 0, 255);
        let triangle = [
            vertex(1.0, 1.0, [1.0, 0.0, 0.0, 1.0]),
            vertex(1.0, 31.0, [0.0, 1.0, 0.0, 1.0]),
            vertex(31.0, 1.0, [0.0, 0.0, 1.0, 1.0]),
        ];
        rasterize_triangle_vertex_color_shadowed(&mut fb, triangle, [255; 4], None, None);
        let center = &fb.pixels()[(10 * 32 + 10) * 4..(10 * 32 + 10) * 4 + 4];
        assert!(
            center[0] > 0 && center[1] > 0 && center[2] > 0,
            "all three interpolated channels must contribute: {center:?}"
        );
        assert!(
            center[0] < 255 && center[1] < 255 && center[2] < 255,
            "the center must not be a flat vertex color: {center:?}"
        );
    }
}
