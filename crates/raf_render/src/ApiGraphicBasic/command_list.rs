use std::path::PathBuf;
use std::sync::Arc;

use crate::api_graphic_basic::mesh::BasicMesh;
use crate::api_graphic_basic::mesh_material::{MeshMaterial, MeshMaterialKey};
use crate::api_graphic_basic::pipeline::BasicPipelineKind;
use crate::texture::CpuTexture;
use glam::{Mat4, Vec3};

/// Backend-neutral line instance recorded by a scene or CAD surface.
///
/// `width` is expressed in target pixels. The active GPU and CPU executors
/// consume the same data so debug geometry does not change appearance when a
/// device falls back to software rendering.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BasicLine {
    pub start: Vec3,
    pub end: Vec3,
    pub color: [u8; 4],
    pub width: f32,
    /// Offset in normalized 0..1 depth, clamped after geometric clipping.
    /// X-ray helpers should use zero; disabling depth test does not disable clipping.
    pub depth_bias: f32,
}

/// A filled screen-space triangle used by renderer-owned overlays such as
/// transform gizmo arrowheads.
///
/// Coordinates are target pixels with a top-left origin. Keeping this
/// primitive in the backend-neutral command list lets the GPU path and the
/// CPU recovery path render the same billboard geometry without exposing
/// WGPU details to the editor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BasicScreenTriangle {
    pub coverage: ScreenCoverage,
    pub points: [[f32; 2]; 3],
    pub color: [u8; 4],
}

/// Internal edges of a triangle fan must stay opaque. Explicit outlines and
/// strokes carry the analytic primitive instead of guessing from the mesh.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ScreenCoverage {
    #[default]
    Fill,
    Outline,
    Stroke {
        start: [f32; 2],
        end: [f32; 2],
        width: f32,
        second: bool,
    },
}

impl BasicScreenTriangle {
    fn hash_coverage(&self, mut mix: impl FnMut(u64)) {
        match self.coverage {
            ScreenCoverage::Fill => mix(0),
            ScreenCoverage::Outline => mix(1),
            ScreenCoverage::Stroke {
                start,
                end,
                width,
                second,
            } => {
                mix(2 + u64::from(second));
                for f in start.into_iter().chain(end).chain([width]) {
                    mix(f.to_bits() as u64);
                }
            }
        }
    }
}

/// Per-instance transform and tint for a shared mesh batch.
///
/// The command list owns the small instance records, while the GPU executor
/// reuses a bounded vertex buffer slot instead of creating one buffer per
/// object or per frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BasicMeshInstance {
    pub transform: Mat4,
    pub color: [u8; 4],
}

/// Individual drawing and configuration commands.
#[derive(Debug, Clone)]
pub enum GraphicCommand {
    /// Clear the framebuffer or screen target with a specified color.
    Clear { r: u8, g: u8, b: u8, a: u8 },
    /// Bind a specific rendering pipeline.
    SetPipeline(BasicPipelineKind),
    /// Receiver state separates incompatible batches without modifying their instances.
    SetShadowReceiver(bool),
    /// Draw a 3D indexed mesh.
    DrawMesh {
        /// ID of the registered mesh to draw.
        mesh_id: usize,
        /// Model transformation matrix.
        transform: Mat4,
        /// Color tint (RGBA).
        color: [u8; 4],
        /// Frame-local base-color image, when the material has one.
        texture_id: Option<usize>,
        /// Frame-local material description. `None` keeps the legacy
        /// color + base-color-texture path authoritative.
        material: Option<usize>,
    },
    /// Draw a mesh through a retained fixed geometry slot. `slot_key` is
    /// stable across frames (terrain node plus chunk coordinate), so the
    /// product device can replace vertices/indices in place.
    DrawMeshSlot {
        mesh_id: usize,
        transform: Mat4,
        color: [u8; 4],
        texture_id: Option<usize>,
        material: Option<usize>,
        slot_key: u64,
    },
    /// Draw several transforms of one registered mesh in a single instanced
    /// call when the backend supports it.
    DrawMeshBatch {
        mesh_id: usize,
        texture_id: Option<usize>,
        material: Option<usize>,
        instances: Vec<BasicMeshInstance>,
    },
    /// Draw a 3D line.
    DrawLine {
        /// Starting point.
        start: Vec3,
        /// Ending point.
        end: Vec3,
        /// Color (RGBA).
        color: [u8; 4],
        /// Line thickness.
        width: f32,
        /// Bypass the depth test (renders on top of everything).
        no_depth_test: bool,
        /// Additional depth bias applied after projection.
        depth_bias: f32,
    },
    /// A contiguous batch of lines that shares the depth-test mode.
    DrawLineBatch {
        lines: Vec<BasicLine>,
        no_depth_test: bool,
    },
    /// Draw filled screen-space overlay triangles.
    DrawScreenTriangleBatch { triangles: Vec<BasicScreenTriangle> },
    /// Draw the coordinate grid.
    DrawGrid {
        /// Height of the grid on the Y axis.
        grid_y: f32,
        /// Spacing between major grid lines.
        spacing: f32,
        /// Bypass the depth test.
        no_depth_test: bool,
    },
}

/// True for commands owned by transient editor overlays (gizmos, selection
/// outlines, helpers, the 3D grid and screen-space gizmo triangles).
///
/// These commands change with the object being manipulated, not with the
/// retained world topology. Layered editor composition draws them in their own
/// packet so a moving handle never re-uploads the static scene.
pub fn is_transient_overlay(command: &GraphicCommand) -> bool {
    matches!(
        command,
        GraphicCommand::DrawLine { .. }
            | GraphicCommand::DrawLineBatch { .. }
            | GraphicCommand::DrawScreenTriangleBatch { .. }
            | GraphicCommand::DrawGrid { .. }
    )
}

/// Backend-neutral work totals recorded for one scene frame.
///
/// These counters are derived from the retained command list before a backend
/// executes it, so CPU and GPU diagnostics describe the same submitted work.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BasicCommandStats {
    pub command_count: u32,
    pub mesh_instances: u32,
    pub line_instances: u32,
    pub overlay_triangles: u32,
}

/// One predeclared stable geometry slot.
///
/// Terrain streaming reserves its whole slot table up front so loading,
/// unloading or upgrading a chunk patches an existing draw instead of
/// changing packet topology. `capacity_*` is the fixed worst case for the
/// slot's LOD; a chunk that would exceed it is left out of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeshSlotDeclaration {
    pub key: u64,
    pub capacity_vertices: u32,
    pub capacity_indices: u32,
}

fn mix_material(hash: &mut u64, material: &MeshMaterial) {
    let mut mix = |value: u64| {
        *hash = (*hash ^ value).wrapping_mul(0x0000_0100_0000_01b3);
    };
    mix(u64::from(material.terrain_layers));
    for value in material.terrain_tiling {
        mix(u64::from(value.to_bits()));
    }
    mix(match material.alpha_mode {
        raf_core::scene::MaterialAlphaMode::Opaque => 0,
        raf_core::scene::MaterialAlphaMode::Mask => 1,
        raf_core::scene::MaterialAlphaMode::Blend => 2,
    });
    for value in [
        material.alpha_cutoff,
        material.reflectance,
        material.metallic,
        material.roughness,
        material.normal_scale,
        material.occlusion_strength,
        material.tiling[0],
        material.tiling[1],
        material.emissive[0],
        material.emissive[1],
        material.emissive[2],
    ] {
        mix(u64::from(value.to_bits()));
    }
    mix(u64::from(material.double_sided));
    for texture in material.textures {
        mix(texture.map(|id| id as u64).unwrap_or(u64::MAX));
    }
}

/// The renderer registers resources in draw order. Save the table lengths at
/// the first alpha draw so later material permutations cannot dirty the world.
#[derive(Clone, Copy, Debug)]
struct OrderedStart {
    command: usize,
    meshes: usize,
    textures: usize,
    materials: usize,
    pipeline: BasicPipelineKind,
    receiver: bool,
}

/// Accumulator of drawing commands that represents a single frame's rendering pipeline instructions.
#[derive(Debug, Clone)]
pub struct BasicCommandList {    /// World-space camera position supplied by the scene producer.
    pub camera_eye: glam::Vec3,
    /// Scene-only presentation; independent from Neutral lighting and never applied to RafUI/CAD.
    pub optimized_improved: bool,
    /// Small frame state shared by GPU and CPU executors; absent in neutral mode.
    pub environment: Option<crate::environment_frame::EnvironmentFrame>,
    pub shadows: Option<crate::shadow_frame::ShadowFrame>,
    pub shadow_budget_exceeded: bool,
    /// Retained caster list for the bounded local spot-shadow atlas. The list
    /// is independent of which lights are selected, so changing selection
    /// never changes packet topology.
    pub local_shadow_casters: Option<std::sync::Arc<crate::local_shadow_frame::LocalShadowCasterFrame>>,
    /// Frame-local material row per retained local-shadow caster. Only Mask
    /// casters carry one; the row is aligned with `local_shadow_casters`.
    pub local_shadow_materials: Vec<Option<usize>>,
    pub local_shadow_budget_exceeded: bool,
    /// Frame-only local shadow selection and atlas records.
    pub local_shadows: Option<std::sync::Arc<crate::local_shadow_frame::LocalShadowFrame>>,
    /// Allows the compositor to retain static scene resources and patch only
    /// dynamic instance data. Disable it to force a full packet rebuild while
    /// diagnosing a renderer issue.
    pub packet_reuse: bool,
    /// Keep lines and screen triangles interleaved with meshes when their
    /// relative paint order defines the image (e.g. board material and pads).
    pub(crate) preserve_paint_order: bool,
    /// Monotonic frame time in seconds for shader passes that consume time
    /// (highlight pulse). Frame state only: never part of a material row or
    /// the retained packet identity.
    pub time_seconds: f32,
    /// Bounded local point/spot lights for this frame.
    pub entity_lights: crate::entity_lights_frame::EntityLightFrame,
    /// Fixed-slot baked lightmaps/probes selected for this frame. This is
    /// frame state, never part of the retained packet topology.
    pub baked: crate::baked_lighting::BakedLightingFrame,
    /// Baked slot per command ordinal. Zero means the dynamic-only path.
    baked_slots: std::collections::HashMap<usize, u32>,
    /// Frame-local ids of the four fixed terrain layer base-color textures.
    terrain_layers: Option<[Option<usize>; 4]>,
    /// Predeclared stable geometry slots, in deterministic declaration order.
    slot_declarations: Vec<MeshSlotDeclaration>,
    commands: Vec<GraphicCommand>,
    meshes: Vec<Arc<BasicMesh>>,
    textures: Vec<Arc<CpuTexture>>,
    materials: Vec<MeshMaterial>,
    texture_ids: std::collections::HashMap<PathBuf, usize>,
    mesh_ids: std::collections::HashMap<usize, usize>,
    slot_mesh_ids: std::collections::HashMap<u64, usize>,
    // Only slots with a recorded draw can supply shadow geometry.
    drawn_slots: std::collections::HashMap<usize, u64>,
    material_ids: std::collections::HashMap<MeshMaterialKey, usize>,
    mesh_cacheable: Vec<bool>,
    current_pipeline: BasicPipelineKind,
    ordered: Option<OrderedStart>,
    shadow_receiver: bool,
}

impl Default for BasicCommandList {
    fn default() -> Self {
        Self::new()
    }
}

impl BasicCommandList {
    /// Create an empty command list.
    pub fn new() -> Self {
        Self::with_capacity(0, 0)
    }

    /// Create a frame command list with bounded capacity hints from the
    /// renderer's visible-set projection.
    pub fn with_capacity(command_capacity: usize, mesh_capacity: usize) -> Self {
        Self {
            camera_eye: glam::Vec3::ZERO,
            optimized_improved: false,
            environment: None,
            shadows: None,
            shadow_budget_exceeded: false,
            local_shadow_casters: None,
            local_shadow_materials: Vec::new(),
            local_shadow_budget_exceeded: false,
            local_shadows: None,
            packet_reuse: true,
            preserve_paint_order: false,
            time_seconds: 0.0,
            entity_lights: Default::default(),
            baked: crate::baked_lighting::BakedLightingFrame::default(),
            baked_slots: std::collections::HashMap::new(),
            terrain_layers: None,
            slot_declarations: Vec::new(),
            commands: Vec::with_capacity(command_capacity),
            meshes: Vec::with_capacity(mesh_capacity),
            textures: Vec::new(),
            materials: Vec::new(),
            texture_ids: std::collections::HashMap::new(),
            mesh_ids: std::collections::HashMap::with_capacity(mesh_capacity),
            slot_mesh_ids: std::collections::HashMap::new(),
            drawn_slots: std::collections::HashMap::new(),
            material_ids: std::collections::HashMap::new(),
            mesh_cacheable: Vec::with_capacity(mesh_capacity),
            current_pipeline: BasicPipelineKind::FlatColor,
            ordered: None,
            shadow_receiver: true,
        }
    }

    /// Stable content hash for compositor packet reuse. Camera matrices and
    /// environment uniforms are intentionally excluded: they are frame
    /// uniforms and do not require rebuilding or re-uploading scene geometry.
    pub fn content_hash(&self) -> u64 {
        self.content_hash_impl(true, None)
    }

    /// Content hash of the retained world packet when transient overlays are
    /// composed separately. Keeps mesh transforms so non-patchable backends
    /// still rebuild when an object moves, but ignores gizmo/selection lines.
    pub fn packet_content_hash(&self) -> u64 {
        self.content_hash_impl(false, None)
    }

    fn content_hash_impl(&self, include_overlays: bool, ordered: Option<OrderedStart>) -> u64 {
        let commands = &self.commands[ordered.map_or(0, |start| start.command)..];
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut material_hash = 0xcbf2_9ce4_8422_2325u64;
        for material in &self.materials {
            mix_material(&mut material_hash, material);
        }
        let mut mix = |value: u64| {
            hash = (hash ^ value).wrapping_mul(0x0000_0100_0000_01b3);
        };
        let bits = |value: f32| value.to_bits() as u64;
        let command_count = if include_overlays {
            commands.len()
        } else {
            commands
                .iter()
                .filter(|command| !is_transient_overlay(command))
                .count()
        };
        mix(command_count as u64);
        mix(self.materials.len() as u64);
        mix(material_hash);
        if let Some(start) = ordered {
            mix(start.pipeline as u64);
            mix(u64::from(start.receiver));
            for texture in &self.textures {
                mix(Arc::as_ptr(texture) as u64);
            }
        } else {
            mix_layer_bindings(&mut mix, &self.terrain_layers);
            mix_slot_declarations(&mut mix, &self.slot_declarations);
        }
        for (offset, command) in commands.iter().enumerate() {
            if !include_overlays && is_transient_overlay(command) {
                continue;
            }
            if let Some(start) = ordered {
                if let GraphicCommand::DrawMesh { mesh_id, .. }
                | GraphicCommand::DrawMeshBatch { mesh_id, .. } = command
                {
                    mix(self.meshes.get(*mesh_id).map_or(0, |mesh| Arc::as_ptr(mesh) as u64));
                    mix(u64::from(self.baked_slot(start.command + offset)));
                }
            }
            match command {
                GraphicCommand::Clear { r, g, b, a } => {
                    mix(1);
                    mix(u64::from(*r)
                        | (u64::from(*g) << 8)
                        | (u64::from(*b) << 16)
                        | (u64::from(*a) << 24));
                }
                GraphicCommand::SetPipeline(pipeline) => {
                    mix(2);
                    mix(*pipeline as u64);
                }
                GraphicCommand::SetShadowReceiver(value) => {
                    mix(3);
                    mix(u64::from(*value));
                }
                GraphicCommand::DrawMesh {
                    mesh_id,
                    transform,
                    color,
                    texture_id,
                    material,
                } => {
                    mix(4);
                    mix(*mesh_id as u64);
                    mix(texture_id.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(material.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(u64::from(color[0])
                        | (u64::from(color[1]) << 8)
                        | (u64::from(color[2]) << 16)
                        | (u64::from(color[3]) << 24));
                    for column in transform.to_cols_array() {
                        mix(bits(column));
                    }
                }
                GraphicCommand::DrawMeshBatch {
                    mesh_id,
                    texture_id,
                    material,
                    instances,
                } => {
                    mix(5);
                    mix(*mesh_id as u64);
                    mix(texture_id.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(material.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(instances.len() as u64);
                    for instance in instances {
                        mix(u64::from(instance.color[0])
                            | (u64::from(instance.color[1]) << 8)
                            | (u64::from(instance.color[2]) << 16)
                            | (u64::from(instance.color[3]) << 24));
                        for column in instance.transform.to_cols_array() {
                            mix(bits(column));
                        }
                    }
                }
                GraphicCommand::DrawMeshSlot {
                    mesh_id,
                    texture_id,
                    material,
                    color,
                    slot_key,
                    ..
                } => {
                    mix(12);
                    mix(*slot_key);
                    mix(*mesh_id as u64);
                    mix(texture_id.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(material.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(u64::from(color[0])
                        | (u64::from(color[1]) << 8)
                        | (u64::from(color[2]) << 16)
                        | (u64::from(color[3]) << 24));
                    if let Some(mesh) = self.meshes.get(*mesh_id) {
                        mix(Arc::as_ptr(mesh) as *const () as usize as u64);
                    }
                }
                GraphicCommand::DrawLine {
                    start,
                    end,
                    color,
                    width,
                    no_depth_test,
                    depth_bias,
                } => {
                    mix(6);
                    for value in [start.x, start.y, start.z, end.x, end.y, end.z] {
                        mix(bits(value));
                    }
                    mix(u64::from(color[0])
                        | (u64::from(color[1]) << 8)
                        | (u64::from(color[2]) << 16)
                        | (u64::from(color[3]) << 24));
                    mix(bits(*width));
                    mix(u64::from(*no_depth_test));
                    mix(bits(*depth_bias));
                }
                GraphicCommand::DrawLineBatch {
                    lines,
                    no_depth_test,
                } => {
                    mix(7);
                    mix(u64::from(*no_depth_test));
                    mix(lines.len() as u64);
                    for line in lines {
                        for value in [
                            line.start.x,
                            line.start.y,
                            line.start.z,
                            line.end.x,
                            line.end.y,
                            line.end.z,
                        ] {
                            mix(bits(value));
                        }
                        mix(u64::from(line.color[0])
                            | (u64::from(line.color[1]) << 8)
                            | (u64::from(line.color[2]) << 16)
                            | (u64::from(line.color[3]) << 24));
                        mix(bits(line.width));
                        mix(bits(line.depth_bias));
                    }
                }
                GraphicCommand::DrawScreenTriangleBatch { triangles } => {
                    mix(8);
                    mix(triangles.len() as u64);
                    for triangle in triangles {
                        triangle.hash_coverage(&mut mix);
                        for point in triangle.points {
                            mix(bits(point[0]));
                            mix(bits(point[1]));
                        }
                        mix(u64::from(triangle.color[0])
                            | (u64::from(triangle.color[1]) << 8)
                            | (u64::from(triangle.color[2]) << 16)
                            | (u64::from(triangle.color[3]) << 24));
                    }
                }
                GraphicCommand::DrawGrid {
                    grid_y,
                    spacing,
                    no_depth_test,
                } => {
                    mix(9);
                    mix(bits(*grid_y));
                    mix(bits(*spacing));
                    mix(u64::from(*no_depth_test));
                }
            }
        }
        if ordered.is_some() {
            return hash;
        }
        if let Some(shadow) = &self.shadows {
            mix(10);
            // The fitted light projection is a frame uniform handled by
            // ShadowUniforms. Only retained caster topology belongs here.
            mix(shadow.geometry.content_key);
            mix(u64::from(shadow.geometry.resolution));
            mix(u64::from(shadow.settings.enabled));
            mix(bits(shadow.settings.distance));
        }
        if let Some(local) = &self.local_shadow_casters {
            mix(12);
            mix(local.content_key);
        }
        if let Some(environment) = &self.environment {
            // Sky/ambient values are frame uniforms on the GPU, but the CPU
            // recovery path consumes them from the command list. Include a
            // compact fingerprint so a lighting edit refreshes both paths.
            mix(11);
            for value in [
                environment.sky_top.x,
                environment.sky_top.y,
                environment.sky_top.z,
                environment.sky_horizon.x,
                environment.sky_horizon.y,
                environment.sky_horizon.z,
                environment.sky_ground.x,
                environment.sky_ground.y,
                environment.sky_ground.z,
                environment.sun.x,
                environment.sun.y,
                environment.sun.z,
                environment.ambient.x,
                environment.ambient.y,
                environment.ambient.z,
            ] {
                mix(bits(value));
            }
        }
        hash
    }

    /// Structural hash used by the retained scene packet.
    ///
    /// Unlike [`Self::content_hash`], mesh instance transforms, instance colors
    /// and entity-light uniforms are excluded. A moving rigid body therefore
    /// keeps the same packet topology and can be updated through an instance
    /// buffer patch instead of rebuilding and re-uploading the whole scene.
    /// Lines and screen-space geometry keep their full payload because they do
    /// not have a bounded instance-patch path yet.
    pub fn structure_hash(&self) -> u64 {
        self.structure_hash_impl(true, None)
    }

    /// Retained world-packet identity when transient editor overlays are
    /// composed into their own layer. Gizmos, selection outlines, camera
    /// helpers, the grid and screen-space gizmo triangles are excluded so a
    /// moving handle never invalidates the static world packet.
    pub fn packet_structure_hash(&self) -> u64 {
        self.structure_hash_impl(false, None)
    }

    /// Starts the ordered/dynamic range when no transparent job opened it.
    /// Particle sprites and transient overlays must still live in the dynamic
    /// packet even when a scene has no transparent meshes.
    pub(crate) fn ensure_ordered_draws(&mut self) {
        if self.ordered.is_none() {
            self.begin_ordered_draws();
        }
    }

    pub(crate) fn begin_ordered_draws(&mut self) {
        if self.packet_reuse && self.commands.iter().any(|cmd| matches!(cmd,
            GraphicCommand::DrawMesh { .. } | GraphicCommand::DrawMeshBatch { .. }
                | GraphicCommand::DrawMeshSlot { .. }
        )) {
            self.ordered = Some(OrderedStart {
                command: self.commands.len(),
                meshes: self.meshes.len(),
                textures: self.textures.len(),
                materials: self.materials.len(),
                pipeline: self.current_pipeline,
                receiver: self.shadow_receiver,
            });
        }
    }

    pub(crate) fn world_commands(&self) -> &[GraphicCommand] {
        &self.commands[..self.ordered.map_or(self.commands.len(), |start| start.command)]
    }

    pub(crate) fn world_structure_hash(&self) -> u64 {
        self.structure_hash_impl(false, self.ordered)
    }

    pub(crate) fn world_instance_hash(&self) -> u64 {
        self.instance_hash_for(self.world_commands())
    }

    /// Only copy command records and shared resource references. The opaque
    /// packet owns the sky, terrain slots, lights and both shadow caster lists.
    pub(crate) fn ordered_draws(&self) -> Option<Self> {
        let start = self.ordered?;
        let mut draws = Self::with_capacity(self.commands.len() - start.command + 3, 0);
        draws.commands.push(self.commands[0].clone());
        draws.set_pipeline(start.pipeline);
        draws.set_shadow_receiver(start.receiver);
        for (index, command) in self.commands.iter().enumerate().skip(start.command) {
            if !is_transient_overlay(command) {
                draws.set_baked_slot(draws.commands.len(), self.baked_slot(index));
                draws.commands.push(command.clone());
            }
        }
        draws.meshes.clone_from(&self.meshes);
        draws.textures.clone_from(&self.textures);
        draws.materials.clone_from(&self.materials);
        Some(draws)
    }

    /// Local IDs can refer to different meshes or textures after sorting.
    /// The retained source holds their Arcs for the lifetime of this key.
    pub(crate) fn ordered_draw_hash(&self) -> Option<u64> {
        self.ordered.map(|start| self.content_hash_impl(false, Some(start)))
    }

    /// True when this frame carries any command owned by a transient overlay.
    pub fn has_transient_overlays(&self) -> bool {
        self.commands.iter().any(is_transient_overlay)
    }

    /// Identity of the transient overlay payload only. Camera movement keeps
    /// this stable while a gizmo drag or selection outline move changes it.
    pub fn overlay_state_hash(&self) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut mix = |value: u64| {
            hash = (hash ^ value).wrapping_mul(0x0000_0100_0000_01b3);
        };
        let bits = |value: f32| value.to_bits() as u64;
        let count = self
            .commands
            .iter()
            .filter(|command| is_transient_overlay(command))
            .count();
        mix(count as u64);
        for command in self
            .commands
            .iter()
            .filter(|command| is_transient_overlay(command))
        {
            match command {
                GraphicCommand::DrawLine {
                    start,
                    end,
                    color,
                    width,
                    no_depth_test,
                    depth_bias,
                } => {
                    mix(1);
                    for value in [start.x, start.y, start.z, end.x, end.y, end.z] {
                        mix(bits(value));
                    }
                    mix(u64::from(color[0])
                        | (u64::from(color[1]) << 8)
                        | (u64::from(color[2]) << 16)
                        | (u64::from(color[3]) << 24));
                    mix(bits(*width));
                    mix(u64::from(*no_depth_test));
                    mix(bits(*depth_bias));
                }
                GraphicCommand::DrawLineBatch {
                    lines,
                    no_depth_test,
                } => {
                    mix(2);
                    mix(u64::from(*no_depth_test));
                    mix(lines.len() as u64);
                    for line in lines {
                        for value in [
                            line.start.x,
                            line.start.y,
                            line.start.z,
                            line.end.x,
                            line.end.y,
                            line.end.z,
                        ] {
                            mix(bits(value));
                        }
                        mix(u64::from(line.color[0])
                            | (u64::from(line.color[1]) << 8)
                            | (u64::from(line.color[2]) << 16)
                            | (u64::from(line.color[3]) << 24));
                        mix(bits(line.width));
                        mix(bits(line.depth_bias));
                    }
                }
                GraphicCommand::DrawScreenTriangleBatch { triangles } => {
                    mix(3);
                    mix(triangles.len() as u64);
                    for triangle in triangles {
                        triangle.hash_coverage(&mut mix);
                        for point in triangle.points {
                            mix(bits(point[0]));
                            mix(bits(point[1]));
                        }
                        mix(u64::from(triangle.color[0])
                            | (u64::from(triangle.color[1]) << 8)
                            | (u64::from(triangle.color[2]) << 16)
                            | (u64::from(triangle.color[3]) << 24));
                    }
                }
                GraphicCommand::DrawGrid {
                    grid_y,
                    spacing,
                    no_depth_test,
                } => {
                    mix(4);
                    mix(bits(*grid_y));
                    mix(bits(*spacing));
                    mix(u64::from(*no_depth_test));
                }
                _ => {}
            }
        }
        hash
    }

    fn structure_hash_impl(&self, include_overlays: bool, start: Option<OrderedStart>) -> u64 {
        let commands = &self.commands[..start.map_or(self.commands.len(), |s| s.command)];
        let materials = &self.materials[..start.map_or(self.materials.len(), |s| s.materials)];
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut material_hash = 0xcbf2_9ce4_8422_2325u64;
        for material in materials {
            mix_material(&mut material_hash, material);
        }
        let mut mix = |value: u64| {
            hash = (hash ^ value).wrapping_mul(0x0000_0100_0000_01b3);
        };
        let bits = |value: f32| value.to_bits() as u64;
        let scene_command_count = if include_overlays {
            commands.len()
        } else {
            commands
                .iter()
                .filter(|command| !is_transient_overlay(command))
                .count()
        };
        mix(scene_command_count as u64);
        mix(start.map_or(self.meshes.len(), |s| s.meshes) as u64);
        mix(start.map_or(self.textures.len(), |s| s.textures) as u64);
        mix(materials.len() as u64);
        mix(material_hash);
        mix_layer_bindings(&mut mix, &self.terrain_layers);
        mix_slot_declarations(&mut mix, &self.slot_declarations);
        for command in commands {
            if !include_overlays && is_transient_overlay(command) {
                continue;
            }
            match command {
                GraphicCommand::Clear { r, g, b, a } => {
                    mix(1);
                    mix(u64::from(*r)
                        | (u64::from(*g) << 8)
                        | (u64::from(*b) << 16)
                        | (u64::from(*a) << 24));
                }
                GraphicCommand::SetPipeline(pipeline) => {
                    mix(2);
                    mix(*pipeline as u64);
                }
                GraphicCommand::SetShadowReceiver(value) => {
                    mix(3);
                    mix(u64::from(*value));
                }
                GraphicCommand::DrawMesh {
                    mesh_id,
                    texture_id,
                    material,
                    color,
                    ..
                } => {
                    mix(4);
                    mix(*mesh_id as u64);
                    mix(texture_id.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(material.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(u64::from(color[3] == u8::MAX));
                    mix(1);
                }
                GraphicCommand::DrawMeshBatch {
                    mesh_id,
                    texture_id,
                    material,
                    instances,
                } => {
                    mix(5);
                    mix(*mesh_id as u64);
                    mix(texture_id.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(material.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(instances.len() as u64);
                    mix(u64::from(
                        instances
                            .iter()
                            .all(|instance| instance.color[3] == u8::MAX),
                    ));
                }
                GraphicCommand::DrawMeshSlot {
                    texture_id,
                    material,
                    color,
                    slot_key,
                    transform,
                    ..
                } => {
                    mix(12);
                    mix(*slot_key);
                    mix(texture_id.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(material.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(u64::from(color[3] == u8::MAX));
                    // Terrain slots reuse their command and instance; a moved
                    // node is structural, while pure geometry updates stay out
                    // of this hash and travel through mesh patches.
                    for column in transform.to_cols_array() {
                        mix(bits(column));
                    }
                }
                GraphicCommand::DrawLine {
                    start,
                    end,
                    color,
                    width,
                    no_depth_test,
                    depth_bias,
                } => {
                    mix(6);
                    for value in [start.x, start.y, start.z, end.x, end.y, end.z] {
                        mix(bits(value));
                    }
                    mix(u64::from(color[0])
                        | (u64::from(color[1]) << 8)
                        | (u64::from(color[2]) << 16)
                        | (u64::from(color[3]) << 24));
                    mix(bits(*width));
                    mix(u64::from(*no_depth_test));
                    mix(bits(*depth_bias));
                }
                GraphicCommand::DrawLineBatch {
                    lines,
                    no_depth_test,
                } => {
                    mix(7);
                    mix(u64::from(*no_depth_test));
                    mix(lines.len() as u64);
                    for line in lines {
                        for value in [
                            line.start.x,
                            line.start.y,
                            line.start.z,
                            line.end.x,
                            line.end.y,
                            line.end.z,
                        ] {
                            mix(bits(value));
                        }
                        mix(u64::from(line.color[0])
                            | (u64::from(line.color[1]) << 8)
                            | (u64::from(line.color[2]) << 16)
                            | (u64::from(line.color[3]) << 24));
                        mix(bits(line.width));
                        mix(bits(line.depth_bias));
                    }
                }
                GraphicCommand::DrawScreenTriangleBatch { triangles } => {
                    mix(8);
                    mix(triangles.len() as u64);
                    for triangle in triangles {
                        triangle.hash_coverage(&mut mix);
                        for point in triangle.points {
                            mix(bits(point[0]));
                            mix(bits(point[1]));
                        }
                        mix(u64::from(triangle.color[0])
                            | (u64::from(triangle.color[1]) << 8)
                            | (u64::from(triangle.color[2]) << 16)
                            | (u64::from(triangle.color[3]) << 24));
                    }
                }
                GraphicCommand::DrawGrid {
                    grid_y,
                    spacing,
                    no_depth_test,
                } => {
                    mix(9);
                    mix(bits(*grid_y));
                    mix(bits(*spacing));
                    mix(u64::from(*no_depth_test));
                }
            }
        }
        if let Some(environment) = &self.environment {
            // Sky colors, sun disk, halo, haze, stars and cloud cover travel
            // through the single patchable sky instance. Only sky presence
            // (Scene mode) and a visible moon, whose direction/radiance are
            // baked into the sky vertex stream, belong to packet topology.
            mix(10);
            mix(u64::from(
                environment.settings.mode == raf_core::environment::EnvironmentMode::Scene,
            ));
            let moon_visible = environment
                .moon
                .to_array()
                .into_iter()
                .any(|value| value.abs() > 1.0e-4);
            mix(u64::from(moon_visible));
            if moon_visible {
                for value in environment
                    .moon_direction
                    .to_array()
                    .into_iter()
                    .chain(environment.moon.to_array())
                    .chain(std::iter::once(environment.moon_cos))
                {
                    mix(bits(value));
                }
            }
        }
        if let Some(shadow) = &self.shadows {
            // Caster membership is packet topology. Caster transforms remain
            // outside this hash so they travel through the instance patch.
            mix(11);
            mix(shadow.geometry.casters.len() as u64);
            for caster in &shadow.geometry.casters {
                self.mix_caster_topology(caster, &mut mix);
            }
        }
        if let Some(local) = &self.local_shadow_casters {
            // Local light selection is frame state; only the retained caster
            // membership and mesh identity belong to packet topology.
            mix(12);
            mix(local.casters.len() as u64);
            for caster in &local.casters {
                self.mix_caster_topology(caster, &mut mix);
                mix(caster.material.is_some() as u64);
            }
        }
        hash
    }

    pub(crate) fn shadow_slot(&self, caster: &crate::shadow_frame::ShadowCaster) -> Option<u64> {
        if self.drawn_slots.is_empty() || caster.material.is_some() {
            return None;
        }
        let index = self.mesh_ids.get(&(Arc::as_ptr(&caster.mesh) as usize))?;
        if !Arc::ptr_eq(self.meshes.get(*index)?, &caster.mesh) {
            return None;
        }
        self.drawn_slots.get(index).copied()
    }

    fn mix_caster_topology(
        &self,
        caster: &crate::shadow_frame::ShadowCaster,
        mix: &mut impl FnMut(u64),
    ) {
        if let Some(key) = self.shadow_slot(caster) {
            // The depth cache still keys on the actual geometry. Only the
            // resident draw uses this stable slot and a fixed model matrix.
            mix(u64::MAX);
            mix(key);
            for column in caster.model.to_cols_array() {
                mix(u64::from(column.to_bits()));
            }
        } else {
            mix(Arc::as_ptr(&caster.mesh) as usize as u64);
        }
    }

    /// Hash of the mutable instance payload only. The compositor uses it to
    /// skip a GPU instance patch on idle frames while still reacting to any
    /// transform, color, batch membership or texture change.
    pub fn instance_state_hash(&self) -> u64 {
        self.instance_hash_for(&self.commands)
    }

    fn instance_hash_for(&self, commands: &[GraphicCommand]) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut mix = |value: u64| {
            hash = (hash ^ value).wrapping_mul(0x0000_0100_0000_01b3);
        };
        let bits = |value: f32| value.to_bits() as u64;
        // A bake/probe change rewrites per-instance slot bits without changing
        // the retained packet, so it must participate in the patch hash.
        mix(self.baked.gpu.revision);
        for (command_index, command) in commands.iter().enumerate() {
            mix(u64::from(self.baked_slot(command_index)));
            match command {
                GraphicCommand::DrawMesh {
                    mesh_id,
                    transform,
                    color,
                    texture_id,
                    material,
                } => {
                    mix(1);
                    mix(*mesh_id as u64);
                    mix(texture_id.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(material.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(u64::from(color[0])
                        | (u64::from(color[1]) << 8)
                        | (u64::from(color[2]) << 16)
                        | (u64::from(color[3]) << 24));
                    for column in transform.to_cols_array() {
                        mix(bits(column));
                    }
                }
                GraphicCommand::DrawMeshBatch {
                    mesh_id,
                    texture_id,
                    material,
                    instances,
                } => {
                    mix(2);
                    mix(*mesh_id as u64);
                    mix(texture_id.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(material.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(instances.len() as u64);
                    for instance in instances {
                        mix(u64::from(instance.color[0])
                            | (u64::from(instance.color[1]) << 8)
                            | (u64::from(instance.color[2]) << 16)
                            | (u64::from(instance.color[3]) << 24));
                        for column in instance.transform.to_cols_array() {
                            mix(bits(column));
                        }
                    }
                }
                GraphicCommand::DrawMeshSlot {
                    mesh_id,
                    transform,
                    color,
                    material,
                    slot_key,
                    ..
                } => {
                    mix(4);
                    mix(*slot_key);
                    mix(*mesh_id as u64);
                    mix(material.map(|id| id as u64).unwrap_or(u64::MAX));
                    mix(u64::from(color[0])
                        | (u64::from(color[1]) << 8)
                        | (u64::from(color[2]) << 16)
                        | (u64::from(color[3]) << 24));
                    for column in transform.to_cols_array() {
                        mix(bits(column));
                    }
                }
                _ => {}
            }
        }
        if let Some(shadow) = &self.shadows {
            mix(3);
            mix(shadow.geometry.casters.len() as u64);
            for caster in &shadow.geometry.casters {
                if self.shadow_slot(caster).is_some() {
                    continue;
                }
                mix(Arc::as_ptr(&caster.mesh) as *const () as usize as u64);
                for column in caster.model.to_cols_array() {
                    mix(bits(column));
                }
            }
        }
        if let Some(local) = &self.local_shadow_casters {
            mix(4);
            mix(local.casters.len() as u64);
            for caster in &local.casters {
                if self.shadow_slot(caster).is_some() {
                    continue;
                }
                mix(Arc::as_ptr(&caster.mesh) as *const () as usize as u64);
                for column in caster.model.to_cols_array() {
                    mix(bits(column));
                }
            }
        }
        hash
    }

    /// Add a clear command.
    pub fn clear(&mut self, color: [u8; 4]) {
        self.commands.push(GraphicCommand::Clear {
            r: color[0],
            g: color[1],
            b: color[2],
            a: color[3],
        });
    }

    /// Register a mesh for this frame and return its command-local ID.
    pub fn register_mesh(&mut self, mesh: Arc<BasicMesh>) -> usize {
        let key = Arc::as_ptr(&mesh) as usize;
        if let Some(&id) = self.mesh_ids.get(&key) {
            return id;
        }

        let id = self.meshes.len();
        self.meshes.push(mesh);
        self.mesh_ids.insert(key, id);
        self.mesh_cacheable.push(true);
        id
    }

    /// Register topology that is expected to change frequently, such as an
    /// editor mesh override. It is uploaded for this frame and never enters
    /// the persistent GPU mesh cache.
    pub fn register_transient_mesh(&mut self, mesh: Arc<BasicMesh>) -> usize {
        let id = self.meshes.len();
        self.meshes.push(mesh);
        self.mesh_cacheable.push(false);
        id
    }

    /// Register or replace the geometry of a stable slot. The command-local
    /// mesh id stays constant across frames, so the retained packet sees only
    /// a geometry replacement it can patch in place.
    pub fn register_slot_mesh(&mut self, slot_key: u64, mesh: Arc<BasicMesh>) -> usize {
        if let Some(&id) = self.slot_mesh_ids.get(&slot_key) {
            if let Some(current) = self.meshes.get_mut(id) {
                *current = mesh;
            }
            return id;
        }
        let id = self.register_mesh(mesh);
        self.slot_mesh_ids.insert(slot_key, id);
        id
    }

    /// Register a decoded scene texture once for this frame.
    pub fn register_texture(&mut self, texture: Arc<CpuTexture>) -> usize {
        if let Some(&id) = self.texture_ids.get(&texture.source) {
            return id;
        }
        let key = texture.source.clone();
        let id = self.textures.len();
        self.textures.push(texture);
        self.texture_ids.insert(key, id);
        id
    }

    /// Register a frame-local surface material and return its command-local ID.
    ///
    /// Materials are deduplicated by their scalar bits and texture ids so two
    /// nodes sharing one authored material allocate one product table row.
    pub fn register_material(&mut self, material: MeshMaterial) -> usize {
        let key = MeshMaterialKey::from(&material);
        if let Some(&id) = self.material_ids.get(&key) {
            return id;
        }
        let id = self.materials.len();
        self.materials.push(material);
        self.material_ids.insert(key, id);
        id
    }

    /// Resolve a registered surface material.
    pub fn material(&self, material_id: usize) -> Option<&MeshMaterial> {
        self.materials.get(material_id)
    }

    /// Number of distinct material rows referenced by this frame.
    pub fn material_count(&self) -> usize {
        self.materials.len()
    }

    /// Add a pipeline binding command.
    pub fn set_pipeline(&mut self, pipeline: BasicPipelineKind) {
        if self.current_pipeline == pipeline {
            return;
        }
        self.current_pipeline = pipeline;
        self.commands.push(GraphicCommand::SetPipeline(pipeline));
    }

    /// Add a mesh drawing command.
    pub fn set_shadow_receiver(&mut self, enabled: bool) {
        if self.shadow_receiver != enabled {
            self.shadow_receiver = enabled;
            self.commands
                .push(GraphicCommand::SetShadowReceiver(enabled));
        }
    }

    /// Selects the fixed-slot baked payload for this frame.
    pub fn set_baked_lighting(&mut self, baked: crate::baked_lighting::BakedLightingFrame) {
        self.baked = baked;
    }

    /// Select the frame's fixed terrain layer base-color set.
    pub fn set_terrain_layers(&mut self, layers: [Option<usize>; 4]) {
        self.terrain_layers = Some(layers);
    }

    /// Frame-local terrain layer texture ids, when a layer set is bound.
    pub fn terrain_layers(&self) -> Option<[Option<usize>; 4]> {
        self.terrain_layers
    }

    /// Reserve a stable geometry slot before any chunk is assigned to it.
    ///
    /// Declarations are part of the retained packet topology, never of the
    /// per-frame geometry payload. Repeating a key with the same capacities is
    /// a no-op; a different capacity for the same key keeps the first value so
    /// the packet can never grow under a running slot.
    pub fn declare_mesh_slot(
        &mut self,
        key: u64,
        capacity_vertices: u32,
        capacity_indices: u32,
    ) {
        if self
            .slot_declarations
            .iter()
            .any(|declaration| declaration.key == key)
        {
            return;
        }
        self.slot_declarations.push(MeshSlotDeclaration {
            key,
            capacity_vertices: capacity_vertices.max(3),
            capacity_indices: capacity_indices.max(3).next_multiple_of(3),
        });
    }

    /// Declared stable slots in deterministic order.
    pub fn mesh_slot_declarations(&self) -> &[MeshSlotDeclaration] {
        &self.slot_declarations
    }

    /// Baked slot assigned to one command ordinal. Zero is the dynamic path.
    pub fn baked_slot(&self, command: usize) -> u32 {
        self.baked_slots.get(&command).copied().unwrap_or(0)
    }

    /// Records the baked slot for the command at `command`.
    pub fn set_baked_slot(&mut self, command: usize, slot: u32) {
        if slot == 0 {
            self.baked_slots.remove(&command);
        } else {
            self.baked_slots.insert(command, slot);
        }
    }

    /// Current command ordinal, i.e. the index the next command will own.
    pub fn next_command_index(&self) -> usize {
        self.commands.len()
    }

    /// Add a mesh drawing command.
    pub fn draw_mesh(&mut self, mesh_id: usize, transform: Mat4, color: [u8; 4]) {
        if self.ordered.is_some() || color[3] != u8::MAX {
            self.draw_mesh_tracked(mesh_id, transform, color, None);
        } else {
            self.draw_opaque_instance(mesh_id, transform, color, None, None);
        }
    }

    /// One retained mesh and material for the entire decorative array.
    pub(crate) fn draw_grid_instances(
        &mut self, mesh_id: usize, grid: raf_core::scene::instance_grid::InstanceGrid,
        anchor: Mat4, color: [u8;4], texture_id: Option<usize>, material: Option<usize>,
    ) {
        let texture_id = material.map_or(texture_id, |id| self.materials.get(id).and_then(MeshMaterial::base_texture));
        let instances = grid.transforms(anchor).map(|transform| BasicMeshInstance {transform,color}).collect();
        self.commands.push(GraphicCommand::DrawMeshBatch {mesh_id,texture_id,material,instances});
    }

    /// Scene-only path for adjacent opaque jobs with no per-node baked chart.
    /// State changes emit their own commands, so a batch never crosses them.
    pub(crate) fn draw_opaque_instance(
        &mut self,
        mesh_id: usize,
        transform: Mat4,
        color: [u8; 4],
        texture_id: Option<usize>,
        material: Option<usize>,
    ) {
        let texture_id = match material {
            Some(id) => self.materials.get(id).and_then(MeshMaterial::base_texture),
            None => texture_id,
        };
        let instance = BasicMeshInstance { transform, color };
        if color[3] == u8::MAX && self.ordered.is_none()
            && self.baked_slot(self.commands.len().saturating_sub(1)) == 0
        {
            match self.commands.last_mut() {
                Some(GraphicCommand::DrawMeshBatch {
                    mesh_id: mesh, texture_id: texture, material: mat, instances,
                }) if (*mesh, *texture, *mat) == (mesh_id, texture_id, material) => {
                    instances.push(instance);
                    return;
                }
                Some(previous @ GraphicCommand::DrawMesh { .. }) => {
                    if let GraphicCommand::DrawMesh {
                        mesh_id: mesh, texture_id: texture, material: mat,
                        transform: old_transform, color: old_color,
                    } = previous
                    {
                        if (*mesh, *texture, *mat) == (mesh_id, texture_id, material)
                            && old_color[3] == u8::MAX
                        {
                            let first = BasicMeshInstance { transform: *old_transform, color: *old_color };
                            *previous = GraphicCommand::DrawMeshBatch {
                                mesh_id, texture_id, material, instances: vec![first, instance],
                            };
                            return;
                        }
                    }
                }
                _ => {}
            }
        }
        self.commands.push(GraphicCommand::DrawMesh {
            mesh_id, transform, color, texture_id, material,
        });
    }

    /// Draw a mesh with an optional frame-local base-color texture.
    /// Textured draws stay individual so they cannot merge with an incompatible
    /// material; the untextured path retains its existing instancing behavior.
    pub fn draw_mesh_with_texture(
        &mut self,
        mesh_id: usize,
        transform: Mat4,
        color: [u8; 4],
        texture_id: Option<usize>,
    ) {
        if texture_id.is_none() {
            self.draw_mesh(mesh_id, transform, color);
            return;
        }
        self.commands.push(GraphicCommand::DrawMesh {
            mesh_id,
            transform,
            color,
            texture_id,
            material: None,
        });
    }

    /// Draw one mesh without merging equal neighbours, returning its command
    /// ordinal. Baked-lightmap draws use this so their per-frame slot can be
    /// updated without changing the retained packet topology.
    pub fn draw_mesh_tracked(
        &mut self,
        mesh_id: usize,
        transform: Mat4,
        color: [u8; 4],
        texture_id: Option<usize>,
    ) -> usize {
        let index = self.commands.len();
        self.commands.push(GraphicCommand::DrawMesh {
            mesh_id,
            transform,
            color,
            texture_id,
            material: None,
        });
        index
    }

    /// Draw a mesh with a registered Material v2 description.
    ///
    /// Material draws stay individual so a later opaque draw cannot be promoted
    /// into an instanced batch that would lose per-material texture bindings.
    pub fn draw_mesh_with_material(
        &mut self,
        mesh_id: usize,
        transform: Mat4,
        color: [u8; 4],
        material_id: usize,
    ) {
        let texture_id = self
            .materials
            .get(material_id)
            .and_then(MeshMaterial::base_texture);
        self.commands.push(GraphicCommand::DrawMesh {
            mesh_id,
            transform,
            color,
            texture_id,
            material: Some(material_id),
        });
    }

    /// Record a stable-slot draw for a streaming producer such as terrain.
    pub fn draw_mesh_slot(
        &mut self,
        mesh_id: usize,
        transform: Mat4,
        color: [u8; 4],
        material_id: Option<usize>,
        slot_key: u64,
    ) {
        let texture_id = material_id
            .and_then(|id| self.materials.get(id))
            .and_then(MeshMaterial::base_texture);
        self.drawn_slots.insert(mesh_id, slot_key);
        self.commands.push(GraphicCommand::DrawMeshSlot {
            mesh_id,
            transform,
            color,
            texture_id,
            material: material_id,
            slot_key,
        });
    }

    /// Record a batch explicitly when a producer already grouped identical
    /// mesh/material work. Singletons stay as the regular draw command so the
    /// backend does not pay an instancing setup cost for one object.
    pub fn draw_mesh_batch<I>(&mut self, mesh_id: usize, instances: I)
    where
        I: IntoIterator<Item = BasicMeshInstance>,
    {
        let instances = instances.into_iter().collect::<Vec<_>>();
        if instances
            .iter()
            .any(|instance| instance.color[3] != u8::MAX)
        {
            for instance in instances {
                self.draw_mesh(mesh_id, instance.transform, instance.color);
            }
            return;
        }
        match instances.len() {
            0 => {}
            1 => {
                let instance = instances[0];
                self.draw_mesh(mesh_id, instance.transform, instance.color);
            }
            _ => self.commands.push(GraphicCommand::DrawMeshBatch {
                mesh_id,
                texture_id: None,
                material: None,
                instances,
            }),
        }
    }

    /// Draw one instanced particle batch with an explicit texture and the
    /// particle pipeline. Alpha is preserved; the opaque batching path is not
    /// used because particles intentionally blend.
    pub fn draw_particle_batch<I>(
        &mut self,
        mesh_id: usize,
        texture_id: Option<usize>,
        instances: I,
    ) where
        I: IntoIterator<Item = BasicMeshInstance>,
    {
        let instances = instances.into_iter().collect::<Vec<_>>();
        if instances.is_empty() {
            return;
        }
        self.commands.push(GraphicCommand::DrawMeshBatch {
            mesh_id,
            texture_id,
            material: None,
            instances,
        });
    }

    /// Add a line drawing command.
    pub fn draw_line(
        &mut self,
        start: Vec3,
        end: Vec3,
        color: [u8; 4],
        width: f32,
        no_depth_test: bool,
        depth_bias: f32,
    ) {
        let line = BasicLine {
            start,
            end,
            color,
            width: width.max(1.0),
            depth_bias,
        };

        if let Some(GraphicCommand::DrawLineBatch {
            lines: batch_lines,
            no_depth_test: batch_no_depth_test,
        }) = self.commands.last_mut()
        {
            if *batch_no_depth_test == no_depth_test {
                batch_lines.push(line);
                return;
            }
        }

        self.commands.push(GraphicCommand::DrawLineBatch {
            lines: vec![line],
            no_depth_test,
        });
    }

    /// Record an already grouped line stream and merge it with the previous
    /// compatible batch. Exact-size producers allocate only once.
    pub fn draw_line_batch<I>(&mut self, lines: I, no_depth_test: bool)
    where
        I: IntoIterator<Item = BasicLine>,
    {
        let mut lines = lines.into_iter();
        if let Some(GraphicCommand::DrawLineBatch {
            lines: batch_lines,
            no_depth_test: batch_no_depth_test,
        }) = self.commands.last_mut()
        {
            if *batch_no_depth_test == no_depth_test {
                batch_lines.extend(lines);
                return;
            }
        }

        let collected = lines.by_ref().collect::<Vec<_>>();
        if !collected.is_empty() {
            self.commands.push(GraphicCommand::DrawLineBatch {
                lines: collected,
                no_depth_test,
            });
        }
    }

    /// Add a screen-space overlay triangle. Adjacent triangles are grouped so
    /// a gizmo can submit its outline and fill with one backend draw call.
    pub fn draw_screen_triangle(&mut self, triangle: BasicScreenTriangle) {
        if let Some(GraphicCommand::DrawScreenTriangleBatch { triangles }) =
            self.commands.last_mut()
        {
            triangles.push(triangle);
            return;
        }

        self.commands.push(GraphicCommand::DrawScreenTriangleBatch {
            triangles: vec![triangle],
        });
    }

    /// Add a grid drawing command.
    pub fn draw_grid(&mut self, grid_y: f32, spacing: f32, no_depth_test: bool) {
        self.commands.push(GraphicCommand::DrawGrid {
            grid_y,
            spacing,
            no_depth_test,
        });
    }

    /// Get a reference to the recorded commands.
    pub fn commands(&self) -> &[GraphicCommand] {
        &self.commands
    }

    /// Number of distinct mesh payloads referenced by this frame.
    pub fn mesh_count(&self) -> usize {
        self.meshes.len()
    }

    /// Number of distinct texture payloads referenced by this frame.
    pub fn texture_count(&self) -> usize {
        self.textures.len()
    }

    /// Number of instances carried by batched draws. Dynamic effects such as
    /// particles change this count without changing the mesh or texture set.
    pub fn batched_instance_count(&self) -> usize {
        self.commands
            .iter()
            .map(|command| match command {
                GraphicCommand::DrawMeshBatch { instances, .. } => instances.len(),
                _ => 0,
            })
            .sum()
    }

    /// Debug summaries used by the opt-in scene rebuild profiler to identify
    /// which command changed between two otherwise identical frames.
    pub fn debug_command_summaries(&self) -> Vec<String> {
        self.commands
            .iter()
            .map(|command| format!("{command:?}"))
            .collect()
    }

    /// Summarize submitted work without exposing backend-specific counters.
    pub fn stats(&self) -> BasicCommandStats {
        let mut stats = BasicCommandStats {
            command_count: self.commands.len().min(u32::MAX as usize) as u32,
            ..BasicCommandStats::default()
        };
        for command in &self.commands {
            match command {
                GraphicCommand::DrawMesh { .. } => {
                    stats.mesh_instances = stats.mesh_instances.saturating_add(1);
                }
                GraphicCommand::DrawMeshBatch { instances, .. } => {
                    stats.mesh_instances = stats
                        .mesh_instances
                        .saturating_add(instances.len().min(u32::MAX as usize) as u32);
                }
                GraphicCommand::DrawMeshSlot { .. } => {
                    stats.mesh_instances = stats.mesh_instances.saturating_add(1);
                }
                GraphicCommand::DrawLine { .. } => {
                    stats.line_instances = stats.line_instances.saturating_add(1);
                }
                GraphicCommand::DrawLineBatch { lines, .. } => {
                    stats.line_instances = stats
                        .line_instances
                        .saturating_add(lines.len().min(u32::MAX as usize) as u32);
                }
                GraphicCommand::DrawScreenTriangleBatch { triangles } => {
                    stats.overlay_triangles = stats
                        .overlay_triangles
                        .saturating_add(triangles.len().min(u32::MAX as usize) as u32);
                }
                GraphicCommand::Clear { .. }
                | GraphicCommand::SetPipeline(_)
                | GraphicCommand::SetShadowReceiver(_)
                | GraphicCommand::DrawGrid { .. } => {}
            }
        }
        stats
    }

    /// Resolve a mesh by its frame-local ID.
    pub fn mesh(&self, mesh_id: usize) -> Option<&BasicMesh> {
        self.meshes.get(mesh_id).map(|mesh| mesh.as_ref())
    }

    /// Resolve the underlying shared mesh handle by its frame-local ID.
    pub fn mesh_arc(&self, mesh_id: usize) -> Option<&Arc<BasicMesh>> {
        self.meshes.get(mesh_id)
    }

    pub fn mesh_cacheable(&self, mesh_id: usize) -> bool {
        self.mesh_cacheable.get(mesh_id).copied().unwrap_or(false)
    }

    pub fn texture(&self, texture_id: usize) -> Option<&Arc<CpuTexture>> {
        self.textures.get(texture_id)
    }

    /// Clear the command list for the next frame.
    pub fn clear_commands(&mut self) {
        self.ordered = None;
        self.commands.clear();
        self.meshes.clear();
        self.textures.clear();
        self.materials.clear();
        self.texture_ids.clear();
        self.mesh_ids.clear();
        self.slot_mesh_ids.clear();
        self.drawn_slots.clear();
        self.material_ids.clear();
        self.mesh_cacheable.clear();
        self.terrain_layers = None;
        self.slot_declarations.clear();
        self.current_pipeline = BasicPipelineKind::FlatColor;
        self.shadow_receiver = true;
        self.shadows = None;
        self.shadow_budget_exceeded = false;
        self.local_shadow_casters = None;
        self.local_shadow_materials.clear();
        self.local_shadow_budget_exceeded = false;
        self.local_shadows = None;
        self.environment = None;
    }
}

/// Hash the fixed terrain layer texture set. A texture identity change must
/// rebuild the packet because it changes the bound images.
fn mix_layer_bindings(mix: &mut impl FnMut(u64), layers: &Option<[Option<usize>; 4]>) {
    match layers {
        None => mix(u64::MAX),
        Some(layers) => {
            mix(0);
            for layer in layers {
                mix(layer.map(|id| id as u64).unwrap_or(u64::MAX));
            }
        }
    }
}

/// Hash the predeclared slot table. Capacities are fixed per LOD, so this stays
/// constant while chunks load, unload or upgrade.
fn mix_slot_declarations(mix: &mut impl FnMut(u64), declarations: &[MeshSlotDeclaration]) {
    mix(declarations.len() as u64);
    for declaration in declarations {
        mix(declaration.key);
        mix(u64::from(declaration.capacity_vertices));
        mix(u64::from(declaration.capacity_indices));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api_graphic_basic::mesh::{BasicMesh, BasicVertex};

    #[test]
    fn shadows_default_and_cleared_lists_preserve_receiver_state_boundaries() {
        let mut commands = BasicCommandList::default();
        commands.set_shadow_receiver(false);
        assert!(matches!(
            commands.commands().last(),
            Some(GraphicCommand::SetShadowReceiver(false))
        ));
        commands.clear_commands();
        commands.set_shadow_receiver(false);
        assert!(matches!(
            commands.commands().last(),
            Some(GraphicCommand::SetShadowReceiver(false))
        ));
    }

    #[test]
    fn register_mesh_and_lookup() {
        let mut commands = BasicCommandList::new();
        let mesh_id = commands.register_mesh(Arc::new(BasicMesh::new(
            vec![BasicVertex {
                position: Vec3::ZERO,
                normal: Vec3::Y,
                uv: [0.0, 0.0],
                uv1: [0.0, 0.0],
            }],
            vec![0],
        )));

        assert!(commands.mesh(mesh_id).is_some());
    }

    #[test]
    fn adjacent_lines_merge_without_crossing_depth_modes() {
        let mut commands = BasicCommandList::new();
        commands.draw_line(Vec3::ZERO, Vec3::X, [255, 0, 0, 255], 2.0, false, 0.0);
        commands.draw_line(Vec3::Y, Vec3::ONE, [0, 255, 0, 255], 1.0, false, 0.0);
        commands.draw_line(Vec3::Z, Vec3::ONE, [0, 0, 255, 255], 1.0, true, 0.0);

        assert_eq!(commands.commands().len(), 2);
        assert!(matches!(
            &commands.commands()[0],
            GraphicCommand::DrawLineBatch { lines, no_depth_test: false }
                if lines.len() == 2 && lines[0].width == 2.0
        ));
        assert!(matches!(
            &commands.commands()[1],
            GraphicCommand::DrawLineBatch { lines, no_depth_test: true }
                if lines.len() == 1
        ));
    }

    #[test]
    fn adjacent_meshes_promote_to_an_instance_batch() {
        let mut commands = BasicCommandList::new();
        let mesh = Arc::new(BasicMesh::new(
            vec![BasicVertex {
                position: Vec3::ZERO,
                normal: Vec3::Y,
                uv: [0.0, 0.0],
                uv1: [0.0, 0.0],
            }],
            vec![0],
        ));
        let mesh_id = commands.register_mesh(mesh);
        commands.draw_mesh(mesh_id, Mat4::IDENTITY, [255, 0, 0, 255]);
        commands.draw_mesh(mesh_id, Mat4::from_translation(Vec3::X), [0, 255, 0, 255]);

        assert!(matches!(
            &commands.commands()[0],
            GraphicCommand::DrawMeshBatch {
                mesh_id: id,
                instances,
                ..
            } if *id == mesh_id && instances.len() == 2
        ));
    }

    #[test]
    fn textured_mesh_keeps_its_texture_binding_and_stays_out_of_batches() {
        let mut commands = BasicCommandList::new();
        let mesh_id = commands.register_mesh(Arc::new(BasicMesh::new(
            vec![BasicVertex {
                position: Vec3::ZERO,
                normal: Vec3::Y,
                uv: [0.0, 0.0],
                uv1: [0.0, 0.0],
            }],
            vec![0],
        )));
        let texture_id = commands.register_texture(Arc::new(CpuTexture {
            data: vec![200, 180, 160, 255].into(),
            width: 1,
            height: 1,
            source: PathBuf::from("test-texture"),
        }));

        commands.draw_mesh_with_texture(mesh_id, Mat4::IDENTITY, [255; 4], Some(texture_id));
        commands.draw_mesh_with_texture(
            mesh_id,
            Mat4::from_translation(Vec3::X),
            [255; 4],
            Some(texture_id),
        );

        assert_eq!(commands.texture(texture_id).unwrap().width, 1);
        assert_eq!(commands.commands().len(), 2);
        assert!(commands.commands().iter().all(|command| matches!(
            command,
            GraphicCommand::DrawMesh {
                texture_id: Some(id),
                ..
            } if *id == texture_id
        )));
    }

    #[test]
    fn stats_count_instances_instead_of_only_draw_commands() {
        let mut commands = BasicCommandList::new();
        let mesh = Arc::new(BasicMesh::new(
            vec![BasicVertex {
                position: Vec3::ZERO,
                normal: Vec3::Y,
                uv: [0.0, 0.0],
                uv1: [0.0, 0.0],
            }],
            vec![0],
        ));
        let mesh_id = commands.register_mesh(mesh);
        commands.draw_mesh(mesh_id, Mat4::IDENTITY, [255; 4]);
        commands.draw_mesh(mesh_id, Mat4::from_translation(Vec3::X), [255; 4]);
        commands.draw_line(Vec3::ZERO, Vec3::X, [255; 4], 1.0, false, 0.0);
        commands.draw_line(Vec3::Y, Vec3::ONE, [255; 4], 1.0, false, 0.0);

        let stats = commands.stats();
        assert_eq!(stats.mesh_instances, 2);
        assert_eq!(stats.line_instances, 2);
        assert_eq!(stats.command_count, 2);
    }

    #[test]
    fn structure_hash_ignores_instance_transforms_but_content_hash_does_not() {
        let mesh = Arc::new(BasicMesh::new(
            vec![BasicVertex {
                position: Vec3::ZERO,
                normal: Vec3::Y,
                uv: [0.0, 0.0],
                uv1: [0.0, 0.0],
            }],
            vec![0],
        ));
        let build = |translation: Vec3| {
            let mut commands = BasicCommandList::new();
            let mesh_id = commands.register_mesh(Arc::clone(&mesh));
            commands.draw_mesh(mesh_id, Mat4::from_translation(translation), [255; 4]);
            commands
        };
        let first = build(Vec3::ZERO);
        let second = build(Vec3::X);

        assert_eq!(first.structure_hash(), second.structure_hash());
        assert_ne!(first.content_hash(), second.content_hash());
    }

    #[test]
    fn packet_structure_hash_excludes_transient_overlays() {
        let build = |end: Vec3| {
            let mut commands = BasicCommandList::new();
            commands.clear([0, 0, 0, 255]);
            commands.draw_line(Vec3::ZERO, end, [255; 4], 1.0, false, 0.0);
            commands
        };
        let first = build(Vec3::X);
        let second = build(Vec3::Y);

        // The overlay layer owns these commands; the retained world packet
        // must not change when a gizmo or selection outline moves.
        assert_eq!(
            first.packet_structure_hash(),
            second.packet_structure_hash()
        );
        assert_ne!(first.structure_hash(), second.structure_hash());

        let mut with_mesh = first.clone();
        with_mesh.draw_mesh(0, Mat4::IDENTITY, [255; 4]);
        assert_ne!(
            first.packet_structure_hash(),
            with_mesh.packet_structure_hash()
        );
    }

    #[test]
    fn overlay_state_hash_tracks_only_transient_payload() {
        let build = |end: Vec3| {
            let mut commands = BasicCommandList::new();
            commands.clear([0, 0, 0, 255]);
            commands.draw_line(Vec3::ZERO, end, [255; 4], 1.0, false, 0.0);
            commands
        };
        let first = build(Vec3::X);
        let moved = build(Vec3::Y);
        assert_ne!(first.overlay_state_hash(), moved.overlay_state_hash());

        let mut with_mesh = first.clone();
        with_mesh.draw_mesh(0, Mat4::from_translation(Vec3::Z), [255; 4]);
        assert_eq!(
            first.overlay_state_hash(),
            with_mesh.overlay_state_hash()
        );
    }

    #[test]
    fn lighting_changes_do_not_invalidate_the_retained_packet() {
        let mut first = BasicCommandList::new();
        first.clear([0, 0, 0, 255]);
        let mut second = first.clone();

        second.entity_lights.count = 2;
        second.entity_lights.words[0] = [1.0, 2.0, 3.0, 10.0];
        second.entity_lights.words[1] = [0.5, 0.4, 0.3, 2.0];
        second.entity_lights.words[2] = [0.0, -1.0, 0.0, 0.0];
        second.entity_lights.words[3] = [1.0, 1.0, 2.0, 0.0];
        second.entity_lights.words[4] = [-2.0, 1.0, 0.0, 4.0];

        assert_eq!(first.content_hash(), second.content_hash());
        assert_eq!(first.structure_hash(), second.structure_hash());

        // A structural change still has to invalidate the packet.
        second.draw_line(Vec3::ZERO, Vec3::X, [255; 4], 1.0, false, 0.0);
        assert_ne!(first.content_hash(), second.content_hash());
        assert_ne!(first.structure_hash(), second.structure_hash());
    }

    #[test]
    fn baked_slot_updates_patch_instances_without_rebuilding_the_packet() {
        let mut commands = BasicCommandList::new();
        commands.clear([0, 0, 0, 255]);
        commands.draw_mesh(0, Mat4::IDENTITY, [255; 4]);
        let content = commands.content_hash();
        let structure = commands.structure_hash();
        let instances = commands.instance_state_hash();

        commands.set_baked_slot(1, 3);
        assert_eq!(commands.content_hash(), content);
        assert_eq!(commands.structure_hash(), structure);
        assert_ne!(commands.instance_state_hash(), instances);

        let patched = commands.instance_state_hash();
        commands.baked = crate::baked_lighting::BakedLightingFrame {
            gpu: Arc::new(raf_agb::product::BakedLighting {
                revision: 9,
                ..raf_agb::product::BakedLighting::default()
            }),
            ..Default::default()
        };
        assert_ne!(commands.instance_state_hash(), patched);
        assert_eq!(commands.content_hash(), content);
    }
}
