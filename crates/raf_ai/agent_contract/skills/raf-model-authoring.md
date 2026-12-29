# Detailed model authoring

Build the complete requested detail; the harness has no artificial authoring or result-size ceiling by default. Use parameterized observation (`detail="full"`, `scene_inspect`) when exact properties matter. Engine geometry limits (vertices, faces, slots) remain real domain limits and must be reported if reached.

Build a recognizable, reusable object, not an entity-count demonstration.

1. Observe assets, selection, units and dimensions. Establish silhouette,
   proportions, intended material regions and a triangle budget. Prefer a
   suitable imported asset or Assembly; inspect it before placing.
2. Choose a route per part: an existing mesh, a bounded procedural recipe or
   simple geometry where it is actually appropriate. Keep a named object root
   and stable references. Avoid decorative micro-cubes as a substitute for form.
3. Use `mesh_generate` with `name` for a new mesh or `target` to replace editable
   geometry. Recipes use local meters:
   - `extrude`: XY outline plus positive centered Z depth; concave outlines and
     holes are supported, self-intersections are not.
   - `revolve`: `[radius,height]` points with nonnegative radius and strictly
     increasing height around Y. Useful for bottles, turned parts and knobs.
   - `sweep`: a simple section along a non-reversing 3D polyline, or a
     Catmull-Rom spline when `spline=true`. Inspect sharp bends.
   - `rounded_box`: size, radius <= half the smallest dimension and bounded
     corner segments. It creates a rounded solid, not an arbitrary mesh bevel.
4. Inspect `mesh_edit action=inspect topology=true` before topology edits. The
   result is complete; there is no 64-vertex preview cap. Use `mesh_boolean`
   for union, difference and intersect. Use `mesh_uv` / `mesh_normal` after
   topology changes. Prefer `selector`
   by named group, local normal/angle and centroid bounds to memorized face
   indices. Re-evaluate after each topology edit. UVs/normals survive unchanged
   edits; topology changes invalidate stale attributes and use the established
   fallback. Use `mesh_material` to assign a MaterialRef to a selected region;
   null restores the entity material. Slots are bounded to 32 and persist in GLB.
   `mesh_bevel` offsets actual manifold edges, not triangulation diagonals.
   It requires a closed oriented surface, safe width, 1..8 segments and simple
   planar regions; failures preserve the original. A rounded box is still a
   separate recipe. Inspect silhouette and UV seams after beveling.
5. `mesh_edit action=enter` can create an editable override of a referenced
   static GLB/GLTF, preserving the imported source for revert. It copies actual
   geometry, materials and both UV channels within editable budgets. Animated
   bindings and oversized models are rejected. Import embedded textures through
   the package importer first. Never downgrade a detailed asset to primitives.
6. `mesh_export` writes a new GLB under assets, retaining local positions,
   normals, both UV channels, face materials and embedded PNG/JPEG project
   textures. It does not bake instance transforms and never overwrites files.
   Use Assemblies to reuse a multi-object hierarchy. Export records local axes
   and actual support vertices; recommendations may suggest, but never apply,
   a placement rotation. Inspect available previews before choosing a model.
7. Optional `external_studio_generate_model` supports `transport=local|http`.
   Local generation requires an explicitly trusted studio supporting
   `raf.asset.model_request`; HTTP uses the user's endpoint/template/pointers,
   environment credentials and download-host allowlist. Both import a real GLB.
   `external_studio_import_source` converts an authoring document with the
   configured application, preserving the original. Runtime scripts, shaders
   requiring application-specific baking and gameplay logic are not translated.
   Do not invent a provider, repository, executable, paid entitlement or model
   ID. Unsupported studios fail explicitly. A generated image is not geometry.
8. Capture a close-up and a whole-object view, or a contact sheet. Review
   silhouette, intersections, surface seams, scale and material readability.
   Repair findings and recapture. Report construction, structural verification
   and visual acceptance separately; preserve work if vision is unavailable.

Examples of compact geometry requests:

`{"name":"Bottle","recipe":{"type":"revolve","profile":[[0.3,0],[0.3,0.9],[0.12,1.15],[0.12,1.4]],"segments":32}}`

`{"name":"Handle","recipe":{"type":"rounded_box","size":[0.18,0.65,0.22],"radius":0.04,"segments":4}}`
