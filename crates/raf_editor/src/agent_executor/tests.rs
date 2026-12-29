use std::collections::HashMap;

use raf_ai::agent_runtime::{AgentToolKind, ToolExecutionMode};
use raf_ai::provider::AgentMode;
use raf_core::config::EngineSettings;
use raf_core::project::ProjectType;
use raf_core::scene::SceneGraph;
use raf_core::{CommandEndpoint, CommandSource, EngineCommandRequest, Language, TransactionLedger};

use crate::commands::catalog::CommandCatalog;
use crate::commands::game::{HeadlessGameViewportPort, SceneSelectionState};
use crate::commands::gateway::CommandGateway;

use super::evidence::{compact_command_data, verify_entity_postcondition};
use super::execution::AgentParsedExecutor;
use super::native_agent_budget;
use super::verify_postconditions;
use super::world_build::{
    normalize_scene_arguments, translate_arguments, translate_batch, translate_build,
};
use super::*;

#[test]
fn simple_noun_prompts_still_expose_the_authoring_core_and_program_tools() {
    let catalog = CommandCatalog::builtin();
    for prompt in ["un supermercado", "una estacion abandonada", "un nivel"] {
        let pack = AgentToolExecutor::build_tool_pack(
            &catalog,
            Language::English,
            Some(ProjectType::Game),
            AgentMode::Active,
            prompt,
        );
        for name in [
            "scene_build",
            "scene_reconcile",
            "scene_batch",
            "scene_digest",
            "scene_program",
            "scene_commit",
            "scene_cancel",
            "scene_patch",
            "scene_camera",
            "scene_component",
            "capabilities_call",
            "world_brief",
            "game_completion_audit",
            "viewport_capture",
            "scene_visual_review",
            "script_write",
            "script_validate",
        ] {
            assert!(
                pack.tools.iter().any(|tool| tool.function.name == name),
                "prompt '{prompt}' is missing {name}"
            );
        }
        // The default pack is complete: no tool-count ceiling and nothing
        // withheld by prompt keywords.
        assert!(
            pack.dropped_tools.is_empty(),
            "prompt '{prompt}' withheld tools: {:?}",
            pack.dropped_tools
        );
        assert!(
            pack.tools
                .iter()
                .all(|tool| pack.routes.contains_key(&tool.function.name)),
            "prompt '{prompt}' routes must cover every advertised tool"
        );
        assert!(
            pack.routes.len() <= pack.tools.len() + 1,
            "prompt '{prompt}' routes contain more than the hidden terrain_configure alias"
        );
    }
}

#[test]
fn terrain_tool_pack_exposes_all_catalog_commands_and_inspect_reads_only() {
    let catalog = CommandCatalog::builtin();
    let terrain_commands = catalog
        .commands
        .iter()
        .filter(|command| command.name.starts_with("terrain."))
        .collect::<Vec<_>>();
    assert_eq!(terrain_commands.len(), 37);
    let read_commands = [
        "terrain.info",
        "terrain.debug",
        "terrain.brush_preview",
        "terrain.sample",
        "terrain.raycast",
        "terrain.region.select",
        "terrain.stats",
        "terrain.cross_section",
        "terrain.sites",
        "terrain.map",
    ];
    let active = AgentToolExecutor::build_tool_pack(
        &catalog,
        Language::English,
        Some(ProjectType::Game),
        AgentMode::Active,
        "terrain",
    );
    assert!(active.routes.contains_key("terrain_summary"));
    assert!(active.routes.contains_key("world_streaming_configure"));
    assert!(active.routes.contains_key("terrain_configure"));
    assert!(
        !active
            .tools
            .iter()
            .any(|tool| tool.function.name == "terrain_configure"),
        "terrain_configure is a hidden alias, not an advertised tool"
    );
    for command in &terrain_commands {
        let name = command.name.replace('.', "_");
        let route = active
            .routes
            .get(&name)
            .unwrap_or_else(|| panic!("missing terrain tool route {name}"));
        assert_eq!(route.command_name.as_deref(), Some(command.name.as_str()));
        let expected = if read_commands.contains(&command.name.as_str()) {
            AgentToolKind::Read
        } else {
            AgentToolKind::Mutation
        };
        assert_eq!(route.kind, expected, "{}", command.name);
        assert!(
            active.tools.iter().any(|tool| tool.function.name == name),
            "missing advertised terrain tool {name}"
        );
    }
    let inspect = AgentToolExecutor::build_tool_pack(
        &catalog,
        Language::English,
        Some(ProjectType::Game),
        AgentMode::Inspect,
        "terrain",
    );
    assert!(inspect.routes.contains_key("terrain_summary"));
    for command in &terrain_commands {
        let name = command.name.replace('.', "_");
        let entry = inspect.routes.get(&name);
        if read_commands.contains(&command.name.as_str()) {
            assert!(entry.is_some(), "inspect missing read terrain tool {name}");
            assert_eq!(entry.unwrap().kind, AgentToolKind::Read);
        } else {
            assert!(
                entry.is_none(),
                "inspect exposed mutation terrain tool {name}"
            );
        }
    }
    assert!(!inspect.routes.contains_key("world_streaming_configure"));
    assert!(!inspect.routes.contains_key("terrain_configure"));
}

#[test]
fn agent_harness_runtime_prompt_exposes_capture_state_and_control_within_budget() {
    let catalog = CommandCatalog::builtin();
    let pack = AgentToolExecutor::build_tool_pack(
        &catalog,
        Language::English,
        Some(ProjectType::Game),
        AgentMode::Active,
        "Itera el runtime con headless capture y fixed_hz para verificar el gameplay",
    );
    assert!(
        pack.dropped_tools.is_empty(),
        "default runtime pack must not withhold tools: {:?}",
        pack.dropped_tools
    );
    for name in ["runtime_capture", "runtime_state", "runtime_control"] {
        assert!(
            pack.tools.iter().any(|tool| tool.function.name == name),
            "missing {name}"
        );
    }
    let inspect = AgentToolExecutor::build_tool_pack(
        &catalog,
        Language::English,
        Some(ProjectType::Game),
        AgentMode::Inspect,
        "runtime capture and runtime state",
    );
    assert!(inspect
        .tools
        .iter()
        .any(|tool| tool.function.name == "runtime_capture"));
    assert!(!inspect
        .tools
        .iter()
        .any(|tool| tool.function.name == "runtime_control"));
}

#[test]
fn program_tools_are_not_advertised_in_inspect_mode() {
    let catalog = CommandCatalog::builtin();
    let pack = AgentToolExecutor::build_tool_pack(
        &catalog,
        Language::English,
        Some(ProjectType::Game),
        AgentMode::Inspect,
        "un supermercado",
    );
    for name in [
        "scene_program",
        "scene_commit",
        "scene_cancel",
        "scene_camera",
        "scene_component",
    ] {
        assert!(
            !pack.tools.iter().any(|tool| tool.function.name == name),
            "{name} must not be mutable in Inspect"
        );
    }
    assert!(pack
        .tools
        .iter()
        .any(|tool| tool.function.name == "scene_digest"));
}

#[test]
fn viewport_capture_top_down_map_returns_a_structured_artifact_with_obstacles() {
    let root = std::env::temp_dir().join(format!(
        "raf-tool-top-down-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let project = raf_core::project::Project::create(
        "MapToolDemo",
        raf_core::project::ProjectType::Game,
        &root,
    )
    .unwrap();
    let mut scene = SceneGraph::new();
    let floor = scene.add_root("Floor");
    if let Some(node) = scene.get_mut(floor) {
        node.primitive = raf_core::scene::Primitive::Plane;
        node.scale = glam::Vec3::new(10.0, 1.0, 10.0);
    }
    let wall = scene.add_root("Wall");
    if let Some(node) = scene.get_mut(wall) {
        node.primitive = raf_core::scene::Primitive::Cube;
        node.position = glam::Vec3::new(0.0, 1.0, 0.0);
        node.scale = glam::Vec3::new(6.0, 2.0, 0.3);
        node.collider.collider_type = raf_core::scene::ColliderType::Aabb;
    }
    let mut selection = SceneSelectionState::default();
    let mut viewport = HeadlessGameViewportPort::default();
    let mut asset_tools = crate::agent_asset_tools::AgentAssetTools::default();
    let mut runtime_captures = super::AgentRuntimeCaptures::default();
    let studio = raf_core::ai::ExternalAssetStudio::default();
    let mut ledger = TransactionLedger::default();
    let mut editor_actions = Vec::new();
    let mut canvas_changed = false;
    let mut routes = HashMap::new();
    routes.insert(
        "viewport_capture".to_string(),
        AgentToolRoute {
            command_name: None,
            kind: AgentToolKind::Read,
        },
    );
    let catalog = CommandCatalog::builtin();
    let agent_project = AgentProjectContext {
        root: project.path.clone(),
        project_type: raf_core::project::ProjectType::Game,
    };
    let engine_settings = EngineSettings::default();
    let mut executor = AgentToolExecutor {
        asset_tools: &mut asset_tools,
        runtime_captures: &mut runtime_captures,
        runtime_document: None,
        asset_studio: &studio,
        image_provider: None,
        image_model: String::new(),
        vision_reviewer: None,
        scene: &mut scene,
        selection: &mut selection,
        viewport: &mut viewport,
        graphics: None,
        electronics: None,
        project: Some(agent_project),
        project_info: Some(&project),
        engine_settings: &engine_settings,
        project_assets: &[],
        active_session: "test",
        catalog_pending: false,
        catalog_error: None,
        catalog: &catalog,
        language: Language::English,
        routes,
        ledger: &mut ledger,
        editor_actions: &mut editor_actions,
        canvas_changed: &mut canvas_changed,
    };
    let result = executor
        .execute(
            "map-call",
            "viewport_capture",
            serde_json::json!({"preset":"top_down_map","width":256,"height":256}),
            ToolExecutionMode::Inspect,
        )
        .expect("map capture");
    assert!(result.ok, "{:?}", result.details);
    assert_eq!(result.data["mode"], "top_down_map");
    assert!(result.data["colliders"].as_array().unwrap().len() >= 1);
    assert!(result.data["labels"].as_array().unwrap().len() >= 1);
    let uri = result.data["artifact"]["uri"].as_str().expect("artifact");
    assert!(project.path.join(uri).exists());
    assert!(!result.artifacts.is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn scene_visual_review_without_a_vision_model_returns_a_structured_fallback() {
    let catalog = CommandCatalog::builtin();
    let mut scene = SceneGraph::new();
    let mut selection = SceneSelectionState::default();
    let mut viewport = HeadlessGameViewportPort::default();
    let mut asset_tools = crate::agent_asset_tools::AgentAssetTools::default();
    let mut runtime_captures = super::AgentRuntimeCaptures::default();
    let studio = raf_core::ai::ExternalAssetStudio::default();
    let mut ledger = TransactionLedger::default();
    let mut editor_actions = Vec::new();
    let mut canvas_changed = false;
    let mut routes = HashMap::new();
    routes.insert(
        "scene_visual_review".to_string(),
        AgentToolRoute {
            command_name: None,
            kind: AgentToolKind::Read,
        },
    );
    let engine_settings = EngineSettings::default();
    let mut executor = AgentToolExecutor {
        asset_tools: &mut asset_tools,
        runtime_captures: &mut runtime_captures,
        runtime_document: None,
        asset_studio: &studio,
        image_provider: None,
        image_model: String::new(),
        vision_reviewer: None,
        scene: &mut scene,
        selection: &mut selection,
        viewport: &mut viewport,
        graphics: None,
        electronics: None,
        project: None,
        project_info: None,
        engine_settings: &engine_settings,
        project_assets: &[],
        active_session: "",
        catalog_pending: false,
        catalog_error: None,
        catalog: &catalog,
        language: Language::English,
        routes,
        ledger: &mut ledger,
        editor_actions: &mut editor_actions,
        canvas_changed: &mut canvas_changed,
    };
    let result = executor
        .execute(
            "vision-call",
            "scene_visual_review",
            serde_json::json!({}),
            ToolExecutionMode::Inspect,
        )
        .expect("the fallback must be a tool result, not an adapter error");
    assert!(result.ok);
    assert!(result.partial);
    assert_eq!(result.data["status"], "unavailable");
    assert_eq!(result.data["fallback"], "vision_unavailable");
    assert!(result
        .warnings
        .iter()
        .any(|warning| warning.contains("vision-capable")));
    assert_eq!(
        result
            .verification
            .as_ref()
            .and_then(|value| value.get("status")),
        Some(&serde_json::json!("not_checked"))
    );
}

#[test]
fn image_intent_exposes_real_generation_choices_without_separate_model_roles() {
    let catalog = CommandCatalog::builtin();
    let active = AgentToolExecutor::build_tool_pack(
        &catalog,
        Language::English,
        Some(ProjectType::Game),
        AgentMode::Active,
        "Genera una imagen en el estudio externo",
    );
    for name in [
        "asset_generate_local_png",
        "asset_generate_image",
        "external_studio_install",
        "external_studio_generate",
    ] {
        assert!(
            active.tools.iter().any(|tool| tool.function.name == name),
            "missing {name}"
        );
    }
    assert!(active.dropped_tools.is_empty());
    let inspect = AgentToolExecutor::build_tool_pack(
        &catalog,
        Language::English,
        Some(ProjectType::Game),
        AgentMode::Inspect,
        "Genera una imagen en el estudio externo",
    );
    assert!(!inspect
        .tools
        .iter()
        .any(|tool| tool.function.name.starts_with("asset_generate")
            || tool.function.name.starts_with("external_studio")));
}

#[test]
fn game_tool_pack_is_complete_and_never_exposes_electronics() {
    let catalog = CommandCatalog::builtin();
    let pack = AgentToolExecutor::build_tool_pack(
        &catalog,
        Language::English,
        Some(ProjectType::Game),
        AgentMode::Active,
        "Create a detailed store shelf",
    );

    assert!(pack.dropped_tools.is_empty());
    assert!(pack.tools.len() > 76);
    assert!(pack
        .tools
        .iter()
        .any(|tool| tool.function.name == "scene_batch"));
    assert!(pack
        .tools
        .iter()
        .any(|tool| tool.function.name == "scene_build"));
    assert!(pack
        .tools
        .iter()
        .any(|tool| tool.function.name == "scene_create_group"));
    assert!(pack
        .tools
        .iter()
        .any(|tool| tool.function.name == "scene_reparent"));
    assert!(pack
        .tools
        .iter()
        .any(|tool| tool.function.name == "scene_repair"));
    assert!(pack
        .tools
        .iter()
        .any(|tool| tool.function.name == "scene_inspect"));
    assert!(pack
        .tools
        .iter()
        .any(|tool| tool.function.name == "project_health"));
    assert!(pack
        .tools
        .iter()
        .any(|tool| tool.function.name == "viewport_capture"));
    assert!(!pack
        .tools
        .iter()
        .any(|tool| tool.function.name.starts_with("electronics_")));
}

#[test]
fn reduced_compatibility_pack_is_opt_in_and_bounded() {
    let catalog = CommandCatalog::builtin();
    let full = AgentToolExecutor::build_tool_pack_with_options(
        &catalog,
        Language::English,
        Some(ProjectType::Game),
        AgentMode::Active,
        "Create a detailed store shelf with scripts, lighting, assets and prefabs",
        false,
    );
    assert!(full.dropped_tools.is_empty());
    let reduced = AgentToolExecutor::build_tool_pack_with_options(
        &catalog,
        Language::English,
        Some(ProjectType::Game),
        AgentMode::Active,
        "Create a detailed store shelf with scripts, lighting, assets and prefabs",
        true,
    );
    assert!(reduced.tools.len() <= 76);
    assert!(reduced.routes.len() == reduced.tools.len());
    assert!(full.tools.len() > reduced.tools.len());
}

#[test]
fn gameplay_prompt_exposes_lighting_scripting_and_visual_completion_tools() {
    let catalog = CommandCatalog::builtin();
    let pack = AgentToolExecutor::build_tool_pack(
            &catalog,
            Language::English,
            Some(ProjectType::Game),
            AgentMode::Active,
            "Crea un mapa enorme de un desierto con un muro que se debe saltar y si se salta te da puntos",
        );
    for name in [
        "script_write",
        "script_attach",
        "script_validate",
        "lighting_inspect",
        "lighting_set",
        "viewport_capture",
        "game_completion_audit",
    ] {
        assert!(
            pack.tools.iter().any(|tool| tool.function.name == name),
            "missing {name}: {:?}",
            pack.tools
                .iter()
                .map(|tool| tool.function.name.as_str())
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn continuation_prompt_keeps_game_mutation_tools_available() {
    let catalog = CommandCatalog::builtin();
    let pack = AgentToolExecutor::build_tool_pack(
        &catalog,
        Language::English,
        Some(ProjectType::Game),
        AgentMode::Active,
        "Continúa y termina la tienda con la estructura modular pendiente",
    );

    assert!(pack
        .tools
        .iter()
        .any(|tool| tool.function.name == "scene_build"));
    assert!(pack
        .tools
        .iter()
        .any(|tool| tool.function.name == "scene_create"));
    assert!(pack.routes.contains_key("scene_build"));
    assert!(pack.routes.contains_key("scene_create"));
}

#[test]
fn batch_schema_exposes_nested_scene_values() {
    let catalog = CommandCatalog::builtin();
    let pack = AgentToolExecutor::build_tool_pack(
        &catalog,
        Language::English,
        Some(ProjectType::Game),
        AgentMode::Active,
        "Create a detailed store shelf",
    );
    let batch = pack
        .tools
        .iter()
        .find(|tool| tool.function.name == "scene_batch")
        .expect("scene_batch");
    let params =
        &batch.function.parameters["properties"]["operations"]["items"]["properties"]["params"];
    assert_eq!(params["type"], "object");
    assert_eq!(params["properties"]["transform"]["type"], "object");
    assert_eq!(
        params["properties"]["transform"]["properties"]["position"]["type"],
        "array"
    );
    assert_eq!(params["properties"]["color_rgba"]["type"], "array");
}

#[test]
fn inspect_mode_never_exposes_mutations() {
    let catalog = CommandCatalog::builtin();
    let pack = AgentToolExecutor::build_tool_pack(
        &catalog,
        Language::English,
        Some(ProjectType::Game),
        AgentMode::Inspect,
        "Create a detailed store shelf",
    );

    assert!(pack
        .routes
        .values()
        .all(|route| route.kind == AgentToolKind::Read));
}

#[test]
fn semantic_scene_arguments_reach_the_game_kernel_without_lossy_flattening() {
    let mut arguments = serde_json::json!({
        "kind": "cube",
        "name": "Shelf",
        "transform": {
            "position": [1, 2, 3],
            "rotation_deg": [0, 90, 0],
            "scale": [2, 3, 4]
        },
        "color_rgba": [10, 20, 30, 255]
    });
    normalize_scene_arguments(&mut arguments).unwrap();

    assert_eq!(arguments["primitive"], "cube");
    assert_eq!(arguments["transform"]["position"][0], 1);
    assert_eq!(arguments["transform"]["rotation_deg"][1], 90);
    assert_eq!(arguments["transform"]["scale"][2], 4);
    assert_eq!(arguments["color_rgba"][2], 30);
    assert!(arguments.get("kind").is_none());
}

#[test]
fn batch_translation_accepts_semantic_and_canonical_scene_operations() {
    let mut arguments = serde_json::json!({
        "operations": [
            {
                "name": "scene_create",
                "params": {
                    "kind": "sphere",
                    "name": "Display",
                    "transform": {"position": [1, 2, 3]}
                }
            },
            {
                "name": "/game.update",
                "params": {"target": "Display", "color_rgba": [10, 20, 30, 255]}
            }
        ]
    });

    translate_batch(&mut arguments).unwrap();

    assert_eq!(arguments["operations"][0]["name"], "game.add");
    assert_eq!(arguments["operations"][0]["params"]["primitive"], "sphere");
    assert_eq!(arguments["operations"][1]["name"], "game.update");
    assert_eq!(arguments["operations"][1]["params"]["color_rgba"][2], 30);
}

#[test]
fn batch_translation_rejects_missing_or_non_object_params() {
    let mut missing = serde_json::json!({
        "operations": [{"name": "scene_create"}]
    });
    assert!(translate_batch(&mut missing).is_err());

    let mut invalid = serde_json::json!({
        "operations": [{"name": "scene_create", "params": []}]
    });
    assert!(translate_batch(&mut invalid).is_err());
}

#[test]
fn build_translation_keeps_groups_and_nested_entity_values() {
    let mut arguments = serde_json::json!({
        "groups": [{"name": "Structure"}],
        "entities": [{
            "kind": "cube",
            "name": "Floor",
            "transform": {"position": [0, 1, 2], "scale": [4, 1, 2]},
            "color_rgba": [60, 150, 90, 255]
        }]
    });

    translate_build(&mut arguments).unwrap();

    assert_eq!(arguments["groups"][0]["name"], "Structure");
    assert_eq!(arguments["entities"][0]["primitive"], "cube");
    assert_eq!(arguments["entities"][0]["transform"]["scale"][0], 4);
    assert_eq!(arguments["entities"][0]["color_rgba"][1], 150);
}

#[test]
fn postconditions_detect_a_transform_or_color_mismatch() {
    let scene = SceneGraph::new();
    let failures = verify_entity_postcondition(
        &serde_json::json!({
            "primitive": "cube",
            "name": "Shelf",
            "transform": {"position": [1, 2, 3]},
            "color_rgba": [10, 20, 30, 255]
        }),
        &serde_json::json!({
            "id": 0,
            "name": "Shelf",
            "primitive": "Cube",
            "position": [0, 0, 0],
            "rotation_deg": [0, 0, 0],
            "scale": [1, 1, 1],
            "color_rgba": [224, 116, 24, 255],
            "parent_id": null
        }),
        &scene,
    );

    assert_eq!(failures.len(), 2);
    assert!(failures.iter().any(|failure| failure.contains("position")));
    assert!(failures
        .iter()
        .any(|failure| failure.contains("color_rgba")));
}

#[test]
fn harness_parent_verification_reads_live_graph_for_semantic_inspection() {
    let mut scene = SceneGraph::new();
    let parent = scene.add_root_folder("Building");
    let child = scene.add_child(parent, "Door");
    let inspection = raf_core::agent_context::scene_inspect(
        &scene,
        &serde_json::json!({"target": child.0.to_string()}),
        &[],
    );
    let expected = serde_json::json!({"parent": "Building"});
    let entity = &inspection.data["entity"];
    assert!(!entity.is_null());
    assert!(verify_entity_postcondition(&expected, entity, &scene).is_empty());
    scene.reparent_node(child, None);
    assert!(!verify_entity_postcondition(&expected, entity, &scene).is_empty());
}

#[test]
fn harness_scripting_survives_a_mixed_world_build_request() {
    let pack = AgentToolExecutor::build_tool_pack(
        &CommandCatalog::builtin(),
        Language::English,
        Some(ProjectType::Game),
        AgentMode::Active,
        "Create a world with scripts, lighting, image assets, prefabs and grid layout",
    );
    assert!(pack.dropped_tools.is_empty());
    for name in [
        "script_create",
        "script_attach",
        "script_validate",
        "assembly_revert",
        "assembly_update",
        "assembly_make_unique",
        "scene_build",
        "scene_verify",
        "capabilities_search",
    ] {
        assert!(pack.routes.contains_key(name), "missing {name}");
    }
}

#[test]
fn harness_large_batch_is_verified_before_model_compaction() {
    use crate::commands::game::HeadlessGameViewportPort;
    let mut scene = SceneGraph::new();
    let mut selection = SceneSelectionState::default();
    let mut viewport = HeadlessGameViewportPort::default();
    let mut actions = Vec::new();
    let params = serde_json::json!({"operations": (0..38).map(|i|
            serde_json::json!({"name":"game.add", "params":{
                "primitive":"sphere", "name":format!("Object_{i}"), "position":[i,0,0]
            }})).collect::<Vec<_>>()});
    let executor = AgentParsedExecutor {
        scene: &mut scene,
        selection: &mut selection,
        viewport: &mut viewport,
        electronics: None,
        project: None,
        editor_actions: &mut actions,
    };
    let mut gateway = CommandGateway::new(executor);
    let mut request = EngineCommandRequest::new("game.batch", params.clone(), CommandSource::Agent);
    request.confirm = true;
    let default_settings = EngineSettings::default();
    let budget = native_agent_budget(&default_settings);
    assert!(budget.max_scene_operations.is_none());
    assert!(budget.max_scene_entities.is_none());
    assert!(budget.max_result_bytes.is_none());
    let mut limited_settings = EngineSettings::default();
    limited_settings.agent_scene_budget_enabled = true;
    limited_settings.agent_max_scene_operations = 7;
    assert_eq!(native_agent_budget(&limited_settings).max_scene_operations, Some(7));
    request.budget = Some(budget);
    let response = gateway.execute(request);
    assert!(response.ok, "{:?}", response);
    assert!(response.data.get("truncated").is_none());
    let data = response.data;
    drop(gateway);
    assert!(verify_postconditions("game.batch", &params, &data, &scene).is_empty());
    assert_eq!(scene.all_live_ids().len(), 38);
}

#[test]
fn modeling_tools_keep_typed_schemas_and_mode_boundaries() {
    let catalog = CommandCatalog::builtin();
    for language in [Language::English, Language::Spanish] {
        let pack = AgentToolExecutor::build_tool_pack(
            &catalog, language, Some(ProjectType::Game), AgentMode::Active,
            "Crea un modelo 3D detallado con assets y materiales",
        );
        assert!(pack.dropped_tools.is_empty());
        for action in ["generate", "select", "export"] {
            let name = format!("mesh_{action}");
            let tool = pack.tools.iter().find(|t| t.function.name == name).unwrap();
            assert_eq!(pack.routes[&name].command_name.as_deref(), Some("game.mesh"));
            assert_eq!(tool.function.parameters,
                raf_core::scene::editable::procedural::schemas::modeling_tool_schema(action));
            let args = translate_arguments(&name, "game.mesh", serde_json::json!({})).unwrap();
            assert_eq!(args["action"], action);
            assert!(!tool.function.description.as_deref().unwrap_or_default().starts_with("commands."));
        }
        assert!(pack.routes.contains_key("external_studio_generate_model"));
    }
    let inspect = AgentToolExecutor::build_tool_pack(
        &catalog, Language::English, Some(ProjectType::Game), AgentMode::Inspect, "model 3d",
    );
    assert!(inspect.routes.contains_key("mesh_select"));
    for name in ["mesh_generate", "mesh_export", "external_studio_generate_model"] {
        assert!(!inspect.routes.contains_key(name));
    }
}

#[test]
fn mesh_edit_is_a_game_authoring_tool_routed_to_game_mesh() {
    let catalog = CommandCatalog::builtin();
    let mesh_command = catalog.find("game.mesh").expect("game.mesh catalog entry");
    assert_eq!(mesh_command.name, "game.mesh");
    assert_eq!(mesh_command.description_key, "commands.game_mesh.desc");
    assert!(mesh_command
        .aliases
        .iter()
        .any(|alias| alias == "mesh.edit"));
    for prompt in ["Create a detailed store shelf", "Crea un nivel de juego"] {
        let pack = AgentToolExecutor::build_tool_pack(
            &catalog,
            Language::English,
            Some(ProjectType::Game),
            AgentMode::Active,
            prompt,
        );
        let tool = pack
            .tools
            .iter()
            .find(|tool| tool.function.name == "mesh_edit")
            .unwrap_or_else(|| panic!("missing mesh_edit for prompt '{prompt}'"));
        assert_eq!(
            pack.routes["mesh_edit"].command_name.as_deref(),
            Some("game.mesh")
        );
        assert_eq!(pack.routes["mesh_edit"].kind, AgentToolKind::Mutation);
        assert!(tool.function.parameters["properties"]["selector"].is_object());
        assert_eq!(
            tool.function.parameters["properties"]["action"]["enum"],
            serde_json::json!([
                "inspect",
                "enter",
                "set",
                "move",
                "scale",
                "extrude",
                "inset",
                "subdivide",
                "delete",
                "revert",
                "apply"
            ])
        );
        assert_eq!(
            tool.function.parameters["required"],
            serde_json::json!(["action"])
        );
    }
    let inspect = AgentToolExecutor::build_tool_pack(
        &catalog,
        Language::English,
        Some(ProjectType::Game),
        AgentMode::Inspect,
        "Create a detailed store shelf",
    );
    assert!(!inspect.routes.contains_key("mesh_edit"));

    let arguments = translate_arguments(
        "mesh_edit",
        "game.mesh",
        serde_json::json!({"target": "Cube"}),
    )
    .unwrap();
    assert_eq!(arguments["action"], "inspect");
}

#[test]
fn structured_command_data_is_preserved_without_silent_truncation() {
    let data = serde_json::json!({
        "has_editable_mesh": true,
        "editable_mesh": {
            "revision": 2,
            "vertex_count": 3,
            "face_count": 1,
            "bounds_min": [0.0, 0.0, 0.0],
            "bounds_max": [1.0, 1.0, 0.0],
            "positions": [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            "indices": [0, 1, 2]
        }
    });
    let preserved = compact_command_data(data.clone());
    assert_eq!(preserved, data);

    let entity_data = serde_json::json!({
        "ok": true,
        "entity": {
            "id": 1,
            "name": "Cube",
            "has_editable_mesh": false,
            "editable_mesh": {"revision": 1},
            "extra_component": {"surface": "kept"}
        }
    });
    let entity = compact_command_data(entity_data.clone());
    assert_eq!(entity, entity_data);
}

#[test]
fn batch_result_keeps_effective_scene_values_and_full_mesh_data() {
    let data = serde_json::json!({
        "ok": true,
        "entity_count": 1,
        "operations": [{
            "name": "game.add",
            "ok": true,
            "changed": true,
            "summary": "Created Shelf",
            "entity": {
                "id": 4,
                "name": "Shelf",
                "primitive": "Cube",
                "position": [1, 2, 3],
                "scale": [2, 1, 1],
                "color_rgba": [20, 30, 40, 255],
                "mesh": {
                    "vertex_count": 24,
                    "index_count": 36,
                    "bounds_min": [-1, -1, -1]
                }
            }
        }]
    });
    let preserved = compact_command_data(data.clone());
    assert_eq!(preserved, data);
    assert_eq!(
        preserved["operations"][0]["entity"]["position"],
        serde_json::json!([1, 2, 3])
    );
    assert_eq!(
        preserved["operations"][0]["entity"]["color_rgba"],
        serde_json::json!([20, 30, 40, 255])
    );
    assert_eq!(
        preserved["operations"][0]["entity"]["mesh"]["bounds_min"],
        serde_json::json!([-1, -1, -1])
    );
}

#[test]
fn capability_mount_table_matches_the_in_editor_executor_routes() {
    let catalog = CommandCatalog::builtin();
    let allowed_native = [
        "project_summary",
        "assets_catalog",
        "assets_recommend",
        "asset_inspect",
        "project_health",
        "scene_outline",
        "scene_digest",
        "scene_query",
        "scene_inspect",
        "scene_spatial_map",
        "scene_check_overlaps",
        "scene_design_audit",
        "scene_navigation_audit",
        "scene_diff",
        "scene_verify",
        "scene_visual_review",
        "scripts_catalog",
        "selection_get",
        "viewport_capture",
        "asset_generate_image",
        "asset_generate_local_png",
        "external_studio_generate",
        "external_studio_install",
        "external_studio_import_source",
        "particles_generate",
        "performance_stats",
        "performance_benchmark_start",
        "performance_benchmark_status",
        "performance_benchmark_stop",
        "performance_benchmark_cancel",
        "performance_benchmark_list",
        "performance_benchmark_compare",
        "project_settings_set",
    ];
    let allowed_special = [
        "project.settings.set",
        "assets.delete",
        "assets.refresh",
        "session.create",
        "session.rename",
        "session.duplicate",
        "session.mount_ui",
        "runtime.capture",
        "runtime.state",
        "runtime.probe",
        "runtime.play",
        "runtime.resume",
        "runtime.pause",
        "runtime.step",
        "runtime.stop",
        "help",
        "commands",
        "describe",
    ];
    for command in catalog.commands.iter().filter(|command| {
        command.domain == "game" || command.domain == "shared"
    }) {
        let name = command.name.as_str();
        match raf_core::capabilities::agent_mount(name) {
            raf_core::capabilities::AgentMount::Gateway => {
                let routed = crate::commands::game::supports(name)
                    || crate::commands::ui::supports(name)
                    || super::scripting::supports(name)
                    || name.starts_with("terrain.")
                    || name.starts_with("lighting.")
                    || name.starts_with("electronics.")
                    || name.starts_with("pcb.")
                    || matches!(name, "undo" | "redo");
                assert!(routed, "Gateway-mounted catalog command has no executor branch: {name}");
            }
            raf_core::capabilities::AgentMount::NativeTool(tool) => {
                assert!(
                    allowed_native.contains(&tool),
                    "unknown native tool mapping {tool} for {name}"
                );
            }
            raf_core::capabilities::AgentMount::Special => {
                assert!(allowed_special.contains(&name), "unknown special capability: {name}");
            }
            raf_core::capabilities::AgentMount::Unavailable(reason) => {
                assert!(!reason.is_empty(), "unavailable command {name} needs a reason");
            }
        }
    }
    assert!(catalog.find("ui.node.add").is_none(), "dead UI catalog entries were removed");
    assert!(catalog.find("ui.document.describe").is_none());
}

#[test]
fn capabilities_search_describe_and_call_are_honest_about_mounts() {
    let root = std::env::temp_dir().join(format!(
        "raf-capability-demo-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let project = raf_core::project::Project::create(
        "CapabilityDemo",
        raf_core::project::ProjectType::Game,
        &root,
    )
    .unwrap();
    let catalog = CommandCatalog::builtin();
    let pack = AgentToolExecutor::build_tool_pack(
        &catalog,
        Language::English,
        Some(ProjectType::Game),
        AgentMode::Active,
        "trigger volume capabilities",
    );
    assert!(pack.routes.contains_key("capabilities_describe"));
    let mut scene = SceneGraph::new();
    let zone = scene.add_root_with_primitive("Zone", raf_core::scene::Primitive::Cube);
    let _ = zone;
    let mut selection = SceneSelectionState::default();
    let mut viewport = HeadlessGameViewportPort::default();
    let mut asset_tools = crate::agent_asset_tools::AgentAssetTools::default();
    let mut runtime_captures = super::AgentRuntimeCaptures::default();
    let studio = raf_core::ai::ExternalAssetStudio::default();
    let mut ledger = TransactionLedger::default();
    let mut editor_actions = Vec::new();
    let mut canvas_changed = false;
    let agent_project = AgentProjectContext {
        root: project.path.clone(),
        project_type: raf_core::project::ProjectType::Game,
    };
    let engine_settings = EngineSettings::default();
    let mut executor = AgentToolExecutor {
        asset_tools: &mut asset_tools,
        runtime_captures: &mut runtime_captures,
        runtime_document: None,
        asset_studio: &studio,
        image_provider: None,
        image_model: String::new(),
        vision_reviewer: None,
        scene: &mut scene,
        selection: &mut selection,
        viewport: &mut viewport,
        graphics: None,
        electronics: None,
        project: Some(agent_project),
        project_info: Some(&project),
        engine_settings: &engine_settings,
        project_assets: &[],
        active_session: "test",
        catalog_pending: false,
        catalog_error: None,
        catalog: &catalog,
        language: Language::English,
        routes: pack.routes,
        ledger: &mut ledger,
        editor_actions: &mut editor_actions,
        canvas_changed: &mut canvas_changed,
    };

    let search = executor
        .execute(
            "search-1",
            "capabilities_search",
            serde_json::json!({"query": "trigger volume schema"}),
            ToolExecutionMode::Apply,
        )
        .expect("search result");
    assert!(search.ok, "{}", search.summary);
    let trigger = search.data["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["command"] == "game.trigger")
        .expect("game.trigger must be discoverable by natural-language keywords");
    assert_eq!(trigger["mounted_in_agent"], true);
    assert_eq!(trigger["execution"], "capabilities_call");
    assert_eq!(trigger["irreversible"], false);
    assert!(trigger["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .any(|param| param["name"] == "target"));

    let page = executor
        .execute(
            "search-2",
            "capabilities_search",
            serde_json::json!({"limit": 10}),
            ToolExecutionMode::Apply,
        )
        .expect("paged search");
    assert_eq!(page.data["returned"], 10);
    assert_eq!(page.data["next_cursor"], 10);
    assert!(page.data["total"].as_u64().unwrap() > 10);

    let unavailable = executor
        .execute(
            "search-3",
            "capabilities_search",
            serde_json::json!({"query": "session list"}),
            ToolExecutionMode::Apply,
        )
        .expect("unavailable search");
    let session_list = unavailable.data["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["command"] == "session.list")
        .expect("session.list listed");
    assert_eq!(session_list["execution"], "unavailable");
    assert!(session_list["unavailable_reason"].is_string());

    let described = executor
        .execute(
            "describe-1",
            "capabilities_describe",
            serde_json::json!({"name": "game.trigger"}),
            ToolExecutionMode::Apply,
        )
        .expect("describe result");
    assert!(described.ok, "{}", described.summary);
    assert_eq!(described.data["execution"], "capabilities_call");
    assert!(described.data["parameter_schema"]["properties"]["action"].is_object());
    assert!(described.data["parameter_schema"]["properties"]["target"].is_object());

    let assets = executor
        .execute(
            "call-assets",
            "capabilities_call",
            serde_json::json!({"name": "assets.catalog", "params": {}}),
            ToolExecutionMode::Apply,
        )
        .expect("native observation capability");
    assert!(assets.ok, "assets.catalog must not report a not-mounted error: {}", assets.summary);
    assert!(!assets.summary.contains("is not mounted"), "{}", assets.summary);

    let help = executor
        .execute(
            "call-help",
            "capabilities_call",
            serde_json::json!({"name": "help", "params": {"query": "trigger"}}),
            ToolExecutionMode::Apply,
        )
        .expect("help capability");
    assert!(help.ok);
    assert!(help.data["items"].as_array().is_some());

    let blocked = executor
        .execute(
            "call-session",
            "capabilities_call",
            serde_json::json!({"name": "session.list", "params": {}}),
            ToolExecutionMode::Apply,
        )
        .expect("unavailable capability result");
    assert!(!blocked.ok);
    assert_eq!(blocked.data["error"]["code"], "capability_unavailable");

    let trigger_without_target = executor
        .execute(
            "call-trigger",
            "capabilities_call",
            serde_json::json!({"name": "game.trigger", "params": {"action": "attach"}}),
            ToolExecutionMode::Apply,
        )
        .expect("trigger result");
    assert!(!trigger_without_target.ok);
    assert!(
        trigger_without_target.summary.contains("Available targets")
            || trigger_without_target.summary.contains("nothing is selected"),
        "unexpected trigger error: {}",
        trigger_without_target.summary
    );
    assert!(!trigger_without_target.summary.contains("Trigger target 'selected' not found"));

    let _ = std::fs::remove_dir_all(root);
}
