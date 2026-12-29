//! Bounded local spot-light shadow atlas for the Direct3D 12 executor.
//!
//! Mirrors the Vulkan atlas: one 2048 squared depth image with sixteen 512
//! squared viewports, one retained caster batch list and slot-specific vertex
//! entries that read their light matrix from the shared record table.

use std::mem::size_of;

use windows::Win32::{
    Foundation::RECT,
    Graphics::{Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, Direct3D12::*, Dxgi::Common::*},
};

use super::{
    memory::{depth_image, transition},
    pipeline::{self, RasterFormats, RasterState, ShaderSource},
    Resident, COLOR, DEPTH,
};
use crate::{DrawMode, Result, LOCAL_SHADOW_ATLAS_SIDE, LOCAL_SHADOW_RECORD_VECS};

const SHADOW_SOURCE: &str = concat!(
    include_str!("../../shaders/draw.wgsl"),
    include_str!("../../shaders/shadow.wgsl"),
);
const MAP_RESOURCE_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R32_TYPELESS;
const MAP_DEPTH_FORMAT: DXGI_FORMAT = DXGI_FORMAT_D32_FLOAT;
const MAP_SAMPLE_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R32_FLOAT;
const MAP_STATE: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
const TILE_SIDE: u32 = crate::LOCAL_SHADOW_TILE_SIDE;
const RECORDS_BYTES: usize = LOCAL_SHADOW_RECORD_VECS * size_of::<[f32; 4]>();

pub(super) const fn records_bytes() -> u64 {
    RECORDS_BYTES as u64
}

pub(super) const fn atlas_bytes() -> u64 {
    crate::local_shadow_atlas_bytes(LOCAL_SHADOW_ATLAS_SIDE)
}

/// Fixed atlas image, DSV, record table and (when the adapter supports a
/// sampled depth format) the four caster pipelines.
pub(super) struct LocalShadowPass {
    map: ID3D12Resource,
    _dsv_heap: ID3D12DescriptorHeap,
    dsv: D3D12_CPU_DESCRIPTOR_HANDLE,
    records: ID3D12Resource,
    caster: [Option<ID3D12PipelineState>; crate::LOCAL_SHADOW_MAX_LIGHTS],
    last_records: Option<[[f32; 4]; LOCAL_SHADOW_RECORD_VECS]>,
    last_key: Option<u64>,
    supported: bool,
}

impl LocalShadowPass {
    pub fn new(
        device: &ID3D12Device,
        root: &ID3D12RootSignature,
        supports_depth: bool,
    ) -> Result<Self> {
        let map = depth_image(
            device,
            [LOCAL_SHADOW_ATLAS_SIDE; 2],
            MAP_RESOURCE_FORMAT,
            MAP_DEPTH_FORMAT,
            MAP_STATE,
        )?;
        let dsv_heap = super::heap(
            device,
            D3D12_DESCRIPTOR_HEAP_TYPE_DSV,
            1,
            D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
        )?;
        let dsv = unsafe { dsv_heap.GetCPUDescriptorHandleForHeapStart() };
        let dsv_desc = D3D12_DEPTH_STENCIL_VIEW_DESC {
            Format: MAP_DEPTH_FORMAT,
            ViewDimension: D3D12_DSV_DIMENSION_TEXTURE2D,
            Flags: D3D12_DSV_FLAG_NONE,
            Anonymous: D3D12_DEPTH_STENCIL_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_DSV { MipSlice: 0 },
            },
        };
        unsafe { device.CreateDepthStencilView(&map, Some(&dsv_desc), dsv) };
        let records = super::buffer(
            device,
            records_bytes(),
            D3D12_HEAP_TYPE_UPLOAD,
            D3D12_RESOURCE_STATE_GENERIC_READ,
        )?;
        super::write(&records, |mapped| mapped.fill(0), RECORDS_BYTES)?;
        let mut caster: [Option<ID3D12PipelineState>; crate::LOCAL_SHADOW_MAX_LIGHTS] =
            std::array::from_fn(|_| None);
        if supports_depth {
            let source = ShaderSource::new(SHADOW_SOURCE, naga::back::hlsl::ShaderModel::V5_1)?;
            let formats = RasterFormats {
                color: COLOR,
                depth: DEPTH,
            };
            for (slot, pipeline) in caster.iter_mut().enumerate() {
                let (entry, profile) = match slot {
                    0 => ("local_shadow_depth_0", c"vs_5_1"),
                    1 => ("local_shadow_depth_1", c"vs_5_1"),
                    2 => ("local_shadow_depth_2", c"vs_5_1"),
                    _ => ("local_shadow_depth_3", c"vs_5_1"),
                };
                *pipeline = Some(pipeline::raster_pipeline(
                    device,
                    root,
                    &source.blob(entry, profile)?,
                    &source.blob("shadow_caster", c"ps_5_1")?,
                    formats,
                    RasterState {
                        color: false,
                        depth_test: true,
                        depth_write: true,
                        vertex_stream: true,
                        blend: false,
                        cull: D3D12_CULL_MODE_NONE,
                    },
                )?);
            }
        }
        Ok(Self {
            map,
            _dsv_heap: dsv_heap,
            dsv,
            records,
            caster,
            last_records: None,
            last_key: None,
            supported: supports_depth,
        })
    }

    pub fn supported(&self) -> bool {
        self.supported
    }

    pub fn bytes(&self) -> u64 {
        atlas_bytes()
    }

    /// Uploads the fixed record table when it changed.
    pub fn prepare(&mut self, records: &[[f32; 4]; LOCAL_SHADOW_RECORD_VECS]) -> Result<u64> {
        if self.last_records.as_ref() == Some(records) {
            return Ok(0);
        }
        super::write(
            &self.records,
            |mapped| {
                mapped[..RECORDS_BYTES].copy_from_slice(bytemuck::cast_slice(records.as_slice()))
            },
            RECORDS_BYTES,
        )?;
        self.last_records = Some(*records);
        Ok(RECORDS_BYTES as u64)
    }

    /// Writes the atlas SRV and record buffer SRV into the resident heap. The
    /// resident reserves two trailing descriptors for these bindings.
    pub unsafe fn write_descriptors(
        &self,
        device: &ID3D12Device,
        cpu_start: usize,
        descriptor_step: u64,
    ) {
        unsafe {
            device.CreateShaderResourceView(
                &self.map,
                Some(&view()),
                D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu_start },
            );
            super::raw_buffer_view(
                device,
                &self.records,
                records_bytes(),
                D3D12_CPU_DESCRIPTOR_HANDLE {
                    ptr: cpu_start + descriptor_step as usize,
                },
            );
        }
    }

    /// Draws the retained caster list into each active tile. The whole atlas
    /// is cleared once; tile viewports and scissor rectangles prevent overlap.
    pub unsafe fn record(
        &mut self,
        list: &ID3D12GraphicsCommandList,
        root: &ID3D12RootSignature,
        resident: &Resident,
        count: u32,
        content_key: u64,
    ) -> u32 {
        if self.last_key == Some(content_key)
            || count == 0
            || resident.local_shadow_batches.is_empty()
        {
            return 0;
        }
        let count = count.min(crate::LOCAL_SHADOW_MAX_LIGHTS as u32);
        let mut draws = 0;
        unsafe {
            transition(list, &self.map, MAP_STATE, D3D12_RESOURCE_STATE_DEPTH_WRITE);
            list.OMSetRenderTargets(0, None, false, Some(&self.dsv));
            list.ClearDepthStencilView(self.dsv, D3D12_CLEAR_FLAG_DEPTH, 1., 0, &[]);
            list.SetGraphicsRootSignature(root);
            list.SetDescriptorHeaps(&resident.heaps);
            list.SetGraphicsRootConstantBufferView(
                pipeline::ROOT_MATERIAL_CBV,
                resident.material_address,
            );
            list.SetGraphicsRootDescriptorTable(
                pipeline::ROOT_LOCAL_SHADOW_TABLE,
                D3D12_GPU_DESCRIPTOR_HANDLE {
                    ptr: resident.local_shadow_table,
                },
            );
            list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            pipeline::bind_geometry(list, resident);
            for slot in 0..count {
                let Some(pipeline) = self.caster[slot as usize].as_ref() else {
                    continue;
                };
                let x = (slot % 2) * TILE_SIDE;
                let y = (slot / 2) * TILE_SIDE;
                let viewport = D3D12_VIEWPORT {
                    TopLeftX: x as f32,
                    TopLeftY: y as f32,
                    Width: TILE_SIDE as f32,
                    Height: TILE_SIDE as f32,
                    MaxDepth: 1.,
                    ..Default::default()
                };
                let scissor = RECT {
                    left: x as i32,
                    top: y as i32,
                    right: (x + TILE_SIDE) as i32,
                    bottom: (y + TILE_SIDE) as i32,
                };
                list.RSSetViewports(&[viewport]);
                list.RSSetScissorRects(&[scissor]);
                list.SetPipelineState(pipeline);
                let mut texture = u32::MAX;
                for batch in resident
                    .local_shadow_batches
                    .iter()
                    .filter(|batch| batch.mode == DrawMode::Scene)
                {
                    if batch.texture_group != texture {
                        texture = batch.texture_group;
                        let group = batch
                            .texture_group
                            .min(resident.descriptor_groups.saturating_sub(1));
                        list.SetGraphicsRootDescriptorTable(
                            pipeline::ROOT_MATERIAL_TABLE,
                            D3D12_GPU_DESCRIPTOR_HANDLE {
                                ptr: resident.descriptor_start
                                    + u64::from(group)
                                        * u64::from(pipeline::MATERIAL_TEXTURE_DESCRIPTORS)
                                        * resident.descriptor_step,
                            },
                        );
                    }
                    pipeline::draw_batch(list, batch);
                    draws += 1;
                }
            }
            transition(list, &self.map, D3D12_RESOURCE_STATE_DEPTH_WRITE, MAP_STATE);
        }
        self.last_key = Some(content_key);
        draws
    }
}

fn view() -> D3D12_SHADER_RESOURCE_VIEW_DESC {
    D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: MAP_SAMPLE_FORMAT,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV {
                MostDetailedMip: 0,
                MipLevels: 1,
                PlaneSlice: 0,
                ResourceMinLODClamp: 0.,
            },
        },
    }
}
