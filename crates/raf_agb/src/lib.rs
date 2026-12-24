//! ApiGraphicBasic's platform-independent resource and frame contract.
#![deny(unsafe_op_in_unsafe_fn)]

pub mod capabilities;
pub mod frame_graph;
pub mod frame_scheduler;
pub mod handles;
pub mod memory_ledger;
pub mod resource_registry;

pub mod backends;
mod device;
pub mod fixtures;
pub mod product;
mod workload;

pub use device::{
    local_shadow_atlas_bytes, AdapterInfo, Backend, Device, Error, Frame, FrameMetrics, FramePlan, ScreenLighting,
    LocalShadowFrame, Output, RasterUniforms, Result, ShadowFrame, LOCAL_SHADOW_ATLAS_SIDE,
    LOCAL_SHADOW_MAX_LIGHTS, LOCAL_SHADOW_PCF_TAPS, LOCAL_SHADOW_RECORD_VECS,
    LOCAL_SHADOW_TILE_GRID, LOCAL_SHADOW_TILE_SIDE, LOCAL_SHADOW_VECS_PER_LIGHT,
};
pub use workload::{
    Batch, DrawMode, Instance, ResourcePatch, Texture, TextureUpdate, Vertex, Workload,
};

pub const SHADER: &str = include_str!("shaders/draw.wgsl");
pub const SHADOW_SHADER: &str = include_str!("shaders/shadow.wgsl");
pub const SCENE_FILTER_SHADER: &str = concat!(
    include_str!("shaders/scene_filter.wgsl"),
    include_str!("shaders/edge_resolve.wgsl"),
);
pub const TONEMAP_SHADER: &str = concat!(
    include_str!("shaders/tonemap.wgsl"),
    "fn temporal_resolve(c: vec4<f32>, pos: vec4<f32>) -> vec4<f32> { return c; }\n",
    include_str!("shaders/edge_resolve.wgsl"),
);

/// Parses and validates every WGSL module the executors compile.
///
/// Native executors already do this lazily; this entry point lets tests and
/// probes assert the full scene/shadow/tonemap contract without opening a
/// device.
#[cfg(any(feature = "dx12", feature = "vulkan", feature = "metal"))]
pub fn validate_shader_sources() -> Result<()> {
    crate::backends::shaders::parse(SHADER)?;
    crate::backends::shaders::parse(&format!("{SHADER}{SHADOW_SHADER}"))?;
    crate::backends::shaders::parse(SCENE_FILTER_SHADER)?;
    crate::backends::shaders::parse(TONEMAP_SHADER)?;
    Ok(())
}
