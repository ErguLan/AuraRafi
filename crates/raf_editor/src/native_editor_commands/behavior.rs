use super::*;

pub(super) fn apply_behavior_command(
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    command: &crate::commands::ParsedCommand,
) -> CommandOutput {
    let before = scene.clone();
    let assets = project.map(|p| p.path.join("assets"));
    let mut context = crate::commands::script::ScriptCommandContext {
        scene,
        assets_root: assets.as_deref(),
        editor_view: None,
    };
    let output = crate::commands::behavior::execute(command, &mut context, false);
    if output.changed {
        if command.name == "lighting.set" && runtime.environment_gesture_active() {
            runtime.record_environment_scene_change(before, scene);
        } else {
            runtime.record_scene_change(before, scene);
        }
        runtime.request_canvas_frame();
    }
    output
}

/// Tab Mode is a focused editor: scene mutation and selection commands from
/// other workbench panels must not compete with the active mesh session.
pub(super) fn mesh_locks_out_command(command: &str) -> bool {
    [
        "hierarchy.",
        "scene.",
        "assets.",
        "inspector.",
        "animations.",
        "viewport.create-primitive",
    ]
    .iter()
    .any(|prefix| command.starts_with(prefix))
}
