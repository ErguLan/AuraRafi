//! Retained document for the dedicated Terrain brush cursor layer.
//!
//! The cursor moves on every pointer sample, so the document is intentionally
//! tiny: a canvas-filling transparent root plus the shared cursor node tree
//! from the terrain overlay. The host owns projection, caching and presentation.

use raf_core::config::Language;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiFlow, UiLayout, UiNode, UiNodeKind, UiStyle, UiSurface,
};

use crate::terrain_workspace::TerrainBrushCursor;

use super::brush_cursor;

const CURSOR_SURFACE_ID: &str = "editor.viewport.terrain.cursor";
const CURSOR_ROOT_ID: &str = "terrain.brush.cursor.layer";

/// Builds the isolated cursor document.
///
/// The root fills the canvas so absolute cursor positions stay
/// viewport-local, and the cursor node keeps the exact geometry, colors and
/// localized radius label used before the split.
pub fn build_terrain_cursor_surface(
    palette: StudioUiPalette,
    cursor: Option<&TerrainBrushCursor>,
    language: Language,
) -> UiSurface {
    let mut root = UiNode::new(CURSOR_ROOT_ID, UiNodeKind::Root)
        .with_class("terrain-cursor-layer")
        .with_layout(UiLayout::fill(UiFlow::None))
        .with_style(UiStyle::transparent());
    if cursor.is_some_and(|cursor| cursor.is_drawable()) {
        root = root.with_child(brush_cursor::build_brush_cursor_node(
            palette, cursor, language,
        ));
    }
    let mut surface = UiSurface::new(CURSOR_SURFACE_ID, palette, root);
    // The cursor shares the overlay style sheet so a class rule added for the
    // overlay applies to the dedicated layer too, instead of drifting.
    surface.style_sheet = super::styles::terrain_overlay_style_sheet(palette);
    surface
}
