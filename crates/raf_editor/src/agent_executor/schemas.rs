//! Provider schemas and localized tool descriptions shared by the Agent tools.

use raf_ai::openai_client::{OpenAiFunction, OpenAiTool};
use raf_core::i18n::t;
use raf_core::Language;
use serde_json::{Map, Value};

use crate::commands::catalog::CommandDefinition;

/// Canonical creatable primitive slugs. Every Agent schema and batch enum must
/// read this list so a new shape cannot be accepted by one path and rejected by
/// another.
pub(super) const PRIMITIVE_KINDS: &[&str] = &[
    "empty", "cube", "sphere", "plane", "cylinder", "capsule", "wedge", "torus", "prism",
    "sphere2d",
];

pub fn sanitize_tool_name(name: &str) -> String {
    let sanitized = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    if sanitized
        .chars()
        .next()
        .is_some_and(|character| character.is_ascii_digit())
    {
        format!("_{sanitized}")
    } else {
        sanitized
    }
}

pub(super) fn command_to_openai_tool(
    sanitized_name: &str,
    command: &CommandDefinition,
    language: Language,
) -> OpenAiTool {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for parameter in &command.parameters {
        let description = parameter
            .description_key
            .as_deref()
            .map(|key| t(key, language))
            .unwrap_or_else(|| format!("{} ({})", parameter.name, parameter.kind));
        let mut schema = match parameter.kind.as_str() {
            "usize" | "i32" | "i64" => {
                integer_schema(&description, i32::MIN as i64, i32::MAX as i64)
            }
            "f32" | "f64" => serde_json::json!({"type": "number", "description": description}),
            "bool" => boolean_schema(&description),
            "array" if parameter.name == "required_features" => serde_json::json!({
                "type": "array",
                "description": description,
                "items": {"type": "string", "enum": ["floor", "enclosure", "entrance", "circulation", "roof", "primary_modules", "details"]},
                "maxItems": 7
            }),
            "array" if matches!(parameter.name.as_str(), "targets" | "expected_names") => {
                serde_json::json!({
                    "type": "array",
                    "description": description,
                    "items": {"type": "string"}
                })
            }
            "array" if parameter.name == "color_rgba" => {
                serde_json::json!({
                    "type": "array",
                    "description": description,
                    "items": {"type": "integer", "minimum": 0, "maximum": 255},
                    "minItems": 3,
                    "maxItems": 4
                })
            }
            "array" if command.name == "game.light" && parameter.name == "color" => {
                serde_json::json!({
                    "type": "array",
                    "description": description,
                    "items": {"type": "integer", "minimum": 0, "maximum": 255},
                    "minItems": 3,
                    "maxItems": 3
                })
            }
            "array" if parameter.name == "tags" => serde_json::json!({
                "type": "array",
                "description": description,
                "items": {"type": "string", "maxLength": 64},
                "maxItems": 32
            }),
            "array" => serde_json::json!({"type": "array", "description": description}),
            "object" if parameter.name == "light" => light_schema(),
            "object" if parameter.name == "surface" => surface_schema(),
            "object" if command.name == "game.mesh_asset" && parameter.name == "mesh_asset" => {
                mesh_asset_reference_schema()
            }
            "object" => serde_json::json!({"type": "object", "description": description}),
            "string" if parameter.name == "mesh_asset" => mesh_asset_schema(),
            "enum" if command.name == "material.create_block" && parameter.name == "primitive" => {
                enum_schema(&description, &["cube", "plane", "sphere", "capsule", "cylinder"])
            }
            "enum" if parameter.name == "primitive" => enum_schema(&description, PRIMITIVE_KINDS),
            "enum" if parameter.name == "pivot" => pivot_schema(),
            "enum" if command.name == "game.light" && parameter.name == "kind" => {
                enum_schema(&description, &["point", "spot"])
            }
            "enum" if command.name == "game.light" && parameter.name == "action" => {
                enum_schema(&description, &["create", "update", "remove"])
            }
            "enum" if command.name == "game.mesh_asset" && parameter.name == "action" => {
                enum_schema(
                    &description,
                    &["import", "inspect", "place", "rig", "remove"],
                )
            }
            "enum" if command.name == "game.camera" && parameter.name == "action" => enum_schema(
                &description,
                &["create", "add", "set", "remove", "activate", "look_through"],
            ),
            "enum" if parameter.name == "light_kind" => {
                enum_schema(&description, &["point", "spot"])
            }
            "enum" if parameter.name == "light_action" => {
                enum_schema(&description, &["create", "update", "remove"])
            }
            "enum" if parameter.name == "mesh_action" => {
                enum_schema(&description, &["inspect", "place"])
            }
            "enum" if parameter.name == "camera_action" => enum_schema(
                &description,
                &["create", "add", "set", "remove", "activate", "look_through"],
            ),
            "enum" if parameter.name == "design_profile" => enum_schema(
                &description,
                &[
                    "generic",
                    "real_world",
                    "building",
                    "supermarket",
                    "parking",
                    "outdoor",
                ],
            ),
            "enum" if command.name == "assets.catalog" && parameter.name == "kind" => enum_schema(
                &description,
                &["image", "model", "audio", "script", "data", "file"],
            ),
            "enum" if command.name == "assets.catalog" && parameter.name == "usage" => {
                enum_schema(&description, &["all", "used", "unused"])
            }
            _ => string_schema(&description),
        };
        if command.name == "lighting.set" && parameter.name == "value" {
            schema = serde_json::json!({"description":description,"anyOf":[
                {"type":"number"},{"type":"boolean"},{"type":"string","maxLength":32},
                {"type":"array","items":{"type":"integer","minimum":0,"maximum":255},"minItems":3,"maxItems":3}
            ]});
        }
        if command.name == "lighting.inspect" && parameter.name == "wind_sample" {
            schema = serde_json::json!({"type":"object","description":description,
                "properties":{
                    "position":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},
                    "seconds":{"type":"number","minimum":0}
                },"required":["position"],"additionalProperties":false});
        }
        if command.name == "ui.document.apply" && parameter.name == "edits" {
            schema = serde_json::json!({"type":"array","description":description,"maxItems":128,
                "items":{"type":"object","properties":{
                    "op":{"type":"string","enum":["insert","add","patch","remove","rename","reparent","mount","bind"]},
                    "parent":{"type":"string"},"id":{"type":"string"},"node":{},"kind":{"type":"string","enum":["frame","label","image","button","input"]},
                    "text":{"type":"string"},"rect":{"type":"object","properties":{"x":{"type":"number"},"y":{"type":"number"},"width":{"type":"number"},"height":{"type":"number"}},"required":["x","y","width","height"]},
                    "patch":{"type":"object"},"mount":{"type":"object"},"binding":{"type":"object"}
                },"required":["op"]}});
        }
        if command.name == "lighting.set" && parameter.name == "patch" {
            schema =
                serde_json::json!({"type":"object","description":description,"maxProperties":20});
        }
        if let Some(default) = &parameter.default {
            schema["default"] = parse_default(default, &parameter.kind);
        }
        properties.insert(parameter.name.clone(), schema);
        if parameter.required {
            required.push(parameter.name.as_str());
        }
    }
    openai_tool(
        sanitized_name,
        &localized_tool_description(command, language),
        object_schema(properties, &required),
    )
}

fn localized_tool_description(command: &CommandDefinition, language: Language) -> String {
    let mut description = t(&command.description_key, language);
    if let Some(example) = command.examples.first() {
        description.push_str(" Example: ");
        description.push_str(example);
    }
    description
}

pub(super) fn localized_native_tool_description(
    name: &str,
    fallback: &str,
    language: Language,
) -> String {
    let key = match name {
        "mesh_generate" => Some("commands.mesh_generate.desc"),
        "mesh_bevel" => Some("commands.mesh_bevel.desc"),
        "mesh_material" => Some("commands.mesh_material.desc"),
        "mesh_select" => Some("commands.mesh_select.desc"),
        "mesh_export" => Some("commands.mesh_export.desc"),
        "external_studio_generate_model" => Some("commands.model_generate_external.desc"),
        "external_studio_import_source" => Some("commands.model_import_source.desc"),
        "asset_generate_local_png" => Some("commands.asset_generate_local_png.desc"),
        "particles_generate" => Some("commands.particles_generate.desc"),
        "billboard_create" => Some("commands.billboard_create.desc"),
        "billboard_update" => Some("commands.billboard_update.desc"),
        "billboard_add" => Some("commands.billboard_attach.desc"),
        "billboard_detach" => Some("commands.billboard_detach.desc"),
        "material_create_block" => Some("commands.material_create_block.desc"),
        "asset_generate_image" => Some("commands.asset_generate_image_native.desc"),
        "external_studio_install" => Some("commands.external_studio_install.desc"),
        "external_studio_generate" => Some("commands.external_studio_generate.desc"),
        "project_summary" => Some("commands.project_summary.desc"),
        "scene_outline" => Some("commands.scene_outline.desc"),
        "scene_query" => Some("commands.scene_query.desc"),
        "scene_spatial_map" => Some("commands.scene_spatial_map.desc"),
        "scene_check_overlaps" => Some("commands.scene_check_overlaps.desc"),
        "scene_diff" => Some("commands.scene_diff.desc"),
        "scene_design_audit" => Some("commands.scene_design_audit.desc"),
        "scene_inspect" => Some("commands.scene_inspect.desc"),
        "light_create" => Some("commands.light_create.desc"),
        "light_update" => Some("commands.light_update.desc"),
        "mesh_asset_inspect" => Some("commands.mesh_asset_inspect.desc"),
        "mesh_asset_place" => Some("commands.mesh_asset_place.desc"),
        "audio_edit" => Some("commands.game_audio.desc"),
        "mesh_edit" => Some("commands.game_mesh.desc"),
        "camera_activate" => Some("commands.camera_activate.desc"),
        "selection_get" => Some("commands.selection_get.desc"),
        "viewport_capture" => Some("commands.viewport_capture.desc"),
        "runtime_capture" => Some("commands.runtime_capture.desc"),
        "runtime_state" => Some("commands.runtime_state.desc"),
        "runtime_control" => Some("commands.runtime_control.desc"),
        "project_settings_set" => Some("commands.project_settings_set.desc"),
        "session_manage" => Some("commands.session_manage.desc"),
        "assets_manage" => Some("commands.assets_manage.desc"),
        "assets_catalog" => Some("commands.assets_catalog.desc"),
        "assets_recommend" => Some("commands.assets_recommend.desc"),
        "asset_inspect" => Some("commands.asset_inspect.desc"),
        "scripts_catalog" => Some("commands.scripts_catalog.desc"),
        "project_health" => Some("commands.project_health.desc"),
        "scene_verify" | "game_validate_layout" => Some("commands.scene_verify.desc"),
        "scene_build" => Some("commands.game_build.desc"),
        "scene_create_group" => Some("commands.game_create_group.desc"),
        "scene_create" => Some("commands.game_add.desc"),
        "scene_update" => Some("commands.game_update.desc"),
        "scene_reparent" => Some("commands.game_reparent.desc"),
        "scene_snap" => Some("commands.game_snap.desc"),
        "scene_delete" => Some("commands.game_delete.desc"),
        "scene_duplicate" => Some("commands.game_duplicate.desc"),
        "scene_arrange" => Some("commands.game_arrange_grid.desc"),
        "scene_instantiate_prefab" | "scene_instantiate_template" => {
            Some("commands.game_generate_prefab.desc")
        }
        "game.interaction" | "game_interaction" => Some("commands.game_interaction.desc"),
        "scene_batch" => Some("commands.game_batch.desc"),
        "scene_reconcile" => Some("commands.game_reconcile.desc"),
        "scene_repair" => Some("commands.game_repair.desc"),
        _ => None,
    };
    key.map(|key| {
        let translated = t(key, language);
        if translated == key {
            fallback.to_string()
        } else {
            translated
        }
    })
    .unwrap_or_else(|| fallback.to_string())
}

fn parse_default(default: &str, kind: &str) -> Value {
    match kind {
        "usize" | "i32" | "i64" => default
            .parse::<i64>()
            .map(Value::from)
            .unwrap_or_else(|_| Value::String(default.to_string())),
        "f32" | "f64" => default
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(default.to_string())),
        "bool" => default
            .parse::<bool>()
            .map(Value::Bool)
            .unwrap_or_else(|_| Value::String(default.to_string())),
        _ => Value::String(default.to_string()),
    }
}

pub(super) fn openai_tool(name: &str, description: &str, parameters: Value) -> OpenAiTool {
    OpenAiTool {
        tool_type: "function".to_string(),
        function: OpenAiFunction {
            name: name.to_string(),
            description: Some(description.to_string()),
            parameters,
        },
    }
}

pub(super) fn object_schema(properties: Map<String, Value>, required: &[&str]) -> Value {
    serde_json::json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false
    })
}

pub(super) fn paginated_schema(extra: &[(&str, Value)]) -> Value {
    let mut properties = Map::from_iter([
        (
            "cursor".to_string(),
            integer_schema(
                "Optional zero-based result cursor. Omit to start at the first item.",
                0,
                i32::MAX as i64,
            ),
        ),
        (
            "limit".to_string(),
            integer_schema(
                "Optional maximum rows. Omit (or pass 0) to return every matching item.",
                0,
                i32::MAX as i64,
            ),
        ),
    ]);
    for (name, schema) in extra {
        properties.insert((*name).to_string(), schema.clone());
    }
    object_schema(properties, &[])
}

pub(super) fn transform_schema() -> Value {
    object_schema(
        Map::from_iter([
            ("position".to_string(), vec3_schema("Local XYZ position.")),
            (
                "rotation_deg".to_string(),
                vec3_schema("Local XYZ Euler rotation in degrees."),
            ),
            ("scale".to_string(), vec3_schema("Local XYZ scale.")),
        ]),
        &[],
    )
}

pub(super) fn vec3_schema(description: &str) -> Value {
    serde_json::json!({
        "type": "array",
        "description": description,
        "items": {"type": "number"},
        "minItems": 3,
        "maxItems": 3
    })
}

fn scene_entity_schema() -> Value {
    object_schema(
        Map::from_iter([
            (
                "kind".to_string(),
                enum_schema(
                    "Primitive to create. Use empty together with mesh_asset or light for component-only entities.",
                    PRIMITIVE_KINDS,
                ),
            ),
            ("name".to_string(), string_schema("Unique entity name.")),
            (
                "parent".to_string(),
                string_schema("Optional group ID, UUID, name, or path."),
            ),
            ("transform".to_string(), transform_schema()),
            (
                "color_rgba".to_string(),
                color_schema("RGBA channels from 0 to 255."),
            ),
            (
                "light".to_string(),
                light_schema(),
            ),
            (
                "mesh_asset".to_string(),
                mesh_asset_schema(),
            ),
            (
                "surface".to_string(),
                surface_schema(),
            ),
            (
                "pivot".to_string(),
                pivot_schema(),
            ),
            (
                "semantic_role".to_string(),
                string_schema("Semantic role such as store.shelf."),
            ),
            (
                "stable_key".to_string(),
                string_schema("Unique reconciliation key."),
            ),
            ("tags".to_string(), semantic_tags_schema()),
            (
                "agent_origin".to_string(),
                string_schema("Task or workflow origin."),
            ),
        ]),
        &["kind", "name"],
    )
}

fn scene_group_schema() -> Value {
    object_schema(
        Map::from_iter([
            ("name".to_string(), string_schema("Unique group name.")),
            (
                "parent".to_string(),
                string_schema("Optional group ID, UUID, name, or path."),
            ),
            ("transform".to_string(), transform_schema()),
            (
                "semantic_role".to_string(),
                string_schema("Semantic role for the group."),
            ),
            (
                "stable_key".to_string(),
                string_schema("Unique reconciliation key."),
            ),
            ("tags".to_string(), semantic_tags_schema()),
            (
                "agent_origin".to_string(),
                string_schema("Task or workflow origin."),
            ),
        ]),
        &["name"],
    )
}

pub(super) fn scene_build_schema() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "parent": string_schema("Optional existing group that receives the generated structure."),
            "design_profile": {
                "type": "string",
                "description": "Optional design contract. Use supermarket, building, parking, outdoor, real_world, or generic for a real-world request.",
                "enum": ["generic", "real_world", "building", "supermarket", "parking", "outdoor"]
            },
            "groups": {
                "type": "array",
                "description": "Folders/groups to create before entities.",
                "items": scene_group_schema(),
                "maxItems": 32
            },
            "entities": {
                "type": "array",
                "description": "Primitive, mesh-asset or light entities to create after groups. Imported mesh paths live under assets; lights use the light component.",
                "items": scene_entity_schema(),
                "maxItems": 128
            }
        },
        "additionalProperties": false
    })
}

pub(super) fn scene_reconcile_schema() -> Value {
    let mut schema = scene_build_schema();
    schema["description"] = Value::String(
        "Keyed desired scene state. Existing stable_key values are updated instead of duplicated."
            .to_string(),
    );
    schema["properties"]["groups"]["items"]["required"] = serde_json::json!(["name", "stable_key"]);
    schema["properties"]["entities"]["items"]["required"] =
        serde_json::json!(["kind", "name", "stable_key"]);
    schema
}

pub(super) fn batch_operation_params_schema() -> Value {
    object_schema(
        Map::from_iter([
            (
                "kind".to_string(),
                enum_schema(
                    "Primitive to create. Use empty together with mesh_asset or light for component-only entities.",
                    PRIMITIVE_KINDS,
                ),
            ),
            (
                "primitive".to_string(),
                enum_schema("Canonical primitive alias.", PRIMITIVE_KINDS),
            ),
            (
                "type".to_string(),
                string_schema("Primitive alias accepted for compatibility."),
            ),
            (
                "shape".to_string(),
                string_schema("Primitive alias accepted for compatibility."),
            ),
            ("name".to_string(), string_schema("Entity or group name.")),
            (
                "target".to_string(),
                string_schema("Entity or group target."),
            ),
            (
                "parent".to_string(),
                string_schema("Parent ID, UUID, name, path, or root."),
            ),
            (
                "preserve_world".to_string(),
                boolean_schema("Keep world transform during reparenting."),
            ),
            (
                "offset".to_string(),
                vec3_schema("Local duplication offset."),
            ),
            (
                "count".to_string(),
                integer_schema("Number of duplicates or template instances.", 1, 128),
            ),
            (
                "axis".to_string(),
                enum_schema("Array or snap axis.", &["x", "y", "z"]),
            ),
            (
                "mode".to_string(),
                enum_schema("Snap mode.", &["grid", "floor", "surface"]),
            ),
            (
                "snap_to".to_string(),
                string_schema("Surface entity target."),
            ),
            (
                "placement".to_string(),
                enum_schema("Surface placement.", &["before", "after", "center"]),
            ),
            (
                "gap".to_string(),
                number_schema("Surface separation.", 0.0, 1000.0),
            ),
            (
                "grid".to_string(),
                number_schema("Grid interval.", 0.001, 1000.0),
            ),
            ("transform".to_string(), transform_schema()),
            (
                "color_rgba".to_string(),
                color_schema("RGBA channels from 0 to 255."),
            ),
            (
                "color".to_string(),
                color_schema("RGBA channels from 0 to 255."),
            ),
            ("light".to_string(), light_schema()),
            ("mesh_asset".to_string(), mesh_asset_schema()),
            ("surface".to_string(), surface_schema()),
            ("pivot".to_string(), pivot_schema()),
            ("visible".to_string(), boolean_schema("Entity visibility.")),
            ("locked".to_string(), boolean_schema("Editor lock state.")),
            ("animation".to_string(), serde_json::json!({"type":["object","null"],"description":"Replace or remove the transform animation rig on scene_update."})),
            ("animation_clip".to_string(), serde_json::json!({"type":"object","description":"Append a GLB clip on scene_update using asset, clip and bindings."})),
            ("animation_asset".to_string(), serde_json::json!({"type":["string","null"],"description":"Link a reusable .animation.json file under project assets on scene_update; null unlinks it."})),
            ("semantic_role".to_string(), string_schema("Semantic role.")),
            (
                "stable_key".to_string(),
                string_schema("Unique reconciliation key."),
            ),
            ("tags".to_string(), semantic_tags_schema()),
            (
                "agent_origin".to_string(),
                string_schema("Task or workflow origin."),
            ),
            (
                "spacing".to_string(),
                number_schema("Grid or array spacing.", -10000.0, 10000.0),
            ),
            (
                "factor".to_string(),
                number_schema("Scale factor.", -10000.0, 10000.0),
            ),
            (
                "x".to_string(),
                number_schema("X component.", -100000.0, 100000.0),
            ),
            (
                "y".to_string(),
                number_schema("Y component.", -100000.0, 100000.0),
            ),
            (
                "z".to_string(),
                number_schema("Z component.", -100000.0, 100000.0),
            ),
            (
                "rx".to_string(),
                number_schema("X rotation component.", -36000.0, 36000.0),
            ),
            (
                "ry".to_string(),
                number_schema("Y rotation component.", -36000.0, 36000.0),
            ),
            (
                "rz".to_string(),
                number_schema("Z rotation component.", -36000.0, 36000.0),
            ),
            (
                "sx".to_string(),
                number_schema("X scale component.", -10000.0, 10000.0),
            ),
            (
                "sy".to_string(),
                number_schema("Y scale component.", -10000.0, 10000.0),
            ),
            (
                "sz".to_string(),
                number_schema("Z scale component.", -10000.0, 10000.0),
            ),
        ]),
        &[],
    )
}

pub(super) fn color_schema(description: &str) -> Value {
    serde_json::json!({
        "type": "array",
        "description": description,
        "items": {"type": "integer", "minimum": 0, "maximum": 255},
        "minItems": 3,
        "maxItems": 4
    })
}

pub(super) fn semantic_tags_schema() -> Value {
    serde_json::json!({
        "type": "array",
        "description": "Searchable semantic tags.",
        "items": {"type": "string", "maxLength": 64},
        "maxItems": 32
    })
}

pub(super) fn expected_scene_state_schema() -> Value {
    object_schema(
        Map::from_iter([
            (
                "primitive".to_string(),
                string_schema("Expected primitive kind, such as cube or sphere."),
            ),
            ("transform".to_string(), transform_schema()),
            (
                "color_rgba".to_string(),
                color_schema("Expected RGBA channels from 0 to 255."),
            ),
            (
                "parent".to_string(),
                string_schema("Expected parent target, or root."),
            ),
        ]),
        &[],
    )
}

pub(super) fn light_schema() -> Value {
    serde_json::json!({
        "type": ["object", "null"],
        "description": "Entity light component. kind=point or spot, RGB color bytes, intensity, range in metres and optional spot cones. Null removes the light on game.update.",
        "properties": {
            "kind": {
                "type": "string",
                "description": "Point emits in every direction; spot follows the entity's local -Z axis with inner/outer cones.",
                "enum": ["point", "spot"]
            },
            "color": {
                "type": "array",
                "description": "RGB bytes in sRGB space.",
                "items": {"type": "integer", "minimum": 0, "maximum": 255},
                "minItems": 3,
                "maxItems": 3
            },
            "intensity": number_schema("Light multiplier, not lux.", 0.0, 64.0),
            "range": number_schema("Reach in metres; intensity reaches zero at this distance.", 0.05, 10000.0),
            "inner_cone_degrees": number_schema("Spot inner cone in degrees.", 0.0, 179.0),
            "outer_cone_degrees": number_schema("Spot outer cone in degrees; must exceed the inner cone.", 0.0, 179.0),
            "enabled": boolean_schema("Light enabled state."),
            "casts_shadows": boolean_schema("Requests a local shadow. The shared atlas fits up to four spot lights or one omnidirectional point light.")
        },
        "additionalProperties": false
    })
}

pub(super) fn light_color_schema() -> Value {
    serde_json::json!({
        "type": "array",
        "description": "RGB bytes in sRGB space.",
        "items": {"type": "integer", "minimum": 0, "maximum": 255},
        "minItems": 3,
        "maxItems": 3
    })
}

pub(super) fn surface_schema() -> Value {
    serde_json::json!({
        "type": ["object", "null"],
        "description": "Base-color surface. texture is resolved under the project assets directory; a leading assets/ prefix is normalized once. tiling is [u,v]; unlit skips scene lighting; double_sided disables back-face culling; opacity and alpha_cutoff are 0..1. alpha_mode controls opaque, cutout mask or blended rendering. Null restores the default surface.",
        "properties": {
            "texture": string_schema("Base-color texture path such as generated/wall.png (assets/generated/wall.png is also accepted and normalized)."),
            "tiling": {
                "type": "array",
                "description": "Texture repeat on U and V.",
                "items": {"type": "number"},
                "minItems": 2,
                "maxItems": 2
            },
            "unlit": boolean_schema("Render without scene lighting."),
            "double_sided": boolean_schema("Render both faces."),
            "opacity": number_schema("Surface opacity.", 0.0, 1.0),
            "alpha_mode": enum_schema("Alpha handling mode.", &["opaque", "mask", "blend"]),
            "alpha_cutoff": number_schema("Mask mode discards fragments below this alpha value.", 0.0, 1.0)
        },
        "additionalProperties": false
    })
}

pub(super) fn mesh_asset_reference_schema() -> Value {
    object_schema(
        Map::from_iter([
            (
                "path".to_string(),
                string_schema("Mesh path under assets, for example models/shelf.glb."),
            ),
            (
                "node".to_string(),
                integer_schema(
                    "Optional source node index inside the glTF document.",
                    0,
                    65535,
                ),
            ),
            (
                "import_scale".to_string(),
                number_schema(
                    "Uniform import scale applied after the node transform.",
                    0.0001,
                    10000.0,
                ),
            ),
            (
                "content_hash".to_string(),
                string_schema("Optional cached content hash; usually supplied by the importer."),
            ),
        ]),
        &["path"],
    )
}

pub(super) fn mesh_asset_schema() -> Value {
    serde_json::json!({
        "type": ["string", "null"],
        "description": "Static mesh asset path relative to the project assets directory, for example models/shelf.glb. Supports .glb and .gltf; null unlinks it on game.update."
    })
}

pub(super) fn pivot_schema() -> Value {
    enum_schema(
        "Local pivot used for placement and scaling: geometric center, base, or one of the lower corners.",
        &["center", "base", "corner"],
    )
}

pub(super) fn string_schema(description: &str) -> Value {
    serde_json::json!({"type": "string", "description": description})
}

pub(super) fn boolean_schema(description: &str) -> Value {
    serde_json::json!({"type": "boolean", "description": description})
}

pub(super) fn number_schema(description: &str, minimum: f64, maximum: f64) -> Value {
    serde_json::json!({
        "type": "number",
        "description": description,
        "minimum": minimum,
        "maximum": maximum
    })
}

pub(super) fn integer_schema(
    description: &str,
    minimum: impl Into<i64>,
    maximum: impl Into<i64>,
) -> Value {
    serde_json::json!({
        "type": "integer",
        "description": description,
        "minimum": minimum.into(),
        "maximum": maximum.into()
    })
}

pub(super) fn enum_schema(description: &str, values: &[&str]) -> Value {
    serde_json::json!({
        "type": "string",
        "description": description,
        "enum": values
    })
}
