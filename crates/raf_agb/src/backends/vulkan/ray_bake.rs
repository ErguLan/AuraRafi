//! Optional, worker-only probe visibility. No device, pipeline or scratch
//! allocations are made by interactive presentation or the default CPU bake.
use super::{context, vk_error, Buffer, Gpu, Submission};
use crate::{Error, Result};
use ash::{khr::acceleration_structure, vk};
use std::rc::Rc;

const BATCH: usize = 16384;
const ADDRESS: vk::BufferUsageFlags = vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
const INPUT: vk::BufferUsageFlags =
    vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR;
const STORAGE: vk::BufferUsageFlags = vk::BufferUsageFlags::STORAGE_BUFFER;

fn address(gpu: &Gpu, buffer: &Buffer) -> u64 {
    unsafe {
        gpu.device
            .get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buffer.raw))
    }
}

struct Tree {
    api: acceleration_structure::Device,
    raw: vk::AccelerationStructureKHR,
    _storage: Buffer,
}

impl Drop for Tree {
    fn drop(&mut self) {
        unsafe { self.api.destroy_acceleration_structure(self.raw, None) };
    }
}

fn build(
    gpu: &Rc<Gpu>,
    submit: &mut Submission,
    alignment: u64,
    geometry: vk::AccelerationStructureGeometryKHR<'_>,
    count: u32,
    kind: vk::AccelerationStructureTypeKHR,
    budget: &mut u64,
) -> Result<Tree> {
    let api = acceleration_structure::Device::new(&gpu.instance.raw, &gpu.device);
    let geometries = [geometry];
    let mut desc = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(kind)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
        .geometries(&geometries);
    let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
    unsafe {
        api.get_acceleration_structure_build_sizes(
            vk::AccelerationStructureBuildTypeKHR::DEVICE,
            &desc,
            &[count],
            &mut sizes,
        )
    };
    let requested = sizes
        .acceleration_structure_size
        .saturating_add(sizes.build_scratch_size)
        .saturating_add(alignment);
    *budget = budget.checked_sub(requested).ok_or(Error::Budget {
        requested,
        available: *budget,
    })?;
    let scratch = Buffer::local(gpu, sizes.build_scratch_size + alignment, STORAGE | ADDRESS)?;
    let storage = Buffer::local(
        gpu,
        sizes.acceleration_structure_size,
        vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR | ADDRESS,
    )?;
    let create = vk::AccelerationStructureCreateInfoKHR::default()
        .ty(kind)
        .buffer(storage.raw)
        .size(storage.size);
    let raw = unsafe { api.create_acceleration_structure(&create, None) }.map_err(vk_error)?;
    let tree = Tree {
        api,
        raw,
        _storage: storage,
    };
    let scratch_address = (address(gpu, &scratch) + alignment - 1) & !(alignment - 1);
    desc = desc
        .dst_acceleration_structure(raw)
        .scratch_data(vk::DeviceOrHostAddressKHR {
            device_address: scratch_address,
        });
    let cmd = submit.begin()?;
    unsafe {
        tree.api.cmd_build_acceleration_structures(
            cmd,
            &[desc],
            &[&[vk::AccelerationStructureBuildRangeInfoKHR::default().primitive_count(count)]],
        );
        gpu.device.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::ACCELERATION_STRUCTURE_BUILD_KHR,
            vk::PipelineStageFlags::ACCELERATION_STRUCTURE_BUILD_KHR
                | vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::DependencyFlags::empty(),
            &[vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::ACCELERATION_STRUCTURE_WRITE_KHR)
                .dst_access_mask(vk::AccessFlags::ACCELERATION_STRUCTURE_READ_KHR)],
            &[],
            &[],
        );
    }
    submit.submit(None)?;
    submit.wait(u64::MAX)?;
    Ok(tree)
}

fn spirv() -> Result<Vec<u32>> {
    let source = include_str!("../../shaders/probe_visibility.wgsl");
    let module = naga::front::wgsl::parse_str(source)
        .map_err(|e| Error::Backend(e.emit_to_string(source)))?;
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::RAY_QUERY,
    )
    .validate(&module)
    .map_err(|e| Error::Backend(e.to_string()))?;
    let options = naga::back::spv::Options {
        lang_version: (1, 4),
        ..Default::default()
    };
    naga::back::spv::write_vec(
        &module,
        &info,
        &options,
        Some(&naga::back::spv::PipelineOptions {
            shader_stage: naga::ShaderStage::Compute,
            entry_point: "probe".into(),
        }),
    )
    .map_err(|e| Error::Backend(e.to_string()))
}

#[test]
fn probe_shader_compiles_to_spirv() {
    assert_eq!(spirv().unwrap()[0], 0x07230203);
}

/// A bounded acceleration structure and two reusable coherent buffers.
pub struct ProbeTracer {
    submit: Submission,
    _top: Tree,
    _bottom: Tree,
    rays: Buffer,
    hits: Buffer,
    set_layout: vk::DescriptorSetLayout,
    pool: vk::DescriptorPool,
    set: vk::DescriptorSet,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
}

impl ProbeTracer {
    pub fn new(triangles: &[[[f32; 3]; 3]]) -> Result<Self> {
        if triangles.is_empty()
            || triangles.len() > 1_000_000
            || triangles.iter().flatten().flatten().any(|x| !x.is_finite())
        {
            return Err(Error::Invalid(
                "invalid ray bake geometry or primitive budget",
            ));
        }
        let (gpu, alignment) = context::open_ray_query()?;
        let mut submit = Submission::new(&gpu, false)?;
        let bytes: &[u8] = bytemuck::cast_slice(triangles);
        let mut budget = 128 * 1024 * 1024u64 - bytes.len() as u64 - (BATCH as u64 * 36 + 64);
        let mut vertices = Buffer::host(&gpu, bytes.len() as u64, INPUT | ADDRESS)?;
        vertices.write(0, bytes);
        let data = vk::AccelerationStructureGeometryTrianglesDataKHR::default()
            .vertex_format(vk::Format::R32G32B32_SFLOAT)
            .vertex_data(vk::DeviceOrHostAddressConstKHR {
                device_address: address(&gpu, &vertices),
            })
            .vertex_stride(12)
            .max_vertex(triangles.len() as u32 * 3 - 1)
            .index_type(vk::IndexType::NONE_KHR);
        let geometry = vk::AccelerationStructureGeometryKHR::default()
            .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
            .flags(vk::GeometryFlagsKHR::OPAQUE)
            .geometry(vk::AccelerationStructureGeometryDataKHR { triangles: data });
        let bottom = build(
            &gpu,
            &mut submit,
            alignment,
            geometry,
            triangles.len() as u32,
            vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL,
            &mut budget,
        )?;
        drop(vertices);
        let base = unsafe {
            bottom.api.get_acceleration_structure_device_address(
                &vk::AccelerationStructureDeviceAddressInfoKHR::default()
                    .acceleration_structure(bottom.raw),
            )
        };
        // 3x4 row-major identity, custom index/mask, SBT offset/flags, address.
        let record = [
            1f32.to_bits(),
            0,
            0,
            0,
            0,
            1f32.to_bits(),
            0,
            0,
            0,
            0,
            1f32.to_bits(),
            0,
            0xff000000,
            0,
            base as u32,
            (base >> 32) as u32,
        ];
        let mut instance = Buffer::host(&gpu, 64, INPUT | ADDRESS)?;
        instance.write(0, bytemuck::cast_slice(&record));
        let instances = vk::AccelerationStructureGeometryInstancesDataKHR::default().data(
            vk::DeviceOrHostAddressConstKHR {
                device_address: address(&gpu, &instance),
            },
        );
        let scene = vk::AccelerationStructureGeometryKHR::default()
            .geometry_type(vk::GeometryTypeKHR::INSTANCES)
            .geometry(vk::AccelerationStructureGeometryDataKHR { instances });
        let top = build(
            &gpu,
            &mut submit,
            alignment,
            scene,
            1,
            vk::AccelerationStructureTypeKHR::TOP_LEVEL,
            &mut budget,
        )?;
        let mut tracer = Self {
            submit,
            _top: top,
            _bottom: bottom,
            rays: Buffer::host(&gpu, BATCH as u64 * 32, STORAGE)?,
            hits: Buffer::host(&gpu, BATCH as u64 * 4, STORAGE)?,
            set_layout: vk::DescriptorSetLayout::null(),
            pool: vk::DescriptorPool::null(),
            set: vk::DescriptorSet::null(),
            layout: vk::PipelineLayout::null(),
            pipeline: vk::Pipeline::null(),
        };
        tracer.prepare()?;
        Ok(tracer)
    }

    fn prepare(&mut self) -> Result<()> {
        let code = spirv()?;
        let d = &self.submit.gpu.device;
        let accel = vk::DescriptorType::ACCELERATION_STRUCTURE_KHR;
        let storage = vk::DescriptorType::STORAGE_BUFFER;
        let binding = |i, ty| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(i)
                .descriptor_type(ty)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        };
        let bindings = [binding(0, accel), binding(1, storage), binding(2, storage)];
        unsafe {
            self.set_layout = d
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                    None,
                )
                .map_err(vk_error)?;
            let layouts = [self.set_layout];
            self.layout = d
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts),
                    None,
                )
                .map_err(vk_error)?;
            let sizes = [
                vk::DescriptorPoolSize {
                    ty: accel,
                    descriptor_count: 1,
                },
                vk::DescriptorPoolSize {
                    ty: storage,
                    descriptor_count: 2,
                },
            ];
            self.pool = d
                .create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default()
                        .pool_sizes(&sizes)
                        .max_sets(1),
                    None,
                )
                .map_err(vk_error)?;
            self.set = d
                .allocate_descriptor_sets(
                    &vk::DescriptorSetAllocateInfo::default()
                        .descriptor_pool(self.pool)
                        .set_layouts(&layouts),
                )
                .map_err(vk_error)?[0];
            let structures = [self._top.raw];
            let mut world = vk::WriteDescriptorSetAccelerationStructureKHR::default()
                .acceleration_structures(&structures);
            let buffer = |b: &Buffer| {
                vk::DescriptorBufferInfo::default()
                    .buffer(b.raw)
                    .range(b.size)
            };
            let buffers = [buffer(&self.rays), buffer(&self.hits)];
            let write = |i, ty| {
                vk::WriteDescriptorSet::default()
                    .dst_set(self.set)
                    .dst_binding(i)
                    .descriptor_type(ty)
                    .descriptor_count(1)
            };
            d.update_descriptor_sets(
                &[
                    write(0, accel).push_next(&mut world),
                    write(1, storage).buffer_info(&buffers[..1]),
                    write(2, storage).buffer_info(&buffers[1..]),
                ],
                &[],
            );
            let shader = d
                .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&code), None)
                .map_err(vk_error)?;
            let stage = vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(shader)
                .name(c"probe");
            let info = vk::ComputePipelineCreateInfo::default()
                .stage(stage)
                .layout(self.layout);
            let result = d.create_compute_pipelines(vk::PipelineCache::null(), &[info], None);
            d.destroy_shader_module(shader, None);
            self.pipeline = result.map_err(|(partial, e)| {
                for pipeline in partial {
                    d.destroy_pipeline(pipeline, None);
                }
                vk_error(e)
            })?[0];
        }
        Ok(())
    }

    /// Each record is [origin.xyz, enabled, direction.xyz, 0].
    pub fn visible(&mut self, rays: &[[f32; 8]]) -> Result<Vec<u8>> {
        if rays.is_empty() || rays.len() > BATCH {
            return Err(Error::Invalid("probe ray batch size"));
        }
        if rays.iter().any(|ray| {
            !ray.iter().all(|x| x.is_finite()) || ray[3] < 0.5
                || ray[4..7].iter().all(|&d| d == 0.)
        }) {
            return Err(Error::Invalid("invalid probe visibility ray"));
        }
        let groups = rays.len().div_ceil(64);
        self.rays.write(0, bytemuck::cast_slice(rays));
        let padding = groups * 64 - rays.len();
        if padding > 0 {
            self.rays
                .write(rays.len() as u64 * 32, &[0u8; 2048][..padding * 32]);
        }
        let cmd = self.submit.begin()?;
        let d = &self.submit.gpu.device;
        unsafe {
            d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, self.pipeline);
            d.cmd_bind_descriptor_sets(
                cmd,
                vk::PipelineBindPoint::COMPUTE,
                self.layout,
                0,
                &[self.set],
                &[],
            );
            d.cmd_dispatch(cmd, groups as u32, 1, 1);
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &[vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                    .dst_access_mask(vk::AccessFlags::HOST_READ)],
                &[],
                &[],
            );
        }
        self.submit.submit(None)?;
        self.submit.wait(u64::MAX)?;
        Ok(self
            .hits
            .read(rays.len() * 4)
            .chunks_exact(4)
            .map(|hit| hit[0])
            .collect())
    }
}
impl Drop for ProbeTracer {
    fn drop(&mut self) {
        let d = &self.submit.gpu.device;
        unsafe {
            d.destroy_pipeline(self.pipeline, None);
            d.destroy_pipeline_layout(self.layout, None);
            d.destroy_descriptor_pool(self.pool, None);
            d.destroy_descriptor_set_layout(self.set_layout, None);
        }
    }
}
