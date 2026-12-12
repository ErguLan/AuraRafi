//! Structured Agent question card.
//!
//! The card is rendered only while the runtime is paused on an `ask_user`
//! tool call. Choosing an option completes that exact tool call, so the
//! provider conversation remains well-formed.

use raf_core::config::EngineSettings;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAccessibilityRole, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiLayout,
    UiNode, UiNodeKind, UiOverflow, UiSizeMode, UiSpacing, UiStyle, UiTextInput, UiTextOverflow,
    UiTextStyle,
};

use crate::panels::ai_chat::AgentPanel;

use super::layout::short_text;

pub(super) fn build_question_card(
    palette: StudioUiPalette,
    panel: &AgentPanel,
    _settings: &EngineSettings,
    width: f32,
) -> Option<UiNode> {
    let question = panel.runtime.pending_question.as_ref()?;
    let tokens = crate::agent_workspace_surface::workspace_tokens(palette);
    let mut card = UiNode::new("agent.question", UiNodeKind::Panel)
        .with_class("agent-question")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Stretch,
            gap: 8.0,
            padding: UiSpacing::xy(12.0, 10.0),
            width_mode: UiSizeMode::Fill,
            ..UiLayout::fit_content()
        })
        .with_style(UiStyle {
            fill: tokens.surface_alt,
            border: tokens.warning,
            border_width: 1.0,
            radius: 8.0,
            ..UiStyle::transparent()
        })
        .with_accessibility_role(UiAccessibilityRole::Status)
        .with_child(
            UiNode::new("agent.question.title", UiNodeKind::Label)
                .with_text_key("agent.question.title")
                .with_text_style(UiTextStyle::button(tokens.warning))
                .with_layout(UiLayout::fit_content()),
        )
        .with_child(
            UiNode::new("agent.question.text", UiNodeKind::Label)
                .with_text_value(short_text(&question.question, 260))
                .with_text_style(UiTextStyle::panel_title(tokens.text))
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_tooltip_value(question.question.clone())
                .with_layout(UiLayout {
                    max_size: [(width - 48.0).max(180.0), 40.0],
                    ..UiLayout::fit_content()
                }),
        );
    if let Some(reason) = question.reason.as_deref().filter(|value| !value.is_empty()) {
        card = card.with_child(
            UiNode::new("agent.question.reason", UiNodeKind::Label)
                .with_text_value(short_text(reason, 180))
                .with_text_style(UiTextStyle::button(tokens.text_muted))
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_tooltip_value(reason.to_string())
                .with_layout(UiLayout::fit_content()),
        );
    }
    let mut options = UiNode::new("agent.question.options", UiNodeKind::Panel).with_layout(UiLayout {
        flow: UiFlow::Column,
        gap: 6.0,
        width_mode: UiSizeMode::Fill,
        overflow: UiOverflow::Clip,
        ..UiLayout::fit_content()
    });
    for (index, option) in question.options.iter().enumerate() {
        options = options.with_child(
            UiNode::new(format!("agent.question.option.{index}"), UiNodeKind::Button)
                .with_class("agent-button")
                .with_layout(UiLayout {
                    align_items: UiAlign::Center,
                    padding: UiSpacing::xy(10.0, 7.0),
                    width_mode: UiSizeMode::Fill,
                    ..UiLayout::fit_content()
                })
                .with_text_value(short_text(&option.label, 96))
                .with_text_style(UiTextStyle::button(tokens.text))
                .with_accessibility_role(UiAccessibilityRole::Button)
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    format!("agent.question.answer:{index}:{}", question.id),
                )),
        );
    }
    let custom_key = format!("agent.question.custom.{}", question.id);
    let answer_row = UiNode::new("agent.question.custom.row", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 8.0,
            width_mode: UiSizeMode::Fill,
            ..UiLayout::fit_content()
        })
        .with_child(
            UiNode::text_input(
                "agent.question.custom",
                UiTextInput {
                    value_key: custom_key.clone(),
                    placeholder_key: Some("agent.question.custom_placeholder".to_string()),
                    submit_command: Some("agent.question.custom.submit".to_string()),
                    ..UiTextInput::new(custom_key)
                },
            )
            .with_layout(UiLayout {
                grow: 1.0,
                basis: [0.0, 30.0],
                width_mode: UiSizeMode::Fill,
                height_mode: UiSizeMode::Fixed,
                min_size: [140.0, 30.0],
                ..UiLayout::fit_content()
            })
            .with_accessibility_label_key("agent.question.custom_placeholder"),
        )
        .with_child(
            UiNode::new("agent.question.custom.submit", UiNodeKind::Button)
                .with_class("agent-button")
                .with_layout(UiLayout {
                    padding: UiSpacing::xy(10.0, 6.0),
                    min_size: [0.0, 30.0],
                    ..UiLayout::fit_content()
                })
                .with_text_key("agent.question.answer")
                .with_text_style(UiTextStyle::button(tokens.text))
                .with_accessibility_label_key("agent.question.answer")
                .with_accessibility_role(UiAccessibilityRole::Button)
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "agent.question.custom.submit",
                )),
        );
    card = card
        .with_child(options)
        .with_child(answer_row)
        .with_child(
        UiNode::new("agent.question.dismiss", UiNodeKind::Button)
            .with_layout(UiLayout {
                padding: UiSpacing::xy(6.0, 3.0),
                min_size: [0.0, 20.0],
                ..UiLayout::fit_content()
            })
            .with_text_key("agent.question.dismiss")
            .with_text_style(UiTextStyle::button(tokens.text_muted))
            .with_tooltip_key("agent.question.dismiss")
            .with_accessibility_label_key("agent.question.dismiss")
            .with_accessibility_role(UiAccessibilityRole::Button)
            .focusable()
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                format!("agent.question.dismiss:{}", question.id),
            )),
    );
    Some(card)
}
