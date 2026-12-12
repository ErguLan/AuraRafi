//! Native retained Project Hub surface.
//!
//! The Hub is part of the same migration boundary as the editor: RafUI owns
//! the document and interaction state, while Winit owns the window and the
//! application boundary executes project creation/opening.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use raf_core::config::Language;
use raf_core::i18n::t;
use raf_core::project::{EditorViewMode, Project, ProjectType, RecentProjectEntry, RecentProjects};
use raf_core::{InputOwner, InputRegionId, InputRouter};
use raf_render::api_graphic_basic::ui_surface::{
    DirectUiSurfaceHost, NativeGraphicsContext, NativeUiInputBridge, UiAction, UiDispatchedAction,
    UiSurfaceImageStore,
};
use raf_render::api_graphic_basic::EditorUiLayer;
use raf_ui::UiRect;
use winit::event_loop::EventLoopProxy;

use crate::editor_layout::{EditorFrameLayout, EditorRect};
use crate::folder_picker;
use crate::settings_surface::SettingsSection;
use crate::studio_surface::{
    build_hub_surface_with_model, clamp_context_menu_position, clamp_menu_position,
    hub_visible_featured, hub_visible_projects, hub_visible_recent, HubPendingAdopt,
    HubProjectCreateError, HubSurfaceFilter, HubSurfaceModel, HubSurfaceProject,
    HUB_CONTEXT_MENU_SIZE, HUB_CREATE_BRIEF_MAX_LENGTH, HUB_GET_IN_MENU_SIZE,
};
use raf_ui::UiWindowCommand;

const HUB_CLEAR: [u8; 4] = [8, 11, 15, 255];
const MAX_TEXT_LENGTH: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeStudioIntent {
    RetryOpen,
    CancelOpen,
    OpenAgents(Option<PathBuf>),
    Window(UiWindowCommand),
    OpenSettings {
        section: SettingsSection,
    },
    Open(PathBuf),
    Duplicate(PathBuf),
    Forget(PathBuf),
    AdoptProject {
        path: PathBuf,
        name: String,
        project_type: ProjectType,
    },
    Create {
        name: String,
        parent: PathBuf,
        project_type: ProjectType,
        initial_view: EditorViewMode,
        with_agent: bool,
        /// Agent brief captured by the Hub. `None` means a normal project or a
        /// blank Agent build with no written brief.
        brief: Option<String>,
    },
}

pub struct NativeStudioSurface {
    region: InputRegionId,
    rect: EditorRect,
    host: DirectUiSurfaceHost,
    model: HubSurfaceModel,
    last_model: Option<HubSurfaceModel>,
    pointer_position: Option<[f32; 2]>,
    palette: raf_render::api_graphic_basic::ui_surface::StudioUiPalette,
    language: Language,
    discovery: Option<Receiver<HubSurfaceModel>>,
    /// Kept so a background refresh can wake the event loop when it finishes.
    wakeup: Option<EventLoopProxy<()>>,
    /// What the create-path field currently displays. The full path is shown
    /// while editing; a middle-elided path is shown at rest.
    last_path_display: Option<String>,
    reduced_motion: bool,
    motion_started: std::time::Instant,
}

impl NativeStudioSurface {
    pub fn new(
        graphics: &NativeGraphicsContext<'_>,
        rect: EditorRect,
        palette: raf_render::api_graphic_basic::ui_surface::StudioUiPalette,
        wakeup: Option<EventLoopProxy<()>>,
    ) -> Self {
        let mut model = HubSurfaceModel::default();
        model.create_path = default_project_location().to_string_lossy().to_string();
        model.create_path_is_project =
            is_project_directory(std::path::Path::new(&model.create_path));
        model.create_active = true;
        model.discovery_pending = true;
        let surface = build_hub_surface_with_model(palette, &model);
        let mut host = graphics.create_ui_host(surface, HUB_CLEAR);
        load_hub_images(host.images_mut());
        let mut studio = Self {
            region: InputRegionId::from_static("native.editor.studio"),
            rect,
            host,
            model,
            last_model: None,
            pointer_position: None,
            palette,
            language: Language::English,
            discovery: None,
            wakeup,
            last_path_display: None,
            reduced_motion: false,
            motion_started: std::time::Instant::now(),
        };
        studio.start_discovery();
        studio
    }

    pub fn owner(&self) -> InputOwner {
        InputOwner::RetainedUi(self.region)
    }

    pub fn sync(
        &mut self,
        layout: EditorFrameLayout,
        palette: raf_render::api_graphic_basic::ui_surface::StudioUiPalette,
    ) {
        self.poll_discovery();
        if self.model.opening_project.is_some() {
            self.model.opening_size = [layout.window.width, layout.window.height];
            self.model.opening_step = if self.model.opening_error.is_none() && !self.reduced_motion
            {
                (self.motion_started.elapsed().as_millis() / 80 % 12) as u8
            } else {
                0
            };
        }
        self.rect = layout.window;
        self.model.window_size = [layout.window.width, layout.window.height];
        let active = self.host.session().interaction.focus.active.as_deref();
        let name_focused = active == Some("hub.create.name");
        let brief_focused = active == Some("hub.create.brief");
        if self.model.create_name_focused != name_focused
            || self.model.create_brief_focused != brief_focused
        {
            self.model.create_name_focused = name_focused;
            self.model.create_brief_focused = brief_focused;
            self.last_model = None;
        }
        let hovered = self.host.session().interaction.focus.hovered.as_deref();
        let name_hovered = hovered == Some("hub.create.name");
        let brief_hovered = hovered == Some("hub.create.brief");
        let path_hovered = hovered == Some("hub.create.path");
        if self.model.create_name_hovered != name_hovered
            || self.model.create_brief_hovered != brief_hovered
            || self.model.create_path_hovered != path_hovered
        {
            self.model.create_name_hovered = name_hovered;
            self.model.create_brief_hovered = brief_hovered;
            self.model.create_path_hovered = path_hovered;
            self.last_model = None;
        }
        // The path field shows the full path while it is being edited and a
        // middle-elided version at rest, so the leaf folder stays readable.
        let path_display = self.create_path_display();
        if self.last_path_display.as_deref() != Some(path_display.as_str()) {
            self.host.session_mut().interaction.controls.set_text(
                "hub.create.path",
                &path_display,
                MAX_TEXT_LENGTH,
            );
            self.last_path_display = Some(path_display.clone());
        }
        let palette_changed = self.palette != palette;
        self.palette = palette;
        if self.last_model.as_ref() == Some(&self.model) && !palette_changed {
            return;
        }
        let surface = build_hub_surface_with_model(palette, &self.model);
        self.host.set_surface(surface);
        if !self.model.create_with_agent || self.model.create_advanced_open {
            self.host.session_mut().interaction.controls.set_text(
                "hub.create.name",
                &self.model.create_name,
                MAX_TEXT_LENGTH,
            );
        }
        if self.model.create_with_agent {
            self.host.session_mut().interaction.controls.set_text(
                "hub.create.brief",
                &self.model.create_brief,
                HUB_CREATE_BRIEF_MAX_LENGTH,
            );
        }
        self.host.session_mut().interaction.controls.set_text(
            "hub.create.path",
            &path_display,
            MAX_TEXT_LENGTH,
        );
        self.host.session_mut().interaction.controls.set_text(
            "hub.search",
            &self.model.search_query,
            MAX_TEXT_LENGTH,
        );
        self.last_path_display = Some(path_display);
        self.last_model = Some(self.model.clone());
    }

    fn create_path_display(&self) -> String {
        let focused =
            self.host.session().interaction.focus.active.as_deref() == Some("hub.create.path");
        if focused {
            self.model.create_path.clone()
        } else {
            elide_middle_path(&self.model.create_path)
        }
    }

    pub fn set_environment(&mut self, environment: raf_ui::UiEnvironment) {
        self.reduced_motion = environment.prefers_reduced_motion;
        self.host.set_environment(environment);
    }

    pub fn has_interactive_hover(&self) -> bool {
        self.host.has_interactive_hover()
    }

    pub fn set_language(&mut self, language: Language) {
        if self.language == language {
            return;
        }
        self.language = language;
        self.last_model = None;
    }

    /// Mirrors the Agent readiness computed from the committed engine
    /// settings. It only gates the Agent Build path; creating without the
    /// Agent keeps working with no AI provider configured.
    pub fn set_agent_build_available(&mut self, available: bool) {
        if self.model.create_ai_ready == available {
            return;
        }
        self.model.create_ai_ready = available;
        self.last_model = None;
    }

    pub fn set_agent_build_label(&mut self, label: String) {
        if self.model.create_ai_label == label {
            return;
        }
        self.model.create_ai_label = label;
        self.last_model = None;
    }

    /// Creates the project without an Agent run after the user confirms that
    /// no model is configured. The brief remains available for a later Build.
    fn create_without_agent(&mut self, intents: &mut Vec<NativeStudioIntent>) {
        self.model.create_ai_confirm = false;
        let parent = PathBuf::from(self.model.create_path.trim());
        let brief = self.model.create_brief.trim().to_string();
        let mut name = if self.model.create_name.trim().is_empty() {
            derive_project_name(&brief)
        } else {
            self.model.create_name.trim().to_string()
        };
        if name.is_empty() {
            name = fallback_project_name();
        }
        if !valid_project_name(&name) {
            self.model.create_error = Some(HubProjectCreateError::NameInvalid);
            return;
        }
        if parent.as_os_str().is_empty() {
            self.model.create_error = Some(HubProjectCreateError::LocationRequired);
            return;
        }
        if parent.join(&name).exists() {
            self.model.create_name = unique_project_name(&parent, &name);
            self.model.create_name_auto = false;
            self.model.create_error = Some(HubProjectCreateError::NameInUseSuggested);
            return;
        }
        self.model.create_error = None;
        intents.push(NativeStudioIntent::Create {
            name,
            parent,
            project_type: ProjectType::Game,
            initial_view: self.model.create_initial_view,
            with_agent: false,
            brief: None,
        });
    }

    pub fn set_create_error(&mut self, detail: impl Into<String>) {
        let error = Some(HubProjectCreateError::CreationFailed(detail.into()));
        if self.model.create_error == error {
            return;
        }
        self.model.create_error = error;
        self.last_model = None;
    }

    pub fn set_project_opening(&mut self, project: Option<String>, error: Option<String>) {
        if self.model.opening_project != project {
            self.host
                .session_mut()
                .reset_interaction_for_surface_change(None);
        }
        self.model.opening_project = project;
        self.model.opening_error = error;
        self.last_model = None;
    }

    pub fn reset_for_hub(&mut self, open_create: bool) {
        // Returning to the Hub refreshes the project list in the background.
        // The scan never runs on the event-loop thread, so a slow or network
        // path cannot stall the editor while the cached list stays visible.
        self.model.create_error = None;
        self.model.filter = HubSurfaceFilter::All;
        self.model.search_query.clear();
        self.model.context_project = None;
        self.model.context_menu_position = None;
        self.model.context_confirm_forget = false;
        self.model.hovered_project_path = None;
        self.model.create_type_menu_open = false;
        self.model.create_advanced_open = false;
        self.model.create_initial_view = EditorViewMode::View3d;
        self.model.get_in_menu_open = false;
        self.model.get_in_menu_position = None;
        self.model.pending_adopt = None;
        self.model.pending_open_error = None;
        if self.model.create_path.trim().is_empty() {
            self.model.create_path = default_project_location().to_string_lossy().to_string();
        }
        self.refresh_create_path_target();
        self.model.create_active = open_create;
        self.last_model = None;
        self.last_path_display = None;
        self.pointer_position = None;
        self.start_discovery();
    }

    fn refresh_create_path_target(&mut self) {
        self.model.create_path_is_project =
            is_project_directory(std::path::Path::new(self.model.create_path.trim()));
    }

    pub fn model_snapshot(&self) -> HubSurfaceModel {
        self.model.clone()
    }

    pub fn needs_surface_sync(&self) -> bool {
        self.last_model.as_ref() != Some(&self.model)
    }

    pub fn has_active_motion(&self) -> bool {
        self.host.has_active_motion()
            || (self.model.opening_project.is_some()
                && self.model.opening_error.is_none()
                && !self.reduced_motion)
    }

    /// Starts a background project scan. Discovery is asynchronous on purpose:
    /// returning to the Hub must refresh the list without blocking the event
    /// loop on slow or network filesystems.
    fn start_discovery(&mut self) {
        if self.discovery.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let wakeup = self.wakeup.clone();
        let spawned = std::thread::Builder::new()
            .name("raf-hub-discovery".to_string())
            .spawn(move || {
                let _ = sender.send(discover_hub_model());
                if let Some(wakeup) = wakeup {
                    let _ = wakeup.send_event(());
                }
            });
        if spawned.is_ok() {
            self.discovery = Some(receiver);
            self.model.discovery_pending = true;
            self.last_model = None;
        } else {
            self.model.discovery_pending = false;
        }
    }

    fn poll_discovery(&mut self) {
        let Some(receiver) = self.discovery.as_ref() else {
            return;
        };
        match receiver.try_recv() {
            Ok(discovered) => {
                self.model.total_projects = discovered.total_projects;
                self.model.game_projects = discovered.game_projects;
                self.model.electronics_projects = discovered.electronics_projects;
                self.model.featured_project = discovered.featured_project;
                self.model.recent_activity = discovered.recent_activity;
                self.model.projects = discovered.projects;
                self.model.discovery_pending = false;
                self.last_model = None;
                self.discovery = None;
            }
            Err(TryRecvError::Disconnected) => {
                self.model.discovery_pending = false;
                self.last_model = None;
                self.discovery = None;
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    pub fn has_active_text_repeat(&self) -> bool {
        self.host.has_active_text_repeat()
    }

    pub fn process_input(
        &mut self,
        input: &NativeUiInputBridge,
        router: &mut InputRouter,
    ) -> Vec<NativeStudioIntent> {
        self.pointer_position = input.snapshot().pointer_position;
        self.dismiss_context_menu_outside_press(input);
        self.dismiss_get_in_menu_outside_press(input);
        let model = &self.model;
        let language = self.language;
        let actions = self.host.process_routed_input(
            self.rect.logical_size(),
            input.scale_factor() as f32,
            |key| resolve_hub_text(key, &model, language),
            input,
            router,
            self.owner(),
            UiRect::new(self.rect.x, self.rect.y, self.rect.width, self.rect.height),
        );
        let had_actions = !actions.is_empty();
        let mut intents = Vec::new();
        for action in actions {
            self.handle_action(action, &mut intents);
        }
        if input.snapshot().key_pressed(raf_core::InputKey::Escape) {
            if self.model.pending_open_error.is_some() {
                self.model.pending_open_error = None;
            } else if self.model.pending_adopt.is_some() {
                self.model.pending_adopt = None;
            } else {
                if self.model.opening_project.is_some() {
                    intents.push(NativeStudioIntent::CancelOpen);
                }
                self.model.create_type_menu_open = false;
                self.close_context_menu();
                self.close_get_in_menu();
                self.model.search_query.clear();
            }
            self.last_model = None;
        }
        if had_actions {
            self.last_model = None;
        }
        intents
    }

    pub fn compositor_layer(
        &mut self,
        scale_factor: f32,
        target_size: [u32; 2],
    ) -> EditorUiLayer<'_> {
        EditorUiLayer {
            host: &mut self.host,
            target_rect: self.rect.to_physical(scale_factor, target_size),
            logical_size: self.rect.logical_size(),
            raster_scale: scale_factor.max(1.0),
        }
    }

    fn forget_project_local(&mut self, path: &std::path::Path) {
        self.model
            .projects
            .retain(|item| item.path.as_path() != path);
        self.model
            .recent_activity
            .retain(|item| item.path.as_path() != path);
        if self
            .model
            .featured_project
            .as_ref()
            .is_some_and(|item| item.path.as_path() == path)
        {
            self.model.featured_project = self.model.projects.first().cloned();
        }
        self.model.total_projects = self.model.projects.len();
        self.model.game_projects = self
            .model
            .projects
            .iter()
            .filter(|item| item.project_type == ProjectType::Game)
            .count();
        self.model.electronics_projects = self
            .model
            .total_projects
            .saturating_sub(self.model.game_projects);
    }

    fn close_context_menu(&mut self) {
        self.model.context_project = None;
        self.model.context_menu_position = None;
        self.model.context_confirm_forget = false;
    }

    fn close_get_in_menu(&mut self) {
        self.model.get_in_menu_open = false;
        self.model.get_in_menu_position = None;
    }

    pub(crate) fn set_open_error(&mut self, detail: impl Into<String>) {
        self.model.pending_adopt = None;
        self.model.pending_open_error = Some(detail.into());
        self.last_model = None;
    }

    fn begin_open_folder(&mut self, path: PathBuf, intents: &mut Vec<NativeStudioIntent>) {
        if !path.is_dir() {
            self.set_open_error(t("app.hub_open_error_missing_folder", self.language));
            return;
        }
        self.model.create_path = path.to_string_lossy().to_string();
        self.refresh_create_path_target();
        if path.join(Project::META_FILE).is_file() {
            match Project::load(&path) {
                Ok(_) => intents.push(NativeStudioIntent::Open(path)),
                Err(error) => self.set_open_error(format!(
                    "{} {error}",
                    t("app.hub_open_error_unreadable", self.language)
                )),
            }
            return;
        }
        let Some(name) = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .filter(|name| !name.is_empty())
        else {
            self.set_open_error(t("app.hub_open_error_invalid_project", self.language));
            return;
        };
        self.model.pending_adopt = Some(HubPendingAdopt {
            path,
            name,
            project_type: self.model.create_project_type,
        });
        self.last_model = None;
    }

    fn begin_open_ron(&mut self, file: PathBuf, intents: &mut Vec<NativeStudioIntent>) {
        let is_project_meta = file
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case(Project::META_FILE));
        let Some(parent) = file.parent().map(|parent| parent.to_path_buf()) else {
            self.set_open_error(t("app.hub_open_error_invalid_project", self.language));
            return;
        };
        if !is_project_meta {
            self.set_open_error(t("app.hub_open_error_invalid_project", self.language));
            return;
        }
        match Project::load(&parent) {
            Ok(_) => {
                self.model.create_path = parent.to_string_lossy().to_string();
                self.refresh_create_path_target();
                intents.push(NativeStudioIntent::Open(parent));
            }
            Err(error) => self.set_open_error(format!(
                "{} {error}",
                t("app.hub_open_error_unreadable", self.language)
            )),
        }
    }

    /// A press anywhere outside the placed "Get in" menu dismisses it.
    fn dismiss_get_in_menu_outside_press(&mut self, input: &NativeUiInputBridge) {
        if !self.model.get_in_menu_open {
            return;
        }
        if input.snapshot().pointer_pressed_buttons.is_empty() {
            return;
        }
        let Some(pointer) = input.snapshot().pointer_position else {
            return;
        };
        let Some(anchor) = self.model.get_in_menu_position else {
            return;
        };
        // The trigger lives in the top bar; a press there is a toggle, not an
        // outside dismissal.
        if pointer[1] < 64.0 {
            return;
        }
        let placed = clamp_menu_position(anchor, self.model.window_size, HUB_GET_IN_MENU_SIZE);
        let inside = pointer[0] >= placed[0]
            && pointer[1] >= placed[1]
            && pointer[0] <= placed[0] + HUB_GET_IN_MENU_SIZE[0]
            && pointer[1] <= placed[1] + HUB_GET_IN_MENU_SIZE[1];
        if !inside {
            self.close_get_in_menu();
            self.last_model = None;
        }
    }

    /// A press anywhere outside the placed context menu dismisses it, matching
    /// the desktop menu contract instead of requiring the explicit command.
    fn dismiss_context_menu_outside_press(&mut self, input: &NativeUiInputBridge) {
        if self.model.context_project.is_none() {
            return;
        }
        if input.snapshot().pointer_pressed_buttons.is_empty() {
            return;
        }
        let Some(pointer) = input.snapshot().pointer_position else {
            return;
        };
        let Some(anchor) = self.model.context_menu_position else {
            return;
        };
        let placed = clamp_context_menu_position(anchor, self.model.window_size);
        let inside = pointer[0] >= placed[0]
            && pointer[1] >= placed[1]
            && pointer[0] <= placed[0] + HUB_CONTEXT_MENU_SIZE[0]
            && pointer[1] <= placed[1] + HUB_CONTEXT_MENU_SIZE[1];
        if !inside {
            self.model.context_project = None;
            self.model.context_menu_position = None;
            self.model.context_confirm_forget = false;
            self.last_model = None;
        }
    }

    fn handle_action(
        &mut self,
        dispatched: UiDispatchedAction,
        intents: &mut Vec<NativeStudioIntent>,
    ) {
        if self.model.opening_project.is_some() {
            match &dispatched.action {
                UiAction::Command { name } if name == "hub.open.retry" => {
                    intents.push(NativeStudioIntent::RetryOpen)
                }
                UiAction::Command { name } if name == "hub.open.cancel" => {
                    intents.push(NativeStudioIntent::CancelOpen)
                }
                _ => {}
            }
            return;
        }
        if self.model.pending_adopt.is_some() {
            match &dispatched.action {
                UiAction::Command { name } if name == "hub.adopt.confirm" => {
                    if let Some(adopt) = self.model.pending_adopt.take() {
                        intents.push(NativeStudioIntent::AdoptProject {
                            path: adopt.path,
                            name: adopt.name,
                            project_type: adopt.project_type,
                        });
                    }
                }
                UiAction::Command { name } if name == "hub.adopt.cancel" => {
                    self.model.pending_adopt = None;
                }
                _ => {}
            }
            return;
        }
        if self.model.pending_open_error.is_some() {
            if let UiAction::Command { name } = &dispatched.action {
                if name == "hub.open-error.close" {
                    self.model.pending_open_error = None;
                }
            }
            return;
        }
        match dispatched.action {
            UiAction::SetText { key, value } => match key.as_str() {
                "hub.create.name" => {
                    self.model.create_name_auto = value.trim().is_empty();
                    self.model.create_name = value;
                    self.model.create_error = None;
                }
                "hub.create.brief" => {
                    self.model.create_brief = value.clone();
                    if self.model.create_name_auto {
                        self.model.create_name = derive_project_name(&value);
                    }
                    self.model.create_error = None;
                }
                "hub.create.path" => {
                    self.model.create_path = value;
                    self.model.create_error = None;
                    self.refresh_create_path_target();
                }
                "hub.search" => self.model.search_query = value,
                _ => {}
            },
            UiAction::Command { name } => match name.as_str() {
                "window.drag" => {
                    intents.push(NativeStudioIntent::Window(UiWindowCommand::BeginDrag))
                }
                "window.minimize" => {
                    intents.push(NativeStudioIntent::Window(UiWindowCommand::Minimize))
                }
                "window.maximize" => {
                    intents.push(NativeStudioIntent::Window(UiWindowCommand::ToggleMaximize))
                }
                "window.close" => intents.push(NativeStudioIntent::Window(UiWindowCommand::Close)),
                "window.system-menu" => {
                    intents.push(NativeStudioIntent::Window(UiWindowCommand::ShowSystemMenu))
                }
                "hub.settings" => {
                    self.close_get_in_menu();
                    intents.push(NativeStudioIntent::OpenSettings {
                        section: SettingsSection::Appearance,
                    });
                }
                "hub.create.ai-settings" | "hub.create.ai-configure" => {
                    self.model.create_ai_confirm = false;
                    self.close_get_in_menu();
                    intents.push(NativeStudioIntent::OpenSettings {
                        section: SettingsSection::Ai,
                    });
                }
                "hub.create.ai-cancel" => {
                    self.model.create_ai_confirm = false;
                }
                "hub.create.ai-continue" => {
                    self.create_without_agent(intents);
                }
                "hub.agents" => {
                    self.close_get_in_menu();
                    intents.push(NativeStudioIntent::OpenAgents(None));
                }
                "hub.create.agent-toggle" => {
                    self.model.create_with_agent = !self.model.create_with_agent;
                    self.model.create_ai_confirm = false;
                    self.model.create_error = None;
                    if self.model.create_with_agent {
                        // Build only targets Game projects. Keeping the stale
                        // Electronics selection would make the brief lie.
                        self.model.create_project_type = ProjectType::Game;
                        self.model.create_type_menu_open = false;
                        if self.model.create_name.trim().is_empty() {
                            self.model.create_name = derive_project_name(&self.model.create_brief);
                            self.model.create_name_auto = true;
                        }
                        self.host
                            .session_mut()
                            .interaction
                            .focus
                            .request_focus("hub.create.brief");
                    } else {
                        self.host
                            .session_mut()
                            .interaction
                            .focus
                            .request_focus("hub.create.name");
                    }
                }
                "hub.new" => {
                    if self.model.get_in_menu_open {
                        self.close_get_in_menu();
                    } else {
                        self.close_context_menu();
                        self.model.get_in_menu_open = true;
                        let anchor = self.pointer_position.unwrap_or([0.0, 0.0]);
                        // Drop the menu below the trigger instead of covering it.
                        let anchor = [anchor[0], anchor[1] + 28.0];
                        self.model.get_in_menu_position = Some(clamp_menu_position(
                            anchor,
                            self.model.window_size,
                            HUB_GET_IN_MENU_SIZE,
                        ));
                    }
                }
                "hub.getin.new" => {
                    self.close_get_in_menu();
                    self.model.create_active = true;
                    self.model.create_error = None;
                    self.model.create_type_menu_open = false;
                    self.host
                        .session_mut()
                        .interaction
                        .focus
                        .request_focus(if self.model.create_with_agent {
                            "hub.create.brief"
                        } else {
                            "hub.create.name"
                        });
                }
                "hub.getin.open-folder" => {
                    self.close_get_in_menu();
                    let current = self.model.create_path.clone();
                    if let Some(path) = folder_picker::pick_project_folder(&current) {
                        self.begin_open_folder(path, intents);
                    }
                }
                "hub.getin.open-file" => {
                    self.close_get_in_menu();
                    let current = self.model.create_path.clone();
                    if let Some(file) = folder_picker::pick_project_file(&current) {
                        self.begin_open_ron(file, intents);
                    }
                }
                "hub.new-game" => {
                    self.model.create_active = true;
                    self.model.create_project_type = ProjectType::Game;
                    self.model.create_type_menu_open = false;
                    self.model.create_error = None;
                }
                "hub.new-electronics" => {
                    self.model.create_active = true;
                    self.model.create_project_type = ProjectType::Electronics;
                    self.model.create_with_agent = false;
                    self.model.create_type_menu_open = false;
                    self.model.create_error = None;
                }
                "hub.projects" | "hub.view-all" => {
                    self.model.filter = HubSurfaceFilter::All;
                    self.model.create_active = false;
                    self.close_context_menu();
                    self.close_get_in_menu();
                }
                "hub.filter-all" => self.model.filter = HubSurfaceFilter::All,
                "hub.filter-games" => self.model.filter = HubSurfaceFilter::Game,
                "hub.filter-electronics" => self.model.filter = HubSurfaceFilter::Electronics,
                "hub.context-open" => {
                    if let Some(project) = self.model.context_project.take() {
                        intents.push(NativeStudioIntent::Open(project.path));
                    }
                    self.close_context_menu();
                }
                "hub.context-duplicate" => {
                    if let Some(project) = self.model.context_project.take() {
                        intents.push(NativeStudioIntent::Duplicate(project.path));
                    }
                    self.close_context_menu();
                }
                "hub.context-forget" => {
                    if !self.model.context_confirm_forget {
                        self.model.context_confirm_forget = true;
                    } else if let Some(project) = self.model.context_project.take() {
                        let path = project.path;
                        self.forget_project_local(&path);
                        self.close_context_menu();
                        intents.push(NativeStudioIntent::Forget(path));
                    }
                }
                "hub.context-close" => {
                    self.close_context_menu();
                }
                "hub.create.type-menu" => {
                    self.model.create_type_menu_open = !self.model.create_type_menu_open;
                    self.model.create_active = true;
                }
                "hub.create.game" => {
                    self.model.create_project_type = ProjectType::Game;
                    self.model.create_type_menu_open = false;
                }
                "hub.create.electronics" => {
                    self.model.create_project_type = ProjectType::Electronics;
                    self.model.create_with_agent = false;
                    self.model.create_type_menu_open = false;
                }
                "hub.create.advanced-toggle" => {
                    self.model.create_advanced_open = !self.model.create_advanced_open;
                    self.model.create_type_menu_open = false;
                    self.model.create_active = true;
                    self.model.create_error = None;
                }
                "hub.create.advanced.view.2d" => {
                    self.model.create_initial_view = EditorViewMode::View2d;
                    self.model.create_type_menu_open = false;
                    self.model.create_active = true;
                    self.model.create_error = None;
                }
                "hub.create.advanced.view.3d" => {
                    self.model.create_initial_view = EditorViewMode::View3d;
                    self.model.create_type_menu_open = false;
                    self.model.create_active = true;
                    self.model.create_error = None;
                }
                "hub.create.choose-path" => {
                    let current = self.model.create_path.clone();
                    if let Some(path) = folder_picker::pick_folder(&current) {
                        self.model.create_path = path.to_string_lossy().to_string();
                        self.model.create_error = None;
                        self.refresh_create_path_target();
                    }
                }
                "hub.create.submit" => {
                    let parent = PathBuf::from(self.model.create_path.trim());
                    // The same row doubles as the "open existing project"
                    // entry point: a project folder opens, anything else
                    // creates a new project inside that parent folder.
                    if self.model.create_path_is_project {
                        self.model.create_error = None;
                        intents.push(NativeStudioIntent::Open(parent));
                    } else if self.model.create_with_agent {
                        if !self.model.create_ai_ready {
                            self.model.create_ai_confirm = true;
                            return;
                        }
                        let brief = self.model.create_brief.trim().to_string();
                        let explicit = self.model.create_name.trim().to_string();
                        let mut name = if explicit.is_empty() {
                            derive_project_name(&brief)
                        } else {
                            explicit
                        };
                        if name.is_empty() {
                            name = fallback_project_name();
                        }
                        if !valid_project_name(&name) {
                            self.model.create_error = Some(HubProjectCreateError::NameInvalid);
                        } else if parent.as_os_str().is_empty() {
                            self.model.create_error = Some(HubProjectCreateError::LocationRequired);
                        } else if parent.join(&name).exists() {
                            // Do not silently create a sibling with a different
                            // name: show the variant in the Advanced chip and
                            // wait for the user to accept it.
                            self.model.create_name = unique_project_name(&parent, &name);
                            self.model.create_name_auto = false;
                            self.model.create_error =
                                Some(HubProjectCreateError::NameInUseSuggested);
                        } else {
                            self.model.create_name = name.clone();
                            self.model.create_error = None;
                            intents.push(NativeStudioIntent::Create {
                                name,
                                parent,
                                project_type: ProjectType::Game,
                                initial_view: self.model.create_initial_view,
                                with_agent: true,
                                brief: (!brief.is_empty()).then_some(brief),
                            });
                        }
                    } else {
                        let name = self.model.create_name.trim().to_string();
                        if name.is_empty() {
                            self.model.create_error = Some(HubProjectCreateError::NameRequired);
                        } else if !valid_project_name(&name) {
                            self.model.create_error = Some(HubProjectCreateError::NameInvalid);
                        } else if parent.as_os_str().is_empty() {
                            self.model.create_error = Some(HubProjectCreateError::LocationRequired);
                        } else {
                            self.model.create_error = None;
                            intents.push(NativeStudioIntent::Create {
                                name,
                                parent,
                                project_type: self.model.create_project_type,
                                initial_view: self.model.create_initial_view,
                                with_agent: false,
                                brief: None,
                            });
                        }
                    }
                }
                _ => {}
            },
            UiAction::Custom { channel, payload } if channel == "hub.project" => {
                let Some(path) = payload.get("path").and_then(|value| value.as_str()) else {
                    return;
                };
                let path = PathBuf::from(path);
                match payload.get("action").and_then(|value| value.as_str()) {
                    Some("open") => {
                        self.close_context_menu();
                        intents.push(NativeStudioIntent::Open(path));
                    }
                    Some("agent") => {
                        self.close_context_menu();
                        intents.push(NativeStudioIntent::OpenAgents(Some(path)));
                    }
                    Some("duplicate") => {
                        self.close_context_menu();
                        intents.push(NativeStudioIntent::Duplicate(path));
                    }
                    Some("forget") => {
                        if !self.model.context_confirm_forget {
                            self.model.context_confirm_forget = true;
                        } else {
                            self.forget_project_local(&path);
                            self.close_context_menu();
                            intents.push(NativeStudioIntent::Forget(path));
                        }
                    }
                    Some("hover") => {
                        self.model.hovered_project_path = Some(path);
                    }
                    Some("leave") => {
                        if self.model.hovered_project_path.as_deref() == Some(path.as_path()) {
                            self.model.hovered_project_path = None;
                        }
                    }
                    Some("menu") => {
                        self.close_get_in_menu();
                        self.model.context_project = self
                            .model
                            .projects
                            .iter()
                            .find(|project| project.path == path)
                            .cloned();
                        let anchor = self.pointer_position.unwrap_or([0.0, 0.0]);
                        let window_size = self.model.window_size;
                        self.model.context_menu_position =
                            Some(clamp_context_menu_position(anchor, window_size));
                        self.model.context_confirm_forget = false;
                        self.model.hovered_project_path = Some(path);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn default_project_location() -> PathBuf {
    let profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let mut candidates = profile.into_iter().flat_map(|profile| {
        [
            profile
                .join("OneDrive")
                .join("Documentos")
                .join("AuraRafi Projects"),
            profile
                .join("OneDrive")
                .join("Documents")
                .join("AuraRafi Projects"),
            profile.join("Documents").join("AuraRafi Projects"),
        ]
    });
    if let Some(path) = candidates.find(|path| path.is_dir()) {
        return path;
    }

    // The recent-project registry is authoritative when the user moved or
    // localized the Documents folder. It also keeps the Hub useful when the
    // default folder itself was not created yet.
    if let Some(path) = recent_projects()
        .projects
        .iter()
        .map(|entry| entry.path.parent().map(PathBuf::from))
        .flatten()
        .find(|path| path.is_dir())
    {
        return path;
    }

    dirs_next::document_dir()
        .map(|path| path.join("AuraRafi Projects"))
        .filter(|path| path.is_dir())
        .or_else(|| {
            std::env::current_dir()
                .ok()
                .map(|path| path.join("AuraRafi Projects"))
        })
        .unwrap_or_else(|| PathBuf::from("AuraRafi Projects"))
}

fn recent_projects() -> RecentProjects {
    dirs_next::config_dir()
        .map(|path| path.join("AuraRafi"))
        .map(|path| RecentProjects::load(&path))
        .unwrap_or_default()
}

pub(crate) fn remember_project(project: &Project) {
    let Some(config_root) = dirs_next::config_dir().map(|path| path.join("AuraRafi")) else {
        return;
    };
    if std::fs::create_dir_all(&config_root).is_err() {
        return;
    }
    let mut recent = RecentProjects::load(&config_root);
    recent.add(project);
    if let Err(error) = recent.save(&config_root) {
        tracing::warn!(%error, "could not persist native Hub recent project");
    }
}

pub(crate) fn forget_project(path: &std::path::Path) {
    let Some(config_root) = dirs_next::config_dir().map(|path| path.join("AuraRafi")) else {
        return;
    };
    let mut recent = RecentProjects::load(&config_root);
    recent.dismiss(path);
    if let Err(error) = recent.save(&config_root) {
        tracing::warn!(%error, "could not persist native Hub project removal");
    }
}

fn project_from_recent(entry: &RecentProjectEntry) -> HubSurfaceProject {
    HubSurfaceProject {
        name: entry.name.clone(),
        path: entry.path.clone(),
        project_type: entry.project_type,
        last_opened_label: entry.last_opened.format("%Y-%m-%d").to_string(),
    }
}

fn project_from_loaded(project: Project, last_opened_label: Option<String>) -> HubSurfaceProject {
    let fallback_label = project.modified_at.format("%Y-%m-%d").to_string();
    HubSurfaceProject {
        name: project.name,
        path: project.path,
        project_type: project.project_type,
        last_opened_label: last_opened_label.unwrap_or(fallback_label),
    }
}

fn is_project_directory(path: &std::path::Path) -> bool {
    !path.as_os_str().is_empty() && path.join(Project::META_FILE).is_file()
}

/// Middle-elides a path so the leaf folder stays visible when the path field
/// is not being edited. The full path is kept in the model and in the tooltip.
fn elide_middle_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed.chars().count() <= 28 {
        return trimmed.to_string();
    }
    let separator = if trimmed.contains('\\') { '\\' } else { '/' };
    let parts: Vec<&str> = trimmed
        .split(['\\', '/'])
        .filter(|part| !part.is_empty())
        .collect();
    let leaf = parts.last().copied().unwrap_or(trimmed);
    if parts.len() <= 2 || trimmed.starts_with("\\\\") {
        return format!("…{separator}{leaf}");
    }
    let root = parts.first().copied().unwrap_or_default();
    let parent = parts.get(parts.len() - 2).copied().unwrap_or_default();
    let detailed = format!("{root}{separator}…{separator}{parent}{separator}{leaf}");
    if detailed.chars().count() <= 28 {
        detailed
    } else {
        format!("…{separator}{leaf}")
    }
}

fn discover_hub_model() -> HubSurfaceModel {
    let projects = discover_hub_projects(&default_project_location());
    let total_projects = projects.len();
    let game_projects = projects
        .iter()
        .filter(|project| project.project_type == ProjectType::Game)
        .count();
    let electronics_projects = total_projects.saturating_sub(game_projects);
    HubSurfaceModel {
        total_projects,
        game_projects,
        electronics_projects,
        featured_project: projects.first().cloned(),
        recent_activity: projects.clone(),
        projects,
        ..HubSurfaceModel::default()
    }
}

fn discover_hub_projects(root: &std::path::Path) -> Vec<HubSurfaceProject> {
    let recent = recent_projects();
    let dismissed: std::collections::HashSet<PathBuf> = recent.dismissed.iter().cloned().collect();
    let mut projects = Vec::new();
    let mut seen = std::collections::HashSet::new();

    // Preserve the user's actual recent ordering. If an old project metadata
    // file no longer deserializes after a schema evolution, the registry still
    // gives the Hub enough truthful information to show it and let the user
    // decide whether to open or repair it.
    for entry in &recent.projects {
        // The registry is also useful when a project metadata file is from an
        // older schema. Keep directory-backed entries visible and let the
        // open action report a repair/load error instead of silently turning
        // the Hub into "No projects found".
        if !entry.path.is_dir()
            || dismissed.contains(&entry.path)
            || !seen.insert(entry.path.clone())
        {
            continue;
        }
        let row = if entry.path.join(Project::META_FILE).is_file() {
            Project::load(&entry.path)
                .map(|project| {
                    project_from_loaded(
                        project,
                        Some(entry.last_opened.format("%Y-%m-%d").to_string()),
                    )
                })
                .unwrap_or_else(|_| project_from_recent(entry))
        } else {
            project_from_recent(entry)
        };
        projects.push(row);
    }

    let mut directories = Vec::new();
    if root.join(Project::META_FILE).is_file() {
        directories.push(root.to_path_buf());
    }
    if let Ok(entries) = std::fs::read_dir(root) {
        directories.extend(entries.flatten().filter_map(|entry| {
            entry
                .file_type()
                .ok()
                .filter(|kind| kind.is_dir())
                .and_then(|_| {
                    let path = entry.path();
                    path.join(Project::META_FILE).is_file().then_some(path)
                })
        }));
    }

    for path in directories {
        if dismissed.contains(&path) || !seen.insert(path.clone()) {
            continue;
        }
        if let Ok(project) = Project::load(&path) {
            projects.push(project_from_loaded(project, None));
        }
    }

    projects
}


const DERIVED_NAME_MAX_CHARS: usize = 48;
const DERIVED_WORD_MAX_CHARS: usize = 18;

fn fallback_project_name() -> String {
    "Untitled Game".to_string()
}

/// Derive a short, ASCII-safe folder name from an Agent brief. The full
/// sentence is never reused as a folder name: at most three meaningful words
/// survive, and a single word grows into "<word> Game" so the result still
/// reads as a project name.
fn derive_project_name(brief: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    for character in brief.chars() {
        match ascii_fold(character) {
            Some(' ') => push_name_word(&mut current, &mut words),
            Some(character) => current.push(character),
            None => push_name_word(&mut current, &mut words),
        }
    }
    push_name_word(&mut current, &mut words);
    if words.is_empty() {
        return String::new();
    }
    if words.len() == 1 {
        words.push("game".to_string());
    }
    let mut name = String::new();
    for word in words.into_iter().take(2) {
        let mut chars = word.chars();
        let Some(first) = chars.next() else {
            continue;
        };
        let piece = format!(
            "{}{}",
            first.to_ascii_uppercase(),
            chars.as_str().to_string()
        );
        let separator = usize::from(!name.is_empty());
        if name.chars().count() + separator + piece.chars().count() > DERIVED_NAME_MAX_CHARS {
            break;
        }
        if !name.is_empty() {
            name.push(' ');
        }
        name.push_str(&piece);
    }
    if name.is_empty() {
        return String::new();
    }
    if is_reserved_windows_name(&name) {
        name.push_str(" Game");
    }
    name
}

fn push_name_word(current: &mut String, words: &mut Vec<String>) {
    if current.is_empty() || words.len() >= 2 {
        current.clear();
        return;
    }
    let mut word = std::mem::take(current);
    if word.chars().count() < 2 {
        return;
    }
    let keep = word
        .char_indices()
        .nth(DERIVED_WORD_MAX_CHARS)
        .map(|(index, _)| index)
        .unwrap_or(word.len());
    word.truncate(keep);
    if matches!(
        word.as_str(),
        "a" | "an" | "the" | "of" | "and" | "or" | "to" | "in" | "on" | "at" | "for"
            | "with" | "where" | "that" | "this" | "my" | "your" | "our" | "un" | "una"
            | "el" | "la" | "los" | "las" | "de" | "del" | "y" | "o" | "en" | "con"
            | "para" | "que" | "este" | "esta" | "mi" | "tu" | "su" | "por" | "como"
            | "sobre" | "over" | "under" | "through" | "into" | "from" | "juego" | "partida"
    ) {
        return;
    }
    if words
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(&word))
    {
        return;
    }
    words.push(word);
}

/// Folds the common Latin accents used in EN/ES briefs so derived folder
/// names stay ASCII-safe. Unknown scripts are treated as word separators and
/// fall back to the untitled name instead of producing a broken path.
fn ascii_fold(character: char) -> Option<char> {
    let lower = character.to_lowercase().next().unwrap_or(character);
    if lower.is_ascii_alphanumeric() {
        return Some(lower);
    }
    match lower {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => Some('a'),
        'é' | 'è' | 'ê' | 'ë' => Some('e'),
        'í' | 'ì' | 'î' | 'ï' => Some('i'),
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' => Some('o'),
        'ú' | 'ù' | 'û' | 'ü' => Some('u'),
        'ñ' => Some('n'),
        'ç' => Some('c'),
        'ß' => Some('s'),
        'æ' => Some('a'),
        'œ' => Some('o'),
        '-' | '_' | '\'' | '’' => Some(' '),
        character if character.is_whitespace() => Some(' '),
        _ => None,
    }
}

fn is_reserved_windows_name(name: &str) -> bool {
    let upper = name.trim().to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
    ) || upper
        .strip_prefix("COM")
        .or_else(|| upper.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            suffix.len() == 1 && matches!(suffix.as_bytes().first().copied(), Some(b'1'..=b'9'))
        })
}

/// Suggest a sibling name instead of creating a project under a different
/// name without confirmation. The Hub fills the suggestion in the Advanced
/// project-name chip.
fn unique_project_name(parent: &Path, base: &str) -> String {
    for suffix in 2..=999 {
        let candidate = format!("{base} {suffix}");
        if !parent.join(&candidate).exists() {
            return candidate;
        }
    }
    base.to_string()
}

fn valid_project_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_TEXT_LENGTH
        && name != "."
        && name != ".."
        && !name.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                )
        })
}

#[cfg(test)]
mod project_name_regressions {
    #[test]
    fn brief_derives_a_short_ascii_name() {
        assert_eq!(
            super::derive_project_name("A dragon flight over the old kingdom"),
            "Dragon Flight"
        );
        assert_eq!(
            super::derive_project_name("Acción y aventura en el espacio"),
            "Accion Aventura"
        );
        assert_eq!(super::derive_project_name("Racing"), "Racing Game");
        assert!(super::derive_project_name("").is_empty());
    }

    #[test]
    fn invisible_controls_are_rejected_before_filesystem_creation() {
        assert!(super::valid_project_name("Soak_ElectronicCodex"));
        for invalid in ["\u{8}Soak", "Soak\nLED", "Soak\0", "Soak\tLED"] {
            assert!(!super::valid_project_name(invalid));
        }
    }
}

#[cfg(test)]
mod path_display_regressions {
    #[test]
    fn middle_elision_keeps_the_leaf_folder_visible() {
        let elided =
            super::elide_middle_path(r"C:\Users\erick\OneDrive\Documentos\AuraRafi Projects");

        assert!(elided.ends_with("AuraRafi Projects"));
        assert!(elided.contains('…'));
        assert!(!elided.contains("Users"));
    }

    #[test]
    fn short_paths_are_preserved() {
        assert_eq!(super::elide_middle_path("C:/Projects"), "C:/Projects");
        assert_eq!(super::elide_middle_path(""), "");
    }
}

fn load_hub_images(store: &mut UiSurfaceImageStore) {
    let images = [
        (
            "editor.hub.brand",
            include_bytes!("../../../editor/icon.png").as_slice(),
        ),
        (
            "editor.hub.preview-game",
            include_bytes!("../../../editor/assets/ui_icons/hub_game_preview.png").as_slice(),
        ),
        (
            "editor.hub.preview-electronics",
            include_bytes!("../../../editor/assets/ui_icons/hub_electronics_preview.png")
                .as_slice(),
        ),
        (
            "editor.hub.kind-game",
            include_bytes!("../../../editor/assets/ui_icons/project_game.png").as_slice(),
        ),
        (
            "editor.hub.kind-electronics",
            include_bytes!("../../../editor/assets/ui_icons/project_electronics.png").as_slice(),
        ),
        (
            "editor.hub.more",
            include_bytes!("../../../editor/assets/ui_icons/3-dots vertical.png").as_slice(),
        ),
        (
            "editor.hub.settings",
            include_bytes!("../../../editor/assets/ui_icons/settings_HUB.png").as_slice(),
        ),
        (
            "editor.hub.icon-sun",
            include_bytes!("../../../editor/assets/ui_icons/sun.png").as_slice(),
        ),
        (
            "editor.hub.icon-moon",
            include_bytes!("../../../editor/assets/ui_icons/moon.png").as_slice(),
        ),
        (
            "editor.hub.icon-home",
            include_bytes!("../../../editor/assets/ui_icons/home.png").as_slice(),
        ),
        (
            "editor.hub.icon-arrow",
            include_bytes!("../../../editor/assets/ui_icons/arrow_right.png").as_slice(),
        ),
        (
            "editor.hub.icon-pulse",
            include_bytes!("../../../editor/assets/ui_icons/pulse.png").as_slice(),
        ),
        (
            "editor.hub.plus",
            include_bytes!("../../../editor/assets/ui_icons/hub_generated/plus.png").as_slice(),
        ),
        (
            "editor.hub.agent",
            include_bytes!("../../../editor/assets/ui_icons/ai_chat.png").as_slice(),
        ),
        (
            "editor.hub.context-open",
            include_bytes!("../../../editor/assets/ui_icons/open_HUB.png").as_slice(),
        ),
        (
            "editor.hub.project-file",
            include_bytes!("../../../editor/assets/ui_icons/project_type_HUB.png").as_slice(),
        ),
        (
            "editor.hub.sparkle",
            include_bytes!("../../../editor/assets/ui_icons/sparkle.png").as_slice(),
        ),
        (
            "editor.hub.sparkle-rainbow",
            include_bytes!("../../../editor/assets/ui_icons/sparkle_rainbow.png").as_slice(),
        ),
        (
            "editor.hub.submit-arrow",
            include_bytes!("../../../editor/assets/ui_icons/submit_arrow.png").as_slice(),
        ),
        (
            "editor.hub.context-duplicate",
            include_bytes!("../../../editor/assets/ui_icons/duplicate_HUB.png").as_slice(),
        ),
        (
            "editor.hub.context-forget",
            include_bytes!("../../../editor/assets/ui_icons/delete_HUB.png").as_slice(),
        ),
        (
            "editor.hub.folder",
            include_bytes!("../../../editor/assets/ui_icons/folder.png").as_slice(),
        ),
        (
            "editor.hub.minimize",
            include_bytes!("../../../editor/assets/ui_icons/top/minimize.png").as_slice(),
        ),
        (
            "editor.hub.maximize",
            include_bytes!("../../../editor/assets/ui_icons/top/maximize.png").as_slice(),
        ),
        (
            "editor.hub.close",
            include_bytes!("../../../editor/assets/ui_icons/top/close.png").as_slice(),
        ),
    ];
    for (key, bytes) in images {
        if let Ok(image) = image::load_from_memory(bytes) {
            let image = image.to_rgba8();
            let _ = store.insert_rgba(key, [image.width(), image.height()], image.into_raw());
        }
    }
}

pub fn resolve_hub_text(key: &str, model: &HubSurfaceModel, language: Language) -> String {
    match key {
        "hub.open.error" => model
            .opening_error
            .as_deref()
            .map(|error| crate::agent_workspace_surface::localized_error(error, language))
            .unwrap_or_default(),
        "hub.brand" => "AuraRafi".to_string(),
        "hub.version" => format!("v{}", env!("CARGO_PKG_VERSION")),
        "hub.stats" => format!(
            "{} {} | {} {} | {} {}",
            model.total_projects,
            t("app.hub_total_projects", language),
            model.game_projects,
            t("app.hub_game_kind", language),
            model.electronics_projects,
            t("app.hub_electronics_kind", language),
        ),
        "hub.results" => format!(
            "{} {}",
            hub_visible_projects(model).len(),
            t("app.hub_results_label", language)
        ),
        "hub.create.type" => match model.create_project_type {
            ProjectType::Game => t("app.hub_game_kind", language),
            ProjectType::Electronics => t("app.hub_electronics_kind", language),
        },
        "hub.create.error" => match model.create_error.as_ref() {
            Some(HubProjectCreateError::NameRequired) => {
                t("app.project_create_name_required", language)
            }
            Some(HubProjectCreateError::NameInvalid) => {
                t("app.project_create_name_invalid", language)
            }
            Some(HubProjectCreateError::LocationRequired) => {
                t("app.project_create_location_required", language)
            }
            Some(HubProjectCreateError::NameInUseSuggested) => {
                t("app.project_create_name_in_use", language)
            }
            Some(HubProjectCreateError::CreationFailed(detail)) => {
                format!("{} {detail}", t("app.project_create_failed", language))
            }
            None => String::new(),
        },
        "hub.context.title" => model
            .context_project
            .as_ref()
            .map(|project| project.name.clone())
            .unwrap_or_default(),
        "hub.adopt.type" => model
            .pending_adopt
            .as_ref()
            .map(|adopt| match adopt.project_type {
                ProjectType::Game => t("app.hub_type_game_label", language),
                ProjectType::Electronics => t("app.hub_type_electronics_label", language),
            })
            .unwrap_or_default(),
        _ => resolve_dynamic_project_text(key, model, language).unwrap_or_else(|| t(key, language)),
    }
}

fn resolve_dynamic_project_text(
    key: &str,
    model: &HubSurfaceModel,
    language: Language,
) -> Option<String> {
    let visible_projects = hub_visible_projects(model);
    let visible_recent = hub_visible_recent(model);
    let featured = hub_visible_featured(model, &visible_projects);
    if let Some(suffix) = key.strip_prefix("hub.project.") {
        let (index, field) = suffix.split_once('.')?;
        let project = visible_projects.get(index.parse::<usize>().ok()?)?;
        return match field {
            "name" => Some(project.name.clone()),
            "kind" => Some(match project.project_type {
                ProjectType::Game => t("app.hub_type_game_label", language),
                ProjectType::Electronics => t("app.hub_type_electronics_label", language),
            }),
            "last-opened" => Some(format!(
                "{} {}",
                t("app.hub_last_opened", language),
                project.last_opened_label
            )),
            _ => None,
        };
    }
    if let Some(suffix) = key.strip_prefix("hub.activity.") {
        let (index, field) = suffix.split_once('.')?;
        let project = visible_recent.get(index.parse::<usize>().ok()?)?;
        return match field {
            "name" => Some(project.name.clone()),
            "meta" => Some(project.last_opened_label.clone()),
            _ => None,
        };
    }
    if let Some(suffix) = key.strip_prefix("hub.recent.") {
        let (index, field) = suffix.split_once('.')?;
        let project = visible_projects.get(index.parse::<usize>().ok()?)?;
        return match field {
            "name" => Some(project.name.clone()),
            "kind" => Some(match project.project_type {
                ProjectType::Game => t("app.hub_type_game_label", language),
                ProjectType::Electronics => t("app.hub_type_electronics_label", language),
            }),
            "meta" => Some(format!(
                "{} {}",
                t("app.hub_last_opened", language),
                project.last_opened_label
            )),
            _ => None,
        };
    }
    if let Some(suffix) = key.strip_prefix("hub.showcase.small.") {
        let (index, field) = suffix.split_once('.')?;
        let project = visible_recent.get(index.parse::<usize>().ok()?.saturating_add(1))?;
        return match field {
            "name" => Some(project.name.clone()),
            "kind" => Some(match project.project_type {
                ProjectType::Game => t("app.hub_type_game_label", language),
                ProjectType::Electronics => t("app.hub_type_electronics_label", language),
            }),
            "meta" => Some(project.last_opened_label.clone()),
            _ => None,
        };
    }
    match key {
        "hub.featured.kind" => featured.as_ref().map(|project| match project.project_type {
            ProjectType::Game => t("app.hub_type_game_label", language),
            ProjectType::Electronics => t("app.hub_type_electronics_label", language),
        }),
        "hub.featured.name" => featured.as_ref().map(|project| project.name.clone()),
        "hub.featured.path" => featured
            .as_ref()
            .map(|project| project.path.to_string_lossy().to_string()),
        "hub.featured.meta" => featured.as_ref().map(|project| {
            format!(
                "{} | {}",
                t("app.hub_last_opened", language),
                project.last_opened_label
            )
        }),
        _ => None,
    }
}
