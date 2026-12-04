//! Shared HDR tonemap pass for the Direct3D 12 executor.
//!
//! Scene geometry renders linear radiance into an `R16G16B16A16_FLOAT` target.
//! One fullscreen triangle applies exposure, the optional legacy shoulder and
//! the sRGB transfer into the presentation/capture target. Overlays then draw
//! in the same color pass without passing through the tonemap.

use std::mem::size_of;

use windows::Win32::Graphics::{
    Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, Direct3D12::*, Dxgi::Common::*,
};

use super::{
    heap,
    pipeline::{self, RasterFormats, RasterState, ShaderSource},
    COLOR, DEPTH,
};
use crate::{Error, Result};

pub(super) const HDR_SOURCE_STATE: D3D12_RESOURCE_STATES =
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
pub(super) struct TonemapPass {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    heaps: [Option<ID3D12DescriptorHeap>; 1],
    srv: D3D12_GPU_DESCRIPTOR_HANDLE,
}

impl TonemapPass {
    pub fn new(device: &ID3D12Device) -> Result<Self> {
        let root = root_signature(device).map_err(|error| step("root signature", error))?;
        let shader = ShaderSource::new(crate::TONEMAP_SHADER, naga::back::hlsl::ShaderModel::V5_0)
            .map_err(|error| step("shader source", error))?;
        let vertex = shader
            .blob("vs_main", c"vs_5_0")
            .map_err(|error| step("vertex shader", error))?;
        let pixel = shader
            .blob("fs_main", c"ps_5_0")
            .map_err(|error| step("pixel shader", error))?;
        let pipeline = pipeline::raster_pipeline(
            device,
            &root,
            &vertex,
            &pixel,
            RasterFormats {
                color: COLOR,
                depth: DEPTH,
            },
            RasterState {
                color: true,
                depth_test: false,
                depth_write: false,
                vertex_stream: false,
                blend: false,
                cull: D3D12_CULL_MODE_NONE,
            },
        )
        .map_err(|error| step("pipeline state", error))?;
        let srv_heap = heap(
            device,
            D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            1,
            D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
        )
        .map_err(|error| step("source heap", error))?;
        let srv = unsafe { srv_heap.GetGPUDescriptorHandleForHeapStart() };
        Ok(Self {
            root,
            pipeline,
            heaps: [Some(srv_heap)],
            srv,
        })
    }

    /// Writes the scene source view. The source is either the HDR target or the
    /// HDR filter source.
    pub fn bind_source(&self, device: &ID3D12Device, source: &ID3D12Resource) {
        let Some(heap) = self.heaps[0].as_ref() else {
            return;
        };
        unsafe {
            device.CreateShaderResourceView(
                source,
                Some(&source_view()),
                heap.GetCPUDescriptorHandleForHeapStart(),
            );
        }
    }

    pub fn record(
        &self,
        list: &ID3D12GraphicsCommandList,
        target: D3D12_CPU_DESCRIPTOR_HANDLE,
        extent: [u32; 2],
        exposure: f32,
        improved: bool,
    ) {
        let viewport = D3D12_VIEWPORT {
            Width: extent[0] as f32,
            Height: extent[1] as f32,
            MaxDepth: 1.0,
            ..Default::default()
        };
        let scissor = windows::Win32::Foundation::RECT {
            left: 0,
            top: 0,
            right: extent[0] as i32,
            bottom: extent[1] as i32,
        };
        let params = [exposure, if improved { 1.0 } else { 0.0 }, 0.0, 0.0];
        unsafe {
            list.RSSetViewports(&[viewport]);
            list.RSSetScissorRects(&[scissor]);
            list.OMSetRenderTargets(1, Some(&target), false, None);
            list.SetGraphicsRootSignature(&self.root);
            list.SetDescriptorHeaps(&self.heaps);
            list.SetGraphicsRoot32BitConstants(0, 4, params.as_ptr().cast(), 0);
            list.SetGraphicsRootDescriptorTable(1, self.srv);
            list.SetPipelineState(&self.pipeline);
            list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            list.DrawInstanced(3, 1, 0, 0);
        }
    }
}

fn source_view() -> D3D12_SHADER_RESOURCE_VIEW_DESC {
    D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV {
                MostDetailedMip: 0,
                MipLevels: 1,
                PlaneSlice: 0,
                ResourceMinLODClamp: 0.0,
            },
        },
    }
}

/// Labels a tonemap-construction failure with the Direct3D step that failed.
fn step(name: &str, error: Error) -> Error {
    match error {
        Error::Backend(message) => Error::Backend(format!("tonemap {name}: {message}")),
        other => Error::Backend(format!("tonemap {name}: {other}")),
    }
}

fn descriptor_range(register: u32) -> D3D12_DESCRIPTOR_RANGE {
    D3D12_DESCRIPTOR_RANGE {
        RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
        NumDescriptors: 1,
        BaseShaderRegister: register,
        RegisterSpace: 0,
        OffsetInDescriptorsFromTableStart: 0,
    }
}

fn root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature> {
    // Naga maps the WGSL uniform at @binding(0) to b0 and the source texture at
    // @binding(1) to t1. The table must match the compiled shader exactly or
    // pipeline creation fails with E_INVALIDARG.
    let range = descriptor_range(1);
    let parameters = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Constants: D3D12_ROOT_CONSTANTS {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
                    Num32BitValues: 4,
                },
            },
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                    NumDescriptorRanges: 1,
                    pDescriptorRanges: &range,
                },
            },
        },
    ];
    pipeline::create_root_signature(
        device,
        &D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: parameters.len() as u32,
            pParameters: parameters.as_ptr(),
            NumStaticSamplers: 0,
            pStaticSamplers: std::ptr::null(),
            Flags: D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT,
        },
    )
}

fn _assert_layout() {
    let _ = size_of::<D3D12_ROOT_PARAMETER>();
    let _ = HDR_SOURCE_STATE;
}
