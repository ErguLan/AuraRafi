use super::*;
use crate::commands::game::query::parsed_command_from_params;
use crate::commands::game::{bind_project_root, execute, HeadlessGameViewportPort};

#[test]
fn modeling_recipe_commands_round_trip_and_reject_invalid_replacement() {
    let _root = bind_project_root(None);
    let mut scene = SceneGraph::new();
    let mut selection = SceneSelectionState::default();
    let mut viewport = HeadlessGameViewportPort::default();
    let mut ctx = GameCommandContext {
        scene: &mut scene,
        selection: &mut selection,
        viewport: &mut viewport,
    };
    let output = execute(
        "game.mesh",
        &parsed_command_from_params(
            "game.mesh",
            json!({"action":"generate","name":"Bottle","recipe":{"type":"revolve","profile":[[0.3,0.0],[0.3,1.0],[0.12,1.3]],"segments":16}}),
        ),
        &mut ctx,
    );
    assert!(output.changed, "{:?}", output.lines);
    let id = ctx.selection.selected_node.unwrap();
    let mesh = ctx.scene.get(id).unwrap().editable_mesh.as_ref().unwrap();
    assert!(!mesh.uvs.is_empty());
    assert!(mesh.face_groups.contains_key("side"));
    let fingerprint = ctx.scene.render_fingerprint();
    let invalid = execute(
        "game.mesh",
        &parsed_command_from_params(
            "game.mesh",
            json!({"action":"generate","target":"Bottle","recipe":{"type":"rounded_box","size":[1,1,1],"radius":3}}),
        ),
        &mut ctx,
    );
    assert_eq!(invalid.level, crate::commands::output::CommandLevel::Error);
    assert_eq!(fingerprint, ctx.scene.render_fingerprint());
    let selected = execute(
        "game.mesh",
        &parsed_command_from_params(
            "game.mesh",
            json!({"action":"select","target":"Bottle","selector":{"group":"end_cap"}}),
        ),
        &mut ctx,
    );
    assert!(!selected.json["faces"].as_array().unwrap().is_empty());
    assert_eq!(fingerprint, ctx.scene.render_fingerprint());
}

#[test]
fn modeling_export_preview_writes_nothing_and_apply_never_overwrites() {
    let root = std::env::temp_dir().join(format!("raf-mesh-export-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join("assets")).unwrap();
    let _guard = bind_project_root(Some(root.clone()));
    let mut scene = SceneGraph::new();
    let mut selection = SceneSelectionState::default();
    let mut viewport = HeadlessGameViewportPort::default();
    let mut ctx = GameCommandContext {
        scene: &mut scene,
        selection: &mut selection,
        viewport: &mut viewport,
    };
    let output = execute(
        "game.mesh",
        &parsed_command_from_params(
            "game.mesh",
            json!({"action":"generate","name":"Handle","recipe":{"type":"rounded_box","size":[1,2,1],"radius":0.1}}),
        ),
        &mut ctx,
    );
    assert!(output.changed, "{:?}", output.lines);
    let command = parsed_command_from_params(
        "game.mesh",
        json!({"action":"export","target":"Handle","path":"generated/handle.glb","dry_run":true}),
    );
    let preview = execute("game.mesh", &command, &mut ctx);
    assert_ne!(
        preview.level,
        crate::commands::output::CommandLevel::Error,
        "{:?}",
        preview.lines
    );
    assert!(!root.join("assets/generated/handle.glb").exists());
    let apply = parsed_command_from_params(
        "game.mesh",
        json!({"action":"export","target":"Handle","path":"generated/handle.glb"}),
    );
    let result = execute("game.mesh", &apply, &mut ctx);
    assert_ne!(
        result.level,
        crate::commands::output::CommandLevel::Error,
        "{:?}",
        result.lines
    );
    assert!(raf_assets::load_static_model(&root.join("assets/generated/handle.glb")).is_ok());
    assert_eq!(
        execute("game.mesh", &apply, &mut ctx).level,
        crate::commands::output::CommandLevel::Error
    );
    std::fs::remove_dir_all(root).unwrap();
}
