use super::*;

pub(super) fn is_terrain_command(name: &str) -> bool {
    name.trim_start_matches('/')
        .to_ascii_lowercase()
        .starts_with("terrain.")
}

/// Routes CLI/MCP terrain authoring through the same command surface as the
/// Console. Road edits mutate the live scene; asset commands write pages.
pub(super) fn execute_attached_terrain(
    request: &EngineCommandRequest,
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    ledger: &mut TransactionLedger,
) -> EngineCommandResponse {
    if let Err(error) = ledger.check_expected(request.expected_revision) {
        let mut response = EngineCommandResponse::error(request.id, "Revision conflict", error);
        response.revision = ledger.revision();
        return response;
    }
    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    if !request.dry_run {
        if let Some(existing) = ledger.find_idempotency_key(request.idempotency_key.as_deref()) {
            let data = existing.diff.clone().unwrap_or(Value::Null);
            let terrain_token = data
                .get("undo_token")
                .and_then(Value::as_str)
                .and_then(|token| uuid::Uuid::parse_str(token.trim()).ok())
                .map(UndoToken);
            let mut response = metadata_response(
                request.id,
                "Terrain (replayed)",
                vec![
                    "The terrain command was already applied for this idempotency key.".to_string(),
                ],
                data,
                ledger.revision(),
            );
            response.changed = false;
            response.transaction_id = Some(existing.id);
            response.undo_token = terrain_token;
            response.metrics =
                serde_json::json!({"attached": true, "terrain": true, "replayed": true});
            return response;
        }
    }
    let parsed = parsed_attached_command(request, normalized);
    let root = runtime.terrain().project_root().map(Path::to_path_buf);
    let before = scene.clone();
    let output = crate::commands::terrain::execute_with_scene(&parsed, root.as_deref(), scene);
    let changed = output.changed;
    let terrain_token = output
        .json
        .get("undo_token")
        .and_then(Value::as_str)
        .and_then(|token| uuid::Uuid::parse_str(token.trim()).ok())
        .map(UndoToken);
    if changed && parsed.name == "terrain.road" {
        runtime.record_scene_change(before, scene);
        runtime.graphics_mut().request_frame(
            raf_render::api_graphic_basic::FrameInvalidation::DOCUMENT
                | raf_render::api_graphic_basic::FrameInvalidation::UI,
        );
    } else if changed {
        runtime.game_viewport_mut().invalidate_terrain_preview();
        runtime.request_canvas_frame();
    }
    let mut response = response_from_output(request.id, output);
    // Terrain pages are outside the scene graph, but the same revision clock
    // guards them so an agent can retry with expected_revision and an
    // idempotency key without duplicating a stamp or a road batch.
    let transaction = request.transaction_id.unwrap_or_else(TransactionId::new);
    let record = if changed && !request.dry_run {
        Some(ledger.record(
            transaction,
            true,
            Some(response.data.clone()),
            request.idempotency_key.clone(),
        ))
    } else if !request.dry_run && request.idempotency_key.is_some() {
        Some(ledger.record_without_undo(
            transaction,
            false,
            Some(response.data.clone()),
            request.idempotency_key.clone(),
        ))
    } else {
        None
    };
    if let Some(record) = record {
        response.transaction_id = Some(record.id);
    }
    response.revision = ledger.revision();
    response.undo_available = changed && !request.dry_run;
    response.undo_token = terrain_token;
    response.metrics = serde_json::json!({"attached": true, "terrain": true});
    response
}
