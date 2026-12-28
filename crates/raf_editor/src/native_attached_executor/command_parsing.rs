use super::*;

pub(super) fn parsed_attached_command(
    request: &EngineCommandRequest,
    normalized: String,
) -> ParsedCommand {
    let mut args = std::collections::BTreeMap::new();
    if let Value::Object(params) = &request.params {
        for (key, value) in params {
            args.insert(key.clone(), attached_param_string(value));
        }
    }
    let mut structured_args = request.params.clone();
    if request.confirm {
        args.insert("confirm".to_string(), "true".to_string());
        if let Value::Object(params) = &mut structured_args {
            params.insert("confirm".to_string(), Value::Bool(true));
        }
    }
    if request.dry_run {
        args.insert("dry_run".to_string(), "true".to_string());
        if let Value::Object(params) = &mut structured_args {
            params.insert("dry_run".to_string(), Value::Bool(true));
        }
    }
    let positional = ["path", "asset", "terrain", "action"]
        .iter()
        .find_map(|key| args.get(*key).cloned())
        .into_iter()
        .collect();
    ParsedCommand {
        raw: format!("/{normalized}"),
        name: normalized,
        args,
        positional,
        structured_args: Some(structured_args),
    }
}
