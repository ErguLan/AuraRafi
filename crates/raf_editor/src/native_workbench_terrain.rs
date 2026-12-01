//! Terrain workspace host: overlay projection, thumbnail generation,
//! region/measure picking and sculpt session motion.
//!
//! The scene stays authoritative for the terrain data. This module owns only
//! the editor presentation: the viewport overlay state, the bounded preset
//! thumbnail generation, the terrain-local picks behind region capture and
//! measurement, and the motion sample that opens the shelf.

use super::*;
use crate::panels::terrain_overlay::{
    TerrainMeasureOverlay, TerrainOverlayState, TerrainRegionOverlay,
};
use crate::terrain_workspace::{
    camera_right, cursor_from_hit, presets, project_to_viewport, thumbnail_image_key_with_hash,
    TerrainBrushCursor, TerrainBrushSettings, TerrainMeasurePoint, TerrainPolygonPoint,
    TerrainSaveState, TerrainTool,
};

/// Largest number of preset thumbnails requested in a single frame.
const TERRAIN_THUMBNAIL_BUDGET_PER_FRAME: usize = 1;

impl NativeGameWorkbench {
    /// Projects the terrain workspace into the viewport overlay state.
    pub(crate) fn terrain_overlay_state(&self, width: f32, height: f32) -> TerrainOverlayState {
        let workspace = &self.terrain_workspace;
        TerrainOverlayState {
            tool: workspace.tool(),
            section: self.terrain_panel.section(),
            brush: workspace.brush().clone(),
            sculpt: *workspace.sculpt_settings(),
            sculpt_active: workspace.sculpt_active(),
            cursor: self.terrain_cursor,
            region: self.terrain_region_overlay([width, height]),
            measure: self.terrain_measure_overlay([width, height]),
            save_state: self.terrain_save_state(),
            can_undo_stroke: workspace.can_undo_stroke(),
            can_redo_stroke: workspace.can_redo_stroke(),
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
            .filter_map(|point| {
                self.terrain_local_to_screen([point.x, point.y, point.z], viewport)
            })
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
        self.terrain_local_to_world = crate::terrain_panel::terrain_matrix_for(
            scene,
            self.terrain_panel.reference(),
        )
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

    /// Stores the brush cursor projected by the editor runtime.
    pub(crate) fn sync_terrain_brush_cursor(&mut self, cursor: Option<TerrainBrushCursor>) {
        let changed = self.terrain_cursor != cursor;
        self.terrain_cursor = cursor;
        if changed {
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
        }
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
            self.terrain_workspace.thumbnails_mut().insert_failed(preset_id);
            return;
        }
        let Some(preview) = output
            .json
            .get("previews")
            .and_then(|value| value.as_array())
            .and_then(|rows| rows.first())
        else {
            self.terrain_workspace.thumbnails_mut().insert_failed(preset_id);
            return;
        };
        let Some(relative) = preview.get("png_path").and_then(|value| value.as_str()) else {
            self.terrain_workspace.thumbnails_mut().insert_failed(preset_id);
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
            self.terrain_workspace.thumbnails_mut().insert_failed(preset_id);
            return;
        };
        let Ok(decoded) = image::load_from_memory(&bytes) else {
            self.terrain_workspace.thumbnails_mut().insert_failed(preset_id);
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

    /// Advances the terrain overlay motion.
    pub(crate) fn tick_terrain_motion(&mut self, delta_seconds: f32) {
        let target = if self.terrain_workspace.sculpt_active() {
            1.0
        } else {
            0.0
        };
        self.terrain_motion.set_target(target);
        let reduced = self.agent_settings.prefers_reduced_motion;
        let value = self.terrain_motion.advance(delta_seconds, reduced);
        if value < 0.999 {
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
        }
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
        if !self.terrain_workspace.sculpt_active() {
            return false;
        }
        let tool = self.terrain_workspace.tool();
        let capturing = tool == TerrainTool::Region && self.terrain_workspace.region_capture_active();
        let measuring = tool == TerrainTool::Measure;
        let brush_tool = tool.uses_brush_cursor() && !capturing && !measuring;
        if !capturing && !measuring && !brush_tool {
            return false;
        }
        let mut consumed = false;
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
                let action = self.region_action(crate::terrain_region::TerrainRegionOperation::Split);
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
        let canvas = runtime.layout().canvas;
        let pointer = input.pointer_position.filter(|point| {
            point[0] >= canvas.x
                && point[1] >= canvas.y
                && point[0] <= canvas.x + canvas.width
                && point[1] <= canvas.y + canvas.height
        });
        if (capturing || measuring)
            && !self.has_interactive_hover()
            && input.button_pressed(raf_core::PointerButton::Primary)
            && pointer.is_some()
        {
            consumed = true;
            let point = pointer.expect("checked pointer");
            match self.pick_terrain_point(runtime, scene, point) {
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
                    self.terrain_stroke_active = true;
                    self.terrain_stroke_last = None;
                    match self.pick_terrain_point(runtime, scene, point) {
                        Ok(hit) => {
                            runtime.terrain_mut().clear_error();
                            self.apply_terrain_brush_hit(runtime, hit, intents);
                            self.terrain_stroke_last = Some([hit[0], hit[2]]);
                            runtime.request_ui_frame();
                        }
                        Err(error) => {
                            runtime.terrain_mut().set_error(error);
                            self.toolbar_revision =
                                self.toolbar_revision.wrapping_add(1).max(1);
                            runtime.request_ui_frame();
                        }
                    }
                } else if self.terrain_stroke_active
                    && input.button_down(raf_core::PointerButton::Primary)
                {
                    if let Ok(hit) = self.pick_terrain_point(runtime, scene, point) {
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
            if self.terrain_stroke_active
                && input.button_released(raf_core::PointerButton::Primary)
            {
                self.terrain_stroke_active = false;
                self.terrain_stroke_last = None;
                consumed = true;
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
                strength: self.terrain_workspace.brush().strength(),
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
            Some(crate::terrain_panel::TerrainPanelAction::Sculpt {
                reference,
                request,
            })
        } else {
            None
        };
        if let Some(action) = action {
            intents.push(NativeWorkbenchIntent::Terrain(action));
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
            if let Some(point) = terrain_base_plane_point(runtime, scene, &reference, pointer) {
                return Ok(point);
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

/// Intersects a pointer ray with the terrain base plane inside an authored
/// region.
///
/// Empty regions intentionally own no pages, so the live preview cannot
/// return a surface hit yet. The authoring surface still needs a stable
/// first-stroke target; the base plane is the same plane the first sculpt
/// page will be created from.
fn terrain_base_plane_point(
    runtime: &crate::native_editor_runtime::NativeEditorRuntime,
    scene: &raf_core::scene::SceneGraph,
    reference: &str,
    pointer: [f32; 2],
) -> Option<[f32; 3]> {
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
    let (origin, direction) = crate::terrain_panel::world_ray_to_terrain_local(
        matrix,
        ray.origin,
        ray.direction,
    )?;
    let summary = runtime.terrain().summary()?;
    let base_height = summary.base_height_m;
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
    let inside_region = summary.regions.iter().any(|region| {
        let [min_x, min_z, max_x, max_z] = region.bounds;
        point.x >= min_x && point.x <= max_x && point.z >= min_z && point.z <= max_z
    });
    inside_region.then_some([point.x, base_height, point.z])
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
    let Some(ray) = pointer_ray(view_projection, camera, local, [width, height]) else {
        return None;
    };
    let (point, normal) = if let Some(hit) = runtime
        .game_viewport()
        .terrain_raycast(ray.origin, ray.direction)
    {
        (hit.point, hit.normal)
    } else {
        let local_point = terrain_base_plane_point(runtime, scene, reference, pointer)?;
        let matrix = crate::terrain_panel::terrain_matrix_for(scene, reference)?;
        let point = crate::terrain_panel::terrain_local_to_world(matrix, local_point);
        let normal = matrix
            .transform_vector3(glam::Vec3::Y)
            .normalize_or_zero();
        (point, normal)
    };
    let right = camera_right(camera.position, camera.target, camera.up);
    cursor_from_hit(
        view_projection,
        [width, height],
        right,
        point,
        normal,
        brush.radius_m(),
        tool,
        brush.grid_snap(),
    )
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
