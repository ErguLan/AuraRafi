# Terrain Contract

Terrain is one `.rterrain` asset per protected `Terrain Root` scene node. The
asset owns generation, layers, climate, logical regions and page records; chunk
pages live beside the manifest in `chunks/` as `RTH1` height pages and `RTW1`
layer-weight pages. This document is the shared contract for editor, runtime,
Rhai, Agent, CLI and MCP surfaces.

## World extent

`TerrainManifest.extent` selects one of two real modes:

- **Bounded** (`extent: "bounded"`, default): a finite square grid of
  `size_m / chunk_size_m` chunks. The default Game project stays at **512 m**.
- **Endless** (`extent: "endless"`): removes the finite edge so authored pages
  may use signed chunk coordinates. `size_m` remains the nominal/home extent
  used by initial positions, the default region and authored-region helpers.
  Runtime streaming has no `ChunkBounds`. An Endless world with
  `procedural_surface: false` stays empty until pages are authored. Procedural
  generation happens only when `procedural_surface` is on or the asset is a
  legacy world; disk pages then win over generated pages.

Quick Start (`Starter`) offers the World row with `512 m` (default, untouched),
`1024 m`, `2048 m` and `Endless`. That choice is only the editor limit and the
maximum extent. Applying a different choice sends `terrain.world.resize` on the
virgin world created with the project. Resize updates `size_m`, `extent` and
the default region bounds. It writes no height or layer pages and leaves
`procedural_surface` off, so Apply does not generate terrain. The command
rejects resized/authored worlds and never rewrites a world that already has
pages or non-placeholder regions. The default `seed_project_terrain` template
remains 512 m bounded.

Practical authored limits: bounded `size_m` remains 16..=65536 m with
`TERRAIN_MAX_CHUNKS_PER_SIDE`; Endless chunk streaming accepts signed chunk
coordinates within `TERRAIN_ENDLESS_MAX_CHUNK_COORD` and authored region bounds
within +/-`TERRAIN_ENDLESS_MAX_COORD_M` (1,000 km) so `f32` coordinates keep
useful precision.

## Authoring model

- **Terrain Root**: locked folder node with a `TerrainComponent` referencing the
  asset. `terrain.world.create` / `terrain.root.create` create the root and its
  region nodes.
- **Regions**: logical editable rectangles/polygons with their own seed, optional
  `generator` override (`TerrainGeneratorParams`), optional `climate` override,
  layer stack and page records. Region bounds must not overlap (touching seams
  are allowed). In bounded region-model worlds, a visible region contributes
  only the chunks that already own a page record. A few authored pages never
  light the whole region footprint. Missing files inside those authored chunks
  resolve to the flat canvas at `base_height_m`, and generated or authored
  pages override it. Empty regions own zero pages and cost no collision/render
  work. Baking or sculpting a wider area is what grows the canvas.
- **Procedural surface**: legacy worlds (`regions == []`, `region_model == false`)
  and `procedural_surface: true` worlds generate pages from the manifest
  generator. `terrain.root.update mode=flat|procedural` switches the model.
- **Generation**: deterministic value noise (`fbm` / `ridged_fbm`) with optional
  warp and terrace shaping, plus per-region generator/seed overrides. Climate is
  currently data authored per world/region (weather consumption is separate).
- **Disk pages**: page files are authoritative when present. Layer pages must
  match height shape and the runtime layer count. Region layer presets are
  authored data used by region generation/bake; the active renderer binds the
  Terrain Root layer stack per node, so generated runtime layer pages use the
  world stack (`manifest.layers`).

## Recipes

Reusable recipes live under `assets/terrain/recipes/*.json` and as built-ins:

| Id | Shape |
| :--- | :--- |
| `flat` | Low-relief plains. |
| `hills` | Rolling hills split into four seeded districts. |
| `mountains` | Ridged alpine range with warp, terraces and four sectors. |
| `islands` | Low-lying tropical archipelago with four sectors. |
| `valley` | West ridge, valley floor and east ridge regions. |
| `endless` | Endless procedural world with a scalable home region. |

A recipe defines optional world fields (`size_m`, `extent`, `seed`, `generator`,
`height_scale_m`, `base_height_m`, `climate`, `layers`/`starter_palette`) and
optional regions (`bounds` or `bounds_fraction`, `seed`, `generator`, `climate`,
`layers`). `terrain.recipe` lists, inspects, saves and applies recipes; applying
creates a canonical world when needed or updates a page-free world, syncs region
scene nodes, and can bake requested LODs.

## Commands

All commands are exposed through the shared command catalog: Console, attached
CLI, MCP (`raf_terrain_*`), native Agent typed tools and `capabilities_call`.
Terrain commands accept `dry_run=true` where supported and never write on a
preview.

Core world/region mutations:

- `terrain.world.create` - canonical region-model world: manifest, starter
  palette, region nodes, optional recipe/generator/climate/regions and optional
  LOD0 bake.
- `terrain.world.resize` - resize/re-extent only a virgin world.
- `terrain.create` / `terrain.root.create` / `terrain.root.remove` /
  `terrain.root.migrate` / `terrain.root.update` - standalone asset, root
  lifecycle and update (`mode=flat|procedural`, `extent`, `seed`, `generator`,
  layers, climate, names, collision, starter palette; destructive changes need
  `clear_pages=true`).
- `terrain.region.create/update/split/merge/resize/move/duplicate/remove/select`
  - region layout and per-region generator/climate/seed/layer stacks.
- `terrain.region.grid` - deterministic rows x columns partition of a page-free
  region or the world.
- `terrain.region.generate` - macro procedural generation of a region (or all
  regions/world legacy grid) into height and layer pages with page records.
  `lods` defaults to LOD0; no hidden page cap unless `max_pages` is passed.
- `terrain.pages.clear` - remove authored pages/records while preserving root,
  regions, manifest and layers.

Sculpt/paint/deform/roads:

- `terrain.sculpt` - brush/preset/sample strokes plus `stroke_path`/`polyline`
  multi-dab paths and `polygon`/`lasso` area sculpting.
- `terrain.paint` - brush/fill/polyline/polygon/lasso layer painting.
- `terrain.deform` - radial `raise`, `lower`, `flatten`, `smooth`, `noise`,
  `terrace`, `crater` and `ridge`.
- `terrain.bake` - explicit page bake; default LOD is **0 only** unless
  `lods`/`all_lods=true` asks for more. Radius/region/world scopes; no default
  chunk/page ceiling unless `max_chunks`/`max_pages` is passed explicitly.
- `terrain.road` - road spline authoring/carving.
- `terrain.brush_preview`, `terrain.info`, `terrain.debug`, `terrain.undo`,
  `terrain.redo`.

Perception and diagnostics (read-only unless noted):

- `terrain.sample` / `terrain.raycast` resolve `source=auto` exactly like the
  runtime canvas: authored disk page, then bounded flat canvas, then generated
  procedural surface (including region generator overrides). `source` can force
  `disk`, `generated` or `flat`. `x`/`z` are terrain-local meters by default.
  Pass `space=world` to convert through the Terrain Root. Bounded worlds reject
  a point that resolves outside `0..=size_m`. Runtime collision uses the same
  authored canvas, including a flat page when that chunk is not resident yet.
- `terrain.stats` summarizes manifest, pages, regions, sampled height/slope
  distribution, coverage, sources and layer histogram.
- `terrain.cross_section` samples a line and reports height profile and grades.
- `terrain.sites` scores deterministic candidate locations by slope, local
  flatness, optional height/layer preferences and spacing.
- `terrain.map` renders a deterministic CPU top-down PNG (hillshade, layer
  colors, contours, region outlines, optional roads/grid) to
  `.aura_rafi/terrain/maps/<asset-stem>.png` by default.

Meta:

- `terrain.apply_plan` executes an ordered batch of `terrain.*` operations
  atomically (isolated shadow project; single commit/undo token on success).
  Nested `apply_plan`, `undo` and `redo` are rejected.
- `terrain.recipe` (`list|inspect|save|apply`).

## Agent and automation exposure

- The Game native Agent tool pack derives every `terrain.*` catalog command as a
  typed tool (Read/Mutation classified), injects dry-run previews, and keeps
  `capabilities_search`/`describe`/`call` as the fallback. The legacy streaming
  settings tool is `world_streaming_configure` (`terrain_configure` remains an
  accepted route alias).
- `terrain_summary` and the `project_summary.terrain` section expose a compact
  `raf_core::agent_context::terrain_context` view: terrain roots, regions,
  extent, generator, climate, layer counts and page/region state.
- MCP exposes every terrain command as `raf_terrain_*` with schema parity to the
  catalog (`terrain.pages.clear` keeps the compatibility name
  `raf_terrain_clear`). Mutating tools require `confirm=true`; read diagnostics
  do not.
- Rhai queues real terrain commands (`terrain_command` plus typed helpers).
  Command and parameter budgets are unlimited by default; scripts can opt into
  explicit limits with `terrain_set_budget(max_commands, max_bytes)` (`<= 0`
  means unlimited).

## Budgets and jobs

There are no hidden default ceilings in terrain commands: brush radius,
stroke sample batches, bake pages/chunks and region generation only enforce
`max_pages`/`max_chunks` when the caller passes them explicitly. UI-side
interactive budgets remain separate. The editor bake panel runs through the
asynchronous terrain worker with progress and cancellation; heavy command-line
and Agent generation is deterministic and synchronous unless run by a host job.

## Known boundaries

- Endless runtime accepts signed chunks; an empty Endless world streams
  nothing until pages are authored or `procedural_surface` is enabled. Authored
  region bounds stay within the practical +/-1,000 km range so `f32` keeps
  precision.
- Region climate is authored data (world and region overrides) with no weather
  simulation consumer yet.
- The active renderer binds one Terrain Root layer stack per node; region layer
  presets are kept for authoring/bake and region pages must match the root layer
  count to be consumed by the runtime.
- Navigation, lightmaps, physics queries and editor overlays operate on
  authored/resident regions and chunks; Endless does not make those systems
  unbounded. Use explicit bounds or regions for bake, generation and diagnostics.
- `terrain.apply_plan atomic=true` commits one undo token for the primary
  terrain asset. Undoing a plan that created a brand-new primary asset restores
  scene state and leaves the new asset files in place. `atomic=false` executes
  operations sequentially on the live project and returns the last operation
  token instead of one combined token.