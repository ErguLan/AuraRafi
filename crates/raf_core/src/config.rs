//! Engine configuration / settings module.
//!
//! Covers theme (dark/light), language (EN/ES), render quality,
//! editor preferences, and project defaults. Serialized to RON
//! for human-readable config files.

use crate::ai::{AgentMode, AiProvider, AiProviderConfig};
use crate::units::DisplayUnit;
use serde::{Deserialize, Serialize};

mod ai;
mod defaults;
mod editor;
mod graphics;
mod runtime;

#[cfg(test)]
mod tests;

pub use editor::{
    AgentTransitionStyle, Language, ScriptExecutionMode, ScriptLanguage, ScriptLanguageFlags, Theme,
};
pub use graphics::{
    RafUiQuality, RenderExecutionPolicy, RenderPreset, RenderQuality, ViewportRenderMode,
};
pub use runtime::TargetPlatform;

/// Persisted compatibility bounds for the retired manual Agent page control.
/// The native transcript now chooses its rendered window from scroll position.
pub const AGENT_MESSAGE_PAGE_SIZE_MIN: u32 = 20;
pub const AGENT_MESSAGE_PAGE_SIZE_MAX: u32 = 64;
pub const AGENT_MESSAGE_PAGE_SIZE_DEFAULT: u32 = 24;

/// Bounds for the maximum number of tokens requested for one Agent response.
/// The selected provider/model may still enforce a lower effective limit.
pub const AGENT_MAX_RESPONSE_TOKENS_MIN: u32 = 1_024;
pub const AGENT_MAX_RESPONSE_TOKENS_MAX: u32 = 32_768;
pub const AGENT_MAX_RESPONSE_TOKENS_DEFAULT: u32 = 4_096;

/// Pilot action pacing selected by the user. Pacing only controls how long the
/// harness gathers reversible intent before applying it; provider latency is
/// independent and never hidden by this setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PilotPace {
    Precise,
    #[default]
    Fluid,
    Turbo,
}

impl PilotPace {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Precise => "precise",
            Self::Fluid => "fluid",
            Self::Turbo => "turbo",
        }
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Precise => "pilot.pace.precise",
            Self::Fluid => "pilot.pace.fluid",
            Self::Turbo => "pilot.pace.turbo",
        }
    }
}

/// How much autonomy Pilot has when its host risk check asks for a hold.
/// The profile is explicit and persisted; `Unrestricted` is opt-in and still
/// keeps the per-intent action budget and real scene history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PilotPermission {
    /// Ask before every mutating command (reversible, broad and destructive).
    Strict,
    /// Ask before broad and destructive commands; apply reversible edits live.
    #[default]
    Balanced,
    /// Ask only before destructive commands; broad edits apply live.
    Open,
    /// Execute every catalog command without confirmation holds.
    Unrestricted,
}

impl PilotPermission {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::Balanced => "balanced",
            Self::Open => "open",
            Self::Unrestricted => "unrestricted",
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::Strict => Self::Balanced,
            Self::Balanced => Self::Open,
            Self::Open => Self::Unrestricted,
            Self::Unrestricted => Self::Strict,
        }
    }

    pub const fn short_label_key(self) -> &'static str {
        match self {
            Self::Strict => "pilot.permission.short.strict",
            Self::Balanced => "pilot.permission.short.balanced",
            Self::Open => "pilot.permission.short.open",
            Self::Unrestricted => "pilot.permission.short.unrestricted",
        }
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Strict => "pilot.permission.strict",
            Self::Balanced => "pilot.permission.balanced",
            Self::Open => "pilot.permission.open",
            Self::Unrestricted => "pilot.permission.unrestricted",
        }
    }

    pub const fn description_key(self) -> &'static str {
        match self {
            Self::Strict => "pilot.permission.strict_desc",
            Self::Balanced => "pilot.permission.balanced_desc",
            Self::Open => "pilot.permission.open_desc",
            Self::Unrestricted => "pilot.permission.unrestricted_desc",
        }
    }
}

/// Zero means unlimited (the default): the harness imposes no artificial
/// action ceiling. A positive value is an optional user-chosen cap.
pub const PILOT_ACTION_BUDGET_MIN: u32 = 4;
pub const PILOT_ACTION_BUDGET_MAX: u32 = u32::MAX;
pub const PILOT_ACTION_BUDGET_DEFAULT: u32 = 0;

/// Optional per-run tool-call budget for the native Agent. It is disabled by
/// default so large scene builds are not stopped by an arbitrary small cap.
pub const AGENT_MAX_TOOL_CALLS_MIN: u32 = 1;
pub const AGENT_MAX_TOOL_CALLS_MAX: u32 = 4_096;
pub const AGENT_MAX_TOOL_CALLS_DEFAULT: u32 = 256;
/// Informational UI warning threshold; it does not stop the Agent.
pub const AGENT_TOOL_CALL_WARNING_THRESHOLD: u32 = 45;

/// Optional harness limits. Every limit is OFF by default: 0/unchecked means
/// the harness imposes no ceiling. Values are only used when explicitly
/// enabled in Settings > AI Providers > Agent > Harness limits (advanced).
pub const AGENT_MAX_TURNS_MIN: u32 = 1;
pub const AGENT_MAX_TURNS_MAX: u32 = 10_000_000;
pub const AGENT_MAX_TURNS_DEFAULT: u32 = 256;

pub const AGENT_MAX_RESULT_CHARS_MIN: u32 = 256;
pub const AGENT_MAX_RESULT_CHARS_MAX: u32 = 100_000_000;
pub const AGENT_MAX_RESULT_CHARS_DEFAULT: u32 = 65_536;

pub const AGENT_HISTORY_COMPACTION_MAX_BYTES_MIN: u32 = 4_096;
pub const AGENT_HISTORY_COMPACTION_MAX_BYTES_MAX: u32 = 1_000_000_000;
pub const AGENT_HISTORY_COMPACTION_MAX_BYTES_DEFAULT: u32 = 98_304;
pub const AGENT_HISTORY_COMPACTION_MAX_MESSAGES_MIN: u32 = 8;
pub const AGENT_HISTORY_COMPACTION_MAX_MESSAGES_MAX: u32 = 1_000_000;
pub const AGENT_HISTORY_COMPACTION_MAX_MESSAGES_DEFAULT: u32 = 96;

pub const AGENT_MAX_SCENE_OPERATIONS_MIN: u32 = 1;
pub const AGENT_MAX_SCENE_OPERATIONS_MAX: u32 = 1_000_000_000;
pub const AGENT_MAX_SCENE_OPERATIONS_DEFAULT: u32 = 512;
pub const AGENT_MAX_SCENE_ENTITIES_MIN: u32 = 1;
pub const AGENT_MAX_SCENE_ENTITIES_MAX: u32 = 100_000_000;
pub const AGENT_MAX_SCENE_ENTITIES_DEFAULT: u32 = 2_048;

pub const AGENT_MAX_CONTRACT_CHARS_MIN: u32 = 1_024;
pub const AGENT_MAX_CONTRACT_CHARS_MAX: u32 = 100_000_000;
pub const AGENT_MAX_CONTRACT_CHARS_DEFAULT: u32 = 24_000;

pub const AGENT_PROVIDER_RETRY_LIMIT_MAX: u32 = 1_000;
pub const AGENT_PROVIDER_RETRY_LIMIT_DEFAULT: u32 = 0;
pub const AGENT_REQUEST_TIMEOUT_SECONDS_MIN: u32 = 1;
pub const AGENT_REQUEST_TIMEOUT_SECONDS_MAX: u32 = 86_400;
pub const AGENT_REQUEST_TIMEOUT_SECONDS_DEFAULT: u32 = 1_800;

fn default_true() -> bool {
    true
}

fn default_invert_mouse_y() -> bool {
    true
}

fn default_gizmo_sensitivity() -> f32 {
    3.5
}

fn default_gizmo_growth() -> f32 {
    0.0
}

fn default_wasd_speed() -> f32 {
    1.0
}

fn default_rotate_sensitivity() -> f32 {
    3.5
}

fn default_grid_load_distance() -> f32 {
    15.0
}

fn default_hierarchy_row_height() -> f32 {
    26.0
}

fn default_hierarchy_indent_width() -> f32 {
    14.0
}

fn default_electronics_grid_step_mm() -> f32 {
    20.0
}

fn default_electronics_grid_opacity() -> f32 {
    0.55
}

fn default_display_unit() -> DisplayUnit {
    DisplayUnit::Metric
}

fn default_agent_message_page_size() -> u32 {
    AGENT_MESSAGE_PAGE_SIZE_DEFAULT
}

fn default_agent_streaming_enabled() -> bool {
    true
}

fn default_agent_show_reasoning() -> bool {
    true
}

fn default_agent_transition_style() -> AgentTransitionStyle {
    AgentTransitionStyle::Soft
}

fn default_ai_persist_credentials() -> bool {
    true
}

fn default_agent_max_response_tokens() -> u32 {
    AGENT_MAX_RESPONSE_TOKENS_DEFAULT
}

fn default_agent_tool_call_limit_enabled() -> bool {
    false
}

fn default_agent_max_tool_calls() -> u32 {
    AGENT_MAX_TOOL_CALLS_DEFAULT
}

fn default_agent_max_turns() -> u32 {
    AGENT_MAX_TURNS_DEFAULT
}

fn default_agent_max_result_chars() -> u32 {
    AGENT_MAX_RESULT_CHARS_DEFAULT
}

fn default_agent_history_compaction_max_bytes() -> u32 {
    AGENT_HISTORY_COMPACTION_MAX_BYTES_DEFAULT
}

fn default_agent_history_compaction_max_messages() -> u32 {
    AGENT_HISTORY_COMPACTION_MAX_MESSAGES_DEFAULT
}

fn default_agent_max_scene_operations() -> u32 {
    AGENT_MAX_SCENE_OPERATIONS_DEFAULT
}

fn default_agent_max_scene_entities() -> u32 {
    AGENT_MAX_SCENE_ENTITIES_DEFAULT
}

fn default_agent_max_contract_chars() -> u32 {
    AGENT_MAX_CONTRACT_CHARS_DEFAULT
}

fn default_agent_provider_retry_limit() -> u32 {
    AGENT_PROVIDER_RETRY_LIMIT_DEFAULT
}

fn default_agent_request_timeout_seconds() -> u32 {
    AGENT_REQUEST_TIMEOUT_SECONDS_DEFAULT
}

fn default_pilot_pace() -> PilotPace {
    PilotPace::Fluid
}

fn default_pilot_action_budget() -> u32 {
    PILOT_ACTION_BUDGET_DEFAULT
}

fn default_true_pilot_studio() -> bool {
    true
}

fn default_texture_quality() -> crate::project::TextureQualityMode {
    crate::project::TextureQualityMode::Adaptive
}

// ---------------------------------------------------------------------------
// Engine settings
// ---------------------------------------------------------------------------

/// Complete engine settings, persisted to disk as RON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineSettings {
    /// Local Play preferences; independent of background editor script tooling.
    #[serde(default)]
    pub runtime: crate::runtime_config::RuntimePreferences,
    /// Explicit local folder grants, keyed by project UUID. Never part of a project file.
    #[serde(default)]
    pub runtime_save_roots: std::collections::BTreeMap<uuid::Uuid, std::path::PathBuf>,
    // -- Appearance --
    pub theme: Theme,
    #[serde(default)]
    pub theme_experimental: f32,
    /// Disables retained UI transitions for users who prefer reduced motion.
    #[serde(default)]
    pub prefers_reduced_motion: bool,
    /// Raises foreground and border contrast across retained UI surfaces.
    #[serde(default)]
    pub high_contrast: bool,
    /// Publishes native controls to local accessibility clients on demand.
    #[serde(default = "default_true")]
    pub native_accessibility_enabled: bool,
    /// Replaces translucent editor chrome with opaque semantic surfaces.
    #[serde(default)]
    pub reduce_transparency: bool,
    #[serde(default)]
    pub rafui_quality: RafUiQuality,
    pub font_size: f32,
    pub ui_scale: f32,
    /// When true, the editor detects the system DPI at startup and applies
    /// it as the UI scale factor. The manual slider is disabled while active.
    #[serde(default = "default_true")]
    pub auto_ui_scale: bool,

    // -- Language --
    pub language: Language,

    // -- Performance --
    pub render_quality: RenderQuality,
    #[serde(default)]
    pub render_execution_policy: RenderExecutionPolicy,
    pub fps_limit: u32,
    pub vsync: bool,
    pub multithreading: bool,
    /// Retains static scene resources and patches only dynamic instances.
    /// Disable it to diagnose packet reuse by forcing a full rebuild.
    #[serde(default = "default_true")]
    pub scene_packet_reuse: bool,
    /// Editor viewport texture detail and residency policy. Project settings
    /// may override this for a specific runtime target.
    #[serde(default = "default_texture_quality")]
    pub texture_quality: crate::project::TextureQualityMode,
    /// Editor-only particle preview controls. The game runtime uses the
    /// project's `particle_runtime` policy instead.
    #[serde(default)]
    pub particle_preview: crate::scene::ParticlePreviewSettings,

    // -- Editor --
    pub grid_visible: bool,
    pub snap_to_grid: bool,
    pub grid_size: f32,
    #[serde(default = "default_grid_load_distance")]
    pub grid_load_distance: f32,
    pub auto_save_interval_seconds: u32,
    /// Display unit system for the UI. Calculation is always in SI (meters).
    #[serde(default = "default_display_unit")]
    pub display_unit: DisplayUnit,
    /// RafUI Hierarchy presentation preferences. These stay in the shared
    /// Editor section because they affect the editor panel, not the runtime.
    #[serde(default = "default_true")]
    pub hierarchy_show_icons: bool,
    /// Opt-in static script links, presented as virtual rows, never scene children.
    #[serde(default)]
    pub hierarchy_show_script_links: bool,
    /// Opt-in compact script indicator on rows that carry attached scripts.
    /// Derived from `SceneNode.scripts` with zero I/O, so it is O(1) per row.
    #[serde(default)]
    pub hierarchy_show_script_indicators: bool,
    #[serde(default = "default_true")]
    pub hierarchy_show_visibility: bool,
    #[serde(default = "default_true")]
    pub hierarchy_show_locked: bool,
    #[serde(default)]
    pub hierarchy_show_hidden: bool,
    #[serde(default = "default_true")]
    pub hierarchy_auto_reveal_selection: bool,
    #[serde(default = "default_true")]
    pub hierarchy_expand_on_select: bool,
    #[serde(default = "default_true")]
    pub hierarchy_animations: bool,
    /// Refresh numeric Inspector values while a viewport transform is being
    /// dragged. Disable it to update Properties only after mouse release on
    /// lower-end machines.
    #[serde(default = "default_true")]
    pub inspector_live_transform_updates: bool,
    #[serde(default = "default_hierarchy_row_height")]
    pub hierarchy_row_height: f32,
    #[serde(default = "default_hierarchy_indent_width")]
    pub hierarchy_indent_width: f32,
    /// Electronics-only presentation preferences. Grid and snap remain shared
    /// editor settings because the 3D and CAD canvases use the same contract.
    #[serde(default = "default_true")]
    pub electronics_show_status: bool,
    /// Allows device enumeration and serial workers. Hardware access stays
    /// opt-in and the application only scans or connects after a user action.
    #[serde(default)]
    pub electronics_hardware_enabled: bool,
    /// Electronics-only CAD grid spacing. The document snap remains in the
    /// same world units; this controls the visible authoring calibration.
    #[serde(default = "default_electronics_grid_step_mm")]
    pub electronics_grid_step_mm: f32,
    /// Multiplier applied to Electronics grid line alpha.
    #[serde(default = "default_electronics_grid_opacity")]
    pub electronics_grid_opacity: f32,
    /// Enables the PCB 3D viewport. Disable it on machines that should stay on
    /// the 2D CAD canvas only.
    #[serde(default = "default_true")]
    pub electronics_pcb_3d_enabled: bool,

    // -- Solid Mode Rendering --
    /// Show surface edge lines in solid render mode.
    #[serde(default)]
    pub solid_show_surface_edges: bool,
    /// X-ray mode: see-through solid surfaces.
    #[serde(default)]
    pub solid_xray_mode: bool,
    /// Face tonality: when enabled, applies directional light shading to faces.
    #[serde(default = "default_true")]
    pub solid_face_tonality: bool,

    // -- Simple Mode --
    /// When true, hides advanced parameters (parasitics, timing,
    /// advanced simulation). Shows only basic controls for beginners.
    pub simple_mode: bool,

    // -- Platform --
    /// Target build platform. Affects layout, input handling,
    /// and export options.
    pub target_platform: TargetPlatform,

    /// Headless mode: no window, for cloud/server rendering.
    pub headless: bool,

    /// Responsive layout: adapts UI to small screens (mobile/tablet).
    pub responsive_layout: bool,

    // -- Input (v0.7.0) --
    /// Invert mouse X axis for orbit camera.
    #[serde(default)]
    pub invert_mouse_x: bool,
    /// Invert mouse Y axis for orbit camera.
    #[serde(default = "default_invert_mouse_y")]
    pub invert_mouse_y: bool,
    /// Default viewport presentation mode.
    #[serde(default)]
    pub viewport_render_mode: ViewportRenderMode,
    /// Whether entity labels are shown in the viewport.
    #[serde(default = "default_true")]
    pub show_viewport_labels: bool,
    /// Whether the editor toolbar FPS counter is visible.
    #[serde(default = "default_true")]
    pub show_fps_counter: bool,
    /// Enables the manual slash-command console entrypoint.
    #[serde(default)]
    pub command_console_enabled: bool,
    /// Multiplier for move gizmo drag response.
    #[serde(default = "default_gizmo_sensitivity")]
    pub move_gizmo_sensitivity: f32,
    /// Multiplier for WASD camera movement speed.
    #[serde(default = "default_wasd_speed")]
    pub wasd_speed: f32,
    /// Multiplier for rotate gizmo drag response.
    #[serde(default = "default_rotate_sensitivity")]
    pub rotate_gizmo_sensitivity: f32,
    /// Multiplier for scale gizmo drag response.
    #[serde(default = "default_gizmo_sensitivity")]
    pub scale_gizmo_sensitivity: f32,
    /// If true, scale gizmo starts in uniform mode until Shift is held.
    #[serde(default)]
    pub uniform_scale_by_default: bool,
    /// Show the transform gizmo when more than one entity is selected and let
    /// move/rotate/scale operate on the whole group. When false the gizmo
    /// stays a single-selection tool.
    #[serde(default = "default_true")]
    pub multi_select_gizmo_enabled: bool,
    /// Invert WASD forward/backward movement.
    #[serde(default)]
    pub invert_ws: bool,
    /// F key toggles focus lock mode (camera follows selected object).
    #[serde(default = "default_true")]
    pub focus_lock_enabled: bool,
    /// Gizmo handle growth scale (0 = fixed size, 100 = grows with camera distance).
    #[serde(default = "default_gizmo_growth")]
    pub gizmo_growth_scale: f32,

    // -- Scripting (v0.8.x) --
    /// Master switch for the script runtime. Off until the runtime is built.
    /// See docs/SCRIPTING_INTERNALS.md.
    #[serde(default)]
    pub script_runtime_enabled: bool,
    /// Default language for "New Script" templates.
    #[serde(default = "default_script_language")]
    pub default_script_language: ScriptLanguage,
    /// Reload scripts automatically when files change on disk.
    #[serde(default = "default_true")]
    pub script_hot_reload: bool,
    /// Maximum script execution time per frame, in milliseconds.
    /// Prevents infinite loops from hanging the engine (Rhai only).
    #[serde(default = "default_script_timeout_ms")]
    pub script_timeout_ms: u32,
    /// External editor command for opening .rhai / .cpp files.
    #[serde(default = "default_script_editor_cmd")]
    pub script_external_editor_cmd: String,

    // -- AI providers (v0.9.0) --
    /// Configured AI providers. Defaults include all supported providers with
    /// sensible URLs and models; the user supplies API keys and enables them.
    #[serde(default = "default_ai_providers")]
    pub ai_providers: Vec<AiProviderConfig>,

    /// Persist provider model, endpoint, and API key in the global settings
    /// file. This is enabled by default so provider setup survives restarts.
    #[serde(default = "default_ai_persist_credentials")]
    pub ai_persist_credentials: bool,
    /// Explicitly use an authorized account plan for the OpenAI provider.
    #[serde(default)]
    pub agent_openai_use_plan: bool,

    /// Optional external image studio, installed independently of the engine.
    #[serde(default)]
    pub external_asset_studio: crate::ai::ExternalAssetStudio,

    /// Provider selected by default when starting a new conversation.
    #[serde(default)]
    pub default_ai_provider: AiProvider,

    /// Agent permission mode: Active is the default and executes through the
    /// shared command gateway; Inspect and Plan apply only when selected.
    #[serde(default)]
    pub agent_mode: AgentMode,

    /// Allows local CLI and MCP clients to attach to this editor.
    #[serde(default = "default_true")]
    pub allow_external_agents: bool,

    /// Shows the agent cursor overlay over the editor client area. The
    /// in-process Pilot presence layer honors this preference together with
    /// the external CLI cursor feed. Old settings files default to enabled.
    #[serde(default = "default_true")]
    pub show_agent_cursors: bool,

    /// Pilot camera follow: when Pilot starts applying an action, the
    /// viewport camera smoothly focuses its target. Disabling it keeps manual
    /// camera control untouched.
    #[serde(default = "default_true")]
    pub pilot_camera_follow: bool,

    /// Pilot action pacing. Persisted so a user's preferred tempo survives
    /// restarts; the Pilot bar can change it live.
    #[serde(default = "default_pilot_pace")]
    pub pilot_pace: PilotPace,

    /// Pilot edit permission profile. Persisted so the chosen trust level
    /// survives restarts and can be changed live from the Pilot bar or Settings.
    #[serde(default)]
    pub pilot_permission: PilotPermission,

    /// Legacy broad-review toggle retained for old settings files. New builds
    /// use `pilot_permission`; the field is kept so existing settings still
    /// deserialize cleanly.
    #[serde(default = "default_true")]
    pub pilot_review_broad: bool,

    /// Optional tool-action cap for one user intent. 0 (the default) means no
    /// artificial ceiling; the host only enforces a positive value when the
    /// user explicitly configures one.
    #[serde(default = "default_pilot_action_budget")]
    pub pilot_action_budget: u32,

    /// Pause Studio production after review milestones (Blockout, Assets,
    /// Lookdev and Testing) until the user resumes. Disabled = autonomous run.
    #[serde(default = "default_true_pilot_studio")]
    pub pilot_studio_review_pauses: bool,

    /// Retained compatibility preference from the former manual page control.
    /// Native Agent rendering is now automatic and scroll-driven.
    #[serde(default = "default_agent_message_page_size")]
    pub agent_message_page_size: u32,

    /// Show assistant text incrementally when the provider supports the
    /// OpenAI-compatible Server-Sent Events response format.
    #[serde(default = "default_agent_streaming_enabled")]
    pub agent_streaming_enabled: bool,

    /// One-shot entrance motion for the native Agent surface. Reduced motion
    /// always resolves this to the immediate state.
    #[serde(default = "default_agent_transition_style")]
    pub agent_transition_style: AgentTransitionStyle,

    /// Maximum number of output tokens requested from the configured provider
    /// for each Agent response.
    #[serde(default = "default_agent_max_response_tokens")]
    pub agent_max_response_tokens: u32,
    /// False delegates output length to the provider instead of a local ceiling.
    #[serde(default)]
    pub agent_response_limit_enabled: bool,
    /// Explicit provider override; empty preserves the provider/model default.
    #[serde(default)]
    pub agent_reasoning_effort: String,
    /// Display the reasoning text returned by the provider in the transcript.
    #[serde(default = "default_agent_show_reasoning")]
    pub agent_show_reasoning: bool,
    /// User confirmation that the selected model supports image input.
    #[serde(default)]
    pub agent_vision_enabled: bool,
    /// Zero delegates the image count to the selected model/provider.
    #[serde(default)]
    pub agent_max_image_attachments: u32,
    /// Zero preserves the resolution of newly imported images.
    #[serde(default)]
    pub agent_attachment_image_edge: u32,

    /// Whether the native Agent should enforce `agent_max_tool_calls` for a
    /// single run. Disabled by default for large, iterative workflows.
    #[serde(default = "default_agent_tool_call_limit_enabled")]
    pub agent_tool_call_limit_enabled: bool,

    /// Maximum native tool calls per Agent run when the optional limit is on.
    #[serde(default = "default_agent_max_tool_calls")]
    pub agent_max_tool_calls: u32,

    /// Optional harness limits. Disabled by default: the Agent has no
    /// artificial harness ceilings unless the user enables one below.
    #[serde(default)]
    pub agent_harness_advanced_open: bool,
    #[serde(default)]
    pub agent_turn_limit_enabled: bool,
    #[serde(default = "default_agent_max_turns")]
    pub agent_max_turns: u32,
    #[serde(default)]
    pub agent_result_budget_enabled: bool,
    #[serde(default = "default_agent_max_result_chars")]
    pub agent_max_result_chars: u32,
    #[serde(default)]
    pub agent_history_compaction_enabled: bool,
    #[serde(default = "default_agent_history_compaction_max_bytes")]
    pub agent_history_compaction_max_bytes: u32,
    #[serde(default = "default_agent_history_compaction_max_messages")]
    pub agent_history_compaction_max_messages: u32,
    #[serde(default)]
    pub agent_scene_budget_enabled: bool,
    #[serde(default = "default_agent_max_scene_operations")]
    pub agent_max_scene_operations: u32,
    #[serde(default = "default_agent_max_scene_entities")]
    pub agent_max_scene_entities: u32,
    #[serde(default)]
    pub agent_contract_char_limit_enabled: bool,
    #[serde(default = "default_agent_max_contract_chars")]
    pub agent_max_contract_chars: u32,
    #[serde(default)]
    pub agent_strict_evidence_gate: bool,
    #[serde(default)]
    pub agent_strict_visual_gate: bool,
    #[serde(default)]
    pub agent_strict_build_contract: bool,
    #[serde(default)]
    pub agent_repeated_call_guard: bool,
    #[serde(default = "default_agent_provider_retry_limit")]
    pub agent_provider_retry_limit: u32,
    #[serde(default = "default_agent_request_timeout_seconds")]
    pub agent_request_timeout_seconds: u32,
    /// Compatibility escape hatch for endpoints that reject a large tool list.
    /// Off by default: the full tool pack is always advertised in Active mode.
    #[serde(default)]
    pub agent_reduced_tool_pack: bool,

    // -- Window state (persisted) --
    pub window_width: u32,
    pub window_height: u32,
    pub window_maximized: bool,
}

fn default_script_language() -> ScriptLanguage {
    ScriptLanguage::Rhai
}

fn default_script_timeout_ms() -> u32 {
    100
}

fn default_script_editor_cmd() -> String {
    "code".to_string()
}

fn default_ai_providers() -> Vec<AiProviderConfig> {
    AiProvider::editor_supported()
        .iter()
        .map(|provider| AiProviderConfig::for_provider(*provider))
        .collect()
}
