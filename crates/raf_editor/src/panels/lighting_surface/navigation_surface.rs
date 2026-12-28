use super::*;

pub fn navigation(palette: StudioUiPalette, section: &str) -> UiSurface {
    let mut root = UiNode::new("lighting.navigation", UiNodeKind::Root)
        .with_style(palette.panel_style())
        .with_layout(UiLayout {
            padding: UiSpacing::same(6.0),
            gap: 6.0,
            ..UiLayout::fill(UiFlow::Column)
        })
        .with_child(crate::panels::hierarchy_surface::header(palette))
        .with_child(crate::panels::hierarchy_surface::tabs(
            palette, true, "lighting",
        ))
        .with_child(label(palette, "lighting.world-note", "lighting.world_note"));
    let mut sections = UiNode::scroll_view("lighting.navigation.sections", UiScrollAxis::Vertical)
        .with_layout(UiLayout {
            grow: 1.0,
            gap: 6.0,
            ..UiLayout::fill(UiFlow::Column)
        });
    for name in SECTIONS {
        let selected = *name == section;
        let mut row = button(
            palette,
            format!("lighting.section.{name}"),
            &format!("lighting.section_{name}"),
            format!("lighting.section:{name}"),
            selected,
        );
        row.text_key = None;
        row = row
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                gap: 10.0,
                align_items: UiAlign::Center,
                padding: UiSpacing::xy(6.0, 4.0),
                ..UiLayout::fixed(0.0, 50.0).with_width_mode(UiSizeMode::Fill)
            })
            .with_child(
                UiNode::new(format!("lighting.edge.{name}"), UiNodeKind::Panel)
                    .with_layout(UiLayout::fixed(2.0, 28.0))
                    .with_style(UiStyle {
                        fill: if selected {
                            palette.tokens().accent
                        } else {
                            [0; 4]
                        },
                        ..UiStyle::transparent()
                    }),
            )
            .with_child(
                UiNode::new(format!("lighting.icon.{name}"), UiNodeKind::Label)
                    .with_icon(UiIcon::new(section_icon(name)).with_tint(if selected {
                        palette.tokens().accent
                    } else {
                        palette.tokens().text_muted
                    }))
                    .with_layout(UiLayout::fixed(22.0, 22.0)),
            )
            .with_child(
                UiNode::new(format!("lighting.titles.{name}"), UiNodeKind::Panel)
                    .with_layout(UiLayout {
                        flow: UiFlow::Column,
                        grow: 1.0,
                        gap: 1.0,
                        ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                    })
                    .with_child(
                        label(
                            palette,
                            format!("lighting.name.{name}"),
                            &format!("lighting.section_{name}"),
                        )
                        .with_text_style(UiTextStyle::panel_title(palette.tokens().text)),
                    )
                    .with_child(
                        label(
                            palette,
                            format!("lighting.description.{name}"),
                            &format!("lighting.description_{name}"),
                        )
                        .with_text_style(UiTextStyle {
                            size_px: 10.0,
                            line_height_px: 13.0,
                            ..UiTextStyle::body(palette.tokens().text_muted)
                        }),
                    ),
            );
        sections = sections.with_child(row);
    }
    sections = sections.with_child(label(
        palette,
        "lighting.navigation.hint",
        "lighting.navigation_hint",
    ));
    root = root.with_child(sections);
    let mut surface = UiSurface::new("editor.lighting.navigation", palette, root);
    surface.style_sheet = instrument_styles(palette);
    surface
}
