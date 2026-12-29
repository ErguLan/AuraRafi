# AuraRafi Manual Commands

Bounded procedural meshes, geometric face selection, geometry-only GLB export
and optional trusted external model jobs are documented in
[Model Authoring](MODEL_AUTHORING.md). They reuse `game.mesh`, `game.add/update`,
World Programs and `asset.studio_generate` through the shared command kernel.

## Native UI cost inspection

`Ctrl+Shift+F12` or `/ui.performance` toggles a snapshot inspector in the native
workbench. `/ui.performance refresh` captures recent observations;
`/ui.performance clear` clears the bounded history; `/ui.performance close`
closes the inspector. Console access respects the project console policy.
The Console result contains structured measurements without writing a file.
This is a native-workbench diagnostic, not a headless world-authoring command.
Submission measurements are CPU preparation time, not GPU execution queries.

Presentation source checks: `python -B tools/check_rafui_cost_contracts.py`.
This catches direct blocking operations in the guarded modules only; it is
not a proof about indirect calls, aliases, macros, or overall frame cost.

## Navigation

Navigation is session-local editor state, not a scene component. `/navigation.bake`
builds a navmesh from visible scene floors, obstacles and editable topology, or
loads a persisted asset. The bake accepts `cell_size` (0.05-4.0 m) and
`tile_size` (0.5-256 m, at least one cell). It returns profile, tile, polygon,
revision, hash and bounded warning counts.

```text
/navigation.bake cell_size=0.4 tile_size=16
/navigation.bake path=navigation/main.rafnav write=true overwrite=true
/navigation.bake path=navigation/main.rafnav
/navigation.bake path=navigation/main.rafnav rebuild=true write=true overwrite=true
/navigation.bake path=navigation/main.rafnav dry_run=true
/navigation.info
/navigation.debug on
/navigation.debug navmesh=true paths=false agents=true tiles=true
/navigation.debug off
```

With `path`, the command resolves the reference below `<project>/assets`, requires
the `.rafnav` extension and uses the versioned, checksummed document implemented
by `raf_navigation::persist` (navmesh tiles, polygons, portals, off-mesh links,
bake settings and the authored lane graph). `write=true` bakes and atomically
replaces the file only when `overwrite=true`; without `write`, an existing asset
is loaded and no bake runs. `rebuild=true` (or `invalidate=true`) explicitly
marks the loaded mesh stale before baking. `dry_run=true` reports the would-load
or would-write counts/hash without changing editor state or files. Loading a
persisted navmesh skips re-bake and survives an editor restart.

`navigation.info` reports the baked revision, tiles, polygons, crowd, traffic
lane/signal/crossing counts, obstacle version, flow-field count, queue depth,
streaming work, HPA* staleness and persisted-asset cache state. `navigation.debug`
toggles a transient viewport overlay; the flags are never saved with the project.
The overlay draws navmesh polygon edges, recorded paths, crowd agents with
velocity/target markers and tile bounds coloured by streaming state. It is
hard-capped at 4096 line segments.

Runtime integration owns `NavDataSet`, `CrowdSim`, `TrafficSim`, `ObstacleSet`,
`FlowFieldSet`, `PathRequestQueue` and `StreamingManager`. `nav_bake` prefers a
configured persisted asset and falls back to a fresh bake; cache probes compare
file size and modification time before re-reading or decoding. Navigation
advances once per fixed tick after physics/animation with deterministic work
budgets: four path requests and 200,000 A* expansions per tick by default, at
most one streaming tile operation, one small HPA* rebuild, one stale flow-field
rebuild and bounded crowd replanning. While HPA* is stale, path queries use flat
A*. Obstacle and streaming changes call the crate's stale-path refresh hooks and
never block the frame on unbounded work.

Script access is available in Rhai through `nav_bake`, `nav_path`, `nav_nearest`,
`nav_sample`, `crowd_spawn`, `crowd_set_target`, `traffic_spawn`,
`traffic_request_crossing`, `traffic_lane_create`, `traffic_lane_update`,
`traffic_lane_set_points`, `traffic_lane_set_width`, `traffic_lane_set_speed`,
`traffic_lane_connect`, `traffic_signal_create`, `traffic_signal_set_phase`,
`traffic_signal_set_duration`, `traffic_crossing_create` and
`traffic_crossing_set_signal`. All coordinates must be finite; ids are positive
integers; lane widths, speeds, signal phase durations and collection budgets are
validated; path output is capped at 512 points. Imported mesh assets are baked as
their authoring box until mesh-accurate baking exists. Traffic authoring order is
lanes first, then a crossing (signal 0), then the signal that references the
crossing, and finally `traffic_crossing_set_signal`.

`/script.run` attaches a bounded scene-only navigation host: `nav_bake`,
`nav_path`, `nav_nearest` and `nav_sample` work on the cloned scene. Crowd and
traffic simulation remain Play/runtime-only in that mode and return an explicit
host error instead of simulated results.

The same `navigation.bake/info/debug` commands are reachable from an attached
editor with `raf attach command navigation.bake ...`, `raf command
navigation.bake ... --params '{"write":true}'` and MCP `raf_command`. They are
listed in the project capability catalog; no dedicated MCP tool is required.

## Terrain authoring

Terrain is one `.rterrain` asset per protected `Terrain Root` scene node. The
asset owns generation, layers, climate, logical regions and page records; chunk
pages live beside the manifest in `chunks/` as `RTH1` height pages and `RTW1`
layer-weight pages. Every XZ coordinate in terrain commands is **terrain-local
meters** in `0..=size_m` space (the same space used by region bounds, brushes,
raycasts and page origins), not world or screen coordinates. The canonical full
contract is [TERRAIN.md](TERRAIN.md); this section summarizes the command
surface and examples.

Worlds are either **bounded** (`extent: "bounded"`, default 512 m in Game,
practical edge length 16..=65536 m) or **Endless** (`extent: "endless"`, no
finite edge, authored regions within about +/-1000 km). Size and extent are
limits. A virgin world can change size or extent with `terrain.world.resize`;
that command writes no pages and does not generate terrain. Worlds with
authored pages or non-placeholder regions are rejected. Procedural generation
stays behind `procedural_surface` or a legacy asset. Disk pages always win over
generated pages. `terrain.world.create` is the canonical scene-aware world
builder (validated manifest + Terrain Root + default region, optional extra
regions and optional LOD0 bake). `terrain.create` only creates a standalone
manifest: it never creates scene nodes or writes height pages.

### Command groups

All 37 `terrain.*` commands are listed in `assets/commands/catalog.json` and are
available from Console, attached CLI (`raf attach command terrain.<name>`), MCP
(`raf_terrain_*`), native Agent typed tools and `capabilities_call`. Mutations
accept `dry_run=true` where supported and never write on preview.

- World/root: `terrain.create`, `terrain.world.create`,
  `terrain.world.resize`, `terrain.root.create`, `terrain.root.update`,
  `terrain.root.remove`, `terrain.root.migrate`, `terrain.info`,
  `terrain.debug`.
- Regions: `terrain.region.create`, `terrain.region.update`,
  `terrain.region.split`, `terrain.region.merge`,
  `terrain.region.resize`, `terrain.region.move`,
  `terrain.region.duplicate`, `terrain.region.remove`,
  `terrain.region.select`, `terrain.region.grid`,
  `terrain.region.generate`.
- Sculpt, paint, deform, roads, pages and history: `terrain.sculpt`,
  `terrain.paint`, `terrain.deform`, `terrain.bake`, `terrain.road`,
  `terrain.pages.clear`, `terrain.undo`, `terrain.redo`.
- Perception, maps, recipes and batches: `terrain.sample`, `terrain.raycast`,
  `terrain.brush_preview`, `terrain.stats`, `terrain.cross_section`,
  `terrain.sites`, `terrain.map`, `terrain.recipe`, `terrain.apply_plan`.
- Read-only commands: `terrain.info`, `terrain.debug`,
  `terrain.region.select`, `terrain.sample`, `terrain.raycast`,
  `terrain.brush_preview`, `terrain.stats`, `terrain.cross_section`,
  `terrain.sites` and `terrain.map`. `terrain.recipe` is a mutation because
  `action=save` and `action=apply` can write.

### Canonical workflow

Recipes live under `assets/terrain/recipes/*.json` and as built-ins: `flat`
(low-relief plains), `hills` (four seeded districts), `mountains` (ridged range
with terraces), `islands` (tropical archipelago), `valley` (west ridge, floor
and east ridge) and `endless` (Endless procedural world with a scalable home
region). `terrain.recipe` supports `action=list|inspect|save|apply`;
`action=apply` creates a canonical world when needed or updates a page-free
world, syncs region scene nodes and can bake requested LODs.

```text
/terrain.recipe action=list
/terrain.recipe action=inspect recipe=hills
/terrain.recipe action=apply recipe=hills path=terrain/hills.rterrain

/terrain.world.create path=terrain/hills.rterrain recipe=hills seed=7 size=1024 extent=bounded bake=true

/terrain.region.grid path=terrain/hills.rterrain rows=2 columns=2 prefix=Sector seed_base=11
/terrain.region.generate path=terrain/hills.rterrain region="Sector 1-1" lod=0 layers=true

/terrain.apply_plan path=terrain/hills.rterrain operations=[{"name":"terrain.deform","params":{"x":256,"z":256,"radius":64,"kind":"raise","amount":6}},{"name":"terrain.bake","params":{"lods":[0]}}]

/terrain.info path=terrain/hills.rterrain
/terrain.stats path=terrain/hills.rterrain region="Sector 1-1" samples=96
/terrain.cross_section path=terrain/hills.rterrain x1=0 z1=256 x2=512 z2=256 samples=64
/terrain.sites path=terrain/hills.rterrain count=5 max_slope_deg=20 spacing_m=32
/terrain.map path=terrain/hills.rterrain output=.aura_rafi/terrain/maps/hills.png
```

- `terrain.region.grid` deterministically partitions a page-free region or the
  world into `rows` x `columns` page-free regions with optional `prefix`,
  `seed_base`, `generator`, `climate` and `layers`.
- `terrain.region.generate` generates macro procedural height and layer pages for
  a region, explicit bounds or every region; `lod` defaults to LOD0, `lods`
  selects several LODs, and there is no hidden page cap unless `max_pages` is
  passed.
- `terrain.apply_plan` runs an ordered list of `{name, params}` `terrain.*`
  operations atomically through the shared gateway (one commit/undo token on
  success); nested `apply_plan`, `undo` and `redo` are rejected.
- `terrain.root.update` updates metadata and world settings (`mode=flat|procedural`,
  `extent`, `seed`, `generator`, `climate`, `layers`, `layer_presets`,
  `collision`, `starter_palette`, names); destructive changes need
  `clear_pages=true`.

### Sculpt, paint, deform, bake and roads

```text
/terrain.sculpt path=terrain/hills.rterrain mode=raise x=64 z=64 radius=16 strength=2
/terrain.sculpt path=terrain/hills.rterrain mode=raise stroke_path=[[0,0],[32,16],[64,32]] radius=8 strength=2
/terrain.sculpt path=terrain/hills.rterrain polygon=[[0,0],[64,0],[64,64]] closed=true target_height=12

/terrain.paint path=terrain/hills.rterrain region=<uuid> fill=true layer=1
/terrain.paint path=terrain/hills.rterrain region=<uuid> fill=true x=64 z=64 radius=12 layer=1 strength=0.8

/terrain.deform path=terrain/hills.rterrain x=128 z=128 radius=32 kind=crater amount=-4

/terrain.bake path=terrain/hills.rterrain lods=[0] max_chunks=512
/terrain.road path=terrain/hills.rterrain json={"action":"list"}
```

- `terrain.sculpt` supports brush strokes, `preset`/`stamp`, explicit `samples`,
  `stroke_path`/`polyline` multi-dab paths and `polygon`/`lasso` areas
  (`closed=true` closes the shape), plus region clipping, LOD selection and
  explicit `max_pages`/`max_chunks` caps. It returns affected chunks and an
  `undo_token`.
- `terrain.paint` paints or fills a material layer using a circular brush,
  region fill, `stroke_path`/`polyline` or `polygon`/`lasso`; `samples` is not
  supported for paint. With `fill=true` and no `x`/`z`/`radius`, the selected
  region is filled (a legacy world without region records fills the whole
  terrain); with `x`, `z` and `radius` the circle is clipped to the selected
  region and `stroke_bounds` when present. `radius` is required in circle form.
  `layer` accepts an index, layer id, layer name or material path; hidden and
  locked layers are rejected. `strength` is the blend toward the layer's
  one-hot weight (`0..=1`, default `1`) and stored weights always sum to 255.
  Filling an empty region authors missing height/layer pages and records one
  undo entry. There is no hidden default page cap; `max_pages` bounds the work
  only when passed explicitly. The result reports `fill`, `mode="fill"`,
  `fill_scope` (`region`, `world` or `radius`), `center`, `radius_m`, `bounds`,
  `layer`, `layer_name`, `layer_count`, `strength`, page/sample counters and
  `undo_token`.
- `terrain.deform` applies a bounded radial deformation: `raise`, `lower`,
  `excavate`, `flatten`, `plane`, `smooth`, `noise`, `terrace`, `crater` or
  `ridge`.
- `terrain.bake` builds and atomically writes height and layer pages for the
  whole terrain, a region or a radius. The default is **LOD 0 only**; pass
  `lods=[...]` or `all_lods=true` for more. There is no hidden chunk/page
  ceiling unless `max_chunks`/`max_pages` (or `budget`) is passed explicitly.
- `terrain.road` validates and applies road JSON (`add`, `update`, `remove`,
  `list`) against real `RoadComponent` scene nodes, reporting centerline grade
  and collision state; `max_grade` marks `grade_ok=false` when exceeded.

### Physical pages and region shapes

`terrain.pages.clear` deletes physical terrain only: it removes authored height
(`.rth`) and layer (`.rtw`) page files plus region page records while preserving
the Terrain Root node, region nodes, `.rterrain` manifest, layers and region
layout. Omitting `region` clears every region and sweeps orphaned page files;
passing a region UUID or name clears only that region and keeps shared boundary
pages another region still owns. It requires `confirm=true`, returns an
`undo_token`, restores both records and bytes through `terrain.undo`, and is
an idempotent no-op on an already empty asset.

```text
/terrain.pages.clear path=terrain/hills.rterrain confirm=true
/terrain.pages.clear path=terrain/hills.rterrain region=<uuid> dry_run=true
```

`terrain.region.split` accepts either the rectangle form (`axis=x|z`, `at`) or a
polygon/lasso in terrain-local coordinates:

```text
/terrain.region.split path=terrain/hills.rterrain region=<uuid> points=[[8,8],[40,8],[40,24],[8,24]] new_name=Ridge
/terrain.region.split path=terrain/hills.rterrain region=<uuid> points=[[20,50],[44,52],[40,60]] lasso=true new_name=Scree
```

`points` is an array of `[x,z]` pairs with at least 3 vertices; the limit is
`TERRAIN_MAX_REGION_POLYGON_POINTS` and every vertex must be inside the source
region bounds. `lasso=true` stores the shape as a lasso; otherwise it is stored
as a polygon. The selection is reduced to its bounding slab on the longer axis,
falling back to the other axis when a vertex sits exactly on the region's low
edge. The created region owns the high slab (for an X split,
`selection.min_x..region.max_x`) and keeps the polygon/lasso for point selection
and brushes. Page bytes stay shared; a split never duplicates the heightfield.
The JSON result reports `points`, `lasso`, `coordinate_space="terrain_local"`,
`created` (with `shape` and `bounds`), `pages_moved` and `undo_token`.

### Perception, diagnostics and maps

- `terrain.sample` and `terrain.raycast` resolve `source=auto` exactly like the
  runtime canvas: authored disk page, then bounded flat canvas, then generated
  procedural surface (including region generator overrides). `source` can force
  `disk`, `generated` or `flat`; both accept `region`, `lod` and optional
  `step` (raycast) or `center_x`/`center_z` aliases. Coordinates default to
  terrain-local meters. `space=world` converts through the Terrain Root, and a
  bounded point outside `0..=size_m` is rejected.
- `terrain.stats` summarizes manifest, pages, regions, sampled height/slope
  distribution, coverage, sources and layer histogram (`samples`/`resolution`
  default 96).
- `terrain.cross_section` samples a line between two terrain-local XZ points and
  reports the height profile and grades (`samples` defaults 64).
- `terrain.sites` scores deterministic candidate locations by slope, local
  flatness, optional height/layer preferences and spacing.
- `terrain.map` renders a deterministic CPU top-down PNG (hillshade, layer
  colors, contours, region outlines, optional roads/grid) to
  `.aura_rafi/terrain/maps/<asset-stem>.png` by default; pass `output` to write
  elsewhere inside the project or `save=false` for metadata only.
- `terrain.debug` reads page coverage, height range, layer-weight sums and
  chunk-grid diagnostics without writing.

### MCP tool mapping

Every terrain command has an explicit MCP tool with schema parity to the catalog
(read tools do not require `confirm`; mutation tools require `confirm=true`):

| Command | MCP tool |
| :--- | :--- |
| `terrain.create` | `raf_terrain_create` |
| `terrain.world.create` | `raf_terrain_world_create` |
| `terrain.world.resize` | `raf_terrain_world_resize` |
| `terrain.root.create` | `raf_terrain_root_create` |
| `terrain.root.update` | `raf_terrain_root_update` |
| `terrain.root.remove` | `raf_terrain_root_remove` |
| `terrain.root.migrate` | `raf_terrain_root_migrate` |
| `terrain.info` | `raf_terrain_info` |
| `terrain.sculpt` | `raf_terrain_sculpt` |
| `terrain.sample` | `raf_terrain_sample` |
| `terrain.raycast` | `raf_terrain_raycast` |
| `terrain.deform` | `raf_terrain_deform` |
| `terrain.undo` | `raf_terrain_undo` |
| `terrain.redo` | `raf_terrain_redo` |
| `terrain.paint` | `raf_terrain_paint` |
| `terrain.road` | `raf_terrain_road` |
| `terrain.bake` | `raf_terrain_bake` |
| `terrain.debug` | `raf_terrain_debug` |
| `terrain.pages.clear` | `raf_terrain_clear` |
| `terrain.region.create` | `raf_terrain_region_create` |
| `terrain.region.update` | `raf_terrain_region_update` |
| `terrain.region.split` | `raf_terrain_region_split` |
| `terrain.region.merge` | `raf_terrain_region_merge` |
| `terrain.region.resize` | `raf_terrain_region_resize` |
| `terrain.region.move` | `raf_terrain_region_move` |
| `terrain.region.duplicate` | `raf_terrain_region_duplicate` |
| `terrain.region.remove` | `raf_terrain_region_remove` |
| `terrain.region.select` | `raf_terrain_region_select` |
| `terrain.region.grid` | `raf_terrain_region_grid` |
| `terrain.region.generate` | `raf_terrain_region_generate` |
| `terrain.brush_preview` | `raf_terrain_brush_preview` |
| `terrain.stats` | `raf_terrain_stats` |
| `terrain.cross_section` | `raf_terrain_cross_section` |
| `terrain.sites` | `raf_terrain_sites` |
| `terrain.map` | `raf_terrain_map` |
| `terrain.recipe` | `raf_terrain_recipe` |
| `terrain.apply_plan` | `raf_terrain_apply_plan` |

### Rhai, Agent and budgets

- Rhai queues real terrain commands through `terrain_command(name, params_json)`
  plus typed helpers: `terrain_root_create`, `terrain_world_create`,
  `terrain_world_create_recipe`, `terrain_world_resize`, `terrain_recipe_list`,
  `terrain_recipe_inspect`, `terrain_recipe_apply`, `terrain_recipe_save`,
  `terrain_region_create`, `terrain_region_split`, `terrain_region_resize`,
  `terrain_region_move`, `terrain_region_update`, `terrain_region_grid`,
  `terrain_region_generate`, `terrain_apply_plan`, `terrain_sculpt`,
  `terrain_paint`, `terrain_deform`, `terrain_bake`, `terrain_undo`,
  `terrain_redo`, `terrain_sample`, `terrain_raycast`, `terrain_stats`,
  `terrain_map`, `terrain_cross_section` and `terrain_sites`. Queue limits are
  unlimited by default; scripts can opt into explicit limits with
  `terrain_set_budget(max_commands, max_bytes)` (`<= 0` means unlimited).
  `clear()` resets queue and budget; `take_commands()` drains the queue while
  keeping the configured budget until the next `clear()`.
- The Game native Agent derives every `terrain.*` catalog command as a typed tool
  (Read/Mutation classified from the read-only list above), injects dry-run
  previews and keeps `capabilities_search`/`describe`/`call` as fallback.
  `terrain_summary` and `project_summary.terrain` expose the compact
  `terrain_context` view. `world_streaming_configure` remains the legacy
  streaming settings tool with `terrain_configure` accepted as a route alias.
- There are no hidden default terrain budgets: brush radius, stroke sample
  batches, bake pages/chunks and region generation enforce `max_pages` /
  `max_chunks` only when the caller passes them explicitly. UI-side interactive
  budgets are separate; the editor bake panel runs through the asynchronous
  terrain worker with progress and cancellation.

## Shapes and precise dimensions

The shared shape catalog contains `empty`, `cube`, `sphere`, `plane`,
`cylinder`, `capsule`, `wedge`, `torus`, `prism` and `sphere2d`. Capsule is
Y-aligned, centered, 1 m diameter and 2 m total height at scale [1, 1, 1]. It
uses existing collider types rather than introducing a dedicated runtime
capsule collider. Sphere2D is a camera-facing billboard disk that reads as a
sphere while remaining flat; it is not a second sphere volume.

`game.add` and `game.update` accept optional local `size: [X,Y,Z]` in metres.
The command computes scale from the same descriptor used by the Inspector,
building constraints and scene observations. Size and any scale argument in the
same request are rejected without editing the scene. A Plane has zero Y size.

```text
/game.add primitive=capsule name=Marker size=[1,2,1]
/game.add primitive=wedge name=Ramp size=[2,1,3]
/game.add primitive=sphere2d name=OrbGlow
/game.update target=Marker size=[2,6,2]
```

Typed tool arguments use the same contract:

```json
{"primitive":"capsule","name":"Marker","size":[2,6,2]}
```

Hierarchy insertion parent is a native UI context. Explicit parents prevail;
CLI/MCP defaults remain unchanged. Asset placement preview, thumbnail generation
and Hierarchy view-state persistence never modify the user's scene on their own.

## 3D mesh assets

`/game.mesh_asset` inspects and places GLB/GLTF meshes. Paths are relative
to the project `assets` directory; the command accepts `.glb` or `.gltf` only.

```text
/game.mesh_asset action=inspect path=models/shelf.glb
/game.mesh_asset action=import path=models/shelf.glb
/game.mesh_asset action=place path=models/shelf.glb name=Shelf parent=Store
/game.mesh_asset action=place mesh_asset={"path":"models/shelf.glb","node":2,"import_scale":0.01} name=Shelf
/game.mesh_asset action=rig path=models/character.glb clip=0
/game.mesh_asset action=remove target=Shelf
```

Placement parameters are `name`, `parent` and `transform`; `action=place` also
accepts a `mesh_asset` reference object with the cached `path`, `node`,
`import_scale` and `content_hash`. `node` selects one source node from a
multi-node glTF; omitting it flattens every static mesh. `import_scale` is a
uniform scale applied after the node transform. `action=import` copies a model
package into the project assets; absolute host paths require `host=true` from
the editor import action only.

The importer is deliberately bounded: at most 64 MiB per model file, 500,000
triangles, 2,000,000 vertices, 64 materials, 32 textures, 10,000 nodes and node
depth 32. External `.bin` and texture references are confined to the model
file's directory. Skins, morph targets and animation playback are not part of
the static placement path. A failed import returns an explicit error and never
substitutes placeholder geometry.

`action=rig` places the source hierarchy and its skinned geometry. `clip`
selects an embedded animation by zero-based index and defaults to the first
clip, when one exists. The command returns the placed root and the available
clip names. In the editor, use **Assets → Place animatable rig** and publish the
rig through **Animations → Save rig as asset** to create a reusable clip.

`game.animation.bake` returns sampled transform and morph keys at 12–120 fps.
`game.animation.retarget` transfers local poses between hierarchies and matches
mapped mesh expressions by name. Both return an `animation` value that can be
applied through `game.update`. Bindings use explicit, one-to-one node paths.

```text
/game.animation.bake target=Character fps=30
/game.animation.retarget target=NewCharacter source=Character bindings=[{"source":["Hips","Foot"],"target":["Pelvis","Shoe"]}]
```

The Animations dock can append a layer from another `.animation.json` asset and
configure its weight, fades and override/additive mode. A layer `mask` lists
rig-relative path prefixes, for example `[["Spine","Head"]]`. Tracks outside
those subtrees leave their underlying pose alone. In Play, `pose_inputs` can list
up to four numeric variables from the rig owner. Their clamped `0–1` values are
multiplied by the layer weight and applied to its final pose. One variable can
drive an expression. Multiple variables can drive an authored corrective.

**Bones** lists the selected model's bound joints. For a rig built from scene
entities, it lists the selected hierarchy. Set the playhead, then select
position, rotation or scale beside a joint to insert or edit that channel.

A model placed with its skeleton or morph targets exposes named expressions in
the dock. The GLB/glTF file supplies the shapes and optional weight curves. Use
**Expressions** to insert or edit a weight key at the playhead. For structured
`game.update` authoring, a morph track uses `"channel":{"morph_weight":0}` and
stores its scalar in `value[0]`. The slot addresses the placed mesh's ordered
morph names and `game.animation.sample` returns its evaluated weights.

**IK contacts** bind a tip path and 2 to 16 ancestors to the ground or an
entity target. Choose **Bones → New contact** on a hand or foot. Enter the
bend guide in rig space and the offset in target space as comma-separated XYZ
values. Ground settings are the search distances above and below the tip in
meters and minimum normal alignment. Blank fields use 0.25, 0.55, 0.55.
The dock honors project gravity. With physics off only explicit goals run.
Agent sampling and baking use a Y-up snapshot with solid obstacle probes.
Baking stores the solved joint rotations. Retargeting requires bindings for
every joint in the chain and keeps external goals in the same scene.

The optional **Impact reaction** attaches a clip to a collider
path within the rig and scales its playback by the normal contact impulse. The
clip's fade-out controls recovery. Both features require explicit authoring.

`game.add` and `game.update` also accept the scene surface and pivot contract.
The optional `surface` object controls base-color appearance:

```json
{"texture":"generated/wall.png","tiling":[2,2],"unlit":false,"double_sided":true,"opacity":1.0}
```

`pivot` is `center`, `base` or `corner` and chooses the local anchor used for
placement and scaling. Authored editable meshes keep their local origin when
`pivot=center`, so assembled parts stay aligned. `models/shelf.glb` paths are stored without the `assets/`
prefix in `MeshAssetRef`; traversal outside assets is rejected.

## Entity lights

`/game.light` creates, updates or removes a point/spot light component on an
ordinary scene entity:

```text
/game.light action=create name=Lamp kind=point intensity=2 range=6
/game.light action=update target=Lamp kind=spot outer_cone_degrees=48
/game.light action=remove target=Lamp
```

`game.add` and `game.update` accept the same component as a `light` object:

```json
{"target":"Lamp","light":{"kind":"spot","color":[255,226,170],"intensity":1.5,"range":8,"inner_cone_degrees":28,"outer_cone_degrees":52,"enabled":true}}
```

The `light` object replaces the component; pass `null` on `game.update` to
remove it. Use `game.light action=update` when only some light values should
change.

Point lights emit in every direction. Spot lights emit along the entity's local
-Z axis and use `inner_cone_degrees`/`outer_cone_degrees`. Colors are RGB bytes in sRGB,
intensity is a multiplier from 0 to 64, range is metres from 0.05 to 10000, and
spot cones require `0 <= inner < outer <= 179`. The authoritative validation is
`SceneLight::validate` in `raf_core`; rejected values do not mutate the scene.

## Entity audio

`/game.audio` attaches a mixer bus and optional 3D attenuation to an ordinary
scene entity. The clip is relative to the project `assets` directory:

```text
/game.audio action=attach target=Shelf clip=audio/checkout.wav bus=sfx spatial=true
/game.audio action=update target=Shelf volume=0.6 looping=true
/game.audio action=remove target=Shelf
```

`spatial=true` follows the entity's world transform and uses the active camera
as the listener. `min_distance` is full volume, `max_distance` is silence, and
`rolloff` shapes the distance curve. Buses are `master`, `music`, `sfx`, `voice`
and `ambient`. The native output path currently decodes PCM WAV; MP3/OGG/FLAC
are catalogued but not decoded. See [AUDIO.md](AUDIO.md).

Entity lights are bounded: at most 8 enabled local lights per frame are chosen
by influence around the camera focus. Higher render profiles do not raise this
cap yet. Entity lights do not cast shadows. Sun, sky and ambient lighting remain
world settings through `lighting.inspect`, `lighting.set` and `lighting.reset`.
The Agent tools `light_create` and `light_update` route through `game.add` and
`game.update` rather than a second light implementation.

## Mesh editing

`/game.mesh` enters and edits the persistent triangle topology stored on a scene
entity. `action=inspect` reports counts and bounds; add `topology=true` to return
`positions` and `indices`. `action=enter` converts a primitive or a static
imported mesh into editable topology, `action=set` replaces `vertices`/`indices`, `move` and `scale` edit
vertex indices, and `extrude`, `inset`, `subdivide` and `delete` operate on face
indices (`face=n` is shorthand for `faces=[n]`). `revert` restores the parametric
primitive and `apply` validates the current mesh without changing the scene.

```text
/game.mesh action=inspect target=Cube topology=true
/game.mesh action=enter target=Cube
/game.mesh action=extrude target=Cube faces=[0] distance=0.25
/game.mesh action=revert target=Cube
```

The native Agent tool `mesh_edit` routes to this command for Game authoring and
gameplay intent. In the editor, Tab Mode is the interactive equivalent; see
[MESH_EDITING.md](MESH_EDITING.md) for the keys, persistence and limits.
`enter` creates an editable override of a static imported GLB/GLTF and keeps
the source for revert. Indices are local to the entity; the entity transform
still applies. `boolean`, `uv`, `normal` and `project_uv` are command/CLI/MCP
actions on the same kernel. Outdoor hero shots can start from
`/scene.cinematic preset=canyon`. Named assembly sockets use
`/assembly.socket.set` and `/assembly.socket.attach`.

## Spawn markers and trigger volumes

`/game.spawn` attaches, updates or removes a `SpawnMarker` component with a
bounded `tag` and `radius`. `/game.trigger` marks an entity as a static trigger
volume, creates an AABB collider from the primitive when the entity has none, and
reuses the existing `TriggerEnter`/`TriggerStay`/`TriggerExit` runtime events.
Both commands default `action` to `attach`. `target` should be explicit; when it
is omitted or `selected`, the current viewport selection is used only if one
exists, otherwise the command returns the available target names instead of an
opaque "selected not found" error.

```text
/game.spawn action=attach target=PlayerStart tag=player.start radius=0.8
/game.trigger action=attach target=CheckoutZone
```

Hierarchy classifies these entities as `spawn` and `trigger` types and supports
`type:spawn`, `type:trigger`, `type:assembly` and their aliases.

## Linked Assemblies

Assembly instances keep their own nodes and values, plus a
`linked_assembly.source`, `version` and `source_hash`. The legacy
`.prefab.ron` extension and `prefab.capture`/`prefab.instantiate` command names
remain for compatibility.

```text
/prefab.capture target=Rig file=parts/rig.prefab.ron
/prefab.instantiate file=parts/rig.prefab.ron
/assembly.revert target=Rig
/assembly.update target=Rig
/assembly.make_unique target=Rig
```

`revert` reloads the source and replaces the instance, preserving the root
identity, transform, color, visibility, lock and variables. `update` preserves
the whole root and replaces children. `make_unique` detaches the instance
without changing current values. All three validate nested sources, reject
cycles (depth 8, 4096 nodes) and reuse scene slots before growing the scene. See
[ASSEMBLIES.md](ASSEMBLIES.md).

## Camera activation and look-through

`/game.camera` accepts
`action=create|add|set|remove|activate|look_through|editor_view`.
`create` makes a new camera entity; `add`/`set` attach or configure a component
on an existing entity; `activate` makes it the active Game camera and
`look_through` renders the editor viewport through that camera with a 90% safe
frame and rule-of-thirds guides. Escape or `action=editor_view` restores the
editor navigation camera. The optional lens fields are `fov`, `near`, `far`,
`orthographic` and `ortho_scale`. Activation never starts Play and does not
overwrite the startup camera project setting.

The Agent tool `camera_activate` is a typed wrapper for
`game.camera action=activate`. `scene_camera` covers all camera actions.

## Project settings from attached clients

`project.settings.set` accepts only `fixed_hz`, `enable_physics`, `enable_audio`,
`active_camera`, `proximity`, `startup_session`, `world_streaming_enabled`,
`particle_runtime` and `render_profile`. Values are validated before
`project.ron` is written; an unknown key or an invalid camera/frequency is
rejected without a partial save. `render_profile` maps to the existing
viewport-resolution, geometry-detail and texture-quality policies (`efficient`,
`adaptive`, `detailed`) instead of inventing a second render setting.
`proximity` enables the native proximity interaction, and `startup_session`
selects the session a launch presents by session id or exact session name.

## Attached command budget

Every attached request may declare `budget.max_milliseconds`. The transport,
the editor queue and the headless player runner resolve the same number, so a
long `runtime.capture` is never cut by a fixed timeout. A request without a
budget keeps the historical 120 s default, and the transport waits a short
grace on top of the semantic budget before it reports a timeout. The budget is
clamped to a supported range, so a request can neither hang the editor nor
gain an unbounded window.

## Sessions from attached clients

`session.use` (and its alias `session.activate`) activates a session in the
registry **and** reloads the live document of the attached editor: the scene,
node graph, electronics documents and undo ledger follow the new session, and
the next command observes it. The optional `camera` parameter binds the
session to one of its own cameras, so the next launch presents that camera
instead of inheriting the project-wide default from another session.

## Asset references and deletion

Texture references are resolved under the project `assets/` directory. A
leading `assets/` prefix is normalized exactly once, so
`assets/generated/wall.png` is stored as `generated/wall.png` and never becomes
`assets/assets/generated/wall.png`. Missing texture files are rejected with the
resolved path. `assets.delete` applies the same normalization and refuses a
still-referenced asset unless `force=true`.

## Runtime service authoring

Use Project Settings for progress policy and local folder permissions. Existing
`/session.list` supplies saved-world UUIDs; `/script.validate` and
`/script.compile_nodes` remain authoring checks. Runtime input, queries, progress
and transitions are Host API operations, not editor Console or attached commands
that activate Play. See [Runtime Services](RUNTIME_SERVICES.md). Internal
`project-settings.*` UI intents are not advertised as public engine commands.

## Native Agent workspace

Native Active mode grants execution permission without per-operation approvals;
the legacy review toggle cannot override it. Inspect remains read-only and Plan
previews without applying. External CLI/MCP confirmation requirements and the
shared command gateway's project/revision/undo checks are unchanged.

The optional `agent.workspace.tab.preview`, `agent.workspace.preview.fit`,
`agent.workspace.preview.close` and divider actions are local presentation
intents, not public engine commands. The 3D preview is read-only and cannot
activate Play, construction, selection or mutation tools.

The Hub and editor expose an **Agents / Agentes** section backed by the native
command kernel, not a CLI/MCP subprocess. Project/document targets survive chat
navigation; confirmed document writes are autosaved before their final tool
results are released. UI-only `agent.workspace` intents are not public engine
commands. See [AGENT_WORKSPACE.md](AGENT_WORKSPACE.md) for ownership, save recovery,
operation review and current capability boundaries.

The project rail's loaded indicators and confirmed **Start all / Close all**
are native workspace lifecycle controls, not scene commands or model prompts.
Closing waits for saves and cancels Agent work; it does not delete projects.

## World lighting

`lighting.inspect`, `lighting.set` and `lighting.reset` share the native Lighting
handler. Writes validate atomically; attached Agent/CLI/MCP writes require
confirmation and support dry-run, revision checks and Undo. Angles use radians,
time uses seconds, and colors use RGB bytes. See [LIGHTING.md](LIGHTING.md).

Delivery 2 supports `shadows.enabled/resolution/distance/soft_filter/bias/strength`.
Resolution is exactly 256, 512 or 1024 (CPU recovery at most 256).
`game.update target=Cube casts_shadows=true receives_shadows=false` uses the
same authoring, confirmation, diff and history boundaries as other entity edits.

The command handlers remain documented as domain infrastructure. The editor
Console is now mounted through the retained RafUI downbar; the former RafUI
Studio authoring surface remains removed and is not a hidden dependency.

## Activation

Commands require two switches:

- Global editor switch: Settings -> Enable manual command console.
- Project switch: Project Settings -> Enable console commands.

When both are enabled, the Console shows a `User1` input row and a Send button.
Normal text is logged as a user message. Text that starts with `/` is parsed as
a command.

## Command kernel and external agents

The Console is not the owner of command behavior. RafUI, the Console, a CLI,
and an MCP endpoint must produce the same `EngineCommandRequest` and receive
an `EngineCommandResponse` with `changed`, data, warnings, diff, and undo
state. The contract lives in `raf_core::command_protocol`; the editor
boundary adapts it through `raf_editor::commands::gateway`.

The initial transport is newline-delimited JSON over stdio with a 1 MiB frame
limit. Attached editor mode currently uses a token-scoped loopback TCP stream;
the same frames are ready for Unix sockets and Windows named pipes,
so an agent can talk to an open interface or to a headless process without
importing a Console screen. Real execution still requires a project and a
domain executor; the protocol does not fake mutations.

Attached Agent, CLI and MCP clients can gather runtime evidence without
editor chrome: `runtime.capture` runs the real `aurarafi-player --headless`
path for bounded deterministic frames, and `runtime.state` reads phase, fixed
ticks, entity count, active camera, script errors, budget and the last report.
Both are read-only with respect to the scene. Capture accepts `session`,
`timeout_seconds`, `detail=full|compact` and `query`. The default observation
is full. `detail=compact` keeps the short 32-entity / 64-variable sample.
`engine.features` reports whether a renderer, script or runtime capability is
implemented, partial or absent, and whether the open project currently
activates it. A command search with zero hits is not proof that the feature
is missing.

Runtime control is an explicit side effect. `runtime.play`, `runtime.pause`,
`runtime.step` and `runtime.stop` require `confirm=true`; `headless` defaults
to true. In headless mode play/step run a bounded player session (play defaults
to 30 frames, step to 1) and return frames plus the report. Pause and stop have
no persistent headless process to control. With `headless=false`, an attached
editor uses its live runtime when one exists; when none exists, play/step fall
back to the headless player and pause/stop fail with a clear diagnostic. The
manual editor Play controls are unchanged.

### Manual native runtime controls

In a Game project, the native top bar exposes Play, Pause, one-fixed-tick Step
and Stop. With both console gates enabled, the local console also accepts
`/runtime.play`, `/runtime.pause`, `/runtime.resume`, `/runtime.step`,
`/runtime.stop`, `/runtime.reload` and `/runtime.next`, without arguments.
These commands are manual host controls, not document mutations. Attached
clients use the confirm-gated commands above instead of pretending the local
console accepted an argument-free request. `/runtime.next` selects another
active separate-window instance. See [Local Runtime](LOCAL_RUNTIME.md).

### Headless CLI and MCP adapters

The `raf` binary is a UI-independent adapter over the same core protocol. It
can be used by Codex, Claude Code, OpenCode or another local harness without
starting the editor renderer:

```text
raf doctor --json
raf status --json
raf capabilities search terrain --json
raf attach --project ./projects/Demo command engine.features --params '{"query":"pbr"}' --json
raf project create --name Demo --parent ./projects --type game --confirm --json
raf project info ./projects/Demo --json
raf serve                         # JSONL EngineCommandRequest/Response
raf mcp serve                     # MCP JSON-RPC over stdio
raf attach --project ./projects/Demo status --json
raf attach --project ./projects/Demo command game.add --params '{"primitive":"cube"}' --confirm --json
raf mcp serve --attach ./projects/Demo # MCP against the open editor
```

`--dry-run`, `--expected-revision`, `--idempotency-key` and `--confirm` are
available on command requests where relevant. Mutations return a revision,
diff, verification status and undo token when the host can provide one. The
headless adapter currently exposes project/workspace/capability inspection and
project creation/opening; domain mutation commands require an attached editor
executor. Runtime capture/state and confirm-gated runtime control require an
attached Game editor because they need its live scene or runtime host.

## Syntax

Supported forms:

```text
/game.add primitive=cube name="Player Start" x=0 y=1 z=0
/electronics.add_part kind=resistor value=10k x=100 y=100
/game.add {"primitive":"sphere","name":"Orb","x":2}
```

Tab autocompletes command names. Arrow Up and Arrow Down navigate command
history. `/` alone maps to `/help`.

## Sessions And Generated Assets

| Command | Purpose |
| --- | --- |
| `/session.list` | Lists the active project session registry. |
| `/session.create name=<name> kind=world|interface|electronics` | Creates an isolated session. |
| `/session.open session=<name-or-uuid>` | Activates a session after preserving dirty work. |
| `/session.rename session=<name-or-uuid> name=<name>` | Renames a session without changing its storage identity. |
| `/session.duplicate source=<name-or-uuid> name=<name>` | Copies session documents into a new session. |
| `/session.mount_ui session=<name-or-uuid> path=<project-relative-ron>` | Validates a RafUI document and writes it to the session-owned `ui.ron`; omit `path` to keep the current file or create a blank one. |
| `/session.remove session=<name-or-uuid>` | Removes a non-active registry entry and retains files for recovery. |
| `/project.settings.set settings=<json-object>` | Persists whitelisted project settings. Requires `confirm=true` for attached clients. |
| `/assets.delete path=<asset> [force=true]` | Deletes one existing project asset. Referenced assets require `force=true`; attached clients require `confirm=true`. |
| `/assets.refresh` | Schedules a fresh worker-backed asset catalog scan. |
| `/ui.document.read path=<project-relative-ron>` | Reads a UI document and its exact revision. |
| `/ui.document.create path=<project-relative-ron> name=<name>` | Creates a distinct blank UI document. |
| `/ui.document.apply path=<project-relative-ron> revision=<revision> edits=<json-array>` | Applies validated atomic document edits, including presentation mounts. |
| `/ui.document.undo path=<project-relative-ron> revision=<revision>` | Restores the previous saved document generation with a revision guard. |
| `/asset.generate_image prompt="..." name=<asset> size=square|landscape|portrait transparent=true|false model=<optional-explicit-id>` | Starts an isolated image worker using the Agent's selected conversation provider/model unless explicitly overridden. No silent model fallback. |
| `/asset.generate_local_png prompt="..." name=<asset> style=icon|badge|sprite|texture` | Starts the inexpensive local procedural PNG worker; no API key or network required. |
| `/asset.studio_install` | Downloads the independently configured, trusted external studio; never overwrites an existing directory or installs dependencies. |
| `/asset.studio_generate prompt="..." name=<asset> size=square|landscape|portrait` | Generates through that studio's standalone CLI and returns an image to the existing Assets catalog. |

Native Console and attached CLI/MCP asset commands return a job handle. Poll
`/asset.image_status job=<handle>` or stop with `/asset.cancel_image job=<handle>`.
Attached generation, installation and cancellation require `confirm: true`;
`dry_run: true` performs no download, generation or cancellation. Jobs are
project-scoped file operations, not scene transactions or scene Undo entries.
See [Agent image tools](AGENT_IMAGE_TOOLS.md) for configuration and trust limits.
| `/asset.image_status job=<uuid>` | Reads an image generation job. |
| `/asset.cancel_image job=<uuid>` | Stops a running image generation job. |

## Domains

Commands are intentionally separated by project type:

- `shared`: available in any project.
- `game`: only valid in Game projects.
- `electronics`: only valid in Electronics projects, including PCB commands.

Game commands mutate `SceneGraph`. Electronics commands mutate `Schematic`.
PCB commands mutate `PcbLayout`. This keeps game objects and circuit documents
separate.

## Important Commands

Shared:

- `/help`, `/commands`, `/describe`
- `/history`, `/clear`
- `/undo`, `/redo`
- `/transaction.undo token=<undo-token>` (attached CLI/MCP only; requires
  `confirm=true` and the exact issuing revision)
- `/project.info`, `/project.save`
- `/scene.outline`, `/scene.query`, `/scene.spatial_map`, `/scene.check_overlaps`,
  `/scene.diff`, `/scene.design_audit`, `/scene.inspect`, `/scene.verify`
- `/assets.catalog`, `/assets.inspect`, `/assets.recommend`
- `/workspace.read`, `/workspace.search`

Games:

- `/game.add`, `/game.select`, `/game.rename`
- `/game.delete`, `/game.duplicate`
- `/game.set_transform`, `/game.move`, `/game.rotate`, `/game.scale`
- `/game.color`, `/game.arrange_grid`
- `/game.generate_prefab`, `/game.snap`, `/game.update`, `/game.batch`
- `/game.create_group`, `/game.reparent`, `/game.build`, `/game.reconcile`, `/game.repair`
- `/game.camera`, `/game.mesh_asset`, `/game.light`, `/game.audio`, `/game.mesh`
- `/game.describe_scene`, `/game.focus`

Native Nodes authoring command IDs (emitted by the retained Nodes surface):

- `nodes.add.<slug>`, `nodes.select.<node-uuid>`, `nodes.delete.<node-uuid>`
- `nodes.drag.start:<node-uuid>:<x>:<y>`, `nodes.drag.move:<node-uuid>:<x>:<y>`,
  `nodes.drag.end`
- `nodes.connect:<node-uuid>:<pin-uuid>:<node-uuid>:<pin-uuid>`
- `nodes.disconnect.<connection-uuid>`
- `nodes.property.set:<node-uuid>:<property>:<value>`
- `nodes.new-graph`, `nodes.undo`, `nodes.redo`, `nodes.compile`

These IDs are editor authoring commands, not a Play/runtime API. They mutate
only the active session `NodeGraph`, through `NativeEditorRuntime`, and are
persisted with `nodes.ron` by `/project.save`.

The native Agent uses a semantic tool layer over these commands. Its compact
tools are `project_summary`, `scene_outline`, `scene_query`,
`scene_spatial_map`, `scene_check_overlaps`, `scene_diff`, `scene_design_audit`,
`scene_inspect`, `mesh_asset_inspect`, `selection_get`, `assets_catalog`,
`assets_recommend`, `asset_inspect`, `scripts_catalog`, `project_health`, and
`scene_verify`. Runtime-intent and gameplay turns also expose `runtime_capture`,
`runtime_state` and, outside Inspect, `runtime_control`. Session, project-settings
and asset-delete/refresh tools are advertised only for matching intent so the
contextual pack stays within its 76-tool budget.
Authoring tools such as `scene_build`, `scene_reconcile`, `scene_repair`, `scene_create_group`, `scene_create`,
`scene_update`, `scene_reparent`, `scene_delete`, `scene_duplicate`,
`scene_snap`, `scene_arrange`, `scene_instantiate_template`, `light_create`,
`light_update`, `mesh_asset_place`, `mesh_edit`, `scene_camera`, `camera_activate`,
`scene_component`, and `scene_batch` are only
advertised when the project domain and prompt require them. `scene_build`
creates groups before entities, accepts child groups in any order, and accepts
group references by name or path;
`scene_batch` accepts 1-512 ordered operations and commits atomically. Repeated
duplicates and template instances accept `count`, `axis`, `spacing`, `offset`,
and `parent`, so a repeated layout does not require a hand-written list of
nearly identical calls.
`scene_reconcile` requires a unique `stable_key` for every desired group/entity;
rerunning the same payload updates those nodes in place and preserves
unmentioned nodes. `game.build` and `game.reconcile` accept an optional
`design_profile` (`generic`, `real_world`, `building`, `supermarket`, `parking`,
or `outdoor`). Real-world profiles reject an incomplete envelope before the
atomic mutation, so a blockout cannot silently be reported as a finished place.

`game.add`, `game.update`, and `game.set_transform` accept the legacy scalar
fields (`x`, `y`, `z`, `rx`, `ry`, `rz`, `sx`, `sy`, `sz`) and the native Agent
shape (`transform.position`, `transform.rotation_deg`, `transform.scale`).
Colors can be sent as `color=#RRGGBB`, `color=#RRGGBBAA`, or a 3/4-channel
`color_rgba` array. The command kernel preserves these values and rejects
malformed vectors or channels instead of silently falling back to defaults.
`scene_verify` can receive an optional `expected` object with `primitive`,
`transform`, and `color_rgba`; verification fails when the effective scene
state does not match it. Collision checks accept `include_hidden` (default
false), `collider_only` (explicit collider bounds) and `ignore_pairs` (explicit
UUID or `entity:<UUID>` pairs). An ignored pair must still exist; otherwise
verification reports it instead of hiding a stale declaration. Mutation results expose the effective entity values,
including local and world position, parent, path, primitive, scale, and color.

`scene.spatial_map` is the bounded layout perception command. It returns the
visible renderable entities in a scope, conservative world-space AABBs, the
aggregate extents of the inspected scope, and optional overlap pairs. Use
`root=<uuid|ref|name|path>` to avoid unrelated legacy scene roots and follow
`next_cursor` when the result is paginated. It reports overlap evidence; it
does not mutate or automatically move the scene.

`scene.check_overlaps` is the focused repair companion. It reports intersecting
world-space bounds, penetration, the smallest separating axis, and a deterministic
`suggested_snap` for the next mutation. `scene.snap` can then place an entity on
the grid, floor, or another entity's surface. `scene.diff` reports retained
created/updated/deleted references since a revision, which lets the Agent explain
what a long build actually changed without rereading the whole scene.

`assets.recommend` ranks imported assets for an authoring intent such as
`shelf`, `wall`, or `store`. It is deliberately transparent and heuristic: the
result includes the matched tokens and scene references, so the Agent can choose
between an existing asset and a procedural primitive instead of scanning the
workspace's internal metadata.

`scene.design_audit` is a read-only semantic check for real-world authoring.
It infers candidates for `floor`, `enclosure`, `entrance`, `circulation`,
`roof`, `primary_modules`, and `details` from names, tags, roles and stable
keys. Pass `design_profile=supermarket` or `design_profile=parking` to select
the matching envelope automatically, or pass `required_features=[...]` when
the requested place has a specific contract. Treat a failed audit as a repair
request rather than a completed build.

`scene.repair` applies explicit operations from an audit or spatial inspection
as one atomic batch inside an optional root scope. It never infers geometry
from prose, so the Agent must inspect the reported target and send concrete
update/reparent/create/delete operations.

Attached Agent observation and task commands:

- `/viewport.capture` captures the Game scene to a bounded PNG artifact under
  `.aura_rafi/agent_artifacts/`. `view=current` reads the last editor frame;
  `front`, `back`, `left`, `right`, `top`, `bottom`, `isometric`, or `custom`
  render a framed offscreen angle. `target`/`targets` frame entities, and
  `frame=scene` fits the whole scene. It never enters Play mode. The native
  Agent attaches successful captures to its next model turn when the model
  accepts images; attached MCP clients receive the PNG as image content.
- `/project.gameplay_audit` reports renderable geometry, camera/startup camera,
  lighting, attached scripts, gameplay signals, enabled systems, missing pieces,
  and next actions. It is a read-only attached observation and does not modify
  the scene.
- `/task.list`, `/task.get id=<task-id>`, `/task.events since=<sequence>`, and
  `/task.cancel id=<task-id>` expose the native Agent run lifecycle to an
  attached CLI/MCP client. Task progress is in-memory and bounded to the
  editor process; it is cooperative cancellation, not durable resume.

The native Agent receives the same task snapshot in its status strip while a
run is thinking, executing tools, or waiting for approval. `task.cancel` only
requests cancellation at a safe runtime boundary; it does not kill an
in-flight provider network request.

Prefab examples include `kind=platform`, `kind=tower`, `kind=gate` and
`kind=boat`.

Electronics:

- `/electronics.add_part`, `/electronics.wire`
- `/electronics.set_value`, `/electronics.rotate`
- `/electronics.delete`, `/electronics.select`
- `/electronics.generate_circuit`, `/electronics.autolayout`
- `/electronics.drc`, `/electronics.diagnose`, `/electronics.simulate`
- `/electronics.netlist`, `/electronics.bom`, `/electronics.describe`

`/electronics.generate_circuit` expands a declarative template into components,
anchored wires and named nets, then returns netlist, DRC/ERC and DC simulation
results. Supported `kind` values and parameters:

- `kind=led` (default): `voltage` (default 9 V), `resistance` (default 1k).
- `kind=voltage_divider`: `voltage`, `resistance` (R1, default 10k),
  `resistance_2` (R2, default 10k); exposes the `OUT` midpoint.
- `kind=rc_low_pass`: `voltage`, `resistance` (default 1k), `capacitance`
  (default 100nF); exposes the `OUT` node.

Invalid parameters or an unsupported kind return a structured error without
touching the schematic. The editor history records the whole generation as one
undoable transaction, and headless CLI/MCP callers must pass `confirm=true`
after previewing with `dry_run=true`.

PCB:

- `/pcb.sync`, `/pcb.route_airwire`, `/pcb.set_board`
- `/pcb.move`, `/pcb.rotate`, `/pcb.describe`
- `/pcb.view3d`, `/pcb.view2d`, `/pcb.view3d.describe`

Script (shared, all project types):

- `/script.create`, `/script.write`, `/script.attach`, `/script.detach`
- `/script.list`, `/script.validate`, `/script.run`
- `/script.api.catalog` (alias `/script.api_catalog`)
- `/script.compile_nodes`

Script commands manage `.rhai` and `.cpp` files in `assets/scripts/`.
`/script.create` writes a template file. `/script.write file=... content=...
overwrite=<bool>` validates complete Rhai source, stages the replacement in the
same folder, and restores the previous file if the write fails. It accepts only
project-relative `.rhai` paths and rejects path traversal. `/script.attach`
binds a file to a scene entity by name. The shared Rhai runtime session now exists in
`raf_script`; `/script.run` executes `on_start` once against a cloned scene so
the editor document is not mutated.
`/script.compile_nodes file=nodes.ron` validates a project-local graph and
returns generated, syntax-checked Rhai source. It does not execute the graph,
write a generated file or activate the product runtime.

`/script.api.catalog` returns the registered Rhai gameplay API catalog with
signatures, domains, host availability and docs paths. Filters are optional:
`query` (tokenized keywords across names, domains, summaries, signatures and
examples), `domain`, and `host` (`play` or `script.run`; any other host is
rejected with the valid values). Results are paginated with `cursor` (default
`0`) and `limit` (default `16`, max `48`); the response reports `total`,
`returned` and `next_cursor`. The MCP tool is `raf_script_api_catalog`; it is
read-only and does not need a scene or a live attachment.
See `docs/SCRIPTING_INTERNALS.md` for the full scripting architecture.

For external authoring setup and Windows examples, see
`docs/CLI_MCP_QUICKSTART.md` and the reusable `.ai/skills/raf-game-authoring/`
skill.

## Agent Scene Build

The native Agent exposes scene_build, scene_reconcile, scene_create_group, and
scene_reparent for modular authoring. scene_build creates groups first and
entities second in one atomic operation, while scene_reconcile applies a keyed
desired state without duplicating existing nodes. scene_batch accepts 1-512
ordered operations.
Nested transform and color objects remain structured through the gateway.
Every vector uses the same flat shape, for example `position: [x, y, z]`;
`[[x, y, z]]` is rejected with an actionable shape diagnostic. Reparenting,
duplication, snapping, and template instantiation are first-class kernel
operations, so the native Agent, CLI, and MCP share the same behavior.

Prefer this payload for generated structures:

    {
      "groups": [
        {"name": "Structure"},
        {"name": "Products", "parent": "Structure"}
      ],
      "entities": [
        {
          "kind": "cube",
          "name": "Floor",
          "parent": "Structure",
          "transform": {
            "position": [0, 0, 0],
            "rotation_deg": [0, 0, 0],
            "scale": [4, 0.2, 2]
          },
          "color_rgba": [60, 150, 90, 255]
        }
      ]
    }

Mutation postconditions compare the effective primitive, parent, transform, and
color. A mismatch is reported as a failed tool result so the Agent inspects and
repairs instead of claiming success.

## Output Contract

Every command returns:

- a human-readable title
- detailed lines for the Console card
- a machine-readable JSON payload
- a `changed` flag

Observation responses may also include `artifacts`, `references`, `revision`,
and bounded metrics. The human-facing Agent card should show the summary first;
raw command lines, large geometry data, and full JSON remain expandable details.
The CLI human output and the Agent/MCP model-facing text use the same compact
line filter: renderer dumps such as `Command executed:`, mesh vertices, and
duplicated raw JSON are omitted from the summary while the structured response
remains available to callers that explicitly request details.

While a run is waiting on a provider or executing tools, the Agent surface shows
the current semantic activity, completed/total tools, turn and elapsed time. The
activity is a projection of runtime state, not a fake message, and stops with
the run so a stalled-looking panel remains diagnosable.

Editor-owned mutating commands push an undo snapshot before the document change
is recorded. Attached/headless adapters record the revision and semantic diff,
but never advertise an undo token they cannot restore. Mutations mark the
active project dirty but do not save automatically; use `/project.save` or
`/project.checkpoint` for an explicit checkpoint.

Game outputs include entity ids, names, transform, color, primitive type, mesh
counts and local bounds. Electronics outputs include designators, ids, values,
footprints, rotations, pin local/world positions and nets. PCB outputs include
board size, placement, trace points, layers and airwire routing details.

## File Safety

### Behavior parameters and reusable subtrees

Source checkpoint (2026-10-10): these handlers are written, not compiled or
functionally accepted in this pass. Inspector and the Game Agent/attached
adapters share `commands/behavior.rs`:

| Command | Parameters |
| --- | --- |
| `/behavior.attach` | `target`, assets-relative `.rhai` `source` |
| `/behavior.detach` | `target`, exact attached `source` |
| `/behavior.parameter` | `target`, `name`, optional `source`, `action=set|remove|rename`; set requires `type` and `value`, rename requires `new_name` |
| `/prefab.capture` | subtree `target`, new assets-relative `.prefab.ron` `file` |
| `/prefab.instantiate` | assets-relative `file`, optional `parent` |

Targets accept a unique UUID/path/name. Parameter types are Bool, finite
Number, Text (4096-byte maximum), and Entity (UUID/path/name or `none`). Entity
assignments store UUIDs. Omit `source` for shared entity variables; specify the
exact attached path for an attachment override. Limits: 256 parameters per
scope, 64 attachments/scopes per entity. Detaching retains saved overrides.

Prefabs are independent versioned snapshots, not live inherited instances.
Instantiation remaps internal typed references and creates fresh UUIDs; external
references remain external. Maximum 1024 nodes / 8MiB per file and 10000 flat
scene slots. Gateway budgets conservatively reserve 1024 nodes for instantiation,
even if the file is smaller. Capture requires an existing destination folder,
refuses overwrites and is not undone by scene Undo. Instantiation is a scene edit.

External requests require `confirm=true`; `dry_run=true` previews on disposable
state and never writes the prefab file. Existing revision/idempotency handling
applies. These commands do not enable scripting, start Play or save the project.
See [Programming guide](SCRIPTING_GUIDE.md) for practical examples.

`/workspace.read` and `/workspace.search` only read inside the active project
folder. They do not read the whole AuraRafi repository unless the active project
itself is intentionally located there.

Normal workspace search skips engine/Agent metadata such as `.ai`,
`.aura_rafi`, `.codex`, `.grok`, `agent_history.ron`, and
`agent_endpoint.json`. Pass `include_internal=true` only when an explicit
diagnostic needs those files. Scene, asset, and script perception should use
the native Agent tools instead of workspace search.

Limits:

- read defaults to 64 KiB, max 256 KiB
- search defaults to 80 results, max 250
- search scans at most 4000 files
- common binary/build folders are skipped

## Extending Commands

Camera authoring uses `/game.camera action=create|add|set|remove|activate|look_through`
with an explicit target for existing entities. Optional lens fields are `fov`,
`near`, `far`, `orthographic` and `ortho_scale`; create also accepts `name` and
`parent`. It preserves a Part's geometry, validates before mutation and never
starts Play. Native Inspector/Hierarchy use this same kernel and scene undo
history; attached changes retain confirmation/revision and undo-token
requirements. `camera_activate` is the compact Agent wrapper for
`action=activate`.

`/script.compile_nodes file=<project-relative nodes.ron>` compiles a saved
graph and returns real Rhai source in JSON. It does not write a file or
execute the scene. The native Nodes Compile action uses the unsaved graph.

1. Add the command definition to `assets/commands/catalog.json`.
2. Use a domain: `shared`, `game`, or `electronics`.
3. Add parameters, defaults, examples and description keys.
4. Add the Rust handler in the matching module:
   - `crates/raf_editor/src/commands/game.rs`
   - `crates/raf_editor/src/commands/electronics.rs`
   - `crates/raf_editor/src/commands/script.rs`
   - `crates/raf_editor/src/commands/workspace.rs`
5. Route the new canonical name from the module `execute(...)` match.
6. Return `CommandOutput::changed(...)` only when real document state changed.
7. Run `cargo check -p raf_editor`.

Do not put new command logic directly into the Console UI. The Console should
collect input and render output; command behavior belongs in the command
modules so agents and external callers can reuse the same path later.

The former RafUI Studio preview command was removed with the Studio surface.
It will only return after the new authoring workflow is designed and connected
again deliberately.


## Pilot control

`pilot.*` commands are attached control commands for the interactive Pilot
mode; they are read/control classified and never replace the scene command
gateway. They are also available through the generic `raf_command` MCP tool.

- `/pilot.status`: report mode, phase, action budget, waiting hold, annotation
  count, Play lane status and external agent count. Read-only.
- `/pilot.stop`: stop the current Pilot request. Already applied edits remain
  in scene history. Escape pressed twice within one second performs the same
  stop; Escape cancels a waiting hold first.
- `/pilot.confirm` and `/pilot.cancel`: resolve the action currently waiting
  at the Pilot hold gate. Confirmation is queued and runs on the next editor
  frame through the shared gateway; a timeout cancels and never auto-approves.
- `/pilot.takeover` and `/pilot.release`: hand Play input to the user or
  return input control to Pilot while the Play runtime lane keeps running.

The Pilot bar exposes five modes (Build, Guide, Play, Operate and Studio), pacing,
the edit permission profile (Ask, Auto, Wide, Free), the intent field, Stop,
clear annotations, Play takeover/release, Studio Continue/New and the hold
buttons; those controls are editor presentation and do not require slash
command privileges. Operate combines command, read-only query, guide and play
tools while synchronizing the Play snapshot with authored revisions. Studio
runs a persisted production plan with milestone completion, review pauses and
checkpoints (see `docs/AI_SYSTEM.md`).

## Material blocks

`material.create_block` (alias `block.create`; internal Agent/console alias
`game.material.create_block`) creates one primitive entity and assigns an
existing project `.rafmat` material to it. It uses the shared game command
kernel and the existing `game.add` entity pipeline, so it inherits transform
parsing, hierarchy creation, selection and scene undo history.

```text
/material.create_block material=materials/steel.rafmat
/material.create_block material=materials/steel.rafmat primitive=sphere name=SteelOrb transform={position:[0,1,0],scale:[0.5,0.5,0.5]}
/material.create_block reference=materials/paint.rafmat primitive=plane transform={position:[0,0,2],rotation:[0,90,0]}
/material.create_block {"material":"materials/steel.rafmat","primitive":"cube","name":"SteelBlock"}
```

- `material` or `reference` is required and must resolve to an existing
  project-relative `.rafmat` document below `assets/`. The document is loaded
  and validated before the scene is touched; inline material objects and
  missing or invalid documents fail without mutating the scene.
- `primitive` defaults to `cube` and accepts `cube`, `plane`, `sphere`,
  `capsule` or `cylinder`. Other primitives are rejected.
- `name` is optional. Transform input accepts `transform={position, rotation_deg
  or rotation, scale}`, top-level `position`/`rotation`/`scale` vectors and
  the scalar `x y z rx ry rz sx sy sz` fields through the shared transform
  parser.
- The created entity is selected at the end. The result is
  `CommandOutput::changed` with summary lines and JSON
  `{ok, root_ids, uuid, material}`; `material` contains the normalized
  document `path` and resolved `asset` snapshot.
- No files are written. Gateway `dry_run`/preview executes the same validation
  and entity creation on a disposable scene and reports `would_change` without
  changing the live revision. Attached CLI/MCP mutations require
  `confirm=true`; the scene edit records a real undo entry.
- MCP exposes the dedicated `raf_material_create_block` tool and the command
  in `assets/commands/catalog.json`; the native Agent exposes the
  `material_create_block` typed tool and `capabilities_call` route.
- The Inspector material section also lists project materials from
  `material_catalog::list_material_documents` with albedo swatches and applies
  the selected `.rafmat` through the existing material document commit (scene
  undo preserved). Assets previews render a temporary cube with the `.rafmat`
  material; Mind, Mind Action, Motion and Body catalog rows report the
  unavailable preview state with an explicit reason.

## Billboard assets

Billboards use portable `.rafbillboard` documents under the project assets
tree (default `assets/billboards/<name>.rafbillboard`). Documents store a
`BillboardAsset` with texture, facing (`camera` or `camera_yaw`), size in metres,
normalized pivot, linear RGBA tint, alpha mode/cutoff, double-sided and lit
flags. The default starter texture is `billboards/textures/soft.png`, copied
on first creation without overwriting authored files.

```text
/billboard.create name=ShopSign texture=textures/sign.png facing=camera_yaw width=2 height=1
/billboard.create name=ShopSign
/billboard.update asset=billboards/ShopSign.rafbillboard facing=camera alpha_mode=blend
/billboard.update asset=billboards/ShopSign.rafbillboard definition={...}
/billboard.attach asset=billboards/ShopSign.rafbillboard position=[0,0,4] name=ShopSign
/billboard.attach asset=billboards/ShopSign.rafbillboard target=SignBoard visible=true color_tint=[255,200,160,255]
/billboard.detach target=ShopSign
/inventory.inspect target=Stick
/inventory.container.attach target=Stick slots=8 capacity=99
/inventory.add target=Stick definition=field_kit count=1
/inventory.transfer from=Stick to=Crate definition=field_kit count=1
```

- `billboard.create` validates the texture, normalizes the document, refreshes its
  content hash and writes atomically. It rejects overwrite unless
  `overwrite=true`; preview/dry-run writes nothing.
- `billboard.update` accepts partial field patches or a complete `definition`
  object and requires confirmation plus `expected_revision` for attached
  non-console clients.
- `billboard.attach` loads the document snapshot into `SceneNode.billboard`,
  optionally creating a new entity (`parent`, `position`, `name`) or attaching
  to `target` with instance `visible`, `color_tint`, `frame` and sorting overrides.
- `inventory.*` inspects or mutates `SceneNode.item` and `SceneNode.container`
  through the same scene transaction path.
- `billboard.detach` removes the component without deleting the entity or
  shared asset.
- The Assets panel exposes a Billboards filter, Create Billboard popover, real
  thumbnail previews and staged drag/drop placement. The Inspector exposes
  real facing/alpha/lit/double-sided/visibility controls and a JSON editor.
