//! External commands accepted by the RafMind runtime.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Command sent by the world or scripts to the RafMind runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MindCommand {
    /// Emit a spatial stimulus that agents can appraise.
    EmitStimulus {
        /// Stimulus kind matched case-insensitively by appraisal rules.
        kind: String,
        /// Stimulus magnitude; finite and typically positive.
        strength: f32,
        /// Stimulus origin in scene coordinates.
        position: [f32; 3],
        /// Optional emitting entity UUID.
        #[serde(default)]
        source: Option<Uuid>,
        /// Delivery radius from `position`. Zero means no explicit radius:
        /// delivery falls back to each agent's `hearing_radius`; positive
        /// radii cap delivery, with sound/alarm still capped by hearing.
        radius: f32,
    },
    /// Force a specific action on one agent, bypassing utility and cooldown.
    ForceAction {
        /// Target agent entity UUID.
        actor: Uuid,
        /// Action name present in the agent's action library.
        action: String,
    },
    /// Clear pending stimuli queued for one agent.
    ClearStimuli {
        /// Target agent entity UUID.
        actor: Uuid,
    },
}
