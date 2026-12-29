//! Logical region operations for `.rterrain` documents.
//!
//! These helpers mutate manifest metadata and page ownership only. Page bytes
//! stay keyed by the global chunk grid; split/merge/resize/move move ownership
//! between regions instead of duplicating height fields. Split at any point
//! shares the exact page data, so border samples stay identical.

use raf_core::terrain::{
    point_in_polygon, TerrainRegionBounds, TerrainRegionPage, TerrainRegionRecord,
    TerrainRegionShape, TERRAIN_ENDLESS_MAX_COORD_M, TERRAIN_REGION_BOUNDS_EPSILON,
};
use uuid::Uuid;

use super::manifest::{TerrainManifest, TerrainManifestError};

/// Result of splitting one region.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainRegionSplit {
    /// Region that keeps the original UUID and receives the remainder.
    pub remainder: Uuid,
    /// New region created for the selected side.
    pub created: TerrainRegionRecord,
    /// True when the empty default placeholder was replaced.
    pub replaced_default: bool,
    pub pages_moved: usize,
}

/// Result of merging regions.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainRegionMerge {
    pub target: Uuid,
    pub removed: Vec<Uuid>,
    pub pages_moved: usize,
}

/// Result of a resize/move that may orphan pages outside all regions.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainRegionLayoutChange {
    pub region: Uuid,
    pub pages_reassigned: usize,
    pub orphaned_pages: Vec<TerrainRegionPage>,
}

/// Split one region along an axis at a terrain-local coordinate.
pub fn split_region_at(
    manifest: &mut TerrainManifest,
    region_uuid: Uuid,
    axis: char,
    at: f32,
    created_name: impl Into<String>,
) -> Result<TerrainRegionSplit, TerrainManifestError> {
    let index = manifest.region_index(region_uuid).ok_or_else(|| {
        TerrainManifestError::Invalid(format!("Region {region_uuid} does not exist."))
    })?;
    let source = manifest.regions[index].clone();
    if !at.is_finite() {
        return Err(TerrainManifestError::Invalid(
            "Split coordinate must be finite.".to_string(),
        ));
    }
    let (remainder_bounds, created_bounds) = match axis.to_ascii_lowercase() {
        'x' => {
            if at <= source.bounds.min_x + TERRAIN_REGION_BOUNDS_EPSILON
                || at >= source.bounds.max_x - TERRAIN_REGION_BOUNDS_EPSILON
            {
                return Err(TerrainManifestError::Invalid(format!(
                    "Split x={at} must be strictly inside {}..{}.",
                    source.bounds.min_x, source.bounds.max_x
                )));
            }
            (
                TerrainRegionBounds::new(
                    source.bounds.min_x,
                    source.bounds.min_z,
                    at,
                    source.bounds.max_z,
                ),
                TerrainRegionBounds::new(
                    at,
                    source.bounds.min_z,
                    source.bounds.max_x,
                    source.bounds.max_z,
                ),
            )
        }
        'z' => {
            if at <= source.bounds.min_z + TERRAIN_REGION_BOUNDS_EPSILON
                || at >= source.bounds.max_z - TERRAIN_REGION_BOUNDS_EPSILON
            {
                return Err(TerrainManifestError::Invalid(format!(
                    "Split z={at} must be strictly inside {}..{}.",
                    source.bounds.min_z, source.bounds.max_z
                )));
            }
            (
                TerrainRegionBounds::new(
                    source.bounds.min_x,
                    source.bounds.min_z,
                    source.bounds.max_x,
                    at,
                ),
                TerrainRegionBounds::new(
                    source.bounds.min_x,
                    at,
                    source.bounds.max_x,
                    source.bounds.max_z,
                ),
            )
        }
        other => {
            return Err(TerrainManifestError::Invalid(format!(
                "Split axis '{other}' must be x or z."
            )))
        }
    };

    let next_ordinal = manifest
        .regions
        .iter()
        .map(|region| region.ordinal)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let mut created = TerrainRegionRecord::new(created_name, created_bounds, next_ordinal);
    created.uuid = manifest.deterministic_region_uuid(next_ordinal);
    created.seed = source.seed;
    created.generator = source.generator;
    created.climate = source.climate;
    created.layers = source.layers.clone();
    created.visible = true;

    manifest.regions[index].bounds = remainder_bounds;
    manifest.regions[index].shape = TerrainRegionShape::Rect;
    manifest.regions.push(created.clone());
    let orphaned = manifest.reassign_pages_by_overlap();
    if !orphaned.is_empty() {
        return Err(TerrainManifestError::Invalid(
            "Split produced pages outside both regions.".to_string(),
        ));
    }
    let move_pages = manifest
        .region(created.uuid)
        .map_or(0, |region| region.pages.len());
    let created = manifest.region(created.uuid).cloned().unwrap_or(created);
    Ok(TerrainRegionSplit {
        remainder: region_uuid,
        created,
        replaced_default: false,
        pages_moved: move_pages,
    })
}

/// Split a region using a polygon/lasso selection. The selection is reduced to
/// its bounding slab on the longer axis, falling back to the other axis when the
/// selection starts exactly on the region edge. The created region keeps the
/// polygon shape for point selection and brushes.
pub fn split_region_by_points(
    manifest: &mut TerrainManifest,
    region_uuid: Uuid,
    points: Vec<[f32; 2]>,
    lasso: bool,
    created_name: impl Into<String>,
) -> Result<TerrainRegionSplit, TerrainManifestError> {
    if points.len() < 3 {
        return Err(TerrainManifestError::Invalid(
            "Polygon/lasso split needs at least 3 points.".to_string(),
        ));
    }
    let index = manifest.region_index(region_uuid).ok_or_else(|| {
        TerrainManifestError::Invalid(format!("Region {region_uuid} does not exist."))
    })?;
    let source_bounds = manifest.regions[index].bounds;
    for (point_index, point) in points.iter().enumerate() {
        if !point[0].is_finite() || !point[1].is_finite() {
            return Err(TerrainManifestError::Invalid(format!(
                "Polygon point {point_index} must be finite."
            )));
        }
        if !source_bounds.contains_point(point[0], point[1]) {
            return Err(TerrainManifestError::Invalid(format!(
                "Polygon point {point_index} is outside region '{}'.",
                manifest.regions[index].name
            )));
        }
    }
    let selection = TerrainRegionShape::bounds_for_points(&points);
    let longer = if selection.width() >= selection.height() {
        'x'
    } else {
        'z'
    };
    let shorter = if longer == 'x' { 'z' } else { 'x' };
    let split_at = |axis: char| {
        if axis == 'x' {
            selection.min_x
        } else {
            selection.min_z
        }
    };
    let is_interior = |axis: char| {
        let at = split_at(axis);
        let (min, max) = if axis == 'x' {
            (source_bounds.min_x, source_bounds.max_x)
        } else {
            (source_bounds.min_z, source_bounds.max_z)
        };
        at > min + TERRAIN_REGION_BOUNDS_EPSILON && at < max - TERRAIN_REGION_BOUNDS_EPSILON
    };
    // The created side owns the polygon and the remainder keeps the
    // opposite slab, so both regions cover the original area without overlap.
    // Prefer the longer selection axis, but fall back to the other axis when
    // the selection starts exactly on the region edge (a common lasso case).
    let axis = if is_interior(longer) {
        longer
    } else if is_interior(shorter) {
        shorter
    } else {
        return Err(TerrainManifestError::Invalid(
            "Polygon/lasso selection leaves no interior split line on either region axis."
                .to_string(),
        ));
    };
    let at = split_at(axis);
    let mut split = split_region_at(manifest, region_uuid, axis, at, created_name)?;
    if let Some(created) = manifest.region_mut(split.created.uuid) {
        created.shape = if lasso {
            TerrainRegionShape::Lasso { points }
        } else {
            TerrainRegionShape::Polygon { points }
        };
        // The split result is cloned before the shape is attached; refresh it
        // so callers (UI panels, Agent/CLI JSON) see the final polygon/lasso.
        split.created = created.clone();
    }
    Ok(split)
}

/// Merge source regions into the target. Pages move without duplicating bytes.
pub fn merge_regions(
    manifest: &mut TerrainManifest,
    target_uuid: Uuid,
    source_uuids: &[Uuid],
) -> Result<TerrainRegionMerge, TerrainManifestError> {
    let target_index = manifest.region_index(target_uuid).ok_or_else(|| {
        TerrainManifestError::Invalid(format!("Region {target_uuid} does not exist."))
    })?;
    if source_uuids.is_empty() {
        return Err(TerrainManifestError::Invalid(
            "Merge requires at least one source region.".to_string(),
        ));
    }
    let mut sources = Vec::new();
    for source in source_uuids {
        if *source == target_uuid {
            return Err(TerrainManifestError::Invalid(
                "A region cannot be merged into itself.".to_string(),
            ));
        }
        if !sources.contains(source) {
            sources.push(*source);
        }
    }
    let mut union = manifest.regions[target_index].bounds;
    let mut pages_moved = 0usize;
    for source in &sources {
        let index = manifest.region_index(*source).ok_or_else(|| {
            TerrainManifestError::Invalid(format!("Region {source} does not exist."))
        })?;
        union = union.union(&manifest.regions[index].bounds);
        pages_moved += manifest.regions[index].pages.len();
    }
    let target_pages = std::mem::take(&mut manifest.regions[target_index].pages);
    manifest.regions[target_index].bounds = union;
    manifest.regions[target_index].shape = TerrainRegionShape::Rect;
    manifest.regions[target_index].pages = target_pages;
    for source in &sources {
        if let Some(index) = manifest.region_index(*source) {
            let mut removed = manifest.regions.remove(index);
            if let Some(target) = manifest.region_mut(target_uuid) {
                target.pages.append(&mut removed.pages);
            }
        }
    }
    if let Some(target) = manifest.region_mut(target_uuid) {
        target.pages.sort_by_key(|page| {
            (
                page.chunk_z,
                page.chunk_x,
                page.lod,
                std::cmp::Reverse(page.revision),
            )
        });
        target
            .pages
            .dedup_by_key(|page| (page.chunk_x, page.chunk_z, page.lod));
    }
    Ok(TerrainRegionMerge {
        target: target_uuid,
        removed: sources,
        pages_moved,
    })
}

fn validate_bounds_for_extent(
    manifest: &TerrainManifest,
    bounds: &TerrainRegionBounds,
    label: &str,
) -> Result<(), TerrainManifestError> {
    if manifest.is_endless() {
        if bounds.min_x.abs() > TERRAIN_ENDLESS_MAX_COORD_M
            || bounds.max_x.abs() > TERRAIN_ENDLESS_MAX_COORD_M
            || bounds.min_z.abs() > TERRAIN_ENDLESS_MAX_COORD_M
            || bounds.max_z.abs() > TERRAIN_ENDLESS_MAX_COORD_M
        {
            return Err(TerrainManifestError::Invalid(format!(
                "{label} must stay within +/-{TERRAIN_ENDLESS_MAX_COORD_M} m in an Endless world."
            )));
        }
    } else if bounds.min_x < -TERRAIN_REGION_BOUNDS_EPSILON
        || bounds.min_z < -TERRAIN_REGION_BOUNDS_EPSILON
        || bounds.max_x > manifest.size_m + TERRAIN_REGION_BOUNDS_EPSILON
        || bounds.max_z > manifest.size_m + TERRAIN_REGION_BOUNDS_EPSILON
    {
        return Err(TerrainManifestError::Invalid(format!(
            "{label} must stay inside the 0..={} m terrain.",
            manifest.size_m
        )));
    }
    Ok(())
}

/// Resize one region. Page ownership is recomputed by chunk center and pages
/// that no longer belong to any region are returned for journaling/deletion.
pub fn resize_region(
    manifest: &mut TerrainManifest,
    region_uuid: Uuid,
    bounds: TerrainRegionBounds,
) -> Result<TerrainRegionLayoutChange, TerrainManifestError> {
    let index = manifest.region_index(region_uuid).ok_or_else(|| {
        TerrainManifestError::Invalid(format!("Region {region_uuid} does not exist."))
    })?;
    bounds
        .validate("Region")
        .map_err(TerrainManifestError::Invalid)?;
    validate_bounds_for_extent(manifest, &bounds, "Region bounds")?;
    ensure_no_overlap(manifest, index, &bounds)?;
    let region = &mut manifest.regions[index];
    region.bounds = bounds;
    region.shape = TerrainRegionShape::Rect;
    let orphaned = manifest.reassign_pages_by_overlap();
    Ok(TerrainRegionLayoutChange {
        region: region_uuid,
        pages_reassigned: manifest.all_region_pages().count(),
        orphaned_pages: orphaned.into_iter().map(|(_, page)| page).collect(),
    })
}

/// Move one region by a terrain-local XZ offset.
pub fn move_region(
    manifest: &mut TerrainManifest,
    region_uuid: Uuid,
    dx: f32,
    dz: f32,
) -> Result<TerrainRegionLayoutChange, TerrainManifestError> {
    if !dx.is_finite() || !dz.is_finite() {
        return Err(TerrainManifestError::Invalid(
            "Region move offset must be finite.".to_string(),
        ));
    }
    let index = manifest.region_index(region_uuid).ok_or_else(|| {
        TerrainManifestError::Invalid(format!("Region {region_uuid} does not exist."))
    })?;
    let bounds = manifest.regions[index].bounds.translated(dx, dz);
    bounds
        .validate("Region")
        .map_err(TerrainManifestError::Invalid)?;
    validate_bounds_for_extent(manifest, &bounds, "Moved region")?;
    ensure_no_overlap(manifest, index, &bounds)?;
    let region = &mut manifest.regions[index];
    region.bounds = bounds;
    if let TerrainRegionShape::Polygon { points } | TerrainRegionShape::Lasso { points } =
        &mut region.shape
    {
        for point in points {
            point[0] += dx;
            point[1] += dz;
        }
    }
    let orphaned = manifest.reassign_pages_by_overlap();
    Ok(TerrainRegionLayoutChange {
        region: region_uuid,
        pages_reassigned: manifest.all_region_pages().count(),
        orphaned_pages: orphaned.into_iter().map(|(_, page)| page).collect(),
    })
}

/// Duplicate region metadata without copying pages. The copy starts with no
/// authored surface and is offset to remain outside the source bounds.
pub fn duplicate_region(
    manifest: &mut TerrainManifest,
    region_uuid: Uuid,
    name: Option<String>,
    offset: Option<[f32; 2]>,
) -> Result<TerrainRegionRecord, TerrainManifestError> {
    if manifest.regions.len() >= raf_core::terrain::TERRAIN_MAX_REGIONS {
        return Err(TerrainManifestError::Invalid(format!(
            "Terrain worlds support at most {} regions.",
            raf_core::terrain::TERRAIN_MAX_REGIONS
        )));
    }
    let source = manifest.region(region_uuid).cloned().ok_or_else(|| {
        TerrainManifestError::Invalid(format!("Region {region_uuid} does not exist."))
    })?;
    let [dx, dz] = offset.unwrap_or([source.bounds.width() + 1.0, 0.0]);
    if !dx.is_finite() || !dz.is_finite() {
        return Err(TerrainManifestError::Invalid(
            "Duplicate offset must be finite.".to_string(),
        ));
    }
    let fits = |manifest: &TerrainManifest, bounds: &TerrainRegionBounds| -> bool {
        if manifest.is_endless() {
            bounds.min_x.abs() <= TERRAIN_ENDLESS_MAX_COORD_M
                && bounds.max_x.abs() <= TERRAIN_ENDLESS_MAX_COORD_M
                && bounds.min_z.abs() <= TERRAIN_ENDLESS_MAX_COORD_M
                && bounds.max_z.abs() <= TERRAIN_ENDLESS_MAX_COORD_M
        } else {
            bounds.min_x >= -TERRAIN_REGION_BOUNDS_EPSILON
                && bounds.min_z >= -TERRAIN_REGION_BOUNDS_EPSILON
                && bounds.max_x <= manifest.size_m + TERRAIN_REGION_BOUNDS_EPSILON
                && bounds.max_z <= manifest.size_m + TERRAIN_REGION_BOUNDS_EPSILON
        }
    };
    let mut bounds = source.bounds.translated(dx, dz);
    if !fits(manifest, &bounds) {
        // Fall back to the opposite X side when the requested offset is out of
        // bounds. If both are impossible the duplicate is rejected.
        bounds = source
            .bounds
            .translated(-(source.bounds.width() + 1.0), 0.0);
    }
    if !fits(manifest, &bounds) {
        return Err(TerrainManifestError::Invalid(
            "Duplicated region would leave the terrain bounds.".to_string(),
        ));
    }
    for region in &manifest.regions {
        if region
            .bounds
            .overlaps_area(&bounds, TERRAIN_REGION_BOUNDS_EPSILON)
        {
            return Err(TerrainManifestError::Invalid(format!(
                "Duplicated region overlaps '{}'; pass a free offset.",
                region.name
            )));
        }
    }
    let next_ordinal = manifest
        .regions
        .iter()
        .map(|region| region.ordinal)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let mut duplicate = source.clone();
    duplicate.uuid = Uuid::new_v4();
    duplicate.name = name.unwrap_or_else(|| format!("{} (copy)", source.name));
    let actual_dx = bounds.min_x - source.bounds.min_x;
    let actual_dz = bounds.min_z - source.bounds.min_z;
    duplicate.bounds = bounds;
    duplicate.pages.clear();
    duplicate.is_default = false;
    duplicate.ordinal = next_ordinal;
    if let TerrainRegionShape::Polygon { points } | TerrainRegionShape::Lasso { points } =
        &mut duplicate.shape
    {
        for point in points {
            point[0] += actual_dx;
            point[1] += actual_dz;
        }
    }
    manifest.regions.push(duplicate.clone());
    Ok(duplicate)
}

/// Point-in-polygon selection helper for Agent/CLI callers.
pub fn region_points_contain(points: &[[f32; 2]], x: f32, z: f32) -> bool {
    point_in_polygon(points, x, z)
}

fn ensure_no_overlap(
    manifest: &TerrainManifest,
    excluded_index: usize,
    bounds: &TerrainRegionBounds,
) -> Result<(), TerrainManifestError> {
    for (index, region) in manifest.regions.iter().enumerate() {
        if index == excluded_index {
            continue;
        }
        if region
            .bounds
            .overlaps_area(bounds, TERRAIN_REGION_BOUNDS_EPSILON)
        {
            return Err(TerrainManifestError::Invalid(format!(
                "Region bounds overlap '{}'; resize, move or split first.",
                region.name
            )));
        }
    }
    Ok(())
}
