//! Shared HDR tonemap pass for the Vulkan executor.
//!
//! The scene renders linear radiance into an `R16G16B16A16_SFLOAT` attachment;
//! this pass applies exposure and the legacy highlight shoulder once and
//! encodes sRGB into the presentation/capture image. Overlays use the separate
//! color-only load pass after this resolve.

use std::rc::Rc;

use ash::vk;

use super::context::Gpu;
use super::memory::Buffer;
use super::pipeline::{Pipelines, Shader};
use super::vk_error;
use crate::{Result, TONEMAP_SHADER};

pub(super) const TONEMAP_PARAMS_BYTES: u64 = 16;

pub(super) struct TonemapPass {
    gpu: Rc<Gpu>,
    pub source: vk::ImageView,
    pub history: Option<super::temporal::History>,
    uniform: Buffer,
    pass: vk::RenderPass,
    framebuffers: Vec<vk::Framebuffer>,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pool: vk::DescriptorPool,
    set: vk::DescriptorSet,
    pipeline: vk::Pipeline,
}

impl TonemapPass {
    pub fn new(
        gpu: &Rc<Gpu>,
        pipelines: &Pipelines,
        extent: [u32; 2],
        color_views: &[vk::ImageView],
        source: vk::ImageView,
        depth: Option<vk::ImageView>,
        temporal: bool,
    ) -> Result<Self> {
        let history = depth
            .map(|_| super::temporal::History::new(gpu, extent, pipelines.scene_format, temporal))
            .transpose()?;
        let pass = render_pass(&gpu.device, pipelines.format)?;
        let mut tonemap = Self {
            gpu: Rc::clone(gpu),
            source,
            history,
            uniform: Buffer::host(
                gpu,
                TONEMAP_PARAMS_BYTES,
                vk::BufferUsageFlags::UNIFORM_BUFFER,
            )?,
            pass,
            framebuffers: Vec::with_capacity(color_views.len()),
            set_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            pool: vk::DescriptorPool::null(),
            set: vk::DescriptorSet::null(),
            pipeline: vk::Pipeline::null(),
        };
        let device = &gpu.device;
        for view in color_views {
            let attachments = [*view];
            tonemap.framebuffers.push(unsafe {
                device
                    .create_framebuffer(
                        &vk::FramebufferCreateInfo::default()
                            .render_pass(pass)
                            .attachments(&attachments)
                            .width(extent[0])
                            .height(extent[1])
                            .layers(1),
                        None,
                    )
                    .map_err(vk_error)?
            });
        }
        let ty = vk::DescriptorType::SAMPLED_IMAGE;
        let uniform = vk::DescriptorType::UNIFORM_BUFFER;
        let binding = |index, kind| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(index)
                .descriptor_type(kind)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
        };
        let storage = vk::DescriptorType::STORAGE_BUFFER;
        let bindings = [
            binding(0, uniform),
            binding(1, ty),
            binding(2, ty),
            binding(3, storage),
            binding(4, uniform),
        ];
        let slots = if depth.is_some() { 5 } else { 2 };
        unsafe {
            tonemap.set_layout = device
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings[..slots]),
                    None,
                )
                .map_err(vk_error)?;
            tonemap.layout = device
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default().set_layouts(&[tonemap.set_layout]),
                    None,
                )
                .map_err(vk_error)?;
            tonemap.pool = device
                .create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default()
                        .max_sets(1)
                        .pool_sizes(&[
                            vk::DescriptorPoolSize {
                                ty: storage,
                                descriptor_count: 1,
                            },
                            vk::DescriptorPoolSize {
                                ty: uniform,
                                descriptor_count: 2,
                            },
                            vk::DescriptorPoolSize {
                                ty,
                                descriptor_count: 2,
                            },
                        ]),
                    None,
                )
                .map_err(vk_error)?;
            tonemap.set = device
                .allocate_descriptor_sets(
                    &vk::DescriptorSetAllocateInfo::default()
                        .descriptor_pool(tonemap.pool)
                        .set_layouts(&[tonemap.set_layout]),
                )
                .map_err(vk_error)?[0];
            let buffer = [vk::DescriptorBufferInfo::default()
                .buffer(tonemap.uniform.raw)
                .range(TONEMAP_PARAMS_BYTES)];
            let image = [vk::DescriptorImageInfo::default()
                .image_view(source)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
            device.update_descriptor_sets(
                &[
                    vk::WriteDescriptorSet::default()
                        .dst_set(tonemap.set)
                        .dst_binding(0)
                        .descriptor_type(uniform)
                        .buffer_info(&buffer),
                    vk::WriteDescriptorSet::default()
                        .dst_set(tonemap.set)
                        .dst_binding(1)
                        .descriptor_type(ty)
                        .image_info(&image),
                ],
                &[],
            );
            if let (Some(history), Some(depth)) = (&tonemap.history, depth) {
                let image = [vk::DescriptorImageInfo::default()
                    .image_view(depth)
                    .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
                let buffers = [
                    vk::DescriptorBufferInfo::default()
                        .buffer(history.banks.raw)
                        .range(history.banks.size),
                    vk::DescriptorBufferInfo::default()
                        .buffer(history.params.raw)
                        .range(history.params.size),
                ];
                let write = |i, kind| {
                    vk::WriteDescriptorSet::default()
                        .dst_set(tonemap.set)
                        .dst_binding(i)
                        .descriptor_type(kind)
                };
                device.update_descriptor_sets(
                    &[
                        write(2, ty).image_info(&image),
                        write(3, storage).buffer_info(&buffers[..1]),
                        write(4, uniform).buffer_info(&buffers[1..]),
                    ],
                    &[],
                );
            }
        }
        let source = if depth.is_some() {
            super::temporal::SOURCE
        } else {
            TONEMAP_SHADER
        };
        let (module, info) = super::super::shaders::parse(source)?;
        let vertex = Shader::new(gpu, &module, &info, "vs_main", naga::ShaderStage::Vertex)?;
        let fragment = Shader::new(gpu, &module, &info, "fs_main", naga::ShaderStage::Fragment)?;
        tonemap.pipeline = pipelines.create_for(
            &vertex,
            c"vs_main",
            Some((&fragment, c"fs_main")),
            super::pipeline::RasterTarget {
                pass,
                layout: tonemap.layout,
                color: true,
                depth_test: false,
                depth_write: false,
                vertex_stream: false,
                blend: false,
                cull: vk::CullModeFlags::NONE,
            },
        )?;
        Ok(tonemap)
    }

    pub fn prepare(&mut self, params: [f32; 4]) -> u64 {
        self.uniform.write(0, bytemuck::cast_slice(&params));
        TONEMAP_PARAMS_BYTES
    }

    pub unsafe fn record(&self, cmd: vk::CommandBuffer, index: usize, extent: [u32; 2]) {
        let Some(framebuffer) = self.framebuffers.get(index).copied() else {
            return;
        };
        let device = &self.gpu.device;
        let rect = vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent: vk::Extent2D {
                width: extent[0],
                height: extent[1],
            },
        };
        let viewport = vk::Viewport {
            width: extent[0] as f32,
            height: extent[1] as f32,
            max_depth: 1.0,
            ..Default::default()
        };
        unsafe {
            device.cmd_begin_render_pass(
                cmd,
                &vk::RenderPassBeginInfo::default()
                    .render_pass(self.pass)
                    .framebuffer(framebuffer)
                    .render_area(rect),
                vk::SubpassContents::INLINE,
            );
            device.cmd_set_viewport(cmd, 0, &[viewport]);
            device.cmd_set_scissor(cmd, 0, &[rect]);
            device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, self.pipeline);
            device.cmd_bind_descriptor_sets(
                cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.layout,
                0,
                &[self.set],
                &[],
            );
            device.cmd_draw(cmd, 3, 1, 0, 0);
            device.cmd_end_render_pass(cmd);
        }
    }
}

fn render_pass(device: &ash::Device, format: vk::Format) -> Result<vk::RenderPass> {
    use vk::{AccessFlags as A, PipelineStageFlags as S};
    let attachments = [vk::AttachmentDescription::default()
        .format(format)
        .samples(vk::SampleCountFlags::TYPE_1)
        .load_op(vk::AttachmentLoadOp::DONT_CARE)
        .store_op(vk::AttachmentStoreOp::STORE)
        .final_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)];
    let color = [vk::AttachmentReference {
        attachment: 0,
        layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    }];
    let passes = [vk::SubpassDescription::default()
        .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
        .color_attachments(&color)];
    let dependencies = [
        vk::SubpassDependency::default()
            .src_subpass(vk::SUBPASS_EXTERNAL)
            .dst_subpass(0)
            .src_stage_mask(S::FRAGMENT_SHADER)
            .src_access_mask(A::SHADER_READ)
            .dst_stage_mask(S::COLOR_ATTACHMENT_OUTPUT)
            .dst_access_mask(A::COLOR_ATTACHMENT_WRITE),
        vk::SubpassDependency::default()
            .src_subpass(0)
            .dst_subpass(vk::SUBPASS_EXTERNAL)
            .src_stage_mask(S::COLOR_ATTACHMENT_OUTPUT)
            .src_access_mask(A::COLOR_ATTACHMENT_WRITE)
            .dst_stage_mask(S::FRAGMENT_SHADER | S::COLOR_ATTACHMENT_OUTPUT)
            .dst_access_mask(A::SHADER_READ | A::COLOR_ATTACHMENT_WRITE),
    ];
    unsafe {
        device.create_render_pass(
            &vk::RenderPassCreateInfo::default()
                .attachments(&attachments)
                .subpasses(&passes)
                .dependencies(&dependencies),
            None,
        )
    }
    .map_err(vk_error)
}

impl Drop for TonemapPass {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        unsafe {
            device.destroy_pipeline(self.pipeline, None);
            for framebuffer in self.framebuffers.drain(..) {
                device.destroy_framebuffer(framebuffer, None);
            }
            device.destroy_render_pass(self.pass, None);
            device.destroy_descriptor_pool(self.pool, None);
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_descriptor_set_layout(self.set_layout, None);
        }
    }
}
