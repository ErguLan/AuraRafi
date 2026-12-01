//! Tile streaming without re-baking.
//!
//! The manager owns a live [`NavMesh`] and a set of baked tiles. Loading inserts
//! one tile; unloading removes one tile. Border gates are re-paired only for the
//! affected coordinate, so the rest of the world keeps its polygons, portals and
//! revision-independent data untouched.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::config::TileCoord;
use crate::navmesh::{NavMesh, NavTile};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TileState {
    Unloaded,
    Queued,
    Loading,
    Loaded,
    Unloading,
    Failed,
}

impl TileState {
    pub fn is_loaded(self) -> bool {
        self == Self::Loaded
    }

    pub fn is_pending(self) -> bool {
        matches!(self, Self::Queued | Self::Loading | Self::Unloading)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TileStatus {
    pub coord: TileCoord,
    pub state: TileState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamBudget {
    /// Load and unload operations per tick.
    pub max_tile_operations: usize,
}

impl Default for StreamBudget {
    fn default() -> Self {
        Self {
            max_tile_operations: 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum StreamEvent {
    Loaded(TileCoord),
    Unloaded(TileCoord),
    LoadFailed(TileCoord),
    UnloadSkipped(TileCoord),
}

/// Streaming state for one agent profile's navmesh.
#[derive(Clone, Debug)]
pub struct StreamingManager {
    nav: NavMesh,
    baked: BTreeMap<TileCoord, NavTile>,
    desired: BTreeSet<TileCoord>,
    states: BTreeMap<TileCoord, TileState>,
    load_queue: VecDeque<TileCoord>,
    unload_queue: VecDeque<TileCoord>,
    budget: StreamBudget,
    loaded_this_tick: Vec<TileCoord>,
    unloaded_this_tick: Vec<TileCoord>,
}

impl StreamingManager {
    /// `baked` must contain every tile that can ever be loaded. Tiles already in
    /// `nav` start as loaded.
    pub fn new(nav: NavMesh, baked: Vec<NavTile>, budget: StreamBudget) -> Self {
        let baked: BTreeMap<TileCoord, NavTile> =
            baked.into_iter().map(|tile| (tile.coord, tile)).collect();
        let mut states = BTreeMap::new();
        for coord in baked.keys() {
            states.insert(
                *coord,
                if nav.tiles.contains_key(coord) {
                    TileState::Loaded
                } else {
                    TileState::Unloaded
                },
            );
        }
        let desired: BTreeSet<TileCoord> = nav.tiles.keys().copied().collect();
        Self {
            nav,
            baked,
            desired,
            states,
            load_queue: VecDeque::new(),
            unload_queue: VecDeque::new(),
            budget,
            loaded_this_tick: Vec::new(),
            unloaded_this_tick: Vec::new(),
        }
    }

    pub fn nav(&self) -> &NavMesh {
        &self.nav
    }

    pub fn nav_mut(&mut self) -> &mut NavMesh {
        &mut self.nav
    }

    pub fn into_nav(self) -> NavMesh {
        self.nav
    }

    pub fn budget(&self) -> StreamBudget {
        self.budget
    }

    pub fn set_budget(&mut self, budget: StreamBudget) {
        self.budget = budget;
    }

    pub fn baked_tile(&self, coord: TileCoord) -> Option<&NavTile> {
        self.baked.get(&coord)
    }

    pub fn state(&self, coord: TileCoord) -> TileState {
        self.states
            .get(&coord)
            .copied()
            .unwrap_or(TileState::Unloaded)
    }

    pub fn is_loaded(&self, coord: TileCoord) -> bool {
        self.nav.tiles.contains_key(&coord)
    }

    pub fn desired_tiles(&self) -> &BTreeSet<TileCoord> {
        &self.desired
    }

    pub fn statuses(&self) -> Vec<TileStatus> {
        self.states
            .iter()
            .map(|(coord, state)| TileStatus {
                coord: *coord,
                state: *state,
            })
            .collect()
    }

    pub fn pending_operations(&self) -> usize {
        self.load_queue.len() + self.unload_queue.len()
    }

    /// Requests a desired set of tiles. The queue diff is applied over the next
    /// ticks according to the budget.
    pub fn set_desired_tiles(&mut self, tiles: impl IntoIterator<Item = TileCoord>) {
        let desired: BTreeSet<TileCoord> = tiles.into_iter().collect();
        let remove: Vec<TileCoord> = self.desired.difference(&desired).copied().collect();
        let add: Vec<TileCoord> = desired.difference(&self.desired).copied().collect();
        self.desired = desired.clone();

        for coord in remove {
            if self.nav.tiles.contains_key(&coord) {
                self.unload_queue.push_back(coord);
                self.states.insert(coord, TileState::Unloading);
            }
        }
        for coord in add {
            if self.nav.tiles.contains_key(&coord) {
                self.states.insert(coord, TileState::Loaded);
                continue;
            }
            self.load_queue.push_back(coord);
            self.states.insert(
                coord,
                if self.baked.contains_key(&coord) {
                    TileState::Queued
                } else {
                    TileState::Failed
                },
            );
        }
        self.load_queue.retain(|coord| desired.contains(coord));
        self.unload_queue.retain(|coord| !desired.contains(coord));
    }

    pub fn request_load(&mut self, coord: TileCoord) {
        let mut next = self.desired.clone();
        next.insert(coord);
        self.set_desired_tiles(next);
    }

    pub fn request_unload(&mut self, coord: TileCoord) {
        let mut next = self.desired.clone();
        next.remove(&coord);
        self.set_desired_tiles(next);
    }

    /// Applies up to `budget.max_tile_operations` operations. Unloads run
    /// first so cross-tile links to removed tiles disappear before new ones are
    /// inserted.
    pub fn tick(&mut self) -> Vec<StreamEvent> {
        self.loaded_this_tick.clear();
        self.unloaded_this_tick.clear();
        let mut events = Vec::new();
        let mut operations = 0usize;

        while operations < self.budget.max_tile_operations {
            let Some(coord) = self.unload_queue.pop_front() else {
                break;
            };
            operations += 1;
            self.states.insert(coord, TileState::Unloading);
            if self.nav.remove_tile(coord).is_some() {
                self.states.insert(coord, TileState::Unloaded);
                self.unloaded_this_tick.push(coord);
                events.push(StreamEvent::Unloaded(coord));
            } else {
                self.states.insert(coord, TileState::Unloaded);
                events.push(StreamEvent::UnloadSkipped(coord));
            }
        }

        while operations < self.budget.max_tile_operations {
            let Some(coord) = self.load_queue.pop_front() else {
                break;
            };
            operations += 1;
            if self.nav.tiles.contains_key(&coord) {
                self.states.insert(coord, TileState::Loaded);
                continue;
            }
            let Some(tile) = self.baked.get(&coord).cloned() else {
                self.states.insert(coord, TileState::Failed);
                events.push(StreamEvent::LoadFailed(coord));
                continue;
            };
            self.states.insert(coord, TileState::Loading);
            let inserted = self.nav.insert_tile(tile);
            if inserted {
                self.states.insert(coord, TileState::Loaded);
                self.loaded_this_tick.push(coord);
                events.push(StreamEvent::Loaded(coord));
            } else {
                self.states.insert(coord, TileState::Failed);
                events.push(StreamEvent::LoadFailed(coord));
            }
        }

        events
    }

    /// Loads or unloads until the queue is empty. Useful for tools and tests;
    /// runtime code should use [`Self::tick`].
    pub fn settle(&mut self) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        let old_budget = self.budget;
        self.budget.max_tile_operations = usize::MAX;
        loop {
            let batch = self.tick();
            if batch.is_empty() {
                break;
            }
            events.extend(batch);
            if self.pending_operations() == 0 {
                break;
            }
        }
        self.budget = old_budget;
        events
    }

    pub fn loaded_this_tick(&self) -> &[TileCoord] {
        &self.loaded_this_tick
    }

    pub fn unloaded_this_tick(&self) -> &[TileCoord] {
        &self.unloaded_this_tick
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bake::bake;
    use crate::config::{AgentProfile, BakeSettings, NavProfileId};
    use crate::mesh::NavSourceGeometry;
    use crate::path::{PathOptions, PathStatus};
    use glam::Vec3;

    fn setup() -> (NavMesh, Vec<NavTile>, AgentProfile) {
        let settings = BakeSettings::new(0.5, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, 8.0, 8.0);
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        let nav = data.mesh(profile.id).unwrap().clone();
        let tiles = nav.tiles.values().cloned().collect();
        (nav, tiles, profile)
    }

    #[test]
    fn unload_then_reload_preserves_links() {
        let (nav, tiles, _) = setup();
        let original_portals = nav.portals.len();
        let original_polygons = nav.debug_polygon_count();
        let untouched = *nav.tiles.keys().next().unwrap();
        let untouched_polys = nav.tiles.get(&untouched).unwrap().polys.clone();
        let crossing = (*nav.tiles.keys().last().unwrap()).bounds(4.0).center();
        let start = Vec3::new(-6.0, 0.0, -6.0);
        let goal = Vec3::new(6.0, 0.0, 6.0);
        let options = PathOptions {
            snap_distance: 0.8,
            ..PathOptions::default()
        };
        assert_eq!(
            nav.find_path_with(start, goal, &options).status,
            PathStatus::Complete
        );

        let mut manager = StreamingManager::new(
            nav,
            tiles,
            StreamBudget {
                max_tile_operations: 1,
            },
        );
        // Remove one tile that the path needs.
        let tile_coord = TileCoord::from_position(crossing, 4.0);
        manager.request_unload(tile_coord);
        manager.settle();
        assert!(!manager.is_loaded(tile_coord));
        let partial = manager.nav().find_path_with(start, goal, &options);
        assert_ne!(partial.status, PathStatus::Complete);

        // Unrelated tile geometry is untouched.
        if untouched != tile_coord {
            assert_eq!(
                manager.nav().tiles.get(&untouched).unwrap().polys,
                untouched_polys
            );
        }

        manager.request_load(tile_coord);
        let events = manager.settle();
        assert!(events
            .iter()
            .any(|event| *event == StreamEvent::Loaded(tile_coord)));
        assert_eq!(
            manager.nav().find_path_with(start, goal, &options).status,
            PathStatus::Complete
        );
        assert_eq!(manager.nav().portals.len(), original_portals);
        assert_eq!(manager.nav().debug_polygon_count(), original_polygons);
    }

    #[test]
    fn budget_is_respected() {
        let (nav, tiles, _) = setup();
        let coords: Vec<TileCoord> = tiles.iter().map(|tile| tile.coord).collect();
        let mut manager = StreamingManager::new(
            nav,
            tiles,
            StreamBudget {
                max_tile_operations: 1,
            },
        );
        manager.set_desired_tiles(Vec::new());
        let mut ticks = 0;
        while manager.pending_operations() > 0 {
            manager.tick();
            ticks += 1;
            assert!(ticks < 100);
        }
        assert_eq!(ticks, coords.len());
        assert!(manager.nav().tiles.is_empty());
    }

    #[test]
    fn missing_baked_tile_fails_cleanly() {
        let (nav, tiles, _) = setup();
        let missing = TileCoord::new(99, 99);
        let mut manager = StreamingManager::new(nav, tiles, StreamBudget::default());
        manager.request_load(missing);
        let events = manager.settle();
        assert!(events
            .iter()
            .any(|event| *event == StreamEvent::LoadFailed(missing)));
        assert_eq!(manager.state(missing), TileState::Failed);
    }
}
