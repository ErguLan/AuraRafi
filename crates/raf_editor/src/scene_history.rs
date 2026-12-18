//! Snapshot history for editor-owned scene mutations.
//!
//! The core command bus records command metadata, but the editor still needs
//! a state transition that can restore the actual `SceneGraph`. This small
//! bounded snapshot stack is intentionally local to the editor boundary and
//! can later be replaced by granular commands without changing its callers.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use raf_core::scene::SceneGraph;

const DEFAULT_MAX_HISTORY: usize = 128;
/// Snapshots are whole graphs. A count-only cap let a large project retain
/// hundreds of megabytes of undo state and could exhaust memory during a
/// command burst. The estimate is deliberately conservative and cheap; exact
/// serialization is already reserved for save/dirty identity.
const DEFAULT_MAX_HISTORY_BYTES: usize = 96 * 1024 * 1024;
const NODE_BYTES_ESTIMATE: usize = 4096;
const SCENE_BYTES_BASE: usize = 16 * 1024;

#[derive(Debug, Clone)]
pub struct SceneHistory {
    /// Snapshots are shared so the attached-undo token and the editor history
    /// can retain the same scene instead of cloning it twice.
    undo: Vec<Arc<SceneGraph>>,
    redo: Vec<Arc<SceneGraph>>,
    undo_bytes: Vec<usize>,
    redo_bytes: Vec<usize>,
    resident_bytes: usize,
    max_history: usize,
    max_bytes: usize,
}

impl Default for SceneHistory {
    fn default() -> Self {
        Self::with_capacity(DEFAULT_MAX_HISTORY)
    }
}

impl SceneHistory {
    pub fn with_capacity(max_history: usize) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            undo_bytes: Vec::new(),
            redo_bytes: Vec::new(),
            resident_bytes: 0,
            max_history: max_history.max(1),
            max_bytes: DEFAULT_MAX_HISTORY_BYTES,
        }
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.undo_bytes.clear();
        self.redo_bytes.clear();
        self.resident_bytes = 0;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Stores the state before a successful mutation and starts a new branch.
    pub fn record_before(&mut self, scene: SceneGraph) {
        self.record_shared(Arc::new(scene));
    }

    /// Stores an already shared snapshot without cloning the graph.
    pub fn record_shared(&mut self, scene: Arc<SceneGraph>) {
        let bytes = estimated_bytes(&scene);
        self.drop_redo();
        self.undo.push(scene);
        self.undo_bytes.push(bytes);
        self.resident_bytes = self.resident_bytes.saturating_add(bytes);
        self.prune();
    }

    fn drop_redo(&mut self) {
        for bytes in self.redo_bytes.drain(..) {
            self.resident_bytes = self.resident_bytes.saturating_sub(bytes);
        }
        self.redo.clear();
    }

    fn prune(&mut self) {
        while self.undo.len() > self.max_history
            || (self.undo.len() > 1 && self.resident_bytes > self.max_bytes)
        {
            if self.undo.is_empty() {
                break;
            }
            self.undo.remove(0);
            let bytes = self.undo_bytes.remove(0);
            self.resident_bytes = self.resident_bytes.saturating_sub(bytes);
        }
    }

    /// Stores a snapshot for a caller that already knows the graph changed.
    ///
    /// Command executors report the changed flag directly, so re-serializing
    /// the whole scene here only duplicated main-thread work.
    pub fn record_known_change(&mut self, before: SceneGraph) {
        self.record_before(before);
    }

    /// Records a snapshot only when the editor-visible graph actually changed.
    pub fn record_if_changed(&mut self, before: SceneGraph, after: &SceneGraph) -> bool {
        self.record_if_changed_grouped(before, after, false)
    }

    /// Same as `record_if_changed`, but lets a continuous gesture keep one
    /// undo entry (for example a transform slider dragged across many frames).
    pub fn record_if_changed_grouped(
        &mut self,
        before: SceneGraph,
        after: &SceneGraph,
        coalesce: bool,
    ) -> bool {
        if fingerprint(&before) == fingerprint(after) {
            return false;
        }
        if !coalesce {
            self.record_before(before);
        }
        true
    }

    pub fn undo(&mut self, current: &mut SceneGraph) -> bool {
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        let previous_bytes = self.undo_bytes.pop().unwrap_or(0);
        self.resident_bytes = self.resident_bytes.saturating_sub(previous_bytes);
        let current_bytes = estimated_bytes(current);
        self.redo.push(Arc::new(current.clone()));
        self.redo_bytes.push(current_bytes);
        self.resident_bytes = self.resident_bytes.saturating_add(current_bytes);
        *current = (*previous).clone();
        true
    }

    pub fn redo(&mut self, current: &mut SceneGraph) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let next_bytes = self.redo_bytes.pop().unwrap_or(0);
        self.resident_bytes = self.resident_bytes.saturating_sub(next_bytes);
        let current_bytes = estimated_bytes(current);
        self.undo.push(Arc::new(current.clone()));
        self.undo_bytes.push(current_bytes);
        self.resident_bytes = self.resident_bytes.saturating_add(current_bytes);
        self.prune();
        *current = (*next).clone();
        true
    }
}

fn estimated_bytes(scene: &SceneGraph) -> usize {
    SCENE_BYTES_BASE.saturating_add(scene.iter().count().saturating_mul(NODE_BYTES_ESTIMATE))
}

pub(crate) fn scene_fingerprint(scene: &SceneGraph) -> u64 {
    // A clone shares its revision until either graph is edited. Revisions are
    // process-wide, including newly loaded scenes. Only retain two digests
    // (before and after), never a scene or its serialized contents.
    thread_local! {
        static RECENT: std::cell::Cell<[(u64, u64); 2]> =
            const { std::cell::Cell::new([(0, 0); 2]) };
    }
    let revision = scene.document_revision();
    let recent = RECENT.with(|cache| cache.get());
    if let Some((_, hash)) = recent.iter().find(|(key, _)| *key == revision && revision != 0) {
        return *hash;
    }
    // SceneGraph deliberately does not derive Hash because glam values are
    // not hashable. Hash the serialized document instead of Debug: Debug also
    // includes the renderer-local Cell cache, which must not advance the
    // Agent revision when a frame is rendered.
    let mut hasher = DefaultHasher::new();
    match ron::ser::to_string(scene) {
        Ok(serialized) => serialized.hash(&mut hasher),
        Err(_) => format!("{scene:?}").hash(&mut hasher),
    }
    let hash = hasher.finish();
    RECENT.with(|cache| cache.set([(revision, hash), recent[0]]));
    hash
}

fn fingerprint(scene: &SceneGraph) -> u64 {
    scene_fingerprint(scene)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_tracks_independent_edits_of_cloned_scenes() {
        let mut original = SceneGraph::new();
        let id = original.add_root("Root");
        let before = scene_fingerprint(&original);
        let mut other = original.clone();
        other.get_mut(id).unwrap().name = "Branch".into();
        let branch = scene_fingerprint(&other);
        assert_ne!(before, branch);
        assert_eq!(before, scene_fingerprint(&original));
        original.get_mut(id).unwrap().name = "Another".into();
        assert_ne!(branch, scene_fingerprint(&original));
        assert_eq!(branch, scene_fingerprint(&other));
    }

    #[test]
    fn undo_and_redo_restore_scene_state() {
        let mut history = SceneHistory::default();
        let mut scene = SceneGraph::new();
        scene.add_root("Root");
        let before = scene.clone();
        scene.add_root("Second");
        assert!(history.record_if_changed(before, &scene));
        assert!(history.undo(&mut scene));
        assert_eq!(scene.len(), 1);
        assert!(history.redo(&mut scene));
        assert_eq!(scene.len(), 2);
    }

    #[test]
    fn unchanged_snapshot_does_not_create_history_entry() {
        let mut history = SceneHistory::default();
        let scene = SceneGraph::new();
        assert!(!history.record_if_changed(scene.clone(), &scene));
        assert!(!history.can_undo());
    }

    #[test]
    fn grouped_gesture_keeps_one_entry_and_next_gesture_stays_undoable() {
        let mut history = SceneHistory::default();
        let mut scene = SceneGraph::new();
        let first = scene.clone();
        scene.add_root("First");
        assert!(history.record_if_changed_grouped(first, &scene, false));

        let second = scene.clone();
        scene.add_root("Second");
        assert!(history.record_if_changed_grouped(second, &scene, true));
        assert!(history.undo(&mut scene));
        assert_eq!(scene.len(), 0);

        let third = scene.clone();
        scene.add_root("Third");
        assert!(history.record_if_changed_grouped(third, &scene, false));
        assert!(history.undo(&mut scene));
        assert_eq!(scene.len(), 0);
    }
}
