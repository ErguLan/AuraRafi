//! Metadata and observation commands of the attached boundary.
//
//! The commands answer from the live document without mutating it.

use super::*;

/// Commands answered by the attached bridge itself. They describe the live
/// editor and must never fall through to a Game/Electronics domain parser.
pub(super) fn is_metadata_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "engine.status"
            | "status"
            | "engine.doctor"
            | "doctor"
            | "engine.context"
            | "agent.context"
            | "project.summary"
            | "capabilities.list"
            | "capabilities.search"
            | "engine.features"
            | "project.info"
            | "project.close"
            | "session.list"
            | "session.use"
            | "session.activate"
            | "undo"
            | "redo"
            | "workspace.describe"
            | "scene.outline"
            | "scene.digest"
            | "scene.query"
            | "scene.spatial_map"
            | "scene.spatial"
            | "scene.overlaps"
            | "scene.check_overlaps"
            | "scene.navigation_audit"
            | "scene.diff"
            | "scene.design_audit"
            | "scene.layout_audit"
            | "scene.design_check"
            | "scene.inspect"
            | "selection.get"
            | "viewport.capture"
            | "viewport.screenshot"
            | "assets.catalog"
            | "assets.search"
            | "assets.inspect"
            | "assets.recommend"
            | "scripts.catalog"
            | "scripts.search"
            | "project.health"
            | "scene.verify"
            | "game.validate_layout"
            | "project.save"
            | "project.checkpoint"
            | "checkpoint"
    )
}

pub(super) fn is_project_save_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "project.save" | "project.checkpoint" | "checkpoint" | "save"
    )
}

pub(super) fn is_attached_undo_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "transaction.undo" | "undo.token"
    )
}

pub(super) fn is_editor_history_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "undo" | "redo"
    )
}

pub(super) fn is_viewport_capture_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "viewport.capture" | "viewport.screenshot"
    )
}

pub(super) fn is_visual_review_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "scene.visual_review" | "scene.vision" | "viewport.review"
    )
}

pub(super) fn is_gameplay_audit_command(name: &str) -> bool {
    matches!(
        name.trim_start_matches('/').to_ascii_lowercase().as_str(),
        "project.gameplay_audit" | "game.completion_audit" | "gameplay.audit"
    )
}

pub(super) fn execute_attached_project_save(
    request: &EngineCommandRequest,
    project: Option<&Project>,
    runtime: Option<&NativeEditorRuntime>,
    scene: &SceneGraph,
    mut electronics: Option<&mut NativeElectronicsEditor>,
    ledger: &mut TransactionLedger,
    language: Language,
    save_queue: Option<&crate::agent_service::SharedSave>,
) -> EngineCommandResponse {
    if let Err(error) = ledger.check_expected(request.expected_revision) {
        let mut response = EngineCommandResponse::error(
            request.id,
            t("agent.project_save.title", language),
            error,
        );
        response.revision = ledger.revision();
        return response;
    }

    if !request.dry_run {
        if let Some(existing) = ledger.find_idempotency_key(request.idempotency_key.as_deref()) {
            let mut response = metadata_response(
                request.id,
                &t("agent.project_save.title", language),
                vec![t("agent.project_save.replayed", language)],
                serde_json::json!({"saved": true, "replayed": true}),
                ledger.revision(),
            );
            response.transaction_id = Some(existing.id);
            response.changed = existing.changed;
            return response;
        }
    }

    let Some(project) = project else {
        return EngineCommandResponse::error(
            request.id,
            t("agent.project_save.title", language),
            t("agent.project_save.no_project", language),
        );
    };
    if !request.dry_run && !request.confirm {
        let mut response = EngineCommandResponse::error(
            request.id,
            t("agent.project_save.title", language),
            t("agent.project_save.confirm_required", language),
        );
        response.revision = ledger.revision();
        return response;
    }

    let diff = serde_json::json!({
        "operation": "project.save",
        "path": project.path,
        "project_type": project_type_label(project.project_type),
    });
    if request.dry_run {
        let mut response = metadata_response(
            request.id,
            &t("agent.project_save.title", language),
            vec![t("agent.project_save.preview", language)],
            serde_json::json!({"preview": diff, "would_change_files": true}),
            ledger.revision(),
        );
        response.diff = Some(diff);
        return response;
    }

    let Some(runtime) = runtime else {
        let mut response = EngineCommandResponse::error(
            request.id,
            t("agent.project_save.title", language),
            t("agent.project_save.runtime_unavailable", language),
        );
        response.revision = ledger.revision();
        return response;
    };
    if project.project_type == ProjectType::Electronics && electronics.is_none() {
        let mut response = EngineCommandResponse::error(
            request.id,
            t("agent.project_save.title", language),
            t("agent.project_save.electronics_unavailable", language),
        );
        response.revision = ledger.revision();
        return response;
    }

    let save_result = if let Some(save_queue) = save_queue {
        let registry = raf_core::session::ProjectSessionRegistry::load_or_legacy(
            &project.path,
            project.project_type,
        );
        registry
            .active()
            .ok_or_else(|| "agent_workspace.document_missing".to_string())
            .and_then(|session| {
                let mut queue = save_queue.borrow_mut();
                queue.wait_for_save()?;
                queue.submit(crate::agent_project_store::DocumentSave::capture(
                    project,
                    session,
                    scene,
                    runtime.node_graph(),
                    electronics.as_deref(),
                    ledger,
                ));
                queue.wait_for_save()
            })
    } else {
        save_project_document(project, scene, runtime.node_graph()).and_then(|_| {
            if let Some(editor) = electronics.as_deref_mut() {
                editor.save(project)
            } else {
                Ok(())
            }
        })
    };
    if let Err(error) = save_result {
        let mut response = EngineCommandResponse::error(
            request.id,
            t("agent.project_save.title", language),
            format!("{}: {error}", t("agent.project_save.failure", language)),
        );
        response.revision = ledger.revision();
        return response;
    }

    // Saving writes the current document but does not create a new scene
    // revision. The transaction remains recorded for idempotency and audit.
    let record = ledger.record_without_undo(
        request.transaction_id.unwrap_or_else(TransactionId::new),
        false,
        Some(diff.clone()),
        request.idempotency_key.clone(),
    );
    let mut response = metadata_response(
        request.id,
        &t("agent.project_save.title", language),
        vec![t("agent.project_save.completed", language)],
        serde_json::json!({
            "saved": true,
            "path": project.path,
            "document_saved": true,
            "waited": request.params.get("wait").and_then(Value::as_bool).unwrap_or(false),
        }),
        record.revision_after,
    );
    response.transaction_id = Some(record.id);
    response.diff = Some(diff);
    response
}

pub(super) fn execute_attached_undo(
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

    let token = request
        .params
        .get("token")
        .or_else(|| request.params.get("undo_token"))
        .cloned()
        .ok_or_else(|| "token is required for transaction.undo.".to_string())
        .and_then(|value| {
            serde_json::from_value::<UndoToken>(value)
                .map_err(|error| format!("token is invalid: {error}"))
        });
    let token = match token {
        Ok(token) => token,
        Err(error) => {
            let mut response = EngineCommandResponse::error(request.id, "Undo token", error);
            response.revision = ledger.revision();
            return response;
        }
    };

    let can_undo = runtime.can_undo_attached_scene(scene, token, ledger.revision());
    if request.dry_run {
        let mut response = metadata_response(
            request.id,
            "Undo preview",
            vec![if can_undo {
                "The attached scene edit can be rolled back.".to_string()
            } else {
                "The attached undo token is no longer valid.".to_string()
            }],
            serde_json::json!({"preview": true, "would_change": can_undo, "token_valid": can_undo}),
            ledger.revision(),
        );
        response.diff = Some(serde_json::json!({
            "preview": true,
            "would_change": can_undo,
            "operation": "transaction.undo",
        }));
        return response;
    }

    if !can_undo || !runtime.undo_attached_scene(scene, token, ledger.revision()) {
        let mut response = EngineCommandResponse::error(
            request.id,
            "Undo unavailable",
            "The token expired or the scene changed after the attached edit.",
        );
        response.revision = ledger.revision();
        return response;
    }

    let record = ledger.record_without_undo(
        request.transaction_id.unwrap_or_else(TransactionId::new),
        true,
        Some(serde_json::json!({"undone": true, "token": token})),
        request.idempotency_key.clone(),
    );
    EngineCommandResponse {
        protocol: raf_core::COMMAND_PROTOCOL_VERSION,
        id: request.id,
        ok: true,
        changed: true,
        title: "Undo applied".to_string(),
        lines: vec!["The attached scene edit was rolled back.".to_string()],
        data: serde_json::json!({"undone": true, "token": token}),
        warnings: Vec::new(),
        diff: Some(serde_json::json!({"undone": true})),
        undo_available: false,
        revision: record.revision_after,
        transaction_id: Some(record.id),
        undo_token: None,
        artifacts: Vec::new(),
        metrics: serde_json::json!({"attached": true, "undo": true}),
        verification: Some(raf_core::VerificationSummary {
            status: "passed".to_string(),
            checks: vec!["The scene fingerprint matches the pre-edit snapshot.".to_string()],
            failures: Vec::new(),
        }),
    }
}

pub(super) fn execute_attached_metadata(
    request: &EngineCommandRequest,
    project: Option<&Project>,
    scene: &SceneGraph,
    selected: &[SceneNodeId],
    ledger: &TransactionLedger,
    revision: u64,
    project_assets: &[String],
    catalog_pending: bool,
    catalog_error: Option<&str>,
) -> Option<EngineCommandResponse> {
    if !is_metadata_command(&request.name) {
        return None;
    }

    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    let project_type = project.map(|project| project.project_type);
    let capabilities = project_type
        .map(crate::native_project_controller::project_capabilities)
        .unwrap_or_default();

    if project_type != Some(ProjectType::Game)
        && matches!(
            normalized.as_str(),
            "scene.outline"
                | "scene.digest"
                | "scene.query"
                | "scene.spatial_map"
                | "scene.spatial"
                | "scene.overlaps"
                | "scene.check_overlaps"
                | "scene.navigation_audit"
                | "scene.diff"
                | "scene.design_audit"
                | "scene.layout_audit"
                | "scene.design_check"
                | "scene.inspect"
                | "selection.get"
                | "scene.verify"
                | "game.validate_layout"
                | "project.health"
        )
    {
        return Some(EngineCommandResponse::error(
            request.id,
            "Project observation",
            "Scene perception is currently available only for an attached Game project.",
        ));
    }

    let response = match normalized.as_str() {
        "engine.status" | "status" => {
            let entity_count = project_type
                .filter(|project_type| *project_type == ProjectType::Game)
                .map(|_| scene.all_live_ids().len())
                .unwrap_or_default();
            editor_status_response(request.id, project, entity_count, &capabilities, revision)
        }
        "engine.doctor" | "doctor" => {
            let hardware = raf_core::hardware::report();
            let lines = vec![
                "Attached editor is responding.".to_string(),
                format!(
                    "{} {} · {} logical core(s) · {} MB RAM",
                    hardware.os,
                    hardware.os_version.clone().unwrap_or_default(),
                    hardware.cpu_cores,
                    hardware.ram_total_mb.unwrap_or(0)
                ),
            ];
            metadata_response(
                request.id,
                "Rafi doctor",
                lines,
                json!({
                    "attached": true,
                    "hardware": hardware,
                    "project": project.map(project_info_value),
                    "revision": revision,
                }),
                revision,
            )
        }
        "capabilities.list" | "capabilities.search" => {
            let query = request
                .params
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("");
            let catalog = CapabilityCatalog::builtin();
            let query = query.trim().to_ascii_lowercase();
            let entries: Vec<Value> = capabilities
                .iter()
                .filter(|name| {
                    query.is_empty()
                        || name.to_ascii_lowercase().contains(&query)
                        || catalog
                            .find(name)
                            .is_some_and(|definition| capability_matches(definition, &query))
                })
                .map(|name| {
                    catalog.find(name).map(capability_value).unwrap_or_else(|| {
                        serde_json::json!({
                            "name": name,
                            "aliases": [],
                            "domain": "shared",
                            "category": "inspection",
                            "description_key": "commands.attached_metadata.desc",
                            "parameters": [],
                            "examples": [],
                            "risk": "read",
                            "read_only": true,
                        })
                    })
                })
                .collect();
            let features =
                raf_core::engine_features::inventory_json(&query, Some(scene.environment()));
            metadata_response(
                request.id,
                if normalized == "capabilities.search" {
                    "Capabilities search"
                } else {
                    "Capabilities"
                },
                vec![format!(
                    "{} live capability(ies), {} engine feature(s).",
                    entries.len(),
                    features["returned"].as_u64().unwrap_or(0)
                )],
                serde_json::json!({
                    "version": catalog.version,
                    "query": query,
                    "project_type": project_type.map(project_type_label),
                    "capabilities": entries,
                    "features": features["features"],
                    "feature_rule": features["rule"],
                    "limits": features["limits"],
                }),
                revision,
            )
        }
        "engine.features" => {
            let query = request
                .params
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("");
            let features =
                raf_core::engine_features::inventory_json(query, Some(scene.environment()));
            metadata_response(
                request.id,
                "Engine features",
                vec![format!(
                    "{} engine feature(s). A missing command is not a missing feature.",
                    features["returned"].as_u64().unwrap_or(0)
                )],
                features,
                revision,
            )
        }
        "project.info" => {
            let Some(project) = project else {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Project info",
                    "No project is open in the attached editor.",
                ));
            };
            metadata_response(
                request.id,
                "Project info",
                vec![format!(
                    "{} ({}).",
                    project.name,
                    project_type_label(project.project_type)
                )],
                project_info_value(project),
                revision,
            )
        }
        "project.close" => {
            // The attached poll loop owns the live close so the editor can
            // return to the hub after the response is written.
            return None;
        }
        "session.use" | "session.activate" => {
            let Some(project) = project else {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Session use",
                    "No project is open in the attached editor.",
                ));
            };
            let target = request
                .params
                .get("id")
                .or_else(|| request.params.get("session"))
                .or_else(|| request.params.get("name"))
                .and_then(Value::as_str);
            let Some(target) = target else {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Session use",
                    "Provide id, session or name.",
                ));
            };
            let mut registry =
                ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
            let Some(session) = registry.sessions.iter().find(|session| {
                session.id.0.to_string() == target || session.name.eq_ignore_ascii_case(target)
            }) else {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Session use",
                    format!("Session '{target}' was not found."),
                ));
            };
            let selected = session.id;
            let name = session.name.clone();
            registry.active_session = selected;
            if let Err(error) = registry.save(&project.path) {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Session use",
                    error,
                ));
            }
            metadata_response(
                request.id,
                "Session activated",
                vec![format!("Active session: {name}.")],
                serde_json::json!({"active_session": selected, "name": name}),
                revision,
            )
        }
        "undo" | "redo" => {
            let mut response = EngineCommandResponse::error(
                request.id,
                "Document history",
                "Undo and redo require the attached runtime host; use transaction.undo with a scoped token or the editor history controls.",
            );
            response.revision = revision;
            response
        }
        "session.list" => {
            let Some(project) = project else {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Sessions",
                    "No project is open in the attached editor.",
                ));
            };
            let registry =
                ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
            let sessions: Vec<Value> = registry
                .sessions
                .iter()
                .map(|session| {
                    serde_json::json!({
                        "id": session.id,
                        "name": session.name,
                        "kind": format!("{:?}", session.kind),
                        "directory": session.directory,
                        "active": session.id == registry.active_session,
                    })
                })
                .collect();
            metadata_response(
                request.id,
                "Sessions",
                vec![format!("{} session(s).", sessions.len())],
                serde_json::json!({
                    "sessions": sessions,
                    "active_session": registry.active_session,
                }),
                revision,
            )
        }
        "workspace.describe" => {
            let Some(project) = project else {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Workspace",
                    "No project is open in the attached editor.",
                ));
            };
            let (files, directories) = count_workspace_entries(&project.path);
            metadata_response(
                request.id,
                "Workspace",
                vec![format!("{} files, {} directories.", files, directories)],
                serde_json::json!({
                    "path": project.path,
                    "files": files,
                    "directories": directories,
                    "internal_metadata_skipped": true,
                }),
                revision,
            )
        }
        "engine.context" | "agent.context" | "project.summary" => {
            let Some(project) = project else {
                return Some(EngineCommandResponse::error(
                    request.id,
                    "Project context",
                    "No project is open in the attached editor.",
                ));
            };
            let registry =
                ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
            let active_session = registry.active().map(|session| {
                serde_json::json!({"id": session.id, "name": session.name, "kind": format!("{:?}", session.kind)})
            });
            let (files, directories) = count_workspace_entries(&project.path);
            let scene_data = if project.project_type == ProjectType::Game {
                agent_context::scene_context(scene, selected)
            } else {
                serde_json::Value::Null
            };
            let used_assets = project_assets
                .iter()
                .filter(|asset| {
                    scene.iter().any(|(_, node)| {
                        node.source_asset.as_deref().is_some_and(|source| {
                            let asset = normalize_asset_path(asset);
                            let source = normalize_asset_path(source);
                            asset == source || asset.ends_with(&source) || source.ends_with(&asset)
                        })
                    })
                })
                .count();
            metadata_response(
                request.id,
                "Project context",
                vec![format!(
                    "Live {} context at revision {}.",
                    project_type_label(project.project_type),
                    revision
                )],
                serde_json::json!({
                    "project": project_info_value(project),
                    "session": active_session,
                    "revision": revision,
                    "capabilities": capabilities,
                    "workspace": {"files": files, "directories": directories, "internal_metadata_skipped": true},
                    "scene": scene_data,
                    "assets": {"imported": project_assets.len(), "used": used_assets, "unused": project_assets.len().saturating_sub(used_assets), "catalog_pending": catalog_pending},
                    "runtime_enabled": true,
                    "play_enabled": false,
                    "runtime_access": "headless_capture_and_confirm_gated_control",
                }),
                revision,
            )
        }
        "scene.outline" => observation_metadata_response(
            request.id,
            agent_context::scene_outline(scene, &request.params, selected),
            revision,
        ),
        "scene.digest" => observation_metadata_response(
            request.id,
            agent_context::scene_digest(scene, project_assets, &request.params, selected),
            revision,
        ),
        "scene.query" => observation_metadata_response(
            request.id,
            agent_context::scene_query(scene, &request.params, selected),
            revision,
        ),
        "scene.spatial_map" | "scene.spatial" => observation_metadata_response(
            request.id,
            agent_context::scene_spatial_map(scene, &request.params, selected),
            revision,
        ),
        "scene.overlaps" | "scene.check_overlaps" => observation_metadata_response(
            request.id,
            agent_context::scene_check_overlaps(scene, &request.params, selected),
            revision,
        ),
        "scene.navigation_audit" => observation_metadata_response(
            request.id,
            agent_context::scene_navigation_audit(scene, &request.params, selected),
            revision,
        ),
        "scene.diff" => {
            let from_revision = request
                .params
                .get("from_revision")
                .and_then(Value::as_u64)
                .unwrap_or_else(|| revision.saturating_sub(1));
            match ledger.diff_since(from_revision) {
                Ok(data) => metadata_response(
                    request.id,
                    "Scene diff",
                    vec![format!(
                        "Scene changes from revision {from_revision} to {revision}."
                    )],
                    data,
                    revision,
                ),
                Err(error) => {
                    let mut response =
                        EngineCommandResponse::error(request.id, "Scene diff", error);
                    response.revision = revision;
                    response
                }
            }
        }
        "scene.design_audit" | "scene.layout_audit" | "scene.design_check" => {
            observation_metadata_response(
                request.id,
                agent_context::scene_design_audit(scene, &request.params, selected),
                revision,
            )
        }
        "scene.inspect" => observation_metadata_response(
            request.id,
            agent_context::scene_inspect(scene, &request.params, selected),
            revision,
        ),
        "selection.get" => observation_metadata_response(
            request.id,
            agent_context::selection_info(scene, selected),
            revision,
        ),
        "assets.inspect" => observation_metadata_response(
            request.id,
            agent_context::asset_inspect(
                scene,
                project_assets,
                &request.params,
                catalog_pending,
                catalog_error,
            ),
            revision,
        ),
        "assets.catalog" | "assets.search" => observation_metadata_response(
            request.id,
            agent_context::assets_catalog(
                scene,
                project_assets,
                &request.params,
                catalog_pending,
                catalog_error,
            ),
            revision,
        ),
        "assets.recommend" => observation_metadata_response(
            request.id,
            agent_context::assets_recommend_with_metadata(
                scene,
                project_assets,
                &request.params,
                catalog_pending,
                catalog_error,
                &project
                    .map(|p| {
                        raf_assets::recommendation::recommendation_metadata(&p.path, project_assets)
                    })
                    .unwrap_or_default(),
            ),
            revision,
        ),
        "scripts.catalog" | "scripts.search" => observation_metadata_response(
            request.id,
            agent_context::scripts_catalog(scene, project_assets, &request.params),
            revision,
        ),
        "project.health" => observation_metadata_response(
            request.id,
            agent_context::project_health_scoped(scene, project_assets, &request.params),
            revision,
        ),
        "scene.verify" | "game.validate_layout" => observation_metadata_response(
            request.id,
            agent_context::scene_verify(scene, &request.params, selected),
            revision,
        ),
        _ => unreachable!("is_metadata_command filtered this command"),
    };
    Some(response)
}

pub(super) fn observation_metadata_response(
    id: raf_core::CommandId,
    observation: AgentObservationResult,
    revision: u64,
) -> EngineCommandResponse {
    let ok = observation.is_success();
    let mut response = metadata_response(
        id,
        &observation.title,
        vec![observation.summary],
        observation.data,
        revision,
    );
    response.ok = ok;
    response.warnings = observation.warnings;
    response.verification = observation.verification;
    response.metrics = serde_json::json!({"attached": true, "observation": true});
    response
}
