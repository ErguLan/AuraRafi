//! File contracts shared with the editor collaboration layer.
//!
//! The overlay only reads metadata files under `.aura_rafi/` and never talks
//! to the editor process directly. All parsing is tolerant so a partial or
//! newer writer does not crash the standalone overlay.

use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const AURA_DIR: &str = ".aura_rafi";
pub const FEED_FILE: &str = "agent_cursor_feed.json";
pub const ENDPOINT_FILE: &str = "agent_endpoint.json";
pub const OVERRIDE_FILE: &str = "agent_cursors.json";
pub const HEARTBEAT_FILE: &str = "cursor_overlay.json";
pub const FEED_VERSION: u32 = 1;
pub const HEARTBEAT_VERSION: u32 = 1;

pub fn wall_clock_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

pub fn aura_dir(project: &Path) -> PathBuf {
    project.join(AURA_DIR)
}

pub fn feed_path(project: &Path) -> PathBuf {
    aura_dir(project).join(FEED_FILE)
}

pub fn endpoint_path(project: &Path) -> PathBuf {
    aura_dir(project).join(ENDPOINT_FILE)
}

pub fn override_path(project: &Path) -> PathBuf {
    aura_dir(project).join(OVERRIDE_FILE)
}

pub fn heartbeat_path(project: &Path) -> PathBuf {
    aura_dir(project).join(HEARTBEAT_FILE)
}

#[derive(Debug, Clone, Copy, Deserialize, Default)]
pub struct CursorPoint {
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct FeedAgent {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub number: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub harness: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub last_seen_ms: u64,
    #[serde(default)]
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct FeedEvent {
    #[serde(default)]
    pub seq: u64,
    #[serde(default)]
    pub at_ms: u64,
    #[serde(default)]
    pub agent_id: String,
    #[serde(default)]
    pub number: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub harness: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub changed: bool,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub cursor: Option<CursorPoint>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Feed {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub project_name: String,
    #[serde(default)]
    pub process_id: u32,
    #[serde(default)]
    pub updated_at_ms: u64,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub overlay_detected: bool,
    #[serde(default)]
    pub agents: Vec<FeedAgent>,
    #[serde(default)]
    pub events: Vec<FeedEvent>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct EndpointInfo {
    #[serde(default)]
    pub process_id: u32,
    #[serde(default)]
    pub project_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OverrideFile {
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

pub fn read_feed(path: &Path) -> Result<Feed, String> {
    let raw = std::fs::read_to_string(path)
        .map_err(|error| format!("read feed {}: {error}", path.display()))?;
    let feed: Feed = serde_json::from_str(&raw)
        .map_err(|error| format!("parse feed {}: {error}", path.display()))?;
    if feed.version != FEED_VERSION {
        return Err(format!(
            "unsupported feed version {} in {}",
            feed.version,
            path.display()
        ));
    }
    Ok(feed)
}

pub fn read_endpoint(path: &Path) -> Option<EndpointInfo> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<EndpointInfo>(&raw).ok()
}

pub fn read_override(path: &Path) -> Option<OverrideFile> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<OverrideFile>(&raw).ok()
}

/// Writes the overlay heartbeat atomically (temp file in the same directory,
/// then rename). The heartbeat is best-effort metadata; failures are reported
/// to the caller so it can throttle logging without stopping the overlay.
pub fn write_heartbeat(project: &Path, pid: u32, now_ms: u64) -> Result<(), String> {
    let dir = aura_dir(project);
    std::fs::create_dir_all(&dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
    let path = dir.join(HEARTBEAT_FILE);
    let temporary = dir.join(format!("{HEARTBEAT_FILE}.tmp.{pid}"));
    let body = serde_json::json!({
        "version": HEARTBEAT_VERSION,
        "pid": pid,
        "updated_at_ms": now_ms,
    });
    let text =
        serde_json::to_string(&body).map_err(|error| format!("encode heartbeat: {error}"))?;
    std::fs::write(&temporary, text)
        .map_err(|error| format!("write {}: {error}", temporary.display()))?;
    if std::fs::rename(&temporary, &path).is_err() {
        // Older Windows kernels and locked targets may reject replacement.
        // Fall back to replacing the disposable metadata file explicitly.
        let _ = std::fs::remove_file(&path);
        if let Err(error) = std::fs::rename(&temporary, &path) {
            let _ = std::fs::remove_file(&temporary);
            return Err(format!("publish {}: {error}", path.display()));
        }
    }
    Ok(())
}

/// Removes the heartbeat only when it still names this process, so a newer
/// overlay instance for the same project is never unpublished on exit.
pub fn remove_heartbeat_if_ours(project: &Path, pid: u32) {
    let path = heartbeat_path(project);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return;
    };
    let owner = value
        .get("pid")
        .and_then(|value| value.as_u64())
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(0);
    if owner == pid {
        let _ = std::fs::remove_file(&path);
    }
    let temporary = aura_dir(project).join(format!("{HEARTBEAT_FILE}.tmp.{pid}"));
    let _ = std::fs::remove_file(temporary);
}
