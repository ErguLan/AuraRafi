//! Retained RafUI document for the Terrain authoring panel.
//!
//! The panel is one instrument surface with five sections: Asset, Sculpt,
//! Paint, Region and Debug. It is a projection of the terrain runtime plus
//! local drafts; every mutation is emitted as a typed command and the panel
//! never opens a page file or starts a worker.

mod hierarchy;
mod layers;
mod presets;
mod region;
mod sections;
mod styles;
#[cfg(test)]
mod tests;
mod widgets;

use raf_core::i18n::t;
use raf_core::Language;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiLayout, UiNode, UiNodeKind,
    UiOverflow, UiScrollAxis, UiSizeMode, UiSpacing, UiSurface, UiTextOverflow, UiTextStyle,
};

use crate::terrain_authoring::TerrainRuntimeView;
use crate::terrain_job::{TerrainJobPhase, TerrainJobStatus};
use crate::terrain_workspace::{
    TerrainMeasureState, TerrainPolygonPoint, TerrainRegionBounds, TerrainRegionShapeKind,
    TerrainSculptSettings, TerrainThumbnailCache, TerrainTool,
};

pub use crate::terrain_workspace::TerrainPanelSection;

pub use hierarchy::{build_terrain_hierarchy, TerrainHierarchyRegion, TerrainHierarchyRow};
pub use layers::TerrainLayerStackEntry;
pub use presets::build_preset_grid;
pub use styles::terrain_style_sheet;
pub use widgets::{action_button, column, note_line, number_field, row, stat_line};

/// Rows rendered for the authored layer selector.
pub const TERRAIN_VISIBLE_LAYERS: usize = 8;

/// Local drafts plus the latest runtime projection.
#[derive(Clone, Debug)]
pub struct TerrainPanelHost {
    section: TerrainPanelSection,
    reference: String,
    reference_dirty: bool,
    seed: u64,
    lod_bias: f32,
    view_distance_m: f32,
    size_m: f32,
    chunk_size_m: f32,
    resolution_m: f32,
    height_scale_m: f32,
    base_height_m: f32,
    overwrite: bool,
    brush_x: Option<f32>,
    brush_z: Option<f32>,
    radius_m: f32,
    strength: f32,
    target_height_m: Option<f32>,
    layer: usize,
    lod: u8,
    dry_run: bool,
    road_json: String,
    layer_stack: Vec<TerrainLayerStackEntry>,
    paint_eraser: bool,
    region_shape: TerrainRegionShapeKind,
    region_selection: Option<String>,
    region_bounds: TerrainRegionBounds,
    selected_preset: Option<String>,
    runtime: TerrainRuntimeView,
}

impl Default for TerrainPanelHost {
    fn default() -> Self {
        let (size_m, chunk_size_m, resolution_m, height_scale_m, base_height_m) =
            crate::terrain_panel::default_create_values();
        Self {
            section: TerrainPanelSection::Asset,
            reference: String::new(),
            reference_dirty: false,
            seed: 0,
            lod_bias: 0.0,
            view_distance_m: 1024.0,
            size_m,
            chunk_size_m,
            resolution_m,
            height_scale_m,
            base_height_m,
            overwrite: false,
            brush_x: None,
            brush_z: None,
            radius_m: 8.0,
            strength: 0.5,
            target_height_m: None,
            layer: 0,
            lod: 0,
            dry_run: false,
            road_json: String::new(),
            layer_stack: Vec::new(),
            paint_eraser: false,
            region_shape: TerrainRegionShapeKind::Rectangle,
            region_selection: None,
            region_bounds: TerrainRegionBounds::default(),
            selected_preset: None,
            runtime: TerrainRuntimeView::default(),
        }
    }
}

impl TerrainPanelHost {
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

    pub fn reference(&self) -> &str {
        &self.reference
    }

    pub fn set_reference(&mut self, reference: impl Into<String>) {
        self.reference = reference.into();
        self.reference_dirty = true;
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn set_seed(&mut self, seed: u64) -> bool {
        if self.seed == seed {
            return false;
        }
        self.seed = seed;
        true
    }

    pub fn lod_bias(&self) -> f32 {
        self.lod_bias
    }

    pub fn set_lod_bias(&mut self, value: f32) -> bool {
        if (self.lod_bias - value).abs() <= f32::EPSILON {
            return false;
        }
        self.lod_bias = value;
        true
    }

    pub fn view_distance_m(&self) -> f32 {
        self.view_distance_m
    }

    pub fn set_view_distance_m(&mut self, value: f32) -> bool {
        if (self.view_distance_m - value).abs() <= f32::EPSILON {
            return false;
        }
        self.view_distance_m = value;
        true
    }

    pub fn size_m(&self) -> f32 {
        self.size_m
    }

    pub fn set_size_m(&mut self, value: f32) -> bool {
        if (self.size_m - value).abs() <= f32::EPSILON {
            return false;
        }
        self.size_m = value;
        true
    }

    pub fn chunk_size_m(&self) -> f32 {
        self.chunk_size_m
    }

    pub fn set_chunk_size_m(&mut self, value: f32) -> bool {
        if (self.chunk_size_m - value).abs() <= f32::EPSILON {
            return false;
        }
        self.chunk_size_m = value;
        true
    }

    pub fn resolution_m(&self) -> f32 {
        self.resolution_m
    }

    pub fn set_resolution_m(&mut self, value: f32) -> bool {
        if (self.resolution_m - value).abs() <= f32::EPSILON {
            return false;
        }
        self.resolution_m = value;
        true
    }

    pub fn height_scale_m(&self) -> f32 {
        self.height_scale_m
    }

    pub fn set_height_scale_m(&mut self, value: f32) -> bool {
        if (self.height_scale_m - value).abs() <= f32::EPSILON {
            return false;
        }
        self.height_scale_m = value;
        true
    }

    pub fn base_height_m(&self) -> f32 {
        self.base_height_m
    }

    pub fn set_base_height_m(&mut self, value: f32) -> bool {
        if (self.base_height_m - value).abs() <= f32::EPSILON {
            return false;
        }
        self.base_height_m = value;
        true
    }

    pub fn overwrite(&self) -> bool {
        self.overwrite
    }

    pub fn set_overwrite(&mut self, value: bool) -> bool {
        if self.overwrite == value {
            return false;
        }
        self.overwrite = value;
        true
    }

    pub fn brush_x(&self) -> Option<f32> {
        self.brush_x
    }

    pub fn brush_z(&self) -> Option<f32> {
        self.brush_z
    }

    pub fn set_brush_x(&mut self, value: Option<f32>) -> bool {
        if self.brush_x == value {
            return false;
        }
        self.brush_x = value;
        true
    }

    pub fn set_brush_z(&mut self, value: Option<f32>) -> bool {
        if self.brush_z == value {
            return false;
        }
        self.brush_z = value;
        true
    }

    pub fn radius_m(&self) -> f32 {
        self.radius_m
    }

    pub fn set_radius_m(&mut self, value: f32) -> bool {
        if (self.radius_m - value).abs() <= f32::EPSILON {
            return false;
        }
        self.radius_m = value;
        true
    }

    pub fn strength(&self) -> f32 {
        self.strength
    }

    pub fn set_strength(&mut self, value: f32) -> bool {
        if (self.strength - value).abs() <= f32::EPSILON {
            return false;
        }
        self.strength = value;
        true
    }

    pub fn target_height_m(&self) -> Option<f32> {
        self.target_height_m
    }

    pub fn set_target_height_m(&mut self, value: Option<f32>) -> bool {
        if self.target_height_m == value {
            return false;
        }
        self.target_height_m = value;
        true
    }

    pub fn layer(&self) -> usize {
        self.layer
    }

    pub fn set_layer(&mut self, layer: usize) -> bool {
        if self.layer == layer {
            return false;
        }
        self.layer = layer;
        true
    }

    pub fn lod(&self) -> u8 {
        self.lod
    }

    pub fn set_lod(&mut self, lod: u8) -> bool {
        if self.lod == lod {
            return false;
        }
        self.lod = lod;
        true
    }

    pub fn dry_run(&self) -> bool {
        self.dry_run
    }

    pub fn set_dry_run(&mut self, value: bool) -> bool {
        if self.dry_run == value {
            return false;
        }
        self.dry_run = value;
        true
    }

    pub fn road_json(&self) -> &str {
        &self.road_json
    }

    pub fn set_road_json(&mut self, json: impl Into<String>) {
        self.road_json = json.into();
    }

    pub fn paint_eraser(&self) -> bool {
        self.paint_eraser
    }

    pub fn set_paint_eraser(&mut self, value: bool) -> bool {
        if self.paint_eraser == value {
            return false;
        }
        self.paint_eraser = value;
        true
    }

    pub fn layer_stack(&self) -> &[TerrainLayerStackEntry] {
        &self.layer_stack
    }

    pub fn set_layer_visible(&mut self, index: usize, visible: bool) -> bool {
        let entry = self.layer_stack_entry(index);
        if entry.visible == visible {
            return false;
        }
        entry.visible = visible;
        true
    }

    pub fn set_layer_locked(&mut self, index: usize, locked: bool) -> bool {
        let entry = self.layer_stack_entry(index);
        if entry.locked == locked {
            return false;
        }
        entry.locked = locked;
        true
    }

    pub fn region_selection(&self) -> Option<&str> {
        self.region_selection.as_deref()
    }

    pub fn set_region_selection(&mut self, region: Option<String>) -> bool {
        if self.region_selection.as_deref() == region.as_deref() {
            return false;
        }
        self.region_selection = region;
        true
    }

    pub fn region_shape(&self) -> TerrainRegionShapeKind {
        self.region_shape
    }

    pub fn set_region_shape(&mut self, shape: TerrainRegionShapeKind) -> bool {
        if self.region_shape == shape {
            return false;
        }
        self.region_shape = shape;
        true
    }

    pub fn region_bounds(&self) -> TerrainRegionBounds {
        self.region_bounds
    }

    pub fn set_region_bounds(&mut self, bounds: TerrainRegionBounds) -> bool {
        if self.region_bounds == bounds {
            return false;
        }
        self.region_bounds = bounds;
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

    pub fn runtime(&self) -> &TerrainRuntimeView {
        &self.runtime
    }

    /// Merges a fresh runtime projection and adopts a discovered reference
    /// while the path field is not being edited.
    pub fn apply_runtime(&mut self, view: TerrainRuntimeView) -> bool {
        if !self.reference_dirty && !view.reference.is_empty() {
            self.reference = view.reference.clone();
        }
        let changed = self.runtime != view;
        if changed {
            self.runtime = view;
        }
        changed
    }

    fn layer_stack_entry(&mut self, index: usize) -> &mut TerrainLayerStackEntry {
        while self.layer_stack.len() <= index {
            self.layer_stack.push(TerrainLayerStackEntry::default());
        }
        &mut self.layer_stack[index]
    }
}

/// Presentation inputs of the Terrain panel.
///
/// The panel never owns the workspace state: it receives the active tool and
/// the bounded thumbnail cache so it can project them without duplicating
/// them.
pub struct TerrainPanelView<'a> {
    pub host: &'a TerrainPanelHost,
    pub tool: TerrainTool,
    pub thumbnails: &'a TerrainThumbnailCache,
    /// Captured terrain-local polygon/lasso points owned by the workspace.
    pub region_points: &'a [TerrainPolygonPoint],
    /// Measure tool state owned by the workspace.
    pub measure: &'a TerrainMeasureState,
    /// Mode-specific sculpt parameters owned by the workspace.
    pub sculpt: &'a TerrainSculptSettings,
    pub brush: crate::terrain_workspace::TerrainBrushSettings,
    pub language: Language,
}

/// Builds the Terrain panel document.
pub fn build_terrain_surface(
    palette: StudioUiPalette,
    view: &TerrainPanelView<'_>,
    width: f32,
    height: f32,
) -> UiSurface {
    let host = view.host;
    let tool = view.tool;
    let language = view.language;
    let mut root = UiNode::new("terrain.panel.root", UiNodeKind::Panel)
        .with_class("bottom-panel")
        .with_layout(UiLayout::fill(UiFlow::Column))
        .with_style(palette.panel_style());
    root = root.with_child(header(palette, host, tool, width, language));
    root = root.with_child(
        UiNode::scroll_view("terrain.panel.body", UiScrollAxis::Vertical)
            .with_class("terrain-panel-scroll")
            .with_layout(UiLayout {
                flow: UiFlow::Column,
                align_items: UiAlign::Stretch,
                gap: 6.0,
                padding: UiSpacing::same(8.0),
                overflow: UiOverflow::ScrollY,
                grow: 1.0,
                ..UiLayout::default()
            })
            .with_child(sections::build_section(
                palette,
                view,
                width,
                height,
            ))
            .with_child(error_line(palette, host, language)),
    );
    let mut surface = UiSurface::new("editor.bottom.terrain", palette, root);
    surface.style_sheet = styles::terrain_style_sheet(palette);
    surface
}

fn header(
    palette: StudioUiPalette,
    host: &TerrainPanelHost,
    tool: TerrainTool,
    width: f32,
    language: Language,
) -> UiNode {
    let tokens = palette.tokens();
    let compact = width < 620.0;
    let mut header = UiNode::new("terrain.panel.header", UiNodeKind::Toolbar)
        .with_class("terrain-header")
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 2.0,
            padding: UiSpacing::xy(4.0, 2.0),
            overflow: UiOverflow::Clip,
            ..UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)
        });
    for section in TerrainPanelSection::ALL {
        let active = host.section == section;
        header = header.with_child(
            UiNode::new(
                format!("terrain.panel.section.{}", section.slug()),
                UiNodeKind::Button,
            )
            .with_class(if active {
                "bottom-tab bottom-tab-active"
            } else {
                "bottom-tab"
            })
            .with_layout(
                UiLayout::fixed(if compact { 64.0 } else { 88.0 }, 26.0).with_text_safe_area(true),
            )
            .with_text_key(section.label_key())
            .with_text_style(UiTextStyle::button(if active {
                tokens.text
            } else {
                tokens.text_muted
            }))
            .with_tooltip_key(section.label_key())
            .with_accessibility_label_key(section.label_key())
            .with_accessibility_selected(active)
            .focusable()
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                section.command(),
            )),
        );
    }
    header = header.with_child(
        UiNode::new("terrain.panel.header.spacer", UiNodeKind::Panel)
            .with_layout(UiLayout::fixed(0.0, 20.0).fill_width().grow(1.0)),
    );
    header = header.with_child(
        UiNode::new("terrain.panel.tool", UiNodeKind::Label)
            .with_text_value(t(tool.label_key(), language))
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(if compact { 78.0 } else { 110.0 }, 22.0))
            .with_tooltip_value(t(tool.description_key(), language)),
    );
    header = header.with_child(
        UiNode::new("terrain.panel.status", UiNodeKind::Label)
            .with_class("terrain-status")
            .with_text_value(status_text(host, language))
            .with_text_style(UiTextStyle::body(status_color(host.runtime.status, tokens)))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(if compact { 96.0 } else { 150.0 }, 22.0))
            .with_tooltip_value(status_text(host, language)),
    );
    header
}

fn error_line(palette: StudioUiPalette, host: &TerrainPanelHost, language: Language) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new("terrain.error", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            ..UiLayout::fixed(0.0, 20.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new("terrain.error.label", UiNodeKind::Label)
                .with_text_key("terrain.error.label")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(72.0, 18.0)),
        )
        .with_child(
            UiNode::new("terrain.error.value", UiNodeKind::Label)
                .with_text_value(
                    host.runtime
                        .error
                        .clone()
                        .unwrap_or_else(|| t("terrain.error.none", language)),
                )
                .with_text_style(UiTextStyle::body(if host.runtime.error.is_some() {
                    tokens.danger
                } else {
                    tokens.text_muted
                }))
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_layout(UiLayout::fixed(0.0, 18.0).fill_width().grow(1.0))
                .with_tooltip_value(host.runtime.error.clone().unwrap_or_default()),
        )
}

/// Status caption used by the panel header.
pub fn status_text(host: &TerrainPanelHost, language: Language) -> String {
    let runtime = &host.runtime;
    if runtime.status == TerrainJobStatus::Running {
        return format!(
            "{} \u{2014} {}",
            t(status_key(runtime.status), language),
            t(phase_key(runtime.phase), language)
        );
    }
    t(status_key(runtime.status), language)
}

/// Status caption key for one job status.
pub fn status_key(status: TerrainJobStatus) -> &'static str {
    match status {
        TerrainJobStatus::Idle => "terrain.status.idle",
        TerrainJobStatus::Running => "terrain.status.running",
        TerrainJobStatus::Success => "terrain.status.success",
        TerrainJobStatus::Error => "terrain.status.error",
        TerrainJobStatus::Cancelled => "terrain.status.cancelled",
    }
}

/// Status caption key for one job phase.
pub fn phase_key(phase: TerrainJobPhase) -> &'static str {
    match phase {
        TerrainJobPhase::Idle => "terrain.status.idle",
        TerrainJobPhase::Queued => "terrain.phase.queued",
        TerrainJobPhase::Loading => "terrain.phase.loading",
        TerrainJobPhase::Baking => "terrain.phase.baking",
        TerrainJobPhase::Finalizing => "terrain.phase.finalizing",
    }
}

/// Status color for one job status.
pub fn status_color(status: TerrainJobStatus, tokens: raf_ui::UiTokens) -> [u8; 4] {
    match status {
        TerrainJobStatus::Idle => tokens.text_muted,
        TerrainJobStatus::Running => tokens.warning,
        TerrainJobStatus::Success => tokens.positive,
        TerrainJobStatus::Error => tokens.danger,
        TerrainJobStatus::Cancelled => tokens.text_muted,
    }
}
