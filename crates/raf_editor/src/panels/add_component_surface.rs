//! Inspector Add Component picker for Game entities.
//!
//! Every action maps to a real editor command: particles and audio attach
//! existing project assets, and camera adds the authored camera component.

use raf_core::config::Language;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiIcon, UiIconId, UiIconSize,
    UiLayout, UiNode, UiNodeKind, UiOverflow, UiScrollAxis, UiSizeMode, UiSpacing, UiStyle,
    UiSurface, UiSurfaceMaterial, UiTextOverflow, UiTextStyle,
};

pub fn build_add_component_backdrop_surface(palette: StudioUiPalette) -> UiSurface {
    let root = UiNode::new("add-component.backdrop", UiNodeKind::Overlay)
        .with_class("add-component-backdrop")
        .with_material(UiSurfaceMaterial::BackdropScrim)
        .with_layout(UiLayout::fill(UiFlow::None))
        .focusable()
        .with_event(UiEventBinding::command(
            UiEventKind::Click,
            "inspector.add-component.close",
        ))
        .with_event(UiEventBinding::command(
            UiEventKind::KeyPress("escape".to_string()),
            "inspector.add-component.close",
        ));
    UiSurface::new("editor.add-component.backdrop", palette, root)
}

fn action_row(
    palette: StudioUiPalette,
    id: String,
    icon: UiIconId,
    title_key: &str,
    title_fallback: Option<&str>,
    command: String,
    enabled: bool,
) -> UiNode {
    let tokens = palette.tokens();
    let mut label = UiNode::new(format!("{id}.title"), UiNodeKind::Label)
        .with_text_style(UiTextStyle::button(tokens.text))
        .with_layout(UiLayout {
            grow: 1.0,
            ..UiLayout::fixed(0.0, 18.0)
        });
    if let Some(value) = title_fallback {
        label = label.with_text_value(value.to_string()).with_tooltip_value(value.to_string());
    } else {
        label = label.with_text_key(title_key);
    }
    let row = UiNode::new(id.clone(), UiNodeKind::Button)
        .with_class("add-component-row")
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 8.0,
            padding: UiSpacing::xy(10.0, 0.0),
            ..UiLayout::fixed(0.0, 34.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_style(UiStyle {
            fill: tokens.surface_alt,
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: 4.0,
            opacity: if enabled { 1.0 } else { 0.5 },
        })
        .with_child(
            UiNode::new(format!("{id}.icon"), UiNodeKind::Label)
                .with_icon(
                    UiIcon::new(icon)
                        .with_size(UiIconSize::Custom(14))
                        .with_tint(if enabled { tokens.accent } else { tokens.text_muted }),
                )
                .with_layout(UiLayout::fixed(18.0, 20.0)),
        )
        .with_child(label)
        .with_child(
            UiNode::new(format!("{id}.action"), UiNodeKind::Label)
                .with_text_key("inspector.add_component.attach")
                .with_text_style(UiTextStyle {
                    size_px: 10.0,
                    line_height_px: 14.0,
                    ..UiTextStyle::body(tokens.text_muted)
                })
                .with_layout(UiLayout::fixed(54.0, 16.0)),
        )
        .focusable()
        .disabled(!enabled)
        .with_event(UiEventBinding::command(UiEventKind::Click, command));
    row
}

fn section_header(palette: StudioUiPalette, id: &str, title_key: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(title_key)
        .with_text_style(UiTextStyle::panel_title(palette.tokens().text))
        .with_layout(UiLayout {
            padding: UiSpacing::xy(2.0, 4.0),
            ..UiLayout::fixed(0.0, 24.0).with_width_mode(UiSizeMode::Fill)
        })
}

pub fn build_add_component_modal_surface(
    palette: StudioUiPalette,
    selected_name: Option<&str>,
    particle_assets: &[String],
    billboard_assets: &[String],
    audio_assets: &[String],
    particle_query: &str,
    language: Language,
) -> UiSurface {
    let tokens = palette.tokens();
    let can_attach = selected_name.is_some();
    let mut root = UiNode::new("add-component.root", UiNodeKind::Panel)
        .with_class("add-component-modal")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 0.0,
            overflow: UiOverflow::Clip,
            ..UiLayout::fill(UiFlow::Column)
        })
        .with_style(UiStyle {
            fill: tokens.surface,
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: 6.0,
            opacity: 1.0,
        });

    let target = selected_name
        .map(str::to_string)
        .unwrap_or_else(|| raf_core::i18n::t("inspector.add_component.no_selection", language));
    let header = UiNode::new("add-component.header", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 8.0,
            padding: UiSpacing::xy(14.0, 0.0),
            ..UiLayout::fixed(0.0, 46.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_style(UiStyle {
            fill: tokens.surface_alt,
            border: tokens.border,
            text: tokens.text,
            border_width: 0.0,
            radius: 0.0,
            opacity: 1.0,
        })
        .with_child(
            UiNode::new("add-component.header.icon", UiNodeKind::Label)
                .with_icon(
                    UiIcon::new(UiIconId::Add)
                        .with_size(UiIconSize::Small)
                        .with_tint(tokens.accent),
                )
                .with_layout(UiLayout::fixed(18.0, 22.0)),
        )
        .with_child(
            UiNode::new("add-component.header.title", UiNodeKind::Label)
                .with_text_key("inspector.add_component")
                .with_text_style(UiTextStyle::panel_title(tokens.text))
                .with_layout(UiLayout::fit_content()),
        )
        .with_child(
            UiNode::new("add-component.header.target", UiNodeKind::Label)
                .with_text_value(target.to_string())
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fixed(0.0, 20.0)
                }),
        )
        .with_child(
            UiNode::new("add-component.close", UiNodeKind::Button)
                .with_class("world-particle-action")
                .with_icon(UiIcon::new(UiIconId::Close).with_size(UiIconSize::Small))
                .with_accessibility_label_key("inspector.add_component.close")
                .with_tooltip_key("inspector.add_component.close")
                .with_layout(UiLayout::fixed(28.0, 28.0))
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
                    "inspector.add-component.close",
                )),
        );
    root = root.with_child(header);

    let mut body = UiNode::scroll_view("add-component.body", UiScrollAxis::Vertical)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 8.0,
            padding: UiSpacing::same(14.0),
            overflow: UiOverflow::ScrollY,
            grow: 1.0,
            ..UiLayout::default()
        });
    body = body.with_child(action_row(
        palette,
        "add-component.proximity".into(),
        UiIconId::Camera,
        "starter.proximity",
        None,
        "inspector.add-component.proximity".into(),
        can_attach,
    ));
    if !can_attach {
        body = body.with_child(
            UiNode::new("add-component.select-hint", UiNodeKind::Label)
                .with_text_key("inspector.add_component.select_hint")
                .with_text_style(UiTextStyle::body(tokens.warning))
                .with_layout(UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)),
        );
    }

    body = body
        .with_child(section_header(
            palette,
            "add-component.section.particles",
            "inspector.add_component.particles",
        ))
        .with_child(
            UiNode::new("add-component.particles.hint", UiNodeKind::Label)
                .with_text_key("inspector.add_component.particles_hint")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 18.0).with_width_mode(UiSizeMode::Fill)),
        )
        .with_child(
            UiNode::new("add-component.particles.search.row", UiNodeKind::Toolbar)
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    align_items: UiAlign::Center,
                    gap: 6.0,
                    padding: UiSpacing::xy(6.0, 0.0),
                    ..UiLayout::fixed(0.0, 34.0).with_width_mode(UiSizeMode::Fill)
                })
                .with_child(
                    UiNode::new("add-component.particles.search.icon", UiNodeKind::Label)
                        .with_icon(
                            UiIcon::new(UiIconId::Search)
                                .with_size(UiIconSize::Small)
                                .with_tint(tokens.text_muted),
                        )
                        .with_layout(UiLayout::fixed(20.0, 28.0)),
                )
                .with_child(
                    UiNode::text_input(
                        "add-component.particles.search.input",
                        raf_ui::UiTextInput {
                            value_key: "add-component.particles.search".to_string(),
                            placeholder_key: Some("inline_palette.search_particles".to_string()),
                            max_length: 80,
                            multiline: false,
                            password: false,
                            submit_command: None,
                        },
                    )
                    .with_class("add-component-input")
                    .with_style(UiStyle {
                        fill: tokens.surface_raised,
                        border: tokens.border,
                        text: tokens.text,
                        border_width: 1.0,
                        radius: 4.0,
                        opacity: 1.0,
                    })
                    .with_text_style(UiTextStyle::body(tokens.text))
                    .with_text_value(particle_query.to_string())
                    .with_layout(UiLayout {
                        grow: 1.0,
                        height_mode: UiSizeMode::Fixed,
                        basis: [0.0, 28.0],
                        ..UiLayout::default()
                    })
                    .focusable(),
                ),
        );
    let picker_cards = crate::native_workbench::inline_palette::particle_picker_cards(
        "add-component.particle",
        "inline-palette",
        particle_assets,
        particle_query,
        language,
        can_attach,
        true,
    );
    if picker_cards.is_empty() {
        body = body.with_child(
            UiNode::new("add-component.particles.empty", UiNodeKind::Label)
                .with_text_key("inspector.add_component.particles_empty")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 18.0).with_width_mode(UiSizeMode::Fill)),
        );
    }
    for card in picker_cards {
        body = body.with_child(card);
    }

    body = body.with_child(section_header(
        palette,
        "add-component.section.billboards",
        "inspector.add_component.billboards",
    ));
    if billboard_assets.is_empty() {
        body = body.with_child(
            UiNode::new("add-component.billboards.empty", UiNodeKind::Label)
                .with_text_key("inspector.add_component.billboards_empty")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 18.0).with_width_mode(UiSizeMode::Fill)),
        );
    } else {
        body = body.with_child(
            UiNode::new("add-component.billboards.hint", UiNodeKind::Label)
                .with_text_key("inspector.add_component.billboards_hint")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 18.0).with_width_mode(UiSizeMode::Fill)),
        );
    }
    for row in billboard_assets.iter().take(8) {
        let name = asset_file_name(row);
        body = body.with_child(action_row(
            palette,
            format!("add-component.billboard.{row}"),
            UiIconId::Frame,
            "inspector.add_component.attach_billboard",
            Some(&name),
            format!("inspector.add-component.billboard:{row}"),
            can_attach,
        ));
    }

    body = body
        .with_child(section_header(
            palette,
            "add-component.section.camera",
            "inspector.add_component.camera",
        ))
        .with_child(action_row(
            palette,
            "add-component.camera".to_string(),
            UiIconId::Camera,
            "inspector.add_component.camera_action",
            None,
            "inspector.add-component.camera".to_string(),
            can_attach,
        ));

    body = body.with_child(section_header(
        palette,
        "add-component.section.audio",
        "inspector.add_component.audio",
    ));
    if audio_assets.is_empty() {
        body = body.with_child(
            UiNode::new("add-component.audio.empty", UiNodeKind::Label)
                .with_text_key("inspector.add_component.audio_empty")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 18.0).with_width_mode(UiSizeMode::Fill)),
        );
    }
    for row in audio_assets.iter().take(8) {
        let name = asset_file_name(row);
        body = body.with_child(action_row(
            palette,
            format!("add-component.audio.{row}"),
            UiIconId::Audio,
            "inspector.add_component.attach_audio",
            Some(&name),
            format!("inspector.add-component.audio:{row}"),
            can_attach,
        ));
    }
    root = root.with_child(body);
    UiSurface::new("editor.add-component.modal", palette, root)
}

fn asset_file_name(row: &str) -> String {
    std::path::Path::new(row)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(row)
        .to_string()
}
