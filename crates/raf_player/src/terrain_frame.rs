//! Retained terrain frame shared by the Play path and the editor viewport.
//!
//! The runtime owns streaming and collision pages. This module converts its
//! read-only render view into renderer-owned meshes only when the render
//! revision, a node placement or a layer set changes. Building happens in the
//! presentation path, never inside the fixed simulation tick or a UI event.

use std::collections::hash_map::DefaultHasher;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use glam::Mat4;
use raf_core::terrain::TerrainLayerDef;
use raf_render::terrain::{
    resolve_layer_materials, TerrainAsset, TerrainLayerMaterial, TerrainRenderFrame, TerrainRoad,
};
use raf_runtime::terrain::RuntimeTerrainSet;
use uuid::Uuid;

/// Everything that invalidates a retained terrain frame.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TerrainFrameKey {
    render_revision: u64,
    nodes: Vec<TerrainNodeKey>,
}

#[derive(Debug, Clone, PartialEq)]
struct TerrainNodeKey {
    uuid: Uuid,
    transform: Mat4,
    layers: u64,
}

impl TerrainFrameKey {
    fn from_runtime(terrain: &RuntimeTerrainSet) -> Option<Self> {
        if !terrain.has_nodes() {
            return None;
        }
        Some(Self {
            render_revision: terrain.render_revision(),
            nodes: terrain
                .render_nodes()
                .map(|node| TerrainNodeKey {
                    uuid: node.uuid,
                    transform: node.transform,
                    layers: layer_set_hash(node.layers),
                })
                .collect(),
        })
    }
}

fn layer_set_hash(layers: &[TerrainLayerDef]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for layer in layers {
        layer.material.hash(&mut hasher);
        layer.tiling.to_bits().hash(&mut hasher);
        layer.preview_color.hash(&mut hasher);
        layer.friction.to_bits().hash(&mut hasher);
        layer.impact_sound.hash(&mut hasher);
    }
    hasher.finish()
}

/// Build a renderer frame from every resident runtime page.
///
/// Layer-weight pages, the node's baked roads and the base-color references
/// resolved from each layer `.rafmat` are passed through so chunk meshes can
/// carry layer weights and road ribbons. Material documents are read once per
/// frame rebuild, which the retained key only triggers when the runtime render
/// revision, a placement or the layer set changes.
pub(crate) fn build_terrain_frame(
    terrain: &RuntimeTerrainSet,
    material_cache: &mut BTreeMap<(PathBuf, u64), Vec<TerrainLayerMaterial>>,
) -> TerrainRenderFrame {
    let mut frame = TerrainRenderFrame::new();
    let project_root = terrain.project_root();
    for node in terrain.render_nodes() {
        // Material documents are read from disk once per layer set, not once
        // per rebuild. Interactive sculpt rebuilds the affected surface per
        // dab, so a per-rebuild disk read would move I/O into the stroke.
        let layer_materials = match project_root {
            Some(root) => {
                let key = (root.to_path_buf(), layer_set_hash(node.layers));
                if let Some(cached) = material_cache.get(&key) {
                    cached.clone()
                } else {
                    let resolved = resolve_layer_materials(root, node.layers);
                    material_cache.insert(key, resolved.clone());
                    resolved
                }
            }
            None => Vec::new(),
        };
        let roads = node
            .roads()
            .iter()
            .map(|road| {
                TerrainRoad::new(road.path.clone()).with_surface_color(road.surface_color)
            })
            .collect::<Vec<_>>();
        let asset = TerrainAsset::new(
            node.uuid,
            node.file,
            node.origin,
            node.transform,
            node.chunk_size_m,
            node.resolution_m,
            node.layers.to_vec(),
        )
        .with_layer_materials(layer_materials)
        .with_roads(roads);
        let mut builder = TerrainRenderFrame::builder(&asset);
        for page in node.pages() {
            // One rejected page must not discard the node's other chunks.
            let _ = builder.push_page(page, node.layer_page(page.chunk));
        }
        frame.extend(builder.build());
    }
    // Frame builds happen on page changes, not per rendered frame, so these
    // warnings cannot spam a steady-state host.
    for warning in frame.warnings() {
        tracing::warn!(target: "terrain", "{warning}");
    }
    if material_cache.len() > 64 {
        material_cache.clear();
    }
    frame
}

/// Retained terrain frame plus the key that produced it.
///
/// Shared by the Play path and the editor viewport preview so both hosts build
/// renderer-owned terrain meshes with the same invalidation rules.
#[derive(Debug, Default)]
pub struct TerrainFrameCache {
    key: Option<TerrainFrameKey>,
    frame: Option<TerrainRenderFrame>,
    /// Resolved layer materials per (project root, layer-set hash).
    materials: BTreeMap<(PathBuf, u64), Vec<TerrainLayerMaterial>>,
}

impl TerrainFrameCache {
    pub fn clear(&mut self) {
        self.key = None;
        self.frame = None;
    }

    /// Return the current frame, rebuilding only when the key changes.
    ///
    /// `None` means the runtime has no terrain nodes; the caller then keeps the
    /// ordinary scene path.
    pub fn frame(&mut self, terrain: &RuntimeTerrainSet) -> Option<&TerrainRenderFrame> {
        let Some(key) = TerrainFrameKey::from_runtime(terrain) else {
            self.clear();
            return None;
        };
        if self.key.as_ref() != Some(&key) {
            let frame = build_terrain_frame(terrain, &mut self.materials);
            self.frame = Some(frame);
            self.key = Some(key);
        }
        self.frame.as_ref()
    }

    #[cfg(test)]
    fn resolve(
        &mut self,
        key: TerrainFrameKey,
        build: impl FnOnce() -> TerrainRenderFrame,
    ) -> &TerrainRenderFrame {
        if self.key.as_ref() != Some(&key) {
            self.frame = Some(build());
            self.key = Some(key);
        }
        self.frame
            .as_ref()
            .expect("the terrain frame is built before it is returned")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    fn key(revision: u64) -> TerrainFrameKey {
        TerrainFrameKey {
            render_revision: revision,
            nodes: Vec::new(),
        }
    }

    fn node_key(transform: Mat4, layers: u64) -> TerrainNodeKey {
        TerrainNodeKey {
            uuid: Uuid::nil(),
            transform,
            layers,
        }
    }

    #[test]
    fn frame_cache_reuses_the_frame_until_the_render_revision_changes() {
        let mut cache = TerrainFrameCache::default();
        let mut builds = 0usize;

        cache.resolve(key(1), || {
            builds += 1;
            TerrainRenderFrame::new()
        });
        cache.resolve(key(1), || {
            builds += 1;
            TerrainRenderFrame::new()
        });
        assert_eq!(builds, 1, "an unchanged key must reuse the frame");
        assert_eq!(cache.key, Some(key(1)));

        cache.resolve(key(2), || {
            builds += 1;
            TerrainRenderFrame::new()
        });
        assert_eq!(builds, 2, "a new revision must rebuild the frame");
        assert_eq!(cache.key, Some(key(2)));
    }

    #[test]
    fn frame_cache_invalidates_on_node_transform_and_layer_changes() {
        let mut cache = TerrainFrameCache::default();
        let mut builds = 0usize;
        let base = TerrainFrameKey {
            render_revision: 7,
            nodes: vec![node_key(Mat4::IDENTITY, 11)],
        };
        cache.resolve(base.clone(), || {
            builds += 1;
            TerrainRenderFrame::new()
        });
        cache.resolve(base, || {
            builds += 1;
            TerrainRenderFrame::new()
        });
        assert_eq!(builds, 1);

        let moved = TerrainFrameKey {
            render_revision: 7,
            nodes: vec![node_key(Mat4::from_translation(Vec3::X), 11)],
        };
        cache.resolve(moved, || {
            builds += 1;
            TerrainRenderFrame::new()
        });
        assert_eq!(builds, 2);

        let relayered = TerrainFrameKey {
            render_revision: 7,
            nodes: vec![node_key(Mat4::from_translation(Vec3::X), 12)],
        };
        cache.resolve(relayered, || {
            builds += 1;
            TerrainRenderFrame::new()
        });
        assert_eq!(builds, 3);
    }

    #[test]
    fn empty_terrain_yields_no_frame_and_clears_the_cache() {
        let mut cache = TerrainFrameCache::default();
        let mut builds = 0usize;
        cache.resolve(key(9), || {
            builds += 1;
            TerrainRenderFrame::new()
        });
        assert_eq!(builds, 1);

        assert!(
            cache.frame(&RuntimeTerrainSet::default()).is_none(),
            "no terrain nodes must keep the scene-only path"
        );
        assert!(cache.key.is_none());
        assert!(cache.frame.is_none());
    }
}
