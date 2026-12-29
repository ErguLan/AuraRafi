//! Shared tool schemas: native Agent, command discovery and MCP use one recipe vocabulary.
use serde_json::{json, Value};

pub fn recipe_schema() -> Value {
    let points = json!({"type":"array","minItems":3,"maxItems":128,"items":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"number"}}});
    let object = |properties: Value, required: &[&str]| json!({"type":"object","properties":properties,"required":required,"additionalProperties":false});
    json!({"oneOf":[
        object(json!({"type":{"const":"extrude"},"profile":points,"depth":{"type":"number","exclusiveMinimum":0,"maximum":100000},"caps":{"type":"boolean"},"holes":{"type":"array","maxItems":16,"items":points}}), &["type","profile","depth"]),
        object(json!({"type":{"const":"revolve"},"profile":{"type":"array","minItems":2,"maxItems":128,"items":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"number"}}},"segments":{"type":"integer","minimum":3,"maximum":128},"caps":{"type":"boolean"}}), &["type","profile"]),
        object(json!({"type":{"const":"sweep"},"profile":points,"path":{"type":"array","minItems":2,"maxItems":128,"items":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}}},"caps":{"type":"boolean"},"spline":{"type":"boolean"},"samples":{"type":"integer","minimum":2,"maximum":32}}), &["type","profile","path"]),
        object(json!({"type":{"const":"rounded_box"},"size":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","exclusiveMinimum":0,"maximum":100000}},"radius":{"type":"number","exclusiveMinimum":0},"segments":{"type":"integer","minimum":1,"maximum":12}}), &["type","size","radius"])
    ],"description":"Deterministic mesh recipe in local meters. extrude: XY outline with optional holes; revolve: [radius,height] profile; sweep: section along a polyline or Catmull-Rom spline; rounded_box: rounded solid. Self-intersections are rejected."})
}

pub fn face_selector_schema() -> Value {
    json!({"type":"object","properties":{
        "group":{"type":"string","description":"Exact authored region, for example side, start_cap, end_cap or top."},
        "normal":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}},
        "angle_deg":{"type":"number","minimum":0,"maximum":180},
        "min":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}},
        "max":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}}
    },"additionalProperties":false,"description":"Conjunctive selection using local-space face centroids and outward normals. Re-evaluated on the current mesh; no unstable indices need to be memorized."})
}

pub fn modeling_tool_schema(action: &str) -> Value {
    let mut properties = json!({"target":{"type":"string","description":"Stable UUID or scene path. Omit only when generating a new named entity."}});
    let required = match action {
        "generate" => {
            properties["recipe"] = recipe_schema();
            properties["name"] = json!({"type":"string","minLength":1,"maxLength":128});
            properties["parent"] = json!({"type":"string"});
            properties["transform"] = json!({"type":"object","properties":{
                "position":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}},
                "rotation_deg":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}},
                "scale":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}}
            },"additionalProperties":false});
            properties["material"] = json!({"type":"object","description":"Existing engine MaterialRef (inline asset or project material document), not a separate material implementation."});
            vec!["recipe"]
        }
        "select" => {
            properties["selector"] = face_selector_schema();
            vec!["target", "selector"]
        }
        "inspect" => {
            properties["topology"] = json!({"type":"boolean","default":false,"description":"Include complete indexed geometry, UVs, normals and face materials. There is no artificial vertex cap."});
            vec!["target"]
        }
        "export" => {
            for key in ["up_axis", "forward_axis"] {
                properties[key] =
                    json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}});
            }
            properties["path"] = json!({"type":"string","description":"New assets-relative .glb path; never overwritten. Exports local geometry, UVs, normals, face materials and project textures; instance transforms remain separate."});
            vec!["target", "path"]
        }
        "bevel" => {
            properties["bevel"] = json!({"type":"object","properties":{
                "width":{"type":"number","exclusiveMinimum":0},"segments":{"type":"integer","minimum":1,"maximum":8},
                "angle_deg":{"type":"number","minimum":0,"exclusiveMaximum":180},"material_slot":{"type":"integer","minimum":0,"maximum":31}
            },"required":["width"],"additionalProperties":false});
            properties["selector"] = face_selector_schema();
            properties["faces"] = json!({"type":"array","minItems":1,"items":{"type":"integer","minimum":0},"maxItems":65536});
            vec!["target", "bevel"]
        }
        "material" => {
            properties["selector"] = face_selector_schema();
            properties["faces"] =
                json!({"type":"array","items":{"type":"integer","minimum":0},"maxItems":65536});
            properties["material"] = json!({"type":["object","null"],"description":"MaterialRef with path or inline asset; null restores entity material on the selected faces."});
            vec!["target", "material"]
        }
        _ => vec!["target"],
    };
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

pub fn world_entity_schema() -> Value {
    json!({"type":"object","properties":{"mesh_recipe":recipe_schema(),"material_slots":{"type":"array","maxItems":32,"items":{"type":"object"}},"face_materials":{"type":"array","items":{"type":"integer","minimum":0,"maximum":65535}}},"description":"Existing scene entity components, optionally with a bounded mesh_recipe. Recipe geometry is generated by the engine, not vertex arrays invented by the model."})
}

pub fn world_operation_schema() -> Value {
    json!({"type":"object","properties":{"recipe":recipe_schema()},"description":"Existing World Program operation. op=mesh requires name and recipe and accepts the normal parent, transform, material and semantic fields. Other operations retain their existing contracts."})
}
