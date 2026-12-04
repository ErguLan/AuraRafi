//! Ring-based terrain page streaming with LOD hysteresis and explicit budgets.
//!
//! The streamer is deliberately independent from `raf_render`. It schedules
//! page loads, enforces budgets, and returns loaded/unloaded pages as events.
//! A synchronous source is used by tests and WebAssembly; native builds use
//! worker threads behind the same trait.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};

use raf_core::terrain::{ChunkCoord, TERRAIN_MAX_LOD};

use super::page::{TerrainHeightPage, TerrainLayerPage};

/// Maximum LOD level exposed by the streamer.
pub const TERRAIN_STREAM_MAX_LOD: u8 = TERRAIN_MAX_LOD;
/// Default outer distance for LOD 0..=3, in meters.
pub const TERRAIN_DEFAULT_LOD_DISTANCES_M: [f32; 4] = [96.0, 192.0, 384.0, 768.0];

/// One requested terrain page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TerrainPageKey {
    pub chunk: ChunkCoord,
    pub lod: u8,
}

impl TerrainPageKey {
    pub const fn new(chunk: ChunkCoord, lod: u8) -> Self {
        Self { chunk, lod }
    }
}

/// Byte accounting for pages stored by the consumer.
pub trait TerrainPageData {
    fn resident_bytes(&self) -> usize;
}

impl TerrainPageData for TerrainHeightPage {
    fn resident_bytes(&self) -> usize {
        self.heights.len() * 2 + 128
    }
}

impl TerrainPageData for TerrainLayerPage {
    fn resident_bytes(&self) -> usize {
        self.weights.len() + 96
    }
}

impl<T: TerrainPageData> TerrainPageData for std::sync::Arc<T> {
    fn resident_bytes(&self) -> usize {
        (**self).resident_bytes()
    }
}

/// Synchronous page producer used by workers and by test/wasm sources.
pub trait TerrainPageLoader: Send + Sync {
    type Page: TerrainPageData + Send + 'static;

    fn load(&self, key: TerrainPageKey) -> Result<Self::Page, String>;
}

impl<L: TerrainPageLoader + ?Sized> TerrainPageLoader for std::sync::Arc<L> {
    type Page = L::Page;

    fn load(&self, key: TerrainPageKey) -> Result<Self::Page, String> {
        (**self).load(key)
    }
}

/// One completed load unit returned by a source.
#[derive(Debug)]
pub struct TerrainPageLoad<P> {
    pub key: TerrainPageKey,
    pub result: Result<P, String>,
}

/// Asynchronous or synchronous page source.
pub trait TerrainPageSource {
    type Page: TerrainPageData;

    /// Queue a page load. Returns `false` when the source cannot accept it.
    fn request(&mut self, key: TerrainPageKey) -> bool;
    /// Drain completed loads without blocking.
    fn poll(&mut self) -> Vec<TerrainPageLoad<Self::Page>>;
    /// Number of requested pages that have not produced a result yet.
    fn in_flight(&self) -> usize;
}

/// Synchronous source for tests and WebAssembly. Loads happen inline on
/// `request`; results remain pending until `poll`.
pub struct SyncTerrainPageSource<L: TerrainPageLoader> {
    loader: L,
    capacity: usize,
    ready: Vec<TerrainPageLoad<L::Page>>,
}

impl<L: TerrainPageLoader> SyncTerrainPageSource<L> {
    pub fn new(loader: L, capacity: usize) -> Self {
        Self {
            loader,
            capacity: capacity.max(1),
            ready: Vec::new(),
        }
    }

    pub fn loader(&self) -> &L {
        &self.loader
    }
}

impl<L: TerrainPageLoader> TerrainPageSource for SyncTerrainPageSource<L> {
    type Page = L::Page;

    fn request(&mut self, key: TerrainPageKey) -> bool {
        if self.ready.len() >= self.capacity {
            return false;
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.loader.load(key)
        }))
        .unwrap_or_else(|_| Err("Terrain page loader panicked.".to_string()));
        self.ready.push(TerrainPageLoad { key, result });
        true
    }

    fn poll(&mut self) -> Vec<TerrainPageLoad<Self::Page>> {
        std::mem::take(&mut self.ready)
    }

    fn in_flight(&self) -> usize {
        self.ready.len()
    }
}

/// Native worker-backed source. Workers call a shared [`TerrainPageLoader`]
/// and send results through a bounded-by-streamer-channel.
#[cfg(not(target_arch = "wasm32"))]
pub struct NativeTerrainPageSource<L: TerrainPageLoader> {
    /// One channel per worker. Independent receivers keep workers parallel
    /// instead of serializing them behind a shared mutex.
    senders: Vec<std::sync::mpsc::Sender<TerrainPageKey>>,
    receiver: std::sync::mpsc::Receiver<TerrainPageLoad<L::Page>>,
    in_flight: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    workers: Vec<std::thread::JoinHandle<()>>,
    next_worker: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl<L: TerrainPageLoader + 'static> NativeTerrainPageSource<L> {
    pub fn new(loader: L, worker_count: usize) -> Self {
        let worker_count = worker_count.max(1);
        let loader = std::sync::Arc::new(loader);
        let in_flight = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (result_tx, result_rx) =
            std::sync::mpsc::channel::<TerrainPageLoad<L::Page>>();
        let mut senders = Vec::with_capacity(worker_count);
        let mut workers = Vec::with_capacity(worker_count);
        for index in 0..worker_count {
            let (job_tx, job_rx) = std::sync::mpsc::channel::<TerrainPageKey>();
            let loader = std::sync::Arc::clone(&loader);
            let result_tx = result_tx.clone();
            let in_flight = std::sync::Arc::clone(&in_flight);
            let handle = std::thread::Builder::new()
                .name(format!("raf-terrain-{index}"))
                .spawn(move || loop {
                    let key = match job_rx.recv() {
                        Ok(key) => key,
                        Err(_) => break,
                    };
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        loader.load(key)
                    }))
                    .unwrap_or_else(|_| Err("Terrain page worker panicked.".to_string()));
                    in_flight.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    if result_tx
                        .send(TerrainPageLoad { key, result })
                        .is_err()
                    {
                        break;
                    }
                });
            if let Ok(handle) = handle {
                senders.push(job_tx);
                workers.push(handle);
            }
        }
        Self {
            senders,
            receiver: result_rx,
            in_flight,
            workers,
            next_worker: 0,
        }
    }

    pub fn worker_count(&self) -> usize {
        self.workers.len()
    }

    pub fn is_alive(&self) -> bool {
        !self.workers.is_empty()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl<L: TerrainPageLoader> TerrainPageSource for NativeTerrainPageSource<L> {
    type Page = L::Page;

    fn request(&mut self, key: TerrainPageKey) -> bool {
        if self.senders.is_empty() {
            return false;
        }
        let count = self.senders.len();
        for offset in 0..count {
            let index = (self.next_worker + offset) % count;
            if self.senders[index].send(key).is_ok() {
                self.next_worker = (index + 1) % count;
                self.in_flight
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                return true;
            }
        }
        false
    }

    fn poll(&mut self) -> Vec<TerrainPageLoad<Self::Page>> {
        let mut loads = Vec::new();
        while let Ok(load) = self.receiver.try_recv() {
            loads.push(load);
        }
        // Worker completion order depends on the OS scheduler; sort results so
        // a fixed camera path installs pages in the same deterministic order.
        loads.sort_by_key(|load| load.key);
        loads
    }

    fn in_flight(&self) -> usize {
        self.in_flight.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl<L: TerrainPageLoader> Drop for NativeTerrainPageSource<L> {
    fn drop(&mut self) {
        // Dropping every sender wakes each worker's `recv`. The joins move to a
        // short-lived reaper so a node unload, a preview reset or a project
        // close never blocks the frame that dropped the owner. Workers exit as
        // soon as their channel closes, so the reaper lives for microseconds.
        self.senders.clear();
        let workers = std::mem::take(&mut self.workers);
        if workers.is_empty() {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("raf-terrain-reaper".into())
            .spawn(move || {
                for worker in workers {
                    let _ = worker.join();
                }
            });
        // A failed spawn detaches the handles; the workers still stop on the
        // closed channels instead of leaking a blocking join into the caller.
    }
}

/// Inclusive chunk bounds for finite terrains.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkBounds {
    pub min_x: i32,
    pub min_z: i32,
    pub max_x: i32,
    pub max_z: i32,
}

impl ChunkBounds {
    pub const fn square(side: u32) -> Self {
        let side = side as i32;
        Self {
            min_x: 0,
            min_z: 0,
            max_x: side - 1,
            max_z: side - 1,
        }
    }

    pub fn contains(&self, chunk: ChunkCoord) -> bool {
        chunk.x >= self.min_x
            && chunk.x <= self.max_x
            && chunk.z >= self.min_z
            && chunk.z <= self.max_z
    }
}

/// Streaming budgets and LOD distances.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainStreamerConfig {
    pub view_distance_m: f32,
    pub lod_distances_m: [f32; 4],
    pub hysteresis_m: f32,
    /// Positive values favor detail, negative values favor coarser pages.
    pub lod_bias: f32,
    pub max_in_flight: usize,
    pub max_loads_per_update: usize,
    pub max_unloads_per_update: usize,
    pub max_resident_pages: usize,
    pub max_resident_bytes: usize,
    pub max_ring_radius: u32,
    pub failed_retry_updates: u32,
}

impl Default for TerrainStreamerConfig {
    fn default() -> Self {
        Self {
            view_distance_m: 768.0,
            lod_distances_m: TERRAIN_DEFAULT_LOD_DISTANCES_M,
            hysteresis_m: 8.0,
            lod_bias: 0.0,
            max_in_flight: 8,
            max_loads_per_update: 4,
            max_unloads_per_update: 4,
            max_resident_pages: 256,
            max_resident_bytes: 256 * 1024 * 1024,
            max_ring_radius: 32,
            failed_retry_updates: 30,
        }
    }
}

impl TerrainStreamerConfig {
    pub fn validate(&self) -> Result<(), String> {
        if !self.view_distance_m.is_finite() || self.view_distance_m <= 0.0 {
            return Err("view_distance_m must be finite and positive.".to_string());
        }
        let mut previous = 0.0f32;
        for (index, distance) in self.lod_distances_m.iter().enumerate() {
            if !distance.is_finite() || *distance <= previous {
                return Err(format!(
                    "lod_distances_m must be finite and strictly increasing; index {index} is invalid."
                ));
            }
            previous = *distance;
        }
        if !self.hysteresis_m.is_finite() || self.hysteresis_m < 0.0 {
            return Err("hysteresis_m must be finite and non-negative.".to_string());
        }
        if !self.lod_bias.is_finite() || self.lod_bias.abs() > 4.0 {
            return Err("lod_bias must be finite and within ±4.".to_string());
        }
        if self.max_in_flight == 0
            || self.max_loads_per_update == 0
            || self.max_unloads_per_update == 0
            || self.max_resident_pages == 0
            || self.max_resident_bytes < 1024
            || self.max_ring_radius == 0
            || self.max_ring_radius > 512
        {
            return Err(
                "Streaming budgets must be non-zero; max_resident_bytes >= 1024 and max_ring_radius <= 512."
                    .to_string(),
            );
        }
        if self.failed_retry_updates > 1_000_000 {
            return Err("failed_retry_updates is unreasonably large.".to_string());
        }
        Ok(())
    }
}

/// Cumulative and last-update streamer counters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerrainStreamerStats {
    pub update: u64,
    pub desired_pages: usize,
    pub resident_pages: usize,
    pub in_flight: usize,
    pub resident_bytes: usize,
    /// Resident bytes including layer pages and critical caches when the host
    /// projects its source counters into this value.
    pub page_bytes: usize,
    /// Disk page cache hits reported by the host's disk loader.
    pub disk_hits: u64,
    /// Disk page cache misses reported by the host's disk loader.
    pub disk_misses: u64,
    /// Requests currently queued or running in a worker-backed source.
    pub worker_queue: usize,
    pub budget_bytes: usize,
    pub over_budget: bool,
    pub ring_radius: i32,
    pub requests_last_update: usize,
    pub loads_last_update: usize,
    pub upgrades_last_update: usize,
    pub unloads_last_update: usize,
    pub failures_last_update: usize,
    pub discarded_last_update: usize,
    pub deferred_last_update: usize,
    pub requests_total: u64,
    pub loads_total: u64,
    pub upgrades_total: u64,
    pub unloads_total: u64,
    pub failures_total: u64,
    pub discarded_total: u64,
}

/// Page ownership events produced by one streamer update.
#[derive(Debug)]
pub enum TerrainStreamEvent<P> {
    Loaded {
        key: TerrainPageKey,
        page: P,
    },
    Upgraded {
        from: TerrainPageKey,
        key: TerrainPageKey,
        page: P,
    },
    Unloaded {
        key: TerrainPageKey,
    },
    Failed {
        key: TerrainPageKey,
        message: String,
    },
    Discarded {
        key: TerrainPageKey,
    },
}

/// Resolve an LOD level for a distance, applying instance LOD bias.
pub fn lod_for_distance(config: &TerrainStreamerConfig, distance_m: f32) -> u8 {
    let distance = biased_distance(config, distance_m);
    for (index, threshold) in config.lod_distances_m.iter().enumerate() {
        if distance <= *threshold {
            return index as u8;
        }
    }
    TERRAIN_STREAM_MAX_LOD
}

/// Resolve an LOD level while keeping a coarser current page until the camera
/// is clearly outside its band. Upgrades are immediate; demotions wait for
/// `hysteresis_m`.
pub fn lod_with_hysteresis(
    config: &TerrainStreamerConfig,
    distance_m: f32,
    current: Option<u8>,
) -> u8 {
    let target = lod_for_distance(config, distance_m);
    let Some(current) = current else {
        return target;
    };
    if current < target {
        let threshold = config
            .lod_distances_m
            .get(current as usize)
            .copied()
            .unwrap_or(f32::INFINITY);
        if biased_distance(config, distance_m) > threshold + config.hysteresis_m {
            return target;
        }
        return current;
    }
    target
}

fn biased_distance(config: &TerrainStreamerConfig, distance_m: f32) -> f32 {
    if !distance_m.is_finite() {
        return f32::INFINITY;
    }
    let scale = 2.0f32.powf(-config.lod_bias);
    (distance_m * scale).max(0.0)
}

#[derive(Debug, Clone, Copy)]
struct ResidentPage {
    key: TerrainPageKey,
    bytes: usize,
}

/// Schedules terrain pages around a camera while enforcing explicit budgets.
pub struct TerrainStreamer<S: TerrainPageSource> {
    source: S,
    config: TerrainStreamerConfig,
    chunk_size_m: f32,
    origin: [f32; 2],
    chunk_bounds: Option<ChunkBounds>,
    authored_chunks: Option<BTreeSet<ChunkCoord>>,
    resident: HashMap<ChunkCoord, ResidentPage>,
    in_flight: HashMap<ChunkCoord, TerrainPageKey>,
    failed: HashMap<TerrainPageKey, u64>,
    /// Chunks whose on-disk page changed while they stayed resident. The
    /// previous page keeps rendering until the replacement arrives from the
    /// normal worker budget; nothing is dropped eagerly.
    refresh: BTreeSet<ChunkCoord>,
    /// Chunks whose replacement request is currently in the source. A load
    /// that is not listed here but belongs to a refreshing chunk is a stale
    /// pre-edit answer and is discarded.
    refresh_in_flight: BTreeSet<ChunkCoord>,
    desired_scratch: HashMap<ChunkCoord, u8>,
    ordered_scratch: Vec<(f32, ChunkCoord, u8)>,
    unload_scratch: Vec<(f32, ChunkCoord)>,
    update_index: u64,
    stats: TerrainStreamerStats,
}

impl<S: TerrainPageSource> TerrainStreamer<S> {
    pub fn new(
        source: S,
        config: TerrainStreamerConfig,
        chunk_size_m: f32,
    ) -> Result<Self, String> {
        config.validate()?;
        if !chunk_size_m.is_finite() || chunk_size_m <= 0.0 {
            return Err("chunk_size_m must be finite and positive.".to_string());
        }
        Ok(Self {
            source,
            config,
            chunk_size_m,
            origin: [0.0, 0.0],
            chunk_bounds: None,
            authored_chunks: None,
            resident: HashMap::new(),
            in_flight: HashMap::new(),
            failed: HashMap::new(),
            refresh: BTreeSet::new(),
            refresh_in_flight: BTreeSet::new(),
            desired_scratch: HashMap::new(),
            ordered_scratch: Vec::new(),
            unload_scratch: Vec::new(),
            update_index: 0,
            stats: TerrainStreamerStats::default(),
        })
    }

    pub fn with_chunk_bounds(mut self, bounds: ChunkBounds) -> Self {
        self.chunk_bounds = Some(bounds);
        self
    }

    pub fn set_chunk_bounds(&mut self, bounds: Option<ChunkBounds>) {
        self.chunk_bounds = bounds;
    }

    /// Restrict streaming to chunks that own authored pages. `None` keeps the
    /// legacy whole-grid behavior.
    pub fn set_authored_chunks(&mut self, chunks: Option<BTreeSet<ChunkCoord>>) {
        self.authored_chunks = chunks;
    }

    pub fn authored_chunks(&self) -> Option<&BTreeSet<ChunkCoord>> {
        self.authored_chunks.as_ref()
    }

    pub fn source(&self) -> &S {
        &self.source
    }

    pub fn source_mut(&mut self) -> &mut S {
        &mut self.source
    }

    pub fn config(&self) -> &TerrainStreamerConfig {
        &self.config
    }

    pub fn set_view_distance_m(&mut self, view_distance_m: f32) -> Result<(), String> {
        if !view_distance_m.is_finite() || view_distance_m <= 0.0 {
            return Err("view_distance_m must be finite and positive.".to_string());
        }
        self.config.view_distance_m = view_distance_m;
        Ok(())
    }

    pub fn set_lod_bias(&mut self, lod_bias: f32) -> Result<(), String> {
        if !lod_bias.is_finite() || lod_bias.abs() > 4.0 {
            return Err("lod_bias must be finite and within ±4.".to_string());
        }
        self.config.lod_bias = lod_bias;
        Ok(())
    }

    pub fn set_origin(&mut self, origin: [f32; 2]) {
        if origin[0].is_finite() && origin[1].is_finite() {
            self.origin = origin;
        }
    }

    pub fn chunk_size_m(&self) -> f32 {
        self.chunk_size_m
    }

    pub fn stats(&self) -> &TerrainStreamerStats {
        &self.stats
    }

    pub fn resident_page_key(&self, chunk: ChunkCoord) -> Option<TerrainPageKey> {
        self.resident.get(&chunk).map(|page| page.key)
    }

    pub fn resident_chunks(&self) -> impl Iterator<Item = ChunkCoord> + '_ {
        self.resident.keys().copied()
    }

    pub fn in_flight_keys(&self) -> impl Iterator<Item = TerrainPageKey> + '_ {
        self.in_flight.values().copied()
    }

    /// Mark chunks for an in-place reload.
    ///
    /// The resident page stays visible and usable until the replacement page
    /// arrives; the next updates request it through the normal worker budget.
    /// Authored edits therefore never require dropping or rebuilding the
    /// streamer, the worker pool or unrelated pages.
    pub fn refresh_chunks<I>(&mut self, chunks: I)
    where
        I: IntoIterator<Item = ChunkCoord>,
    {
        for chunk in chunks {
            self.refresh.insert(chunk);
        }
    }

    /// True while a chunk waits for its replacement page.
    pub fn is_refreshing(&self, chunk: ChunkCoord) -> bool {
        self.refresh.contains(&chunk)
    }

    /// Advance the streamer by one frame.
    ///
    /// The returned events transfer page ownership to the caller. A failed
    /// load is reported as an event and retried after the configured cooldown;
    /// it never panics the frame.
    pub fn update(
        &mut self,
        camera_x: f32,
        camera_z: f32,
    ) -> Vec<TerrainStreamEvent<S::Page>> {
        self.update_index = self.update_index.wrapping_add(1);
        let mut events = Vec::new();
        let mut loads_last = 0usize;
        let mut upgrades_last = 0usize;
        let mut failures_last = 0usize;
        let mut discarded_last = 0usize;

        let mut desired = std::mem::take(&mut self.desired_scratch);
        let mut ordered = std::mem::take(&mut self.ordered_scratch);
        let ring_radius = self.fill_desired_pages(camera_x, camera_z, &mut desired, &mut ordered);
        let desired_chunks = &desired;

        // Install completed loads before unloading or requesting new work.
        for load in self.source.poll() {
            let pending = self.in_flight.get(&load.key.chunk).copied();
            if pending == Some(load.key) {
                self.in_flight.remove(&load.key.chunk);
            }
            let refreshing = self.refresh_in_flight.remove(&load.key.chunk);
            if !refreshing && self.refresh.contains(&load.key.chunk) {
                // A page requested before the authored edit landed. Installing
                // it would overwrite the edited payload with the old surface.
                discarded_last += 1;
                events.push(TerrainStreamEvent::Discarded { key: load.key });
                continue;
            }
            match load.result {
                Err(message) => {
                    failures_last += 1;
                    self.failed.insert(
                        load.key,
                        self.update_index
                            .wrapping_add(u64::from(self.config.failed_retry_updates)),
                    );
                    events.push(TerrainStreamEvent::Failed {
                        key: load.key,
                        message,
                    });
                }
                Ok(page) => {
                    let desired_lod = desired_chunks.get(&load.key.chunk).copied();
                    if desired_lod.is_none() {
                        // Keep the refresh flag: the replacement is requested
                        // again when the chunk re-enters the view ring.
                        discarded_last += 1;
                        events.push(TerrainStreamEvent::Discarded { key: load.key });
                        continue;
                    }
                    let refreshing = refreshing || self.refresh.remove(&load.key.chunk);
                    let bytes = page.resident_bytes();
                    let previous = self.resident.get(&load.key.chunk).map(|entry| entry.key);
                    if previous == Some(load.key) && !refreshing {
                        discarded_last += 1;
                        events.push(TerrainStreamEvent::Discarded { key: load.key });
                        continue;
                    }
                    self.resident.insert(
                        load.key.chunk,
                        ResidentPage {
                            key: load.key,
                            bytes,
                        },
                    );
                    if let Some(from) = previous {
                        upgrades_last += 1;
                        events.push(TerrainStreamEvent::Upgraded {
                            from,
                            key: load.key,
                            page,
                        });
                    } else {
                        loads_last += 1;
                        events.push(TerrainStreamEvent::Loaded {
                            key: load.key,
                            page,
                        });
                    }
                }
            }
        }

        // Unload pages outside the desired set (farthest first), then enforce
        // hard page/byte budgets. No global rebuild happens here.
        let mut unloads_last = 0usize;
        let mut out_of_view = std::mem::take(&mut self.unload_scratch);
        out_of_view.clear();
        out_of_view.extend(
            self.resident
                .keys()
                .copied()
                .filter(|chunk| !desired_chunks.contains_key(chunk))
                .map(|chunk| {
                    (
                        self.chunk_distance_squared(camera_x, camera_z, chunk),
                        chunk,
                    )
                }),
        );
        out_of_view.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
        });
        for &(_, chunk) in &out_of_view {
            if unloads_last >= self.config.max_unloads_per_update {
                break;
            }
            if let Some(entry) = self.resident.remove(&chunk) {
                unloads_last += 1;
                events.push(TerrainStreamEvent::Unloaded { key: entry.key });
            }
        }
        self.unload_scratch = out_of_view;

        let mut resident_bytes: usize = self.resident.values().map(|entry| entry.bytes).sum();
        while (self.resident.len() > self.config.max_resident_pages
            || resident_bytes > self.config.max_resident_bytes)
            && unloads_last < self.config.max_unloads_per_update
            && !self.resident.is_empty()
        {
            let farthest = self
                .resident
                .keys()
                .copied()
                .max_by(|a, b| {
                    self.chunk_distance_squared(camera_x, camera_z, *a)
                        .partial_cmp(&self.chunk_distance_squared(camera_x, camera_z, *b))
                        .unwrap_or(Ordering::Equal)
                        .then_with(|| a.cmp(b))
                });
            let Some(chunk) = farthest else {
                break;
            };
            if let Some(entry) = self.resident.remove(&chunk) {
                resident_bytes = resident_bytes.saturating_sub(entry.bytes);
                unloads_last += 1;
                events.push(TerrainStreamEvent::Unloaded { key: entry.key });
            } else {
                break;
            }
        }

        // Request missing pages, nearest first and within all budgets.
        let mut requests_last = 0usize;
        let mut deferred_last = 0usize;
        let mut pending_new = 0usize;
        let slots = self
            .config
            .max_resident_pages
            .saturating_sub(self.resident.len());
        for (_, chunk, target_lod) in &ordered {
            let chunk = *chunk;
            let target_lod = *target_lod;
            if !desired_chunks.contains_key(&chunk) {
                continue;
            }
            if requests_last >= self.config.max_loads_per_update {
                deferred_last += 1;
                continue;
            }
            if self.source.in_flight() >= self.config.max_in_flight {
                deferred_last += 1;
                continue;
            }
            if self.in_flight.contains_key(&chunk) {
                continue;
            }
            let resident_lod = self.resident.get(&chunk).map(|entry| entry.key.lod);
            let refreshing = self.refresh.contains(&chunk);
            if resident_lod == Some(target_lod) && !refreshing {
                continue;
            }
            let needs_slot = resident_lod.is_none();
            if needs_slot && pending_new >= slots {
                deferred_last += 1;
                continue;
            }
            let key = TerrainPageKey::new(chunk, target_lod);
            if let Some(retry_after) = self.failed.get(&key) {
                if *retry_after > self.update_index {
                    deferred_last += 1;
                    continue;
                }
            }
            if !self.source.request(key) {
                deferred_last += 1;
                continue;
            }
            if refreshing {
                self.refresh_in_flight.insert(chunk);
            }
            self.in_flight.insert(chunk, key);
            requests_last += 1;
            if needs_slot {
                pending_new += 1;
            }
        }

        if self.failed.len() > 4096 {
            self.failed
                .retain(|key, _| desired_chunks.contains_key(&key.chunk));
        }

        resident_bytes = self.resident.values().map(|entry| entry.bytes).sum();
        let desired_pages = desired.len();
        let in_flight_pages = self.in_flight.len();
        self.desired_scratch = desired;
        self.ordered_scratch = ordered;
        self.stats = TerrainStreamerStats {
            update: self.update_index,
            desired_pages,
            resident_pages: self.resident.len(),
            in_flight: in_flight_pages,
            resident_bytes,
            page_bytes: resident_bytes,
            disk_hits: self.stats.disk_hits,
            disk_misses: self.stats.disk_misses,
            worker_queue: self.source.in_flight(),
            budget_bytes: self.config.max_resident_bytes,
            over_budget: self.resident.len() > self.config.max_resident_pages
                || resident_bytes > self.config.max_resident_bytes,
            ring_radius,
            requests_last_update: requests_last,
            loads_last_update: loads_last,
            upgrades_last_update: upgrades_last,
            unloads_last_update: unloads_last,
            failures_last_update: failures_last,
            discarded_last_update: discarded_last,
            deferred_last_update: deferred_last,
            requests_total: self.stats.requests_total + requests_last as u64,
            loads_total: self.stats.loads_total + loads_last as u64,
            upgrades_total: self.stats.upgrades_total + upgrades_last as u64,
            unloads_total: self.stats.unloads_total + unloads_last as u64,
            failures_total: self.stats.failures_total + failures_last as u64,
            discarded_total: self.stats.discarded_total + discarded_last as u64,
        };
        events
    }

    fn fill_desired_pages(
        &self,
        camera_x: f32,
        camera_z: f32,
        desired: &mut HashMap<ChunkCoord, u8>,
        ordered: &mut Vec<(f32, ChunkCoord, u8)>,
    ) -> i32 {
        desired.clear();
        ordered.clear();
        if !camera_x.is_finite() || !camera_z.is_finite() {
            return 0;
        }
        let center = ChunkCoord::from_world(
            camera_x,
            camera_z,
            self.chunk_size_m,
            self.origin,
        );
        let radius = ((self.config.view_distance_m / self.chunk_size_m).ceil() as i32)
            .clamp(1, self.config.max_ring_radius as i32);
        for offset_z in -radius..=radius {
            for offset_x in -radius..=radius {
                let chunk = ChunkCoord::new(center.x + offset_x, center.z + offset_z);
                if let Some(bounds) = self.chunk_bounds {
                    if !bounds.contains(chunk) {
                        continue;
                    }
                }
                if let Some(authored) = &self.authored_chunks {
                    if !authored.contains(&chunk) {
                        continue;
                    }
                }
                let distance = self.chunk_distance(camera_x, camera_z, chunk);
                if distance > self.config.view_distance_m + 1e-3 {
                    continue;
                }
                let current = self.resident.get(&chunk).map(|entry| entry.key.lod);
                let lod = lod_with_hysteresis(&self.config, distance, current);
                desired.insert(chunk, lod);
                ordered.push((distance, chunk, lod));
            }
        }
        ordered.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
        });
        radius
    }

    fn chunk_distance(&self, camera_x: f32, camera_z: f32, chunk: ChunkCoord) -> f32 {
        self.chunk_distance_squared(camera_x, camera_z, chunk).sqrt()
    }

    fn chunk_distance_squared(&self, camera_x: f32, camera_z: f32, chunk: ChunkCoord) -> f32 {
        let min_x = self.origin[0] + chunk.x as f32 * self.chunk_size_m;
        let min_z = self.origin[1] + chunk.z as f32 * self.chunk_size_m;
        let max_x = min_x + self.chunk_size_m;
        let max_z = min_z + self.chunk_size_m;
        let nearest_x = camera_x.clamp(min_x, max_x);
        let nearest_z = camera_z.clamp(min_z, max_z);
        let dx = camera_x - nearest_x;
        let dz = camera_z - nearest_z;
        dx * dx + dz * dz
    }
}
