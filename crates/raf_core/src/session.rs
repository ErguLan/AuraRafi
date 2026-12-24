//! Project session registry.
//!
//! Sessions are independent editable worlds inside one project. Project assets
//! and scripts remain shared while scene, node graph, and UI document files are
//! scoped to the active session.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::project::{ProjectSettings, ProjectType};
use crate::runtime_config::{two_d_camera_issue, RuntimeViewMode, TwoDCameraIssue};
use crate::scene::SceneGraph;

pub const SESSION_REGISTRY_VERSION: u32 = 1;

/// Presentation contract selected by a project session.
///
/// This is independent from the editor workspace: authoring stays 3D, while the
/// runtime may present a world, a 2D world, or screen-only UI with no scene
/// canvas. Older registries without this field default to `World`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SessionPresentation {
    #[default]
    World,
    World2D,
    UiOnly,
}

impl SessionPresentation {
    /// Stable transport/diagnostic slug. Accepts the same spellings in `parse`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::World => "world",
            Self::World2D => "world2d",
            Self::UiOnly => "ui_only",
        }
    }

    /// Parses a stable slug or common authoring alias.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "world" | "3d" | "world_3d" | "three_d" => Some(Self::World),
            "world2d" | "world_2d" | "2d" => Some(Self::World2D),
            "ui_only" | "ui-only" | "uionly" | "ui" => Some(Self::UiOnly),
            _ => None,
        }
    }

    pub const fn is_ui_only(self) -> bool {
        matches!(self, Self::UiOnly)
    }

    pub const fn is_two_d(self) -> bool {
        matches!(self, Self::World2D)
    }

    /// Returns a local copy of project settings that matches this presentation.
    ///
    /// The authored project settings are never mutated. `World` preserves the
    /// existing project runtime contract; `World2D` forces the 2D camera
    /// contract; `UiOnly` disables the 2D requirement because no scene camera
    /// is presented.
    pub fn project_settings(self, settings: &ProjectSettings) -> ProjectSettings {
        let mut projected = settings.clone();
        match self {
            Self::World => {}
            Self::World2D => projected.runtime.view_mode = RuntimeViewMode::TwoD,
            Self::UiOnly => projected.runtime.view_mode = RuntimeViewMode::ThreeD,
        }
        projected
    }

    /// Preflight camera issue for this presentation using a local settings copy.
    pub fn camera_issue(
        self,
        scene: &SceneGraph,
        settings: &ProjectSettings,
    ) -> Option<TwoDCameraIssue> {
        if self.is_ui_only() {
            return None;
        }
        let projected = self.project_settings(settings);
        two_d_camera_issue(scene, &projected.runtime)
    }
}

impl fmt::Display for SessionPresentation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SessionId(pub Uuid);

impl SessionId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for SessionId {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProjectSessionKind {
    World,
    Interface,
    ElectronicsDesign,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSession {
    pub id: SessionId,
    pub name: String,
    pub kind: ProjectSessionKind,
    /// Presentation contract for this session. Missing in legacy registries.
    #[serde(default)]
    pub presentation: SessionPresentation,
    /// Camera this session presents at runtime.
    ///
    /// Sessions own their own camera, so the project-wide runtime camera stays
    /// a default for sessions that never bound one. Legacy registries without
    /// this field default to `None`.
    #[serde(default)]
    pub active_camera: Option<Uuid>,
    pub directory: PathBuf,
    pub scene_file: PathBuf,
    pub nodes_file: PathBuf,
    pub ui_document_file: PathBuf,
    pub schematic_file: PathBuf,
    pub pcb_file: PathBuf,
}

impl ProjectSession {
    pub fn new(name: impl Into<String>, kind: ProjectSessionKind) -> Self {
        let id = SessionId::new();
        let directory = PathBuf::from("sessions").join(id.0.to_string());
        Self {
            id,
            name: name.into(),
            presentation: presentation_for_kind(kind),
            active_camera: None,
            kind,
            scene_file: directory.join("scene.ron"),
            nodes_file: directory.join("nodes.ron"),
            ui_document_file: directory.join("ui.ron"),
            schematic_file: directory.join("schematic.ron"),
            pcb_file: directory.join("pcb_layout.ron"),
            directory,
        }
    }

    pub fn legacy_main(project_type: ProjectType) -> Self {
        let kind = default_kind(project_type);
        Self {
            id: SessionId::new(),
            name: "Main".to_string(),
            kind,
            presentation: presentation_for_kind(kind),
            active_camera: None,
            directory: PathBuf::new(),
            scene_file: PathBuf::from("scene.ron"),
            nodes_file: PathBuf::from("nodes.ron"),
            ui_document_file: PathBuf::from("ui.ron"),
            schematic_file: PathBuf::from("schematic.ron"),
            pcb_file: PathBuf::from("pcb_layout.ron"),
        }
    }

    pub fn path(&self, project_root: &Path, relative: &Path) -> PathBuf {
        project_root.join(relative)
    }

    /// Applies this session's camera to a runtime settings copy.
    ///
    /// Sessions own their camera, so the project-wide runtime camera stays a
    /// default for sessions that never bound one. A project with a single
    /// session therefore behaves exactly as it did before.
    pub fn apply_camera(&self, settings: &mut ProjectSettings) {
        if let Some(camera) = self.active_camera {
            settings.runtime.active_camera = Some(camera);
        }
    }

    /// Editor-only camera resource for this session. It is intentionally
    /// derived from the session directory instead of becoming a SceneGraph
    /// node, so it never appears in the user hierarchy.
    pub fn editor_camera_file(&self) -> PathBuf {
        self.directory.join("editor_camera.ron")
    }

    pub fn ensure_storage(&self, project_root: &Path) -> std::io::Result<()> {
        if !self.directory.as_os_str().is_empty() {
            fs::create_dir_all(project_root.join(&self.directory))?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSessionRegistry {
    pub version: u32,
    pub active_session: SessionId,
    pub sessions: Vec<ProjectSession>,
}

impl ProjectSessionRegistry {
    pub const FILE_NAME: &'static str = "sessions/index.ron";

    /// Returns one session by id.
    pub fn session(&self, id: SessionId) -> Option<&ProjectSession> {
        self.sessions.iter().find(|session| session.id == id)
    }

    pub fn new(project_type: ProjectType) -> Self {
        let session = ProjectSession::new("Main", default_kind(project_type));
        Self {
            version: SESSION_REGISTRY_VERSION,
            active_session: session.id,
            sessions: vec![session],
        }
    }

    /// Reads `sessions/index.ron` when it exists and parses without inventing
    /// a legacy fallback session. Returns `None` when the file is missing,
    /// corrupt, or empty.
    pub fn load_registry_if_exists(project_root: &Path) -> Option<Self> {
        let path = project_root.join(Self::FILE_NAME);
        let raw = fs::read_to_string(path).ok()?;
        let mut registry: Self = ron::from_str(&raw).ok()?;
        if registry.sessions.is_empty() {
            return None;
        }
        if registry.active().is_none() {
            registry.active_session = registry.sessions[0].id;
        }
        Some(registry)
    }

    pub fn load_or_legacy(project_root: &Path, project_type: ProjectType) -> Self {
        if let Some(registry) = Self::load_registry_if_exists(project_root) {
            return registry;
        }
        let session = ProjectSession::legacy_main(project_type);
        Self {
            version: SESSION_REGISTRY_VERSION,
            active_session: session.id,
            sessions: vec![session],
        }
    }

    pub fn save(&self, project_root: &Path) -> Result<(), String> {
        for session in &self.sessions {
            session
                .ensure_storage(project_root)
                .map_err(|error| format!("session storage: {error}"))?;
        }
        let path = project_root.join(Self::FILE_NAME);
        let parent = path
            .parent()
            .ok_or_else(|| "session registry has no parent".to_string())?;
        fs::create_dir_all(parent).map_err(|error| format!("sessions directory: {error}"))?;
        let raw = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(|error| format!("session registry serialize: {error}"))?;
        fs::write(path, raw).map_err(|error| format!("session registry write: {error}"))
    }

    pub fn active(&self) -> Option<&ProjectSession> {
        self.sessions
            .iter()
            .find(|session| session.id == self.active_session)
    }

    pub fn active_mut(&mut self) -> Option<&mut ProjectSession> {
        self.sessions
            .iter_mut()
            .find(|session| session.id == self.active_session)
    }

    pub fn set_active(&mut self, id: SessionId) -> bool {
        if self.sessions.iter().any(|session| session.id == id) {
            self.active_session = id;
            true
        } else {
            false
        }
    }

    pub fn create(&mut self, name: impl Into<String>, kind: ProjectSessionKind) -> SessionId {
        let session = ProjectSession::new(name, kind);
        let id = session.id;
        self.sessions.push(session);
        id
    }

    pub fn rename(&mut self, id: SessionId, name: impl Into<String>) -> Result<(), String> {
        let name = name.into().trim().to_string();
        if name.is_empty() {
            return Err("session name cannot be empty".to_string());
        }
        if self
            .sessions
            .iter()
            .any(|session| session.id != id && session.name.eq_ignore_ascii_case(&name))
        {
            return Err("a session with that name already exists".to_string());
        }
        let session = self
            .sessions
            .iter_mut()
            .find(|session| session.id == id)
            .ok_or_else(|| "session was not found".to_string())?;
        session.name = name;
        Ok(())
    }

    pub fn duplicate(&mut self, id: SessionId, name: impl Into<String>) -> Option<SessionId> {
        let source = self.sessions.iter().find(|session| session.id == id)?;
        let mut duplicate = ProjectSession::new(name, source.kind);
        duplicate.presentation = source.presentation;
        duplicate.scene_file = duplicate.directory.join("scene.ron");
        duplicate.nodes_file = duplicate.directory.join("nodes.ron");
        duplicate.ui_document_file = duplicate.directory.join("ui.ron");
        duplicate.schematic_file = duplicate.directory.join("schematic.ron");
        duplicate.pcb_file = duplicate.directory.join("pcb_layout.ron");
        let duplicate_id = duplicate.id;
        self.sessions.push(duplicate);
        Some(duplicate_id)
    }

    pub fn remove(&mut self, id: SessionId) -> bool {
        if self.sessions.len() <= 1 || self.active_session == id {
            return false;
        }
        let initial_len = self.sessions.len();
        self.sessions.retain(|session| session.id != id);
        self.sessions.len() != initial_len
    }
}

#[cfg(test)]
mod registry_tests {
    use super::*;

    #[test]
    fn registry_round_trips_with_a_session_camera() {
        let mut registry = ProjectSessionRegistry::new(ProjectType::Game);
        let camera = Uuid::new_v4();
        registry.sessions[0].active_camera = Some(camera);
        let raw = ron::ser::to_string_pretty(&registry, ron::ser::PrettyConfig::default())
            .expect("registry serialize");
        let parsed: ProjectSessionRegistry = ron::from_str(&raw).expect("registry parse");
        assert_eq!(parsed.sessions.len(), 1);
        assert_eq!(parsed.sessions[0].active_camera, Some(camera));
        assert_eq!(parsed.active_session, registry.active_session);
    }

    #[test]
    fn a_registry_with_two_sessions_parses() {
        let raw = r#"(
            version: 1,
            active_session: ("f75f4a9e-bb8c-4847-b5fd-fcb4935d26f5"),
            sessions: [
                (
                    id: ("322f6065-4247-467f-9821-c0358ff4d66c"),
                    name: "Main",
                    kind: World,
                    presentation: World,
                    active_camera: Some("ea2bddee-75db-4d4e-ada6-d3c1d08465e2"),
                    directory: "sessions/322f6065-4247-467f-9821-c0358ff4d66c",
                    scene_file: "sessions/322f6065-4247-467f-9821-c0358ff4d66c/scene.ron",
                    nodes_file: "sessions/322f6065-4247-467f-9821-c0358ff4d66c/nodes.ron",
                    ui_document_file: "sessions/322f6065-4247-467f-9821-c0358ff4d66c/ui.ron",
                    schematic_file: "sessions/322f6065-4247-467f-9821-c0358ff4d66c/schematic.ron",
                    pcb_file: "sessions/322f6065-4247-467f-9821-c0358ff4d66c/pcb_layout.ron",
                ),
                (
                    id: ("f75f4a9e-bb8c-4847-b5fd-fcb4935d26f5"),
                    name: "Inicio",
                    kind: World,
                    presentation: World,
                    active_camera: Some("884b8f28-c825-4218-ae44-713339f55caa"),
                    directory: "sessions/f75f4a9e-bb8c-4847-b5fd-fcb4935d26f5",
                    scene_file: "sessions/f75f4a9e-bb8c-4847-b5fd-fcb4935d26f5/scene.ron",
                    nodes_file: "sessions/f75f4a9e-bb8c-4847-bb8c/nodes.ron",
                    ui_document_file: "sessions/f75f4a9e-bb8c-4847-b5fd-fcb4935d26f5/ui.ron",
                    schematic_file: "sessions/f75f4a9e-bb8c-4847-b5fd-fcb4935d26f5/schematic.ron",
                    pcb_file: "sessions/f75f4a9e-bb8c-4847-b5fd-fcb4935d66f5/pcb_layout.ron",
                ),
            ],
        )"#;
        let parsed: ProjectSessionRegistry = ron::from_str(raw).expect("registry parse");
        assert_eq!(parsed.sessions.len(), 2);
        assert_eq!(parsed.sessions[0].name, "Main");
        assert_eq!(parsed.sessions[1].name, "Inicio");
    }
}

fn presentation_for_kind(kind: ProjectSessionKind) -> SessionPresentation {
    match kind {
        ProjectSessionKind::Interface => SessionPresentation::UiOnly,
        ProjectSessionKind::World | ProjectSessionKind::ElectronicsDesign => {
            SessionPresentation::World
        }
    }
}

fn default_kind(project_type: ProjectType) -> ProjectSessionKind {
    match project_type {
        ProjectType::Game => ProjectSessionKind::World,
        ProjectType::Electronics => ProjectSessionKind::ElectronicsDesign,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_registry_has_a_single_active_main_session() {
        let registry = ProjectSessionRegistry::new(ProjectType::Game);
        assert_eq!(registry.sessions.len(), 1);
        assert_eq!(
            registry.active().map(|session| session.name.as_str()),
            Some("Main")
        );
        assert_eq!(
            registry.active().map(|session| session.kind),
            Some(ProjectSessionKind::World)
        );
    }

    #[test]
    fn legacy_projects_keep_their_existing_root_paths() {
        let session = ProjectSession::legacy_main(ProjectType::Game);
        assert_eq!(session.scene_file, PathBuf::from("scene.ron"));
        assert_eq!(session.nodes_file, PathBuf::from("nodes.ron"));
        assert_eq!(
            session.editor_camera_file(),
            PathBuf::from("editor_camera.ron")
        );
    }

    #[test]
    fn active_session_cannot_be_removed() {
        let mut registry = ProjectSessionRegistry::new(ProjectType::Game);
        let active = registry.active_session;
        assert!(!registry.remove(active));
    }

    #[test]
    fn interface_sessions_default_to_ui_only_and_legacy_worlds_stay_world() {
        let interface = ProjectSession::new("Menu", ProjectSessionKind::Interface);
        assert_eq!(interface.presentation, SessionPresentation::UiOnly);
        let world = ProjectSession::new("Main", ProjectSessionKind::World);
        assert_eq!(world.presentation, SessionPresentation::World);
        assert_eq!(SessionPresentation::default(), SessionPresentation::World);
        assert_eq!(
            SessionPresentation::parse("2d"),
            Some(SessionPresentation::World2D)
        );
        assert_eq!(
            SessionPresentation::parse("ui_only"),
            Some(SessionPresentation::UiOnly)
        );
        assert_eq!(
            SessionPresentation::parse("World2D"),
            Some(SessionPresentation::World2D)
        );
        assert_eq!(SessionPresentation::parse("unknown"), None);
    }

    #[test]
    fn session_rename_keeps_storage_identity_and_rejects_duplicates() {
        let mut registry = ProjectSessionRegistry::new(ProjectType::Game);
        let main = registry.active_session;
        let other = registry.create("Other", ProjectSessionKind::World);

        let original_directory = registry
            .active()
            .map(|session| session.directory.clone())
            .expect("main session exists");
        registry.rename(main, "Renamed").expect("rename succeeds");
        assert_eq!(
            registry.active().map(|session| session.name.as_str()),
            Some("Renamed")
        );
        assert_eq!(
            registry.active().map(|session| &session.directory),
            Some(&original_directory)
        );
        assert!(registry.rename(other, "renamed").is_err());
    }
}
