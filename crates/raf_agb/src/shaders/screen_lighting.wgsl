// Reuse the linear HDR image and its depth. No normal target, random texture,
// extra pass, or history is required. Never sample across the canvas edge.
fn world_at(clip: vec4<f32>) -> vec3<f32> {
    let h = state.inverse_vp * clip;
    return h.xyz / max(h.w, 0.000001);
}

fn canvas_contains(xy: vec2<i32>) -> bool {
    let p = vec2<f32>(xy) + vec2<f32>(0.5) - state.viewport.xy;
    return all(p >= vec2<f32>(0.0)) && all(p < state.viewport.zw);
}

fn neighbor_delta(p: vec2<i32>, origin: vec3<f32>) -> vec3<f32> {
    if !canvas_contains(p) { return vec3<f32>(10000.0); }
    let z = textureLoad(scene_depth, p, 0);
    if z >= 1.0 { return vec3<f32>(10000.0); }
    let uv = (vec2<f32>(p) + vec2<f32>(0.5) - state.viewport.xy) / state.viewport.zw;
    return world_at(vec4<f32>(uv*vec2<f32>(2.0,-2.0)+vec2<f32>(-1.0,1.0),z,1.0)) - origin;
}

// The shortest side usually stays on the receiving surface at silhouettes.
fn surface_axis(p: vec2<i32>, axis: vec2<i32>, origin: vec3<f32>) -> vec3<f32> {
    let a = neighbor_delta(p+axis, origin);
    let b = neighbor_delta(p-axis, origin);
    return select(a,-b,dot(b,b)<dot(a,a));
}

fn diffuse_neighborhood(rgb: vec3<f32>, p: vec2<i32>, origin: vec3<f32>, view: vec3<f32>) -> vec3<f32> {
    let dx = surface_axis(p,vec2<i32>(1,0),origin);
    let dy = surface_axis(p,vec2<i32>(0,1),origin);
    let footprint = max(length(dx),length(dy));
    if footprint > 0.4 { return rgb; }
    let axis = cross(dx,dy);
    let n = select(-axis,axis,dot(axis,view)>0.0) * inverseSqrt(max(1e-20,dot(axis,axis)));
    let radius = clamp(0.6/max(0.001,footprint),2.0,28.0);
    let directions = array<vec2<f32>,8>(
        vec2<f32>(0.18,0.0),vec2<f32>(-0.18,0.0), vec2<f32>(0.0,0.24),vec2<f32>(0.0,-0.24),
        vec2<f32>(0.42,0.42),vec2<f32>(-0.42,-0.42),vec2<f32>(0.65,-0.65),vec2<f32>(-0.65,0.65));
    var blocked = 0.0;
    var incoming = vec3<f32>(0.0);
    for (var i=0u; i<8u; i++) {
        let q = p + vec2<i32>(round(directions[i]*radius));
        let d = neighbor_delta(q,origin);
        let d2 = dot(d,d);
        if d2 > 0.64 || d2 < 1e-9 { continue; }
        let weight = max(0.0,dot(d,n)*inverseSqrt(d2)-0.07) * (1.0-d2/0.64);
        blocked += weight;
        if state.effects.y != 0u && weight > 0.0 {
            let radiance = textureLoad(source_texture,q,0).rgb;
            incoming += clamp(radiance,vec3<f32>(0.0),vec3<f32>(3.0))*weight;
        }
    }
    let ao = select(1.0,1.0-min(0.48,blocked*0.18),state.effects.x != 0u);
    return rgb*ao + incoming*(0.075*clamp(rgb+vec3<f32>(0.12),vec3<f32>(0.0),vec3<f32>(1.0)));
}

// Reflect only the authored horizontal plane. A miss leaves the inexpensive
// baked or sky lobe in place. No mirrored camera or extra draw list.
fn floor_reflection(rgb: vec3<f32>, pixel: vec2<i32>, origin: vec3<f32>, view: vec3<f32>) -> vec3<f32> {
    if abs(origin.y-state.eye.w) > 0.025 || view.y <= 0.01 { return rgb; }
    // Reject vertical edges crossing the floor without a normal attachment.
    let slope = surface_axis(pixel, vec2<i32>(0, 1), origin);
    if slope.y*slope.y > 0.01*dot(slope,slope) { return rgb; }
    let ray = normalize(vec3<f32>(-view.x,view.y,-view.z));
    let weight = 0.10+0.43*pow(1.0-ray.y,5.0);
    var prior = 0.03;
    for (var i=1; i<=12; i++) {
        let t = 0.05+0.064*f32(i*i);
        let q = state.vp*vec4<f32>(origin+ray*t,1.0);
        if q.w <= 0.0 { break; }
        let uv = (q.xy/q.w)*vec2<f32>(0.5,-0.5)+vec2<f32>(0.5);
        let p = vec2<i32>(floor(state.viewport.xy+uv*state.viewport.zw));
        if !canvas_contains(p) { break; }
        let depth = textureLoad(scene_depth,p,0);
        if depth < q.z/q.w {
            // Reconstruct from the depth already in hand. Refine the hit
            // vertically with its distance to avoid bands between ray steps.
            let center = (vec2<f32>(p) + vec2<f32>(0.5) - state.viewport.xy) / state.viewport.zw;
            let delta = world_at(vec4<f32>(center*vec2<f32>(2.0,-2.0)+vec2<f32>(-1.0,1.0),depth,1.0)) - origin;
            let along = dot(delta,ray);
            let off = length(delta-ray*along);
            if delta.y>0.035 && along>0.0 && off < 0.10+(t-prior)*0.72 {
                let border = min(uv,vec2<f32>(1.0)-uv);
                let fade = smoothstep(0.0,0.06,min(border.x,border.y))*(1.0-t*0.09);
                let hit = state.vp * vec4<f32>(origin+ray*clamp(along,prior,t),1.0);
                let hit_uv = (hit.xy/max(0.0001,hit.w))*vec2<f32>(0.5,-0.5)+vec2<f32>(0.5);
                let refined = vec2<i32>(floor(state.viewport.xy+hit_uv*state.viewport.zw));
                let tap = select(p,refined,canvas_contains(refined));
                return mix(rgb,textureLoad(source_texture,tap,0).rgb,weight*fade);
            }
        }
        prior = t;
    }
    return rgb;
}

// A pair of lights already ranked by the scene. No light-list traversal.
fn fog_lamp(p: vec3<f32>, index: u32) -> vec3<f32> {
    let lamp = state.lamps[index];
    let delta = p-lamp.xyz;
    let d2 = dot(delta,delta);
    if lamp.w <= 0.0 || d2 >= lamp.w*lamp.w { return vec3<f32>(0.0); }
    let color = state.lamps[index+1u];
    let axis = state.lamps[index+2u];
    let cone = state.lamps[index+3u];
    let falloff = 1.0-sqrt(d2)/lamp.w;
    var gain = falloff*falloff*min(16.0,color.w);
    if axis.w>0.5 {
        gain *= smoothstep(cone.y,max(cone.x,cone.y+0.0001),
            dot(delta,axis.xyz)*inverseSqrt(max(1e-6,d2)));
    }
    return color.rgb*gain;
}

// Six view-ray segments with height-dependent extinction. Estimate sunlight
// visibility by projecting a short step from each segment toward the sun.
// Fog character stays derived from existing frame uniforms: saturated sunlight
// tints the haze toward its hue, and low sun angles thicken the layer. Neutral
// white sunlight and high sun angles preserve the original cool density.
fn integrate_fog(rgb: vec3<f32>, clip: vec4<f32>, view: vec3<f32>) -> vec3<f32> {
    let near = world_at(vec4<f32>(clip.xy,0.0,1.0));
    let segment = state.eye.xyz - view - near;
    let distance = min(120.0,length(segment));
    let ray = segment/max(length(segment),0.0001);
    let facing = max(0.0,dot(ray,state.sun.xyz));
    let sunlight = max(state.sunlight.rgb, vec3<f32>(0.0));
    let sun_peak = max(sunlight.r, max(sunlight.g, sunlight.b));
    let sun_floor = min(sunlight.r, min(sunlight.g, sunlight.b));
    let chroma = clamp((sun_peak - sun_floor) / max(sun_peak, 0.0001), 0.0, 1.0);
    let luma = max(dot(sunlight, vec3<f32>(0.2126,0.7152,0.0722)), 0.0001);
    let cool = vec3<f32>(0.46,0.57,0.73);
    let scattering = mix(cool, sunlight / luma * 0.56, smoothstep(0.12, 0.6, chroma) * 0.65);
    let low_sun = clamp((0.35 - max(state.sun.y, 0.0)) / 0.35, 0.0, 1.0);
    let density_scale = 1.0 + 1.35 * low_sun;
    let solar = sunlight * (0.12+0.60*facing*facing*facing*facing);
    var transmission = 1.0;
    var glow = vec3<f32>(0.0);
    for (var i=0; i<6; i++) {
        let t = (f32(i)+0.5)*(distance/6.0);
        let sample_position = near + ray*t;
        let y = sample_position.y;
        let density = exp2(clamp(-y*0.12,-8.0,1.0));
        let loss = 1.0-exp(-density*distance*0.00125*density_scale);
        var visibility = 1.0;
        let test = state.vp * vec4<f32>(sample_position + state.sun.xyz*2.0,1.0);
        if test.w > 0.0001 {
            let ndc = test.xyz/test.w;
            let uv = ndc.xy*vec2<f32>(0.5,-0.5)+vec2<f32>(0.5);
            let q = vec2<i32>(floor(state.viewport.xy + uv*state.viewport.zw));
            if canvas_contains(q) && textureLoad(scene_depth,q,0)+0.0003 < ndc.z {
                visibility = 0.0;
            }
        }
        let local_glow = fog_lamp(sample_position,0u)+fog_lamp(sample_position,4u);
        glow += transmission*loss*(scattering + visibility*solar + local_glow*0.45);
        transmission *= 1.0-loss;
    }
    return rgb*transmission + glow;
}

fn screen_lighting(rgb: vec3<f32>, pixel: vec2<i32>, clip: vec4<f32>) -> vec3<f32> {
    let origin = world_at(clip);
    let view = state.eye.xyz-origin;
    var result = rgb;
    if state.effects.x != 0u || state.effects.y != 0u {
        result = diffuse_neighborhood(result,pixel,origin,view);
    }
    if (state.effects.z & 2u) != 0u { result = floor_reflection(result,pixel,origin,view); }
    if (state.effects.z & 1u) != 0u { result = integrate_fog(result,clip,view); }
    return result;
}
