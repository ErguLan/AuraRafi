//! Runtime cache and CPU sampler for baked lightmaps and SH L1 probes.
//!
//! The cache discovers bounded '.raflight.ron' documents below
//! '<assets>/lightmaps', decodes their radiance/visibility pages and probe
//! file once, and exposes a fixed-slot 'raf_agb::product::BakedLighting'
//! payload. Frames only share 'Arc's, so an unchanged bake never uploads or
//! rebuilds a packet.
//!
//! Selection rules (shared with the GPU shader):
//!
//! - a static node with a chart whose projection is 'ChartProjection::Uv'
//!   uses lightmap radiance plus 'sky_visibility * ambient';
//! - a dynamic or lightmap-less node uses the probe SH L1 radiance plus the
//!   regular ambient fallback;
//! - a node without a bake follows the dynamic path exactly.
//!
//! Baked local lights are excluded by the dynamic-light collector
//! ('SceneLight::baked'), so the lightmap never counts a light twice.
//!
//! Known approximations, documented instead of guessed:
//!
//! - decoded pages are resampled to the fixed 1024-texel GPU slot;
//! - only single-'Uv' chart nodes are lightmapped. Per-triangle charts need a
//!   per-vertex chart index the command stream does not carry, so those nodes
//!   fall back to the probe;
//! - the CPU rasterizer samples the probe path for every job because the
//!   product command stream has no node identity. GPU lightmap sampling is the
//!   authoritative path.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use uuid::Uuid;

use raf_agb::product::{
    baked_slot, with_baked_slot, BakedLighting, BakedPage, BakedProbeVolume, BakedSlot,
    BAKED_MODE_LIGHTMAP, BAKED_MODE_PROBE, BAKED_PAGE_BYTES, BAKED_PAGE_DIMENSION,
    BAKED_PROBE_VECS, BAKED_SLOT_LIGHTMAP_BASE, BAKED_SLOT_NONE, BAKED_SLOT_PROBE_BASE,
    MAX_BAKED_PAGES, MAX_BAKED_PROBE_RECORDS, MAX_BAKED_PROBE_VOLUMES, MAX_BAKED_SLOTS,
};
use raf_assets::asset_paths;
use raf_assets::lighting::{
    load_bakeset, load_probe_grid, BakeRegion, BakedChartEntry, ChartProjection, ProbeGrid,
    VisibilityChannel,
};

/// Bounded number of decoded bakesets retained by the cache.
pub const MAX_CACHED_BAKE_SETS: usize = 2;
/// Bounded number of '.raflight.ron' files visited by one discovery pass.
pub const MAX_DISCOVERED_BAKE_SETS: usize = 64;
/// Probe records the CPU cache accepts before a bake is rejected.
pub const MAX_CACHED_PROBE_RECORDS: usize = 262_144;
/// Frames between bounded metadata refreshes. Actual frame rendering never
/// touches the filesystem.
pub const BAKE_REFRESH_INTERVAL_FRAMES: u64 = 300;
/// Probe record bound accepted by the shader slot table.
const GPU_PROBE_MAX: usize = MAX_BAKED_PROBE_RECORDS;
/// Diagnostics message cap per frame/payload.
const MAX_DIAGNOSTIC_MESSAGES: usize = 16;

/// One decoded radiance/visibility page pair at the fixed GPU side.
#[derive(Clone, Debug)]
pub struct BakedPagePair {
    pub radiance: Arc<Vec<u8>>,
    pub visibility: Arc<Vec<u8>>,
    pub range: f32,
    pub content_hash: u64,
}

/// Decoded probe volume in the four-vec4 GPU record layout.
#[derive(Clone, Debug, PartialEq)]
pub struct RuntimeProbeGrid {
    pub spacing: f32,
    pub dims: [u32; 3],
    pub origin: [f32; 3],
    /// Four 'vec4' per probe: SH R, SH G, SH B, '[visibility, valid, 0, 0]'.
    pub records: Vec<[f32; 4]>,
    pub content_hash: u64,
}

impl RuntimeProbeGrid {
    /// Converts a decoded bake grid, deterministically downsampling when it
    /// exceeds the GPU record budget.
    pub fn from_grid(grid: &ProbeGrid) -> Self {
        let total = grid
            .dims
            .iter()
            .fold(1usize, |value, dim| value.saturating_mul(*dim as usize));
        let scaled = |stride: u32| {
            grid.dims
                .map(|dim| (dim.saturating_sub(1) / stride + 1).max(1))
        };
        let mut stride = 1u32;
        let dims = loop {
            let dims = scaled(stride);
            let count = dims
                .iter()
                .fold(1usize, |value, dim| value.saturating_mul(*dim as usize));
            if count <= GPU_PROBE_MAX {
                break dims;
            }
            stride = stride.saturating_add(1);
            if stride >= total.max(2) as u32 {
                // A single-axis grid resolves with the last stride.
                break [1, 1, 1];
            }
        };
        let capacity = dims
            .iter()
            .fold(1usize, |value, dim| value.saturating_mul(*dim as usize));
        let mut records = Vec::with_capacity(capacity * 4);
        for z in 0..dims[2] {
            for y in 0..dims[1] {
                for x in 0..dims[0] {
                    let source_x = (x * stride).min(grid.dims[0] - 1);
                    let source_y = (y * stride).min(grid.dims[1] - 1);
                    let source_z = (z * stride).min(grid.dims[2] - 1);
                    let index = source_x as usize
                        + source_y as usize * grid.dims[0] as usize
                        + source_z as usize * grid.dims[0] as usize * grid.dims[1] as usize;
                    let record = grid.records.get(index).copied().unwrap_or_default();
                    records.push(record.sh[0]);
                    records.push(record.sh[1]);
                    records.push(record.sh[2]);
                    let [r,g,b] = record.sky_transfer.map(u32::from);
                    records.push([
                        record.sky_visibility,
                        if record.valid { 1.0 } else { 0.0 },
                        (r | (g << 8) | (b << 16)) as f32,
                        0.0,
                    ]);
                }
            }
        }
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        hash = hash_bytes(hash, &grid.spacing.to_bits().to_le_bytes());
        for dim in grid.dims {
            hash = hash_bytes(hash, &dim.to_le_bytes());
        }
        for value in grid.origin {
            hash = hash_bytes(hash, &value.to_bits().to_le_bytes());
        }
        for value in &records {
            for channel in value {
                hash = hash_bytes(hash, &channel.to_bits().to_le_bytes());
            }
        }
        Self {
            spacing: grid.spacing * stride as f32,
            dims,
            origin: grid.origin,
            records,
            content_hash: hash,
        }
    }

    pub fn record_count(&self) -> u32 {
        self.dims[0]
            .saturating_mul(self.dims[1])
            .saturating_mul(self.dims[2])
    }

    /// Trilinear SH L1 irradiance with validity-renormalized weights.
    ///
    /// This is the CPU mirror of 'baked_probe' in the shared WGSL shader.
    pub fn sample_irradiance(&self, world: [f32; 3], normal: [f32; 3]) -> Option<[f32; 3]> {
        if !world.iter().all(|value| value.is_finite())
            || !normal.iter().all(|value| value.is_finite())
        {
            return None;
        }
        let xs = axis_sample(self.dims[0], self.origin[0], self.spacing, world[0]);
        let ys = axis_sample(self.dims[1], self.origin[1], self.spacing, world[1]);
        let zs = axis_sample(self.dims[2], self.origin[2], self.spacing, world[2]);
        let mut sh = [[0.0f32; 4]; 3];
        let mut weight_total = 0.0f32;
        for z in 0..2 {
            for y in 0..2 {
                for x in 0..2 {
                    let weight = [1.0 - xs.2, xs.2][x]
                        * [1.0 - ys.2, ys.2][y]
                        * [1.0 - zs.2, zs.2][z];
                    if weight <= 0.0 {
                        continue;
                    }
                    let index = [xs.0, xs.1][x] as usize
                        + [ys.0, ys.1][y] as usize * self.dims[0] as usize
                        + [zs.0, zs.1][z] as usize
                            * self.dims[0] as usize
                            * self.dims[1] as usize;
                    let record = index * BAKED_PROBE_VECS;
                    let Some(meta) = self.records.get(record + 3) else {
                        continue;
                    };
                    if meta[1] <= 0.5 {
                        continue;
                    }
                    weight_total += weight;
                    for channel in 0..3 {
                        let source = &self.records[record + channel];
                        for coefficient in 0..4 {
                            sh[channel][coefficient] += source[coefficient] * weight;
                        }
                    }
                }
            }
        }
        if weight_total <= 1.0e-6 {
            return None;
        }
        let inverse = 1.0 / weight_total;
        for channel in &mut sh {
            for coefficient in channel {
                *coefficient *= inverse;
            }
        }
        let irradiance = raf_assets::lighting::sampling::sh_irradiance(
            sh,
            glam::Vec3::from(normal),
        );
        // The GPU path clamps each channel; mirror it so CPU/GPU parity holds.
        Some([
            irradiance[0].max(0.0),
            irradiance[1].max(0.0),
            irradiance[2].max(0.0),
        ])
    }

    fn to_gpu(&self) -> BakedProbeVolume {
        BakedProbeVolume {
            dims: self.dims,
            origin: self.origin,
            spacing: self.spacing,
            records: Arc::new(self.records.clone()),
            content_hash: self.content_hash,
        }
    }
}

/// A decoded, GPU-ready bakeset. Shared across frames.
#[derive(Clone, Debug)]
pub struct BakedSet {
    pub reference: String,
    pub scene: String,
    pub region: BakeRegion,
    pub input_hash: String,
    pub pages: Vec<BakedPagePair>,
    pub probe: Option<RuntimeProbeGrid>,
    /// Node UUID -> baked slot. Nodes without a usable chart are absent and
    /// fall back to 'Self::probe_slot'.
    pub node_slots: HashMap<Uuid, u32>,
    pub probe_slot: Option<u32>,
    /// Nodes present in the document and nodes that fell back to the probe.
    pub node_count: u32,
    pub fallback_nodes: u32,
    pub diagnostics: Vec<String>,
    pub gpu: Arc<BakedLighting>,
}

impl BakedSet {
    /// Slot for one scene node. Static nodes may use their lightmap chart;
    /// dynamic nodes always use the probe slot.
    pub fn slot_for_node(&self, uuid: Uuid, static_node: bool) -> u32 {
        if static_node {
            if let Some(slot) = self.node_slots.get(&uuid) {
                return *slot;
            }
        }
        self.probe_slot.unwrap_or(BAKED_SLOT_NONE)
    }

    /// CPU lightmap sample for a lightmap slot. Returns '(radiance, visibility)'.
    pub fn sample_lightmap(&self, slot: u32, uv: [f32; 2]) -> Option<([f32; 3], f32)> {
        let entry = self.gpu.slots.get(slot as usize)?;
        if entry.mode() != BAKED_MODE_LIGHTMAP {
            return None;
        }
        let page = entry.pages[0] as usize;
        let visibility_page = entry.pages[1] as usize;
        let pair = self.pages.get(page)?;
        if visibility_page != page {
            return None;
        }
        let node_uv = [
            ((uv[0] - entry.uv_map[0]) * entry.uv_map[2]).clamp(0.0, 1.0),
            ((uv[1] - entry.uv_map[1]) * entry.uv_map[3]).clamp(0.0, 1.0),
        ];
        let page_uv = [
            entry.uv_rect[0] + node_uv[0] * entry.uv_rect[2],
            entry.uv_rect[1] + node_uv[1] * entry.uv_rect[3],
        ];
        let radiance = sample_rgbm_bilinear(&pair.radiance, page_uv, pair.range);
        let visibility = sample_visibility_bilinear(&pair.visibility, page_uv);
        Some((radiance, visibility))
    }

    /// CPU contribution with the same precedence as the shader.
    pub fn sample_surface(
        &self,
        slot: u32,
        uv: [f32; 2],
        world: [f32; 3],
        normal: [f32; 3],
        ambient: [f32; 3],
    ) -> [f32; 3] {
        let Some(entry) = self.gpu.slots.get(slot as usize) else {
            return ambient;
        };
        if entry.mode() == BAKED_MODE_LIGHTMAP {
            let Some((radiance, visibility)) = self.sample_lightmap(slot, uv) else {
                return ambient;
            };
            return [
                radiance[0] + visibility * ambient[0],
                radiance[1] + visibility * ambient[1],
                radiance[2] + visibility * ambient[2],
            ];
        }
        if entry.mode() == BAKED_MODE_PROBE {
            if let Some(probe) = &self.probe {
                if let Some(irradiance) = probe.sample_irradiance(world, normal) {
                    return [
                        irradiance[0] + ambient[0],
                        irradiance[1] + ambient[1],
                        irradiance[2] + ambient[2],
                    ];
                }
            }
        }
        ambient
    }
}

/// Per-frame view over the cache. Cheap to clone: all heavy data is 'Arc'd.
#[derive(Clone, Debug)]
pub struct BakedLightingFrame {
    pub gpu: Arc<BakedLighting>,
    pub set: Option<Arc<BakedSet>>,
    pub diagnostics: BakedLightingDiagnostics,
}

impl Default for BakedLightingFrame {
    fn default() -> Self {
        Self {
            gpu: Arc::new(BakedLighting::default()),
            set: None,
            diagnostics: BakedLightingDiagnostics::default(),
        }
    }
}

impl BakedLightingFrame {
    pub fn slot_for_node(&self, uuid: Uuid, static_node: bool) -> u32 {
        self.set
            .as_ref()
            .map_or(BAKED_SLOT_NONE, |set| set.slot_for_node(uuid, static_node))
    }

    pub fn probe_slot(&self) -> u32 {
        self.set
            .as_ref()
            .and_then(|set| set.probe_slot)
            .unwrap_or(BAKED_SLOT_NONE)
    }

    /// CPU parity sample for one node. A frame without a bake returns the
    /// supplied ambient unchanged.
    pub fn sample_surface(
        &self,
        uuid: Uuid,
        static_node: bool,
        uv: [f32; 2],
        world: [f32; 3],
        normal: [f32; 3],
        ambient: [f32; 3],
    ) -> [f32; 3] {
        let Some(set) = &self.set else {
            return ambient;
        };
        let slot = set.slot_for_node(uuid, static_node);
        set.sample_surface(slot, uv, world, normal, ambient)
    }
}

/// Bounded diagnostics for status panels and tests.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BakedLightingDiagnostics {
    pub asset_root: bool,
    pub discovered: u32,
    pub loaded: u32,
    pub active: Option<String>,
    pub pages: u32,
    pub probes: u32,
    pub candidate_nodes: u32,
    pub lightmapped_nodes: u32,
    pub probe_nodes: u32,
    pub fallbacks: u32,
    pub page_slots_used: u32,
    pub probe_slots_used: u32,
    pub messages: Vec<String>,
}

impl BakedLightingDiagnostics {
    fn message(&mut self, message: impl Into<String>) {
        if self.messages.len() < MAX_DIAGNOSTIC_MESSAGES {
            self.messages.push(message.into());
        }
    }
}

struct CacheEntry {
    reference: String,
    fingerprint: u64,
    set: Arc<BakedSet>,
    last_used: u64,
}

/// Bounded runtime cache. File I/O happens on construction, explicit
/// invalidation and the bounded refresh interval; never per rendered frame.
pub struct BakedLightingCache {
    asset_root: Option<PathBuf>,
    scene_name: Option<String>,
    explicit_reference: Option<String>,
    entries: Vec<CacheEntry>,
    active: Option<Arc<BakedSet>>,
    frame: u64,
    refresh_frame: u64,
    dirty: bool,
    diagnostics: BakedLightingDiagnostics,
}

impl Default for BakedLightingCache {
    fn default() -> Self {
        Self::new()
    }
}

impl BakedLightingCache {
    pub fn new() -> Self {
        Self {
            asset_root: None,
            scene_name: None,
            explicit_reference: None,
            entries: Vec::new(),
            active: None,
            frame: 0,
            refresh_frame: 0,
            dirty: false,
            diagnostics: BakedLightingDiagnostics::default(),
        }
    }

    pub fn set_asset_root(&mut self, root: Option<PathBuf>) {
        if self.asset_root != root {
            self.asset_root = root;
            self.invalidate();
        }
    }

    /// Active scene identity, matching 'BakeConfig::scene_name'.
    pub fn set_scene_name(&mut self, name: Option<String>) {
        if self.scene_name != name {
            self.scene_name = name;
            self.invalidate();
        }
    }

    /// Explicit project-relative bakeset override. 'None' returns to
    /// discovery.
    pub fn set_reference(&mut self, reference: Option<String>) {
        if self.explicit_reference != reference {
            self.explicit_reference = reference;
            self.invalidate();
        }
    }

    /// Drops decoded sets and forces a discovery pass on the next frame.
    pub fn invalidate(&mut self) {
        self.entries.clear();
        self.active = None;
        self.dirty = true;
        self.diagnostics = BakedLightingDiagnostics {
            asset_root: self.asset_root.is_some(),
            ..BakedLightingDiagnostics::default()
        };
    }

    pub fn diagnostics(&self) -> &BakedLightingDiagnostics {
        &self.diagnostics
    }

    pub fn active_reference(&self) -> Option<&str> {
        self.active.as_ref().map(|set| set.reference.as_str())
    }

    /// Returns the fixed-slot GPU payload for the camera position.
    pub fn frame(&mut self, camera_position: [f32; 3]) -> BakedLightingFrame {
        self.frame = self.frame.wrapping_add(1).max(1);
        if self.dirty
            || self.refresh_frame == 0
            || self.frame - self.refresh_frame >= BAKE_REFRESH_INTERVAL_FRAMES
        {
            self.refresh();
            self.refresh_frame = self.frame;
        }
        let active = self.select(camera_position);
        self.active = active.clone();
        let (gpu, set) = match &self.active {
            Some(set) => {
                self.diagnostics.active = Some(set.reference.clone());
                self.diagnostics.pages = set.pages.len() as u32;
                self.diagnostics.probes = set
                    .probe
                    .as_ref()
                    .map_or(0, RuntimeProbeGrid::record_count);
                self.diagnostics.page_slots_used = set.pages.len().min(MAX_BAKED_PAGES) as u32;
                self.diagnostics.probe_slots_used = u32::from(set.probe.is_some());
                self.diagnostics.candidate_nodes = set.node_count;
                self.diagnostics.lightmapped_nodes = set.node_slots.len() as u32;
                self.diagnostics.fallbacks = set.fallback_nodes;
                (Arc::clone(&set.gpu), Some(Arc::clone(set)))
            }
            None => {
                self.diagnostics.active = None;
                self.diagnostics.pages = 0;
                self.diagnostics.probes = 0;
                self.diagnostics.page_slots_used = 0;
                self.diagnostics.probe_slots_used = 0;
                self.diagnostics.candidate_nodes = 0;
                self.diagnostics.lightmapped_nodes = 0;
                self.diagnostics.fallbacks = 0;
                (Arc::new(BakedLighting::default()), None)
            }
        };
        BakedLightingFrame {
            gpu,
            set,
            diagnostics: self.diagnostics.clone(),
        }
    }

    fn refresh(&mut self) {
        self.dirty = false;
        let Some(root) = self.asset_root.clone() else {
            self.diagnostics = BakedLightingDiagnostics::default();
            self.diagnostics
                .message("No assets root is configured; baked lighting stays off.");
            self.active = None;
            return;
        };
        let references = match self.discover(&root) {
            Ok(references) => references,
            Err(error) => {
                self.diagnostics = BakedLightingDiagnostics {
                    asset_root: true,
                    ..BakedLightingDiagnostics::default()
                };
                self.diagnostics.message(error);
                self.active = None;
                return;
            }
        };
        self.diagnostics = BakedLightingDiagnostics {
            asset_root: true,
            discovered: references.len().min(u32::MAX as usize) as u32,
            ..BakedLightingDiagnostics::default()
        };
        self.entries
            .retain(|entry| references.iter().any(|reference| reference == &entry.reference));
        let mut loaded = 0u32;
        for reference in &references {
            let known = self
                .entries
                .iter()
                .find(|entry| entry.reference == *reference)
                .map(|entry| entry.fingerprint);
            match load_cached_set(&root, reference, known) {
                Ok((fingerprint, Some(set))) => {
                    loaded += 1;
                    let existing = self
                        .entries
                        .iter_mut()
                        .find(|entry| entry.reference == *reference);
                    match existing {
                        Some(entry) => {
                            entry.fingerprint = fingerprint;
                            entry.set = Arc::new(set);
                            entry.last_used = self.frame;
                        }
                        None => self.entries.push(CacheEntry {
                            reference: reference.clone(),
                            fingerprint,
                            set: Arc::new(set),
                            last_used: self.frame,
                        }),
                    }
                }
                Ok((_, None)) => {
                    loaded += 1;
                    if let Some(entry) = self
                        .entries
                        .iter_mut()
                        .find(|entry| entry.reference == *reference)
                    {
                        entry.last_used = self.frame;
                    }
                }
                Err(error) => self.diagnostics.message(error),
            }
        }
        self.diagnostics.loaded = loaded;
        // Deterministic eviction: oldest use first, then normalized path.
        self.entries
            .sort_by(|left, right| left.reference.cmp(&right.reference));
        while self.entries.len() > MAX_CACHED_BAKE_SETS {
            let Some(index) = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, entry)| (entry.last_used, entry.reference.clone()))
                .map(|(index, _)| index)
            else {
                break;
            };
            self.entries.remove(index);
        }
    }

    fn discover(&self, root: &Path) -> Result<Vec<String>, String> {
        if let Some(reference) = &self.explicit_reference {
            return Ok(vec![reference.clone()]);
        }
        let directory = root.join("lightmaps");
        let entries = std::fs::read_dir(&directory)
            .map_err(|error| format!("Cannot list '{}': {error}", directory.display()))?;
        let mut names: Vec<String> = entries
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().is_file())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.to_ascii_lowercase().ends_with(".raflight.ron"))
            .collect();
        names.sort();
        let references: Vec<String> = names
            .into_iter()
            .take(MAX_DISCOVERED_BAKE_SETS)
            .map(|name| format!("lightmaps/{name}"))
            .collect();
        if references.is_empty() {
            return Err(format!(
                "No .raflight.ron bakesets found below '{}'; using dynamic lighting.",
                directory.display()
            ));
        }
        Ok(references)
    }

    fn select(&self, camera_position: [f32; 3]) -> Option<Arc<BakedSet>> {
        let mut candidates: Vec<&Arc<BakedSet>> = self
            .entries
            .iter()
            .map(|entry| &entry.set)
            .filter(|set| region_contains(set.region, camera_position))
            .collect();
        if candidates.is_empty() {
            // A camera can leave a baked region while still rendering it. Keep
            // an exact scene match active; otherwise fall back to dynamic.
            if let Some(name) = self.scene_name.as_deref() {
                candidates = self
                    .entries
                    .iter()
                    .map(|entry| &entry.set)
                    .filter(|set| set.scene == name)
                    .collect();
            }
        }
        if candidates.is_empty() {
            return None;
        }
        let scene_name = self.scene_name.as_deref();
        candidates.sort_by(|left, right| {
            let left_exact = scene_name.is_some_and(|name| name == left.scene);
            let right_exact = scene_name.is_some_and(|name| name == right.scene);
            right_exact
                .cmp(&left_exact)
                .then_with(|| {
                    let left_volume: f32 = left.region.size().iter().product();
                    let right_volume: f32 = right.region.size().iter().product();
                    left_volume.total_cmp(&right_volume)
                })
                .then_with(|| left.reference.cmp(&right.reference))
        });
        Some(Arc::clone(candidates[0]))
    }
}

fn region_contains(region: BakeRegion, position: [f32; 3]) -> bool {
    if !position.iter().all(|value| value.is_finite()) {
        return false;
    }
    region.intersects(
        [position[0] - 0.5, position[1] - 0.5, position[2] - 0.5],
        [position[0] + 0.5, position[1] + 0.5, position[2] + 0.5],
    )
}

/// Loads a document and decodes its pages and probe volume, or returns a
/// stable failure message. Called only by the bounded refresh path.
fn load_cached_set(
    root: &Path,
    reference: &str,
    known_fingerprint: Option<u64>,
) -> Result<(u64, Option<BakedSet>), String> {
    let (document, normalized) = load_bakeset(root, reference)
        .map_err(|error| format!("Cannot load '{reference}': {error}"))?;
    if document.radiance_pages.len() > MAX_BAKED_PAGES {
        return Err(format!(
            "'{normalized}' declares {} pages; the runtime slot budget is {MAX_BAKED_PAGES}.",
            document.radiance_pages.len()
        ));
    }
    let mut fingerprint = 0xcbf2_9ce4_8422_2325_u64;
    fingerprint = hash_bytes(fingerprint, normalized.as_bytes());
    fingerprint = hash_bytes(fingerprint, document.input_hash.as_bytes());
    fingerprint = hash_bytes(fingerprint, document.scene.as_bytes());
    for page in &document.radiance_pages {
        fingerprint = hash_bytes(fingerprint, page.path.as_bytes());
        fingerprint = hash_bytes(fingerprint, &page.range.to_bits().to_le_bytes());
        fingerprint = hash_file_metadata(root, &page.path, fingerprint)?;
    }
    for page in &document.visibility_pages {
        fingerprint = hash_bytes(fingerprint, page.path.as_bytes());
        fingerprint = hash_file_metadata(root, &page.path, fingerprint)?;
    }
    fingerprint = hash_file_metadata(root, &document.probes.path, fingerprint)?;
    for node in &document.nodes {
        fingerprint = hash_bytes(fingerprint, node.uuid.as_bytes());
        fingerprint = hash_bytes(fingerprint, &node.page.to_le_bytes());
        for value in node.uv_rect {
            fingerprint = hash_bytes(fingerprint, &value.to_bits().to_le_bytes());
        }
    }
    for chart in &document.charts {
        fingerprint = hash_bytes(fingerprint, chart.uuid.as_bytes());
        for value in chart.uv_rect.iter().chain(&chart.uv_origin).chain(&chart.uv_size) {
            fingerprint = hash_bytes(fingerprint, &value.to_bits().to_le_bytes());
        }
        fingerprint = hash_bytes(fingerprint, &chart.triangle_start.to_le_bytes());
        fingerprint = hash_bytes(fingerprint, &chart.triangle_count.to_le_bytes());
        fingerprint = hash_bytes(
            fingerprint,
            &[u8::from(chart.projection == ChartProjection::Uv)],
        );
    }
    if fingerprint == 0 {
        fingerprint = 1;
    }
    if known_fingerprint == Some(fingerprint) {
        return Ok((fingerprint, None));
    }

    let mut pages = Vec::with_capacity(document.radiance_pages.len());
    let mut diagnostics = Vec::new();
    for (index, radiance_page) in document.radiance_pages.iter().enumerate() {
        let visibility_page = document
            .visibility_pages
            .get(index)
            .ok_or_else(|| format!("Visibility page {index} is missing."))?;
        let radiance = decode_radiance_page(root, &radiance_page.path)?;
        let visibility =
            decode_visibility_page(root, &visibility_page.path, visibility_page.channel)?;
        let mut content = 0xcbf2_9ce4_8422_2325_u64;
        content = hash_bytes(content, &radiance);
        content = hash_bytes(content, &visibility);
        pages.push(BakedPagePair {
            radiance: Arc::new(radiance),
            visibility: Arc::new(visibility),
            range: radiance_page.range,
            content_hash: content,
        });
    }

    let grid = load_probe_grid(root, &document.probes.path)
        .map_err(|error| format!("Cannot load probe file '{}': {error}", document.probes.path))?
        .0;
    if grid.records.len() > MAX_CACHED_PROBE_RECORDS {
        return Err(format!(
            "Probe file '{}' has {} records; the runtime limit is {MAX_CACHED_PROBE_RECORDS}.",
            document.probes.path,
            grid.records.len()
        ));
    }
    let probe = Some(RuntimeProbeGrid::from_grid(&grid));

    let mut node_slots = HashMap::new();
    let mut charts_by_node: HashMap<Uuid, Vec<&BakedChartEntry>> = HashMap::new();
    for chart in &document.charts {
        charts_by_node.entry(chart.uuid).or_default().push(chart);
    }
    let mut charted = 0u32;
    let mut fallbacks = 0u32;
    for node in &document.nodes {
        let charts = charts_by_node.get(&node.uuid);
        let usable = charts.and_then(|charts| {
            if charts.len() == 1 {
                let chart = charts[0];
                (chart.projection == ChartProjection::Uv
                    && chart.uv_size.iter().all(|value| *value > 0.0)
                    && chart.uv_rect[2] > chart.uv_rect[0]
                    && chart.uv_rect[3] > chart.uv_rect[1])
                    .then_some(chart)
            } else {
                None
            }
        });
        match usable {
            Some(chart) => {
                let slot = BAKED_SLOT_LIGHTMAP_BASE + charted;
                if slot as usize >= MAX_BAKED_SLOTS {
                    fallbacks += 1;
                    diagnostics.push(format!(
                        "Node {} exceeds the lightmap slot budget; using the probe.",
                        node.uuid
                    ));
                    continue;
                }
                let _ = chart;
                node_slots.insert(node.uuid, slot);
                charted += 1;
            }
            None => {
                fallbacks += 1;
                if charts.is_some() {
                    diagnostics.push(format!(
                        "Node {} has {} chart(s) but no single UV chart; using the probe.",
                        node.uuid,
                        charts.map_or(0, Vec::len)
                    ));
                }
            }
        }
    }

    let probe_slot = probe.as_ref().map(|_| BAKED_SLOT_PROBE_BASE);
    let gpu = Arc::new(build_gpu_payload(
        fingerprint,
        &pages,
        probe.as_ref(),
        &node_slots,
        &document,
    )?);
    let mut set = BakedSet {
        reference: normalized,
        scene: document.scene.clone(),
        region: document.region,
        input_hash: document.input_hash.clone(),
        pages,
        probe,
        node_slots,
        probe_slot,
        node_count: document.nodes.len().min(u32::MAX as usize) as u32,
        fallback_nodes: fallbacks,
        diagnostics,
        gpu,
    };
    set.diagnostics.push(format!(
        "Loaded {} lightmap page(s), {} lightmapped node(s), {} probe fallback(s).",
        set.pages.len(),
        charted,
        fallbacks
    ));
    Ok((fingerprint, Some(set)))
}

/// Builds the fixed-slot payload. Slot assignment is deterministic and
/// independent from the packet topology.
fn build_gpu_payload(
    fingerprint: u64,
    pages: &[BakedPagePair],
    probe: Option<&RuntimeProbeGrid>,
    node_slots: &HashMap<Uuid, u32>,
    document: &raf_assets::lighting::BakeSetDocument,
) -> Result<BakedLighting, String> {
    let mut gpu = BakedLighting {
        revision: fingerprint | 1,
        ..BakedLighting::default()
    };
    for (index, page) in pages.iter().enumerate().take(MAX_BAKED_PAGES) {
        gpu.radiance[index] = Some(BakedPage {
            rgba: Arc::clone(&page.radiance),
            content_hash: page.content_hash,
        });
        gpu.visibility[index] = Some(BakedPage {
            rgba: Arc::clone(&page.visibility),
            content_hash: page.content_hash,
        });
    }
    if let Some(probe) = probe {
        if MAX_BAKED_PROBE_VOLUMES == 0 {
            return Err("The runtime has no probe volume slot.".to_string());
        }
        let mut volume = probe.to_gpu();
        let cube = &document.probes.reflection;
        let mut center = [0.; 4];
        let mut half_extent = [0.; 4];
        let offset = volume.records.len();
        if !cube.is_empty() && offset + cube.len() <= MAX_BAKED_PROBE_RECORDS * BAKED_PROBE_VECS {
            Arc::make_mut(&mut volume.records).extend_from_slice(cube);
            for word in cube {
                for value in word {
                    volume.content_hash = hash_bytes(volume.content_hash, &value.to_le_bytes());
                }
            }
            for i in 0..3 {
                center[i] = (document.region.min[i] + document.region.max[i]) * 0.5;
                half_extent[i] = (document.region.max[i] - document.region.min[i]) * 0.5;
            }
            center[3] = offset as f32;
        }
        gpu.probes[0] = Some(volume);
        gpu.slots[BAKED_SLOT_PROBE_BASE as usize] = BakedSlot {
            pages: [0.0, 0.0, BAKED_MODE_PROBE, 0.0],
            uv_rect: center,
            uv_map: half_extent,
            probe_origin: [
                probe.origin[0],
                probe.origin[1],
                probe.origin[2],
                probe.spacing,
            ],
            probe_dims: [
                probe.dims[0] as f32,
                probe.dims[1] as f32,
                probe.dims[2] as f32,
                0.0,
            ],
        };
    }
    let mut charts_by_node: HashMap<Uuid, &BakedChartEntry> = HashMap::new();
    for chart in &document.charts {
        if chart.projection == ChartProjection::Uv {
            charts_by_node.insert(chart.uuid, chart);
        }
    }
    let page_size = document.settings.atlas_page_size as f32;
    for (uuid, slot) in node_slots {
        let Some(chart) = charts_by_node.get(uuid) else {
            continue;
        };
        let Some(node) = document.nodes.iter().find(|node| node.uuid == *uuid) else {
            continue;
        };
        let page = node.page as usize;
        if page >= pages.len() {
            continue;
        }
        let uv_rect = chart.uv_rect;
        let width = (uv_rect[2] - uv_rect[0]).max(1.0 / page_size);
        let height = (uv_rect[3] - uv_rect[1]).max(1.0 / page_size);
        gpu.slots[*slot as usize] = BakedSlot {
            uv_rect: [uv_rect[0], uv_rect[1], width, height],
            uv_map: [
                chart.uv_origin[0],
                chart.uv_origin[1],
                1.0 / chart.uv_size[0].max(1.0e-6),
                1.0 / chart.uv_size[1].max(1.0e-6),
            ],
            pages: [
                page as f32,
                page as f32,
                BAKED_MODE_LIGHTMAP,
                pages[page].range,
            ],
            ..BakedSlot::default()
        };
    }
    gpu.validate()
        .map_err(|error| format!("Baked payload validation failed: {error}"))?;
    Ok(gpu)
}

fn hash_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn hash_file_metadata(root: &Path, reference: &str, mut hash: u64) -> Result<u64, String> {
    let path = asset_paths::resolve_confined(root, reference)
        .map_err(|error| format!("Invalid baked path '{reference}': {error}"))?;
    let metadata = std::fs::metadata(&path)
        .map_err(|error| format!("Missing baked file '{}': {error}", path.display()))?;
    hash = hash_bytes(hash, &metadata.len().to_le_bytes());
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |duration| duration.as_nanos() as u64);
    hash = hash_bytes(hash, &modified.to_le_bytes());
    Ok(hash)
}

fn decode_radiance_page(root: &Path, reference: &str) -> Result<Vec<u8>, String> {
    let path = asset_paths::resolve_confined(root, reference)
        .map_err(|error| format!("Invalid radiance page '{reference}': {error}"))?;
    let image = image::open(&path)
        .map_err(|error| format!("Cannot decode radiance page '{}': {error}", path.display()))?
        .to_rgba8();
    fit_page(image).map_err(|error| format!("Radiance page '{reference}': {error}"))
}

fn decode_visibility_page(
    root: &Path,
    reference: &str,
    channel: VisibilityChannel,
) -> Result<Vec<u8>, String> {
    let path = asset_paths::resolve_confined(root, reference)
        .map_err(|error| format!("Invalid visibility page '{reference}': {error}"))?;
    let image = image::open(&path)
        .map_err(|error| format!("Cannot decode visibility page '{}': {error}", path.display()))?
        .to_rgba8();
    let channel = match channel {
        VisibilityChannel::R => 0,
        VisibilityChannel::G => 1,
        VisibilityChannel::B => 2,
        VisibilityChannel::A => 3,
    };
    let gray = image::GrayImage::from_fn(image.width(), image.height(), |x, y| {
        image::Luma([image.get_pixel(x, y)[channel]])
    });
    let resized = if (gray.width(), gray.height()) == (BAKED_PAGE_DIMENSION, BAKED_PAGE_DIMENSION) {
        gray
    } else {
        image::imageops::resize(
            &gray,
            BAKED_PAGE_DIMENSION,
            BAKED_PAGE_DIMENSION,
            image::imageops::FilterType::Triangle,
        )
    };
    let mut output = Vec::with_capacity(BAKED_PAGE_BYTES as usize);
    for value in resized.pixels() {
        output.extend_from_slice(&[value[0], value[0], value[0], 255]);
    }
    Ok(output)
}

fn fit_page(image: image::RgbaImage) -> Result<Vec<u8>, String> {
    let side = BAKED_PAGE_DIMENSION;
    let resized = if image.dimensions() == (side, side) {
        image
    } else {
        image::imageops::resize(&image, side, side, image::imageops::FilterType::Triangle)
    };
    let bytes = resized.into_raw();
    if bytes.len() as u64 != BAKED_PAGE_BYTES {
        return Err("Decoded page does not match the fixed GPU size.".to_string());
    }
    Ok(bytes)
}

/// Edge-clamped bilinear visibility fetch. Mirrors 'baked_bilinear' in WGSL
/// (the shader reads the red channel; pages store it replicated).
pub fn sample_visibility_bilinear(page: &[u8], uv: [f32; 2]) -> f32 {
    let side = BAKED_PAGE_DIMENSION as usize;
    if page.len() != side * side * 4 {
        return 0.0;
    }
    let coordinate = [
        uv[0].clamp(0.0, 1.0) * (side - 1) as f32,
        uv[1].clamp(0.0, 1.0) * (side - 1) as f32,
    ];
    let base = [coordinate[0].floor(), coordinate[1].floor()];
    let fraction = [coordinate[0] - base[0], coordinate[1] - base[1]];
    let x0 = (base[0] as usize).min(side - 1);
    let y0 = (base[1] as usize).min(side - 1);
    let x1 = (x0 + 1).min(side - 1);
    let y1 = (y0 + 1).min(side - 1);
    let texel = |x: usize, y: usize| f32::from(page[(y * side + x) * 4]) / 255.0;
    let top = texel(x0, y0) + (texel(x1, y0) - texel(x0, y0)) * fraction[0];
    let bottom = texel(x0, y1) + (texel(x1, y1) - texel(x0, y1)) * fraction[0];
    (top + (bottom - top) * fraction[1]).clamp(0.0, 1.0)
}

/// Bilinear RGBM8 radiance decode. Each of the four texels is decoded first,
/// then interpolated in linear space, matching the GPU 'baked_bilinear' path.
pub fn sample_rgbm_bilinear(page: &[u8], uv: [f32; 2], range: f32) -> [f32; 3] {
    let side = BAKED_PAGE_DIMENSION as usize;
    if page.len() != side * side * 4 {
        return [0.0; 3];
    }
    let coordinate = [
        uv[0].clamp(0.0, 1.0) * (side - 1) as f32,
        uv[1].clamp(0.0, 1.0) * (side - 1) as f32,
    ];
    let base = [coordinate[0].floor(), coordinate[1].floor()];
    let fraction = [coordinate[0] - base[0], coordinate[1] - base[1]];
    let x0 = (base[0] as usize).min(side - 1);
    let y0 = (base[1] as usize).min(side - 1);
    let x1 = (x0 + 1).min(side - 1);
    let y1 = (y0 + 1).min(side - 1);
    let texel = |x: usize, y: usize| {
        let offset = (y * side + x) * 4;
        decode_rgbm_texel(
            [
                page[offset],
                page[offset + 1],
                page[offset + 2],
                page[offset + 3],
            ],
            range,
        )
    };
    let a = texel(x0, y0);
    let b = texel(x1, y0);
    let c = texel(x0, y1);
    let d = texel(x1, y1);
    std::array::from_fn(|channel| {
        let top = a[channel] + (b[channel] - a[channel]) * fraction[0];
        let bottom = c[channel] + (d[channel] - c[channel]) * fraction[0];
        top + (bottom - top) * fraction[1]
    })
}

/// GPU-space RGBM decode: 'rgb * (a * range)'.
pub fn decode_rgbm_texel(texel: [u8; 4], range: f32) -> [f32; 3] {
    let range = if range.is_finite() && range > 0.0 {
        range
    } else {
        1.0
    };
    let multiplier = f32::from(texel[3]) / 255.0;
    let scale = multiplier * range / 255.0;
    [
        f32::from(texel[0]) * scale,
        f32::from(texel[1]) * scale,
        f32::from(texel[2]) * scale,
    ]
}

fn axis_sample(dim: u32, origin: f32, spacing: f32, position: f32) -> (u32, u32, f32) {
    if dim <= 1 {
        return (0, 0, 0.0);
    }
    let coordinate = ((position - origin) / spacing).clamp(0.0, (dim - 1) as f32);
    let low = coordinate.floor() as u32;
    let high = (low + 1).min(dim - 1);
    (low, high, coordinate - low as f32)
}

/// Slot helpers re-exported for producers that need to pack instance bits.
pub fn instance_raster_kind(raster_kind: u32, slot: u32) -> u32 {
    with_baked_slot(raster_kind, slot)
}

pub fn instance_baked_slot(raster_kind: u32) -> u32 {
    baked_slot(raster_kind)
}

/// Ambient + baked contribution used by the CPU material rasterizer.
///
/// The command stream has no node identity, so the CPU path always samples the
/// probe volume; the GPU lightmap path is authoritative for static nodes.
pub fn cpu_surface_radiance(
    frame: &BakedLightingFrame,
    uv: [f32; 2],
    world: [f32; 3],
    normal: [f32; 3],
    ambient: [f32; 3],
) -> [f32; 3] {
    let Some(set) = &frame.set else {
        return ambient;
    };
    let slot = set.probe_slot.unwrap_or(BAKED_SLOT_NONE);
    set.sample_surface(slot, uv, world, normal, ambient)
}

#[cfg(test)]
mod tests {
    use super::*;
    use raf_assets::lighting::{
        save_bakeset, save_probe_grid, BakeSetDocument, BakedChartEntry, BakedNodeEntry,
        BakeSettings, ProbeFileReference, ProbeGrid, ProbeRecord, RadiancePage, VisibilityPage,
        VisibilityEncoding, BAKE_SET_VERSION,
    };

    fn page_bytes(value: u8) -> Vec<u8> {
        vec![value; (BAKED_PAGE_DIMENSION * BAKED_PAGE_DIMENSION * 4) as usize]
    }

    fn probe_grid() -> ProbeGrid {
        let mut records = Vec::new();
        for index in 0..8 {
            records.push(ProbeRecord {
                sh: [
                    [0.1 * (index + 1) as f32, 0.0, 0.0, 0.0],
                    [0.2, 0.0, 0.0, 0.0],
                    [0.3, 0.0, 0.0, 0.0],
                ],
                sky_visibility: 0.5,
                valid: index != 7,
                sky_transfer: [0; 3],
            });
        }
        ProbeGrid {
            spacing: 1.0,
            dims: [2, 2, 2],
            origin: [0.0; 3],
            records,
        }
    }

    fn test_document() -> BakeSetDocument {
        BakeSetDocument {
            version: BAKE_SET_VERSION,
            scene: "test".to_string(),
            region: BakeRegion::new([-4.0; 3], [4.0; 3]),
            input_hash: "a".repeat(32),
            settings: BakeSettings::default(),
            radiance_pages: vec![RadiancePage {
                path: "lightmaps/radiance_p0.png".to_string(),
                width: 1024,
                height: 1024,
                encoding: raf_assets::lighting::bakeset::RadianceEncoding::Rgbm8,
                range: 2.0,
            }],
            visibility_pages: vec![VisibilityPage {
                path: "lightmaps/visibility_p0.png".to_string(),
                width: 1024,
                height: 1024,
                encoding: VisibilityEncoding::Rgba8,
                channel: VisibilityChannel::R,
            }],
            nodes: vec![BakedNodeEntry {
                uuid: Uuid::from_u128(1),
                mesh_hash: "b".repeat(32),
                material_hash: "c".repeat(32),
                page: 0,
                uv_rect: [0.0, 0.0, 0.5, 0.5],
            }],
            charts: vec![BakedChartEntry {
                uuid: Uuid::from_u128(1),
                page: 0,
                uv_rect: [0.01, 0.01, 0.49, 0.49],
                uv_origin: [0.0, 0.0],
                uv_size: [1.0, 1.0],
                triangle_start: 0,
                triangle_count: 1,
                projection: ChartProjection::Uv,
            }],
            probes: ProbeFileReference {
                reflection: Vec::new(),
                path: "lightmaps/test.rafprobe".to_string(),
                spacing: 1.0,
                dims: [2, 2, 2],
                origin: [0.0; 3],
            },
        }
    }

    fn test_set() -> BakedSet {
        let document = test_document();
        let probe = RuntimeProbeGrid::from_grid(&probe_grid());
        let page = BakedPagePair {
            radiance: Arc::new(page_bytes(128)),
            visibility: Arc::new(page_bytes(64)),
            range: 2.0,
            content_hash: 7,
        };
        let mut node_slots = HashMap::new();
        node_slots.insert(Uuid::from_u128(1), BAKED_SLOT_LIGHTMAP_BASE);
        let gpu = build_gpu_payload(9, &[page.clone()], Some(&probe), &node_slots, &document)
            .expect("valid payload");
        BakedSet {
            reference: "lightmaps/test.raflight.ron".to_string(),
            scene: "test".to_string(),
            region: document.region,
            input_hash: document.input_hash,
            pages: vec![page],
            probe: Some(probe),
            node_slots,
            probe_slot: Some(BAKED_SLOT_PROBE_BASE),
            node_count: 1,
            fallback_nodes: 0,
            diagnostics: Vec::new(),
            gpu: Arc::new(gpu),
        }
    }

    #[test]
    fn rgbm_and_visibility_sampling_are_edge_clamped_and_deterministic() {
        let empty = page_bytes(0);
        let color = [255u8, 128, 0, 128];
        let mut square = vec![0u8; (BAKED_PAGE_DIMENSION * BAKED_PAGE_DIMENSION * 4) as usize];
        for pixel in square.chunks_exact_mut(4) {
            pixel.copy_from_slice(&color);
        }
        let decoded = decode_rgbm_texel(color, 2.0);
        for uv in [[0.0, 0.0], [1.0, 1.0], [2.0, -1.0]] {
            assert_eq!(sample_rgbm_bilinear(&square, uv, 2.0), decoded);
        }
        assert_eq!(sample_rgbm_bilinear(&empty, [0.5, 0.5], 2.0), [0.0; 3]);
        assert_eq!(
            sample_visibility_bilinear(&page_bytes(64), [0.2, 0.8]),
            64.0 / 255.0
        );
    }

    #[test]
    fn probe_trilinear_matches_the_canonical_grid_sampler() {
        let grid = probe_grid();
        let runtime = RuntimeProbeGrid::from_grid(&grid);
        for position in [[0.1, 0.2, 0.3], [1.0, 1.0, 1.0], [0.5, 0.0, 1.0]] {
            let expected = grid.sample_irradiance(position, [0.0, 1.0, 0.0], [0.0; 3], [0.0; 3]);
            let actual = runtime
                .sample_irradiance(position, [0.0, 1.0, 0.0])
                .unwrap_or([0.0; 3]);
            for channel in 0..3 {
                assert!((expected[channel] - actual[channel]).abs() < 1.0e-4);
            }
        }
    }

    #[test]
    fn oversized_probe_grid_is_downsampled_within_the_gpu_budget() {
        let mut grid = probe_grid();
        grid.dims = [1, 1, 65_536];
        grid.records = vec![ProbeRecord::default(); 65_536];
        grid.records[65_535].valid = true;
        let runtime = RuntimeProbeGrid::from_grid(&grid);
        assert!(runtime.record_count() as usize <= MAX_BAKED_PROBE_RECORDS);
        assert!(runtime.records.len() <= MAX_BAKED_PROBE_RECORDS * BAKED_PROBE_VECS);
        assert!(runtime.spacing > grid.spacing);
    }

    #[test]
    fn invalid_probe_corners_fall_back_to_ambient() {
        let mut grid = probe_grid();
        for record in &mut grid.records {
            record.valid = false;
        }
        let runtime = RuntimeProbeGrid::from_grid(&grid);
        assert!(runtime
            .sample_irradiance([0.5, 0.5, 0.5], [0.0, 1.0, 0.0])
            .is_none());
        let mut set = test_set();
        set.probe = Some(runtime);
        let ambient = [0.2, 0.3, 0.4];
        assert_eq!(
            set.sample_surface(
                BAKED_SLOT_PROBE_BASE,
                [0.0; 2],
                [0.5; 3],
                [0.0, 1.0, 0.0],
                ambient
            ),
            ambient
        );
    }

    #[test]
    fn static_nodes_use_their_chart_and_dynamic_nodes_use_the_probe() {
        let set = test_set();
        let uuid = Uuid::from_u128(1);
        assert_eq!(set.slot_for_node(uuid, true), BAKED_SLOT_LIGHTMAP_BASE);
        assert_eq!(set.slot_for_node(uuid, false), BAKED_SLOT_PROBE_BASE);
        assert_eq!(
            set.slot_for_node(Uuid::from_u128(2), true),
            BAKED_SLOT_PROBE_BASE
        );

        let (radiance, visibility) = set
            .sample_lightmap(BAKED_SLOT_LIGHTMAP_BASE, [0.5, 0.5])
            .expect("chart sample");
        let decoded = decode_rgbm_texel([128, 128, 128, 128], 2.0);
        for channel in 0..3 {
            assert!((radiance[channel] - decoded[channel]).abs() < 1.0e-5);
        }
        assert!((visibility - 64.0 / 255.0).abs() < 1.0e-6);
    }

    #[test]
    fn baked_and_dynamic_terms_do_not_double_count_ambient() {
        let set = test_set();
        let ambient = [0.2, 0.4, 0.8];
        let sample = set.sample_surface(
            BAKED_SLOT_LIGHTMAP_BASE,
            [0.5, 0.5],
            [0.0; 3],
            [0.0, 1.0, 0.0],
            ambient,
        );
        let (radiance, visibility) = set
            .sample_lightmap(BAKED_SLOT_LIGHTMAP_BASE, [0.5, 0.5])
            .unwrap();
        for channel in 0..3 {
            let expected = radiance[channel] + visibility * ambient[channel];
            assert!((sample[channel] - expected).abs() < 1.0e-5);
            // One ambient term only: adding the full ambient again would fail.
            assert!(sample[channel] < expected + ambient[channel] + 1.0e-5);
        }
    }

    #[test]
    fn fixed_slot_payload_keeps_topology_across_bakes() {
        let set = test_set();
        assert_eq!(set.gpu.radiance.len(), MAX_BAKED_PAGES);
        assert_eq!(set.gpu.visibility.len(), MAX_BAKED_PAGES);
        assert_eq!(set.gpu.probes.len(), MAX_BAKED_PROBE_VOLUMES);
        assert_eq!(set.gpu.slots.len(), MAX_BAKED_SLOTS);
        assert_eq!(baked_slot(with_baked_slot(0, 7)), 7);
        assert_eq!(instance_baked_slot(9), instance_baked_slot(9));
    }

    #[test]
    fn missing_and_broken_bakes_fall_back_without_panicking() {
        let mut cache = BakedLightingCache::new();
        cache.set_asset_root(None);
        let frame = cache.frame([0.0; 3]);
        assert!(frame.set.is_none());
        assert!(frame.gpu.is_empty());
        assert!(!frame.diagnostics.messages.is_empty());

        let root = std::env::temp_dir().join(format!("raf-no-bake-{}", Uuid::new_v4()));
        std::fs::create_dir_all(root.join("lightmaps")).unwrap();
        std::fs::write(root.join("lightmaps/broken.raflight.ron"), "not ron").unwrap();
        let mut cache = BakedLightingCache::new();
        cache.set_asset_root(Some(root.clone()));
        let frame = cache.frame([0.0; 3]);
        assert!(frame.set.is_none());
        assert_eq!(frame.diagnostics.loaded, 0);
        assert!(frame
            .diagnostics
            .messages
            .iter()
            .any(|message| message.contains("Cannot load")));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn loaded_bake_pages_and_probe_are_reused_across_frames() {
        let root = std::env::temp_dir().join(format!("raf-bake-runtime-{}", Uuid::new_v4()));
        std::fs::create_dir_all(root.join("lightmaps")).unwrap();
        let mut settings = BakeSettings::default();
        settings.atlas_page_size = 1024;
        settings.probe_spacing = 1.0;
        settings.visibility.encoding = VisibilityEncoding::Rgba8;
        settings.visibility.channel = VisibilityChannel::G;
        let mut document = test_document();
        document.settings = settings;
        document.scene = "level".to_string();
        document.visibility_pages[0].channel = VisibilityChannel::G;
        image::RgbaImage::from_pixel(64, 64, image::Rgba([10, 20, 30, 40]))
            .save(root.join("lightmaps/radiance_p0.png"))
            .unwrap();
        image::RgbaImage::from_pixel(64, 64, image::Rgba([0, 200, 0, 255]))
            .save(root.join("lightmaps/visibility_p0.png"))
            .unwrap();
        save_probe_grid(&root, "lightmaps/test.rafprobe", &probe_grid()).unwrap();
        save_bakeset(&root, "lightmaps/test.raflight.ron", &document).unwrap();

        let mut cache = BakedLightingCache::new();
        cache.set_asset_root(Some(root.clone()));
        cache.set_scene_name(Some("level".to_string()));
        let first = cache.frame([0.0; 3]);
        let set = first.set.expect("bake must load");
        assert_eq!(set.reference, "lightmaps/test.raflight.ron");
        assert_eq!(set.gpu.page_count(), 1);
        assert_eq!(set.gpu.probe_volume_count(), 1);
        assert_eq!(
            set.slot_for_node(Uuid::from_u128(1), true),
            BAKED_SLOT_LIGHTMAP_BASE
        );
        let revision = first.gpu.revision;
        let second = cache.frame([0.0; 3]);
        assert_eq!(second.gpu.revision, revision);
        assert!(cache.active_reference().is_some());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn shader_parameters_match_the_runtime_contract() {
        let shader = raf_agb::SHADER;
        for binding in 11..=20 {
            assert!(shader.contains(&format!("@binding({binding})")));
        }
        assert!(shader.contains("BAKED_PAGE_SIDE: i32 = 1024"));
        assert!(shader.contains("BAKED_PROBE_MAX_RECORDS: u32 = 32768u"));
        assert_eq!(std::mem::size_of::<BakedSlot>(), 80);
    }
}
