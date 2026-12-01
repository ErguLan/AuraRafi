mod pipeline;
mod window;

use std::ptr;

use metal::*;
use objc::rc::autoreleasepool;

use crate::{
    device::ViewportRect,
    product::{
        ClusterLights, CLUSTER_LIGHT_VECS, MAX_CLUSTER_CELLS, MAX_CLUSTER_LIGHTS,
        MAX_CLUSTER_LIGHTS_PER_CELL,
    },
    product::{
        BakedLighting, BAKED_PAGE_DIMENSION, BAKED_PROBE_VECS, BAKED_SLOT_TABLE_BYTES,
        MAX_BAKED_PAGES, MAX_BAKED_PROBE_RECORDS, MAX_BAKED_PROBE_VOLUMES,
    },
    AdapterInfo, Backend, Batch, DrawMode, Error, Frame, FrameMetrics, FramePlan, Instance, Output,
    ResourcePatch, Result, Vertex, Workload, LOCAL_SHADOW_RECORD_VECS,
};

use pipeline::Pipelines;

const COLOR: MTLPixelFormat = MTLPixelFormat::RGBA8Unorm;
const DEPTH: MTLPixelFormat = MTLPixelFormat::Depth32Float;
const CAMERA_SLOT: u8 = 2;
const CLUSTER_SLOT: u8 = 3;
const BLIT_ROW_ALIGNMENT: usize = 256;
const ORIGIN: MTLOrigin = MTLOrigin { x: 0, y: 0, z: 0 };
const CLUSTER_LIGHT_BYTES: u64 =
    (MAX_CLUSTER_LIGHTS * CLUSTER_LIGHT_VECS * std::mem::size_of::<f32>()) as u64;
const CLUSTER_COUNT_BYTES: u64 = (MAX_CLUSTER_CELLS * std::mem::size_of::<u32>()) as u64;
const CLUSTER_INDEX_BYTES: u64 =
    (MAX_CLUSTER_CELLS * MAX_CLUSTER_LIGHTS_PER_CELL * std::mem::size_of::<u32>()) as u64;

pub struct Metal {
    device: metal::Device,
    queue: CommandQueue,
    pipelines: Pipelines,
    sampler: SamplerState,
    pending: Option<CommandBuffer>,
    target: Option<Target>,
    window: Option<window::WindowLayer>,
    info: AdapterInfo,
    clusters: ClusterBuffers,
    baked: BakedState,
    /// Documented zero path: Metal has no shadow pass, so the shader binding
    /// gets a one-texel depth dummy and a zeroed record table.
    local_shadow_atlas: Texture,
    local_shadow_records: Buffer,
}

const BAKED_PROBE_STRIDE: usize =
    MAX_BAKED_PROBE_RECORDS * BAKED_PROBE_VECS * std::mem::size_of::<[f32; 4]>();
const BAKED_PROBE_BYTES: u64 =
    (MAX_BAKED_PROBE_VOLUMES * BAKED_PROBE_STRIDE) as u64;

struct BakedPageSlot {
    texture: Texture,
    hash: u64,
}

struct BakedState {
    dummy: Texture,
    radiance: Vec<Option<BakedPageSlot>>,
    visibility: Vec<Option<BakedPageSlot>>,
    slots: Buffer,
    probes: Buffer,
    revision: u64,
    bytes: u64,
}

impl BakedState {
    fn new(device: &DeviceRef) -> Self {
        let dummy = texture(device, [1, 1], COLOR, MTLTextureUsage::ShaderRead);
        let slots = device.new_buffer(
            BAKED_SLOT_TABLE_BYTES,
            MTLResourceOptions::StorageModeShared,
        );
        let probes = device.new_buffer(
            BAKED_PROBE_BYTES.max(16),
            MTLResourceOptions::StorageModeShared,
        );
        let _ = write_buffer(
            &slots,
            0,
            &vec![0u8; BAKED_SLOT_TABLE_BYTES as usize],
        );
        let _ = write_buffer(
            &probes,
            0,
            &vec![0u8; BAKED_PROBE_BYTES.max(16) as usize],
        );
        Self {
            dummy,
            radiance: (0..MAX_BAKED_PAGES).map(|_| None).collect(),
            visibility: (0..MAX_BAKED_PAGES).map(|_| None).collect(),
            slots,
            probes,
            revision: u64::MAX,
            bytes: 0,
        }
    }
}

/// Shared-storage read-only tables the scene shader addresses as storage. The
/// allocations are fixed at the contract bounds and frames overwrite the used
/// prefix.
struct ClusterBuffers {
    lights: Buffer,
    counts: Buffer,
    indices: Buffer,
}

fn write_cluster_tables(target: &ClusterBuffers, clusters: &ClusterLights) -> Result<u64> {
    let mut uploaded = 0u64;
    for (bytes, destination) in [
        (clusters.light_bytes(), &target.lights),
        (clusters.count_bytes(), &target.counts),
        (clusters.index_bytes(), &target.indices),
    ] {
        if bytes.is_empty() {
            continue;
        }
        write_buffer(destination, 0, bytes)?;
        uploaded = uploaded.saturating_add(bytes.len() as u64);
    }
    Ok(uploaded)
}

pub struct Resident {
    vertices: Buffer,
    instances: Buffer,
    indices: Option<Buffer>,
    textures: Vec<Texture>,
    material_buffer: Buffer,
    texture_groups: Vec<[u32; 5]>,
    /// Fixed terrain layer texture indices in the resident texture list.
    terrain_layers: [u32; 4],
    batches: Vec<Batch>,
}
struct Target {
    color: Option<Texture>,
    hdr: Option<Texture>,
    depth: Texture,
    extent: [u32; 2],
}

impl Metal {
    pub fn headless() -> Result<Self> {
        Self::open(None)
    }

    /// # Safety
    /// The AppKit or UIKit view must remain valid until the device drops. Use
    /// the owning UI thread to create, use and drop a windowed device.
    pub unsafe fn window(handle: raw_window_handle::RawWindowHandle) -> Result<Self> {
        Self::open(Some(handle))
    }

    fn open(handle: Option<raw_window_handle::RawWindowHandle>) -> Result<Self> {
        autoreleasepool(|| {
            #[cfg(target_os = "macos")]
            let device = metal::Device::all()
                .into_iter()
                .min_by_key(|device| !device.is_low_power());
            #[cfg(not(target_os = "macos"))]
            let device = metal::Device::system_default();
            let device = device.ok_or_else(|| Error::Backend("no Metal adapter".into()))?;
            let max_texture = if cfg!(target_os = "macos") {
                16_384
            } else {
                8192
            };
            let info = AdapterInfo {
                backend: "Metal",
                name: device.name().into(),
                driver: String::new(),
                hardware: true,
                max_texture,
                max_buffer: device.max_buffer_length(),
                gpu_timestamps: false,
            };
            let queue = device.new_command_queue();
            let format = if handle.is_some() {
                window::FORMAT
            } else {
                COLOR
            };
            let pipelines = Pipelines::new(&device, format)?;
            let window = handle
                .map(|handle| unsafe { window::WindowLayer::attach(handle, &device) })
                .transpose()?;
            let desc = SamplerDescriptor::new();
            desc.set_address_mode_s(MTLSamplerAddressMode::Repeat);
            desc.set_address_mode_t(MTLSamplerAddressMode::Repeat);
            desc.set_min_filter(MTLSamplerMinMagFilter::Linear);
            desc.set_mag_filter(MTLSamplerMinMagFilter::Linear);
            let sampler = device.new_sampler(&desc);
            let clusters = ClusterBuffers {
                lights: device.new_buffer(
                    CLUSTER_LIGHT_BYTES,
                    MTLResourceOptions::StorageModeShared,
                ),
                counts: device.new_buffer(
                    CLUSTER_COUNT_BYTES,
                    MTLResourceOptions::StorageModeShared,
                ),
                indices: device.new_buffer(
                    CLUSTER_INDEX_BYTES,
                    MTLResourceOptions::StorageModeShared,
                ),
            };
            let baked = BakedState::new(&device);
            let local_shadow_atlas = texture(
                &device,
                [1, 1],
                DEPTH,
                MTLTextureUsage::ShaderRead,
            );
            let local_shadow_records = device.new_buffer(
                (LOCAL_SHADOW_RECORD_VECS * std::mem::size_of::<[f32; 4]>()) as u64,
                MTLResourceOptions::StorageModeShared,
            );
            let _ = write_buffer(
                &local_shadow_records,
                0,
                &vec![0u8; LOCAL_SHADOW_RECORD_VECS * std::mem::size_of::<[f32; 4]>()],
            );
            Ok(Self {
                device,
                queue,
                pipelines,
                sampler,
                pending: None,
                target: None,
                window,
                info,
                clusters,
                baked,
                local_shadow_atlas,
                local_shadow_records,
            })
        })
    }
}

impl Backend for Metal {
    type Resident = Resident;
    fn info(&self) -> &AdapterInfo {
        &self.info
    }

    fn supports_frame_instance_patches(&self) -> bool {
        true
    }

    fn supports_frame_mesh_patches(&self) -> bool {
        true
    }

    fn supports_hdr_output(&self) -> bool {
        true
    }

    fn supports_baked_lighting(&self) -> bool {
        true
    }

    fn baked_bytes(&self) -> u64 {
        self.baked.bytes
    }

    fn upload_baked(&mut self, payload: &BakedLighting) -> Result<()> {
        if self.baked.revision == payload.revision {
            return Ok(());
        }
        self.wait()?;
        write_buffer(
            &self.baked.slots,
            0,
            bytemuck::cast_slice(&payload.slots),
        )?;
        let queue = &self.queue;
        let device = &self.device;
        let baked = &mut self.baked;
        for (index, volume) in payload.probes.iter().enumerate() {
            let Some(volume) = volume else {
                continue;
            };
            let bytes = bytemuck::cast_slice(volume.records.as_slice());
            if bytes.len() > BAKED_PROBE_STRIDE {
                return Err(Error::Invalid("baked probe volume exceeds its slot"));
            }
            write_buffer(&baked.probes, index * BAKED_PROBE_STRIDE, bytes)?;
        }
        let command = queue.new_command_buffer();
        let blit = command.new_blit_command_encoder();
        for (target, pages) in [
            (&mut baked.radiance, &payload.radiance),
            (&mut baked.visibility, &payload.visibility),
        ] {
            for slot in 0..MAX_BAKED_PAGES {
                let next = pages[slot].as_ref();
                let next_hash = next.map(|page| page.content_hash);
                let current_hash = target[slot].as_ref().map(|page| page.hash);
                if next_hash == current_hash {
                    continue;
                }
                match next {
                    Some(page) => {
                        let texture = texture(
                            device,
                            [BAKED_PAGE_DIMENSION, BAKED_PAGE_DIMENSION],
                            COLOR,
                            MTLTextureUsage::ShaderRead,
                        );
                        let row = BAKED_PAGE_DIMENSION as usize * 4;
                        let pitch = row.div_ceil(BLIT_ROW_ALIGNMENT) * BLIT_ROW_ALIGNMENT;
                        let mut data = vec![0; pitch * BAKED_PAGE_DIMENSION as usize];
                        for (dst, src) in data.chunks_mut(pitch).zip(page.rgba.chunks_exact(row)) {
                            dst[..row].copy_from_slice(src);
                        }
                        let staging = buffer(device, &data);
                        blit.copy_from_buffer_to_texture(
                            &staging,
                            0,
                            pitch as u64,
                            0,
                            extent([BAKED_PAGE_DIMENSION, BAKED_PAGE_DIMENSION]),
                            &texture,
                            0,
                            0,
                            ORIGIN,
                            MTLBlitOption::empty(),
                        );
                        target[slot] = Some(BakedPageSlot {
                            texture,
                            hash: page.content_hash,
                        });
                    }
                    None => target[slot] = None,
                }
            }
        }
        blit.end_encoding();
        command.commit();
        finish(command)?;
        let page_count = baked.radiance.iter().flatten().count()
            + baked.visibility.iter().flatten().count();
        baked.bytes = page_count as u64 * BAKED_PAGE_DIMENSION as u64
            * BAKED_PAGE_DIMENSION as u64
            * 4
            + payload
                .probes
                .iter()
                .flatten()
                .count()
                .saturating_mul(BAKED_PROBE_STRIDE) as u64;
        baked.revision = payload.revision;
        Ok(())
    }

    fn configure(&mut self, plan: &FramePlan) -> Result<()> {
        if self.window.is_some() != (plan.output == Output::Present) {
            return Err(Error::Invalid("target output does not match Metal view"));
        }
        self.wait()?;
        if let Some(window) = &self.window {
            window.configure(plan.extent);
        }
        self.target = Some(autoreleasepool(|| Target {
            color: self.window.is_none().then(|| {
                texture(
                    &self.device,
                    plan.extent,
                    COLOR,
                    MTLTextureUsage::RenderTarget,
                )
            }),
            hdr: plan.hdr.then(|| {
                texture(
                    &self.device,
                    plan.extent,
                    MTLPixelFormat::RGBA16Float,
                    MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead,
                )
            }),
            depth: texture(
                &self.device,
                plan.extent,
                DEPTH,
                MTLTextureUsage::RenderTarget,
            ),
            extent: plan.extent,
        }));
        Ok(())
    }

    fn upload(&mut self, workload: &Workload) -> Result<Resident> {
        self.wait()?;
        autoreleasepool(|| {
            let vertex = bytemuck::cast_slice(&workload.vertices);
            let instance = bytemuck::cast_slice(&workload.instances);
            let vertices = buffer(&self.device, vertex);
            let instances = buffer(&self.device, instance);
            let indices = (!workload.indices.is_empty())
                .then(|| buffer(&self.device, bytemuck::cast_slice(&workload.indices)));
            let command = self.queue.new_command_buffer();
            let blit = command.new_blit_command_encoder();
            let mut textures = Vec::with_capacity(workload.textures.len());
            for source in &workload.textures {
                let tex = texture(
                    &self.device,
                    source.size,
                    COLOR,
                    MTLTextureUsage::ShaderRead,
                );
                let row = source.size[0] as usize * 4;
                let pitch = row.div_ceil(BLIT_ROW_ALIGNMENT) * BLIT_ROW_ALIGNMENT;
                let mut data = vec![0; pitch * source.size[1] as usize];
                for (dst, src) in data.chunks_mut(pitch).zip(source.rgba.chunks_exact(row)) {
                    dst[..row].copy_from_slice(src);
                }
                let staging = buffer(&self.device, &data);
                blit.copy_from_buffer_to_texture(
                    &staging,
                    0,
                    pitch as u64,
                    0,
                    extent(source.size),
                    &tex,
                    0,
                    0,
                    ORIGIN,
                    MTLBlitOption::empty(),
                );
                textures.push(tex);
            }
            blit.end_encoding();
            command.commit();
            finish(command)?;
            let materials = workload.material_table_bytes();
            let material_buffer = buffer(&self.device, &materials);
            Ok(Resident {
                vertices,
                instances,
                indices,
                textures,
                material_buffer,
                texture_groups: workload.texture_group_table(),
            terrain_layers: workload.terrain_layers,
                batches: workload.batches.clone(),
            })
        })
    }

    fn patch_row_alignment(&self) -> u64 {
        BLIT_ROW_ALIGNMENT as u64
    }

    unsafe fn patch(&mut self, resident: &mut Resident, patch: ResourcePatch<'_>) -> Result<()> {
        self.wait()?;
        match patch {
            ResourcePatch::Vertices { first, data } => write_buffer(
                &resident.vertices,
                first as usize * size_of::<Vertex>(),
                bytemuck::cast_slice(data),
            ),
            ResourcePatch::Instances { first, data } => write_buffer(
                &resident.instances,
                first as usize * size_of::<Instance>(),
                bytemuck::cast_slice(data),
            ),
            ResourcePatch::Mesh {
                vertex_first,
                vertices,
                index_first,
                indices,
            } => {
                let index_buffer = resident
                    .indices
                    .as_ref()
                    .ok_or(Error::Invalid("no index stream"))?;
                write_buffer(
                    &resident.vertices,
                    vertex_first as usize * size_of::<Vertex>(),
                    bytemuck::cast_slice(vertices),
                )?;
                write_buffer(
                    index_buffer,
                    index_first as usize * size_of::<u32>(),
                    bytemuck::cast_slice(indices),
                )
            }
            ResourcePatch::Texture {
                index,
                origin,
                size,
                rgba,
            } => autoreleasepool(|| {
                let row = size[0] as usize * 4;
                let pitch = row.div_ceil(BLIT_ROW_ALIGNMENT) * BLIT_ROW_ALIGNMENT;
                let staging = self.device.new_buffer(
                    (pitch * size[1] as usize) as u64,
                    MTLResourceOptions::StorageModeShared,
                );
                for (y, source) in rgba.chunks_exact(row).enumerate() {
                    write_buffer(&staging, y * pitch, source)?;
                }
                let command = self.queue.new_command_buffer();
                let blit = command.new_blit_command_encoder();
                blit.copy_from_buffer_to_texture(
                    &staging,
                    0,
                    pitch as u64,
                    0,
                    extent(size),
                    &resident.textures[index as usize],
                    0,
                    0,
                    MTLOrigin {
                        x: origin[0].into(),
                        y: origin[1].into(),
                        z: 0,
                    },
                    MTLBlitOption::empty(),
                );
                blit.end_encoding();
                command.commit();
                finish(command)
            }),
        }
    }

    fn draw(
        &mut self,
        resident: &Resident,
        plan: &FramePlan,
        frame: &Frame,
    ) -> Result<FrameMetrics> {
        if self.window.is_some()
            && self.pending.as_ref().is_some_and(|command| {
                !matches!(
                    command.status(),
                    MTLCommandBufferStatus::Completed | MTLCommandBufferStatus::Error
                )
            })
        {
            return Err(Error::Busy);
        }
        self.wait()?;
        let cluster_upload = write_cluster_tables(&self.clusters, &frame.clusters)?;
        let target = self.target.as_ref().ok_or(Error::SurfaceOutdated)?;
        let hdr = plan.hdr.then(|| target.hdr.as_ref()).flatten();
        let uniforms = frame.uniforms(plan.extent);
        let scene = frame.viewport_rect(plan.extent);
        let full = ViewportRect::full(plan.extent);
        let scene_end = resident
            .batches
            .partition_point(|batch| batch.mode.is_scene());
        let command = autoreleasepool(|| -> Result<CommandBuffer> {
            let drawable = self
                .window
                .as_ref()
                .map(|window| window.layer.next_drawable().ok_or(Error::Busy))
                .transpose()?;
            let destination = drawable
                .map(|drawable| drawable.texture())
                .or(target.color.as_deref())
                .ok_or(Error::SurfaceOutdated)?;
            let command = self.queue.new_command_buffer();
            if let Some(hdr) = hdr {
                // Scene pass: linear radiance into the float target.
                let pass = RenderPassDescriptor::new();
                let color = pass.color_attachments().object_at(0).unwrap();
                color.set_texture(Some(hdr));
                color.set_load_action(MTLLoadAction::Clear);
                color.set_store_action(MTLStoreAction::Store);
                let [r, g, b, a] = frame.clear.map(f64::from);
                color.set_clear_color(MTLClearColor::new(r, g, b, a));
                let depth = pass.depth_attachment().unwrap();
                depth.set_texture(Some(&target.depth));
                depth.set_load_action(MTLLoadAction::Clear);
                depth.set_store_action(MTLStoreAction::DontCare);
                depth.set_clear_depth(1.);
                let render = command.new_render_command_encoder(pass);
                bind_metal_resources(
                    render,
                    resident,
                    &uniforms,
                    &self.clusters,
                    &self.baked,
                    &self.local_shadow_atlas,
                    &self.local_shadow_records,
                    &self.sampler,
                );
                draw_metal_batches(
                    render,
                    &self.pipelines,
                    resident,
                    &resident.batches[..scene_end],
                    scene,
                    full,
                    plan.extent,
                    true,
                );
                render.end_encoding();

                // One fullscreen tonemap: exposure and the legacy shoulder are
                // applied here, never in the scene shaders.
                let pass = RenderPassDescriptor::new();
                let color = pass.color_attachments().object_at(0).unwrap();
                color.set_texture(Some(destination));
                color.set_load_action(MTLLoadAction::Clear);
                color.set_store_action(MTLStoreAction::Store);
                color.set_clear_color(MTLClearColor::new(
                    f64::from(frame.clear[0]),
                    f64::from(frame.clear[1]),
                    f64::from(frame.clear[2]),
                    f64::from(frame.clear[3]),
                ));
                let render = command.new_render_command_encoder(pass);
                set_viewport(render, full);
                render.set_render_pipeline_state(&self.pipelines.tonemap);
                let params = [
                    frame.environment[3],
                    if frame.lighting_style[1] > 0.5 { 1.0 } else { 0.0 },
                    0.0,
                    0.0,
                ];
                render.set_fragment_bytes(0, 16, params.as_ptr().cast());
                render.set_fragment_texture(0, Some(hdr));
                render.draw_primitives(MTLPrimitiveType::Triangle, 0, 3);
                render.end_encoding();

                // Overlays stay display-referred and load the tonemapped scene.
                let pass = RenderPassDescriptor::new();
                let color = pass.color_attachments().object_at(0).unwrap();
                color.set_texture(Some(destination));
                color.set_load_action(MTLLoadAction::Load);
                color.set_store_action(MTLStoreAction::Store);
                let depth = pass.depth_attachment().unwrap();
                depth.set_texture(Some(&target.depth));
                depth.set_load_action(MTLLoadAction::DontCare);
                depth.set_store_action(MTLStoreAction::DontCare);
                let render = command.new_render_command_encoder(pass);
                bind_metal_resources(
                    render,
                    resident,
                    &uniforms,
                    &self.clusters,
                    &self.baked,
                    &self.local_shadow_atlas,
                    &self.local_shadow_records,
                    &self.sampler,
                );
                draw_metal_batches(
                    render,
                    &self.pipelines,
                    resident,
                    &resident.batches[scene_end..],
                    scene,
                    full,
                    plan.extent,
                    false,
                );
                render.end_encoding();
            } else {
                let pass = RenderPassDescriptor::new();
                let color = pass.color_attachments().object_at(0).unwrap();
                color.set_texture(Some(destination));
                color.set_load_action(MTLLoadAction::Clear);
                color.set_store_action(MTLStoreAction::Store);
                let [r, g, b, a] = frame.clear.map(f64::from);
                color.set_clear_color(MTLClearColor::new(r, g, b, a));
                let depth = pass.depth_attachment().unwrap();
                depth.set_texture(Some(&target.depth));
                depth.set_load_action(MTLLoadAction::Clear);
                depth.set_store_action(MTLStoreAction::DontCare);
                depth.set_clear_depth(1.);
                let render = command.new_render_command_encoder(pass);
                bind_metal_resources(
                    render,
                    resident,
                    &uniforms,
                    &self.clusters,
                    &self.baked,
                    &self.local_shadow_atlas,
                    &self.local_shadow_records,
                    &self.sampler,
                );
                draw_metal_batches(
                    render,
                    &self.pipelines,
                    resident,
                    &resident.batches[..scene_end],
                    scene,
                    full,
                    plan.extent,
                    false,
                );
                draw_metal_batches(
                    render,
                    &self.pipelines,
                    resident,
                    &resident.batches[scene_end..],
                    scene,
                    full,
                    plan.extent,
                    false,
                );
                render.end_encoding();
            }
            if let Some(drawable) = drawable {
                command.present_drawable(drawable);
            }
            command.commit();
            Ok(command.to_owned())
        })?;
        self.pending = Some(command);
        Ok(FrameMetrics {
            draw_calls: resident.batches.len() as u32,
            submits: 1,
            upload_bytes: cluster_upload,
            ..Default::default()
        })
    }

    fn wait(&mut self) -> Result<()> {
        match self.pending.take() {
            Some(command) => finish(&command),
            None => Ok(()),
        }
    }

    fn capture(&mut self) -> Result<Vec<u8>> {
        self.wait()?;
        let target = self.target.as_ref().ok_or(Error::SurfaceOutdated)?;
        let color = target
            .color
            .as_ref()
            .ok_or(Error::Invalid("capture requires an offscreen Metal target"))?;
        autoreleasepool(|| {
            let row = target.extent[0] as usize * 4;
            let pitch = row.div_ceil(BLIT_ROW_ALIGNMENT) * BLIT_ROW_ALIGNMENT;
            let bytes = pitch * target.extent[1] as usize;
            let buffer = self
                .device
                .new_buffer(bytes as u64, MTLResourceOptions::StorageModeShared);
            let command = self.queue.new_command_buffer();
            let blit = command.new_blit_command_encoder();
            blit.copy_from_texture_to_buffer(
                color,
                0,
                0,
                ORIGIN,
                extent(target.extent),
                &buffer,
                0,
                pitch as u64,
                0,
                MTLBlitOption::empty(),
            );
            blit.end_encoding();
            command.commit();
            finish(command)?;
            let mut pixels = Vec::with_capacity(row * target.extent[1] as usize);
            for offset in (0..bytes).step_by(pitch) {
                // Only read the bytes written by the blit, excluding row padding.
                pixels.extend_from_slice(unsafe {
                    std::slice::from_raw_parts(buffer.contents().cast::<u8>().add(offset), row)
                });
            }
            Ok(pixels)
        })
    }
}

impl Drop for Metal {
    fn drop(&mut self) {
        let _ = self.wait();
    }
}

fn texture(
    device: &metal::DeviceRef,
    [w, h]: [u32; 2],
    format: MTLPixelFormat,
    usage: MTLTextureUsage,
) -> Texture {
    let desc = TextureDescriptor::new();
    desc.set_pixel_format(format);
    desc.set_width(w.into());
    desc.set_height(h.into());
    desc.set_usage(usage);
    desc.set_storage_mode(MTLStorageMode::Private);
    device.new_texture(&desc)
}

fn buffer(device: &metal::DeviceRef, bytes: &[u8]) -> Buffer {
    device.new_buffer_with_data(
        bytes.as_ptr().cast(),
        bytes.len() as u64,
        MTLResourceOptions::StorageModeShared,
    )
}

fn write_buffer(buffer: &BufferRef, offset: usize, bytes: &[u8]) -> Result<()> {
    let address = buffer.contents().cast::<u8>();
    if address.is_null()
        || offset as u64 > buffer.length()
        || bytes.len() as u64 > buffer.length() - offset as u64
    {
        return Err(Error::Invalid("invalid Metal shared buffer range"));
    }
    // The buffers use shared storage and the previous submit has completed.
    unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), address.add(offset), bytes.len()) };
    Ok(())
}

fn extent([w, h]: [u32; 2]) -> MTLSize {
    MTLSize {
        width: w.into(),
        height: h.into(),
        depth: 1,
    }
}

fn bind_metal_resources(
    render: &RenderCommandEncoderRef,
    resident: &Resident,
    uniforms: &crate::RasterUniforms,
    clusters: &ClusterBuffers,
    baked: &BakedState,
    local_shadow_atlas: &Texture,
    local_shadow_records: &Buffer,
    sampler: &SamplerState,
) {
    render.set_front_facing_winding(MTLWinding::CounterClockwise);
    render.set_vertex_buffer(0, Some(&resident.vertices), 0);
    render.set_vertex_buffer(1, Some(&resident.instances), 0);
    render.set_vertex_bytes(
        CAMERA_SLOT.into(),
        size_of_val(uniforms) as u64,
        ptr::from_ref(uniforms).cast(),
    );
    render.set_fragment_bytes(
        CAMERA_SLOT.into(),
        size_of_val(uniforms) as u64,
        ptr::from_ref(uniforms).cast(),
    );
    render.set_fragment_sampler_state(0, Some(sampler));
    render.set_fragment_buffer(1, Some(&resident.material_buffer), 0);
    let slot = u64::from(CLUSTER_SLOT);
    render.set_vertex_buffer(slot, Some(&clusters.lights), 0);
    render.set_vertex_buffer(slot + 1, Some(&clusters.counts), 0);
    render.set_vertex_buffer(slot + 2, Some(&clusters.indices), 0);
    render.set_fragment_buffer(slot, Some(&clusters.lights), 0);
    render.set_fragment_buffer(slot + 1, Some(&clusters.counts), 0);
    render.set_fragment_buffer(slot + 2, Some(&clusters.indices), 0);
    // Fixed baked-lightmap slots: textures 5..12 and buffers 6/7, mirroring
    // the MSL bind map in pipeline.rs.
    for stage in 0..2 {
        for index in 0..MAX_BAKED_PAGES {
            let radiance = baked.radiance[index]
                .as_ref()
                .map_or(&baked.dummy, |page| &page.texture);
            let visibility = baked.visibility[index]
                .as_ref()
                .map_or(&baked.dummy, |page| &page.texture);
            let radiance_slot = 5 + (index as u64) * 2;
            if stage == 0 {
                render.set_vertex_texture(radiance_slot, Some(radiance));
                render.set_vertex_texture(radiance_slot + 1, Some(visibility));
            } else {
                render.set_fragment_texture(radiance_slot, Some(radiance));
                render.set_fragment_texture(radiance_slot + 1, Some(visibility));
            }
        }
        if stage == 0 {
            render.set_vertex_buffer(6, Some(&baked.slots), 0);
            render.set_vertex_buffer(7, Some(&baked.probes), 0);
            // Documented zero path for local shadows: binding 25 (texture 17)
            // and binding 26 (buffer 8) stay valid on every draw.
            render.set_vertex_texture(17, Some(local_shadow_atlas));
            render.set_vertex_buffer(8, Some(local_shadow_records), 0);
        } else {
            render.set_fragment_buffer(6, Some(&baked.slots), 0);
            render.set_fragment_buffer(7, Some(&baked.probes), 0);
            // Bounded terrain layer set: textures 13..16 mirror bindings 21..24.
            for (slot, index) in resident.terrain_layers.iter().enumerate() {
                let texture = resident
                    .textures
                    .get(*index as usize)
                    .or_else(|| resident.textures.first())
                    .expect("workloads always upload at least one texture");
                render.set_fragment_texture(13 + slot as u64, Some(texture));
            }
            render.set_fragment_texture(17, Some(local_shadow_atlas));
            render.set_fragment_buffer(8, Some(local_shadow_records), 0);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_metal_batches(
    render: &RenderCommandEncoderRef,
    pipelines: &Pipelines,
    resident: &Resident,
    batches: &[Batch],
    scene: ViewportRect,
    full: ViewportRect,
    extent: [u32; 2],
    hdr: bool,
) {
    let mut last_group = u32::MAX;
    let mut bound = None;
    for batch in batches {
        if bound != Some(batch.mode) {
            bound = Some(batch.mode);
            let scene_pipeline = if hdr {
                &pipelines.scene_hdr
            } else {
                &pipelines.scene
            };
            let (pipeline, depth, cull) = match batch.mode {
                DrawMode::Scene | DrawMode::SceneTwoSided => {
                    (scene_pipeline, &pipelines.scene_depth, MTLCullMode::Back)
                }
                DrawMode::SceneTransparent => {
                    (scene_pipeline, &pipelines.read_depth, MTLCullMode::Back)
                }
                DrawMode::SceneTransparentTwoSided => {
                    (scene_pipeline, &pipelines.read_depth, MTLCullMode::None)
                }
                DrawMode::DepthReadOnly => {
                    (scene_pipeline, &pipelines.read_depth, MTLCullMode::None)
                }
                DrawMode::Overlay | DrawMode::SceneNoDepth => {
                    let pipeline = if hdr {
                        &pipelines.scene_overlay_hdr
                    } else {
                        &pipelines.overlay
                    };
                    (pipeline, &pipelines.overlay_depth, MTLCullMode::None)
                }
            };
            let cull = if batch.mode == DrawMode::SceneTwoSided
                || batch.mode == DrawMode::SceneTransparentTwoSided
            {
                MTLCullMode::None
            } else {
                cull
            };
            render.set_render_pipeline_state(pipeline);
            render.set_depth_stencil_state(depth);
            render.set_cull_mode(cull);
            let viewport = if batch.mode.is_scene() {
                ViewportRect::for_mode(scene, batch.mode, extent)
            } else {
                full
            };
            set_viewport(render, viewport);
        }
        if batch.texture_group != last_group {
            last_group = batch.texture_group;
            let group = resident
                .texture_groups
                .get(batch.texture_group as usize)
                .or_else(|| resident.texture_groups.first())
                .copied()
                .unwrap_or([0; 5]);
            for (slot, texture) in group.into_iter().enumerate() {
                let texture = resident
                    .textures
                    .get(texture as usize)
                    .or_else(|| resident.textures.first())
                    .expect("workloads always upload at least one texture");
                render.set_fragment_texture(slot as u64, Some(texture));
            }
        }
        if let Some(indices) = &batch.indices {
            render.draw_indexed_primitives_instanced_base_instance(
                MTLPrimitiveType::Triangle,
                indices.len() as u64,
                MTLIndexType::UInt32,
                resident.indices.as_ref().expect("validated index stream"),
                u64::from(indices.start) * size_of::<u32>() as u64,
                batch.instances.len() as u64,
                0,
                batch.instances.start.into(),
            );
        } else {
            render.draw_primitives_instanced_base_instance(
                MTLPrimitiveType::Triangle,
                batch.vertices.start.into(),
                batch.vertices.len() as u64,
                batch.instances.len() as u64,
                batch.instances.start.into(),
            );
        }
    }
}

fn set_viewport(render: &RenderCommandEncoderRef, rect: ViewportRect) {
    // Metal uses the same top-left origin. The rectangle was already clamped
    // to the configured drawable extent by the shared conversion.
    render.set_viewport(MTLViewport {
        originX: f64::from(rect.x),
        originY: f64::from(rect.y),
        width: f64::from(rect.width),
        height: f64::from(rect.height),
        znear: 0.,
        zfar: 1.,
    });
    let [x, y, width, height] = rect.pixels;
    render.set_scissor_rect(MTLScissorRect {
        x: x.into(),
        y: y.into(),
        width: width.into(),
        height: height.into(),
    });
}

fn finish(command: &CommandBufferRef) -> Result<()> {
    command.wait_until_completed();
    if command.status() == MTLCommandBufferStatus::Completed {
        Ok(())
    } else {
        Err(Error::Backend(format!(
            "Metal command ended with status {:?}",
            command.status()
        )))
    }
}
