// Matches RasterUniforms: mat4 view_projection, six vec4 controls, 64
// local-light vec4 slots, the light-count vec4 and the two cluster rows
// (1232 bytes, 16-aligned). Local-shadow records travel in their own storage
// buffer so a selection change never resizes the uniform.
const CAMERA_BYTES = 1232;
// Local-shadow record table: header plus four 8-vec4 light records.
const LOCAL_SHADOW_BYTES = 33 * 16;
// Four vec4 per material: factors, params, emissive and terrain tiling.
const MATERIAL_BYTES = 256 * 64;
// Cluster tables bounded by the frame contract: 112 lights x four vec4,
// 13824 cells x one u32 count, and 13824 cells x 12 u32 indices.
const CLUSTER_LIGHT_BYTES = 112 * 64;
const CLUSTER_COUNT_BYTES = 13824 * 4;
const CLUSTER_INDEX_BYTES = 13824 * 12 * 4;
// Baked contract: 256 slots x 80 bytes, two volumes x 32768 records x 64 bytes.
const BAKED_SLOT_BYTES = 256 * 80;
const BAKED_PROBE_BYTES = 2 * 32768 * 64;
const BAKED_PAGE_SIDE = 1024;
// Pipeline, texture group, first, count, first instance, instances, indexed, scene.
const DRAW_WORDS = 8;
const DEPTH = "depth32float";
const HDR_FORMAT = "rgba16float";
// Scene pipeline index mapping for the HDR target. Overlay (2) uses the
// scene-group linear paint variant; the final overlay pass keeps index 2.
const HDR_PIPELINES = Object.freeze([6, 7, 11, 8, 9, 10]);
const TEXTURE_SLOTS = 5;

const VERTEX_LAYOUT = Object.freeze([
  {
    arrayStride: 72,
    attributes: [
      { shaderLocation: 0, offset: 0, format: "float32x3" },
      { shaderLocation: 1, offset: 12, format: "float32x2" },
      { shaderLocation: 2, offset: 20, format: "float32x4" },
      { shaderLocation: 8, offset: 36, format: "float32x3" },
      { shaderLocation: 10, offset: 48, format: "float32x2" },
      // Bounded terrain layer weights. Non-terrain vertices carry zero.
      { shaderLocation: 11, offset: 56, format: "float32x4" },
    ],
  },
  {
    arrayStride: 84,
    stepMode: "instance",
    attributes: [
      ...Array.from({ length: 5 }, (_, index) => ({
        shaderLocation: 3 + index, offset: index * 16, format: "float32x4",
      })),
      { shaderLocation: 9, offset: 80, format: "uint32" },
    ],
  },
]);

const BLEND = {
  color: { srcFactor: "src-alpha", dstFactor: "one-minus-src-alpha" },
  alpha: { srcFactor: "one", dstFactor: "one-minus-src-alpha" },
};

// Keeps the scene rectangle inside the live attachment if a resize lands
// between configure and draw.
const clampRect = (rect, full) => {
  const x = Math.max(0, Math.min(rect[0], full[2] - 1));
  const y = Math.max(0, Math.min(rect[1], full[3] - 1));
  return [x, y, Math.max(1, Math.min(rect[2], full[2] - x)),
    Math.max(1, Math.min(rect[3], full[3] - y))];
};

export async function openGpu(canvas, source, tonemapSource) {
  if (!navigator.gpu) throw new Error("WebGPU is unavailable in this browser context");
  const adapter = await navigator.gpu.requestAdapter({ powerPreference: "low-power" });
  if (!adapter) throw new Error("No browser graphics adapter");
  const device = await adapter.requestDevice();
  const context = canvas.getContext("webgpu");
  if (!context) throw new Error("Could not open a WebGPU canvas");
  const format = navigator.gpu.getPreferredCanvasFormat();
  const shader = device.createShaderModule({ code: source });
  const tonemapModule = device.createShaderModule({ code: tonemapSource });
  // Must match draw.wgsl's group 0. Bindings 1,3,4,5,6 are the five material
  // texture slots; binding 2 is the shared sampler, 7 the material table and
  // 8/9/10 the read-only cluster tables.
  const bindings = device.createBindGroupLayout({ entries: [
    { binding: 0, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, buffer: { type: "uniform" } },
    { binding: 1, visibility: GPUShaderStage.FRAGMENT, texture: { sampleType: "float" } },
    { binding: 2, visibility: GPUShaderStage.FRAGMENT, sampler: { type: "filtering" } },
    { binding: 3, visibility: GPUShaderStage.FRAGMENT, texture: { sampleType: "float" } },
    { binding: 4, visibility: GPUShaderStage.FRAGMENT, texture: { sampleType: "float" } },
    { binding: 5, visibility: GPUShaderStage.FRAGMENT, texture: { sampleType: "float" } },
    { binding: 6, visibility: GPUShaderStage.FRAGMENT, texture: { sampleType: "float" } },
    { binding: 7, visibility: GPUShaderStage.FRAGMENT, buffer: { type: "uniform" } },
    { binding: 8, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, buffer: { type: "read-only-storage" } },
    { binding: 9, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, buffer: { type: "read-only-storage" } },
    { binding: 10, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, buffer: { type: "read-only-storage" } },
    // Fixed baked-lightmap slots: radiance/visibility t11..t18, slot table
    // t19 and probe records t20. Unused slots hold a one-texel dummy.
    ...Array.from({ length: 8 }, (_, index) => ({
      binding: 11 + index,
      visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT,
      texture: { sampleType: "float" },
    })),
    { binding: 19, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, buffer: { type: "read-only-storage" } },
    { binding: 20, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, buffer: { type: "read-only-storage" } },
    // Bounded terrain layer base colors. A packet without terrain binds the
    // implicit white texture, so every slot is always bound.
    ...Array.from({ length: 4 }, (_, index) => ({
      binding: 21 + index,
      visibility: GPUShaderStage.FRAGMENT,
      texture: { sampleType: "float" },
    })),
    // Bounded local spot-shadow atlas and record table. The browser executor
    // has no depth-render pass, so it binds a one-texel depth dummy and a zero
    // header: the shader never fetches beyond the count gate.
    { binding: 25, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, texture: { sampleType: "depth" } },
    { binding: 26, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, buffer: { type: "read-only-storage" } },
  ] });
  const layout = device.createPipelineLayout({ bindGroupLayouts: [bindings] });
  const makePipeline = (module, vertexEntry, fragmentEntry, writeDepth, cullMode, depthCompare, targetFormat) => device.createRenderPipelineAsync({
    layout,
    vertex: { module, entryPoint: vertexEntry, buffers: VERTEX_LAYOUT },
    fragment: { module, entryPoint: fragmentEntry, targets: [{ format: targetFormat, blend: BLEND }] },
    primitive: { frontFace: "ccw", cullMode },
    depthStencil: { format: DEPTH, depthWriteEnabled: writeDepth, depthCompare },
  });
  // Keep this order in sync with the pipeline index in backends/webgpu.rs.
  const scene = await makePipeline(shader, "scene", "paint", true, "back", "less-equal", format);
  const sceneTwoSided = await makePipeline(shader, "scene", "paint", true, "none", "less-equal", format);
  const overlay = await makePipeline(shader, "overlay", "paint", false, "none", "always", format);
  const readDepth = await makePipeline(shader, "scene", "paint", false, "none", "less-equal", format);
  const sceneTransparent = await makePipeline(shader, "scene", "paint", false, "back", "less-equal", format);
  const sceneTransparentTwoSided = await makePipeline(shader, "scene", "paint", false, "none", "less-equal", format);
  const hdrScene = await makePipeline(shader, "scene_linear", "paint_linear", true, "back", "less-equal", HDR_FORMAT);
  const hdrSceneTwoSided = await makePipeline(shader, "scene_linear", "paint_linear", true, "none", "less-equal", HDR_FORMAT);
  const hdrReadDepth = await makePipeline(shader, "scene_linear", "paint_linear", false, "none", "less-equal", HDR_FORMAT);
  const hdrSceneTransparent = await makePipeline(shader, "scene_linear", "paint_linear", false, "back", "less-equal", HDR_FORMAT);
  const hdrSceneTransparentTwoSided = await makePipeline(shader, "scene_linear", "paint_linear", false, "none", "less-equal", HDR_FORMAT);
  const hdrSceneOverlay = await makePipeline(shader, "overlay", "paint_linear", false, "none", "always", HDR_FORMAT);
  const tonemap = await device.createRenderPipelineAsync({
    layout: device.createPipelineLayout({ bindGroupLayouts: [device.createBindGroupLayout({ entries: [
      { binding: 0, visibility: GPUShaderStage.FRAGMENT, buffer: { type: "uniform" } },
      { binding: 1, visibility: GPUShaderStage.FRAGMENT, texture: { sampleType: "float" } },
    ] })] }),
    vertex: { module: tonemapModule, entryPoint: "vs_main" },
    fragment: { module: tonemapModule, entryPoint: "fs_main", targets: [{ format }] },
    primitive: { topology: "triangle-list" },
  });
  const info = adapter.info;
  return new BrowserGpu(canvas, context, format, device, bindings, [
    scene, sceneTwoSided, overlay, readDepth, sceneTransparent, sceneTransparentTwoSided,
    hdrScene, hdrSceneTwoSided, hdrReadDepth, hdrSceneTransparent,
    hdrSceneTransparentTwoSided, hdrSceneOverlay,
  ], tonemap, tonemapModule, info);
}

class BrowserGpu {
  constructor(canvas, context, format, device, bindings, pipelines, tonemapPipeline, tonemapModule, info) {
    this.canvas = canvas;
    this.context = context;
    this.format = format;
    this.device = device;
    this.bindings = bindings;
    this.pipelines = pipelines;
    this.tonemapPipeline = tonemapPipeline;
    this.tonemapModule = tonemapModule;
    this.maxTexture = device.limits.maxTextureDimension2D;
    this.maxBuffer = device.limits.maxBufferSize;
    this.adapterName = info?.description || info?.device || info?.vendor || "WebGPU";
    this.hardware = info ? !info.isFallbackAdapter : false;
    this.lost = false;
    this.error = null;
    this.hdr = false;
    this.camera = device.createBuffer({ size: CAMERA_BYTES, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
    this.tonemapParams = device.createBuffer({ size: 16, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
    this.tonemapLayout = this.tonemapPipeline ? this.tonemapPipeline.getBindGroupLayout(0) : null;
    // Read-only cluster tables. They always exist, even when a frame carries
    // cluster_count = 0, so the shader never references an unbound resource.
    const storage = GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST;
    this.clusters = {
      lights: device.createBuffer({ size: CLUSTER_LIGHT_BYTES, usage: storage }),
      counts: device.createBuffer({ size: CLUSTER_COUNT_BYTES, usage: storage }),
      indices: device.createBuffer({ size: CLUSTER_INDEX_BYTES, usage: storage }),
    };
    const bakedDummy = device.createTexture({
      size: [1, 1], format: "rgba8unorm",
      usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST,
    });
    this.baked = {
      revision: -1,
      dummy: bakedDummy,
      radiance: [bakedDummy, bakedDummy, bakedDummy, bakedDummy],
      visibility: [bakedDummy, bakedDummy, bakedDummy, bakedDummy],
      slots: device.createBuffer({ size: BAKED_SLOT_BYTES, usage: storage, mappedAtCreation: true }),
      probes: device.createBuffer({ size: BAKED_PROBE_BYTES, usage: storage, mappedAtCreation: true }),
    };
    new Uint8Array(this.baked.slots.getMappedRange()).fill(0);
    this.baked.slots.unmap();
    new Uint8Array(this.baked.probes.getMappedRange()).fill(0);
    this.baked.probes.unmap();
    this.sampler = device.createSampler({ minFilter: "linear", magFilter: "linear", addressModeU: "repeat", addressModeV: "repeat", mipmapFilter: "linear" });
    // WebGPU has no shadow pass in this executor; the documented zero path
    // still binds a valid depth image and a zeroed record table.
    const localShadowAtlas = device.createTexture({
      size: [1, 1], format: "depth32float",
      usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST,
    });
    this.localShadow = {
      atlas: localShadowAtlas,
      records: device.createBuffer({ size: LOCAL_SHADOW_BYTES, usage: storage, mappedAtCreation: true }),
    };
    new Uint8Array(this.localShadow.records.getMappedRange()).fill(0);
    this.localShadow.records.unmap();
    context.configure({ device, format, alphaMode: "opaque" });
    device.lost.then(() => { this.lost = true; });
    device.addEventListener("uncapturederror", (event) => { this.error = event.error; });
  }

  get lossSignal() { return this.device.lost; }

  configure(width, height, hdr) {
    this.canvas.width = width;
    this.canvas.height = height;
    this.depth?.destroy();
    this.depth = this.device.createTexture({ size: [width, height], format: DEPTH, usage: GPUTextureUsage.RENDER_ATTACHMENT });
    this.depthView = this.depth.createView();
    this.hdrTarget?.destroy();
    this.hdr = Boolean(hdr);
    this.hdrTarget = this.hdr
      ? this.device.createTexture({
        size: [width, height],
        format: HDR_FORMAT,
        usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING,
      })
      : null;
    this.hdrView = this.hdrTarget ? this.hdrTarget.createView() : null;
    this.tonemapGroup = null;
  }

  uploadGeometry(vertices, instances, indices, draws, groups, materials, terrainLayers) {
    const allocate = (input, usage) => {
      const buffer = this.device.createBuffer({ size: input.byteLength,
        usage, mappedAtCreation: true });
      new Uint8Array(buffer.getMappedRange()).set(input);
      buffer.unmap();
      return buffer;
    };
    const stream = GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST;
    const resident = new BrowserResident(allocate(vertices, stream), allocate(instances, stream),
      indices.length ? allocate(indices, GPUBufferUsage.INDEX) : null, draws.slice(),
      groups.slice(), (terrainLayers ?? [0, 0, 0, 0]).slice());
    const materialBytes = materials.byteLength === MATERIAL_BYTES ? materials : new Uint8Array(MATERIAL_BYTES);
    resident.materials = this.device.createBuffer({ size: MATERIAL_BYTES,
      usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST, mappedAtCreation: true });
    new Uint8Array(resident.materials.getMappedRange()).set(materialBytes);
    resident.materials.unmap();
    return resident;
  }

  uploadTexture(resident, width, height, rgba) {
    const texture = this.device.createTexture({ size: [width, height], format: "rgba8unorm",
      usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST });
    resident.textures.push(texture);
    this.device.queue.writeTexture({ texture }, rgba, { bytesPerRow: width * 4 }, [width, height]);
  }

  patchBuffer(resident, instances, offset, bytes) {
    if (this.error) throw this.error;
    this.device.queue.writeBuffer(instances ? resident.instances : resident.vertices, offset, bytes);
  }

  patchIndices(resident, offset, bytes) {
    if (this.error) throw this.error;
    if (!resident.indices) throw new Error("the resident has no index stream");
    this.device.queue.writeBuffer(resident.indices, offset, bytes);
  }

  uploadBaked(mask, slots, probes, pages, revision) {
    if (this.error) throw this.error;
    const baked = this.baked;
    this.device.queue.writeBuffer(baked.slots, 0, slots);
    this.device.queue.writeBuffer(baked.probes, 0, probes);
    let offset = 0;
    const upload = (slot, target, flag) => {
      if ((mask & (1 << flag)) === 0) return;
      const size = BAKED_PAGE_SIDE * BAKED_PAGE_SIDE * 4;
      const bytes = pages.subarray(offset, offset + size);
      offset += size;
      let texture = target[slot];
      if (texture === baked.dummy) {
        texture = this.device.createTexture({
          size: [BAKED_PAGE_SIDE, BAKED_PAGE_SIDE], format: "rgba8unorm",
          usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST,
        });
        target[slot] = texture;
      }
      this.device.queue.writeTexture({ texture }, bytes,
        { bytesPerRow: BAKED_PAGE_SIDE * 4 }, [BAKED_PAGE_SIDE, BAKED_PAGE_SIDE]);
    };
    for (let slot = 0; slot < 4; slot += 1) {
      upload(slot, baked.radiance, slot * 2);
      upload(slot, baked.visibility, slot * 2 + 1);
    }
    baked.revision = revision;
  }

  patchTexture(resident, index, origin, size, rgba) {
    if (this.error) throw this.error;
    this.device.queue.writeTexture(
      { texture: resident.textures[index], origin: Array.from(origin) },
      rgba, { bytesPerRow: size[0] * 4 }, Array.from(size),
    );
  }

  draw(resident, view, clear, viewport, clusterLights, clusterCounts, clusterIndices, tonemap) {
    if (this.error) throw this.error;
    if (view.length) this.device.queue.writeBuffer(this.camera, 0, view);
    if (tonemap.length >= 2) this.device.queue.writeBuffer(this.tonemapParams, 0, tonemap);
    if (clusterLights.byteLength) this.device.queue.writeBuffer(this.clusters.lights, 0, clusterLights);
    if (clusterCounts.byteLength) this.device.queue.writeBuffer(this.clusters.counts, 0, clusterCounts);
    if (clusterIndices.byteLength) this.device.queue.writeBuffer(this.clusters.indices, 0, clusterIndices);
    resident.buildGroups(this.device, this.bindings, this.camera, this.sampler, this.clusters, this.baked, this.localShadow);
    const command = this.device.createCommandEncoder();
    const target = this.context.getCurrentTexture();
    const full = [0, 0, target.width, target.height];
    const scene = clampRect(viewport, full);
    const hdr = this.hdr && this.hdrView && this.tonemapPipeline;
    let sceneEnd = resident.draws.length;
    for (let index = 0; index < resident.draws.length; index += DRAW_WORDS) {
      if (resident.draws[index + 7] === 0) { sceneEnd = index; break; }
    }
    const record = (render, start, end, hdrScene) => {
      render.setVertexBuffer(0, resident.vertices);
      render.setVertexBuffer(1, resident.instances);
      if (resident.indices) render.setIndexBuffer(resident.indices, "uint32");
      let lastPipeline = -1;
      let lastGroup = -1;
      let lastScene = null;
      for (let index = start; index < end; index += DRAW_WORDS) {
        let pipeline = resident.draws[index];
        const group = resident.draws[index + 1];
        const sceneGroup = resident.draws[index + 7] !== 0;
        if (hdrScene && sceneGroup) {
          pipeline = HDR_PIPELINES[pipeline] ?? pipeline;
        }
        if (pipeline !== lastPipeline || sceneGroup !== lastScene) {
          render.setPipeline(this.pipelines[pipeline]);
          // SceneNoDepth shares the overlay pipeline, so the group flag decides
          // the rectangle: canvas scene vs full-target editor chrome.
          const rect = sceneGroup ? scene : full;
          render.setViewport(rect[0], rect[1], rect[2], rect[3], 0, 1);
          render.setScissorRect(rect[0], rect[1], rect[2], rect[3]);
          lastPipeline = pipeline;
          lastScene = sceneGroup;
        }
        if (group !== lastGroup) { render.setBindGroup(0, resident.groups[Math.min(group, resident.groups.length - 1)]); lastGroup = group; }
        const count = resident.draws[index + 3];
        const instances = resident.draws[index + 5];
        const first = resident.draws[index + 2];
        const firstInstance = resident.draws[index + 4];
        if (resident.draws[index + 6]) render.drawIndexed(count, instances, first, 0, firstInstance);
        else render.draw(count, instances, first, firstInstance);
      }
    };
    if (hdr) {
      // Scene pass: linear radiance into the float target.
      const scenePass = command.beginRenderPass({
        colorAttachments: [{ view: this.hdrView, clearValue: Array.from(clear), loadOp: "clear", storeOp: "store" }],
        depthStencilAttachment: { view: this.depthView, depthClearValue: 1, depthLoadOp: "clear", depthStoreOp: "store" },
      });
      record(scenePass, 0, sceneEnd, true);
      scenePass.end();
      if (!this.tonemapGroup) {
        this.tonemapGroup = this.device.createBindGroup({
          layout: this.tonemapLayout,
          entries: [
            { binding: 0, resource: { buffer: this.tonemapParams } },
            { binding: 1, resource: this.hdrView },
          ],
        });
      }
      // One tonemap pass: exposure and the legacy shoulder are applied once.
      const tonemapPass = command.beginRenderPass({
        colorAttachments: [{ view: target.createView(), clearValue: Array.from(clear), loadOp: "clear", storeOp: "store" }],
      });
      tonemapPass.setPipeline(this.tonemapPipeline);
      tonemapPass.setBindGroup(0, this.tonemapGroup);
      tonemapPass.draw(3, 1, 0, 0);
      tonemapPass.end();
      // Overlays stay display-referred, loading the tonemapped scene.
      const overlayPass = command.beginRenderPass({
        colorAttachments: [{ view: target.createView(), loadOp: "load", storeOp: "store" }],
        depthStencilAttachment: { view: this.depthView, depthLoadOp: "load", depthStoreOp: "discard" },
      });
      record(overlayPass, sceneEnd, resident.draws.length, false);
      overlayPass.end();
    } else {
      const render = command.beginRenderPass({
        colorAttachments: [{ view: target.createView(), clearValue: Array.from(clear), loadOp: "clear", storeOp: "store" }],
        depthStencilAttachment: { view: this.depthView, depthClearValue: 1, depthLoadOp: "clear", depthStoreOp: "discard" },
      });
      record(render, 0, resident.draws.length, false);
      render.end();
    }
    this.device.queue.submit([command.finish()]);
  }

  async waitAsync() {
    await this.device.queue.onSubmittedWorkDone();
    if (this.error) throw this.error;
    if (this.lost) throw new Error("WebGPU device lost");
  }

  closeDevice() {
    this.depth?.destroy();
    this.hdrTarget?.destroy();
    this.camera.destroy();
    this.tonemapParams.destroy();
    this.clusters.lights.destroy();
    this.clusters.counts.destroy();
    this.clusters.indices.destroy();
    this.localShadow?.records.destroy();
    this.localShadow?.atlas.destroy();
    this.baked.slots.destroy();
    this.baked.probes.destroy();
    this.baked.radiance.forEach((texture) => { if (texture !== this.baked.dummy) texture.destroy(); });
    this.baked.visibility.forEach((texture) => { if (texture !== this.baked.dummy) texture.destroy(); });
    this.baked.dummy.destroy();
    this.context.unconfigure();
    this.device.destroy();
  }
}

class BrowserResident {
  constructor(vertices, instances, indices, draws, groups, terrainLayers) {
    this.vertices = vertices;
    this.instances = instances;
    this.indices = indices;
    this.draws = draws;
    this.groupTextures = groups;
    this.terrainLayers = terrainLayers;
    this.materials = null;
    this.textures = [];
    this.groups = [];
  }

  buildGroups(device, layout, camera, sampler, clusters, baked, localShadow) {
    if (!this.materials) return;
    if (this.groups.length && this.bakedRevision === baked.revision) return;
    this.groups = [];
    this.bakedRevision = baked.revision;
    const count = Math.max(1, Math.floor(this.groupTextures.length / TEXTURE_SLOTS));
    for (let group = 0; group < count; group += 1) {
      const slot = (offset) => {
        const texture = this.groupTextures[group * TEXTURE_SLOTS + offset] ?? 0;
        return this.textures[Math.min(texture, this.textures.length - 1)].createView();
      };
      this.groups.push(device.createBindGroup({ layout, entries: [
        { binding: 0, resource: { buffer: camera } },
        { binding: 1, resource: slot(0) },
        { binding: 2, resource: sampler },
        { binding: 3, resource: slot(1) },
        { binding: 4, resource: slot(2) },
        { binding: 5, resource: slot(3) },
        { binding: 6, resource: slot(4) },
        { binding: 7, resource: { buffer: this.materials } },
        { binding: 8, resource: { buffer: clusters.lights } },
        { binding: 9, resource: { buffer: clusters.counts } },
        { binding: 10, resource: { buffer: clusters.indices } },
        ...Array.from({ length: 4 }, (_, slot) => ([
          { binding: 11 + slot * 2, resource: baked.radiance[slot].createView() },
          { binding: 12 + slot * 2, resource: baked.visibility[slot].createView() },
        ])).flat(),
        { binding: 19, resource: { buffer: baked.slots } },
        { binding: 20, resource: { buffer: baked.probes } },
        ...this.terrainLayers.map((texture, slot) => ({
          binding: 21 + slot,
          resource: this.textures[
            Math.min(texture ?? 0, this.textures.length - 1)
          ].createView(),
        })),
        { binding: 25, resource: localShadow.atlas.createView() },
        { binding: 26, resource: { buffer: localShadow.records } },
      ] }));
    }
  }

  destroy() {
    this.vertices.destroy();
    this.instances.destroy();
    this.indices?.destroy();
    this.materials?.destroy();
    this.textures.forEach((texture) => texture.destroy());
  }
}
