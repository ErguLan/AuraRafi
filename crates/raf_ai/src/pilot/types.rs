//! Real-time world operator contracts shared by the AI runtime and the editor.
//!
//! The Pilot harness stays part of the existing AI module. These types are
//! provider-neutral: the editor owns world binding, risk holds and presentation,
//! while the session owns streaming requests, message history and tool-call
//! scheduling.

use serde_json::Value;

/// Active Pilot workspace mode. Mode changes are explicit in the bar and alter
/// which tool set the model receives on the next request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PilotMode {
    #[default]
    Build,
    Guide,
    Play,
    /// Unified real-time operator: Build + Guide + Play in one session while
    /// the host keeps the Play lane snapshot synchronized with authored edits.
    Operate,
    /// Long-horizon AAA production pipeline with milestones, specialist roles,
    /// checkpoints and persistent project memory.
    Studio,
}

impl PilotMode {
    pub const ALL: [Self; 5] = [
        Self::Build,
        Self::Guide,
        Self::Play,
        Self::Operate,
        Self::Studio,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Guide => "guide",
            Self::Play => "play",
            Self::Operate => "operate",
            Self::Studio => "studio",
        }
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Build => "pilot.mode.build",
            Self::Guide => "pilot.mode.guide",
            Self::Play => "pilot.mode.play",
            Self::Operate => "pilot.mode.operate",
            Self::Studio => "pilot.mode.studio",
        }
    }

    pub const fn description_key(self) -> &'static str {
        match self {
            Self::Build => "pilot.mode.build_desc",
            Self::Guide => "pilot.mode.guide_desc",
            Self::Play => "pilot.mode.play_desc",
            Self::Operate => "pilot.mode.operate_desc",
            Self::Studio => "pilot.mode.studio_desc",
        }
    }

    pub const fn is_unified(self) -> bool {
        matches!(self, Self::Operate | Self::Studio)
    }

    pub const fn uses_play_lane(self) -> bool {
        matches!(self, Self::Play | Self::Operate | Self::Studio)
    }
}

/// Host-computed risk class. The model never chooses this class; the editor
/// derives it from the command catalog and parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PilotRisk {
    Observe,
    Guide,
    Reversible,
    Broad,
    Destructive,
}

impl PilotRisk {
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Observe => "pilot.risk.observe",
            Self::Guide => "pilot.risk.guide",
            Self::Reversible => "pilot.risk.reversible",
            Self::Broad => "pilot.risk.broad",
            Self::Destructive => "pilot.risk.destructive",
        }
    }

    /// Whether the host must ask before executing this action.
    pub const fn requires_hold(self, review_broad: bool) -> bool {
        match self {
            Self::Observe | Self::Guide | Self::Reversible => false,
            Self::Broad => review_broad,
            Self::Destructive => true,
        }
    }
}

/// Session phase observed by the bar and presence layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PilotPhase {
    #[default]
    Idle,
    Thinking,
    Acting,
    Error,
}

impl PilotPhase {
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Idle => "pilot.phase.idle",
            Self::Thinking => "pilot.phase.thinking",
            Self::Acting => "pilot.phase.acting",
            Self::Error => "pilot.phase.error",
        }
    }
}

/// One tool call request emitted as soon as the arguments are complete. The
/// arguments are kept as a parse result so an invalid call receives a failed
/// tool receipt instead of disappearing silently.
#[derive(Debug, Clone, PartialEq)]
pub struct PilotToolRequest {
    pub call_id: String,
    pub name: String,
    pub arguments: Result<Value, String>,
}

/// Event emitted by PilotSession::poll.
#[derive(Debug, Clone, PartialEq)]
pub enum PilotEvent {
    TextDelta(String),
    ReasoningDelta(String),
    ToolCallRequested(PilotToolRequest),
    /// The provider finished a response. tool_call_count tells the host
    /// whether another internal turn is expected after all receipts arrive.
    StreamCompleted { text: String, tool_call_count: usize },
    /// The response ended with no tool calls: the user turn is complete.
    TurnDone { text: String },
    Failed(String),
}

/// A bounded action record projected by the editor UI and presence overlay.
#[derive(Debug, Clone, PartialEq)]
pub struct PilotActionLogEntry {
    pub sequence: u64,
    pub command: String,
    pub summary: String,
    pub ok: bool,
    pub changed: bool,
    pub risk: PilotRisk,
    pub held: bool,
}

/// Tool names owned by the Pilot harness. They are local to the harness and
/// are not catalog commands; their host handlers are the only executors.
pub const TOOL_PILOT_COMMAND: &str = "pilot_command";
pub const TOOL_PILOT_GUIDE: &str = "pilot_guide";
pub const TOOL_PILOT_PLAY_INPUT: &str = "pilot_play_input";
pub const TOOL_PILOT_QUERY: &str = "pilot_query";
pub const TOOL_PILOT_STUDIO: &str = "pilot_studio";

/// Domain bounds for bounded gameplay input and on-screen guide marks. Tool
/// results and provider context are not truncated by the harness.
pub const PILOT_MAX_PLAY_HORIZON_TICKS: u64 = 120;
pub const PILOT_MAX_GUIDE_ANNOTATIONS: usize = 16;
pub const PILOT_MAX_INTENT_CHARS: usize = 16_384;
