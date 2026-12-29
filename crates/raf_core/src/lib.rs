//! # raf_core
//!
//! Core engine module for AuraRafi. Provides the foundational systems:
//! - **ECS**: Entity Component System via hecs
//! - **Scene**: Scene graph with parent-child transform hierarchy
//! - **Command**: Command bus for undo/redo and AI tool-calling
//! - **Event**: Pub/sub event system for decoupled communication
//! - **Config**: Engine settings (theme, language, performance)
//! - **Project**: Project management (create, load, save)
//! - **WorldState**: Lightweight game world snapshot for AI observation
//! - **HotReload**: Polling-based file watcher for live project updates

pub mod agent_context;
pub mod agent_contract;
pub mod agent_task;
pub mod ai;
pub mod capabilities;
pub mod engine_features;
pub mod collab;
pub mod command;
pub mod command_budget;
pub mod command_protocol;
pub mod config;
pub mod ecs;
pub mod environment;
pub mod event;
pub mod hardware;
pub mod hot_reload;
pub mod i18n;
pub mod input;
pub mod ipc;
pub mod mind;
pub mod motion;
pub mod performance;
pub mod project;
pub mod project_store;
pub mod runtime_config;
pub mod save_system;
pub mod scene;
pub mod session;
pub mod terrain;
pub mod transaction;
pub mod units;
pub mod world_state;

pub use agent_task::{
    AgentTaskEvent, AgentTaskHandle, AgentTaskId, AgentTaskManager, AgentTaskProgress,
    AgentTaskSnapshot, AgentTaskStatus,
};
pub use capabilities::{CapabilityCatalog, CapabilityDefinition, CapabilityParameter};
/// Re-export commonly used types at the crate root.
pub use command::{Command, CommandBus, CommandId};
pub use command_protocol::{
    decode_line, encode_line, serve_lines, CommandEndpoint, CommandSource, EngineCommandRequest,
    EngineCommandResponse, IpcEndpoint, COMMAND_PROTOCOL_VERSION, MAX_COMMAND_FRAME_BYTES,
};
pub use config::{EngineSettings, Language, RenderQuality, TargetPlatform, Theme};
pub use ecs::world::GameWorld;
pub use event::{EventBus, EventId};
pub use hot_reload::{FileChange, HotReloadConfig, HotReloadState, WatchCategory};
pub use input::{
    CaptureMode, InputKey, InputKeySet, InputModifiers, InputOwner, InputRegionId, InputRouter,
    InputSnapshot, PointerButton, PointerButtonSet, PointerCapture,
};
pub use ipc::{
    decode_frame, encode_frame, validate_hello, AttachHello, AttachWelcome, EndpointDescriptor,
    IpcFrame, ATTACH_DESCRIPTOR_FILE, ATTACH_DIRECTORY, ATTACH_PROTOCOL_VERSION,
};
pub use project::{Project, ProjectType};
pub use scene::{
    BillboardAsset, BillboardComponent, NodeColor, ParticlePlayback, ParticlePreviewSettings,
    ParticleQuality, ParticleRuntimeSettings, ParticleSystemComponent, Primitive, SceneGraph,
    SceneNode, SceneNodeId, WorldTransformCache,
};
pub use transaction::{
    ArtifactRef, ExecutionBudget, Revision, TransactionId, TransactionLedger, TransactionRecord,
    UndoToken, VerificationSummary,
};
pub use world_state::{Weather, WorldState, WorldTime};
