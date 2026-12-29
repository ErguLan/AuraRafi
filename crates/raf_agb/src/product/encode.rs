//! Encode an owned retained revision into the shared native raster streams.

mod paint;
mod scene_primitives;
mod sky;
mod styled_paint;

use std::{collections::HashMap, ops::Range};

use glam::Mat4;

use crate::{Batch, DrawMode, Error, Instance, Result, Texture, Vertex, Workload};

use crate::product::{
    Command, Cull, Depth, Feature, Material, MaterialAlphaMode, MaterialParameters, Mesh,
    MeshSlotSpan, MeshSpan, Pipeline, ProductPacket, TextureGroup, MATERIAL_TEXTURE_SLOTS,
    MAX_PACKET_MATERIALS, MAX_PACKET_MESH_SLOTS, RASTER_BAKED_MASK, TERRAIN_LAYER_TEXTURE_SLOTS,
};

#[derive(Clone, Copy, Debug)]
pub(crate) struct InstanceStyle {
    pub raster_kind: u32,
    pub tint: [f32; 4],
}

pub(super) struct Encoded {
    pub workload: Workload,
    pub clear: [f32; 4],
    pub meshes: HashMap<(u32, bool), MeshSpan>,
    pub slots: HashMap<u32, MeshSlotSpan>,
    pub instances: HashMap<usize, Range<u32>>,
    pub instance_styles: HashMap<usize, InstanceStyle>,
}

pub(super) fn encode(packet: ProductPacket, limit: u64) -> Result<Encoded> {
    let ProductPacket {
        meshes,
        mesh_slots,
        materials,
        mut textures,
        mut texture_ids,
        texture_updates,
        terrain_layers,
        commands,
    } = packet;
    if mesh_slots.len() > MAX_PACKET_MESH_SLOTS {
        return Err(Error::Invalid("packet mesh slot table exceeds the bound"));
    }
    texture_ids.resize(textures.len(), 0);
    let white = u32::try_from(textures.len()).map_err(|_| Error::Invalid("too many textures"))?;
    textures.push(Texture::new([1, 1], vec![255; 4]).without_mipmaps());
    texture_ids.push(0);
    let overlay = Instance::new(Mat4::IDENTITY, [1.; 4]);
    let mut workload = Workload {
        textures,
        texture_ids,
        texture_updates,
        instances: vec![overlay],
        ..Workload::default()
    };
    // The implicit white texture is the last entry; an unset layer slot points
    // there so every executor binds a valid image.
    let mut layer_slots = [white; TERRAIN_LAYER_TEXTURE_SLOTS];
    if let Some(layers) = terrain_layers {
        for (slot, texture) in layer_slots.iter_mut().zip(layers) {
            *slot = u32::try_from(texture)
                .ok()
                .filter(|index| (*index as usize) < workload.textures.len())
                .ok_or(Error::Invalid("terrain layer references a missing texture"))?;
        }
    }
    workload.terrain_layers = layer_slots;
    // Index 0 is the legacy/no-material description. It is always present so
    // shaders can treat a zero material id as "use the previous path".
    workload.materials.push(MaterialParameters::default());
    let mut encoder = Encoder {
        workload,
        meshes: &meshes,
        materials: &materials,
        mesh_cache: HashMap::new(),
        slot_spans: HashMap::new(),
        instance_ranges: HashMap::new(),
        instance_styles: HashMap::new(),
        group_ids: HashMap::new(),
        material_ids: HashMap::new(),
        remaining: limit,
        limit,
        white,
        pipeline: Pipeline::SCENE,
        overlay: false,
        line_instance: None,
        last_mask: None,
        shadow_receiver: false,
        clear: [0., 0., 0., 1.],
        paint_scratch: styled_paint::PaintScratch::new(),
    };
    encoder.reserve(encoder.workload.bytes())?;
    for (index, slot) in mesh_slots.into_iter().enumerate() {
        encoder.mesh_slot(index as u32, slot)?;
    }
    let mut commands = commands.into_iter().enumerate().peekable();
    while let Some((index, command)) = commands.next() {
        if let Command::Paint(crate::product::Paint::Stroke(first)) = &command {
            if let Some((_, Command::Paint(crate::product::Paint::Stroke(next)))) = commands.peek()
            {
                if paint::can_join(first, next) {
                    encoder.stroke_pair(*first, Some(next.end))?;
                    commands.next();
                    continue;
                }
            }
        }
        if let (
            Command::StyledPaint { paint: crate::product::Paint::Stroke(a), style },
            Some((_, Command::StyledPaint { paint: crate::product::Paint::Stroke(b), style: other })),
        ) = (&command, commands.peek()) {
            if style.gradient.is_none() && paint::can_join(a, b) && style == other
                && encoder.joined_mark(*a, style, b.end)?
            {
                commands.next();
                continue;
            }
        }
        encoder.command(index, command)?;
    }
    // Only a trailing run of tools may move past the scene resolve. A CAD
    // board can interleave screen geometry, copper, pads and drills. Lifting
    // earlier lines over later meshes would change the authored paint order.
    let mut in_scene = false;
    for batch in encoder.workload.batches.iter_mut().rev() {
        if batch.mode.before_resolve() {
            in_scene = true;
        } else if in_scene && batch.mode == DrawMode::ViewportOverlay {
            batch.mode = DrawMode::SceneNoDepth;
        }
    }
    if encoder.workload.vertices.is_empty() {
        // A clear-only frame still needs valid vertex bindings on every API.
        encoder.add_vertices(&[vertex([0., 0.], [0., 0.], [0.; 4])])?;
    }
    if encoder.workload.texture_groups.is_empty() {
        encoder.white_group()?;
    }
    Ok(Encoded {
        workload: encoder.workload,
        clear: encoder.clear,
        meshes: encoder.mesh_cache,
        slots: encoder.slot_spans,
        instances: encoder.instance_ranges,
        instance_styles: encoder.instance_styles,
    })
}

struct Encoder<'a> {
    workload: Workload,
    meshes: &'a [Mesh],
    materials: &'a [Material],
    mesh_cache: HashMap<(u32, bool), MeshSpan>,
    slot_spans: HashMap<u32, MeshSlotSpan>,
    instance_ranges: HashMap<usize, Range<u32>>,
    instance_styles: HashMap<usize, InstanceStyle>,
    group_ids: HashMap<[u32; MATERIAL_TEXTURE_SLOTS], u32>,
    material_ids: HashMap<[u32; 16], u32>,
    remaining: u64,
    limit: u64,
    white: u32,
    pipeline: Pipeline,
    overlay: bool,
    line_instance: Option<u32>,
    last_mask: Option<u32>,
    shadow_receiver: bool,
    clear: [f32; 4],
    paint_scratch: styled_paint::PaintScratch,
}

/// Destination stream for one validated mesh batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShadowTarget {
    Visible,
    Sun,
    Local,
}

#[derive(Clone, Copy, Debug)]
struct ResolvedMaterial {
    tint: [f32; 4],
    group: u32,
    material: u32,
    textures: [u32; MATERIAL_TEXTURE_SLOTS],
    transparent: bool,
    two_sided: bool,
    terrain_layers: bool,
}

impl Encoder<'_> {
    fn command(&mut self, index: usize, command: Command) -> Result<()> {
        match command {
            Command::Clear(clear) => {
                if index != 0 {
                    return unsupported(Feature::Clear);
                }
                validate_color(clear)?;
                self.clear = clear;
            }
            Command::SetPipeline(pipeline) => {
                if ![
                    Pipeline::SCENE,
                    Pipeline::SCENE_TWO_SIDED,
                    Pipeline::LIT,
                    Pipeline::LIT_TWO_SIDED,
                    Pipeline::OVERLAY,
                    Pipeline::PARTICLE,
                ]
                .contains(&pipeline)
                {
                    return unsupported(Feature::Pipeline);
                }
                self.pipeline = pipeline;
            }
            Command::SetShadowReceiver(receiver) => self.shadow_receiver = receiver,
            Command::DrawMesh {
                mesh,
                material,
                instance,
            } => self.mesh(
                index,
                mesh,
                material,
                std::slice::from_ref(&instance),
                ShadowTarget::Visible,
            )?,
            Command::DrawMeshBatch {
                mesh,
                material,
                instances,
            } => self.mesh(index, mesh, material, &instances, ShadowTarget::Visible)?,
            Command::DrawMeshSlot {
                slot,
                material,
                instance,
            } => self.mesh_slot_draw(slot, material, instance, ShadowTarget::Visible)?,
            Command::DrawShadowSlot { slot, material, instance, local } => {
                let target = if local { ShadowTarget::Local } else { ShadowTarget::Sun };
                self.mesh_slot_draw(slot, material, instance, target)?;
            }
            Command::DrawShadowBatch {
                mesh,
                material,
                instances,
            } => {
                self.mesh(index, mesh, material, &instances, ShadowTarget::Sun)?;
            }
            Command::DrawLocalShadowBatch {
                mesh,
                material,
                instances,
            } => {
                self.mesh(index, mesh, material, &instances, ShadowTarget::Local)?;
            }
            Command::DrawLine(line) => self.line(line)?,
            Command::DrawLineBatch(lines) => {
                for line in lines {
                    self.line(line)?;
                }
            }
            Command::DrawGrid(grid) => self.grid(grid)?,
            Command::DrawSky(sky) => self.sky(index, sky)?,
            Command::SceneBackground(color) => self.scene_background(color)?,
            Command::DrawScreenTriangleBatch { vertices, material } => {
                if self.pipeline != Pipeline::OVERLAY {
                    return Err(Error::Unsupported(
                        "screen triangles require the overlay pipeline",
                    ));
                }
                self.screen_triangles(vertices, material, DrawMode::ViewportOverlay)?;
            }
            Command::Paint(paint) | Command::Cad { paint, .. } => self.paint(paint)?,
            Command::StyledPaint { paint, style } | Command::CadStyled { paint, style, .. } => {
                self.styled_paint(paint, &style)?;
            }
            Command::CadTriangles {
                vertices, material, ..
            } => self.screen_triangles(vertices, material, DrawMode::Overlay)?,
        }
        Ok(())
    }

    /// A clip-space fullscreen triangle in the scene group. It uses the white
    /// texture and the overlay pipeline, so the compositor can paint a canvas
    /// background that the scene viewport clips while RafUI stays full-target.
    fn scene_background(&mut self, color: [f32; 4]) -> Result<()> {
        validate_color(color)?;
        let vertices = [[-1., -1.], [3., -1.], [-1., 3.]].map(|[x, y]| Vertex {
            position: [x, y, 0.],
            uv: [1.; 2],
            rgba: color,
            normal: [0.; 3],
            uv1: [0.; 2],
            layer_weights: [0.; 4],
        });
        let group = self.white_group_with(self.white)?;
        self.screen_batch(&vertices, group, DrawMode::SceneNoDepth)
    }

    fn screen_triangles(
        &mut self,
        mut vertices: Vec<Vertex>,
        material: u32,
        mode: DrawMode,
    ) -> Result<()> {
        let resolved = self.material(material)?;
        for vertex in &mut vertices {
            validate_vertex(vertex)?;
            if !(0. ..=1.).contains(&vertex.position[2]) {
                return Err(Error::Invalid("screen triangle depth outside clip volume"));
            }
            multiply(&mut vertex.rgba, resolved.tint);
            if mode != DrawMode::ViewportOverlay
                || !matches!(vertex.normal[2], 5.0 | 6.0)
                || !vertex
                    .uv1
                    .iter()
                    .chain(vertex.layer_weights.iter())
                    .all(|v| v.is_finite())
            {
                vertex.normal = [0.; 3];
            }
        }
        self.screen_batch(&vertices, resolved.group, mode)
    }

    /// Reserves one fixed stream range and writes the initial slot payload.
    /// Unused capacity stays addressable: vertex padding is zeroed and index
    /// padding repeats the slot's first vertex, producing degenerate triangles.
    fn mesh_slot(&mut self, index: u32, slot: crate::product::MeshSlot) -> Result<()> {
        let capacity_vertices = slot.capacity_vertices as usize;
        let capacity_indices = slot.capacity_indices as usize;
        if capacity_vertices == 0
            || capacity_indices == 0
            || capacity_indices % 3 != 0
            || slot.vertices.len() > capacity_vertices
            || slot.indices.len() > capacity_indices
            || slot.indices.len() % 3 != 0
            || slot
                .indices
                .iter()
                .any(|value| *value as usize >= slot.vertices.len().max(1))
        {
            return Err(Error::Invalid("invalid packet mesh slot"));
        }
        for vertex in &slot.vertices {
            validate_vertex(vertex)?;
        }
        let vertices = self.vertex_range(capacity_vertices)?;
        self.workload.vertices.extend(slot.vertices.iter().copied());
        self.workload.vertices.resize(
            vertices.end as usize,
            Vertex {
                position: [0.; 3],
                uv: [0.; 2],
                rgba: [0.; 4],
                normal: [0.; 3],
                uv1: [0.; 2],
                layer_weights: [0.; 4],
            },
        );
        let indices = stream_range(self.workload.indices.len(), capacity_indices)?;
        self.reserve(std::mem::size_of::<u32>() as u64 * capacity_indices as u64)?;
        self.workload
            .indices
            .extend(slot.indices.iter().map(|value| vertices.start + *value));
        self.workload
            .indices
            .resize(indices.end as usize, vertices.start);
        self.slot_spans.insert(
            index,
            MeshSlotSpan {
                key: slot.key,
                vertices,
                indices,
            },
        );
        Ok(())
    }

    fn mesh_slot_draw(
        &mut self,
        slot: u32,
        material: u32,
        instance: Instance,
        target: ShadowTarget,
    ) -> Result<()> {
        let caster = target != ShadowTarget::Visible;
        if !caster && (self.overlay || self.pipeline == Pipeline::OVERLAY) {
            return Err(Error::Unsupported(
                "depth-tested meshes must precede overlays",
            ));
        }
        let span = self
            .slot_spans
            .get(&slot)
            .cloned()
            .ok_or(Error::Invalid("unknown mesh slot"))?;
        let resolved = self.material(material)?;
        let tint = resolved.tint;
        let transparent = self.pipeline.depth == Depth::ReadOnly
            || resolved.transparent
            || instance.tint[3] * tint[3] < 1.;
        let two_sided = resolved.two_sided || self.pipeline.cull == Cull::None;
        let mode = match (transparent, two_sided) {
            (false, false) => DrawMode::Scene,
            (false, true) => DrawMode::SceneTwoSided,
            (true, false) => DrawMode::SceneTransparent,
            (true, true) => DrawMode::SceneTransparentTwoSided,
        };
        if !instance
            .transform
            .as_flattened()
            .iter()
            .all(|value| value.is_finite())
        {
            return Err(Error::Invalid("non-finite instance transform"));
        }
        validate_color(instance.tint)?;
        let raster_kind = if self.shadow_receiver { 256 } else { 0 }
            | if two_sided { 512 } else { 0 }
            | if !caster && !self.pipeline.lit { 1024 } else { 0 }
            | if resolved.terrain_layers { 2048 } else { 0 }
            | ((resolved.material & 0xFF) << 16);
        let mut instance = instance;
        instance.raster_kind = raster_kind | (instance.raster_kind & RASTER_BAKED_MASK);
        multiply(&mut instance.tint, tint);
        let instance_range = stream_range(self.workload.instances.len(), 1)?;
        self.reserve(std::mem::size_of::<Instance>() as u64)?;
        self.workload.instances.push(instance);
        let batch = Batch {
            mode: if caster { DrawMode::Scene } else { mode },
            vertices: span.vertices,
            indices: Some(span.indices),
            instances: instance_range,
            texture: resolved.textures[0],
            texture_group: resolved.group,
        };
        match target {
            ShadowTarget::Visible => self.batch(batch)?,
            ShadowTarget::Sun => self.workload.shadow_batches.push(batch),
            ShadowTarget::Local => self.workload.local_shadow_batches.push(batch),
        }
        Ok(())
    }

    fn mesh(
        &mut self,
        command: usize,
        mesh: u32,
        material: u32,
        instances: &[Instance],
        target: ShadowTarget,
    ) -> Result<()> {
        let caster = target != ShadowTarget::Visible;
        if !caster && (self.overlay || self.pipeline == Pipeline::OVERLAY) {
            return Err(Error::Unsupported(
                "depth-tested meshes must precede overlays",
            ));
        }
        if instances.is_empty() {
            return Err(Error::Invalid("empty instance batch"));
        }
        let resolved = self.material(material)?;
        let tint = resolved.tint;
        // The batch mode is a pipeline state, so it must be decided from the
        // final per-instance tint before any range is merged. A mixed-alpha
        // batch keeps depth writes off for every instance; writing depth for
        // the opaque subset would let translucent neighbours occlude it.
        // Particle pipelines also test depth without writing it, even when a
        // particular sprite tint is fully opaque. Material `Blend` follows the
        // same rule even when the authored albedo happens to be opaque.
        let transparent = self.pipeline.depth == Depth::ReadOnly
            || resolved.transparent
            || instances
                .iter()
                .any(|instance| instance.tint[3] * tint[3] < 1.);
        let two_sided = resolved.two_sided || self.pipeline.cull == Cull::None;
        let mode = match (transparent, two_sided) {
            (false, false) => DrawMode::Scene,
            (false, true) => DrawMode::SceneTwoSided,
            (true, false) => DrawMode::SceneTransparent,
            (true, true) => DrawMode::SceneTransparentTwoSided,
        };
        let lit = caster || self.pipeline.lit || resolved.material > 0;
        let key = (mesh, lit);
        let ranges = if let Some(range) = self.mesh_cache.get(&key) {
            range.clone()
        } else {
            let data = self
                .meshes
                .get(mesh as usize)
                .ok_or(Error::Invalid("unknown mesh"))?;
            let vertices = &data.vertices;
            let count = if data.indices.is_empty() {
                vertices.len()
            } else {
                data.indices.len()
            };
            if count == 0 || count % 3 != 0 {
                return Err(Error::Invalid("invalid mesh triangle list"));
            }
            let range = self.vertex_range(vertices.len())?;
            for vertex in vertices {
                validate_vertex(vertex)?;
                if lit && vertex.normal == [0.; 3] {
                    return Err(Error::Invalid("lit mesh vertex has no normal"));
                }
            }
            if data.indices.iter().any(|&i| i as usize >= vertices.len()) {
                return Err(Error::Invalid("mesh index out of range"));
            }
            let strip = |mut vertex: Vertex| {
                if !key.1 {
                    vertex.normal = [0.; 3];
                }
                vertex
            };
            self.workload
                .vertices
                .extend(vertices.iter().copied().map(strip));
            let indices = if data.indices.is_empty() {
                None
            } else {
                let indices = stream_range(self.workload.indices.len(), data.indices.len())?;
                self.reserve(std::mem::size_of_val(data.indices.as_slice()) as u64)?;
                self.workload
                    .indices
                    .extend(data.indices.iter().map(|&i| range.start + i));
                Some(indices)
            };
            let ranges = MeshSpan {
                vertices: range,
                indices,
            };
            self.mesh_cache.insert(key, ranges.clone());
            ranges
        };
        // Bits 16..23 carry the material table index. Bits 0..15 keep the
        // existing raster-kind contract (line kinds, shadow receiver, culling)
        // and bit 10 marks unlit material shading.
        let raster_kind = if self.shadow_receiver { 256 } else { 0 }
            | if two_sided { 512 } else { 0 }
            | if !caster && !self.pipeline.lit {
                1024
            } else {
                0
            }
            | if resolved.terrain_layers { 2048 } else { 0 }
            | ((resolved.material & 0xFF) << 16);
        self.instance_styles
            .insert(command, InstanceStyle { raster_kind, tint });
        let instance_range = stream_range(self.workload.instances.len(), instances.len())?;
        self.reserve(std::mem::size_of_val(instances) as u64)?;
        for instance in instances {
            if !instance
                .transform
                .as_flattened()
                .iter()
                .all(|v| v.is_finite())
            {
                return Err(Error::Invalid("non-finite instance transform"));
            }
            validate_color(instance.tint)?;
        }
        self.workload
            .instances
            .extend(instances.iter().map(|instance| {
                let mut instance = *instance;
                let baked = if caster {
                    0
                } else {
                    instance.raster_kind & RASTER_BAKED_MASK
                };
                instance.raster_kind = raster_kind | baked;
                multiply(&mut instance.tint, tint);
                instance
            }));
        self.instance_ranges.insert(command, instance_range.clone());
        let batch = Batch {
            // Shadow casting stays on the validated `Scene` mode even when the
            // visible batch is two-sided or translucent.
            mode: if caster { DrawMode::Scene } else { mode },
            vertices: ranges.vertices,
            indices: ranges.indices,
            instances: instance_range,
            texture: resolved.textures[0],
            texture_group: resolved.group,
        };
        match target {
            ShadowTarget::Sun => self.workload.shadow_batches.push(batch),
            ShadowTarget::Local => self.workload.local_shadow_batches.push(batch),
            ShadowTarget::Visible => self.batch(batch)?,
        }
        Ok(())
    }

    fn overlay_triangles(&mut self, vertices: &[Vertex], texture: u32) -> Result<()> {
        let group = self.white_group_with(texture)?;
        self.screen_batch(vertices, group, DrawMode::Overlay)
    }

    fn white_group_with(&mut self, base: u32) -> Result<u32> {
        let group = [base, self.white, self.white, self.white, self.white];
        self.ensure_group(group)
    }

    fn white_group(&mut self) -> Result<u32> {
        let white = self.white;
        let group = [white; MATERIAL_TEXTURE_SLOTS];
        // Called after the implicit white texture exists.
        self.ensure_group(group)
    }

    fn ensure_group(&mut self, textures: [u32; MATERIAL_TEXTURE_SLOTS]) -> Result<u32> {
        if let Some(index) = self.group_ids.get(&textures) {
            return Ok(*index);
        }
        let index = self.workload.texture_groups.len();
        let index_u32 =
            u32::try_from(index).map_err(|_| Error::Invalid("too many texture groups"))?;
        self.reserve(std::mem::size_of::<TextureGroup>() as u64)?;
        self.workload.texture_groups.push(TextureGroup { textures });
        self.group_ids.insert(textures, index_u32);
        Ok(index_u32)
    }

    fn ensure_material(&mut self, parameters: MaterialParameters) -> Result<u32> {
        // Four vec4 rows: factors, params, emissive and terrain tiling.
        let key: [u32; 16] = bytemuck::cast(parameters);
        if let Some(index) = self.material_ids.get(&key) {
            return Ok(*index);
        }
        if self.workload.materials.len() >= MAX_PACKET_MATERIALS {
            return Err(Error::Budget {
                requested: self.workload.materials.len() as u64 + 1,
                available: MAX_PACKET_MATERIALS as u64,
            });
        }
        let index = u32::try_from(self.workload.materials.len())
            .map_err(|_| Error::Invalid("too many materials"))?;
        self.reserve(std::mem::size_of::<MaterialParameters>() as u64)?;
        self.workload.materials.push(parameters);
        self.material_ids.insert(key, index);
        Ok(index)
    }

    fn screen_batch(&mut self, vertices: &[Vertex], group: u32, mode: DrawMode) -> Result<()> {
        self.screen_batch_with(vertices, group, mode, 0)
    }

    fn screen_batch_with(
        &mut self,
        vertices: &[Vertex],
        group: u32,
        mode: DrawMode,
        instance: u32,
    ) -> Result<()> {
        if vertices.is_empty() || vertices.len() % 3 != 0 {
            return Err(Error::Invalid("invalid overlay triangle list"));
        }
        if self.overlay && mode.is_scene() {
            return Err(Error::Invalid(
                "scene triangles must precede retained UI composition",
            ));
        }
        let vertices = self.add_vertices(vertices)?;
        self.overlay |= mode == DrawMode::Overlay;
        let texture = self
            .workload
            .texture_groups
            .get(group as usize)
            .map(|group| group.textures[0])
            .unwrap_or(self.white);
        self.batch(Batch {
            mode,
            vertices,
            indices: None,
            instances: instance..instance + 1,
            texture,
            texture_group: group,
        })
    }

    fn vertex_range(&mut self, count: usize) -> Result<Range<u32>> {
        let range = stream_range(self.workload.vertices.len(), count)?;
        self.reserve((count as u64).saturating_mul(size_of::<Vertex>() as u64))?;
        Ok(range)
    }

    fn add_vertices(&mut self, vertices: &[Vertex]) -> Result<Range<u32>> {
        let range = self.vertex_range(vertices.len())?;
        self.workload.vertices.extend_from_slice(vertices);
        Ok(range)
    }

    fn batch(&mut self, batch: Batch) -> Result<()> {
        if let Some(last) = self.workload.batches.last_mut() {
            if last.mode == batch.mode
                && last.texture == batch.texture
                && last.texture_group == batch.texture_group
            {
                if last.indices.is_none()
                    && batch.indices.is_none()
                    && last.instances == batch.instances
                    && last.vertices.end == batch.vertices.start
                {
                    last.vertices.end = batch.vertices.end;
                    return Ok(());
                }
                if last.vertices == batch.vertices
                    && last.indices == batch.indices
                    && last.instances.end == batch.instances.start
                {
                    last.instances.end = batch.instances.end;
                    return Ok(());
                }
            }
        }
        self.reserve(size_of::<Batch>() as u64)?;
        self.workload.batches.push(batch);
        Ok(())
    }

    fn material(&mut self, index: u32) -> Result<ResolvedMaterial> {
        let material = self
            .materials
            .get(index as usize)
            .copied()
            .ok_or(Error::Invalid("unknown material"))?;
        material.validate()?;
        let mut textures = [self.white; MATERIAL_TEXTURE_SLOTS];
        for (slot, texture) in textures
            .iter_mut()
            .zip(material.texture_slots().into_iter())
        {
            if let Some(texture) = texture {
                *slot = self.texture(texture)?;
            }
        }
        let group = self.ensure_group(textures)?;
        let parameters = if material.authored {
            self.ensure_material(material.parameters())?
        } else {
            0
        };
        Ok(ResolvedMaterial {
            tint: material.tint,
            group,
            material: parameters,
            textures,
            transparent: material.authored && material.alpha_mode == MaterialAlphaMode::Blend,
            two_sided: material.double_sided,
            terrain_layers: material.authored && material.terrain_layers,
        })
    }

    fn texture(&self, texture: u32) -> Result<u32> {
        if texture >= self.white {
            return Err(Error::Invalid("unknown texture or atlas"));
        }
        Ok(texture)
    }

    fn reserve(&mut self, bytes: u64) -> Result<()> {
        self.remaining = self.remaining.checked_sub(bytes).ok_or(Error::Budget {
            requested: self
                .limit
                .saturating_sub(self.remaining)
                .saturating_add(bytes),
            available: self.limit,
        })?;
        Ok(())
    }
}

fn unsupported<T>(feature: Feature) -> Result<T> {
    Err(Error::Unsupported(feature.name()))
}

fn stream_range(start: usize, count: usize) -> Result<Range<u32>> {
    let start = u32::try_from(start).map_err(|_| Error::Invalid("stream exceeds range limit"))?;
    let count = u32::try_from(count).map_err(|_| Error::Invalid("stream exceeds range limit"))?;
    Ok(start
        ..start
            .checked_add(count)
            .ok_or(Error::Invalid("stream exceeds range limit"))?)
}

fn validate_color(color: [f32; 4]) -> Result<()> {
    if color.into_iter().all(|value| (0.0..=1.0).contains(&value)) {
        Ok(())
    } else {
        Err(Error::Invalid("RGBA must be finite and normalized"))
    }
}

fn validate_vertex(vertex: &Vertex) -> Result<()> {
    validate_color(vertex.rgba)?;
    if vertex
        .position
        .iter()
        .chain(&vertex.uv)
        .chain(&vertex.normal)
        .all(|v| v.is_finite())
    {
        Ok(())
    } else {
        Err(Error::Invalid("non-finite vertex data"))
    }
}

pub(crate) fn multiply(color: &mut [f32; 4], tint: [f32; 4]) {
    color
        .iter_mut()
        .zip(tint)
        .for_each(|(v, factor)| *v *= factor);
}

fn vertex([x, y]: [f32; 2], uv: [f32; 2], rgba: [f32; 4]) -> Vertex {
    Vertex {
        position: [2. * x - 1., 1. - 2. * y, 0.],
        uv,
        rgba,
        normal: [0.; 3],
        uv1: uv,
        layer_weights: [0.; 4],
    }
}
