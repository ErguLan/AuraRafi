//! Pass recording and final composition of canvas and retained UI layers.
//!
//! One `ProductDevice` owns the target. Executors that support layers keep two
//! retained packets on the same device: a scene packet (canvas + scene commands
//! + scene environment) and a UI packet (retained RafUI paint). Each half is
//! rebuilt only when its own fingerprint changes and both are drawn in one
//! target acquisition and one present. Executors without layered support keep
//! the single combined packet used before this path existed.
//!
//! There is no blit chain, no intermediate GPU texture, and no second renderer.

use std::sync::{Arc, Once};
use std::time::Instant;

use raf_agb::product::{
    Command, FrameUniforms, PacketHandle, PacketKey, ProductDevice, ProductPacket,
};
use raf_agb::Backend;

use crate::api_graphic_basic::canvas_presenter::{append_cpu_output, CanvasTargetRect};
use crate::api_graphic_basic::command_list::GraphicCommand;
use crate::api_graphic_basic::device::SceneFrameOutput;
use crate::api_graphic_basic::product_composition::{
    linear_rgba, prepare_product_packet, prepare_product_scene, scene_frame_uniforms,
    ProductFrameBuilder, PRODUCT_OVERLAY_PACKET_KEY,
};
use crate::api_graphic_basic::ui_surface::DirectUiSurfaceHost;
use crate::scene_renderer::SceneRenderFrame;

use super::{EditorCanvasLayer, EditorComposedFrame, EditorCompositorMetrics, EditorUiLayer};

/// Retained packet key for the RafUI half. The scene keeps
/// `PRODUCT_SCENE_PACKET_KEY` (1) through `ProductFrameBuilder::default`.
const UI_PACKET_KEY: PacketKey = PacketKey(2);
const ORDERED_PACKET_KEY: PacketKey = PacketKey(4);

pub struct NativeEditorCompositor {
    // Single-packet path used by every executor without layered support.
    builder: ProductFrameBuilder,
    revision: u64,
    fingerprint: Option<CompositionFingerprint>,
    handle: Option<PacketHandle>,
    // Two retained packets for executors that draw both halves in one pass.
    scene_builder: ProductFrameBuilder,
    scene_revision: u64,
    scene_fingerprint: Option<SceneFingerprint>,
    scene_instance_hash: Option<u64>,
    scene_handle: Option<PacketHandle>,
    // Camera-sorted draws share scene depth and lighting, before overlays.
    ordered_builder: ProductFrameBuilder,
    ordered_revision: u64,
    ordered_packet: Option<(u64, PacketHandle)>,
    ui_builder: ProductFrameBuilder,
    ui_revision: u64,
    ui_fingerprint: Option<UiFingerprint>,
    ui_handle: Option<PacketHandle>,
    // Transient editor overlays: rebuilt every frame, never part of the
    // retained world packet.
    overlay_builder: ProductFrameBuilder,
    overlay_revision: u64,
    overlay_handle: Option<PacketHandle>,
    overlay_state: Option<u64>,
    layered: Option<bool>,
    clear_color: [u8; 4],
    metrics: EditorCompositorMetrics,
    /// Opt-in profiler state: command debug strings from the last scene frame.
    last_scene_command_debug: Vec<String>,
}

impl NativeEditorCompositor {
    pub fn new(
        _graphics: &crate::api_graphic_basic::ui_surface::NativeGraphicsContext<'_>,
        clear_color: [u8; 4],
    ) -> Self {
        Self::empty(clear_color)
    }

    fn empty(clear_color: [u8; 4]) -> Self {
        Self {
            builder: ProductFrameBuilder::default(),
            revision: 0,
            fingerprint: None,
            handle: None,
            scene_builder: ProductFrameBuilder::default(),
            scene_revision: 0,
            scene_fingerprint: None,
            scene_instance_hash: None,
            scene_handle: None,
            ordered_builder: ProductFrameBuilder::new(ORDERED_PACKET_KEY),
            ordered_revision: 0,
            ordered_packet: None,
            ui_builder: ProductFrameBuilder::new(UI_PACKET_KEY),
            ui_revision: 0,
            ui_fingerprint: None,
            ui_handle: None,
            overlay_builder: ProductFrameBuilder::new(PRODUCT_OVERLAY_PACKET_KEY),
            overlay_revision: 0,
            overlay_handle: None,
            overlay_state: None,
            layered: None,
            clear_color,
            metrics: EditorCompositorMetrics::default(),
            last_scene_command_debug: Vec::new(),
        }
    }

    /// Drops every retained packet identity after a surface or device switch.
    /// The next frame rebuilds both halves from their sources.
    pub fn release_canvas(&mut self) {
        self.fingerprint = None;
        self.handle = None;
        self.builder.clear();
        self.scene_fingerprint = None;
        self.scene_instance_hash = None;
        self.scene_handle = None;
        self.scene_builder.clear();
        self.ordered_builder.clear();
        self.ordered_packet = None;
        self.last_scene_command_debug.clear();
        self.ui_fingerprint = None;
        self.ui_handle = None;
        self.ui_builder.clear();
        self.overlay_handle = None;
        self.overlay_builder.clear();
        self.overlay_state = None;
        self.layered = None;
    }

    pub fn metrics(&self) -> EditorCompositorMetrics {
        self.metrics
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn compose<B, F>(
        &mut self,
        device: &mut ProductDevice<B>,
        target_size: [u32; 2],
        canvas_layer: Option<EditorCanvasLayer>,
        ui: &mut DirectUiSurfaceHost,
        logical_size: [u32; 2],
        raster_scale: f32,
        resolve: F,
    ) -> Result<EditorComposedFrame, String>
    where
        B: Backend,
        F: FnMut(&str) -> String,
    {
        let mut ui_layers = [EditorUiLayer {
            host: ui,
            target_rect: CanvasTargetRect::full(target_size),
            logical_size,
            raster_scale,
        }];
        self.compose_layers(device, target_size, canvas_layer, &mut ui_layers, resolve)
    }

    pub(crate) fn compose_layers<B, F>(
        &mut self,
        device: &mut ProductDevice<B>,
        target_size: [u32; 2],
        canvas_layer: Option<EditorCanvasLayer>,
        ui_layers: &mut [EditorUiLayer<'_>],
        resolve: F,
    ) -> Result<EditorComposedFrame, String>
    where
        B: Backend,
        F: FnMut(&str) -> String,
    {
        let layered = device.supports_layers();
        if self.layered != Some(layered) {
            self.reset_for_path(layered);
        }
        if layered {
            self.compose_layered(device, target_size, canvas_layer, ui_layers, resolve)
        } else {
            self.compose_single(device, target_size, canvas_layer, ui_layers, resolve)
        }
    }

    /// Drops the retained identity of the previous composition path so a
    /// backend switch never mixes packets. Revision counters stay monotonic;
    /// the freshly cleared builders accept the next value.
    fn reset_for_path(&mut self, layered: bool) {
        // Key 1 is shared by the combined packet and the scene packet. Keep the
        // next revision above whichever path prepared it last; key 2 tracks its
        // own counter across switches.
        if layered {
            self.scene_revision = self.scene_revision.max(self.revision);
        } else {
            self.revision = self.revision.max(self.scene_revision);
        }
        self.fingerprint = None;
        self.handle = None;
        self.builder.clear();
        self.scene_fingerprint = None;
        self.scene_instance_hash = None;
        self.scene_handle = None;
        self.scene_builder.clear();
        self.ordered_builder.clear();
        self.ordered_packet = None;
        self.last_scene_command_debug.clear();
        self.ui_fingerprint = None;
        self.ui_handle = None;
        self.ui_builder.clear();
        self.overlay_handle = None;
        self.overlay_builder.clear();
        self.overlay_state = None;
        self.layered = Some(layered);
    }

    fn compose_single<B, F>(
        &mut self,
        device: &mut ProductDevice<B>,
        target_size: [u32; 2],
        canvas_layer: Option<EditorCanvasLayer>,
        ui_layers: &mut [EditorUiLayer<'_>],
        mut resolve: F,
    ) -> Result<EditorComposedFrame, String>
    where
        B: Backend,
        F: FnMut(&str) -> String,
    {
        self.metrics.begin_frame();
        self.metrics.layered = false;
        let clear = linear_clear(self.clear_color);
        let patchable =
            device.supports_frame_instance_patches() && device.supports_frame_mesh_patches();
        for layer in ui_layers.iter_mut() {
            layer.host.refresh_paint_revision();
        }
        self.builder.set_split_transient_overlays(false);
        let fingerprint = CompositionFingerprint::new(
            &canvas_layer,
            &ui_layers[..],
            target_size,
            patchable,
            false,
        );
        let mut changed = self.fingerprint != Some(fingerprint) || self.handle.is_none();
        if changed && scene_profile_enabled() {
            let prev_scene = self.fingerprint.map(|f| f.scene);
            let prev_ui = self.fingerprint.map(|f| f.ui);
            let scene_part_changed = prev_scene != Some(fingerprint.scene);
            let ui_part_changed = prev_ui != Some(fingerprint.ui);
            if let Some(layer) = canvas_layer.as_ref() {
                if let SceneFrameOutput::Scene(frame) = layer.output.as_ref() {
                    let summaries = frame.commands.debug_command_summaries();
                    let mut first_diff = None;
                    if self.last_scene_command_debug.len() == summaries.len() {
                        for (index, (before, after)) in self
                            .last_scene_command_debug
                            .iter()
                            .zip(summaries.iter())
                            .enumerate()
                        {
                            if before != after {
                                first_diff = Some((index, before.clone(), after.clone()));
                                break;
                            }
                        }
                    }
                    tracing::info!(
                        handle_none = self.handle.is_none(),
                        scene_part_changed,
                        ui_part_changed,
                        commands = frame.commands.commands().len(),
                        prev_commands = self.last_scene_command_debug.len(),
                        structure = frame.commands.structure_hash(),
                        packet_structure = frame.commands.packet_structure_hash(),
                        content = frame.commands.content_hash(),
                        world_structure = frame.commands.world_structure_hash(),
                        world_instance = frame.commands.world_instance_hash(),
                        ordered = frame.commands.ordered_draw_hash(),
                        environment = ?frame.commands.environment.as_ref().map(|e| (
                            e.sun_direction.to_array(),
                            e.sun.to_array(),
                            e.sky_top.to_array(),
                            e.sky_horizon.to_array(),
                            e.ambient.to_array(),
                        )),
                        shadow_casters = frame.commands.shadows.as_ref().map(|s| s.geometry.casters.len()),
                        local_casters = frame.commands.local_shadow_casters.as_ref().map(|l| l.casters.len()),
                        first_diff = ?first_diff,
                        previous = ?self.fingerprint,
                        current = ?fingerprint,
                        "single packet fingerprint changed"
                    );
                    self.last_scene_command_debug = summaries;
                }
            }
        }

        // Camera and viewport come from the canvas regardless of whether this
        // frame reprepares the packet; an idle frame still has to draw with the
        // retained scene camera, not the default one.
        let mut uniforms = composition_uniforms(canvas_layer.as_ref(), target_size);
        // Clear features the active backend cannot execute. Never draw with a
        // shadow or filter request that the device silently ignores.
        let dropped = drop_unsupported_features(
            &mut uniforms,
            device.supports_shadows(),
            device.supports_scene_filter(),
            device.info().backend,
        );
        let mut canvas_layers = 0;

        if !changed {
            if let (Some(handle), Some(layer)) = (self.handle, canvas_layer.as_ref()) {
                if let SceneFrameOutput::Scene(frame) = layer.output.as_ref() {
                    let instance_hash = frame.commands.instance_state_hash();
                    if self.scene_instance_hash != Some(instance_hash)
                        || device.supports_frame_mesh_patches()
                    {
                        if apply_retained_patches(
                            &mut self.builder,
                            device,
                            handle,
                            frame,
                            instance_hash,
                            &mut self.scene_instance_hash,
                        )
                        .is_err()
                        {
                            changed = true;
                        }
                    }
                }
            }
        }

        if changed {
            self.revision = self.revision.wrapping_add(1).max(1);
            self.builder.clear_geometry_keep_textures();
            match canvas_layer.as_ref() {
                Some(layer) => match layer.output.as_ref() {
                    SceneFrameOutput::Scene(frame) => {
                        let rect = layer.target_rect.normalized(target_size);
                        if rect[2] <= 0.0 || rect[3] <= 0.0 {
                            self.builder.append_empty(clear, self.revision)?;
                        } else {
                            let full = rect == [0.0, 0.0, 1.0, 1.0];
                            self.builder.append_scene_placed(
                                frame,
                                self.revision,
                                if full { None } else { Some(clear) },
                                (!full).then_some(rect),
                            )?;
                            canvas_layers = 1;
                        }
                    }
                    SceneFrameOutput::CpuPixels(_) => {
                        self.builder.append_empty(clear, self.revision)?;
                        let rect = layer.target_rect.normalized(target_size);
                        if append_cpu_output(
                            self.builder.packet_mut(),
                            rect,
                            layer.output.as_ref(),
                            layer.source_size,
                        )? {
                            canvas_layers = 1;
                        }
                    }
                },
                None => self.builder.append_empty(clear, self.revision)?,
            }
            self.scene_instance_hash = canvas_layer.as_ref().and_then(|layer| {
                if let SceneFrameOutput::Scene(frame) = layer.output.as_ref() {
                    Some(frame.commands.instance_state_hash())
                } else {
                    None
                }
            });

            let mut ui_frames = Vec::with_capacity(ui_layers.len());
            for layer in ui_layers.iter_mut() {
                let rect = layer.target_rect.normalized(target_size);
                let painted = layer.host.append_product_paint_frame(
                    self.builder.packet_mut(),
                    target_size,
                    [
                        rect[0] * target_size[0] as f32,
                        rect[1] * target_size[1] as f32,
                        rect[2] * target_size[0] as f32,
                        rect[3] * target_size[1] as f32,
                    ],
                    layer.logical_size,
                    layer.raster_scale,
                    |key| resolve(key),
                )?;
                ui_frames.push(painted);
            }

            if trace_enabled() {
                trace_packet("single", self.builder.packet());
            }
            let profile_prepare_started = Instant::now();
            let handle = prepare_product_scene(device, &mut self.builder)?;
            let profile_prepare_ms = profile_prepare_started.elapsed().as_secs_f64() * 1000.0;
            self.handle = Some(handle);
            // Appending retained UI can advance its paint revision when the
            // text atlas or an image enters the packet. Fingerprint the state
            // after that work; storing the pre-append value made the next
            // otherwise idle frame rebuild and re-upload the whole scene.
            self.fingerprint = Some(CompositionFingerprint::new(
                &canvas_layer,
                &ui_layers[..],
                target_size,
                patchable,
                false,
            ));
            self.metrics.canvas_layers = canvas_layers;
            self.metrics.ui_layers = ui_frames.len() as u32;
            self.metrics.scene_packet_revision = self.revision;
            self.metrics.ui_packet_revision = self.revision;
            self.metrics.scene_packet_rebuilds = 1;
            self.metrics.ui_packet_rebuilds = 1;
            self.metrics.layer_count = 1;
            if trace_enabled() {
                trace_product_frame(
                    &uniforms,
                    ui_layers.len(),
                    dropped,
                    "single",
                    self.metrics.scene_packet_revision,
                    self.metrics.ui_packet_revision,
                    1,
                );
            }

            let handle = self.handle.expect("product handle was just prepared");
            let profile_draw_started = Instant::now();
            let draw = device.draw(handle, &uniforms).map_err(|error| {
                format!(
                    "product draw failed at {}x{}: {error}",
                    target_size[0], target_size[1]
                )
            })?;
            if scene_profile_enabled() {
                tracing::info!(
                    prepare_ms = profile_prepare_ms,
                    draw_ms = profile_draw_started.elapsed().as_secs_f64() * 1000.0,
                    "single compose profile"
                );
            }
            self.metrics.record_draw(draw);

            return Ok(EditorComposedFrame {
                ui_layers: ui_frames,
                metrics: self.metrics,
            });
        }

        let handle = self
            .handle
            .ok_or_else(|| "compositor has no prepared product packet".to_string())?;
        let draw = device.draw(handle, &uniforms).map_err(|error| {
            format!(
                "product draw failed at {}x{}: {error}",
                target_size[0], target_size[1]
            )
        })?;
        self.metrics.layer_count = 1;
        self.metrics.record_draw(draw);

        Ok(EditorComposedFrame {
            ui_layers: Vec::new(),
            metrics: self.metrics,
        })
    }

    /// Builds and prepares the transient overlay packet for this frame.
    ///
    /// The overlay packet is intentionally rebuilt every frame: gizmos and
    /// selection outlines move with the manipulated object. It is small
    /// (lines and screen triangles only) and draws after the retained world
    /// with the same camera and depth target, so the 88 MiB world packet stays
    /// untouched.
    fn prepare_overlay_layer<B: Backend>(
        &mut self,
        device: &mut ProductDevice<B>,
        canvas: Option<&EditorCanvasLayer>,
        target_size: [u32; 2],
        clear: [f32; 4],
    ) -> Result<Option<PacketHandle>, String> {
        let Some(layer) = canvas else {
            self.overlay_handle = None;
            return Ok(None);
        };
        let SceneFrameOutput::Scene(frame) = layer.output.as_ref() else {
            self.overlay_handle = None;
            return Ok(None);
        };
        if frame.commands.preserve_paint_order || !frame.commands.has_transient_overlays() {
            self.overlay_handle = None;
            self.overlay_state = None;
            return Ok(None);
        }
        let rect = layer.target_rect.normalized(target_size);
        if rect[2] <= 0.0 || rect[3] <= 0.0 {
            self.overlay_handle = None;
            self.overlay_state = None;
            return Ok(None);
        }
        let state = overlay_state_key(frame, target_size, rect);
        if self.overlay_state == Some(state) {
            if let Some(handle) = self.overlay_handle {
                return Ok(Some(handle));
            }
        }
        let placement = (rect != [0.0, 0.0, 1.0, 1.0]).then_some(rect);
        self.overlay_revision = self.overlay_revision.wrapping_add(1).max(1);
        self.overlay_builder.set_split_transient_overlays(false);
        self.overlay_builder.clear();
        if !self
            .overlay_builder
            .append_overlay(frame, self.overlay_revision, clear, placement)?
        {
            self.overlay_handle = None;
            return Ok(None);
        }
        let handle = prepare_product_packet(device, &mut self.overlay_builder, "overlay")?;
        self.overlay_handle = Some(handle);
        self.overlay_state = Some(state);
        Ok(Some(handle))
    }

    fn prepare_ordered_layer<B: Backend>(
        &mut self,
        device: &mut ProductDevice<B>,
        frame: Option<&SceneRenderFrame>,
    ) -> Result<Option<PacketHandle>, String> {
        let Some((source, state)) = frame.and_then(|frame| {
            frame.commands.ordered_draw_hash().map(|state| (frame, state))
        }) else {
            if let Some((_, handle)) = self.ordered_packet {
                device.release(handle).map_err(|error| error.to_string())?;
                self.ordered_packet = None;
                self.ordered_builder.clear();
            }
            return Ok(None);
        };
        if let Some((previous, handle)) = self.ordered_packet {
            if previous == state {
                return Ok(Some(handle));
            }
        }
        // No placement background or second sky. The first packet already
        // owns the target clear and the camera viewport applies to both.
        let sorted = SceneRenderFrame {
            commands: source.commands.ordered_draws().expect("ordered draw boundary"),
            stats: source.stats.clone(),
            ..*source
        };
        self.ordered_revision = self.ordered_revision.wrapping_add(1).max(1);
        self.ordered_builder.clear_geometry_keep_textures();
        self.ordered_builder.append_scene(&sorted, self.ordered_revision)?;
        let handle = prepare_product_packet(device, &mut self.ordered_builder, "ordered")?;
        self.ordered_packet = Some((state, handle));
        Ok(Some(handle))
    }

    fn compose_layered<B, F>(
        &mut self,
        device: &mut ProductDevice<B>,
        target_size: [u32; 2],
        canvas_layer: Option<EditorCanvasLayer>,
        ui_layers: &mut [EditorUiLayer<'_>],
        mut resolve: F,
    ) -> Result<EditorComposedFrame, String>
    where
        B: Backend,
        F: FnMut(&str) -> String,
    {
        let profile = scene_profile_enabled();
        let profile_started = Instant::now();
        let mut profile_ui_ms = 0.0;
        let mut profile_prepare_ms = 0.0;
        let mut profile_draw_ms = 0.0;
        let profile_paint_revisions = profile.then(|| {
            ui_layers
                .iter()
                .map(|layer| layer.host.paint_revision())
                .collect::<Vec<_>>()
        });
        self.metrics.begin_frame();
        self.metrics.layered = true;
        let clear = linear_clear(self.clear_color);
        // Both packets draw with the scene camera. When there is no canvas the
        // UI packet is alone and its clear becomes the editor background.
        let mut uniforms = composition_uniforms(canvas_layer.as_ref(), target_size);
        let dropped = drop_unsupported_features(
            &mut uniforms,
            device.supports_shadows(),
            device.supports_scene_filter(),
            device.info().backend,
        );

        let patchable =
            device.supports_frame_instance_patches() && device.supports_frame_mesh_patches();
        for layer in ui_layers.iter_mut() {
            layer.host.refresh_paint_revision();
        }
        // A CAD board starts with screen triangles, followed by grid lines,
        // bodies, traces and pads. Extracting all triangles and lines into a
        // later packet paints the board over its copper and drill holes.
        let split_overlays = !canvas_layer.as_ref().is_some_and(|layer| {
            matches!(layer.output.as_ref(), SceneFrameOutput::Scene(frame)
                if frame.commands.preserve_paint_order)
        });
        self.scene_builder.set_split_transient_overlays(split_overlays);
        self.scene_builder.set_split_ordered_draws(patchable);
        let scene_fingerprint = SceneFingerprint::new(&canvas_layer, patchable, split_overlays);
        let ui_fingerprint = UiFingerprint::new(&ui_layers[..], target_size);
        let mut scene_changed = canvas_layer.is_some()
            && (self.scene_fingerprint != Some(scene_fingerprint) || self.scene_handle.is_none());
        let ui_changed = self.ui_fingerprint != Some(ui_fingerprint) || self.ui_handle.is_none();

        if scene_changed && scene_profile_enabled() {
            if let Some(layer) = canvas_layer.as_ref() {
                if let SceneFrameOutput::Scene(frame) = layer.output.as_ref() {
                    tracing::info!(
                        previous = ?self.scene_fingerprint,
                        current = ?scene_fingerprint,
                        structure = frame.commands.structure_hash(),
                        content = frame.commands.content_hash(),
                        commands = frame.commands.commands().len(),
                        meshes = frame.commands.mesh_count(),
                        textures = frame.commands.texture_count(),
                        batch_instances = frame.commands.batched_instance_count(),
                        lines = frame
                            .commands
                            .commands()
                            .iter()
                            .filter(|command| matches!(
                                command,
                                GraphicCommand::DrawLine { .. }
                                    | GraphicCommand::DrawLineBatch { .. }
                            ))
                            .count(),
                        screen_triangles = frame
                            .commands
                            .commands()
                            .iter()
                            .map(|command| match command {
                                GraphicCommand::DrawScreenTriangleBatch { triangles } => {
                                    triangles.len()
                                }
                                _ => 0,
                            })
                            .sum::<usize>(),
                        environment = ?frame.commands.environment.as_ref().map(|environment| (
                            environment.sun_direction.to_array(),
                            environment.sun.to_array(),
                            environment.ambient.to_array(),
                            environment.sky_top.to_array(),
                            environment.halo_strength,
                        )),
                        shadow_casters = ?frame.commands.shadows.as_ref().map(|shadow| {
                            shadow
                                .geometry
                                .casters
                                .iter()
                                .map(|caster| Arc::as_ptr(&caster.mesh) as usize as u64)
                                .collect::<Vec<_>>()
                        }),
                        packet_reuse = frame.commands.packet_reuse,
                        patchable,
                        world_batch_instances = frame
                            .commands
                            .world_commands()
                            .iter()
                            .map(|command| match command {
                                GraphicCommand::DrawMeshBatch { instances, .. } => instances.len(),
                                GraphicCommand::DrawMesh { .. }
                                | GraphicCommand::DrawMeshSlot { .. } => 1,
                                _ => 0,
                            })
                            .sum::<usize>(),
                        world_mesh_commands = frame
                            .commands
                            .world_commands()
                            .iter()
                            .filter(|command| {
                                matches!(
                                    command,
                                    GraphicCommand::DrawMesh { .. }
                                        | GraphicCommand::DrawMeshBatch { .. }
                                        | GraphicCommand::DrawMeshSlot { .. }
                                )
                            })
                            .count(),
                        shadow_slotted = frame.commands.shadows.as_ref().map(|shadow| {
                            shadow
                                .geometry
                                .casters
                                .iter()
                                .filter(|caster| frame.commands.shadow_slot(caster).is_some())
                                .count()
                        }),
                        world_commands = frame.commands.world_commands().len(),
                        world_sig = ?frame
                            .commands
                            .world_commands()
                            .iter()
                            .map(|command| match command {
                                GraphicCommand::DrawMesh {
                                    mesh_id,
                                    texture_id,
                                    material,
                                    color,
                                    ..
                                } => format!(
                                    "M:{mesh_id}:{texture_id:?}:{material:?}:{}",
                                    u8::from(color[3] == u8::MAX)
                                ),
                                GraphicCommand::DrawMeshBatch {
                                    mesh_id,
                                    texture_id,
                                    material,
                                    instances,
                                } => format!(
                                    "B:{mesh_id}:{texture_id:?}:{material:?}:{}:{}",
                                    instances.len(),
                                    u8::from(
                                        instances.iter().all(|i| i.color[3] == u8::MAX)
                                    )
                                ),
                                GraphicCommand::DrawMeshSlot {
                                    mesh_id,
                                    texture_id,
                                    material,
                                    color,
                                    slot_key,
                                    ..
                                } => format!(
                                    "S:{slot_key}:{mesh_id}:{texture_id:?}:{material:?}:{}",
                                    u8::from(color[3] == u8::MAX)
                                ),
                                GraphicCommand::SetPipeline(pipeline) => {
                                    format!("P:{pipeline:?}")
                                }
                                GraphicCommand::SetShadowReceiver(enabled) => {
                                    format!("R:{enabled}")
                                }
                                GraphicCommand::DrawLine { .. }
                                | GraphicCommand::DrawLineBatch { .. }
                                | GraphicCommand::DrawScreenTriangleBatch { .. }
                                | GraphicCommand::DrawGrid { .. } => "L".to_string(),
                                GraphicCommand::Clear { .. } => "C".to_string(),
                            })
                            .collect::<Vec<_>>(),
                        world_structure = frame.commands.world_structure_hash(),
                        materials = ?(0..frame.commands.material_count())
                            .map(|index| format!(
                                "{index}:{:?}",
                                frame.commands.material(index).map(|material| (
                                    material.terrain_layers,
                                    material.textures,
                                    material.alpha_mode,
                                    material.roughness,
                                    material.metallic,
                                    material.emissive,
                                    material.terrain_tiling,
                                ))
                            ))
                            .collect::<Vec<_>>(),
                        texture_count = frame.commands.texture_count(),
                        mesh_count = frame.commands.mesh_count(),
                        packet_structure = frame.commands.packet_structure_hash(),
                        world_instance = frame.commands.world_instance_hash(),
                        ordered = frame.commands.ordered_draw_hash(),
                        shadow = ?frame.commands.shadows.as_ref().map(|s| (
                            s.geometry.casters.len(),
                            s.geometry.content_key,
                        )),
                        local_shadow = ?frame.commands.local_shadow_casters.as_ref().map(|l| (
                            l.casters.len(),
                            l.content_key,
                        )),
                        "scene packet fingerprint changed"
                    );
                    let summaries = frame.commands.debug_command_summaries();
                    if !self.last_scene_command_debug.is_empty() {
                        if self.last_scene_command_debug.len() != summaries.len() {
                            tracing::info!(
                                previous = self.last_scene_command_debug.len(),
                                current = summaries.len(),
                                "scene command count changed"
                            );
                        }
                        for (index, (before, after)) in self
                            .last_scene_command_debug
                            .iter()
                            .zip(summaries.iter())
                            .enumerate()
                        {
                            if before != after {
                                tracing::info!(
                                    index,
                                    before = %before,
                                    after = %after,
                                    "scene command changed"
                                );
                                break;
                            }
                        }
                    }
                    self.last_scene_command_debug = summaries;
                }
            }
        }

        self.metrics.canvas_layers = canvas_layer_count(canvas_layer.as_ref(), target_size);
        self.metrics.ui_layers = ui_layers.len() as u32;

        if !scene_changed {
            if let (Some(handle), Some(layer)) = (self.scene_handle, canvas_layer.as_ref()) {
                if let SceneFrameOutput::Scene(frame) = layer.output.as_ref() {
                    let instance_hash = frame.commands.world_instance_hash();
                    if self.scene_instance_hash != Some(instance_hash)
                        || device.supports_frame_mesh_patches()
                    {
                        if apply_retained_patches(
                            &mut self.scene_builder,
                            device,
                            handle,
                            frame,
                            instance_hash,
                            &mut self.scene_instance_hash,
                        )
                        .is_err()
                        {
                            // A rejected patch must not leave stale instances
                            // visible. Rebuild this frame.
                            scene_changed = true;
                        }
                    }
                }
            }
        }

        if scene_changed {
            self.scene_revision = self.scene_revision.wrapping_add(1).max(1);
            self.scene_builder.clear_geometry_keep_textures();
            let layer = canvas_layer
                .as_ref()
                .expect("a scene fingerprint change requires a canvas layer");
            match layer.output.as_ref() {
                SceneFrameOutput::Scene(frame) => {
                    let rect = layer.target_rect.normalized(target_size);
                    if rect[2] <= 0.0 || rect[3] <= 0.0 {
                        self.scene_builder
                            .append_empty(clear, self.scene_revision)?;
                    } else {
                        let full = rect == [0.0, 0.0, 1.0, 1.0];
                        self.scene_builder.append_scene_placed(
                            frame,
                            self.scene_revision,
                            if full { None } else { Some(clear) },
                            (!full).then_some(rect),
                        )?;
                    }
                }
                SceneFrameOutput::CpuPixels(_) => {
                    self.scene_builder
                        .append_empty(clear, self.scene_revision)?;
                    let rect = layer.target_rect.normalized(target_size);
                    append_cpu_output(
                        self.scene_builder.packet_mut(),
                        rect,
                        layer.output.as_ref(),
                        layer.source_size,
                    )?;
                }
            }
            if trace_enabled() {
                trace_packet("scene", self.scene_builder.packet());
            }
            let prepare_started = Instant::now();
            let handle = prepare_product_scene(device, &mut self.scene_builder)?;
            profile_prepare_ms += prepare_started.elapsed().as_secs_f64() * 1000.0;
            self.scene_handle = Some(handle);
            self.scene_fingerprint = Some(scene_fingerprint);
            self.metrics.scene_packet_revision = self.scene_revision;
            self.metrics.scene_packet_rebuilds = 1;
            self.scene_instance_hash = canvas_layer.as_ref().and_then(|layer| {
                if let SceneFrameOutput::Scene(frame) = layer.output.as_ref() {
                    Some(frame.commands.world_instance_hash())
                } else {
                    None
                }
            });
        }

        let mut ui_frames = Vec::new();
        if ui_changed {
            let ui_started = Instant::now();
            self.ui_revision = self.ui_revision.wrapping_add(1).max(1);
            self.ui_builder.clear();
            // The retained UI packet is one clear plus the paint commands; the
            // compositor owns the background and the host never emits Clear.
            self.ui_builder.append_empty(clear, self.ui_revision)?;
            ui_frames.reserve(ui_layers.len());
            for layer in ui_layers.iter_mut() {
                let rect = layer.target_rect.normalized(target_size);
                let painted = layer.host.append_product_paint_frame(
                    self.ui_builder.packet_mut(),
                    target_size,
                    [
                        rect[0] * target_size[0] as f32,
                        rect[1] * target_size[1] as f32,
                        rect[2] * target_size[0] as f32,
                        rect[3] * target_size[1] as f32,
                    ],
                    layer.logical_size,
                    layer.raster_scale,
                    |key| resolve(key),
                )?;
                ui_frames.push(painted);
            }
            if trace_enabled() {
                trace_packet("ui", self.ui_builder.packet());
            }
            let prepare_started = Instant::now();
            let handle = prepare_product_packet(device, &mut self.ui_builder, "UI")?;
            profile_prepare_ms += prepare_started.elapsed().as_secs_f64() * 1000.0;
            profile_ui_ms += ui_started.elapsed().as_secs_f64() * 1000.0;
            self.ui_handle = Some(handle);
            // Freeze the fingerprint after the append: atlas or image residency
            // can advance the host revision while the packet is produced, and
            // the next idle frame must match the produced commands.
            self.ui_fingerprint = Some(UiFingerprint::new(&ui_layers[..], target_size));
            self.metrics.ui_packet_revision = self.ui_revision;
            self.metrics.ui_packet_rebuilds = 1;
        }

        let ordered_source = canvas_layer.as_ref().and_then(|layer| {
            let rect = layer.target_rect.normalized(target_size);
            match layer.output.as_ref() {
                SceneFrameOutput::Scene(frame) if patchable && rect[2] > 0.0 && rect[3] > 0.0 => {
                    Some(frame.as_ref())
                }
                _ => None,
            }
        });
        let ordered_started = Instant::now();
        let previous_ordered = self.ordered_revision;
        let ordered_handle = self.prepare_ordered_layer(device, ordered_source)?;
        let ordered_ms = ordered_started.elapsed().as_secs_f64() * 1000.0;
        profile_prepare_ms += ordered_ms;
        let overlay_handle =
            self.prepare_overlay_layer(device, canvas_layer.as_ref(), target_size, clear)?;
        let mut handles = Vec::with_capacity(4);
        if canvas_layer.is_some() {
            if let Some(handle) = self.scene_handle {
                handles.push(handle);
            }
        }
        if let Some(handle) = ordered_handle {
            handles.push(handle);
        }
        if let Some(handle) = overlay_handle {
            handles.push(handle);
        }
        if let Some(handle) = self.ui_handle {
            handles.push(handle);
        }
        if handles.is_empty() {
            return Err("compositor has no prepared product packet".to_string());
        }
        self.metrics.layer_count = handles.len() as u32;
        if trace_enabled() && (scene_changed || ui_changed) {
            trace_product_frame(
                &uniforms,
                ui_layers.len(),
                dropped,
                "layered",
                self.metrics.scene_packet_revision,
                self.metrics.ui_packet_revision,
                handles.len(),
            );
        }

        let draw_started = Instant::now();
        let draw = device.draw_layers(&handles, &uniforms).map_err(|error| {
            format!(
                "product draw failed at {}x{}: {error}",
                target_size[0], target_size[1]
            )
        })?;
        profile_draw_ms += draw_started.elapsed().as_secs_f64() * 1000.0;
        self.metrics.record_draw(draw);
        if profile {
            tracing::info!(
                scene_changed,
                ui_changed,
                ordered_changed = previous_ordered != self.ordered_revision,
                ordered_ms,
                overlay = overlay_handle.is_some(),
                layers = handles.len(),
                ui_ms = profile_ui_ms,
                prepare_ms = profile_prepare_ms,
                draw_ms = profile_draw_ms,
                total_ms = profile_started.elapsed().as_secs_f64() * 1000.0,
                paint_revisions = ?profile_paint_revisions,
                scene_fingerprint = ?scene_fingerprint,
                "layered compose profile"
            );
        }

        Ok(EditorComposedFrame {
            ui_layers: ui_frames,
            metrics: self.metrics,
        })
    }
}

/// Applies the retained instance and slot geometry of one frame in a single
/// AGB submission.
///
/// `Ok(true)` means the retained packet may advance its recorded state.
/// `Ok(false)` is a budget deferral: nothing was partially written, and the
/// same request must be repeated on the next frame without rebuilding the
/// packet. `Err` means the frame topology can no longer be patched and the
/// caller must rebuild the retained scene.
fn apply_retained_patches<B: Backend>(
    builder: &mut ProductFrameBuilder,
    device: &mut ProductDevice<B>,
    handle: PacketHandle,
    frame: &SceneRenderFrame,
    instance_hash: u64,
    applied_instance_hash: &mut Option<u64>,
) -> Result<bool, String> {
    let instances_changed = *applied_instance_hash != Some(instance_hash);
    let instance_batches = if instances_changed {
        match builder.dynamic_instance_patches(frame) {
            Ok(Some(patches)) => patches,
            Ok(None) => {
                if scene_profile_enabled() {
                    let (instance, shadow, local, slots) = builder.patch_binding_counts();
                    tracing::info!(
                        instance_bindings = instance,
                        shadow_bindings = shadow,
                        local_shadow_bindings = local,
                        mesh_slot_bindings = slots,
                        "retained instance patch rejected: frame topology no longer matches bindings"
                    );
                }
                return Err("dynamic instance patches are unavailable".to_string());
            }
            Err(error) => {
                if scene_profile_enabled() {
                    tracing::info!(%error, "retained instance patch failed");
                }
                return Err("dynamic instance patches are unavailable".to_string());
            }
        }
    } else {
        Vec::new()
    };
    let instance_patches = instance_batches
        .iter()
        .map(|patch| (patch.product_command, patch.instances.as_slice()))
        .collect::<Vec<_>>();
    let slot_patches = if device.supports_frame_mesh_patches() {
        match builder.dynamic_mesh_slot_patches(frame) {
            Ok(Some(patches)) => patches,
            Ok(None) => {
                if scene_profile_enabled() {
                    tracing::info!("retained mesh slot patch rejected: slot topology changed");
                }
                return Err("dynamic mesh slot patches are unavailable".to_string());
            }
            Err(error) => {
                if scene_profile_enabled() {
                    tracing::info!(%error, "retained mesh slot patch failed");
                }
                return Err("dynamic mesh slot patches are unavailable".to_string());
            }
        }
    } else {
        Vec::new()
    };
    let mesh_patches = slot_patches
        .iter()
        .map(|patch| raf_agb::product::MeshSlotPatch {
            slot: patch.slot,
            vertices: patch.vertices.as_slice(),
            indices: patch.indices.as_slice(),
        })
        .collect::<Vec<_>>();
    if instance_patches.is_empty() && mesh_patches.is_empty() {
        if instances_changed {
            *applied_instance_hash = Some(instance_hash);
        }
        return Ok(true);
    }
    match device.apply_frame_patches(handle, &instance_patches, &mesh_patches) {
        Ok(outcome) if outcome.is_applied() => {
            if instances_changed {
                *applied_instance_hash = Some(instance_hash);
            }
            builder.note_mesh_slot_patches(frame, &slot_patches);
            Ok(true)
        }
        // A budget denial keeps the resident packet intact: the caller defers
        // the same request to the next frame instead of rebuilding the world.
        Ok(_) => {
            if scene_profile_enabled() {
                tracing::info!(
                    instance_patches = instance_patches.len(),
                    mesh_patches = mesh_patches.len(),
                    "retained frame patch deferred by the executor"
                );
            }
            Ok(false)
        }
        Err(error) => {
            if scene_profile_enabled() {
                tracing::info!(
                    %error,
                    instance_patches = instance_patches.len(),
                    mesh_patches = mesh_patches.len(),
                    "retained frame patch rejected by the executor"
                );
            }
            Err("retained frame patches were rejected".to_string())
        }
    }
}

fn linear_clear(color: [u8; 4]) -> [f32; 4] {
    linear_rgba(color)
}

/// Cached identity of the transient overlay layer. Camera movement leaves the
/// world-space gizmo/selection/grid payload unchanged, so the overlay packet is
/// reused until a handle actually moves or the canvas rect changes.
fn overlay_state_key(frame: &SceneRenderFrame, target_size: [u32; 2], rect: [f32; 4]) -> u64 {
    let mut hash = frame.commands.overlay_state_hash();
    let mut mix = |value: u64| {
        hash = (hash ^ value).wrapping_mul(0x0000_0100_0000_01b3);
    };
    mix(frame.width as u64);
    mix(frame.height as u64);
    mix(target_size[0] as u64);
    mix(target_size[1] as u64);
    for value in rect {
        mix(value.to_bits() as u64);
    }
    hash
}

/// Camera, lighting, shadows and canvas viewport shared by every packet.
fn composition_uniforms(
    canvas: Option<&EditorCanvasLayer>,
    target_size: [u32; 2],
) -> FrameUniforms {
    let mut uniforms = FrameUniforms::default();
    uniforms.viewport = [0.0, 0.0, 1.0, 1.0];
    if let Some(layer) = canvas {
        if let SceneFrameOutput::Scene(frame) = layer.output.as_ref() {
            uniforms = scene_frame_uniforms(frame);
            uniforms.viewport = layer.target_rect.normalized(target_size);
        }
    }
    uniforms
}

fn canvas_layer_count(canvas: Option<&EditorCanvasLayer>, target_size: [u32; 2]) -> u32 {
    let Some(layer) = canvas else {
        return 0;
    };
    let rect = layer.target_rect.normalized(target_size);
    if rect[2] <= 0.0 || rect[3] <= 0.0 {
        return 0;
    }
    match layer.output.as_ref() {
        SceneFrameOutput::Scene(_) => 1,
        SceneFrameOutput::CpuPixels(pixels) => u32::from(!pixels.is_empty()),
    }
}

fn trace_enabled() -> bool {
    std::env::var_os("RAF_AGB_TRACE_FRAME").is_some()
}

/// Graphics features that were requested by the frame but removed because the
/// active backend cannot execute them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DroppedFeatures {
    shadows: bool,
    scene_filter: bool,
}

/// Per-process warning gates. These live beside the compositor that performs
/// the capability check; each feature warns exactly once per process.
static SHADOWS_UNSUPPORTED_WARNED: Once = Once::new();
static SCENE_FILTER_UNSUPPORTED_WARNED: Once = Once::new();

/// Removes features the device cannot execute before the draw and reports the
/// first occurrence per process. The frame never pretends the feature ran.
fn drop_unsupported_features(
    uniforms: &mut FrameUniforms,
    supports_shadows: bool,
    supports_scene_filter: bool,
    backend: &'static str,
) -> DroppedFeatures {
    let mut dropped = DroppedFeatures::default();
    if uniforms.shadows.is_some() && !supports_shadows {
        uniforms.shadows = None;
        dropped.shadows = true;
        warn_unsupported_feature(
            &SHADOWS_UNSUPPORTED_WARNED,
            "shadows",
            "graphics.unsupported.shadows",
            backend,
        );
    }
    if uniforms.scene_filter && !supports_scene_filter {
        uniforms.scene_filter = false;
        dropped.scene_filter = true;
        warn_unsupported_feature(
            &SCENE_FILTER_UNSUPPORTED_WARNED,
            "scene_filter",
            "graphics.unsupported.scene_filter",
            backend,
        );
    }
    dropped
}

fn warn_unsupported_feature(
    once: &'static Once,
    feature: &'static str,
    code: &'static str,
    backend: &'static str,
) {
    once.call_once(|| {
        let detail = format!("{backend} does not support {feature}; the frame draws without it");
        tracing::warn!(
            feature = feature,
            code = code,
            detail = %detail,
            "graphics feature dropped"
        );
    });
}

/// One retained packet summary for the live native host.
fn trace_packet(role: &'static str, packet: &ProductPacket) {
    let mut clear = None;
    let mut sky = None;
    let mut background = 0;
    let mut paints = 0;
    for command in &packet.commands {
        match command {
            Command::Clear(color) => clear = Some(*color),
            Command::SceneBackground(_) => background += 1,
            Command::DrawSky(backdrop) => sky = Some(*backdrop),
            Command::Paint(_) | Command::StyledPaint { .. } => paints += 1,
            Command::Cad { .. } | Command::CadStyled { .. } => paints += 1,
            _ => {}
        }
    }
    tracing::info!(
        role,
        commands = packet.commands.len(),
        meshes = packet.meshes.len(),
        textures = packet.textures.len(),
        paints,
        background,
        ?clear,
        sky = ?sky.map(|sky| (
            sky.zenith,
            sky.horizon,
            sky.ground,
            sky.haze,
            sky.sun_disk_cos,
            sky.halo,
            sky.halo_cos,
            sky.stars_density,
            sky.stars_intensity,
        )),
        "agb.compose.packet"
    );
}

/// Bounded composition trace for the live native host.
///
/// Enable with `RAF_AGB_TRACE_FRAME=1`. It reports the chosen path, both packet
/// revisions and the camera, lighting style, and viewport the shaders receive,
/// which is the first thing to check when the editor and a headless capture
/// disagree.
fn trace_product_frame(
    uniforms: &FrameUniforms,
    ui_layers: usize,
    dropped: DroppedFeatures,
    path: &'static str,
    scene_revision: u64,
    ui_revision: u64,
    layers: usize,
) {
    tracing::info!(
        path,
        scene_revision,
        ui_revision,
        layer_count = layers,
        ui_layers,
        viewport = ?uniforms.viewport,
        eye = ?uniforms.camera.world_position,
        view_projection = ?uniforms.camera.view_projection,
        toward_light = ?uniforms.light.toward_light,
        light_color = ?uniforms.light.color,
        exposure_ev = uniforms.environment.exposure_ev,
        ambient = uniforms.environment.ambient,
        ambient_tint = ?uniforms.environment.ambient_tint,
        authored = uniforms.environment.authored,
        improved = uniforms.environment.improved,
        toon_steps = uniforms.environment.toon_steps,
        toon_softness = uniforms.environment.toon_softness,
        shadows = uniforms.shadows.is_some(),
        shadow_dropped = dropped.shadows,
        filter_dropped = dropped.scene_filter,
        "agb.compose.trace"
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CompositionFingerprint {
    scene: SceneFingerprint,
    ui: UiFingerprint,
}

impl CompositionFingerprint {
    fn new(
        canvas: &Option<EditorCanvasLayer>,
        ui_layers: &[EditorUiLayer<'_>],
        target_size: [u32; 2],
        patchable: bool,
        split_transient_overlays: bool,
    ) -> Self {
        Self {
            scene: SceneFingerprint::new(canvas, patchable, split_transient_overlays),
            ui: UiFingerprint::new(ui_layers, target_size),
        }
    }
}

/// Scene identity: a new canvas Arc, kind or placement. Camera, target size and
/// resolution-scale changes never advance it: the scene packet is authored in
/// its own geometry and the viewport travels in frame uniforms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SceneFingerprint {
    canvas: CanvasFingerprint,
}

impl SceneFingerprint {
    fn new(
        canvas: &Option<EditorCanvasLayer>,
        patchable: bool,
        split_transient_overlays: bool,
    ) -> Self {
        Self {
            canvas: CanvasFingerprint::new(canvas, patchable, split_transient_overlays),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CanvasFingerprint {
    None,
    Scene {
        content: u64,
        rect: [u32; 4],
    },
    Cpu {
        ptr: usize,
        len: usize,
        rect: [u32; 4],
        source_size: [u32; 2],
    },
}

impl CanvasFingerprint {
    fn new(
        canvas: &Option<EditorCanvasLayer>,
        patchable: bool,
        split_transient_overlays: bool,
    ) -> Self {
        let Some(layer) = canvas else {
            return Self::None;
        };
        let rect = [
            layer.target_rect.x,
            layer.target_rect.y,
            layer.target_rect.width,
            layer.target_rect.height,
        ];
        match layer.output.as_ref() {
            SceneFrameOutput::Scene(frame) => Self::Scene {
                content: if split_transient_overlays {
                    if frame.commands.packet_reuse && patchable {
                        frame.commands.world_structure_hash()
                    } else {
                        frame.commands.packet_content_hash()
                    }
                } else if frame.commands.packet_reuse && patchable {
                    frame.commands.structure_hash()
                } else {
                    frame.commands.content_hash()
                },
                rect,
            },
            SceneFrameOutput::CpuPixels(pixels) => Self::Cpu {
                ptr: Arc::as_ptr(&layer.output) as *const () as usize,
                len: pixels.len(),
                rect,
                source_size: layer.source_size,
            },
        }
    }
}

/// UI identity: paint revisions, target rects, logical size, raster scale and
/// the physical target they resolve against. Scene changes never advance it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct UiFingerprint {
    target_size: [u32; 2],
    hash: u64,
}

impl UiFingerprint {
    fn new(ui_layers: &[EditorUiLayer<'_>], target_size: [u32; 2]) -> Self {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for layer in ui_layers {
            hash = fnv(hash, layer.host.paint_revision());
            hash = fnv(hash, u64::from(layer.target_rect.x));
            hash = fnv(hash, u64::from(layer.target_rect.y));
            hash = fnv(hash, u64::from(layer.target_rect.width));
            hash = fnv(hash, u64::from(layer.target_rect.height));
            hash = fnv(hash, u64::from(layer.logical_size[0]));
            hash = fnv(hash, u64::from(layer.logical_size[1]));
            hash = fnv(hash, u64::from(layer.raster_scale.to_bits()));
        }
        Self { target_size, hash }
    }
}

fn fnv(hash: u64, value: u64) -> u64 {
    (hash ^ value).wrapping_mul(0x0000_0100_0000_01b3)
}

/// Opt-in composition profiling. The environment is read once so the hot path
/// does not touch the process environment on every frame.
fn scene_profile_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("RAF_SCENE_PROFILE").is_some())
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc, sync::Arc};

    use glam::{Mat4, Vec3};
    use raf_agb::product::{Layer, ProductDevice};
    use raf_agb::{
        AdapterInfo, Backend, Error as AgbError, Frame, FrameMetrics, FramePlan, Output,
        Result as AgbResult, Workload,
    };
    use raf_ui::{StudioUiPalette, UiNode, UiNodeKind};

    use super::*;
    use crate::api_graphic_basic::capabilities::GraphicsMemoryBudget;
    use crate::api_graphic_basic::command_list::BasicCommandList;
    use crate::api_graphic_basic::mesh::{BasicMesh, BasicVertex};
    use crate::api_graphic_basic::pipeline::BasicPipelineKind;
    use crate::api_graphic_basic::ui_surface::{DirectUiSurfaceHost, UiSurface};
    use crate::scene_renderer::{FrameStats, SceneRenderFrame};

    #[derive(Default)]
    struct ProbeState {
        next: u32,
        uploads: u32,
        draws: Vec<Vec<u32>>,
        clears: Vec<[f32; 4]>,
    }

    /// Records translated residents and the selected clear without a GPU.
    #[derive(Clone)]
    struct LayerProbe {
        info: AdapterInfo,
        state: Rc<RefCell<ProbeState>>,
        layered: bool,
    }

    impl Backend for LayerProbe {
        type Resident = u32;

        fn info(&self) -> &AdapterInfo {
            &self.info
        }

        fn supports_layers(&self) -> bool {
            self.layered
        }

        fn supports_frame_instance_patches(&self) -> bool {
            true
        }

        // The probe accepts instance and mesh-slot ranges without a GPU, so it
        // exercises the retained patch path the real backends advertise.
        fn supports_frame_mesh_patches(&self) -> bool {
            true
        }

        fn configure(&mut self, _: &FramePlan) -> AgbResult<()> {
            Ok(())
        }

        fn upload(&mut self, _: &Workload) -> AgbResult<u32> {
            let mut state = self.state.borrow_mut();
            state.uploads += 1;
            state.next += 1;
            Ok(state.next)
        }

        unsafe fn patch(&mut self, _: &mut u32, _: raf_agb::ResourcePatch<'_>) -> AgbResult<()> {
            Ok(())
        }

        fn draw(
            &mut self,
            resident: &u32,
            plan: &FramePlan,
            frame: &Frame,
        ) -> AgbResult<FrameMetrics> {
            self.draw_layers(
                &[Layer {
                    resident,
                    scene: true,
                }],
                plan,
                frame,
            )
        }

        fn draw_layers(
            &mut self,
            layers: &[Layer<'_, u32>],
            _: &FramePlan,
            frame: &Frame,
        ) -> AgbResult<FrameMetrics> {
            if layers.len() > 1 && !self.layered {
                return Err(AgbError::Unsupported("layered composition"));
            }
            let mut state = self.state.borrow_mut();
            let ids: Vec<u32> = layers.iter().map(|layer| *layer.resident).collect();
            state.draws.push(ids.clone());
            state.clears.push(frame.clear);
            Ok(FrameMetrics {
                draw_calls: ids.len() as u32,
                submits: 1,
                ..Default::default()
            })
        }

        fn wait(&mut self) -> AgbResult<()> {
            Ok(())
        }

        fn capture(&mut self) -> AgbResult<Vec<u8>> {
            Err(AgbError::Invalid("the layer probe has no pixels"))
        }
    }

    fn open_probe(layered: bool) -> (ProductDevice<LayerProbe>, Rc<RefCell<ProbeState>>) {
        let state = Rc::new(RefCell::new(ProbeState::default()));
        let probe = LayerProbe {
            info: AdapterInfo {
                backend: "layer-probe",
                name: "CPU".into(),
                driver: String::new(),
                hardware: false,
                max_texture: 16384,
                max_buffer: u32::MAX.into(),
                gpu_timestamps: false,
            },
            state: Rc::clone(&state),
            layered,
        };
        let mut device = ProductDevice::new(probe, GraphicsMemoryBudget::potato()).unwrap();
        device.configure([320, 200], Output::Capture).unwrap();
        (device, state)
    }

    fn retained_canvas(size: [u32; 2]) -> Arc<SceneFrameOutput> {
        retained_canvas_with_clear(size, [12, 18, 24, 255])
    }

    fn retained_canvas_with_clear(size: [u32; 2], clear: [u8; 4]) -> Arc<SceneFrameOutput> {
        retained_canvas_with_clear_at(size, clear, Vec3::ZERO)
    }

    fn retained_canvas_with_clear_at(
        size: [u32; 2],
        clear: [u8; 4],
        translation: Vec3,
    ) -> Arc<SceneFrameOutput> {
        let mut commands = BasicCommandList::new();
        commands.clear(clear);
        let mesh = Arc::new(BasicMesh::new(
            vec![
                BasicVertex {
                    position: Vec3::ZERO,
                    normal: Vec3::Y,
                    uv: [0.0, 0.0],
                    uv1: [0.0, 0.0],
                },
                BasicVertex {
                    position: Vec3::X,
                    normal: Vec3::Y,
                    uv: [1.0, 0.0],
                    uv1: [1.0, 0.0],
                },
                BasicVertex {
                    position: Vec3::Y,
                    normal: Vec3::Y,
                    uv: [0.0, 1.0],
                    uv1: [0.0, 1.0],
                },
            ],
            vec![0, 1, 2],
        ));
        let mesh_id = commands.register_mesh(mesh);
        commands.set_pipeline(BasicPipelineKind::FlatColor);
        commands.draw_mesh(
            mesh_id,
            Mat4::from_translation(translation),
            [200, 40, 30, 255],
        );
        Arc::new(SceneFrameOutput::Scene(Arc::new(SceneRenderFrame {
            commands,
            view_proj: Mat4::IDENTITY,
            light_dir: Vec3::Y,
            width: size[0],
            height: size[1],
            texture_cache_budget_bytes: 0,
            stats: FrameStats::default(),
        })))
    }

    fn retained_line_canvas(size: [u32; 2], end: Vec3) -> Arc<SceneFrameOutput> {
        let mut commands = BasicCommandList::new();
        commands.clear([12, 18, 24, 255]);
        commands.draw_line(Vec3::ZERO, end, [255, 128, 40, 255], 1.5, false, 0.0);
        Arc::new(SceneFrameOutput::Scene(Arc::new(SceneRenderFrame {
            commands,
            view_proj: Mat4::IDENTITY,
            light_dir: Vec3::Y,
            width: size[0],
            height: size[1],
            texture_cache_budget_bytes: 0,
            stats: FrameStats::default(),
        })))
    }

    fn ui_host() -> DirectUiSurfaceHost {
        let root = UiNode::new("root", UiNodeKind::Root)
            .with_style(StudioUiPalette::IndustrialDark.panel_style());
        DirectUiSurfaceHost::new(
            UiSurface::new("layers", StudioUiPalette::IndustrialDark, root),
            [9, 9, 10, 255],
        )
    }

    fn compose(
        compositor: &mut NativeEditorCompositor,
        device: &mut ProductDevice<LayerProbe>,
        canvas: Option<Arc<SceneFrameOutput>>,
        ui: &mut DirectUiSurfaceHost,
        size: [u32; 2],
    ) -> EditorComposedFrame {
        let canvas_layer = canvas.map(|output| EditorCanvasLayer {
            output,
            source_size: size,
            target_rect: CanvasTargetRect::full(size),
        });
        let mut layers = [EditorUiLayer {
            host: ui,
            target_rect: CanvasTargetRect::full(size),
            logical_size: [160, 100],
            raster_scale: 1.0,
        }];
        compositor
            .compose_layers(device, size, canvas_layer, &mut layers, |key| {
                key.to_string()
            })
            .expect("composition")
    }

    #[test]
    fn alpha_sort_replaces_only_ordered_draws_and_preserves_receiver_and_bake() {
        let size = [320, 200];
        let canvas = retained_canvas(size);
        let SceneFrameOutput::Scene(source) = canvas.as_ref() else { unreachable!() };
        let sorted = |order: [f32; 2]| {
            let mut frame = source.as_ref().clone();
            let list = &mut frame.commands;
            list.set_pipeline(BasicPipelineKind::PbrLitTwoSided);
            list.set_shadow_receiver(false);
            list.begin_ordered_draws();
            list.draw_grid(0., 1., false);
            for z in order {
                let index = list.draw_mesh_tracked(
                    0, Mat4::from_translation(Vec3::Z * z), [255, 255, 255, 120], None,
                );
                list.set_baked_slot(index, z as u32);
            }
            let alpha = list.ordered_draws().unwrap();
            assert!(matches!(alpha.commands()[1], GraphicCommand::SetPipeline(BasicPipelineKind::PbrLitTwoSided)));
            assert!(matches!(alpha.commands()[2], GraphicCommand::SetShadowReceiver(false)));
            assert_eq!(alpha.baked_slot(3), order[0] as u32);
            assert_eq!(alpha.baked_slot(4), order[1] as u32);
            assert!(!alpha.has_transient_overlays());
            Arc::new(SceneFrameOutput::Scene(Arc::new(frame)))
        };
        let (mut device, state) = open_probe(true);
        let mut ui = ui_host();
        let mut compositor = NativeEditorCompositor::empty([9, 9, 10, 255]);
        for order in [[2., 1.], [1., 2.], [1., 2.]] {
            compose(&mut compositor, &mut device, Some(sorted(order)), &mut ui, size);
        }
        let state = state.borrow();
        let [first, moved, idle] = state.draws.as_slice() else { panic!("expected three frames") };
        assert_eq!(first.len(), 4);
        assert_eq!(first[0], moved[0]);
        assert_ne!(first[1], moved[1]);
        assert_eq!(first[2..], moved[2..]);
        assert_eq!(moved, idle);
        assert_eq!(state.uploads, 5);
    }

    #[test]
    fn electronics_board_material_stays_in_the_cad_packet_on_layered_devices() {
        use crate::api_graphic_basic::cad_surface::{build_cad_surface_frame, CadSurfaceOptions};
        use raf_electronics::{pcb::PcbLayout, CadScene};

        let (mut device, _) = open_probe(true);
        let mut ui = ui_host();
        let mut compositor = NativeEditorCompositor::empty([9, 9, 10, 255]);
        let size = [320, 200];
        let canvas = |edge: f32| {
            let mut pcb = PcbLayout::new("PCB");
            pcb.board_outline.points = [(1., 1.), (edge, 1.), (edge, 90.), (1., 90.), (1., 1.)]
                .map(|(x, y)| glam::Vec2::new(x, y)).to_vec();
            let frame = build_cad_surface_frame(
                &CadScene::from_pcb(&pcb), size[0], size[1],
                CadSurfaceOptions { show_grid: false, ..Default::default() },
            );
            Some(Arc::new(SceneFrameOutput::Scene(Arc::new(frame.frame))))
        };
        // Exercise a switch from an existing split overlay and a contour edit
        // with unchanged topology. Both must invalidate the correct packet.
        compose(&mut compositor, &mut device, Some(retained_line_canvas(size, Vec3::X)), &mut ui, size);
        for (edge, rebuilds) in [(150., 1), (180., 1), (180., 0)] {
            let frame = compose(&mut compositor, &mut device, canvas(edge), &mut ui, size);
            assert_eq!(frame.metrics.layer_count, 2);
            assert_eq!(frame.metrics.scene_packet_rebuilds, rebuilds);
        }
    }

    #[test]
    fn overlay_packet_is_retained_until_its_payload_moves() {
        let (mut device, state) = open_probe(true);
        let mut ui = ui_host();
        let mut compositor = NativeEditorCompositor::empty([9, 9, 10, 255]);
        let size = [320, 200];

        let first = compose(
            &mut compositor,
            &mut device,
            Some(retained_line_canvas(size, Vec3::X)),
            &mut ui,
            size,
        );
        assert_eq!(first.metrics.layer_count, 3);
        assert_eq!(first.metrics.scene_packet_rebuilds, 1);
        assert_eq!(first.metrics.ui_packet_rebuilds, 1);
        let uploads = state.borrow().uploads;
        let before = state.borrow().draws.last().unwrap().clone();

        let idle = compose(
            &mut compositor,
            &mut device,
            Some(retained_line_canvas(size, Vec3::X)),
            &mut ui,
            size,
        );
        assert_eq!(idle.metrics.layer_count, 3);
        assert_eq!(idle.metrics.scene_packet_rebuilds, 0);
        assert_eq!(idle.metrics.ui_packet_rebuilds, 0);
        assert_eq!(state.borrow().uploads, uploads);
        assert_eq!(state.borrow().draws.last().unwrap().clone(), before);

        // Moving only the overlay line must not rebuild the world packet.
        let moved = compose(
            &mut compositor,
            &mut device,
            Some(retained_line_canvas(size, Vec3::Y)),
            &mut ui,
            size,
        );
        assert_eq!(moved.metrics.layer_count, 3);
        assert_eq!(moved.metrics.scene_packet_rebuilds, 0);
        assert_eq!(moved.metrics.ui_packet_rebuilds, 0);
    }

    #[test]
    fn ui_revision_keeps_the_scene_packet_and_scene_revision_keeps_the_ui_packet() {
        let (mut device, state) = open_probe(true);
        let mut ui = ui_host();
        let mut compositor = NativeEditorCompositor::empty([9, 9, 10, 255]);
        let size = [320, 200];
        let canvas = retained_canvas(size);

        let first = compose(
            &mut compositor,
            &mut device,
            Some(canvas.clone()),
            &mut ui,
            size,
        );
        assert!(first.metrics.layered);
        assert_eq!(first.metrics.scene_packet_rebuilds, 1);
        assert_eq!(first.metrics.ui_packet_rebuilds, 1);
        assert_eq!(first.metrics.layer_count, 2);
        assert_eq!(first.metrics.command_submits, 1);
        assert_eq!(state.borrow().uploads, 2);
        let draw = state.borrow().draws.last().unwrap().clone();
        assert_eq!(draw.len(), 2);
        let first_scene = draw[0];
        let first_ui = draw[1];
        assert_ne!(first_scene, first_ui);
        let scene_revision = first.metrics.scene_packet_revision;
        let ui_revision = first.metrics.ui_packet_revision;

        let idle = compose(
            &mut compositor,
            &mut device,
            Some(canvas.clone()),
            &mut ui,
            size,
        );
        assert_eq!(idle.metrics.scene_packet_rebuilds, 0);
        assert_eq!(idle.metrics.ui_packet_rebuilds, 0);
        assert_eq!(idle.metrics.scene_packet_revision, scene_revision);
        assert_eq!(idle.metrics.ui_packet_revision, ui_revision);
        assert_eq!(state.borrow().uploads, 2);
        assert_eq!(
            state.borrow().draws.last().unwrap().clone(),
            vec![first_scene, first_ui]
        );

        ui.surface_mut();
        let ui_frame = compose(
            &mut compositor,
            &mut device,
            Some(canvas.clone()),
            &mut ui,
            size,
        );
        assert_eq!(ui_frame.metrics.scene_packet_rebuilds, 0);
        assert_eq!(ui_frame.metrics.ui_packet_rebuilds, 1);
        assert_eq!(ui_frame.metrics.scene_packet_revision, scene_revision);
        assert!(ui_frame.metrics.ui_packet_revision > ui_revision);
        assert_eq!(state.borrow().uploads, 3);
        let draw = state.borrow().draws.last().unwrap().clone();
        assert_eq!(draw[0], first_scene, "the scene packet is not re-uploaded");
        assert_ne!(draw[1], first_ui);
        let second_ui = draw[1];

        let replacement = retained_canvas_with_clear(size, [30, 18, 24, 255]);
        let scene_frame = compose(
            &mut compositor,
            &mut device,
            Some(replacement),
            &mut ui,
            size,
        );
        assert_eq!(scene_frame.metrics.scene_packet_rebuilds, 1);
        assert_eq!(scene_frame.metrics.ui_packet_rebuilds, 0);
        assert!(scene_frame.metrics.scene_packet_revision > scene_revision);
        assert_eq!(
            scene_frame.metrics.ui_packet_revision,
            ui_frame.metrics.ui_packet_revision
        );
        assert_eq!(state.borrow().uploads, 4);
        let draw = state.borrow().draws.last().unwrap().clone();
        assert_ne!(draw[0], first_scene);
        assert_eq!(draw[1], second_ui, "the UI packet is not re-uploaded");
    }

    #[test]
    fn layered_frame_without_a_canvas_draws_only_the_ui_packet() {
        let (mut device, state) = open_probe(true);
        let mut ui = ui_host();
        let mut compositor = NativeEditorCompositor::empty([9, 9, 10, 255]);
        let size = [320, 200];
        let canvas = retained_canvas(size);
        compose(&mut compositor, &mut device, Some(canvas), &mut ui, size);
        let ui_resident = state.borrow().draws.last().unwrap()[1];

        let ui_only = compose(&mut compositor, &mut device, None, &mut ui, size);
        assert_eq!(ui_only.metrics.layer_count, 1);
        assert_eq!(ui_only.metrics.canvas_layers, 0);
        assert_eq!(ui_only.metrics.scene_packet_rebuilds, 0);
        assert_eq!(ui_only.metrics.ui_packet_rebuilds, 0);
        assert_eq!(
            state.borrow().draws.last().unwrap().clone(),
            vec![ui_resident]
        );
        assert_eq!(
            state.borrow().clears.last().copied(),
            Some(linear_rgba([9, 9, 10, 255])),
            "the UI packet owns the editor background when there is no scene"
        );
    }

    #[test]
    fn release_canvas_forces_both_packets_on_a_reopened_device() {
        let (mut device, _) = open_probe(true);
        let mut ui = ui_host();
        let mut compositor = NativeEditorCompositor::empty([9, 9, 10, 255]);
        let size = [320, 200];
        let canvas = retained_canvas(size);
        let first = compose(
            &mut compositor,
            &mut device,
            Some(canvas.clone()),
            &mut ui,
            size,
        );
        assert_eq!(first.metrics.layer_count, 2);

        compositor.release_canvas();
        let (mut reopened, state) = open_probe(true);
        let second = compose(&mut compositor, &mut reopened, Some(canvas), &mut ui, size);
        assert_eq!(second.metrics.scene_packet_rebuilds, 1);
        assert_eq!(second.metrics.ui_packet_rebuilds, 1);
        assert_eq!(second.metrics.layer_count, 2);
        assert_eq!(second.metrics.command_submits, 1);
        assert_eq!(state.borrow().uploads, 2);
    }

    #[test]
    fn devices_without_layers_keep_the_single_packet_path() {
        let (mut device, state) = open_probe(false);
        let mut ui = ui_host();
        let mut compositor = NativeEditorCompositor::empty([9, 9, 10, 255]);
        let size = [320, 200];
        let canvas = retained_canvas(size);
        let first = compose(
            &mut compositor,
            &mut device,
            Some(canvas.clone()),
            &mut ui,
            size,
        );
        assert!(!first.metrics.layered);
        assert_eq!(first.metrics.layer_count, 1);
        assert_eq!(state.borrow().uploads, 1, "one combined packet");
        assert_eq!(state.borrow().draws.last().unwrap().len(), 1);

        ui.surface_mut();
        let second = compose(
            &mut compositor,
            &mut device,
            Some(canvas.clone()),
            &mut ui,
            size,
        );
        assert_eq!(second.metrics.layer_count, 1);
        assert_eq!(
            state.borrow().uploads,
            2,
            "a UI change rebuilds the combined packet"
        );
        assert_eq!(second.metrics.scene_packet_rebuilds, 1);
        assert_eq!(second.metrics.ui_packet_rebuilds, 1);

        let settled = compose(&mut compositor, &mut device, Some(canvas), &mut ui, size);
        assert_eq!(settled.metrics.scene_packet_rebuilds, 0);
        assert_eq!(settled.metrics.ui_packet_rebuilds, 0);
        assert_eq!(
            state.borrow().uploads,
            2,
            "the frame after a UI change must not rebuild again"
        );
    }

    #[test]
    fn single_packet_path_patches_moving_instances_without_reuploading_the_world() {
        let (mut device, state) = open_probe(false);
        let mut ui = ui_host();
        let mut compositor = NativeEditorCompositor::empty([9, 9, 10, 255]);
        let size = [320, 200];

        let first = compose(
            &mut compositor,
            &mut device,
            Some(retained_canvas_with_clear_at(
                size,
                [12, 18, 24, 255],
                Vec3::ZERO,
            )),
            &mut ui,
            size,
        );
        assert_eq!(first.metrics.scene_packet_rebuilds, 1);
        assert_eq!(state.borrow().uploads, 1);

        let moved = compose(
            &mut compositor,
            &mut device,
            Some(retained_canvas_with_clear_at(
                size,
                [12, 18, 24, 255],
                Vec3::X,
            )),
            &mut ui,
            size,
        );
        assert_eq!(
            (
                moved.metrics.scene_packet_rebuilds,
                moved.metrics.ui_packet_rebuilds,
                state.borrow().uploads
            ),
            (0, 0, 1),
            "a moving instance must patch the combined packet, not rebuild it"
        );
    }

    fn shadow_uniforms() -> raf_agb::product::ShadowUniforms {
        raf_agb::product::ShadowUniforms {
            light_view_projection: glam::Mat4::IDENTITY,
            bias: 0.001,
            resolution: 512,
            depth_key: 7,
            distance: 32.0,
            strength: 1.0,
            filter_taps: 1,
            slope_bias_per_texel: 0.0,
        }
    }

    #[test]
    fn unsupported_features_are_cleared_and_reported() {
        let mut uniforms = FrameUniforms::default();
        uniforms.shadows = Some(shadow_uniforms());
        uniforms.scene_filter = true;
        let dropped = drop_unsupported_features(&mut uniforms, false, false, "recorder");
        assert!(dropped.shadows);
        assert!(dropped.scene_filter);
        assert!(uniforms.shadows.is_none());
        assert!(!uniforms.scene_filter);
    }

    #[test]
    fn supported_features_are_retained() {
        let mut uniforms = FrameUniforms::default();
        uniforms.shadows = Some(shadow_uniforms());
        uniforms.scene_filter = true;
        let dropped = drop_unsupported_features(&mut uniforms, true, true, "vulkan");
        assert!(!dropped.shadows);
        assert!(!dropped.scene_filter);
        assert!(uniforms.shadows.is_some());
        assert!(uniforms.scene_filter);
    }
}
