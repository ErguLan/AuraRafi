//! Headless runtime captures of the attached boundary.
//!
//! A capture spawns the real player with a bounded frame count and reads
//! back its report. The worker owns the wait, the editor thread only
//! snapshots the inputs, and the wall-clock budget of the request decides
//! how long the player may run.

use super::*;

pub(super) fn runtime_capture_queue() -> Option<&'static Sender<HeadlessRuntimeJob>> {
    static QUEUE: OnceLock<Option<Sender<HeadlessRuntimeJob>>> = OnceLock::new();
    QUEUE
        .get_or_init(|| {
            let (sender, receiver) = mpsc::channel::<HeadlessRuntimeJob>();
            std::thread::Builder::new()
                .name("raf-runtime-capture".to_string())
                .spawn(move || {
                    while let Ok(job) = receiver.recv() {
                        let response = catch_unwind(AssertUnwindSafe(|| {
                            execute_attached_runtime(
                                &job.request,
                                Some(&job.project),
                                &job.scene,
                                job.node_graph.as_ref(),
                                job.session.as_ref(),
                                job.cancelled.as_deref(),
                                &job.settings,
                                None,
                                job.revision,
                                job.language,
                            )
                        }))
                        .unwrap_or_else(|_| {
                            EngineCommandResponse::error(
                                job.request.id,
                                "Runtime control",
                                "The headless runtime worker stopped unexpectedly.",
                            )
                        });
                        let _ = job.responder.send(response);
                    }
                })
                .ok()
                .map(|_| sender)
        })
        .as_ref()
}

/// Hands a headless play/capture to the runtime worker when the request can
/// run without live editor state. Returns false for previews, live play,
/// invalid domains and missing projects so the synchronous path can answer.
#[allow(clippy::too_many_arguments)]
pub(super) fn defer_headless_runtime(
    request: &EngineCommandRequest,
    project: Option<&Project>,
    scene: &SceneGraph,
    node_graph: Option<&raf_nodes::NodeGraph>,
    settings: &EngineSettings,
    revision: u64,
    language: Language,
    responder: Sender<EngineCommandResponse>,
) -> bool {
    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    let headless = match normalized.as_str() {
        "runtime.capture" => true,
        "runtime.play" | "runtime.resume" | "runtime.step" => {
            request
                .params
                .get("headless")
                .and_then(Value::as_bool)
                .unwrap_or(true)
                && request.confirm
                && !request.dry_run
        }
        _ => false,
    };
    if !headless || request.dry_run {
        return false;
    }
    let Some(project) = project else {
        return false;
    };
    if project.project_type != ProjectType::Game {
        return false;
    }
    let Some(queue) = runtime_capture_queue() else {
        return false;
    };
    queue
        .send(HeadlessRuntimeJob {
            request: request.clone(),
            project: project.clone(),
            scene: scene.clone(),
            node_graph: node_graph.cloned(),
            session: None,
            cancelled: None,
            settings: settings.clone(),
            revision,
            language,
            responder,
        })
        .is_ok()
}

impl Drop for RuntimeCaptureTicket {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

/// Queues a headless capture for the internal agent and returns immediately.
///
/// The ticket delivers this job's response without consulting the project's
/// shared latest-report index.
#[allow(clippy::too_many_arguments)]

pub(super) fn execute_attached_runtime(
    request: &EngineCommandRequest,
    project: Option<&Project>,
    scene: &SceneGraph,
    node_graph: Option<&raf_nodes::NodeGraph>,
    session: Option<&ProjectSession>,
    cancelled: Option<&AtomicBool>,
    settings: &EngineSettings,
    mut live: Option<&mut NativeRuntimeController>,
    revision: u64,
    _language: Language,
) -> EngineCommandResponse {
    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    match normalized.as_str() {
        "runtime.capture" => {
            let Some(project) = project else {
                return EngineCommandResponse::error(
                    request.id,
                    "Runtime capture",
                    "A Game project must be open for runtime.capture.",
                );
            };
            if project.project_type != ProjectType::Game {
                return EngineCommandResponse::error(
                    request.id,
                    "Runtime capture",
                    "runtime.capture is available only for Game projects.",
                );
            }
            if let Some(selected) = request.params.get("project").and_then(Value::as_str) {
                if !selected.trim().is_empty()
                    && selected
                        .trim()
                        .trim_end_matches(['/', '\\'])
                        .replace('\\', "/")
                        != project.path.to_string_lossy().replace('\\', "/")
                {
                    return EngineCommandResponse::error(
                        request.id,
                        "Runtime capture",
                        "runtime.capture operates on the attached project. The project parameter must match it or be omitted.",
                    );
                }
            }
            if request.dry_run {
                return metadata_response(
                    request.id,
                    "Runtime capture preview",
                    vec!["No player process was started.".to_string()],
                    json!({
                        "ok": true,
                        "preview": true,
                        "frames": request.params.get("frames").and_then(Value::as_u64).unwrap_or(1),
                    }),
                    revision,
                );
            }
            let identity = RuntimeCaptureIdentity {
                id: request.id,
                revision,
                session,
                cancelled,
            };
            match run_headless_capture(
                project,
                scene,
                node_graph,
                identity,
                settings,
                &request.params,
            ) {
                Ok(outcome) => {
                    let mut data = outcome.report.clone();
                    if let Some(object) = data.as_object_mut() {
                        object.insert(
                            "output_dir".into(),
                            Value::String(outcome.output_dir_uri.clone()),
                        );
                        object.insert(
                            "report_path".into(),
                            Value::String(outcome.report_uri.clone()),
                        );
                        object.insert("frames".into(), json!(outcome.frames.clone()));
                        object.insert("label".into(), json!(outcome.label.clone()));
                        object.insert("job_id".into(), json!(request.id.0.simple().to_string()));
                        object.insert("document_id".into(), json!(outcome.session_id.0));
                        object.insert("capture_revision".into(), json!(revision));
                        object.insert("width".into(), json!(outcome.width));
                        object.insert("height".into(), json!(outcome.height));
                        let hash = object
                            .get("last_frame_hash")
                            .cloned()
                            .unwrap_or(Value::Null);
                        object.insert("content_hash".into(), hash);
                    }
                    let mut response = metadata_response(
                        request.id,
                        "Runtime capture",
                        vec![
                            format!(
                                "{} frame(s) at {}x{}, {} fixed tick(s), camera_ready={}, backend={}.",
                                outcome.frame_count,
                                outcome.width,
                                outcome.height,
                                outcome.fixed_ticks,
                                outcome.camera_ready,
                                outcome.backend,
                            ),
                            format!(
                                "content hash: {} → {}",
                                outcome.first_frame_hash, outcome.last_frame_hash
                            ),
                            format!("Saved under {}.", outcome.output_dir_uri),
                        ],
                        data,
                        revision,
                    );
                    response.artifacts = outcome
                        .frames
                        .iter()
                        .enumerate()
                        .map(|(index, uri)| ArtifactRef {
                            id: format!("runtime-frame-{index}"),
                            kind: "image/png".to_string(),
                            uri: uri.clone(),
                            label: Some(
                                outcome
                                    .label
                                    .clone()
                                    .unwrap_or_else(|| "runtime_capture".to_string()),
                            ),
                        })
                        .collect();
                    response.metrics = json!({
                        "attached": true,
                        "observation": true,
                        "artifact": true,
                        "headless": true,
                        "frames": outcome.frame_count,
                    });
                    if response
                        .data
                        .pointer("/assertions/passed")
                        .and_then(Value::as_bool)
                        == Some(false)
                    {
                        response.warnings.push("Runtime assertions failed. Inspect assertions.checks in the capture report.".into());
                    }
                    response
                }
                Err(error) => EngineCommandResponse::error(request.id, "Runtime capture", error),
            }
        }
        "runtime.state" => {
            let Some(project) = project else {
                return EngineCommandResponse::error(
                    request.id,
                    "Runtime state",
                    "A Game project must be open for runtime.state.",
                );
            };
            let status = live
                .as_deref()
                .filter(|controller| controller.has_instances())
                .and_then(NativeRuntimeController::selected_status);
            let data = runtime_state_value_with(project, scene, status, &request.params);
            let source = data.get("source").and_then(Value::as_str).unwrap_or("none");
            let fixed_ticks = data.get("fixed_ticks").and_then(Value::as_u64).unwrap_or(0);
            let camera_ready = data
                .get("camera_ready")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let phase = data.get("phase").and_then(Value::as_str).unwrap_or("unknown");
            let error_count = data
                .get("script_errors")
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(0);
            metadata_response(
                request.id,
                "Runtime state",
                vec![format!(
                    "source={source}, phase={phase}, fixed_ticks={fixed_ticks}, camera_ready={camera_ready}, entities={}, script_errors={error_count}.",
                    data.get("entity_count").and_then(Value::as_u64).unwrap_or(0)
                )],
                data,
                revision,
            )
        }
        "runtime.play" | "runtime.resume" | "runtime.pause" | "runtime.step" | "runtime.stop" => {
            let action = match normalized.as_str() {
                "runtime.pause" => "pause",
                "runtime.step" => "step",
                "runtime.stop" => "stop",
                _ => "play",
            };
            if request.dry_run {
                return metadata_response(
                    request.id,
                    "Runtime control preview",
                    vec![format!(
                        "Would apply runtime.{action}; no process was started."
                    )],
                    json!({"ok": true, "preview": true, "action": action}),
                    revision,
                );
            }
            if !request.confirm {
                return EngineCommandResponse::error(
                    request.id,
                    "Runtime control",
                    format!(
                        "runtime.{action} requires confirm=true because it starts or controls runtime execution."
                    ),
                );
            }
            let Some(project) = project else {
                return EngineCommandResponse::error(
                    request.id,
                    "Runtime control",
                    "A Game project must be open for runtime control.",
                );
            };
            if project.project_type != ProjectType::Game {
                return EngineCommandResponse::error(
                    request.id,
                    "Runtime control",
                    "Runtime control is available only for Game projects.",
                );
            }
            let headless = request
                .params
                .get("headless")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let mut warnings = Vec::new();
            let mut live_applied = false;
            let mut live_error = None;
            if !headless {
                if let Some(controller) = live.as_deref_mut() {
                    if controller.has_instances() {
                        let control = match action {
                            "pause" => Some(RuntimeControl::Pause),
                            "step" => Some(RuntimeControl::Step),
                            "stop" => Some(RuntimeControl::Stop),
                            _ => Some(RuntimeControl::Resume),
                        };
                        if let Some(control) = control {
                            match controller.control(control) {
                                Ok(()) => live_applied = true,
                                Err(error) => live_error = Some(error),
                            }
                        }
                    }
                }
                if !live_applied && live_error.is_none() {
                    if matches!(action, "play" | "step") {
                        warnings.push(
                            "No live editor runtime is active; a bounded headless player run was used instead."
                                .to_string(),
                        );
                    } else {
                        return EngineCommandResponse::error(
                            request.id,
                            "Runtime control",
                            "No live editor runtime is active for pause or stop. Start one with runtime.play, or set headless=true for a bounded capture.",
                        );
                    }
                }
            }
            if let Some(error) = live_error {
                return EngineCommandResponse::error(request.id, "Runtime control", error);
            }
            if live_applied {
                let status = live
                    .as_deref()
                    .and_then(NativeRuntimeController::selected_status);
                let data = runtime_state_value(project, scene, status);
                let phase = data
                    .get("phase")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                let mut response = metadata_response(
                    request.id,
                    "Runtime control",
                    vec![format!("Live runtime.{action} applied; phase={phase}.")],
                    json!({
                        "ok": true,
                        "action": action,
                        "mode": "live",
                        "applied": true,
                        "state": data,
                    }),
                    revision,
                );
                response.metrics = json!({"attached": true, "runtime": true, "live": true});
                return response;
            }
            if matches!(action, "pause" | "stop") {
                let status = live
                    .as_deref()
                    .and_then(NativeRuntimeController::selected_status);
                let data = runtime_state_value(project, scene, status);
                warnings.push(
                    "Headless execution is bounded; there is no persistent process to pause or stop."
                        .to_string(),
                );
                let mut response = metadata_response(
                    request.id,
                    "Runtime control",
                    vec![format!(
                        "runtime.{action} has no persistent headless process to control."
                    )],
                    json!({
                        "ok": true,
                        "action": action,
                        "mode": "headless",
                        "applied": false,
                        "state": data,
                    }),
                    revision,
                );
                response.warnings = warnings;
                return response;
            }
            let mut params = request.params.clone();
            if params.get("frames").is_none() {
                params["frames"] = json!(if action == "step" { 1 } else { 30 });
            }
            let identity = RuntimeCaptureIdentity {
                id: request.id,
                revision,
                session,
                cancelled,
            };
            match run_headless_capture(project, scene, node_graph, identity, settings, &params) {
                Ok(outcome) => {
                    let mut data = outcome.report.clone();
                    if let Some(object) = data.as_object_mut() {
                        object.insert(
                            "output_dir".into(),
                            Value::String(outcome.output_dir_uri.clone()),
                        );
                        object.insert("frames".into(), json!(outcome.frames.clone()));
                        object.insert("mode".into(), Value::String("headless".into()));
                        object.insert("action".into(), Value::String(action.into()));
                        object.insert("applied".into(), Value::Bool(true));
                    }
                    let mut response = metadata_response(
                        request.id,
                        "Runtime control",
                        vec![format!(
                            "Headless runtime.{action} executed {} frame(s); {} fixed tick(s), camera_ready={}.",
                            outcome.frame_count, outcome.fixed_ticks, outcome.camera_ready
                        )],
                        data,
                        revision,
                    );
                    response.warnings = warnings;
                    response.artifacts = outcome
                        .frames
                        .iter()
                        .enumerate()
                        .map(|(index, uri)| ArtifactRef {
                            id: format!("runtime-frame-{index}"),
                            kind: "image/png".to_string(),
                            uri: uri.clone(),
                            label: Some("runtime_control".to_string()),
                        })
                        .collect();
                    response.metrics = json!({
                        "attached": true,
                        "runtime": true,
                        "headless": true,
                        "frames": outcome.frame_count,
                    });
                    response
                }
                Err(error) => EngineCommandResponse::error(request.id, "Runtime control", error),
            }
        }
        other => EngineCommandResponse::error(
            request.id,
            "Runtime",
            format!("Unknown attached runtime command '{other}'."),
        ),
    }
}

/// Runs the real `aurarafi-player --headless` capture path for one bounded,
/// deterministic session. The live authoring scene is snapshotted; Play never
/// writes runtime changes back into the project document.
pub(super) fn run_headless_capture(
    project: &Project,
    scene: &SceneGraph,
    node_graph: Option<&raf_nodes::NodeGraph>,
    identity: RuntimeCaptureIdentity<'_>,
    settings: &EngineSettings,
    params: &Value,
) -> Result<RuntimeCaptureOutcome, String> {
    if capture_cancelled(identity.cancelled) {
        return Err("Runtime capture cancelled.".into());
    }
    let checks = RuntimeCaptureChecks::parse(params)?;
    if project.project_type != ProjectType::Game {
        return Err("Headless runtime capture is available only for Game projects.".to_string());
    }
    let frames = parse_optional_u32(params, "frames")?.unwrap_or(1);
    if frames == 0 || frames > 100_000 {
        return Err("frames must be between 1 and 100000.".to_string());
    }
    let (width, height) = capture_size(params)?;
    if width == 0 || height == 0 || width > 3840 || height > 2160 {
        return Err("width and height must be between 1 and 3840x2160.".to_string());
    }
    let fixed_hz = parse_optional_u32(params, "fixed_hz")?
        .unwrap_or(project.settings.runtime.fixed_hz.clamp(15, 120));
    if !(15..=120).contains(&fixed_hz) {
        return Err("fixed_hz must be between 15 and 120.".to_string());
    }
    let label = params
        .get("label")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .map(str::to_string);
    let output_relative = params
        .get("out")
        .or_else(|| params.get("output"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .replace('\\', "/")
                .trim_start_matches("./")
                .to_string()
        })
        .unwrap_or_else(|| {
            format!(
                ".aura_rafi/agent_artifacts/runtime-{}",
                uuid::Uuid::new_v4().simple()
            )
        });
    let output_dir =
        raf_core::project_store::confined_path(&project.path, Path::new(&output_relative))
            .map_err(|_| {
                "out must be a project-relative directory without '.' or '..' components."
                    .to_string()
            })?;
    std::fs::create_dir_all(&output_dir)
        .map_err(|error| format!("runtime capture directory: {error}"))?;

    let session = resolve_capture_session(project, identity.session, params)?;
    let presentation = session.presentation;
    if let Some(issue) = presentation.camera_issue(scene, &project.settings) {
        let mut message = issue.message(settings.language);
        if let Some(detail) = issue.detail() {
            message.push_str(": ");
            message.push_str(&detail);
        }
        return Err(format!(
            "Runtime capture preflight failed: {message} ({})",
            issue.code()
        ));
    }
    let mut capture_project_settings = presentation.project_settings(&project.settings);
    // The session owns its camera; the project-wide camera is only the
    // default for sessions that never bound one.
    session.apply_camera(&mut capture_project_settings);
    let manifest_node_graph = match node_graph {
        Some(graph) => Some(graph.clone()),
        None => read_session_node_graph(project, &session)?,
    };
    let mut host_settings = RuntimeHostSettings::from_engine(settings);
    host_settings.language = settings.language;
    let manifest = RuntimeManifest {
        project_id: project.id,
        session_id: Some(session.id.0),
        presentation,
        development_slot: 0,
        save_root_grant: settings.runtime_save_roots.get(&project.id).cloned(),
        node_graph: manifest_node_graph,
        protocol: 1,
        instance: uuid::Uuid::new_v4(),
        project_root: project.path.clone(),
        project_name: project.name.clone(),
        ui_document_file: Some(session.ui_document_file.clone()),
        scene: scene.clone(),
        project_settings: capture_project_settings,
        host_settings,
    };
    let manifest_path = output_dir.join("runtime.ron");
    manifest.write(&manifest_path)?;

    let input_path = write_capture_input(project, &output_dir, params)?;
    let report_path = output_dir.join("report.json");
    let stdout_path = output_dir.join("player.stdout.log");
    let stderr_path = output_dir.join("player.stderr.log");
    let player = headless_player_executable()?;
    let mut command = Command::new(&player);
    command
        .arg("--headless")
        .arg("--manifest")
        .arg(&manifest_path)
        .arg("--frames")
        .arg(frames.to_string())
        .arg("--size")
        .arg(format!("{width}x{height}"))
        .arg("--out")
        .arg(&output_dir)
        .arg("--report")
        .arg(&report_path)
        .arg("--fixed-hz")
        .arg(fixed_hz.to_string())
        .arg("--observe-detail")
        .arg(
            params
                .get("detail")
                .and_then(Value::as_str)
                .unwrap_or("full"),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::from(
            std::fs::File::create(&stdout_path)
                .map_err(|error| format!("runtime stdout log: {error}"))?,
        ))
        .stderr(Stdio::from(
            std::fs::File::create(&stderr_path)
                .map_err(|error| format!("runtime stderr log: {error}"))?,
        ));
    if let Some(input_path) = &input_path {
        command.arg("--input").arg(input_path);
    }
    if let Some(query) = params
        .get("query")
        .or_else(|| params.get("entity"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        command.arg("--observe-query").arg(query);
    }
    if let Some(limit) = params.get("entity_limit").and_then(Value::as_u64) {
        command.arg("--entity-limit").arg(limit.to_string());
    }
    if let Some(limit) = params.get("variable_limit").and_then(Value::as_u64) {
        command.arg("--variable-limit").arg(limit.to_string());
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    run_player_with_timeout(
        &mut command,
        &stdout_path,
        &stderr_path,
        capture_timeout(params, frames)?,
        identity.cancelled,
    )?;
    if capture_cancelled(identity.cancelled) {
        return Err("Runtime capture cancelled.".into());
    }

    let report_bytes = std::fs::read(&report_path).map_err(|error| {
        format!(
            "The headless player exited without a readable report ({error}). {}",
            player_log_tail(&stdout_path, &stderr_path)
        )
    })?;
    let mut report: Value = serde_json::from_slice(&report_bytes)
        .map_err(|error| format!("The headless report is not valid JSON: {error}"))?;
    if !report.is_object() {
        return Err("The headless report must be a JSON object.".into());
    }
    if let Some(verdict) = checks.evaluate(&report) {
        report["assertions"] = verdict;
    }
    let mut frame_paths = std::fs::read_dir(&output_dir)
        .map_err(|error| format!("runtime capture output: {error}"))?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let index = name
                .strip_prefix("frame_")?
                .strip_suffix(".png")?
                .parse::<u32>()
                .ok()?;
            (index < frames).then(|| (index, entry.path()))
        })
        .collect::<Vec<_>>();
    frame_paths.sort_by_key(|(index, _)| *index);
    if frame_paths.is_empty() {
        return Err(format!(
            "The headless player produced no PNG frames. {}",
            player_log_tail(&stdout_path, &stderr_path)
        ));
    }
    let frames_uri = frame_paths
        .iter()
        .take(frames as usize)
        .map(|(_, path)| project_relative_uri(&project.path, path))
        .collect::<Vec<_>>();
    let report_uri = project_relative_uri(&project.path, &report_path);
    let output_dir_uri = project_relative_uri(&project.path, &output_dir);
    let backend = report
        .get("backend")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let fixed_ticks = report
        .get("fixed_ticks")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let camera_ready = report
        .get("camera_ready")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let first_frame_hash = report
        .get("first_frame_hash")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let last_frame_hash = report
        .get("last_frame_hash")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let created_at = chrono::Utc::now().to_rfc3339();
    let last = json!({
        "protocol": "aurarafi.runtime.last/1",
        "project_id": project.id,
        "document_id": session.id.0,
        "capture_revision": identity.revision,
        "job_id": identity.id.0.simple().to_string(),
        "label": label.clone(),
        "created_at": created_at,
        "output_dir": output_dir_uri.clone(),
        "report_path": report_uri.clone(),
        "input_path": input_path.as_deref().map(|path| project_relative_uri(&project.path, path)),
        "frames": frames_uri.clone(),
        "report": report,
    });
    let last_bytes = serde_json::to_vec_pretty(&last)
        .map_err(|error| format!("runtime last report: {error}"))?;
    let last_path = project
        .path
        .join(".aura_rafi/agent_artifacts/runtime-last.json");
    raf_core::project_store::write_atomic(&output_dir.join("capture-receipt.json"), &last_bytes)?;
    raf_core::project_store::write_atomic(&last_path, &last_bytes)?;

    Ok(RuntimeCaptureOutcome {
        session_id: session.id,
        report: last["report"].clone(),
        report_uri,
        output_dir_uri,
        frames: frames_uri,
        frame_count: frames,
        width,
        height,
        fixed_ticks,
        camera_ready,
        backend,
        first_frame_hash,
        last_frame_hash,
        label,
    })
}

fn resolve_capture_session(
    project: &Project,
    attached: Option<&ProjectSession>,
    params: &Value,
) -> Result<ProjectSession, String> {
    let Some(requested) = params
        .get("session")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return match attached {
            Some(session) => Ok(session.clone()),
            None => runtime_capture_session(project),
        };
    };
    let registry = ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
    registry
        .sessions
        .iter()
        .find(|session| {
            session.name.eq_ignore_ascii_case(requested)
                || session.id.0.to_string().eq_ignore_ascii_case(requested)
        })
        .cloned()
        .ok_or_else(|| format!("runtime capture session '{requested}' was not found."))
}

fn capture_timeout(params: &Value, frames: u32) -> Result<Duration, String> {
    if let Some(seconds) = params.get("timeout_seconds").and_then(Value::as_u64) {
        if !(30..=7200).contains(&seconds) {
            return Err("timeout_seconds must be between 30 and 7200.".to_string());
        }
        return Ok(Duration::from_secs(seconds));
    }
    let scaled = u64::from(frames).saturating_mul(2).max(120);
    Ok(Duration::from_secs(scaled.min(7200)))
}

fn filter_gameplay_report(mut gameplay: Value, params: &Value) -> Value {
    let Some(object) = gameplay.as_object_mut() else {
        return gameplay;
    };
    let query = params
        .get("query")
        .or_else(|| params.get("entity"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase());
    let detail = params
        .get("detail")
        .and_then(Value::as_str)
        .unwrap_or("full");
    if let Some(query) = query.as_deref() {
        if let Some(entities) = object.get_mut("entities").and_then(Value::as_array_mut) {
            entities.retain(|entity| {
                entity
                    .get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|name| name.to_ascii_lowercase().contains(query))
                    || entity
                        .get("label")
                        .and_then(Value::as_str)
                        .is_some_and(|label| label.to_ascii_lowercase().contains(query))
            });
        }
        if let Some(variables) = object.get_mut("variables").and_then(Value::as_array_mut) {
            variables.retain(|variable| {
                variable
                    .get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|name| name.to_ascii_lowercase().contains(query))
            });
        }
    }
    if detail.eq_ignore_ascii_case("compact") {
        if let Some(entities) = object.get_mut("entities").and_then(Value::as_array_mut) {
            entities.truncate(32);
        }
        if let Some(variables) = object.get_mut("variables").and_then(Value::as_array_mut) {
            variables.truncate(64);
        }
        object.insert("detail".to_string(), json!("compact"));
    }
    if object.get("entities_truncated").and_then(Value::as_bool) == Some(true)
        && !detail.eq_ignore_ascii_case("compact")
    {
        object.insert(
            "observation_note".to_string(),
            json!("This stored report was captured with a compact sample. Recapture with detail=full to observe every entity and variable."),
        );
    }
    gameplay
}

pub(super) fn runtime_capture_session(project: &Project) -> Result<ProjectSession, String> {
    let registry = ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
    if let Some(id) = project.settings.runtime.startup_session {
        return registry
            .sessions
            .iter()
            .find(|session| session.id == SessionId(id))
            .cloned()
            .ok_or_else(|| "configured runtime startup session no longer exists".to_string());
    }
    registry
        .active()
        .cloned()
        .ok_or_else(|| "project has no active session".to_string())
}

pub(super) fn read_session_node_graph(
    project: &Project,
    session: &ProjectSession,
) -> Result<Option<raf_nodes::NodeGraph>, String> {
    let path = session.path(&project.path, &session.nodes_file);
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = std::fs::read(&path).map_err(|error| format!("runtime node graph: {error}"))?;
    if bytes.len() > 1024 * 1024 {
        return Err("Runtime node graph exceeds 1 MiB.".to_string());
    }
    ron::de::from_bytes(&bytes)
        .map(Some)
        .map_err(|error| format!("runtime node graph: {error}"))
}

pub(super) fn capture_size(params: &Value) -> Result<(u32, u32), String> {
    if let Some(value) = params.get("size").and_then(Value::as_str) {
        let (width, height) = value
            .split_once('x')
            .or_else(|| value.split_once('X'))
            .ok_or_else(|| "size must use WIDTHxHEIGHT, for example 640x360.".to_string())?;
        let width = width
            .trim()
            .parse::<u32>()
            .map_err(|_| "size width must be an integer.".to_string())?;
        let height = height
            .trim()
            .parse::<u32>()
            .map_err(|_| "size height must be an integer.".to_string())?;
        return Ok((width, height));
    }
    let width = parse_optional_u32(params, "width")?.unwrap_or(640);
    let height = parse_optional_u32(params, "height")?.unwrap_or(360);
    Ok((width, height))
}

pub(super) fn parse_optional_u32(params: &Value, key: &str) -> Result<Option<u32>, String> {
    let Some(value) = params.get(key) else {
        return Ok(None);
    };
    value
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .map(Some)
        .ok_or_else(|| format!("{key} must be a non-negative integer."))
}

pub(super) fn write_capture_input(
    project: &Project,
    output_dir: &Path,
    params: &Value,
) -> Result<Option<PathBuf>, String> {
    if let Some(path) = params.get("input_file").and_then(Value::as_str) {
        return snapshot_capture_input(project, output_dir, path).map(Some);
    }
    let Some(input) = params.get("input") else {
        return Ok(None);
    };
    let frames = match input {
        Value::String(text) if text.trim_start().starts_with('[') || text.trim_start().starts_with('{') => {
            serde_json::from_str::<Value>(text)
                .map_err(|error| format!("input is not valid JSON: {error}"))?
        }
        Value::String(path) => return snapshot_capture_input(project, output_dir, path).map(Some),
        Value::Array(_) => input.clone(),
        Value::Object(object) if object.get("frames").is_some_and(Value::is_array) => {
            object["frames"].clone()
        }
        Value::Object(_) => Value::Array(vec![input.clone()]),
        _ => {
            return Err(
                "input must be a JSON frame array, an object with frames, or a project-relative file path."
                    .to_string(),
            )
        }
    };
    let frames = match frames {
        Value::Array(frames) => frames,
        _ => return Err("input.frames must be an array.".to_string()),
    };
    if frames.len() > 100_000 {
        return Err("input exceeds 100000 frames.".to_string());
    }
    let bytes = serde_json::to_vec_pretty(&Value::Array(frames))
        .map_err(|error| format!("input frames: {error}"))?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err("input frames exceed the 4 MiB headless limit.".to_string());
    }
    let path = output_dir.join("input.json");
    std::fs::write(&path, bytes).map_err(|error| format!("input frames: {error}"))?;
    Ok(Some(path))
}

pub(super) fn snapshot_capture_input(
    project: &Project,
    output_dir: &Path,
    path: &str,
) -> Result<PathBuf, String> {
    const MAX_INPUT_BYTES: u64 = 4 * 1024 * 1024;
    let source = resolve_capture_input_path(project, path)?;
    let mut bytes = Vec::new();
    std::fs::File::open(source)
        .and_then(|file| file.take(MAX_INPUT_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("Read capture input: {error}"))?;
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err("Input exceeds the 4 MiB headless limit.".into());
    }
    let target = output_dir.join("runtime-input-tape.json");
    raf_core::project_store::write_atomic(&target, &bytes)?;
    Ok(target)
}

pub(super) fn resolve_capture_input_path(project: &Project, raw: &str) -> Result<PathBuf, String> {
    let relative = raw.trim().replace('\\', "/");
    let path = raf_core::project_store::confined_path(&project.path, Path::new(&relative))
        .map_err(|_| "input path must be project-relative.".to_string())?;
    if !path.is_file() {
        return Err(format!(
            "input file '{relative}' was not found in the project."
        ));
    }
    Ok(path)
}

pub(super) fn headless_player_executable() -> Result<PathBuf, String> {
    if let Some(raw) = std::env::var_os("AURARAFI_PLAYER") {
        let path = PathBuf::from(raw);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!(
            "AURARAFI_PLAYER does not point to a file: {}",
            path.display()
        ));
    }
    let editor =
        std::env::current_exe().map_err(|error| format!("resolve editor executable: {error}"))?;
    let player = resolve_player_executable(&editor);
    if player.kind == PlayerExecutableKind::Dedicated && player.path.is_file() {
        let _ = crate::native_runtime_log::dedicated_player_is_older_than_editor(&editor, &player.path);
        Ok(player.path)
    } else {
        Err(format!(
            "aurarafi-player was not found beside the editor ({}). Looked for aurarafi-player next to the editor, in the working directory and in target_gnu/debug|release. Build the player binary or set AURARAFI_PLAYER.",
            editor.display()
        ))
    }
}

pub(super) fn run_player_with_timeout(
    command: &mut Command,
    stdout_path: &Path,
    stderr_path: &Path,
    timeout: Duration,
    cancelled: Option<&AtomicBool>,
) -> Result<(), String> {
    let mut child = command
        .spawn()
        .map_err(|error| format!("start aurarafi-player: {error}"))?;
    let deadline = Instant::now() + timeout;
    let mut last_log_probe = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                return Err(format!(
                    "aurarafi-player exited with {status}. {}",
                    player_log_tail(stdout_path, stderr_path)
                ))
            }
            Ok(None) => {
                if capture_cancelled(cancelled) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("Runtime capture cancelled.".into());
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "aurarafi-player did not finish within {} seconds. {}",
                        timeout.as_secs(),
                        player_log_tail(stdout_path, stderr_path)
                    ));
                }
                // A native player can log a fatal composition error and still
                // linger in its present/shutdown path. Detect that from the
                // bounded log tail instead of holding the editor for the full
                // two-minute timeout.
                if last_log_probe.elapsed() >= Duration::from_millis(500) {
                    last_log_probe = Instant::now();
                    if let Some(tail) = player_log_fatal(stdout_path, stderr_path) {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(format!("aurarafi-player reported a fatal error: {tail}"));
                    }
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("aurarafi-player wait failed: {error}"));
            }
        }
    }
}

pub(super) fn capture_cancelled(cancelled: Option<&AtomicBool>) -> bool {
    cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

pub(super) fn player_log_fatal(stdout_path: &Path, stderr_path: &Path) -> Option<String> {
    let tail = player_log_tail(stdout_path, stderr_path);
    let lower = tail.to_ascii_lowercase();
    if lower.contains("player stopped with an error")
        || lower.contains("native editor composition failed")
        || lower.contains("panicked at")
        || lower.contains("thread 'main' panicked")
    {
        Some(tail)
    } else {
        None
    }
}

pub(super) fn player_log_tail(stdout_path: &Path, stderr_path: &Path) -> String {
    let stdout = read_bounded_tail(stdout_path, 4 * 1024);
    let stderr = read_bounded_tail(stderr_path, 4 * 1024);
    let mut tail = String::new();
    if !stdout.trim().is_empty() {
        tail.push_str("stdout: ");
        tail.push_str(stdout.trim());
        tail.push(' ');
    }
    if !stderr.trim().is_empty() {
        tail.push_str("stderr: ");
        tail.push_str(stderr.trim());
    }
    if tail.chars().count() > 2048 {
        tail = tail.chars().take(2048).collect();
    }
    tail
}

pub(super) fn project_relative_uri(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

pub(super) fn active_camera_value(project: &Project, scene: &SceneGraph) -> Value {
    let Some(uuid) = project.settings.runtime.active_camera else {
        return Value::Null;
    };
    let Some((id, node)) = scene.iter().find(|(_, node)| node.uuid == uuid) else {
        return json!({"uuid": uuid, "exists": false});
    };
    json!({
        "id": id.0,
        "uuid": node.uuid,
        "name": node.name,
        "exists": true,
        "has_camera_component": node.game_camera.is_some(),
    })
}

pub(crate) fn submit_headless_capture(
    project: &Project,
    scene: &SceneGraph,
    node_graph: Option<&raf_nodes::NodeGraph>,
    session: Option<&ProjectSession>,
    settings: &EngineSettings,
    revision: u64,
    mut params: Value,
) -> Result<RuntimeCaptureTicket, String> {
    if project.project_type != ProjectType::Game {
        return Err("Headless runtime capture is available only for Game projects.".to_string());
    }
    if !params.is_object() {
        return Err("Runtime capture arguments must be a JSON object.".into());
    }
    let mut request =
        EngineCommandRequest::new("runtime.capture", Value::Null, CommandSource::Agent);
    let job_id = request.id.0.simple().to_string();
    let output_root = params
        .get("out")
        .or_else(|| params.get("output"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(".aura_rafi/agent_artifacts");
    let output_dir = format!(
        "{}/runtime-{job_id}",
        output_root.replace('\\', "/").trim_end_matches('/')
    );
    params["out"] = json!(output_dir);
    request.params = params;
    let Some(queue) = runtime_capture_queue() else {
        return Err("The headless runtime worker is unavailable.".to_string());
    };
    let (responder, receiver) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    queue
        .send(HeadlessRuntimeJob {
            request,
            project: project.clone(),
            scene: scene.clone(),
            node_graph: node_graph.cloned(),
            session: session.cloned(),
            cancelled: Some(cancelled.clone()),
            settings: settings.clone(),
            revision,
            language: settings.language,
            responder,
        })
        .map_err(|_| "The headless runtime worker stopped unexpectedly.".to_string())?;
    Ok(RuntimeCaptureTicket {
        job_id,
        output_dir,
        receiver,
        cancelled,
    })
}

pub(crate) fn read_last_runtime_report(project: &Project) -> Option<Value> {
    let path = project
        .path
        .join(".aura_rafi/agent_artifacts/runtime-last.json");
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > 1024 * 1024 {
        return None;
    }
    serde_json::from_slice::<Value>(&bytes).ok()
}

/// Compact runtime snapshot shared by attached `runtime.state` and the Agent
/// runtime tool. A live status wins; otherwise the newest headless report is
/// used without starting a process.
pub(crate) fn runtime_state_value(
    project: &Project,
    scene: &SceneGraph,
    status: Option<&RuntimeStatus>,
) -> Value {
    runtime_state_value_with(project, scene, status, &Value::Null)
}

pub(crate) fn runtime_state_value_with(
    project: &Project,
    scene: &SceneGraph,
    status: Option<&RuntimeStatus>,
    params: &Value,
) -> Value {
    let last = read_last_runtime_report(project);
    let last_report = last
        .as_ref()
        .and_then(|value| value.get("report"))
        .cloned()
        .unwrap_or(Value::Null);
    let last_report_path = last
        .as_ref()
        .and_then(|value| value.get("report_path"))
        .cloned()
        .unwrap_or(Value::Null);
    let fixed_ticks = status
        .map(|status| status.fixed_ticks)
        .or_else(|| last_report.get("fixed_ticks").and_then(Value::as_u64))
        .unwrap_or(0);
    let camera_ready = status
        .map(|status| status.camera_ready)
        .or_else(|| last_report.get("camera_ready").and_then(Value::as_bool))
        .unwrap_or(false);
    let phase = status
        .map(|status| format!("{:?}", status.phase))
        .or_else(|| {
            last_report
                .get("phase")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| "not_started".to_string());
    let mut script_errors = Vec::new();
    if let Some(error) = status.and_then(|status| status.last_error.clone()) {
        script_errors.push(error);
    }
    if let Some(diagnostics) = last_report.get("diagnostics").and_then(Value::as_array) {
        for diagnostic in diagnostics.iter().filter_map(Value::as_str) {
            let lower = diagnostic.to_ascii_lowercase();
            if lower.starts_with("error:")
                || lower.contains(" error:")
                || lower.starts_with("panic")
            {
                script_errors.push(diagnostic.to_string());
            }
            if script_errors.len() >= 16 {
                break;
            }
        }
    }
    script_errors.truncate(16);
    let active_camera = active_camera_value(project, scene);
    let source = if status.is_some() {
        "live"
    } else if !last_report.is_null() {
        "headless"
    } else {
        "none"
    };
    let gameplay = filter_gameplay_report(
        last_report.get("gameplay").cloned().unwrap_or(Value::Null),
        params,
    );
    json!({
        "ok": true,
        "source": source,
        "project_id": project.id,
        "project_name": project.name,
        "phase": phase,
        "fixed_ticks": fixed_ticks,
        "elapsed_seconds": status.map(|status| status.elapsed_seconds).unwrap_or(0.0),
        "script_instances": status.map(|status| status.script_instances).unwrap_or(0),
        "entity_count": scene.all_live_ids().len(),
        "active_camera": active_camera,
        "view_mode": project.settings.runtime.view_mode.slug(),
        "camera_2d_issue": raf_core::runtime_config::two_d_camera_issue(
            scene,
            &project.settings.runtime,
        )
        .map(|issue| json!({
            "code": issue.code(),
            "detail": issue.detail(),
        })),
        "script_errors": script_errors,
        "camera_ready": camera_ready,
        "budget": {
            "fixed_hz": project.settings.runtime.fixed_hz,
            "script_budget_ms": project.settings.runtime.script_budget_ms,
            "script_operation_limit": project.settings.runtime.script_operation_limit,
            "max_entities": project.settings.runtime.max_entities,
            "physics": project.settings.enable_physics,
            "audio": project.settings.enable_audio,
        },
        "backend": status
            .map(|_| Value::Null)
            .unwrap_or_else(|| last_report.get("backend").cloned().unwrap_or(Value::Null)),
        "last_report_path": last_report_path,
        "gameplay": gameplay,
        "last_report": last_report,
    })
}

pub(crate) struct RuntimeCaptureTicket {
    pub job_id: String,
    pub output_dir: String,
    pub receiver: mpsc::Receiver<EngineCommandResponse>,
    cancelled: Arc<AtomicBool>,
}

pub(crate) struct RuntimeCaptureOutcome {
    pub session_id: SessionId,
    pub report: Value,
    pub report_uri: String,
    pub output_dir_uri: String,
    pub frames: Vec<String>,
    pub frame_count: u32,
    pub width: u32,
    pub height: u32,
    pub fixed_ticks: u64,
    pub camera_ready: bool,
    pub backend: String,
    pub first_frame_hash: String,
    pub last_frame_hash: String,
    pub label: Option<String>,
}
