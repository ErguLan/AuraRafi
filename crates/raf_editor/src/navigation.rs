//! Editor-side navigation state and bounded debug overlay.
//!
//! Navigation data is session-local editor state, never a scene field. The
//! overlay lines are produced on demand and handed to the viewport as a
//! transient frame input, so saving the project cannot persist debug flags.

use std::path::{Path, PathBuf};

use glam::Vec3;
use raf_navigation::{NavDataSet, NavProjectDocument, SignalPhaseKind, TileState};
use raf_render::api_graphic_basic::command_list::BasicLine;
use raf_runtime::navigation::{RuntimeNavigation, MAX_NAV_ASSET_CACHE};
use raf_runtime::navigation_asset::{
    normalize_nav_reference, probe_nav_asset, read_nav_asset, stat_nav_asset, NavAssetReport,
};
use raf_script::navigation_api::{scene_navigation_geometry, NavBakeInfo, NavBakeSettings};

use crate::commands::output::CommandOutput;
use crate::commands::parser::ParsedCommand;
use crate::native_editor_runtime::NativeEditorRuntime;
use crate::navigation_job::{NavigationJobFinished, NavigationJobOutcome, NavigationJobState};
use crate::navigation_panel::{
    NavigationBoundAgentRow, NavigationCrossingRow, NavigationDebugLayer, NavigationLaneRow,
    NavigationRuntimeView, NavigationSignalRow, NavigationTrafficView, MAX_NAVIGATION_PANEL_ROWS,
};

/// Hard segment budget for the complete navigation overlay.
pub const MAX_NAV_DEBUG_SEGMENTS: usize = 4096;
const MAX_NAV_POLYGON_SEGMENTS: usize = 3072;
const MAX_NAV_TILE_SEGMENTS: usize = 256;
const MAX_NAV_PATH_SEGMENTS: usize = 512;
const MAX_NAV_AGENT_SEGMENTS: usize = 256;
const MAX_NAV_TRAFFIC_SEGMENTS: usize = 512;
const MAX_NAV_SIGNAL_SEGMENTS: usize = 256;

const NAVMESH_COLOR: [u8; 4] = [86, 216, 255, 150];
const PATH_COLOR: [u8; 4] = [255, 180, 64, 220];
const AGENT_COLOR: [u8; 4] = [255, 255, 255, 230];
const AGENT_VELOCITY_COLOR: [u8; 4] = [255, 240, 120, 200];
const AGENT_TARGET_COLOR: [u8; 4] = [255, 100, 180, 230];
const TILE_LOADED_COLOR: [u8; 4] = [80, 200, 120, 110];
const TILE_QUEUED_COLOR: [u8; 4] = [240, 200, 80, 140];
const TILE_LOADING_COLOR: [u8; 4] = [90, 160, 255, 140];
const TILE_UNLOADING_COLOR: [u8; 4] = [240, 140, 80, 140];
const TILE_FAILED_COLOR: [u8; 4] = [255, 90, 80, 180];
const LANE_COLOR: [u8; 4] = [255, 214, 92, 180];
const LANE_CONNECTION_COLOR: [u8; 4] = [120, 255, 190, 200];
const CROSSING_COLOR: [u8; 4] = [120, 220, 255, 170];
const SIGNAL_GREEN_COLOR: [u8; 4] = [90, 255, 130, 230];
const SIGNAL_YELLOW_COLOR: [u8; 4] = [255, 210, 70, 230];
const SIGNAL_RED_COLOR: [u8; 4] = [255, 90, 80, 230];
const SIGNAL_PEDESTRIAN_COLOR: [u8; 4] = [150, 220, 255, 230];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavigationDebugFlags {
    pub enabled: bool,
    pub navmesh: bool,
    pub paths: bool,
    pub agents: bool,
    pub traffic: bool,
    pub signals: bool,
    pub tiles: bool,
}

impl Default for NavigationDebugFlags {
    fn default() -> Self {
        Self {
            enabled: false,
            navmesh: true,
            paths: true,
            agents: true,
            traffic: true,
            signals: true,
            tiles: true,
        }
    }
}

impl NavigationDebugFlags {
    fn toggle(&mut self) {
        self.enabled = !self.enabled;
    }

    fn set(&mut self, name: &str, value: bool) -> bool {
        match name {
            "enabled" | "on" => self.enabled = value,
            "navmesh" => self.navmesh = value,
            "paths" => self.paths = value,
            "agents" => self.agents = value,
            "traffic" => self.traffic = value,
            "signals" => self.signals = value,
            "tiles" => self.tiles = value,
            _ => return false,
        }
        true
    }

    /// Typed layer toggle used by the retained navigation panel.
    pub fn set_layer(&mut self, layer: NavigationDebugLayer, value: bool) {
        match layer {
            NavigationDebugLayer::Overlay => self.enabled = value,
            NavigationDebugLayer::Navmesh => self.navmesh = value,
            NavigationDebugLayer::Paths => self.paths = value,
            NavigationDebugLayer::Agents => self.agents = value,
            NavigationDebugLayer::Traffic => self.traffic = value,
            NavigationDebugLayer::Signals => self.signals = value,
            NavigationDebugLayer::Tiles => self.tiles = value,
        }
    }

    fn any_layer(&self) -> bool {
        self.navmesh || self.paths || self.agents || self.traffic || self.signals || self.tiles
    }
}

/// Completed preview of a dry-run bake. Nothing is installed into the runtime.
#[derive(Clone, Debug, PartialEq)]
struct NavigationPanelPreview {
    tiles: usize,
    polygons: usize,
    lanes: usize,
    signals: usize,
    crossings: usize,
    hash: String,
    warnings: Vec<String>,
}

#[derive(Clone, Debug)]
struct PanelJobRequest {
    reference: Option<String>,
    write: bool,
    overwrite: bool,
    dry_run: bool,
    rebuild: bool,
}

/// Editor-only owner of a baked runtime navigation graph plus overlay flags.
pub struct EditorNavigation {
    runtime: RuntimeNavigation,
    debug: NavigationDebugFlags,
    last_bake: Option<NavBakeInfo>,
    project_root: Option<PathBuf>,
    jobs: NavigationJobState,
    panel_request: Option<PanelJobRequest>,
    panel_error: Option<String>,
    panel_reference: Option<String>,
    panel_dry_run: bool,
    panel_preview: Option<NavigationPanelPreview>,
}

impl Default for EditorNavigation {
    fn default() -> Self {
        Self {
            runtime: RuntimeNavigation::default(),
            debug: NavigationDebugFlags::default(),
            last_bake: None,
            project_root: None,
            jobs: NavigationJobState::default(),
            panel_request: None,
            panel_error: None,
            panel_reference: None,
            panel_dry_run: false,
            panel_preview: None,
        }
    }
}

impl EditorNavigation {
    pub fn runtime(&self) -> &RuntimeNavigation {
        &self.runtime
    }

    pub fn runtime_mut(&mut self) -> &mut RuntimeNavigation {
        &mut self.runtime
    }

    pub fn debug_flags(&self) -> NavigationDebugFlags {
        self.debug
    }

    pub fn debug_flags_mut(&mut self) -> &mut NavigationDebugFlags {
        &mut self.debug
    }

    pub fn last_bake(&self) -> Option<&NavBakeInfo> {
        self.last_bake.as_ref()
    }

    pub fn project_root(&self) -> Option<&Path> {
        self.project_root.as_deref()
    }

    /// Keeps the editor navigation owner aligned with the open project so
    /// `navigation.bake path=...` can resolve `assets/<path>.rafnav`.
    pub fn set_project_root(&mut self, project_root: Option<&Path>) {
        let changed = self.project_root.as_deref() != project_root;
        self.project_root = project_root.map(Path::to_path_buf);
        match self.project_root.as_deref() {
            Some(root) => self.runtime.configure_project(root),
            None => {
                let _ = self.runtime.set_persisted_asset(None);
                self.runtime.set_project_root(None);
            }
        }
        if changed {
            // A different project/session must not inherit a stale navmesh,
            // another project's authored lanes or an in-flight worker result.
            self.jobs = NavigationJobState::default();
            self.reset_panel_result();
            self.runtime.clear_navigation();
            self.last_bake = None;
        }
    }

    /// Clears the session navmesh, traffic graph and caches while keeping the
    /// configured project root.
    pub fn clear(&mut self) {
        self.jobs = NavigationJobState::default();
        self.reset_panel_result();
        self.runtime.clear_navigation();
        self.last_bake = None;
    }

    fn reset_panel_result(&mut self) {
        self.panel_request = None;
        self.panel_error = None;
        self.panel_reference = None;
        self.panel_dry_run = false;
        self.panel_preview = None;
    }

    pub fn panel_error(&self) -> Option<&str> {
        self.panel_error.as_deref()
    }

    /// Records a panel-level failure. The job slot also reflects the error so
    /// the status pill and the error line cannot disagree.
    pub fn set_panel_error(&mut self, error: Option<String>) {
        match error {
            Some(error) => {
                // A traffic/authoring failure must not overwrite the status of
                // an in-flight bake. The error line remains visible either way.
                if !self.jobs.is_running() {
                    self.jobs.fail_last(error.clone());
                }
                self.panel_error = Some(error);
            }
            None => {
                self.jobs.clear_error();
                self.panel_error = None;
            }
        }
    }

    pub fn load_persisted(&mut self, reference: &str) -> Result<NavBakeInfo, String> {
        let info = self.runtime.load_persisted(reference)?;
        self.last_bake = Some(info.clone());
        Ok(info)
    }

    pub fn write_persisted(
        &mut self,
        reference: &str,
        overwrite: bool,
    ) -> Result<NavAssetReport, String> {
        let report = self.runtime.write_persisted(reference, overwrite)?;
        self.last_bake = self.runtime.last_bake().cloned();
        Ok(report)
    }

    pub fn bake(
        &mut self,
        scene: &raf_core::scene::SceneGraph,
        settings: NavBakeSettings,
    ) -> Result<NavBakeInfo, String> {
        let source = scene_navigation_geometry(scene);
        if source.geometry.is_empty() {
            return Err("navigation.bake found no walkable scene geometry".into());
        }
        let mut info = self.runtime.bake(&source.geometry, settings)?;
        info.warnings.extend(source.warnings);
        self.last_bake = Some(info.clone());
        Ok(info)
    }

    /// Starts a bounded worker bake. `rebuild` invalidates the persisted mesh
    /// and allows replacing an existing asset; a plain Bake refuses to
    /// overwrite. Dry runs compute a preview and never install or write.
    pub fn start_panel_bake(
        &mut self,
        scene: &raf_core::scene::SceneGraph,
        settings: NavBakeSettings,
        reference: &str,
        dry_run: bool,
        rebuild: bool,
    ) -> Result<(), String> {
        if self.jobs.is_running() {
            return Err("a navigation bake or load is already running".into());
        }
        let reference = crate::navigation_panel::panel_reference(reference)?;
        if reference.is_some() && self.project_root.is_none() {
            return Err("navigation persistence requires an open project".into());
        }
        let write = !dry_run && reference.is_some();
        let overwrite = rebuild;
        if !dry_run && write && !overwrite {
            if let (Some(root), Some(reference)) =
                (self.project_root.as_deref(), reference.as_deref())
            {
                if stat_nav_asset(root, reference)?.is_some() {
                    return Err(format!(
                        "Navigation asset '{reference}' already exists; use Rebuild to replace it"
                    ));
                }
            }
        }
        let source = scene_navigation_geometry(scene);
        if source.geometry.is_empty() {
            return Err("navigation.bake found no walkable scene geometry".into());
        }
        if rebuild {
            self.runtime.invalidate_persisted();
        }
        let profile = self.runtime.settings().profile.clone();
        self.panel_error = None;
        self.panel_preview = None;
        self.panel_reference = reference.clone();
        self.panel_dry_run = dry_run;
        self.panel_request = Some(PanelJobRequest {
            reference,
            write,
            overwrite,
            dry_run,
            rebuild,
        });
        if let Err(error) = self.jobs.submit_bake(source.geometry, settings, profile) {
            self.panel_request = None;
            self.set_panel_error(Some(error.clone()));
            return Err(error);
        }
        Ok(())
    }

    /// Starts a bounded worker load. The decoded document is committed on the
    /// editor thread by `poll_panel_job`.
    pub fn start_panel_load(&mut self, reference: &str) -> Result<(), String> {
        if self.jobs.is_running() {
            return Err("a navigation bake or load is already running".into());
        }
        let root = self
            .project_root
            .clone()
            .ok_or_else(|| "navigation persistence requires an open project".to_string())?;
        let reference = crate::navigation_panel::panel_reference(reference)?
            .ok_or_else(|| "navigation asset path is required".to_string())?;
        if stat_nav_asset(&root, &reference)?.is_none() {
            return Err(format!("Navigation asset '{reference}' was not found"));
        }
        self.panel_error = None;
        self.panel_preview = None;
        self.panel_reference = Some(reference.clone());
        self.panel_dry_run = false;
        self.panel_request = Some(PanelJobRequest {
            reference: Some(reference.clone()),
            write: false,
            overwrite: false,
            dry_run: false,
            rebuild: false,
        });
        if let Err(error) = self.jobs.submit_load(root, reference) {
            self.panel_request = None;
            self.set_panel_error(Some(error.clone()));
            return Err(error);
        }
        Ok(())
    }

    pub fn cancel_panel_job(&mut self) {
        self.jobs.cancel();
        self.panel_request = None;
    }

    /// Commits one finished worker result. Called once per frame; the only
    /// blocking work left on this thread is installing an already-decoded
    /// document or encoding an explicit save.
    pub fn poll_panel_job(&mut self) -> bool {
        let Some(NavigationJobFinished { outcome, .. }) = self.jobs.poll() else {
            return false;
        };
        let Some(request) = self.panel_request.take() else {
            return true;
        };
        match outcome {
            Ok(NavigationJobOutcome::Baked(data)) => {
                if request.dry_run {
                    self.panel_preview = Some(self.preview_from_data(&data));
                } else {
                    match self.runtime.install_baked_dataset(data) {
                        Ok(info) => {
                            self.last_bake = Some(info);
                            if request.write {
                                if let Some(reference) = request.reference.as_deref() {
                                    if let Err(error) =
                                        self.runtime.write_persisted(reference, request.overwrite)
                                    {
                                        self.set_panel_error(Some(error));
                                        return true;
                                    }
                                    self.last_bake = self.runtime.last_bake().cloned();
                                    self.panel_reference = Some(reference.to_string());
                                }
                            } else if request.rebuild {
                                self.runtime.invalidate_persisted();
                            }
                        }
                        Err(error) => {
                            self.set_panel_error(Some(error));
                            return true;
                        }
                    }
                }
            }
            Ok(NavigationJobOutcome::Loaded(read)) => {
                match self.runtime.install_loaded_asset(read) {
                    Ok(info) => {
                        self.panel_reference = info.asset_path.clone();
                        self.last_bake = Some(info);
                    }
                    Err(error) => {
                        self.set_panel_error(Some(error));
                        return true;
                    }
                }
            }
            Err(error) => {
                self.set_panel_error(Some(error));
            }
        }
        true
    }

    fn preview_from_data(&self, data: &NavDataSet) -> NavigationPanelPreview {
        let document =
            NavProjectDocument::new(data.clone(), self.runtime.traffic().graph().clone());
        NavigationPanelPreview {
            tiles: document.tiles(),
            polygons: document.polygons(),
            lanes: document.traffic.lane_count(),
            signals: document.traffic.signal_count(),
            crossings: document.traffic.crossing_count(),
            hash: document.content_hash().unwrap_or_default(),
            warnings: document.data.warnings.iter().take(16).cloned().collect(),
        }
    }

    fn traffic_view(&self) -> NavigationTrafficView {
        let graph = self.runtime.traffic().graph();
        let lanes = graph
            .lanes()
            .take(MAX_NAVIGATION_PANEL_ROWS)
            .map(|lane| NavigationLaneRow {
                id: lane.id.0,
                width: lane.width,
                speed_limit: lane.speed_limit,
                points: lane.points.len(),
                length: lane.length(),
            })
            .collect();
        let signals = graph
            .signals()
            .take(MAX_NAVIGATION_PANEL_ROWS)
            .map(|signal| NavigationSignalRow {
                id: signal.id.0,
                phases: signal.phases.len(),
                phase_name: signal
                    .current_phase()
                    .map(|phase| phase.name.clone())
                    .unwrap_or_default(),
                phase_remaining: signal.phase_remaining(),
            })
            .collect();
        let crossings = graph
            .crossings()
            .take(MAX_NAVIGATION_PANEL_ROWS)
            .map(|crossing| NavigationCrossingRow {
                id: crossing.id.0,
                position: [crossing.position.x, crossing.position.z],
                width: crossing.width,
                length: crossing.length,
                signal: crossing.signal.map(|signal| signal.0),
            })
            .collect();
        NavigationTrafficView {
            lanes,
            signals,
            crossings,
            lane_total: graph.lane_count(),
            signal_total: graph.signal_count(),
            crossing_total: graph.crossing_count(),
        }
    }

    /// Read-only projection consumed by the retained panel.
    pub fn panel_view(&self) -> NavigationRuntimeView {
        self.panel_view_impl(None)
    }

    /// Same projection with scene paths resolved for bound crowd agents.
    pub fn panel_view_with_scene(
        &self,
        scene: &raf_core::scene::SceneGraph,
    ) -> NavigationRuntimeView {
        self.panel_view_impl(Some(scene))
    }

    fn panel_view_impl(
        &self,
        scene: Option<&raf_core::scene::SceneGraph>,
    ) -> NavigationRuntimeView {
        let snapshot = self.runtime.snapshot();
        let job = self.jobs.snapshot();
        let preview = self.panel_preview.as_ref();
        let hash = preview
            .map(|preview| preview.hash.clone())
            .or_else(|| self.last_bake.as_ref().map(|bake| bake.hash.clone()))
            .or_else(|| snapshot.asset_hash.clone())
            .unwrap_or_default();
        let warnings = preview
            .map(|preview| preview.warnings.clone())
            .or_else(|| self.last_bake.as_ref().map(|bake| bake.warnings.clone()))
            .unwrap_or_default();
        let reference = self
            .panel_reference
            .clone()
            .or_else(|| snapshot.asset_path.clone())
            .or_else(|| self.runtime.persisted_asset().map(str::to_string));
        let (bound_agents, bound_agent_total) = self.bound_agent_rows(scene);
        NavigationRuntimeView {
            project_open: self.project_root.is_some(),
            status: job.status,
            phase: job.phase,
            progress: job.progress,
            tiles_done: job.tiles_done,
            tile_count: job.tile_count,
            polygons_in_progress: job.polygons,
            elapsed_ms: job.elapsed_ms,
            reference,
            dry_run: self.panel_dry_run,
            baked: snapshot.baked,
            tiles: preview.map_or(snapshot.tiles, |preview| preview.tiles),
            polygons: preview.map_or(snapshot.polygons, |preview| preview.polygons),
            lanes: preview.map_or(snapshot.traffic_lanes, |preview| preview.lanes),
            signals: preview.map_or(snapshot.traffic_signals, |preview| preview.signals),
            crossings: preview.map_or(snapshot.traffic_crossings, |preview| preview.crossings),
            hash,
            warnings,
            error: self.panel_error.clone().or(job.error),
            debug: self.debug,
            traffic: self.traffic_view(),
            bound_agents,
            bound_agent_total,
        }
    }

    /// Bound crowd agents for the panel, capped at the retained row budget.
    /// Target/speed are quantized so continuous motion does not mark the
    /// retained surface dirty on every sync; entity labels prefer the scene
    /// path and fall back to the stable uuid.
    fn bound_agent_rows(
        &self,
        scene: Option<&raf_core::scene::SceneGraph>,
    ) -> (Vec<NavigationBoundAgentRow>, usize) {
        let bound = self.runtime.crowd_bound_agents();
        let total = bound.len();
        let rows = bound
            .iter()
            .take(MAX_NAVIGATION_PANEL_ROWS)
            .map(|bound| {
                let entity = scene
                    .and_then(|scene| {
                        scene
                            .iter()
                            .find_map(|(id, node)| (node.uuid == bound.entity).then_some(id))
                            .and_then(|id| scene.node_path(id))
                    })
                    .unwrap_or_else(|| bound.entity.to_string());
                NavigationBoundAgentRow {
                    agent: bound.agent,
                    entity,
                    state: bound.state.clone(),
                    target: bound.target.map(|target| {
                        [
                            quantize_panel_value(target.x),
                            quantize_panel_value(target.z),
                        ]
                    }),
                    speed: quantize_panel_value(bound.speed),
                }
            })
            .collect();
        (rows, total)
    }

    /// Builds the transient overlay stream. Returned lines are already bounded
    /// by `MAX_NAV_DEBUG_SEGMENTS` and split into static geometry and agents.
    pub fn overlay_lines(&self) -> (Vec<BasicLine>, Vec<BasicLine>) {
        if !self.debug.enabled || !self.debug.any_layer() {
            return (Vec::new(), Vec::new());
        }
        let snapshot = self.runtime.debug_snapshot();
        let mut static_lines = Vec::new();
        let mut agent_lines = Vec::new();
        let toc = self.runtime.tile_size();

        if self.debug.tiles {
            let mut budget = MAX_NAV_TILE_SEGMENTS;
            for navmesh in &snapshot.navmeshes {
                let tile_y = navmesh
                    .bounds
                    .min
                    .y
                    .is_finite()
                    .then_some(navmesh.bounds.min.y)
                    .filter(|value| value.abs() < 100_000.0)
                    .map(|value| value + 0.02)
                    .unwrap_or(0.02);
                for tile in &navmesh.tiles {
                    if budget < 4 {
                        break;
                    }
                    let color = tile_color(tile.state);
                    let min_x = tile.coord.x as f32 * toc;
                    let min_z = tile.coord.z as f32 * toc;
                    let corners = [
                        Vec3::new(min_x, tile_y, min_z),
                        Vec3::new(min_x + toc, tile_y, min_z),
                        Vec3::new(min_x + toc, tile_y, min_z + toc),
                        Vec3::new(min_x, tile_y, min_z + toc),
                    ];
                    for index in 0..4 {
                        push_line(
                            &mut static_lines,
                            corners[index],
                            corners[(index + 1) % 4],
                            color,
                            0.75,
                        );
                        budget -= 1;
                    }
                }
            }
        }

        if self.debug.navmesh {
            let mut budget = MAX_NAV_POLYGON_SEGMENTS;
            'polygons: for navmesh in &snapshot.navmeshes {
                for polygon in &navmesh.polygons {
                    if polygon.vertices.len() < 2 || budget < polygon.vertices.len() {
                        continue;
                    }
                    for index in 0..polygon.vertices.len() {
                        let start = polygon.vertices[index];
                        let end = polygon.vertices[(index + 1) % polygon.vertices.len()];
                        if !push_line(&mut static_lines, start, end, NAVMESH_COLOR, 1.0) {
                            break 'polygons;
                        }
                        budget -= 1;
                    }
                }
            }
        }

        if self.debug.paths {
            let mut budget = MAX_NAV_PATH_SEGMENTS;
            for path in &snapshot.paths {
                if path.points.len() < 2 {
                    continue;
                }
                for pair in path.points.windows(2) {
                    if budget == 0 {
                        break;
                    }
                    if !push_line(&mut static_lines, pair[0], pair[1], PATH_COLOR, 1.6) {
                        break;
                    }
                    budget -= 1;
                }
            }
        }

        if self.debug.traffic {
            let graph = self.runtime.traffic().graph();
            let mut budget = MAX_NAV_TRAFFIC_SEGMENTS;
            'lanes: for lane in graph.lanes() {
                for pair in lane.points.windows(2) {
                    if budget == 0 {
                        break 'lanes;
                    }
                    if !push_line(&mut static_lines, pair[0], pair[1], LANE_COLOR, 1.1) {
                        break 'lanes;
                    }
                    budget -= 1;
                }
                for connection in &lane.connections {
                    if budget == 0 {
                        break 'lanes;
                    }
                    let (start, end) = lane.segment_at(connection.stop_line);
                    let direction = (end - start).normalize_or_zero();
                    if direction.length_squared() <= 1.0e-6 {
                        continue;
                    }
                    let side =
                        Vec3::new(-direction.z, 0.0, direction.x) * (lane.width * 0.5).max(0.25);
                    let position = lane.position_at(connection.stop_line);
                    if !push_line(
                        &mut static_lines,
                        position - side,
                        position + side,
                        LANE_CONNECTION_COLOR,
                        1.0,
                    ) {
                        break 'lanes;
                    }
                    budget -= 1;
                }
            }
            for crossing in graph.crossings() {
                if budget < 4 {
                    break;
                }
                let half_width = (crossing.width * 0.5).max(0.1);
                let half_length = (crossing.length * 0.5).max(0.1);
                let center = crossing.position + Vec3::Y * 0.03;
                let corners = [
                    center - Vec3::X * half_width - Vec3::Z * half_length,
                    center + Vec3::X * half_width - Vec3::Z * half_length,
                    center + Vec3::X * half_width + Vec3::Z * half_length,
                    center - Vec3::X * half_width + Vec3::Z * half_length,
                ];
                for index in 0..4 {
                    if !push_line(
                        &mut static_lines,
                        corners[index],
                        corners[(index + 1) % 4],
                        CROSSING_COLOR,
                        1.0,
                    ) {
                        break;
                    }
                    budget -= 1;
                }
            }
        }

        if self.debug.signals {
            let graph = self.runtime.traffic().graph();
            let mut budget = MAX_NAV_SIGNAL_SEGMENTS;
            'signals: for signal in graph.signals() {
                if budget < 2 {
                    break;
                }
                let position = graph
                    .crossings()
                    .find(|crossing| crossing.signal == Some(signal.id))
                    .map(|crossing| crossing.position)
                    .or_else(|| {
                        graph
                            .intersections()
                            .find(|intersection| intersection.signal == Some(signal.id))
                            .map(|intersection| intersection.center)
                    });
                let Some(position) = position else {
                    continue;
                };
                let color = match signal.current_phase().map(|phase| phase.kind) {
                    Some(SignalPhaseKind::VehicleGreen) => SIGNAL_GREEN_COLOR,
                    Some(SignalPhaseKind::VehicleYellow) => SIGNAL_YELLOW_COLOR,
                    Some(SignalPhaseKind::PedestrianGreen) => SIGNAL_PEDESTRIAN_COLOR,
                    _ => SIGNAL_RED_COLOR,
                };
                let center = position + Vec3::Y * 0.12;
                for axis in [Vec3::X, Vec3::Z] {
                    if !push_line(
                        &mut static_lines,
                        center - axis * 0.45,
                        center + axis * 0.45,
                        color,
                        2.0,
                    ) {
                        break 'signals;
                    }
                    budget -= 1;
                }
            }
        }

        if self.debug.agents {
            let mut budget = MAX_NAV_AGENT_SEGMENTS;
            for agent in &snapshot.agents {
                if budget < 8 {
                    break;
                }
                let center = agent.position + Vec3::Y * 0.05;
                let radius = agent.radius.max(0.1) * 0.7;
                for axis in [Vec3::X, Vec3::Z] {
                    push_line(
                        &mut agent_lines,
                        center - axis * radius,
                        center + axis * radius,
                        AGENT_COLOR,
                        2.0,
                    );
                    budget -= 1;
                }
                if agent.velocity.length_squared() > 1.0e-4 {
                    let end = center + agent.velocity * 0.35;
                    push_line(&mut agent_lines, center, end, AGENT_VELOCITY_COLOR, 1.6);
                    budget -= 1;
                }
                if let Some(target) = agent.target {
                    let target = Vec3::new(target.x, target.y + 0.05, target.z);
                    push_line(
                        &mut agent_lines,
                        target - Vec3::X * 0.25,
                        target + Vec3::X * 0.25,
                        AGENT_TARGET_COLOR,
                        1.8,
                    );
                    push_line(
                        &mut agent_lines,
                        target - Vec3::Z * 0.25,
                        target + Vec3::Z * 0.25,
                        AGENT_TARGET_COLOR,
                        1.8,
                    );
                    budget = budget.saturating_sub(2);
                }
            }
        }

        let total = static_lines.len() + agent_lines.len();
        if total > MAX_NAV_DEBUG_SEGMENTS {
            let keep_static = static_lines.len().min(MAX_NAV_DEBUG_SEGMENTS);
            static_lines.truncate(keep_static);
            let remaining = MAX_NAV_DEBUG_SEGMENTS - keep_static;
            agent_lines.truncate(remaining);
        }
        (static_lines, agent_lines)
    }
}

fn quantize_panel_value(value: f32) -> f32 {
    if value.is_finite() {
        (value * 10.0).round() / 10.0
    } else {
        0.0
    }
}

fn tile_color(state: TileState) -> [u8; 4] {
    match state {
        TileState::Loaded => TILE_LOADED_COLOR,
        TileState::Queued => TILE_QUEUED_COLOR,
        TileState::Loading => TILE_LOADING_COLOR,
        TileState::Unloading => TILE_UNLOADING_COLOR,
        TileState::Unloaded => [120, 120, 120, 80],
        TileState::Failed => TILE_FAILED_COLOR,
    }
}

fn push_line(
    lines: &mut Vec<BasicLine>,
    start: Vec3,
    end: Vec3,
    color: [u8; 4],
    width: f32,
) -> bool {
    if lines.len() >= MAX_NAV_DEBUG_SEGMENTS || !start.is_finite() || !end.is_finite() {
        return false;
    }
    lines.push(BasicLine {
        start,
        end,
        color,
        width,
        depth_bias: 0.0,
    });
    true
}

fn finite_arg(command: &ParsedCommand, name: &str) -> Result<Option<f32>, String> {
    let Some(raw) = command.arg(name) else {
        return Ok(None);
    };
    let value = raw
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("{name} must be a finite number"))?;
    Ok(Some(value))
}

fn flag_arg(command: &ParsedCommand, name: &str) -> Result<Option<bool>, String> {
    let Some(raw) = command.arg(name) else {
        return Ok(None);
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(Some(true)),
        "false" | "0" | "no" | "off" => Ok(Some(false)),
        _ => Err(format!("{name} must be true or false")),
    }
}

fn bake_info_json(
    info: &NavBakeInfo,
    report: Option<&NavAssetReport>,
    written: bool,
) -> serde_json::Value {
    serde_json::json!({
        "ok": true,
        "source": info.source.slug(),
        "hash": info.hash.as_str(),
        "asset_path": info.asset_path.as_deref(),
        "bytes": info.bytes,
        "profiles": info.profiles,
        "tiles": info.tiles,
        "polygons": info.polygons,
        "revision": info.revision,
        "warnings": &info.warnings,
        "written": written,
        "asset": report.map(|report| serde_json::json!({
            "reference": report.reference.as_str(),
            "path": report.path.display().to_string(),
            "bytes": report.bytes,
            "hash": report.hash.as_str(),
            "document_hash": report.document_hash.as_str(),
            "version": report.version,
            "tiles": report.tiles,
            "polygons": report.polygons,
            "revision": report.revision,
            "traffic_lanes": report.traffic_lanes,
            "traffic_signals": report.traffic_signals,
            "traffic_crossings": report.traffic_crossings,
            "overwritten": report.overwritten,
        })),
    })
}

fn bake_info_lines(info: &NavBakeInfo, prefix: &str) -> Vec<String> {
    let mut lines = vec![
        prefix.to_string(),
        format!("source: {}", info.source.slug()),
        format!(
            "{} profile(s), {} tile(s), {} polygon(s)",
            info.profiles, info.tiles, info.polygons
        ),
        format!("revision {}", info.revision),
    ];
    if !info.hash.is_empty() {
        lines.push(format!("hash {}", info.hash));
    }
    if !info.warnings.is_empty() {
        lines.push(format!("{} warning(s)", info.warnings.len()));
    }
    lines
}

/// Console/editor execution for the `navigation.*` family.
pub fn execute_editor_command(
    runtime: &mut NativeEditorRuntime,
    scene: &raf_core::scene::SceneGraph,
    command: &ParsedCommand,
) -> CommandOutput {
    match command.name.as_str() {
        "navigation.bake" => {
            let cell_size = match finite_arg(command, "cell_size") {
                Ok(value) => value.unwrap_or(0.4),
                Err(error) => return CommandOutput::error("Navigation bake", error),
            };
            let tile_size = match finite_arg(command, "tile_size") {
                Ok(value) => value.unwrap_or(16.0),
                Err(error) => return CommandOutput::error("Navigation bake", error),
            };
            if !(0.05..=4.0).contains(&cell_size) {
                return CommandOutput::error(
                    "Navigation bake",
                    "cell_size must be between 0.05 and 4.0 metres",
                );
            }
            if !(0.5..=256.0).contains(&tile_size) {
                return CommandOutput::error(
                    "Navigation bake",
                    "tile_size must be between 0.5 and 256.0 metres",
                );
            }
            if tile_size < cell_size {
                return CommandOutput::error(
                    "Navigation bake",
                    "tile_size must be at least the cell size",
                );
            }
            let write = match flag_arg(command, "write") {
                Ok(value) => value.unwrap_or(false),
                Err(error) => return CommandOutput::error("Navigation bake", error),
            };
            let overwrite = match flag_arg(command, "overwrite") {
                Ok(value) => value.unwrap_or(false),
                Err(error) => return CommandOutput::error("Navigation bake", error),
            };
            let rebuild = match flag_arg(command, "rebuild") {
                Ok(Some(value)) => value,
                Ok(None) => match flag_arg(command, "invalidate") {
                    Ok(value) => value.unwrap_or(false),
                    Err(error) => return CommandOutput::error("Navigation bake", error),
                },
                Err(error) => return CommandOutput::error("Navigation bake", error),
            };
            let load = match flag_arg(command, "load") {
                Ok(value) => value.unwrap_or(true),
                Err(error) => return CommandOutput::error("Navigation bake", error),
            };
            let dry_run = match flag_arg(command, "dry_run") {
                Ok(value) => value.unwrap_or(false),
                Err(error) => return CommandOutput::error("Navigation bake", error),
            };
            let reference = command
                .arg("path")
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            let reference = match reference {
                Some(reference) => match normalize_nav_reference(&reference) {
                    Ok(reference) => Some(reference),
                    Err(error) => return CommandOutput::error("Navigation bake", error),
                },
                None => None,
            };
            if write && reference.is_none() {
                return CommandOutput::error(
                    "Navigation bake",
                    "path=navigation/<name>.rafnav is required when write=true",
                );
            }
            if reference.is_some() && runtime.navigation().project_root().is_none() {
                return CommandOutput::error(
                    "Navigation bake",
                    "Navigation persistence requires an open project",
                );
            }
            let settings = NavBakeSettings {
                cell_size,
                tile_size,
            };
            let source = scene_navigation_geometry(scene);
            if source.geometry.is_empty() {
                return CommandOutput::error(
                    "Navigation bake",
                    "navigation.bake found no walkable scene geometry",
                );
            }

            let existing = match (reference.as_deref(), runtime.navigation().project_root()) {
                (Some(reference), Some(root)) => match probe_nav_asset(root, reference) {
                    Ok(stamp) => stamp,
                    Err(error) => return CommandOutput::error("Navigation bake", error),
                },
                _ => None,
            };

            if dry_run {
                let mut json = serde_json::json!({
                    "ok": true,
                    "dry_run": true,
                    "path": reference.as_deref(),
                    "would_write": write && reference.is_some(),
                    "would_load": reference.is_some() && load && !write && !rebuild && existing.is_some(),
                });
                if reference.is_some() && load && !write && !rebuild && existing.is_some() {
                    if let Some(stamp) = existing.as_ref() {
                        json["asset_hash"] = serde_json::json!(stamp.hash.as_str());
                        json["asset_bytes"] = serde_json::json!(stamp.bytes);
                    }
                    if let (Some(root), Some(reference)) =
                        (runtime.navigation().project_root(), reference.as_deref())
                    {
                        if let Ok(read) = read_nav_asset(root, reference) {
                            json["profiles"] =
                                serde_json::json!(read.document.data.profile_count());
                            json["tiles"] = serde_json::json!(read.document.tiles());
                            json["polygons"] = serde_json::json!(read.document.polygons());
                            json["revision"] = serde_json::json!(read.document.revision());
                            json["hash"] = serde_json::json!(read.document_hash.as_str());
                            json["warnings"] = serde_json::json!(&read.document.data.warnings);
                        }
                    }
                } else {
                    let mut preview_settings =
                        runtime.navigation().runtime().settings().bake.clone();
                    preview_settings.cell_size = cell_size;
                    preview_settings.tile_size = tile_size;
                    let profile = runtime.navigation().runtime().settings().profile.clone();
                    let data = match raf_navigation::bake(
                        &preview_settings,
                        std::slice::from_ref(&profile),
                        &source.geometry,
                        &[],
                    ) {
                        Ok(data) => data,
                        Err(error) => {
                            return CommandOutput::error("Navigation bake", error.to_string())
                        }
                    };
                    let mut traffic = runtime.navigation().runtime().traffic().graph().clone();
                    traffic.ensure_next_ids();
                    let document = NavProjectDocument::new(data, traffic);
                    json["profiles"] = serde_json::json!(document.data.profile_count());
                    json["tiles"] = serde_json::json!(document.tiles());
                    json["polygons"] = serde_json::json!(document.polygons());
                    json["revision"] = serde_json::json!(document.revision());
                    json["hash"] = serde_json::json!(document.content_hash().unwrap_or_default());
                    json["warnings"] = serde_json::json!(document.data.warnings);
                }
                return CommandOutput::info(
                    "Navigation bake preview",
                    vec![
                        "Dry run: navigation state and project files were not changed.".to_string(),
                    ],
                    json,
                );
            }

            if rebuild {
                runtime
                    .navigation_mut()
                    .runtime_mut()
                    .invalidate_persisted();
            }

            if let Some(reference) = reference.as_deref() {
                if load && !write && !rebuild && existing.is_some() {
                    match runtime.navigation_mut().load_persisted(reference) {
                        Ok(info) => {
                            runtime.request_canvas_frame();
                            let json = bake_info_json(&info, None, false);
                            return CommandOutput::info(
                                "Navigation loaded",
                                bake_info_lines(&info, "Loaded persisted navigation asset"),
                                json,
                            );
                        }
                        Err(error) => return CommandOutput::error("Navigation load", error),
                    }
                }
                if write && existing.is_some() && !overwrite {
                    return CommandOutput::error(
                        "Navigation bake",
                        format!(
                            "Navigation asset '{reference}' already exists; pass overwrite=true to replace it"
                        ),
                    );
                }
            }

            let info = match runtime.navigation_mut().bake(scene, settings) {
                Ok(info) => info,
                Err(error) => return CommandOutput::error("Navigation bake", error),
            };
            let report = if write {
                let reference = reference.as_deref().unwrap_or_default();
                match runtime
                    .navigation_mut()
                    .write_persisted(reference, overwrite)
                {
                    Ok(report) => Some(report),
                    Err(error) => return CommandOutput::error("Navigation write", error),
                }
            } else {
                None
            };
            if rebuild && !write {
                // The persisted file is now stale relative to the scene. Keep
                // the session explicitly invalidated until the user writes it.
                runtime
                    .navigation_mut()
                    .runtime_mut()
                    .invalidate_persisted();
            }
            runtime.request_canvas_frame();
            let mut lines = bake_info_lines(
                &info,
                if report.is_some() {
                    "Baked and wrote navigation asset"
                } else {
                    "Baked navigation in memory"
                },
            );
            if let Some(report) = report.as_ref() {
                lines.push(format!(
                    "asset {} ({} bytes, {})",
                    report.reference, report.bytes, report.hash
                ));
            }
            CommandOutput::info(
                "Navigation bake",
                lines,
                bake_info_json(&info, report.as_ref(), report.is_some()),
            )
        }
        "navigation.info" => {
            let snapshot = runtime.navigation().runtime().snapshot();
            let persisted_asset = runtime
                .navigation()
                .runtime()
                .persisted_asset()
                .map(str::to_string);
            let bound_agents: Vec<serde_json::Value> = runtime
                .navigation()
                .runtime()
                .crowd_bound_agents()
                .iter()
                .map(|bound| {
                    serde_json::json!({
                        "agent": bound.agent,
                        "entity": bound.entity.to_string(),
                        "state": bound.state,
                        "target": bound.target.map(|target| [target.x, target.z]),
                        "speed": bound.speed,
                    })
                })
                .collect();
            let json = serde_json::json!({
                "ok": true,
                "baked": snapshot.baked,
                "revision": snapshot.revision,
                "profiles": snapshot.profiles,
                "tiles": snapshot.tiles,
                "polygons": snapshot.polygons,
                "crowd_agents": snapshot.crowd.agents,
                "bound_agents": bound_agents,
                "traffic_lanes": snapshot.traffic_lanes,
                "traffic_signals": snapshot.traffic_signals,
                "traffic_crossings": snapshot.traffic_crossings,
                "traffic_agents": snapshot.traffic_agents,
                "obstacles": snapshot.obstacles,
                "obstacle_version": snapshot.obstacle_version,
                "flow_fields": snapshot.flow_fields,
                "streaming_pending": snapshot.streaming_pending,
                "hpa_stale": snapshot.hpa_stale,
                "queue_pending": snapshot.queue.pending,
                "asset_loaded": snapshot.asset_loaded,
                "asset_path": snapshot.asset_path,
                "asset_hash": snapshot.asset_hash,
                "asset_cache_entries": snapshot.asset_cache_entries,
                "asset_cache_limit": MAX_NAV_ASSET_CACHE,
                "persisted_asset": persisted_asset,
            });
            let lines = vec![
                format!(
                    "baked={} revision={} profiles={} tiles={} polygons={}",
                    snapshot.baked,
                    snapshot.revision,
                    snapshot.profiles,
                    snapshot.tiles,
                    snapshot.polygons
                ),
                format!(
                    "crowd={} traffic_lanes={} traffic_signals={} traffic_crossings={} traffic_agents={} obstacles={} flow_fields={}",
                    snapshot.crowd.agents,
                    snapshot.traffic_lanes,
                    snapshot.traffic_signals,
                    snapshot.traffic_crossings,
                    snapshot.traffic_agents,
                    snapshot.obstacles,
                    snapshot.flow_fields
                ),
                format!(
                    "queue_pending={} streaming_pending={} hpa_stale={}",
                    snapshot.queue.pending, snapshot.streaming_pending, snapshot.hpa_stale
                ),
                format!(
                    "asset_loaded={} asset_path={} asset_hash={} cache={}/{}",
                    snapshot.asset_loaded,
                    snapshot.asset_path.as_deref().unwrap_or("-"),
                    snapshot.asset_hash.as_deref().unwrap_or("-"),
                    snapshot.asset_cache_entries,
                    MAX_NAV_ASSET_CACHE
                ),
            ];
            CommandOutput::info("Navigation", lines, json)
        }
        "navigation.debug" => {
            let mut flags = runtime.navigation().debug_flags();
            let action = command.arg("action").map(str::to_ascii_lowercase);
            if matches!(
                command
                    .first_positional()
                    .map(str::to_ascii_lowercase)
                    .as_deref(),
                Some("on")
            ) || matches!(action.as_deref(), Some("on"))
            {
                flags.enabled = true;
            } else if matches!(
                command
                    .first_positional()
                    .map(str::to_ascii_lowercase)
                    .as_deref(),
                Some("off") | Some("clear")
            ) || matches!(action.as_deref(), Some("off") | Some("clear"))
            {
                flags.enabled = false;
            } else if let Some(flag) = command.arg("flag") {
                let name = flag.to_ascii_lowercase();
                if !matches!(
                    name.as_str(),
                    "enabled"
                        | "on"
                        | "navmesh"
                        | "paths"
                        | "agents"
                        | "traffic"
                        | "signals"
                        | "tiles"
                ) {
                    return CommandOutput::error(
                        "Navigation debug",
                        format!("unknown navigation debug flag '{name}'"),
                    );
                }
                let next = match name.as_str() {
                    "enabled" | "on" => !flags.enabled,
                    "navmesh" => !flags.navmesh,
                    "paths" => !flags.paths,
                    "agents" => !flags.agents,
                    "traffic" => !flags.traffic,
                    "signals" => !flags.signals,
                    "tiles" => !flags.tiles,
                    _ => false,
                };
                flags.set(&name, next);
                flags.enabled = true;
            } else if command.args.is_empty() && command.positional.is_empty() {
                flags.toggle();
            } else {
                let mut recognized = false;
                for name in ["navmesh", "paths", "agents", "traffic", "signals", "tiles"] {
                    match flag_arg(command, name) {
                        Ok(Some(value)) => {
                            flags.set(name, value);
                            recognized = true;
                        }
                        Ok(None) => {}
                        Err(error) => return CommandOutput::error("Navigation debug", error),
                    }
                }
                match flag_arg(command, "enabled") {
                    Ok(Some(value)) => {
                        flags.enabled = value;
                        recognized = true;
                    }
                    Ok(None) => {}
                    Err(error) => return CommandOutput::error("Navigation debug", error),
                }
                if !recognized {
                    return CommandOutput::error(
                        "Navigation debug",
                        "Use /navigation.debug, on, off, or flags such as navmesh=true",
                    );
                }
            }
            *runtime.navigation_mut().debug_flags_mut() = flags;
            runtime.request_canvas_frame();
            let json = serde_json::json!({
                "ok": true,
                "enabled": flags.enabled,
                "navmesh": flags.navmesh,
                "paths": flags.paths,
                "agents": flags.agents,
                "traffic": flags.traffic,
                "signals": flags.signals,
                "tiles": flags.tiles,
            });
            let lines = vec![format!(
                "enabled={} navmesh={} paths={} agents={} traffic={} signals={} tiles={}",
                flags.enabled,
                flags.navmesh,
                flags.paths,
                flags.agents,
                flags.traffic,
                flags.signals,
                flags.tiles
            )];
            CommandOutput::info("Navigation debug", lines, json)
        }
        _ => CommandOutput::error(
            "Navigation",
            format!("Unknown navigation command '{}'.", command.name),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raf_core::scene::{Primitive, SceneGraph};

    #[test]
    fn overlay_never_exceeds_the_segment_budget() {
        let mut scene = SceneGraph::new();
        let floor = scene.add_root_with_primitive("Floor", Primitive::Plane);
        scene.get_mut(floor).unwrap().scale = Vec3::new(24.0, 1.0, 24.0);
        let mut navigation = EditorNavigation::default();
        navigation
            .bake(
                &scene,
                NavBakeSettings {
                    cell_size: 0.5,
                    tile_size: 2.0,
                },
            )
            .unwrap();
        navigation.debug_flags_mut().enabled = true;
        let (static_lines, agent_lines) = navigation.overlay_lines();
        assert!(static_lines.len() + agent_lines.len() <= MAX_NAV_DEBUG_SEGMENTS);
        assert!(!static_lines.is_empty());
    }

    #[test]
    fn debug_line_budget_is_hard() {
        let mut lines = Vec::new();
        for _ in 0..MAX_NAV_DEBUG_SEGMENTS + 64 {
            let _ = push_line(&mut lines, Vec3::ZERO, Vec3::X, NAVMESH_COLOR, 1.0);
        }
        assert_eq!(lines.len(), MAX_NAV_DEBUG_SEGMENTS);
    }

    #[test]
    fn bake_command_writes_and_reloads_a_persisted_asset() {
        let root =
            std::env::temp_dir().join(format!("rafnav-editor-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("assets/navigation")).unwrap();
        let mut scene = SceneGraph::new();
        let floor = scene.add_root_with_primitive("Floor", Primitive::Plane);
        scene.get_mut(floor).unwrap().scale = Vec3::new(24.0, 1.0, 24.0);

        let mut runtime =
            NativeEditorRuntime::new(crate::editor_layout::EditorLayoutRequest::game([
                1280.0, 720.0,
            ]));
        runtime
            .navigation_mut()
            .set_project_root(Some(root.as_path()));
        let mut command = crate::commands::parser::ParsedCommand {
            raw: "/navigation.bake".into(),
            name: "navigation.bake".into(),
            args: [
                ("path".to_string(), "navigation/main.rafnav".to_string()),
                ("write".to_string(), "true".to_string()),
                ("overwrite".to_string(), "true".to_string()),
                ("cell_size".to_string(), "0.5".to_string()),
                ("tile_size".to_string(), "4.0".to_string()),
            ]
            .into_iter()
            .collect(),
            positional: Vec::new(),
            structured_args: None,
        };
        let mut preview = command.clone();
        preview.args.insert("dry_run".into(), "true".into());
        let preview_output = execute_editor_command(&mut runtime, &scene, &preview);
        assert_eq!(
            preview_output.level,
            crate::commands::output::CommandLevel::Info
        );
        assert_eq!(preview_output.json["dry_run"], true);
        assert!(!root.join("assets/navigation/main.rafnav").exists());

        let output = execute_editor_command(&mut runtime, &scene, &command);
        assert_eq!(output.level, crate::commands::output::CommandLevel::Info);
        assert_eq!(output.json["written"], true, "{}", output.lines.join("\n"));
        let tiles = output.json["tiles"].as_u64().unwrap();
        assert!(tiles > 0);

        // A fresh runtime simulates an editor restart. Loading must not rebuild.
        let mut restarted =
            NativeEditorRuntime::new(crate::editor_layout::EditorLayoutRequest::game([
                1280.0, 720.0,
            ]));
        restarted
            .navigation_mut()
            .set_project_root(Some(root.as_path()));
        command.args.insert("write".into(), "false".into());
        command.args.remove("overwrite");
        let loaded = execute_editor_command(&mut restarted, &scene, &command);
        assert_eq!(loaded.level, crate::commands::output::CommandLevel::Info);
        assert_eq!(loaded.json["source"], "persisted");
        assert_eq!(loaded.json["tiles"], tiles);
        assert_eq!(
            restarted.navigation().runtime().snapshot().asset_loaded,
            true
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn debug_flags_are_transient_and_parse_known_names() {
        let mut flags = NavigationDebugFlags::default();
        assert!(!flags.enabled);
        flags.toggle();
        assert!(flags.enabled);
        assert!(flags.set("paths", false));
        assert!(!flags.paths);
        assert!(!flags.set("unknown", true));
    }

    #[test]
    fn overlay_renders_traffic_layers_within_the_segment_budget() {
        let mut navigation = EditorNavigation::default();
        let lane = navigation
            .runtime_mut()
            .traffic_mut()
            .graph_mut()
            .try_add_lane(
                vec![Vec3::new(-6.0, 0.0, 0.0), Vec3::new(6.0, 0.0, 0.0)],
                3.5,
                12.0,
            )
            .unwrap();
        let crossing = navigation
            .runtime_mut()
            .traffic_mut()
            .graph_mut()
            .try_add_crossing(Vec3::new(2.0, 0.0, 0.0), 3.0, 6.0, None)
            .unwrap();
        navigation
            .runtime_mut()
            .traffic_mut()
            .graph_mut()
            .try_add_signal(vec![raf_navigation::SignalPhase::green(
                "green",
                8.0,
                vec![lane],
            )])
            .unwrap();
        navigation
            .runtime_mut()
            .traffic_mut()
            .graph_mut()
            .try_set_crossing_signal(crossing, Some(raf_navigation::SignalId(1)))
            .unwrap();
        {
            let flags = navigation.debug_flags_mut();
            flags.enabled = true;
            flags.traffic = true;
            flags.signals = true;
        }
        let (static_lines, agent_lines) = navigation.overlay_lines();
        assert!(!static_lines.is_empty());
        assert!(static_lines.len() + agent_lines.len() <= MAX_NAV_DEBUG_SEGMENTS);
    }
}
