use super::*;

pub(super) fn apply_lighting_bake_command(
    runtime: &mut NativeEditorRuntime,
    scene: &SceneGraph,
    project: Option<&Project>,
    command: &crate::commands::ParsedCommand,
) -> CommandOutput {
    let Some(project) = project else {
        runtime
            .lighting_bake_mut()
            .set_error("Lighting bake requires an open project.");
        return CommandOutput::error(
            "lighting.bake",
            "Lighting bake requires an open project with an assets directory.",
        );
    };
    let dry_run = command
        .arg("dry_run")
        .is_some_and(|value| matches!(value, "true" | "1" | "yes" | "on"));
    if dry_run {
        let output =
            crate::commands::lighting_bake::execute(command, Some(project.path.as_path()), scene);
        if output.level == CommandLevel::Error {
            if let Some(message) = output.lines.first() {
                runtime.lighting_bake_mut().set_error(message.clone());
            }
        }
        return output;
    }
    let request = match crate::commands::lighting_bake::request_from_command(
        command,
        Some(project.path.as_path()),
    ) {
        Ok(request) => request,
        Err(error) => {
            runtime.lighting_bake_mut().set_error(error.clone());
            return CommandOutput::error("lighting.bake", error);
        }
    };
    if request.bakeset_path.is_file() && !request.overwrite {
        let error = format!(
            "Bakeset '{}' already exists; pass overwrite=true to replace it.",
            request.reference
        );
        runtime.lighting_bake_mut().set_error(error.clone());
        return CommandOutput::error("lighting.bake", error);
    }
    if runtime.lighting_bake().is_running() {
        return CommandOutput::error("lighting.bake", "A lighting bake is already running.");
    }
    if let Err(error) = runtime
        .lighting_bake_mut()
        .start(request.clone(), scene.clone())
    {
        runtime.lighting_bake_mut().set_error(error.clone());
        return CommandOutput::error("lighting.bake", error);
    }
    runtime
        .lighting_bake_mut()
        .set_reference(request.reference.clone());
    runtime
        .lighting_bake_mut()
        .set_scene(request.config.scene_name.clone());
    runtime.request_ui_frame();
    CommandOutput::info(
        "lighting.bake",
        vec![format!(
            "Baking '{}' on a worker; progress is available in the Lighting Bake panel.",
            request.reference
        )],
        serde_json::json!({
            "ok": true,
            "job": "lighting.bake",
            "started": true,
            "path": request.reference,
            "request": request.config_json(),
        }),
    )
}
