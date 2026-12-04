//! Terrain workspace session state.
//!
//! The workspace is the editor-owned instrument state behind the Terrain
//! panel, the viewport tool shelf and the brush bar. It holds transient
//! interaction state only: the active tool, the brush configuration, the
//! region and measure drafts, the bounded thumbnail cache and the save status.
//!
//! Terrain and scene data stay authoritative in the domain crates. The
//! workspace never stores a second copy of the terrain.

mod brush;
mod cursor;
mod measure;
mod presets;
mod region;
mod section;
mod tools;

pub use brush::{
    erode_mode, noise_mode, sample_stroke_path, terrace_mode, BrushPreset, TerrainBrushSettings,
    TerrainSculptSettings, TERRAIN_BRUSH_DEFAULT_SIZE_M, TERRAIN_BRUSH_GRID_STEP_M,
    TERRAIN_BRUSH_MAX_NOISE_AMPLITUDE_M, TERRAIN_BRUSH_MAX_NOISE_FREQUENCY,
    TERRAIN_BRUSH_MAX_TERRACE_STEP_M, TERRAIN_BRUSH_MAX_SIZE_M,
    TERRAIN_BRUSH_MIN_NOISE_AMPLITUDE_M, TERRAIN_BRUSH_MIN_NOISE_FREQUENCY,
    TERRAIN_BRUSH_MIN_TERRACE_STEP_M, TERRAIN_BRUSH_MIN_SIZE_M, TERRAIN_BRUSH_NOISE_AMPLITUDE_M,
    TERRAIN_BRUSH_NOISE_FREQUENCY, TERRAIN_BRUSH_TERRACE_STEP_M,
    TERRAIN_SCULPT_METERS_PER_RADIUS,
};
pub use measure::{TerrainMeasurePoint, TerrainMeasureReport, TerrainMeasureState};
pub use cursor::{
    camera_right, cursor_from_hit, pixels_per_meter, project_to_viewport, TerrainBrushCursor,
    TERRAIN_CURSOR_INNER_SAMPLES, TERRAIN_CURSOR_OUTER_SAMPLES,
};
pub use presets::{
    generate_preview, preset_by_id, presets, thumbnail_image_key, thumbnail_image_key_with_hash,
    TerrainThumbnailCache, TerrainThumbnailState, TERRAIN_PRESET_THUMBNAIL_PX,
};
pub use region::{TerrainPolygonPoint, TerrainRegionDraft, TerrainRegionShapeKind};
pub use raf_core::terrain::{TerrainRegionBounds, TerrainRegionShape};
pub use section::TerrainPanelSection;
pub use tools::{TerrainTool, TerrainToolAvailability, TerrainToolGroup};

/// Persistence status shown by the brush bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerrainSaveState {
    /// Nothing is pending.
    Idle,
    /// Pages are being written.
    Saving,
    /// The last write completed.
    Saved,
    /// The last write failed.
    Failed,
}

impl TerrainSaveState {
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Idle => "terrain.save.idle",
            Self::Saving => "terrain.save.saving",
            Self::Saved => "terrain.save.saved",
            Self::Failed => "terrain.save.failed",
        }
    }
}

/// The Terrain Root of the open world, projected for the editor surfaces.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainRootInfo {
    pub node_id: raf_core::scene::SceneNodeId,
    pub name: String,
    pub asset: String,
}

/// Editor-owned terrain workspace state.
#[derive(Debug, Clone)]
pub struct TerrainWorkspaceState {
    tool: TerrainTool,
    brush: TerrainBrushSettings,
    sculpt: TerrainSculptSettings,
    section: TerrainPanelSection,
    sculpt_active: bool,
    region: TerrainRegionDraft,
    measure: TerrainMeasureState,
    thumbnails: TerrainThumbnailCache,
    save_state: TerrainSaveState,
    can_undo_stroke: bool,
    can_redo_stroke: bool,
    selected_preset: Option<String>,
}

impl Default for TerrainWorkspaceState {
    fn default() -> Self {
        Self {
            tool: TerrainTool::Select,
            brush: TerrainBrushSettings::default(),
            sculpt: TerrainSculptSettings::default(),
            section: TerrainPanelSection::Asset,
            sculpt_active: false,
            region: TerrainRegionDraft::default(),
            measure: TerrainMeasureState::default(),
            thumbnails: TerrainThumbnailCache::default(),
            save_state: TerrainSaveState::Idle,
            can_undo_stroke: false,
            can_redo_stroke: false,
            selected_preset: None,
        }
    }
}

impl TerrainWorkspaceState {
    pub fn tool(&self) -> TerrainTool {
        self.tool
    }

    /// Activates a tool. The availability gate stays in place so an editor
    /// only tool can never be mistaken for a mutation.
    pub fn set_tool(&mut self, tool: TerrainTool) -> bool {
        if self.tool == tool {
            return false;
        }
        if !tool.availability().is_enabled() {
            return false;
        }
        self.tool = tool;
        true
    }

    pub fn brush(&self) -> &TerrainBrushSettings {
        &self.brush
    }

    pub fn brush_mut(&mut self) -> &mut TerrainBrushSettings {
        &mut self.brush
    }

    pub fn sculpt_settings(&self) -> &TerrainSculptSettings {
        &self.sculpt
    }

    pub fn sculpt_settings_mut(&mut self) -> &mut TerrainSculptSettings {
        &mut self.sculpt
    }

    pub fn section(&self) -> TerrainPanelSection {
        self.section
    }

    pub fn set_section(&mut self, section: TerrainPanelSection) -> bool {
        if self.section == section {
            return false;
        }
        self.section = section;
        true
    }

    pub fn sculpt_active(&self) -> bool {
        self.sculpt_active
    }

    /// Enters the sculpt session. The session is what reveals the tool shelf
    /// and the brush bar over the viewport.
    pub fn enter_sculpt(&mut self) -> bool {
        if self.sculpt_active {
            return false;
        }
        self.sculpt_active = true;
        if self.tool == TerrainTool::Select {
            self.tool = TerrainTool::Raise;
        }
        true
    }

    pub fn exit_sculpt(&mut self) -> bool {
        if !self.sculpt_active {
            return false;
        }
        self.sculpt_active = false;
        self.tool = TerrainTool::Select;
        true
    }

    pub fn toggle_sculpt(&mut self) -> bool {
        if self.sculpt_active {
            self.exit_sculpt();
        } else {
            self.enter_sculpt();
        }
        true
    }

    pub fn region(&self) -> &TerrainRegionDraft {
        &self.region
    }

    pub fn region_mut(&mut self) -> &mut TerrainRegionDraft {
        &mut self.region
    }

    pub fn measure(&self) -> &TerrainMeasureState {
        &self.measure
    }

    pub fn measure_mut(&mut self) -> &mut TerrainMeasureState {
        &mut self.measure
    }

    /// True when the active tool is the region capture tool and the draft
    /// expects a polyline instead of a rectangle.
    pub fn region_capture_active(&self) -> bool {
        self.tool.is_region_capture() && self.region.is_capture_shape()
    }

    /// True when the active tool measures terrain hits.
    pub fn measure_active(&self) -> bool {
        self.tool == TerrainTool::Measure
    }

    pub fn thumbnails(&self) -> &TerrainThumbnailCache {
        &self.thumbnails
    }

    pub fn thumbnails_mut(&mut self) -> &mut TerrainThumbnailCache {
        &mut self.thumbnails
    }

    pub fn save_state(&self) -> TerrainSaveState {
        self.save_state
    }

    pub fn set_save_state(&mut self, state: TerrainSaveState) -> bool {
        if self.save_state == state {
            return false;
        }
        self.save_state = state;
        true
    }

    pub fn can_undo_stroke(&self) -> bool {
        self.can_undo_stroke
    }

    pub fn can_redo_stroke(&self) -> bool {
        self.can_redo_stroke
    }

    pub fn set_stroke_history(&mut self, can_undo: bool, can_redo: bool) -> bool {
        if self.can_undo_stroke == can_undo && self.can_redo_stroke == can_redo {
            return false;
        }
        self.can_undo_stroke = can_undo;
        self.can_redo_stroke = can_redo;
        true
    }

    pub fn selected_preset(&self) -> Option<&str> {
        self.selected_preset.as_deref()
    }

    pub fn set_selected_preset(&mut self, preset_id: Option<String>) -> bool {
        if self.selected_preset.as_deref() == preset_id.as_deref() {
            return false;
        }
        self.selected_preset = preset_id;
        true
    }

    /// Drops the armed relief stamp without changing the active brush.
    pub fn clear_selected_preset(&mut self) -> bool {
        self.set_selected_preset(None)
    }

    /// Relief preset armed for the next stamp, when any.
    pub fn stamp_preset(&self) -> Option<&str> {
        self.selected_preset.as_deref()
    }

    /// True when the next terrain click applies one relief stamp instead of a
    /// continuous brush stroke.
    pub fn stamp_armed(&self) -> bool {
        self.selected_preset.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entering_sculpt_selects_a_sculpting_tool() {
        let mut workspace = TerrainWorkspaceState::default();
        assert!(workspace.enter_sculpt());
        assert!(workspace.sculpt_active());
        assert_eq!(workspace.tool(), TerrainTool::Raise);
        assert!(workspace.exit_sculpt());
        assert_eq!(workspace.tool(), TerrainTool::Select);
    }

    #[test]
    fn region_and_measure_tools_can_be_activated() {
        let mut workspace = TerrainWorkspaceState::default();
        assert!(workspace.set_tool(TerrainTool::Region));
        assert_eq!(workspace.tool(), TerrainTool::Region);
        assert!(workspace.set_tool(TerrainTool::Measure));
        assert_eq!(workspace.tool(), TerrainTool::Measure);
        assert!(workspace.set_tool(TerrainTool::Noise));
        assert_eq!(workspace.tool(), TerrainTool::Noise);
    }

    #[test]
    fn selecting_a_relief_preset_arms_exactly_one_stamp_state() {
        let mut workspace = TerrainWorkspaceState::default();
        assert!(!workspace.stamp_armed());
        assert!(workspace.set_selected_preset(Some("mountain".to_string())));
        assert!(workspace.stamp_armed());
        assert_eq!(workspace.stamp_preset(), Some("mountain"));
        assert!(workspace.clear_selected_preset());
        assert!(!workspace.stamp_armed());
    }

    #[test]
    fn capture_and_measure_state_start_empty() {
        let workspace = TerrainWorkspaceState::default();
        assert!(!workspace.region_capture_active());
        assert!(workspace.region().points().is_empty());
        assert!(!workspace.measure_active());
        assert!(workspace.measure().is_empty());
    }
}
