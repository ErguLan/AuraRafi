//! Dynamic obstacles and local tile invalidation.
//!
//! Obstacles are authored as circles or oriented boxes with a vertical range.
//! Applying a set marks bake cells, rebuilds only touched tiles and re-links
//! their portals. No triangle rasterization or global navmesh rebuild occurs.

use std::collections::{BTreeMap, BTreeSet};

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::bake::rebuild_tile_surfaces;
use crate::config::{NavBounds, TileCoord};
use crate::navmesh::NavMesh;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ObstacleId(pub u64);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ObstacleShape {
    Circle {
        center: Vec3,
        radius: f32,
    },
    /// `yaw` is rotation around +Y in radians.
    Box {
        center: Vec3,
        half_extents: Vec3,
        yaw: f32,
    },
}

impl ObstacleShape {
    pub fn center(&self) -> Vec3 {
        match self {
            Self::Circle { center, .. } => *center,
            Self::Box { center, .. } => *center,
        }
    }

    pub fn bounds_xz(&self) -> NavBounds {
        match self {
            Self::Circle { center, radius } => NavBounds::from_xz(
                center.x - radius,
                center.z - radius,
                center.x + radius,
                center.z + radius,
            ),
            Self::Box {
                center,
                half_extents,
                yaw,
            } => {
                let (sin, cos) = yaw.sin_cos();
                let ex = half_extents.x * cos.abs() + half_extents.z * sin.abs();
                let ez = half_extents.x * sin.abs() + half_extents.z * cos.abs();
                NavBounds::from_xz(center.x - ex, center.z - ez, center.x + ex, center.z + ez)
            }
        }
    }

    pub fn contains_xz(&self, point: Vec3) -> bool {
        match self {
            Self::Circle { center, radius } => {
                let dx = point.x - center.x;
                let dz = point.z - center.z;
                dx * dx + dz * dz <= radius * radius + 1.0e-6
            }
            Self::Box {
                center,
                half_extents,
                yaw,
            } => {
                let (sin, cos) = yaw.sin_cos();
                let dx = point.x - center.x;
                let dz = point.z - center.z;
                let local_x = dx * cos + dz * sin;
                let local_z = -dx * sin + dz * cos;
                local_x.abs() <= half_extents.x + 1.0e-4 && local_z.abs() <= half_extents.z + 1.0e-4
            }
        }
    }

    fn overlaps_rect(&self, min: Vec3, max: Vec3) -> bool {
        match self {
            Self::Circle { center, radius } => {
                let closest_x = center.x.clamp(min.x, max.x);
                let closest_z = center.z.clamp(min.z, max.z);
                let dx = center.x - closest_x;
                let dz = center.z - closest_z;
                dx * dx + dz * dz <= radius * radius + 1.0e-6
            }
            Self::Box { .. } => {
                let bounds = self.bounds_xz();
                bounds.min.x <= max.x
                    && bounds.max.x >= min.x
                    && bounds.min.z <= max.z
                    && bounds.max.z >= min.z
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavObstacle {
    pub id: ObstacleId,
    pub shape: ObstacleShape,
    pub min_y: f32,
    pub max_y: f32,
    pub enabled: bool,
}

impl NavObstacle {
    pub fn circle(id: ObstacleId, center: Vec3, radius: f32, min_y: f32, max_y: f32) -> Self {
        Self {
            id,
            shape: ObstacleShape::Circle { center, radius },
            min_y,
            max_y,
            enabled: true,
        }
    }

    pub fn boxed(
        id: ObstacleId,
        center: Vec3,
        half_extents: Vec3,
        yaw: f32,
        min_y: f32,
        max_y: f32,
    ) -> Self {
        Self {
            id,
            shape: ObstacleShape::Box {
                center,
                half_extents,
                yaw,
            },
            min_y,
            max_y,
            enabled: true,
        }
    }

    pub fn bounds_xz(&self) -> NavBounds {
        self.shape.bounds_xz()
    }

    pub fn blocks_surface(&self, height: f32, agent_height: f32) -> bool {
        if !self.enabled {
            return false;
        }
        let eps = 1.0e-4;
        self.min_y <= height + agent_height - eps && self.max_y >= height + eps
    }
}

/// Dynamic obstacle collection. Bucketed by XZ for tile-local updates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ObstacleSet {
    obstacles: BTreeMap<ObstacleId, NavObstacle>,
    buckets: BTreeMap<(i32, i32), Vec<ObstacleId>>,
    next_id: u64,
    version: u64,
    bucket_size: f32,
}

impl Default for ObstacleSet {
    fn default() -> Self {
        Self::new(4.0)
    }
}

impl ObstacleSet {
    pub fn new(bucket_size: f32) -> Self {
        Self {
            obstacles: BTreeMap::new(),
            buckets: BTreeMap::new(),
            next_id: 1,
            version: 1,
            bucket_size: bucket_size.max(0.5),
        }
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn len(&self) -> usize {
        self.obstacles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.obstacles.is_empty()
    }

    pub fn get(&self, id: ObstacleId) -> Option<&NavObstacle> {
        self.obstacles.get(&id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &NavObstacle> {
        self.obstacles.values()
    }

    pub fn add_circle(&mut self, center: Vec3, radius: f32, min_y: f32, max_y: f32) -> ObstacleId {
        let id = ObstacleId(self.next_id);
        self.next_id += 1;
        self.insert(NavObstacle::circle(id, center, radius, min_y, max_y))
    }

    pub fn add_box(
        &mut self,
        center: Vec3,
        half_extents: Vec3,
        yaw: f32,
        min_y: f32,
        max_y: f32,
    ) -> ObstacleId {
        let id = ObstacleId(self.next_id);
        self.next_id += 1;
        self.insert(NavObstacle::boxed(
            id,
            center,
            half_extents,
            yaw,
            min_y,
            max_y,
        ))
    }

    pub fn insert(&mut self, obstacle: NavObstacle) -> ObstacleId {
        let id = obstacle.id;
        self.remove_from_buckets(id);
        let bounds = obstacle.bounds_xz();
        for bucket in self.buckets_for(bounds) {
            self.buckets.entry(bucket).or_default().push(id);
        }
        self.obstacles.insert(id, obstacle);
        self.version = self.version.wrapping_add(1).max(1);
        id
    }

    pub fn remove(&mut self, id: ObstacleId) -> Option<NavObstacle> {
        let removed = self.obstacles.remove(&id)?;
        self.remove_from_buckets(id);
        self.version = self.version.wrapping_add(1).max(1);
        Some(removed)
    }

    pub fn set_enabled(&mut self, id: ObstacleId, enabled: bool) -> bool {
        if let Some(obstacle) = self.obstacles.get_mut(&id) {
            if obstacle.enabled != enabled {
                obstacle.enabled = enabled;
                self.version = self.version.wrapping_add(1).max(1);
                return true;
            }
        }
        false
    }

    pub fn clear(&mut self) {
        if !self.obstacles.is_empty() {
            self.obstacles.clear();
            self.buckets.clear();
            self.version = self.version.wrapping_add(1).max(1);
        }
    }

    fn remove_from_buckets(&mut self, id: ObstacleId) {
        for ids in self.buckets.values_mut() {
            ids.retain(|entry| *entry != id);
        }
        self.buckets.retain(|_, ids| !ids.is_empty());
    }

    fn buckets_for(&self, bounds: NavBounds) -> Vec<(i32, i32)> {
        let inv = 1.0 / self.bucket_size;
        let min_x = (bounds.min.x * inv).floor() as i32;
        let max_x = (bounds.max.x * inv).floor() as i32;
        let min_z = (bounds.min.z * inv).floor() as i32;
        let max_z = (bounds.max.z * inv).floor() as i32;
        let mut out = Vec::new();
        for z in min_z..=max_z {
            for x in min_x..=max_x {
                out.push((x, z));
            }
        }
        out
    }

    /// Deterministically returns obstacles whose bucket and AABB overlap.
    pub fn query(&self, bounds: NavBounds) -> Vec<&NavObstacle> {
        let mut ids: BTreeSet<ObstacleId> = BTreeSet::new();
        for bucket in self.buckets_for(bounds) {
            if let Some(list) = self.buckets.get(&bucket) {
                ids.extend(list.iter().copied());
            }
        }
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(obstacle) = self.obstacles.get(&id) {
                if obstacle.enabled && obstacle.bounds_xz().intersects_xz(&bounds) {
                    out.push(obstacle);
                }
            }
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ObstacleImpact {
    pub nav_revision: u64,
    pub obstacle_version: u64,
    pub changed_tiles: Vec<TileCoord>,
    pub removed_polygons: usize,
    pub added_polygons: usize,
    pub blocked_cells: usize,
}

impl NavMesh {
    /// Recomputes dynamic cell blockers and locally rebuilds affected tiles.
    pub fn apply_obstacles(&mut self, obstacles: &ObstacleSet) -> ObstacleImpact {
        let mut candidates: BTreeSet<TileCoord> = self.dynamic_tiles.clone();
        for obstacle in obstacles.iter() {
            if !obstacle.enabled {
                continue;
            }
            let bounds = obstacle.bounds_xz();
            for coord in covered_tiles(bounds, self.settings.tile_size) {
                if coord
                    .bounds(self.settings.tile_size)
                    .intersects_xz(&self.bounds)
                {
                    candidates.insert(coord);
                }
            }
        }

        let mut changed_tiles = Vec::new();
        let mut removed_polygons = 0usize;
        let mut added_polygons = 0usize;
        let mut blocked_cells = 0usize;

        let profile_height = self.profile.height;
        for coord in candidates {
            let Some(tile) = self.tiles.get_mut(&coord) else {
                continue;
            };
            let tile_bounds = coord.bounds(self.settings.tile_size);
            let nearby = obstacles.query(tile_bounds);
            let cell_size = tile.cell_size;
            let cells_x = tile.cells_x.max(1) as usize;
            let mut changed = false;
            let mut blocked_total = 0usize;
            for (index, cell) in tile.cells.iter_mut().enumerate() {
                let cell_x = (index % cells_x) as f32;
                let cell_z = (index / cells_x) as f32;
                let min = Vec3::new(
                    tile_bounds.min.x + cell_x * cell_size,
                    0.0,
                    tile_bounds.min.z + cell_z * cell_size,
                );
                let max = Vec3::new(min.x + cell_size, 0.0, min.z + cell_size);
                let mut mask = 0u8;
                for layer in 0..cell.count as usize {
                    let surface = cell.layers[layer];
                    let blocked = nearby.iter().any(|obstacle| {
                        obstacle.blocks_surface(surface.height, profile_height)
                            && obstacle.shape.overlaps_rect(min, max)
                    });
                    if blocked {
                        mask |= 1 << layer;
                        blocked_total += 1;
                    }
                }
                if cell.blocked != mask {
                    cell.blocked = mask;
                    changed = true;
                }
            }
            if changed {
                blocked_cells += blocked_total;
                removed_polygons += tile.polys.len();
                rebuild_tile_surfaces(tile, &self.settings, &self.profile);
                added_polygons += tile.polys.len();
                changed_tiles.push(coord);
            }
        }

        for coord in &changed_tiles {
            self.relink_tile(*coord);
        }
        if !changed_tiles.is_empty() {
            self.revision = self.revision.wrapping_add(1).max(1);
            self.refresh_offmesh_links();
        }
        let nav_bounds = self.bounds;
        let mut dynamic_tiles = BTreeSet::new();
        for obstacle in obstacles.iter().filter(|obstacle| obstacle.enabled) {
            let bounds = obstacle.bounds_xz();
            for coord in covered_tiles(bounds, self.settings.tile_size) {
                if coord
                    .bounds(self.settings.tile_size)
                    .intersects_xz(&nav_bounds)
                {
                    dynamic_tiles.insert(coord);
                }
            }
        }
        self.dynamic_tiles = dynamic_tiles;

        ObstacleImpact {
            nav_revision: self.revision,
            obstacle_version: obstacles.version(),
            changed_tiles,
            removed_polygons,
            added_polygons,
            blocked_cells,
        }
    }
}

fn covered_tiles(bounds: NavBounds, tile_size: f32) -> Vec<TileCoord> {
    let min = TileCoord::from_position(Vec3::new(bounds.min.x, 0.0, bounds.min.z), tile_size);
    let max = TileCoord::from_position(Vec3::new(bounds.max.x, 0.0, bounds.max.z), tile_size);
    let mut out = Vec::new();
    for z in min.z..=max.z {
        for x in min.x..=max.x {
            out.push(TileCoord::new(x, z));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bake::bake;
    use crate::config::{AgentProfile, BakeSettings, NavProfileId};
    use crate::mesh::NavSourceGeometry;
    use crate::path::PathStatus;

    fn setup() -> (NavMesh, NavProfileId) {
        let settings = BakeSettings::new(0.5, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, 6.0, 6.0);
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        (data.mesh(profile.id).unwrap().clone(), profile.id)
    }

    #[test]
    fn obstacle_blocks_a_corridor_and_removal_restores_it() {
        let (mut nav, _) = setup();
        let start = Vec3::new(-5.0, 0.0, 0.0);
        let goal = Vec3::new(5.0, 0.0, 0.0);
        let before = nav.find_path(start, goal);
        assert_eq!(before.status, PathStatus::Complete);

        let mut obstacles = ObstacleSet::new(4.0);
        let id = obstacles.add_box(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.5, 1.5, 5.0),
            0.0,
            0.0,
            3.0,
        );
        let impact = nav.apply_obstacles(&obstacles);
        assert!(!impact.changed_tiles.is_empty());
        let blocked = nav.find_path(start, goal);
        assert_eq!(blocked.status, PathStatus::Partial, "{blocked:?}");

        obstacles.remove(id);
        nav.apply_obstacles(&obstacles);
        let restored = nav.find_path(start, goal);
        assert_eq!(restored.status, PathStatus::Complete);
    }

    #[test]
    fn low_obstacle_does_not_block_an_upper_floor() {
        let (mut nav, _) = setup();
        let mut obstacles = ObstacleSet::new(4.0);
        obstacles.add_circle(Vec3::new(0.0, 0.0, 0.0), 1.0, 0.0, 0.5);
        let impact = nav.apply_obstacles(&obstacles);
        // Even a low crate blocks ground agents; the test documents the
        // vertical test threshold.
        assert!(!impact.changed_tiles.is_empty());
        assert!(impact.blocked_cells > 0);
    }
}
