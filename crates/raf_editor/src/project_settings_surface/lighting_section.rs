use super::*;

pub(super) fn lighting(palette: StudioUiPalette) -> UiNode {
    section(palette, "project-settings.lighting", "app.project_lighting")
        .with_child(graphics_help_text(
            palette,
            "project-settings.lighting-description",
            "app.project_lighting_desc",
        ))
        .with_child(
            UiNode::new("project-settings.open-lighting", UiNodeKind::Button)
                .with_class("project-settings-reset-panels")
                .with_layout(UiLayout::fit_content())
                .with_text_key("app.open_lighting")
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "hierarchy.tab:lighting",
                )),
        )
}
