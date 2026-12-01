//! Terrain render pass: chunk meshes and retained per-frame chunk entries.
//!
//! The data core (`raf_core::terrain`), asset pages (`raf_assets::terrain`) and
//! runtime streamer are separate. This module only converts resident pages into
//! renderer-owned meshes and records one draw per visible chunk. It never opens
//! files, schedules streaming, or mutates the scene graph.
//!
//! Layer textures and road ribbons travel inside the chunk mesh so one chunk is
//! one draw. The fixed 81-slot table per node keeps chunk residency out of the
//! retained packet topology.
//!
//! ## Fixed budgets
//!
//! * Four layer base-color textures per frame (the shader binding set); the
//!   per-layer tiling travels on the terrain material row.
//! * 81 slots per node (9 LOD0, 16 LOD1, 24 LOD2, 32 LOD3) and at most three
//!   slotted nodes per packet, for 243 of the 256 available mesh slots.
//! * 128 road quads per chunk, including shoulders; extra quads are skipped
//!   with a frame warning.
//! * 27 LOD0 terrain shadow casters, drawn at full shadow-map resolution.
//!   Lower LODs stay visible-only.
//!
//! Capacity beyond the table (an unusual mesh, or a fourth terrain node) keeps
//! the ordinary rebuild path and is reported in [`TerrainSlotTable::warnings`].

mod chunk_mesh;
mod frame;
mod slots;

#[cfg(test)]
mod tests;

pub use chunk_mesh::{
    build_chunk_mesh, chunk_capacity, road_quad_budget_per_segment, TerrainChunkMesh,
    TerrainMeshError, TERRAIN_DEFAULT_PREVIEW_COLOR, TERRAIN_MAX_LAYER_TEXTURES,
    TERRAIN_MAX_ROAD_QUADS_PER_CHUNK, TERRAIN_ROAD_SHOULDER_COLOR,
    TERRAIN_ROAD_SURFACE_COLOR, TERRAIN_ROAD_SURFACE_LIFT_M, TERRAIN_ROAD_UV_TILE_M,
    TERRAIN_SKIRT_HEIGHT_FRACTION, TERRAIN_SKIRT_MIN_DROP_M,
};
pub use frame::{
    resolve_layer_materials, terrain_road_from_spline, terrain_slot_key, terrain_slot_range,
    TerrainAsset, TerrainChunkEntry, TerrainChunkPage, TerrainFrameBuilder, TerrainFrameError,
    TerrainLayerMaterial, TerrainNodeSlotInfo, TerrainRenderFrame, TerrainRoad,
    TERRAIN_MAX_FRAME_WARNINGS, TERRAIN_MAX_RENDER_ROADS, TERRAIN_MAX_SLOT_SHADOW_CASTERS,
    TERRAIN_MAX_SLOTTED_NODES, TERRAIN_SLOTS_PER_LOD, TERRAIN_TOTAL_SLOTS,
};
pub use slots::{lod_for_slot, TerrainSlotDraw, TerrainSlotTable};
