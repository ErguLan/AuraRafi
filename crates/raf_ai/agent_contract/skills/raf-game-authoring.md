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

## Detailed environments

Read the world brief, available assets and their metadata before planning. Choose
a coherent scale, visual style and palette. Establish ground, enclosure,
entrances, circulation and focal elements before decoration. Use World Program
grids/scatter for repetition, not for designing every hero object from cubes.
Built-in kits are blockout. Replace focal blockout elements with an imported
asset, Assembly or procedural mesh before claiming detailed quality.

World Program entities and archetype parts accept `mesh_recipe`; operation
`mesh` accepts `name`, `recipe`, stable key, parent and existing scene components.
Programs are validated by the engine domain rules and fail with an explicit error
when a physical or domain limit is exceeded; the harness does not impose extra
authoring budgets by default. Save and reuse successful compositions with
`scene_recipe` and Assemblies; do not introduce a second recipe store.

Use authored materials rather than color alone. Inspect scalar and texture
support through `capabilities_search`/`capabilities_call` for `game.material` and
existing entity material components. Missing textures and unavailable assets
remain explicit. For final quality, capture a contact sheet, request a structured visual review
when a reviewer is available, repair concrete findings and capture the revised
scene. These verification steps are recommended, not hard completion gates when
strict verification is off.
