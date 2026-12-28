//! Terrain roots, logical regions, climate, and region-owned page records.
//!
//! A terrain world is one `.rterrain` asset owned by one Terrain Root scene
//! node. Regions are logical editable parts of that world. Chunks stay internal
//! render/streaming pages and never become scene nodes.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::layers::TerrainLayerDef;
use super::types::{
    mix_seed, TerrainGeneratorParams, TerrainWorldExtent, TERRAIN_ENDLESS_MAX_COORD_M,
    TERRAIN_MAX_LAYERS,
};

/// Hard cap for logical regions in one terrain world.
pub const TERRAIN_MAX_REGIONS: usize = 64;
/// Hard cap for polygon/lasso vertices in one region shape.
pub const TERRAIN_MAX_REGION_POLYGON_POINTS: usize = 512;
/// Hard cap for page records owned by one region.
pub const TERRAIN_MAX_REGION_PAGES: usize = 65_536;
/// Longest accepted region name, in characters.
pub const TERRAIN_MAX_REGION_NAME_CHARS: usize = 128;
/// Tolerance used when a polygon vertex is checked against region bounds.
pub const TERRAIN_REGION_BOUNDS_EPSILON: f32 = 1.0e-3;

/// Axis-aligned XZ bounds for a logical terrain region, in terrain-local
/// meters. Y is intentionally absent: regions partition the world horizontally.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainRegionBounds {
    pub min_x: f32,
    pub min_z: f32,
    pub max_x: f32,
    pub max_z: f32,
}

impl Default for TerrainRegionBounds {
    fn default() -> Self {
        Self {
            min_x: 0.0,
            min_z: 0.0,
            max_x: 0.0,
            max_z: 0.0,
        }
    }
}

impl TerrainRegionBounds {
    pub fn new(min_x: f32, min_z: f32, max_x: f32, max_z: f32) -> Self {
        Self {
            min_x,
            min_z,
            max_x,
            max_z,
        }
    }

    pub fn from_center_size(center_x: f32, center_z: f32, size_x: f32, size_z: f32) -> Self {
        Self {
            min_x: center_x - size_x * 0.5,
            min_z: center_z - size_z * 0.5,
            max_x: center_x + size_x * 0.5,
            max_z: center_z + size_z * 0.5,
        }
    }

    pub fn width(&self) -> f32 {
        self.max_x - self.min_x
    }

    pub fn height(&self) -> f32 {
        self.max_z - self.min_z
    }

    pub fn center(&self) -> [f32; 2] {
        [
            (self.min_x + self.max_x) * 0.5,
            (self.min_z + self.max_z) * 0.5,
        ]
    }

    pub fn area(&self) -> f32 {
        (self.width().max(0.0)) * (self.height().max(0.0))
    }

    pub fn is_finite(&self) -> bool {
        self.min_x.is_finite()
            && self.min_z.is_finite()
            && self.max_x.is_finite()
            && self.max_z.is_finite()
    }

    pub fn is_ordered(&self) -> bool {
        self.min_x <= self.max_x && self.min_z <= self.max_z
    }

    pub fn contains_point(&self, x: f32, z: f32) -> bool {
        x >= self.min_x && x <= self.max_x && z >= self.min_z && z <= self.max_z
    }

    pub fn contains_bounds(&self, other: &Self) -> bool {
        other.min_x >= self.min_x
            && other.max_x <= self.max_x
            && other.min_z >= self.min_z
            && other.max_z <= self.max_z
    }

    pub fn intersects(&self, other: &Self) -> bool {
        self.min_x <= other.max_x
            && self.max_x >= other.min_x
            && self.min_z <= other.max_z
            && self.max_z >= other.min_z
    }

    /// True when the interior overlap has positive area. Touching edges are not
    /// considered an overlap, which allows adjacent regions to share a seam.
    pub fn overlaps_area(&self, other: &Self, epsilon: f32) -> bool {
        self.min_x < other.max_x - epsilon
            && self.max_x > other.min_x + epsilon
            && self.min_z < other.max_z - epsilon
            && self.max_z > other.min_z + epsilon
    }

    pub fn translated(&self, dx: f32, dz: f32) -> Self {
        Self {
            min_x: self.min_x + dx,
            min_z: self.min_z + dz,
            max_x: self.max_x + dx,
            max_z: self.max_z + dz,
        }
    }

    pub fn union(&self, other: &Self) -> Self {
        Self {
            min_x: self.min_x.min(other.min_x),
            min_z: self.min_z.min(other.min_z),
            max_x: self.max_x.max(other.max_x),
            max_z: self.max_z.max(other.max_z),
        }
    }

    pub fn snapped(&self, grid: f32) -> Self {
        if !grid.is_finite() || grid <= 0.0 {
            return *self;
        }
        Self {
            min_x: (self.min_x / grid).round() * grid,
            min_z: (self.min_z / grid).round() * grid,
            max_x: (self.max_x / grid).round() * grid,
            max_z: (self.max_z / grid).round() * grid,
        }
    }

    pub fn chunk_bounds(&self, chunk_size_m: f32, chunk_x: i32, chunk_z: i32) -> Self {
        let min_x = chunk_x as f32 * chunk_size_m;
        let min_z = chunk_z as f32 * chunk_size_m;
        Self {
            min_x,
            min_z,
            max_x: min_x + chunk_size_m,
            max_z: min_z + chunk_size_m,
        }
    }

    pub fn validate(&self, label: &str) -> Result<(), String> {
        if !self.is_finite() {
            return Err(format!("{label} bounds must be finite."));
        }
        if !self.is_ordered()
            || self.width() <= TERRAIN_REGION_BOUNDS_EPSILON
            || self.height() <= TERRAIN_REGION_BOUNDS_EPSILON
        {
            return Err(format!(
                "{label} bounds must be ordered and have positive width and height."
            ));
        }
        Ok(())
    }
}

/// Logical shape used for point/bounds selection. Bounds remain the authoritative
/// page-ownership rectangle; polygons refine the selectable/editable area.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TerrainRegionShape {
    Rect,
    Polygon { points: Vec<[f32; 2]> },
    Lasso { points: Vec<[f32; 2]> },
}

impl Default for TerrainRegionShape {
    fn default() -> Self {
        Self::Rect
    }
}

impl TerrainRegionShape {
    pub fn points(&self) -> Option<&[[f32; 2]]> {
        match self {
            Self::Rect => None,
            Self::Polygon { points } | Self::Lasso { points } => Some(points),
        }
    }

    pub fn contains(&self, bounds: &TerrainRegionBounds, x: f32, z: f32) -> bool {
        if !bounds.contains_point(x, z) {
            return false;
        }
        match self {
            Self::Rect => true,
            Self::Polygon { points } | Self::Lasso { points } => point_in_polygon(points, x, z),
        }
    }

    pub fn validate(&self, bounds: &TerrainRegionBounds, label: &str) -> Result<(), String> {
        let Some(points) = self.points() else {
            return Ok(());
        };
        if points.len() < 3 {
            return Err(format!(
                "{label} polygon needs at least 3 points; received {}.",
                points.len()
            ));
        }
        if points.len() > TERRAIN_MAX_REGION_POLYGON_POINTS {
            return Err(format!(
                "{label} polygon exceeds {TERRAIN_MAX_REGION_POLYGON_POINTS} points."
            ));
        }
        let mut area = 0.0f64;
        for (index, point) in points.iter().enumerate() {
            if !point[0].is_finite() || !point[1].is_finite() {
                return Err(format!("{label} polygon point {index} must be finite."));
            }
            if point[0] < bounds.min_x - TERRAIN_REGION_BOUNDS_EPSILON
                || point[0] > bounds.max_x + TERRAIN_REGION_BOUNDS_EPSILON
                || point[1] < bounds.min_z - TERRAIN_REGION_BOUNDS_EPSILON
                || point[1] > bounds.max_z + TERRAIN_REGION_BOUNDS_EPSILON
            {
                return Err(format!(
                    "{label} polygon point {index} is outside the region bounds."
                ));
            }
            let next = points[(index + 1) % points.len()];
            area += (point[0] as f64 * next[1] as f64) - (next[0] as f64 * point[1] as f64);
        }
        if area.abs() * 0.5 <= 1.0e-4 {
            return Err(format!("{label} polygon has zero area."));
        }
        Ok(())
    }

    pub fn bounds_for_points(points: &[[f32; 2]]) -> TerrainRegionBounds {
        let mut bounds = TerrainRegionBounds {
            min_x: f32::INFINITY,
            min_z: f32::INFINITY,
            max_x: f32::NEG_INFINITY,
            max_z: f32::NEG_INFINITY,
        };
        for point in points {
            bounds.min_x = bounds.min_x.min(point[0]);
            bounds.min_z = bounds.min_z.min(point[1]);
            bounds.max_x = bounds.max_x.max(point[0]);
            bounds.max_z = bounds.max_z.max(point[1]);
        }
        if !bounds.min_x.is_finite() {
            TerrainRegionBounds::default()
        } else {
            bounds
        }
    }
}

/// Global climate authored on the Terrain Root. It is data only in this layer;
/// the renderer/weather systems consume it later.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainClimate {
    pub enabled: bool,
    pub temperature_c: f32,
    pub moisture: f32,
    pub wind_direction_deg: f32,
    pub wind_strength: f32,
    pub snow_line_m: f32,
    pub fog_density: f32,
}

impl Default for TerrainClimate {
    fn default() -> Self {
        Self {
            enabled: true,
            temperature_c: 14.0,
            moisture: 0.5,
            wind_direction_deg: 225.0,
            wind_strength: 0.25,
            snow_line_m: 900.0,
            fog_density: 0.0,
        }
    }
}

impl TerrainClimate {
    pub fn validate(&self) -> Result<(), String> {
        if !self.temperature_c.is_finite() || !(-100.0..=100.0).contains(&self.temperature_c) {
            return Err("climate.temperature_c must be finite and within -100..=100.".to_string());
        }
        if !self.moisture.is_finite() || !(0.0..=1.0).contains(&self.moisture) {
            return Err("climate.moisture must be finite and within 0..=1.".to_string());
        }
        if !self.wind_direction_deg.is_finite() || !(0.0..=360.0).contains(&self.wind_direction_deg)
        {
            return Err(
                "climate.wind_direction_deg must be finite and within 0..=360.".to_string(),
            );
        }
        if !self.wind_strength.is_finite() || !(0.0..=32.0).contains(&self.wind_strength) {
            return Err("climate.wind_strength must be finite and within 0..=32.".to_string());
        }
        if !self.snow_line_m.is_finite() || self.snow_line_m.abs() > 32_768.0 {
            return Err("climate.snow_line_m must be finite and within ±32768.".to_string());
        }
        if !self.fog_density.is_finite() || !(0.0..=1.0).contains(&self.fog_density) {
            return Err("climate.fog_density must be finite and within 0..=1.".to_string());
        }
        Ok(())
    }
}

/// One entry in a region's paint layer stack. It maps directly to a
/// `TerrainLayerDef` when pages are built, and adds authoring-only id,
/// visibility and lock flags.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainLayerPreset {
    /// Stable layer id. Empty ids are normalized to `layer_<index>` on save.
    pub id: String,
    pub name: String,
    pub material: String,
    pub tiling: f32,
    pub preview_color: [u8; 4],
    pub friction: f32,
    pub impact_sound: Option<String>,
    pub visible: bool,
    pub locked: bool,
}

impl Default for TerrainLayerPreset {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            material: String::new(),
            tiling: 1.0,
            preview_color: [150, 150, 150, 255],
            friction: 0.8,
            impact_sound: None,
            visible: true,
            locked: false,
        }
    }
}

impl TerrainLayerPreset {
    pub fn from_def(index: usize, def: &TerrainLayerDef) -> Self {
        Self {
            id: format!("layer_{index}"),
            name: std::path::Path::new(&def.material)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("layer")
                .to_string(),
            material: def.material.clone(),
            tiling: def.tiling,
            preview_color: def.preview_color,
            friction: def.friction,
            impact_sound: def.impact_sound.clone(),
            visible: true,
            locked: false,
        }
    }

    pub fn to_def(&self) -> TerrainLayerDef {
        TerrainLayerDef {
            material: self.material.clone(),
            tiling: self.tiling,
            preview_color: self.preview_color,
            friction: self.friction,
            impact_sound: self.impact_sound.clone(),
        }
    }

    pub fn validate(&self, index: usize, label: &str) -> Result<(), String> {
        if self.id.chars().count() > 64 {
            return Err(format!("{label} layer {index} id exceeds 64 characters."));
        }
        if self.name.chars().count() > 128 {
            return Err(format!(
                "{label} layer {index} name exceeds 128 characters."
            ));
        }
        self.to_def()
            .validate(index)
            .map_err(|error| format!("{label} layer {index}: {error}"))
    }
}

/// One page owned by a region. The full key is `(region uuid, chunk, lod)`;
/// the region uuid is stored on the record, so pages can never be shared or
/// duplicated between regions through this table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainRegionPage {
    pub chunk_x: i32,
    pub chunk_z: i32,
    pub lod: u8,
    pub height_checksum: u32,
    pub layer_checksum: Option<u32>,
    pub height_bytes: u64,
    pub layer_bytes: u64,
    pub revision: u64,
}

impl Default for TerrainRegionPage {
    fn default() -> Self {
        Self {
            chunk_x: 0,
            chunk_z: 0,
            lod: 0,
            height_checksum: 0,
            layer_checksum: None,
            height_bytes: 0,
            layer_bytes: 0,
            revision: 0,
        }
    }
}

impl TerrainRegionPage {
    pub fn key(&self, region: Uuid) -> TerrainRegionPageKey {
        TerrainRegionPageKey {
            region,
            chunk: [self.chunk_x, self.chunk_z],
            lod: self.lod,
        }
    }

    pub fn resident_bytes(&self) -> u64 {
        self.height_bytes.saturating_add(self.layer_bytes)
    }
}

/// Stable logical page key used by authoring APIs and undo records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TerrainRegionPageKey {
    pub region: Uuid,
    pub chunk: [i32; 2],
    pub lod: u8,
}

impl TerrainRegionPageKey {
    pub fn new(region: Uuid, chunk_x: i32, chunk_z: i32, lod: u8) -> Self {
        Self {
            region,
            chunk: [chunk_x, chunk_z],
            lod,
        }
    }

    pub fn chunk_x(&self) -> i32 {
        self.chunk[0]
    }

    pub fn chunk_z(&self) -> i32 {
        self.chunk[1]
    }
}

/// One logical terrain region inside a Terrain Root's asset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainRegionRecord {
    pub uuid: Uuid,
    pub name: String,
    pub bounds: TerrainRegionBounds,
    pub shape: TerrainRegionShape,
    /// Region generation salt. Zero uses the world seed unchanged.
    pub seed: u64,
    /// Optional generator override. None inherits the world generator params.
    #[serde(default)]
    pub generator: Option<TerrainGeneratorParams>,
    /// Optional climate override. None inherits the world climate.
    #[serde(default)]
    pub climate: Option<TerrainClimate>,
    /// Paint layer stack. Empty falls back to the world layer stack.
    pub layers: Vec<TerrainLayerPreset>,
    /// Pages owned by this region, keyed by `(region uuid, chunk, lod)`.
    pub pages: Vec<TerrainRegionPage>,
    /// The placeholder region created with the root.
    pub is_default: bool,
    pub visible: bool,
    pub locked: bool,
    /// Authoring order; stable when regions are created or split.
    pub ordinal: u32,
}

impl Default for TerrainRegionRecord {
    fn default() -> Self {
        Self {
            uuid: Uuid::new_v4(),
            name: "Terrain Region".to_string(),
            bounds: TerrainRegionBounds::default(),
            shape: TerrainRegionShape::Rect,
            seed: 0,
            generator: None,
            climate: None,
            layers: Vec::new(),
            pages: Vec::new(),
            is_default: false,
            visible: true,
            locked: false,
            ordinal: 0,
        }
    }
}

impl TerrainRegionRecord {
    pub fn new(name: impl Into<String>, bounds: TerrainRegionBounds, ordinal: u32) -> Self {
        Self {
            name: name.into(),
            bounds,
            ordinal,
            ..Self::default()
        }
    }

    pub fn effective_seed(&self, world_seed: u64) -> u64 {
        if self.seed == 0 {
            world_seed
        } else {
            mix_seed(world_seed, self.seed)
        }
    }

    /// Generator params actually used by this region.
    pub fn generator_for(&self, world: &TerrainGeneratorParams) -> TerrainGeneratorParams {
        self.generator.as_ref().unwrap_or(world).to_owned()
    }

    /// Climate actually used by this region.
    pub fn climate_for(&self, world: &TerrainClimate) -> TerrainClimate {
        self.climate.unwrap_or(*world)
    }

    pub fn contains_point(&self, x: f32, z: f32) -> bool {
        self.visible && self.shape.contains(&self.bounds, x, z)
    }

    pub fn page(&self, chunk_x: i32, chunk_z: i32, lod: u8) -> Option<&TerrainRegionPage> {
        self.pages
            .iter()
            .find(|page| page.chunk_x == chunk_x && page.chunk_z == chunk_z && page.lod == lod)
    }

    pub fn page_mut(
        &mut self,
        chunk_x: i32,
        chunk_z: i32,
        lod: u8,
    ) -> Option<&mut TerrainRegionPage> {
        self.pages
            .iter_mut()
            .find(|page| page.chunk_x == chunk_x && page.chunk_z == chunk_z && page.lod == lod)
    }

    pub fn has_pages(&self) -> bool {
        !self.pages.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    pub fn layer_defs(&self) -> Vec<TerrainLayerDef> {
        // Hidden layers keep their slot and weight channel so page indices stay
        // stable across visibility toggles. Visibility only affects rendering.
        self.layers.iter().map(TerrainLayerPreset::to_def).collect()
    }

    pub fn validate(&self, world_size_m: f32, label: &str) -> Result<(), String> {
        self.validate_with_extent(world_size_m, TerrainWorldExtent::Bounded, label)
    }

    pub fn validate_with_extent(
        &self,
        world_size_m: f32,
        extent: TerrainWorldExtent,
        label: &str,
    ) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err(format!("{label} name must not be empty."));
        }
        if self.name.chars().count() > TERRAIN_MAX_REGION_NAME_CHARS {
            return Err(format!(
                "{label} name exceeds {TERRAIN_MAX_REGION_NAME_CHARS} characters."
            ));
        }
        self.bounds.validate(&format!("{label} bounds"))?;
        if extent.is_endless() {
            if self.bounds.min_x.abs() > TERRAIN_ENDLESS_MAX_COORD_M
                || self.bounds.max_x.abs() > TERRAIN_ENDLESS_MAX_COORD_M
                || self.bounds.min_z.abs() > TERRAIN_ENDLESS_MAX_COORD_M
                || self.bounds.max_z.abs() > TERRAIN_ENDLESS_MAX_COORD_M
            {
                return Err(format!(
                    "{label} bounds must stay within ±{TERRAIN_ENDLESS_MAX_COORD_M} m in an Endless world."
                ));
            }
        } else if self.bounds.min_x < -TERRAIN_REGION_BOUNDS_EPSILON
            || self.bounds.min_z < -TERRAIN_REGION_BOUNDS_EPSILON
            || self.bounds.max_x > world_size_m + TERRAIN_REGION_BOUNDS_EPSILON
            || self.bounds.max_z > world_size_m + TERRAIN_REGION_BOUNDS_EPSILON
        {
            return Err(format!(
                "{label} bounds must stay inside the 0..={world_size_m} m terrain."
            ));
        }
        self.shape.validate(&self.bounds, label)?;
        if let Some(generator) = &self.generator {
            generator
                .validate()
                .map_err(|error| format!("{label} generator: {error}"))?;
        }
        if let Some(climate) = &self.climate {
            climate
                .validate()
                .map_err(|error| format!("{label} climate: {error}"))?;
        }
        if self.layers.len() > TERRAIN_MAX_LAYERS {
            return Err(format!(
                "{label} exceeds the {TERRAIN_MAX_LAYERS}-layer paint stack limit."
            ));
        }
        let mut ids = std::collections::BTreeSet::new();
        for (index, layer) in self.layers.iter().enumerate() {
            layer.validate(index, label)?;
            if !layer.id.trim().is_empty() && !ids.insert(layer.id.clone()) {
                return Err(format!("{label} layer id '{}' is duplicated.", layer.id));
            }
        }
        if self.pages.len() > TERRAIN_MAX_REGION_PAGES {
            return Err(format!(
                "{label} has {} pages; the limit is {TERRAIN_MAX_REGION_PAGES}.",
                self.pages.len()
            ));
        }
        let mut keys = std::collections::BTreeSet::new();
        for page in &self.pages {
            if !keys.insert((page.chunk_x, page.chunk_z, page.lod)) {
                return Err(format!(
                    "{label} page ({}, {}) lod {} is recorded more than once.",
                    page.chunk_x, page.chunk_z, page.lod
                ));
            }
            if !extent.is_endless() && (page.chunk_x < 0 || page.chunk_z < 0) {
                return Err(format!(
                    "{label} page ({}, {}) has negative chunk coordinates.",
                    page.chunk_x, page.chunk_z
                ));
            }
        }
        Ok(())
    }
}

/// Point-in-polygon test on the XZ plane.
pub fn point_in_polygon(points: &[[f32; 2]], x: f32, z: f32) -> bool {
    if points.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut previous = points.len() - 1;
    for current in 0..points.len() {
        let a = points[current];
        let b = points[previous];
        let crosses = (a[1] > z) != (b[1] > z);
        if crosses {
            let t = (z - a[1]) / (b[1] - a[1]);
            let edge_x = a[0] + t * (b[0] - a[0]);
            if x < edge_x {
                inside = !inside;
            }
        }
        previous = current;
    }
    inside
}

/// Find the visible region containing a point, choosing the smallest bounds
/// area when regions touch or overlap due to legacy data.
pub fn region_at<'a>(
    regions: &'a [TerrainRegionRecord],
    x: f32,
    z: f32,
) -> Option<&'a TerrainRegionRecord> {
    regions
        .iter()
        .filter(|region| region.contains_point(x, z))
        .min_by(|left, right| {
            left.bounds
                .area()
                .partial_cmp(&right.bounds.area())
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| left.uuid.cmp(&right.uuid))
        })
}

/// Find regions whose bounds intersect the requested rectangle.
pub fn regions_in_bounds<'a>(
    regions: &'a [TerrainRegionRecord],
    bounds: &TerrainRegionBounds,
) -> Vec<&'a TerrainRegionRecord> {
    regions
        .iter()
        .filter(|region| region.bounds.intersects(bounds))
        .collect()
}

/// Validate that region bounds do not overlap each other. Regions may touch on
/// an edge so split seams remain exact.
pub fn validate_region_layout(
    regions: &[TerrainRegionRecord],
    world_size_m: f32,
) -> Result<(), String> {
    validate_region_layout_for_extent(regions, world_size_m, TerrainWorldExtent::Bounded)
}

/// Validate region bounds, names, generators and page records for an explicit
/// world extent. Endless worlds accept signed coordinates outside `size_m`
/// within the practical authored range.
pub fn validate_region_layout_for_extent(
    regions: &[TerrainRegionRecord],
    world_size_m: f32,
    extent: TerrainWorldExtent,
) -> Result<(), String> {
    if regions.len() > TERRAIN_MAX_REGIONS {
        return Err(format!(
            "Terrain worlds support at most {TERRAIN_MAX_REGIONS} regions."
        ));
    }
    let mut names = std::collections::BTreeSet::new();
    for (index, region) in regions.iter().enumerate() {
        region.validate_with_extent(world_size_m, extent, &format!("Region {index}"))?;
        if !names.insert(region.name.clone()) {
            return Err(format!("Region name '{}' is duplicated.", region.name));
        }
    }
    for (left_index, left) in regions.iter().enumerate() {
        for right in regions.iter().skip(left_index + 1) {
            if left
                .bounds
                .overlaps_area(&right.bounds, TERRAIN_REGION_BOUNDS_EPSILON)
            {
                return Err(format!(
                    "Regions '{}' and '{}' overlap; resize, move, split or merge them before continuing.",
                    left.name, right.name
                ));
            }
        }
    }
    Ok(())
}
