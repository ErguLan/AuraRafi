//! Terrain undo/redo journal.
//!
//! Brush strokes are stored as dirty-page deltas, never full-scene snapshots.
//! Region/root operations additionally snapshot the manifest and, when the
//! command had a live scene, the scene so the dedicated terrain undo command can
//! restore both halves atomically.

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use raf_core::scene::SceneGraph;
use uuid::Uuid;

/// Hard cap for retained records across all terrain assets.
pub const TERRAIN_HISTORY_MAX_RECORDS: usize = 64;
/// Hard cap for retained page bytes across all terrain assets.
pub const TERRAIN_HISTORY_MAX_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerrainPageDelta {
    pub path: PathBuf,
    /// Bytes before the operation. `None` means the page did not exist.
    pub before: Option<Vec<u8>>,
    /// Bytes after the operation. `None` means the page was removed.
    pub after: Option<Vec<u8>>,
}

impl TerrainPageDelta {
    pub fn resident_bytes(&self) -> usize {
        self.before.as_ref().map_or(0, Vec::len) + self.after.as_ref().map_or(0, Vec::len)
    }
}

#[derive(Debug, Clone)]
struct TerrainHistoryRecord {
    token: Uuid,
    asset_path: PathBuf,
    manifest_path: PathBuf,
    label: String,
    stroke_id: Option<String>,
    before_manifest: Option<String>,
    after_manifest: Option<String>,
    scene_before: Option<SceneGraph>,
    scene_after: Option<SceneGraph>,
    page_deltas: Vec<TerrainPageDelta>,
}

impl TerrainHistoryRecord {
    fn resident_bytes(&self) -> usize {
        self.page_deltas
            .iter()
            .map(TerrainPageDelta::resident_bytes)
            .sum::<usize>()
            + self.before_manifest.as_ref().map_or(0, String::len)
            + self.after_manifest.as_ref().map_or(0, String::len)
    }
}

/// Result of one undo/redo application.
#[derive(Debug, Clone, Default)]
pub struct TerrainHistoryOutcome {
    pub token: Uuid,
    pub label: String,
    pub restored_pages: usize,
    pub removed_pages: usize,
    pub restored_manifest: bool,
    #[allow(dead_code)]
    pub restored_scene: bool,
    /// Scene snapshot captured with the record, returned atomically with the
    /// undo/redo result so concurrent recordings cannot clear it first.
    pub scene: Option<SceneGraph>,
}

#[derive(Default)]
struct TerrainHistoryState {
    undo: VecDeque<TerrainHistoryRecord>,
    redo: VecDeque<TerrainHistoryRecord>,
}

static HISTORY: OnceLock<Mutex<TerrainHistoryState>> = OnceLock::new();

thread_local! {
    static HISTORY_SUPPRESSED: Cell<u32> = const { Cell::new(0) };
}

/// RAII guard that suppresses terrain history recording on the current thread.
/// Used while executing shadow project operations for `terrain.apply_plan`.
pub struct HistorySuppressionGuard;

impl Drop for HistorySuppressionGuard {
    fn drop(&mut self) {
        HISTORY_SUPPRESSED.with(|depth| {
            let current = depth.get();
            depth.set(current.saturating_sub(1));
        });
    }
}

pub fn suppress_history() -> HistorySuppressionGuard {
    HISTORY_SUPPRESSED.with(|depth| depth.set(depth.get().saturating_add(1)));
    HistorySuppressionGuard
}

fn history_suppressed() -> bool {
    HISTORY_SUPPRESSED.with(|depth| depth.get() > 0)
}

fn history() -> &'static Mutex<TerrainHistoryState> {
    HISTORY.get_or_init(|| Mutex::new(TerrainHistoryState::default()))
}

/// Record dirty-page deltas for one brush stroke. Repeated calls with the same
/// `stroke_id` coalesce into the latest record: the earliest `before` bytes
/// and the latest `after` bytes are kept per page.
pub fn record_stroke(
    asset_path: &Path,
    manifest_path: &Path,
    stroke_id: Option<&str>,
    before_manifest: String,
    after_manifest: String,
    page_deltas: Vec<TerrainPageDelta>,
    label: impl Into<String>,
) -> Result<Uuid, String> {
    if history_suppressed() {
        return Err("Terrain history recording is suppressed.".to_string());
    }
    if page_deltas.is_empty() && before_manifest == after_manifest {
        return Err("Terrain history received an empty stroke.".to_string());
    }
    let mut state = history()
        .lock()
        .map_err(|_| "Terrain history lock is poisoned.".to_string())?;
    state.redo.clear();
    if let Some(stroke_id) = stroke_id {
        // Search by asset/stroke id, not only the newest record: command
        // execution can be interleaved by hosts/tests while a single editor
        // stroke is still being coalesced.
        if let Some(position) = state.undo.iter().rposition(|record| {
            record.stroke_id.as_deref() == Some(stroke_id) && record.asset_path == asset_path
        }) {
            let last = &mut state.undo[position];
            last.after_manifest = Some(after_manifest);
            for delta in page_deltas {
                if let Some(existing) = last
                    .page_deltas
                    .iter_mut()
                    .find(|existing| existing.path == delta.path)
                {
                    existing.after = delta.after;
                } else {
                    last.page_deltas.push(delta);
                }
            }
            let token = last.token;
            prune(&mut state);
            return Ok(token);
        }
    }
    let token = Uuid::new_v4();
    state.undo.push_back(TerrainHistoryRecord {
        token,
        asset_path: asset_path.to_path_buf(),
        manifest_path: manifest_path.to_path_buf(),
        label: label.into(),
        stroke_id: stroke_id.map(str::to_string),
        before_manifest: Some(before_manifest),
        after_manifest: Some(after_manifest),
        scene_before: None,
        scene_after: None,
        page_deltas,
    });
    prune(&mut state);
    Ok(token)
}

/// Record one manifest/scene operation. `page_deltas` may be empty.
pub fn record_operation(
    asset_path: &Path,
    manifest_path: &Path,
    before_manifest: String,
    after_manifest: String,
    scene_before: Option<SceneGraph>,
    scene_after: Option<SceneGraph>,
    page_deltas: Vec<TerrainPageDelta>,
    label: impl Into<String>,
) -> Result<Uuid, String> {
    if history_suppressed() {
        return Err("Terrain history recording is suppressed.".to_string());
    }
    if before_manifest == after_manifest
        && page_deltas.is_empty()
        && scene_before.is_none()
        && scene_after.is_none()
    {
        return Err("Terrain history received an empty operation.".to_string());
    }
    let token = Uuid::new_v4();
    let mut state = history()
        .lock()
        .map_err(|_| "Terrain history lock is poisoned.".to_string())?;
    state.undo.push_back(TerrainHistoryRecord {
        token,
        asset_path: asset_path.to_path_buf(),
        manifest_path: manifest_path.to_path_buf(),
        label: label.into(),
        stroke_id: None,
        before_manifest: Some(before_manifest),
        after_manifest: Some(after_manifest),
        scene_before,
        scene_after,
        page_deltas,
    });
    state.redo.clear();
    prune(&mut state);
    Ok(token)
}

/// Undo the latest record, or the record matching `token`/`asset_path`.
pub fn undo(
    token: Option<Uuid>,
    asset_path: Option<&Path>,
) -> Result<TerrainHistoryOutcome, String> {
    let mut state = history()
        .lock()
        .map_err(|_| "Terrain history lock is poisoned.".to_string())?;
    let position = find_record(&state.undo, token, asset_path)
        .ok_or_else(|| "No terrain undo record matches this asset.".to_string())?;
    let record = state.undo.remove(position).expect("record position");
    let outcome = apply_record(&record, false)?;
    state.redo.push_back(record);
    Ok(outcome)
}

/// Redo the latest record, or the record matching `token`/`asset_path`.
pub fn redo(
    token: Option<Uuid>,
    asset_path: Option<&Path>,
) -> Result<TerrainHistoryOutcome, String> {
    let mut state = history()
        .lock()
        .map_err(|_| "Terrain history lock is poisoned.".to_string())?;
    let position = find_record(&state.redo, token, asset_path)
        .ok_or_else(|| "No terrain redo record matches this asset.".to_string())?;
    let record = state.redo.remove(position).expect("record position");
    let outcome = apply_record(&record, true)?;
    state.undo.push_back(record);
    Ok(outcome)
}

pub fn can_undo(asset_path: Option<&Path>) -> bool {
    history()
        .lock()
        .map(|state| {
            state
                .undo
                .iter()
                .any(|record| asset_path.map_or(true, |asset_path| record.asset_path == asset_path))
        })
        .unwrap_or(false)
}

pub fn can_redo(asset_path: Option<&Path>) -> bool {
    history()
        .lock()
        .map(|state| {
            state
                .redo
                .iter()
                .any(|record| asset_path.map_or(true, |asset_path| record.asset_path == asset_path))
        })
        .unwrap_or(false)
}

#[allow(dead_code)]
pub fn clear() {
    if let Ok(mut state) = history().lock() {
        state.undo.clear();
        state.redo.clear();
    }
}

fn find_record(
    records: &VecDeque<TerrainHistoryRecord>,
    token: Option<Uuid>,
    asset_path: Option<&Path>,
) -> Option<usize> {
    records.iter().rposition(|record| {
        token.map_or(true, |token| record.token == token)
            && asset_path.map_or(true, |path| record.asset_path == path)
    })
}

fn apply_record(
    record: &TerrainHistoryRecord,
    forward: bool,
) -> Result<TerrainHistoryOutcome, String> {
    let manifest = if forward {
        record.after_manifest.as_ref()
    } else {
        record.before_manifest.as_ref()
    };
    if let Some(manifest) = manifest {
        if manifest.is_empty() {
            // An empty before_manifest encodes "the asset did not exist yet"
            // (used by world/region creation undo).
            if record.manifest_path.is_file() {
                std::fs::remove_file(&record.manifest_path).map_err(|error| {
                    format!("Cannot remove created terrain manifest: {error}")
                })?;
            }
            super::stroke::forget_pages(&record.manifest_path);
        } else {
            raf_assets::asset_paths::write_atomic(&record.manifest_path, manifest.as_bytes())
                .map_err(|error| format!("Cannot restore terrain manifest: {error}"))?;
            // A queued stroke manifest write must not shadow the restored document.
            super::stroke::note_manifest_saved(&record.manifest_path, manifest.clone());
        }
    }
    let mut restored_pages = 0usize;
    let mut removed_pages = 0usize;
    for delta in &record.page_deltas {
        let bytes = if forward {
            delta.after.as_ref()
        } else {
            delta.before.as_ref()
        };
        match bytes {
            Some(bytes) => {
                raf_assets::asset_paths::write_atomic(&delta.path, bytes).map_err(|error| {
                    format!(
                        "Cannot restore terrain page '{}': {error}",
                        delta.path.display()
                    )
                })?;
                restored_pages += 1;
            }
            None => {
                if delta.path.is_file() {
                    std::fs::remove_file(&delta.path).map_err(|error| {
                        format!(
                            "Cannot remove terrain page '{}': {error}",
                            delta.path.display()
                        )
                    })?;
                    removed_pages += 1;
                }
            }
        }
    }
    let scene = if forward {
        record.scene_after.clone()
    } else {
        record.scene_before.clone()
    };
    Ok(TerrainHistoryOutcome {
        token: record.token,
        label: record.label.clone(),
        restored_pages,
        removed_pages,
        restored_manifest: manifest.is_some(),
        restored_scene: scene.is_some(),
        scene,
    })
}

fn prune(state: &mut TerrainHistoryState) {
    while state.undo.len() > TERRAIN_HISTORY_MAX_RECORDS {
        state.undo.pop_front();
    }
    let mut total: usize = state
        .undo
        .iter()
        .map(TerrainHistoryRecord::resident_bytes)
        .sum();
    while total > TERRAIN_HISTORY_MAX_BYTES && state.undo.len() > 1 {
        if let Some(removed) = state.undo.pop_front() {
            total = total.saturating_sub(removed.resident_bytes());
        }
    }
    while state.redo.len() > TERRAIN_HISTORY_MAX_RECORDS {
        state.redo.pop_front();
    }
}

/// Compact journal statistics used by terrain.debug.
pub fn history_stats() -> (usize, usize, usize) {
    history()
        .lock()
        .map(|state| {
            (
                state.undo.len(),
                state.redo.len(),
                state
                    .undo
                    .iter()
                    .chain(state.redo.iter())
                    .map(TerrainHistoryRecord::resident_bytes)
                    .sum(),
            )
        })
        .unwrap_or((0, 0, 0))
}

/// Scene snapshot for a token after it has moved between undo and redo
/// stacks. Call immediately after [`undo`] or [`redo`].
#[allow(dead_code)]
pub fn last_scene_outcome(token: Uuid, forward: bool) -> Option<SceneGraph> {
    history().lock().ok().and_then(|state| {
        state
            .undo
            .iter()
            .chain(state.redo.iter())
            .find(|record| record.token == token)
            .and_then(|record| {
                if forward {
                    record.scene_after.clone()
                } else {
                    record.scene_before.clone()
                }
            })
    })
}

/// Restore a scene snapshot returned by an undo/redo outcome when the command
/// executor owns the live scene.
#[allow(dead_code)]
pub fn scene_snapshot_for(token: Uuid, forward: bool) -> Option<SceneGraph> {
    history().lock().ok().and_then(|state| {
        let records = if forward { &state.redo } else { &state.undo };
        records
            .iter()
            .find(|record| record.token == token)
            .and_then(|record| {
                if forward {
                    record.scene_after.clone()
                } else {
                    record.scene_before.clone()
                }
            })
    })
}

/// Remove records for an asset whose root was permanently removed (the
/// dedicated root removal command keeps its own undo record instead).
#[allow(dead_code)]
pub fn drop_asset(asset_path: &Path) {
    if let Ok(mut state) = history().lock() {
        state.undo.retain(|record| record.asset_path != asset_path);
        state.redo.retain(|record| record.asset_path != asset_path);
    }
}

/// Convenience for tests and hosts that need per-asset record counts.
#[allow(dead_code)]
pub fn record_count() -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    if let Ok(state) = history().lock() {
        for record in state.undo.iter().chain(state.redo.iter()) {
            *counts
                .entry(record.asset_path.to_string_lossy().replace('\\', "/"))
                .or_insert(0) += 1;
        }
    }
    counts
}
