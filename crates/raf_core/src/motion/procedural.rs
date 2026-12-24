//! Procedural body profiles and asset documents for IK, grip and avoidance.
//!
//! Joint names in a chain are child-node names relative to the actor, ordered
//! from root to tip. Base transforms are captured by the runtime when a body is
//! bound so procedural layers can compose over authored rest poses.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Only schema version understood by this build.
pub const BODY_DOCUMENT_VERSION: u32 = 1;
/// Maximum bytes for a profile, chain, socket or node name.
pub const MAX_BODY_NAME_BYTES: usize = 128;
/// Maximum chains per body profile.
pub const MAX_BODY_CHAINS: usize = 64;
/// Maximum joints per chain, root and tip included.
pub const MAX_BODY_CHAIN_JOINTS: usize = 16;
/// Maximum nodes in the look chain.
pub const MAX_BODY_LOOK_NODES: usize = 16;
/// Maximum nodes in the lean chain.
pub const MAX_BODY_LEAN_NODES: usize = 8;
/// Maximum grip sockets per body profile.
pub const MAX_BODY_SOCKETS: usize = 64;

/// Serializable versioned .rafbody document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BodyProfileDocument {
    pub format_version: u32,
    pub body: BodyProfile,
}

impl BodyProfileDocument {
    pub fn new(body: BodyProfile) -> Self {
        Self {
            format_version: BODY_DOCUMENT_VERSION,
            body,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.format_version != BODY_DOCUMENT_VERSION {
            return Err(format!(
                "Unsupported body document version {}; this build reads version {BODY_DOCUMENT_VERSION}.",
                self.format_version
            ));
        }
        self.body.validate()
    }
}

/// Data-driven procedural body description.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BodyProfile {
    pub name: String,
    #[serde(default)]
    pub chains: Vec<BodyChain>,
    #[serde(default)]
    pub look_chain: Vec<String>,
    #[serde(default)]
    pub lean_chain: Vec<String>,
    #[serde(default)]
    pub sockets: Vec<GripSocket>,
}

impl BodyProfile {
    pub fn chain(&self, name: &str) -> Option<&BodyChain> {
        self.chains.iter().find(|chain| chain.name == name)
    }

    pub fn socket(&self, name: &str) -> Option<&GripSocket> {
        self.sockets.iter().find(|socket| socket.name == name)
    }

    /// Validate names, uniqueness, limits, pole hints and finite values.
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() || self.name.len() > MAX_BODY_NAME_BYTES {
            return Err(format!(
                "Body profile name must be 1..={MAX_BODY_NAME_BYTES} bytes."
            ));
        }
        if self.chains.len() > MAX_BODY_CHAINS {
            return Err(format!(
                "Body profile exceeds the {MAX_BODY_CHAINS} chain limit."
            ));
        }
        let mut chain_names = HashSet::new();
        for chain in &self.chains {
            validate_name(&chain.name, "Body chain name")?;
            if !chain_names.insert(chain.name.as_str()) {
                return Err(format!("Duplicate body chain name '{}'.", chain.name));
            }
            if chain.joints.len() < 2 || chain.joints.len() > MAX_BODY_CHAIN_JOINTS {
                return Err(format!(
                    "Body chain '{}' needs 2..={MAX_BODY_CHAIN_JOINTS} joints.",
                    chain.name
                ));
            }
            if chain.pole.iter().any(|value| !value.is_finite()) {
                return Err(format!(
                    "Body chain '{}' pole hint must contain finite values.",
                    chain.name
                ));
            }
            let mut joints = HashSet::new();
            for joint in &chain.joints {
                validate_name(joint, "Body chain joint name")?;
                if !joints.insert(joint.as_str()) {
                    return Err(format!(
                        "Body chain '{}' repeats joint '{}'.",
                        chain.name, joint
                    ));
                }
            }
        }
        validate_node_list(&self.look_chain, MAX_BODY_LOOK_NODES, "look chain")?;
        validate_node_list(&self.lean_chain, MAX_BODY_LEAN_NODES, "lean chain")?;
        if self.sockets.len() > MAX_BODY_SOCKETS {
            return Err(format!(
                "Body profile exceeds the {MAX_BODY_SOCKETS} socket limit."
            ));
        }
        let mut socket_names = HashSet::new();
        for socket in &self.sockets {
            validate_name(&socket.name, "Grip socket name")?;
            validate_name(&socket.node, "Grip socket node name")?;
            if !socket_names.insert(socket.name.as_str()) {
                return Err(format!("Duplicate grip socket name '{}'.", socket.name));
            }
        }
        Ok(())
    }
}

/// One IK chain root-to-tip with a local pole hint relative to the actor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BodyChain {
    pub name: String,
    pub joints: Vec<String>,
    pub pole: [f32; 3],
}

/// Named attachment point mapped to a child node name under the actor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GripSocket {
    pub name: String,
    pub node: String,
}

fn validate_name(value: &str, label: &str) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > MAX_BODY_NAME_BYTES {
        return Err(format!("{label} must be 1..={MAX_BODY_NAME_BYTES} bytes."));
    }
    Ok(())
}

fn validate_node_list(values: &[String], limit: usize, label: &str) -> Result<(), String> {
    if values.len() > limit {
        return Err(format!("Body {label} exceeds the {limit} node limit."));
    }
    let mut seen = HashSet::new();
    for value in values {
        validate_name(value, "Body node name")?;
        if !seen.insert(value.as_str()) {
            return Err(format!("Body {label} repeats node '{value}'."));
        }
    }
    Ok(())
}
