---
name: new-features
description: >-
  NewFeatures: use when the user asks to create, add, implement, or modify an
  AuraRafi feature, even from a short request ("create X and link it to
  assets", "add Y", "make Z respond to..."). Designs and implements the
  complete vertical slice under Agent.md: data model, assets, commands/undo,
  rendering/backends, editor, runtime, scripting/agent, i18n, properties,
  quality, optimization, and evidence-backed verification.
---

# NewFeatures — Feature Engineering for AuraRafi

Use this skill when the user asks to create or modify an engine capability: a
scene component, a placeable asset, a rendering behavior, a gameplay system, a
panel, a command, an effect, or an integration across layers. The request may
be brief; infer the rest from the repository and its contracts instead of
asking unnecessary questions.

- If the user asks for a proposal, design, or analysis ("how would you do it",
  "propose"): deliver the design using the outline below and do not modify
  files.
- If the request says create, add, implement, build, link, or do it: implement
  the complete solution in one pass. Do not stop at a proposal or leave
  disconnected branches.
- A short request means full scope. If the user says "create X and link it to
  assets", resolve the real asset type in the catalog, the component/instance,
  commands and undo, the editor surface, Inspector, rendering/runtime,
  scripting/agent exposure, i18n, documentation, and verification on your own.
  Do not answer with a list of questions about standard details.

## 0. Mandatory contract before touching files

1. Read `Agent.md` in full at the repository root and follow it. It is the
   programming contract; this skill adds the feature-design method and does not
   replace it.
2. Read `.ai/SYSTEM_TRUTH.md`, `.ai/instructions.md`, and the task-area routing
   in `Agent.md`:
   - Rendering, graphics, viewport, lighting: `.ai/APIGRAPHICBASIC.md`,
     `docs/RENDERER.md`, `docs/AGB_MIGRATION.md`, `.ai/roles/render_math.md`,
     `docs/LIGHTING.md`.
   - UI, RafUI, Inspector, Assets, chrome: `docs/RAF_UI.md`,
     `docs/EDITOR_RAFUI.md`, `.ai/STUDIO_GRADE_UI.md`,
     `.ai/CREATIVE_DESIGN_AUTHORSHIP.md`, and the
     `raf-creative-ui-craftsmanship` skill.
   - Game, runtime, scripting: `docs/SCRIPTING_GUIDE.md`,
     `docs/RUNTIME_SERVICES.md`, `docs/LOCAL_RUNTIME.md`, and
     `.ai/skills/raf-game-authoring/SKILL.md`.
   - Agent, CLI, MCP: `docs/AGENT_CLI_MCP_EXPANSION.md`,
     `docs/CLI_MCP_QUICKSTART.md`.
   - Assets and project: inspect `crates/raf_assets` and the real catalog; do
     not assume formats or sidecars.
   - Performance, frame, memory, uploads, or rebuilds:
     `raf-performance-optimization` (repository) /
     `aurarafi-performance` (OpenCode).
   - No build permission: apply `aurarafi-static-verify` at the end.
3. Read `docs/ROADMAP.md` for the current phase, release policy, and
   priorities before deciding scope. A feature outside the current gate
   belongs in the roadmap, not in an unplanned release. Do not turn a feature
   request into a release.
4. Non-negotiable repository rules (summary of `Agent.md`): no competitor
   references in code or docs; localize all user-facing text through
   `t("namespace.key", lang)` with synchronized EN/ES entries; no emoji in
   code; source code, comments, and internal documentation in English; one
   complete pass with no phased delivery; no `cargo build`, `cargo check`,
   `cargo test`, or `target*` directories without explicit permission—the only
   in-repo target directory is `target_gnu/`, and any explicitly authorized
   isolated build uses `CARGO_TARGET_DIR` outside the repository; do not touch
   or fix unrelated files or errors; no mocks, fake buttons, TODOs, or
   invented capabilities; never degrade authored quality silently; scene and
   CAD mutations go through `CommandBus`/`CommandGateway` or a transactional
   snapshot with real undo; new files stay below 1,200 lines (1,500 is a
   design smell; above 2,500 must be split before adding); a split is a
   move-only change.
5. Source of truth when references conflict: current user instruction >
   current task-specific documentation > actual code and behavior > stable
   repository rules > reasonable assumption. If code contradicts an outdated
   document, resolve the obvious low-risk difference and state the assumption.

## 1. Interpret the request in engine terms

Decompose the feature without interrogating the user for standard details:

- **Resource/asset**: what is stored and reused (descriptor, texture/atlas,
  default parameters, thumbnail, reimport). "Link it to assets" means
  registering a real asset type/descriptor in the catalog and the
  import/placement flow, not just dropping a file into a folder.
- **Instance/component**: what lives on a `SceneNode` entity (properties,
  transform, pivot, visibility, inheritance, asset reference).
- **Presentation/behavior**: what it does in editor, rendering, runtime, and
  scripting; what it responds to.
- **Variants**: modes/enums within one system, not parallel systems.
- **Lifecycle**: create, edit, undo, duplicate, save/load, Play/Stop, reimport,
  delete, session/project change.

Decide defaults using real repository patterns and state them in the final
report. Ask only when ambiguity is irreversible or product-level (data, auth,
public APIs, release, permissions, or conflicting visual authorities). Do not
ask what the code and roadmap already answer.

## 2. Inspect the real code before designing

- Check whether the capability already exists, partially exists, or is
  prepared infrastructure that is not active. An export, module, or
  documentation note is not proof that the path works. Reuse before creating.
- Locate owners and real patterns by searching the repository; do not invent
  struct, file, command, or key names:
  - `crates/raf_core`: scene model, components, commands, transactions,
    settings (`EngineSettings` with `#[serde(default)]`), locales, runtime
    config.
  - `crates/raf_assets`: catalog/registry, metadata, import, thumbnails,
    sidecars.
  - `crates/raf_render` + `ApiGraphicBasic` + `crates/raf_agb`: drawing
    contract, materials, retained packet, native backends, and CPU recovery.
  - `crates/raf_editor`: `*_surface.rs` surfaces and hosts, workbench, panels,
    Inspector, Hierarchy, Assets, placement, picking/gizmo, history.
  - `crates/raf_runtime` + `crates/raf_player`: fixed tick, runtime world,
    headless capture, and report.
  - `crates/raf_script` + `crates/raf_nodes`: Rhai host, gameplay API, nodes.
  - `crates/raf_ai` + `crates/raf_cli`: agent, command catalog, CLI/MCP.
  - `crates/raf_ui`: RafUI documents, layout, interaction; presentation only.
  - `crates/raf_electronics`: only when the feature is CAD/electronics.
- Map consumers and invariants before editing: serialization/versions,
  revisions, undo/redo, multi-session, Play/Stop, hot reload, i18n,
  accessibility, quality, and budgets.
- If the working tree contains unrelated uncommitted work, isolate the change
  in a clean worktree and do not mix it.

## 3. Design the complete vertical slice

If implementation is requested, this design is the internal plan. If a
proposal was requested, this is the deliverable:

1. **Intent and non-goals**: what it solves, for whom, and what it is not (for
   example, not a second renderer or UI sprite when the feature belongs to the
   scene).
2. **Data model**: structs/enums in `raf_core`, defaults, ranges, validation,
   serialization, and compatibility. One source of truth.
3. **Asset**: type/descriptor in the asset registry (not a hardcoded card),
   import/validation, thumbnail, reimport, and a visible fallback with a
   diagnostic when missing.
4. **Commands**: create/update/delete through `CommandBus`/`CommandGateway` or
   a transactional snapshot with revision, diff, and real undo. The same
   actions serve editor, agent, CLI, and MCP. Never invent an undo token; use
   the real token bound to project/session/revision.
5. **Rendering/graphics API** (when applicable): `ApiGraphicBasic` is the
   single public owner; extend its contract, draw record, packet, material, or
   shader backend-neutrally. All active native backends (verify them in
   `.ai/APIGRAPHICBASIC.md` and the code) and CPU recovery must share
   semantics; no per-backend branches; validate shaders; camera, lighting, and
   overlays travel through frame uniforms, instance patches, or a separate
   overlay packet, never inside the world structural hash.
6. **Editor**: asset card/placement, Hierarchy, real Inspector controls and
   groups (not decorative), typed actions, clear surface/host separation,
   picking and gizmo using the same projection as rendering.
7. **Runtime/player** (when applicable): deterministic fixed tick, no
   wall-clock time in simulation, pause/step/stop, no writes to the authored
   document, headless capture and report.
8. **Scripting/agent/CLI/MCP** (when applicable): expose properties/actions
   through the shared command kernel; validate; no duplicated special logic; a
   mutation must not start Play.
9. **i18n and docs**: EN/ES keys, tooltips, and errors; update contracts,
   documentation, roadmap/changelog, and the command catalog when behavior
   changes.
10. **Evidence**: tests, captures, or measurements that prove the contract, not
    just compilation.

Documentation discipline: do not create a new Markdown file for each feature,
plan, finding, or status note. Update the canonical document that owns the
subject and its links in `docs/README.md` / `ARCHITECTURE_MAP.md`. Create a
new `.md` only when it is a durable, distinct, non-duplicated contract or guide
and the policy in `.ai/instructions.md` is satisfied. No `TEMP*`, dated status
logs, or per-task notes in tracked docs; history belongs in `CHANGELOG.md` and
git history.

## 4. What it responds to and what it connects to

Choose only applicable links; do not invent others:

- **Camera/view**: editor viewport camera, game camera during Play,
  look-through, headless camera; resize, aspect, perspective/orthographic
  projection, camera or session switch.
- **Entity**: transform, inheritance, scale, pivot, visibility, layers/tags,
  enabled state.
- **Time**: runtime fixed tick, pause/step/stop, editor preview isolated from
  runtime; deterministic animation/state.
- **Appearance/environment**: material, texture/atlas, color, alpha, blend,
  lights, shadows, ambient/sky, emissive, and post-processing only when it
  actually exists.
- **Editing**: selection, hover, picking, gizmo, Inspector, undo/redo,
  duplicate.
- **Lifecycle**: save/load, instances/assemblies, asset reimport, missing
  asset, project change, Play/Stop.
- **Automation**: entity properties from Rhai, agent, CLI/MCP through the same
  contract.
- **Quality**: project/runtime quality profiles, budgets, distance/limits,
  mipmaps/filtering.

## 5. Reuse and avoid parallel systems

- Reuse first: existing geometry/primitives, materials and slots (for example
  Material v2 if present), texture registries, batching/instancing,
  transparency queues, the retained packet, the command kernel, the Inspector
  schema, the placement flow, the asset registry, runtime capture, and
  validation utilities.
- Do not reuse where it does not belong: RafUI is not a scene renderer;
  CAD/electronics do not share the scene model; gameplay does not live inside
  the renderer.
- When a shared capability is missing, extend it once in the owning layer for
  every consumer. Do not copy logic into each consumer.
- No second renderer, second projection/picking path, second asset catalog, or
  silent global state mutation.

## 6. Optimization and graphics API (when frame work is involved)

- No performance claim without measurement. If the change touches frame time,
  memory, uploads, or rebuilds, load the performance skill and measure the real
  path: p50/p95/p99, CPU/GPU, draw calls, packet rebuilds, and upload bytes
  with the same project, quality, and target.
- Camera, lighting, selection, and overlays do not enter the world packet
  topology: use frame uniforms, instance patches, and a separate overlay
  packet. Any rebuild caused by camera movement must be an explicit, measured,
  reported contract (for example, ordered transparency), never accidental.
- Orientation/animation in shaders or uniforms when applicable (do not rewrite
  transforms every frame); instancing/batching/atlas; reused slots; zero
  per-frame allocations; conservative culling; budgeted overdraw; mip/sRGB
  textures and asynchronous uploads.
- Do not block the main thread with disk access, decode, `join`, `wait`, or
  over-budget uploads. Do not add threads or queues as a substitute for
  diagnosis.
- Native parity: every wrapper/backend forwards the complete capability
  surface or documents the omission; a `false`/no-op default must not silently
  disable a capability. Quality is a contract: any adaptive reduction is
  explicit, reported, and measured.

## 7. No hardcoding; modular design

- Data, registries, schemas, and closed enums; defaults and validation
  centralized in `raf_core`; no `if name == "X"`, fixed paths, scattered magic
  numbers, or scene logic inside builders.
- Assets by project-relative reference; shader variants by material or feature
  keys; quality by settings/profile; text through `t()` EN/ES; diagnostics with
  codes.
- New files stay below 1,200 lines; a file above 1,500 is a design smell and
  above 2,500 must be split before adding. Extract `#[cfg(test)] mod tests` to
  `tests.rs`; a split is move-only (no behavior, naming, or formatting
  changes); keep the original file as a facade and declare submodules there
  (do not edit shared `mod.rs`/`lib.rs` files only to register a split).
- Small, composable functions; create dedicated files when responsibility
  requires it; do not duplicate helpers or leave re-exports that hide copies.

## 8. Properties, quality, and settings

Define the property schema by groups (adapt to the domain; do not add unused
fields): presentation/geometry (mode, size/units, pivot, orientation, flip),
material/appearance (reference, tint, alpha, blend, lit/unlit, emissive, maps),
behavior/animation (frames/atlas, fps, loop, state), rendering (sorting
layer/order, depth test/write, received/projected shadows, fog), quality
(mip/filtering, distance/fade, visible limits, budget, profile), and
validation.

- Safe defaults consistent with the engine; valid ranges and units; an invalid
  value is rejected without mutating the scene.
- Missing resource: visible placeholder and diagnostic, never a silent failure.
- Properties exposed in the Inspector with real controls, grouped, localized
  EN/ES, reset when the Inspector supports it, tooltip when useful, and undo.
  Nothing decorative.
- Quality settings live in settings/profiles with a real, measurable effect.
  Do not promise PBR, bloom, shadows, animation, or another effect if it does
  not exist or is not connected; if it belongs to another gate, record it in
  the roadmap instead of simulating it.

## 9. Verification and completion

- **Without build permission**: use `aurarafi-static-verify` (rustfmt parse for
  every touched file, EN/ES locale parity and coverage, literal/struct audit,
  handler/toggle wiring, `git diff --check`). State explicitly that no
  type-check or compilation ran.
- **With explicit permission**: only at the end, run a minimal focused test for
  one crate (`cargo test -p <crate> --lib`), no `--workspace`, no extra
  builds/checks, the only in-repo target `target_gnu/`, no new `target*`
  directory. Do not fix unrelated errors.
- **Real evidence**: mutations with revision, diff, verification, and undo;
  runtime capture/report/state for gameplay; real visual capture for visual
  work (never claim visual verification without an image); reproducible
  measurement for performance (never `CAP` or a static camera as proof).
- **Wiring**: search every new name (component, command, toggle, key, handler,
  asset) at its routing point. If it does not appear there, it is not
  integrated.
- **Final report**: what was done; files/systems touched; checks executed with
  real results; risks, limitations, and pending items. If something could not
  be verified, say so.

## 10. Operational checklist

1. Read `Agent.md`, task-area contracts, and the roadmap.
2. Inspect the real code; detect existing or prepared capabilities; do not
   duplicate.
3. Separate asset, instance, presentation, and lifecycle.
4. Define data, validation, commands, and undo.
5. Wire asset/editor/Inspector/Hierarchy/placement/picking.
6. Wire rendering/backends/CPU or runtime/scripting/agent as applicable.
7. i18n EN/ES, docs, command catalog, roadmap/changelog.
8. Real properties and quality settings, defaults, and rejection of invalid
   values.
9. Verify according to permission, with honest evidence.
10. Report what is done, verified, and pending. Leave nothing half-wired or
    hardcoded.

A feature is not complete when it compiles; it is complete when its data,
asset, command, surface, runtime/backend, documentation, and evidence share
one contract.
