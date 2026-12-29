use super::*;

pub(crate) fn poll_attached_commands(
    attached_host: &mut AttachedCommandHost,
    pending: Vec<PendingAttachedCommand>,
    attached_ledger: &mut TransactionLedger,
    runtime: Option<&mut NativeEditorRuntime>,
    game_runtime: Option<&mut NativeRuntimeController>,
    mut workbench: Option<&mut NativeGameWorkbench>,
    scene: &mut SceneGraph,
    electronics: &mut Option<NativeElectronicsEditor>,
    mut project: Option<&mut Project>,
    agents: &mut crate::agent_service::AgentService,
    project_assets: &[String],
    catalog_pending: bool,
    catalog_error: Option<&str>,
    language: Language,
    settings: &EngineSettings,
) -> AttachedPollResult {
    if pending.is_empty() {
        return AttachedPollResult::default();
    }
    let mut any_changed = false;
    let mut document_saved = false;
    let mut project_settings_changed = false;
    let mut open_project = None;
    let mut close_project = false;
    let mut session_switch = None;
    let mut runtime = runtime;
    let mut game_runtime = game_runtime;
    let save_queue = workbench
        .as_deref()
        .map(NativeGameWorkbench::agent_save_queue);
    for command in pending {
        let request_id = command.request.id;
        if command.request.name.starts_with("pilot.") {
            let response = match workbench.as_deref_mut() {
                Some(workbench) => workbench.execute_pilot_attached_command(
                    &command.request,
                    attached_ledger.revision(),
                    language,
                ),
                None => EngineCommandResponse::error(
                    request_id,
                    raf_core::i18n::t("pilot.command.title", language),
                    raf_core::i18n::t("pilot.command.no_project", language),
                ),
            };
            any_changed |= response.changed;
            attached_host.respond(command, response);
            continue;
        }
        if command.request.name.starts_with("runtime.") {
            let node_graph = runtime
                .as_deref()
                .map(|runtime| runtime.node_graph().clone());
            if defer_headless_runtime(
                &command.request,
                project.as_deref(),
                scene,
                node_graph.as_ref(),
                settings,
                attached_ledger.revision(),
                language,
                command.responder(),
            ) {
                continue;
            }
            let response = execute_attached_runtime(
                &command.request,
                project.as_deref(),
                scene,
                node_graph.as_ref(),
                None,
                None,
                settings,
                game_runtime.as_deref_mut(),
                attached_ledger.revision(),
                language,
            );
            attached_host.respond(command, response);
            continue;
        }
        if is_project_settings_command(&command.request.name) {
            let response = match project.as_deref_mut() {
                Some(project) => execute_attached_project_settings(
                    &command.request,
                    project,
                    scene,
                    attached_ledger.revision(),
                ),
                None => EngineCommandResponse::error(
                    request_id,
                    "Project settings",
                    "No project is open in the attached editor.",
                ),
            };
            project_settings_changed |= response.changed;
            attached_host.respond(command, response);
            continue;
        }
        if is_attached_session_write_command(&command.request.name) {
            let response = execute_attached_session_write(
                &command.request,
                project.as_deref(),
                attached_ledger.revision(),
            );
            attached_host.respond(command, response);
            continue;
        }
        if is_asset_admin_command(&command.request.name) {
            let response = execute_attached_asset_admin(
                &command.request,
                project.as_deref(),
                scene,
                workbench.as_deref_mut(),
                attached_ledger.revision(),
            );
            any_changed |= response.changed;
            attached_host.respond(command, response);
            continue;
        }
        if command
            .request
            .name
            .trim_start_matches('/')
            .eq_ignore_ascii_case("project.open")
        {
            let path = command
                .request
                .params
                .get("path")
                .and_then(Value::as_str)
                .map(PathBuf::from);
            let Some(path) = path else {
                attached_host.respond(
                    command,
                    EngineCommandResponse::error(request_id, "Project open", "path is required."),
                );
                continue;
            };
            if !path.join("project.ron").is_file() {
                attached_host.respond(
                    command,
                    EngineCommandResponse::error(
                        request_id,
                        "Project open",
                        format!("No AuraRafi project was found at {}.", path.display()),
                    ),
                );
                continue;
            }
            let mut response = metadata_response(
                request_id,
                "Project open queued",
                vec![format!("Opening {}.", path.display())],
                serde_json::json!({
                    "queued": true,
                    "path": path,
                }),
                attached_ledger.revision(),
            );
            response.ok = true;
            attached_host.respond(command, response);
            open_project = Some(path);
            continue;
        }
        if command
            .request
            .name
            .trim_start_matches('/')
            .eq_ignore_ascii_case("project.close")
        {
            if !command.request.confirm {
                attached_host.respond(
                    command,
                    EngineCommandResponse::error(
                        request_id,
                        "Project close",
                        "project.close requires confirm=true.",
                    ),
                );
                continue;
            }
            if project.is_none() {
                attached_host.respond(
                    command,
                    EngineCommandResponse::error(
                        request_id,
                        "Project close",
                        "No project is open in the attached editor.",
                    ),
                );
                continue;
            }
            let mut response = metadata_response(
                request_id,
                "Project close queued",
                vec!["Closing the live project and returning to the hub.".to_string()],
                serde_json::json!({"queued": true, "closed": true}),
                attached_ledger.revision(),
            );
            response.ok = true;
            attached_host.respond(command, response);
            close_project = true;
            continue;
        }
        let selected = runtime
            .as_deref()
            .map(|runtime| runtime.game_viewport().selected.clone())
            .unwrap_or_default();
        if is_project_save_command(&command.request.name) {
            let response = execute_attached_project_save(
                &command.request,
                project.as_deref(),
                runtime.as_deref(),
                scene,
                electronics.as_mut(),
                attached_ledger,
                language,
                save_queue.as_ref(),
            );
            document_saved |= response.ok
                && response
                    .data
                    .get("saved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            attached_host.respond(command, response);
            continue;
        }
        if is_attached_session_activation_command(&command.request.name) {
            let revision = attached_ledger.revision();
            let (response, switch) = execute_attached_session_activation(
                &command.request,
                project.as_deref(),
                scene,
                runtime.as_deref_mut(),
                electronics,
                agents,
                workbench.as_deref_mut(),
                attached_ledger,
                revision,
            );
            if let Some(switch) = switch {
                attached_host
                    .update_session(Some(switch.session_id.0), Some(switch.session_name.clone()));
                session_switch = Some(switch);
                any_changed = true;
            }
            attached_host.respond(command, response);
            continue;
        }
        if is_viewport_capture_command(&command.request.name) {
            let response = execute_attached_viewport_capture(
                &command.request,
                runtime.as_deref_mut(),
                scene,
                project.as_deref(),
                &selected,
                attached_ledger.revision(),
                language,
            );
            attached_host.respond(command, response);
            continue;
        }
        if is_visual_review_command(&command.request.name) {
            let response = execute_attached_visual_review(
                &command.request,
                project.as_deref(),
                settings,
                attached_ledger.revision(),
                language,
            );
            attached_host.respond(command, response);
            continue;
        }
        if is_performance_command(&command.request.name) {
            let response = execute_attached_performance(
                &command.request,
                runtime.as_deref_mut(),
                project.as_deref(),
                scene,
                attached_ledger.revision(),
            );
            attached_host.respond(command, response);
            continue;
        }
        if is_gameplay_audit_command(&command.request.name) {
            let selection = SceneSelectionState {
                selected_node: selected.first().copied(),
                selected_nodes: selected.clone(),
            };
            let context = AgentObservationContext {
                scene,
                selection: &selection,
                project: project.as_deref(),
                assets: project_assets,
                active_session: "attached",
                revision: attached_ledger.revision(),
                catalog_pending,
                catalog_error,
            };
            // CLI/MCP keep the full audit payload: per-script reports are
            // included unless the caller explicitly opts out.
            let include_scripts = command
                .request
                .params
                .get("include_scripts")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let result = context.game_completion_audit(&serde_json::json!({
                "include_scripts": include_scripts
            }));
            let mut response = metadata_response(
                command.request.id,
                &result.summary,
                result.details.clone(),
                result.data.clone(),
                attached_ledger.revision(),
            );
            response.ok = result.ok;
            response.warnings = result.warnings;
            attached_host.respond(command, response);
            continue;
        }
        if is_task_command(&command.request.name) {
            let response = execute_attached_task(
                &command.request,
                workbench.as_deref_mut(),
                attached_ledger.revision(),
                language,
            );
            attached_host.respond(command, response);
            continue;
        }
        if command.request.name.starts_with("asset.") {
            let response = match workbench.as_deref_mut() {
                Some(workbench) => workbench.execute_asset_command(
                    &command.request,
                    project.as_deref(),
                    attached_ledger.revision(),
                ),
                None => EngineCommandResponse::error(
                    request_id,
                    "Assets unavailable",
                    "The native workbench is not ready",
                ),
            };
            attached_host.respond(command, response);
            continue;
        }
        let attached_revision = attached_ledger.revision();
        if let Some(mut response) = execute_attached_metadata(
            &command.request,
            project.as_deref(),
            scene,
            &selected,
            attached_ledger,
            attached_revision,
            project_assets,
            catalog_pending,
            catalog_error,
        ) {
            if matches!(
                command
                    .request
                    .name
                    .trim_start_matches('/')
                    .to_ascii_lowercase()
                    .as_str(),
                "engine.status" | "status"
            ) {
                response.data["graphics"] =
                    graphics_status(settings, project.as_deref(), scene, runtime.as_deref());
            }
            attached_host.respond(command, response);
            continue;
        }

        let Some(runtime) = runtime.as_deref_mut() else {
            attached_host.respond(
                command,
                EngineCommandResponse::error(
                    request_id,
                    "Editor unavailable",
                    "The native editor surface is not ready yet.",
                ),
            );
            continue;
        };

        if is_navigation_command(&command.request.name) {
            let response = execute_attached_navigation(
                &command.request,
                runtime,
                scene,
                attached_ledger.revision(),
            );
            attached_host.respond(command, response);
            continue;
        }

        if is_terrain_command(&command.request.name) {
            let response =
                execute_attached_terrain(&command.request, runtime, scene, attached_ledger);
            any_changed |= response.changed;
            attached_host.respond(command, response);
            continue;
        }

        if is_lighting_bake_command(&command.request.name) {
            let response = execute_attached_lighting_bake(
                &command.request,
                runtime,
                scene,
                project.as_deref(),
                attached_ledger.revision(),
            );
            attached_host.respond(command, response);
            continue;
        }

        if is_attached_undo_command(&command.request.name) {
            if project.is_none() {
                attached_host.respond(
                    command,
                    EngineCommandResponse::error(
                        request_id,
                        "No project is open",
                        "An attached undo token belongs to an open Game project.",
                    ),
                );
                continue;
            }
            let response = execute_attached_undo(&command.request, runtime, scene, attached_ledger);
            any_changed |= response.changed;
            if response.changed {
                runtime.graphics_mut().request_frame(
                    raf_render::api_graphic_basic::FrameInvalidation::DOCUMENT
                        | raf_render::api_graphic_basic::FrameInvalidation::UI,
                );
            }
            attached_host.respond(command, response);
            continue;
        }

        if is_editor_history_command(&command.request.name) {
            let normalized = command
                .request
                .name
                .trim_start_matches('/')
                .to_ascii_lowercase();
            let before = raf_core::agent_context::scene_fingerprint(scene);
            if normalized == "undo" {
                runtime.undo(scene);
            } else {
                runtime.redo(scene);
            }
            let after = raf_core::agent_context::scene_fingerprint(scene);
            let changed = before != after;
            if changed {
                attached_ledger.observe_document(crate::scene_history::scene_fingerprint(scene));
                runtime.graphics_mut().request_frame(
                    raf_render::api_graphic_basic::FrameInvalidation::DOCUMENT
                        | raf_render::api_graphic_basic::FrameInvalidation::UI,
                );
            }
            let revision = attached_ledger.revision();
            let mut response = metadata_response(
                command.request.id,
                if normalized == "undo" { "Undo" } else { "Redo" },
                vec![if changed {
                    format!("{normalized} applied to the document history.")
                } else {
                    format!("{normalized} had no document history entry to apply.")
                }],
                serde_json::json!({
                    "ok": true,
                    "history_action": normalized,
                    "changed": changed,
                    "revision": revision,
                }),
                revision,
            );
            response.changed = changed;
            any_changed |= changed;
            attached_host.respond(command, response);
            continue;
        }

        let mut game_before = None;
        let response = if project.is_none() {
            EngineCommandResponse::error(
                request_id,
                "No project is open",
                "Open a project before sending attached CLI/MCP authoring commands.",
            )
        } else if project.as_deref().is_some_and(|project| {
            project.project_type == raf_core::project::ProjectType::Electronics
        }) {
            let Some(editor) = electronics.as_mut() else {
                let response = EngineCommandResponse::error(
                    request_id,
                    "Electronics editor unavailable",
                    "The native Electronics document is not mounted yet.",
                );
                attached_host.respond(command, response);
                continue;
            };
            let executor = NativeElectronicsCommandExecutor { editor };
            let mut gateway = CommandGateway {
                executor,
                ledger: std::mem::take(attached_ledger),
            };
            let response = gateway.execute(command.request.clone());
            *attached_ledger = gateway.ledger;
            response
        } else {
            // One snapshot per game command feeds the editor history and the
            // attached undo token. The command gateway already reports whether
            // the graph changed, so no full-scene fingerprint is needed here.
            // A scene undo token cannot restore an asset on disk.
            let name = command
                .request
                .name
                .trim_start_matches('/')
                .to_ascii_lowercase();
            let file_only = matches!(
                name.as_str(),
                "particles.generate" | "particles.update" | "material.create"
            ) || (name == "game.material"
                && matches!(
                    command
                        .request
                        .params
                        .get("action")
                        .or_else(|| command.request.params.get("op"))
                        .and_then(serde_json::Value::as_str),
                    Some("create" | "create_from_texture" | "new")
                ));
            if !file_only && !command.request.dry_run {
                game_before = Some(scene.clone());
            }
            let current_selection = runtime.game_viewport().selected.clone();
            let mut selection = SceneSelectionState {
                selected_node: current_selection.first().copied(),
                selected_nodes: current_selection,
            };
            let executor = NativeGameCommandExecutor {
                scene,
                selection: &mut selection,
                viewport: runtime.game_viewport_mut(),
                assets_root: project.as_deref().map(|p| p.path.join("assets")),
            };
            let mut gateway = CommandGateway {
                executor,
                ledger: std::mem::take(attached_ledger),
            };
            let response = gateway.execute(command.request.clone());
            *attached_ledger = gateway.ledger;
            response
        };
        let mut response = response;
        if response.changed {
            if let (Some(transaction_id), Some(diff)) =
                (response.transaction_id, response.diff.clone())
            {
                attached_ledger.attach_diff(transaction_id, diff);
            }
            if let (Some(before), Some(transaction_id)) = (game_before, response.transaction_id) {
                if let Some(token) = runtime.record_attached_scene_change(
                    before,
                    scene,
                    attached_ledger.revision(),
                    response.changed,
                ) {
                    if attached_ledger.attach_undo_token(transaction_id, token) {
                        response.undo_token = Some(token);
                        response.undo_available = true;
                    }
                }
            }
        }
        any_changed |= response.changed;
        if response.changed {
            runtime.graphics_mut().request_frame(
                raf_render::api_graphic_basic::FrameInvalidation::DOCUMENT
                    | raf_render::api_graphic_basic::FrameInvalidation::UI,
            );
        }
        attached_host.respond(command, response);
    }
    attached_host.update_revision(attached_ledger.revision());
    AttachedPollResult {
        changed: any_changed,
        document_saved,
        project_settings_changed,
        open_project,
        close_project,
        session_switch,
        document_fingerprint: any_changed.then(|| crate::scene_history::scene_fingerprint(scene)),
    }
}
