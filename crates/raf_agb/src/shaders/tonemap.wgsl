// Shared scene tonemap. The scene pass writes linear radiance into an
// Rgba16Float target; this pass applies exposure once, the legacy optional
// highlight shoulder, and the sRGB transfer into the display-referred target.
// Overlays draw after this pass and never pass through the tonemap.

struct Tonemap {
    // [exposure_scale, improved, contrast/saturation/vibrance, warmth/glow/lift]
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> tonemap: Tonemap;
@group(0) @binding(1) var source_texture: texture_2d<f32>;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VertexOutput {
    let corner = vec2<f32>(
        f32((vertex_index << 1u) & 2u),
        f32(vertex_index & 2u),
    );
    var output: VertexOutput;
    output.position = vec4<f32>(corner * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    return output;
}

fn linear_to_srgb(color: vec3<f32>) -> vec3<f32> {
    let low = color * 12.92;
    let high = 1.055 * pow(max(color, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(high, low, color <= vec3<f32>(0.0031308));
}

fn unpack_grade(word: f32) -> vec3<f32> {
    let v = u32(word);
    return vec3<f32>(vec3<u32>(v, v >> 8u, v >> 16u) & vec3<u32>(255u));
}

// Compress the peak channel once to preserve hue in saturated highlights.
// Fold display grading and optional near-field bloom into this same resolve.
fn filmic(scene: vec3<f32>, pixel: vec2<i32>, upper: vec2<i32>) -> vec3<f32> {
    let controls = (unpack_grade(tonemap.params.z) - vec3<f32>(128.0)) / 127.0;
    let extra = unpack_grade(tonemap.params.w);
    let temperature = (extra.x - 128.0) / 127.0;
    let lift = (extra.z - 128.0) / 127.0;
    var rgb = max(scene, vec3<f32>(0.0));
    if extra.y > 0.0 {
        var glow = vec3<f32>(0.0);
        // Two radii. The outer ring spreads bright emissive surfaces across
        // a wider footprint without intermediate full-size bloom images.
        let d = array<vec2<i32>, 8>(
            vec2<i32>(1,0), vec2<i32>(-1,0), vec2<i32>(0,1), vec2<i32>(0,-1),
            vec2<i32>(2,2), vec2<i32>(-2,2), vec2<i32>(2,-2), vec2<i32>(-2,-2));
        for (var i=0; i<8; i++) {
            let p = clamp(pixel + d[i], vec2<i32>(0), upper);
            let tap = textureLoad(source_texture, p, 0).rgb * tonemap.params.x;
            let weight = select(0.5, 1.5, i < 4);
            glow += tap * (weight * smoothstep(1.0, 2.5, max(max(tap.r, tap.g), tap.b)));
        }
        rgb += glow * (extra.y / 2040.0);
    }
    rgb *= vec3<f32>(1.0 + 0.19 * temperature, 1.0, 1.0 - 0.19 * temperature);
    let peak = max(rgb.r, max(rgb.g, rgb.b));
    let excess = max(0.0, peak - 0.58);
    rgb *= (min(peak, 0.58) + excess * 0.42 / (0.42 + excess)) / max(peak, 0.000001);
    let lum = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let chroma = max(rgb.r, max(rgb.g, rgb.b)) - min(rgb.r, min(rgb.g, rgb.b));
    let saturation = (1.0 + controls.y) * (1.0 + controls.z * (1.0 - chroma));
    let value = lum + controls.x * (lum - 0.18) * (1.0 - lum) * min(1.0, lum * 5.0)
        + lift * 0.055 * (1.0 - lum) * (1.0 - lum);
    // Contract chroma around equal luminance instead of clipping channels.
    let center = clamp(value, 0.0, 1.0);
    let delta = (rgb - vec3<f32>(lum)) * saturation;
    let headroom = (1.0 - center) / max(0.000001, max(delta.r, max(delta.g, delta.b)));
    let footroom = center / max(0.000001, -min(delta.r, min(delta.g, delta.b)));
    let graded = vec3<f32>(center) + delta * min(1.0, min(headroom, footroom));
    // Screen-locked sub-LSB dither avoids shimmer while the editor is idle.
    let noise = fract(52.982 * fract(dot(vec2<f32>(pixel), vec2<f32>(0.06711, 0.00584))));
    return clamp(linear_to_srgb(max(graded, vec3<f32>(0.0))) + vec3<f32>((noise - 0.5) / 255.0),
        vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_main(@builtin(position) fragment_position: vec4<f32>) -> @location(0) vec4<f32> {
    let dimensions = vec2<i32>(textureDimensions(source_texture, 0));
    let coordinate = clamp(
        vec2<i32>(fragment_position.xy),
        vec2<i32>(0, 0),
        max(dimensions - vec2<i32>(1, 1), vec2<i32>(0, 0)),
    );
    var sample: vec4<f32>;
    if tonemap.params.y >= 2.0 {
        sample = resolve_edges(fragment_position);
    } else {
        sample = textureLoad(source_texture, coordinate, 0);
    }
    sample = temporal_resolve(sample, fragment_position);
    var color = sample.rgb * tonemap.params.x;
    if tonemap.params.z > 0.0 {
        return vec4<f32>(filmic(color, coordinate, dimensions - vec2<i32>(1)), sample.a);
    }
    if (u32(tonemap.params.y) & 1u) != 0u {
        let shoulder = vec3<f32>(0.8) + 0.2 * (color - vec3<f32>(0.8)) /
            max(color - vec3<f32>(0.6), vec3<f32>(0.00001));
        color = select(shoulder, color, color <= vec3<f32>(0.8));
    }
    return vec4<f32>(linear_to_srgb(color), sample.a);
}
