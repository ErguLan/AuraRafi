//! Terrain asset documents, binary chunk pages, page I/O, and streaming.
//!
//! Rendering, runtime physics, editor UI, and the scene-node field are separate
//! integrations. This module owns the deterministic data foundation they share.

pub mod disk;
pub mod edit;
pub mod io;
pub mod manifest;
pub mod page;
pub mod evaluate;
pub mod map;
pub mod preview;
pub mod recipe;
pub mod regions;
pub mod stream;
pub mod surface_palette;
pub mod template;

#[cfg(test)]
mod tests;

pub use disk::{
    bake_manifest_pages, read_baked_height_page, read_baked_layer_page, terrain_chunks_dir,
    validate_baked_layers, TerrainBakeError, TerrainBakeOptions, TerrainBakeReport,
    TerrainDiskConfig, TerrainDiskStats, TerrainHeightPageDisk, TerrainLayerPageDisk,
    TerrainPageDisk, TERRAIN_CHUNKS_DIR, TERRAIN_DISK_DEFAULT_BAKE_PAGE_LIMIT,
    TERRAIN_DISK_DEFAULT_CACHED_BYTES, TERRAIN_DISK_DEFAULT_CACHED_PAGES,
    TERRAIN_DISK_MAX_MISSING_KEYS,
};
pub use edit::{
    fill_layer_page, fill_layer_page_brush, paint_layer_page, paint_layer_page_brush,
    paint_layer_page_to_path, sculpt_height_page, sculpt_height_page_brush,
    sculpt_height_page_to_path, TerrainEditError, TerrainPageEditOutcome, TerrainSculptMode,
    TerrainSculptStroke, TERRAIN_MAX_EDIT_RADIUS_M, TERRAIN_MAX_SCULPT_STRENGTH_M,
    TERRAIN_MIN_EDIT_RADIUS_M,
};
pub use io::{
    height_page_file_name, height_page_path, layer_page_file_name, layer_page_path,
    read_height_page, read_layer_page, write_height_page, write_layer_page, TerrainPageIoError,
};
pub use manifest::{
    TerrainManifest, TerrainManifestError, TERRAIN_MANIFEST_MIN_SCHEMA_VERSION,
    TERRAIN_MANIFEST_SCHEMA_VERSION,
};
pub use page::{
    build_flat_height_page, checksum32, TerrainHeightPage, TerrainLayerPage,
    TerrainLayerPageBuilder, TerrainPageBuilder,
    TerrainPageError, TERRAIN_HEIGHT_PAGE_HEADER_BYTES, TERRAIN_HEIGHT_PAGE_MAGIC,
    TERRAIN_LAYER_PAGE_HEADER_BYTES, TERRAIN_LAYER_PAGE_MAGIC, TERRAIN_MAX_PAGE_BYTES,
    TERRAIN_MAX_PAGE_HALO, TERRAIN_PAGE_FORMAT_VERSION,
};
pub use evaluate::{
    read_page_direct, LocalTerrainSample, TerrainSampleSource, TerrainSampler,
};
pub use map::{
    render_terrain_map, TerrainMapImage, TerrainMapOptions, TerrainMapOverlay, TerrainMapRoad,
};
pub use preview::{
    encode_preview, preview_cache_relative_path, render_and_cache_preview, TerrainEncodedPreview,
    TERRAIN_PREVIEW_CACHE_DIR,
};
pub use recipe::{
    builtin_recipe, builtin_recipes, resolve_recipe, validate_recipe_for_world, TerrainRecipe,
    TerrainRecipeRegion, TERRAIN_RECIPE_IDS,
};
pub use regions::{
    duplicate_region, merge_regions, move_region, region_points_contain, resize_region,
    split_region_at, split_region_by_points, TerrainRegionLayoutChange, TerrainRegionMerge,
    TerrainRegionSplit,
};
#[cfg(not(target_arch = "wasm32"))]
pub use stream::NativeTerrainPageSource;
pub use stream::{
    lod_for_distance, lod_with_hysteresis, ChunkBounds, SyncTerrainPageSource, TerrainPageData,
    TerrainPageKey, TerrainPageLoad, TerrainPageLoader, TerrainPageSource, TerrainStreamEvent,
    TerrainStreamer, TerrainStreamerConfig, TerrainStreamerStats, TERRAIN_DEFAULT_LOD_DISTANCES_M,
    TERRAIN_STREAM_MAX_LOD,
};
pub use template::{
    scene_has_terrain, seed_project_terrain, seed_scene, SeededTerrain, DEFAULT_TERRAIN_REFERENCE,
    DEFAULT_TERRAIN_REGION_NAME, DEFAULT_TERRAIN_ROOT_NAME,
};
