use metal::*;
use naga::back::msl;

use super::{CAMERA_SLOT, CLUSTER_SLOT, DEPTH};
use crate::{Error, Instance, Result, Vertex};

pub(super) struct Pipelines {
    pub scene: RenderPipelineState,
    pub overlay: RenderPipelineState,
    pub scene_hdr: RenderPipelineState,
    pub scene_overlay_hdr: RenderPipelineState,
    pub tonemap: RenderPipelineState,
    pub scene_depth: DepthStencilState,
    pub read_depth: DepthStencilState,
    pub overlay_depth: DepthStencilState,
}

impl Pipelines {
    pub fn new(device: &DeviceRef, format: MTLPixelFormat) -> Result<Self> {
        let (module, info) = super::super::shaders::source()?;
        let bindings = [
            (
                0,
                msl::BindTarget {
                    buffer: Some(CAMERA_SLOT),
                    ..Default::default()
                },
            ),
            (
                1,
                msl::BindTarget {
                    texture: Some(0),
                    ..Default::default()
                },
            ),
            (
                2,
                msl::BindTarget {
                    sampler: Some(msl::BindSamplerTarget::Resource(0)),
                    ..Default::default()
                },
            ),
            (
                3,
                msl::BindTarget {
                    texture: Some(1),
                    ..Default::default()
                },
            ),
            (
                4,
                msl::BindTarget {
                    texture: Some(2),
                    ..Default::default()
                },
            ),
            (
                5,
                msl::BindTarget {
                    texture: Some(3),
                    ..Default::default()
                },
            ),
            (
                6,
                msl::BindTarget {
                    texture: Some(4),
                    ..Default::default()
                },
            ),
            (
                7,
                msl::BindTarget {
                    buffer: Some(1),
                    ..Default::default()
                },
            ),
            // Clustered light tables: lights, counts and indices.
            (
                8,
                msl::BindTarget {
                    buffer: Some(u32::from(CLUSTER_SLOT)),
                    ..Default::default()
                },
            ),
            (
                9,
                msl::BindTarget {
                    buffer: Some(u32::from(CLUSTER_SLOT) + 1),
                    ..Default::default()
                },
            ),
            (
                10,
                msl::BindTarget {
                    buffer: Some(u32::from(CLUSTER_SLOT) + 2),
                    ..Default::default()
                },
            ),
            // Baked-lightmap page slots: radiance/visibility at textures 5..12,
            // slot table and probe records at buffers 6 and 7.
            ...(11..=18).map(|binding| {
                (
                    binding,
                    msl::BindTarget {
                        texture: Some(5 + (binding - 11)),
                        ..Default::default()
                    },
                )
            }),
            (
                19,
                msl::BindTarget {
                    buffer: Some(6),
                    ..Default::default()
                },
            ),
            (
                20,
                msl::BindTarget {
                    buffer: Some(7),
                    ..Default::default()
                },
            ),
            // Bounded terrain layer albedo: textures 13..16.
            ...(21..=24).map(|binding| {
                (
                    binding,
                    msl::BindTarget {
                        texture: Some(13 + (binding - 21)),
                        ..Default::default()
                    },
                )
            }),
            // Bounded local spot-shadow atlas (texture 17) and record table
            // (buffer 8). The Metal executor has no shadow pass, so these are
            // the documented one-texel/zero dummies.
            (
                25,
                msl::BindTarget {
                    texture: Some(17),
                    ..Default::default()
                },
            ),
            (
                26,
                msl::BindTarget {
                    buffer: Some(8),
                    ..Default::default()
                },
            ),
        ];
        let resources = |range: &[usize]| msl::EntryPointResources {
            resources: range
                .iter()
                .map(|&i| {
                    (
                        naga::ResourceBinding {
                            group: 0,
                            binding: bindings[i].0,
                        },
                        bindings[i].1.clone(),
                    )
                })
                .collect(),
            ..Default::default()
        };
        let options = msl::Options {
            lang_version: (2, 0),
            fake_missing_bindings: false,
            per_entry_point_map: [
                (
                    "scene".into(),
                    resources(&[0, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 25, 26]),
                ),
                (
                    "scene_linear".into(),
                    resources(&[0, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 25, 26]),
                ),
                ("overlay".into(), resources(&[0])),
                (
                    "paint".into(),
                    resources(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26]),
                ),
                (
                    "paint_linear".into(),
                    resources(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26]),
                ),
            ]
            .into(),
            ..Default::default()
        };
        let (source, reflection) =
            msl::write_string(&module, &info, &options, &msl::PipelineOptions::default())
                .map_err(|error| Error::Backend(error.to_string()))?;
        let library = device
            .new_library_with_source(&source, &CompileOptions::new())
            .map_err(Error::Backend)?;
        let function = |entry: &str| {
            let index = module
                .entry_points
                .iter()
                .position(|point| point.name == entry)
                .ok_or(Error::Invalid("missing Metal shader entry"))?;
            let name = reflection.entry_point_names[index]
                .as_ref()
                .map_err(|error| Error::Backend(error.to_string()))?;
            library.get_function(name, None).map_err(Error::Backend)
        };
        let pixel = function("paint")?;
        let pixel_linear = function("paint_linear")?;
        let scene_vertex = function("scene")?;
        let scene_linear = function("scene_linear")?;
        let overlay_vertex = function("overlay")?;
        let scene = pipeline(device, &scene_vertex, &pixel, format)?;
        let overlay = pipeline(device, &overlay_vertex, &pixel, format)?;
        let scene_hdr = pipeline(
            device,
            &scene_linear,
            &pixel_linear,
            MTLPixelFormat::RGBA16Float,
        )?;
        let scene_overlay_hdr = pipeline(
            device,
            &overlay_vertex,
            &pixel_linear,
            MTLPixelFormat::RGBA16Float,
        )?;
        let tonemap = tonemap_pipeline(device, format)?;
        let scene_depth = depth(device, true, true);
        let overlay_depth = depth(device, false, false);
        Ok(Self {
            scene,
            overlay,
            scene_hdr,
            scene_overlay_hdr,
            tonemap,
            scene_depth,
            read_depth: depth(device, true, false),
            overlay_depth,
        })
    }
}

fn tonemap_pipeline(device: &DeviceRef, format: MTLPixelFormat) -> Result<RenderPipelineState> {
    let (module, info) = super::super::shaders::parse(crate::TONEMAP_SHADER)?;
    let options = msl::Options {
        lang_version: (2, 0),
        fake_missing_bindings: false,
        per_entry_point_map: [
            (
                "vs_main".into(),
                msl::EntryPointResources::default(),
            ),
            (
                "fs_main".into(),
                msl::EntryPointResources {
                    resources: [
                        (
                            naga::ResourceBinding {
                                group: 0,
                                binding: 0,
                            },
                            msl::BindTarget {
                                buffer: Some(0),
                                ..Default::default()
                            },
                        ),
                        (
                            naga::ResourceBinding {
                                group: 0,
                                binding: 1,
                            },
                            msl::BindTarget {
                                texture: Some(0),
                                ..Default::default()
                            },
                        ),
                    ]
                    .into_iter()
                    .collect(),
                    ..Default::default()
                },
            ),
        ]
        .into(),
        ..Default::default()
    };
    let (source, reflection) =
        msl::write_string(&module, &info, &options, &msl::PipelineOptions::default())
            .map_err(|error| Error::Backend(error.to_string()))?;
    let library = device
        .new_library_with_source(&source, &CompileOptions::new())
        .map_err(Error::Backend)?;
    let function = |entry: &str| {
        let index = module
            .entry_points
            .iter()
            .position(|point| point.name == entry)
            .ok_or(Error::Invalid("missing Metal tonemap entry"))?;
        let name = reflection.entry_point_names[index]
            .as_ref()
            .map_err(|error| Error::Backend(error.to_string()))?;
        library.get_function(name, None).map_err(Error::Backend)
    };
    let desc = RenderPipelineDescriptor::new();
    desc.set_vertex_function(Some(&function("vs_main")?));
    desc.set_fragment_function(Some(&function("fs_main")?));
    let color = desc.color_attachments().object_at(0).unwrap();
    color.set_pixel_format(format);
    color.set_blending_enabled(false);
    device
        .new_render_pipeline_state(&desc)
        .map_err(Error::Backend)
}

fn depth(device: &DeviceRef, test: bool, write: bool) -> DepthStencilState {
    let desc = DepthStencilDescriptor::new();
    desc.set_depth_write_enabled(write);
    desc.set_depth_compare_function(if test {
        MTLCompareFunction::LessEqual
    } else {
        MTLCompareFunction::Always
    });
    device.new_depth_stencil_state(&desc)
}

fn pipeline(
    device: &DeviceRef,
    vertex: &FunctionRef,
    fragment: &FunctionRef,
    format: MTLPixelFormat,
) -> Result<RenderPipelineState> {
    let vertex_layout = VertexDescriptor::new();
    let attributes = vertex_layout.attributes();
    for index in 0..12 {
        let attribute = attributes.object_at(index).unwrap();
        if index < 3 {
            attribute.set_buffer_index(0);
            attribute.set_offset([0, 12, 20][index as usize]);
            attribute.set_format(
                [
                    MTLVertexFormat::Float3,
                    MTLVertexFormat::Float2,
                    MTLVertexFormat::Float4,
                ][index as usize],
            );
        } else if index == 8 {
            attribute.set_buffer_index(0);
            attribute.set_offset(std::mem::offset_of!(Vertex, normal) as u64);
            attribute.set_format(MTLVertexFormat::Float3);
        } else if index == 10 {
            attribute.set_buffer_index(0);
            attribute.set_offset(std::mem::offset_of!(Vertex, uv1) as u64);
            attribute.set_format(MTLVertexFormat::Float2);
        } else if index == 11 {
            attribute.set_buffer_index(0);
            attribute.set_offset(std::mem::offset_of!(Vertex, layer_weights) as u64);
            attribute.set_format(MTLVertexFormat::Float4);
        } else if index == 9 {
            attribute.set_buffer_index(1);
            attribute.set_offset(std::mem::offset_of!(Instance, raster_kind) as u64);
            attribute.set_format(MTLVertexFormat::UInt);
        } else {
            attribute.set_buffer_index(1);
            attribute.set_offset((index - 3) * 16);
            attribute.set_format(MTLVertexFormat::Float4);
        }
    }
    let vertices = vertex_layout.layouts().object_at(0).unwrap();
    vertices.set_stride(size_of::<Vertex>() as u64);
    vertices.set_step_function(MTLVertexStepFunction::PerVertex);
    vertices.set_step_rate(1);
    let instances = vertex_layout.layouts().object_at(1).unwrap();
    instances.set_stride(size_of::<Instance>() as u64);
    instances.set_step_function(MTLVertexStepFunction::PerInstance);
    instances.set_step_rate(1);
    let desc = RenderPipelineDescriptor::new();
    desc.set_vertex_descriptor(Some(vertex_layout));
    desc.set_vertex_function(Some(vertex));
    desc.set_fragment_function(Some(fragment));
    desc.set_depth_attachment_pixel_format(DEPTH);
    let color = desc.color_attachments().object_at(0).unwrap();
    color.set_pixel_format(format);
    color.set_blending_enabled(true);
    color.set_source_rgb_blend_factor(MTLBlendFactor::SourceAlpha);
    color.set_destination_rgb_blend_factor(MTLBlendFactor::OneMinusSourceAlpha);
    color.set_source_alpha_blend_factor(MTLBlendFactor::One);
    color.set_destination_alpha_blend_factor(MTLBlendFactor::OneMinusSourceAlpha);
    device
        .new_render_pipeline_state(&desc)
        .map_err(Error::Backend)
}
