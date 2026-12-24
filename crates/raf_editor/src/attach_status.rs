//! Process-wide attach listener status for the Agent surface.
//!
//! The attach host publishes here from listener and client threads; retained
//! UI reads a bounded snapshot on the main thread. This module owns no scene,
//! renderer, provider, or document state.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct AttachLastCommand {
    pub name: String,
    pub client: String,
    pub ok: bool,
    pub at: Instant,
}

#[derive(Debug, Clone, Default)]
pub struct AttachStatus {
    /// Monotonic host generation. Stale client threads from a replaced host
    /// must never overwrite the current indicator.
    pub generation: u64,
    pub enabled: bool,
    pub listening: bool,
    pub clients: usize,
    pub project_path: Option<PathBuf>,
    pub endpoint: Option<String>,
    pub revision: u64,
    pub last: Option<AttachLastCommand>,
}

impl AttachStatus {
    pub fn last_age_seconds(&self) -> Option<f64> {
        self.last
            .as_ref()
            .map(|last| last.at.elapsed().as_secs_f64())
    }

    pub fn client_label(&self) -> Option<&'static str> {
        let last = self.last.as_ref()?;
        let lower = last.client.to_ascii_lowercase();
        if lower.contains("mcp") {
            Some("MCP")
        } else if lower.contains("cli") {
            Some("CLI")
        } else {
            None
        }
    }
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> *mut std::ffi::c_void;
    fn GetExitCodeProcess(h_process: *mut std::ffi::c_void, lp_exit_code: *mut u32) -> i32;
    fn CloseHandle(h_object: *mut std::ffi::c_void) -> i32;
    fn GetLastError() -> u32;
}

static STATUS: OnceLock<Mutex<AttachStatus>> = OnceLock::new();
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);
static LAST_PUBLISHED: AtomicU64 = AtomicU64::new(0);

pub fn next_generation() -> u64 {
    NEXT_GENERATION.fetch_add(1, Ordering::Relaxed)
}

fn cell() -> &'static Mutex<AttachStatus> {
    STATUS.get_or_init(|| Mutex::new(AttachStatus::default()))
}

pub fn publish(status: AttachStatus) {
    if status.generation < LAST_PUBLISHED.load(Ordering::Acquire) {
        return;
    }
    LAST_PUBLISHED.store(status.generation, Ordering::Release);
    if let Ok(mut slot) = cell().lock() {
        *slot = status;
    }
}

pub fn snapshot() -> AttachStatus {
    cell()
        .lock()
        .map(|status| status.clone())
        .unwrap_or_default()
}

const CURSOR_OVERLAY_FILE: &str = "cursor_overlay.json";
const CURSOR_OVERLAY_MAX_AGE_MS: u64 = 5_000;

/// Detection result for the separate-process agent cursor overlay heartbeat.
/// Serializes as `{"detected": bool, "pid": number | null}`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct CursorOverlayStatus {
    pub detected: bool,
    pub pid: Option<u32>,
}

impl AttachStatus {
    pub fn cursor_overlay(&self) -> CursorOverlayStatus {
        cursor_overlay_status(self.project_path.as_deref())
    }

    pub fn cursor_overlay_json(&self) -> serde_json::Value {
        cursor_overlay_json(self.project_path.as_deref())
    }
}

/// Reads `<project>/.aura_rafi/cursor_overlay.json` and reports it only when
/// the heartbeat is fresh (under 5 seconds) and its pid is still alive.
pub fn cursor_overlay_status(project_path: Option<&Path>) -> CursorOverlayStatus {
    let Some(project_path) = project_path else {
        return CursorOverlayStatus::default();
    };
    let path = project_path
        .join(".aura_rafi")
        .join(CURSOR_OVERLAY_FILE);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return CursorOverlayStatus::default();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return CursorOverlayStatus::default();
    };
    if value.get("version").and_then(|value| value.as_u64()) != Some(1) {
        return CursorOverlayStatus::default();
    }
    let pid = value
        .get("pid")
        .and_then(|value| value.as_u64())
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(0);
    let updated_at_ms = value
        .get("updated_at_ms")
        .and_then(|value| value.as_u64())
        .unwrap_or(0);
    if pid == 0 || updated_at_ms == 0 {
        return CursorOverlayStatus::default();
    }
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0);
    if updated_at_ms > now_ms.saturating_add(CURSOR_OVERLAY_MAX_AGE_MS)
        || now_ms.saturating_sub(updated_at_ms) > CURSOR_OVERLAY_MAX_AGE_MS
    {
        return CursorOverlayStatus::default();
    }
    if !process_is_alive(pid) {
        return CursorOverlayStatus::default();
    }
    CursorOverlayStatus {
        detected: true,
        pid: Some(pid),
    }
}

pub fn cursor_overlay_json(project_path: Option<&Path>) -> serde_json::Value {
    let status = cursor_overlay_status(project_path);
    serde_json::json!({
        "detected": status.detected,
        "pid": status.pid,
    })
}

/// Convenience hook for status responses that only have the published attach
/// snapshot (and therefore its project path) available.
pub fn current_cursor_overlay_json() -> serde_json::Value {
    cursor_overlay_json(snapshot().project_path.as_deref())
}

#[cfg(windows)]
fn process_is_alive(pid: u32) -> bool {
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    const ERROR_ACCESS_DENIED: u32 = 5;
    if pid == 0 {
        return false;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code);
        let _ = CloseHandle(handle);
        ok != 0 && code == STILL_ACTIVE
    }
}

#[cfg(target_os = "linux")]
fn process_is_alive(pid: u32) -> bool {
    pid != 0 && Path::new("/proc").join(pid.to_string()).exists()
}

#[cfg(not(any(windows, target_os = "linux")))]
fn process_is_alive(pid: u32) -> bool {
    pid != 0
}

/// Copies a client-agnostic MCP setup block for the current project. The
/// snippet never contains credentials; it only names the CLI binary, the
/// dynamic attach command, and the project working directory.
pub fn copy_setup_to_clipboard() -> Result<(), String> {
    let status = snapshot();
    let text = setup_text(status.project_path.as_deref());
    let mut clipboard =
        arboard::Clipboard::new().map_err(|error| format!("clipboard unavailable: {error}"))?;
    clipboard
        .set_text(text)
        .map_err(|error| format!("clipboard write failed: {error}"))
}

pub fn setup_text(project_path: Option<&Path>) -> String {
    let binary = std::env::current_exe()
        .ok()
        .and_then(|exe| {
            exe.parent()
                .map(|parent| parent.join(if cfg!(windows) { "raf.exe" } else { "raf" }))
        })
        .filter(|path| path.is_file())
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "raf".to_string());
    let cwd = project_path
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let snippet = serde_json::json!({
        "mcpServers": {
            "aura-rafi": {
                "command": binary,
                "args": ["mcp", "serve"],
                "cwd": cwd,
            }
        }
    });
    serde_json::to_string_pretty(&snippet).unwrap_or_default()
}
