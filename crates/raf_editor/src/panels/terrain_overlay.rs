//! Terrain viewport overlay: tool shelf, brush bar and brush cursor.
//!
//! The overlay is presentation only. It reads the workspace state and emits
//! typed commands; the domain commands and the undo history remain the owners
//! of the terrain data.

mod brush_bar;
mod brush_cursor;
mod cursor_host;
mod cursor_surface;
pub(crate) mod icons;
mod measure;
mod region;
mod styles;
#[cfg(test)]
mod tests;
mod tool_shelf;

use raf_core::config::Language;
use raf_render::api_graphic_basic::ui_surface::{StudioUiPalette, UiSurface};
use raf_ui::{UiFlow, UiLayout, UiNode, UiNodeKind, UiOverflow, UiSpacing};

use crate::terrain_workspace::{
    TerrainBrushCursor, TerrainBrushSettings, TerrainMeasureReport, TerrainPanelSection,
    TerrainRegionShapeKind, TerrainSaveState, TerrainTool,
};

pub use brush_bar::TERRAIN_BRUSH_BAR_LOCALE_KEYS;
pub(crate) use brush_bar::build_brush_details;
pub use cursor_host::TerrainCursorHost;
pub use cursor_surface::build_terrain_cursor_surface;
pub use tool_shelf::TERRAIN_TOOL_SHELF_LOCALE_KEYS;

/// Horizontal offset of the tool shelf, in logical pixels.
///
/// The viewport already owns a vertical rail on the left edge, so the terrain
/// shelf sits next to it instead of covering the transform tools.
pub const TERRAIN_TOOL_SHELF_OFFSET_X: f32 = 50.0;

/// Vertical offset of the tool shelf, in logical pixels.
pub const TERRAIN_TOOL_SHELF_OFFSET_Y: f32 = 56.0;

/// Vertical offset of the brush bar, in logical pixels.
pub const TERRAIN_BRUSH_BAR_OFFSET_Y: f32 = 10.0;

/// True when a viewport-local pointer is over the terrain tool shelf or the
/// brush bar. The sculpt input uses this guard so a click on the overlay never
/// sculpts the terrain behind it, even before the retained UI host reports the
/// hover.
pub fn overlay_ui_contains(
    section: TerrainPanelSection,
    sculpt_active: bool,
    tool: TerrainTool,
    viewport: [f32; 2],
    pointer: [f32; 2],
) -> bool {
    let point_in = |x: f32, y: f32, width: f32, height: f32| {
        pointer[0] >= x && pointer[0] <= x + width && pointer[1] >= y && pointer[1] <= y + height
    };
    if sculpt_active || section.is_sculpting() {
        let height = (viewport[1] - TERRAIN_TOOL_SHELF_OFFSET_Y).max(0.0);
        if point_in(
            TERRAIN_TOOL_SHELF_OFFSET_X,
            TERRAIN_TOOL_SHELF_OFFSET_Y,
            tool_shelf::TERRAIN_TOOL_SHELF_WIDTH,
            height,
        ) {
            return true;
        }
    }
    if section.is_sculpting() && tool.uses_brush_cursor() {
        let rect = brush_bar::brush_bar_rect(viewport[0]);
        if point_in(
            rect.x,
            rect.y,
            rect.width,
            rect.height,
        ) {
            return true;
        }
    }
    false
}

/// Screen-space region capture polyline.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TerrainRegionOverlay {
    pub points: Vec<[f32; 2]>,
    pub shape: TerrainRegionShapeKind,
    pub active: bool,
}

impl TerrainRegionOverlay {
    pub fn is_drawable(&self) -> bool {
        self.active && !self.points.is_empty()
    }
}

/// Screen-space measurement overlay.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TerrainMeasureOverlay {
    pub points: Vec<[f32; 2]>,
    pub report: Option<TerrainMeasureReport>,
    pub error: Option<String>,
    /// True while the Measure tool owns the measurement.
    pub active: bool,
}

impl TerrainMeasureOverlay {
    pub fn is_drawable(&self) -> bool {
        self.active && (!self.points.is_empty() || self.error.is_some())
    }
}

/// Read-only projection of the terrain workspace for the overlay.
#[derive(Debug, Clone)]
pub struct TerrainOverlayState {
    pub tool: TerrainTool,
    pub section: TerrainPanelSection,
    pub brush: TerrainBrushSettings,
    /// True while the workspace sculpt session is open.
    pub sculpt_active: bool,
    pub cursor: Option<TerrainBrushCursor>,
    pub region: TerrainRegionOverlay,
    pub measure: TerrainMeasureOverlay,
    pub save_state: TerrainSaveState,
    pub can_undo_stroke: bool,
    pub can_redo_stroke: bool,
    /// Entrance progress, 0..1. Motion hosts own the tween; the surface only
    /// reads the current sample.
    pub motion: f32,
    pub reduced_motion: bool,
    pub viewport: [f32; 2],
    /// Language used for every tooltip rendered by the overlay.
    pub language: Language,
}

impl Default for TerrainOverlayState {
    fn default() -> Self {
        Self {
            tool: TerrainTool::Select,
            section: TerrainPanelSection::Asset,
            brush: TerrainBrushSettings::default(),
            sculpt_active: false,
            cursor: None,
            region: TerrainRegionOverlay::default(),
            measure: TerrainMeasureOverlay::default(),
            save_state: TerrainSaveState::Idle,
            can_undo_stroke: false,
            can_redo_stroke: false,
            motion: 1.0,
            reduced_motion: false,
            viewport: [960.0, 540.0],
            language: Language::English,
        }
    }
}

impl TerrainOverlayState {
    /// True when the overlay should be presented at all.
    pub fn is_visible(&self) -> bool {
        self.sculpt_active
            || self.section.is_sculpting()
            || self.cursor.is_some()
            || self.region.is_drawable()
            || self.measure.is_drawable()
    }
}

/// Builds the terrain overlay for the current canvas rectangle.
pub fn build_terrain_overlay_surface(
    palette: StudioUiPalette,
    state: &TerrainOverlayState,
) -> UiSurface {
    let tokens = palette.tokens();
    let motion = if state.reduced_motion {
        1.0
    } else {
        state.motion.clamp(0.0, 1.0)
    };
    let mut root = UiNode::new("terrain.overlay.root", UiNodeKind::Overlay)
        .with_class("terrain-overlay")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: raf_ui::UiAlign::Stretch,
            padding: UiSpacing::same(0.0),
            overflow: UiOverflow::Visible,
            ..UiLayout::fill(UiFlow::Column)
        })
        .with_style(raf_ui::UiStyle {
            fill: [0, 0, 0, 0],
            border: [0, 0, 0, 0],
            border_width: 0.0,
            text: tokens.text,
            radius: 0.0,
            opacity: motion,
        });
    if state.sculpt_active || state.section.is_sculpting() {
        root = root.with_child(tool_shelf::build_tool_shelf(palette, state));
    }
    if state.section.is_sculpting() && state.tool.uses_brush_cursor() {
        root = root.with_child(brush_bar::build_brush_bar(palette, state));
    }
    root = root.with_child(region::build_region_overlay(palette, state));
    root = root.with_child(measure::build_measure_overlay(palette, state));
    // The brush cursor is deliberately absent from the workbench document:
    // it moves on every pointer sample and would force a full structural
    // workbench rebuild per move. It is presented by the dedicated retained
    // layer in `cursor_host`, which shares the same node builder.
    let mut surface = UiSurface::new("editor.viewport.terrain", palette, root);
    surface.style_sheet = styles::terrain_overlay_style_sheet(palette);
    surface
}
