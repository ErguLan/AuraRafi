//! Process-wide attach listener status for the Agent surface.
//!
//! The attach host publishes here from listener and client threads; retained
//! UI reads a bounded snapshot on the main thread. This module owns no scene,
//! renderer, provider, or document state.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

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
        self.last.as_ref().map(|last| last.at.elapsed().as_secs_f64())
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
    cell().lock().map(|status| status.clone()).unwrap_or_default()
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
            exe.parent().map(|parent| {
                parent.join(if cfg!(windows) {
                    "raf.exe"
                } else {
                    "raf"
                })
            })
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
