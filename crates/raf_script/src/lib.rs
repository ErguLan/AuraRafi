//! # raf_script
//!
//! The scripting runtime and Host API for AuraRafi.
//!
//! Three tiers of scripting share one Host API:
//! - **Tier 1 (Rhai)**: sandboxed, pure Rust, beginner-friendly. Primary language.
//! - **Tier 2 (WASM)**: native-performance modules compiled from C++/Rust/Zig.
//!   Dependency-free adapter contracts exist; no WASM executor ships in Play.
//! - **Tier 3 (Visual Nodes)**: no-code node graphs from `raf_nodes`.
//!   Supported Game graphs compile to Rhai and call the same Host API.
//!
//! All tiers call the same `ScriptContext` functions. No tier touches
//! `SceneGraph`, `InputState`, or audio internals directly.
//!
//! See `docs/SCRIPTING_INTERNALS.md` for the full architecture.

pub mod backends;
pub mod api_catalog;
pub mod behavior_api;
pub mod camera_api;
pub mod character_api;
pub mod environment_api;
pub mod errors;
pub mod host;
pub mod host_api;
pub mod joint_api;
pub mod ik_api;
pub mod inventory_api;
pub mod lifetime;
pub mod material_api;
pub mod mind_api;
pub mod motion_api;
pub mod navigation_api;
pub mod node_handle;
pub mod physics_api;
pub mod prelude;
pub mod quality_api;
pub mod query_api;
pub mod reference_analysis;
pub mod references;
pub mod runtime;
pub mod services;
pub mod terrain_api;
pub mod ui_api;
pub mod value;
pub mod vehicle_api;
pub mod view;
pub mod viewport_api;

pub use backends::{ExecutionResult, LoadedScript, ScriptLogEntry, ScriptLogLevel, ScriptTier};
pub use errors::{ScriptError, ScriptResult};
pub use host_api::{AudioCommand, AudioCommandQueue, InputSnapshot, ScriptContext, TimeInfo};
pub use node_handle::{NodeHandle, HOST_API_VERSION};
pub use runtime::{
    RhaiScriptRuntime, ScriptLoadProgress, ScriptRuntimeLog, ScriptRuntimeOptions,
    ScriptRuntimeReport,
};
pub use value::ScriptValue;

pub use prelude::*;
