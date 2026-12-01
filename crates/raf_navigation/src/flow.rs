//! Shared-destination flow fields.
//!
//! A flow field rasterizes the loaded navmesh onto a uniform XZ grid, solves a
//! Dijkstra integration field from one or more goals and stores a steepest
//! descent direction per reachable cell. Agents can sample the field instead of
//! planning individual paths.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use glam::{Vec2, Vec3};

use serde::{Deserialize, Serialize};

use crate::config::{NavBounds, NavProfileId};
use crate::error::{NavError, NavResult};
use crate::math::{safe_normalize, xz};
use crate::navmesh::NavMesh;
use crate::obstacles::ObstacleSet;

pub const FLOW_INF: u32 = u32::MAX;
const CARDINAL_COST: u32 = 1000;
const DIAGONAL_COST: u32 = 1414;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FlowFieldId(pub u64);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlowFieldOptions {
    /// `None` or zero uses the navmesh cell size.
    pub cell_size: Option<f32>,
    /// Maximum integrated path cost in world units.
    pub max_cost: f32,
    pub respect_obstacles: bool,
    pub snap_distance: f32,
}

impl Default for FlowFieldOptions {
    fn default() -> Self {
        Self {
            cell_size: None,
            max_cost: 250.0,
            respect_obstacles: true,
            snap_distance: 4.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlowField {
    pub id: FlowFieldId,
    pub profile: NavProfileId,
    pub bounds: NavBounds,
    pub cell_size: f32,
    pub cells_x: u32,
    pub cells_z: u32,
    pub goals: Vec<Vec3>,
    pub walkable: Vec<bool>,
    pub heights: Vec<f32>,
    pub multipliers: Vec<u32>,
    /// Integration cost in millimetres, [`FLOW_INF`] when unreachable.
    pub costs: Vec<u32>,
    pub directions: Vec<Vec3>,
    pub nav_revision: u64,
    pub obstacle_version: u64,
}

#[derive(Clone, Copy, Debug)]
struct QueueEntry {
    cost: u32,
    index: u32,
}
impl PartialEq for QueueEntry {
    fn eq(&self, other: &Self) -> bool {
        self.cost == other.cost && self.index == other.index
    }
}
impl Eq for QueueEntry {}
impl PartialOrd for QueueEntry {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for QueueEntry {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.cost
            .cmp(&other.cost)
            .then_with(|| self.index.cmp(&other.index))
    }
}

impl FlowField {
    pub fn build(
        id: FlowFieldId,
        nav: &NavMesh,
        obstacles: Option<&ObstacleSet>,
        goals: &[Vec3],
        options: &FlowFieldOptions,
    ) -> NavResult<Self> {
        if goals.is_empty() {
            return Err(NavError::InvalidRequest(
                "flow field requires at least one goal".to_string(),
            ));
        }
        let mut nav_bounds = nav.bounds;
        if nav_bounds.is_empty() {
            return Err(NavError::TileNotLoaded("no navigation tiles".to_string()));
        }
        nav_bounds.min.y = 0.0;
        nav_bounds.max.y = 0.0;
        let cell_size = options
            .cell_size
            .filter(|size| size.is_finite() && *size > 0.0)
            .unwrap_or_else(|| nav.settings.effective_cell_size());
        let cells_x = ((nav_bounds.max.x - nav_bounds.min.x) / cell_size)
            .ceil()
            .max(1.0) as u32;
        let cells_z = ((nav_bounds.max.z - nav_bounds.min.z) / cell_size)
            .ceil()
            .max(1.0) as u32;
        let total = cells_x as usize * cells_z as usize;
        let mut field = Self {
            id,
            profile: nav.profile.id,
            bounds: nav_bounds,
            cell_size,
            cells_x,
            cells_z,
            goals: Vec::new(),
            walkable: vec![false; total],
            heights: vec![0.0; total],
            multipliers: vec![CARDINAL_COST; total],
            costs: vec![FLOW_INF; total],
            directions: vec![Vec3::ZERO; total],
            nav_revision: nav.revision,
            obstacle_version: obstacles.map(|set| set.version()).unwrap_or(0),
        };

        let goal_height = nav
            .nearest_point(goals[0], options.snap_distance)
            .map(|point| point.position.y)
            .unwrap_or(0.0);

        let direct_grid = (cell_size - nav.settings.effective_cell_size()).abs() < 1.0e-4
            && ((nav_bounds.min.x / cell_size).round() * cell_size - nav_bounds.min.x).abs()
                < 1.0e-3;
        if direct_grid {
            field.fill_from_nav_grid(nav, goal_height, obstacles, options);
        } else {
            field.fill_by_sampling(nav, goal_height, obstacles, options);
        }

        for goal in goals {
            let Some(point) = nav.nearest_point(*goal, options.snap_distance) else {
                continue;
            };
            if let Some(index) = field.cell_index(point.position) {
                let index = field.nearest_walkable_cell(index, 2);
                if let Some(index) = index {
                    let center = field.cell_center(index);
                    field.goals.push(center);
                    field.costs[index] = 0;
                }
            }
        }
        if field.goals.is_empty() {
            return Err(NavError::InvalidRequest(
                "flow field goals are outside the navmesh".to_string(),
            ));
        }

        field.integrate(options.max_cost);
        field.build_directions();
        Ok(field)
    }

    fn fill_from_nav_grid(
        &mut self,
        nav: &NavMesh,
        goal_height: f32,
        obstacles: Option<&ObstacleSet>,
        options: &FlowFieldOptions,
    ) {
        let obstacles = obstacles.filter(|_| options.respect_obstacles);
        for (coord, tile) in &nav.tiles {
            for z in 0..tile.cells_z as usize {
                for x in 0..tile.cells_x as usize {
                    let cell = tile.cells[z * tile.cells_x as usize + x];
                    if cell.count == 0 {
                        continue;
                    }
                    let mut chosen: Option<(usize, f32)> = None;
                    for layer in 0..cell.count as usize {
                        if cell.is_blocked(layer) {
                            continue;
                        }
                        let height = cell.layers[layer].height;
                        let delta = (height - goal_height).abs();
                        if chosen.map(|(_, best)| delta < best).unwrap_or(true) {
                            chosen = Some((layer, delta));
                        }
                    }
                    let Some((layer, _)) = chosen else {
                        continue;
                    };
                    let height = cell.layers[layer].height;
                    let world = tile.cell_center(x as u16, z as u16);
                    let Some(index) = self.cell_index(Vec3::new(world.x, 0.0, world.z)) else {
                        continue;
                    };
                    if obstacles.is_some_and(|set| {
                        set.query(NavBounds::from_xz(
                            world.x - self.cell_size * 0.5,
                            world.z - self.cell_size * 0.5,
                            world.x + self.cell_size * 0.5,
                            world.z + self.cell_size * 0.5,
                        ))
                        .iter()
                        .any(|obstacle| obstacle.blocks_surface(height, nav.profile.height))
                    }) {
                        continue;
                    }
                    self.walkable[index] = true;
                    self.heights[index] = height;
                    self.multipliers[index] = (nav.settings.area_cost(cell.layers[layer].area_id)
                        * 1000.0)
                        .round()
                        .max(1.0) as u32;
                }
            }
            let _ = coord;
        }
    }

    fn fill_by_sampling(
        &mut self,
        nav: &NavMesh,
        goal_height: f32,
        obstacles: Option<&ObstacleSet>,
        options: &FlowFieldOptions,
    ) {
        let obstacles = obstacles.filter(|_| options.respect_obstacles);
        for z in 0..self.cells_z {
            for x in 0..self.cells_x {
                let index = z as usize * self.cells_x as usize + x as usize;
                let center = self.cell_center(index);
                let probe = Vec3::new(center.x, goal_height, center.z);
                let Some(point) = nav.nearest_point(probe, self.cell_size.max(1.0) * 1.5) else {
                    continue;
                };
                if (xz(point.position) - xz(probe)).length() > self.cell_size.max(1.0) * 1.5 {
                    continue;
                }
                if obstacles.is_some_and(|set| {
                    set.query(NavBounds::from_xz(
                        center.x - self.cell_size * 0.5,
                        center.z - self.cell_size * 0.5,
                        center.x + self.cell_size * 0.5,
                        center.z + self.cell_size * 0.5,
                    ))
                    .iter()
                    .any(|obstacle| obstacle.blocks_surface(point.position.y, nav.profile.height))
                }) {
                    continue;
                }
                self.walkable[index] = true;
                self.heights[index] = point.position.y;
                self.multipliers[index] = nav
                    .polygon(point.poly)
                    .map(|poly| (poly.cost_multiplier * 1000.0).round().max(1.0) as u32)
                    .unwrap_or(CARDINAL_COST);
            }
        }
    }

    fn integrate(&mut self, max_cost: f32) {
        let max_cost = if max_cost.is_finite() && max_cost > 0.0 {
            (max_cost * 1000.0) as u32
        } else {
            u32::MAX
        };
        let mut heap: BinaryHeap<Reverse<QueueEntry>> = BinaryHeap::new();
        for (index, cost) in self.costs.iter().enumerate() {
            if *cost == 0 {
                heap.push(Reverse(QueueEntry {
                    cost: 0,
                    index: index as u32,
                }));
            }
        }
        if self.cells_x == 0 || self.cells_z == 0 {
            return;
        }
        while let Some(Reverse(entry)) = heap.pop() {
            let index = entry.index as usize;
            if entry.cost != self.costs[index] {
                continue;
            }
            if entry.cost > max_cost {
                continue;
            }
            let (x, z) = self.cell_coords(index);
            for (dx, dz, base, diagonal) in NEIGHBOURS {
                let nx = x as i32 + dx;
                let nz = z as i32 + dz;
                if nx < 0 || nz < 0 || nx >= self.cells_x as i32 || nz >= self.cells_z as i32 {
                    continue;
                }
                let neighbour = nz as usize * self.cells_x as usize + nx as usize;
                if !self.walkable[neighbour] {
                    continue;
                }
                if diagonal {
                    let side_a = z as usize * self.cells_x as usize + nx as usize;
                    let side_b = nz as usize * self.cells_x as usize + x as usize;
                    if !self.walkable[side_a] || !self.walkable[side_b] {
                        continue;
                    }
                }
                let step = ((base as u64 * self.multipliers[neighbour] as u64) / 1000) as u32;
                let candidate = entry.cost.saturating_add(step.max(1));
                if candidate < self.costs[neighbour] {
                    self.costs[neighbour] = candidate;
                    heap.push(Reverse(QueueEntry {
                        cost: candidate,
                        index: neighbour as u32,
                    }));
                }
            }
        }
    }

    fn build_directions(&mut self) {
        for index in 0..self.costs.len() {
            if !self.walkable[index] || self.costs[index] == FLOW_INF || self.costs[index] == 0 {
                continue;
            }
            let (x, z) = self.cell_coords(index);
            let mut best: Option<(u32, Vec3)> = None;
            for (dx, dz, _, diagonal) in NEIGHBOURS {
                let nx = x as i32 + dx;
                let nz = z as i32 + dz;
                if nx < 0 || nz < 0 || nx >= self.cells_x as i32 || nz >= self.cells_z as i32 {
                    continue;
                }
                let neighbour = nz as usize * self.cells_x as usize + nx as usize;
                if !self.walkable[neighbour] || self.costs[neighbour] >= self.costs[index] {
                    continue;
                }
                if diagonal {
                    let side_a = z as usize * self.cells_x as usize + nx as usize;
                    let side_b = nz as usize * self.cells_x as usize + x as usize;
                    if !self.walkable[side_a] || !self.walkable[side_b] {
                        continue;
                    }
                }
                let normalized = safe_normalize(Vec2::new(dx as f32, dz as f32));
                let direction = Vec3::new(normalized.x, 0.0, normalized.y);
                let better = best
                    .map(|(cost, _)| self.costs[neighbour] < cost)
                    .unwrap_or(true);
                if better {
                    best = Some((self.costs[neighbour], direction));
                }
            }
            if let Some((_, direction)) = best {
                self.directions[index] = direction;
            }
        }
    }

    pub fn cell_index(&self, position: Vec3) -> Option<usize> {
        if position.x < self.bounds.min.x || position.z < self.bounds.min.z {
            return None;
        }
        let x = ((position.x - self.bounds.min.x) / self.cell_size).floor() as i32;
        let z = ((position.z - self.bounds.min.z) / self.cell_size).floor() as i32;
        if x < 0 || z < 0 || x >= self.cells_x as i32 || z >= self.cells_z as i32 {
            return None;
        }
        Some(z as usize * self.cells_x as usize + x as usize)
    }

    pub fn cell_coords(&self, index: usize) -> (u32, u32) {
        (
            (index % self.cells_x as usize) as u32,
            (index / self.cells_x as usize) as u32,
        )
    }

    pub fn cell_center(&self, index: usize) -> Vec3 {
        let (x, z) = self.cell_coords(index);
        Vec3::new(
            self.bounds.min.x + (x as f32 + 0.5) * self.cell_size,
            self.heights.get(index).copied().unwrap_or(0.0),
            self.bounds.min.z + (z as f32 + 0.5) * self.cell_size,
        )
    }

    fn nearest_walkable_cell(&self, index: usize, radius: i32) -> Option<usize> {
        if self.walkable.get(index).copied().unwrap_or(false) {
            return Some(index);
        }
        let (x, z) = self.cell_coords(index);
        for ring in 1..=radius.max(0) {
            for dz in -ring..=ring {
                for dx in -ring..=ring {
                    if dx.abs() != ring && dz.abs() != ring {
                        continue;
                    }
                    let nx = x as i32 + dx;
                    let nz = z as i32 + dz;
                    if nx < 0 || nz < 0 || nx >= self.cells_x as i32 || nz >= self.cells_z as i32 {
                        continue;
                    }
                    let candidate = nz as usize * self.cells_x as usize + nx as usize;
                    if self.walkable[candidate] {
                        return Some(candidate);
                    }
                }
            }
        }
        None
    }

    pub fn cost_at(&self, position: Vec3) -> Option<f32> {
        let index = self.cell_index(position)?;
        let cost = *self.costs.get(index)?;
        if cost == FLOW_INF {
            None
        } else {
            Some(cost as f32 / 1000.0)
        }
    }

    pub fn direction_at(&self, position: Vec3) -> Option<Vec3> {
        let index = self.cell_index(position)?;
        if !self.walkable.get(index).copied().unwrap_or(false) {
            return None;
        }
        let direction = *self.directions.get(index)?;
        if direction.length_squared() <= 1.0e-12 {
            None
        } else {
            Some(direction)
        }
    }

    pub fn sample_velocity(&self, position: Vec3, speed: f32) -> Option<Vec3> {
        self.direction_at(position)
            .map(|direction| direction * speed.max(0.0))
    }

    pub fn reachable_cells(&self) -> usize {
        self.costs.iter().filter(|cost| **cost != FLOW_INF).count()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FlowFieldSet {
    fields: BTreeMap<FlowFieldId, FlowField>,
    next_id: u64,
}

impl FlowFieldSet {
    pub fn new() -> Self {
        Self {
            fields: BTreeMap::new(),
            next_id: 1,
        }
    }

    pub fn build(
        &mut self,
        nav: &NavMesh,
        obstacles: Option<&ObstacleSet>,
        goals: &[Vec3],
        options: &FlowFieldOptions,
    ) -> NavResult<FlowFieldId> {
        let id = FlowFieldId(self.next_id);
        let field = FlowField::build(id, nav, obstacles, goals, options)?;
        self.next_id += 1;
        self.fields.insert(id, field);
        Ok(id)
    }

    pub fn replace(
        &mut self,
        id: FlowFieldId,
        nav: &NavMesh,
        obstacles: Option<&ObstacleSet>,
        goals: &[Vec3],
        options: &FlowFieldOptions,
    ) -> NavResult<()> {
        let field = FlowField::build(id, nav, obstacles, goals, options)?;
        self.fields.insert(id, field);
        Ok(())
    }

    pub fn get(&self, id: FlowFieldId) -> Option<&FlowField> {
        self.fields.get(&id)
    }

    pub fn remove(&mut self, id: FlowFieldId) -> Option<FlowField> {
        self.fields.remove(&id)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&FlowFieldId, &FlowField)> {
        self.fields.iter()
    }

    pub fn len(&self) -> usize {
        self.fields.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    pub fn sample_velocity(&self, id: FlowFieldId, position: Vec3, speed: f32) -> Option<Vec3> {
        self.fields
            .get(&id)
            .and_then(|field| field.sample_velocity(position, speed))
    }
}

const NEIGHBOURS: [(i32, i32, u32, bool); 8] = [
    (-1, 0, CARDINAL_COST, false),
    (1, 0, CARDINAL_COST, false),
    (0, -1, CARDINAL_COST, false),
    (0, 1, CARDINAL_COST, false),
    (-1, -1, DIAGONAL_COST, true),
    (1, -1, DIAGONAL_COST, true),
    (-1, 1, DIAGONAL_COST, true),
    (1, 1, DIAGONAL_COST, true),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bake::bake;
    use crate::config::{AgentProfile, BakeSettings, NavProfileId};
    use crate::mesh::NavSourceGeometry;

    fn setup(plane: f32) -> (NavMesh, NavProfileId) {
        let settings = BakeSettings::new(0.5, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, plane, plane);
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        (data.mesh(profile.id).unwrap().clone(), profile.id)
    }

    #[test]
    fn directions_point_toward_shared_goal() {
        let (nav, _) = setup(8.0);
        let field = FlowField::build(
            FlowFieldId(1),
            &nav,
            None,
            &[Vec3::new(0.0, 0.0, 0.0)],
            &FlowFieldOptions::default(),
        )
        .unwrap();
        for x in [-5.0, 5.0] {
            for z in [-5.0, 5.0] {
                let position = Vec3::new(x, 0.0, z);
                let direction = field.direction_at(position).expect("direction");
                let to_goal = safe_normalize(xz(Vec3::ZERO - position));
                assert!(
                    xz(direction).dot(to_goal) > 0.3,
                    "direction {direction:?} at {position:?}"
                );
            }
        }
    }

    #[test]
    fn following_the_field_reaches_the_goal() {
        let (nav, _) = setup(8.0);
        let goal = Vec3::new(6.0, 0.0, 6.0);
        let field = FlowField::build(
            FlowFieldId(1),
            &nav,
            None,
            &[goal],
            &FlowFieldOptions::default(),
        )
        .unwrap();
        let mut position = Vec3::new(-6.0, 0.0, -6.0);
        let mut reached = false;
        for _ in 0..600 {
            let Some(velocity) = field.sample_velocity(position, 4.0) else {
                break;
            };
            position += velocity * 0.05;
            if xz(position - goal).length() < 0.75 {
                reached = true;
                break;
            }
        }
        assert!(reached, "agent ended at {position:?}");
    }

    #[test]
    fn unreachable_island_has_no_direction() {
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::new(-5.0, 0.0, 0.0), 2.0, 2.0);
        geometry.add_ground_plane(Vec3::new(5.0, 0.0, 0.0), 2.0, 2.0);
        let settings = BakeSettings::new(0.5, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        let nav = data.mesh(profile.id).unwrap();
        let field = FlowField::build(
            FlowFieldId(1),
            nav,
            None,
            &[Vec3::new(-5.0, 0.0, 0.0)],
            &FlowFieldOptions::default(),
        )
        .unwrap();
        assert!(field.direction_at(Vec3::new(5.0, 0.0, 0.0)).is_none());
        assert_eq!(field.cost_at(Vec3::new(-5.0, 0.0, 0.0)), Some(0.0));
        assert!(field.direction_at(Vec3::new(-5.0, 0.0, 0.0)).is_none());
    }
}
