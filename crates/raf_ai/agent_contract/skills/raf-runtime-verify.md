# Native runtime verification

Verification tools are always available and strongly recommended. Strict completion gates are optional and off by default; report exact runtime errors or missing reviewers instead of inventing evidence.

`runtime_state`, `runtime_probe` and `runtime_capture` observe the project.
`runtime_control` starts or steers a run and requires `confirm=true`. None of
them write runtime changes back into the authoring scene.

1. Read `runtime_state` before the run: phase, fixed_ticks, entity_count,
   active_camera, camera_ready, script_errors, budget and last_report_path.
2. Build the input tape: an absolute JSON array of frame objects with `frame`
   (zero-based), `keys`, `mouse_dx`, `mouse_dy`, `buttons` and `wheel`.
   Keys are held only on the frames that list them; there is no carry-over.
   Repeat `w` on every frame of a 30-frame walk. Modifiers: `shift`, `ctrl`,
   `alt`, `cmd`. Buttons: `0` primary, `1` secondary, `2` middle, `3`
   back, `4` forward. Example:
   `[{"frame":0,"keys":["w"]},{"frame":1,"keys":["w","space"]},{"frame":2,"keys":["w"],"mouse_dx":4.0}]`
   Save tapes under `.aura_rafi/agent_artifacts/runtime-tape/`.
3. Run `runtime_capture` with `frames`, `size` (or `width` and `height`),
   `fixed_hz`, `label`, `out` and `input_file` (or `input`). `frames` must
   cover the tape plus settle frames. The tool starts the real
   `aurarafi-player --headless`, returns PNG artifacts and the report, and never
   opens a window or saves the scene.
4. Inspect the returned PNG artifacts, not only their paths. The provider
   attaches a bounded set of representative frames (first, last and evenly
   spaced) as images; when you cannot see them, report paths and hashes instead
   of claiming a visual pass. `frames` lists those representative paths,
   `frame_count` is the real total and `output_dir` holds every frame.
5. Read `runtime_probe` (its `fields` may include `gameplay`) or the report's
   `gameplay` object: `entity_count`, `entities` (uuid, name, primitive,
   position, visible, tags, scripts) and `variables` (entity, name, value).
   The snapshot returns at most 32 entities and 32 variables; `entity_count`
   is the real total, and `entities_truncated` marks a partial list. Compare the
   end state with the authored scene positions and variable values to prove the
   input had an effect.
6. Pass only when the command is ok, the report is valid, PNGs exist,
   `camera_ready` is true, no error or `headless.input.unknown_key`
   diagnostic exists, `first_frame_hash` differs from `last_frame_hash` for a
   movement tape, `fixed_ticks` advanced and the gameplay state changed as
   expected. Scene revision and entity_count must be unchanged afterwards.
7. A capture is evidence only if it happened after the last scene mutation.
   On failure report the exact field, tick, hash, path or log line.
