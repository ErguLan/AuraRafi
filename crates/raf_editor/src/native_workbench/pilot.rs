//! Pilot polling: session streaming, early tool-call execution, hold gate,
//! camera follow, persistent Play lane, external presence feed and world
//! observations. This module binds the AI harness to the live editor ports;
//! all mutations still pass through the shared command gateway.

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use raf_ai::agent_runtime::AgentToolResult;
use raf_ai::chat_media::{ChatImage, MAX_IMAGES};
use raf_ai::pilot::studio::StudioPlanStatus;
use raf_ai::pilot::{
    PilotEvent, PilotMode, PilotPhase, PilotRisk, PilotSession, PilotToolRequest,
};
use raf_core::config::{EngineSettings, PilotPace, PilotPermission};
use raf_core::{EngineCommandRequest, EngineCommandResponse, Language};
use raf_core::project::Project;
use raf_core::scene::SceneGraph;
use raf_core::session::ProjectSession;
use raf_core::TransactionLedger;
use raf_nodes::NodeGraph;
use raf_render::bridge::RenderRuntime;
use serde_json::{json, Value};

use super::*;
use crate::agent_project_store::DocumentSave;
use crate::commands::game::GameViewportPort;
use crate::scene_history::SceneHistory;
use crate::agent_scene_capture::{capture_scene_angle, SceneCaptureRequest};
use crate::pilot_controller::{PilotHoldState, PilotWorkbench, StudioTransition};
use crate::pilot_play::{PilotPlaySession, PilotPlayStatus, PlayTakeoverInput};
use crate::pilot_presence::PresenceAnchor;
use crate::pilot_world::short_caption;

const HOLD_TIMEOUT_SECONDS: u64 = 15;
const MAX_TOOL_CALLS_PER_POLL: usize = 16;

#[derive(Debug, Clone, Copy, Default)]
pub struct PilotPollResult {
    pub changed: bool,
    pub bar_dirty: bool,
    pub scene_changed: bool,
    pub camera_requested: bool,
    pub pilot_active: bool,
}

/// Borrowed editor ports for one Pilot poll. Tool execution borrows these
/// fields rather than the workbench so streaming requests, holds and pending
/// calls can share the same world without parallel state.
pub(super) struct PilotPollContext<'a> {
    pub scene: &'a mut SceneGraph,
    pub nodes: &'a NodeGraph,
    pub session: &'a ProjectSession,
    pub viewport: &'a mut crate::panels::viewport_controller::NativeGameViewportController,
    pub graphics: Option<&'a mut RenderRuntime>,
    pub electronics: Option<&'a mut NativeElectronicsEditor>,
    pub project: &'a Project,
    pub ledger: &'a mut TransactionLedger,
    pub history: &'a mut SceneHistory,
    pub settings: &'a EngineSettings,
    pub input: raf_core::InputSnapshot,
    pub canvas: crate::editor_layout::EditorRect,
    pub allow_takeover: bool,
}

impl NativeGameWorkbench {
    pub fn poll_pilot(
        &mut self,
        scene: &mut SceneGraph,
        nodes: &NodeGraph,
        session: &ProjectSession,
        viewport: &mut crate::panels::viewport_controller::NativeGameViewportController,
        graphics: Option<&mut RenderRuntime>,
        electronics: Option<&mut NativeElectronicsEditor>,
        project: Option<&Project>,
        ledger: &mut TransactionLedger,
        history: &mut SceneHistory,
        settings: &EngineSettings,
        input: raf_core::InputSnapshot,
        canvas: crate::editor_layout::EditorRect,
        allow_takeover: bool,
    ) -> PilotPollResult {
        let mut result = PilotPollResult::default();
        let Some(project) = project else {
            self.pilot.cancel_current(Instant::now(), false);
            self.pilot.stop_play();
            return result;
        };
        if project.project_type != ProjectType::Game {
            self.pilot.cancel_current(Instant::now(), false);
            self.pilot.stop_play();
            return result;
        }
        self.set_engine_settings(settings.clone());
        self.pilot.apply_settings(settings);
        let now = Instant::now();
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
            .unwrap_or(0);
        let mut ports = PilotPollContext {
            scene,
            nodes,
            session,
            viewport,
            graphics,
            electronics,
            project,
            ledger,
            history,
            settings,
            input,
            canvas,
            allow_takeover,
        };
        let feed_changed = self.pilot.sync_external_presence(
            &ports.project.path,
            now,
            now_ms,
            settings.show_agent_cursors,
        );
        result.changed |= feed_changed;

        self.poll_pilot_undo_gesture(&mut ports, now, &mut result);
        self.poll_pilot_studio_control(&mut ports, now, now_ms, &mut result);

        // Play lane lifetime is independent of a running request: switching to
        // Play starts it, switching away stops it cleanly.
        let play_status_before = self.pilot.play_status_line.clone();
        let play_error_before = self.pilot.play_error;
        if self.poll_pilot_play_lane(&mut ports, now) {
            result.changed = true;
            if play_status_before != self.pilot.play_status_line
                || play_error_before != self.pilot.play_error
            {
                result.bar_dirty = true;
            }
        }

        if std::mem::take(&mut self.pilot.submit_requested) {
            if self.pilot.mode == PilotMode::Studio {
                self.submit_studio_intent(&mut ports, now, now_ms, &mut result);
            } else {
                self.submit_pilot_intent(&mut ports, now, &mut result);
            }
        }

        // Drain streaming events. Tool calls arrive as soon as arguments close.
        let events = self
            .pilot
            .session
            .as_mut()
            .map(PilotSession::poll)
            .unwrap_or_default();
        for event in events {
            match event {
                PilotEvent::TextDelta(text) => {
                    self.pilot.last_text.push_str(&text);
                    result.changed = true;
                }
                PilotEvent::ReasoningDelta(text) => {
                    self.pilot.last_reasoning.push_str(&text);
                }
                PilotEvent::ToolCallRequested(request) => {
                    self.pilot.pending_calls.push_back(request);
                    self.pilot.phase = PilotPhase::Acting;
                    result.changed = true;
                    result.bar_dirty = true;
                }
                PilotEvent::StreamCompleted { text, tool_call_count } => {
                    self.pilot.last_text = text;
                    if tool_call_count > 0 {
                        self.pilot.phase = PilotPhase::Acting;
                    }
                    result.changed = true;
                    result.bar_dirty = true;
                }
                PilotEvent::TurnDone { text } => {
                    self.pilot.intent_active = false;
                    self.pilot.phase = PilotPhase::Idle;
                    self.pilot.hold = None;
                    self.pilot.hold_decision = None;
                    self.pilot.pending_calls.clear();
                    let studio_paused = if self.pilot.mode == PilotMode::Studio
                        && self.pilot.studio_plan.as_ref().is_some_and(|plan| {
                            plan.status == StudioPlanStatus::Active
                        })
                    {
                        let body = if text.trim().is_empty() {
                            "Turn ended without completing the current milestone.".to_string()
                        } else {
                            text.trim().to_string()
                        };
                        self.pilot
                            .studio_pause_current(
                                &ports.project.path,
                                &body,
                                ports.ledger.revision(),
                                ports.scene.all_live_ids().len(),
                                now_ms,
                            )
                            .is_ok()
                    } else {
                        false
                    };
                    self.pilot.status_line = if text.trim().is_empty() {
                        raf_core::i18n::t("pilot.status.done", settings.language)
                    } else {
                        short_caption(&text, 160)
                    };
                    self.pilot.status_is_error = false;
                    self.pilot.last_caption = short_caption(&text, 40);
                    if let Some(session) = self.pilot.session.as_mut() {
                        session.set_language(settings.language);
                    }
                    let _ = studio_paused;
                    result.changed = true;
                    result.bar_dirty = true;
                }
                PilotEvent::Failed(error) => {
                    self.pilot.intent_active = false;
                    self.pilot.phase = PilotPhase::Error;
                    self.pilot.pending_calls.clear();
                    self.pilot.hold = None;
                    self.pilot.hold_decision = None;
                    if self.pilot.mode == PilotMode::Studio
                        && self.pilot.studio_plan.as_ref().is_some_and(|plan| {
                            plan.status == StudioPlanStatus::Active
                        })
                    {
                        let _ = self.pilot.studio_pause_current(
                            &ports.project.path,
                            &format!("Provider request failed: {error}"),
                            ports.ledger.revision(),
                            ports.scene.all_live_ids().len(),
                            now_ms,
                        );
                    }
                    self.pilot.set_status_text(short_caption(&error, 190), true);
                    result.changed = true;
                    result.bar_dirty = true;
                }
            }
        }

        // Resolve an explicit hold decision before draining more calls.
        self.resolve_pilot_hold(&mut ports, now, &mut result);

        // Execute early tool calls sequentially. A hold pauses the queue.
        self.drain_pilot_pending_calls(&mut ports, now, &mut result);

        // Studio transitions interrupt the current turn and either await user
        // review or start the next specialist phase automatically.
        self.poll_pilot_studio_control(&mut ports, now, now_ms, &mut result);

        // If the model finished a tool-calling response and every receipt is
        // present, send a fresh observation and let it continue working.
        self.continue_pilot_turn(&mut ports, now, &mut result);

        // Let the async document saver advance; failures surface in the bar.
        {
            let mut save = self.agent_save.borrow_mut();
            save.poll();
            if let Some(error) = save.error.clone() {
                if self.pilot.status_is_error == false && !error.is_empty() {
                    self.pilot.set_status_text(
                        format!("{}: {}", raf_core::i18n::t("pilot.save_failed", settings.language), short_caption(&error, 120)),
                        true,
                    );
                    result.changed = true;
                    result.bar_dirty = true;
                }
            }
        }

        self.pilot.refresh_pilot_actor(now);
        if self.pilot.presence_animating(now)
            || self.pilot.is_running()
            || self.pilot.mode.uses_play_lane()
            || self.pilot.submit_requested
            || !self.pilot.annotations.is_empty()
        {
            result.changed = true;
        }
        if self.pilot.hold.is_some() {
            result.changed = true;
            result.bar_dirty = true;
        }
        result.pilot_active = self.pilot.open
            || self.pilot.is_running()
            || !self.pilot.annotations.is_empty()
            || self.pilot.mode.uses_play_lane();
        if result.bar_dirty {
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
        }
        result
    }

    fn poll_pilot_undo_gesture(
        &mut self,
        ports: &mut PilotPollContext<'_>,
        now: Instant,
        result: &mut PilotPollResult,
    ) {
        if !std::mem::take(&mut self.pilot.undo_gesture_requested) {
            return;
        }
        if self.pilot.is_running() {
            return;
        }
        let count = self.pilot.gesture_mutations.min(32);
        if count == 0 {
            return;
        }
        let mut undone = 0;
        for _ in 0..count {
            if !ports.history.undo(ports.scene) {
                break;
            }
            undone += 1;
        }
        if undone > 0 {
            self.pilot.gesture_mutations = 0;
            ports
                .ledger
                .observe_document(crate::scene_history::scene_fingerprint(ports.scene));
            let save = DocumentSave::capture(
                ports.project,
                ports.session,
                ports.scene,
                ports.nodes,
                ports.electronics.as_deref(),
                ports.ledger,
            );
            self.agent_save.borrow_mut().submit(save);
            self.pilot.set_status_key("pilot.status.undone", false);
            self.pilot.phase = PilotPhase::Idle;
            self.pilot.last_anchor = PresenceAnchor::None;
            result.scene_changed = true;
            result.changed = true;
            result.bar_dirty = true;
        }
        let _ = now;
    }

    fn poll_pilot_play_lane(&mut self, ports: &mut PilotPollContext<'_>, now: Instant) -> bool {
        let language = ports.settings.language;
        if !self.pilot.mode.uses_play_lane() {
            let had = self.pilot.play.is_some()
                || self.pilot.play_wants_start
                || self.pilot.play_error
                || !self.pilot.play_status_line.is_empty();
            if had {
                self.pilot.stop_play();
                return true;
            }
            return false;
        }
        let mut changed = false;
        // Unified modes keep the runtime lane synchronized with authored
        // scene edits: stop the stale stream session and restart from the
        // latest snapshot before processing more frames.
        if matches!(self.pilot.mode, PilotMode::Operate | PilotMode::Studio)
            && self.pilot.play.is_some()
            && self.pilot.play_scene_revision != Some(ports.ledger.revision())
        {
            self.pilot.stop_play();
            self.pilot.play_error = false;
            self.pilot.play_wants_start = true;
            changed = true;
        }
        if self.pilot.play_wants_start && self.pilot.play.is_none() && !self.pilot.play_error {
            match PilotPlaySession::start(
                ports.project,
                &*ports.scene,
                ports.nodes,
                ports.session,
                ports.settings,
            ) {
                Ok(play) => {
                    self.pilot.play = Some(play);
                    self.pilot.play_wants_start = false;
                    self.pilot.play_error = false;
                    self.pilot.play_scene_revision = Some(ports.ledger.revision());
                    self.pilot.play_status_line = raf_core::i18n::t("pilot.play.handshaking", language);
                    self.pilot.stage_cache = None;
                    changed = true;
                }
                Err(error) => {
                    self.pilot.play_wants_start = false;
                    self.pilot.play_error = true;
                    self.pilot.play_scene_revision = None;
                    self.pilot.play_status_line = short_caption(&error, 180);
                    changed = true;
                }
            }
        }
        let allow_takeover = ports.allow_takeover && ports.input.window_focused;
        let takeover = if self.pilot.play_user_control && allow_takeover {
            self.pilot.play.as_ref().map(|play| {
                let size = play.size();
                let pointer = ports
                    .input
                    .pointer_position
                    .and_then(|pointer| ports.canvas.local_point(pointer))
                    .map(|local| {
                        [
                            (local[0] / ports.canvas.width.max(1.0)).clamp(0.0, 1.0) * size[0] as f32,
                            (local[1] / ports.canvas.height.max(1.0)).clamp(0.0, 1.0) * size[1] as f32,
                        ]
                    });
                PlayTakeoverInput {
                    keys: ports.input.keys_down,
                    buttons: if pointer.is_some() {
                        ports.input.pointer_buttons_down
                    } else {
                        raf_core::PointerButtonSet::default()
                    },
                    modifiers: ports.input.modifiers,
                    pointer: pointer.unwrap_or([size[0] as f32 * 0.5, size[1] as f32 * 0.5]),
                    pointer_delta: ports.input.pointer_delta,
                    wheel: ports.input.scroll_delta,
                }
            })
        } else {
            None
        };
        if let Some(play) = self.pilot.play.as_mut() {
            play.poll(now, self.pilot.play_user_control && allow_takeover, takeover.as_ref());
            if play.take_frame_dirty() {
                changed = true;
            }
            let status = play.status();
            self.pilot.play_error = status == PilotPlayStatus::Error;
            let mut line = raf_core::i18n::t(status.label_key(), language);
            if status == PilotPlayStatus::Running && self.pilot.play_user_control {
                line.push_str(" · ");
                line.push_str(&raf_core::i18n::t("pilot.play.user_control", language));
            }
            if status == PilotPlayStatus::Error {
                if let Some(error) = play.error() {
                    line.push_str(": ");
                    line.push_str(&short_caption(error, 120));
                }
            }
            if line != self.pilot.play_status_line {
                self.pilot.play_status_line = line.clone();
                if self.pilot.mode == PilotMode::Play {
                    self.pilot.status_line = line;
                    self.pilot.status_is_error = status == PilotPlayStatus::Error;
                }
                changed = true;
            }
            if status == PilotPlayStatus::Stopped && self.pilot.play_user_control {
                self.pilot.play_user_control = false;
            }
        }
        changed
    }

    fn submit_pilot_intent(
        &mut self,
        ports: &mut PilotPollContext<'_>,
        now: Instant,
        result: &mut PilotPollResult,
    ) {
        let language = ports.settings.language;
        let text = self.pilot.input_text.trim().to_string();
        if text.is_empty() {
            result.changed = true;
            return;
        }
        let _ = self
            .agent_panel
            .borrow_mut()
            .prepare(&self.agent_settings, Some(ports.project), &self.agent_catalog);
        let client = self.agent_panel.borrow().pilot_client(ports.settings);
        let Some((client, config)) = client else {
            self.pilot.set_status_key("pilot.provider_not_ready", true);
            result.changed = true;
            result.bar_dirty = true;
            return;
        };
        let config_matches = self
            .pilot
            .session
            .as_ref()
            .is_some_and(|session| session.config() == &config);
        if self.pilot.session.is_none() || !config_matches || self.pilot.session_rebuild_pending {
            if self.pilot.is_running() {
                self.pilot.cancel_current(now, false);
            }
            self.pilot.session = Some(PilotSession::new(client, self.pilot.mode, language));
            self.pilot.session_config = Some(config);
            self.pilot.session_rebuild_pending = false;
        } else if self.pilot.is_running() {
            // A new intent interrupts the previous one. Completed actions stay
            // in history; pending tool calls are dropped with the stream.
            self.pilot.cancel_current(now, false);
        }
        let attach_images = pilot_attach_images(&self.pilot, ports.settings);
        let (observation, images) = build_pilot_observation(&self.pilot, ports, attach_images, now);
        let submitted = self
            .pilot
            .session
            .as_mut()
            .is_some_and(|session| session.submit_intent(&observation, &text, &images, &ports.project.path));
        if !submitted {
            self.pilot.set_status_key("pilot.status.submit_failed", true);
            result.changed = true;
            result.bar_dirty = true;
            return;
        }
        self.pilot.clear_input();
        self.sync_pilot_input_control();
        self.pilot.intent_active = true;
        self.pilot.phase = PilotPhase::Thinking;
        self.pilot.status_line = raf_core::i18n::t("pilot.status.working", language);
        self.pilot.status_is_error = false;
        self.pilot.last_text.clear();
        self.pilot.last_reasoning.clear();
        self.pilot.pending_calls.clear();
        self.pilot.hold = None;
        self.pilot.hold_decision = None;
        self.pilot.budget_used = 0;
        self.pilot.budget_exceeded = false;
        self.pilot.gesture_mutations = 0;
        self.pilot.last_tool_at = None;
        self.pilot.annotations.clear();
        self.pilot.play_chips.clear();
        result.changed = true;
        result.bar_dirty = true;
    }

    pub(crate) fn sync_pilot_input_control(&mut self) {
        let text = self.pilot.input_text.clone();
        self.host.session_mut().interaction.controls.set_text(
            "pilot.input",
            &text,
            raf_ai::pilot::PILOT_MAX_INTENT_CHARS,
        );
    }

    /// Schedules Studio milestones, resumes paused work, persists checkpoints
    /// and drives the Play lane only during runtime phases. Called before the
    /// Play poll and again after tool execution in the same frame.
    fn poll_pilot_studio_control(
        &mut self,
        ports: &mut PilotPollContext<'_>,
        now: Instant,
        now_ms: u64,
        result: &mut PilotPollResult,
    ) {
        if self.pilot.mode != PilotMode::Studio {
            return;
        }
        let root = ports.project.path.clone();
        let loaded = self.pilot.studio_ensure_loaded(&root, now_ms);
        if loaded {
            result.changed = true;
            result.bar_dirty = true;
            // A recovered active plan waits for an explicit Continue so opening
            // the editor never starts paid provider work on its own.
            let should_pause = self
                .pilot
                .studio_plan
                .as_ref()
                .is_some_and(|plan| plan.status == StudioPlanStatus::Active && !plan.is_complete());
            if should_pause {
                if let Some(plan) = self.pilot.studio_plan.as_mut() {
                    plan.pause_current(
                        "Recovered active Studio plan. Press Continue to resume this milestone.",
                        now_ms,
                    );
                }
                self.pilot.studio_save_requested = true;
                if let Some(plan) = self.pilot.studio_plan.as_ref() {
                    let line = crate::pilot_production::studio_status_line(
                        &self.pilot,
                        plan,
                        now_ms,
                    );
                    self.pilot.status_line = line;
                    self.pilot.status_is_error = false;
                }
            }
        }
        if std::mem::take(&mut self.pilot.studio_reset_requested) {
            self.pilot.cancel_current(now, false);
            self.pilot.stop_play();
            self.pilot.play_wants_start = false;
            self.pilot.show_stage = false;
            let error = self.pilot.studio_reset_plan(&root).err();
            if let Some(error) = error {
                self.pilot.set_status_text(short_caption(&error, 160), true);
            } else {
                self.pilot.set_status_key("pilot.status.ready", false);
            }
            result.changed = true;
            result.bar_dirty = true;
        }
        if std::mem::take(&mut self.pilot.studio_save_requested) {
            if let Err(error) = self.pilot.studio_persist_plan(&root) {
                self.pilot.set_status_text(short_caption(&error, 160), true);
            }
        }
        let transition = self.pilot.studio_transition.take();
        if let Some(transition) = transition {
            match transition {
                StudioTransition::Completed => {
                    let state = self.pilot.studio_plan.as_ref().map(|plan| {
                        (
                            plan.status,
                            plan.current_phase()
                                .is_some_and(|phase| phase.play_phase),
                            plan.last_message.clone(),
                        )
                    });
                    match state {
                        Some((StudioPlanStatus::Complete, _, last_message)) => {
                            self.pilot.stop_play();
                            self.pilot.show_stage = false;
                            self.pilot.play_wants_start = false;
                            self.pilot.intent_active = false;
                            self.pilot.phase = PilotPhase::Idle;
                            let done = raf_core::i18n::t(
                                "pilot.studio.status.complete",
                                ports.settings.language,
                            );
                            self.pilot.status_line = if last_message.trim().is_empty() {
                                done
                            } else {
                                short_caption(&last_message, 180)
                            };
                            self.pilot.status_is_error = false;
                        }
                        Some((StudioPlanStatus::Review, _, _)) => {
                            self.pilot.stop_play();
                            self.pilot.show_stage = false;
                            self.pilot.play_wants_start = false;
                            self.pilot.intent_active = false;
                            self.pilot.phase = PilotPhase::Idle;
                            self.pilot.set_status_key("pilot.studio.status.review", false);
                        }
                        Some((StudioPlanStatus::Active, _, _)) => {
                            self.pilot.intent_active = false;
                            self.pilot.phase = PilotPhase::Idle;
                            self.pilot.play_error = false;
                            let _ = self.start_studio_phase_turn(
                                ports, now, now_ms, result, None,
                            );
                        }
                        _ => {
                            self.pilot.intent_active = false;
                            self.pilot.phase = PilotPhase::Idle;
                        }
                    }
                    result.changed = true;
                    result.bar_dirty = true;
                }
                StudioTransition::Paused => {
                    self.pilot.stop_play();
                    self.pilot.show_stage = false;
                    self.pilot.play_wants_start = false;
                    self.pilot.intent_active = false;
                    self.pilot.phase = PilotPhase::Idle;
                    self.pilot.set_status_key("pilot.studio.status.paused", false);
                    result.changed = true;
                    result.bar_dirty = true;
                }
                StudioTransition::Blocked => {
                    self.pilot.stop_play();
                    self.pilot.show_stage = false;
                    self.pilot.play_wants_start = false;
                    self.pilot.intent_active = false;
                    self.pilot.phase = PilotPhase::Idle;
                    self.pilot.set_status_key("pilot.studio.status.blocked", true);
                    result.changed = true;
                    result.bar_dirty = true;
                }
            }
        }
        if std::mem::take(&mut self.pilot.studio_continue_requested)
            && !self.pilot.is_running()
        {
            let can_resume = self
                .pilot
                .studio_plan
                .as_ref()
                .is_some_and(|plan| !plan.is_complete());
            if can_resume {
                match self.pilot.studio_resume(&root, now_ms) {
                    Ok(true) => {
                        self.pilot.studio_transition = None;
                        self.pilot.play_error = false;
                        self.pilot.status_is_error = false;
                        let _ = self.start_studio_phase_turn(ports, now, now_ms, result, None);
                        result.changed = true;
                        result.bar_dirty = true;
                    }
                    Ok(false) => {}
                    Err(error) => self.pilot.set_status_text(short_caption(&error, 180), true),
                }
            }
        }
        // Runtime phases (Testing and Polish) own the live Stage and Play lane.
        let should_play = self
            .pilot
            .studio_plan
            .as_ref()
            .is_some_and(|plan| {
                plan.status == StudioPlanStatus::Active
                    && plan.current_phase().is_some_and(|phase| phase.play_phase)
            });
        if should_play {
            self.pilot.show_stage = true;
            if self.pilot.play.is_none()
                && !self.pilot.play_wants_start
                && !self.pilot.play_error
            {
                self.pilot.play_wants_start = true;
                result.changed = true;
                result.bar_dirty = true;
            }
        } else {
            let had_lane = self.pilot.play.is_some()
                || self.pilot.play_wants_start
                || self.pilot.play_error
                || !self.pilot.play_status_line.is_empty();
            if had_lane {
                self.pilot.stop_play();
                self.pilot.play_wants_start = false;
                result.changed = true;
                result.bar_dirty = true;
            }
            if self.pilot.show_stage {
                self.pilot.show_stage = false;
                result.changed = true;
                result.bar_dirty = true;
            }
        }
    }

    fn submit_studio_intent(
        &mut self,
        ports: &mut PilotPollContext<'_>,
        now: Instant,
        now_ms: u64,
        result: &mut PilotPollResult,
    ) {
        let text = self.pilot.input_text.trim().to_string();
        if text.is_empty() {
            result.changed = true;
            return;
        }
        let root = ports.project.path.clone();
        let _ = self.pilot.studio_ensure_loaded(&root, now_ms);
        self.pilot.cancel_current(now, false);
        self.pilot.stop_play();
        self.pilot.play_wants_start = false;
        self.pilot.show_stage = false;
        let starts_new = self
            .pilot
            .studio_plan
            .as_ref()
            .is_none_or(|plan| plan.is_complete());
        if starts_new {
            if let Err(error) = self.pilot.studio_start_new_plan(&root, &text, now_ms) {
                self.pilot.set_status_text(short_caption(&error, 180), true);
                result.changed = true;
                result.bar_dirty = true;
                return;
            }
        } else {
            if let Err(error) = self.pilot.studio_add_note(&root, &text, now_ms) {
                self.pilot.set_status_text(short_caption(&error, 180), true);
                result.changed = true;
                result.bar_dirty = true;
                return;
            }
            let _ = self.pilot.studio_resume(&root, now_ms);
            self.pilot.studio_transition = None;
        }
        let started = self.start_studio_phase_turn(
            ports,
            now,
            now_ms,
            result,
            Some(text.clone()),
        );
        if started {
            self.pilot.clear_input();
            self.sync_pilot_input_control();
        }
    }

    /// Starts a fresh role-focused Pilot session for the current Studio
    /// milestone. Previous milestones enter through persisted memory only, so
    /// context grows per phase instead of accumulating an unbounded chat log.
    fn start_studio_phase_turn(
        &mut self,
        ports: &mut PilotPollContext<'_>,
        now: Instant,
        now_ms: u64,
        result: &mut PilotPollResult,
        user_text: Option<String>,
    ) -> bool {
        let language = ports.settings.language;
        let _ = self.agent_panel.borrow_mut().prepare(
            &self.agent_settings,
            Some(ports.project),
            &self.agent_catalog,
        );
        let client = self
            .agent_panel
            .borrow()
            .pilot_client(ports.settings);
        let Some((client, config)) = client else {
            self.pilot.set_status_key("pilot.provider_not_ready", true);
            result.changed = true;
            result.bar_dirty = true;
            return false;
        };
        let attach_images = pilot_attach_images(&self.pilot, ports.settings);
        let (observation, images) =
            build_pilot_observation(&self.pilot, ports, attach_images, now);
        let artifacts: Vec<String> = images.iter().map(|image| image.file.clone()).collect();
        if !artifacts.is_empty() {
            self.pilot
                .studio_record_qa_artifacts(&ports.project.path, &artifacts, now_ms);
        }
        let root = ports.project.path.clone();
        let mut session = PilotSession::new(client, PilotMode::Studio, language);
        let prompt = user_text.unwrap_or_else(|| {
            "Execute the current Studio milestone now. Use the available tools to build and verify it, then call pilot_studio action='complete' with a concrete summary when the acceptance criteria are met.".to_string()
        });
        if !session.submit_intent(&observation, &prompt, &images, &root) {
            self.pilot.set_status_key("pilot.status.submit_failed", true);
            result.changed = true;
            result.bar_dirty = true;
            return false;
        }
        self.pilot.session = Some(session);
        self.pilot.session_config = Some(config);
        self.pilot.session_rebuild_pending = false;
        self.pilot.intent_active = true;
        self.pilot.phase = PilotPhase::Thinking;
        self.pilot.last_text.clear();
        self.pilot.last_reasoning.clear();
        self.pilot.pending_calls.clear();
        self.pilot.hold = None;
        self.pilot.hold_decision = None;
        self.pilot.budget_used = 0;
        self.pilot.budget_exceeded = false;
        self.pilot.gesture_mutations = 0;
        self.pilot.last_tool_at = None;
        self.pilot.annotations.clear();
        self.pilot.play_chips.clear();
        self.pilot.play_error = false;
        self.pilot.status_line = raf_core::i18n::t("pilot.status.working", language);
        self.pilot.status_is_error = false;
        result.changed = true;
        result.bar_dirty = true;
        true
    }

    fn resolve_pilot_hold(
        &mut self,
        ports: &mut PilotPollContext<'_>,
        now: Instant,
        result: &mut PilotPollResult,
    ) {
        let Some(hold) = self.pilot.hold.as_ref() else {
            return;
        };
        let language = ports.settings.language;
        let expired = now >= hold.deadline;
        let decision = self.pilot.hold_decision.take();
        if decision.is_none() && !expired {
            return;
        }
        if decision == Some(true) && !expired {
            let hold = self.pilot.hold.take().unwrap();
            let run = self.run_pilot_tool_request(ports, self.agent_catalog.clone(), &hold.request, now, true);
            self.finish_pilot_tool_run(ports, &hold.request, run, now, true, result);
            self.pilot.phase = PilotPhase::Acting;
            result.changed = true;
            result.bar_dirty = true;
            return;
        }
        // Cancel or timeout: never auto-approve a hold.
        let hold = self.pilot.hold.take().unwrap();
        let reason = if expired {
            raf_core::i18n::t("pilot.hold.timeout_result", language)
        } else {
            raf_core::i18n::t("pilot.hold.cancelled_result", language)
        };
        let mut receipt = AgentToolResult::success(reason.clone(), json!({}));
        receipt.ok = false;
        receipt.data = json!({"error": {"code": "hold_cancelled", "message": reason.clone()}});
        self.submit_pilot_receipt(
            &hold.request.call_id,
            &PilotExecReceipt::from_result(
                &hold.command_name,
                hold.risk,
                &receipt,
                false,
                "",
                "",
            ),
        );
        self.pilot.push_log(
            &hold.command_name,
            &reason,
            false,
            false,
            hold.risk,
            true,
        );
        self.pilot.set_status_text(reason, false);
        self.pilot.phase = PilotPhase::Acting;
        result.changed = true;
        result.bar_dirty = true;
    }

    fn drain_pilot_pending_calls(
        &mut self,
        ports: &mut PilotPollContext<'_>,
        now: Instant,
        result: &mut PilotPollResult,
    ) {
        let language = ports.settings.language;
        let catalog = self.agent_catalog.clone();
        let mut processed = 0;
        loop {
            if processed >= MAX_TOOL_CALLS_PER_POLL {
                break;
            }
            if self.pilot.hold.is_some() || self.pilot.budget_exceeded || !self.pilot.intent_active {
                break;
            }
            let pace_gap = match self.pilot.pace {
                PilotPace::Precise => std::time::Duration::from_millis(240),
                PilotPace::Fluid => std::time::Duration::from_millis(80),
                PilotPace::Turbo => std::time::Duration::ZERO,
            };
            if self.pilot.hold.is_none() && !pace_gap.is_zero() {
                if let Some(last) = self.pilot.last_tool_at {
                    if now.saturating_duration_since(last) < pace_gap {
                        break;
                    }
                }
            }
            let Some(request) = self.pilot.pending_calls.pop_front() else {
                break;
            };
            if !self.pilot.session.as_ref().is_some_and(PilotSession::is_running) {
                break;
            }
            if self.pilot.budget_max > 0 && self.pilot.budget_used >= self.pilot.budget_max {
                self.pilot.budget_exceeded = true;
                if let Some(session) = self.pilot.session.as_mut() {
                    session.interrupt();
                }
                self.pilot.intent_active = false;
                self.pilot.phase = PilotPhase::Error;
                self.pilot.set_status_key("pilot.status.budget_exhausted", true);
                self.pilot.pending_calls.clear();
                result.changed = true;
                result.bar_dirty = true;
                break;
            }
            if request.name == raf_ai::pilot::TOOL_PILOT_COMMAND {
                if let Some((risk, command_name, anchor, caption)) =
                    super::pilot_exec::pilot_command_hold_precheck(&request, &catalog, &*ports.scene)
                {
                    let review = permission_requires_hold(self.pilot.permission, risk);
                    if review {
                        self.pilot.hold_anchor = anchor.clone();
                        self.pilot.hold_caption = short_caption(&caption, 32);
                        self.pilot.last_anchor = anchor.clone();
                        self.pilot.pilot_anchor = anchor;
                        self.pilot.last_caption = short_caption(&format!("{command_name} · {caption}"), 40);
                        self.pilot.pilot_caption = self.pilot.last_caption.clone();
                        self.pilot.hold = Some(PilotHoldState {
                            request,
                            command_name,
                            risk,
                            deadline: now + std::time::Duration::from_secs(HOLD_TIMEOUT_SECONDS),
                        });
                        self.pilot.hold_decision = None;
                        self.pilot.last_text.clear();
                        self.pilot.set_status_key("pilot.phase.hold", false);
                        result.changed = true;
                        result.bar_dirty = true;
                        break;
                    }
                }
            }
            let run = self.run_pilot_tool_request(ports, catalog.clone(), &request, now, false);
            self.finish_pilot_tool_run(ports, &request, run, now, false, result);
            processed += 1;
            let _ = language;
        }
    }

    fn run_pilot_tool_request(
        &mut self,
        ports: &mut PilotPollContext<'_>,
        catalog: crate::commands::catalog::CommandCatalog,
        request: &PilotToolRequest,
        now: Instant,
        _from_hold: bool,
    ) -> super::pilot_exec::PilotToolRun {
        let assets = self.agent_assets().to_vec();
        super::pilot_exec::execute_pilot_tool_request(
            &mut self.pilot,
            ports,
            &catalog,
            &assets,
            request,
            now,
        )
    }

    fn finish_pilot_tool_run(
        &mut self,
        ports: &mut PilotPollContext<'_>,
        request: &PilotToolRequest,
        run: super::pilot_exec::PilotToolRun,
        now: Instant,
        held_confirmation: bool,
        result: &mut PilotPollResult,
    ) {
        let language = ports.settings.language;
        self.pilot.budget_used = self.pilot.budget_used.saturating_add(1);
        self.pilot.last_tool_at = Some(now);
        if run.result.ok && run.scene_changed {
            self.pilot.gesture_mutations = self.pilot.gesture_mutations.saturating_add(1);
        }
        self.pilot.push_log(
            &run.command_name,
            &run.result.summary,
            run.result.ok,
            run.result.changed,
            run.risk,
            held_confirmation,
        );
        if run.result.ok {
            self.pilot.status_line = short_caption(&run.result.summary, 140);
            self.pilot.status_is_error = false;
        } else {
            self.pilot.status_line = short_caption(&run.result.summary, 160);
            self.pilot.status_is_error = true;
        }
        self.pilot.last_anchor = run.anchor.clone();
        self.pilot.pilot_anchor = run.anchor.clone();
        self.pilot.last_caption = short_caption(&run.caption, 40);
        self.pilot.pilot_caption = self.pilot.last_caption.clone();
        self.pilot.pilot_actor.pulse(now);
        if self.pilot.mode.uses_play_lane() {
            if !run.input_chips.is_empty() {
                self.pilot.play_chips = run.input_chips.clone();
            }
        }
        if self.pilot.camera_follow {
            if let Some((center, extent)) = run.camera_world {
                ports.viewport.focus_camera_world(center, extent);
                result.camera_requested = true;
            }
        }
        if run.scene_changed && run.result.ok {
            let save = DocumentSave::capture(
                ports.project,
                ports.session,
                &*ports.scene,
                ports.nodes,
                ports.electronics.as_deref(),
                ports.ledger,
            );
            self.agent_save.borrow_mut().submit(save);
            result.scene_changed = true;
        }
        let receipt = PilotExecReceipt::from_run(&run, self.pilot.budget_used, self.pilot.budget_max);
        self.submit_pilot_receipt(&request.call_id, &receipt);
        if let Some(transition) = run.studio_transition {
            self.pilot.studio_transition = Some(transition);
            if let Some(session) = self.pilot.session.as_mut() {
                session.interrupt();
            }
            self.pilot.intent_active = false;
            self.pilot.pending_calls.clear();
            self.pilot.hold = None;
            self.pilot.hold_decision = None;
            self.pilot.phase = PilotPhase::Idle;
        }
        result.changed = true;
        result.bar_dirty = true;
        let _ = language;
    }

    fn submit_pilot_receipt(&mut self, call_id: &str, receipt: &PilotExecReceipt) {
        if let Some(session) = self.pilot.session.as_mut() {
            session.submit_tool_result(call_id, receipt.to_json());
        }
    }

    fn continue_pilot_turn(
        &mut self,
        ports: &mut PilotPollContext<'_>,
        now: Instant,
        result: &mut PilotPollResult,
    ) {
        if self.pilot.hold.is_some()
            || self.pilot.budget_exceeded
            || !self.pilot.intent_active
            || !self.pilot.pending_calls.is_empty()
        {
            return;
        }
        let can_continue = self
            .pilot
            .session
            .as_ref()
            .is_some_and(PilotSession::can_continue);
        if !can_continue {
            return;
        }
        let attach_images = pilot_attach_images(&self.pilot, ports.settings);
        let (observation, images) = build_pilot_observation(&self.pilot, ports, attach_images, now);
        let continued = self
            .pilot
            .session
            .as_mut()
            .is_some_and(|session| session.continue_turn(&observation, &images, &ports.project.path));
        if continued {
            self.pilot.last_text.clear();
            self.pilot.last_reasoning.clear();
            self.pilot.phase = PilotPhase::Thinking;
            result.changed = true;
            result.bar_dirty = true;
        } else {
            self.pilot.intent_active = false;
            self.pilot.phase = PilotPhase::Idle;
            self.pilot.set_status_key("pilot.status.done", false);
            result.changed = true;
            result.bar_dirty = true;
        }
    }
}

impl NativeGameWorkbench {
    /// Rebuilds the in-process presence overlay from the current camera
    /// projection, actors and Guide annotations. Called during workbench sync
    /// before the frame-invalidation early-out so hover and camera motion stay
    /// responsive without resubmitting the main workbench surface.
    pub(crate) fn sync_pilot_presence_overlay(
        &mut self,
        layout: crate::editor_layout::EditorFrameLayout,
        scene: &SceneGraph,
    ) {
        if self.project_type != ProjectType::Game {
            return;
        }
        let now = Instant::now();
        self.pilot.refresh_pilot_actor(now);
        let show_cursors = self.agent_settings.show_agent_cursors;
        self.pilot.sync_presence_surface(
            self.palette,
            layout.window,
            layout.canvas,
            Some(scene),
            self.terrain_view_projection,
            now,
            show_cursors,
            true,
        );
    }

    /// Returns the current Play frame as a canvas layer for the viewport Stage.
    pub(crate) fn pilot_stage_layer(
        &mut self,
        canvas: crate::editor_layout::EditorRect,
        scale_factor: f32,
        target_size: [u32; 2],
    ) -> Option<raf_render::api_graphic_basic::EditorCanvasLayer> {
        self.pilot
            .stage_canvas_layer(canvas, scale_factor, target_size)
    }

    pub(crate) fn pilot_poll_wake_interval(
        &self,
        now: Instant,
    ) -> Option<std::time::Duration> {
        if self.project_type != ProjectType::Game {
            return None;
        }
        self.pilot.poll_wake_interval(now)
    }

    /// Minimal attached CLI/MCP control surface for Pilot. State is read-only;
    /// stop, confirmation and Play takeover only flip explicit host controls
    /// and are completed by the next poll on the editor thread.
    pub(crate) fn execute_pilot_attached_command(
        &mut self,
        request: &EngineCommandRequest,
        revision: u64,
        language: Language,
    ) -> EngineCommandResponse {
        let name = request
            .name
            .trim()
            .trim_start_matches('/')
            .to_ascii_lowercase();
        let now = Instant::now();
        let mut response = EngineCommandResponse::error(
            request.id,
            raf_core::i18n::t("pilot.command.title", language),
            String::new(),
        );
        response.revision = revision;
        let mut consumed = true;
        let mut changed = false;
        match name.as_str() {
            "pilot.status" => {
                let data = self.pilot_status_json(language);
                let mode = data["mode"].as_str().unwrap_or("build");
                response.ok = true;
                response.title = raf_core::i18n::t("pilot.command.title", language);
                response.lines = vec![
                    raf_core::i18n::t("pilot.command.status_line", language)
                        .replace("{mode}", mode)
                        .replace(
                            "{phase}",
                            &raf_core::i18n::t(self.pilot.phase.label_key(), language),
                        ),
                ];
                response.data = data;
            }
            "pilot.stop" => {
                let effect = self.pilot.handle_command("pilot.stop", now);
                let _ = effect;
                changed = true;
                response.ok = true;
                response.changed = true;
                response.title = raf_core::i18n::t("pilot.command.stopped", language);
                response.lines = vec![response.title.clone()];
                response.data = json!({"ok": true, "stopped": true});
            }
            "pilot.confirm" | "pilot.cancel" => {
                if self.pilot.hold.is_none() {
                    response.lines = vec![raf_core::i18n::t("pilot.command.no_hold", language)];
                    response.data = json!({"ok": false, "error": {"code": "no_hold", "message": response.lines[0]}});
                } else {
                    let _ = self.pilot.handle_command(&name, now);
                    changed = true;
                    response.ok = true;
                    response.changed = true;
                    response.title = raf_core::i18n::t(
                        if name == "pilot.confirm" {
                            "pilot.command.confirmed"
                        } else {
                            "pilot.command.cancelled"
                        },
                        language,
                    );
                    response.lines = vec![response.title.clone()];
                    response.data = json!({"ok": true, "holding": self.pilot.hold.is_some()});
                }
            }
            "pilot.takeover" | "pilot.release" => {
                if !self.pilot.mode.uses_play_lane() || self.pilot.play.is_none() {
                    response.lines = vec![raf_core::i18n::t("pilot.command.no_play", language)];
                    response.data = json!({"ok": false, "error": {"code": "play_not_running", "message": response.lines[0]}});
                } else {
                    let _ = self.pilot.handle_command(&name, now);
                    changed = true;
                    response.ok = true;
                    response.changed = true;
                    response.title = raf_core::i18n::t(
                        if name == "pilot.takeover" {
                            "pilot.command.takeover"
                        } else {
                            "pilot.command.release"
                        },
                        language,
                    );
                    response.lines = vec![response.title.clone()];
                    response.data = json!({"ok": true, "user_control": self.pilot.play_user_control});
                }
            }
            "pilot.mode.build" | "pilot.mode.guide" | "pilot.mode.play"
            | "pilot.mode.operate" | "pilot.mode.studio" => {
                let _ = self.pilot.handle_command(&name, now);
                changed = true;
                response.ok = true;
                response.changed = true;
                response.title = raf_core::i18n::t("pilot.command.title", language);
                response.lines = vec![raf_core::i18n::t("pilot.command.status_line", language)
                    .replace("{mode}", self.pilot.mode.slug())
                    .replace(
                        "{phase}",
                        &raf_core::i18n::t(self.pilot.phase.label_key(), language),
                    )];
                response.data = self.pilot_status_json(language);
            }
            "pilot.studio.continue" | "pilot.studio.reset" => {
                if self.pilot.mode != PilotMode::Studio {
                    let message =
                        raf_core::i18n::t("pilot.command.studio_only", language).to_string();
                    response.lines = vec![message.clone()];
                    response.data = json!({"ok": false, "error": {"code": "wrong_mode", "message": message}});
                } else {
                    let _ = self.pilot.handle_command(&name, now);
                    changed = true;
                    response.ok = true;
                    response.changed = true;
                    response.title = raf_core::i18n::t(
                        if name == "pilot.studio.reset" {
                            "pilot.command.studio_reset"
                        } else {
                            "pilot.command.studio_continue"
                        },
                        language,
                    );
                    response.lines = vec![response.title.clone()];
                    response.data = json!({"ok": true});
                }
            }
            "pilot.intent" => {
                let text = request
                    .params
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if text.is_empty() {
                    response.lines =
                        vec![raf_core::i18n::t("pilot.command.intent_empty", language).to_string()];
                    response.data = json!({"ok": false, "error": {"code": "empty_intent", "message": response.lines[0]}});
                } else if text.chars().count() > raf_ai::pilot::PILOT_MAX_INTENT_CHARS {
                    response.lines = vec![raf_core::i18n::t("pilot.command.intent_too_long", language)
                        .replace("{limit}", &raf_ai::pilot::PILOT_MAX_INTENT_CHARS.to_string())];
                    response.data = json!({"ok": false, "error": {"code": "intent_too_long", "message": response.lines[0]}});
                } else {
                    self.pilot.set_input_text(text.to_string());
                    self.sync_pilot_input_control();
                    let _ = self.pilot.handle_command("pilot.submit", now);
                    changed = true;
                    response.ok = true;
                    response.changed = true;
                    response.title =
                        raf_core::i18n::t("pilot.command.intent_submitted", language);
                    response.lines = vec![response.title.clone()];
                    response.data = json!({"ok": true, "submitted": true});
                }
            }
            _ => {
                consumed = false;
                response.lines = vec![raf_core::i18n::t("pilot.command.unknown", language).replace("{command}", &name)];
                response.data = json!({"ok": false, "error": {"code": "unknown_pilot_command", "message": response.lines[0]}});
            }
        }
        if changed {
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
        }
        if !consumed {
            response.title = raf_core::i18n::t("pilot.command.title", language);
        }
        response
    }

    fn pilot_status_json(&self, language: Language) -> Value {
        let hold = self.pilot.hold.as_ref().map(|hold| {
            let remaining = hold.deadline.saturating_duration_since(Instant::now());
            json!({
                "command": hold.command_name,
                "risk": format!("{:?}", hold.risk).to_ascii_lowercase(),
                "seconds_left": ((remaining.as_millis() as u64 + 999) / 1000),
            })
        });
        let play = self.pilot.play.as_ref().map(|play| {
            json!({
                "status": format!("{:?}", play.status()).to_ascii_lowercase(),
                "frames_received": play.frames_received(),
                "error": play.error().map(|error| short_caption(error, 160)),
            })
        });
        let status_text = if self.pilot.mode == PilotMode::Play
            && !self.pilot.play_status_line.is_empty()
        {
            self.pilot.play_status_line.clone()
        } else {
            self.pilot.status_line.clone()
        };
        let recent_actions: Vec<Value> = self
            .pilot
            .action_log
            .iter()
            .rev()
            .take(8)
            .map(|entry| {
                json!({
                    "seq": entry.sequence,
                    "command": entry.command,
                    "summary": short_caption(&entry.summary, 160),
                    "ok": entry.ok,
                    "changed": entry.changed,
                    "risk": format!("{:?}", entry.risk).to_ascii_lowercase(),
                    "held": entry.held,
                })
            })
            .collect();
        let studio = self.pilot.studio_plan.as_ref().map(|plan| {
            json!({
                "id": plan.id,
                "goal": plan.goal,
                "status": plan.status.slug(),
                "current": plan.current,
                "phase_count": plan.phase_count(),
                "phase": plan.current_phase().map(|phase| phase.id),
                "phase_title_key": plan.current_phase().map(|phase| phase.title_key),
                "role": plan.current_phase().map(|phase| phase.role),
                "last_message": short_caption(&plan.last_message, 300),
                "milestones": plan.milestones.iter().map(|milestone| json!({
                    "id": milestone.id,
                    "status": format!("{:?}", milestone.status).to_ascii_lowercase(),
                    "summary": short_caption(&milestone.summary, 300),
                })).collect::<Vec<_>>(),
                "checkpoints": plan.checkpoints,
                "qa_artifacts": plan.qa_artifacts,
            })
        });
        json!({
            "ok": true,
            "mode": self.pilot.mode.slug(),
            "permission": self.pilot.permission.slug(),
            "show_stage": self.pilot.show_stage,
            "phase": self.pilot.phase.label_key(),
            "running": self.pilot.is_running(),
            "open": self.pilot.open,
            "intent_active": self.pilot.intent_active,
            "status": status_text,
            "play_status": self.pilot.play_status_line,
            "recent_actions": recent_actions,
            "input": self.pilot.input_text,
            "last_text": short_caption(&self.pilot.last_text, 400),
            "budget": {
                "used": self.pilot.budget_used,
                "max": self.pilot.budget_max,
                "unlimited": self.pilot.budget_max == 0,
            },
            "pending_calls": self.pilot.pending_calls.len(),
            "hold": hold,
            "annotations": self.pilot.annotations.len(),
            "play": play,
            "studio": studio,
            "play_user_control": self.pilot.play_user_control,
            "external_agents": self.pilot.external_actors.len(),
            "language": format!("{language:?}").to_ascii_lowercase(),
        })
    }
}

struct PilotExecReceipt {
    command: String,
    risk: PilotRisk,
    result: AgentToolResult,
    scene_changed: bool,
    anchor_label: String,
    caption: String,
    budget_used: u32,
    budget_max: u32,
}

impl PilotExecReceipt {
    fn from_result(
        command: &str,
        risk: PilotRisk,
        result: &AgentToolResult,
        scene_changed: bool,
        anchor_label: &str,
        caption: &str,
    ) -> Self {
        Self {
            command: command.to_string(),
            risk,
            result: result.clone(),
            scene_changed,
            anchor_label: anchor_label.to_string(),
            caption: caption.to_string(),
            budget_used: 0,
            budget_max: 0,
        }
    }

    fn from_run(run: &super::pilot_exec::PilotToolRun, budget_used: u32, budget_max: u32) -> Self {
        Self {
            command: run.command_name.clone(),
            risk: run.risk,
            result: run.result.clone(),
            scene_changed: run.scene_changed,
            anchor_label: run.anchor_label.clone(),
            caption: run.caption.clone(),
            budget_used,
            budget_max,
        }
    }

    fn to_json(&self) -> Value {
        let data = raf_core::agent_context::compact_result_data(&self.result.data);
        json!({
            "ok": self.result.ok,
            "summary": self.result.summary,
            "changed": self.result.changed,
            "scene_changed": self.scene_changed,
            "revision": self.result.revision,
            "command": self.command,
            "anchor": self.anchor_label,
            "caption": self.caption,
            "data": data,
            "warnings": self.result.warnings.iter().take(6).collect::<Vec<_>>(),
            "budget": {
                "used": self.budget_used,
                "max": self.budget_max,
                "unlimited": self.budget_max == 0,
            },
            "risk": format!("{:?}", self.risk).to_ascii_lowercase(),
        })
    }
}

/// Host-side confirmation policy for the active permission profile. The
/// model never chooses its profile and can never bypass this mapping.
pub(crate) fn permission_requires_hold(permission: PilotPermission, risk: PilotRisk) -> bool {
    match permission {
        PilotPermission::Strict => matches!(
            risk,
            PilotRisk::Reversible | PilotRisk::Broad | PilotRisk::Destructive
        ),
        PilotPermission::Balanced => matches!(risk, PilotRisk::Broad | PilotRisk::Destructive),
        PilotPermission::Open => matches!(risk, PilotRisk::Destructive),
        PilotPermission::Unrestricted => false,
    }
}

fn pilot_attach_images(pilot: &PilotWorkbench, settings: &EngineSettings) -> bool {
    if settings.agent_vision_enabled {
        return true;
    }
    if pilot.mode.is_unified() {
        if let Some(config) = pilot
            .session_config
            .as_ref()
            .or_else(|| pilot.session.as_ref().map(PilotSession::config))
        {
            return raf_ai::model_capabilities::vision_support(&config.model).allows_attempt();
        }
    }
    false
}

/// Builds the complete structured observation plus optional evidence images.
/// Build/Guide capture one framed scene evidence image when vision is enabled;
/// Play/Operate attach the latest runtime frame saved as a PNG artifact.
/// Studio also injects the persisted plan, role instructions, handoff memory
/// and QA artifacts. No arbitrary scene/result truncation is applied.
fn build_pilot_observation(
    pilot: &PilotWorkbench,
    ports: &mut PilotPollContext<'_>,
    attach_images: bool,
    now: Instant,
) -> (String, Vec<ChatImage>) {
    let language = ports.settings.language;
    let selected = ports.viewport.selected_ids();
    let selected_names: Vec<String> = selected
        .iter()
        .filter_map(|id| ports.scene.get(*id).map(|node| node.name.clone()))
        .collect();
    let entity_names: Vec<String> = ports
        .scene
        .iter()
        .map(|(id, node)| format!("{}#{}", node.name, id.0))
        .collect();
    let camera = ports.viewport.bridge();
    let mut observation = json!({
        "mode": pilot.mode.slug(),
        "project": ports.project.name,
        "project_type": ports.project.project_type,
        "session": ports.session.name,
        "revision": ports.ledger.revision(),
        "scene_entities": ports.scene.all_live_ids().len(),
        "selected": selected_names,
        "entities": entity_names,
        "camera": {
            "target": [camera.camera_target().x, camera.camera_target().y, camera.camera_target().z],
            "yaw": camera.orbit_yaw(),
            "pitch": camera.orbit_pitch(),
            "distance": camera.orbit_distance(),
        },
        "viewport": {"width": ports.canvas.width, "height": ports.canvas.height},
        "budget": {"used": pilot.budget_used, "max": pilot.budget_max},
        "vision_enabled": attach_images,
        "active_annotations": pilot.annotations.len(),
        "action_hint": "Act through the advertised Pilot tools. Target entities by name or name#id from entities; use exact catalog command names.",
    });
    if pilot.mode == PilotMode::Studio {
        if let Some(plan) = pilot.studio_plan.as_ref() {
            let phase = plan.current_phase();
            observation["studio"] = json!({
                "id": plan.id,
                "goal": plan.goal,
                "status": plan.status.slug(),
                "phase": phase.map(|phase| phase.id),
                "phase_index": plan.phase_index(),
                "phase_count": plan.phase_count(),
                "phase_title_key": phase.map(|phase| phase.title_key),
                "role": phase.map(|phase| phase.role),
                "role_title_key": phase.map(|phase| phase.role_title_key),
                "milestones": plan.milestones.iter().map(|milestone| json!({
                    "id": milestone.id,
                    "status": format!("{:?}", milestone.status).to_ascii_lowercase(),
                    "summary": milestone.summary,
                })).collect::<Vec<_>>(),
                "memory": plan.completed_memory(),
                "notes": plan.current_notes(),
                "checkpoints": plan.checkpoints,
                "qa_artifacts": plan.qa_artifacts,
                "brief": plan.phase_brief(),
            });
        }
    }
    let mut images: Vec<ChatImage> = Vec::new();
    let play_lane_observation = matches!(pilot.mode, PilotMode::Play | PilotMode::Operate)
        || (pilot.mode == PilotMode::Studio && pilot.studio_phase_uses_play());
    if play_lane_observation {
        if let Some(play) = pilot.play.as_ref() {
            observation["play"] = json!({
                "status": match play.status() {
                    PilotPlayStatus::Starting => "starting",
                    PilotPlayStatus::Handshaking => "handshaking",
                    PilotPlayStatus::Running => "running",
                    PilotPlayStatus::Stopped => "stopped",
                    PilotPlayStatus::Error => "error",
                },
                "user_control": pilot.play_user_control,
                "frames_received": play.frames_received(),
                "frame_size": play.size(),
                "latest_frame_seq": play.latest_frame().map(|frame| frame.seq),
                "error": play.error().map(|error| short_caption(error, 160)),
                "note": "Play runs on an isolated authored snapshot. Inputs are horizons of fixed ticks; the host releases them automatically.",
            });
            if pilot.play_user_control {
                observation["play"]["agent_input_blocked"] = json!(true);
            }
            if !attach_images {
                observation["frame_note"] = json!("Image attachments are disabled in Settings; Pilot cannot see the runtime frame.");
            }
            if attach_images {
                match play.save_frame_png(&ports.project.path) {
                    Ok(image) => {
                        observation["frame_attached"] = json!(true);
                        images.push(image);
                    }
                    Err(error) => {
                        observation["frame_attached"] = json!(false);
                        observation["frame_note"] = json!(short_caption(&error, 140));
                    }
                }
            }
        } else {
            observation["play"] = json!({
                "status": "not_started",
                "note": "The Play lane is starting automatically; retry pilot_play_input after the lane reports running.",
                "error": if pilot.play_error { Some(short_caption(&pilot.play_status_line, 160)) } else { None },
            });
        }
    } else if attach_images && images.len() < MAX_IMAGES {
        let request = SceneCaptureRequest {
            view: "isometric".to_string(),
            yaw_deg: 45.0,
            pitch_deg: 30.0,
            distance: None,
            padding: 1.2,
            width: 768,
            height: 432,
            highlight_selection: !selected.is_empty(),
            label: Some("Pilot observation".to_string()),
        };
        let capture = capture_scene_angle(
            ports.graphics.as_deref_mut(),
            &*ports.scene,
            Some(ports.project),
            &selected,
            &selected,
            &request,
            language,
        );
        let evidence = capture.data.get("visual_evidence").and_then(Value::as_array);
        if capture.ok {
            if let Some(item) = evidence.and_then(|items| items.first()) {
                if let Some(file) = item.get("file").and_then(Value::as_str) {
                    let width = item.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
                    let height = item.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
                    if width > 0 && height > 0 {
                        images.push(ChatImage {
                            file: file.to_string(),
                            width,
                            height,
                        });
                        observation["frame_attached"] = json!(true);
                    }
                }
            }
        } else {
            observation["frame_attached"] = json!(false);
            observation["frame_note"] = json!(short_caption(&capture.summary, 140));
        }
    } else if !attach_images {
        observation["frame_note"] = json!("Image attachments are disabled in Settings; Pilot is using structured scene data only.");
    }
    let _ = now;
    (
        serde_json::to_string(&observation).unwrap_or_else(|_| "{}".to_string()),
        images,
    )
}
