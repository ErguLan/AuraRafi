//! Hierarchical A* (HPA*) over tile-cluster border portals.
//!
//! The low level remains the exact polygon A* plus funnel used by
//! [`crate::path`]. The hierarchy stores portal-side nodes and cached intra-tile
//! traversal costs, so long paths only expand a small abstract graph and then
//! stitch local corridors.

use std::collections::{BTreeMap, BinaryHeap};

use serde::{Deserialize, Serialize};

use crate::config::{PolyRef, TileCoord};
use crate::error::NavResult;
use crate::navmesh::{NavMesh, PortalKind};
use crate::path::{
    astar_raw, build_nav_path_from_corridor, resolve_goal, resolve_start, NavPath, PathOptions,
    PathStatus,
};

/// Soft per-tile portal cap. Tiles above the cap keep working through the flat
/// fallback rather than spending unbounded bake time.
pub const MAX_HPA_NODES_PER_TILE: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HpaNode {
    pub portal: usize,
    pub tile: TileCoord,
    pub poly: PolyRef,
    pub position: glam::Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HpaEdge {
    pub to: u32,
    pub cost: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HpaStats {
    pub nodes: usize,
    pub edges: usize,
    pub tiles: usize,
    pub revision: u64,
    pub build_expansions: u32,
    pub skipped_tiles: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HpaGraph {
    pub nodes: Vec<HpaNode>,
    pub adjacency: Vec<Vec<HpaEdge>>,
    pub tile_nodes: BTreeMap<TileCoord, Vec<u32>>,
    pub revision: u64,
    pub build_expansions: u32,
    pub skipped_tiles: usize,
}

#[derive(Clone, Copy, Debug)]
struct HighNode {
    f: f32,
    id: u32,
}
impl PartialEq for HighNode {
    fn eq(&self, other: &Self) -> bool {
        self.f == other.f && self.id == other.id
    }
}
impl Eq for HighNode {}
impl PartialOrd for HighNode {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for HighNode {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .f
            .total_cmp(&self.f)
            .then_with(|| other.id.cmp(&self.id))
    }
}

impl HpaGraph {
    /// Builds the abstract portal graph for the currently loaded navmesh.
    pub fn build(nav: &NavMesh) -> NavResult<Self> {
        let options = PathOptions {
            smooth: false,
            allow_partial: false,
            max_expansions: 131_072,
            ..PathOptions::default()
        };
        let mut nodes: Vec<HpaNode> = Vec::new();
        let mut node_ids: BTreeMap<(usize, PolyRef), u32> = BTreeMap::new();
        let mut crossings: Vec<(u32, u32)> = Vec::new();

        let border_portals: Vec<usize> = nav
            .portals
            .iter()
            .enumerate()
            .filter(|(_, portal)| portal.kind == PortalKind::Border)
            .map(|(index, _)| index)
            .collect();

        for portal_index in border_portals {
            let portal = &nav.portals[portal_index];
            let Some(from_poly) = nav.polygon(portal.from) else {
                continue;
            };
            let Some(to_poly) = nav.polygon(portal.to) else {
                continue;
            };
            let from_id = node_ids.len() as u32;
            node_ids.insert((portal_index, portal.from), from_id);
            nodes.push(HpaNode {
                portal: portal_index,
                tile: portal.from.tile,
                poly: portal.from,
                position: from_poly.center,
            });
            let to_id = node_ids.len() as u32;
            node_ids.insert((portal_index, portal.to), to_id);
            nodes.push(HpaNode {
                portal: portal_index,
                tile: portal.to.tile,
                poly: portal.to,
                position: to_poly.center,
            });
            crossings.push((from_id, to_id));
        }

        let mut adjacency = vec![Vec::<HpaEdge>::new(); nodes.len()];
        for (a, b) in crossings {
            adjacency[a as usize].push(HpaEdge { to: b, cost: 0.0 });
            adjacency[b as usize].push(HpaEdge { to: a, cost: 0.0 });
        }

        let mut tile_nodes: BTreeMap<TileCoord, Vec<u32>> = BTreeMap::new();
        for (id, node) in nodes.iter().enumerate() {
            tile_nodes.entry(node.tile).or_default().push(id as u32);
        }

        let mut build_expansions = 0u32;
        let mut skipped_tiles = 0usize;
        for (tile, ids) in &tile_nodes {
            if ids.len() > MAX_HPA_NODES_PER_TILE {
                skipped_tiles += 1;
                continue;
            }
            for first in 0..ids.len() {
                for second in first + 1..ids.len() {
                    let a = ids[first];
                    let b = ids[second];
                    let a_node = nodes[a as usize];
                    let b_node = nodes[b as usize];
                    let raw = astar_raw(
                        nav,
                        a_node.poly,
                        b_node.poly,
                        b_node.position,
                        &options,
                        Some(*tile),
                    );
                    build_expansions = build_expansions.saturating_add(raw.expanded);
                    if !raw.reached || !raw.cost.is_finite() {
                        continue;
                    }
                    adjacency[a as usize].push(HpaEdge {
                        to: b,
                        cost: raw.cost,
                    });
                    adjacency[b as usize].push(HpaEdge {
                        to: a,
                        cost: raw.cost,
                    });
                }
            }
        }

        for edges in &mut adjacency {
            edges.sort_by(|a, b| a.to.cmp(&b.to).then(a.cost.total_cmp(&b.cost)));
            edges.dedup_by(|a, b| {
                if a.to == b.to {
                    if b.cost < a.cost {
                        a.cost = b.cost;
                    }
                    true
                } else {
                    false
                }
            });
        }

        if nodes.is_empty() {
            // A single-tile world has no border portals. That is not an error;
            // queries fall back to flat A*.
        }

        Ok(Self {
            nodes,
            adjacency,
            tile_nodes,
            revision: nav.revision,
            build_expansions,
            skipped_tiles,
        })
    }

    pub fn stats(&self) -> HpaStats {
        HpaStats {
            nodes: self.nodes.len(),
            edges: self.adjacency.iter().map(|edges| edges.len()).sum(),
            tiles: self.tile_nodes.len(),
            revision: self.revision,
            build_expansions: self.build_expansions,
            skipped_tiles: self.skipped_tiles,
        }
    }

    pub fn is_stale(&self, nav: &NavMesh) -> bool {
        self.revision != nav.revision
    }

    /// Hierarchical query. Falls back to flat A* when the graph is stale, the
    /// endpoints share a tile, or any stitched segment cannot be solved.
    pub fn find_path(
        &self,
        nav: &NavMesh,
        start: glam::Vec3,
        goal: glam::Vec3,
        options: &PathOptions,
    ) -> NavPath {
        find_path_hierarchical(nav, self, start, goal, options)
    }
}

pub fn find_path_hierarchical(
    nav: &NavMesh,
    graph: &HpaGraph,
    start: glam::Vec3,
    goal: glam::Vec3,
    options: &PathOptions,
) -> NavPath {
    if graph.revision != nav.revision || graph.nodes.is_empty() {
        return flat(nav, start, goal, options);
    }
    let Some(start_point) = resolve_start(nav, start, options.snap_distance) else {
        return crate::path::find_path(nav, start, goal, options);
    };
    let Some(goal_point) = resolve_goal(nav, goal, options.snap_distance) else {
        return crate::path::find_path(nav, start, goal, options);
    };
    if start_point.poly.tile == goal_point.poly.tile {
        return flat(nav, start, goal, options);
    }
    let Some(start_nodes) = graph.tile_nodes.get(&start_point.poly.tile) else {
        return flat(nav, start, goal, options);
    };
    let Some(goal_nodes) = graph.tile_nodes.get(&goal_point.poly.tile) else {
        return flat(nav, start, goal, options);
    };
    if start_nodes.is_empty() || goal_nodes.is_empty() {
        return flat(nav, start, goal, options);
    }

    let options_local = PathOptions {
        smooth: false,
        allow_partial: false,
        ..options.clone()
    };
    let start_temp = graph.nodes.len() as u32;
    let goal_temp = start_temp + 1;
    let mut g: BTreeMap<u32, f32> = BTreeMap::new();
    let mut came: BTreeMap<u32, u32> = BTreeMap::new();
    let mut heap: BinaryHeap<HighNode> = BinaryHeap::new();

    // Connect the start to every portal node in its tile.
    for node_id in start_nodes {
        let node = graph.nodes[*node_id as usize];
        let raw = astar_raw(
            nav,
            start_point.poly,
            node.poly,
            node.position,
            &options_local,
            Some(node.tile),
        );
        if !raw.reached {
            continue;
        }
        g.insert(*node_id, raw.cost);
        came.insert(*node_id, start_temp);
        heap.push(HighNode {
            f: raw.cost + start_point.position.distance(goal_point.position),
            id: *node_id,
        });
    }
    if g.is_empty() {
        return flat(nav, start, goal, options);
    }

    // Connect portal nodes in the goal tile to the goal.
    let mut goal_edges: BTreeMap<u32, f32> = BTreeMap::new();
    for node_id in goal_nodes {
        let node = graph.nodes[*node_id as usize];
        let raw = astar_raw(
            nav,
            node.poly,
            goal_point.poly,
            goal_point.position,
            &options_local,
            Some(node.tile),
        );
        if raw.reached {
            goal_edges.insert(*node_id, raw.cost);
        }
    }
    if goal_edges.is_empty() {
        return flat(nav, start, goal, options);
    }

    let mut expanded = 0u32;
    let mut reached = false;
    while let Some(entry) = heap.pop() {
        if entry.id == goal_temp {
            reached = true;
            break;
        }
        let current_g = *g.get(&entry.id).unwrap_or(&f32::INFINITY);
        if expanded >= options.max_expansions {
            break;
        }
        expanded += 1;

        let empty: &[HpaEdge] = &[];
        let edges = graph
            .adjacency
            .get(entry.id as usize)
            .map(|edges| edges.as_slice())
            .unwrap_or(empty);
        for edge in edges {
            append_high_edge(
                &mut g,
                &mut came,
                &mut heap,
                &graph.nodes,
                goal_point.position,
                entry.id,
                edge.to,
                current_g + edge.cost,
            );
        }
        if let Some(costs) = goal_edges.get(&entry.id) {
            append_high_edge(
                &mut g,
                &mut came,
                &mut heap,
                &graph.nodes,
                goal_point.position,
                entry.id,
                goal_temp,
                current_g + *costs,
            );
        }
    }

    if !reached {
        return flat(nav, start, goal, options);
    }

    let mut chain = vec![goal_temp];
    let mut current = goal_temp;
    let mut guard = 0usize;
    while current != start_temp {
        guard += 1;
        if guard > 100_000 {
            return flat(nav, start, goal, options);
        }
        let Some(previous) = came.get(&current).copied() else {
            return flat(nav, start, goal, options);
        };
        chain.push(previous);
        current = previous;
    }
    chain.reverse();

    let mut corridor: Vec<PolyRef> = vec![start_point.poly];
    let mut local_expansions = 0u32;
    for pair in chain.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let appended = if a == start_temp {
            let node = graph.nodes[b as usize];
            local_corridor(nav, start_point.poly, node.poly, node.tile, &options_local)
        } else if b == goal_temp {
            let node = graph.nodes[a as usize];
            local_corridor(nav, node.poly, goal_point.poly, node.tile, &options_local)
        } else {
            let a_node = graph.nodes[a as usize];
            let b_node = graph.nodes[b as usize];
            if a_node.portal == b_node.portal {
                Some(vec![a_node.poly, b_node.poly])
            } else if a_node.tile == b_node.tile {
                local_corridor(nav, a_node.poly, b_node.poly, a_node.tile, &options_local)
            } else {
                None
            }
        };
        let Some(segment) = appended else {
            return flat(nav, start, goal, options);
        };
        local_expansions = local_expansions.saturating_add(segment.len() as u32);
        for poly in segment.into_iter().skip(1) {
            if corridor.last().copied() != Some(poly) {
                corridor.push(poly);
            }
        }
    }

    if corridor.last().copied() != Some(goal_point.poly) {
        return flat(nav, start, goal, options);
    }
    let path = build_nav_path_from_corridor(
        nav,
        &corridor,
        start_point.position,
        goal_point.position,
        expanded + local_expansions,
        true,
        options,
    );
    if path.status == PathStatus::Failed {
        return flat(nav, start, goal, options);
    }
    path
}

#[allow(clippy::too_many_arguments)]
fn append_high_edge(
    g: &mut BTreeMap<u32, f32>,
    came: &mut BTreeMap<u32, u32>,
    heap: &mut BinaryHeap<HighNode>,
    nodes: &[HpaNode],
    goal: glam::Vec3,
    from: u32,
    to: u32,
    cost: f32,
) {
    if !cost.is_finite() {
        return;
    }
    if let Some(existing) = g.get(&to) {
        if cost + 1.0e-6 >= *existing {
            return;
        }
    }
    g.insert(to, cost);
    came.insert(to, from);
    let heuristic = if to as usize >= nodes.len() {
        0.0
    } else {
        nodes[to as usize].position.distance(goal)
    };
    heap.push(HighNode {
        f: cost + heuristic,
        id: to,
    });
}

fn local_corridor(
    nav: &NavMesh,
    from: PolyRef,
    to: PolyRef,
    tile: TileCoord,
    options: &PathOptions,
) -> Option<Vec<PolyRef>> {
    if from == to {
        return Some(vec![from]);
    }
    let target = nav.polygon(to)?.center;
    let raw = astar_raw(nav, from, to, target, options, Some(tile));
    if raw.reached && !raw.corridor.is_empty() {
        Some(raw.corridor)
    } else {
        None
    }
}

fn flat(nav: &NavMesh, start: glam::Vec3, goal: glam::Vec3, options: &PathOptions) -> NavPath {
    crate::path::find_path(nav, start, goal, options)
}

/// Convenience wrapper matching the flat query shape.
pub fn path_hierarchical(
    nav: &NavMesh,
    graph: &HpaGraph,
    start: glam::Vec3,
    goal: glam::Vec3,
) -> NavPath {
    find_path_hierarchical(nav, graph, start, goal, &PathOptions::default())
}

impl NavMesh {
    /// Builds an HPA* graph snapshot. Rebuild after structural changes or query
    /// the flat planner until the graph is fresh.
    pub fn build_hierarchy(&self) -> NavResult<HpaGraph> {
        HpaGraph::build(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bake::bake;
    use crate::config::{AgentProfile, BakeSettings, NavProfileId};
    use crate::mesh::NavSourceGeometry;

    fn setup() -> (NavMesh, AgentProfile) {
        let settings = BakeSettings::new(0.5, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(glam::Vec3::ZERO, 12.0, 12.0);
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        (data.mesh(profile.id).unwrap().clone(), profile)
    }

    #[test]
    fn hierarchy_has_nodes_and_edges() {
        let (nav, _) = setup();
        let graph = HpaGraph::build(&nav).unwrap();
        assert!(graph.nodes.len() > 0);
        assert!(graph.stats().edges > 0);
        assert_eq!(graph.revision, nav.revision);
    }

    #[test]
    fn hierarchical_path_matches_flat_reachability() {
        let (nav, _) = setup();
        let graph = HpaGraph::build(&nav).unwrap();
        let start = glam::Vec3::new(-10.0, 0.0, -10.0);
        let goal = glam::Vec3::new(10.0, 0.0, 10.0);
        let flat_path = nav.find_path(start, goal);
        let hpa_path = graph.find_path(&nav, start, goal, &PathOptions::default());
        assert_eq!(hpa_path.status, PathStatus::Complete, "{hpa_path:?}");
        assert!(hpa_path.length > 0.0);
        assert!(
            hpa_path.length <= flat_path.length * 1.6 + 1.0,
            "hpa length {} vs flat {}",
            hpa_path.length,
            flat_path.length
        );
    }

    #[test]
    fn stale_hierarchy_falls_back() {
        let (mut nav, _) = setup();
        let graph = HpaGraph::build(&nav).unwrap();
        let coord = *nav.tiles.keys().next().unwrap();
        nav.remove_tile(coord);
        let path = graph.find_path(
            &nav,
            glam::Vec3::new(8.0, 0.0, 8.0),
            glam::Vec3::new(10.0, 0.0, 10.0),
            &PathOptions::default(),
        );
        assert_ne!(path.status, PathStatus::Failed);
    }
}
