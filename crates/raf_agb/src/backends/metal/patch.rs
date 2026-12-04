use std::mem::size_of;

use metal::*;
use objc::rc::autoreleasepool;

use super::{extent, finish, write_buffer, Metal, Resident, BLIT_ROW_ALIGNMENT};
use crate::{Backend, Error, Instance, ResourcePatch, Result, Vertex};

/// One frame's partial uploads on Metal.
///
/// Resident geometry and instances live in shared-storage buffers, so a patch
/// writes CPU memory in place and never needs an upload copy. Texture patches
/// still need a blit; every one of them is encoded into a single command buffer
/// that [`flush`] commits and waits for exactly once.
pub(super) struct Batch {
    open: bool,
    command: Option<CommandBuffer>,
    /// Shared staging buffers that must outlive the blit command buffer.
    staging: Vec<Buffer>,
}

impl Batch {
    pub(super) fn new() -> Self {
        Self {
            open: false,
            command: None,
            staging: Vec::new(),
        }
    }
}

pub(super) fn record(
    backend: &mut Metal,
    resident: &Resident,
    patch: ResourcePatch<'_>,
) -> Result<()> {
    if !backend.patch_batch.open {
        // Shared buffers are written by the CPU, so the previous frame must be
        // complete before the first write of the batch.
        backend.wait()?;
        backend.patch_batch.open = true;
    }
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
            let [width, height] = size;
            let row = width as usize * 4;
            let pitch = row.div_ceil(BLIT_ROW_ALIGNMENT) * BLIT_ROW_ALIGNMENT;
            let staging = backend.device.new_buffer(
                (pitch * height as usize) as u64,
                MTLResourceOptions::StorageModeShared,
            );
            for (y, source) in rgba.chunks_exact(row).enumerate() {
                write_buffer(&staging, y * pitch, source)?;
            }
            if backend.patch_batch.command.is_none() {
                backend.patch_batch.command =
                    Some(backend.queue.new_command_buffer().to_owned());
            }
            {
                let command = backend
                    .patch_batch
                    .command
                    .as_ref()
                    .ok_or(Error::Invalid("patch command buffer is not allocated"))?;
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
            }
            backend.patch_batch.staging.push(staging);
            Ok(())
        }),
    }
}

/// Commits the batch's blit command buffer and waits for it once.
///
/// Buffer patches need no GPU copy, so a batch of pure geometry only clears its
/// state here.
pub(super) fn flush(backend: &mut Metal) -> Result<()> {
    if !backend.patch_batch.open {
        return Ok(());
    }
    backend.patch_batch.open = false;
    if let Some(command) = backend.patch_batch.command.take() {
        command.commit();
        finish(&command)?;
    }
    backend.patch_batch.staging.clear();
    Ok(())
}
