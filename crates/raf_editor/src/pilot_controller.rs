//! Pilot workbench state: bar presentation snapshot, session ownership,
//! hold gate, annotations, presence actors and Play lane lifetime.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use raf_ai::openai_client::OpenAiConfig;
use raf_ai::pilot::studio::StudioPlan;
use raf_ai::pilot::{
    PilotActionLogEntry, PilotMode, PilotPhase, PilotRisk, PilotSession, PilotToolRequest,
};
use raf_core::config::{
    EngineSettings, PilotPace, PilotPermission, PILOT_ACTION_BUDGET_MAX, PILOT_ACTION_BUDGET_MIN,
};
use raf_core::Language;
use raf_render::api_graphic_basic::device::SceneFrameOutput;
use raf_render::api_graphic_basic::ui_surface::{
    DirectUiSurfaceHost, NativeGraphicsContext, StudioUiPalette, UiSurface,
};
use raf_render::api_graphic_basic::{EditorCanvasLayer, EditorUiLayer};
use raf_ui::{UiFlow, UiLayout, UiNode, UiNodeKind, UiStyle};
use serde_json::Value;

use crate::editor_layout::EditorRect;
use crate::pilot_play::{PilotPlaySession, PilotPlayStatus};
use crate::pilot_presence::{
    palette_color, AnnotationKind as PresenceAnnotationKind, PresenceActor, PresenceAnchor,
    PresenceAnnotation, PresenceKind, PresenceVisualState,
};

const EXTERNAL_FEED_POLL: Duration = Duration::from_millis(150);
const FEED_FRESH_MS: u64 = 30_000;
const ACTION_PULSE_MS: u64 = 520;

/// Higher-level transition signaled by the Studio production tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioTransition {
    Completed,
    Paused,
    Blocked,
}

pub fn normalize_pilot_budget(raw: u32) -> u32 {
    if raw == 0 {
        0
    } else {
        raw.clamp(PILOT_ACTION_BUDGET_MIN, PILOT_ACTION_BUDGET_MAX)
    }
}
const ANNOTATION_TTL_MIN_MS: u64 = 800;
const ANNOTATION_TTL_MAX_MS: u64 = 15_000;
const ANNOTATION_TTL_DEFAULT_MS: u64 = 5_000;

#[derive(Debug, Clone, Default)]
pub struct PilotUiEffect {
    pub consumed: bool,
    pub pace_changed: Option<PilotPace>,
    pub permission_changed: Option<PilotPermission>,
}

#[derive(Debug, Clone)]
pub struct PilotHoldState {
    pub request: PilotToolRequest,
    pub command_name: String,
    pub risk: PilotRisk,
    pub deadline: Instant,
}

pub struct PilotWorkbench {
    pub open: bool,
    pub mode: PilotMode,
    pub pace: PilotPace,
    pub permission: PilotPermission,
    pub phase: PilotPhase,
    pub session: Option<PilotSession>,
    pub session_config: Option<OpenAiConfig>,
    pub session_rebuild_pending: bool,
    pub input_text: String,
    pub submit_requested: bool,
    pub status_line: String,
    pub status_is_error: bool,
    pub last_text: String,
    pub last_reasoning: String,
    pub pending_calls: VecDeque<PilotToolRequest>,
    pub hold: Option<PilotHoldState>,
    pub hold_decision: Option<bool>,
    pub hold_anchor: PresenceAnchor,
    pub hold_caption: String,
    pub budget_used: u32,
    pub budget_max: u32,
    pub budget_exceeded: bool,
    pub studio_review_pauses: bool,
    pub show_stage: bool,
    pub play_scene_revision: Option<u64>,
    pub studio_plan: Option<StudioPlan>,
    pub studio_project: Option<std::path::PathBuf>,
    pub studio_transition: Option<StudioTransition>,
    pub studio_continue_requested: bool,
    pub studio_reset_requested: bool,
    pub studio_save_requested: bool,
    pub intent_active: bool,
    pub gesture_mutations: u32,
    pub undo_gesture_requested: bool,
    pub last_tool_at: Option<Instant>,
    pub action_log: VecDeque<PilotActionLogEntry>,
    pub next_log_seq: u64,
    pub annotations: Vec<PresenceAnnotation>,
    pub annotation_seq: u64,
    pub pilot_actor: PresenceActor,
    pub pilot_anchor: PresenceAnchor,
    pub pilot_caption: String,
    pub external_actors: Vec<PresenceActor>,
    pub external_signature: String,
    pub external_polled_at: Option<Instant>,
    pub last_anchor: PresenceAnchor,
    pub last_caption: String,
    pub camera_follow: bool,
    pub show_external_feed: bool,
    pub language: Language,
    pub palette: StudioUiPalette,
    pub presence_host: DirectUiSurfaceHost,
    pub presence_rect: EditorRect,
    pub last_presence_build: Instant,
    pub play: Option<PilotPlaySession>,
    pub play_wants_start: bool,
    pub play_user_control: bool,
    pub play_status_line: String,
    pub play_error: bool,
    pub play_chips: Vec<String>,
    pub stage_cache: Option<(u64, Arc<SceneFrameOutput>, [u32; 2])>,
    pub last_escape_at: Option<Instant>,
}

impl PilotWorkbench {
    pub fn new(
        graphics: &NativeGraphicsContext<'_>,
        palette: StudioUiPalette,
        rect: EditorRect,
        settings: &EngineSettings,
    ) -> Self {
        let language = settings.language;
        let empty_surface = UiSurface::new(
            "editor.agent.presence.empty",
            palette,
            UiNode::new("presence.empty.root", UiNodeKind::Root)
                .with_layout(UiLayout::fill(UiFlow::None))
                .with_style(UiStyle::transparent()),
        );
        let presence_host = graphics.create_ui_host(empty_surface, [0, 0, 0, 0]);
        let accent = palette.tokens().accent_hot;
        let actor = PresenceActor::new_pilot([accent[0], accent[1], accent[2], 255], Instant::now());
        let mut pilot = Self {
            open: true,
            mode: PilotMode::Build,
            pace: settings.pilot_pace,
            permission: settings.pilot_permission,
            phase: PilotPhase::Idle,
            session: None,
            session_config: None,
            session_rebuild_pending: false,
            input_text: String::new(),
            submit_requested: false,
            status_line: raf_core::i18n::t("pilot.status.ready", language),
            status_is_error: false,
            last_text: String::new(),
            last_reasoning: String::new(),
            pending_calls: VecDeque::new(),
            hold: None,
            hold_decision: None,
            hold_anchor: PresenceAnchor::None,
            hold_caption: String::new(),
            budget_used: 0,
            budget_max: normalize_pilot_budget(settings.pilot_action_budget),
            budget_exceeded: false,
            studio_review_pauses: settings.pilot_studio_review_pauses,
            show_stage: false,
            play_scene_revision: None,
            studio_plan: None,
            studio_project: None,
            studio_transition: None,
            studio_continue_requested: false,
            studio_reset_requested: false,
            studio_save_requested: false,
            intent_active: false,
            gesture_mutations: 0,
            undo_gesture_requested: false,
            last_tool_at: None,
            action_log: VecDeque::new(),
            next_log_seq: 1,
            annotations: Vec::new(),
            annotation_seq: 1,
            pilot_actor: actor,
            pilot_anchor: PresenceAnchor::None,
            pilot_caption: String::new(),
            external_actors: Vec::new(),
            external_signature: String::new(),
            external_polled_at: None,
            last_anchor: PresenceAnchor::None,
            last_caption: String::new(),
            camera_follow: settings.pilot_camera_follow,
            show_external_feed: settings.show_agent_cursors,
            language,
            palette,
            presence_host,
            presence_rect: rect,
            last_presence_build: Instant::now(),
            play: None,
            play_wants_start: false,
            play_user_control: false,
            play_status_line: String::new(),
            play_error: false,
            play_chips: Vec::new(),
            stage_cache: None,
            last_escape_at: None,
        };
        pilot.pilot_actor.color = [accent[0], accent[1], accent[2], 255];
        pilot
    }

    pub fn apply_settings(&mut self, settings: &EngineSettings) {
        self.language = settings.language;
        if self.session.as_ref().is_none_or(|session| !session.is_running()) {
            self.pace = settings.pilot_pace;
        }
        self.camera_follow = settings.pilot_camera_follow;
        self.permission = settings.pilot_permission;
        self.show_external_feed = settings.show_agent_cursors;
        self.studio_review_pauses = settings.pilot_studio_review_pauses;
        self.budget_max = normalize_pilot_budget(settings.pilot_action_budget);
    }

    /// Two Escape presses within one second stop the active Pilot request.
    /// The first press only arms the chord when no hold is waiting.
    pub fn note_stop_escape(&mut self, now: Instant) -> bool {
        if self
            .last_escape_at
            .is_some_and(|last| now.duration_since(last) <= Duration::from_secs(1))
        {
            self.last_escape_at = None;
            return true;
        }
        self.last_escape_at = Some(now);
        false
    }

    pub fn should_draw_presence(&self) -> bool {
        self.open
            || self.is_running()
            || !self.annotations.is_empty()
            || self.mode.uses_play_lane()
            || !self.external_actors.is_empty()
    }

    /// Full project-scoped reset when the editor mounts another project.
    pub fn reset_for_project(&mut self) {
        let now = Instant::now();
        self.cancel_current(now, false);
        self.stop_play();
        self.open = true;
        self.mode = PilotMode::Build;
        self.phase = PilotPhase::Idle;
        self.session = None;
        self.session_config = None;
        self.session_rebuild_pending = false;
        self.submit_requested = false;
        self.hold = None;
        self.hold_decision = None;
        self.pending_calls.clear();
        self.annotations.clear();
        self.external_actors.clear();
        self.external_signature.clear();
        self.external_polled_at = None;
        self.action_log.clear();
        self.last_text.clear();
        self.last_reasoning.clear();
        self.input_text.clear();
        self.gesture_mutations = 0;
        self.last_tool_at = None;
        self.budget_used = 0;
        self.intent_active = false;
        self.show_stage = false;
        self.play_scene_revision = None;
        self.studio_plan = None;
        self.studio_project = None;
        self.studio_transition = None;
        self.studio_continue_requested = false;
        self.studio_reset_requested = false;
        self.studio_save_requested = false;
        self.last_anchor = PresenceAnchor::None;
        self.pilot_anchor = PresenceAnchor::None;
        self.last_caption.clear();
        self.pilot_caption.clear();
        self.play_wants_start = false;
        self.play_user_control = false;
        self.play_error = false;
        self.play_status_line.clear();
        self.last_escape_at = None;
        self.set_status_key("pilot.status.ready", false);
    }

    pub fn is_running(&self) -> bool {
        self.session.as_ref().is_some_and(PilotSession::is_running)
            || self.submit_requested
            || self.hold.is_some()
    }

    /// Wake cadence for the event-driven editor loop while Pilot needs live
    /// polling: Play frames/input, streaming model turns, holds, annotation
    /// expiry, cursor pulse or the shared external presence feed.
    pub fn poll_wake_interval(&self, now: Instant) -> Option<Duration> {
        if self.mode.uses_play_lane() && (self.play.is_some() || self.play_wants_start) {
            return Some(Duration::from_millis(16));
        }
        if self.is_running()
            || self.submit_requested
            || self.presence_animating(now)
            || !self.annotations.is_empty()
        {
            return Some(Duration::from_millis(40));
        }
        if self.open && self.show_external_feed {
            return Some(Duration::from_millis(150));
        }
        None
    }

    pub fn set_status_key(&mut self, key: &str, is_error: bool) {
        self.status_line = raf_core::i18n::t(key, self.language);
        self.status_is_error = is_error;
    }

    pub fn set_status_text(&mut self, text: impl Into<String>, is_error: bool) {
        self.status_line = text.into();
        self.status_is_error = is_error;
    }

    pub fn set_input_text(&mut self, text: String) {
        if text.chars().count() > raf_ai::pilot::PILOT_MAX_INTENT_CHARS {
            self.input_text = text
                .chars()
                .take(raf_ai::pilot::PILOT_MAX_INTENT_CHARS)
                .collect();
        } else {
            self.input_text = text;
        }
    }

    pub fn clear_input(&mut self) {
        self.input_text.clear();
    }

    /// Handles Pilot bar commands without touching the world. Submit, holds,
    /// gesture undo, Play start and cancellation are completed on the next
    /// frame poll where scene, session, ledger and runtime ports are borrowed.
    pub fn handle_command(&mut self, name: &str, now: Instant) -> PilotUiEffect {
        let mut effect = PilotUiEffect::default();
        if !name.starts_with("pilot.") {
            return effect;
        }
        match name {
            "pilot.expand" => {
                self.open = true;
                effect.consumed = true;
            }
            "pilot.collapse" => {
                self.open = false;
                effect.consumed = true;
            }
            "pilot.mode.build" => {
                self.request_mode(PilotMode::Build, now);
                effect.consumed = true;
            }
            "pilot.mode.guide" => {
                self.request_mode(PilotMode::Guide, now);
                effect.consumed = true;
            }
            "pilot.mode.play" => {
                self.request_mode(PilotMode::Play, now);
                effect.consumed = true;
            }
            "pilot.mode.operate" => {
                self.request_mode(PilotMode::Operate, now);
                effect.consumed = true;
            }
            "pilot.mode.studio" => {
                self.request_mode(PilotMode::Studio, now);
                effect.consumed = true;
            }
            "pilot.pace.precise" => {
                self.pace = PilotPace::Precise;
                effect.pace_changed = Some(self.pace);
                effect.consumed = true;
            }
            "pilot.pace.fluid" => {
                self.pace = PilotPace::Fluid;
                effect.pace_changed = Some(self.pace);
                effect.consumed = true;
            }
            "pilot.pace.turbo" => {
                self.pace = PilotPace::Turbo;
                effect.pace_changed = Some(self.pace);
                effect.consumed = true;
            }
            "pilot.permission.cycle" => {
                self.permission = self.permission.next();
                effect.permission_changed = Some(self.permission);
                effect.consumed = true;
            }
            "pilot.submit" => {
                self.submit_requested = true;
                effect.consumed = true;
            }
            "pilot.stop" => {
                self.cancel_current(now, true);
                effect.consumed = true;
            }
            "pilot.hold.confirm" | "pilot.confirm" => {
                if self.hold.is_some() {
                    self.hold_decision = Some(true);
                }
                effect.consumed = true;
            }
            "pilot.hold.cancel" | "pilot.cancel" => {
                if self.hold.is_some() {
                    self.hold_decision = Some(false);
                }
                effect.consumed = true;
            }
            "pilot.clear_annotations" => {
                self.annotations.clear();
                effect.consumed = true;
            }
            "pilot.play.takeover" | "pilot.takeover" | "pilot.play.release" | "pilot.release" => {
                self.play_user_control = matches!(name, "pilot.play.takeover" | "pilot.takeover");
                if let Some(play) = self.play.as_mut() {
                    play.release_input();
                }
                self.play_chips.clear();
                effect.consumed = true;
            }
            "pilot.undo.gesture" => {
                self.undo_gesture_requested = true;
                effect.consumed = true;
            }
            "pilot.studio.continue" => {
                if self.mode == PilotMode::Studio {
                    self.studio_continue_requested = true;
                    effect.consumed = true;
                }
            }
            "pilot.studio.reset" => {
                if self.mode == PilotMode::Studio {
                    self.studio_reset_requested = true;
                    effect.consumed = true;
                }
            }
            _ => {}
        }
        effect
    }

    fn request_mode(&mut self, mode: PilotMode, now: Instant) {
        if self.mode == mode {
            return;
        }
        if self.mode == PilotMode::Studio && mode != PilotMode::Studio {
            let mut paused = false;
            if let Some(plan) = self.studio_plan.as_mut() {
                if !plan.is_complete() && plan.status != raf_ai::pilot::studio::StudioPlanStatus::Paused {
                    plan.pause_current("Left Studio mode.", 0);
                    paused = true;
                }
            }
            if paused {
                if let Some(project_root) = self.studio_project.clone() {
                    let _ = self.studio_persist_plan(&project_root);
                }
            }
        }
        self.cancel_current(now, false);
        self.stop_play();
        self.mode = mode;
        if let Some(session) = self.session.as_mut() {
            session.set_mode(mode);
        }
        self.annotations.clear();
        self.play_user_control = false;
        self.play_chips.clear();
        self.pending_calls.clear();
        self.studio_transition = None;
        self.studio_continue_requested = false;
        self.studio_reset_requested = false;
        self.phase = PilotPhase::Idle;
        self.pilot_anchor = PresenceAnchor::None;
        self.last_anchor = PresenceAnchor::None;
        match mode {
            PilotMode::Play => {
                self.show_stage = true;
                self.play_wants_start = true;
                self.set_status_key("pilot.play.starting", false);
            }
            PilotMode::Operate => {
                self.show_stage = true;
                self.play_wants_start = true;
                self.set_status_key("pilot.status.ready", false);
            }
            PilotMode::Studio => {
                self.show_stage = false;
                self.play_wants_start = false;
                let key = self
                    .studio_plan
                    .as_ref()
                    .map(|plan| plan.status.label_key())
                    .unwrap_or("pilot.status.ready");
                let blocked = self
                    .studio_plan
                    .as_ref()
                    .is_some_and(|plan| plan.status == raf_ai::pilot::studio::StudioPlanStatus::Blocked);
                self.set_status_key(key, blocked);
            }
            PilotMode::Build | PilotMode::Guide => {
                self.show_stage = false;
                self.play_wants_start = false;
                self.set_status_key("pilot.status.ready", false);
            }
        }
    }

    pub fn cancel_current(&mut self, now: Instant, mark_stopped: bool) {
        if let Some(session) = self.session.as_mut() {
            session.interrupt();
        }
        if let Some(play) = self.play.as_mut() {
            play.release_input();
        }
        self.submit_requested = false;
        self.pending_calls.clear();
        if let Some(hold) = self.hold.take() {
            // The tool call is cancelled with the turn; no receipt is sent
            // after the request channel is dropped.
            let _ = hold;
        }
        self.hold_decision = None;
        self.intent_active = false;
        self.phase = PilotPhase::Idle;
        if mark_stopped && self.mode == PilotMode::Studio {
            if let Some(plan) = self.studio_plan.as_mut() {
                if !plan.is_complete() {
                    plan.pause_current("Stopped by the user.", 0);
                    self.studio_save_requested = true;
                }
            }
        }
        self.pilot_anchor = PresenceAnchor::None;
        self.pilot_caption.clear();
        self.last_anchor = PresenceAnchor::None;
        self.last_caption.clear();
        if mark_stopped {
            self.set_status_key("pilot.status.stopped", false);
        }
        let _ = now;
    }

    pub fn stop_play(&mut self) {
        if let Some(mut play) = self.play.take() {
            play.shutdown();
        }
        self.play_chips.clear();
        self.play_user_control = false;
        self.play_error = false;
        self.stage_cache = None;
        self.play_scene_revision = None;
        self.play_status_line.clear();
    }

    /// Adds local Guide annotations and returns the first resolved anchor for
    /// optional camera follow and cursor placement.
    pub fn add_annotations(
        &mut self,
        scene: &raf_core::scene::SceneGraph,
        specs: &[Value],
        now: Instant,
    ) -> PresenceAnchor {
        let color = self.pilot_actor.color;
        let mut first_anchor = PresenceAnchor::None;
        for spec in specs.iter().take(raf_ai::pilot::PILOT_MAX_GUIDE_ANNOTATIONS) {
            let Some(kind_raw) = spec.get("kind").and_then(Value::as_str) else {
                continue;
            };
            let kind = match kind_raw.to_ascii_lowercase().as_str() {
                "arrow" => PresenceAnnotationKind::Arrow,
                "box" => PresenceAnnotationKind::Box,
                "circle" => PresenceAnnotationKind::Circle,
                _ => PresenceAnnotationKind::Label,
            };
            let target_text = spec
                .get("target")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty());
            let mut anchor = target_text
                .and_then(|text| crate::pilot_world::resolve_entity_target(scene, text))
                .map(PresenceAnchor::Entity)
                .unwrap_or(PresenceAnchor::None);
            if matches!(anchor, PresenceAnchor::None) {
                if let Some(point) = spec.get("point").and_then(Value::as_array) {
                    let numbers = point
                        .iter()
                        .take(3)
                        .filter_map(Value::as_f64)
                        .map(|value| value as f32)
                        .collect::<Vec<_>>();
                    let space = spec
                        .get("space")
                        .and_then(Value::as_str)
                        .unwrap_or("world");
                    if space.eq_ignore_ascii_case("screen") && numbers.len() >= 2 {
                        anchor = PresenceAnchor::Viewport {
                            x: numbers[0].clamp(0.0, 1.0),
                            y: numbers[1].clamp(0.0, 1.0),
                        };
                    } else if numbers.len() >= 3 {
                        anchor = PresenceAnchor::World([numbers[0], numbers[1], numbers[2]]);
                    } else if numbers.len() == 2 && target_text.is_none() {
                        anchor = PresenceAnchor::Viewport {
                            x: numbers[0].clamp(0.0, 1.0),
                            y: numbers[1].clamp(0.0, 1.0),
                        };
                    }
                }
            }
            if matches!(first_anchor, PresenceAnchor::None) && !matches!(anchor, PresenceAnchor::None) {
                first_anchor = anchor.clone();
            }
            let label = spec
                .get("text")
                .and_then(Value::as_str)
                .map(|text| crate::pilot_world::short_caption(text, 120))
                .unwrap_or_default();
            let ttl_ms = spec
                .get("ttl_ms")
                .and_then(Value::as_u64)
                .unwrap_or(ANNOTATION_TTL_DEFAULT_MS)
                .clamp(ANNOTATION_TTL_MIN_MS, ANNOTATION_TTL_MAX_MS);
            let id = self.annotation_seq;
            self.annotation_seq = self.annotation_seq.wrapping_add(1);
            self.annotations.push(PresenceAnnotation {
                id,
                kind,
                anchor,
                label,
                color,
                created_at: now,
                expires_at: now + Duration::from_millis(ttl_ms),
                step: id as u32,
            });
        }
        if let PresenceAnchor::Entity(id) = &first_anchor {
            if let Some(node) = scene.get(*id) {
                self.pilot_caption = node.name.clone();
            }
        }
        first_anchor
    }

    pub fn push_log(&mut self, command: &str, summary: &str, ok: bool, changed: bool, risk: PilotRisk, held: bool) {
        let entry = PilotActionLogEntry {
            sequence: self.next_log_seq,
            command: command.to_string(),
            summary: summary.to_string(),
            ok,
            changed,
            risk,
            held,
        };
        self.next_log_seq = self.next_log_seq.wrapping_add(1);
        self.action_log.push_back(entry);
        while self.action_log.len() > 24 {
            self.action_log.pop_front();
        }
    }

    pub fn bar_view(&self, now: Instant) -> crate::panels::pilot_surface::PilotBarView {
        let hold = self.hold.as_ref().map(|hold| {
            let remaining = hold.deadline.saturating_duration_since(now);
            let seconds = ((remaining.as_millis() as u64 + 999) / 1000) as u32;
            let risk = raf_core::i18n::t(hold.risk.label_key(), self.language);
            let label = raf_core::i18n::t("pilot.hold.label", self.language)
                .replace("{command}", &hold.command_name)
                .replace("{risk}", &risk)
                .replace("{seconds}", &seconds.to_string());
            crate::panels::pilot_surface::PilotHoldView {
                command: hold.command_name.clone(),
                risk: hold.risk,
                seconds_left: seconds,
                label,
            }
        });
        let play_running = self
            .play
            .as_ref()
            .is_some_and(|play| matches!(play.status(), PilotPlayStatus::Running));
        let play_status = if self.mode.uses_play_lane() {
            if self.play_error {
                self.play_status_line.clone()
            } else if self.play.is_some() {
                self.play_status_line.clone()
            } else if self.play_wants_start {
                raf_core::i18n::t("pilot.play.starting", self.language)
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        let (studio_phase, studio_status_key, can_continue_studio, can_reset_studio) =
            if self.mode == PilotMode::Studio {
                if let Some(plan) = self.studio_plan.as_ref() {
                    let phase = plan
                        .current_phase()
                        .map(|phase| {
                            format!(
                                "{} · {}/{}",
                                raf_core::i18n::t(phase.title_key, self.language),
                                plan.phase_index() + 1,
                                plan.phase_count()
                            )
                        })
                        .unwrap_or_else(|| {
                            raf_core::i18n::t("pilot.studio.phase.complete", self.language)
                        });
                    let can_continue = plan.review_or_blocked() && !self.is_running();
                    (phase, Some(plan.status.label_key()), can_continue, true)
                } else {
                    (String::new(), None, false, false)
                }
            } else {
                (String::new(), None, false, false)
            };
        crate::panels::pilot_surface::PilotBarView {
            open: self.open,
            mode: self.mode,
            pace: self.pace,
            permission: self.permission,
            phase: self.phase,
            running: self.is_running(),
            input: self.input_text.clone(),
            status_line: self.status_line.clone(),
            status_is_error: self.status_is_error,
            hold,
            budget_used: self.budget_used,
            budget_max: self.budget_max,
            play_active: play_running || self.play.is_some(),
            play_status,
            play_error: self.play_error,
            play_ready: play_running,
            user_control: self.play_user_control,
            compact: false,
            can_undo_gesture: self.gesture_mutations > 0
                && !self.is_running()
                && self.mode != PilotMode::Play,
            has_annotations: !self.annotations.is_empty(),
            studio_phase,
            studio_status_key,
            can_continue_studio,
            can_reset_studio,
        }
    }

    /// Reads the shared CLI/MCP presence feed without polling faster than
    /// 150 ms. Returns true when the projected external roster changed.
    pub fn sync_external_presence(
        &mut self,
        project_root: &Path,
        now: Instant,
        now_ms: u64,
        show_cursors: bool,
    ) -> bool {
        if self
            .external_polled_at
            .is_some_and(|polled| now.duration_since(polled) < EXTERNAL_FEED_POLL)
        {
            return false;
        }
        self.external_polled_at = Some(now);
        let mut actors = Vec::new();
        if show_cursors {
            let path = project_root
                .join(raf_core::ATTACH_DIRECTORY)
                .join("agent_cursor_feed.json");
            if let Ok(raw) = std::fs::read_to_string(&path) {
                if let Ok(feed) = serde_json::from_str::<ExternalFeed>(&raw) {
                    let fresh = feed.enabled
                        && feed.version == 1
                        && now_ms.saturating_sub(feed.updated_at_ms) <= FEED_FRESH_MS;
                    if fresh {
                        let mut latest_cursor: HashMap<String, (f32, f32, u64)> = HashMap::new();
                        for event in &feed.events {
                            if let Some(cursor) = event.cursor.as_ref() {
                                if let Some(agent_id) = event.agent_id.as_deref() {
                                    latest_cursor.insert(
                                        agent_id.to_string(),
                                        (cursor.x as f32, cursor.y as f32, event.at_ms),
                                    );
                                }
                            }
                        }
                        let mut number_seen = 0u32;
                        for agent in &feed.agents {
                            // The built-in Pilot is rendered by the in-process
                            // presence layer; never duplicate it from the feed.
                            if agent.id == "pilot" || agent.harness.eq_ignore_ascii_case("editor") {
                                continue;
                            }
                            let state = agent.state.to_ascii_lowercase();
                            let alive = state == "alive"
                                || (state == "idle"
                                    && (if agent.expires_at_ms > 0 {
                                        now_ms <= agent.expires_at_ms
                                    } else {
                                        agent.last_seen_ms > 0
                                            && now_ms <= agent.last_seen_ms.saturating_add(30_000)
                                    }));
                            if !alive {
                                continue;
                            }
                            number_seen = number_seen.saturating_add(1);
                            let number = if agent.number > 0 { agent.number } else { number_seen };
                            let name = if agent.name.trim().is_empty() {
                                format!("Agent {number}")
                            } else {
                                agent.name.clone()
                            };
                            let cursor = latest_cursor.get(&agent.id).copied();
                            let anchor = cursor
                                .map(|(x, y, _)| PresenceAnchor::Screen { x, y })
                                .unwrap_or(PresenceAnchor::None);
                            let recent = cursor.is_some_and(|(_, _, at_ms)| {
                                now_ms >= at_ms && now_ms.saturating_sub(at_ms) < ACTION_PULSE_MS
                            });
                            let mut actor = PresenceActor {
                                id: format!("cli:{}", agent.id),
                                number,
                                name,
                                role: agent.role.clone(),
                                harness: agent.harness.clone(),
                                kind: PresenceKind::External,
                                color: palette_color(number % 8 + 1),
                                state: if recent {
                                    PresenceVisualState::Acting
                                } else if state == "alive" {
                                    PresenceVisualState::Idle
                                } else {
                                    PresenceVisualState::Paused
                                },
                                caption: String::new(),
                                anchor,
                                last_action_at: now,
                                pulse_until: None,
                                input_chips: Vec::new(),
                                action_count: 0,
                            };
                            if let Some((_, _, at_ms)) = cursor {
                                if recent {
                                    let remaining = ACTION_PULSE_MS.saturating_sub(now_ms.saturating_sub(at_ms));
                                    actor.pulse_until = Some(now + Duration::from_millis(remaining));
                                }
                            }
                            actors.push(actor);
                        }
                    }
                }
            }
        }
        let signature = actors
            .iter()
            .map(|actor| {
                format!(
                    "{}|{}|{}|{}|{}|{:?}",
                    actor.id,
                    actor.number,
                    actor.name,
                    actor.state as u8,
                    actor.anchor_key(),
                    actor.pulse_until.is_some()
                )
            })
            .collect::<Vec<_>>()
            .join(";");
        let changed = signature != self.external_signature;
        self.external_signature = signature;
        self.external_actors = actors;
        changed
    }

    pub fn sync_presence_surface(
        &mut self,
        palette: StudioUiPalette,
        window: EditorRect,
        canvas: EditorRect,
        scene: Option<&raf_core::scene::SceneGraph>,
        view_projection: Option<glam::Mat4>,
        now: Instant,
        show_cursors: bool,
        show_annotations: bool,
    ) {
        self.palette = palette;
        self.presence_rect = window;
        self.annotations.retain(|annotation| !annotation.expired(now));
        self.pilot_actor.color = palette.tokens().accent_hot;
        self.pilot_actor.color[3] = 255;
        self.pilot_actor.anchor = self.pilot_anchor.clone();
        self.pilot_actor.caption = self.pilot_caption.clone();
        let pilot_visible = self.open
            || self.is_running()
            || !self.annotations.is_empty()
            || self.mode.uses_play_lane();
        let mut actors = Vec::new();
        if pilot_visible {
            actors.push(self.pilot_actor.clone());
        }
        actors.extend(self.external_actors.iter().cloned());
        let surface = crate::pilot_presence::build_presence_surface(
            palette,
            window,
            canvas,
            scene,
            view_projection,
            &actors,
            &self.annotations,
            now,
            self.language,
            show_cursors,
            show_annotations,
        );
        self.presence_host.set_surface(surface);
        self.last_presence_build = now;
    }

    pub fn presence_layer(
        &mut self,
        scale_factor: f32,
        target_size: [u32; 2],
    ) -> EditorUiLayer<'_> {
        let rect = self.presence_rect;
        EditorUiLayer {
            host: &mut self.presence_host,
            target_rect: rect.to_physical(scale_factor, target_size),
            logical_size: rect.logical_size(),
            raster_scale: scale_factor.max(1.0),
        }
    }

    /// Latest Play frame as a CPU canvas layer for the editor viewport Stage.
    pub fn stage_canvas_layer(
        &mut self,
        canvas: EditorRect,
        scale_factor: f32,
        target_size: [u32; 2],
    ) -> Option<EditorCanvasLayer> {
        if !self.show_stage {
            return None;
        }
        let frame = self.play.as_ref()?.latest_frame()?;
        let needs_refresh = self
            .stage_cache
            .as_ref()
            .is_none_or(|(seq, _, size)| *seq != frame.seq || *size != [u32::from(frame.width), u32::from(frame.height)]);
        if needs_refresh {
            let output = Arc::new(SceneFrameOutput::CpuPixels(frame.pixels.clone()));
            self.stage_cache = Some((frame.seq, output, [u32::from(frame.width), u32::from(frame.height)]));
        }
        let (_, output, size) = self.stage_cache.as_ref()?;
        Some(EditorCanvasLayer {
            output: Arc::clone(output),
            source_size: *size,
            target_rect: canvas.to_physical(scale_factor, target_size),
        })
    }

    pub fn presence_animating(&self, now: Instant) -> bool {
        self.pilot_actor
            .pulse_until
            .is_some_and(|until| now < until)
            || self
                .external_actors
                .iter()
                .any(|actor| actor.pulse_until.is_some_and(|until| now < until))
    }

    pub fn refresh_pilot_actor(&mut self, now: Instant) {
        self.pilot_actor.color = self.palette.tokens().accent_hot;
        self.pilot_actor.color[3] = 255;
        let language = self.language;
        if self.hold.is_some() {
            self.pilot_actor.state = PresenceVisualState::Holding;
            self.pilot_caption = self.hold_caption.clone();
            return;
        }
        if self.mode == PilotMode::Play || (self.mode.is_unified() && self.show_stage) {
            self.pilot_anchor = PresenceAnchor::Viewport { x: 0.5, y: 0.18 };
            if let Some(play) = self.play.as_ref() {
                match play.status() {
                    PilotPlayStatus::Running if self.play_user_control => {
                        self.pilot_actor.state = PresenceVisualState::Paused;
                        self.pilot_caption = raf_core::i18n::t("pilot.play.user_control", language);
                        self.pilot_actor.input_chips.clear();
                    }
                    PilotPlayStatus::Running => {
                        self.pilot_actor.state = PresenceVisualState::Playing;
                        self.pilot_caption = self.play_chips.join(" ");
                        self.pilot_actor.input_chips = self.play_chips.clone();
                    }
                    PilotPlayStatus::Error => {
                        self.pilot_actor.state = PresenceVisualState::Error;
                        self.pilot_caption = String::new();
                        self.pilot_actor.input_chips.clear();
                    }
                    PilotPlayStatus::Starting | PilotPlayStatus::Handshaking => {
                        self.pilot_actor.state = PresenceVisualState::Thinking;
                        self.pilot_caption = raf_core::i18n::t("pilot.play.handshaking", language);
                        self.pilot_actor.input_chips.clear();
                    }
                    PilotPlayStatus::Stopped => {
                        self.pilot_actor.state = PresenceVisualState::Idle;
                        self.pilot_caption.clear();
                        self.pilot_actor.input_chips.clear();
                    }
                }
            } else {
                self.pilot_actor.state = if self.play_error {
                    PresenceVisualState::Error
                } else {
                    PresenceVisualState::Idle
                };
                self.pilot_caption.clear();
                self.pilot_actor.input_chips.clear();
            }
            return;
        }
        self.pilot_actor.input_chips.clear();
        if self.is_running() {
            self.pilot_actor.state = match self.phase {
                PilotPhase::Idle => PresenceVisualState::Acting,
                PilotPhase::Thinking => PresenceVisualState::Thinking,
                PilotPhase::Acting => PresenceVisualState::Acting,
                PilotPhase::Error => PresenceVisualState::Error,
            };
            if matches!(self.pilot_actor.state, PresenceVisualState::Acting) {
                self.pilot_caption = self.last_caption.clone();
                if self.last_anchor.is_some() {
                    self.pilot_anchor = self.last_anchor.clone();
                }
            } else if matches!(self.pilot_actor.state, PresenceVisualState::Thinking) {
                self.pilot_anchor = self.last_anchor.clone();
                self.pilot_caption.clear();
            } else {
                self.pilot_anchor = PresenceAnchor::None;
            }
        } else if self.phase == PilotPhase::Error && self.status_is_error {
            self.pilot_actor.state = PresenceVisualState::Error;
            self.pilot_anchor = self.last_anchor.clone();
        } else {
            self.pilot_actor.state = PresenceVisualState::Idle;
            self.pilot_actor.input_chips.clear();
            self.pilot_anchor = PresenceAnchor::None;
            self.pilot_caption.clear();
        }
        let _ = now;
    }
}

trait PresenceAnchorKey {
    fn anchor_key(&self) -> String;
}

impl PresenceAnchorKey for PresenceActor {
    fn anchor_key(&self) -> String {
        match &self.anchor {
            PresenceAnchor::Entity(id) => format!("entity:{}", id.0),
            PresenceAnchor::World(point) => format!("world:{:.2},{:.2},{:.2}", point[0], point[1], point[2]),
            PresenceAnchor::Viewport { x, y } => format!("viewport:{:.3},{:.3}", x, y),
            PresenceAnchor::Screen { x, y } => format!("screen:{:.3},{:.3}", x, y),
            PresenceAnchor::None => "none".to_string(),
        }
    }
}

#[derive(Debug, Default, serde::Deserialize)]
struct ExternalFeed {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    updated_at_ms: u64,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    agents: Vec<ExternalAgent>,
    #[serde(default)]
    events: Vec<ExternalEvent>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct ExternalAgent {
    #[serde(default)]
    id: String,
    #[serde(default)]
    number: u32,
    #[serde(default)]
    name: String,
    #[serde(default)]
    role: String,
    #[serde(default)]
    harness: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    last_seen_ms: u64,
    #[serde(default)]
    expires_at_ms: u64,
}

#[derive(Debug, Default, serde::Deserialize)]
struct ExternalEvent {
    #[serde(default)]
    at_ms: u64,
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    cursor: Option<ExternalCursor>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct ExternalCursor {
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
}
