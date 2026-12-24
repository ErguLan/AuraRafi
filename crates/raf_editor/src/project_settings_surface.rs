//! RafUI presentation for project-local settings.
//!
//! Project settings are deliberately separate from engine settings. They are
//! serialized with the active project and never modify global preferences.

use raf_core::config::{Language, ScriptExecutionMode, ScriptLanguage};
use crate::editor_workspace::{ProjectSettingsCategory, WorldSystem};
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

fn overview(palette: StudioUiPalette, project: &Project) -> UiNode {
    section(palette, "project-settings.overview", "app.project_overview")
        .with_child(info_row(palette, "app.project_name", project.name.clone()))
        .with_child(info_row(
            palette,
            "app.project_type",
            project.project_type.display_name().to_string(),
        ))
        .with_child(info_row(
            palette,
            "app.project_version",
            project.engine_version.clone(),
        ))
        .with_child(info_row(
            palette,
            "app.project_path",
            project.path.display().to_string(),
        ))
}

fn layout(palette: StudioUiPalette, project: &Project) -> UiNode {
    let organized = project.settings.building_style == BuildingStyle::Organized;
    section(palette, "project-settings.layout", "app.project_layout")
        .with_child(toggle_row(
            palette,
            "project-settings.show-hierarchy",
            "app.show_hierarchy_panel",
            "project-settings.show-hierarchy",
            project.settings.show_hierarchy_panel,
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.show-properties",
            "app.show_properties_panel",
            "project-settings.show-properties",
            project.settings.show_properties_panel,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.building-snap-step",
            "app.building_snap_step",
            "project-settings.building-snap-step",
            project.settings.building_snap_step,
            0.5,
            2.0,
            0.05,
            format!("{:.2} m", project.settings.building_snap_step),
            !organized,
        ))
        .with_child(
            UiNode::new("project-settings.reset-panels", UiNodeKind::Button)
                .with_class("project-settings-reset-panels")
                .with_layout(UiLayout::fit_content())
                .with_text_key("app.reset_panels")
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "project-settings.reset-panels",
                )),
        )
}

fn electronics(palette: StudioUiPalette, project: &Project) -> UiNode {
    section(
        palette,
        "project-settings.electronics",
        "app.project_electronics",
    )
    .with_child(range_row_disabled(
        palette,
        "project-settings.electronics-schematic-grid-step",
        "app.electronics_schematic_grid_step",
        "project-settings.electronics-schematic-grid-step",
        project.settings.electronics_schematic_grid_step_mm,
        1.0,
        100.0,
        1.0,
        format!(
            "{:.0} mm",
            project.settings.electronics_schematic_grid_step_mm
        ),
        false,
    ))
    .with_child(range_row_disabled(
        palette,
        "project-settings.electronics-pcb-grid-step",
        "app.electronics_pcb_grid_step",
        "project-settings.electronics-pcb-grid-step",
        project.settings.electronics_pcb_grid_step_mm,
        0.05,
        100.0,
        0.05,
        format!("{:.2} mm", project.settings.electronics_pcb_grid_step_mm),
        false,
    ))
    .with_child(toggle_row(
        palette,
        "project-settings.electronics-snap-to-grid",
        "app.electronics_snap_to_grid",
        "project-settings.electronics-snap-to-grid",
        project.settings.electronics_snap_to_grid,
    ))
}

fn runtime(
    palette: StudioUiPalette,
    project: &Project,
    global_console_commands_enabled: bool,
) -> UiNode {
    section(palette, "project-settings.runtime", "app.project_runtime")
        .with_child(range_row_disabled(
            palette,
            "project-settings.runtime-fps-limit",
            "runtime.fps_limit",
            "project-settings.runtime-fps-limit",
            project.settings.runtime.fps_limit as f32,
            15.0,
            120.0,
            1.0,
            format!("{} fps", project.settings.runtime.fps_limit),
            false,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.runtime-script-budget",
            "runtime.script_budget_ms",
            "project-settings.runtime-script-budget",
            project.settings.runtime.script_budget_ms as f32,
            1.0,
            100.0,
            1.0,
            format!("{} ms", project.settings.runtime.script_budget_ms),
            !project.settings.enable_scripting,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.runtime-script-operation-limit",
            "runtime.script_operation_limit",
            "project-settings.runtime-script-operation-limit",
            project.settings.runtime.script_operation_limit as f32,
            1_000.0,
            1_000_000.0,
            1_000.0,
            project.settings.runtime.script_operation_limit.to_string(),
            !project.settings.enable_scripting,
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.enable-audio",
            "app.enable_audio",
            "project-settings.enable-audio",
            project.settings.enable_audio,
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.spatial-audio",
            "app.audio_spatial_enabled",
            "project-settings.spatial-audio",
            project.settings.runtime.audio.spatial_audio,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.audio-master",
            "app.audio_master_volume",
            "project-settings.audio-master",
            project.settings.runtime.audio.master_volume,
            0.0,
            1.0,
            0.01,
            format!("{:.2}", project.settings.runtime.audio.master_volume),
            !project.settings.enable_audio,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.audio-music",
            "app.audio_music_volume",
            "project-settings.audio-music",
            project.settings.runtime.audio.music_volume,
            0.0,
            1.0,
            0.01,
            format!("{:.2}", project.settings.runtime.audio.music_volume),
            !project.settings.enable_audio,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.audio-sfx",
            "app.audio_sfx_volume",
            "project-settings.audio-sfx",
            project.settings.runtime.audio.sfx_volume,
            0.0,
            1.0,
            0.01,
            format!("{:.2}", project.settings.runtime.audio.sfx_volume),
            !project.settings.enable_audio,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.audio-voice",
            "app.audio_voice_volume",
            "project-settings.audio-voice",
            project.settings.runtime.audio.voice_volume,
            0.0,
            1.0,
            0.01,
            format!("{:.2}", project.settings.runtime.audio.voice_volume),
            !project.settings.enable_audio,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.audio-ambient",
            "app.audio_ambient_volume",
            "project-settings.audio-ambient",
            project.settings.runtime.audio.ambient_volume,
            0.0,
            1.0,
            0.01,
            format!("{:.2}", project.settings.runtime.audio.ambient_volume),
            !project.settings.enable_audio,
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.enable-physics",
            "app.enable_physics",
            "project-settings.enable-physics",
            project.settings.enable_physics,
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.proximity",
            "starter.proximity",
            "project-settings.proximity",
            project.settings.runtime.proximity,
        ))
        .with_child(toggle_row_disabled(
            palette,
            "project-settings.advanced-physics",
            "runtime.advanced_physics",
            "project-settings.advanced-physics",
            project.settings.runtime.advanced_physics,
            !project.settings.enable_physics,
        ))
        .with_child(toggle_row_disabled(
            palette,
            "project-settings.physics-debug-draw",
            "runtime.physics_debug_draw",
            "project-settings.physics-debug-draw",
            project.settings.runtime.physics_debug_draw,
            !project.settings.enable_physics,
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.animation-debug-draw",
            "runtime.animation_debug_draw",
            "project-settings.animation-debug-draw",
            project.settings.runtime.animation_debug_draw,
        ))
        .with_child(segment_row_disabled(
            palette,
            "project-settings.gravity-preset",
            "runtime.gravity_preset",
            &[
                (
                    "runtime.gravity_earth",
                    "project-settings.gravity-preset.earth",
                    project.settings.runtime.gravity == glam::Vec3::new(0.0, -9.81, 0.0)
                        && project.settings.runtime.character_jump_height == 1.5
                        && project.settings.runtime.character_speed == 4.0
                        && project.settings.runtime.character_max_slope_degrees == 45.0,
                ),
                (
                    "runtime.gravity_moon",
                    "project-settings.gravity-preset.moon",
                    project.settings.runtime.gravity == glam::Vec3::new(0.0, -1.62, 0.0)
                        && project.settings.runtime.character_jump_height == 1.5
                        && project.settings.runtime.character_speed == 4.0
                        && project.settings.runtime.character_max_slope_degrees == 45.0,
                ),
                (
                    "runtime.gravity_arcade",
                    "project-settings.gravity-preset.arcade",
                    project.settings.runtime.gravity == glam::Vec3::new(0.0, -20.0, 0.0)
                        && project.settings.runtime.character_jump_height == 2.5
                        && project.settings.runtime.character_speed == 6.0
                        && project.settings.runtime.character_max_slope_degrees == 50.0,
                ),
            ],
            !project.settings.enable_physics || !project.settings.runtime.advanced_physics,
        ))
        .with_child(runtime_text_row_disabled(
            palette,
            "gravity",
            "runtime.gravity_vector",
            128,
            !project.settings.enable_physics || !project.settings.runtime.advanced_physics,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.character-jump-height",
            "runtime.character_jump_height",
            "project-settings.character-jump-height",
            project.settings.runtime.character_jump_height,
            0.0,
            20.0,
            0.05,
            format!("{:.2}", project.settings.runtime.character_jump_height),
            !project.settings.enable_physics,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.character-speed",
            "runtime.character_speed",
            "project-settings.character-speed",
            project.settings.runtime.character_speed,
            0.0,
            100.0,
            0.1,
            format!("{:.2}", project.settings.runtime.character_speed),
            !project.settings.enable_physics,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.character-max-slope",
            "runtime.character_max_slope",
            "project-settings.character-max-slope",
            project.settings.runtime.character_max_slope_degrees,
            0.0,
            89.0,
            1.0,
            format!(
                "{:.0}",
                project.settings.runtime.character_max_slope_degrees
            ),
            !project.settings.enable_physics,
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.pause-unfocused",
            "app.pause_when_unfocused",
            "project-settings.pause-unfocused",
            project.settings.pause_when_unfocused,
        ))
        .with_child(toggle_row_disabled(
            palette,
            "project-settings.enable-console",
            "app.enable_console_commands",
            "project-settings.enable-console",
            project.settings.enable_console_commands && global_console_commands_enabled,
            !global_console_commands_enabled,
        ))
        .with_child(text_row(
            palette,
            "project-settings.default-scene",
            "app.default_scene_name",
            &project.settings.default_scene_name,
        ))
        .with_child(runtime_text_row(
            palette,
            "startup_session",
            "runtime.startup_session",
            64,
        ))
        .with_child(runtime_text_row(
            palette,
            "input_actions",
            "runtime.input_actions",
            8192,
        ))
        .with_child(runtime_text_row(
            palette,
            "input_axes",
            "runtime.input_axes",
            8192,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.runtime-fixed-hz",
            "runtime.fixed_hz",
            "project-settings.runtime-fixed-hz",
            project.settings.runtime.fixed_hz as f32,
            15.0,
            120.0,
            1.0,
            project.settings.runtime.fixed_hz.to_string(),
            false,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.runtime-max-entities",
            "runtime.max_entities",
            "project-settings.runtime-max-entities",
            project.settings.runtime.max_entities as f32,
            100.0,
            100_000.0,
            100.0,
            project.settings.runtime.max_entities.to_string(),
            false,
        ))
}

fn runtime_text_row(
    palette: StudioUiPalette,
    field: &str,
    label: &str,
    max_length: usize,
) -> UiNode {
    runtime_text_row_disabled(
        palette,
        field,
        label,
        max_length,
        field == "progress_folder",
    )
}

fn runtime_text_row_disabled(
    palette: StudioUiPalette,
    field: &str,
    label: &str,
    max_length: usize,
    disabled: bool,
) -> UiNode {
    row(
        palette,
        format!("project-settings.runtime-{field}"),
        label.to_owned(),
        UiNode::text_input(
            format!("project-settings.runtime-{field}.control"),
            UiTextInput {
                value_key: format!("project-settings.runtime.{field}"),
                placeholder_key: None,
                max_length,
                multiline: false,
                password: false,
                submit_command: Some(format!("project-settings.commit_text:runtime.{field}")),
            },
        )
        .disabled(disabled)
        .with_layout(UiLayout::fixed(CONTROL_WIDTH, 30.0)),
    )
}

fn terrain_section(palette: StudioUiPalette, state: &ProjectSettingsTerrainState) -> UiNode {
    let tokens = palette.tokens();
    let mut block = section(palette, "project-settings.terrain", "app.project_terrain");
    let Some(root_name) = state.root_name.clone() else {
        return block.with_child(
            UiNode::new("project-settings.terrain.empty", UiNodeKind::Label)
                .with_text_key("app.project_terrain_empty")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fit_content()),
        );
    };
    block = block.with_child(info_row(
        palette,
        "app.project_terrain_root",
        root_name.clone(),
    ));
    if let Some(asset) = state.asset_path.clone() {
        block = block.with_child(info_row(palette, "app.project_terrain_asset", asset));
    }
    if state.pending {
        let mut confirm = UiNode::new("project-settings.terrain.confirm", UiNodeKind::Panel)
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                gap: 8.0,
                ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
            });
        confirm = confirm.with_child(
            UiNode::new("project-settings.terrain.confirm.hint", UiNodeKind::Label)
                .with_text_key("app.project_terrain_confirm_hint")
                .with_text_style(UiTextStyle::body(tokens.warning))
                .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)),
        );
        confirm = confirm.with_child(
            UiNode::text_input(
                "project-settings.terrain.confirm.text",
                UiTextInput {
                    value_key: "project-settings.terrain.confirm.text".to_string(),
                    placeholder_key: Some("app.project_terrain_confirm_placeholder".to_string()),
                    max_length: 128,
                    multiline: false,
                    password: false,
                    submit_command: None,
                },
            )
            .with_text_value(state.confirm_text.clone())
            .with_text_style(UiTextStyle::body(tokens.text))
            .with_layout(UiLayout::fixed(240.0, 26.0).with_text_safe_area(true))
            .with_accessibility_label_key("app.project_terrain_confirm_hint")
            .focusable(),
        );
        confirm = confirm
            .with_child(
                UiNode::new("project-settings.terrain.confirm.run", UiNodeKind::Button)
                    .with_class("project-settings-danger")
                    .with_layout(UiLayout::fit_content())
                    .with_text_key("app.project_terrain_remove_confirm")
                    .with_text_style(UiTextStyle::button(tokens.text))
                    .disabled(!state.can_confirm())
                    .focusable()
                    .with_event(UiEventBinding::command(
                        UiEventKind::Click,
                        "project-settings.terrain.remove.confirm",
                    )),
            )
            .with_child(
                UiNode::new(
                    "project-settings.terrain.confirm.cancel",
                    UiNodeKind::Button,
                )
                .with_layout(UiLayout::fit_content())
                .with_text_key("app.cancel")
                .with_text_style(UiTextStyle::button(tokens.text_muted))
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "project-settings.terrain.remove.cancel",
                )),
            );
        return block.with_child(confirm);
    }
    block.with_child(
        UiNode::new("project-settings.terrain.remove", UiNodeKind::Button)
            .with_class("project-settings-danger")
            .with_layout(UiLayout::fit_content())
            .with_text_key("app.project_terrain_remove")
            .with_text_style(UiTextStyle::button(tokens.text))
            .with_tooltip_key("app.project_terrain_remove_hint")
            .with_accessibility_description_key("app.project_terrain_remove_hint")
            .focusable()
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                "project-settings.terrain.remove",
            )),
    )
}

fn lighting(palette: StudioUiPalette) -> UiNode {
    section(palette, "project-settings.lighting", "app.project_lighting")
        .with_child(graphics_help_text(
            palette,
            "project-settings.lighting-description",
            "app.project_lighting_desc",
        ))
        .with_child(
            UiNode::new("project-settings.open-lighting", UiNodeKind::Button)
                .with_class("project-settings-reset-panels")
                .with_layout(UiLayout::fit_content())
                .with_text_key("app.open_lighting")
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "hierarchy.tab:lighting",
                )),
        )
}

fn progress(palette: StudioUiPalette, project: &Project) -> UiNode {
    use raf_core::runtime_config::ProgressLocation;
    let policy = &project.settings.runtime.progress;
    section(
        palette,
        "project-settings.progress",
        "runtime.progress_title",
    )
    .with_child(
        UiNode::new("project-settings.progress.hint", UiNodeKind::Label)
            .with_text_key("runtime.progress_hint")
            .with_text_overflow(raf_ui::UiTextOverflow::Wrap)
            .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
            .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)),
    )
    .with_child(toggle_row(
        palette,
        "project-settings.progress-enabled",
        "runtime.progress_enabled",
        "project-settings.progress-enabled",
        policy.enabled,
    ))
    .with_child(progress_location_row(
        palette,
        &[
            (
                "runtime.storage_appdata",
                "project-settings.progress-location.appdata",
                policy.location == ProgressLocation::AppData,
            ),
            (
                "runtime.storage_portable",
                "project-settings.progress-location.portable",
                policy.location == ProgressLocation::Portable,
            ),
            (
                "runtime.storage_custom",
                "project-settings.progress-location.custom",
                policy.location == ProgressLocation::Custom,
            ),
        ],
    ))
    .with_child(segment_row(
        palette,
        "project-settings.progress-folder-actions",
        "runtime.progress_folder",
        &[
            (
                "runtime.choose_folder",
                "project-settings.progress-folder.choose",
                false,
            ),
            (
                "runtime.revoke_folder",
                "project-settings.progress-folder.revoke",
                false,
            ),
        ],
    ))
    .with_child(
        runtime_text_row(
            palette,
            "progress_folder",
            "runtime.progress_local_grant",
            1024,
        )
        .disabled(true),
    )
    .with_child(toggle_row_disabled(
        palette,
        "project-settings.progress-autosave",
        "runtime.progress_autosave",
        "project-settings.progress-autosave",
        policy.autosave,
        !policy.enabled,
    ))
    .with_child(range_row_disabled(
        palette,
        "project-settings.progress-interval",
        "runtime.progress_interval",
        "project-settings.progress-interval",
        policy.autosave_seconds as f32,
        10.0,
        3600.0,
        10.0,
        policy.autosave_seconds.to_string(),
        !policy.enabled || !policy.autosave,
    ))
    .with_child(runtime_text_row(
        palette,
        "autosave_slot",
        "runtime.progress_autosave_slot",
        48,
    ))
    .with_child(runtime_text_row(
        palette,
        "progress_schema",
        "runtime.progress_schema",
        10,
    ))
    .with_child(runtime_text_row(
        palette,
        "progress_slot_kib",
        "runtime.progress_slot_kib",
        5,
    ))
    .with_child(runtime_text_row(
        palette,
        "progress_slot_count",
        "runtime.progress_slot_count",
        3,
    ))
}
fn progress_location_row(palette: StudioUiPalette, values: &[(&str, &str, bool)]) -> UiNode {
    let mut node = segment_row(
        palette,
        "project-settings.progress-location",
        "runtime.progress_location",
        values,
    );
    node.layout = UiLayout {
        flow: UiFlow::Column,
        gap: 6.0,
        padding: UiSpacing::xy(4.0, 6.0),
        ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
    };
    if let Some(choices) = node.children.last_mut() {
        choices.layout = UiLayout {
            flow: UiFlow::RowWrap,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        };
    }
    node
}

fn saving(palette: StudioUiPalette, project: &Project) -> UiNode {
    section(palette, "project-settings.saving", "app.project_saving").with_child(segment_row(
        palette,
        "project-settings.save-mode",
        "app.project_save_mode",
        &[
            (
                "app.project_save_mode_standard",
                "project-settings.save.standard",
                !project.settings.linear_save,
            ),
            (
                "app.project_save_mode_linear",
                "project-settings.save.linear",
                project.settings.linear_save,
            ),
        ],
    ))
}

fn scripting(palette: StudioUiPalette, project: &Project) -> UiNode {
    let mut node = section(
        palette,
        "project-settings.scripting",
        "app.project_scripting",
    )
    .with_child(toggle_row(
        palette,
        "project-settings.enable-scripting",
        "app.enable_scripting",
        "project-settings.enable-scripting",
        project.settings.enable_scripting,
    ));
    let scripting_enabled = project.settings.enable_scripting;
    for language in ScriptLanguage::all() {
        let id = script_language_id(language);
        node = node.with_child(toggle_row_disabled(
            palette,
            format!("project-settings.language.{id}"),
            script_language_key(language),
            format!("project-settings.language.{id}"),
            project.settings.allowed_script_languages.has(language),
            !scripting_enabled,
        ));
    }
    node = node.with_child(segment_row_disabled(
        palette,
        "project-settings.script-mode",
        "app.script_execution_mode",
        &[
            (
                "app.project_script_mode_disabled",
                "project-settings.script-mode.disabled",
                project.settings.script_execution_mode == ScriptExecutionMode::Disabled,
            ),
            (
                "app.project_script_mode_editor",
                "project-settings.script-mode.editor",
                project.settings.script_execution_mode == ScriptExecutionMode::EditorOnly,
            ),
            (
                "app.project_script_mode_runtime",
                "project-settings.script-mode.runtime",
                project.settings.script_execution_mode == ScriptExecutionMode::Runtime,
            ),
        ],
        !scripting_enabled,
    ));
    node.with_child(toggle_row_disabled(
        palette,
        "project-settings.auto-attach-scripts",
        "app.auto_attach_scripts",
        "project-settings.auto-attach-scripts",
        project.settings.auto_attach_scripts,
        !scripting_enabled,
    ))
}

fn editor_view(palette: StudioUiPalette, project: &Project) -> UiNode {
    section(
        palette,
        "project-settings.editor-view",
        "app.project_editor_view",
    )
    .with_child(segment_row(
        palette,
        "project-settings.default-view",
        "app.project_editor_initial_view",
        &[
            (
                "app.viewport_2d_short",
                "project-settings.default-view.2d",
                project.settings.default_editor_view == EditorViewMode::View2d,
            ),
            (
                "app.viewport_3d_short",
                "project-settings.default-view.3d",
                project.settings.default_editor_view == EditorViewMode::View3d,
            ),
        ],
    ))
    .with_child(graphics_help_text(
        palette,
        "project-settings.editor-view-description",
        "app.project_editor_view_desc",
    ))
}

fn game_camera(
    palette: StudioUiPalette,
    project: &Project,
    cameras: &[ProjectSettingsCameraOption],
) -> UiNode {
    let runtime = &project.settings.runtime;
    let two_d = runtime.view_mode == RuntimeViewMode::TwoD;
    let bound = runtime
        .active_camera
        .and_then(|uuid| cameras.iter().find(|camera| camera.uuid == uuid));
    let mut block = section(
        palette,
        "project-settings.game-camera",
        "app.project_game_camera",
    )
    .with_child(segment_row(
        palette,
        "project-settings.game-view",
        "app.project_game_view",
        &[
            (
                "app.project_game_view_2d",
                "project-settings.game-view.2d",
                two_d,
            ),
            (
                "app.project_game_view_3d",
                "project-settings.game-view.3d",
                !two_d,
            ),
        ],
    ))
    .with_child(settings_help_label(
        palette,
        "project-settings.game-camera.description",
        "app.project_game_camera_desc",
    ));
    if let Some(camera) = bound {
        block = block.with_child(camera_bound_row(palette, camera));
        if two_d && !camera.orthographic {
            block = block.with_child(camera_warning_row(
                palette,
                "project-settings.game-camera.perspective",
                "app.project_camera_perspective_hint",
                Some((
                    "project-settings.game-camera.orthographic",
                    "app.project_camera_make_orthographic",
                )),
            ));
        }
    } else if runtime.active_camera.is_some() {
        block = block.with_child(camera_warning_label(
            palette,
            "project-settings.game-camera.missing",
            "app.project_camera_missing",
        ));
    } else {
        block = block.with_child(camera_warning_label(
            palette,
            "project-settings.game-camera.unbound",
            "app.project_camera_unbound",
        ));
    }
    if cameras.is_empty() {
        block = block.with_child(settings_help_label(
            palette,
            "project-settings.game-camera.empty",
            "app.project_camera_empty",
        ));
    } else {
        let mut list = UiNode::new("project-settings.game-camera.list", UiNodeKind::Panel)
            .with_layout(UiLayout {
                flow: UiFlow::Column,
                gap: 3.0,
                ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
            });
        for camera in cameras {
            list = list.with_child(camera_option_row(
                palette,
                camera,
                runtime.active_camera == Some(camera.uuid),
            ));
        }
        block = block.with_child(list);
    }
    block.with_child(camera_action_row(palette, runtime.active_camera.is_some()))
}

fn settings_help_label(palette: StudioUiPalette, id: &str, key: &str) -> UiNode {
    help_label(id, key, palette.tokens().text_muted)
}

fn camera_warning_label(palette: StudioUiPalette, id: &str, key: &str) -> UiNode {
    help_label(id, key, palette.tokens().warning)
}

fn help_label(id: &str, key: &str, color: [u8; 4]) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(UiTextStyle::body(color))
        .with_text_overflow(UiTextOverflow::Wrap)
        .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill))
}

fn camera_bound_row(palette: StudioUiPalette, camera: &ProjectSettingsCameraOption) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new(
        format!("project-settings.game-camera.bound.{}", camera.uuid),
        UiNodeKind::Panel,
    )
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 8.0,
        ..UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)
    })
    .with_child(
        UiNode::new(
            "project-settings.game-camera.bound.label",
            UiNodeKind::Label,
        )
        .with_text_key("app.project_camera_bound")
        .with_text_style(UiTextStyle::body(tokens.text_muted))
        .with_layout(UiLayout::fixed(150.0, 18.0)),
    )
    .with_child(
        UiNode::new("project-settings.game-camera.bound.name", UiNodeKind::Label)
            .with_text_value(camera.name.clone())
            .with_text_style(UiTextStyle::body(tokens.text))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout {
                grow: 1.0,
                ..UiLayout::fixed(0.0, 18.0).with_width_mode(UiSizeMode::Fill)
            }),
    )
    .with_child(camera_badge(
        palette,
        &format!("project-settings.game-camera.bound.{}.badge", camera.uuid),
        camera.orthographic,
    ))
}

fn camera_warning_row(
    palette: StudioUiPalette,
    id: &str,
    text_key: &str,
    action: Option<(&str, &str)>,
) -> UiNode {
    let tokens = palette.tokens();
    let mut row = UiNode::new(id, UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            compact: UiCompactMode::Wrap,
            align_items: UiAlign::Center,
            gap: 8.0,
            padding: UiSpacing::xy(6.0, 4.0),
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_style(UiStyle {
            fill: [tokens.warning[0], tokens.warning[1], tokens.warning[2], 26],
            border: tokens.warning,
            text: tokens.warning,
            border_width: 1.0,
            radius: 3.0,
            opacity: 1.0,
        })
        .with_child(
            UiNode::new(format!("{id}.text"), UiNodeKind::Label)
                .with_text_key(text_key)
                .with_text_style(UiTextStyle::body(tokens.warning))
                .with_text_overflow(UiTextOverflow::Wrap)
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fit_content()
                }),
        );
    if let Some((command, label_key)) = action {
        row = row.with_child(camera_action_button(
            palette,
            format!("{id}.action"),
            label_key,
            command,
        ));
    }
    row
}

fn camera_option_row(
    palette: StudioUiPalette,
    camera: &ProjectSettingsCameraOption,
    active: bool,
) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new(
        format!("project-settings.game-camera.option.{}", camera.uuid),
        UiNodeKind::Button,
    )
    .with_class(if active {
        "project-settings-camera-option project-settings-camera-option-active"
    } else {
        "project-settings-camera-option"
    })
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 8.0,
        padding: UiSpacing::xy(8.0, 4.0),
        ..UiLayout::fixed(0.0, 32.0).with_width_mode(UiSizeMode::Fill)
    })
    .with_icon(
        UiIcon::new(UiIconId::Camera)
            .with_size(UiIconSize::Small)
            .with_tint(if active {
                tokens.accent
            } else {
                tokens.text_muted
            }),
    )
    .with_child(
        UiNode::new(
            format!("project-settings.game-camera.option.{}.name", camera.uuid),
            UiNodeKind::Label,
        )
        .with_text_value(camera.name.clone())
        .with_text_style(UiTextStyle::body(if active {
            tokens.text
        } else {
            tokens.text_muted
        }))
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_layout(UiLayout {
            grow: 1.0,
            ..UiLayout::fixed(0.0, 16.0).with_width_mode(UiSizeMode::Fill)
        }),
    )
    .with_child(camera_badge(
        palette,
        &format!("project-settings.game-camera.option.{}.badge", camera.uuid),
        camera.orthographic,
    ))
    .with_tooltip_key("app.project_camera_bind")
    .with_accessibility_label_key("app.project_camera_bind")
    .with_accessibility_selected(active)
    .focusable()
    .with_event(UiEventBinding::command(
        UiEventKind::Click,
        format!("project-settings.game-camera.bind:{}", camera.uuid),
    ))
}

fn camera_badge(palette: StudioUiPalette, id: &str, orthographic: bool) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new(id, UiNodeKind::Label)
        .with_class("project-settings-camera-badge")
        .with_text_key(if orthographic {
            "app.project_game_view_2d"
        } else {
            "app.project_game_view_3d"
        })
        .with_text_style(UiTextStyle::body(if orthographic {
            tokens.accent
        } else {
            tokens.text_muted
        }))
        .with_layout(UiLayout::fixed(30.0, 18.0))
}

fn camera_action_row(palette: StudioUiPalette, has_binding: bool) -> UiNode {
    let mut row = UiNode::new("project-settings.game-camera.actions", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            compact: UiCompactMode::Wrap,
            align_items: UiAlign::Center,
            gap: 6.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(camera_action_button(
            palette,
            "project-settings.game-camera.use-selection",
            "app.project_camera_use_selection",
            "project-settings.game-camera.use-selection",
        ))
        .with_child(camera_action_button(
            palette,
            "project-settings.game-camera.create",
            "app.project_camera_create",
            "project-settings.game-camera.create",
        ));
    if has_binding {
        row = row.with_child(camera_action_button(
            palette,
            "project-settings.game-camera.clear",
            "app.project_camera_clear",
            "project-settings.game-camera.clear",
        ));
    }
    row
}

fn camera_action_button(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: &str,
    command: &str,
) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new(id, UiNodeKind::Button)
        .with_class("project-settings-camera-action")
        .with_text_key(label_key)
        .with_text_style(UiTextStyle::button(tokens.text))
        .with_layout(UiLayout::fit_content().with_text_safe_area(true))
        .focusable()
        .with_event(UiEventBinding::command(
            UiEventKind::Click,
            command.to_string(),
        ))
}

fn graphics(palette: StudioUiPalette, project: &Project) -> UiNode {
    section(palette, "project-settings.graphics", "app.graphics_policy")
        .with_child(segment_row(
            palette,
            "project-settings.viewport-resolution",
            "app.viewport_resolution",
            &[
                (
                    "app.graphics_efficiency",
                    "project-settings.viewport-resolution.efficient",
                    project.settings.viewport_resolution == ViewportResolutionMode::Efficient,
                ),
                (
                    "app.graphics_adaptive",
                    "project-settings.viewport-resolution.adaptive",
                    project.settings.viewport_resolution == ViewportResolutionMode::Adaptive,
                ),
                (
                    "app.graphics_full_resolution",
                    "project-settings.viewport-resolution.full",
                    project.settings.viewport_resolution == ViewportResolutionMode::FullResolution,
                ),
            ],
        ))
        .with_child(viewport_resolution_description(palette, project))
        .with_child(segment_row(
            palette,
            "project-settings.geometry-detail",
            "app.geometry_detail",
            &[
                (
                    "app.graphics_efficiency",
                    "project-settings.geometry-detail.efficient",
                    project.settings.geometry_detail == GeometryDetailMode::Efficient,
                ),
                (
                    "app.graphics_adaptive",
                    "project-settings.geometry-detail.adaptive",
                    project.settings.geometry_detail == GeometryDetailMode::Adaptive,
                ),
                (
                    "app.graphics_detailed",
                    "project-settings.geometry-detail.detailed",
                    project.settings.geometry_detail == GeometryDetailMode::Detailed,
                ),
            ],
        ))
        .with_child(geometry_detail_description(palette, project))
        .with_child(segment_row(
            palette,
            "project-settings.texture-quality",
            "app.texture_quality",
            &[
                (
                    "app.graphics_efficiency",
                    "project-settings.texture-quality.efficient",
                    project.settings.texture_quality == TextureQualityMode::Efficient,
                ),
                (
                    "app.graphics_adaptive",
                    "project-settings.texture-quality.adaptive",
                    project.settings.texture_quality == TextureQualityMode::Adaptive,
                ),
                (
                    "app.graphics_detailed",
                    "project-settings.texture-quality.detailed",
                    project.settings.texture_quality == TextureQualityMode::Detailed,
                ),
            ],
        ))
        .with_child(texture_quality_description(palette, project))
        .with_child(toggle_row(
            palette,
            "project-settings.allow-gpu-features",
            "app.allow_gpu_features",
            "project-settings.allow-gpu-features",
            project.settings.allow_gpu_features,
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.scene-packet-reuse",
            "app.scene_packet_reuse",
            "project-settings.scene-packet-reuse",
            project.settings.scene_packet_reuse,
        ))
        .with_child(graphics_help_text(
            palette,
            "project-settings.scene-packet-reuse-description",
            "app.scene_packet_reuse_desc",
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.world-streaming",
            "app.large_scene_culling",
            "project-settings.world-streaming",
            project.settings.world_streaming_enabled,
        ))
        .with_child(graphics_help_text(
            palette,
            "project-settings.large-scene-culling-description",
            "app.large_scene_culling_desc",
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.particles-enabled",
            "app.particle_runtime_enabled",
            "project-settings.particles-enabled",
            project.settings.particle_runtime.enabled,
        ))
        .with_child(segment_row(
            palette,
            "project-settings.particle-quality",
            "app.particle_quality",
            &[
                (
                    "app.particle_quality.potato",
                    "project-settings.particle-quality.potato",
                    project.settings.particle_runtime.quality
                        == raf_core::scene::ParticleQuality::Potato,
                ),
                (
                    "app.particle_quality.low",
                    "project-settings.particle-quality.low",
                    project.settings.particle_runtime.quality
                        == raf_core::scene::ParticleQuality::Low,
                ),
                (
                    "app.particle_quality.medium",
                    "project-settings.particle-quality.medium",
                    project.settings.particle_runtime.quality
                        == raf_core::scene::ParticleQuality::Medium,
                ),
                (
                    "app.particle_quality.high",
                    "project-settings.particle-quality.high",
                    project.settings.particle_runtime.quality
                        == raf_core::scene::ParticleQuality::High,
                ),
                (
                    "app.particle_quality.epic",
                    "project-settings.particle-quality.epic",
                    project.settings.particle_runtime.quality
                        == raf_core::scene::ParticleQuality::Epic,
                ),
            ],
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.particle-max",
            "app.particle_runtime_max",
            "project-settings.particle-max",
            project.settings.particle_runtime.max_particles as f32,
            0.0,
            250_000.0,
            1_000.0,
            if project.settings.particle_runtime.max_particles == 0 {
                "asset budget".to_string()
            } else {
                project.settings.particle_runtime.max_particles.to_string()
            },
            false,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.particle-time-scale",
            "app.particle_runtime_time_scale",
            "project-settings.particle-time-scale",
            project.settings.particle_runtime.time_scale,
            0.0,
            4.0,
            0.05,
            format!("{:.2}x", project.settings.particle_runtime.time_scale),
            false,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.particle-wind-x",
            "app.particle_runtime_wind_x",
            "project-settings.particle-wind-x",
            project.settings.particle_runtime.wind[0],
            -20.0,
            20.0,
            0.1,
            format!("{:.2}", project.settings.particle_runtime.wind[0]),
            false,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.particle-wind-y",
            "app.particle_runtime_wind_y",
            "project-settings.particle-wind-y",
            project.settings.particle_runtime.wind[1],
            -20.0,
            20.0,
            0.1,
            format!("{:.2}", project.settings.particle_runtime.wind[1]),
            false,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.particle-wind-z",
            "app.particle_runtime_wind_z",
            "project-settings.particle-wind-z",
            project.settings.particle_runtime.wind[2],
            -20.0,
            20.0,
            0.1,
            format!("{:.2}", project.settings.particle_runtime.wind[2]),
            false,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.stream-region-size",
            "app.world_stream_region_size",
            "project-settings.stream-region-size",
            project.settings.world_stream_region_size,
            32.0,
            512.0,
            16.0,
            format!("{:.0} m", project.settings.world_stream_region_size),
            !project.settings.world_streaming_enabled,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.stream-radius",
            "app.world_stream_radius",
            "project-settings.stream-radius",
            project.settings.world_stream_load_radius as f32,
            1.0,
            8.0,
            1.0,
            project.settings.world_stream_load_radius.to_string(),
            !project.settings.world_streaming_enabled,
        ))
}

fn geometry_detail_description(palette: StudioUiPalette, project: &Project) -> UiNode {
    let key = match project.settings.geometry_detail {
        GeometryDetailMode::Efficient => "app.geometry_detail_efficiency_desc",
        GeometryDetailMode::Adaptive => "app.geometry_detail_adaptive_desc",
        GeometryDetailMode::Detailed => "app.geometry_detail_detailed_desc",
    };
    graphics_help_text(palette, "project-settings.geometry-detail-description", key)
}

fn texture_quality_description(palette: StudioUiPalette, project: &Project) -> UiNode {
    let key = match project.settings.texture_quality {
        TextureQualityMode::Efficient => "app.texture_quality_efficiency_desc",
        TextureQualityMode::Adaptive => "app.texture_quality_adaptive_desc",
        TextureQualityMode::Detailed => "app.texture_quality_detailed_desc",
    };
    graphics_help_text(palette, "project-settings.texture-quality-description", key)
}

fn viewport_resolution_description(palette: StudioUiPalette, project: &Project) -> UiNode {
    let key = match project.settings.viewport_resolution {
        ViewportResolutionMode::Efficient => "app.graphics_efficiency_desc",
        ViewportResolutionMode::Adaptive => "app.graphics_adaptive_desc",
        ViewportResolutionMode::FullResolution => "app.graphics_full_resolution_desc",
    };
    graphics_help_text(
        palette,
        "project-settings.viewport-resolution-description",
        key,
    )
}

fn graphics_help_text(palette: StudioUiPalette, id: &str, key: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
        .with_layout(UiLayout::fixed(0.0, 44.0).with_width_mode(UiSizeMode::Fill))
}

fn section(palette: StudioUiPalette, id: &str, title_key: &str) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new(id, UiNodeKind::Panel)
        .with_class("project-settings-section")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 6.0,
            padding: UiSpacing::same(14.0),
            basis: [CONTENT_WIDTH, 0.0],
            responsive: vec![raf_ui::UiResponsiveRule {
                max_width: CONTENT_WIDTH + 100.0,
                flow: Some(UiFlow::Column),
                basis: Some([0.0, 0.0]),
                padding: Some(UiSpacing::same(12.0)),
                gap: Some(5.0),
                compact: Some(UiCompactMode::Stack),
                grid_columns: None,
            }],
            ..UiLayout::fixed(CONTENT_WIDTH, 0.0).with_height_mode(UiSizeMode::FitContent)
        })
        .with_style(UiStyle {
            fill: tokens.surface,
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: 3.0,
            opacity: 1.0,
        })
        .with_child(
            UiNode::new(format!("{id}.title"), UiNodeKind::Label)
                .with_text_key(title_key)
                .with_text_style(UiTextStyle::panel_title(tokens.text))
                .with_layout(UiLayout::fixed(0.0, 24.0)),
        )
}

fn info_row(palette: StudioUiPalette, label_key: &str, value: String) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new(
        format!("project-settings.info.{label_key}"),
        UiNodeKind::Panel,
    )
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        compact: UiCompactMode::Stack,
        align_items: UiAlign::Center,
        gap: 16.0,
        responsive: vec![raf_ui::UiResponsiveRule {
            max_width: 520.0,
            flow: Some(UiFlow::Column),
            basis: Some([0.0, 48.0]),
            padding: Some(UiSpacing::xy(4.0, 4.0)),
            gap: Some(2.0),
            compact: Some(UiCompactMode::Stack),
            grid_columns: None,
        }],
        ..UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)
    })
    .with_child(
        UiNode::new(format!("{label_key}.label"), UiNodeKind::Label)
            .with_text_key(label_key)
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(150.0, 22.0)),
    )
    .with_child(
        UiNode::new(format!("{label_key}.value"), UiNodeKind::Label)
            .with_text_value(value)
            .with_text_style(UiTextStyle::body(tokens.text))
            .with_layout(UiLayout::fit_content()),
    )
}

fn toggle_row(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: impl Into<String>,
    value_key: impl Into<String>,
    value: bool,
) -> UiNode {
    toggle_row_disabled(palette, id, label_key, value_key, value, false)
}

fn toggle_row_disabled(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: impl Into<String>,
    value_key: impl Into<String>,
    value: bool,
    disabled: bool,
) -> UiNode {
    let id = id.into();
    let label_key = label_key.into();
    let value_key = value_key.into();
    let row = row(
        palette,
        id.clone(),
        label_key.clone(),
        UiNode::toggle(
            format!("{id}.control"),
            UiToggle::new(value_key.clone(), value)
                .with_presentation(UiTogglePresentation::Checkbox),
        )
        .with_class("project-settings-toggle")
        .with_accessibility_label_key(label_key.clone())
        .with_layout(UiLayout::fixed(22.0, 22.0))
        .disabled(disabled),
    );
    if disabled {
        row.with_class("project-settings-row-disabled")
    } else {
        row.with_event(UiEventBinding {
            event: UiEventKind::Click,
            action: UiAction::SetToggle {
                key: value_key,
                value: !value,
            },
        })
    }
}

fn range_row_disabled(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: impl Into<String>,
    value_key: impl Into<String>,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    _display: String,
    disabled: bool,
) -> UiNode {
    let id = id.into();
    let label_key = label_key.into();
    let value_key = value_key.into();
    let numeric_key = format!("{value_key}.text");
    let control = UiNode::new(format!("{id}.control"), UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            responsive: vec![raf_ui::UiResponsiveRule {
                max_width: 360.0,
                flow: Some(UiFlow::Column),
                basis: Some([0.0, 60.0]),
                padding: None,
                gap: Some(4.0),
                compact: Some(UiCompactMode::Stack),
                grid_columns: None,
            }],
            ..UiLayout::fixed(CONTROL_WIDTH + 78.0, 30.0)
        })
        .with_child(
            UiNode::range(
                format!("{id}.slider"),
                UiRange::new(value_key.clone(), value, min, max, step),
            )
            .with_class("project-settings-range")
            .with_layout(UiLayout {
                grow: 1.0,
                responsive: vec![raf_ui::UiResponsiveRule {
                    max_width: 360.0,
                    flow: Some(UiFlow::None),
                    basis: Some([0.0, 28.0]),
                    padding: None,
                    gap: None,
                    compact: None,
                    grid_columns: None,
                }],
                ..UiLayout::fixed(CONTROL_WIDTH - 84.0, 28.0)
            })
            .disabled(disabled),
        )
        .with_child(
            UiNode::text_input(
                format!("{id}.value"),
                UiTextInput {
                    value_key: numeric_key,
                    placeholder_key: None,
                    max_length: 32,
                    multiline: false,
                    password: false,
                    submit_command: Some(format!("project-settings.commit_numeric:{value_key}")),
                },
            )
            .with_class("project-settings-numeric-input")
            .with_layout(UiLayout::fixed(78.0, 28.0))
            .disabled(disabled),
        );
    let row = row(palette, id.clone(), label_key, control);
    if disabled {
        row.with_class("project-settings-row-disabled")
    } else {
        row
    }
}

fn text_row(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: impl Into<String>,
    _value: &str,
) -> UiNode {
    let id = id.into();
    row(
        palette,
        id.clone(),
        label_key.into(),
        UiNode::text_input(
            format!("{id}.control"),
            UiTextInput {
                value_key: "project-settings.default_scene_name".to_string(),
                placeholder_key: Some("app.default_scene_name".to_string()),
                max_length: 128,
                multiline: false,
                password: false,
                submit_command: Some("project-settings.commit_text:default_scene_name".to_string()),
            },
        )
        .with_layout(UiLayout {
            responsive: vec![raf_ui::UiResponsiveRule {
                max_width: 360.0,
                flow: Some(UiFlow::None),
                basis: Some([0.0, 30.0]),
                padding: None,
                gap: None,
                compact: None,
                grid_columns: None,
            }],
            ..UiLayout::fixed(CONTROL_WIDTH, 30.0)
        }),
    )
}

fn segment_row(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: impl Into<String>,
    values: &[(&str, &str, bool)],
) -> UiNode {
    segment_row_with_disabled_values(palette, id, label_key, values, false, &[])
}

fn segment_row_disabled(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: impl Into<String>,
    values: &[(&str, &str, bool)],
    disabled: bool,
) -> UiNode {
    segment_row_with_disabled_values(palette, id, label_key, values, disabled, &[])
}

fn segment_row_with_disabled_values(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: impl Into<String>,
    values: &[(&str, &str, bool)],
    disabled_all: bool,
    disabled_commands: &[&str],
) -> UiNode {
    let id = id.into();
    let label_key = label_key.into();
    let tokens = palette.tokens();
    let mut toolbar =
        UiNode::new(format!("{id}.control"), UiNodeKind::Toolbar).with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 2.0,
            responsive: vec![raf_ui::UiResponsiveRule {
                max_width: 480.0,
                flow: Some(UiFlow::RowWrap),
                basis: Some([0.0, 90.0]),
                padding: None,
                gap: Some(4.0),
                compact: Some(UiCompactMode::Wrap),
                grid_columns: None,
            }],
            ..UiLayout::fixed(CONTROL_WIDTH, 30.0)
        });
    for (label_key, command, selected) in values {
        toolbar = toolbar.with_child(
            UiNode::new(format!("{id}.{command}"), UiNodeKind::Button)
                .with_class(if *selected {
                    "project-settings-segment-active"
                } else {
                    "project-settings-segment"
                })
                .with_layout(UiLayout::fit_content())
                .with_text_key(*label_key)
                .with_text_style(UiTextStyle::button(if *selected {
                    ACCENT
                } else {
                    tokens.text_muted
                }))
                .disabled(disabled_all || disabled_commands.contains(command))
                .focusable()
                .with_event(UiEventBinding::command(UiEventKind::Click, *command)),
        );
    }
    let row = row(palette, id, label_key, toolbar);
    if disabled_all {
        row.with_class("project-settings-row-disabled")
    } else {
        row
    }
}

fn row(palette: StudioUiPalette, id: String, label_key: String, control: UiNode) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new(format!("{id}.row"), UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            compact: UiCompactMode::Stack,
            align_items: UiAlign::Center,
            gap: 14.0,
            padding: UiSpacing::xy(4.0, 3.0),
            responsive: vec![raf_ui::UiResponsiveRule {
                max_width: 520.0,
                flow: Some(UiFlow::Column),
                basis: Some([0.0, 78.0]),
                padding: Some(UiSpacing::xy(4.0, 6.0)),
                gap: Some(6.0),
                compact: Some(UiCompactMode::Stack),
                grid_columns: None,
            }],
            ..UiLayout::fixed(0.0, 42.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new(format!("{id}.label"), UiNodeKind::Label)
                .with_text_key(label_key)
                .with_text_style(UiTextStyle::body(tokens.text))
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fit_content()
                }),
        )
        .with_child(control)
}

fn project_settings_style_sheet(palette: StudioUiPalette) -> UiStyleSheet {
    let tokens = palette.tokens();
    UiStyleSheet {
        rules: vec![
            UiStyleRule::new(
                UiStyleSelector::Class("project-settings-segment-active".to_string()),
                UiStylePatch {
                    fill: Some(tokens.surface_raised),
                    border: Some(tokens.accent),
                    border_width: Some(1.0),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Always),
            UiStyleRule::new(
                UiStyleSelector::Class("project-settings-segment".to_string()),
                UiStylePatch {
                    fill: Some(tokens.surface_alt),
                    border: Some(tokens.border),
                    border_width: Some(1.0),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Always),
            UiStyleRule::new(
                UiStyleSelector::Class("project-settings-numeric-input".to_string()),
                UiStylePatch {
                    fill: Some(tokens.surface_alt),
                    border: Some(tokens.border),
                    text: Some(tokens.text),
                    border_width: Some(1.0),
                    radius: Some(2.0),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Always),
            UiStyleRule::new(
                UiStyleSelector::Class("project-settings-toggle".to_string()),
                UiStylePatch {
                    text: Some(tokens.text),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Always),
            UiStyleRule::new(
                UiStyleSelector::Class("project-settings-row-disabled".to_string()),
                UiStylePatch {
                    opacity: Some(0.55),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Always),
            UiStyleRule::new(
                UiStyleSelector::Class("project-settings-reset-panels".to_string()),
                UiStylePatch {
                    fill: Some(tokens.surface_raised),
                    border: Some(tokens.accent),
                    border_width: Some(1.0),
                    text: Some(tokens.text),
                    radius: Some(2.0),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Always),
            UiStyleRule::new(
                UiStyleSelector::Class("project-settings-camera-option".to_string()),
                UiStylePatch {
                    fill: Some(tokens.surface_alt),
                    border: Some(tokens.border),
                    border_width: Some(1.0),
                    text: Some(tokens.text_muted),
                    radius: Some(3.0),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Always),
            UiStyleRule::new(
                UiStyleSelector::Class("project-settings-camera-option-active".to_string()),
                UiStylePatch {
                    fill: Some(tokens.surface_raised),
                    border: Some(tokens.accent),
                    border_width: Some(1.0),
                    text: Some(tokens.text),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Always),
            UiStyleRule::new(
                UiStyleSelector::Class("project-settings-camera-badge".to_string()),
                UiStylePatch {
                    fill: Some(tokens.surface_raised),
                    border: Some(tokens.border),
                    border_width: Some(1.0),
                    radius: Some(2.0),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Always),
            UiStyleRule::new(
                UiStyleSelector::Class("project-settings-camera-action".to_string()),
                UiStylePatch {
                    fill: Some(tokens.surface_alt),
                    border: Some(tokens.border),
                    border_width: Some(1.0),
                    text: Some(tokens.text),
                    radius: Some(3.0),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Always),
        ],
    }
}

fn script_language_id(language: ScriptLanguage) -> &'static str {
    match language {
        ScriptLanguage::Rhai => "rhai",
        ScriptLanguage::Cpp => "cpp",
        ScriptLanguage::Nodes => "nodes",
    }
}

fn script_language_key(language: ScriptLanguage) -> &'static str {
    match language {
        ScriptLanguage::Rhai => "app.project_script_language_rhai",
        ScriptLanguage::Cpp => "app.project_script_language_cpp",
        ScriptLanguage::Nodes => "app.project_script_language_nodes",
    }
}

fn adapt_section_to_panel_width(node: &mut UiNode) {
    if node
        .classes
        .iter()
        .any(|class| class == "project-settings-section")
    {
        node.layout.width_mode = UiSizeMode::Fill;
        node.layout.basis[0] = 0.0;
        node.layout.responsive.clear();
    }
    for child in &mut node.children {
        adapt_section_to_panel_width(child);
    }
}

/// Left-panel navigation for Project Settings when it lives in the Hierarchy
/// panel, mirroring the old Lighting tab: categories on the left, controls on
/// the Inspector side, scene viewport untouched.
pub fn build_project_settings_navigation_surface(
    palette: StudioUiPalette,
    category: ProjectSettingsCategory,
    compact: bool,
) -> UiSurface {
    let tokens = palette.tokens();
    let mut root = UiNode::new("project-settings.navigation", UiNodeKind::Root)
        .with_class("project-settings-navigation")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            padding: UiSpacing::same(4.0),
            overflow: UiOverflow::Clip,
            ..UiLayout::fill(UiFlow::Column)
        })
        .with_style(palette.panel_style())
        .with_child(
            UiNode::new("project-settings.navigation.header", UiNodeKind::Toolbar)
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    align_items: UiAlign::Center,
                    gap: 6.0,
                    padding: UiSpacing::xy(6.0, 0.0),
                    ..UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)
                })
                .with_child(
                    UiNode::new("project-settings.navigation.icon", UiNodeKind::Label)
                        .with_icon(
                            UiIcon::new(UiIconId::Settings)
                                .with_size(UiIconSize::Small)
                                .with_tint(tokens.accent),
                        )
                        .with_layout(UiLayout::fixed(18.0, 22.0)),
                )
                .with_child(
                    UiNode::new("project-settings.navigation.title", UiNodeKind::Label)
                        .with_text_key("app.project_settings_tab")
                        .with_text_style(UiTextStyle::panel_title(tokens.text))
                        .with_layout(UiLayout {
                            grow: 1.0,
                            ..UiLayout::fit_content()
                        }),
                ),
        )
        .with_child(crate::panels::hierarchy_surface::tabs(
            palette,
            compact,
            "project-settings",
        ));

    let mut list = UiNode::scroll_view(
        "project-settings.navigation.list",
        UiScrollAxis::Vertical,
    )
    .with_layout(UiLayout {
        flow: UiFlow::Column,
        gap: 3.0,
        padding: UiSpacing::xy(2.0, 4.0),
        overflow: UiOverflow::ScrollY,
        grow: 1.0,
        ..UiLayout::default()
    });
    for item in ProjectSettingsCategory::ALL {
        let selected = item == category;
        let key = item.label_key();
        list = list.with_child(
            UiNode::new(
                format!("project-settings.navigation.{}", item.slug()),
                UiNodeKind::Button,
            )
            .with_class("project-settings-category")
            .with_class(if selected {
                "project-settings-category-active"
            } else {
                "project-settings-category-row"
            })
            .with_accessibility_role(raf_ui::UiAccessibilityRole::Tab)
            .with_accessibility_selected(selected)
            .with_accessibility_label_key(key)
            .with_tooltip_key(key)
            .focusable()
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                gap: 8.0,
                padding: UiSpacing::xy(8.0, 4.0),
                ..UiLayout::fixed(0.0, 44.0).with_width_mode(UiSizeMode::Fill)
            })
            .with_style(UiStyle {
                fill: if selected {
                    tokens.selection
                } else {
                    [0, 0, 0, 0]
                },
                border: if selected {
                    tokens.accent
                } else {
                    [0, 0, 0, 0]
                },
                text: if selected { tokens.text } else { tokens.text_muted },
                border_width: if selected { 1.0 } else { 0.0 },
                radius: 5.0,
                opacity: 1.0,
            })
            .with_child(
                UiNode::new(
                    format!("project-settings.navigation.{}.icon", item.slug()),
                    UiNodeKind::Label,
                )
                .with_icon(
                    UiIcon::new(item.icon())
                        .with_size(UiIconSize::Custom(17))
                        .with_tint(if selected {
                            tokens.accent
                        } else {
                            tokens.text_muted
                        }),
                )
                .with_layout(UiLayout::fixed(22.0, 22.0)),
            )
            .with_child(
                UiNode::new(
                    format!("project-settings.navigation.{}.title", item.slug()),
                    UiNodeKind::Label,
                )
                .with_text_key(key)
                .with_text_style(UiTextStyle {
                    size_px: 12.0,
                    line_height_px: 16.0,
                    weight: if selected {
                        UiFontWeight::Bold
                    } else {
                        UiFontWeight::Medium
                    },
                    ..UiTextStyle::body(if selected {
                        tokens.text
                    } else {
                        tokens.text_muted
                    })
                })
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fit_content()
                }),
            )
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                format!("project-settings.category:{}", item.slug()),
            )),
        );
    }
    root = root.with_child(list);
    UiSurface::new("editor.project-settings.navigation", palette, root)
}

/// Right-panel settings content for the active Project Settings category.
pub fn build_project_settings_category_panel(
    palette: StudioUiPalette,
    project: &Project,
    global_console_commands_enabled: bool,
    terrain: &ProjectSettingsTerrainState,
    cameras: &[ProjectSettingsCameraOption],
    category: ProjectSettingsCategory,
) -> UiSurface {
    let mut scroll = UiNode::scroll_view("project-settings.scroll", UiScrollAxis::Vertical)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Stretch,
            gap: 12.0,
            padding: UiSpacing::same(12.0),
            overflow: UiOverflow::ScrollY,
            grow: 1.0,
            ..UiLayout::default()
        });
    let mut sections: Vec<UiNode> = Vec::new();
    match category {
        ProjectSettingsCategory::General => {
            sections.push(overview(palette, project));
            sections.push(layout(palette, project));
            sections.push(saving(palette, project));
        }
        ProjectSettingsCategory::Editor => {
            sections.push(editor_view(palette, project));
            sections.push(game_camera(palette, project, cameras));
        }
        ProjectSettingsCategory::Graphics => {
            sections.push(graphics(palette, project));
        }
        ProjectSettingsCategory::World => {
            sections.push(lighting(palette));
            sections.push(terrain_section(palette, terrain));
        }
        ProjectSettingsCategory::Runtime => {
            sections.push(runtime(palette, project, global_console_commands_enabled));
        }
        ProjectSettingsCategory::Scripting => {
            sections.push(progress(palette, project));
            sections.push(scripting(palette, project));
        }
    }
    for mut section in sections {
        adapt_section_to_panel_width(&mut section);
        scroll = scroll.with_child(section);
    }
    let root = UiNode::new("project-settings.panel", UiNodeKind::Root)
        .with_class("project-settings-root")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            overflow: UiOverflow::Clip,
            ..UiLayout::fill(UiFlow::Column)
        })
        .with_style(palette.panel_style())
        .with_child(scroll);
    let mut surface = UiSurface::new("editor.project-settings.panel", palette, root);
    surface.style_sheet = project_settings_style_sheet(palette);
    surface
}

pub fn build_project_settings_backdrop_surface(palette: StudioUiPalette) -> UiSurface {
    let root = UiNode::new("project-settings.backdrop", UiNodeKind::Overlay)
        .with_class("project-settings-backdrop")
        .with_material(UiSurfaceMaterial::BackdropScrim)
        .with_layout(UiLayout::fill(UiFlow::None))
        .focusable()
        .with_event(UiEventBinding::command(
            UiEventKind::Click,
            "project-settings.close",
        ))
        .with_event(UiEventBinding::command(
            UiEventKind::KeyPress("escape".to_string()),
            "project-settings.close",
        ));
    UiSurface::new("editor.project-settings.backdrop", palette, root)
}

fn settings_search_matches(language: Language, query: &str, keys: &[&str]) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    keys.iter().any(|key| {
        let text = raf_core::i18n::t(key, language).to_lowercase();
        text.contains(&query) || key.to_lowercase().contains(&query)
    })
}

fn push_filtered_section(
    scroll: UiNode,
    section_count: &mut usize,
    language: Language,
    query: &str,
    keys: &[&str],
    node: UiNode,
) -> UiNode {
    if settings_search_matches(language, query, keys) {
        *section_count += 1;
        scroll.with_child(node)
    } else {
        scroll
    }
}

/// Game-only Project Settings modal: a category rail owns navigation, the
/// header carries project search and close, and the content pane renders the
/// existing real settings controls by category.
pub fn build_project_settings_modal_surface(
    palette: StudioUiPalette,
    project: &Project,
    global_console_commands_enabled: bool,
    terrain: &ProjectSettingsTerrainState,
    cameras: &[ProjectSettingsCameraOption],
    category: ProjectSettingsCategory,
    search: &str,
    language: Language,
) -> UiSurface {
    let tokens = palette.tokens();
    let mut root = UiNode::new("project-settings.modal", UiNodeKind::Panel)
        .with_class("project-settings-modal")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 0.0,
            overflow: UiOverflow::Clip,
            ..UiLayout::fill(UiFlow::Column)
        })
        .with_style(UiStyle {
            fill: tokens.surface_alt,
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: 6.0,
            opacity: 1.0,
        });

    let header = UiNode::new("project-settings.modal-header", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 10.0,
            padding: UiSpacing::xy(16.0, 0.0),
            ..UiLayout::fixed(0.0, 50.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_style(UiStyle {
            fill: tokens.surface,
            border: tokens.border,
            text: tokens.text,
            border_width: 0.0,
            radius: 0.0,
            opacity: 1.0,
        })
        .with_child(
            UiNode::new("project-settings.modal-title", UiNodeKind::Label)
                .with_text_key("project_settings.open")
                .with_text_style(UiTextStyle::panel_title(tokens.text))
                .with_layout(UiLayout::fit_content()),
        )
        .with_child(
            UiNode::new("project-settings.modal-separator", UiNodeKind::Label)
                .with_text_value("·")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(10.0, 20.0)),
        )
        .with_child(
            UiNode::new("project-settings.modal-project", UiNodeKind::Label)
                .with_text_value(project.name.clone())
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_layout(UiLayout::fixed(160.0, 20.0)),
        )
        .with_child(
            UiNode::new("project-settings.modal-spacer", UiNodeKind::Panel)
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::default()
                }),
        )
        .with_child(
            UiNode::text_input(
                "project-settings.search.control",
                UiTextInput {
                    value_key: "project-settings.search".to_string(),
                    placeholder_key: Some("project_settings.search_placeholder".to_string()),
                    max_length: 128,
                    multiline: false,
                    password: false,
                    submit_command: None,
                },
            )
            .with_class("project-settings-search-input")
            .with_accessibility_label_key("project_settings.search_placeholder")
            .with_layout(UiLayout::fixed(220.0, 28.0)),
        )
        .with_child(
            UiNode::new("project-settings.modal-close", UiNodeKind::Button)
                .with_class("world-particle-action")
                .with_icon(UiIcon::new(UiIconId::Close).with_size(UiIconSize::Small))
                .with_text_key("project_settings.close")
                .with_text_style(UiTextStyle::button(tokens.text))
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    align_items: UiAlign::Center,
                    gap: 5.0,
                    padding: UiSpacing::xy(10.0, 0.0),
                    ..UiLayout::fixed(82.0, 28.0)
                })
                .with_style(UiStyle {
                    fill: tokens.surface_raised,
                    border: tokens.border,
                    text: tokens.text,
                    border_width: 1.0,
                    radius: 4.0,
                    opacity: 1.0,
                })
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "project-settings.close",
                )),
        );
    root = root.with_child(header);

    let mut body = UiNode::new("project-settings.modal-body", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Stretch,
            gap: 0.0,
            grow: 1.0,
            ..UiLayout::fill(UiFlow::Row)
        });

    let mut rail = UiNode::new("project-settings.categories", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 3.0,
            padding: UiSpacing::same(10.0),
            ..UiLayout::fixed(196.0, 0.0).with_height_mode(UiSizeMode::Fill)
        })
        .with_style(UiStyle {
            fill: tokens.surface,
            border: tokens.border,
            text: tokens.text,
            border_width: 0.0,
            radius: 0.0,
            opacity: 1.0,
        });
    for item in ProjectSettingsCategory::ALL {
        let selected = item == category;
        rail = rail.with_child(
            UiNode::new(
                format!("project-settings.category.{}", item.slug()),
                UiNodeKind::Button,
            )
            .with_class(if selected {
                "project-settings-category-active"
            } else {
                "project-settings-category"
            })
            .with_accessibility_role(raf_ui::UiAccessibilityRole::Tab)
            .with_accessibility_selected(selected)
            .with_accessibility_label_key(item.label_key())
            .with_tooltip_key(item.label_key())
            .focusable()
            .with_text_key(item.label_key())
            .with_icon(
                UiIcon::new(item.icon())
                    .with_size(UiIconSize::Small)
                    .with_tint(if selected {
                        tokens.accent
                    } else {
                        tokens.text_muted
                    }),
            )
            .with_text_style(UiTextStyle {
                size_px: 12.0,
                line_height_px: 16.0,
                ..UiTextStyle::button(if selected {
                    tokens.text
                } else {
                    tokens.text_muted
                })
            })
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                gap: 8.0,
                padding: UiSpacing::xy(10.0, 0.0),
                ..UiLayout::fixed(0.0, 34.0).with_width_mode(UiSizeMode::Fill)
            })
            .with_style(UiStyle {
                fill: if selected {
                    tokens.surface_raised
                } else {
                    [0, 0, 0, 0]
                },
                border: if selected {
                    tokens.accent
                } else {
                    [0, 0, 0, 0]
                },
                text: if selected { tokens.text } else { tokens.text_muted },
                border_width: if selected { 1.0 } else { 0.0 },
                radius: 4.0,
                opacity: 1.0,
            })
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                format!("project-settings.category:{}", item.slug()),
            )),
        );
    }
    body = body.with_child(rail);

    let mut scroll = UiNode::scroll_view("project-settings.scroll", UiScrollAxis::Vertical)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Stretch,
            gap: 14.0,
            padding: UiSpacing::same(18.0),
            overflow: UiOverflow::ScrollY,
            grow: 1.0,
            ..UiLayout::default()
        });
    let mut section_count = 0usize;
    let global_search = !search.trim().is_empty();
    if category == ProjectSettingsCategory::General || global_search {
            scroll = push_filtered_section(
                scroll,
                &mut section_count,
                language,
                search,
                &["app.project_overview", "app.project_name", "app.project_type", "app.project_path"],
                overview(palette, project),
            );
            scroll = push_filtered_section(
                scroll,
                &mut section_count,
                language,
                search,
                &["app.project_layout", "app.show_hierarchy_panel", "app.show_properties_panel"],
                layout(palette, project),
            );
            scroll = push_filtered_section(
                scroll,
                &mut section_count,
                language,
                search,
                &["app.project_saving", "app.project_save_mode", "app.project_save_mode_standard"],
                saving(palette, project),
            );
    }
    if category == ProjectSettingsCategory::Editor || global_search {
            scroll = push_filtered_section(
                scroll,
                &mut section_count,
                language,
                search,
                &["app.project_editor_view", "app.project_editor_initial_view", "app.project_game_view"],
                editor_view(palette, project),
            );
            scroll = push_filtered_section(
                scroll,
                &mut section_count,
                language,
                search,
                &["app.project_game_camera", "app.project_game_view", "app.project_camera_bound"],
                game_camera(palette, project, cameras),
            );
    }
    if category == ProjectSettingsCategory::Graphics || global_search {
            scroll = push_filtered_section(
                scroll,
                &mut section_count,
                language,
                search,
                &[
                    "app.graphics_policy",
                    "app.viewport_resolution",
                    "app.geometry_detail",
                    "app.texture_quality",
                    "app.large_scene_culling",
                    "app.particle_runtime_enabled",
                    "app.particle_quality",
                    "app.particle_runtime_max",
                    "app.allow_gpu_features",
                ],
                graphics(palette, project),
            );
    }
    if category == ProjectSettingsCategory::World || global_search {
            scroll = push_filtered_section(
                scroll,
                &mut section_count,
                language,
                search,
                &["app.project_lighting", "lighting.title"],
                lighting(palette),
            );
            scroll = push_filtered_section(
                scroll,
                &mut section_count,
                language,
                search,
                &["terrain.tab", "app.terrain"],
                terrain_section(palette, terrain),
            );
    }
    if category == ProjectSettingsCategory::Runtime || global_search {
            scroll = push_filtered_section(
                scroll,
                &mut section_count,
                language,
                search,
                &[
                    "app.project_runtime",
                    "app.enable_audio",
                    "app.enable_physics",
                    "runtime.fixed_hz",
                    "app.enable_console_commands",
                ],
                runtime(palette, project, global_console_commands_enabled),
            );
    }
    if category == ProjectSettingsCategory::Scripting || global_search {
            scroll = push_filtered_section(
                scroll,
                &mut section_count,
                language,
                search,
                &["runtime.progress_title", "runtime.progress_enabled"],
                progress(palette, project),
            );
            scroll = push_filtered_section(
                scroll,
                &mut section_count,
                language,
                search,
                &["app.project_scripting", "app.enable_scripting", "project-settings.script-mode.rhai"],
                scripting(palette, project),
            );
    }
    if section_count == 0 {
        scroll = scroll.with_child(
            UiNode::new("project-settings.no-results", UiNodeKind::Label)
                .with_text_key("project_settings.no_results")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 42.0).with_width_mode(UiSizeMode::Fill)),
        );
    }
    body = body.with_child(scroll);
    root = root.with_child(body);

    let mut sheet = project_settings_style_sheet(palette);
    sheet.rules.push(
        UiStyleRule::new(
            UiStyleSelector::Class("project-settings-search-input".to_string()),
            UiStylePatch {
                fill: Some(tokens.surface_alt),
                border: Some(tokens.border),
                text: Some(tokens.text),
                border_width: Some(1.0),
                radius: Some(4.0),
                ..UiStylePatch::default()
            },
        )
        .when(UiStyleRuleState::Always),
    );
    let mut surface = UiSurface::new("editor.project-settings.modal", palette, root);
    surface.style_sheet = sheet;
    surface
}

/// World workspace inspector panel for project-backed world systems. The
/// controls keep their Project Settings identifiers so every change goes
/// through the existing validated project mutation path.
pub fn build_world_system_panel(
    palette: StudioUiPalette,
    system: WorldSystem,
    project: &Project,
    scene: &raf_core::scene::SceneGraph,
    language: Language,
) -> UiSurface {
    let tokens = palette.tokens();
    let mut root = UiNode::new(format!("world-system.{}.root", system.slug()), UiNodeKind::Root)
        .with_class("project-settings-root")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            overflow: UiOverflow::Clip,
            ..UiLayout::fill(UiFlow::Column)
        })
        .with_style(palette.panel_style());
    let mut scroll = UiNode::scroll_view(
        format!("world-system.{}.scroll", system.slug()),
        UiScrollAxis::Vertical,
    )
    .with_layout(UiLayout {
        flow: UiFlow::Column,
        align_items: UiAlign::Stretch,
        gap: 12.0,
        padding: UiSpacing::same(12.0),
        overflow: UiOverflow::ScrollY,
        grow: 1.0,
        ..UiLayout::default()
    });
    match system {
        WorldSystem::Audio => {
            let sources = scene
                .iter()
                .filter(|(_, node)| !node.audio_source.clip.trim().is_empty())
                .count();
            scroll = scroll
                .with_child(
                    section(palette, "world-system.audio.section", "world.audio")
                        .with_child(toggle_row(
                            palette,
                            "project-settings.enable-audio",
                            "app.enable_audio",
                            "project-settings.enable-audio",
                            project.settings.enable_audio,
                        ))
                        .with_child(toggle_row(
                            palette,
                            "project-settings.spatial-audio",
                            "app.audio_spatial_enabled",
                            "project-settings.spatial-audio",
                            project.settings.runtime.audio.spatial_audio,
                        ))
                        .with_child(range_row_disabled(
                            palette,
                            "project-settings.audio-master",
                            "app.audio_master_volume",
                            "project-settings.audio-master",
                            project.settings.runtime.audio.master_volume,
                            0.0,
                            1.0,
                            0.01,
                            format!("{:.2}", project.settings.runtime.audio.master_volume),
                            !project.settings.enable_audio,
                        ))
                        .with_child(range_row_disabled(
                            palette,
                            "project-settings.audio-music",
                            "app.audio_music_volume",
                            "project-settings.audio-music",
                            project.settings.runtime.audio.music_volume,
                            0.0,
                            1.0,
                            0.01,
                            format!("{:.2}", project.settings.runtime.audio.music_volume),
                            !project.settings.enable_audio,
                        ))
                        .with_child(range_row_disabled(
                            palette,
                            "project-settings.audio-sfx",
                            "app.audio_sfx_volume",
                            "project-settings.audio-sfx",
                            project.settings.runtime.audio.sfx_volume,
                            0.0,
                            1.0,
                            0.01,
                            format!("{:.2}", project.settings.runtime.audio.sfx_volume),
                            !project.settings.enable_audio,
                        ))
                        .with_child(range_row_disabled(
                            palette,
                            "project-settings.audio-voice",
                            "app.audio_voice_volume",
                            "project-settings.audio-voice",
                            project.settings.runtime.audio.voice_volume,
                            0.0,
                            1.0,
                            0.01,
                            format!("{:.2}", project.settings.runtime.audio.voice_volume),
                            !project.settings.enable_audio,
                        ))
                        .with_child(range_row_disabled(
                            palette,
                            "project-settings.audio-ambient",
                            "app.audio_ambient_volume",
                            "project-settings.audio-ambient",
                            project.settings.runtime.audio.ambient_volume,
                            0.0,
                            1.0,
                            0.01,
                            format!("{:.2}", project.settings.runtime.audio.ambient_volume),
                            !project.settings.enable_audio,
                        ))
                        .with_child(info_row(
                            palette,
                            "world.audio_scene_sources",
                            sources.to_string(),
                        )),
                );
        }
        WorldSystem::PostFx => {
            scroll = scroll.with_child(
                section(palette, "world-system.postfx.section", "world.post_fx")
                    .with_child(toggle_row(
                        palette,
                        "project-settings.allow-gpu-features",
                        "app.allow_gpu_features",
                        "project-settings.allow-gpu-features",
                        project.settings.allow_gpu_features,
                    ))
                    .with_child(segment_row(
                        palette,
                        "project-settings.viewport-resolution",
                        "app.viewport_resolution",
                        &[
                            (
                                "app.graphics_efficiency",
                                "project-settings.viewport-resolution.efficient",
                                project.settings.viewport_resolution
                                    == ViewportResolutionMode::Efficient,
                            ),
                            (
                                "app.graphics_adaptive",
                                "project-settings.viewport-resolution.adaptive",
                                project.settings.viewport_resolution
                                    == ViewportResolutionMode::Adaptive,
                            ),
                            (
                                "app.graphics_full_resolution",
                                "project-settings.viewport-resolution.full",
                                project.settings.viewport_resolution
                                    == ViewportResolutionMode::FullResolution,
                            ),
                        ],
                    ))
                    .with_child(segment_row(
                        palette,
                        "project-settings.geometry-detail",
                        "app.geometry_detail",
                        &[
                            (
                                "app.graphics_efficiency",
                                "project-settings.geometry-detail.efficient",
                                project.settings.geometry_detail == GeometryDetailMode::Efficient,
                            ),
                            (
                                "app.graphics_adaptive",
                                "project-settings.geometry-detail.adaptive",
                                project.settings.geometry_detail == GeometryDetailMode::Adaptive,
                            ),
                            (
                                "app.graphics_detailed",
                                "project-settings.geometry-detail.detailed",
                                project.settings.geometry_detail == GeometryDetailMode::Detailed,
                            ),
                        ],
                    ))
                    .with_child(segment_row(
                        palette,
                        "project-settings.texture-quality",
                        "app.texture_quality",
                        &[
                            (
                                "app.graphics_efficiency",
                                "project-settings.texture-quality.efficient",
                                project.settings.texture_quality == TextureQualityMode::Efficient,
                            ),
                            (
                                "app.graphics_adaptive",
                                "project-settings.texture-quality.adaptive",
                                project.settings.texture_quality == TextureQualityMode::Adaptive,
                            ),
                            (
                                "app.graphics_detailed",
                                "project-settings.texture-quality.detailed",
                                project.settings.texture_quality == TextureQualityMode::Detailed,
                            ),
                        ],
                    ))
                    .with_child(toggle_row(
                        palette,
                        "project-settings.scene-packet-reuse",
                        "app.scene_packet_reuse",
                        "project-settings.scene-packet-reuse",
                        project.settings.scene_packet_reuse,
                    )),
            );
        }
        WorldSystem::Physics => {
            scroll = scroll.with_child(
                section(palette, "world-system.physics.section", "world.physics")
                    .with_child(toggle_row(
                        palette,
                        "project-settings.enable-physics",
                        "app.enable_physics",
                        "project-settings.enable-physics",
                        project.settings.enable_physics,
                    ))
                    .with_child(toggle_row(
                        palette,
                        "project-settings.proximity",
                        "starter.proximity",
                        "project-settings.proximity",
                        project.settings.runtime.proximity,
                    ))
                    .with_child(toggle_row_disabled(
                        palette,
                        "project-settings.advanced-physics",
                        "runtime.advanced_physics",
                        "project-settings.advanced-physics",
                        project.settings.runtime.advanced_physics,
                        !project.settings.enable_physics,
                    ))
                    .with_child(toggle_row_disabled(
                        palette,
                        "project-settings.physics-debug-draw",
                        "runtime.physics_debug_draw",
                        "project-settings.physics-debug-draw",
                        project.settings.runtime.physics_debug_draw,
                        !project.settings.enable_physics,
                    ))
                    .with_child(info_row(
                        palette,
                        "runtime.gravity_vector",
                        format!(
                            "[{:.2}, {:.2}, {:.2}]",
                            project.settings.runtime.gravity.x,
                            project.settings.runtime.gravity.y,
                            project.settings.runtime.gravity.z
                        ),
                    ))
                    .with_child(range_row_disabled(
                        palette,
                        "project-settings.character-jump-height",
                        "runtime.character_jump_height",
                        "project-settings.character-jump-height",
                        project.settings.runtime.character_jump_height,
                        0.0,
                        20.0,
                        0.05,
                        format!("{:.2}", project.settings.runtime.character_jump_height),
                        !project.settings.enable_physics,
                    ))
                    .with_child(range_row_disabled(
                        palette,
                        "project-settings.character-speed",
                        "runtime.character_speed",
                        "project-settings.character-speed",
                        project.settings.runtime.character_speed,
                        0.0,
                        100.0,
                        0.1,
                        format!("{:.2}", project.settings.runtime.character_speed),
                        !project.settings.enable_physics,
                    ))
                    .with_child(range_row_disabled(
                        palette,
                        "project-settings.character-max-slope",
                        "runtime.character_max_slope",
                        "project-settings.character-max-slope",
                        project.settings.runtime.character_max_slope_degrees,
                        0.0,
                        89.0,
                        1.0,
                        format!("{:.0}", project.settings.runtime.character_max_slope_degrees),
                        !project.settings.enable_physics,
                    )),
            );
        }
        WorldSystem::Streaming => {
            scroll = scroll.with_child(
                section(palette, "world-system.streaming.section", "world.streaming")
                    .with_child(toggle_row(
                        palette,
                        "project-settings.world-streaming",
                        "app.large_scene_culling",
                        "project-settings.world-streaming",
                        project.settings.world_streaming_enabled,
                    ))
                    .with_child(info_row(
                        palette,
                        "app.large_scene_culling",
                        if project.settings.world_streaming_enabled {
                            raf_core::i18n::t("world.enabled", language)
                        } else {
                            raf_core::i18n::t("world.disabled", language)
                        },
                    ))
                    .with_child(range_row_disabled(
                        palette,
                        "project-settings.stream-region-size",
                        "app.world_stream_region_size",
                        "project-settings.stream-region-size",
                        project.settings.world_stream_region_size,
                        32.0,
                        512.0,
                        16.0,
                        format!("{:.0} m", project.settings.world_stream_region_size),
                        !project.settings.world_streaming_enabled,
                    ))
                    .with_child(range_row_disabled(
                        palette,
                        "project-settings.stream-radius",
                        "app.world_stream_radius",
                        "project-settings.stream-radius",
                        project.settings.world_stream_load_radius as f32,
                        1.0,
                        8.0,
                        1.0,
                        project.settings.world_stream_load_radius.to_string(),
                        !project.settings.world_streaming_enabled,
                    )),
            );
        }
        _ => {}
    }
    if scroll.children.is_empty() {
        scroll = scroll.with_child(
            UiNode::new(format!("world-system.{}.empty", system.slug()), UiNodeKind::Label)
                .with_text_key(system.description_key())
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 42.0).with_width_mode(UiSizeMode::Fill)),
        );
    }
    root = root.with_child(scroll);
    let mut surface = UiSurface::new(
        format!("editor.world.system.{}", system.slug()),
        palette,
        root,
    );
    surface.style_sheet = project_settings_style_sheet(palette);
    surface
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_settings_surface_orders_game_sections_and_links_lighting() {
        let surface = build_project_settings_surface(
            StudioUiPalette::IndustrialDark,
            &Project {
                id: uuid::Uuid::new_v4(),
                name: "Demo".to_string(),
                project_type: raf_core::project::ProjectType::Game,
                path: std::path::PathBuf::from("."),
                created_at: chrono::Utc::now(),
                modified_at: chrono::Utc::now(),
                engine_version: "0.9.0".to_string(),
                settings: Default::default(),
            },
            false,
            &ProjectSettingsTerrainState::default(),
            &[],
        );
        let scroll = &surface.root.children[1];
        let ids = scroll
            .children
            .iter()
            .map(|node| node.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            ids,
            vec![
                "project-settings.overview",
                "project-settings.layout",
                "project-settings.saving",
                "project-settings.editor-view",
                "project-settings.game-camera",
                "project-settings.graphics",
                "project-settings.runtime",
                "project-settings.lighting",
                "project-settings.terrain",
                "project-settings.progress",
                "project-settings.scripting",
            ]
        );
        assert!(surface
            .root
            .find("project-settings.default-view.project-settings.default-view.2d")
            .is_some());
        assert!(surface
            .root
            .find("project-settings.default-view.project-settings.default-view.3d")
            .is_some());
        assert!(surface
            .root
            .find("project-settings.runtime-fps-limit.control")
            .is_some());
        assert!(surface
            .root
            .find("project-settings.open-lighting")
            .is_some());
    }

    #[test]
    fn project_settings_cards_are_bounded_and_toggles_use_checkboxes() {
        let project = Project {
            id: uuid::Uuid::new_v4(),
            name: "Demo".to_string(),
            project_type: raf_core::project::ProjectType::Game,
            path: std::path::PathBuf::from("."),
            created_at: chrono::Utc::now(),
            modified_at: chrono::Utc::now(),
            engine_version: "0.9.0".to_string(),
            settings: Default::default(),
        };
        let surface = build_project_settings_surface(
            StudioUiPalette::IndustrialDark,
            &project,
            true,
            &ProjectSettingsTerrainState::default(),
            &[],
        );

        let overview = surface
            .root
            .find("project-settings.overview")
            .expect("overview section");
        assert_eq!(overview.layout.basis[0], CONTENT_WIDTH);
        assert_eq!(overview.layout.width_mode, UiSizeMode::Fixed);
        assert!(surface
            .root
            .find("project-settings.geometry-detail.control")
            .is_some());
        assert!(surface
            .root
            .find("project-settings.geometry-detail-description")
            .is_some());

        let toggle = surface
            .root
            .find("project-settings.show-hierarchy.control")
            .and_then(|node| node.control.toggle())
            .expect("project checkbox");
        assert_eq!(toggle.presentation, UiTogglePresentation::Checkbox);
        assert_eq!(
            surface
                .root
                .find("project-settings.show-hierarchy.control")
                .and_then(|node| node.accessibility_label_key.as_deref()),
            Some("app.show_hierarchy_panel")
        );
    }

    #[test]
    fn the_game_camera_section_lists_readable_camera_options() {
        let mut scene = raf_core::scene::SceneGraph::new();
        let id = scene.add_root("Player Camera");
        scene.get_mut(id).unwrap().game_camera =
            Some(raf_core::runtime_config::GameCamera::two_d());
        let uuid = scene.get(id).unwrap().uuid;
        let mut project = Project {
            id: uuid::Uuid::new_v4(),
            name: "Demo".to_string(),
            project_type: raf_core::project::ProjectType::Game,
            path: std::path::PathBuf::from("."),
            created_at: chrono::Utc::now(),
            modified_at: chrono::Utc::now(),
            engine_version: "0.9.0".to_string(),
            settings: Default::default(),
        };
        project.settings.runtime.view_mode = RuntimeViewMode::TwoD;
        project.settings.runtime.active_camera = Some(uuid);
        let cameras = project_camera_options(&scene);
        assert_eq!(cameras.len(), 1);
        assert_eq!(cameras[0].name, "Player Camera");
        assert!(cameras[0].orthographic);

        let surface = build_project_settings_surface(
            StudioUiPalette::IndustrialDark,
            &project,
            true,
            &ProjectSettingsTerrainState::default(),
            &cameras,
        );
        assert!(surface.root.find("project-settings.game-camera").is_some());
        assert!(surface
            .root
            .find(&format!("project-settings.game-camera.option.{uuid}"))
            .is_some());
        assert!(surface
            .root
            .find("project-settings.game-view.project-settings.game-view.2d")
            .is_some());
        assert!(surface
            .root
            .find("project-settings.runtime-active_camera")
            .is_none());
    }
}
