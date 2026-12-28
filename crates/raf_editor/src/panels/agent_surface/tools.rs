//! Tool approval, progress and warning widgets for the Agent surface.

use raf_ai::agent_runtime::{AgentActivitySnapshot, AgentStatus, AgentToolResult};
use raf_ai::chat::MessageRole;
use raf_core::ai::AgentMode;
use raf_core::config::{EngineSettings, Language};
use raf_core::i18n::t;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAccessibilityRole, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiIcon,
    UiIconId, UiIconSize, UiLayout, UiNode, UiNodeKind, UiOverflow, UiSizeMode, UiSpacing, UiStyle,
    UiTextOverflow, UiTextStyle,
};

use crate::panels::ai_chat::{AgentPanel, AgentReadiness};

use super::layout::{action_button, short_text, status_label, AgentSurfaceVariant};

const STATUS_CHIP_HEIGHT: f32 = 26.0;

fn chip_style(
    tokens: &raf_render::api_graphic_basic::ui_surface::UiTokens,
    accent: Option<[u8; 4]>,
) -> UiStyle {
    UiStyle {
        fill: accent
            .map(|color| crate::agent_workspace_surface::tinted_surface(tokens, color, 30))
            .unwrap_or(tokens.surface_alt),
        border: [0; 4],
        border_width: 0.0,
        radius: 6.0,
        ..UiStyle::transparent()
    }
}

fn chip_layout() -> UiLayout {
    UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 6.0,
        padding: UiSpacing::xy(8.0, 4.0),
        min_size: [0.0, STATUS_CHIP_HEIGHT],
        max_size: [420.0, 34.0],
        ..UiLayout::fit_content()
    }
}

fn chip_icon_button(id: &str, icon: UiIconId, tooltip_key: &str, command: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Button)
        .with_layout(UiLayout::fixed(20.0, 20.0))
        .with_style(UiStyle::transparent())
        .with_icon(UiIcon::new(icon).with_size(UiIconSize::Small))
        .with_tooltip_key(tooltip_key)
        .with_accessibility_label_key(tooltip_key)
        .with_accessibility_role(UiAccessibilityRole::Button)
        .focusable()
        .with_event(UiEventBinding::command(UiEventKind::Click, command))
}

pub(super) fn build_status_strip(
    palette: StudioUiPalette,
    panel: &AgentPanel,
    settings: &EngineSettings,
    readiness: AgentReadiness,
    variant: AgentSurfaceVariant,
) -> UiNode {
    let tokens = crate::agent_workspace_surface::workspace_tokens(palette);
    let mut strip = UiNode::new("agent.status.strip", UiNodeKind::Panel).with_layout(UiLayout {
        flow: UiFlow::Column,
        width_mode: UiSizeMode::Fill,
        ..UiLayout::fit_content()
    });
    // Explicit vertical flow: every status row owns its own height, so a
    // wrapped warning can never paint over the next one or the chat history.
    let mut chips = UiNode::new("agent.status.chips", UiNodeKind::Panel).with_layout(UiLayout {
        flow: UiFlow::Column,
        gap: 4.0,
        padding: UiSpacing::xy(12.0, 5.0),
        ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
    });

    if panel.opening {
        chips.layout.padding = UiSpacing::xy(12.0, 1.0);
        chips = chips.with_child(
            UiNode::new("agent.context.loading", UiNodeKind::Panel)
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    align_items: UiAlign::Center,
                    gap: 8.0,
                    padding: UiSpacing::xy(8.0, 1.0),
                    min_size: [0.0, 34.0],
                    max_size: [420.0, 34.0],
                    ..UiLayout::fit_content()
                })
                .with_style(chip_style(&tokens, None))
                .with_accessibility_role(UiAccessibilityRole::Status)
                .with_accessibility_label_key("agent_workspace.preparing_chat")
                .with_child(crate::agent_workspace_surface::loading_ring(
                    palette,
                    panel.spinner_step,
                ))
                .with_child(
                    UiNode::new("agent.context.loading.label", UiNodeKind::Label)
                        .with_text_key("agent_workspace.preparing_chat")
                        .with_text_style(UiTextStyle::button(tokens.text_muted))
                        .with_text_overflow(UiTextOverflow::Ellipsis)
                        .with_layout(UiLayout::fit_content()),
                ),
        );
        return strip.with_child(chips);
    }
    if let Some(error) = &panel.save_error {
        let full_error = crate::agent_workspace_surface::localized_error(error, settings.language);
        chips = chips.with_child(
            UiNode::new("agent.save.error", UiNodeKind::Panel)
                .with_layout(chip_layout())
                .with_style(chip_style(&tokens, Some(tokens.danger)))
                .with_accessibility_role(UiAccessibilityRole::Status)
                .with_child(
                    UiNode::new("agent.save.error.text", UiNodeKind::Label)
                        .with_text_value(short_text(&full_error, 160))
                        .with_text_style(UiTextStyle::button(tokens.text))
                        .with_text_overflow(UiTextOverflow::Ellipsis)
                        .with_tooltip_value(full_error)
                        .with_layout(UiLayout {
                            max_size: [340.0, 18.0],
                            ..UiLayout::fit_content()
                        }),
                )
                .with_child(chip_icon_button(
                    "agent.save.retry",
                    UiIconId::Refresh,
                    "agent_workspace.retry_save",
                    "agent.workspace.save.retry",
                )),
        );
    }

    match readiness {
        AgentReadiness::Ready => {}
        AgentReadiness::ProviderDisabled => {
            chips = chips.with_child(status_label(
                palette,
                "agent.status.provider-disabled",
                "app.agent_provider_disabled",
                UiIconId::Warning,
            ))
        }
        AgentReadiness::ModelMissing => {
            chips = chips.with_child(status_label(
                palette,
                "agent.status.model-missing",
                "app.agent_model_missing",
                UiIconId::Warning,
            ))
        }
        AgentReadiness::AdapterRequired => {
            chips = chips.with_child(status_label(
                palette,
                "agent.status.adapter-required",
                "app.agent_provider_adapter_required",
                UiIconId::Warning,
            ))
        }
    }

    if settings.agent_mode == AgentMode::Active {
        chips = chips.with_child(
            UiNode::new("agent.active-warning", UiNodeKind::Panel)
                .with_class("agent-active-warning")
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    align_items: UiAlign::Center,
                    gap: 8.0,
                    padding: UiSpacing::xy(10.0, 5.0),
                    min_size: [0.0, STATUS_CHIP_HEIGHT],
                    width_mode: UiSizeMode::Fill,
                    ..UiLayout::fit_content()
                })
                .with_accessibility_role(UiAccessibilityRole::Status)
                .with_accessibility_label_key("app.agent_active_mode_warning")
                .with_child(
                    UiNode::new("agent.active-warning.icon", UiNodeKind::Label)
                        .with_icon(
                            UiIcon::new(UiIconId::Warning)
                                .with_size(UiIconSize::Small)
                                .with_tint(tokens.warning),
                        )
                        .with_text_value("")
                        .with_layout(UiLayout::fixed(14.0, 14.0)),
                )
                .with_child(
                    UiNode::new("agent.active-warning.label", UiNodeKind::Label)
                        .with_text_key("app.agent_active_mode_warning")
                        .with_text_style(UiTextStyle::button(tokens.text).with_size(12.5))
                        .with_text_overflow(UiTextOverflow::Wrap)
                        .with_tooltip_key("app.agent_active_mode_warning")
                        .with_layout(UiLayout {
                            grow: 1.0,
                            width_mode: UiSizeMode::Fill,
                            ..UiLayout::fit_content()
                        }),
                )
                .with_child(
                    UiNode::new("agent.active-warning.settings", UiNodeKind::Button)
                        .with_class("agent-button")
                        .with_layout(UiLayout {
                            padding: UiSpacing::xy(8.0, 3.0),
                            ..UiLayout::fit_content()
                        })
                        .with_text_key("agent_workspace.open_settings")
                        .with_text_style(UiTextStyle::button(tokens.text).with_size(12.0))
                        .with_tooltip_key("agent_workspace.settings_hint")
                        .with_accessibility_label_key("agent_workspace.open_settings")
                        .with_accessibility_role(UiAccessibilityRole::Button)
                        .focusable()
                        .with_event(UiEventBinding::command(
                            UiEventKind::Click,
                            "agent.open-settings",
                        )),
                ),
        );
    }

    if panel.runtime.has_build_contract() {
        let checklist = panel.runtime.build_contract_checklist();
        if !checklist.is_empty() {
            let done = checklist.iter().filter(|item| item.completed).count();
            let total = checklist.len();
            let label = t("agent.contract.progress", settings.language)
                .replace("{done}", &done.to_string())
                .replace("{total}", &total.to_string());
            chips = chips.with_child(
                UiNode::new("agent.contract.progress", UiNodeKind::Panel)
                    .with_layout(chip_layout())
                    .with_style(chip_style(
                        &tokens,
                        Some(if done == total {
                            tokens.positive
                        } else {
                            tokens.warning
                        }),
                    ))
                    .with_accessibility_role(UiAccessibilityRole::Status)
                    .with_child(
                        UiNode::new("agent.contract.progress.label", UiNodeKind::Label)
                            .with_text_value(label)
                            .with_text_style(UiTextStyle::button(tokens.text))
                            .with_layout(UiLayout::fit_content()),
                    ),
            );
        }
    }

    if let Some(last_result) = last_tool_result_chip(palette, panel, settings.language) {
        chips = chips.with_child(last_result);
    }

    match panel.runtime.status {
        AgentStatus::Done => {
            if panel.runtime.task_snapshot().is_none()
                && panel
                    .history
                    .active_session()
                    .and_then(|session| session.last_task.as_ref())
                    .is_some_and(|task| !task.status.is_terminal())
            {
                chips = chips.with_child(
                    UiNode::new("agent.interrupted", UiNodeKind::Toolbar)
                        .with_layout(chip_layout())
                        .with_style(chip_style(&tokens, Some(tokens.warning)))
                        .with_child(
                            UiNode::new("agent.interrupted.label", UiNodeKind::Label)
                                .with_text_key("agent_workspace.interrupted")
                                .with_text_style(UiTextStyle::button(tokens.warning))
                                .with_text_overflow(UiTextOverflow::Ellipsis)
                                .with_tooltip_key("agent_workspace.interrupted")
                                .with_layout(UiLayout {
                                    max_size: [320.0, 18.0],
                                    ..UiLayout::fit_content()
                                }),
                        )
                        .with_child(
                            UiNode::new("agent.interrupted.resume", UiNodeKind::Button)
                                .with_layout(UiLayout {
                                    padding: UiSpacing::xy(6.0, 2.0),
                                    min_size: [0.0, 20.0],
                                    ..UiLayout::fit_content()
                                })
                                .with_text_key("agent_workspace.resume")
                                .with_text_style(UiTextStyle::button(tokens.warning))
                                .with_accessibility_role(UiAccessibilityRole::Button)
                                .focusable()
                                .with_event(UiEventBinding::command(
                                    UiEventKind::Click,
                                    "agent.resume",
                                )),
                        ),
                );
            }
        }
        AgentStatus::Thinking | AgentStatus::ExecutingTools => {
            if let Some(activity) = panel.runtime.activity_snapshot() {
                chips =
                    chips.with_child(build_live_activity(palette, settings.language, &activity));
                if panel.should_show_tool_call_warning() {
                    chips = chips.with_child(build_tool_call_warning(
                        palette,
                        settings.language,
                        activity.completed_tools,
                    ));
                }
            }
        }
        AgentStatus::CompletedWithWarnings => {
            let warnings = panel.runtime.run_warnings().join(" | ");
            let label = t("agent.status.completed_with_warnings", settings.language);
            let full = if warnings.is_empty() {
                label.clone()
            } else {
                format!("{label}: {warnings}")
            };
            chips = chips.with_child(
                UiNode::new("agent.completed_with_warnings", UiNodeKind::Panel)
                    .with_layout(chip_layout())
                    .with_style(chip_style(&tokens, Some(tokens.warning)))
                    .with_accessibility_role(UiAccessibilityRole::Status)
                    .with_child(
                        UiNode::new(
                            "agent.completed_with_warnings.label",
                            UiNodeKind::Label,
                        )
                        .with_text_value(short_text(&full, 200))
                        .with_text_style(UiTextStyle::button(tokens.text))
                        .with_text_overflow(UiTextOverflow::Ellipsis)
                        .with_icon(UiIcon::new(UiIconId::Warning).with_size(UiIconSize::Small))
                        .with_tooltip_value(full)
                        .with_layout(UiLayout {
                            max_size: [380.0, 18.0],
                            ..UiLayout::fit_content()
                        }),
                    ),
            );
        }
        AgentStatus::Blocked => {
            let error = panel
                .runtime
                .last_error
                .as_deref()
                .map(|value| short_text(value, 600))
                .unwrap_or_else(|| t("agent.status.blocked", settings.language));
            let full_error = format!("{}: {error}", t("agent.status.blocked", settings.language));
            chips = chips.with_child(
                UiNode::new("agent.blocked", UiNodeKind::Panel)
                    .with_class("agent-error")
                    .with_layout(chip_layout())
                    .with_child(
                        UiNode::new("agent.blocked.label", UiNodeKind::Label)
                            .with_text_value(short_text(&full_error, 200))
                            .with_text_style(UiTextStyle::button(tokens.text))
                            .with_text_overflow(UiTextOverflow::Ellipsis)
                            .with_icon(UiIcon::new(UiIconId::Warning).with_size(UiIconSize::Small))
                            .with_tooltip_value(full_error)
                            .with_layout(UiLayout {
                                max_size: [380.0, 18.0],
                                ..UiLayout::fit_content()
                            }),
                    ),
            );
        }
        AgentStatus::Error => {
            let error = panel
                .runtime
                .last_error
                .as_deref()
                .map(|value| short_text(value, 600))
                .unwrap_or_else(|| t("app.agent_error_label", settings.language));
            let full_error = format!("{}: {error}", t("app.agent_error_label", settings.language));
            chips = chips.with_child(
                UiNode::new("agent.error", UiNodeKind::Panel)
                    .with_class("agent-error")
                    .with_layout(chip_layout())
                    .with_child(
                        UiNode::new("agent.error.label", UiNodeKind::Label)
                            .with_text_value(short_text(&full_error, 200))
                            .with_text_style(UiTextStyle::button(tokens.text).with_size(12.5))
                            .with_text_overflow(UiTextOverflow::Ellipsis)
                            .with_icon(
                                UiIcon::new(UiIconId::Warning)
                                    .with_size(UiIconSize::Small)
                                    .with_tint(tokens.danger),
                            )
                            .with_tooltip_value(full_error)
                            .with_layout(UiLayout {
                                max_size: [380.0, 18.0],
                                ..UiLayout::fit_content()
                            }),
                    ),
            );
        }
        AgentStatus::AwaitingApproval
            if settings.agent_mode == AgentMode::Active || variant == AgentSurfaceVariant::Dock => {
        }
        AgentStatus::AwaitingInput => {
            chips = chips.with_child(
                UiNode::new("agent.question.status", UiNodeKind::Panel)
                    .with_layout(chip_layout())
                    .with_style(chip_style(&tokens, Some(tokens.warning)))
                    .with_accessibility_role(UiAccessibilityRole::Status)
                    .with_child(
                        UiNode::new("agent.question.status.label", UiNodeKind::Label)
                            .with_text_key("agent.question.waiting")
                            .with_text_style(UiTextStyle::button(tokens.warning))
                            .with_layout(UiLayout::fit_content()),
                    ),
            );
        }
        AgentStatus::AwaitingApproval => {
            if let Some(call) = panel
                .runtime
                .pending_calls
                .iter()
                .find(|call| call.result.is_none())
            {
                let target = ["target", "root", "id", "parent", "name"]
                    .iter()
                    .find_map(|key| call.arguments.get(*key))
                    .map(|v| {
                        v.as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| v.to_string())
                    })
                    .unwrap_or_else(|| panel.document_name.clone());
                let operation_count = call
                    .arguments
                    .get("operations")
                    .and_then(|v| v.as_array())
                    .map_or(1, Vec::len);
                strip = strip.with_child(
                    UiNode::new("agent.status.approval", UiNodeKind::Panel)
                        .with_layout(UiLayout {
                            flow: UiFlow::Column,
                            gap: 6.0,
                            padding: UiSpacing::xy(12.0, 4.0),
                            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                        })
                        .with_child(
                            UiNode::new("agent.approval.operation", UiNodeKind::Panel)
                                .with_layout(UiLayout {
                                    flow: UiFlow::Column,
                                    gap: 6.0,
                                    padding: UiSpacing::same(10.0),
                                    ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                                })
                                .with_style(UiStyle {
                                    fill: tokens.surface_raised,
                                    radius: 8.0,
                                    ..UiStyle::transparent()
                                })
                                .with_child(
                                    UiNode::new(
                                        "agent.approval.operation.title",
                                        UiNodeKind::Label,
                                    )
                                    .with_text_value(call.name.clone())
                                    .with_text_style(UiTextStyle::button(tokens.text))
                                    .with_text_overflow(UiTextOverflow::Ellipsis)
                                    .with_layout(UiLayout::fit_content()),
                                )
                                .with_child(
                                    UiNode::new(
                                        "agent.approval.operation.target",
                                        UiNodeKind::Label,
                                    )
                                    .with_text_value(format!(
                                        "{}: {} · {operation_count} {}",
                                        t("agent_workspace.target", settings.language),
                                        short_text(&target, 180),
                                        t("agent_workspace.operations", settings.language)
                                    ))
                                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                                    .with_text_overflow(UiTextOverflow::Ellipsis)
                                    .with_layout(
                                        UiLayout::fit_content().with_width_mode(UiSizeMode::Fill),
                                    ),
                                )
                                .with_child(
                                    UiNode::new(
                                        "agent.approval.operation.revision",
                                        UiNodeKind::Label,
                                    )
                                    .with_text_value(format!(
                                        "{} {}",
                                        t("agent_workspace.revision", settings.language),
                                        call.expected_revision
                                            .map(|r| r.to_string())
                                            .unwrap_or_else(|| "—".into())
                                    ))
                                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                                    .with_layout(UiLayout::fit_content()),
                                )
                                .with_child(
                                    UiNode::new(
                                        "agent.approval.operation.preview",
                                        UiNodeKind::Label,
                                    )
                                    .with_text_value(
                                        call.review_preview
                                            .as_ref()
                                            .map(|preview| {
                                                format!(
                                                    "{}\n{}",
                                                    preview.summary,
                                                    short_text(
                                                        &preview
                                                            .diff
                                                            .as_ref()
                                                            .unwrap_or(&preview.data)
                                                            .to_string(),
                                                        1200
                                                    )
                                                )
                                            })
                                            .unwrap_or_else(|| {
                                                short_text(
                                                    &serde_json::to_string_pretty(&call.arguments)
                                                        .unwrap_or_default(),
                                                    1200,
                                                )
                                            }),
                                    )
                                    .with_text_overflow(UiTextOverflow::Wrap)
                                    .selectable_text()
                                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                                    .with_layout(
                                        UiLayout::fit_content().with_width_mode(UiSizeMode::Fill),
                                    ),
                                )
                                .with_child(
                                    UiNode::new(
                                        "agent.approval.operation.actions",
                                        UiNodeKind::Toolbar,
                                    )
                                    .with_layout(UiLayout {
                                        flow: UiFlow::Row,
                                        gap: 8.0,
                                        ..UiLayout::fit_content()
                                    })
                                    .with_child(action_button(
                                        "agent.approval.once",
                                        "agent_workspace.approve_once",
                                        &format!("agent.call.approve:{}", call.id),
                                        true,
                                    ))
                                    .with_child(action_button(
                                        "agent.approval.skip",
                                        "agent_workspace.reject_operation",
                                        &format!("agent.call.deny:{}", call.id),
                                        false,
                                    )),
                                ),
                        ),
                );
            }
            let count = panel.runtime.pending_calls.len();
            strip = strip.with_child(
                UiNode::new("agent.status.approval.bar", UiNodeKind::Panel)
                    .with_layout(UiLayout {
                        padding: UiSpacing::xy(12.0, 4.0),
                        ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                    })
                    .with_child(
                        UiNode::new("agent.approval", UiNodeKind::Panel)
                            .with_class("agent-approval")
                            .with_layout(UiLayout {
                                flow: UiFlow::Row,
                                align_items: UiAlign::Center,
                                gap: 8.0,
                                padding: UiSpacing::xy(8.0, 4.0),
                                min_size: [0.0, 30.0],
                                ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                            })
                            .with_child(
                                UiNode::new("agent.approval.label", UiNodeKind::Label)
                                    .with_text_value(format!(
                                        "{} ({count})",
                                        t("app.agent_pending_tools", settings.language)
                                    ))
                                    .with_text_style(UiTextStyle::body(tokens.warning))
                                    .with_layout(UiLayout {
                                        grow: 1.0,
                                        width_mode: UiSizeMode::Fill,
                                        ..UiLayout::fit_content()
                                    }),
                            )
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
                            )),
                    ),
            );
        }
    }

    if !chips.children.is_empty() {
        strip.children.insert(0, chips);
    }
    strip
}

/// Compact last-outcome chip so the strip always ends in a concrete state:
/// verified, incomplete, failed or unverified.
fn last_tool_result_chip(
    palette: StudioUiPalette,
    panel: &AgentPanel,
    language: Language,
) -> Option<UiNode> {
    use crate::agent_workspace_surface::{verification_state, VerificationState};
    let tokens = crate::agent_workspace_surface::workspace_tokens(palette);
    let message = panel
        .runtime
        .messages
        .iter()
        .rev()
        .find(|message| message.role == MessageRole::Tool)?;
    let content = message.content.trim();
    if content.is_empty() {
        return None;
    }
    let (state_key, color, detail) = match serde_json::from_str::<AgentToolResult>(content) {
        Ok(result) => {
            let verification = result
                .verification
                .as_ref()
                .and_then(|verification| verification.get("status"))
                .and_then(serde_json::Value::as_str)
                .map(verification_state)
                .filter(|state| *state != VerificationState::None);
            let key = match verification {
                Some(VerificationState::Failed) => "agent_workspace.validation_failed",
                Some(VerificationState::Incomplete) => "agent_workspace.incomplete",
                Some(VerificationState::Verified) => "agent_workspace.verified",
                _ if !result.ok => "agent_workspace.validation_failed",
                _ if result.partial || !result.warnings.is_empty() => "agent_workspace.incomplete",
                _ => "agent_workspace.unverified",
            };
            let color = match key {
                "agent_workspace.verified" => tokens.positive,
                "agent_workspace.incomplete" => tokens.warning,
                "agent_workspace.validation_failed" => tokens.danger,
                _ => tokens.text_muted,
            };
            (key, color, result.summary)
        }
        Err(_) => {
            if !super::history::tool_needs_attention(message) {
                return None;
            }
            let detail = content.lines().next().unwrap_or(content).to_string();
            ("agent_workspace.validation_failed", tokens.danger, detail)
        }
    };
    let label = format!(
        "{}: {}",
        t("agent_workspace.last_result", language),
        t(state_key, language)
    );
    let tooltip = if detail.trim().is_empty() {
        label.clone()
    } else {
        short_text(&format!("{label} · {}", detail.trim()), 240)
    };
    Some(
        UiNode::new("agent.last-result", UiNodeKind::Panel)
            .with_class("agent-last-result")
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                gap: 6.0,
                padding: UiSpacing::xy(8.0, 4.0),
                min_size: [0.0, STATUS_CHIP_HEIGHT],
                ..UiLayout::fit_content()
            })
            .with_style(chip_style(&tokens, Some(color)))
            .with_accessibility_role(UiAccessibilityRole::Status)
            .with_tooltip_value(tooltip)
            .with_child(
                UiNode::new("agent.last-result.dot", UiNodeKind::Panel)
                    .with_layout(UiLayout::fixed(6.0, 6.0))
                    .with_style(UiStyle {
                        fill: color,
                        radius: 3.0,
                        ..UiStyle::transparent()
                    }),
            )
            .with_child(
                UiNode::new("agent.last-result.label", UiNodeKind::Label)
                    .with_text_value(label)
                    .with_text_style(UiTextStyle::button(tokens.text).with_size(12.0))
                    .with_text_overflow(UiTextOverflow::Ellipsis)
                    .with_layout(UiLayout {
                        max_size: [300.0, 18.0],
                        ..UiLayout::fit_content()
                    }),
            ),
    )
}

pub(super) fn build_live_activity(
    palette: StudioUiPalette,
    language: Language,
    activity: &AgentActivitySnapshot,
) -> UiNode {
    let tokens = crate::agent_workspace_surface::workspace_tokens(palette);
    let tool = activity.current_tool.as_deref();
    let activity_key = match tool {
        Some("external_studio_install") => "app.agent_studio_installing",
        Some("asset_generate_image" | "asset_generate_local_png" | "external_studio_generate") => {
            "app.agent_asset_generating"
        }
        Some(name) if name.starts_with("assets_") || name == "asset_inspect" => {
            "app.agent_activity_assets"
        }
        Some("viewport_capture") => "app.agent_activity_viewport",
        Some(name)
            if name.contains("verify")
                || name.contains("audit")
                || name.contains("overlap")
                || name.contains("spatial") =>
        {
            "app.agent_activity_verifying"
        }
        Some(name)
            if name.starts_with("scene_")
                && !matches!(name, "scene_outline" | "scene_query" | "scene_inspect") =>
        {
            "app.agent_activity_building"
        }
        Some(_) => "app.agent_activity_inspecting",
        None if activity.completed_tools > 0 => "app.agent_activity_reviewing",
        None => "app.agent_activity_thinking",
    };
    let icon = match tool {
        Some(name)
            if name.starts_with("asset_generate_") || name.starts_with("external_studio_") =>
        {
            UiIconId::Assets
        }
        Some(name) if name.starts_with("assets_") || name == "asset_inspect" => UiIconId::Assets,
        Some("viewport_capture") => UiIconId::Eye,
        Some(name) if name.contains("verify") || name.contains("audit") => UiIconId::Success,
        Some(name) if name.starts_with("scene_") => UiIconId::Scene,
        _ => UiIconId::Agent,
    };
    let mut details = Vec::new();
    if let Some(tool) = tool {
        details.push(tool.to_string());
    }
    if activity.total_tools > 0 {
        details.push(format!(
            "{}/{} {}",
            activity.completed_tools,
            activity.total_tools,
            t("app.agent_activity_tools", language)
        ));
    }
    details.push(match activity.turn_limit {
        Some(limit) => format!(
            "{} {}/{}",
            t("app.agent_activity_turn", language),
            activity.turn.max(1),
            limit
        ),
        None => format!(
            "{} {}",
            t("app.agent_activity_turn", language),
            activity.turn.max(1)
        ),
    });
    if let Some(limit) = activity.tool_call_limit {
        details.push(format!("{}/{}", activity.completed_tools, limit));
    }
    if activity.elapsed_seconds > 0 {
        details.push(format!("{}s", activity.elapsed_seconds));
    }
    let mut live_layout = chip_layout();
    live_layout.grow = 1.0;
    live_layout.width_mode = UiSizeMode::Fill;
    live_layout.min_size = [230.0, STATUS_CHIP_HEIGHT];
    live_layout.max_size = [0.0, 40.0];
    UiNode::new("agent.live-activity", UiNodeKind::Panel)
        .with_class("agent-live-activity")
        .with_accessibility_role(UiAccessibilityRole::Status)
        .with_accessibility_label_key(activity_key)
        .with_accessibility_description_key("app.agent_activity_live_hint")
        .with_layout(live_layout)
        .with_tooltip_value(details.join("  |  "))
        .with_child(
            UiNode::new("agent.live-activity.icon", UiNodeKind::Label)
                .with_icon(
                    UiIcon::new(icon)
                        .with_size(UiIconSize::Small)
                        .with_tint(tokens.accent_hot),
                )
                .with_text_value("")
                .with_layout(UiLayout::fixed(14.0, 14.0)),
        )
        .with_child(
            UiNode::new("agent.live-activity.copy", UiNodeKind::Panel)
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    align_items: UiAlign::Center,
                    gap: 6.0,
                    grow: 1.0,
                    width_mode: UiSizeMode::Fill,
                    overflow: UiOverflow::Clip,
                    ..UiLayout::default()
                })
                .with_child(
                    UiNode::new("agent.live-activity.title", UiNodeKind::Label)
                        .with_text_key(activity_key)
                        .with_text_style(UiTextStyle::button(tokens.text).with_size(12.5))
                        .with_text_overflow(UiTextOverflow::Ellipsis)
                        .with_tooltip_value(details.join("  |  "))
                        .with_layout(UiLayout {
                            grow: 1.0,
                            width_mode: UiSizeMode::Fill,
                            ..UiLayout::fit_content()
                        }),
                )
                .with_child(
                    UiNode::new("agent.live-activity.detail", UiNodeKind::Label)
                        .with_text_value(details.join("  |  "))
                        .with_text_style(UiTextStyle::button(tokens.text_muted).with_size(12.0))
                        .with_text_overflow(UiTextOverflow::Ellipsis)
                        .with_tooltip_value(details.join("  |  "))
                        .with_layout(UiLayout {
                            width_mode: UiSizeMode::Fixed,
                            height_mode: UiSizeMode::Fixed,
                            basis: [136.0, 18.0],
                            ..UiLayout::default()
                        }),
                ),
        )
        .with_child(
            UiNode::new("agent.live-activity.elapsed", UiNodeKind::Label)
                .with_text_value(format_elapsed(activity.elapsed_seconds))
                .with_text_style(UiTextStyle::button(tokens.text_muted).with_size(12.0))
                .with_layout(UiLayout::fixed(42.0, 18.0)),
        )
}

pub(super) fn build_tool_call_warning(
    palette: StudioUiPalette,
    language: Language,
    completed_tools: usize,
) -> UiNode {
    let tokens = crate::agent_workspace_surface::workspace_tokens(palette);
    UiNode::new("agent.tool-call-warning", UiNodeKind::Panel)
        .with_class("agent-tool-call-warning")
        .with_accessibility_role(UiAccessibilityRole::Status)
        .with_accessibility_label_key("app.agent_tool_call_warning")
        .with_accessibility_description_key("app.agent_tool_warning_hint")
        .with_layout(chip_layout())
        .with_tooltip_key("app.agent_tool_warning_hint")
        .with_style(chip_style(&tokens, Some(tokens.warning)))
        .with_child(
            UiNode::new("agent.tool-call-warning.icon", UiNodeKind::Label)
                .with_icon(
                    UiIcon::new(UiIconId::Warning)
                        .with_size(UiIconSize::Small)
                        .with_tint(tokens.warning),
                )
                .with_text_value("")
                .with_layout(UiLayout::fixed(14.0, 14.0)),
        )
        .with_child(
            UiNode::new("agent.tool-call-warning.top", UiNodeKind::Toolbar)
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    align_items: UiAlign::Center,
                    gap: 6.0,
                    grow: 1.0,
                    width_mode: UiSizeMode::Fill,
                    overflow: UiOverflow::Clip,
                    ..UiLayout::default()
                })
                .with_child(
                    UiNode::new("agent.tool-call-warning.copy", UiNodeKind::Panel)
                        .with_layout(UiLayout {
                            flow: UiFlow::Row,
                            align_items: UiAlign::Center,
                            gap: 6.0,
                            grow: 1.0,
                            width_mode: UiSizeMode::Fill,
                            overflow: UiOverflow::Clip,
                            ..UiLayout::default()
                        })
                        .with_child(
                            UiNode::new("agent.tool-call-warning.title", UiNodeKind::Label)
                                .with_text_value(format!(
                                    "{} ({completed_tools})",
                                    t("app.agent_tool_call_warning", language)
                                ))
                                .with_text_style(UiTextStyle::button(tokens.text).with_size(12.5))
                                .with_text_overflow(UiTextOverflow::Ellipsis)
                                .with_layout(UiLayout {
                                    max_size: [180.0, 18.0],
                                    ..UiLayout::fit_content()
                                }),
                        )
                        .with_child(
                            UiNode::new("agent.tool-call-warning.hint", UiNodeKind::Label)
                                .with_text_key("app.agent_tool_warning_hint")
                                .with_text_style(
                                    UiTextStyle::button(tokens.text_muted).with_size(12.0),
                                )
                                .with_text_overflow(UiTextOverflow::Ellipsis)
                                .with_tooltip_key("app.agent_tool_warning_hint")
                                .with_layout(UiLayout {
                                    max_size: [220.0, 18.0],
                                    ..UiLayout::fit_content()
                                }),
                        ),
                ),
        )
        .with_child(
            UiNode::new("agent.tool-call-warning.actions", UiNodeKind::Toolbar)
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    align_items: UiAlign::Center,
                    gap: 4.0,
                    ..UiLayout::fit_content()
                })
                .with_child(chip_icon_button(
                    "agent.tool-call-warning.settings",
                    UiIconId::Settings,
                    "app.agent_tool_warning_settings",
                    "agent.open-settings",
                ))
                .with_child(chip_icon_button(
                    "agent.tool-call-warning.stop",
                    UiIconId::Stop,
                    "app.agent_tool_warning_stop",
                    "agent.stop",
                ))
                .with_child(chip_icon_button(
                    "agent.tool-call-warning.dismiss",
                    UiIconId::Close,
                    "app.agent_tool_warning_dismiss",
                    "agent.tool-warning.dismiss",
                )),
        )
}

pub(super) fn format_elapsed(seconds: u64) -> String {
    let minutes = seconds / 60;
    let seconds = seconds % 60;
    format!("{minutes:02}:{seconds:02}")
}

pub(super) fn build_attach_strip(
    palette: StudioUiPalette,
    panel: &AgentPanel,
    settings: &EngineSettings,
    width: f32,
) -> UiNode {
    let tokens = crate::agent_workspace_surface::workspace_tokens(palette);
    let status = crate::attach_status::snapshot();
    let language = settings.language;
    let (accent, status_text) = if !status.enabled {
        (tokens.text_muted, t("agent.attach.disabled", language))
    } else if !status.listening {
        (tokens.danger, t("agent.attach.unavailable", language))
    } else if status.clients == 0 {
        (tokens.warning, t("agent.attach.idle", language))
    } else {
        (
            tokens.positive,
            t("agent.attach.clients", language).replace("{count}", &status.clients.to_string()),
        )
    };
    let copied = panel
        .attach_copy_feedback_at
        .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(2));
    let label = if copied {
        t("agent.attach.copied", language)
    } else {
        status_text
    };
    let mut chip = UiNode::new("agent.attach.chip", UiNodeKind::Panel)
        .with_layout(chip_layout())
        .with_style(chip_style(&tokens, Some(accent)))
        .with_accessibility_role(UiAccessibilityRole::Status)
        .with_child(
            UiNode::new("agent.attach.dot", UiNodeKind::Panel)
                .with_layout(UiLayout::fixed(8.0, 8.0))
                .with_style(UiStyle {
                    fill: accent,
                    radius: 4.0,
                    ..UiStyle::transparent()
                }),
        )
        .with_child(
            UiNode::new("agent.attach.label", UiNodeKind::Label)
                .with_text_value(label)
                .with_text_style(UiTextStyle::button(tokens.text))
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_layout(UiLayout {
                    max_size: [260.0, 18.0],
                    ..UiLayout::fit_content()
                }),
        );
    if width >= 520.0 {
        if let Some(last) = &status.last {
            let source = status.client_label().unwrap_or("");
            let last_label = t("agent.attach.last", language).replace("{command}", &last.name);
            let text = if source.is_empty() {
                last_label
            } else {
                format!("{last_label} · {source}")
            };
            chip = chip.with_child(
                UiNode::new("agent.attach.last", UiNodeKind::Label)
                    .with_text_value(short_text(&text, 44))
                    .with_text_style(UiTextStyle::button(tokens.text_muted))
                    .with_text_overflow(UiTextOverflow::Ellipsis)
                    .with_layout(UiLayout {
                        max_size: [220.0, 18.0],
                        ..UiLayout::fit_content()
                    }),
            );
        }
    }
    let tooltip = if status.enabled {
        format!(
            "{} · {} · {}",
            t("agent.attach.title", language),
            status.endpoint.clone().unwrap_or_default(),
            status
                .last
                .as_ref()
                .map(|last| last.name.clone())
                .unwrap_or_default()
        )
    } else {
        t("agent.attach.disabled", language)
    };
    let mut strip = UiNode::new("agent.attach.strip", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 4.0,
            padding: UiSpacing::xy(12.0, 2.0),
            width_mode: UiSizeMode::Fill,
            ..UiLayout::fit_content()
        })
        .with_child(chip.with_tooltip_value(tooltip));
    strip = strip.with_child(chip_icon_button(
        "agent.attach.restart",
        UiIconId::Refresh,
        "agent.attach.restart",
        "agent.attach.restart",
    ));
    strip = strip.with_child(chip_icon_button(
        "agent.attach.copy",
        UiIconId::Copy,
        "agent.attach.copy",
        "agent.attach.copy",
    ));
    if width >= 560.0 {
        let toggle_key = if status.enabled {
            "agent.attach.disable"
        } else {
            "agent.attach.enable"
        };
        strip = strip.with_child(
            UiNode::new("agent.attach.toggle", UiNodeKind::Button)
                .with_layout(UiLayout {
                    padding: UiSpacing::xy(6.0, 3.0),
                    min_size: [0.0, 20.0],
                    ..UiLayout::fit_content()
                })
                .with_text_key(toggle_key)
                .with_text_style(UiTextStyle::button(tokens.text_muted))
                .with_tooltip_key(toggle_key)
                .with_accessibility_label_key(toggle_key)
                .with_accessibility_role(UiAccessibilityRole::Button)
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "agent.attach.toggle",
                )),
        );
    }
    strip
}
