//! Agent profiles, bake settings and tile coordinates.

use std::collections::BTreeMap;
use std::fmt;

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::error::NavError;

/// Maximum number of stacked walkable surfaces kept per bake cell.
pub const MAX_SURFACE_LAYERS: usize = 4;

/// Stable identifier for an agent profile inside one navigation set.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct NavProfileId(pub u32);

impl fmt::Display for NavProfileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "profile#{}", self.0)
    }
}

/// The physical envelope used to bake and query one navigation mesh.
///
/// Baking is profile-specific: radius changes erosion, height changes ceiling
/// clearance, slope changes walkable triangles and step height changes which
/// neighbouring surfaces connect.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentProfile {
    pub id: NavProfileId,
    pub name: String,
    pub radius: f32,
    pub height: f32,
    pub max_slope_deg: f32,
    pub step_height: f32,
    /// Preferred cruise speed. Used by crowd and traffic defaults.
    pub speed: f32,
    pub acceleration: f32,
    pub turn_speed_deg: f32,
}

impl AgentProfile {
    pub fn humanoid(id: NavProfileId) -> Self {
        Self {
            id,
            name: if id == NavProfileId(0) {
                "humanoid".to_string()
            } else {
                format!("agent-{}", id.0)
            },
            radius: 0.4,
            height: 1.8,
            max_slope_deg: 45.0,
            step_height: 0.35,
            speed: 3.5,
            acceleration: 12.0,
            turn_speed_deg: 540.0,
        }
    }

    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    pub fn validate(&self) -> Result<(), NavError> {
        if !self.radius.is_finite() || self.radius <= 0.0 {
            return Err(NavError::invalid_profile(
                self.id,
                "radius must be finite and greater than zero",
            ));
        }
        if !self.height.is_finite() || self.height <= 0.0 {
            return Err(NavError::invalid_profile(
                self.id,
                "height must be finite and greater than zero",
            ));
        }
        if !self.max_slope_deg.is_finite() || !(0.0..90.0).contains(&self.max_slope_deg) {
            return Err(NavError::invalid_profile(
                self.id,
                "max_slope_deg must be in [0, 90)",
            ));
        }
        if !self.step_height.is_finite() || self.step_height < 0.0 {
            return Err(NavError::invalid_profile(
                self.id,
                "step_height must be finite and non-negative",
            ));
        }
        if !self.speed.is_finite() || self.speed <= 0.0 {
            return Err(NavError::invalid_profile(self.id, "speed must be positive"));
        }
        if !self.acceleration.is_finite() || self.acceleration <= 0.0 {
            return Err(NavError::invalid_profile(
                self.id,
                "acceleration must be positive",
            ));
        }
        Ok(())
    }
}

/// Settings shared by every profile of one bake.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BakeSettings {
    /// Raster cell size in world units.
    pub cell_size: f32,
    /// Tile edge length in world units. Must be at least one cell.
    pub tile_size: f32,
    /// Lowest surface considered during rasterization.
    pub vertical_min: f32,
    /// Highest surface considered during rasterization.
    pub vertical_max: f32,
    /// Cost multiplier keyed by source triangle area id.
    pub area_costs: BTreeMap<u32, f32>,
    /// Hard cap on simultaneous stacked surfaces per cell.
    pub max_layers: u8,
}

impl Default for BakeSettings {
    fn default() -> Self {
        Self {
            cell_size: 0.4,
            tile_size: 16.0,
            vertical_min: -100.0,
            vertical_max: 200.0,
            area_costs: BTreeMap::new(),
            max_layers: MAX_SURFACE_LAYERS as u8,
        }
    }
}

impl BakeSettings {
    pub fn new(cell_size: f32, tile_size: f32) -> Self {
        Self {
            cell_size,
            tile_size,
            ..Self::default()
        }
    }

    pub fn cells_per_tile(&self) -> u32 {
        (self.tile_size / self.cell_size).round().max(1.0) as u32
    }

    pub fn effective_cell_size(&self) -> f32 {
        self.tile_size / self.cells_per_tile() as f32
    }

    pub fn area_cost(&self, area_id: u32) -> f32 {
        self.area_costs
            .get(&area_id)
            .copied()
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(1.0)
    }

    pub(crate) fn validate(&self) -> Result<(), NavError> {
        if !self.cell_size.is_finite() || self.cell_size < 0.01 {
            return Err(NavError::invalid_settings(
                "cell_size must be finite and at least 0.01",
            ));
        }
        if !self.tile_size.is_finite() || self.tile_size < self.cell_size {
            return Err(NavError::invalid_settings(
                "tile_size must be finite and at least one cell",
            ));
        }
        if !self.vertical_min.is_finite()
            || !self.vertical_max.is_finite()
            || self.vertical_max <= self.vertical_min
        {
            return Err(NavError::invalid_settings(
                "vertical range must be finite and increasing",
            ));
        }
        if self.max_layers == 0 || self.max_layers as usize > MAX_SURFACE_LAYERS {
            return Err(NavError::invalid_settings(
                "max_layers must be in 1..=MAX_SURFACE_LAYERS",
            ));
        }
        if (self.cell_size * 1000.0).round() <= 0.0 || (self.tile_size * 1000.0).round() <= 0.0 {
            return Err(NavError::invalid_settings("sizes are too small"));
        }
        Ok(())
    }

    pub(crate) fn max_layers(&self) -> usize {
        (self.max_layers as usize).clamp(1, MAX_SURFACE_LAYERS)
    }
}

/// Tile coordinate in the XZ plane. `North` is `+Z`.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct TileCoord {
    pub x: i32,
    pub z: i32,
}

impl TileCoord {
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    pub fn from_position(position: Vec3, tile_size: f32) -> Self {
        Self {
            x: (position.x / tile_size).floor() as i32,
            z: (position.z / tile_size).floor() as i32,
        }
    }

    pub fn bounds(self, tile_size: f32) -> NavBounds {
        let min = Vec3::new(
            self.x as f32 * tile_size,
            f32::NEG_INFINITY,
            self.z as f32 * tile_size,
        );
        let max = Vec3::new(min.x + tile_size, f32::INFINITY, min.z + tile_size);
        NavBounds { min, max }
    }

    pub fn neighbor(self, side: TileSide) -> Self {
        side.offset(self)
    }
}

/// Side of a square tile. Diagonal movement is represented by two hops.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum TileSide {
    East,
    West,
    North,
    South,
}

impl TileSide {
    pub fn opposite(self) -> Self {
        match self {
            Self::East => Self::West,
            Self::West => Self::East,
            Self::North => Self::South,
            Self::South => Self::North,
        }
    }

    pub fn offset(self, coord: TileCoord) -> TileCoord {
        match self {
            Self::East => TileCoord::new(coord.x + 1, coord.z),
            Self::West => TileCoord::new(coord.x - 1, coord.z),
            Self::North => TileCoord::new(coord.x, coord.z + 1),
            Self::South => TileCoord::new(coord.x, coord.z - 1),
        }
    }

    pub fn outward(self) -> Vec3 {
        match self {
            Self::East => Vec3::X,
            Self::West => Vec3::NEG_X,
            Self::North => Vec3::Z,
            Self::South => Vec3::NEG_Z,
        }
    }
}

/// Axis-aligned world bounds. Infinite Y values are allowed for tile bounds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavBounds {
    pub min: Vec3,
    pub max: Vec3,
}

impl NavBounds {
    pub fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }

    pub fn from_xz(min_x: f32, min_z: f32, max_x: f32, max_z: f32) -> Self {
        Self {
            min: Vec3::new(min_x, f32::NEG_INFINITY, min_z),
            max: Vec3::new(max_x, f32::INFINITY, max_z),
        }
    }

    pub fn empty() -> Self {
        // Finite sentinels keep empty serialized sets JSON-compatible.
        Self {
            min: Vec3::splat(f32::MAX),
            max: Vec3::splat(f32::MIN),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x || self.min.z > self.max.z
    }

    pub fn contains_xz(&self, p: Vec3) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.z >= self.min.z && p.z <= self.max.z
    }

    pub fn intersects_xz(&self, other: &NavBounds) -> bool {
        self.min.x <= other.max.x
            && self.max.x >= other.min.x
            && self.min.z <= other.max.z
            && self.max.z >= other.min.z
    }

    pub fn expand_xz(&self, amount: f32) -> Self {
        Self {
            min: Vec3::new(self.min.x - amount, self.min.y, self.min.z - amount),
            max: Vec3::new(self.max.x + amount, self.max.y, self.max.z + amount),
        }
    }

    pub fn union(&self, other: &NavBounds) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    pub fn union_point(&self, point: Vec3) -> Self {
        Self {
            min: self.min.min(point),
            max: self.max.max(point),
        }
    }

    pub fn tile_coords(&self, tile_size: f32) -> Vec<TileCoord> {
        if self.is_empty() {
            return Vec::new();
        }
        let min = TileCoord::from_position(self.min, tile_size);
        let max = TileCoord::from_position(
            Vec3::new(self.max.x - 1.0e-4, 0.0, self.max.z - 1.0e-4),
            tile_size,
        );
        let mut out = Vec::new();
        for z in min.z..=max.z {
            for x in min.x..=max.x {
                out.push(TileCoord::new(x, z));
            }
        }
        out
    }

    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }
}

/// Describes one end of a tile border interval.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BorderGate {
    pub side: TileSide,
    pub poly: u16,
    pub a: Vec3,
    pub b: Vec3,
    pub height: f32,
    /// Connected upward-surface group. Adjacent groups may only cross a border
    /// when the height difference fits the agent step height.
    pub surface: u32,
}

/// Stable key for a polygon inside a navigation mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PolyRef {
    pub tile: TileCoord,
    pub index: u32,
}

impl PolyRef {
    pub const fn new(tile: TileCoord, index: u32) -> Self {
        Self { tile, index }
    }
}

impl fmt::Display for PolyRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "poly({},{}#{})", self.tile.x, self.tile.z, self.index)
    }
}

/// Bits for polygon metadata. The core only interprets `WALKABLE` and
/// `DISABLED`; hosts may use the upper bits for area semantics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolyFlags(pub u32);

impl PolyFlags {
    pub const WALKABLE: Self = Self(1 << 0);
    pub const DISABLED: Self = Self(1 << 1);
    pub const OFF_MESH: Self = Self(1 << 2);
    pub const STAIRS: Self = Self(1 << 3);
    pub const ROAD: Self = Self(1 << 4);

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl std::ops::BitOr for PolyFlags {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_coordinates_round_trip() {
        let settings = BakeSettings::new(0.5, 8.0);
        assert_eq!(settings.cells_per_tile(), 16);
        assert_eq!(settings.effective_cell_size(), 0.5);
        let coord = TileCoord::from_position(Vec3::new(-0.1, 0.0, 8.1), 8.0);
        assert_eq!(coord, TileCoord::new(-1, 1));
        assert!(coord.bounds(8.0).contains_xz(Vec3::new(-0.1, 0.0, 8.1)));
    }

    #[test]
    fn invalid_profiles_are_rejected() {
        let mut profile = AgentProfile::humanoid(NavProfileId(0));
        profile.radius = 0.0;
        assert!(profile.validate().is_err());
    }
}
