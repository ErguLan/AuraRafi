//! Pilot real-time harness.
//!
//! Pilot is the editor's real-time world operator: it streams provider output,
//! starts tool calls as soon as their arguments are complete, and hands each
//! action to the editor for catalog execution, risk holds and presence. It
//! lives inside raf_ai rather than a separate crate because it is another AI
//! execution mode over the same provider client and the same command kernel.

pub mod studio;
mod session;
mod tools;
mod types;

pub use session::PilotSession;
pub use tools::{command_hints, pilot_tools, system_prompt};
pub use types::{
    PilotActionLogEntry, PilotEvent, PilotMode, PilotPhase, PilotRisk, PilotToolRequest,
    TOOL_PILOT_COMMAND, TOOL_PILOT_GUIDE, TOOL_PILOT_PLAY_INPUT, TOOL_PILOT_QUERY,
    TOOL_PILOT_STUDIO,
    PILOT_MAX_GUIDE_ANNOTATIONS, PILOT_MAX_INTENT_CHARS, PILOT_MAX_PLAY_HORIZON_TICKS,
};
