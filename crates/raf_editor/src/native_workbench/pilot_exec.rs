//! Pilot tool-call execution bound to the live editor world.
//!
//! Every call maps to one real host action: a catalog command through the
//! shared gateway, ephemeral Guide annotations, or a bounded Play input
//! horizon. Unknown tools and invalid arguments receive explicit failed
//! receipts; nothing is silently dropped.

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use raf_ai::agent_runtime::AgentToolResult;
use raf_ai::pilot::studio::StudioPlan;
use raf_ai::pilot::{
    PilotMode, PilotRisk, PilotToolRequest, TOOL_PILOT_COMMAND, TOOL_PILOT_GUIDE,
    TOOL_PILOT_PLAY_INPUT, TOOL_PILOT_QUERY, TOOL_PILOT_STUDIO, PILOT_MAX_GUIDE_ANNOTATIONS,
    PILOT_MAX_PLAY_HORIZON_TICKS,
};
use raf_core::scene::SceneGraph;
use serde_json::{json, Value};

use super::pilot::PilotPollContext;
use crate::agent_scene_capture::{capture_scene_angle, SceneCaptureRequest};
use crate::commands::catalog::CommandCatalog;
use crate::commands::game::GameViewportPort;
use crate::pilot_controller::{PilotWorkbench, StudioTransition};
use crate::pilot_play::{play_key, pointer_button, PilotPlayStatus, PlayInputSpec, PlayKey};
use crate::pilot_presence::PresenceAnchor;
use crate::pilot_world::{
    entity_world_center_extent, execute_pilot_command, resolve_entity_target, short_caption,
    PilotWorldCtx,
};

pub(super) struct PilotToolRun {
    pub result: AgentToolResult,
    pub risk: PilotRisk,
    pub command_name: String,
    pub scene_changed: bool,
    pub anchor: PresenceAnchor,
    pub anchor_label: String,
    pub caption: String,
    pub camera_world: Option<([f32; 3], f32)>,
    pub input_chips: Vec<String>,
    pub studio_transition: Option<StudioTransition>,
}

impl PilotToolRun {
    fn failure(command: &str, risk: PilotRisk, summary: impl Into<String>, code: &str) -> Self {
        let summary = summary.into();
        let mut result = AgentToolResult::success(summary.clone(), json!({}));
        result.ok = false;
        result.data = json!({"error": {"code": code, "message": summary}});
        Self {
            result,
            risk,
            command_name: command.to_string(),
            scene_changed: false,
            anchor: PresenceAnchor::None,
            anchor_label: String::new(),
            caption: String::new(),
            camera_world: None,
            input_chips: Vec::new(),
            studio_transition: None,
        }
    }
}

/// Host-side risk precheck for a pilot_command before it is auto-executed or
/// placed in the hold gate. Invalid calls return None and fail immediately
/// without a hold (they cannot mutate anything).
pub(super) fn pilot_command_hold_precheck(
    request: &PilotToolRequest,
    catalog: &CommandCatalog,
    scene: &SceneGraph,
) -> Option<(PilotRisk, String, PresenceAnchor, String)> {
    if request.name != TOOL_PILOT_COMMAND {
        return None;
    }
    let arguments = request.arguments.as_ref().ok()?;
    let name = arguments
        .get("name")
        .and_then(Value::as_str)?
        .trim()
        .trim_start_matches('/')
        .to_ascii_lowercase();
    let definition = catalog.find(&name)?;
    let risk = crate::pilot_world::classify_command_risk(definition, &name);
    let params = arguments.get("params").cloned().unwrap_or(Value::Null);
    let target_text = target_hint(&params);
    let anchor = if definition.name.starts_with("lighting.") {
        PresenceAnchor::Viewport { x: 0.5, y: 0.12 }
    } else {
        target_text
            .as_deref()
            .and_then(|text| resolve_entity_target(scene, text))
            .map(PresenceAnchor::Entity)
            .unwrap_or(PresenceAnchor::None)
    };
    let caption = if definition.name.starts_with("lighting.") {
        "Environment".to_string()
    } else {
        target_text.unwrap_or_else(|| definition.name.clone())
    };
    Some((risk, definition.name.clone(), anchor, caption))
}

fn target_hint(params: &Value) -> Option<String> {
    for key in ["target", "entity", "node", "name", "id"] {
        match params.get(key) {
            Some(Value::String(text)) if !text.trim().is_empty() => {
                return Some(text.trim().to_string())
            }
            Some(Value::Number(number)) => return Some(number.to_string()),
            _ => {}
        }
    }
    None
}

/// Executes one requested tool call and returns the raw receipt plus presence
/// semantics. The caller submits the receipt to the session and updates budget.
pub(super) fn execute_pilot_tool_request(
    pilot: &mut PilotWorkbench,
    ports: &mut PilotPollContext<'_>,
    catalog: &CommandCatalog,
    assets: &[String],
    request: &PilotToolRequest,
    now: Instant,
) -> PilotToolRun {
    match request.name.as_str() {
        TOOL_PILOT_COMMAND => execute_command(pilot, ports, catalog, assets, request),
        TOOL_PILOT_QUERY => execute_query(pilot, ports, catalog, assets, request),
        TOOL_PILOT_GUIDE => execute_guide(pilot, ports, request, now),
        TOOL_PILOT_PLAY_INPUT => execute_play_input(pilot, ports, request, now),
        TOOL_PILOT_STUDIO => execute_studio(pilot, ports, request, now),
        other => PilotToolRun::failure(
            other,
            PilotRisk::Observe,
            format!(
                "Unknown Pilot tool '{other}'. Only the advertised Pilot tools are executable; no action was executed."
            ),
            "unknown_tool",
        ),
    }
}

fn execute_command(
    pilot: &PilotWorkbench,
    ports: &mut PilotPollContext<'_>,
    catalog: &CommandCatalog,
    assets: &[String],
    request: &PilotToolRequest,
) -> PilotToolRun {
    if !matches!(pilot.mode, PilotMode::Build | PilotMode::Operate | PilotMode::Studio) {
        return PilotToolRun::failure(
            TOOL_PILOT_COMMAND,
            PilotRisk::Observe,
            "pilot_command is available in Build, Operate and Studio modes. No action was executed.",
            "wrong_mode",
        );
    }
    let requested_name = request
        .arguments
        .as_ref()
        .ok()
        .and_then(|value| value.get("name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let (params, argument_error) = match request.arguments.as_ref() {
        Ok(value) => (value.get("params").cloned(), None),
        Err(error) => (None, Some(error.as_str())),
    };
    let mut world = PilotWorldCtx {
        project: ports.project,
        session: ports.session,
        scene: &mut *ports.scene,
        viewport: &mut *ports.viewport,
        electronics: ports.electronics.as_deref_mut(),
        ledger: &mut *ports.ledger,
        history: &mut *ports.history,
        catalog,
        assets,
    };
    let outcome = execute_pilot_command(
        &mut world,
        &request.call_id,
        requested_name.as_deref(),
        params.as_ref(),
        argument_error,
        false,
    );
    PilotToolRun {
        result: outcome.result,
        risk: outcome.risk,
        command_name: outcome.caption.clone(),
        scene_changed: outcome.scene_changed,
        anchor: outcome.anchor,
        anchor_label: outcome.anchor_label,
        caption: outcome.caption,
        camera_world: outcome.camera_world,
        input_chips: Vec::new(),
        studio_transition: None,
    }
}

fn execute_query(
    pilot: &PilotWorkbench,
    ports: &mut PilotPollContext<'_>,
    catalog: &CommandCatalog,
    assets: &[String],
    request: &PilotToolRequest,
) -> PilotToolRun {
    if !matches!(pilot.mode, PilotMode::Build | PilotMode::Operate | PilotMode::Studio) {
        return PilotToolRun::failure(
            TOOL_PILOT_QUERY,
            PilotRisk::Observe,
            "pilot_query is available in Build, Operate and Studio modes. No action was executed.",
            "wrong_mode",
        );
    }
    let requested_name = request
        .arguments
        .as_ref()
        .ok()
        .and_then(|value| value.get("name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let (params, argument_error) = match request.arguments.as_ref() {
        Ok(value) => (value.get("params").cloned(), None),
        Err(error) => (None, Some(error.as_str())),
    };
    if argument_error.is_none() {
        if let Some(name) = requested_name.as_deref() {
            if name == "viewport.capture" {
                let mut selected = ports.viewport.selected_ids();
                if selected.is_empty() {
                    // Capture diagnostics without a forced selection highlight
                    // are still useful; the evidence frame shows the whole scene.
                    selected.clear();
                }
                let params = params.as_ref();
                let view = params
                    .and_then(|value| value.get("view"))
                    .and_then(Value::as_str)
                    .filter(|text| !text.trim().is_empty())
                    .unwrap_or("isometric")
                    .to_string();
                let yaw_deg = params
                    .and_then(|value| value.get("yaw_deg"))
                    .and_then(Value::as_f64)
                    .unwrap_or(45.0) as f32;
                let pitch_deg = params
                    .and_then(|value| value.get("pitch_deg"))
                    .and_then(Value::as_f64)
                    .unwrap_or(30.0) as f32;
                let label = params
                    .and_then(|value| value.get("label"))
                    .and_then(Value::as_str)
                    .filter(|text| !text.trim().is_empty())
                    .unwrap_or("Pilot viewport capture")
                    .to_string();
                let capture_request = SceneCaptureRequest {
                    view,
                    yaw_deg,
                    pitch_deg,
                    distance: None,
                    padding: 1.2,
                    width: 1024,
                    height: 576,
                    highlight_selection: !selected.is_empty(),
                    label: Some(label),
                };
                let mut result = capture_scene_angle(
                    ports.graphics.as_deref_mut(),
                    &*ports.scene,
                    Some(ports.project),
                    &selected,
                    &selected,
                    &capture_request,
                    ports.settings.language,
                );
                result.changed = false;
                result.revision = Some(ports.ledger.revision());
                return PilotToolRun {
                    result,
                    risk: PilotRisk::Observe,
                    command_name: "viewport.capture".to_string(),
                    scene_changed: false,
                    anchor: PresenceAnchor::None,
                    anchor_label: String::new(),
                    caption: "viewport.capture".to_string(),
                    camera_world: None,
                    input_chips: Vec::new(),
                    studio_transition: None,
                };
            }
            if name == "runtime.state" {
                let revision = ports.ledger.revision();
                let entities = ports.scene.all_live_ids().len();
                let play = pilot.play.as_ref().map(|play| {
                    json!({
                        "status": format!("{:?}", play.status()).to_ascii_lowercase(),
                        "frames_received": play.frames_received(),
                        "error": play.error(),
                    })
                });
                let lane_running = pilot
                    .play
                    .as_ref()
                    .is_some_and(|play| play.status() == PilotPlayStatus::Running);
                let summary = if lane_running {
                    format!(
                        "Runtime lane running at revision {revision}; {} frame(s) received on the {} session.",
                        pilot.play.as_ref().map(|play| play.frames_received()).unwrap_or(0),
                        pilot.mode.slug()
                    )
                } else if pilot.mode.uses_play_lane() {
                    format!(
                        "Runtime lane {}. {}",
                        if pilot.play_error { "failed" } else { "starting or idle" },
                        short_caption(&pilot.play_status_line, 140)
                    )
                } else {
                    format!(
                        "No runtime lane is active in {} mode at revision {revision}.",
                        pilot.mode.slug()
                    )
                };
                let mut result = AgentToolResult::success(
                    summary,
                    json!({
                        "ok": true,
                        "mode": pilot.mode.slug(),
                        "revision": revision,
                        "entities": entities,
                        "show_stage": pilot.show_stage,
                        "play_lane": pilot.mode.uses_play_lane(),
                        "play": play,
                        "play_status": short_caption(&pilot.play_status_line, 160),
                        "user_control": pilot.play_user_control,
                        "chips": pilot.play_chips,
                        "note": "Live authored scene details are in the Pilot observation; runtime input is controlled by pilot_play_input.",
                    }),
                );
                result.revision = Some(revision);
                return PilotToolRun {
                    result,
                    risk: PilotRisk::Observe,
                    command_name: "runtime.state".to_string(),
                    scene_changed: false,
                    anchor: PresenceAnchor::None,
                    anchor_label: String::new(),
                    caption: "runtime.state".to_string(),
                    camera_world: None,
                    input_chips: Vec::new(),
                    studio_transition: None,
                };
            }
        }
    }
    let mut world = PilotWorldCtx {
        project: ports.project,
        session: ports.session,
        scene: &mut *ports.scene,
        viewport: &mut *ports.viewport,
        electronics: ports.electronics.as_deref_mut(),
        ledger: &mut *ports.ledger,
        history: &mut *ports.history,
        catalog,
        assets,
    };
    let outcome = execute_pilot_command(
        &mut world,
        &request.call_id,
        requested_name.as_deref(),
        params.as_ref(),
        argument_error,
        true,
    );
    PilotToolRun {
        result: outcome.result,
        risk: PilotRisk::Observe,
        command_name: outcome.caption.clone(),
        scene_changed: false,
        anchor: PresenceAnchor::None,
        anchor_label: String::new(),
        caption: outcome.caption,
        camera_world: None,
        input_chips: Vec::new(),
        studio_transition: None,
    }
}

fn execute_guide(
    pilot: &mut PilotWorkbench,
    ports: &mut PilotPollContext<'_>,
    request: &PilotToolRequest,
    now: Instant,
) -> PilotToolRun {
    if pilot.mode == PilotMode::Play {
        return PilotToolRun::failure(
            TOOL_PILOT_GUIDE,
            PilotRisk::Guide,
            "pilot_guide is not available in Play mode.",
            "wrong_mode",
        );
    }
    let arguments = match request.arguments.as_ref() {
        Ok(arguments) => arguments,
        Err(error) => {
            return PilotToolRun::failure(
                TOOL_PILOT_GUIDE,
                PilotRisk::Guide,
                error.clone(),
                "invalid_tool_arguments",
            )
        }
    };
    let Some(annotations) = arguments.get("annotations").and_then(Value::as_array) else {
        return PilotToolRun::failure(
            TOOL_PILOT_GUIDE,
            PilotRisk::Guide,
            "pilot_guide requires an annotations array with at least one item.",
            "invalid_arguments",
        );
    };
    if annotations.is_empty() || annotations.len() > PILOT_MAX_GUIDE_ANNOTATIONS {
        return PilotToolRun::failure(
            TOOL_PILOT_GUIDE,
            PilotRisk::Guide,
            format!(
                "pilot_guide accepts between 1 and {PILOT_MAX_GUIDE_ANNOTATIONS} annotations."
            ),
            "invalid_arguments",
        );
    }
    let specs = annotations.iter().take(PILOT_MAX_GUIDE_ANNOTATIONS).cloned().collect::<Vec<_>>();
    let first_anchor = pilot.add_annotations(ports.scene, &specs, now);
    let camera_world = match &first_anchor {
        PresenceAnchor::Entity(id) => entity_world_center_extent(ports.scene, *id)
            .map(|(center, extent)| ([center.x, center.y, center.z], extent)),
        PresenceAnchor::World(point) => Some((*point, 1.5)),
        _ => None,
    };
    let label = specs
        .first()
        .and_then(|spec| spec.get("text").and_then(Value::as_str))
        .map(|text| crate::pilot_world::short_caption(text, 48))
        .unwrap_or_else(|| "Guide".to_string());
    let mut result = AgentToolResult::success(
        format!("Drew {} guidance annotation(s).", specs.len()),
        json!({
            "annotations": specs.len(),
            "first_anchor": format!("{first_anchor:?}"),
            "read_only": true,
        }),
    );
    result.revision = Some(ports.ledger.revision());
    PilotToolRun {
        result,
        risk: PilotRisk::Guide,
        command_name: "pilot_guide".to_string(),
        scene_changed: false,
        anchor: first_anchor,
        anchor_label: label.clone(),
        caption: label,
        camera_world,
        input_chips: Vec::new(),
        studio_transition: None,
    }
}

fn execute_play_input(
    pilot: &mut PilotWorkbench,
    ports: &mut PilotPollContext<'_>,
    request: &PilotToolRequest,
    now: Instant,
) -> PilotToolRun {
    if !pilot.mode.uses_play_lane() {
        return PilotToolRun::failure(
            TOOL_PILOT_PLAY_INPUT,
            PilotRisk::Observe,
            "pilot_play_input is available in Play, Operate and Studio modes.",
            "wrong_mode",
        );
    }
    if pilot.play_user_control {
        return PilotToolRun::failure(
            TOOL_PILOT_PLAY_INPUT,
            PilotRisk::Observe,
            "The user currently controls the Play lane. Wait for the next observation before sending input.",
            "user_control",
        );
    }
    let Some(play) = pilot.play.as_mut() else {
        return PilotToolRun::failure(
            TOOL_PILOT_PLAY_INPUT,
            PilotRisk::Observe,
            "The Play runtime lane is not running. Wait for the next observation or switch out and back to Play.",
            "play_not_running",
        );
    };
    if play.status() != PilotPlayStatus::Running {
        return PilotToolRun::failure(
            TOOL_PILOT_PLAY_INPUT,
            PilotRisk::Observe,
            format!("The Play runtime lane is not ready ({}). Wait for the next observation before sending input.", raf_core::i18n::t(play.status().label_key(), ports.settings.language)),
            "play_not_ready",
        );
    }
    let arguments = match request.arguments.as_ref() {
        Ok(arguments) => arguments,
        Err(error) => {
            return PilotToolRun::failure(
                TOOL_PILOT_PLAY_INPUT,
                PilotRisk::Observe,
                error.clone(),
                "invalid_tool_arguments",
            )
        }
    };
    let ticks = arguments
        .get("ticks")
        .and_then(Value::as_u64)
        .unwrap_or(u64::MAX);
    if ticks > PILOT_MAX_PLAY_HORIZON_TICKS {
        return PilotToolRun::failure(
            TOOL_PILOT_PLAY_INPUT,
            PilotRisk::Observe,
            format!("pilot_play_input.ticks must be between 0 and {PILOT_MAX_PLAY_HORIZON_TICKS}."),
            "invalid_arguments",
        );
    }
    let mut spec = PlayInputSpec::neutral();
    let mut chips = Vec::new();
    if let Some(keys) = arguments.get("keys").and_then(Value::as_array) {
        if keys.len() > 12 {
            return PilotToolRun::failure(
                TOOL_PILOT_PLAY_INPUT,
                PilotRisk::Observe,
                "pilot_play_input.keys accepts at most 12 keys.",
                "invalid_arguments",
            );
        }
        for key_value in keys {
            let Some(name) = key_value.as_str() else {
                return PilotToolRun::failure(
                    TOOL_PILOT_PLAY_INPUT,
                    PilotRisk::Observe,
                    "Each pilot_play_input key must be a string name.",
                    "invalid_arguments",
                );
            };
            match play_key(name) {
                Some(PlayKey::Key(key)) => {
                    spec.keys.push(key);
                    chips.push(name.trim().to_ascii_uppercase());
                }
                Some(PlayKey::Modifier(modifier)) => match modifier {
                    "shift" => spec.modifiers.shift = true,
                    "control" => spec.modifiers.control = true,
                    "alt" => spec.modifiers.alt = true,
                    "command" => spec.modifiers.command = true,
                    _ => {}
                },
                None => {
                    return PilotToolRun::failure(
                        TOOL_PILOT_PLAY_INPUT,
                        PilotRisk::Observe,
                        format!("Unknown gameplay key '{name}'. Use names such as w, a, s, d, space, shift, e, up, down, left, right."),
                        "invalid_key",
                    )
                }
            }
        }
        spec.keys.sort_by_key(|key| *key as usize);
        spec.keys.dedup();
    }
    if let Some(buttons) = arguments.get("buttons").and_then(Value::as_array) {
        for button in buttons.iter().take(3) {
            let Some(name) = button.as_str() else { continue };
            let Some(button) = pointer_button(name) else {
                return PilotToolRun::failure(
                    TOOL_PILOT_PLAY_INPUT,
                    PilotRisk::Observe,
                    format!("Unknown gameplay button '{name}'. Use left, right or middle."),
                    "invalid_button",
                );
            };
            spec.buttons.push(button);
            chips.push(match name.to_ascii_lowercase().as_str() {
                "right" | "secondary" => "RMB".to_string(),
                "middle" => "MMB".to_string(),
                _ => "LMB".to_string(),
            });
        }
    }
    let mouse_dx = arguments.get("mouse_dx").and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let mouse_dy = arguments.get("mouse_dy").and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let wheel = arguments.get("wheel").and_then(Value::as_f64).unwrap_or(0.0) as f32;
    if !mouse_dx.is_finite() || !mouse_dy.is_finite() || !wheel.is_finite() {
        return PilotToolRun::failure(
            TOOL_PILOT_PLAY_INPUT,
            PilotRisk::Observe,
            "pilot_play_input mouse and wheel values must be finite numbers.",
            "invalid_arguments",
        );
    }
    spec.pointer_delta = [mouse_dx, mouse_dy];
    spec.wheel = [wheel, 0.0];
    spec.ticks = ticks as u32;
    if ticks > 0 && (mouse_dx != 0.0 || mouse_dy != 0.0) {
        chips.push("Mouse".to_string());
    }
    let note = arguments
        .get("note")
        .and_then(Value::as_str)
        .map(|text| crate::pilot_world::short_caption(text, 64))
        .unwrap_or_default();
    let play_frames = {
        if spec.ticks == 0 {
            play.release_input();
            chips.clear();
        } else {
            play.apply_agent_input(spec.clone(), now);
        }
        play.frames_received()
    };
    if spec.ticks == 0 {
        pilot.play_chips.clear();
    } else {
        pilot.play_chips = chips.clone();
    }
    let summary = if spec.ticks == 0 {
        "Released gameplay input.".to_string()
    } else if !note.is_empty() {
        format!("Held gameplay input for {} tick(s): {}.", spec.ticks, note)
    } else {
        format!("Held gameplay input for {} tick(s).", spec.ticks)
    };
    let mut result = AgentToolResult::success(
        summary,
        json!({
            "ticks": spec.ticks,
            "released": spec.ticks == 0,
            "keys": chips.iter().filter(|chip| chip.len() > 1 || chip.chars().all(|c| c.is_ascii_alphabetic())).collect::<Vec<_>>(),
            "play_frames": play_frames,
        }),
    );
    result.revision = Some(ports.ledger.revision());
    PilotToolRun {
        result,
        risk: PilotRisk::Observe,
        command_name: "pilot_play_input".to_string(),
        scene_changed: false,
        anchor: PresenceAnchor::Viewport { x: 0.5, y: 0.18 },
        anchor_label: note.clone(),
        caption: if note.is_empty() { chips.join(" ") } else { note },
        camera_world: None,
        input_chips: chips,
        studio_transition: None,
    }
}

fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

fn studio_plan_json(plan: &StudioPlan) -> Value {
    let phase = plan.current_phase();
    json!({
        "id": plan.id,
        "goal": plan.goal,
        "status": plan.status.slug(),
        "status_key": plan.status.label_key(),
        "current": plan.current,
        "phase_count": plan.phase_count(),
        "phase": phase.map(|phase| phase.id),
        "role": phase.map(|phase| phase.role),
        "next_phase": plan.milestones.get(plan.current).map(|m| m.id.clone()),
        "milestones": plan.milestones.iter().map(|milestone| json!({
            "id": milestone.id,
            "role": milestone.role,
            "status": format!("{:?}", milestone.status).to_ascii_lowercase(),
            "summary": milestone.summary,
            "notes": milestone.notes,
        })).collect::<Vec<_>>(),
        "memory": plan.completed_memory(),
        "checkpoints": plan.checkpoints,
        "qa_artifacts": plan.qa_artifacts,
        "last_message": plan.last_message,
    })
}

fn execute_studio(
    pilot: &mut PilotWorkbench,
    ports: &mut PilotPollContext<'_>,
    request: &PilotToolRequest,
    _now: Instant,
) -> PilotToolRun {
    if pilot.mode != PilotMode::Studio {
        return PilotToolRun::failure(
            TOOL_PILOT_STUDIO,
            PilotRisk::Observe,
            "pilot_studio is available only in Studio mode. No plan was changed.",
            "wrong_mode",
        );
    }
    let arguments = match request.arguments.as_ref() {
        Ok(arguments) => arguments,
        Err(error) => {
            return PilotToolRun::failure(
                TOOL_PILOT_STUDIO,
                PilotRisk::Observe,
                error.clone(),
                "invalid_tool_arguments",
            )
        }
    };
    let action = arguments
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("status")
        .trim()
        .to_ascii_lowercase();
    if pilot.studio_plan.is_none() {
        return PilotToolRun::failure(
            TOOL_PILOT_STUDIO,
            PilotRisk::Observe,
            "No Studio plan is active in this project. Submit a production brief first.",
            "studio_no_plan",
        );
    }
    let now_ms = epoch_ms();
    let revision = ports.ledger.revision();
    let entities = ports.scene.all_live_ids().len();
    let root = ports.project.path.clone();
    match action.as_str() {
        "status" => {
            let plan = pilot.studio_plan.as_ref().expect("checked");
            let mut result = AgentToolResult::success(
                format!(
                    "Studio plan {} · phase {}/{} ({})",
                    plan.status.slug(),
                    plan.current + 1,
                    plan.phase_count(),
                    plan.current_phase().map(|phase| phase.id).unwrap_or("complete")
                ),
                studio_plan_json(plan),
            );
            result.revision = Some(revision);
            PilotToolRun {
                result,
                risk: PilotRisk::Observe,
                command_name: "pilot_studio · status".to_string(),
                scene_changed: false,
                anchor: PresenceAnchor::None,
                anchor_label: String::new(),
                caption: "Studio status".to_string(),
                camera_world: None,
                input_chips: Vec::new(),
                studio_transition: None,
            }
        }
        "complete" => {
            let summary = arguments
                .get("summary")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if summary.is_empty() {
                return PilotToolRun::failure(
                    TOOL_PILOT_STUDIO,
                    PilotRisk::Observe,
                    "pilot_studio complete requires a non-empty summary of what was built, verified and left limited.",
                    "missing_summary",
                );
            }
            match pilot.studio_complete_current(&root, summary, revision, entities, now_ms) {
                Ok(transition) => {
                    let plan = pilot.studio_plan.as_ref().expect("plan exists");
                    let mut result = AgentToolResult::success(
                        format!(
                            "Studio milestone completed. Next state: {} · phase {}/{}.",
                            plan.status.slug(),
                            plan.current + 1,
                            plan.phase_count()
                        ),
                        studio_plan_json(plan),
                    );
                    result.changed = true;
                    result.revision = Some(revision);
                    PilotToolRun {
                        result,
                        risk: PilotRisk::Observe,
                        command_name: "pilot_studio · complete".to_string(),
                        scene_changed: false,
                        anchor: PresenceAnchor::None,
                        anchor_label: String::new(),
                        caption: "Studio milestone".to_string(),
                        camera_world: None,
                        input_chips: Vec::new(),
                        studio_transition: Some(transition),
                    }
                }
                Err(error) => PilotToolRun::failure(
                    TOOL_PILOT_STUDIO,
                    PilotRisk::Observe,
                    error,
                    "studio_transition_failed",
                ),
            }
        }
        "pause" => {
            let reason = arguments
                .get("summary")
                .or_else(|| arguments.get("reason"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .unwrap_or("Paused for user review.");
            match pilot.studio_pause_current(&root, reason, revision, entities, now_ms) {
                Ok(transition) => {
                    let plan = pilot.studio_plan.as_ref().expect("plan exists");
                    let mut result = AgentToolResult::success(
                        format!("Studio paused for review: {}", plan.last_message),
                        studio_plan_json(plan),
                    );
                    result.changed = true;
                    result.revision = Some(revision);
                    PilotToolRun {
                        result,
                        risk: PilotRisk::Observe,
                        command_name: "pilot_studio · pause".to_string(),
                        scene_changed: false,
                        anchor: PresenceAnchor::None,
                        anchor_label: String::new(),
                        caption: "Studio paused".to_string(),
                        camera_world: None,
                        input_chips: Vec::new(),
                        studio_transition: Some(transition),
                    }
                }
                Err(error) => PilotToolRun::failure(
                    TOOL_PILOT_STUDIO,
                    PilotRisk::Observe,
                    error,
                    "studio_pause_failed",
                ),
            }
        }
        "block" => {
            let reason = arguments
                .get("reason")
                .or_else(|| arguments.get("summary"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .unwrap_or("Blocked: the milestone needs user input before continuing.");
            match pilot.studio_block_current(&root, reason, revision, entities, now_ms) {
                Ok(transition) => {
                    let plan = pilot.studio_plan.as_ref().expect("plan exists");
                    let mut result = AgentToolResult::success(
                        format!("Studio blocked: {}", plan.last_message),
                        studio_plan_json(plan),
                    );
                    result.changed = true;
                    result.revision = Some(revision);
                    PilotToolRun {
                        result,
                        risk: PilotRisk::Observe,
                        command_name: "pilot_studio · block".to_string(),
                        scene_changed: false,
                        anchor: PresenceAnchor::None,
                        anchor_label: String::new(),
                        caption: "Studio blocked".to_string(),
                        camera_world: None,
                        input_chips: Vec::new(),
                        studio_transition: Some(transition),
                    }
                }
                Err(error) => PilotToolRun::failure(
                    TOOL_PILOT_STUDIO,
                    PilotRisk::Observe,
                    error,
                    "studio_block_failed",
                ),
            }
        }
        _ => PilotToolRun::failure(
            TOOL_PILOT_STUDIO,
            PilotRisk::Observe,
            "pilot_studio.action must be status, complete, pause or block.",
            "invalid_action",
        ),
    }
}
