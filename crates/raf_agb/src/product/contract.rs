use std::ops::Range;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

use crate::{Error, Frame, Instance, Result, Texture, TextureUpdate, Vertex};

use super::baked::BakedLighting;

pub use crate::device::{LOCAL_LIGHT_STRIDE, LOCAL_LIGHT_VECS, MAX_LOCAL_LIGHTS};

/// Hard bound for clustered candidate records bound to the scene shader.
pub const MAX_CLUSTER_LIGHTS: usize = 112;
/// Hard bound for any supported cluster grid.
pub const MAX_CLUSTER_CELLS: usize = 13_824;
/// Hard bound for clustered lights assigned to one cell.
pub const MAX_CLUSTER_LIGHTS_PER_CELL: usize = 12;
/// Vec4 words per clustered light record, matching the hero light layout.
pub const CLUSTER_LIGHT_VECS: usize = 4;
/// Fixed index value for an unused slot in [`ClusterLights::indices`].
pub const CLUSTER_INDEX_SENTINEL: u32 = u32::MAX;

/// GPU-facing description of the cluster grid that produced the tables.
///
/// The grid is camera aligned: `tiles` are screen tiles in `x`/`y` and `z` is
/// the number of view-depth slices. Slices are logarithmic in view depth, so
/// [`Self::inv_log_ratio`] is `1 / ln(far / near)`; the shader and the CPU
/// builder share that normalization, which keeps both paths on one cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClusterGridUniform {
    /// `[tiles_x, tiles_y, slices]`.
    pub tiles: [u32; 3],
    pub near: f32,
    pub far: f32,
    /// `1 / ln(far / near)`.
    pub inv_log_ratio: f32,
    pub max_per_cluster: u32,
    pub cluster_count: u32,
}

impl ClusterGridUniform {
    /// The two 16-byte rows stored in the frame uniform.
    pub fn rows(self) -> ([f32; 4], [f32; 4]) {
        (
            [
                self.tiles[0] as f32,
                self.tiles[1] as f32,
                self.tiles[2] as f32,
                self.near,
            ],
            [
                self.far,
                self.inv_log_ratio,
                self.max_per_cluster as f32,
                self.cluster_count as f32,
            ],
        )
    }

    /// Largest payload a grid can describe under the contract bounds.
    pub fn validate(self) -> Result<()> {
        let [tiles_x, tiles_y, slices] = self.tiles;
        let cells = (tiles_x as usize)
            .checked_mul(tiles_y as usize)
            .and_then(|cells| cells.checked_mul(slices as usize));
        if tiles_x == 0
            || tiles_y == 0
            || slices == 0
            || self.cluster_count == 0
            || self.cluster_count as usize > MAX_CLUSTER_CELLS
            || cells != Some(self.cluster_count as usize)
        {
            return Err(Error::Invalid("invalid cluster grid"));
        }
        if self.max_per_cluster == 0 || self.max_per_cluster as usize > MAX_CLUSTER_LIGHTS_PER_CELL
        {
            return Err(Error::Invalid("invalid cluster light bound"));
        }
        if !self.near.is_finite()
            || self.near <= 0.
            || !self.far.is_finite()
            || self.far <= self.near
            || !self.inv_log_ratio.is_finite()
            || self.inv_log_ratio <= 0.
        {
            return Err(Error::Invalid("invalid cluster depth range"));
        }
        Ok(())
    }
}

/// Clustered local light tables bound read-only to the scene shader.
///
/// The tables are per-frame data and never part of the retained packet. A
/// payload without a grid keeps `cluster_count = 0`; every executor binds
/// one-element dummy storage so the shader never reads an unbound resource.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClusterLights {
    /// Flattened records, four vec4 each: `[position.xyz, range]`,
    /// `[color.rgb, intensity]`, `[direction.xyz, kind]` and
    /// `[inner_cos, outer_cos, falloff, 0]`.
    pub lights: Vec<[[f32; 4]; CLUSTER_LIGHT_VECS]>,
    /// One entry per cluster, in `0..=max_per_cluster`.
    pub counts: Vec<u32>,
    /// Fixed stride `max_per_cluster`; unused slots hold
    /// [`CLUSTER_INDEX_SENTINEL`].
    pub indices: Vec<u32>,
    /// Grid description; `None` disables clustered lighting for the frame.
    pub grid: Option<ClusterGridUniform>,
}

impl ClusterLights {
    /// Uniform rows `[tiles_x, tiles_y, slices, near]` and
    /// `[far, inv_log_ratio, max_per_cluster, cluster_count]`.
    pub fn grid_rows(&self) -> ([f32; 4], [f32; 4]) {
        self.grid
            .map_or(([0.; 4], [0.; 4]), ClusterGridUniform::rows)
    }

    pub fn cluster_count(&self) -> u32 {
        self.grid.map_or(0, |grid| grid.cluster_count)
    }

    pub fn light_bytes(&self) -> &[u8] {
        bytemuck::cast_slice(self.lights.as_slice())
    }

    pub fn count_bytes(&self) -> &[u8] {
        bytemuck::cast_slice(self.counts.as_slice())
    }

    pub fn index_bytes(&self) -> &[u8] {
        bytemuck::cast_slice(self.indices.as_slice())
    }

    /// Rejects payloads a backend or the shader could not address safely.
    pub fn validate(&self) -> Result<()> {
        let Some(grid) = self.grid else {
            if self.lights.is_empty() && self.counts.is_empty() && self.indices.is_empty() {
                return Ok(());
            }
            return Err(Error::Invalid("clustered lights without a grid"));
        };
        grid.validate()?;
        let cells = grid.cluster_count as usize;
        let max = grid.max_per_cluster as usize;
        if self.lights.len() > MAX_CLUSTER_LIGHTS {
            return Err(Error::Invalid("cluster light table exceeds the bound"));
        }
        if self.counts.len() != cells || self.indices.len() != cells * max {
            return Err(Error::Invalid("cluster tables do not match the grid"));
        }
        for record in &self.lights {
            // Clustered spot lights keep the authored cosine sign: a cone wider
            // than 90 degrees is valid authoring and the shader handles it.
            validate_light_record(record, -1., 1.)?;
        }
        for (cell, count) in self.counts.iter().enumerate() {
            let count = *count as usize;
            if count > max {
                return Err(Error::Invalid("cluster count exceeds the per-cell bound"));
            }
            let stride = cell * max;
            for slot in 0..max {
                let index = self.indices[stride + slot];
                if slot < count {
                    if index as usize >= self.lights.len() {
                        return Err(Error::Invalid("cluster index outside the light table"));
                    }
                } else if index != CLUSTER_INDEX_SENTINEL {
                    return Err(Error::Invalid("cluster slot is not sentinel padded"));
                }
            }
        }
        Ok(())
    }
}

/// Texture slots carried by one prepared material.
///
/// Order is fixed so the CPU recovery path, the scene shader and every native
/// executor agree without per-API reinterpretation: base color, normal,
/// metallic-roughness, emissive, occlusion.
pub const MATERIAL_TEXTURE_SLOTS: usize = 5;
/// Fresh shader bindings reserved for the bounded terrain layer path.
///
/// Bindings 0..=10 carry the material and cluster tables and 11..=20 the baked
/// lighting pages. Terrain layers therefore start at 21 and never renumber an
/// existing resource. The four layer textures share the scene color sampler.
pub const TERRAIN_LAYER_BINDING_BASE: u32 = 21;
/// Number of base-color layer textures a single packet can bind.
pub const TERRAIN_LAYER_TEXTURE_SLOTS: usize = 4;
/// Hard bound on the prepared per-packet material parameter table.
///
/// One slot is reserved for the legacy/no-material entry, so authored
/// materials start at index 1. The table is a small uniform buffer, therefore
/// the bound is deliberately conservative instead of unbounded.
pub const MAX_PACKET_MATERIALS: usize = 256;

/// Mesh positions and normals are in object space. Texture UVs start at top left.
/// Vertex colors are linear. Material and texture indices belong to the packet.
#[derive(Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

/// Hard bound on the fixed mesh slot table retained by one packet.
///
/// Terrain streaming uses these slots to replace vertices and indices in place
/// instead of rebuilding the packet. The bound keeps contiguous stream ranges
/// and backend patch bookkeeping small enough for every executor.
pub const MAX_PACKET_MESH_SLOTS: usize = 256;

/// Fixed-capacity geometry slot retained across packet revisions.
///
/// The encoder reserves `capacity_vertices` and `capacity_indices` in the
/// native streams and draws the full index capacity. Updates write the used
/// prefix and pad the remainder with degenerate triangles (`0, 0, 0`), which
/// keeps the draw count stable without rebuilding the retained packet.
#[derive(Clone, Debug, Default)]
pub struct MeshSlot {
    /// Stable source identity (for example terrain node plus chunk coordinate).
    pub key: u64,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub capacity_vertices: u32,
    pub capacity_indices: u32,
}

/// Prepared stream ranges for one retained mesh slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshSlotSpan {
    pub key: u64,
    pub vertices: Range<u32>,
    pub indices: Range<u32>,
}

/// Alpha handling declared by a material.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub enum MaterialAlphaMode {
    /// Alpha is ignored; the surface is opaque.
    #[default]
    Opaque,
    /// Fragments below the cutoff are discarded, the rest is opaque.
    Mask,
    /// Straight-alpha blended and sorted after opaque geometry.
    Blend,
}

impl MaterialAlphaMode {
    pub const fn code(self) -> u32 {
        match self {
            Self::Opaque => 0,
            Self::Mask => 1,
            Self::Blend => 2,
        }
    }
}

/// Textures bound together for one batch.
///
/// Indices address [`crate::Workload::textures`] and include the implicit white
/// fallback, so a missing slot is represented by an index instead of an API
/// null descriptor. Native executors bind the five slots as one table.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub struct TextureGroup {
    pub textures: [u32; MATERIAL_TEXTURE_SLOTS],
}

/// Per-material scalars uploaded to the scene shader.
///
/// Kept as plain 16-byte rows so the same bytes can become a WGSL uniform
/// array, a Direct3D constant buffer, a Vulkan uniform buffer or a Metal
/// fragment buffer without reinterpretation.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Serialize, Deserialize, Zeroable)]
pub struct MaterialParameters {
    /// `[metallic, roughness, normal_scale, occlusion_strength]`.
    pub factors: [f32; 4],
    /// `[tiling_u, tiling_v, alpha_cutoff, alpha_mode]`.
    pub params: [f32; 4],
    /// Linear emissive RGB in `emissive.xyz`. `emissive.w` carries the packed
    /// texture-presence mask (bits in the same order as
    /// [`MATERIAL_TEXTURE_SLOTS`]) so the shader can skip sampling an absent
    /// slot instead of inventing a wrong flat default. Bit 8
    /// ([`TERRAIN_LAYER_MATERIAL_FLAG`]) selects the bounded terrain layer
    /// albedo path instead of the ordinary material textures.
    pub emissive: [f32; 4],
    /// Per-layer world-space UV tiling for the four terrain layer textures.
    ///
    /// `[t0, t1, t2, t3]`; zero means the channel is unused. The shader divides
    /// the vertex UV (world meters for terrain) by the channel tiling, which is
    /// what keeps one material row per terrain node instead of one mesh
    /// variant per layer set.
    pub terrain: [f32; 4],
}

/// Bit 8 of `MaterialParameters::emissive.w`: the material albedo comes from
/// the packet's four fixed terrain layer textures, weighted by the vertex
/// layer attribute. Bits 0..=4 keep the ordinary texture-presence mask.
pub const TERRAIN_LAYER_MATERIAL_FLAG: u32 = 1 << 8;

impl Default for MaterialParameters {
    fn default() -> Self {
        Self {
            factors: [0., 0.5, 1., 1.],
            params: [1., 1., 0.5, MaterialAlphaMode::Opaque.code() as f32],
            emissive: [0.; 4],
            terrain: [0.; 4],
        }
    }
}

impl MaterialParameters {
    pub fn from_material(material: &Material) -> Self {
        let mut flags = 0u32;
        for (slot, texture) in material.texture_slots().into_iter().enumerate() {
            if texture.is_some() {
                flags |= 1u32 << slot;
            }
        }
        // High bits in the exact integer payload keep the 64-byte row and
        // the old texture and terrain flags. Zero means the legacy F0.
        if material.reflectance != 0.04 {
            flags |= (1 + (material.reflectance.clamp(0., 1.) * 1000.).round() as u32) << 9;
        }
        if material.terrain_layers {
            flags |= TERRAIN_LAYER_MATERIAL_FLAG;
        }
        Self {
            factors: [
                material.metallic,
                material.roughness,
                material.normal_scale,
                material.occlusion_strength,
            ],
            params: [
                material.tiling[0],
                material.tiling[1],
                material.alpha_cutoff,
                material.alpha_mode.code() as f32,
            ],
            emissive: [
                material.emissive[0],
                material.emissive[1],
                material.emissive[2],
                flags as f32,
            ],
            terrain: material.terrain_tiling,
        }
    }

    /// Validate the bounded scalar ranges the shader and CPU path assume.
    pub fn validate(&self) -> Result<()> {
        let [metallic, roughness, normal_scale, occlusion] = self.factors;
        let [tiling_u, tiling_v, cutoff, alpha_mode] = self.params;
        let emissive = self.emissive;
        if !metallic.is_finite()
            || !(0. ..=1.).contains(&metallic)
            || !roughness.is_finite()
            || !(0. ..=1.).contains(&roughness)
            || !normal_scale.is_finite()
            || normal_scale.abs() > 100.
            || !occlusion.is_finite()
            || !(0. ..=1.).contains(&occlusion)
            || !tiling_u.is_finite()
            || tiling_u <= 0.
            || tiling_u > 128.
            || !tiling_v.is_finite()
            || tiling_v <= 0.
            || tiling_v > 128.
            || !cutoff.is_finite()
            || !(0. ..=1.).contains(&cutoff)
            || !(0. ..=2.).contains(&alpha_mode)
        {
            return Err(Error::Invalid("invalid material parameters"));
        }
        if emissive[..3]
            .iter()
            .any(|value| !value.is_finite() || !(0. ..=16.).contains(value))
            || !emissive[3].is_finite()
            || !(0. ..=513023.).contains(&emissive[3]) || emissive[3].fract() != 0.
        {
            return Err(Error::Invalid("invalid material emissive"));
        }
        // The terrain row is only layer tiling when the terrain flag is set.
        // Otherwise scene materials reuse it as the packed highlight term:
        // color xyz in 0..1 and a bit-packed word in w whose float bits may
        // fall outside any numeric range, so it is not range-checked here.
        let terrain_flag = emissive[3] as u32 & TERRAIN_LAYER_MATERIAL_FLAG != 0;
        if terrain_flag {
            if self
                .terrain
                .iter()
                .any(|value| !value.is_finite() || *value < 0. || *value > 512.)
            {
                return Err(Error::Invalid("invalid terrain layer tiling"));
            }
        } else if self.terrain[..3]
            .iter()
            .any(|value| !value.is_finite() || !(0. ..=1.).contains(value))
        {
            return Err(Error::Invalid("invalid highlight color"));
        }
        Ok(())
    }
}

/// Portable material description consumed by the encoder.
///
/// `texture` remains the base-color slot for backward compatibility. The four
/// optional channels are independent; a missing slot resolves to the packet's
/// white texture. Scalar factors are always authoritative and the packed
/// metallic-roughness texture multiplies them (glTF layout: G roughness,
/// B metallic).
#[derive(Clone, Copy, Debug)]
pub struct Material {
    pub texture: Option<u32>,
    pub normal_texture: Option<u32>,
    pub metallic_roughness_texture: Option<u32>,
    pub emissive_texture: Option<u32>,
    pub occlusion_texture: Option<u32>,
    pub tint: [f32; 4],
    pub reflectance: f32,
    pub metallic: f32,
    pub roughness: f32,
    pub normal_scale: f32,
    pub emissive: [f32; 3],
    pub occlusion_strength: f32,
    pub alpha_mode: MaterialAlphaMode,
    pub alpha_cutoff: f32,
    pub double_sided: bool,
    pub tiling: [f32; 2],
    /// True when the material came from an authored Material v2 asset.
    ///
    /// Legacy scene draws keep the previous color/texture shader path even
    /// though they still travel through this struct; the encoder maps them to
    /// the reserved zero material row instead of activating material shading.
    pub authored: bool,
    /// Selects the bounded terrain layer albedo path. The four layer textures
    /// come from the packet's fixed layer set, and `terrain_tiling` supplies
    /// the per-layer repeat.
    pub terrain_layers: bool,
    /// Per-layer terrain UV tiling, in `[t0, t1, t2, t3]` order.
    pub terrain_tiling: [f32; 4],
}

impl Default for Material {
    fn default() -> Self {
        Self {
            texture: None,
            normal_texture: None,
            metallic_roughness_texture: None,
            emissive_texture: None,
            occlusion_texture: None,
            tint: [1.; 4],
            reflectance: 0.04,
            metallic: 0.,
            roughness: 0.5,
            normal_scale: 1.,
            emissive: [0.; 3],
            occlusion_strength: 1.,
            alpha_mode: MaterialAlphaMode::Opaque,
            alpha_cutoff: 0.5,
            double_sided: false,
            tiling: [1., 1.],
            authored: false,
            terrain_layers: false,
            terrain_tiling: [0.; 4],
        }
    }
}

impl Material {
    /// Texture indices in [`MATERIAL_TEXTURE_SLOTS`] order.
    pub fn texture_slots(&self) -> [Option<u32>; MATERIAL_TEXTURE_SLOTS] {
        [
            self.texture,
            self.normal_texture,
            self.metallic_roughness_texture,
            self.emissive_texture,
            self.occlusion_texture,
        ]
    }

    pub fn parameters(&self) -> MaterialParameters {
        MaterialParameters::from_material(self)
    }

    pub fn validate(&self) -> Result<()> {
        if !self
            .tint
            .into_iter()
            .all(|value| (0. ..=1.).contains(&value))
        {
            return Err(Error::Invalid("material tint must be normalized"));
        }
        if self
            .emissive
            .into_iter()
            .any(|value| !(0. ..=1.).contains(&value))
        {
            return Err(Error::Invalid("material emissive must be normalized"));
        }
        self.parameters().validate()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topology {
    TriangleList,
    LineList,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    Opaque,
    StraightAlpha,
    PremultipliedAlpha,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    Disabled,
    ReadWrite,
    ReadOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cull {
    None,
    Front,
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pipeline {
    pub topology: Topology,
    pub blend: Blend,
    pub depth: Depth,
    pub cull: Cull,
    pub lit: bool,
}

impl Pipeline {
    /// Opaque, depth-tested, one-sided scene geometry.
    pub const SCENE: Self = Self {
        topology: Topology::TriangleList,
        blend: Blend::StraightAlpha,
        depth: Depth::ReadWrite,
        cull: Cull::Back,
        lit: false,
    };
    /// Opaque, depth-tested scene geometry accepted for both windings.
    pub const SCENE_TWO_SIDED: Self = Self {
        cull: Cull::None,
        ..Self::SCENE
    };
    pub const LIT: Self = Self {
        lit: true,
        ..Self::SCENE
    };
    pub const LIT_TWO_SIDED: Self = Self {
        lit: true,
        ..Self::SCENE_TWO_SIDED
    };
    /// Clip-space or depth-disabled paint, always visible from both windings.
    pub const OVERLAY: Self = Self {
        depth: Depth::Disabled,
        cull: Cull::None,
        ..Self::SCENE
    };
    /// Camera-facing particle billboards: alpha, depth-tested against the
    /// scene but never writing depth, and never culled.
    pub const PARTICLE: Self = Self {
        blend: Blend::StraightAlpha,
        depth: Depth::ReadOnly,
        cull: Cull::None,
        ..Self::SCENE
    };
}

#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub start: [f32; 3],
    pub end: [f32; 3],
    pub rgba: [f32; 4],
    pub width_px: f32,
    pub no_depth_test: bool,
    pub depth_bias: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Grid {
    pub y: f32,
    pub spacing: f32,
    pub no_depth_test: bool,
}

/// A top-left normalized rectangle [x, y, width, height] in the full target.
/// Clipping to another rectangle with the same coordinate system preserves UVs.
#[derive(Clone, Copy, Debug)]
pub struct PaintQuad {
    pub rect: [f32; 4],
    pub clip: [f32; 4],
    pub uv_rect: [f32; 4],
    pub color: [f32; 4],
}

#[derive(Clone, Copy, Debug)]
pub struct PaintStroke {
    pub start: [f32; 2],
    pub end: [f32; 2],
    /// Stroke width expressed separately in normalized horizontal and vertical units.
    pub width: [f32; 2],
    pub clip: [f32; 4],
    pub color: [f32; 4],
}

#[derive(Clone, Copy, Debug)]
pub enum Paint {
    Solid(PaintQuad),
    Stroke(PaintStroke),
    /// Tint a pre-rasterized RGBA coverage atlas using the quad color.
    Text {
        quad: PaintQuad,
        atlas: u32,
    },
    Image {
        quad: PaintQuad,
        texture: u32,
    },
    /// A visible effect that requires a capability beyond flat RGBA paint.
    Effect(crate::product::Feature),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CadLayer {
    Schematic,
    PcbTopCopper,
    PcbBottomCopper,
    PcbSilkscreen,
    Airwire,
    Overlay,
    Drc,
}

impl CadLayer {
    pub const ALL: [Self; 7] = [
        Self::Schematic,
        Self::PcbTopCopper,
        Self::PcbBottomCopper,
        Self::PcbSilkscreen,
        Self::Airwire,
        Self::Overlay,
        Self::Drc,
    ];
}

pub enum Command {
    Clear([f32; 4]),
    SetPipeline(Pipeline),
    SetShadowReceiver(bool),
    DrawMesh {
        mesh: u32,
        material: u32,
        instance: Instance,
    },
    DrawMeshBatch {
        mesh: u32,
        material: u32,
        instances: Vec<Instance>,
    },
    /// Draws one fixed [`MeshSlot`] with a single instance. Geometry can be
    /// replaced through `ProductDevice::patch_frame_meshes` without rebuilding
    /// the retained packet.
    DrawMeshSlot {
        slot: u32,
        material: u32,
        instance: Instance,
    },
    /// A shadow caster sharing the visible slot's patchable geometry.
    DrawShadowSlot {
        slot: u32,
        material: u32,
        instance: Instance,
        local: bool,
    },
    DrawShadowBatch {
        mesh: u32,
        material: u32,
        instances: Vec<Instance>,
    },
    DrawLine(Line),
    DrawLineBatch(Vec<Line>),
    /// Positions are clip-space, and consume z in [0, 1].
    DrawScreenTriangleBatch {
        vertices: Vec<Vertex>,
        material: u32,
    },
    DrawGrid(Grid),
    /// One bounded local spot-light shadow caster batch. Batches are drawn
    /// under the matching slot's light matrix into that slot of the fixed
    /// 4 x 4 atlas; the selection itself is frame state.
    DrawLocalShadowBatch {
        mesh: u32,
        material: u32,
        instances: Vec<Instance>,
    },
    /// The camera-relative sky is drawn before the first scene primitive.
    DrawSky(SkyBackdrop),
    /// A fullscreen clip-space background that stays inside the scene viewport.
    /// It must precede retained UI paint.
    SceneBackground([f32; 4]),
    Paint(Paint),
    StyledPaint {
        paint: Paint,
        style: Box<super::PaintStyle>,
    },
    /// The domain supplies the paint order and keeps picking and editing.
    Cad {
        layer: CadLayer,
        paint: Paint,
    },
    CadStyled {
        layer: CadLayer,
        paint: Paint,
        style: Box<super::PaintStyle>,
    },
    CadTriangles {
        layer: CadLayer,
        vertices: Vec<Vertex>,
        material: u32,
    },
}

/// Owned inputs for a retained revision. No serialization or backend handles
/// are needed to prepare this data. The caller may drop it after submission.
#[derive(Default)]
pub struct ProductPacket {
    pub meshes: Vec<Mesh>,
    /// Fixed geometry slots addressed by [`Command::DrawMeshSlot`].
    pub mesh_slots: Vec<MeshSlot>,
    pub materials: Vec<Material>,
    pub textures: Vec<Texture>,
    /// Stable per-texture identity used by executors to reuse a GPU image
    /// across packet replacements. Zero (or a missing entry) falls back to a
    /// content hash.
    pub texture_ids: Vec<u64>,
    /// Rectangular content refreshes for textures whose GPU image is retained.
    pub texture_updates: Vec<TextureUpdate>,
    /// Fixed four-slot base-color set for the bounded terrain layer path.
    /// `None` binds the implicit white texture to every layer slot.
    pub terrain_layers: Option<[u32; 4]>,
    pub commands: Vec<Command>,
}

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub view_projection: Mat4,
    pub world_position: Vec3,
}

impl Camera {
    pub fn from_view_projection(view: Mat4, projection: Mat4, world_position: Vec3) -> Self {
        Self {
            view_projection: projection * view,
            world_position,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DirectionalLight {
    pub toward_light: Vec3,
    pub color: [f32; 3],
}

#[derive(Clone, Copy, Debug)]
pub struct ShadowUniforms {
    pub light_view_projection: Mat4,
    pub bias: f32,
    pub resolution: u32,
    pub depth_key: u64,
    pub distance: f32,
    pub strength: f32,
    pub filter_taps: u32,
    pub slope_bias_per_texel: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Environment {
    /// Neutral ambient lighting fraction in [0, 1].
    pub ambient: f32,
    pub ambient_tint: [f32; 3],
    pub exposure_ev: f32,
    pub authored: bool,
    pub improved: bool,
    pub color_grade: [f32; 2],
    pub toon_steps: f32,
    pub toon_softness: f32,
    /// Optional environment map in the prepared packet's texture table.
    pub radiance_map: Option<u32>,
}

#[derive(Clone, Copy, Debug)]
pub struct SkyBackdrop {
    pub zenith: [f32; 4],
    pub horizon: [f32; 4],
    pub ground: [f32; 4],
    pub haze: f32,
    pub cloud_cover: f32,
    /// Optional equirectangular texture, indexed within the packet.
    pub texture: Option<u32>,
    /// A cosine of one disables the solar disk.
    pub sun_disk_cos: f32,
    pub halo: f32,
    pub halo_cos: f32,
    pub stars_density: f32,
    pub stars_intensity: f32,
    pub moon_direction: [f32; 3],
    pub moon_radiance: [f32; 3],
    pub moon_cos: f32,
}

#[derive(Clone, Debug)]
pub struct FrameUniforms {
    pub camera: Camera,
    pub light: DirectionalLight,
    pub environment: Environment,
    /// Local point/spot lights, four `vec4`s per light:
    /// `[position.xyz, range]`, `[color.rgb, intensity]`,
    /// `[direction.xyz, kind]` and `[inner_cos, outer_cos, falloff, 0]`.
    /// `kind` is 0 for point and 1 for spot. Up to [`MAX_LOCAL_LIGHTS`] are
    /// active; the rest stay zero. Spot directions must be non-zero and are
    /// normalized by the shader. Spot cosines must be in `0..=1`, with
    /// `inner_cos >= outer_cos`.
    pub entity_lights: [[f32; 4]; LOCAL_LIGHT_VECS],
    /// `x` is the number of active entries in `entity_lights`; `y` carries
    /// monotonic frame time in seconds for pulse-driven shader terms;
    /// `zw` stay zero.
    pub entity_light_counts: [f32; 4],
    /// Clustered local lights bound read-only to the scene shader. Shared so a
    /// per-frame uniform copy never duplicates the candidate tables.
    pub clusters: Arc<ClusterLights>,
    /// Fixed-slot baked lightmaps and probes. The default empty payload keeps
    /// the dynamic-only path.
    pub baked: Arc<BakedLighting>,
    pub shadows: Option<ShadowUniforms>,
    /// Fixed local-shadow record table: header plus four 8-vec4 records. The
    /// header count gates every fetch; an inactive frame keeps it zero.
    pub local_shadows: [[f32; 4]; crate::device::LOCAL_SHADOW_RECORD_VECS],
    /// Renderer-computed atlas content identity (light matrices plus caster
    /// transforms). Executors skip the atlas pass while it is unchanged.
    pub local_shadow_key: u64,
    pub scene_filter: bool,
    pub temporal: bool,
    pub auto_exposure: bool,
    pub screen_lighting: crate::ScreenLighting,
    pub near_cascade: bool,
    /// Monotonic playback time for passes that consume time.
    pub time_seconds: f32,
    /// Top-left normalized `[x, y, width, height]` of the scene canvas inside
    /// the full target. RafUI paint and CAD overlays ignore it and always draw
    /// across the full target.
    pub viewport: [f32; 4],
}

impl Default for FrameUniforms {
    fn default() -> Self {
        Self {
            camera: Camera {
                view_projection: Mat4::IDENTITY,
                world_position: Vec3::ZERO,
            },
            light: DirectionalLight {
                toward_light: Vec3::Y,
                color: [1.; 3],
            },
            environment: Environment {
                ambient: 0.35,
                ambient_tint: [1.; 3],
                exposure_ev: 0.,
                authored: false,
                improved: false,
                color_grade: [0.; 2],
                toon_steps: 0.,
                toon_softness: 0.,
                radiance_map: None,
            },
            entity_lights: [[0.; 4]; LOCAL_LIGHT_VECS],
            entity_light_counts: [0.; 4],
            clusters: Arc::new(ClusterLights::default()),
            baked: Arc::new(BakedLighting::default()),
            shadows: None,
            local_shadows: [[0.; 4]; crate::device::LOCAL_SHADOW_RECORD_VECS],
            local_shadow_key: 0,
            scene_filter: false,
            temporal: false,
            auto_exposure: false,
            screen_lighting: Default::default(),
            near_cascade: false,
            time_seconds: 0.,
            viewport: [0., 0., 1., 1.],
        }
    }
}

impl FrameUniforms {
    /// Validate the bounded hero local-light table without converting the rest
    /// of the frame. Hosts use this gate before upload; [`Self::raster`] applies
    /// the same validation.
    pub fn validate_entity_lights(&self) -> Result<()> {
        validate_local_lights(&self.entity_lights, self.entity_light_counts)
    }

    pub(crate) fn raster(&self, clear: [f32; 4]) -> Result<Frame> {
        if self.environment.radiance_map.is_some() {
            return Err(Error::Unsupported("environment radiance map"));
        }
        let ambient = self.environment.ambient;
        if !self.camera.view_projection.is_finite()
            || !self.camera.world_position.is_finite()
            || !self.time_seconds.is_finite()
            || !(0. ..=1.).contains(&ambient)
            || !(-16. ..=16.).contains(&self.environment.exposure_ev)
            || !(0. ..=6.).contains(&self.environment.toon_steps)
            || !(0. ..=1.).contains(&self.environment.toon_softness)
            || self
                .environment
                .ambient_tint
                .into_iter()
                .any(|value| !value.is_finite() || value < 0.)
            || self
                .light
                .color
                .into_iter()
                .any(|v| !v.is_finite() || v < 0.)
        {
            return Err(Error::Invalid("invalid frame uniforms"));
        }
        let light = self
            .light
            .toward_light
            .try_normalize()
            .ok_or(Error::Invalid("invalid directional light"))?;
        let [r, g, b] = self.light.color;
        let [ar, ag, ab] = self.environment.ambient_tint;
        let viewport = crate::device::validate_viewport(self.viewport)?;
        self.validate_entity_lights()?;
        self.clusters.validate()?;
        let local_shadow_count = validate_local_shadow_records(&self.local_shadows)?;
        let shadow = self
            .shadows
            .map(|shadow| {
                if !shadow.light_view_projection.is_finite()
                    || !shadow.bias.is_finite()
                    || shadow.bias < 0.
                    || ![256, 512, 1024].contains(&shadow.resolution)
                    || !(2. ..=256.).contains(&shadow.distance)
                    || !(0. ..=1.).contains(&shadow.strength)
                    || ![1, 4, 9].contains(&shadow.filter_taps)
                    || !shadow.slope_bias_per_texel.is_finite()
                    || shadow.slope_bias_per_texel < 0.0
                {
                    return Err(Error::Invalid("invalid directional shadow parameters"));
                }
                Ok(crate::ShadowFrame {
                    light_view_projection: shadow.light_view_projection.to_cols_array_2d(),
                    parameters: [
                        shadow.bias,
                        shadow.distance,
                        shadow.strength,
                        shadow.filter_taps as f32,
                    ],
                    sampling: if self.near_cascade {
                        let center = shadow.light_view_projection.project_point3(self.camera.world_position);
                        let scale = 3.0;
                        let step = 2. / (shadow.resolution as f32 * scale);
                        let snapped = (center / step).round() * step;
                        [shadow.slope_bias_per_texel, scale, snapped.x, snapped.y]
                    } else {
                        [shadow.slope_bias_per_texel, 0., 0., 0.]
                    },
                })
            })
            .transpose()?;
        Ok(Frame {
            view_projection: self.camera.view_projection.to_cols_array_2d(),
            eye: self.camera.world_position.to_array(),
            clear,
            light: [light.x, light.y, light.z, ambient],
            light_color: [r, g, b, 1.],
            environment: [ar, ag, ab, self.environment.exposure_ev.exp2()],
            color_grade: self.environment.color_grade,
            lighting_style: [
                f32::from(self.environment.authored),
                f32::from(self.environment.improved),
                self.environment.toon_steps,
                self.environment.toon_softness,
            ],
            lights: self.entity_lights,
            light_counts: self.entity_light_counts,
            clusters: Arc::clone(&self.clusters),
            baked: Arc::clone(&self.baked),
            viewport,
            shadow,
            shadow_map: self
                .shadows
                .map(|shadow| (shadow.resolution, shadow.depth_key)),
            local_shadows: (local_shadow_count > 0).then(|| {
                // Prefer the renderer's caster-aware identity. Standalone
                // callers without one fall back to the record hash.
                let key = if self.local_shadow_key != 0 {
                    self.local_shadow_key
                } else {
                    self.local_shadows[1..]
                        .iter()
                        .take(
                            local_shadow_count as usize
                                * crate::device::LOCAL_SHADOW_VECS_PER_LIGHT,
                        )
                        .flat_map(|row| row.iter())
                        .fold(0xcbf29ce484222325u64, |hash, value| {
                            (hash ^ u64::from(value.to_bits())).wrapping_mul(0x100000001b3)
                        })
                };
                crate::LocalShadowFrame {
                    count: local_shadow_count,
                    content_key: key,
                }
            }),
            local_shadow_records: self.local_shadows,
            scene_filter: self.scene_filter,
            temporal: self.temporal,
            auto_exposure: self.auto_exposure,
            screen_lighting: self.screen_lighting,
        })
    }
}

/// Validates the fixed local-shadow table and returns the active slot count.
///
/// The header is authoritative: the shader never reads a record while the
/// count is zero, so an inactive frame only has to keep the header finite.
/// Active slots are fully checked because the atlas pass and the receiver both
/// consume the same matrix, cone and range values.
fn validate_local_shadow_records(
    records: &[[f32; 4]; crate::device::LOCAL_SHADOW_RECORD_VECS],
) -> Result<u32> {
    let header = records[0];
    if header.iter().any(|value| !value.is_finite()) {
        return Err(Error::Invalid("non-finite local shadow header"));
    }
    let count = header[0];
    if count < 0. || count > crate::device::LOCAL_SHADOW_MAX_LIGHTS as f32 || count.fract() != 0. {
        return Err(Error::Invalid("invalid local shadow count"));
    }
    let count = count as u32;
    if count == 0 {
        return Ok(0);
    }
    if header[1] != crate::device::LOCAL_SHADOW_ATLAS_SIDE as f32
        || header[2] != crate::device::LOCAL_SHADOW_TILE_SIDE as f32
        || header[3] != crate::device::LOCAL_SHADOW_PCF_TAPS as f32
    {
        return Err(Error::Invalid("invalid local shadow atlas header"));
    }
    for slot in 0..count as usize {
        let base = 1 + slot * crate::device::LOCAL_SHADOW_VECS_PER_LIGHT;
        let record = &records[base..base + crate::device::LOCAL_SHADOW_VECS_PER_LIGHT];
        if record.iter().flatten().any(|value| !value.is_finite()) {
            return Err(Error::Invalid("non-finite local shadow record"));
        }
        let matrix = Mat4::from_cols_array_2d(&[record[0], record[1], record[2], record[3]]);
        if !matrix.is_finite() {
            return Err(Error::Invalid("non-finite local shadow matrix"));
        }
        let [offset_u, offset_v, scale, bias] = record[4];
        if !(0. ..=0.75).contains(&offset_u)
            || !(0. ..=0.75).contains(&offset_v)
            || scale <= 0.
            || scale > 0.75
            || bias < 0.
        {
            return Err(Error::Invalid("invalid local shadow tile"));
        }
        let [position_x, position_y, position_z, range] = record[5];
        if range <= 0.05 || !Vec3::new(position_x, position_y, position_z).is_finite() {
            return Err(Error::Invalid("invalid local shadow range"));
        }
        let [direction_x, direction_y, direction_z, outer_cos] = record[6];
        if Vec3::new(direction_x, direction_y, direction_z)
            .try_normalize()
            .is_none()
            || !(-1. ..=1.).contains(&outer_cos)
        {
            return Err(Error::Invalid("invalid local shadow direction"));
        }
        let [inner_cos, enabled, _, _] = record[7];
        // Inner angle <= outer angle means inner cosine >= outer cosine.
        if !(outer_cos..=1.).contains(&inner_cos) || (enabled != 0. && enabled != 1.) {
            return Err(Error::Invalid("invalid local shadow cone"));
        }
    }
    Ok(count)
}

/// Accepts active lights only. Inactive slots may hold any finite or zero data
/// because the shader stops at `count` and never reads them.
fn validate_local_lights(lights: &[[f32; 4]; LOCAL_LIGHT_VECS], counts: [f32; 4]) -> Result<()> {
    let count = counts[0];
    if counts.iter().any(|value| !value.is_finite())
        || !(0. ..=MAX_LOCAL_LIGHTS as f32).contains(&count)
        || count.fract() != 0.
    {
        return Err(Error::Invalid("invalid local light count"));
    }
    for light in lights.chunks_exact(LOCAL_LIGHT_STRIDE).take(count as usize) {
        validate_light_record(light, 0., 1.)?;
    }
    Ok(())
}

/// One four-vec4 light record shared by the hero table and the cluster table.
///
/// `cone_min`/`cone_max` bound the spot cosines. Hero lights stay in `0..=1`;
/// clustered candidates accept authored cones wider than 90 degrees, which the
/// shader evaluates with the same `smoothstep` math.
fn validate_light_record(record: &[[f32; 4]], cone_min: f32, cone_max: f32) -> Result<()> {
    let [position, color, direction, cone] = [record[0], record[1], record[2], record[3]];
    if [position, color, direction, cone]
        .into_iter()
        .flatten()
        .any(|value| !value.is_finite())
    {
        return Err(Error::Invalid("non-finite local light"));
    }
    if position[3] <= 0. {
        return Err(Error::Invalid("invalid local light range"));
    }
    if color[..3].iter().any(|value| *value < 0.) || color[3] < 0. {
        return Err(Error::Invalid("invalid local light color or intensity"));
    }
    let kind = direction[3];
    if kind != 0. && kind != 1. {
        return Err(Error::Invalid("invalid local light kind"));
    }
    if !(cone_min..=cone_max).contains(&cone[0]) || !(cone_min..=cone_max).contains(&cone[1]) {
        return Err(Error::Invalid("invalid local light cone"));
    }
    if cone[0] < cone[1] {
        return Err(Error::Invalid(
            "local light inner cosine is outside its outer cone",
        ));
    }
    if cone[2] < 0. {
        return Err(Error::Invalid("invalid local light falloff"));
    }
    // cone.w is the local shadow slot + 1 (zero means unshadowed).
    if !(0. ..=crate::device::LOCAL_SHADOW_MAX_LIGHTS as f32).contains(&cone[3])
        || cone[3].fract() != 0.
    {
        return Err(Error::Invalid("invalid local shadow slot"));
    }
    if kind == 1. && Vec3::new(direction[0], direction[1], direction[2]).length_squared() <= 1e-12 {
        return Err(Error::Invalid("spot light direction is zero"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const POINT: [[f32; 4]; LOCAL_LIGHT_STRIDE] = [
        [1., 2., 3., 12.],
        [0.9, 0.7, 0.4, 2.5],
        [0., 0., 0., 0.],
        [0., 0., 0., 0.],
    ];
    const SPOT: [[f32; 4]; LOCAL_LIGHT_STRIDE] = [
        [-1., 3., 2., 8.],
        [0.3, 0.6, 1., 1.5],
        [0., -1., 0., 1.],
        [0.94, 0.82, 2., 0.],
    ];

    fn with_lights(lights: &[[[f32; 4]; LOCAL_LIGHT_STRIDE]], count: f32) -> FrameUniforms {
        let mut uniforms = FrameUniforms::default();
        for (index, light) in lights.iter().enumerate() {
            let start = index * LOCAL_LIGHT_STRIDE;
            uniforms.entity_lights[start..start + LOCAL_LIGHT_STRIDE].copy_from_slice(light);
        }
        uniforms.entity_light_counts = [count, 0., 0., 0.];
        uniforms
    }

    fn local_shadow_records(count: u32) -> [[f32; 4]; crate::device::LOCAL_SHADOW_RECORD_VECS] {
        let mut records = [[0.0f32; 4]; crate::device::LOCAL_SHADOW_RECORD_VECS];
        records[0] = [
            count as f32,
            crate::device::LOCAL_SHADOW_ATLAS_SIDE as f32,
            crate::device::LOCAL_SHADOW_TILE_SIDE as f32,
            crate::device::LOCAL_SHADOW_PCF_TAPS as f32,
        ];
        for slot in 0..count as usize {
            let base = 1 + slot * crate::device::LOCAL_SHADOW_VECS_PER_LIGHT;
            records[base] = [1., 0., 0., 0.];
            records[base + 1] = [0., 1., 0., 0.];
            records[base + 2] = [0., 0., 1., 0.];
            records[base + 3] = [0., 0., 0., 1.];
            records[base + 4] = [
                (slot % 2) as f32 * 0.5,
                (slot / 2) as f32 * 0.5,
                0.5,
                0.0016,
            ];
            records[base + 5] = [0., 4., 0., 12.];
            records[base + 6] = [0., -1., 0., 0.5];
            records[base + 7] = [0.86, 1., 0., 0.];
        }
        records
    }

    #[test]
    fn local_shadow_table_accepts_four_slots() {
        let uniforms = FrameUniforms {
            local_shadows: local_shadow_records(4),
            local_shadow_key: 42,
            ..Default::default()
        };
        let frame = uniforms.raster([0.; 4]).unwrap();
        let local = frame.local_shadows.expect("local shadow frame");
        assert_eq!(local.count, 4);
        assert_eq!(local.content_key, 42);
        assert_eq!(frame.local_shadow_records[0][0], 4.);
    }

    #[test]
    fn local_shadow_table_rejects_out_of_bounds_or_malformed_slots() {
        let mut five = local_shadow_records(4);
        five[0][0] = 5.;
        let mut bad_tile = local_shadow_records(1);
        bad_tile[5][2] = 2.0;
        let mut zero_direction = local_shadow_records(1);
        zero_direction[1 + 6] = [0., 0., 0., 0.5];
        let mut bad_cone = local_shadow_records(1);
        bad_cone[1 + 7][0] = 0.2;
        for records in [five, bad_tile, zero_direction, bad_cone] {
            let uniforms = FrameUniforms {
                local_shadows: records,
                ..Default::default()
            };
            assert!(matches!(uniforms.raster([0.; 4]), Err(Error::Invalid(_))));
        }
    }

    #[test]
    fn inactive_local_shadow_header_keeps_the_dynamic_path() {
        let frame = FrameUniforms::default().raster([0.; 4]).unwrap();
        assert!(frame.local_shadows.is_none());
        assert_eq!(
            frame.local_shadow_records,
            [[0.; 4]; crate::device::LOCAL_SHADOW_RECORD_VECS]
        );
    }

    #[test]
    fn default_frame_has_no_local_lights() {
        let frame = FrameUniforms::default().raster([0.; 4]).unwrap();
        assert_eq!(frame.lights, [[0.; 4]; LOCAL_LIGHT_VECS]);
        assert_eq!(frame.light_counts, [0.; 4]);

        let uniforms = frame.uniforms([320, 180]);
        assert_eq!(uniforms.lights, [[0.; 4]; LOCAL_LIGHT_VECS]);
        assert_eq!(uniforms.light_counts, [0.; 4]);
    }

    #[test]
    fn local_lights_round_trip_verbatim() {
        let uniforms = with_lights(&[POINT, SPOT], 2.);
        let frame = uniforms.raster([0.; 4]).unwrap();
        assert_eq!(frame.lights[..4], POINT);
        assert_eq!(frame.lights[4..8], SPOT);
        assert_eq!(frame.light_counts, [2., 0., 0., 0.]);

        let raster = frame.uniforms([640, 360]);
        assert_eq!(raster.lights, uniforms.entity_lights);
        assert_eq!(raster.light_counts, uniforms.entity_light_counts);
    }

    #[test]
    fn accepts_sixteen_local_lights() {
        let lights = [POINT; MAX_LOCAL_LIGHTS];
        let uniforms = with_lights(&lights, MAX_LOCAL_LIGHTS as f32);
        let frame = uniforms.raster([0.; 4]).unwrap();
        assert_eq!(frame.light_counts[0], 16.);
        assert_eq!(frame.lights.len(), 64);
    }

    #[test]
    fn rejects_seventeen_local_lights() {
        let mut uniforms = with_lights(&[POINT; MAX_LOCAL_LIGHTS], 16.);
        uniforms.entity_light_counts[0] = 17.;
        assert!(matches!(uniforms.raster([0.; 4]), Err(Error::Invalid(_))));
    }

    #[test]
    fn rejects_invalid_local_light_counts() {
        for count in [-1., 0.5, 17., f32::NAN, f32::INFINITY] {
            let uniforms = with_lights(&[POINT], count);
            assert!(
                matches!(uniforms.raster([0.; 4]), Err(Error::Invalid(_))),
                "count {count} must be rejected"
            );
        }
        let mut uniforms = with_lights(&[POINT], 1.);
        uniforms.entity_light_counts[2] = f32::NAN;
        assert!(matches!(uniforms.raster([0.; 4]), Err(Error::Invalid(_))));
    }

    #[test]
    fn rejects_invalid_local_light_payloads() {
        let mut zero_range = POINT;
        zero_range[0][3] = 0.;
        let mut negative_color = POINT;
        negative_color[1][0] = -0.1;
        let mut negative_intensity = POINT;
        negative_intensity[1][3] = -1.;
        let mut bad_kind = POINT;
        bad_kind[2][3] = 2.;
        let mut narrow_outer = SPOT;
        narrow_outer[3][1] = 0.95;
        let mut bad_cosine = SPOT;
        bad_cosine[3][1] = 1.5;
        let mut zero_direction = SPOT;
        zero_direction[2] = [0., 0., 0., 1.];
        let mut non_finite = POINT;
        non_finite[0][0] = f32::NAN;

        for light in [
            zero_range,
            negative_color,
            negative_intensity,
            bad_kind,
            narrow_outer,
            bad_cosine,
            zero_direction,
            non_finite,
        ] {
            let uniforms = with_lights(&[light], 1.);
            assert!(
                matches!(uniforms.raster([0.; 4]), Err(Error::Invalid(_))),
                "{light:?} must be rejected"
            );
        }
    }
}
