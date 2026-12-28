//! Settings intent adapters for the native workbench.
//!
//! These functions translate retained RafUI settings intents into the
//! persisted EngineSettings model. They are kept outside the workbench
//! lifecycle coordinator so editor composition does not own settings policy.

use raf_core::ai::AiProvider;
use raf_core::config::{
    AgentTransitionStyle, EngineSettings, Language, PilotPermission, Theme,
};

pub(crate) fn apply_settings_toggle(settings: &mut EngineSettings, key: &str, value: bool) -> bool {
    match key {
        "settings.simple_mode" => settings.simple_mode = value,
        "settings.prefers_reduced_motion" => settings.prefers_reduced_motion = value,
        "settings.high_contrast" => settings.high_contrast = value,
        "settings.native_accessibility_enabled" => settings.native_accessibility_enabled = value,
        "settings.reduce_transparency" => settings.reduce_transparency = value,
        "settings.show_fps_counter" => settings.show_fps_counter = value,
        "settings.auto_ui_scale" | "settings.auto-ui-scale" => settings.auto_ui_scale = value,
        "settings.vsync" => settings.vsync = value,
        "settings.multithreading" => settings.multithreading = value,
        "settings.scene_packet_reuse" | "settings.scene-packet-reuse" => {
            settings.scene_packet_reuse = value
        }
        "settings.grid_visible" | "settings.show_grid" => settings.grid_visible = value,
        "settings.snap_to_grid" => settings.snap_to_grid = value,
        "settings.inspector_live_transform_updates" => {
            settings.inspector_live_transform_updates = value
        }
        "settings.command_console_enabled" => settings.command_console_enabled = value,
        "settings.ai_persist_credentials" => settings.ai_persist_credentials = value,
        "settings.agent_openai_use_plan" => {
            if settings.agent_openai_use_plan != value {
                settings.agent_reasoning_effort.clear();
            }
            settings.agent_openai_use_plan = value;
            if value {
                settings.default_ai_provider = AiProvider::OpenAI;
                if let Some(config) = settings
                    .ai_providers
                    .iter_mut()
                    .find(|p| p.provider == AiProvider::OpenAI)
                {
                    config.enabled = true;
                }
            }
        }
        "settings.agent_response_limit_enabled" => settings.agent_response_limit_enabled = value,
        "settings.agent_show_reasoning" => settings.agent_show_reasoning = value,
        "settings.agent_vision_enabled" => settings.agent_vision_enabled = value,
        "settings.external_studio.enabled" => settings.external_asset_studio.enabled = value,
        "settings.show_agent_cursors" => settings.show_agent_cursors = value,
        "settings.pilot_camera_follow" => settings.pilot_camera_follow = value,
        "settings.pilot_review_broad" => settings.pilot_review_broad = value,
        "settings.pilot_studio_review_pauses" => {
            settings.pilot_studio_review_pauses = value
        }
        "settings.hierarchy_show_icons" => settings.hierarchy_show_icons = value,
        "settings.hierarchy_show_script_links" => settings.hierarchy_show_script_links = value,
        "settings.hierarchy_show_script_indicators" => {
            settings.hierarchy_show_script_indicators = value
        }
        "settings.hierarchy_show_visibility" => settings.hierarchy_show_visibility = value,
        "settings.hierarchy_show_locked" => settings.hierarchy_show_locked = value,
        "settings.hierarchy_show_hidden" => settings.hierarchy_show_hidden = value,
        "settings.hierarchy_auto_reveal_selection" => {
            settings.hierarchy_auto_reveal_selection = value
        }
        "settings.hierarchy_expand_on_select" => settings.hierarchy_expand_on_select = value,
        "settings.hierarchy_animations" => settings.hierarchy_animations = value,
        "settings.electronics_show_status" => settings.electronics_show_status = value,
        "settings.electronics_pcb_3d_enabled" => settings.electronics_pcb_3d_enabled = value,
        "settings.show_viewport_labels" => settings.show_viewport_labels = value,
        "settings.solid_show_surface_edges" => settings.solid_show_surface_edges = value,
        "settings.solid_xray_mode" => settings.solid_xray_mode = value,
        "settings.solid_face_tonality" => settings.solid_face_tonality = value,
        "settings.invert_mouse_x" => settings.invert_mouse_x = value,
        "settings.invert_mouse_y" => settings.invert_mouse_y = value,
        "settings.uniform_scale_by_default" => settings.uniform_scale_by_default = value,
        "settings.multi_select_gizmo_enabled" => settings.multi_select_gizmo_enabled = value,
        "settings.invert_ws" => settings.invert_ws = value,
        "settings.focus_lock_enabled" => settings.focus_lock_enabled = value,
        "settings.responsive_layout" => settings.responsive_layout = value,
        "settings.headless" => settings.headless = value,
        "settings.script_runtime_enabled" => settings.script_runtime_enabled = value,
        "settings.runtime.hot_reload" => settings.runtime.hot_reload = value,
        "settings.runtime.diagnostics" => settings.runtime.diagnostics = value,
        "settings.particle_preview.enabled" => settings.particle_preview.enabled = value,
        "settings.particle_preview.paused" => settings.particle_preview.paused = value,
        "settings.particle_preview.frozen" => settings.particle_preview.frozen = value,
        "settings.particle_preview.stopped" => settings.particle_preview.stopped = value,
        "settings.script_hot_reload" => settings.script_hot_reload = value,
        "settings.agent_streaming_enabled" => settings.agent_streaming_enabled = value,
        "settings.agent_tool_call_limit_enabled" => settings.agent_tool_call_limit_enabled = value,
        "settings.agent_harness_advanced_open" => settings.agent_harness_advanced_open = value,
        "settings.agent_turn_limit_enabled" => settings.agent_turn_limit_enabled = value,
        "settings.agent_result_budget_enabled" => settings.agent_result_budget_enabled = value,
        "settings.agent_history_compaction_enabled" => {
            settings.agent_history_compaction_enabled = value
        }
        "settings.agent_scene_budget_enabled" => settings.agent_scene_budget_enabled = value,
        "settings.agent_contract_char_limit_enabled" => {
            settings.agent_contract_char_limit_enabled = value
        }
        "settings.agent_strict_evidence_gate" => settings.agent_strict_evidence_gate = value,
        "settings.agent_strict_visual_gate" => settings.agent_strict_visual_gate = value,
        "settings.agent_strict_build_contract" => settings.agent_strict_build_contract = value,
        "settings.agent_repeated_call_guard" => settings.agent_repeated_call_guard = value,
        "settings.agent_reduced_tool_pack" => settings.agent_reduced_tool_pack = value,
        "settings.theme.dark" if value => settings.theme = raf_core::config::Theme::Dark,
        "settings.theme.light" if value => settings.theme = raf_core::config::Theme::Light,
        "settings.theme.system" if value => settings.theme = raf_core::config::Theme::System,
        "settings.language.english" if value => {
            settings.language = raf_core::config::Language::English
        }
        "settings.language.spanish" if value => {
            settings.language = raf_core::config::Language::Spanish
        }
        "settings.quality.potato" if value => {
            settings.render_quality = raf_core::config::RenderQuality::Potato;
        }
        "settings.quality.low" if value => {
            settings.render_quality = raf_core::config::RenderQuality::Low;
        }
        "settings.quality.medium" if value => {
            settings.render_quality = raf_core::config::RenderQuality::Medium;
        }
        "settings.quality.high" if value => {
            settings.render_quality = raf_core::config::RenderQuality::High;
        }
        "settings.render_execution_policy.auto" if value => {
            settings.render_execution_policy = raf_core::config::RenderExecutionPolicy::Auto
        }
        "settings.render_execution_policy.cpu_only" if value => {
            settings.render_execution_policy = raf_core::config::RenderExecutionPolicy::CpuOnly
        }
        "settings.render_execution_policy.gpu_preferred" if value => {
            settings.render_execution_policy = raf_core::config::RenderExecutionPolicy::GpuPreferred
        }
        "settings.units.metric" if value => {
            settings.display_unit = raf_core::units::DisplayUnit::Metric
        }
        "settings.units.imperial" if value => {
            settings.display_unit = raf_core::units::DisplayUnit::Imperial
        }
        "settings.units.game" if value => {
            settings.display_unit = raf_core::units::DisplayUnit::Game
        }
        "settings.viewport_render_mode.solid" if value => {
            settings.viewport_render_mode = raf_core::config::ViewportRenderMode::Solid
        }
        "settings.script_language.rhai" if value => {
            settings.default_script_language = raf_core::config::ScriptLanguage::Rhai
        }
        "settings.script_language.cpp" if value => {
            settings.default_script_language = raf_core::config::ScriptLanguage::Cpp
        }
        "settings.script_language.nodes" if value => {
            settings.default_script_language = raf_core::config::ScriptLanguage::Nodes
        }
        "settings.agent_mode.inspect" if value => {
            settings.agent_mode = raf_core::ai::AgentMode::Inspect
        }
        "settings.agent_mode.passive" | "settings.agent_mode.plan" if value => {
            settings.agent_mode = raf_core::ai::AgentMode::Plan
        }
        "settings.agent_mode.active" => {
            settings.agent_mode = if value {
                raf_core::ai::AgentMode::Active
            } else {
                raf_core::ai::AgentMode::Plan
            }
        }
        "settings.platform.desktop" if value => {
            settings.target_platform = raf_core::config::TargetPlatform::Desktop
        }
        "settings.platform.mobile" if value => {
            settings.target_platform = raf_core::config::TargetPlatform::Mobile
        }
        "settings.platform.web" if value => {
            settings.target_platform = raf_core::config::TargetPlatform::Web
        }
        "settings.platform.cloud" if value => {
            settings.target_platform = raf_core::config::TargetPlatform::Cloud
        }
        "settings.platform.console" if value => {
            settings.target_platform = raf_core::config::TargetPlatform::Console
        }
        "settings.fps_unlimited" => {
            settings.fps_limit = if value { 0 } else { 60 };
        }
        key if key.starts_with("settings.ai_provider.") && key.split('.').count() == 3 => {
            let Some(provider) = ai_provider_from_key(key) else {
                return false;
            };
            let Some(config) = settings
                .ai_providers
                .iter_mut()
                .find(|config| config.provider == provider)
            else {
                return false;
            };
            config.enabled = value;
        }
        _ => return false,
    }
    true
}

pub(crate) fn apply_settings_command(settings: &mut EngineSettings, key: &str) -> bool {
    match key {
        "settings.theme.dark"
        | "settings.theme.light"
        | "settings.theme.system"
        | "settings.language.english"
        | "settings.language.spanish"
        | "settings.units.metric"
        | "settings.units.imperial"
        | "settings.units.game" => apply_settings_toggle(settings, key, true),
        "settings.texture-quality.efficient" => {
            settings.texture_quality = raf_core::project::TextureQualityMode::Efficient;
            true
        }
        "settings.texture-quality.adaptive" => {
            settings.texture_quality = raf_core::project::TextureQualityMode::Adaptive;
            true
        }
        "settings.texture-quality.detailed" => {
            settings.texture_quality = raf_core::project::TextureQualityMode::Detailed;
            true
        }
        "settings.agent_mode.inspect" => {
            settings.agent_mode = raf_core::ai::AgentMode::Inspect;
            true
        }
        "settings.agent_mode.passive" | "settings.agent_mode.plan" => {
            settings.agent_mode = raf_core::ai::AgentMode::Plan;
            true
        }
        "settings.agent_mode.active" => {
            settings.agent_mode = raf_core::ai::AgentMode::Active;
            true
        }
        key if key.starts_with("settings.ai_provider.default.") => {
            let Some(provider) =
                ai_provider_from_id(key.trim_start_matches("settings.ai_provider.default."))
            else {
                return false;
            };
            if settings.default_ai_provider != provider {
                settings.agent_vision_enabled = false;
                settings.agent_reasoning_effort.clear();
            }
            settings.default_ai_provider = provider;
            true
        }
        key if key.starts_with("settings.ai_provider.model.select:") => {
            // Ordered value lanes: `account:` selects an OpenAI plan slug,
            // anything else writes the named provider card model directly.
            let Some(rest) = key.strip_prefix("settings.ai_provider.model.select:") else {
                return false;
            };
            // The command shape is `select:{provider_id}:{model_id}`; the raw
            // model id is everything after the provider id.
            let Some((provider_id, value)) = rest.split_once(':') else {
                return false;
            };
            let provider = if value.starts_with("account:") {
                AiProvider::OpenAI
            } else {
                ai_provider_from_id(provider_id).unwrap_or(settings.default_ai_provider)
            };
            let model_id = value.trim_start_matches("account:").trim();
            if model_id.is_empty() || model_id.len() > 160 {
                return false;
            }
            if provider == AiProvider::OpenAI && value.starts_with("account:") {
                if !raf_ai::chatgpt_auth::snapshot()
                    .is_some_and(|view| view.models.iter().any(|model| model.slug == model_id))
                {
                    return false;
                }
                if let Some(config) = settings
                    .ai_providers
                    .iter_mut()
                    .find(|config| config.provider == AiProvider::OpenAI)
                {
                    if config.model.trim() != model_id {
                        settings.agent_vision_enabled = false;
                        settings.agent_reasoning_effort.clear();
                    }
                    config.model = model_id.to_string();
                }
                settings.agent_openai_use_plan = true;
                settings.default_ai_provider = AiProvider::OpenAI;
                return true;
            }
            let known =
                crate::panels::ai_model_options::selection_allowed(settings, provider, model_id);
            if !known {
                // Custom ids typed in the advanced field remain the direct
                // escape hatch; picker rows only activate known ids.
                return false;
            }
            let Some(config) = settings
                .ai_providers
                .iter_mut()
                .find(|config| config.provider == provider)
            else {
                return false;
            };
            if config.model.trim() != model_id {
                settings.agent_vision_enabled = false;
                settings.agent_reasoning_effort.clear();
                config.model = model_id.to_string();
            }
            // Choosing a model is the clearest signal of which provider the
            // user wants the Agent to start with. Keep the preference in sync
            // so the Hub, header and AI settings all report the same source.
            if settings.default_ai_provider != provider {
                settings.agent_vision_enabled = false;
                settings.agent_reasoning_effort.clear();
                settings.default_ai_provider = provider;
            }
            true
        }
        key if key.starts_with("settings.ai_provider.model.pin:") => {
            let Some(rest) = key.strip_prefix("settings.ai_provider.model.pin:") else {
                return false;
            };
            let Some((provider_id, value)) = rest.split_once(':') else {
                return false;
            };
            let Some(provider) = ai_provider_from_id(provider_id) else {
                return false;
            };
            crate::panels::ai_model_options::apply_model_pin(settings, provider, value)
        }
        key if key.starts_with("settings.ai_model.pin:") => {
            let rest = key.trim_start_matches("settings.ai_model.pin:");
            let model_id = rest
                .trim_start_matches("account:")
                .trim_start_matches("catalog:")
                .trim();
            if model_id.is_empty() || model_id.len() > 160 {
                return false;
            }
            let Some(config) = settings
                .ai_providers
                .iter_mut()
                .find(|config| config.provider == settings.default_ai_provider)
            else {
                return false;
            };
            if let Some(position) = config
                .pinned_models
                .iter()
                .position(|pinned| pinned == model_id)
            {
                config.pinned_models.remove(position);
            } else if config.pinned_models.len() < 32 {
                config.pinned_models.push(model_id.to_string());
            } else {
                return false;
            }
            true
        }
        key if key.starts_with("settings.ai_provider.refresh_catalog.") => {
            let Some(provider) = ai_provider_from_id(
                key.trim_start_matches("settings.ai_provider.refresh_catalog."),
            ) else {
                return false;
            };
            if provider == AiProvider::OpenAI && settings.agent_openai_use_plan {
                return raf_ai::chatgpt_auth::begin_model_refresh().is_ok();
            }
            let Some(config) = settings
                .ai_providers
                .iter_mut()
                .find(|config| config.provider == provider)
            else {
                return false;
            };
            let base_url = match provider {
                AiProvider::OpenRouter | AiProvider::OpenAI | AiProvider::CommandCode => {
                    config.base_url.clone()
                }
                _ => String::new(),
            };
            raf_ai::provider_catalog::refresh(provider, &base_url, &config.api_key);
            true
        }
        _ => return false,
    }
}

pub(crate) fn apply_settings_reset(settings: &mut EngineSettings, key: &str) -> bool {
    let defaults = EngineSettings::default();
    match key {
        "settings.rafui_quality" => settings.rafui_quality = defaults.rafui_quality,
        "settings.theme" => settings.theme = defaults.theme,
        "settings.font_size" => settings.font_size = defaults.font_size,
        "settings.auto-ui-scale" => settings.auto_ui_scale = defaults.auto_ui_scale,
        "settings.ui_scale" => settings.ui_scale = defaults.ui_scale,
        "settings.theme-experimental" => settings.theme_experimental = defaults.theme_experimental,
        "settings.native-accessibility" => {
            settings.native_accessibility_enabled = defaults.native_accessibility_enabled
        }
        "settings.prefers-reduced-motion" => {
            settings.prefers_reduced_motion = defaults.prefers_reduced_motion
        }
        "settings.high-contrast" => settings.high_contrast = defaults.high_contrast,
        "settings.reduce-transparency" => {
            settings.reduce_transparency = defaults.reduce_transparency
        }
        "settings.language" => settings.language = defaults.language,
        "settings.agent-transition" => {
            settings.agent_transition_style = defaults.agent_transition_style
        }
        "settings.simple-mode" => settings.simple_mode = defaults.simple_mode,
        "settings.show-agent-cursors" => settings.show_agent_cursors = defaults.show_agent_cursors,
        "settings.pilot-camera-follow" => settings.pilot_camera_follow = defaults.pilot_camera_follow,
        "settings.pilot-review-broad" => settings.pilot_review_broad = defaults.pilot_review_broad,
        "settings.pilot-studio-review-pauses" => {
            settings.pilot_studio_review_pauses = defaults.pilot_studio_review_pauses
        }
        "settings.pilot-permission" => settings.pilot_permission = defaults.pilot_permission,
        _ => return false,
    }
    true
}

pub(crate) fn apply_settings_select(settings: &mut EngineSettings, key: &str, value: &str) -> bool {
    match key {
        "settings.theme" => {
            settings.theme = match value {
                "dark" => Theme::Dark,
                "light" => Theme::Light,
                "system" => Theme::System,
                _ => return false,
            }
        }
        "settings.pilot_permission" => {
            settings.pilot_permission = match value {
                "strict" => PilotPermission::Strict,
                "balanced" => PilotPermission::Balanced,
                "open" => PilotPermission::Open,
                "unrestricted" => PilotPermission::Unrestricted,
                _ => return false,
            }
        }
        "settings.language" => {
            settings.language = match value {
                "english" => Language::English,
                "spanish" => Language::Spanish,
                _ => return false,
            }
        }
        "settings.agent_transition_style" => {
            settings.agent_transition_style = match value {
                "off" => AgentTransitionStyle::Off,
                "soft" => AgentTransitionStyle::Soft,
                "expressive" => AgentTransitionStyle::Expressive,
                _ => return false,
            }
        }
        "settings.texture_quality" => {
            settings.texture_quality = match value {
                "efficient" => raf_core::project::TextureQualityMode::Efficient,
                "adaptive" => raf_core::project::TextureQualityMode::Adaptive,
                "detailed" => raf_core::project::TextureQualityMode::Detailed,
                _ => return false,
            }
        }
        "settings.ai.model" => {
            let model_id = value.trim_start_matches("account:").trim();
            if model_id.is_empty() || model_id.len() > 160 {
                return false;
            }
            if value.starts_with("account:") {
                if !raf_ai::chatgpt_auth::snapshot()
                    .is_some_and(|view| view.models.iter().any(|model| model.slug == model_id))
                {
                    return false;
                }
                if let Some(config) = settings
                    .ai_providers
                    .iter_mut()
                    .find(|config| config.provider == AiProvider::OpenAI)
                {
                    if config.model.trim() != model_id {
                        settings.agent_vision_enabled = false;
                        settings.agent_reasoning_effort.clear();
                    }
                    config.model = model_id.to_string();
                }
                settings.agent_openai_use_plan = true;
                settings.default_ai_provider = AiProvider::OpenAI;
                return true;
            }
            let known = crate::panels::ai_model_options::selection_allowed(
                settings,
                settings.default_ai_provider,
                model_id,
            );
            if !known {
                return false;
            }
            let Some(config) = settings
                .ai_providers
                .iter_mut()
                .find(|config| config.provider == settings.default_ai_provider)
            else {
                return false;
            };
            if config.model.trim() != model_id {
                settings.agent_vision_enabled = false;
                settings.agent_reasoning_effort.clear();
                config.model = model_id.to_string();
            }
        }
        "settings.openai.plan_model" => {
            return apply_settings_select(
                settings,
                "settings.ai.model",
                &format!("account:{value}"),
            );
        }
        "settings.agent_reasoning_effort" => {
            if !matches!(value, "" | "none" | "low" | "medium" | "high" | "max") {
                return false;
            }
            settings.agent_reasoning_effort = value.into();
        }
        "settings.runtime.launch_mode" => {
            settings.runtime.launch_mode = match value {
                "separate" => raf_core::runtime_config::RuntimeLaunchMode::SeparateWindow,
                "same" => raf_core::runtime_config::RuntimeLaunchMode::SameWindow,
                _ => return false,
            }
        }
        "settings.runtime.error_policy" => {
            settings.runtime.error_policy = match value {
                "pause" => raf_core::runtime_config::RuntimeErrorPolicy::Pause,
                "disable" => raf_core::runtime_config::RuntimeErrorPolicy::DisableScript,
                "stop" => raf_core::runtime_config::RuntimeErrorPolicy::Stop,
                _ => return false,
            }
        }
        "settings.rafui_quality" => {
            use raf_core::config::RafUiQuality;
            settings.rafui_quality = match value {
                "efficient" => RafUiQuality::Efficient,
                "balanced" => RafUiQuality::Balanced,
                "precision" => RafUiQuality::Precision,
                _ => return false,
            };
        }
        "settings.quality" => {
            settings.render_quality = match value {
                "potato" => raf_core::config::RenderQuality::Potato,
                "low" => raf_core::config::RenderQuality::Low,
                "medium" => raf_core::config::RenderQuality::Medium,
                "high" => raf_core::config::RenderQuality::High,
                _ => return false,
            };
        }
        "settings.render_execution_policy" => {
            settings.render_execution_policy = match value {
                "auto" => raf_core::config::RenderExecutionPolicy::Auto,
                "cpu_only" => raf_core::config::RenderExecutionPolicy::CpuOnly,
                "gpu_preferred" => raf_core::config::RenderExecutionPolicy::GpuPreferred,
                _ => return false,
            };
        }
        "settings.viewport_render_mode" => {
            settings.viewport_render_mode = match value {
                "solid" => raf_core::config::ViewportRenderMode::Solid,
                _ => return false,
            };
        }
        "settings.default_script_language" => {
            settings.default_script_language = match value {
                "rhai" => raf_core::config::ScriptLanguage::Rhai,
                "cpp" => raf_core::config::ScriptLanguage::Cpp,
                _ => return false,
            };
        }
        "settings.target_platform" => {
            settings.target_platform = match value {
                "desktop" => raf_core::config::TargetPlatform::Desktop,
                "mobile" => raf_core::config::TargetPlatform::Mobile,
                "web" => raf_core::config::TargetPlatform::Web,
                "cloud" => raf_core::config::TargetPlatform::Cloud,
                "console" => raf_core::config::TargetPlatform::Console,
                _ => return false,
            };
        }
        "settings.default_ai_provider" => {
            let Some(provider) = ai_provider_from_id(value) else {
                return false;
            };
            if settings.default_ai_provider != provider {
                settings.agent_vision_enabled = false;
                settings.agent_reasoning_effort.clear();
            }
            settings.default_ai_provider = provider;
        }
        "settings.agent_mode" => {
            settings.agent_mode = match value {
                "inspect" => raf_core::ai::AgentMode::Inspect,
                "plan" => raf_core::ai::AgentMode::Plan,
                "active" => raf_core::ai::AgentMode::Active,
                _ => return false,
            };
        }
        _ => return false,
    }
    true
}

pub(crate) fn apply_settings_range(settings: &mut EngineSettings, key: &str, value: f32) -> bool {
    let value = if value.is_finite() {
        value
    } else {
        return false;
    };
    match key {
        "settings.runtime.max_instances" => {
            settings.runtime.max_instances = value.round().clamp(1.0, 4.0) as u32
        }
        "settings.runtime.width" => {
            settings.runtime.window_size[0] = value.round().clamp(640.0, 1920.0) as u32
        }
        "settings.runtime.height" => {
            settings.runtime.window_size[1] = value.round().clamp(360.0, 1080.0) as u32
        }
        "settings.runtime.fps_limit" => {
            settings.runtime.fps_limit = value.round().clamp(15.0, 120.0) as u32
        }
        "settings.runtime.script_budget_ms" => {
            settings.runtime.script_budget_ms = value.round().clamp(1.0, 100.0) as u32
        }
        "settings.runtime.script_operation_limit" => {
            settings.runtime.script_operation_limit =
                value.round().clamp(1000.0, 1_000_000.0) as u64
        }
        "settings.theme_experimental" => settings.theme_experimental = value.clamp(0.0, 100.0),
        "settings.font_size" => settings.font_size = value.clamp(10.0, 24.0),
        "settings.ui_scale" => settings.ui_scale = value.clamp(0.5, 3.0),
        "settings.fps_limit" => settings.fps_limit = value.round().clamp(15.0, 240.0) as u32,
        "settings.particle_preview.max_sprites" => {
            settings.particle_preview.max_sprites = value.round().clamp(0.0, 100_000.0) as u32
        }
        "settings.particle_preview.time_scale" => {
            settings.particle_preview.time_scale = value.clamp(0.0, 4.0)
        }
        "settings.particle_preview.wind_x" => {
            settings.particle_preview.wind[0] = value.clamp(-20.0, 20.0)
        }
        "settings.particle_preview.wind_y" => {
            settings.particle_preview.wind[1] = value.clamp(-20.0, 20.0)
        }
        "settings.particle_preview.wind_z" => {
            settings.particle_preview.wind[2] = value.clamp(-20.0, 20.0)
        }
        "settings.grid_size" => settings.grid_size = value.clamp(0.1, 10.0),
        "settings.grid_load_distance" => settings.grid_load_distance = value.clamp(0.0, 500.0),
        "settings.electronics_grid_step_mm" => {
            settings.electronics_grid_step_mm = value.clamp(5.0, 100.0)
        }
        "settings.electronics_grid_opacity" => {
            settings.electronics_grid_opacity = value.clamp(0.2, 1.0)
        }
        "settings.auto_save" => {
            settings.auto_save_interval_seconds = value.round().clamp(30.0, 600.0) as u32
        }
        "settings.hierarchy_row_height" => settings.hierarchy_row_height = value.clamp(20.0, 36.0),
        "settings.hierarchy_indent_width" => {
            settings.hierarchy_indent_width = value.clamp(8.0, 28.0)
        }
        "settings.wasd_speed" => settings.wasd_speed = value.clamp(0.05, 5.0),
        "settings.gizmo_growth_scale" => settings.gizmo_growth_scale = value.clamp(0.0, 100.0),
        "settings.move_sensitivity" => settings.move_gizmo_sensitivity = value.clamp(0.25, 4.0),
        "settings.rotate_sensitivity" => settings.rotate_gizmo_sensitivity = value.clamp(0.25, 4.0),
        "settings.scale_sensitivity" => settings.scale_gizmo_sensitivity = value.clamp(0.25, 4.0),
        "settings.script_timeout_ms" => {
            settings.script_timeout_ms = value.round().clamp(10.0, 1000.0) as u32
        }
        "settings.agent_message_page_size" => {
            settings.agent_message_page_size = value.round().clamp(
                raf_core::config::AGENT_MESSAGE_PAGE_SIZE_MIN as f32,
                raf_core::config::AGENT_MESSAGE_PAGE_SIZE_MAX as f32,
            ) as u32;
        }
        "settings.agent_max_response_tokens" => {
            settings.agent_max_response_tokens = value.round().clamp(
                raf_core::config::AGENT_MAX_RESPONSE_TOKENS_MIN as f32,
                raf_core::config::AGENT_MAX_RESPONSE_TOKENS_MAX as f32,
            ) as u32;
        }
        "settings.agent_max_image_attachments" => {
            settings.agent_max_image_attachments = value.round().clamp(0.0, 128.0) as u32
        }
        "settings.agent_attachment_image_edge" => {
            settings.agent_attachment_image_edge = value.round().clamp(0.0, 8192.0) as u32
        }
        "settings.agent_max_tool_calls" => {
            settings.agent_max_tool_calls = value.round().clamp(
                raf_core::config::AGENT_MAX_TOOL_CALLS_MIN as f32,
                raf_core::config::AGENT_MAX_TOOL_CALLS_MAX as f32,
            ) as u32;
        }
        "settings.agent_max_turns" => {
            settings.agent_max_turns = value.round().clamp(
                raf_core::config::AGENT_MAX_TURNS_MIN as f32,
                raf_core::config::AGENT_MAX_TURNS_MAX as f32,
            ) as u32;
        }
        "settings.agent_max_result_chars" => {
            settings.agent_max_result_chars = value.round().clamp(
                raf_core::config::AGENT_MAX_RESULT_CHARS_MIN as f32,
                raf_core::config::AGENT_MAX_RESULT_CHARS_MAX as f32,
            ) as u32;
        }
        "settings.agent_history_compaction_max_bytes" => {
            settings.agent_history_compaction_max_bytes = value.round().clamp(
                raf_core::config::AGENT_HISTORY_COMPACTION_MAX_BYTES_MIN as f32,
                raf_core::config::AGENT_HISTORY_COMPACTION_MAX_BYTES_MAX as f32,
            ) as u32;
        }
        "settings.agent_history_compaction_max_messages" => {
            settings.agent_history_compaction_max_messages = value.round().clamp(
                raf_core::config::AGENT_HISTORY_COMPACTION_MAX_MESSAGES_MIN as f32,
                raf_core::config::AGENT_HISTORY_COMPACTION_MAX_MESSAGES_MAX as f32,
            ) as u32;
        }
        "settings.agent_max_scene_operations" => {
            settings.agent_max_scene_operations = value.round().clamp(
                raf_core::config::AGENT_MAX_SCENE_OPERATIONS_MIN as f32,
                raf_core::config::AGENT_MAX_SCENE_OPERATIONS_MAX as f32,
            ) as u32;
        }
        "settings.agent_max_scene_entities" => {
            settings.agent_max_scene_entities = value.round().clamp(
                raf_core::config::AGENT_MAX_SCENE_ENTITIES_MIN as f32,
                raf_core::config::AGENT_MAX_SCENE_ENTITIES_MAX as f32,
            ) as u32;
        }
        "settings.agent_max_contract_chars" => {
            settings.agent_max_contract_chars = value.round().clamp(
                raf_core::config::AGENT_MAX_CONTRACT_CHARS_MIN as f32,
                raf_core::config::AGENT_MAX_CONTRACT_CHARS_MAX as f32,
            ) as u32;
        }
        "settings.agent_provider_retry_limit" => {
            settings.agent_provider_retry_limit = value
                .round()
                .clamp(0.0, raf_core::config::AGENT_PROVIDER_RETRY_LIMIT_MAX as f32)
                as u32;
        }
        "settings.agent_request_timeout_seconds" => {
            settings.agent_request_timeout_seconds = value.round().clamp(
                raf_core::config::AGENT_REQUEST_TIMEOUT_SECONDS_MIN as f32,
                raf_core::config::AGENT_REQUEST_TIMEOUT_SECONDS_MAX as f32,
            ) as u32;
        }
        _ => return false,
    }
    true
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn is_settings_numeric_text_key(key: &str) -> bool {
    let Some(key) = key.strip_suffix(".text") else {
        return false;
    };
    matches!(
        key,
        "settings.runtime.max_instances"
            | "settings.runtime.width"
            | "settings.runtime.height"
            | "settings.runtime.fps_limit"
            | "settings.runtime.script_budget_ms"
            | "settings.runtime.script_operation_limit"
            | "settings.theme_experimental"
            | "settings.font_size"
            | "settings.ui_scale"
            | "settings.fps_limit"
            | "settings.particle_preview.max_sprites"
            | "settings.particle_preview.time_scale"
            | "settings.particle_preview.wind_x"
            | "settings.particle_preview.wind_y"
            | "settings.particle_preview.wind_z"
            | "settings.grid_size"
            | "settings.grid_load_distance"
            | "settings.electronics_grid_step_mm"
            | "settings.electronics_grid_opacity"
            | "settings.auto_save"
            | "settings.hierarchy_row_height"
            | "settings.hierarchy_indent_width"
            | "settings.wasd_speed"
            | "settings.gizmo_growth_scale"
            | "settings.move_sensitivity"
            | "settings.rotate_sensitivity"
            | "settings.scale_sensitivity"
            | "settings.script_timeout_ms"
            | "settings.agent_max_response_tokens"
            | "settings.agent_max_tool_calls"
            | "settings.agent_max_image_attachments"
            | "settings.agent_attachment_image_edge"
            | "settings.agent_max_turns"
            | "settings.agent_max_result_chars"
            | "settings.agent_history_compaction_max_bytes"
            | "settings.agent_history_compaction_max_messages"
            | "settings.agent_max_scene_operations"
            | "settings.agent_max_scene_entities"
            | "settings.agent_max_contract_chars"
            | "settings.agent_provider_retry_limit"
            | "settings.agent_request_timeout_seconds"
    )
}

pub(crate) fn apply_settings_text(settings: &mut EngineSettings, key: &str, value: &str) -> bool {
    if let Some(field) = key.strip_prefix("settings.external_studio.") {
        match field {
            "repository_url" => settings.external_asset_studio.repository_url = value.to_string(),
            "directory" => settings.external_asset_studio.directory = value.to_string(),
            "program" => settings.external_asset_studio.program = value.to_string(),
            "entry_point" => settings.external_asset_studio.entry_point = value.to_string(),
            "model_http_config" => {
                settings.external_asset_studio.model_http_config = value.to_string()
            }
            "source_program" => settings.external_asset_studio.source_program = value.to_string(),
            "source_directory" => {
                settings.external_asset_studio.source_directory = value.to_string()
            }
            _ => return false,
        }
        return true;
    }
    if key == "settings.script_external_editor" {
        settings.script_external_editor_cmd = value.to_string();
        return true;
    }
    let Some(rest) = key.strip_prefix("settings.ai_provider.") else {
        return false;
    };
    let Some((provider_id, field)) = rest.split_once('.') else {
        return false;
    };
    let Some(provider) = ai_provider_from_key(&format!("settings.ai_provider.{provider_id}"))
    else {
        return false;
    };
    let Some(config) = settings
        .ai_providers
        .iter_mut()
        .find(|config| config.provider == provider)
    else {
        return false;
    };
    let model_changed = provider == settings.default_ai_provider
        && ((field == "base_url" && config.base_url != value)
            || (field == "model" && config.model != value));
    match field {
        "base_url" => config.base_url = value.to_string(),
        "model" => config.model = value.to_string(),
        "api_key" => config.api_key = value.to_string(),
        _ => return false,
    }
    if model_changed {
        settings.agent_vision_enabled = false;
        settings.agent_reasoning_effort.clear();
    }
    true
}

fn ai_provider_from_key(key: &str) -> Option<AiProvider> {
    ai_provider_from_id(key.split('.').nth(2)?)
}

pub(crate) fn ai_provider_from_id(id: &str) -> Option<AiProvider> {
    match id {
        "puerto" => Some(AiProvider::Puerto),
        "openrouter" => Some(AiProvider::OpenRouter),
        "openai" => Some(AiProvider::OpenAI),
        "opencode" => Some(AiProvider::OpenCode),
        "opencode_go" => Some(AiProvider::OpenCodeGo),
        "commandcode" => Some(AiProvider::CommandCode),
        "genai" => Some(AiProvider::GenAI),
        "claude" => Some(AiProvider::Claude),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn provider_redesign_explicit_plan_toggle_selects_route_without_replacing_model() {
        let mut settings = super::EngineSettings::default();
        let old_model = settings
            .ai_providers
            .iter()
            .find(|p| p.provider == super::AiProvider::OpenAI)
            .unwrap()
            .model
            .clone();
        settings.agent_reasoning_effort = "high".into();
        assert!(super::apply_settings_toggle(
            &mut settings,
            "settings.agent_openai_use_plan",
            true
        ));
        assert_eq!(settings.default_ai_provider, super::AiProvider::OpenAI);
        assert!(settings.agent_reasoning_effort.is_empty());
        let config = settings
            .ai_providers
            .iter()
            .find(|p| p.provider == super::AiProvider::OpenAI)
            .unwrap();
        assert!(config.enabled);
        assert_eq!(config.model, old_model);
    }
    use super::*;
    use raf_core::config::{Language, Theme};
    use raf_core::units::DisplayUnit;

    #[test]
    fn harness_model_change_clears_capability_overrides_and_validates_reasoning() {
        let mut settings = EngineSettings::default();
        settings.agent_vision_enabled = true;
        settings.agent_reasoning_effort = "high".into();
        let next = if settings.default_ai_provider == AiProvider::OpenAI {
            "openrouter"
        } else {
            "openai"
        };
        assert!(apply_settings_select(
            &mut settings,
            "settings.default_ai_provider",
            next
        ));
        assert!(!settings.agent_vision_enabled);
        assert!(settings.agent_reasoning_effort.is_empty());
        assert!(!apply_settings_select(
            &mut settings,
            "settings.agent_reasoning_effort",
            "unlimited"
        ));
        assert!(apply_settings_select(
            &mut settings,
            "settings.agent_reasoning_effort",
            "medium"
        ));
        assert_eq!(settings.agent_reasoning_effort, "medium");
        assert!(apply_settings_toggle(
            &mut settings,
            "settings.agent_response_limit_enabled",
            true
        ));
        assert!(settings.agent_response_limit_enabled);
    }

    #[test]
    fn segmented_settings_commands_update_the_draft() {
        let mut settings = EngineSettings::default();

        assert!(apply_settings_command(
            &mut settings,
            "settings.theme.light"
        ));
        assert_eq!(settings.theme, Theme::Light);
        assert!(apply_settings_command(
            &mut settings,
            "settings.language.spanish"
        ));
        assert_eq!(settings.language, Language::Spanish);
        assert!(apply_settings_command(
            &mut settings,
            "settings.units.imperial"
        ));
        assert_eq!(settings.display_unit, DisplayUnit::Imperial);
        assert!(apply_settings_command(&mut settings, "settings.units.game"));
        assert_eq!(settings.display_unit, DisplayUnit::Game);
        assert!(!apply_settings_command(
            &mut settings,
            "settings.units.unknown"
        ));
    }

    #[test]
    fn reduce_transparency_toggle_updates_the_settings_draft() {
        let mut settings = EngineSettings::default();

        assert!(apply_settings_toggle(
            &mut settings,
            "settings.reduce_transparency",
            true
        ));
        assert!(settings.reduce_transparency);
    }

    #[test]
    fn numeric_settings_are_finite_and_clamped_at_the_adapter_boundary() {
        let mut settings = EngineSettings::default();

        assert!(apply_settings_range(
            &mut settings,
            "settings.font_size",
            999.0
        ));
        assert_eq!(settings.font_size, 24.0);
        assert!(apply_settings_range(
            &mut settings,
            "settings.agent_max_response_tokens",
            1.0
        ));
        assert_eq!(
            settings.agent_max_response_tokens,
            raf_core::config::AGENT_MAX_RESPONSE_TOKENS_MIN
        );
        assert!(apply_settings_toggle(
            &mut settings,
            "settings.agent_tool_call_limit_enabled",
            true
        ));
        assert!(settings.agent_tool_call_limit_enabled);
        assert!(apply_settings_range(
            &mut settings,
            "settings.agent_max_tool_calls",
            999_999.0
        ));
        assert_eq!(
            settings.agent_max_tool_calls,
            raf_core::config::AGENT_MAX_TOOL_CALLS_MAX
        );
        assert!(is_settings_numeric_text_key(
            "settings.agent_max_tool_calls.text"
        ));
        assert!(!apply_settings_range(
            &mut settings,
            "settings.ui_scale",
            f32::NAN
        ));
        assert!(is_settings_numeric_text_key("settings.grid_size.text"));
        assert!(!is_settings_numeric_text_key("settings.grid_size"));
        assert!(!is_settings_numeric_text_key(
            "settings.agent_message_page_size.text"
        ));
    }

    #[test]
    fn advanced_harness_settings_adapters_are_real_and_default_off() {
        let defaults = EngineSettings::default();
        assert!(!defaults.agent_harness_advanced_open);
        assert_eq!(defaults.agent_provider_retry_limit, 0);
        assert_eq!(defaults.agent_request_timeout_seconds, 1_800);
        let mut settings = defaults.clone();
        for key in [
            "settings.agent_harness_advanced_open",
            "settings.agent_turn_limit_enabled",
            "settings.agent_result_budget_enabled",
            "settings.agent_history_compaction_enabled",
            "settings.agent_scene_budget_enabled",
            "settings.agent_contract_char_limit_enabled",
            "settings.agent_strict_evidence_gate",
            "settings.agent_strict_visual_gate",
            "settings.agent_strict_build_contract",
            "settings.agent_repeated_call_guard",
            "settings.agent_reduced_tool_pack",
        ] {
            let mut draft = EngineSettings::default();
            assert!(apply_settings_toggle(&mut draft, key, true), "toggle {key}");
        }
        assert!(apply_settings_range(&mut settings, "settings.agent_max_turns", 0.0));
        assert_eq!(settings.agent_max_turns, raf_core::config::AGENT_MAX_TURNS_MIN);
        assert!(apply_settings_range(
            &mut settings,
            "settings.agent_provider_retry_limit",
            0.0
        ));
        assert_eq!(settings.agent_provider_retry_limit, 0);
        assert!(apply_settings_range(
            &mut settings,
            "settings.agent_request_timeout_seconds",
            999_999.0
        ));
        assert_eq!(
            settings.agent_request_timeout_seconds,
            raf_core::config::AGENT_REQUEST_TIMEOUT_SECONDS_MAX
        );
        for key in [
            "settings.agent_max_turns",
            "settings.agent_max_result_chars",
            "settings.agent_history_compaction_max_bytes",
            "settings.agent_history_compaction_max_messages",
            "settings.agent_max_scene_operations",
            "settings.agent_max_scene_entities",
            "settings.agent_max_contract_chars",
            "settings.agent_provider_retry_limit",
            "settings.agent_request_timeout_seconds",
        ] {
            assert!(
                is_settings_numeric_text_key(&format!("{key}.text")),
                "numeric key {key}"
            );
        }
    }

    #[test]
    fn provider_text_and_select_adapters_keep_the_provider_identity() {
        let mut settings = EngineSettings::default();
        let provider = settings
            .ai_providers
            .first()
            .map(|config| config.provider)
            .expect("default settings include an AI provider");
        let id = match provider {
            AiProvider::Puerto => "puerto",
            AiProvider::OpenRouter => "openrouter",
            AiProvider::OpenAI => "openai",
            AiProvider::OpenCode => "opencode",
            AiProvider::OpenCodeGo => "opencode_go",
            AiProvider::CommandCode => "commandcode",
            AiProvider::GenAI => "genai",
            AiProvider::Claude => "claude",
        };

        assert!(apply_settings_text(
            &mut settings,
            &format!("settings.ai_provider.{id}.model"),
            "test-model"
        ));
        assert_eq!(
            settings.ai_providers.first().expect("provider").model,
            "test-model"
        );
        assert!(apply_settings_select(
            &mut settings,
            "settings.default_ai_provider",
            id
        ));
        assert_eq!(settings.default_ai_provider, provider);
    }

    #[test]
    fn external_studio_settings_do_not_change_the_conversation_model() {
        let mut settings = EngineSettings::default();
        let providers = settings.ai_providers.clone();
        assert!(apply_settings_toggle(
            &mut settings,
            "settings.external_studio.enabled",
            true
        ));
        assert!(apply_settings_text(
            &mut settings,
            "settings.external_studio.directory",
            "D:/Tools/Studio"
        ));
        assert!(apply_settings_text(
            &mut settings,
            "settings.external_studio.entry_point",
            "cli/asset-worker.js"
        ));
        assert!(settings.external_asset_studio.enabled);
        assert_eq!(settings.external_asset_studio.directory, "D:/Tools/Studio");
        assert_eq!(settings.ai_providers, providers);
    }

    #[test]
    fn removed_viewport_render_modes_are_not_selectable() {
        let mut settings = EngineSettings::default();

        assert!(!apply_settings_select(
            &mut settings,
            "settings.viewport_render_mode",
            "wireframe"
        ));
        assert!(!apply_settings_select(
            &mut settings,
            "settings.viewport_render_mode",
            "preview"
        ));
        assert!(!apply_settings_toggle(
            &mut settings,
            "settings.viewport_render_mode.wireframe",
            true
        ));
        assert!(!apply_settings_toggle(
            &mut settings,
            "settings.viewport_render_mode.preview",
            true
        ));
        assert_eq!(
            settings.viewport_render_mode,
            raf_core::config::ViewportRenderMode::Solid
        );
    }
    #[test]
    fn runtime_settings_reach_the_player_policy() {
        let mut settings = EngineSettings::default();
        assert!(apply_settings_select(
            &mut settings,
            "settings.runtime.launch_mode",
            "same"
        ));
        assert!(apply_settings_toggle(
            &mut settings,
            "settings.runtime.hot_reload",
            false
        ));
        assert!(apply_settings_range(
            &mut settings,
            "settings.runtime.fps_limit",
            30.0
        ));
        let policy = raf_runtime::manifest::RuntimeHostSettings::from_engine(&settings);
        assert_eq!(
            policy.runtime.launch_mode,
            raf_core::runtime_config::RuntimeLaunchMode::SameWindow
        );
        assert_eq!(policy.runtime.fps_limit, 30);
        assert!(!policy.runtime.hot_reload);
    }

    #[test]
    fn reset_row_restores_the_default_value() {
        let mut settings = super::EngineSettings::default();
        settings.font_size = 16.0;
        settings.theme = super::Theme::Light;
        settings.language = super::Language::Spanish;

        assert!(super::apply_settings_reset(
            &mut settings,
            "settings.font_size"
        ));
        assert!(super::apply_settings_reset(&mut settings, "settings.theme"));
        assert!(super::apply_settings_reset(
            &mut settings,
            "settings.language"
        ));

        let defaults = super::EngineSettings::default();
        assert_eq!(settings.font_size, defaults.font_size);
        assert_eq!(settings.theme, defaults.theme);
        assert_eq!(settings.language, defaults.language);
        assert!(!super::apply_settings_reset(
            &mut settings,
            "settings.unknown"
        ));
    }
}
