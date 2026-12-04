---
name: raf-performance-optimization
description: >-
  Use when diagnosing or fixing AuraRafi frame drops, stutter, hitches, low FPS,
  interaction lag, terrain sculpt lag, texture upload stalls, retained-packet
  rebuilds, or UI resubmission. Requires real-frame evidence and preserves
  authored quality.
---

# Raf Performance Optimization

Use this skill for any frame-time, stutter, hitch, sculpt, texture, upload,
retained-packet or UI-resubmission work. The goal is not to add threads; the
goal is to find the blocking path and remove it without degrading authored
quality.

## 0. Prime directive

1. Measure the real path first. A successful compile, a microbenchmark, a
   `CAP` estimate or a benchmark lane that bypasses normal pacing is not
   evidence.
2. Optimize the identified blocking path. Do not add a render thread, a queue
   or a blanket rebuild as a substitute for diagnosis.
3. Preserve the authored/max settings. Any adaptive reduction must be explicit,
   reported and measured. Never make a benchmark look better by silently
   lowering quality.
4. Do not touch unrelated failures. Other agents may be working in parallel.

## 1. Evidence contract

Before and after the change, measure the same project, the same quality and the
same target FPS. The window must be focused and visible; a background ceiling
is not a rendering result.

Record at least:

- presented FPS and target FPS (the target is not the presented rate);
- p50, p95 and p99 frame time, CPU time and GPU time when available;
- scene packet rebuilds and `prepare_ms`;
- UI packet rebuilds, paint revisions and workbench region resubmissions;
- upload bytes, deferred/rejected uploads and resident bytes;
- draw calls, shadow draws and filter passes;
- the exact user action (idle, camera orbit, object transform, sculpt, open,
  restore);
- long-frame cause, not only the number.

Never quote `CAP` as FPS. Never use a benchmark run whose camera is static and
whose canvas is cached as proof of scene throughput. Verify that the camera or
object actually moved, e.g. by a scene fingerprint or transform change.

For terrain/sculpt, profile four cases separately:

1. entering sculpt mode (Ctrl+T);
2. moving the pointer without pressing;
3. one sculpt stroke;
4. loading a heavy texture or asset.

A camera-flight measurement does not describe sculpt. They are different paths.

## 2. Frame-path map

The normal editor frame is orchestrated by one main thread:

```text
input -> UI/domain sync -> scene build -> product packet prepare
      -> compose/draw -> submit -> present
```

- The graphics device has a single owner. Do not move native device objects to
  another thread without moving ownership and synchronization with them.
- The GPU driver has internal threads; the app does not choose a GPU thread
  count. The product path uses one graphics queue.
- Workers are per service/job, not a global render pool. Terrain page sources
  use two workers per terrain node; bake, navigation, terrain authoring,
  electronics and agent services use persistent workers; previews and media may
  spawn per request.
- The frame scheduler is event-driven. Idle does not burn a core.

The main thread must not perform disk scans, manifest/page-size reads, texture
decode, terrain sculpt, worker `join`, fence/`wait`, or over-budget uploads.

## 3. Triage tree

### 3.1 Is the target actually 60?

Check `target_fps`, `requested_target_fps`, focus and suspension first. A
focused editor at 60 that presents 5 is a pacing/focus problem, not a renderer
problem. A minimized window suspends frames; that is expected.

### 3.2 Is the world packet rebuilding?

Look for `scene_changed=true`, `prepare_ms` in the hundreds of ms, and
`product_packet_rebuilds=1`. Inspect:

- `CanvasFingerprint` / `SceneFingerprint` in
  `crates/raf_render/src/ApiGraphicBasic/editor_compositor/compose.rs`;
- `content_hash`, `structure_hash`, `packet_content_hash` and
  `packet_structure_hash` in
  `crates/raf_render/src/ApiGraphicBasic/command_list.rs`;
- `patchable` in the layered composition profile.

If `patchable=false`, find out why before changing hashes. It is the AND of
instance patches and mesh patches. A missing capability or a false wrapper
default disables the better instance path for every object transform.

### 3.3 Is the overlay invalidating the world?

Gizmos, selection outlines, brush cursors, camera helpers, grids and
screen-space gizmo triangles are transient overlays. They must not be part of
the world packet's structure hash. They belong in a separate overlay packet,
cached by an overlay state hash (positions, colors, widths, flags, screen
points, grid parameters and canvas rect).

### 3.4 Is the UI rebuilding?

A workbench rebuild while moving the mouse, dragging a gizmo or sculpting is a
UI invalidation problem, not a scene problem. Check:

- `surface_changed` in
  `crates/raf_editor/src/native_workbench/sync.rs`;
- selected-node fingerprint and inspector seeding during drags;
- status/FPS text rebuilding the retained workbench;
- paint revisions and region submission bytes.

Diagnostics must be paint-only. Freeze structural sync and inspector seeding
during camera/gizmo/sculpt gestures; update on settle. Give fixed diagnostics a
fixed or reserved track.

### 3.5 Is the main thread blocking?

Search the redraw path for:

- `refresh()`, manifest or page-size scans;
- `join()` on workers;
- synchronous `terrain.sculpt` or preview restart;
- `patch` followed by a blocking `wait`/fence;
- texture decode or upload in the frame;
- an upload over budget that triggers a packet rebuild.

These are frame stalls even if the GPU is idle.

### 3.6 Is the GPU the limit?

If CPU time is small and frame time is large, inspect draw calls, shadow map,
filter passes, overdraw and texture bandwidth. More CPU threads will not fix a
GPU-bound frame. Measure before changing architecture.

### 3.7 Is a worker contending?

Check bounded queues, priorities, locks and starvation. Interactive brush work
must outrank thumbnails and background jobs. A worker that waits on a lock held
by the frame thread can look like a main-thread stall.

### 3.8 Is the CLI/MCP/agent command bridge blocking?

Measure a single command and a burst. The bridge already owns listener and
client threads; the risk is the main thread:

- A command must not serialize the whole scene several times for fingerprints
  or diffs. One snapshot and one final fingerprint per packet is the budget.
- Drain a bounded packet per frame and requeue the rest; never execute an
  unbounded backlog in one turn.
- The client read timeout must exceed the server command budget. A 5 s client
  against a 120 s editor turns a busy command into a reported transport crash.
- A burst of 40 mutations must return 40 responses, with no dropped commands and
  no unbounded frame.

## 4. Retained packet invariants

- Camera view/projection and light view/projection are frame uniforms, not
  packet topology.
- Instance transforms and colors travel through instance patches.
- Mesh edits travel through mesh-slot patches when supported; otherwise use the
  documented fallback, not a silent rebuild.
- Shadow caster membership must be stable and camera-independent; the real
  shadow projection remains a frame uniform with its own depth key.
- The retained packet identity must exclude transient overlays. Use a stable
  content/topology key for the world and a separate overlay key.
- Do not clear shared texture payloads on every rebuild. Use
  `clear_geometry_keep_textures`-style resets and retain CPU payloads; clear
  them only on a project or device reset.
- The native backend's texture-cache budget must reach the real backend. A
  wrapper that drops it makes the cache operate without the configured budget.

## 5. Known AuraRafi failure classes

### 5.1 Native capability forwarding

`NativeBackend` must forward the full `Backend` surface. Historically it
forwarded instance patches but not mesh patches, so `patchable` stayed false
and every object move rebuilt the world packet. It also missed the texture-cache
budget, HDR, local shadows and baked lighting.

Checklist:

- compare every `Backend` method with the wrapper implementation;
- a default `false`/no-op is allowed only when explicitly documented;
- add a parity regression for forwarding changes;
- confirm `patchable=true` in the live layered profile after the fix.

### 5.2 Content hash vs structure hash

`content_hash` includes mesh instance transforms. `structure_hash` excludes
them. When patchable, the scene fingerprint must use the structure/topology
hash. Otherwise a transform looks like new topology and forces a full rebuild.

### 5.3 Overlays in the world packet

Line/grid/screen-triangle commands record positions in the command list. If they
are in the world packet, moving a gizmo, selection outline or brush cursor
changes the structure hash. Split them and cache by overlay state.

### 5.4 UI structural rebuild

A selected-node fingerprint, inspector value or status text must not rebuild the
whole workbench during interaction. Freeze structural sync during drags; update
the paint-only readout; patch the inspector when it settles.

A paint-only change is not free: one host owns one paint revision, so changing
one text value recompiles that host's whole draw list. During a sculpt stroke the
main workbench paint revision advanced four times per frame from interaction,
control and text-atlas causes, costing 25-50 ms of UI compile per frame with no
structural change. Keep pointer-rate cursor and diagnostic text in their own
retained layer, and freeze the shell for the duration of a pointer-owned stroke.
The measured stroke UI cost dropped to 4-10 ms and the median frame to ~17 ms.

### 5.5 Command bursts and snapshots

A 199-entity scene showed the failure clearly: every attached mutation cloned
the scene twice, serialized it to RON five times for fingerprints and built a
per-node JSON map for the diff. A 40-command burst froze the main thread and
pushed memory churn toward a crash.

Rules:

- Take one before snapshot per command, share it with the editor history and the
  attached undo token through an `Arc`, and do not clone it again.
- Trust the command gateway's `changed` flag. Reserve expensive fingerprints
  for save/dirty identity, once per packet, not per command.
- Keep the command-provided diff; do not rebuild a second full-scene diff to
  decorate the response.
- Drain four commands per frame by default and requeue the rest with a wakeup.
- Bound the history by count and, when a byte estimate is available, by memory.

### 5.6 Runtime play and headless captures

A bounded player run is a child process with shader compilation, asset decode
and a wait of up to 120 s. Never run it on the frame thread:

- Attached CLI/MCP: hand the job to a runtime worker and send the response from
  that worker. The client may wait; the editor must keep presenting.
- Internal agent: return `queued` with the job id and output directory, write
  the report when the player finishes, and let `runtime.state` expose it.
- While a capture runs, `raf perf` must answer in well under a second and the
  window must respond to input. A 10 s player run is not a 10 s editor freeze.

### 5.7 Texture and upload stalls

A packet replacement that re-uploads static textures is not a texture decode
problem. Retain payloads, forward the cache budget, and patch only changed
ranges. If a patch exceeds the per-frame upload budget, defer it and keep the
resident scene; do not rebuild the packet.

## 6. Terrain sculpt playbook

Use this when entering sculpt mode, moving the brush or dragging a stroke
stutters.

### 6.1 Entering Ctrl+T

Do not scan the manifest or every page size in the redraw. Show the cached
terrain summary immediately. Refresh sizes and page metadata on a worker and
publish the result when ready. Entering the mode must not wait for disk I/O.

### 6.2 Hovering the brush

The cursor is a transient overlay. Compute its impact on the current terrain
snapshot; update only the cursor overlay. Do not bump toolbar/workbench revision
for every pointer move. If the cursor changes appearance, keep it paint-only or
in the overlay packet.

### 6.3 Sculpting a stroke

- Queue ordered brush samples to a terrain worker.
- Coalesce samples per stroke and per page; do not carve if the stroke is
  cancelled or superseded.
- Publish only the modified chunks (mesh, normals, collision).
- Keep the previous preview visible until the new chunk patch is ready.
- Preserve one undo entry per stroke, not per sample.
- Move persistence and worker shutdown out of the redraw.
- Never `join` the previous terrain workers in the frame.
- Freeze the retained shell while the pointer owns the stroke. Seeding brush
  X/Z drafts and letting interaction/tooltip/atlas revisions advance recompiled
  the whole workbench UI packet on every dab.
- Publish one operation summary and one undo entry when the stroke commits, not
  per dab. The 3D preview and the cursor layer already show live feedback.
- Expect one catch-up frame after release (commit summary + shell sync). Read
  p50 separately from that p95 outlier.

A local stroke must not rebuild the world packet. It should update the terrain
chunk and the overlay only.

### 6.4 GPU terrain patches

- Batch copies under a per-frame budget.
- Reuse staging after the GPU fence completes; do not allocate per stroke.
- If the budget is full, defer the patch and keep the resident scene.
- Do not wait for the copy at the end of every patch in the interactive path.
- Do not rebuild the scene when a patch is oversized; queue or split it.

## 7. Async upload and texture playbook

- Decode on a worker; keep the resident/placeholder texture until the decode is
  ready.
- Upload through a staged, budgeted path; record bytes and rejections.
- Reuse staging buffers after GPU completion; a ring of two or three is usually
  enough for interactive work.
- Defer over-budget uploads to the next frame; never rebuild the world packet to
  make room.
- Protect the texture cache budget across packet replacement; retain shared
  payloads.
- A texture appearing late is better than a frame stall.

## 8. UI and overlay playbook

- FPS, status, cursor and diagnostics are paint-only. They never change the
  structural revision of a heavy surface.
- Use a fixed or reserved track for changing text; avoid resizing the layout
  every second.
- During a camera, gizmo or sculpt gesture, freeze:
  - inspector seeding;
  - selected-node structural invalidation;
  - status/workbench structural rebuilds;
  - control-text seeding (brush X/Z, counters) and the workbench sync itself
    when the pointer is captured by a canvas gesture.
- Update the inspector and status when the gesture settles.
- Give the brush cursor its own retained overlay, invalidated by pointer,
  camera and terrain changes, not by the workbench.
- Do not route the brush overlay through the whole workbench surface.
- One host has one paint revision: any frequently changing text or interaction
  state in a heavy host must move to its own layer or be frozen.

## 9. Threading policy

- Keep the graphics device under one owner. Native device/queue/surface
  objects are thread-affine; moving them requires moving ownership and
  synchronization, not a bare `thread::spawn`.
- Main thread: input, camera, UI, presentation.
- Workers: terrain page loading, sculpt chunk work, asset decode, bake,
  navigation and other heavy jobs.
- Use one or two interactive workers first. Prioritize brush/sculpt over
  thumbnails and background jobs. Use bounded queues and generation/cancel
  tokens.
- A render thread is a later step, only when profiling shows submission or
  presentation contending with input/UI. It is not a safety blanket.
- For stall detection, use a watchdog/heartbeat; do not duplicate the renderer.

## 10. Acceptance checklist

- [ ] Same project and quality before/after.
- [ ] Focused window and correct target recorded.
- [ ] p50/p95/p99, CPU/GPU, rebuilds and uploads recorded.
- [ ] The camera or object actually moved; the measurement is not cached.
- [ ] A local sculpt stroke does not rebuild the world packet.
- [ ] The brush cursor responds while persistence runs.
- [ ] No silent quality reduction.
- [ ] `patchable=true` on a patched backend; capability parity covered.
- [ ] Overlay is cached when its payload is unchanged.
- [ ] UI structural rebuilds are zero during the gesture.
- [ ] The main workbench paint revision stays stable for the duration of a
  pointer-owned stroke; only the cursor layer advances.
- [ ] A 40-command CLI/MCP burst returns 40 responses, keeps the UI serving
  frames, and does not allocate one full-scene snapshot per fingerprint.
- [ ] Over-budget uploads are deferred, not rebuilt/blocked.
- [ ] Targeted tests in the owning crate; no unrelated fixes.
- [ ] Remaining limitations reported with evidence.

## 11. Red flags

- `scene_changed=true` on a transform, camera or overlay-only change.
- `patchable=false` on a backend that reports patch support.
- `prepare_ms` in the hundreds of milliseconds during interaction.
- `clear()` / `texture_payloads.clear()` on a retained rebuild.
- A packet replace/draw that calls `wait`/fence per frame.
- `join()` or disk I/O in the redraw.
- FPS/status/inspector changing structural revisions every frame.
- A benchmark lane, cached canvas or `CAP` number presented as FPS.
- Silent reduction of shadow resolution, distance, texture quality or geometry
  detail to make a measurement pass.

## 12. Useful paths

- `crates/raf_agb/src/backends/native.rs` — capability forwarding.
- `crates/raf_agb/src/device.rs` — backend trait, budgets, patches.
- `crates/raf_agb/src/backends/vulkan/patch.rs` — Vulkan patch copy/wait.
- `crates/raf_agb/src/backends/vulkan/memory.rs` — staging/barriers.
- `crates/raf_agb/src/backends/dx12.rs` — DX12 heaps/queue.
- `crates/raf_render/src/ApiGraphicBasic/editor_compositor/compose.rs` —
  scene/UI/overlay fingerprints, `patchable`, layer composition.
- `crates/raf_render/src/ApiGraphicBasic/command_list.rs` — content,
  structure and overlay hashes.
- `crates/raf_render/src/ApiGraphicBasic/product_composition.rs` — retained
  packets, texture payloads, overlay builder, patches.
- `crates/raf_render/src/ApiGraphicBasic/asset_ingress.rs` — texture ingress.
- `crates/raf_editor/src/native_workbench/sync.rs` — workbench invalidation.
- `crates/raf_editor/src/native_workbench_terrain.rs` — brush cursor.
- `crates/raf_editor/src/terrain_panel.rs` and
  `crates/raf_editor/src/terrain_job.rs` — sculpt/terrain actions.
- `crates/raf_editor/src/panels/viewport_controller.rs` — preview restart.
- `crates/raf_assets/src/terrain/stream.rs` — terrain page workers/join.
- `crates/raf_agb/src/frame_scheduler.rs` — focus/background/suspension.
- `crates/raf_editor/src/native_application/presentation.rs` — redraw,
  warmup and interaction freeze.
- `crates/raf_core/src/performance.rs` and
  `crates/raf_editor/src/performance_telemetry.rs` — evidence shape.
