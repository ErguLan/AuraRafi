//! Native input and retained presentation for the application-wide Agent workspace.

use crate::agent_preview::{AgentPreview, PreviewTarget};
use crate::agent_service::AgentService;
use crate::agent_workspace_layout::{
    WorkspaceDivider, WorkspaceGeometry, WorkspaceLayout, WorkspaceResize,
};
use crate::agent_workspace_surface::{
    build_workspace_surface, build_workspace_surface_with_navigation,
    with_confirmation, workspace_tokens,
    EditorOpenFeedback, EvidenceTab, WorkspaceConfirmation,
};
use crate::editor_layout::EditorRect;
use crate::panels::agent_surface::{AgentPaintScope, AgentSurfaceTransition, AGENT_ACCENT_LAYER_Z};
use crate::panels::ai_chat::AgentAction;
use crate::studio_surface::HubSurfaceProject;
use raf_core::config::AgentTransitionStyle;
use raf_core::{EngineSettings, InputKey, InputOwner, InputRegionId, InputRouter};
use raf_render::api_graphic_basic::ui_surface::{
    DirectUiSurfaceHost, NativeGraphicsContext, NativeUiInputBridge, StudioUiPalette, UiAction,
};
use raf_render::api_graphic_basic::EditorUiLayer;
use raf_ui::UiRect;
use std::path::PathBuf;
use std::time::Instant;

#[derive(PartialEq)]
struct LabFieldKey {
    logical_size: [f32; 2],
    palette: StudioUiPalette,
    document: u64,
    graph_version: u64,
    selected: Option<uuid::Uuid>,
    selected_pin: Option<usize>,
}

pub(crate) enum AgentWorkspaceIntent {
    Back,
    Projects,
    RetryEditor,
    OpenEditor(PathBuf),
    Settings,
    Window(raf_ui::UiWindowCommand),
    StartAllProjects,
    CloseProjects(Option<PathBuf>),
    Laboratory(String),
    LeaveLaboratory(PathBuf, raf_core::session::SessionId),
}

pub(crate) struct AgentWorkspaceSurfaceHost {
    host: DirectUiSurfaceHost,
    rect: EditorRect,
    started: Instant,
    last_key: String,
    scroll: f32,
    evidence: EvidenceTab,
    review_open: bool,
    confirmation: Option<WorkspaceConfirmation>,
    layout: WorkspaceLayout,
    resize: WorkspaceResize,
    pub preview: AgentPreview,
    release_canvas: bool,
    frame_requested: bool,
    lab_field_key: Option<LabFieldKey>,
    thumbnails: crate::agent_media::AgentThumbnails,
    /// One-shot entrance state for the Agent workspace.
    entrance: AgentSurfaceTransition,
    /// Base snapshot used to fade the retained workspace surface in place.
    entrance_paint: AgentPaintScope,
    /// Host clock used to derive a frame delta without adding a timer.
    entrance_tick: Instant,
}

impl AgentWorkspaceSurfaceHost {
    pub fn new(
        graphics: &NativeGraphicsContext<'_>,
        rect: EditorRect,
        palette: StudioUiPalette,
        service: &AgentService,
        projects: &[HubSurfaceProject],
        settings: &EngineSettings,
    ) -> Self {
        let surface = build_workspace_surface(
            palette,
            service,
            projects,
            settings,
            rect.logical_size().map(|value| value as f32),
            0.0,
            0,
            EvidenceTab::Changes,
            rect.width >= 1200.0,
        );
        Self {
            host: graphics.create_ui_host(surface, [9, 9, 10, 255]),
            rect,
            started: Instant::now(),
            last_key: String::new(),
            scroll: 0.0,
            evidence: EvidenceTab::Changes,
            review_open: rect.width >= 1200.0,
            confirmation: None,
            layout: WorkspaceLayout::default(),
            resize: WorkspaceResize::default(),
            preview: AgentPreview::default(),
            release_canvas: false,
            frame_requested: false,
            lab_field_key: None,
            thumbnails: Default::default(),
            entrance: AgentSurfaceTransition::default(),
            entrance_paint: AgentPaintScope::default(),
            entrance_tick: Instant::now(),
        }
    }

    fn owner(&self) -> InputOwner {
        InputOwner::RetainedUi(InputRegionId::from_static("native.agent.workspace"))
    }

    pub fn reset(&mut self, router: &mut InputRouter) {
        self.resize.cancel(router);
        self.preview.cancel_input(router);
        router.cancel_owner(self.owner());
        self.host
            .session_mut()
            .reset_interaction_for_surface_change(None);
        self.scroll = 0.0;
        self.last_key.clear();
        self.confirmation = None;
        self.entrance_paint.clear();
        self.entrance_tick = Instant::now();
        self.frame_requested = true;
    }

    /// Starts the one-shot entrance for a newly opened Agent workspace. Split
    /// from `reset` because confirmation dialogs also reset input without
    /// replaying the opening motion.
    pub fn begin_entrance(&mut self, style: AgentTransitionStyle, reduced_motion: bool) {
        self.entrance.begin(style, reduced_motion);
        self.entrance_paint.clear();
        self.entrance_tick = Instant::now();
        self.last_key.clear();
        self.frame_requested = true;
    }

    pub fn geometry(&self, service: &AgentService) -> WorkspaceGeometry {
        let workspace = service.selected_workspace().filter(|w| !w.closing);
        self.layout.resolve(
            [self.rect.width, self.rect.height],
            self.review_open && workspace.is_some(),
            workspace.is_some_and(|w| w.panel.borrow().sidebar_open),
        )
    }

    fn sync_laboratory_field(
        &mut self,
        laboratory: Option<&crate::electronics_controller::NativeElectronicsEditor>,
        palette: StudioUiPalette,
        logical_size: [f32; 2],
        project_rail: f32,
    ) {
        use crate::electronics_lab_field::{paint, texture_size, Field, IMAGE_KEY};
        let field = laboratory.and_then(|editor| {
            let field_size = crate::electronics_lab_surface::field_size(
                UiRect::new(
                    0.0,
                    0.0,
                    (logical_size[0] - project_rail).max(1.0),
                    (logical_size[1] - 140.0).max(1.0),
                ),
                editor.lab.view,
            )?;
            Some((editor, field_size))
        });
        let key = field.map(|(editor, logical_size)| LabFieldKey {
            logical_size,
            palette,
            document: editor.lab_fingerprint(),
            graph_version: editor.lab.graph_version,
            selected: editor.lab.selected,
            selected_pin: editor.lab.selected_pin,
        });
        if self.lab_field_key == key {
            return;
        }
        self.lab_field_key = key;
        if let Some((editor, [width, height])) = field {
            let size = texture_size(width, height);
            let pixels = paint(
                &Field::new(&editor.lab, width, height),
                size,
                &workspace_tokens(palette),
            );
            if let Err(error) = self.host.images_mut().insert_rgba(IMAGE_KEY, size, pixels) {
                tracing::warn!(%error, "Electronics signal map could not be registered");
            }
        } else {
            self.host.images_mut().remove(IMAGE_KEY);
        }
    }

    fn sync_evidence_images(&mut self, service: &AgentService) {
        let changed = match service.selected_workspace() {
            Some(workspace) => self.thumbnails.sync(
                &mut self.host,
                Some((workspace.project.path.as_path(), &workspace.panel.borrow())),
            ),
            None => self.thumbnails.sync(&mut self.host, None),
        };
        self.frame_requested |= changed || self.thumbnails.pending();
    }

    pub fn sync_preview(&mut self, service: &AgentService, now: Instant) {
        let target = service
            .selected_workspace()
            .filter(|w| !w.closing && w.project.project_type == raf_core::ProjectType::Game)
            .and_then(|w| {
                let document = w
                    .panel
                    .borrow()
                    .document_id()
                    .unwrap_or(w.registry.active_session);
                w.documents
                    .contains_key(&document.0.to_string())
                    .then(|| PreviewTarget {
                        root: w.project.path.clone(),
                        document,
                    })
            });
        self.release_canvas |= self.preview.sync(
            target,
            self.review_open && self.evidence == EvidenceTab::Preview,
            now,
        );
    }
    pub fn close_preview(&mut self) {
        if self.evidence == EvidenceTab::Preview {
            self.evidence = EvidenceTab::Changes;
            self.last_key.clear();
        }
        self.release_canvas |= self.preview.close();
    }
    pub fn suspend_preview_input(&mut self, router: &mut InputRouter) {
        self.preview.cancel_input(router);
        self.resize.cancel(router);
    }
    pub fn preview_rect(&self, service: &AgentService) -> Option<EditorRect> {
        self.preview
            .visible
            .then(|| self.geometry(service).preview_rect())
            .flatten()
            .map(|r| EditorRect::new(self.rect.x + r.x, self.rect.y + r.y, r.width, r.height))
    }
    pub fn take_release_canvas(&mut self) -> bool {
        std::mem::take(&mut self.release_canvas)
    }
    pub fn take_frame_request(&mut self) -> bool {
        std::mem::take(&mut self.frame_requested)
    }

    pub fn sync(
        &mut self,
        rect: EditorRect,
        palette: StudioUiPalette,
        service: &AgentService,
        projects: &[HubSurfaceProject],
        settings: &EngineSettings,
        laboratory: Option<&crate::electronics_controller::NativeElectronicsEditor>,
        editor_open: &EditorOpenFeedback,
    ) {
        self.rect = rect;
        let now = Instant::now();
        let delta = (now - self.entrance_tick).as_secs_f32().clamp(0.0, 0.1);
        self.entrance_tick = now;
        self.entrance
            .advance(delta, settings.prefers_reduced_motion);
        self.sync_preview(service, Instant::now());
        self.sync_evidence_images(service);
        let logical_size = rect.logical_size().map(|value| value as f32);
        let project_rail = self.layout.resolve(logical_size, false, false).projects;
        self.sync_laboratory_field(laboratory, palette, logical_size, project_rail);
        // A chat whose workspace is on screen has been seen: only hidden or
        // background conversations keep their completion notification.
        let chat_visible = laboratory.is_none()
            || laboratory
                .is_some_and(|editor| editor.lab.view == crate::electronics_lab::LabView::Chat);
        if chat_visible {
            if let Some(workspace) = service.selected_workspace() {
                if !workspace.closing {
                    workspace.panel.borrow_mut().mark_active_session_viewed();
                }
            }
        }
        let loading = service.loading()
            || (service
                .selected
                .as_deref()
                .is_some_and(|p| service.is_closing(p))
                && service.selected_close_error().is_none())
            || service
                .selected_workspace()
                .is_some_and(|w| w.panel.borrow().opening);
        let animating = loading || service.has_working_indicator();
        let phase = if animating && !settings.prefers_reduced_motion {
            (self.started.elapsed().as_millis() / 80 % 12) as u8
        } else {
            0
        };
        let panel_key = service.selected_workspace().map(|w| {
            let mut panel = w.panel.borrow_mut();
            panel.spinner_step = phase;
            (
                panel.visual_revision(),
                panel.history.active_index,
                panel.runtime.message_revision(),
                panel.input_text.clone(),
                panel.model_menu_open,
                panel.mode_menu_open,
                panel.add_model_open,
                panel.sidebar_open,
                panel.review_writes,
                panel.opening,
                panel.saved_revision,
                panel.save_error.clone(),
            )
        });
        let key = format!(
            "{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}",
            rect,
            palette,
            settings.language,
            service.revision,
            service.selected,
            panel_key,
            self.scroll,
            phase,
            self.evidence,
            self.review_open,
            self.confirmation,
            self.layout,
            editor_open,
            laboratory.map(|editor| (
                editor.lab.version,
                editor.lab_fingerprint(),
                editor.analysis_running()
            )),
            (
                settings.agent_mode,
                settings.font_size,
                settings.ui_scale,
                settings.prefers_reduced_motion,
                settings.high_contrast,
                settings.opaque_chrome()
            )
        );
        if key == self.last_key {
            self.paint_entrance(rect);
            return;
        }
        self.host
            .set_environment(crate::agent_workspace_surface_host::environment(
                settings,
                rect.logical_size().map(|value| value as f32),
            ));
        self.host.set_surface(with_confirmation(
            build_workspace_surface_with_navigation(
                palette,
                service,
                projects,
                settings,
                rect.logical_size().map(|value| value as f32),
                self.scroll,
                phase,
                self.evidence,
                self.review_open,
                &self.layout,
                laboratory,
                editor_open,
            ),
            rect.logical_size().map(|v| v as f32),
            self.confirmation.as_ref(),
        ));
        if self.entrance.needs_paint() {
            self.entrance_paint.clear();
            self.paint_entrance(rect);
        }
        if self.confirmation.is_some()
            && !self
                .host
                .session()
                .interaction
                .focus
                .has_focus("agent.workspace.confirmation.accept")
        {
            self.host
                .session_mut()
                .interaction
                .focus
                .request_focus("agent.workspace.confirmation.cancel");
        }
        if let Some(workspace) = service.selected_workspace() {
            let panel = workspace.panel.borrow();
            let controls = &mut self.host.session_mut().interaction.controls;
            controls.set_text("agent.input", &panel.input_text, 16_384);
            controls.set_text("agent.image.crop", &panel.crop_spec, 64);
            controls.set_text("agent.new-model.id", &panel.new_model_id, 256);
            controls.set_text("agent.model.query", &panel.model_query, 128);
        }
        self.last_key = key;
    }

    pub fn process_input(
        &mut self,
        input: &NativeUiInputBridge,
        router: &mut InputRouter,
        service: &mut AgentService,
        settings: &mut EngineSettings,
    ) -> Vec<AgentWorkspaceIntent> {
        let language = settings.language;
        if self.confirmation.is_none() {
            let geometry = self.geometry(service);
            // The splitter and camera acquire their own pointer ownership before
            // RafUI sees the snapshot, preventing click-through into the chat.
            let before = self.layout;
            if service.selected_lab_target().is_none()
                && self
                    .resize
                    .input(input.snapshot(), router, geometry, &mut self.layout)
            {
                if self.layout != before {
                    self.last_key.clear();
                    self.frame_requested = true;
                }
                return Vec::new();
            }
            if let Some(rect) = self.preview_rect(service) {
                let snapshot = input.snapshot();
                let hovered = snapshot.pointer_position.is_some_and(|p| {
                    UiRect::new(rect.x, rect.y, rect.width, rect.height).contains(p)
                });
                if hovered && snapshot.button_pressed(raf_core::PointerButton::Secondary) {
                    self.host.session_mut().interaction.focus.clear_focus();
                    router.release_keyboard(self.owner());
                }
                let changed = self.preview.input(
                    snapshot,
                    router,
                    UiRect::new(rect.x, rect.y, rect.width, rect.height),
                );
                self.frame_requested |= changed;
                if self.preview.navigating || (hovered && snapshot.scroll_delta[1] != 0.0) {
                    return Vec::new();
                }
            }
        } else {
            self.suspend_preview_input(router);
        }
        let actions = self.host.process_routed_input(
            self.rect.logical_size(),
            input.scale_factor() as f32,
            |key| raf_core::i18n::t(key, language),
            input,
            router,
            self.owner(),
            UiRect::new(self.rect.x, self.rect.y, self.rect.width, self.rect.height),
        );
        let mut intents = Vec::new();
        let modal_was_open = self.confirmation.is_some();
        if modal_was_open && input.snapshot().key_pressed(InputKey::Escape) {
            self.reset(router);
            return intents;
        }
        for action in actions {
            if modal_was_open || self.confirmation.is_some() {
                if let UiAction::Command { name } = &action.action {
                    match name.as_str() {
                        "agent.workspace.confirmation.accept" => {
                            if let Some(confirmation) = self.confirmation.take() {
                                intents.push(match confirmation {
                                    WorkspaceConfirmation::StartAll => {
                                        AgentWorkspaceIntent::StartAllProjects
                                    }
                                    WorkspaceConfirmation::CloseAll => {
                                        AgentWorkspaceIntent::CloseProjects(None)
                                    }
                                    WorkspaceConfirmation::CloseProject(path) => {
                                        AgentWorkspaceIntent::CloseProjects(Some(path))
                                    }
                                });
                                self.reset(router);
                            }
                        }
                        "agent.workspace.confirmation.cancel" => self.reset(router),
                        _ => {}
                    }
                }
                continue;
            }
            match action.action {
                UiAction::Custom { channel, payload }
                    if channel == "agent.workspace.close-project" =>
                {
                    if let Some(path) = payload.get("path").and_then(|v| v.as_str()) {
                        self.reset(router);
                        self.confirmation =
                            Some(WorkspaceConfirmation::CloseProject(PathBuf::from(path)));
                    }
                }
                UiAction::Custom { channel, payload } if channel == "agent.workspace.project" => {
                    if let Some(path) = payload.get("path").and_then(|v| v.as_str()) {
                        if let Some((current, session, _)) = service.selected_lab_target() {
                            if current != std::path::Path::new(path) {
                                intents.push(AgentWorkspaceIntent::LeaveLaboratory(
                                    current.to_owned(),
                                    session,
                                ));
                            }
                        }
                        service.request(PathBuf::from(path));
                        self.reset(router);
                    }
                }
                UiAction::Command { name } => match name.as_str() {
                    command if command.starts_with("agent.model.provider.select:") => {
                        let selection = command["agent.model.provider.select:".len()..]
                            .split_once(':')
                            .and_then(|(provider_id, value)| {
                                crate::native_workbench::ai_provider_from_id(provider_id)
                                    .map(|provider| (provider, value))
                            });
                        let changed = selection.as_ref().is_some_and(|(provider, value)| {
                            crate::panels::ai_model_options::apply_model_selection(
                                settings, *provider, *value, true,
                            )
                        });
                        if let Some(workspace) = service.selected_workspace() {
                            let mut panel = workspace.panel.borrow_mut();
                            panel.model_menu_open = false;
                            panel.add_model_open = false;
                            panel.model_query.clear();
                            if changed {
                                panel.selected_model =
                                    crate::panels::ai_chat::MODEL_SENTINEL.to_string();
                                panel.settings_changed = true;
                            }
                            if let Some((provider, value)) = selection {
                                panel.remember_recent_model(provider, value);
                            }
                        }
                    }
                    command if command.starts_with("agent.model.provider.pin:") => {
                        let changed = command["agent.model.provider.pin:".len()..]
                            .split_once(':')
                            .and_then(|(provider_id, value)| {
                                crate::native_workbench::ai_provider_from_id(provider_id)
                                    .map(|provider| (provider, value))
                            })
                            .is_some_and(|(provider, value)| {
                                crate::panels::ai_model_options::apply_model_pin(
                                    settings, provider, value,
                                )
                            });
                        if changed {
                            if let Some(workspace) = service.selected_workspace() {
                                workspace.panel.borrow_mut().settings_changed = true;
                            }
                        }
                    }
                    command if command.starts_with("agent.lab.") => {
                        intents.push(AgentWorkspaceIntent::Laboratory(
                            command["agent.lab.".len()..].to_owned(),
                        ));
                    }
                    "agent.workspace.tab.preview" => {
                        self.evidence = EvidenceTab::Preview;
                        self.review_open = true;
                        self.layout.review = self.layout.review.max(480.0);
                    }
                    "agent.workspace.preview.close" => self.review_open = false,
                    "agent.workspace.preview.fit" => {
                        self.preview.request_fit();
                        self.frame_requested = true;
                    }
                    name if name.starts_with("agent.workspace.resize.") => {
                        if let Some((part, value)) = name
                            .trim_start_matches("agent.workspace.resize.")
                            .split_once(':')
                        {
                            let divider = match part {
                                "projects" => Some(WorkspaceDivider::Projects),
                                "sessions" => Some(WorkspaceDivider::Sessions),
                                "review" => Some(WorkspaceDivider::Review),
                                _ => None,
                            };
                            if let Some(divider) = divider {
                                if value == "reset" {
                                    let defaults = WorkspaceLayout::default();
                                    match divider {
                                        WorkspaceDivider::Projects => {
                                            self.layout.projects = defaults.projects
                                        }
                                        WorkspaceDivider::Sessions => {
                                            self.layout.sessions = defaults.sessions
                                        }
                                        WorkspaceDivider::Review => {
                                            self.layout.review = defaults.review
                                        }
                                    }
                                } else if let Ok(delta) = value.parse::<f32>() {
                                    self.layout.adjust(divider, delta, self.geometry(service));
                                }
                            }
                        }
                    }
                    "agent.workspace.start-all" | "agent.workspace.close-all" => {
                        self.reset(router);
                        self.confirmation = Some(if name == "agent.workspace.start-all" {
                            WorkspaceConfirmation::StartAll
                        } else {
                            WorkspaceConfirmation::CloseAll
                        });
                    }
                    "window.drag" => intents.push(AgentWorkspaceIntent::Window(
                        raf_ui::UiWindowCommand::BeginDrag,
                    )),
                    "window.minimize" => intents.push(AgentWorkspaceIntent::Window(
                        raf_ui::UiWindowCommand::Minimize,
                    )),
                    "window.maximize" => intents.push(AgentWorkspaceIntent::Window(
                        raf_ui::UiWindowCommand::ToggleMaximize,
                    )),
                    "window.close" => {
                        intents.push(AgentWorkspaceIntent::Window(raf_ui::UiWindowCommand::Close))
                    }
                    "agent.workspace.back" => intents.push(AgentWorkspaceIntent::Back),
                    "agent.workspace.projects" => intents.push(AgentWorkspaceIntent::Projects),
                    "agent.workspace.editor.retry" => {
                        intents.push(AgentWorkspaceIntent::RetryEditor)
                    }
                    "agent.workspace.settings" => intents.push(AgentWorkspaceIntent::Settings),
                    "agent.workspace.editor" => {
                        if let Some(path) = service.selected.clone() {
                            intents.push(AgentWorkspaceIntent::OpenEditor(path));
                        }
                    }
                    "agent.workspace.retry" => service.retry_open(),
                    "agent.workspace.review" => self.review_open = !self.review_open,
                    "agent.workspace.review.close" => self.review_open = false,
                    "agent.workspace.projects.rail" => self.layout.toggle_projects(),
                    "agent.workspace.tab.changes" => self.evidence = EvidenceTab::Changes,
                    "agent.workspace.tab.world" => self.evidence = EvidenceTab::World,
                    "agent.workspace.tab.artifacts" => self.evidence = EvidenceTab::Artifacts,
                    "agent.workspace.tab.verification" => self.evidence = EvidenceTab::Verification,
                    "agent.workspace.save.retry" => {
                        if let Some(workspace) = service.selected_workspace_mut() {
                            for document in workspace.documents.values() {
                                document.save.borrow_mut().retry();
                            }
                        }
                    }
                    _ => {
                        if let Some(mut action) =
                            crate::native_workbench::parse_agent_action(&name, language)
                        {
                            if let Some(workspace) = service.selected_workspace() {
                                if let AgentAction::InsertImageReference(_, selection) = &mut action {
                                    let interaction = &mut self.host.session_mut().interaction;
                                    *selection = Some(interaction.controls.text_edit("agent.input").selection());
                                    interaction.focus.request_focus("agent.input");
                                }
                                let reset = matches!(
                                    action,
                                    AgentAction::NewChat | AgentAction::SelectSession(_)
                                );
                                let toggles_custom =
                                    matches!(&action, AgentAction::ToggleAddModel);
                                workspace.panel.borrow_mut().apply_action(action, settings);
                                if reset {
                                    self.reset(router);
                                    self.host
                                        .session_mut()
                                        .interaction
                                        .focus
                                        .request_focus("agent.input");
                                }
                                if toggles_custom
                                    && workspace.panel.borrow().add_model_open
                                {
                                    self.host
                                        .session_mut()
                                        .interaction
                                        .focus
                                        .request_focus("agent.new-model.id");
                                }
                            }
                        }
                    }
                },
                UiAction::SetText { key, value } => {
                    let action = match key.as_str() {
                        key if key.starts_with("lab.output-value:") => {
                            intents.push(AgentWorkspaceIntent::Laboratory(format!(
                                "{}:{value}",
                                &key[4..]
                            )));
                            None
                        }
                        "agent.input" => Some(AgentAction::SetInput(value)),
                        "agent.image.crop" => Some(AgentAction::SetCrop(value)),
                        key if key.starts_with("agent.question.custom") => {
                            Some(AgentAction::SetQuestionAnswer(value))
                        }
                        "agent.new-model.id" => Some(AgentAction::SetNewModelId(value)),
                        "agent.model.query" => Some(AgentAction::SetModelQuery(value)),
                        _ => None,
                    };
                    if let (Some(action), Some(workspace)) = (action, service.selected_workspace())
                    {
                        workspace.panel.borrow_mut().apply_action(action, settings);
                    }
                }
                UiAction::SetSelect { key, value, .. } => {
                    let action = match key.as_str() {
                        "agent.model" => Some(AgentAction::SelectModel(value)),
                        "agent.mode" => match value.as_str() {
                            "inspect" => {
                                Some(AgentAction::SetMode(raf_ai::provider::AgentMode::Inspect))
                            }
                            "plan" => Some(AgentAction::SetMode(raf_ai::provider::AgentMode::Plan)),
                            "active" => {
                                Some(AgentAction::SetMode(raf_ai::provider::AgentMode::Active))
                            }
                            _ => None,
                        },
                        _ => None,
                    };
                    if let (Some(action), Some(workspace)) = (action, service.selected_workspace())
                    {
                        workspace.panel.borrow_mut().apply_action(action, settings);
                    }
                }
                UiAction::SetSelectOpen { id, open } => {
                    let mut focus_query = false;
                    if let Some(workspace) = service.selected_workspace() {
                        let mut panel = workspace.panel.borrow_mut();
                        panel.close_menus();
                        match id.as_str() {
                            "agent.model.trigger" => {
                                panel.model_menu_open = open;
                                if open {
                                    panel.model_query.clear();
                                    focus_query = true;
                                }
                            }
                            "agent.mode.trigger" => panel.mode_menu_open = open,
                            _ => {}
                        }
                    }
                    if focus_query {
                        self.host
                            .session_mut()
                            .interaction
                            .focus
                            .request_focus("agent.model.query");
                    }
                }
                UiAction::ScrollTo { id, offset } if id == "agent.history" => {
                    if (offset[1] - self.scroll).abs() >= 48.0 {
                        self.scroll = offset[1].max(0.0);
                    } else {
                        continue;
                    }
                }
                _ => {}
            }
            self.last_key.clear();
            self.frame_requested = true;
        }
        if !modal_was_open && self.confirmation.is_none() {
            if let Some(workspace) = service.selected_workspace().filter(|w| !w.closing) {
                let mut panel = workspace.panel.borrow_mut();
                let dropped_on_composer = input.snapshot().pointer_position.is_some_and(|point| {
                    self.host.layout_rect("agent.composer").is_some_and(|rect| {
                        rect.contains([point[0] - self.rect.x, point[1] - self.rect.y])
                    })
                });
                if dropped_on_composer && !input.dropped_files().is_empty() {
                    panel.apply_action(
                        AgentAction::AttachFiles(input.dropped_files().to_vec()),
                        settings,
                    );
                    self.last_key.clear();
                }
                if input.snapshot().modifiers.command_modifier()
                    && input.snapshot().window_focused
                    && router.keyboard_owner() == Some(self.owner())
                    && input.snapshot().key_pressed(InputKey::V)
                    && !input.has_clipboard_text()
                    && self
                        .host
                        .session()
                        .interaction
                        .focus
                        .has_focus("agent.input")
                {
                    panel.apply_action(AgentAction::PasteImage, settings);
                    self.last_key.clear();
                }
                if input.snapshot().key_pressed(InputKey::Escape) {
                    panel.close_menus();
                    if self.rect.width < 1200.0 {
                        self.review_open = false;
                    }
                    self.last_key.clear();
                }
                if input.snapshot().key_pressed(InputKey::Enter)
                    && !input.snapshot().modifiers.shift
                    && self
                        .host
                        .session()
                        .interaction
                        .focus
                        .has_focus("agent.input")
                {
                    panel.apply_action(AgentAction::Submit, settings);
                    self.last_key.clear();
                }
                if panel.take_open_settings_request() {
                    intents.push(AgentWorkspaceIntent::Settings);
                }
            }
        }
        intents
    }

    /// True while the one-shot workspace entrance still owes frames. The
    /// native loop uses this to keep presenting until the tween settles; it is
    /// false at rest, so the Agent workspace does not repaint when idle.
    pub fn has_entrance_motion(&self) -> bool {
        self.entrance.is_animating()
    }

    /// Applies opacity and the accent layer to the live retained surface. The
    /// workspace builders are not rerun per frame.
    fn paint_entrance(&mut self, rect: EditorRect) {
        if !self.entrance.needs_paint() {
            return;
        }
        if !self.entrance_paint.is_valid() {
            let base = UiRect::new(0.0, 0.0, rect.width.max(1.0), rect.height.max(1.0));
            if !self
                .entrance_paint
                .capture(self.host.surface(), "agent.workspace.root", base)
            {
                return;
            }
        }
        let paint = self.entrance.paint();
        let accents = self.entrance.accents();
        let rainbow = self.entrance.rainbow();
        let surface = self.host.surface_mut();
        self.entrance_paint
            .apply(surface, &paint, false, &accents, rainbow, AGENT_ACCENT_LAYER_Z);
        self.frame_requested |= self.entrance.is_animating();
        self.entrance.mark_painted();
    }

    pub fn has_active_text_repeat(&self) -> bool {
        self.host.has_active_text_repeat()
    }
    pub fn cursor_hint(&self) -> raf_ui::UiCursorIcon {
        if self.resize.active() || self.resize.hovered.is_some() {
            return raf_ui::UiCursorIcon::ResizeHorizontal;
        }
        self.host.cursor_hint()
    }
    pub fn compositor_layer(&mut self, scale: f32, size: [u32; 2]) -> EditorUiLayer<'_> {
        let mut logical_rect = self.rect;
        if self.entrance.needs_paint() {
            let paint = self.entrance.paint();
            let paint_scale = paint.scale.clamp(0.0, 1.0);
            let width = (self.rect.width * paint_scale).max(1.0);
            let height = (self.rect.height * paint_scale).max(1.0);
            logical_rect = EditorRect::new(
                self.rect.x + (self.rect.width - width) * 0.5 + paint.offset[0],
                self.rect.y + (self.rect.height - height) * 0.5 + paint.offset[1],
                width,
                height,
            );
        }
        EditorUiLayer {
            host: &mut self.host,
            target_rect: logical_rect.to_physical(scale, size),
            logical_size: self.rect.logical_size(),
            raster_scale: scale.max(1.0),
        }
    }
}

fn environment(settings: &EngineSettings, size: [f32; 2]) -> raf_ui::UiEnvironment {
    let mut environment = raf_ui::UiEnvironment::default();
    environment.viewport_size = size;
    environment.font_size = settings.font_size;
    environment.ui_scale = settings.ui_scale;
    environment.prefers_reduced_motion = settings.prefers_reduced_motion;
    environment.high_contrast = settings.high_contrast;
    environment.reduce_transparency = settings.opaque_chrome();
    environment.color_mode = match settings.theme {
        raf_core::Theme::Light => raf_ui::UiColorMode::Light,
        _ => raf_ui::UiColorMode::Dark,
    };
    environment
}
