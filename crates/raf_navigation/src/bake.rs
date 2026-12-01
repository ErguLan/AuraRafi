//! Deterministic bake from triangle soup into tiled polygon navmeshes.
//!
//! The bake is intentionally independent from rendering and physics. It uses
//! a conservative cell rasterizer, per-layer clearance tests, radius erosion,
//! greedy rectangular decomposition and explicit border gates. Every stage
//! iterates sorted data so repeated bakes are byte-for-byte reproducible.

use std::collections::BTreeMap;

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::config::{
    AgentProfile, BakeSettings, BorderGate, NavBounds, NavProfileId, PolyFlags, TileCoord,
    TileSide, MAX_SURFACE_LAYERS,
};
use crate::error::{NavError, NavResult};
use crate::math::{dist_sq_point_segment_xz, slope_cosine, tan_slope, tri_area2, xz};
use crate::mesh::{NavSourceGeometry, TriangleIndex};
use crate::navmesh::{CellLayer, NavMesh, NavTile, TileCell, TilePortal};
use crate::offmesh::OffMeshLinkSpec;

const HEIGHT_EPS: f32 = 1.0e-4;

/// Result of one bake. One mesh is produced per agent profile.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavDataSet {
    pub settings: BakeSettings,
    pub meshes: Vec<NavMesh>,
    pub warnings: Vec<String>,
}

impl NavDataSet {
    pub fn mesh(&self, profile: NavProfileId) -> Option<&NavMesh> {
        self.meshes.iter().find(|mesh| mesh.profile.id == profile)
    }

    pub fn mesh_mut(&mut self, profile: NavProfileId) -> Option<&mut NavMesh> {
        self.meshes
            .iter_mut()
            .find(|mesh| mesh.profile.id == profile)
    }

    pub fn profile_ids(&self) -> Vec<NavProfileId> {
        self.meshes.iter().map(|mesh| mesh.profile.id).collect()
    }

    pub fn polygon_count(&self) -> usize {
        self.meshes
            .iter()
            .map(|mesh| mesh.debug_polygon_count())
            .sum()
    }

    pub fn tile_count(&self) -> usize {
        self.meshes.iter().map(|mesh| mesh.tile_count()).sum()
    }

    pub fn profile_count(&self) -> usize {
        self.meshes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.meshes.is_empty()
    }

    /// Explicit geometry-invalidation hook. The next bake rebuilds every mesh
    /// while traffic authoring and runtime services stay untouched.
    pub fn clear_bake(&mut self) {
        self.meshes.clear();
        self.warnings.clear();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BakePhase {
    Validating,
    Baking,
    Finished,
}

/// Bounded progress report for one bake. Reports are callback-only and do not
/// allocate; `tiles_done` never exceeds `tiles_total`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BakeProgress {
    pub phase: BakePhase,
    pub profile_index: usize,
    pub profile_count: usize,
    pub tile_index: usize,
    pub tile_count: usize,
    pub tiles_done: usize,
    pub polygons: usize,
}

/// Bakes every profile from one triangle soup, reporting bounded progress.
/// The callback runs once per tile plus a validation and a finish report.
pub fn bake_with_progress(
    settings: &BakeSettings,
    profiles: &[AgentProfile],
    geometry: &NavSourceGeometry,
    offmesh: &[OffMeshLinkSpec],
    progress: &mut dyn FnMut(&BakeProgress),
) -> NavResult<NavDataSet> {
    settings.validate()?;
    if profiles.is_empty() {
        return Err(NavError::NoProfiles);
    }
    if profiles.len() > 64 {
        return Err(NavError::TooManyProfiles(profiles.len()));
    }
    geometry.validate()?;
    if !geometry.has_any_upward_surface() {
        return Err(NavError::invalid_geometry(
            "triangle soup contains no upward surface",
        ));
    }
    let bounds = geometry.bounds();
    if !bounds.min.is_finite() || !bounds.max.is_finite() {
        return Err(NavError::invalid_geometry("geometry bounds are not finite"));
    }

    let index = TriangleIndex::build(geometry, settings.tile_size);
    let mut coords = bounds.tile_coords(settings.tile_size);
    coords.sort();
    coords.dedup();

    let mut ordered_profiles = profiles.to_vec();
    ordered_profiles.sort_by_key(|profile| profile.id.0);
    for (window, pair) in ordered_profiles.windows(2).zip(ordered_profiles.iter()) {
        if window[0].id == window[1].id {
            return Err(NavError::invalid_profile(
                pair.id,
                "duplicate profile id in bake request",
            ));
        }
    }
    for profile in &ordered_profiles {
        profile.validate()?;
    }

    let mut warnings = Vec::new();
    let mut meshes = Vec::with_capacity(ordered_profiles.len());
    let profile_count = ordered_profiles.len();
    let tile_count = coords.len();
    progress(&BakeProgress {
        phase: BakePhase::Validating,
        profile_index: 0,
        profile_count,
        tile_index: 0,
        tile_count,
        tiles_done: 0,
        polygons: 0,
    });
    let mut tiles_done = 0usize;
    let mut polygons_done = 0usize;
    for (profile_index, profile) in ordered_profiles.iter().enumerate() {
        let groups = build_surface_groups(geometry, profile);
        let mut mesh = NavMesh::new(profile.clone(), settings.clone());
        for (tile_index, coord) in coords.iter().enumerate() {
            if let Some(tile) =
                bake_tile_with_index(settings, profile, geometry, &index, &groups, *coord)?
            {
                if !tile.polys.is_empty() {
                    polygons_done = polygons_done.saturating_add(tile.polys.len());
                    mesh.insert_tile(tile);
                }
            }
            tiles_done = tiles_done.saturating_add(1);
            progress(&BakeProgress {
                phase: BakePhase::Baking,
                profile_index,
                profile_count,
                tile_index: tile_index + 1,
                tile_count,
                tiles_done,
                polygons: polygons_done,
            });
        }
        mesh.resolve_offmesh_links(offmesh, &mut warnings);
        mesh.finish_bake();
        if mesh.tiles.is_empty() {
            warnings.push(format!("profile {} produced no walkable tiles", profile.id));
        }
        meshes.push(mesh);
    }

    let data = NavDataSet {
        settings: settings.clone(),
        meshes,
        warnings,
    };
    progress(&BakeProgress {
        phase: BakePhase::Finished,
        profile_index: profile_count,
        profile_count,
        tile_index: tile_count,
        tile_count,
        tiles_done,
        polygons: data.polygon_count(),
    });
    Ok(data)
}

/// Bakes every profile from one triangle soup.
pub fn bake(
    settings: &BakeSettings,
    profiles: &[AgentProfile],
    geometry: &NavSourceGeometry,
    offmesh: &[OffMeshLinkSpec],
) -> NavResult<NavDataSet> {
    bake_with_progress(settings, profiles, geometry, offmesh, &mut |_| {})
}

/// Bakes one tile. Useful for tools that stream authored chunks or rebuild a
/// tile after source edits. Returns `None` when no walkable surface remains.
pub fn bake_tile(
    settings: &BakeSettings,
    profile: &AgentProfile,
    geometry: &NavSourceGeometry,
    coord: TileCoord,
) -> NavResult<Option<NavTile>> {
    settings.validate()?;
    profile.validate()?;
    geometry.validate()?;
    let index = TriangleIndex::build(geometry, settings.tile_size);
    let groups = build_surface_groups(geometry, profile);
    bake_tile_with_index(settings, profile, geometry, &index, &groups, coord)
}

/// Groups adjacent, near-coplanar walkable triangles. The group lets the bake
/// distinguish a continuous ramp (slope allowance) from a hard step
/// (step-height allowance). Group ids are compact and deterministic.
fn build_surface_groups(geometry: &NavSourceGeometry, profile: &AgentProfile) -> Vec<u32> {
    let count = geometry.triangles.len();
    let mut parent: Vec<u32> = (0..count as u32).collect();
    let mut normals: Vec<Option<glam::Vec3>> = vec![None; count];
    let slope_cos = slope_cosine(profile.max_slope_deg);
    for (index, triangle) in geometry.triangles.iter().enumerate() {
        let a = geometry.vertices[triangle.indices[0] as usize];
        let b = geometry.vertices[triangle.indices[1] as usize];
        let c = geometry.vertices[triangle.indices[2] as usize];
        let normal = (b - a).cross(c - a);
        let length = normal.length();
        if length > 1.0e-8 {
            let normal = normal / length;
            if normal.y >= slope_cos && normal.y > 0.0 {
                normals[index] = Some(normal);
            }
        }
    }

    fn find(parent: &mut [u32], mut index: u32) -> u32 {
        while parent[index as usize] != index {
            parent[index as usize] = parent[parent[index as usize] as usize];
            index = parent[index as usize];
        }
        index
    }
    fn union(parent: &mut [u32], a: u32, b: u32) {
        let root_a = find(parent, a);
        let root_b = find(parent, b);
        if root_a != root_b {
            let (lo, hi) = if root_a < root_b {
                (root_a, root_b)
            } else {
                (root_b, root_a)
            };
            parent[hi as usize] = lo;
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    struct PositionKey(i64, i64, i64);
    fn position_key(position: glam::Vec3) -> PositionKey {
        PositionKey(
            (position.x * 1000.0).round() as i64,
            (position.y * 1000.0).round() as i64,
            (position.z * 1000.0).round() as i64,
        )
    }

    // Edges are keyed by quantized positions rather than vertex indices so
    // geometry that duplicates vertices along a seam still forms one surface.
    let mut edge_owner: BTreeMap<(PositionKey, PositionKey), usize> = BTreeMap::new();
    for (index, triangle) in geometry.triangles.iter().enumerate() {
        let Some(normal) = normals[index] else {
            continue;
        };
        let mut keys = [
            position_key(geometry.vertices[triangle.indices[0] as usize]),
            position_key(geometry.vertices[triangle.indices[1] as usize]),
            position_key(geometry.vertices[triangle.indices[2] as usize]),
        ];
        keys.sort_unstable();
        for edge in [(keys[0], keys[1]), (keys[1], keys[2]), (keys[0], keys[2])] {
            if let Some(previous) = edge_owner.get(&edge).copied() {
                if let Some(previous_normal) = normals[previous] {
                    if previous_normal.dot(normal) >= 0.98 {
                        union(&mut parent, previous as u32, index as u32);
                    }
                }
            } else {
                edge_owner.insert(edge, index);
            }
        }
    }

    let mut compact: BTreeMap<u32, u32> = BTreeMap::new();
    let mut groups = vec![0u32; count];
    for index in 0..count {
        let root = find(&mut parent, index as u32);
        let next = compact.len() as u32;
        let id = *compact.entry(root).or_insert(next);
        groups[index] = id;
    }
    groups
}

fn bake_tile_with_index(
    settings: &BakeSettings,
    profile: &AgentProfile,
    geometry: &NavSourceGeometry,
    index: &TriangleIndex,
    groups: &[u32],
    coord: TileCoord,
) -> NavResult<Option<NavTile>> {
    let cell_size = settings.effective_cell_size();
    let cells_count = settings.cells_per_tile();
    let tile_min_x = coord.x as f32 * settings.tile_size;
    let tile_min_z = coord.z as f32 * settings.tile_size;
    let clearance_cells = (profile.radius / cell_size).ceil().max(0.0) as i32;
    let pad = clearance_cells + 1;
    let padded_cells = cells_count + pad as u32 * 2;
    let padded_origin = Vec3::new(
        tile_min_x - pad as f32 * cell_size,
        settings.vertical_min,
        tile_min_z - pad as f32 * cell_size,
    );
    let expanded = NavBounds {
        min: Vec3::new(
            tile_min_x - (pad as f32 + 1.0) * cell_size,
            settings.vertical_min,
            tile_min_z - (pad as f32 + 1.0) * cell_size,
        ),
        max: Vec3::new(
            tile_min_x + settings.tile_size + (pad as f32 + 1.0) * cell_size,
            settings.vertical_max,
            tile_min_z + settings.tile_size + (pad as f32 + 1.0) * cell_size,
        ),
    };
    let triangle_ids = index.query(expanded);
    if triangle_ids.is_empty() {
        return Ok(None);
    }

    let mut raw = vec![RawCell::default(); (padded_cells * padded_cells) as usize];
    let slope_cos = slope_cosine(profile.max_slope_deg);

    for triangle_id in triangle_ids {
        let triangle = geometry.triangles[triangle_id];
        let a = geometry.vertices[triangle.indices[0] as usize];
        let b = geometry.vertices[triangle.indices[1] as usize];
        let c = geometry.vertices[triangle.indices[2] as usize];
        let tri_min_y = a.y.min(b.y).min(c.y).max(settings.vertical_min);
        let tri_max_y = a.y.max(b.y).max(c.y).min(settings.vertical_max);
        if tri_max_y < tri_min_y - HEIGHT_EPS {
            continue;
        }
        let normal = (b - a).cross(c - a);
        let norm = normal.length();
        if norm <= 1.0e-8 {
            continue;
        }
        let up = normal.y / norm;
        let walkable = up >= slope_cos && up > 0.0;

        let pa = xz(a);
        let pb = xz(b);
        let pc = xz(c);
        let proj_area2 = tri_area2(pa, pb, pc);
        let min_x = a.x.min(b.x).min(c.x);
        let max_x = a.x.max(b.x).max(c.x);
        let min_z = a.z.min(b.z).min(c.z);
        let max_z = a.z.max(b.z).max(c.z);

        let start_x = (((min_x - padded_origin.x) / cell_size).floor() as i32)
            .clamp(0, padded_cells as i32 - 1);
        let end_x = (((max_x - padded_origin.x) / cell_size).floor() as i32)
            .clamp(0, padded_cells as i32 - 1);
        let start_z = (((min_z - padded_origin.z) / cell_size).floor() as i32)
            .clamp(0, padded_cells as i32 - 1);
        let end_z = (((max_z - padded_origin.z) / cell_size).floor() as i32)
            .clamp(0, padded_cells as i32 - 1);

        if walkable {
            if proj_area2.abs() < 1.0e-8 {
                continue;
            }
            let inv = proj_area2;
            for z in start_z..=end_z {
                for x in start_x..=end_x {
                    let center = Vec2::new(
                        padded_origin.x + (x as f32 + 0.5) * cell_size,
                        padded_origin.z + (z as f32 + 0.5) * cell_size,
                    );
                    let w0 = tri_area2(pb, pc, center) / inv;
                    let w1 = tri_area2(pc, pa, center) / inv;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < -1.0e-4 || w1 < -1.0e-4 || w2 < -1.0e-4 {
                        continue;
                    }
                    let h = a.y * w0 + b.y * w1 + c.y * w2;
                    if h < settings.vertical_min || h > settings.vertical_max {
                        continue;
                    }
                    let cell = &mut raw[(z * padded_cells as i32 + x) as usize];
                    cell.candidates.push(SurfaceCandidate {
                        height: h,
                        area_id: triangle.area_id,
                        surface: groups.get(triangle_id).copied().unwrap_or(0),
                    });
                    cell.spans.push(RawSpan {
                        min: h,
                        max: h,
                        walkable: true,
                    });
                }
            }
        } else {
            let vertical = proj_area2.abs() < 1.0e-8;
            let half_diag = cell_size * 0.5 * std::f32::consts::SQRT_2;
            for z in start_z..=end_z {
                for x in start_x..=end_x {
                    let center = Vec2::new(
                        padded_origin.x + (x as f32 + 0.5) * cell_size,
                        padded_origin.z + (z as f32 + 0.5) * cell_size,
                    );
                    let overlaps = if vertical {
                        dist_sq_point_segment_xz(center, pa, pb)
                            <= (half_diag + cell_size * 0.25).powi(2)
                            || dist_sq_point_segment_xz(center, pb, pc)
                                <= (half_diag + cell_size * 0.25).powi(2)
                            || dist_sq_point_segment_xz(center, pc, pa)
                                <= (half_diag + cell_size * 0.25).powi(2)
                    } else {
                        triangle_intersects_rect(
                            [pa, pb, pc],
                            Vec2::new(
                                padded_origin.x + x as f32 * cell_size,
                                padded_origin.z + z as f32 * cell_size,
                            ),
                            Vec2::new(
                                padded_origin.x + (x + 1) as f32 * cell_size,
                                padded_origin.z + (z + 1) as f32 * cell_size,
                            ),
                        )
                    };
                    if overlaps {
                        let cell = &mut raw[(z * padded_cells as i32 + x) as usize];
                        cell.spans.push(RawSpan {
                            min: tri_min_y,
                            max: tri_max_y,
                            walkable: false,
                        });
                    }
                }
            }
        }
    }

    // Deduplicate candidates and spans before clearance and erosion.
    let height_tolerance = profile.step_height
        + (clearance_cells.max(1) as f32) * cell_size * tan_slope(profile.max_slope_deg)
        + HEIGHT_EPS;
    for cell in &mut raw {
        cell.candidates.sort_by(|a, b| {
            a.height
                .total_cmp(&b.height)
                .then(a.area_id.cmp(&b.area_id))
                .then(a.surface.cmp(&b.surface))
        });
        cell.candidates
            .dedup_by(|a, b| (a.height - b.height).abs() <= 1.0e-3 && a.area_id == b.area_id);
        cell.spans.sort_by(|a, b| {
            a.min
                .total_cmp(&b.min)
                .then(a.max.total_cmp(&b.max))
                .then(a.walkable.cmp(&b.walkable))
        });
        cell.spans.dedup_by(|a, b| {
            (a.min - b.min).abs() <= 1.0e-4
                && (a.max - b.max).abs() <= 1.0e-4
                && a.walkable == b.walkable
        });
        cell.candidates.retain(|candidate| {
            clearance_ok(
                candidate.height,
                &cell.spans,
                profile.height,
                profile.step_height,
            )
        });
    }

    // Radius erosion. A cell is usable only when every cell inside the agent
    // disc still contains a surface within step/slope tolerance.
    let clearance = clearance_cells.max(0);
    let mut eroded = vec![Vec::<CellLayer>::new(); raw.len()];
    for z in 0..padded_cells as i32 {
        for x in 0..padded_cells as i32 {
            let index = (z * padded_cells as i32 + x) as usize;
            for candidate in &raw[index].candidates {
                let mut supported = true;
                for dz in -clearance..=clearance {
                    if !supported {
                        break;
                    }
                    for dx in -clearance..=clearance {
                        if clearance > 0 && dx * dx + dz * dz > clearance * clearance {
                            continue;
                        }
                        let nx = x + dx;
                        let nz = z + dz;
                        if nx < 0
                            || nz < 0
                            || nx >= padded_cells as i32
                            || nz >= padded_cells as i32
                        {
                            supported = false;
                            break;
                        }
                        let neighbour = &raw[(nz * padded_cells as i32 + nx) as usize];
                        let has_near = neighbour.candidates.iter().any(|other| {
                            (other.height - candidate.height).abs() <= height_tolerance
                        });
                        if !has_near {
                            supported = false;
                            break;
                        }
                    }
                }
                if supported {
                    eroded[index].push(CellLayer {
                        height: candidate.height,
                        area_id: candidate.area_id,
                        surface: candidate.surface,
                    });
                }
            }
        }
    }

    let cells_x = cells_count as usize;
    let cells_z = cells_count as usize;
    let mut cells = vec![TileCell::default(); cells_x * cells_z];
    for z in 0..cells_z {
        for x in 0..cells_x {
            let src = &eroded[((z as i32 + pad) * padded_cells as i32 + (x as i32 + pad)) as usize];
            let dst = &mut cells[z * cells_x + x];
            let mut layers = src.clone();
            layers.sort_by(|a, b| a.height.total_cmp(&b.height));
            layers.dedup_by(|a, b| (a.height - b.height).abs() <= 1.0e-3 && a.area_id == b.area_id);
            let max_layers = settings.max_layers().min(MAX_SURFACE_LAYERS);
            layers.truncate(max_layers);
            dst.count = layers.len() as u8;
            for (index, layer) in layers.iter().enumerate() {
                dst.layers[index] = *layer;
            }
        }
    }

    if cells.iter().all(|cell| cell.count == 0) {
        return Ok(None);
    }

    let bounds = NavBounds {
        min: Vec3::new(tile_min_x, settings.vertical_min, tile_min_z),
        max: Vec3::new(
            tile_min_x + settings.tile_size,
            settings.vertical_max,
            tile_min_z + settings.tile_size,
        ),
    };
    let mut tile = NavTile {
        coord,
        bounds,
        cell_size,
        cells_x: cells_x as u16,
        cells_z: cells_z as u16,
        cells,
        cell_polys: vec![[u16::MAX; MAX_SURFACE_LAYERS]; cells_x * cells_z],
        polys: Vec::new(),
        portals: Vec::new(),
        gates: Vec::new(),
    };
    rebuild_tile_surfaces(&mut tile, settings, profile);
    Ok(Some(tile))
}

#[derive(Clone, Copy, Debug, Default)]
struct RawSpan {
    min: f32,
    max: f32,
    walkable: bool,
}

#[derive(Clone, Copy, Debug)]
struct SurfaceCandidate {
    height: f32,
    area_id: u32,
    surface: u32,
}

#[derive(Clone, Debug, Default)]
struct RawCell {
    spans: Vec<RawSpan>,
    candidates: Vec<SurfaceCandidate>,
}

fn clearance_ok(height: f32, spans: &[RawSpan], agent_height: f32, step_height: f32) -> bool {
    let body_low = height + HEIGHT_EPS;
    let body_high = height + agent_height - HEIGHT_EPS;
    if body_high <= body_low {
        return true;
    }
    for span in spans {
        if span.max <= body_low || span.min >= body_high {
            continue;
        }
        if span.walkable && span.min <= height + step_height + HEIGHT_EPS {
            // Supporting ground, a traversable step or a ramp cell.
            continue;
        }
        return false;
    }
    true
}

fn triangle_intersects_rect(triangle: [Vec2; 3], min: Vec2, max: Vec2) -> bool {
    // Quick AABB rejection.
    let tri_min = triangle[0].min(triangle[1]).min(triangle[2]);
    let tri_max = triangle[0].max(triangle[1]).max(triangle[2]);
    if tri_max.x < min.x || tri_min.x > max.x || tri_max.y < min.y || tri_min.y > max.y {
        return false;
    }
    // Clip against the four rect edges.
    let mut polygon = triangle.to_vec();
    let edges = [
        (Vec2::X, min.x),
        (Vec2::NEG_X, -max.x),
        (Vec2::Y, min.y),
        (Vec2::NEG_Y, -max.y),
    ];
    for (normal, offset) in edges {
        if polygon.is_empty() {
            return false;
        }
        let mut clipped = Vec::with_capacity(polygon.len() + 2);
        let mut previous = *polygon.last().unwrap();
        let mut previous_d = normal.dot(previous) - offset;
        for current in polygon {
            let current_d = normal.dot(current) - offset;
            if previous_d >= 0.0 {
                if current_d >= 0.0 {
                    clipped.push(current);
                } else {
                    let t = previous_d / (previous_d - current_d);
                    clipped.push(previous.lerp(current, t));
                }
            } else if current_d >= 0.0 {
                let t = previous_d / (previous_d - current_d);
                clipped.push(previous.lerp(current, t));
                clipped.push(current);
            }
            previous = current;
            previous_d = current_d;
        }
        polygon = clipped;
    }
    if polygon.len() < 3 {
        return false;
    }
    let mut area = 0.0;
    let mut previous = *polygon.last().unwrap();
    for point in polygon {
        area += previous.x * point.y - point.x * previous.y;
        previous = point;
    }
    area.abs() > 1.0e-7
}

/// Recomputes polygons, internal portals and border gates for a tile from its
/// retained cell grid. Obstacle masks in [`TileCell::blocked`] are honoured.
pub(crate) fn rebuild_tile_surfaces(
    tile: &mut NavTile,
    settings: &BakeSettings,
    profile: &AgentProfile,
) {
    tile.polys.clear();
    tile.portals.clear();
    tile.gates.clear();
    tile.cell_polys.iter_mut().for_each(|entry| {
        *entry = [u16::MAX; MAX_SURFACE_LAYERS];
    });

    let cells_x = tile.cells_x as usize;
    let cells_z = tile.cells_z as usize;
    let cell_size = tile.cell_size;
    let step_tolerance = profile.step_height + HEIGHT_EPS;
    let slope_tolerance = cell_size * tan_slope(profile.max_slope_deg) + HEIGHT_EPS;
    let mut used = vec![0u8; cells_x * cells_z];
    let mut selected_cells: Vec<(usize, usize, f32)> = Vec::new();

    for z in 0..cells_z {
        for x in 0..cells_x {
            let cell_index = z * cells_x + x;
            let cell = tile.cells[cell_index];
            for layer_index in 0..cell.count as usize {
                if cell.is_blocked(layer_index) {
                    continue;
                }
                if used[cell_index] & (1 << layer_index) != 0 {
                    continue;
                }
                let base = cell.layers[layer_index];
                let mut width = 1usize;
                let mut width_layers = vec![layer_index];
                while x + width < cells_x {
                    let next_index = z * cells_x + x + width;
                    let Some((next_layer, _)) = find_layer(
                        &tile.cells[next_index],
                        used[next_index],
                        base.height,
                        base.area_id,
                        base.surface,
                        step_tolerance,
                        slope_tolerance,
                    ) else {
                        break;
                    };
                    width += 1;
                    width_layers.push(next_layer);
                }

                let mut depth = 1usize;
                let mut rows: Vec<Vec<usize>> = vec![width_layers];
                'depth: while z + depth < cells_z {
                    let mut row = Vec::with_capacity(width);
                    for dx in 0..width {
                        let index = (z + depth) * cells_x + x + dx;
                        let Some((next_layer, _)) = find_layer(
                            &tile.cells[index],
                            used[index],
                            base.height,
                            base.area_id,
                            base.surface,
                            step_tolerance,
                            slope_tolerance,
                        ) else {
                            break 'depth;
                        };
                        row.push(next_layer);
                    }
                    rows.push(row);
                    depth += 1;
                }

                selected_cells.clear();
                let mut height_sum = 0.0;
                for (dz, row) in rows.iter().enumerate() {
                    for (dx, layer) in row.iter().enumerate() {
                        let index = (z + dz) * cells_x + x + dx;
                        used[index] |= 1 << *layer;
                        let height = tile.cells[index].layers[*layer].height;
                        selected_cells.push((index, *layer, height));
                        height_sum += height;
                    }
                }
                let height = height_sum / selected_cells.len() as f32;
                let x0 = tile.bounds.min.x + x as f32 * cell_size;
                let x1 = tile.bounds.min.x + (x + width) as f32 * cell_size;
                let z0 = tile.bounds.min.z + z as f32 * cell_size;
                let z1 = tile.bounds.min.z + (z + depth) as f32 * cell_size;
                let vertices = vec![
                    Vec3::new(x0, height, z0),
                    Vec3::new(x0, height, z1),
                    Vec3::new(x1, height, z1),
                    Vec3::new(x1, height, z0),
                ];
                let poly_index = tile.polys.len() as u16;
                let cost = settings.area_cost(base.area_id);
                let mut poly = NavMesh::make_poly(vertices, base.area_id, layer_index as u8, cost);
                poly.flags.insert(PolyFlags::WALKABLE);
                tile.polys.push(poly);
                for (index, layer, _) in &selected_cells {
                    tile.cell_polys[*index][*layer] = poly_index;
                }
            }
        }
    }

    build_internal_portals(tile, step_tolerance, slope_tolerance);
    build_gates(tile);
}

fn find_layer(
    cell: &TileCell,
    used_mask: u8,
    target_height: f32,
    area_id: u32,
    target_surface: u32,
    step_tolerance: f32,
    slope_tolerance: f32,
) -> Option<(usize, f32)> {
    let mut best: Option<(usize, f32, f32)> = None;
    for layer in 0..cell.count as usize {
        if cell.is_blocked(layer) || used_mask & (1 << layer) != 0 {
            continue;
        }
        let candidate = cell.layers[layer];
        if candidate.area_id != area_id {
            continue;
        }
        let tolerance = if candidate.surface == target_surface {
            slope_tolerance.max(step_tolerance)
        } else {
            step_tolerance
        };
        let delta = (candidate.height - target_height).abs();
        if delta > tolerance {
            continue;
        }
        let better = best
            .map(|(_, _, best_delta)| delta < best_delta)
            .unwrap_or(true);
        if better {
            best = Some((layer, candidate.height, delta));
        }
    }
    best.map(|(layer, height, _)| (layer, height))
}

fn build_internal_portals(tile: &mut NavTile, step_tolerance: f32, slope_tolerance: f32) {
    let cells_x = tile.cells_x as usize;
    let cells_z = tile.cells_z as usize;
    let mut raw: BTreeMap<(u16, u16, u8, i64, i64), Vec<(f32, f32)>> = BTreeMap::new();

    for z in 0..cells_z {
        for x in 0..cells_x {
            let cell_index = z * cells_x + x;
            let cell = tile.cells[cell_index];
            for layer in 0..cell.count as usize {
                if cell.is_blocked(layer) {
                    continue;
                }
                let poly = tile.cell_polys[cell_index][layer];
                if poly == u16::MAX {
                    continue;
                }
                let height = cell.layers[layer].height;
                let surface = cell.layers[layer].surface;

                if x + 1 < cells_x {
                    let neighbour_index = z * cells_x + x + 1;
                    add_neighbour_edges(
                        tile,
                        poly,
                        height,
                        surface,
                        neighbour_index,
                        true,
                        step_tolerance,
                        slope_tolerance,
                        &mut raw,
                    );
                }
                if z + 1 < cells_z {
                    let neighbour_index = (z + 1) * cells_x + x;
                    add_neighbour_edges(
                        tile,
                        poly,
                        height,
                        surface,
                        neighbour_index,
                        false,
                        step_tolerance,
                        slope_tolerance,
                        &mut raw,
                    );
                }
            }
        }
    }

    let mut portals = Vec::new();
    for ((from, to, axis, coord, height_key), intervals) in raw {
        let mut intervals = intervals;
        intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut merged: Vec<(f32, f32)> = Vec::new();
        for (lo, hi) in intervals {
            if let Some(last) = merged.last_mut() {
                if lo <= last.1 + 1.0e-4 {
                    last.1 = last.1.max(hi);
                    continue;
                }
            }
            merged.push((lo, hi));
        }
        let height = height_key as f32 / 1000.0;
        for (lo, hi) in merged {
            let (a, b) = if axis == 1 {
                (
                    Vec3::new(coord as f32 / 1000.0, height, lo),
                    Vec3::new(coord as f32 / 1000.0, height, hi),
                )
            } else {
                (
                    Vec3::new(lo, height, coord as f32 / 1000.0),
                    Vec3::new(hi, height, coord as f32 / 1000.0),
                )
            };
            portals.push(TilePortal { from, to, a, b });
        }
    }
    portals.sort_by(|a, b| {
        a.from
            .cmp(&b.from)
            .then(a.to.cmp(&b.to))
            .then(a.a.x.total_cmp(&b.a.x))
            .then(a.a.z.total_cmp(&b.a.z))
            .then(a.b.x.total_cmp(&b.b.x))
            .then(a.b.z.total_cmp(&b.b.z))
    });
    portals.dedup_by(|a, b| {
        a.from == b.from
            && a.to == b.to
            && (a.a.distance(b.a) < 1.0e-3 && a.b.distance(b.b) < 1.0e-3
                || a.a.distance(b.b) < 1.0e-3 && a.b.distance(b.a) < 1.0e-3)
    });
    tile.portals = portals;
}

#[allow(clippy::too_many_arguments)]
fn add_neighbour_edges(
    tile: &NavTile,
    poly: u16,
    height: f32,
    surface: u32,
    neighbour_index: usize,
    east: bool,
    step_tolerance: f32,
    slope_tolerance: f32,
    raw: &mut BTreeMap<(u16, u16, u8, i64, i64), Vec<(f32, f32)>>,
) {
    let cells_x = tile.cells_x as usize;
    let cell_size = tile.cell_size;
    let neighbour = tile.cells[neighbour_index];
    for other_layer in 0..neighbour.count as usize {
        if neighbour.is_blocked(other_layer) {
            continue;
        }
        let other_poly = tile.cell_polys[neighbour_index][other_layer];
        if other_poly == u16::MAX || other_poly == poly {
            continue;
        }
        let other = neighbour.layers[other_layer];
        let tolerance = if other.surface == surface {
            slope_tolerance.max(step_tolerance)
        } else {
            step_tolerance
        };
        let other_height = other.height;
        if (other_height - height).abs() > tolerance {
            continue;
        }
        let centre = (height + other_height) * 0.5;
        let height_key = (centre * 1000.0).round() as i64;
        let (from, to) = if poly < other_poly {
            (poly, other_poly)
        } else {
            (other_poly, poly)
        };
        if east {
            let x = tile.bounds.min.x + (neighbour_index % cells_x) as f32 * cell_size;
            let z0 = tile.bounds.min.z + (neighbour_index / cells_x) as f32 * cell_size;
            let z1 = z0 + cell_size;
            let key = (from, to, 1u8, (x * 1000.0).round() as i64, height_key);
            raw.entry(key).or_default().push((z0, z1));
        } else {
            let z = tile.bounds.min.z + (neighbour_index / cells_x) as f32 * cell_size;
            let x0 = tile.bounds.min.x + (neighbour_index % cells_x) as f32 * cell_size;
            let x1 = x0 + cell_size;
            let key = (from, to, 0u8, (z * 1000.0).round() as i64, height_key);
            raw.entry(key).or_default().push((x0, x1));
        }
    }
}

fn build_gates(tile: &mut NavTile) {
    let cells_x = tile.cells_x as usize;
    let cells_z = tile.cells_z as usize;
    let cell_size = tile.cell_size;
    let mut gates = Vec::new();
    for z in 0..cells_z {
        for x in 0..cells_x {
            let index = z * cells_x + x;
            let cell = tile.cells[index];
            for layer in 0..cell.count as usize {
                if cell.is_blocked(layer) {
                    continue;
                }
                let poly = tile.cell_polys[index][layer];
                if poly == u16::MAX {
                    continue;
                }
                let height = cell.layers[layer].height;
                let surface = cell.layers[layer].surface;
                let x0 = tile.bounds.min.x + x as f32 * cell_size;
                let x1 = x0 + cell_size;
                let z0 = tile.bounds.min.z + z as f32 * cell_size;
                let z1 = z0 + cell_size;
                if x == 0 {
                    gates.push(BorderGate {
                        side: TileSide::West,
                        poly,
                        a: Vec3::new(x0, height, z0),
                        b: Vec3::new(x0, height, z1),
                        height,
                        surface,
                    });
                }
                if x + 1 == cells_x {
                    gates.push(BorderGate {
                        side: TileSide::East,
                        poly,
                        a: Vec3::new(x1, height, z0),
                        b: Vec3::new(x1, height, z1),
                        height,
                        surface,
                    });
                }
                if z == 0 {
                    gates.push(BorderGate {
                        side: TileSide::South,
                        poly,
                        a: Vec3::new(x0, height, z0),
                        b: Vec3::new(x1, height, z0),
                        height,
                        surface,
                    });
                }
                if z + 1 == cells_z {
                    gates.push(BorderGate {
                        side: TileSide::North,
                        poly,
                        a: Vec3::new(x0, height, z1),
                        b: Vec3::new(x1, height, z1),
                        height,
                        surface,
                    });
                }
            }
        }
    }
    gates.sort_by(|a, b| {
        a.side
            .cmp(&b.side)
            .then(a.poly.cmp(&b.poly))
            .then(a.a.x.total_cmp(&b.a.x))
            .then(a.a.z.total_cmp(&b.a.z))
    });
    tile.gates = gates;
}

/// Derives a border-gate interval for tests and custom bakers.
pub fn gate_span(gate: &BorderGate) -> (f32, f32) {
    match gate.side {
        TileSide::East | TileSide::West => (gate.a.z.min(gate.b.z), gate.a.z.max(gate.b.z)),
        TileSide::North | TileSide::South => (gate.a.x.min(gate.b.x), gate.a.x.max(gate.b.x)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::NavProfileId;

    fn flat_geometry(size: f32) -> NavSourceGeometry {
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, size, size);
        geometry
    }

    #[test]
    fn flat_ground_bakes_into_tiles() {
        let settings = BakeSettings::new(0.5, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let data = bake(
            &settings,
            std::slice::from_ref(&profile),
            &flat_geometry(4.0),
            &[],
        )
        .unwrap();
        let mesh = data.mesh(profile.id).unwrap();
        assert_eq!(mesh.tile_count(), 4);
        assert!(mesh.debug_polygon_count() >= 4);
        assert!(mesh.nearest_point(Vec3::ZERO, 1.0).is_some());
    }

    #[test]
    fn steep_surface_is_not_walkable() {
        let settings = BakeSettings::new(0.25, 4.0);
        let mut profile = AgentProfile::humanoid(NavProfileId(0));
        profile.max_slope_deg = 20.0;
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ramp(
            Vec3::new(-2.0, 0.0, 0.0),
            Vec3::new(2.0, 0.0, 0.0),
            3.0,
            0.0,
            4.0,
        );
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        assert_eq!(data.mesh(profile.id).unwrap().debug_polygon_count(), 0);
    }

    #[test]
    fn low_ceiling_is_rejected_by_agent_height() {
        let settings = BakeSettings::new(0.25, 2.0);
        let mut profile = AgentProfile::humanoid(NavProfileId(0));
        profile.height = 1.8;
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, 1.5, 1.5);
        // Ceiling 1.0 m above the floor.
        geometry.add_quad(
            Vec3::new(-1.5, 1.0, -1.5),
            Vec3::new(1.5, 1.0, -1.5),
            Vec3::new(1.5, 1.0, 1.5),
            Vec3::new(-1.5, 1.0, 1.5),
        );
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        assert_eq!(data.mesh(profile.id).unwrap().debug_polygon_count(), 0);
    }

    #[test]
    fn stacked_floors_are_kept_as_separate_layers() {
        let settings = BakeSettings::new(0.5, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, 3.0, 3.0);
        geometry.add_ground_plane(Vec3::new(0.0, 3.2, 0.0), 3.0, 3.0);
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        let nav = data.mesh(profile.id).unwrap();
        let lower = nav.polygon_at(Vec3::new(1.0, 0.0, 1.0), 0.6).unwrap();
        let upper = nav.polygon_at(Vec3::new(1.0, 3.2, 1.0), 0.6).unwrap();
        assert_ne!(lower, upper);
        assert!((nav.polygon(lower).unwrap().height - 0.0).abs() < 1.0e-3);
        assert!((nav.polygon(upper).unwrap().height - 3.2).abs() < 1.0e-3);
        assert!(
            nav.find_path(Vec3::new(0.0, 3.2, 0.0), Vec3::new(2.0, 3.2, 2.0))
                .status
                == crate::path::PathStatus::Complete
        );
    }

    #[test]
    fn agent_radius_erodes_ledges() {
        let settings = BakeSettings::new(0.2, 4.0);
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, 1.0, 1.0);
        let mut small = AgentProfile::humanoid(NavProfileId(0));
        small.radius = 0.2;
        let mut large = AgentProfile::humanoid(NavProfileId(1));
        large.radius = 1.2;
        let data = bake(&settings, &[small.clone(), large.clone()], &geometry, &[]).unwrap();
        let small_mesh = data.mesh(small.id).unwrap();
        let large_mesh = data.mesh(large.id).unwrap();
        assert!(small_mesh.debug_polygon_count() > 0);
        assert!(
            large_mesh.debug_polygon_count() < small_mesh.debug_polygon_count(),
            "larger radius should erode more cells"
        );
    }

    #[test]
    fn step_height_controls_platform_connections() {
        let settings = BakeSettings::new(0.25, 8.0);
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::new(-2.0, 0.0, 0.0), 2.0, 3.0);
        geometry.add_ground_plane(Vec3::new(2.0, 0.2, 0.0), 2.0, 3.0);
        let mut low_step = AgentProfile::humanoid(NavProfileId(0));
        low_step.step_height = 0.05;
        let mut high_step = AgentProfile::humanoid(NavProfileId(1));
        high_step.step_height = 0.35;
        let data = bake(
            &settings,
            &[low_step.clone(), high_step.clone()],
            &geometry,
            &[],
        )
        .unwrap();
        let start = Vec3::new(-1.0, 0.0, 0.0);
        let goal = Vec3::new(1.0, 0.2, 0.0);
        let low_path = data.mesh(low_step.id).unwrap().find_path(start, goal);
        assert_eq!(
            low_path.status,
            crate::path::PathStatus::Partial,
            "{low_path:?}"
        );
        let high_path = data.mesh(high_step.id).unwrap().find_path(start, goal);
        assert_eq!(
            high_path.status,
            crate::path::PathStatus::Complete,
            "{high_path:?}"
        );
    }

    #[test]
    fn continuous_ramp_connects_beyond_step_height() {
        let settings = BakeSettings::new(0.5, 4.0);
        let mut profile = AgentProfile::humanoid(NavProfileId(0));
        profile.step_height = 0.1;
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ramp(
            Vec3::new(-4.0, 0.0, 0.0),
            Vec3::new(4.0, 0.0, 0.0),
            4.0,
            0.0,
            2.4,
        );
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        let path = data
            .mesh(profile.id)
            .unwrap()
            .find_path(Vec3::new(-3.0, 0.0, 0.0), Vec3::new(3.0, 1.8, 0.0));
        assert_eq!(path.status, crate::path::PathStatus::Complete, "{path:?}");
    }

    #[test]
    fn bake_is_deterministic() {
        let settings = BakeSettings::new(0.4, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let geometry = flat_geometry(8.0);
        let first = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        let second = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn bake_progress_is_bounded_and_monotonic() {
        let settings = BakeSettings::new(0.5, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let mut reports = Vec::new();
        let data = bake_with_progress(
            &settings,
            std::slice::from_ref(&profile),
            &flat_geometry(4.0),
            &[],
            &mut |progress| reports.push(*progress),
        )
        .unwrap();
        assert_eq!(data.tile_count(), 4);
        assert_eq!(reports.len(), 4 + 2);
        assert_eq!(reports[0].phase, BakePhase::Validating);
        assert_eq!(reports.last().unwrap().phase, BakePhase::Finished);
        assert_eq!(reports.last().unwrap().tiles_done, 4);
        assert!(reports
            .windows(2)
            .all(|pair| pair[0].tiles_done <= pair[1].tiles_done));
    }

    #[test]
    fn navmesh_serde_rebuilds_query_indexes() {
        let settings = BakeSettings::new(0.5, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let data = bake(
            &settings,
            std::slice::from_ref(&profile),
            &flat_geometry(4.0),
            &[],
        )
        .unwrap();
        for encoded in [
            ron::ser::to_string(&data).unwrap(),
            serde_json::to_string(&data).unwrap(),
        ] {
            let decoded: NavDataSet = if encoded.starts_with('(') {
                ron::de::from_str(&encoded).unwrap()
            } else {
                serde_json::from_str(&encoded).unwrap()
            };
            assert_eq!(decoded, data);
            let nav = decoded.mesh(profile.id).unwrap();
            assert_eq!(
                nav.find_path(Vec3::new(-3.0, 0.0, -3.0), Vec3::new(3.0, 0.0, 3.0))
                    .status,
                crate::path::PathStatus::Complete
            );
        }
    }
}
