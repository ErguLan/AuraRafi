//! The retained rendering contract that editor surfaces can emit directly.
//! Native code and the benchmark reference remain behind the executor boundary.

mod baked;
mod contract;
mod coverage;
mod encode;
mod paint_style;
mod paint_updates;
pub mod startup;

/// The frame-patch batch is an internal wiring detail; only its outcome is
/// public so callers can tell a deferral from a fatal or unsupported patch.
use crate::device::PatchItem;
/// One resident in a layered composition. Re-exported here because `device` is
/// an implementation module; backends and hosts compose through `product`.
pub use crate::device::{Layer, PatchOutcome, PatchReport};
pub use baked::*;
pub use contract::*;
pub use coverage::{Coverage, Feature, CAD_COVERAGE, COVERAGE};
pub use paint_style::{
    ImageFit, ImageLayout, LinearGradient, NineSlice, PaintBorder, PaintStyle, RoundedClip, Side,
    MAX_DECLARED_CLIPS, MAX_ROUNDED_CLIPS,
};
pub use paint_updates::TexturePatch;

use std::{
    collections::HashMap,
    ops::Range,
    sync::atomic::{AtomicU64, Ordering},
};

use crate::{
    capabilities::GraphicsMemoryBudget, handles::MeshHandle, AdapterInfo, Backend, Device, Error,
    FrameMetrics, Instance, Output, ResourcePatch, Result, Vertex,
};

use self::encode::InstanceStyle;

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct PacketKey(pub u64);

/// Valid only on the device and for the resident generation that created it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PacketHandle {
    owner: u64,
    native: MeshHandle,
    key: PacketKey,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MeshSpan {
    pub vertices: Range<u32>,
    pub indices: Option<Range<u32>>,
}

/// One in-place replacement of a retained [`MeshSlot`](crate::product::MeshSlot).
#[derive(Clone, Copy, Debug)]
pub struct MeshSlotPatch<'a> {
    pub slot: u32,
    pub vertices: &'a [Vertex],
    /// Slot-local triangle indices. AGB offsets them into the packet stream and
    /// pads the remaining capacity with degenerate triangles.
    pub indices: &'a [u32],
}

struct Entry {
    native: MeshHandle,
    revision: u64,
    clear: [f32; 4],
    meshes: HashMap<(u32, bool), MeshSpan>,
    slots: HashMap<u32, MeshSlotSpan>,
    instances: HashMap<usize, Range<u32>>,
    instance_styles: HashMap<usize, InstanceStyle>,
    /// Compact packet shape used in first-draw failure diagnostics.
    summary: String,
}

/// Device-scoped cache. Callers retain the source of truth and can replay it
/// after device loss. A draw updates only uniforms and references GPU residency.
pub struct ProductDevice<B: Backend> {
    device: Device<B>,
    owner: u64,
    entries: HashMap<PacketKey, Entry>,
    budget: GraphicsMemoryBudget,
}

/// Adds backend and packet context to a drawing failure. Recovery-relevant
/// variants are returned unchanged so hosts can still reconfigure the surface
/// or report device loss.
fn draw_error(backend: &str, operation: &str, summary: &str, error: Error) -> Error {
    match error {
        Error::Backend(message) => Error::Backend(format!(
            "{backend} {operation} failed ({summary}): {message}"
        )),
        other => other,
    }
}

impl<B: Backend> ProductDevice<B> {
    pub fn new(backend: B, budget: GraphicsMemoryBudget) -> Result<Self> {
        let owner = NEXT_OWNER
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                next.checked_add(1)
            })
            .map_err(|_| Error::Invalid("graphics device identity exhausted"))?;
        Ok(Self {
            device: Device::new(backend, budget)?,
            owner,
            entries: HashMap::new(),
            budget,
        })
    }

    pub fn scene_samples(&self) -> u32 {
        self.device.scene_samples()
    }

    pub fn configure(&mut self, extent: [u32; 2], output: Output) -> Result<()> {
        self.device.configure(extent, output)
    }

    pub fn info(&self) -> &AdapterInfo {
        self.device.info()
    }

    pub fn supports_shadows(&self) -> bool {
        self.device.supports_shadows()
    }

    /// True when the executor owns the bounded local spot-shadow atlas.
    /// Backends that return false keep local lighting but never sample a
    /// shadow atlas.
    pub fn supports_local_shadows(&self) -> bool {
        self.device.supports_local_shadows()
    }

    pub fn supports_scene_filter(&self) -> bool {
        self.device.supports_scene_filter()
    }

    /// True when this device can draw the scene and UI packets in one pass.
    /// Hosts keep the single-packet composition when this returns false.
    pub fn supports_layers(&self) -> bool {
        self.device.supports_layers()
    }

    /// True when the executor accepts per-frame instance patches on a retained
    /// packet. Upper layers keep the full-packet fingerprint when false.
    pub fn supports_frame_instance_patches(&self) -> bool {
        self.device.supports_frame_instance_patches()
    }

    /// True when the executor accepts fixed mesh-slot geometry patches.
    pub fn supports_frame_mesh_patches(&self) -> bool {
        self.device.supports_frame_mesh_patches()
    }

    pub fn ledger(&self) -> crate::memory_ledger::GraphicsLedgerSnapshot {
        self.device.ledger()
    }

    /// Builds the packet only for a new revision. A replacement is admitted
    /// while the previous generation remains resident, so failure preserves it.
    pub fn prepare(
        &mut self,
        key: PacketKey,
        revision: u64,
        build: impl FnOnce() -> ProductPacket,
    ) -> Result<PacketHandle> {
        let previous = self.entries.get(&key);
        if let Some(previous) = previous {
            if revision < previous.revision {
                return Err(Error::Invalid("obsolete graphics packet revision"));
            }
            if revision == previous.revision {
                return Ok(self.handle(key, previous.native));
            }
        } else if self.entries.len() >= self.budget.mesh_cache_entries as usize {
            return Err(Error::Budget {
                requested: 1,
                available: 0,
            });
        }
        let encoded = encode::encode(build(), self.device.workload_budget())?;
        let native = match previous {
            Some(previous) => self.device.replace(previous.native, &encoded.workload)?,
            None => self.device.upload(&encoded.workload)?,
        };
        self.entries.insert(
            key,
            Entry {
                native,
                revision,
                clear: encoded.clear,
                meshes: encoded.meshes,
                slots: encoded.slots,
                instances: encoded.instances,
                instance_styles: encoded.instance_styles,
                summary: format!(
                    "{} batches, {} textures, {} vertices, {} instances",
                    encoded.workload.batches.len(),
                    encoded.workload.textures.len(),
                    encoded.workload.vertices.len(),
                    encoded.workload.instances.len(),
                ),
            },
        );
        Ok(self.handle(key, native))
    }

    /// Re-applies the frame instances and the streamed slot geometry of one
    /// retained packet in a single executor submission.
    ///
    /// Both lists are optional: a frame that only moved objects passes `&[]`
    /// for `slots`, and a frame that only streamed terrain passes `&[]` for
    /// `instances`. Sending both through one call is what keeps the interactive
    /// path at one begin/submit/fence per frame instead of one fence per range
    /// or per slot.
    ///
    /// `instances` pairs the packet command ordinal with the new instance list;
    /// the list length must match the encoded range. The executor reapplies the
    /// stored pipeline/shadow flags and material tint. `slots` replaces the
    /// geometry of retained mesh slots without rebuilding the packet: slot-local
    /// indices are offset into the prepared stream and the index capacity is
    /// padded with degenerate triangles, so a smaller LOD never leaves stale
    /// triangles addressable by the fixed draw.
    ///
    /// Packet topology, meshes, textures and the device revision stay untouched.
    /// A budget denial is reported as [`PatchOutcome::Deferred`]: the resident
    /// keeps its previous contents, no range is partially written, and the
    /// caller repeats the same request on the next frame instead of rebuilding.
    pub fn apply_frame_patches(
        &mut self,
        handle: PacketHandle,
        instances: &[(usize, &[Instance])],
        slots: &[MeshSlotPatch<'_>],
    ) -> Result<PatchOutcome> {
        if !slots.is_empty() && !self.device.supports_frame_mesh_patches() {
            return Err(Error::Unsupported("mesh slot patches on this executor"));
        }
        if instances.is_empty() && slots.is_empty() {
            return Ok(PatchOutcome::Applied(PatchReport::default()));
        }
        let mut merged: Vec<(u32, Vec<Instance>)> = Vec::with_capacity(instances.len());
        // (vertex_first, vertices, index_first, slice into the index scratch)
        let mut prepared: Vec<(u32, &[Vertex], u32, Range<usize>)> =
            Vec::with_capacity(slots.len());
        let mut index_scratch: Vec<u32> = Vec::new();
        {
            let entry = self.entry(handle)?;
            if !instances.is_empty() {
                let mut sorted = Vec::with_capacity(instances.len());
                for (command, list) in instances {
                    let range = entry
                        .instances
                        .get(command)
                        .cloned()
                        .ok_or(Error::Invalid("instance patch on an unknown command"))?;
                    if range.len() != list.len() {
                        return Err(Error::Invalid(
                            "instance patch length does not match the retained command",
                        ));
                    }
                    let style = entry
                        .instance_styles
                        .get(command)
                        .copied()
                        .ok_or(Error::Invalid("instance patch has no retained style"))?;
                    let mut data = Vec::with_capacity(list.len());
                    for instance in list.iter().copied() {
                        let mut instance = instance;
                        if !instance
                            .transform
                            .as_flattened()
                            .iter()
                            .chain(instance.tint.iter())
                            .all(|value| value.is_finite())
                        {
                            return Err(Error::Invalid(
                                "instance patch contains a non-finite value",
                            ));
                        }
                        // The packet owns the material and pipeline bits, while
                        // the high byte is a per-frame baked-slot selection that
                        // must survive an instance patch.
                        instance.raster_kind = (style.raster_kind & !baked::RASTER_BAKED_MASK)
                            | (instance.raster_kind & baked::RASTER_BAKED_MASK);
                        encode::multiply(&mut instance.tint, style.tint);
                        data.push(instance);
                    }
                    sorted.push((range.start, data));
                }
                // Commands usually append their instances in packet order, so
                // several moving objects sit in one contiguous range. Merging
                // them removes redundant staging copies and ranges.
                sorted.sort_unstable_by_key(|(first, _)| *first);
                for (first, data) in sorted {
                    if let Some((last_first, last_data)) = merged.last_mut() {
                        let contiguous = (*last_first as usize).saturating_add(last_data.len())
                            == first as usize;
                        if contiguous {
                            last_data.extend_from_slice(&data);
                            continue;
                        }
                    }
                    merged.push((first, data));
                }
            }
            if !slots.is_empty() {
                // One scratch stream sized from the declared slot capacities,
                // so the batch never allocates one padded vector per slot.
                let mut capacity = 0_usize;
                for patch in slots {
                    let span = entry
                        .slots
                        .get(&patch.slot)
                        .ok_or(Error::Invalid("mesh slot patch on an unknown slot"))?;
                    capacity = capacity.saturating_add(span.indices.len());
                }
                index_scratch.reserve(capacity);
                for patch in slots {
                    let span = entry
                        .slots
                        .get(&patch.slot)
                        .ok_or(Error::Invalid("mesh slot patch on an unknown slot"))?;
                    let capacity_vertices = span.vertices.len();
                    let capacity_indices = span.indices.len();
                    if patch.vertices.len() > capacity_vertices
                        || patch.indices.len() > capacity_indices
                        || patch.indices.len() % 3 != 0
                        || patch.vertices.iter().any(|vertex| {
                            !vertex
                                .position
                                .iter()
                                .chain(&vertex.uv)
                                .chain(&vertex.rgba)
                                .chain(&vertex.normal)
                                .chain(&vertex.uv1)
                                .all(|value| value.is_finite())
                        })
                        || patch
                            .indices
                            .iter()
                            .any(|index| *index as usize >= patch.vertices.len().max(1))
                    {
                        return Err(Error::Invalid("mesh slot patch exceeds its capacity"));
                    }
                    let start = index_scratch.len();
                    index_scratch.extend(
                        patch
                            .indices
                            .iter()
                            .map(|index| span.vertices.start + *index),
                    );
                    index_scratch.resize(start + capacity_indices, span.vertices.start);
                    prepared.push((
                        span.vertices.start,
                        patch.vertices,
                        span.indices.start,
                        start..index_scratch.len(),
                    ));
                }
            }
        }
        let mut items: Vec<PatchItem<'_>> = Vec::with_capacity(merged.len() + prepared.len());
        for (first, data) in &merged {
            items.push(PatchItem {
                resident: handle.native,
                patch: ResourcePatch::Instances {
                    first: *first,
                    data: data.as_slice(),
                },
            });
        }
        for (vertex_first, vertices, index_first, range) in &prepared {
            items.push(PatchItem {
                resident: handle.native,
                patch: ResourcePatch::Mesh {
                    vertex_first: *vertex_first,
                    vertices: *vertices,
                    index_first: *index_first,
                    indices: &index_scratch[range.clone()],
                },
            });
        }
        self.device.patch_many(&items)
    }

    /// Instance-only wrapper around [`ProductDevice::apply_frame_patches`].
    pub fn patch_frame_instances(
        &mut self,
        handle: PacketHandle,
        patches: &[(usize, &[Instance])],
    ) -> Result<PatchOutcome> {
        self.apply_frame_patches(handle, patches, &[])
    }

    /// Slot-only wrapper around [`ProductDevice::apply_frame_patches`].
    pub fn patch_frame_meshes(
        &mut self,
        handle: PacketHandle,
        patches: &[MeshSlotPatch<'_>],
    ) -> Result<PatchOutcome> {
        self.apply_frame_patches(handle, &[], patches)
    }

    /// Locates a source mesh in the prepared native streams. A mesh used by
    /// both pipelines has a separate unlit and lit span.
    pub fn mesh_span(
        &self,
        handle: PacketHandle,
        mesh: u32,
        lit: bool,
    ) -> Result<Option<MeshSpan>> {
        Ok(self.entry(handle)?.meshes.get(&(mesh, lit)).cloned())
    }

    /// Instance upload range for a DrawMesh or DrawMeshBatch command by ordinal.
    /// Instance tints already include their material tint in the native stream.
    pub fn instance_span(
        &self,
        handle: PacketHandle,
        command: usize,
    ) -> Result<Option<Range<u32>>> {
        Ok(self.entry(handle)?.instances.get(&command).cloned())
    }

    /// Advances the source revision only after the patch has been accepted.
    /// Offsets address the prepared packet's streams, not source mesh indices.
    pub fn patch(
        &mut self,
        handle: PacketHandle,
        expected_revision: u64,
        revision: u64,
        patch: ResourcePatch<'_>,
    ) -> Result<()> {
        let entry = self.entry(handle)?;
        if entry.revision != expected_revision || revision <= expected_revision {
            return Err(Error::Invalid("obsolete graphics patch revision"));
        }
        self.device.patch(handle.native, patch)?;
        self.entries.get_mut(&handle.key).unwrap().revision = revision;
        Ok(())
    }

    pub fn draw(&mut self, handle: PacketHandle, uniforms: &FrameUniforms) -> Result<FrameMetrics> {
        let clear = self.entry(handle)?.clear;
        let backend = self.info().backend.to_string();
        let summary = self
            .entries
            .get(&handle.key)
            .map(|entry| entry.summary.clone())
            .unwrap_or_else(|| "unknown packet".to_string());
        let raster = uniforms
            .raster(clear)
            .map_err(|error| draw_error(&backend, "uniforms", &summary, error))?;
        self.device
            .draw_product(handle.native, raster)
            .map_err(|error| draw_error(&backend, "draw", &summary, error))
    }

    /// Draws ordered packets in one target acquisition and one submit.
    ///
    /// The first packet supplies the target clear, which is the scene packet
    /// when a scene layer exists and the UI packet otherwise. Every handle must
    /// belong to this device. Executors without layered support reject more
    /// than one handle.
    pub fn draw_layers(
        &mut self,
        handles: &[PacketHandle],
        uniforms: &FrameUniforms,
    ) -> Result<FrameMetrics> {
        let first = handles
            .first()
            .ok_or(Error::Invalid("layered draw needs at least one packet"))?;
        let clear = self.entry(*first)?.clear;
        let backend = self.info().backend.to_string();
        let summary = handles
            .iter()
            .filter_map(|handle| self.entries.get(&handle.key))
            .map(|entry| entry.summary.as_str())
            .collect::<Vec<_>>()
            .join(" | ");
        let mut natives = Vec::with_capacity(handles.len());
        for handle in handles {
            natives.push(self.entry(*handle)?.native);
        }
        let raster = uniforms
            .raster(clear)
            .map_err(|error| draw_error(&backend, "uniforms", &summary, error))?;
        self.device
            .draw_product_layers(&natives, raster)
            .map_err(|error| draw_error(&backend, "layered draw", &summary, error))
    }

    pub fn release(&mut self, handle: PacketHandle) -> Result<()> {
        self.entry(handle)?;
        self.device.release(handle.native)?;
        self.entries.remove(&handle.key);
        Ok(())
    }

    pub fn wait(&mut self) -> Result<()> {
        self.device.wait()
    }

    /// Blocking readback for tooling. Call away from the interactive event loop.
    pub fn capture(&mut self) -> Result<Vec<u8>> {
        self.device.capture()
    }

    fn entry(&self, handle: PacketHandle) -> Result<&Entry> {
        self.entries
            .get(&handle.key)
            .filter(|entry| handle.owner == self.owner && handle.native == entry.native)
            .ok_or(Error::Invalid("stale or foreign graphics packet"))
    }

    fn handle(&self, key: PacketKey, native: MeshHandle) -> PacketHandle {
        PacketHandle {
            owner: self.owner,
            key,
            native,
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_rafui_paint;
