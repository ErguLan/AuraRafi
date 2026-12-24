//! Events emitted by RafMind actions for world and script consumers.

use serde::{Deserialize, Serialize};

/// Data-driven event returned by a running RafMind agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MindEvent {
    /// Event name authored in an `EmitEvent` action step.
    pub name: String,
    /// Free-form payload authored in the same step.
    pub payload: String,
}

impl MindEvent {
    /// Build an event from a name and payload.
    pub fn new(name: impl Into<String>, payload: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            payload: payload.into(),
        }
    }
}
