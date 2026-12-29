use super::*;

pub(super) fn summary_json(summary: &TerrainAssetSummary) -> Value {
    json!({
        "ok": true,
        "path": summary.reference,
        "name": summary.name,
        "seed": summary.seed,
        "extent": summary.extent.as_str(),
        "endless": summary.extent.is_endless(),
        "generator": summary.generator,
        "climate": {
            "enabled": summary.climate.enabled,
            "temperature_c": summary.climate.temperature_c,
            "moisture": summary.climate.moisture,
            "wind_direction_deg": summary.climate.wind_direction_deg,
            "wind_strength": summary.climate.wind_strength,
            "snow_line_m": summary.climate.snow_line_m,
            "fog_density": summary.climate.fog_density,
        },
        "size_m": summary.size_m,
        "base_height_m": summary.base_height_m,
        "height_resolution_m": summary.height_resolution_m,
        "height_scale_m": summary.height_scale_m,
        "chunk_size_m": summary.chunk_size_m,
        "chunks_per_side": summary.chunks_per_side,
        "samples_per_chunk": summary.samples_per_chunk,
        "max_lod": summary.max_lod,
        "collision": summary.collision,
        "layers": summary.layer_names,
        "layer_count": summary.layer_count,
        "auto_rules": summary.auto_rules,
        "height_pages": summary.height_pages,
        "layer_pages": summary.layer_pages,
        "page_bytes": summary.page_bytes,
        "expected_height_pages": summary.expected_height_pages,
        "expected_layer_pages": summary.expected_layer_pages,
        "missing_height_pages": summary.missing_height_pages,
        "missing_layer_pages": summary.missing_layer_pages,
        "missing_samples": summary.missing_samples,
        "region_model": summary.region_model,
        "procedural_surface": summary.procedural_surface,
        "flat_canvas": summary.flat_canvas,
        "region_count": summary.region_count,
        "empty_region_count": summary.empty_region_count,
        "page_records": summary.page_records,
        "regions": summary.regions.iter().map(|region| json!({
            "uuid": region.uuid,
            "name": region.name,
            "bounds": region.bounds,
            "seed": region.seed,
            "generator": region.generator,
            "climate": region.climate,
            "has_generator": region.generator.is_some(),
            "has_climate": region.climate.is_some(),
            "pages": region.pages,
            "empty": region.empty,
            "layers": region.layers,
            "visible": region.visible,
            "locked": region.locked,
            "is_default": region.is_default,
            "ordinal": region.ordinal,
        })).collect::<Vec<_>>(),
    })
}

pub(super) fn chunk_json(chunk: &TerrainAffectedChunk) -> Value {
    json!({
        "x": chunk.x,
        "z": chunk.z,
        "lod": chunk.lod,
        "path": chunk.path,
        "existed": chunk.existed,
    })
}

pub(super) fn chunk_coord_json(chunk: &ChunkCoord) -> Value {
    json!({"x": chunk.x, "z": chunk.z})
}
