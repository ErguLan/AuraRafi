use std::rc::Rc;

use ash::{khr, vk};

use crate::{Error, Result};

use super::{
    context::{Gpu, Surface},
    memory::{image_view, Image},
    pipeline::{Pipelines, DEPTH_FORMAT},
    vk_error,
};

pub(super) struct Target {
    pub framebuffers: Vec<vk::Framebuffer>,
    /// Color-only load framebuffers for overlays after the tonemap.
    overlay_framebuffers: Vec<vk::Framebuffer>,
    pub extent: vk::Extent2D,
    pub(super) depth: Image,
    /// Linear scene target when the plan requests HDR output.
    hdr: Option<Image>,
    msaa: Option<[Image; 2]>,
    color: Color,
    gpu: Rc<Gpu>,
}

enum Color {
    Offscreen(Image),
    Window(Swapchain),
}

impl Target {
    pub fn depth_view(&self) -> vk::ImageView {
        self.depth.view
    }

    pub fn new(
        gpu: &Rc<Gpu>,
        surface: Option<&Surface>,
        pipelines: &Pipelines,
        size: [u32; 2],
        hdr: bool,
    ) -> Result<Self> {
        let [width, height] = size;
        let extent = vk::Extent2D { width, height };
        let color = match surface {
            Some(surface) => Color::Window(Swapchain::new(gpu, surface, extent)?),
            None => Color::Offscreen(Image::new(
                gpu,
                size,
                pipelines.format,
                vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
                vk::ImageAspectFlags::COLOR,
            )?),
        };
        let hdr = if hdr {
            Some(Image::new(
                gpu,
                size,
                pipelines.scene_format,
                vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
                vk::ImageAspectFlags::COLOR,
            )?)
        } else {
            None
        };
        let depth = Image::new(
            gpu,
            size,
            DEPTH_FORMAT,
            if hdr.is_some() && gpu.temporal && gpu.supports_sampled_depth(DEPTH_FORMAT) {
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED
            } else {
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
            },
            vk::ImageAspectFlags::DEPTH,
        )?;
        let msaa = if pipelines.samples != vk::SampleCountFlags::TYPE_1 {
            Some(super::msaa::images(gpu, size, pipelines.samples)?)
        } else {
            None
        };
        let mut target = Self {
            msaa,
            gpu: Rc::clone(gpu),
            depth,
            hdr,
            color,
            extent,
            framebuffers: Vec::new(),
            overlay_framebuffers: Vec::new(),
        };
        let color_views: Vec<vk::ImageView> = match &target.color {
            Color::Offscreen(image) => vec![image.view],
            Color::Window(window) => window.views.clone(),
        };
        let views: Vec<vk::ImageView> = if target.hdr.is_some() {
            vec![target.hdr.as_ref().unwrap().view]
        } else {
            color_views.clone()
        };
        for view in views {
            let resolved = [view, target.depth.view];
            let multisampled;
            let attachments: &[vk::ImageView] = if let Some([color, depth]) = &target.msaa {
                multisampled = [color.view, depth.view, view, target.depth.view];
                &multisampled
            } else {
                &resolved
            };
            let info = vk::FramebufferCreateInfo::default()
                .render_pass(pipelines.render_pass)
                .attachments(attachments)
                .width(width)
                .height(height)
                .layers(1);
            target
                .framebuffers
                .push(unsafe { gpu.device.create_framebuffer(&info, None) }.map_err(vk_error)?);
        }
        for view in color_views {
            let attachments = [view];
            let info = vk::FramebufferCreateInfo::default()
                .render_pass(pipelines.color_pass)
                .attachments(&attachments)
                .width(width)
                .height(height)
                .layers(1);
            target
                .overlay_framebuffers
                .push(unsafe { gpu.device.create_framebuffer(&info, None) }.map_err(vk_error)?);
        }
        Ok(target)
    }

    pub fn hdr_view(&self) -> Option<vk::ImageView> {
        self.hdr.as_ref().map(|image| image.view)
    }

    pub fn hdr_image(&self) -> Option<vk::Image> {
        self.hdr.as_ref().map(|image| image.raw)
    }

    pub fn overlay_framebuffer(&self, index: usize) -> vk::Framebuffer {
        self.overlay_framebuffers
            .get(index)
            .copied()
            .unwrap_or(vk::Framebuffer::null())
    }

    pub fn color_views(&self) -> Vec<vk::ImageView> {
        match &self.color {
            Color::Offscreen(image) => vec![image.view],
            Color::Window(window) => window.views.clone(),
        }
    }

    pub fn scene_framebuffer(&self, index: usize) -> vk::Framebuffer {
        if self.hdr.is_some() {
            self.framebuffers[0]
        } else {
            self.framebuffers[index]
        }
    }

    pub fn offscreen(&self) -> Result<&Image> {
        match &self.color {
            Color::Offscreen(image) => Ok(image),
            Color::Window(_) => Err(Error::Invalid("capture requires an offscreen target")),
        }
    }

    pub fn image(&self, index: usize) -> vk::Image {
        match &self.color {
            Color::Offscreen(image) => image.raw,
            Color::Window(window) => window.images[index],
        }
    }

    pub fn acquire(&self, available: vk::Semaphore) -> Result<(usize, Option<vk::Semaphore>)> {
        let Color::Window(window) = &self.color else {
            return Ok((0, None));
        };
        let (index, _) = unsafe {
            window
                .api
                .acquire_next_image(window.raw, 0, available, vk::Fence::null())
        }
        .map_err(vk_error)?;
        Ok((index as usize, Some(window.rendered[index as usize])))
    }

    pub fn present(&self, index: usize, signal: Option<vk::Semaphore>) -> Result<()> {
        let Color::Window(window) = &self.color else {
            return Ok(());
        };
        let semaphores = [signal.expect("acquired swapchain image")];
        let swapchains = [window.raw];
        let indices = [index as u32];
        let info = vk::PresentInfoKHR::default()
            .wait_semaphores(&semaphores)
            .swapchains(&swapchains)
            .image_indices(&indices);
        let _ = unsafe { window.api.queue_present(self.gpu.queue, &info) }.map_err(vk_error)?;
        Ok(())
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        for framebuffer in self.framebuffers.drain(..) {
            unsafe { self.gpu.device.destroy_framebuffer(framebuffer, None) };
        }
        for framebuffer in self.overlay_framebuffers.drain(..) {
            unsafe { self.gpu.device.destroy_framebuffer(framebuffer, None) };
        }
    }
}

struct Swapchain {
    gpu: Rc<Gpu>,
    api: khr::swapchain::Device,
    raw: vk::SwapchainKHR,
    images: Vec<vk::Image>,
    views: Vec<vk::ImageView>,
    rendered: Vec<vk::Semaphore>,
}

impl Swapchain {
    fn new(gpu: &Rc<Gpu>, surface: &Surface, extent: vk::Extent2D) -> Result<Self> {
        let api = gpu.swapchain_api();
        let caps = unsafe {
            surface
                .api
                .get_physical_device_surface_capabilities(gpu.physical, surface.raw)
        }
        .map_err(vk_error)?;
        let format = surface.choose_format(gpu.physical)?;
        let surface_extent = caps.current_extent;
        if (surface_extent.width != u32::MAX && surface_extent != extent)
            || !(caps.min_image_extent.width..=caps.max_image_extent.width).contains(&extent.width)
            || !(caps.min_image_extent.height..=caps.max_image_extent.height)
                .contains(&extent.height)
        {
            return Err(Error::SurfaceOutdated);
        }
        let image_count = caps.min_image_count.max(2);
        let image_count = if caps.max_image_count == 0 {
            image_count
        } else {
            image_count.min(caps.max_image_count)
        };
        let alpha = [
            vk::CompositeAlphaFlagsKHR::OPAQUE,
            vk::CompositeAlphaFlagsKHR::INHERIT,
            vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED,
            vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED,
        ]
        .into_iter()
        .find(|mode| caps.supported_composite_alpha.contains(*mode))
        .ok_or(Error::Invalid(
            "Vulkan surface has no composite alpha format",
        ))?;
        let info = vk::SwapchainCreateInfoKHR::default()
            .surface(surface.raw)
            .min_image_count(image_count)
            .image_format(format.format)
            .image_color_space(format.color_space)
            .image_extent(extent)
            .image_array_layers(1)
            .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
            .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
            .pre_transform(caps.current_transform)
            .composite_alpha(alpha)
            .present_mode(vk::PresentModeKHR::FIFO)
            .clipped(true);
        let raw = unsafe { api.create_swapchain(&info, None) }.map_err(vk_error)?;
        let mut chain = Self {
            api,
            raw,
            gpu: Rc::clone(gpu),
            images: Vec::new(),
            views: Vec::new(),
            rendered: Vec::new(),
        };
        chain.images = unsafe { chain.api.get_swapchain_images(raw) }.map_err(vk_error)?;
        for image in &chain.images {
            chain.views.push(image_view(
                &gpu.device,
                *image,
                format.format,
                vk::ImageAspectFlags::COLOR,
                1,
            )?);
            chain.rendered.push(
                unsafe {
                    gpu.device
                        .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
                }
                .map_err(vk_error)?,
            );
        }
        Ok(chain)
    }
}

impl Drop for Swapchain {
    fn drop(&mut self) {
        unsafe {
            for view in self.views.drain(..) {
                self.gpu.device.destroy_image_view(view, None);
            }
            for semaphore in self.rendered.drain(..) {
                self.gpu.device.destroy_semaphore(semaphore, None);
            }
            self.api.destroy_swapchain(self.raw, None);
        }
    }
}
