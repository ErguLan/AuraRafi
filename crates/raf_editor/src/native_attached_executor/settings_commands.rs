use super::*;

pub(super) fn is_project_settings_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "project.settings.set"
    )
}

pub(super) fn execute_attached_project_settings(
    request: &EngineCommandRequest,
    project: &mut Project,
    scene: &SceneGraph,
    revision: u64,
) -> EngineCommandResponse {
    let patch =
        request.params.get("settings").cloned().unwrap_or_else(|| {
            Value::Object(request.params.as_object().cloned().unwrap_or_default())
        });
    if let Err(error) = project_settings_patch_is_object(&patch) {
        return EngineCommandResponse::error(request.id, "Project settings", error);
    }
    if request.dry_run {
        let mut response = metadata_response(
            request.id,
            "Project settings preview",
            vec!["No project file was written.".to_string()],
            serde_json::json!({"preview": true, "patch": patch, "changed": false}),
            revision,
        );
        response.diff = Some(serde_json::json!({
            "operation": "project.settings.set",
            "preview": true,
        }));
        return response;
    }
    if !request.confirm {
        return EngineCommandResponse::error(
            request.id,
            "Project settings",
            "project.settings.set requires confirm=true.",
        );
    }
    match apply_project_settings_patch(project, scene, &patch) {
        Ok(applied) => {
            let changed = applied
                .get("changed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut lines = vec![if changed {
                "Project settings were saved.".to_string()
            } else {
                "Project settings already matched the request.".to_string()
            }];
            if let Some(keys) = applied.get("changed_keys").and_then(Value::as_array) {
                if !keys.is_empty() {
                    lines.push(format!(
                        "changed: {}",
                        keys.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
            }
            let mut response = metadata_response(
                request.id,
                "Project settings",
                lines,
                applied.clone(),
                revision,
            );
            response.changed = changed;
            response.diff = changed.then(|| {
                serde_json::json!({
                    "operation": "project.settings.set",
                    "changed_keys": applied.get("changed_keys"),
                    "settings": applied.get("settings"),
                })
            });
            response
        }
        Err(error) => EngineCommandResponse::error(request.id, "Project settings", error),
    }
}
