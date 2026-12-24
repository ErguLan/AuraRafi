//! Viewport capture commands of the attached boundary.
//
//! The commands answer from the live document without mutating it.

use super::*;

pub(super) fn execute_attached_viewport_capture(
    request: &EngineCommandRequest,
    mut runtime: Option<&mut NativeEditorRuntime>,
    scene: &SceneGraph,
    project: Option<&Project>,
    selected: &[SceneNodeId],
    revision: u64,
    language: Language,
) -> EngineCommandResponse {
    let mut view = request
        .params
        .get("view")
        .and_then(Value::as_str)
        .unwrap_or("current")
        .trim()
        .to_ascii_lowercase();
    let frame_scene = request
        .params
        .get("frame")
        .and_then(Value::as_str)
        .is_some_and(|value| value.eq_ignore_ascii_case("scene"))
        || request
            .params
            .get("target")
            .and_then(Value::as_str)
            .is_some_and(|value| value.eq_ignore_ascii_case("scene"));
    let requested_targets = capture_target_values(&request.params);
    let selection = SceneSelectionState {
        selected_node: selected.first().copied(),
        selected_nodes: selected.to_vec(),
    };
    let mut focus = Vec::new();
    let mut unresolved = Vec::new();
    if frame_scene {
        focus = scene.all_live_ids();
    } else {
        for target in &requested_targets {
            match resolve_target(scene, &selection, target) {
                Some(id) => focus.push(id),
                None => unresolved.push(target.clone()),
            }
        }
    }
    if !requested_targets.is_empty() && focus.is_empty() && !frame_scene {
        return EngineCommandResponse::error(
            request.id,
            "Viewport capture",
            format!("Capture targets were not found: {}.", unresolved.join(", ")),
        );
    }
    let top_down_map = request
        .params
        .get("preset")
        .and_then(Value::as_str)
        .is_some_and(|preset| {
            preset.eq_ignore_ascii_case("top_down_map")
                || preset.eq_ignore_ascii_case("top_down")
                || preset.eq_ignore_ascii_case("map")
        })
        || request
            .params
            .get("top_down")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    if top_down_map {
        let mut map_params = request.params.clone();
        if map_params.get("root").is_none() {
            if let Some(target) = requested_targets.first() {
                map_params["root"] = Value::String(target.clone());
            }
        }
        let result = crate::agent_map_capture::capture_top_down_map(
            scene,
            project,
            selected,
            &map_params,
            language,
        );
        let mut response = metadata_response(
            request.id,
            &result.summary,
            result.details.clone(),
            result.data.clone(),
            revision,
        );
        response.ok = result.ok;
        response.warnings = result.warnings;
        if let Some(artifact) = result.data.get("artifact").and_then(Value::as_object) {
            if let (Some(id), Some(kind), Some(uri)) = (
                artifact.get("id").and_then(Value::as_str),
                artifact.get("kind").and_then(Value::as_str),
                artifact.get("uri").and_then(Value::as_str),
            ) {
                response.artifacts.push(ArtifactRef {
                    id: id.to_string(),
                    kind: kind.to_string(),
                    uri: uri.to_string(),
                    label: artifact
                        .get("label")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                });
            }
        }
        response.metrics = serde_json::json!({
            "attached": true,
            "observation": true,
            "artifact": true,
            "top_down_map": true,
        });
        return response;
    }
    let contact_sheet = request
        .params
        .get("preset")
        .and_then(Value::as_str)
        .is_some_and(|preset| preset.eq_ignore_ascii_case("contact_sheet"))
        || request
            .params
            .get("contact_sheet")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    if contact_sheet {
        let Some(project) = project else {
            return EngineCommandResponse::error(
                request.id,
                "Viewport capture",
                "A contact sheet requires an active Game project.",
            );
        };
        let mut frames = Vec::new();
        let mut failures = Vec::new();
        for capture_view in ["isometric", "front", "right", "top"] {
            let capture = capture_request(&request.params, capture_view);
            let graphics = runtime.as_deref_mut().map(|runtime| runtime.graphics_mut());
            let result = capture_scene_angle(
                graphics,
                scene,
                Some(project),
                selected,
                &focus,
                &capture,
                language,
            );
            if result.ok {
                if let Some(uri) = result
                    .data
                    .get("artifact")
                    .and_then(Value::as_object)
                    .and_then(|artifact| artifact.get("uri"))
                    .and_then(Value::as_str)
                {
                    frames.push(uri.to_string());
                }
            } else {
                failures.push(format!("{capture_view}: {}", result.summary));
            }
        }
        let label = request
            .params
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("Contact sheet");
        let result = match stitch_contact_sheet(project, &frames, label) {
            Ok(result) => result,
            Err(error) => {
                return EngineCommandResponse::error(request.id, "Viewport capture", error)
            }
        };
        let mut response = metadata_response(
            request.id,
            &result.summary,
            result.details.clone(),
            result.data.clone(),
            revision,
        );
        response.ok = result.ok;
        response.warnings = result.warnings;
        response.warnings.extend(failures);
        if let Some(artifact) = result.data.get("artifact").and_then(Value::as_object) {
            if let (Some(id), Some(kind), Some(uri)) = (
                artifact.get("id").and_then(Value::as_str),
                artifact.get("kind").and_then(Value::as_str),
                artifact.get("uri").and_then(Value::as_str),
            ) {
                response.artifacts.push(ArtifactRef {
                    id: id.to_string(),
                    kind: kind.to_string(),
                    uri: uri.to_string(),
                    label: artifact
                        .get("label")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                });
            }
        }
        response.metrics = serde_json::json!({
            "attached": true,
            "observation": true,
            "artifact": true,
            "contact_sheet": true,
        });
        return response;
    }
    let angle_requested = view != "current"
        || frame_scene
        || !focus.is_empty()
        || request.params.get("yaw_deg").is_some()
        || request.params.get("pitch_deg").is_some()
        || request.params.get("distance").is_some();
    let refresh_requested = request
        .params
        .get("refresh")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let had_runtime = runtime.is_some();
    let result = if !angle_requested {
        match runtime.as_deref_mut() {
            Some(runtime) => {
                if refresh_requested {
                    // The command is serviced before the next compositor tick.
                    // Requesting the document frame makes the capture fresh on
                    // the following tick while preserving synchronous IPC.
                    runtime.request_canvas_frame();
                }
                capture_viewport_artifact(runtime.graphics(), project, language)
            }
            None => {
                view = "isometric".to_string();
                let capture = capture_request(&request.params, &view);
                capture_scene_angle(None, scene, project, selected, &focus, &capture, language)
            }
        }
    } else {
        if view == "current" {
            view = "isometric".to_string();
        }
        let capture = capture_request(&request.params, &view);
        let graphics = runtime.as_deref_mut().map(|runtime| runtime.graphics_mut());
        capture_scene_angle(
            graphics, scene, project, selected, &focus, &capture, language,
        )
    };
    let mut response = metadata_response(
        request.id,
        &result.summary,
        result.details.clone(),
        result.data.clone(),
        revision,
    );
    response.ok = result.ok;
    response.warnings = result.warnings;
    if !unresolved.is_empty() {
        response.warnings.push(format!(
            "Some capture targets were not found and were not framed: {}.",
            unresolved.join(", ")
        ));
    }
    if let Some(object) = response.data.as_object_mut() {
        object.insert(
            "refresh_requested".to_string(),
            Value::Bool(refresh_requested),
        );
        object.insert(
            "capture_is_last_completed_frame".to_string(),
            Value::Bool(refresh_requested && !angle_requested && had_runtime),
        );
    }
    if refresh_requested && !angle_requested && had_runtime {
        response.warnings.push(
            "A fresh viewport frame was requested; the artifact is the last completed frame available to this synchronous call.".to_string(),
        );
    }
    response.metrics = serde_json::json!({"attached": true, "observation": true, "artifact": true});
    if let Some(artifact) = result.data.get("artifact").and_then(Value::as_object) {
        if let (Some(id), Some(kind), Some(uri)) = (
            artifact.get("id").and_then(Value::as_str),
            artifact.get("kind").and_then(Value::as_str),
            artifact.get("uri").and_then(Value::as_str),
        ) {
            response.artifacts.push(ArtifactRef {
                id: id.to_string(),
                kind: kind.to_string(),
                uri: uri.to_string(),
                label: artifact
                    .get("label")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            });
        }
    }
    response
}
