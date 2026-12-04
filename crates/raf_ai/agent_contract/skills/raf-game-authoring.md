# Native game authoring

Use the native scene and script tools; do not spawn the CLI.

1. Read `project_summary`, `scene_digest` and the selected entity before editing.
2. Build authored structure with `scene_build` or `scene_patch`; commit the
   plan and keep the returned revision/diff/undo token.
3. Attach gameplay with `script_write`, `script_validate`, `script_attach`;
   verify the source is attached to a real entity.
4. Add a camera and authored lighting when the task is a playable scene.
5. Run `game_completion_audit`, capture at least two angles with
   `viewport_capture`, and inspect the frames.
6. If gameplay changed, capture runtime evidence before declaring completion.
7. Save an explicit checkpoint and report any remaining limitation.

Prefer small, reversible transactions. Never invent an entity, result or image.
