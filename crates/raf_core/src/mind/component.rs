//! Scene component attaching a RafMind profile to a node.

use serde::{Deserialize, Serialize};

/// Marks a scene node as a RafMind agent and references its profile asset.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MindComponent {
    /// Project-relative `.rafmind` profile reference below `assets/`.
    pub profile: String,
}

impl MindComponent {
    /// Create a component referencing a profile asset path.
    pub fn new(profile: impl Into<String>) -> Self {
        Self {
            profile: profile.into(),
        }
    }

    /// True when the component names a non-empty profile reference.
    pub fn is_configured(&self) -> bool {
        !self.profile.trim().is_empty()
    }
}
