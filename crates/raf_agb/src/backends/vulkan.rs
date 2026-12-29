mod baked;
mod context;
mod filter;
mod local_shadow;
mod memory;
mod msaa;
mod patch;
mod pipeline;
pub mod ray_bake;
mod shadow;
mod target;
mod tonemap;
mod temporal;
mod visibility;

use std::collections::HashMap;
use std::rc::Rc;

use ash::vk;
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};

use crate::{
    product::{
        BakedLighting, ClusterLights, Layer, CLUSTER_LIGHT_VECS, MAX_CLUSTER_CELLS,
        MAX_CLUSTER_LIGHTS, MAX_CLUSTER_LIGHTS_PER_CELL,
    },
    AdapterInfo, Backend, Batch, Error, Frame, FrameMetrics, FramePlan, Instance, Output,
    RasterUniforms, ResourcePatch, Result, TextureUpdate, Vertex, Workload,
};

use context::{Gpu, Surface};
use memory::{Buffer, Image};
use pipeline::{Descriptors, Pipelines};
use target::Target;

const CAMERA_BYTES: usize = std::mem::size_of::<RasterUniforms>();
const DEFAULT_TEXTURE_CACHE_BYTES: u64 = 64 * 1024 * 1024;
const CLUSTER_LIGHT_BYTES: u64 =
    (MAX_CLUSTER_LIGHTS * CLUSTER_LIGHT_VECS * std::mem::size_of::<f32>()) as u64;
const CLUSTER_COUNT_BYTES: u64 = (MAX_CLUSTER_CELLS * std::mem::size_of::<u32>()) as u64;
const CLUSTER_INDEX_BYTES: u64 =
    (MAX_CLUSTER_CELLS * MAX_CLUSTER_LIGHTS_PER_CELL * std::mem::size_of::<u32>()) as u64;

/// Host-visible read-only tables the scene shader addresses as storage. The
/// allocations are fixed at the contract bounds and frames overwrite the used
/// prefix.
struct ClusterBuffers {
    lights: Buffer,
    counts: Buffer,
    indices: Buffer,
}

fn write_cluster_tables(target: &mut ClusterBuffers, clusters: &ClusterLights) -> u64 {
    let mut uploaded = 0u64;
    for (buffer, bytes) in [
        (&mut target.lights, clusters.light_bytes()),
        (&mut target.counts, clusters.count_bytes()),
        (&mut target.indices, clusters.index_bytes()),
    ] {
        if bytes.is_empty() {
            continue;
        }
        buffer.write(0, bytes);
        uploaded = uploaded.saturating_add(bytes.len() as u64);
    }
    uploaded
}

struct PendingTexture<'a> {
    key: TextureCacheKey,
    image: Rc<Image>,
    data: std::borrow::Cow<'a, [u8]>,
    levels: Vec<([u32; 2], u64)>,
    mip_levels: u32,
}

struct PendingTextureRegion {
    key: TextureCacheKey,
    allocation_bytes: u64,
    image: Rc<Image>,
    origin: [u32; 2],
    size: [u32; 2],
    data: Vec<u8>,
}

fn mip_level_count([width, height]: [u32; 2]) -> u32 {
    let mut levels = 1;
    let mut width = width.max(1);
    let mut height = height.max(1);
    while width > 1 || height > 1 {
        width = (width / 2).max(1);
        height = (height / 2).max(1);
        levels += 1;
    }
    levels
}

/// Builds a tightly packed mip chain with a box filter. The top level is
/// copied verbatim; later levels are generated once when the GPU image is
/// first admitted and then reused with the retained texture cache.
fn build_mip_chain(rgba: &[u8], size: [u32; 2]) -> (Vec<u8>, Vec<([u32; 2], u64)>, u32) {
    let mips = mip_level_count(size);
    let mut data = Vec::with_capacity(rgba.len() + rgba.len() / 3 + 16);
    let mut levels = Vec::with_capacity(mips as usize);
    data.extend_from_slice(rgba);
    levels.push((size, 0));
    let mut width = size[0].max(1) as usize;
    let mut height = size[1].max(1) as usize;
    let mut previous = 0;
    for _ in 1..mips {
        let next_width = (width / 2).max(1);
        let next_height = (height / 2).max(1);
        let offset = data.len();
        data.resize(offset + next_width * next_height * 4, 0);
        let (completed, next) = data.split_at_mut(offset);
        let current = &completed[previous..];
        for y in 0..next_height {
            let sy0 = y * height / next_height;
            let sy1 = (((y + 1) * height + next_height - 1) / next_height)
                .max(sy0 + 1)
                .min(height);
            for x in 0..next_width {
                let sx0 = x * width / next_width;
                let sx1 = (((x + 1) * width + next_width - 1) / next_width)
                    .max(sx0 + 1)
                    .min(width);
                let mut sums = [0_u64; 4];
                let mut samples = 0_u64;
                for sy in sy0..sy1 {
                    for sx in sx0..sx1 {
                        let index = (sy * width + sx) * 4;
                        for channel in 0..4 {
                            sums[channel] += u64::from(current[index + channel]);
                        }
                        samples += 1;
                    }
                }
                let target = (y * next_width + x) * 4;
                let samples = samples.max(1);
                for channel in 0..4 {
                    next[target + channel] = ((sums[channel] + samples / 2) / samples) as u8;
                }
            }
        }
        levels.push(([next_width as u32, next_height as u32], offset as u64));
        previous = offset;
        width = next_width;
        height = next_height;
        if width == 1 && height == 1 {
            break;
        }
    }
    let actual = levels.len() as u32;
    (data, levels, actual)
}

/// Fast full-content identity for retained texture reuse. Word-at-a-time FNV
/// keeps the CPU cost of a multi-megabyte UI page well below one GPU upload.
fn hash_texture(size: [u32; 2], rgba: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    hash = (hash ^ u64::from(size[0])).wrapping_mul(0x0000_0100_0000_01b3);
    hash = (hash ^ u64::from(size[1])).wrapping_mul(0x0000_0100_0000_01b3);
    let mut words = rgba.chunks_exact(8);
    for word in &mut words {
        let value = u64::from_le_bytes(word.try_into().expect("eight byte chunk"));
        hash = (hash ^ value).wrapping_mul(0x0000_0100_0000_01b3);
    }
    for byte in words.remainder() {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

type TextureCacheKey = ([u32; 2], u64);

struct CachedTexture {
    image: Rc<Image>,
    bytes: u64,
    last_used: u64,
}

pub struct Vulkan {
    filter: Option<filter::FilterPass>,
    tonemap: Option<tonemap::TonemapPass>,
    target: Option<Target>,
    shadow: Option<shadow::ShadowPass>,
    pipelines: Option<Pipelines>,
    surface: Option<Surface>,
    camera: Buffer,
    cluster: ClusterBuffers,
    last_camera: Option<RasterUniforms>,
    submit: Submission,
    gpu: Rc<Gpu>,
    info: AdapterInfo,
    completed_gpu_ms: Option<f64>,
    has_timestamp_sample: bool,
    texture_cache: HashMap<TextureCacheKey, CachedTexture>,
    texture_cache_bytes: u64,
    texture_cache_budget: u64,
    texture_clock: u64,
    /// Fixed baked-lightmap slots bound into every scene descriptor set.
    baked: Option<baked::BakedPass>,
    /// Fixed local spot-shadow image and record table. Owned for the device
    /// lifetime so descriptor sets never reference a destroyed image.
    local_shadow_atlas: local_shadow::Atlas,
    local_shadow: Option<local_shadow::Pass>,
    /// Frame patch staging and its single command buffer. Every instance and
    /// mesh-slot patch of a frame lands here and submits once.
    patch_batch: patch::Batch,
}

pub struct Resident {
    descriptors: Descriptors,
    textures: Vec<Rc<Image>>,
    texture_keys: Vec<TextureCacheKey>,
    _material_buffer: Buffer,
    geometry: Buffer,
    instance_offset: u64,
    index_offset: Option<u64>,
    batches: Vec<Batch>,
    visibility: visibility::Visibility,
    shadow_batches: Vec<Batch>,
    local_shadow_batches: Vec<Batch>,
    /// Baked revision already written into this resident's descriptor sets.
    baked_revision: std::cell::Cell<u64>,
}

impl Vulkan {
    pub fn headless() -> Result<Self> {
        Self::open(None)
    }

    /// # Safety
    /// The handles must remain valid until this executor and its surface drop.
    pub unsafe fn window(display: RawDisplayHandle, window: RawWindowHandle) -> Result<Self> {
        Self::open(Some((display, window)))
    }

    fn open(window: Option<(RawDisplayHandle, RawWindowHandle)>) -> Result<Self> {
        let (gpu, surface, info) = context::open(window)?;
        let camera = Buffer::host(
            &gpu,
            CAMERA_BYTES as u64,
            vk::BufferUsageFlags::UNIFORM_BUFFER,
        )?;
        let cluster = ClusterBuffers {
            lights: Buffer::host(
                &gpu,
                CLUSTER_LIGHT_BYTES,
                vk::BufferUsageFlags::STORAGE_BUFFER,
            )?,
            counts: Buffer::host(
                &gpu,
                CLUSTER_COUNT_BYTES,
                vk::BufferUsageFlags::STORAGE_BUFFER,
            )?,
            indices: Buffer::host(
                &gpu,
                CLUSTER_INDEX_BYTES,
                vk::BufferUsageFlags::STORAGE_BUFFER,
            )?,
        };
        let mut submit = Submission::new(&gpu, surface.is_some())?;
        let local_shadow_atlas = local_shadow::Atlas::new(&gpu)?;
        {
            let cmd = submit.begin()?;
            unsafe {
                local_shadow::transition_to_sample(&gpu.device, cmd, local_shadow_atlas.image.raw);
            }
            submit.submit(None)?;
            submit.wait(u64::MAX)?;
        }
        Ok(Self {
            gpu,
            info,
            surface,
            camera,
            cluster,
            submit,
            pipelines: None,
            target: None,
            filter: None,
            tonemap: None,
            shadow: None,
            last_camera: None,
            completed_gpu_ms: None,
            has_timestamp_sample: false,
            texture_cache: HashMap::new(),
            texture_cache_bytes: 0,
            texture_cache_budget: DEFAULT_TEXTURE_CACHE_BYTES,
            texture_clock: 0,
            baked: None,
            local_shadow_atlas,
            local_shadow: None,
            patch_batch: patch::Batch::new(),
        })
    }

    /// Keeps uploaded textures alive across packet replacements. A UI text
    /// edit or a scene packet rebuild re-appends the same icon/atlas bytes;
    /// reusing the GPU image removes the multi-megabyte transfer that was
    /// causing frame hitches.
    fn cached_texture(&mut self, key: TextureCacheKey) -> Option<Rc<Image>> {
        let clock = self.next_texture_clock();
        let cached = self.texture_cache.get_mut(&key)?;
        cached.last_used = clock;
        Some(Rc::clone(&cached.image))
    }

    fn insert_texture_cache(&mut self, key: TextureCacheKey, image: Rc<Image>, bytes: u64) {
        let clock = self.next_texture_clock();
        if let Some(previous) = self.texture_cache.insert(
            key,
            CachedTexture {
                image,
                bytes,
                last_used: clock,
            },
        ) {
            self.texture_cache_bytes = self.texture_cache_bytes.saturating_sub(previous.bytes);
        }
        self.texture_cache_bytes = self.texture_cache_bytes.saturating_add(bytes);
        while self.texture_cache_bytes > self.texture_cache_budget {
            let Some(oldest) = self
                .texture_cache
                .iter()
                .min_by_key(|(_, cached)| cached.last_used)
                .map(|(key, _)| *key)
            else {
                break;
            };
            if let Some(removed) = self.texture_cache.remove(&oldest) {
                self.texture_cache_bytes = self.texture_cache_bytes.saturating_sub(removed.bytes);
            } else {
                break;
            }
        }
    }

    fn invalidate_texture_cache(&mut self, key: TextureCacheKey) {
        if let Some(removed) = self.texture_cache.remove(&key) {
            self.texture_cache_bytes = self.texture_cache_bytes.saturating_sub(removed.bytes);
        }
    }

    fn next_texture_clock(&mut self) -> u64 {
        self.texture_clock = self.texture_clock.wrapping_add(1).max(1);
        self.texture_clock
    }

    fn begin(&mut self) -> Result<vk::CommandBuffer> {
        // An open patch batch owns the command buffer the pool is about to
        // reset; complete it and its fence before recording anything else.
        patch::flush(self)?;
        self.wait_render()?;
        self.submit.begin()
    }

    fn wait_render(&mut self) -> Result<()> {
        self.complete_render(u64::MAX)
    }

    fn complete_render(&mut self, timeout: u64) -> Result<()> {
        self.submit.wait(timeout)?;
        if self.has_timestamp_sample {
            let mut ticks = [0u64; 2];
            unsafe {
                self.gpu.device.get_query_pool_results(
                    self.submit.timestamps,
                    0,
                    &mut ticks,
                    vk::QueryResultFlags::TYPE_64,
                )
            }
            .map_err(vk_error)?;
            let mask = u64::MAX >> (64 - self.gpu.timestamp_bits);
            let elapsed = ticks[1].wrapping_sub(ticks[0]) & mask;
            self.completed_gpu_ms =
                Some(elapsed as f64 * self.gpu.timestamp_period as f64 / 1_000_000.0);
            self.has_timestamp_sample = false;
        }
        Ok(())
    }
}

impl Backend for Vulkan {
    type Resident = Resident;

    fn info(&self) -> &AdapterInfo {
        &self.info
    }

    fn supports_shadows(&self) -> bool {
        self.info.max_texture >= crate::device::SHADOW_MAP_SIDE
            && self.gpu.supports_sampled_depth(pipeline::DEPTH_FORMAT)
    }

    fn supports_local_shadows(&self) -> bool {
        self.info.max_texture >= crate::LOCAL_SHADOW_ATLAS_SIDE
            && self.gpu.supports_sampled_depth(pipeline::DEPTH_FORMAT)
    }

    fn local_shadow_bytes(&self) -> u64 {
        self.local_shadow_atlas.bytes()
    }

    fn scene_samples(&self, extent: [u32; 2], extra: u64) -> u32 {
        msaa::samples(&self.gpu, extent, extra)
    }

    fn supports_hdr_output(&self) -> bool {
        self.gpu.supports_hdr_color(vk::Format::R16G16B16A16_SFLOAT)
    }

    fn shadow_bytes(&self) -> u64 {
        self.shadow
            .as_ref()
            .map_or(0, |shadow| crate::device::shadow_map_bytes(shadow.side) * u64::from(shadow.tiles))
    }

    fn supports_near_cascade(&self) -> bool { self.supports_shadows() }

    fn supports_temporal(&self) -> bool {
        self.gpu.temporal && self.gpu.supports_sampled_depth(pipeline::DEPTH_FORMAT)
    }

    fn supports_scene_filter(&self) -> bool {
        self.pipelines
            .as_ref()
            .is_some_and(|raster| self.gpu.supports_sampled_color(raster.scene_format))
    }

    fn filter_bytes(&self) -> u64 {
        self.filter.as_ref().map_or(0, filter::FilterPass::bytes)
            + self.tonemap.as_ref().and_then(|tone|tone.history.as_ref()).map_or(0,|history|history.banks.size)
    }

    fn configure(&mut self, plan: &FramePlan) -> Result<()> {
        if self.surface.is_some() != (plan.output == Output::Present) {
            return Err(Error::Invalid(
                "target output does not match Vulkan surface",
            ));
        }
        self.wait()?;
        let format = match &self.surface {
            Some(surface) => surface.choose_format(self.gpu.physical)?.format,
            None => vk::Format::R8G8B8A8_UNORM,
        };
        if self
            .pipelines
            .as_ref()
            .is_some_and(|pipeline| pipeline.format != format)
        {
            return Err(Error::Backend(
                "Vulkan surface color format changed, recreate the device".into(),
            ));
        }
        if self.pipelines.is_none() {
            self.pipelines = Some(Pipelines::new(
                &self.gpu,
                format,
                plan.hdr,
                plan.scene_samples,
            )?);
        } else if self.pipelines.as_ref().is_some_and(|pipeline| {
            (pipeline.scene_format == vk::Format::R16G16B16A16_SFLOAT) != plan.hdr
                || pipeline.samples.as_raw() != plan.scene_samples
        }) {
            self.pipelines = None;
            self.pipelines = Some(Pipelines::new(
                &self.gpu,
                format,
                plan.hdr,
                plan.scene_samples,
            )?);
        }
        let pipelines = self.pipelines.as_ref().unwrap();
        if self.baked.is_none() {
            self.baked = Some(baked::BakedPass::new(&self.gpu)?);
        }
        self.filter = None;
        self.tonemap = None;
        self.shadow = None;
        self.local_shadow = None;
        self.target = None;
        self.target = Some(Target::new(
            &self.gpu,
            self.surface.as_ref(),
            pipelines,
            plan.extent,
            plan.hdr,
        )?);
        Ok(())
    }

    fn upload(&mut self, workload: &Workload) -> Result<Resident> {
        let layouts = self
            .pipelines
            .as_ref()
            .ok_or(Error::Invalid("configure a target before uploading"))?
            .bindings
            .clone();
        let vertex = bytemuck::cast_slice(&workload.vertices);
        let instances = bytemuck::cast_slice(&workload.instances);
        let indices: &[u8] = bytemuck::cast_slice(&workload.indices);
        let instance_offset = vertex.len() as u64;
        let index_offset = instance_offset + instances.len() as u64;
        let geometry_size = index_offset + indices.len() as u64;
        let mut textures = Vec::with_capacity(workload.textures.len());
        let mut texture_keys = Vec::with_capacity(workload.textures.len());
        let mut changed: Vec<PendingTexture> = Vec::new();
        let mut regions: Vec<PendingTextureRegion> = Vec::new();
        let updates = workload
            .texture_updates
            .iter()
            .map(|update| (update.texture, update))
            .collect::<HashMap<u32, &TextureUpdate>>();
        let mut texture_bytes = 0_u64;
        let mut region_bytes = 0_u64;
        for (index, texture) in workload.textures.iter().enumerate() {
            let stable = workload.texture_ids.get(index).copied().unwrap_or(0);
            let identity = if stable != 0 {
                stable
            } else {
                hash_texture(texture.size, &texture.rgba)
            };
            let key = (texture.size, identity);
            texture_keys.push(key);
            if let Some(image) = self.cached_texture(key) {
                textures.push(Rc::clone(&image));
            } else if let Some(update) = updates.get(&(index as u32)).filter(|u| {
                u.previous_id != 0 && !texture.mipmaps &&
                self.texture_cache.get(&(texture.size, u.previous_id)).is_some_and(|cached| {
                    // Older draw packets keep their own pixels and UVs. Reuse
                    // a cache-only image after it is no longer referenced.
                    Rc::strong_count(&cached.image) == 1
                })
            }) {
                let previous = self.texture_cache.remove(&(texture.size, update.previous_id))
                    .expect("checked predecessor is resident");
                self.texture_cache_bytes = self.texture_cache_bytes.saturating_sub(previous.bytes);
                textures.push(Rc::clone(&previous.image));
                region_bytes = region_bytes.saturating_add(update.rgba.len() as u64);
                regions.push(PendingTextureRegion {
                    key, allocation_bytes: previous.bytes, image: previous.image,
                    origin: update.origin, size: update.size, data: update.rgba.clone(),
                });
            } else {
                let (data, levels, mip_levels) = if texture.mipmaps {
                    let (data, levels, count) = build_mip_chain(&texture.rgba, texture.size);
                    (std::borrow::Cow::Owned(data), levels, count)
                } else {
                    (std::borrow::Cow::Borrowed(texture.rgba.as_slice()), vec![(texture.size, 0)], 1)
                };
                let image = Rc::new(Image::with_levels(
                    &self.gpu,
                    texture.size,
                    vk::Format::R8G8B8A8_UNORM,
                    vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED,
                    vk::ImageAspectFlags::COLOR,
                    mip_levels,
                )?);
                textures.push(Rc::clone(&image));
                texture_bytes = texture_bytes.saturating_add(data.len() as u64);
                changed.push(PendingTexture {
                    key,
                    image,
                    data,
                    levels,
                    mip_levels,
                });
            }
        }
        let staging_size = geometry_size
            .saturating_add(texture_bytes)
            .saturating_add(region_bytes)
            .max(1);
        let mut staging =
            Buffer::host(&self.gpu, staging_size, vk::BufferUsageFlags::TRANSFER_SRC)?;
        staging.write(0, vertex);
        staging.write(instance_offset, instances);
        if !indices.is_empty() {
            staging.write(index_offset, indices);
        }
        let mut texture_offset = geometry_size;
        for pending in &changed {
            staging.write(texture_offset, &pending.data);
            texture_offset = texture_offset.saturating_add(pending.data.len() as u64);
        }
        for region in &regions {
            staging.write(texture_offset, &region.data);
            texture_offset = texture_offset.saturating_add(region.data.len() as u64);
        }
        // `staging_size` already covers every changed texture. Reused images
        // keep their existing GPU allocation and layout.
        let geometry = Buffer::local(
            &self.gpu,
            geometry_size,
            vk::BufferUsageFlags::VERTEX_BUFFER
                | vk::BufferUsageFlags::INDEX_BUFFER
                | vk::BufferUsageFlags::TRANSFER_DST,
        )?;
        let materials = workload.material_table_bytes();
        let mut material_buffer = Buffer::host(
            &self.gpu,
            materials.len() as u64,
            vk::BufferUsageFlags::UNIFORM_BUFFER,
        )?;
        material_buffer.write(0, &materials);
        let groups = workload.texture_group_table();
        let descriptors = Descriptors::new(
            &self.gpu,
            layouts,
            &self.camera,
            &material_buffer,
            &self.cluster,
            self.baked
                .as_ref()
                .ok_or(Error::Invalid("configure a target before uploading"))?,
            &self.local_shadow_atlas,
            &textures,
            &groups,
            &workload.terrain_layers,
        )?;
        let cmd = self.begin()?;
        let device = &self.gpu.device;
        // Upload immutable data once in one submit. The transfer barrier makes
        // device-local vertices visible to the next frame on the same queue.
        unsafe {
            device.cmd_copy_buffer(
                cmd,
                staging.raw,
                geometry.raw,
                &[vk::BufferCopy {
                    src_offset: 0,
                    dst_offset: 0,
                    size: geometry_size,
                }],
            );
            let buffer_barrier = vk::BufferMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(
                    vk::AccessFlags::VERTEX_ATTRIBUTE_READ | vk::AccessFlags::INDEX_READ,
                )
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .buffer(geometry.raw)
                .size(vk::WHOLE_SIZE);
            device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::VERTEX_INPUT,
                vk::DependencyFlags::empty(),
                &[],
                &[buffer_barrier],
                &[],
            );
            let mut offset = geometry_size;
            for pending in &changed {
                memory::upload_texture(
                    device,
                    cmd,
                    staging.raw,
                    offset,
                    pending.image.raw,
                    &pending.levels,
                    pending.mip_levels,
                );
                offset = offset.saturating_add(pending.data.len() as u64);
            }
            for region in &regions {
                memory::upload_texture_region(
                    device,
                    cmd,
                    staging.raw,
                    offset,
                    region.image.raw,
                    region.origin,
                    region.size,
                );
                offset = offset.saturating_add(region.data.len() as u64);
            }
        }
        self.submit.submit(None)?;
        self.wait_render()?;
        for pending in changed {
            self.insert_texture_cache(pending.key, pending.image, pending.data.len() as u64);
        }
        for region in regions {
            self.insert_texture_cache(region.key, region.image, region.allocation_bytes);
        }
        Ok(Resident {
            descriptors,
            textures,
            texture_keys,
            _material_buffer: material_buffer,
            geometry,
            instance_offset,
            index_offset: (!indices.is_empty()).then_some(index_offset),
            batches: workload.batches.clone(),
            visibility: visibility::Visibility::new(workload),
            shadow_batches: workload.shadow_batches.clone(),
            local_shadow_batches: workload.local_shadow_batches.clone(),
            baked_revision: std::cell::Cell::new(
                self.baked.as_ref().map_or(u64::MAX, |baked| baked.revision),
            ),
        })
    }

    unsafe fn patch(&mut self, resident: &mut Resident, patch: ResourcePatch<'_>) -> Result<()> {
        resident.visibility.invalidate(&resident.batches, patch);
        patch::record(self, resident, patch)
    }

    /// Buffer-to-buffer copies need four-byte aligned staging offsets.
    fn patch_row_alignment(&self) -> u64 {
        4
    }

    fn supports_layers(&self) -> bool {
        // Layered composition is a windowed editor path. Headless capture keeps
        // the single combined packet so its output stays byte-for-byte on the
        // previous path.
        self.surface.is_some()
    }

    fn supports_frame_instance_patches(&self) -> bool {
        true
    }

    fn supports_frame_mesh_patches(&self) -> bool {
        true
    }

    fn supports_baked_lighting(&self) -> bool {
        true
    }

    fn baked_bytes(&self) -> u64 {
        self.baked.as_ref().map_or(0, baked::BakedPass::bytes)
    }

    fn upload_baked(&mut self, payload: &BakedLighting) -> Result<()> {
        let Some(pass) = self.baked.as_ref() else {
            return Ok(());
        };
        if pass.revision == payload.revision {
            return Ok(());
        }
        let cmd = self.begin()?;
        let mut staging = Vec::new();
        {
            let pass = self
                .baked
                .as_mut()
                .ok_or(Error::Invalid("baked-lightmap pass is not configured"))?;
            pass.prepare(cmd, payload, &mut staging)?;
        }
        self.submit.submit(None)?;
        self.wait_render()?;
        drop(staging);
        if let Some(pass) = self.baked.as_mut() {
            pass.revision = payload.revision;
        }
        Ok(())
    }

    fn set_texture_cache_budget(&mut self, bytes: u64) {
        self.texture_cache_budget = bytes.max(1);
        while self.texture_cache_bytes > self.texture_cache_budget {
            let Some(oldest) = self
                .texture_cache
                .iter()
                .min_by_key(|(_, cached)| cached.last_used)
                .map(|(key, _)| *key)
            else {
                break;
            };
            if let Some(removed) = self.texture_cache.remove(&oldest) {
                self.texture_cache_bytes = self.texture_cache_bytes.saturating_sub(removed.bytes);
            } else {
                break;
            }
        }
    }

    fn draw(
        &mut self,
        resident: &Resident,
        plan: &FramePlan,
        frame: &Frame,
    ) -> Result<FrameMetrics> {
        self.draw_layers(
            &[Layer {
                resident,
                scene: true,
            }],
            plan,
            frame,
        )
    }

    fn draw_layers(
        &mut self,
        layers: &[Layer<'_, Resident>],
        plan: &FramePlan,
        frame: &Frame,
    ) -> Result<FrameMetrics> {
        if layers.is_empty() {
            return Err(Error::Invalid("layered draw needs at least one layer"));
        }
        let mut draws = 0u32;
        for layer in layers {
            let resident = layer.resident;
            let skipped = if layer.scene {
                { let view = frame.viewport_rect(plan.extent); resident.visibility.update(&frame.view_projection, view.width.min(view.height)) }
            } else {
                resident
                    .batches
                    .partition_point(|b| b.mode.before_resolve()) as u32
            };
            draws = draws.saturating_add((resident.batches.len() as u32).saturating_sub(skipped));
        }
        // The previous submission owns the command pool and mapped buffers.
        // An open patch batch already acquired them and is still recording.
        self.complete_render(if plan.output == Output::Present {
            0
        } else {
            u64::MAX
        })?;
        let target = self.target.as_ref().ok_or(Error::SurfaceOutdated)?;
        let pipelines = self.pipelines.as_ref().ok_or(Error::SurfaceOutdated)?;
        // Refresh each resident's fixed baked slots when the bake revision
        // changed. This rewrites descriptors, never geometry or packet data.
        if let Some(baked) = &self.baked {
            let revision = frame.baked.revision;
            for layer in layers {
                let resident = layer.resident;
                if resident.baked_revision.get() != revision {
                    for &set in &resident.descriptors.sets {
                        baked.write(set)?;
                    }
                    resident.baked_revision.set(revision);
                }
            }
        }
        // Only a layer with real scene batches owns the depth pass, the shadow
        // casters, and the spatial filter. A UI-only frame never clears depth.
        let scene_resident = layers
            .iter()
            .find(|layer| layer.scene)
            .map(|layer| layer.resident);
        let scene_filter = frame.scene_filter && scene_resident.is_some();
        let hdr = plan.hdr && target.hdr_view().is_some();
        if scene_filter && !hdr {
            if self.filter.is_none() {
                self.filter = Some(filter::FilterPass::new(
                    &self.gpu,
                    pipelines,
                    plan.extent,
                    target.depth_view(),
                )?);
            }
        } else {
            self.filter = None;
        }
        let temporal = frame.temporal && scene_resident.is_some();
        let depth_resolve = temporal || (frame.screen_lighting.enabled() && scene_resident.is_some());
        if hdr {
            let source = target.hdr_view()
                .ok_or(Error::Invalid("HDR scene target is missing"))?;
            if self
                .tonemap
                .as_ref()
                .is_none_or(|tonemap| tonemap.source != source || tonemap.history.as_ref().map(|h| h.temporal) != depth_resolve.then_some(temporal))
            {
                self.tonemap = Some(tonemap::TonemapPass::new(
                    &self.gpu,
                    pipelines,
                    plan.extent,
                    &target.color_views(),
                    source,
                    depth_resolve.then(|| target.depth_view()),
                    temporal,
                )?);
            }
        } else {
            self.tonemap = None;
        }
        let (side, depth_key) = frame
            .shadow_map
            .map_or((crate::device::SHADOW_MAP_SIDE, None), |(side, key)| {
                (side, Some(key))
            });
        let tiles = if frame.shadow.is_some_and(|s| s.sampling[1] > 1.) { 2 } else { 1 };
        let depth_key = depth_key.map(|key| {
            if let Some(shadow) = frame.shadow.filter(|_| tiles == 2) {
                shadow.sampling[1..].iter().fold(key, |h,v| h.rotate_left(17) ^ u64::from(v.to_bits()))
            } else { key }
        });
        let shadow_upload = if let (Some(parameters), Some(_)) = (frame.shadow, scene_resident) {
            if self
                .shadow
                .as_ref()
                .is_none_or(|shadow| shadow.side != side || shadow.tiles != tiles)
            {
                self.shadow = None;
                self.shadow = Some(shadow::ShadowPass::new(&self.gpu, pipelines, side, hdr, tiles)?);
            }
            self.shadow.as_mut().unwrap().prepare(parameters)
        } else {
            self.shadow = None;
            0
        };
        // The inactive frame still uploads its zeroed header once so a stale
        // count can never keep a previous atlas alive.
        if frame.local_shadows.is_some() && self.local_shadow.is_none() {
            self.local_shadow = Some(local_shadow::Pass::new(
                &self.gpu,
                pipelines,
                &self.local_shadow_atlas,
            )?);
        }
        let local_shadow_upload = self.local_shadow_atlas.prepare(&frame.local_shadow_records);
        let (index, signal) = target.acquire(self.submit.available)?;
        let cmd = match self.patch_batch.take_command() {
            Some(patches) => patches,
            None => self.submit.begin()?,
        };
        let gpu = &self.gpu.device;
        let mut uniforms = frame.uniforms(plan.extent);
        let history = self.tonemap.as_mut().and_then(|t| t.history.as_mut());
        let mut temporal_bytes = 0;
        let mut history_pass = None;
        if let Some(h) = history {
            h.prepare(frame, plan.extent, &mut uniforms);
            if h.temporal {
                temporal_bytes = h.banks.size;
            }
            // MSAA stores resolved depth in its own subpass.
            history_pass = (plan.scene_samples == 1).then_some(h.pass);
        }
        let changed = self.last_camera != Some(uniforms);
        if changed {
            self.camera.write(0, bytemuck::bytes_of(&uniforms));
            self.last_camera = Some(uniforms);
        }
        let cluster_upload = write_cluster_tables(&mut self.cluster, &frame.clusters);
        let mut shadow_draws = 0;
        let mut local_shadow_draws = 0;
        unsafe {
            if let (Some(active), Some(pass), Some(resident)) = (
                frame.local_shadows,
                self.local_shadow.as_mut(),
                scene_resident,
            ) {
                local_shadow_draws = pass.record(cmd, resident, active.count, active.content_key);
            }
            if self.submit.timestamps != vk::QueryPool::null() {
                gpu.cmd_reset_query_pool(cmd, self.submit.timestamps, 0, 2);
                gpu.cmd_write_timestamp(
                    cmd,
                    vk::PipelineStageFlags::TOP_OF_PIPE,
                    self.submit.timestamps,
                    0,
                );
            }
            if let (Some(shadow), Some(resident)) = (&self.shadow, scene_resident) {
                if depth_key.is_none() || shadow.depth_key != depth_key {
                    shadow_draws = shadow.record(cmd, resident, depth_key.is_some());
                }
            }
            if hdr {
                // HDR edge reconstruction is fused with the tonemap. Only
                // the legacy display-referred path needs a second target.
                pipelines.draw_layers(
                    gpu, cmd, target.scene_framebuffer(index), target.extent,
                    frame, layers, &[0], self.shadow.as_ref(), None, history_pass,
                );
                if let Some(image) = target.hdr_image() {
                    memory::transition(gpu, cmd, image, memory::LayoutTransition::FilterSample);
                }
                if let Some(tonemap) = self.tonemap.as_mut() {
                    if let Some(history) = tonemap.history.as_ref() {
                        history.barrier(cmd, target.depth.raw);
                    }
                    tonemap.prepare(frame.tonemap_params());
                    tonemap.record(cmd, index, plan.extent);
                }
                pipelines.draw_overlays(
                    gpu,
                    cmd,
                    target.overlay_framebuffer(index),
                    target.extent,
                    frame.viewport_rect(plan.extent),
                    layers,
                );
            } else {
                if let Some(filter) = &self.filter {
                    // The filtered scene resolves into its own target first. Only
                    // the scene layers participate; UI overlays stay sharp.
                    pipelines.draw_layers(
                        gpu,
                        cmd,
                        filter.input,
                        target.extent,
                        frame,
                        layers,
                        &[0],
                        self.shadow.as_ref(),
                        None,
                        None,
                    );
                    memory::transition(
                        gpu,
                        cmd,
                        filter.source.raw,
                        memory::LayoutTransition::FilterSample,
                    );
                }
                pipelines.draw_layers(
                    gpu,
                    cmd,
                    target.framebuffers[index],
                    target.extent,
                    frame,
                    layers,
                    if self.filter.is_some() {
                        // Scene content already resolved through the filter; the
                        // target pass records only overlay groups.
                        &[1]
                    } else {
                        &plan.graph.order
                    },
                    if self.filter.is_some() {
                        None
                    } else {
                        self.shadow.as_ref()
                    },
                    self.filter.as_ref(),
                    None,
                );
            }
            if plan.output == Output::Present {
                memory::transition(
                    gpu,
                    cmd,
                    target.image(index),
                    memory::LayoutTransition::Present,
                );
            }
            if self.submit.timestamps != vk::QueryPool::null() {
                gpu.cmd_write_timestamp(
                    cmd,
                    vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                    self.submit.timestamps,
                    1,
                );
            }
        }
        self.submit.submit(signal)?;
        if let Some(shadow) = self.shadow.as_mut() {
            shadow.depth_key = depth_key;
        }
        self.has_timestamp_sample = self.submit.timestamps != vk::QueryPool::null();
        target.present(index, signal)?;
        Ok(FrameMetrics {
            temporal_bytes,
            screen_lighting: if history_pass.is_some() { frame.screen_lighting } else { Default::default() },
            draw_calls: draws
                .saturating_add(shadow_draws)
                .saturating_add(local_shadow_draws)
                .saturating_add(u32::from(self.filter.is_some())),
            submits: 1,
            upload_bytes: (if changed { CAMERA_BYTES as u64 } else { 0 })
                .saturating_add(if hdr { 16 } else { 0 })
                .saturating_add(if depth_resolve && hdr { temporal::PARAM_BYTES } else { 0 })
                .saturating_add(cluster_upload)
                .saturating_add(shadow_upload)
                .saturating_add(local_shadow_upload),
            gpu_ms: self.completed_gpu_ms,
            shadow_draw_calls: shadow_draws,
            local_shadow_tiles: frame.local_shadows.map_or(0, |active| active.count),
            ..Default::default()
        })
    }

    fn wait(&mut self) -> Result<()> {
        // Closes the frame patch batch and waits for its single fence.
        patch::flush(self)?;
        self.wait_render()?;
        if self.surface.is_some() {
            unsafe { self.gpu.device.queue_wait_idle(self.gpu.queue) }.map_err(vk_error)?;
        }
        Ok(())
    }

    fn capture(&mut self) -> Result<Vec<u8>> {
        let target = self.target.as_ref().ok_or(Error::SurfaceOutdated)?;
        let (image, size) = (target.offscreen()?.raw, target.extent);
        let bytes = u64::from(size.width) * u64::from(size.height) * 4;
        let buffer = Buffer::host(&self.gpu, bytes, vk::BufferUsageFlags::TRANSFER_DST)?;
        let cmd = self.begin()?;
        unsafe {
            memory::transition(
                &self.gpu.device,
                cmd,
                image,
                memory::LayoutTransition::Readback,
            );
            self.gpu.device.cmd_copy_image_to_buffer(
                cmd,
                image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                buffer.raw,
                &[memory::copy_region(0, [size.width, size.height])],
            );
            let host_access = vk::BufferMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .buffer(buffer.raw)
                .size(vk::WHOLE_SIZE);
            self.gpu.device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &[],
                &[host_access],
                &[],
            );
            memory::transition(
                &self.gpu.device,
                cmd,
                image,
                memory::LayoutTransition::RestoreColor,
            );
        }
        self.submit.submit(None)?;
        self.wait_render()?;
        Ok(buffer.read(bytes as usize))
    }
}

impl Drop for Vulkan {
    fn drop(&mut self) {
        // Present may outlive the graphics fence. Retire it before field drops.
        let _ = unsafe { self.gpu.device.device_wait_idle() };
    }
}

struct Submission {
    gpu: Rc<Gpu>,
    pool: vk::CommandPool,
    cmd: vk::CommandBuffer,
    fence: vk::Fence,
    available: vk::Semaphore,
    timestamps: vk::QueryPool,
    pending: bool,
}

impl Submission {
    fn new(gpu: &Rc<Gpu>, window: bool) -> Result<Self> {
        let mut submission = Self {
            gpu: Rc::clone(gpu),
            pool: vk::CommandPool::null(),
            cmd: vk::CommandBuffer::null(),
            fence: vk::Fence::null(),
            available: vk::Semaphore::null(),
            timestamps: vk::QueryPool::null(),
            pending: false,
        };
        let device = &gpu.device;
        unsafe {
            submission.pool = device
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default()
                        .queue_family_index(gpu.family)
                        .flags(vk::CommandPoolCreateFlags::TRANSIENT),
                    None,
                )
                .map_err(vk_error)?;
            submission.cmd = device
                .allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default()
                        .command_pool(submission.pool)
                        .command_buffer_count(1),
                )
                .map_err(vk_error)?[0];
            submission.fence = device
                .create_fence(&vk::FenceCreateInfo::default(), None)
                .map_err(vk_error)?;
            if window {
                submission.available = device
                    .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
                    .map_err(vk_error)?;
            }
            if gpu.timestamp_bits > 0 {
                submission.timestamps = device
                    .create_query_pool(
                        &vk::QueryPoolCreateInfo::default()
                            .query_count(2)
                            .query_type(vk::QueryType::TIMESTAMP),
                        None,
                    )
                    .map_err(vk_error)?;
            }
        }
        Ok(submission)
    }

    fn wait(&mut self, timeout: u64) -> Result<()> {
        if self.pending {
            unsafe {
                self.gpu
                    .device
                    .wait_for_fences(&[self.fence], true, timeout)
            }
            .map_err(vk_error)?;
            self.pending = false;
        }
        Ok(())
    }

    fn begin(&self) -> Result<vk::CommandBuffer> {
        unsafe {
            self.gpu
                .device
                .reset_command_pool(self.pool, vk::CommandPoolResetFlags::empty())
                .map_err(vk_error)?;
            self.gpu
                .device
                .begin_command_buffer(
                    self.cmd,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(vk_error)?;
        }
        Ok(self.cmd)
    }

    fn submit(&mut self, signal: Option<vk::Semaphore>) -> Result<()> {
        let commands = [self.cmd];
        let available = [self.available];
        let stage = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
        let complete = [signal.unwrap_or_default()];
        let mut info = vk::SubmitInfo::default().command_buffers(&commands);
        if signal.is_some() {
            info = info
                .wait_semaphores(&available)
                .wait_dst_stage_mask(&stage)
                .signal_semaphores(&complete);
        }
        unsafe {
            self.gpu
                .device
                .end_command_buffer(self.cmd)
                .map_err(vk_error)?;
            self.gpu
                .device
                .reset_fences(&[self.fence])
                .map_err(vk_error)?;
            self.gpu
                .device
                .queue_submit(self.gpu.queue, &[info], self.fence)
                .map_err(vk_error)?;
        }
        self.pending = true;
        Ok(())
    }
}

impl Drop for Submission {
    fn drop(&mut self) {
        let gpu = &self.gpu.device;
        unsafe {
            if self.timestamps != vk::QueryPool::null() {
                gpu.destroy_query_pool(self.timestamps, None);
            }
            if self.available != vk::Semaphore::null() {
                gpu.destroy_semaphore(self.available, None);
            }
            if self.fence != vk::Fence::null() {
                gpu.destroy_fence(self.fence, None);
            }
            if self.pool != vk::CommandPool::null() {
                gpu.destroy_command_pool(self.pool, None);
            }
        }
    }
}

fn vk_error(code: vk::Result) -> Error {
    match code {
        vk::Result::ERROR_DEVICE_LOST => Error::DeviceLost,
        vk::Result::ERROR_OUT_OF_DATE_KHR => Error::SurfaceOutdated,
        vk::Result::ERROR_SURFACE_LOST_KHR => Error::SurfaceLost,
        vk::Result::TIMEOUT | vk::Result::NOT_READY => Error::Busy,
        code => Error::Backend(format!("Vulkan error ({})", code.as_raw())),
    }
}
