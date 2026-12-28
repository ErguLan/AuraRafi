# AuraRafi Documentation

This directory is the documentation map for AuraRafi. The repository root
`README.md` is the project landing page; this file is the entry point for
contributors and AI agents who need to find the current contract without reading
superseded notes.

## Reading order

1. [Agent.md](../Agent.md) — deep programming and architecture contract, task
   routing, and mandatory repository rules.
2. [AGENTS.md](../AGENTS.md) — short, standard entry point that points to
   `Agent.md` and the area contracts.
3. [.ai/instructions.md](../.ai/instructions.md) — coding, localization, modular
   design, and verification rules.
4. [ARCHITECTURE.md](ARCHITECTURE.md) — current high-level architecture: crates,
   ownership laws, data flows, and reading routes.
5. [ARCHITECTURE_MAP.md](ARCHITECTURE_MAP.md) — detailed file and module
   connection atlas: source tables, diagrams, invariants, and evidence status
   for every subsystem.
6. The domain contract that matches the task (see the tables below).

`Agent.md` is the full contract. `AGENTS.md` is the concise entry summary; it
does not replace `Agent.md`. `.ai/CLAUDE.md` is a deprecated compatibility
pointer kept only for tooling that still looks for that filename.

## Agent and AI entry points

| File | Role |
| :--- | :--- |
| [Agent.md](../Agent.md) | Deep contract, task routing matrix, engineering mandates, visual governance. |
| [AGENTS.md](../AGENTS.md) | Standard agent entry point and invariants summary. |
| [.ai/instructions.md](../.ai/instructions.md) | Coding, i18n, modularity, command, and verification rules. |
| [.ai/SYSTEM_TRUTH.md](../.ai/SYSTEM_TRUTH.md) | Current ownership truth and reading guardrails. |
| [.ai/APIGRAPHICBASIC.md](../.ai/APIGRAPHICBASIC.md) | Binding graphics ownership and backend-evolution rule. |
| [.ai/STUDIO_GRADE_UI.md](../.ai/STUDIO_GRADE_UI.md) | Product-wide visual defaults and UI quality bar. |
| [.ai/CREATIVE_DESIGN_AUTHORSHIP.md](../.ai/CREATIVE_DESIGN_AUTHORSHIP.md) | Creative instrument craftsmanship guidance. |
| [.ai/roles/cto_lead.md](../.ai/roles/cto_lead.md) | Systems/core persona guidance. |
| [.ai/roles/render_math.md](../.ai/roles/render_math.md) | Render math persona guidance. |
| [.ai/roles/electronics.md](../.ai/roles/electronics.md) | Electronics CAD persona guidance. |
| [.ai/skills/SKILLS.md](../.ai/skills/SKILLS.md) | Human skill catalog and authoring playbooks; `.ai/skills/index.json` is the machine-readable index. |
| [crates/raf_ai/AGENT.md](../crates/raf_ai/AGENT.md) | Native in-engine Agent system prompt. |
| [crates/raf_ai/agent_contract/AGENTS.md](../crates/raf_ai/agent_contract/AGENTS.md) | Embedded native Agent contract loaded by the editor. |

### Loadable skills

Each directory under `.ai/skills/` with a `SKILL.md` is a loadable skill:

- `raf-game-authoring` — inspect, author, and validate game scenes and Rhai.
- `raf-runtime-verify` — prove gameplay with runtime state, input tape, and frames.
- `raf-performance-optimization` — diagnose frame, upload, and retained-packet work.
- `raf-memory-optimization` — diagnose CPU/GPU memory, caches, leaks, and freezes.
- `raf-creative-ui-craftsmanship` — retained RafUI and editor craftsmanship.
- `new-features` — end-to-end feature design and implementation method.

`.agents/skills/raf-creative-ui-craftsmanship/` is an exact mirror of
`.ai/skills/raf-creative-ui-craftsmanship/` kept because the Agent routing and
OpenCode discovery use different roots. Edit both together and verify their
hashes match. The native Agent's own skills live under
`crates/raf_ai/agent_contract/skills/` and are embedded in the editor/CLI.

## Architecture and engineering

| File | What it answers |
| :--- | :--- |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Current crates, ownership boundaries, main flows, and reading routes. |
| [ARCHITECTURE_MAP.md](ARCHITECTURE_MAP.md) | File-by-file connections, diagrams, invariants, and status/evidence per subsystem. |
| [ROADMAP.md](ROADMAP.md) | Current stabilization policy, 1.0 visual/performance/product gates, and post-1.0 work. |
| [../CHANGELOG.md](../CHANGELOG.md) | Feature and fix progression by version. |
| [CONTRIBUTING.md](CONTRIBUTING.md) | Contribution workflow, style, tests, and areas for contribution. |
| [GETTING_STARTED.md](GETTING_STARTED.md) | Installation (including Windows GNU/MinGW), first project, editor overview, shortcuts, project files. |
| [LINUX_BUILD.md](LINUX_BUILD.md) | Linux packages, build/test commands, headless smoke, CI mapping. |
| [MODULARIZATION.md](MODULARIZATION.md) | Modularization rule, completed splits, and debt tracking. |
| [translations.md](translations.md) | i18n architecture and how to add translations in EN/ES. |
| [MODDING.md](MODDING.md) | Complements, C++/WASM extension boundaries, and their current prepared status. |
| [AGENTS.md](AGENTS.md) | Per-area rules and required reading for Game, Render, UI, Electronics, Runtime. |

## Rendering, lighting, assets, and performance

| File | What it answers |
| :--- | :--- |
| [RENDERER.md](RENDERER.md) | Active scene viewport renderer, modules, materials, terrain, billboards, transparency, picking, gizmos. |
| [LIGHTING.md](LIGHTING.md) | Environment, Sun/sky/ambient, entity point/spot lights, shadows, optimized/baked modes, verification boundaries. |
| [APIGRAPHICBASIC.md](APIGRAPHICBASIC.md) | Public graphics contract, surface lifecycle, asset ingress, budgets, backend evolution. |
| [AGB_MIGRATION.md](AGB_MIGRATION.md) | Product cut to ApiGraphicBasic/AGB, coverage matrix, native probe evidence, remaining limits. |
| [FRAME_GRAPH.md](FRAME_GRAPH.md) | Prepared backend-neutral frame graph contract (not yet wired into the active single-pass path). |
| [GRAPHICS_QUALITY.md](GRAPHICS_QUALITY.md) | User-facing graphics quality presets and cost/budget behavior. |
| [BILLBOARD_SYSTEM.md](BILLBOARD_SYSTEM.md) | `.rafbillboard` assets, scene component, rendering, catalog/placement, commands, Inspector, Rhai, limits. |
| [PERFORMANCE_TELEMETRY.md](PERFORMANCE_TELEMETRY.md) | Live windows, benchmarks, report format, comparison rules, diagnostics, CLI/MCP examples. |
| [Optimization_USECASES.md](Optimization_USECASES.md) | Optimization use cases, campaign items, non-regression rules, and minimum tests. |
| [ASSEMBLIES.md](ASSEMBLIES.md) | Linked assemblies: instance identity, commands, validation, slots, non-goals. |
| [MESH_EDITING.md](MESH_EDITING.md) | Tab mesh editor workflow, keys, commands, persistence, undo, limitations. |
| [MODEL_AUTHORING.md](MODEL_AUTHORING.md) | Mesh recipes, surface editing, asset reuse, optional external studio, evidence. |

## Editor and UI

| File | What it answers |
| :--- | :--- |
| [RAF_UI.md](RAF_UI.md) | RafUI technical contract, layers, source map, layout, controls, hosts, accessibility, motion. |
| [EDITOR_RAFUI.md](EDITOR_RAFUI.md) | Editor workbench composition, ownership limits, Game/Electronics layout, focus, performance. |
| [RAF_UI_AUTHORING.md](RAF_UI_AUTHORING.md) | Practical Rust guide for authoring RafUI surfaces and hosts. |
| [GAME_UI.md](GAME_UI.md) | Game interface authoring, presentations, game-only scripting, Agent/CLI/MCP boundaries. |
| [GAME_STARTER.md](GAME_STARTER.md) | Game starter scene, controls, profiles, interaction contract, verification. |
| [RAFMIND.md](RAFMIND.md) | RafMind data model, asset loader, runtime tick/perception/actions/social, templates. |
| [RAFMOTION.md](RAFMOTION.md) | RafMotion layers, timeline, procedural profiles, runtime, UI motion, wiring and verification. |

## Gameplay, scripting, and runtime

| File | What it answers |
| :--- | :--- |
| [COMMANDS.md](COMMANDS.md) | Manual slash/console command catalog and contract. |
| [TERRAIN.md](TERRAIN.md) | Terrain authoring, recipes, bounded/Endless worlds, terrain commands, diagnostics, Agent/CLI/MCP/Rhai exposure, budgets. |
| [SCRIPTING_GUIDE.md](SCRIPTING_GUIDE.md) | Authoring guide for Rhai behaviors, ownership, cameras, prefabs, runtime materials, RafMind/RafMotion. |
| [SCRIPTING_INTERNALS.md](SCRIPTING_INTERNALS.md) | Contributor code map: execution path, source map, ownership, lifecycle, reload, prefabs, WASM seams. |
| [RHAI_API.md](RHAI_API.md) | Rhai API reference: navigation, crowd, inventory, IK, UI, environment, billboards, materials, mind, motion, sessions. |
| [NODES_SYSTEM.md](NODES_SYSTEM.md) | Visual Nodes ownership, interaction, scope boundary, extension rules. |
| [BEHAVIOR_RUNTIME.md](BEHAVIOR_RUNTIME.md) | Composable behaviors, scheduling, structured events, relationships, remaining expansion. |
| [RUNTIME_SERVICES.md](RUNTIME_SERVICES.md) | Input, physics queries, progress storage, world transitions, compiled-language boundary. |
| [LOCAL_RUNTIME.md](LOCAL_RUNTIME.md) | Local runtime shell, Play/Pause/Step/Stop, headless capture, acceptance gates and limits. |
| [PHYSICS_RUNTIME.md](PHYSICS_RUNTIME.md) | Physics API/units, events, modes, character controllers, joints, vehicle, terrain collision, overlays. |
| [CAMERA_RUNTIME.md](CAMERA_RUNTIME.md) | Camera and Nodes runtime ownership, editor camera/Play background, scripting API, Nodes in Play. |
| [AUDIO.md](AUDIO.md) | Audio System v1 runtime contract, authoring, scripting, Agent, not implemented. |

## AI Agent, CLI, and MCP

| File | What it answers |
| :--- | :--- |
| [AI_SYSTEM.md](AI_SYSTEM.md) | Native Agent architecture, key files, panel/runtime flow, tools, providers, image worker. |
| [AGENT_CLI_MCP_EXPANSION.md](AGENT_CLI_MCP_EXPANSION.md) | Shared command kernel, attached mode, toolpacks, transactions, implementation direction. |
| [CLI_MCP_QUICKSTART.md](CLI_MCP_QUICKSTART.md) | Building and using `raf` CLI, attached editor, scripts, MCP client setup, safety rules. |
| [AGENT_SETUP.md](AGENT_SETUP.md) | Activating and using the in-editor Agent panel. |
| [AGENT_WORKSPACE.md](AGENT_WORKSPACE.md) | Native workspace presentation, history, preview, residency, saving, laboratory, boundaries. |
| [AGENT_IMAGE_TOOLS.md](AGENT_IMAGE_TOOLS.md) | Automatic vision/capture evidence, image routes, optional external studio. |
| [AGENT_CONCURRENCY.md](AGENT_CONCURRENCY.md) | Multi-agent leases, resource stamps, journal, CLI/MCP commands, conflict responses. |
| [AGENT_CURSORS.md](AGENT_CURSORS.md) | Cursor feed files, overlay heartbeat, Windows behavior, disabling and limits. |

## Electronics

| File | What it answers |
| :--- | :--- |
| [ELECTRONICS.md](ELECTRONICS.md) | Consolidated Electronics architecture: schematic, PCB, library/footprints, DRC/ERC, simulation, export, reliability, UX, extensions, evidence and limits. |
| [ELECTRONICS_LAB.md](ELECTRONICS_LAB.md) | Electronics laboratory: DC analysis, serial protocol v1, devices, captures, OTA preparation, board profiles and simulated transport. |

## Networking, web, streaming, and hardware

| File | What it answers |
| :--- | :--- |
| [WASM.md](WASM.md) | WebAssembly target, build/run, JavaScript API, limits, promotion criteria. |
| [WEBRTC.md](WEBRTC.md) | WebRTC control plane, SDP/ICE contracts, signaling, state machine, remaining media work. |
| [CLOUD_STREAMING.md](CLOUD_STREAMING.md) | Headless streaming host, protocol, backpressure, security boundary, container, known gaps. |
| [../crates/raf_navigation/README.md](../crates/raf_navigation/README.md) | Navigation crate overview and usage. |
| [../assets/particles/README.md](../assets/particles/README.md) | Particle assets documentation. |

## Documentation creation policy

Documentation is updated, not multiplied.

- **Default:** update the canonical document that already owns the subject
  (use the tables above and [ARCHITECTURE_MAP.md](ARCHITECTURE_MAP.md) to find
  it). Do not create a new `.md` for routine tasks, bug fixes, findings,
  plans, status logs, progress reports, postmortems, meeting notes, or scratch
  explanations.
- **Not allowed in tracked docs:** `TEMP*`, `*_STATUS`, dated progress logs,
  per-task summaries, per-agent handoffs, duplicate architecture/README files,
  or notes with no current owner. Use `CHANGELOG.md` and git history for
  history; keep transient evidence in ignored artifact locations or task
  output.
- **A new `.md` is justified only when all are true:** it is a durable
  contract/reference/guide for a distinct subject not covered elsewhere; it
  cannot be merged into an existing canonical doc without mixing ownership; it
  has a clear owner/domain and will stay current; it does not duplicate an
  existing doc; and it is registered in this file (with links from the relevant
  canonical doc/map) in the same change.
- **Prefer a section over a new file.** If the content fits as one section of
  an existing canonical document, merge it there.
- **When replacing a document:** move unique current content into the canonical
  target, delete the old file (or keep only a minimal pointer where an external
  reference requires it), update inbound links, and verify there are no broken
  links or stale references. Never leave two parallel sources of truth.
- **Feature work:** follow `.ai/skills/new-features/SKILL.md`. Documentation is
  part of the feature slice, but it belongs in the canonical feature/domain
  document, not in a new file per change.

## Historical material

The working tree keeps only small archive pointers:

- [archive/README.md](archive/README.md)
- [../.ai/archive/README.md](../.ai/archive/README.md)
- [../.ulpi/design/archive/README.md](../.ulpi/design/archive/README.md)

Archived migrations, retired design proposals, and old status logs were removed
from the working tree during the documentation cleanup; recover them from git
history if historical comparison is needed. They are not implementation
authority. `CHANGELOG.md` preserves the released history.
