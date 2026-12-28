//! Terrain foundation: deterministic height fields, layers, roads, and
//! instance data.
//!
//! This module intentionally contains no renderer, runtime physics, editor UI,
//! or scene-node field. `raf_assets::terrain` builds on these types to provide
//! the `.rterrain` manifest, binary chunk pages, and the streamer.

pub mod brush;
pub mod generator;
pub mod heightfield;
pub mod layers;
pub mod presets;
pub mod regions;
pub mod road;
pub mod surface;
pub mod types;

#[cfg(test)]
mod tests;

pub use brush::{
    apply_height_brush, TerrainBrushFalloff, TerrainBrushMode, TerrainBrushStroke,
    TerrainBrushSymmetry, TERRAIN_MAX_BRUSH_RADIUS_M, TERRAIN_MAX_BRUSH_SPACING_M,
    TERRAIN_MAX_BRUSH_STRENGTH_M, TERRAIN_MAX_FALLOFF_SAMPLES, TERRAIN_MAX_TERRACE_STEP_M,
    TERRAIN_MIN_BRUSH_RADIUS_M,
};
pub use generator::{hash_lattice, value_noise, TerrainGenerator, TERRAIN_GENERATOR_VERSION};
pub use heightfield::{
    chunk_cells, chunk_point_hash, dequantize_height_m, heightfield_hash, lod_samples,
    max_lod_for_cells, quantize_height_m, triangle_indices_for_resolution, ChunkCoord, HeightField,
    HeightFieldError, TerrainBounds, TerrainSurfaceSample, TERRAIN_CHUNK_SAMPLES,
    TERRAIN_CHUNK_SIZE_M, TERRAIN_CHUNK_STEP_M, TERRAIN_MAX_PAGE_GRID, TERRAIN_PAGE_HALO,
};
pub use layers::{
    decode_layer_weights, evaluate_layer_weights, quantize_layer_weights, validate_layers,
    TerrainAutoRule, TerrainLayerDef, TERRAIN_IMPACT_SOUND_EXTENSIONS, TERRAIN_MATERIAL_EXTENSION,
};
pub use presets::{
    render_preset_preview, terrain_preset, terrain_preset_rows, terrain_presets, TerrainPreset,
    TerrainPresetPreview, TERRAIN_DEFERRED_TEMPLATES, TERRAIN_PRESET_IDS,
    TERRAIN_PREVIEW_DEFAULT_PX, TERRAIN_PREVIEW_MAX_PX, TERRAIN_PREVIEW_MIN_PX,
};
pub use regions::{
    point_in_polygon, region_at, regions_in_bounds, validate_region_layout,
    validate_region_layout_for_extent, TerrainClimate,
    TerrainLayerPreset, TerrainRegionBounds, TerrainRegionPage, TerrainRegionPageKey,
    TerrainRegionRecord, TerrainRegionShape, TERRAIN_MAX_REGIONS, TERRAIN_MAX_REGION_NAME_CHARS,
    TERRAIN_MAX_REGION_PAGES, TERRAIN_MAX_REGION_POLYGON_POINTS, TERRAIN_REGION_BOUNDS_EPSILON,
};
pub use road::{
    RoadArcLengthTable, RoadCarve, RoadComponent, RoadError, RoadNearest, RoadNetwork, RoadPath,
    RoadSample, RoadSpline, TERRAIN_MAX_ROAD_CARVE_DEPTH_M, TERRAIN_MAX_ROAD_POINTS,
    TERRAIN_MAX_ROAD_PRIORITY, TERRAIN_MAX_ROAD_SAMPLES, TERRAIN_MAX_ROAD_SAMPLE_STEP_M,
    TERRAIN_MIN_ROAD_SAMPLE_STEP_M,
};
pub use surface::{
    RadialDeform, RadialDeformKind, SurfaceDeformReport, SurfaceDeformTarget, SurfaceHit,
    SurfaceTargetId, SurfaceTargetKind,
};
pub use types::{
    mix_seed, validate_asset_path, TerrainAssetRef, TerrainComponent, TerrainGeneratorParams,
    TerrainNoiseKind, TerrainRegionComponent, TerrainTerraceParams, TerrainWarpParams,
    TerrainWorldExtent, TERRAIN_ENDLESS_MAX_CHUNK_COORD, TERRAIN_ENDLESS_MAX_COORD_M,
    TERRAIN_MANIFEST_EXTENSION, TERRAIN_MAX_ASSET_PATH_BYTES, TERRAIN_MAX_AUTO_RULES,
    TERRAIN_MAX_CHUNKS_PER_SIDE, TERRAIN_MAX_CHUNK_SIZE_M, TERRAIN_MAX_HEIGHT_EXAGGERATION,
    TERRAIN_MAX_HEIGHT_RESOLUTION_M, TERRAIN_MAX_HEIGHT_SCALE_M, TERRAIN_MAX_LAYERS,
    TERRAIN_MAX_LOD, TERRAIN_MAX_LOD_BIAS, TERRAIN_MAX_SAMPLES_PER_CHUNK, TERRAIN_MAX_SIZE_M,
    TERRAIN_MAX_VIEW_DISTANCE_M, TERRAIN_MIN_CHUNK_SIZE_M, TERRAIN_MIN_HEIGHT_EXAGGERATION,
    TERRAIN_MIN_HEIGHT_RESOLUTION_M, TERRAIN_MIN_SIZE_M, TERRAIN_MIN_VIEW_DISTANCE_M,
};

/// Serde format helpers used by asset manifests.
///
/// `raf_core` already owns the workspace RON dependency. Exposing these helpers
/// keeps `.rterrain` JSON/RON-compatible without adding another dependency to
/// `raf_assets`.
pub mod serde_support {
    use serde::{de::DeserializeOwned, Serialize};

    pub fn to_ron_string_pretty<T: Serialize>(value: &T) -> Result<String, String> {
        let config = ron::ser::PrettyConfig::default();
        ron::ser::to_string_pretty(value, config).map_err(|error| error.to_string())
    }

    pub fn from_ron_str<T: DeserializeOwned>(input: &str) -> Result<T, String> {
        ron::from_str(input).map_err(|error| error.to_string())
    }

    pub fn to_json_string_pretty<T: Serialize>(value: &T) -> Result<String, String> {
        serde_json::to_string_pretty(value).map_err(|error| error.to_string())
    }

    pub fn from_json_str<T: DeserializeOwned>(input: &str) -> Result<T, String> {
        serde_json::from_str(input).map_err(|error| error.to_string())
    }
}
