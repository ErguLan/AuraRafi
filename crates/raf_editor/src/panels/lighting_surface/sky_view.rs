use super::*;

pub(super) fn sky_preview(
    palette: StudioUiPalette,
    env: &EnvironmentSettings,
    ui: &LightingUiState<'_>,
) -> UiNode {
    let mut sky = env.sky;
    let index = selected_phase(env, ui);
    let phase = env.cycle.phases.get(index).filter(|_| env.cycle.enabled);
    if let Some(phase) = phase {
        sky.top_color = phase.sky_top_color;
        sky.horizon_color = phase.sky_horizon_color;
        sky.ground_color = phase.sky_ground_color;
        sky.stars_density = phase.stars_density;
    }
    let edit_path = |path: &str| match phase {
        Some(_) => format!("cycle.phases.{index}.{}", path.replace('.', "_")),
        None => path.to_owned(),
    };
    let strip = |id: &str, start: [u8; 3], end: [u8; 3], height: f32, edit: &str| {
        let edit = edit_path(edit);
        let mut node = UiNode::new(id, UiNodeKind::Button)
            .with_class(if ui.open_color == Some(edit.as_str()) {
                "lighting-sky-band lighting-sky-band-active"
            } else {
                "lighting-sky-band"
            })
            .with_layout(UiLayout::fixed(0.0, height).with_width_mode(UiSizeMode::Fill))
            .with_visual(raf_ui::UiVisual {
                gradient: Some(raf_ui::UiLinearGradient {
                    start: [start[0], start[1], start[2], 255],
                    end: [end[0], end[1], end[2], 255],
                    direction: [0.0, 1.0],
                }),
                corners: Some([2.0; 4]),
                ..raf_ui::UiVisual::default()
            })
            .focusable()
            .with_tooltip_key("lighting.sky_edit_color")
            .with_accessibility_label_key("lighting.sky_edit_color")
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                format!("lighting.sky.edit:{edit}"),
            ));
        node = node.with_event(UiEventBinding::command(
            UiEventKind::KeyPress("Enter".to_string()),
            format!("lighting.sky.edit:{edit}"),
        ));
        node
    };
    let mut stack = UiNode::new("lighting.skyview.stack", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 2.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(strip(
            "lighting.skyview.sky",
            sky.top_color,
            sky.horizon_color,
            56.0,
            "sky.top_color",
        ));
    if sky.mode == SkyMode::Gradient {
        stack = stack
            .with_child(strip(
                "lighting.skyview.horizon",
                sky.horizon_color,
                sky.horizon_color,
                8.0,
                "sky.horizon_color",
            ))
            .with_child(strip(
                "lighting.skyview.ground",
                sky.horizon_color,
                sky.ground_color,
                24.0,
                "sky.ground_color",
            ));
    }
    let stars = if sky.stars_enabled {
        format!("{:.2}", sky.stars_density)
    } else {
        "-".to_string()
    };
    let mut swatches =
        UiNode::new("lighting.skyview.edit-row", UiNodeKind::Toolbar).with_layout(UiLayout {
            flow: UiFlow::RowWrap,
            align_items: UiAlign::Center,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        });
    for (id, label_key, path, color) in [
        (
            "lighting.skyview.edit.top",
            "lighting.top_color",
            "sky.top_color",
            sky.top_color,
        ),
        (
            "lighting.skyview.edit.horizon",
            "lighting.horizon_color",
            "sky.horizon_color",
            sky.horizon_color,
        ),
        (
            "lighting.skyview.edit.ground",
            "lighting.ground_color",
            "sky.ground_color",
            sky.ground_color,
        ),
    ] {
        if path != "sky.top_color" && sky.mode != SkyMode::Gradient {
            continue;
        }
        let path = edit_path(path);
        swatches = swatches.with_child(
            UiNode::new(id, UiNodeKind::Button)
                .with_class(if ui.open_color == Some(path.as_str()) {
                    "lighting-sky-chip lighting-sky-chip-active"
                } else {
                    "lighting-sky-chip"
                })
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    align_items: UiAlign::Center,
                    gap: 4.0,
                    padding: UiSpacing::xy(5.0, 0.0),
                    ..UiLayout::fixed(0.0, 22.0).with_width_mode(UiSizeMode::FitContent)
                })
                .focusable()
                .with_tooltip_key("lighting.sky_edit_color")
                .with_accessibility_label_key(label_key)
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    format!("lighting.sky.edit:{path}"),
                ))
                .with_child(
                    UiNode::new(format!("{id}.swatch"), UiNodeKind::Panel)
                        .with_layout(UiLayout::fixed(16.0, 16.0))
                        .with_style(UiStyle {
                            fill: [color[0], color[1], color[2], 255],
                            border: palette.tokens().border,
                            text: palette.tokens().text,
                            border_width: 1.0,
                            radius: 3.0,
                            opacity: 1.0,
                        }),
                )
                .with_child(
                    UiNode::new(format!("{id}.label"), UiNodeKind::Label)
                        .with_text_key(label_key)
                        .with_text_style(UiTextStyle {
                            size_px: 10.0,
                            line_height_px: 13.0,
                            ..UiTextStyle::body(palette.tokens().text_muted)
                        })
                        .with_layout(UiLayout::fit_content()),
                ),
        );
    }
    UiNode::new("lighting.skyview", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 6.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(readout_row(
            palette,
            "lighting.skyview.header",
            "lighting.sky_preview",
            ReadoutValue::Text(stars),
        ))
        .with_child(stack)
        .with_child(swatches)
}
