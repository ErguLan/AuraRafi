use super::*;

pub(super) fn terrain_section(
    palette: StudioUiPalette,
    state: &ProjectSettingsTerrainState,
) -> UiNode {
    let tokens = palette.tokens();
    let mut block = section(palette, "project-settings.terrain", "app.project_terrain");
    let Some(root_name) = state.root_name.clone() else {
        return block.with_child(
            UiNode::new("project-settings.terrain.empty", UiNodeKind::Label)
                .with_text_key("app.project_terrain_empty")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fit_content()),
        );
    };
    block = block.with_child(info_row(
        palette,
        "app.project_terrain_root",
        root_name.clone(),
    ));
    if let Some(asset) = state.asset_path.clone() {
        block = block.with_child(info_row(palette, "app.project_terrain_asset", asset));
    }
    if state.pending {
        let mut confirm = UiNode::new("project-settings.terrain.confirm", UiNodeKind::Panel)
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                gap: 8.0,
                ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
            });
        confirm = confirm.with_child(
            UiNode::new("project-settings.terrain.confirm.hint", UiNodeKind::Label)
                .with_text_key("app.project_terrain_confirm_hint")
                .with_text_style(UiTextStyle::body(tokens.warning))
                .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)),
        );
        confirm = confirm.with_child(
            UiNode::text_input(
                "project-settings.terrain.confirm.text",
                UiTextInput {
                    value_key: "project-settings.terrain.confirm.text".to_string(),
                    placeholder_key: Some("app.project_terrain_confirm_placeholder".to_string()),
                    max_length: 128,
                    multiline: false,
                    password: false,
                    submit_command: None,
                },
            )
            .with_text_value(state.confirm_text.clone())
            .with_text_style(UiTextStyle::body(tokens.text))
            .with_layout(UiLayout::fixed(240.0, 26.0).with_text_safe_area(true))
            .with_accessibility_label_key("app.project_terrain_confirm_hint")
            .focusable(),
        );
        confirm = confirm
            .with_child(
                UiNode::new("project-settings.terrain.confirm.run", UiNodeKind::Button)
                    .with_class("project-settings-danger")
                    .with_layout(UiLayout::fit_content())
                    .with_text_key("app.project_terrain_remove_confirm")
                    .with_text_style(UiTextStyle::button(tokens.text))
                    .disabled(!state.can_confirm())
                    .focusable()
                    .with_event(UiEventBinding::command(
                        UiEventKind::Click,
                        "project-settings.terrain.remove.confirm",
                    )),
            )
            .with_child(
                UiNode::new(
                    "project-settings.terrain.confirm.cancel",
                    UiNodeKind::Button,
                )
                .with_layout(UiLayout::fit_content())
                .with_text_key("app.cancel")
                .with_text_style(UiTextStyle::button(tokens.text_muted))
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "project-settings.terrain.remove.cancel",
                )),
            );
        return block.with_child(confirm);
    }
    block.with_child(
        UiNode::new("project-settings.terrain.remove", UiNodeKind::Button)
            .with_class("project-settings-danger")
            .with_layout(UiLayout::fit_content())
            .with_text_key("app.project_terrain_remove")
            .with_text_style(UiTextStyle::button(tokens.text))
            .with_tooltip_key("app.project_terrain_remove_hint")
            .with_accessibility_description_key("app.project_terrain_remove_hint")
            .focusable()
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                "project-settings.terrain.remove",
            )),
    )
}
