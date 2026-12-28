use super::*;

pub(super) fn label(palette: StudioUiPalette, id: impl Into<String>, key: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(UiTextStyle::body(palette.tokens().text))
        .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill))
}
pub(super) fn button(
    palette: StudioUiPalette,
    id: impl Into<String>,
    key: &str,
    command: impl Into<String>,
    active: bool,
) -> UiNode {
    UiNode::new(id, UiNodeKind::Button)
        .with_class("lighting-action")
        .with_class(if active {
            "lighting-choice-active"
        } else {
            "lighting-choice"
        })
        .with_text_key(key)
        .with_text_style(UiTextStyle::button(palette.tokens().text))
        .with_style(UiStyle {
            fill: if active {
                palette.tokens().selection
            } else {
                [0; 4]
            },
            radius: 5.0,
            ..UiStyle::transparent()
        })
        .with_accessibility_selected(active)
        .with_accessibility_label_key(key)
        .with_tooltip_key(key)
        .with_layout(UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill))
        .focusable()
        .with_event(UiEventBinding::command(UiEventKind::Click, command))
}

pub(super) fn section_icon(section: &str) -> UiIconId {
    match section {
        "sun" | "overview" => UiIconId::Sun,
        "sky" => UiIconId::Sky,
        "shadows" => UiIconId::Shadows,
        "time" => UiIconId::Clock,
        "bake" => UiIconId::Shaded,
        _ => UiIconId::Settings,
    }
}

pub(super) fn selected_phase(env: &EnvironmentSettings, ui: &LightingUiState<'_>) -> usize {
    ui.phase
        .filter(|i| *i < env.cycle.phases.len())
        .unwrap_or_else(|| env.cycle_phase_info().phase_index)
}

pub(super) fn readout_row(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: &str,
    value: ReadoutValue,
) -> UiNode {
    let tokens = palette.tokens();
    let id = id.into();
    let value_child_style = UiStyle {
        fill: tokens.surface_alt,
        radius: 4.0,
        ..UiStyle::transparent()
    };
    let value_text_style = UiTextStyle {
        size_px: 10.0,
        line_height_px: 13.0,
        ..UiTextStyle::body(tokens.text)
    };
    let value_label = match value {
        ReadoutValue::Text(text) => UiNode::new(format!("{id}.value"), UiNodeKind::Label)
            .with_text_value(text)
            .with_text_overflow(UiTextOverflow::Clip),
        ReadoutValue::Choice(choice) => UiNode::new(format!("{id}.value"), UiNodeKind::Label)
            .with_text_key(choice)
            .with_text_overflow(UiTextOverflow::Clip),
    };
    UiNode::new(id.clone(), UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 8.0,
            ..UiLayout::fixed(0.0, 20.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new(format!("{id}.label"), UiNodeKind::Label)
                .with_text_key(label_key)
                .with_text_style(UiTextStyle {
                    size_px: 10.0,
                    line_height_px: 13.0,
                    ..UiTextStyle::body(tokens.text_muted)
                })
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                }),
        )
        .with_child(
            value_label
                .with_style(value_child_style)
                .with_text_style(value_text_style)
                .with_layout(UiLayout {
                    padding: UiSpacing::xy(6.0, 0.0),
                    min_size: [72.0, 20.0],
                    ..UiLayout::fit_content()
                }),
        )
}

/// Summary values are either literal runtime numbers or localized enums.
pub(super) enum ReadoutValue {
    Text(String),
    Choice(&'static str),
}

pub(super) fn degrees(value: f32) -> String {
    format!("{:.0}°", value.rem_euclid(360.0))
}
pub(super) fn instrument_styles(palette: StudioUiPalette) -> raf_ui::UiStyleSheet {
    let mut sheet = crate::panels::hierarchy_surface::hierarchy_style_sheet(palette);
    for (state, patch) in [
        (
            UiStyleRuleState::Hovered,
            UiStylePatch {
                fill: Some(palette.tokens().surface_raised),
                ..Default::default()
            },
        ),
        (
            UiStyleRuleState::Focused,
            UiStylePatch {
                border: Some(palette.tokens().focus),
                border_width: Some(1.0),
                ..Default::default()
            },
        ),
        (
            UiStyleRuleState::Active,
            UiStylePatch {
                fill: Some(palette.tokens().selection),
                ..Default::default()
            },
        ),
    ] {
        sheet.rules.push(
            UiStyleRule::new(UiStyleSelector::Class("lighting-action".into()), patch).when(state),
        );
    }
    sheet.rules.extend(number_field_rules(palette));
    sheet.rules.extend(color_field_rules(palette));
    sheet.rules.push(
        UiStyleRule::new(
            UiStyleSelector::Class("lighting-choice".into()),
            UiStylePatch {
                fill: Some(palette.tokens().surface_alt),
                border: Some(palette.tokens().border),
                border_width: Some(1.0),
                radius: Some(4.0),
                text: Some(palette.tokens().text),
                ..Default::default()
            },
        )
        .when(UiStyleRuleState::Always),
    );
    sheet.rules.push(
        UiStyleRule::new(
            UiStyleSelector::Class("lighting-choice".into()),
            UiStylePatch {
                fill: Some(palette.tokens().surface_raised),
                border: Some(palette.tokens().accent),
                ..Default::default()
            },
        )
        .when(UiStyleRuleState::Hovered),
    );
    sheet.rules.push(
        UiStyleRule::new(
            UiStyleSelector::Class("lighting-choice-active".into()),
            UiStylePatch {
                fill: Some(palette.tokens().selection),
                border: Some(palette.tokens().accent),
                border_width: Some(1.0),
                text: Some(palette.tokens().text),
                ..Default::default()
            },
        )
        .when(UiStyleRuleState::Always),
    );
    sheet.rules.push(
        UiStyleRule::new(
            UiStyleSelector::Class("lighting-preset".into()),
            UiStylePatch {
                fill: Some(palette.tokens().surface_alt),
                border: Some(palette.tokens().border),
                border_width: Some(1.0),
                radius: Some(4.0),
                text: Some(palette.tokens().text),
                ..Default::default()
            },
        )
        .when(UiStyleRuleState::Always),
    );
    sheet.rules.push(
        UiStyleRule::new(
            UiStyleSelector::Class("lighting-preset".into()),
            UiStylePatch {
                fill: Some(palette.tokens().surface_raised),
                border: Some(palette.tokens().accent),
                ..Default::default()
            },
        )
        .when(UiStyleRuleState::Hovered),
    );
    sheet.rules.push(
        UiStyleRule::new(
            UiStyleSelector::Class("lighting-preset-active".into()),
            UiStylePatch {
                fill: Some([116, 67, 24, 64]),
                border: Some(palette.tokens().accent),
                border_width: Some(1.0),
                text: Some(palette.tokens().text),
                ..Default::default()
            },
        )
        .when(UiStyleRuleState::Always),
    );
    sheet.rules.push(
        UiStyleRule::new(
            UiStyleSelector::Class("lighting-sky-band".into()),
            UiStylePatch {
                border: Some([0, 0, 0, 0]),
                border_width: Some(1.0),
                radius: Some(2.0),
                ..Default::default()
            },
        )
        .when(UiStyleRuleState::Always),
    );
    sheet.rules.push(
        UiStyleRule::new(
            UiStyleSelector::Class("lighting-sky-band".into()),
            UiStylePatch {
                border: Some(palette.tokens().accent),
                border_width: Some(1.0),
                ..Default::default()
            },
        )
        .when(UiStyleRuleState::Hovered),
    );
    sheet.rules.push(
        UiStyleRule::new(
            UiStyleSelector::Class("lighting-sky-band-active".into()),
            UiStylePatch {
                border: Some(palette.tokens().accent_hot),
                border_width: Some(1.0),
                ..Default::default()
            },
        )
        .when(UiStyleRuleState::Always),
    );
    sheet.rules.push(
        UiStyleRule::new(
            UiStyleSelector::Class("lighting-sky-chip".into()),
            UiStylePatch {
                fill: Some(palette.tokens().surface_alt),
                border: Some(palette.tokens().border),
                border_width: Some(1.0),
                radius: Some(11.0),
                ..Default::default()
            },
        )
        .when(UiStyleRuleState::Always),
    );
    sheet.rules.push(
        UiStyleRule::new(
            UiStyleSelector::Class("lighting-sky-chip".into()),
            UiStylePatch {
                fill: Some(palette.tokens().surface_raised),
                border: Some(palette.tokens().accent),
                ..Default::default()
            },
        )
        .when(UiStyleRuleState::Hovered),
    );
    sheet.rules.push(
        UiStyleRule::new(
            UiStyleSelector::Class("lighting-sky-chip-active".into()),
            UiStylePatch {
                border: Some(palette.tokens().accent_hot),
                border_width: Some(1.0),
                ..Default::default()
            },
        )
        .when(UiStyleRuleState::Always),
    );
    sheet.rules.push(
        UiStyleRule::new(
            UiStyleSelector::Class("lighting-sun-dial".into()),
            UiStylePatch {
                border: Some(palette.tokens().border),
                border_width: Some(1.0),
                ..Default::default()
            },
        )
        .when(UiStyleRuleState::Hovered),
    );
    sheet.rules.push(
        UiStyleRule::new(
            UiStyleSelector::Class("lighting-eyedropper-hint".into()),
            UiStylePatch {
                fill: Some([116, 67, 24, 54]),
                border: Some(palette.tokens().accent),
                border_width: Some(1.0),
                radius: Some(4.0),
                ..Default::default()
            },
        )
        .when(UiStyleRuleState::Always),
    );
    sheet
}
