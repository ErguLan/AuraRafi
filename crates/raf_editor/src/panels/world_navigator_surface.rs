//! World navigator for the Game World workspace.
//!
//! Particle authoring lives in the contextual asset editor and the inline add
//! palette; World no longer mounts a separate particle page.

use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiFontWeight, UiIcon, UiIconId,
    UiIconSize, UiLayout, UiNode, UiNodeKind, UiOverflow, UiScrollAxis, UiSizeMode, UiSpacing,
    UiStyle, UiStylePatch, UiStyleRule, UiStyleRuleState, UiStyleSelector, UiStyleSheet,
    UiSurface, UiTextOverflow, UiTextStyle,
};

use crate::editor_workspace::WorldSystem;

fn row_style_sheet(palette: StudioUiPalette) -> UiStyleSheet {
    let tokens = palette.tokens();
    UiStyleSheet {
        rules: vec![
            UiStyleRule::new(
                UiStyleSelector::Class("world-nav-row".to_string()),
                UiStylePatch {
                    fill: Some([0, 0, 0, 0]),
                    border: Some([0, 0, 0, 0]),
                    text: Some(tokens.text),
                    border_width: Some(0.0),
                    radius: Some(5.0),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Always),
            UiStyleRule::new(
                UiStyleSelector::Class("world-nav-row".to_string()),
                UiStylePatch {
                    fill: Some(tokens.surface_raised),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Hovered),
            UiStyleRule::new(
                UiStyleSelector::Class("world-nav-row-active".to_string()),
                UiStylePatch {
                    fill: Some(tokens.selection),
                    border: Some(tokens.accent),
                    border_width: Some(1.0),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Always),
        ],
    }
}

fn section_label(palette: StudioUiPalette, id: &str, key: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(UiTextStyle {
            size_px: 10.0,
            line_height_px: 14.0,
            weight: UiFontWeight::Bold,
            ..UiTextStyle::body(palette.tokens().text_muted)
        })
        .with_layout(UiLayout {
            padding: UiSpacing::xy(6.0, 6.0),
            ..UiLayout::fixed(0.0, 24.0).with_width_mode(UiSizeMode::Fill)
        })
}

pub fn build_world_navigator_surface(
    palette: StudioUiPalette,
    active_system: WorldSystem,
    lighting_section: &str,
    compact: bool,
) -> UiSurface {
    let tokens = palette.tokens();
    let mut root = UiNode::new("world.navigator.root", UiNodeKind::Root)
        .with_class("world-navigator-root")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            padding: UiSpacing::same(4.0),
            overflow: UiOverflow::Clip,
            ..UiLayout::fill(UiFlow::Column)
        })
        .with_style(palette.panel_style())
        .with_child(
            UiNode::new("world.navigator.header", UiNodeKind::Toolbar)
                .with_class("world-navigator-header")
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    align_items: UiAlign::Center,
                    gap: 6.0,
                    padding: UiSpacing::xy(6.0, 0.0),
                    ..UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)
                })
                .with_child(
                    UiNode::new("world.navigator.header.icon", UiNodeKind::Label)
                        .with_icon(
                            UiIcon::new(UiIconId::World)
                                .with_size(UiIconSize::Small)
                                .with_tint(tokens.accent),
                        )
                        .with_layout(UiLayout::fixed(18.0, 22.0)),
                )
                .with_child(
                    UiNode::new("world.navigator.header.title", UiNodeKind::Label)
                        .with_text_key("workspace.world")
                        .with_text_style(UiTextStyle::panel_title(tokens.text))
                        .with_layout(UiLayout {
                            grow: 1.0,
                            ..UiLayout::fit_content()
                        }),
                )
                .with_child(
                    UiNode::new("world.navigator.add", UiNodeKind::Button)
                        .with_class("world-nav-row")
                        .with_layout(UiLayout::fixed(26.0, 24.0))
                        .with_style(UiStyle {
                            fill: tokens.surface_raised,
                            border: tokens.border,
                            text: tokens.text,
                            border_width: 1.0,
                            radius: 4.0,
                            opacity: 1.0,
                        })
                        .with_icon(
                            UiIcon::new(UiIconId::Add)
                                .with_size(UiIconSize::Small)
                                .with_tint(tokens.accent),
                        )
                        .with_tooltip_key("inline_palette.open")
                        .with_accessibility_label_key("inline_palette.open")
                        .with_accessibility_role(raf_ui::UiAccessibilityRole::Button)
                        .focusable()
                        .with_event(UiEventBinding::command(
                            UiEventKind::Click,
                            "inline-palette.open.world",
                        )),
                ),
        )
        .with_child(crate::panels::hierarchy_surface::tabs(
            palette,
            compact,
            "world",
        ))
        .with_child(
            UiNode::new("world.navigator.hint", UiNodeKind::Label)
                .with_text_key("world.navigator_hint")
                .with_text_style(UiTextStyle {
                    size_px: 10.0,
                    line_height_px: 14.0,
                    ..UiTextStyle::body(tokens.text_muted)
                })
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_layout(UiLayout {
                    padding: UiSpacing::xy(6.0, 2.0),
                    ..UiLayout::fixed(0.0, 22.0).with_width_mode(UiSizeMode::Fill)
                }),
        );

    let mut list = UiNode::scroll_view("world.navigator.list", UiScrollAxis::Vertical)
        .with_class("world-navigator-scroll")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 2.0,
            padding: UiSpacing::xy(2.0, 2.0),
            overflow: UiOverflow::ScrollY,
            grow: 1.0,
            ..UiLayout::default()
        });

    for system in WorldSystem::ALL {
        let active = system == active_system;
        let label_key = system.label_key();
        let mut row = UiNode::new(
            format!("world.system.{}", system.slug()),
            UiNodeKind::Button,
        )
        .with_class("world-nav-row")
        .with_class("world-system-row")
        .with_accessibility_role(raf_ui::UiAccessibilityRole::Tab)
        .with_accessibility_selected(active)
        .with_accessibility_label_key(label_key)
        .with_tooltip_key(label_key)
        .focusable()
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 8.0,
            padding: UiSpacing::xy(8.0, 3.0),
            ..UiLayout::fixed(0.0, 42.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_style(UiStyle {
            fill: if active {
                tokens.selection
            } else {
                [0, 0, 0, 0]
            },
            border: if active {
                tokens.accent
            } else {
                [0, 0, 0, 0]
            },
            text: if active { tokens.text } else { tokens.text_muted },
            border_width: if active { 1.0 } else { 0.0 },
            radius: 5.0,
            opacity: 1.0,
        })
        .with_child(
            UiNode::new(format!("world.system.{}.icon", system.slug()), UiNodeKind::Label)
                .with_icon(
                    UiIcon::new(system.icon())
                        .with_size(UiIconSize::Custom(16))
                        .with_tint(if active {
                            tokens.accent
                        } else {
                            tokens.text_muted
                        }),
                )
                .with_layout(UiLayout::fixed(22.0, 22.0)),
        )
        .with_child(
            UiNode::new(format!("world.system.{}.copy", system.slug()), UiNodeKind::Panel)
                .with_layout(UiLayout {
                    flow: UiFlow::Column,
                    gap: 0.0,
                    grow: 1.0,
                    ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                })
                .with_child(
                    UiNode::new(format!("world.system.{}.title", system.slug()), UiNodeKind::Label)
                        .with_text_key(label_key)
                        .with_text_style(UiTextStyle {
                            size_px: 12.0,
                            line_height_px: 16.0,
                            weight: if active {
                                UiFontWeight::Bold
                            } else {
                                UiFontWeight::Medium
                            },
                            ..UiTextStyle::body(if active {
                                tokens.text
                            } else {
                                tokens.text_muted
                            })
                        })
                        .with_layout(UiLayout::fixed(0.0, 16.0).with_width_mode(UiSizeMode::Fill)),
                )
                .with_child(
                    UiNode::new(
                        format!("world.system.{}.desc", system.slug()),
                        UiNodeKind::Label,
                    )
                    .with_text_key(system.description_key())
                    .with_text_style(UiTextStyle {
                        size_px: 10.0,
                        line_height_px: 14.0,
                        ..UiTextStyle::body(tokens.text_muted)
                    })
                    .with_text_overflow(UiTextOverflow::Ellipsis)
                    .with_layout(UiLayout::fixed(0.0, 14.0).with_width_mode(UiSizeMode::Fill)),
                ),
        )
        .with_event(UiEventBinding::command(
            UiEventKind::Click,
            format!("workspace.world-system:{}", system.slug()),
        ));
        if active {
            row = row.with_class("world-nav-row-active");
        }
        list = list.with_child(row);
    }

    if active_system.uses_lighting_panel() {
        list = list.with_child(UiNode::new(
            "world.navigator.lighting-divider",
            UiNodeKind::Separator,
        )
        .with_layout(UiLayout::fixed(0.0, 1.0).with_width_mode(UiSizeMode::Fill))
        .with_style(UiStyle {
            fill: tokens.border,
            ..UiStyle::transparent()
        }));
        list = list.with_child(section_label(
            palette,
            "world.navigator.lighting-title",
            "world.lighting_sections",
        ));
        for section in crate::panels::lighting_surface::SECTIONS {
            let active = *section == lighting_section;
            let key = format!("lighting.section_{section}");
            list = list.with_child(
                UiNode::new(
                    format!("world.lighting-section.{section}"),
                    UiNodeKind::Button,
                )
                .with_class("world-nav-row")
                .with_class(if active {
                    "world-nav-row-active"
                } else {
                    "world-lighting-row"
                })
                .with_accessibility_selected(active)
                .with_accessibility_label_key(key.clone())
                .with_tooltip_key(key.clone())
                .focusable()
                .with_text_key(key)
                .with_text_style(UiTextStyle {
                    size_px: 11.0,
                    line_height_px: 15.0,
                    weight: if active {
                        UiFontWeight::Bold
                    } else {
                        UiFontWeight::Medium
                    },
                    ..UiTextStyle::button(if active {
                        tokens.text
                    } else {
                        tokens.text_muted
                    })
                })
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    align_items: UiAlign::Center,
                    padding: UiSpacing::xy(10.0, 0.0),
                    ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill)
                })
                .with_style(UiStyle {
                    fill: if active {
                        tokens.selection
                    } else {
                        [0, 0, 0, 0]
                    },
                    border: if active {
                        tokens.accent
                    } else {
                        [0, 0, 0, 0]
                    },
                    text: if active { tokens.text } else { tokens.text_muted },
                    border_width: if active { 1.0 } else { 0.0 },
                    radius: 4.0,
                    opacity: 1.0,
                })
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    format!("lighting.section:{section}"),
                )),
            );
        }
    }

    root = root.with_child(list);
    let mut surface = UiSurface::new("editor.world.navigator", palette, root);
    surface.style_sheet = row_style_sheet(palette);
    surface
}
