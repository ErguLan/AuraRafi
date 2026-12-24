//! Native Hub/studio intents: project creation, adoption, duplication and
//! window forwarding.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use raf_core::ai::AgentMode;
use raf_core::config::EngineSettings;
use raf_core::i18n::t;
use raf_core::project::Project;

use crate::agent_workspace_surface::localized_error;
use crate::native_studio::{forget_project, remember_project, NativeStudioIntent};
use crate::panels::ai_chat::{AgentAction, AgentPanel, AgentReadiness};

use super::NativeEditorApplication;

/// How long a Hub-created project may wait for its Agent workspace before the
/// editor opens without it. Loading is asynchronous, so this is a real
/// fallback rather than a spinner that never ends.
const AGENT_BUILD_START_TIMEOUT: Duration = Duration::from_secs(30);

/// A project created from the Hub Build flow whose first prompt is queued as
/// soon as the Agent workspace finishes loading.
pub(super) struct PendingAgentBuild {
    pub path: PathBuf,
    pub prompt: String,
    pub started_at: Instant,
}

impl NativeEditorApplication {
    pub(super) fn apply_studio_intents(&mut self, intents: Vec<NativeStudioIntent>) {
        for intent in intents {
            match intent {
                NativeStudioIntent::RetryOpen => self.retry_editor_project(),
                NativeStudioIntent::CancelOpen => {
                    self.cancel_editor_project();
                    if let Some(runtime) = self.runtime.as_mut() {
                        runtime.request_ui_frame();
                    }
                }
                NativeStudioIntent::Create {
                    name,
                    parent,
                    project_type,
                    initial_view,
                    with_agent,
                    brief,
                } => match Project::create_with_initial_view(
                    &name,
                    project_type,
                    &parent,
                    initial_view,
                ) {
                    Ok(project) => {
                        if let Err(error) = raf_assets::terrain::seed_project_terrain(&project) {
                            tracing::warn!(%error, "native terrain template seed failed");
                            if let Some(studio) = self.studio.as_mut() {
                                studio.set_create_error(format!(
                                    "Project was created, but terrain initialization failed: {error}"
                                ));
                            }
                            continue;
                        }
                        remember_project(&project);
                        let starter = (project_type == raf_core::project::ProjectType::Game)
                            .then_some(project.id);
                        if with_agent {
                            self.start_hub_agent_build(project, brief);
                        } else {
                            self.request_editor_project(project.path);
                        }
                        self.new_game_starter = starter;
                    }
                    Err(error) => {
                        tracing::warn!(%error, "native project creation failed");
                        if let Some(studio) = self.studio.as_mut() {
                            studio.set_create_error(error.to_string());
                        }
                    }
                },
                NativeStudioIntent::OpenSettings { section } => {
                    self.pending_settings_open = Some(section);
                }
                NativeStudioIntent::Window(command) => self.execute_window_command(command),
                NativeStudioIntent::OpenAgents(path) => self.open_agents(path),
                NativeStudioIntent::Open(path) => self.request_editor_project(path),
                NativeStudioIntent::Duplicate(path) => {
                    if let Err(error) = self.duplicate_project(&path) {
                        tracing::warn!(%error, path = %path.display(), "native Hub project duplicate failed");
                        if let Some(studio) = self.studio.as_mut() {
                            studio.set_create_error(error.to_string());
                        }
                    } else if let Some(studio) = self.studio.as_mut() {
                        studio.reset_for_hub(false);
                    }
                }
                NativeStudioIntent::Forget(path) => {
                    forget_project(&path);
                    if let Some(studio) = self.studio.as_mut() {
                        studio.reset_for_hub(false);
                    }
                }
                NativeStudioIntent::AdoptProject {
                    path,
                    name,
                    project_type,
                } => match Project::adopt(&path, &name, project_type) {
                    Ok(project) => {
                        remember_project(&project);
                        self.request_editor_project(project.path);
                    }
                    Err(error) => {
                        tracing::warn!(%error, path = %path.display(), "native Hub project adoption failed");
                        if let Some(studio) = self.studio.as_mut() {
                            studio.set_open_error(error.to_string());
                        }
                    }
                },
            }
        }
    }

    fn start_hub_agent_build(&mut self, project: Project, brief: Option<String>) {
        let language = self.settings_state.language;
        if let Some(brief) = brief.as_deref() {
            if let Err(error) = write_hub_agent_brief(&project, brief) {
                tracing::warn!(%error, path = %project.path.display(), "Hub Agent brief write failed");
                self.open_agent_build_fallback(
                    project.path,
                    format!("{} {error}", t("app.hub_agent_brief_write_failed", language)),
                );
                return;
            }
        }
        if !agent_build_ready(&self.settings_state) {
            self.open_agent_build_fallback(
                project.path,
                t("app.hub_agent_build_unavailable", language),
            );
            return;
        }
        self.open_agents(Some(project.path.clone()));
        self.pending_agent_build = Some(PendingAgentBuild {
            path: project.path,
            prompt: t("app.hub_agent_build_prompt", language),
            started_at: Instant::now(),
        });
        if let Some(runtime) = self.runtime.as_mut() {
            runtime.request_ui_frame();
        }
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }

    /// Queue the localized first Build prompt once the project workspace is
    /// ready. The run starts in Active mode so the Agent can build and verify
    /// without a review round-trip.
    pub(super) fn poll_pending_agent_build(&mut self) {
        let Some((path, prompt, started_at)) = self
            .pending_agent_build
            .as_ref()
            .map(|pending| (pending.path.clone(), pending.prompt.clone(), pending.started_at))
        else {
            return;
        };
        let language = self.settings_state.language;
        if let Some(error) = self.agents.load_error(&path) {
            let detail = localized_error(error, language);
            self.open_agent_build_fallback(path, detail);
            return;
        }
        if !self.agents.is_open(&path)
            && started_at.elapsed() > AGENT_BUILD_START_TIMEOUT
        {
            self.open_agent_build_fallback(
                path,
                t("app.hub_agent_build_timeout", language),
            );
            return;
        }
        if !agent_build_ready(&self.settings_state) {
            self.open_agent_build_fallback(
                path,
                t("app.hub_agent_build_unavailable", language),
            );
            return;
        }
        let Some(workspace) = self.agents.workspace_mut(&path) else {
            return;
        };
        if workspace.closing {
            return;
        }
        let mut panel = workspace.panel.borrow_mut();
        if !panel.input_text.trim().is_empty()
            || panel.has_pending_submission()
            || panel.runtime.status.blocks_input()
        {
            return;
        }
        self.settings_state.agent_mode = AgentMode::Active;
        if !panel.runtime.has_build_contract() {
            if let Some(contract) = raf_core::agent_contract::load() {
                panel.runtime.set_build_contract_state(contract);
            }
        }
        panel.input_text = prompt;
        panel.apply_action(AgentAction::Submit, &mut self.settings_state);
        if !panel.has_pending_submission() {
            // Media or a transient runtime state rejected the submission;
            // keep waiting without duplicating the prompt.
            return;
        }
        drop(panel);
        self.pending_agent_build = None;
        if let Some(runtime) = self.runtime.as_mut() {
            runtime.request_ui_frame();
        }
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }

    /// Leaves the Agent surface before the fallback editor open. Keeping the
    /// Agent owner active would strand the keyboard on a surface that is no
    /// longer presented.
    fn leave_agent_surface_for_editor(&mut self) {
        if !self.agents_open {
            return;
        }
        self.agents_open = false;
        if let Some(runtime) = self.runtime.as_mut() {
            runtime.input_router_mut().cancel_all();
            if let Some(surface) = self.agent_surface.as_mut() {
                surface.reset(runtime.input_router_mut());
            }
            runtime.request_ui_frame();
        }
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }

    /// Current Agent readiness for the Hub Build toggle. Kept as a method so
    /// the Hub surface can mirror committed settings without owning them.
    pub(super) fn agent_build_available(&self) -> bool {
        agent_build_ready(&self.settings_state)
    }

    /// The project exists and is remembered; open it without the Agent and
    /// leave a dismissible notice with a direct Configure AI action.
    fn open_agent_build_fallback(&mut self, path: PathBuf, detail: String) {
        let language = self.settings_state.language;
        let notice_path = path.canonicalize().unwrap_or_else(|_| path.clone());
        self.pending_agent_build = None;
        self.leave_agent_surface_for_editor();
        self.request_editor_project(path);
        self.pending_agent_build_notice = Some((
            notice_path,
            format!("{} {detail}", t("app.hub_agent_build_failed", language)),
        ));
        // Loaded workspaces that failed remain cached as failures. Remove and
        // reload that entry before the editor asks for its documents.
        self.agents.retry_open();
    }
}

fn agent_build_ready(settings: &EngineSettings) -> bool {
    AgentPanel::default().readiness(settings) == AgentReadiness::Ready
}

/// Writes the exact Hub build brief shape consumed by the Agent panel:
/// version, origin, idea, derived_name, project_type and created_at.
fn write_hub_agent_brief(project: &Project, brief: &str) -> Result<(), String> {
    let directory = project.path.join(".aura_rafi").join("world");
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let payload = serde_json::json!({
        "version": 1,
        "origin": "hub_agent_build",
        "idea": brief,
        "derived_name": project.name,
        "project_type": "game",
        "created_at": chrono::Utc::now().to_rfc3339(),
    });
    let encoded = serde_json::to_vec_pretty(&payload).map_err(|error| error.to_string())?;
    let path = directory.join("brief.json");
    std::fs::write(&path, encoded)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use raf_core::project::ProjectType;

    #[test]
    fn hub_brief_path_and_shape_are_stable() {
        let root = std::env::temp_dir().join(format!(
            "raf-hub-agent-brief-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let project = Project::create("Brief Shape", ProjectType::Game, &root).unwrap();
        write_hub_agent_brief(&project, "A small village at dusk").unwrap();
        let bytes = std::fs::read(
            project
                .path
                .join(".aura_rafi")
                .join("world")
                .join("brief.json"),
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["version"], 1);
        assert_eq!(value["origin"], "hub_agent_build");
        assert_eq!(value["idea"], "A small village at dusk");
        assert_eq!(value["derived_name"], "Brief Shape");
        assert_eq!(value["project_type"], "game");
        assert!(value["created_at"].as_str().is_some_and(|stamp| stamp.contains('T')));
    }
}
