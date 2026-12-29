struct Frame {
    view_projection: mat4x4<f32>,
    light: vec4<f32>,
    light_color: vec4<f32>,
    viewport: vec4<f32>,
    eye: vec4<f32>,
    environment: vec4<f32>,
    // [authored, improved, toon_steps, toon_softness].
    lighting: vec4<f32>,
    // Four vec4 per local light: [position, range], [color, intensity],
    // [direction, kind], [inner_cos, outer_cos, falloff, 0].
    lights: array<vec4<f32>, 64>,
    // x is the active hero local light count in 0..=16.
    light_counts: vec4<f32>,
    // [tiles_x, tiles_y, slices, near]
    cluster_grid: vec4<f32>,
    // [far, inv_log_ratio, max_per_cluster, cluster_count]
    cluster_params: vec4<f32>,
};

struct Material {
    // [metallic, roughness, normal_scale, occlusion_strength]
    factors: vec4<f32>,
    // [tiling_u, tiling_v, alpha_cutoff, alpha_mode]
    params: vec4<f32>,
    // Linear emissive RGB; w carries the packed texture-presence mask and the
    // terrain-layer flag (bit 8).
    emissive: vec4<f32>,
    // Per-layer terrain UV tiling for layer textures 0..3. Zero is unused.
    terrain: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var color_texture: texture_2d<f32>;
@group(0) @binding(2) var color_sampler: sampler;
@group(0) @binding(3) var normal_texture: texture_2d<f32>;
@group(0) @binding(4) var metallic_roughness_texture: texture_2d<f32>;
@group(0) @binding(5) var emissive_texture: texture_2d<f32>;
@group(0) @binding(6) var occlusion_texture: texture_2d<f32>;
@group(0) @binding(7) var<uniform> materials: array<Material, 256>;
// Cluster tables. Every executor binds at least one element, and the shader
// stops before reading them when cluster_params.w is zero.
@group(0) @binding(8) var<storage, read> cluster_lights: array<vec4<f32>>;
@group(0) @binding(9) var<storage, read> cluster_counts: array<u32>;
@group(0) @binding(10) var<storage, read> cluster_indices: array<u32>;

const CLUSTER_SENTINEL: u32 = 0xffffffffu;
const BAKED_MODE_NONE: f32 = 0.0;
const BAKED_MODE_PROBE: f32 = 1.0;
const BAKED_MODE_LIGHTMAP: f32 = 2.0;
const BAKED_PAGE_SIDE: i32 = 1024;
const BAKED_PROBE_MAX_RECORDS: u32 = 32768u;

struct BakedSlot {
    // [u0, v0, du, dv] normalized content rect inside the page.
    uv_rect: vec4<f32>,
    // [origin_u, origin_v, 1/size_u, 1/size_v] node-UV mapping.
    uv_map: vec4<f32>,
    // [radiance_layer, visibility_layer, mode, rgbm_range]
    pages: vec4<f32>,
    // [origin_x, origin_y, origin_z, spacing]
    probe_origin: vec4<f32>,
    // [dims_x, dims_y, dims_z, volume_index]
    probe_dims: vec4<f32>,
};

struct BakedSample {
    // Linear radiance of static baked local lights.
    direct: vec4<f32>,
    // x is sky visibility, yzw is low-frequency local reflection radiance.
    ambient: vec4<f32>,
};

// Baked lighting. Pages are fixed 1024x1024 RGBA8 images; unused slots are
// bound to a one-texel dummy and are never read because the slot mode is zero.
@group(0) @binding(11) var lightmap_radiance_0: texture_2d<f32>;
@group(0) @binding(12) var lightmap_visibility_0: texture_2d<f32>;
@group(0) @binding(13) var lightmap_radiance_1: texture_2d<f32>;
@group(0) @binding(14) var lightmap_visibility_1: texture_2d<f32>;
@group(0) @binding(15) var lightmap_radiance_2: texture_2d<f32>;
@group(0) @binding(16) var lightmap_visibility_2: texture_2d<f32>;
@group(0) @binding(17) var lightmap_radiance_3: texture_2d<f32>;
@group(0) @binding(18) var lightmap_visibility_3: texture_2d<f32>;
@group(0) @binding(19) var<storage, read> baked_slots: array<vec4<f32>>;
@group(0) @binding(20) var<storage, read> baked_probes: array<vec4<f32>>;

// Bounded terrain layer albedo. Four base-color textures share the scene color
// sampler; a packet without terrain binds the implicit white image so these
// resources are never unbound.
@group(0) @binding(21) var terrain_layer_0: texture_2d<f32>;
@group(0) @binding(22) var terrain_layer_1: texture_2d<f32>;
@group(0) @binding(23) var terrain_layer_2: texture_2d<f32>;
@group(0) @binding(24) var terrain_layer_3: texture_2d<f32>;

// Bounded local spot-light shadow atlas. Sixteen 512 squared tiles live in a
// fixed 2048 squared depth image. Integer textureLoad fetches intentionally
// replace sampler state: the GPU PCF and the CPU one-tap recovery then share
// one texel rule on every executor, and no comparison sampler is required.
// Binding 26 is the fixed record table (header plus sixteen 8-vec4 records).
@group(0) @binding(25) var local_shadow_atlas: texture_depth_2d;
@group(0) @binding(26) var<storage, read> local_shadow_records: array<vec4<f32>>;

const TERRAIN_LAYER_FLAG: u32 = 256u;
const LOCAL_SHADOW_MAX_LIGHTS: u32 = 16u;
const LOCAL_SHADOW_VECS_PER_LIGHT: u32 = 8u;
const LOCAL_SHADOW_PCF_TAPS: u32 = 4u;

/// Five vec4 words per slot. Keeping the table as plain vec4 storage keeps
/// Direct3D on the same raw ByteAddressBuffer lowering as the cluster tables.
fn baked_slot_at(index: u32) -> BakedSlot {
    let base = index * 5u;
    return BakedSlot(
        baked_slots[base],
        baked_slots[base + 1u],
        baked_slots[base + 2u],
        baked_slots[base + 3u],
        baked_slots[base + 4u],
    );
}

struct Vertex {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) rgba: vec4<f32>,
    @location(3) model_x: vec4<f32>,
    @location(4) model_y: vec4<f32>,
    @location(5) model_z: vec4<f32>,
    @location(6) model_w: vec4<f32>,
    @location(7) tint: vec4<f32>,
    @location(8) normal: vec3<f32>,
    @location(9) raster_kind: u32,
    @location(10) uv1: vec2<f32>,
    // Bounded terrain layer weights in channel order. Non-terrain producers
    // write zero, which keeps the vertex-color path.
    @location(11) layers: vec4<f32>,
};

struct Paint {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) rgba: vec4<f32>,
    @location(2) ray: vec3<f32>,
    @location(3) @interpolate(flat) zenith: vec4<f32>,
    @location(4) @interpolate(flat) horizon: vec4<f32>,
    @location(5) @interpolate(flat) ground: vec4<f32>,
    @location(6) @interpolate(flat) atmosphere: vec4<f32>,
    @location(7) @interpolate(flat) stars: vec4<f32>,
    @location(8) normal: vec3<f32>,
    @location(9) world: vec3<f32>,
    @location(10) uv1: vec2<f32>,
    @location(11) @interpolate(flat) material: u32,
    @location(12) @interpolate(flat) flags: u32,
    @location(13) layers: vec4<f32>,
};

fn normal_paint(
    position: vec4<f32>,
    uv: vec2<f32>,
    rgba: vec4<f32>,
    normal: vec3<f32>,
    world: vec3<f32>,
    uv1: vec2<f32>,
    material: u32,
    flags: u32,
    layers: vec4<f32>,
) -> Paint {
    return Paint(position, uv, rgba, vec3<f32>(0.0), vec4<f32>(0.0),
        vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0),
        normal, world, uv1, material, flags, layers);
}

fn unpack_radiance(value: f32) -> vec3<f32> {
    let bits = u32(value);
    let c = vec3<f32>(vec3<u32>(bits, bits >> 8u, bits >> 16u) & vec3<u32>(255u)) / 127.5;
    return c*c;
}

fn ambient_light(normal_y: f32) -> vec3<f32> {
    // environment.rgb is the ambient tint and light.w the authored fraction.
    // The product guarantees tint * fraction equals the authored ambient.
    let ambient = frame.environment.rgb * frame.light.w;
    if frame.lighting.x < 0.5 || frame.lighting.y < 0.5 { return ambient; }
    let low = vec3<f32>(0.45, 0.50, 0.62);
    return mix(ambient * low, ambient, clamp(normal_y * 0.5 + 0.5, 0.0, 1.0));
}

fn baked_slot_of(vertex: Vertex) -> u32 {
    return (vertex.raster_kind >> 24u) & 255u;
}

fn baked_axis(position: f32, origin: f32, spacing: f32, dim: u32) -> vec3<f32> {
    if dim <= 1u {
        return vec3<f32>(0.0, 0.0, 0.0);
    }
    let coordinate = clamp((position - origin) / spacing, 0.0, f32(dim - 1u));
    let low = floor(coordinate);
    return vec3<f32>(low, min(low + 1.0, f32(dim - 1u)), coordinate - low);
}

fn baked_radiance_texel(layer: u32, coord: vec2<i32>) -> vec4<f32> {
    if layer == 0u { return textureLoad(lightmap_radiance_0, coord, 0); }
    if layer == 1u { return textureLoad(lightmap_radiance_1, coord, 0); }
    if layer == 2u { return textureLoad(lightmap_radiance_2, coord, 0); }
    if layer == 3u { return textureLoad(lightmap_radiance_3, coord, 0); }
    return vec4<f32>(0.0);
}

fn baked_visibility_texel(layer: u32, coord: vec2<i32>) -> f32 {
    if layer == 0u { return textureLoad(lightmap_visibility_0, coord, 0).r; }
    if layer == 1u { return textureLoad(lightmap_visibility_1, coord, 0).r; }
    if layer == 2u { return textureLoad(lightmap_visibility_2, coord, 0).r; }
    if layer == 3u { return textureLoad(lightmap_visibility_3, coord, 0).r; }
    return 0.0;
}

/// Edge-clamped bilinear fetch with an explicit page slot. Using
/// `textureLoad` keeps the CPU rasterizer and every GPU backend on the same
/// filtering rule (no sampler state, no sRGB decode, no mip level).
fn baked_bilinear_radiance(uv: vec2<f32>, layer: u32) -> vec4<f32> {
    let dimensions = vec2<i32>(BAKED_PAGE_SIDE, BAKED_PAGE_SIDE);
    let maximum = dimensions - vec2<i32>(1);
    let coordinate = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)) * vec2<f32>(maximum);
    let base = vec2<i32>(floor(coordinate));
    let fraction = coordinate - floor(coordinate);
    let x0 = clamp(base.x, 0, maximum.x);
    let y0 = clamp(base.y, 0, maximum.y);
    let x1 = clamp(base.x + 1, 0, maximum.x);
    let y1 = clamp(base.y + 1, 0, maximum.y);
    let top = mix(
        baked_radiance_texel(layer, vec2<i32>(x0, y0)),
        baked_radiance_texel(layer, vec2<i32>(x1, y0)),
        fraction.x,
    );
    let bottom = mix(
        baked_radiance_texel(layer, vec2<i32>(x0, y1)),
        baked_radiance_texel(layer, vec2<i32>(x1, y1)),
        fraction.x,
    );
    return mix(top, bottom, fraction.y);
}

fn baked_bilinear_visibility(uv: vec2<f32>, layer: u32) -> f32 {
    let dimensions = vec2<i32>(BAKED_PAGE_SIDE, BAKED_PAGE_SIDE);
    let maximum = dimensions - vec2<i32>(1);
    let coordinate = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)) * vec2<f32>(maximum);
    let base = vec2<i32>(floor(coordinate));
    let fraction = coordinate - floor(coordinate);
    let x0 = clamp(base.x, 0, maximum.x);
    let y0 = clamp(base.y, 0, maximum.y);
    let x1 = clamp(base.x + 1, 0, maximum.x);
    let y1 = clamp(base.y + 1, 0, maximum.y);
    let top = mix(
        baked_visibility_texel(layer, vec2<i32>(x0, y0)),
        baked_visibility_texel(layer, vec2<i32>(x1, y0)),
        fraction.x,
    );
    let bottom = mix(
        baked_visibility_texel(layer, vec2<i32>(x0, y1)),
        baked_visibility_texel(layer, vec2<i32>(x1, y1)),
        fraction.x,
    );
    return mix(top, bottom, fraction.y);
}

/// RGBM8 decode. The encoder rounds the shared multiplier upward, so the
/// decoded value never exceeds the source by more than one 8-bit step.
fn baked_rgbm(sample: vec4<f32>, range: f32) -> vec3<f32> {
    return sample.rgb * (sample.a * range);
}

fn baked_no_sample() -> BakedSample {
    return BakedSample(vec4<f32>(0.0), vec4<f32>(1.0, 0.0, 0.0, 0.0));
}

fn baked_lightmap(slot: BakedSlot, uv: vec2<f32>) -> BakedSample {
    let layer = u32(max(slot.pages.x, 0.0));
    let visibility_layer = u32(max(slot.pages.y, 0.0));
    if layer >= 4u || visibility_layer >= 4u {
        return baked_no_sample();
    }
    let node_uv = clamp((uv - slot.uv_map.xy) * slot.uv_map.zw, vec2<f32>(0.0), vec2<f32>(1.0));
    let page_uv = slot.uv_rect.xy + node_uv * slot.uv_rect.zw;
    let radiance = baked_rgbm(baked_bilinear_radiance(page_uv, layer), slot.pages.w);
    let visibility = clamp(baked_bilinear_visibility(page_uv, visibility_layer), 0.0, 1.0);
    return BakedSample(vec4<f32>(radiance, 1.0), vec4<f32>(visibility, 0.0, 0.0, 0.0));
}

/// Trilinear SH L1 probe sample with validity-renormalized weights. Mirrors
/// `ProbeGrid::sample_trilinear` and `sh_irradiance` on the CPU.
fn baked_probe(slot: BakedSlot, world: vec3<f32>, normal: vec3<f32>, reflected: vec3<f32>) -> BakedSample {
    let dims = vec3<u32>(
        u32(max(slot.probe_dims.x, 1.0)),
        u32(max(slot.probe_dims.y, 1.0)),
        u32(max(slot.probe_dims.z, 1.0)),
    );
    let volume = u32(max(slot.probe_dims.w, 0.0));
    let base = volume * BAKED_PROBE_MAX_RECORDS * 4u;
    let spacing = max(slot.probe_origin.w, 0.000001);
    let xs = baked_axis(world.x, slot.probe_origin.x, spacing, dims.x);
    let ys = baked_axis(world.y, slot.probe_origin.y, spacing, dims.y);
    let zs = baked_axis(world.z, slot.probe_origin.z, spacing, dims.z);
    var sh_r = vec4<f32>(0.0);
    var sh_g = vec4<f32>(0.0);
    var sh_b = vec4<f32>(0.0);
    var weight_total = 0.0;
    var sky_visibility = 0.0;
    var transfer = vec3<f32>(0.0);
    for (var z = 0u; z < 2u; z = z + 1u) {
        for (var y = 0u; y < 2u; y = y + 1u) {
            for (var x = 0u; x < 2u; x = x + 1u) {
                let wx = select(1.0 - xs.z, xs.z, x == 1u);
                let wy = select(1.0 - ys.z, ys.z, y == 1u);
                let wz = select(1.0 - zs.z, zs.z, z == 1u);
                let weight = wx * wy * wz;
                if weight <= 0.0 {
                    continue;
                }
                let ix = u32(select(xs.x, xs.y, x == 1u));
                let iy = u32(select(ys.x, ys.y, y == 1u));
                let iz = u32(select(zs.x, zs.y, z == 1u));
                let index = ix + iy * dims.x + iz * dims.x * dims.y;
                if index >= BAKED_PROBE_MAX_RECORDS {
                    continue;
                }
                let record = base + index * 4u;
                let probe_meta = baked_probes[record + 3u];
                if probe_meta.y <= 0.5 {
                    continue;
                }
                weight_total = weight_total + weight;
                sky_visibility += probe_meta.x * weight;
                if probe_meta.z > 0.0 {
                    let bits = u32(probe_meta.z);
                    transfer += vec3<f32>(vec3<u32>(bits, bits >> 8u, bits >> 16u) & vec3<u32>(255u)) * (weight / 255.0);
                }
                sh_r = sh_r + baked_probes[record] * weight;
                sh_g = sh_g + baked_probes[record + 1u] * weight;
                sh_b = sh_b + baked_probes[record + 2u] * weight;
            }
        }
    }
    if weight_total <= 0.000001 {
        return baked_no_sample();
    }
    let inverse = 1.0 / weight_total;
    sh_r = sh_r * inverse;
    sh_g = sh_g * inverse;
    sh_b = sh_b * inverse;
    let direction = normalize(select(vec3<f32>(0.0, 1.0, 0.0), normal, dot(normal, normal) > 0.000001));
    let weights = vec4<f32>(
        3.14159265 * 0.28209479,
        2.09439510 * 0.48860252 * direction.y,
        2.09439510 * 0.48860252 * direction.z,
        2.09439510 * 0.48860252 * direction.x,
    );
    let irradiance = vec3<f32>(dot(sh_r, weights), dot(sh_g, weights), dot(sh_b, weights));
    let sky_bounce = transfer * inverse * frame.environment.rgb * frame.light.w;
    // Reuse the same eight trilinear probe fetches for broad glossy lobes.
    // No material or reflection probe lookup is paid by the vertex path.
    var specular = vec3<f32>(0.0);
    if dot(reflected,reflected) > 0.0 {
        let basis = vec4<f32>(0.28209479, reflected.yzx * 0.48860252);
        specular = max(vec3<f32>(dot(sh_r,basis),dot(sh_g,basis),dot(sh_b,basis)),vec3<f32>(0.0));
    }
    return BakedSample(vec4<f32>(max(irradiance, vec3<f32>(0.0)) + sky_bounce,1.0),
        vec4<f32>(clamp(sky_visibility * inverse, 0.0, 1.0),specular));
}

// Match the bake worker's face orientation. All six faces of each mip
// are consecutive. Filter within a face so a fetch cannot cross into SH.
fn cube_level(base: u32, side: u32, face: u32, uv: vec2<f32>) -> vec4<f32> {
    let start = base + face*side*side;
    let xy = clamp(uv*f32(side)-vec2<f32>(0.5),vec2<f32>(0.0),vec2<f32>(f32(side-1u)));
    let lo = vec2<u32>(xy);
    let hi = min(lo+vec2<u32>(1u),vec2<u32>(side-1u));
    let f = fract(xy);
    let a = start + lo.y*side;
    let b = start + hi.y*side;
    return mix(mix(baked_probes[a+lo.x],baked_probes[a+hi.x],f.x),
        mix(baked_probes[b+lo.x],baked_probes[b+hi.x],f.x),f.y);
}

fn probe_reflection(world: vec3<f32>, direction: vec3<f32>, roughness: f32,
                    sky: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let slot = baked_slot_at(1u);
    if slot.pages.z != BAKED_MODE_PROBE || slot.uv_rect.w <= 0.0 { return fallback; }
    let offset = u32(slot.uv_rect.w);
    let half_size = slot.uv_map.xyz;
    let local = world-slot.uv_rect.xyz;
    if any(abs(local) > half_size) { return fallback; }
    let safe = select(vec3<f32>(-1.0),vec3<f32>(1.0),direction>=vec3<f32>(0.0));
    let distances = (half_size-safe*local)/max(abs(direction),vec3<f32>(0.00001));
    let hit = world+direction*min(distances.x,min(distances.y,distances.z));
    let ray = hit-baked_probes[offset].xyz;
    let a = abs(ray);
    var face = 0u;
    var coords = vec2<f32>(0.0);
    if a.x >= a.y && a.x >= a.z {
        face = select(1u,0u,ray.x>=0.0);
        coords = vec2<f32>(-sign(ray.x)*ray.z,ray.y);
    } else if a.y >= a.z {
        face = select(3u,2u,ray.y>=0.0);
        coords = vec2<f32>(ray.x,-sign(ray.y)*ray.z);
    } else {
        face = select(5u,4u,ray.z>=0.0);
        coords = vec2<f32>(sign(ray.z)*ray.x,ray.y);
    }
    let uv = coords*(0.5/max(0.00001,max(a.x,max(a.y,a.z))))+vec2<f32>(0.5);
    let middle = cube_level(offset+1537u,8u,face,uv);
    var image: vec4<f32>;
    if roughness <= 0.45 {
        image = mix(cube_level(offset+1u,16u,face,uv),middle,roughness/0.45);
    } else {
        image = mix(middle,cube_level(offset+1921u,4u,face,uv),min(1.0,(roughness-0.45)/0.45));
    }
    return image.rgb + sky*image.a;
}

/// Selects lightmap, probe or the dynamic-only path for one instance.
fn baked_sample(slot_index: u32, uv: vec2<f32>, world: vec3<f32>, normal: vec3<f32>, reflected: vec3<f32>) -> BakedSample {
    if slot_index == 0u || slot_index >= 256u {
        return baked_no_sample();
    }
    let slot = baked_slot_at(slot_index);
    if slot.pages.z > 1.5 {
        return baked_lightmap(slot, uv);
    }
    if slot.pages.z > 0.5 {
        return baked_probe(slot, world, normal, reflected);
    }
    return baked_no_sample();
}

/// Static baked radiance plus the ambient scale selected by the bake.
fn baked_radiance(base_ambient: vec3<f32>, sample: BakedSample) -> vec3<f32> {
    return base_ambient * sample.ambient.x + sample.direct.xyz;
}

fn sun_band(diffuse: f32) -> f32 {
    let steps = frame.lighting.z;
    if steps < 2.0 { return diffuse; }
    let value = diffuse * steps;
    let softness = frame.lighting.w;
    if softness <= 0.0 { return floor(value + 0.5) / steps; }
    return (floor(value) + smoothstep(0.5 - softness * 0.5, 0.5 + softness * 0.5, fract(value))) / steps;
}

fn expose_scene(color: vec3<f32>) -> vec3<f32> {
    let v = color * frame.environment.w;
    if frame.lighting.y < 0.5 { return v; }
    return select(vec3<f32>(0.8) + 0.2 * (v - 0.8) / max(v - 0.6, vec3<f32>(0.00001)), v, v <= vec3<f32>(0.8));
}

fn srgb_to_linear(color: vec3<f32>) -> vec3<f32> {
    let low = color / 12.92;
    let high = pow((color + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(high, low, color <= vec3<f32>(0.04045));
}

fn linear_to_srgb(color: vec3<f32>) -> vec3<f32> {
    let low = color * 12.92;
    let high = 1.055 * pow(max(color, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(high, low, color <= vec3<f32>(0.0031308));
}

fn mesh_normal(vertex: Vertex) -> vec3<f32> {
    let x = vertex.model_x.xyz;
    let y = vertex.model_y.xyz;
    let z = vertex.model_z.xyz;
    let yz = cross(y, z);
    let n = (yz * vertex.normal.x + cross(z, x) * vertex.normal.y +
        cross(x, y) * vertex.normal.z) * sign(dot(x, yz));
    return n * inverseSqrt(max(dot(n, n), 1e-20));
}

fn material_index(vertex: Vertex) -> u32 {
    // Bits 16..23 carry the prepared material table index. Bits 0..15 keep
    // the existing raster kind contract.
    return (vertex.raster_kind >> 16u) & 255u;
}

/// Flat paint payload: material index in the low byte, baked slot in the next.
fn paint_material(vertex: Vertex) -> u32 {
    return material_index(vertex) | (baked_slot_of(vertex) << 8u);
}

fn two_sided(vertex: Vertex) -> bool {
    return (vertex.raster_kind & 512u) != 0u;
}

/// True when the draw selects the fixed terrain layer albedo path. The bit
/// lives in the instance raster kind so the vertex stage never samples the
/// fragment-only material table.
fn terrain_layers(vertex: Vertex) -> bool {
    return (vertex.raster_kind & 2048u) != 0u;
}

@vertex
fn scene(vertex: Vertex) -> Paint {
    let base = scene_paint(vertex);
    if material_index(vertex) == 0u && dot(vertex.normal, vertex.normal) > 0.0 &&
        (vertex.raster_kind & 255u) == 0u {
        return normal_paint(base.position, base.uv, vec4<f32>(expose_scene(base.rgba.rgb), base.rgba.a),
            base.normal, base.world, base.uv1, base.material, base.flags, base.layers);
    }
    return base;
}

/// Linear scene vertex path. Exposure is applied by the tonemap pass, never
/// here, so the HDR target carries scene radiance.
@vertex
fn scene_linear(vertex: Vertex) -> Paint {
    return scene_paint(vertex);
}

/// Matrix of one bounded local shadow slot. Records are 8 vec4 words and the
/// table starts after the header, matching the CPU atlas layout.
fn local_shadow_matrix(slot: u32) -> mat4x4<f32> {
    let base = 1u + slot * LOCAL_SHADOW_VECS_PER_LIGHT;
    return mat4x4<f32>(
        local_shadow_records[base],
        local_shadow_records[base + 1u],
        local_shadow_records[base + 2u],
        local_shadow_records[base + 3u],
    );
}

fn local_shadow_tap(pixel: vec2<i32>, minimum: vec2<i32>, maximum: vec2<i32>, reference: f32) -> f32 {
    let depth = textureLoad(local_shadow_atlas, clamp(pixel, minimum, maximum), 0);
    return select(0.0, 1.0, reference <= depth);
}

/// Visibility for one selected spot shadow slot.
///
/// The cone/range gate is evaluated from the record, not from the light record:
/// a stale slot can therefore never shadow a surface outside its authored
/// volume. Outside the tile or cone the function returns one (fully lit), and
/// only the four bounded PCF taps touch the atlas. The CPU recovery path uses
/// the same normalized tile mapping with one tap and the same bias.
fn local_shadow_visibility(
    world_position: vec3<f32>,
    slot: u32,
    normal: vec3<f32>,
    two_sided: bool,
) -> f32 {
    if slot >= LOCAL_SHADOW_MAX_LIGHTS {
        return 1.0;
    }
    let header = local_shadow_records[0];
    let count = u32(clamp(header.x, 0.0, f32(LOCAL_SHADOW_MAX_LIGHTS)));
    if slot >= count {
        return 1.0;
    }
    let base = 1u + slot * LOCAL_SHADOW_VECS_PER_LIGHT;
    let tile = local_shadow_records[base + 4u];
    let position_range = local_shadow_records[base + 5u];
    let direction_outer = local_shadow_records[base + 6u];
    let cone = local_shadow_records[base + 7u];
    if cone.y < 0.5 {
        return 1.0;
    }
    let to_surface = world_position - position_range.xyz;
    let distance = length(to_surface);
    if distance > position_range.w || distance <= 0.0001 {
        return 1.0;
    }
    let direction = direction_outer.xyz *
        inverseSqrt(max(dot(direction_outer.xyz, direction_outer.xyz), 0.000001));
    let cosine = dot(to_surface / distance, direction);
    if cosine < direction_outer.w {
        return 1.0;
    }
    let clip = local_shadow_matrix(slot) * vec4<f32>(world_position, 1.0);
    if clip.w <= 0.00001 {
        return 1.0;
    }
    let ndc = clip.xy / clip.w;
    if abs(ndc.x) > 1.0 || abs(ndc.y) > 1.0 {
        return 1.0;
    }
    let reference = clip.z / clip.w;
    if reference <= 0.0 || reference >= 1.0 {
        return 1.0;
    }
    let atlas_side = max(header.y, 1.0);
    let tile_side = max(header.z, 1.0);
    let tile_origin = vec2<f32>(tile.x, tile.y) * atlas_side;
    // The atlas is stored top-left with y down (both executors write it that
    // way), so the sample flips NDC y before the tile offset.
    let local = vec2<f32>(
        (ndc.x * 0.5 + 0.5) * tile_side,
        (0.5 - ndc.y * 0.5) * tile_side,
    );
    let pixel = local + tile_origin;
    let minimum = vec2<i32>(tile_origin);
    let maximum = vec2<i32>(tile_origin + vec2<f32>(tile_side - 1.0, tile_side - 1.0));
    let inward = select(max(dot(normal, -direction), 0.0), abs(dot(normal, -direction)), two_sided);
    let slope = clamp(1.0 - inward, 0.0, 1.0);
    let compare = reference - clamp(tile.w + slope * 0.002, 0.0, 0.02);
    let taps = u32(clamp(header.w, 1.0, f32(LOCAL_SHADOW_PCF_TAPS)));
    let first = vec2<i32>(floor(pixel - vec2<f32>(0.5)));
    if taps < 4u {
        return local_shadow_tap(first, minimum, maximum, compare);
    }
    let total = local_shadow_tap(first, minimum, maximum, compare)
        + local_shadow_tap(first + vec2<i32>(1, 0), minimum, maximum, compare)
        + local_shadow_tap(first + vec2<i32>(0, 1), minimum, maximum, compare)
        + local_shadow_tap(first + vec2<i32>(1, 1), minimum, maximum, compare);
    return total * 0.25;
}

// The vertex and classic paths only request scalar diffuse attenuation.
// Enhanced materials share the solar and local microfacet evaluation.
struct Surface {
    view: vec3<f32>,
    f0: vec3<f32>,
    base: vec3<f32>,
    alpha2: f32,
    nv: f32,
}

fn surface_brdf(s: Surface, n: vec3<f32>, light_dir: vec3<f32>, nl: f32) -> mat2x3<f32> {
    let half_sum = light_dir + s.view;
    let h = half_sum * inverseSqrt(max(dot(half_sum,half_sum),0.000001));
    let nh = clamp(dot(n,h),0.0,1.0);
    let vh = clamp(dot(s.view,h),0.0,1.0);
    let denominator = nh*nh*(s.alpha2-1.0)+1.0;
    let distribution = s.alpha2/(3.14159265*denominator*denominator);
    let visibility = 0.5/max(0.0001,nl*sqrt(s.nv*s.nv*(1.0-s.alpha2)+s.alpha2)
        + s.nv*sqrt(nl*nl*(1.0-s.alpha2)+s.alpha2));
    let f = mix(s.f0,vec3<f32>(1.0),pow(1.0-vh,5.0));
    return mat2x3<f32>(s.base*(vec3<f32>(1.0)-f), f*(distribution*visibility));
}

// Keep face order and tie breaking identical to local_shadow_frame::point_face.
fn point_shadow_face(v: vec3<f32>) -> u32 {
    let scores = vec4<f32>(v.x+v.y+v.z, v.x-v.y-v.z, -v.x+v.y-v.z, -v.x-v.y+v.z);
    var face = 0u;
    for (var i=1u; i<4u; i++) {
        if scores[i] > scores[face] { face = i; }
    }
    return face;
}

/// One point/spot record. Hero and clustered lights share this function so the
/// attenuation, cone and two-sided behavior cannot drift between them.
fn local_light(
    n: vec3<f32>,
    world_position: vec3<f32>,
    two_sided: bool,
    surface: Surface,
    position_range: vec4<f32>,
    color_intensity: vec4<f32>,
    direction_kind: vec4<f32>,
    cone: vec4<f32>,
) -> vec3<f32> {
    let to_light = position_range.xyz - world_position;
    let distance = length(to_light);
    let range = max(position_range.w, 0.0001);
    let attenuation = clamp(1.0 - distance / range, 0.0, 1.0);
    let falloff = attenuation * attenuation;
    if falloff <= 0.0 { return vec3<f32>(0.0); }
    let direction = to_light / max(distance, 0.0001);
    let ndl = dot(n, direction);
    let diffuse = select(max(ndl, 0.0), abs(ndl), two_sided);
    var factor = falloff;
    var indirect = 0.0;
    // Approximate diffuse return from the lower hemisphere for point lights.
    // Keep the light's range, tint and energy bound. No spot cone leakage.
    if frame.lighting.x > 0.5 && frame.lighting.y > 0.5 && direction_kind.w <= 0.5 {
        let floor_weight = clamp(0.5 - 0.5 * n.y, 0.0, 1.0);
        let bounce = 0.14 * floor_weight * max(direction.y, 0.0) * attenuation;
        indirect = (1.0 - diffuse) * bounce;
    }
    if direction_kind.w > 0.5 {
        let spot = direction_kind.xyz;
        let spot_direction = spot * inverseSqrt(max(dot(spot, spot), 0.000001));
        let inner = max(cone.x, cone.y + 0.0001);
        factor *= smoothstep(cone.y, inner, dot(-direction, spot_direction));
        // cone.w carries slot + 1 for the bounded local atlas; zero means the
        // light was authored without shadow casting or lost selection.
        if cone.w >= 1.0 {
            let slot = u32(cone.w) - 1u;
            factor *= local_shadow_visibility(world_position, slot, n, two_sided);
        }
    } else if cone.w >= 1.0 && diffuse > 0.0 {
        factor *= local_shadow_visibility(world_position, point_shadow_face(-direction), n, two_sided);
    }
    let incident = color_intensity.rgb * (color_intensity.w * factor);
    if surface.nv <= 0.0 { return incident*(diffuse+indirect); }
    if factor <= 0.0 || diffuse <= 0.0 { return incident*surface.base*indirect; }
    let lobes = surface_brdf(surface,select(n,-n,ndl < 0.0),direction,diffuse);
    return incident * (lobes[0]*(diffuse+indirect) + lobes[1]*diffuse);
}

/// Point lights and shadowed spots. Inactive lights cost nothing.
fn hero_lights(n: vec3<f32>, world_position: vec3<f32>, two_sided: bool, surface: Surface) -> vec3<f32> {
    let count = u32(clamp(frame.light_counts.x, 0.0, 16.0));
    var sum = vec3<f32>(0.0);
    for (var index = 0u; index < count; index = index + 1u) {
        let base = index * 4u;
        sum += local_light(n, world_position, two_sided, surface,
            frame.lights[base], frame.lights[base + 1u],
            frame.lights[base + 2u], frame.lights[base + 3u]);
    }
    return sum;
}

/// View depth along the camera axis for a world position. `eye` and the
/// projection rows keep this independent from the depth attachment encoding.
fn view_depth(world_position: vec3<f32>) -> f32 {
    let m = frame.view_projection;
    var forward = vec3<f32>(m[0].w, m[1].w, m[2].w);
    if dot(forward, forward) < 0.5 {
        // Orthographic projections keep a constant w row; the third row holds
        // the same camera axis instead.
        forward = vec3<f32>(m[0].z, m[1].z, m[2].z);
    }
    let magnitude = dot(forward, forward);
    if magnitude < 0.000000000001 {
        return 0.0;
    }
    return dot(world_position - frame.eye.xyz, forward) * inverseSqrt(magnitude);
}

/// Cluster cell for a world position, or the sentinel when the position cannot
/// be projected. Mirrors the CPU grid: screen tile in x/y and a logarithmic
/// view-depth slice in z.
fn cluster_cell(world_position: vec3<f32>) -> u32 {
    let tiles = vec3<u32>(
        u32(max(frame.cluster_grid.x, 1.0)),
        u32(max(frame.cluster_grid.y, 1.0)),
        u32(max(frame.cluster_grid.z, 1.0)),
    );
    let near = max(frame.cluster_grid.w, 0.0001);
    let clip = frame.view_projection * vec4<f32>(world_position, 1.0);
    if !(clip.w > 0.000001) {
        return CLUSTER_SENTINEL;
    }
    let ndc = clip.xy / clip.w;
    if !(ndc.x == ndc.x) || !(ndc.y == ndc.y) {
        return CLUSTER_SENTINEL;
    }
    let tile = vec2<u32>(
        u32(clamp(floor((ndc.x * 0.5 + 0.5) * f32(tiles.x)), 0.0, f32(tiles.x) - 1.0)),
        u32(clamp(floor((ndc.y * 0.5 + 0.5) * f32(tiles.y)), 0.0, f32(tiles.y) - 1.0)),
    );
    let depth = view_depth(world_position);
    let t = clamp(log(max(depth, near) / near) * frame.cluster_params.y, 0.0, 1.0);
    let slice = min(u32(t * f32(tiles.z)), tiles.z - 1u);
    return (slice * tiles.y + tile.y) * tiles.x + tile.x;
}

/// Bounded clustered candidates for the cell that contains `world_position`.
/// Every read is guarded by the validated `cluster_count`/`max_per_cluster`
/// bounds, so the dispatched buffers never need an out-of-range access.
fn clustered_lights(n: vec3<f32>, world_position: vec3<f32>, two_sided: bool, surface: Surface) -> vec3<f32> {
    let cluster_count = u32(clamp(frame.cluster_params.w, 0.0, 13824.0));
    let per_cluster = u32(clamp(frame.cluster_params.z, 0.0, 12.0));
    if cluster_count == 0u || per_cluster == 0u {
        return vec3<f32>(0.0);
    }
    let cell = cluster_cell(world_position);
    if cell == CLUSTER_SENTINEL || cell >= cluster_count {
        return vec3<f32>(0.0);
    }
    let count = min(cluster_counts[cell], per_cluster);
    let start = cell * per_cluster;
    var sum = vec3<f32>(0.0);
    for (var slot = 0u; slot < count; slot = slot + 1u) {
        let index = cluster_indices[start + slot];
        if index == CLUSTER_SENTINEL {
            continue;
        }
        let base = index * 4u;
        sum += local_light(n, world_position, two_sided, surface,
            cluster_lights[base], cluster_lights[base + 1u],
            cluster_lights[base + 2u], cluster_lights[base + 3u]);
    }
    return sum;
}

fn scene_paint(vertex: Vertex) -> Paint {
    if (vertex.raster_kind & 255u) != 0u {
        return world_line(vertex, false);
    }
    let model = mat4x4<f32>(vertex.model_x, vertex.model_y, vertex.model_z, vertex.model_w);
    let world = model * vec4<f32>(vertex.position, 1.0);
    var rgba = vertex.rgba * vertex.tint;
    if dot(vertex.normal, vertex.normal) > 0.0 {
        let n = mesh_normal(vertex);
        let two_sided = (vertex.raster_kind & 512u) != 0u;
        // Terrain layer materials light once in the fragment stage, where the
        // four layer textures and the per-layer tiling live. Skipping the
        // vertex-stage baked/cluster work avoids applying the sun twice and
        // keeps the per-chunk vertex cost bounded. Road vertices inside a
        // terrain chunk keep their flat authored color through `rgba`.
        if material_index(vertex) == 0u && !terrain_layers(vertex) {
            let ndl = dot(n, frame.light.xyz);
            let diffuse = select(max(ndl, 0.0), abs(ndl), two_sided);
            let solar_weight = select(1.0 - frame.light.w, 1.0, frame.lighting.x > 0.5);
            let sky_normal = select(n.y, abs(n.y), two_sided);
            // Static nodes sample their lightmap; dynamic or unbaked nodes use the
            // probe SH L1 plus the normal ambient fallback.
            let baked = baked_sample(baked_slot_of(vertex), vertex.uv, world.xyz, n, vec3<f32>(0.0));
            let shade = baked_radiance(ambient_light(sky_normal), baked) +
                frame.light_color.xyz * (sun_band(diffuse) * solar_weight) +
                hero_lights(n, world.xyz, two_sided, Surface()) + clustered_lights(n, world.xyz, two_sided, Surface());
            // Free-form meshes must remain readable even when a moved face points
            // away from every light. This is a visibility floor, not a lighting model.
            let safe_shade = select(shade, max(shade, vec3<f32>(0.35)), two_sided);
            rgba = vec4<f32>(rgba.rgb * safe_shade, rgba.a);
        }
        return normal_paint(
            frame.view_projection * model * vec4<f32>(vertex.position, 1.0),
            vertex.uv,
            rgba,
            n,
            world.xyz,
            vertex.uv1,
            paint_material(vertex),
            select(0u, 1u, two_sided) | select(0u, 2u, (vertex.raster_kind & 1024u) != 0u) |
                select(0u, 4u, terrain_layers(vertex)),
            vertex.layers,
        );
    }
    return normal_paint(
        frame.view_projection * model * vec4<f32>(vertex.position, 1.0),
        vertex.uv,
        rgba,
        vec3<f32>(0.0),
        world.xyz,
        vertex.uv1,
        paint_material(vertex),
        select(0u, 1u, (vertex.raster_kind & 512u) != 0u) |
            select(0u, 2u, (vertex.raster_kind & 1024u) != 0u) |
            select(0u, 4u, terrain_layers(vertex)),
        vertex.layers,
    );
}

fn sky_ray(ndc: vec2<f32>) -> vec3<f32> {
    let m = frame.view_projection;
    let forward = vec3<f32>(m[0].w, m[1].w, m[2].w);
    if dot(forward, forward) < 0.5 {
        // Orthographic rays are parallel. Translation affects neither case.
        return -vec3<f32>(m[0].z, m[1].z, m[2].z);
    }
    let right = vec3<f32>(m[0].x, m[1].x, m[2].x);
    let up = vec3<f32>(m[0].y, m[1].y, m[2].y);
    return forward + right * (ndc.x / dot(right, right)) + up * (ndc.y / dot(up, up));
}

// Analytic coverage reuses the overlay-only fields of Paint. The scene and
// text paths keep the same ABI, texture group and retained packet format.
const AA_PANEL: u32 = 0x10000u;
const AA_STROKE: u32 = 0x20000u;
const AA_WORLD: u32 = 0x40000u;
const AA_TRIANGLE: u32 = 0x80000u;

fn analytic_paint(v: Vertex) -> Paint {
    let size = frame.viewport.zw;
    var out = normal_paint(vec4<f32>(v.position.xy,0.,1.),v.uv,v.rgba,
        vec3<f32>(0.),vec3<f32>(0.),vec2<f32>(0.),0u,AA_PANEL,vec4<f32>(0.));
    out.ray = vec3<f32>((v.position.xy*vec2<f32>(0.5,-0.5)+0.5)*size,0.);
    out.horizon = vec4<f32>(v.normal.xy*size,v.uv1*size);
    out.ground = v.layers*size.x;
    out.uv1.x = (-v.normal.z-2.)*size.y/size.x;
    if v.normal.z == -1. {
        out.flags = AA_STROKE;
        out.ground = vec4<f32>(v.layers.xy*size*0.5,v.layers.zw*size);
    }
    if v.raster_kind == 4u {
        out.atmosphere = v.model_x * size.yxyx;
        out.stars = v.model_y;
        out.zenith = v.model_z * size.xyxy;
        out.layers = v.model_w*size.x;
        out.uv1.y = v.tint.x*size.y/size.x;
        out.normal.x = max(v.tint.y*size.x,v.tint.z*size.y);
    }
    return out;
}

// Elliptical corner distance in physical pixels. Straight spans need no
// normalization; asymmetric corners can extend beyond the box midpoint.
fn rounded_px(p:vec2<f32>,box_px:vec4<f32>,rx:vec4<f32>,aspect:f32,inset:vec4<f32>)->f32 {
    let edges=vec4<f32>(p-box_px.xy,box_px.zw-p);
    let straight=-min(min(edges.x,edges.z),min(edges.y,edges.w));
    // A large panel usually shades its flat interior. Skip corner math there.
    let largest=max(max(rx.x,rx.y),max(rx.z,rx.w));
    if -straight>=largest*max(aspect,1.) { return straight; }
    let x=max(rx-inset.wyyw,vec4<f32>(0.));
    let y=max(rx*aspect-inset.xxzz,vec4<f32>(0.));
    let a=x-edges.xzzx;
    let b=y-edges.yyww;
    let corners=min(a,b);
    if all(corners<=vec4<f32>(0.)) { return straight; }
    let idx=select(select(3u,2u,corners.z>0.),select(1u,0u,corners.x>0.),max(corners.x,corners.y)>0.);
    let r=vec2<f32>(x[idx],y[idx]);
    if min(r.x,r.y)<0.0001 {return straight;}
    let q=vec2<f32>(a[idx],b[idx]);
    if abs(r.x-r.y)<0.001 {return length(q)-r.x;}
    let n=q/r;
    let len=length(n);
    return (len-1.)*len/max(length(n/r),0.00001);
}

fn segment_px(p:vec2<f32>,a:vec2<f32>,b:vec2<f32>)->f32 {
    let v=b-a;
    let t=clamp(dot(p-a,v)/max(dot(v,v),0.000001),0.,1.);
    return length(p-a-t*v);
}

fn analytic_color(input:Paint,base:vec4<f32>)->vec4<f32>{
    let p=input.ray.xy;
    let box_px=input.horizon;
    let zero=vec4<f32>(0.);
    var clip=1.;
    if input.uv1.y>0. {
        clip=clamp(0.5-rounded_px(p,input.zenith,input.layers,input.uv1.y,zero),0.,1.);
    }
    if input.flags==AA_STROKE {
        let r=max(input.ground.xy,vec2<f32>(0.00001));
        let q=p/r;
        let b=box_px.zw/r;
        var d=segment_px(q,box_px.xy/r,b);
        if any(input.ground.zw!=box_px.zw) {d=min(d,segment_px(q,b,input.ground.zw/r));}
        let radius=min(r.x,r.y);
        let coverage=clamp(0.5+(1.-d)*radius,0.,min(1.,2.*radius));
        return vec4<f32>(base.rgb,base.a*min(coverage,clip));
    }
    let dist=rounded_px(p,box_px,input.ground,input.uv1.x,zero);
    let softness=max(1.,input.normal.x);
    var outer=clamp(0.5-dist/softness,0.,1.);
    if softness>1. {outer=outer*outer*(3.-2.*outer);}
    outer=min(outer,clip);
    let widths=input.atmosphere;
    if all(widths==zero) {return vec4<f32>(base.rgb,base.a*outer);}
    let inner=box_px+vec4<f32>(widths.wx,-widths.yz);
    var fill=0.;
    if all(inner.zw>inner.xy) {
        fill=clamp(0.5-rounded_px(p,inner,input.ground,input.uv1.x,widths),0.,outer);
    }
    let fa=fill*base.a;
    let ba=(outer-fill)*input.stars.a;
    return vec4<f32>((base.rgb*fa+input.stars.rgb*ba)/max(fa+ba,0.000001),fa+ba);
}

fn world_coverage(input:Paint)->f32 {
    // Undo perspective interpolation after projecting endpoints to pixels.
    let p=input.ray.xy*input.position.w;
    let d=segment_px(p,input.horizon.xy,input.horizon.zw);
    let r=input.ground.x;
    return clamp(r+0.5-d,0.,min(1.,2.*r));
}

// Render editor controls at the physical canvas density. No post filter
// or exposure is applied to these pixels. Positions stay local to the viewport.
fn screen_tool(v: Vertex)->Paint {
    let size=frame.viewport.xy;
    let a=v.normal.xy*size;
    let b=v.uv1*size;
    var out=normal_paint(vec4<f32>(0.),vec2<f32>(0.5),vec4<f32>(linear_to_srgb(v.rgba.rgb),v.rgba.a),
        vec3<f32>(0.),vec3<f32>(0.),vec2<f32>(0.),0u,AA_STROKE,vec4<f32>(0.));
    var p=vec2<f32>(0.);
    out.horizon=vec4<f32>(a,b);
    if v.normal.z==5. {
        let radius=v.layers.xy*size;
        let delta=b-a;
        var axis=vec2<f32>(1.,0.);
        if dot(delta,delta)>0.000001 {axis=normalize(delta);}
        let offset=axis*v.uv.x+vec2<f32>(-axis.y,axis.x)*v.uv.y;
        p=select(a,b,v.uv.x>0.)+offset*(radius+0.75);
        out.ground=vec4<f32>(radius,b);
    } else {
        let c=v.layers.xy*size;
        let lengths=vec3<f32>(length(c-b),length(a-c),length(b-a));
        let perimeter=max(0.00001,dot(lengths,vec3<f32>(1.)));
        let center=(lengths.x*a+lengths.y*b+lengths.z*c)/perimeter;
        let signed_area=dot(b-a,vec2<f32>(c.y-a.y,a.x-c.x));
        let corner=(v.position.xy*vec2<f32>(0.5,-0.5)+0.5)*size;
        p=corner+(corner-center)*min(4.,0.75*perimeter/max(abs(signed_area),0.0001));
        out.ground=vec4<f32>(c,sign(signed_area),0.);
        out.flags=AA_TRIANGLE;
    }
    out.ray=vec3<f32>(p,0.);
    out.position=vec4<f32>((p/size-0.5)*vec2<f32>(2.,-2.),0.,1.);
    return out;
}

fn signed_edge(p:vec2<f32>,a:vec2<f32>,b:vec2<f32>)->f32{
    let v=b-a;
    return dot(p-a,vec2<f32>(-v.y,v.x))*inverseSqrt(max(dot(v,v),0.000001));
}

fn arrow_color(input:Paint)->vec4<f32>{
    let p=input.ray.xy;
    let a=input.horizon.xy;
    let b=input.horizon.zw;
    let c=input.ground.xy;
    let distances=input.ground.z*vec3<f32>(signed_edge(p,a,b),signed_edge(p,b,c),signed_edge(p,c,a));
    let coverage=clamp(0.5+min(distances.x,min(distances.y,distances.z)),0.,1.);
    return vec4<f32>(input.rgba.rgb,input.rgba.a*coverage);
}

@vertex
fn overlay(vertex: Vertex) -> Paint {
    if vertex.raster_kind==0u && (vertex.normal.z==5. || vertex.normal.z==6.) {
        return screen_tool(vertex);
    }
    if (vertex.raster_kind == 0u || vertex.raster_kind == 4u) && vertex.normal.z <= -1. {
        return analytic_paint(vertex);
    }
    if vertex.raster_kind == 3u {
        return Paint(vec4<f32>(vertex.position, 1.0), vertex.uv, vertex.rgba,
            sky_ray(vertex.position.xy), vertex.model_x, vertex.model_y, vertex.model_z,
            vertex.model_w, vertex.tint, vertex.normal, vec3<f32>(0.0), vertex.uv1, 0u, 0u,
            vertex.layers);
    }
    if vertex.raster_kind != 0u {
        return world_line(vertex, true);
    }
    return normal_paint(vec4<f32>(vertex.position, 1.0), vertex.uv, vertex.rgba,
        vec3<f32>(0.0), vec3<f32>(0.0), vertex.uv1, 0u, 0u, vec4<f32>(0.0));
}

fn world_line(vertex: Vertex, display: bool) -> Paint {
    var p = vertex.position;
    var q = vertex.normal;
    var color = vertex.rgba;
    if vertex.raster_kind == 2u {
        let major_spacing = 4.0 * vertex.tint.x;
        let anchor = floor(frame.eye.xz / major_spacing) * major_spacing;
        p += vec3<f32>(anchor.x, 0.0, anchor.y);
        q += vec3<f32>(anchor.x, 0.0, anchor.y);
    }
    var a = frame.view_projection * vec4<f32>(p, 1.0);
    var b = frame.view_projection * vec4<f32>(q, 1.0);
    if display {
        if frame.eye.w > 0.0 {
            let code = u32(frame.eye.w);
            let jitter = (vec2<f32>(f32(code & 7u), f32(code >> 3u))-4.)*0.25/frame.viewport.xy;
            a -= vec4<f32>(jitter*a.w,0.,0.);
            b -= vec4<f32>(jitter*b.w,0.,0.);
        }
    }
    let plane_a = min(a.z, a.w - 0.00001);
    let plane_b = min(b.z, b.w - 0.00001);
    if plane_a < 0.0 && plane_b < 0.0 {
        return normal_paint(vec4<f32>(0.0, 0.0, -1.0, 1.0), vec2<f32>(0.5), vec4<f32>(0.0),
            vec3<f32>(0.0), vec3<f32>(0.0), vertex.uv1, 0u, 0u, vec4<f32>(0.0));
    }
    if plane_a < 0.0 {
        a = mix(a, b, plane_a / (plane_a - plane_b));
    }
    if plane_b < 0.0 {
        b = mix(b, a, plane_b / (plane_b - plane_a));
    }
    let delta = (b.xy / max(b.w, 0.00001) - a.xy / max(a.w, 0.00001)) * frame.viewport.xy;
    let side = vec2<f32>(-delta.y, delta.x) * inverseSqrt(max(dot(delta, delta), 0.000001));
    let radius = abs(vertex.uv.x)*0.5;
    let span = 2.*(radius+0.75);
    let along = vec2<f32>(side.y,-side.x);
    let offset = (side*sign(vertex.uv.x)-along)*span/frame.viewport.xy*a.w;
    let z = max(a.z - vertex.uv.y * a.w, 0.0);
    if vertex.raster_kind == 2u {
        let distance = length((p.xz + q.xz) * 0.5 - frame.eye.xz);
        color.a *= 1.0 - smoothstep(vertex.tint.y * 0.65, vertex.tint.y, distance);
    }
    var out = normal_paint(vec4<f32>(a.xy + offset, z, a.w), vec2<f32>(0.5), color,
        vec3<f32>(0.0), vec3<f32>(0.0), vertex.uv1, 0u, AA_WORLD, vec4<f32>(0.0));
    let scale=frame.viewport.xy*0.5;
    out.ray=vec3<f32>((a.xy+offset)*scale,0.);
    out.horizon=vec4<f32>(a.xy/a.w*scale,b.xy/b.w*scale);
    out.ground.x=radius;
    return out;
}

fn star_hash(seed: u32) -> f32 {
    var h = seed;
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    return f32((h ^ (h >> 16u)) & 0xffffffu) / 16777216.0;
}

fn sky_stars(ray: vec3<f32>, density: f32) -> vec3<f32> {
    let a = abs(ray);
    var uv = ray.xy / max(a.z, 0.00001);
    var face = select(5u, 4u, ray.z >= 0.0);
    if a.x >= a.y && a.x >= a.z {
        uv = ray.yz / a.x;
        face = select(1u, 0u, ray.x >= 0.0);
    } else if a.y >= a.z {
        uv = ray.xz / a.y;
        face = select(3u, 2u, ray.y >= 0.0);
    }
    let p = (uv * 0.5 + 0.5) * 20.0;
    let cell = floor(p);
    let seed = u32(cell.x) * 73856093u ^ u32(cell.y) * 19349663u ^ face * 83492791u;
    if star_hash(seed) > density * 0.5 { return vec3<f32>(0.0); }
    let center = vec2<f32>(star_hash(seed ^ 0xa511e9b3u), star_hash(seed ^ 0x63d83595u)) * 0.64 + 0.18;
    let d = abs(fract(p) - center);
    let radius = 0.055 + star_hash(seed ^ 0x9e3779b9u) * 0.05;
    let core = max(0.0, 1.0 - length(d) / radius);
    let bars = max(vec2<f32>(0.0), vec2<f32>(1.0) - d / (radius * 0.28));
    let arms = max(vec2<f32>(0.0), vec2<f32>(1.0) - d / (radius * 1.7));
    let brightness = max(core, 0.7 * max(bars.x * arms.y, bars.y * arms.x)) * min(ray.y * 5.0, 1.0);
    var tint = vec3<f32>(0.72, 0.86, 1.0);
    if frame.lighting.y > 0.5 {
        tint = mix(vec3<f32>(1.0, 0.88, 0.72), vec3<f32>(0.68, 0.80, 1.0), star_hash(seed ^ 0x25cc5f23u));
    }
    return tint * brightness;
}

fn shade_sky(input: Paint) -> vec4<f32> {
    if input.stars.z > 0.5 {
        let ray = normalize(input.ray);
        let u = fract(atan2(ray.z, ray.x) / 6.28318530718 + 1.0);
        let v = acos(clamp(ray.y, -1.0, 1.0)) / 3.14159265359;
        let half_texel = 0.5 / f32(textureDimensions(color_texture).y);
        return textureSampleLevel(color_texture, color_sampler, vec2<f32>(u, clamp(v, half_texel, 1.0 - half_texel)), 0.0);
    }
    return vec4<f32>(expose_scene(shade_sky_linear(input)), 1.0);
}

// A thin cloud layer evaluated only for visible sky pixels. The horizon
// fade bounds the projected frequency and removes distant subpixel noise.
fn cloud_hash(p: vec2<f32>) -> f32 {
    var h = fract(p.xyx * vec3<f32>(0.1031,0.1030,0.0973));
    h += vec3<f32>(dot(h, h.yzx + vec3<f32>(33.33)));
    return fract((h.x + h.y)*h.z);
}

fn cloud_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let t = f*f*(vec2<f32>(3.0)-2.0*f);
    return mix(mix(cloud_hash(cell),cloud_hash(cell+vec2<f32>(1.0,0.0)),t.x),
               mix(cloud_hash(cell+vec2<f32>(0.0,1.0)),cloud_hash(cell+vec2<f32>(1.0)),t.x),t.y);
}

fn cloud_layer(ray: vec3<f32>, cover: f32, alignment: f32, sky: vec3<f32>, horizon: vec3<f32>) -> vec3<f32> {
    let p = ray.xz * (1.45 / (ray.y+0.1)) + frame.light_counts.y * vec2<f32>(0.008,0.003);
    let field = 0.60*cloud_noise(p) + 0.28*cloud_noise(p*2.14) + 0.12*cloud_noise(p*4.37);
    let density = smoothstep(0.0,0.23,field+cover-0.89);
    let edge = 1.0-density;
    let forward = pow(max(0.0,alignment),8.0);
    let layer = horizon*(0.50+0.28*edge) + frame.light_color.rgb*(0.18+edge*(0.20+forward));
    return mix(sky,layer,density*smoothstep(0.02,0.21,ray.y)*min(1.0,cover*5.0));
}

/// Linear procedural or equirectangular sky radiance for the HDR scene pass.
fn shade_sky_linear(input: Paint) -> vec3<f32> {
    let ray = normalize(input.ray);
    if input.stars.z > 0.5 {
        let u = fract(atan2(ray.z, ray.x) / 6.28318530718 + 1.0);
        let v = acos(clamp(ray.y, -1.0, 1.0)) / 3.14159265359;
        let half_texel = 0.5 / f32(textureDimensions(color_texture).y);
        let sample = textureSampleLevel(color_texture, color_sampler, vec2<f32>(u, clamp(v, half_texel, 1.0 - half_texel)), 0.0);
        return srgb_to_linear(sample.rgb);
    }
    var blend = abs(ray.y);
    if input.atmosphere.x > 0.0 { blend = pow(blend, 1.0 + 2.0 * input.atmosphere.x); }
    let pole = select(input.ground.rgb, input.zenith.rgb, ray.y >= 0.0);
    var color = mix(input.horizon.rgb, pole, blend);
    if input.stars.x > 0.0 && input.stars.y > 0.0 && ray.y > 0.0 {
        color += sky_stars(ray, input.stars.x) * input.stars.y;
    }
    let alignment = dot(ray, frame.light.xyz);
    if input.atmosphere.z > 0.0 {
        let glow = clamp((alignment - input.atmosphere.w) / max(1.0 - input.atmosphere.w, 0.000001), 0.0, 1.0);
        color += frame.light_color.xyz * (glow * glow * input.atmosphere.z);
    }
    if alignment > input.atmosphere.y && input.atmosphere.y < 1.0 {
        var disk = clamp((alignment - input.atmosphere.y) / max(1.0 - input.atmosphere.y, 0.0000001), 0.0, 1.0);
        if frame.lighting.y > 0.5 { disk = smoothstep(0.0, 1.0, disk); }
        color = mix(color, frame.light_color.xyz, disk);
    }
    let moon = input.layers;
    if input.normal.y > 0.0 && moon.w < 1.0 && dot(moon.rgb, moon.rgb) > 0.0 {
        var amount = clamp((dot(ray, input.normal) - moon.w) / max(1.0 - moon.w, 0.0000001), 0.0, 1.0);
        if frame.lighting.y > 0.5 { amount = smoothstep(0.0, 1.0, amount); }
        color = mix(color, moon.rgb, amount);
    }
    if input.stars.w > 0.0 && ray.y > 0.02 {
        color = cloud_layer(ray,input.stars.w,alignment,color,input.horizon.rgb);
    }
    return color;
}

fn material_frame(n: vec3<f32>) -> mat3x3<f32> {
    let reference = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.y) > 0.9);
    let tangent = normalize(cross(reference, n));
    let bitangent = cross(n, tangent);
    return mat3x3<f32>(tangent, bitangent, n);
}

fn material_tbn(n: vec3<f32>, dp1: vec3<f32>, dp2: vec3<f32>, duv1: vec2<f32>, duv2: vec2<f32>) -> mat3x3<f32> {
    // Cotangent frame from screen-space derivatives; no vertex tangent layout
    // is required, and the same derivation is used by the CPU rasterizer.
    let determinant = duv1.x * duv2.y - duv2.x * duv1.y;
    if abs(determinant) < 0.0000001 {
        return material_frame(n);
    }
    let raw_tangent = (dp1 * duv2.y - dp2 * duv1.y) / determinant;
    let tangent = raw_tangent - n * dot(n, raw_tangent);
    if dot(tangent, tangent) < 0.000001 {
        return material_frame(n);
    }
    let t = normalize(tangent);
    let b = normalize(cross(n, t));
    return mat3x3<f32>(t, b, n);
}

fn shade_material(input: Paint) -> vec4<f32> {
    return shade_material_with_visibility(input, 1.0);
}

fn shade_material_with_visibility(input: Paint, sun_visibility: f32) -> vec4<f32> {
    let linear = shade_material_linear(input, sun_visibility);
    return vec4<f32>(linear_to_srgb(expose_scene(linear.rgb)), linear.a);
}

/// Packed highlight term for non-terrain material rows. The terrain vec4
/// carries color in xyz and a bit-packed word in w: mode in bits 0..2,
/// intensity in bits 2..18 (0..=8) and pulse speed in bits 18..32
/// (0..=16 cycles/s). Mode 1 is an emissive pulse, mode 2 a fresnel rim.
/// Mode 3 (Hull) has no expanded-backface pass in the current pipeline, so
/// it evaluates a rim term with a soft pulse instead of a second draw; see
/// the material data core. The pulse phase reads frame.light_counts.y,
/// the frame time uniform, so animation never enters the material row.
fn highlight_addition(material: Material, texture_flags: u32, n: vec3<f32>, view: vec3<f32>) -> vec3<f32> {
    if (texture_flags & 256u) != 0u {
        return vec3<f32>(0.0);
    }
    let packed = bitcast<u32>(material.terrain.w);
    let mode = packed & 3u;
    if mode == 0u {
        return vec3<f32>(0.0);
    }
    let intensity = f32((packed >> 2u) & 65535u) / 65535.0 * 8.0;
    let pulse_speed = f32(packed >> 18u) / 16383.0 * 16.0;
    let time = frame.light_counts.y;
    let color = material.terrain.xyz;
    if mode == 1u {
        let pulse = 0.5 + 0.5 * sin(time * pulse_speed * 6.2831853);
        return color * intensity * pulse;
    }
    let ndv = clamp(dot(n, view), 0.0, 1.0);
    let rim = pow(1.0 - ndv, 3.0);
    if mode == 2u {
        return color * intensity * rim;
    }
    let pulse = 0.75 + 0.25 * sin(time * pulse_speed * 6.2831853);
    return color * intensity * (rim * pulse + 0.15 * pulse);
}

/// Linear-radiance material shading for the HDR scene pass. Exposure and the
/// output transfer are applied once by the shared tonemap pass.
fn shade_material_linear(input: Paint, sun_visibility: f32) -> vec4<f32> {
    let slot_index = input.material >> 8u;
    let material = materials[input.material & 255u];
    let tiling = material.params.xy;
    let uv = input.uv * tiling;
    let ao_uv = input.uv1 * tiling;
    // Capture gradients before divergent layer weights and alpha discard.
    let dx = dpdx(input.uv);
    let dy = dpdy(input.uv);
    let world_dx = dpdx(input.world);
    let world_dy = dpdy(input.world);
    let nx = dpdx(input.normal);
    let ny = dpdy(input.normal);
    let ao_dx = dpdx(ao_uv);
    let ao_dy = dpdy(ao_uv);
    let base_sample = textureSampleGrad(color_texture, color_sampler, uv, dx * tiling, dy * tiling);
    let alpha_mode = material.params.w;
    let texture_flags = u32(material.emissive.w);
    let terrain = (input.flags & 4u) != 0u;
    var albedo = srgb_to_linear(base_sample.rgb) * input.rgba.rgb;
    var sampled_alpha = base_sample.a * input.rgba.a;
    if terrain {
        // Bounded four-layer blend. The vertex attribute carries the channel
        // weights; each channel has its own world-space repeat. A zero weight
        // sum is the marker for road ribbons and other flat surfaces that live
        // in the same chunk mesh, so they keep their authored vertex color.
        var weights = max(input.layers, vec4<f32>(0.0));
        let weight_sum = weights.x + weights.y + weights.z + weights.w;
        if weight_sum > 0.0001 {
            weights = weights / weight_sum;
            let layer_tiling = max(material.terrain, vec4<f32>(0.0001));
            var blended = vec3<f32>(0.0);
            if weights.x > 0.0 {
                blended += srgb_to_linear(textureSampleGrad(
                    terrain_layer_0, color_sampler, input.uv / layer_tiling.x,
                    dx / layer_tiling.x, dy / layer_tiling.x).rgb) * weights.x;
            }
            if weights.y > 0.0 {
                blended += srgb_to_linear(textureSampleGrad(
                    terrain_layer_1, color_sampler, input.uv / layer_tiling.y,
                    dx / layer_tiling.y, dy / layer_tiling.y).rgb) * weights.y;
            }
            if weights.z > 0.0 {
                blended += srgb_to_linear(textureSampleGrad(
                    terrain_layer_2, color_sampler, input.uv / layer_tiling.z,
                    dx / layer_tiling.z, dy / layer_tiling.z).rgb) * weights.z;
            }
            if weights.w > 0.0 {
                blended += srgb_to_linear(textureSampleGrad(
                    terrain_layer_3, color_sampler, input.uv / layer_tiling.w,
                    dx / layer_tiling.w, dy / layer_tiling.w).rgb) * weights.w;
            }
            albedo = blended;
            sampled_alpha = input.rgba.a;
        } else {
            albedo = input.rgba.rgb;
        }
    }
    if alpha_mode > 0.5 && alpha_mode < 1.5 && sampled_alpha < material.params.z {
        discard;
    }
    // Limit subpixel specular sparkle on curved geometry, even without a map.
    var normal_variance = min(0.04,0.125*(dot(nx,nx)+dot(ny,ny)));
    var tangent_normal = vec3<f32>(0.0, 0.0, 1.0);
    if (texture_flags & 2u) != 0u {
        let mapped = textureSampleGrad(normal_texture, color_sampler, uv, dx * tiling, dy * tiling).xyz * 2.0 - vec3<f32>(1.0);
        let normal_scale = material.factors.z;
        let magnitude = abs(normal_scale);
        // Filtering divergent normals shortens the vector. Widen small
        // highlights with that lost variance, using the same texture fetch.
        normal_variance += 0.18 * clamp(1.0 - dot(mapped, mapped), 0.0, 1.0) * min(magnitude * magnitude, 1.0);
        let green_sign = select(1.0, -1.0, normal_scale < 0.0);
        tangent_normal = normalize(vec3<f32>(
            mapped.x * magnitude,
            mapped.y * magnitude * green_sign,
            max(mapped.z, 0.001),
        ));
    }
    let raw_normal = input.normal;
    var n = select(vec3<f32>(0.0, 1.0, 0.0), normalize(raw_normal), dot(raw_normal, raw_normal) > 0.000001);
    let flags = input.flags;
    let two_sided = (flags & 1u) != 0u;
    let lit = (flags & 2u) == 0u;
    let view = normalize(frame.eye.xyz - input.world);
    if two_sided && dot(n, view) < 0.0 {
        n = -n;
    }
    if (texture_flags & 2u) != 0u {
        let tbn = material_tbn(n, world_dx, world_dy, dx * tiling, dy * tiling);
        n = normalize(tbn * tangent_normal);
    }
    var metallic = clamp(material.factors.x, 0.0, 1.0);
    var roughness = clamp(material.factors.y, 0.0, 1.0);
    if (texture_flags & 4u) != 0u {
        let mr = textureSampleGrad(metallic_roughness_texture, color_sampler, uv, dx * tiling, dy * tiling);
        metallic = clamp(material.factors.x * mr.b, 0.0, 1.0);
        roughness = clamp(material.factors.y * mr.g, 0.0, 1.0);
    }
    if frame.lighting.y > 0.5 && normal_variance > 0.0 {
        roughness = sqrt(min(1.0, roughness * roughness + normal_variance));
    }
    var occlusion = 1.0;
    if (texture_flags & 16u) != 0u {
        let occlusion_sample = textureSampleGrad(occlusion_texture, color_sampler, ao_uv, ao_dx, ao_dy).r;
        occlusion = 1.0 - (1.0 - occlusion_sample) * material.factors.w;
    }
    var emissive = material.emissive.rgb;
    if (texture_flags & 8u) != 0u {
        let emissive_sample = srgb_to_linear(textureSampleGrad(emissive_texture, color_sampler, uv, dx * tiling, dy * tiling).rgb);
        emissive = emissive * emissive_sample;
    }
    var color = albedo + emissive;
    var transmission_alpha = sampled_alpha;
    if lit {
        let ndl_raw = dot(n, frame.light.xyz);
        let ndl = select(max(ndl_raw, 0.0), abs(ndl_raw), two_sided);
        let half_lambert = ndl * 0.5 + 0.5;
        let direct = sun_band(half_lambert);
        let solar_weight = select(1.0 - frame.light.w, 1.0, frame.lighting.x > 0.5);
        let sky_normal = select(n.y, abs(n.y), two_sided);
        // Baked static radiance and sky visibility follow the same precedence
        // as the generic vertex path. Emissive and occlusion keep their
        // existing meaning.
        let reflection = reflect(-view, n);
        let reflect_env = abs(frame.light_counts.z) + frame.light_counts.w > 0.0;
        let baked = baked_sample(slot_index, input.uv, input.world, n,
            select(vec3<f32>(0.0),reflection,reflect_env));
        let ambient = baked_radiance(ambient_light(sky_normal), baked) * occlusion;
        let sun = frame.light_color.xyz * (direct * solar_weight * sun_visibility);
        let nv = clamp(abs(dot(n,view)),0.0001,1.0);
        let alpha = max(0.025,roughness*roughness);
        let encoded = texture_flags >> 9u;
        let dielectric = select(0.04,(f32(encoded)-1.0)*0.001,encoded != 0u);
        let f0 = mix(vec3<f32>(dielectric),albedo,metallic);
        let surface_data = Surface(view,f0,albedo*(1.0-metallic),alpha*alpha,
            select(0.0,nv,frame.lighting.y>0.5));
        let local = hero_lights(n,input.world,two_sided,surface_data) +
            clustered_lights(n,input.world,two_sided,surface_data);
        if frame.lighting.y > 0.5 {
            let lobes = surface_brdf(surface_data,select(n,-n,ndl_raw < 0.0 && two_sided),frame.light.xyz,ndl);
            let diffuse = lobes[0];
            let specular = lobes[1]*ndl;
            let irradiance = frame.light_color.xyz * solar_weight * sun_visibility;
            let lit_sun = irradiance * sun_band(ndl);
            let grazing = pow(1.0 - nv, 5.0);
            let fresnel = mix(f0, max(f0, vec3<f32>(1.0 - roughness)), grazing);
            var reflected = mix(ambient_light(reflection.y) * occlusion, ambient, roughness);
            if reflect_env {
                let sky = unpack_radiance(abs(frame.light_counts.z));
                let ground = unpack_radiance(frame.light_counts.w);
                let spread = 0.06 + roughness * 0.9;
                let env = mix(ground, sky, smoothstep(-spread, spread, reflection.y));
                var lighting = env * baked.ambient.x + baked.ambient.yzw;
                if slot_index > 0u && roughness < 0.95 {
                    lighting = probe_reflection(input.world,reflection,roughness,env,lighting);
                }
                reflected = mix(lighting * occlusion, ambient, roughness * roughness);
            }
            color = diffuse * (ambient + lit_sun) + local + irradiance * specular
                + reflected * fresnel * (1.0 - 0.65 * roughness) + emissive;
            // Optional thin glass. Retain straight-alpha scene transmission,
            // bend only the environmental lobe, and preserve authored cutouts.
            if frame.light_counts.z < 0.0 && alpha_mode > 1.5 && sampled_alpha > 0.0
                && roughness < 0.3 && metallic < 0.1 {
                let face = select(-n,n,dot(n,view) >= 0.0);
                let ray = refract(-view,face,1.0/1.5);
                var refracted = mix(unpack_radiance(frame.light_counts.w),
                    unpack_radiance(-frame.light_counts.z),smoothstep(-0.15,0.15,ray.y));
                if slot_index > 0u {
                    refracted = probe_reflection(input.world,ray,roughness,refracted,refracted*baked.ambient.x);
                } else {
                    refracted *= baked.ambient.x;
                }
                let path = 1.0 / max(0.25,abs(dot(face,ray)));
                let tint = pow(clamp(albedo,vec3<f32>(0.001),vec3<f32>(1.0)),vec3<f32>(path));
                let rim = (dielectric + (1.0-dielectric)*grazing)*smoothstep(0.0,0.1,sampled_alpha);
                let glass = 1.0 - smoothstep(0.08,0.3,roughness);
                let coverage = mix(sampled_alpha,1.0,rim);
                let surface = reflected*rim + refracted*tint*(sampled_alpha*(1.0-rim));
                color = mix(color,surface/max(coverage,0.0001)+irradiance*specular+emissive,glass);
                transmission_alpha = mix(sampled_alpha,coverage,glass);
            }
        } else {
            let diffuse = albedo * ((ambient + sun + local) * (1.0 - metallic));
            let half_sum = frame.light.xyz + view;
            let h = half_sum * inverseSqrt(max(dot(half_sum,half_sum),0.000001));
            let shininess = 4.0 + pow(1.0 - roughness, 2.0) * 124.0;
            let specular_strength = (0.04 + 0.96 * metallic) * (0.25 + 0.75 * (1.0 - roughness));
            let specular_tint = mix(vec3<f32>(1.0), albedo, metallic);
            let specular = specular_tint * (frame.light_color.xyz * solar_weight * sun_visibility) *
                (pow(max(dot(n, h), 0.0), shininess) * specular_strength);
            color = diffuse + specular + emissive;
        }
    }
    color += highlight_addition(material, texture_flags, n, view);
    let exposed = color;
    // Opaque and Mask ignore the sampled alpha after the discard test. Blend
    // keeps straight alpha and relies on the transparent pipeline state.
    let out_alpha = select(1.0, transmission_alpha, alpha_mode > 1.5);
    return vec4<f32>(exposed, out_alpha);
}

@fragment
fn paint(input: Paint) -> @location(0) vec4<f32> {
    if input.flags == AA_TRIANGLE {return arrow_color(input);}
    if input.flags == AA_WORLD {
        return vec4<f32>(linear_to_srgb(input.rgba.rgb),input.rgba.a*world_coverage(input));
    }
    if input.flags == AA_PANEL || input.flags == AA_STROKE {
        return analytic_color(input,textureSample(color_texture,color_sampler,input.uv)*input.rgba);
    }
    if input.zenith.a > 0.5 { return shade_sky(input); }
    if (input.material & 255u) > 0u { return shade_material(input); }
    return textureSample(color_texture, color_sampler, input.uv) * input.rgba;
}

/// Linear-radiance fragment output for the HDR scene target. Generic textured
/// scene content is authored display-referred, so it is decoded to linear
/// before the shared tonemap re-encodes it exactly once.
@fragment
fn paint_linear(input: Paint) -> @location(0) vec4<f32> {
    if input.flags == AA_TRIANGLE {return arrow_color(input);}
    if input.flags == AA_WORLD {
        return vec4<f32>(input.rgba.rgb,input.rgba.a*world_coverage(input));
    }
    if input.flags == AA_PANEL || input.flags == AA_STROKE {
        return analytic_color(input,textureSample(color_texture,color_sampler,input.uv)*input.rgba);
    }
    if input.zenith.a > 0.5 {
        return vec4<f32>(shade_sky_linear(input), 1.0);
    }
    if (input.material & 255u) > 0u {
        return shade_material_linear(input, 1.0);
    }
    let sample = textureSample(color_texture, color_sampler, input.uv);
    return vec4<f32>(srgb_to_linear(sample.rgb) * input.rgba.rgb, sample.a * input.rgba.a);
}
