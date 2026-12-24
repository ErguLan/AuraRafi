//! Script execution backends.
//!
//! Each backend bridges a different scripting language/paradigm to the
//! shared Host API:
//! - `rhai_backend`: Tier 1, primary scripting language (sandboxed, pure Rust).
//! - `wasm_backend`: optional Tier 2 provider boundary, disabled by default.
//! - `wasm_contract`: compiler/executor contracts, without implementations.
//! - `wasm_host`: scoped typed imports delegating to the shared Host API.
//! - `node_backend`: Tier 3, visual node graph executor wired to Host API.

pub mod node_backend;
pub mod rhai_backend;
mod rhai_billboard_api;
mod rhai_behavior_api;
mod rhai_environment_api;
mod rhai_material_api;
mod rhai_mind_api;
mod rhai_motion_api;
mod rhai_navigation_api;
mod rhai_particle_api;
mod rhai_physics_api;
mod rhai_quality_api;
mod rhai_scene_api;
mod rhai_services_api;
mod rhai_ui_api;
mod rhai_vehicle_api;
pub mod wasm_backend;
pub mod wasm_contract;
pub mod wasm_host;

use crate::errors::ScriptError;
use crate::value::ScriptValue;

/// The language a script is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptTier {
    Rhai,
    Wasm,
    Nodes,
}

impl ScriptTier {
    pub fn label(self) -> &'static str {
        match self {
            Self::Rhai => "Rhai",
            Self::Wasm => "WASM Native Module",
            Self::Nodes => "Visual Nodes",
        }
    }
}

/// Result of loading a script for execution.
#[derive(Debug)]
pub struct LoadedScript {
    pub tier: ScriptTier,
    pub path: String,
    pub has_on_start: bool,
    pub has_on_update: bool,
    pub has_on_destroy: bool,
}

/// Severity attached to one line of script output.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScriptLogLevel {
    #[default]
    Info,
    Warning,
    Error,
}

/// One structured script log line.
///
/// The backend records severity without knowing which console will render it.
/// The runtime attaches the script path and hook before publishing it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptLogEntry {
    pub level: ScriptLogLevel,
    pub message: String,
}

impl ScriptLogEntry {
    pub fn info(message: impl Into<String>) -> Self {
        Self {
            level: ScriptLogLevel::Info,
            message: message.into(),
        }
    }

    pub fn warning(message: impl Into<String>) -> Self {
        Self {
            level: ScriptLogLevel::Warning,
            message: message.into(),
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            level: ScriptLogLevel::Error,
            message: message.into(),
        }
    }
}

/// Result of executing a script for one frame.
#[derive(Debug, Clone, Default)]
pub struct ExecutionResult {
    pub logs: Vec<ScriptLogEntry>,
    pub errors: Vec<String>,
    pub success: bool,
}

impl ExecutionResult {
    pub fn ok() -> Self {
        Self {
            logs: Vec::new(),
            errors: Vec::new(),
            success: true,
        }
    }

    pub fn error(msg: impl Into<String>) -> Self {
        Self {
            logs: Vec::new(),
            errors: vec![msg.into()],
            success: false,
        }
    }

    pub fn from_error(error: &ScriptError) -> Self {
        Self::error(error.to_string())
    }
}

/// A value returned from a script function call.
pub type ScriptReturn = ScriptValue;
mod rhai_joint_api;
mod rhai_inventory_api;
