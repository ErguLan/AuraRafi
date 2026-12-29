//! MCP tool input and output schema catalog.

use serde_json::{json, Value};

pub(super) fn mcp_semantic_tools() -> Vec<Value> {
    vec![
        mcp_tool("raf_mesh_generate", "Generate a real editable mesh using extrude, revolve, sweep or rounded_box. Name a new entity or target an existing one. Validate assets and verify captures; this is procedural modeling, not a remote text-to-3D model.", modeling_schema("generate", true)),
        mcp_tool("raf_mesh_bevel", "Bevel geometric edges of a closed oriented manifold mesh. Offset and topology budgets are validated before committing.",modeling_schema("bevel",true)),
        mcp_tool("raf_mesh_material", "Assign a persisted MaterialRef to a face region, or restore the entity material with null.",modeling_schema("material",true)),
        mcp_tool("raf_material_create", "Create a .rafmat material document from a project texture, optionally with billboard/highlight settings. Never overwrites unless overwrite=true.", schema(vec![
            ("texture", json!({"type":"string","minLength":1,"maxLength":512})),
            ("path", json!({"type":"string","maxLength":512})),
            ("name", json!({"type":"string","maxLength":128})),
            ("billboard_mode", json!({"type":"string","enum":["none","camera","camera_yaw"]})),
            ("alpha_mode", json!({"type":"string","enum":["opaque","mask","blend"]})),
            ("highlight", json!({"type":"boolean"})),
            ("highlight_mode", json!({"type":"string","enum":["emissive","rim","hull"]})),
            ("highlight_intensity", json!({"type":"number","minimum":0,"maximum":8})),
            ("highlight_pulse_speed", json!({"type":"number","minimum":0,"maximum":16})),
            ("overwrite", json!({"type":"boolean"})),
        ], &["texture"], true)),
        mcp_tool("raf_material_assign", "Assign a .rafmat document (path) or an inline material asset to an entity.", schema(vec![
            ("target", json!({"type":"string","minLength":1})),
            ("path", json!({"type":"string","maxLength":512})),
            ("asset", json!({"type":"object"})),
        ], &["target"], true)),
        mcp_tool("raf_material_create_block", "Create a primitive block entity (cube by default) with an existing project .rafmat material. Supports transform, position, rotation, scale and optional name; returns root ids, uuid and material.", schema(vec![
            ("material", json!({"type":"string","minLength":1,"maxLength":512,"description":"Project-relative .rafmat path under assets, for example materials/steel.rafmat."})),
            ("reference", json!({"type":"string","maxLength":512})),
            ("primitive", json!({"type":"string","enum":["cube","plane","sphere","capsule","cylinder"]})),
            ("name", json!({"type":"string","maxLength":128})),
            ("transform", json!({"type":"object","description":"Local transform with optional position, rotation/rotation_deg and scale arrays."})),
            ("position", json!({"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3})),
            ("rotation", json!({"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3})),
            ("rotation_deg", json!({"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3})),
            ("scale", json!({"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3})),
        ], &["material"], true)),
        mcp_tool("raf_sprite_create", "Create a billboard sprite entity (camera_yaw by default) with an optional texture. Set path to write the resulting .rafmat document.", schema(vec![
            ("name", json!({"type":"string","maxLength":128})),
            ("texture", json!({"type":"string","maxLength":512})),
            ("path", json!({"type":"string","maxLength":512})),
            ("billboard_mode", json!({"type":"string","enum":["none","camera","camera_yaw"]})),
            ("x", json!({"type":"number"})), ("y", json!({"type":"number"})), ("z", json!({"type":"number"})),
            ("width", json!({"type":"number","exclusiveMinimum":0})), ("height", json!({"type":"number","exclusiveMinimum":0})),
            ("highlight", json!({"type":"boolean"})),
            ("highlight_mode", json!({"type":"string","enum":["emissive","rim","hull"]})),
            ("highlight_intensity", json!({"type":"number","minimum":0,"maximum":8})),
            ("highlight_pulse_speed", json!({"type":"number","minimum":0,"maximum":16})),
            ("overwrite", json!({"type":"boolean"})),
        ], &[], true)),
        mcp_tool("raf_billboard_create", "Create a data-driven .rafbillboard asset in assets/billboards from a project texture or the bundled starter texture. Validates size, pivot, tint, alpha and facing; requires confirm=true (dry_run previews without writing) and never overwrites unless overwrite=true.", schema(vec![
            ("name", json!({"type":"string","minLength":1,"maxLength":128})),
            ("texture", json!({"type":"string","maxLength":512,"description":"Project-relative image under assets; omit to copy the starter texture."})),
            ("facing", json!({"type":"string","enum":["camera","camera_yaw"]})),
            ("width", json!({"type":"number","exclusiveMinimum":0,"maximum":1000})),
            ("height", json!({"type":"number","exclusiveMinimum":0,"maximum":1000})),
            ("size", json!({"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2})),
            ("pivot", json!({"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2})),
            ("tint", json!({"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4})),
            ("alpha_mode", json!({"type":"string","enum":["opaque","mask","blend"]})),
            ("alpha_cutoff", json!({"type":"number","minimum":0,"maximum":1})),
            ("double_sided", json!({"type":"boolean"})),
            ("lit", json!({"type":"boolean"})),
            ("path", json!({"type":"string","maxLength":512})),
            ("overwrite", json!({"type":"boolean"})),
        ], &["name"], true)),
        mcp_tool("raf_billboard_update", "Update an existing .rafbillboard document with field patches or a complete BillboardAsset definition. Requires confirm=true and expected_revision; dry_run previews without writing.", schema(vec![
            ("asset", json!({"type":"string","minLength":1,"description":"Project-relative path such as billboards/sign.rafbillboard."})),
            ("definition", json!({"type":"object","description":"Complete BillboardAsset JSON."})),
            ("texture", json!({"type":"string","maxLength":512})),
            ("facing", json!({"type":"string","enum":["camera","camera_yaw"]})),
            ("width", json!({"type":"number","exclusiveMinimum":0,"maximum":1000})),
            ("height", json!({"type":"number","exclusiveMinimum":0,"maximum":1000})),
            ("pivot", json!({"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2})),
            ("tint", json!({"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4})),
            ("alpha_mode", json!({"type":"string","enum":["opaque","mask","blend"]})),
            ("alpha_cutoff", json!({"type":"number","minimum":0,"maximum":1})),
            ("double_sided", json!({"type":"boolean"})),
            ("lit", json!({"type":"boolean"})),
        ], &["asset"], true)),
        mcp_tool("raf_billboard_add", "Create a scene entity from an existing project .rafbillboard asset. Requires confirm=true; equivalent to raf_billboard_attach without a target.", schema(vec![
            ("asset", json!({"type":"string","minLength":1,"description":"Project-relative .rafbillboard path, for example billboards/sign.rafbillboard."})),
            ("name", json!({"type":"string","maxLength":128})),
            ("parent", json!({"type":"string"})),
            ("position", json!({"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3})),
            ("color_tint", json!({"type":"array","items":{"type":"integer","minimum":0,"maximum":255},"minItems":4,"maxItems":4})),
            ("visible", json!({"type":"boolean"})),
        ], &["asset"], true)),
        mcp_tool("raf_billboard_attach", "Attach a .rafbillboard asset to an existing entity (target) or create a new billboard entity. Requires confirm=true. Optional visibility, tint, position and name overrides apply to the instance.", schema(vec![
            ("asset", json!({"type":"string","minLength":1})),
            ("target", json!({"type":"string","description":"Optional existing entity ref, UUID, path or exact name."})),
            ("name", json!({"type":"string","maxLength":128})),
            ("parent", json!({"type":"string"})),
            ("position", json!({"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3})),
            ("color_tint", json!({"type":"array","items":{"type":"integer","minimum":0,"maximum":255},"minItems":4,"maxItems":4})),
            ("visible", json!({"type":"boolean"})),
        ], &["asset"], true)),
        mcp_tool("raf_billboard_detach", "Remove the billboard component from an existing entity without deleting the entity or its shared asset. Requires confirm=true.", schema(vec![
            ("target", json!({"type":"string","minLength":1})),
        ], &["target"], true)),
        mcp_tool("raf_mesh_select", "Read current mesh face groups using a local normal, angle and centroid bounds selector.", modeling_schema("select", false)),
        mcp_tool("raf_mesh_inspect","Inspect face groups, bounds, UV channels and material slots. topology=true returns the complete indexed mesh with no artificial vertex cap.", modeling_schema("inspect",false)),
        mcp_tool("raf_mesh_boolean","Apply union, difference or intersect between two authored meshes.", schema(vec![("target", json!({"type":"string"})),("cutter", json!({"type":"string"})),("op", json!({"type":"string","enum":["union","difference","intersect"]}))], &["target","cutter"], true)),
        mcp_tool("raf_mesh_uv","Write authored UVs or project box UVs.", schema(vec![("target", json!({"type":"string"})),("uvs", json!({"type":"array"})),("project", json!({"type":"boolean"}))], &["target"], true)),
        mcp_tool("raf_mesh_normal","Write authored vertex normals.", schema(vec![("target", json!({"type":"string"})),("normals", json!({"type":"array"}))], &["target","normals"], true)),
        mcp_tool("raf_scene_cinematic","Build a cinematic outdoor scene from a terrain recipe, atmosphere, particles, camera and optional detail kits.", schema(vec![("preset", json!({"type":"string","enum":["canyon","valley","mountains","hills"]})),("vehicle", json!({"type":"boolean"}))], &[], true)),
        mcp_tool("raf_assembly_socket_set","Create or replace a named assembly socket on an entity.", schema(vec![("target", json!({"type":"string"})),("name", json!({"type":"string"})),("position", json!({"type":"array"})),("rotation_deg", json!({"type":"array"}))], &["target","name"], true)),
        mcp_tool("raf_assembly_socket_attach","Parent a child entity to a named socket on another entity.", schema(vec![("parent", json!({"type":"string"})),("child", json!({"type":"string"})),("socket", json!({"type":"string"}))], &["parent","child","socket"], true)),
        mcp_tool("raf_mesh_revert","Discard the editable override and restore the original shape or static mesh reference.",modeling_schema("revert",true)),
        mcp_tool("raf_mesh_enter","Create an editable override of a primitive or a referenced static GLB/GLTF. Keeps the source for revert; animated or oversized sources are rejected.",modeling_schema("enter",true)),
        mcp_tool("raf_mesh_export", "Export reusable GLB with UVs, normals, face materials and embedded project textures. No overwrites or baked instance transforms.", modeling_schema("export", true)),
        mcp_tool("raf_model_generate_external", "Request a static GLB through the configured local studio or HTTP service. Poll raf_asset_job_status with the returned job. Only use an approved transport. Remote work may incur charges.", schema(vec![
            ("prompt", json!({"type":"string","minLength":1,"maxLength":16384})),
            ("name", json!({"type":"string","minLength":1,"maxLength":128})),
            ("transport",json!({"type":"string","enum":["local","http"]})),
        ], &["prompt", "name"], true)),
        mcp_tool("raf_model_import_source", "Convert an authoring document with the configured application and import its validated GLB, materials and metadata. The original remains unchanged.",schema(vec![
            ("source",json!({"type":"string","maxLength":4096})),("name",json!({"type":"string","minLength":1,"maxLength":128}))
        ],&["source","name"],true)),
        mcp_tool("raf_asset_job_status","Read a model, conversion or image job without waiting inside a tool call.",schema(vec![("job",json!({"type":"string"}))],&["job"],false)),
        mcp_tool("raf_asset_job_cancel","Cancel a pending asset operation. An already submitted remote provider job may continue remotely.",schema(vec![("job",json!({"type":"string"}))],&["job"],true)),
        mcp_tool(
            "raf_project_snapshot",
            "Read the compact project snapshot: active session, revision, scene identity, workspace and asset counts. Use this before authoring.",
            schema(Vec::new(), &[], false),
        ),
        mcp_tool(
            "raf_scene_outline",
            "Read the scene hierarchy. By default every node in scope is returned as a compact identity/navigation item; pass detail=full for every property, or omit limit to return all nodes (cursor/limit are optional pagination). Use raf_scene_inspect for exact targets.",
            schema(
                vec![
                    ("root", json!({"type":"string","description":"Optional root ref, UUID, name or path to scope the outline."})),
                    ("depth", json!({"type":"integer","minimum":0,"description":"Optional maximum hierarchy depth; omit for every level."})),
                    ("detail", json!({"type":"string","enum":["compact","full"],"description":"Per-item detail: compact (default) or full complete properties."})),
                    ("cursor", json!({"type":"integer","minimum":0,"description":"Optional zero-based cursor; omit to start at the first item."})),
                    ("limit", json!({"type":"integer","minimum":0,"description":"Optional maximum items; omit or pass 0 to return every node."})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_scene_query",
            "Find scene entities by name, path, asset, primitive, semantic role, tags or current selection without scanning project files. Returns all matches by default as compact identity/navigation items; pass detail=full for every property or limit/cursor to paginate.",
            schema(
                vec![
                    ("query", json!({"type":"string"})),
                    ("root", json!({"type":"string","description":"Optional root ref, UUID, name or path to scope the query."})),
                    ("primitive", json!({"type":"string","enum":["group","empty","cube","sphere","plane","cylinder", "capsule"]})),
                    ("semantic_role", json!({"type":"string","description":"Exact role or parent role prefix."})),
                    ("tags", json!({"type":"array","items":{"type":"string"}})),
                    ("match_all_tags", json!({"type":"boolean"})),
                    ("selected_only", json!({"type":"boolean"})),
                    ("include_hidden", json!({"type":"boolean"})),
                    ("detail", json!({"type":"string","enum":["compact","full"],"description":"Per-item detail: compact (default) or full complete properties."})),
                    ("cursor", json!({"type":"integer","minimum":0,"description":"Optional zero-based cursor; omit to start at the first item."})),
                    ("limit", json!({"type":"integer","minimum":0,"description":"Optional maximum items; omit or pass 0 to return every match."})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_scene_digest",
            "Read one scene snapshot: counts, hierarchy roots, bounds, cameras, component coverage, semantic roles and optional overlaps. Per-entity items are omitted by default; pass include_items=true to list them (detail=full for complete properties). No pagination is applied unless limit/cursor is passed.",
            schema(
                vec![
                    ("root", json!({"type":"string"})),
                    ("check_collisions", json!({"type":"boolean"})),
                    ("include_items", json!({"type":"boolean","description":"Include per-entity items; defaults to false."})),
                    ("detail", json!({"type":"string","enum":["compact","full"],"description":"Per-item detail when include_items=true."})),
                    ("cursor", json!({"type":"integer","minimum":0})),
                    ("limit", json!({"type":"integer","minimum":0,"description":"Optional maximum items; omit or pass 0 to return every item."})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_scene_program",
            "Compile a World Program into a persistent plan without mutating the scene. Supports kits, archetypes, grids, paths, scatter, stable keys, budget checks, design preview and overlap evidence. Commit with raf_scene_commit.",
            schema(
                vec![
                    ("mode", json!({"type":"string","enum":["build","reconcile"]})),
                    ("parent", json!({"type":"string"})),
                    ("design_profile", json!({"type":"string","enum":["generic","real_world","building","supermarket","parking","outdoor"]})),
                    ("archetypes", json!({"type":"object"})),
                    ("groups", json!({"type":"array","maxItems":512,"items":{"type":"object"}})),
                    ("entities", json!({"type":"array","maxItems":4096,"items":raf_core::scene::editable::procedural::schemas::world_entity_schema()})),
                    ("operations", json!({"type":"array","maxItems":2048,"items":raf_core::scene::editable::procedural::schemas::world_operation_schema()})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_scene_commit",
            "Commit a compiled World Plan by id after checking the scene fingerprint. Returns a plan-level undo token and structured diff.",
            schema(vec![("plan_id", json!({"type":"string","minLength":1}))], &["plan_id"], true),
        ),
        mcp_tool(
            "raf_scene_patch",
            "Compile a keyed patch against the current world using reconcile semantics. Stable keys update in place, missing keys are created and unmentioned nodes are preserved.",
            schema(
                vec![
                    ("mode", json!({"type":"string","enum":["reconcile"]})),
                    ("parent", json!({"type":"string"})),
                    ("design_profile", json!({"type":"string","enum":["generic","real_world","building","supermarket","parking","outdoor"]})),
                    ("archetypes", json!({"type":"object"})),
                    ("groups", json!({"type":"array","maxItems":512,"items":{"type":"object"}})),
                    ("entities", json!({"type":"array","maxItems":4096,"items":raf_core::scene::editable::procedural::schemas::world_entity_schema()})),
                    ("operations", json!({"type":"array","maxItems":2048,"items":raf_core::scene::editable::procedural::schemas::world_operation_schema()})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_scene_cancel",
            "Cancel an uncommitted World Plan so it cannot be applied later. Committed plans must be reverted with undo.",
            schema(vec![("plan_id", json!({"type":"string","minLength":1}))], &["plan_id"], true),
        ),
        mcp_tool(
            "raf_world_brief",
            "Read or write the persistent World Brief that keeps art direction, scale, gameplay loop, constraints and acceptance criteria coherent across turns.",
            schema(
                vec![
                    ("action", json!({"type":"string","enum":["read","write"]})),
                    ("brief", json!({"type":"object"})),
                    ("content", json!({"type":"string"})),
                ],
                &["action"],
                true,
            ),
        ),
        mcp_tool(
            "raf_world_recipe",
            "Capture a compiled plan as a reusable recipe, list and inspect recipes, or instantiate one as a fresh reviewable plan.",
            schema(
                vec![
                    ("action", json!({"type":"string","enum":["save","list","show","delete","apply"]})),
                    ("name", json!({"type":"string","minLength":1})),
                    ("plan_id", json!({"type":"string"})),
                    ("description", json!({"type":"string"})),
                    ("tags", json!({"type":"array","items":{"type":"string"},"maxItems":32})),
                ],
                &["action"],
                true,
            ),
        ),
        mcp_tool(
            "raf_world_script",
            "Run a sandboxed Rhai authoring script that can only emit a World Program, then compile it into a reviewable plan without mutating the scene.",
            schema(
                vec![
                    ("script", json!({"type":"string","description":"Rhai source using only the world:: authoring namespace."})),
                    ("file", json!({"type":"string","description":"Project-relative .rhai file."})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_scene_visual_diff",
            "Compare before/after project images, report changed ratio and bounds, and return an annotated PNG diff artifact.",
            schema(
                vec![
                    ("before", json!({"type":"string"})),
                    ("after", json!({"type":"string"})),
                    ("output", json!({"type":"string"})),
                    ("threshold", json!({"type":"number","minimum":0,"maximum":255})),
                    ("save", json!({"type":"boolean"})),
                ],
                &["before", "after"],
                false,
            ),
        ),
        mcp_tool(
            "raf_scene_spatial_map",
            "Read world-space bounds, scene extents, visible renderable entities and conservative overlaps for a scene scope before layout changes. Returns all nodes in scope by default; detail=full adds complete scene item properties.",
            schema(
                vec![
                    ("root", json!({"type":"string","description":"Optional root ref, UUID, name or path to scope the map."})),
                    ("include_hidden", json!({"type":"boolean"})),
                    ("check_collisions", json!({"type":"boolean"})),
                    ("detail", json!({"type":"string","enum":["compact","full"],"description":"Per-item detail: compact (default) or full complete properties."})),
                    ("cursor", json!({"type":"integer","minimum":0})),
                    ("limit", json!({"type":"integer","minimum":0,"description":"Optional maximum items; omit or pass 0 to return every node."})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_scene_overlaps",
            "Check world-space overlaps and return penetration plus deterministic scene_snap repair suggestions. Omitting max_pairs returns every overlapping pair.",
            schema(
                vec![
                    ("root", json!({"type":"string"})),
                    ("include_hidden", json!({"type":"boolean"})),
                    ("margin", json!({"type":"number","minimum":0})),
                    ("max_pairs", json!({"type":"integer","minimum":0,"description":"Optional maximum pairs; omit or pass 0 to return every pair."})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_scene_navigation_audit",
            "Static walkability and reachability audit on authored AABBs. Samples a bounded grid, expands obstacles by an agent radius and BFS-checks spawn-to-goal reachability without Play or Runtime.",
            schema(
                vec![
                    ("root", json!({"type":"string"})),
                    ("spawn", json!({"type":"string"})),
                    ("goals", json!({"type":"array","items":{"type":"string"}})),
                    ("resolution", json!({"type":"number","minimum":0.1,"maximum":8})),
                    ("agent_radius", json!({"type":"number","minimum":0,"maximum":8})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_scene_diff",
            "Read retained created, updated and deleted scene UUIDs since a known revision.",
            schema(
                vec![("from_revision", json!({"type":"integer","minimum":0}))],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_scene_design_audit",
            "Audit whether a bounded scene scope reads as an intentional real-world place. This is read-only evidence for the next repair step.",
            schema(
                vec![
                    ("root", json!({"type":"string"})),
                    ("design_profile", json!({"type":"string","enum":["generic","real_world","building","store","supermarket","parking","outdoor"]})),
                    ("required_features", json!({"type":"array","items":{"type":"string","enum":["floor","enclosure","entrance","circulation","roof","primary_modules","details"]},"maxItems":7})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_scene_inspect",
            "Inspect exact entities by ref, UUID, path or exact name and return complete properties for every target; selection is the fallback when targets are omitted.",
            schema(
                vec![
                    ("target", json!({"type":"string"})),
                    ("targets", json!({"type":"array","items":{"type":"string"}})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_selection_get",
            "Read the live scene selection with UUID-first references and compact entity details.",
            schema(Vec::new(), &[], false),
        ),
        mcp_tool(
            "raf_viewport_capture",
            "Capture the attached Game scene as a PNG image for visual inspection. Use view=current for the last editor frame or front/back/left/right/top/bottom/isometric/custom for a framed angle. Targets default to the selection; frame=scene fits the whole scene. The MCP result includes the PNG as image content when the project artifact is available. This never starts Play mode.",
            schema(
                vec![
                    ("refresh", json!({"type":"boolean"})),
                    ("preset", json!({"type":"string","enum":["single","contact_sheet","top_down_map"]})),
                    ("contact_sheet", json!({"type":"boolean"})),
                    ("top_down", json!({"type":"boolean"})),
                    ("overlays", json!({"type":"array","items":{"type":"string","enum":["all","bounds","colliders","grid","labels"]},"maxItems":5})),
                    ("grid", json!({"type":"number","exclusiveMinimum":0})),
                    ("view", json!({"type":"string","enum":["current","front","back","left","right","top","bottom","isometric","custom"]})),
                    ("frame", json!({"type":"string","enum":["selection","scene"]})),
                    ("target", json!({"type":"string"})),
                    ("targets", json!({"type":"array","items":{"type":"string"}})),
                    ("yaw_deg", json!({"type":"number"})),
                    ("pitch_deg", json!({"type":"number"})),
                    ("distance", json!({"type":"number","exclusiveMinimum":0})),
                    ("padding", json!({"type":"number","minimum":1,"maximum":3})),
                    ("width", json!({"type":"integer","minimum":128,"maximum":1024})),
                    ("height", json!({"type":"integer","minimum":128,"maximum":1024})),
                    ("highlight_selection", json!({"type":"boolean"})),
                    ("label", json!({"type":"string"})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_scene_top_down_map",
            "Render a metric top-down XZ schematic of the attached Game scene with bounds, colliders, grid and labels. Returns the PNG plus structured entity/collider/bounds metadata. This never starts Play or Runtime.",
            schema(
                vec![
                    ("root", json!({"type":"string"})),
                    ("width", json!({"type":"integer","minimum":256,"maximum":2048})),
                    ("height", json!({"type":"integer","minimum":256,"maximum":2048})),
                    ("overlays", json!({"type":"array","items":{"type":"string","enum":["all","bounds","colliders","grid","labels"]},"maxItems":5})),
                    ("grid", json!({"type":"number","exclusiveMinimum":0})),
                    ("label", json!({"type":"string"})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_scene_visual_review",
            "Ask the configured vision-capable reviewer model to inspect one to four project captures and return structured scores, findings and fixes. Returns a structured vision_unavailable fallback when no vision model is configured; it never starts Play or Runtime.",
            schema(
                vec![
                    ("images", json!({"type":"array","items":{"type":"string"},"maxItems":4})),
                    ("image", json!({"type":"string"})),
                    ("focus", json!({"type":"string"})),
                    ("brief", json!({"type":"object"})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_task_list",
            "List the current native Agent task in the attached editor.",
            schema(Vec::new(), &[], false),
        ),
        mcp_tool(
            "raf_task_get",
            "Read one native Agent task snapshot by id.",
            schema(vec![("id", json!({"type":"string","minLength":1}))], &["id"], false),
        ),
        mcp_tool(
            "raf_task_events",
            "Read retained native Agent task progress events after a sequence.",
            schema(vec![("since", json!({"type":"integer","minimum":0}))], &[], false),
        ),
        mcp_tool(
            "raf_task_cancel",
            "Request cooperative cancellation of the active native Agent task.",
            schema(vec![("id", json!({"type":"string","minLength":1}))], &["id"], false),
        ),
        mcp_tool(
            "raf_asset_inspect",
            "Inspect one imported asset by path and report kind, usage and scene references.",
            schema(
                vec![
                    ("target", json!({"type":"string","minLength":1})),
                ],
                &["target"],
                false,
            ),
        ),
        mcp_tool(
            "raf_assets_search",
            "Search the project asset catalog and report whether each asset is used by the live scene. Returns every match by default; cursor/limit are optional pagination.",
            schema(
                vec![
                    ("query", json!({"type":"string"})),
                    ("usage", json!({"type":"string","enum":["all","used","unused"]})),
                    ("kind", json!({"type":"string","enum":["image","model","audio","script","data","file"]})),
                    ("cursor", json!({"type":"integer","minimum":0})),
                    ("limit", json!({"type":"integer","minimum":0,"description":"Optional maximum items; omit or pass 0 to return every match."})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_assets_recommend",
            "Rank imported project assets for an authoring intent and explain every match.",
            schema(
                vec![
                    ("dimensions", json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","exclusiveMinimum":0}})),
                    ("style", json!({"type":"string"})),
                    ("max_triangles", json!({"type":"integer","minimum":1,"maximum":1_000_000})),
                    ("up",json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}})),
                    ("forward",json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}})),
                    ("surface_normal",json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}})),
                    ("with_previews",json!({"type":"boolean"})),
                    ("intent", json!({"type":"string","minLength":1})),
                    ("kind", json!({"type":"string","enum":["image","model","audio","script","data","file"]})),
                    ("limit", json!({"type":"integer","minimum":0,"description":"Optional maximum recommendations; defaults to 8; pass 0 for the default."})),
                ],
                &["intent"],
                false,
            ),
        ),
        mcp_tool(
            "raf_scripts_search",
            "List scripts attached to scene entities, searchable by path. Returns every match by default; cursor/limit are optional pagination.",
            schema(
                vec![
                    ("query", json!({"type":"string"})),
                    ("cursor", json!({"type":"integer","minimum":0})),
                    ("limit", json!({"type":"integer","minimum":0,"description":"Optional maximum items; omit or pass 0 to return every match."})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_script_list",
            "List project scripts and attached scene references without starting Play. Returns every script by default; cursor/limit are optional pagination.",
            schema(
                vec![
                    ("query", json!({"type":"string"})),
                    ("cursor", json!({"type":"integer","minimum":0})),
                    ("limit", json!({"type":"integer","minimum":0,"description":"Optional maximum items; omit or pass 0 to return every script."})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_script_create",
            "Create a script file from the project template. Use raf_script_write when you already have complete source.",
            schema(
                vec![
                    ("lang", json!({"type":"string","enum":["rhai","cpp"]})),
                    ("name", json!({"type":"string"})),
                ],
                &["name"],
                true,
            ),
        ),
        mcp_tool(
            "raf_script_write",
            "Validate and write complete Rhai gameplay source into the project scripts folder. The source is compiled before disk replacement; overwrite is explicit.",
            schema(
                vec![
                    ("file", json!({"type":"string","description":"Project-relative .rhai path, for example scripts/player.rhai."})),
                    ("content", json!({"type":"string","description":"Complete Rhai source."})),
                    ("overwrite", json!({"type":"boolean"})),
                ],
                &["file","content"],
                true,
            ),
        ),
        mcp_tool(
            "raf_script_attach",
            "Attach a project script to a scene entity.",
            schema(
                vec![
                    ("file", json!({"type":"string"})),
                    ("entity", json!({"type":"string"})),
                ],
                &["file","entity"],
                true,
            ),
        ),
        mcp_tool(
            "raf_script_validate",
            "Compile and validate a project script without starting Play.",
            schema(vec![("file", json!({"type":"string"}))], &["file"], false),
        ),
        mcp_tool(
            "raf_script_api_catalog",
            "Read the registered Rhai gameplay API catalog. Filter by query, domain or host (play or script.run); this does not require a project or scene.",
            schema(
                vec![
                    ("query", json!({"type":"string","description":"Case-insensitive substring matched against API names, signatures, domains, summaries and examples."})),
                    ("domain", json!({"type":"string","description":"Exact API domain such as navigation, crowd, inventory, grab, ui or scene."})),
                    ("host", json!({"type":"string","enum":["play","script.run"],"description":"Keep only APIs available in the selected host."})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_script_run",
            "Run one script on a cloned scene without starting Play. Optional entity keeps that entity as the behavior owner and preserves its typed parameters. Optional ticks and keys exercise update, fixed-update, bounded physics and late-update with synthetic input. The editor document is never mutated.",
            schema(
                vec![
                    ("file", json!({"type":"string","description":"Project-relative .rhai path."})),
                    ("entity", json!({"type":"string","description":"Optional owner reference; defaults to a temporary __script_run__ root."})),
                    ("ticks", json!({"type":"integer","minimum":0,"maximum":600})),
                    ("keys", json!({"type":"array","items":{"type":"string"},"maxItems":16,"description":"Held key names such as w, space, shift or arrow_left."})),
                ],
                &["file"],
                false,
            ),
        ),
        mcp_tool(
            "raf_behavior_attach",
            "Attach an authored behavior to an entity through the shared behavior kernel.",
            schema(
                vec![
                    ("target", json!({"type":"string"})),
                    ("source", json!({"type":"string"})),
                ],
                &["target","source"],
                true,
            ),
        ),
        mcp_tool(
            "raf_lighting_inspect",
            "Read authored Sun, Sky, Shadow, Clock and world wind values with supported property bounds.",
            schema(
                vec![("wind_sample", json!({"type":"object","properties":{
                    "position":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},
                    "seconds":{"type":"number","minimum":0}
                },"required":["position"],"additionalProperties":false}))],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_lighting_set",
            "Set world lighting or wind atomically. Query raf_lighting_inspect for paths and bounds. For wind, use wind.enabled, wind.direction_deg, wind.elevation_deg, wind.speed_mps, wind.gust_mps, wind.gust_hz and wind.affects_physics. Dynamic bodies opt in through rigid_body.wind_area_m2.",
            schema(
                vec![
                    ("patch", json!({"type":"object","maxProperties":20})),
                    ("property", json!({"type":"string"})),
                    ("value", json!({})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_lighting_reset",
            "Reset one authored environment property. Omitting property resets lighting and preserves wind.",
            schema(vec![("property", json!({"type":"string"}))], &[], true),
        ),
        mcp_tool(
            "raf_game_completion_audit",
            "Audit whether the attached Game foundation is playable rather than geometry alone: renderable geometry, camera/startup camera, lighting, attached scripts, gameplay signals, enabled systems, missing pieces, and next actions. Per-script reports are included unless include_scripts=false.",
            schema(
                vec![("include_scripts", json!({"type":"boolean","description":"Include per-script reports; defaults to true for CLI/MCP audit clients."}))],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_project_health",
            "Check a bounded scene scope for identity, duplicate names, hierarchy reachability and missing asset references. Use root to avoid unrelated legacy scenes.",
            schema(
                vec![
                    ("root", json!({"type":"string"})),
                    ("strict", json!({"type":"boolean"})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_diagnostics",
            "Run the compact project health diagnostics used before and after authoring.",
            schema(Vec::new(), &[], false),
        ),
        mcp_tool(
            "raf_scene_verify",
            "Verify targets, hierarchy, transforms, expected counts and optional AABB collisions after a mutation. Scope checks with root and never infer success from model text alone.",
            schema(
                vec![
                    ("root", json!({"type":"string"})),
                    ("target", json!({"type":"string"})),
                    ("targets", json!({"type":"array","items":{"type":"string"}})),
                    ("expected_count", json!({"type":"integer","minimum":0})),
                    ("expected_names", json!({"type":"array","items":{"type":"string"},"maxItems":128})),
                    ("expected", json!({
                        "type":"object",
                        "properties": {
                            "primitive": {"type":"string","enum":["empty","cube","sphere","plane","cylinder", "capsule","group"]},
                            "transform": transform_schema(),
                            "color_rgba": {"type":"array","minItems":3,"maxItems":4,"items":{"type":"integer","minimum":0,"maximum":255}},
                            "parent": {"type":"string"}
                        },
                        "additionalProperties": false
                    })),
                    ("check_collisions", json!({"type":"boolean"})),
                    ("include_hidden", json!({"type":"boolean","description":"Include hidden entities in verification."})),
                    ("collider_only", json!({"type":"boolean","description":"Use collider bounds rather than renderable bounds for collision checks."})),
                    ("ignore_pairs", json!({
                        "type":"array",
                        "description":"Pairs of entity UUIDs (or entity:<UUID> references) to ignore during collision checks. Names are not accepted.",
                        "items":{"anyOf":[
                            {"type":"array","items":{"type":"string"},"minItems":2,"maxItems":2},
                            {"type":"object","properties":{"a":{"type":"string"},"b":{"type":"string"}},"required":["a","b"],"additionalProperties":false}
                        ]}
                    })),
                    ("strict", json!({"type":"boolean"})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_transaction_undo",
            "Roll back the exact attached Game scene mutation represented by a scoped undo token.",
            schema(
                vec![("token", json!({"type":"string","minLength":1}))],
                &["token"],
                true,
            ),
        ),
        mcp_tool(
            "raf_scene_create",
            "Create one semantic scene entity through the shared game command kernel. Use a stable parent ref when possible.",
            schema(scene_create_properties(), &["name"], true),
        ),
        mcp_tool(
            "raf_scene_update",
            "Update one scene entity by stable ref, UUID, path or exact name. Unspecified transform fields remain unchanged.",
            schema(scene_update_properties(), &["target"], true),
        ),
        mcp_tool(
            "raf_scene_reparent",
            "Move an existing scene subtree to a new group while preserving its world transform by default.",
            schema(
                vec![
                    ("target", json!({"type":"string"})),
                    ("parent", json!({"type":"string"})),
                    ("preserve_world", json!({"type":"boolean"})),
                ],
                &["target"],
                true,
            ),
        ),
        mcp_tool(
            "raf_scene_duplicate",
            "Duplicate a scene subtree into an optional parent or repeated offset array.",
            schema(
                vec![
                    ("target", json!({"type":"string"})),
                    ("parent", json!({"type":"string"})),
                    ("name", json!({"type":"string"})),
                    ("offset", json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}})),
                    ("count", json!({"type":"integer","minimum":1,"maximum":128})),
                    ("axis", json!({"type":"string","enum":["x","y","z"]})),
                    ("spacing", json!({"type":"number"})),
                    ("preserve_world", json!({"type":"boolean"})),
                ],
                &["target"],
                true,
            ),
        ),
        mcp_tool(
            "raf_scene_snap",
            "Snap an entity to the grid, world floor, or another entity's world bounds.",
            schema(
                vec![
                    ("target", json!({"type":"string"})),
                    ("mode", json!({"type":"string","enum":["grid","floor","surface"]})),
                    ("snap_to", json!({"type":"string"})),
                    ("axis", json!({"type":"string","enum":["x","y","z"]})),
                    ("placement", json!({"type":"string","enum":["before","after","center"]})),
                    ("gap", json!({"type":"number","minimum":0})),
                    ("grid", json!({"type":"number","exclusiveMinimum":0})),
                ],
                &["target", "mode"],
                true,
            ),
        ),
        mcp_tool(
            "raf_scene_instantiate_template",
            "Instantiate one or more registered native scene templates with parent and transform controls.",
            schema(
                vec![
                    ("kind", json!({"type":"string"})),
                    ("name", json!({"type":"string"})),
                    ("parent", json!({"type":"string"})),
                    ("transform", transform_schema()),
                    ("count", json!({"type":"integer","minimum":1,"maximum":64})),
                    ("axis", json!({"type":"string","enum":["x","y","z"]})),
                    ("spacing", json!({"type":"number"})),
                ],
                &["kind"],
                true,
            ),
        ),
        mcp_tool(
            "raf_scene_build",
            "Apply an ordered semantic scene build through the shared kernel. For real-world places, build the named envelope, floor, boundaries, entrances and circulation before repeated modules and details; use stable_key and semantic_role. Prefer this for multi-entity construction and use dry_run first.",
            schema(
                vec![
                    ("parent", json!({"type":"string","description":"Optional existing group that receives the generated structure."})),
                    ("design_profile", json!({"type":"string","enum":["generic","real_world","building","supermarket","parking","outdoor"],"description":"Optional contract that rejects incomplete real-world structure before mutation."})),
                    ("groups", json!({"type":"array","maxItems":32,"items":scene_group_input_schema()})),
                    ("entities", json!({"type":"array","maxItems":128,"items":scene_entity_input_schema()})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_scene_reconcile",
            "Apply a keyed desired scene state. Existing stable_key values are updated instead of duplicated; use dry_run first.",
            scene_reconcile_input_schema(),
        ),
        mcp_tool(
            "raf_scene_repair",
            "Apply explicit audit-driven scene repairs atomically inside a bounded scope. The server never invents geometry from prose; use the audit and spatial map first.",
            schema(
                vec![
                    ("root", json!({"type":"string","description":"Optional audited root ref, UUID, name or path."})),
                    ("operations", json!({"type":"array","minItems":1,"maxItems":512,"items":batch_operation_input_schema()})),
                ],
                &["operations"],
                true,
            ),
        ),
        mcp_tool(
            "raf_scene_plan",
            "Preview a semantic scene build without mutating the editor. The server forces dry_run=true.",
            schema(
                vec![
                    ("parent", json!({"type":"string","description":"Optional existing group that receives the generated structure."})),
                    ("design_profile", json!({"type":"string","enum":["generic","real_world","building","supermarket","parking","outdoor"],"description":"Optional contract used by the preview validator."})),
                    ("groups", json!({"type":"array","maxItems":32,"items":scene_group_input_schema()})),
                    ("entities", json!({"type":"array","maxItems":128,"items":scene_entity_input_schema()})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_scene_apply",
            "Apply a previously planned semantic scene build through the shared kernel after approval.",
            schema(
                vec![
                    ("parent", json!({"type":"string","description":"Optional existing group that receives the generated structure."})),
                    ("design_profile", json!({"type":"string","enum":["generic","real_world","building","supermarket","parking","outdoor"],"description":"Optional contract checked before applying the planned structure."})),
                    ("groups", json!({"type":"array","maxItems":32,"items":scene_group_input_schema()})),
                    ("entities", json!({"type":"array","maxItems":128,"items":scene_entity_input_schema()})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_scene_batch",
            "Apply a bounded ordered batch of semantic scene operations atomically; use only for operations that belong together.",
            schema(
                vec![("operations", json!({"type":"array","minItems":1,"maxItems":512,"items":batch_operation_input_schema()}))],
                &["operations"],
                true,
            ),
        ),
        mcp_tool(
            "raf_performance",
            "Read the live editor performance window: FPS, frame/CPU/GPU time, draw calls, uploads, hitches and an automatic bottleneck diagnosis. Requires a live attached editor viewport.",
            schema(
                vec![(
                    "window_seconds",
                    json!({"type":"number","minimum":0.5,"maximum":600,"description":"Sampling window in seconds; defaults to the last 5 seconds."}),
                )],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_benchmark_start",
            "Start a timed frame benchmark on the attached editor viewport. Keep the viewport active, then poll raf_benchmark_status or finish early with raf_benchmark_stop.",
            schema(
                vec![
                    ("seconds", json!({"type":"number","minimum":1,"maximum":600,"description":"Measured duration in seconds; defaults to 10."})),
                    ("warmup_seconds", json!({"type":"number","minimum":0,"maximum":60,"description":"Discarded warmup in seconds; defaults to 2."})),
                    ("label", json!({"type":"string","description":"Optional human label used in the benchmark id and report."})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_benchmark_status",
            "Read progress for the active benchmark; when no run is active, load a saved report by id instead.",
            schema(
                vec![("id", json!({"type":"string","minLength":1,"description":"Optional active benchmark id or saved report id."}))],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_benchmark_stop",
            "Finish the active benchmark now, persist the report and return its measured summary.",
            schema(
                vec![("id", json!({"type":"string","minLength":1,"description":"Optional id that must match the active benchmark."}))],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_benchmark_cancel",
            "Cancel the active benchmark and discard its samples without saving a report.",
            schema(Vec::new(), &[], false),
        ),
        mcp_tool(
            "raf_benchmark_list",
            "List saved benchmark reports for the project with FPS, p95 frame time, verdict and measurement environment.",
            schema(Vec::new(), &[], false),
        ),
        mcp_tool(
            "raf_benchmark_compare",
            "Compare two saved benchmark reports and report FPS and frame-time deltas, comparability warnings and an improved, regressed or incomparable verdict.",
            schema(
                vec![
                    ("a", json!({"type":"string","minLength":1,"description":"Baseline benchmark id."})),
                    ("b", json!({"type":"string","minLength":1,"description":"Candidate benchmark id."})),
                ],
                &["a", "b"],
                false,
            ),
        ),
        mcp_tool(
            "raf_electronics_generate_circuit",
            "Generate a validated schematic template (led, voltage_divider or rc_low_pass) with anchored wires, named nets, DRC/ERC and DC simulation summary. Requires confirm=true on the headless CLI/MCP host; dry_run previews without writing. The editor adapter records the whole generation as one undoable transaction.",
            schema(
                vec![
                    ("kind", json!({"type":"string","enum":["led","voltage_divider","rc_low_pass"],"default":"led"})),
                    ("voltage", json!({"type":"number","minimum":0.1,"maximum":1000,"description":"Supply voltage in volts (default 9)."})),
                    ("resistance", json!({"type":"string","maxLength":32,"description":"Series resistor or divider R1 value."})),
                    ("resistance_2", json!({"type":"string","maxLength":32,"description":"Divider R2 value."})),
                    ("capacitance", json!({"type":"string","maxLength":32,"description":"RC low-pass capacitor value."})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_create",
            "Create or replace a standalone project .rterrain asset manifest with validated size, chunk, sampling, generator, climate, layers and height budgets. It creates a standalone manifest only and does not create scene nodes or bake pages; use raf_terrain_world_create for a world with a Terrain Root, regions and optional pages. Requires confirm=true; dry_run previews without writing.",
            schema(
                vec![
                    ("path", json!({"type":"string","minLength":1,"maxLength":512})),
                    ("recipe", json!({"type":"string","maxLength":512})),
                    ("name", json!({"type":"string","maxLength":128})),
                    ("seed", json!({"type":"integer"})),
                    ("size", json!({"type":"number","exclusiveMinimum":0})),
                    ("size_m", json!({"type":"number","exclusiveMinimum":0})),
                    ("chunk_size", json!({"type":"number","exclusiveMinimum":0})),
                    ("chunk_size_m", json!({"type":"number","exclusiveMinimum":0})),
                    ("resolution", json!({"type":"number","exclusiveMinimum":0})),
                    ("height_resolution_m", json!({"type":"number","exclusiveMinimum":0})),
                    ("height_scale", json!({"type":"number","minimum":0})),
                    ("height_scale_m", json!({"type":"number","minimum":0})),
                    ("base_height", json!({"type":"number"})),
                    ("base_height_m", json!({"type":"number"})),
                    ("extent", json!({"type":"string","enum":["bounded","endless"]})),
                    ("generator", json!({"type":"object"})),
                    ("climate", json!({"type":"object"})),
                    ("layers", json!({"type":"array","items":{"type":"object"}})),
                    ("layer_presets", json!({"type":"array","items":{"type":"object"}})),
                    ("starter_palette", json!({"type":"boolean"})),
                    ("collision", json!({"type":"boolean"})),
                    ("overwrite", json!({"type":"boolean"})),
                ],
                &["path"],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_world_create",
            "Create a terrain world: a validated .rterrain manifest, its protected Terrain Root and default region in the scene, optional extra regions and optional LOD0 bake. Requires confirm=true; dry_run previews without writing.",
            schema(
                vec![
                    ("path", json!({"type":"string","minLength":1,"maxLength":512})),
                    ("recipe", json!({"type":"string","maxLength":512})),
                    ("name", json!({"type":"string","maxLength":128})),
                    ("seed", json!({"type":"integer"})),
                    ("size", json!({"type":"number","exclusiveMinimum":0})),
                    ("size_m", json!({"type":"number","exclusiveMinimum":0})),
                    ("extent", json!({"type":"string","enum":["bounded","endless"]})),
                    ("chunk_size", json!({"type":"number","exclusiveMinimum":0})),
                    ("chunk_size_m", json!({"type":"number","exclusiveMinimum":0})),
                    ("resolution", json!({"type":"number","exclusiveMinimum":0})),
                    ("height_resolution_m", json!({"type":"number","exclusiveMinimum":0})),
                    ("height_scale", json!({"type":"number","minimum":0})),
                    ("height_scale_m", json!({"type":"number","minimum":0})),
                    ("base_height", json!({"type":"number"})),
                    ("base_height_m", json!({"type":"number"})),
                    ("collision", json!({"type":"boolean"})),
                    ("starter_palette", json!({"type":"boolean"})),
                    ("generator", json!({"type":"object"})),
                    ("climate", json!({"type":"object"})),
                    ("layers", json!({"type":"array","items":{"type":"object"}})),
                    ("layer_presets", json!({"type":"array","items":{"type":"object"}})),
                    ("regions", json!({"type":"array","items":{"type":"object"}})),
                    ("region_name", json!({"type":"string","maxLength":128})),
                    ("node", json!({"type":"string","maxLength":256})),
                    ("node_name", json!({"type":"string","maxLength":128})),
                    ("root_name", json!({"type":"string","maxLength":128})),
                    ("position", vec3_schema()),
                    ("origin", vec3_schema()),
                    ("x", json!({"type":"number"})),
                    ("y", json!({"type":"number"})),
                    ("z", json!({"type":"number"})),
                    ("overwrite", json!({"type":"boolean"})),
                    ("bake", json!({"type":"boolean"})),
                    ("bake_lods", json!({"type":"array","items":{"type":"integer","minimum":0,"maximum":8}})),
                ],
                &["path"],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_world_resize",
            "Set the edge length or Endless limit of a virgin terrain world. Writes no pages and does not generate terrain. Rejects worlds that already have authored pages or edits. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("size", json!({"type":"number","exclusiveMinimum":0})),
                    ("size_m", json!({"type":"number","exclusiveMinimum":0})),
                    ("extent", json!({"type":"string","enum":["bounded","endless"]})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_root_create",
            "Create a terrain world, Terrain Root and seed region in the scene from inline fields or a recipe, with optional placement, starter palette and initial LOD bake. Requires confirm=true; dry_run previews without writing.",
            schema(
                vec![
                    ("path", json!({"type":"string","minLength":1,"maxLength":512})),
                    ("recipe", json!({"type":"string","maxLength":512})),
                    ("name", json!({"type":"string","maxLength":128})),
                    ("seed", json!({"type":"integer"})),
                    ("size", json!({"type":"number","exclusiveMinimum":0})),
                    ("size_m", json!({"type":"number","exclusiveMinimum":0})),
                    ("extent", json!({"type":"string","enum":["bounded","endless"]})),
                    ("chunk_size", json!({"type":"number","exclusiveMinimum":0})),
                    ("chunk_size_m", json!({"type":"number","exclusiveMinimum":0})),
                    ("resolution", json!({"type":"number","exclusiveMinimum":0})),
                    ("height_resolution_m", json!({"type":"number","exclusiveMinimum":0})),
                    ("height_scale", json!({"type":"number","minimum":0})),
                    ("height_scale_m", json!({"type":"number","minimum":0})),
                    ("base_height", json!({"type":"number"})),
                    ("base_height_m", json!({"type":"number"})),
                    ("collision", json!({"type":"boolean"})),
                    ("starter_palette", json!({"type":"boolean"})),
                    ("generator", json!({"type":"object"})),
                    ("climate", json!({"type":"object"})),
                    ("layers", json!({"type":"array","items":{"type":"object"}})),
                    ("layer_presets", json!({"type":"array","items":{"type":"object"}})),
                    ("region_name", json!({"type":"string","maxLength":128})),
                    ("node", json!({"type":"string","maxLength":256})),
                    ("node_name", json!({"type":"string","maxLength":128})),
                    ("root_name", json!({"type":"string","maxLength":128})),
                    ("position", vec3_schema()),
                    ("origin", vec3_schema()),
                    ("x", json!({"type":"number"})),
                    ("y", json!({"type":"number"})),
                    ("z", json!({"type":"number"})),
                    ("overwrite", json!({"type":"boolean"})),
                    ("bake", json!({"type":"boolean"})),
                    ("bake_lods", json!({"type":"array","items":{"type":"integer","minimum":0,"maximum":8}})),
                ],
                &["path"],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_root_update",
            "Update terrain root metadata and world settings such as display or node name, collision, climate, layer presets, layers, starter palette, seed, generator, mode and extent; destructive changes need clear_pages=true. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("name", json!({"type":"string","maxLength":128})),
                    ("display_name", json!({"type":"string","maxLength":128})),
                    ("node_name", json!({"type":"string","maxLength":128})),
                    ("collision", json!({"type":"boolean"})),
                    ("climate", json!({"type":"object"})),
                    ("layer_presets", json!({"type":"array","items":{"type":"object"}})),
                    ("layers", json!({"type":"array","items":{"type":"object"}})),
                    ("starter_palette", json!({"type":"boolean"})),
                    ("seed", json!({"type":"integer"})),
                    ("generator", json!({"type":"object"})),
                    ("mode", json!({"type":"string","enum":["flat","procedural"]})),
                    ("extent", json!({"type":"string","enum":["bounded","endless"]})),
                    ("clear_pages", json!({"type":"boolean"})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_root_remove",
            "Remove the Terrain Root and its region nodes from the scene after confirmation. The .rterrain asset is preserved and the action can be undone. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("confirm_name", json!({"type":"string","maxLength":128})),
                    ("confirm_text", json!({"type":"string","maxLength":128})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_root_migrate",
            "Migrate legacy terrain nodes to the Terrain Root plus region scene model without touching page bytes. Requires confirm=true; dry_run previews.",
            schema(vec![("path", json!({"type":"string","maxLength":512}))], &[], true),
        ),
        mcp_tool(
            "raf_terrain_info",
            "Read terrain seed, extent, sampling, LOD, layers, regions and on-disk page coverage from the scene Terrain Root or a project-relative terrain path without modifying the asset.",
            schema(vec![("path", json!({"type":"string","maxLength":512}))], &[], false),
        ),
        mcp_tool(
            "raf_terrain_sculpt",
            "Sculpt authored terrain with a deterministic brush stamp, preset, explicit samples, stroke_path/polyline or polygon/lasso; supports region clipping, LOD selection and explicit page/chunk caps. Requires confirm=true; dry_run previews and reports affected chunks.",
            schema(
                vec![
                    ("path", json!({"type":"string","minLength":1,"maxLength":512})),
                    ("x", json!({"type":"number"})),
                    ("center_x", json!({"type":"number"})),
                    ("z", json!({"type":"number"})),
                    ("center_z", json!({"type":"number"})),
                    ("mode", json!({"type":"string"})),
                    ("radius", json!({"type":"number","exclusiveMinimum":0})),
                    ("radius_m", json!({"type":"number","exclusiveMinimum":0})),
                    ("strength", json!({"type":"number"})),
                    ("amplitude", json!({"type":"number"})),
                    ("frequency", json!({"type":"number","exclusiveMinimum":0})),
                    ("noise_seed", json!({"type":"integer"})),
                    ("step", json!({"type":"number","exclusiveMinimum":0})),
                    ("target_height", json!({"type":"number"})),
                    ("falloff", json!({"type":"string"})),
                    ("symmetry", json!({"type":"string"})),
                    ("spacing", json!({"type":"number","exclusiveMinimum":0})),
                    ("snap", json!({"type":"number","exclusiveMinimum":0})),
                    ("preset", json!({"type":"string"})),
                    ("stamp", json!({"type":"string"})),
                    ("samples", json!({"type":"array","items":{"type":"object"}})),
                    ("stroke_id", json!({"type":"string"})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("lod", json!({"type":"integer","minimum":0,"maximum":8})),
                    ("stroke_path", json!({"type":"string"})),
                    ("polyline", json!({"type":"string"})),
                    ("line", json!({"type":"string"})),
                    ("polygon", json!({"type":"array","items":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2}})),
                    ("lasso", json!({"type":"array","items":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2}})),
                    ("closed", json!({"type":"boolean"})),
                    ("max_pages", json!({"type":"integer","minimum":1})),
                    ("max_chunks", json!({"type":"integer","minimum":1})),
                ],
                &["path"],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_sample",
            "Read terrain height, normal, slope and layer data at one X/Z from the auto, disk, generated or flat source without mutating the asset. Coordinates default to terrain-local meters; space=world converts through the Terrain Root. Bounded points outside the terrain are rejected.",
            schema(
                vec![
                    ("path", json!({"type":"string","minLength":1,"maxLength":512})),
                    ("x", json!({"type":"number"})),
                    ("center_x", json!({"type":"number"})),
                    ("z", json!({"type":"number"})),
                    ("center_z", json!({"type":"number"})),
                    ("lod", json!({"type":"integer","minimum":0,"maximum":8})),
                    ("source", json!({"type":"string","enum":["auto","disk","generated","flat"]})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("space", json!({"type":"string","enum":["local","world"]})),
                ],
                &["path"],
                false,
            ),
        ),
        mcp_tool(
            "raf_terrain_raycast",
            "Cast a terrain-local ray and report the first surface hit, point, normal and distance from the auto, disk, generated or flat source.",
            schema(
                vec![
                    ("path", json!({"type":"string","minLength":1,"maxLength":512})),
                    ("origin", vec3_schema()),
                    ("x", json!({"type":"number"})),
                    ("y", json!({"type":"number"})),
                    ("z", json!({"type":"number"})),
                    ("direction", vec3_schema()),
                    ("dir", vec3_schema()),
                    ("dx", json!({"type":"number"})),
                    ("dy", json!({"type":"number"})),
                    ("dz", json!({"type":"number"})),
                    ("max_distance", json!({"type":"number","exclusiveMinimum":0})),
                    ("distance", json!({"type":"number","exclusiveMinimum":0})),
                    ("lod", json!({"type":"integer","minimum":0,"maximum":8})),
                    ("source", json!({"type":"string","enum":["auto","disk","generated","flat"]})),
                    ("step", json!({"type":"number","exclusiveMinimum":0})),
                    ("region", json!({"type":"string","maxLength":512})),
                ],
                &["path"],
                false,
            ),
        ),
        mcp_tool(
            "raf_terrain_deform",
            "Apply a bounded radial deformation to the authored height field: raise, lower, excavate, flatten, plane, smooth, noise, terrace, crater or ridge. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","minLength":1,"maxLength":512})),
                    ("center", vec3_schema()),
                    ("origin", vec3_schema()),
                    ("x", json!({"type":"number"})),
                    ("y", json!({"type":"number"})),
                    ("z", json!({"type":"number"})),
                    ("radius", json!({"type":"number","exclusiveMinimum":0})),
                    ("radius_m", json!({"type":"number","exclusiveMinimum":0})),
                    ("kind", json!({"type":"string","enum":["raise","lower","excavate","flatten","plane","smooth","noise","terrace","crater","ridge"]})),
                    ("mode", json!({"type":"string"})),
                    ("amount", json!({"type":"number"})),
                    ("amount_m", json!({"type":"number"})),
                    ("strength", json!({"type":"number"})),
                    ("falloff_power", json!({"type":"number","exclusiveMinimum":0})),
                    ("power", json!({"type":"number","exclusiveMinimum":0})),
                    ("flatten_height", json!({"type":"number"})),
                    ("target_height", json!({"type":"number"})),
                    ("amplitude", json!({"type":"number"})),
                    ("frequency", json!({"type":"number","exclusiveMinimum":0})),
                    ("noise_seed", json!({"type":"integer"})),
                    ("terrace_step", json!({"type":"number","exclusiveMinimum":0})),
                    ("step_m", json!({"type":"number","exclusiveMinimum":0})),
                    ("terrace_strength", json!({"type":"number"})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("lod", json!({"type":"integer","minimum":0,"maximum":8})),
                    ("max_pages", json!({"type":"integer","minimum":1})),
                    ("max_chunks", json!({"type":"integer","minimum":1})),
                ],
                &["path"],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_undo",
            "Undo one terrain page, region or road history entry identified by its undo token. Requires confirm=true.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("token", json!({"type":"string"})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_redo",
            "Redo one terrain page, region or road history entry identified by its undo token. Requires confirm=true.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("token", json!({"type":"string"})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_paint",
            "Paint or fill a material layer on authored terrain pages using a circular brush, region fill or stroke_path/polyline/polygon/lasso; layer pages stay normalized and are written atomically. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","minLength":1,"maxLength":512})),
                    ("x", json!({"type":"number"})),
                    ("center_x", json!({"type":"number"})),
                    ("z", json!({"type":"number"})),
                    ("center_z", json!({"type":"number"})),
                    ("radius", json!({"type":"number","exclusiveMinimum":0})),
                    ("radius_m", json!({"type":"number","exclusiveMinimum":0})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("fill", json!({"type":"boolean"})),
                    ("layer", json!({"type":"integer","minimum":0})),
                    ("strength", json!({"type":"number","minimum":0,"maximum":1})),
                    ("stroke_id", json!({"type":"string"})),
                    ("stroke_path", json!({"type":"string"})),
                    ("polyline", json!({"type":"string"})),
                    ("line", json!({"type":"string"})),
                    ("polygon", json!({"type":"array","items":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2}})),
                    ("lasso", json!({"type":"array","items":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2}})),
                    ("closed", json!({"type":"boolean"})),
                    ("lod", json!({"type":"integer","minimum":0,"maximum":8})),
                    ("max_pages", json!({"type":"integer","minimum":1})),
                    ("max_chunks", json!({"type":"integer","minimum":1})),
                ],
                &["path"],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_road",
            "Validate and apply add, update, remove or list road JSON against real scene RoadComponent nodes parented to the selected terrain, reporting centerline grade and collision state. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("json", json!({"type":"object"})),
                    ("max_grade", json!({"type":"number","exclusiveMinimum":0})),
                ],
                &["json"],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_bake",
            "Build and atomically write height and layer pages for the whole terrain, a region or a radius, defaulting to LOD 0 only. lods/all_lods select multiple LODs; explicit max_chunks/max_pages bound the work. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","minLength":1,"maxLength":512})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("x", json!({"type":"number"})),
                    ("center_x", json!({"type":"number"})),
                    ("z", json!({"type":"number"})),
                    ("center_z", json!({"type":"number"})),
                    ("radius", json!({"type":"number","exclusiveMinimum":0})),
                    ("radius_m", json!({"type":"number","exclusiveMinimum":0})),
                    ("lod", json!({"type":"integer","minimum":0,"maximum":8})),
                    ("lods", json!({"type":"array","items":{"type":"integer","minimum":0,"maximum":8}})),
                    ("all_lods", json!({"type":"boolean"})),
                    ("layers", json!({"type":"boolean"})),
                    ("include_layers", json!({"type":"boolean"})),
                    ("max_pages", json!({"type":"integer","minimum":1})),
                    ("budget", json!({"type":"integer","minimum":1})),
                    ("max_chunks", json!({"type":"integer","minimum":1})),
                ],
                &["path"],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_debug",
            "Read terrain page coverage, height range, layer-weight sums and chunk-grid diagnostics for the whole terrain or one region.",
            schema(
                vec![
                    ("path", json!({"type":"string","minLength":1,"maxLength":512})),
                    ("max_pages", json!({"type":"integer","minimum":1})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("lod", json!({"type":"integer","minimum":0,"maximum":8})),
                ],
                &["path"],
                false,
            ),
        ),
        mcp_tool(
            "raf_terrain_clear",
            "Delete physical terrain only: remove authored height/layer page files and region page records while keeping the Terrain Root, region nodes, .rterrain manifest, layers and regions. Optional region limits deletion to one region. Requires confirm=true; dry_run previews and undo restores the pages.",
            schema(
                vec![
                    ("path", json!({"type":"string","minLength":1,"maxLength":512})),
                    ("region", json!({"type":"string","maxLength":512})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_region_create",
            "Create a logical terrain region from bounds, polygon points or a lasso with optional name, seed, generator, climate, layers and selection flags. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("region_name", json!({"type":"string","maxLength":128})),
                    ("name", json!({"type":"string","maxLength":128})),
                    ("bounds", json!({"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4})),
                    ("points", json!({"type":"array","items":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2}})),
                    ("lasso", json!({"type":"array","items":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2}})),
                    ("snap", json!({"type":"number","exclusiveMinimum":0})),
                    ("seed", json!({"type":"integer"})),
                    ("region_seed", json!({"type":"integer"})),
                    ("generator", json!({"type":"object"})),
                    ("climate", json!({"type":"object"})),
                    ("layers", json!({"type":"array","items":{"type":"object"}})),
                    ("visible", json!({"type":"boolean"})),
                    ("locked", json!({"type":"boolean"})),
                    ("replace_default", json!({"type":"boolean"})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_region_update",
            "Update a terrain region name, seed, generator or climate override, layer stack, visibility or lock state. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("name", json!({"type":"string","maxLength":128})),
                    ("region_name", json!({"type":"string","maxLength":128})),
                    ("seed", json!({"type":"integer"})),
                    ("region_seed", json!({"type":"integer"})),
                    ("generator", json!({"type":"object"})),
                    ("climate", json!({"type":"object"})),
                    ("layers", json!({"type":"array","items":{"type":"object"}})),
                    ("visible", json!({"type":"boolean"})),
                    ("locked", json!({"type":"boolean"})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_region_split",
            "Split a terrain region by axis/coordinate or by polygon/lasso points while keeping shared page bytes. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("axis", json!({"type":"string","enum":["x","z"]})),
                    ("at", json!({"type":"number"})),
                    ("points", json!({"type":"array","items":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2}})),
                    ("lasso", json!({"type":"boolean"})),
                    ("new_name", json!({"type":"string","maxLength":128})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_region_merge",
            "Merge one or more terrain regions into a target or new region while keeping shared pages. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("regions", json!({"type":"array","items":{"type":"string"}})),
                    ("sources", json!({"type":"array","items":{"type":"string"}})),
                    ("name", json!({"type":"string","maxLength":128})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_region_resize",
            "Resize a terrain region to new bounds. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("bounds", json!({"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4})),
                ],
                &["bounds"],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_region_move",
            "Move a terrain region by a terrain-local DX/DZ offset. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("dx", json!({"type":"number"})),
                    ("dz", json!({"type":"number"})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_region_duplicate",
            "Duplicate a terrain region and its pages under a new name with an optional offset. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("offset", json!({"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2})),
                    ("dx", json!({"type":"number"})),
                    ("dz", json!({"type":"number"})),
                    ("new_name", json!({"type":"string","maxLength":128})),
                    ("name", json!({"type":"string","maxLength":128})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_region_remove",
            "Remove a terrain region and its pages after explicit confirmation. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("confirm_name", json!({"type":"string","maxLength":128})),
                    ("confirm_text", json!({"type":"string","maxLength":128})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_region_select",
            "Resolve or select a terrain region by name, UUID, all flag or terrain-local point without mutating the asset.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("name", json!({"type":"string","maxLength":128})),
                    ("all", json!({"type":"boolean"})),
                    ("x", json!({"type":"number"})),
                    ("z", json!({"type":"number"})),
                    ("point", json!({"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_terrain_region_grid",
            "Partition the world or a source region into a rows by columns grid of deterministic page-free regions with optional prefix, seeds, generator, climate and layers. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("bounds", json!({"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4})),
                    ("rows", json!({"type":"integer","minimum":1,"default":2})),
                    ("columns", json!({"type":"integer","minimum":1,"default":2})),
                    ("cols", json!({"type":"integer","minimum":1,"default":2})),
                    ("prefix", json!({"type":"string","maxLength":128})),
                    ("name_prefix", json!({"type":"string","maxLength":128})),
                    ("seed", json!({"type":"integer"})),
                    ("seed_base", json!({"type":"integer"})),
                    ("generator", json!({"type":"object"})),
                    ("climate", json!({"type":"object"})),
                    ("layers", json!({"type":"array","items":{"type":"object"}})),
                    ("replace_default", json!({"type":"boolean"})),
                    ("replace", json!({"type":"boolean"})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_region_generate",
            "Generate macro procedural height and layer pages for a region, bounds or every region, defaulting to LOD0 with no hidden page cap unless max_pages is passed. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("bounds", json!({"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4})),
                    ("lod", json!({"type":"integer","minimum":0,"maximum":8})),
                    ("lods", json!({"type":"array","items":{"type":"integer","minimum":0,"maximum":8}})),
                    ("layers", json!({"type":"boolean"})),
                    ("include_layers", json!({"type":"boolean"})),
                    ("override_existing", json!({"type":"boolean"})),
                    ("max_pages", json!({"type":"integer","minimum":1})),
                ],
                &[],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_brush_preview",
            "Render deterministic shaded-relief PNG previews of terrain brush presets (one preset or every built-in preset) without mutating terrain. Use embed=true to include base64 RGBA pixels.",
            schema(
                vec![
                    ("preset", json!({"type":"string"})),
                    ("size", json!({"type":"integer","minimum":128,"maximum":256})),
                    ("embed", json!({"type":"boolean"})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_terrain_stats",
            "Read deterministic terrain height, slope, layer and region statistics over the world, a region or bounds using a bounded sample grid.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("bounds", json!({"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4})),
                    ("samples", json!({"type":"integer","minimum":1,"default":96})),
                    ("resolution", json!({"type":"integer","minimum":1,"default":96})),
                    ("source", json!({"type":"string","enum":["auto","disk","generated","flat"]})),
                    ("lod", json!({"type":"integer","minimum":0,"maximum":8})),
                    ("include_layers", json!({"type":"boolean"})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_terrain_cross_section",
            "Read a sampled height and layer profile with grades between two terrain-local XZ points.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("from", json!({"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2})),
                    ("origin", json!({"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2})),
                    ("to", json!({"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2})),
                    ("destination", json!({"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2})),
                    ("x1", json!({"type":"number"})),
                    ("z1", json!({"type":"number"})),
                    ("x2", json!({"type":"number"})),
                    ("z2", json!({"type":"number"})),
                    ("from_x", json!({"type":"number"})),
                    ("from_z", json!({"type":"number"})),
                    ("to_x", json!({"type":"number"})),
                    ("to_z", json!({"type":"number"})),
                    ("samples", json!({"type":"integer","minimum":2,"default":64})),
                    ("lod", json!({"type":"integer","minimum":0,"maximum":8})),
                    ("source", json!({"type":"string","enum":["auto","disk","generated","flat"]})),
                    ("region", json!({"type":"string","maxLength":512})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_terrain_sites",
            "Find ranked candidate build sites on terrain using slope, height, layer and spacing filters with terrain-local evidence.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("bounds", json!({"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4})),
                    ("count", json!({"type":"integer","minimum":1,"default":5})),
                    ("grid_step", json!({"type":"number","exclusiveMinimum":0})),
                    ("step", json!({"type":"number","exclusiveMinimum":0})),
                    ("min_slope_deg", json!({"type":"number","minimum":0,"maximum":90})),
                    ("max_slope_deg", json!({"type":"number","minimum":0,"maximum":90})),
                    ("min_height_m", json!({"type":"number"})),
                    ("max_height_m", json!({"type":"number"})),
                    ("target_height_m", json!({"type":"number"})),
                    ("prefer_layer", json!({"type":"integer","minimum":0})),
                    ("spacing_m", json!({"type":"number","minimum":0})),
                    ("source", json!({"type":"string","enum":["auto","disk","generated","flat"]})),
                    ("lod", json!({"type":"integer","minimum":0,"maximum":8})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_terrain_map",
            "Render a diagnostic terrain map PNG (hillshade, layers, regions, roads, contours and grid) to .aura_rafi/terrain/maps by default and return its path and metadata.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("output", json!({"type":"string","maxLength":512})),
                    ("size", json!({"type":"integer","minimum":1})),
                    ("resolution", json!({"type":"integer","minimum":1})),
                    ("width", json!({"type":"integer","minimum":1})),
                    ("height", json!({"type":"integer","minimum":1})),
                    ("bounds", json!({"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4})),
                    ("region", json!({"type":"string","maxLength":512})),
                    ("include_hillshade", json!({"type":"boolean"})),
                    ("include_layers", json!({"type":"boolean"})),
                    ("include_regions", json!({"type":"boolean"})),
                    ("include_roads", json!({"type":"boolean"})),
                    ("include_contours", json!({"type":"boolean"})),
                    ("contour_interval_m", json!({"type":"number","exclusiveMinimum":0})),
                    ("include_grid", json!({"type":"boolean"})),
                    ("source", json!({"type":"string","enum":["auto","disk","generated","flat"]})),
                    ("lod", json!({"type":"integer","minimum":0,"maximum":8})),
                    ("save", json!({"type":"boolean","default":true})),
                ],
                &[],
                false,
            ),
        ),
        mcp_tool(
            "raf_terrain_recipe",
            "List, inspect, save or apply reusable terrain recipes. action=list and action=inspect read without writing; save and apply are mutations that can create assets, roots, regions and pages. Requires confirm=true for writes; dry_run previews.",
            schema(
                vec![
                    ("action", json!({"type":"string","enum":["list","inspect","save","apply"]})),
                    ("recipe", json!({"type":"string","maxLength":512})),
                    ("name", json!({"type":"string","maxLength":128})),
                    ("id", json!({"type":"string","maxLength":128})),
                    ("save_as", json!({"type":"string","maxLength":128})),
                    ("as", json!({"type":"string","maxLength":128})),
                    ("path", json!({"type":"string","maxLength":512})),
                    ("create", json!({"type":"boolean"})),
                    ("overwrite", json!({"type":"boolean"})),
                    ("clear_pages", json!({"type":"boolean"})),
                    ("bake", json!({"type":"boolean"})),
                    ("lods", json!({"type":"array","items":{"type":"integer","minimum":0,"maximum":8}})),
                    ("bake_lods", json!({"type":"array","items":{"type":"integer","minimum":0,"maximum":8}})),
                ],
                &["action"],
                true,
            ),
        ),
        mcp_tool(
            "raf_terrain_apply_plan",
            "Apply an ordered batch of terrain.* operations {name, params} to one terrain asset or world atomically through the shared gateway; nested apply_plan/undo/redo are rejected. Requires confirm=true; dry_run previews.",
            schema(
                vec![
                    ("path", json!({"type":"string","maxLength":512})),
                    ("operations", json!({"type":"array","items":{"type":"object"}})),
                    ("ops", json!({"type":"array","items":{"type":"object"}})),
                    ("plan", json!({"type":"array","items":{"type":"object"}})),
                    ("steps", json!({"type":"array","items":{"type":"object"}})),
                    ("atomic", json!({"type":"boolean","default":true})),
                ],
                &[],
                true,
            ),
        ),
    ]
}

fn scene_create_properties() -> Vec<(&'static str, Value)> {
    vec![
        ("name", json!({"type":"string","minLength":1})),
        (
            "kind",
            json!({"type":"string","enum":["empty","cube","sphere","plane","cylinder", "capsule"]}),
        ),
        (
            "primitive",
            json!({"type":"string","enum":["empty","cube","sphere","plane","cylinder","capsule"]}),
        ),
        ("parent", json!({"type":"string"})),
        ("transform", transform_schema()),
        ("position", vec3_schema()),
        ("rotation_deg", vec3_schema()),
        ("scale", vec3_schema()),
        ("size", vec3_schema()),
        (
            "color_rgba",
            json!({"type":"array","minItems":3,"maxItems":4,"items":{"type":"integer","minimum":0,"maximum":255}}),
        ),
        (
            "visible",
            json!({"type":"boolean","description":"Entity visibility."}),
        ),
        (
            "locked",
            json!({"type":"boolean","description":"Editor lock state."}),
        ),
        ("semantic_role", json!({"type":"string"})),
        ("stable_key", json!({"type":"string"})),
        (
            "tags",
            json!({"type":"array","maxItems":32,"items":{"type":"string","maxLength":64}}),
        ),
        ("agent_origin", json!({"type":"string"})),
    ]
}

fn scene_update_properties() -> Vec<(&'static str, Value)> {
    let mut properties = scene_create_properties();
    properties.retain(|(name, _)| {
        *name != "name" && *name != "kind" && *name != "primitive" && *name != "parent"
    });
    properties.insert(0, ("target", json!({"type":"string","minLength":1})));
    properties.push((
        "surface",
        json!({
            "type":["object","null"],
            "description":"Surface component. Existing style fields include texture, opacity, tiling, unlit and double_sided.",
            "properties":{
                "texture":{"type":["string","null"]},
                "opacity":{"type":"number","minimum":0,"maximum":1},
                "tiling":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"number","exclusiveMinimum":0}},
                "unlit":{"type":"boolean"},
                "double_sided":{"type":"boolean"},
                "alpha_mode":{"type":"string","enum":["opaque","mask","blend"]},
                "alpha_cutoff":{"type":"number","minimum":0,"maximum":1}
            },
            "additionalProperties":false
        }),
    ));
    properties.push(("animation", json!({"type":["object","null"],"description":"Replace the transform rig with layers and tracks, or remove it with null."})));
    properties.push(("animation_clip", json!({"type":"object","description":"Append an embedded GLB clip. Specify asset, clip index and bindings from GLB node indices to child-name paths."})));
    properties.push(("animation_asset", json!({"type":["string","null"],"description":"Link a project-relative .animation.json asset, or unlink with null."})));
    properties
}

fn scene_group_input_schema() -> Value {
    schema(
        vec![
            ("name", json!({"type":"string","minLength":1})),
            ("parent", json!({"type":"string"})),
            ("transform", transform_schema()),
            ("semantic_role", json!({"type":"string"})),
            ("stable_key", json!({"type":"string"})),
            (
                "tags",
                json!({"type":"array","maxItems":32,"items":{"type":"string","maxLength":64}}),
            ),
            ("agent_origin", json!({"type":"string"})),
        ],
        &["name"],
        false,
    )
}

fn scene_entity_input_schema() -> Value {
    schema(scene_create_properties(), &["name", "kind"], false)
}

fn scene_reconcile_input_schema() -> Value {
    let mut schema = schema(
        vec![
            (
                "parent",
                json!({"type":"string","description":"Optional existing group that receives the keyed structure."}),
            ),
            (
                "design_profile",
                json!({"type":"string","enum":["generic","real_world","building","supermarket","parking","outdoor"],"description":"Optional contract that rejects incomplete real-world structure before reconciliation."}),
            ),
            (
                "groups",
                json!({"type":"array","maxItems":32,"items":scene_reconcile_group_input_schema()}),
            ),
            (
                "entities",
                json!({"type":"array","maxItems":128,"items":scene_reconcile_entity_input_schema()}),
            ),
        ],
        &[],
        true,
    );
    schema["description"] = Value::String(
        "Keyed desired scene state. Existing stable_key values are updated instead of duplicated."
            .to_string(),
    );
    schema["properties"]["groups"]["items"]["required"] = json!(["name", "stable_key"]);
    schema["properties"]["entities"]["items"]["required"] = json!(["kind", "name", "stable_key"]);
    schema
}

fn scene_reconcile_group_input_schema() -> Value {
    let mut value = scene_group_input_schema();
    value["required"] = json!(["name", "stable_key"]);
    value
}

fn scene_reconcile_entity_input_schema() -> Value {
    let mut value = scene_entity_input_schema();
    value["required"] = json!(["kind", "name", "stable_key"]);
    value
}

fn batch_operation_input_schema() -> Value {
    schema(
        vec![
            (
                "name",
                json!({
                    "type":"string",
                    "enum":["scene_create","scene_create_group","scene_update","scene_delete","scene_duplicate","scene_arrange","scene_reparent","scene_snap","scene_instantiate_template"]
                }),
            ),
            ("params", batch_operation_params_schema()),
        ],
        &["name", "params"],
        false,
    )
}

/// Keep nested batch operations useful to external models too. A generic
/// `params: object` tells a provider nothing about transforms, targets or
/// semantic identity, which is exactly where tool calls used to drift.
fn batch_operation_params_schema() -> Value {
    let mut properties = scene_create_properties();
    properties.extend([
        ("target", json!({"type":"string","description":"Entity or group target."})),
        ("preserve_world", json!({"type":"boolean","description":"Keep world transform during reparenting."})),
        ("parent", json!({"type":"string","description":"Optional destination parent."})),
        ("name", json!({"type":"string","description":"Optional generated name."})),
        ("offset", json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"},"description":"World/local offset for repeated operations."})),
        ("count", json!({"type":"integer","minimum":1,"maximum":128})),
        ("axis", json!({"type":"string","enum":["x","y","z"]})),
        ("spacing", json!({"type":"number","minimum":-10000.0,"maximum":10000.0,"description":"Grid or repetition spacing."})),
        ("mode", json!({"type":"string","enum":["grid","floor","surface"]})),
        ("snap_to", json!({"type":"string","description":"Surface target for scene_snap."})),
        ("placement", json!({"type":"string","enum":["before","after","center"]})),
        ("gap", json!({"type":"number","minimum":0})),
        ("grid", json!({"type":"number","exclusiveMinimum":0})),
        ("factor", json!({"type":"number","minimum":-10000.0,"maximum":10000.0,"description":"Scale factor."})),
        ("x", json!({"type":"number","minimum":-100000.0,"maximum":100000.0})),
        ("y", json!({"type":"number","minimum":-100000.0,"maximum":100000.0})),
        ("z", json!({"type":"number","minimum":-100000.0,"maximum":100000.0})),
        ("rx", json!({"type":"number","minimum":-36000.0,"maximum":36000.0})),
        ("ry", json!({"type":"number","minimum":-36000.0,"maximum":36000.0})),
        ("rz", json!({"type":"number","minimum":-36000.0,"maximum":36000.0})),
        ("sx", json!({"type":"number","minimum":-10000.0,"maximum":10000.0})),
        ("sy", json!({"type":"number","minimum":-10000.0,"maximum":10000.0})),
        ("sz", json!({"type":"number","minimum":-10000.0,"maximum":10000.0})),
    ]);
    schema(properties, &[], false)
}

fn transform_schema() -> Value {
    json!({
        "type":"object",
        "properties": {"position": vec3_schema(), "rotation_deg": vec3_schema(), "scale": vec3_schema()},
        "additionalProperties": false
    })
}

fn vec3_schema() -> Value {
    json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}})
}

/// Collaboration control fields shared by every command-style MCP tool and
/// by the dedicated concurrency tools.
pub(super) fn collab_control_properties() -> Vec<(&'static str, Value)> {
    vec![
        (
            "agent_id",
            json!({
                "type": "string",
                "minLength": 1,
                "maxLength": 128,
                "description": "Authoring agent identity for leases, CAS journal stamps and undo ownership. Falls back to the RAF_AGENT_ID environment variable."
            }),
        ),
        (
            "lane",
            json!({
                "type": "string",
                "maxLength": 128,
                "description": "Optional collaboration lane label. Falls back to RAF_AGENT_LANE."
            }),
        ),
        (
            "resources",
            json!({
                "type": "array",
                "maxItems": 64,
                "items": {"type": "string", "minLength": 1, "maxLength": 512},
                "description": "Explicit resource claims for granular write leases, for example scene:Main:* or asset:assets/textures. Omit to infer from the command."
            }),
        ),
        (
            "expected_resources",
            json!({
                "type": "array",
                "maxItems": 64,
                "items": {
                    "type": "object",
                    "required": ["resource", "stamp"],
                    "additionalProperties": false,
                    "properties": {
                        "resource": {"type": "string", "minLength": 1, "maxLength": 512},
                        "stamp": {"type": "integer", "minimum": 0}
                    }
                },
                "description": "Per-resource compare-and-swap stamps copied from the last success data.collab.stamps. A stale stamp fails with resource_conflict and retryable=true."
            }),
        ),
    ]
}

fn collab_tool_schema(properties: Vec<(&str, Value)>, required: &[&str]) -> Value {
    let mut all = serde_json::Map::new();
    for (name, property) in properties {
        all.insert(name.to_string(), property);
    }
    for (name, property) in collab_control_properties() {
        all.entry(name.to_string()).or_insert(property);
    }
    let mut result = json!({"type":"object","properties":all,"additionalProperties":false});
    if !required.is_empty() {
        result["required"] = json!(required);
    }
    result
}

pub(super) fn raf_command_schema() -> Value {
    let mut properties = serde_json::Map::new();
    for (name, value) in [
        ("name", json!({"type":"string"})),
        ("params", json!({"type":"object"})),
        ("confirm", json!({"type":"boolean"})),
        ("dry_run", json!({"type":"boolean"})),
        ("expected_revision", json!({"type":"integer","minimum":0})),
        ("idempotency_key", json!({"type":"string"})),
        ("session", json!({"type":"string"})),
        ("budget", budget_schema()),
    ] {
        properties.insert(name.to_string(), value);
    }
    for (name, value) in collab_control_properties() {
        properties.insert(name.to_string(), value);
    }
    json!({"type":"object","properties":properties,"required":["name"]})
}

/// Dedicated collaboration tools for the live attached editor: identity,
/// TTL leases, CAS journal inspection, cursors and batch plans.
pub(super) fn mcp_collab_tools() -> Vec<Value> {
    vec![
        mcp_tool(
            "raf_collab_status",
            "Read live collaboration state from the attached editor: active agents, active leases, journal entry count and latest sequence, overlay flag and capabilities. Concurrency contract: register identity, acquire write leases per resource before mutations, send expected_resources CAS stamps from the last success data.collab, and use raf_journal_tail for audit. Golden path: raf_agent_register -> raf_lease_acquire -> preview with dry_run -> apply with expected_resources -> raf_lease_release.",
            collab_tool_schema(Vec::new(), &[]),
        ),
        mcp_tool(
            "raf_agent_register",
            "Register an authoring agent in the attached editor collaboration hub. Returns data {agent_id, agent, registered}. Example: {\"id\":\"builder-a\",\"name\":\"Builder A\",\"role\":\"builder\"}. Explicit id or agent_id wins; otherwise RAF_AGENT_ID is used, and without either the editor generates an id. Harness is reported as mcp.",
            collab_tool_schema(
                vec![
                    ("id", json!({"type":"string","minLength":1,"maxLength":128,"description":"Explicit desired agent id. Takes precedence over agent_id and RAF_AGENT_ID."})),
                    ("name", json!({"type":"string","maxLength":128,"description":"Human-readable agent name. Falls back to RAF_AGENT_NAME."})),
                    ("role", json!({"type":"string","maxLength":128,"description":"Agent role such as builder, critic or director."})),
                ],
                &[],
            ),
        ),
        mcp_tool(
            "raf_agent_status",
            "List registered collaboration agents (alive only by default, or all=true to include expired records) together with active leases, latest journal sequence and overlay state.",
            collab_tool_schema(
                vec![("all", json!({"type":"boolean","description":"Include expired agent records."}))],
                &[],
            ),
        ),
        mcp_tool(
            "raf_agent_heartbeat",
            "Refresh the TTL of the calling authoring agent (agent_id or RAF_AGENT_ID). Agents expire after about 120 seconds without activity or heartbeat.",
            collab_tool_schema(Vec::new(), &[]),
        ),
        mcp_tool(
            "raf_agent_history",
            "Read one agent's journal history, active leases and last undo token from the attached editor. target or agent_id defaults to RAF_AGENT_ID; limit is 1..200.",
            collab_tool_schema(
                vec![
                    ("target", json!({"type":"string","minLength":1,"description":"Agent id to inspect; overrides agent_id/RAF_AGENT_ID."})),
                    ("limit", json!({"type":"integer","minimum":1,"maximum":200,"description":"Maximum journal entries to return."})),
                ],
                &[],
            ),
        ),
        mcp_tool(
            "raf_agent_undo",
            "Undo the calling agent's own last undoable transaction in the attached editor. Requires an active write lease covering the transaction resources. Another agent's undo token or transaction is rejected with undo_forbidden; with no recorded transaction the editor returns undo_unavailable.",
            collab_tool_schema(Vec::new(), &[]),
        ),
        mcp_tool(
            "raf_agent_cursors",
            "Read or toggle the optional agent cursor overlay feed. enabled=true enables, enabled=false disables, omit enabled to read status. Data includes {enabled, active_agents, visible}.",
            collab_tool_schema(
                vec![("enabled", json!({"type":"boolean","description":"Set overlay feed state; omit to query."}))],
                &[],
            ),
        ),
        mcp_tool(
            "raf_lease_acquire",
            "Acquire a TTL lease on a resource for the calling agent (agent_id or RAF_AGENT_ID). Resource naming: scene:<session>:*, ui:<session>:<doc>, script:<file>, asset:<path>, project:settings|documents, session:<id|name>. mode defaults write; ttl_ms defaults 60000 (1000..3600000). Conflicting holders fail with lease_conflict, retryable=true and holder details. Returns {lease, token, resource, expires_at_ms}.",
            collab_tool_schema(
                vec![
                    ("resource", json!({"type":"string","minLength":1,"maxLength":512,"description":"Resource to lease, for example scene:Main:* or scene:Main:/Shelf."})),
                    ("mode", json!({"type":"string","enum":["write","read"],"description":"Lease mode; defaults to write."})),
                    ("ttl_ms", json!({"type":"integer","minimum":1000,"maximum":3600000,"description":"Lease TTL in milliseconds; defaults to 60000."})),
                    ("reason", json!({"type":"string","maxLength":256,"description":"Optional human reason recorded with the lease."})),
                ],
                &["resource"],
            ),
        ),
        mcp_tool(
            "raf_lease_renew",
            "Extend an active lease held by the calling agent, selected by token or resource. Optionally update ttl_ms. Returns the renewed lease and expires_at_ms.",
            collab_tool_schema(
                vec![
                    ("token", json!({"type":"string","minLength":1,"description":"Lease token returned by raf_lease_acquire."})),
                    ("resource", json!({"type":"string","minLength":1,"description":"Leased resource, used when token is omitted."})),
                    ("ttl_ms", json!({"type":"integer","minimum":1000,"maximum":3600000,"description":"New TTL in milliseconds; defaults to the current TTL."})),
                ],
                &[],
            ),
        ),
        mcp_tool(
            "raf_lease_release",
            "Release one lease held by the calling agent by token or resource, or release every lease it holds with all=true.",
            collab_tool_schema(
                vec![
                    ("token", json!({"type":"string","minLength":1,"description":"Lease token to release."})),
                    ("resource", json!({"type":"string","minLength":1,"description":"Leased resource to release when token is omitted."})),
                    ("all", json!({"type":"boolean","description":"Release every active lease held by the calling agent."})),
                ],
                &[],
            ),
        ),
        mcp_tool(
            "raf_lease_list",
            "List active leases, filtered by agent_id/RAF_AGENT_ID when present. Use raf_collab_status to inspect every active lease in the editor.",
            collab_tool_schema(Vec::new(), &[]),
        ),
        mcp_tool(
            "raf_journal_tail",
            "Read up to 200 collaboration journal entries with seq > since, optionally filtered by the acting agent id in agent. Entries include agent identity, command, ok/changed, revision, transaction and undo tokens, resources, stamps and cursor. Poll with increasing since for audit.",
            collab_tool_schema(
                vec![
                    ("since", json!({"type":"integer","minimum":0,"description":"Return entries with seq greater than this value."})),
                    ("limit", json!({"type":"integer","minimum":1,"maximum":200,"description":"Maximum entries to return; defaults to 40."})),
                    ("agent", json!({"type":"string","minLength":1,"description":"Filter entries to journal events recorded by this agent id."})),
                ],
                &[],
            ),
        ),
        mcp_tool(
            "raf_batch",
            "Apply an ordered plan of 1..512 operations {name, params} through game.batch. confirm=true is required for actual apply; dry_run=true previews without lease checks. With agent_id/RAF_AGENT_ID, mutations need an active write lease covering the operations' inferred or explicit resources, and expected_resources provides per-resource CAS stamps (stale stamps return resource_conflict). Example: {\"operations\":[{\"name\":\"game.add\",\"params\":{\"primitive\":\"cube\",\"name\":\"Crate\"}}],\"resources\":[\"scene:Main:*\"],\"expected_resources\":[{\"resource\":\"scene:Main:*\",\"stamp\":7}],\"confirm\":true}.",
            schema(
                vec![(
                    "operations",
                    json!({
                        "type": "array",
                        "minItems": 1,
                        "maxItems": 512,
                        "items": {
                            "type": "object",
                            "required": ["name", "params"],
                            "additionalProperties": false,
                            "properties": {
                                "name": {"type": "string", "minLength": 1},
                                "params": {"type": "object"}
                            }
                        },
                        "description": "Ordered command operations; each has a string command name and an object params payload."
                    })
                )],
                &["operations"],
                true,
            ),
        ),
    ]
}

pub(super) fn schema(properties: Vec<(&str, Value)>, required: &[&str], controls: bool) -> Value {
    let mut all = serde_json::Map::new();
    for (name, property) in properties {
        all.insert(name.to_string(), property);
    }
    if controls {
        all.insert("confirm".to_string(), json!({"type":"boolean"}));
        all.insert("dry_run".to_string(), json!({"type":"boolean"}));
        all.insert(
            "expected_revision".to_string(),
            json!({"type":"integer","minimum":0}),
        );
        all.insert("idempotency_key".to_string(), json!({"type":"string"}));
        all.insert("session".to_string(), json!({"type":"string"}));
        all.insert("budget".to_string(), budget_schema());
        for (name, property) in collab_control_properties() {
            all.insert(name.to_string(), property);
        }
    }
    let mut result = json!({"type":"object","properties":all,"additionalProperties":false});
    if !required.is_empty() {
        result["required"] = json!(required);
    }
    result
}

pub(super) fn budget_schema() -> Value {
    json!({
        "type": "object",
        "description": "Bound the agent operation and result before execution.",
        "properties": {
            "max_tool_calls": {"type":"integer","minimum":1,"maximum":10000},
            "max_milliseconds": {"type":"integer","minimum":1,"maximum":3_600_000},
            "max_scene_operations": {"type":"integer","minimum":1,"maximum":10000},
            "max_scene_entities": {"type":"integer","minimum":1,"maximum":1000000},
            "max_result_bytes": {"type":"integer","minimum":256,"maximum":1_048_576},
            "profile": {"type":"string","enum":["safe","balanced","large"]}
        },
        "additionalProperties": false
    })
}

fn modeling_schema(action: &str, controls: bool) -> Value {
    let mut value = raf_core::scene::editable::procedural::schemas::modeling_tool_schema(action);
    let control_schema = schema(Vec::new(), &[], controls);
    if let (Some(properties), Some(extra)) = (
        value.get_mut("properties").and_then(Value::as_object_mut),
        control_schema.get("properties").and_then(Value::as_object),
    ) {
        properties.extend(extra.clone());
    }
    value
}

pub(super) fn mcp_tool(name: &str, description: &str, input_schema: Value) -> Value {
    let terrain_read_only = matches!(
        name,
        "raf_terrain_info"
            | "raf_terrain_debug"
            | "raf_terrain_region_select"
            | "raf_terrain_sample"
            | "raf_terrain_raycast"
            | "raf_terrain_brush_preview"
            | "raf_terrain_stats"
            | "raf_terrain_cross_section"
            | "raf_terrain_sites"
            | "raf_terrain_map"
    );
    let read_only = if name.starts_with("raf_terrain_") {
        terrain_read_only
    } else {
        [
            "_status",
            "_context",
            "_info",
            "_path",
            "_list",
            "_outline",
            "_digest",
            "_query",
            "_snapshot",
            "_spatial",
            "_overlaps",
            "_diff",
            "_audit",
            "_inspect",
            "_selection",
            "_capture",
            "_get",
            "_events",
            "_preview",
            "_plan",
            "_program",
            "_verify",
            "_health",
            "_review",
            "_map",
            "_capabilities",
            "_doctor",
            "_assets",
            "_scripts",
            "_task_get",
            "_task_events",
            "_lighting_inspect",
            "_performance",
            "_compare",
            "_tail",
            "_history",
            "_authoring",
        ]
        .iter()
        .any(|suffix| name.contains(suffix))
            || matches!(name, "raf_mesh_select" | "raf_script_api_catalog")
    };
    let destructive = [
        "_delete", "_revert", "_undo", "_redo", "_commit", "_repair", "_close", "_cancel",
    ]
    .iter()
    .any(|suffix| name.contains(suffix))
        || matches!(
            name,
            "raf_terrain_clear" | "raf_terrain_root_remove" | "raf_terrain_region_remove"
        );
    let idempotent = [
        "_plan",
        "_program",
        "_save",
        "_reconcile",
        "_commit",
        "_verify",
    ]
    .iter()
    .any(|suffix| name.contains(suffix));
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
        "outputSchema": {
            "type": "object",
            "properties": {
                "ok": {"type": "boolean"},
                "summary": {"type": "string"},
                "data": {"type": "object"},
                "references": {"type": "array", "items": {"type": "string"}},
                "changed": {"type": "boolean"},
                "revision": {"type": "integer"},
                "warnings": {"type": "array", "items": {"type": "string"}},
                "verification": {"type": ["object", "null"]},
                "artifacts": {"type": "array", "items": {"type": "object"}}
            }
        },
        "annotations": {
            "readOnlyHint": read_only && !destructive,
            "destructiveHint": destructive,
            "idempotentHint": idempotent,
            "openWorldHint": matches!(name,"raf_model_generate_external"|"raf_model_import_source")
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{mcp_semantic_tools, scene_update_properties};
    use serde_json::Value;

    fn tool<'a>(tools: &'a [Value], name: &str) -> &'a Value {
        tools
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("missing MCP tool {name}"))
    }

    #[test]
    fn script_api_catalog_is_a_read_only_filtered_tool() {
        let tools = mcp_semantic_tools();
        let catalog = tool(&tools, "raf_script_api_catalog");
        let properties = &catalog["inputSchema"]["properties"];
        assert!(properties["query"].is_object());
        assert!(properties["domain"].is_object());
        assert_eq!(
            properties["host"]["enum"],
            serde_json::json!(["play", "script.run"])
        );
        assert_eq!(catalog["annotations"]["readOnlyHint"], true);
    }

    #[test]
    fn scene_verify_exposes_requested_collision_filters() {
        let tools = mcp_semantic_tools();
        let verify = tool(&tools, "raf_scene_verify");
        let properties = &verify["inputSchema"]["properties"];
        for field in ["include_hidden", "collider_only", "ignore_pairs"] {
            assert!(properties[field].is_object(), "missing {field}");
        }
        assert_eq!(
            properties["ignore_pairs"]["items"]["anyOf"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn scene_update_schema_includes_surface_alpha_controls() {
        let properties = scene_update_properties();
        let surface = properties
            .iter()
            .find(|(name, _)| *name == "surface")
            .map(|(_, schema)| schema)
            .expect("surface schema");
        assert_eq!(
            surface["properties"]["alpha_mode"]["enum"],
            serde_json::json!(["opaque", "mask", "blend"])
        );
        assert_eq!(surface["properties"]["alpha_cutoff"]["minimum"], 0);
        assert_eq!(surface["properties"]["alpha_cutoff"]["maximum"], 1);
    }

    #[test]
    fn electronics_template_and_terrain_tools_advertise_catalog_parity_fields() {
        let tools = mcp_semantic_tools();
        let generate = tool(&tools, "raf_electronics_generate_circuit");
        let properties = &generate["inputSchema"]["properties"];
        for field in [
            "kind",
            "voltage",
            "resistance",
            "resistance_2",
            "capacitance",
            "confirm",
            "dry_run",
            "expected_revision",
            "idempotency_key",
        ] {
            assert!(properties[field].is_object(), "missing {field}");
        }
        assert_eq!(
            properties["kind"]["enum"],
            serde_json::json!(["led", "voltage_divider", "rc_low_pass"])
        );
        assert_eq!(generate["annotations"]["readOnlyHint"], false);

        let info = tool(&tools, "raf_terrain_info");
        assert_eq!(info["annotations"]["readOnlyHint"], true);
        let sample = tool(&tools, "raf_terrain_sample");
        assert_eq!(sample["annotations"]["readOnlyHint"], true);
        let raycast = tool(&tools, "raf_terrain_raycast");
        assert_eq!(raycast["annotations"]["readOnlyHint"], true);

        let sculpt = tool(&tools, "raf_terrain_sculpt");
        let sculpt_properties = &sculpt["inputSchema"]["properties"];
        for field in ["path", "x", "z", "radius", "preset", "confirm", "dry_run"] {
            assert!(
                sculpt_properties[field].is_object(),
                "missing sculpt field {field}"
            );
        }
        assert_eq!(sculpt["annotations"]["readOnlyHint"], false);
        let paint = tool(&tools, "raf_terrain_paint");
        assert_eq!(paint["annotations"]["readOnlyHint"], false);
        let road = tool(&tools, "raf_terrain_road");
        assert_eq!(road["inputSchema"]["required"], serde_json::json!(["json"]));
        let redo = tool(&tools, "raf_terrain_redo");
        assert_eq!(redo["annotations"]["destructiveHint"], true);
        let clear = tool(&tools, "raf_terrain_clear");
        let clear_properties = &clear["inputSchema"]["properties"];
        for field in ["path", "region", "confirm", "dry_run"] {
            assert!(
                clear_properties[field].is_object(),
                "missing clear field {field}"
            );
        }
        assert_eq!(clear["annotations"]["readOnlyHint"], false);
        assert_eq!(clear["annotations"]["destructiveHint"], true);
    }

    #[test]
    fn terrain_tools_cover_catalog_commands_and_annotations() {
        let tools = mcp_semantic_tools();
        let read_tools = [
            "raf_terrain_info",
            "raf_terrain_debug",
            "raf_terrain_region_select",
            "raf_terrain_sample",
            "raf_terrain_raycast",
            "raf_terrain_brush_preview",
            "raf_terrain_stats",
            "raf_terrain_cross_section",
            "raf_terrain_sites",
            "raf_terrain_map",
        ];
        let mutation_tools = [
            "raf_terrain_create",
            "raf_terrain_world_create",
            "raf_terrain_world_resize",
            "raf_terrain_root_create",
            "raf_terrain_root_update",
            "raf_terrain_root_remove",
            "raf_terrain_root_migrate",
            "raf_terrain_sculpt",
            "raf_terrain_deform",
            "raf_terrain_undo",
            "raf_terrain_redo",
            "raf_terrain_paint",
            "raf_terrain_road",
            "raf_terrain_bake",
            "raf_terrain_clear",
            "raf_terrain_region_create",
            "raf_terrain_region_update",
            "raf_terrain_region_split",
            "raf_terrain_region_merge",
            "raf_terrain_region_resize",
            "raf_terrain_region_move",
            "raf_terrain_region_duplicate",
            "raf_terrain_region_remove",
            "raf_terrain_region_grid",
            "raf_terrain_region_generate",
            "raf_terrain_recipe",
            "raf_terrain_apply_plan",
        ];
        for name in read_tools {
            let entry = tool(&tools, name);
            assert_eq!(
                entry["annotations"]["readOnlyHint"], true,
                "{name} must be read-only"
            );
        }
        for name in mutation_tools {
            let entry = tool(&tools, name);
            assert_eq!(
                entry["annotations"]["readOnlyHint"], false,
                "{name} must be mutating"
            );
            assert!(
                entry["inputSchema"]["properties"]["confirm"].is_object(),
                "{name} missing confirm"
            );
            assert!(
                entry["inputSchema"]["properties"]["dry_run"].is_object(),
                "{name} missing dry_run"
            );
        }
        let terrain_count = tools
            .iter()
            .filter(|entry| {
                entry["name"]
                    .as_str()
                    .is_some_and(|name| name.starts_with("raf_terrain_"))
            })
            .count();
        assert_eq!(terrain_count, 37);

        let create = tool(&tools, "raf_terrain_create");
        let create_description = create["description"].as_str().unwrap().to_lowercase();
        assert!(create_description.contains("manifest only"));
        assert!(!create_description.contains("height pages"));
        let create_properties = &create["inputSchema"]["properties"];
        for field in [
            "path",
            "extent",
            "generator",
            "climate",
            "layers",
            "layer_presets",
            "starter_palette",
            "size_m",
            "confirm",
            "dry_run",
        ] {
            assert!(
                create_properties[field].is_object(),
                "missing create field {field}"
            );
        }
        let paint = tool(&tools, "raf_terrain_paint");
        assert!(paint["inputSchema"]["properties"]["samples"].is_null());
        let sculpt_properties = &tool(&tools, "raf_terrain_sculpt")["inputSchema"]["properties"];
        for field in [
            "samples",
            "stroke_path",
            "polyline",
            "polygon",
            "lasso",
            "closed",
            "max_pages",
            "max_chunks",
        ] {
            assert!(
                sculpt_properties[field].is_object(),
                "missing sculpt field {field}"
            );
        }
        let sample_properties = &tool(&tools, "raf_terrain_sample")["inputSchema"]["properties"];
        for field in ["x", "z", "source", "region", "lod"] {
            assert!(
                sample_properties[field].is_object(),
                "missing sample field {field}"
            );
        }
        let raycast_properties = &tool(&tools, "raf_terrain_raycast")["inputSchema"]["properties"];
        for field in [
            "origin",
            "direction",
            "source",
            "step",
            "region",
            "max_distance",
        ] {
            assert!(
                raycast_properties[field].is_object(),
                "missing raycast field {field}"
            );
        }
        let bake_properties = &tool(&tools, "raf_terrain_bake")["inputSchema"]["properties"];
        for field in ["lods", "all_lods", "region", "max_chunks", "max_pages"] {
            assert!(
                bake_properties[field].is_object(),
                "missing bake field {field}"
            );
        }
        let apply_plan = tool(&tools, "raf_terrain_apply_plan");
        assert_eq!(apply_plan["annotations"]["readOnlyHint"], false);
        assert_eq!(apply_plan["annotations"]["destructiveHint"], false);
        assert!(apply_plan["inputSchema"]["properties"]["operations"].is_object());
        let recipe = tool(&tools, "raf_terrain_recipe");
        assert_eq!(recipe["annotations"]["readOnlyHint"], false);
        assert_eq!(
            recipe["inputSchema"]["required"],
            serde_json::json!(["action"])
        );
        let map = tool(&tools, "raf_terrain_map");
        assert_eq!(map["annotations"]["readOnlyHint"], true);
        assert!(map["description"]
            .as_str()
            .unwrap()
            .contains(".aura_rafi/terrain/maps"));
    }
}
