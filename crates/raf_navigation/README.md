# raf_navigation

Backend-neutral navigation, crowd, flow-field and traffic core for AuraRafi.

The crate depends only on `glam`, `serde`, `ron` and Rust's standard library.
It does not read files, create windows, touch the GPU, or depend on the
renderer, editor, runtime or script layer. `persist` defines the deterministic
`.rafnav` byte envelope; project path confinement and atomic writes belong to
the hosts (`raf_runtime::navigation_asset`, `raf_assets::asset_paths`).

## Coordinate and data conventions

- Y is up. Ground reasoning happens on the XZ plane.
- Triangle winding must face the walkable side (counter-clockwise when the
  normal points toward the viewer). Upward faces become walkable candidates;
  walls, downward faces and ceilings are blockers.
- `North` is `+Z`, `East` is `+X`.
- `PolyRef` is `{ tile: TileCoord, index }`; it is stable for the lifetime of a
  baked tile revision.
- Every mutable navigation operation increments `NavMesh::revision`. Paths
  record the revision they were planned against.

## Modules

| Module | Responsibility |
| --- | --- |
| `bake` | Conservative cell rasterization, slope filtering, agent-height clearance, radius erosion, step/slope-aware surface groups, greedy quad decomposition, border gates, off-mesh resolution. |
| `navmesh` | Tiles, polygons, portals, point/segment queries, live insert/remove and local portal re-linking. |
| `path` | Deterministic polygon A*, partial paths, portal funnel, line-of-sight smoothing, off-mesh traversal. |
| `hpa` | HPA* portal graph with cached intra-tile costs and flat fallback when stale. |
| `obstacles` | Dynamic circles/boxes, per-layer cell masks and local tile rebuilds. |
| `crowd` | Deterministic ORCA local avoidance, path following, flow-field following, replan helpers. |
| `steering` | Seek, arrive, separation, cohesion, alignment, queueing, lane following, acceleration clamp. |
| `flow` | Shared-destination Dijkstra integration fields and steepest-descent directions. |
| `traffic` | Lane graph, IDM car following, lane changes, intersections, signals, right of way, parking, pedestrian crossings. |
| `streaming` | Budgeted load/unload with preserved gates and no global re-bake. |
| `request` | Priority path queue with deterministic per-tick request and expansion budgets. |
| `persist` | Versioned `.rafnav` document, FNV-1a checksum envelope, bounded decode and deterministic RON payload. |
| `debug` | Serializable snapshots of navmesh, paths, agents, queue metrics, flow fields and traffic. |

## Persistence

`.rafnav` v1 is a 32-byte little-endian envelope (magic, version, payload
length, FNV-1a 64 checksum, reserved) followed by a deterministic RON payload.
The payload stores the complete `NavDataSet` (bake settings, per-profile tiles,
polygons, portals, off-mesh links) plus the authored `LaneGraph`. Hosts resolve
references below `<project>/assets`, require the `.rafnav` extension, cap the
payload at 64 MiB and write through `raf_assets::asset_paths::write_atomic`.
Invalidation clears only the bake; traffic authoring survives it.

## Bake limits and behaviour

- `BakeSettings::cell_size` defaults to 0.4 m and `tile_size` to 16 m.
- Up to `MAX_SURFACE_LAYERS` (4) stacked walkable surfaces are retained per
  cell. Layers are matched by height and surface group, not only by index.
- Adjacent triangles are grouped into a *surface group* when they share an edge
  and are near-coplanar. Height differences inside one group may follow the
  profile slope; height differences between groups must fit `step_height`.
  This distinguishes a continuous ramp from two nearby platforms.
- Agent radius clearance is evaluated against a padded cell grid, so tile
  borders do not erode differently from interior cells.
- The bake uses conservative wall footprints. Very thin geometry below the cell
  size may need a smaller `cell_size`.
- Source geometry must be watertight enough for the intended floor; the baker is
  a navigation authoring step, not a mesh repair tool.

## Performance budgets

These are the work limits committed in code, not measured benchmark results.
Bake and flow-field generation are intended to run off the frame thread.

| Stage | Enforced / target budget |
| --- | --- |
| Path A* | `PathOptions::max_expansions` default 65,536 |
| Path queue | default 4 requests and 200,000 expansions per tick |
| HPA* | 128 portal nodes per tile before flat fallback; graph rebuild is explicit |
| Crowd | 16 neighbours per agent, 2 s ORCA horizon, O(n·k) pair work |
| Streaming | 1 tile load/unload per tick by default |
| Flow field | 250 m integrated cost by default; rebuild when nav revision or obstacle version changes |
| Traffic | fixed-step IDM with one pass over agents per tick; no spatial index in v1 |

Recommended runtime frame assignment: path queue and crowd on the fixed
simulation tick, obstacle-driven tile rebuild only when the obstacle set changes,
flow-field rebuild on a worker, and tile streaming in the host's loading phase.

## Tests

`cargo test -p raf_navigation --lib` covers:

- deterministic bake, tiled borders, slope, step height, ramp groups, agent
  radius/height and serde index rebuilding;
- A* across tiles, partial paths, L-shaped wall detours, funnel corners,
  smoothing and off-mesh jumps;
- HPA* reachability and stale-graph fallback;
- ORCA determinism, non-overlap, path following and flow-field following;
- flow-field direction/reachability;
- traffic signals, pedestrian priority, right of way, lane changes, parking and
  lane following;
- streaming unload/reload link preservation and budget enforcement;
- path-request queue priorities and per-tick budgets;
- deterministic '.rafnav' encode/decode, checksum rejection, traffic authoring
  round-trip and bounded bake progress.

## Host integration

The host wiring that now lives outside this crate:

- `raf_runtime::navigation::RuntimeNavigation` owns `NavDataSet`, `CrowdSim`,
  `TrafficSim`, `ObstacleSet`, `FlowFieldSet`, `PathRequestQueue` and
  `StreamingManager`. `RuntimeWorld` drives one bounded update per fixed tick
  and exposes `navigation_snapshot` plus a debug snapshot.
- After obstacle or streaming changes the runtime calls
  `CrowdSim::refresh_stale_paths`, rebuilds a small `HpaGraph` when the portal
  count allows it and otherwise keeps flat A* until an explicit bake. One stale
  `FlowField` is rebuilt per tick.
- The Rhai API (`nav_bake`, `nav_path`, `nav_nearest`, `nav_sample`,
  `crowd_spawn`, `crowd_set_target`, `traffic_spawn`,
  `traffic_request_crossing`, `traffic_lane_*`, `traffic_signal_*`,
  `traffic_crossing_*`) is registered in `raf_script`. Traffic authoring uses
  the checked `LaneGraph::try_*` methods with lane/point/width/speed/phase and
  collection budgets.
- `raf_runtime::navigation_asset` resolves project-relative `.rafnav`
  references with `raf_assets::asset_paths`, atomically writes the encoded
  document and caches decoded assets by file size/modification time. Runtime
  `nav_bake` prefers a configured persisted asset and falls back to a bake.
- The native editor provides `navigation.bake`, `navigation.info` and
  `navigation.debug`, plus a transient 4096-segment viewport overlay built from
  `DebugSnapshot` with `BasicCommandList::draw_line` / `draw_line_batch`.
  `navigation.bake path=...` writes or loads `.rafnav`, and attached CLI/MCP
  commands route through the same editor command surface.
- `/script.run` attaches a bounded scene-only host for bake/path/nearest/sample
  queries. Crowd and traffic simulation remain Play/runtime-only there.

## Remaining gaps

The crate intentionally stops at the data/algorithm boundary. The remaining
integration work is:

1. **Bake tooling and project assets**
   - Agent-profile and bake-settings authoring in the project settings model is
     still not exposed as a dedicated panel.
   - Persisted `.rafnav` v1 stores the whole document; per-profile or per-tile
     chunks for very large worlds are not implemented yet.
   - The editor has no bake progress panel or visual invalidation workflow, but
     the command supports dry-run, progress counters and explicit rebuild.

2. **Geometry authoring**
   - Imported mesh assets are currently approximated by their authoring box.
   - Terrain chunks and off-mesh-link authoring are not connected to the editor
     bake path.

3. **Traffic authoring**
   - Lane graphs, signals and crossings are persistable and authorable from
     Rhai/commands; a visual lane editor and gizmos are still missing.
   - The persisted traffic graph is restored by loading a `.rafnav`; there is no
     separate traffic-only asset yet.
