use std::{
    mem::{size_of, size_of_val},
    ptr, slice,
};

use windows::Win32::Graphics::Direct3D12::*;

use super::{
    buffer, dx_error, memory::copy_from_upload_at, transition, Dx12, Resident, COLOR,
    GEOMETRY_STATE,
};
use crate::{Instance, ResourcePatch, Result, Vertex};

/// Smallest upload allocation kept across frames. The batch grows it to the
/// admitted set instead of allocating one upload buffer per range.
const MIN_PATCH_STAGING: u64 = 64 * 1024;

/// Upload heap and command recording reused by every frame patch batch.
///
/// A batch opens the command list once, records every admitted range and
/// submits it exactly once. [`flush`] waits for that submission before the
/// upload cursor is reset, so the allocation is only replaced when the declared
/// slot capacities outgrow it.
pub(super) struct Batch {
    staging: Option<ID3D12Resource>,
    capacity: u64,
    used: u64,
    open: bool,
}

impl Batch {
    pub(super) fn new() -> Self {
        Self {
            staging: None,
            capacity: 0,
            used: 0,
            open: false,
        }
    }
}

pub(super) fn record(
    backend: &mut Dx12,
    resident: &Resident,
    patch: ResourcePatch<'_>,
) -> Result<()> {
    let alignment = u64::from(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT);
    let bytes = patch.staging_bytes(alignment);
    if backend.patch_batch.used.saturating_add(bytes) > backend.patch_batch.capacity {
        // The recorded copy references the upload resource, so the batch must
        // complete before the allocation can be replaced.
        flush(backend)?;
        reserve(backend, bytes)?;
    }
    let base = backend.patch_batch.used;
    {
        let staging = backend
            .patch_batch
            .staging
            .as_ref()
            .ok_or(crate::Error::Invalid("patch staging is not allocated"))?;
        fill(staging, base, patch, bytes)?;
    }
    if !backend.patch_batch.open {
        backend.begin()?;
        backend.patch_batch.open = true;
    }
    let staging = backend
        .patch_batch
        .staging
        .as_ref()
        .ok_or(crate::Error::Invalid("patch staging is not allocated"))?;
    let (resource, state, upload) = match patch {
        ResourcePatch::Vertices { first, data } => (
            &resident.geometry,
            GEOMETRY_STATE,
            Copy::Buffer {
                offset: u64::from(first) * size_of::<Vertex>() as u64,
                source: base,
                bytes: size_of_val(data) as u64,
            },
        ),
        ResourcePatch::Instances { first, data } => (
            &resident.geometry,
            GEOMETRY_STATE,
            Copy::Buffer {
                offset: u64::from(resident.vertices[0].SizeInBytes)
                    + u64::from(first) * size_of::<Instance>() as u64,
                source: base,
                bytes: size_of_val(data) as u64,
            },
        ),
        ResourcePatch::Mesh {
            vertex_first,
            vertices,
            index_first,
            indices,
        } => (
            &resident.geometry,
            GEOMETRY_STATE,
            Copy::Mesh {
                vertex_offset: u64::from(vertex_first) * size_of::<Vertex>() as u64,
                vertex_bytes: size_of_val(vertices) as u64,
                source: base,
                index_offset: u64::from(resident.vertices[0].SizeInBytes)
                    + u64::from(resident.vertices[1].SizeInBytes)
                    + u64::from(index_first) * size_of::<u32>() as u64,
                index_bytes: size_of_val(indices) as u64,
            },
        ),
        ResourcePatch::Texture {
            index,
            origin,
            size,
            ..
        } => (
            &resident.textures[index as usize],
            D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
            Copy::Image {
                source: base,
                origin,
                size,
            },
        ),
    };
    unsafe {
        transition(
            &backend.list,
            resource,
            state,
            D3D12_RESOURCE_STATE_COPY_DEST,
        );
        match upload {
            Copy::Buffer {
                offset,
                source,
                bytes,
            } => {
                backend
                    .list
                    .CopyBufferRegion(resource, offset, staging, source, bytes);
            }
            Copy::Mesh {
                vertex_offset,
                vertex_bytes,
                source,
                index_offset,
                index_bytes,
            } => {
                backend.list.CopyBufferRegion(
                    resource,
                    vertex_offset,
                    staging,
                    source,
                    vertex_bytes,
                );
                backend.list.CopyBufferRegion(
                    resource,
                    index_offset,
                    staging,
                    source + vertex_bytes,
                    index_bytes,
                );
            }
            Copy::Image {
                source,
                origin,
                size: [width, height],
            } => {
                let layout = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: source,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: COLOR,
                        Width: width,
                        Height: height,
                        Depth: 1,
                        RowPitch: (bytes / u64::from(height)) as u32,
                    },
                };
                copy_from_upload_at(&backend.list, resource, staging, layout, origin);
            }
        }
        transition(
            &backend.list,
            resource,
            D3D12_RESOURCE_STATE_COPY_DEST,
            state,
        );
    }
    backend.patch_batch.used = base + bytes;
    Ok(())
}

/// Submits the open batch and waits for its fence.
pub(super) fn flush(backend: &mut Dx12) -> Result<()> {
    if !backend.patch_batch.open {
        return Ok(());
    }
    // Close first so an error path can never submit the same batch twice.
    backend.patch_batch.open = false;
    backend.patch_batch.used = 0;
    backend.submit()?;
    backend.wait_for_fence()
}

/// Grows the upload allocation to the admitted set. The previous batch already
/// completed, so replacing the resource never invalidates a recorded command.
pub(super) fn reserve(backend: &mut Dx12, need: u64) -> Result<()> {
    let capacity = need
        .max(backend.patch_batch.capacity.saturating_mul(2))
        .max(MIN_PATCH_STAGING);
    let staging = buffer(
        &backend.device,
        capacity,
        D3D12_HEAP_TYPE_UPLOAD,
        D3D12_RESOURCE_STATE_GENERIC_READ,
    )?;
    backend.patch_batch.staging = Some(staging);
    backend.patch_batch.capacity = capacity;
    backend.patch_batch.used = 0;
    Ok(())
}

fn fill(staging: &ID3D12Resource, base: u64, patch: ResourcePatch<'_>, bytes: u64) -> Result<()> {
    let mut address = ptr::null_mut();
    let empty = D3D12_RANGE { Begin: 0, End: 0 };
    unsafe {
        staging
            .Map(0, Some(&empty), Some(&mut address))
            .map_err(dx_error)?;
        // Upload heap memory is mapped for the lifetime of this copy only.
        let mapped =
            slice::from_raw_parts_mut(address.cast::<u8>().add(base as usize), bytes as usize);
        match patch {
            ResourcePatch::Vertices { data, .. } => {
                mapped.copy_from_slice(bytemuck::cast_slice(data));
            }
            ResourcePatch::Instances { data, .. } => {
                mapped.copy_from_slice(bytemuck::cast_slice(data));
            }
            ResourcePatch::Mesh {
                vertices, indices, ..
            } => {
                let vertices: &[u8] = bytemuck::cast_slice(vertices);
                let indices: &[u8] = bytemuck::cast_slice(indices);
                mapped[..vertices.len()].copy_from_slice(vertices);
                mapped[vertices.len()..vertices.len() + indices.len()].copy_from_slice(indices);
            }
            ResourcePatch::Texture {
                size: [width, height],
                rgba,
                ..
            } => {
                let row = width as usize * 4;
                let pitch = mapped.len() / height as usize;
                for (target, source) in mapped.chunks_exact_mut(pitch).zip(rgba.chunks_exact(row)) {
                    target[..row].copy_from_slice(source);
                }
            }
        }
        staging.Unmap(0, None);
    }
    Ok(())
}

enum Copy {
    Buffer {
        offset: u64,
        source: u64,
        bytes: u64,
    },
    Mesh {
        vertex_offset: u64,
        vertex_bytes: u64,
        source: u64,
        index_offset: u64,
        index_bytes: u64,
    },
    Image {
        source: u64,
        origin: [u32; 2],
        size: [u32; 2],
    },
}
