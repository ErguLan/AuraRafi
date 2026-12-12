//! Typed terrain panel actions and their editor-thread application.
//!
//! The retained surface only emits draft values. This module validates them,
//! resolves the selected-node/camera default brush position, starts a bounded
//! bake job, and records road-node scene edits through normal undo history.

use glam::{Mat4, Vec3};
use raf_assets::asset_paths;
use raf_assets::terrain::{TerrainManifest, TerrainPageBuilder};
use raf_core::terrain::TerrainRegionBounds;
use raf_core::terrain::{
    TerrainAssetRef, TerrainBrushFalloff, TerrainBrushSymmetry, TerrainComponent,
};
use serde_json::{json, Value};

use crate::commands::output::CommandOutput;
use crate::commands::terrain::{
    plan_bake_chunks, plan_brush_chunks, TerrainBakePlan, TERRAIN_COMMAND_DEFAULT_MAX_CHUNKS,
    TERRAIN_COMMAND_DEFAULT_MAX_PAGES,
};
use crate::native_editor_runtime::NativeEditorRuntime;

/// Maximum interactive pointer ray length in meters.
pub(crate) const TERRAIN_INTERACTIVE_RAYCAST_METERS: f32 = 4096.0;

/// Sculpt modes exposed by the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerrainBrushMode {
    Raise,
    Lower,
    Smooth,
    Flatten,
    Noise,
    Erode,
    Terrace,
    PaintLayer,
}

impl TerrainBrushMode {
    pub const ALL: [Self; 8] = [
        Self::Raise,
        Self::Lower,
        Self::Smooth,
        Self::Flatten,
        Self::Noise,
        Self::Erode,
        Self::Terrace,
        Self::PaintLayer,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Raise => "raise",
            Self::Lower => "lower",
            Self::Smooth => "smooth",
            Self::Flatten => "flatten",
            Self::Noise => "noise",
            Self::Erode => "erode",
            Self::Terrace => "terrace",
            Self::PaintLayer => "paint_layer",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|mode| mode.slug() == slug.trim().to_ascii_lowercase())
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Raise => "terrain.brush.mode.raise",
            Self::Lower => "terrain.brush.mode.lower",
            Self::Smooth => "terrain.brush.mode.smooth",
            Self::Flatten => "terrain.brush.mode.flatten",
            Self::Noise => "terrain.brush.mode.noise",
            Self::Erode => "terrain.brush.mode.erode",
            Self::Terrace => "terrain.brush.mode.terrace",
            Self::PaintLayer => "terrain.brush.mode.paint_layer",
        }
    }

    pub const fn command(self) -> &'static str {
        match self {
            Self::Raise => "terrain.panel.mode.raise",
            Self::Lower => "terrain.panel.mode.lower",
            Self::Smooth => "terrain.panel.mode.smooth",
            Self::Flatten => "terrain.panel.mode.flatten",
            Self::Noise => "terrain.panel.mode.noise",
            Self::Erode => "terrain.panel.mode.erode",
            Self::Terrace => "terrain.panel.mode.terrace",
            Self::PaintLayer => "terrain.panel.mode.paint_layer",
        }
    }

    /// True when the mode edits the height field.
    pub const fn is_height_mode(self) -> bool {
        !matches!(self, Self::PaintLayer)
    }
}

/// Full parameter set for one `terrain.sculpt` call.
///
/// `strength` is already expressed in the unit the selected mode expects:
/// meters for raise/lower and the normalized 0..1 amount for the other modes.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainSculptRequest {
    pub mode: TerrainBrushMode,
    pub x: Option<f32>,
    pub z: Option<f32>,
    pub radius: f32,
    pub strength: f32,
    pub target_height: Option<f32>,
    pub lod: u8,
    pub dry_run: bool,
    pub falloff: TerrainBrushFalloff,
    pub symmetry: TerrainBrushSymmetry,
    pub spacing_m: f32,
    pub grid_snap_m: f32,
    pub noise_amplitude_m: f32,
    pub noise_frequency: f32,
    pub noise_seed: u64,
    pub terrace_step_m: f32,
    /// Relief preset stamped by this request instead of a brush mode.
    pub preset: Option<String>,
}

/// One typed action emitted by the retained terrain panel.
#[derive(Debug, Clone, PartialEq)]
pub enum TerrainPanelAction {
    Create {
        reference: String,
        seed: u64,
        size_m: f32,
        chunk_size_m: f32,
        resolution_m: f32,
        height_scale_m: f32,
        base_height_m: f32,
        overwrite: bool,
    },
    Refresh {
        reference: String,
    },
    InstallStarterPalette {
        reference: String,
    },
    Sculpt {
        reference: String,
        request: TerrainSculptRequest,
    },
    Paint {
        reference: String,
        x: Option<f32>,
        z: Option<f32>,
        radius: f32,
        strength: f32,
        layer: usize,
        lod: u8,
        dry_run: bool,
        /// Fills the active region instead of stamping one brush dab.
        fill: bool,
        /// Active region selected by the Region section, when known.
        region: Option<String>,
    },
    Bake {
        reference: String,
        x: Option<f32>,
        z: Option<f32>,
        radius: Option<f32>,
        lod: Option<u8>,
        dry_run: bool,
    },
    Cancel,
    /// Undo or redo one committed terrain history entry for the active asset.
    Undo {
        reference: String,
        forward: bool,
    },
    ApplyNode {
        reference: String,
        seed: u64,
        lod_bias: f32,
        view_distance_m: f32,
    },
    Road {
        reference: String,
        json: String,
        dry_run: bool,
    },
    SetDebug {
        key: String,
        value: bool,
    },
    RemoveRoot {
        reference: String,
        root_name: String,
        confirmed: bool,
    },
    Region {
        operation: crate::terrain_region::TerrainRegionOperation,
        bounds: TerrainRegionBounds,
        points: Option<Vec<[f32; 2]>>,
        lasso: bool,
        region: Option<String>,
        target: Option<String>,
        name: String,
    },
}

fn panel_error(runtime: &mut NativeEditorRuntime, error: impl Into<String>) -> CommandOutput {
    let error = error.into();
    runtime.terrain_mut().set_error(error.clone());
    CommandOutput::error("Terrain", error)
}

fn output_changed(runtime: &mut NativeEditorRuntime) {
    runtime.game_viewport_mut().invalidate_terrain_preview();
    runtime.request_canvas_frame();
}

/// Which preview refresh one applied command needs.
///
/// Only structural operations reset the whole preview. Authored page edits
/// either push their in-memory pages (sculpt) or reload the touched chunks on
/// the worker-first path (paint), keeping worker pools and unrelated pages
/// alive.
enum TerrainPreviewUpdate {
    None,
    Chunks(Vec<raf_core::terrain::ChunkCoord>),
    Full,
}

fn affected_chunks(output: &CommandOutput) -> Vec<raf_core::terrain::ChunkCoord> {
    output
        .json
        .get("chunks")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let x = row.get("x").and_then(Value::as_i64)? as i32;
                    let z = row.get("z").and_then(Value::as_i64)? as i32;
                    Some(raf_core::terrain::ChunkCoord::new(x, z))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn apply_preview_update(
    runtime: &mut NativeEditorRuntime,
    output: &CommandOutput,
    update: TerrainPreviewUpdate,
) {
    match update {
        TerrainPreviewUpdate::None => {}
        TerrainPreviewUpdate::Chunks(chunks) => {
            let reference = output
                .json
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if reference.is_empty() || chunks.is_empty() {
                runtime.game_viewport_mut().invalidate_terrain_preview();
            } else {
                runtime
                    .game_viewport_mut()
                    .refresh_terrain_pages(&reference, &chunks);
            }
        }
        TerrainPreviewUpdate::Full => {
            runtime.game_viewport_mut().invalidate_terrain_preview();
        }
    }
    runtime.request_canvas_frame();
}

/// Applies one panel action. Asset mutations go through the same commands as
/// the Console; bake runs on the bounded worker.
pub fn apply_panel_action(
    runtime: &mut NativeEditorRuntime,
    scene: &mut raf_core::scene::SceneGraph,
    action: TerrainPanelAction,
) -> CommandOutput {
    // Every non-sculpt action ends the open interactive stroke first so page
    // order, undo order and later commands always observe committed heights.
    if !matches!(
        action,
        TerrainPanelAction::Sculpt { .. } | TerrainPanelAction::SetDebug { .. }
    ) {
        runtime.terrain_mut().flush_stroke();
    }
    let root = runtime
        .terrain()
        .project_root()
        .map(|path| path.to_path_buf());
    match action {
        TerrainPanelAction::Create {
            reference,
            seed,
            size_m,
            chunk_size_m,
            resolution_m,
            height_scale_m,
            base_height_m,
            overwrite,
        } => {
            let Some(root) = root else {
                return panel_error(runtime, "Terrain authoring requires an open project.");
            };
            let reference = reference.trim().to_string();
            if reference.is_empty() {
                return panel_error(runtime, "Choose a .rterrain output path.");
            }
            let command = parsed_command(
                "terrain.create",
                json!({
                    "path": reference,
                    "seed": seed,
                    "size": size_m,
                    "chunk_size": chunk_size_m,
                    "resolution": resolution_m,
                    "height_scale": height_scale_m,
                    "base_height": base_height_m,
                    "overwrite": overwrite,
                    "starter_palette": true,
                }),
            );
            let output = crate::commands::terrain::execute(&command, Some(root.as_path()));
            if !output.changed {
                if let Some(error) = output_error(&output) {
                    runtime.terrain_mut().set_error(error);
                }
                return output;
            }
            runtime.terrain_mut().set_reference(reference);
            let _ = runtime.terrain_mut().refresh();
            output_changed(runtime);
            output
        }
        TerrainPanelAction::Refresh { reference } => {
            let Some(root) = root else {
                return panel_error(runtime, "Terrain authoring requires an open project.");
            };
            let reference = reference.trim().to_string();
            if reference.is_empty() {
                return panel_error(runtime, "Choose a .rterrain asset first.");
            }
            let command = parsed_command("terrain.info", json!({"path": reference}));
            let output = crate::commands::terrain::execute(&command, Some(root.as_path()));
            if output.level != crate::commands::CommandLevel::Error {
                runtime.terrain_mut().set_reference(reference);
                let _ = runtime.terrain_mut().refresh();
            } else if let Some(error) = output_error(&output) {
                runtime.terrain_mut().set_error(error);
            }
            output
        }
        TerrainPanelAction::InstallStarterPalette { reference } => {
            let Some(root) = root else {
                return panel_error(runtime, "Terrain authoring requires an open project.");
            };
            let command = parsed_command(
                "terrain.root.update",
                json!({"path": reference, "starter_palette": true}),
            );
            let output =
                crate::commands::terrain::execute_with_scene(&command, Some(root.as_path()), scene);
            apply_command_result(runtime, &output, false, TerrainPreviewUpdate::Full);
            if output.changed {
                runtime.terrain_mut().set_reference(reference);
                let _ = runtime.terrain_mut().refresh();
            }
            output
        }
        TerrainPanelAction::Sculpt { reference, request } => {
            let Some(root) = root else {
                return panel_error(runtime, "Terrain authoring requires an open project.");
            };
            let reference = reference.trim().to_string();
            // Keep the runtime projection on the asset the brush is editing;
            // global undo/redo resolves terrain history through this reference.
            runtime.terrain_mut().set_reference(reference.clone());
            let [x, z] = resolve_brush_xz(runtime, scene, &reference, request.x, request.z);
            let mut args = sculpt_arguments(&reference, &request, x, z);
            // Interactive dabs join one stroke session: the command mutates the
            // touched pages in memory and the stroke is committed once by the
            // terrain worker poll. A relief stamp is one completed gesture, so
            // it goes through the synchronous path and returns its own undo
            // token for that single stamp.
            let stamp = request.preset.is_some();
            let stroke_id = if request.dry_run || stamp {
                None
            } else {
                let id = runtime.terrain_mut().interactive_sculpt_stroke_id();
                args["interactive"] = json!(true);
                args["stroke_id"] = json!(id.clone());
                Some(id)
            };
            let command = parsed_command("terrain.sculpt", args);
            let output =
                crate::commands::terrain::execute_with_scene(&command, Some(root.as_path()), scene);
            if let Some(stroke_id) = stroke_id.as_deref() {
                let edits =
                    crate::commands::terrain::take_interactive_preview(stroke_id, &reference);
                if !edits.is_empty() {
                    runtime
                        .game_viewport_mut()
                        .apply_terrain_page_edits(&reference, &edits);
                }
            }
            if stroke_id.is_some() {
                // One stroke publishes one summary when the committer finishes.
                // Updating the retained workbench per dab recompiled its whole
                // UI paint at pointer rate; the 3D preview already shows the
                // live heights and the cursor owns its own layer.
                if output.level == crate::commands::CommandLevel::Error {
                    if let Some(error) = output_error(&output) {
                        runtime.terrain_mut().set_error(error);
                    }
                } else {
                    runtime.terrain_mut().clear_error();
                }
            } else {
                let update = if stamp {
                    TerrainPreviewUpdate::Chunks(affected_chunks(&output))
                } else {
                    TerrainPreviewUpdate::None
                };
                apply_command_result(runtime, &output, request.dry_run, update);
            }
            output
        }
        TerrainPanelAction::Paint {
            reference,
            x,
            z,
            radius,
            strength,
            layer,
            lod,
            dry_run,
            fill,
            region,
        } => {
            let Some(root) = root else {
                return panel_error(runtime, "Terrain authoring requires an open project.");
            };
            let reference = reference.trim().to_string();
            let mut args = json!({
                "path": reference,
                "strength": strength,
                "layer": layer,
                "lod": lod,
                "dry_run": dry_run,
            });
            if fill {
                args["fill"] = json!(true);
                // With an explicit brush position the fill is clipped to the
                // brush radius inside the active region. Without one, the
                // command fills the whole active region.
                if let (Some(x), Some(z)) = (x, z) {
                    let [x, z] = resolve_brush_xz(runtime, scene, &reference, Some(x), Some(z));
                    args["x"] = json!(x);
                    args["z"] = json!(z);
                    args["radius"] = json!(radius);
                }
            } else {
                let [x, z] = resolve_brush_xz(runtime, scene, &reference, x, z);
                args["x"] = json!(x);
                args["z"] = json!(z);
                args["radius"] = json!(radius);
            }
            if let Some(region) = region.as_deref().filter(|region| !region.trim().is_empty()) {
                args["region"] = json!(region);
            }
            let command = parsed_command("terrain.paint", args);
            let output =
                crate::commands::terrain::execute_with_scene(&command, Some(root.as_path()), scene);
            if fill
                && output.level != crate::commands::CommandLevel::Error
                && !fill_acknowledged(&output.json)
            {
                let error = "terrain.paint reported success but did not return a fill result; the region was not filled.";
                runtime.terrain_mut().set_error(error.to_string());
                return CommandOutput::error("Terrain paint fill", error);
            }
            apply_command_result(
                runtime,
                &output,
                dry_run,
                TerrainPreviewUpdate::Chunks(affected_chunks(&output)),
            );
            output
        }
        TerrainPanelAction::Bake {
            reference,
            x,
            z,
            radius,
            lod,
            dry_run,
        } => {
            let Some(root) = root else {
                return panel_error(runtime, "Terrain authoring requires an open project.");
            };
            let reference = reference.trim().to_string();
            if dry_run {
                let [x, z] = if radius.is_some() {
                    resolve_brush_xz(runtime, scene, &reference, x, z)
                } else {
                    [x.unwrap_or(0.0), z.unwrap_or(0.0)]
                };
                let command = parsed_command(
                    "terrain.bake",
                    json!({
                        "path": reference,
                        "x": x,
                        "z": z,
                        "radius": radius,
                        "lod": lod,
                        "dry_run": true,
                    }),
                );
                let output = crate::commands::terrain::execute(&command, Some(root.as_path()));
                if let Some(error) = output_error(&output) {
                    runtime.terrain_mut().set_error(error);
                }
                return output;
            }
            if runtime.terrain().is_bake_running() {
                return panel_error(runtime, "A terrain bake is already running.");
            }
            let manifest_path = match crate::terrain_authoring::manifest_path_for(&root, &reference)
            {
                Ok(path) => path,
                Err(error) => return panel_error(runtime, error),
            };
            let manifest = match crate::terrain_authoring::load_manifest(&root, &reference) {
                Ok(manifest) => manifest,
                Err(error) => return panel_error(runtime, error),
            };
            let builder = match TerrainPageBuilder::new(manifest.clone()) {
                Ok(builder) => builder,
                Err(error) => return panel_error(runtime, error.to_string()),
            };
            let x =
                x.unwrap_or_else(|| resolve_brush_xz(runtime, scene, &reference, None, None)[0]);
            let z =
                z.unwrap_or_else(|| resolve_brush_xz(runtime, scene, &reference, None, None)[1]);
            let chunks = if let Some(radius) = radius {
                match plan_brush_chunks(&manifest, x, z, radius, TERRAIN_COMMAND_DEFAULT_MAX_CHUNKS)
                {
                    Ok(chunks) => chunks,
                    Err(error) => return panel_error(runtime, error),
                }
            } else {
                match plan_bake_chunks(&manifest, TERRAIN_COMMAND_DEFAULT_MAX_CHUNKS) {
                    Ok(chunks) => chunks,
                    Err(error) => return panel_error(runtime, error),
                }
            };
            let lods = lod.map_or_else(
                || (0..=builder.max_lod()).collect::<Vec<_>>(),
                |lod| vec![lod],
            );
            let lod_count = lods.len();
            let plan = TerrainBakePlan {
                chunks,
                lods,
                include_layers: !manifest.layers.is_empty(),
            };
            let page_count = plan.page_count(&manifest);
            if page_count > TERRAIN_COMMAND_DEFAULT_MAX_PAGES {
                return panel_error(
                    runtime,
                    format!(
                        "Bake would write {page_count} pages; the budget is {TERRAIN_COMMAND_DEFAULT_MAX_PAGES}."
                    ),
                );
            }
            if let Err(error) =
                runtime
                    .terrain_mut()
                    .start_bake(reference.clone(), manifest_path, plan)
            {
                return panel_error(runtime, error);
            }
            CommandOutput::info(
                "Terrain bake",
                vec![format!(
                    "Baking {} chunk(s) across {} LOD(s) on a worker.",
                    page_count.max(1),
                    lod_count
                )],
                json!({
                    "ok": true,
                    "job": "terrain.bake",
                    "path": reference,
                    "chunks": page_count,
                    "started": true,
                }),
            )
        }
        TerrainPanelAction::Cancel => {
            runtime.terrain_mut().cancel_job();
            runtime.request_ui_frame();
            CommandOutput::info(
                "Terrain bake",
                vec!["Terrain bake cancelled.".to_string()],
                json!({"ok": true, "job": "cancelled"}),
            )
        }
        TerrainPanelAction::Undo { reference, forward } => {
            let Some(root) = root else {
                return panel_error(runtime, "Terrain authoring requires an open project.");
            };
            let reference = reference.trim().to_string();
            if reference.is_empty() {
                return panel_error(runtime, "Choose a .rterrain asset first.");
            }
            let command = parsed_command(
                if forward {
                    "terrain.redo"
                } else {
                    "terrain.undo"
                },
                json!({"path": reference}),
            );
            let output =
                crate::commands::terrain::execute_with_scene(&command, Some(root.as_path()), scene);
            if output.changed {
                runtime.terrain_mut().set_reference(reference.clone());
                let _ = runtime.terrain_mut().refresh();
                crate::native_workbench::invalidate_terrain_hover_cache();
            }
            apply_command_result(runtime, &output, false, TerrainPreviewUpdate::Full);
            output
        }
        TerrainPanelAction::ApplyNode {
            reference,
            seed,
            lod_bias,
            view_distance_m,
        } => {
            let normalized = match asset_paths::normalize_reference(reference.trim()) {
                Ok(normalized) => normalized,
                Err(error) => return panel_error(runtime, error),
            };
            let target = scene
                .iter()
                .find_map(|(id, node)| {
                    node.terrain
                        .as_ref()
                        .filter(|terrain| terrain.asset.as_str() == normalized)
                        .map(|_| id)
                })
                .or_else(|| runtime.game_viewport().selected.first().copied());
            let Some(target) = target.filter(|id| scene.is_valid_node(*id)) else {
                return panel_error(runtime, "Select a terrain node to apply instance settings.");
            };
            let before = scene.clone();
            let Some(node) = scene.get_mut(target) else {
                return panel_error(runtime, "The selected terrain node is no longer available.");
            };
            let mut component = node
                .terrain
                .clone()
                .unwrap_or_else(|| TerrainComponent::new(TerrainAssetRef::new(normalized.clone())));
            component.asset = TerrainAssetRef::new(normalized);
            component.seed = seed;
            component.lod_bias = lod_bias;
            component.view_distance_m = view_distance_m;
            if let Err(error) = component.validate() {
                return panel_error(runtime, error);
            }
            let changed = node.terrain.as_ref() != Some(&component);
            node.terrain = Some(component);
            if changed {
                runtime.record_scene_change(before, scene);
                output_changed(runtime);
                CommandOutput::changed(
                    "Terrain node",
                    vec!["Terrain instance settings updated.".to_string()],
                    json!({
                        "ok": true,
                        "seed": seed,
                        "lod_bias": lod_bias,
                        "view_distance_m": view_distance_m,
                    }),
                )
            } else {
                CommandOutput::info(
                    "Terrain node",
                    vec!["Terrain instance settings unchanged.".to_string()],
                    json!({"ok": true, "changed": false}),
                )
            }
        }
        TerrainPanelAction::Road {
            reference,
            json: road_json,
            dry_run,
        } => {
            let Some(root) = root else {
                return panel_error(runtime, "Terrain authoring requires an open project.");
            };
            let value: Value = match serde_json::from_str(&road_json) {
                Ok(value) => value,
                Err(error) => return panel_error(runtime, format!("Invalid road JSON: {error}")),
            };
            let before = scene.clone();
            let command = parsed_command(
                "terrain.road",
                json!({
                    "path": reference.trim(),
                    "json": value,
                    "dry_run": dry_run,
                }),
            );
            let output =
                crate::commands::terrain::execute_with_scene(&command, Some(root.as_path()), scene);
            if output.level != crate::commands::CommandLevel::Error {
                if let Some(roads) = output
                    .json
                    .get("roads")
                    .cloned()
                    .and_then(|value| serde_json::from_value(value).ok())
                {
                    runtime.terrain_mut().set_roads(roads);
                }
            }
            if output.changed {
                runtime.record_scene_change(before, scene);
                output_changed(runtime);
                if let Some(operation) = operation_from_output(&output) {
                    runtime.terrain_mut().set_last_operation(operation);
                }
            } else if let Some(error) = output_error(&output) {
                runtime.terrain_mut().set_error(error);
            }
            output
        }
        TerrainPanelAction::SetDebug { key, value } => {
            if runtime.terrain_mut().set_debug(&key, value) {
                runtime.request_ui_frame();
            }
            CommandOutput::info(
                "Terrain debug",
                vec![format!("{key}={value}")],
                json!({"ok": true, "key": key, "value": value}),
            )
        }
        TerrainPanelAction::RemoveRoot {
            reference,
            root_name,
            confirmed,
        } => {
            let Some(root) = root else {
                return panel_error(runtime, "Terrain authoring requires an open project.");
            };
            let mut args = json!({
                "path": reference.trim(),
                "confirm": confirmed,
            });
            if confirmed {
                args["confirm_name"] = json!(root_name);
            }
            let command = parsed_command("terrain.root.remove", args);
            let before = scene.clone();
            let output =
                crate::commands::terrain::execute_with_scene(&command, Some(root.as_path()), scene);
            if output.level == crate::commands::CommandLevel::Error {
                if let Some(error) = output_error(&output) {
                    runtime.terrain_mut().set_error(error);
                }
                return output;
            }
            if output.json.get("scene_changed").and_then(Value::as_bool) == Some(true) {
                runtime.record_scene_change(before, scene);
            }
            runtime.terrain_mut().clear_error();
            output_changed(runtime);
            output
        }
        TerrainPanelAction::Region {
            operation,
            bounds,
            points,
            lasso,
            region,
            target,
            name,
        } => {
            let Some(root) = root else {
                return panel_error(runtime, "Terrain authoring requires an open project.");
            };
            let request = crate::terrain_region::TerrainRegionRequest {
                operation,
                bounds,
                points,
                lasso,
                region,
                target,
                name,
            };
            crate::terrain_region::apply_region_request(runtime, scene, root.as_path(), &request)
        }
    }
}

fn apply_command_result(
    runtime: &mut NativeEditorRuntime,
    output: &CommandOutput,
    dry_run: bool,
    preview: TerrainPreviewUpdate,
) {
    if output.level == crate::commands::CommandLevel::Error {
        if let Some(error) = output_error(output) {
            runtime.terrain_mut().set_error(error);
        }
        return;
    }
    if !dry_run {
        if let Some(operation) = operation_from_output(output) {
            runtime.terrain_mut().set_last_operation(operation);
        }
        runtime.terrain_mut().clear_error();
        apply_preview_update(runtime, output, preview);
    }
}

fn operation_from_output(
    output: &CommandOutput,
) -> Option<crate::terrain_authoring::TerrainOperationSummary> {
    let kind = match output.json.get("mode").and_then(Value::as_str) {
        Some("brush" | "fill") => "paint",
        Some(_) => "sculpt",
        None if output.json.get("layer_name").is_some() => "paint",
        None => return None,
    };
    let chunks = output
        .json
        .get("chunks")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    Some(crate::terrain_authoring::TerrainOperationSummary {
        kind: kind.to_string(),
        chunks,
        samples: output
            .json
            .get("samples")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize,
        changed_samples: output
            .json
            .get("changed_samples")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize,
        pages: output
            .json
            .get("written_pages")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize,
        bytes: output
            .json
            .get("written_bytes")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        min_height_m: output
            .json
            .get("min_height_m")
            .and_then(Value::as_f64)
            .map(|value| value as f32),
        max_height_m: output
            .json
            .get("max_height_m")
            .and_then(Value::as_f64)
            .map(|value| value as f32),
        message: kind.to_string(),
    })
}

/// True when a `terrain.paint` response explicitly reports a region fill.
fn fill_acknowledged(json: &Value) -> bool {
    json.get("fill").and_then(Value::as_bool) == Some(true)
        || json.get("filled").and_then(Value::as_bool) == Some(true)
        || json.get("fill_mode").is_some()
        || json.get("filled_region").is_some()
        || json.get("filled_pages").is_some()
}

/// Stable slug for the brush falloff argument.
pub fn falloff_slug(falloff: &TerrainBrushFalloff) -> &'static str {
    match falloff {
        TerrainBrushFalloff::Linear => "linear",
        TerrainBrushFalloff::Smooth => "smooth",
        TerrainBrushFalloff::Sharp => "sharp",
        TerrainBrushFalloff::Custom { .. } => "smooth",
    }
}

/// Stable slug for the brush symmetry argument.
pub fn symmetry_slug(symmetry: TerrainBrushSymmetry) -> &'static str {
    match symmetry {
        TerrainBrushSymmetry::None => "none",
        TerrainBrushSymmetry::X => "x",
        TerrainBrushSymmetry::Z => "z",
        TerrainBrushSymmetry::Both => "both",
    }
}

/// Structured `terrain.sculpt` arguments for one request.
///
/// The noise, erosion and terrace parameters are the real domain values; the
/// mode-specific fields are only present for the mode that consumes them.
pub(crate) fn sculpt_arguments(
    reference: &str,
    request: &TerrainSculptRequest,
    x: f32,
    z: f32,
) -> Value {
    let mut args = json!({
        "path": reference,
        "mode": request.mode.slug(),
        "x": x,
        "z": z,
        "radius": request.radius,
        "strength": request.strength,
        "lod": request.lod,
        "dry_run": request.dry_run,
        "falloff": falloff_slug(&request.falloff),
        "symmetry": symmetry_slug(request.symmetry),
        "spacing": request.spacing_m,
        "snap": request.grid_snap_m,
    });
    match request.mode {
        TerrainBrushMode::Noise => {
            args["amplitude"] = json!(request.noise_amplitude_m);
            args["frequency"] = json!(request.noise_frequency);
            args["noise_seed"] = json!(request.noise_seed);
        }
        TerrainBrushMode::Erode => {
            args["strength"] = json!(request.strength);
        }
        TerrainBrushMode::Terrace => {
            args["step"] = json!(request.terrace_step_m);
            args["strength"] = json!(request.strength);
        }
        _ => {}
    }
    if let Some(target) = request.target_height {
        args["target_height"] = json!(target);
    }
    if let Some(preset) = request
        .preset
        .as_deref()
        .filter(|preset| !preset.trim().is_empty())
    {
        args["preset"] = json!(preset);
    }
    args
}

fn output_error(output: &CommandOutput) -> Option<String> {
    output
        .json
        .get("error")
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| output.lines.first().cloned())
}

fn parsed_command(name: &str, args: Value) -> crate::commands::ParsedCommand {
    let mut parsed_args = std::collections::BTreeMap::new();
    if let Value::Object(object) = &args {
        for (key, value) in object {
            parsed_args.insert(
                key.clone(),
                match value {
                    Value::String(text) => text.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                },
            );
        }
    }
    crate::commands::ParsedCommand {
        raw: format!("/{name}"),
        name: name.to_string(),
        args: parsed_args,
        positional: Vec::new(),
        structured_args: Some(args),
    }
}

/// Migrates legacy terrain nodes into a Terrain Root plus region children.
///
/// The migration runs once after a project is loaded. It is a domain command:
/// the editor only asks for it and records the scene change so the author can
/// undo it.
pub fn migrate_terrain_roots(
    runtime: &mut NativeEditorRuntime,
    scene: &mut raf_core::scene::SceneGraph,
    project_root: &std::path::Path,
) -> Option<CommandOutput> {
    let command = parsed_command("terrain.root.migrate", json!({}));
    let before = scene.clone();
    let output = crate::commands::terrain::execute_with_scene(&command, Some(project_root), scene);
    if output.level == crate::commands::CommandLevel::Error {
        return None;
    }
    if output.json.get("scene_changed").and_then(Value::as_bool) == Some(true) {
        runtime.record_scene_change(before, scene);
        runtime.game_viewport_mut().invalidate_terrain_preview();
    }
    Some(output)
}

/// Resolves the brush center: explicit values win, then the selected node,
/// then the active camera target. World positions are transformed into
/// terrain-local XZ using the matching terrain node placement.
pub fn resolve_brush_xz(
    runtime: &NativeEditorRuntime,
    scene: &raf_core::scene::SceneGraph,
    reference: &str,
    x: Option<f32>,
    z: Option<f32>,
) -> [f32; 2] {
    if let (Some(x), Some(z)) = (x, z) {
        if x.is_finite() && z.is_finite() {
            return [x, z];
        }
    }
    let world = runtime
        .game_viewport()
        .selected
        .first()
        .and_then(|id| {
            scene
                .get(*id)
                .map(|_| scene.world_matrix(*id).transform_point3(Vec3::ZERO))
        })
        .unwrap_or_else(|| runtime.game_viewport().bridge().camera_target());
    let terrain_matrix = terrain_matrix_for(scene, reference);
    let local = terrain_matrix
        .and_then(|matrix| {
            let inverse = matrix.inverse();
            inverse.is_finite().then(|| inverse.transform_point3(world))
        })
        .unwrap_or(world);
    [
        if local.x.is_finite() { local.x } else { 0.0 },
        if local.z.is_finite() { local.z } else { 0.0 },
    ]
}

/// World matrix of the terrain node that owns `reference`.
pub fn terrain_matrix_for(scene: &raf_core::scene::SceneGraph, reference: &str) -> Option<Mat4> {
    let normalized = asset_paths::normalize_reference(reference).ok();
    scene.iter().find_map(|(id, node)| {
        let terrain = node.terrain.as_ref()?;
        let matches = normalized
            .as_deref()
            .is_some_and(|reference| terrain.asset.as_str() == reference);
        matches.then(|| scene.world_matrix(id))
    })
}

/// Converts a world-space ray into terrain-local space.
pub fn world_ray_to_terrain_local(
    matrix: Mat4,
    origin: Vec3,
    direction: Vec3,
) -> Option<(Vec3, Vec3)> {
    let inverse = matrix.inverse();
    if !inverse.is_finite() {
        return None;
    }
    let local_origin = inverse.transform_point3(origin);
    let local_target = inverse.transform_point3(origin + direction);
    let local_direction = (local_target - local_origin).normalize_or_zero();
    (local_origin.is_finite() && local_direction != Vec3::ZERO)
        .then_some((local_origin, local_direction))
}

/// Projects a terrain-local point back into world space.
pub fn terrain_local_to_world(matrix: Mat4, local: [f32; 3]) -> Vec3 {
    matrix.transform_point3(Vec3::new(local[0], local[1], local[2]))
}

/// Resolves a terrain-local pointer ray to a surface hit.
///
/// The resident preview pages are the same surface the brush cursor shows, so
/// the interactive pick uses that raycast first and never loads the manifest or
/// marches the disk-backed command path on every press/drag. The command path
/// remains the fallback for headless hosts, cold streaming and empty regions.
pub fn raycast_terrain(
    runtime: &mut NativeEditorRuntime,
    reference: &str,
    lod: u8,
    origin: [f32; 3],
    direction: [f32; 3],
) -> CommandOutput {
    let reference = reference.trim().to_string();
    if reference.is_empty() {
        return panel_error(runtime, "Choose a .rterrain asset first.");
    }
    let fast = runtime.game_viewport().terrain_raycast_asset(
        &reference,
        Vec3::from_array(origin),
        Vec3::from_array(direction),
        TERRAIN_INTERACTIVE_RAYCAST_METERS,
    );
    if fast.authoritative {
        let data = match fast.hit {
            Some(hit) => json!({
                "ok": true,
                "path": reference,
                "hit": true,
                "point": [hit.point.x, hit.point.y, hit.point.z],
                "normal": [hit.normal.x, hit.normal.y, hit.normal.z],
                "height_m": hit.height_m,
                "distance_m": hit.distance_m,
                "region": Value::Null,
                "chunk": {"x": hit.chunk.x, "z": hit.chunk.z},
                "lod": lod,
                "preview": true,
                "scene_changed": false,
            }),
            None => json!({
                "ok": true,
                "path": reference,
                "hit": false,
                "lod": lod,
                "preview": true,
                "scene_changed": false,
            }),
        };
        let lines = vec![if data["hit"] == json!(true) {
            format!(
                "Raycast hit the resident terrain preview at {:.2} m.",
                data["distance_m"].as_f64().unwrap_or(0.0)
            )
        } else {
            "Raycast found no resident terrain surface.".to_string()
        }];
        return CommandOutput::info("terrain.raycast", lines, data);
    }
    let Some(root) = runtime
        .terrain()
        .project_root()
        .map(|path| path.to_path_buf())
    else {
        return panel_error(runtime, "Terrain authoring requires an open project.");
    };
    let command = parsed_command(
        "terrain.raycast",
        json!({
            "path": reference,
            "origin": origin,
            "direction": direction,
            "lod": lod,
            "max_distance": TERRAIN_INTERACTIVE_RAYCAST_METERS,
        }),
    );
    let output = crate::commands::terrain::execute(&command, Some(root.as_path()));
    if output.level == crate::commands::CommandLevel::Error {
        if let Some(error) = output_error(&output) {
            runtime.terrain_mut().set_error(error);
        }
    }
    output
}

/// Default brush radius used by the panel.
pub fn default_radius_m(manifest: Option<&TerrainManifest>) -> f32 {
    manifest
        .map(|manifest| (manifest.chunk_size_m * 0.125).clamp(0.5, 64.0))
        .unwrap_or(8.0)
}

/// Default terrain size and sampling for create controls.
pub fn default_create_values() -> (f32, f32, f32, f32, f32) {
    let manifest = TerrainManifest::default();
    (
        manifest.size_m,
        manifest.chunk_size_m,
        manifest.height_resolution_m,
        manifest.height_scale_m,
        manifest.base_height_m,
    )
}

/// Resolves an existing terrain reference from the selected node or the first
/// asset in the project. Used only to seed the path field.
pub fn suggested_reference(
    scene: &raf_core::scene::SceneGraph,
    selected: &[raf_core::scene::SceneNodeId],
) -> Option<String> {
    selected
        .iter()
        .find_map(|id| scene.get(*id).and_then(|node| node.terrain.as_ref()))
        .map(|terrain| terrain.asset.path.clone())
        .or_else(|| {
            scene.iter().find_map(|(_, node)| {
                node.terrain
                    .as_ref()
                    .map(|terrain| terrain.asset.path.clone())
            })
        })
}

/// Projects a terrain placement matrix for diagnostics and tests.
pub fn local_to_world(matrix: Mat4, local: [f32; 2]) -> [f32; 2] {
    let world = matrix.transform_point3(Vec3::new(local[0], 0.0, local[1]));
    [world.x, world.z]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(mode: TerrainBrushMode) -> TerrainSculptRequest {
        TerrainSculptRequest {
            mode,
            x: Some(4.0),
            z: Some(6.0),
            radius: 8.0,
            strength: 0.5,
            target_height: None,
            lod: 0,
            dry_run: false,
            falloff: TerrainBrushFalloff::Smooth,
            symmetry: TerrainBrushSymmetry::None,
            spacing_m: 1.2,
            grid_snap_m: 0.5,
            noise_amplitude_m: 2.5,
            noise_frequency: 0.25,
            noise_seed: 77,
            terrace_step_m: 3.5,
            preset: None,
        }
    }

    #[test]
    fn stamp_arguments_carry_the_relief_preset() {
        let mut request = request(TerrainBrushMode::Raise);
        request.preset = Some("mountain".to_string());
        let args = sculpt_arguments("terrain/a.rterrain", &request, 4.0, 6.0);
        assert_eq!(args["preset"].as_str(), Some("mountain"));
        assert_eq!(args["mode"].as_str(), Some("raise"));
    }

    #[test]
    fn noise_arguments_carry_the_real_mode_parameters() {
        let args = sculpt_arguments(
            "terrain/a.rterrain",
            &request(TerrainBrushMode::Noise),
            4.0,
            6.0,
        );
        assert_eq!(args["mode"].as_str(), Some("noise"));
        assert_eq!(args["amplitude"].as_f64(), Some(2.5));
        assert_eq!(args["frequency"].as_f64(), Some(0.25));
        assert_eq!(args["noise_seed"].as_u64(), Some(77));
    }

    #[test]
    fn erode_and_terrace_arguments_match_the_command_contract() {
        let erode = sculpt_arguments(
            "terrain/a.rterrain",
            &request(TerrainBrushMode::Erode),
            1.0,
            2.0,
        );
        assert_eq!(erode["mode"].as_str(), Some("erode"));
        assert_eq!(erode["strength"].as_f64(), Some(0.5));
        assert!(erode.get("step").is_none());

        let terrace = sculpt_arguments(
            "terrain/a.rterrain",
            &request(TerrainBrushMode::Terrace),
            1.0,
            2.0,
        );
        assert_eq!(terrace["mode"].as_str(), Some("terrace"));
        assert_eq!(terrace["step"].as_f64(), Some(3.5));
        assert_eq!(terrace["strength"].as_f64(), Some(0.5));
    }

    #[test]
    fn flatten_arguments_carry_the_target_height() {
        let mut request = request(TerrainBrushMode::Flatten);
        request.target_height = Some(12.0);
        let args = sculpt_arguments("terrain/a.rterrain", &request, 0.0, 0.0);
        assert_eq!(args["target_height"].as_f64(), Some(12.0));
    }
}
