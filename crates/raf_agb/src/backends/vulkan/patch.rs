use ash::vk;

use super::*;
use memory::{copy_region, transition, LayoutTransition};

/// Smallest staging allocation kept across frames.
///
/// The batch grows it to the admitted set instead of allocating one host
/// buffer per range; a steady frame reuses the same allocation forever.
const MIN_PATCH_STAGING: u64 = 64 * 1024;
/// Buffer copies need four-byte aligned offsets and sizes.
const PATCH_ALIGNMENT: u64 = 4;

fn align_up(value: u64) -> u64 {
    value.div_ceil(PATCH_ALIGNMENT) * PATCH_ALIGNMENT
}

/// Host-visible staging and command recording reused by every patch batch.
///
/// The draw continues recording in this command buffer and submits the copies
/// with the frame. The next batch waits for that frame before writing staging.
pub(super) struct Batch {
    staging: Option<Buffer>,
    capacity: u64,
    used: u64,
    cmd: vk::CommandBuffer,
    open: bool,
}

impl Batch {
    pub(super) fn new() -> Self {
        Self {
            staging: None,
            capacity: 0,
            used: 0,
            cmd: vk::CommandBuffer::null(),
            open: false,
        }
    }

    /// Leave the batch open until the caller has acquired a render target.
    pub(super) fn take_command(&mut self) -> Option<vk::CommandBuffer> {
        if !self.open {
            return None;
        }
        self.open = false;
        self.used = 0;
        Some(self.cmd)
    }
}

/// Byte layout of one patch inside the staging buffer.
struct Layout {
    /// Exact payload bytes of the patch.
    bytes: u64,
    /// Start of the index blob for a mesh-slot patch.
    index_offset: u64,
}

impl Layout {
    fn of(patch: ResourcePatch<'_>) -> Result<Self> {
        match patch {
            ResourcePatch::Vertices { data, .. } => Ok(Self {
                bytes: std::mem::size_of_val(data) as u64,
                index_offset: 0,
            }),
            ResourcePatch::Instances { data, .. } => Ok(Self {
                bytes: std::mem::size_of_val(data) as u64,
                index_offset: 0,
            }),
            ResourcePatch::Mesh {
                vertices, indices, ..
            } => {
                if vertices.is_empty() || indices.is_empty() {
                    return Err(crate::Error::Invalid("empty mesh slot patch"));
                }
                let vertex_bytes = std::mem::size_of_val(vertices) as u64;
                let index_offset = align_up(vertex_bytes);
                Ok(Self {
                    bytes: index_offset + std::mem::size_of_val(indices) as u64,
                    index_offset,
                })
            }
            ResourcePatch::Texture { rgba, .. } => Ok(Self {
                bytes: rgba.len() as u64,
                index_offset: 0,
            }),
        }
    }

    /// Bytes the staging cursor advances, padded so the next copy starts on an
    /// aligned offset.
    fn staged(&self) -> u64 {
        align_up(self.bytes)
    }
}

pub(super) fn record(
    backend: &mut Vulkan,
    resident: &Resident,
    patch: ResourcePatch<'_>,
) -> Result<()> {
    if let ResourcePatch::Texture { index, .. } = patch {
        if let Some(key) = resident.texture_keys.get(index as usize).copied() {
            // The cached pixels no longer match the bytes that were hashed.
            // A later packet with the old content must upload a fresh image.
            backend.invalidate_texture_cache(key);
        }
    }
    let layout = Layout::of(patch)?;
    if !backend.patch_batch.open {
        // The last draw can still be reading this staging allocation.
        backend.wait_render()?;
    }
    if backend.patch_batch.used.saturating_add(layout.staged()) > backend.patch_batch.capacity {
        // A recorded command references the old handle, so the batch must
        // complete before the staging allocation can be replaced.
        flush(backend)?;
        reserve(backend, layout.staged())?;
    }
    let base = backend.patch_batch.used;
    {
        let staging = backend
            .patch_batch
            .staging
            .as_mut()
            .ok_or(crate::Error::Invalid("patch staging is not allocated"))?;
        match patch {
            ResourcePatch::Vertices { data, .. } => {
                staging.write(base, bytemuck::cast_slice(data));
            }
            ResourcePatch::Instances { data, .. } => {
                staging.write(base, bytemuck::cast_slice(data));
            }
            ResourcePatch::Mesh {
                vertices, indices, ..
            } => {
                staging.write(base, bytemuck::cast_slice(vertices));
                staging.write(base + layout.index_offset, bytemuck::cast_slice(indices));
            }
            ResourcePatch::Texture { rgba, .. } => staging.write(base, rgba),
        }
    }
    if !backend.patch_batch.open {
        let cmd = backend.submit.begin()?;
        backend.patch_batch.cmd = cmd;
        backend.patch_batch.open = true;
    }
    let cmd = backend.patch_batch.cmd;
    let device = &backend.gpu.device;
    unsafe {
        match patch {
            ResourcePatch::Vertices { first, data } => copy_geometry(
                device,
                cmd,
                backend.patch_batch.staging.as_ref().unwrap().raw,
                base,
                resident.geometry.raw,
                u64::from(first) * size_of::<Vertex>() as u64,
                std::mem::size_of_val(data) as u64,
            ),
            ResourcePatch::Instances { first, data } => copy_geometry(
                device,
                cmd,
                backend.patch_batch.staging.as_ref().unwrap().raw,
                base,
                resident.geometry.raw,
                resident.instance_offset + u64::from(first) * size_of::<Instance>() as u64,
                std::mem::size_of_val(data) as u64,
            ),
            ResourcePatch::Mesh {
                vertex_first,
                vertices,
                index_first,
                indices,
            } => {
                let staging = backend.patch_batch.staging.as_ref().unwrap().raw;
                copy_geometry(
                    device,
                    cmd,
                    staging,
                    base,
                    resident.geometry.raw,
                    u64::from(vertex_first) * size_of::<Vertex>() as u64,
                    std::mem::size_of_val(vertices) as u64,
                );
                copy_geometry(
                    device,
                    cmd,
                    staging,
                    base + layout.index_offset,
                    resident.geometry.raw,
                    resident
                        .index_offset
                        .ok_or(crate::Error::Invalid("no index stream"))?
                        + u64::from(index_first) * size_of::<u32>() as u64,
                    std::mem::size_of_val(indices) as u64,
                );
            }
            ResourcePatch::Texture {
                index,
                origin,
                size,
                ..
            } => {
                let image = resident.textures[index as usize].raw;
                transition(device, cmd, image, LayoutTransition::PatchTexture);
                device.cmd_copy_buffer_to_image(
                    cmd,
                    backend.patch_batch.staging.as_ref().unwrap().raw,
                    image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &[copy_region(base, size).image_offset(vk::Offset3D {
                        x: origin[0] as i32,
                        y: origin[1] as i32,
                        z: 0,
                    })],
                );
                transition(device, cmd, image, LayoutTransition::Texture);
            }
        }
    }
    backend.patch_batch.used = base + layout.staged();
    Ok(())
}

/// Submits the open batch and waits for its fence.
///
/// Called before the command pool is reused, before any other submit and by
/// [`Vulkan::wait`]. A closed batch is a no-op, so every caller can invoke it
/// unconditionally.
pub(super) fn flush(backend: &mut Vulkan) -> Result<()> {
    if backend.patch_batch.take_command().is_none() {
        return Ok(());
    }
    backend.submit.submit(None)?;
    backend.wait_render()
}

/// Grows the staging allocation to the admitted set.
///
/// The previous batch already completed, so replacing the host buffer never
/// invalidates a recorded command. The cursor restarts at the new base.
pub(super) fn reserve(backend: &mut Vulkan, need: u64) -> Result<()> {
    let capacity = need
        .max(backend.patch_batch.capacity.saturating_mul(2))
        .max(MIN_PATCH_STAGING);
    let staging = Buffer::host(&backend.gpu, capacity, vk::BufferUsageFlags::TRANSFER_SRC)?;
    backend.patch_batch.staging = Some(staging);
    backend.patch_batch.capacity = capacity;
    backend.patch_batch.used = 0;
    Ok(())
}

unsafe fn copy_geometry(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    staging: vk::Buffer,
    source_offset: u64,
    geometry: vk::Buffer,
    offset: u64,
    size: u64,
) {
    unsafe {
        device.cmd_copy_buffer(
            cmd,
            staging,
            geometry,
            &[vk::BufferCopy {
                src_offset: source_offset,
                dst_offset: offset,
                size,
            }],
        );
        let barrier = vk::BufferMemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(
                vk::AccessFlags::VERTEX_ATTRIBUTE_READ
                    | vk::AccessFlags::INDEX_READ
                    | vk::AccessFlags::TRANSFER_WRITE,
            )
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .buffer(geometry)
            .offset(offset)
            .size(size);
        device.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::VERTEX_INPUT | vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            &[barrier],
            &[],
        );
    }
}
