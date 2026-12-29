//! Direct3D 12 sampled-texture upload with a CPU box-filtered mip chain.
//!
//! Other native executors generate a mip chain for sampled images; Direct3D 12
//! previously uploaded a single level, so minified signs and labels aliased.
//! Mip levels are generated deterministically on the CPU (box filter, alpha
//! weighted average) and uploaded together with the base level.
use windows::Win32::Graphics::Direct3D12::*;

use super::{memory, COLOR};
use crate::Result;

pub(super) struct PreparedTexture {
    pub(super) image: ID3D12Resource,
    pub(super) staging: ID3D12Resource,
    copies: Vec<(D3D12_PLACED_SUBRESOURCE_FOOTPRINT, u32)>,
}

impl PreparedTexture {
    /// Records one CopyTextureRegion per mip level into the command list.
    pub(super) unsafe fn record_copies(&self, list: &ID3D12GraphicsCommandList) {
        for (layout, subresource) in &self.copies {
            unsafe {
                memory::copy_subresource_from_upload(list, &self.image, &self.staging, *layout, *subresource);
            }
        }
    }
}

/// Number of mip levels for an image of this size.
pub(super) fn mip_count([w, h]: [u32; 2]) -> u32 {
    let mut count = 1;
    let mut size = w.max(h).max(1);
    while size > 1 {
        size /= 2;
        count += 1;
    }
    count
}

/// Builds the full mip chain from RGBA8 level 0 pixels. Dimensions always
/// halve toward 1; each texel is the average of the 2x2 source block.
pub(super) fn mip_chain(rgba: &[u8], [w, h]: [u32; 2]) -> Vec<(Vec<u8>, u32, u32)> {
    let mut levels = Vec::new();
    let mut current: Vec<u8> = rgba.to_vec();
    let mut cw = w.max(1);
    let mut ch = h.max(1);
    while cw > 1 || ch > 1 {
        let nw = (cw / 2).max(1);
        let nh = (ch / 2).max(1);
        let mut next = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh {
            for x in 0..nw {
                let mut acc = [0u32; 4];
                let mut total = 0u32;
                for oy in 0..2 {
                    let sy = (y * 2 + oy).min(ch - 1);
                    for ox in 0..2 {
                        let sx = (x * 2 + ox).min(cw - 1);
                        let index = ((sy * cw + sx) * 4) as usize;
                        if index + 4 <= current.len() {
                            for c in 0..4 {
                                acc[c] += u32::from(current[index + c]);
                            }
                            total += 1;
                        }
                    }
                }
                let dst = ((y * nw + x) * 4) as usize;
                if total > 0 {
                    for c in 0..4 {
                        next[dst + c] = ((acc[c] + total / 2) / total) as u8;
                    }
                }
            }
        }
        levels.push((next.clone(), nw, nh));
        current = next;
        cw = nw;
        ch = nh;
    }
    levels
}

/// Creates the mipmapped image, its upload buffer and the per-mip copy plan.
pub(super) fn prepare(
    device: &ID3D12Device,
    texture: &crate::workload::Texture,
) -> Result<PreparedTexture> {
    let [w, h] = [texture.size[0].max(1), texture.size[1].max(1)];
    let generate = texture.mipmaps && mip_count([w, h]) > 1;
    let mips = if generate { mip_count([w, h]) } else { 1 };
    let desc = memory::texture_with_mips([w, h], mips as u16, COLOR, D3D12_RESOURCE_FLAG_NONE);
    let image = memory::image_mips(
        device,
        [w, h],
        mips as u16,
        COLOR,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_COPY_DEST,
    )?;
    let levels: Vec<(Vec<u8>, u32, u32)> = if generate {
        mip_chain(&texture.rgba, [w, h])
    } else {
        Vec::new()
    };
    let mut layouts: Vec<D3D12_PLACED_SUBRESOURCE_FOOTPRINT> =
        vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); mips as usize];
    let mut rows: Vec<u32> = vec![0; mips as usize];
    let mut row_bytes: Vec<u64> = vec![0; mips as usize];
    let mut total: u64 = 0;
    unsafe {
        device.GetCopyableFootprints(
            &desc,
            0,
            mips,
            0,
            Some(layouts.as_mut_ptr()),
            Some(rows.as_mut_ptr()),
            Some(row_bytes.as_mut_ptr()),
            Some(&mut total),
        );
    }
    let total = total.max(16);
    let staging = memory::buffer(
        device,
        total,
        D3D12_HEAP_TYPE_UPLOAD,
        D3D12_RESOURCE_STATE_GENERIC_READ,
    )?;
    let mut copies = Vec::with_capacity(mips as usize);
    let base_w = w as usize;
    memory::write(
        &staging,
        |mapped| {
            // Level 0
            let layout = layouts[0];
            let pitch = layout.Footprint.RowPitch as usize;
            let offset = layout.Offset as usize;
            let row = (w * 4) as usize;
            for y in 0..h as usize {
                let src = y * base_w * 4;
                let dst = offset + y * pitch;
                if src + row <= texture.rgba.len() && dst + row <= mapped.len() {
                    mapped[dst..dst + row].copy_from_slice(&texture.rgba[src..src + row]);
                }
            }
            // Generated levels
            for (level_index, (pixels, lw, lh)) in levels.iter().enumerate() {
                let index = level_index + 1;
                if index >= mips as usize {
                    break;
                }
                let layout = layouts[index];
                let pitch = layout.Footprint.RowPitch as usize;
                let offset = layout.Offset as usize;
                let row = (*lw * 4) as usize;
                for y in 0..*lh as usize {
                    let src = y * row;
                    let dst = offset + y * pitch;
                    if src + row <= pixels.len() && dst + row <= mapped.len() {
                        mapped[dst..dst + row].copy_from_slice(&pixels[src..src + row]);
                    }
                }
            }
        },
        total as usize,
    )?;
    for (subresource, layout) in layouts.into_iter().enumerate() {
        copies.push((layout, subresource as u32));
    }
    Ok(PreparedTexture {
        image,
        staging,
        copies,
    })
}
