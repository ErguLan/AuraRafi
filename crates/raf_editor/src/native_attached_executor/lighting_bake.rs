use super::*;

pub(super) fn is_lighting_bake_command(name: &str) -> bool {
    name.trim_start_matches('/').to_ascii_lowercase().as_str() == "lighting.bake"
}

/// Routes CLI/MCP lighting bakes to the bounded worker. Dry runs validate the
/// complete request without writing files.
pub(super) fn execute_attached_lighting_bake(
    request: &EngineCommandRequest,
    runtime: &mut NativeEditorRuntime,
    scene: &SceneGraph,
    project: Option<&raf_core::project::Project>,
    revision: u64,
) -> EngineCommandResponse {
    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    let parsed = parsed_attached_command(request, normalized);
    let Some(project) = project else {
        let mut response = EngineCommandResponse::error(
            request.id,
            "lighting.bake",
            "Lighting bake requires an open project with an assets directory.",
        );
        response.revision = revision;
        return response;
    };
    if parsed
        .arg("dry_run")
        .is_some_and(|value| matches!(value, "true" | "1" | "yes" | "on"))
    {
        let output =
            crate::commands::lighting_bake::execute(&parsed, Some(project.path.as_path()), scene);
        let mut response = response_from_output(request.id, output);
        response.revision = revision;
        response.metrics = serde_json::json!({"attached": true, "lighting_bake": true});
        return response;
    }
    let request_bake = match crate::commands::lighting_bake::request_from_command(
        &parsed,
        Some(project.path.as_path()),
    ) {
        Ok(request) => request,
        Err(error) => {
            let mut response = EngineCommandResponse::error(request.id, "lighting.bake", error);
            response.revision = revision;
            return response;
        }
    };
    if request_bake.bakeset_path.is_file() && !request_bake.overwrite {
        let mut response = EngineCommandResponse::error(
            request.id,
            "lighting.bake",
            format!(
                "Bakeset '{}' already exists; pass overwrite=true to replace it.",
                request_bake.reference
            ),
        );
        response.revision = revision;
        return response;
    }
    if runtime.lighting_bake().is_running() {
        let mut response = EngineCommandResponse::error(
            request.id,
            "lighting.bake",
            "A lighting bake is already running.",
        );
        response.revision = revision;
        return response;
    }
    if let Err(error) = runtime
        .lighting_bake_mut()
        .start(request_bake.clone(), scene.clone())
    {
        let mut response = EngineCommandResponse::error(request.id, "lighting.bake", error);
        response.revision = revision;
        return response;
    }
    runtime
        .lighting_bake_mut()
        .set_reference(request_bake.reference.clone());
    runtime
        .lighting_bake_mut()
        .set_scene(request_bake.config.scene_name.clone());
    runtime.request_ui_frame();
    let output = CommandOutput::info(
        "lighting.bake",
        vec![format!(
            "Baking '{}' on a worker; progress is available in the Lighting Bake panel.",
            request_bake.reference
        )],
        serde_json::json!({
            "ok": true,
            "job": "lighting.bake",
            "started": true,
            "path": request_bake.reference,
            "request": request_bake.config_json(),
        }),
    );
    let mut response = response_from_output(request.id, output);
    response.revision = revision;
    response.metrics = serde_json::json!({"attached": true, "lighting_bake": true});
    response
}
