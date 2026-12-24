// One independent visibility query per invocation. The CPU supplies the same
// low-discrepancy directions to the software and accelerated paths.
@group(0) @binding(0) var world: acceleration_structure;
@group(0) @binding(1) var<storage,read> rays: array<vec4<f32>>;
@group(0) @binding(2) var<storage,read_write> visible: array<u32>;

@compute @workgroup_size(64)
fn probe(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    let origin = rays[2u*i];
    if origin.w < 0.5 { return; }
    let direction = rays[2u*i+1u].xyz;
    var hit: ray_query;
    rayQueryInitialize(&hit, world, RayDesc(5u, 255u, 0.0001, 1.0e30, origin.xyz, direction));
    while rayQueryProceed(&hit) {}
    visible[i] = select(0u, 1u, rayQueryGetCommittedIntersection(&hit).kind == 0u);
}
