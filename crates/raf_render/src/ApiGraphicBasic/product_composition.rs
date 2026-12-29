//! Scene half of the shared product composition.
//!
//! `SceneRenderer` records backend-neutral work into `BasicCommandList`. This
//! module converts one [`SceneRenderFrame`] into the `raf_agb::product`
//! command stream that `ProductDevice` prepares, and keeps the packet open for
//! the CAD and RafUI halves to append their paint work.
//!
//! The builder never creates a device, opens a surface, or presents. The native
//! window compositor owns the `ProductDevice` and its output; it only needs the
//! packet produced here and the camera uniforms derived from the same frame.

use std::{collections::HashMap, sync::Arc};

use glam::{Mat4, Vec3};
use raf_agb::{
    product::{
        Camera, Command, FrameUniforms, Grid, Line, Material, Mesh, PacketHandle, PacketKey,
        Pipeline, ProductDevice, ProductPacket, SkyBackdrop, MAX_PACKET_MESH_SLOTS,
    },
    Backend, Instance, Texture, Vertex,
};

use crate::api_graphic_basic::command_list::{
    is_transient_overlay, BasicLine, BasicScreenTriangle, GraphicCommand,
};
use crate::api_graphic_basic::device::SceneFrameMetrics;
use crate::api_graphic_basic::mesh::BasicVertex;
use crate::api_graphic_basic::pipeline::BasicPipelineKind;
use crate::api_graphic_basic::mesh_material::MATERIAL_TEXTURE_SLOTS;
use crate::engine_time::Instant;
use crate::scene_renderer::SceneRenderFrame;

/// Packet key reserved for the scene half. The single-packet path uses it for
/// the combined scene/CAD/RafUI packet; the layered path keeps the scene here
/// and prepares the RafUI half under its own key.
pub const PRODUCT_SCENE_PACKET_KEY: PacketKey = PacketKey(1);
/// Packet key reserved for the transient editor overlay layer (gizmos,
/// selection outlines, helpers, grid, screen-space handles). It draws after
/// the retained scene with the same camera and depth target.
pub const PRODUCT_OVERLAY_PACKET_KEY: PacketKey = PacketKey(3);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct MeshKey {
    identity: usize,
    vertices: usize,
    indices: usize,
    colors: usize,
    layer_weights: usize,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct TextureKey {
    identity: usize,
    width: u32,
    height: u32,
    bytes: usize,
}

/// Bounded, reusable conversion of scene frames into product commands.
///
/// A revision covers geometry, textures, materials, environment, and any
/// pixel-space command. The camera is not part of the packet: it travels in
/// `FrameUniforms`, so a camera-only frame at the same revision reuses the
/// prepared packet without rebuilding geometry or textures.
pub struct ProductFrameBuilder {
    key: PacketKey,
    revision: u64,
    packet: ProductPacket,
    mesh_ids: HashMap<MeshKey, u32>,
    texture_ids: HashMap<TextureKey, u32>,
    material_ids: HashMap<ProductMaterialKey, u32>,
    extent: [u32; 2],
    pixel_extent_used: bool,
    composed_clear: Option<[f32; 4]>,
    placement: Option<[f32; 4]>,
    materialized: bool,
    /// Retained source for reconstruction. The frame shares its mesh and
    /// texture handles, so keeping it does not copy pixels.
    source: Option<SceneRenderFrame>,
    /// Packet command ordinals that own visible mesh instances.
    instance_bindings: Vec<InstanceBinding>,
    /// Packet command ordinals that own directional-shadow instances.
    shadow_bindings: Vec<ShadowBinding>,
    /// Packet command ordinals that own local-shadow atlas caster instances.
    local_shadow_bindings: Vec<ShadowBinding>,
    /// Packet command ordinal of the patchable sky backdrop instance.
    sky_command: Option<usize>,
    /// Stable fixed geometry slots, indexed by insertion order.
    slot_ids: HashMap<u64, u32>,
    slot_order: Vec<u64>,
    slot_records: HashMap<u64, SlotRecord>,
    mesh_slot_bindings: Vec<MeshSlotBinding>,
    /// When true, transient overlay commands are omitted from this packet.
    /// Layered editor composition puts them in the dedicated overlay packet.
    split_transient_overlays: bool,
    split_ordered_draws: bool,
}

#[derive(Clone, Debug)]
struct SlotRecord {
    material: u32,
    instance: Instance,
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    capacity_vertices: u32,
    capacity_indices: u32,
    /// True for predeclared terrain slots: the capacity is fixed by the
    /// renderer and never grows with a later LOD.
    declared: bool,
}

#[derive(Clone, Copy, Debug)]
struct MeshSlotBinding {
    source_command: usize,
    slot: u32,
    key: u64,
}

/// Geometry replacement for one retained terrain slot.
#[derive(Clone, Debug)]
pub struct DynamicMeshSlotPatch {
    pub slot: u32,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

/// One dynamic instance update addressed by its retained packet command.
#[derive(Clone, Debug)]
pub struct DynamicInstanceBatch {
    pub product_command: usize,
    pub instances: Vec<Instance>,
}

#[derive(Clone, Copy, Debug)]
struct InstanceBinding {
    source_command: usize,
    product_command: usize,
    count: usize,
}

#[derive(Clone, Copy, Debug)]
struct ShadowBinding {
    product_command: usize,
    mesh: usize,
    material: Option<usize>,
    count: usize,
}

/// Deduplication key for a prepared product material.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct ProductMaterialKey {
    textures: [Option<u32>; 5],
    factors: [u32; 4],
    params: [u32; 4],
    emissive: [u32; 4],
    terrain: [u32; 4],
    double_sided: bool,
    alpha_mode: u8,
    authored: bool,
    terrain_layers: bool,
}

impl Default for ProductFrameBuilder {
    fn default() -> Self {
        Self::new(PRODUCT_SCENE_PACKET_KEY)
    }
}

impl ProductFrameBuilder {
    pub fn new(key: PacketKey) -> Self {
        Self {
            key,
            revision: 0,
            packet: ProductPacket::default(),
            mesh_ids: HashMap::new(),
            texture_ids: HashMap::new(),
            material_ids: HashMap::new(),
            extent: [0, 0],
            pixel_extent_used: false,
            composed_clear: None,
            placement: None,
            materialized: false,
            source: None,
            instance_bindings: Vec::new(),
            shadow_bindings: Vec::new(),
            local_shadow_bindings: Vec::new(),
            sky_command: None,
            slot_ids: HashMap::new(),
            slot_order: Vec::new(),
            slot_records: HashMap::new(),
            mesh_slot_bindings: Vec::new(),
            split_transient_overlays: false,
            split_ordered_draws: false,
        }
    }

    /// Omits transient editor overlays from this builder's scene packet.
    ///
    /// The layered editor compositor builds those commands in a dedicated
    /// overlay packet so gizmos and selection outlines can move every frame
    /// without re-uploading the static world.
    pub fn set_split_transient_overlays(&mut self, split: bool) {
        self.split_transient_overlays = split;
    }

    pub(crate) fn set_split_ordered_draws(&mut self, split: bool) {
        self.split_ordered_draws = split;
    }

    /// Key of the retained packet on the product device.
    pub const fn key(&self) -> PacketKey {
        self.key
    }

    /// Latest materialized composition revision. Hand it to
    /// `ProductDevice::prepare`; a camera-only frame keeps it unchanged.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Current packet for inspection. After a handoff it is empty until the
    /// next revision change; use `handoff_packet` for reconstruction.
    pub fn packet(&self) -> &ProductPacket {
        &self.packet
    }

    /// Extension seam for the CAD and RafUI halves. They append their paint
    /// commands directly; the scene commands stay at the head of the packet.
    /// Append only while `has_packet` is true.
    pub fn packet_mut(&mut self) -> &mut ProductPacket {
        &mut self.packet
    }

    /// True while a complete packet is available for handoff.
    pub const fn has_packet(&self) -> bool {
        self.materialized
    }

    /// Produces the packet for a device handoff.
    ///
    /// Takes the retained packet when present. Otherwise it rebuilds the scene
    /// half from the retained source frame, which covers device loss and a
    /// repeated handoff at the same revision. CAD and RafUI content must be
    /// appended again after a reconstruction.
    pub fn handoff_packet(&mut self) -> Result<ProductPacket, String> {
        if self.packet.commands.is_empty() {
            match (self.source.clone(), self.composed_clear) {
                (Some(source), _) => {
                    let revision = self.revision;
                    let clear = self.composed_clear;
                    let placement = self.placement;
                    self.build(&source, revision, clear, placement)?;
                }
                (None, Some(clear)) => {
                    // UI-only composition: preserve the target clear so a
                    // device replacement does not flash a different background.
                    self.packet.commands.push(Command::Clear(clear));
                    self.materialized = true;
                }
                (None, None) => {
                    return Err(
                        "product scene packet is empty and has no retained source".to_string()
                    );
                }
            }
        }
        self.materialized = false;
        Ok(std::mem::take(&mut self.packet))
    }

    /// Drops the packet, its resources, its source, and its revision. The key
    /// is kept.
    pub fn clear(&mut self) {
        self.revision = 0;
        self.reset_packet();
        self.mesh_ids.clear();
        self.texture_ids.clear();
        self.material_ids.clear();
        self.extent = [0, 0];
        self.pixel_extent_used = false;
        self.composed_clear = None;
        self.placement = None;
        self.materialized = false;
        self.source = None;
        self.instance_bindings.clear();
        self.shadow_bindings.clear();
        self.local_shadow_bindings.clear();
        self.slot_ids.clear();
        self.slot_order.clear();
        self.slot_records.clear();
        self.mesh_slot_bindings.clear();
    }

    /// Rebuilds geometry. The scene owns the immutable shared pixel buffers.
    pub fn clear_geometry_keep_textures(&mut self) {
        self.revision = 0;
        self.reset_packet();
        self.mesh_ids.clear();
        self.texture_ids.clear();
        self.material_ids.clear();
        self.extent = [0, 0];
        self.pixel_extent_used = false;
        self.composed_clear = None;
        self.placement = None;
        self.materialized = false;
        self.source = None;
        self.instance_bindings.clear();
        self.shadow_bindings.clear();
        self.local_shadow_bindings.clear();
        self.mesh_slot_bindings.clear();
    }

    /// Replace the packet with a target clear and no scene geometry.
    ///
    /// Used by editor screens that only compose retained UI. The clear is the
    /// same value the scene path would use, so switching between them does not
    /// flash a different background.
    pub fn append_empty(&mut self, clear: [f32; 4], revision: u64) -> Result<(), String> {
        if revision < self.revision {
            return Err(format!(
                "empty composition revision {revision} is older than the prepared revision {}",
                self.revision
            ));
        }
        if revision == self.revision && self.materialized {
            return Ok(());
        }
        self.reset_packet();
        self.mesh_ids.clear();
        self.texture_ids.clear();
        self.material_ids.clear();
        self.revision = revision;
        self.composed_clear = Some(clear);
        self.placement = None;
        self.extent = [0, 0];
        self.pixel_extent_used = false;
        self.source = None;
        self.instance_bindings.clear();
        self.shadow_bindings.clear();
        self.local_shadow_bindings.clear();
        self.slot_ids.clear();
        self.slot_order.clear();
        self.slot_records.clear();
        self.mesh_slot_bindings.clear();
        self.packet.terrain_layers = None;
        self.packet.commands.push(Command::Clear(clear));
        self.materialized = true;
        Ok(())
    }

    /// Builds the transient editor overlay packet.
    ///
    /// Only line, grid and screen-space overlay commands are copied. The packet
    /// shares the scene camera uniforms and draws after the retained world with
    /// the same depth target, so moving gizmos and selection outlines never
    /// invalidate the world packet. Returns false when the frame has no
    /// overlays.
    pub fn append_overlay(
        &mut self,
        frame: &SceneRenderFrame,
        revision: u64,
        clear: [f32; 4],
        placement: Option<[f32; 4]>,
    ) -> Result<bool, String> {
        if revision < self.revision {
            return Err(format!(
                "overlay composition revision {revision} is older than the prepared revision {}",
                self.revision
            ));
        }
        self.reset_packet();
        self.mesh_ids.clear();
        self.texture_ids.clear();
        self.material_ids.clear();
        self.instance_bindings.clear();
        self.shadow_bindings.clear();
        self.local_shadow_bindings.clear();
        self.mesh_slot_bindings.clear();
        self.slot_ids.clear();
        self.slot_order.clear();
        self.slot_records.clear();
        self.revision = revision;
        self.composed_clear = Some(clear);
        self.placement = placement;
        self.extent = [frame.width, frame.height];
        self.pixel_extent_used = false;
        self.materialized = false;
        self.source = None;
        self.packet.terrain_layers = None;
        self.packet.commands.push(Command::Clear(clear));
        let mut appended = false;
        for (offset, command) in frame.commands.commands().iter().enumerate() {
            let index = offset + 1;
            match command {
                GraphicCommand::DrawLine {
                    start,
                    end,
                    color,
                    width,
                    no_depth_test,
                    depth_bias,
                } => {
                    let line = product_line(
                        &BasicLine {
                            start: *start,
                            end: *end,
                            color: *color,
                            width: *width,
                            depth_bias: *depth_bias,
                        },
                        *no_depth_test,
                        index,
                    )?;
                    self.packet.commands.push(Command::DrawLine(line));
                    appended = true;
                }
                GraphicCommand::DrawLineBatch {
                    lines,
                    no_depth_test,
                } => {
                    let lines = lines
                        .iter()
                        .map(|line| product_line(line, *no_depth_test, index))
                        .collect::<Result<Vec<_>, _>>()?;
                    self.packet.commands.push(Command::DrawLineBatch(lines));
                    appended = true;
                }
                GraphicCommand::DrawGrid {
                    grid_y,
                    spacing,
                    no_depth_test,
                } => {
                    self.packet
                        .commands
                        .push(Command::DrawGrid(product_grid(
                            *grid_y,
                            *spacing,
                            *no_depth_test,
                            index,
                        )?));
                    appended = true;
                }
                GraphicCommand::DrawScreenTriangleBatch { triangles } => {
                    self.packet
                        .commands
                        .push(Command::SetPipeline(Pipeline::OVERLAY));
                    self.push_screen_triangles(
                        triangles,
                        [frame.width, frame.height],
                        placement,
                        index,
                    )?;
                    appended = true;
                }
                _ => {}
            }
        }
        self.materialized = true;
        Ok(appended)
    }

    /// Keeps the packet's vector capacity so a rebuild reuses its allocations.
    fn reset_packet(&mut self) {
        self.sky_command = None;
        self.packet.commands.clear();
        self.packet.meshes.clear();
        self.packet.mesh_slots.clear();
        self.packet.materials.clear();
        self.packet.textures.clear();
        self.packet.texture_ids.clear();
    }

    /// Replace the scene half of the packet with this frame.
    ///
    /// `revision` is monotonic per source content. A repeated revision reuses
    /// the retained composition and never rebuilds geometry or textures; an
    /// older revision is rejected instead of silently reverting the
    /// composition. A handoff does not force a rebuild; `handoff_packet`
    /// reconstructs from the retained source only when a new packet is needed.
    ///
    /// When the returned metrics report `product_packet_rebuilds == 1`, the
    /// packet holds only the scene half, so CAD and RafUI must append their
    /// commands again. Zero means the retained composition is unchanged.
    pub fn append_scene(
        &mut self,
        frame: &SceneRenderFrame,
        revision: u64,
    ) -> Result<SceneFrameMetrics, String> {
        self.append_scene_with_clear(frame, revision, None)
    }

    /// Compose a canvas into an editor target whose background is already
    /// chosen by the host.
    pub fn append_scene_with_clear(
        &mut self,
        frame: &SceneRenderFrame,
        revision: u64,
        clear: Option<[f32; 4]>,
    ) -> Result<SceneFrameMetrics, String> {
        self.append_scene_placed(frame, revision, clear, None)
    }

    /// Compose a canvas into a sub-rectangle of the target.
    ///
    /// `clear` is the full-target color chosen by the host. `placement` is the
    /// normalized canvas rectangle; the frame's own clear becomes a scene
    /// background clipped to that rectangle, and screen-space triangles are
    /// remapped from canvas clip space into the rectangle.
    pub fn append_scene_placed(
        &mut self,
        frame: &SceneRenderFrame,
        revision: u64,
        clear: Option<[f32; 4]>,
        placement: Option<[f32; 4]>,
    ) -> Result<SceneFrameMetrics, String> {
        let started = Instant::now();
        if revision < self.revision {
            return Err(format!(
                "scene frame revision {revision} is older than the prepared revision {}",
                self.revision
            ));
        }
        let extent = [frame.width, frame.height];
        if revision == self.revision
            && self.source.is_some()
            && clear == self.composed_clear
            && placement == self.placement
        {
            if self.pixel_extent_used && extent != self.extent {
                return Err(format!(
                    "scene frame extent changed from {}x{} to {}x{} at revision {revision}; \
                     bump the revision because pixel-space commands are baked into the packet",
                    self.extent[0], self.extent[1], extent[0], extent[1]
                ));
            }
            self.extent = extent;
            return Ok(self.metrics(frame, started, 0));
        }
        self.rebuild(frame, revision, clear, placement)?;
        Ok(self.metrics(frame, started, 1))
    }

    /// Builds the per-frame instance payload for an already prepared packet.
    ///
    /// Returns `None` when the frame no longer matches the retained packet
    /// topology. The compositor must rebuild in that case. A `Some` result,
    /// including an empty one, is safe to apply through
    /// `ProductDevice::patch_frame_instances`.
    /// Binding counts for retained-patch diagnostics.
    pub(crate) fn patch_binding_counts(&self) -> (usize, usize, usize, usize) {
        (
            self.instance_bindings.len(),
            self.shadow_bindings.len(),
            self.local_shadow_bindings.len(),
            self.mesh_slot_bindings.len(),
        )
    }
    pub fn dynamic_instance_patches(
        &self,
        frame: &SceneRenderFrame,
    ) -> Result<Option<Vec<DynamicInstanceBatch>>, String> {
        // The sky backdrop is a single patchable instance whose colors, sun,
        // halo, stars and haze travel without rebuilding the scene packet.
        let sky_patch = self.sky_command.and_then(|command| {
            let sky = sky_backdrop(frame)?;
            Some(DynamicInstanceBatch {
                product_command: command,
                instances: vec![sky_instance(&sky)],
            })
        });
        if self.instance_bindings.is_empty()
            && self.shadow_bindings.is_empty()
            && self.local_shadow_bindings.is_empty()
            && sky_patch.is_none()
        {
            return Ok(Some(Vec::new()));
        }
        let mut by_source = HashMap::with_capacity(self.instance_bindings.len());
        for binding in &self.instance_bindings {
            by_source.insert(binding.source_command, *binding);
        }
        let mut patches = Vec::with_capacity(
            self.instance_bindings.len()
                + self.shadow_bindings.len()
                + usize::from(sky_patch.is_some()),
        );
        if let Some(sky) = sky_patch {
            patches.push(sky);
        }
        let mut consumed = 0usize;
        for (source_command, command) in frame.commands.commands().iter().enumerate() {
            let Some(binding) = by_source.get(&source_command) else {
                continue;
            };
            let instances = match command {
                GraphicCommand::DrawMesh {
                    mesh_id,
                    transform,
                    color,
                    ..
                } => {
                    let slot = frame.commands.baked_slot(source_command);
                    let mut instance = product_instance(*transform, *color, *mesh_id)?;
                    instance.set_baked_slot(slot);
                    vec![instance]
                }
                GraphicCommand::DrawMeshBatch {
                    mesh_id, instances, ..
                } => {
                    let slot = frame.commands.baked_slot(source_command);
                    instances
                        .iter()
                        .map(|instance| {
                            let mut product =
                                product_instance(instance.transform, instance.color, *mesh_id)?;
                            product.set_baked_slot(slot);
                            Ok(product)
                        })
                        .collect::<Result<Vec<_>, String>>()?
                }
                _ => return Ok(None),
            };
            if instances.len() != binding.count {
                return Ok(None);
            }
            patches.push(DynamicInstanceBatch {
                product_command: binding.product_command,
                instances,
            });
            consumed += 1;
        }
        if consumed != self.instance_bindings.len() {
            return Ok(None);
        }

        let shadow_groups = shadow_instance_groups(frame);
        if shadow_groups.len() != self.shadow_bindings.len() {
            return Ok(None);
        }
        for ((mesh, material, instances), binding) in shadow_groups.into_iter().zip(&self.shadow_bindings) {
            if mesh != binding.mesh || material != binding.material || instances.len() != binding.count {
                return Ok(None);
            }
            patches.push(DynamicInstanceBatch {
                product_command: binding.product_command,
                instances,
            });
        }
        let local_groups = local_shadow_instance_groups(frame);
        if local_groups.len() != self.local_shadow_bindings.len() {
            return Ok(None);
        }
        for ((mesh, material, instances), binding) in
            local_groups.into_iter().zip(&self.local_shadow_bindings)
        {
            if mesh != binding.mesh || material != binding.material || instances.len() != binding.count {
                return Ok(None);
            }
            patches.push(DynamicInstanceBatch {
                product_command: binding.product_command,
                instances,
            });
        }
        Ok(Some(patches))
    }

    fn rebuild(
        &mut self,
        frame: &SceneRenderFrame,
        revision: u64,
        clear: Option<[f32; 4]>,
        placement: Option<[f32; 4]>,
    ) -> Result<(), String> {
        let previous_revision = self.revision;
        let result = self.build(frame, revision, clear, placement);
        if result.is_err() {
            self.reset_packet();
            self.mesh_ids.clear();
            self.texture_ids.clear();
            self.material_ids.clear();
            self.revision = previous_revision;
            self.materialized = false;
        }
        result
    }

    fn build(
        &mut self,
        frame: &SceneRenderFrame,
        revision: u64,
        clear: Option<[f32; 4]>,
        placement: Option<[f32; 4]>,
    ) -> Result<(), String> {
        self.reset_packet();
        self.mesh_ids.clear();
        self.texture_ids.clear();
        self.material_ids.clear();
        self.instance_bindings.clear();
        self.shadow_bindings.clear();
        self.local_shadow_bindings.clear();
        self.mesh_slot_bindings.clear();
        self.slot_ids.clear();
        self.slot_order.clear();
        self.slot_records.clear();
        self.revision = revision;
        self.composed_clear = clear;
        self.placement = placement;
        self.extent = [frame.width, frame.height];
        self.pixel_extent_used = false;
        self.materialized = false;
        self.declare_slots(frame);
        self.packet.terrain_layers = match frame.commands.terrain_layers() {
            Some(layers) if layers.iter().all(Option::is_some) => {
                let mut indices = [0u32; 4];
                for (slot, texture) in indices.iter_mut().zip(layers) {
                    *slot = match texture {
                        Some(texture) => self
                            .texture_index(frame, Some(texture), 0)?
                            .ok_or_else(|| {
                                "terrain layer texture is not registered".to_string()
                            })?,
                        None => 0,
                    };
                }
                Some(indices)
            }
            _ => None,
        };

        let mut recorded = if self.split_ordered_draws {
            frame.commands.world_commands()
        } else {
            frame.commands.commands()
        }.iter();
        let Some(first) = recorded.next() else {
            return Err("scene frame has no commands".to_string());
        };
        let GraphicCommand::Clear { r, g, b, a } = first else {
            return Err("scene frame must begin with Clear".to_string());
        };
        let target_clear = clear.unwrap_or_else(|| linear_rgba([*r, *g, *b, *a]));
        self.packet.commands.push(Command::Clear(target_clear));
        // The sky pass owns the canvas background when an environment exists.
        // Emitting both would put a screen batch before the sky, which the
        // encoder rejects on purpose.
        if placement.is_some() && frame.commands.environment.is_none() {
            self.packet
                .commands
                .push(Command::SceneBackground(linear_rgba([*r, *g, *b, *a])));
        }
        self.append_environment(frame);
        // The basic command list starts with shadow receivers enabled. The
        // product encoder defaults to disabled, so seed the same state before
        // the first mesh instead of letting one draw disagree.
        self.packet.commands.push(Command::SetShadowReceiver(true));

        let mut pipeline = BasicPipelineKind::FlatColor;
        for (offset, command) in recorded.enumerate() {
            let index = offset + 1;
            if self.split_transient_overlays && is_transient_overlay(command) {
                continue;
            }
            match command {
                GraphicCommand::Clear { .. } => {
                    return Err(format!(
                        "scene frame command {index}: Clear is only valid as the first command"
                    ));
                }
                GraphicCommand::SetPipeline(kind) => {
                    self.packet
                        .commands
                        .push(Command::SetPipeline(product_pipeline(*kind)?));
                    pipeline = *kind;
                }
                GraphicCommand::SetShadowReceiver(enabled) => {
                    self.packet
                        .commands
                        .push(Command::SetShadowReceiver(*enabled));
                }
                GraphicCommand::DrawMesh {
                    mesh_id,
                    transform,
                    color,
                    texture_id,
                    material,
                } => {
                    let slot = frame.commands.baked_slot(index);
                    let mut instance = product_instance(*transform, *color, *mesh_id)?;
                    instance.set_baked_slot(slot);
                    let mesh = self.mesh_index(frame, *mesh_id)?;
                    let material = self.material_index(Some(frame), *texture_id, *material, *mesh_id)?;
                    let product_command = self.packet.commands.len();
                    self.packet.commands.push(Command::DrawMesh {
                        mesh,
                        material,
                        instance,
                    });
                    self.instance_bindings.push(InstanceBinding {
                        source_command: index,
                        product_command,
                        count: 1,
                    });
                }
                GraphicCommand::DrawMeshSlot {
                    mesh_id,
                    transform,
                    color,
                    material,
                    slot_key,
                    ..
                } => {
                    let mesh = frame
                        .commands
                        .mesh_arc(*mesh_id)
                        .ok_or_else(|| format!("scene mesh {mesh_id} is not registered"))?;
                    if mesh
                        .colors
                        .as_deref()
                        .is_some_and(|colors| colors.len() != mesh.vertices.len())
                    {
                        return Err(format!(
                            "scene mesh {mesh_id} has {} vertex colors for {} vertices",
                            mesh.colors.as_ref().map_or(0, |colors| colors.len()),
                            mesh.vertices.len()
                        ));
                    }
                    if mesh.indices.len() % 3 != 0
                        || mesh
                            .indices
                            .iter()
                            .any(|index| *index as usize >= mesh.vertices.len())
                    {
                        return Err(format!("scene mesh {mesh_id} is not a triangle list"));
                    }
                    let vertices = mesh
                        .vertices
                        .iter()
                        .enumerate()
                        .map(|(index, vertex)| {
                            product_vertex(
                                vertex,
                                mesh.color(index).as_ref(),
                                mesh.layer_weights_at(index).as_ref(),
                                *mesh_id,
                            )
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    let material =
                        self.material_index(Some(frame), None, *material, *mesh_id)?;
                    let mut instance = product_instance(*transform, *color, *mesh_id)?;
                    instance.set_baked_slot(frame.commands.baked_slot(index));
                    let slot = self.push_mesh_slot(
                        *slot_key,
                        material,
                        instance,
                        vertices,
                        mesh.indices.clone(),
                    )?;
                    self.packet.commands.push(Command::DrawMeshSlot {
                        slot,
                        material,
                        instance,
                    });
                    self.mesh_slot_bindings.push(MeshSlotBinding {
                        source_command: index,
                        slot,
                        key: *slot_key,
                    });
                }
                GraphicCommand::DrawMeshBatch {
                    mesh_id,
                    texture_id,
                    material,
                    instances,
                } => {
                    if instances.is_empty() {
                        return Err(format!(
                            "scene frame command {index}: mesh batch {mesh_id} is empty"
                        ));
                    }
                    let mesh = self.mesh_index(frame, *mesh_id)?;
                    let material = self.material_index(Some(frame), *texture_id, *material, *mesh_id)?;
                    let count = instances.len();
                    let baked_slot = frame.commands.baked_slot(index);
                    let instances = instances
                        .iter()
                        .map(|instance| {
                            let mut product =
                                product_instance(instance.transform, instance.color, *mesh_id)?;
                            product.set_baked_slot(baked_slot);
                            Ok(product)
                        })
                        .collect::<Result<Vec<_>, String>>()?;
                    let product_command = self.packet.commands.len();
                    self.packet.commands.push(Command::DrawMeshBatch {
                        mesh,
                        material,
                        instances,
                    });
                    self.instance_bindings.push(InstanceBinding {
                        source_command: index,
                        product_command,
                        count,
                    });
                }
                GraphicCommand::DrawLine {
                    start,
                    end,
                    color,
                    width,
                    no_depth_test,
                    depth_bias,
                } => {
                    let line = product_line(
                        &BasicLine {
                            start: *start,
                            end: *end,
                            color: *color,
                            width: *width,
                            depth_bias: *depth_bias,
                        },
                        *no_depth_test,
                        index,
                    )?;
                    self.packet.commands.push(Command::DrawLine(line));
                }
                GraphicCommand::DrawLineBatch {
                    lines,
                    no_depth_test,
                } => {
                    let lines = lines
                        .iter()
                        .map(|line| product_line(line, *no_depth_test, index))
                        .collect::<Result<Vec<_>, _>>()?;
                    self.packet.commands.push(Command::DrawLineBatch(lines));
                }
                GraphicCommand::DrawScreenTriangleBatch { triangles } => {
                    // Screen triangles always execute with the overlay state in
                    // the basic path, regardless of the current scene pipeline.
                    // Product encoding requires the same explicit state.
                    let current = product_pipeline(pipeline)?;
                    if current != Pipeline::OVERLAY {
                        self.packet
                            .commands
                            .push(Command::SetPipeline(Pipeline::OVERLAY));
                    }
                    self.push_screen_triangles(
                        triangles,
                        [frame.width, frame.height],
                        placement,
                        index,
                    )?;
                    if current != Pipeline::OVERLAY {
                        self.packet.commands.push(Command::SetPipeline(current));
                    }
                }
                GraphicCommand::DrawGrid {
                    grid_y,
                    spacing,
                    no_depth_test,
                } => {
                    self.packet.commands.push(Command::DrawGrid(product_grid(
                        *grid_y,
                        *spacing,
                        *no_depth_test,
                        index,
                    )?));
                }
            }
        }

        self.append_shadow_casters(frame)?;
        self.append_local_shadow_casters(frame)?;
        self.append_mesh_slots();
        self.source = Some(frame.clone());
        self.materialized = true;
        Ok(())
    }

    fn metrics(
        &self,
        frame: &SceneRenderFrame,
        started: Instant,
        rebuilds: u32,
    ) -> SceneFrameMetrics {
        let stats = frame.commands.stats();
        SceneFrameMetrics {
            frame_cpu_ms: started.elapsed().as_secs_f32() * 1000.0,
            command_count: stats.command_count,
            mesh_instances: stats.mesh_instances,
            line_instances: stats.line_instances,
            overlay_triangles: stats.overlay_triangles,
            product_packet_revision: self.revision,
            product_packet_rebuilds: rebuilds,
            product_command_count: count(self.packet.commands.len()),
            product_mesh_count: count(self.packet.meshes.len()),
            product_texture_count: count(self.packet.textures.len()),
            product_material_count: count(self.packet.materials.len()),
            ..SceneFrameMetrics::default()
        }
    }

    /// The environment frame is scene state, not a recorded command. The
    /// product contract draws the camera-relative sky before scene geometry,
    /// so it lands right after the clear.
    ///
    /// The three sky colors are linear radiance and are *not* exposed here; the
    /// shader applies `environment.exposure_ev` once at the end of the sky
    /// pass. Haze, solar-disk cosine, halo, halo cosine, and stars each travel
    /// on exactly one `DrawSky` command.
    fn append_environment(&mut self, frame: &SceneRenderFrame) {
        let Some(sky) = sky_backdrop(frame) else {
            return;
        };
        let command = self.packet.commands.len();
        self.packet.commands.push(Command::DrawSky(sky));
        self.sky_command = Some(command);
    }

    fn mesh_index(&mut self, frame: &SceneRenderFrame, mesh_id: usize) -> Result<u32, String> {
        let mesh = frame
            .commands
            .mesh_arc(mesh_id)
            .ok_or_else(|| format!("scene mesh {mesh_id} is not registered"))?;
        self.register_mesh(mesh, mesh_id)
    }

    fn register_mesh(
        &mut self,
        mesh: &Arc<crate::api_graphic_basic::mesh::BasicMesh>,
        mesh_id: usize,
    ) -> Result<u32, String> {
        let key = MeshKey {
            identity: Arc::as_ptr(mesh) as usize,
            vertices: mesh.vertices.len(),
            indices: mesh.indices.len(),
            colors: mesh.colors.as_ref().map_or(0, |colors| colors.len()),
            layer_weights: mesh
                .layer_weights
                .as_ref()
                .map_or(0, |weights| weights.len()),
        };
        if let Some(index) = self.mesh_ids.get(&key) {
            return Ok(*index);
        }
        let colors = mesh.colors.as_deref();
        if let Some(colors) = colors {
            if colors.len() != mesh.vertices.len() {
                return Err(format!(
                    "scene mesh {mesh_id} has {} vertex colors for {} vertices",
                    colors.len(),
                    mesh.vertices.len()
                ));
            }
        }
        let triangle_vertices = if mesh.indices.is_empty() {
            mesh.vertices.len()
        } else {
            mesh.indices.len()
        };
        if triangle_vertices == 0 || triangle_vertices % 3 != 0 {
            return Err(format!("scene mesh {mesh_id} is not a triangle list"));
        }
        if mesh
            .indices
            .iter()
            .any(|index| *index as usize >= mesh.vertices.len())
        {
            return Err(format!(
                "scene mesh {mesh_id} has an index outside its vertex list"
            ));
        }
        let vertices = mesh
            .vertices
            .iter()
            .enumerate()
            .map(|(index, vertex)| {
                product_vertex(
                    vertex,
                    colors.and_then(|colors| colors.get(index)),
                    mesh.layer_weights_at(index).as_ref(),
                    mesh_id,
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        let index = count_u32(self.packet.meshes.len(), "mesh")?;
        self.packet.meshes.push(Mesh {
            vertices,
            indices: mesh.indices.clone(),
        });
        self.mesh_ids.insert(key, index);
        Ok(index)
    }

    fn push_mesh_slot(
        &mut self,
        key: u64,
        material: u32,
        instance: Instance,
        vertices: Vec<Vertex>,
        indices: Vec<u32>,
    ) -> Result<u32, String> {
        let slot = if let Some(slot) = self.slot_ids.get(&key).copied() {
            slot
        } else {
            if self.slot_order.len() >= MAX_PACKET_MESH_SLOTS {
                return Err(format!(
                    "terrain mesh slot table exceeds the {MAX_PACKET_MESH_SLOTS} slot bound"
                ));
            }
            let slot = self.slot_order.len() as u32;
            self.slot_order.push(key);
            self.slot_ids.insert(key, slot);
            slot
        };
        let capacity_vertices = vertices.len().max(3) as u32;
        let capacity_indices = indices.len().max(3).next_multiple_of(3) as u32;
        let record = self.slot_records.entry(key).or_insert_with(|| SlotRecord {
            material,
            instance,
            vertices: Vec::new(),
            indices: Vec::new(),
            capacity_vertices,
            capacity_indices,
            declared: false,
        });
        if record.declared {
            // A predeclared slot has a fixed upload window. The renderer keeps
            // over-capacity chunks on the rebuild path, so this is a contract
            // violation rather than a silent truncation.
            if vertices.len() > record.capacity_vertices as usize
                || indices.len() > record.capacity_indices as usize
            {
                return Err(format!(
                    "terrain slot {key:#x} geometry exceeds its declared capacity"
                ));
            }
        } else {
            record.capacity_vertices = record.capacity_vertices.max(capacity_vertices);
            record.capacity_indices = record.capacity_indices.max(capacity_indices);
        }
        record.material = material;
        record.instance = instance;
        record.vertices = vertices;
        record.indices = indices;
        Ok(slot)
    }

    /// Reserves every predeclared slot before any draw is encoded.
    ///
    /// The table is part of the packet topology, so a chunk load, unload or LOD
    /// upgrade only replaces geometry inside an existing slot. The renderer
    /// sizes capacities from the terrain sampling, and the packet builder
    /// refuses a slot table that exceeds the contract bound.
    fn declare_slots(&mut self, frame: &SceneRenderFrame) {
        for declaration in frame.commands.mesh_slot_declarations() {
            if self.slot_ids.contains_key(&declaration.key) {
                continue;
            }
            if self.slot_order.len() >= MAX_PACKET_MESH_SLOTS {
                break;
            }
            let slot = self.slot_order.len() as u32;
            self.slot_order.push(declaration.key);
            self.slot_ids.insert(declaration.key, slot);
            let (vertices, indices) = empty_slot_geometry();
            self.slot_records.insert(
                declaration.key,
                SlotRecord {
                    material: 0,
                    instance: Instance::new(Mat4::IDENTITY, [1.0; 4]),
                    vertices,
                    indices,
                    capacity_vertices: declaration.capacity_vertices,
                    capacity_indices: declaration.capacity_indices,
                    declared: true,
                },
            );
        }
    }

    /// Emits every retained slot into the packet so slot indices stay stable
    /// across revisions even when a chunk is not currently visible.
    fn append_mesh_slots(&mut self) {
        for key in &self.slot_order {
            let Some(record) = self.slot_records.get(key) else {
                continue;
            };
            self.packet.mesh_slots.push(raf_agb::product::MeshSlot {
                key: *key,
                vertices: record.vertices.clone(),
                indices: record.indices.clone(),
                capacity_vertices: record.capacity_vertices,
                capacity_indices: record.capacity_indices,
            });
        }
    }

    /// Geometry replacements for retained terrain slots. Returns `None` when
    /// slot membership or command order changed and the packet must rebuild.
    pub fn dynamic_mesh_slot_patches(
        &self,
        frame: &SceneRenderFrame,
    ) -> Result<Option<Vec<DynamicMeshSlotPatch>>, String> {
        if self.mesh_slot_bindings.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let mut by_source = HashMap::with_capacity(self.mesh_slot_bindings.len());
        for binding in &self.mesh_slot_bindings {
            by_source.insert(binding.source_command, *binding);
        }
        let mut patches = Vec::new();
        let mut consumed = 0usize;
        for (source_command, command) in frame.commands.commands().iter().enumerate() {
            let Some(binding) = by_source.get(&source_command) else {
                continue;
            };
            let GraphicCommand::DrawMeshSlot { mesh_id, slot_key, .. } = command else {
                return Ok(None);
            };
            if *slot_key != binding.key {
                return Ok(None);
            }
            let Some(mesh) = frame.commands.mesh_arc(*mesh_id) else {
                return Ok(None);
            };
            let Some(record) = self.slot_records.get(&binding.key) else {
                return Ok(None);
            };
            // The retained source advances only after admission. An unchanged
            // Arc cannot have changed vertices or indices while we hold it.
            if self.source.as_ref().is_some_and(|previous| {
                matches!(
                    previous.commands.commands().get(source_command),
                    Some(GraphicCommand::DrawMeshSlot { mesh_id, slot_key, .. })
                        if *slot_key == binding.key
                            && previous.commands.mesh_arc(*mesh_id)
                                .is_some_and(|old| Arc::ptr_eq(old, mesh))
                )
            }) {
                consumed += 1;
                continue;
            }
            if mesh.indices.len() > record.capacity_indices as usize
                || mesh.vertices.len() > record.capacity_vertices as usize
            {
                return Ok(None);
            }
            let vertices = mesh
                .vertices
                .iter()
                .enumerate()
                .map(|(index, vertex)| {
                    product_vertex(
                        vertex,
                        mesh.color(index).as_ref(),
                        mesh.layer_weights_at(index).as_ref(),
                        *mesh_id,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            if vertices != record.vertices || mesh.indices != record.indices {
                patches.push(DynamicMeshSlotPatch {
                    slot: binding.slot,
                    vertices,
                    indices: mesh.indices.clone(),
                });
            }
            consumed += 1;
        }
        if consumed != self.mesh_slot_bindings.len() {
            return Ok(None);
        }
        Ok(Some(patches))
    }

    /// Records geometry that the device accepted through
    /// `patch_frame_meshes`, so an idle frame does not re-upload the same slot
    /// and a later device reconstruction starts from the latest terrain.
    pub fn note_mesh_slot_patches(
        &mut self,
        frame: &SceneRenderFrame,
        patches: &[DynamicMeshSlotPatch],
    ) {
        for patch in patches {
            let Some(key) = self
                .slot_ids
                .iter()
                .find_map(|(key, slot)| (*slot == patch.slot).then_some(*key))
            else {
                continue;
            };
            if let Some(record) = self.slot_records.get_mut(&key) {
                record.vertices.clone_from(&patch.vertices);
                record.indices.clone_from(&patch.indices);
            }
        }
        if !patches.is_empty() {
            self.source = Some(frame.clone());
        }
    }

    fn append_slot_caster(
        &mut self,
        frame: &SceneRenderFrame,
        caster: &crate::shadow_frame::ShadowCaster,
        material: u32,
        local: bool,
    ) -> Result<bool, String> {
        let Some(key) = frame.commands.shadow_slot(caster) else {
            return Ok(false);
        };
        let slot = *self.slot_ids.get(&key)
            .ok_or_else(|| format!("missing shadow geometry slot {key}"))?;
        self.packet.commands.push(Command::DrawShadowSlot {
            slot,
            material,
            instance: Instance::new(caster.model, [1.; 4]),
            local,
        });
        Ok(true)
    }

    /// Retained local-shadow atlas casters. Mirrors the directional caster
    /// grouping, but uses the dedicated `DrawLocalShadowBatch` command so the
    /// executor can render the same batches under any active tile.
    fn append_local_shadow_casters(&mut self, frame: &SceneRenderFrame) -> Result<(), String> {
        let Some(local) = frame.commands.local_shadow_casters.as_ref() else {
            return Ok(());
        };
        let mut batches = Vec::<(u32, usize, Option<usize>, u32, Vec<Instance>)>::new();
        let mut batch_by_key = HashMap::new();
        for (caster_index, caster) in local.casters.iter().enumerate() {
            let frame_material = frame
                .commands
                .local_shadow_materials
                .get(caster_index)
                .copied()
                .flatten();
            let material = self.material_index(Some(frame), None, frame_material, 0)?;
            if self.append_slot_caster(frame, caster, material, true)? {
                continue;
            }
            let mesh = self.register_mesh(&caster.mesh, self.packet.meshes.len())?;
            let key = (mesh, frame_material);
            let batch = *batch_by_key.entry(key).or_insert_with(|| {
                let index = batches.len();
                batches.push((
                    mesh,
                    Arc::as_ptr(&caster.mesh) as usize,
                    frame_material,
                    material,
                    Vec::new(),
                ));
                index
            });
            batches[batch].4.push(Instance::new(caster.model, [1.; 4]));
        }
        for (mesh, mesh_identity, frame_material, material, instances) in batches {
            let count = instances.len();
            let product_command = self.packet.commands.len();
            self.packet.commands.push(Command::DrawLocalShadowBatch {
                mesh,
                material,
                instances,
            });
            self.local_shadow_bindings.push(ShadowBinding {
                product_command,
                mesh: mesh_identity,
                material: frame_material,
                count,
            });
        }
        Ok(())
    }

    fn append_shadow_casters(&mut self, frame: &SceneRenderFrame) -> Result<(), String> {        let Some(shadow) = &frame.commands.shadows else {
            return Ok(());
        };
        let mut batches = Vec::<(u32, usize, Option<usize>, u32, Vec<Instance>)>::new();
        let mut batch_by_key = HashMap::new();
        for (caster_index, caster) in shadow.geometry.casters.iter().enumerate() {
            let frame_material = shadow
                .materials
                .get(caster_index)
                .copied()
                .flatten();
            let material = self.material_index(Some(frame), None, frame_material, 0)?;
            if self.append_slot_caster(frame, caster, material, false)? {
                continue;
            }
            let mesh = self.register_mesh(&caster.mesh, self.packet.meshes.len())?;
            let key = (mesh, frame_material);
            let batch = *batch_by_key.entry(key).or_insert_with(|| {
                let index = batches.len();
                batches.push((
                    mesh,
                    Arc::as_ptr(&caster.mesh) as usize,
                    frame_material,
                    material,
                    Vec::new(),
                ));
                index
            });
            batches[batch].4.push(Instance::new(caster.model, [1.; 4]));
        }
        for (mesh, mesh_identity, frame_material, material, instances) in batches {
            let count = instances.len();
            let product_command = self.packet.commands.len();
            self.packet.commands.push(Command::DrawShadowBatch {
                mesh,
                material,
                instances,
            });
            self.shadow_bindings.push(ShadowBinding {
                product_command,
                mesh: mesh_identity,
                material: frame_material,
                count,
            });
        }
        Ok(())
    }

    fn texture_index(
        &mut self,
        frame: &SceneRenderFrame,
        texture_id: Option<usize>,
        mesh_id: usize,
    ) -> Result<Option<u32>, String> {
        let Some(texture_id) = texture_id else {
            return Ok(None);
        };
        let Some(texture) = frame.commands.texture(texture_id) else {
            return Err(format!(
                "scene mesh {mesh_id} references unknown texture {texture_id}"
            ));
        };
        let key = TextureKey {
            identity: Arc::as_ptr(texture) as usize,
            width: texture.width,
            height: texture.height,
            bytes: texture.data.len(),
        };
        if let Some(index) = self.texture_ids.get(&key) {
            return Ok(Some(*index));
        }
        let expected = (texture.width as usize)
            .checked_mul(texture.height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| {
                format!(
                    "scene texture {} has overflowing dimensions",
                    texture.source.display()
                )
            })?;
        if texture.width == 0 || texture.height == 0 || texture.data.len() != expected {
            return Err(format!(
                "scene texture {} is not a valid RGBA8 image",
                texture.source.display()
            ));
        }
        let index = count_u32(self.packet.textures.len(), "texture")?;
        let gpu_id = texture.data.revision;
        self.packet.textures.push(Texture::from_shared(
            [texture.width, texture.height],
            Arc::clone(&texture.data.rgba),
        ));
        self.packet.texture_ids.push(gpu_id);
        self.texture_ids.insert(key, index);
        Ok(Some(index))
    }

    fn material_index(
        &mut self,
        frame: Option<&SceneRenderFrame>,
        texture_id: Option<usize>,
        material_id: Option<usize>,
        mesh_id: usize,
    ) -> Result<u32, String> {
        let authored = material_id.is_some();
        let (textures, factors, params, emissive, terrain, double_sided, alpha_mode, terrain_layers) =
            match (frame, material_id) {
            (Some(frame), Some(material_id)) => {
                let material = frame
                    .commands
                    .material(material_id)
                    .copied()
                    .ok_or_else(|| {
                        format!(
                            "scene mesh {mesh_id} references unknown material {material_id}"
                        )
                    })?;
                let mut textures = [None; MATERIAL_TEXTURE_SLOTS];
                for (slot, texture) in textures.iter_mut().zip(material.textures) {
                    *slot = self.texture_index(frame, texture, mesh_id)?;
                }
                let alpha_mode = match material.alpha_mode {
                    raf_core::scene::MaterialAlphaMode::Opaque => 0,
                    raf_core::scene::MaterialAlphaMode::Mask => 1,
                    raf_core::scene::MaterialAlphaMode::Blend => 2,
                };
                (
                    textures,
                    [
                        material.metallic,
                        material.roughness,
                        material.normal_scale,
                        material.occlusion_strength,
                    ],
                    [
                        material.tiling[0],
                        material.tiling[1],
                        material.alpha_cutoff,
                        f32::from(alpha_mode),
                    ],
                    [material.emissive[0], material.emissive[1], material.emissive[2], material.reflectance],
                    material.terrain_tiling,
                    material.double_sided,
                    alpha_mode,
                    material.terrain_layers,
                )
            }
            (frame, _) => {
                let base = match frame {
                    Some(frame) => self.texture_index(frame, texture_id, mesh_id)?,
                    None => None,
                };
                let defaults = Material::default();
                (
                    [base, None, None, None, None],
                    [defaults.metallic, defaults.roughness, defaults.normal_scale, defaults.occlusion_strength],
                    [
                        defaults.tiling[0],
                        defaults.tiling[1],
                        defaults.alpha_cutoff,
                        f32::from(defaults.alpha_mode.code() as u8),
                    ],
                    [defaults.emissive[0], defaults.emissive[1], defaults.emissive[2], defaults.reflectance],
                    defaults.terrain_tiling,
                    defaults.double_sided,
                    0,
                    defaults.terrain_layers,
                )
            }
        };
        let key = ProductMaterialKey {
            textures,
            factors: factors.map(f32::to_bits),
            params: params.map(f32::to_bits),
            emissive: emissive.map(f32::to_bits),
            terrain: terrain.map(f32::to_bits),
            double_sided,
            alpha_mode,
            authored,
            terrain_layers,
        };
        if let Some(index) = self.material_ids.get(&key) {
            return Ok(*index);
        }
        let index = count_u32(self.packet.materials.len(), "material")?;
        self.packet.materials.push(Material {
            texture: textures[0],
            normal_texture: textures[1],
            metallic_roughness_texture: textures[2],
            emissive_texture: textures[3],
            occlusion_texture: textures[4],
            // The per-instance tint already carries the scene color. The
            // encoder multiplies both, so a white material avoids tinting twice.
            tint: [1.0; 4],
            reflectance: emissive[3],
            metallic: factors[0],
            roughness: factors[1],
            normal_scale: factors[2],
            emissive: [emissive[0], emissive[1], emissive[2]],
            occlusion_strength: factors[3],
            alpha_mode: match alpha_mode {
                1 => raf_agb::product::MaterialAlphaMode::Mask,
                2 => raf_agb::product::MaterialAlphaMode::Blend,
                _ => raf_agb::product::MaterialAlphaMode::Opaque,
            },
            alpha_cutoff: params[2],
            double_sided,
            tiling: [params[0], params[1]],
            authored,
            terrain_layers,
            terrain_tiling: terrain,
        });
        self.material_ids.insert(key, index);
        Ok(index)
    }

    fn push_screen_triangles(
        &mut self,
        triangles: &[BasicScreenTriangle],
        extent: [u32; 2],
        _placement: Option<[f32; 4]>,
        command: usize,
    ) -> Result<(), String> {
        let [width, height] = extent;
        if width == 0 || height == 0 {
            return Err(format!(
                "scene frame command {command}: screen triangles need a non-zero target extent"
            ));
        }
        if triangles.is_empty() {
            return Err(format!(
                "scene frame command {command}: screen triangle batch is empty"
            ));
        }
        let material = self.material_index(None, None, None, 0)?;
        let mut vertices = Vec::with_capacity(triangles.len() * 3);
        for triangle in triangles {
            let rgba = linear_rgba(triangle.color);
            use super::command_list::ScreenCoverage;
            let normalize = |p: [f32; 2]| [p[0] / width as f32, p[1] / height as f32];
            for (index, [x, y]) in triangle.points.into_iter().enumerate() {
                if !x.is_finite() || !y.is_finite() {
                    return Err(format!(
                        "scene frame command {command}: screen triangle points are not finite"
                    ));
                }
                vertices.push(Vertex {
                    // Screen triangles are a scene-group batch, so the scene
                    // viewport maps their clip space into the canvas rectangle.
                    position: [
                        2.0 * x / width as f32 - 1.0,
                        1.0 - 2.0 * y / height as f32,
                        0.0,
                    ],
                    uv: [0.0; 2],
                    rgba,
                    normal: [0.0; 3],
                    uv1: [0.0; 2],
                    layer_weights: [0.0; 4],
                });
                let vertex = vertices.last_mut().expect("screen vertex");
                match triangle.coverage {
                    ScreenCoverage::Fill => {}
                    ScreenCoverage::Stroke {
                        start,
                        end,
                        width: diameter,
                        second,
                    } => {
                        if !start
                            .into_iter()
                            .chain(end)
                            .chain([diameter])
                            .all(f32::is_finite)
                            || diameter <= 0.
                        {
                            return Err(format!("scene frame command {command}: invalid stroke"));
                        }
                        let [x, y] = normalize(start);
                        vertex.normal = [x, y, 5.];
                        vertex.uv1 = normalize(end);
                        let [rx, ry] = normalize([diameter * 0.5; 2]);
                        vertex.layer_weights = [rx, ry, 0., 0.];
                        vertex.uv = (if second {
                            [[-1., 1.], [1., -1.], [-1., -1.]]
                        } else {
                            [[-1., 1.], [1., 1.], [1., -1.]]
                        })[index];
                    }
                    ScreenCoverage::Outline => {
                        let [a, b, c] = triangle.points.map(normalize);
                        vertex.normal = [a[0], a[1], 6.];
                        vertex.uv1 = b;
                        vertex.layer_weights = [c[0], c[1], 0., 0.];
                    }
                }
            }
        }
        self.pixel_extent_used = true;
        self.packet
            .commands
            .push(Command::DrawScreenTriangleBatch { vertices, material });
        Ok(())
    }
}

/// Appends an RGBA CPU canvas as one image quad inside `rect`.
///
/// The CPU rasterizer is the recovery path, so its output must compose through
/// the same packet as a native scene. `rect` is the normalized target rect and
/// `size` is the pixel size of `pixels`.
pub fn append_cpu_canvas(
    packet: &mut ProductPacket,
    rect: [f32; 4],
    pixels: &[u8],
    size: [u32; 2],
) -> Result<u32, String> {
    if size[0] == 0 || size[1] == 0 {
        return Err("CPU canvas has a zero dimension".to_string());
    }
    let expected = (size[0] as usize)
        .checked_mul(size[1] as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| "CPU canvas dimensions overflow".to_string())?;
    if pixels.len() != expected {
        return Err(format!(
            "CPU canvas has {} bytes, expected {expected} for {}x{} RGBA",
            pixels.len(),
            size[0],
            size[1]
        ));
    }
    if !rect.iter().all(|value| value.is_finite()) || rect[2] <= 0.0 || rect[3] <= 0.0 {
        return Err("CPU canvas target rect is invalid".to_string());
    }
    let texture = count_u32(packet.textures.len(), "texture")?;
    packet.textures.push(Texture::new(size, pixels.to_vec()));
    packet
        .commands
        .push(Command::Paint(raf_agb::product::Paint::Image {
            quad: raf_agb::product::PaintQuad {
                rect,
                clip: [0.0, 0.0, 1.0, 1.0],
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                color: [1.0; 4],
            },
            texture,
        }));
    Ok(texture)
}

/// Shadow casters grouped exactly like [`ProductFrameBuilder::append_shadow_casters`].
/// The pointer is the retained mesh identity; it remains stable while the
/// renderer's shadow geometry is reused.
fn shadow_instance_groups(frame: &SceneRenderFrame) -> Vec<(usize, Option<usize>, Vec<Instance>)> {
    let Some(shadow) = &frame.commands.shadows else {
        return Vec::new();
    };
    let mut groups = Vec::<(usize, Option<usize>, Vec<Instance>)>::new();
    let mut group_by_key = HashMap::new();
    for (caster_index, caster) in shadow.geometry.casters.iter().enumerate() {
        if frame.commands.shadow_slot(caster).is_some() {
            continue;
        }
        let mesh = Arc::as_ptr(&caster.mesh) as *const () as usize;
        let material = shadow.materials.get(caster_index).copied().flatten();
        let key = (mesh, material);
        let index = *group_by_key.entry(key).or_insert_with(|| {
            let index = groups.len();
            groups.push((mesh, material, Vec::new()));
            index
        });
        groups[index].2.push(Instance::new(caster.model, [1.; 4]));
    }
    groups
}

/// Local-shadow casters grouped exactly like
/// [`ProductFrameBuilder::append_local_shadow_casters`].
fn local_shadow_instance_groups(
    frame: &SceneRenderFrame,
) -> Vec<(usize, Option<usize>, Vec<Instance>)> {
    let Some(local) = &frame.commands.local_shadow_casters else {
        return Vec::new();
    };
    let mut groups = Vec::<(usize, Option<usize>, Vec<Instance>)>::new();
    let mut group_by_key = HashMap::new();
    for (caster_index, caster) in local.casters.iter().enumerate() {
        if frame.commands.shadow_slot(caster).is_some() {
            continue;
        }
        let mesh = Arc::as_ptr(&caster.mesh) as *const () as usize;
        let material = frame
            .commands
            .local_shadow_materials
            .get(caster_index)
            .copied()
            .flatten();
        let key = (mesh, material);
        let index = *group_by_key.entry(key).or_insert_with(|| {
            let index = groups.len();
            groups.push((mesh, material, Vec::new()));
            index
        });
        groups[index].2.push(Instance::new(caster.model, [1.; 4]));
    }
    groups
}

/// Camera, lighting, sky, and shadow state for the scene half of the frame.
///
/// The product encoder folds `environment.ambient` into `light.w` and
/// `environment.exposure_ev` into the `.exp2()` scale of the environment
/// uniform. Colors handed over here are linear and are never pre-exposed: the
/// shader applies exposure exactly once.
///
/// Authored ambient travels as `ambient_tint * light.w`. The shader stores the
/// scalar fraction in `light.w`, so the authored ambient color is split into
/// its Rec.709 luminance (clamped to the contract's 0..1 range) and a tint
/// normalized by that fraction. When the luminance exceeds one, the fraction
/// saturates and the normalized tint carries the excess radiance, so the
/// product still reconstructs the authored ambient.
pub fn scene_frame_uniforms(frame: &SceneRenderFrame) -> FrameUniforms {
    let mut uniforms = FrameUniforms::default();
    uniforms.camera = Camera {
        view_projection: frame.view_proj,
        world_position: frame.commands.camera_eye,
    };
    uniforms.light.toward_light = frame.light_dir.try_normalize().unwrap_or(Vec3::Y);
    if let Some(environment) = frame.commands.environment.as_ref().filter(|environment| {
        environment.settings.mode == raf_core::environment::EnvironmentMode::Scene
    }) {
        uniforms.light.toward_light = environment
            .sun_direction
            .try_normalize()
            .unwrap_or(uniforms.light.toward_light);
        let sun = environment.sun;
        if sun.is_finite() && sun.min_element() >= 0.0 {
            uniforms.light.color = sun.to_array();
        }
        let ambient = environment.ambient;
        if ambient.is_finite() && ambient.min_element() >= 0.0 {
            let fraction = ambient_luminance(ambient).clamp(0.0, 1.0);
            uniforms.environment.ambient = fraction;
            let tint = if fraction > 0.0 {
                ambient / fraction
            } else {
                Vec3::ZERO
            };
            uniforms.environment.ambient_tint = if tint.is_finite() && tint.min_element() >= 0.0 {
                tint.to_array()
            } else {
                [0.0; 3]
            };
        } else {
            // Keep malformed authored ambient out of the shader entirely.
            uniforms.environment.ambient = 0.0;
            uniforms.environment.ambient_tint = [0.0; 3];
        }
        uniforms.environment.authored =
            environment.settings.mode == raf_core::environment::EnvironmentMode::Scene;
        uniforms.environment.improved = environment.improved();
        uniforms.environment.color_grade = environment.color_grade();
        if environment.settings.sun.toon_enabled {
            let steps = environment.settings.sun.toon_steps;
            if steps.is_finite() {
                uniforms.environment.toon_steps = steps.clamp(0.0, 6.0);
            }
            // Soft transitions are an improved-only control. Current keeps its
            // hard quantization, matching the CPU raster path.
            let softness = environment.settings.sun.toon_softness;
            uniforms.environment.toon_softness =
                if uniforms.environment.improved && softness.is_finite() {
                    softness.clamp(0.0, 1.0)
                } else {
                    0.0
                };
        }
        if uniforms.environment.improved {
            let exposure = environment.exposure();
            if exposure.is_finite() && exposure > 0.0 {
                uniforms.environment.exposure_ev = exposure.log2().clamp(-16.0, 16.0);
            }
        }
    }
    if let Some(shadow) = frame
        .commands
        .shadows
        .as_ref()
        .filter(|shadow| shadow.settings.enabled)
    {
        uniforms.shadows = Some(raf_agb::product::ShadowUniforms {
            light_view_projection: shadow.geometry.view_projection,
            bias: shadow.settings.bias / (8.0 * shadow.settings.distance),
            resolution: shadow.geometry.resolution,
            depth_key: shadow.geometry.key,
            distance: shadow.settings.distance,
            strength: shadow.settings.strength,
            slope_bias_per_texel: shadow
                .geometry
                .normalized_texel_bias(shadow.geometry.resolution)
                * if shadow.settings.soft_filter {
                    1.5
                } else {
                    0.85
                },
            filter_taps: if !shadow.settings.soft_filter {
                1
            } else if shadow.improved {
                9
            } else {
                4
            },
        });
    }
    uniforms.entity_lights = frame.commands.entity_lights.words;
    uniforms.entity_light_counts[0] = frame.commands.entity_lights.count as f32;
    // z/w store compact linear sky and ground radiance for glossy materials.
    // Zero retains the previous neutral environment on older packets.
    if let Some(env) = frame.commands.environment.as_ref().filter(|e| e.improved() && e.settings.sky_reflections) {
        // The sign enables thin-glass shading. The magnitude is the exact
        // 24-bit sky payload and remains lossless on all shader targets.
        let sky = pack_radiance(env.sky_top);
        uniforms.entity_light_counts[2] = if env.settings.thin_glass { -sky.max(1.) } else { sky };
        uniforms.entity_light_counts[3] = pack_radiance(env.sky_ground);
    }
    uniforms.entity_light_counts[1] = frame.commands.time_seconds.max(0.0);
    uniforms.clusters = std::sync::Arc::clone(&frame.commands.entity_lights.cluster.gpu);
    uniforms.baked = std::sync::Arc::clone(&frame.commands.baked.gpu);
    // Selection is frame state. The records always travel with the uniform so
    // a changed slot allocation updates without a packet rebuild.
    let mut local_shadow_records = [[0.0f32; 4]; raf_agb::LOCAL_SHADOW_RECORD_VECS];
    if let Some(local) = frame.commands.local_shadows.as_ref() {
        local_shadow_records = local.records;
        uniforms.local_shadow_key = local.content_key;
    }
    uniforms.local_shadows = local_shadow_records;
    uniforms.near_cascade = frame.commands.environment.as_ref().is_some_and(|env| env.settings.near_cascade);
    if let Some(env) = frame.commands.environment.as_ref().filter(|env| env.improved()) {
        uniforms.screen_lighting = raf_agb::ScreenLighting {
            floor_mm: env.settings.planar_reflections.then(|| (env.settings.reflection_height * 1000.).round() as i32),
            ssao: env.settings.ssao,
            screen_gi: env.settings.screen_gi,
            volumetric_fog: env.settings.volumetric_fog,
        };
    }
    uniforms.auto_exposure = frame.commands.environment.as_ref().is_some_and(|env| env.settings.auto_exposure);
    uniforms.temporal = frame.commands.environment.as_ref().is_some_and(|env| env.improved() && env.settings.temporal);
    uniforms.scene_filter = frame.commands.optimized_improved
        && frame.commands.environment.as_ref().is_none_or(|env| env.settings.edge_filter);
    uniforms
}

/// RGB 8:8:8 in an exact float integer, square-root encoding over [0,4].
fn pack_radiance(rgb: Vec3) -> f32 {
    let [r,g,b] = rgb.to_array().map(|v| (v.clamp(0., 4.).sqrt() * 127.5).round() as u32);
    (r | (g << 8) | (b << 16)) as f32
}

/// Rec.709 relative luminance, used only to split an authored ambient color
/// into the product contract's scalar fraction and a normalized tint.
fn ambient_luminance(color: Vec3) -> f32 {
    color.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

/// Hand the scene-led packet to the product device. The caller owns the
/// device, output, and surface. A repeated revision costs no upload and no
/// rebuild; a new revision or a reconstructed device materializes the packet
/// from the builder's retained source.
pub fn prepare_product_scene<B: Backend>(
    device: &mut ProductDevice<B>,
    builder: &mut ProductFrameBuilder,
) -> Result<PacketHandle, String> {
    prepare_product_packet(device, builder, "scene")
}

/// Generic retained-packet handoff for any builder key. Layered compositors use
/// it for the scene and UI halves so each role reports its own failure.
pub fn prepare_product_packet<B: Backend>(
    device: &mut ProductDevice<B>,
    builder: &mut ProductFrameBuilder,
    role: &str,
) -> Result<PacketHandle, String> {
    let key = builder.key();
    let revision = builder.revision();
    let mut failure = None;
    let prepared = device.prepare(key, revision, || match builder.handoff_packet() {
        Ok(packet) => packet,
        Err(cause) => {
            failure = Some(cause);
            ProductPacket::default()
        }
    });
    match prepared {
        Ok(handle) => {
            if let Some(cause) = failure {
                let _ = device.release(handle);
                Err(cause)
            } else {
                Ok(handle)
            }
        }
        Err(error) => Err(failure
            .unwrap_or_else(|| format!("product device rejected the {role} packet: {error}"))),
    }
}

/// Shared sRGB-byte to linear-float conversion. The basic GPU executors and
/// the product encoder must agree on color so a backend change is invisible.
pub(crate) fn linear_rgba(color: [u8; 4]) -> [f32; 4] {
    [
        crate::post_process::srgb_to_linear(color[0] as f32 / 255.0),
        crate::post_process::srgb_to_linear(color[1] as f32 / 255.0),
        crate::post_process::srgb_to_linear(color[2] as f32 / 255.0),
        color[3] as f32 / 255.0,
    ]
}

fn product_pipeline(kind: BasicPipelineKind) -> Result<Pipeline, String> {
    Ok(match kind {
        BasicPipelineKind::FlatColor => Pipeline::SCENE,
        BasicPipelineKind::FlatColorTwoSided => Pipeline::SCENE_TWO_SIDED,
        BasicPipelineKind::PbrLit => Pipeline::LIT,
        BasicPipelineKind::PbrLitTwoSided => Pipeline::LIT_TWO_SIDED,
        BasicPipelineKind::XRay => Pipeline::OVERLAY,
        BasicPipelineKind::UnlitWireframe => {
            return Err(
                "scene pipeline UnlitWireframe has no product topology: wireframes are recorded \
                 as line batches"
                    .to_string(),
            );
        }
        // World-space retained UI is a textured quad. It keeps straight alpha
        // and disables depth, which is exactly the product overlay pipeline.
        BasicPipelineKind::UiSurface | BasicPipelineKind::UiSurfaceOverlay => Pipeline::OVERLAY,
        BasicPipelineKind::Particle => Pipeline::PARTICLE,
    })
}

/// Resolves the sky backdrop of one scene frame, or `None` when the
/// environment is absent or neutral. Moon direction and radiance are baked into
/// the sky vertex stream, so a disabled moon collapses to fixed values; the
/// sun, sky colors, halo, haze, stars and cloud cover are later patched through
/// the single sky instance without rebuilding the scene packet.
fn sky_backdrop(frame: &SceneRenderFrame) -> Option<SkyBackdrop> {
    let environment = frame.commands.environment.as_ref()?;
    if environment.settings.mode != raf_core::environment::EnvironmentMode::Scene {
        return None;
    }
    let improved = environment.improved();
    let map = |color: Vec3| -> [f32; 4] {
        let [red, green, blue] = color.to_array();
        [red, green, blue, 1.0]
    };
    let solid = environment.settings.sky.mode == raf_core::environment::SkyMode::Solid;
    let zenith = map(environment.sky_top);
    let (horizon, ground) = if solid {
        (zenith, zenith)
    } else {
        (map(environment.sky_horizon), map(environment.sky_ground))
    };
    let sun = environment.settings.sun;
    let sun_disk_cos = if sun.enabled && sun.disk_visible && environment.sun_direction.y > 0.0 {
        sun.angular_radius.cos()
    } else {
        1.0
    };
    let stars = environment.settings.sky;
    let moon_visible = environment
        .moon
        .to_array()
        .into_iter()
        .any(|value| value.abs() > 1.0e-4);
    let (moon_direction, moon_radiance, moon_cos) = if moon_visible {
        (
            environment.moon_direction.to_array(),
            environment.moon.to_array(),
            environment.moon_cos,
        )
    } else {
        ([0.0, 1.0, 0.0], [0.0, 0.0, 0.0], 1.0)
    };
    Some(SkyBackdrop {
        cloud_cover: if solid { 0. } else { stars.cloud_cover },
        zenith,
        horizon,
        ground,
        haze: if improved {
            environment.haze.clamp(0.0, 1.0)
        } else {
            0.0
        },
        texture: None,
        sun_disk_cos,
        moon_direction,
        moon_radiance,
        moon_cos,
        halo: if improved {
            environment.halo_strength.clamp(0.0, 1.0)
        } else {
            0.0
        },
        halo_cos: environment.halo_cos,
        stars_density: if stars.stars_enabled {
            environment.stars_density.clamp(0.0, 1.0)
        } else {
            0.0
        },
        stars_intensity: if stars.stars_enabled {
            let visibility = if stars.stars_link_night {
                environment.night_factor
            } else {
                1.0
            };
            (environment.stars_intensity * visibility).clamp(0.0, 4.0)
        } else {
            0.0
        },
    })
}

/// Instance payload the product encoder bakes for a sky backdrop. Patching it
/// replaces colors, sun disk, halo, haze, stars and cloud cover in place.
fn sky_instance(sky: &SkyBackdrop) -> Instance {
    let texture = f32::from(sky.texture.is_some());
    let transform = Mat4::from_cols_array_2d(&[
        sky.zenith,
        sky.horizon,
        sky.ground,
        [sky.haze, sky.sun_disk_cos, sky.halo, sky.halo_cos],
    ]);
    Instance::new(
        transform,
        [
            sky.stars_density,
            sky.stars_intensity,
            texture,
            sky.cloud_cover,
        ],
    )
}

fn product_instance(transform: Mat4, color: [u8; 4], mesh_id: usize) -> Result<Instance, String> {
    if !transform.is_finite() {
        return Err(format!(
            "scene mesh {mesh_id} has a non-finite instance transform"
        ));
    }
    Ok(Instance::new(transform, linear_rgba(color)))
}

fn product_vertex(
    vertex: &BasicVertex,
    color: Option<&[f32; 4]>,
    layers: Option<&[f32; 4]>,
    mesh_id: usize,
) -> Result<Vertex, String> {
    if !vertex.position.is_finite()
        || !vertex.normal.is_finite()
        || !vertex.uv.iter().all(|value| value.is_finite())
        || !vertex.uv1.iter().all(|value| value.is_finite())
    {
        return Err(format!("scene mesh {mesh_id} has non-finite vertex data"));
    }
    let rgba = color.copied().unwrap_or([1.0; 4]);
    if !rgba.iter().all(|value| value.is_finite()) {
        return Err(format!(
            "scene mesh {mesh_id} has a non-finite vertex color"
        ));
    }
    let layer_weights = layers.copied().unwrap_or([0.0; 4]);
    if !layer_weights.iter().all(|value| value.is_finite()) {
        return Err(format!(
            "scene mesh {mesh_id} has non-finite terrain layer weights"
        ));
    }
    Ok(Vertex {
        position: vertex.position.to_array(),
        uv: vertex.uv,
        rgba,
        normal: vertex.normal.to_array(),
        uv1: vertex.uv1,
        layer_weights,
    })
}

fn product_line(line: &BasicLine, no_depth_test: bool, command: usize) -> Result<Line, String> {
    if !line.start.is_finite() || !line.end.is_finite() {
        return Err(format!(
            "scene frame command {command}: line endpoints are not finite"
        ));
    }
    if !line.width.is_finite() || line.width <= 0.0 {
        return Err(format!(
            "scene frame command {command}: line width {} is invalid",
            line.width
        ));
    }
    if !line.depth_bias.is_finite() {
        return Err(format!(
            "scene frame command {command}: line depth bias is not finite"
        ));
    }
    Ok(Line {
        start: line.start.to_array(),
        end: line.end.to_array(),
        rgba: linear_rgba(line.color),
        width_px: line.width,
        no_depth_test,
        depth_bias: line.depth_bias,
    })
}

fn product_grid(y: f32, spacing: f32, no_depth_test: bool, command: usize) -> Result<Grid, String> {
    if !y.is_finite() || !spacing.is_finite() || spacing <= 0.0 {
        return Err(format!(
            "scene frame command {command}: grid position or spacing is invalid"
        ));
    }
    Ok(Grid {
        y,
        spacing,
        no_depth_test,
    })
}

/// Product vertices matching [`BasicMesh::degenerate`], used to seed a
/// predeclared slot before its first chunk arrives.
fn empty_slot_geometry() -> (Vec<Vertex>, Vec<u32>) {
    let mesh = crate::api_graphic_basic::mesh::BasicMesh::degenerate();
    let vertices = mesh
        .vertices
        .iter()
        .enumerate()
        .map(|(index, vertex)| {
            product_vertex(vertex, None, mesh.layer_weights_at(index).as_ref(), 0)
                .expect("the degenerate slot mesh is always valid")
        })
        .collect();
    (vertices, mesh.indices)
}

fn count(value: usize) -> u32 {
    value.min(u32::MAX as usize) as u32
}

fn count_u32(value: usize, table: &str) -> Result<u32, String> {
    u32::try_from(value).map_err(|_| format!("scene packet {table} table exceeds u32"))
}

#[cfg(test)]
mod tests;

