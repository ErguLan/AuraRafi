use super::*;

fn ensure_no_region_overlap(
    manifest: &TerrainManifest,
    excluded_index: usize,
    bounds: &TerrainRegionBounds,
) -> Result<(), String> {
    for (index, region) in manifest.regions.iter().enumerate() {
        if index == excluded_index {
            continue;
        }
        if region
            .bounds
            .overlaps_area(bounds, TERRAIN_REGION_BOUNDS_EPSILON)
        {
            return Err(format!(
                "Region bounds overlap '{}'; resize, move or split first.",
                region.name
            ));
        }
    }
    Ok(())
}

pub(super) fn resize_region_for_extent(
    manifest: &mut TerrainManifest,
    region_uuid: Uuid,
    bounds: TerrainRegionBounds,
) -> Result<raf_assets::terrain::TerrainRegionLayoutChange, String> {
    let index = manifest
        .region_index(region_uuid)
        .ok_or_else(|| format!("Region {region_uuid} does not exist."))?;
    validate_bounds_for_manifest(manifest, &bounds, "Region")?;
    ensure_no_region_overlap(manifest, index, &bounds)?;
    let region = &mut manifest.regions[index];
    region.bounds = bounds;
    region.shape = TerrainRegionShape::Rect;
    let orphaned = manifest.reassign_pages_by_overlap();
    Ok(raf_assets::terrain::TerrainRegionLayoutChange {
        region: region_uuid,
        pages_reassigned: manifest.all_region_pages().count(),
        orphaned_pages: orphaned.into_iter().map(|(_, page)| page).collect(),
    })
}

pub(super) fn move_region_for_extent(
    manifest: &mut TerrainManifest,
    region_uuid: Uuid,
    dx: f32,
    dz: f32,
) -> Result<raf_assets::terrain::TerrainRegionLayoutChange, String> {
    if !dx.is_finite() || !dz.is_finite() {
        return Err("Region move offset must be finite.".to_string());
    }
    let index = manifest
        .region_index(region_uuid)
        .ok_or_else(|| format!("Region {region_uuid} does not exist."))?;
    let bounds = manifest.regions[index].bounds.translated(dx, dz);
    validate_bounds_for_manifest(manifest, &bounds, "Moved region")?;
    ensure_no_region_overlap(manifest, index, &bounds)?;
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
    Ok(raf_assets::terrain::TerrainRegionLayoutChange {
        region: region_uuid,
        pages_reassigned: manifest.all_region_pages().count(),
        orphaned_pages: orphaned.into_iter().map(|(_, page)| page).collect(),
    })
}

pub(super) fn duplicate_region_for_extent(
    manifest: &mut TerrainManifest,
    region_uuid: Uuid,
    name: Option<String>,
    offset: Option<[f32; 2]>,
) -> Result<TerrainRegionRecord, String> {
    if manifest.regions.len() >= TERRAIN_MAX_REGIONS {
        return Err(format!(
            "Terrain worlds support at most {TERRAIN_MAX_REGIONS} regions."
        ));
    }
    let source = manifest
        .region(region_uuid)
        .cloned()
        .ok_or_else(|| format!("Region {region_uuid} does not exist."))?;
    let [dx, dz] = offset.unwrap_or([source.bounds.width() + 1.0, 0.0]);
    if !dx.is_finite() || !dz.is_finite() {
        return Err("Duplicate offset must be finite.".to_string());
    }
    let requested = source.bounds.translated(dx, dz);
    let mut bounds = requested;
    if validate_bounds_for_manifest(manifest, &bounds, "Duplicated region").is_err() {
        bounds = source
            .bounds
            .translated(-(source.bounds.width() + 1.0), 0.0);
    }
    validate_bounds_for_manifest(manifest, &bounds, "Duplicated region")?;
    for region in &manifest.regions {
        if region
            .bounds
            .overlaps_area(&bounds, TERRAIN_REGION_BOUNDS_EPSILON)
        {
            return Err(format!(
                "Duplicated region overlaps '{}'; pass a free offset.",
                region.name
            ));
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
