use super::*;

pub(super) fn is_navigation_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "navigation.bake" | "navigation.info" | "navigation.debug"
    )
}

pub(super) fn attached_param_string(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Routes CLI/MCP `navigation.*` through the same editor command surface used
/// by the console. The navigation owner is session-local; no scene mutation or
/// undo entry is created.
pub(super) fn execute_attached_navigation(
    request: &EngineCommandRequest,
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    revision: u64,
) -> EngineCommandResponse {
    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    let mut args = std::collections::BTreeMap::new();
    if let Value::Object(params) = &request.params {
        for (key, value) in params {
            args.insert(key.clone(), attached_param_string(value));
        }
    }
    if request.dry_run {
        args.insert("dry_run".to_string(), "true".to_string());
    }
    let positional = ["action", "state", "mode"]
        .iter()
        .find_map(|key| args.get(*key).cloned())
        .into_iter()
        .collect();
    let parsed = ParsedCommand {
        raw: format!("/{normalized}"),
        name: normalized,
        args,
        positional,
        structured_args: Some(request.params.clone()),
    };
    let output = crate::navigation::execute_editor_command(runtime, scene, &parsed);
    let mut response = response_from_output(request.id, output);
    response.revision = revision;
    response.metrics = serde_json::json!({"attached": true, "navigation": true});
    response
}
