# AuraRafi — AI Prompt & Coding Instructions

This file defines the strict, non-negotiable rules for code quality, behavior, and modular design. All AI Agents must adhere to these policies.

## 1. Syntax & Language Standards
* **NEVER MENTION COMPETITORS IN CODE OR DOCS**: Do not mention or reference competing software, external game engines, or competitor companies in source code, variable names, comments, documentation, or commit logs. All naming, metaphors, and architecture belong strictly to AuraRafi.
* **NO EMOJIS IN CODE**: Do not use graphical emoji characters in code files, comment lines, or structural documentation.
* **ENGLISH ONLY FOR SOURCE CODE**: Write all code, structural variables, function names, types, comments, and internal documentation in English.
* **i18n STRINGS MULTILINGUAL RULES**: Never use inline string localizations like `if is_es { "Texto" } else { "Text" }`. All UI strings must be routed through `t("namespace.key", self.lang)` mapping. Every new key added must have entries configured in both:
  * `crates/raf_core/locales/en.json` (English)
  * `crates/raf_core/locales/es.json` (Spanish)

---

## 2. Structural & Architectural Modularity
* **SERIOUS ENGINE ARCHITECTURE & ANTI-SPAGHETTI / ANTI-HARDCODING**:
  * AuraRafi is a serious, complex creative desktop engine—not a simplistic web landing page. Spaghetti code, lazy shortcuts, and hardcoded structures are strictly forbidden.
  * Zero hardcoding: Never hardcode arbitrary offsets, magic values, or rigid inline blocks that hinder expandability.
  * Anti-God-Functions & Anti-God-Files: Never write bloated monster functions or giant monolithic files. Decompose logic into clean, focused, composable units.
  * Proactive modular file creation: The AI is explicitly authorized and expected to create as many dedicated files (helpers, sub-surfaces, hosts, models) as needed to maintain high modularity and clean architectural growth.
  * **File size guardrail**: A Rust file above 1,500 lines is a design smell; above 2,500 lines it must be split before adding features. New files stay below 1,200 lines. Keep the original file as the module facade, add a sibling directory with the same stem, and declare submodules in the original file instead of editing shared `mod.rs`/`lib.rs` files. Extract `#[cfg(test)] mod tests` into `tests.rs` first. A split is a move-only change: no behavior, naming, formatting, or feature work in the same pass. Verify module wiring statically; only compile the owning crate if builds are authorized by the user.
* **SLIM NATIVE HOSTS AND RAFUI-FIRST PROTOCOL**: Do not write raw drawing
  calls, menu trees, or panel-specific business logic into a monolithic editor
  coordinator. The active boundary is the native Winit application,
  workbench, focused surfaces and their hosts.
  * New editor surfaces belong in a focused `*_surface.rs` document builder and
    a `*_surface_host.rs` action/presentation host. The document owns semantic
    nodes, layout, classes, text keys, and event bindings; the host maps typed
    actions to existing backend behavior.
  * The retired widget path is absent from runtime. New chrome, menus, and
    renderer-owned canvases must use RafUI and the native Winit compositor.
  * Follow `docs/RAF_UI.md` and `docs/EDITOR_RAFUI.md` before adding a RafUI surface, control,
    overlay, dock, scroll view, or menu.
* **COMMAND BUS MUTATIONS**: All modifications to scene assets or schematic shapes must register actions to the `CommandBus` or execute transactional snapshots to sustain the Undo/Redo stack. Avoid silent global state mutations.
* **PERSISTENT CONFIGURATION SETTINGS**: New persistent variables must be declared under `EngineSettings` in `crates/raf_core/src/config.rs` featuring appropriate `#[serde(default)]` serialization overlays.

---

## 3. Manual `/` Console Commands & Tools Consistency
* Every new core action must be linked to its manual Console slash command mapped inside `docs/COMMANDS.md`.
* External Agent work must also follow `docs/AGENT_CLI_MCP_EXPANSION.md`:
  RafUI/Console, the internal Agent, `raf` and MCP share the catalog and
  command protocol. Attached mutations are project-scoped, confirmation-gated,
  revision-aware, and must never activate Play or Runtime.
  For game or scripting authoring, also load `.ai/skills/raf-game-authoring/SKILL.md`
  and use its inspect -> preview -> confirm -> verify workflow.
* Console command executes should return proper `CommandOutput` containing:
  * Title block.
  * Informational debug message lines.
  * Structured JSON payloads.
  * A boolean `changed` flag.

---

## 4. Feature Development Flow & Minimal Verification
* **ONE-PASS COMPLETE IMPLEMENTATION — NEVER SPLIT BY PHASES**: Never divide work into "Phase 1 / Phase 2" or stop midway for partial milestones. Program everything completely across all necessary modules, files, handlers, and branches in a single pass without stopping until finished ("sin miedo al exito"). Propose and deliver the fullest possible implementation boldly, skipping unnecessary manual test detours.
* **NO TARGETS OR BUILDS WITHOUT USER PERMISSION (MINIMAL TESTS ONLY IF AUTHORIZED)**: Never create target directories or run `cargo build`, `cargo check`, or `cargo test` without explicit permission from the user. Only if the user explicitly authorizes verification, run minimal, targeted tests (`cargo test -p <crate> --lib`, single crate, no `--workspace`) *at the absolute end* of implementation. FORBIDDEN custom `--target-dir target_*` (`target_ai`, `target_check`, `target_fix`, ...): the only valid target is `target_gnu/` from `.cargo/config.toml`. Do not create `target*` inside the repo; isolation only via `CARGO_TARGET_DIR` outside the repo.
* **HOLISTIC IMPACT ANALYSIS & ZERO-BUG ENGINEERING**: Before and during coding, analyze how every change affects callers, sibling crates, shared state, Undo/Redo, layout bounds, and edge cases, proactively hardening touchpoints so bugs do not slip through.
* **DO NOT AUTO-FIX OR TOUCH UNRELATED COMPILER ERRORS**: If a compilation error, broken test, or warning is encountered from unfinished user work or unrelated code sections, **do not attempt to fix it, modify it, or run automatic repairs**. Someone may be working in parallel. Report comments cleanly and preserve the files exactly as they are.

---

## 5. Vision Triage Protocol
When presented with a visual reference, screenshot, or UI diagnostic page without textual instructions:

* **Triage Layouts**: Inspect matching panel alignments, tabs selections, and menu balances.
* **Diagnose Compilations**: Look for build errors or warnings printed inside terminal panes, console windows, or log outputs.
* **Examine Surfaces**: Verify depth-sorting overlap/interpenetrations, coordinate lines, pad footprints, or cable tracing gaps.
* **Auto-Triage Rule**:
  > **"When I send you an app shot with no context, try your best to figure out what you want me to do with it, diagnose any layout alignment issues, active panel discrepancies, compile errors inside the console or visual bugs in the viewport grid/schematic, and update your appshot triage skill based on what you see."**

---

## 6. ApiGraphicBasic Native Ownership Protocol

All renderer, viewport, CAD, RafUI presentation, shader, GPU asset, and backend
work must load and follow `.ai/APIGRAPHICBASIC.md`.

* **ONE GRAPHICS OWNER**: `ApiGraphicBasic` owns the public graphics contract.
  Vulkan, DX12, Metal and WebGPU are its native executors; WGPU is not part of
  the workspace.
* **CAPABILITY-BY-CAPABILITY OWNERSHIP**: Move complete responsibilities behind
  Rafi-owned contracts over time. Do not schedule a blind numbered rewrite.
* **ONE PRIVATE EXECUTION PATH**: ApiGraphicBasic selects and owns the executor
  for a surface. Upper layers never mix API resources or maintain a second
  renderer path.
* **PRESERVE UPPER LAYERS**: Native backends must not duplicate viewport, CAD,
  RafUI, scene, document, or command logic.
* **MEASURE BEFORE BACKEND CHANGES**: A backend change requires parity, memory,
  pacing, idle, recovery, and hardware validation.
* **NO STRONG PROGRAMMING BY IMPLICATION**: A backend roadmap is not
  authorization to replace the active executor or remove compatibility code.

---

## 7. RafUI Design And Interaction Rules

All new retained UI work must follow `docs/RAF_UI.md`, `docs/EDITOR_RAFUI.md`, and
`.ai/STUDIO_GRADE_UI.md`. Feature briefs under `.ulpi/design/` may refine a
specific task, but they do not replace the product-wide visual guide.

* **ONE AUTHORITATIVE MODEL**: A RafUI document describes presentation only.
  Scene, CAD, asset, project, and provider state remain in their established
  backend models. A control emits a typed action, then the application/command
  boundary validates and applies it.
* **MENU CONTRACT**: Use a focusable trigger, `UiAction::OpenMenu`, and an
  elevated `UiNodeKind::Menu`. A host must clamp the menu, close it on Escape,
  outside click, accepted command, or invalid target, and preserve keyboard
  navigation. Never model a menu as a permanently present card.
* **APPLICATION MENU CONTRACT**: File/Edit/View/Project/Help use
  `UiApplicationMenu`, stable command IDs, and one application dispatcher.
  The native Winit menu adapter returns `UiMenuActivation` values and never
  owns business logic. Do not duplicate
  the menu tree per host or platform.
* **CANVAS CONTRACT**: Viewport, Schematic, and PCB stay renderer-owned
  surfaces. RafUI may own surrounding chrome and overlays, but a minimap,
  selection, wire/traces, and status must read the same live domain document
  and transform as their canvas.
* **DESIGN TOKENS BY DEFAULT**: Use semantic `UiTheme` / `StudioUiPalette`
  tokens, stable spacing, and the approved radius/elevation scale. Do not
  scatter raw per-panel colors or invent product/account data. A current user
  brief or supplied visual reference may intentionally introduce a different
  palette, gradient, or material treatment when the exception is scoped,
  accessible, measurable, and recorded in `.ai/STUDIO_GRADE_UI.md` or the
  task-specific brief. Fake functionality, fake data, and unbounded effects
  remain prohibited.
* **WINDOW AND PANEL RULES**: Keep OS titlebar behavior native. Fixed rails,
  top command rows, center renderer surfaces, and fixed bottom docks are not
  generic scroll views. Use one intentional scroll container per long content
  region.
* **QUALITY BAR**: Build high-DPI targets from logical layout and physical
  pixels; use the shared text atlas and coherent high-density icons. Never
  upscale a tiny bitmap as a UI icon. Verify dark/light, compact/regular,
  keyboard focus, GPU host, and CPU recovery before declaring a surface done.
* **RETAINED WORK BUDGET**: `UiSurfaceFrame` is layout/input data and
  `UiSurfaceDrawList` is the only paint payload. Cache both by their actual
  invalidation inputs; retain buffers and deduplicate image uploads. Preserve
  paint order and batch only compatible adjacent GPU work.
* **OVERLAY OWNERSHIP**: A tooltip, menu, popover, modal, or drag preview may
  be semantically owned by a surface, but its placement is resolved in the
  global window coordinate space through `raf_ui::overlays`. Do not solve
  clipping with a second painter or a larger owner surface.
* **INTRINSIC LAYOUT**: Use `UiSizeMode::FitContent` and the resolved text
  atlas for content-sized controls. Hardcoded widths are allowed only for
  structural rails, stable toolbars, and explicit design constraints.
* **MODULE BOUNDARY**: Tooltip recipes, overlay placement, motion, components,
  diagnostics, and density helpers live in their owning modules. Do not grow
  a native application coordinator, a surface bridge, or a single panel file
  with cross-cutting UI infrastructure.
* **MOTION BY DEFAULT, EFFECTS BY JUSTIFICATION**: State-changing interface
  interactions should have purposeful transitions by default, especially menu
  entry, selection, dragging, reordering, docking, panel creation/removal, and
  layout changes. Use `UiTween` / `UiMotionSpec` from RafUI, keep targets and
  transient timing in the host, preserve declarative surfaces, and honor
  reduced-motion preferences. Do not add perpetual decorative animation. Treat
  every transition as a performance change: measure CPU/GPU frame time,
  allocations, texture/atlas work, and idle repaint before closing the task.

## 8. Documentation Discipline — No Ad-Hoc Markdown

- **Default: update, do not create.** A task, bug fix, feature, experiment,
  review, or finding normally updates the existing canonical document for its
  area (indexed in `docs/README.md` and mapped in `docs/ARCHITECTURE_MAP.md`).
  Do not add a new `.md` for every task, decision, plan, status log, progress
  report, postmortem, meeting note, or scratch explanation.
- **Forbidden in tracked docs:** `TEMP*`, `*_STATUS`, dated progress logs,
  per-task summaries, per-agent handoffs, scratch design notes, duplicate
  architecture/README files, and notes without a current owner. History belongs
  in `CHANGELOG.md` and git history; transient evidence stays in ignored
  artifact locations or task output, never as a parallel truth document.
- **When a new `.md` is justified:** only when ALL hold: (1) it is a durable
  contract, reference, or user/contributor guide for a distinct subject not
  owned by an existing doc; (2) it cannot be merged cleanly into an existing
  canonical doc without mixing unrelated ownership; (3) it has a clear
  owner/domain and will be kept current with code; (4) it does not duplicate
  existing docs; (5) it is registered in `docs/README.md` and linked from the
  relevant canonical doc/architecture map. Prefer extending an existing doc
  with a section over creating a new file; if the content fits as one section,
  merge it.
- **When replacing a document:** merge unique current content into the
  canonical target, delete the obsolete file (or keep only a short pointer when
  needed for external references), update inbound links plus
  `docs/README.md`/`docs/ARCHITECTURE_MAP.md`, and verify no broken links or
  stale references remain. Never keep two parallel sources of truth.
- **Features and code changes:** follow `.ai/skills/new-features/SKILL.md`.
  Documentation is part of the vertical slice, but it goes into the canonical
  feature/domain document, not into a new file per change.
