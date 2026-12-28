use super::*;

pub(super) fn section(palette: StudioUiPalette, id: &str, title_key: &str) -> UiNode {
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

pub(super) fn info_row(palette: StudioUiPalette, label_key: &str, value: String) -> UiNode {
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

pub(super) fn toggle_row(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: impl Into<String>,
    value_key: impl Into<String>,
    value: bool,
) -> UiNode {
    toggle_row_disabled(palette, id, label_key, value_key, value, false)
}

pub(super) fn toggle_row_disabled(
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

pub(super) fn range_row_disabled(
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

pub(super) fn text_row(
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

pub(super) fn segment_row(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: impl Into<String>,
    values: &[(&str, &str, bool)],
) -> UiNode {
    segment_row_with_disabled_values(palette, id, label_key, values, false, &[])
}

pub(super) fn segment_row_disabled(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: impl Into<String>,
    values: &[(&str, &str, bool)],
    disabled: bool,
) -> UiNode {
    segment_row_with_disabled_values(palette, id, label_key, values, disabled, &[])
}

pub(super) fn segment_row_with_disabled_values(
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

pub(super) fn row(
    palette: StudioUiPalette,
    id: String,
    label_key: String,
    control: UiNode,
) -> UiNode {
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

pub(super) fn project_settings_style_sheet(palette: StudioUiPalette) -> UiStyleSheet {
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
