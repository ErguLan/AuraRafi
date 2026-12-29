# Local Game Runtime

Status: local implementation present; native acceptance and measured
performance remain separate gates.

## Runtime shell and inline console pass (2026-12-03)

The separate runtime window now uses one graphite shell instead of a fixed
toolbar. The full shell reserves 40 logical pixels, shows project, phase, camera
mode, transport, live metrics and console access, and owns drag, minimize,
maximize and close because the window is borderless and resizable from loading.
A compact pill can replace the full shell; expanding returns to the same state.

Transport has one primary control in one slot: Play, Pause, Resume, Cancel while
preparing, or Retry after failure. Step is available only while paused and Stop
is separate. The editor application bar renders the same transport contract.

The inline console is a view over the existing bounded runtime diagnostics, not a
new logging pipeline. It opens as a bottom drawer or a one-line strip, filters by
All / Scripts / Errors, and shares the same `RuntimeDiagnostic` stream with the
editor Console (which gains a Scripts filter). Script output now supports
`print`, `log`, `warn` and `error`; entries carry the authored script path and
lifecycle hook. The console opens on the first error and shows an error banner
when the user closes it. The log is capped at 256 entries with a per-message byte
limit.

Loading keeps the project, stage, active path, progress, recent stages, elapsed
time, slow notice, failure, retry and cancel. It uses a responsive centered card
and a minimal window strip, with no fixed 620x500 card or fixed status widths.

No runtime write to the authored scene, second renderer, second log model or
camera fallback is introduced by this pass. Compilation and native visual
acceptance are reported separately; the presence of source code is not evidence
that the window was observed.

Verification for this pass:

- `cargo check -p raf_player --tests` passed. Warnings reported by dependency
  crates were pre-existing and were not modified here.
- `cargo test -p raf_player --lib` passed 18/18. The run covers the shell
  transport matrix, compact pill actions, inline console filters, bounded log
  behavior, loading state and EN/ES runtime key presence.
- `cargo test -p raf_runtime --lib` passed 121 tests with one ignored
  project-dependent physics test. The structured diagnostic path is covered by
  the existing world and node tests.
- `cargo test -p raf_script --lib` passed 39/39, covering the Rhai host,
  lifecycle, references and bounded execution. A pre-existing duplicated
  `#[test]` attribute warning remains in the test module and was not touched.
- Locale JSON parses with 4217 keys in EN and ES and no missing key on either
  side. Focused tests cover the shell transport, compact pill, console filters,
  bounded log behavior and runtime key presence. The menu, loading window and theme-aware
  chrome compile through the same surface builders but have no native visual
  test. No test opens a native window.
- Native visual check covered the Running shell after rebuilding the separate
  player: the borderless window, project/status/3D label, transport, FPS/frame
  time/elapsed, console/compact/menu and window controls were observed. Loading,
  paused, failed, compact and console-open states remain unverified visually.
- The editor library check passed for the console and game-runtime surfaces
  touched here. A later full editor check was blocked by unrelated concurrent
  errors in `agent_executor/tool_pack.rs`, `native_attached_executor.rs` and
  `native_workbench_input/routing.rs`; those files were not modified or
  repaired by this pass.

## Runtime services source pass (2026-10-18)

Input axes/raw motion/cursor leasing, filtered AABB queries, configurable typed
progress storage, optional autosave and candidate-based saved-world transitions
are connected in source. Project Settings and Nodes expose these services in
EN/ES. See [Runtime Services](RUNTIME_SERVICES.md) for ownership, guarantees,
limits and the optional Rhai example. No dependency/toolchain, engine executable,
game export, animation, audio expansion or online transport is added by this pass.
Focused verification results are recorded separately; native acceptance is not
inferred from source implementation.

Verification checkpoint (2026-10-19): formatting of the 32 explicitly selected
runtime/service and integration modules completed. Locale JSON and 152 relevant
EN/ES presentation, pin and property keys passed static validation. Scoped
`git diff --check` passed with Windows CRLF-aware whitespace handling.

`cargo test --offline --locked -p raf_runtime -p raf_script -p raf_nodes --lib runtime_services_`
stopped before compilation because opening `target_gnu/debug/.cargo-lock`
returned access denied (OS error 5). Four focused regressions are written but
not reported executed. No permission repair, alternate target, engine executable
build/run or dependency download was attempted. Integration type checking and
native-window acceptance remain unverified; parallel authoring/renderer/CAD
changes were not repaired by this pass.

## Physics scripting checkpoint (2026-10-06)

The composable behavior/reference checkpoint is documented in
[Behavior Runtime](BEHAVIOR_RUNTIME.md): user parameters/capabilities,
bounded queries, update intervals/subscriptions, structured events, seven
new shared-API Nodes and opt-in Hierarchy script-link projection. None of
these additions assert native acceptance or online support. No engine executable
build/export or temporary Cargo target is authorized for this pass.

Validation for this checkpoint: formatting completed; locale JSON parsing,
48 relevant EN/ES keys and `git diff --check` passed. The focused command
`cargo test --offline --locked -p raf_script -p raf_nodes --lib behavior_`
failed before compilation because `target_gnu/debug/.cargo-lock` returned
access denied (OS error 5). Eight focused regressions are present across
behavior integration/examples/scheduling, reference analysis, Nodes and
virtual Hierarchy rows, but none is reported executed in this checkpoint.
No permission repair, alternate target, engine executable build or native
Play activation was performed. A native save-to-link/row-activation smoke
test and compilation remain required before acceptance.

Shared physics controls and collision/trigger callbacks are implemented in
focused Host API, adapter, integration, response and contact-history modules.
The catalog adds 14 physics/control/event Nodes with bilingual labels, plus
an optional `examples/runtime/physics_body.rhai` asset. Five focused regressions
cover lifecycle/deletion, floors/parents/initial overlap, contact budgets,
Rhai/Nodes dispatch and catalog translation/compilation.

`cargo test --offline -p raf_runtime -p raf_nodes --lib physics_` was blocked
before compilation by access denied (OS error 5) on
`target_gnu/debug/.cargo-lock`. Tests are present but their execution is not
claimed. No alternate target, permission change, engine executable build or
native Play activation was performed. The user's report establishes that
the runtime now displays the authored scene through its camera; physics,
window-mode lifecycle, audio and resource acceptance remain separate.

## Verification checkpoint (2026-10-03)

- `cargo test --offline -p raf_script -p raf_nodes -p raf_runtime --lib`:
  passed, 28 tests (12 scripting, 7 Nodes, 9 runtime). Covers camera activation,
  Parts with cameras, lenses, safe hierarchy changes, late-update after physics,
  follow/switch/missing targets, actual example scripts, graph flow/Delay and
  bounded failure without mutating the authoring scene.
- Focused editor camera tests: 10 passed. Hierarchy semantic icons: 1 passed.
  Nodes catalog: 2 passed, including all 22 new node labels, pins and properties
  in EN/ES. The catalog camera test also appears in the camera-filtered run.
- Core camera observation/diff test: 1 passed. UI icon identity: 2 passed.
  Renderer image/cache/budget tests: 8 passed. Player controls: 1 passed.
  These runs cover 52 distinct tests; repeated runs are not counted twice.
- `cargo check --offline -p raf_player -p raf_editor --tests`: passed.
  The older Electronics compilation blockers below are historical; no
  unrelated Electronics repairs were made in this camera pass.
- Command/locale JSON parsing, `git diff --check` and C++ example syntax check:
  passed. The C++ file is a contract sketch, not a shipping engine SDK.
- Main executable build: cancelled at the user's request. No executable
  delivery is claimed; further validation must stay minimal and focused.
- No native Play/Stop/window-mode visual acceptance, real audio-output check
  or whole-machine resource measurement is claimed.

Historical pass artifacts were kept outside the repository; only this
verification summary is retained. The `target_gnu/` directory was not modified
or launched.

## Verification checkpoint (2026-10-02)

- `cargo test --offline -p raf_script -p raf_runtime --lib`: passed, 14 tests
  (9 scripting, 5 runtime). Covers owner/scope isolation, real hook parsing,
  cancellation/operation bounds, invalid handles, reload recovery, exact-root
  confinement, simulation controls, input edges, missing camera and secret-free
  snapshot serialization.
- `cargo check --offline -p raf_player --tests`: passed. Player controls tests
  compile; this check does not execute them or open native windows.
- Command catalog and both locale JSON files parse successfully.
- `git diff --check`: passed.
- Full editor integration check remains blocked by seven concurrent
  Electronics-related errors: an incomplete `ComponentDrag` initializer,
  fingerprint function shadowing, analysis-title borrowing and Electronics
  save-handler borrow conflicts. These unrelated changes were preserved.
  No complete editor build, native Play/Stop smoke test, real audio output or
  combined-resource measurement is claimed at this checkpoint.

Historical validation artifacts were isolated outside the repository; existing
`target_gnu/` permissions were not changed.

This feature follows `Agent.md`, `SCRIPTING_INTERNALS.md`, `EDITOR_RAFUI.md`,
`RAF_UI.md`, and `APIGRAPHICBASIC.md`. It does not introduce another renderer,
UI toolkit, scene format, or editor mutation path.

## Authorized delivery

- A renderer-independent runtime core with an isolated scene snapshot.
- Rhai first: compile shared code once, independent owner/state per attachment,
  real validation, bounded execution/logs, lifecycle, and safe missing handles.
- A lightweight local player rather than a second editor initialization.
- Play, Pause, Step and Stop backed by confirmed lifecycle state.
- Reuse the existing startup loading visual, replacing tips with real work
  progress; present it before the game in either launch mode.
- Explicit runtime camera and input ownership. No implicit player, controller,
  camera binding, or modification of the authoring document.
- Launch/resource preferences through existing Settings contracts, bilingual
  text, local-console controls, and no automatic Agent/attached activation.
- Same-window and separate-window execution reuse the same runtime logic.
- Bounded repeated sessions, cancellation, diagnostics and resource cleanup.
- Only focused minimal tests after implementation; native-window validation
  is a separate acceptance gate and is not inferred from unit tests.

## Expansion boundaries

Server networking, WASM, native plugins and advanced
render effects remain later milestones from the approved proposal. Keep the
core independent of windows/editor state so a future headless server can use
it. Never advertise these reserved capabilities as active controls.

Camera and supported graph-to-Rhai execution are implemented in the
2026-10-03 pass; see [Camera Runtime](CAMERA_RUNTIME.md). The checkpoint above
is historical, not validation of this newer implementation.

## Local usage and explicit limits

Game projects expose native Play/Pause/Step/Stop in the top bar. Configure
Settings -> Runtime for separate-window (default) or same-window launch,
1-4 simultaneous instances, window size, FPS, hot reload, diagnostics and
script error policy. Project Settings -> Runtime selects the startup session,
active camera, fixed frequency, entity limit and bounded JSON input actions.
"Use selected object" adds a default game camera through scene history;
clearing the reference does not delete the object. No automatic character,
controller, camera or authored HUD is injected. No camera shows a diagnostic;
scripts still run if present. Stop discards the snapshot, never saves it.

Play launches an already-built runtime executable with `--runtime`; it never
invokes Cargo. The standalone `aurarafi-player` binary accepts a runtime
manifest directly. Editor Play uses the sibling binary when it ships beside
the editor and keeps the embedded route for development.
The splash is the exact shared startup document. Its text reports real
preparation stages and completed/total compilation work, not fictional timing
or a fabricated percentage for disk/UI initialization. Escape cancels.

Rhai globals persist independently per attachment. `self_node()` is explicit;
missing/ambiguous/deleted/cross-instance handles fail safely. Public hooks are
validated from the AST. `on_update(dt)`, `on_fixed_update(dt)` and the
post-physics `on_late_update(dt)` run at the configured fixed frequency
(15-120 Hz), at most four catch-up ticks per
display iteration. Step executes exactly one tick while remaining paused.
Error pause aborts remaining hooks, but does not roll back mutations already
performed earlier in that tick. A failed hot reload keeps the previous code;
successful reload preserves scope and does not rerun top-level initialization.
Additions to global initialization require Stop/Play. Script-generated events
and authored UI events use `on_event(name, value)`; they cannot execute editor
commands. Event queues, logs, source size, operations and deadlines are bounded.

Local physics provides basic and advanced modes with a shared spatial tree,
oriented box collision, collision and sensor events, and an explicit capsule
controller. Advanced mode adds rigid-body impulses, angular motion, materials,
collision filters, compound colliders, joints and swept sensor events. See
[Physics Runtime](PHYSICS_RUNTIME.md) for API, budgets and supported shapes.
Windows audio initially supports PCM 16-bit mono/stereo WAV files only, with
four voices and 8 MiB per clip. Other formats/platforms report unsupported
output. Stop/focus-pause release or pause the relevant playback resources.

Screen-space authored UI is supported; camera-space UI requires an explicit
binding to an authored camera; it is visible/interactive only while that
camera is active, including script-driven switches. World-space UI is rejected rather than
rendered incorrectly. Base-color texture/geometry policies and world-region
visibility use the existing renderer. Advanced effect presets, legacy software
depth controls and LOD bias are not newly activated. Internal render output is
capped at 1920x1080 (960x540 for explicit CPU-only), preserves aspect ratio and
uses the existing dynamic-resolution controller with measured CPU frame cost.
Static/paused sessions poll at 4 Hz; active display rate is configurable and
input-triggered presentation is capped. These are budgets, not measured
whole-machine RAM/CPU/GPU guarantees.

## Headless capture and streaming

`aurarafi-player` can run without a window and without a Winit event loop:

```bash
aurarafi-player --headless \
  --manifest examples/headless/project/runtime.ron \
  --frames 3 --size 640x360 \
  --out /tmp/rafi-headless \
  --report /tmp/rafi-headless/report.json
```

Each frame is written as PNG and the report includes backend, camera readiness,
phase, fixed ticks, tick/render/capture timings and a content hash. Input can be
scripted with `--input` (JSON keyed by frame). The capture contains the game and
its authored UI, never the local Player toolbar.

Attached Agent/CLI/MCP clients reach the same path through `runtime.capture`.
It snapshots the live authoring scene, writes the runtime manifest under the
requested project-relative output directory, invokes the dedicated
`aurarafi-player --headless` binary, and returns the PNG frames plus the report.
If no player binary is installed beside the editor, set `AURARAFI_PLAYER` to an
explicit executable; the editor executable is not used for headless capture
because it has no `--headless` entry point.

`runtime.state` reads the newest report at
`.aura_rafi/agent_artifacts/runtime-last.json` and the live editor runtime
status when one exists. It reports fixed ticks, entity count, active camera,
script errors, budget and camera readiness without starting a process.
`runtime.play`, `runtime.step`, `runtime.pause` and `runtime.stop` require
`confirm=true`; headless is the default. A bounded headless play (30 frames by
default) and step (1 frame) return the same frames/report. Pause and stop only
control a live runtime (`headless=false`); no persistent headless process is
invented. The manual top-bar Play controls are unchanged.

The same host can serve one authenticated client:

```bash
aurarafi-player --stream 127.0.0.1:9400 \
  --manifest examples/headless/project/runtime.ron \
  --stream-token "$RAFI_TOKEN" \
  --size 1280x720 --stream-fps 30 --idle-timeout 60
```

It does not render while no client is connected. The self-made transport uses
length-prefixed binary frames, a token handshake and authoritative input
snapshots; the report records sent/dropped frames, bytes and input latency
p50/p95. `--stream` and `--headless` are mutually exclusive. ### Pilot Play lane

Pilot Play reuses that authenticated streaming host instead of opening a
second runtime. The editor snapshots the authored scene (and session camera and
UI document reference) to `.aura_rafi/pilot/play-runtime.ron`, launches
`aurarafi-player --stream 127.0.0.1:<ephemeral>` at 640×360 and 14 stream fps,
and connects as the single authenticated client with a random per-session token.

- The latest RGBA video frame becomes the editor viewport **Stage** through
  the existing CPU canvas layer; older frames are dropped, never queued.
- `pilot_play_input` tool calls map to bounded fixed-tick input horizons
  (0–120 ticks, 8 s hard cap). The host resends the held state at 25 Hz and
  sends one neutral snapshot when the horizon expires, a call releases it or
  the user takes over. Key names map to canonical engine keys; digits, letters,
  arrows, Space/Enter/Escape/Tab and Shift/Control/Alt/Command modifiers are
  supported.
- **Take control** feeds the editor's own input snapshot (keys, buttons,
  modifiers, pointer mapped into stream coordinates, pointer delta and wheel)
  into the same lane; **Release** returns control to Pilot and releases held
  keys immediately.
- Switching away from Play, switching projects or closing the editor sends
  `Bye`, waits briefly, then terminates the player child. The authored scene
  is never mutated; Play runs only on the manifest snapshot. Logs, the runtime
  manifest and the optional stream report stay under `.aura_rafi/pilot/`.

See
[Cloud Streaming](CLOUD_STREAMING.md) for the protocol and deployment details.

## Acceptance gates

1. Two owners using one Rhai asset preserve independent state.
2. Missing/deleted/cross-instance references cannot address a different object.
3. Parse errors, wrong hook signatures, loops, cancellation and log floods have
   bounded diagnostics and recovery.
4. Play uses unsaved authoring state without writing runtime changes back.
5. Loading progress follows completed preparation; no Cargo invocation on Play.
6. Pause stops simulation time, Step performs one fixed tick, Stop cleans up.
7. No character or camera produces explicit empty/diagnostic behavior.
8. Repeated Play/Stop, resize, focus changes and window close do not leak state.
9. Settings actions reach the actual runtime consumer.
10. Combined editor/player resource use and live GPU presentation are measured
    before making low-resource or visual-success claims.

## Runtime capture filters, session selection and script profile

`runtime.capture` (CLI `raf capture runtime`) accepts `session` (session id or
name; defaults to active/startup), `timeout_seconds` (30..=7200; default scales
with frames and never below 120 s), `detail=full|compact`, `query`/`entity`,
`entity_limit`, `variable_limit` and `out` (project-relative). The headless
report now includes `script_profile`: cumulative calls, total/avg/max
milliseconds per script path and hook. Script failures are isolated: a failing
or over-budget hook logs once and continues next tick; the runtime keeps
running with the default `DisableScript` error policy. The report also exposes
`layered_frames`, `layers`, `scene_packet_revision` and
`ui_packet_revision` so retained packet reuse can be verified without
profiling logs. The CLI `raf capture runtime` accepts `--entity` in addition
to `--query`, `--detail`, `--entity-limit` and `--variable-limit`.
Observation snapshots list drawable primitives; `Empty` logic/marker nodes are
omitted from `gameplay.entities` (use `scene.query` for those).
