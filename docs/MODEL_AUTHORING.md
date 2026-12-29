# Model authoring and visual acceptance

Native Agent, Console, attached CLI and MCP use the same scene command kernel.
No separate renderer, scene, recipe store or mandatory provider is introduced.

## Mesh recipes

`game.mesh action=generate` requires `recipe` and either a descriptive `name`
for a new entity or `target` for replacement. Native/MCP tools are
`mesh_generate` and `raf_mesh_generate`. Attached writes retain preview,
confirmation, revision checks and scene undo.

- `extrude`: simple XY polygon, positive centered Z depth, optional caps.
  Concave simple polygons and holes are supported; self-intersections are rejected.
- `revolve`: `[radius,height]` points around Y; radii are nonnegative, heights
  strictly increase, segments are 3..128, caps are optional.
- `sweep`: simple XY section transported along a 3D polyline, or a Catmull-Rom
  spline when `spline=true`. Repeated points and reversals are rejected. Sharp
  bends still need visual inspection.
- `boolean`: `game.mesh action=boolean target=<mesh> cutter=<mesh> op=union|difference|intersect`.
  Enter both meshes first. The result replaces the target and projects UVs.
- `rounded_box`: size, positive radius <= half the smallest dimension and
  segments=1..12. This is not an arbitrary-topology bevel modifier.

Recipes respect the existing editable-mesh budgets and persist UVs, normals,
face groups and the recipe. Old scenes retain their established fallback.
Topology changes invalidate stale indexed attributes. Face material slots
survive supported topology edits. Regenerating an entire recipe replaces the
topology, so apply final face assignments after generating the shape.

World Program entities/archetypes accept `mesh_recipe`. Operation `mesh`
accepts `name`, `recipe` and standard scene components. Recipe geometry is
preflighted against 262144 vertices / 524288 triangles per program. Reuse with
`world.recipe`. Built-in layout kits carry `quality.blockout`. Detail kits
`vehicle.pickup` and `rail.carriage` carry `quality.detail` and mesh recipes.

```json
{"action":"generate","name":"Bottle","recipe":{"type":"revolve","profile":[[0.3,0],[0.3,0.9],[0.12,1.15],[0.12,1.4]],"segments":32}}
```

`game.mesh action=select target=Bottle selector={...}` resolves authored groups,
local normal/angle and face-centroid bounds without mutation. The same selector
works with extrude/inset/subdivide/delete; it is exclusive with explicit faces.
Re-evaluate after topology changes.

## Surface editing

Use `game.mesh action=enter` on a primitive or a static imported node. A local
editable override retains the source reference for `action=revert`. Skinned
or animated bindings and meshes over 32,768 vertices or 65,536 triangles
are rejected. Resolve embedded textures through the package importer first.
Inspect without topology for a compact list of materials, channels and groups.

```json
{"action":"bevel","target":"Housing","bevel":{"width":0.012,"segments":3,"angle_deg":35}}
```

Bevel requires an oriented closed manifold. Width is local. Adjacent coplanar
triangles remain in their original regions, including surfaces with holes.
The offset, strip and corner geometry must fit the mesh budget and close
without flipped surface triangles. Narrow, ambiguous or partial cuts can
fail. The closed-edge check is not a global self-intersection test. Inspect
the result from multiple angles, particularly around concave regions.

```json
{"action":"material","target":"Housing","selector":{"group":"bevel"},"material":{"asset":{"name":"Trim","albedo":[0.42,0.26,0.12,1],"metallic":0.75,"roughness":0.28}}}
```

Use either `faces` or `selector`. A null material restores the entity fallback.
An explicit empty selection is rejected. For `action=set`, supply optional
`uvs`, `uv1s`, `normals`, `material_slots` (up to 32 MaterialRef objects)
and `face_materials` (one zero-based index per triangle, 65535 for fallback).
Indexed slots are scene data. GLB groups triangles by used material, so face
indices and source slot numbers can change after an export and reimport.

## Assets and reuse

`game.mesh action=export target=Bottle path=generated/bottle.glb` writes a new
GLB under assets. Native/MCP tools: `mesh_export`, `raf_mesh_export`.
Preview writes nothing; existing files are never overwritten. Local geometry,
normals, UV channels, recipe extras, face materials and embedded project
PNG/JPEG textures are exported. Instance transforms stay separate. Export
has no scene undo token. Use an Assembly for a multi-object hierarchy.

Optional `<model-stem>.authoring.json` sidecars hold dimensions, triangle count,
role, tags, style and material names. Recommendations use available metadata
with desired dimensions/style/budget and transparent filename/type evidence.
Unknown metadata is never inferred. Explicit requests read bounded sidecars;
panel rendering never decodes every model or crawls the workspace.

Optional `up_axis`, `forward_axis`, local `support_points` and `previews`
(entries with project-relative `file` and `view`) inform asset selection.
Request `assets.recommend` with `surface_normal` or `up` and optional `forward`.
The returned quaternion and rotated support points are placement suggestions.
Check contact and clearance after placement. Preview availability contributes
to ranking. Inspect the actual images before judging visual fit.

## Optional trusted external studio

`asset.studio_generate output_kind=model prompt=... name=...` uses only the
explicitly configured trusted studio. Native/MCP tools are
`external_studio_generate_model` / `raf_model_generate_external`.
No provider is installed, silently substituted or given credentials. The
configured executable and entry point receive `--request <request.json>`:

```json
{"schema":"raf.asset.model_request","version":1,"prompt":"object description","name":"Object","output_kind":"model","format":"glb","output_path":"absolute project-scoped output.glb","max_file_bytes":67108864,"requirements":{"static_mesh":true,"project_confined":true}}
```

The studio must implement this protocol and produce the requested static GLB.
Existing image-only studios are not automatically compatible. Studio execution
uses host-user permissions, not a sandbox; trust and provider billing remain
explicit configuration. Jobs are cancellable, capped and time out after 180s;
validation occurs off the editor thread. Failed/non-GLB output is never reported
as a generated model. A PNG is not geometry.

## HTTP generation and source exchange

Enable the external studio in AI settings. For HTTP, choose an absolute path
to a trusted JSON configuration outside the project and provide the named
credential in the editor process environment. This example describes a
local asynchronous service. Adapt the URLs and JSON pointers to its API.

```json
{
  "create_url":"http://127.0.0.1:8188/models",
  "poll_url":"http://127.0.0.1:8188/models/{id}",
  "api_key_env":"RAF_MODEL_TOKEN",
  "create_body":{"prompt":"{{prompt}}","name":"{{name}}"},
  "task_id_pointer":"/id",
  "status_pointer":"/status",
  "download_pointer":"/model_url",
  "allowed_download_hosts":[],
  "poll_interval_ms":2000,
  "timeout_seconds":180
}
```

Use `asset.studio_generate output_kind=model transport=http`. Creation posts
JSON. Polling uses GET at the same origin. A direct result may omit polling.
Remote URLs require HTTPS. List any separate download host explicitly.
Only the service origin receives the configured authorization header.
The model supplies neither credentials nor URLs. Confirm remote costs before
submission. Cancellation stops local work and may leave a remote job running.

For `asset.import_source`, configure the trusted source executable with the
bundled Python API and restrict its input folder. An empty folder setting
means the current project. Use a relative path inside that folder and a name.
The conversion helper opens .blend or imports GLB, GLTF, FBX, OBJ, STL, PLY
and USD variants when supported by the installed application. It disables
automatic script execution, exports a new static GLB and leaves the original
document alone. Trust the input and linked dependencies. This process runs
as the host user. Foreign scripts, rigs, animation, simulation and procedural
shader graphs are outside the static exchange contract.

The native tool is `external_studio_import_source`. MCP exposes
`raf_model_import_source` and `raf_model_generate_external`. Poll the returned
job through `raf_asset_job_status` or cancel with `raf_asset_job_cancel`
(command equivalents `asset.job_status` and `asset.cancel_job`). After validation
use the resulting package asset path for placement. Generation and conversion
are file operations, separate from scene history. A cancellation during import
can leave files on disk. Check import warnings and inspect the model.

## Evidence

Substantial recipe/world changes require current-revision visual acceptance.
New mutations invalidate prior evidence. Capture a contact sheet or two useful
distinct views and review those exact paths with `scene_visual_review`. Only a
structured passing review is accepted. After two bounded demands without a
valid pass, the runtime reports unverified visual quality and preserves the
construction. This is model-backed QA, not a guarantee of artistic quality.
Gameplay still requires separate runtime evidence. Native window, real studio /
provider interoperability and performance remain separate acceptance gates.
