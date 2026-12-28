use super::*;

pub(super) fn metadata_response(
    id: raf_core::CommandId,
    title: &str,
    lines: Vec<String>,
    data: Value,
    revision: u64,
) -> EngineCommandResponse {
    EngineCommandResponse {
        protocol: raf_core::COMMAND_PROTOCOL_VERSION,
        id,
        ok: true,
        changed: false,
        title: title.to_string(),
        lines,
        data,
        warnings: Vec::new(),
        diff: None,
        undo_available: false,
        revision,
        transaction_id: None,
        undo_token: None,
        artifacts: Vec::new(),
        metrics: serde_json::json!({"attached": true}),
        verification: None,
    }
}

pub(super) fn project_info_value(project: &Project) -> Value {
    serde_json::json!({
        "id": project.id,
        "name": project.name,
        "type": project_type_label(project.project_type),
        "path": project.path,
        "engine_version": project.engine_version,
        "created_at": project.created_at,
        "modified_at": project.modified_at,
        "settings": project.settings,
    })
}

pub(super) fn project_type_label(project_type: ProjectType) -> &'static str {
    match project_type {
        ProjectType::Game => "game",
        ProjectType::Electronics => "electronics",
    }
}

pub(super) fn normalize_asset_path(path: &str) -> String {
    path.trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_ascii_lowercase()
}

pub(super) fn capability_matches(definition: &CapabilityDefinition, query: &str) -> bool {
    definition.domain.to_ascii_lowercase().contains(query)
        || definition.category.to_ascii_lowercase().contains(query)
        || definition
            .description_key
            .to_ascii_lowercase()
            .contains(query)
        || definition
            .aliases
            .iter()
            .any(|alias| alias.to_ascii_lowercase().contains(query))
        || definition
            .examples
            .iter()
            .any(|example| example.to_ascii_lowercase().contains(query))
}

pub(super) fn capability_value(capability: &CapabilityDefinition) -> Value {
    serde_json::json!({
        "name": capability.name,
        "aliases": capability.aliases,
        "domain": capability.domain,
        "category": capability.category,
        "description_key": capability.description_key,
        "parameters": capability.parameters,
        "examples": capability.examples,
        "risk": capability.risk(),
        "read_only": capability.is_read_only(),
    })
}
