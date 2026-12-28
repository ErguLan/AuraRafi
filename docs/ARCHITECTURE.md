# AuraRafi Architecture

This is the high-level, current architecture of AuraRafi. It describes the
workspace, ownership boundaries, and main data flows. For the detailed
file-to-file connection atlas, diagrams, invariants, and evidence status, read
[ARCHITECTURE_MAP.md](ARCHITECTURE_MAP.md). For the documentation catalog, read
[README.md](README.md).

AuraRafi is a desktop engine and editor for games and electronic hardware
design. It is a Cargo workspace with **19 crates** plus the `editor` binary.
Engine systems are deliberately layered: domain data and commands live in
`raf_core`; graphics execution is private under `ApiGraphicBasic`/`raf_agb`;
the editor is a native host over retained RafUI surfaces; the runtime is an
isolated fixed-tick simulation; and the native Agent, CLI, and MCP adapters
share one command kernel.

## Workspace crates

| Crate | Responsibility | Main entry points |
| :--- | :--- | :--- |
| `raf_core` | Foundation: scene graph and ECS, commands/transactions, project/sessions, settings, i18n, environment, terrain data, mind/motion data, agent contract/context, collaboration, IPC, performance types. | `src/scene/`, `src/command.rs`, `src/project.rs`, `src/session.rs`, `src/environment.rs`, `src/config.rs`, `src/i18n.rs` |
| `raf_assets` | Project asset formats and lifecycle: catalog/browser, ingress/importer, terrain pages/streamer, models/skeletal imports, billboard/material documents, animation/audio/mind/motion assets, primitive manifests, previews. | `src/browser.rs`, `src/importer.rs`, `src/ingress.rs`, `src/billboard_asset.rs`, `src/terrain/`, `src/model_asset.rs`, `src/material_document.rs` |
| `raf_render` | Shared rendering orchestration and public `ApiGraphicBasic` surface: scene renderer, materials, lighting frames, terrain chunk frames, picking, gizmos, CPU recovery, RafUI/CAD composition. | `src/scene_renderer.rs`, `src/ApiGraphicBasic/`, `src/terrain/`, `src/material.rs`, `src/bridge/render_runtime.rs` |
| `raf_agb` | Private graphics execution behind `ApiGraphicBasic`: product packets/devices, native Vulkan/DX12/Metal/WebGPU executors, recorder, frame graph, resource registry, memory ledger, shaders. | `src/product.rs`, `src/backends/native.rs`, `src/backends/`, `src/frame_graph.rs`, `src/device.rs` |
| `raf_ui` | Retained UI model: serializable nodes/documents/controls, layout/style/text, interaction/focus/actions, overlays, docking, components, motion, game UI, menus. | `src/document.rs`, `src/node.rs`, `src/layout.rs`, `src/interaction.rs`, `src/game_ui.rs`, `src/motion.rs` |
| `raf_editor` | Native Winit editor: window/workbench, RafUI surfaces and hosts, Inspector/Hierarchy/Assets, command gateway, Agent executor/context, terrain workspace, lighting bake, electronics controller and native CAD, settings/studio. | `src/native_application/`, `src/native_workbench/`, `src/panels/`, `src/commands/`, `src/agent_executor/`, `src/electronics_controller/` |
| `raf_electronics` | Schematic/PCB domain: components, library, schematic, netlist, DRC/ERC, DC simulation, PCB layout/footprints/geometry/manufacturing, circuit generator, extensions, CAD scene. | `src/schematic.rs`, `src/netlist.rs`, `src/drc.rs`, `src/simulation.rs`, `src/pcb/`, `src/cad_scene.rs` |
| `raf_nodes` | Visual scripting: stable node catalog, typed pins/graph, validation compiler, graph-to-Rhai runtime compiler, domain node families. | `src/catalog.rs`, `src/graph.rs`, `src/compiler.rs`, `src/runtime_compiler.rs`, `src/*_nodes.rs` |
| `raf_script` | Rhai host and shared Host API: runtime attachment/state, lifecycle scheduling, behavior/camera/physics/navigation/UI/mind/motion/service APIs, reference analysis, prepared WASM seams. | `src/runtime.rs`, `src/host_api.rs`, `src/node_handle.rs`, `src/backends/rhai_backend.rs`, `src/backends/wasm_contract.rs` |
| `raf_runtime` | Isolated fixed-tick simulation: world/state, physics, navigation, animation, terrain collision, audio/input plumbing, mind/motion, session loading/storage, validation, wire/diagnostics. | `src/world.rs`, `src/physics.rs`, `src/navigation.rs`, `src/animation.rs`, `src/terrain/`, `src/mind/`, `src/motion/` |
| `raf_player` | Standalone runtime host: windowed Play, headless capture, streaming host, game UI presentation, loading, observation, audio, terrain frame. | `src/application.rs`, `src/headless.rs`, `src/stream_host.rs`, `src/graphics.rs`, `src/game_ui.rs` |
| `raf_ai` | Provider-agnostic AI runtime: agent session state machine, history, OpenAI-compatible transport, provider catalogs/auth, tool registry, model capabilities, media, director, asset/model generation. | `src/agent_runtime.rs`, `src/openai_client.rs`, `src/agent_history.rs`, `src/provider_catalog.rs`, `src/tool_registry.rs` |
| `raf_cli` | External CLI and MCP adapter: args/commands, attached editor client, live command routing, MCP tools/resources, integration contract. | `src/main.rs`, `src/attached.rs`, `src/cli/mcp.rs`, `src/cli/attach.rs` |
| `raf_agent_cursors` | Cursor feed/overlay helper for multi-agent visibility on Windows and stub platforms. | `src/model.rs`, `src/platform_windows.rs`, `src/render.rs` |
| `raf_particles` | Particle assets and deterministic particle simulation. | `src/asset.rs`, `src/sim.rs` |
| `raf_navigation` | Navigation: bake, navmesh/HPA/flow/funnel, crowd, steering, streaming, persistence, debug. | `src/bake.rs`, `src/crowd.rs`, `src/path.rs`, `src/navmesh.rs` |
| `raf_hardware` | Hardware/IoT models: boards, serial sessions, sensors, actuators, robots, ML-facing models, simulated transport. | `src/board.rs`, `src/serial_session.rs`, `src/simulated.rs` |
| `raf_net` | Self-made cloud streaming transport: protocol/framing/codec, input, latency, video, WebRTC control plane, sessions, probe binaries. | `src/protocol.rs`, `src/frame.rs`, `src/session.rs`, `src/webrtc/` |
| `raf_web` | Browser host for the renderer core: WebGPU canvas app, scene, diagnostics. | `src/app.rs`, `src/scene.rs` |
| `editor` (binary) | Native application entry point that composes `raf_editor` with the runtime, renderer, AI, electronics, net, and player crates. | `editor/src/main.rs` |

## Crate dependencies

Dependencies are intentionally directional. `raf_core` is the base; domain crates
depend on it; `raf_render` composes the graphics contract over `raf_agb`; the
editor composes the domains. No crate above `raf_agb`/native backends imports a
backend API type.

```mermaid
flowchart TD
  Core["raf_core"]
  Assets["raf_assets"] --> Core
  Electronics["raf_electronics"] --> Core
  Nodes["raf_nodes"] --> Core
  Ai["raf_ai"] --> Core
  Net["raf_net"] --> Core
  Ui["raf_ui"]
  Agb["raf_agb"]
  Particles["raf_particles"]
  Nav["raf_navigation"]
  Hardware["raf_hardware"]
  Cursors["raf_agent_cursors"]
  Script["raf_script"] --> Core
  Script --> Assets
  Script --> Nav
  Script --> Nodes
  Script --> Ui
  Render["raf_render"] --> Agb
  Render --> Core
  Render --> Assets
  Render --> Electronics
  Render --> Particles
  Render --> Ui
  Runtime["raf_runtime"] --> Core
  Runtime --> Assets
  Runtime --> Nav
  Runtime --> Nodes
  Runtime --> Script
  Runtime --> Ui
  Player["raf_player"] --> Core
  Player --> Net
  Player --> Render
  Player --> Runtime
  Player --> Script
  Player --> Ui
  Web["raf_web"] --> Agb
  Web --> Core
  Web --> Render
  Cli["raf_cli"] --> Core
  Cli --> Assets
  Cli --> Electronics
  Editor["raf_editor"] --> Core
  Editor --> Assets
  Editor --> Render
  Editor --> Runtime
  Editor --> Script
  Editor --> Ui
  Editor --> Ai
  Editor --> Electronics
  Editor --> Hardware
  Editor --> Nav
  Editor --> Nodes
  Editor --> Particles
  Editor --> Player
  Binary["editor binary"] --> Editor
  Binary --> Ai
  Binary --> Assets
  Binary --> Core
  Binary --> Electronics
  Binary --> Net
  Binary --> Player
  Binary --> Render
```

## Ownership laws

These boundaries are architecture, not style preferences. Breaking one creates a
second source of truth or a second presentation path.

- **Graphics: `ApiGraphicBasic` is the single public owner.** The active
  native executors are Vulkan, DX12, Metal, and WebGPU under `raf_agb`. CPU
  software recovery remains available. WGPU was retired in 0.11.5; it is not a
  dependency or fallback. Upper layers (scene, RafUI, CAD, player, web) emit
  product commands and never import backend API types. See
  [.ai/APIGRAPHICBASIC.md](../.ai/APIGRAPHICBASIC.md),
  [APIGRAPHICBASIC.md](APIGRAPHICBASIC.md), and
  [AGB_MIGRATION.md](AGB_MIGRATION.md).
- **Retained UI: RafUI owns presentation; hosts own state.** `*_surface.rs`
  documents declare nodes, layout, style, text keys, and typed actions. Hosts
  translate input/state and route typed actions; domain modules and the command
  gateway perform mutations. RafUI is not an HTML runtime, and retained UI is
  not a second scene model. See [RAF_UI.md](RAF_UI.md) and
  [EDITOR_RAFUI.md](EDITOR_RAFUI.md).
- **Mutation and undo: all authored mutations pass through commands.** Scene,
  CAD, and asset edits use `CommandBus`/`CommandGateway` or a transactional
  snapshot with real revision, diff, and undo. The editor, Agent, CLI, and MCP
  use the same command kernel and catalog (`assets/commands/catalog.json`).
- **Runtime is isolated and deterministic.** Manual Play and headless capture
  build an isolated `RuntimeWorld` snapshot, advance at a fixed tick, and never
  write back into the authored document. Rendering and UI are hosts around that
  simulation. See [LOCAL_RUNTIME.md](LOCAL_RUNTIME.md) and
  [SCRIPTING_INTERNALS.md](SCRIPTING_INTERNALS.md).
- **Assets are data-driven project resources.** Formats live in
  `raf_assets` and the project catalog; scene components reference them by
  project-relative identity and keep resolved snapshots when the frame path must
  not read files. See [ARCHITECTURE_MAP.md](ARCHITECTURE_MAP.md) for the asset
  pipeline.
- **Electronics is a separate document domain.** Schematic and PCB documents are
  not game scene nodes. `raf_electronics` owns the model; the editor controller
  owns interaction/history; `ApiGraphicBasic` renders the CAD surface. See
  [ELECTRONICS.md](ELECTRONICS.md) and [ELECTRONICS_LAB.md](ELECTRONICS_LAB.md).
- **The Agent is a co-developer, not the runtime.** The native Agent, CLI, and
  MCP adapters share the command kernel and bounded evidence tools; they do not
  start Play implicitly or get direct access to the simulation loop. See
  [AI_SYSTEM.md](AI_SYSTEM.md), [AGENT_CLI_MCP_EXPANSION.md](AGENT_CLI_MCP_EXPANSION.md),
  and [AGENT_CONCURRENCY.md](AGENT_CONCURRENCY.md).

## Projects, sessions, and persistence

A project has shared root assets/scripts and one or more sessions. The session
registry is `sessions/index.ron`; each session stores its scene, node graph, UI
document, schematic, and PCB under `sessions/<uuid>/`. Older projects still
retain legacy root paths until saved through the session flow. Game UI documents
are RafUI data, not camera children; a camera opts into a document reference only
when camera-space UI is authored. Each game session also persists
`editor_camera.ron` outside `SceneGraph`.

Scene documents use `SceneGraph` (hecs ECS storage plus hierarchy/components),
`nodes.ron` stores the visual graph, and project settings/localization live in
`raf_core`. Electronics projects persist `schematic.ron` and a synchronized
`pcb_layout.ron`. Saves use project-confined storage; electronics pair saves use
atomic temp/rename and pending-save recovery (see [ELECTRONICS.md](ELECTRONICS.md)).
Agent artifacts and history stay under project-confined `.ai/` paths.

## Main flows

### Editor frame

```text
input/events
  -> native Winit host + RafUI surfaces/hosts (raf_editor, raf_ui)
  -> typed actions -> CommandGateway/CommandBus (raf_editor, raf_core)
  -> SceneGraph / CAD / UI documents
  -> RenderRuntime + SceneRenderer + RafUI/CAD compositing (raf_render)
  -> ApiGraphicBasic product packet -> raf_agb ProductDevice
  -> Vulkan / DX12 / Metal / WebGPU or CPU recovery -> present
```

Scene, CAD, and retained UI share one device and one composition contract.
Camera and light state travel as frame uniforms/instances; they do not rewrite
world geometry. See [RENDERER.md](RENDERER.md) and
[ARCHITECTURE_MAP.md](ARCHITECTURE_MAP.md#3-render-and-graphics-contract).

### Play, headless capture, and streaming

```text
authored project + session snapshot
  -> RuntimeWorld (raf_runtime) fixed tick
     -> Rhai/compiled Nodes (raf_script)
     -> physics/navigation/terrain/animation/particles/mind/motion
  -> raf_player presentation (Winit/RafUI/ApiGraphicBasic)
  -> headless RGBA capture + report, or streaming host (raf_net/raf_player)
```

Play never runs Cargo and never mutates the authoring scene. `runtime.state` and
`runtime.capture` are read-only; `runtime.play/pause/step/stop` require explicit
confirmation. See [LOCAL_RUNTIME.md](LOCAL_RUNTIME.md),
[RUNTIME_SERVICES.md](RUNTIME_SERVICES.md), and [CLOUD_STREAMING.md](CLOUD_STREAMING.md).

### Agent, CLI, and MCP

```text
in-editor Agent / raf CLI / MCP client
  -> shared command request + budget/revision/confirmation/idempotency
  -> attached editor endpoint or native executor (raf_editor, raf_cli, raf_core)
  -> CommandGateway -> domain kernel -> diff/verification/undo token
  -> bounded result + captures/reports as evidence
```

Multi-agent concurrency adds identity registration, resource leases, CAS stamps,
and a journal on top of the same kernel. See [AGENT_CONCURRENCY.md](AGENT_CONCURRENCY.md).

### Electronics

```text
RafUI surfaces -> CommandGateway -> NativeElectronicsEditor -> raf_electronics
NativeElectronicsEditor.scene -> ApiGraphicBasic CadSurface -> RenderRuntime
```

Schematic is the electrical source of truth; PCB is a synchronized physical
document that preserves manual placement and traces. DRC/ERC and simulation run
in bounded analysis workers and return structured reports. See
[ELECTRONICS.md](ELECTRONICS.md).

## Where to put new work

| Work | Owning layer |
| :--- | :--- |
| New scene data/component or command contract | `raf_core` (+ command execution in `raf_editor` domain commands) |
| New asset format, import, or validation | `raf_assets` |
| New draw behavior or material contract | `raf_render` / `ApiGraphicBasic`, with backend-neutral data |
| New GPU execution capability | `raf_agb` native backends + CPU recovery contract |
| New editor surface/panel | `raf_editor` focused `*_surface.rs` + host; RafUI document rules |
| New runtime behavior | `raf_runtime` (simulation) and `raf_script` (Host API) |
| New Agent tool or script API | shared command catalog + `raf_editor` executor/`raf_script` wrapper; never a panel-only mutation path |
| New electronics rule/component | `raf_electronics` + controller/command wiring |
| New skill/workflow | `.ai/skills/<id>/SKILL.md` + `.ai/skills/index.json`; mirror policy in [README.md](README.md) |

## Status and evidence

AuraRafi distinguishes **Active**, **Partial**, **Prepared**, and **Retired**
systems. Source presence or an export is not proof that a path is complete or
accepted. The status/evidence matrix in
[ARCHITECTURE_MAP.md](ARCHITECTURE_MAP.md#13-status-and-evidence-matrix) records
the entry points, canonical contract, and verification boundary for each
subsystem. Performance claims require real frame-path measurement; visual
claims require real captures; gameplay claims require runtime evidence. The
current release policy and 1.0 gates live in [ROADMAP.md](ROADMAP.md).

## Documentation maintenance

- Update [ARCHITECTURE_MAP.md](ARCHITECTURE_MAP.md) when files move, split, or
  change ownership; update [README.md](README.md) when a canonical document is
  added or retired.
- Do not create ad-hoc `.md` notes per task, finding, or status; update the
  canonical document instead. New documentation files require the durable,
  non-duplicated criteria in [.ai/instructions.md](../.ai/instructions.md) and
  [README.md](README.md), and must be registered in `README.md` in the same
  change.
- Keep domain documents consistent with code; delete or merge superseded notes
  instead of keeping parallel architecture descriptions.
- `Agent.md` and `crates/raf_ai/AGENT.md` are the deep contracts. Do not rewrite
  them as part of routine documentation cleanup; update references only when
  explicitly authorized.
- No competitor references in code or documentation. Internal documentation and
  code comments are written in English; user-facing UI strings use EN/ES
  localization.
