//! Runtime navmesh data, tile storage, point queries and live tile edits.
//!
//! The navmesh is a set of axis-aligned convex quads produced by the baker.
//! Every tile owns its polygons and internal portals; border portals are
//! rebuilt only for the tile that changed. Loading or unloading a tile never
//! re-bakes or rescans unrelated geometry.

use std::collections::BTreeMap;

use glam::Vec3;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::config::{
    AgentProfile, BakeSettings, BorderGate, NavBounds, PolyFlags, PolyRef, TileCoord, TileSide,
    MAX_SURFACE_LAYERS,
};
use crate::math::{
    closest_point_on_polygon_xz, point_in_polygon_xz, polygon_area_xz, polygon_centroid_xz, xz,
};

/// One walkable surface inside a bake cell.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellLayer {
    pub height: f32,
    pub area_id: u32,
    /// Connected upward-surface group from the bake. Two cells in the same
    /// group may follow a slope; different groups must respect step height.
    pub surface: u32,
}

impl CellLayer {
    pub const EMPTY: Self = Self {
        // Unused layer slots are guarded by `TileCell::count`; keep the value
        // finite so JSON persistence never emits `null` for an f32.
        height: 0.0,
        area_id: 0,
        surface: u32::MAX,
    };
}

/// Bake cells are retained for local rebuilds (dynamic obstacles) and debug
/// overlays. `blocked` is a per-layer mask set by [`crate::obstacles`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TileCell {
    pub layers: [CellLayer; MAX_SURFACE_LAYERS],
    pub count: u8,
    pub blocked: u8,
}

impl Default for TileCell {
    fn default() -> Self {
        Self {
            layers: [CellLayer::EMPTY; MAX_SURFACE_LAYERS],
            count: 0,
            blocked: 0,
        }
    }
}

impl TileCell {
    pub fn layer(&self, index: usize) -> Option<CellLayer> {
        if index < self.count as usize && index < MAX_SURFACE_LAYERS {
            Some(self.layers[index])
        } else {
            None
        }
    }

    pub fn is_blocked(&self, layer: usize) -> bool {
        self.blocked & (1 << layer) != 0
    }

    pub fn any_blocked(&self) -> bool {
        self.blocked != 0
    }
}

/// One convex navmesh polygon. Baker output is a quad, but the type accepts
/// arbitrary convex vertices so custom bakers can reuse the query layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavPoly {
    pub vertices: Vec<Vec3>,
    pub center: Vec3,
    pub height: f32,
    pub area_id: u32,
    pub layer: u8,
    pub flags: PolyFlags,
    /// Multiplier applied to traversal cost (area costs, road preference...).
    pub cost_multiplier: f32,
    /// Horizontal area in square world units.
    pub area: f32,
}

impl NavPoly {
    pub fn contains_xz(&self, point: Vec3) -> bool {
        point_in_polygon_xz(xz(point), &self.vertices)
    }

    pub fn clamped_point(&self, point: Vec3) -> Vec3 {
        closest_point_on_polygon_xz(point, &self.vertices)
    }
}

/// Portal owned by one tile. Local polygon indices are converted to
/// [`PolyRef`] when the tile is inserted into a [`NavMesh`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TilePortal {
    pub from: u16,
    pub to: u16,
    pub a: Vec3,
    pub b: Vec3,
}

/// Runtime connection between two polygons.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Portal {
    pub from: PolyRef,
    pub to: PolyRef,
    pub a: Vec3,
    pub b: Vec3,
    pub kind: PortalKind,
    /// Index into [`NavMesh::offmesh_links`] when `kind` is `OffMesh`.
    pub offmesh: Option<usize>,
}

impl Portal {
    pub fn midpoint(&self) -> Vec3 {
        (self.a + self.b) * 0.5
    }

    pub fn width(&self) -> f32 {
        self.a.distance(self.b)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PortalKind {
    /// Internal edge between two polygons of the same tile.
    Polygon,
    /// Edge crossing a tile border.
    Border,
    /// Off-mesh traversal (jump, ladder, door...).
    OffMesh,
}

/// A baked tile. Tiles are self-contained for streaming: inserting one only
/// rebuilds portals that touch its coordinate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavTile {
    pub coord: TileCoord,
    pub bounds: NavBounds,
    pub cell_size: f32,
    pub cells_x: u16,
    pub cells_z: u16,
    pub cells: Vec<TileCell>,
    /// Polygon-to-cell mapping used by point queries. `u16::MAX` is empty.
    pub cell_polys: Vec<[u16; MAX_SURFACE_LAYERS]>,
    pub polys: Vec<NavPoly>,
    pub portals: Vec<TilePortal>,
    pub gates: Vec<BorderGate>,
}

impl NavTile {
    pub fn poly_ref(&self, index: usize) -> PolyRef {
        PolyRef::new(self.coord, index as u32)
    }

    pub fn polygon(&self, index: usize) -> Option<&NavPoly> {
        self.polys.get(index)
    }

    pub fn cell_index(&self, x: u16, z: u16) -> Option<usize> {
        if x < self.cells_x && z < self.cells_z {
            Some(z as usize * self.cells_x as usize + x as usize)
        } else {
            None
        }
    }

    pub fn cell(&self, x: u16, z: u16) -> Option<&TileCell> {
        self.cell_index(x, z)
            .and_then(|index| self.cells.get(index))
    }

    pub fn cell_center(&self, x: u16, z: u16) -> Vec3 {
        Vec3::new(
            self.bounds.min.x + (x as f32 + 0.5) * self.cell_size,
            0.0,
            self.bounds.min.z + (z as f32 + 0.5) * self.cell_size,
        )
    }

    pub fn cell_from_position(&self, position: Vec3) -> Option<(u16, u16)> {
        let fx = (position.x - self.bounds.min.x) / self.cell_size;
        let fz = (position.z - self.bounds.min.z) / self.cell_size;
        if fx < 0.0 || fz < 0.0 {
            return None;
        }
        let x = fx.floor() as i32;
        let z = fz.floor() as i32;
        if x >= self.cells_x as i32 || z >= self.cells_z as i32 {
            return None;
        }
        Some((x as u16, z as u16))
    }

    /// Returns the polygon represented by a local cell and layer.
    pub fn poly_at_cell_layer(&self, cell: usize, layer: usize) -> Option<PolyRef> {
        let map = self.cell_polys.get(cell)?;
        let index = *map.get(layer)?;
        if index == u16::MAX {
            None
        } else {
            Some(self.poly_ref(index as usize))
        }
    }

    pub fn walkable_cell_count(&self) -> usize {
        self.cells
            .iter()
            .filter(|cell| cell.count > 0 && cell.blocked != (1 << cell.count) - 1)
            .count()
    }
}

/// Result of snapping a world position onto the navmesh.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavPoint {
    pub position: Vec3,
    pub poly: PolyRef,
    pub distance: f32,
}

/// One navigation mesh for one agent profile.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NavMesh {
    pub profile: AgentProfile,
    pub settings: BakeSettings,
    #[serde(serialize_with = "serialize_tiles")]
    pub tiles: BTreeMap<TileCoord, NavTile>,
    pub portals: Vec<Portal>,
    pub offmesh_links: Vec<crate::offmesh::NavOffMeshLink>,
    pub bounds: NavBounds,
    /// Monotonically increasing structural revision. Every path records it.
    pub revision: u64,
    #[serde(skip)]
    pub(crate) portal_index: BTreeMap<PolyRef, Vec<usize>>,
    #[serde(skip)]
    pub(crate) offmesh_index: BTreeMap<PolyRef, Vec<usize>>,
    #[serde(skip)]
    pub(crate) dynamic_tiles: std::collections::BTreeSet<TileCoord>,
}

fn serialize_tiles<S>(
    tiles: &BTreeMap<TileCoord, NavTile>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    serializer.collect_seq(tiles.values())
}

#[derive(Deserialize)]
struct NavMeshWire {
    profile: AgentProfile,
    settings: BakeSettings,
    tiles: Vec<NavTile>,
    portals: Vec<Portal>,
    offmesh_links: Vec<crate::offmesh::NavOffMeshLink>,
    bounds: NavBounds,
    revision: u64,
}

impl<'de> Deserialize<'de> for NavMesh {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = NavMeshWire::deserialize(deserializer)?;
        let tiles: BTreeMap<TileCoord, NavTile> = wire
            .tiles
            .into_iter()
            .map(|tile| (tile.coord, tile))
            .collect();
        let mut mesh = Self {
            profile: wire.profile,
            settings: wire.settings,
            tiles,
            portals: wire.portals,
            offmesh_links: wire.offmesh_links,
            bounds: wire.bounds,
            revision: wire.revision.max(1),
            portal_index: BTreeMap::new(),
            offmesh_index: BTreeMap::new(),
            dynamic_tiles: Default::default(),
        };
        mesh.rebuild_indexes();
        Ok(mesh)
    }
}

impl NavMesh {
    /// Creates an empty mesh for a profile. Most hosts use [`crate::bake`]
    /// instead; custom bakers can insert tiles into this container.
    pub fn new(profile: AgentProfile, settings: BakeSettings) -> Self {
        Self {
            profile,
            settings,
            tiles: BTreeMap::new(),
            portals: Vec::new(),
            offmesh_links: Vec::new(),
            bounds: NavBounds::empty(),
            revision: 1,
            portal_index: BTreeMap::new(),
            offmesh_index: BTreeMap::new(),
            dynamic_tiles: Default::default(),
        }
    }

    pub fn tile(&self, coord: TileCoord) -> Option<&NavTile> {
        self.tiles.get(&coord)
    }

    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    pub fn polygon(&self, reference: PolyRef) -> Option<&NavPoly> {
        self.tiles
            .get(&reference.tile)
            .and_then(|tile| tile.polys.get(reference.index as usize))
    }

    pub fn polygon_center(&self, reference: PolyRef) -> Option<Vec3> {
        self.polygon(reference).map(|poly| poly.center)
    }

    pub fn contains_poly(&self, reference: PolyRef) -> bool {
        self.polygon(reference).is_some()
    }

    pub fn tile_at(&self, position: Vec3) -> Option<&NavTile> {
        self.tiles
            .get(&TileCoord::from_position(position, self.settings.tile_size))
    }

    /// Inserts a baked tile. Existing portals touching the tile are rebuilt;
    /// nothing else is re-baked.
    pub fn insert_tile(&mut self, tile: NavTile) -> bool {
        let coord = tile.coord;
        if self.tiles.contains_key(&coord) {
            return false;
        }
        self.bounds = if self.tiles.is_empty() {
            tile.bounds
        } else {
            self.bounds.union(&tile.bounds)
        };
        self.tiles.insert(coord, tile);
        self.revision = self.revision.wrapping_add(1).max(1);
        self.relink_tile(coord);
        true
    }

    /// Removes a tile and all portals attached to it. Neighbouring tiles keep
    /// their geometry and gates intact.
    pub fn remove_tile(&mut self, coord: TileCoord) -> Option<NavTile> {
        let tile = self.tiles.remove(&coord)?;
        self.portals
            .retain(|portal| portal.from.tile != coord && portal.to.tile != coord);
        self.revision = self.revision.wrapping_add(1).max(1);
        self.recompute_bounds();
        self.rebuild_indexes();
        Some(tile)
    }

    /// Rebuilds internal portals for `coord` from its polygons and re-pairs its
    /// border gates with loaded neighbours. Used after a local tile rebuild.
    pub(crate) fn relink_tile(&mut self, coord: TileCoord) {
        self.portals
            .retain(|portal| portal.from.tile != coord && portal.to.tile != coord);

        if let Some(tile) = self.tiles.get(&coord) {
            let mut added = Vec::with_capacity(tile.portals.len());
            for portal in &tile.portals {
                let from = tile.poly_ref(portal.from as usize);
                let to = tile.poly_ref(portal.to as usize);
                added.push(Portal {
                    from,
                    to,
                    a: portal.a,
                    b: portal.b,
                    kind: PortalKind::Polygon,
                    offmesh: None,
                });
            }
            for gate in &tile.gates {
                let neighbour_coord = gate.side.offset(coord);
                let Some(neighbour) = self.tiles.get(&neighbour_coord) else {
                    continue;
                };
                let neighbour_side = gate.side.opposite();
                for other in neighbour.gates.iter().filter(|g| g.side == neighbour_side) {
                    let tolerance = self.border_height_tolerance(gate.surface == other.surface);
                    if (gate.height - other.height).abs() > tolerance + 1.0e-4 {
                        continue;
                    }
                    let (lo, hi) = gate_interval(gate);
                    let (olo, ohi) = gate_interval(other);
                    let Some((start, end)) = crate::math::interval_overlap(lo, hi, olo, ohi) else {
                        continue;
                    };
                    let height = (gate.height + other.height) * 0.5;
                    let (a, b) = if matches!(gate.side, TileSide::East | TileSide::West) {
                        (
                            Vec3::new(gate.a.x, height, start),
                            Vec3::new(gate.a.x, height, end),
                        )
                    } else {
                        (
                            Vec3::new(start, height, gate.a.z),
                            Vec3::new(end, height, gate.a.z),
                        )
                    };
                    added.push(Portal {
                        from: tile.poly_ref(gate.poly as usize),
                        to: neighbour.poly_ref(other.poly as usize),
                        a,
                        b,
                        kind: PortalKind::Border,
                        offmesh: None,
                    });
                }
            }
            self.portals.extend(added);
        }
        self.rebuild_indexes();
    }

    pub(crate) fn border_height_tolerance(&self, same_surface: bool) -> f32 {
        if same_surface {
            self.profile.step_height
                + self.settings.effective_cell_size()
                    * crate::math::tan_slope(self.profile.max_slope_deg)
        } else {
            self.profile.step_height
        }
    }

    pub(crate) fn rebuild_indexes(&mut self) {
        self.portal_index.clear();
        for (index, portal) in self.portals.iter().enumerate() {
            self.portal_index
                .entry(portal.from)
                .or_default()
                .push(index);
            self.portal_index.entry(portal.to).or_default().push(index);
        }
        self.offmesh_index.clear();
        for (index, link) in self.offmesh_links.iter().enumerate() {
            if !link.enabled || self.polygon(link.from).is_none() || self.polygon(link.to).is_none()
            {
                continue;
            }
            self.offmesh_index.entry(link.from).or_default().push(index);
            if link.bidirectional {
                self.offmesh_index.entry(link.to).or_default().push(index);
            }
        }
    }

    fn recompute_bounds(&mut self) {
        let mut bounds = NavBounds::empty();
        for tile in self.tiles.values() {
            bounds = if bounds.is_empty() {
                tile.bounds
            } else {
                bounds.union(&tile.bounds)
            };
        }
        self.bounds = bounds;
    }

    pub(crate) fn portals_for(&self, reference: PolyRef) -> &[usize] {
        self.portal_index
            .get(&reference)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    pub(crate) fn offmesh_for(&self, reference: PolyRef) -> &[usize] {
        self.offmesh_index
            .get(&reference)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// Finds the loaded polygon whose surface is nearest to `position`.
    pub fn nearest_point(&self, position: Vec3, max_distance: f32) -> Option<NavPoint> {
        if self.tiles.is_empty() {
            return None;
        }
        let finite = max_distance.is_finite() && max_distance >= 0.0;
        let search_bounds = if finite {
            NavBounds::from_xz(
                position.x - max_distance,
                position.z - max_distance,
                position.x + max_distance,
                position.z + max_distance,
            )
        } else {
            self.bounds
        };

        let mut best: Option<NavPoint> = None;
        for (coord, tile) in &self.tiles {
            if finite {
                let tile_bounds = coord.bounds(self.settings.tile_size);
                if !tile_bounds.intersects_xz(&search_bounds) {
                    continue;
                }
            }
            for (index, poly) in tile.polys.iter().enumerate() {
                if !poly.flags.contains(PolyFlags::WALKABLE) {
                    continue;
                }
                let closest = poly.clamped_point(position);
                let distance = closest.distance(position);
                if finite && distance > max_distance + 1.0e-4 {
                    continue;
                }
                let candidate = NavPoint {
                    position: closest,
                    poly: PolyRef::new(*coord, index as u32),
                    distance,
                };
                let better = match &best {
                    None => true,
                    Some(current) => {
                        candidate.distance < current.distance - 1.0e-6
                            || ((candidate.distance - current.distance).abs() <= 1.0e-6
                                && candidate.poly < current.poly)
                    }
                };
                if better {
                    best = Some(candidate);
                }
            }
        }
        best
    }

    /// Snaps a point to the navmesh, allowing an infinite search distance.
    pub fn snap(&self, position: Vec3, max_distance: f32) -> Option<NavPoint> {
        self.nearest_point(position, max_distance)
    }

    /// Returns the polygon containing `position` using a vertical tolerance.
    /// The tolerance should cover step height and small bake quantisation.
    pub fn polygon_at(&self, position: Vec3, max_y_error: f32) -> Option<PolyRef> {
        let coord = TileCoord::from_position(position, self.settings.tile_size);
        let tile = self.tiles.get(&coord)?;
        let tolerance = max_y_error.max(0.0);
        let mut best: Option<(f32, PolyRef)> = None;

        if let Some((cx, cz)) = tile.cell_from_position(position) {
            if let Some(cell_index) = tile.cell_index(cx, cz) {
                let cell = &tile.cells[cell_index];
                for layer in 0..cell.count as usize {
                    if cell.is_blocked(layer) {
                        continue;
                    }
                    if let Some(index) = tile
                        .cell_polys
                        .get(cell_index)
                        .and_then(|map| map.get(layer))
                        .copied()
                        .filter(|v| *v != u16::MAX)
                    {
                        let poly = &tile.polys[index as usize];
                        let dy = (poly.height - position.y).abs();
                        if dy <= tolerance && poly.contains_xz(position) {
                            let better = best.map(|(current, _)| dy < current).unwrap_or(true);
                            if better {
                                best = Some((dy, tile.poly_ref(index as usize)));
                            }
                        }
                    }
                }
            }
        }

        if best.is_none() {
            for (index, poly) in tile.polys.iter().enumerate() {
                if !poly.flags.contains(PolyFlags::WALKABLE) {
                    continue;
                }
                let dy = (poly.height - position.y).abs();
                if dy <= tolerance && poly.contains_xz(position) {
                    let better = best.map(|(current, _)| dy < current).unwrap_or(true);
                    if better {
                        best = Some((dy, tile.poly_ref(index as usize)));
                    }
                }
            }
        }
        best.map(|(_, reference)| reference)
    }

    /// Checks that a straight XZ segment stays on connected walkable surfaces.
    /// This is a bake-grid test, not a physics sweep.
    pub fn segment_walkable(&self, start: Vec3, end: Vec3) -> bool {
        let distance = start.distance(end);
        if distance <= 1.0e-5 {
            return self
                .polygon_at(start, self.point_snap_tolerance())
                .is_some();
        }
        let step = (self.settings.effective_cell_size() * 0.5).max(0.05);
        let samples = (distance / step).ceil().clamp(1.0, 4096.0) as u32;
        let mut previous: Option<(Vec3, PolyRef)> = None;
        for index in 0..=samples {
            let t = index as f32 / samples as f32;
            let point = start.lerp(end, t);
            let Some(poly_ref) = self.polygon_at(point, self.point_snap_tolerance()) else {
                return false;
            };
            if let Some((prev_point, prev_poly)) = previous {
                if prev_poly != poly_ref {
                    let dx = point - prev_point;
                    let horizontal = Vec3::new(dx.x, 0.0, dx.z).length();
                    if horizontal > self.settings.effective_cell_size() * 2.0 + 1.0e-3 {
                        return false;
                    }
                }
            }
            previous = Some((point, poly_ref));
        }
        true
    }

    pub(crate) fn point_snap_tolerance(&self) -> f32 {
        (self.profile.step_height * 2.0).max(0.75) + self.settings.effective_cell_size()
    }

    /// Iterates polygons intersecting a world XZ rectangle in deterministic
    /// tile/polygon order.
    pub fn polygons_in_bounds(&self, bounds: NavBounds) -> Vec<PolyRef> {
        let mut out = Vec::new();
        for (coord, tile) in &self.tiles {
            if !coord.bounds(self.settings.tile_size).intersects_xz(&bounds) {
                continue;
            }
            for (index, poly) in tile.polys.iter().enumerate() {
                if poly
                    .vertices
                    .iter()
                    .any(|vertex| bounds.contains_xz(*vertex))
                    || poly.center.x >= bounds.min.x
                        && poly.center.x <= bounds.max.x
                        && poly.center.z >= bounds.min.z
                        && poly.center.z <= bounds.max.z
                {
                    out.push(PolyRef::new(*coord, index as u32));
                }
            }
        }
        out
    }

    pub fn debug_polygon_count(&self) -> usize {
        self.tiles.values().map(|tile| tile.polys.len()).sum()
    }

    pub(crate) fn finish_bake(&mut self) {
        self.recompute_bounds();
        self.rebuild_indexes();
    }

    /// Computes horizontal area for a polygon from its vertices.
    pub(crate) fn make_poly(
        vertices: Vec<Vec3>,
        area_id: u32,
        layer: u8,
        cost_multiplier: f32,
    ) -> NavPoly {
        let center = polygon_centroid_xz(&vertices);
        let area = polygon_area_xz(&vertices);
        let height = center.y;
        NavPoly {
            vertices,
            center,
            height,
            area_id,
            layer,
            flags: PolyFlags::WALKABLE,
            cost_multiplier,
            area,
        }
    }

    /// Returns the polygon edge that is shared with `neighbour`, or the full
    /// portal endpoints. Used by custom funnel consumers.
    pub fn portal_between(&self, from: PolyRef, to: PolyRef) -> Option<&Portal> {
        self.portal_index_between(from, to)
            .and_then(|index| self.portals.get(index))
    }

    /// Index of the lowest-id portal connecting two polygons.
    pub fn portal_index_between(&self, from: PolyRef, to: PolyRef) -> Option<usize> {
        self.portals_for(from).iter().copied().find(|index| {
            let portal = &self.portals[*index];
            (portal.from == from && portal.to == to) || (portal.from == to && portal.to == from)
        })
    }

    /// Index of the lowest-id off-mesh link connecting two polygons.
    pub fn offmesh_index_between(&self, from: PolyRef, to: PolyRef) -> Option<usize> {
        self.offmesh_links.iter().position(|link| {
            (link.from == from && link.to == to)
                || (link.bidirectional && link.from == to && link.to == from)
        })
    }
}

pub(crate) fn gate_interval(gate: &BorderGate) -> (f32, f32) {
    match gate.side {
        TileSide::East | TileSide::West => (gate.a.z.min(gate.b.z), gate.a.z.max(gate.b.z)),
        TileSide::North | TileSide::South => (gate.a.x.min(gate.b.x), gate.a.x.max(gate.b.x)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_mesh_reports_no_points() {
        let nav = NavMesh::new(
            AgentProfile::humanoid(Default::default()),
            BakeSettings::new(0.5, 8.0),
        );
        assert!(nav.nearest_point(Vec3::ZERO, 2.0).is_none());
        assert!(nav.bounds.is_empty());
    }
}
