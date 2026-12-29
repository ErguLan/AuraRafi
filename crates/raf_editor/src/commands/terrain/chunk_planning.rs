use super::*;

/// Inclusive signed chunk range overlapping a terrain-local bounds rectangle.
///
/// Bounded worlds clamp to their fixed chunk grid. Endless worlds keep signed
/// coordinates across negative/positive chunk space (bounded only by the
/// practical authored chunk range).
pub(super) fn chunk_range_for_bounds(
    manifest: &TerrainManifest,
    bounds: &TerrainRegionBounds,
) -> Result<Option<(i32, i32, i32, i32)>, String> {
    bounds
        .validate("Bounds")
        .map_err(|error| format!("Invalid chunk bounds: {error}"))?;
    if !manifest.chunk_size_m.is_finite() || manifest.chunk_size_m <= 0.0 {
        return Err("Terrain manifest has an invalid chunk size.".to_string());
    }
    let chunk = manifest.chunk_size_m;
    let mut start_x = (bounds.min_x / chunk).floor() as i32;
    let mut end_x = (bounds.max_x / chunk).floor() as i32;
    let mut start_z = (bounds.min_z / chunk).floor() as i32;
    let mut end_z = (bounds.max_z / chunk).floor() as i32;
    if manifest.is_endless() {
        let min_coord = -TERRAIN_ENDLESS_MAX_CHUNK_COORD;
        let max_coord = TERRAIN_ENDLESS_MAX_CHUNK_COORD;
        start_x = start_x.clamp(min_coord, max_coord);
        end_x = end_x.clamp(min_coord, max_coord);
        start_z = start_z.clamp(min_coord, max_coord);
        end_z = end_z.clamp(min_coord, max_coord);
    } else {
        let side = manifest.chunks_per_side() as i32;
        if side <= 0 {
            return Err("Terrain manifest has no chunks.".to_string());
        }
        start_x = start_x.clamp(0, side - 1);
        end_x = end_x.clamp(0, side - 1);
        start_z = start_z.clamp(0, side - 1);
        end_z = end_z.clamp(0, side - 1);
    }
    if start_x > end_x || start_z > end_z {
        return Ok(None);
    }
    Ok(Some((start_x, end_x, start_z, end_z)))
}

/// Plans the square of chunks touched by a circular brush.
pub fn plan_brush_chunks(
    manifest: &TerrainManifest,
    x: f32,
    z: f32,
    radius: f32,
    max_chunks: usize,
) -> Result<Vec<ChunkCoord>, String> {
    if !x.is_finite() || !z.is_finite() {
        return Err("Brush center must be finite.".to_string());
    }
    if !radius.is_finite()
        || !(TERRAIN_MIN_EDIT_RADIUS_M..=TERRAIN_MAX_EDIT_RADIUS_M).contains(&radius)
    {
        return Err(format!(
            "Brush radius must be within {TERRAIN_MIN_EDIT_RADIUS_M}..={TERRAIN_MAX_EDIT_RADIUS_M} m."
        ));
    }
    let side = manifest.chunks_per_side() as i32;
    if side <= 0 {
        return Err("Terrain manifest has no chunks.".to_string());
    }
    let chunk = manifest.chunk_size_m;
    if !chunk.is_finite() || chunk <= 0.0 {
        return Err("Terrain manifest has an invalid chunk size.".to_string());
    }
    let min_x = x - radius;
    let max_x = x + radius;
    let min_z = z - radius;
    let max_z = z + radius;
    let (start_x, end_x, start_z, end_z) = if manifest.is_endless() {
        let min_coord = -TERRAIN_ENDLESS_MAX_CHUNK_COORD;
        let max_coord = TERRAIN_ENDLESS_MAX_CHUNK_COORD;
        let sx = ((min_x / chunk).floor() as i64).clamp(min_coord as i64, max_coord as i64) as i32;
        let ex = ((max_x / chunk).floor() as i64).clamp(min_coord as i64, max_coord as i64) as i32;
        let sz = ((min_z / chunk).floor() as i64).clamp(min_coord as i64, max_coord as i64) as i32;
        let ez = ((max_z / chunk).floor() as i64).clamp(min_coord as i64, max_coord as i64) as i32;
        (sx, ex, sz, ez)
    } else {
        if max_x < 0.0 || max_z < 0.0 || min_x > manifest.size_m || min_z > manifest.size_m {
            return Ok(Vec::new());
        }
        let sx = (min_x / chunk).floor().max(0.0).min((side - 1) as f32) as i32;
        let ex = (max_x / chunk).floor().min((side - 1) as f32).max(0.0) as i32;
        let sz = (min_z / chunk).floor().max(0.0).min((side - 1) as f32) as i32;
        let ez = (max_z / chunk).floor().min((side - 1) as f32).max(0.0) as i32;
        (sx, ex, sz, ez)
    };
    if start_x > end_x || start_z > end_z {
        return Ok(Vec::new());
    }
    let mut chunks = Vec::new();
    for chunk_z in start_z..=end_z {
        for chunk_x in start_x..=end_x {
            let chunk = ChunkCoord::new(chunk_x, chunk_z);
            if !manifest.contains_chunk(chunk) {
                continue;
            }
            let cell_min_x = chunk_x as f32 * manifest.chunk_size_m;
            let cell_min_z = chunk_z as f32 * manifest.chunk_size_m;
            let cell_max_x = cell_min_x + manifest.chunk_size_m;
            let cell_max_z = cell_min_z + manifest.chunk_size_m;
            let intersects = cell_max_x >= min_x
                && cell_min_x <= max_x
                && cell_max_z >= min_z
                && cell_min_z <= max_z;
            if intersects {
                chunks.push(chunk);
                if chunks.len() > max_chunks {
                    return Err(format!(
                        "Brush touches {} chunks; the limit is {max_chunks}. Reduce the radius or raise max_chunks.",
                        chunks.len()
                    ));
                }
            }
        }
    }
    Ok(chunks)
}

/// Plans every chunk whose footprint overlaps a terrain-local rectangle.
///
/// Chunks are emitted in deterministic `(z, x)` order and the result is capped
/// by `max_chunks` only when a finite budget is supplied. Endless worlds keep
/// signed chunk coordinates.
pub fn plan_fill_chunks(
    manifest: &TerrainManifest,
    bounds: &TerrainRegionBounds,
    max_chunks: usize,
) -> Result<Vec<ChunkCoord>, String> {
    bounds
        .validate("Fill")
        .map_err(|error| format!("Invalid fill bounds: {error}"))?;
    let Some((start_x, end_x, start_z, end_z)) = chunk_range_for_bounds(manifest, bounds)? else {
        return Ok(Vec::new());
    };
    let mut chunks = Vec::new();
    for chunk_z in start_z..=end_z {
        for chunk_x in start_x..=end_x {
            let chunk = ChunkCoord::new(chunk_x, chunk_z);
            if !manifest.contains_chunk(chunk) {
                continue;
            }
            let chunk_bounds = manifest.chunk_world_bounds(chunk);
            if !bounds.overlaps_area(&chunk_bounds, TERRAIN_REGION_BOUNDS_EPSILON) {
                continue;
            }
            chunks.push(chunk);
            if chunks.len() > max_chunks {
                return Err(format!(
                    "Fill touches {} chunks; the limit is {max_chunks}. Narrow the radius, split the region or raise max_chunks.",
                    chunks.len()
                ));
            }
        }
    }
    Ok(chunks)
}

/// Plans every chunk of a bounded manifest, bounded only by an explicit
/// `max_chunks` budget. Endless worlds are unbounded and require an explicit
/// region/bounds/radius selection instead.
pub fn plan_bake_chunks(
    manifest: &TerrainManifest,
    max_chunks: usize,
) -> Result<Vec<ChunkCoord>, String> {
    if manifest.is_endless() {
        return Err(
            "Endless terrain bake requires a region, bounds or radius selection.".to_string(),
        );
    }
    let side = manifest.chunks_per_side() as i32;
    if side <= 0 {
        return Err("Terrain manifest has no chunks.".to_string());
    }
    let count = (side as usize).saturating_mul(side as usize);
    if count > max_chunks {
        return Err(format!(
            "Terrain has {count} chunks; the limit is {max_chunks}. Use a radius bake or raise max_chunks."
        ));
    }
    let mut chunks = Vec::with_capacity(count);
    for z in 0..side {
        for x in 0..side {
            let chunk = ChunkCoord::new(x, z);
            if !manifest.contains_chunk(chunk) {
                continue;
            }
            chunks.push(chunk);
        }
    }
    Ok(chunks)
}

pub(super) fn all_lods_for(manifest: &TerrainManifest) -> Vec<u8> {
    let builder = TerrainPageBuilder::new(manifest.clone());
    match builder {
        Ok(builder) => (0..=builder.max_lod()).collect(),
        Err(_) => vec![0],
    }
}
