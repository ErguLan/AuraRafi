//! Internal RafMind agent state and the public read-only view.

use std::collections::BTreeMap;
use std::sync::Arc;

use raf_core::mind::{MindAction, MindProfile};
use raf_core::scene::SceneNodeId;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Read-only projection of one RafMind agent for scripts and diagnostics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MindAgentView {
    /// Entity UUID from the scene node.
    pub uuid: Uuid,
    /// Normalized profile reference when loaded, otherwise the authored text.
    pub profile: String,
    /// Human-readable profile name when loaded.
    pub profile_name: String,
    /// True when the profile could not be loaded and the agent is inert.
    pub inert: bool,
    /// Continuous emotion values keyed by arbitrary channel name.
    pub emotions: BTreeMap<String, f32>,
    /// Subjective channel weights keyed by arbitrary channel name.
    #[serde(default)]
    pub weights: BTreeMap<String, f32>,
    /// Currently executing action name.
    pub action: Option<String>,
    /// Current step index inside the active action.
    pub step_index: usize,
    /// Current visual focus entity UUID.
    pub focus: Option<Uuid>,
    /// Remaining cooldown for the active action, or the largest idle cooldown.
    pub cooldown: f32,
    /// Remaining per-action cooldowns above zero.
    pub cooldowns: BTreeMap<String, f32>,
    /// Non-fatal diagnostic when the profile could not be loaded.
    pub warning: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingStimulus {
    pub kind: String,
    pub strength: f32,
    pub position: [f32; 3],
    pub source: Option<Uuid>,
    #[allow(dead_code)]
    pub radius: f32,
    pub propagated: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct FocusTarget {
    pub entity: Uuid,
    pub node: SceneNodeId,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct EmotionState {
    pub value: f32,
    pub impulse_rate: f32,
    pub impulse_remaining: f32,
}

#[derive(Debug, Clone)]
pub(crate) struct ActiveAction {
    pub index: usize,
    pub step_index: usize,
    pub step_elapsed: f32,
    pub step_target: Option<[f32; 3]>,
    pub forced: bool,
}

pub(crate) struct MindAgent {
    pub entity: Uuid,
    pub node: SceneNodeId,
    pub profile_reference: String,
    pub profile: Option<Arc<MindProfile>>,
    pub actions: Vec<MindAction>,
    pub emotions: BTreeMap<String, EmotionState>,
    pub focus: Option<FocusTarget>,
    pub active: Option<ActiveAction>,
    pub cooldowns: BTreeMap<String, f32>,
    pub pending_stimuli: Vec<PendingStimulus>,
    pub scan_timer: f32,
    pub social_cooldown: f32,
    pub wander_sequence: u64,
    /// Last audible stimulus origin remembered for investigation steps.
    pub last_noise: Option<[f32; 3]>,
    /// Last threatening stimulus origin remembered for flee steps.
    pub last_threat: Option<[f32; 3]>,
    pub warning: Option<String>,
}

impl MindAgent {
    pub(crate) fn new(node: SceneNodeId, entity: Uuid, profile_reference: String) -> Self {
        Self {
            entity,
            node,
            profile_reference,
            profile: None,
            actions: Vec::new(),
            emotions: BTreeMap::new(),
            focus: None,
            active: None,
            cooldowns: BTreeMap::new(),
            pending_stimuli: Vec::new(),
            scan_timer: 0.0,
            social_cooldown: 0.0,
            wander_sequence: 0,
            last_noise: None,
            last_threat: None,
            warning: None,
        }
    }

    pub(crate) fn initial_emotions(profile: &MindProfile) -> BTreeMap<String, EmotionState> {
        let mut emotions = BTreeMap::new();
        for channel in &profile.emotions {
            let baseline = if channel.min <= channel.max && channel.baseline.is_finite() {
                channel.baseline.clamp(channel.min, channel.max)
            } else if channel.baseline.is_finite() {
                channel.baseline
            } else {
                0.0
            };
            emotions.insert(
                channel.name.clone(),
                EmotionState {
                    value: baseline,
                    impulse_rate: 0.0,
                    impulse_remaining: 0.0,
                },
            );
        }
        emotions
    }

    pub(crate) fn is_active(&self) -> bool {
        self.profile.is_some()
    }

    pub(crate) fn active_action_name(&self) -> Option<String> {
        let active = self.active.as_ref()?;
        self.actions
            .get(active.index)
            .map(|action| action.name.clone())
    }

    pub(crate) fn view(&self) -> MindAgentView {
        let active_name = self.active_action_name();
        let emotions = self
            .emotions
            .iter()
            .map(|(name, state)| (name.clone(), state.value))
            .collect();
        let weights = self
            .profile
            .as_ref()
            .map(|profile| {
                profile
                    .emotions
                    .iter()
                    .map(|channel| (channel.name.clone(), channel.weight))
                    .collect()
            })
            .unwrap_or_default();
        let (action, step_index) = match (&self.active, &active_name) {
            (Some(active), Some(name)) => (Some(name.clone()), active.step_index),
            _ => (None, 0),
        };
        let cooldown = if let Some(name) = active_name.as_deref() {
            self.cooldowns.get(name).copied().unwrap_or(0.0)
        } else {
            self.cooldowns.values().copied().fold(0.0_f32, f32::max)
        };
        MindAgentView {
            uuid: self.entity,
            profile: self.profile_reference.clone(),
            profile_name: self
                .profile
                .as_ref()
                .map(|profile| profile.name.clone())
                .unwrap_or_default(),
            inert: self.profile.is_none(),
            emotions,
            weights,
            action,
            step_index,
            focus: self.focus.as_ref().map(|focus| focus.entity),
            cooldown,
            cooldowns: self.cooldowns.clone(),
            warning: self.warning.clone(),
        }
    }
}
