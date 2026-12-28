// Two alternating banks, no same-frame read/write alias. Values are linear
// scene radiance before grading, bloom or any editor overlays.
struct HistoryState {
    to_previous: mat4x4<f32>,
    viewport: vec4<f32>,
    control: vec4<u32>,
    inverse_vp: mat4x4<f32>,
    eye: vec4<f32>,
    sun: vec4<f32>,
    sunlight: vec4<f32>,
    effects: vec4<u32>,
    vp: mat4x4<f32>,
    lamps: array<vec4<f32>,8>,
};
@group(0) @binding(2) var scene_depth: texture_depth_2d;
@group(0) @binding(3) var<storage, read_write> history: array<vec2<u32>>;
@group(0) @binding(4) var<uniform> state: HistoryState;

fn history_color(value: vec2<u32>) -> vec3<f32> {
    let packed = unpack4x8unorm(value.x);
    return packed.xyz * packed.w * 16.0;
}

// Only one fragment measures the scene. All readers use the previous
// bank so exposure stays coherent across tiles, without CPU readback.
fn metered_gain(pixel: vec2<i32>, count: u32) -> f32 {
    if state.control.z == 0u { return 1.0; }
    let dst = count*2u + state.control.x;
    var previous = 1.0;
    if state.control.z == 2u {
        previous = bitcast<f32>(history[count*2u + (1u-state.control.x)].x);
    }
    if all(pixel == vec2<i32>(0)) {
        let last = vec2<i32>(textureDimensions(source_texture,0)) - vec2<i32>(1);
        var sum = 0.0;
        for (var y=0; y<6; y++) {
            for (var x=0; x<8; x++) {
                let uv = (vec2<f32>(f32(x),f32(y))+vec2<f32>(0.5))/vec2<f32>(8.0,6.0);
                let xy = vec2<i32>(state.viewport.xy+uv*state.viewport.zw);
                let rgb = textureLoad(source_texture, clamp(xy, vec2<i32>(0), last),0).rgb;
                sum += log2(clamp(dot(rgb,vec3<f32>(0.2126,0.7152,0.0722)),0.005,16.0));
            }
        }
        let desired = clamp(0.28*exp2(-sum/48.0),0.5,2.0);
        let dt = bitcast<f32>(state.control.w);
        let speed = select(1.4,3.0,desired < previous);
        let adapted = mix(previous,desired,1.0-exp(-speed*dt));
        history[dst] = vec2<u32>(bitcast<u32>(adapted),0u);
    }
    return previous;
}

fn temporal_resolve(sample: vec4<f32>, position: vec4<f32>) -> vec4<f32> {
    let pixel = vec2<i32>(position.xy);
    let size = textureDimensions(source_texture, 0);
    let count = size.x * size.y;
    let depth = textureLoad(scene_depth, pixel, 0);
    let uv = (position.xy - state.viewport.xy) / state.viewport.zw;
    let clip = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), depth, 1.0);
    var color = sample.rgb;
    if any(state.effects.xyz != vec3<u32>(0u)) && depth < 1.0
        && all(uv >= vec2<f32>(0.0)) && all(uv < vec2<f32>(1.0)) {
        color = screen_lighting(color, pixel, clip);
    }
    if state.effects.w == 0u { return vec4<f32>(color, sample.a); }
    let prev = state.to_previous * clip;
    let ndc = prev.xyz / max(prev.w, 0.000001);
    let old_uv = ndc.xy * vec2<f32>(0.5,-0.5) + vec2<f32>(0.5);
    let xy = old_uv * state.viewport.zw + state.viewport.xy;
    if state.control.y != 0u && depth < 1.0 && prev.w > 0.0
        && all(old_uv >= vec2<f32>(0.0)) && all(old_uv < vec2<f32>(1.0))
        && all(xy >= vec2<f32>(0.0)) && all(xy < vec2<f32>(size)) {
        let old = history[(1u-state.control.x)*count + u32(xy.y)*size.x + u32(xy.x)];
        let dz = abs(bitcast<f32>(old.y) - ndc.z);
        if dz < max(0.00002, 0.006 * (1.0 - depth)) {
            let last = vec2<i32>(size) - vec2<i32>(1);
            var low = color;
            var high = color;
            for (var i = 0; i < 4; i++) {
                let offset = vec2<i32>(i%2, 1-i%2)*select(1,-1,i>1);
                let neighbor = textureLoad(source_texture, clamp(pixel+offset, vec2<i32>(0), last), 0).rgb;
                low = min(low,neighbor);
                high = max(high,neighbor);
            }
            let prior = history_color(old);
            let bounded = clamp(prior,low,high);
            let change = length(prior-color) / (0.15 + length(color));
            let response = 1.0 - smoothstep(0.1,0.85,change);
            color = mix(color,bounded,0.72 * response);
        }
    }
    let scale = clamp(ceil(max(color.r,max(color.g,color.b))*255.0/16.0),1.0,255.0)/255.0;
    let encoded = pack4x8unorm(vec4<f32>(color/(scale*16.0),scale));
    history[state.control.x*count + u32(pixel.y)*size.x + u32(pixel.x)] = vec2<u32>(encoded,bitcast<u32>(depth));
    return vec4<f32>(color*metered_gain(pixel,count),sample.a);
}
