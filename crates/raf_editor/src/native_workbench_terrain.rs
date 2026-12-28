//! Terrain workspace host: overlay projection, thumbnail generation,
//! region/measure picking and sculpt session motion.
//!
//! The scene stays authoritative for the terrain data. This module owns only
//! the editor presentation: the viewport overlay state, the bounded preset
//! thumbnail generation, the terrain-local picks behind region capture and
//! measurement, and the motion sample that opens the shelf.
//!
//! The brush hover is presentation-only: its hit is cached by pointer, camera
//! and terrain revision, and the cursor is presented by an isolated retained
//! layer instead of the structural workbench surface.

use std::cell::{Cell, RefCell};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use super::*;
use crate::panels::terrain_overlay::{
    TerrainMeasureOverlay, TerrainOverlayState, TerrainRegionOverlay,
};
use crate::terrain_workspace::{
    camera_right, cursor_from_hit, presets, project_to_viewport, thumbnail_image_key_with_hash,
    TerrainBrushCursor, TerrainBrushSettings, TerrainMeasurePoint, TerrainPolygonPoint,
    TerrainSaveState, TerrainTool, TERRAIN_CURSOR_INNER_SAMPLES, TERRAIN_CURSOR_OUTER_SAMPLES,
};

/// Largest number of preset thumbnails requested in a single frame.
const TERRAIN_THUMBNAIL_BUDGET_PER_FRAME: usize = 1;

thread_local! {
    /// Last projected brush hover. The editor is single-threaded, so the cache
    /// lives beside the projection without a lock. The key covers the pointer,
    /// the camera and the terrain render revision; an idle repaint reuses the
    /// exact cursor instead of repeating the bounded CPU terrain raycast.
    static TERRAIN_HOVER_CACHE: RefCell<TerrainHoverCache> =
        const { RefCell::new(TerrainHoverCache::new()) };
    /// Bumped whenever the terrain surface changed outside the summary (for
    /// example a sculpt dab) so the next hover sample raycasts again.
    static TERRAIN_HOVER_EPOCH: Cell<u64> = const { Cell::new(0) };
    /// Fingerprint of the last terrain projection published to the panel.
    static TERRAIN_HOVER_VIEW: Cell<u64> = const { Cell::new(0) };
}

/// Resolved brush anchor: a resident terrain hit or an authored base-plane
/// point, plus whether it falls inside an editable region.
#[derive(Debug, Clone, Copy)]
struct TerrainHoverAnchor {
    /// World-space anchor point.
    point: glam::Vec3,
    /// World-space surface normal.
    normal: glam::Vec3,
    /// True when the anchor is inside an editable terrain region.
    editable: bool,
}

#[derive(Debug, Clone, Copy)]
struct TerrainHoverCache {
    /// Identity of the raycast inputs (pointer, camera, terrain revision).
    probe: Option<u64>,
    /// Terrain-world anchor for the cached probe.
    hit: Option<TerrainHoverAnchor>,
    /// Identity of the cursor projection for the cached hit.
    projection: Option<u64>,
    cursor: Option<TerrainBrushCursor>,
}

impl TerrainHoverCache {
    const fn new() -> Self {
        Self {
            probe: None,
            hit: None,
            projection: None,
            cursor: None,
        }
    }
}

/// Records the terrain projection published this frame.
///
/// Panel commands (bake, region edits, undo) mutate pages without going
/// through the viewport brush path, so the hover cache is invalidated when the
/// already computed projection reports a new operation, status or page count.
/// This costs one small hash per sync and no extra terrain read.
pub(crate) fn note_terrain_view(view: &crate::terrain_authoring::TerrainRuntimeView) {
    let mut hasher = DefaultHasher::new();
    view.reference.hash(&mut hasher);
    match view.last_operation.as_ref() {
        Some(operation) => {
            operation.kind.hash(&mut hasher);
            operation.chunks.hash(&mut hasher);
            operation.samples.hash(&mut hasher);
            operation.changed_samples.hash(&mut hasher);
            operation.pages.hash(&mut hasher);
            operation.bytes.hash(&mut hasher);
            operation.min_height_m.map(f32::to_bits).hash(&mut hasher);
            operation.max_height_m.map(f32::to_bits).hash(&mut hasher);
        }
        None => 0u8.hash(&mut hasher),
    }
    view.status.slug().hash(&mut hasher);
    view.pages_done.hash(&mut hasher);
    view.page_count.hash(&mut hasher);
    view.brush_chunks.hash(&mut hasher);
    view.layers.len().hash(&mut hasher);
    view.regions.len().hash(&mut hasher);
    let revision = hasher.finish();
    TERRAIN_HOVER_VIEW.with(|current| {
        if current.get() != revision {
            current.set(revision);
            invalidate_terrain_hover_cache();
        }
    });
}

/// Drops the cached hover so the next sample reconstructs the terrain hit.
pub(crate) fn invalidate_terrain_hover_cache() {
    TERRAIN_HOVER_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.probe = None;
        cache.projection = None;
        cache.cursor = None;
    });
    TERRAIN_HOVER_EPOCH.with(|epoch| epoch.set(epoch.get().wrapping_add(1)));
}

impl NativeGameWorkbench {
    /// Projects the terrain workspace into the viewport overlay state.
    pub(crate) fn terrain_overlay_state(&self, width: f32, height: f32) -> TerrainOverlayState {
        let workspace = &self.terrain_workspace;
        let (can_undo_stroke, can_redo_stroke) = self.terrain_history_state();
        TerrainOverlayState {
            tool: workspace.tool(),
            section: self.terrain_panel.section(),
            brush: workspace.brush().clone(),
            sculpt_active: workspace.sculpt_active(),
            cursor: self.terrain_cursor,
            region: self.terrain_region_overlay([width, height]),
            measure: self.terrain_measure_overlay([width, height]),
            save_state: self.terrain_save_state(),
            can_undo_stroke,
            can_redo_stroke,
            motion: self.terrain_motion.value(),
            reduced_motion: self.agent_settings.prefers_reduced_motion,
            viewport: [width, height],
            language: self.agent_panel.borrow().language,
        }
    }

    fn terrain_region_overlay(&self, viewport: [f32; 2]) -> TerrainRegionOverlay {
        let draft = self.terrain_workspace.region();
        let points = draft
            .points()
            .iter()
            .filter_map(|point| self.terrain_local_to_screen([point.x, point.y, point.z], viewport))
            .collect();
        TerrainRegionOverlay {
            points,
            shape: draft.shape(),
            active: self.terrain_workspace.region_capture_active(),
        }
    }

    fn terrain_measure_overlay(&self, viewport: [f32; 2]) -> TerrainMeasureOverlay {
        let measure = self.terrain_workspace.measure();
        let points = measure
            .points()
            .iter()
            .filter_map(|point| self.terrain_local_to_screen(point.local, viewport))
            .collect();
        TerrainMeasureOverlay {
            points,
            report: measure.report(),
            error: measure.error().map(str::to_string),
            active: self.terrain_workspace.measure_active(),
        }
    }

    fn terrain_local_to_screen(&self, local: [f32; 3], viewport: [f32; 2]) -> Option<[f32; 2]> {
        let view_projection = self.terrain_view_projection?;
        let world = self
            .terrain_local_to_world
            .transform_point3(glam::Vec3::new(local[0], local[1], local[2]));
        project_to_viewport(view_projection, world, viewport)
    }

    /// Samples the camera projection and the terrain placement used by the
    /// region and measure overlays.
    pub(crate) fn sync_terrain_view_geometry(
        &mut self,
        runtime: &crate::native_editor_runtime::NativeEditorRuntime,
        scene: &raf_core::scene::SceneGraph,
    ) {
        let canvas = runtime.layout().canvas;
        let width = canvas.width.max(1.0);
        let height = canvas.height.max(1.0);
        self.terrain_view_projection = Some(
            runtime
                .game_viewport()
                .bridge()
                .view_projection(width, height),
        );
        self.terrain_local_to_world =
            crate::terrain_panel::terrain_matrix_for(scene, self.terrain_panel.reference())
                .unwrap_or(glam::Mat4::IDENTITY);
    }

    /// True when the terrain sculpt session is active.
    pub(crate) fn terrain_sculpt_active(&self) -> bool {
        self.terrain_workspace.sculpt_active()
    }

    /// Active brush configuration of the terrain workspace.
    pub(crate) fn terrain_brush_settings(&self) -> TerrainBrushSettings {
        self.terrain_workspace.brush().clone()
    }

    /// Active terrain tool.
    pub(crate) fn terrain_tool(&self) -> TerrainTool {
        self.terrain_workspace.tool()
    }

    /// Terrain asset currently targeted by the panel.
    pub(crate) fn terrain_asset_reference(&self) -> &str {
        self.terrain_panel.reference()
    }

    /// True while the dedicated terrain brush cursor is drawable.
    pub(crate) fn terrain_cursor_visible(&self) -> bool {
        self.terrain_cursor
            .is_some_and(|cursor| cursor.is_drawable())
            && !self.assets_modal_open()
    }

    pub(crate) fn terrain_brush_hover_position(
        &self,
        layout: EditorFrameLayout,
        input: &raf_core::InputSnapshot,
    ) -> Option<[f32; 2]> {
        if !input.window_focused
            || !self.terrain_sculpt_active()
            || !self.terrain_workspace.tool().uses_brush_cursor()
            || self.interface.workspace.active()
            || self.assets_modal_open()
        {
            return None;
        }
        self.terrain_viewport_pointer(layout, input.pointer_position)
    }

    fn terrain_viewport_pointer(
        &self,
        layout: EditorFrameLayout,
        pointer: Option<[f32; 2]>,
    ) -> Option<[f32; 2]> {
        let canvas = layout.canvas;
        pointer.filter(|point| {
            point[0] >= canvas.x
                && point[1] >= canvas.y
                && point[0] <= canvas.x + canvas.width
                && point[1] <= canvas.y + canvas.height
                && point[1] < layout.bottom_dock.y
                && !crate::panels::terrain_overlay::overlay_ui_contains(
                    self.terrain_panel.section(),
                    self.terrain_workspace.sculpt_active(),
                    self.terrain_workspace.tool(),
                    [canvas.width, canvas.height],
                    [point[0] - canvas.x, point[1] - canvas.y],
                )
        })
    }

    /// Stores the brush cursor projected by the editor runtime.
    ///
    /// The cursor is presented by its own retained layer, so a hover sample is
    /// transient presentation only: it never advances the structural workbench
    /// revision and never resubmits the workbench, scene or overlay packets.
    pub(crate) fn sync_terrain_brush_cursor(&mut self, cursor: Option<TerrainBrushCursor>) {
        self.terrain_cursor = cursor;
    }

    /// Projects the stored cursor into its dedicated retained layer.
    ///
    /// Runs on every sync, before the workbench surface early-out, so hover
    /// stays live while the heavy surface is cached. The host compares its own
    /// key and only rebuilds the tiny cursor document when the projection,
    /// palette or language actually changed.
    pub(crate) fn sync_terrain_cursor_overlay(&mut self, layout: EditorFrameLayout) {
        let enabled = self.project_type == ProjectType::Game
            && !self.interface.workspace.active()
            && self.terrain_workspace.sculpt_active()
            && self.terrain_workspace.tool().uses_brush_cursor();
        self.terrain_cursor_host.sync(
            self.palette,
            layout.canvas,
            self.terrain_cursor
                .filter(|cursor| !cursor.has_surface_footprint()),
            self.agent_panel.borrow().language,
            enabled,
        );
    }

    /// Generates the next pending preset thumbnail through the terrain command
    /// and publishes it in the shared image store.
    ///
    /// The preview command writes a cached PNG per preset and reports the
    /// pixel hash. The editor keys the registered image by that hash, so the
    /// card always shows the real shaded relief produced by the domain.
    pub(crate) fn sync_terrain_thumbnails(&mut self) {
        if self.terrain_panel.section() != crate::terrain_workspace::TerrainPanelSection::Asset {
            return;
        }
        for preset in presets() {
            self.terrain_workspace.thumbnails_mut().request(preset.id);
        }
        for _ in 0..TERRAIN_THUMBNAIL_BUDGET_PER_FRAME {
            let Some(next) = self
                .terrain_workspace
                .thumbnails()
                .next_pending()
                .map(str::to_string)
            else {
                return;
            };
            self.request_terrain_thumbnail(&next);
        }
    }

    /// Runs the terrain preview command for one preset.
    fn request_terrain_thumbnail(&mut self, preset_id: &str) {
        let Some(root) = self.terrain_project_root() else {
            return;
        };
        let size = crate::terrain_workspace::TERRAIN_PRESET_THUMBNAIL_PX;
        let mut args = std::collections::BTreeMap::new();
        args.insert("preset".to_string(), preset_id.to_string());
        args.insert("size".to_string(), size.to_string());
        let command = crate::commands::ParsedCommand {
            raw: "/terrain.brush_preview".to_string(),
            name: "terrain.brush_preview".to_string(),
            args,
            positional: Vec::new(),
            structured_args: Some(serde_json::json!({ "preset": preset_id, "size": size })),
        };
        let output = crate::commands::terrain::execute(&command, Some(root.as_path()));
        if output.level == crate::commands::CommandLevel::Error {
            self.terrain_workspace
                .thumbnails_mut()
                .insert_failed(preset_id);
            return;
        }
        let Some(preview) = output
            .json
            .get("previews")
            .and_then(|value| value.as_array())
            .and_then(|rows| rows.first())
        else {
            self.terrain_workspace
                .thumbnails_mut()
                .insert_failed(preset_id);
            return;
        };
        let Some(relative) = preview.get("png_path").and_then(|value| value.as_str()) else {
            self.terrain_workspace
                .thumbnails_mut()
                .insert_failed(preset_id);
            return;
        };
        let hash = preview
            .get("hash")
            .and_then(|value| {
                value
                    .as_u64()
                    .or_else(|| u64::from_str_radix(value.as_str()?.trim(), 16).ok())
            })
            .unwrap_or(0);
        if self.terrain_workspace.thumbnails().ready_hash(preset_id) == Some(hash) {
            return;
        }
        let path = root.join(relative);
        let Ok(bytes) = std::fs::read(&path) else {
            self.terrain_workspace
                .thumbnails_mut()
                .insert_failed(preset_id);
            return;
        };
        let Ok(decoded) = image::load_from_memory(&bytes) else {
            self.terrain_workspace
                .thumbnails_mut()
                .insert_failed(preset_id);
            return;
        };
        let decoded = decoded.to_rgba8();
        let key = thumbnail_image_key_with_hash(preset_id, hash);
        let _ = self.host.images_mut().insert_rgba(
            key.clone(),
            [decoded.width(), decoded.height()],
            decoded.into_raw(),
        );
        self.terrain_workspace
            .thumbnails_mut()
            .insert_ready(preset_id, key, hash);
    }

    /// Project root of the open project, when there is one.
    fn terrain_project_root(&self) -> Option<std::path::PathBuf> {
        self.terrain_project_root.clone()
    }

    /// Advances the terrain overlay entrance sample.
    ///
    /// The tween only feeds the overlay opacity sample; opacity is per
    /// primitive in RafUI, so advancing it must not invalidate the structural
    /// workbench revision. The brush cursor no longer depends on it at all.
    pub(crate) fn tick_terrain_motion(&mut self, delta_seconds: f32) {
        let target = if self.terrain_workspace.sculpt_active() {
            1.0
        } else {
            0.0
        };
        self.terrain_motion.set_target(target);
        let reduced = self.agent_settings.prefers_reduced_motion;
        self.terrain_motion.advance(delta_seconds, reduced);
    }

    /// Handles the terrain-owned viewport interaction: region point capture
    /// and measurement.
    ///
    /// Returns true when the primary press was consumed by the terrain tool so
    /// the generic viewport selection never runs on the same click.
    pub(crate) fn process_terrain_viewport_input(
        &mut self,
        runtime: &mut crate::native_editor_runtime::NativeEditorRuntime,
        scene: &raf_core::scene::SceneGraph,
        input: &raf_core::InputSnapshot,
        intents: &mut Vec<NativeWorkbenchIntent>,
    ) -> bool {
        let ended_stroke = self.terrain_stroke_active
            && (!input.window_focused || !input.button_down(raf_core::PointerButton::Primary));
        if ended_stroke {
            self.terrain_stroke_active = false;
            self.terrain_stroke_last = None;
        }
        if !self.terrain_workspace.sculpt_active() {
            return false;
        }
        let tool = self.terrain_workspace.tool();
        let capturing =
            tool == TerrainTool::Region && self.terrain_workspace.region_capture_active();
        let measuring = tool == TerrainTool::Measure;
        let brush_tool = tool.uses_brush_cursor() && !capturing && !measuring;
        if !capturing && !measuring && !brush_tool {
            return false;
        }
        let mut consumed = ended_stroke;
        let keyboard_free = !self.captures_keyboard_input();
        if keyboard_free {
            if input.key_pressed(raf_core::InputKey::Escape) {
                let cleared_region = self.terrain_workspace.region_mut().clear_points();
                let cleared_measure = self.terrain_workspace.measure_mut().clear();
                if cleared_region || cleared_measure {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                    runtime.request_ui_frame();
                }
                consumed = true;
            } else if capturing && input.key_pressed(raf_core::InputKey::Enter) {
                let action =
                    self.region_action(crate::terrain_region::TerrainRegionOperation::Split);
                intents.push(NativeWorkbenchIntent::Terrain(action));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                consumed = true;
            } else if capturing && input.key_pressed(raf_core::InputKey::Backspace) {
                if self.terrain_workspace.region_mut().pop_point().is_some() {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                    runtime.request_ui_frame();
                }
                consumed = true;
            }
        }
        let pointer = self.terrain_viewport_pointer(runtime.layout(), input.pointer_position);
        if (capturing || measuring)
            && !self.has_interactive_hover()
            && input.button_pressed(raf_core::PointerButton::Primary)
            && pointer.is_some()
        {
            consumed = true;
            let point = pointer.expect("checked pointer");
            match self.pick_terrain_point(runtime, scene, point, 0.0) {
                Ok(hit) => {
                    runtime.terrain_mut().clear_error();
                    if capturing {
                        if self
                            .terrain_workspace
                            .region_mut()
                            .push_point(TerrainPolygonPoint::new(hit[0], hit[1], hit[2]))
                        {
                            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                        }
                    } else {
                        self.terrain_workspace
                            .measure_mut()
                            .push_point(TerrainMeasurePoint::new(hit));
                        self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                    }
                    runtime.request_ui_frame();
                }
                Err(error) => {
                    runtime.terrain_mut().set_error(error.clone());
                    if measuring {
                        self.terrain_workspace.measure_mut().set_error(error);
                    }
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                    runtime.request_ui_frame();
                }
            }
        }
        if brush_tool {
            if let Some(point) = pointer {
                if !self.has_interactive_hover()
                    && input.button_pressed(raf_core::PointerButton::Primary)
                {
                    consumed = true;
                    // A relief stamp is one click, not the start of a stroke:
                    // the synchronous command writes the pages and records one
                    // undo entry for the whole stamp.
                    let stamp = self.terrain_workspace.stamp_armed()
                        && self.terrain_workspace.tool().is_sculpting_tool();
                    self.terrain_stroke_last = None;
                    let brush_radius_m = self.terrain_workspace.brush().radius_m();
                    match self.pick_terrain_point(runtime, scene, point, brush_radius_m) {
                        Ok(hit) => {
                            self.terrain_stroke_active = !stamp;
                            runtime.terrain_mut().clear_error();
                            self.apply_terrain_brush_hit(runtime, hit, intents);
                            self.terrain_stroke_last = (!stamp).then_some([hit[0], hit[2]]);
                            runtime.request_ui_frame();
                        }
                        Err(error) => {
                            runtime.terrain_mut().set_error(error);
                            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                            runtime.request_ui_frame();
                        }
                    }
                } else if self.terrain_stroke_active
                    && input.button_down(raf_core::PointerButton::Primary)
                {
                    if let Ok(hit) = self.pick_terrain_point(
                        runtime,
                        scene,
                        point,
                        self.terrain_workspace.brush().radius_m(),
                    ) {
                        let last = self.terrain_stroke_last.unwrap_or([hit[0], hit[2]]);
                        let samples = crate::terrain_workspace::sample_stroke_path(
                            &[(last[0], last[1]), (hit[0], hit[2])],
                            self.terrain_workspace.brush().spacing_m(),
                        );
                        for (x, z) in samples {
                            self.apply_terrain_brush_hit(runtime, [x, hit[1], z], intents);
                        }
                        self.terrain_stroke_last = Some([hit[0], hit[2]]);
                        consumed = true;
                        runtime.request_ui_frame();
                    }
                }
            }
        }
        consumed
    }

    /// Emits one brush dab for the active terrain tool at a local hit point.
    fn apply_terrain_brush_hit(
        &mut self,
        runtime: &mut crate::native_editor_runtime::NativeEditorRuntime,
        hit: [f32; 3],
        intents: &mut Vec<NativeWorkbenchIntent>,
    ) {
        let reference = self.terrain_panel.reference().trim().to_string();
        if reference.is_empty() {
            return;
        }
        let tool = self.terrain_workspace.tool();
        let action = if tool == TerrainTool::PaintLayer {
            Some(crate::terrain_panel::TerrainPanelAction::Paint {
                reference,
                x: Some(hit[0]),
                z: Some(hit[2]),
                radius: self.terrain_workspace.brush().radius_m(),
                strength: self.terrain_workspace.brush().strength().clamp(0.0, 1.0),
                layer: self.terrain_panel.layer(),
                lod: self.terrain_panel.lod(),
                dry_run: self.terrain_panel.dry_run(),
                fill: false,
                region: self.terrain_panel.region_selection().map(str::to_string),
            })
        } else if tool.is_sculpting_tool() {
            let mut request = self.sculpt_request();
            request.x = Some(hit[0]);
            request.z = Some(hit[2]);
            request.dry_run = false;
            Some(crate::terrain_panel::TerrainPanelAction::Sculpt { reference, request })
        } else {
            None
        };
        if let Some(action) = action {
            intents.push(NativeWorkbenchIntent::Terrain(action));
            // The dab changes the terrain surface under the pointer, so the
            // cached hover must be reconstructed on the next sample instead of
            // reusing the pre-stroke hit.
            invalidate_terrain_hover_cache();
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            runtime.request_ui_frame();
        }
    }

    /// Casts the camera ray under the pointer through `terrain.raycast` and
    /// returns the authoritative terrain-local hit.
    fn pick_terrain_point(
        &self,
        runtime: &mut crate::native_editor_runtime::NativeEditorRuntime,
        scene: &raf_core::scene::SceneGraph,
        pointer: [f32; 2],
        clamp_radius_m: f32,
    ) -> Result<[f32; 3], String> {
        let reference = self.terrain_panel.reference().trim().to_string();
        if reference.is_empty() {
            return Err("Choose a .rterrain asset first.".to_string());
        }
        let canvas = runtime.layout().canvas;
        let width = canvas.width.max(1.0);
        let height = canvas.height.max(1.0);
        let local_pointer = [pointer[0] - canvas.x, pointer[1] - canvas.y];
        let bridge = runtime.game_viewport().bridge();
        let view_projection = bridge.view_projection(width, height);
        let camera = bridge.camera();
        let Some(ray) = pointer_ray(view_projection, camera, local_pointer, [width, height]) else {
            return Err("The camera ray under the pointer is not finite.".to_string());
        };
        let matrix = crate::terrain_panel::terrain_matrix_for(scene, &reference)
            .unwrap_or(glam::Mat4::IDENTITY);
        let Some((origin, direction)) =
            crate::terrain_panel::world_ray_to_terrain_local(matrix, ray.origin, ray.direction)
        else {
            return Err("The pointer ray cannot be transformed into terrain space.".to_string());
        };
        let output = crate::terrain_panel::raycast_terrain(
            runtime,
            &reference,
            0,
            origin.to_array(),
            direction.to_array(),
        );
        if output.level == crate::commands::CommandLevel::Error {
            return Err(output
                .json
                .get("error")
                .and_then(|error| error.get("message"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
                .or_else(|| output.lines.first().cloned())
                .unwrap_or_else(|| "terrain.raycast failed.".to_string()));
        }
        if output.json.get("hit").and_then(serde_json::Value::as_bool) != Some(true) {
            if let Some(anchor) =
                terrain_base_plane_anchor(runtime, scene, &reference, pointer, clamp_radius_m)
            {
                // The brush accepts the whole terrain asset (an anchor inside
                // the world but outside every region reports the command
                // error); point tools keep the previous region-only contract.
                if anchor.editable || clamp_radius_m > 0.0 {
                    return Ok(anchor.local);
                }
            }
            return Err(output
                .lines
                .first()
                .cloned()
                .unwrap_or_else(|| "terrain.raycast found no terrain hit.".to_string()));
        }
        let point = output
            .json
            .get("point")
            .and_then(serde_json::Value::as_array)
            .filter(|point| point.len() == 3)
            .ok_or_else(|| "terrain.raycast returned no point.".to_string())?;
        let point: Vec<f32> = point
            .iter()
            .filter_map(serde_json::Value::as_f64)
            .map(|value| value as f32)
            .collect();
        if point.len() != 3 || !point.iter().all(|value| value.is_finite()) {
            return Err("terrain.raycast returned a non-finite point.".to_string());
        }
        Ok([point[0], point[1], point[2]])
    }

    /// Undo/redo availability from the committed terrain history.
    ///
    /// The history is the same journal the Console and attached CLI use, so
    /// the brush-bar buttons reflect real records instead of a parallel UI
    /// flag.
    fn terrain_history_state(&self) -> (bool, bool) {
        let Some(root) = self.terrain_project_root.as_deref() else {
            return (false, false);
        };
        let reference = self.terrain_panel.reference().trim();
        if reference.is_empty() {
            return (false, false);
        }
        let Ok(path) = crate::terrain_authoring::manifest_path_for(root, reference) else {
            return (false, false);
        };
        (
            crate::commands::terrain::history_can_undo(Some(path.as_path())),
            crate::commands::terrain::history_can_redo(Some(path.as_path())),
        )
    }

    /// Mirrors committed terrain history into the workspace so the brush bar
    /// can rebuild when undo/redo availability changes after an async stroke
    /// commit.
    pub(crate) fn sync_terrain_history(&mut self) {
        if !self.terrain_workspace.sculpt_active() {
            return;
        }
        let (can_undo, can_redo) = self.terrain_history_state();
        if self
            .terrain_workspace
            .set_stroke_history(can_undo, can_redo)
        {
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
        }
    }

    /// Terrain save status shown by the brush bar.
    ///
    /// The status is derived from the real terrain runtime: a running job is
    /// saving pages, a failed job failed, and a finished write reports the
    /// saved pages.
    pub(crate) fn terrain_save_state(&self) -> TerrainSaveState {
        let runtime = self.terrain_panel.runtime();
        match runtime.status {
            crate::terrain_job::TerrainJobStatus::Running => TerrainSaveState::Saving,
            crate::terrain_job::TerrainJobStatus::Error => TerrainSaveState::Failed,
            _ => {
                if runtime
                    .last_operation
                    .as_ref()
                    .is_some_and(|operation| operation.pages > 0)
                {
                    TerrainSaveState::Saved
                } else {
                    TerrainSaveState::Idle
                }
            }
        }
    }
}

/// Terrain-local anchor resolved on the authored base plane.
#[derive(Debug, Clone, Copy)]
struct TerrainBasePlaneAnchor {
    local: [f32; 3],
    editable: bool,
}

fn point_in_bounds([min_x, min_z, max_x, max_z]: [f32; 4], x: f32, z: f32) -> bool {
    x >= min_x && x <= max_x && z >= min_z && z <= max_z
}

/// Distance from (x, z) to the nearest point inside bounds, plus that point.
fn closest_point_in_bounds(
    [min_x, min_z, max_x, max_z]: [f32; 4],
    x: f32,
    z: f32,
) -> (f32, f32, f32) {
    let cx = x.clamp(min_x, max_x);
    let cz = z.clamp(min_z, max_z);
    let dx = x - cx;
    let dz = z - cz;
    ((dx * dx + dz * dz).sqrt(), cx, cz)
}

/// Intersects a pointer ray with the terrain base plane and keeps the brush
/// anchored to the editable canvas.
///
/// Empty regions intentionally own no pages, so the live preview cannot return
/// a surface hit yet; the base plane is the same plane the first sculpt page is
/// created from. Inside an editable region it is the exact anchor. Within the
/// brush radius of an editable edge the anchor clamps to that edge, so strokes
/// keep working right up to the border instead of cutting out when the pointer
/// crosses it. Elsewhere inside the terrain asset the plane is still reported
/// as non-editable so the cursor can warn instead of hiding.
fn terrain_base_plane_anchor(
    runtime: &crate::native_editor_runtime::NativeEditorRuntime,
    scene: &raf_core::scene::SceneGraph,
    reference: &str,
    pointer: [f32; 2],
    brush_radius_m: f32,
) -> Option<TerrainBasePlaneAnchor> {
    let canvas = runtime.layout().canvas;
    let width = canvas.width.max(1.0);
    let height = canvas.height.max(1.0);
    let local = [pointer[0] - canvas.x, pointer[1] - canvas.y];
    if local[0] < 0.0 || local[1] < 0.0 || local[0] > width || local[1] > height {
        return None;
    }
    let bridge = runtime.game_viewport().bridge();
    let camera = bridge.camera();
    let view_projection = bridge.view_projection(width, height);
    let ray = pointer_ray(view_projection, camera, local, [width, height])?;
    let matrix = crate::terrain_panel::terrain_matrix_for(scene, reference)?;
    let (origin, direction) =
        crate::terrain_panel::world_ray_to_terrain_local(matrix, ray.origin, ray.direction)?;
    let summary = runtime.terrain().summary();
    let base_height = summary.map_or(0.0, |summary| summary.base_height_m);
    if direction.y.abs() <= 1.0e-6 {
        return None;
    }
    let distance = (base_height - origin.y) / direction.y;
    if !distance.is_finite() || distance < 0.0 {
        return None;
    }
    let point = origin + direction * distance;
    if !point.is_finite() {
        return None;
    }
    let world_bounds = match summary {
        Some(summary) => [0.0, 0.0, summary.size_m, summary.size_m],
        // Use the template bounds while the worker loads the first summary.
        None => [0.0, 0.0, 512.0, 512.0],
    };
    let region_bounds: Vec<[f32; 4]> = match summary {
        Some(summary) if summary.region_model => summary
            .regions
            .iter()
            .filter(|region| region.visible && !region.locked)
            .map(|region| region.bounds)
            .collect(),
        _ => vec![world_bounds],
    };
    if region_bounds
        .iter()
        .any(|bounds| point_in_bounds(*bounds, point.x, point.z))
    {
        return Some(TerrainBasePlaneAnchor {
            local: [point.x, base_height, point.z],
            editable: true,
        });
    }
    let mut nearest: Option<(f32, f32, f32)> = None;
    for bounds in &region_bounds {
        let candidate = closest_point_in_bounds(*bounds, point.x, point.z);
        if nearest.map_or(true, |(best, _, _)| candidate.0 < best) {
            nearest = Some(candidate);
        }
    }
    let radius = if brush_radius_m.is_finite() {
        brush_radius_m.max(0.0)
    } else {
        0.0
    };
    if let Some((edge_distance, x, z)) = nearest {
        if edge_distance <= radius {
            return Some(TerrainBasePlaneAnchor {
                local: [x, base_height, z],
                editable: true,
            });
        }
    }
    if point_in_bounds(world_bounds, point.x, point.z) {
        return Some(TerrainBasePlaneAnchor {
            local: [point.x, base_height, point.z],
            editable: false,
        });
    }
    None
}

/// Projects the brush cursor from a real terrain hit, with a base-plane
/// fallback for empty regions so the first stroke can create the first page.
pub(crate) fn project_brush_cursor(
    runtime: &crate::native_editor_runtime::NativeEditorRuntime,
    scene: &raf_core::scene::SceneGraph,
    reference: &str,
    pointer: Option<[f32; 2]>,
    brush: &TerrainBrushSettings,
    tool: TerrainTool,
    stamp_preset: Option<&str>,
) -> Option<TerrainBrushCursor> {
    let pointer = pointer?;
    let canvas = runtime.layout().canvas;
    let width = canvas.width.max(1.0);
    let height = canvas.height.max(1.0);
    let local = [pointer[0] - canvas.x, pointer[1] - canvas.y];
    if local[0] < 0.0 || local[1] < 0.0 || local[0] > width || local[1] > height {
        return None;
    }
    let bridge = runtime.game_viewport().bridge();
    let camera = bridge.camera();
    let view_projection = bridge.view_projection(width, height);
    let matrix =
        crate::terrain_panel::terrain_matrix_for(scene, reference).unwrap_or(glam::Mat4::IDENTITY);
    let fallback = || {
        let mut cursor = TerrainBrushCursor::new(local, tool);
        cursor.outer_radius_px = 12.0;
        cursor.inner_radius_px = 5.0;
        cursor.radius_m = brush.radius_m();
        cursor.off_region = true;
        cursor
    };
    let Some(ray) = pointer_ray(view_projection, camera, local, [width, height]) else {
        return Some(fallback());
    };
    // The terrain raycast is a bounded CPU DDA that must run once per hover
    // sample, never once per repaint. The probe key covers the pointer, the
    // camera, the terrain placement and the terrain render revision.
    let probe = hover_probe_key(
        runtime,
        reference,
        local,
        [width, height],
        view_projection,
        matrix,
        brush.radius_m(),
    );
    let hit = TERRAIN_HOVER_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.probe == Some(probe) {
            return cache.hit;
        }
        let hit = hover_anchor(
            runtime,
            scene,
            reference,
            matrix,
            pointer,
            &ray,
            brush.radius_m(),
        );
        cache.probe = Some(probe);
        cache.hit = hit;
        hit
    });
    let Some(anchor) = hit else {
        return Some(fallback());
    };
    let (point, normal) = (anchor.point, anchor.normal);
    let right = camera_right(camera.position, camera.target, camera.up);
    let preset_id = stamp_preset
        .and_then(crate::terrain_workspace::preset_by_id)
        .map(|preset| preset.id);
    let projection = hover_projection_key(
        point,
        normal,
        view_projection,
        [width, height],
        right,
        brush.radius_m(),
        tool,
        brush.grid_snap(),
        preset_id,
    );
    TERRAIN_HOVER_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.projection == Some(projection) {
            return cache.cursor;
        }
        let Some(mut cursor) = cursor_from_hit(
            view_projection,
            [width, height],
            right,
            point,
            normal,
            brush.radius_m(),
            tool,
            brush.grid_snap(),
        ) else {
            cache.projection = Some(projection);
            cache.cursor = Some(fallback());
            return cache.cursor;
        };
        cursor.stamp_preset = preset_id;
        cursor.off_region = !anchor.editable;
        sample_surface_footprint(
            runtime,
            view_projection,
            [width, height],
            reference,
            matrix,
            point,
            &mut cursor,
        );
        cache.projection = Some(projection);
        cache.cursor = Some(cursor);
        Some(cursor)
    })
}

/// True while `world` falls inside an editable terrain region.
///
/// Legacy manifests without region records stay editable because their whole
/// world is authored by the procedural surface.
fn terrain_point_editable(
    runtime: &crate::native_editor_runtime::NativeEditorRuntime,
    local_to_world: glam::Mat4,
    world: glam::Vec3,
) -> bool {
    let Some(summary) = runtime.terrain().summary() else {
        return true;
    };
    if !summary.region_model {
        return true;
    }
    let inverse = local_to_world.inverse();
    if !inverse.is_finite() {
        return true;
    }
    let local = inverse.transform_point3(world);
    summary.regions.iter().any(|region| {
        region.visible
            && !region.locked
            && local.x >= region.bounds[0]
            && local.x <= region.bounds[2]
            && local.z >= region.bounds[1]
            && local.z <= region.bounds[3]
    })
}

/// Samples the same terrain-local XZ disk used by sculpt and paint.
/// Each ring vertex sits on a resident height sample, or the base plane of
/// an empty region so the first stroke still has a target.
fn sample_surface_footprint(
    runtime: &crate::native_editor_runtime::NativeEditorRuntime,
    view_projection: glam::Mat4,
    viewport: [f32; 2],
    reference: &str,
    matrix: glam::Mat4,
    world_center: glam::Vec3,
    cursor: &mut TerrainBrushCursor,
) {
    let inverse = matrix.inverse();
    if !inverse.is_finite() {
        return;
    }
    let center = inverse.transform_point3(world_center);
    let sample = |angle: f32, radius: f32| {
        let (sine, cosine) = angle.sin_cos();
        let local = center + glam::Vec3::new(cosine * radius, 0.0, sine * radius);
        let height_range = (cursor.radius_m * 2.0 + 32.0).clamp(32.0, 1024.0);
        let hit = runtime.game_viewport().terrain_raycast_asset(
            reference,
            local + glam::Vec3::Y * height_range,
            glam::Vec3::NEG_Y,
            crate::terrain_panel::TERRAIN_INTERACTIVE_RAYCAST_METERS,
        );
        let local = hit.hit.map_or(local, |surface| surface.point);
        project_to_viewport(view_projection, matrix.transform_point3(local), viewport)
    };
    let (outer, outer_len) = project_ring::<TERRAIN_CURSOR_OUTER_SAMPLES>(cursor.radius_m, &sample);
    let (inner, inner_len) =
        project_ring::<TERRAIN_CURSOR_INNER_SAMPLES>(cursor.radius_m * 0.55, &sample);
    cursor.outer_footprint = outer;
    cursor.outer_footprint_len = outer_len;
    cursor.inner_footprint = inner;
    cursor.inner_footprint_len = inner_len;
}

fn project_ring<const N: usize>(
    radius: f32,
    project: impl Fn(f32, f32) -> Option<[f32; 2]>,
) -> ([[f32; 2]; N], u8) {
    let mut points = [[0.0; 2]; N];
    for (index, output) in points.iter_mut().enumerate() {
        let angle = index as f32 / N as f32 * std::f32::consts::TAU;
        let Some(point) = project(angle, radius) else {
            // A ring clipped by the camera near plane uses the on-screen
            // reticle. Connecting across the missing arc would paint a wedge.
            return (points, 0);
        };
        *output = point;
    }
    (points, N as u8)
}

/// Resolves the brush anchor under the cursor ray.
///
/// A resident terrain page hit is used first. When the preview cannot answer
/// (cold streaming or a missing authored page), the authored base plane gives
/// the anchor, clamping to the nearest editable region edge while the brush
/// footprint still overlaps it.
fn hover_anchor(
    runtime: &crate::native_editor_runtime::NativeEditorRuntime,
    scene: &raf_core::scene::SceneGraph,
    reference: &str,
    matrix: glam::Mat4,
    pointer: [f32; 2],
    ray: &PointerRay,
    brush_radius_m: f32,
) -> Option<TerrainHoverAnchor> {
    let (origin, direction) =
        crate::terrain_panel::world_ray_to_terrain_local(matrix, ray.origin, ray.direction)?;
    let preview = runtime.game_viewport().terrain_raycast_asset(
        reference,
        origin,
        direction,
        crate::terrain_panel::TERRAIN_INTERACTIVE_RAYCAST_METERS,
    );
    if let Some(hit) = preview.hit {
        let point = matrix.transform_point3(hit.point);
        let normal = matrix
            .inverse()
            .transpose()
            .transform_vector3(hit.normal)
            .normalize_or_zero();
        let editable = terrain_point_editable(runtime, matrix, point);
        return Some(TerrainHoverAnchor {
            point,
            normal,
            editable,
        });
    }
    let anchor = terrain_base_plane_anchor(runtime, scene, reference, pointer, brush_radius_m)?;
    let matrix = crate::terrain_panel::terrain_matrix_for(scene, reference)?;
    let point = crate::terrain_panel::terrain_local_to_world(matrix, anchor.local);
    let normal = matrix.transform_vector3(glam::Vec3::Y).normalize_or_zero();
    Some(TerrainHoverAnchor {
        point,
        normal,
        editable: anchor.editable,
    })
}

/// Identity of the raycast inputs for the hover cache.
fn hover_probe_key(
    runtime: &crate::native_editor_runtime::NativeEditorRuntime,
    reference: &str,
    local_pointer: [f32; 2],
    viewport: [f32; 2],
    view_projection: glam::Mat4,
    local_to_world: glam::Mat4,
    brush_radius_m: f32,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    for value in local_pointer {
        value.to_bits().hash(&mut hasher);
    }
    brush_radius_m.to_bits().hash(&mut hasher);
    for value in viewport {
        value.to_bits().hash(&mut hasher);
    }
    for value in view_projection.to_cols_array() {
        value.to_bits().hash(&mut hasher);
    }
    for value in local_to_world.to_cols_array() {
        value.to_bits().hash(&mut hasher);
    }
    reference.hash(&mut hasher);
    match runtime.terrain().project_root() {
        Some(root) => root.hash(&mut hasher),
        None => 0u8.hash(&mut hasher),
    }
    terrain_render_revision(runtime).hash(&mut hasher);
    hasher.finish()
}

/// Identity of the cursor projection for an already resolved hit.
#[allow(clippy::too_many_arguments)]
fn hover_projection_key(
    point: glam::Vec3,
    normal: glam::Vec3,
    view_projection: glam::Mat4,
    viewport: [f32; 2],
    right: glam::Vec3,
    radius_m: f32,
    tool: TerrainTool,
    snapped: bool,
    stamp_preset: Option<&str>,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    for value in point.to_array() {
        value.to_bits().hash(&mut hasher);
    }
    for value in normal.to_array() {
        value.to_bits().hash(&mut hasher);
    }
    for value in right.to_array() {
        value.to_bits().hash(&mut hasher);
    }
    for value in view_projection.to_cols_array() {
        value.to_bits().hash(&mut hasher);
    }
    for value in viewport {
        value.to_bits().hash(&mut hasher);
    }
    radius_m.to_bits().hash(&mut hasher);
    tool.slug().hash(&mut hasher);
    snapped.hash(&mut hasher);
    stamp_preset.hash(&mut hasher);
    hasher.finish()
}

/// Coarse render revision of the terrain authoring surface.
///
/// The manifest summary and the bounded bake job are the editor-visible
/// signals that terrain pages changed. Sculpt and paint strokes bump the
/// explicit hover epoch because they write pages without refreshing the
/// cached summary in the same frame.
fn terrain_render_revision(runtime: &crate::native_editor_runtime::NativeEditorRuntime) -> u64 {
    let terrain = runtime.terrain();
    let mut hasher = DefaultHasher::new();
    TERRAIN_HOVER_EPOCH.with(|epoch| epoch.get().hash(&mut hasher));
    match terrain.summary() {
        Some(summary) => {
            summary.reference.hash(&mut hasher);
            summary.seed.hash(&mut hasher);
            summary.size_m.to_bits().hash(&mut hasher);
            summary.base_height_m.to_bits().hash(&mut hasher);
            summary.chunk_size_m.to_bits().hash(&mut hasher);
            summary.height_pages.hash(&mut hasher);
            summary.layer_pages.hash(&mut hasher);
            summary.page_bytes.hash(&mut hasher);
            summary.missing_height_pages.hash(&mut hasher);
            summary.missing_layer_pages.hash(&mut hasher);
            summary.region_count.hash(&mut hasher);
            summary.page_records.hash(&mut hasher);
            // Region bounds and flags decide editability and the brush edge
            // anchor, so an edit that changes them refreshes the cached hover.
            for region in &summary.regions {
                region.visible.hash(&mut hasher);
                region.locked.hash(&mut hasher);
                for value in region.bounds {
                    value.to_bits().hash(&mut hasher);
                }
            }
        }
        None => 0u8.hash(&mut hasher),
    }
    let job = terrain.job_snapshot();
    job.status.slug().hash(&mut hasher);
    job.pages_done.hash(&mut hasher);
    job.page_count.hash(&mut hasher);
    job.height_pages.hash(&mut hasher);
    job.layer_pages.hash(&mut hasher);
    job.bytes.hash(&mut hasher);
    hasher.finish()
}

/// A camera ray built from a viewport-local pointer position.
struct PointerRay {
    origin: glam::Vec3,
    direction: glam::Vec3,
}

/// Builds the camera ray under a viewport-local pointer position.
fn pointer_ray(
    view_projection: glam::Mat4,
    camera: &raf_render::camera::Camera,
    local: [f32; 2],
    viewport: [f32; 2],
) -> Option<PointerRay> {
    let inverse = view_projection.inverse();
    if !inverse.is_finite() {
        return None;
    }
    let ndc_x = (local[0] / viewport[0].max(1.0)) * 2.0 - 1.0;
    let ndc_y = 1.0 - (local[1] / viewport[1].max(1.0)) * 2.0;
    let near = inverse * glam::Vec4::new(ndc_x, ndc_y, 0.0, 1.0);
    let far = inverse * glam::Vec4::new(ndc_x, ndc_y, 1.0, 1.0);
    if near.w.abs() <= f32::EPSILON || far.w.abs() <= f32::EPSILON {
        return None;
    }
    let near_point = near.truncate() / near.w;
    let far_point = far.truncate() / far.w;
    let direction = (far_point - near_point).normalize_or_zero();
    if direction == glam::Vec3::ZERO {
        return None;
    }
    Some(PointerRay {
        origin: camera.position,
        direction,
    })
}

#[cfg(test)]
mod hover_cache_tests {
    use super::*;

    #[test]
    fn invalidating_the_hover_cache_forces_the_next_probe() {
        TERRAIN_HOVER_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            cache.probe = Some(7);
            cache.projection = Some(11);
            cache.cursor = None;
        });
        invalidate_terrain_hover_cache();
        TERRAIN_HOVER_CACHE.with(|cache| {
            let cache = cache.borrow();
            assert!(cache.probe.is_none());
            assert!(cache.projection.is_none());
        });
    }

    #[test]
    fn the_projection_key_tracks_the_brush_and_the_tool() {
        let view_projection = glam::Mat4::IDENTITY;
        let point = glam::Vec3::ZERO;
        let normal = glam::Vec3::Y;
        let right = glam::Vec3::X;
        let base = hover_projection_key(
            point,
            normal,
            view_projection,
            [800.0, 600.0],
            right,
            2.0,
            TerrainTool::Raise,
            false,
            None,
        );
        let radius = hover_projection_key(
            point,
            normal,
            view_projection,
            [800.0, 600.0],
            right,
            3.0,
            TerrainTool::Raise,
            false,
            None,
        );
        let tool = hover_projection_key(
            point,
            normal,
            view_projection,
            [800.0, 600.0],
            right,
            2.0,
            TerrainTool::Lower,
            false,
            None,
        );
        assert_ne!(base, radius);
        assert_ne!(base, tool);
    }

    #[test]
    fn base_plane_anchor_clamps_to_the_nearest_editable_edge() {
        let bounds = [0.0, 0.0, 512.0, 512.0];
        assert!(point_in_bounds(bounds, 10.0, 10.0));
        assert!(!point_in_bounds(bounds, -0.5, 10.0));
        let (distance, x, z) = closest_point_in_bounds(bounds, -2.0, 300.0);
        assert!((distance - 2.0).abs() < 1.0e-6);
        assert_eq!((x, z), (0.0, 300.0));
        let (distance, x, z) = closest_point_in_bounds(bounds, 520.0, 530.0);
        let expected = (8.0f32 * 8.0 + 18.0 * 18.0).sqrt();
        assert!((distance - expected).abs() < 1.0e-4);
        assert_eq!((x, z), (512.0, 512.0));
    }
}
