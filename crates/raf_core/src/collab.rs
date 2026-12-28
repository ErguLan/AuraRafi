//! Multi-agent collaboration primitives shared by the editor attach host,
//! CLI and MCP surfaces.
//!
//! The editor keeps one authoritative document and executes mutations on its
//! UI thread. This module coordinates several concurrent authoring agents
//! before commands are queued: agent presence, TTL resource leases, per-resource
//! comparison stamps, an audit journal and cursor-feed metadata. It owns no
//! scene, renderer or editor state and performs no file I/O.

use crate::command::CommandId;
use crate::command_protocol::{EngineCommandRequest, EngineCommandResponse};
use crate::transaction::Revision;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

pub const AGENT_TTL_MS: u64 = 120_000;
pub const DEFAULT_LEASE_TTL_MS: u64 = 60_000;
pub const MIN_LEASE_TTL_MS: u64 = 1_000;
pub const MAX_LEASE_TTL_MS: u64 = 3_600_000;
pub const MAX_AGENTS: usize = 256;
pub const MAX_LEASES: usize = 1_024;
pub const JOURNAL_CAPACITY: usize = 512;
pub const CURSOR_FEED_FILE: &str = "agent_cursor_feed.json";
pub const AGENT_CURSORS_OVERRIDE_FILE: &str = "agent_cursors.json";
pub const JOURNAL_SNAPSHOT_FILE: &str = "collab_journal.json";
pub const CURSOR_OVERLAY_FILE: &str = "cursor_overlay.json";

pub const CONTROL_COMMANDS: &[&str] = &[
    "agent.register",
    "agent.heartbeat",
    "agent.status",
    "agent.history",
    "agent.undo",
    "agent.cursors",
    "lease.acquire",
    "lease.renew",
    "lease.release",
    "lease.list",
    "journal.tail",
    "collab.status",
];

/// Current wall-clock time in milliseconds since Unix epoch.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// Optional identity supplied by CLI/MCP clients for an authoring agent.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentIdentity {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub harness: String,
    #[serde(default)]
    pub lane: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentRecord {
    pub id: String,
    pub number: u64,
    pub name: String,
    pub role: String,
    pub harness: String,
    #[serde(default)]
    pub lane: Option<String>,
    pub first_seen_ms: u64,
    pub last_seen_ms: u64,
    pub expires_at_ms: u64,
}

impl AgentRecord {
    pub fn state_at(&self, now_ms: u64) -> &'static str {
        if self.expires_at_ms > now_ms {
            "alive"
        } else {
            "expired"
        }
    }

    pub fn json_at(&self, now_ms: u64) -> Value {
        json!({
            "id": self.id,
            "number": self.number,
            "name": self.name,
            "role": self.role,
            "harness": self.harness,
            "lane": self.lane,
            "state": self.state_at(now_ms),
            "last_seen_ms": self.last_seen_ms,
            "expires_at_ms": self.expires_at_ms,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseMode {
    Read,
    Write,
}

impl LeaseMode {
    pub fn parse(raw: Option<&str>) -> Result<Self, String> {
        match raw.unwrap_or("write").trim().to_ascii_lowercase().as_str() {
            "" | "write" | "exclusive" => Ok(Self::Write),
            "read" | "shared" => Ok(Self::Read),
            other => Err(format!(
                "Unknown lease mode '{other}'. Expected write or read."
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResourceLease {
    pub token: String,
    pub resource: String,
    pub holder: String,
    pub mode: LeaseMode,
    pub lane: Option<String>,
    pub reason: String,
    pub ttl_ms: u64,
    pub acquired_at_ms: u64,
    pub expires_at_ms: u64,
}

impl ResourceLease {
    pub fn json_at(&self, now_ms: u64) -> Value {
        json!({
            "token": self.token,
            "resource": self.resource,
            "holder": self.holder,
            "agent_id": self.holder,
            "mode": self.mode.as_str(),
            "lane": self.lane,
            "reason": self.reason,
            "ttl_ms": self.ttl_ms,
            "acquired_at_ms": self.acquired_at_ms,
            "expires_at_ms": self.expires_at_ms,
            "active": self.expires_at_ms > now_ms,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResourceExpectation {
    pub resource: String,
    pub stamp: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResourceStamp {
    pub resource: String,
    pub stamp: u64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct CursorTarget {
    pub x: f32,
    pub y: f32,
}

impl CursorTarget {
    pub fn clamped(x: f32, y: f32) -> Self {
        let clamp = |value: f32| {
            if value.is_finite() {
                value.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        Self {
            x: clamp(x),
            y: clamp(y),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JournalEntry {
    pub seq: u64,
    pub at_ms: u64,
    pub agent_id: Option<String>,
    pub agent_number: Option<u64>,
    pub agent_name: Option<String>,
    pub harness: Option<String>,
    pub lane: Option<String>,
    pub command: String,
    pub ok: bool,
    pub changed: bool,
    pub revision: Revision,
    pub transaction_id: Option<String>,
    pub undo_token: Option<String>,
    pub summary: String,
    pub resources: Vec<String>,
    pub stamps: Vec<ResourceStamp>,
    pub cursor: Option<CursorTarget>,
}

impl JournalEntry {
    pub fn json(&self) -> Value {
        json!({
            "seq": self.seq,
            "at_ms": self.at_ms,
            "agent_id": self.agent_id,
            "number": self.agent_number,
            "agent_name": self.agent_name,
            "name": self.agent_name,
            "harness": self.harness,
            "lane": self.lane,
            "command": self.command,
            "ok": self.ok,
            "changed": self.changed,
            "revision": self.revision,
            "transaction_id": self.transaction_id,
            "undo_token": self.undo_token,
            "summary": self.summary,
            "resources": self.resources,
            "stamps": self.stamps,
            "cursor": self.cursor,
        })
    }
}

/// Owned input for one journal append.
#[derive(Debug, Clone)]
pub struct JournalInput {
    pub agent_id: Option<String>,
    pub lane: Option<String>,
    pub command: String,
    pub ok: bool,
    pub changed: bool,
    pub revision: Revision,
    pub summary: String,
    pub transaction_id: Option<String>,
    pub undo_token: Option<String>,
    pub resources: Vec<String>,
    pub stamps: Vec<ResourceStamp>,
    pub cursor: Option<CursorTarget>,
    pub now_ms: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CollabRejection {
    pub code: String,
    pub title: String,
    pub message: String,
    pub retryable: bool,
    pub data: Value,
}

impl CollabRejection {
    pub fn new(
        code: impl Into<String>,
        title: impl Into<String>,
        message: impl Into<String>,
        retryable: bool,
        data: Value,
    ) -> Self {
        Self {
            code: code.into(),
            title: title.into(),
            message: message.into(),
            retryable,
            data,
        }
    }

    pub fn into_response(self, id: CommandId) -> EngineCommandResponse {
        let mut response = EngineCommandResponse::error(id, self.title, self.message.clone());
        let mut object = match self.data {
            Value::Object(map) => map,
            Value::Null => Map::new(),
            other => {
                let mut map = Map::new();
                map.insert("detail".into(), other);
                map
            }
        };
        object.insert("error".into(), Value::String(self.code));
        object.insert("retryable".into(), Value::Bool(self.retryable));
        object.insert("message".into(), Value::String(self.message));
        response.data = Value::Object(object);
        response
    }
}

#[derive(Debug, Clone)]
pub struct CollabHub {
    agents: BTreeMap<String, AgentRecord>,
    leases: Vec<ResourceLease>,
    stamps: BTreeMap<String, u64>,
    next_stamp: u64,
    next_agent_number: u64,
    journal: VecDeque<JournalEntry>,
    next_seq: u64,
    transaction_owners: BTreeMap<String, String>,
    undo_owners: BTreeMap<String, String>,
    overlay_enabled: bool,
}

impl Default for CollabHub {
    fn default() -> Self {
        Self {
            agents: BTreeMap::new(),
            leases: Vec::new(),
            stamps: BTreeMap::new(),
            next_stamp: 0,
            next_agent_number: 0,
            journal: VecDeque::new(),
            next_seq: 0,
            transaction_owners: BTreeMap::new(),
            undo_owners: BTreeMap::new(),
            overlay_enabled: true,
        }
    }
}

fn param_str<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn param_u64(params: &Value, key: &str) -> Option<u64> {
    params.get(key).and_then(|value| {
        value.as_u64().or_else(|| {
            value
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(|v| v as u64)
        })
    })
}

fn param_bool(params: &Value, key: &str) -> Option<bool> {
    params.get(key).and_then(Value::as_bool)
}

fn normalize_command(name: &str) -> String {
    name.trim().trim_start_matches('/').to_ascii_lowercase()
}

/// Hierarchical resource matching: exact, trailing `*` wildcard, or a
/// directory/path prefix boundary (for example `asset:assets/textures`).
pub fn resource_covers(held: &str, requested: &str) -> bool {
    let held = held.trim();
    let requested = requested.trim();
    if held.is_empty() || requested.is_empty() {
        return false;
    }
    if held == requested {
        return true;
    }
    if let Some(prefix) = held.strip_suffix('*') {
        return requested.starts_with(prefix);
    }
    if let Some(rest) = requested.strip_prefix(held) {
        if let Some(next) = rest.chars().next() {
            return matches!(next, '/' | '.' | ':' | '>' | '-' | '_');
        }
    }
    false
}

pub fn resources_overlap(left: &str, right: &str) -> bool {
    resource_covers(left, right) || resource_covers(right, left)
}

/// Read-only or non-document commands that never require a write lease.
pub fn is_read_only_command(name: &str) -> bool {
    let name = normalize_command(name);
    const EXACT: &[&str] = &[
        "engine.status",
        "engine.context",
        "project.info",
        "project.path",
        "project.health",
        "workspace.describe",
        "scene.outline",
        "scene.digest",
        "scene.query",
        "scene.spatial_map",
        "scene.inspect",
        "scene.verify",
        "scene.design_audit",
        "scene.navigation_audit",
        "scene.visual_diff",
        "scene.visual_review",
        "scene.overlaps",
        "scene.diff",
        "selection.get",
        "assets.catalog",
        "assets.inspect",
        "scripts.catalog",
        "scripts.search",
        "script.validate",
        "session.list",
        "task.list",
        "task.get",
        "task.events",
        "viewport.capture",
        "lighting.inspect",
        "terrain.info",
        "terrain.debug",
        "capabilities.list",
        "capabilities.search",
    ];
    if EXACT.contains(&name.as_str()) {
        return true;
    }
    name.starts_with("runtime.")
        || name.starts_with("performance.")
        || name.starts_with("material.list")
        || name.starts_with("material.inspect")
        || name.starts_with("capabilities.")
}

pub fn is_control_command(name: &str) -> bool {
    let normalized = normalize_command(name);
    CONTROL_COMMANDS.contains(&normalized.as_str())
}

pub fn is_document_mutation(name: &str, dry_run: bool) -> bool {
    if dry_run {
        return false;
    }
    let normalized = normalize_command(name);
    !is_control_command(&normalized) && !is_read_only_command(&normalized)
}

fn clean_resource(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 512 {
        return None;
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(trimmed.to_string())
}

fn clean_path(raw: &str) -> String {
    raw.trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_string()
}

/// Infer the resources a command touches when the caller did not supply them.
pub fn infer_resources(request: &EngineCommandRequest, session_hint: Option<&str>) -> Vec<String> {
    let explicit: Vec<String> = request
        .resources
        .iter()
        .filter_map(|resource| clean_resource(resource))
        .collect();
    if !explicit.is_empty() {
        return explicit;
    }
    let name = normalize_command(&request.name);
    let params = &request.params;
    let session = request
        .session
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or(session_hint)
        .map(str::to_string)
        .unwrap_or_else(|| "*".to_string());
    let scene = || format!("scene:{session}:*");
    let mut resources = Vec::new();
    if name == "game.batch" || name == "scene.batch" {
        if let Some(operations) = params.get("operations").and_then(Value::as_array) {
            for operation in operations {
                let Some(op_name) = operation.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let op_params = operation.get("params").cloned().unwrap_or(Value::Null);
                let op_request = EngineCommandRequest::new(op_name, op_params, request.source);
                for resource in infer_resources(&op_request, Some(&session)) {
                    if !resources.contains(&resource) {
                        resources.push(resource);
                    }
                }
            }
        }
        if resources.is_empty() {
            resources.push(scene());
        }
        return resources;
    }
    if name.starts_with("ui.document.") {
        let doc = param_str(params, "path")
            .or_else(|| param_str(params, "doc"))
            .or_else(|| param_str(params, "document"))
            .or_else(|| param_str(params, "file"))
            .or_else(|| param_str(params, "id"))
            .map(clean_path)
            .unwrap_or_else(|| "*".to_string());
        resources.push(format!("ui:{session}:{doc}"));
        return resources;
    }
    if name.starts_with("script.") || name.starts_with("scripts.") {
        let file = param_str(params, "file")
            .or_else(|| param_str(params, "path"))
            .map(clean_path)
            .unwrap_or_else(|| "*".to_string());
        resources.push(format!("script:{file}"));
        return resources;
    }
    if name.starts_with("asset.")
        || name.starts_with("assets.")
        || name.starts_with("material.")
        || name.starts_with("particles.")
    {
        if name == "material.create_block" || name == "material.assign" {
            resources.push(scene());
            return resources;
        }
        let path = param_str(params, "path")
            .or_else(|| param_str(params, "file"))
            .or_else(|| param_str(params, "directory"))
            .map(clean_path)
            .unwrap_or_else(|| "*".to_string());
        resources.push(format!("asset:{path}"));
        return resources;
    }
    if name.starts_with("project.") {
        match name.as_str() {
            "project.settings.set" | "project.settings.reset" => {
                resources.push("project:settings".to_string())
            }
            _ => resources.push("project:documents".to_string()),
        }
        return resources;
    }
    if name.starts_with("session.") {
        if name == "session.create" || name == "session.duplicate" || name == "session.delete" {
            resources.push("project:documents".to_string());
        }
        let target = param_str(params, "session")
            .or_else(|| param_str(params, "id"))
            .or_else(|| param_str(params, "name"))
            .unwrap_or("*")
            .to_string();
        resources.push(format!("session:{target}"));
        return resources;
    }
    resources.push(scene());
    resources
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Deterministic fallback screen target for the optional agent cursor overlay.
pub fn cursor_for(command: &str, resources: &[String]) -> CursorTarget {
    let name = normalize_command(command);
    let seed = format!("{}|{}", name, resources.join(","));
    let hash = fnv1a(seed.as_bytes());
    let fx = ((hash >> 8) & 0xffff) as f32 / 65535.0;
    let fy = ((hash >> 32) & 0xffff) as f32 / 65535.0;
    let (x0, x1, y0, y1) = if name.starts_with("ui.") {
        (0.58, 0.92, 0.48, 0.88)
    } else if name.starts_with("script.")
        || name.starts_with("asset.")
        || name.starts_with("material.")
        || name.starts_with("particles.")
    {
        (0.06, 0.28, 0.22, 0.78)
    } else if name.starts_with("session.")
        || name.starts_with("project.")
        || name.starts_with("agent.")
        || name.starts_with("lease.")
    {
        (0.22, 0.78, 0.06, 0.22)
    } else {
        (0.26, 0.78, 0.22, 0.74)
    };
    CursorTarget::clamped(x0 + fx * (x1 - x0), y0 + fy * (y1 - y0))
}

fn rejection(
    code: &str,
    title: &str,
    message: String,
    retryable: bool,
    data: Value,
) -> CollabRejection {
    CollabRejection::new(code, title, message, retryable, data)
}

fn ok_response(
    id: CommandId,
    title: &str,
    lines: Vec<String>,
    data: Value,
) -> EngineCommandResponse {
    EngineCommandResponse {
        protocol: crate::COMMAND_PROTOCOL_VERSION,
        id,
        ok: true,
        changed: false,
        title: title.to_string(),
        lines,
        data,
        warnings: Vec::new(),
        diff: None,
        undo_available: false,
        revision: 0,
        transaction_id: None,
        undo_token: None,
        artifacts: Vec::new(),
        metrics: Value::Null,
        verification: None,
    }
}

impl CollabHub {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn overlay_enabled(&self) -> bool {
        self.overlay_enabled
    }

    pub fn set_overlay_enabled(&mut self, enabled: bool) {
        self.overlay_enabled = enabled;
    }

    pub fn purge_expired(&mut self, now_ms: u64) {
        self.leases.retain(|lease| lease.expires_at_ms > now_ms);
        if self.agents.len() > MAX_AGENTS {
            let mut expired: Vec<String> = self
                .agents
                .iter()
                .filter(|(_, agent)| agent.expires_at_ms <= now_ms)
                .map(|(id, _)| id.clone())
                .collect();
            for id in expired.drain(..) {
                self.agents.remove(&id);
            }
            while self.agents.len() > MAX_AGENTS {
                if let Some(oldest) = self
                    .agents
                    .iter()
                    .min_by_key(|(_, agent)| agent.last_seen_ms)
                    .map(|(id, _)| id.clone())
                {
                    self.agents.remove(&oldest);
                } else {
                    break;
                }
            }
        }
    }

    pub fn touch_agent(
        &mut self,
        identity: &AgentIdentity,
        harness_hint: Option<&str>,
        now_ms: u64,
    ) -> AgentRecord {
        self.purge_expired(now_ms);
        let mut id = identity.id.trim().to_string();
        if id.is_empty() {
            self.next_agent_number = self.next_agent_number.saturating_add(1);
            id = format!("agent-{}", self.next_agent_number);
        }
        let existing = self.agents.get(&id).cloned();
        let number = match existing.as_ref() {
            Some(record) => record.number,
            None => {
                if self.next_agent_number == 0 {
                    self.next_agent_number = 1;
                }
                let next = self.next_agent_number;
                self.next_agent_number = self.next_agent_number.saturating_add(1);
                next
            }
        };
        let name = if !identity.name.trim().is_empty() {
            identity.name.trim().to_string()
        } else if let Some(record) = existing.as_ref() {
            record.name.clone()
        } else {
            format!("Agent {number}")
        };
        let role = if !identity.role.trim().is_empty() {
            identity.role.trim().to_string()
        } else if let Some(record) = existing.as_ref() {
            record.role.clone()
        } else {
            "agent".to_string()
        };
        let harness = if !identity.harness.trim().is_empty() {
            identity.harness.trim().to_string()
        } else if let Some(record) = existing.as_ref() {
            if !record.harness.is_empty() {
                record.harness.clone()
            } else {
                harness_hint.unwrap_or("").trim().to_string()
            }
        } else {
            harness_hint.unwrap_or("").trim().to_string()
        };
        let lane = identity
            .lane
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| existing.as_ref().and_then(|record| record.lane.clone()));
        let record = AgentRecord {
            id: id.clone(),
            number,
            name,
            role,
            harness,
            lane,
            first_seen_ms: existing.as_ref().map(|r| r.first_seen_ms).unwrap_or(now_ms),
            last_seen_ms: now_ms,
            expires_at_ms: now_ms.saturating_add(AGENT_TTL_MS),
        };
        self.agents.insert(id, record.clone());
        record
    }

    pub fn ensure_agent(&mut self, agent_id: &str, now_ms: u64) -> AgentRecord {
        if let Some(record) = self.agents.get(agent_id).cloned() {
            if record.expires_at_ms > now_ms {
                return record;
            }
        }
        let identity = AgentIdentity {
            id: agent_id.to_string(),
            ..AgentIdentity::default()
        };
        self.touch_agent(&identity, None, now_ms)
    }

    pub fn agent(&self, agent_id: &str) -> Option<&AgentRecord> {
        self.agents.get(agent_id)
    }

    /// Removes a local built-in agent identity immediately (used when a Pilot
    /// session closes) instead of waiting for its presence TTL to expire.
    pub fn remove_agent(&mut self, agent_id: &str) -> bool {
        self.agents.remove(agent_id).is_some()
    }

    pub fn active_agents(&self, now_ms: u64) -> Vec<AgentRecord> {
        let mut agents: Vec<AgentRecord> = self
            .agents
            .values()
            .filter(|agent| agent.expires_at_ms > now_ms)
            .cloned()
            .collect();
        agents.sort_by_key(|agent| agent.number);
        agents
    }

    pub fn agents_json(&self, now_ms: u64, all: bool) -> Vec<Value> {
        let mut agents: Vec<AgentRecord> = self.agents.values().cloned().collect();
        agents.sort_by_key(|agent| agent.number);
        agents
            .into_iter()
            .filter(|agent| all || agent.expires_at_ms > now_ms)
            .map(|agent| agent.json_at(now_ms))
            .collect()
    }

    pub fn active_leases(&self, now_ms: u64) -> Vec<ResourceLease> {
        self.leases
            .iter()
            .filter(|lease| lease.expires_at_ms > now_ms)
            .cloned()
            .collect()
    }

    pub fn lease_acquire(
        &mut self,
        agent_id: &str,
        lane: Option<&str>,
        params: &Value,
        now_ms: u64,
    ) -> Result<ResourceLease, CollabRejection> {
        self.purge_expired(now_ms);
        self.ensure_agent(agent_id, now_ms);
        let raw_resource = param_str(params, "resource").or_else(|| param_str(params, "name"));
        let Some(raw_resource) = raw_resource else {
            return Err(rejection(
                "invalid_resource",
                "Lease request",
                "lease.acquire requires a resource such as scene:Main:* or asset:assets/textures."
                    .to_string(),
                false,
                json!({"error": "invalid_resource"}),
            ));
        };
        let Some(resource) = clean_resource(raw_resource) else {
            return Err(rejection(
                "invalid_resource",
                "Lease request",
                "The requested lease resource is empty or invalid.".to_string(),
                false,
                json!({"resource": raw_resource}),
            ));
        };
        let mode = LeaseMode::parse(param_str(params, "mode")).map_err(|error| {
            rejection(
                "invalid_mode",
                "Lease request",
                error,
                false,
                json!({"resource": resource}),
            )
        })?;
        let ttl_ms = param_u64(params, "ttl_ms")
            .unwrap_or(DEFAULT_LEASE_TTL_MS)
            .clamp(MIN_LEASE_TTL_MS, MAX_LEASE_TTL_MS);
        let reason = param_str(params, "reason").unwrap_or("").to_string();
        let lane = lane
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);

        let mut holders = Vec::new();
        for lease in &self.leases {
            if lease.expires_at_ms <= now_ms || lease.holder == agent_id {
                continue;
            }
            if resources_overlap(&lease.resource, &resource)
                && (lease.mode == LeaseMode::Write || mode == LeaseMode::Write)
            {
                holders.push(lease.json_at(now_ms));
            }
        }
        if !holders.is_empty() {
            return Err(rejection(
                "lease_conflict",
                "Lease conflict",
                format!(
                    "Resource '{resource}' is held by another agent ({} active conflicting lease(s)).",
                    holders.len()
                ),
                true,
                json!({"resource": resource, "mode": mode.as_str(), "holders": holders}),
            ));
        }
        if let Some(existing) = self.leases.iter_mut().find(|lease| {
            lease.holder == agent_id && lease.resource == resource && lease.mode == mode
        }) {
            existing.ttl_ms = ttl_ms;
            existing.expires_at_ms = now_ms.saturating_add(ttl_ms);
            if !reason.is_empty() {
                existing.reason = reason;
            }
            if lane.is_some() {
                existing.lane = lane;
            }
            return Ok(existing.clone());
        }
        if self.leases.len() >= MAX_LEASES {
            self.purge_expired(now_ms);
            if self.leases.len() >= MAX_LEASES {
                return Err(rejection(
                    "lease_capacity",
                    "Lease request",
                    "The active lease table is full.".to_string(),
                    true,
                    json!({"max_leases": MAX_LEASES}),
                ));
            }
        }
        let lease = ResourceLease {
            token: format!("lease-{}", Uuid::new_v4()),
            resource,
            holder: agent_id.to_string(),
            mode,
            lane,
            reason,
            ttl_ms,
            acquired_at_ms: now_ms,
            expires_at_ms: now_ms.saturating_add(ttl_ms),
        };
        self.leases.push(lease.clone());
        Ok(lease)
    }

    fn find_agent_lease_index(
        &self,
        agent_id: &str,
        params: &Value,
        now_ms: u64,
    ) -> Result<usize, CollabRejection> {
        let token = param_str(params, "token");
        let resource = param_str(params, "resource");
        let Some(index) = self.leases.iter().position(|lease| {
            lease.expires_at_ms > now_ms
                && ((token.is_some() && Some(lease.token.as_str()) == token)
                    || (token.is_none()
                        && resource.is_some()
                        && Some(lease.resource.as_str()) == resource))
        }) else {
            return Err(rejection(
                "lease_not_found",
                "Lease",
                "No active lease matches the supplied token or resource.".to_string(),
                false,
                json!({"token": token, "resource": resource}),
            ));
        };
        if self.leases[index].holder != agent_id {
            return Err(rejection(
                "lease_forbidden",
                "Lease",
                format!(
                    "Lease '{}' belongs to another agent.",
                    self.leases[index].resource
                ),
                false,
                json!({"lease": self.leases[index].json_at(now_ms)}),
            ));
        }
        Ok(index)
    }

    pub fn lease_renew(
        &mut self,
        agent_id: &str,
        params: &Value,
        now_ms: u64,
    ) -> Result<ResourceLease, CollabRejection> {
        self.purge_expired(now_ms);
        self.ensure_agent(agent_id, now_ms);
        let index = self.find_agent_lease_index(agent_id, params, now_ms)?;
        let current = self.leases[index].clone();
        let ttl_ms = param_u64(params, "ttl_ms")
            .unwrap_or(current.ttl_ms)
            .clamp(MIN_LEASE_TTL_MS, MAX_LEASE_TTL_MS);
        let lease = &mut self.leases[index];
        lease.ttl_ms = ttl_ms;
        lease.expires_at_ms = now_ms.saturating_add(ttl_ms);
        Ok(lease.clone())
    }

    pub fn lease_release(
        &mut self,
        agent_id: &str,
        params: &Value,
        now_ms: u64,
    ) -> Result<Vec<ResourceLease>, CollabRejection> {
        self.purge_expired(now_ms);
        if param_bool(params, "all").unwrap_or(false) {
            let released: Vec<ResourceLease> = self
                .leases
                .iter()
                .filter(|lease| lease.holder == agent_id)
                .cloned()
                .collect();
            self.leases.retain(|lease| lease.holder != agent_id);
            return Ok(released);
        }
        let index = self.find_agent_lease_index(agent_id, params, now_ms)?;
        Ok(vec![self.leases.remove(index)])
    }

    pub fn leases_for(&self, agent_id: &str, now_ms: u64) -> Vec<ResourceLease> {
        self.leases
            .iter()
            .filter(|lease| lease.expires_at_ms > now_ms && lease.holder == agent_id)
            .cloned()
            .collect()
    }

    pub fn check_write_leases(
        &mut self,
        agent_id: &str,
        resources: &[String],
        now_ms: u64,
    ) -> Result<(), CollabRejection> {
        self.purge_expired(now_ms);
        let mut missing = Vec::new();
        let mut holders = Vec::new();
        for resource in resources {
            let Some(resource) = clean_resource(resource) else {
                continue;
            };
            let covered = self.leases.iter().any(|lease| {
                lease.expires_at_ms > now_ms
                    && lease.holder == agent_id
                    && lease.mode == LeaseMode::Write
                    && resource_covers(&lease.resource, &resource)
            });
            if covered {
                continue;
            }
            missing.push(resource.clone());
            for lease in &self.leases {
                if lease.expires_at_ms > now_ms
                    && lease.holder != agent_id
                    && lease.mode == LeaseMode::Write
                    && resources_overlap(&lease.resource, &resource)
                {
                    let json = lease.json_at(now_ms);
                    if !holders.contains(&json) {
                        holders.push(json);
                    }
                }
            }
        }
        if missing.is_empty() {
            return Ok(());
        }
        let hint = format!(
            "Acquire a write lease first: raf lease acquire '{}' --agent {} --ttl-ms 60000",
            missing
                .first()
                .cloned()
                .unwrap_or_else(|| "scene:Main:*".to_string()),
            agent_id
        );
        Err(rejection(
            "lease_required",
            "Write lease required",
            format!(
                "Agent '{agent_id}' has no active write lease covering: {}. {hint}",
                missing.join(", ")
            ),
            true,
            json!({
                "agent": agent_id,
                "missing": missing,
                "holders": holders,
                "hint": hint,
            }),
        ))
    }

    pub fn stamp_for(&self, resource: &str) -> u64 {
        self.stamps.get(resource.trim()).copied().unwrap_or(0)
    }

    pub fn check_expected_resources(
        &mut self,
        agent_id: Option<&str>,
        expectations: &[ResourceExpectation],
        now_ms: u64,
    ) -> Result<(), CollabRejection> {
        self.purge_expired(now_ms);
        let mut mismatches = Vec::new();
        for expectation in expectations {
            let resource = expectation.resource.trim();
            if resource.is_empty() {
                continue;
            }
            let current = self.stamp_for(resource);
            if current != expectation.stamp {
                let holders: Vec<Value> = self
                    .leases
                    .iter()
                    .filter(|lease| {
                        lease.expires_at_ms > now_ms
                            && Some(lease.holder.as_str()) != agent_id
                            && resources_overlap(&lease.resource, resource)
                    })
                    .map(|lease| lease.json_at(now_ms))
                    .collect();
                mismatches.push(json!({
                    "resource": resource,
                    "expected": expectation.stamp,
                    "current": current,
                    "holders": holders,
                }));
            }
        }
        if mismatches.is_empty() {
            return Ok(());
        }
        let first = mismatches.first().cloned().unwrap_or(Value::Null);
        Err(rejection(
            "resource_conflict",
            "Resource conflict",
            format!(
                "{} resource stamp(s) changed since the agent read them. Refresh and retry.",
                mismatches.len()
            ),
            true,
            json!({"mismatches": mismatches, "first": first}),
        ))
    }

    pub fn apply_success(&mut self, resources: &[String], now_ms: u64) -> Vec<ResourceStamp> {
        self.purge_expired(now_ms);
        let mut stamps = Vec::new();
        for resource in resources {
            let Some(resource) = clean_resource(resource) else {
                continue;
            };
            if stamps
                .iter()
                .any(|stamp: &ResourceStamp| stamp.resource == resource)
            {
                continue;
            }
            self.next_stamp = self.next_stamp.saturating_add(1);
            let stamp = self.next_stamp;
            self.stamps.insert(resource.clone(), stamp);
            stamps.push(ResourceStamp { resource, stamp });
        }
        stamps
    }

    pub fn record_journal(&mut self, input: JournalInput) -> JournalEntry {
        let agent = input
            .agent_id
            .as_deref()
            .and_then(|id| self.agents.get(id))
            .cloned();
        self.next_seq = self.next_seq.saturating_add(1);
        let entry = JournalEntry {
            seq: self.next_seq,
            at_ms: input.now_ms,
            agent_id: input.agent_id.clone(),
            agent_number: agent.as_ref().map(|a| a.number),
            agent_name: agent.as_ref().map(|a| a.name.clone()),
            harness: agent
                .as_ref()
                .map(|a| a.harness.clone())
                .filter(|value| !value.is_empty()),
            lane: input
                .lane
                .or_else(|| agent.as_ref().and_then(|a| a.lane.clone())),
            command: input.command,
            ok: input.ok,
            changed: input.changed,
            revision: input.revision,
            transaction_id: input.transaction_id.clone(),
            undo_token: input.undo_token.clone(),
            summary: input.summary.chars().take(400).collect(),
            resources: input.resources,
            stamps: input.stamps,
            cursor: input.cursor,
        };
        if entry.ok {
            if let Some(agent_id) = entry.agent_id.as_ref() {
                if let Some(tx) = entry.transaction_id.as_ref() {
                    self.transaction_owners.insert(tx.clone(), agent_id.clone());
                }
                if let Some(token) = entry.undo_token.as_ref() {
                    self.undo_owners.insert(token.clone(), agent_id.clone());
                }
            }
        }
        self.journal.push_back(entry.clone());
        while self.journal.len() > JOURNAL_CAPACITY {
            self.journal.pop_front();
        }
        entry
    }

    pub fn journal_tail(
        &self,
        since_seq: Option<u64>,
        limit: usize,
        agent_filter: Option<&str>,
    ) -> Vec<JournalEntry> {
        let limit = limit.clamp(1, 200);
        let mut entries: Vec<&JournalEntry> = self
            .journal
            .iter()
            .filter(|entry| {
                agent_filter.is_none_or(|agent| entry.agent_id.as_deref() == Some(agent))
                    && since_seq.is_none_or(|since| entry.seq > since)
            })
            .collect();
        if since_seq.is_none() && entries.len() > limit {
            entries = entries.split_off(entries.len() - limit);
        }
        entries.into_iter().take(limit).cloned().collect()
    }

    pub fn latest_seq(&self) -> u64 {
        self.next_seq
    }

    pub fn journal_len(&self) -> usize {
        self.journal.len()
    }

    pub fn undo_owner_for_token(&self, token: &str) -> Option<&str> {
        self.undo_owners.get(token).map(String::as_str)
    }

    pub fn undo_owner_for_transaction(&self, transaction: &str) -> Option<&str> {
        self.transaction_owners.get(transaction).map(String::as_str)
    }

    pub fn last_undo_token_for_agent(&self, agent_id: &str) -> Option<String> {
        self.journal
            .iter()
            .rev()
            .find(|entry| {
                entry.agent_id.as_deref() == Some(agent_id)
                    && entry.ok
                    && entry.changed
                    && entry.undo_token.as_ref().is_some_and(|token| {
                        self.undo_owners.get(token).map(String::as_str) == Some(agent_id)
                    })
            })
            .and_then(|entry| entry.undo_token.clone())
    }

    pub fn forget_undo_token(&mut self, token: &str) {
        self.undo_owners.remove(token);
    }

    pub fn journal_snapshot_json(&self, max_entries: usize) -> Value {
        let entries: Vec<Value> = self
            .journal
            .iter()
            .rev()
            .take(max_entries)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(JournalEntry::json)
            .collect();
        json!({
            "version": 1,
            "latest_seq": self.next_seq,
            "entry_count": self.journal.len(),
            "entries": entries,
        })
    }

    /// Version-1 cursor feed consumed by the optional standalone overlay.
    pub fn presence_json(
        &self,
        now_ms: u64,
        project_name: &str,
        process_id: u32,
        overlay_detected: bool,
    ) -> Value {
        let active = self.active_agents(now_ms);
        let agents: Vec<Value> = active
            .iter()
            .enumerate()
            .map(|(index, agent)| {
                json!({
                    "id": agent.id,
                    "number": agent.number,
                    "name": agent.name,
                    "role": agent.role,
                    "harness": agent.harness,
                    "lane": agent.lane,
                    "state": agent.state_at(now_ms),
                    "color_index": index,
                    "last_seen_ms": agent.last_seen_ms,
                    "expires_at_ms": agent.expires_at_ms,
                })
            })
            .collect();
        let events: Vec<Value> = self
            .journal
            .iter()
            .rev()
            .take(32)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(JournalEntry::json)
            .collect();
        json!({
            "version": 1,
            "project_name": project_name,
            "process_id": process_id,
            "updated_at_ms": now_ms,
            "enabled": self.overlay_enabled,
            "overlay_detected": overlay_detected,
            "active_count": active.len(),
            "agents": agents,
            "events": events,
        })
    }

    pub fn agent_history_json(&self, agent_id: &str, limit: usize, now_ms: u64) -> Value {
        let entries = self.journal_tail(None, limit.clamp(1, 200), Some(agent_id));
        let leases = self
            .leases_for(agent_id, now_ms)
            .into_iter()
            .map(|lease| lease.json_at(now_ms))
            .collect::<Vec<_>>();
        let last_undo_token = self.last_undo_token_for_agent(agent_id);
        json!({
            "agent": self.agents.get(agent_id).map(|agent| agent.json_at(now_ms)),
            "agents": self.active_agents(now_ms).iter().map(|agent| agent.json_at(now_ms)).collect::<Vec<_>>(),
            "leases": leases,
            "entries": entries.into_iter().map(|entry| entry.json()).collect::<Vec<_>>(),
            "last_undo_token": last_undo_token,
        })
    }

    fn touch_from_request(
        &mut self,
        request: &EngineCommandRequest,
        harness_hint: Option<&str>,
        now_ms: u64,
        allow_generate: bool,
    ) -> Result<AgentRecord, CollabRejection> {
        let params = &request.params;
        let requested_id = request
            .agent_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .or_else(|| param_str(params, "agent_id"))
            .or_else(|| param_str(params, "agent"))
            .unwrap_or("");
        if requested_id.is_empty() && !allow_generate {
            return Err(rejection(
                "agent_required",
                "Agent required",
                "This command requires an agent identity. Pass --agent <id> or register one with raf agent register.".to_string(),
                false,
                json!({}),
            ));
        }
        let identity = AgentIdentity {
            id: requested_id.to_string(),
            name: param_str(params, "name").unwrap_or("").to_string(),
            role: param_str(params, "role").unwrap_or("").to_string(),
            harness: param_str(params, "harness").unwrap_or("").to_string(),
            lane: request
                .lane
                .clone()
                .or_else(|| param_str(params, "lane").map(str::to_string)),
        };
        Ok(self.touch_agent(&identity, harness_hint, now_ms))
    }

    /// Handle a collaboration control command directly, without queueing it on
    /// the editor UI thread. Returns `None` for ordinary engine commands.
    pub fn control_command(
        &mut self,
        request: &EngineCommandRequest,
        harness_hint: Option<&str>,
        now_ms: u64,
    ) -> Option<EngineCommandResponse> {
        let name = normalize_command(&request.name);
        if !CONTROL_COMMANDS.contains(&name.as_str()) {
            return None;
        }
        self.purge_expired(now_ms);
        let id = request.id;
        let params = &request.params;
        let response = match name.as_str() {
            "agent.register" => {
                match self.touch_from_request(request, harness_hint, now_ms, true) {
                    Ok(agent) => ok_response(
                        id,
                        "Agent registered",
                        vec![format!(
                            "Agent '{}' registered ({} · #{}).",
                            agent.id, agent.name, agent.number
                        )],
                        json!({"registered": true, "agent_id": agent.id, "agent": agent.json_at(now_ms)}),
                    ),
                    Err(error) => error.into_response(id),
                }
            }
            "agent.heartbeat" => {
                match self.touch_from_request(request, harness_hint, now_ms, false) {
                    Ok(agent) => {
                        let agent_json = agent.json_at(now_ms);
                        ok_response(
                            id,
                            "Agent heartbeat",
                            vec![format!("Agent '{}' is alive.", agent.id)],
                            json!({"agent_id": agent.id, "agent": agent_json}),
                        )
                    }
                    Err(error) => error.into_response(id),
                }
            }
            "agent.status" => {
                let all = param_bool(params, "all").unwrap_or(false);
                let agents = self.agents_json(now_ms, all);
                let active = agents
                    .iter()
                    .filter(|agent| agent.get("state").and_then(Value::as_str) == Some("alive"))
                    .count();
                ok_response(
                    id,
                    "Agent status",
                    vec![format!(
                        "{active} active agent(s), {} active lease(s), {} journal entr(y/ies).",
                        self.active_leases(now_ms).len(),
                        self.journal.len()
                    )],
                    json!({
                        "agents": agents,
                        "active_count": active,
                        "leases": self.active_leases(now_ms).iter().map(|l| l.json_at(now_ms)).collect::<Vec<_>>(),
                        "latest_seq": self.next_seq,
                        "journal_entries": self.journal.len(),
                        "overlay_enabled": self.overlay_enabled,
                    }),
                )
            }
            "agent.history" => {
                let target = request
                    .agent_id
                    .clone()
                    .filter(|value| !value.trim().is_empty())
                    .or_else(|| param_str(params, "agent_id").map(str::to_string))
                    .or_else(|| param_str(params, "agent").map(str::to_string));
                let limit = param_u64(params, "limit").unwrap_or(40.0 as u64) as usize;
                let Some(target) = target else {
                    return Some(
                        rejection(
                            "agent_required",
                            "Agent history",
                            "agent.history requires agent_id.".to_string(),
                            false,
                            json!({}),
                        )
                        .into_response(id),
                    );
                };
                let data = self.agent_history_json(&target, limit, now_ms);
                ok_response(
                    id,
                    "Agent history",
                    vec![format!("History for agent '{target}'.")],
                    data,
                )
            }
            "agent.cursors" => {
                if let Some(enabled) = param_bool(params, "enabled") {
                    self.overlay_enabled = enabled;
                }
                let active = self.active_agents(now_ms).len();
                let enabled = self.overlay_enabled;
                let visible = enabled && active >= 2;
                ok_response(
                    id,
                    "Agent cursors",
                    vec![format!(
                        "Agent cursor overlay {} ({} active agent(s); visible={}).",
                        if enabled { "enabled" } else { "disabled" },
                        active,
                        visible
                    )],
                    json!({"enabled": enabled, "active_agents": active, "visible": visible}),
                )
            }
            "lease.acquire" => {
                match self.touch_from_request(request, harness_hint, now_ms, false) {
                    Ok(agent) => {
                        let lane = request
                            .lane
                            .clone()
                            .or_else(|| param_str(params, "lane").map(str::to_string));
                        match self.lease_acquire(&agent.id, lane.as_deref(), params, now_ms) {
                            Ok(lease) => ok_response(
                                id,
                                "Lease acquired",
                                vec![format!(
                                    "Lease '{}' ({}) granted to {} until +{} ms.",
                                    lease.resource,
                                    lease.mode.as_str(),
                                    lease.holder,
                                    lease.expires_at_ms.saturating_sub(now_ms)
                                )],
                                json!({"lease": lease.json_at(now_ms), "token": lease.token, "resource": lease.resource, "expires_at_ms": lease.expires_at_ms}),
                            ),
                            Err(error) => error.into_response(id),
                        }
                    }
                    Err(error) => error.into_response(id),
                }
            }
            "lease.renew" => match self.touch_from_request(request, harness_hint, now_ms, false) {
                Ok(agent) => match self.lease_renew(&agent.id, params, now_ms) {
                    Ok(lease) => ok_response(
                        id,
                        "Lease renewed",
                        vec![format!(
                            "Lease '{}' renewed to +{} ms.",
                            lease.resource,
                            lease.expires_at_ms.saturating_sub(now_ms)
                        )],
                        json!({"lease": lease.json_at(now_ms), "expires_at_ms": lease.expires_at_ms}),
                    ),
                    Err(error) => error.into_response(id),
                },
                Err(error) => error.into_response(id),
            },
            "lease.release" => {
                match self.touch_from_request(request, harness_hint, now_ms, false) {
                    Ok(agent) => match self.lease_release(&agent.id, params, now_ms) {
                        Ok(released) => ok_response(
                            id,
                            "Lease released",
                            vec![format!("Released {} lease(s).", released.len())],
                            json!({"released": released.len(), "leases": released.iter().map(|lease| lease.json_at(now_ms)).collect::<Vec<_>>()}),
                        ),
                        Err(error) => error.into_response(id),
                    },
                    Err(error) => error.into_response(id),
                }
            }
            "lease.list" => {
                let agent_filter = param_str(params, "agent_id")
                    .or_else(|| param_str(params, "agent"))
                    .or(request.agent_id.as_deref());
                let leases: Vec<Value> = self
                    .active_leases(now_ms)
                    .iter()
                    .filter(|lease| agent_filter.is_none_or(|agent| lease.holder == agent))
                    .map(|lease| lease.json_at(now_ms))
                    .collect();
                ok_response(
                    id,
                    "Leases",
                    vec![format!("{} active lease(s).", leases.len())],
                    json!({"leases": leases, "count": leases.len()}),
                )
            }
            "journal.tail" => {
                let since = param_u64(params, "since");
                let limit = param_u64(params, "limit").unwrap_or(40).clamp(1, 200) as usize;
                let agent_filter =
                    param_str(params, "agent").or_else(|| param_str(params, "agent_id"));
                let entries = self.journal_tail(since, limit, agent_filter);
                let entries_json: Vec<Value> = entries.iter().map(JournalEntry::json).collect();
                ok_response(
                    id,
                    "Journal",
                    vec![format!("{} journal entr(y/ies).", entries.len())],
                    json!({
                        "entries": entries_json,
                        "latest_seq": self.next_seq,
                        "count": entries.len(),
                    }),
                )
            }
            "collab.status" => ok_response(
                id,
                "Collaboration status",
                vec![format!(
                    "{} active agent(s), {} lease(s), {} journal entries.",
                    self.active_agents(now_ms).len(),
                    self.active_leases(now_ms).len(),
                    self.journal.len()
                )],
                json!({
                    "version": 1,
                    "protocol": crate::COMMAND_PROTOCOL_VERSION,
                    "active_agents": self.active_agents(now_ms).iter().map(|agent| agent.json_at(now_ms)).collect::<Vec<_>>(),
                    "leases": self.active_leases(now_ms).iter().map(|lease| lease.json_at(now_ms)).collect::<Vec<_>>(),
                    "journal_entries": self.journal.len(),
                    "latest_seq": self.next_seq,
                    "overlay_enabled": self.overlay_enabled,
                    "capabilities": [
                        "agent.register", "agent.heartbeat", "agent.status", "agent.history",
                        "agent.undo", "agent.cursors", "lease.acquire", "lease.renew",
                        "lease.release", "lease.list", "journal.tail",
                    ],
                }),
            ),
            "agent.undo" => rejection(
                "unsupported_control",
                "Agent undo",
                "agent.undo is resolved by the attached editor bridge.".to_string(),
                false,
                json!({}),
            )
            .into_response(id),
            _ => return None,
        };
        Some(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CommandSource;

    fn identity(id: &str, name: &str) -> AgentIdentity {
        AgentIdentity {
            id: id.to_string(),
            name: name.to_string(),
            role: "builder".to_string(),
            harness: "cli".to_string(),
            lane: None,
        }
    }

    #[test]
    fn resource_covering_matches_exact_wildcard_and_boundaries() {
        assert!(resource_covers("scene:Main:*", "scene:Main:/Shelf"));
        assert!(resource_covers(
            "asset:assets/textures",
            "asset:assets/textures/oak.png"
        ));
        assert!(resource_covers(
            "ui:Main:menu.ui.ron",
            "ui:Main:menu.ui.ron"
        ));
        assert!(!resource_covers(
            "asset:assets/textures",
            "asset:assets/textures2/oak.png"
        ));
        assert!(!resource_covers("scene:Main:/A", "scene:Main:/AB"));
        assert!(resources_overlap("scene:Main:*", "scene:Main:/A"));
    }

    #[test]
    fn leases_conflict_for_overlap_and_expire_with_ttl() {
        let mut hub = CollabHub::new();
        hub.touch_agent(&identity("a1", "Alice"), Some("cli"), 1_000);
        hub.touch_agent(&identity("a2", "Bob"), Some("mcp"), 1_000);
        let lease = hub
            .lease_acquire(
                "a1",
                None,
                &json!({"resource": "scene:Main:*", "ttl_ms": 1000}),
                1_000,
            )
            .unwrap();
        assert_eq!(lease.holder, "a1");
        let conflict = hub
            .lease_acquire(
                "a2",
                None,
                &json!({"resource": "scene:Main:/Shelf", "ttl_ms": 1000}),
                1_100,
            )
            .unwrap_err();
        assert_eq!(conflict.code, "lease_conflict");
        assert!(conflict.retryable);
        assert_eq!(conflict.data["holders"].as_array().unwrap().len(), 1);
        // Same-holder reacquire extends the same exact lease.
        let renewed = hub
            .lease_acquire(
                "a1",
                None,
                &json!({"resource": "scene:Main:*", "ttl_ms": 2000}),
                1_200,
            )
            .unwrap();
        assert_eq!(renewed.token, lease.token);
        // Disjoint resource can still be claimed concurrently.
        let other = hub
            .lease_acquire(
                "a2",
                None,
                &json!({"resource": "asset:assets/ui", "ttl_ms": 1000}),
                1_200,
            )
            .unwrap();
        assert_eq!(other.holder, "a2");
        // After expiry the first lease no longer blocks.
        let acquired = hub
            .lease_acquire(
                "a2",
                None,
                &json!({"resource": "scene:Main:*", "ttl_ms": 1000}),
                4_000,
            )
            .unwrap();
        assert_eq!(acquired.holder, "a2");
        assert!(hub
            .lease_acquire("a3", None, &json!({"resource": "scene:Main:*"}), 4_000)
            .is_err());
    }

    #[test]
    fn shared_reads_do_not_conflict_and_release_requires_holder() {
        let mut hub = CollabHub::new();
        hub.touch_agent(&identity("a1", "Alice"), None, 0);
        hub.touch_agent(&identity("a2", "Bob"), None, 0);
        let r1 = hub
            .lease_acquire(
                "a1",
                None,
                &json!({"resource": "asset:assets/textures", "mode": "read"}),
                10,
            )
            .unwrap();
        hub.lease_acquire(
            "a2",
            None,
            &json!({"resource": "asset:assets/textures", "mode": "read"}),
            10,
        )
        .unwrap();
        let denied = hub
            .lease_release("a2", &json!({"token": r1.token}), 20)
            .unwrap_err();
        assert_eq!(denied.code, "lease_forbidden");
        let released = hub
            .lease_release("a1", &json!({"token": r1.token}), 20)
            .unwrap();
        assert_eq!(released.len(), 1);
    }

    #[test]
    fn write_lease_gate_reports_missing_and_conflicting_holders() {
        let mut hub = CollabHub::new();
        hub.touch_agent(&identity("a1", "Alice"), None, 0);
        hub.touch_agent(&identity("a2", "Bob"), None, 0);
        hub.lease_acquire("a1", None, &json!({"resource": "scene:Main:*"}), 0)
            .unwrap();
        let resources = vec!["scene:Main:/Aisle".to_string()];
        let err = hub.check_write_leases("a2", &resources, 10).unwrap_err();
        assert_eq!(err.code, "lease_required");
        assert_eq!(err.data["holders"].as_array().unwrap().len(), 1);
        hub.check_write_leases("a1", &resources, 10).unwrap();
    }

    #[test]
    fn resource_stamps_are_independent_for_disjoint_resources() {
        let mut hub = CollabHub::new();
        let a = vec!["scene:Main:/Aisle3".to_string()];
        let b = vec!["scene:Main:/Checkout".to_string()];
        let sa = hub.apply_success(&a, 10);
        let sb = hub.apply_success(&b, 20);
        assert_eq!(sa[0].stamp, 1);
        assert_eq!(sb[0].stamp, 2);
        let ok = vec![ResourceExpectation {
            resource: b[0].clone(),
            stamp: sb[0].stamp,
        }];
        hub.check_expected_resources(Some("a2"), &ok, 30).unwrap();
        let mut stale = ok.clone();
        stale[0].stamp = 99;
        let err = hub
            .check_expected_resources(Some("a2"), &stale, 30)
            .unwrap_err();
        assert_eq!(err.code, "resource_conflict");
        assert!(err.retryable);
    }

    #[test]
    fn journal_tracks_agent_metadata_undo_ownership_and_tail_paging() {
        let mut hub = CollabHub::new();
        hub.touch_agent(&identity("a1", "Alice"), Some("cli"), 100);
        let entry = hub.record_journal(JournalInput {
            agent_id: Some("a1".into()),
            lane: Some("world".into()),
            command: "game.add".into(),
            ok: true,
            changed: true,
            revision: 4,
            summary: "Cube".into(),
            transaction_id: Some("tx-1".into()),
            undo_token: Some("token-1".into()),
            resources: vec!["scene:Main:*".into()],
            stamps: vec![ResourceStamp {
                resource: "scene:Main:*".into(),
                stamp: 1,
            }],
            cursor: Some(cursor_for("game.add", &["scene:Main:*".into()])),
            now_ms: 110,
        });
        assert_eq!(entry.seq, 1);
        assert_eq!(entry.agent_number, Some(1));
        assert_eq!(hub.undo_owner_for_token("token-1"), Some("a1"));
        assert_eq!(hub.undo_owner_for_transaction("tx-1"), Some("a1"));
        assert_eq!(
            hub.last_undo_token_for_agent("a1").as_deref(),
            Some("token-1")
        );
        assert_eq!(hub.journal_tail(None, 10, None).len(), 1);
        assert!(hub.journal_tail(Some(1), 10, None).is_empty());
        let cursor = entry.cursor.unwrap();
        assert!((0.0..=1.0).contains(&cursor.x) && (0.0..=1.0).contains(&cursor.y));
    }

    #[test]
    fn control_commands_register_agents_acquire_leases_and_tail_journal() {
        let mut hub = CollabHub::new();
        let mut register = EngineCommandRequest::new(
            "agent.register",
            json!({"name": "Director", "role": "integrator", "harness": "cli"}),
            CommandSource::Cli,
        );
        register.agent_id = Some("director".into());
        let response = hub.control_command(&register, Some("cli"), 1_000).unwrap();
        assert!(response.ok, "{:?}", response.lines);
        assert_eq!(response.data["agent_id"], "director");
        let mut acquire = EngineCommandRequest::new(
            "lease.acquire",
            json!({"resource": "scene:Main:*", "ttl_ms": 5000}),
            CommandSource::Cli,
        );
        acquire.agent_id = Some("director".into());
        let response = hub.control_command(&acquire, Some("cli"), 1_000).unwrap();
        assert!(response.ok, "{:?}", response.lines);
        assert!(response.data["token"]
            .as_str()
            .unwrap()
            .starts_with("lease-"));
        let mut tail =
            EngineCommandRequest::new("journal.tail", json!({"limit": 5}), CommandSource::Cli);
        tail.agent_id = None;
        let response = hub.control_command(&tail, None, 1_100).unwrap();
        assert!(response.ok);
        assert_eq!(response.data["count"], 0);
        let mut lease_list = EngineCommandRequest::new("lease.list", json!({}), CommandSource::Cli);
        lease_list.agent_id = Some("director".into());
        let response = hub.control_command(&lease_list, None, 1_200).unwrap();
        assert_eq!(response.data["count"], 1);
    }

    #[test]
    fn inferred_resources_route_scene_assets_scripts_ui_and_project() {
        let session = Some("Main");
        let scene =
            EngineCommandRequest::new("game.add", json!({"name": "Crate"}), CommandSource::Cli);
        assert_eq!(infer_resources(&scene, session), vec!["scene:Main:*"]);
        let asset = EngineCommandRequest::new(
            "assets.delete",
            json!({"path": "textures/oak.png"}),
            CommandSource::Cli,
        );
        assert_eq!(
            infer_resources(&asset, session),
            vec!["asset:textures/oak.png"]
        );
        let script = EngineCommandRequest::new(
            "script.write",
            json!({"file": "scripts/menu.rhai"}),
            CommandSource::Cli,
        );
        assert_eq!(
            infer_resources(&script, session),
            vec!["script:scripts/menu.rhai"]
        );
        let ui = EngineCommandRequest::new(
            "ui.document.apply",
            json!({"path": "ui/menu.ui.ron"}),
            CommandSource::Cli,
        );
        assert_eq!(
            infer_resources(&ui, session),
            vec!["ui:Main:ui/menu.ui.ron"]
        );
        let project =
            EngineCommandRequest::new("project.settings.set", json!({}), CommandSource::Cli);
        assert_eq!(infer_resources(&project, session), vec!["project:settings"]);
        let save = EngineCommandRequest::new("project.save", json!({}), CommandSource::Cli);
        assert_eq!(infer_resources(&save, session), vec!["project:documents"]);
        let mut batch = EngineCommandRequest::new(
            "game.batch",
            json!({"operations": [{"name": "game.add", "params": {}}]}),
            CommandSource::Cli,
        );
        batch.resources = vec!["scene:Main:/Aisle".into()];
        assert_eq!(infer_resources(&batch, session), vec!["scene:Main:/Aisle"]);
    }

    #[test]
    fn read_only_and_control_commands_are_not_document_mutations() {
        assert!(!is_document_mutation("scene.outline", false));
        assert!(!is_document_mutation("runtime.capture", false));
        assert!(!is_document_mutation("game.add", true));
        assert!(!is_document_mutation("lease.acquire", false));
        assert!(is_document_mutation("game.add", false));
        assert!(is_document_mutation("project.save", false));
    }
}
