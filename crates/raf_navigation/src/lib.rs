//! # raf_navigation
//!
//! Deterministic, backend-neutral navigation core for AuraRafi.
//!
//! The crate owns navigation data and algorithms only. It performs no GPU work,
//! no file I/O, and does not depend on the renderer, editor, runtime or script
//! layer. Hosts feed triangle soup, drive fixed-step simulation and render the
//! debug data produced here.
//!
//! # Quick start
//!
//! ```
//! use raf_navigation::{
//!     bake, AgentProfile, BakeSettings, NavProfileId, NavSourceGeometry,
//! };
//! use glam::Vec3;
//!
//! let mut geometry = NavSourceGeometry::new();
//! geometry.add_ground_plane(Vec3::ZERO, 8.0, 8.0);
//! let profile = AgentProfile::humanoid(NavProfileId(0));
//! let data = bake(
//!     &BakeSettings::new(0.5, 4.0),
//!     &[profile.clone()],
//!     &geometry,
//!     &[],
//! )
//! .unwrap();
//! let nav = data.mesh(profile.id).unwrap();
//! let path = nav.find_path(Vec3::new(-6.0, 0.0, -6.0), Vec3::new(6.0, 0.0, 6.0));
//! assert!(path.is_complete());
//! ```
//!
//! See `README.md` next to this crate for bake limits, performance budgets and
//! the remaining runtime/editor wiring points.

#![forbid(unsafe_code)]

pub mod bake;
pub mod config;
pub mod crowd;
pub mod debug;
pub mod error;
pub mod flow;
pub mod funnel;
pub mod hpa;
pub mod math;
pub mod mesh;
pub mod navmesh;
pub mod obstacles;
pub mod offmesh;
pub mod path;
pub mod persist;
pub mod request;
pub mod steering;
pub mod streaming;
pub mod traffic;

pub use bake::{bake, bake_tile, bake_with_progress, BakePhase, BakeProgress, NavDataSet};
pub use config::{
    AgentProfile, BakeSettings, BorderGate, NavBounds, NavProfileId, PolyFlags, PolyRef, TileCoord,
    TileSide, MAX_SURFACE_LAYERS,
};
pub use crowd::{
    CrowdAgentDesc, CrowdAgentId, CrowdAgentSnapshot, CrowdAgentState, CrowdSim, CrowdStats,
};
pub use debug::{
    DebugAgent, DebugFlowField, DebugNavMesh, DebugPath, DebugPolygon, DebugSignal, DebugSnapshot,
    DebugSnapshotOptions, DebugTile, DebugTraffic, DebugTrafficAgent, PathQueueMetrics,
};
pub use error::{NavError, NavResult};
pub use flow::{FlowField, FlowFieldId, FlowFieldOptions, FlowFieldSet};
pub use funnel::{funnel, FunnelOptions, FunnelPortal};
pub use hpa::{
    find_path_hierarchical, path_hierarchical, HpaEdge, HpaGraph, HpaNode, HpaStats,
    MAX_HPA_NODES_PER_TILE,
};
pub use mesh::{NavSourceGeometry, NavTriangle};
pub use navmesh::{
    CellLayer, NavMesh, NavPoint, NavPoly, NavTile, Portal, PortalKind, TileCell, TilePortal,
};
pub use obstacles::{NavObstacle, ObstacleId, ObstacleImpact, ObstacleSet, ObstacleShape};
pub use offmesh::{NavOffMeshLink, OffMeshLinkId, OffMeshLinkKind, OffMeshLinkSpec};
pub use path::{
    find_path, smooth_path, NavPath, PathFailure, PathOptions, PathPoint, PathPointKind,
    PathRequest, PathSmoothingOptions, PathStatus,
};
pub use persist::{
    checksum_label, decode_document, encode_document, fnv1a64, NavProjectDocument,
    MAX_NAV_DOCUMENT_BYTES, MAX_NAV_DOCUMENT_POLYGONS, MAX_NAV_DOCUMENT_PROFILES,
    MAX_NAV_DOCUMENT_TILES, RAFNAV_FORMAT_VERSION, RAFNAV_HEADER_BYTES, RAFNAV_MAGIC,
};
pub use request::{
    PathBudget, PathRequestQueue, PathRequestSpec, RequestId, RequestMetrics, RequestPriority,
    RequestResult,
};
pub use steering::{
    alignment, arrive, clamp_acceleration, cohesion, lane_follow, queueing, seek, separation,
    SteeringContext, SteeringNeighbor,
};
pub use streaming::{StreamBudget, StreamEvent, StreamingManager, TileState, TileStatus};
pub use traffic::{
    yields_to_right, CrossingId, Intersection, IntersectionId, Lane, LaneConnection, LaneGraph,
    LaneId, LaneKind, LightState, ParkingId, ParkingSpot, PedestrianCrossing, RightOfWay, SignalId,
    SignalPhase, SignalPhaseKind, TrafficAgent, TrafficAgentId, TrafficAgentState, TrafficSignal,
    TrafficSim, MAX_LANE_POINTS, MAX_LANE_SPEED, MAX_LANE_WIDTH, MAX_SIGNAL_GREEN_LANES,
    MAX_SIGNAL_PHASES, MAX_SIGNAL_PHASE_SECONDS, MAX_TRAFFIC_CROSSINGS, MAX_TRAFFIC_INTERSECTIONS,
    MAX_TRAFFIC_LANES, MAX_TRAFFIC_PARKING, MAX_TRAFFIC_SIGNALS, MIN_LANE_SPEED, MIN_LANE_WIDTH,
    MIN_SIGNAL_PHASE_SECONDS,
};
