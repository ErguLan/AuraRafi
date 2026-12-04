---
name: raf-runtime-verify
description: Use when an AuraRafi Game project needs runtime evidence. Check the attached editor, read runtime.state, run a bounded headless runtime.capture with an input tape, optionally runtime.play with confirm, inspect frames and report, decide pass or fail, and preserve the tape.
---

# Raf runtime verification

Use this skill to prove that a Game project actually runs, accepts input, and
renders the expected scene. It produces evidence; it does not author gameplay.
Pair it with `raf-game-authoring` when the task also needs scene or script
changes.

## Contract

- `runtime.state` and `runtime.capture` are read-only. They snapshot the live
  authoring scene, run the real headless player for a bounded session, and
  return frames plus a report. They never write runtime changes back into the
  project document.
- `runtime.play`, `runtime.pause`, `runtime.step`, and `runtime.stop` start or
  control execution. They require `confirm=true` and an explicit request.
  Headless is the default; `headless=false` only applies to an already live
  editor runtime.
- A bounded headless run has no persistent process. `runtime.pause` and
  `runtime.stop` cannot control it.
- `script.run` is an editor authoring check, not runtime verification.
- Do not build, test, or create target directories without permission. This
  recipe uses existing binaries and attached commands only.

## 1. Confirm the host

```text
raf doctor --json
raf editors --json
```

`raf editors` must report a live Game editor for the target project. With more
than one live editor, pass `--project PATH` to every attached command.

```text
raf attach status --json
raf attach command engine.status --json
```

Record `project.type`, `project.path`, `session`, `entity_count`, and
`revision`. `engine.status` is metadata and does not touch a domain executor.

`runtime.capture` needs the dedicated `aurarafi-player` beside the editor. If
it is absent, the command reports how to set `AURARAFI_PLAYER`. Do not
substitute the editor executable: it has no headless entry point.

## 2. Read the baseline

```text
raf attach command runtime.state --json --params '{}'
```

Record these fields before capturing:

| Field | Use |
| :--- | :--- |
| `source` | `none`, `headless`, or `live`; tells you whether a previous report exists. |
| `phase` | Runtime phase from the live runtime or the last headless report. |
| `fixed_ticks` | Baseline tick count; must advance during a capture. |
| `entity_count` | Must be unchanged after a read-only capture. |
| `active_camera` | Must exist with `has_camera_component: true` for 3D gameplay. |
| `camera_ready` | Baseline readiness; the capture report must confirm it. |
| `script_errors` | Must be empty before blaming the runtime path. |
| `budget.fixed_hz` | Default simulation rate; keep it explicit in the capture. |
| `last_report_path` | Previous evidence path, if any. |

For 3D gameplay, if `active_camera` is null or missing the camera component,
fix the camera first. For 2D, `view_mode` reports the mode and
`camera_2d_issue` must be null. If `script_errors` is non-empty, fix the script
first; a capture will only reproduce the failure.

## 3. Write the input tape

Store the tape in a project-relative path, for example
`.aura_rafi/agent_artifacts/runtime-tape/walk-and-look.json`.

The player accepts a JSON array of frame objects. Each object supports:

| Field | Meaning |
| :--- | :--- |
| `frame` | Zero-based frame index. Repeated entries merge for the same frame. |
| `keys` | Keys held on that frame. Modifiers: `shift`, `ctrl`, `alt`, `cmd`. Keys: letters, digits, `space`, `enter`, `escape`, `tab`, `backspace`, `delete`, arrows (`left`, `right`, `up`, `down`), `f1` to `f12`, and punctuation names. |
| `mouse_dx`, `mouse_dy` | Relative pointer motion delivered on that frame. |
| `buttons` | Pointer buttons held: `0` primary, `1` secondary, `2` middle, `3` back, `4` forward. |
| `wheel` | Two-number array `[x, y]` for wheel deltas. |

Important: the tape is absolute, not cumulative. Every frame without an entry
has no held keys, no buttons, and no mouse motion. To hold `w` for 30 frames,
list `w` on every one of those frames. Pressed and released edges are derived
from the difference between consecutive frames.

Limits: up to 100000 frames and 4 MiB per tape. Capture size is at most
3840x2160 and `fixed_hz` is 15 to 120. Keep clips short: the headless process
has a 120-second timeout.

Example `input.json` for a walk-and-look tape:

```json
[
  {"frame": 0, "keys": ["w"]},
  {"frame": 1, "keys": ["w"]},
  {"frame": 2, "keys": ["w", "space"]},
  {"frame": 3, "keys": ["w", "space"], "mouse_dx": 6.0, "mouse_dy": -2.0},
  {"frame": 4, "keys": ["w", "space"], "mouse_dx": 6.0, "mouse_dy": -2.0},
  {"frame": 5, "keys": ["w"], "mouse_dx": 4.0},
  {"frame": 6, "keys": ["w"], "buttons": [0]},
  {"frame": 7, "keys": ["w"], "buttons": [0], "wheel": [0.0, 1.0]},
  {"frame": 8, "keys": []}
]
```

This tape holds `w` for frames 0 to 7, presses `space` at frame 2, adds mouse
look at frames 3 to 5, clicks at frame 6, scrolls at frame 7, and releases
everything at frame 8. A longer hold needs one entry per frame; do not rely on
carry-over.

Unknown key names are reported once as `headless.input.unknown_key` in the
report diagnostics. Treat that as a failed tape, not as harmless noise.

## 4. Run the capture

```text
raf attach command runtime.capture --json --params '{"frames":90,"size":"960x540","fixed_hz":60,"label":"walk-and-look","out":".aura_rafi/agent_artifacts/evidence/walk-and-look","input_file":".aura_rafi/agent_artifacts/runtime-tape/walk-and-look.json"}'
```

Useful parameters:

| Parameter | Contract |
| :--- | :--- |
| `frames` | 1 to 100000. Default 1. Must cover the tape plus settle frames. |
| `size` | `WIDTHxHEIGHT`, up to `3840x2160`. Alternatively use `width` and `height`. |
| `fixed_hz` | 15 to 120. Defaults to the project runtime setting. |
| `label` | Short evidence name, echoed in the pointer file. |
| `out` | Project-relative output directory without `.` or `..` components. Use a stable path. |
| `input` | Inline frame array, an object with `frames`, or a project-relative file path. |
| `input_file` | Explicit project-relative tape path. Preferred for repeatability. |
| `project` | Optional; when present it must match the attached project path. |

`runtime.capture` does not require `confirm`. It snapshots the live scene and
the active session node graph, writes `runtime.ron` under `out`, starts
`aurarafi-player --headless` with the tape, and returns PNG artifacts plus the
report. It never opens a window and never edits the project document.

For a run that must survive an editor restart, save a checkpoint first with
`project.save`; the capture itself does not save the project.

## 5. Read the evidence

Files under `out`:

- `runtime.ron`: snapshot manifest used by the player. It is evidence, not the
  authoring document.
- `input.json`: normalized tape consumed by the player.
- `frame_0000.png` and following: one PNG per captured frame.
- `report.json`: fixed ticks, camera, backend, timings, content hashes, and
  diagnostics.
- `player.stdout.log` and `player.stderr.log`: failure context when the player
  exits early.
- `.aura_rafi/agent_artifacts/runtime-last.json`: pointer read by
  `runtime.state` for the newest report.

Report fields to inspect:

| Field | Meaning |
| :--- | :--- |
| `protocol` | Headless report protocol version. |
| `backend` | Actual render backend used by the player. |
| `size`, `frames`, `fixed_hz` | Capture geometry and cadence. |
| `fixed_ticks` | Ticks advanced by the run. |
| `camera_ready` | The player found a usable camera. |
| `phase` | Final runtime phase. |
| `avg_tick_ms`, `avg_render_ms`, `avg_capture_ms` | Per-frame cost breakdown. |
| `scene_packet_rebuilds`, `ui_packet_rebuilds` | Retained packet churn. |
| `upload_bytes`, `avg_draw_calls` | Upload and draw cost. |
| `first_frame_hash`, `last_frame_hash` | Content hashes for the first and last frame. |
| `gameplay` | End-state `entity_count`, up to 32 `entities` (`uuid`, `name`, `primitive`, `position`, `visible`, `tags`, `scripts`) and up to 32 `variables`; `entities_truncated` marks a partial list. Compare with the authored scene to prove the input had an effect. |
| `diagnostics` | Runtime and input warnings; any error is a failure. |

## 6. Optional runtime.play

Use this only when the task explicitly requires the control path or a live
playtest. `runtime.play` requires `confirm=true` and defaults to a bounded
headless run:

```text
raf attach command runtime.play --confirm --json --params '{"frames":90,"label":"playtest"}'
```

`runtime.step` advances one frame by default. `runtime.pause` and
`runtime.stop` only control a live runtime; add `"headless":false` and use them
only when a live editor runtime already exists. Do not add `--confirm` on your
own initiative: the execution request must come from the user.

## 7. Decide pass or fail

Apply every item that matters to the task:

1. The command returned `ok=true`, `out` exists, `report.json` is valid JSON,
   and at least one PNG exists.
2. For 3D, `camera_ready=true` and the active camera exists with a camera
   component. For 2D, `camera_2d_issue` is null.
3. `fixed_ticks > 0` and roughly matches the requested duration at `fixed_hz`.
4. `diagnostics` has no entry containing `error`, `panic`, `script_error`, or
   `headless.input.unknown_key`.
5. For a movement or action tape, `first_frame_hash` differs from
   `last_frame_hash` **and** `gameplay` shows the expected entity or variable
   change. The hash alone proves the frame changed, not that the mapping is
   correct; inspect the frames and the end state before claiming success. If
   the hashes match, the scene did not react: fail the gameplay claim or rerun
   with a tape that actually moves the camera or an entity.
6. `engine.status` revision is identical before and after the capture, and
   `runtime.state` reports the same `entity_count` and active camera. A capture
   must not alter the document.
7. The frames show the expected view, HUD, and gameplay space. Report only what
   you can actually inspect. If the model cannot receive images, give paths and
   hashes and do not claim visual approval.
8. Timings and rebuild counts are diagnostics, not an optimization benchmark.
   For performance claims use `raf-performance-optimization`.

Pass only when all applicable checks pass. On failure, report the exact field,
file, or log line and the smallest repair.

## 8. Preserve the tape and report

- Keep the source tape, `input.json`, `report.json`, `runtime.ron`, and frames
  under the stable `out` directory.
- `.aura_rafi/agent_artifacts/` is gitignored. Do not commit frames or logs
  unless the user asks.
- Do not invent a `.rafreplay` executable format. The current headless input is
  JSON consumed through `--input`/`input_file`. If an external client supplies
  a `.rafreplay` bundle, keep it as opaque evidence and verify separately that
  it matches the same revision, tape, and report.
- A reproducible run uses the same project revision, `fixed_hz`, `size`, and
  tape.

## 9. Report template

```text
Runtime verification: PASS or FAIL
Project: <name> (<path>) revision <n>
Command: runtime.capture frames=<n> size=<w>x<h> fixed_hz=<n>
Tape: <path> (<n> entries)
Evidence: <out>/report.json, <out>/frame_0000.png ... <out>/frame_00NN.png
Result: camera_ready=<bool>, fixed_ticks=<n>, backend=<name>
Hashes: first=<hash> last=<hash>
Scene unchanged: revision <n> -> <n>; entity_count <n> -> <n>
Failures: <none or exact field/file>
Limits: <headless only, not visually inspected, ...>
```
