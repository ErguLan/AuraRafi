use super::*;

pub(super) fn script_language_id(language: ScriptLanguage) -> &'static str {
    match language {
        ScriptLanguage::Rhai => "rhai",
        ScriptLanguage::Cpp => "cpp",
        ScriptLanguage::Nodes => "nodes",
    }
}

pub(super) fn script_language_key(language: ScriptLanguage) -> &'static str {
    match language {
        ScriptLanguage::Rhai => "app.project_script_language_rhai",
        ScriptLanguage::Cpp => "app.project_script_language_cpp",
        ScriptLanguage::Nodes => "app.project_script_language_nodes",
    }
}

pub(super) fn adapt_section_to_panel_width(node: &mut UiNode) {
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

    let mut list = UiNode::scroll_view("project-settings.navigation.list", UiScrollAxis::Vertical)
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
                text: if selected {
                    tokens.text
                } else {
                    tokens.text_muted
                },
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
