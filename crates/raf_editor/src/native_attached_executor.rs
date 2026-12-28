//! CLI/MCP attached-command boundary for the native editor.
//!
//! Attached authoring commands enter through the same domain command gateway
//! used by the native editor. This module owns only transport adaptation and
//! revision responses; document mutation remains in the domain controllers.

pub(crate) mod batch;
mod documents;
mod performance;
mod project_settings;
mod runtime;
mod runtime_checks;
mod sessions;
mod tasks;
mod viewport_capture;

use self::runtime_checks::RuntimeCaptureChecks;
use raf_core::agent_context::{self, AgentObservationResult};
use raf_core::capabilities::{CapabilityCatalog, CapabilityDefinition};
use raf_core::config::EngineSettings;
use raf_core::i18n::t;
use raf_core::performance::{
    BenchmarkPhase, BenchmarkProject, BenchmarkStore, PerformanceEnvironment,
    DEFAULT_WINDOW_SECONDS,
};
use raf_core::project::{Project, ProjectType};
use raf_core::scene::ParticleQuality;
use raf_core::scene::{SceneGraph, SceneNodeId};
use raf_core::session::{ProjectSession, ProjectSessionRegistry, SessionId};
use raf_core::{
    ArtifactRef, CommandEndpoint, CommandSource, EngineCommandRequest, EngineCommandResponse,
    Language, TransactionId, TransactionLedger, UndoToken,
};
use raf_runtime::manifest::{RuntimeHostSettings, RuntimeManifest};
use raf_runtime::{RuntimeControl, RuntimeStatus};
use serde_json::{json, Value};
use std::io::Read;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::agent_artifacts::capture_viewport_artifact;
use crate::agent_context::{resolve_target, AgentObservationContext};
use crate::agent_executor::{capture_request, capture_target_values};
use crate::agent_scene_capture::{capture_scene_angle, stitch_contact_sheet};
use crate::attached::{AttachedCommandHost, PendingAttachedCommand};
use crate::commands::game::{
    GameCommandContext, GameViewportPort, HeadlessGameViewportPort, SceneSelectionState,
};
use crate::commands::gateway::{response_from_output, CommandGateway, ParsedCommandExecutor};
use crate::commands::output::CommandOutput;
use crate::commands::parser::ParsedCommand;
use crate::commands::sessions::{SessionCommandContext, SessionCommandEvent};
use crate::electronics_controller::NativeElectronicsEditor;
use crate::native_editor_runtime::NativeEditorRuntime;
use crate::native_game_runtime::NativeRuntimeController;
use crate::native_project_controller::save_project_document;
use crate::native_runtime_log::{
    read_bounded_tail, resolve_player_executable, PlayerExecutableKind,
};
use crate::native_workbench::NativeGameWorkbench;
use crate::performance_telemetry;
use documents::{
    execute_attached_metadata, execute_attached_project_save, execute_attached_undo,
    is_attached_undo_command, is_editor_history_command, is_gameplay_audit_command,
    is_project_save_command, is_viewport_capture_command, is_visual_review_command,
};
use performance::{execute_attached_performance, graphics_status, is_performance_command};
pub(super) use project_settings::apply_project_settings_patch;
use project_settings::project_settings_patch_is_object;
use runtime::{defer_headless_runtime, execute_attached_runtime};
pub(crate) use runtime::{
    runtime_state_value, submit_headless_capture, RuntimeCaptureTicket,
};
pub(crate) use sessions::AttachedSessionSwitch;
use sessions::{
    execute_attached_session_activation, execute_attached_session_write, is_asset_admin_command,
    is_attached_session_activation_command, is_attached_session_write_command,
};
use tasks::{execute_attached_task, execute_attached_visual_review, is_task_command};
use viewport_capture::execute_attached_viewport_capture;

mod asset_admin;
mod asset_references;
mod command_parsing;
mod electronic_ui;
mod executor_ports;
mod game_executors;
mod lighting_bake;
mod metadata;
mod navigation;
mod poll;
mod runtime_jobs;
mod settings_commands;
mod status;
mod terrain;
mod workspace;

use asset_admin::*;
use command_parsing::*;
use executor_ports::*;
use lighting_bake::*;
use metadata::*;
use navigation::*;
use runtime_jobs::*;
use settings_commands::*;
use status::*;
use terrain::*;
use workspace::*;

pub(crate) use asset_references::asset_scene_references;
pub(crate) use electronic_ui::execute_native_ui_intent;
pub(crate) use executor_ports::AttachedPollResult;
pub(crate) use poll::poll_attached_commands;

#[cfg(test)]
mod tests;
