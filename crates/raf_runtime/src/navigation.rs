//! Deterministic fixed-tick navigation state for `RuntimeWorld`.
//!
//! The runtime owns the data set and every bounded simulation service. All
//! update budgets are expressed in work units (requests, expansions, agents,
//! tile operations), never wall-clock time, so replays remain reproducible.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use glam::Vec3;
use raf_core::scene::{SceneGraph, SceneNodeId};
use raf_navigation::{
    checksum_label, fnv1a64, AgentProfile, BakeProgress, BakeSettings, CrossingId, CrowdAgentDesc,
    CrowdAgentState, CrowdSim, CrowdStats, DebugAgent, DebugFlowField, DebugNavMesh, DebugPath,
    DebugSnapshot, DebugSnapshotOptions, DebugTraffic, FlowFieldId, FlowFieldOptions, FlowFieldSet,
    HpaGraph, LaneGraph, LaneId, NavDataSet, NavMesh, NavPath, NavProfileId, NavProjectDocument,
    NavSourceGeometry, ObstacleId, ObstacleImpact, ObstacleSet, PathBudget, PathOptions,
    PathRequestQueue, PathRequestSpec, PathStatus, RequestId, RequestMetrics, RequestPriority,
    SignalId, SignalPhase, StreamBudget, StreamingManager, TileCoord, TileStatus, TrafficAgentId,
    TrafficSim,
};
use raf_script::navigation_api::{
    NavBakeInfo, NavBakeSettings, NavBakeSource, NavNearestInfo, NavPathInfo, NavPathStatus,
    NavSampleInfo, NavigationHost, NAV_MAX_PATH_POINTS,
};
use uuid::Uuid;

use crate::navigation_asset::{
    default_persisted_reference, normalize_nav_reference, read_nav_asset, stat_nav_asset,
    write_nav_asset, NavAssetRead, NavAssetReport, NavAssetStamp, NavAssetStat,
};

/// Hard limits committed by the runtime integration.
pub const MAX_CROWD_AGENTS: usize = 128;
pub const MAX_TRAFFIC_AGENTS: usize = 128;
pub const MAX_OBSTACLES: usize = 256;
pub const MAX_PATH_REQUESTS: usize = 256;
pub const MAX_FLOW_FIELDS: usize = 32;
pub const MAX_DEBUG_PATHS: usize = 32;
pub const MAX_HPA_PORTALS: usize = 512;
pub const MAX_HPA_TILES: usize = 64;
pub const MAX_DEBUG_POLYGONS_PER_MESH: usize = 4096;
/// Loaded `.rafnav` documents kept in memory for cache probes. The runtime only
/// reads a persisted asset on explicit load/prepare, never per frame.
pub const MAX_NAV_ASSET_CACHE: usize = 4;

/// Tunables copied into one runtime navigation owner.
#[derive(Clone, Debug)]
pub struct NavigationRuntimeSettings {
    pub bake: BakeSettings,
    pub profile: AgentProfile,
    pub path_budget: PathBudget,
    pub stream_budget: StreamBudget,
    pub crowd_options: (f32, usize),
    pub flow_options: FlowFieldOptions,
    pub replan_expansions: u32,
    pub max_crowd_agents: usize,
    pub max_traffic_agents: usize,
    pub max_debug_paths: usize,
    /// Explicit bake may build a larger hierarchy once.
    pub max_hpa_portals: usize,
    pub max_hpa_tiles: usize,
    /// Fixed-tick rebuilds stay much smaller so they cannot stall a frame.
    pub tick_hpa_portals: usize,
    pub tick_hpa_tiles: usize,
    /// Project root used to resolve `.rafnav` references under `assets/`.
    pub project_root: Option<PathBuf>,
    /// Project-relative `.rafnav` reference preferred over a fresh bake.
    pub persisted_asset: Option<String>,
}

impl Default for NavigationRuntimeSettings {
    fn default() -> Self {
        Self {
            bake: BakeSettings::default(),
            profile: AgentProfile::humanoid(NavProfileId(0)),
            path_budget: PathBudget::default(),
            stream_budget: StreamBudget::default(),
            crowd_options: (2.0, 16),
            flow_options: FlowFieldOptions::default(),
            replan_expansions: 8_192,
            max_crowd_agents: MAX_CROWD_AGENTS,
            max_traffic_agents: MAX_TRAFFIC_AGENTS,
            max_debug_paths: MAX_DEBUG_PATHS,
            max_hpa_portals: MAX_HPA_PORTALS,
            max_hpa_tiles: MAX_HPA_TILES,
            tick_hpa_portals: 128,
            tick_hpa_tiles: 16,
            project_root: None,
            persisted_asset: None,
        }
    }
}

/// One loaded persisted asset, retained for diagnostics and cache hits.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedNavAsset {
    pub reference: String,
    pub file_hash: String,
    pub document_hash: String,
    pub bytes: u64,
    pub tiles: usize,
    pub polygons: usize,
    pub revision: u64,
}

#[derive(Clone, Debug)]
struct CachedNavAsset {
    stamp: NavAssetStamp,
    document: NavProjectDocument,
}

/// Deterministic work report for one fixed tick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavigationTickStats {
    pub tick: u64,
    pub crowd_agents: usize,
    pub traffic_agents: usize,
    pub queue_processed: usize,
    pub queue_expansions: u32,
    pub refreshed_paths: usize,
    pub obstacle_tiles_changed: usize,
    pub streaming_events: usize,
    pub hpa_rebuilds: usize,
    pub flow_rebuilds: usize,
}

/// Compact read-only runtime snapshot for hosts and diagnostics.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavigationSnapshot {
    pub baked: bool,
    pub revision: u64,
    pub profiles: usize,
    pub tiles: usize,
    pub polygons: usize,
    pub crowd: CrowdStats,
    pub queue: RequestMetrics,
    pub traffic_lanes: usize,
    pub traffic_signals: usize,
    pub traffic_crossings: usize,
    pub traffic_agents: usize,
    pub obstacles: usize,
    pub obstacle_version: u64,
    pub flow_fields: usize,
    pub streaming_active: bool,
    pub streaming_pending: usize,
    pub hpa_stale: bool,
    pub tick: u64,
    pub asset_loaded: bool,
    pub asset_path: Option<String>,
    pub asset_hash: Option<String>,
    pub asset_cache_entries: usize,
}

/// Read-only projection of one crowd agent bound to a scene entity.
/// `state` is the stable crowd slug (`idle`/`walking`/`blocked`/`arrived`).
#[derive(Clone, Debug, PartialEq)]
pub struct BoundCrowdAgent {
    pub agent: u64,
    pub entity: Uuid,
    pub state: String,
    pub target: Option<Vec3>,
    pub speed: f32,
}

#[derive(Clone, Debug)]
struct CrowdBinding {
    entity: Uuid,
    node: Option<SceneNodeId>,
    last_state: Option<CrowdAgentState>,
}

fn crowd_state_slug(state: CrowdAgentState) -> &'static str {
    match state {
        CrowdAgentState::Idle => "idle",
        CrowdAgentState::Moving => "walking",
        CrowdAgentState::Blocked => "blocked",
        CrowdAgentState::Arrived => "arrived",
    }
}

#[derive(Clone, Debug)]
struct FlowSpec {
    profile: NavProfileId,
    goals: Vec<Vec3>,
    options: FlowFieldOptions,
}

/// Owns every navigation subsystem used by one runtime world.
#[derive(Clone, Debug)]
pub struct RuntimeNavigation {
    settings: NavigationRuntimeSettings,
    data: NavDataSet,
    crowd: CrowdSim,
    traffic: TrafficSim,
    obstacles: ObstacleSet,
    flow_fields: FlowFieldSet,
    flow_specs: BTreeMap<FlowFieldId, FlowSpec>,
    queue: PathRequestQueue,
    streaming: StreamingManager,
    streaming_active: bool,
    streaming_profile: NavProfileId,
    hpa: BTreeMap<NavProfileId, HpaGraph>,
    hpa_stale: BTreeSet<NavProfileId>,
    obstacles_dirty: bool,
    replan_pending: bool,
    flows_dirty: bool,
    tick_count: u64,
    last_tick: NavigationTickStats,
    last_impact: Option<ObstacleImpact>,
    last_bake: Option<NavBakeInfo>,
    recorded_paths: VecDeque<DebugPath>,
    next_path_label: u64,
    loaded_asset: Option<LoadedNavAsset>,
    asset_cache: BTreeMap<String, CachedNavAsset>,
    asset_invalidated: bool,
    crowd_bindings: BTreeMap<u64, CrowdBinding>,
    crowd_entity_agents: HashMap<Uuid, u64>,
    crowd_arrived_pending: Vec<(u64, Uuid)>,
}

impl Default for RuntimeNavigation {
    fn default() -> Self {
        Self::new(NavigationRuntimeSettings::default())
    }
}

impl RuntimeNavigation {
    pub fn new(settings: NavigationRuntimeSettings) -> Self {
        let profile = settings.profile.clone();
        let data = NavDataSet {
            settings: settings.bake.clone(),
            meshes: Vec::new(),
            warnings: Vec::new(),
        };
        let streaming = StreamingManager::new(
            NavMesh::new(profile.clone(), settings.bake.clone()),
            Vec::new(),
            settings.stream_budget,
        );
        let crowd = CrowdSim::with_options(settings.crowd_options.0, settings.crowd_options.1);
        let queue = PathRequestQueue::with_budget(settings.path_budget.clone());
        Self {
            settings,
            data,
            crowd,
            traffic: TrafficSim::new(LaneGraph::new()),
            obstacles: ObstacleSet::new(4.0),
            flow_fields: FlowFieldSet::new(),
            flow_specs: BTreeMap::new(),
            queue,
            streaming,
            streaming_active: false,
            streaming_profile: profile_id_of(&profile),
            hpa: BTreeMap::new(),
            hpa_stale: BTreeSet::new(),
            obstacles_dirty: false,
            replan_pending: false,
            flows_dirty: false,
            tick_count: 0,
            last_tick: NavigationTickStats::default(),
            last_impact: None,
            last_bake: None,
            recorded_paths: VecDeque::new(),
            next_path_label: 1,
            loaded_asset: None,
            asset_cache: BTreeMap::new(),
            asset_invalidated: false,
            crowd_bindings: BTreeMap::new(),
            crowd_entity_agents: HashMap::new(),
            crowd_arrived_pending: Vec::new(),
        }
    }

    pub fn settings(&self) -> &NavigationRuntimeSettings {
        &self.settings
    }

    pub fn data(&self) -> &NavDataSet {
        &self.data
    }

    pub fn is_baked(&self) -> bool {
        !self.data.meshes.is_empty()
    }

    pub fn revision(&self) -> u64 {
        self.data
            .meshes
            .iter()
            .map(|mesh| mesh.revision)
            .max()
            .unwrap_or(0)
    }

    pub fn tile_size(&self) -> f32 {
        self.data.settings.tile_size
    }

    pub fn crowd(&self) -> &CrowdSim {
        &self.crowd
    }

    pub fn traffic(&self) -> &TrafficSim {
        &self.traffic
    }

    pub fn traffic_mut(&mut self) -> &mut TrafficSim {
        &mut self.traffic
    }

    pub fn obstacles(&self) -> &ObstacleSet {
        &self.obstacles
    }

    pub fn flow_fields(&self) -> &FlowFieldSet {
        &self.flow_fields
    }

    pub fn path_queue(&self) -> &PathRequestQueue {
        &self.queue
    }

    pub fn streaming(&self) -> &StreamingManager {
        &self.streaming
    }

    pub fn hpa_stale(&self) -> bool {
        !self.hpa_stale.is_empty()
    }

    pub fn last_tick(&self) -> &NavigationTickStats {
        &self.last_tick
    }

    pub fn last_obstacle_impact(&self) -> Option<&ObstacleImpact> {
        self.last_impact.as_ref()
    }

    pub fn last_bake(&self) -> Option<&NavBakeInfo> {
        self.last_bake.as_ref()
    }

    pub fn loaded_asset(&self) -> Option<&LoadedNavAsset> {
        self.loaded_asset.as_ref()
    }

    pub fn asset_cache_entries(&self) -> usize {
        self.asset_cache.len()
    }

    pub fn persisted_asset(&self) -> Option<&str> {
        self.settings.persisted_asset.as_deref()
    }

    pub fn project_root(&self) -> Option<&Path> {
        self.settings.project_root.as_deref()
    }

    pub fn set_project_root(&mut self, project_root: Option<PathBuf>) {
        if self.settings.project_root == project_root {
            return;
        }
        self.settings.project_root = project_root;
        self.asset_cache.clear();
        self.loaded_asset = None;
    }

    /// Binds a project root and, when the caller has no explicit reference,
    /// discovers the conventional `assets/navigation/main.rafnav` asset.
    pub fn configure_project(&mut self, project_root: &Path) {
        let changed = self.settings.project_root.as_deref() != Some(project_root);
        if changed {
            // A reference from another project must never leak into this one.
            self.settings.persisted_asset = None;
        }
        self.set_project_root(Some(project_root.to_path_buf()));
        if self.settings.persisted_asset.is_none() {
            self.settings.persisted_asset = default_persisted_reference(project_root);
        }
    }

    pub fn set_persisted_asset(&mut self, reference: Option<String>) -> Result<(), String> {
        self.settings.persisted_asset = match reference {
            Some(reference) => Some(normalize_nav_reference(&reference)?),
            None => None,
        };
        Ok(())
    }

    /// Marks the loaded mesh as out of date. The next `bake` rebuilds the
    /// navmesh; an explicit `load_persisted` may still re-read the file.
    pub fn invalidate_persisted(&mut self) {
        self.asset_invalidated = true;
        self.loaded_asset = None;
    }

    pub fn asset_invalidated(&self) -> bool {
        self.asset_invalidated
    }

    fn persisted_asset_loaded(&self, reference: &str) -> bool {
        if self.asset_invalidated
            || self
                .last_bake
                .as_ref()
                .map_or(true, |bake| bake.source != NavBakeSource::Persisted)
        {
            return false;
        }
        let Some(loaded) = self.loaded_asset.as_ref() else {
            return false;
        };
        normalize_nav_reference(reference).ok().as_deref() == Some(loaded.reference.as_str())
            && self.asset_cache.contains_key(&loaded.reference)
    }

    fn persisted_asset_is_current(&self, reference: &str, stat: &NavAssetStat) -> bool {
        if !self.persisted_asset_loaded(reference) {
            return false;
        }
        let Some(loaded) = self.loaded_asset.as_ref() else {
            return false;
        };
        self.asset_cache
            .get(&loaded.reference)
            .is_some_and(|cached| {
                cached.stamp.bytes == stat.bytes
                    && cached.stamp.modified_millis == stat.modified_millis
            })
    }

    /// Clears project/session navigation state without touching the configured
    /// bake/profile settings. Used when the editor opens a different project
    /// or session; a persisted asset must be loaded explicitly again.
    pub fn clear_navigation(&mut self) {
        let profile = self.settings.profile.clone();
        self.data = NavDataSet {
            settings: self.settings.bake.clone(),
            meshes: Vec::new(),
            warnings: Vec::new(),
        };
        self.crowd =
            CrowdSim::with_options(self.settings.crowd_options.0, self.settings.crowd_options.1);
        self.traffic = TrafficSim::new(LaneGraph::new());
        self.queue = PathRequestQueue::with_budget(self.settings.path_budget.clone());
        self.obstacles = ObstacleSet::new(4.0);
        self.flow_fields = FlowFieldSet::new();
        self.flow_specs.clear();
        self.streaming = StreamingManager::new(
            NavMesh::new(profile, self.settings.bake.clone()),
            Vec::new(),
            self.settings.stream_budget,
        );
        self.streaming_active = false;
        self.hpa.clear();
        self.hpa_stale.clear();
        self.recorded_paths.clear();
        self.next_path_label = 1;
        self.loaded_asset = None;
        self.asset_cache.clear();
        self.asset_invalidated = false;
        self.crowd_bindings.clear();
        self.crowd_entity_agents.clear();
        self.crowd_arrived_pending.clear();
        self.last_bake = None;
        self.last_impact = None;
        self.obstacles_dirty = false;
        self.replan_pending = false;
        self.flows_dirty = false;
        self.tick_count = 0;
        self.last_tick = NavigationTickStats::default();
    }

    pub fn is_active(&self) -> bool {
        !self.crowd.is_empty()
            || !self.traffic.agents().is_empty()
            || !self.queue.is_empty()
            || (self.streaming_active && self.streaming.pending_operations() > 0)
            || !self.flow_fields.is_empty()
    }

    pub fn snapshot(&self) -> NavigationSnapshot {
        NavigationSnapshot {
            baked: self.is_baked(),
            revision: self.revision(),
            profiles: self.data.meshes.len(),
            tiles: self.data.meshes.iter().map(|mesh| mesh.tile_count()).sum(),
            polygons: self.data.polygon_count(),
            crowd: self.crowd.stats(),
            queue: self.queue.metrics().clone(),
            traffic_lanes: self.traffic.graph().lane_count(),
            traffic_signals: self.traffic.graph().signal_count(),
            traffic_crossings: self.traffic.graph().crossing_count(),
            traffic_agents: self.traffic.agents().len(),
            obstacles: self.obstacles.len(),
            obstacle_version: self.obstacles.version(),
            flow_fields: self.flow_fields.len(),
            streaming_active: self.streaming_active,
            streaming_pending: self.streaming.pending_operations(),
            hpa_stale: self.hpa_stale(),
            tick: self.tick_count,
            asset_loaded: self.loaded_asset.is_some(),
            asset_path: self
                .loaded_asset
                .as_ref()
                .map(|asset| asset.reference.clone()),
            asset_hash: self
                .loaded_asset
                .as_ref()
                .map(|asset| asset.document_hash.clone()),
            asset_cache_entries: self.asset_cache.len(),
        }
    }

    /// Bakes every configured profile from one bounded triangle soup.
    pub fn bake(
        &mut self,
        geometry: &NavSourceGeometry,
        settings: NavBakeSettings,
    ) -> Result<NavBakeInfo, String> {
        self.bake_with_progress(geometry, settings, &mut |_| {})
    }

    /// Bake with a bounded progress callback. The callback runs once per tile
    /// plus validation/finish reports and never allocates progress objects.
    pub fn bake_with_progress(
        &mut self,
        geometry: &NavSourceGeometry,
        settings: NavBakeSettings,
        progress: &mut dyn FnMut(&BakeProgress),
    ) -> Result<NavBakeInfo, String> {
        if geometry.is_empty() {
            return Err("navigation geometry is empty".into());
        }
        if !settings.cell_size.is_finite()
            || !settings.tile_size.is_finite()
            || settings.cell_size <= 0.0
            || settings.tile_size < settings.cell_size
        {
            return Err("navigation bake settings are invalid".into());
        }
        let mut bake_settings = self.settings.bake.clone();
        bake_settings.cell_size = settings.cell_size;
        bake_settings.tile_size = settings.tile_size;
        let profiles = [self.settings.profile.clone()];
        let data =
            raf_navigation::bake_with_progress(&bake_settings, &profiles, geometry, &[], progress)
                .map_err(|error| error.to_string())?;
        let hash = dataset_hash(&data);
        Ok(self.install_data(data, NavBakeSource::Baked, hash, None))
    }

    /// Prefers a configured persisted asset and falls back to a fresh bake.
    /// Explicit invalidation (`invalidate_persisted`) forces the fallback.
    pub fn bake_preferring_asset(
        &mut self,
        geometry: &NavSourceGeometry,
        settings: NavBakeSettings,
    ) -> Result<NavBakeInfo, String> {
        if !self.asset_invalidated {
            let reference = self.settings.persisted_asset.clone();
            if let Some(reference) = reference {
                // Scripts may call nav_bake every frame. Once the configured
                // asset is loaded, return the cached report without filesystem
                // or bake work. Explicit load/invalidate re-checks the file.
                if self.persisted_asset_loaded(&reference) {
                    if let Some(info) = self.last_bake.clone() {
                        return Ok(info);
                    }
                }
                if let Some(root) = self.settings.project_root.clone() {
                    return match stat_nav_asset(&root, &reference) {
                        Ok(Some(stat)) => {
                            if self.persisted_asset_is_current(&reference, &stat) {
                                if let Some(info) = self.last_bake.clone() {
                                    return Ok(info);
                                }
                            }
                            self.load_persisted(&reference)
                        }
                        Ok(None) => self.bake(geometry, settings),
                        Err(error) => Err(error),
                    };
                }
            }
        }
        self.bake(geometry, settings)
    }

    /// Loads one `.rafnav` document, installing its traffic graph as authored
    /// data. Cache hits by file hash avoid decoding and rebuilding again.
    pub fn load_persisted(&mut self, reference: &str) -> Result<NavBakeInfo, String> {
        let root = self
            .project_root()
            .map(Path::to_path_buf)
            .ok_or_else(|| "navigation project root is not configured".to_string())?;
        let normalized = normalize_nav_reference(reference)?;
        let stat = stat_nav_asset(&root, &normalized)?
            .ok_or_else(|| format!("Navigation asset '{normalized}' was not found"))?;
        self.settings.persisted_asset = Some(normalized.clone());
        if let Some(cached) = self.asset_cache.get(&normalized) {
            if cached.stamp.bytes == stat.bytes
                && cached.stamp.modified_millis == stat.modified_millis
            {
                let stamp = cached.stamp.clone();
                let document = cached.document.clone();
                return self.install_document(document, &normalized, stamp.clone(), stamp.bytes);
            }
        }
        let read: NavAssetRead = read_nav_asset(&root, &normalized)?;
        self.cache_document(&read.reference, &read.stamp, &read.document);
        self.install_document(
            read.document,
            &read.reference,
            read.stamp.clone(),
            read.stamp.bytes,
        )
    }

    /// Installs a data set produced by the bounded editor worker. The editor
    /// owns the worker so baking never runs on the render thread; the runtime
    /// only commits the finished snapshot here.
    pub fn install_baked_dataset(&mut self, data: NavDataSet) -> Result<NavBakeInfo, String> {
        if data.is_empty() {
            return Err("navigation data set is empty".into());
        }
        let hash = dataset_hash(&data);
        Ok(self.install_data(data, NavBakeSource::Baked, hash, None))
    }

    /// Installs a document decoded by the bounded editor worker. The read
    /// already validated the payload; this commit keeps the cache and traffic
    /// graph consistent with an explicit `load_persisted`.
    pub fn install_loaded_asset(&mut self, read: NavAssetRead) -> Result<NavBakeInfo, String> {
        let reference = read.reference.clone();
        let stamp = read.stamp.clone();
        let bytes = stamp.bytes;
        self.settings.persisted_asset = Some(reference.clone());
        self.cache_document(&reference, &stamp, &read.document);
        self.install_document(read.document, &reference, stamp, bytes)
    }

    /// Builds the project document from the live data set and authored traffic.
    pub fn project_document(&self) -> NavProjectDocument {
        let mut traffic = self.traffic.graph().clone();
        traffic.ensure_next_ids();
        NavProjectDocument::new(self.data.clone(), traffic)
    }

    /// Atomically writes the current data set and traffic graph.
    pub fn write_persisted(
        &mut self,
        reference: &str,
        overwrite: bool,
    ) -> Result<NavAssetReport, String> {
        let root = self
            .project_root()
            .map(Path::to_path_buf)
            .ok_or_else(|| "navigation project root is not configured".to_string())?;
        let document = self.project_document();
        let report = write_nav_asset(&root, reference, &document, overwrite)?;
        self.settings.persisted_asset = Some(report.reference.clone());
        let modified_millis = stat_nav_asset(&root, &report.reference)
            .ok()
            .flatten()
            .and_then(|stat| stat.modified_millis);
        let stamp = NavAssetStamp {
            path: report.path.clone(),
            bytes: report.bytes as u64,
            modified_millis,
            hash: report.hash.clone(),
        };
        self.cache_document(&report.reference, &stamp, &document);
        self.loaded_asset = Some(LoadedNavAsset {
            reference: report.reference.clone(),
            file_hash: report.hash.clone(),
            document_hash: report.document_hash.clone(),
            bytes: report.bytes as u64,
            tiles: report.tiles,
            polygons: report.polygons,
            revision: report.revision,
        });
        if let Some(info) = self.last_bake.as_mut() {
            info.source = NavBakeSource::Persisted;
            info.asset_path = Some(report.reference.clone());
            info.hash = report.document_hash.clone();
            info.bytes = report.bytes;
        }
        self.asset_invalidated = false;
        Ok(report)
    }

    fn install_document(
        &mut self,
        mut document: NavProjectDocument,
        reference: &str,
        stamp: NavAssetStamp,
        bytes: u64,
    ) -> Result<NavBakeInfo, String> {
        document.validate().map_err(|error| error.to_string())?;
        document.traffic.ensure_next_ids();
        let document_hash = document.content_hash()?;
        let revision = document.revision();
        let tiles = document.tiles();
        let polygons = document.polygons();
        self.traffic = TrafficSim::new(document.traffic.clone());
        let loaded = LoadedNavAsset {
            reference: reference.to_string(),
            file_hash: stamp.hash.clone(),
            document_hash: document_hash.clone(),
            bytes,
            tiles,
            polygons,
            revision,
        };
        Ok(self.install_data(
            document.data,
            NavBakeSource::Persisted,
            document_hash,
            Some(loaded),
        ))
    }

    fn install_data(
        &mut self,
        data: NavDataSet,
        source: NavBakeSource,
        hash: String,
        loaded_asset: Option<LoadedNavAsset>,
    ) -> NavBakeInfo {
        let warnings = data.warnings.iter().take(64).cloned().collect::<Vec<_>>();
        if let Some(mesh) = data.meshes.first() {
            self.settings.profile = mesh.profile.clone();
            self.settings.bake = mesh.settings.clone();
        }
        let profiles = data.profile_count();
        let tiles = data.tile_count();
        let polygons = data.polygon_count();
        let revision = data
            .meshes
            .iter()
            .map(|mesh| mesh.revision)
            .max()
            .unwrap_or(0);
        let asset_path = loaded_asset.as_ref().map(|asset| asset.reference.clone());
        let bytes = loaded_asset
            .as_ref()
            .map(|asset| asset.bytes as usize)
            .unwrap_or(0);

        self.data = data;
        self.crowd =
            CrowdSim::with_options(self.settings.crowd_options.0, self.settings.crowd_options.1);
        self.queue = PathRequestQueue::with_budget(self.settings.path_budget.clone());
        self.flow_fields = FlowFieldSet::new();
        self.flow_specs.clear();
        self.recorded_paths.clear();
        self.next_path_label = 1;
        self.rebuild_hierarchy_after_bake();
        self.configure_streaming_from_primary();
        self.obstacles_dirty = !self.obstacles.is_empty();
        self.replan_pending = true;
        self.flows_dirty = true;
        self.last_impact = None;
        self.loaded_asset = loaded_asset;
        self.asset_invalidated = false;
        let info = NavBakeInfo {
            profiles,
            tiles,
            polygons,
            revision,
            warnings,
            source,
            hash,
            asset_path,
            bytes,
        };
        self.last_bake = Some(info.clone());
        info
    }

    fn cache_document(
        &mut self,
        reference: &str,
        stamp: &NavAssetStamp,
        document: &NavProjectDocument,
    ) {
        if self.asset_cache.len() >= MAX_NAV_ASSET_CACHE
            && !self.asset_cache.contains_key(reference)
        {
            if let Some(key) = self.asset_cache.keys().next().cloned() {
                self.asset_cache.remove(&key);
            }
        }
        self.asset_cache.insert(
            reference.to_string(),
            CachedNavAsset {
                stamp: stamp.clone(),
                document: document.clone(),
            },
        );
    }

    fn rebuild_hierarchy_after_bake(&mut self) {
        let mut graphs = BTreeMap::new();
        let mut stale = BTreeSet::new();
        for mesh in &self.data.meshes {
            if mesh.portals.len() <= self.settings.max_hpa_portals
                && mesh.tiles.len() <= self.settings.max_hpa_tiles
            {
                match HpaGraph::build(mesh) {
                    Ok(graph) => {
                        graphs.insert(mesh.profile.id, graph);
                    }
                    Err(_) => {
                        stale.insert(mesh.profile.id);
                    }
                }
            } else {
                stale.insert(mesh.profile.id);
            }
        }
        self.hpa = graphs;
        self.hpa_stale = stale;
    }

    fn configure_streaming_from_primary(&mut self) {
        let Some(mesh) = self.data.meshes.first() else {
            self.streaming_active = false;
            return;
        };
        self.streaming_profile = mesh.profile.id;
        self.streaming = StreamingManager::new(
            mesh.clone(),
            mesh.tiles.values().cloned().collect(),
            self.settings.stream_budget,
        );
        self.streaming_active = true;
    }

    /// Requests a new desired tile set for the streamed profile. At most one
    /// tile operation is applied per fixed tick.
    pub fn set_streaming_tiles(&mut self, tiles: impl IntoIterator<Item = TileCoord>) -> bool {
        if !self.streaming_active {
            return false;
        }
        self.streaming.set_desired_tiles(tiles);
        true
    }

    pub fn streaming_statuses(&self) -> Vec<TileStatus> {
        if self.streaming_active {
            self.streaming.statuses()
        } else {
            Vec::new()
        }
    }

    pub fn add_obstacle_circle(
        &mut self,
        center: Vec3,
        radius: f32,
        min_y: f32,
        max_y: f32,
    ) -> Option<ObstacleId> {
        if !center.is_finite()
            || !radius.is_finite()
            || radius <= 0.0
            || !min_y.is_finite()
            || !max_y.is_finite()
            || max_y <= min_y
            || self.obstacles.len() >= MAX_OBSTACLES
        {
            return None;
        }
        let id = self.obstacles.add_circle(center, radius, min_y, max_y);
        self.obstacles_dirty = true;
        Some(id)
    }

    pub fn add_obstacle_box(
        &mut self,
        center: Vec3,
        half_extents: Vec3,
        yaw: f32,
        min_y: f32,
        max_y: f32,
    ) -> Option<ObstacleId> {
        if !center.is_finite()
            || !half_extents.is_finite()
            || half_extents.min_element() <= 0.0
            || !yaw.is_finite()
            || !min_y.is_finite()
            || !max_y.is_finite()
            || max_y <= min_y
            || self.obstacles.len() >= MAX_OBSTACLES
        {
            return None;
        }
        let id = self
            .obstacles
            .add_box(center, half_extents, yaw, min_y, max_y);
        self.obstacles_dirty = true;
        Some(id)
    }

    pub fn remove_obstacle(&mut self, id: ObstacleId) -> bool {
        let removed = self.obstacles.remove(id).is_some();
        if removed {
            self.obstacles_dirty = true;
        }
        removed
    }

    pub fn add_traffic_lane(&mut self, points: Vec<Vec3>, width: f32, speed: f32) -> LaneId {
        self.traffic.graph_mut().add_lane(points, width, speed)
    }

    /// Queues a budgeted path request for a later tick.
    pub fn request_path(
        &mut self,
        profile: NavProfileId,
        start: Vec3,
        goal: Vec3,
        priority: RequestPriority,
        tag: u64,
    ) -> Result<RequestId, String> {
        if self.queue.len() >= MAX_PATH_REQUESTS {
            return Err("path request queue budget exceeded".into());
        }
        if !start.is_finite() || !goal.is_finite() {
            return Err("path request endpoints must be finite".into());
        }
        let mut spec = PathRequestSpec::new(profile, start, goal);
        spec.priority = priority;
        spec.tag = tag;
        spec.options.max_expansions = spec
            .options
            .max_expansions
            .min(self.settings.path_budget.max_expansions.max(1));
        self.queue.enqueue(spec).map_err(|error| error.to_string())
    }

    /// Builds one shared-destination flow field and registers it for rebuilds.
    pub fn build_flow_field(
        &mut self,
        profile: NavProfileId,
        goals: &[Vec3],
    ) -> Result<FlowFieldId, String> {
        if goals.is_empty() || goals.len() > 32 || goals.iter().any(|goal| !goal.is_finite()) {
            return Err("flow goals must contain 1..=32 finite positions".into());
        }
        if self.flow_fields.len() >= MAX_FLOW_FIELDS {
            return Err("flow field budget exceeded".into());
        }
        let mesh = self
            .data
            .mesh(profile)
            .ok_or_else(|| "navigation profile is not baked".to_string())?;
        let id = self
            .flow_fields
            .build(
                mesh,
                Some(&self.obstacles),
                goals,
                &self.settings.flow_options,
            )
            .map_err(|error| error.to_string())?;
        self.flow_specs.insert(
            id,
            FlowSpec {
                profile,
                goals: goals.to_vec(),
                options: self.settings.flow_options.clone(),
            },
        );
        Ok(id)
    }

    /// Adds one crowd agent within the runtime budget and plans its first path.
    pub fn spawn_crowd_agent(
        &mut self,
        profile: NavProfileId,
        position: Vec3,
        target: Option<Vec3>,
    ) -> Result<u64, String> {
        if !position.is_finite() || target.is_some_and(|target| !target.is_finite()) {
            return Err("crowd position and target must be finite".into());
        }
        if self.crowd.len() >= self.settings.max_crowd_agents {
            return Err("crowd agent budget exceeded".into());
        }
        let profile_data = self
            .data
            .mesh(profile)
            .map(|mesh| mesh.profile.clone())
            .unwrap_or_else(|| self.settings.profile.clone());
        let desc = CrowdAgentDesc {
            profile,
            position: Vec3::new(position.x, 0.0, position.z),
            max_speed: profile_data.speed.max(0.1),
            radius: profile_data.radius.max(0.05),
            acceleration: profile_data.acceleration.max(0.1),
            target: target.map(|target| Vec3::new(target.x, 0.0, target.z)),
            neighbor_distance: 4.0,
            avoidance: true,
            flow: None,
        };
        let id = self
            .crowd
            .add_agent(desc)
            .map_err(|error| error.to_string())?;
        if target.is_some() {
            self.plan_agent_path(profile, id.0);
        }
        Ok(id.0)
    }

    /// Changes one crowd target and refreshes only that agent's path.
    pub fn set_crowd_agent_target(&mut self, agent: u64, target: Vec3) -> Result<bool, String> {
        if !target.is_finite() {
            return Err("crowd target must be finite".into());
        }
        let id = raf_navigation::CrowdAgentId(agent);
        let Some(snapshot) = self.crowd.snapshot_agent(id) else {
            return Ok(false);
        };
        let profile = snapshot.profile;
        if !self
            .crowd
            .set_target(id, Vec3::new(target.x, 0.0, target.z))
        {
            return Ok(false);
        }
        self.plan_agent_path(profile, agent);
        Ok(true)
    }

    /// Binds one existing crowd agent to one scene entity (by stable node
    /// uuid). One agent drives at most one entity and one entity is driven
    /// by at most one agent; repeating either is an explicit error, while
    /// rebinding the same pair is idempotent. The agent keeps simulating
    /// independently of whether the entity still exists.
    pub fn crowd_bind(&mut self, agent: u64, entity: Uuid) -> Result<bool, String> {
        if entity == Uuid::nil() {
            return Err("crowd entity uuid must not be nil".into());
        }
        if self
            .crowd
            .snapshot_agent(raf_navigation::CrowdAgentId(agent))
            .is_none()
        {
            return Err(format!("crowd agent {agent} does not exist"));
        }
        if let Some(other) = self.crowd_entity_agents.get(&entity) {
            return if *other == agent {
                Ok(true)
            } else {
                Err(format!(
                    "entity {entity} is already bound to crowd agent {other}"
                ))
            };
        }
        if let Some(binding) = self.crowd_bindings.get(&agent) {
            return Err(format!(
                "crowd agent {agent} is already bound to entity {}",
                binding.entity
            ));
        }
        self.crowd_bindings.insert(
            agent,
            CrowdBinding {
                entity,
                node: None,
                last_state: None,
            },
        );
        self.crowd_entity_agents.insert(entity, agent);
        Ok(true)
    }

    /// Removes the binding of one agent. The agent itself keeps existing in
    /// the crowd simulation; use `crowd_remove` to delete it.
    pub fn crowd_unbind(&mut self, agent: u64) -> Result<bool, String> {
        let Some(binding) = self.crowd_bindings.remove(&agent) else {
            return Ok(false);
        };
        if self.crowd_entity_agents.get(&binding.entity) == Some(&agent) {
            self.crowd_entity_agents.remove(&binding.entity);
        }
        Ok(true)
    }

    pub fn crowd_bound_entity(&self, agent: u64) -> Option<Uuid> {
        self.crowd_bindings
            .get(&agent)
            .map(|binding| binding.entity)
    }

    pub fn crowd_get_position(&self, agent: u64) -> Option<Vec3> {
        self.crowd
            .snapshot_agent(raf_navigation::CrowdAgentId(agent))
            .map(|snapshot| snapshot.position)
    }

    /// Stable state slug for one agent (`idle`/`walking`/`blocked`/
    /// `arrived`). A missing agent reports `idle`; hosts that must tell
    /// absence apart check `crowd_get_position` first.
    pub fn crowd_get_state(&self, agent: u64) -> String {
        self.crowd
            .snapshot_agent(raf_navigation::CrowdAgentId(agent))
            .map_or_else(
                || "idle".to_string(),
                |s| crowd_state_slug(s.state).to_string(),
            )
    }

    /// Overrides the cruise speed cap of one crowd agent (single profile,
    /// no per-agent profile switching). Works for bound and unbound agents.
    pub fn crowd_set_speed(&mut self, agent: u64, speed: f32) -> Result<bool, String> {
        if !speed.is_finite() || speed <= 0.0 || speed > 1000.0 {
            return Err("crowd speed must be finite and within (0, 1000]".into());
        }
        Ok(self
            .crowd
            .set_max_speed(raf_navigation::CrowdAgentId(agent), speed))
    }

    /// Deletes one crowd agent and any binding attached to it.
    pub fn crowd_remove(&mut self, agent: u64) -> Result<bool, String> {
        if !self.crowd.remove_agent(raf_navigation::CrowdAgentId(agent)) {
            return Ok(false);
        }
        if let Some(binding) = self.crowd_bindings.remove(&agent) {
            self.crowd_entity_agents.remove(&binding.entity);
        }
        Ok(true)
    }

    /// Every current binding in agent order, with live crowd state.
    pub fn crowd_bound_agents(&self) -> Vec<BoundCrowdAgent> {
        self.crowd_bindings
            .iter()
            .map(|(agent, binding)| {
                let snapshot = self
                    .crowd
                    .snapshot_agent(raf_navigation::CrowdAgentId(*agent));
                BoundCrowdAgent {
                    agent: *agent,
                    entity: binding.entity,
                    state: snapshot.as_ref().map_or_else(
                        || "idle".to_string(),
                        |s| crowd_state_slug(s.state).to_string(),
                    ),
                    target: snapshot.as_ref().and_then(|s| s.target),
                    speed: snapshot.map_or(0.0, |s| s.velocity.length()),
                }
            })
            .collect()
    }

    /// Arrival edges recorded since the last drain, in tick order. The
    /// runtime records them deterministically; delivering them as script
    /// events is left to the host that owns a script context.
    pub fn crowd_arrived_events(&self) -> &[(u64, Uuid)] {
        &self.crowd_arrived_pending
    }

    pub fn drain_crowd_arrived(&mut self) -> Vec<(u64, Uuid)> {
        std::mem::take(&mut self.crowd_arrived_pending)
    }

    fn note_crowd_arrivals(&mut self) {
        if self.crowd_bindings.is_empty() {
            return;
        }
        let mut arrived = Vec::new();
        for (agent, binding) in self.crowd_bindings.iter_mut() {
            let Some(snapshot) = self
                .crowd
                .snapshot_agent(raf_navigation::CrowdAgentId(*agent))
            else {
                continue;
            };
            if snapshot.state == CrowdAgentState::Arrived
                && binding.last_state != Some(CrowdAgentState::Arrived)
            {
                arrived.push((*agent, binding.entity));
            }
            binding.last_state = Some(snapshot.state);
        }
        while self.crowd_arrived_pending.len() + arrived.len() >= 256 {
            if self.crowd_arrived_pending.is_empty() {
                break;
            }
            self.crowd_arrived_pending.remove(0);
        }
        self.crowd_arrived_pending.extend(arrived);
    }

    /// Copies every bound agent snapshot onto its entity scene transform.
    /// Runs in O(bound agents) after the first resolution per binding: the
    /// scene node id is cached from the stable uuid and revalidated each
    /// tick, so a removed entity is rescanned only once. Mutates the scene
    /// directly (the same transform pattern physics/animation use), so the
    /// presentation path picks the new transforms up without a rebuild.
    /// Position is world XZ on the crowd plane (y = 0), converted to the
    /// entity local space through its parent like script `set_position`;
    /// yaw follows XZ velocity above an epsilon, adjusted by parent yaw.
    pub fn sync_bound_entities(&mut self, scene: &mut SceneGraph) -> usize {
        if self.crowd_bindings.is_empty() {
            return 0;
        }
        let mut pending = Vec::with_capacity(self.crowd_bindings.len());
        for (agent, binding) in &self.crowd_bindings {
            let Some(snapshot) = self
                .crowd
                .snapshot_agent(raf_navigation::CrowdAgentId(*agent))
            else {
                continue;
            };
            pending.push((*agent, binding.entity, snapshot.position, snapshot.velocity));
        }
        let mut applied = 0usize;
        for (agent, entity, position, velocity) in pending {
            let cached = self
                .crowd_bindings
                .get(&agent)
                .and_then(|binding| binding.node)
                .filter(|id| {
                    scene.is_valid_node(*id)
                        && scene.get(*id).map_or(false, |node| node.uuid == entity)
                });
            let node_id = match cached {
                Some(id) => Some(id),
                None => scene.iter().find_map(|(id, node)| {
                    (node.uuid == entity && scene.is_valid_node(id)).then_some(id)
                }),
            };
            let Some(node_id) = node_id else {
                continue;
            };
            if let Some(binding) = self.crowd_bindings.get_mut(&agent) {
                binding.node = Some(node_id);
            }
            let parent = scene
                .get(node_id)
                .and_then(|node| node.parent)
                .filter(|parent| scene.is_valid_node(*parent));
            let (local_position, parent_yaw_deg) = match parent {
                Some(parent_id) => {
                    let parent_world = scene.world_matrix(parent_id);
                    let local = if parent_world.determinant().abs() > 1.0e-8 {
                        parent_world.inverse().transform_point3(position)
                    } else {
                        position
                    };
                    let (_, rotation, _) = parent_world.to_scale_rotation_translation();
                    let (_, yaw, _) = rotation.to_euler(glam::EulerRot::YXZ);
                    (local, yaw.to_degrees())
                }
                None => (position, 0.0),
            };
            if !local_position.is_finite() {
                continue;
            }
            let moving = velocity.x * velocity.x + velocity.z * velocity.z > 1.0e-8;
            let world_yaw_deg = velocity.x.atan2(velocity.z).to_degrees();
            let Some(node) = scene.get_mut(node_id) else {
                continue;
            };
            node.position = local_position;
            if moving && world_yaw_deg.is_finite() && parent_yaw_deg.is_finite() {
                node.rotation.y =
                    (world_yaw_deg - parent_yaw_deg + 180.0).rem_euclid(360.0) - 180.0;
            }
            applied += 1;
        }
        applied
    }

    /// Adds one car to an authored lane within the runtime traffic budget.
    pub fn spawn_traffic_agent(
        &mut self,
        lane: u32,
        distance: f32,
        speed: f32,
    ) -> Result<u64, String> {
        if !distance.is_finite() || !speed.is_finite() || distance < 0.0 || speed < 0.0 {
            return Err("traffic spawn values must be finite and non-negative".into());
        }
        if self.traffic.agents().len() >= self.settings.max_traffic_agents {
            return Err("traffic agent budget exceeded".into());
        }
        let lane = LaneId(lane);
        if self.traffic.graph().lane(lane).is_none() {
            return Err("traffic lane does not exist".into());
        }
        let id: TrafficAgentId = self
            .traffic
            .spawn(lane, distance, speed)
            .map_err(|error| error.to_string())?;
        Ok(id.0)
    }

    /// Requests a pedestrian phase at an authored crossing.
    pub fn request_traffic_crossing(&mut self, crossing: u32) -> Result<bool, String> {
        Ok(self
            .traffic
            .request_pedestrian_crossing(raf_navigation::CrossingId(crossing)))
    }

    /// One bounded fixed-step update. Never performs file, GPU or wall-clock work.
    pub fn tick(&mut self, dt: f32) -> NavigationTickStats {
        let mut stats = NavigationTickStats {
            tick: self.tick_count,
            ..NavigationTickStats::default()
        };
        if !dt.is_finite() || dt <= 0.0 {
            self.last_tick = stats.clone();
            return stats;
        }
        if self.data.meshes.is_empty() {
            // Without a baked mesh, crowd agents still follow direct targets and
            // traffic continues on any authored lanes. Path queues stay pending
            // until a profile exists.
            self.crowd.step_with_flow(dt, &self.flow_fields);
            self.note_crowd_arrivals();
            if !self.traffic.agents().is_empty() {
                self.traffic.step(dt);
            }
            self.tick_count = self.tick_count.saturating_add(1);
            stats.tick = self.tick_count;
            stats.crowd_agents = self.crowd.len();
            stats.traffic_agents = self.traffic.agents().len();
            self.last_tick = stats.clone();
            return stats;
        }

        if self.obstacles_dirty {
            let mut changed_tiles = 0usize;
            for mesh in &mut self.data.meshes {
                let impact = mesh.apply_obstacles(&self.obstacles);
                changed_tiles = changed_tiles.saturating_add(impact.changed_tiles.len());
                self.hpa_stale.insert(mesh.profile.id);
                self.last_impact = Some(impact);
            }
            stats.obstacle_tiles_changed = changed_tiles;
            self.obstacles_dirty = false;
            self.replan_pending = true;
            self.flows_dirty = true;
        }

        if self.streaming_active && self.streaming.pending_operations() > 0 {
            let events = self.streaming.tick();
            stats.streaming_events = events.len();
            if !events.is_empty() {
                self.sync_streamed_mesh();
                self.replan_pending = true;
                self.flows_dirty = true;
            }
        }

        // Rebuild at most one small hierarchy per tick. Larger meshes keep the
        // flat planner until the next explicit bake.
        if !self.hpa_stale.is_empty() && stats.hpa_rebuilds == 0 {
            let stale: Vec<NavProfileId> = self.hpa_stale.iter().copied().collect();
            for profile in stale {
                let Some(mesh) = self.data.mesh(profile) else {
                    self.hpa_stale.remove(&profile);
                    continue;
                };
                if mesh.portals.len() > self.settings.tick_hpa_portals
                    || mesh.tiles.len() > self.settings.tick_hpa_tiles
                {
                    continue;
                }
                if let Ok(graph) = HpaGraph::build(mesh) {
                    self.hpa.insert(profile, graph);
                    self.hpa_stale.remove(&profile);
                    stats.hpa_rebuilds = 1;
                    break;
                }
            }
        }

        if self.replan_pending {
            let options = PathOptions {
                allow_partial: true,
                smooth: true,
                max_expansions: self.settings.replan_expansions.max(1),
                ..PathOptions::default()
            };
            let mut refreshed = 0usize;
            for mesh in &self.data.meshes {
                refreshed =
                    refreshed.saturating_add(self.crowd.refresh_stale_paths(mesh, &options));
            }
            stats.refreshed_paths = refreshed;
            self.replan_pending = false;
        }

        if self.flows_dirty || !self.flow_fields.is_empty() {
            stats.flow_rebuilds = self.rebuild_one_stale_flow();
            self.flows_dirty = false;
        }

        let results = self.queue.tick_data(&self.data);
        stats.queue_processed = results.len();
        stats.queue_expansions = self.queue.metrics().last_expansions;

        self.crowd.step_with_flow(dt, &self.flow_fields);
        self.note_crowd_arrivals();
        if self.traffic.graph().lane_count() > 0 || !self.traffic.agents().is_empty() {
            self.traffic.step(dt);
        }

        self.tick_count = self.tick_count.saturating_add(1);
        stats.tick = self.tick_count;
        stats.crowd_agents = self.crowd.len();
        stats.traffic_agents = self.traffic.agents().len();
        self.last_tick = stats.clone();
        stats
    }

    fn sync_streamed_mesh(&mut self) {
        if !self.streaming_active {
            return;
        }
        let profile = self.streaming_profile;
        let Some(mesh) = self.data.mesh_mut(profile) else {
            return;
        };
        *mesh = self.streaming.nav().clone();
        if !self.obstacles.is_empty() {
            let impact = mesh.apply_obstacles(&self.obstacles);
            if !impact.changed_tiles.is_empty() {
                self.last_impact = Some(impact);
            }
        }
        self.hpa_stale.insert(profile);
    }

    fn rebuild_one_stale_flow(&mut self) -> usize {
        let revision = self.revision();
        let obstacle_version = self.obstacles.version();
        let mut rebuilt = 0usize;
        let mut stale: Option<FlowFieldId> = None;
        for (id, field) in self.flow_fields.iter() {
            if field.nav_revision != revision || field.obstacle_version != obstacle_version {
                stale = Some(*id);
                break;
            }
        }
        if let Some(id) = stale {
            if let Some(spec) = self.flow_specs.get(&id).cloned() {
                if let Some(mesh) = self.data.mesh(spec.profile) {
                    if self
                        .flow_fields
                        .replace(id, mesh, Some(&self.obstacles), &spec.goals, &spec.options)
                        .is_ok()
                    {
                        rebuilt = 1;
                    }
                }
            }
        }
        rebuilt
    }

    /// Hierarchical query when fresh, flat A* while the hierarchy is stale.
    pub fn find_path(
        &mut self,
        profile: NavProfileId,
        start: Vec3,
        goal: Vec3,
        options: &PathOptions,
    ) -> Result<NavPathInfo, String> {
        if !start.is_finite() || !goal.is_finite() {
            return Err("path endpoints must be finite".into());
        }
        let mesh = self
            .data
            .mesh(profile)
            .ok_or_else(|| "navigation profile is not baked".to_string())?;
        let mut options = options.clone();
        options.max_expansions = options
            .max_expansions
            .min(self.settings.path_budget.max_expansions.max(1))
            .max(1);
        let path = match self.hpa.get(&profile) {
            Some(graph) if !graph.is_stale(mesh) => graph.find_path(mesh, start, goal, &options),
            _ => mesh.find_path_with(start, goal, &options),
        };
        let status = match path.status {
            PathStatus::Complete => NavPathStatus::Complete,
            PathStatus::Partial => NavPathStatus::Partial,
            PathStatus::Failed => NavPathStatus::Failed,
        };
        self.record_path(&path);
        let max_points = NAV_MAX_PATH_POINTS;
        Ok(NavPathInfo {
            status: Some(status),
            points: path
                .points
                .iter()
                .take(max_points)
                .map(|point| point.position)
                .collect(),
            length: path.length,
            expanded: path.expanded,
            revision: path.revision,
        })
    }

    pub fn nearest(
        &self,
        profile: NavProfileId,
        point: Vec3,
        max_distance: f32,
    ) -> Option<NavNearestInfo> {
        let mesh = self.data.mesh(profile)?;
        mesh.nearest_point(point, max_distance)
            .map(|nearest| NavNearestInfo {
                position: nearest.position,
                distance: nearest.distance,
                poly: nearest.poly,
            })
    }

    pub fn sample(&self, profile: NavProfileId, point: Vec3) -> Option<NavSampleInfo> {
        let mesh = self.data.mesh(profile)?;
        let nearest = mesh.nearest_point(point, 4.0);
        let mut info = NavSampleInfo {
            position: nearest.as_ref().map_or(point, |value| value.position),
            walkable: nearest.is_some(),
            cost: None,
            direction: Vec3::ZERO,
        };
        for (_, field) in self.flow_fields.iter() {
            if field.profile != profile {
                continue;
            }
            if let Some(cost) = field.cost_at(point) {
                info.cost = Some(cost);
            }
            if let Some(direction) = field.direction_at(point) {
                info.direction = direction;
                break;
            }
        }
        Some(info)
    }

    fn record_path(&mut self, path: &NavPath) {
        if path.points.is_empty() {
            return;
        }
        let label = format!("path#{}", self.next_path_label);
        self.next_path_label = self.next_path_label.wrapping_add(1).max(1);
        self.recorded_paths
            .push_back(DebugPath::from_path(label, path));
        while self.recorded_paths.len() > self.settings.max_debug_paths {
            self.recorded_paths.pop_front();
        }
    }

    /// Serializable snapshot for editor overlays and diagnostics.
    pub fn debug_snapshot(&self) -> DebugSnapshot {
        let options = DebugSnapshotOptions {
            max_polygons_per_mesh: MAX_DEBUG_POLYGONS_PER_MESH,
            include_tiles: true,
            include_paths: true,
        };
        let mut snapshot = DebugSnapshot::new();
        let statuses = if self.streaming_active {
            self.streaming.statuses()
        } else {
            Vec::new()
        };
        for mesh in &self.data.meshes {
            let debug = if self.streaming_active && mesh.profile.id == self.streaming_profile {
                DebugNavMesh::from_statuses(mesh, &statuses, &options)
            } else {
                DebugNavMesh::from_nav(mesh, &options)
            };
            snapshot.push_navmesh(debug);
        }
        for path in &self.recorded_paths {
            snapshot.push_path(path.clone());
        }
        for agent in self.crowd.snapshot() {
            snapshot.push_agent(DebugAgent::from_crowd(&agent));
        }
        snapshot.set_queue(self.queue.metrics());
        for (_, field) in self.flow_fields.iter() {
            snapshot.push_flow_field(DebugFlowField::from_field(field));
        }
        if self.traffic.graph().lane_count() > 0
            || !self.traffic.agents().is_empty()
            || self.traffic.graph().signals().next().is_some()
        {
            snapshot.set_traffic(DebugTraffic::from_sim(&self.traffic));
        }
        snapshot.frame = self.tick_count;
        snapshot
    }

    pub fn set_crowd_time_horizon(&mut self, horizon: f32) {
        self.crowd.set_time_horizon(horizon);
    }

    pub fn set_crowd_max_neighbors(&mut self, count: usize) {
        self.crowd.set_max_neighbors(count);
    }

    fn plan_agent_path(&mut self, profile: NavProfileId, agent: u64) {
        let options = PathOptions {
            allow_partial: true,
            smooth: true,
            max_expansions: self.settings.replan_expansions.max(1),
            ..PathOptions::default()
        };
        let Some(mesh) = self.data.mesh(profile) else {
            return;
        };
        let agent_id = raf_navigation::CrowdAgentId(agent);
        self.crowd.set_path_required(agent_id, true);
        let Some(snapshot) = self
            .crowd
            .snapshot_agent(agent_id)
        else {
            return;
        };
        let Some(target) = snapshot.target else {
            return;
        };
        let path = mesh.find_path_with(snapshot.position, target, &options);
        if path.status != PathStatus::Failed {
            self.crowd.set_path(agent_id, path);
        }
    }
}

fn dataset_hash(data: &NavDataSet) -> String {
    ron::ser::to_string(data)
        .map(|encoded| checksum_label(fnv1a64(encoded.as_bytes())))
        .unwrap_or_default()
}

/// Script-facing handle that shares one runtime navigation owner without
/// exposing `RuntimeNavigation` internals to `raf_script`.
#[derive(Clone)]
pub struct RuntimeNavigationHost {
    inner: Arc<Mutex<RuntimeNavigation>>,
}

impl RuntimeNavigationHost {
    pub fn new(inner: Arc<Mutex<RuntimeNavigation>>) -> Self {
        Self { inner }
    }

    pub fn runtime(&self) -> &Arc<Mutex<RuntimeNavigation>> {
        &self.inner
    }
}

impl NavigationHost for RuntimeNavigationHost {
    fn nav_bake(
        &self,
        geometry: &NavSourceGeometry,
        settings: NavBakeSettings,
    ) -> Result<NavBakeInfo, String> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .bake_preferring_asset(geometry, settings)
    }

    fn nav_path(
        &self,
        profile: NavProfileId,
        start: Vec3,
        goal: Vec3,
        max_points: usize,
    ) -> Result<NavPathInfo, String> {
        let mut navigation = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut info = navigation.find_path(profile, start, goal, &PathOptions::default())?;
        info.points
            .truncate(max_points.clamp(1, NAV_MAX_PATH_POINTS));
        Ok(info)
    }

    fn nav_nearest(
        &self,
        profile: NavProfileId,
        point: Vec3,
        max_distance: f32,
    ) -> Result<Option<NavNearestInfo>, String> {
        if !point.is_finite() || !max_distance.is_finite() || max_distance < 0.0 {
            return Err("nearest query is invalid".into());
        }
        Ok(self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .nearest(profile, point, max_distance))
    }

    fn nav_sample(
        &self,
        profile: NavProfileId,
        point: Vec3,
    ) -> Result<Option<NavSampleInfo>, String> {
        if !point.is_finite() {
            return Err("sample position must be finite".into());
        }
        Ok(self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .sample(profile, point))
    }

    fn crowd_spawn(
        &self,
        profile: NavProfileId,
        position: Vec3,
        target: Option<Vec3>,
    ) -> Result<u64, String> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .spawn_crowd_agent(profile, position, target)
    }

    fn crowd_set_target(&self, agent: u64, target: Vec3) -> Result<bool, String> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .set_crowd_agent_target(agent, target)
    }

    fn crowd_bind(&self, agent: u64, entity: Uuid) -> Result<bool, String> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .crowd_bind(agent, entity)
    }

    fn crowd_unbind(&self, agent: u64) -> Result<bool, String> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .crowd_unbind(agent)
    }

    fn crowd_bound_entity(&self, agent: u64) -> Result<Option<Uuid>, String> {
        Ok(self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .crowd_bound_entity(agent))
    }

    fn crowd_get_position(&self, agent: u64) -> Result<Option<Vec3>, String> {
        Ok(self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .crowd_get_position(agent))
    }

    fn crowd_get_state(&self, agent: u64) -> Result<Option<String>, String> {
        let navigation = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if navigation.crowd_get_position(agent).is_none() {
            return Ok(None);
        }
        Ok(Some(navigation.crowd_get_state(agent)))
    }

    fn crowd_set_speed(&self, agent: u64, speed: f32) -> Result<bool, String> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .crowd_set_speed(agent, speed)
    }

    fn crowd_remove(&self, agent: u64) -> Result<bool, String> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .crowd_remove(agent)
    }

    fn traffic_spawn(&self, lane: u32, distance: f32, speed: f32) -> Result<u64, String> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .spawn_traffic_agent(lane, distance, speed)
    }

    fn traffic_request_crossing(&self, crossing: u32) -> Result<bool, String> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .request_traffic_crossing(crossing)
    }

    fn traffic_lane_create(
        &self,
        points: Vec<Vec3>,
        width: f32,
        speed_limit: f32,
    ) -> Result<u32, String> {
        let mut navigation = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        navigation
            .traffic
            .graph_mut()
            .try_add_lane(points, width, speed_limit)
            .map(|id| id.0)
            .map_err(|error| error.to_string())
    }

    fn traffic_lane_update(
        &self,
        lane: u32,
        points: Option<Vec<Vec3>>,
        width: Option<f32>,
        speed_limit: Option<f32>,
    ) -> Result<bool, String> {
        let mut navigation = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        navigation
            .traffic
            .graph_mut()
            .try_update_lane(LaneId(lane), points.as_deref(), width, speed_limit)
            .map_err(|error| error.to_string())
    }

    fn traffic_lane_connect(&self, from: u32, to: u32, stop_line: f32) -> Result<bool, String> {
        let mut navigation = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        navigation
            .traffic
            .graph_mut()
            .try_connect(LaneId(from), LaneId(to), None, stop_line)
            .map_err(|error| error.to_string())
    }

    fn traffic_signal_create(
        &self,
        green_lanes: Vec<u32>,
        green: f32,
        yellow: f32,
        all_red: f32,
        pedestrian: f32,
        crossing: Option<u32>,
    ) -> Result<u32, String> {
        let mut navigation = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let lanes: Vec<LaneId> = green_lanes.into_iter().map(LaneId).collect();
        let mut phases = vec![
            SignalPhase::green("green", green, lanes.clone()),
            SignalPhase::yellow("yellow", yellow, lanes),
            SignalPhase::all_red("all-red", all_red),
        ];
        if pedestrian > 0.0 {
            let crossing = crossing
                .map(CrossingId)
                .ok_or_else(|| "pedestrian phase requires a crossing id".to_string())?;
            phases.push(SignalPhase::pedestrian("pedestrian", pedestrian, crossing));
        }
        navigation
            .traffic
            .graph_mut()
            .try_add_signal(phases)
            .map(|id| id.0)
            .map_err(|error| error.to_string())
    }

    fn traffic_signal_set_phase(&self, signal: u32, phase: usize) -> Result<bool, String> {
        let mut navigation = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        navigation
            .traffic
            .graph_mut()
            .try_set_signal_phase(SignalId(signal), phase)
            .map_err(|error| error.to_string())
    }

    fn traffic_signal_set_duration(
        &self,
        signal: u32,
        phase: usize,
        duration: f32,
    ) -> Result<bool, String> {
        let mut navigation = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        navigation
            .traffic
            .graph_mut()
            .try_set_signal_phase_duration(SignalId(signal), phase, duration)
            .map_err(|error| error.to_string())
    }

    fn traffic_crossing_create(
        &self,
        position: Vec3,
        width: f32,
        length: f32,
        signal: Option<u32>,
    ) -> Result<u32, String> {
        let mut navigation = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        navigation
            .traffic
            .graph_mut()
            .try_add_crossing(position, width, length, signal.map(SignalId))
            .map(|id| id.0)
            .map_err(|error| error.to_string())
    }

    fn traffic_crossing_set_signal(
        &self,
        crossing: u32,
        signal: Option<u32>,
    ) -> Result<bool, String> {
        let mut navigation = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        navigation
            .traffic
            .graph_mut()
            .try_set_crossing_signal(CrossingId(crossing), signal.map(SignalId))
            .map_err(|error| error.to_string())
    }
}

fn profile_id_of(profile: &AgentProfile) -> NavProfileId {
    profile.id
}

#[cfg(test)]
mod tests {
    use super::*;
    use raf_navigation::{CrossingId, NavSourceGeometry, SignalPhase, TrafficSignal};

    fn plane_navigation() -> RuntimeNavigation {
        let mut navigation = RuntimeNavigation::default();
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, 12.0, 12.0);
        navigation
            .bake(
                &geometry,
                NavBakeSettings {
                    cell_size: 0.5,
                    tile_size: 4.0,
                },
            )
            .unwrap();
        navigation
    }

    #[test]
    fn runtime_navigation_tick_is_deterministic() {
        let run = || {
            let mut navigation = plane_navigation();
            for index in 0..6 {
                let offset = (index as f32 - 2.5) * 1.2;
                navigation
                    .spawn_crowd_agent(
                        NavProfileId(0),
                        Vec3::new(-8.0, 0.0, offset),
                        Some(Vec3::new(8.0, 0.0, offset + 0.4)),
                    )
                    .unwrap();
            }
            for _ in 0..180 {
                navigation.tick(1.0 / 60.0);
            }
            (
                navigation.crowd.snapshot(),
                navigation.last_tick().clone(),
                navigation.snapshot(),
            )
        };
        let first = run();
        let second = run();
        assert_eq!(first, second);
    }

    #[test]
    fn path_queue_budget_limits_one_tick() {
        let mut navigation = plane_navigation();
        for index in 0..9 {
            navigation
                .request_path(
                    NavProfileId(0),
                    Vec3::new(-10.0 + index as f32 * 0.1, 0.0, -10.0),
                    Vec3::new(10.0, 0.0, 10.0),
                    RequestPriority::Normal,
                    index,
                )
                .unwrap();
        }
        let stats = navigation.tick(1.0 / 60.0);
        assert!(stats.queue_processed <= navigation.settings().path_budget.max_requests);
        assert!(
            stats.queue_expansions <= navigation.settings().path_budget.max_expansions,
            "{}",
            stats.queue_expansions
        );
        assert_eq!(
            navigation.path_queue().metrics().pending,
            9 - stats.queue_processed
        );
    }

    #[test]
    fn obstacles_refresh_crowd_paths_with_a_bounded_step() {
        let mut navigation = plane_navigation();
        let agent = navigation
            .spawn_crowd_agent(
                NavProfileId(0),
                Vec3::new(-8.0, 0.0, 0.0),
                Some(Vec3::new(8.0, 0.0, 0.0)),
            )
            .unwrap();
        assert!(agent > 0);
        navigation.tick(1.0 / 60.0);
        navigation
            .add_obstacle_box(Vec3::ZERO, Vec3::new(0.5, 1.5, 5.0), 0.0, 0.0, 3.0)
            .unwrap();
        let stats = navigation.tick(1.0 / 60.0);
        assert!(stats.obstacle_tiles_changed > 0);
        assert!(stats.refreshed_paths > 0);
        // Small graphs are rebuilt in the same bounded tick; larger graphs stay
        // stale and use flat A* until an explicit bake.
        assert!(stats.hpa_rebuilds > 0 || navigation.hpa_stale());
        let _ = navigation.debug_snapshot();
    }

    #[test]
    fn failed_navmesh_path_blocks_instead_of_direct_steering() {
        let mut navigation = plane_navigation();
        let off_mesh = Vec3::new(30.0, 0.0, 0.0);
        let agent = navigation
            .spawn_crowd_agent(NavProfileId(0), off_mesh, Some(Vec3::ZERO))
            .unwrap();

        for _ in 0..120 {
            navigation.tick(1.0 / 60.0);
        }

        let snapshot = navigation
            .crowd
            .snapshot_agent(raf_navigation::CrowdAgentId(agent))
            .unwrap();
        assert!(
            snapshot.position.distance(off_mesh) < 0.1,
            "{:?}",
            snapshot.position
        );
        assert_eq!(snapshot.state, CrowdAgentState::Blocked);
    }

    #[test]
    fn partial_navmesh_path_stops_at_its_reachable_end() {
        let mut navigation = plane_navigation();
        let agent = navigation
            .spawn_crowd_agent(
                NavProfileId(0),
                Vec3::new(-8.0, 0.0, 0.0),
                Some(Vec3::new(8.0, 0.0, 0.0)),
            )
            .unwrap();
        navigation
            .add_obstacle_box(
                Vec3::ZERO,
                Vec3::new(0.5, 1.5, 20.0),
                0.0,
                0.0,
                3.0,
            )
            .unwrap();

        for _ in 0..600 {
            navigation.tick(1.0 / 60.0);
        }

        let snapshot = navigation
            .crowd
            .snapshot_agent(raf_navigation::CrowdAgentId(agent))
            .unwrap();
        assert_eq!(snapshot.path_status, Some(PathStatus::Partial));
        assert!(
            snapshot.position.x > -8.0,
            "agent did not follow partial path: {snapshot:?}"
        );
        assert!(
            snapshot.position.x < -0.5,
            "agent crossed unreachable wall: {snapshot:?}"
        );
        assert_eq!(snapshot.state, CrowdAgentState::Blocked);
    }

    #[test]
    fn traffic_signals_advance_and_crossings_are_requested() {
        let mut navigation = plane_navigation();
        let lane = navigation.add_traffic_lane(
            vec![Vec3::new(-10.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)],
            3.5,
            10.0,
        );
        let signal = navigation.traffic_mut().graph_mut().add_signal(vec![
            SignalPhase::green("north", 2.0, vec![lane]),
            SignalPhase::yellow("clear", 1.0, vec![]),
            SignalPhase::all_red("stop", 1.0),
        ]);
        let crossing =
            navigation
                .traffic_mut()
                .graph_mut()
                .add_crossing(Vec3::ZERO, 3.0, 8.0, Some(signal));
        assert!(navigation.request_traffic_crossing(crossing.0).unwrap());
        for _ in 0..10 {
            navigation.tick(0.25);
        }
        let phase = navigation
            .traffic()
            .graph()
            .signal(signal)
            .unwrap()
            .phase_index;
        assert_eq!(phase, 1);
        assert!(navigation
            .traffic()
            .graph()
            .crossing(CrossingId(crossing.0))
            .is_some());
    }

    #[test]
    fn debug_snapshot_keeps_polygon_and_path_budgets() {
        let mut navigation = plane_navigation();
        navigation
            .spawn_crowd_agent(
                NavProfileId(0),
                Vec3::new(-8.0, 0.0, -8.0),
                Some(Vec3::new(8.0, 0.0, 8.0)),
            )
            .unwrap();
        navigation
            .find_path(
                NavProfileId(0),
                Vec3::new(-8.0, 0.0, -8.0),
                Vec3::new(8.0, 0.0, 8.0),
                &PathOptions::default(),
            )
            .unwrap();
        let snapshot = navigation.debug_snapshot();
        assert_eq!(snapshot.navmeshes.len(), 1);
        assert!(snapshot.navmeshes[0].polygons.len() <= MAX_DEBUG_POLYGONS_PER_MESH);
        assert_eq!(snapshot.agents.len(), 1);
        assert!(!snapshot.paths.is_empty());
        assert!(snapshot.paths.len() <= MAX_DEBUG_PATHS);
    }

    #[test]
    fn persisted_asset_wins_over_bake_and_invalidation_forces_rebake() {
        let mut source = plane_navigation();
        let lane = source.add_traffic_lane(
            vec![Vec3::new(-8.0, 0.0, 0.0), Vec3::new(8.0, 0.0, 0.0)],
            3.5,
            12.0,
        );
        let crossing = source
            .traffic
            .graph_mut()
            .try_add_crossing(Vec3::ZERO, 4.0, 6.0, None)
            .unwrap();
        let signal = source
            .traffic
            .graph_mut()
            .try_add_signal(vec![
                SignalPhase::green("green", 8.0, vec![lane]),
                SignalPhase::pedestrian("walk", 6.0, crossing),
            ])
            .unwrap();
        source
            .traffic
            .graph_mut()
            .try_set_crossing_signal(crossing, Some(signal))
            .unwrap();
        let persisted_tiles = source.data.tile_count();
        assert!(persisted_tiles > 0);

        let root =
            std::env::temp_dir().join(format!("rafnav-runtime-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("assets/navigation")).unwrap();
        let report = crate::navigation_asset::write_nav_asset(
            &root,
            "navigation/main.rafnav",
            &source.project_document(),
            false,
        )
        .unwrap();
        assert_eq!(report.traffic_lanes, 1);
        assert_eq!(report.traffic_signals, 1);
        assert_eq!(report.traffic_crossings, 1);

        let mut settings = NavigationRuntimeSettings::default();
        settings.project_root = Some(root.clone());
        settings.persisted_asset = Some("navigation/main.rafnav".into());
        let mut navigation = RuntimeNavigation::new(settings);
        let mut smaller = NavSourceGeometry::new();
        smaller.add_ground_plane(Vec3::ZERO, 2.0, 2.0);
        let info = navigation
            .bake_preferring_asset(
                &smaller,
                NavBakeSettings {
                    cell_size: 0.5,
                    tile_size: 4.0,
                },
            )
            .unwrap();
        assert_eq!(info.source, NavBakeSource::Persisted);
        assert_eq!(info.tiles, persisted_tiles);
        assert_eq!(info.asset_path.as_deref(), Some("navigation/main.rafnav"));
        assert!(info.hash.starts_with("fnv1a64:"));
        assert_eq!(navigation.snapshot().traffic_lanes, 1);
        assert_eq!(navigation.snapshot().traffic_signals, 1);
        assert_eq!(navigation.snapshot().traffic_crossings, 1);
        assert_eq!(navigation.asset_cache_entries(), 1);

        // A cache hit must reuse the decoded document.
        let cached = navigation
            .bake_preferring_asset(
                &smaller,
                NavBakeSettings {
                    cell_size: 0.5,
                    tile_size: 4.0,
                },
            )
            .unwrap();
        assert_eq!(cached.source, NavBakeSource::Persisted);
        assert_eq!(cached.tiles, persisted_tiles);

        navigation.invalidate_persisted();
        assert!(navigation.asset_invalidated());
        let rebaked = navigation
            .bake_preferring_asset(
                &smaller,
                NavBakeSettings {
                    cell_size: 0.5,
                    tile_size: 4.0,
                },
            )
            .unwrap();
        assert_eq!(rebaked.source, NavBakeSource::Baked);
        assert_ne!(rebaked.tiles, persisted_tiles);
        assert!(!navigation.asset_invalidated());

        // Writing after a bake must persist the authored lanes again.
        let rewritten = navigation
            .write_persisted("navigation/main.rafnav", true)
            .unwrap();
        assert_eq!(rewritten.traffic_lanes, 1);
        assert!(rewritten.overwritten);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn runtime_host_authors_lanes_signals_and_crossings() {
        let inner = Arc::new(Mutex::new(plane_navigation()));
        let host = RuntimeNavigationHost::new(Arc::clone(&inner));
        let lane = host
            .traffic_lane_create(
                vec![Vec3::new(-6.0, 0.0, 0.0), Vec3::new(6.0, 0.0, 0.0)],
                3.5,
                12.0,
            )
            .unwrap();
        assert!(host
            .traffic_lane_update(lane, None, Some(4.0), Some(10.0))
            .unwrap());
        assert!(host.traffic_lane_connect(lane, lane, 2.0).unwrap());
        let crossing = host
            .traffic_crossing_create(Vec3::ZERO, 4.0, 6.0, None)
            .unwrap();
        let signal = host
            .traffic_signal_create(vec![lane], 8.0, 2.0, 1.0, 6.0, Some(crossing))
            .unwrap();
        assert!(host.traffic_signal_set_phase(signal, 1).unwrap());
        assert!(host.traffic_signal_set_duration(signal, 1, 3.0).unwrap());
        assert!(host
            .traffic_crossing_set_signal(crossing, Some(signal))
            .unwrap());
        let navigation = inner.lock().unwrap();
        assert_eq!(navigation.snapshot().traffic_lanes, 1);
        assert_eq!(navigation.snapshot().traffic_signals, 1);
        assert_eq!(navigation.snapshot().traffic_crossings, 1);
        assert!(navigation
            .traffic
            .graph()
            .lane(LaneId(lane))
            .is_some_and(|lane| lane.width == 4.0 && lane.speed_limit == 10.0));
    }

    #[test]
    fn crowd_binding_is_unique_and_syncs_entity_transform() {
        let mut navigation = plane_navigation();
        let mut scene = SceneGraph::new();
        let root = scene.add_root("World");
        let guard = scene.add_child(root, "Guard");
        let other = scene.add_child(root, "Other");
        let guard_uuid = scene.get(guard).unwrap().uuid;
        let agent = navigation
            .spawn_crowd_agent(
                NavProfileId(0),
                Vec3::new(-4.0, 0.0, 0.0),
                Some(Vec3::new(4.0, 0.0, 0.0)),
            )
            .unwrap();
        let second = navigation
            .spawn_crowd_agent(NavProfileId(0), Vec3::new(0.0, 0.0, 2.0), None)
            .unwrap();
        assert!(navigation.crowd_bind(agent, guard_uuid).unwrap());
        // Same pair is idempotent; a second agent on the same entity fails.
        assert!(navigation.crowd_bind(agent, guard_uuid).unwrap());
        assert!(navigation.crowd_bind(second, guard_uuid).is_err());
        assert_eq!(navigation.crowd_bound_entity(agent), Some(guard_uuid));
        assert!(navigation.crowd_set_speed(agent, 2.0).unwrap());
        assert!(navigation.crowd_set_speed(agent, -1.0).is_err());

        for _ in 0..30 {
            navigation.tick(1.0 / 60.0);
        }
        let before = scene.get(guard).unwrap().position;
        assert_eq!(navigation.sync_bound_entities(&mut scene), 1);
        let after = scene.get(guard).unwrap();
        assert_ne!(after.position, before);
        assert!(
            after.position.x > -4.0,
            "{before:?} -> {:?}",
            after.position
        );
        assert!((after.position.y).abs() < 1.0e-4);
        assert!(after.rotation.y.abs() > 1.0, "yaw {:?}", after.rotation);
        assert_eq!(navigation.crowd_bound_agents().len(), 1);
        assert_eq!(scene.get(other).unwrap().position, Vec3::ZERO);

        assert!(navigation.crowd_unbind(agent).unwrap());
        assert_eq!(navigation.crowd_bound_entity(agent), None);
        assert!(navigation.crowd_bind(second, guard_uuid).unwrap());
        assert!(navigation.crowd_remove(second).unwrap());
        assert_eq!(navigation.crowd_bound_entity(second), None);
        assert!(!navigation.crowd_remove(second).unwrap());
    }

    #[test]
    fn traffic_signal_type_is_constructible() {
        let signal = TrafficSignal::new(
            raf_navigation::SignalId(1),
            vec![SignalPhase::green("g", 1.0, vec![])],
        );
        assert_eq!(signal.phase_remaining(), 1.0);
    }
}
