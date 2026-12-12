# Game authoring commands

Inspect first with `engine.status`, `project.info`, `capabilities.list`,
`game.describe_scene`, `script.list`, and bounded `workspace.*` commands.

Useful attached scene commands:

- `game.add`: create a primitive with a safe name and optional transform;
- `game.camera action=create|add|set|remove`: create an explicit camera or manage
  the camera component on an entity without replacing its geometry;
- `game.select`: select by stable id or name;
- `game.rename`: rename a selected/targeted entity;
- `game.duplicate`: duplicate a node with an explicit offset;
- `game.set_transform`, `game.move`, `game.rotate`, `game.scale`: update a
  transform deterministically;
- `game.delete`: remove an explicitly selected/targeted entity;
- `session.list`, `session.create`, `session.open`, `session.duplicate`:
  isolate worlds inside one project;
- `project.save`: queue a checkpoint for project and session documents.

For detailed reusable objects use `game.mesh action=generate` with a bounded
`extrude`, `revolve`, `sweep` or `rounded_box` recipe. `action=select` resolves
named face groups, normals and local bounds; `action=export` writes a new
GLB with face materials and project textures without overwriting existing files.
`action=bevel` edits actual closed manifold edges; `action=material` assigns
materials by region. `action=enter` creates a bounded editable override of a
static imported asset while retaining the source for revert.
World Program accepts `op=mesh` with the same recipe. Inspect imported assets
first and keep simple kits labeled as blockout. The complete limits, studio
protocol and visual acceptance requirements are in `docs/MODEL_AUTHORING.md`.

`asset.studio_generate output_kind=model transport=local|http` starts a configured
generator. `asset.import_source` converts a source document with the configured
application and imports its GLB package. Poll `asset.job_status`; cancel with
`asset.cancel_job`. These are asset jobs, not scene transactions.

External agents can obtain a standard stdio configuration with
`raf mcp config --format json|toml|bundle|servers-json`, read `raf://modeling`
and request the `raf_model_authoring` MCP prompt. Configuration printing never
edits another application's settings or starts the editor.

Useful scripting commands:

- `script.create lang=rhai name=controller`;
- `script.attach file=scripts/controller.rhai entity=Horse`;
- `script.detach file=scripts/controller.rhai entity=Horse`;
- `script.list`;
- `script.validate file=scripts/controller.rhai`;
- `script.compile_nodes file=nodes.ron`: validate a bounded project-local graph
  and return its compiled Rhai source without executing or writing it.

`script.run` is an editor-only authoring check for `on_start`; it does not
start the product Runtime. Check the catalog returned by `capabilities.list`
before assuming a future terrain, material, animation, or particle command
exists.
