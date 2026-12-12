# Raf Memory & Resource Optimization

> Scope: CPU heap, GPU resident memory, staging/upload buffers, caches, undo
> snapshots, UI atlases/images, worker queues and resource lifetimes. Use it
> together with `raf-performance-optimization`: that skill owns the frame-path
> measurement, this one owns memory, ownership and lifetime diagnosis.

## 0. Prime directive

- Never say "memory leak" or "the GPU API is bad" without counters. Classify
  first: invalidation, lifetime, budget, synchronization, capability, blocking,
  presentation or external.
- The graphics API is a contract. Most AuraRafi regressions live in the
  integration: retained packet identity, capability forwarding, fences and
  staging, cache budgets, UI repaint and work accidentally left on the UI
  thread.
- The compatibility backend (WGPU/CPU) is a differential control, not a
  scapegoat. If it behaves and the native path does not, compare capabilities
  and lifetimes. If both regress, inspect the shared CPU/UI/command code.
- Preserve authored quality. Never lower shadow resolution, texture size,
  geometry, LOD, draw distance or effects to make a number pass.

## 1. Engine constitution (memory view)

| Crate | Owns | Memory |
| --- | --- | --- |
| `raf_core` | Scene graph, nodes, materials, environment, project/session, commands, transaction ledger, performance telemetry | CPU heap, document revision, render fingerprint; no GPU |
| `raf_render` | ApiGraphicBasic, scene renderer, UI surfaces, editor compositor | CPU scene frames/commands, UI documents, compiled paint, text atlas, image store, fingerprints |
| `raf_agb` | ProductDevice/Device/Backend, packets, textures, staging, fences, budgets, shadows, baked pages | GPU resident + staging |
| `raf_assets` | Asset decode, terrain pages/streams, image loading | CPU caches, workers, disk |
| `raf_runtime` / `raf_player` | Fixed tick, physics, navigation, headless player, capture | CPU scene snapshot, child process, its own GPU |
| `raf_editor` | Workbench/UI, commands, history, agent, runtime bridge, terrain authoring | CPU UI/history/caches; owns the main thread |
| `raf_ui` | Retained UI documents, layout, text atlas, images | CPU |
| `raf_ai` / `raf_cli` | Provider streams, MCP/CLI, attached client | CPU queues/threads |

### 1.1 GPU ownership

- One `ProductDevice` owns the target. `Device` owns `resources`, `ledger`,
  `budget`, `patched_bytes` and staging.
- `ProductFrameBuilder` prepares packets. `NativeEditorCompositor` composes the
  scene, UI and transient overlay layers.
- `Backend` implementations own native buffers, images and fences.
  `NativeBackend` must forward every capability, budget setter and feature; a
  default `false`/no-op is a capability bug, not a memory bug.
- Retained packets: scene (geometry, instances, textures, shadows, baked),
  UI (paint) and overlay (transient). `clear_geometry_keep_textures` keeps
  textures; `clear` drops them.
- Textures survive packet replacement when the cache budget allows. Geometry is
  re-encoded on rebuild; instance and mesh-slot patches avoid it.
- Uploads use `GraphicsMemoryBudget { gpu_bytes, staging_bytes,
  frame_upload_bytes }`. `Device::patch_many` validates the batch and applies a
  budget prefix; `PatchOutcome::Deferred` keeps the resident. Backends reuse
  staging and pay one fence per frame.
- Shadow maps, the local shadow atlas, baked lightmap pages and terrain slots
  are GPU residents with their own budgets and caps.

### 1.2 CPU ownership

- `SceneGraph` clones: commands, editor history, attached undo and agent tools.
  `SceneHistory` stores `Arc` snapshots and a 96 MiB estimate cap.
- UI: `UiSurface`, `DirectUiSurfaceHost` (compiled frame/draw list), text
  atlas, `UiTextureCache`, project image store.
- Caches: `TextureIngress` resident/thumbnails, `BoundedCache`, mesh bounds,
  terrain pages, material cache, asset catalog.
- Queues/workers: attached command ingress, terrain streamer/commit, runtime
  capture, agent provider, asset decode, thumbnails.
- Logs/artifacts: rotated editor log, agent artifacts, runtime captures,
  benchmark store.

### 1.3 The three ledgers

| Ledger | Owners | Counter | A leak is |
| --- | --- | --- | --- |
| CPU resident | Scene, UI, caches, history, queues | Process private bytes; per-cache bytes/entries | Monotonic growth after idle |
| CPU transient | Serialized fingerprints, JSON diffs, clones, encode buffers | Allocation rate / frame time | Churn with flat memory |
| GPU resident + staging | Packets, textures, shadows, baked, staging | `resident_mb`, device ledger, GPU memory | Monotonic growth after idle |

A freeze can be transient churn with flat memory. A memory leak can coexist with
60 FPS until the allocator or driver collapses.

## 2. Why these bugs happen

### 2.1 Empty scene at 1 FPS

An empty scene has almost no GPU residency. One FPS means the frame loop is
blocked or continuously invalidated, not that VRAM is full. Check in order:

1. Focus/minimized: the scheduler can drop to 5 FPS when the window is not
   focused. `raf perf` reports `target_fps` and `requested_target_fps`.
2. Continuous frames: tweens/motion, status text, agent workspace, cursor,
   animations. An idle editor must skip frames.
3. UI packet: `ui_changed=true` every frame, `paint_revisions` advancing,
   per-frame text/atlas/control changes.
4. Scene packet: `scene_changed=true`, fingerprint changes, a no-op `get_mut`
   advancing the document revision.
5. Blocking: `wait_render`, `queue_wait_idle`, per-patch fences, `join`, disk,
   decode or a child process wait on the UI thread.
6. Presentation: vsync/present mode, swapchain recreation, target refresh,
   hidden/occluded window, dynamic resolution.
7. Device: lost/removed device, validation layers, debug build, driver reset.
8. External: another process/agent holding the device, remote/OneDrive I/O,
   antivirus or a debugger.

Prove it with CPU ms vs frame ms, sample count, rebuild counters, fence timings
and thread stacks. Do not guess from the task manager alone.

### 2.2 Button click freezes

- Structural workbench rebuild (`toolbar_revision`/surface hash) for a
  paint-only change.
- Inspector/panel seeding every frame (`seed_control_text`), controls changed.
- Scene packet rebuild because a control changed topology or content.
- Disk/decode in the click: asset preview, image, texture, save/autosave.
- Command bridge: scene clone + fingerprints + undo per command, or an
  unbounded drain.
- Worker join/fence/bake/terrain/runtime wait.
- UI paint recompile from atlas/image/control changes.

### 2.3 Opening runtime/play freezes

- Headless capture waiting on the UI thread. It must be a worker with a
  deferred response or a queued ticket.
- Player compile/prewarm/device creation belongs to the child, not the editor.
- Project save/session load, shader compile, texture prewarm.
- Live play launch is non-blocking; check preflight and logs.
- The agent provider stream dies when the UI/agent poll is starved; fix the
  blocking tool instead of blaming the provider.

### 2.4 Gradual degradation

- Undo/history growth with count-only caps.
- Texture ingress, UI texture cache and image store growth.
- Text atlas growth (new glyphs, locales, unbounded windows).
- Packet replacement retaining old and new; geometry re-upload; texture
  duplication per packet.
- Staging ring growth; fences not reused.
- Terrain page/worker caches; player child processes, temp dirs and logs.
- Agent transcripts, artifacts and logs.
- Backend/device switch not releasing the old resources; stale handles.

### 2.5 WGPU vs native

The compatibility path exercises fewer retained layers and patches. If it is
fine and native is not, the native integration has a lifetime, capability or
invalidation bug. If both fail, the shared CPU/UI/command path is the cause.
Compare with counters, not opinions. Do not rewrite the backend to hide an
invalidation bug.

## 3. Diagnostic protocol

### 3.1 Baseline matrix

- Hub vs empty project vs real scene; focused; target 60; native vs
  compatibility; debug vs release; shadows/terrain/textures/agent off; vsync
  on/off.
- Record backend, window size/DPI, target/requested FPS, scene/terrain shape,
  texture sizes and project.

### 3.2 Counters

| Counter | Where | Healthy |
| --- | --- | --- |
| `frame_ms` p50/p95/p99, `cpu_ms`, `gpu_ms` | `raf perf`, `SceneFrameMetrics` | p50 near the target, p95 bounded |
| `scene_packet_rebuilds`, `ui_packet_rebuilds` | compositor metrics | 0 while idle/interacting |
| `prepare_ms`, `draw_ms` | compose profile | small and stable |
| `resident_mb`, `upload_bytes`, `upload_rejected` | product metrics | flat at idle |
| `staging`, `frame_upload_bytes` | `GraphicsMemoryBudget` | within budget |
| `TextureIngressMetrics` | asset ingress | flat entries/bytes; bounded pending |
| UI paint revisions, atlas entries/bytes | UI host | stable while idle |
| Process private/working set | OS | flat at idle |
| History entries/bytes, queue depth | editor | bounded |
| Child processes, temp dirs, artifacts | runtime | released after stop |

### 3.3 Tests

- Idle 10 minutes: memory flat? frames idle? Continuous frames mean
  invalidation; growing memory means a leak.
- Click 100 buttons: world rebuilds? uploads? resident growth? UI paint per
  click?
- Empty scene 5 minutes: 60 FPS, target 60, no UI rebuilds.
- Open/close project 10 times: device, handles, threads and endpoints return to
  baseline.
- Play 10 times: child processes, temp dirs and artifacts released.
- Burst 40 commands: 40 responses, UI frames, bounded history.
- Resize and backend switch: old targets and resources released.

### 3.4 Isolation

- Disable subsystems one at a time and compare.
- `RAF_SCENE_PROFILE`, `RAF_AGB_TRACE_FRAME`, editor log.
- Native vs compatibility; debug vs release; validation off.
- Empty UI layer vs full; cursor/status/agent layer only.
- No shadows/textures/terrain; one texture; one packet.
- Capture a stack if CPU is pinned or the window hangs; inspect waits and locks.

### 3.5 Classify before fixing

| Symptom | Class | First check |
| --- | --- | --- |
| Flat GPU memory, high CPU | Invalidation/blocking | Frame requests, rebuilds, waits |
| Growing CPU private | Retained CPU cache/history/UI | Per-cache bytes/entries |
| Growing GPU resident | Textures/packets/staging/shadows/baked | Resident bytes, ledger |
| Rebuild every frame | Fingerprint/invalidation | Structure/content hash, paint revision |
| One long frame per action | Blocking/disk/decode/join | Timeline around the action |
| 1 FPS idle empty scene | Frame loop/present/focus | Target, frames requested, fences |

## 4. Fix patterns

### 4.1 GPU budgets and lifetime

- Every cache gets a byte budget, LRU and an entry cap; count-only caps are not
  memory safety.
- Retain textures across packet rebuilds; clear geometry only; free CPU
  payloads after prepare; one `Arc` per texture.
- Staging ring: reuse after the fence; one submit/fence per frame; defer over
  budget; never wait per patch.
- Shadow/baked/terrain slots: declared capacities; release on quality change;
  no silent quality drop.
- Device switch/loss: drop old resources, bump the generation, invalidate
  handles and log the event.
- Capability forwarding: every `supports_*`, budget setter and feature must be
  forwarded by `NativeBackend`; test parity.

### 4.2 CPU scene and commands

- One snapshot per packet/command; share it with history/undo through `Arc`.
- Trust the gateway `changed` flag; use `document_revision` for cheap change
  detection; do not serialize RON per command.
- Do not build per-node JSON maps per tool unless the command lacks a diff.
- Bound history by bytes; drop redo; prune.
- Command bridge: bounded packet drain, client timeout above the server budget,
  no unbounded backlog.

### 4.3 UI

- Frequent surfaces (cursor, status, diagnostics) live in their own layer and
  stay paint-only.
- Freeze the shell during pointer-owned gestures; publish one summary at commit.
- Avoid per-frame control seeding; throttle status; reserve text tracks.
- Bound atlas/image caches; reuse compiled paint lists; never rebuild layout for
  paint.

### 4.4 Textures and assets

- Async visible admission; keep the previous/placeholder texture; canonical
  path; budget; no inline decode.
- Prewarm at open; cap prefetch; dedupe; reject oversized; cooldown failures.
- UI image loader with bounded queues; no per-frame image decode.

### 4.5 Terrain and runtime

- Page/worker budgets; chunk reload; no reset/join per dab; one undo per stroke.
- Runtime/play/bake on workers; queued ticket; report on disk; the UI never
  waits.

### 4.6 Logs and artifacts

- Rotate and bound logs; no per-frame info; clean captures/temp dirs; bound
  agent artifacts.

## 5. AuraRafi failure classes (observed)

| Class | Symptom | Fix | Evidence |
| --- | --- | --- | --- |
| `patchable=false` | Camera/object moves rebuild | Forward capabilities | `RAF_SCENE_PROFILE` |
| Content vs structure hash | Overlay/instance churn | Correct hash | Fingerprint log |
| Overlay in world packet | Gizmo rebuilds world | Split overlay | `scene_changed` |
| UI packet per frame | Hover/stroke UI compile | Isolate layer/freeze | `paint_revisions` |
| Texture re-upload | Packet rebuild reuploads | Retain payloads/budget | `upload_bytes` |
| Fence per patch | Interactive hitch | Batch patches | Fence timings |
| 7x RON per command | Command freeze | One snapshot/fingerprint | Command timing |
| Unbounded undo | Memory growth | Arc + byte cap | History bytes |
| 120 s player on UI | Window hangs/provider drop | Worker/deferred | Play timing |
| Unbounded command drain | Burst freeze | Drain batch | Queue depth |
| Hidden/minimized 5 FPS | Apparent low FPS | Check focus/target | `target_fps` |
| Device loss/backends | Handles fail | Generation/rebuild | Logs |

## 6. Decision trees

### 6.1 Empty scene 1 FPS

Focus/target -> frames requested? -> UI rebuild? -> scene rebuild? ->
fence/wait? -> present/device? -> external.

### 6.2 Click freeze

Structural? -> controls? -> scene? -> disk/decode? -> command/history? ->
worker/fence?

### 6.3 Memory growth

Idle? clicks? projects? play? backend? -> identify the ledger -> fix the owner
-> verify flat.

### 6.4 Runtime open

Headless wait? player compile? save/load? device? agent stream?

## 7. Acceptance

- Idle empty scene: target 60, no continuous frames, flat memory for 10 minutes.
- Click: no world rebuild, bounded UI paint, flat caches.
- Burst: 40/40 responses, UI frames, bounded history.
- Play: UI responsive while the player runs; child released.
- Backend switch/resize: old resources released.
- Same project/quality before and after; p50/p95/p99 plus counters; no silent
  quality drop.

## 8. Red flags

- `clear()` or texture payload clearing on a retained rebuild.
- `wait`/fence per patch; `join`, disk or decode in the redraw.
- Full-scene RON hash per command; per-node JSON maps per tool.
- Count-only caches; unbounded snapshot vectors; atlas/image growth.
- Per-frame text/controls/status; structural rebuild for diagnostics.
- Hidden window measured as FPS; benchmark or cached canvas presented as FPS.
- "It is the GPU API" without counters; rewriting the backend before isolating.

## 9. Useful paths and commands

- `crates/raf_agb/src/{device.rs,product.rs,backends/**}`
- `crates/raf_render/src/{scene_renderer.rs,ApiGraphicBasic/**}`
- `crates/raf_editor/src/{scene_history.rs,native_editor_runtime.rs,native_attached_executor.rs,native_workbench/**,agent_executor/**}`
- `crates/raf_assets/src/{ingress.rs,terrain/**}`
- `crates/raf_runtime/src/terrain/**`, `crates/raf_player/src/**`
- `docs/RENDERER.md`, `.ai/APIGRAPHICBASIC.md`, `docs/AGB_MIGRATION.md`,
  `docs/RAF_UI.md`, `docs/EDITOR_RAFUI.md`
- `.ai/skills/raf-performance-optimization/SKILL.md`
- `raf perf --window N --json`, `raf benchmark`, `raf attach command
  performance.stats`
- `RAF_SCENE_PROFILE=1`, `RAF_AGB_TRACE_FRAME=1`
- Editor log: `%LOCALAPPDATA%\AuraRafi\logs\editor.log`

## 10. Investigation worksheet

1. Repro: project, scene, action, expected vs actual.
2. Baseline: backend, target, focus, quality, counters.
3. Isolate: subsystem/backend/quality; empty scene.
4. Classify: invalidation, lifetime, budget, sync, capability, blocking,
   presentation, external.
5. Fix at the owner; keep quality.
6. Verify before/after with the same fixture and counters.
7. Add a guard/test; document the remaining limit.

## 11. Closing rule

A memory fix must name the ledger that was leaking or the transient allocation
that was removed. A performance fix must name the frame-path work that stopped.
No vibes, no API blame, no silent quality reduction.