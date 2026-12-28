# AuraRafi — System Truth

This file is the compact, current ownership truth for AuraRafi. It intentionally
does not keep dated pass logs or a second file map. Historical notes live in git
history; current status/evidence lives in [docs/ARCHITECTURE_MAP.md](../docs/ARCHITECTURE_MAP.md)
and [docs/ROADMAP.md](../docs/ROADMAP.md).

## Reading order and precedence

1. [Agent.md](../Agent.md) — deep contract, task routing, and mandatory rules.
2. [AGENTS.md](../AGENTS.md) — short standard agent entry point.
3. [.ai/instructions.md](instructions.md) — coding, i18n, modularity, and
   verification rules.
4. [docs/README.md](../docs/README.md) — documentation map and canonical
   contracts.
5. [docs/ARCHITECTURE.md](../docs/ARCHITECTURE.md) and
   [docs/ARCHITECTURE_MAP.md](../docs/ARCHITECTURE_MAP.md) — current architecture
   and file/module connection atlas.
6. The task-area contract (RENDERER, LIGHTING, RAF_UI, EDITOR_RAFUI,
   SCRIPTING_INTERNALS, ELECTRONICS, AI_SYSTEM, etc.).

When references conflict: current user instruction > current task-specific
documentation > actual code and behavior > stable repository rules > reasonable
assumption. Resolve obvious low-risk differences and state the assumption.

## Active architecture truths

- **Workspace:** 19 crates plus the `editor` binary: `raf_agb`,
  `raf_agent_cursors`, `raf_ai`, `raf_assets`, `raf_cli`, `raf_core`,
  `raf_editor`, `raf_electronics`, `raf_hardware`, `raf_navigation`, `raf_net`,
  `raf_nodes`, `raf_particles`, `raf_player`, `raf_render`, `raf_runtime`,
  `raf_script`, `raf_ui`, `raf_web`, and `editor`. Dependency directions and
  per-crate modules are mapped in `docs/ARCHITECTURE_MAP.md`.
- **Projects and sessions:** projects keep shared assets/scripts and a
  `sessions/index.ron` registry; each session owns scene, nodes, UI document,
  schematic, PCB, and `editor_camera.ron` under `sessions/<uuid>/`. Legacy root
  paths remain readable until saved through the session flow.
- **Commands and history:** authored mutations go through
  `CommandBus`/`CommandGateway` or transactional snapshots with revision, diff,
  and real undo. Console, native Agent, CLI, and MCP share
  `assets/commands/catalog.json` and the same kernel.
- **Graphics:** `ApiGraphicBasic` is the single public owner. `raf_agb` owns
  private native executors (Vulkan, DX12, Metal, WebGPU), product packets/devices,
  resource registries, memory ledger, frame graph, and shaders. CPU software
  recovery remains available. WGPU was retired in 0.11.5; it is not a dependency,
  executor, or fallback. Upper layers never import backend types.
- **RafUI:** retained, Rust-native UI. `*_surface.rs` documents declare
  presentation/actions; hosts own transient state/input; domain modules and the
  command gateway own mutations/persistence/undo. There is no HTML/browser
  runtime and no retired widget-toolkit runtime path. The editor shell is Winit +
  RafUI + ApiGraphicBasic.
- **Runtime:** manual Play and headless capture use an isolated `RuntimeWorld`
  snapshot at a fixed tick through `raf_runtime`/`raf_player`. The runtime never
  writes the authored document. `runtime.state`/`runtime.capture` are read-only;
  `runtime.play/pause/step/stop` require explicit confirmation.
- **Scripting:** Rhai is the active Play executor; supported Nodes compile to
  Rhai through `raf_nodes::runtime_compiler` and the shared Host API. C++/WASM is
  a prepared seam; no compiler/executor provider is installed and source
  attachments are not executable. See `docs/SCRIPTING_INTERNALS.md` and
  `docs/MODDING.md`.
- **Assets:** data-driven project resources live in `raf_assets` with the
  project catalog; scene instances use project-relative references and resolved
  snapshots where the frame path must not read files. Asset ingress/texture
  decode goes through `raf_assets::ingress` and `ApiGraphicBasic::asset_ingress`.
  Work is bounded by admission/memory/upload budgets; missing assets get a visible
  fallback + diagnostic.
- **Electronics:** a separate document domain. Schematic is the electrical source
  of truth; PCB is a synchronized physical document preserving manual placement
  and traces. `raf_electronics` owns data/rules; `NativeElectronicsEditor` owns
  live interaction/history; `ApiGraphicBasic` renders CAD. DRC/ERC and DC
  simulation run in bounded analysis workers. See `docs/ELECTRONICS.md`.
- **Agent:** the native Agent, CLI, and MCP adapters are editor co-developers over
  the shared command kernel. They do not implicitly start Play or receive the
  runtime loop. The embedded contract lives in `crates/raf_ai/AGENT.md` and
  `crates/raf_ai/agent_contract/`; concurrency adds leases, CAS stamps, and a
  journal (`docs/AGENT_CONCURRENCY.md`). The harness default is Active mode with
  the full tool pack and no artificial limits on turns, tool calls, result size,
  history, observation detail or authoring budgets; optional limits and strict
  completion gates live collapsed and off in Settings > AI Providers > Agent >
  Harness limits (advanced). Observation tools are demand-driven: compact
  identity/navigation fields by default and explicit `detail=full`/
  `include_*`/pagination/scene_inspect requests when more detail is needed.
  Never silently truncate structured data or results.

## Status boundaries (do not blur)

- **Active** paths are wired into the product and covered by canonical contracts.
- **Partial** paths work with explicit gaps (for example Metal/WebGPU still lack
  the directional shadow/filter passes; directional Sun shadow is opt-in; audio
  is WAV PCM v1; skinning is CPU-only with bounded cache; two-layer PCB MVP).
- **Prepared** code/contracts are not active product behavior: frame graph is not
  wired into `BasicDevice`; `EngineComplement` registry is not auto-mounted;
  C++/DLL plugins are not active; WASM compiled-language provider is not
  installed; local/cluster/baked lighting frames and deformers are opt-in
  infrastructure, not a general GI/post stack; no full PBR/IBL/HDR post stack.
- **Retired** concepts (WGPU executor, old widget toolkit paths, retired viewport
  shading modes, old Agent frontend) are history only; do not resurrect them by
  copying old notes.

Use the status/evidence matrix in `docs/ARCHITECTURE_MAP.md` for the full list
and evidence boundaries. A mutation receipt is not visual or gameplay proof;
performance claims need measured frame-path data; visual claims need real
captures; gameplay claims need runtime state + input tape + report/frames.

## Operational guardrails

- Keep `docs/ARCHITECTURE_MAP.md` and `docs/README.md` current when modules move,
  split, or retire. Do not recreate parallel architecture documents or old
  status logs.
- Documentation is updated, not multiplied: no new `.md` for routine tasks,
  findings, plans, status logs or notes. Follow the canonical-document policy
  in `.ai/instructions.md` and `docs/README.md`; new files only when durable,
  distinct, non-duplicated, and registered in `docs/README.md`.
- No competitor references in code or docs. All user-facing UI text uses
  `t("namespace.key", lang)` with synchronized EN/ES locales. Source code,
  comments, and internal documentation are written in English.
- No `cargo build`/`check`/`test` or new `target*` directories without explicit
  permission; the only in-repo target is `target_gnu/` and authorized isolated
  builds use `CARGO_TARGET_DIR` outside the repo. Do not touch unrelated errors
  or files.
- Follow the feature workflow in `.ai/skills/new-features/SKILL.md` for new
  capabilities, and the performance/memory/runtime-verify skills for those areas.