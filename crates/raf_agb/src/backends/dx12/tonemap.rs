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
use crate::backends::resolve::{ResolveParams, ResolveState, SOURCE};
use crate::{Error, Result};

struct DepthResolve {
    state: ResolveState,
    params: ID3D12Resource,
    banks: ID3D12Resource,
    history_bytes: u64,
}

pub(super) const HDR_SOURCE_STATE: D3D12_RESOURCE_STATES =
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
pub(super) struct TonemapPass {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    heaps: [Option<ID3D12DescriptorHeap>; 1],
    srv: D3D12_GPU_DESCRIPTOR_HANDLE,
    depth: Option<DepthResolve>,
}

impl TonemapPass {
    pub fn new(device: &ID3D12Device, mode: Option<u64>) -> Result<Self> {
        let depth = if let Some(history_bytes) = mode {
            Some(DepthResolve {
                state: ResolveState::default(),
                params: super::buffer(
                    device,
                    512,
                    D3D12_HEAP_TYPE_UPLOAD,
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                )?,
                banks: super::memory::history_buffer(device, history_bytes.max(16))?,
                history_bytes,
            })
        } else {
            None
        };
        let source = if depth.is_some() {
            SOURCE
        } else {
            crate::TONEMAP_SHADER
        };
        let root = root_signature(device, depth.is_some())
            .map_err(|error| step("root signature", error))?;
        let shader = ShaderSource::new(source, naga::back::hlsl::ShaderModel::V5_0)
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
            if depth.is_some() { 2 } else { 1 },
            D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
        )
        .map_err(|error| step("source heap", error))?;
        let srv = unsafe { srv_heap.GetGPUDescriptorHandleForHeapStart() };
        Ok(Self {
            root,
            depth,
            pipeline,
            heaps: [Some(srv_heap)],
            srv,
        })
    }

    pub fn mode(&self) -> Option<u64> {
        self.depth.as_ref().map(|d| d.history_bytes)
    }

    pub fn prepare(
        &mut self,
        frame: &crate::Frame,
        extent: [u32; 2],
        camera: &mut crate::RasterUniforms,
    ) -> Result<u64> {
        let Some(d) = &mut self.depth else {
            return Ok(0);
        };
        let params = d.state.prepare(frame, extent, camera, d.history_bytes > 0);
        let len = size_of::<ResolveParams>();
        super::write(
            &d.params,
            |dst| dst.copy_from_slice(bytemuck::bytes_of(&params)),
            len,
        )?;
        Ok(len as u64)
    }

    /// Writes the scene source view. The source is either the HDR target or the
    /// HDR filter source.
    pub fn bind_source(
        &self,
        device: &ID3D12Device,
        source: &ID3D12Resource,
        depth: &ID3D12Resource,
    ) {
        let Some(heap) = self.heaps[0].as_ref() else {
            return;
        };
        unsafe {
            device.CreateShaderResourceView(
                source,
                Some(&source_view()),
                heap.GetCPUDescriptorHandleForHeapStart(),
            );
            if self.depth.is_some() {
                let mut view = source_view();
                view.Format = DXGI_FORMAT_R32_FLOAT;
                let mut dst = heap.GetCPUDescriptorHandleForHeapStart();
                dst.ptr += device
                    .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
                    as usize;
                device.CreateShaderResourceView(depth, Some(&view), dst);
            }
        }
    }

    pub fn record(
        &self,
        list: &ID3D12GraphicsCommandList,
        target: D3D12_CPU_DESCRIPTOR_HANDLE,
        extent: [u32; 2],
        params: [f32; 4],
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
        unsafe {
            list.RSSetViewports(&[viewport]);
            list.RSSetScissorRects(&[scissor]);
            list.OMSetRenderTargets(1, Some(&target), false, None);
            list.SetGraphicsRootSignature(&self.root);
            list.SetDescriptorHeaps(&self.heaps);
            list.SetGraphicsRoot32BitConstants(0, 4, params.as_ptr().cast(), 0);
            list.SetGraphicsRootDescriptorTable(1, self.srv);
            if let Some(d) = &self.depth {
                if d.history_bytes > 0 {
                    // Make last frame's writes visible before switching banks.
                    list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
                        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                        Anonymous: D3D12_RESOURCE_BARRIER_0 {
                            UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER::default()),
                        },
                    }]);
                }
                list.SetGraphicsRootUnorderedAccessView(2, d.banks.GetGPUVirtualAddress());
                list.SetGraphicsRootConstantBufferView(3, d.params.GetGPUVirtualAddress());
            }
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

fn root_signature(device: &ID3D12Device, depth: bool) -> Result<ID3D12RootSignature> {
    // Naga maps the WGSL uniform at @binding(0) to b0 and the source texture at
    // @binding(1) to t1. The table must match the compiled shader exactly or
    // pipeline creation fails with E_INVALIDARG.
    let mut range = descriptor_range(1);
    if depth {
        range.NumDescriptors = 2;
    }
    let root_buffer = |ty, register| D3D12_ROOT_PARAMETER {
        ParameterType: ty,
        ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR {
                ShaderRegister: register,
                RegisterSpace: 0,
            },
        },
    };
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
        root_buffer(D3D12_ROOT_PARAMETER_TYPE_UAV, 3),
        root_buffer(D3D12_ROOT_PARAMETER_TYPE_CBV, 4),
    ];
    pipeline::create_root_signature(
        device,
        &D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: if depth { 4 } else { 2 },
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
