use super::*;

use crate::ai::{AiProvider, AiProviderConfig};

#[test]
fn default_settings() {
    let s = EngineSettings::default();
    assert_eq!(s.theme, Theme::Dark);
    assert_eq!(s.language, Language::English);
    assert_eq!(s.render_execution_policy, RenderExecutionPolicy::Auto);
    assert_eq!(s.fps_limit, 60);
    assert!(s.scene_packet_reuse);
    assert_eq!(
        s.texture_quality,
        crate::project::TextureQualityMode::Adaptive
    );
    assert_eq!(s.agent_message_page_size, AGENT_MESSAGE_PAGE_SIZE_DEFAULT);
    assert!(s.agent_streaming_enabled);
    assert_eq!(s.agent_transition_style, AgentTransitionStyle::Soft);
    assert!(s.ai_persist_credentials);
    assert_eq!(
        s.agent_max_response_tokens,
        AGENT_MAX_RESPONSE_TOKENS_DEFAULT
    );
    assert!(!s.agent_tool_call_limit_enabled);
    assert_eq!(s.agent_max_tool_calls, AGENT_MAX_TOOL_CALLS_DEFAULT);
    assert!(!s.electronics_hardware_enabled);
    assert_eq!(crate::ai::AgentMode::default(), crate::ai::AgentMode::Active);
    assert_eq!(s.agent_mode, crate::ai::AgentMode::Active);
    assert!(!s.agent_response_limit_enabled);
    assert!(!s.agent_harness_advanced_open);
    assert!(!s.agent_turn_limit_enabled);
    assert!(!s.agent_result_budget_enabled);
    assert!(!s.agent_history_compaction_enabled);
    assert!(!s.agent_scene_budget_enabled);
    assert!(!s.agent_contract_char_limit_enabled);
    assert!(!s.agent_strict_evidence_gate);
    assert!(!s.agent_strict_visual_gate);
    assert!(!s.agent_strict_build_contract);
    assert!(!s.agent_repeated_call_guard);
    assert!(!s.agent_reduced_tool_pack);
    assert_eq!(s.agent_provider_retry_limit, AGENT_PROVIDER_RETRY_LIMIT_DEFAULT);
    assert_eq!(s.agent_request_timeout_seconds, AGENT_REQUEST_TIMEOUT_SECONDS_DEFAULT);
}

#[test]
fn legacy_settings_without_harness_fields_load_unlimited_defaults() {
    let raw = ron::to_string(&EngineSettings::default()).unwrap();
    let restored: EngineSettings = ron::from_str(&raw).unwrap();
    assert_eq!(restored.agent_mode, crate::ai::AgentMode::Active);
    assert!(!restored.agent_harness_advanced_open);
    assert!(!restored.agent_strict_evidence_gate);
    assert_eq!(restored.agent_provider_retry_limit, 0);
    assert_eq!(restored.agent_request_timeout_seconds, 1_800);
}

#[test]
fn harness_settings_normalize_to_supported_ranges() {
    let mut settings = EngineSettings::default();
    settings.agent_max_turns = 0;
    settings.agent_max_result_chars = 0;
    settings.agent_history_compaction_max_bytes = 0;
    settings.agent_history_compaction_max_messages = 0;
    settings.agent_max_scene_operations = 0;
    settings.agent_max_scene_entities = 0;
    settings.agent_max_contract_chars = 0;
    settings.agent_provider_retry_limit = u32::MAX;
    settings.agent_request_timeout_seconds = 0;
    settings.normalize_agent_harness_settings();
    assert_eq!(settings.agent_max_turns, AGENT_MAX_TURNS_MIN);
    assert_eq!(settings.agent_max_result_chars, AGENT_MAX_RESULT_CHARS_MIN);
    assert_eq!(settings.agent_history_compaction_max_bytes, AGENT_HISTORY_COMPACTION_MAX_BYTES_MIN);
    assert_eq!(settings.agent_history_compaction_max_messages, AGENT_HISTORY_COMPACTION_MAX_MESSAGES_MIN);
    assert_eq!(settings.agent_max_scene_operations, AGENT_MAX_SCENE_OPERATIONS_MIN);
    assert_eq!(settings.agent_max_scene_entities, AGENT_MAX_SCENE_ENTITIES_MIN);
    assert_eq!(settings.agent_max_contract_chars, AGENT_MAX_CONTRACT_CHARS_MIN);
    assert_eq!(settings.agent_provider_retry_limit, AGENT_PROVIDER_RETRY_LIMIT_MAX);
    assert_eq!(settings.agent_request_timeout_seconds, AGENT_REQUEST_TIMEOUT_SECONDS_MIN);
}

#[test]
fn round_trip_ron() {
    let mut settings = EngineSettings::default();
    settings.electronics_hardware_enabled = true;
    let serialized =
        ron::ser::to_string_pretty(&settings, ron::ser::PrettyConfig::default()).unwrap();
    let deserialized: EngineSettings = ron::from_str(&serialized).unwrap();
    assert_eq!(deserialized.theme, settings.theme);
    assert_eq!(deserialized.language, settings.language);
    assert!(deserialized.electronics_hardware_enabled);
}

#[test]
fn external_studio_defaults_are_opt_in_and_configuration_round_trips() {
    let mut settings = EngineSettings::default();
    assert!(!settings.external_asset_studio.enabled);
    assert!(settings.external_asset_studio.repository_url.is_empty());
    settings.external_asset_studio.enabled = true;
    settings.external_asset_studio.directory = "D:/Tools/Studio".into();
    settings.external_asset_studio.entry_point = "cli/asset-worker.js".into();
    let raw = ron::to_string(&settings).unwrap();
    let restored: EngineSettings = ron::from_str(&raw).unwrap();
    assert_eq!(
        restored.external_asset_studio,
        settings.external_asset_studio
    );
}

#[test]
fn save_and_load_preserve_provider_credentials_when_enabled() {
    let directory =
        std::env::temp_dir().join(format!("aurarafi-settings-test-{}", uuid::Uuid::new_v4()));
    let mut settings = EngineSettings::default();
    let provider = settings
        .ai_providers
        .iter_mut()
        .find(|provider| provider.provider == AiProvider::OpenRouter)
        .expect("OpenRouter provider");
    provider.model = "test-model".to_string();
    provider.api_key = "test-secret".to_string();

    settings.save(&directory).expect("save settings");
    let loaded = EngineSettings::load(&directory);
    let loaded_provider = loaded
        .ai_providers
        .iter()
        .find(|provider| provider.provider == AiProvider::OpenRouter)
        .expect("loaded OpenRouter provider");
    assert_eq!(loaded_provider.model, "test-model");
    assert_eq!(loaded_provider.api_key, "test-secret");

    settings.ai_persist_credentials = false;
    settings
        .save(&directory)
        .expect("save settings without key");
    let redacted = EngineSettings::load(&directory);
    let redacted_provider = redacted
        .ai_providers
        .iter()
        .find(|provider| provider.provider == AiProvider::OpenRouter)
        .expect("redacted OpenRouter provider");
    assert_eq!(redacted_provider.model, "test-model");
    assert!(redacted_provider.api_key.is_empty());
    assert!(!redacted.ai_persist_credentials);

    std::fs::remove_dir_all(&directory).expect("remove temporary settings");
}

#[test]
fn load_normalizes_legacy_ai_provider_configuration() {
    let mut settings = EngineSettings::default();
    settings.default_ai_provider = AiProvider::Claude;
    settings
        .ai_providers
        .push(AiProviderConfig::for_provider(AiProvider::Claude));
    settings.normalize_ai_providers();

    assert_eq!(settings.default_ai_provider, AiProvider::OpenRouter);
    assert!(settings
        .ai_providers
        .iter()
        .all(|config| config.provider.is_editor_supported()));
}

#[test]
fn load_normalizes_removed_viewport_render_modes() {
    for legacy_mode in [ViewportRenderMode::Wireframe, ViewportRenderMode::Preview] {
        let directory = std::env::temp_dir().join(format!(
            "aurarafi-viewport-mode-test-{}",
            uuid::Uuid::new_v4()
        ));
        let mut settings = EngineSettings::default();
        settings.viewport_render_mode = legacy_mode;

        settings.save(&directory).expect("save legacy settings");
        let loaded = EngineSettings::load(&directory);

        assert_eq!(loaded.viewport_render_mode, ViewportRenderMode::Solid);
        std::fs::remove_dir_all(&directory).expect("remove temporary settings");
    }
}
