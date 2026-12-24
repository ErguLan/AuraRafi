//! RafMotion core data model for AuraRafi.
//!
//! Motion is split into two layers:
//! - Timeline and UI motion: `.rafmotion` clips, tracks, events, tweens and
//!   pure easing/keyframe sampling.
//! - Procedural motion: `.rafbody` profiles with IK chains, look/lean chains,
//!   grip sockets and procedural commands.
//!
//! Validation and sampling are pure here; asset IO lives in `raf_assets` and
//! runtime application lives in `raf_runtime`.

pub mod command;
pub mod procedural;
pub mod timeline;

#[cfg(test)]
mod tests;

pub use command::{MotionCommand, ProceduralCommand};
pub use procedural::{
    BodyChain, BodyProfile, BodyProfileDocument, GripSocket, BODY_DOCUMENT_VERSION,
    MAX_BODY_CHAINS, MAX_BODY_CHAIN_JOINTS, MAX_BODY_LEAN_NODES, MAX_BODY_LOOK_NODES,
    MAX_BODY_NAME_BYTES, MAX_BODY_SOCKETS,
};
pub use timeline::{
    sample_easing, sample_track, MotionClip, MotionClipDocument, MotionEasing, MotionEvent,
    MotionKey, MotionTarget, MotionTrack, ENTITY_MOTION_PROPERTIES, MAX_MOTION_DURATION,
    MAX_MOTION_EVENTS, MAX_MOTION_KEYS, MAX_MOTION_NAME_BYTES, MAX_MOTION_PAYLOAD_BYTES,
    MAX_MOTION_PROPERTY_BYTES, MAX_MOTION_TRACKS, MOTION_DOCUMENT_VERSION, UI_MOTION_PROPERTIES,
};
