//! Retained assignment of resident chunks to the fixed 81-slot table.
//!
//! Slots are never created or destroyed while streaming: a chunk load,
//! unload or LOD upgrade only changes which chunk owns a slot. The renderer
//! therefore patches geometry through `patch_frame_meshes` and never changes
//! the packet's command topology.
//!
//! Assignments are retained between frames: when a chunk leaves, its slot is
//! freed in place instead of renumbering every later chunk. A new chunk takes
//! the lowest free slot of its LOD, which keeps the update deterministic and
//! bounds a single frame to one geometry patch per residency change.

use std::collections::BTreeMap;
use std::sync::Arc;

use glam::Mat4;
use raf_core::terrain::ChunkCoord;
use uuid::Uuid;

use crate::api_graphic_basic::mesh::BasicMesh;

use super::frame::{
    terrain_slot_key, terrain_slot_range, TerrainChunkEntry, TerrainNodeSlotInfo,
    TerrainRenderFrame, TERRAIN_TOTAL_SLOTS,
};

/// One predeclared slot and the chunk that currently owns it.
#[derive(Debug, Clone)]
pub struct TerrainSlotDraw {
    pub node: Uuid,
    pub slot: usize,
    /// Stable packet slot key: `hash(node, slot)`.
    pub key: u64,
    /// Model transform applied to the slot mesh.
    pub model: Mat4,
    /// Current geometry. Unassigned slots use [`BasicMesh::degenerate`].
    pub mesh: Arc<BasicMesh>,
    /// Fixed upload capacity for the slot's LOD.
    pub capacity_vertices: u32,
    pub capacity_indices: u32,
    /// True when a chunk is currently assigned.
    pub assigned: bool,
}

#[derive(Debug, Clone)]
struct NodeSlots {
    transform: Mat4,
    capacities: [(u32, u32); 4],
    slots: [Option<(ChunkCoord, u8)>; TERRAIN_TOTAL_SLOTS],
}

impl NodeSlots {
    fn new(info: &TerrainNodeSlotInfo) -> Self {
        Self {
            transform: info.transform,
            capacities: info.capacities,
            slots: [None; TERRAIN_TOTAL_SLOTS],
        }
    }

    fn is_compatible(&self, info: &TerrainNodeSlotInfo) -> bool {
        self.transform == info.transform && self.capacities == info.capacities
    }

    fn find_slot(&self, chunk: ChunkCoord) -> Option<usize> {
        self.slots
            .iter()
            .position(|slot| slot.is_some_and(|(current, _)| current == chunk))
    }

    fn free_slot(&mut self, lod: u8) -> Option<usize> {
        let range = terrain_slot_range(lod);
        range
            .clone()
            .find(|index| self.slots[*index].is_none())
            .filter(|index| range.contains(index))
    }
}

/// Retained slot table for every terrain node in the frame.
#[derive(Debug, Default)]
pub struct TerrainSlotTable {
    nodes: BTreeMap<Uuid, NodeSlots>,
    draws: Vec<TerrainSlotDraw>,
    warnings: Vec<String>,
    /// One stable degenerate mesh per slot key. A shared mesh would collapse
    /// all unassigned slots into one registered mesh id, which changes the
    /// command list's mesh count when a chunk appears and invalidates the
    /// retained packet.
    empty_meshes: BTreeMap<u64, Arc<BasicMesh>>,
}

impl TerrainSlotTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Drop all assignments and cached capacity metadata.
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.draws.clear();
        self.warnings.clear();
        self.empty_meshes.clear();
    }

    /// True when the table holds any node.
    pub fn has_nodes(&self) -> bool {
        !self.nodes.is_empty()
    }

    /// Warnings produced by the last [`Self::update`].
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Every predeclared slot in deterministic (node, slot) order.
    pub fn draws(&self) -> &[TerrainSlotDraw] {
        &self.draws
    }

    fn empty_mesh(&mut self, key: u64) -> Arc<BasicMesh> {
        Arc::clone(
            self.empty_meshes
                .entry(key)
                .or_insert_with(|| Arc::new(BasicMesh::degenerate())),
        )
    }

    /// Reconcile the table with the resident chunks of one frame.
    ///
    /// The first pass releases slots for chunks that disappeared or changed
    /// LOD. The second pass assigns new chunks to the lowest free slot of their
    /// LOD. Assignments retained from earlier frames keep their index, so an
    /// unload patches one slot instead of shifting the whole ring.
    pub fn update(&mut self, frame: Option<&TerrainRenderFrame>) {
        self.warnings.clear();
        let Some(frame) = frame else {
            if !self.nodes.is_empty() {
                self.clear();
            }
            return;
        };
        let mut nodes: BTreeMap<Uuid, NodeSlots> = BTreeMap::new();
        for info in frame.slot_nodes() {
            let slots = self
                .nodes
                .get(&info.node)
                .filter(|existing| existing.is_compatible(info))
                .cloned()
                .unwrap_or_else(|| NodeSlots::new(info));
            nodes.insert(info.node, slots);
        }
        if nodes.len() > crate::terrain::TERRAIN_MAX_SLOTTED_NODES {
            for uuid in nodes
                .keys()
                .skip(crate::terrain::TERRAIN_MAX_SLOTTED_NODES)
            {
                self.warnings.push(format!(
                    "terrain node {uuid} exceeds the {}-node slot table budget; chunks use the rebuild path",
                    crate::terrain::TERRAIN_MAX_SLOTTED_NODES
                ));
            }
            let kept: Vec<Uuid> = nodes
                .keys()
                .take(crate::terrain::TERRAIN_MAX_SLOTTED_NODES)
                .copied()
                .collect();
            nodes.retain(|uuid, _| kept.contains(uuid));
        }
        self.nodes = nodes;
        // Release stale assignments before assigning new chunks so an upgrade
        // can reuse the slot it frees in the same update.
        let chunks: Vec<&TerrainChunkEntry> = frame.chunks().iter().collect();
        for (node_uuid, node) in self.nodes.iter_mut() {
            for slot in node.slots.iter_mut() {
                let keep = slot.is_some_and(|(chunk, lod)| {
                    chunks.iter().any(|entry| {
                        entry.node == *node_uuid && entry.chunk == chunk && entry.lod == lod
                    })
                });
                if !keep {
                    *slot = None;
                }
            }
        }
        for entry in chunks {
            let Some(node) = self.nodes.get_mut(&entry.node) else {
                continue;
            };
            if node.find_slot(entry.chunk).is_some() {
                continue;
            }
            let Some((capacity_vertices, capacity_indices)) =
                node.capacities.get(entry.lod as usize).copied()
            else {
                self.warnings.push(format!(
                    "terrain chunk ({}, {}) has no slot budget for LOD {}",
                    entry.chunk.x, entry.chunk.z, entry.lod
                ));
                continue;
            };
            if entry.mesh.vertices.len() > capacity_vertices as usize
                || entry.mesh.indices.len() > capacity_indices as usize
            {
                self.warnings.push(format!(
                    "terrain chunk ({}, {}) exceeds its LOD {} slot capacity; it uses the rebuild path",
                    entry.chunk.x, entry.chunk.z, entry.lod
                ));
                continue;
            }
            let Some(slot) = node.free_slot(entry.lod) else {
                self.warnings.push(format!(
                    "terrain chunk ({}, {}) found no free LOD {} slot; it uses the rebuild path",
                    entry.chunk.x, entry.chunk.z, entry.lod
                ));
                continue;
            };
            node.slots[slot] = Some((entry.chunk, entry.lod));
        }

        self.draws.clear();
        let mut lookup: BTreeMap<(Uuid, ChunkCoord), &TerrainChunkEntry> = BTreeMap::new();
        for entry in frame.chunks() {
            lookup.insert((entry.node, entry.chunk), entry);
        }
        let nodes = std::mem::take(&mut self.nodes);
        for (node, slots) in &nodes {
            for slot in 0..TERRAIN_TOTAL_SLOTS {
                let lod = lod_for_slot(slot);
                let (capacity_vertices, capacity_indices) =
                    slots.capacities.get(lod as usize).copied().unwrap_or((0, 0));
                let assigned = slots.slots[slot];
                let entry = assigned.and_then(|(chunk, _)| lookup.get(&(*node, chunk)).copied());
                let key = terrain_slot_key(*node, slot);
                let mesh = match entry {
                    Some(entry) => Arc::clone(&entry.mesh),
                    None => self.empty_mesh(key),
                };
                self.draws.push(TerrainSlotDraw {
                    node: *node,
                    slot,
                    key,
                    model: entry.map_or(slots.transform, |entry| entry.model),
                    mesh,
                    capacity_vertices,
                    capacity_indices,
                    assigned: entry.is_some(),
                });
            }
        }
        self.nodes = nodes;
        // Drop empty-mesh entries for nodes that disappeared.
        let live: std::collections::BTreeSet<u64> =
            self.draws.iter().map(|draw| draw.key).collect();
        self.empty_meshes.retain(|key, _| live.contains(key));
    }

    /// Chunks that did not fit the slot table. Callers submit them as ordinary
    /// draws, which may rebuild the packet but never silently drop terrain.
    pub fn fallback_chunks<'a>(
        &self,
        frame: &'a TerrainRenderFrame,
    ) -> Vec<&'a TerrainChunkEntry> {
        let assigned: std::collections::BTreeSet<(Uuid, ChunkCoord)> = self
            .nodes
            .iter()
            .flat_map(|(node, slots)| {
                slots.slots.iter().flatten().map(move |(chunk, _)| (*node, *chunk))
            })
            .collect();
        frame
            .chunks()
            .iter()
            .filter(|entry| !assigned.contains(&(entry.node, entry.chunk)))
            .collect()
    }
}

/// LOD that owns one slot index in the fixed table.
pub fn lod_for_slot(slot: usize) -> u8 {
    let mut boundary = 0usize;
    for (lod, count) in super::frame::TERRAIN_SLOTS_PER_LOD.iter().enumerate() {
        boundary += count;
        if slot < boundary {
            return lod as u8;
        }
    }
    3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_ranges_cover_every_lod_without_overlap() {
        assert_eq!(terrain_slot_range(0), 0..9);
        assert_eq!(terrain_slot_range(1), 9..25);
        assert_eq!(terrain_slot_range(2), 25..49);
        assert_eq!(terrain_slot_range(3), 49..81);
        for slot in 0..TERRAIN_TOTAL_SLOTS {
            let lod = lod_for_slot(slot);
            assert!(terrain_slot_range(lod).contains(&slot));
        }
        for lod in 0..4u8 {
            let range = terrain_slot_range(lod);
            assert_eq!(range.len(), super::super::TERRAIN_SLOTS_PER_LOD[lod as usize]);
        }
    }

    #[test]
    fn slot_keys_are_stable_and_unique_per_node_and_slot() {
        let node = Uuid::from_u128(7);
        let mut seen = std::collections::BTreeSet::new();
        for slot in 0..TERRAIN_TOTAL_SLOTS {
            assert!(seen.insert(terrain_slot_key(node, slot)));
        }
        assert_ne!(terrain_slot_key(node, 0), terrain_slot_key(Uuid::from_u128(8), 0));
        assert_eq!(terrain_slot_key(node, 5), terrain_slot_key(node, 5));
    }
}
