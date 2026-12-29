use std::ops::Range;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

use crate::product::{
    MaterialParameters, TextureGroup, MATERIAL_TEXTURE_SLOTS, MAX_PACKET_MATERIALS,
    TERRAIN_LAYER_TEXTURE_SLOTS,
};
use crate::{Error, Result};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
pub struct Vertex {
    pub position: [f32; 3],
    /// Primary texture coordinates (glTF TEXCOORD_0).
    pub uv: [f32; 2],
    pub rgba: [f32; 4],
    /// Zero keeps legacy captures and unlit geometry unchanged.
    #[serde(default)]
    pub normal: [f32; 3],
    /// Secondary texture coordinates (glTF TEXCOORD_1), used by the material
    /// occlusion slot. Importers copy UV0 here when the source has no UV1, so
    /// AO keeps the previous appearance on meshes without a second channel.
    #[serde(default)]
    pub uv1: [f32; 2],
    /// Per-vertex terrain layer weights in channel order. The four channels
    /// address the packet's fixed terrain layer texture set; a zero vector
    /// keeps the regular vertex-color path (and is what every non-terrain
    /// producer writes). See `TERRAIN_LAYER_TEXTURE_SLOTS`.
    #[serde(default)]
    pub layer_weights: [f32; 4],
}


#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, Serialize, Deserialize)]
pub struct Instance {
    pub transform: [[f32; 4]; 4],
    pub tint: [f32; 4],
    /// Vertex stream interpretation for AGB's internal raster commands.
    #[serde(default)]
    pub(crate) raster_kind: u32,
}

impl Instance {
    pub fn new(transform: glam::Mat4, tint: [f32; 4]) -> Self {
        Self {
            transform: transform.to_cols_array_2d(),
            tint,
            raster_kind: 0,
        }
    }

    /// Selects the fixed baked-lightmap/probe slot without exposing or
    /// disturbing the material and raster-kind bits owned by the encoder.
    pub fn set_baked_slot(&mut self, slot: u32) {
        self.raster_kind = crate::product::with_baked_slot(self.raster_kind, slot);
    }

    pub fn baked_slot(&self) -> u32 {
        crate::product::baked_slot(self.raster_kind)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Texture {
    pub size: [u32; 2],
    /// Shared RGBA8 pixels. Packet rebuilds clone the Arc instead of copying
    /// the whole page; the retained UI cache only clones when it patches a
    /// page while a previous packet still holds it.
    pub rgba: Arc<Vec<u8>>,
    /// Whether the executor may generate a mip chain. Retained UI pages are
    /// sampled one-to-one and refresh in place, so mips only add upload cost
    /// and stale minified glyphs.
    #[serde(default = "default_mipmaps")]
    pub mipmaps: bool,
}

fn default_mipmaps() -> bool {
    true
}

impl Texture {
    pub fn new(size: [u32; 2], rgba: Vec<u8>) -> Self {
        Self {
            size,
            rgba: Arc::new(rgba),
            mipmaps: true,
        }
    }

    /// Build a texture that shares pixels with a retained cache.
    pub fn from_shared(size: [u32; 2], rgba: Arc<Vec<u8>>) -> Self {
        Self {
            size,
            rgba,
            mipmaps: true,
        }
    }

    /// Marks a texture that is sampled at its authored resolution.
    pub fn without_mipmaps(mut self) -> Self {
        self.mipmaps = false;
        self
    }
}

/// One rectangular refresh of an already uploaded texture.
///
/// Retained pages (the RafUI text atlas) keep a stable GPU image and upload
/// only the rectangle that changed. `texture` is a packet texture index,
/// excluding the implicit white texture.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextureUpdate {
    pub texture: u32,
    /// May reuse this predecessor only if it is still resident and idle.
    #[serde(default)]
    pub previous_id: u64,
    pub origin: [u32; 2],
    pub size: [u32; 2],
    pub rgba: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DrawMode {
    /// Opaque, one-sided scene geometry. It writes depth and culls backfaces.
    Scene,
    Overlay,
    DepthReadOnly,
    SceneNoDepth,
    /// Opaque scene geometry accepted for both windings.
    ///
    /// Appended after the original variants so serde formats that encode the
    /// variant index keep reading legacy captures.
    SceneTwoSided,
    /// Alpha-blended scene geometry. It tests depth but never writes it.
    SceneTransparent,
    /// Alpha-blended geometry accepted for both windings.
    SceneTransparentTwoSided,
    /// Unoccluded authoring strokes: scene viewport, after scene post-processing.
    ViewportOverlay,
}

impl DrawMode {
    pub fn before_resolve(self)->bool{
        !matches!(self,Self::Overlay|Self::ViewportOverlay)
    }
    /// Every mode except `Overlay` is clipped to the scene viewport. Only
    /// `Overlay` reaches the full target for editor chrome and RafUI paint.
    pub fn is_scene(self) -> bool {
        self != Self::Overlay
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Batch {
    pub mode: DrawMode,
    pub vertices: Range<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indices: Option<Range<u32>>,
    pub instances: Range<u32>,
    /// Base-color texture slot. Kept because shadow passes and legacy
    /// consumers address a single texture; material-aware passes should read
    /// [`Self::texture_group`] instead.
    pub texture: u32,
    /// Index into [`Workload::texture_groups`] for the five material slots.
    #[serde(default)]
    pub texture_group: u32,
}

/// Immutable GPU inputs. Positions are world-space for Scene and clip-space
/// for Overlay. Texture coordinates have their origin at the top left.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Workload {
    pub vertices: Vec<Vertex>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub indices: Vec<u32>,
    pub instances: Vec<Instance>,
    pub textures: Vec<Texture>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texture_ids: Vec<u64>,
    /// Rectangular refreshes for textures whose GPU image is retained.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texture_updates: Vec<TextureUpdate>,
    /// Material texture bindings, deduplicated by the encoder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texture_groups: Vec<TextureGroup>,
    /// Bounded per-packet scalar material table. Entry 0 is the legacy
    /// no-material description; authored materials are addressed by the
    /// material index packed into the instance raster kind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<MaterialParameters>,
    /// Four fixed base-color textures for the bounded terrain layer path.
    ///
    /// A packet owns one layer texture set. Terrain nodes whose layer
    /// materials differ from it keep the vertex-color approximation instead
    /// of rebinding per draw. Unused channels point at the implicit white
    /// texture, so the bindings are always valid.
    #[serde(default, skip_serializing_if = "is_white_layer_set")]
    pub terrain_layers: [u32; TERRAIN_LAYER_TEXTURE_SLOTS],
    pub batches: Vec<Batch>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shadow_batches: Vec<Batch>,
    /// Bounded local spot-light shadow casters. The same retained list is drawn
    /// into every active atlas tile; slot selection is frame state, so changing
    /// which lights cast shadows never rebuilds the packet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub local_shadow_batches: Vec<Batch>,
}

/// Serde helper: the all-white layer set is the legacy layout and stays out
/// of serialized captures that never use terrain layers.
fn is_white_layer_set(layers: &[u32; TERRAIN_LAYER_TEXTURE_SLOTS]) -> bool {
    layers.iter().all(|index| *index == 0)
}

impl Workload {
    /// Register or reuse a five-slot texture group.
    ///
    /// Producers that build a workload directly (retained UI paint, fixtures)
    /// use this instead of duplicating a deduplication table.
    pub fn ensure_texture_group(&mut self, textures: [u32; MATERIAL_TEXTURE_SLOTS]) -> u32 {
        if let Some(index) = self
            .texture_groups
            .iter()
            .position(|group| group.textures == textures)
        {
            return index as u32;
        }
        let index = self.texture_groups.len() as u32;
        self.texture_groups.push(TextureGroup { textures });
        index
    }

    /// Register or reuse a material parameter row. Index 0 is reserved for
    /// legacy geometry, so the first authored material is 1.
    pub fn ensure_material(&mut self, parameters: MaterialParameters) -> Result<u32> {
        if let Some(index) = self
            .materials
            .iter()
            .position(|material| *material == parameters)
        {
            return Ok(index as u32);
        }
        if self.materials.len() >= MAX_PACKET_MATERIALS {
            return Err(Error::Budget {
                requested: self.materials.len() as u64 + 1,
                available: MAX_PACKET_MATERIALS as u64,
            });
        }
        let index = self.materials.len() as u32;
        self.materials.push(parameters);
        Ok(index)
    }
}

/// Patch existing data. RGBA rows are tightly packed, with a top-left origin.
#[derive(Clone, Copy)]
pub enum ResourcePatch<'a> {
    Vertices {
        first: u32,
        data: &'a [Vertex],
    },
    Instances {
        first: u32,
        data: &'a [Instance],
    },
    /// One fixed mesh slot updated in place. Both ranges address the prepared
    /// packet streams; the backend copies them in one submission when possible.
    Mesh {
        vertex_first: u32,
        vertices: &'a [Vertex],
        index_first: u32,
        indices: &'a [u32],
    },
    Texture {
        index: u32,
        origin: [u32; 2],
        size: [u32; 2],
        rgba: &'a [u8],
    },
}

impl ResourcePatch<'_> {
    pub(crate) fn bytes(&self) -> u64 {
        match self {
            Self::Vertices { data, .. } => std::mem::size_of_val(*data) as u64,
            Self::Instances { data, .. } => std::mem::size_of_val(*data) as u64,
            Self::Mesh {
                vertices, indices, ..
            } => (std::mem::size_of_val(*vertices) as u64)
                .saturating_add(std::mem::size_of_val(*indices) as u64),
            Self::Texture { rgba, .. } => rgba.len() as u64,
        }
    }

    pub(crate) fn staging_bytes(&self, row_alignment: u64) -> u64 {
        match self {
            Self::Texture {
                size: [width, height],
                ..
            } => (u64::from(*width) * 4)
                .div_ceil(row_alignment)
                .saturating_mul(row_alignment)
                .saturating_mul(u64::from(*height)),
            _ => self.bytes(),
        }
    }
}

impl Workload {
    /// Serialized material table padded to the shader's fixed array size.
    ///
    /// Entry 0 is the legacy no-material sentinel. Native executors upload the
    /// whole buffer once per packet; per-draw material changes only index it.
    pub fn material_table_bytes(&self) -> Vec<u8> {
        let stride = std::mem::size_of::<MaterialParameters>();
        let mut data = vec![0u8; MAX_PACKET_MATERIALS * stride];
        let sentinel = MaterialParameters::default();
        data[..stride].copy_from_slice(bytemuck::bytes_of(&sentinel));
        for (index, material) in self.materials.iter().take(MAX_PACKET_MATERIALS).enumerate() {
            let start = index * stride;
            data[start..start + stride].copy_from_slice(bytemuck::bytes_of(material));
        }
        data
    }

    /// Five-slot groups, falling back to texture 0 for a clear-only workload.
    pub fn texture_group_table(&self) -> Vec<[u32; MATERIAL_TEXTURE_SLOTS]> {
        if self.texture_groups.is_empty() {
            return vec![[0; MATERIAL_TEXTURE_SLOTS]];
        }
        self.texture_groups
            .iter()
            .map(|group| group.textures)
            .collect()
    }

    pub fn bytes(&self) -> u64 {
        (std::mem::size_of_val(self.vertices.as_slice()) as u64)
            .saturating_add(std::mem::size_of_val(self.indices.as_slice()) as u64)
            .saturating_add(std::mem::size_of_val(self.instances.as_slice()) as u64)
            .saturating_add(
                self.textures
                    .iter()
                    .map(|t| t.rgba.len() as u64)
                    .sum::<u64>(),
            )
            .saturating_add(
                self.texture_updates
                    .iter()
                    .map(|update| update.rgba.len() as u64)
                    .sum::<u64>(),
            )
            .saturating_add(std::mem::size_of_val(self.texture_groups.as_slice()) as u64)
            .saturating_add(std::mem::size_of_val(self.materials.as_slice()) as u64)
    }

    pub(crate) fn validate(&self, max_texture: u32, max_buffer: u64) -> Result<()> {
        if self.vertices.is_empty() || self.instances.is_empty() || self.textures.is_empty() {
            return Err(Error::Invalid("workload lacks GPU bindings"));
        }
        if self.materials.len() > MAX_PACKET_MATERIALS {
            return Err(Error::Invalid("material table exceeds the packet bound"));
        }
        for material in &self.materials {
            material.validate()?;
        }
        for group in &self.texture_groups {
            if group
                .textures
                .iter()
                .any(|texture| *texture as usize >= self.textures.len())
            {
                return Err(Error::Invalid("texture group references a missing texture"));
            }
        }
        if self
            .terrain_layers
            .iter()
            .any(|texture| *texture as usize >= self.textures.len())
        {
            return Err(Error::Invalid("terrain layer set references a missing texture"));
        }

        if [
            std::mem::size_of_val(self.vertices.as_slice()),
            std::mem::size_of_val(self.instances.as_slice()),
            std::mem::size_of_val(self.indices.as_slice()),
        ]
        .into_iter()
        .fold(0u64, |total, bytes| total.saturating_add(bytes as u64))
            > max_buffer
        {
            return Err(Error::Invalid("buffer exceeds adapter limit"));
        }
        for texture in &self.textures {
            let [w, h] = texture.size;
            if w == 0
                || h == 0
                || w > max_texture
                || h > max_texture
                || u64::from(w) * u64::from(h) != texture.rgba.len() as u64 / 4
                || texture.rgba.len() % 4 != 0
            {
                return Err(Error::Invalid("invalid RGBA texture"));
            }
        }
        for update in &self.texture_updates {
            let Some(texture) = self.textures.get(update.texture as usize) else {
                return Err(Error::Invalid("texture update references a missing texture"));
            };
            let [x, y] = update.origin;
            let [width, height] = update.size;
            let right = u64::from(x) + u64::from(width);
            let bottom = u64::from(y) + u64::from(height);
            let expected = u64::from(width) * u64::from(height) * 4;
            if width == 0
                || height == 0
                || right > u64::from(texture.size[0])
                || bottom > u64::from(texture.size[1])
                || update.rgba.len() as u64 != expected
            {
                return Err(Error::Invalid("invalid texture update"));
            }
        }
        let mut overlay = false;
        for batch in &self.shadow_batches {
            if batch.mode != DrawMode::Scene {
                return Err(Error::Invalid("invalid shadow batch"));
            }
        }
        for batch in &self.local_shadow_batches {
            if batch.mode != DrawMode::Scene {
                return Err(Error::Invalid("invalid local shadow batch"));
            }
        }
        for batch in self
            .shadow_batches
            .iter()
            .chain(&self.local_shadow_batches)
            .chain(&self.batches)
        {
            let count = match &batch.indices {
                Some(range) => {
                    let indices = self
                        .indices
                        .get(range.start as usize..range.end as usize)
                        .ok_or(Error::Invalid("invalid index range"))?;
                    if indices.iter().any(|index| !batch.vertices.contains(index)) {
                        return Err(Error::Invalid("index outside batch vertex range"));
                    }
                    indices.len()
                }
                None => batch.vertices.len(),
            };
            if batch.vertices.is_empty()
                || batch.instances.is_empty()
                || batch.vertices.end as usize > self.vertices.len()
                || batch.instances.end as usize > self.instances.len()
                || count == 0
                || count % 3 != 0
                || batch.texture as usize >= self.textures.len()
                || (self.texture_groups.is_empty() && batch.texture_group != 0)
                || batch.texture_group as usize >= self.texture_groups.len().max(1)
                || overlay && batch.mode.is_scene()
            {
                return Err(Error::Invalid("invalid batch ranges or paint order"));
            }
            overlay |= batch.mode == DrawMode::Overlay;
        }
        Ok(())
    }
}
