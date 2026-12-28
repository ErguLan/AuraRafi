//! Native, backend-neutral Game viewport controller.
//!
//! This is the native interaction path for the editor viewport.
//! It owns camera/tool/selection gestures and records a renderer-owned gizmo;
//! window placement, RafUI chrome, and final presentation stay outside.

use glam::{Mat4, Quat, Vec3};
use raf_core::config::EngineSettings;
use raf_core::project::{EditorViewMode, GeometryDetailMode, ProjectSettings, TextureQualityMode};
use raf_core::scene::vehicle::VehicleTelemetry;
use raf_core::scene::{SceneGraph, SceneNodeId};
use raf_core::terrain::ChunkCoord;
use raf_core::{InputKey, InputOwner, InputRouter, InputSnapshot, PointerButton};
use raf_player::terrain_frame::TerrainFrameCache;
use raf_render::api_graphic_basic::command_list::{BasicLine, BasicScreenTriangle};
use raf_render::api_graphic_basic::device::SceneFrameOutput;
use raf_render::bridge::{
    try_capture_camera, try_capture_gizmo, try_capture_viewport_tool, GizmoRenderSpec,
    MeshSelectMode, RenderRuntime, ViewportBridge, ViewportInputFrame, ViewportInputRect,
    ViewportNavigationConfig, ViewportPointerInput,
};
use raf_render::gizmo::{GizmoAxis, GizmoMode};
use raf_render::particles::ParticleRenderOptions;
use raf_render::render_config::RenderConfig;
use raf_render::scene_renderer::{RenderOptions, SceneRenderFrame, GRID_Y};
use raf_render::WorldStreamConfig;
use raf_runtime::terrain::{RuntimeTerrainPageEdit, RuntimeTerrainSet, TerrainAssetRaycast};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::building_mode::{self, Aabb};
use crate::commands::game::GameViewportPort;
use crate::panels::viewport_compass::ViewportCompassTarget;

/// Ctrl-held translation quantum inherited from the single-axis gizmo path.
const CTRL_TRANSLATE_SNAP: f32 = 1.0;
/// Ctrl-held scale quantum inherited from the single-axis gizmo path.
const CTRL_SCALE_SNAP: f32 = 0.5;
/// Rotation snap shared by Ctrl holds and the Organized building style.
const ROTATE_SNAP_STEP: f32 = std::f32::consts::PI / 12.0;
/// Editor terrain streaming cadence. UI frames may run much faster; the
/// runtime keeps its own two-page-per-update budget, so the viewport only
/// advances terrain at a bounded rate instead of on every pointer event.
const TERRAIN_PREVIEW_UPDATE_INTERVAL: Duration = Duration::from_millis(100);

/// Maximum distance of an editor terrain raycast, in meters.
const TERRAIN_RAYCAST_DISTANCE_M: f32 = 20_000.0;

#[derive(Debug, Clone, Copy)]
struct GestureMover {
    id: SceneNodeId,
    start_pos: Vec3,
    start_scale: Vec3,
    start_rotation: Vec3,
}

/// Pre-gesture state for every transformable selection member. All organized
/// building resolution recomputes final transforms from these starts so a
/// clamped frame never accumulates drift.
#[derive(Debug, Clone)]
struct GestureStart {
    movers: Vec<GestureMover>,
    /// Rotation/uniform-scale pivot: selection centroid for groups, the node
    /// itself for single selections.
    pivot: Vec3,
    /// Union world AABB over every solid under the movers at capture time.
    /// `None` when the selection carries no blocking geometry (empties).
    start_union: Option<Aabb>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NativeViewportMode {
    View2d,
    #[default]
    View3d,
}

impl NativeViewportMode {
    pub const fn editor_view(self) -> EditorViewMode {
        match self {
            Self::View2d => EditorViewMode::View2d,
            Self::View3d => EditorViewMode::View3d,
        }
    }
}

impl From<EditorViewMode> for NativeViewportMode {
    fn from(mode: EditorViewMode) -> Self {
        match mode {
            EditorViewMode::View2d => Self::View2d,
            EditorViewMode::View3d => Self::View3d,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NativeViewportRenderStyle {
    #[default]
    Solid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NativeViewportEditMode {
    #[default]
    Object,
    /// Focused Tab Mode topology editing. Everything outside the edited mesh
    /// is dimmed and entity selection is locked to that node.
    Mesh,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NativeViewportUpdate {
    pub scene_changed: bool,
    pub selection_changed: bool,
    pub gesture_finished: bool,
    pub needs_redraw: bool,
    /// True while the camera has a persistent navigation input (keyboard fly
    /// keys or a held orbit/pan button). The runtime uses this to keep frames
    /// flowing even when the OS emits no repeated key event.
    pub camera_motion: bool,
    /// Tab Mode lifecycle edges, consumed by the presentation layer to show
    /// the controls hint once instead of every frame.
    pub mesh_session_started: bool,
    pub mesh_session_finished: bool,
    pub mesh_session_cancelled: bool,
}

#[derive(Debug, Clone)]
struct FreeDragMember {
    id: SceneNodeId,
    local_start: Vec3,
}

#[derive(Debug, Clone)]
struct FreeDragGesture {
    pointer_start: [f32; 2],
    plane_origin: Vec3,
    members: Vec<FreeDragMember>,
    moved: bool,
}

pub struct NativeGameViewportController {
    pub mode: NativeViewportMode,
    pub render_style: NativeViewportRenderStyle,
    pub edit_mode: NativeViewportEditMode,
    pub edit_notice: bool,
    /// Constrained axis while dragging mesh vertices (0=X, 1=Y, 2=Z).
    pub mesh_axis: Option<usize>,
    /// Short human-readable status for the Tab Mode toolbar.
    pub mesh_status: Option<String>,
    /// Entity camera used as the live viewport viewpoint.
    pub look_through: Option<SceneNodeId>,
    pub(crate) placement_notice: Option<&'static str>,
    pub(crate) placement: Option<crate::authoring_placement::AssetPlacement>,
    pub selected: Vec<SceneNodeId>,
    pub grid_visible: bool,
    pub snap_to_grid: bool,
    pub grid_spacing: f32,
    pub grid_load_distance: f32,
    pub show_labels: bool,
    pub solid_show_surface_edges: bool,
    pub solid_xray_mode: bool,
    pub solid_face_tonality: bool,
    pub lighting_preview_neutral: bool,
    pub(crate) studio_environment: Option<raf_core::environment::EnvironmentSettings>,
    pub invert_mouse_x: bool,
    pub invert_mouse_y: bool,
    pub invert_ws: bool,
    pub focus_lock_enabled: bool,
    pub move_sensitivity: f32,
    pub rotate_sensitivity: f32,
    pub scale_sensitivity: f32,
    pub wasd_speed: f32,
    pub wasd_speed_boost: f32,
    pub uniform_scale_by_default: bool,
    /// Engine setting: render and honor the gizmo while several entities are
    /// selected. When false the gizmo stays single-selection only.
    pub multi_select_gizmo_enabled: bool,
    /// Percentage of distance-based gizmo growth. Zero keeps a fixed handle
    /// size; one hundred restores the full camera-distance response.
    pub gizmo_growth_scale: f32,
    /// Global editor-only particle preview controls.
    pub particle_preview: raf_core::scene::ParticlePreviewSettings,
    /// Last accepted viewport delta used by particle simulation.
    pub last_frame_seconds: f32,
    /// True while the camera is being orbited, panned, zoomed or flown. Editor
    /// overlays whose screen geometry depends on the camera are suppressed for
    /// these frames so the retained AGB scene packet can be reused.
    pub camera_navigation_active: bool,
    /// Keeps navigation sticky through brief input gaps (key repeat, focus
    /// reconciliation) so gizmos/helpers do not flicker and force a full scene
    /// packet rebuild in the middle of a gesture.
    navigation_grace_seconds: f32,
    /// Project building style: quantized, collision-aware authoring.
    pub building_organized: bool,
    /// Fixed metric quantum used by the organized style (meters).
    pub building_snap_step: f32,
    render_config: RenderConfig,
    geometry_detail: GeometryDetailMode,
    texture_quality: TextureQualityMode,
    scene_packet_reuse: bool,
    world_stream_config: WorldStreamConfig,
    /// Project root used to resolve `.rterrain` documents for the preview.
    project_root: Option<PathBuf>,
    /// Read-only streaming view owned by the editor viewport. The runtime keeps
    /// page generation inside its own per-update budget; this controller only
    /// decides when prepare/update ticks are allowed to run.
    terrain_preview: RuntimeTerrainSet,
    terrain_frame_cache: TerrainFrameCache,
    /// Identity of the terrain nodes and project root that produced the current
    /// preview. A change triggers a fresh prepare before the next update tick.
    terrain_signature: Option<u64>,
    terrain_last_update: Option<Instant>,
    terrain_brush: Option<(crate::terrain_workspace::TerrainBrushCursor, [f32; 2])>,
    bridge: ViewportBridge,
    free_drag: Option<FreeDragGesture>,
    scene_edit_snapshot: Option<SceneGraph>,
    completed_scene_edit_snapshot: Option<SceneGraph>,
    /// Scene state captured when Tab Mode opened. Escape restores it; Apply
    /// keeps the live document and discards it.
    mesh_entry_snapshot: Option<SceneGraph>,
    mesh_last_exit_cancelled: bool,
    mesh_last_secondary_click: Option<(f64, [f32; 2])>,
    viewport_active: bool,
    gesture_start: Option<GestureStart>,
    /// True when the latest organized-resolution frame had to back the
    /// gesture off against a wall. Drives the contact outline overlay.
    collision_contact: bool,
    camera_helper_pixel_scale: f32,
    camera_helpers: raf_render::bridge::camera_helpers::CameraHelperCache,
    /// Transient navigation debug geometry owned by the editor session. These
    /// lines are replaced before each canvas render and are never serialized.
    navigation_debug_lines: Vec<BasicLine>,
    navigation_agent_lines: Vec<BasicLine>,
    /// Session-only visibility flag mirrored from the navigation debug command.
    pub navigation_debug_visible: bool,
    /// Reused wheel/suspension gizmo batch for selected vehicle components.
    vehicle_gizmo_lines: Vec<BasicLine>,
    /// Optional runtime telemetry supplied by the host for wheel coloring.
    vehicle_telemetry: Vec<VehicleTelemetry>,
}

impl Default for NativeGameViewportController {
    fn default() -> Self {
        Self {
            mode: NativeViewportMode::View3d,
            render_style: NativeViewportRenderStyle::Solid,
            edit_mode: NativeViewportEditMode::Object,
            edit_notice: false,
            mesh_axis: None,
            mesh_status: None,
            look_through: None,
            placement_notice: None,
            placement: None,
            selected: Vec::new(),
            grid_visible: true,
            snap_to_grid: true,
            grid_spacing: 1.0,
            grid_load_distance: 15.0,
            show_labels: true,
            solid_show_surface_edges: false,
            solid_xray_mode: false,
            solid_face_tonality: true,
            lighting_preview_neutral: false,
            studio_environment: None,
            invert_mouse_x: false,
            invert_mouse_y: true,
            invert_ws: false,
            focus_lock_enabled: true,
            move_sensitivity: 3.5,
            rotate_sensitivity: 3.5,
            scale_sensitivity: 3.5,
            wasd_speed: 1.0,
            wasd_speed_boost: 1.0,
            uniform_scale_by_default: false,
            multi_select_gizmo_enabled: true,
            gizmo_growth_scale: 0.0,
            building_organized: false,
            building_snap_step: 1.0,
            render_config: RenderConfig::editor_lightweight(),
            particle_preview: Default::default(),
            last_frame_seconds: 1.0 / 60.0,
            camera_navigation_active: false,
            navigation_grace_seconds: 0.0,
            geometry_detail: GeometryDetailMode::Adaptive,
            texture_quality: TextureQualityMode::Adaptive,
            scene_packet_reuse: true,
            world_stream_config: WorldStreamConfig::default(),
            project_root: None,
            terrain_preview: RuntimeTerrainSet::default(),
            terrain_frame_cache: TerrainFrameCache::default(),
            terrain_signature: None,
            terrain_last_update: None,
            terrain_brush: None,
            bridge: ViewportBridge::default(),
            free_drag: None,
            scene_edit_snapshot: None,
            completed_scene_edit_snapshot: None,
            mesh_entry_snapshot: None,
            mesh_last_exit_cancelled: false,
            mesh_last_secondary_click: None,
            viewport_active: true,
            gesture_start: None,
            collision_contact: false,
            camera_helper_pixel_scale: 1.0,
            camera_helpers: Default::default(),
            navigation_debug_lines: Vec::new(),
            navigation_agent_lines: Vec::new(),
            navigation_debug_visible: false,
            vehicle_gizmo_lines: Vec::new(),
            vehicle_telemetry: Vec::new(),
        }
    }
}

mod authoring;
mod camera;
mod drag;
mod gestures;
mod helpers;
mod input;
mod port;
mod scene_frame;
mod settings;
mod terrain;
mod tools;

use helpers::*;

#[cfg(test)]
mod tests;
