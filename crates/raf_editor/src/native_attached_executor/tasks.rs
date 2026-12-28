//! Agent task and visual review commands of the attached boundary.
//
//! The commands answer from the live document without mutating it.

use super::*;

pub(super) fn is_task_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "task.list" | "tasks" | "task.get" | "task.events" | "task.cancel"
    )
}

pub(super) fn execute_attached_task(
    request: &EngineCommandRequest,
    workbench: Option<&mut NativeGameWorkbench>,
    revision: u64,
    language: Language,
) -> EngineCommandResponse {
    let Some(workbench) = workbench else {
        return EngineCommandResponse::error(
            request.id,
            t("agent.task.title", language),
            t("agent.task.workbench_unavailable", language),
        );
    };
    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    match normalized.as_str() {
        "task.list" | "tasks" => {
            let tasks = workbench
                .agent_task_snapshots()
                .into_iter()
                .map(|task| serde_json::to_value(task).unwrap_or(Value::Null))
                .collect::<Vec<_>>();
            metadata_response(
                request.id,
                &t("agent.task.title", language),
                vec![format!(
                    "{} {}",
                    tasks.len(),
                    t("agent.task.retained", language)
                )],
                serde_json::json!({"tasks": tasks, "durable": false}),
                revision,
            )
        }
        "task.get" => {
            let Some(id) = parse_task_id(&request.params) else {
                return EngineCommandResponse::error(
                    request.id,
                    t("agent.task.title", language),
                    t("agent.task.invalid_id", language),
                );
            };
            let task = workbench.agent_task_snapshot_by_id(id);
            let found = task.is_some();
            let mut response = metadata_response(
                request.id,
                &t("agent.task.title", language),
                vec![if task.is_some() {
                    t("agent.task.found", language)
                } else {
                    t("agent.task.not_found", language)
                }],
                serde_json::json!({"task": task}),
                revision,
            );
            response.ok = found;
            response
        }
        "task.events" => {
            let since = request
                .params
                .get("since")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let events = workbench
                .agent_task_events_since(since)
                .into_iter()
                .map(|event| serde_json::to_value(event).unwrap_or(Value::Null))
                .collect::<Vec<_>>();
            metadata_response(
                request.id,
                &t("agent.task.events_title", language),
                vec![format!(
                    "{} {} {} {}.",
                    events.len(),
                    t("agent.task.events_prefix", language),
                    t("agent.task.events_after", language),
                    since
                )],
                serde_json::json!({"events": events, "since": since}),
                revision,
            )
        }
        "task.cancel" => {
            let Some(id) = parse_task_id(&request.params) else {
                return EngineCommandResponse::error(
                    request.id,
                    t("agent.task.cancel_title", language),
                    t("agent.task.invalid_id", language),
                );
            };
            let cancelled = workbench.cancel_agent_task(id);
            let mut response = metadata_response(
                request.id,
                &t("agent.task.cancel_title", language),
                vec![if cancelled {
                    t("agent.task.cancel_requested", language)
                } else {
                    t("agent.task.not_active", language)
                }],
                serde_json::json!({"task_id": id, "cancelled": cancelled}),
                revision,
            );
            response.changed = cancelled;
            response.ok = cancelled;
            response
        }
        _ => unreachable!("is_task_command filtered this command"),
    }
}

pub(super) fn parse_task_id(params: &Value) -> Option<raf_core::AgentTaskId> {
    let value = params.get("id").or_else(|| params.get("task_id"))?;
    let id = value.as_str()?;
    uuid::Uuid::parse_str(id).ok().map(raf_core::AgentTaskId)
}
pub(super) fn execute_attached_visual_review(
    request: &EngineCommandRequest,
    project: Option<&Project>,
    settings: &EngineSettings,
    revision: u64,
    language: Language,
) -> EngineCommandResponse {
    let Some(project) = project else {
        return EngineCommandResponse::error(
            request.id,
            t("agent.viewport_capture.no_project", language),
            t("agent.viewport_capture.no_project_detail", language),
        );
    };
    let mut paths = request
        .params
        .get("images")
        .and_then(Value::as_array)
        .map(|images| {
            images
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if let Some(image) = request.params.get("image").and_then(Value::as_str) {
        paths.insert(0, image.to_string());
    }
    paths.truncate(raf_ai::chat_media::MAX_IMAGES);
    let mut images = Vec::new();
    let mut warnings = Vec::new();
    for path in &paths {
        let relative = path.replace('\\', "/");
        let safe = !relative.starts_with('/')
            && !relative.contains(':')
            && relative
                .split('/')
                .all(|component| !matches!(component, "" | "." | ".."))
            && relative.ends_with(".png");
        if !safe {
            warnings.push(format!("Ignored unsafe image reference: {path}"));
            continue;
        }
        match image::image_dimensions(project.path.join(&relative)) {
            Ok((width, height)) => images.push(raf_ai::chat_media::ChatImage {
                file: relative,
                width,
                height,
            }),
            Err(error) => warnings.push(format!("Could not read {path}: {error}")),
        }
    }
    let brief = request
        .params
        .get("brief")
        .cloned()
        .or_else(|| {
            std::fs::read(project.path.join(".aura_rafi/world/brief.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        })
        .unwrap_or(Value::Null);
    let focus = request
        .params
        .get("focus")
        .and_then(Value::as_str)
        .unwrap_or("");
    let reviewer = raf_ai::vision_bridge::select_reviewer(settings);
    let data = raf_ai::vision_bridge::review_images(
        reviewer.as_ref(),
        Some(project.path.as_path()),
        &images,
        &brief,
        focus,
    );
    let status = data
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("error")
        .to_string();
    let summary = match status.as_str() {
        "reviewed" => "Visual review completed.",
        "unavailable" => "Visual review unavailable; captures remain saved as project evidence.",
        "unstructured" => "The vision reviewer returned unstructured text; no score was accepted.",
        "invalid" => "The visual review request had no readable capture.",
        _ => "The visual review call failed.",
    };
    let mut response = metadata_response(request.id, summary, warnings.clone(), data, revision);
    response.ok = !matches!(status.as_str(), "error" | "invalid");
    response.warnings = warnings;
    if status == "unavailable" {
        response.warnings.push(
            "No enabled vision-capable model is configured; the captures were not interpreted."
                .to_string(),
        );
    }
    response.verification = Some(raf_core::VerificationSummary {
        status: match status.as_str() {
            "reviewed" => "reviewed",
            "unavailable" | "unstructured" => "not_checked",
            _ => "failed",
        }
        .to_string(),
        checks: vec![format!("{} capture(s) submitted.", images.len())],
        failures: if matches!(status.as_str(), "error" | "invalid") {
            vec!["The dedicated visual review did not complete.".to_string()]
        } else {
            Vec::new()
        },
    });
    for image in &images {
        response.artifacts.push(ArtifactRef {
            id: image.file.clone(),
            kind: "image/png".to_string(),
            uri: image.file.clone(),
            label: Some("vision_review_input".to_string()),
        });
    }
    response
}
