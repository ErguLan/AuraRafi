//! RafUI presentation for project-local settings.
//!
//! Project settings are deliberately separate from engine settings. They are
//! serialized with the active project and never modify global preferences.

use crate::editor_workspace::{ProjectSettingsCategory, WorldSystem};
use raf_core::config::{Language, ScriptExecutionMode, ScriptLanguage};
use raf_core::project::{
    BuildingStyle, EditorViewMode, GeometryDetailMode, Project, ProjectType, TextureQualityMode,
    ViewportResolutionMode,
};
use raf_core::runtime_config::RuntimeViewMode;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAction, UiAlign, UiCompactMode, UiEventBinding, UiEventKind, UiFlow, UiIcon,
    UiIconId, UiIconSize, UiLayout, UiNode, UiNodeKind, UiOverflow, UiRange, UiScrollAxis,
    UiSizeMode, UiSpacing, UiStyle, UiStylePatch, UiStyleRule, UiStyleRuleState, UiStyleSelector,
    UiStyleSheet, UiSurface, UiSurfaceMaterial, UiTextInput, UiTextOverflow, UiTextStyle, UiToggle,
    UiTogglePresentation,
};
use raf_ui::UiFontWeight;
use uuid::Uuid;

const CONTROL_WIDTH: f32 = 232.0;
const CONTENT_WIDTH: f32 = 760.0;
const ACCENT: [u8; 4] = [232, 133, 28, 255];

/// Terrain removal state shown by Project Settings.
///
/// The Terrain Root is only removable through a strongly confirmed action:
/// the author types the root name and the editor runs `terrain.root.remove`
/// with `confirm=true`. The terrain asset is preserved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectSettingsTerrainState {
    /// Name of the Terrain Root node, when the world has one.
    pub root_name: Option<String>,
    /// Project-relative asset of the Terrain Root.
    pub asset_path: Option<String>,
    /// True while the confirmation row is open.
    pub pending: bool,
    /// Text typed by the author to confirm the removal.
    pub confirm_text: String,
}

impl ProjectSettingsTerrainState {
    /// True when the typed confirmation matches the Terrain Root name.
    pub fn can_confirm(&self) -> bool {
        self.pending
            && self
                .root_name
                .as_ref()
                .is_some_and(|name| name == &self.confirm_text)
    }
}

/// One scene entity that can satisfy `runtime.active_camera`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectSettingsCameraOption {
    pub uuid: Uuid,
    pub name: String,
    pub orthographic: bool,
}

/// Cameras are selected by a readable list, never by typing a UUID. The UUID
/// remains the persisted binding so renaming or moving the entity is safe.
pub fn project_camera_options(
    scene: &raf_core::scene::SceneGraph,
) -> Vec<ProjectSettingsCameraOption> {
    let mut cameras: Vec<_> = scene
        .iter()
        .filter(|(id, node)| scene.is_valid_node(*id) && node.game_camera.is_some())
        .map(|(_, node)| ProjectSettingsCameraOption {
            uuid: node.uuid,
            name: node.name.clone(),
            orthographic: node
                .game_camera
                .as_ref()
                .is_some_and(|camera| camera.orthographic),
        })
        .collect();
    cameras.sort_by_key(|camera| camera.name.to_ascii_lowercase());
    cameras
}

pub fn build_project_settings_surface(
    palette: StudioUiPalette,
    project: &Project,
    global_console_commands_enabled: bool,
    terrain: &ProjectSettingsTerrainState,
    cameras: &[ProjectSettingsCameraOption],
) -> UiSurface {
    let tokens = palette.tokens();
    let mut settings_scroll =
        UiNode::scroll_view("project-settings.scroll", UiScrollAxis::Vertical)
            .with_layout(UiLayout {
                flow: UiFlow::Column,
                grow: 1.0,
                gap: 14.0,
                padding: UiSpacing::xy(22.0, 18.0),
                overflow: UiOverflow::ScrollY,
                responsive: vec![raf_ui::UiResponsiveRule {
                    max_width: 520.0,
                    flow: Some(UiFlow::Column),
                    basis: Some([0.0, 0.0]),
                    padding: Some(UiSpacing::xy(12.0, 12.0)),
                    gap: Some(10.0),
                    compact: Some(UiCompactMode::Stack),
                    grid_columns: None,
                }],
                ..UiLayout::fill(UiFlow::Column)
            })
            .with_child(overview(palette, project))
            .with_child(layout(palette, project))
            .with_child(saving(palette, project));
    if project.project_type == ProjectType::Electronics {
        settings_scroll = settings_scroll.with_child(electronics(palette, project));
    } else {
        settings_scroll = settings_scroll
            .with_child(editor_view(palette, project))
            .with_child(game_camera(palette, project, cameras))
            .with_child(graphics(palette, project))
            .with_child(runtime(palette, project, global_console_commands_enabled))
            .with_child(lighting(palette))
            .with_child(terrain_section(palette, terrain))
            .with_child(progress(palette, project))
            .with_child(scripting(palette, project));
    }

    let root = UiNode::new("project-settings.root", UiNodeKind::Root)
        .with_layout(UiLayout::fill(UiFlow::Column))
        .with_style(palette.root_style())
        .with_child(
            UiNode::new("project-settings.header", UiNodeKind::Toolbar)
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    compact: UiCompactMode::Wrap,
                    align_items: UiAlign::Center,
                    padding: UiSpacing::xy(18.0, 0.0),
                    responsive: vec![raf_ui::UiResponsiveRule {
                        max_width: 520.0,
                        flow: Some(UiFlow::Column),
                        basis: Some([0.0, 82.0]),
                        padding: Some(UiSpacing::xy(12.0, 8.0)),
                        gap: Some(2.0),
                        compact: Some(UiCompactMode::Stack),
                        grid_columns: None,
                    }],
                    ..UiLayout::fixed(0.0, 46.0).with_width_mode(UiSizeMode::Fill)
                })
                .with_child(
                    UiNode::new("project-settings.title", UiNodeKind::Label)
                        .with_text_key("app.project_settings")
                        .with_text_style(UiTextStyle::panel_title(tokens.text))
                        .with_layout(UiLayout::fit_content()),
                )
                .with_child(
                    UiNode::new("project-settings.title-separator", UiNodeKind::Label)
                        .with_text_value("|")
                        .with_text_style(UiTextStyle::body(tokens.text_muted))
                        .with_layout(UiLayout::fixed(8.0, 22.0)),
                )
                .with_child(
                    UiNode::new("project-settings.project-name", UiNodeKind::Label)
                        .with_text_value(project.name.clone())
                        .with_text_style(UiTextStyle::body(tokens.text))
                        .with_layout(UiLayout::fit_content()),
                )
                .with_child(
                    UiNode::new("project-settings.header-spacer", UiNodeKind::Panel).with_layout(
                        UiLayout {
                            grow: 1.0,
                            ..UiLayout::default()
                        },
                    ),
                ),
        )
        .with_child(settings_scroll);

    let mut surface = UiSurface::new("editor.project-settings", palette, root);
    surface.style_sheet = project_settings_style_sheet(palette);
    surface
}

mod camera_settings;
mod graphics_settings;
mod lighting_section;
mod overview_sections;
mod progress_section;
mod runtime_section;
mod scripting_editor;
mod settings_modal;
mod settings_navigation;
mod settings_widgets;
mod terrain_settings;
mod world_system_panel;

use camera_settings::*;
use graphics_settings::*;
use lighting_section::*;
use overview_sections::*;
use progress_section::*;
use runtime_section::*;
use scripting_editor::*;
use settings_navigation::*;
use settings_widgets::*;
use terrain_settings::*;

pub use settings_modal::build_project_settings_modal_surface;
pub use settings_navigation::{
    build_project_settings_backdrop_surface, build_project_settings_category_panel,
    build_project_settings_navigation_surface,
};
pub use world_system_panel::build_world_system_panel;

#[cfg(test)]
mod tests;
