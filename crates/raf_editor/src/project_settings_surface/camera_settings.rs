use super::*;

pub(super) fn game_camera(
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

pub(super) fn settings_help_label(palette: StudioUiPalette, id: &str, key: &str) -> UiNode {
    help_label(id, key, palette.tokens().text_muted)
}

pub(super) fn camera_warning_label(palette: StudioUiPalette, id: &str, key: &str) -> UiNode {
    help_label(id, key, palette.tokens().warning)
}

pub(super) fn help_label(id: &str, key: &str, color: [u8; 4]) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(UiTextStyle::body(color))
        .with_text_overflow(UiTextOverflow::Wrap)
        .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill))
}

pub(super) fn camera_bound_row(
    palette: StudioUiPalette,
    camera: &ProjectSettingsCameraOption,
) -> UiNode {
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

pub(super) fn camera_warning_row(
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

pub(super) fn camera_option_row(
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

pub(super) fn camera_badge(palette: StudioUiPalette, id: &str, orthographic: bool) -> UiNode {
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

pub(super) fn camera_action_row(palette: StudioUiPalette, has_binding: bool) -> UiNode {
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

pub(super) fn camera_action_button(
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
