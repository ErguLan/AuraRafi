//! Input composer, attachments and approval controls for the Agent surface.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use raf_ai::agent_runtime::AgentStatus;
use raf_core::ai::AgentMode;
use raf_core::config::{EngineSettings, Language};
use raf_core::i18n::t;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAccessibilityRole, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiIcon,
    UiIconId, UiIconSize, UiJustify, UiLayout, UiNode, UiNodeKind, UiOverflow, UiSizeMode,
    UiSpacing, UiStyle, UiTextOverflow, UiTextStyle,
};

use crate::panels::ai_chat::{AgentPanel, AgentReadiness};

use super::layout::{
    action_button, icon_button, short_text, AgentSurfaceVariant, APPROVAL_COMPOSER_HEIGHT,
    DOCK_COMPOSER_HEIGHT, MAX_VISIBLE_MESSAGE_CHARS,
};

pub(super) fn build_composer(
    palette: StudioUiPalette,
    panel: &AgentPanel,
    settings: &EngineSettings,
    readiness: AgentReadiness,
    width: f32,
    message_count: usize,
    variant: AgentSurfaceVariant,
) -> UiNode {
    let tokens = crate::agent_workspace_surface::workspace_tokens(palette);
    if variant == AgentSurfaceVariant::Dock
        && settings.agent_mode != AgentMode::Active
        && panel.runtime.status == AgentStatus::AwaitingApproval
        && !panel.runtime.pending_calls.is_empty()
    {
        return dock_approval_composer(palette, panel, settings, width);
    }
    let running = matches!(
        panel.runtime.status,
        AgentStatus::Thinking
            | AgentStatus::ExecutingTools
            | AgentStatus::AwaitingApproval
            | AgentStatus::AwaitingInput
    );
    let in_dock = variant == AgentSurfaceVariant::Dock;
    let compact = in_dock && !panel.dock_classic;
    let media_height = composer_media_height(panel);
    let queued = panel.history.active_session().map_or(0, |session| session.queued_prompts.len());
    let recent_image_failed = panel.runtime.messages.iter().rev()
        .find(|m| m.role == raf_ai::chat::MessageRole::User)
        .is_some_and(|message| message.image_delivery.iter().any(|item| {
            item.state != raf_ai::chat_media::ImageDeliveryState::Sent
        }));
    let menu_height = if panel.attachment_menu { 34.0 } else { 0.0 };
    let crop_height = if panel.crop_target.is_some() { 36.0 } else { 0.0 };
    let followup_height = if running || queued > 0 || recent_image_failed { 36.0 } else { 0.0 };
    let mut meta = composer_meta(panel, settings);
    let draft = panel.history.active_session();
    let context = panel.dock_context.as_ref()
        .or_else(|| draft.and_then(|session| session.draft_selection.as_ref()));
    if let Some(context) = context {
        let names = context["entity_names"].as_array();
        let targets = context["entity_uuids"].as_array().map_or(0, Vec::len);
        let selection = if let Some(name) = names.filter(|names| names.len() == 1)
            .and_then(|names| names[0].as_str())
        {
            format!("@{}", short_text(name, 30))
        } else {
            format!("{} · {targets}", t("agent.dock.bound_selection", settings.language))
        };
        meta = join_composer_context(selection, meta);
    }
    if let Some(mode) = draft.and_then(|session| session.draft_mode) {
        let key = match mode {
            AgentMode::Inspect => "settings.agent_mode_inspect",
            AgentMode::Plan => "settings.agent_mode_plan",
            AgentMode::Active => "settings.agent_mode_active",
        };
        meta = join_composer_context(t(key, settings.language), meta);
    }
    let mut input_row =
        UiNode::new("agent.composer.row", UiNodeKind::Toolbar).with_layout(UiLayout {
            flow: UiFlow::Row,
            gap: 6.0,
            align_items: UiAlign::End,
            grow: 1.0,
            width_mode: UiSizeMode::Fill,
            height_mode: UiSizeMode::Fill,
            ..UiLayout::default()
        });
    input_row = input_row
        .with_child(
            UiNode::text_input(
                "agent.input",
                raf_render::api_graphic_basic::ui_surface::UiTextInput {
                    value_key: "agent.input".to_string(),
                    placeholder_key: Some(
                        if in_dock && panel.dock_question {
                            "agent.dock.question_placeholder"
                        } else if in_dock && context.is_some() {
                            "agent.dock.selection_placeholder"
                        } else if compact {
                            "agent.dock.quick_placeholder"
                        } else {
                            "app.agent_input_placeholder"
                        }
                        .to_string(),
                    ),
                    max_length: MAX_VISIBLE_MESSAGE_CHARS,
                    multiline: true,
                    password: false,
                    submit_command: None,
                },
            )
            .with_class("agent-input")
            .with_layout(UiLayout {
                grow: 1.0,
                width_mode: UiSizeMode::Fill,
                height_mode: UiSizeMode::Fill,
                basis: [0.0, if compact { 38.0 } else { 62.0 }],
                min_size: [0.0, if compact { 34.0 } else { 52.0 }],
                max_size: [0.0, 120.0],
                padding: UiSpacing::xy(10.0, 8.0),
                overflow: UiOverflow::Clip,
                ..UiLayout::default()
            })
            .with_text_style(UiTextStyle::body(tokens.text))
            .with_text_overflow(UiTextOverflow::Wrap)
            .with_accessibility_role(UiAccessibilityRole::Textbox),
        )
        .with_child(composer_primary_button(
            tokens,
            running,
            readiness,
            panel.media_pending(),
        ));

    let mut footer =
        UiNode::new("agent.composer.footer", UiNodeKind::Toolbar).with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            width_mode: UiSizeMode::Fill,
            height_mode: UiSizeMode::Fixed,
            basis: [0.0, 30.0],
            overflow: UiOverflow::Clip,
            ..UiLayout::default()
        });
    if !meta.is_empty() {
        let meta_style = UiTextStyle::body(tokens.text_muted).with_size(12.0);
        footer = footer.with_child(
            UiNode::new("agent.context.document", UiNodeKind::Label)
                .with_text_value(meta.clone())
                .with_text_style(meta_style)
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_tooltip_value(meta)
                .with_layout(UiLayout {
                    grow: 1.0,
                    width_mode: UiSizeMode::Fill,
                    ..UiLayout::fit_content()
                }),
        );
    }
    if compact || (in_dock && panel.dock_question) {
        footer = footer.with_child(
            action_button(
                "agent.dock.question",
                if panel.dock_question {
                    "agent.dock.question_on"
                } else {
                    "agent.dock.question_off"
                },
                "agent.dock.question",
                panel.dock_question,
            )
            .with_tooltip_key("agent.dock.question_tooltip")
            .disabled(running || panel.has_pending_submission()),
        );
    }
    footer = footer
        .with_child(
            icon_button(
                "agent.attachment.menu",
                UiIconId::Add,
                "agent.media.attach_menu",
                "agent.attachment.menu",
            )
            .disabled(panel.media_pending()),
        )
        .with_child(
            if settings.agent_openai_use_plan
                && settings.default_ai_provider == raf_ai::provider::AiProvider::OpenAI
                && raf_ai::chatgpt_auth::active_connected()
            {
                UiNode::new("agent.account.usage", UiNodeKind::Button)
                    .with_class("agent-button")
                    .with_text_key("agent.account.using_plan")
                    .with_tooltip_key("settings.account.usage")
                    .with_accessibility_role(UiAccessibilityRole::Button)
                    .with_text_overflow(UiTextOverflow::Ellipsis)
                    .with_text_style(UiTextStyle::button(tokens.text_muted).with_size(12.0))
                    .with_layout(UiLayout::fixed(108.0, 24.0))
                    .focusable()
                    .with_event(UiEventBinding::command(
                        UiEventKind::Click,
                        "agent.account.usage",
                    ))
            } else {
                UiNode::new("agent.account.hidden", UiNodeKind::Panel)
                    .with_style(UiStyle::transparent())
                    .with_layout(UiLayout::fixed(0.0, 0.0))
            },
        )
        .with_child(
            UiNode::new("agent.reasoning.cycle", UiNodeKind::Button)
                .with_class("agent-button")
                .with_text_value(format!(
                    "{}: {}",
                    t("agent.reasoning.short", settings.language),
                    t(
                        match settings.agent_reasoning_effort.as_str() {
                            "low" => "settings.reasoning.low",
                            "medium" => "settings.reasoning.medium",
                            "high" => "settings.reasoning.high",
                            "none" => "settings.reasoning.none",
                            "max" => "settings.reasoning.max",
                            _ => "settings.reasoning.auto",
                        },
                        settings.language
                    )
                ))
                .with_tooltip_key("agent.reasoning.cycle")
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_text_style(UiTextStyle::button(tokens.text_muted).with_size(12.0))
                .with_accessibility_label_key("agent.reasoning.cycle")
                .with_accessibility_role(UiAccessibilityRole::Button)
                .focusable()
                .disabled(running)
                .with_layout(UiLayout::fixed(128.0, 24.0))
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "agent.reasoning.cycle",
                )),
        );
    if width >= 900.0 {
        let metrics = metrics_text(
            panel,
            settings.language,
            if settings.agent_response_limit_enabled {
                settings.agent_max_response_tokens
            } else {
                0
            },
            message_count,
        );
        footer = footer.with_child(
            UiNode::new("agent.composer.metrics", UiNodeKind::Label)
                .with_class("agent-metrics")
                .with_text_value(metrics.clone())
                .with_tooltip_value(metrics)
                .with_text_style(UiTextStyle::body(tokens.text_muted).with_size(12.0))
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_layout(UiLayout {
                    width_mode: UiSizeMode::Fixed,
                    height_mode: UiSizeMode::Fixed,
                    basis: [300.0, 18.0],
                    max_size: [340.0, 18.0],
                    ..UiLayout::default()
                }),
        );
    }
    footer = footer.with_child(
        if settings.agent_mode == AgentMode::Active
            || (variant == AgentSurfaceVariant::Dock && width < 560.0)
        {
            UiNode::new("agent.composer.review.hidden", UiNodeKind::Panel)
                .with_style(UiStyle::transparent())
                .with_layout(UiLayout::fixed(0.0, 0.0))
        } else {
            UiNode::new("agent.review", UiNodeKind::Button)
                .with_class("agent-button")
                .with_text_key(if panel.review_writes {
                    "agent_workspace.review_enabled"
                } else {
                    "agent_workspace.review_disabled"
                })
                .with_text_style(UiTextStyle::button(tokens.text_muted).with_size(12.0))
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_accessibility_role(UiAccessibilityRole::Button)
                .with_layout(UiLayout {
                    padding: UiSpacing::xy(8.0, 4.0),
                    height_mode: UiSizeMode::Fixed,
                    basis: [0.0, 24.0],
                    ..UiLayout::fit_content()
                })
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "agent.review.toggle",
                ))
        },
    );

    let mut composer = UiNode::new("agent.composer", UiNodeKind::Toolbar)
        .with_class("agent-composer")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 6.0,
            padding: UiSpacing::xy(12.0, 8.0),
            ..UiLayout::fixed(
                0.0,
                (if compact { 90.0 } else { DOCK_COMPOSER_HEIGHT }) + media_height + menu_height + crop_height + followup_height,
            )
            .with_width_mode(UiSizeMode::Fill)
        })
        ;
    if media_height > 0.0 {
        composer = composer.with_child(composer_media(palette, panel, running));
    }
    if panel.attachment_menu {
        let menu = UiNode::scroll_view("agent.attachment.actions", raf_ui::UiScrollAxis::Horizontal)
            .with_layout(UiLayout {
                flow: UiFlow::Row, gap: 4.0,
                ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill)
            })
            .with_child(action_button("agent.attachment.file", "agent.media.add_file", "agent.attachment.file", false))
            .with_child(action_button("agent.attachment.paste", "agent.media.add_clipboard", "agent.image.paste", false))
            .with_child(action_button("agent.attachment.capture", "agent.media.capture", "agent.attachment.capture", false))
            .with_child(action_button("agent.attachment.selection", "agent.media.add_selection", "agent.attachment.selection", false));
        composer = composer.with_child(menu);
    }
    if panel.crop_target.is_some() {
        let crop = UiNode::new("agent.image.crop.row", UiNodeKind::Toolbar)
            .with_layout(UiLayout {
                flow: UiFlow::Row, gap: 4.0,
                ..UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)
            })
            .with_child(UiNode::text_input("agent.image.crop.input", raf_render::api_graphic_basic::ui_surface::UiTextInput {
                value_key: "agent.image.crop".into(),
                placeholder_key: Some("agent.media.crop_prompt".into()),
                max_length: 64,
                multiline: false,
                password: false,
                submit_command: Some("agent.image.crop.apply".into()),
            }).with_class("agent-input").with_layout(UiLayout {
                grow: 1.0, width_mode: UiSizeMode::Fill, ..UiLayout::fixed(0.0, 30.0)
            }))
            .with_child(action_button("agent.image.crop.apply", "agent.media.crop", "agent.image.crop.apply", true));
        composer = composer.with_child(crop);
    }
    composer = composer.with_child(input_row);
    if followup_height > 0.0 {
        let mut followup = UiNode::scroll_view("agent.prompt.followup", raf_ui::UiScrollAxis::Horizontal)
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                gap: 6.0,
                padding: UiSpacing::xy(12.0, 0.0),
                ..UiLayout::fixed(0.0, 32.0).with_width_mode(UiSizeMode::Fill)
            });
        if running && width >= 560.0 {
            followup = followup.with_child(
                UiNode::new("agent.prompt.followup.hint", UiNodeKind::Label)
                    .with_text_key("agent.prompt.followup_hint")
                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                    .with_text_overflow(UiTextOverflow::Ellipsis)
                    .with_tooltip_key("agent.prompt.followup_hint")
                    .with_layout(UiLayout {
                        max_size: [330.0, 18.0],
                        ..UiLayout::fit_content()
                    }),
            );
        }
        if running {
            followup = followup
                .with_child(
                    action_button(
                        "agent.prompt.steer",
                        "agent.prompt.steer",
                        "agent.prompt.steer",
                        true,
                    )
                    .with_tooltip_key("agent.prompt.steer_hint")
                    .with_accessibility_label_key("agent.prompt.steer"),
                )
                .with_child(
                    action_button(
                        "agent.prompt.queue",
                        "agent.prompt.queue",
                        "agent.prompt.queue",
                        false,
                    )
                    .with_tooltip_key("agent.prompt.queue_hint")
                    .with_accessibility_label_key("agent.prompt.queue"),
                );
        }
        if queued > 0 {
            followup = followup.with_child(
                action_button("agent.prompt.take_queued", "agent.prompt.take_queued", "agent.prompt.take_queued", false)
                    .with_text_value(format!("{} · {queued}", t("agent.prompt.take_queued", settings.language)))
                    .with_tooltip_key("agent.prompt.take_queued_hint")
            );
            if draft.is_some_and(|session| session.queue_paused) {
                followup = followup.with_child(
                    action_button("agent.prompt.resume_queue", "agent.prompt.resume_queue", "agent.prompt.resume_queue", true)
                        .with_tooltip_key("agent.prompt.queue_hint")
                );
            }
        }
        if recent_image_failed && !running {
            followup = followup
                .with_child(action_button("agent.image.retry", "agent.media.recover_images", "agent.image.retry", false))
                .with_child(action_button("agent.image.choose_model", "agent.media.choose_model", "agent.model.toggle", false));
        }
        composer = composer.with_child(followup);
    }
    composer.with_child(footer)
}

fn composer_primary_button(
    tokens: raf_render::api_graphic_basic::ui_surface::UiTokens,
    running: bool,
    readiness: AgentReadiness,
    media_pending: bool,
) -> UiNode {
    if running {
        return UiNode::new("agent.stop", UiNodeKind::Button)
            .with_class("agent-send-stop")
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                justify_content: UiJustify::Center,
                gap: 4.0,
                padding: UiSpacing::xy(8.0, 0.0),
                ..UiLayout::fixed(68.0, 30.0)
            })
            .with_style(UiStyle {
                fill: tokens.surface_raised,
                border: tokens.border,
                border_width: 1.0,
                radius: 15.0,
                ..UiStyle::transparent()
            })
            .with_child(
                UiNode::new("agent.stop.icon", UiNodeKind::Label)
                    .with_icon(
                        UiIcon::new(UiIconId::Stop)
                            .with_size(UiIconSize::Small)
                            .with_tint(tokens.text),
                    )
                    .with_text_value("")
                    .with_layout(UiLayout::fixed(12.0, 12.0)),
            )
            .with_child(
                UiNode::new("agent.stop.label", UiNodeKind::Label)
                    .with_text_key("app.agent_stop")
                    .with_text_style(UiTextStyle::button(tokens.text))
                    .with_layout(UiLayout::fit_content()),
            )
            .with_tooltip_key("app.agent_stop_hint")
            .with_accessibility_label_key("app.agent_stop_hint")
            .with_accessibility_role(UiAccessibilityRole::Button)
            .focusable()
            .with_event(UiEventBinding::command(UiEventKind::Click, "agent.stop"));
    }
    UiNode::new("agent.send", UiNodeKind::Button)
        .with_class("agent-send-button")
        .with_layout(UiLayout::fixed(30.0, 30.0))
        .with_icon(
            UiIcon::new(UiIconId::ChevronRight)
                .with_size(UiIconSize::Toolbar)
                .with_tint(tokens.background),
        )
        .with_tooltip_key("app.agent_send")
        .with_accessibility_label_key("app.agent_send")
        .with_accessibility_role(UiAccessibilityRole::Button)
        .focusable()
        .disabled(!matches!(readiness, AgentReadiness::Ready) || media_pending)
        .with_event(UiEventBinding::command(UiEventKind::Click, "agent.submit"))
}

fn composer_meta(panel: &AgentPanel, settings: &EngineSettings) -> String {
    if panel.document_name.is_empty() {
        return String::new();
    }
    let status = if panel.saving {
        t("agent_workspace.saving", settings.language)
    } else if let Some(revision) = panel.saved_revision {
        format!(
            "{} {revision}",
            t("agent_workspace.saved_revision", settings.language)
        )
    } else {
        t("agent_workspace.autosave", settings.language)
    };
    format!(
        "{} · {} · {status}",
        t("agent_workspace.document", settings.language),
        short_text(&panel.document_name, 56)
    )
}

fn join_composer_context(context: String, meta: String) -> String {
    if meta.is_empty() { context } else { format!("{context}  ·  {meta}") }
}

pub(super) fn composer_media_height(panel: &AgentPanel) -> f32 {
    let count = panel
        .history
        .active_session()
        .map_or(0, |s| s.draft_images.len());
    (count.min(3) as f32 * 30.0)
        + if panel.media_pending() || panel.media_error.is_some() {
            38.0
        } else {
            0.0
        }
}

pub(super) fn composer_media(
    palette: StudioUiPalette,
    panel: &AgentPanel,
    _running: bool,
) -> UiNode {
    let tokens = crate::agent_workspace_surface::workspace_tokens(palette);
    let mut list = UiNode::scroll_view("agent.composer.media", raf_ui::UiScrollAxis::Vertical).with_layout(UiLayout {
        flow: UiFlow::Column,
        gap: 2.0,
        ..UiLayout::fixed(0.0, composer_media_height(panel)).with_width_mode(UiSizeMode::Fill)
    });
    if let Some(session) = panel.history.active_session() {
        for (index, image) in session
            .draft_images
            .iter()
            .enumerate()
        {
            list = list.with_child(
                UiNode::new(format!("agent.image.{index}"), UiNodeKind::Toolbar)
                    .with_layout(UiLayout {
                        flow: UiFlow::Row,
                        align_items: UiAlign::Center,
                        gap: 6.0,
                        ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill)
                    })
                    .with_child({
                        let mut thumb =
                            UiNode::new(format!("agent.image.{index}.thumb"), UiNodeKind::Image)
                                .with_layout(UiLayout::fixed(52.0, 26.0));
                        raf_ui::components::set_thumbnail_image(
                            &mut thumb,
                            crate::agent_workspace_surface::attachment_image_key(&image.file),
                            raf_ui::UiImageFit::Cover,
                            4.0,
                        );
                        thumb
                    })
                    .with_child(
                        UiNode::new(format!("agent.image.{index}.label"), UiNodeKind::Label)
                            .with_icon(UiIcon::new(UiIconId::Assets).with_size(UiIconSize::Small))
                            .with_text_value(format!(
                                "{} {} · PNG · {} × {}",
                                t("agent.media.attachment", panel.language),
                                index + 1,
                                image.width,
                                image.height
                            ))
                            .with_text_style(UiTextStyle::body(tokens.text_muted))
                            .with_layout(UiLayout {
                                grow: 1.0,
                                ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                            }),
                    )
                    .with_child(
                        icon_button(
                            &format!("agent.image.{index}.reference"),
                            UiIconId::Add,
                            "agent.media.insert_reference",
                            &format!("agent.image.reference:{}", image.file),
                        )
                    )
                    .with_child(action_button(
                        &format!("agent.image.{index}.crop"),
                        "agent.media.crop",
                        &format!("agent.image.crop:{}", image.file),
                        false,
                    ))
                    .with_child(
                        icon_button(
                            &format!("agent.image.{index}.remove"),
                            UiIconId::Close,
                            "agent.media.remove",
                            &format!("agent.image.remove:{}", image.file),
                        )
                        .disabled(panel.media_pending()),
                    ),
            );
        }
    }
    if panel.media_pending() || panel.media_error.is_some() {
        let label = UiNode::new("agent.image.status", UiNodeKind::Label)
            .with_accessibility_role(UiAccessibilityRole::Status)
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_text_overflow(UiTextOverflow::Wrap)
            .with_layout(UiLayout::fixed(0.0, 36.0).with_width_mode(UiSizeMode::Fill));
        list = list.with_child(if let Some(error) = &panel.media_error {
            label.with_text_value(error)
        } else {
            label.with_text_key("agent.media.preparing")
        });
    }
    list
}

pub(super) fn dock_approval_composer(
    palette: StudioUiPalette,
    panel: &AgentPanel,
    settings: &EngineSettings,
    width: f32,
) -> UiNode {
    let tokens = crate::agent_workspace_surface::workspace_tokens(palette);
    let count = panel.runtime.pending_calls.len();
    let call = panel
        .runtime
        .pending_calls
        .iter()
        .find(|call| call.result.is_none());
    let target = call
        .map(|call| {
            ["target", "root", "id", "parent", "name"]
                .iter()
                .find_map(|key| call.arguments.get(*key))
                .map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| v.to_string())
                })
                .unwrap_or_else(|| panel.document_name.clone())
        })
        .unwrap_or_else(|| panel.document_name.clone());
    let operation_count = call
        .and_then(|call| call.arguments.get("operations"))
        .and_then(|v| v.as_array())
        .map_or(1, Vec::len);
    let preview_chars = (((width - 40.0).max(80.0) / 7.4) * 4.3) as usize;
    let preview = call
        .map(|call| {
            call.review_preview
                .as_ref()
                .map(|preview| {
                    format!(
                        "{}\n{}",
                        preview.summary,
                        short_text(
                            &preview.diff.as_ref().unwrap_or(&preview.data).to_string(),
                            preview_chars,
                        )
                    )
                })
                .unwrap_or_else(|| {
                    short_text(
                        &serde_json::to_string_pretty(&call.arguments).unwrap_or_default(),
                        preview_chars,
                    )
                })
        })
        .unwrap_or_default();
    let mut composer = UiNode::new("agent.composer", UiNodeKind::Toolbar)
        .with_class("agent-composer")
        .with_class("agent-approval")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            padding: UiSpacing::xy(12.0, 8.0),
            ..UiLayout::fixed(0.0, APPROVAL_COMPOSER_HEIGHT).with_width_mode(UiSizeMode::Fill)
        });
    let mut header = UiNode::new("agent.approval.header", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 8.0,
            width_mode: UiSizeMode::Fill,
            height_mode: UiSizeMode::Fixed,
            basis: [0.0, 26.0],
            ..UiLayout::default()
        })
        .with_child(
            UiNode::new("agent.approval.label", UiNodeKind::Label)
                .with_text_value(format!(
                    "{} ({count})",
                    t("app.agent_pending_tools", settings.language)
                ))
                .with_text_style(UiTextStyle::button(tokens.warning))
                .with_layout(UiLayout {
                    grow: 1.0,
                    width_mode: UiSizeMode::Fill,
                    height_mode: UiSizeMode::Fixed,
                    basis: [0.0, 20.0],
                    ..UiLayout::fit_content()
                })
                .with_text_overflow(UiTextOverflow::Ellipsis),
        );
    header = header
        .with_child(action_button(
            "agent.approval.deny",
            "app.agent_deny",
            "agent.deny",
            false,
        ))
        .with_child(action_button(
            "agent.approval.approve",
            "app.agent_approve",
            "agent.approve",
            true,
        ));
    composer = composer.with_child(header);
    if let Some(call) = call {
        composer = composer
            .with_child(
                UiNode::new("agent.approval.operation.title", UiNodeKind::Label)
                    .with_text_value(call.name.clone())
                    .with_text_style(UiTextStyle::button(tokens.text))
                    .with_text_overflow(UiTextOverflow::Ellipsis)
                    .with_layout(UiLayout {
                        width_mode: UiSizeMode::Fill,
                        height_mode: UiSizeMode::Fixed,
                        basis: [0.0, 20.0],
                        ..UiLayout::fit_content()
                    }),
            )
            .with_child(
                UiNode::new("agent.approval.operation.target", UiNodeKind::Label)
                    .with_text_value(format!(
                        "{}: {} \u{00b7} {operation_count} {} \u{00b7} {} {}",
                        t("agent_workspace.target", settings.language),
                        short_text(&target, 120),
                        t("agent_workspace.operations", settings.language),
                        t("agent_workspace.revision", settings.language),
                        call.expected_revision
                            .map(|r| r.to_string())
                            .unwrap_or_else(|| "\u{2014}".into())
                    ))
                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                    .with_text_overflow(UiTextOverflow::Ellipsis)
                    .with_tooltip_value(format!(
                        "{}: {} \u{00b7} {operation_count} {} \u{00b7} {} {}",
                        t("agent_workspace.target", settings.language),
                        target,
                        t("agent_workspace.operations", settings.language),
                        t("agent_workspace.revision", settings.language),
                        call.expected_revision
                            .map(|r| r.to_string())
                            .unwrap_or_else(|| "\u{2014}".into())
                    ))
                    .with_layout(UiLayout {
                        width_mode: UiSizeMode::Fill,
                        height_mode: UiSizeMode::Fixed,
                        basis: [0.0, 18.0],
                        ..UiLayout::fit_content()
                    }),
            )
            .with_child(
                UiNode::new("agent.approval.operation.preview", UiNodeKind::Label)
                    .with_text_value(preview)
                    .with_text_overflow(UiTextOverflow::Wrap)
                    .selectable_text()
                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                    .with_layout(UiLayout {
                        width_mode: UiSizeMode::Fill,
                        height_mode: UiSizeMode::Fixed,
                        basis: [0.0, 84.0],
                        max_size: [width.max(1.0), 84.0],
                        overflow: UiOverflow::Clip,
                        ..UiLayout::default()
                    }),
            );
    }
    composer.with_child(
        UiNode::new("agent.approval.actions", UiNodeKind::Toolbar)
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                gap: 8.0,
                width_mode: UiSizeMode::Fill,
                height_mode: UiSizeMode::Fixed,
                basis: [0.0, 30.0],
                ..UiLayout::default()
            })
            .with_child(match call {
                Some(call) => action_button(
                    "agent.approval.once",
                    "agent_workspace.approve_once",
                    &format!("agent.call.approve:{}", call.id),
                    false,
                ),
                None => UiNode::new("agent.approval.once", UiNodeKind::Panel)
                    .with_style(UiStyle::transparent())
                    .with_layout(UiLayout::fixed(0.0, 0.0)),
            })
            .with_child(match call {
                Some(call) => action_button(
                    "agent.approval.skip",
                    "agent_workspace.reject_operation",
                    &format!("agent.call.deny:{}", call.id),
                    false,
                ),
                None => UiNode::new("agent.approval.skip", UiNodeKind::Panel)
                    .with_style(UiStyle::transparent())
                    .with_layout(UiLayout::fixed(0.0, 0.0)),
            }),
    )
}

#[derive(Debug, Clone, Copy)]
struct MetricsCache {
    panel: usize,
    fingerprint: u64,
    approx_tokens: usize,
}

thread_local! {
    // The composer is rebuilt on every presentation frame; the token estimate
    // only needs to be recomputed when message identity or length changes.
    static METRICS_CACHE: RefCell<Option<MetricsCache>> = RefCell::new(None);
}

fn approx_tokens(panel: &AgentPanel) -> usize {
    let panel_key = panel as *const AgentPanel as usize;
    let mut hasher = DefaultHasher::new();
    panel_key.hash(&mut hasher);
    panel.runtime.messages.len().hash(&mut hasher);
    for message in &panel.runtime.messages {
        message.id.hash(&mut hasher);
        message.content.len().hash(&mut hasher);
    }
    let fingerprint = hasher.finish();
    let cached = METRICS_CACHE.with(|cache| {
        cache
            .borrow()
            .as_ref()
            .filter(|entry| entry.panel == panel_key && entry.fingerprint == fingerprint)
            .map(|entry| entry.approx_tokens)
    });
    if let Some(tokens) = cached {
        return tokens;
    }
    let tokens = panel
        .runtime
        .messages
        .iter()
        .map(|message| message.content.chars().count().saturating_add(3) / 4)
        .sum();
    METRICS_CACHE.with(|cache| {
        *cache.borrow_mut() = Some(MetricsCache {
            panel: panel_key,
            fingerprint,
            approx_tokens: tokens,
        });
    });
    tokens
}

pub(super) fn metrics_text(
    panel: &AgentPanel,
    language: Language,
    max_response_tokens: u32,
    message_count: usize,
) -> String {
    let approx_tokens = approx_tokens(panel);
    format!(
        "{}: {message_count}  |  {}: ~{approx_tokens} {}  |  {}: {}",
        t("app.agent_messages_label", language),
        t("app.agent_context_approx", language),
        t("app.agent_tokens", language),
        t("app.agent_response_max", language),
        if max_response_tokens == 0 {
            t("app.agent_output_auto", language)
        } else {
            max_response_tokens.to_string()
        }
    )
}
