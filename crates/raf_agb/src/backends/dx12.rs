mod filter;
mod local_shadow;
mod memory;
mod patch;
mod pipeline;
mod shadow;
mod texture;
mod tonemap;
mod viewport;
mod window;

use std::mem::size_of;

use windows::core::Interface;
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
    Graphics::{
        Direct3D::{D3D_FEATURE_LEVEL_11_0, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST},
        Direct3D12::*,
        Dxgi::{Common::*, *},
    },
    System::Threading::{CreateEventW, WaitForSingleObject, INFINITE},
};

use crate::{
    product::{
        BakedLighting, ClusterLights, Layer, BAKED_PAGE_BYTES, BAKED_PAGE_DIMENSION, BAKED_PROBE_VECS,
        BAKED_SLOT_TABLE_BYTES, CLUSTER_LIGHT_VECS, MAX_BAKED_PAGES, MAX_BAKED_PROBE_RECORDS,
        MAX_BAKED_PROBE_VOLUMES, MAX_CLUSTER_CELLS, MAX_CLUSTER_LIGHTS,
        MAX_CLUSTER_LIGHTS_PER_CELL,
    },
    AdapterInfo, Backend, Batch, Error, Frame, FrameMetrics, FramePlan, Instance, Output,
    RasterUniforms, ResourcePatch, Result, Vertex, Workload,
};

use memory::{buffer, copy_from_upload, copy_to_readback, footprint, image, transition, write};
use pipeline::{Pipelines, Stage};

const COLOR: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
const HDR_COLOR: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
const DEPTH: DXGI_FORMAT = DXGI_FORMAT_D32_FLOAT;
const LIST: D3D12_COMMAND_LIST_TYPE = D3D12_COMMAND_LIST_TYPE_DIRECT;
// Constant buffers must be 256-byte aligned and sized. The shader frame is
// `size_of::<RasterUniforms>()` bytes and grows with the hero light table.
const CAMERA_BYTES: u64 = ((size_of::<RasterUniforms>() as u64 + 255) / 256) * 256;
const CLUSTER_LIGHT_BYTES: u64 =
    (MAX_CLUSTER_LIGHTS * CLUSTER_LIGHT_VECS * size_of::<f32>()) as u64;
const CLUSTER_COUNT_BYTES: u64 = (MAX_CLUSTER_CELLS * size_of::<u32>()) as u64;
const CLUSTER_INDEX_BYTES: u64 =
    (MAX_CLUSTER_CELLS * MAX_CLUSTER_LIGHTS_PER_CELL * size_of::<u32>()) as u64;
const GEOMETRY_STATE: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATES(
    D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER.0 | D3D12_RESOURCE_STATE_INDEX_BUFFER.0,
);

/// Availability of an optional pass, including the reason when it is off.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EffectSupport {
    pub available: bool,
    pub reason: Option<&'static str>,
}

impl EffectSupport {
    pub(super) const fn yes() -> Self {
        Self {
            available: true,
            reason: None,
        }
    }

    pub(super) const fn no(reason: &'static str) -> Self {
        Self {
            available: false,
            reason: Some(reason),
        }
    }
}

pub struct Dx12 {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    submission: [Option<ID3D12CommandList>; 1],
    fence: ID3D12Fence,
    event: Event,
    submitted: u64,
    completed: u64,
    info: AdapterInfo,
    target: Option<Target>,
    window: Option<window::WindowTarget>,
    shadow: Option<shadow::ShadowPass>,
    filter: Option<filter::FilterPass>,
    tonemap: Option<tonemap::TonemapPass>,
    pipelines: Pipelines,
    camera: ID3D12Resource,
    cluster: ClusterBuffers,
    shadow_capability: EffectSupport,
    filter_capability: EffectSupport,
    baked: BakedState,
    /// Fixed local spot-shadow atlas, record table and caster pipelines.
    local_shadow: local_shadow::LocalShadowPass,
    /// Frame patch upload heap and its single command list recording. Every
    /// instance and mesh-slot patch of a frame lands here and submits once.
    patch_batch: patch::Batch,
}

/// Host-visible read-only tables the scene shader addresses as storage.
///
/// The allocations are fixed at the contract bounds so a resident never has to
/// recreate them; frames only overwrite the used prefix.
struct ClusterBuffers {
    lights: ID3D12Resource,
    counts: ID3D12Resource,
    indices: ID3D12Resource,
}

const BAKED_DESCRIPTORS: u32 = 10;
const BAKED_PROBE_STRIDE: u64 =
    (MAX_BAKED_PROBE_RECORDS * BAKED_PROBE_VECS * size_of::<[f32; 4]>()) as u64;
const BAKED_PROBE_BYTES: u64 = MAX_BAKED_PROBE_VOLUMES as u64 * BAKED_PROBE_STRIDE;

struct BakedPageSlot {
    image: ID3D12Resource,
    hash: u64,
}

/// Device-level fixed baked-lightmap slots. The descriptor heap is stable, so
/// a new bake rewrites descriptors and page images only.
struct BakedState {
    heap: ID3D12DescriptorHeap,
    cpu_handle: usize,
    dummy: ID3D12Resource,
    radiance: Vec<Option<BakedPageSlot>>,
    visibility: Vec<Option<BakedPageSlot>>,
    slots: ID3D12Resource,
    probes: ID3D12Resource,
    revision: u64,
    bytes: u64,
}

impl BakedState {
    /// Copies the stable baked descriptor table into one resident heap.
    fn copy_descriptors(&self, device: &ID3D12Device, destination_cpu: usize) {
        unsafe {
            device.CopyDescriptorsSimple(
                BAKED_DESCRIPTORS,
                D3D12_CPU_DESCRIPTOR_HANDLE {
                    ptr: destination_cpu,
                },
                D3D12_CPU_DESCRIPTOR_HANDLE {
                    ptr: self.cpu_handle,
                },
                D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            );
        }
    }

    fn new(device: &ID3D12Device) -> Result<Self> {
        let dummy = image(
            device,
            [1, 1],
            COLOR,
            D3D12_RESOURCE_FLAG_NONE,
            D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
        )?;
        let slots = buffer(
            device,
            BAKED_SLOT_TABLE_BYTES,
            D3D12_HEAP_TYPE_UPLOAD,
            D3D12_RESOURCE_STATE_GENERIC_READ,
        )?;
        write(
            &slots,
            |mapped| mapped.fill(0),
            BAKED_SLOT_TABLE_BYTES as usize,
        )?;
        let probes = buffer(
            device,
            BAKED_PROBE_BYTES.max(16),
            D3D12_HEAP_TYPE_UPLOAD,
            D3D12_RESOURCE_STATE_GENERIC_READ,
        )?;
        write(
            &probes,
            |mapped| mapped.fill(0),
            BAKED_PROBE_BYTES.max(16) as usize,
        )?;
        let heap = heap(
            device,
            D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            BAKED_DESCRIPTORS,
            D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
        )?;
        let cpu_handle = unsafe { heap.GetCPUDescriptorHandleForHeapStart() }.ptr;
        let state = Self {
            heap,
            cpu_handle,
            dummy,
            radiance: (0..MAX_BAKED_PAGES).map(|_| None).collect(),
            visibility: (0..MAX_BAKED_PAGES).map(|_| None).collect(),
            slots,
            probes,
            revision: u64::MAX,
            bytes: 0,
        };
        state.write_descriptors(device)?;
        Ok(state)
    }

    fn write_descriptors(&self, device: &ID3D12Device) -> Result<()> {
        let start = unsafe { self.heap.GetCPUDescriptorHandleForHeapStart() }.ptr;
        let step = unsafe {
            device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
        } as usize;
        let handle = |slot: u32| D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: start + slot as usize * step,
        };
        for slot in 0..MAX_BAKED_PAGES {
            let radiance = self.radiance[slot]
                .as_ref()
                .map_or(&self.dummy, |page| &page.image);
            let visibility = self.visibility[slot]
                .as_ref()
                .map_or(&self.dummy, |page| &page.image);
            unsafe {
                device.CreateShaderResourceView(radiance, None, handle((slot as u32) * 2));
                device.CreateShaderResourceView(visibility, None, handle((slot as u32) * 2 + 1));
            }
        }
        raw_buffer_view(device, &self.slots, BAKED_SLOT_TABLE_BYTES, handle(8));
        raw_buffer_view(device, &self.probes, BAKED_PROBE_BYTES.max(16), handle(9));
        Ok(())
    }
}

pub struct Resident {
    geometry: ID3D12Resource,
    vertices: [D3D12_VERTEX_BUFFER_VIEW; 2],
    indices: Option<D3D12_INDEX_BUFFER_VIEW>,
    heaps: [Option<ID3D12DescriptorHeap>; 1],
    /// CPU/GPU handle of the baked-lighting descriptors copied into this
    /// resident heap. D3D12 permits only one shader-visible CBV/SRV/UAV heap
    /// per draw, so the device-level baked heap cannot be bound separately.
    baked_table_cpu: usize,
    baked_table: u64,
    textures: Vec<ID3D12Resource>,
    _material_table: ID3D12Resource,
    material_address: u64,
    descriptor_step: u64,
    descriptor_start: u64,
    /// GPU handle of the first cluster SRV in the resident heap.
    cluster_table: u64,
    /// GPU handle of the four fixed terrain layer SRVs.
    terrain_table: u64,
    /// CPU/GPU handles of the two trailing local-shadow descriptors (t25/t26).
    local_shadow_table_cpu: usize,
    local_shadow_table: u64,
    descriptor_groups: u32,
    batches: Vec<Batch>,
    shadow_batches: Vec<Batch>,
    local_shadow_batches: Vec<Batch>,
}

struct Target {
    colors: Vec<ID3D12Resource>,
    hdr: Option<ID3D12Resource>,
    hdr_rtv: D3D12_CPU_DESCRIPTOR_HANDLE,
    _hdr_rtv_heap: Option<ID3D12DescriptorHeap>,
    depth: ID3D12Resource,
    _rtv: ID3D12DescriptorHeap,
    _dsv: ID3D12DescriptorHeap,
    rtvs: Vec<D3D12_CPU_DESCRIPTOR_HANDLE>,
    dsv: D3D12_CPU_DESCRIPTOR_HANDLE,
    extent: [u32; 2],
}

impl Dx12 {
    /// # Safety
    /// The Win32 handle must remain valid until the device drops.
    pub unsafe fn window(handle: raw_window_handle::RawWindowHandle) -> Result<Self> {
        let window = window::WindowTarget::new(handle)?;
        let mut backend = Self::headless()?;
        backend.window = Some(window);
        Ok(backend)
    }

    pub fn headless() -> Result<Self> {
        unsafe {
            let factory: IDXGIFactory6 =
                CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).map_err(dx_error)?;
            let (adapter, desc, device) = (0..)
                .map_while(|index| {
                    factory
                        .EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                            index,
                            DXGI_GPU_PREFERENCE_MINIMUM_POWER,
                        )
                        .ok()
                })
                .find_map(|adapter| {
                    let desc = adapter.GetDesc1().ok()?;
                    if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                        return None;
                    }
                    let mut device = None;
                    D3D12CreateDevice::<_, ID3D12Device>(
                        &adapter,
                        D3D_FEATURE_LEVEL_11_0,
                        &mut device,
                    )
                    .ok()?;
                    Some((adapter, desc, device?))
                })
                .ok_or_else(|| Error::Backend("no hardware Direct3D 12 adapter".into()))?;
            let name = String::from_utf16_lossy(
                desc.Description
                    .split(|&c| c == 0)
                    .next()
                    .unwrap_or_default(),
            );
            let driver = adapter
                .CheckInterfaceSupport(&<IDXGIDevice as windows::core::Interface>::IID)
                .map(|version| format!("{version:#018x}"))
                .unwrap_or_default();
            let queue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: LIST,
                    ..Default::default()
                })
                .map_err(dx_error)?;
            let allocator: ID3D12CommandAllocator =
                device.CreateCommandAllocator(LIST).map_err(dx_error)?;
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, LIST, &allocator, None::<&ID3D12PipelineState>)
                .map_err(dx_error)?;
            list.Close().map_err(dx_error)?;
            let submission = [Some(list.cast().map_err(dx_error)?)];
            let fence = device
                .CreateFence(0, D3D12_FENCE_FLAG_NONE)
                .map_err(dx_error)?;
            let event = Event(
                CreateEventW(None, false, false, windows::core::PCWSTR::null())
                    .map_err(dx_error)?,
            );
            let pipelines = Pipelines::new(&device)?;
            let camera = buffer(
                &device,
                CAMERA_BYTES,
                D3D12_HEAP_TYPE_UPLOAD,
                D3D12_RESOURCE_STATE_GENERIC_READ,
            )?;
            let cluster = ClusterBuffers {
                lights: buffer(
                    &device,
                    CLUSTER_LIGHT_BYTES.max(4),
                    D3D12_HEAP_TYPE_UPLOAD,
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                )?,
                counts: buffer(
                    &device,
                    CLUSTER_COUNT_BYTES.max(4),
                    D3D12_HEAP_TYPE_UPLOAD,
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                )?,
                indices: buffer(
                    &device,
                    CLUSTER_INDEX_BYTES.max(4),
                    D3D12_HEAP_TYPE_UPLOAD,
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                )?,
            };
            let baked = BakedState::new(&device)?;
            let shadow_capability = shadow::capability(&device);
            let local_shadow = local_shadow::LocalShadowPass::new(
                &device,
                pipelines.root(),
                shadow_capability.available,
            )?;
            let filter_capability = filter::capability(&device, COLOR);
            let info = AdapterInfo {
                backend: "Direct3D 12",
                name,
                driver,
                hardware: true,
                max_texture: D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION,
                max_buffer: u32::MAX.into(),
                gpu_timestamps: false,
            };
            Ok(Self {
                device,
                queue,
                allocator,
                list,
                submission,
                fence,
                event,
                submitted: 0,
                completed: 0,
                pipelines,
                camera,
                cluster,
                info,
                target: None,
                window: None,
                shadow: None,
                filter: None,
                tonemap: None,
                shadow_capability,
                filter_capability,
                baked,
                local_shadow,
                patch_batch: patch::Batch::new(),
            })
        }
    }

    /// Format and shader support for the directional shadow map on this device.
    pub fn shadow_support(&self) -> EffectSupport {
        self.shadow_capability
    }

    /// Format support for the scene filter. A configured output owns the
    /// transient target, so the query is false before `configure`.
    pub fn filter_support(&self) -> EffectSupport {
        if self.target.is_none() {
            EffectSupport::no("configure an output before the scene filter")
        } else {
            let format = if self
                .target
                .as_ref()
                .is_some_and(|target| target.hdr.is_some())
            {
                HDR_COLOR
            } else {
                COLOR
            };
            let queried = filter::capability(&self.device, format);
            if queried.available {
                self.filter_capability
            } else {
                queried
            }
        }
    }

    fn begin(&mut self) -> Result<()> {
        self.wait()?;
        unsafe {
            self.allocator.Reset().map_err(dx_error)?;
            self.list
                .Reset(&self.allocator, None::<&ID3D12PipelineState>)
                .map_err(dx_error)
        }
    }

    fn submit(&mut self) -> Result<()> {
        unsafe {
            self.list.Close().map_err(dx_error)?;
            self.queue.ExecuteCommandLists(&self.submission);
            self.submitted += 1;
            self.queue
                .Signal(&self.fence, self.submitted)
                .map_err(dx_error)
        }
    }

    /// Waits for every submission up to the current signal.
    ///
    /// The caller already flushed any open patch batch, so this only drains
    /// outstanding GPU work.
    fn wait_for_fence(&mut self) -> Result<()> {
        if self.completed == self.submitted {
            return Ok(());
        }
        unsafe {
            let done = self.fence.GetCompletedValue();
            if done == u64::MAX {
                return Err(Error::DeviceLost);
            }
            if done < self.submitted {
                self.fence
                    .SetEventOnCompletion(self.submitted, self.event.0)
                    .map_err(dx_error)?;
                if WaitForSingleObject(self.event.0, INFINITE) != WAIT_OBJECT_0 {
                    return Err(Error::Backend("Direct3D 12 fence wait failed".into()));
                }
            }
        }
        self.completed = self.submitted;
        Ok(())
    }
}

impl Backend for Dx12 {
    type Resident = Resident;
    fn info(&self) -> &AdapterInfo {
        &self.info
    }

    fn supports_shadows(&self) -> bool {
        self.shadow_capability.available && self.info.max_texture >= crate::device::SHADOW_MAP_SIDE
    }

    fn supports_local_shadows(&self) -> bool {
        self.local_shadow.supported() && self.info.max_texture >= crate::LOCAL_SHADOW_ATLAS_SIDE
    }

    fn local_shadow_bytes(&self) -> u64 {
        self.local_shadow.bytes()
    }

    fn supports_temporal(&self) -> bool { self.pipelines.hdr().is_some() }

    fn supports_hdr_output(&self) -> bool {
        self.pipelines.hdr().is_some()
    }

    fn supports_frame_instance_patches(&self) -> bool {
        true
    }

    fn supports_frame_mesh_patches(&self) -> bool {
        true
    }

    fn shadow_bytes(&self) -> u64 {
        self.shadow
            .as_ref()
            .map_or(0, |shadow| crate::device::shadow_map_bytes(shadow.side))
    }

    fn supports_scene_filter(&self) -> bool {
        self.filter_support().available
    }

    fn filter_bytes(&self) -> u64 {
        self.filter.as_ref().map_or(0, filter::FilterPass::bytes)
            + self.tonemap.as_ref().and_then(|t| t.mode()).map_or(0, |n| n.max(16))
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
        self.begin()?;
        let device = &self.device;
        let BakedState {
            radiance,
            visibility,
            slots,
            probes,
            ..
        } = &mut self.baked;
        write(
            slots,
            |mapped| {
                let bytes = bytemuck::cast_slice(&payload.slots);
                mapped[..bytes.len()].copy_from_slice(bytes);
            },
            BAKED_SLOT_TABLE_BYTES as usize,
        )?;
        for (index, volume) in payload.probes.iter().enumerate() {
            let Some(volume) = volume else {
                continue;
            };
            let bytes = bytemuck::cast_slice(volume.records.as_slice());
            if bytes.len() as u64 > BAKED_PROBE_STRIDE {
                return Err(Error::Invalid("baked probe volume exceeds its slot"));
            }
            write(
                probes,
                |mapped| {
                    let start = index as usize * BAKED_PROBE_STRIDE as usize;
                    mapped[start..start + bytes.len()].copy_from_slice(bytes);
                },
                BAKED_PROBE_BYTES.max(16) as usize,
            )?;
        }
        let mut staging = Vec::new();
        for (slot, pages) in [
            (&mut *radiance, &payload.radiance),
            (&mut *visibility, &payload.visibility),
        ] {
            for index in 0..MAX_BAKED_PAGES {
                let next = pages[index].as_ref();
                let next_hash = next.map(|page| page.content_hash);
                let current_hash = slot[index].as_ref().map(|page| page.hash);
                if current_hash == next_hash {
                    continue;
                }
                match next {
                    Some(page) => {
                        let texture = image(
                            device,
                            [BAKED_PAGE_DIMENSION, BAKED_PAGE_DIMENSION],
                            COLOR,
                            D3D12_RESOURCE_FLAG_NONE,
                            D3D12_RESOURCE_STATE_COPY_DEST,
                        )?;
                        let (layout, bytes) = footprint(device, &texture);
                        let upload = buffer(
                            device,
                            bytes,
                            D3D12_HEAP_TYPE_UPLOAD,
                            D3D12_RESOURCE_STATE_GENERIC_READ,
                        )?;
                        let row = (BAKED_PAGE_DIMENSION * 4) as usize;
                        let pitch = layout.Footprint.RowPitch as usize;
                        write(
                            &upload,
                            |mapped| {
                                for (src, dst) in
                                    page.rgba.chunks_exact(row).zip(mapped.chunks_mut(pitch))
                                {
                                    dst[..row].copy_from_slice(src);
                                }
                            },
                            bytes as usize,
                        )?;
                        unsafe {
                            copy_from_upload(&self.list, &texture, &upload, layout);
                            transition(
                                &self.list,
                                &texture,
                                D3D12_RESOURCE_STATE_COPY_DEST,
                                D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                            );
                        }
                        staging.push(upload);
                        slot[index] = Some(BakedPageSlot {
                            image: texture,
                            hash: page.content_hash,
                        });
                    }
                    None => slot[index] = None,
                }
            }
        }
        let page_count = self.baked.radiance.iter().flatten().count()
            + self.baked.visibility.iter().flatten().count();
        self.baked.bytes = page_count as u64 * BAKED_PAGE_BYTES
            + payload
                .probes
                .iter()
                .flatten()
                .count()
                .saturating_mul(BAKED_PROBE_STRIDE as usize) as u64;
        self.submit()?;
        self.wait()?;
        drop(staging);
        self.baked.write_descriptors(&self.device)?;
        self.baked.revision = payload.revision;
        Ok(())
    }

    fn configure(&mut self, plan: &FramePlan) -> Result<()> {
        if self.window.is_some() != (plan.output == Output::Present) {
            return Err(Error::Invalid(
                "target output does not match Direct3D 12 surface",
            ));
        }
        self.wait()
            .map_err(|error| configure_error("wait", error))?;
        self.filter = None;
        self.shadow = None;
        let colors = if let Some(window) = &mut self.window {
            // ResizeBuffers requires all existing back-buffer references released.
            self.target = None;
            window
                .colors(&self.queue, plan.extent)
                .map_err(|error| configure_error("surface colors", error))?
        } else {
            vec![image(
                &self.device,
                plan.extent,
                COLOR,
                D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            )
            .map_err(|error| configure_error("color target", error))?]
        };
        let depth = memory::depth_image(
            &self.device,
            plan.extent,
            DXGI_FORMAT_R32_TYPELESS,
            DEPTH,
            D3D12_RESOURCE_STATE_DEPTH_WRITE,
        )
        .map_err(|error| configure_error("depth target", error))?;
        let (hdr, hdr_rtv, hdr_rtv_heap) = if plan.hdr {
            let hdr = image(
                &self.device,
                plan.extent,
                HDR_COLOR,
                D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            )
            .map_err(|error| configure_error("hdr target", error))?;
            let heap = heap(
                &self.device,
                D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                1,
                D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
            )
            .map_err(|error| configure_error("hdr rtv heap", error))?;
            let handle = unsafe { heap.GetCPUDescriptorHandleForHeapStart() };
            unsafe { self.device.CreateRenderTargetView(&hdr, None, handle) };
            (Some(hdr), handle, Some(heap))
        } else {
            (None, D3D12_CPU_DESCRIPTOR_HANDLE { ptr: 0 }, None)
        };
        let rtv = heap(
            &self.device,
            D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
            colors.len() as u32,
            D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
        )
        .map_err(|error| configure_error("rtv heap", error))?;
        let dsv = heap(
            &self.device,
            D3D12_DESCRIPTOR_HEAP_TYPE_DSV,
            1,
            D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
        )
        .map_err(|error| configure_error("dsv heap", error))?;
        unsafe {
            let start = rtv.GetCPUDescriptorHandleForHeapStart().ptr;
            let step = self
                .device
                .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV)
                as usize;
            let dsv_handle = dsv.GetCPUDescriptorHandleForHeapStart();
            let rtvs = colors
                .iter()
                .enumerate()
                .map(|(index, color)| {
                    let handle = D3D12_CPU_DESCRIPTOR_HANDLE {
                        ptr: start + step * index,
                    };
                    self.device.CreateRenderTargetView(color, None, handle);
                    handle
                })
                .collect();
            let dsv_desc = D3D12_DEPTH_STENCIL_VIEW_DESC {
                Format: DEPTH,
                ViewDimension: D3D12_DSV_DIMENSION_TEXTURE2D,
                Flags: D3D12_DSV_FLAG_NONE,
                Anonymous: D3D12_DEPTH_STENCIL_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_DSV { MipSlice: 0 },
                },
            };
            self.device.CreateDepthStencilView(&depth, Some(&dsv_desc), dsv_handle);
            self.tonemap = if plan.hdr {
                Some(
                    tonemap::TonemapPass::new(&self.device, None)
                        .map_err(|error| configure_error("tonemap", error))?,
                )
            } else {
                None
            };
            self.target = Some(Target {
                colors,
                hdr,
                hdr_rtv,
                _hdr_rtv_heap: hdr_rtv_heap,
                depth,
                _rtv: rtv,
                _dsv: dsv,
                rtvs,
                dsv: dsv_handle,
                extent: plan.extent,
            });
        }
        Ok(())
    }

    fn upload(&mut self, workload: &Workload) -> Result<Resident> {
        let vertices: &[u8] = bytemuck::cast_slice(&workload.vertices);
        let instances: &[u8] = bytemuck::cast_slice(&workload.instances);
        let indices: &[u8] = bytemuck::cast_slice(&workload.indices);
        let index_offset = vertices.len() + instances.len();
        let geometry_size = (index_offset + indices.len()) as u64;
        let upload = buffer(
            &self.device,
            geometry_size,
            D3D12_HEAP_TYPE_UPLOAD,
            D3D12_RESOURCE_STATE_GENERIC_READ,
        )?;
        write(
            &upload,
            |mapped| {
                mapped[..vertices.len()].copy_from_slice(vertices);
                mapped[vertices.len()..index_offset].copy_from_slice(instances);
                mapped[index_offset..].copy_from_slice(indices);
            },
            geometry_size as usize,
        )?;
        let geometry = buffer(
            &self.device,
            geometry_size,
            D3D12_HEAP_TYPE_DEFAULT,
            D3D12_RESOURCE_STATE_COPY_DEST,
        )?;
        let mut images = Vec::with_capacity(workload.textures.len());
        for texture in &workload.textures {
            images.push(texture::prepare(&self.device, texture)?);
        }
        let groups = workload.texture_group_table();
        let materials = workload.material_table_bytes();
        let material_table = buffer(
            &self.device,
            materials.len() as u64,
            D3D12_HEAP_TYPE_UPLOAD,
            D3D12_RESOURCE_STATE_GENERIC_READ,
        )?;
        write(
            &material_table,
            |mapped| mapped[..materials.len()].copy_from_slice(&materials),
            materials.len(),
        )?;
        let material_address = unsafe { material_table.GetGPUVirtualAddress() };
        // One descriptor is reserved for the directional shadow map and three
        // more for the clustered light tables. Each material group owns six
        // contiguous SRVs: t1 base, t2 unused, t3 normal, t4 metallic-roughness,
        // t5 emissive, t6 occlusion.
        let cluster_base = groups.len() as u32 * pipeline::MATERIAL_TEXTURE_DESCRIPTORS + 1;
        let terrain_base = cluster_base + pipeline::CLUSTER_DESCRIPTORS;
        let local_shadow_base = terrain_base + pipeline::TERRAIN_DESCRIPTORS;
        let baked_base = local_shadow_base + pipeline::LOCAL_SHADOW_DESCRIPTORS;
        let heap = heap(
            &self.device,
            D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            baked_base + BAKED_DESCRIPTORS,
            D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
        )?;
        self.begin()?;
        let descriptor_step = unsafe {
            self.device
                .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
        } as u64;
        unsafe {
            self.list
                .CopyBufferRegion(&geometry, 0, &upload, 0, geometry_size);
            transition(
                &self.list,
                &geometry,
                D3D12_RESOURCE_STATE_COPY_DEST,
                GEOMETRY_STATE,
            );
            let start = heap.GetCPUDescriptorHandleForHeapStart().ptr;
            for prepared in images.iter() {
                prepared.record_copies(&self.list);
                transition(
                    &self.list,
                    &prepared.image,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                );
            }
            for (group_index, group) in groups.iter().enumerate() {
                let textures = [group[0], group[0], group[1], group[2], group[3], group[4]];
                for (slot, texture) in textures.into_iter().enumerate() {
                    let image = &images[texture as usize].image;
                    let descriptor = (group_index as u32 * pipeline::MATERIAL_TEXTURE_DESCRIPTORS
                        + slot as u32) as u64;
                    self.device.CreateShaderResourceView(
                        image,
                        None,
                        D3D12_CPU_DESCRIPTOR_HANDLE {
                            ptr: start + (descriptor * descriptor_step) as usize,
                        },
                    );
                }
            }
            for (slot, (table, bytes)) in [
                (&self.cluster.lights, CLUSTER_LIGHT_BYTES),
                (&self.cluster.counts, CLUSTER_COUNT_BYTES),
                (&self.cluster.indices, CLUSTER_INDEX_BYTES),
            ]
            .into_iter()
            .enumerate()
            {
                raw_buffer_view(
                    &self.device,
                    table,
                    bytes,
                    D3D12_CPU_DESCRIPTOR_HANDLE {
                        ptr: start
                            + (u64::from(cluster_base) + slot as u64) as usize
                                * descriptor_step as usize,
                    },
                );
            }
            for (slot, texture) in workload.terrain_layers.iter().enumerate() {
                let image = &images[*texture as usize].image;
                self.device.CreateShaderResourceView(
                    image,
                    None,
                    D3D12_CPU_DESCRIPTOR_HANDLE {
                        ptr: start
                            + (u64::from(terrain_base) + slot as u64) as usize
                                * descriptor_step as usize,
                    },
                );
            }
            self.local_shadow.write_descriptors(
                &self.device,
                start + local_shadow_base as usize * descriptor_step as usize,
                descriptor_step,
            );
            self.baked.copy_descriptors(
                &self.device,
                start + baked_base as usize * descriptor_step as usize,
            );
        }
        self.submit()?;
        self.wait()?;
        let address = unsafe { geometry.GetGPUVirtualAddress() };
        let descriptor_start = unsafe { heap.GetGPUDescriptorHandleForHeapStart() }.ptr;
        let descriptor_cpu_start = unsafe { heap.GetCPUDescriptorHandleForHeapStart() }.ptr;
        Ok(Resident {
            geometry,
            vertices: [
                D3D12_VERTEX_BUFFER_VIEW {
                    BufferLocation: address,
                    SizeInBytes: vertices.len() as u32,
                    StrideInBytes: size_of::<Vertex>() as u32,
                },
                D3D12_VERTEX_BUFFER_VIEW {
                    BufferLocation: address + vertices.len() as u64,
                    SizeInBytes: instances.len() as u32,
                    StrideInBytes: size_of::<Instance>() as u32,
                },
            ],
            indices: (!indices.is_empty()).then_some(D3D12_INDEX_BUFFER_VIEW {
                BufferLocation: address + index_offset as u64,
                SizeInBytes: indices.len() as u32,
                Format: DXGI_FORMAT_R32_UINT,
            }),
            heaps: [Some(heap)],
            baked_table_cpu: descriptor_cpu_start + baked_base as usize * descriptor_step as usize,
            baked_table: descriptor_start + u64::from(baked_base) * descriptor_step,
            textures: images.into_iter().map(|prepared| prepared.image).collect(),
            _material_table: material_table,
            material_address,
            descriptor_step,
            descriptor_start,
            cluster_table: descriptor_start
                + (u64::from(groups.len() as u32)
                    * u64::from(pipeline::MATERIAL_TEXTURE_DESCRIPTORS)
                    + 1)
                    * descriptor_step,
            terrain_table: descriptor_start
                + (u64::from(groups.len() as u32)
                    * u64::from(pipeline::MATERIAL_TEXTURE_DESCRIPTORS)
                    + 1
                    + u64::from(pipeline::CLUSTER_DESCRIPTORS))
                    * descriptor_step,
            local_shadow_table_cpu: descriptor_cpu_start
                + (local_shadow_base as usize) * descriptor_step as usize,
            local_shadow_table: descriptor_start
                + (u64::from(groups.len() as u32)
                    * u64::from(pipeline::MATERIAL_TEXTURE_DESCRIPTORS)
                    + 1
                    + u64::from(pipeline::CLUSTER_DESCRIPTORS)
                    + u64::from(pipeline::TERRAIN_DESCRIPTORS))
                    * descriptor_step,
            descriptor_groups: groups.len() as u32,
            batches: workload.batches.clone(),
            shadow_batches: workload.shadow_batches.clone(),
            local_shadow_batches: workload.local_shadow_batches.clone(),
        })
    }

    fn patch_row_alignment(&self) -> u64 {
        u64::from(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT)
    }

    unsafe fn patch(&mut self, resident: &mut Resident, patch: ResourcePatch<'_>) -> Result<()> {
        patch::record(self, resident, patch)
    }

    /// Records scene, optional shadow map, optional scene-only filter, overlays
    /// and UI in the same order as the Vulkan executor, then submits once.
    fn draw(
        &mut self,
        resident: &Resident,
        plan: &FramePlan,
        frame: &Frame,
    ) -> Result<FrameMetrics> {
        let layers = [(resident, true)];
        self.draw_resident_layers(&layers, Some(resident), plan, frame)
    }

    fn supports_layers(&self) -> bool {
        true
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
        if layers.len() == 1 {
            return self.draw(layers[0].resident, plan, frame);
        }
        let mapped: Vec<(&Resident, bool)> = layers
            .iter()
            .map(|layer| (layer.resident, layer.scene))
            .collect();
        let scene = layers
            .iter()
            .find(|layer| layer.scene)
            .map(|layer| layer.resident);
        self.draw_resident_layers(&mapped, scene, plan, frame)
    }

    fn wait(&mut self) -> Result<()> {
        // Closes the frame patch batch and seals its single fence first.
        patch::flush(self)?;
        self.wait_for_fence()
    }

    fn capture(&mut self) -> Result<Vec<u8>> {
        if self.window.is_some() {
            return Err(Error::Invalid(
                "capture requires an offscreen Direct3D 12 target",
            ));
        }
        self.begin()?;
        let target = self.target.as_ref().ok_or(Error::SurfaceOutdated)?;
        let extent = target.extent;
        let color = &target.colors[0];
        let (layout, bytes) = footprint(&self.device, color);
        let readback = buffer(
            &self.device,
            bytes,
            D3D12_HEAP_TYPE_READBACK,
            D3D12_RESOURCE_STATE_COPY_DEST,
        )?;
        unsafe {
            transition(
                &self.list,
                color,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            );
            copy_to_readback(&self.list, &readback, color, layout);
            transition(
                &self.list,
                color,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            );
        }
        self.submit()?;
        self.wait()?;
        memory::read_rows(
            &readback,
            bytes as usize,
            (4 * extent[0]) as usize,
            layout.Footprint.RowPitch as usize,
        )
    }
}

impl Dx12 {
    fn draw_resident_layers(
        &mut self,
        layers: &[(&Resident, bool)],
        scene_resident: Option<&Resident>,
        plan: &FramePlan,
        frame: &Frame,
    ) -> Result<FrameMetrics> {
        if layers.is_empty() {
            return Err(Error::Invalid("layered draw needs at least one layer"));
        }
        let primary = scene_resident.unwrap_or(layers[0].0);
        if self.window.is_some() && self.completed < self.submitted {
            let complete = unsafe { self.fence.GetCompletedValue() };
            if complete == u64::MAX {
                return Err(Error::DeviceLost);
            }
            if complete < self.submitted {
                return Err(Error::Busy);
            }
        }
        let index = self
            .window
            .as_ref()
            .map_or(Ok(0), window::WindowTarget::current_index)?;
        self.wait()?;
        // The baked table lives in each resident heap so every draw binds one
        // shader-visible CBV/SRV/UAV heap, as Direct3D 12 requires.
        for (layer_resident, _) in layers {
            self.baked
                .copy_descriptors(&self.device, layer_resident.baked_table_cpu);
        }
        let extent = self.target.as_ref().ok_or(Error::SurfaceOutdated)?.extent;
        let hdr = plan.hdr
            && self
                .target
                .as_ref()
                .is_some_and(|target| target.hdr.is_some());
        if frame.scene_filter && !hdr {
            let recreate = self
                .filter
                .as_ref()
                .map_or(true, |pass| pass.extent() != extent);
            if recreate {
                self.filter = Some(filter::FilterPass::new(
                    &self.device,
                    extent,
                    if hdr { HDR_COLOR } else { COLOR },
                )?);
            }
        } else {
            self.filter = None;
        }
        let (side, depth_key) = frame
            .shadow_map
            .map_or((crate::device::SHADOW_MAP_SIDE, None), |(side, key)| {
                (side, Some(key))
            });
        let hdr = plan.hdr
            && self
                .target
                .as_ref()
                .is_some_and(|target| target.hdr.is_some());
        let shadow_upload = if let Some(parameters) = frame.shadow {
            if self
                .shadow
                .as_ref()
                .is_none_or(|shadow| shadow.side != side)
            {
                self.shadow = None;
                self.shadow = Some(shadow::ShadowPass::new(
                    &self.device,
                    self.pipelines.root(),
                    side,
                    hdr,
                )?);
            }
            self.shadow.as_mut().unwrap().prepare(parameters)
        } else {
            self.shadow = None;
            0
        };
        let temporal_bytes = if hdr && frame.temporal { crate::device::temporal_bytes(extent) } else { 0 };
        let depth_resolve = hdr && (frame.temporal || frame.screen_lighting.enabled());
        let mode = depth_resolve.then_some(temporal_bytes);
        if hdr && self.tonemap.as_ref().is_none_or(|t| t.mode() != mode) {
            self.tonemap = Some(tonemap::TonemapPass::new(&self.device, mode)?);
        }
        let mut uniforms = frame.uniforms(plan.extent);
        let resolve_upload = if let Some(t) = &mut self.tonemap {
            t.prepare(frame,extent,&mut uniforms)?
        } else { 0 };
        let cluster_upload = write_cluster_tables(&self.cluster, &frame.clusters)?;
        // Always sync the record table: the zeroed inactive header must land
        // before a disabled frame, not only when a selection exists.
        let local_shadow_upload = self.local_shadow.prepare(&frame.local_shadow_records)?;
        self.begin()?;
        let target = self.target.as_ref().ok_or(Error::SurfaceOutdated)?;
        let full = viewport::PixelRect::full(target.extent);
        let scene = viewport::scene_rect(frame.viewport, target.extent);
        let list = &self.list;
        let pipelines = &self.pipelines;
        let shadow = self.shadow.as_ref();
        let filter = self.filter.as_ref();
        write(
            &self.camera,
            |mapped| {
                mapped[..size_of::<RasterUniforms>()]
                    .copy_from_slice(bytemuck::bytes_of(&uniforms));
            },
            size_of::<RasterUniforms>(),
        )?;
        let camera = unsafe { self.camera.GetGPUVirtualAddress() };
        let rtv = target.rtvs[index];
        let mut shadow_draws = 0;
        let mut local_shadow_draws = 0;
        let mut filter_draws = 0;
        unsafe {
            if let Some(active) = frame.local_shadows {
                for (layer_resident, _) in layers {
                    self.local_shadow.write_descriptors(
                        &self.device,
                        layer_resident.local_shadow_table_cpu,
                        layer_resident.descriptor_step,
                    );
                }
                local_shadow_draws = self.local_shadow.record(
                    list,
                    pipelines.root(),
                    primary,
                    active.count,
                    active.content_key,
                );
            }
            if self.window.is_some() {
                transition(
                    list,
                    &target.colors[index],
                    D3D12_RESOURCE_STATE_PRESENT,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                );
            }
            if let Some(shadow) = shadow {
                for (layer_resident, _) in layers {
                    shadow.write_view(&self.device, layer_resident);
                }
                if depth_key.is_none() || shadow.depth_key != depth_key {
                    shadow_draws =
                        shadow.record(list, pipelines.root(), primary, depth_key.is_some());
                }
            }
            if hdr {
                // Filmic and edge reconstruction share the HDR resolve.
                let scene_rtv = target.hdr_rtv;
                let scene_resource = target.hdr.as_ref().ok_or(Error::SurfaceOutdated)?;
                filter_draws = 0;
                list.OMSetRenderTargets(1, Some(&scene_rtv), false, Some(&target.dsv));
                set_view(list, full);
                list.ClearRenderTargetView(scene_rtv, &frame.clear, None);
                list.ClearDepthStencilView(target.dsv, D3D12_CLEAR_FLAG_DEPTH, 1., 0, &[]);
                draw_scene_layers(
                    list,
                    pipelines,
                    shadow,
                    layers,
                    camera,
                    scene,
                    pipelines.hdr(),
                );
                transition(
                    list,
                    scene_resource,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    tonemap::HDR_SOURCE_STATE,
                );
                if let Some(tonemap) = &self.tonemap {
                    if depth_resolve {
                        transition(list,&target.depth,D3D12_RESOURCE_STATE_DEPTH_WRITE,tonemap::HDR_SOURCE_STATE);
                    }
                    tonemap.bind_source(&self.device, scene_resource, &target.depth);
                    tonemap.record(
                        list,
                        rtv,
                        target.extent,
                        frame.tonemap_params(),
                    );
                    if depth_resolve {
                        transition(list,&target.depth,tonemap::HDR_SOURCE_STATE,D3D12_RESOURCE_STATE_DEPTH_WRITE);
                    }
                }
                transition(
                    list,
                    scene_resource,
                    tonemap::HDR_SOURCE_STATE,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                );
                // Overlays draw into the tonemapped color target and never
                // pass through exposure or the shoulder.
                list.OMSetRenderTargets(1, Some(&rtv), true, Some(&target.dsv));
                set_view(list, full);
                draw_overlay_layers(list, pipelines, shadow, layers, camera, scene, full);
            } else if let Some(filter) = filter {
                filter_draws = 1;
                transition(
                    list,
                    filter.source(),
                    filter::SOURCE_STATE,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                );
                list.OMSetRenderTargets(1, Some(&filter.rtv()), false, Some(&target.dsv));
                set_view(list, full);
                list.ClearRenderTargetView(filter.rtv(), &frame.clear, None);
                list.ClearDepthStencilView(target.dsv, D3D12_CLEAR_FLAG_DEPTH, 1., 0, &[]);
                draw_scene_layers(list, pipelines, shadow, layers, camera, scene, None);
                transition(
                    list,
                    filter.source(),
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    filter::SOURCE_STATE,
                );
                // The filtered scene replaces the scene pass; only overlays and
                // UI are recorded after the fullscreen composite.
                list.OMSetRenderTargets(1, Some(&rtv), true, Some(&target.dsv));
                set_view(list, full);
                list.ClearRenderTargetView(rtv, &frame.clear, None);
                list.ClearDepthStencilView(target.dsv, D3D12_CLEAR_FLAG_DEPTH, 1., 0, &[]);
                bind_scene(
                    list,
                    pipelines,
                    primary,
                    camera,
                    shadow,
                    primary.baked_table,
                );
                filter.draw(list);
                draw_overlay_layers(list, pipelines, shadow, layers, camera, scene, full);
            } else {
                list.OMSetRenderTargets(1, Some(&rtv), true, Some(&target.dsv));
                set_view(list, full);
                list.ClearRenderTargetView(rtv, &frame.clear, None);
                list.ClearDepthStencilView(target.dsv, D3D12_CLEAR_FLAG_DEPTH, 1., 0, &[]);
                for pass in &plan.graph.order {
                    match pass {
                        0 => draw_scene_layers(
                            list,
                            pipelines,
                            shadow,
                            layers,
                            camera,
                            scene,
                            None,
                        ),
                        1 => draw_overlay_layers(
                            list,
                            pipelines,
                            shadow,
                            layers,
                            camera,
                            scene,
                            full,
                        ),
                        _ => break,
                    }
                }
            }
            if self.window.is_some() {
                transition(
                    list,
                    &target.colors[index],
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    D3D12_RESOURCE_STATE_PRESENT,
                );
            }
        }
        self.submit()?;
        if let Some(shadow) = self.shadow.as_mut() {
            shadow.depth_key = depth_key;
        }
        if let Some(window) = &self.window {
            window.present()?;
        }
        let layer_batches: usize = layers
            .iter()
            .map(|(layer_resident, _)| layer_resident.batches.len())
            .sum();
        Ok(FrameMetrics {
            draw_calls: (layer_batches as u32)
                .saturating_add(shadow_draws)
                .saturating_add(local_shadow_draws)
                .saturating_add(filter_draws),
            submits: 1,
            temporal_bytes,
            screen_lighting: if depth_resolve {frame.screen_lighting} else {Default::default()},
            upload_bytes: shadow_upload
                .saturating_add(resolve_upload)
                .saturating_add(cluster_upload)
                .saturating_add(local_shadow_upload),
            shadow_draw_calls: shadow_draws,
            local_shadow_tiles: frame.local_shadows.map_or(0, |active| active.count),
            ..Default::default()
        })
    }
}

impl Drop for Dx12 {
    fn drop(&mut self) {
        let _ = self.wait();
    }
}

unsafe fn set_view(list: &ID3D12GraphicsCommandList, rect: viewport::PixelRect) {
    unsafe {
        list.RSSetViewports(&[rect.viewport()]);
        list.RSSetScissorRects(&[rect.scissor()]);
    }
}

unsafe fn bind_scene(
    list: &ID3D12GraphicsCommandList,
    pipelines: &Pipelines,
    resident: &Resident,
    camera: u64,
    shadow: Option<&shadow::ShadowPass>,
    baked_handle: u64,
) {
    let shadow_slot = D3D12_GPU_DESCRIPTOR_HANDLE {
        ptr: resident.descriptor_start
            + u64::from(resident.descriptor_groups)
                * u64::from(pipeline::MATERIAL_TEXTURE_DESCRIPTORS)
                * resident.descriptor_step,
    };
    unsafe {
        list.SetGraphicsRootSignature(pipelines.root());
        list.SetDescriptorHeaps(&resident.heaps);
        list.SetGraphicsRootConstantBufferView(pipeline::ROOT_FRAME_CBV, camera);
        list.SetGraphicsRootConstantBufferView(
            pipeline::ROOT_MATERIAL_CBV,
            resident.material_address,
        );
        list.SetGraphicsRootDescriptorTable(
            pipeline::ROOT_CLUSTER_TABLE,
            D3D12_GPU_DESCRIPTOR_HANDLE {
                ptr: resident.cluster_table,
            },
        );
        list.SetGraphicsRootDescriptorTable(
            pipeline::ROOT_BAKED_TABLE,
            D3D12_GPU_DESCRIPTOR_HANDLE { ptr: baked_handle },
        );
        list.SetGraphicsRootDescriptorTable(
            pipeline::ROOT_TERRAIN_TABLE,
            D3D12_GPU_DESCRIPTOR_HANDLE {
                ptr: resident.terrain_table,
            },
        );
        list.SetGraphicsRootDescriptorTable(
            pipeline::ROOT_LOCAL_SHADOW_TABLE,
            D3D12_GPU_DESCRIPTOR_HANDLE {
                ptr: resident.local_shadow_table,
            },
        );
        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        pipeline::bind_geometry(list, resident);
        if let Some(shadow) = shadow {
            shadow.bind(list);
            list.SetGraphicsRootDescriptorTable(pipeline::ROOT_SHADOW_TABLE, shadow_slot);
        }
    }
}

/// Overwrites the used prefix of the fixed cluster tables. Empty payloads keep
/// the previous bytes; the shader never reads them while `cluster_count` is 0.
fn write_cluster_tables(target: &ClusterBuffers, clusters: &ClusterLights) -> Result<u64> {
    let mut uploaded = 0u64;
    for (buffer, bytes) in [
        (&target.lights, clusters.light_bytes()),
        (&target.counts, clusters.count_bytes()),
        (&target.indices, clusters.index_bytes()),
    ] {
        if bytes.is_empty() {
            continue;
        }
        write(
            buffer,
            |mapped| mapped[..bytes.len()].copy_from_slice(bytes),
            bytes.len(),
        )?;
        uploaded = uploaded.saturating_add(bytes.len() as u64);
    }
    Ok(uploaded)
}

/// Shader-visible raw buffer view. Naga lowers read-only WGSL storage arrays to
/// `ByteAddressBuffer`, which Direct3D requires to be a raw view.
fn raw_buffer_view(
    device: &ID3D12Device,
    resource: &ID3D12Resource,
    bytes: u64,
    handle: D3D12_CPU_DESCRIPTOR_HANDLE,
) {
    let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R32_TYPELESS,
        ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Buffer: D3D12_BUFFER_SRV {
                FirstElement: 0,
                NumElements: (bytes / 4).min(u64::from(u32::MAX)) as u32,
                StructureByteStride: 0,
                Flags: D3D12_BUFFER_SRV_FLAG_RAW,
            },
        },
    };
    unsafe { device.CreateShaderResourceView(resource, Some(&desc), handle) };
}

unsafe fn draw_batches(
    list: &ID3D12GraphicsCommandList,
    pipelines: &Pipelines,
    shadow: Option<&shadow::ShadowPass>,
    resident: &Resident,
    batches: &[Batch],
    hdr: Option<&pipeline::HdrPipelines>,
) {
    let mut last_texture = u32::MAX;
    let mut stage = None;
    unsafe {
        for batch in batches {
            let wanted = Stage::select(batch.mode, shadow.is_some());
            if stage != Some(wanted) {
                stage = Some(wanted);
                let pipeline = match wanted {
                    Stage::ShadowScene => {
                        if let Some(pass) = shadow {
                            pass.scene()
                        } else {
                            pipelines.scene()
                        }
                    }
                    Stage::ShadowSceneTwoSided => {
                        if let Some(pass) = shadow {
                            pass.scene_two_sided()
                        } else {
                            pipelines.scene_two_sided()
                        }
                    }
                    Stage::ShadowSceneTransparent => {
                        if let Some(pass) = shadow {
                            pass.scene_transparent()
                        } else {
                            pipelines.scene_transparent()
                        }
                    }
                    Stage::ShadowSceneTransparentTwoSided => {
                        if let Some(pass) = shadow {
                            pass.scene_transparent_two_sided()
                        } else {
                            pipelines.scene_transparent_two_sided()
                        }
                    }
                    Stage::Scene => hdr.map_or_else(|| pipelines.scene(), |hdr| &hdr.scene),
                    Stage::SceneTwoSided => {
                        hdr.map_or_else(|| pipelines.scene_two_sided(), |hdr| &hdr.scene_two_sided)
                    }
                    Stage::SceneTransparent => hdr.map_or_else(
                        || pipelines.scene_transparent(),
                        |hdr| &hdr.scene_transparent,
                    ),
                    Stage::SceneTransparentTwoSided => hdr.map_or_else(
                        || pipelines.scene_transparent_two_sided(),
                        |hdr| &hdr.scene_transparent_two_sided,
                    ),
                    Stage::ReadDepth => {
                        hdr.map_or_else(|| pipelines.read_depth(), |hdr| &hdr.read_depth)
                    }
                    Stage::Overlay => {
                        hdr.map_or_else(|| pipelines.overlay(), |hdr| &hdr.scene_overlay)
                    }
                };
                list.SetPipelineState(pipeline);
            }
            if batch.texture_group != last_texture {
                last_texture = batch.texture_group;
                let group = batch
                    .texture_group
                    .min(resident.descriptor_groups.saturating_sub(1));
                let offset = u64::from(group)
                    * u64::from(pipeline::MATERIAL_TEXTURE_DESCRIPTORS)
                    * resident.descriptor_step;
                list.SetGraphicsRootDescriptorTable(
                    pipeline::ROOT_MATERIAL_TABLE,
                    D3D12_GPU_DESCRIPTOR_HANDLE {
                        ptr: resident.descriptor_start + offset,
                    },
                );
            }
            pipeline::draw_batch(list, batch);
        }
    }
}

/// Records the before-resolve scene batch range of every scene-bearing
/// layered packet. Each packet binds its own geometry and descriptor tables
/// while the target, depth attachment, shadow map and camera stay shared.
unsafe fn draw_scene_layers(
    list: &ID3D12GraphicsCommandList,
    pipelines: &Pipelines,
    shadow: Option<&shadow::ShadowPass>,
    layers: &[(&Resident, bool)],
    camera: u64,
    scene: viewport::PixelRect,
    hdr: Option<&pipeline::HdrPipelines>,
) {
    for (resident, layer_scene) in layers {
        if !*layer_scene {
            continue;
        }
        let scene_end = resident
            .batches
            .partition_point(|batch| batch.mode.before_resolve());
        if scene_end == 0 {
            continue;
        }
        unsafe {
            bind_scene(list, pipelines, resident, camera, shadow, resident.baked_table);
            set_view(list, scene);
            draw_batches(
                list,
                pipelines,
                shadow,
                resident,
                &resident.batches[..scene_end],
                hdr,
            );
        }
    }
}

/// Records the post-resolve batches of every layer in composition order.
/// Batches clipped to the scene viewport (depth-only helpers and viewport
/// overlays) keep the scene rectangle; full-target overlays and retained UI
/// cover the whole target. Every resident binds its own descriptor heap, so
/// packets prepared independently can be drawn in one submission.
unsafe fn draw_overlay_layers(
    list: &ID3D12GraphicsCommandList,
    pipelines: &Pipelines,
    shadow: Option<&shadow::ShadowPass>,
    layers: &[(&Resident, bool)],
    camera: u64,
    scene: viewport::PixelRect,
    full: viewport::PixelRect,
) {
    for (resident, _) in layers {
        let scene_end = resident
            .batches
            .partition_point(|batch| batch.mode.before_resolve());
        let tools_end = resident.batches.partition_point(|b| b.mode.is_scene());
        if tools_end > scene_end {
            unsafe {
                bind_scene(list, pipelines, resident, camera, shadow, resident.baked_table);
                set_view(list, scene);
                draw_batches(
                    list,
                    pipelines,
                    shadow,
                    resident,
                    &resident.batches[scene_end..tools_end],
                    None,
                );
            }
        }
        if resident.batches.len() > tools_end {
            unsafe {
                bind_scene(list, pipelines, resident, camera, shadow, resident.baked_table);
                set_view(list, full);
                draw_batches(
                    list,
                    pipelines,
                    shadow,
                    resident,
                    &resident.batches[tools_end..],
                    None,
                );
            }
        }
    }
}

fn format_support(device: &ID3D12Device, format: DXGI_FORMAT) -> D3D12_FORMAT_SUPPORT1 {
    let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT {
        Format: format,
        ..Default::default()
    };
    let size = size_of::<D3D12_FEATURE_DATA_FORMAT_SUPPORT>() as u32;
    let queried = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_FORMAT_SUPPORT,
            (&mut support as *mut D3D12_FEATURE_DATA_FORMAT_SUPPORT).cast(),
            size,
        )
    };
    if queried.is_ok() {
        support.Support1
    } else {
        D3D12_FORMAT_SUPPORT1(0)
    }
}

/// Labels a target-configuration failure with the Direct3D operation that
/// produced it. Without this, every misconfigured target reports the same
/// bare `E_INVALIDARG`/`0x80070057` message.
fn configure_error(step: &str, error: Error) -> Error {
    match error {
        Error::Backend(message) => Error::Backend(format!("configure {step}: {message}")),
        // Preserve surface/device recovery variants for the host.
        other => other,
    }
}

fn heap(
    device: &ID3D12Device,
    kind: D3D12_DESCRIPTOR_HEAP_TYPE,
    count: u32,
    flags: D3D12_DESCRIPTOR_HEAP_FLAGS,
) -> Result<ID3D12DescriptorHeap> {
    unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: kind,
            NumDescriptors: count,
            Flags: flags,
            NodeMask: 0,
        })
    }
    .map_err(dx_error)
}

struct Event(HANDLE);
impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn dx_error(error: windows::core::Error) -> Error {
    match error.code() {
        DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET => Error::DeviceLost,
        _ => Error::Backend(error.to_string()),
    }
}
