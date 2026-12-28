//! Provider and model picker for the Agent surface.

use raf_core::ai::AiProvider;
use raf_core::config::EngineSettings;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAccessibilityRole, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiIcon,
    UiIconId, UiIconSize, UiJustify, UiLayout, UiNode, UiNodeKind, UiOverflow, UiRect,
    UiScrollAxis, UiSelect, UiSelectOption, UiSizeMode, UiSpacing, UiStyle, UiSurfaceMaterial,
    UiTextOverflow, UiTextStyle,
};

use crate::panels::ai_chat::AgentPanel;

use super::layout::{selector_widths_with_variant, AgentSurfaceVariant, REVIEW_CHIP_WIDTH};

const MODEL_SEARCH_HEIGHT: f32 = 46.0;
const MODEL_FOOTER_HEIGHT: f32 = 46.0;
const MODEL_SECTION_HEIGHT: f32 = 26.0;
const MODEL_ROW_HEIGHT: f32 = 36.0;
const MODEL_EMPTY_HEIGHT: f32 = 44.0;

fn provider_needs_setup(
    settings: &EngineSettings,
    provider: AiProvider,
    active_plan: bool,
) -> bool {
    let Some(config) = settings
        .ai_providers
        .iter()
        .find(|config| config.provider == provider)
    else {
        return true;
    };
    if config.model.trim().is_empty() {
        return true;
    }
    if active_plan {
        return false;
    }
    raf_ai::provider_catalog::key_required(provider) && config.api_key.trim().is_empty()
}

fn pretty_model_name(item: &crate::panels::ai_model_options::ModelItem) -> String {
    let raw = item.label.trim();
    if !raw.is_empty() && raw != item.id {
        return raw.to_string();
    }
    prettify_model_id(&item.id)
}

fn prettify_model_id(id: &str) -> String {
    let slug = id.rsplit('/').next().unwrap_or(id);
    let mut words = Vec::new();
    for part in slug.split(|c| c == '-' || c == '_').filter(|part| !part.is_empty()) {
        let lower = part.to_ascii_lowercase();
        let word = match lower.as_str() {
            "gpt" => "GPT".to_string(),
            "glm" => "GLM".to_string(),
            "ai" => "AI".to_string(),
            "openai" => "OpenAI".to_string(),
            "deepseek" => "DeepSeek".to_string(),
            "minimax" => "MiniMax".to_string(),
            "opencode" => "OpenCode".to_string(),
            "openrouter" => "OpenRouter".to_string(),
            "claude" => "Claude".to_string(),
            "gemini" => "Gemini".to_string(),
            "qwen" => "Qwen".to_string(),
            "llama" => "Llama".to_string(),
            "grok" => "Grok".to_string(),
            "kimi" => "Kimi".to_string(),
            "mistral" | "mistralai" => "Mistral".to_string(),
            "moonshotai" => "Moonshot".to_string(),
            "xai" => "xAI".to_string(),
            other => {
                let chars = other.chars().collect::<Vec<_>>();
                if chars.first().is_some_and(|c| c.is_ascii_digit()) {
                    other.to_string()
                } else if chars.first() == Some(&'v')
                    && chars.get(1).is_some_and(|c| c.is_ascii_digit())
                {
                    format!("V{}", chars[1..].iter().collect::<String>())
                } else {
                    let mut chars = chars.into_iter();
                    match chars.next() {
                        Some(first) => {
                            format!("{}{}", first.to_ascii_uppercase(), chars.collect::<String>())
                        }
                        None => String::new(),
                    }
                }
            }
        };
        words.push(word);
    }
    if words.is_empty() {
        id.to_string()
    } else {
        words.join(" ")
    }
}

fn model_section_header(
    tokens: &raf_render::api_graphic_basic::ui_surface::UiTokens,
    id: String,
    text: Option<&str>,
    text_key: Option<&str>,
    row_width: f32,
) -> UiNode {
    let mut node = UiNode::new(id, UiNodeKind::Label)
        .with_class("agent-model-section")
        .with_layout(UiLayout {
            padding: UiSpacing {
                left: 10.0,
                right: 4.0,
                top: 4.0,
                bottom: 2.0,
            },
            ..UiLayout::fixed(row_width, MODEL_SECTION_HEIGHT)
        })
        .with_text_style(UiTextStyle::button(tokens.text_muted).with_size(11.5))
        .with_text_overflow(UiTextOverflow::Ellipsis);
    if let Some(key) = text_key {
        node = node.with_text_key(key);
    }
    if let Some(value) = text {
        node = node.with_text_value(value.to_string());
    }
    node
}

fn model_icon_button(
    tokens: &raf_render::api_graphic_basic::ui_surface::UiTokens,
    id: &str,
    icon: UiIconId,
    tooltip_key: &str,
    command: &str,
) -> UiNode {
    UiNode::new(id, UiNodeKind::Button)
        .with_class("agent-icon-button")
        .with_layout(UiLayout::fixed(30.0, 30.0))
        .with_icon(
            UiIcon::new(icon)
                .with_size(UiIconSize::Small)
                .with_tint(tokens.text_muted),
        )
        .with_tooltip_key(tooltip_key)
        .with_accessibility_label_key(tooltip_key)
        .with_accessibility_role(UiAccessibilityRole::Button)
        .focusable()
        .with_event(UiEventBinding::command(UiEventKind::Click, command))
}

#[allow(clippy::too_many_arguments)]
fn model_menu_row(
    tokens: &raf_render::api_graphic_basic::ui_surface::UiTokens,
    provider: AiProvider,
    provider_name: &str,
    item: &crate::panels::ai_model_options::ModelItem,
    row_width: f32,
    show_provider: bool,
) -> UiNode {
    let provider_id = crate::settings_surface::provider_id(provider);
    let row_id = format!("agent.model.option.{provider_id}.{}", item.value);
    let selected = item.selected;
    let mut row = UiNode::new(row_id.clone(), UiNodeKind::Button)
        .with_class(if selected {
            "agent-model-row agent-model-row-selected"
        } else {
            "agent-model-row"
        })
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 8.0,
            padding: UiSpacing {
                left: 10.0,
                right: 24.0,
                top: 0.0,
                bottom: 0.0,
            },
            ..UiLayout::fixed(row_width, MODEL_ROW_HEIGHT)
        })
        .with_accessibility_role(UiAccessibilityRole::Option)
        .with_accessibility_selected(selected)
        .disabled(!item.available)
        .focusable();
    if item.available {
        row = row.with_tooltip_value(item.id.clone());
    } else {
        row = row.with_tooltip_key("ai_models.not_available");
    }
    let glyph_tint = if selected {
        tokens.text
    } else {
        tokens.text_muted
    };
    let vision_key = match item.vision {
        raf_ai::model_capabilities::VisionSupport::Supported => "ai_models.vision_supported",
        raf_ai::model_capabilities::VisionSupport::Unsupported => "ai_models.vision_unsupported",
        raf_ai::model_capabilities::VisionSupport::Unknown => "ai_models.vision_unknown",
    };
    row = row.with_child(
        UiNode::new(format!("{row_id}.glyph"), UiNodeKind::Label)
            .with_icon(
                UiIcon::new(UiIconId::Agent)
                    .with_size(UiIconSize::Small)
                    .with_tint(glyph_tint),
            )
            .with_text_value("")
            .with_tooltip_key(vision_key)
            .with_layout(UiLayout::fixed(14.0, 14.0)),
    );
    let name_max = if show_provider {
        (row_width - 256.0).max(64.0)
    } else {
        (row_width - 114.0).max(64.0)
    };
    row = row.with_child(
        UiNode::new(format!("{row_id}.name"), UiNodeKind::Label)
            .with_text_value(pretty_model_name(item))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_text_style(
                UiTextStyle::button(if item.available {
                    tokens.text
                } else {
                    tokens.text_muted
                })
                .with_size(13.0),
            )
            .with_layout(UiLayout {
                max_size: [name_max, 18.0],
                ..UiLayout::fit_content()
            }),
    );
    if show_provider {
        row = row
            .with_child(
                UiNode::new(format!("{row_id}.dot"), UiNodeKind::Label)
                    .with_text_value("·")
                    .with_text_style(UiTextStyle::body(tokens.text_muted).with_size(12.0))
                    .with_layout(UiLayout::fit_content()),
            )
            .with_child(
                UiNode::new(format!("{row_id}.provider"), UiNodeKind::Label)
                    .with_text_value(provider_name.to_string())
                    .with_text_overflow(UiTextOverflow::Ellipsis)
                    .with_text_style(UiTextStyle::body(tokens.text_muted).with_size(12.0))
                    .with_layout(UiLayout {
                        max_size: [120.0, 18.0],
                        ..UiLayout::fit_content()
                    }),
            );
    }
    row = row.with_child(
        UiNode::new(format!("{row_id}.spacer"), UiNodeKind::Panel)
            .with_layout(UiLayout {
                grow: 1.0,
                width_mode: UiSizeMode::Fill,
                ..UiLayout::fit_content()
            })
            .with_style(UiStyle::transparent()),
    );
    let pin_key = if item.pinned {
        "ai_models.unpin"
    } else {
        "ai_models.pin"
    };
    row.with_child(
        UiNode::new(
            format!("agent.model.pin.{provider_id}.{}", item.value),
            UiNodeKind::Button,
        )
        .with_class("agent-model-pin")
        .with_layout(UiLayout::fixed(42.0, 26.0))
        .with_text_key(pin_key)
        .with_text_style(
            UiTextStyle::button(if item.pinned {
                tokens.accent_hot
            } else {
                tokens.text_muted
            })
            .with_size(11.0),
        )
        .with_accessibility_role(UiAccessibilityRole::Checkbox)
        .with_accessibility_checked(item.pinned)
        .focusable()
        .with_event(UiEventBinding::command(
            UiEventKind::Click,
            format!("agent.model.provider.pin:{provider_id}:{}", item.value),
        )),
    )
    .with_event(UiEventBinding::command(
        UiEventKind::Click,
        format!("agent.model.provider.select:{provider_id}:{}", item.value),
    ))
    .with_event(UiEventBinding {
        event: UiEventKind::Click,
        action: raf_render::api_graphic_basic::ui_surface::UiAction::SetSelectOpen {
            id: "agent.model.trigger".to_string(),
            open: false,
        },
    })
}

pub(super) fn build_model_menu(
    palette: StudioUiPalette,
    panel: &AgentPanel,
    settings: &EngineSettings,
    width: f32,
    max_height: f32,
    variant: AgentSurfaceVariant,
) -> UiNode {
    let tokens = crate::agent_workspace_surface::workspace_tokens(palette);
    let preferred = panel
        .effective_provider(settings)
        .map(|config| config.provider)
        .unwrap_or(settings.default_ai_provider);
    let mut providers = settings
        .ai_providers
        .iter()
        .filter(|config| config.enabled)
        .collect::<Vec<_>>();
    providers.sort_by_key(|config| config.provider != preferred);
    if providers.is_empty() {
        if let Some(config) = settings
            .ai_providers
            .iter()
            .find(|config| config.provider == preferred)
        {
            providers.push(config);
        }
    }
    let query = panel.model_query.trim();
    let filter = query.to_lowercase();
    let groups = providers
        .iter()
        .map(|config| {
            let (state, mut items) =
                crate::panels::ai_model_options::collect_items(settings, config.provider, "");
            if !filter.is_empty() {
                items.retain(|item| {
                    item.id.to_lowercase().contains(&filter)
                        || item.label.to_lowercase().contains(&filter)
                        || pretty_model_name(item).to_lowercase().contains(&filter)
                });
            }
            (config.provider, state, items)
        })
        .collect::<Vec<_>>();
    let active_plan = settings.agent_openai_use_plan && preferred == AiProvider::OpenAI;
    let (_, mode_width) = selector_widths_with_variant(width, variant);
    let right_reserved = if variant == AgentSurfaceVariant::Dock && width >= 560.0 {
        50.0 + REVIEW_CHIP_WIDTH + 8.0
    } else {
        50.0
    };
    let menu_width = (width - right_reserved - mode_width - 12.0).clamp(280.0, 400.0);
    let row_width = (menu_width - 14.0).max(120.0);

    let mut rows: Vec<(UiNode, f32)> = Vec::new();
    let mut has_body = false;
    if provider_needs_setup(settings, preferred, active_plan) {
        let notice_id = "agent.model.configure-provider";
        rows.push((
            UiNode::new(notice_id, UiNodeKind::Button)
                .with_class("agent-model-notice")
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    align_items: UiAlign::Center,
                    gap: 8.0,
                    padding: UiSpacing::xy(10.0, 6.0),
                    ..UiLayout::fixed(row_width, 34.0)
                })
                .with_accessibility_role(UiAccessibilityRole::Button)
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "agent.model.configure-provider",
                ))
                .with_child(
                    UiNode::new(format!("{notice_id}.icon"), UiNodeKind::Label)
                        .with_icon(
                            UiIcon::new(UiIconId::Warning)
                                .with_size(UiIconSize::Small)
                                .with_tint(tokens.warning),
                        )
                        .with_text_value("")
                        .with_layout(UiLayout::fixed(14.0, 14.0)),
                )
                .with_child(
                    UiNode::new(format!("{notice_id}.label"), UiNodeKind::Label)
                        .with_text_key("agent.model.configure_provider")
                        .with_text_style(UiTextStyle::button(tokens.warning).with_size(12.5))
                        .with_text_overflow(UiTextOverflow::Ellipsis)
                        .with_layout(UiLayout {
                            grow: 1.0,
                            width_mode: UiSizeMode::Fill,
                            ..UiLayout::fit_content()
                        }),
                ),
            34.0,
        ));
    }

    let mut favorites = Vec::new();
    for (provider, _state, items) in &groups {
        let provider_name = provider.localized_name(settings.language);
        for item in items.iter().filter(|item| item.pinned) {
            favorites.push(model_menu_row(
                &tokens,
                *provider,
                &provider_name,
                item,
                row_width,
                true,
            ));
        }
    }
    if !favorites.is_empty() {
        rows.push((
            model_section_header(
                &tokens,
                "agent.model.section.favorites".into(),
                None,
                Some("ai_models.pinned"),
                row_width,
            ),
            MODEL_SECTION_HEIGHT,
        ));
        for row in favorites {
            rows.push((row, MODEL_ROW_HEIGHT));
            has_body = true;
        }
    }

    let mut recent_keys: Vec<(String, String)> = Vec::new();
    if panel.recent_models.is_empty() {
        // A fresh session still treats the current model as the latest pick,
        // so the Recent section explains which model is active right now.
        for (provider, _state, items) in &groups {
            let provider_id = crate::settings_surface::provider_id(*provider);
            for item in items.iter().filter(|item| item.selected) {
                recent_keys.push((provider_id.to_string(), item.value.clone()));
            }
        }
    } else {
        for key in &panel.recent_models {
            if let Some((provider_id, value)) = key.split_once(':') {
                recent_keys.push((provider_id.to_string(), value.to_string()));
            }
        }
    }
    let mut recent_rows = Vec::new();
    for (provider_id, value) in &recent_keys {
        for (provider, _state, items) in &groups {
            if crate::settings_surface::provider_id(*provider) != provider_id.as_str() {
                continue;
            }
            if let Some(item) = items.iter().find(|item| &item.value == value) {
                let provider_name = provider.localized_name(settings.language);
                recent_rows.push(model_menu_row(
                    &tokens,
                    *provider,
                    &provider_name,
                    item,
                    row_width,
                    true,
                ));
            }
        }
    }
    if !recent_rows.is_empty() {
        rows.push((
            model_section_header(
                &tokens,
                "agent.model.section.recent".into(),
                None,
                Some("ai_models.recent"),
                row_width,
            ),
            MODEL_SECTION_HEIGHT,
        ));
        for row in recent_rows {
            rows.push((row, MODEL_ROW_HEIGHT));
            has_body = true;
        }
    }

    for (provider, state, items) in &groups {
        let provider_id = crate::settings_surface::provider_id(*provider);
        if items.is_empty() && !query.is_empty() {
            continue;
        }
        let provider_name = provider.localized_name(settings.language);
        rows.push((
            model_section_header(
                &tokens,
                format!("agent.model.section.{provider_id}"),
                Some(provider_name.as_str()),
                None,
                row_width,
            ),
            MODEL_SECTION_HEIGHT,
        ));
        has_body = true;
        if items.is_empty() {
            let status =
                crate::panels::ai_model_options::model_status_text(state, settings.language);
            let empty = if status.is_empty() {
                raf_core::i18n::t("ai_models.empty", settings.language)
            } else {
                status
            };
            rows.push((
                UiNode::new(
                    format!("agent.model.provider.{provider_id}.empty"),
                    UiNodeKind::Label,
                )
                .with_layout(UiLayout {
                    padding: UiSpacing::xy(10.0, 6.0),
                    ..UiLayout::fixed(row_width, 36.0)
                })
                .with_text_value(empty)
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_text_style(UiTextStyle::body(tokens.text_muted).with_size(12.0)),
                36.0,
            ));
            continue;
        }
        for item in items {
            rows.push((
                model_menu_row(&tokens, *provider, &provider_name, item, row_width, false),
                MODEL_ROW_HEIGHT,
            ));
        }
    }
    if !has_body {
        rows.push((
            UiNode::new("agent.model.empty", UiNodeKind::Label)
                .with_layout(UiLayout {
                    padding: UiSpacing::xy(10.0, 8.0),
                    ..UiLayout::fixed(row_width, MODEL_EMPTY_HEIGHT)
                })
                .with_text_key("agent.model.no_results")
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_text_style(UiTextStyle::body(tokens.text_muted).with_size(12.0)),
            MODEL_EMPTY_HEIGHT,
        ));
    }

    let mut search_row = UiNode::new("agent.model.search-row", UiNodeKind::Toolbar).with_layout(
        UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            padding: UiSpacing::xy(10.0, 6.0),
            width_mode: UiSizeMode::Fill,
            height_mode: UiSizeMode::Fixed,
            basis: [0.0, MODEL_SEARCH_HEIGHT],
            ..UiLayout::default()
        },
    );
    search_row = search_row.with_child(
        UiNode::text_input(
            "agent.model.query",
            raf_render::api_graphic_basic::ui_surface::UiTextInput {
                value_key: "agent.model.query".to_string(),
                placeholder_key: Some("agent.model.search".to_string()),
                max_length: 64,
                multiline: false,
                password: false,
                submit_command: None,
            },
        )
        .with_class("agent-model-search")
        .focusable()
        .with_layout(UiLayout {
            grow: 1.0,
            width_mode: UiSizeMode::Fill,
            height_mode: UiSizeMode::Fixed,
            basis: [0.0, 32.0],
            padding: UiSpacing::xy(10.0, 6.0),
            overflow: UiOverflow::Clip,
            ..UiLayout::default()
        })
        .with_text_style(UiTextStyle::body(tokens.text).with_size(12.5)),
    );
    if preferred.is_editor_supported() {
        search_row = search_row.with_child(model_icon_button(
            &tokens,
            "agent.model.refresh",
            UiIconId::Refresh,
            "agent.account.refresh_models",
            "agent.catalog.refresh",
        ));
    }
    if !active_plan {
        search_row = search_row.with_child(model_icon_button(
            &tokens,
            "agent.model.custom",
            UiIconId::Add,
            "ai_models.custom",
            "agent.model.custom.toggle",
        ));
    }

    let error_extra = if panel.new_model_error.is_some() {
        22.0
    } else {
        0.0
    };
    let custom_height = 98.0 + error_extra;
    let custom_form = (panel.add_model_open && !active_plan).then(|| {
        let mut form =
            UiNode::new("agent.model.custom.form", UiNodeKind::Panel).with_layout(UiLayout {
                flow: UiFlow::Column,
                gap: 6.0,
                padding: UiSpacing::xy(10.0, 2.0),
                width_mode: UiSizeMode::Fill,
                height_mode: UiSizeMode::Fixed,
                basis: [0.0, custom_height],
                overflow: UiOverflow::Clip,
                ..UiLayout::default()
            });
        form = form.with_child(model_text_input(
            "agent.new-model.id",
            "ai_models.custom",
            panel.new_model_id.clone(),
        ));
        form = form.with_child(
            UiNode::new("agent.model.confirm", UiNodeKind::Button)
                .with_class("agent-button")
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    align_items: UiAlign::Center,
                    justify_content: UiJustify::Center,
                    padding: UiSpacing::xy(10.0, 5.0),
                    ..UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)
                })
                .with_text_key("app.agent_add_model_confirm")
                .with_text_style(UiTextStyle::button(tokens.text))
                .with_accessibility_role(UiAccessibilityRole::Button)
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "agent.model.confirm",
                )),
        );
        if let Some(error) = panel.new_model_error.as_deref() {
            form = form.with_child(
                UiNode::new("agent.model.error", UiNodeKind::Label)
                    .with_layout(UiLayout::fixed(0.0, 18.0).with_width_mode(UiSizeMode::Fill))
                    .with_text_value(error.to_string())
                    .with_text_style(UiTextStyle::button(tokens.danger).with_size(12.0))
                    .with_text_overflow(UiTextOverflow::Ellipsis),
            );
        }
        form
    });

    let separator_height = 1.0;
    let footer_block = MODEL_FOOTER_HEIGHT + separator_height;
    let custom_block = custom_form.as_ref().map_or(0.0, |_| custom_height);
    let list_padding = 4.0;
    let list_gap = 1.0;
    let content_height = rows.iter().map(|(_, height)| *height).sum::<f32>()
        + list_gap * rows.len().saturating_sub(1) as f32
        + list_padding;
    let available_scroll = (max_height - MODEL_SEARCH_HEIGHT - custom_block - footer_block)
        .max(64.0);
    let viewport_height = content_height.min(available_scroll).max(48.0);
    let menu_height = MODEL_SEARCH_HEIGHT + custom_block + viewport_height + footer_block;
    let mut scroll = UiNode::scroll_view("agent.model.scroll", UiScrollAxis::Vertical)
        .with_class("agent-menu-scroll")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: list_gap,
            padding: UiSpacing {
                left: 10.0,
                right: 4.0,
                top: 2.0,
                bottom: 2.0,
            },
            overflow: UiOverflow::ScrollY,
            width_mode: UiSizeMode::Fill,
            height_mode: UiSizeMode::Fixed,
            basis: [0.0, viewport_height],
            ..UiLayout::default()
        });
    for (row, _) in rows {
        scroll = scroll.with_child(row);
    }

    let mut footer =
        UiNode::new("agent.model.reasoning", UiNodeKind::Toolbar).with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 4.0,
            padding: UiSpacing::xy(10.0, 7.0),
            width_mode: UiSizeMode::Fill,
            height_mode: UiSizeMode::Fixed,
            basis: [0.0, MODEL_FOOTER_HEIGHT],
            ..UiLayout::default()
        });
    for (value, key) in [
        ("low", "settings.reasoning.low"),
        ("medium", "settings.reasoning.medium"),
        ("high", "settings.reasoning.high"),
        ("max", "settings.reasoning.max"),
    ] {
        let active = settings.agent_reasoning_effort == value;
        footer = footer.with_child(
            UiNode::new(
                format!("agent.model.tier.{value}"),
                UiNodeKind::Button,
            )
            .with_class(if active {
                "agent-model-tier agent-model-tier-selected"
            } else {
                "agent-model-tier"
            })
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                justify_content: UiJustify::Center,
                grow: 1.0,
                width_mode: UiSizeMode::Fill,
                height_mode: UiSizeMode::Fixed,
                basis: [0.0, 30.0],
                ..UiLayout::default()
            })
            .with_accessibility_role(UiAccessibilityRole::Button)
            .with_accessibility_selected(active)
            .focusable()
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                format!("agent.reasoning.set:{value}"),
            ))
            .with_child(
                UiNode::new(
                    format!("agent.model.tier.{value}.label"),
                    UiNodeKind::Label,
                )
                .with_text_key(key)
                .with_text_style(
                    UiTextStyle::button(if active {
                        tokens.text
                    } else {
                        tokens.text_muted
                    })
                    .with_size(12.0),
                )
                .with_layout(UiLayout::fit_content()),
            ),
        );
    }

    let trigger_right = width - right_reserved - mode_width - 6.0;
    let x = (trigger_right - menu_width).max(8.0);
    let mut menu_layout = UiLayout::absolute(UiRect::new(x, 48.0, menu_width, menu_height));
    menu_layout.flow = UiFlow::Column;
    menu_layout.overflow = UiOverflow::Clip;
    let mut menu = UiNode::new("agent.model.menu", UiNodeKind::Menu)
        .with_class("agent-model-menu")
        .with_material(UiSurfaceMaterial::TranslucentRaised)
        .with_layout(menu_layout.with_z_index(30))
        .with_accessibility_role(UiAccessibilityRole::Menu)
        .with_child(search_row);
    if let Some(form) = custom_form {
        menu = menu.with_child(form);
    }
    menu = menu.with_child(scroll).with_child(
        UiNode::new("agent.model.footer.separator", UiNodeKind::Panel)
            .with_layout(UiLayout {
                width_mode: UiSizeMode::Fill,
                height_mode: UiSizeMode::Fixed,
                basis: [0.0, separator_height],
                ..UiLayout::default()
            })
            .with_style(UiStyle {
                fill: tokens.border,
                ..UiStyle::transparent()
            }),
    );
    menu.with_child(footer)
}

pub(super) fn model_text_input(id: &str, label_key: &str, value: String) -> UiNode {
    UiNode::new(format!("{id}.field"), UiNodeKind::Panel)
        .with_class("agent-form-field")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new(format!("{id}.label"), UiNodeKind::Label)
                .with_text_key(label_key)
                .with_layout(UiLayout::fit_content()),
        )
        .with_child(
            UiNode::text_input(
                id,
                raf_render::api_graphic_basic::ui_surface::UiTextInput {
                    value_key: id.to_string(),
                    placeholder_key: None,
                    max_length: 256,
                    multiline: false,
                    password: false,
                    submit_command: None,
                },
            )
            .with_class("agent-form-input")
            .focusable()
            .with_layout(UiLayout {
                padding: UiSpacing::xy(9.0, 7.0),
                ..UiLayout::fixed(0.0, 32.0).with_width_mode(UiSizeMode::Fill)
            })
            .with_text_value(value),
        )
}

pub(super) fn model_selector_button(
    id: &str,
    value: &str,
    tooltip: &str,
    open: bool,
    width: f32,
) -> UiNode {
    let options = vec![UiSelectOption::new(
        crate::panels::ai_chat::MODEL_SENTINEL,
        crate::panels::ai_chat::MODEL_SENTINEL,
    )];
    agent_select_trigger(
        id,
        "agent.model",
        options,
        0,
        value,
        tooltip,
        open,
        width,
        "agent.model.menu",
        None,
    )
}

pub(super) fn agent_select_trigger(
    id: &str,
    value_key: &str,
    options: Vec<UiSelectOption>,
    selected_index: usize,
    value: &str,
    tooltip: &str,
    open: bool,
    width: f32,
    popup_id: &str,
    extra_class: Option<&str>,
) -> UiNode {
    let mut select = UiSelect::new(value_key, options, selected_index).with_popup_id(popup_id);
    select.open = open;
    let node = UiNode::select(id, select).with_class("agent-selector");
    let node = if let Some(extra_class) = extra_class {
        node.with_class(extra_class)
    } else {
        node
    };
    node.with_layout(UiLayout {
        flow: UiFlow::Row,
        gap: 4.0,
        padding: UiSpacing::xy(8.0, 5.0),
        width_mode: UiSizeMode::Fixed,
        height_mode: UiSizeMode::Fixed,
        basis: [width, 32.0],
        ..UiLayout::default()
    })
    .with_text_value(value.to_string())
    .with_text_overflow(UiTextOverflow::Ellipsis)
    .with_icon(UiIcon::new(UiIconId::ChevronDown).with_size(UiIconSize::Small))
    .with_tooltip_value(tooltip.to_string())
    .with_accessibility_role(UiAccessibilityRole::Combobox)
    .with_accessibility_expanded(open)
    .focusable()
}
