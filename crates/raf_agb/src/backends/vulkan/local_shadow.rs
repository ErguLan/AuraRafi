//! Bounded local spot-light shadow atlas for the Vulkan executor.
//!
//! The atlas is one fixed 1024 squared depth image split into four 512 squared
//! viewports. The retained caster batches are drawn once per active slot with
//! the slot-specific `local_shadow_depth_N` entry point, which reads its light
//! matrix from the shared record table. Selection is frame state; the atlas is
//! re-rendered only when the caller's content key changes.

use std::rc::Rc;

use ash::vk;

use crate::{DrawMode, Result, LOCAL_SHADOW_ATLAS_SIDE, LOCAL_SHADOW_RECORD_VECS};

use super::context::Gpu;
use super::memory::{Buffer, Image};
use super::pipeline::{bind_geometry, draw_batch, Pipelines, RasterTarget, Shader, DEPTH_FORMAT};
use super::vk_error;
use super::Resident;

const SHADER: &str = concat!(
    include_str!("../../shaders/draw.wgsl"),
    include_str!("../../shaders/shadow.wgsl")
);

const TILE_SIDE: u32 = crate::LOCAL_SHADOW_TILE_SIDE;
const RECORDS_BYTES: usize = LOCAL_SHADOW_RECORD_VECS * std::mem::size_of::<[f32; 4]>();

pub(super) const fn records_bytes() -> u64 {
    RECORDS_BYTES as u64
}

/// Moves a freshly created atlas image into the depth-read-only layout its
/// descriptor declares. The render pass keeps the same final layout, so this
/// is a one-time initialization instead of a per-frame barrier.
pub(super) unsafe fn transition_to_sample(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    image: vk::Image,
) {
    use vk::{AccessFlags as A, ImageLayout as L, PipelineStageFlags as S};
    let barrier = vk::ImageMemoryBarrier::default()
        .old_layout(L::UNDEFINED)
        .new_layout(L::DEPTH_STENCIL_READ_ONLY_OPTIMAL)
        .src_access_mask(A::empty())
        .dst_access_mask(A::SHADER_READ)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(
            vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::DEPTH)
                .level_count(1)
                .layer_count(1),
        );
    unsafe {
        device.cmd_pipeline_barrier(
            cmd,
            S::TOP_OF_PIPE,
            S::FRAGMENT_SHADER,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier],
        );
    }
}

/// Device-level atlas image and record table. Created with the executor and
/// kept across target/pipeline reconfiguration so descriptor sets never point
/// at a destroyed image.
pub(super) struct Atlas {
    pub image: Image,
    pub records: Buffer,
    last: Option<[[f32; 4]; LOCAL_SHADOW_RECORD_VECS]>,
}

impl Atlas {
    pub fn new(gpu: &Rc<Gpu>) -> Result<Self> {
        let image = Image::new(
            gpu,
            [LOCAL_SHADOW_ATLAS_SIDE; 2],
            DEPTH_FORMAT,
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
            vk::ImageAspectFlags::DEPTH,
        )?;
        let mut records = Buffer::host(
            gpu,
            RECORDS_BYTES as u64,
            vk::BufferUsageFlags::STORAGE_BUFFER,
        )?;
        records.write(0, &[0u8; RECORDS_BYTES]);
        Ok(Self {
            image,
            records,
            last: None,
        })
    }

    /// Uploads the fixed record table when it changed.
    pub fn prepare(&mut self, records: &[[f32; 4]; LOCAL_SHADOW_RECORD_VECS]) -> u64 {
        if self.last.as_ref() == Some(records) {
            return 0;
        }
        self.records.write(0, bytemuck::cast_slice(records.as_slice()));
        self.last = Some(*records);
        RECORDS_BYTES as u64
    }

    pub fn bytes(&self) -> u64 {
        crate::local_shadow_atlas_bytes(LOCAL_SHADOW_ATLAS_SIDE)
    }
}

/// Render-pass and caster pipelines for the atlas. The image is owned by
/// [`Atlas`] so this object can be recreated without invalidating bindings.
pub(super) struct Pass {
    gpu: Rc<Gpu>,
    pass: vk::RenderPass,
    framebuffer: vk::Framebuffer,
    layout: vk::PipelineLayout,
    caster: [vk::Pipeline; crate::LOCAL_SHADOW_MAX_LIGHTS],
    last_key: Option<u64>,
}

impl Pass {
    pub fn new(gpu: &Rc<Gpu>, pipelines: &Pipelines, atlas: &Atlas) -> Result<Self> {
        let device = &gpu.device;
        let pass = render_pass(device)?;
        let framebuffer = unsafe {
            device.create_framebuffer(
                &vk::FramebufferCreateInfo::default()
                    .render_pass(pass)
                    .attachments(&[atlas.image.view])
                    .width(LOCAL_SHADOW_ATLAS_SIDE)
                    .height(LOCAL_SHADOW_ATLAS_SIDE)
                    .layers(1),
                None,
            )
        }
        .map_err(vk_error)?;
        let layout = pipelines.material_pipeline_layout();
        let (module, info) = super::super::shaders::parse(SHADER)?;
        let shader = |entry, stage| Shader::new(gpu, &module, &info, entry, stage);
        let fragment = shader("shadow_caster", naga::ShaderStage::Fragment)?;
        let mut caster = [vk::Pipeline::null(); crate::LOCAL_SHADOW_MAX_LIGHTS];
        for (slot, pipeline) in caster.iter_mut().enumerate() {
            let entry = match slot {
                0 => "local_shadow_depth_0",
                1 => "local_shadow_depth_1",
                2 => "local_shadow_depth_2",
                _ => "local_shadow_depth_3",
            };
            let vertex = shader(entry, naga::ShaderStage::Vertex)?;
            *pipeline = pipelines.create_for(
                &vertex,
                match slot {
                    0 => c"local_shadow_depth_0",
                    1 => c"local_shadow_depth_1",
                    2 => c"local_shadow_depth_2",
                    _ => c"local_shadow_depth_3",
                },
                Some((&fragment, c"shadow_caster")),
                RasterTarget {
                    pass,
                    layout,
                    color: false,
                    depth_test: true,
                    depth_write: true,
                    vertex_stream: true,
                    blend: false,
                    cull: vk::CullModeFlags::NONE,
                },
            )?;
        }
        Ok(Self {
            gpu: Rc::clone(gpu),
            pass,
            framebuffer,
            layout,
            caster,
            last_key: None,
        })
    }

    /// Records the active tiles. The whole atlas is cleared first, then each
    /// slot viewport draws the retained local caster list. Returns draw count.
    pub fn record(
        &mut self,
        cmd: vk::CommandBuffer,
        resident: &Resident,
        count: u32,
        content_key: u64,
    ) -> u32 {
        if self.last_key == Some(content_key) || count == 0 {
            return 0;
        }
        let device = &self.gpu.device;
        let count = count.min(crate::LOCAL_SHADOW_MAX_LIGHTS as u32);
        let clear = [vk::ClearValue {
            depth_stencil: vk::ClearDepthStencilValue {
                depth: 1.,
                stencil: 0,
            },
        }];
        let bind = vk::PipelineBindPoint::GRAPHICS;
        let mut draws = 0;
        unsafe {
            device.cmd_begin_render_pass(
                cmd,
                &vk::RenderPassBeginInfo::default()
                    .render_pass(self.pass)
                    .framebuffer(self.framebuffer)
                    .render_area(
                        vk::Rect2D::default().extent(vk::Extent2D {
                            width: LOCAL_SHADOW_ATLAS_SIDE,
                            height: LOCAL_SHADOW_ATLAS_SIDE,
                        }),
                    )
                    .clear_values(&clear),
                vk::SubpassContents::INLINE,
            );
            for slot in 0..count {
                let x = (slot % 2) * TILE_SIDE;
                let y = (slot / 2) * TILE_SIDE;
                let rect = vk::Rect2D {
                    offset: vk::Offset2D {
                        x: x as i32,
                        y: y as i32,
                    },
                    extent: vk::Extent2D {
                        width: TILE_SIDE,
                        height: TILE_SIDE,
                    },
                };
                let viewport = vk::Viewport {
                    x: x as f32,
                    y: y as f32,
                    width: TILE_SIDE as f32,
                    height: TILE_SIDE as f32,
                    max_depth: 1.,
                    ..Default::default()
                };
                device.cmd_set_viewport(cmd, 0, &[viewport]);
                device.cmd_set_scissor(cmd, 0, &[rect]);
                device.cmd_bind_pipeline(cmd, bind, self.caster[slot as usize]);
                bind_geometry(device, cmd, resident);
                let mut texture = None;
                for batch in resident
                    .local_shadow_batches
                    .iter()
                    .filter(|batch| batch.mode == DrawMode::Scene)
                {
                    if texture != Some(batch.texture_group) {
                        texture = Some(batch.texture_group);
                        let set = (batch.texture_group as usize)
                            .min(resident.descriptors.sets.len().saturating_sub(1));
                        device.cmd_bind_descriptor_sets(
                            cmd,
                            bind,
                            self.layout,
                            0,
                            &[resident.descriptors.sets[set]],
                            &[],
                        );
                    }
                    draw_batch(device, cmd, batch);
                    draws += 1;
                }
            }
            device.cmd_end_render_pass(cmd);
        }
        self.last_key = Some(content_key);
        draws
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        unsafe {
            for pipeline in self.caster {
                if pipeline != vk::Pipeline::null() {
                    device.destroy_pipeline(pipeline, None);
                }
            }
            device.destroy_framebuffer(self.framebuffer, None);
            device.destroy_render_pass(self.pass, None);
        }
    }
}

fn render_pass(device: &ash::Device) -> Result<vk::RenderPass> {
    use vk::{AccessFlags as A, PipelineStageFlags as S};
    let attachment = [vk::AttachmentDescription::default()
        .format(DEPTH_FORMAT)
        .samples(vk::SampleCountFlags::TYPE_1)
        .load_op(vk::AttachmentLoadOp::CLEAR)
        .store_op(vk::AttachmentStoreOp::STORE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .final_layout(vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL)];
    let reference = vk::AttachmentReference {
        attachment: 0,
        layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
    };
    let subpass = [vk::SubpassDescription::default()
        .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
        .depth_stencil_attachment(&reference)];
    let tests = S::EARLY_FRAGMENT_TESTS | S::LATE_FRAGMENT_TESTS;
    let dependencies = [
        vk::SubpassDependency::default()
            .src_subpass(vk::SUBPASS_EXTERNAL)
            .dst_subpass(0)
            .src_stage_mask(S::FRAGMENT_SHADER)
            .src_access_mask(A::SHADER_READ)
            .dst_stage_mask(tests)
            .dst_access_mask(A::DEPTH_STENCIL_ATTACHMENT_WRITE),
        vk::SubpassDependency::default()
            .src_subpass(0)
            .dst_subpass(vk::SUBPASS_EXTERNAL)
            .src_stage_mask(tests)
            .src_access_mask(A::DEPTH_STENCIL_ATTACHMENT_WRITE)
            .dst_stage_mask(S::FRAGMENT_SHADER)
            .dst_access_mask(A::SHADER_READ),
    ];
    unsafe {
        device.create_render_pass(
            &vk::RenderPassCreateInfo::default()
                .attachments(&attachment)
                .subpasses(&subpass)
                .dependencies(&dependencies),
            None,
        )
    }
    .map_err(vk_error)
}
