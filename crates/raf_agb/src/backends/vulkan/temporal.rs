//! Optional camera reprojection for the Vulkan HDR resolve. The scene pass
//! stores depth only while depth effects or history are active. Resizing destroys both banks.
use super::{pipeline, Buffer, Frame, Gpu, RasterUniforms};
use crate::backends::resolve::{ResolveParams, ResolveState};
use crate::Result;
use ash::vk;
use std::rc::Rc;

pub(super) const SOURCE: &str = crate::backends::resolve::SOURCE;

pub(super) struct History {
    gpu: Rc<Gpu>,
    pub pass: vk::RenderPass,
    pub temporal: bool,
    pub banks: Buffer,
    pub params: Buffer,
    state: ResolveState,
}

pub(super) const PARAM_BYTES: u64 = std::mem::size_of::<ResolveParams>() as u64;

impl History {
    pub fn new(
        gpu: &Rc<Gpu>,
        extent: [u32; 2],
        format: vk::Format,
        temporal: bool,
    ) -> Result<Self> {
        let banks = Buffer::local(
            gpu,
            // Keep the common descriptor valid even when the shader skips both banks.
            if temporal {
                crate::device::temporal_bytes(extent)
            } else {
                16
            },
            vk::BufferUsageFlags::STORAGE_BUFFER,
        )?;
        let params = Buffer::host(gpu, PARAM_BYTES, vk::BufferUsageFlags::UNIFORM_BUFFER)?;
        Ok(Self {
            gpu: Rc::clone(gpu),
            pass: pipeline::create_render_pass(&gpu.device, format, true)?,
            banks,
            params,
            temporal,
            state: ResolveState::default(),
        })
    }

    pub fn prepare(&mut self, frame: &Frame, extent: [u32; 2], uniforms: &mut RasterUniforms) {
        let params = self.state.prepare(frame, extent, uniforms, self.temporal);
        self.params.write(0, bytemuck::bytes_of(&params));
    }

    pub fn barrier(&self, cmd: vk::CommandBuffer, depth: vk::Image) {
        use vk::{AccessFlags as A, PipelineStageFlags as S};
        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::DEPTH)
            .level_count(1)
            .layer_count(1);
        let image = vk::ImageMemoryBarrier::default()
            .image(depth)
            .subresource_range(range)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .old_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
            .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
            .src_access_mask(A::DEPTH_STENCIL_ATTACHMENT_WRITE | A::COLOR_ATTACHMENT_WRITE)
            .dst_access_mask(A::SHADER_READ);
        let memory = vk::MemoryBarrier::default()
            .src_access_mask(A::SHADER_WRITE)
            .dst_access_mask(A::SHADER_READ | A::SHADER_WRITE);
        unsafe {
            self.gpu.device.cmd_pipeline_barrier(
                cmd,
                S::EARLY_FRAGMENT_TESTS
                    | S::LATE_FRAGMENT_TESTS
                    | S::COLOR_ATTACHMENT_OUTPUT
                    | S::FRAGMENT_SHADER,
                S::FRAGMENT_SHADER,
                vk::DependencyFlags::empty(),
                &[memory],
                &[],
                &[image],
            )
        };
    }
}

impl Drop for History {
    fn drop(&mut self) {
        unsafe { self.gpu.device.destroy_render_pass(self.pass, None) }
    }
}

#[test]
fn temporal_shader_validates() {
    crate::backends::shaders::parse(SOURCE).unwrap();
}
