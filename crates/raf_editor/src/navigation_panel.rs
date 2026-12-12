//! Typed navigation panel actions and the read-only view consumed by the
//! retained RafUI surface.
//!
//! Bake and load only submit work to [`crate::navigation_job`]. Traffic
//! authoring edits the authored lane graph through the same validated
//! `LaneGraph` methods used by Rhai and commands; this module never bakes a
//! navmesh itself.

use glam::Vec3;
use raf_core::i18n::t;
use raf_navigation::{CrossingId, LaneGraph, LaneId, SignalId, SignalPhase};
use raf_runtime::navigation_asset::normalize_nav_reference;
use serde::Deserialize;

use crate::commands::output::CommandOutput;
use crate::native_editor_runtime::NativeEditorRuntime;
use crate::navigation::MAX_NAV_DEBUG_SEGMENTS;

/// Hard cap for one JSON authoring batch.
pub const MAX_TRAFFIC_OPERATIONS: usize = 64;
/// Hard cap for rows sent to the retained list. Larger graphs remain fully
/// authored; the panel simply reports the remaining count.
pub const MAX_NAVIGATION_PANEL_ROWS: usize = 64;

/// One lane row rendered by the Traffic section.
#[derive(Clone, Debug, PartialEq)]
pub struct NavigationLaneRow {
    pub id: u32,
    pub width: f32,
    pub speed_limit: f32,
    pub points: usize,
    pub length: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NavigationSignalRow {
    pub id: u32,
    pub phases: usize,
    pub phase_name: String,
    pub phase_remaining: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NavigationCrossingRow {
    pub id: u32,
    pub position: [f32; 2],
    pub width: f32,
    pub length: f32,
    pub signal: Option<u32>,
}

/// One bound crowd agent row rendered by the read-only agents section.
/// Values are quantized by the projection builder so a moving agent does
/// not dirty the retained panel every sync.
#[derive(Clone, Debug, PartialEq)]
pub struct NavigationBoundAgentRow {
    pub agent: u64,
    /// Scene path when the builder had a scene, stable uuid otherwise.
    pub entity: String,
    pub state: String,
    pub target: Option<[f32; 2]>,
    pub speed: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavigationTrafficView {
    pub lanes: Vec<NavigationLaneRow>,
    pub signals: Vec<NavigationSignalRow>,
    pub crossings: Vec<NavigationCrossingRow>,
    pub lane_total: usize,
    pub signal_total: usize,
    pub crossing_total: usize,
}

/// Everything the retained panel needs for one frame. Built by
/// `EditorNavigation::panel_view` on the editor thread.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavigationRuntimeView {
    pub project_open: bool,
    pub status: crate::navigation_job::NavigationJobStatus,
    pub phase: crate::navigation_job::NavigationJobPhase,
    pub progress: f32,
    pub tiles_done: usize,
    pub tile_count: usize,
    pub polygons_in_progress: usize,
    pub elapsed_ms: u64,
    pub reference: Option<String>,
    pub dry_run: bool,
    pub baked: bool,
    pub tiles: usize,
    pub polygons: usize,
    pub lanes: usize,
    pub signals: usize,
    pub crossings: usize,
    pub hash: String,
    pub warnings: Vec<String>,
    pub error: Option<String>,
    pub debug: crate::navigation::NavigationDebugFlags,
    pub traffic: NavigationTrafficView,
    pub bound_agents: Vec<NavigationBoundAgentRow>,
    pub bound_agent_total: usize,
}

impl NavigationRuntimeView {
    pub fn segment_budget(&self) -> usize {
        MAX_NAV_DEBUG_SEGMENTS
    }
}

/// Layer selected by one debug toggle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavigationDebugLayer {
    Overlay,
    Navmesh,
    Paths,
    Agents,
    Traffic,
    Signals,
    Tiles,
}

impl NavigationDebugLayer {
    pub const ALL: [Self; 7] = [
        Self::Overlay,
        Self::Navmesh,
        Self::Paths,
        Self::Agents,
        Self::Traffic,
        Self::Signals,
        Self::Tiles,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Overlay => "enabled",
            Self::Navmesh => "navmesh",
            Self::Paths => "paths",
            Self::Agents => "agents",
            Self::Traffic => "traffic",
            Self::Signals => "signals",
            Self::Tiles => "tiles",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|layer| layer.slug() == slug)
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Overlay => "navigation.debug.enabled",
            Self::Navmesh => "navigation.debug.navmesh",
            Self::Paths => "navigation.debug.paths",
            Self::Agents => "navigation.debug.agents",
            Self::Traffic => "navigation.debug.traffic",
            Self::Signals => "navigation.debug.signals",
            Self::Tiles => "navigation.debug.tiles",
        }
    }
}

/// One typed action emitted by the retained panel and applied on the editor
/// thread after input processing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavigationPanelAction {
    Bake {
        reference: String,
        dry_run: bool,
    },
    Load {
        reference: String,
    },
    Rebuild {
        reference: String,
        dry_run: bool,
    },
    Cancel,
    SetDebug {
        layer: NavigationDebugLayer,
        value: bool,
    },
    ApplyTraffic {
        json: String,
    },
    SaveTraffic {
        reference: String,
    },
}

/// JSON authoring operations accepted by the Traffic section.
#[derive(Debug, Deserialize)]
#[serde(tag = "op")]
enum TrafficOperation {
    #[serde(rename = "lane.create")]
    LaneCreate {
        points: Vec<[f32; 2]>,
        width: f32,
        speed_limit: f32,
    },
    #[serde(rename = "lane.update")]
    LaneUpdate {
        id: u32,
        #[serde(default)]
        points: Option<Vec<[f32; 2]>>,
        #[serde(default)]
        width: Option<f32>,
        #[serde(default)]
        speed_limit: Option<f32>,
    },
    #[serde(rename = "lane.connect")]
    LaneConnect {
        from: u32,
        to: u32,
        #[serde(default)]
        stop_line: f32,
    },
    #[serde(rename = "lane.remove")]
    LaneRemove { id: u32 },
    #[serde(rename = "signal.create")]
    SignalCreate {
        green_lanes: Vec<u32>,
        green: f32,
        yellow: f32,
        all_red: f32,
        #[serde(default)]
        pedestrian: f32,
        #[serde(default)]
        crossing: Option<u32>,
    },
    #[serde(rename = "signal.set_phase")]
    SignalSetPhase { id: u32, phase: usize },
    #[serde(rename = "signal.set_duration")]
    SignalSetDuration {
        id: u32,
        phase: usize,
        duration: f32,
    },
    #[serde(rename = "signal.remove")]
    SignalRemove { id: u32 },
    #[serde(rename = "crossing.create")]
    CrossingCreate {
        position: [f32; 2],
        width: f32,
        length: f32,
        #[serde(default)]
        signal: Option<u32>,
    },
    #[serde(rename = "crossing.set_signal")]
    CrossingSetSignal {
        id: u32,
        #[serde(default)]
        signal: Option<u32>,
    },
    #[serde(rename = "crossing.remove")]
    CrossingRemove { id: u32 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TrafficApplyReport {
    pub operations: usize,
    pub lanes: usize,
    pub signals: usize,
    pub crossings: usize,
}

fn lane_points(points: &[[f32; 2]]) -> Vec<Vec3> {
    points
        .iter()
        .map(|point| Vec3::new(point[0], 0.0, point[1]))
        .collect()
}

fn panel_error(runtime: &mut NativeEditorRuntime, error: impl Into<String>) -> CommandOutput {
    let error = error.into();
    runtime
        .navigation_mut()
        .set_panel_error(Some(error.clone()));
    CommandOutput::error(t("navigation.tab", runtime.ui_language), error)
}

/// Applies one panel action. Bake/load return immediately after scheduling the
/// bounded worker; traffic edits commit atomically to a cloned lane graph.
pub fn apply_panel_action(
    runtime: &mut NativeEditorRuntime,
    scene: &raf_core::scene::SceneGraph,
    action: NavigationPanelAction,
) -> CommandOutput {
    match action {
        NavigationPanelAction::Bake { reference, dry_run } => {
            let bake = runtime.navigation().runtime().settings().bake.clone();
            let settings = raf_script::navigation_api::NavBakeSettings {
                cell_size: bake.cell_size,
                tile_size: bake.tile_size,
            };
            match runtime
                .navigation_mut()
                .start_panel_bake(scene, settings, &reference, dry_run, false)
            {
                Ok(()) => CommandOutput::info(
                    t("navigation.tab", runtime.ui_language),
                    vec![t("navigation.bake.started", runtime.ui_language)],
                    serde_json::json!({
                        "ok": true,
                        "job": "bake",
                        "path": reference,
                        "dry_run": dry_run,
                    }),
                ),
                Err(error) => panel_error(runtime, error),
            }
        }
        NavigationPanelAction::Load { reference } => {
            match runtime.navigation_mut().start_panel_load(&reference) {
                Ok(()) => CommandOutput::info(
                    t("navigation.tab", runtime.ui_language),
                    vec![t("navigation.load.started", runtime.ui_language)],
                    serde_json::json!({
                        "ok": true,
                        "job": "load",
                        "path": reference,
                    }),
                ),
                Err(error) => panel_error(runtime, error),
            }
        }
        NavigationPanelAction::Rebuild { reference, dry_run } => {
            let bake = runtime.navigation().runtime().settings().bake.clone();
            let settings = raf_script::navigation_api::NavBakeSettings {
                cell_size: bake.cell_size,
                tile_size: bake.tile_size,
            };
            match runtime
                .navigation_mut()
                .start_panel_bake(scene, settings, &reference, dry_run, true)
            {
                Ok(()) => CommandOutput::info(
                    t("navigation.tab", runtime.ui_language),
                    vec![t("navigation.rebuild.started", runtime.ui_language)],
                    serde_json::json!({
                        "ok": true,
                        "job": "rebuild",
                        "path": reference,
                        "dry_run": dry_run,
                    }),
                ),
                Err(error) => panel_error(runtime, error),
            }
        }
        NavigationPanelAction::Cancel => {
            runtime.navigation_mut().cancel_panel_job();
            CommandOutput::info(
                t("navigation.tab", runtime.ui_language),
                vec![t("navigation.bake.cancelled", runtime.ui_language)],
                serde_json::json!({"ok": true, "job": "cancelled"}),
            )
        }
        NavigationPanelAction::SetDebug { layer, value } => {
            let mut flags = runtime.navigation().debug_flags();
            flags.set_layer(layer, value);
            if layer != NavigationDebugLayer::Overlay && value {
                flags.enabled = true;
            }
            *runtime.navigation_mut().debug_flags_mut() = flags;
            runtime.request_canvas_frame();
            CommandOutput::info(
                t("navigation.tab", runtime.ui_language),
                vec![format!("{}={}", layer.slug(), value)],
                serde_json::json!({
                    "ok": true,
                    "enabled": flags.enabled,
                    "navmesh": flags.navmesh,
                    "paths": flags.paths,
                    "agents": flags.agents,
                    "traffic": flags.traffic,
                    "signals": flags.signals,
                    "tiles": flags.tiles,
                }),
            )
        }
        NavigationPanelAction::ApplyTraffic { json } => {
            let mut graph = runtime.navigation().runtime().traffic().graph().clone();
            match apply_traffic_operations(&mut graph, &json, runtime.ui_language) {
                Ok(report) => {
                    *runtime
                        .navigation_mut()
                        .runtime_mut()
                        .traffic_mut()
                        .graph_mut() = graph;
                    runtime.navigation_mut().set_panel_error(None);
                    runtime.request_canvas_frame();
                    CommandOutput::info(
                        t("navigation.tab", runtime.ui_language),
                        vec![format!(
                            "{} lane(s), {} signal(s), {} crossing(s)",
                            report.lanes, report.signals, report.crossings
                        )],
                        serde_json::json!({
                            "ok": true,
                            "operations": report.operations,
                            "lanes": report.lanes,
                            "signals": report.signals,
                            "crossings": report.crossings,
                        }),
                    )
                }
                Err(error) => panel_error(runtime, error),
            }
        }
        NavigationPanelAction::SaveTraffic { reference } => {
            let language = runtime.ui_language;
            if !runtime.navigation().runtime().is_baked() {
                return panel_error(runtime, t("navigation.traffic.requires_bake", language));
            }
            let reference = reference.trim();
            let reference = if reference.is_empty() {
                runtime
                    .navigation()
                    .runtime()
                    .persisted_asset()
                    .map(str::to_string)
            } else {
                Some(reference.to_string())
            };
            let Some(reference) = reference else {
                return panel_error(runtime, t("navigation.error.path_required", language));
            };
            match runtime.navigation_mut().write_persisted(&reference, true) {
                Ok(report) => CommandOutput::info(
                    t("navigation.tab", runtime.ui_language),
                    vec![format!(
                        "{} ({} bytes, {} lanes, {} signals, {} crossings)",
                        report.reference,
                        report.bytes,
                        report.traffic_lanes,
                        report.traffic_signals,
                        report.traffic_crossings
                    )],
                    serde_json::json!({
                        "ok": true,
                        "path": report.reference,
                        "traffic_lanes": report.traffic_lanes,
                        "traffic_signals": report.traffic_signals,
                        "traffic_crossings": report.traffic_crossings,
                    }),
                ),
                Err(error) => panel_error(runtime, error),
            }
        }
    }
}

/// Parses and applies one JSON operation batch to an already cloned graph.
/// `graph.validate()` runs before returning so callers can swap the graph in
/// atomically and never expose a half-authored network.
pub fn apply_traffic_operations(
    graph: &mut LaneGraph,
    json: &str,
    language: raf_core::Language,
) -> Result<TrafficApplyReport, String> {
    let operations: Vec<TrafficOperation> = serde_json::from_str(json)
        .map_err(|error| format!("{}: {error}", t("navigation.error.traffic_json", language)))?;
    if operations.is_empty() {
        return Err(t("navigation.error.traffic_empty", language));
    }
    if operations.len() > MAX_TRAFFIC_OPERATIONS {
        return Err(format!(
            "traffic batch has {} operations; the limit is {}",
            operations.len(),
            MAX_TRAFFIC_OPERATIONS
        ));
    }
    for (index, operation) in operations.iter().enumerate() {
        apply_traffic_operation(graph, operation).map_err(|error| {
            format!(
                "{} {}: {error}",
                t("navigation.error.operation", language),
                index + 1
            )
        })?;
    }
    graph.validate().map_err(|error| error.to_string())?;
    Ok(TrafficApplyReport {
        operations: operations.len(),
        lanes: graph.lane_count(),
        signals: graph.signal_count(),
        crossings: graph.crossing_count(),
    })
}

fn apply_traffic_operation(
    graph: &mut LaneGraph,
    operation: &TrafficOperation,
) -> Result<(), String> {
    match operation {
        TrafficOperation::LaneCreate {
            points,
            width,
            speed_limit,
        } => graph
            .try_add_lane(lane_points(points), *width, *speed_limit)
            .map(|_| ())
            .map_err(|error| error.to_string()),
        TrafficOperation::LaneUpdate {
            id,
            points,
            width,
            speed_limit,
        } => {
            if points.is_none() && width.is_none() && speed_limit.is_none() {
                return Err(format!("lane.update {id} has no fields to change"));
            }
            let points = points.as_ref().map(|points| lane_points(points));
            let changed = graph
                .try_update_lane(LaneId(*id), points.as_deref(), *width, *speed_limit)
                .map_err(|error| error.to_string())?;
            if changed {
                Ok(())
            } else {
                Err(format!("lane {id} does not exist"))
            }
        }
        TrafficOperation::LaneConnect {
            from,
            to,
            stop_line,
        } => {
            let changed = graph
                .try_connect(LaneId(*from), LaneId(*to), None, *stop_line)
                .map_err(|error| error.to_string())?;
            if changed {
                Ok(())
            } else {
                Err(format!(
                    "lane connection {from} -> {to} is duplicated or references a missing lane"
                ))
            }
        }
        TrafficOperation::LaneRemove { id } => {
            let changed = graph
                .try_remove_lane(LaneId(*id))
                .map_err(|error| error.to_string())?;
            if changed {
                Ok(())
            } else {
                Err(format!("lane {id} does not exist"))
            }
        }
        TrafficOperation::SignalCreate {
            green_lanes,
            green,
            yellow,
            all_red,
            pedestrian,
            crossing,
        } => {
            if *pedestrian > 0.0 && crossing.is_none() {
                return Err("pedestrian phase requires a crossing id".into());
            }
            let lanes: Vec<LaneId> = green_lanes.iter().copied().map(LaneId).collect();
            let mut phases = vec![
                SignalPhase::green("green", *green, lanes.clone()),
                SignalPhase::yellow("yellow", *yellow, lanes),
                SignalPhase::all_red("all-red", *all_red),
            ];
            if *pedestrian > 0.0 {
                phases.push(SignalPhase::pedestrian(
                    "pedestrian",
                    *pedestrian,
                    CrossingId(crossing.unwrap_or_default()),
                ));
            }
            graph
                .try_add_signal(phases)
                .map(|_| ())
                .map_err(|error| error.to_string())
        }
        TrafficOperation::SignalSetPhase { id, phase } => {
            let changed = graph
                .try_set_signal_phase(SignalId(*id), *phase)
                .map_err(|error| error.to_string())?;
            if changed {
                Ok(())
            } else {
                Err(format!("signal {id} does not exist"))
            }
        }
        TrafficOperation::SignalSetDuration {
            id,
            phase,
            duration,
        } => {
            let changed = graph
                .try_set_signal_phase_duration(SignalId(*id), *phase, *duration)
                .map_err(|error| error.to_string())?;
            if changed {
                Ok(())
            } else {
                Err(format!("signal {id} does not exist"))
            }
        }
        TrafficOperation::SignalRemove { id } => {
            let changed = graph
                .try_remove_signal(SignalId(*id))
                .map_err(|error| error.to_string())?;
            if changed {
                Ok(())
            } else {
                Err(format!("signal {id} does not exist"))
            }
        }
        TrafficOperation::CrossingCreate {
            position,
            width,
            length,
            signal,
        } => graph
            .try_add_crossing(
                Vec3::new(position[0], 0.0, position[1]),
                *width,
                *length,
                signal.map(SignalId),
            )
            .map(|_| ())
            .map_err(|error| error.to_string()),
        TrafficOperation::CrossingSetSignal { id, signal } => {
            let changed = graph
                .try_set_crossing_signal(CrossingId(*id), signal.map(SignalId))
                .map_err(|error| error.to_string())?;
            if changed {
                Ok(())
            } else {
                Err(format!("crossing {id} does not exist"))
            }
        }
        TrafficOperation::CrossingRemove { id } => {
            let changed = graph
                .try_remove_crossing(CrossingId(*id))
                .map_err(|error| error.to_string())?;
            if changed {
                Ok(())
            } else {
                Err(format!("crossing {id} does not exist"))
            }
        }
    }
}

/// Resolves the path entry used by the panel. Empty means an in-memory bake.
pub fn panel_reference(reference: &str) -> Result<Option<String>, String> {
    let reference = reference.trim();
    if reference.is_empty() {
        Ok(None)
    } else {
        normalize_nav_reference(reference).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::output::CommandLevel;
    use crate::editor_layout::EditorLayoutRequest;
    use raf_core::scene::SceneGraph;

    fn runtime() -> NativeEditorRuntime {
        NativeEditorRuntime::new(EditorLayoutRequest::game([1280.0, 720.0]))
    }

    #[test]
    fn navigation_traffic_json_creates_updates_and_removes_a_lane() {
        let mut graph = LaneGraph::new();
        let report = apply_traffic_operations(
            &mut graph,
            r#"[{"op":"lane.create","points":[[0,0],[10,0]],"width":3.5,"speed_limit":12}]"#,
            raf_core::Language::English,
        )
        .unwrap();
        assert_eq!(report.lanes, 1);
        let lane = graph.lanes().next().unwrap().id;
        let report = apply_traffic_operations(
            &mut graph,
            r#"[{"op":"lane.update","id":1,"width":5.0,"speed_limit":15}]"#,
            raf_core::Language::English,
        )
        .unwrap();
        assert_eq!(report.lanes, 1);
        assert_eq!(graph.lane(lane).unwrap().width, 5.0);
        apply_traffic_operations(
            &mut graph,
            r#"[{"op":"lane.remove","id":1}]"#,
            raf_core::Language::English,
        )
        .unwrap();
        assert_eq!(graph.lane_count(), 0);
    }

    #[test]
    fn navigation_traffic_json_rejects_invalid_widths_and_keeps_the_graph() {
        let mut graph = LaneGraph::new();
        let error = apply_traffic_operations(
            &mut graph,
            r#"[{"op":"lane.create","points":[[0,0],[10,0]],"width":0.1,"speed_limit":12}]"#,
            raf_core::Language::English,
        )
        .unwrap_err();
        assert!(error.contains("width"), "{error}");
        assert_eq!(graph.lane_count(), 0);
    }

    #[test]
    fn navigation_traffic_signal_and_crossing_rows_are_authored() {
        let mut graph = LaneGraph::new();
        apply_traffic_operations(
            &mut graph,
            r#"[
                {"op":"lane.create","points":[[0,0],[10,0]],"width":3.5,"speed_limit":12},
                {"op":"crossing.create","position":[4,0],"width":3,"length":6},
                {"op":"signal.create","green_lanes":[1],"green":8,"yellow":2,"all_red":1,"pedestrian":6,"crossing":1}
            ]"#,
            raf_core::Language::English,
        )
        .unwrap();
        assert_eq!(graph.lane_count(), 1);
        assert_eq!(graph.crossing_count(), 1);
        assert_eq!(graph.signal_count(), 1);
        apply_traffic_operations(
            &mut graph,
            r#"[{"op":"crossing.remove","id":1}]"#,
            raf_core::Language::English,
        )
        .unwrap();
        assert_eq!(graph.crossing_count(), 0);
        assert_eq!(graph.signal_count(), 1);
    }

    #[test]
    fn navigation_panel_command_error_is_rendered_from_runtime_state() {
        let mut runtime = runtime();
        let output = apply_panel_action(
            &mut runtime,
            &SceneGraph::new(),
            NavigationPanelAction::Load {
                reference: "navigation/main.rafnav".into(),
            },
        );
        assert_eq!(output.level, CommandLevel::Error);
        assert!(runtime.navigation().panel_error().is_some());
        let view = runtime.navigation().panel_view();
        assert!(view.error.is_some());
        assert_eq!(
            view.status,
            crate::navigation_job::NavigationJobStatus::Error
        );
    }

    #[test]
    fn navigation_debug_toggle_updates_runtime_flags_and_enables_the_overlay() {
        let mut runtime = runtime();
        let output = apply_panel_action(
            &mut runtime,
            &SceneGraph::new(),
            NavigationPanelAction::SetDebug {
                layer: NavigationDebugLayer::Traffic,
                value: true,
            },
        );
        assert_eq!(output.level, CommandLevel::Info);
        let flags = runtime.navigation().debug_flags();
        assert!(flags.enabled);
        assert!(flags.traffic);
    }

    #[test]
    fn navigation_panel_view_lists_traffic_rows() {
        let mut runtime = runtime();
        apply_panel_action(
            &mut runtime,
            &SceneGraph::new(),
            NavigationPanelAction::ApplyTraffic {
                json: r#"[
                    {"op":"lane.create","points":[[0,0],[10,0]],"width":3.5,"speed_limit":12},
                    {"op":"crossing.create","position":[4,0],"width":3,"length":6}
                ]"#
                .into(),
            },
        );
        let view = runtime.navigation().panel_view();
        assert_eq!(view.traffic.lanes.len(), 1);
        assert_eq!(view.traffic.crossings.len(), 1);
        assert_eq!(view.traffic.lane_total, 1);
        assert_eq!(view.traffic.crossing_total, 1);
    }

    #[test]
    fn navigation_panel_reference_normalizes_project_relative_paths() {
        assert_eq!(panel_reference("").unwrap(), None);
        assert_eq!(
            panel_reference("assets/navigation/main.rafnav").unwrap(),
            Some("navigation/main.rafnav".into())
        );
        assert!(panel_reference("../escape.rafnav").is_err());
    }
}
