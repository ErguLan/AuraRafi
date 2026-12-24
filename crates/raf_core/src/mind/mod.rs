//! RafMind pure data model.
//!
//! This module owns data-driven profiles, action libraries, scene components,
//! commands, and events. Filesystem loading lives in
//! `raf_assets::mind_asset`; simulation lives in `raf_runtime::mind`.
//! Validation here is deterministic and performs no I/O.

mod action;
mod command;
mod component;
mod event;
mod profile;
mod validation;

#[cfg(test)]
mod tests;

pub use action::{
    MindAction, MindActionsDocument, MindStep, MindStepKind, MAX_MIND_WANDER_RADIUS,
};
pub use command::MindCommand;
pub use component::MindComponent;
pub use event::MindEvent;
pub use profile::{
    AppraisalRule, EmotionChannelProfile, MindDocumentMetadata, MindProfile, MindProfileDocument,
};

/// Current document schema version for `.rafmind` and `.rafaction` files.
pub const MIND_FORMAT_VERSION: u32 = 1;
/// Hard cap for one mind asset reference stored in a profile or scene node.
pub const MAX_MIND_REFERENCE_BYTES: usize = 512;
/// Upper bound for one subjective emotion channel weight.
pub const MAX_MIND_EMOTION_WEIGHT: f32 = 8.0;
