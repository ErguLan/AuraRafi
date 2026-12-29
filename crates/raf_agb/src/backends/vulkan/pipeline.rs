use std::rc::Rc;

use ash::vk;

use crate::device::ViewportRect;
use crate::product::Layer;
use crate::{DrawMode, Error, Frame, Instance, Result, Vertex};

use super::{
    context::Gpu,
    memory::{Buffer, Image},
    vk_error, Resident,
};

pub(super) const DEPTH_FORMAT: vk::Format = vk::Format::D32_SFLOAT;

pub(super) struct Bindings {
    gpu: Rc<Gpu>,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    sampler: vk::Sampler,
}

impl Bindings {
    fn new(gpu: &Rc<Gpu>) -> Result<Rc<Self>> {
        let mut objects = Self {
            gpu: Rc::clone(gpu),
            set_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            sampler: vk::Sampler::null(),
        };
        let device = &gpu.device;
        let mut entries = vec![
            binding(
                0,
                vk::DescriptorType::UNIFORM_BUFFER,
                vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
            ),
            binding(
                1,
                vk::DescriptorType::SAMPLED_IMAGE,
                vk::ShaderStageFlags::FRAGMENT,
            ),
            binding(
                2,
                vk::DescriptorType::SAMPLER,
                vk::ShaderStageFlags::FRAGMENT,
            ),
            binding(
                3,
                vk::DescriptorType::SAMPLED_IMAGE,
                vk::ShaderStageFlags::FRAGMENT,
            ),
            binding(
                4,
                vk::DescriptorType::SAMPLED_IMAGE,
                vk::ShaderStageFlags::FRAGMENT,
            ),
            binding(
                5,
                vk::DescriptorType::SAMPLED_IMAGE,
                vk::ShaderStageFlags::FRAGMENT,
            ),
            binding(
                6,
                vk::DescriptorType::SAMPLED_IMAGE,
                vk::ShaderStageFlags::FRAGMENT,
            ),
            binding(
                7,
                vk::DescriptorType::UNIFORM_BUFFER,
                vk::ShaderStageFlags::FRAGMENT,
            ),
            // Clustered light tables. The scene vertex and pixel stages both
            // evaluate them, so the shadow receiver layout stays the same.
            binding(
                8,
                vk::DescriptorType::STORAGE_BUFFER,
                vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
            ),
            binding(
                9,
                vk::DescriptorType::STORAGE_BUFFER,
                vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
            ),
            binding(
                10,
                vk::DescriptorType::STORAGE_BUFFER,
                vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
            ),
        ];
        // Fixed baked-lightmap page slots (radiance/visibility alternating),
        // the slot table and the probe record table. Every executor binds
        // dummies for unused slots, so the layout never changes with a bake.
        for index in 11..=18 {
            entries.push(binding(
                index,
                vk::DescriptorType::SAMPLED_IMAGE,
                vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
            ));
        }
        for index in 19..=20 {
            entries.push(binding(
                index,
                vk::DescriptorType::STORAGE_BUFFER,
                vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
            ));
        }
        // Bounded terrain layer albedo set. Bindings 21..=24 are fresh; the
        // four textures share the scene sampler and every packet binds them
        // (unused channels resolve to the implicit white image).
        for index in 21..=24 {
            entries.push(binding(
                index,
                vk::DescriptorType::SAMPLED_IMAGE,
                vk::ShaderStageFlags::FRAGMENT,
            ));
        }
        // Bounded local spot-shadow atlas (t25) and its fixed record table
        // (t26). The caster vertex stage reads the records, so both stages are
        // visible. A frame without local shadows binds the one-texel dummy and
        // a zeroed table.
        entries.push(binding(
            25,
            vk::DescriptorType::SAMPLED_IMAGE,
            vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
        ));
        entries.push(binding(
            26,
            vk::DescriptorType::STORAGE_BUFFER,
            vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
        ));
        unsafe {
            objects.set_layout = device
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&entries),
                    None,
                )
                .map_err(vk_error)?;
            objects.layout = device
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default().set_layouts(&[objects.set_layout]),
                    None,
                )
                .map_err(vk_error)?;
            objects.sampler = device
                .create_sampler(
                    &vk::SamplerCreateInfo::default()
                        .min_filter(vk::Filter::LINEAR)
                        .mag_filter(vk::Filter::LINEAR)
                        .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
                        .anisotropy_enable(gpu.anisotropy)
                        .max_anisotropy(if gpu.anisotropy { 8.0 } else { 1.0 })
                        .max_lod(16.0)
                        .address_mode_u(vk::SamplerAddressMode::REPEAT)
                        .address_mode_v(vk::SamplerAddressMode::REPEAT),
                    None,
                )
                .map_err(vk_error)?;
        }
        Ok(Rc::new(objects))
    }
}

fn binding(
    index: u32,
    ty: vk::DescriptorType,
    visibility: vk::ShaderStageFlags,
) -> vk::DescriptorSetLayoutBinding<'static> {
    vk::DescriptorSetLayoutBinding::default()
        .binding(index)
        .descriptor_type(ty)
        .descriptor_count(1)
        .stage_flags(visibility)
}

impl Drop for Bindings {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        unsafe {
            if self.sampler != vk::Sampler::null() {
                device.destroy_sampler(self.sampler, None);
            }
            if self.layout != vk::PipelineLayout::null() {
                device.destroy_pipeline_layout(self.layout, None);
            }
            if self.set_layout != vk::DescriptorSetLayout::null() {
                device.destroy_descriptor_set_layout(self.set_layout, None);
            }
        }
    }
}

pub(super) struct Descriptors {
    gpu: Rc<Gpu>,
    _bindings: Rc<Bindings>,
    pool: vk::DescriptorPool,
    pub(super) sets: Vec<vk::DescriptorSet>,
}

impl Descriptors {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        gpu: &Rc<Gpu>,
        bindings: Rc<Bindings>,
        camera: &Buffer,
        materials: &Buffer,
        clusters: &super::ClusterBuffers,
        baked: &super::baked::BakedPass,
        local_shadow: &super::local_shadow::Atlas,
        textures: &[Rc<Image>],
        groups: &[[u32; 5]],
        terrain_layers: &[u32; 4],
    ) -> Result<Self> {
        let device = &gpu.device;
        let count = groups.len().max(1) as u32;
        let sizes = [
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::UNIFORM_BUFFER,
                descriptor_count: count * 2,
            },
            vk::DescriptorPoolSize {
                // Five material slots, eight fixed baked page slots, four
                // terrain layer textures and one local-shadow atlas.
                ty: vk::DescriptorType::SAMPLED_IMAGE,
                descriptor_count: count * 18,
            },
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::SAMPLER,
                descriptor_count: count,
            },
            vk::DescriptorPoolSize {
                // Three cluster tables, slot/probe tables and the local
                // shadow record table.
                ty: vk::DescriptorType::STORAGE_BUFFER,
                descriptor_count: count * 6,
            },
        ];
        let pool = unsafe {
            device.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .max_sets(count)
                    .pool_sizes(&sizes),
                None,
            )
        }
        .map_err(vk_error)?;
        let mut descriptors = Self {
            gpu: Rc::clone(gpu),
            pool,
            _bindings: bindings,
            sets: Vec::new(),
        };
        let layouts = vec![descriptors._bindings.set_layout; count as usize];
        descriptors.sets = unsafe {
            device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(pool)
                    .set_layouts(&layouts),
            )
        }
        .map_err(vk_error)?;
        let camera_info = [vk::DescriptorBufferInfo::default()
            .buffer(camera.raw)
            .range(super::CAMERA_BYTES as u64)];
        let material_info = [vk::DescriptorBufferInfo::default()
            .buffer(materials.raw)
            .range(materials.size)];
        let cluster_info = [
            vk::DescriptorBufferInfo::default()
                .buffer(clusters.lights.raw)
                .range(clusters.lights.size),
            vk::DescriptorBufferInfo::default()
                .buffer(clusters.counts.raw)
                .range(clusters.counts.size),
            vk::DescriptorBufferInfo::default()
                .buffer(clusters.indices.raw)
                .range(clusters.indices.size),
        ];
        let sampler_info =
            [vk::DescriptorImageInfo::default().sampler(descriptors._bindings.sampler)];
        let fallback = [0u32; 5];
        for (index, &set) in descriptors.sets.iter().enumerate() {
            let group = groups.get(index).unwrap_or(&fallback);
            let image = |slot: usize| {
                let texture = group[slot] as usize;
                let image = textures
                    .get(texture)
                    .or_else(|| textures.first())
                    .expect("workloads always upload at least one texture");
                [vk::DescriptorImageInfo::default()
                    .image_view(image.view)
                    .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)]
            };
            let base = image(0);
            let normal = image(1);
            let metallic_roughness = image(2);
            let emissive = image(3);
            let occlusion = image(4);
            let layer = |slot: usize| {
                let texture = terrain_layers[slot] as usize;
                let image = textures
                    .get(texture)
                    .or_else(|| textures.first())
                    .expect("workloads always upload at least one texture");
                [vk::DescriptorImageInfo::default()
                    .image_view(image.view)
                    .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)]
            };
            let layer_0 = layer(0);
            let layer_1 = layer(1);
            let layer_2 = layer(2);
            let layer_3 = layer(3);
            let atlas = [vk::DescriptorImageInfo::default()
                .image_view(local_shadow.image.view)
                .image_layout(vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL)];
            let shadow_records = [vk::DescriptorBufferInfo::default()
                .buffer(local_shadow.records.raw)
                .range(super::local_shadow::records_bytes())];
            let writes = [
                write(set, 0, vk::DescriptorType::UNIFORM_BUFFER).buffer_info(&camera_info),
                write(set, 1, vk::DescriptorType::SAMPLED_IMAGE).image_info(&base),
                write(set, 2, vk::DescriptorType::SAMPLER).image_info(&sampler_info),
                write(set, 3, vk::DescriptorType::SAMPLED_IMAGE).image_info(&normal),
                write(set, 4, vk::DescriptorType::SAMPLED_IMAGE).image_info(&metallic_roughness),
                write(set, 5, vk::DescriptorType::SAMPLED_IMAGE).image_info(&emissive),
                write(set, 6, vk::DescriptorType::SAMPLED_IMAGE).image_info(&occlusion),
                write(set, 7, vk::DescriptorType::UNIFORM_BUFFER).buffer_info(&material_info),
                write(set, 8, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&cluster_info[..1]),
                write(set, 9, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&cluster_info[1..2]),
                write(set, 10, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&cluster_info[2..3]),
                write(set, 21, vk::DescriptorType::SAMPLED_IMAGE).image_info(&layer_0),
                write(set, 22, vk::DescriptorType::SAMPLED_IMAGE).image_info(&layer_1),
                write(set, 23, vk::DescriptorType::SAMPLED_IMAGE).image_info(&layer_2),
                write(set, 24, vk::DescriptorType::SAMPLED_IMAGE).image_info(&layer_3),
                write(set, 25, vk::DescriptorType::SAMPLED_IMAGE).image_info(&atlas),
                write(set, 26, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&shadow_records),
            ];
            unsafe { device.update_descriptor_sets(&writes, &[]) };
            baked.write(set)?;
        }
        Ok(descriptors)
    }
}

fn write(
    set: vk::DescriptorSet,
    binding: u32,
    ty: vk::DescriptorType,
) -> vk::WriteDescriptorSet<'static> {
    vk::WriteDescriptorSet::default()
        .dst_set(set)
        .dst_binding(binding)
        .descriptor_type(ty)
}

impl Drop for Descriptors {
    fn drop(&mut self) {
        unsafe { self.gpu.device.destroy_descriptor_pool(self.pool, None) };
    }
}

pub(super) struct Pipelines {
    gpu: Rc<Gpu>,
    /// Presentation/capture format. Tonemap and overlays write this format.
    pub format: vk::Format,
    /// Scene attachment format. `Rgba16Float` in the HDR path.
    pub scene_format: vk::Format,
    pub render_pass: vk::RenderPass,
    pub samples: vk::SampleCountFlags,
    /// Color-only load pass used for overlays after the tonemap.
    pub color_pass: vk::RenderPass,
    pub bindings: Rc<Bindings>,
    scene: vk::Pipeline,
    scene_two_sided: vk::Pipeline,
    scene_transparent: vk::Pipeline,
    scene_transparent_two_sided: vk::Pipeline,
    read_depth: vk::Pipeline,
    scene_overlay: vk::Pipeline,
    overlay: vk::Pipeline,
    cache: vk::PipelineCache,
}

impl Pipelines {
    pub fn new(gpu: &Rc<Gpu>, format: vk::Format, hdr: bool, scene_samples: u32) -> Result<Self> {
        let bindings = Bindings::new(gpu)?;
        let scene_format = if hdr {
            vk::Format::R16G16B16A16_SFLOAT
        } else {
            format
        };
        let samples = vk::SampleCountFlags::from_raw(scene_samples);
        let render_pass = if scene_samples > 1 {
            super::msaa::render_pass(&gpu.device, scene_format, samples)?
        } else {
            create_render_pass(&gpu.device, scene_format, false)?
        };
        let color_pass = create_color_pass(&gpu.device, format)?;
        let mut pipelines = Self {
            gpu: Rc::clone(gpu),
            render_pass,
            samples,
            color_pass,
            bindings,
            format,
            scene_format,
            scene: vk::Pipeline::null(),
            scene_two_sided: vk::Pipeline::null(),
            scene_transparent: vk::Pipeline::null(),
            scene_transparent_two_sided: vk::Pipeline::null(),
            read_depth: vk::Pipeline::null(),
            scene_overlay: vk::Pipeline::null(),
            overlay: vk::Pipeline::null(),
            cache: vk::PipelineCache::null(),
        };
        pipelines.cache = unsafe {
            gpu.device
                .create_pipeline_cache(&vk::PipelineCacheCreateInfo::default(), None)
        }
        .map_err(vk_error)?;
        let (module, info) = super::super::shaders::source()?;
        let pixel = Shader::new(gpu, &module, &info, "paint", naga::ShaderStage::Fragment)?;
        let pixel_linear = if hdr {
            Some(Shader::new(
                gpu,
                &module,
                &info,
                "paint_linear",
                naga::ShaderStage::Fragment,
            )?)
        } else {
            None
        };
        let scene_entry_name = if hdr { "scene_linear" } else { "scene" };
        let scene_entry = if hdr { c"scene_linear" } else { c"scene" };
        let scene = Shader::new(
            gpu,
            &module,
            &info,
            scene_entry_name,
            naga::ShaderStage::Vertex,
        )?;
        let overlay = Shader::new(gpu, &module, &info, "overlay", naga::ShaderStage::Vertex)?;
        let scene_pixel = pixel_linear.as_ref().unwrap_or(&pixel);
        let scene_pixel_entry = if hdr { c"paint_linear" } else { c"paint" };
        pipelines.scene = pipelines.create(
            &scene,
            scene_entry,
            scene_pixel,
            scene_pixel_entry,
            true,
            true,
            vk::CullModeFlags::BACK,
        )?;
        pipelines.scene_two_sided = pipelines.create(
            &scene,
            scene_entry,
            scene_pixel,
            scene_pixel_entry,
            true,
            true,
            vk::CullModeFlags::NONE,
        )?;
        pipelines.scene_transparent = pipelines.create(
            &scene,
            scene_entry,
            scene_pixel,
            scene_pixel_entry,
            true,
            false,
            vk::CullModeFlags::BACK,
        )?;
        pipelines.scene_transparent_two_sided = pipelines.create(
            &scene,
            scene_entry,
            scene_pixel,
            scene_pixel_entry,
            true,
            false,
            vk::CullModeFlags::NONE,
        )?;
        pipelines.read_depth = pipelines.create(
            &scene,
            scene_entry,
            scene_pixel,
            scene_pixel_entry,
            true,
            false,
            vk::CullModeFlags::NONE,
        )?;
        pipelines.scene_overlay = pipelines.create_for(
            &overlay,
            c"overlay",
            Some((scene_pixel, scene_pixel_entry)),
            RasterTarget {
                pass: pipelines.render_pass,
                layout: pipelines.bindings.layout,
                color: true,
                depth_test: false,
                depth_write: false,
                vertex_stream: true,
                blend: true,
                cull: vk::CullModeFlags::NONE,
            },
        )?;
        pipelines.overlay = pipelines.create_for(
            &overlay,
            c"overlay",
            Some((&pixel, c"paint")),
            RasterTarget {
                pass: pipelines.color_pass,
                layout: pipelines.bindings.layout,
                color: true,
                depth_test: false,
                depth_write: false,
                vertex_stream: true,
                blend: true,
                cull: vk::CullModeFlags::NONE,
            },
        )?;
        Ok(pipelines)
    }

    fn create(
        &self,
        vertex: &Shader,
        entry: &std::ffi::CStr,
        fragment: &Shader,
        fragment_entry: &std::ffi::CStr,
        depth: bool,
        depth_write: bool,
        cull: vk::CullModeFlags,
    ) -> Result<vk::Pipeline> {
        self.create_for(
            vertex,
            entry,
            Some((fragment, fragment_entry)),
            RasterTarget {
                pass: self.render_pass,
                layout: self.bindings.layout,
                color: true,
                depth_test: depth,
                depth_write,
                vertex_stream: true,
                blend: true,
                cull,
            },
        )
    }

    pub(super) fn material_layout(&self) -> vk::DescriptorSetLayout {
        self.bindings.set_layout
    }

    /// Pipeline layout for passes that only need the material/local-shadow
    /// set, such as the atlas caster pipelines.
    pub(super) fn material_pipeline_layout(&self) -> vk::PipelineLayout {
        self.bindings.layout
    }

    /// Records only the post-tonemap overlay batches into the presentation or
    /// capture color pass. The pass loads the tonemapped scene instead of
    /// clearing it.
    pub(super) fn draw_overlays(
        &self,
        device: &ash::Device,
        cmd: vk::CommandBuffer,
        framebuffer: vk::Framebuffer,
        extent: vk::Extent2D,
        scene: ViewportRect,
        layers: &[Layer<'_, Resident>],
    ) {
        let rect = vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent,
        };
        let full = ViewportRect::full([extent.width, extent.height]);
        unsafe {
            device.cmd_begin_render_pass(
                cmd,
                &vk::RenderPassBeginInfo::default()
                    .render_pass(self.color_pass)
                    .framebuffer(framebuffer)
                    .render_area(rect),
                vk::SubpassContents::INLINE,
            );
            device.cmd_set_viewport(cmd, 0, &[viewport(full)]);
            device.cmd_set_scissor(cmd, 0, &[scissor(full)]);
            let mut in_canvas = false;
            for layer in layers {
                let resident = layer.resident;
                let scene_end = resident
                    .batches
                    .partition_point(|batch| batch.mode.before_resolve());
                let batches = &resident.batches[scene_end..];
                if batches.is_empty() {
                    continue;
                }
                bind_geometry(device, cmd, resident);
                device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, self.overlay);
                let mut texture = u32::MAX;
                for batch in batches {
                    if in_canvas != batch.mode.is_scene() {
                        in_canvas = batch.mode.is_scene();
                        let region = if in_canvas { scene } else { full };
                        device.cmd_set_viewport(cmd, 0, &[viewport(region)]);
                        device.cmd_set_scissor(cmd, 0, &[scissor(region)]);
                    }
                    if batch.texture_group != texture {
                        texture = batch.texture_group;
                        let set = (texture as usize)
                            .min(resident.descriptors.sets.len().saturating_sub(1));
                        device.cmd_bind_descriptor_sets(
                            cmd,
                            vk::PipelineBindPoint::GRAPHICS,
                            self.bindings.layout,
                            0,
                            &[resident.descriptors.sets[set]],
                            &[],
                        );
                    }
                    draw_batch(device, cmd, batch);
                }
            }
            device.cmd_end_render_pass(cmd);
        }
    }

    pub(super) fn create_for(
        &self,
        vertex: &Shader,
        entry: &std::ffi::CStr,
        fragment: Option<(&Shader, &std::ffi::CStr)>,
        target: RasterTarget,
    ) -> Result<vk::Pipeline> {
        let mut stages = Vec::with_capacity(2);
        stages.push(
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::VERTEX)
                .module(vertex.raw)
                .name(entry),
        );
        if let Some((fragment, name)) = fragment {
            stages.push(
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(vk::ShaderStageFlags::FRAGMENT)
                    .module(fragment.raw)
                    .name(name),
            );
        }
        let bindings = [
            vk::VertexInputBindingDescription {
                binding: 0,
                stride: size_of::<Vertex>() as u32,
                input_rate: vk::VertexInputRate::VERTEX,
            },
            vk::VertexInputBindingDescription {
                binding: 1,
                stride: size_of::<Instance>() as u32,
                input_rate: vk::VertexInputRate::INSTANCE,
            },
        ];
        let formats = [
            vk::Format::R32G32B32_SFLOAT,
            vk::Format::R32G32_SFLOAT,
            vk::Format::R32G32B32A32_SFLOAT,
        ];
        let mut attributes = [vk::VertexInputAttributeDescription::default(); 12];
        for (index, (&format, offset)) in formats.iter().zip([0, 12, 20]).enumerate() {
            attributes[index] = vk::VertexInputAttributeDescription {
                location: index as u32,
                binding: 0,
                format,
                offset,
            };
        }
        for (index, attribute) in attributes[3..8].iter_mut().enumerate() {
            *attribute = vk::VertexInputAttributeDescription {
                location: index as u32 + 3,
                binding: 1,
                format: vk::Format::R32G32B32A32_SFLOAT,
                offset: index as u32 * 16,
            };
        }
        attributes[8] = vk::VertexInputAttributeDescription {
            location: 8,
            binding: 0,
            format: vk::Format::R32G32B32_SFLOAT,
            offset: std::mem::offset_of!(Vertex, normal) as u32,
        };
        attributes[9] = vk::VertexInputAttributeDescription {
            location: 9,
            binding: 1,
            format: vk::Format::R32_UINT,
            offset: std::mem::offset_of!(Instance, raster_kind) as u32,
        };
        attributes[10] = vk::VertexInputAttributeDescription {
            location: 10,
            binding: 0,
            format: vk::Format::R32G32_SFLOAT,
            offset: std::mem::offset_of!(Vertex, uv1) as u32,
        };
        // Terrain layer weights. Non-terrain vertices carry a zero vector.
        attributes[11] = vk::VertexInputAttributeDescription {
            location: 11,
            binding: 0,
            format: vk::Format::R32G32B32A32_SFLOAT,
            offset: std::mem::offset_of!(Vertex, layer_weights) as u32,
        };
        let mut vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
        if target.vertex_stream {
            vertex_input = vertex_input
                .vertex_binding_descriptions(&bindings)
                .vertex_attribute_descriptions(&attributes);
        }
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
            .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let viewport = vk::PipelineViewportStateCreateInfo::default()
            .viewport_count(1)
            .scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default()
            .polygon_mode(vk::PolygonMode::FILL)
            .cull_mode(target.cull)
            .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
            .line_width(1.);
        let samples = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(
            if target.pass == self.render_pass {
                self.samples
            } else {
                vk::SampleCountFlags::TYPE_1
            },
        );
        let depth_state = vk::PipelineDepthStencilStateCreateInfo::default()
            .depth_test_enable(target.depth_test)
            .depth_write_enable(target.depth_write)
            .depth_compare_op(vk::CompareOp::LESS_OR_EQUAL);
        let attachment = [vk::PipelineColorBlendAttachmentState::default()
            .blend_enable(target.blend)
            .color_write_mask(vk::ColorComponentFlags::RGBA)
            .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
            .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
            .src_alpha_blend_factor(vk::BlendFactor::ONE)
            .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)];
        let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(if target.color {
            &attachment
        } else {
            &[]
        });
        let dynamic = vk::PipelineDynamicStateCreateInfo::default()
            .dynamic_states(&[vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR]);
        let info = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vertex_input)
            .input_assembly_state(&assembly)
            .viewport_state(&viewport)
            .rasterization_state(&raster)
            .multisample_state(&samples)
            .depth_stencil_state(&depth_state)
            .color_blend_state(&blend)
            .dynamic_state(&dynamic)
            .layout(target.layout)
            .render_pass(target.pass);
        let device = &self.gpu.device;
        match unsafe { device.create_graphics_pipelines(self.cache, &[info], None) } {
            Ok(objects) => Ok(objects[0]),
            Err((objects, code)) => {
                for pipeline in objects.into_iter().filter(|p| *p != vk::Pipeline::null()) {
                    unsafe { device.destroy_pipeline(pipeline, None) };
                }
                Err(vk_error(code))
            }
        }
    }

    /// Records ordered residents in one render pass.
    ///
    /// One clear is taken from the frame before the first layer. Scene layers
    /// contribute their scene group on pass 0 and overlays on pass 1; overlay
    /// layers only contribute their overlay group. Each resident binds its own
    /// geometry and descriptors before its batches.
    pub unsafe fn draw_layers(
        &self,
        device: &ash::Device,
        cmd: vk::CommandBuffer,
        framebuffer: vk::Framebuffer,
        extent: vk::Extent2D,
        frame: &Frame,
        layers: &[Layer<'_, Resident>],
        passes: &[u32],
        shadow: Option<&super::shadow::ShadowPass>,
        filter: Option<&super::filter::FilterPass>,
        temporal_pass: Option<vk::RenderPass>,
    ) {
        let clear = [
            vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: frame.clear,
                },
            },
            vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: 1.,
                    stencil: 0,
                },
            },
        ];
        let rect = vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent,
        };
        let size = [extent.width, extent.height];
        let full = ViewportRect::full(size);
        let scene = frame.viewport_rect(size);
        unsafe {
            device.cmd_begin_render_pass(
                cmd,
                &vk::RenderPassBeginInfo::default()
                    .render_pass(temporal_pass.unwrap_or(self.render_pass))
                    .framebuffer(framebuffer)
                    .render_area(rect)
                    .clear_values(&clear),
                vk::SubpassContents::INLINE,
            );
            device.cmd_set_viewport(cmd, 0, &[viewport(full)]);
            device.cmd_set_scissor(cmd, 0, &[scissor(full)]);
            if let Some(filter) = filter {
                // The filtered scene resolves only inside the canvas rectangle
                // so it cannot cover editor chrome outside it.
                device.cmd_set_scissor(cmd, 0, &[scissor(scene)]);
                filter.draw(cmd);
            }
            if let Some(shadow) = shadow {
                device.cmd_bind_descriptor_sets(
                    cmd,
                    vk::PipelineBindPoint::GRAPHICS,
                    shadow.layout,
                    1,
                    &[shadow.set],
                    &[],
                );
            }
            for pass in passes {
                if *pass > 1 {
                    break;
                }
                let mut bound = None;
                for layer in layers {
                    if *pass == 0 && !layer.scene {
                        continue;
                    }
                    let resident = layer.resident;
                    let scene_end = resident
                        .batches
                        .partition_point(|batch| batch.mode.before_resolve());
                    let batches = match pass {
                        0 => &resident.batches[..scene_end],
                        _ => &resident.batches[scene_end..],
                    };
                    if batches.is_empty() {
                        continue;
                    }
                    bind_geometry(device, cmd, resident);
                    let mut texture = u32::MAX;
                    for (index, batch) in batches.iter().enumerate() {
                        if *pass == 0 && resident.visibility.hidden(index) {
                            continue;
                        }
                        if bound != Some(batch.mode) {
                            bound = Some(batch.mode);
                            let pipeline = shadow
                                .and_then(|shadow| shadow.scene_for(batch.mode))
                                .unwrap_or(match batch.mode {
                                    DrawMode::Scene => self.scene,
                                    DrawMode::SceneTwoSided => self.scene_two_sided,
                                    DrawMode::SceneTransparent => self.scene_transparent,
                                    DrawMode::SceneTransparentTwoSided => {
                                        self.scene_transparent_two_sided
                                    }
                                    DrawMode::DepthReadOnly => self.read_depth,
                                    DrawMode::Overlay
                                    | DrawMode::ViewportOverlay
                                    | DrawMode::SceneNoDepth => self.scene_overlay,
                                });
                            device.cmd_bind_pipeline(
                                cmd,
                                vk::PipelineBindPoint::GRAPHICS,
                                pipeline,
                            );
                            let target = ViewportRect::for_mode(scene, batch.mode, size);
                            device.cmd_set_viewport(cmd, 0, &[viewport(target)]);
                            device.cmd_set_scissor(cmd, 0, &[scissor(target)]);
                        }
                        if batch.texture_group != texture {
                            texture = batch.texture_group;
                            let set = (texture as usize)
                                .min(resident.descriptors.sets.len().saturating_sub(1));
                            device.cmd_bind_descriptor_sets(
                                cmd,
                                vk::PipelineBindPoint::GRAPHICS,
                                shadow.map_or(self.bindings.layout, |shadow| shadow.layout),
                                0,
                                &[resident.descriptors.sets[set]],
                                &[],
                            );
                        }
                        draw_batch(device, cmd, batch);
                    }
                }
            }
            device.cmd_end_render_pass(cmd);
        }
    }
}

impl Drop for Pipelines {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        unsafe {
            if self.scene != vk::Pipeline::null() {
                device.destroy_pipeline(self.scene, None);
            }
            if self.scene_two_sided != vk::Pipeline::null() {
                device.destroy_pipeline(self.scene_two_sided, None);
            }
            if self.scene_transparent != vk::Pipeline::null() {
                device.destroy_pipeline(self.scene_transparent, None);
            }
            if self.scene_transparent_two_sided != vk::Pipeline::null() {
                device.destroy_pipeline(self.scene_transparent_two_sided, None);
            }
            if self.read_depth != vk::Pipeline::null() {
                device.destroy_pipeline(self.read_depth, None);
            }
            if self.scene_overlay != vk::Pipeline::null() {
                device.destroy_pipeline(self.scene_overlay, None);
            }
            if self.overlay != vk::Pipeline::null() {
                device.destroy_pipeline(self.overlay, None);
            }
            if self.cache != vk::PipelineCache::null() {
                device.destroy_pipeline_cache(self.cache, None);
            }
            device.destroy_render_pass(self.render_pass, None);
            device.destroy_render_pass(self.color_pass, None);
        }
    }
}

pub(super) fn create_render_pass(device: &ash::Device, format: vk::Format, keep_depth: bool) -> Result<vk::RenderPass> {
    let attachments = [
        vk::AttachmentDescription::default()
            .format(format)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::STORE)
            .final_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL),
        vk::AttachmentDescription::default()
            .format(DEPTH_FORMAT)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(if keep_depth { vk::AttachmentStoreOp::STORE } else { vk::AttachmentStoreOp::DONT_CARE })
            .final_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL),
    ];
    let color = [vk::AttachmentReference {
        attachment: 0,
        layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    }];
    let depth = vk::AttachmentReference {
        attachment: 1,
        layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
    };
    let passes = [vk::SubpassDescription::default()
        .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
        .color_attachments(&color)
        .depth_stencil_attachment(&depth)];
    let stages = vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT
        | vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS
        | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS;
    let dependencies = [vk::SubpassDependency::default()
        .src_subpass(vk::SUBPASS_EXTERNAL)
        .dst_subpass(0)
        .src_stage_mask(stages)
        .dst_stage_mask(stages)
        .dst_access_mask(
            vk::AccessFlags::COLOR_ATTACHMENT_WRITE
                | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
        )];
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

fn create_color_pass(device: &ash::Device, format: vk::Format) -> Result<vk::RenderPass> {
    let attachments = [vk::AttachmentDescription::default()
        .format(format)
        .samples(vk::SampleCountFlags::TYPE_1)
        .load_op(vk::AttachmentLoadOp::LOAD)
        .store_op(vk::AttachmentStoreOp::STORE)
        .final_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)];
    let color = [vk::AttachmentReference {
        attachment: 0,
        layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    }];
    let passes = [vk::SubpassDescription::default()
        .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
        .color_attachments(&color)];
    let stages = vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT;
    let dependencies = [
        vk::SubpassDependency::default()
            .src_subpass(vk::SUBPASS_EXTERNAL)
            .dst_subpass(0)
            .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
            .dst_stage_mask(stages)
            .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE),
        vk::SubpassDependency::default()
            .src_subpass(0)
            .dst_subpass(vk::SUBPASS_EXTERNAL)
            .src_stage_mask(stages)
            .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags::BOTTOM_OF_PIPE),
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

pub(super) struct RasterTarget {
    pub pass: vk::RenderPass,
    pub layout: vk::PipelineLayout,
    pub color: bool,
    pub depth_test: bool,
    pub depth_write: bool,
    pub vertex_stream: bool,
    pub blend: bool,
    pub cull: vk::CullModeFlags,
}

pub(super) unsafe fn bind_geometry(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    resident: &Resident,
) {
    unsafe {
        device.cmd_bind_vertex_buffers(
            cmd,
            0,
            &[resident.geometry.raw; 2],
            &[0, resident.instance_offset],
        );
        if let Some(offset) = resident.index_offset {
            device.cmd_bind_index_buffer(cmd, resident.geometry.raw, offset, vk::IndexType::UINT32);
        }
    }
}

pub(super) unsafe fn draw_batch(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    batch: &crate::Batch,
) {
    unsafe {
        if let Some(indices) = &batch.indices {
            device.cmd_draw_indexed(
                cmd,
                indices.len() as u32,
                batch.instances.len() as u32,
                indices.start,
                0,
                batch.instances.start,
            );
        } else {
            device.cmd_draw(
                cmd,
                batch.vertices.len() as u32,
                batch.instances.len() as u32,
                batch.vertices.start,
                batch.instances.start,
            );
        }
    }
}

/// Framebuffer-space transform for a resolved viewport. Vulkan keeps its
/// existing top-left origin convention, so no Y flip is applied.
fn viewport(rect: ViewportRect) -> vk::Viewport {
    vk::Viewport {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
        min_depth: 0.,
        max_depth: 1.,
    }
}

fn scissor(rect: ViewportRect) -> vk::Rect2D {
    let [x, y, width, height] = rect.pixels;
    vk::Rect2D {
        offset: vk::Offset2D {
            x: x as i32,
            y: y as i32,
        },
        extent: vk::Extent2D { width, height },
    }
}

pub(super) struct Shader {
    gpu: Rc<Gpu>,
    raw: vk::ShaderModule,
}

impl Shader {
    pub(super) fn new(
        gpu: &Rc<Gpu>,
        module: &naga::Module,
        info: &naga::valid::ModuleInfo,
        entry: &str,
        stage: naga::ShaderStage,
    ) -> Result<Self> {
        let options = naga::back::spv::Options::default();
        let select = naga::back::spv::PipelineOptions {
            shader_stage: stage,
            entry_point: entry.to_owned(),
        };
        let code = naga::back::spv::write_vec(module, info, &options, Some(&select))
            .map_err(|error| Error::Backend(error.to_string()))?;
        let raw = unsafe {
            gpu.device
                .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&code), None)
        }
        .map_err(vk_error)?;
        Ok(Self {
            gpu: Rc::clone(gpu),
            raw,
        })
    }
}

impl Drop for Shader {
    fn drop(&mut self) {
        unsafe { self.gpu.device.destroy_shader_module(self.raw, None) };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn baked_scene_shader_lowers_to_spirv() {
        let (module, info) = crate::backends::shaders::source().expect("scene WGSL must parse");
        for (entry, stage) in [
            ("overlay", naga::ShaderStage::Vertex),
            ("scene_linear", naga::ShaderStage::Vertex),
            ("paint_linear", naga::ShaderStage::Fragment),
            ("scene", naga::ShaderStage::Vertex),
            ("paint", naga::ShaderStage::Fragment),
        ] {
            let options = naga::back::spv::Options::default();
            let select = naga::back::spv::PipelineOptions {
                shader_stage: stage,
                entry_point: entry.to_owned(),
            };
            let code = naga::back::spv::write_vec(&module, &info, &options, Some(&select))
                .expect("SPIR-V lowering must succeed");
            assert!(!code.is_empty(), "{entry} produced no SPIR-V");
        }
    }

    #[test]
    fn local_shadow_entries_lower_to_spirv() {
        let source = concat!(
            include_str!("../../shaders/draw.wgsl"),
            include_str!("../../shaders/shadow.wgsl"),
        );
        let (module, info) =
            crate::backends::shaders::parse(source).expect("local shadow WGSL must parse");
        for (entry, stage) in [
            ("local_shadow_depth_0", naga::ShaderStage::Vertex),
            ("local_shadow_depth_1", naga::ShaderStage::Vertex),
            ("local_shadow_depth_2", naga::ShaderStage::Vertex),
            ("local_shadow_depth_3", naga::ShaderStage::Vertex),
            ("shadow_caster", naga::ShaderStage::Fragment),
            ("shadow_paint_linear", naga::ShaderStage::Fragment),
        ] {
            let options = naga::back::spv::Options::default();
            let select = naga::back::spv::PipelineOptions {
                shader_stage: stage,
                entry_point: entry.to_owned(),
            };
            let code = naga::back::spv::write_vec(&module, &info, &options, Some(&select))
                .expect("SPIR-V lowering must succeed");
            assert!(!code.is_empty(), "{entry} produced no SPIR-V");
        }
    }
}
