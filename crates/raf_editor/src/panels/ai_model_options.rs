//! Shared model picker content for the Settings provider card and the
//! Agent panel menu.
//!
//! One data model, one row anatomy. The provider card is the single source of
//! truth for the active model (`AiProviderConfig.model`), pinned favorites
//! live on that card, and the fetched or curated catalogs feed suggestions.

use raf_ai::model_capabilities::{vision_scope, vision_support_for, VisionSupport};
use raf_core::ai::AiProvider;
use raf_core::config::EngineSettings;
use raf_core::{i18n, Language};
use raf_ui::geometry::UiSpacing;
use raf_ui::layout::{UiAlign, UiFlow, UiLayout, UiSizeMode};
use raf_ui::node::{UiAccessibilityRole, UiNode, UiNodeKind};
use raf_ui::text::{UiTextOverflow, UiTextStyle};
use raf_ui::{UiAction, UiEventBinding, UiEventKind};
/// One selectable model entry in a picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelItem {
    /// Ordered value sent to the action channel (`account:{slug}` selects an
    /// OpenAI plan model, raw ids select card models).
    pub value: String,
    /// Raw id used for pinning and deduplication.
    pub id: String,
    /// Human label; the raw id when no friendlier name exists.
    pub label: String,
    /// Part of the provider card favorites.
    pub pinned: bool,
    /// Currently active model on the card.
    pub selected: bool,
    /// Manually typed id that no longer appears in any catalog lane.
    pub custom: bool,
    pub available: bool,
    pub vision: VisionSupport,
}

/// Summary states rendered as headers or status lines in a picker popup.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PickerCatalog {
    pub loading: bool,
    pub error: Option<String>,
    pub fetched: usize,
    pub interleaved_curated: usize,
    pub plan: usize,
    pub authoritative: bool,
}

pub struct ModelRowPaint {
    pub text: [u8; 4],
    pub muted: [u8; 4],
    pub accent_hot: [u8; 4],
}

pub struct ModelRowActions {
    /// Retained node id prefix for rows and pin toggles; hosts rely on it for
    /// the outside-click dismissal contract.
    pub node_prefix: String,
    /// `UiAction::SetSelect` key for row activation when no command prefix is
    /// configured.
    pub select_key: String,
    /// Optional command prefix for row activation. When present the ordered
    /// value is appended and the row emits a command instead of a select, so a
    /// provider card can keep its own model target.
    pub select_command_prefix: Option<String>,
    /// Command prefix for the pin toggle; the ordered value is appended.
    pub pin_command_prefix: String,
    /// When present, activation also emits a `SetSelectOpen(open=false)` for
    /// this popup id so the menu closes immediately after selection.
    pub close_select_id: Option<String>,
}

/// The OpenAI plan owns the card model when the account toggle is on.
fn plan_owns_model(settings: &EngineSettings, provider: AiProvider) -> bool {
    provider == AiProvider::OpenAI && settings.agent_openai_use_plan
}

/// Builds the ordered, filtered picker items for one provider card.
///
/// Lanes: active model, pinned favorites, the merged fetched/curated catalog,
/// and the OpenAI account plan lane when it applies. The plan lane keeps the
/// account source separated by an `account:` value prefix, matching the
/// runtime adapter contract.
pub fn collect_items(
    settings: &EngineSettings,
    provider: AiProvider,
    query: &str,
) -> (PickerCatalog, Vec<ModelItem>) {
    let Some(config) = settings
        .ai_providers
        .iter()
        .find(|config| config.provider == provider)
    else {
        return (PickerCatalog::default(), Vec::new());
    };
    let account = if plan_owns_model(settings, provider) {
        raf_ai::chatgpt_auth::snapshot().unwrap_or_default()
    } else {
        raf_ai::chatgpt_auth::AuthView::default()
    };
    collect_from(
        config,
        plan_owns_model(settings, provider),
        &account,
        &raf_ai::provider_catalog::snapshot_for(provider, &config.base_url, &config.api_key),
        query,
    )
}

/// Account and API models can have different capabilities even with the same id.
fn collect_from(
    config: &raf_core::ai::AiProviderConfig,
    plan_owned: bool,
    account: &raf_ai::chatgpt_auth::AuthView,
    catalog: &raf_ai::provider_catalog::Catalog,
    query: &str,
) -> (PickerCatalog, Vec<ModelItem>) {
    let active = config.model.trim();
    let vision = |model: &str| {
        let (endpoint, transport) = if plan_owned {
            ("https://api.openai.com/v1", "account-responses")
        } else {
            (config.base_url.as_str(), "chat-completions")
        };
        let scope = vision_scope(config.provider.display_name(), endpoint, transport, model);
        vision_support_for(&scope, model)
    };
    let filter = query.trim().to_lowercase();
    let matches = |id: &str, label: &str| {
        filter.is_empty()
            || id.to_lowercase().contains(&filter)
            || label.to_lowercase().contains(&filter)
    };
    let mut items = Vec::new();
    if plan_owned {
        let connected = account.accounts.iter().any(|a| a.active && a.connected);
        let models = if connected {
            account.models.as_slice()
        } else {
            &[]
        };
        for model in models {
            if !matches(&model.slug, &model.label) {
                continue;
            }
            items.push(ModelItem {
                value: format!("account:{}", model.slug),
                id: model.slug.clone(),
                vision: vision(&model.slug),
                label: model.label.clone(),
                pinned: config.pinned_models.contains(&model.slug),
                selected: model.slug == active,
                custom: false,
                available: true,
            });
        }
        if !active.is_empty() && !models.iter().any(|m| m.slug == active) && matches(active, active)
        {
            items.push(ModelItem {
                value: format!("account:{active}"),
                id: active.into(),
                vision: vision(active),
                label: active.into(),
                pinned: false,
                selected: true,
                custom: true,
                available: false,
            });
        }
        return (
            PickerCatalog {
                loading: account.busy,
                plan: models.len(),
                error: if !connected {
                    Some("catalog_needs_account".into())
                } else if account.message.is_some() {
                    Some("catalog_unavailable".into())
                } else {
                    None
                },
                authoritative: connected && !account.busy && account.message.is_none(),
                ..PickerCatalog::default()
            },
            items,
        );
    }
    let suggestions: Vec<String> = if catalog.fetched {
        catalog.models.clone()
    } else {
        raf_ai::curated_models::curated(config.provider)
            .iter()
            .map(|id| (*id).into())
            .collect()
    };
    let available = |id: &str| {
        raf_ai::provider_catalog::suggested_model(config.provider, id)
            && (!catalog.fetched || suggestions.iter().any(|known| known == id))
    };
    let mut add = |id: &str, pinned: bool, custom: bool| {
        if matches(id, id) && !items.iter().any(|m: &ModelItem| m.id == id) {
            items.push(ModelItem {
                value: id.into(),
                id: id.into(),
                vision: vision(id),
                label: id.into(),
                pinned,
                selected: id == active,
                custom,
                available: available(id),
            });
        }
    };
    if !active.is_empty() && !suggestions.iter().any(|id| id == active) {
        add(
            active,
            config.pinned_models.iter().any(|id| id == active),
            true,
        );
    }
    for id in &config.pinned_models {
        add(id, true, false);
    }
    for id in &suggestions {
        add(id, false, false);
    }
    (
        PickerCatalog {
            loading: catalog.loading,
            error: catalog.error.clone(),
            fetched: if catalog.fetched {
                suggestions.len()
            } else {
                0
            },
            interleaved_curated: if catalog.fetched {
                0
            } else {
                suggestions.len()
            },
            authoritative: catalog.fetched,
            plan: 0,
        },
        items,
    )
}

/// Ordered values must match the current credential lane, including favorites.
pub fn selection_allowed(settings: &EngineSettings, provider: AiProvider, value: &str) -> bool {
    collect_items(settings, provider, "")
        .1
        .iter()
        .any(|item| item.value == value && item.available)
}

/// Compact header row used inside model pickers.
pub fn model_header_row(paint: &ModelRowPaint, key: &str, language: Language) -> UiNode {
    model_lane_header_row(paint, format!("model-picker.header.{key}"), key, language)
}

/// Scoped lane header for a picker that shows more than one provider group.
pub fn model_lane_header_row(
    paint: &ModelRowPaint,
    id: impl Into<String>,
    key: &str,
    language: Language,
) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_layout(
            UiLayout::fixed(0.0, 24.0)
                .with_width_mode(UiSizeMode::Fill)
                .padding_xy(10.0, 4.0),
        )
        .with_text_value(i18n::t(key, language))
        .with_text_style(UiTextStyle::button(paint.muted))
}

/// The provider and model the Agent actually starts with. Returns `None` when
/// the preferred provider is disabled or has no model, which lets settings
/// surfaces show an explicit unset state instead of a misleading name.
pub fn agent_model_label(settings: &EngineSettings) -> Option<String> {
    let config = settings
        .ai_providers
        .iter()
        .find(|config| config.provider == settings.default_ai_provider)?;
    if !config.enabled {
        return None;
    }
    let model = config.model.trim();
    if model.is_empty() {
        return None;
    }
    Some(format!(
        "{} · {}",
        config.provider.localized_name(settings.language),
        model
    ))
}

/// Compact "Provider · Model" label shared by hosts that need one row instead
/// of two separate selectors.
pub fn provider_model_label(settings: &EngineSettings, provider: AiProvider) -> String {
    let name = provider.localized_name(settings.language);
    settings
        .ai_providers
        .iter()
        .find(|config| config.provider == provider)
        .map(|config| config.model.trim())
        .filter(|model| !model.is_empty())
        .map(|model| format!("{name} · {model}"))
        .unwrap_or_else(|| name.to_string())
}

/// Applies a picker value to one provider. Account values keep the OpenAI plan
/// contract; card values stay inside their provider. When `activate` is true
/// the selected provider also becomes the Agent's preferred provider.
pub fn apply_model_selection(
    settings: &mut EngineSettings,
    provider: AiProvider,
    value: &str,
    activate: bool,
) -> bool {
    let (account_value, model_id) = match value.strip_prefix("account:") {
        Some(slug) => (true, slug.trim()),
        None => (false, value.strip_prefix("catalog:").unwrap_or(value).trim()),
    };
    if model_id.is_empty() || model_id.len() > 160 {
        return false;
    }
    let target = if account_value {
        AiProvider::OpenAI
    } else {
        provider
    };
    if account_value {
        let available = raf_ai::chatgpt_auth::snapshot()
            .is_some_and(|view| view.models.iter().any(|model| model.slug == model_id));
        if !available {
            return false;
        }
    } else if !selection_allowed(settings, target, model_id) {
        return false;
    }
    let provider_switched = activate && settings.default_ai_provider != target;
    let Some(config) = settings
        .ai_providers
        .iter_mut()
        .find(|config| config.provider == target)
    else {
        return false;
    };
    let model_changed = config.model.trim() != model_id;
    if model_changed {
        config.model = model_id.to_string();
    }
    if account_value {
        settings.agent_openai_use_plan = true;
    }
    if provider_switched {
        settings.default_ai_provider = target;
    }
    if model_changed || provider_switched {
        settings.agent_vision_enabled = false;
        settings.agent_reasoning_effort.clear();
    }
    model_changed || provider_switched
}

/// Toggles one provider's pinned model from a picker row.
pub fn apply_model_pin(settings: &mut EngineSettings, provider: AiProvider, value: &str) -> bool {
    let model_id = value
        .strip_prefix("account:")
        .map(str::to_string)
        .or_else(|| value.strip_prefix("catalog:").map(str::to_string))
        .unwrap_or_else(|| value.trim().to_string());
    if model_id.is_empty() || model_id.len() > 160 {
        return false;
    }
    let Some(config) = settings
        .ai_providers
        .iter_mut()
        .find(|config| config.provider == provider)
    else {
        return false;
    };
    if !pin_allowed(config) {
        return false;
    }
    if let Some(position) = config
        .pinned_models
        .iter()
        .position(|pinned| pinned == &model_id)
    {
        config.pinned_models.remove(position);
        true
    } else if !config.pinned_models.contains(&model_id) {
        config.pinned_models.push(model_id);
        true
    } else {
        false
    }
}

/// Status line for the catalog lane (loading state or a translated recovery
/// hint). Empty when there is nothing to say.
pub fn model_status_text(state: &PickerCatalog, language: Language) -> String {
    if state.loading {
        return i18n::t("ai_models.loading", language);
    }
    if let Some(error) = &state.error {
        if error == "catalog_needs_key" {
            return i18n::t("ai_models.needs_key", language);
        }
        if error == "catalog_needs_account" {
            return i18n::t("ai_models.needs_account", language);
        }
        return i18n::t("ai_models.unavailable", language);
    }
    i18n::t(
        if state.authoritative {
            "ai_models.live"
        } else {
            "ai_models.discovery"
        },
        language,
    )
}

/// Builds one option row for both hosts. The host-specific classes flow in so
/// the settings card and the agent menu keep their surface styling without a
/// second content model.
#[allow(clippy::too_many_arguments)]
pub fn model_option_row(
    item: &ModelItem,
    paint: &ModelRowPaint,
    actions: &ModelRowActions,
    row_class: &str,
) -> UiNode {
    let row_id = format!("{}option.{}", actions.node_prefix, item.value);
    let mut row = UiNode::new(row_id, UiNodeKind::Button)
        .with_class(if item.selected {
            format!("{row_class} {row_class}-selected")
        } else {
            row_class.to_string()
        })
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            padding: UiSpacing::xy(10.0, 8.0),
            ..UiLayout::fixed(0.0, 34.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_text_value(item.label.clone())
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_text_style(UiTextStyle::button(paint.text))
        .with_accessibility_role(UiAccessibilityRole::Option)
        .with_accessibility_selected(item.selected)
        .disabled(!item.available)
        .focusable();
    if !item.available {
        row = row.with_tooltip_key("ai_models.not_available");
    }
    if item.available && item.label != item.id {
        row = row.with_tooltip_value(item.id.clone());
    }
    row = row.with_child(vision_badge(item, paint));
    if let Some(prefix) = &actions.select_command_prefix {
        row = row.with_event(UiEventBinding::command(
            UiEventKind::Click,
            format!("{prefix}{}", item.value),
        ));
    } else {
        row = row.with_event(UiEventBinding {
            event: UiEventKind::Click,
            action: UiAction::SetSelect {
                key: actions.select_key.clone(),
                value: item.value.clone(),
                index: 0,
            },
        });
    }
    if let Some(close) = &actions.close_select_id {
        row = row.with_event(UiEventBinding {
            event: UiEventKind::Click,
            action: UiAction::SetSelectOpen {
                id: close.clone(),
                open: false,
            },
        });
    }
    row.with_child(pin_toggle(paint, actions, item))
}

fn vision_badge(item: &ModelItem, paint: &ModelRowPaint) -> UiNode {
    let (text, tooltip, color) = match item.vision {
        VisionSupport::Supported => ("V", "ai_models.vision_supported", paint.accent_hot),
        VisionSupport::Unsupported => ("T", "ai_models.vision_unsupported", paint.muted),
        VisionSupport::Unknown => ("?", "ai_models.vision_unknown", paint.muted),
    };
    UiNode::new(
        format!("model-picker.vision.{}", item.value),
        UiNodeKind::Label,
    )
    .with_text_value(text)
    .with_text_style(UiTextStyle::button(color))
    .with_tooltip_key(tooltip)
    .with_layout(UiLayout {
        padding: UiSpacing::xy(6.0, 2.0),
        ..UiLayout::fit_content()
    })
    .with_style(raf_ui::UiStyle {
        radius: 4.0,
        ..raf_ui::UiStyle::transparent()
    })
}

fn pin_toggle(paint: &ModelRowPaint, actions: &ModelRowActions, item: &ModelItem) -> UiNode {
    let pin_command = format!("{}{}", actions.pin_command_prefix, item.value);
    let (label_key, color) = if item.pinned {
        ("ai_models.unpin", paint.accent_hot)
    } else {
        ("ai_models.pin", paint.muted)
    };
    UiNode::new(
        format!("{}pin.{}", actions.node_prefix, item.value),
        UiNodeKind::Button,
    )
    .with_class("model-pin-toggle")
    .with_layout(UiLayout::fixed(46.0, 24.0).padding_xy(4.0, 0.0))
    .with_text_key(label_key)
    .with_text_style(UiTextStyle::button(color))
    .with_accessibility_role(UiAccessibilityRole::Checkbox)
    .with_accessibility_checked(item.pinned)
    .focusable()
    .with_event(UiEventBinding::command(UiEventKind::Click, pin_command))
}

/// True when the pinned list still has room under the bounded local budget,
/// so runaway pinned lists can never bloat settings files forever.
pub fn pin_allowed(config: &raf_core::ai::AiProviderConfig) -> bool {
    config.pinned_models.len() < 32
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_redesign_plan_does_not_mix_api_favorites_or_suggestions() {
        let mut config = raf_core::ai::AiProviderConfig::for_provider(AiProvider::OpenAI);
        config.model = "gpt-4o".into();
        config.pinned_models = vec!["gpt-4o".into(), "gpt-6-luna".into()];
        let account = raf_ai::chatgpt_auth::AuthView {
            accounts: vec![raf_ai::chatgpt_auth::AccountView {
                label: "Fixture".into(),
                active: true,
                connected: true,
            }],
            models: vec![raf_ai::chatgpt_auth::ModelView {
                slug: "gpt-6-luna".into(),
                label: "Luna".into(),
            }],
            ..Default::default()
        };
        let mut catalog = raf_ai::provider_catalog::Catalog::default();
        catalog.models = vec!["api-only".into()];
        catalog.fetched = true;
        let (_, items) = collect_from(&config, true, &account, &catalog, "");
        assert_eq!(
            items
                .iter()
                .filter(|m| m.available)
                .map(|m| m.value.as_str())
                .collect::<Vec<_>>(),
            vec!["account:gpt-6-luna"]
        );
        assert!(items
            .iter()
            .any(|m| m.selected && !m.available && m.id == "gpt-4o"));
        assert!(
            collect_from(&config, true, &Default::default(), &catalog, "")
                .1
                .iter()
                .all(|m| !m.available)
        );
    }
    #[test]
    fn provider_redesign_successful_empty_catalog_never_restores_curated_entries() {
        let config = raf_core::ai::AiProviderConfig::for_provider(AiProvider::OpenRouter);
        let mut catalog = raf_ai::provider_catalog::Catalog::default();
        catalog.fetched = true;
        assert!(
            collect_from(&config, false, &Default::default(), &catalog, "")
                .1
                .is_empty()
        );
        assert!(
            collect_from(&config, false, &Default::default(), &Default::default(), "")
                .1
                .len()
                > 0
        );
    }
    #[test]
    fn provider_redesign_filter_preserves_source_and_one_selected_model() {
        let mut config = raf_core::ai::AiProviderConfig::for_provider(AiProvider::OpenAI);
        config.model = "gpt-6.1-sol".into();
        let mut catalog = raf_ai::provider_catalog::Catalog::default();
        catalog.models = vec!["gpt-6.1-sol".into(), "gpt-6-luna".into()];
        catalog.fetched = true;
        let (status, items) = collect_from(&config, false, &Default::default(), &catalog, "SOL");
        assert!(status.authoritative && status.interleaved_curated == 0);
        assert_eq!(items.len(), 1);
        assert!(items[0].selected && items[0].available);
    }
}
