//! Renderer-neutral debug snapshots.
//!
//! Hosts can serialize these values, draw them with any backend, or expose them
//! through commands. No color, GPU or UI type appears here.

use std::collections::BTreeMap;

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::config::{NavBounds, NavProfileId, PolyFlags, PolyRef, TileCoord};
use crate::crowd::CrowdAgentSnapshot;
use crate::flow::FlowField;
use crate::navmesh::NavMesh;
use crate::path::{NavPath, PathPointKind, PathStatus};
use crate::request::RequestMetrics;
use crate::streaming::{TileState, TileStatus};
use crate::traffic::TrafficSim;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DebugSnapshotOptions {
    pub max_polygons_per_mesh: usize,
    pub include_tiles: bool,
    pub include_paths: bool,
}

impl Default for DebugSnapshotOptions {
    fn default() -> Self {
        Self {
            max_polygons_per_mesh: 4096,
            include_tiles: true,
            include_paths: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DebugPolygon {
    pub reference: PolyRef,
    pub vertices: Vec<Vec3>,
    pub center: Vec3,
    pub area_id: u32,
    pub layer: u8,
    pub flags: PolyFlags,
    pub cost_multiplier: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DebugTile {
    pub coord: TileCoord,
    pub state: TileState,
    pub polygon_count: usize,
    pub cells_x: u16,
    pub cells_z: u16,
    pub blocked_cells: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DebugNavMesh {
    pub profile: NavProfileId,
    pub name: String,
    pub revision: u64,
    pub bounds: NavBounds,
    pub tile_count: usize,
    pub polygon_count: usize,
    pub portal_count: usize,
    pub offmesh_count: usize,
    pub tiles: Vec<DebugTile>,
    pub polygons: Vec<DebugPolygon>,
}

impl DebugNavMesh {
    pub fn from_nav(nav: &NavMesh, options: &DebugSnapshotOptions) -> Self {
        Self::from_nav_with_states(nav, &BTreeMap::new(), options)
    }

    pub fn from_nav_with_states(
        nav: &NavMesh,
        states: &BTreeMap<TileCoord, TileState>,
        options: &DebugSnapshotOptions,
    ) -> Self {
        let mut polygons = Vec::new();
        let mut tiles = Vec::new();
        for (coord, tile) in &nav.tiles {
            if options.include_tiles {
                tiles.push(DebugTile {
                    coord: *coord,
                    state: states.get(coord).copied().unwrap_or(TileState::Loaded),
                    polygon_count: tile.polys.len(),
                    cells_x: tile.cells_x,
                    cells_z: tile.cells_z,
                    blocked_cells: tile.cells.iter().filter(|cell| cell.any_blocked()).count(),
                });
            }
            if polygons.len() < options.max_polygons_per_mesh {
                for (index, poly) in tile.polys.iter().enumerate() {
                    if polygons.len() >= options.max_polygons_per_mesh {
                        break;
                    }
                    polygons.push(DebugPolygon {
                        reference: PolyRef::new(*coord, index as u32),
                        vertices: poly.vertices.clone(),
                        center: poly.center,
                        area_id: poly.area_id,
                        layer: poly.layer,
                        flags: poly.flags,
                        cost_multiplier: poly.cost_multiplier,
                    });
                }
            }
        }
        Self {
            profile: nav.profile.id,
            name: nav.profile.name.clone(),
            revision: nav.revision,
            bounds: nav.bounds,
            tile_count: nav.tiles.len(),
            polygon_count: nav.debug_polygon_count(),
            portal_count: nav.portals.len(),
            offmesh_count: nav.offmesh_links.len(),
            tiles,
            polygons,
        }
    }

    pub fn from_statuses(
        nav: &NavMesh,
        statuses: &[TileStatus],
        options: &DebugSnapshotOptions,
    ) -> Self {
        let states: BTreeMap<TileCoord, TileState> = statuses
            .iter()
            .map(|status| (status.coord, status.state))
            .collect();
        Self::from_nav_with_states(nav, &states, options)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DebugPath {
    pub label: String,
    pub profile: NavProfileId,
    pub status: PathStatus,
    pub points: Vec<Vec3>,
    pub point_kinds: Vec<PathPointKind>,
    pub length: f32,
    pub expanded: u32,
    pub revision: u64,
}

impl DebugPath {
    pub fn from_path(label: impl Into<String>, path: &NavPath) -> Self {
        Self {
            label: label.into(),
            profile: path.profile,
            status: path.status,
            points: path.points.iter().map(|point| point.position).collect(),
            point_kinds: path.points.iter().map(|point| point.kind).collect(),
            length: path.length,
            expanded: path.expanded,
            revision: path.revision,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DebugAgent {
    pub id: u64,
    pub position: Vec3,
    pub velocity: Vec3,
    pub preferred_velocity: Vec3,
    pub target: Option<Vec3>,
    pub radius: f32,
    pub state: String,
}

impl DebugAgent {
    pub fn from_crowd(agent: &CrowdAgentSnapshot) -> Self {
        Self {
            id: agent.id.0,
            position: agent.position,
            velocity: agent.velocity,
            preferred_velocity: agent.preferred_velocity,
            target: agent.target,
            radius: agent.radius,
            state: format!("{:?}", agent.state),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PathQueueMetrics {
    pub enqueued: u64,
    pub completed: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub pending: usize,
    pub last_processed: usize,
    pub last_expansions: u32,
    pub average_wait_ticks: f32,
}

impl From<&RequestMetrics> for PathQueueMetrics {
    fn from(metrics: &RequestMetrics) -> Self {
        Self {
            enqueued: metrics.enqueued,
            completed: metrics.completed,
            failed: metrics.failed,
            cancelled: metrics.cancelled,
            pending: metrics.pending,
            last_processed: metrics.last_processed,
            last_expansions: metrics.last_expansions,
            average_wait_ticks: metrics.average_wait_ticks,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DebugFlowField {
    pub id: u64,
    pub profile: NavProfileId,
    pub goals: Vec<Vec3>,
    pub cells_x: u32,
    pub cells_z: u32,
    pub reachable_cells: usize,
    pub nav_revision: u64,
}

impl DebugFlowField {
    pub fn from_field(field: &FlowField) -> Self {
        Self {
            id: field.id.0,
            profile: field.profile,
            goals: field.goals.clone(),
            cells_x: field.cells_x,
            cells_z: field.cells_z,
            reachable_cells: field.reachable_cells(),
            nav_revision: field.nav_revision,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DebugTrafficAgent {
    pub id: u64,
    pub lane: u32,
    pub distance: f32,
    pub speed: f32,
    pub state: String,
    pub position: Vec3,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DebugSignal {
    pub id: u32,
    pub phase_index: usize,
    pub phase_name: String,
    pub phase_remaining: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DebugTraffic {
    pub lane_count: usize,
    pub intersection_count: usize,
    pub signals: Vec<DebugSignal>,
    pub agents: Vec<DebugTrafficAgent>,
    pub occupied_crossings: usize,
    pub occupied_parking: usize,
}

impl DebugTraffic {
    pub fn from_sim(sim: &TrafficSim) -> Self {
        let graph = sim.graph();
        let signals: Vec<DebugSignal> = graph
            .signals()
            .map(|signal| DebugSignal {
                id: signal.id.0,
                phase_index: signal.phase_index,
                phase_name: signal
                    .current_phase()
                    .map(|phase| phase.name.clone())
                    .unwrap_or_default(),
                phase_remaining: signal.phase_remaining(),
            })
            .collect();
        Self {
            lane_count: graph.lane_count(),
            intersection_count: graph.intersections().count(),
            signals,
            agents: sim
                .agents()
                .iter()
                .map(|agent| DebugTrafficAgent {
                    id: agent.id.0,
                    lane: agent.lane.0,
                    distance: agent.distance,
                    speed: agent.speed,
                    state: format!("{:?}", agent.state),
                    position: agent.position(graph),
                })
                .collect(),
            occupied_crossings: graph
                .crossings()
                .filter(|crossing| crossing.occupied > 0)
                .count(),
            occupied_parking: graph
                .parking_spots()
                .filter(|spot| spot.occupied_by.is_some())
                .count(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DebugSnapshot {
    pub navmeshes: Vec<DebugNavMesh>,
    pub paths: Vec<DebugPath>,
    pub agents: Vec<DebugAgent>,
    pub queue: PathQueueMetrics,
    pub flow_fields: Vec<DebugFlowField>,
    pub traffic: Option<DebugTraffic>,
    pub frame: u64,
}

impl DebugSnapshot {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_nav(mut self, nav: &NavMesh, options: &DebugSnapshotOptions) -> Self {
        self.navmeshes.push(DebugNavMesh::from_nav(nav, options));
        self
    }

    pub fn push_navmesh(&mut self, navmesh: DebugNavMesh) {
        self.navmeshes.push(navmesh);
    }

    pub fn push_path(&mut self, path: DebugPath) {
        self.paths.push(path);
    }

    pub fn push_agent(&mut self, agent: DebugAgent) {
        self.agents.push(agent);
    }

    pub fn push_flow_field(&mut self, field: DebugFlowField) {
        self.flow_fields.push(field);
    }

    pub fn set_queue(&mut self, metrics: &RequestMetrics) {
        self.queue = PathQueueMetrics::from(metrics);
    }

    pub fn set_traffic(&mut self, traffic: DebugTraffic) {
        self.traffic = Some(traffic);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bake::bake;
    use crate::config::{AgentProfile, BakeSettings};
    use crate::crowd::CrowdAgentDesc;
    use crate::mesh::NavSourceGeometry;

    #[test]
    fn snapshot_contains_navmesh_and_agents() {
        let settings = BakeSettings::new(0.5, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, 4.0, 4.0);
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        let nav = data.mesh(profile.id).unwrap();
        let options = DebugSnapshotOptions::default();
        let debug = DebugNavMesh::from_nav(nav, &options);
        assert_eq!(debug.tile_count, nav.tiles.len());
        assert!(debug.polygons.len() > 0);

        let mut crowd = crate::crowd::CrowdSim::new();
        let id = crowd
            .add_agent(CrowdAgentDesc::humanoid(Vec3::ZERO))
            .unwrap();
        let snapshot = crowd.snapshot_agent(id).unwrap();
        let agent = DebugAgent::from_crowd(&snapshot);
        assert_eq!(agent.id, 1);
        let mut debug_snapshot = DebugSnapshot::new().with_nav(nav, &options);
        debug_snapshot.push_agent(agent);
        assert_eq!(debug_snapshot.agents.len(), 1);
    }
}
