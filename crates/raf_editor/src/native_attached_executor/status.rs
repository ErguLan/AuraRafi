use super::*;

pub(super) fn editor_status_response(
    id: raf_core::CommandId,
    project: Option<&Project>,
    entity_count: usize,
    capabilities: &[String],
    revision: u64,
) -> EngineCommandResponse {
    let active_session = project.and_then(|project| {
        ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type)
            .active()
            .map(|session| serde_json::json!({"id": session.id, "name": session.name, "kind": format!("{:?}", session.kind)}))
    });
    EngineCommandResponse {
        protocol: raf_core::COMMAND_PROTOCOL_VERSION,
        id,
        ok: true,
        changed: false,
        title: "Editor status".to_string(),
        lines: vec![match project {
            Some(project) => format!(
                "{} ({:?}) is open with {} entitie(s).",
                project.name, project.project_type, entity_count
            ),
            None => "Editor is at the Hub; no project is open.".to_string(),
        }],
        data: serde_json::json!({
            "attached": true,
            "editor_state": if project.is_some() { "project" } else { "hub" },
            "project": project.map(|project| serde_json::json!({
                "id": project.id,
                "name": project.name,
                "type": match project.project_type {
                    raf_core::project::ProjectType::Game => "game",
                    raf_core::project::ProjectType::Electronics => "electronics",
                },
                "path": project.path,
            })),
            "entity_count": entity_count,
            "capabilities": capabilities,
            "session": active_session,
            "runtime_enabled": true,
            "play_enabled": false,
            "runtime_access": "headless_capture_and_confirm_gated_control",
            "cursor_overlay": crate::attach_status::current_cursor_overlay_json(),
        }),
        warnings: Vec::new(),
        diff: None,
        undo_available: false,
        revision,
        transaction_id: None,
        undo_token: None,
        artifacts: Vec::new(),
        metrics: serde_json::Value::Null,
        verification: None,
    }
}
