//! Dedicated retained host for the Terrain brush cursor.
//!
//! The cursor follows every pointer sample. Presenting it inside the workbench
//! surface used to bump the structural revision and rebuild the whole shell
//! (surfaces, controls and inspector drafts) per move. The cursor now owns an
//! isolated retained host, composited over the canvas through
//! `compositor_layers` exactly like the viewport compass: only the tiny cursor
//! document is rebuilt, while the workbench surface, the retained scene packet
//! and the transient overlay packet stay cached.
//!
//! The document lives in `cursor_surface` and reuses
//! `brush_cursor::build_brush_cursor_node`, so the dedicated layer and the
//! overlay document cannot drift apart visually.

use raf_core::config::Language;
use raf_render::api_graphic_basic::ui_surface::{
    DirectUiSurfaceHost, NativeGraphicsContext, StudioUiPalette,
};
use raf_render::api_graphic_basic::EditorUiLayer;

use crate::editor_layout::EditorRect;
use crate::terrain_workspace::TerrainBrushCursor;

use super::cursor_surface::build_terrain_cursor_surface;

/// Retained host for the dedicated terrain cursor layer.
pub struct TerrainCursorHost {
    rect: EditorRect,
    host: DirectUiSurfaceHost,
    active: bool,
    last_key: Option<CursorHostKey>,
}

type CursorHostKey = (
    StudioUiPalette,
    EditorRect,
    Option<TerrainBrushCursor>,
    Language,
    bool,
);

impl TerrainCursorHost {
    pub fn new(graphics: &NativeGraphicsContext<'_>, palette: StudioUiPalette) -> Self {
        Self {
            rect: EditorRect::default(),
            host: graphics.create_ui_host(
                build_terrain_cursor_surface(palette, None, Language::English),
                [0, 0, 0, 0],
            ),
            active: false,
            last_key: None,
        }
    }

    /// Projects the host onto the canvas and rebuilds only the cursor
    /// document when its geometry, palette or label actually changed.
    pub fn sync(
        &mut self,
        palette: StudioUiPalette,
        canvas: EditorRect,
        cursor: Option<TerrainBrushCursor>,
        language: Language,
        enabled: bool,
    ) {
        let drawable = cursor.is_some_and(|cursor| cursor.is_drawable());
        let active = enabled && drawable;
        let rect = if active {
            canvas
        } else {
            EditorRect::default()
        };
        let key = (palette, rect, cursor, language, active);
        self.rect = rect;
        self.active = active;
        if self.last_key == Some(key) {
            return;
        }
        self.last_key = Some(key);
        self.host.set_surface(build_terrain_cursor_surface(
            palette,
            cursor.as_ref().filter(|_| active),
            language,
        ));
    }

    pub fn set_environment(&mut self, environment: raf_ui::UiEnvironment) {
        self.host.set_environment(environment);
    }

    pub fn active(&self) -> bool {
        self.active
    }

    pub fn compositor_layer(
        &mut self,
        scale_factor: f32,
        target_size: [u32; 2],
    ) -> EditorUiLayer<'_> {
        EditorUiLayer {
            host: &mut self.host,
            target_rect: self.rect.to_physical(scale_factor, target_size),
            logical_size: self.rect.logical_size(),
            raster_scale: scale_factor.max(1.0),
        }
    }
}
