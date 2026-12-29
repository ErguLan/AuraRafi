//! Focused semantic modeling tools; all mutations enter the existing gateway.
use super::tool_pack::AgentToolPack;
use raf_ai::agent_runtime::AgentToolKind;
use raf_ai::provider::AgentMode;
use raf_core::scene::editable::procedural::schemas::modeling_tool_schema;

pub(super) fn add_tools(pack: &mut AgentToolPack, mode: AgentMode) {
    pack.push_native("mesh_select","Resolve face regions by group, normal and local bounds on the current editable mesh. Read-only; use the returned indices or the same selector in mesh_edit.",modeling_tool_schema("select"),AgentToolKind::Read,Some("game.mesh"));
    if mode == AgentMode::Inspect {
        return;
    }
    for (name, action, description) in [
        ("mesh_bevel", "bevel", "Bevel geometric edges of a closed oriented manifold mesh. Coplanar triangulation edges are preserved. Width is in local metres; unsafe offsets fail without mutation."),
        ("mesh_material", "material", "Assign an existing MaterialRef to selected faces by group/region. Null restores the entity material. Assignments persist through export and reuse."),
    ] { pack.push_native(name, description, modeling_tool_schema(action), AgentToolKind::Mutation, Some("game.mesh")); }
    pack.push_native("external_studio_generate_model","Generate an imported static GLB through the configured local studio or HTTP service. No endpoint, credentials or executable come from model arguments. Wait for validation and inspect the result before placement.",serde_json::json!({"type":"object","properties":{"prompt":{"type":"string","minLength":1,"maxLength":16384},"name":{"type":"string","minLength":1,"maxLength":128},"transport":{"type":"string","enum":["local","http"]}},"required":["prompt","name"],"additionalProperties":false}),AgentToolKind::Mutation,Some("asset.studio_generate"));
    pack.push_native("external_studio_import_source","Convert a source authoring document through the configured application, then validate and import its GLB package. Source must be inside the configured source directory. The source file remains untouched; scripts and gameplay logic are not translated.",serde_json::json!({"type":"object","properties":{"source":{"type":"string","maxLength":4096},"name":{"type":"string","minLength":1,"maxLength":128}},"required":["source","name"],"additionalProperties":false}),AgentToolKind::Mutation,Some("asset.import_source"));
    pack.push_native("mesh_generate","Generate real deterministic geometry from a recipe: extruded outline with optional holes, revolved profile, polyline or spline sweep, or rounded box. Prefer recipes over primitive stacks.",modeling_tool_schema("generate"),AgentToolKind::Mutation,Some("game.mesh"));
    pack.push_native("mesh_boolean","Apply union, difference or intersect between two authored meshes. Use this for cabins, windows, wheel arches and hollow bodies.",serde_json::json!({"type":"object","properties":{"target":{"type":"string"},"cutter":{"type":"string"},"op":{"type":"string","enum":["union","difference","intersect"]}},"required":["target","cutter"],"additionalProperties":false}),AgentToolKind::Mutation,Some("game.mesh"));
    pack.push_native("mesh_uv","Write authored UVs or project box UVs after a topology change.",serde_json::json!({"type":"object","properties":{"target":{"type":"string"},"uvs":{"type":"array"},"project":{"type":"boolean"}},"required":["target"],"additionalProperties":false}),AgentToolKind::Mutation,Some("game.mesh"));
    pack.push_native("mesh_normal","Write authored vertex normals.",serde_json::json!({"type":"object","properties":{"target":{"type":"string"},"normals":{"type":"array"}},"required":["target","normals"],"additionalProperties":false}),AgentToolKind::Mutation,Some("game.mesh"));
    pack.push_native("mesh_export","Export local mesh geometry, UVs, normals, face materials and embedded project textures to a new GLB. No overwrite, baked instance transforms or scene undo. Reuse through the existing model importer.",modeling_tool_schema("export"),AgentToolKind::Mutation,Some("game.mesh"));
    pack.push_native("scene_cinematic","Assemble a cinematic outdoor scene: terrain recipe, lighting, dust particles, camera and optional pickup/carriage kits.",serde_json::json!({"type":"object","properties":{"preset":{"type":"string","enum":["canyon","valley","mountains","hills"]},"vehicle":{"type":"boolean"}},"additionalProperties":false}),AgentToolKind::Mutation,Some("scene.cinematic"));
    pack.push_native("assembly_socket_set","Create or replace a named assembly socket on an entity.",serde_json::json!({"type":"object","properties":{"target":{"type":"string"},"name":{"type":"string"},"position":{"type":"array"},"rotation_deg":{"type":"array"}},"required":["target","name"],"additionalProperties":false}),AgentToolKind::Mutation,Some("assembly.socket.set"));
    pack.push_native("assembly_socket_attach","Parent a child to a named socket.",serde_json::json!({"type":"object","properties":{"parent":{"type":"string"},"child":{"type":"string"},"socket":{"type":"string"}},"required":["parent","child","socket"],"additionalProperties":false}),AgentToolKind::Mutation,Some("assembly.socket.attach"));
}
