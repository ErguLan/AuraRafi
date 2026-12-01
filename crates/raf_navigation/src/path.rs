//! A* over the polygon graph plus funnel/string pulling and smoothing.
//!
//! The search is deterministic: costs use `f32` total ordering, ties break on
//! [`PolyRef`], and adjacency comes from vectors built during bake.

use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::config::{PolyFlags, PolyRef, TileCoord};
use crate::funnel::{funnel, FunnelOptions, FunnelPortal};
use crate::math::{approx_eq_vec3, cross2, path_length, xz};
use crate::navmesh::{NavMesh, PortalKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PathStatus {
    Complete,
    Partial,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PathFailure {
    InvalidInput,
    StartOutsideNavMesh,
    GoalOutsideNavMesh,
    NoPath,
    BudgetExhausted,
    HierarchyUnavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PathPointKind {
    Start,
    Corner,
    OffMeshStart,
    OffMeshEnd,
    Goal,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PathPoint {
    pub position: Vec3,
    pub poly: Option<PolyRef>,
    pub kind: PathPointKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavPath {
    pub status: PathStatus,
    pub failure: Option<PathFailure>,
    pub points: Vec<PathPoint>,
    pub polys: Vec<PolyRef>,
    /// Geometric length of the string-pulled polyline.
    pub length: f32,
    /// Area-weighted search cost. Not guaranteed to equal `length`.
    pub cost: f32,
    pub expanded: u32,
    pub revision: u64,
    pub profile: crate::config::NavProfileId,
}

impl NavPath {
    pub fn is_complete(&self) -> bool {
        self.status == PathStatus::Complete
    }

    pub fn is_partial(&self) -> bool {
        self.status == PathStatus::Partial
    }

    pub fn end_position(&self) -> Option<Vec3> {
        self.points.last().map(|point| point.position)
    }

    pub fn start_position(&self) -> Option<Vec3> {
        self.points.first().map(|point| point.position)
    }

    pub fn failed(
        profile: crate::config::NavProfileId,
        revision: u64,
        failure: PathFailure,
    ) -> Self {
        Self {
            status: PathStatus::Failed,
            failure: Some(failure),
            points: Vec::new(),
            polys: Vec::new(),
            length: 0.0,
            cost: 0.0,
            expanded: 0,
            revision,
            profile,
        }
    }
}

/// Query tuning. `allow_partial` returns the best reachable prefix instead of
/// failing when the goal is disconnected.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PathOptions {
    pub allow_partial: bool,
    pub smooth: bool,
    pub max_expansions: u32,
    pub snap_distance: f32,
    pub excluded_flags: PolyFlags,
}

impl Default for PathOptions {
    fn default() -> Self {
        Self {
            allow_partial: true,
            smooth: true,
            max_expansions: 65_536,
            snap_distance: 4.0,
            excluded_flags: PolyFlags(0),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PathRequest {
    pub start: Vec3,
    pub goal: Vec3,
    pub options: PathOptions,
}

impl PathRequest {
    pub fn new(start: Vec3, goal: Vec3) -> Self {
        Self {
            start,
            goal,
            options: PathOptions::default(),
        }
    }
}

/// Standalone path smoothing controls for consumers that already have a
/// polyline and want line-of-sight simplification.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PathSmoothingOptions {
    pub remove_collinear: bool,
    pub line_of_sight: bool,
    pub max_iterations: u32,
}

impl Default for PathSmoothingOptions {
    fn default() -> Self {
        Self {
            remove_collinear: true,
            line_of_sight: true,
            max_iterations: 64,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum EdgeOrigin {
    Portal(usize),
    OffMesh(usize),
}

pub(crate) struct AStarRaw {
    pub corridor: Vec<PolyRef>,
    pub origins: Vec<EdgeOrigin>,
    pub cost: f32,
    pub expanded: u32,
    pub reached: bool,
}

#[derive(Clone, Copy, Debug)]
struct OpenNode {
    f: f32,
    node: PolyRef,
}

impl PartialEq for OpenNode {
    fn eq(&self, other: &Self) -> bool {
        self.f == other.f && self.node == other.node
    }
}
impl Eq for OpenNode {}
impl PartialOrd for OpenNode {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for OpenNode {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // Reverse ordering: BinaryHeap is a max-heap.
        other
            .f
            .total_cmp(&self.f)
            .then_with(|| other.node.cmp(&self.node))
    }
}

impl NavMesh {
    pub fn find_path(&self, start: Vec3, goal: Vec3) -> NavPath {
        self.find_path_with(start, goal, &PathOptions::default())
    }

    pub fn find_path_with(&self, start: Vec3, goal: Vec3, options: &PathOptions) -> NavPath {
        find_path(self, start, goal, options)
    }
}

/// Plans one path. Snapping is limited by `options.snap_distance`.
pub fn find_path(nav: &NavMesh, start: Vec3, goal: Vec3, options: &PathOptions) -> NavPath {
    if !start.is_finite() || !goal.is_finite() {
        return NavPath::failed(nav.profile.id, nav.revision, PathFailure::InvalidInput);
    }
    let start_point = match resolve_start(nav, start, options.snap_distance) {
        Some(point) => point,
        None => {
            return NavPath::failed(
                nav.profile.id,
                nav.revision,
                PathFailure::StartOutsideNavMesh,
            )
        }
    };
    let goal_point = match resolve_goal(nav, goal, options.snap_distance) {
        Some(point) => point,
        None => {
            return NavPath::failed(
                nav.profile.id,
                nav.revision,
                PathFailure::GoalOutsideNavMesh,
            )
        }
    };

    let start_poly = start_point.poly;
    let goal_poly = goal_point.poly;
    if start_poly == goal_poly {
        let points = direct_path(start_point.position, goal_point.position);
        let length = path_length(&points);
        return NavPath {
            status: PathStatus::Complete,
            failure: None,
            points: vec![
                PathPoint {
                    position: start_point.position,
                    poly: Some(start_poly),
                    kind: PathPointKind::Start,
                },
                PathPoint {
                    position: goal_point.position,
                    poly: Some(goal_poly),
                    kind: PathPointKind::Goal,
                },
            ],
            polys: vec![start_poly],
            length,
            cost: length
                * nav
                    .polygon(start_poly)
                    .map(|p| p.cost_multiplier)
                    .unwrap_or(1.0),
            expanded: 1,
            revision: nav.revision,
            profile: nav.profile.id,
        };
    }

    let raw = astar_raw(
        nav,
        start_poly,
        goal_poly,
        goal_point.position,
        options,
        None,
    );
    if raw.corridor.is_empty() {
        return NavPath::failed(nav.profile.id, nav.revision, PathFailure::NoPath);
    }
    let complete = raw.reached && raw.corridor.last().copied() == Some(goal_poly);
    if !complete && !options.allow_partial {
        return NavPath::failed(
            nav.profile.id,
            nav.revision,
            if raw.expanded >= options.max_expansions {
                PathFailure::BudgetExhausted
            } else {
                PathFailure::NoPath
            },
        );
    }

    let end_position = if complete {
        goal_point.position
    } else {
        raw.corridor
            .last()
            .and_then(|poly| nav.polygon(*poly))
            .map(|poly| poly.clamped_point(goal_point.position))
            .unwrap_or_else(|| {
                raw.corridor
                    .last()
                    .and_then(|p| nav.polygon_center(*p))
                    .unwrap_or(goal_point.position)
            })
    };
    let points = build_path_points(
        nav,
        &raw.corridor,
        &raw.origins,
        start_point.position,
        end_position,
        options,
    );
    let length = path_length(
        &points
            .iter()
            .map(|point| point.position)
            .collect::<Vec<_>>(),
    );
    NavPath {
        status: if complete {
            PathStatus::Complete
        } else {
            PathStatus::Partial
        },
        failure: if complete {
            None
        } else if raw.expanded >= options.max_expansions {
            Some(PathFailure::BudgetExhausted)
        } else {
            Some(PathFailure::NoPath)
        },
        points,
        polys: raw.corridor,
        length,
        cost: raw.cost,
        expanded: raw.expanded,
        revision: nav.revision,
        profile: nav.profile.id,
    }
}

pub(crate) fn resolve_start(
    nav: &NavMesh,
    position: Vec3,
    snap: f32,
) -> Option<crate::navmesh::NavPoint> {
    let tolerance = nav.point_snap_tolerance();
    if let Some(poly) = nav.polygon_at(position, tolerance) {
        if let Some(actual) = nav.polygon(poly) {
            return Some(crate::navmesh::NavPoint {
                position: actual.clamped_point(position),
                poly,
                distance: (actual.clamped_point(position) - position).length(),
            });
        }
    }
    nav.nearest_point(position, snap)
}

pub(crate) fn resolve_goal(
    nav: &NavMesh,
    position: Vec3,
    snap: f32,
) -> Option<crate::navmesh::NavPoint> {
    resolve_start(nav, position, snap)
}

pub(crate) fn astar_raw(
    nav: &NavMesh,
    start: PolyRef,
    goal: PolyRef,
    goal_position: Vec3,
    options: &PathOptions,
    allowed_tile: Option<TileCoord>,
) -> AStarRaw {
    if start == goal {
        return AStarRaw {
            corridor: vec![start],
            origins: Vec::new(),
            cost: 0.0,
            expanded: 0,
            reached: true,
        };
    }
    if nav.polygon(start).is_none() || nav.polygon(goal).is_none() {
        return empty_raw();
    }
    if !passes_filter(nav, start, options) || !passes_filter(nav, goal, options) {
        return empty_raw();
    }

    let heuristic_scale = nav
        .settings
        .area_costs
        .values()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .fold(1.0f32, f32::min)
        .min(1.0);
    let heuristic = |node: PolyRef| -> f32 {
        nav.polygon_center(node)
            .map(|center| center.distance(goal_position) * heuristic_scale)
            .unwrap_or(f32::INFINITY)
    };

    let mut g: BTreeMap<PolyRef, f32> = BTreeMap::new();
    let mut came: BTreeMap<PolyRef, (PolyRef, EdgeOrigin)> = BTreeMap::new();
    let mut closed: BTreeSet<PolyRef> = BTreeSet::new();
    let mut heap: BinaryHeap<OpenNode> = BinaryHeap::new();
    g.insert(start, 0.0);
    heap.push(OpenNode {
        f: heuristic(start),
        node: start,
    });
    let mut expanded = 0u32;
    let mut reached = false;
    let mut best_node = start;
    let mut best_score = heuristic(start);

    while let Some(entry) = heap.pop() {
        if closed.contains(&entry.node) {
            continue;
        }
        if entry.node == goal {
            reached = true;
            break;
        }
        if expanded >= options.max_expansions {
            break;
        }
        closed.insert(entry.node);
        expanded += 1;
        let current_g = *g.get(&entry.node).unwrap_or(&f32::INFINITY);

        // Polygon/border portals.
        for portal_index in nav.portals_for(entry.node) {
            let portal = &nav.portals[*portal_index];
            let neighbour = if portal.from == entry.node {
                portal.to
            } else if portal.to == entry.node {
                portal.from
            } else {
                continue;
            };
            if allowed_tile.is_some_and(|tile| neighbour.tile != tile) {
                continue;
            }
            if !passes_filter(nav, neighbour, options) {
                continue;
            }
            let Some(neighbour_poly) = nav.polygon(neighbour) else {
                continue;
            };
            let Some(current_poly) = nav.polygon(entry.node) else {
                continue;
            };
            let midpoint = portal.midpoint();
            let distance =
                current_poly.center.distance(midpoint) + midpoint.distance(neighbour_poly.center);
            let multiplier = (current_poly.cost_multiplier + neighbour_poly.cost_multiplier) * 0.5;
            let edge_cost = distance * multiplier;
            if !edge_cost.is_finite() || edge_cost < 0.0 {
                continue;
            }
            relax(
                &mut g,
                &mut came,
                &mut closed,
                &mut heap,
                &heuristic,
                &mut best_node,
                &mut best_score,
                entry.node,
                neighbour,
                current_g + edge_cost,
                EdgeOrigin::Portal(*portal_index),
            );
        }

        // Off-mesh links.
        for link_index in nav.offmesh_for(entry.node) {
            let link = &nav.offmesh_links[*link_index];
            if !link.enabled {
                continue;
            }
            let (neighbour, start_end, end_end) = if link.from == entry.node {
                (link.to, link.start, link.end)
            } else if link.bidirectional && link.to == entry.node {
                (link.from, link.end, link.start)
            } else {
                continue;
            };
            if allowed_tile.is_some_and(|tile| neighbour.tile != tile) {
                continue;
            }
            if !passes_filter(nav, neighbour, options) {
                continue;
            }
            let Some(neighbour_poly) = nav.polygon(neighbour) else {
                continue;
            };
            let Some(current_poly) = nav.polygon(entry.node) else {
                continue;
            };
            let edge_cost = current_poly.center.distance(start_end)
                + link.cost
                + end_end.distance(neighbour_poly.center);
            if !edge_cost.is_finite() || edge_cost < 0.0 {
                continue;
            }
            relax(
                &mut g,
                &mut came,
                &mut closed,
                &mut heap,
                &heuristic,
                &mut best_node,
                &mut best_score,
                entry.node,
                neighbour,
                current_g + edge_cost,
                EdgeOrigin::OffMesh(*link_index),
            );
        }
    }

    let target = if reached { goal } else { best_node };
    let corridor = reconstruct(&came, start, target);
    let cost = g.get(&target).copied().unwrap_or(0.0);
    let origins = reconstruct_origins(&came, start, target);
    AStarRaw {
        corridor,
        origins,
        cost,
        expanded,
        reached,
    }
}

fn passes_filter(nav: &NavMesh, node: PolyRef, options: &PathOptions) -> bool {
    let Some(poly) = nav.polygon(node) else {
        return false;
    };
    poly.flags.contains(PolyFlags::WALKABLE)
        && !poly.flags.contains(PolyFlags::DISABLED)
        && (options.excluded_flags.0 == 0 || poly.flags.0 & options.excluded_flags.0 == 0)
}

#[allow(clippy::too_many_arguments)]
fn relax(
    g: &mut BTreeMap<PolyRef, f32>,
    came: &mut BTreeMap<PolyRef, (PolyRef, EdgeOrigin)>,
    closed: &mut BTreeSet<PolyRef>,
    heap: &mut BinaryHeap<OpenNode>,
    heuristic: &impl Fn(PolyRef) -> f32,
    best_node: &mut PolyRef,
    best_score: &mut f32,
    from: PolyRef,
    to: PolyRef,
    candidate: f32,
    origin: EdgeOrigin,
) {
    if closed.contains(&to) {
        return;
    }
    let existing = g.get(&to).copied().unwrap_or(f32::INFINITY);
    if candidate + 1.0e-6 >= existing {
        return;
    }
    let h = heuristic(to);
    if !candidate.is_finite() || !h.is_finite() {
        return;
    }
    g.insert(to, candidate);
    came.insert(to, (from, origin));
    heap.push(OpenNode {
        f: candidate + h,
        node: to,
    });
    if h < *best_score - 1.0e-6 || (h - *best_score).abs() <= 1.0e-6 && to < *best_node {
        *best_score = h;
        *best_node = to;
    }
}

fn reconstruct(
    came: &BTreeMap<PolyRef, (PolyRef, EdgeOrigin)>,
    start: PolyRef,
    target: PolyRef,
) -> Vec<PolyRef> {
    if target == start {
        return vec![start];
    }
    let mut out = vec![target];
    let mut current = target;
    let mut guard = 0usize;
    while current != start {
        guard += 1;
        if guard > 100_000 {
            return Vec::new();
        }
        let Some((previous, _)) = came.get(&current).copied() else {
            return Vec::new();
        };
        out.push(previous);
        current = previous;
    }
    out.reverse();
    out
}

fn reconstruct_origins(
    came: &BTreeMap<PolyRef, (PolyRef, EdgeOrigin)>,
    start: PolyRef,
    target: PolyRef,
) -> Vec<EdgeOrigin> {
    if target == start {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut current = target;
    let mut guard = 0usize;
    while current != start {
        guard += 1;
        if guard > 100_000 {
            return Vec::new();
        }
        let Some((previous, origin)) = came.get(&current).copied() else {
            return Vec::new();
        };
        out.push(origin);
        current = previous;
    }
    out.reverse();
    out
}

/// Builds a complete [`NavPath`] from a polygon corridor. HPA* and custom
/// planners use this to share the same funnel, off-mesh and smoothing logic as
/// the flat A* search.
pub(crate) fn build_nav_path_from_corridor(
    nav: &NavMesh,
    corridor: &[PolyRef],
    start: Vec3,
    goal: Vec3,
    expanded: u32,
    complete: bool,
    options: &PathOptions,
) -> NavPath {
    if corridor.is_empty() {
        return NavPath::failed(nav.profile.id, nav.revision, PathFailure::NoPath);
    }
    let mut origins = Vec::with_capacity(corridor.len().saturating_sub(1));
    for pair in corridor.windows(2) {
        if let Some(index) = nav.offmesh_index_between(pair[0], pair[1]) {
            origins.push(EdgeOrigin::OffMesh(index));
        } else if let Some(index) = nav.portal_index_between(pair[0], pair[1]) {
            origins.push(EdgeOrigin::Portal(index));
        } else {
            return NavPath::failed(nav.profile.id, nav.revision, PathFailure::NoPath);
        }
    }
    let end = if complete {
        goal
    } else {
        corridor
            .last()
            .and_then(|poly| nav.polygon(*poly))
            .map(|poly| poly.clamped_point(goal))
            .unwrap_or(goal)
    };
    let points = build_path_points(nav, corridor, &origins, start, end, options);
    let length = path_length(
        &points
            .iter()
            .map(|point| point.position)
            .collect::<Vec<_>>(),
    );
    NavPath {
        status: if complete {
            PathStatus::Complete
        } else {
            PathStatus::Partial
        },
        failure: if complete {
            None
        } else {
            Some(PathFailure::NoPath)
        },
        points,
        polys: corridor.to_vec(),
        length,
        cost: length,
        expanded,
        revision: nav.revision,
        profile: nav.profile.id,
    }
}

fn empty_raw() -> AStarRaw {
    AStarRaw {
        corridor: Vec::new(),
        origins: Vec::new(),
        cost: 0.0,
        expanded: 0,
        reached: false,
    }
}

fn direct_path(start: Vec3, end: Vec3) -> Vec<Vec3> {
    if approx_eq_vec3(start, end) {
        vec![start]
    } else {
        vec![start, end]
    }
}

fn oriented_portal(nav: &NavMesh, current: PolyRef, origin: EdgeOrigin) -> Option<FunnelPortal> {
    match origin {
        EdgeOrigin::Portal(index) => {
            let portal = nav.portals.get(index)?;
            if portal.kind == PortalKind::OffMesh {
                return None;
            }
            let from_poly = nav.polygon(portal.from)?;
            let to_poly = nav.polygon(portal.to)?;
            let (direction, anchor) = if portal.from == current {
                (to_poly.center - from_poly.center, from_poly.center)
            } else if portal.to == current {
                (from_poly.center - to_poly.center, to_poly.center)
            } else {
                return None;
            };
            let mut dir = xz(direction);
            if dir.length_squared() <= 1.0e-8 {
                dir = xz(portal.midpoint() - anchor);
            }
            let cross_a = cross2(dir, xz(portal.a - anchor));
            let cross_b = cross2(dir, xz(portal.b - anchor));
            let (left, right) = if cross_a <= cross_b {
                (portal.a, portal.b)
            } else {
                (portal.b, portal.a)
            };
            Some(FunnelPortal::new(left, right))
        }
        EdgeOrigin::OffMesh(_) => None,
    }
}

fn build_path_points(
    nav: &NavMesh,
    corridor: &[PolyRef],
    origins: &[EdgeOrigin],
    start: Vec3,
    goal: Vec3,
    options: &PathOptions,
) -> Vec<PathPoint> {
    let mut points: Vec<PathPoint> = Vec::new();
    points.push(PathPoint {
        position: start,
        poly: corridor.first().copied(),
        kind: PathPointKind::Start,
    });
    let mut run_start = start;
    let mut run_portals: Vec<FunnelPortal> = Vec::new();

    for (index, origin) in origins.iter().enumerate() {
        let current = corridor[index];
        match *origin {
            EdgeOrigin::Portal(portal_index) => {
                if let Some(portal) =
                    oriented_portal(nav, current, EdgeOrigin::Portal(portal_index))
                {
                    run_portals.push(portal);
                }
            }
            EdgeOrigin::OffMesh(link_index) => {
                let Some(link) = nav.offmesh_links.get(link_index) else {
                    continue;
                };
                let (link_start, link_end) = if link.from == current {
                    (link.start, link.end)
                } else {
                    (link.end, link.start)
                };
                let run = funnel(
                    run_start,
                    &run_portals,
                    link_start,
                    FunnelOptions::default(),
                );
                append_funnel(&mut points, run, PathPointKind::Corner);
                points.push(PathPoint {
                    position: link_start,
                    poly: Some(current),
                    kind: PathPointKind::OffMeshStart,
                });
                points.push(PathPoint {
                    position: link_end,
                    poly: corridor.get(index + 1).copied(),
                    kind: PathPointKind::OffMeshEnd,
                });
                run_start = link_end;
                run_portals.clear();
            }
        }
    }

    let run = funnel(run_start, &run_portals, goal, FunnelOptions::default());
    append_funnel(&mut points, run, PathPointKind::Corner);
    if let Some(last) = points.last_mut() {
        last.position = goal;
        last.kind = PathPointKind::Goal;
        last.poly = corridor.last().copied();
    }

    // Deduplicate and optionally simplify within non-off-mesh runs.
    let mut deduped: Vec<PathPoint> = Vec::with_capacity(points.len());
    for point in points {
        if deduped
            .last()
            .map(|last: &PathPoint| !approx_eq_vec3(last.position, point.position))
            .unwrap_or(true)
        {
            deduped.push(point);
        } else if let Some(last) = deduped.last_mut() {
            if matches!(
                point.kind,
                PathPointKind::Goal | PathPointKind::OffMeshStart | PathPointKind::OffMeshEnd
            ) {
                last.kind = point.kind;
                last.position = point.position;
            }
        }
    }

    if options.smooth {
        simplify_nav_points(nav, &mut deduped);
    }

    deduped
}

fn append_funnel(points: &mut Vec<PathPoint>, run: Vec<Vec3>, kind: PathPointKind) {
    for position in run.into_iter().skip(1) {
        points.push(PathPoint {
            position,
            poly: None,
            kind,
        });
    }
}

fn simplify_nav_points(nav: &NavMesh, points: &mut Vec<PathPoint>) {
    if points.len() <= 2 {
        return;
    }
    let mut keep: Vec<PathPoint> = Vec::with_capacity(points.len());
    let mut index = 0usize;
    keep.push(points[0].clone());
    while index + 1 < points.len() {
        // Never simplify across an off-mesh traversal.
        if points[index].kind == PathPointKind::OffMeshStart
            || points[index + 1].kind == PathPointKind::OffMeshEnd
            || points[index].kind == PathPointKind::OffMeshEnd
            || points[index + 1].kind == PathPointKind::OffMeshStart
        {
            index += 1;
            keep.push(points[index].clone());
            continue;
        }
        let mut farthest = index + 1;
        for candidate in index + 2..points.len() {
            if points[candidate].kind == PathPointKind::OffMeshStart
                || points[candidate - 1].kind == PathPointKind::OffMeshEnd
            {
                break;
            }
            if nav.segment_walkable(points[index].position, points[candidate].position) {
                farthest = candidate;
            } else {
                break;
            }
        }
        keep.push(points[farthest].clone());
        index = farthest;
    }
    // Preserve the explicit goal marker.
    if let Some(last) = points.last() {
        if let Some(kept_last) = keep.last_mut() {
            if !approx_eq_vec3(kept_last.position, last.position) {
                keep.push(last.clone());
            } else {
                kept_last.kind = last.kind;
            }
        }
    }
    *points = keep;
}

/// Removes collinear points and hides points that are mutually visible.
pub fn smooth_path(nav: &NavMesh, points: &[Vec3], options: &PathSmoothingOptions) -> Vec<Vec3> {
    if points.len() <= 2 {
        let mut out = points.to_vec();
        if options.remove_collinear {
            for point in &mut out {
                if !point.is_finite() {
                    *point = Vec3::ZERO;
                }
            }
        }
        return out;
    }
    let mut result: Vec<Vec3> = vec![points[0]];
    let mut index = 0usize;
    let mut iterations = 0u32;
    while index + 1 < points.len() && iterations < options.max_iterations.max(1) {
        iterations += 1;
        let mut farthest = index + 1;
        if options.line_of_sight {
            for candidate in (index + 2..points.len()).rev() {
                if nav.segment_walkable(points[index], points[candidate]) {
                    farthest = candidate;
                    break;
                }
            }
        }
        result.push(points[farthest]);
        index = farthest;
    }
    if index + 1 < points.len() {
        result.extend_from_slice(&points[index + 1..]);
    }
    if options.remove_collinear && result.len() > 2 {
        let mut cleaned = vec![result[0]];
        for point in result.iter().skip(1) {
            if let Some(last) = cleaned.last() {
                if approx_eq_vec3(*last, *point) {
                    continue;
                }
            }
            cleaned.push(*point);
        }
        result = cleaned;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bake::bake;
    use crate::config::{AgentProfile, BakeSettings, NavProfileId};
    use crate::mesh::NavSourceGeometry;

    fn setup(size: f32, tile: f32) -> (NavMesh, AgentProfile) {
        let settings = BakeSettings::new(0.5, tile);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, size, size);
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        (data.mesh(profile.id).unwrap().clone(), profile)
    }

    #[test]
    fn path_crosses_tile_borders() {
        let (nav, _) = setup(8.0, 4.0);
        let path = nav.find_path(Vec3::new(-6.0, 0.0, -6.0), Vec3::new(6.0, 0.0, 6.0));
        assert_eq!(path.status, PathStatus::Complete, "{path:?}");
        assert!(path.length > 16.0);
        assert!(path.polys.len() > 1);
        assert!(!path.points.is_empty());
    }

    #[test]
    fn partial_path_when_goal_is_disconnected() {
        let settings = BakeSettings::new(0.5, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::new(-10.0, 0.0, 0.0), 2.0, 2.0);
        geometry.add_ground_plane(Vec3::new(10.0, 0.0, 0.0), 2.0, 2.0);
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        let nav = data.mesh(profile.id).unwrap();
        let options = PathOptions {
            snap_distance: 1.0,
            ..PathOptions::default()
        };
        let path = nav.find_path_with(
            Vec3::new(-10.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
            &options,
        );
        // The goal snaps onto the far island, so the path is partial with an
        // explicit NoPath failure marker.
        assert_eq!(path.status, PathStatus::Partial, "{path:?}");
        assert!(path.failure.is_some());
        assert!(!path.points.is_empty());
    }

    #[test]
    fn same_polygon_path_is_direct() {
        let (nav, _) = setup(4.0, 4.0);
        let path = nav.find_path(Vec3::new(-2.0, 0.0, -2.0), Vec3::new(2.0, 0.0, 2.0));
        assert_eq!(path.status, PathStatus::Complete);
        assert_eq!(path.points.len(), 2);
        assert!(
            (path.length - (Vec3::new(-2.0, 0.0, -2.0).distance(Vec3::new(2.0, 0.0, 2.0)))).abs()
                < 1.0e-3
        );
    }

    #[test]
    fn l_shaped_wall_forces_a_valid_detour() {
        let settings = BakeSettings::new(0.4, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, 8.0, 8.0);
        // L-shaped barrier: north-south wall then east-west wall.
        geometry.add_wall(
            Vec3::new(2.0, 0.0, -8.0),
            Vec3::new(2.0, 0.0, 2.0),
            0.0,
            3.0,
        );
        geometry.add_wall(Vec3::new(2.0, 0.0, 2.0), Vec3::new(8.0, 0.0, 2.0), 0.0, 3.0);
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        let nav = data.mesh(profile.id).unwrap();
        let start = Vec3::new(-5.0, 0.0, -5.0);
        let goal = Vec3::new(5.0, 0.0, 5.0);
        let path = nav.find_path(start, goal);
        assert_eq!(path.status, PathStatus::Complete, "{path:?}");
        assert!(
            path.length > start.distance(goal),
            "path should detour, length {}",
            path.length
        );
        for pair in path.points.windows(2) {
            assert!(
                nav.segment_walkable(pair[0].position, pair[1].position),
                "path segment crosses a wall: {:?} -> {:?}",
                pair[0].position,
                pair[1].position
            );
        }
    }

    #[test]
    fn smoothing_removes_redundant_points() {
        let (nav, _) = setup(8.0, 8.0);
        let points = vec![
            Vec3::new(-3.0, 0.0, 0.0),
            Vec3::new(-2.0, 0.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(3.0, 0.0, 0.0),
        ];
        let smoothed = smooth_path(&nav, &points, &PathSmoothingOptions::default());
        assert_eq!(smoothed.len(), 2);
    }
}
