# Agent, CLI, and MCP Expansion

Status: design direction for the game-first stabilization cycle. This document
does not activate Play, Stop, Runtime, or autonomous background execution.

## Mission

AuraRafi needs one lightweight agent harness that can be used from three
surfaces without duplicating engine behavior:

- the retained Agent inside the editor;
- the `raf` CLI used by a developer or automation;
- the `raf mcp serve` adapter used by Codex, Claude Code, OpenCode, or another
  compatible client.

The immediate purpose is practical: build a serious game while the engine is
still stabilizing. Manual authoring and AI-assisted authoring will exercise the
same project, expose missing workflows, and turn real game blockers into engine
fixes. The Agent is a co-developer of editable project documents, not an
in-game runtime system.

## Product Strategy: Game-First Stabilization

The next cycle combines two activities:

1. Stabilize RafUI, sessions, scripting, viewport behavior, saving, and undo.
2. Build a real game manually and through agent tools against those same
   systems.

Every problem found while producing the game must be classified before the
engine grows:

- engine defect: fix the shared system;
- missing authoring capability: add a reusable command/tool;
- game-specific content: keep it in the private game project;
- future runtime feature: document it, but do not pull Runtime into this phase.

This prevents the engine from expanding through hypothetical features while
still allowing the game to drive useful command coverage.

## Current Baseline

The foundation already exists:

- `assets/commands/catalog.json` is the canonical command catalog;
- `EngineCommandRequest` and `EngineCommandResponse` are transport-neutral;
- the internal Agent can execute editor domain commands;
- `raf` can inspect, create, and open projects without the editor UI or a
  renderer;
- `raf serve` exposes bounded JSONL over stdio;
- `raf mcp serve` exposes MCP tools and resources over stdio;
- the native Agent publishes bounded in-memory task snapshots and progress
  events through the attached bridge; viewport capture publishes project-local
  PNG evidence artifacts;
- requests already carry confirmation, dry-run, revision, transaction,
  idempotency, session, and execution-budget metadata.

The historical missing link was attached mutation: an external CLI or MCP
process could not forward a command such as `game.add` to the editor instance
that owns the live scene document and undo history.

The baby bridge is now implemented as the next stabilization slice: the
editor publishes `.aura_rafi/agent_endpoint.json`, accepts a token-scoped
handshake, and queues requests onto the UI thread. The endpoint owns no scene
and no renderer state. Attached Game scene mutations now return a scoped undo
token backed by the editor's real `SceneHistory`; the token is rejected after
the scene fingerprint or attached revision changes. Electronics mutations
still return revision/diff metadata without a scoped token until its document
snapshot bridge is connected. The remaining gate is a smoke project against a
running editor and visual proof of response/diff/undo behavior; no Runtime is
required for that gate.

The attached metadata boundary is now explicit as well. `engine.status`,
`engine.context`, `capabilities.list/search`, `project.info`, `session.list`,
and `workspace.describe` are answered by the bridge before domain dispatch.
This prevents a Game or Electronics parser from receiving project inspection
commands. `engine.context` is a bounded external-Agent view containing the
live project, active session, revision, supported commands, workspace counts,
and a compact Game scene outline. CLI and MCP expose the same context contract.
Game `navigation.bake`, `navigation.info` and `navigation.debug` are also routed
before domain dispatch to the editor navigation owner, so attached CLI and MCP
commands share the console behavior without creating scene mutations.

## Current semantic perception contract

The Agent must not discover a scene by reading every project file. The shared
observation layer now exposes bounded, structured reads that are available to
the native Agent, attached CLI, and MCP adapter:

- `project.summary`: compact project, session, revision, scene, asset, script,
  selection, and warning snapshot;
- `scene.outline`, `scene.query`, and `scene.inspect`: stable UUID/ref-first
  hierarchy and exact entity inspection with pagination;
- `scene.digest`: one compact snapshot combining counts, bounds, cameras,
  component coverage, semantic roles and optional overlap evidence;
- `scene.navigation_audit`: static walkability and spawn-to-goal reachability
  on authored AABBs, with agent clearance and no Play/Runtime dependency;
- `scene.spatial_map`: world-space extents, renderable bounds, and conservative
  overlaps for a bounded scope;
- `scene.check_overlaps`: focused overlap evidence with deterministic
  `scene.snap` repair suggestions;
- `scene.diff`: retained created/updated/deleted references since a revision;
- `scene.design_audit`: feature and envelope checks for real-world profiles such
  as `supermarket`, `parking`, `building`, and `outdoor`;
- `assets.catalog`/`assets.inspect` and `scripts.catalog`: imported resources,
  usage, references, and attached script relationships without crawling Agent
  history or internal metadata;
- `assets.recommend`: transparent intent-based ranking of imported assets before
  the Agent falls back to procedural primitives;
- `project.health` and `scene.verify`: focused identity, hierarchy, target,
  transform, expected-name, count, and optional collision verification;
- `project.gameplay_audit`: camera, lighting, attached scripts, gameplay
  signals, enabled systems, missing pieces, and next actions for a playable
  foundation rather than geometry alone.

These reads deliberately return semantic summaries, references, pagination,
warnings, and verification status. Mesh vertices, renderer caches, and raw
duplicated command output remain details on demand. A missing root or target is
an explicit failed observation, never an empty successful result.

For real-world authoring, `scene_build` and `scene_reconcile` accept a design
profile and require the Agent to establish a named semantic root and envelope
before secondary details. `scene_repair` accepts explicit audit-driven repairs
inside a bounded root; it does not invent geometry from a prose description.

### World Program, plan journal and visual evidence

The harness now has a declarative authoring layer above individual scene
mutations:

- `game.plan` compiles a World Program (built-in or custom kits, archetypes,
  grids, paths, deterministic scatter, mirror, variants, keyed updates,
  deletions, stable keys and design profiles) into a persistent plan id and
  hash without touching the scene;
- `game.commit` checks the scene fingerprint and applies the compiled plan in
  bounded 32-group/128-entity chunks, rolling the entire document back if any
  chunk fails. The plan remains one command, one history entry and one undo
  token at the adapter boundary, so the interactive `game.build` limit no
  longer caps a compiled world;
- `scene_patch` uses reconcile semantics so a small direction change updates
  stable keys in place instead of regenerating the world;
- `world.brief` persists genre, camera, palette, metrics, constraints and
  acceptance criteria under `.aura_rafi/world/brief.json`;
- `scene.digest` combines counts, hierarchy, bounds, cameras, component
  coverage, semantic roles and optional overlaps in one bounded read;
- `viewport_capture` accepts `preset=contact_sheet` and returns a four-angle
  bounded PNG for models with a small image budget;
- `viewport_capture preset=top_down_map` and the typed `raf_scene_top_down_map`
  tool render a metric XZ schematic with world bounds, collider outlines, a
  configurable grid and bounded labels. The result carries the PNG plus the
  structured entity/collider/bounds/grid/label metadata used to draw it;
- `scene.visual_review` selects an enabled vision-capable provider/model,
  inspects one to four capture artifacts and returns structured scores,
  findings and fixes. Without an available vision model it returns
  `status: "unavailable"` / `fallback: "vision_unavailable"` and preserves the
  captures as evidence; it never starts Play or Runtime;
- plan files and `journal.jsonl` are project-scoped, and re-committing a plan is
  idempotent;
- the native Agent history renders a dedicated plan review card with group,
  entity and chunk counts, design/overlap validation chips, a bounded hierarchy
  sample and explicit Apply/Cancel actions. Apply queues a deterministic
  `scene_commit` request; Cancel dismisses the card without touching the scene;
- every compiled plan now returns a `pipeline` object with explicit gates:
  compile, simulate, budget, overlaps, design and navigation. A plan stays
  reviewable when a gate warns or fails, but the failure is visible before
  commit instead of surfacing as a late scene mutation;
- `world.recipe` captures a compiled plan under
  `.aura_rafi/world/recipes/<name>.json`, then lists, inspects, deletes or
  instantiates it as a fresh reviewable plan. Recipes preserve stable keys and
  compiled hierarchy, so successful districts become reusable authoring blocks;
- `world.script` runs a sandboxed Rhai authoring script that only exposes a
  `world::` plan-building module (`group`, `place`, `grid`, `line`, `scatter`,
  `parent`, `count`, `assert_max_entities`, `emit`). The engine is raw, evaluation is
  disabled, host APIs are absent, and budgets bound operations, arrays, strings
  and call depth. The script emits the same World Program AST and cannot read
  files, execute commands or mutate the scene. Its source is persisted under
  `.aura_rafi/world_scripts/` with a content hash for audit and replay;
- `game.cancel` / `scene.cancel` cancels an uncommitted plan so it cannot be
  applied later; committed plans still require Undo. MCP exposes it as
  `raf_scene_cancel` and adds `raf_scene_patch` for reconcile-style updates;
- plan results now include an `assertions` gate for `no_overlaps`,
  `max_overlaps` and `min_reachable_goals`, and the plan review card shows budget
  and navigation chips next to design/overlap validation;
- `scene.visual_diff` compares two project images pixel by pixel and returns
  changed ratio, mean/max channel delta, changed bounds and an annotated PNG
  artifact, giving the Agent and the evidence gallery a real before/after gate.

The plan lifecycle is now cancellable before commit (`game.cancel` /
`raf_scene_cancel`) and patchable through `raf_scene_patch`. `raf open PATH`
launches the editor and waits for its endpoint, `raf mcp serve --attach PATH
--launch` opens the editor and attaches the MCP client in one step, transient
provider failures are retried with backoff, and text-only observations are
persisted per project in `.aura_rafi/model_capabilities.json`. Headless MCP
advertises only tools it can execute; mounted mutation/viewport/task tools are
listed only in attached mode. The MCP `session` parameter is activated before the
requested command, and every `image/*` response artifact is returned as image
content, not only `data.artifact`.

The internal Agent, attached CLI and MCP adapter share the same plan ids,
fingerprints, previews and undo contract. None of these operations starts Play
or Runtime. Gameplay scenario tests that depend on `script.run` and real
simulation remain gated behind Runtime stabilization, as agreed.

## Beta operating modes

The early beta has two explicit modes:

- **Attached authoring (current):** open the project in the editor, then use
  `raf attach` or `raf mcp serve --attach`. This is the complete path for live
  scene creation and scripting because the editor owns the loaded documents and
  undo history.
- **Optional headless core (future):** when the editor is closed, a manually
  activated `raf host`/MCP process may load the project and expose the same
  command kernel without RafUI or a renderer. It is not a resident
  service: the user starts it for a task, it advertises a local endpoint, and
  it exits or unloads when the task is complete. Resource budgets and an
  explicit opt-in keep potato hardware responsive.

The current headless CLI already supports project inspection and workspace
operations. It intentionally does not pretend that live scene mutations have
run while the editor is closed; that host is a v0.12 expansion after scene,
session, and scripting persistence are stable.

## One Kernel, Three Adapters

```text
Internal Agent ------------------------------+
                                              |
RafUI / Console ------------------------------+--> Command kernel
                                              |      -> project documents
External Codex / Claude / OpenCode            |      -> scene and assets
  -> MCP stdio -> raf mcp serve -> local IPC -+      -> scripts and sessions

CLI user -> raf -> local IPC -----------------+
```

The internal Agent should call the command endpoint directly. Sending it
through MCP or spawning the CLI would add serialization, process, and latency
cost with no benefit. External agents use CLI or MCP, but reach the same command
catalog, permission rules, revision checks, and result contract.

## Early Attached Mode: Baby Vertical Slice

This slice may be implemented before v0.12 once the current RafUI migration is
stable enough. It is intentionally smaller than the full v0.12 harness.

1. The editor owns a project-scoped local command endpoint.
2. The first transport is a loopback TCP listener (`127.0.0.1` with a random
   port). It is local-only and never becomes a public network server by
   default. Windows named pipes and Unix sockets can replace the transport
   behind the same frames later without changing the command kernel.
3. The editor publishes a short-lived discovery record under `.aura_rafi/`
   containing protocol version, project identity, process identity, endpoint,
   and a random session token. Secrets never enter project source control.
4. `raf attach --project <path>` performs a handshake and reads capabilities,
   active session, document revision, and allowed command domains.
5. `raf attach --project <path> command ...` forwards an
   `EngineCommandRequest` to the editor and
   returns the real `EngineCommandResponse` as human text, JSON, or NDJSON.
6. `raf mcp serve --attach <project>` uses that same connection. If no editor
   is attached, it remains headless and does not pretend that mutations ran.
7. Disconnects, stale revisions, changed sessions, and editor shutdown return
   explicit recoverable errors.

The attached bridge must not know about the editor UI host. Its host belongs
beside the editor application state and command gateway, so replacing the
window host does not require replacing CLI or MCP.

## Initial Game Toolpack

The first external mutation allowlist should cover editable game production,
not every engine subsystem.

### Inspect

- project metadata, active session, capabilities, and revision;
- scene summary, hierarchy, selected entities, transforms, and bounds;
- assets, materials, scripts, diagnostics, and dirty/save state;
- bounded workspace read and search inside the project.

### Modify

- create, select, rename, duplicate, delete, and group entities;
- reparent, snap to a grid/floor/surface, and duplicate repeated layouts with
  `count`, `axis`, `spacing`, `offset`, and `parent`;
- batch transforms, colors, material references, and parent relationships;
- instantiate reusable templates from primitives or existing entity groups;
- import or generate project-scoped assets through existing asset workers;
- create, attach, write, and validate Rhai scripts through the project-confined
  scripting host boundary (`script.write` compiles source before replacement);
- create/open/duplicate project sessions and save explicit checkpoints.

### Complex but still editor-only

- deterministic terrain generation from seed and bounded parameters;
- roads, paths, vegetation regions, spawn markers, and repeated prop layouts;
- character assembly from available assets, components, colliders, and scripts;
- material assignment and asset relinking;
- scene-wide validation and repair proposals.

Complex tools should be plans composed from smaller canonical commands. The
response must identify every subcommand and resulting entity or artifact. A
large request should not become one opaque `make_game` mutation.

## Transaction and Verification Contract

Agent quality comes from evidence and recovery, not only model intelligence.
Every mutating plan should follow this sequence:

```text
inspect -> plan -> preview -> confirm -> apply -> inspect result -> validate
```

Required behavior:

- expected revision prevents writing over a newer manual edit;
- idempotency keys prevent accidental duplicate terrain, entities, or assets;
- a composite transaction groups related commands into one visible operation;
- the editor owns real undo/redo integration and returns a valid undo token only
  when rollback is actually available. In the current attached slice,
  `transaction.undo` consumes that token only at the exact issuing revision;
- structured diffs list created, modified, deleted, and relinked objects;
- malformed vector shapes and missing targets return actionable error codes,
  paths, and repair suggestions instead of opaque parser failures;
- verification returns checks, warnings, failures, and artifact references;
- budgets bound tool calls, elapsed time, generated entities, filesystem reads,
  and result size for potato hardware.

The durable agent state stores the revision clock and a document fingerprint in
`.aura_rafi/agent_state.json` with a recoverable backup. Headless commands
re-observe the loaded Game document before answering, so an external edit
advances the revision instead of silently reusing stale optimistic-concurrency
state. Failed commands do not consume an idempotency key, and attached hosts
can enrich a successful transaction replay with the semantic document diff
observed after the domain mutation.

Long tasks must be cooperative and cancellable. They should yield progress
events and avoid holding the UI thread. The current attached Agent run is
observable through `task.list`, `task.get`, `task.events`, and `task.cancel`,
but these records are bounded in-memory state: durable MCP tasks, persistence,
and resume support remain part of the full v0.12 harness. The native Agent
surface also projects the current tool, completed/total tools, turn, and elapsed
time so provider waits and long mutation batches never look like a dead panel.

The attached Game viewport also exposes `viewport.capture`. `view=current`
reads the last frame already rendered by ApiGraphicBasic; named views
(`front`, `back`, `left`, `right`, `top`, `bottom`, `isometric`, `custom`) and
`target`/`targets`/`frame=scene` produce a framed, read-only offscreen capture.
It stores a bounded PNG artifact in the project. The native Agent automatically
attaches successful captures to its next provider request when the model family
accepts images, and MCP returns the PNG as image content. This lets an agent
inspect its own work and iterate without starting Play or Runtime. It is an
observation, not a second authoring renderer or a general screenshot service.

## Example: Horse-Riding Simulator Request

For a request such as "create a horse-riding simulator with procedural
terrain," the Agent should not claim to finish an unsupported game runtime. It
should instead produce a useful editable foundation:

1. inspect the project, scene, asset inventory, and available script APIs;
2. create a bounded terrain plan with seed, size, density, and entity budget;
3. preview the scene diff and estimated resource cost;
4. create terrain chunks, paths, spawn markers, environment groups, and named
   placeholders or available character assets;
5. generate or attach editor-safe movement/camera scripts only through the
   scripting Host API;
6. validate hierarchy, missing assets, script syntax, bounds, and budget;
7. return a checkpoint, structured evidence, and the remaining manual or future
   runtime blockers.

That is already valuable for production and engine stabilization without
turning on Play or Runtime.

## Implementation Order

### Pull forward when RafUI migration permits

- attached local endpoint and handshake;
- project/session scoping and capability negotiation;
- external read tools plus a small game mutation allowlist;
- real editor-owned transactions, scoped undo tokens, diffs, and verification;
- CLI and MCP connection presets for external agents;
- domain-aware CLI/MCP metadata and compact context tools;
- semantic scene spatial/design audits, typed perception tools, compact result
  contracts, durable revision observation, and bounded repair commands;
- one deterministic golden game project for regression testing.

### Complete in v0.12

- durable/resumable task protocol and cross-process progress streaming;
- optional manually activated headless core host for closed-editor authoring,
  with renderer-free startup, project locks, budgets, and explicit shutdown;
- game-first skills and toolpacks for terrain, characters, materials, animation,
  particles, prefabs, and validation as their engine systems become real;
- richer evidence and artifact resources consumable by both MCP and the Agent UI
  (the current viewport PNG path is the first attached slice);
- richer policy profiles, command budgets, audit logs, checkpoints, and replay;
- optional ACP support only if AuraRafi later becomes a visual client for full
  external coding agents rather than merely exposing engine tools.

## Pilot attached control (2026-12-27)

The interactive Pilot mode exposes a minimal control surface on the same attached
endpoint and generic `raf_command` MCP tool: `pilot.status`, `pilot.stop`,
`pilot.confirm`, `pilot.cancel`, `pilot.takeover` and `pilot.release`.
They are control commands (read-only classified for mode guards), never scene
mutations. Confirmation only queues the resolve for the next editor poll; the
actual held command still executes through the shared gateway with real history
and revision. The built-in Pilot agent is registered, heartbeated and removed
in CollabHub with harness `editor`, so CLI/MCP `agent.status` and the cursor
feed can observe it while its bar is open. Full command reference: [COMMANDS.md](COMMANDS.md).

## Explicitly Out of Scope Now

- Play, Stop, game Runtime, runtime simulation, or autonomous in-game agents;
- remote unauthenticated command servers;
- direct access to engine internals from scripts or agents;
- arbitrary host filesystem or shell access through engine tools;
- a UI-toolkit-specific CLI/MCP bridge;
- pretending that unsupported PBR, animation, particles, or physics features
  were created successfully.

The success criterion for the early slice is simple: an external agent can
attach to an open project, inspect it, make a reversible document edit, verify
the result, and return control to the developer without freezing the editor or
starting Runtime.
