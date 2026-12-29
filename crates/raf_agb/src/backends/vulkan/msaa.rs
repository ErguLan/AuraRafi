//! Optional multisampled scene. Resolve both attachments before HDR effects.
//! Temporary attachments are discarded at subpass end. No multisampled UI.
use super::{context::Gpu, memory::Image, pipeline::DEPTH_FORMAT, vk_error};
use crate::Result;
use ash::vk;
use std::rc::Rc;

const HDR: vk::Format = vk::Format::R16G16B16A16_SFLOAT;

fn usage(depth: bool) -> vk::ImageUsageFlags {
    vk::ImageUsageFlags::TRANSIENT_ATTACHMENT
        | if depth {
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
        } else {
            vk::ImageUsageFlags::COLOR_ATTACHMENT
        }
}

pub(super) fn samples(gpu: &Gpu, [width, height]: [u32; 2], spare: u64) -> u32 {
    let bytes = u64::from(width) * u64::from(height) * 12;
    if gpu.requested_samples == 1 || bytes * 2 > spare {
        return 1;
    }
    let api = &gpu.instance.raw;
    let mut depth = vk::PhysicalDeviceDepthStencilResolveProperties::default();
    unsafe {
        api.get_physical_device_properties2(
            gpu.physical,
            &mut vk::PhysicalDeviceProperties2::default().push_next(&mut depth),
        );
    }
    if !depth
        .supported_depth_resolve_modes
        .contains(vk::ResolveModeFlags::SAMPLE_ZERO)
    {
        return 1;
    }
    let mut supported = vk::SampleCountFlags::TYPE_2 | vk::SampleCountFlags::TYPE_4;
    for (format, depth) in [(HDR, false), (DEPTH_FORMAT, true)] {
        let Ok(props) = (unsafe {
            api.get_physical_device_image_format_properties(
                gpu.physical,
                format,
                vk::ImageType::TYPE_2D,
                vk::ImageTiling::OPTIMAL,
                usage(depth),
                vk::ImageCreateFlags::empty(),
            )
        }) else {
            return 1;
        };
        if width > props.max_extent.width || height > props.max_extent.height {
            return 1;
        }
        supported &= props.sample_counts;
    }
    [4, 2]
        .into_iter()
        .find(|&n| {
            n <= gpu.requested_samples
                && bytes * u64::from(n) <= spare
                && supported.contains(vk::SampleCountFlags::from_raw(n))
        })
        .unwrap_or(1)
}

pub(super) fn images(
    gpu: &Rc<Gpu>,
    size: [u32; 2],
    samples: vk::SampleCountFlags,
) -> Result<[Image; 2]> {
    Ok([
        Image::with_samples(
            gpu,
            size,
            HDR,
            usage(false),
            vk::ImageAspectFlags::COLOR,
            1,
            samples,
        )?,
        Image::with_samples(
            gpu,
            size,
            DEPTH_FORMAT,
            usage(true),
            vk::ImageAspectFlags::DEPTH,
            1,
            samples,
        )?,
    ])
}

pub(super) fn render_pass(
    device: &ash::Device,
    format: vk::Format,
    samples: vk::SampleCountFlags,
) -> Result<vk::RenderPass> {
    use vk::{AttachmentLoadOp as Load, AttachmentStoreOp as Store, ImageLayout as L};
    let color = L::COLOR_ATTACHMENT_OPTIMAL;
    let depth = L::DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
    let attachment = |format, layout, resolved: bool| {
        vk::AttachmentDescription2::default()
            .format(format)
            .samples(if resolved {
                vk::SampleCountFlags::TYPE_1
            } else {
                samples
            })
            .load_op(if resolved {
                Load::DONT_CARE
            } else {
                Load::CLEAR
            })
            .store_op(if resolved {
                Store::STORE
            } else {
                Store::DONT_CARE
            })
            .stencil_load_op(Load::DONT_CARE)
            .stencil_store_op(Store::DONT_CARE)
            .final_layout(layout)
    };
    let attachments = [
        attachment(format, color, false),
        attachment(DEPTH_FORMAT, depth, false),
        attachment(format, color, true),
        attachment(DEPTH_FORMAT, depth, true),
    ];
    let reference = |index, layout| {
        vk::AttachmentReference2::default()
            .attachment(index)
            .layout(layout)
    };
    let colors = [reference(0, color)];
    let z = reference(1, depth);
    let outputs = [reference(2, color)];
    let z_out = reference(3, depth);
    let mut resolve = vk::SubpassDescriptionDepthStencilResolve::default()
        .depth_resolve_mode(vk::ResolveModeFlags::SAMPLE_ZERO)
        .depth_stencil_resolve_attachment(&z_out);
    let passes = [vk::SubpassDescription2::default()
        .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
        .color_attachments(&colors)
        .depth_stencil_attachment(&z)
        .resolve_attachments(&outputs)
        .push_next(&mut resolve)];
    let stages = vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT
        | vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS
        | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS;
    let deps = [vk::SubpassDependency2::default()
        .src_subpass(vk::SUBPASS_EXTERNAL)
        .dst_subpass(0)
        .src_stage_mask(stages)
        .dst_stage_mask(stages)
        .dst_access_mask(
            vk::AccessFlags::COLOR_ATTACHMENT_WRITE
                | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
        )];
    unsafe {
        device.create_render_pass2(
            &vk::RenderPassCreateInfo2::default()
                .attachments(&attachments)
                .subpasses(&passes)
                .dependencies(&deps),
            None,
        )
    }
    .map_err(vk_error)
}
