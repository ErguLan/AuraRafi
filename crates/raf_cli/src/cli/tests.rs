//! Unit tests for the `raf` CLI.

use crate::cli::args::{build_command_request, parse_options, parse_params};
use crate::cli::commands::engine::HeadlessEngine;
use crate::cli::mcp::{
    handle_mcp_message, mcp_image_content, mcp_tool_command, mcp_tools, queue_mcp_notification,
    read_plan_resource, strip_mcp_controls, take_mcp_notifications,
};
use chrono::Utc;
use raf_core::project::{Project, ProjectType};
use raf_core::{CommandEndpoint, CommandSource, EngineCommandRequest};
use serde_json::json;
use std::fs;
use std::sync::Mutex;

static MCP_MODE_TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn parser_keeps_json_and_boolean_options() {
    let options = parse_options(&[
        "command".to_string(),
        "project.info".to_string(),
        "--params".to_string(),
        "{}".to_string(),
        "--dry-run".to_string(),
    ]);
    assert_eq!(options.positionals, vec!["command", "project.info"]);
    assert_eq!(options.value("params"), Some("{}"));
    assert!(options.has("dry-run"));
}

#[test]
fn params_can_be_read_from_at_file_and_params_file() {
    let path = std::env::temp_dir().join(format!(
        "raf-cli-params-{}.json",
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    fs::write(&path, r#"{"name":"Demo","confirm":true}"#).unwrap();
    let at_file = parse_options(&[
        "command".to_string(),
        "project.info".to_string(),
        "--params".to_string(),
        format!("@{}", path.display()),
    ]);
    let params = parse_params(&at_file).unwrap();
    assert_eq!(params["name"], "Demo");
    assert_eq!(params["confirm"], true);
    let explicit = parse_options(&[
        "command".to_string(),
        "project.info".to_string(),
        "--params-file".to_string(),
        path.display().to_string(),
    ]);
    let params = parse_params(&explicit).unwrap();
    assert_eq!(params["name"], "Demo");
    let both = parse_options(&[
        "command".to_string(),
        "project.info".to_string(),
        "--params".to_string(),
        "{}".to_string(),
        "--params-file".to_string(),
        path.display().to_string(),
    ]);
    assert!(parse_params(&both).is_err());
    let _ = fs::remove_file(path);
}

#[test]
fn attached_command_builder_targets_the_command_after_attach_mode() {
    let options = parse_options(&[
        "attach".to_string(),
        "command".to_string(),
        "game.add".to_string(),
        "--confirm".to_string(),
    ]);
    let request = build_command_request(&options).unwrap();
    assert_eq!(request.name, "game.add");
    assert!(request.confirm);
    assert_eq!(request.source, CommandSource::Cli);
}

#[test]
fn headless_project_lifecycle_is_ui_independent() {
    let root = std::env::temp_dir().join(format!(
        "raf-cli-test-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    fs::create_dir_all(&root).unwrap();
    let mut engine = HeadlessEngine::new(None).unwrap();
    let mut create = EngineCommandRequest::new(
        "project.create",
        json!({"name":"Demo","parent":root,"type":"game"}),
        CommandSource::Cli,
    );
    create.confirm = true;
    let response = engine.execute(create);
    assert!(response.ok, "{}", response.lines.join(" "));
    assert!(engine.project.is_some());
    let brief = engine.resource("raf://brief").unwrap();
    assert_eq!(brief["found"], false);
    let plans = engine.resource("raf://plans").unwrap();
    assert_eq!(plans["count"], 0);
    let info = engine.execute(EngineCommandRequest::new(
        "project.info",
        json!({}),
        CommandSource::Cli,
    ));
    assert!(info.ok);
    let sessions = engine.execute(EngineCommandRequest::new(
        "session.list",
        json!({}),
        CommandSource::Cli,
    ));
    assert!(sessions.ok);
    let use_session = engine.execute(EngineCommandRequest::new(
        "session.use",
        json!({"name": "Main"}),
        CommandSource::Cli,
    ));
    assert!(use_session.ok, "{}", use_session.lines.join(" "));
    let close = engine.execute(EngineCommandRequest::new(
        "project.close",
        json!({}),
        CommandSource::Cli,
    ));
    assert!(close.ok);
    assert!(engine.project.is_none());
    let after_close = engine.execute(EngineCommandRequest::new(
        "project.info",
        json!({}),
        CommandSource::Cli,
    ));
    assert!(!after_close.ok);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn project_create_dry_run_does_not_touch_disk() {
    let root = std::env::temp_dir().join(format!(
        "raf-cli-dry-run-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    fs::create_dir_all(&root).unwrap();
    let mut engine = HeadlessEngine::new(None).unwrap();
    let mut request = EngineCommandRequest::new(
        "project.create",
        json!({"name":"PreviewOnly","parent":root,"type":"game"}),
        CommandSource::Cli,
    );
    request.dry_run = true;
    let response = engine.execute(request);
    assert!(response.ok);
    assert!(!root.join("PreviewOnly").exists());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn mcp_modes_gate_mutations_until_active() {
    let _guard = MCP_MODE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut engine = HeadlessEngine::new(None).unwrap();
    let set = handle_mcp_message(
        &mut engine,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "raf_set_mode",
                "arguments": {"mode": "inspect"}
            }
        }),
    )
    .unwrap();
    assert_eq!(set["result"]["structuredContent"]["mode"], "inspect");
    let blocked = handle_mcp_message(
        &mut engine,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "raf_scene_program",
                "arguments": {"operations": []}
            }
        }),
    )
    .unwrap();
    assert!(blocked["error"]["message"]
        .as_str()
        .unwrap()
        .contains("inspect"));
    let active = handle_mcp_message(
        &mut engine,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "raf_set_mode",
                "arguments": {"mode": "active"}
            }
        }),
    )
    .unwrap();
    assert_eq!(active["result"]["structuredContent"]["mode"], "active");
}

#[test]
fn mcp_plan_resource_reads_project_plan_json() {
    let root = std::env::temp_dir().join(format!(
        "raf-mcp-plan-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    let directory = root.join(".aura_rafi/world/plans");
    fs::create_dir_all(&directory).unwrap();
    fs::write(
        directory.join("plan_demo.json"),
        br#"{"id":"plan_demo","status":"planned","groups":[],"entities":[]}"#,
    )
    .unwrap();
    let value = read_plan_resource(&root, "plan_demo").unwrap();
    assert_eq!(value["id"], "plan_demo");
    assert_eq!(value["plan"]["status"], "planned");
    assert!(read_plan_resource(&root, "../escape").is_err());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn mcp_notifications_are_bounded_and_drained() {
    let _ = take_mcp_notifications();
    queue_mcp_notification(json!({"jsonrpc":"2.0","method":"notifications/resourcesUpdated"}));
    let notifications = take_mcp_notifications();
    assert_eq!(notifications.len(), 1);
    assert!(take_mcp_notifications().is_empty());
}

#[test]
fn mcp_image_content_is_bounded_and_project_confined() {
    let root = std::env::temp_dir().join(format!(
        "raf-mcp-image-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    let artifacts = root.join(".aura_rafi/agent_artifacts");
    fs::create_dir_all(&artifacts).unwrap();
    fs::write(
        artifacts.join("front.png"),
        [
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, b'I', b'D', b'A', b'T', 0x78,
            0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99,
            0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
        ],
    )
    .unwrap();
    assert!(mcp_image_content(&root, ".aura_rafi/agent_artifacts/front.png").is_some());
    assert!(mcp_image_content(&root, ".aura_rafi/agent_artifacts/../../escape.png").is_none());
    assert!(mcp_image_content(&root, "project.ron").is_none());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn mcp_initialize_and_tool_catalog_are_json_rpc() {
    let mut engine = HeadlessEngine::new(None).unwrap();
    let initialize = handle_mcp_message(
        &mut engine,
        &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
    )
    .unwrap();
    assert_eq!(initialize["result"]["serverInfo"]["name"], "raf");
    let tools = handle_mcp_message(
        &mut engine,
        &json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
    )
    .unwrap();
    assert!(tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["name"] == "raf_status"));
    assert!(tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["name"] == "raf_context"));
    assert!(tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["name"] == "raf_capabilities"));
    let tools = tools["result"]["tools"].as_array().unwrap();
    for name in [
        "raf_set_mode",
        "raf_scene_query",
        "raf_scene_digest",
        "raf_scene_spatial_map",
        "raf_scene_navigation_audit",
        "raf_scene_inspect",
        "raf_asset_inspect",
        "raf_project_close",
        "raf_session_use",
        "raf_project_save",
    ] {
        assert!(
            tools.iter().any(|tool| tool["name"] == name),
            "missing headless MCP tool {name}"
        );
    }
    for name in [
        "raf_scene_reconcile",
        "raf_mesh_generate",
        "raf_mesh_export",
        "raf_mesh_select",
        "raf_model_generate_external",
        "raf_viewport_capture",
        "raf_scene_top_down_map",
        "raf_task_list",
        "raf_script_write",
        "raf_scene_program",
        "raf_scene_commit",
        "raf_world_brief",
        "raf_scene_visual_diff",
        "raf_undo",
    ] {
        assert!(
            !tools.iter().any(|tool| tool["name"] == name),
            "headless MCP must not advertise {name}"
        );
    }
    let digest = tools
        .iter()
        .find(|tool| tool["name"] == "raf_scene_digest")
        .unwrap();
    assert_eq!(digest["annotations"]["readOnlyHint"], true);
    assert!(digest["outputSchema"]["properties"]["ok"].is_object());
    assert_eq!(
        mcp_tool_command("raf_scene_top_down_map"),
        Some("viewport.capture")
    );
    assert_eq!(mcp_tool_command("raf_scene_cancel"), Some("game.cancel"));
    assert_eq!(mcp_tool_command("raf_scene_patch"), Some("game.plan"));
    let attached = mcp_tools(true);
    assert_eq!(
        mcp_tool_command("raf_model_generate_external"),
        Some("asset.studio_generate")
    );
    let external = attached
        .iter()
        .find(|item| item["name"] == "raf_model_generate_external")
        .unwrap();
    assert_eq!(external["annotations"]["readOnlyHint"], false);
    assert_eq!(external["annotations"]["openWorldHint"], true);
    for (tool, action) in [
        ("raf_mesh_generate", "generate"),
        ("raf_mesh_select", "select"),
        ("raf_mesh_export", "export"),
    ] {
        assert_eq!(mcp_tool_command(tool), Some("game.mesh"));
        let schema = attached.iter().find(|item| item["name"] == tool).unwrap();
        assert_eq!(schema["annotations"]["readOnlyHint"], action == "select");
        let shared = raf_core::scene::editable::procedural::schemas::modeling_tool_schema(action);
        for (key, value) in shared["properties"].as_object().unwrap() {
            assert_eq!(&schema["inputSchema"]["properties"][key], value);
        }
    }
    assert!(attached
        .iter()
        .any(|tool| tool["name"] == "raf_scene_cancel"));
    assert!(attached
        .iter()
        .any(|tool| tool["name"] == "raf_scene_patch"));
    let top_down = attached
        .iter()
        .find(|tool| tool["name"] == "raf_scene_top_down_map")
        .unwrap();
    assert_eq!(top_down["annotations"]["readOnlyHint"], true);
    assert_eq!(
        top_down["inputSchema"]["properties"]["overlays"]["type"],
        "array"
    );
    let commit = attached
        .iter()
        .find(|tool| tool["name"] == "raf_scene_commit")
        .unwrap();
    assert_eq!(commit["annotations"]["destructiveHint"], true);
    assert_eq!(commit["annotations"]["idempotentHint"], true);
    let reconcile = attached
        .iter()
        .find(|tool| tool["name"] == "raf_scene_reconcile")
        .unwrap();
    assert_eq!(reconcile["inputSchema"]["additionalProperties"], false);
    assert_eq!(
        reconcile["inputSchema"]["properties"]["confirm"]["type"],
        "boolean"
    );
    assert_eq!(
        reconcile["inputSchema"]["properties"]["groups"]["items"]["required"],
        json!(["name", "stable_key"])
    );
    let stripped = strip_mcp_controls(&json!({
        "confirm": true,
        "dry_run": false,
        "name": "Shelf",
        "stable_key": "store.shelf"
    }));
    assert_eq!(stripped, json!({"name":"Shelf","stable_key":"store.shelf"}));
}

#[test]
fn headless_context_is_compact_and_does_not_scan_internal_metadata() {
    let root = std::env::temp_dir().join(format!(
        "raf-cli-context-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    fs::create_dir_all(&root).unwrap();
    let project = Project::create("ContextDemo", ProjectType::Game, &root).unwrap();
    let mut engine = HeadlessEngine::new(Some(&project.path)).unwrap();
    let response = engine.execute(EngineCommandRequest::new(
        "engine.context",
        json!({}),
        CommandSource::Cli,
    ));
    assert!(response.ok, "{}", response.lines.join(" "));
    assert_eq!(response.data["project"]["name"], "ContextDemo");
    assert!(response.data["scene"]["outline"].is_array());
    assert_eq!(
        response.data["workspace"]["internal_metadata_skipped"],
        true
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn headless_electronics_templates_are_persisted_gated_and_replay_safely() {
    let root = std::env::temp_dir().join(format!(
        "raf-cli-electronics-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    fs::create_dir_all(&root).unwrap();
    let project = Project::create("ElectronicsDemo", ProjectType::Electronics, &root).unwrap();
    let registry = raf_core::session::ProjectSessionRegistry::load_or_legacy(
        &project.path,
        ProjectType::Electronics,
    );
    let session = registry.active().expect("active electronics session");
    let schematic_path = session.path(&project.path, &session.schematic_file);
    let pcb_path = session.path(&project.path, &session.pcb_file);

    let mut engine = HeadlessEngine::new(Some(&project.path)).unwrap();
    let mut preview = EngineCommandRequest::new(
        "electronics.generate_circuit",
        json!({"kind": "led", "voltage": 9, "resistance": "330"}),
        CommandSource::Cli,
    );
    preview.dry_run = true;
    let preview_response = engine.execute(preview);
    assert!(preview_response.ok, "{:?}", preview_response.lines);
    assert!(!preview_response.changed);
    assert_eq!(preview_response.data["preview"], true);
    assert_eq!(preview_response.data["would_change"], true);
    assert_eq!(preview_response.revision, 0);
    assert!(
        !schematic_path.exists(),
        "preview must not write the document"
    );

    let mut rejected = EngineCommandRequest::new(
        "electronics.generate_circuit",
        json!({"kind": "led"}),
        CommandSource::Cli,
    );
    rejected.confirm = false;
    let rejected_response = engine.execute(rejected);
    assert!(!rejected_response.ok);
    assert_eq!(
        rejected_response.data["error"]["code"],
        "confirmation_required"
    );
    assert!(!schematic_path.exists());

    let mut bad_kind = EngineCommandRequest::new(
        "electronics.generate_circuit",
        json!({"kind": "motor"}),
        CommandSource::Cli,
    );
    bad_kind.confirm = true;
    let bad_kind_response = engine.execute(bad_kind);
    assert!(!bad_kind_response.ok);
    assert_eq!(bad_kind_response.data["error"]["code"], "unsupported_kind");
    assert!(!schematic_path.exists());

    let mut apply = EngineCommandRequest::new(
        "electronics.generate_circuit",
        json!({
            "kind": "voltage_divider",
            "voltage": 9,
            "resistance": "10k",
            "resistance_2": "10k"
        }),
        CommandSource::Cli,
    );
    apply.confirm = true;
    apply.idempotency_key = Some("divider-1".to_string());
    let applied = engine.execute(apply.clone());
    assert!(applied.ok, "{:?}", applied.lines);
    assert!(applied.changed);
    assert_eq!(applied.revision, 1);
    assert!(schematic_path.is_file());
    assert_eq!(applied.data["kind"], "voltage_divider");
    assert_eq!(applied.data["components_created"], 4);
    assert_eq!(applied.data["wires_created"], 4);
    assert_eq!(applied.data["nets"], 3);
    assert_eq!(applied.data["drc"]["passed"], true);
    assert_eq!(applied.data["simulation"]["converged"], true);
    let output = applied.data["simulation"]["output_voltage"]
        .as_f64()
        .expect("divider output voltage");
    assert!((output - 4.5).abs() < 0.05, "unexpected output {output}");

    let replay = engine.execute(apply);
    assert!(replay.ok);
    assert_eq!(replay.data["replayed"], true);
    assert_eq!(replay.revision, 1);

    let mut stale = EngineCommandRequest::new("pcb.sync", json!({}), CommandSource::Cli);
    stale.confirm = true;
    stale.expected_revision = Some(0);
    let stale_response = engine.execute(stale);
    assert!(!stale_response.ok);
    assert_eq!(stale_response.data["error"]["code"], "revision_conflict");
    assert_eq!(stale_response.revision, 1);

    let mut sync = EngineCommandRequest::new("pcb.sync", json!({}), CommandSource::Cli);
    sync.confirm = true;
    sync.expected_revision = Some(1);
    let synced = engine.execute(sync);
    assert!(synced.ok, "{:?}", synced.lines);
    assert_eq!(synced.data["added_components"], 4);
    assert_eq!(synced.data["nets"], 3);
    assert_eq!(synced.revision, 2);
    assert!(pcb_path.is_file());

    let pcb = engine.execute(EngineCommandRequest::new(
        "pcb.describe",
        json!({}),
        CommandSource::Cli,
    ));
    assert!(pcb.ok);
    assert_eq!(pcb.data["components"], 4);
    assert!(pcb.data["airwires"].as_u64().unwrap_or_default() > 0);

    let view3d = engine.execute(EngineCommandRequest::new(
        "pcb.view3d.describe",
        json!({}),
        CommandSource::Cli,
    ));
    assert!(view3d.ok, "{:?}", view3d.lines);
    assert!(view3d.data["nodes"].as_u64().unwrap_or_default() > 0);
    assert_eq!(view3d.data["units"], "meters");

    // A fresh engine reloads the persisted documents and can analyze them.
    let mut reloaded = HeadlessEngine::new(Some(&project.path)).unwrap();
    let describe = reloaded.execute(EngineCommandRequest::new(
        "electronics.describe",
        json!({}),
        CommandSource::Cli,
    ));
    assert!(describe.ok, "{:?}", describe.lines);
    assert_eq!(describe.data["components"], 4);
    assert_eq!(describe.data["wires"], 4);
    let drc = reloaded.execute(EngineCommandRequest::new(
        "electronics.drc",
        json!({}),
        CommandSource::Cli,
    ));
    assert!(drc.ok, "{:?}", drc.lines);
    assert_eq!(drc.data["passed"], true);
    let simulation = reloaded.execute(EngineCommandRequest::new(
        "electronics.simulate",
        json!({}),
        CommandSource::Cli,
    ));
    assert!(simulation.ok);
    assert_eq!(simulation.data["converged"], true);
    let netlist = reloaded.execute(EngineCommandRequest::new(
        "electronics.netlist",
        json!({}),
        CommandSource::Cli,
    ));
    assert!(netlist.ok);
    assert!(netlist.data["content"]
        .as_str()
        .is_some_and(|text| text.contains("OUT")));

    let mut add = EngineCommandRequest::new(
        "electronics.add_part",
        json!({"kind": "resistor", "value": "1k", "x": 40, "y": 40}),
        CommandSource::Cli,
    );
    add.confirm = true;
    add.expected_revision = Some(2);
    let added = reloaded.execute(add);
    assert!(added.ok, "{:?}", added.lines);
    assert_eq!(added.revision, 3);
    assert!(added.data["component"]["designator"]
        .as_str()
        .is_some_and(|designator| designator.starts_with('R')));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn mcp_electronics_generate_circuit_reaches_headless_documents() {
    let _guard = MCP_MODE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let root = std::env::temp_dir().join(format!(
        "raf-mcp-electronics-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    fs::create_dir_all(&root).unwrap();
    let project = Project::create("McpElectronics", ProjectType::Electronics, &root).unwrap();
    let mut engine = HeadlessEngine::new(Some(&project.path)).unwrap();
    let set_mode = handle_mcp_message(
        &mut engine,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": "raf_set_mode", "arguments": {"mode": "active"}}
        }),
    )
    .unwrap();
    assert_eq!(set_mode["result"]["structuredContent"]["mode"], "active");

    let response = handle_mcp_message(
        &mut engine,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "raf_electronics_generate_circuit",
                "arguments": {
                    "kind": "led",
                    "voltage": 5,
                    "resistance": "220",
                    "confirm": true,
                    "idempotency_key": "mcp-led-1"
                }
            }
        }),
    )
    .unwrap();
    assert_eq!(response["result"]["isError"], false, "{response}");
    let structured = &response["result"]["structuredContent"];
    assert_eq!(structured["ok"], true, "{response}");
    assert_eq!(structured["changed"], true, "{response}");
    assert_eq!(structured["data"]["kind"], "led", "{response}");
    assert_eq!(structured["data"]["components_created"], 4, "{response}");
    assert_eq!(structured["data"]["drc"]["passed"], true, "{response}");

    let replay = handle_mcp_message(
        &mut engine,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "raf_electronics_generate_circuit",
                "arguments": {
                    "kind": "led",
                    "voltage": 5,
                    "resistance": "220",
                    "confirm": true,
                    "idempotency_key": "mcp-led-1"
                }
            }
        }),
    )
    .unwrap();
    assert_eq!(
        replay["result"]["structuredContent"]["data"]["replayed"],
        true
    );
    let _ = fs::remove_dir_all(root);
}
