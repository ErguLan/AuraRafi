//! Contextual particle system asset editor mounted in the Inspector panel.
//!
//! The surface is declarative: it renders the draft asset, transient section
//! state and semantic value keys. File IO and preview snapshot ownership stay
//! in `particle_system_host`.

use raf_particles::ParticleSystemAsset;
use raf_render::api_graphic_basic::ui_surface::{StudioUiPalette, UiIcon, UiIconSize, UiSurface};
use raf_ui::{
    UiAccessibilityRole, UiAlign, UiCompactMode, UiEventBinding, UiEventKind, UiFlow, UiIconId,
    UiLayout, UiNode, UiNodeKind, UiOverflow, UiScrollAxis, UiSizeMode, UiSpacing, UiStyle,
    UiTextStyle,
};

#[path = "particle_editor_fields.rs"]
mod particle_editor_fields;
#[path = "particle_editor_sections.rs"]
mod particle_editor_sections;

use particle_editor_fields::{
    action_button, collapsible_section, editor_styles, label, number, text_row, value_button,
    value_label,
};
use particle_editor_sections::emitter_section;

pub(crate) use particle_editor_sections::color_popover_surface;

/// Transient editor state that does not belong in the asset document.
#[derive(Debug, Clone, Default)]
pub struct ParticleEditorUiState {
    pub selected_emitter: usize,
    pub open_color: Option<String>,
    pub warnings: Vec<String>,
    pub collapsed_sections: Vec<String>,
    pub pending_save_confirm: bool,
    pub recent_colors: Vec<[u8; 3]>,
    pub dirty: bool,
}

impl ParticleEditorUiState {
    pub fn collapsed(&self, slug: &str) -> bool {
        self.collapsed_sections.iter().any(|entry| entry == slug)
    }
}

fn header_action(
    palette: StudioUiPalette,
    id: &str,
    key: &str,
    command: &str,
    accent: bool,
) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new(id, UiNodeKind::Button)
        .with_class("particle-editor-action")
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            justify_content: raf_ui::UiJustify::Center,
            padding: UiSpacing::xy(8.0, 0.0),
            min_size: [0.0, 28.0],
            ..UiLayout::fixed(0.0, 28.0)
        })
        .with_style(UiStyle {
            fill: if accent {
                tokens.accent
            } else {
                tokens.surface_raised
            },
            border: if accent {
                tokens.accent_hot
            } else {
                tokens.border
            },
            text: if accent {
                [18, 18, 20, 255]
            } else {
                tokens.text
            },
            border_width: 1.0,
            radius: 4.0,
            opacity: 1.0,
        })
        .with_text_key(key)
        .with_text_style(UiTextStyle::button(if accent {
            [18, 18, 20, 255]
        } else {
            tokens.text
        }))
        .with_tooltip_key(key)
        .with_accessibility_label_key(key)
        .with_accessibility_role(UiAccessibilityRole::Button)
        .focusable()
        .with_event(UiEventBinding::command(UiEventKind::Click, command))
}

fn context_header(
    palette: StudioUiPalette,
    asset_path: &str,
    ui: &ParticleEditorUiState,
    preview_entity: Option<&str>,
) -> UiNode {
    let tokens = palette.tokens();
    let status_key = if ui.pending_save_confirm {
        "particle_editor.confirm_save_hint"
    } else if !ui.dirty {
        "particle_editor.saved"
    } else if ui.warnings.is_empty() {
        "particle_editor.saved_draft"
    } else {
        "particle_editor.warnings"
    };
    let title_row = UiNode::new("particle_editor.header.top", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            ..UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new("particle_editor.header.icon", UiNodeKind::Label)
                .with_icon(
                    UiIcon::new(UiIconId::Particles)
                        .with_size(UiIconSize::Small)
                        .with_tint(tokens.accent),
                )
                .with_layout(UiLayout::fixed(20.0, 24.0)),
        )
        .with_child(
            UiNode::new("particle_editor.title", UiNodeKind::Label)
                .with_text_key("particle_editor.title")
                .with_text_style(UiTextStyle::panel_title(tokens.text))
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fit_content()
                }),
        )
        .with_child(
            UiNode::new("particle_editor.close", UiNodeKind::Button)
                .with_class("particle-editor-action")
                .with_layout(UiLayout::fixed(28.0, 26.0))
                .with_style(UiStyle {
                    fill: tokens.surface_raised,
                    border: tokens.border,
                    text: tokens.text,
                    border_width: 1.0,
                    radius: 4.0,
                    opacity: 1.0,
                })
                .with_icon(
                    UiIcon::new(UiIconId::Close)
                        .with_size(UiIconSize::Small)
                        .with_tint(tokens.text),
                )
                .with_tooltip_key("particle_editor.close_tip")
                .with_accessibility_label_key("particle_editor.close")
                .with_accessibility_role(UiAccessibilityRole::Button)
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "particle_editor.close",
                )),
        );
    let mut header = UiNode::new("particle_editor.header", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 5.0,
            padding: UiSpacing::same(8.0),
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(title_row)
        .with_child(value_label(
            palette,
            "particle_editor.path",
            asset_path.to_string(),
        ))
        .with_child(
            label(palette, "particle_editor.status", status_key).with_text_style(UiTextStyle {
                size_px: 10.0,
                line_height_px: 14.0,
                ..UiTextStyle::body(if ui.pending_save_confirm {
                    tokens.warning
                } else {
                    tokens.text_muted
                })
            }),
        );
    let mut actions = UiNode::new("particle_editor.header.actions", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            compact: UiCompactMode::Wrap,
            gap: 5.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(header_action(
            palette,
            "particle_editor.save",
            if ui.pending_save_confirm {
                "particle_editor.save_confirm"
            } else {
                "particle_editor.save"
            },
            "particle_editor.save",
            ui.pending_save_confirm,
        ));
    if let Some(entity) = preview_entity {
        // Keep the caption and the entity name together at their natural
        // width. A filling label inside the wrapping toolbar squeezed the
        // caption into a clipped two-line column beside the Save button.
        actions = actions.with_child(
            UiNode::new(
                "particle_editor.preview-entity",
                UiNodeKind::Panel,
            )
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                gap: 4.0,
                ..UiLayout::fit_content()
            })
            .with_child(
                label(
                    palette,
                    "particle_editor.preview-entity-label",
                    "particle_editor.preview_entity",
                )
                .with_layout(UiLayout::fit_content()),
            )
            .with_child(
                value_label(
                    palette,
                    "particle_editor.preview-entity-name",
                    entity.to_string(),
                )
                .with_layout(UiLayout::fit_content()),
            ),
        );
    } else {
        actions = actions.with_child(header_action(
            palette,
            "particle_editor.place",
            "particle_editor.place_in_scene",
            "particle_editor.place",
            true,
        ));
    }
    header = header.with_child(actions).with_child(
        label(
            palette,
            "particle_editor.save-hint",
            if asset_path.is_empty() {
                "particle_editor.no_asset_path"
            } else {
                "particle_editor.save_hint"
            },
        )
        .with_text_style(UiTextStyle {
            size_px: 10.0,
            line_height_px: 14.0,
            ..UiTextStyle::body(tokens.text_muted)
        }),
    );
    header
}

pub fn contextual_editor_surface(
    palette: StudioUiPalette,
    asset: &ParticleSystemAsset,
    asset_path: &str,
    ui: &ParticleEditorUiState,
    texture_options: &[String],
    preview_entity: Option<&str>,
) -> UiSurface {
    let mut root = UiNode::new("particle_editor.context", UiNodeKind::Panel)
        .with_style(palette.panel_style())
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 0.0,
            padding: UiSpacing::same(10.0),
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(context_header(palette, asset_path, ui, preview_entity));

    root = root.with_child(collapsible_section(
        palette,
        "particle_editor.section.asset",
        "particle_editor.asset",
        "asset",
        ui.collapsed("asset"),
        || {
            vec![
                text_row(
                    palette,
                    "particle_editor.name-row",
                    "particle_editor.asset_name",
                    "name",
                    &asset.name,
                ),
                value_label(
                    palette,
                    "particle_editor.asset-path",
                    asset_path.to_string(),
                ),
            ]
        },
    ));
    root = root.with_child(collapsible_section(
        palette,
        "particle_editor.budget",
        "particle_editor.budget",
        "budget",
        ui.collapsed("budget"),
        || {
            vec![
                number(
                    palette,
                    "particle_editor.budget.max_particles",
                    "particle_editor.max_particles",
                    "budget.max_particles",
                    asset.budget.max_particles as f32,
                    0.0,
                    1_000_000.0,
                    50.0,
                ),
                number(
                    palette,
                    "particle_editor.budget.max_sprites",
                    "particle_editor.max_sprites",
                    "budget.max_sprites",
                    asset.budget.max_sprites as f32,
                    0.0,
                    1_000_000.0,
                    50.0,
                ),
            ]
        },
    ));

    let emitters_header = UiNode::new("particle_editor.emitters-header", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            ..UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(label(
            palette,
            "particle_editor.emitters-label",
            "particle_editor.emitters",
        ))
        .with_child(action_button(
            palette,
            "particle_editor.emitter.add",
            "particle_editor.add_emitter",
            "particle_editor.emitter.add",
            false,
        ));
    root = root.with_child(emitters_header);

    if asset.emitters.is_empty() {
        root = root.with_child(label(
            palette,
            "particle_editor.no-emitters",
            "particle_editor.no_emitters",
        ));
    } else {
        let mut selector = UiNode::new("particle_editor.emitter-selector", UiNodeKind::Toolbar)
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                compact: UiCompactMode::Wrap,
                gap: 4.0,
                ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
            });
        for (index, emitter) in asset.emitters.iter().enumerate() {
            selector = selector.with_child(value_button(
                palette,
                format!("particle_editor.emitter.select.{index}"),
                emitter.name.clone(),
                format!("particle_editor.emitter.select:{index}"),
                ui.selected_emitter == index,
            ));
        }
        root = root.with_child(selector);
        let selected = ui.selected_emitter.min(asset.emitters.len() - 1);
        root = root.with_child(emitter_section(
            palette,
            asset,
            selected,
            ui,
            texture_options,
        ));
    }

    if !ui.warnings.is_empty() {
        root = root.with_child(collapsible_section(
            palette,
            "particle_editor.warnings",
            "particle_editor.warnings",
            "warnings",
            ui.collapsed("warnings"),
            || {
                ui.warnings
                    .iter()
                    .enumerate()
                    .take(16)
                    .map(|(index, warning)| {
                        value_label(
                            palette,
                            format!("particle_editor.warning.{index}"),
                            warning.clone(),
                        )
                    })
                    .collect()
            },
        ));
    }

    let scroll = UiNode::scroll_view("particle_editor.scroll", UiScrollAxis::Vertical)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            overflow: UiOverflow::ScrollY,
            grow: 1.0,
            ..UiLayout::fill(UiFlow::Column)
        })
        .with_style(UiStyle {
            fill: palette.tokens().surface,
            border: palette.tokens().border,
            text: palette.tokens().text,
            border_width: 1.0,
            radius: 0.0,
            opacity: 1.0,
        })
        .with_child(root);

    let mut surface = UiSurface::new("editor.particle.system.context", palette, scroll);
    surface.style_sheet = editor_styles(palette);
    surface
}

/// Legacy entry point retained as a thin bridge for callers that still pass
/// editor state without preview entity information.
pub fn editor_surface(
    palette: StudioUiPalette,
    asset: &ParticleSystemAsset,
    asset_path: &str,
    ui: &ParticleEditorUiState,
    texture_options: &[String],
) -> UiSurface {
    contextual_editor_surface(palette, asset, asset_path, ui, texture_options, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find<'a>(node: &'a UiNode, id: &str) -> Option<&'a UiNode> {
        if node.id == id {
            return Some(node);
        }
        node.children.iter().find_map(|child| find(child, id))
    }

    #[test]
    fn collapsed_sections_hide_their_fields_but_keep_the_toggle() {
        let asset =
            raf_particles::parse_asset(crate::particle_assets::template("blank").unwrap().json)
                .unwrap();
        let ui = ParticleEditorUiState {
            collapsed_sections: vec!["flipbook".to_string(), "budget".to_string()],
            ..ParticleEditorUiState::default()
        };
        let surface = contextual_editor_surface(
            StudioUiPalette::StudioGray,
            &asset,
            "particles/Blank.rafparticle",
            &ui,
            &[],
            None,
        );
        assert!(find(&surface.root, "particle_editor.budget.toggle").is_some());
        assert!(find(&surface.root, "particle_editor.budget.max_particles").is_none());
        assert!(find(&surface.root, "particle_editor.emitter.0.flipbook.toggle").is_some());
        assert!(find(&surface.root, "particle_editor.emitter.0.flipbook-enabled").is_none());
        assert!(find(&surface.root, "particle_editor.place").is_some());
    }

    #[test]
    fn preview_entity_hides_place_action_and_shows_name() {
        let asset =
            raf_particles::parse_asset(crate::particle_assets::template("fire").unwrap().json)
                .unwrap();
        let surface = contextual_editor_surface(
            StudioUiPalette::StudioGray,
            &asset,
            "particles/Fire.rafparticle",
            &ParticleEditorUiState::default(),
            &[],
            Some("Fire"),
        );
        assert!(find(&surface.root, "particle_editor.place").is_none());
        assert!(find(&surface.root, "particle_editor.preview-entity-name").is_some());
    }
}
