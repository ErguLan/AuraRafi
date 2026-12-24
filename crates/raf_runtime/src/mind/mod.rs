//! Standalone RafMind runtime.
//!
//! The runtime consumes scene nodes carrying `raf_core::mind::MindComponent`,
//! loads profiles and action libraries through `raf_assets::mind_asset`, and
//! drives generic data-driven actions through scene node transforms and
//! variables. It performs no physics queries and never panics on missing
//! assets or actions.

mod agent;
mod appraisal;
mod executor;
mod perception;
mod runtime;
#[cfg(test)]
mod tests;

pub use agent::MindAgentView;
pub use runtime::MindRuntime;
