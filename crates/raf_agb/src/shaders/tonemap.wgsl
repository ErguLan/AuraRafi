// Shared scene tonemap. The scene pass writes linear radiance into an
// Rgba16Float target; this pass applies exposure once, the legacy optional
// highlight shoulder, and the sRGB transfer into the display-referred target.
// Overlays draw after this pass and never pass through the tonemap.

struct Tonemap {
    // [exposure_scale, improved, 0, 0]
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

@fragment
fn fs_main(@builtin(position) fragment_position: vec4<f32>) -> @location(0) vec4<f32> {
    let dimensions = vec2<i32>(textureDimensions(source_texture, 0));
    let coordinate = clamp(
        vec2<i32>(fragment_position.xy),
        vec2<i32>(0, 0),
        max(dimensions - vec2<i32>(1, 1), vec2<i32>(0, 0)),
    );
    let sample = textureLoad(source_texture, coordinate, 0);
    var color = sample.rgb * tonemap.params.x;
    if tonemap.params.y > 0.5 {
        let shoulder = vec3<f32>(0.8) + 0.2 * (color - vec3<f32>(0.8)) /
            max(color - vec3<f32>(0.6), vec3<f32>(0.00001));
        color = select(shoulder, color, color <= vec3<f32>(0.8));
    }
    return vec4<f32>(linear_to_srgb(color), sample.a);
}
