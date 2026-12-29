//! Data-driven RafMind actions and generic step kinds.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use super::validation::{validate_finite, validate_label, validate_non_negative};
use super::MIND_FORMAT_VERSION;

const MAX_MIND_ACTIONS_PER_DOCUMENT: usize = 128;
const MAX_MIND_ACTION_STEPS: usize = 64;
const MAX_MIND_ACTION_WEIGHTS: usize = 64;
const MAX_MIND_EVENT_PAYLOAD_BYTES: usize = 4096;

/// Hard cap for one ambient wander radius in scene units.
pub const MAX_MIND_WANDER_RADIUS: f32 = 64.0;

fn default_speed_scale() -> f32 {
    1.0
}

fn default_arrival_distance() -> f32 {
    0.25
}

fn default_follow_distance() -> f32 {
    2.0
}

fn default_wander_radius() -> f32 {
    3.0
}

fn default_stimulus_fallback_radius() -> f32 {
    4.0
}

fn default_flee_distance() -> f32 {
    6.0
}

/// Generic, data-driven action step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MindStep {
    /// Step kind and its generic numeric or text parameters.
    pub kind: MindStepKind,
}

impl MindStep {
    /// Wrap a step kind.
    pub fn new(kind: MindStepKind) -> Self {
        Self { kind }
    }

    /// Validate the step parameters.
    pub fn validate(&self) -> Result<(), String> {
        self.kind.validate()
    }
}

/// Small generic vocabulary of RafMind step kinds.
///
/// Variants serialize in snake_case for RON struct/unit enum syntax and JSON
/// externally tagged objects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MindStepKind {
    /// Move toward the current focus until within `arrival_distance`.
    MoveToFocus {
        /// Multiplier applied to the profile movement speed.
        #[serde(default = "default_speed_scale")]
        speed_scale: f32,
        /// Distance from the focus at which the step completes.
        #[serde(default = "default_arrival_distance")]
        arrival_distance: f32,
        /// Optional timeout in seconds; zero means no timeout.
        #[serde(default)]
        timeout_seconds: f32,
    },
    /// Move toward an explicit scene-space point.
    MoveToPoint {
        /// Target position in scene coordinates.
        position: [f32; 3],
        /// Multiplier applied to the profile movement speed.
        #[serde(default = "default_speed_scale")]
        speed_scale: f32,
        /// Distance from the point at which the step completes.
        #[serde(default = "default_arrival_distance")]
        arrival_distance: f32,
        /// Optional timeout in seconds; zero means no timeout.
        #[serde(default)]
        timeout_seconds: f32,
    },
    /// Turn only the yaw toward the current focus.
    FaceFocus,
    /// Turn only the yaw toward an explicit point.
    FacePoint {
        /// Point to face in scene coordinates.
        position: [f32; 3],
    },
    /// Wait for a fixed duration in seconds.
    Wait {
        /// Delay in seconds.
        seconds: f32,
    },
    /// Apply a generic interaction to the current focus variables.
    InteractTarget,
    /// Orient full pitch and yaw toward the current focus.
    LookAtFocus,
    /// Emit a named event with a text payload.
    EmitEvent {
        /// Event name delivered to the host.
        name: String,
        /// Text payload delivered to the host.
        #[serde(default)]
        payload: String,
    },
    /// Follow the current focus for a bounded time.
    FollowFocus {
        /// Multiplier applied to the profile movement speed.
        #[serde(default = "default_speed_scale")]
        speed_scale: f32,
        /// Distance to maintain from the focus.
        #[serde(default = "default_follow_distance")]
        follow_distance: f32,
        /// Optional timeout in seconds; zero follows until focus loss.
        #[serde(default)]
        timeout_seconds: f32,
    },
    /// Pick a deterministic point within `radius` around the agent and move to it.
    Wander {
        /// Maximum horizontal offset from the agent's position at step start.
        #[serde(default = "default_wander_radius")]
        radius: f32,
        /// Multiplier applied to the profile movement speed.
        #[serde(default = "default_speed_scale")]
        speed_scale: f32,
        /// Distance from the picked point at which the step completes.
        #[serde(default = "default_arrival_distance")]
        arrival_distance: f32,
        /// Optional timeout in seconds; zero means no timeout.
        #[serde(default)]
        timeout_seconds: f32,
    },
    /// Move toward the last remembered noise stimulus position, or to a
    /// deterministic point within `fallback_radius` when no noise was heard.
    InvestigateStimulus {
        /// Multiplier applied to the profile movement speed.
        #[serde(default = "default_speed_scale")]
        speed_scale: f32,
        /// Distance from the target at which the step completes.
        #[serde(default = "default_arrival_distance")]
        arrival_distance: f32,
        /// Optional timeout in seconds; zero means no timeout.
        #[serde(default)]
        timeout_seconds: f32,
        /// Maximum horizontal offset for the deterministic no-noise fallback.
        #[serde(default = "default_stimulus_fallback_radius")]
        fallback_radius: f32,
    },
    /// Move directly away from the last remembered threat stimulus, or to a
    /// deterministic point within `fallback_radius` when no threat is known.
    FleeStimulus {
        /// Maximum horizontal distance from the step start along the flee ray.
        #[serde(default = "default_flee_distance")]
        distance: f32,
        /// Multiplier applied to the profile movement speed.
        #[serde(default = "default_speed_scale")]
        speed_scale: f32,
        /// Distance from the target at which the step completes.
        #[serde(default = "default_arrival_distance")]
        arrival_distance: f32,
        /// Optional timeout in seconds; zero means no timeout.
        #[serde(default)]
        timeout_seconds: f32,
        /// Maximum horizontal offset for the deterministic no-threat fallback.
        #[serde(default = "default_stimulus_fallback_radius")]
        fallback_radius: f32,
    },
    /// Stop the current action immediately.
    Stop,
}

impl MindStepKind {
    /// Stable snake_case label for diagnostics.
    pub fn label(&self) -> &'static str {
        match self {
            Self::MoveToFocus { .. } => "move_to_focus",
            Self::MoveToPoint { .. } => "move_to_point",
            Self::FaceFocus => "face_focus",
            Self::FacePoint { .. } => "face_point",
            Self::Wait { .. } => "wait",
            Self::InteractTarget => "interact_target",
            Self::LookAtFocus => "look_at_focus",
            Self::EmitEvent { .. } => "emit_event",
            Self::FollowFocus { .. } => "follow_focus",
            Self::Wander { .. } => "wander",
            Self::InvestigateStimulus { .. } => "investigate_stimulus",
            Self::FleeStimulus { .. } => "flee_stimulus",
            Self::Stop => "stop",
        }
    }

    /// Validate all numeric and text parameters of the step.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::MoveToFocus {
                speed_scale,
                arrival_distance,
                timeout_seconds,
            } => {
                validate_non_negative("MoveToFocus speed_scale", *speed_scale)?;
                validate_non_negative("MoveToFocus arrival_distance", *arrival_distance)?;
                validate_non_negative("MoveToFocus timeout_seconds", *timeout_seconds)?;
            }
            Self::MoveToPoint {
                position,
                speed_scale,
                arrival_distance,
                timeout_seconds,
            } => {
                validate_position("MoveToPoint position", position)?;
                validate_non_negative("MoveToPoint speed_scale", *speed_scale)?;
                validate_non_negative("MoveToPoint arrival_distance", *arrival_distance)?;
                validate_non_negative("MoveToPoint timeout_seconds", *timeout_seconds)?;
            }
            Self::FaceFocus | Self::InteractTarget | Self::LookAtFocus | Self::Stop => {}
            Self::FacePoint { position } => {
                validate_position("FacePoint position", position)?;
            }
            Self::Wait { seconds } => {
                validate_non_negative("Wait seconds", *seconds)?;
            }
            Self::EmitEvent { name, payload } => {
                validate_label("EmitEvent name", name)?;
                if payload.len() > MAX_MIND_EVENT_PAYLOAD_BYTES {
                    return Err(format!(
                        "EmitEvent payload exceeds {MAX_MIND_EVENT_PAYLOAD_BYTES} bytes."
                    ));
                }
            }
            Self::FollowFocus {
                speed_scale,
                follow_distance,
                timeout_seconds,
            } => {
                validate_non_negative("FollowFocus speed_scale", *speed_scale)?;
                validate_non_negative("FollowFocus follow_distance", *follow_distance)?;
                validate_non_negative("FollowFocus timeout_seconds", *timeout_seconds)?;
            }
            Self::Wander {
                radius,
                speed_scale,
                arrival_distance,
                timeout_seconds,
            } => {
                validate_bounded_radius("Wander radius", *radius)?;
                validate_non_negative("Wander speed_scale", *speed_scale)?;
                validate_non_negative("Wander arrival_distance", *arrival_distance)?;
                validate_non_negative("Wander timeout_seconds", *timeout_seconds)?;
            }
            Self::InvestigateStimulus {
                speed_scale,
                arrival_distance,
                timeout_seconds,
                fallback_radius,
            } => {
                validate_non_negative("InvestigateStimulus speed_scale", *speed_scale)?;
                validate_non_negative("InvestigateStimulus arrival_distance", *arrival_distance)?;
                validate_non_negative("InvestigateStimulus timeout_seconds", *timeout_seconds)?;
                validate_bounded_radius("InvestigateStimulus fallback_radius", *fallback_radius)?;
            }
            Self::FleeStimulus {
                distance,
                speed_scale,
                arrival_distance,
                timeout_seconds,
                fallback_radius,
            } => {
                validate_bounded_radius("FleeStimulus distance", *distance)?;
                validate_non_negative("FleeStimulus speed_scale", *speed_scale)?;
                validate_non_negative("FleeStimulus arrival_distance", *arrival_distance)?;
                validate_non_negative("FleeStimulus timeout_seconds", *timeout_seconds)?;
                validate_bounded_radius("FleeStimulus fallback_radius", *fallback_radius)?;
            }
        }
        Ok(())
    }
}

fn validate_position(label: &str, position: &[f32; 3]) -> Result<(), String> {
    if position.iter().any(|value| !value.is_finite()) {
        return Err(format!("{label} must contain finite coordinates."));
    }
    Ok(())
}

fn validate_bounded_radius(label: &str, value: f32) -> Result<(), String> {
    validate_finite(label, value)?;
    if value < 0.0 || value > MAX_MIND_WANDER_RADIUS {
        return Err(format!("{label} must lie in 0..={MAX_MIND_WANDER_RADIUS}."));
    }
    Ok(())
}

/// One selectable RafMind action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MindAction {
    /// Unique action name inside one document.
    pub name: String,
    /// Constant utility added before channel weights.
    pub base_utility: f32,
    /// Delay applied after this action completes or is interrupted.
    pub cooldown_seconds: f32,
    /// Per-emotion-channel utility weights keyed by arbitrary channel name.
    pub weights: BTreeMap<String, f32>,
    /// Minimum utility required before the action is eligible.
    pub min_utility: f32,
    /// Ordered data-driven steps.
    pub steps: Vec<MindStep>,
    /// Whether a higher-utility action may interrupt this one.
    pub interruptible: bool,
}

impl Default for MindAction {
    fn default() -> Self {
        Self {
            name: String::new(),
            base_utility: 0.0,
            cooldown_seconds: 0.0,
            weights: BTreeMap::new(),
            min_utility: 0.0,
            steps: Vec::new(),
            interruptible: true,
        }
    }
}

impl MindAction {
    /// Validate action names, utility numbers, weights, and steps.
    pub fn validate(&self) -> Result<(), String> {
        validate_label("Mind action name", &self.name)?;
        validate_finite("Mind action base_utility", self.base_utility)?;
        validate_non_negative("Mind action cooldown_seconds", self.cooldown_seconds)?;
        validate_finite("Mind action min_utility", self.min_utility)?;
        if self.weights.len() > MAX_MIND_ACTION_WEIGHTS {
            return Err(format!(
                "Mind action '{}' exceeds {MAX_MIND_ACTION_WEIGHTS} channel weights.",
                self.name
            ));
        }
        for (channel, weight) in &self.weights {
            validate_label("Mind action weight channel", channel)?;
            validate_finite("Mind action weight", *weight)?;
        }
        if self.steps.len() > MAX_MIND_ACTION_STEPS {
            return Err(format!(
                "Mind action '{}' exceeds {MAX_MIND_ACTION_STEPS} steps.",
                self.name
            ));
        }
        for step in &self.steps {
            step.validate()?;
        }
        Ok(())
    }
}

/// Versioned `.rafaction` action library document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MindActionsDocument {
    /// Schema version. Only `MIND_FORMAT_VERSION` is accepted.
    pub format_version: u32,
    /// Action definitions in library order.
    pub actions: Vec<MindAction>,
}

impl Default for MindActionsDocument {
    fn default() -> Self {
        Self {
            format_version: MIND_FORMAT_VERSION,
            actions: Vec::new(),
        }
    }
}

impl MindActionsDocument {
    /// Wrap actions in a current-version document.
    pub fn new(actions: Vec<MindAction>) -> Self {
        Self {
            actions,
            ..Self::default()
        }
    }

    /// Validate version, action count, duplicate names, and every action.
    pub fn validate(&self) -> Result<(), String> {
        if self.format_version != MIND_FORMAT_VERSION {
            return Err(format!(
                "Unsupported mind action format version {}; expected {MIND_FORMAT_VERSION}.",
                self.format_version
            ));
        }
        if self.actions.len() > MAX_MIND_ACTIONS_PER_DOCUMENT {
            return Err(format!(
                "Mind action library exceeds {MAX_MIND_ACTIONS_PER_DOCUMENT} actions."
            ));
        }
        let mut names = HashSet::new();
        for action in &self.actions {
            action.validate()?;
            if !names.insert(action.name.as_str()) {
                return Err(format!(
                    "Mind action library contains duplicate action '{}'.",
                    action.name
                ));
            }
        }
        Ok(())
    }
}
