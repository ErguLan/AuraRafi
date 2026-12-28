//! Evidence tabs, gallery, comparison and read-only 3D preview.

use raf_ai::agent_runtime::AgentStatus;

use super::layout::{label, verification_label_key, verification_state, VerificationState};
use super::tools::{world_panel, WorldPanelModel};
use super::*;

pub(super) fn evidence_surface(
    palette: StudioUiPalette,
    panel: &crate::panels::ai_chat::AgentPanel,
    language: Language,
    rect: UiRect,
    tab: EvidenceTab,
    game: bool,
    project: Option<&raf_core::project::Project>,
) -> UiNode {
    let tokens = workspace_tokens(palette);
    let mut root = UiNode::new("agent.workspace.evidence", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 12.0,
            padding: UiSpacing::same(12.0),
            ..UiLayout::absolute(rect).with_z_index(30)
        })
        .with_style(UiStyle {
            fill: tokens.surface,
            ..UiStyle::transparent()
        });
    let mut tabs =
        UiNode::new("agent.workspace.evidence.tabs", UiNodeKind::Toolbar).with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 2.0,
            ..UiLayout::fixed(0.0, 36.0).with_width_mode(UiSizeMode::Fill)
        });
    for (id, key, value) in [
        ("changes", "agent_workspace.changes", EvidenceTab::Changes),
        ("world", "agent_workspace.world", EvidenceTab::World),
        (
            "artifacts",
            "agent_workspace.artifacts",
            EvidenceTab::Artifacts,
        ),
        (
            "verification",
            "agent_workspace.verification",
            EvidenceTab::Verification,
        ),
        (
            "preview",
            "agent_workspace.preview_3d",
            EvidenceTab::Preview,
        ),
    ] {
        let mut item = button(
            &format!("agent.workspace.tab.{id}"),
            key,
            &format!("agent.workspace.tab.{id}"),
            &tokens,
        )
        .with_accessibility_selected(tab == value);
        item.layout = match value {
            EvidenceTab::Preview => UiLayout::fixed(32.0, 30.0),
            _ => UiLayout {
                padding: UiSpacing::xy(5.0, 6.0),
                height_mode: UiSizeMode::Fixed,
                basis: [0.0, 30.0],
                ..UiLayout::fit_content()
            },
        };
        if value == EvidenceTab::Preview {
            item.text_key = None;
            item.icon = Some(UiIcon::new(UiIconId::ScenePreview).with_tint(tokens.text));
            item.tooltip_key = Some(key.into());
        } else {
            item.text_style = Some(UiTextStyle::button(if tab == value {
                tokens.text
            } else {
                tokens.text_muted
            }));
        }
        item.style.fill = if tab == value {
            tokens.surface_raised
        } else {
            [0; 4]
        };
        item.style.border_width = 0.0;
        tabs = tabs.with_child(item);
    }
    tabs = tabs
        .with_child(
            UiNode::new("agent.workspace.evidence.tabs.spacer", UiNodeKind::Panel)
                .with_layout(UiLayout {
                    grow: 1.0,
                    width_mode: UiSizeMode::Fill,
                    ..UiLayout::fixed(0.0, 1.0)
                })
                .with_style(UiStyle::transparent()),
        )
        .with_child(
            UiNode::new("agent.workspace.review.close", UiNodeKind::Button)
                .with_layout(UiLayout::fixed(28.0, 28.0))
                .with_style(UiStyle::transparent())
                .with_icon(
                    UiIcon::new(UiIconId::ChevronRight)
                        .with_size(UiIconSize::Small)
                        .with_tint(tokens.text_muted),
                )
                .with_tooltip_key("agent_workspace.collapse_review")
                .with_accessibility_label_key("agent_workspace.collapse_review")
                .with_accessibility_role(UiAccessibilityRole::Button)
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "agent.workspace.review.close",
                )),
        );
    root = root.with_child(tabs);
    if tab == EvidenceTab::World {
        let Some(project) = project.filter(|_| game) else {
            return root.with_child(
                label(
                    "agent.workspace.world.unavailable",
                    "agent_workspace.world_game_only",
                    &tokens,
                )
                .with_text_overflow(UiTextOverflow::Wrap)
                .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)),
            );
        };
        let model = WorldPanelModel::load(project, panel);
        return root.with_child(world_panel(palette, language, &model));
    }
    if tab == EvidenceTab::Preview {
        if !game {
            return root.with_child(
                label(
                    "agent.workspace.preview.unavailable",
                    "agent_workspace.preview_game_only",
                    &tokens,
                )
                .with_text_overflow(UiTextOverflow::Wrap)
                .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)),
            );
        }
        root.style.fill = [0; 4];
        root.layout.padding = UiSpacing::ZERO;
        root.children[0].layout = UiLayout {
            flow: UiFlow::Row,
            gap: 4.0,
            ..UiLayout::absolute(UiRect::new(12.0, 12.0, rect.width - 24.0, 34.0))
        };
        for (id, area) in [
            ("top", UiRect::new(0.0, 0.0, rect.width, 86.0)),
            (
                "bottom",
                UiRect::new(0.0, rect.height - 46.0, rect.width, 46.0),
            ),
            ("left", UiRect::new(0.0, 0.0, 8.0, rect.height)),
            (
                "right",
                UiRect::new(rect.width - 8.0, 0.0, 8.0, rect.height),
            ),
        ] {
            root.children.insert(
                0,
                UiNode::new(
                    format!("agent.workspace.preview.background.{id}"),
                    UiNodeKind::Panel,
                )
                .with_layout(UiLayout::absolute(area))
                .with_style(UiStyle {
                    fill: tokens.surface,
                    ..UiStyle::transparent()
                }),
            );
        }
        let agent_controls = matches!(
            panel.runtime.status,
            AgentStatus::Thinking | AgentStatus::ExecutingTools
        );
        let agent_waits = matches!(panel.runtime.status, AgentStatus::AwaitingApproval);
        let gutter_color = if agent_controls {
            tokens.accent
        } else if agent_waits {
            tokens.warning
        } else {
            tokens.border
        };
        // The gutter frames the canvas without painting over it. A one-pixel
        // edge communicates whether the Agent owns the environment.
        for (id, area) in [
            (
                "top",
                UiRect::new(8.0, 85.0, (rect.width - 16.0).max(1.0), 1.0),
            ),
            (
                "bottom",
                UiRect::new(8.0, rect.height - 47.0, (rect.width - 16.0).max(1.0), 1.0),
            ),
            (
                "left",
                UiRect::new(7.0, 86.0, 1.0, (rect.height - 132.0).max(1.0)),
            ),
            (
                "right",
                UiRect::new(rect.width - 9.0, 86.0, 1.0, (rect.height - 132.0).max(1.0)),
            ),
        ] {
            root = root.with_child(
                UiNode::new(
                    format!("agent.workspace.preview.gutter.{id}"),
                    UiNodeKind::Panel,
                )
                .with_layout(UiLayout::absolute(area).with_z_index(1))
                .with_style(UiStyle {
                    fill: gutter_color,
                    ..UiStyle::transparent()
                }),
            );
        }
        let icon_button = |id: &str, key: &str, command: &str, icon| {
            let mut node = button(id, key, command, &tokens)
                .with_icon(UiIcon::new(icon).with_tint(tokens.text))
                .with_tooltip_key(key);
            node.text_key = None;
            node.layout = UiLayout::fixed(30.0, 28.0);
            node
        };
        let mut controls = UiNode::new("agent.workspace.preview.controls", UiNodeKind::Toolbar)
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                gap: 8.0,
                align_items: UiAlign::Center,
                ..UiLayout::absolute(UiRect::new(12.0, 50.0, rect.width - 24.0, 28.0))
            });
        if agent_controls {
            controls = controls.with_child(preview_agent_chip(
                &tokens,
                "agent_workspace.preview_agent_using",
                tokens.accent,
                false,
                (rect.width - 150.0).clamp(160.0, 360.0),
            ));
        } else if agent_waits {
            controls = controls.with_child(preview_agent_chip(
                &tokens,
                "agent_workspace.preview_agent_waiting",
                tokens.warning,
                true,
                (rect.width - 150.0).clamp(160.0, 360.0),
            ));
        }
        controls = controls
            .with_child(
                label(
                    "agent.workspace.preview.readonly",
                    "agent_workspace.preview_readonly",
                    &tokens,
                )
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fit_content()
                }),
            )
            .with_child(icon_button(
                "agent.workspace.preview.fit",
                "agent_workspace.preview_fit",
                "agent.workspace.preview.fit",
                UiIconId::Focus,
            ))
            .with_child(icon_button(
                "agent.workspace.preview.close",
                "agent_workspace.preview_close",
                "agent.workspace.preview.close",
                UiIconId::Close,
            ));
        return root
            .with_child(controls)
            .with_child(
                UiNode::new("agent.workspace.preview.canvas", UiNodeKind::Canvas)
                    .with_layout(UiLayout::absolute(UiRect::new(
                        8.0,
                        86.0,
                        rect.width - 16.0,
                        (rect.height - 132.0).max(1.0),
                    )))
                    .with_style(UiStyle::transparent())
                    .with_accessibility_label_key("agent_workspace.preview_3d"),
            )
            .with_child(
                label(
                    "agent.workspace.preview.help",
                    "agent_workspace.preview_controls",
                    &tokens,
                )
                .with_text_overflow(UiTextOverflow::Wrap)
                .with_layout(UiLayout::absolute(UiRect::new(
                    12.0,
                    rect.height - 40.0,
                    rect.width - 24.0,
                    36.0,
                ))),
            );
    }
    if tab == EvidenceTab::Artifacts {
        return root.with_child(evidence_gallery(palette, panel, language));
    }
    let mut list = UiNode::scroll_view("agent.workspace.evidence.scroll", UiScrollAxis::Vertical)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            grow: 1.0,
            gap: 12.0,
            ..UiLayout::fill(UiFlow::Column)
        });
    // Reserve the retained scrollbar gutter so cards and any right-side
    // actions stay readable while the list overflows.
    let entry_width = (rect.width - 24.0 - 20.0).max(120.0);
    let mut count = 0;
    for message in panel
        .runtime
        .messages
        .iter()
        .rev()
        .filter(|m| m.role == MessageRole::Tool)
        .take(24)
    {
        let Ok(result) = serde_json::from_str::<AgentToolResult>(&message.content) else {
            continue;
        };
        let relevant = match tab {
            EvidenceTab::Changes => result.diff.is_some() || result.changed,
            EvidenceTab::World => false,
            EvidenceTab::Artifacts => {
                result.data.get("artifact").is_some()
                    || result
                        .data
                        .pointer("/receipt/artifacts")
                        .and_then(|v| v.as_array())
                        .is_some_and(|artifacts| !artifacts.is_empty())
                    || result
                        .references
                        .iter()
                        .any(|r| r.contains("generated") || r.contains("agent_artifacts"))
            }
            EvidenceTab::Verification => result.verification.is_some(),
            EvidenceTab::Preview => false,
        };
        if !relevant {
            continue;
        }
        count += 1;
        let id = format!("agent.workspace.evidence.{}", message.id);
        let mut entry = UiNode::new(&id, UiNodeKind::Panel)
            .with_layout(UiLayout {
                flow: UiFlow::Column,
                gap: 6.0,
                padding: UiSpacing::same(10.0),
                width_mode: UiSizeMode::Fixed,
                height_mode: UiSizeMode::FitContent,
                basis: [entry_width, 0.0],
                ..UiLayout::default()
            })
            .with_style(UiStyle {
                fill: tokens.surface_alt,
                radius: 8.0,
                ..UiStyle::transparent()
            })
            .with_child(
                UiNode::new(format!("{id}.summary"), UiNodeKind::Label)
                    .with_text_value(result.summary)
                    .with_text_overflow(UiTextOverflow::Wrap)
                    .with_text_style(UiTextStyle::body(tokens.text))
                    .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)),
            );
        if tab == EvidenceTab::Changes {
            if let Some(diff) = result.diff.as_ref() {
                let count = |key: &str| {
                    diff.get(key)
                        .and_then(serde_json::Value::as_array)
                        .map_or(0, Vec::len)
                };
                let created = count("created");
                let updated = count("updated");
                let deleted = count("deleted");
                if created + updated + deleted > 0 {
                    entry = entry.with_child(
                        UiNode::new(format!("{id}.diff_summary"), UiNodeKind::Label)
                            .with_text_value(
                                t("agent_workspace.changes_summary", language)
                                    .replace("{created}", &created.to_string())
                                    .replace("{updated}", &updated.to_string())
                                    .replace("{deleted}", &deleted.to_string()),
                            )
                            .with_text_style(UiTextStyle::body(tokens.text_muted))
                            .with_layout(UiLayout::fit_content()),
                    );
                }
            }
        }
        if let Some(revision) = result.revision {
            entry = entry.with_child(
                UiNode::new(format!("{id}.revision"), UiNodeKind::Label)
                    .with_text_value(format!(
                        "{} {revision}",
                        t("agent_workspace.revision", language)
                    ))
                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                    .with_layout(UiLayout::fit_content()),
            );
        }
        if result
            .data
            .pointer("/persistence/saved")
            .and_then(|value| value.as_bool())
            == Some(true)
        {
            entry = entry.with_child(label(
                &format!("{id}.saved"),
                "agent_workspace.autosave",
                &tokens,
            ));
        }
        let detail = match tab {
            EvidenceTab::Changes => result.diff.as_ref(),
            EvidenceTab::World => None,
            EvidenceTab::Artifacts => result
                .data
                .get("artifact")
                .or_else(|| result.data.pointer("/receipt/artifacts")),
            EvidenceTab::Verification => result.verification.as_ref(),
            EvidenceTab::Preview => None,
        };
        if let Some(detail) = detail {
            entry = entry.with_child(button(
                &format!("{id}.expand"),
                "agent_workspace.details",
                &format!("agent.tool.toggle:{}", message.id),
                &tokens,
            ));
            if panel.expanded_tools.contains(&message.id.to_string()) {
                let text = serde_json::to_string_pretty(detail)
                    .unwrap_or_default()
                    .chars()
                    .take(4096)
                    .collect::<String>();
                entry = entry.with_child(
                    UiNode::new(format!("{id}.detail"), UiNodeKind::Label)
                        .with_text_value(text)
                        .with_text_overflow(UiTextOverflow::Wrap)
                        .selectable_text()
                        .with_text_style(UiTextStyle::body(tokens.text_muted))
                        .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)),
                );
            }
        }
        for (index, reference) in result.references.iter().take(12).enumerate() {
            entry = entry.with_child(
                UiNode::new(format!("{id}.reference.{index}"), UiNodeKind::Label)
                    .with_text_value(reference.clone())
                    .selectable_text()
                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                    .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)),
            );
        }
        if let Some(verification) = result.verification {
            let status = verification
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            let state = verification_state(status);
            let (key, color) = match state {
                VerificationState::Verified => (verification_label_key(state), tokens.positive),
                VerificationState::Failed => (verification_label_key(state), tokens.danger),
                VerificationState::Incomplete => (verification_label_key(state), tokens.warning),
                VerificationState::None => {
                    if status.eq_ignore_ascii_case("preview") {
                        ("agent_workspace.preview", tokens.text_muted)
                    } else {
                        (verification_label_key(state), tokens.text_muted)
                    }
                }
            };
            entry = entry.with_child(
                UiNode::new(format!("{id}.verification"), UiNodeKind::Label)
                    .with_text_key(key)
                    .with_text_style(UiTextStyle::body(color).with_size(12.5))
                    .with_layout(UiLayout::fit_content()),
            );
        }
        list = list.with_child(entry);
    }
    if count == 0 {
        list = list.with_child(
            label(
                "agent.workspace.evidence.empty",
                "agent_workspace.no_evidence",
                &tokens,
            )
            .with_text_overflow(UiTextOverflow::Wrap)
            .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)),
        );
    }
    if matches!(tab, EvidenceTab::Changes | EvidenceTab::Verification) {
        let diagnostics = panel.runtime.diagnostics_snapshot();
        let anomalies: Vec<String> = diagnostics
            .get("text_tool_call_anomalies")
            .and_then(|value| value.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let http_errors: Vec<String> = diagnostics
            .get("http_errors")
            .and_then(|value| value.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if !anomalies.is_empty() || !http_errors.is_empty() {
            let mut card = UiNode::new("agent.workspace.diagnostics", UiNodeKind::Panel)
                .with_layout(UiLayout {
                    flow: UiFlow::Column,
                    gap: 4.0,
                    padding: UiSpacing::same(8.0),
                    ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                })
                .with_style(UiStyle {
                    fill: tokens.surface_alt,
                    border: tokens.border,
                    border_width: 1.0,
                    radius: 8.0,
                    ..UiStyle::transparent()
                })
                .with_child(label(
                    "agent.workspace.diagnostics.title",
                    "agent_workspace.diagnostics",
                    &tokens,
                ));
            if let Some(model) = diagnostics.get("model").and_then(|value| value.as_str()) {
                if !model.is_empty() {
                    card = card.with_child(
                        UiNode::new("agent.workspace.diagnostics.model", UiNodeKind::Label)
                            .with_text_value(model.to_string())
                            .with_text_style(UiTextStyle::body(tokens.text_muted))
                            .with_text_overflow(UiTextOverflow::Ellipsis)
                            .with_layout(UiLayout {
                                width_mode: UiSizeMode::Fill,
                                ..UiLayout::fit_content()
                            }),
                    );
                }
            }
            if let Some(reason) = diagnostics
                .get("finish_reason")
                .and_then(|value| value.as_str())
            {
                card = card.with_child(
                    UiNode::new("agent.workspace.diagnostics.finish", UiNodeKind::Label)
                        .with_text_value(format!("finish_reason: {reason}"))
                        .with_text_style(UiTextStyle::body(tokens.warning).with_size(12.0))
                        .with_text_overflow(UiTextOverflow::Wrap)
                        .with_layout(UiLayout {
                            width_mode: UiSizeMode::Fill,
                            ..UiLayout::fit_content()
                        }),
                );
            }
            for (index, anomaly) in anomalies.iter().take(3).enumerate() {
                card = card.with_child(
                    UiNode::new(
                        format!("agent.workspace.diagnostics.anomaly.{index}"),
                        UiNodeKind::Label,
                    )
                    .with_text_value(anomaly.clone())
                    .with_text_style(UiTextStyle::body(tokens.text_muted).with_size(12.0))
                    .with_text_overflow(UiTextOverflow::Wrap)
                    .with_layout(UiLayout {
                        width_mode: UiSizeMode::Fill,
                        ..UiLayout::fit_content()
                    }),
                );
            }
            for (index, error) in http_errors.iter().take(2).enumerate() {
                card = card.with_child(
                    UiNode::new(
                        format!("agent.workspace.diagnostics.error.{index}"),
                        UiNodeKind::Label,
                    )
                    .with_text_value(error.clone())
                    .with_text_style(UiTextStyle::body(tokens.danger).with_size(12.0))
                    .with_text_overflow(UiTextOverflow::Wrap)
                    .with_layout(UiLayout {
                        width_mode: UiSizeMode::Fill,
                        ..UiLayout::fit_content()
                    }),
                );
            }
            list = list.with_child(card);
        }
    }
    root.with_child(list)
}

fn preview_agent_chip(
    tokens: &UiTokens,
    text_key: &str,
    accent: [u8; 4],
    take_control: bool,
    max_width: f32,
) -> UiNode {
    let mut chip = UiNode::new("agent.workspace.preview.agent-chip", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            padding: UiSpacing::xy(8.0, 2.0),
            min_size: [0.0, 24.0],
            max_size: [max_width, 24.0],
            ..UiLayout::fit_content()
        })
        .with_style(UiStyle {
            fill: [accent[0], accent[1], accent[2], 34],
            border: accent,
            border_width: 1.0,
            radius: 6.0,
            ..UiStyle::transparent()
        })
        .with_accessibility_role(UiAccessibilityRole::Status)
        .with_accessibility_label_key(text_key)
        .with_child(
            UiNode::new(
                "agent.workspace.preview.agent-chip.label",
                UiNodeKind::Label,
            )
            .with_text_key(text_key)
            .with_text_style(UiTextStyle::button(tokens.text).with_size(12.0))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_tooltip_key(text_key)
            .with_layout(UiLayout {
                max_size: [
                    (max_width - if take_control { 120.0 } else { 24.0 }).max(50.0),
                    18.0,
                ],
                ..UiLayout::fit_content()
            }),
        );
    if take_control {
        chip = chip.with_child(
            UiNode::new("agent.workspace.preview.take-control", UiNodeKind::Button)
                .with_layout(UiLayout {
                    padding: UiSpacing::xy(6.0, 1.0),
                    min_size: [0.0, 18.0],
                    ..UiLayout::fit_content()
                })
                .with_text_key("agent_workspace.preview_take_control")
                .with_text_style(UiTextStyle::button(tokens.text).with_size(12.0))
                .with_tooltip_key("agent_workspace.preview_take_control")
                .with_accessibility_label_key("agent_workspace.preview_take_control")
                .with_accessibility_role(UiAccessibilityRole::Button)
                .focusable()
                .with_event(UiEventBinding::command(UiEventKind::Click, "agent.stop")),
        );
    }
    chip
}

fn evidence_image_node(
    tokens: &UiTokens,
    artifact: &EvidenceArtifact,
    id: &str,
    height: f32,
) -> UiNode {
    let mut image = UiNode::new(id, UiNodeKind::Image)
        .with_layout(UiLayout {
            width_mode: UiSizeMode::Fill,
            height_mode: UiSizeMode::Fixed,
            basis: [0.0, height],
            ..UiLayout::default()
        })
        .with_style(UiStyle {
            fill: tokens.surface,
            radius: 6.0,
            ..UiStyle::transparent()
        });
    raf_ui::components::set_thumbnail_image(
        &mut image,
        evidence_image_key(&artifact.uri),
        raf_ui::UiImageFit::Cover,
        6.0,
    );
    image
}

fn evidence_card(
    palette: StudioUiPalette,
    panel: &crate::panels::ai_chat::AgentPanel,
    artifact: &EvidenceArtifact,
    _index: usize,
) -> UiNode {
    let tokens = workspace_tokens(palette);
    let selected_index = panel
        .evidence_selected
        .iter()
        .position(|uri| uri == &artifact.uri);
    let selected = selected_index.is_some();
    let card_id = format!(
        "agent.workspace.evidence.card.{}",
        evidence_image_key(&artifact.uri).replace('.', "_")
    );
    let mut card = UiNode::new(&card_id, UiNodeKind::Button)
        .with_class("agent-evidence-card")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 5.0,
            padding: UiSpacing::same(7.0),
            width_mode: UiSizeMode::Fill,
            height_mode: UiSizeMode::Fixed,
            basis: [0.0, 188.0],
            grow: 1.0,
            overflow: UiOverflow::Clip,
            ..UiLayout::default()
        })
        .with_style(UiStyle {
            fill: if selected {
                tokens.surface_raised
            } else {
                tokens.surface_alt
            },
            border: if selected {
                tokens.accent_hot
            } else {
                tokens.border
            },
            border_width: if selected { 2.0 } else { 1.0 },
            radius: 8.0,
            ..UiStyle::transparent()
        })
        .focusable()
        .with_accessibility_role(UiAccessibilityRole::Button)
        .with_accessibility_label_key(artifact.kind.label_key())
        .with_event(UiEventBinding::command(
            UiEventKind::Click,
            format!("agent.evidence.select:{}", artifact.uri),
        ))
        .with_child(evidence_image_node(
            &tokens,
            artifact,
            &format!("{card_id}.image"),
            104.0,
        ));
    let title = UiNode::new(format!("{card_id}.label"), UiNodeKind::Label)
        .with_text_value(artifact.label.clone())
        .with_text_style(UiTextStyle::button(tokens.text))
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_layout(UiLayout {
            width_mode: UiSizeMode::Fill,
            ..UiLayout::fit_content()
        });
    card = card.with_child(title);
    if let Some(position) = selected_index {
        card = card.with_child(
            UiNode::new(format!("{card_id}.selected"), UiNodeKind::Label)
                .with_text_value(format!(
                    "{} {}",
                    position + 1,
                    t("agent_workspace.evidence_selected", panel.language)
                ))
                .with_text_style(UiTextStyle::button(tokens.accent_hot))
                .with_layout(UiLayout::fit_content()),
        );
    }
    if panel.evidence_pinned.as_deref() == Some(artifact.uri.as_str()) {
        card = card.with_child(
            UiNode::new(format!("{card_id}.pinned"), UiNodeKind::Label)
                .with_text_key("agent_workspace.evidence_pinned")
                .with_text_style(UiTextStyle::button(tokens.positive))
                .with_layout(UiLayout::fit_content()),
        );
    }
    card = card.with_child(
        UiNode::new(format!("{card_id}.kind"), UiNodeKind::Label)
            .with_text_value(format!(
                "{} · {}",
                t(artifact.kind.label_key(), panel.language),
                artifact.compare_lines.first().cloned().unwrap_or_default()
            ))
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout {
                width_mode: UiSizeMode::Fill,
                ..UiLayout::fit_content()
            }),
    );
    card.layout.basis[0] = 0.0;
    card
}

fn evidence_metadata(
    palette: StudioUiPalette,
    language: Language,
    artifact: &EvidenceArtifact,
) -> UiNode {
    let tokens = workspace_tokens(palette);
    let mut block = UiNode::new(
        format!(
            "agent.workspace.evidence.meta.{}",
            evidence_image_key(&artifact.uri)
        ),
        UiNodeKind::Panel,
    )
    .with_layout(UiLayout {
        flow: UiFlow::Column,
        gap: 2.0,
        ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
    });
    block = block.with_child(
        UiNode::new(
            format!(
                "agent.workspace.evidence.meta.label.{}",
                evidence_image_key(&artifact.uri)
            ),
            UiNodeKind::Label,
        )
        .with_text_value(artifact.label.clone())
        .with_text_style(UiTextStyle::button(tokens.text))
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)),
    );
    block = block.with_child(
        UiNode::new(
            format!(
                "agent.workspace.evidence.meta.kind.{}",
                evidence_image_key(&artifact.uri)
            ),
            UiNodeKind::Label,
        )
        .with_text_value(t(artifact.kind.label_key(), language))
        .with_text_style(UiTextStyle::body(tokens.accent_hot))
        .with_layout(UiLayout::fit_content()),
    );
    for (index, line) in artifact.compare_lines.iter().take(3).enumerate() {
        block = block.with_child(
            UiNode::new(
                format!(
                    "agent.workspace.evidence.meta.line.{}.{}",
                    evidence_image_key(&artifact.uri),
                    index
                ),
                UiNodeKind::Label,
            )
            .with_text_value(line.clone())
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)),
        );
    }
    block
}

fn evidence_detail_panel(
    palette: StudioUiPalette,
    panel: &crate::panels::ai_chat::AgentPanel,
    artifact: &EvidenceArtifact,
) -> UiNode {
    let tokens = workspace_tokens(palette);
    let key = evidence_image_key(&artifact.uri);
    let pinned = panel.evidence_pinned.as_deref() == Some(artifact.uri.as_str());
    let pin_label = if pinned {
        "agent_workspace.evidence_unpin"
    } else {
        "agent_workspace.evidence_pin"
    };
    UiNode::new(
        format!("agent.workspace.evidence.detail.{key}"),
        UiNodeKind::Panel,
    )
    .with_layout(UiLayout {
        flow: UiFlow::Column,
        gap: 6.0,
        padding: UiSpacing::same(8.0),
        ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
    })
    .with_style(UiStyle {
        fill: tokens.surface_alt,
        border: tokens.border,
        border_width: 1.0,
        radius: 8.0,
        ..UiStyle::transparent()
    })
    .with_child(
        UiNode::new(
            format!("agent.workspace.evidence.detail.title.{key}"),
            UiNodeKind::Label,
        )
        .with_text_key("agent_workspace.evidence_detail")
        .with_text_style(UiTextStyle::button(tokens.text_muted))
        .with_layout(UiLayout::fit_content()),
    )
    .with_child(evidence_image_node(
        &tokens,
        artifact,
        &format!("agent.workspace.evidence.detail.image.{key}"),
        300.0,
    ))
    .with_child(evidence_metadata(palette, panel.language, artifact))
    .with_child(
        UiNode::new(
            format!("agent.workspace.evidence.detail.summary.{key}"),
            UiNodeKind::Label,
        )
        .with_text_value(artifact.summary.clone())
        .with_text_style(UiTextStyle::body(tokens.text))
        .with_text_overflow(UiTextOverflow::Wrap)
        .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)),
    )
    .with_child(button(
        &format!("agent.workspace.evidence.detail.pin.{key}"),
        pin_label,
        &format!("agent.evidence.pin:{}", artifact.uri),
        &tokens,
    ))
}

fn evidence_compare_panel(
    palette: StudioUiPalette,
    panel: &crate::panels::ai_chat::AgentPanel,
    selected: &[&EvidenceArtifact],
) -> UiNode {
    let tokens = workspace_tokens(palette);
    let root = UiNode::new("agent.workspace.evidence.compare", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 6.0,
            padding: UiSpacing::same(8.0),
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_style(UiStyle {
            fill: tokens.surface_alt,
            border: tokens.accent_hot,
            border_width: 1.0,
            radius: 8.0,
            ..UiStyle::transparent()
        })
        .with_child(
            UiNode::new("agent.workspace.evidence.compare.title", UiNodeKind::Label)
                .with_text_key("agent_workspace.evidence_compare")
                .with_text_style(UiTextStyle::button(tokens.accent_hot))
                .with_layout(UiLayout::fit_content()),
        );
    let mut row = UiNode::new("agent.workspace.evidence.compare.row", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            gap: 8.0,
            align_items: UiAlign::Start,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        });
    for artifact in selected.iter().take(2) {
        let key = evidence_image_key(&artifact.uri);
        let mut column = UiNode::new(
            format!("agent.workspace.evidence.compare.column.{key}"),
            UiNodeKind::Panel,
        )
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            grow: 1.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(evidence_image_node(
            &tokens,
            artifact,
            &format!("agent.workspace.evidence.compare.image.{key}"),
            150.0,
        ))
        .with_child(evidence_metadata(palette, panel.language, artifact));
        column = column.with_child(
            UiNode::new(
                format!("agent.workspace.evidence.compare.summary.{key}"),
                UiNodeKind::Label,
            )
            .with_text_value(artifact.summary.clone())
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_text_overflow(UiTextOverflow::Wrap)
            .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)),
        );
        row = row.with_child(column);
    }
    root.with_child(row).with_child(
        UiNode::new("agent.workspace.evidence.compare.hint", UiNodeKind::Label)
            .with_text_key("agent_workspace.evidence_compare_hint")
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_text_overflow(UiTextOverflow::Wrap)
            .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)),
    )
}

pub(super) fn evidence_gallery(
    palette: StudioUiPalette,
    panel: &crate::panels::ai_chat::AgentPanel,
    _language: Language,
) -> UiNode {
    let tokens = workspace_tokens(palette);
    let artifacts = collect_evidence_artifacts(panel);
    let selected = panel
        .evidence_selected
        .iter()
        .filter_map(|uri| artifacts.iter().find(|artifact| &artifact.uri == uri))
        .collect::<Vec<_>>();
    let mut root =
        UiNode::new("agent.workspace.evidence.gallery", UiNodeKind::Panel).with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 8.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        });
    let mut header = UiNode::new(
        "agent.workspace.evidence.gallery.header",
        UiNodeKind::Toolbar,
    )
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 6.0,
        ..UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)
    })
    .with_child(
        UiNode::new("agent.workspace.evidence.gallery.title", UiNodeKind::Label)
            .with_text_key("agent_workspace.evidence_gallery")
            .with_text_style(UiTextStyle::panel_title(tokens.text))
            .with_layout(UiLayout {
                grow: 1.0,
                width_mode: UiSizeMode::Fill,
                ..UiLayout::fit_content()
            }),
    )
    .with_child(
        UiNode::new("agent.workspace.evidence.gallery.count", UiNodeKind::Label)
            .with_text_value(format!("{}", artifacts.len()))
            .with_text_style(UiTextStyle::button(tokens.text_muted))
            .with_layout(UiLayout::fit_content()),
    );
    if !panel.evidence_selected.is_empty() {
        header = header.with_child(button(
            "agent.workspace.evidence.clear",
            "agent_workspace.evidence_clear",
            "agent.evidence.clear",
            &tokens,
        ));
    }
    header = header.with_child(button(
        "agent.workspace.evidence.compare.toggle",
        "agent_workspace.evidence_compare",
        "agent.evidence.compare",
        &tokens,
    ));
    root = root.with_child(header);
    if artifacts.is_empty() {
        return root.with_child(
            label(
                "agent.workspace.evidence.empty",
                "agent_workspace.no_evidence",
                &tokens,
            )
            .with_text_overflow(UiTextOverflow::Wrap)
            .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)),
        );
    }
    if selected.len() == 2 && panel.evidence_compare {
        let pair: Vec<&EvidenceArtifact> = selected.iter().copied().take(2).collect();
        root = root.with_child(evidence_compare_panel(palette, panel, &pair));
    } else if let Some(first) = selected.first() {
        root = root.with_child(evidence_detail_panel(palette, panel, first));
    } else {
        root = root.with_child(
            label(
                "agent.workspace.evidence.select.hint",
                "agent_workspace.evidence_select_hint",
                &tokens,
            )
            .with_text_overflow(UiTextOverflow::Wrap)
            .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)),
        );
    }
    let mut scroll = UiNode::scroll_view(
        "agent.workspace.evidence.gallery.scroll",
        UiScrollAxis::Vertical,
    )
    .with_layout(UiLayout {
        flow: UiFlow::Column,
        gap: 8.0,
        grow: 1.0,
        ..UiLayout::fill(UiFlow::Column)
    });
    for (row, chunk) in artifacts.chunks(2).enumerate() {
        let mut line = UiNode::new(
            format!("agent.workspace.evidence.gallery.row.{row}"),
            UiNodeKind::Toolbar,
        )
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            gap: 8.0,
            align_items: UiAlign::Start,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        });
        for (column, artifact) in chunk.iter().enumerate() {
            line = line.with_child(evidence_card(palette, panel, artifact, row * 2 + column));
        }
        if chunk.len() == 1 {
            line = line.with_child(
                UiNode::new(
                    format!("agent.workspace.evidence.gallery.spacer.{row}"),
                    UiNodeKind::Panel,
                )
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fit_content()
                }),
            );
        }
        scroll = scroll.with_child(line);
    }
    root.with_child(scroll)
}
