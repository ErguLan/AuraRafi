use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

use crate::capabilities::GraphicsMemoryBudget;
use crate::frame_graph::{
    CompiledFrameGraph, FrameGraph, GraphTextureDesc, GraphTextureFormat, PassDesc, PassKind,
    ResourceAccess, ResourceState, TextureUsage,
};
use crate::handles::MeshHandle;
use crate::memory_ledger::{
    GraphicsLedgerSnapshot, GraphicsResourceFamily, GraphicsResourceLedger, LedgerAdmission,
};
use crate::product::{BakedLighting, ClusterLights};
use crate::resource_registry::{MeshRegistry, ResourceAdmission};
use crate::{ResourcePatch, Workload};

mod viewport;

pub(crate) use viewport::{validate_viewport, ViewportRect};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Invalid(&'static str),
    Unsupported(&'static str),
    Budget { requested: u64, available: u64 },
    Backend(String),
    SurfaceOutdated,
    SurfaceLost,
    DeviceLost,
    Busy,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => f.write_str(reason),
            Self::Unsupported(feature) => write!(f, "unsupported graphics capability: {feature}"),
            Self::Budget {
                requested,
                available,
            } => write!(
                f,
                "graphics budget: {requested} bytes requested, {available} available"
            ),
            Self::Backend(reason) => f.write_str(reason),
            Self::SurfaceOutdated => f.write_str("graphics surface must be reconfigured"),
            Self::SurfaceLost => f.write_str("graphics surface lost"),
            Self::DeviceLost => f.write_str("graphics device lost"),
            Self::Busy => f.write_str("graphics queue is busy"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Debug, serde::Serialize)]
pub struct AdapterInfo {
    pub backend: &'static str,
    pub name: String,
    pub driver: String,
    pub hardware: bool,
    pub max_texture: u32,
    pub max_buffer: u64,
    pub gpu_timestamps: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Capture,
    Present,
}

pub struct FramePlan {
    pub extent: [u32; 2],
    pub output: Output,
    pub graph: CompiledFrameGraph,
    pub target_bytes: u64,
    /// Coverage samples per 3D pixel. UI and display targets stay single-sampled.
    pub scene_samples: u32,
    /// True when the plan carries the linear HDR scene target and tonemap pass.
    pub hdr: bool,
}

impl FramePlan {
    pub fn new(extent: [u32; 2], output: Output, budget: u64) -> Result<Self> {
        Self::new_with_hdr(extent, output, budget, false)
    }

    /// Builds the graph with the backend's selected scene-output mode.
    ///
    /// HDR plans render scene geometry into a linear `Rgba16Float` target and
    /// run one fullscreen tonemap pass into the presentation/capture color.
    /// Overlays always draw after the tonemap and stay display-referred.
    pub fn new_with_hdr(extent: [u32; 2], output: Output, budget: u64, hdr: bool) -> Result<Self> {
        let [w, h] = extent;
        if w == 0 || h == 0 {
            return Err(Error::Invalid("zero-sized target"));
        }
        let color = GraphTextureDesc::new(w, h, GraphTextureFormat::Rgba8Unorm)
            .with_usage(TextureUsage::RENDER_ATTACHMENT.union(TextureUsage::COPY_SRC));
        let depth = GraphTextureDesc::new(w, h, GraphTextureFormat::Depth32Float)
            .with_usage(TextureUsage::RENDER_ATTACHMENT);
        let mut graph = FrameGraph::new(budget);
        let color_id = graph.import_texture(color).map_err(graph_error)?;
        let depth_id = graph.create_texture(depth).map_err(graph_error)?;
        if hdr {
            let hdr = GraphTextureDesc::new(w, h, GraphTextureFormat::Rgba16Float)
                .with_usage(TextureUsage::RENDER_ATTACHMENT.union(TextureUsage::TEXTURE_BINDING));
            let hdr_id = graph.create_texture(hdr).map_err(graph_error)?;
            graph
                .add_pass(
                    PassDesc::new("scene", PassKind::Graphics)
                        .write(hdr_id, ResourceState::ColorAttachment)
                        .write(depth_id, ResourceState::DepthAttachment),
                )
                .map_err(graph_error)?;
            graph
                .add_pass(
                    PassDesc::new("tonemap", PassKind::Graphics)
                        .read(hdr_id)
                        .write(color_id, ResourceState::ColorAttachment),
                )
                .map_err(graph_error)?;
        } else {
            graph
                .add_pass(
                    PassDesc::new("scene", PassKind::Graphics)
                        .write(color_id, ResourceState::ColorAttachment)
                        .write(depth_id, ResourceState::DepthAttachment),
                )
                .map_err(graph_error)?;
        }
        graph
            .add_pass(
                PassDesc::new("overlays", PassKind::Graphics)
                    .write(color_id, ResourceState::ColorAttachment),
            )
            .map_err(graph_error)?;
        let (name, kind, state) = match output {
            Output::Capture => ("capture", PassKind::Copy, ResourceState::CopySrc),
            Output::Present => ("present", PassKind::Present, ResourceState::Present),
        };
        graph
            .add_pass(PassDesc::new(name, kind).access(ResourceAccess {
                resource: color_id,
                state,
            }))
            .map_err(graph_error)?;
        let graph = graph.compile().map_err(graph_error)?;
        let target_bytes = graph.transient_bytes.saturating_add(graph.imported_bytes);
        if target_bytes > budget {
            return Err(Error::Budget {
                requested: target_bytes,
                available: budget,
            });
        }
        Ok(Self {
            extent,
            output,
            graph,
            target_bytes,
            scene_samples: 1,
            hdr,
        })
    }
}

fn graph_error(error: crate::frame_graph::FrameGraphError) -> Error {
    match error {
        crate::frame_graph::FrameGraphError::BudgetExceeded { requested, budget } => {
            Error::Budget {
                requested,
                available: budget,
            }
        }
        other => Error::Backend(other.to_string()),
    }
}

/// Maximum number of hero local point/spot lights one frame may carry.
///
/// Clustered candidates travel outside this table, so the hero budget stays a
/// fixed uniform cost instead of growing with the scene light count.
pub const MAX_LOCAL_LIGHTS: usize = 16;
/// Vec4 slots reserved for local lights. Each light owns four slots so every
/// authored field fits without compressing or reinterpreting channels.
pub const LOCAL_LIGHT_VECS: usize = 4 * MAX_LOCAL_LIGHTS;
/// Slot stride between one local light and the next.
pub const LOCAL_LIGHT_STRIDE: usize = 4;

/// Hard bound on bounded local spot-light shadow casters per frame.
///
/// The shadow atlas is fixed, so the count is a contract constant rather than
/// a device setting. Sixteen 512 squared tiles fit a 2048 squared atlas without
/// overlap. That budget covers sixteen shadowed spots, or up to four
/// tetrahedral point lights, which is the day-one local-shadow default.
pub const LOCAL_SHADOW_MAX_LIGHTS: usize = 16;
/// Side of the fixed local-shadow atlas in texels.
pub const LOCAL_SHADOW_ATLAS_SIDE: u32 = 2048;
/// Side of one tile inside the local-shadow atlas.
pub const LOCAL_SHADOW_TILE_SIDE: u32 = 512;
/// Tiles per atlas row. Sixteen tiles form a 4 x 4 grid.
pub const LOCAL_SHADOW_TILE_GRID: u32 = 4;
/// Vec4 words per local-shadow light: a light matrix plus three parameter rows
/// and one padding row. The padding keeps every record 16-byte aligned.
pub const LOCAL_SHADOW_VECS_PER_LIGHT: usize = 8;
/// Header vector plus one record per possible shadow slot. Word 0 holds
/// [count, atlas_side, tile_side, pcf_taps]; records start at index 1.
pub const LOCAL_SHADOW_RECORD_VECS: usize =
    1 + LOCAL_SHADOW_MAX_LIGHTS * LOCAL_SHADOW_VECS_PER_LIGHT;
/// Bounded PCF tap count used by the GPU atlas. The CPU recovery path uses one
/// documented tap.
pub const LOCAL_SHADOW_PCF_TAPS: u32 = 4;

/// Resident bytes of the fixed local-shadow depth atlas.
pub const fn local_shadow_atlas_bytes(side: u32) -> u64 {
    (side as u64) * (side as u64) * 4
}

/// Frame selector for the local spot-light shadow atlas.
///
/// The depth atlas itself lives in the executor; this value only says which
/// lights were selected and which content identity the atlas was rendered
/// from. `count` matches `local_shadow_records[0].x`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalShadowFrame {
    pub count: u32,
    /// Stable hash of the selected light matrices and caster transforms.
    /// Executors skip the atlas render when it matches the retained content.
    pub content_key: u64,
}

/// Depth-aware effects share one HDR pass and never require temporal storage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct ScreenLighting {
    pub floor_mm: Option<i32>,
    pub ssao: bool,
    pub screen_gi: bool,
    pub volumetric_fog: bool,
}

impl ScreenLighting {
    pub fn enabled(self) -> bool {
        self.ssao || self.screen_gi || self.volumetric_fog || self.floor_mm.is_some()
    }
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub view_projection: [[f32; 4]; 4],
    pub eye: [f32; 3],
    pub clear: [f32; 4],
    /// Direction toward the light (xyz) and neutral ambient fraction (w).
    pub light: [f32; 4],
    /// RGBA light color. `w` carries color only; it is never a lighting flag.
    pub light_color: [f32; 4],
    pub environment: [f32; 4],
    /// Authored environment, improved technology, toon steps, toon softness.
    /// `Frame::uniforms` packs this verbatim into `RasterUniforms::lighting`.
    pub lighting_style: [f32; 4],
    pub color_grade: [f32; 2],
    /// Local lights packed in groups of four `vec4`s:
    /// `[position.xyz, range]`, `[color.rgb, intensity]`,
    /// `[direction.xyz, kind]` and
    /// `[inner_cos, outer_cos, falloff, 0]`.
    /// `kind` is 0 for point and 1 for spot. Unused slots stay zero.
    pub lights: [[f32; 4]; LOCAL_LIGHT_VECS],
    /// `x` is the number of active local lights in `0..=16`; `yzw` stay zero.
    pub light_counts: [f32; 4],
    /// Clustered local lights bound read-only to the scene shader. Shared with
    /// the producer so a frame never copies the candidate tables.
    pub clusters: Arc<ClusterLights>,
    /// Top-left normalized scene viewport `[x, y, width, height]` inside the
    /// full target. Overlay batches always cover the whole target.
    pub viewport: [f32; 4],
    pub shadow: Option<ShadowFrame>,
    /// Effective map side and a key for its light projection and casters.
    pub shadow_map: Option<(u32, u64)>,
    /// Bounded local spot-light shadow selection. `None` keeps the atlas
    /// unbound/unrendered; every executor still binds a one-texel dummy depth
    /// image and a zero record table so the shader never reads an empty slot.
    pub local_shadows: Option<LocalShadowFrame>,
    /// Fixed local-shadow record table: header plus one 8-vec4 record per slot.
    /// Inactive frames keep the header count at zero.
    pub local_shadow_records: [[f32; 4]; LOCAL_SHADOW_RECORD_VECS],
    pub scene_filter: bool,
    pub temporal: bool,
    pub auto_exposure: bool,
    pub screen_lighting: ScreenLighting,
    /// Fixed-slot baked lightmaps and probes. An empty payload keeps the
    /// dynamic-only path and binds the executor's documented dummy resources.
    pub baked: Arc<BakedLighting>,
}

pub(crate) const SHADOW_MAP_SIDE: u32 = 1024;
pub(crate) fn shadow_map_bytes(side: u32) -> u64 {
    u64::from(side) * u64::from(side) * 4
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ShadowFrame {
    pub light_view_projection: [[f32; 4]; 4],
    /// x stores the comparison bias in normalized light depth coordinates.
    pub parameters: [f32; 4],
    /// x is the normalized light depth spanned by the filter footprint.
    pub sampling: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct RasterUniforms {
    pub view_projection: [[f32; 4]; 4],
    pub light: [f32; 4],
    /// Linear RGBA light color. No channel is reused for another control.
    pub light_color: [f32; 4],
    /// Physical pixels `[scene width, scene height, target width, target height]`. World-space
    /// line widths use `xy` so lines keep their authored pixel width inside the
    /// canvas rectangle.
    pub viewport: [f32; 4],
    /// World-space camera position in xyz. The temporal pass sets w to the packed subpixel offset.
    pub eye: [f32; 4],
    pub environment: [f32; 4],
    /// `[authored, improved, toon_steps, toon_softness]`. The two flags are 0 or
    /// 1, steps are in 0..=6 and softness in 0..=1. This field owns every
    /// lighting-style control so other vectors keep their original meaning.
    pub lighting: [f32; 4],
    /// Local lights, four `vec4`s per light in the layout documented on
    /// [`Frame::lights`]. Every slot is 16-byte aligned.
    pub lights: [[f32; 4]; LOCAL_LIGHT_VECS],
    /// `x` is the active local light count; the shader never reads an inactive
    /// slot, so a stopped light costs no shading work.
    pub light_counts: [f32; 4],
    /// Cluster grid `[tiles_x, tiles_y, slices, near]`. All zero disables
    /// clustered lighting for the frame.
    pub cluster_grid: [f32; 4],
    /// `[far, inv_log_ratio, max_per_cluster, cluster_count]`. `cluster_count`
    /// is the number of resident cells; the shader stops before reading any
    /// table when it is zero.
    pub cluster_params: [f32; 4],
}

impl Frame {
    /// The two 24-bit words fit losslessly in the existing float uniform.
    pub fn tonemap_params(&self) -> [f32; 4] {
        let flags = self.lighting_style[1] + 2. * f32::from(self.scene_filter);
        [self.environment[3], flags, self.color_grade[0], self.color_grade[1]]
    }

    /// Packs the frame for every executor. `lighting` owns the style flags and
    /// toon controls; `viewport` and `eye` keep only their geometric meaning.
    pub fn uniforms(&self, extent: [u32; 2]) -> RasterUniforms {
        let [x, y, z] = self.eye;
        let scene = self.viewport_rect(extent);
        let (cluster_grid, cluster_params) = self.clusters.grid_rows();
        RasterUniforms {
            view_projection: self.view_projection,
            light: self.light,
            light_color: self.light_color,
            viewport: [
                scene.width,
                scene.height,
                extent[0] as f32,
                extent[1] as f32,
            ],
            eye: [x, y, z, 0.],
            environment: self.environment,
            lighting: self.lighting_style,
            lights: self.lights,
            light_counts: self.light_counts,
            cluster_grid,
            cluster_params,
        }
    }

    /// Scene rectangle in physical pixels for the given target extent.
    pub(crate) fn viewport_rect(&self, extent: [u32; 2]) -> ViewportRect {
        ViewportRect::from_normalized(self.viewport, extent)
    }
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct FrameMetrics {
    pub draw_calls: u32,
    pub submits: u32,
    pub upload_bytes: u64,
    pub gpu_ms: Option<f64>,
    pub shadow_draw_calls: u32,
    pub shadow_resolution: u32,
    pub shadow_resident_bytes: u64,
    pub shadows_unsupported: bool,
    pub shadow_budget_denied: bool,
    /// Resident bytes of the local spot-shadow atlas for this submit.
    pub local_shadow_resident_bytes: u64,
    pub local_shadows_unsupported: bool,
    pub local_shadows_budget_denied: bool,
    /// Number of atlas tiles rendered this submit.
    pub local_shadow_tiles: u32,
    /// True when this submit rendered the scene into the linear HDR target and
    /// ran the tonemap pass exactly once.
    pub hdr_output: bool,
    pub tonemap_passes: u32,
    pub temporal_bytes: u64,
    pub temporal_denied: bool,
    pub screen_lighting: ScreenLighting,
    pub screen_lighting_denied: bool,
    pub cascade_denied: bool,
    /// Resident radiance/visibility page slots used by this submit.
    pub baked_pages: u32,
    /// Resident probe volume slots used by this submit.
    pub baked_probe_volumes: u32,
    /// True when the baked payload was dropped because it did not fit the
    /// device budget. The frame still renders with dynamic lighting.
    pub baked_lighting_degraded: bool,
}

/// One retained resident inside a layered composition.
///
/// Layers draw in slice order in a single target pass. The first layer owns the
/// target clear; the first scene layer owns the depth pass, the shadow casters
/// and the scene filter. Overlay layers draw after it and never clear. A backend
/// that does not support layers accepts exactly one layer.
pub struct Layer<'a, R> {
    pub resident: &'a R,
    pub scene: bool,
}

/// One partial upload queued against a retained resident.
///
/// The ranges were validated against the resident allocation by
/// [`Device::patch_many`] before the executor records anything.
#[derive(Clone, Copy)]
pub(crate) struct PatchItem<'a> {
    pub resident: MeshHandle,
    pub patch: ResourcePatch<'a>,
}

/// What one frame-patch batch admitted.
///
/// `accepted` patches are visible to the next draw. `deferred` patches keep the
/// previous resident contents and must be submitted again on the next frame;
/// no resident range is ever partially written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PatchReport {
    /// Patches recorded in the batch's single submission.
    pub accepted: usize,
    /// Patches left for the next frame because this frame's budget filled.
    pub deferred: usize,
    /// Payload bytes written by the accepted patches.
    pub bytes: u64,
}

impl PatchReport {
    /// True when the whole request is resident for the next draw.
    pub fn complete(&self) -> bool {
        self.deferred == 0
    }

    /// True when the request carried no patch at all.
    pub fn is_empty(&self) -> bool {
        self.accepted == 0 && self.deferred == 0
    }
}

/// Outcome of a frame-patch batch.
///
/// A budget denial is not an error: the resident scene keeps rendering its
/// previous contents and the caller retries the same patch set on the next
/// frame. Only validation failures, unsupported capabilities and executor
/// faults return `Err`, and those are the only cases that justify rebuilding
/// the retained packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchOutcome {
    /// Every requested patch is applied in one submission.
    Applied(PatchReport),
    /// A prefix was applied and the rest waits for the next frame.
    Deferred(PatchReport),
}

impl PatchOutcome {
    pub fn report(&self) -> PatchReport {
        match self {
            Self::Applied(report) | Self::Deferred(report) => *report,
        }
    }

    /// True when the whole request landed in the single submission.
    pub fn is_applied(&self) -> bool {
        matches!(self, Self::Applied(_))
    }
}

/// Backend objects stay private to the selected executor. A prepared resource
/// owns its native allocation and must remain valid until its last submit ends.
pub trait Backend {
    type Resident;

    fn info(&self) -> &AdapterInfo;
    fn supports_shadows(&self) -> bool {
        false
    }
    fn shadow_bytes(&self) -> u64 {
        0
    }
    /// True when the executor owns a local spot-light shadow atlas. Backends
    /// that return false receive a documented zero/no-shadow frame instead of
    /// an unbound atlas binding.
    fn supports_local_shadows(&self) -> bool {
        false
    }
    fn local_shadow_bytes(&self) -> u64 {
        0
    }
    fn supports_near_cascade(&self) -> bool { false }

    fn supports_temporal(&self) -> bool { false }

    fn supports_scene_filter(&self) -> bool {
        false
    }
    fn filter_bytes(&self) -> u64 {
        0
    }
    fn extra_target_bytes(&self) -> u64 {
        self.shadow_bytes() + self.filter_bytes()
    }
    /// Select additional coverage only when both HDR and depth can resolve.
    fn scene_samples(&self, _extent: [u32; 2], _extra_bytes: u64) -> u32 {
        1
    }

    /// True when the executor renders scene batches into a linear HDR target
    /// and resolves it through the shared tonemap pass. False keeps the
    /// existing RGBA8 scene target with exposure inside the scene shader.
    fn supports_hdr_output(&self) -> bool {
        false
    }
    /// True when the host should compose more than one resident through
    /// `draw_layers` for this device. Only executors with a real multi-layer
    /// target path return true; every other device keeps the single packet.
    fn supports_layers(&self) -> bool {
        false
    }
    /// True when the executor can patch existing instance/vertex/texture
    /// ranges without replacing the whole retained workload.
    fn supports_frame_instance_patches(&self) -> bool {
        false
    }
    /// True when the executor can replace a fixed mesh slot's vertices and
    /// indices in place. Device callers fall back to a packet rebuild when
    /// this is false.
    fn supports_frame_mesh_patches(&self) -> bool {
        false
    }
    /// Upper bound for GPU textures retained across packet replacement.
    /// Executors without a cross-packet texture cache ignore it.
    fn set_texture_cache_budget(&mut self, bytes: u64) {
        let _ = bytes;
    }
    /// True when the executor binds real baked-lightmap page slots. Executors
    /// without the feature still bind the documented dummy slot layout.
    fn supports_baked_lighting(&self) -> bool {
        false
    }
    /// Resident bytes currently owned by the baked-lightmap pool.
    fn baked_bytes(&self) -> u64 {
        0
    }
    /// Uploads changed baked slots. Executors must tolerate an empty payload
    /// and must never require an upload for an unchanged revision.
    fn upload_baked(&mut self, baked: &BakedLighting) -> Result<()> {
        let _ = baked;
        Ok(())
    }
    fn configure(&mut self, plan: &FramePlan) -> Result<()>;
    fn upload(&mut self, workload: &Workload) -> Result<Self::Resident>;
    fn patch_row_alignment(&self) -> u64 {
        1
    }
    /// # Safety
    /// The resident must belong to this executor. The patch's ranges and byte
    /// layout must have been validated against the original allocation.
    unsafe fn patch(
        &mut self,
        _resident: &mut Self::Resident,
        _patch: ResourcePatch<'_>,
    ) -> Result<()> {
        Err(Error::Unsupported(
            "partial resource uploads on this executor",
        ))
    }
    fn draw(
        &mut self,
        resident: &Self::Resident,
        plan: &FramePlan,
        frame: &Frame,
    ) -> Result<FrameMetrics>;
    /// Draws ordered layers in one target acquisition.
    ///
    /// The default executor accepts a single layer and delegates to `draw`.
    /// Layered composition requires an executor that overrides this method and
    /// reports `supports_layers()`.
    fn draw_layers(
        &mut self,
        layers: &[Layer<'_, Self::Resident>],
        plan: &FramePlan,
        frame: &Frame,
    ) -> Result<FrameMetrics> {
        match layers {
            [layer] => self.draw(layer.resident, plan, frame),
            _ => Err(Error::Unsupported("layered composition")),
        }
    }
    fn wait(&mut self) -> Result<()>;
    fn capture(&mut self) -> Result<Vec<u8>>;
}

struct Resident<R> {
    native: Rc<R>,
    charge: LedgerAdmission,
    vertices: usize,
    indices: usize,
    instances: usize,
    textures: Vec<[u32; 2]>,
    /// True when the prepared streams contain a scene-group batch. A packet
    /// with only retained paint (for example a CPU canvas) is still a valid
    /// layer but never owns the scene depth pass.
    scene_batches: bool,
}

impl<R> Resident<R> {
    fn check_patch(&self, patch: ResourcePatch<'_>) -> Result<()> {
        let range_fits = |first: u32, count: usize, limit: usize| {
            count != 0
                && (first as usize)
                    .checked_add(count)
                    .is_some_and(|end| end <= limit)
        };
        let valid = match patch {
            ResourcePatch::Vertices { first, data } => range_fits(first, data.len(), self.vertices),
            ResourcePatch::Instances { first, data } => {
                range_fits(first, data.len(), self.instances)
            }
            ResourcePatch::Mesh {
                vertex_first,
                vertices,
                index_first,
                indices,
            } => {
                range_fits(vertex_first, vertices.len(), self.vertices)
                    && range_fits(index_first, indices.len(), self.indices)
                    && indices.len() % 3 == 0
            }
            ResourcePatch::Texture {
                index,
                origin,
                size,
                rgba,
            } => self.textures.get(index as usize).is_some_and(|limit| {
                size.into_iter().enumerate().all(|(axis, dim)| {
                    dim != 0
                        && origin[axis]
                            .checked_add(dim)
                            .is_some_and(|end| end <= limit[axis])
                }) && rgba.len() % 4 == 0
                    && u64::from(size[0]) * u64::from(size[1]) == (rgba.len() / 4) as u64
            }),
        };
        if !valid {
            return Err(Error::Invalid("resource patch exceeds resident bounds"));
        }
        Ok(())
    }
}

struct ProductEffects {
    screen_lighting_denied: bool,
    temporal_denied: bool,
    cascade_denied: bool,
    side: u32,
    resident_shadow_bytes: u64,
    unsupported: bool,
    denied: bool,
    baked_degraded: bool,
    local_shadow_bytes: u64,
    local_unsupported: bool,
    local_denied: bool,
}

pub struct Device<B: Backend> {
    resources: MeshRegistry<Resident<B::Resident>>,
    backend: B,
    ledger: GraphicsResourceLedger,
    budget: GraphicsMemoryBudget,
    plan: Option<FramePlan>,
    frame: u64,
    rendered_target: bool,
    patched_bytes: u64,
}

impl<B: Backend> Device<B> {
    pub fn new(mut backend: B, budget: GraphicsMemoryBudget) -> Result<Self> {
        budget
            .validate()
            .map_err(|error| Error::Backend(error.to_string()))?;
        backend.set_texture_cache_budget(budget.gpu_bytes / 4);
        let mut ledger = GraphicsResourceLedger::new(budget.gpu_bytes);
        ledger.set_family_budget(GraphicsResourceFamily::Mesh, budget.gpu_bytes);
        ledger.set_family_budget(GraphicsResourceFamily::Transient, budget.gpu_bytes);
        Ok(Self {
            backend,
            budget,
            resources: MeshRegistry::new(budget.gpu_bytes),
            ledger,
            plan: None,
            frame: 0,
            rendered_target: false,
            patched_bytes: 0,
        })
    }

    pub fn info(&self) -> &AdapterInfo {
        self.backend.info()
    }

    pub fn supports_shadows(&self) -> bool {
        self.backend.supports_shadows()
    }

    /// True when the active executor owns the bounded local spot-shadow atlas.
    pub fn supports_local_shadows(&self) -> bool {
        self.backend.supports_local_shadows()
    }

    /// True when the active executor can draw ordered layers in one target
    /// acquisition. A false value keeps the single-packet composition path.
    pub fn supports_layers(&self) -> bool {
        self.backend.supports_layers()
    }

    /// True when the active executor accepts partial frame instance patches.
    pub fn supports_frame_instance_patches(&self) -> bool {
        self.backend.supports_frame_instance_patches()
    }

    /// True when the active executor can replace fixed mesh slot geometry in
    /// place. When false, product callers keep the rebuild path.
    pub fn supports_frame_mesh_patches(&self) -> bool {
        self.backend.supports_frame_mesh_patches()
    }

    /// The target must be configured before querying its filter support.
    pub fn supports_scene_filter(&self) -> bool {
        self.plan.as_ref().is_some_and(|plan| plan.hdr) || self.backend.supports_scene_filter()
    }

    /// True when the configured plan renders through the linear HDR target.
    pub fn supports_hdr_output(&self) -> bool {
        self.backend.supports_hdr_output()
    }

    pub fn ledger(&self) -> GraphicsLedgerSnapshot {
        self.ledger.snapshot()
    }

    pub fn scene_samples(&self) -> u32 {
        self.plan.as_ref().map_or(1, |plan| plan.scene_samples)
    }

    pub fn configure(&mut self, extent: [u32; 2], output: Output) -> Result<()> {
        if extent.into_iter().any(|dim| dim > self.info().max_texture) {
            return Err(Error::Invalid("target exceeds adapter limit"));
        }
        let available = self
            .budget
            .gpu_bytes
            .saturating_sub(self.backend.extra_target_bytes())
            .saturating_sub(self.resources.metrics().resident_bytes);
        let wants_hdr = self.backend.supports_hdr_output();
        let mut plan = match FramePlan::new_with_hdr(extent, output, available, wants_hdr) {
            Ok(plan) => plan,
            // A tight budget keeps the proven UNORM path instead of failing to
            // configure the surface. The executor already owns both pipelines.
            Err(Error::Budget { .. }) if wants_hdr => {
                FramePlan::new_with_hdr(extent, output, available, false)?
            }
            Err(error) => return Err(error),
        };
        if plan.hdr {
            // Leave room for resident assets, history and shadow atlases.
            let spare = available
                .saturating_sub(plan.target_bytes)
                .min(self.budget.gpu_bytes / 4);
            let samples = self.backend.scene_samples(extent, spare);
            if matches!(samples, 2 | 4) {
                let extra = u64::from(extent[0]) * u64::from(extent[1]) * 12 * u64::from(samples);
                if extra <= spare {
                    plan.target_bytes += extra;
                    plan.scene_samples = samples;
                }
            }
        }
        self.backend.configure(&plan)?;
        self.ledger.sync_resident(
            GraphicsResourceFamily::Transient,
            plan.target_bytes + self.backend.extra_target_bytes(),
        );
        self.plan = Some(plan);
        self.rendered_target = false;
        Ok(())
    }

    pub fn upload(&mut self, workload: &Workload) -> Result<MeshHandle> {
        workload.validate(self.info().max_texture, self.info().max_buffer)?;
        let bytes = workload.bytes();
        let target_bytes = self.plan.as_ref().map_or(0, |plan| plan.target_bytes);
        let available = self
            .budget
            .gpu_bytes
            .saturating_sub(self.backend.extra_target_bytes())
            .saturating_sub(target_bytes)
            .saturating_sub(self.resources.metrics().resident_bytes);
        // Whole packets are retained after upload, so their one-shot staging
        // copy is bounded by the packet limit rather than by the much smaller
        // per-frame patch staging allowance.
        let packet_limit = self.budget.packet_upload_bytes();
        if bytes > available || bytes > packet_limit {
            return Err(Error::Budget {
                requested: bytes,
                available: available.min(packet_limit),
            });
        }
        let charge = self
            .ledger
            .try_admit(GraphicsResourceFamily::Mesh, bytes, true)
            .map_err(|error| Error::Backend(error.to_string()))?;
        let native = match self.backend.upload(workload) {
            Ok(native) => native,
            Err(error) => {
                self.ledger.release(charge);
                return Err(error);
            }
        };
        self.resources
            .insert(
                Resident {
                    native: Rc::new(native),
                    charge,
                    vertices: workload.vertices.len(),
                    indices: workload.indices.len(),
                    instances: workload.instances.len(),
                    textures: workload
                        .textures
                        .iter()
                        .map(|texture| texture.size)
                        .collect(),
                    scene_batches: workload.batches.iter().any(|batch| batch.mode.is_scene()),
                },
                ResourceAdmission::pinned(bytes, self.frame),
            )
            .map_err(|_| {
                self.ledger.release(charge);
                Error::Budget {
                    requested: bytes,
                    available,
                }
            })
    }

    pub(crate) fn workload_budget(&self) -> u64 {
        self.budget.packet_upload_bytes().min(
            self.budget
                .gpu_bytes
                .saturating_sub(self.backend.extra_target_bytes())
                .saturating_sub(self.plan.as_ref().map_or(0, |plan| plan.target_bytes))
                .saturating_sub(self.resources.metrics().resident_bytes),
        )
    }

    pub fn release(&mut self, handle: MeshHandle) -> Result<()> {
        if !self.resources.contains(handle) {
            return Err(Error::Invalid("stale workload handle"));
        }
        self.backend.wait()?;
        self.retire(handle)
    }

    pub(crate) fn replace(
        &mut self,
        previous: MeshHandle,
        workload: &Workload,
    ) -> Result<MeshHandle> {
        if !self.resources.contains(previous) {
            return Err(Error::Invalid("stale workload handle"));
        }
        // `upload` already submits and waits for the replacement to become
        // visible before returning. A second queue-idle wait here only adds a
        // full GPU stall to every retained packet revision.
        let replacement = self.upload(workload)?;
        self.retire(previous)?;
        Ok(replacement)
    }

    fn retire(&mut self, handle: MeshHandle) -> Result<()> {
        let resident = self
            .resources
            .remove(handle)
            .ok_or(Error::Invalid("stale workload handle"))?;
        self.ledger.release(resident.charge);
        Ok(())
    }

    /// Applies one partial upload and waits for it before returning.
    ///
    /// Use [`Device::patch_many`] for a frame: it queues every patch into one
    /// executor submission instead of paying one fence per range.
    pub(crate) fn patch(&mut self, handle: MeshHandle, patch: ResourcePatch<'_>) -> Result<()> {
        let resident = self
            .resources
            .get(handle, self.frame)
            .ok_or(Error::Invalid("stale workload handle"))?;
        resident.check_patch(patch)?;
        let bytes = patch.bytes();
        let staging = patch.staging_bytes(self.backend.patch_row_alignment().max(1));
        if staging > self.budget.staging_bytes {
            return Err(Error::Budget {
                requested: staging,
                available: self.budget.staging_bytes,
            });
        }
        let available = self
            .budget
            .frame_upload_bytes
            .saturating_sub(self.patched_bytes);
        if bytes > available {
            return Err(Error::Budget {
                requested: bytes,
                available,
            });
        }
        let resident = self
            .resources
            .get_mut(handle, self.frame)
            .ok_or(Error::Invalid("stale workload handle"))?;
        // The registry owns the allocation and check_patch validated the ranges.
        let native =
            Rc::get_mut(&mut resident.native).ok_or(Error::Invalid("resident packet is shared"))?;
        unsafe { self.backend.patch(native, patch) }?;
        self.patched_bytes = self.patched_bytes.saturating_add(bytes);
        // A single patch keeps its "applied on return" contract. The executor
        // folds this wait into the batch fence it already owns.
        self.backend.wait()?;
        Ok(())
    }

    /// Queues every range into one executor submission.
    ///
    /// The batch is submitted and fenced exactly once at the next backend
    /// boundary (the frame draw, `begin`, `capture`, `release` or `wait`), so a
    /// frame with many instance and mesh-slot patches still pays one fence
    /// instead of one per range.
    ///
    /// The whole batch is validated against its residents before anything is
    /// recorded, so an invalid later item can never leave an earlier one
    /// half-written. Admission is a prefix of the request: when the frame
    /// upload or staging budget fills, the remaining patches are reported as
    /// [`PatchOutcome::Deferred`] and their resident ranges keep the previous
    /// contents. A single patch that cannot ever fit the staging ceiling is a
    /// fatal `Error::Budget`; the caller then owns the decision to replace the
    /// packet.
    ///
    /// At least one patch is admitted per batch when its staging fits, so a
    /// frame whose instance traffic alone fills the upload budget still makes
    /// progress on the next range instead of starving it forever.
    pub(crate) fn patch_many(&mut self, items: &[PatchItem<'_>]) -> Result<PatchOutcome> {
        if items.is_empty() {
            return Ok(PatchOutcome::Applied(PatchReport::default()));
        }
        let alignment = self.backend.patch_row_alignment().max(1);
        let mut staged = 0_u64;
        let mut accepted = 0_usize;
        let mut bytes = 0_u64;
        // Validate every range first: a fatal item must not be preceded by a
        // recorded copy, and a stale handle must fail before any submission.
        for item in items {
            let resident = self
                .resources
                .get(item.resident, self.frame)
                .ok_or(Error::Invalid("stale workload handle"))?;
            resident.check_patch(item.patch)?;
            let staging = item.patch.staging_bytes(alignment);
            if staging > self.budget.staging_bytes {
                return Err(Error::Budget {
                    requested: staging,
                    available: self.budget.staging_bytes,
                });
            }
        }
        let budget = self.budget.frame_upload_bytes;
        for item in items {
            let staging = item.patch.staging_bytes(alignment);
            let patch_bytes = item.patch.bytes();
            let remaining = budget
                .saturating_sub(self.patched_bytes)
                .saturating_sub(bytes);
            if staged.saturating_add(staging) > self.budget.staging_bytes || patch_bytes > remaining
            {
                break;
            }
            staged = staged.saturating_add(staging);
            bytes = bytes.saturating_add(patch_bytes);
            accepted += 1;
        }
        if accepted == 0 {
            // Guaranteed forward progress: the next frame starts with a full
            // allowance, yet a permanently oversized head would starve every
            // range behind it. Admit the head alone; staging already passed
            // the per-patch ceiling.
            bytes = items[0].patch.bytes();
            accepted = 1;
        }
        for item in &items[..accepted] {
            let applied = match self.resources.get_mut(item.resident, self.frame) {
                Some(resident) => match Rc::get_mut(&mut resident.native) {
                    Some(native) => unsafe { self.backend.patch(native, item.patch) },
                    None => Err(Error::Invalid("resident packet is shared")),
                },
                None => Err(Error::Invalid("stale workload handle")),
            };
            if let Err(error) = applied {
                // Preserve the resident's already-recorded (and valid) prefix
                // and close the batch before surfacing the fault.
                let _ = self.backend.wait();
                return Err(error);
            }
        }
        self.patched_bytes = self.patched_bytes.saturating_add(bytes);
        // An executor may keep copies queued until the next frame draw or
        // explicit synchronization boundary. It owns staging and must retain
        // it until the submission containing those copies completes.
        let report = PatchReport {
            accepted,
            deferred: items.len() - accepted,
            bytes,
        };
        Ok(if report.deferred == 0 {
            PatchOutcome::Applied(report)
        } else {
            PatchOutcome::Deferred(report)
        })
    }

    fn check_effects(&self, plan: &FramePlan, frame: &Frame) -> Result<()> {
        frame.clusters.validate()?;
        let mut effect_bytes = 0;
        if frame.shadow.is_some() {
            if !self.backend.supports_shadows() {
                return Err(Error::Unsupported("shadow map on this executor"));
            }
            let side = frame.shadow_map.map_or(SHADOW_MAP_SIDE, |(side, _)| side);
            if ![256, 512, 1024].contains(&side) || side > self.backend.info().max_texture {
                return Err(Error::Invalid("invalid shadow map resolution"));
            }
            if frame.shadow.is_some_and(|s| s.sampling[1] > 1.) {
                if !self.backend.supports_near_cascade() || side * 2 > self.info().max_texture {
                    return Err(Error::Unsupported("near shadow cascade"));
                }
                effect_bytes += shadow_map_bytes(side);
            }
            effect_bytes += shadow_map_bytes(side);
        }
        if frame.local_shadows.is_some() {
            if !self.backend.supports_local_shadows() {
                return Err(Error::Unsupported("local shadow atlas on this executor"));
            }
            effect_bytes +=
                crate::device::local_shadow_atlas_bytes(crate::device::LOCAL_SHADOW_ATLAS_SIDE);
        }
        if frame.screen_lighting.enabled() && (!plan.hdr || !self.backend.supports_temporal()) {
            return Err(Error::Unsupported("HDR screen lighting"));
        }
        if frame.temporal {
            if !plan.hdr || !self.backend.supports_temporal() {
                return Err(Error::Unsupported("temporal HDR resolve"));
            }
            effect_bytes += temporal_bytes(plan.extent);
        }
        if frame.scene_filter && !plan.hdr {
            if !self.backend.supports_scene_filter() {
                return Err(Error::Unsupported("scene filter on this executor"));
            }
            effect_bytes += filter_bytes(plan.extent);
        }
        // Fixed-slot baked resources are bounded by the contract caps. The
        // product path strips an over-budget payload before this check, so a
        // bake never fails a frame on its own.
        effect_bytes = effect_bytes.saturating_add(frame.baked.resident_bytes());
        let available = self
            .budget
            .gpu_bytes
            .saturating_sub(plan.target_bytes)
            .saturating_sub(self.resources.metrics().resident_bytes);
        if effect_bytes > available {
            return Err(Error::Budget {
                requested: effect_bytes,
                available,
            });
        }
        Ok(())
    }

    /// Commits the frame counters after the executor accepted the submit.
    fn commit_draw(&mut self, draw: Result<FrameMetrics>) -> Result<FrameMetrics> {
        let mut metrics = draw?;
        metrics.upload_bytes = metrics
            .upload_bytes
            .saturating_add(std::mem::take(&mut self.patched_bytes));
        self.frame = self.frame.saturating_add(1);
        self.ledger.begin_frame(self.frame);
        self.rendered_target = true;
        Ok(metrics)
    }

    pub fn draw(&mut self, handle: MeshHandle, frame: &Frame) -> Result<FrameMetrics> {
        let plan = self
            .plan
            .as_ref()
            .ok_or(Error::Invalid("configure an output before drawing"))?;
        self.check_effects(plan, frame)?;
        let resident = self
            .resources
            .get(handle, self.frame)
            .ok_or(Error::Invalid("stale workload handle"))?;
        // A broken or over-budget bake degrades to the dynamic path instead of
        // failing the frame.
        let fallback;
        let frame = match self.backend.upload_baked(&frame.baked) {
            Ok(()) => frame,
            Err(_) => {
                fallback = Frame {
                    baked: Arc::new(BakedLighting::default()),
                    ..frame.clone()
                };
                let _ = self.backend.upload_baked(&fallback.baked);
                &fallback
            }
        };
        let before = self.backend.extra_target_bytes();
        let draw = self.backend.draw(&*resident.native, plan, frame);
        let after = self.backend.extra_target_bytes();
        let hdr = plan.hdr;
        if before != after {
            self.ledger
                .sync_resident(GraphicsResourceFamily::Transient, plan.target_bytes + after);
        }
        let mut metrics = self.commit_draw(draw)?;
        metrics.hdr_output = hdr;
        metrics.tonemap_passes = u32::from(hdr);
        metrics.baked_pages = frame.baked.page_count();
        metrics.baked_probe_volumes = frame.baked.probe_volume_count();
        Ok(metrics)
    }

    /// Draws ordered retained packets in one target acquisition and one submit.
    ///
    /// The handles are scene first, then overlay layers. The first resident
    /// owns the target clear; the executor is responsible for drawing the rest
    /// without clearing. An executor that does not support layers rejects more
    /// than one handle with `Error::Unsupported`.
    pub fn draw_layers(&mut self, handles: &[MeshHandle], frame: &Frame) -> Result<FrameMetrics> {
        if handles.is_empty() {
            return Err(Error::Invalid("layered draw needs at least one packet"));
        }
        let plan = self
            .plan
            .as_ref()
            .ok_or(Error::Invalid("configure an output before drawing"))?;
        self.check_effects(plan, frame)?;
        // `MeshRegistry::get` takes `&mut self` so it can stamp the frame touch,
        // so several residents cannot be borrowed at once. Clone their `Rc`
        // handles first and lend stable references to the executor.
        let frame_index = self.frame;
        let mut residents = Vec::with_capacity(handles.len());
        for handle in handles {
            let resident = self
                .resources
                .get(*handle, frame_index)
                .ok_or(Error::Invalid("stale workload handle"))?;
            residents.push((Rc::clone(&resident.native), resident.scene_batches));
        }
        let layers: Vec<Layer<'_, B::Resident>> = residents
            .iter()
            .map(|(native, scene)| Layer {
                resident: &**native,
                scene: *scene,
            })
            .collect();
        let fallback;
        let frame = match self.backend.upload_baked(&frame.baked) {
            Ok(()) => frame,
            Err(_) => {
                fallback = Frame {
                    baked: Arc::new(BakedLighting::default()),
                    ..frame.clone()
                };
                let _ = self.backend.upload_baked(&fallback.baked);
                &fallback
            }
        };
        let before = self.backend.extra_target_bytes();
        let draw = self.backend.draw_layers(&layers, plan, frame);
        let after = self.backend.extra_target_bytes();
        let hdr = plan.hdr;
        if before != after {
            self.ledger
                .sync_resident(GraphicsResourceFamily::Transient, plan.target_bytes + after);
        }
        let mut metrics = self.commit_draw(draw)?;
        metrics.hdr_output = hdr;
        metrics.tonemap_passes = u32::from(hdr);
        metrics.baked_pages = frame.baked.page_count();
        metrics.baked_probe_volumes = frame.baked.probe_volume_count();
        Ok(metrics)
    }

    /// Removes quality effects the product frame may omit. The metrics keep the
    /// reason so a frame never pretends the effect ran.
    fn apply_product_effects(&self, plan: &FramePlan, frame: &mut Frame) -> ProductEffects {
        let available = self
            .budget
            .gpu_bytes
            .saturating_sub(plan.target_bytes)
            .saturating_sub(self.resources.metrics().resident_bytes);
        let side = frame.shadow_map.map_or(SHADOW_MAP_SIDE, |(side, _)| side);
        let requested = frame.shadow.is_some();
        let unsupported = requested && (!self.supports_shadows() || side > self.info().max_texture);
        let denied = requested && !unsupported && shadow_map_bytes(side) > available;
        if unsupported || denied {
            frame.shadow = None;
        }
        let wants_cascade = frame.shadow.is_some_and(|s| s.sampling[1] > 1.);
        let cascade_denied = wants_cascade && (!self.backend.supports_near_cascade()
            || side * 2 > self.info().max_texture || shadow_map_bytes(side)*2 > available);
        if cascade_denied {
            if let Some(s) = &mut frame.shadow { s.sampling[1..].fill(0.); }
        }
        let resident_shadow_bytes = if wants_cascade && !cascade_denied {
            shadow_map_bytes(side)*2
        } else if frame.shadow.is_some() {
            shadow_map_bytes(side)
        } else {
            0
        };
        if frame.scene_filter
            && (!self.supports_scene_filter()
                || (!plan.hdr && filter_bytes(plan.extent) > available.saturating_sub(resident_shadow_bytes)))
        {
            frame.scene_filter = false;
        }
        let filter_resident = if frame.scene_filter && !plan.hdr {
            filter_bytes(plan.extent)
        } else {
            0
        };
        let baked_degraded = frame.baked.resident_bytes()
            > available.saturating_sub(resident_shadow_bytes.saturating_add(filter_resident));
        if baked_degraded {
            // A bake that does not fit degrades to the ambient/dynamic path
            // instead of failing the frame or evicting shadow quality.
            frame.baked = Arc::new(BakedLighting::default());
        }
        let local_requested = frame.local_shadows.is_some();
        let local_unsupported = local_requested && !self.backend.supports_local_shadows();
        let local_bytes =
            crate::device::local_shadow_atlas_bytes(crate::device::LOCAL_SHADOW_ATLAS_SIDE);
        let local_denied = local_requested
            && !local_unsupported
            && local_bytes
                > available.saturating_sub(
                    resident_shadow_bytes
                        .saturating_add(filter_resident)
                        .saturating_add(if baked_degraded {
                            0
                        } else {
                            frame.baked.resident_bytes()
                        }),
                );
        if local_unsupported || local_denied {
            // Local shadows are an optional quality effect. The scene keeps
            // dynamic local lighting and the atlas bindings stay on their
            // documented one-texel dummy path.
            frame.local_shadows = None;
            frame.local_shadow_records[0] = [0.; 4];
        }
        // Temporal history is last in priority. Never evict baked lighting,
        // textures or shadow maps to accommodate this optional pass.
        let history = temporal_bytes(plan.extent);
        let occupied = resident_shadow_bytes + filter_resident + frame.baked.resident_bytes()
            + if frame.local_shadows.is_some() { local_bytes } else { 0 };
        let temporal_denied = frame.temporal && (!plan.hdr || !self.backend.supports_temporal()
            || history > (64 << 20) || history > available.saturating_sub(occupied));
        frame.temporal &= !temporal_denied;
        let screen_lighting_denied = frame.screen_lighting.enabled()
            && (!plan.hdr || !self.backend.supports_temporal());
        if screen_lighting_denied {
            frame.screen_lighting = ScreenLighting::default();
        }
        ProductEffects {
            screen_lighting_denied,
            temporal_denied,
            cascade_denied,
            side,
            resident_shadow_bytes,
            unsupported,
            denied,
            baked_degraded,
            local_shadow_bytes: if frame.local_shadows.is_some() {
                local_bytes
            } else {
                0
            },
            local_unsupported,
            local_denied,
        }
    }

    /// A product frame may omit a quality effect while still presenting its scene.
    pub(crate) fn draw_product(
        &mut self,
        handle: MeshHandle,
        mut frame: Frame,
    ) -> Result<FrameMetrics> {
        let plan = self
            .plan
            .as_ref()
            .ok_or(Error::Invalid("configure an output before drawing"))?;
        let effects = self.apply_product_effects(plan, &mut frame);
        let mut metrics = self.draw(handle, &frame)?;
        metrics.temporal_denied = effects.temporal_denied;
        metrics.screen_lighting_denied = effects.screen_lighting_denied;
        metrics.cascade_denied = effects.cascade_denied;
        metrics.shadow_resolution = if effects.resident_shadow_bytes == 0 {
            0
        } else {
            effects.side
        };
        metrics.shadow_resident_bytes = effects.resident_shadow_bytes;
        metrics.shadows_unsupported = effects.unsupported;
        metrics.shadow_budget_denied = effects.denied;
        metrics.baked_lighting_degraded = effects.baked_degraded;
        metrics.local_shadow_resident_bytes = effects.local_shadow_bytes;
        metrics.local_shadows_unsupported = effects.local_unsupported;
        metrics.local_shadows_budget_denied = effects.local_denied;
        metrics.local_shadow_tiles = frame.local_shadows.map_or(0, |local| {
            local
                .count
                .min(crate::device::LOCAL_SHADOW_MAX_LIGHTS as u32)
        });
        Ok(metrics)
    }

    /// Layered product draw. The first packet's clear becomes the single target
    /// clear; every other packet overlays it without clearing.
    pub(crate) fn draw_product_layers(
        &mut self,
        handles: &[MeshHandle],
        mut frame: Frame,
    ) -> Result<FrameMetrics> {
        let frame_index = self.frame;
        let has_scene = handles.iter().any(|handle| {
            self.resources
                .get(*handle, frame_index)
                .is_some_and(|resident| resident.scene_batches)
        });
        if !has_scene {
            // Nothing to depth-test, shadow or spatially filter: a UI-only
            // composition keeps the clear and paints the overlays.
            frame.shadow = None;
            frame.local_shadows = None;
            frame.local_shadow_records[0] = [0.; 4];
            frame.scene_filter = false;
        }
        let plan = self
            .plan
            .as_ref()
            .ok_or(Error::Invalid("configure an output before drawing"))?;
        let effects = self.apply_product_effects(plan, &mut frame);
        let mut metrics = self.draw_layers(handles, &frame)?;
        metrics.temporal_denied = effects.temporal_denied;
        metrics.screen_lighting_denied = effects.screen_lighting_denied;
        metrics.cascade_denied = effects.cascade_denied;
        metrics.shadow_resolution = if effects.resident_shadow_bytes == 0 {
            0
        } else {
            effects.side
        };
        metrics.shadow_resident_bytes = effects.resident_shadow_bytes;
        metrics.shadows_unsupported = effects.unsupported;
        metrics.shadow_budget_denied = effects.denied;
        metrics.baked_lighting_degraded = effects.baked_degraded;
        metrics.local_shadow_resident_bytes = effects.local_shadow_bytes;
        metrics.local_shadows_unsupported = effects.local_unsupported;
        metrics.local_shadows_budget_denied = effects.local_denied;
        metrics.local_shadow_tiles = frame.local_shadows.map_or(0, |local| {
            local
                .count
                .min(crate::device::LOCAL_SHADOW_MAX_LIGHTS as u32)
        });
        Ok(metrics)
    }

    pub fn wait(&mut self) -> Result<()> {
        self.backend.wait()
    }

    pub fn capture(&mut self) -> Result<Vec<u8>> {
        if !self
            .plan
            .as_ref()
            .is_some_and(|plan| plan.output == Output::Capture)
            || !self.rendered_target
        {
            return Err(Error::Invalid("draw to a capture target first"));
        }
        self.backend.capture()
    }
}

pub(crate) fn temporal_bytes([w,h]: [u32;2]) -> u64 {
    // One exposure record per history bank, after all RGBM/depth pairs.
    (u64::from(w) * u64::from(h)).saturating_mul(16).saturating_add(16)
}

pub(crate) fn filter_bytes([width, height]: [u32; 2]) -> u64 {
    (u64::from(width) * u64::from(height)).saturating_mul(4)
}

impl<B: Backend> Drop for Device<B> {
    fn drop(&mut self) {
        let _ = self.backend.wait();
    }
}

#[cfg(test)]
mod tests;
