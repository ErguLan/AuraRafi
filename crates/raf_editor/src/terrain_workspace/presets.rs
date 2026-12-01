//! Terrain presets and their bounded thumbnail cache.
//!
//! The preset catalog, the dab recipes and the shaded-relief previews belong
//! to the terrain domain. The editor only owns the bounded cache that keeps
//! the decoded previews addressable by the retained surface.

use raf_core::terrain::{render_preset_preview, terrain_presets, TerrainPresetPreview};

use std::collections::VecDeque;

/// Edge used for the generated preset thumbnails, in pixels.
pub const TERRAIN_PRESET_THUMBNAIL_PX: u32 = 192;

/// Image resource key of one preset thumbnail.
pub fn thumbnail_image_key(preset_id: &str) -> String {
    format!("editor.terrain.preset.{preset_id}")
}

/// Content-addressed image key for one generated preview.
pub fn thumbnail_image_key_with_hash(preset_id: &str, hash: u64) -> String {
    format!("editor.terrain.preset.{preset_id}.{hash:016x}")
}

/// Every preset exposed by the terrain domain, in UI order.
pub fn presets() -> &'static [raf_core::terrain::TerrainPreset] {
    terrain_presets()
}

/// Resolves one preset by id.
pub fn preset_by_id(id: &str) -> Option<&'static raf_core::terrain::TerrainPreset> {
    raf_core::terrain::terrain_preset(id)
}

/// Lifecycle of one preset thumbnail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerrainThumbnailState {
    /// The preview has not been generated yet.
    Pending,
    /// A decoded preview is available under this image resource key.
    Ready {
        image_key: String,
        /// Pixel hash reported by `terrain.brush_preview`.
        hash: u64,
    },
    /// The preview could not be generated.
    Failed,
}

/// Bounded cache of preset thumbnails.
///
/// Previews are CPU shaded-relief renders, so the cache is deliberately small
/// and the editor generates them one at a time.
#[derive(Debug, Clone, Default)]
pub struct TerrainThumbnailCache {
    entries: VecDeque<(String, TerrainThumbnailState)>,
}

impl TerrainThumbnailCache {
    /// Largest number of cached thumbnails.
    pub const CAPACITY: usize = 16;

    pub fn state(&self, preset_id: &str) -> Option<&TerrainThumbnailState> {
        self.entries
            .iter()
            .find(|(id, _)| id == preset_id)
            .map(|(_, state)| state)
    }

    /// Returns the next preset that still needs a preview.
    ///
    /// The editor calls this once per frame so the UI thread never blocks on
    /// more than a single shaded relief.
    pub fn next_pending(&self) -> Option<&str> {
        self.entries
            .iter()
            .find(|(_, state)| matches!(state, TerrainThumbnailState::Pending))
            .map(|(id, _)| id.as_str())
    }

    /// Marks a preset as pending.
    pub fn request(&mut self, preset_id: &str) -> bool {
        match self.state(preset_id) {
            Some(TerrainThumbnailState::Pending) | Some(TerrainThumbnailState::Ready { .. }) => {
                false
            }
            _ => {
                self.set(preset_id.to_string(), TerrainThumbnailState::Pending);
                true
            }
        }
    }

    pub fn insert_ready(
        &mut self,
        preset_id: &str,
        image_key: impl Into<String>,
        hash: u64,
    ) {
        self.set(
            preset_id.to_string(),
            TerrainThumbnailState::Ready {
                image_key: image_key.into(),
                hash,
            },
        );
    }

    /// Content hash of a ready preview, used to skip redundant PNG decoding.
    pub fn ready_hash(&self, preset_id: &str) -> Option<u64> {
        match self.state(preset_id) {
            Some(TerrainThumbnailState::Ready { hash, .. }) => Some(*hash),
            _ => None,
        }
    }

    pub fn insert_failed(&mut self, preset_id: &str) {
        self.set(preset_id.to_string(), TerrainThumbnailState::Failed);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn set(&mut self, preset_id: String, state: TerrainThumbnailState) {
        if let Some(entry) = self.entries.iter_mut().find(|(id, _)| *id == preset_id) {
            entry.1 = state;
            return;
        }
        self.entries.push_back((preset_id, state));
        while self.entries.len() > Self::CAPACITY {
            self.entries.pop_front();
        }
    }
}

/// Generates one shaded-relief preview.
pub fn generate_preview(preset_id: &str) -> Result<TerrainPresetPreview, String> {
    render_preset_preview(preset_id, TERRAIN_PRESET_THUMBNAIL_PX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_domain_exposes_the_authored_shape_recipes() {
        let ids: Vec<&str> = presets().iter().map(|preset| preset.id).collect();
        for expected in [
            "mountain",
            "hill",
            "plateau",
            "crater",
            "valley",
            "river",
            "cliff",
            "island",
            "plain",
            "flat_road",
        ] {
            assert!(ids.contains(&expected), "missing preset {expected}");
        }
    }

    #[test]
    fn the_thumbnail_cache_is_bounded_and_reports_pending_work_once() {
        let mut cache = TerrainThumbnailCache::default();
        assert!(cache.request("mountain"));
        assert!(!cache.request("mountain"));
        assert_eq!(cache.next_pending(), Some("mountain"));
        cache.insert_ready("mountain", thumbnail_image_key("mountain"), 0xfeed);
        assert_eq!(cache.ready_hash("mountain"), Some(0xfeed));
        assert!(cache.next_pending().is_none());
        for index in 0..(TerrainThumbnailCache::CAPACITY + 8) {
            cache.request(&format!("preset-{index}"));
        }
        assert!(cache.len() <= TerrainThumbnailCache::CAPACITY);
    }
}
