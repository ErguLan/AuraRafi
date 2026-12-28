use super::*;

pub(super) fn settings_search_matches(language: Language, query: &str, keys: &[&str]) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    keys.iter().any(|key| {
        let text = raf_core::i18n::t(key, language).to_lowercase();
        text.contains(&query) || key.to_lowercase().contains(&query)
    })
}

pub(super) fn push_filtered_section(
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
            UiNode::new("project-settings.modal-spacer", UiNodeKind::Panel).with_layout(UiLayout {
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

    let mut body =
        UiNode::new("project-settings.modal-body", UiNodeKind::Panel).with_layout(UiLayout {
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
                text: if selected {
                    tokens.text
                } else {
                    tokens.text_muted
                },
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
            &[
                "app.project_overview",
                "app.project_name",
                "app.project_type",
                "app.project_path",
            ],
            overview(palette, project),
        );
        scroll = push_filtered_section(
            scroll,
            &mut section_count,
            language,
            search,
            &[
                "app.project_layout",
                "app.show_hierarchy_panel",
                "app.show_properties_panel",
            ],
            layout(palette, project),
        );
        scroll = push_filtered_section(
            scroll,
            &mut section_count,
            language,
            search,
            &[
                "app.project_saving",
                "app.project_save_mode",
                "app.project_save_mode_standard",
            ],
            saving(palette, project),
        );
    }
    if category == ProjectSettingsCategory::Editor || global_search {
        scroll = push_filtered_section(
            scroll,
            &mut section_count,
            language,
            search,
            &[
                "app.project_editor_view",
                "app.project_editor_initial_view",
                "app.project_game_view",
            ],
            editor_view(palette, project),
        );
        scroll = push_filtered_section(
            scroll,
            &mut section_count,
            language,
            search,
            &[
                "app.project_game_camera",
                "app.project_game_view",
                "app.project_camera_bound",
            ],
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
            &[
                "app.project_scripting",
                "app.enable_scripting",
                "project-settings.script-mode.rhai",
            ],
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
