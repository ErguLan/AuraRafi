# AuraRafi Architecture Map

This atlas connects the current source tree, ownership boundaries, data flows,
and evidence. It complements [ARCHITECTURE.md](ARCHITECTURE.md): the former
defines the high-level laws; this file maps the concrete files and modules that
implement them. When files move or split, update this map.

Status vocabulary used throughout:

- **Active** — on the current product path and covered by the canonical contract.
- **Partial** — present and usable, with explicitly documented gaps.
- **Prepared** — code/contract exists but is not wired into the active product path.
- **Retired** — removed from the workspace; history only.

Source presence is not proof of completeness. Every subsystem below names its
canonical contract and its verification boundary. Evidence claims must be
reproducible; performance claims require frame-path measurement and visual claims
require real captures.

---

## 1. Workspace, crates, and dependency rules

The workspace contains 19 library crates plus the `editor` binary. The edge list
below is derived from each crate's `Cargo.toml`; the editor binary additionally
depends on `raf_ai`, `raf_assets`, `raf_core`, `raf_electronics`, `raf_net`,
`raf_player`, and `raf_render`.

| Crate | Direct internal dependencies | Primary responsibility |
| :--- | :--- | :--- |
| `raf_core` | — | Scene/ECS, commands/transactions, project/session, settings, i18n, environment, terrain/region data, mind/motion data, agent contract/context, collaboration, IPC, performance types, units. |
| `raf_assets` | `raf_core` | Asset catalog/registry, ingress/importer, billboards, materials, terrain pages/streamer, models/skeletal imports, animation/audio/mind/motion assets, primitives/prefabs, thumbnails, recommendation. |
| `raf_ui` | — | Retained UI model, layout, style/visuals, text/image requests, interaction/focus/actions, overlays, docking, components, motion, game UI, menus, accessibility data. |
| `raf_agb` | — | Private graphics executors and product contract: product packet/device, native Vulkan/DX12/Metal/WebGPU backends, recorder, frame graph, device, resource registry, memory ledger, shaders. |
| `raf_render` | `raf_agb`, `raf_assets`, `raf_core`, `raf_electronics`, `raf_particles`, `raf_ui` | Public `ApiGraphicBasic`, scene renderer, materials, lighting/environment frames, terrain chunks, billboards, particles, picking, gizmos, CPU recovery, bridge/render runtime, UI/CAD composition. |
| `raf_particles` | — | Particle asset definition and deterministic particle simulation. |
| `raf_navigation` | — | Navigation bake, navmesh/HPA/flow/funnel, crowd, steering, streaming, persistence, debug. |
| `raf_nodes` | `raf_core` | Node catalog, graph model, validation, graph-to-Rhai runtime compiler, domain node packs. |
| `raf_script` | `raf_assets`, `raf_core`, `raf_navigation`, `raf_nodes`, `raf_ui` | Rhai runtime and shared Host API, lifecycle/scheduling, domain API wrappers, reference analysis, prepared WASM seams. |
| `raf_electronics` | `raf_core` | Schematic/PCB domain, component library, netlist, DRC/ERC, DC simulation, PCB layout/footprints/geometry/manufacturing, circuit generator, extensions, CAD scene. |
| `raf_runtime` | `raf_assets`, `raf_core`, `raf_navigation`, `raf_nodes`, `raf_script`, `raf_ui` | Isolated fixed-tick `RuntimeWorld`, physics, navigation, animation, terrain collision, mind/motion, input/wind/wire, validation, session storage/loader. |
| `raf_player` | `raf_core`, `raf_net`, `raf_render`, `raf_runtime`, `raf_script`, `raf_ui` | Standalone Play host: application, graphics, game UI, headless capture/report, loading, observation, audio, session/gamepad, stream host, terrain frame. |
| `raf_ai` | `raf_core` | Agent runtime and history, Pilot real-time harness (`pilot/`: contracts, streaming tool schedulers, prompt/tool catalog), OpenAI-compatible transport, providers/auth/catalogs, tool registry, capabilities, media, vision bridge, director, model/asset generation. |
| `raf_cli` | `raf_assets`, `raf_core`, `raf_electronics` | `raf` CLI and MCP adapter: commands, attached editor client, live transport, MCP tools/resources, integration contract. |
| `raf_agent_cursors` | — | Multi-agent cursor feed/overlay helper (Windows implementation + stub + render/model). |
| `raf_hardware` | — | Board profiles, serial sessions, sensors/actuators, robot/ML-facing models, simulated transport. |
| `raf_net` | `raf_core` | Self-made streaming transport: framing, input, video, latency, session, WebRTC control plane, probe binaries. |
| `raf_web` | `raf_agb`, `raf_core`, `raf_render` | Browser host: WebGPU canvas app, scene, diagnostics. |

Dependency law: upper layers never import backend graphics API types. Only
`raf_agb` (and its own backends) owns GPU API resources; `raf_render` speaks
`ApiGraphicBasic`; `raf_render` may read `raf_electronics` CAD scene data for the
CAD surface but electronics never depends on render. `raf_core` stays free of
renderer/UI dependencies.

Module inventory for every crate is in [Appendix A](#appendix-a-crate-module-inventory).

---

## 2. Project, sessions, persistence, and undo

```mermaid
flowchart LR
  Project["project.ron + settings + locales"] --> Sessions["sessions/index.ron"]
  Sessions --> SessionDir["sessions/uuid/"]
  SessionDir --> Scene["scene.ron (SceneGraph)"]
  SessionDir --> Nodes["nodes.ron (NodeGraph)"]
  SessionDir --> Interface["interface doc (RafUI)"]
  SessionDir --> Schematic["schematic.ron"]
  SessionDir --> Pcb["pcb_layout.ron"]
  SessionDir --> Cam["editor_camera.ron"]
  Scene --> Commands["CommandGateway / CommandBus"]
  Nodes --> Commands
  Interface --> Commands
  Schematic --> Commands
  Pcb --> Commands
  Commands --> History["Scene/Electronics/Nodes history + transactions"]
  Commands --> Events["Events / revision / diagnostics"]
  Commands --> Persistence["ProjectStore + save/undo tokens"]
```

| Responsibility | Source |
| :--- | :--- |
| Scene graph, ECS storage, components, node identity | `crates/raf_core/src/scene/`, `crates/raf_core/src/ecs/` |
| Session registry and per-session documents | `crates/raf_core/src/session.rs`, `crates/raf_core/src/project.rs`, `crates/raf_core/src/project_store.rs` |
| Settings and runtime configuration | `crates/raf_core/src/config.rs`, `crates/raf_core/src/config/`, `crates/raf_core/src/runtime_config.rs` |
| Commands, budgets, protocol, transactions | `crates/raf_core/src/command.rs`, `command_budget.rs`, `command_protocol.rs`, `transaction.rs`, `capabilities.rs` |
| Events, hot reload, world state, IPC | `crates/raf_core/src/event.rs`, `hot_reload.rs`, `world_state.rs`, `ipc.rs` |
| Localization | `crates/raf_core/src/i18n.rs`, `crates/raf_core/locales/{en,es}.json` |
| Command parsing/catalog/gateway/executors | `crates/raf_editor/src/commands/{parser.rs,catalog.rs,gateway.rs,output.rs,mod.rs}`, `commands/game/`, `commands/electronics.rs`, `commands/terrain/`, `commands/lighting.rs`, `commands/lighting_bake.rs`, `commands/behavior.rs`, `commands/assets.rs`, `commands/sessions.rs`, `commands/ui.rs`, `commands/workspace.rs`, `commands/script.rs` |
| Native command routing and history | `crates/raf_editor/src/native_editor_commands.rs`, `native_editor_runtime.rs`, `scene_history.rs`, `electronics_history.rs`, `nodes_history.rs`, `ui_document_store.rs`, `hierarchy_state_store.rs` |
| Agent/collaboration state | `crates/raf_core/src/agent_context.rs`, `agent_context/`, `agent_task.rs`, `agent_contract.rs`, `collab.rs` |

Invariants:

- Authored mutations go through `CommandGateway`/`CommandBus` or a transactional
  snapshot; the history owns real revision, diff, and undo tokens.
- The editor, CLI, MCP, and native Agent share the command catalog
  (`assets/commands/catalog.json`) and kernel; there is no panel-only mutation path.
- The runtime never writes the authored document; sessions/assets are snapshotted
  for Play.
- Legacy root project paths remain readable; new saves use the session layout.

Canonical docs: [COMMANDS.md](COMMANDS.md), [AGENTS.md](AGENTS.md),
[ARCHITECTURE.md](ARCHITECTURE.md), [MODULARIZATION.md](MODULARIZATION.md).

---

## 3. Render and graphics contract

```mermaid
flowchart TD
  Host["Editor / Player / Web / CAD / RafUI producers"] --> RR["raf_render::bridge::RenderRuntime"]
  RR --> SR["SceneRenderer + scene_renderer/*"]
  RR --> UI["ApiGraphicBasic::ui_surface/*"]
  RR --> CAD["ApiGraphicBasic::cad_surface/*"]
  RR --> TER["raf_render::terrain/*"]
  RR --> MAT["material.rs + mesh/resource caches"]
  SR --> AGBAPI["ApiGraphicBasic product contract"]
  UI --> AGBAPI
  CAD --> AGBAPI
  TER --> AGBAPI
  AGBAPI --> PC["ApiGraphicBasic::product_composition/*"]
  PC --> PD["raf_agb::product::ProductDevice"]
  PD --> NAT["backends/native.rs"]
  NAT --> VK["Vulkan"]
  NAT --> DX["DX12"]
  NAT --> MT["Metal"]
  NAT --> WG["WebGPU"]
  PD --> REC["recorder.rs (CPU validation / headless)"]
  AGBAPI --> CPU["ApiGraphicBasic::device/backend_cpu.rs (CPU recovery)"]
```

### Render source map

| Responsibility | Key files |
| :--- | :--- |
| Public graphics owner and lifecycle | `crates/raf_render/src/ApiGraphicBasic/mod.rs`, `command_list.rs`, `mesh.rs`, `pipeline.rs`, `device.rs`, `device/{backend.rs,backend_cpu.rs,frame.rs}` |
| Asset ingress and texture/mesh residency | `ApiGraphicBasic/asset_ingress.rs`, `crates/raf_assets/src/ingress.rs`, `crates/raf_render/src/model_mesh_cache.rs`, `texture.rs`, `bounded_cache.rs` |
| Scene frame building | `crates/raf_render/src/scene_renderer.rs`, `scene_renderer/{billboard.rs,face_materials.rs,hlod.rs,skinning.rs}`, `scene_visibility.rs`, `spatial.rs`, `geometry/`, `camera.rs`, `projection.rs`, `math/` |
| Materials, transparency, color | `crates/raf_render/src/material.rs`, `uv_mapping.rs`, `optimized_filter.rs`, `post_process.rs`, `crates/raf_core/src/scene/`, `crates/raf_assets/src/material_document*.rs`, `material_catalog.rs` |
| Product composition | `ApiGraphicBasic/product_composition.rs`, `product_composition/`, `editor_compositor/{compose.rs,layers.rs,metrics.rs}`, `ui_surface/{presentation.rs,product_paint.rs,direct_host.rs,cpu_host.rs,cpu_renderer.rs}` |
| Private AGB execution | `crates/raf_agb/src/product.rs`, `product/{contract.rs,coverage.rs,encode/,paint_style.rs,paint_updates.rs,startup.rs,baked.rs}`, `device.rs`, `device/`, `resource_registry.rs`, `memory_ledger.rs`, `handles.rs`, `capabilities.rs`, `frame_scheduler.rs`, `frame_graph.rs`, `shaders/` |
| Native backends | `crates/raf_agb/src/backends/{native.rs,recorder.rs,resolve.rs,vulkan.rs,vulkan/,dx12.rs,dx12/,metal.rs,metal/,webgpu.rs}` |
| Picking, gizmos, overlays | `crates/raf_render/src/picking.rs`, `picking_id_buffer.rs`, `gizmo.rs`, `gizmo_visual.rs`, `editable.rs`, `ApiGraphicBasic/cad_surface*.rs`, `bridge/{gizmo_renderer.rs,render_runtime.rs,picking_policy.rs,transform_controller.rs}` |
| Viewport bridge/input/camera | `crates/raf_render/src/bridge/{viewport_bridge.rs,viewport_input.rs,input_handler.rs,editor_camera.rs,camera_helpers.rs}` |
| Particles and deform | `crates/raf_render/src/particles.rs`, `gpu_deform.rs` (prepared deformers), `crates/raf_particles/src/{asset.rs,sim.rs}` |
| Editor viewport wiring | `crates/raf_editor/src/panels/viewport*.rs`, `viewport_controller/`, `native_workbench*.rs`, `native_application/`, `gpu_canvas.rs` |

### Active pipeline facts

- `ApiGraphicBasic` is the public contract. `raf_agb` owns generation handles,
  product packets, device/pipeline state, memory ledger, frame graph, and native
  executors. Vulkan, DX12, Metal, and WebGPU are the active executor families;
  WGPU was retired in 0.11.5 and is not a dependency or fallback.
- Product packets carry ordered commands, resources, materials, and textures.
  `ProductDevice::prepare` re-executes a closure only when the source revision
  changes; `patch`/`apply_frame_patches` update texture/mesh/instance ranges and
  coalesce per-frame submissions. `PatchOutcome::Deferred` keeps the previous
  resident content when the staging/upload budget is exhausted.
- Camera, lighting, environment, shadow, filter, and viewport data travel in
  `FrameUniforms`; they do not re-upload static geometry. `ProductDevice`
  supports one packet or layered presentation where the backend advertises
  `supports_layers` (currently Vulkan composes scene + UI as two packets).
- Scene packets are reused only for camera-independent command streams; opaque
  and transparent order is stable and never depends on camera distance. During
  editor navigation, frustum culling/camera LOD are frozen and screen-space
  manipulators are omitted. Known rebuild paths remain for moving transforms,
  skinned meshes, and animated particles until instance/vertex patches and
  retained texture residency cover them.
- The backend-neutral frame graph (`raf_agb/src/frame_graph.rs`) is compiled
  into `FramePlan` by `device.rs` (`FramePlan::new`/`new_with_hdr`) and orders
  scene, optional HDR tonemap, overlays, and capture/present passes. See
  [FRAME_GRAPH.md](FRAME_GRAPH.md) and the backend contract in
  `product/contract.rs`/`backends/`.
- Shadow map and scene filter passes exist in Vulkan and DX12. Metal and WebGPU
  do not have those passes yet. CPU recovery reproduces the logical scene/CAD/UI
  path without GPU access.

### Budgets and quality gates (from the graphics program contract)

| Budget | Potato | Desktop |
| :--- | ---: | ---: |
| GPU residency | 256 MiB | 1 GiB |
| Staging | 16 MiB | 64 MiB |
| Frame upload | 8 MiB | 32 MiB |
| Target frame | 33.3 ms | 16.6 ms |
| Mesh cache entries | 4096 | 16384 |
| Texture cache entries | 512 | 2048 |

Quality is measured on named fixtures (`static_scene`, `active_scene`,
`ui_heavy`, `asset_scene`, `cpu_recovery`) with frame-time p50/p95/p99, CPU/GPU
timing, uploads, draw calls, resident memory, idle work, and load time. The full
initial gate table lives in the historical graphics program contract retained
in git; current 1.0 visual/performance gates are in [ROADMAP.md](ROADMAP.md).
Budget overruns must be reported and degraded explicitly, never ignored.

Canonical docs: [RENDERER.md](RENDERER.md), [APIGRAPHICBASIC.md](APIGRAPHICBASIC.md),
[.ai/APIGRAPHICBASIC.md](../.ai/APIGRAPHICBASIC.md),
[AGB_MIGRATION.md](AGB_MIGRATION.md), [FRAME_GRAPH.md](FRAME_GRAPH.md),
[GRAPHICS_QUALITY.md](GRAPHICS_QUALITY.md), [BILLBOARD_SYSTEM.md](BILLBOARD_SYSTEM.md),
[PERFORMANCE_TELEMETRY.md](PERFORMANCE_TELEMETRY.md),
[Optimization_USECASES.md](Optimization_USECASES.md).

---

## 4. Lighting and shadows

This is the largest "many files converge on one point" chain in the engine. The
convergence point is the scene/product composition: lighting frames are
assembled by the scene renderer into the scene packet and `FrameUniforms`
(camera, light, ambient, exposure, shadow and filter data); backends execute
them, and CPU recovery mirrors the formulas.

```mermaid
flowchart TD
  Env["raf_core::environment::EnvironmentSettings"] --> ECmd["editor commands + Lighting surfaces + bake job"]
  LightC["raf_core::scene::light::SceneLight (point/spot)"] --> ECmd
  ECmd --> SceneNode["SceneGraph authoring + undo"]
  SceneNode --> RT["raf_runtime environment APIs / world"]
  SceneNode --> SR["raf_render::scene_renderer"]
  Env --> EFrame["environment_frame.rs (EnvironmentFrame)"]
  LightC --> LFrame["entity_lights_frame.rs (EntityLightFrame)"]
  SR --> EFrame
  SR --> LFrame
  SR --> ShFrame["shadow_frame.rs (ShadowFrame, directional projection)"]
  SR --> LShFrame["local_shadow_frame.rs (LocalShadowFrame, selection)"]
  SR --> Bake["baked_lighting.rs + raf_assets/lighting/probe.rs + editor lighting_bake_*"]
  EFrame --> SR
  LFrame --> SR
  ShFrame --> SR
  LShFrame --> SR
  Bake --> SR
  SR --> Comp["scene packet + FrameUniforms"]
  Comp --> API["ApiGraphicBasic product_composition / command_list"]
  API --> AGB["raf_agb product/contract + encode/sky + backends"]
  AGB --> ShadowPass["Vulkan/DX12 shadow map + scene filter"]
  AGB --> CPUR["CPU recovery lighting formula"]
  Env --> ScriptAPI["raf_script environment_api + rhai_environment_api"]
  Env --> NodesAPI["raf_nodes environment_nodes"]
  Commands["lighting.set / lighting.reset / lighting.* authoring"] --> Env
  Commands --> SceneNode
  UI["panels/lighting_surface/* + native_workbench_lighting.rs"] --> Commands
  BakeUI["lighting_bake_panel.rs + lighting_bake_authoring.rs"] --> Bake
```

### Lighting source map

| Layer | Files | Role |
| :--- | :--- | :--- |
| Core data | `crates/raf_core/src/environment.rs` | `EnvironmentMode`, `LightingTechnology` (Current/Improved), `SunControl`, `SkyMode`, `SunSettings`, `SkySettings`, `EnvironmentClock`, `ShadowSettings`, `EnvironmentSettings`, property catalog. |
| Core entity lights | `crates/raf_core/src/scene/light.rs` | `LightKind` (point/spot), `SceneLight` (color, intensity, range, cones, enabled) + validation. |
| Authoring/UI | `crates/raf_editor/src/commands/lighting.rs`, `commands/game/light.rs`, `commands/lighting_bake.rs`, `lighting_bake_authoring.rs`, `lighting_bake_job.rs`, `lighting_bake_panel.rs`, `native_workbench_lighting.rs`, `native_workbench_input/lighting_bake_panel.rs`, `panels/lighting_surface/*`, `panels/lighting_bake_section.rs` | Hierarchy > Lighting navigation, Sun/Sky/Shadows/Clock/Performance, property edits, bake jobs and panels. |
| Scripting/nodes | `crates/raf_script/src/environment_api.rs`, `src/backends/rhai_environment_api.rs`, `crates/raf_nodes/src/environment_nodes.rs` | `set_environment`/`set_view_environment` and property catalog exposure; no separate control API. |
| Scene frames | `crates/raf_render/src/environment_frame.rs`, `entity_lights_frame.rs`, `shadow_frame.rs`, `local_shadow_frame.rs` | `EnvironmentFrame` + `linear_color`; `EntityLightFrame` + `collect_entity_lights`; `ShadowFrame`/`ShadowCaster`/`ShadowGeometry` with fitted directional projections; `LocalShadowFrame`/`LocalShadowLight`/`LocalShadowCasterFrame` with `select_local_shadow_lights` and `build_local_shadow_frame`. |
| CPU lighting | `crates/raf_render/src/lighting.rs`, `optimized_lighting.rs` | `Light`, `LightingEnv`, `compute_lighting`, `apply_fog`, `bloom_factor`; `ColorGrade`, `SurfaceLighting` for Current/Improved modes. |
| Advanced/baked frames | `crates/raf_render/src/cluster_lighting.rs`, `baked_lighting.rs`, `sky_stars.rs`, `gpu_deform.rs` | Cluster frame structures, baked probe/page sampling/cache, procedural stars; deformers (water/vegetation/cloth/hair/skeletal/blendshape/custom) — prepared/opt-in, not a general active effect. |
| Probe assets | `crates/raf_assets/src/lighting/probe.rs` | `ProbeRecord`, `ProbeGrid`, `ProbeSample`, `bake_probes`, `save_probe_grid`, `load_probe_grid`. |
| Product/execution | `crates/raf_agb/src/product/baked.rs`, `product/contract.rs`, `product/encode/sky.rs`, `backends/{dx12,vulkan}/{shadow.rs,local_shadow.rs,tonemap.rs}`, `backends/resolve.rs`, `shaders/{draw.wgsl,shadow.wgsl}`, `crates/raf_render/src/ApiGraphicBasic/product_composition.rs`, `command_list.rs`, `device/frame.rs`, `render_pipeline/{rasterizer.rs,vertex_color.rs}`, `scene_renderer.rs`, `scene_renderer/face_materials.rs`, `bridge/viewport_bridge.rs` | Product frames carry lighting/environment/shadow/filter data; native backends run shadow/filter/tonemap passes; CPU recovery evaluates the same logical lighting. |

### Active vs partial lighting behavior

- **Active:** one directional Sun with azimuth/elevation, color, intensity;
  colored ambient; solid or gradient sky with solar disk, haze, halo and stars;
  clock-driven Sun during local Play (respecting Pause/Step/Stop); up to 16
  enabled local point/spot lights per frame (smooth cone falloff, range,
  intensity); `Optimized current` and `Optimized improved` technology modes
  (hemispheric ambient, optional cel softness, exposure shoulder, sky haze/halo,
  five-tap scene-only spatial filter); opt-in single directional Sun shadow map;
  CPU/GPU parity for the active path.
- **Partial:** shadow map and scene filter are implemented for Vulkan and DX12;
  Metal and WebGPU still lack those passes. Baked probes/frames, cluster/local
  shadow frames, and prepared deformers exist in source but are not a complete
  general lighting/GI solution; verify the specific path in code and the docs
  before exposing or claiming it.
- **Not implemented / not promised:** cascades, contact shadows, per-light
  shadows, global illumination, volumetric lighting, a complete HDR post stack
  beyond the device HDR scene target + tonemap plan (for example bloom and color
  grading), and physical photometric calibration. Entity lights do not cast
  shadows.
- Quality/performance boundaries: shadow map residency, filter target admission
  (bounded to `min(64 MiB, budget / 16)` per owner), distance fade, caster
  selection and probe/page budgets live in the renderer/AGB contracts.
  `SceneFrameMetrics` reports filter passes/residency/denials. Frame-time
  claims require measured editor/player evidence.

Canonical docs: [LIGHTING.md](LIGHTING.md), [RENDERER.md](RENDERER.md),
[GRAPHICS_QUALITY.md](GRAPHICS_QUALITY.md), [AGB_MIGRATION.md](AGB_MIGRATION.md),
[ROADMAP.md](ROADMAP.md).

---

## 5. Terrain

```mermaid
flowchart LR
  Core["raf_core::terrain (brush, generator, heightfield, layers, presets, regions, road, surface, types)"]
  Assets["raf_assets::terrain (manifest .rterrain, pages, disk, io, edit, preview, regions, stream, surface_palette, template)"]
  Editor["raf_editor terrain workspace / commands / panels / jobs"]
  Script["raf_script::terrain_api + Rhai"]
  Runtime["raf_runtime::terrain collision"]
  Render["raf_render::terrain (chunk_mesh, frame, slots)"]
  Player["raf_player::terrain_frame"]
  Core --> Assets
  Core --> Editor
  Core --> Runtime
  Assets --> Editor
  Assets --> Render
  Assets --> Runtime
  Core --> Render
  Editor --> Core
  Script --> Core
  Script --> Runtime
  Render --> Player
  Runtime --> Player
```

| Layer | Files |
| :--- | :--- |
| Core terrain data/algorithms | `crates/raf_core/src/terrain/{mod.rs,brush.rs,generator.rs,heightfield.rs,layers.rs,presets.rs,regions.rs,road.rs,surface.rs,types.rs}` |
| Asset format/streaming | `crates/raf_assets/src/terrain/{manifest.rs,page.rs,disk.rs,io.rs,stream.rs,edit.rs,preview.rs,regions.rs,surface_palette.rs,template.rs,textures/}` + `.rterrain` manifests and chunk pages |
| Runtime collision | `crates/raf_runtime/src/terrain/{mod.rs,collision.rs}` |
| Renderer | `crates/raf_render/src/terrain/{chunk_mesh.rs,frame.rs,slots.rs,mod.rs}` + `SceneRenderer::build_frame_with_terrain` |
| Player bridge | `crates/raf_player/src/terrain_frame.rs` |
| Editor authoring | `crates/raf_editor/src/terrain_workspace.rs`, `terrain_workspace/{brush.rs,cursor.rs,measure.rs,presets.rs,region.rs,section.rs,tools.rs}`, `terrain_authoring.rs`, `terrain_job.rs`, `terrain_job/`, `terrain_panel.rs`, `terrain_region.rs`, `commands/terrain.rs`, `commands/terrain/`, `panels/terrain_surface*.rs`, `panels/terrain_overlay*.rs`, `native_workbench_terrain.rs`, `native_workbench_input/terrain_panel.rs` |
| Scripting | `crates/raf_script/src/terrain_api.rs` + Rhai terrain bindings |

Active behavior: deterministic heightfields, generator/presets/regions/roads,
terrain asset manifests and streaming pages, LOD chunk meshes (0–3 interior
samples, fixed diagonal, edge skirts, AABB bounds), layer color/material
blending, stable chunk mesh slots with patch support, runtime collision, editor
sculpt/paint/region tools, and Rhai/Agent command exposure.

Known gaps to respect: there is no dedicated water/ocean/river simulation
system. The `river` terrain preset is terrain coloring; `gpu_deform::Water` is
a prepared deformer contract, not a water renderer. Terrain chunks are excluded
from the v1 shadow-caster pass. See [RENDERER.md](RENDERER.md) and
[ROADMAP.md](ROADMAP.md) before claiming new terrain effects.

---

## 6. Billboards, materials, and models

Billboard v1 is the reference example of a complete feature vertical slice; see
[BILLBOARD_SYSTEM.md](BILLBOARD_SYSTEM.md) for the full user/API contract.

```mermaid
flowchart LR
  Doc[".rafbillboard document (raf_assets::billboard_asset)"]
  Catalog["raf_assets authoring_catalog / project_catalog / Assets card"]
  Node["raf_core::scene::billboard::BillboardComponent + SceneNode.billboard"]
  Cmd["raf_editor commands/game/billboard.rs + billboard_assets.rs + native_billboard_ui.rs"]
  Render["raf_render scene_renderer/billboard.rs + geometry/primitives::billboard_quad"]
  Rhai["raf_script node_handle.rs billboard properties"]
  Cli["raf_cli MCP schemas + Agent tool_pack"]
  Doc --> Catalog
  Catalog --> Cmd
  Cmd --> Node
  Node --> Render
  Node --> Rhai
  Node --> Cli
  Cmd --> Render
```

| Piece | Files |
| :--- | :--- |
| Asset document/validation | `crates/raf_assets/src/billboard_asset.rs`, `billboard_asset/tests.rs`, `authoring_catalog.rs`; `.rafbillboard` RON/JSON with `.rafbillboard` extension, 512 KiB cap, FNV-1a content hash |
| Scene component/snapshot | `crates/raf_core/src/scene/billboard.rs`, `scene/graph/nodes.rs`, `scene/mod.rs` |
| Rendering | `crates/raf_render/src/scene_renderer/billboard.rs`, `scene_renderer.rs`, `geometry/primitives.rs` (shared unit quad), Material v2 queues/pipelines |
| Editor/catalog/placement | `crates/raf_editor/src/billboard_assets.rs`, `native_billboard_ui.rs`, `commands/game/billboard.rs`, `native_editor_commands.rs`, `authoring_placement.rs`, `asset_previews.rs`, `project_catalog.rs`, `panels/assets_surface/catalog.rs` |
| Scripting/Agent/CLI/MCP | `crates/raf_script/src/node_handle.rs`, `crates/raf_editor/src/agent_executor/tool_pack.rs`, `crates/raf_cli/src/cli/mcp/schemas.rs` |

Related material/model surfaces:

- Material v2: `crates/raf_render/src/material.rs`, `crates/raf_render/src/mesh.rs`, `scene_renderer/face_materials.rs`, asset docs in `crates/raf_assets/src/material_document*.rs` and `material_catalog.rs`; opaque/mask/blend queues, two-sided lighting, texture slots (base, normal, metallic-roughness, emissive, AO).
- Models/skeletal: `crates/raf_assets/src/model_asset*.rs`, `skeletal_model*.rs`, `animation_asset.rs`, `animation_import.rs`, `model_export.rs`, `raf_render/src/scene_renderer/{skinning.rs,face_materials.rs}`, `crates/raf_runtime/src/animation/`; CPU skinning/cache limits are documented in [ROADMAP.md](ROADMAP.md) (0.12.5/0.12.6 track) and code.
- Mesh editing: `crates/raf_core/src/scene/` editable mesh data, `crates/raf_editor/src/commands/game/mesh*`, `agent_executor/modeling.rs`, docs [MESH_EDITING.md](MESH_EDITING.md), [MODEL_AUTHORING.md](MODEL_AUTHORING.md).
- Assemblies: [ASSEMBLIES.md](ASSEMBLIES.md).

Billboard v1 limits: no flip, atlas/flipbook animation, per-billboard sorting
layer/order, depth-test/write toggles, or billboard shadow casting; visual and
performance capture evidence remain separate gates.

---

## 7. Assets pipeline

| Responsibility | Source |
| :--- | :--- |
| Asset catalog/browser and project paths | `crates/raf_assets/src/{browser.rs,asset_paths.rs,authoring_catalog.rs,lib.rs}` |
| Import/ingress and validation | `crates/raf_assets/src/{importer.rs,ingress.rs,recommendation.rs,recommendation/,model_export.rs}` |
| Formats | terrain, billboard, material document, model/skeletal, animation, audio, mind, motion, primitive manifests under `crates/raf_assets/src/` |
| Primitive/prefab manifests | `crates/raf_assets/src/{primitive_manifest.rs,primitives.rs,prefabs/}` |
| Editor catalog/previews/placement | `crates/raf_editor/src/{project_catalog.rs,asset_previews.rs,authoring_placement.rs,billboard_assets.rs,particle_assets.rs,agent_asset_tools/}`, `panels/assets_surface/*` |
| Asset commands | `crates/raf_editor/src/commands/assets.rs`, `crates/raf_assets/src/item_document.rs` |

Asset rules:

- Project-relative references; no traversal/absolute paths; asset admission and
  decode go through `raf_assets::ingress` and `ApiGraphicBasic::asset_ingress`.
- Scene instances that need frame-path stability keep resolved snapshots (for
  example billboard snapshots) instead of reading files during rendering.
- Missing/broken assets produce a visible fallback + diagnostic; they do not
  silently disappear.
- Work is bounded by admission/memory/upload budgets; thumbnails and heavy
  imports run off the main frame path.

---

## 8. RafUI and editor

```mermaid
flowchart TD
  Domain["Domain state (scene/CAD/project/editor)"] --> VM["Surface builders (raf_editor/panels/*_surface + hosts)"]
  VM --> Doc["raf_ui::UiDocument (nodes, layout, style, text keys, actions)"]
  Doc --> Frame["raf_render::ApiGraphicBasic::ui_surface compilation/layout/paint"]
  Frame --> Draw["UiSurfaceDrawList -> ProductPacket paint"]
  Draw --> API["ApiGraphicBasic / AGB composition"]
  Input["Winit input"] --> SurfaceHost["native surface hosts (native_workbench_input, panels/*_host)"]
  SurfaceHost --> Actions["typed UiAction"]
  Actions --> Gateway["application/command boundary"]
  Gateway --> Domain
```

| Responsibility | Key files |
| :--- | :--- |
| Retained model | `crates/raf_ui/src/{document.rs,node.rs,controls.rs,layout.rs,style.rs,visual.rs,text.rs,components.rs,components/,state.rs,interaction.rs,interaction/,focus.rs,overlays.rs,docking.rs,motion.rs,game_ui.rs,menu.rs,automation.rs,editing.rs,composition.rs,action_bar.rs}` |
| Compilation/paint/text/images | `crates/raf_render/src/ApiGraphicBasic/ui_surface/{mod.rs,compilation.rs,render.rs,regional_layout.rs,regional_paint.rs,flow_sizing.rs,text_atlas.rs,images.rs,image_resource_loader.rs,effects.rs,product_paint.rs,direct_host.rs,cpu_host.rs,cpu_renderer.rs,native_window*.rs}` |
| Editor surfaces/hosts | `crates/raf_editor/src/panels/` (all `*_surface.rs`, `*_surface_host.rs`), `native_workbench_surface.rs`, `native_workbench_input.rs`, `native_surface.rs`, `native_application/`, `native_workbench/`, `settings_surface/`, `project_settings_surface/`, `studio_surface/`, `application_bar_surface.rs`, `application_bar_host.rs`, `application_menu.rs` |
| Domain/workbench control | `native_workbench.rs`, `native_editor_runtime.rs`, `native_project_controller.rs`, `native_session_switch.rs`, `editor_editor.rs`/`editor_workspace.rs`, `theme.rs`, `ui_atoms.rs`, `ui_document_store.rs`, `hierarchy_state_store.rs` |
| Accessibility | `crates/raf_editor/src/native_accessibility/` (Windows UI Automation provider; bounded semantic snapshots) |
| Game UI runtime | `crates/raf_ui/src/game_ui.rs`, `crates/raf_editor/src/panels/interface_*_surface*.rs`, `crates/raf_player/src/game_ui.rs` |
| Motion/mind docs | [RAFMOTION.md](RAFMOTION.md), [RAFMIND.md](RAFMIND.md), [GAME_UI.md](GAME_UI.md) |

Rules: surface documents never mutate domain state directly; hosts own transient
state/input; actions route through the application/command boundary. Layout
intrinsics, virtualized long content, text-atlas compaction and paint-only
diagnostics follow [RAF_UI.md](RAF_UI.md) and [EDITOR_RAFUI.md](EDITOR_RAFUI.md).

---

## 9. Agent, AI, CLI, and MCP

```mermaid
flowchart TD
  Panel["Native Agent UI (raf_editor panels/agent_surface + ai_chat + native_agents)"] --> Runtime["raf_ai::agent_runtime"]
  Runtime --> Transport["raf_ai::openai_client / provider_catalog / chatgpt_auth / curated_models"]
  Runtime --> History["raf_ai::agent_history (.ai/agent_history.ron)"]
  Runtime --> Tools["Contextual tool pack (raf_editor agent_executor/*)"]
  Tools --> Gateway["CommandGateway -> domain kernel"]
  Contracts["crates/raf_ai/AGENT.md + agent_contract/{AGENTS.md,skills/*}"] --> Runtime
  Tools --> Evidence["agent_context / capture / artifacts / runtime_jobs / performance"]
  Cli["raf CLI / MCP (raf_cli)"] --> Attach["attached editor endpoint (raf_editor attached.rs / native_attached_executor)"]
  Attach --> Gateway
  Cli --> Live["live loopback + JSONL/MCP adapters"]
  Cursor["raf_agent_cursors"] --> Feed["cursor feed files + overlay"]
  Collab["raf_core::collab + commands catalog"] --> Gateway
```

| Responsibility | Key files |
| :--- | :--- |
| Provider/agent runtime | `crates/raf_ai/src/{agent_runtime.rs,agent_runtime/,agent_history.rs,openai_client.rs,provider.rs,provider_catalog.rs,curated_models.rs,chatgpt_auth.rs,chatgpt_responses.rs,puerto.rs,tool_registry.rs,chat.rs,chat_media.rs,model_capabilities.rs,vision_bridge.rs,image_worker.rs,director.rs,asset_gen.rs,model_generation.rs,mesh_provider.rs}` |
| Native agent contract | `crates/raf_ai/AGENT.md`, `crates/raf_ai/agent_contract/AGENTS.md`, `agent_contract/skills/{index.json,raf-model-authoring.md,raf-game-authoring.md,raf-runtime-verify.md,raf-creative-ui-craftsmanship.md}` (embedded in editor/CLI) |
| Editor-side Agent | `crates/raf_editor/src/panels/{agent_surface/,agent_surface.rs,ai_chat.rs,ai_model_options.rs}`, `agent_context.rs`, `agent_executor/{tool_pack.rs,execution.rs,intent.rs,evidence.rs,capture.rs,image.rs,modeling.rs,performance.rs,runtime_jobs.rs,schemas.rs,scripting.rs,world_build.rs}`, `agent_asset_tools/`, `agent_artifacts.rs`, `agent_map_capture.rs`, `agent_media/`, `agent_media.rs`, `agent_preview.rs`, `agent_project_store.rs`, `agent_scene_capture.rs`, `agent_service.rs`, `native_agents.rs`, `attached.rs`, `attach_status.rs`, `native_attached_executor/`, `native_attached_executor.rs` |
| External CLI/MCP | `crates/raf_cli/src/{main.rs,attached.rs,discovery.rs}`, `cli/{args.rs,attach.rs,commands.rs,commands/,integration.rs,live.rs,mcp.rs,mcp/,output.rs}` |
| Collaboration/concurrency | `crates/raf_core/src/collab.rs`, agent/lease commands in `assets/commands/catalog.json`, [AGENT_CONCURRENCY.md](AGENT_CONCURRENCY.md), [AGENT_CURSORS.md](AGENT_CURSORS.md) |
| Command catalog | `assets/commands/catalog.json` (shared by console, Agent, CLI, MCP) |

Canonical docs: [AI_SYSTEM.md](AI_SYSTEM.md), [AGENT_CLI_MCP_EXPANSION.md](AGENT_CLI_MCP_EXPANSION.md),
[CLI_MCP_QUICKSTART.md](CLI_MCP_QUICKSTART.md), [AGENT_SETUP.md](AGENT_SETUP.md),
[AGENT_WORKSPACE.md](AGENT_WORKSPACE.md), [AGENT_IMAGE_TOOLS.md](AGENT_IMAGE_TOOLS.md),
[AGENT_CONCURRENCY.md](AGENT_CONCURRENCY.md), [AGENT_CURSORS.md](AGENT_CURSORS.md).

Boundary: the Agent is an editor co-developer; mutations go through the shared
command gateway with revision/preview/undo; the Agent does not start Play
implicitly or receive the runtime simulation loop. Automatic vision/capture
evidence uses bounded project artifacts; it never substitutes for human
confirmation where confirmation is required.

---

## 10. Scripting, runtime, and player

```mermaid
flowchart TD
  Scene["Authored SceneGraph + session Nodes + attached scripts"] --> Snap["Isolated RuntimeWorld snapshot (raf_runtime)"]
  Snap --> World["world.rs fixed tick"]
  World --> Script["raf_script::RhaiScriptRuntime (attachments, schedules, Host API)"]
  Nodes["raf_nodes runtime_compiler"] --> Script
  Script --> Host["host_api / node_handle / host/*_ops + domain APIs"]
  Host --> SceneMut["Snapshot scene/component mutations"]
  World --> Physics["physics.rs + physics_* modules"]
  World --> Nav["navigation.rs + raf_navigation assets"]
  World --> Anim["animation/ + skinning/rig hooks"]
  World --> TerrainC["terrain/ collision"]
  World --> MindMotion["mind/ + motion/ + wind.rs + particles"]
  World --> Audio["audio command queue"]
  World --> Player["raf_player presentation / capture / stream"]
  Player --> Render["raf_render + ApiGraphicBasic"]
  Player --> Capture["headless.rs + report.json + PNG frames"]
```

| Responsibility | Key files |
| :--- | :--- |
| Runtime world/lifecycle | `crates/raf_runtime/src/{world.rs,world/,manifest.rs,validation.rs,wire.rs,session_loader.rs,storage.rs,input.rs,wind.rs}` |
| Physics | `crates/raf_runtime/src/{physics.rs,physics_character.rs,physics_constraints.rs,physics_contacts.rs,physics_dynamics.rs,physics_joints.rs,physics_response.rs,physics_shapes.rs,physics_spatial.rs}` |
| Navigation, animation, terrain, mind/motion | `raf_runtime/src/{navigation.rs,navigation_asset.rs,animation.rs,animation/,terrain/,mind/,motion/}` |
| Scripting host | `crates/raf_script/src/{runtime.rs,runtime/,host_api.rs,host/,node_handle.rs,value.rs,prelude.rs,lib.rs,services.rs,reference_analysis.rs,references.rs,api_catalog.rs}`; domain APIs `{behavior,camera,character,environment,ik,inventory,joint,material,mind,motion,navigation,physics,quality,query,terrain,ui,vehicle,viewport}_api.rs`; adapters `backends/{rhai_backend.rs,rhai_*_api.rs,node_backend.rs,wasm_contract.rs,wasm_backend.rs,wasm_host.rs}` |
| Visual Nodes | `crates/raf_nodes/src/{node.rs,catalog.rs,graph.rs,compiler.rs,runtime_compiler.rs,executor.rs,scene_nodes.rs,entity_nodes.rs,behavior_nodes.rs,environment_nodes.rs,flow_nodes.rs,input_nodes.rs,math_nodes.rs,physics_nodes.rs,service_nodes.rs,hardware_nodes.rs}` |
| Player host | `crates/raf_player/src/{application.rs,graphics.rs,game_ui.rs,headless.rs,loading.rs,observation.rs,audio.rs,physics_debug.rs,runtime_log.rs,session.rs,session/,stream_host.rs,surface.rs,terrain_frame.rs,bin/}` |
| Runtime assets | `crates/raf_runtime/src/project?` (none), project files via `raf_core`; scripts/assets loaded through `raf_assets`; `crates/raf_player/src/loading.rs` |

Runtime rules:

- Fixed tick, deterministic simulation; no wall-clock time in simulation,
  input, or navigation. Pause/Step/Stop are explicit controls; a bounded
  headless run is not a persistent process.
- Play consumes an isolated snapshot; Stop discards simulation changes and never
  writes the authored scene. `runtime.capture`/`runtime.state` are read-only.
- Rhai is the active script executor; supported Nodes compile to Rhai through
  `raf_nodes::runtime_compiler` and use the same Host API. C++/WASM/WASM-like
  compiled-language support is a prepared seam; no compiler/executor provider is
  installed and attaching a source file does not make it executable. See
  [SCRIPTING_INTERNALS.md](SCRIPTING_INTERNALS.md), [SCRIPTING_GUIDE.md](SCRIPTING_GUIDE.md),
  [RHAI_API.md](RHAI_API.md), [RUNTIME_SERVICES.md](RUNTIME_SERVICES.md),
  [LOCAL_RUNTIME.md](LOCAL_RUNTIME.md), [PHYSICS_RUNTIME.md](PHYSICS_RUNTIME.md),
  [CAMERA_RUNTIME.md](CAMERA_RUNTIME.md), [BEHAVIOR_RUNTIME.md](BEHAVIOR_RUNTIME.md),
  [NODES_SYSTEM.md](NODES_SYSTEM.md), [AUDIO.md](AUDIO.md).

---

## 11. Electronics

Full consolidated architecture: [ELECTRONICS.md](ELECTRONICS.md). The source
split is:

| Layer | Files |
| :--- | :--- |
| Domain model | `crates/raf_electronics/src/{lib.rs,component.rs,library.rs,schematic.rs,netlist.rs,drc.rs,simulation.rs,extensions.rs,storage.rs,export.rs,circuit_generator.rs,fingerprint.rs,symbol.rs,cad_scene.rs,cad_pcb_bodies.rs,cad_footprint_graphics.rs,cad_interaction.rs}` |
| PCB | `crates/raf_electronics/src/pcb/{mod.rs,layout.rs,geometry.rs,rules.rs,drc.rs,footprint.rs,footprint_asset.rs,footprint_asset/,builtin_footprints.rs,manufacturing.rs,assembly.rs,scene_mesh.rs,scene_project.rs}` |
| Editor integration | `crates/raf_editor/src/{electronics_controller.rs,electronics_controller/,electronics_controller_interaction.rs,electronics_controller_interaction/,electronics_action.rs,electronics_analysis.rs,electronics_assets.rs,electronics_command_adapter.rs,electronics_component_authoring.rs,electronics_document.rs,electronics_history.rs,electronics_lab*.rs,electronics_manufacturing.rs,electronics_minimap.rs,electronics_pcb_authoring.rs,electronics_viewport_3d.rs,electronics_workspace_qa.rs,native_electronics.rs,native_workbench_electronics*.rs,native_workbench_footprints.rs,pcb_document.rs,schematic_document.rs,commands/electronics.rs}` |
| UI surfaces | `crates/raf_editor/src/panels/{electronics_*_surface.rs,pcb_*_surface.rs,pcb_view/,schematic_view/}`, `native_workbench_electronics.rs` |
| Renderer | `crates/raf_render/src/ApiGraphicBasic/{cad_surface.rs,cad_surface/,cad_surface_host.rs,cad_board_surface.rs}`, `crates/raf_electronics/src/cad_scene.rs` |
| Lab/hardware | `ELECTRONICS_LAB.md`, `crates/raf_hardware/src/{board.rs,serial_session.rs,simulated.rs}`, `crates/raf_editor/src/electronics_lab*.rs` |

Flow: `RafUI -> CommandGateway -> NativeElectronicsEditor -> raf_electronics`;
render path `NativeElectronicsEditor.scene -> ApiGraphicBasic CadSurface ->
RenderRuntime`. Schematic is the electrical source of truth; PCB is a
synchronized physical document with preserved manual placement/traces. Analysis
workers run DRC/ERC/DC simulation outside the UI thread. See
[ELECTRONICS.md](ELECTRONICS.md) for commands, physical rules, export, saving
recovery, limits, and evidence.

---

## 12. Hardware, networking, web, and cloud

| Domain | Source | Docs |
| :--- | :--- | :--- |
| Hardware/IoT | `crates/raf_hardware/src/{board.rs,serial_session.rs,simulated.rs,sensor.rs,actuator.rs,robot.rs,ml.rs,lib.rs}`; editor lab files | [ELECTRONICS_LAB.md](ELECTRONICS_LAB.md) |
| Streaming transport | `crates/raf_net/src/{protocol.rs,frame.rs,messages.rs,session.rs,input.rs,video.rs,latency.rs,codec.rs,lib.rs,webrtc/,bin/}`; `crates/raf_player/src/stream_host.rs` | [CLOUD_STREAMING.md](CLOUD_STREAMING.md), [WEBRTC.md](WEBRTC.md) |
| Web/WASM | `crates/raf_web/src/{app.rs,scene.rs,diagnostics.rs}`; `crates/raf_agb/web/` | [WASM.md](WASM.md), [AGB_MIGRATION.md](AGB_MIGRATION.md) |
| Navigation | `crates/raf_navigation/src/{lib.rs,bake.rs,navmesh.rs,hpa.rs,flow.rs,funnel.rs,crowd.rs,steering.rs,path.rs,request.rs,streaming.rs,persist.rs,obstacles.rs,offmesh.rs,debug.rs,config.rs,mesh.rs,math.rs,error.rs}` | [../crates/raf_navigation/README.md](../crates/raf_navigation/README.md) |
| Particles | `crates/raf_particles/src/{asset.rs,sim.rs}`, `crates/raf_render/src/particles.rs`, `crates/raf_editor/src/particle_assets.rs`, `panels/particle_*_surface.rs` | [../assets/particles/README.md](../assets/particles/README.md) |
| Cursor overlay | `crates/raf_agent_cursors/src/{main.rs,model.rs,render.rs,scene.rs,platform_windows.rs,platform_stub.rs}` | [AGENT_CURSORS.md](AGENT_CURSORS.md) |

Streaming boundary: transport framing/session/input/video are implemented on the
self-made path; WebRTC control-plane contracts exist, while a full media plane is
still out of scope. The headless player capture/report and streaming host share
`raf_player` presentation/readback. WASM is experimental/demo-scoped with
documented limits. See their docs for exact gates.

---

## 13. Status and evidence matrix

Status labels: **A** active, **P** partial, **Pr** prepared, **R** retired.
"Evidence boundary" names what must be shown; it is not a claim that every gate
has already run on every platform.

| Subsystem | Status | Entry points | Canonical contract | Evidence boundary |
| :--- | :--- | :--- | :--- | :--- |
| Scene/ECS, commands, transactions, history | A | `raf_core/src/scene`, `command.rs`, `transaction.rs`; `raf_editor/src/commands/` | Agent.md, COMMANDS.md, AGENTS.md | Command preview/apply/diff/revision/undo tests; editor history; no silent mutation |
| Sessions/project persistence | A | `raf_core/src/session.rs`, `project_store.rs`; `raf_editor/src/native_project_controller.rs` | ARCHITECTURE.md, GETTING_STARTED.md | Session create/open/duplicate/remove, save/load, legacy root compatibility |
| ApiGraphicBasic product path | A | `raf_render/src/ApiGraphicBasic`, `raf_agb/src/product.rs`, `backends/native.rs` | APIGRAPHICBASIC.md, AGB_MIGRATION.md | Coverage matrix rows per backend; headless capture; native probe evidence in AGB_MIGRATION.md |
| Vulkan executor | A | `raf_agb/src/backends/vulkan*` | AGB_MIGRATION.md, FRAME_GRAPH.md | Window/capture/shadow/filter/layers; product verification on real window |
| DX12 executor | A | `raf_agb/src/backends/dx12*` | AGB_MIGRATION.md | Offscreen capture/window/shadow/filter; real capture evidence |
| Metal executor | A/P | `raf_agb/src/backends/metal*` | AGB_MIGRATION.md | Cross-target checks and capture; product Apple integration/shadow/filter pending |
| WebGPU executor | A/P | `raf_agb/src/backends/webgpu.rs`, `raf_web` | WASM.md, AGB_MIGRATION.md | Browser canvas/capture; shadow/filter/sRGB presentation pending |
| CPU recovery | A | `ApiGraphicBasic/device/backend_cpu.rs`, `software_raster.rs`, `render_pipeline/*` | RENDERER.md, APIGRAPHICBASIC.md | Parity fixtures/captures; known CPU approximations documented per feature |
| RafUI retained UI | A | `raf_ui/src`, `ApiGraphicBasic/ui_surface`, editor surface/hosts | RAF_UI.md, EDITOR_RAFUI.md, STUDIO_GRADE_UI.md | Focus/keyboard/layout/contrast, CPU/GPU recovery, real-window visual checks |
| Lighting environment/lights | A | `raf_core/src/environment.rs`, `scene/light.rs`; renderer lighting frames/backends | LIGHTING.md, RENDERER.md | GPU/CPU parity, property catalog, optimized Current/Improved captures |
| Directional Sun shadows | A/P | `shadow_frame.rs`; Vulkan/DX12 `shadow.rs`, local shadow files | LIGHTING.md, AGB_MIGRATION.md | Opt-in shadow fixtures; Vulkan/DX12 only; Metal/WebGPU pending; CPU cap 256 |
| Baked lighting/probes/advanced frames | P/Pr | `baked_lighting.rs`, `cluster_lighting.rs`, `local_shadow_frame.rs`, `raf_assets/lighting/probe.rs`, editor `lighting_bake_*` | LIGHTING.md, ROADMAP.md | Verify specific path in code; no claim of general GI/SSAO/volumetrics |
| Terrain runtime/assets/render | A | `raf_core/src/terrain`, `raf_assets/src/terrain`, `raf_runtime/src/terrain`, `raf_render/src/terrain`, editor terrain workspace | RENDERER.md, COMMANDS.md, ROADMAP.md | Chunk/LOD/slot tests, streamer, collision, terrain authoring; capture and perf gates |
| Billboards v1 | A | `raf_core/src/scene/billboard.rs`, `raf_assets/src/billboard_asset.rs`, renderer billboard, editor catalog/Inspector, Rhai | BILLBOARD_SYSTEM.md | Unit tests for doc/catalog/commands/renderer/Inspector/Rhai; visual/perf capture still separate |
| Scripting Rhai + Host API | A | `raf_script/src`, `raf_runtime/src/world.rs`, `raf_nodes/src/runtime_compiler.rs` | SCRIPTING_GUIDE.md, SCRIPTING_INTERNALS.md, RHAI_API.md | Execution path tests, lifecycle/reload, fixed-tick runtime capture |
| Visual Nodes | A/P | `raf_nodes/src`, editor `panels/nodes_*`, `nodes_history.rs` | NODES_SYSTEM.md, SCRIPTING_INTERNALS.md | Authoring validation/save/load; supported graphs compile to Rhai; unsupported reported |
| WASM/C++ compiled scripting | Pr | `raf_script/src/backends/wasm_*`; `docs/MODDING.md` | SCRIPTING_INTERNALS.md, MODDING.md | Contracts only; no installed provider; not active in Play |
| Local Play/runtime | A/P | `raf_runtime/src`, `raf_player/src`, `raf_editor/src/native_game_runtime.rs` | LOCAL_RUNTIME.md, RUNTIME_SERVICES.md | Headless capture/report; state/revision unchanged; native-window acceptance separate |
| Physics/collision | A | `raf_runtime/src/physics*.rs`, `raf_script/src/physics_api.rs`, `raf_core` physics nodes | PHYSICS_RUNTIME.md | Deterministic ticks, contacts, character/vehicle/joint tests; documented limits |
| Audio v1 | A/P | `raf_player/src/audio.rs`, `raf_script/src/host/audio_ops.rs`, `raf_assets/src/audio_asset.rs` | AUDIO.md | WAV PCM buses/3D attenuation/voice budget; decoding/mixer/waveform pending |
| Animation/skinning | A/P | `raf_runtime/src/animation*`, `raf_assets/src/animation*`, `raf_render/src/scene_renderer/skinning.rs` | ROADMAP.md, MODEL_AUTHORING.md | CPU skinning cache limits; GPU skinning/full character import tracked as roadmap gap |
| RafMind/RafMotion | A | `raf_core/src/{mind,motion}`, `raf_assets/src/{mind_asset,motion_asset}.rs`, `raf_runtime/src/{mind,motion}`, `raf_script/src/{mind_api,motion_api}.rs` | RAFMIND.md, RAFMOTION.md | Template/runtime tests, fixed tick, commands/events; visual/gameplay evidence per project |
| Agent runtime/providers | A/P | `raf_ai/src`, `raf_editor/src/panels/agent_surface*`, `ai_chat.rs`, `agent_executor/` | AI_SYSTEM.md, AGENT_SETUP.md, AGENT_IMAGE_TOOLS.md | Panel/session/transport tests; provider-specific live behavior not assumed; images bounded |
| CLI/MCP attached + concurrency | A | `raf_cli/src`, `raf_editor/src/attached.rs`, `native_attached_executor*`, `raf_core/src/collab.rs` | CLI_MCP_QUICKSTART.md, AGENT_CONCURRENCY.md, AGENT_CLI_MCP_EXPANSION.md | Attached handshake/revision/undo; leases/stamps/journal; legacy agentless ungated note |
| Electronics schematic | A | `raf_electronics/src/{schematic,netlist,drc,simulation,library,component}.rs`; editor electronics controller/surfaces | ELECTRONICS.md, COMMANDS.md | Unit/integration tests; DRC/DC simulation; analysis worker cancellation; native-window QA separate |
| Electronics PCB/footprints/manufacturing | A/P | `raf_electronics/src/pcb/{layout,geometry,rules,drc,footprint,footprint_asset,builtin_footprints,manufacturing,assembly}.rs`; editor PCB surfaces | ELECTRONICS.md | Gerber/Excellon/assembly tests + independent JSON/geometry checks; 2 copper layers, no paste/3D; fabrication certification is user responsibility |
| Electronics laboratory | A/P | `raf_editor/src/electronics_lab*.rs`, `raf_hardware/src/{board,serial_session,simulated}.rs` | ELECTRONICS_LAB.md | Protocol/simulated transport tests; real serial hardware/OTA target behavior external |
| Navigation | A | `crates/raf_navigation/src`, `raf_runtime/src/navigation*.rs`, `raf_script/src/navigation_api.rs` | crate README, RHAI_API.md | Bake/crowd/path tests; runtime capture; budgets |
| Particles | A/P | `raf_particles/src`, `raf_render/src/particles.rs`, editor particle surfaces | assets/particles/README.md | Deterministic sim tests, bounded rendering; perf evidence per scene |
| Cloud streaming/WebRTC | A/P | `raf_net/src`, `raf_player/src/stream_host.rs` | CLOUD_STREAMING.md, WEBRTC.md | Headless/one-client stream tests; WebRTC media plane remains pending |
| Web/WASM host | A/P | `raf_web/src`, `crates/raf_agb/web` | WASM.md | wasm32 check/build, browser canvas evidence; promotion criteria pending |
| Complements/C++ mods | Pr/R | `raf_core/src/complement.rs` (prepared), `raf_electronics/src/extensions.rs` (active Rust hooks) | MODDING.md | UI ComplementRegistry not auto-mounted; C++ DLL path not active in Play; Rust electronics hooks active |
| Historical stabilisation log, old agent frontend, retired shading modes | R | git history only | — | Removed from working tree during documentation cleanup |

---

## 14. Cross-cutting contracts

- **Command kernel and catalog:** `assets/commands/catalog.json`, `raf_core/src/command*.rs`, `raf_editor/src/commands/`, `raf_cli`, and the native Agent executor all share the same request/response protocol. Adding an action means adding domain semantics first, then the catalog entry and every adapter route.
- **Undo/revision:** authored changes return revision/diff/verification and real undo tokens from the owning history; tokens are bound to project/session/revision. Attached clients must send `expected_revision`/idempotency and honor preview/confirmation.
- **i18n:** all user-facing text uses `t("namespace.key", lang)` with synchronized `crates/raf_core/locales/en.json` and `es.json`. See [translations.md](translations.md).
- **Settings:** persistent engine settings live in `EngineSettings` (`crates/raf_core/src/config.rs`) with serde defaults; runtime-local preferences live in `runtime_config.rs`/project settings.
- **Budgets and non-blocking frame:** command budgets, entity/byte/operation limits, list caps, GPU memory/upload budgets, and bounded workers are part of the contracts. No disk/decode/`join`/`wait`/over-budget upload on the main frame. Evidence: [PERFORMANCE_TELEMETRY.md](PERFORMANCE_TELEMETRY.md), [Optimization_USECASES.md](Optimization_USECASES.md), performance skills.
- **Evidence policy:** mutation receipts are not visual or gameplay proof. Gameplay needs runtime state + input tape + report/frames; visual claims need real captures; performance claims need measured frame-path data on the same project/quality/target. Prepared paths must be labeled prepared.

---

## Appendix A. Crate module inventory

Top-level source entries directly under `crates/<crate>/src` (folders end in `/`).
This is the quick index for finding the owning module without scanning the tree.

- **raf_agb:** backends/, backends.rs, capabilities.rs, device/, device.rs, fixtures.rs, frame_graph.rs, frame_scheduler.rs, handles.rs, lib.rs, memory_ledger.rs, probe/, product/, product.rs, resource_registry.rs, shaders/, workload.rs
- **raf_agent_cursors:** main.rs, model.rs, platform_stub.rs, platform_windows.rs, render.rs, scene.rs
- **raf_ai:** agent_history.rs, agent_runtime/, agent_runtime.rs, asset_gen.rs, chat.rs, chat_media.rs, chatgpt_auth.rs, chatgpt_responses.rs, curated_models.rs, director.rs, image_worker.rs, lib.rs, mesh_provider.rs, model_capabilities.rs, model_generation.rs, openai_client.rs, provider.rs, provider_catalog.rs, puerto.rs, tool_registry.rs, vision_bridge.rs
- **raf_assets:** animation_asset.rs, animation_import.rs, asset_paths.rs, audio_asset.rs, authoring_catalog.rs, billboard_asset/, billboard_asset.rs, browser.rs, image_asset.rs, importer.rs, ingress.rs, item_document.rs, lib.rs, lighting/, material_catalog.rs, material_document/, material_document.rs, mind_asset.rs, model_asset/, model_asset.rs, model_export.rs, motion_asset.rs, prefabs/, primitive_manifest.rs, primitives.rs, recommendation/, recommendation.rs, skeletal_model/, skeletal_model.rs, terrain/
- **raf_cli:** attached.rs, cli/, discovery.rs, main.rs
- **raf_core:** agent_context/, agent_context.rs, agent_contract.rs, agent_task.rs, ai.rs, capabilities.rs, collab.rs, command.rs, command_budget.rs, command_protocol.rs, config/, config.rs, ecs/, environment/, environment.rs, event.rs, hardware.rs, hot_reload.rs, i18n.rs, input.rs, ipc.rs, lib.rs, mind/, motion/, performance.rs, project/, project.rs, project_store.rs, runtime_config.rs, save_system.rs, scene/, session.rs, terrain/, transaction.rs, units.rs, world_state.rs
- **raf_editor:** agent_artifacts.rs, agent_asset_tools/, agent_asset_tools.rs, agent_context.rs, agent_executor/, agent_executor.rs, agent_map_capture.rs, agent_media/, agent_media.rs, agent_preview.rs, agent_preview_tests.rs, agent_project_store.rs, agent_scene_capture.rs, agent_service.rs, agent_workspace_layout.rs, agent_workspace_surface/, agent_workspace_surface.rs, agent_workspace_surface_host.rs, application_bar_host.rs, application_bar_surface.rs, application_menu.rs, asset_previews.rs, attach_status.rs, attached.rs, authoring_placement.rs, billboard_assets.rs, building_mode.rs, color_math.rs, commands/, console.rs, editor_command_registry.rs, editor_layout.rs, editor_shortcuts.rs, editor_viewport_app.rs, editor_workspace.rs, electronics_action.rs, electronics_analysis.rs, electronics_assets.rs, electronics_command_adapter.rs, electronics_component_authoring.rs, electronics_controller/, electronics_controller.rs, electronics_controller_footprints.rs, electronics_controller_interaction/, electronics_controller_interaction.rs, electronics_document.rs, electronics_history.rs, electronics_lab.rs, electronics_lab_field.rs, electronics_lab_simulation_surface.rs, electronics_lab_surface.rs, electronics_manufacturing.rs, electronics_minimap.rs, electronics_pcb_authoring.rs, electronics_workspace_qa.rs, folder_picker.rs, game_runtime.rs, hierarchy_state_store.rs, lib.rs, lighting_bake_authoring.rs, lighting_bake_job.rs, lighting_bake_panel.rs, native_accessibility/, native_agents.rs, native_application/, native_application.rs, native_attached_executor/, native_attached_executor.rs, native_behavior_authoring.rs, native_billboard_ui.rs, native_editor_commands.rs, native_editor_runtime.rs, native_electronics.rs, native_game_runtime.rs, native_input.rs, native_project_controller.rs, native_runtime_log.rs, native_session_switch.rs, native_studio.rs, native_surface.rs, native_workbench/, native_workbench.rs, native_workbench_electronics.rs, native_workbench_electronics_layout.rs, native_workbench_footprints.rs, native_workbench_helpers.rs, native_workbench_hierarchy.rs, native_workbench_inline_palette/, native_workbench_input/, native_workbench_input.rs, native_workbench_interfaces.rs, native_workbench_lighting.rs, native_workbench_numeric.rs, native_workbench_performance.rs, native_workbench_regions.rs, native_workbench_settings.rs, native_workbench_surface.rs, native_workbench_terrain.rs, navigation.rs, navigation_job.rs, navigation_panel.rs, nodes_history.rs, panels/, particle_assets.rs, pcb_document.rs, performance_pressure.rs, performance_telemetry.rs, project_catalog.rs, project_settings_surface/, project_settings_surface.rs, runtime_project_settings.rs, scene_history.rs, schematic_document.rs, script_relationships.rs, script_support.rs, settings_surface/, settings_surface.rs, studio_surface/, studio_surface.rs, terrain_authoring.rs, terrain_job/, terrain_job.rs, terrain_panel.rs, terrain_region.rs, terrain_workspace/, terrain_workspace.rs, theme.rs, ui_atoms.rs, ui_document_store.rs
- **raf_electronics:** cad_footprint_graphics.rs, cad_interaction.rs, cad_pcb_bodies.rs, cad_scene.rs, circuit_generator.rs, component.rs, drc.rs, export.rs, extensions.rs, fingerprint.rs, lib.rs, library.rs, netlist.rs, pcb/, schematic.rs, simulation.rs, storage.rs, symbol.rs
- **raf_hardware:** actuator.rs, board.rs, lib.rs, ml.rs, robot.rs, sensor.rs, serial_session.rs, simulated.rs
- **raf_navigation:** bake.rs, config.rs, crowd.rs, debug.rs, error.rs, flow.rs, funnel.rs, hpa.rs, lib.rs, math.rs, mesh.rs, navmesh.rs, obstacles.rs, offmesh.rs, path.rs, persist.rs, request.rs, steering.rs, streaming.rs, traffic.rs
- **raf_net:** bin/, codec.rs, frame.rs, input.rs, latency.rs, lib.rs, messages.rs, protocol.rs, session.rs, video.rs, webrtc/
- **raf_nodes:** behavior_nodes.rs, catalog.rs, compiler.rs, entity_nodes.rs, environment_nodes.rs, executor.rs, flow_nodes.rs, graph.rs, hardware_nodes.rs, input_nodes.rs, lib.rs, math_nodes.rs, node.rs, physics_nodes.rs, runtime_compiler.rs, scene_nodes.rs, service_nodes.rs
- **raf_particles:** asset.rs, lib.rs, sim.rs
- **raf_player:** application.rs, audio.rs, bin/, game_ui.rs, graphics.rs, headless.rs, lib.rs, loading.rs, observation.rs, physics_debug.rs, runtime_log.rs, session/, session.rs, stream_host.rs, surface.rs, terrain_frame.rs
- **raf_render:** abstraction.rs, ApiGraphicBasic/, backend.rs, baked_lighting.rs, bounded_cache.rs, bridge/, camera.rs, cluster_lighting.rs, complements/, depth_sort.rs, editable.rs, engine_time.rs, entity_lights_frame.rs, environment_frame.rs, geometry/, gizmo.rs, gizmo_visual.rs, gpu_deform.rs, lib.rs, lighting.rs, local_shadow_frame.rs, lod.rs, material.rs, math/, mesh.rs, model_mesh_cache.rs, optimized_filter.rs, optimized_lighting.rs, optimized_qa.rs, particles.rs, picking.rs, picking_id_buffer.rs, pipeline.rs, post_process.rs, projection.rs, render_config.rs, render_pipeline/, scene_data.rs, scene_renderer/, scene_renderer.rs, scene_visibility.rs, shadow_frame.rs, sky_stars.rs, software_raster.rs, spatial.rs, terrain/, texture.rs, uv_mapping.rs, world_stream.rs
- **raf_runtime:** animation/, animation.rs, input.rs, lib.rs, manifest.rs, mind/, motion/, navigation.rs, navigation_asset.rs, physics.rs, physics_character.rs, physics_constraints.rs, physics_contacts.rs, physics_dynamics.rs, physics_joints.rs, physics_project_test.rs, physics_response.rs, physics_shapes.rs, physics_spatial.rs, physics_tests.rs, session_loader.rs, storage.rs, terrain/, validation.rs, wind.rs, wire.rs, world/, world.rs
- **raf_script:** api_catalog.rs, backends/, behavior_api.rs, camera_api.rs, character_api.rs, environment_api.rs, errors.rs, host/, host_api.rs, ik_api.rs, inventory_api.rs, joint_api.rs, lib.rs, lifetime.rs, material_api.rs, mind_api.rs, motion_api.rs, navigation_api.rs, node_handle.rs, physics_api.rs, prelude.rs, quality_api.rs, query_api.rs, reference_analysis.rs, references.rs, runtime/, runtime.rs, services.rs, terrain_api.rs, ui_api.rs, value.rs, vehicle_api.rs, view.rs, viewport_api.rs
- **raf_ui:** action_bar.rs, authoring.rs, automation.rs, components/, components.rs, composition.rs, controls.rs, docking.rs, document.rs, editing.rs, environment.rs, events.rs, focus.rs, game_ui.rs, geometry.rs, hit_test.rs, icon_catalog.rs, icons.rs, interaction/, interaction.rs, layout.rs, lib.rs, menu.rs, motion.rs, node.rs, numeric.rs, overlap.rs, overlays.rs, performance.rs, prompt.rs, state.rs, style.rs, table.rs, text.rs, visual.rs, window.rs
- **raf_web:** app.rs, diagnostics.rs, lib.rs, scene.rs
- **editor:** `editor/src/main.rs`, `editor/build.rs` (binary entry point; composes `raf_editor` and sibling crates).

Detailed subdirectories used most often:

- `raf_render/src/ApiGraphicBasic/`: asset_ingress.rs, cad_board_surface.rs, cad_surface/, cad_surface.rs, cad_surface_host.rs, canvas_presenter/, canvas_presenter.rs, command_list.rs, device/, device.rs, editor_compositor/, editor_compositor.rs, grid.rs, line_projection.rs, mesh.rs, mesh_material.rs, mod.rs, pipeline.rs, product_composition/, product_composition.rs, recipes.rs, ui_surface/
- `raf_render/src/ApiGraphicBasic/ui_surface/`: application_menu.rs, authoring_gallery.rs, compilation.rs, cost_observation.rs, cpu_host.rs, cpu_renderer.rs, diagnostics.rs, direct_host.rs, effects.rs, flow_sizing.rs, host_frame_capture.rs, image_layout.rs, image_resource_loader.rs, images.rs, inspection.rs, loading.rs, material_preview.rs, mod.rs, native_input.rs, native_window/, native_window.rs, native_workload/, native_workload.rs, paint_motion.rs, presentation.rs, presentation_lifecycle.rs, product_paint/, product_paint.rs, quality.rs, regional_layout.rs, regional_paint.rs, render.rs, text_atlas.rs
- `raf_agb/src/backends/`: dx12/, dx12.rs, metal/, metal.rs, native.rs, recorder.rs, resolve.rs, shaders.rs, vulkan/, vulkan.rs, webgpu.rs
- `raf_agb/src/product/`: baked.rs, contract.rs, coverage.rs, encode/, encode.rs, paint_style.rs, paint_updates.rs, startup.rs, tests.rs, tests_rafui_paint.rs
- `raf_editor/src/panels/`: agent_surface/, agent_surface.rs, ai_chat.rs, ai_model_options.rs, assets_surface/, assets_surface.rs, assets_surface_host.rs, console_surface.rs, editor_bottom_dock_host.rs, editor_bottom_dock_styles.rs, editor_bottom_dock_surface.rs, editor_panel_splitter_surface.rs, editor_status_surface.rs, electronics_*_surface.rs, electronics_toolbar_surface/, gpu_canvas.rs, hierarchy_*.rs, hierarchy_surface/, hub_surface_host.rs, inspector_behavior_surface.rs, inspector_surface/, inspector_surface.rs, inspector_surface_host.rs, interface_*_surface*.rs, lighting_bake_section.rs, lighting_surface/, loading_surface.rs, navigation_surface.rs, new_project_surface.rs, nodes_canvas.rs, nodes_catalog.rs, nodes_surface/, nodes_surface.rs, nodes_surface_host.rs, particle_*_surface*.rs, pcb_*_surface.rs, pcb_view/, primitive_create.rs, project_settings_surface_host.rs, project_surface.rs, raf_ui_surface_bridge.rs, raf_ui_tooltip.rs, runtime_notice_surface.rs, schematic_view/, search_surface*.rs, settings_surface_host.rs, terrain_overlay/, terrain_overlay.rs, terrain_surface/, terrain_surface.rs, ui_performance_surface.rs, vehicle_gizmos.rs, viewport*.rs, world_navigator_surface.rs
- `raf_editor/src/commands/`: assets.rs, behavior.rs, catalog.rs, electronics.rs, game/, game.rs, gateway.rs, lighting.rs, lighting_bake.rs, mod.rs, output.rs, parser.rs, script.rs, sessions.rs, terrain/, terrain.rs, ui.rs, workspace.rs
- `raf_editor/src/native_workbench/`: animations/, animations.rs, layout.rs, metrics.rs, starter_panel/, starter_panel.rs, status.rs, sync.rs, tests.rs, toolbar.rs
- `raf_editor/src/agent_executor/`: capture.rs, evidence.rs, execution.rs, image.rs, intent.rs, modeling.rs, performance.rs, runtime_jobs.rs, schemas.rs, scripting.rs, tests.rs, tool_pack.rs, world_build.rs
- `raf_player/src/`: application.rs, audio.rs, bin/, game_ui.rs, graphics.rs, headless.rs, lib.rs, loading.rs, observation.rs, physics_debug.rs, runtime_log.rs, session/, session.rs, stream_host.rs, surface.rs, terrain_frame.rs
- `raf_runtime/src/world/`, `raf_runtime/src/terrain/`, `raf_runtime/src/animation/`, `raf_runtime/src/mind/`, `raf_runtime/src/motion/`: domain submodules behind `world.rs`, `terrain`, `animation`, `mind`, `motion`.
- `raf_script/src/host/`: audio_ops.rs, input_ops.rs, interop_ops.rs, mod.rs, property_ops.rs, scene_ops.rs, time_ops.rs, transform_ops.rs
- `raf_script/src/backends/`: mod.rs, node_backend.rs, rhai_backend.rs, rhai_behavior_api.rs, rhai_billboard_api.rs, rhai_environment_api.rs, rhai_inventory_api.rs, rhai_joint_api.rs, rhai_material_api.rs, rhai_mind_api.rs, rhai_motion_api.rs, rhai_navigation_api.rs, rhai_particle_api.rs, rhai_physics_api.rs, rhai_quality_api.rs, rhai_scene_api.rs, rhai_services_api.rs, rhai_ui_api.rs, rhai_vehicle_api.rs, wasm_backend.rs, wasm_contract.rs, wasm_host.rs
- `raf_electronics/src/pcb/`: assembly.rs, builtin_footprints.rs, drc.rs, footprint.rs, footprint_asset/, footprint_asset.rs, geometry.rs, layout.rs, manufacturing.rs, mod.rs, rules.rs
- `raf_assets/src/terrain/`: disk.rs, edit.rs, io.rs, manifest.rs, mod.rs, page.rs, preview.rs, regions.rs, stream.rs, surface_palette.rs, template.rs, tests.rs, textures/
- `raf_render/src/terrain/`: chunk_mesh.rs, frame.rs, mod.rs, slots.rs, tests.rs
- `raf_render/src/scene_renderer/`: billboard.rs, face_materials.rs, hlod.rs, skinning.rs
- `raf_render/src/bridge/`: camera_helpers.rs, editor_camera.rs, gizmo_renderer.rs, input_handler.rs, mod.rs, picking_policy.rs, render_runtime.rs, transform_controller.rs, viewport_bridge.rs, viewport_input.rs

This appendix lists top-level owners. Use the module files themselves and the
canonical domain docs for behavior; do not create a second parallel module index.