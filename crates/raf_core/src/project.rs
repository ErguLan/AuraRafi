//! Project management - create, load, save AuraRafi projects.
//!
//! A project is a directory containing:
//! - `project.ron` (metadata)
//! - `assets/` (imported assets)
//! - `scenes/` (scene files)
//! - `scripts/` (user scripts, if any)

use crate::config::{ScriptExecutionMode, ScriptLanguageFlags};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use uuid::Uuid;

use crate::session::ProjectSessionRegistry;

pub mod starter;

fn default_true() -> bool {
    true
}

fn default_main_scene_name() -> String {
    "MainScene".to_string()
}

fn default_depth_resolution_scale() -> f32 {
    0.6
}

fn default_world_stream_region_size() -> f32 {
    128.0
}

fn default_world_stream_load_radius() -> u32 {
    3
}

/// Type of project: Game or Electronics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProjectType {
    Game,
    Electronics,
}

impl ProjectType {
    pub fn display_name(&self) -> &str {
        match self {
            Self::Game => "Game Project",
            Self::Electronics => "Electronics Project",
        }
    }
}

/// Editor camera view used when a project opens. This never changes the
/// runtime world: 2D is an orthographic authoring view of the same 3D scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EditorViewMode {
    #[default]
    View3d,
    View2d,
}

impl EditorViewMode {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::View3d => "3d",
            Self::View2d => "2d",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "2d" | "view_2d" | "view2d" => Some(Self::View2d),
            "3d" | "view_3d" | "view3d" => Some(Self::View3d),
            _ => None,
        }
    }

    pub const fn is_2d(self) -> bool {
        matches!(self, Self::View2d)
    }
}

/// Per-project settings stored inside `project.ron`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSettings {
    #[serde(default)]
    pub runtime: crate::runtime_config::ProjectRuntimeSettings,
    /// Show the hierarchy panel while editing this project.
    #[serde(default = "default_true")]
    pub show_hierarchy_panel: bool,
    /// Show the properties panel while editing this project.
    #[serde(default = "default_true")]
    pub show_properties_panel: bool,
    /// Whether this project accepts manual slash commands from the console.
    #[serde(default)]
    pub enable_console_commands: bool,
    /// Hard gate for advanced GPU-heavy project features.
    ///
    /// This does not choose the base backend anymore. Engine-level render
    /// policy decides whether AuraRafi prefers GPU or CPU execution, while
    /// this flag only unlocks heavier project-side GPU features.
    #[serde(default)]
    pub allow_gpu_features: bool,
    /// Runtime systems that can be toggled project-by-project.
    #[serde(default = "default_true")]
    pub enable_audio: bool,
    #[serde(default = "default_true")]
    pub enable_physics: bool,
    #[serde(default = "default_true")]
    pub pause_when_unfocused: bool,
    /// Save immediately after each committed editor action.
    #[serde(default)]
    pub linear_save: bool,
    /// Editor camera view applied when this project opens. The authoring world
    /// remains 3D; 2D only fixes the editor camera to an orthographic view.
    #[serde(default)]
    pub default_editor_view: EditorViewMode,
    /// Resolution policy for the editor viewport. This only changes render
    /// resolution; it does not enable optional effects or alter frame pacing.
    #[serde(default)]
    pub viewport_resolution: ViewportResolutionMode,
    /// Curved-geometry detail policy for the editor viewport.
    #[serde(default)]
    pub geometry_detail: GeometryDetailMode,
    /// Per-project cap for decoded and resident base-color textures.
    #[serde(default)]
    pub texture_quality: TextureQualityMode,
    /// Retains static scene resources and patches only dynamic instances during
    /// Play. Disable it to force full packet rebuilds for diagnostics.
    #[serde(default = "default_true")]
    pub scene_packet_reuse: bool,
    /// Runtime particle policy for Play. The editor preview has its own
    /// global preview controls and does not read this field.
    #[serde(default)]
    pub particle_runtime: crate::scene::ParticleRuntimeSettings,
    /// Legacy software-depth preference retained for existing project files.
    #[serde(default)]
    pub depth_accurate: bool,
    /// Legacy software-depth resolution scale retained for existing projects.
    #[serde(default = "default_depth_resolution_scale")]
    pub depth_resolution_scale: f32,
    /// Enable region-based scene visibility for large-world projects.
    #[serde(default)]
    pub world_streaming_enabled: bool,
    /// Edge length in meters for a streamed world region.
    #[serde(default = "default_world_stream_region_size")]
    pub world_stream_region_size: f32,
    /// Number of visible regions kept around the viewport camera.
    #[serde(default = "default_world_stream_load_radius")]
    pub world_stream_load_radius: u32,
    /// Legacy LOD bias retained for existing project files; visibility culling
    /// does not currently consume it.
    #[serde(default)]
    pub world_stream_lod_bias: i8,
    /// Scene name to create/use by default.
    #[serde(default = "default_main_scene_name")]
    pub default_scene_name: String,
    // -- Scripting (v0.8.x) --
    /// Whether scripting is enabled for this project.
    #[serde(default = "default_true")]
    pub enable_scripting: bool,
    /// Bitflags of allowed script languages. C++ (WASM) requires explicit opt-in.
    #[serde(default)]
    pub allowed_script_languages: ScriptLanguageFlags,
    /// When scripts execute during the project lifecycle.
    #[serde(default)]
    pub script_execution_mode: ScriptExecutionMode,
    /// Attach a default script to newly created entities.
    #[serde(default)]
    pub auto_attach_scripts: bool,
    /// Editor building assist for Game projects. Free keeps today's behavior;
    /// Organized quantizes transforms and blocks entity overlap.
    #[serde(default)]
    pub building_style: BuildingStyle,
    /// Fixed translation/scale quantum in meters used by the organized
    /// building style. 1.0 places objects on whole meters.
    #[serde(default = "default_building_snap_step")]
    pub building_snap_step: f32,
    /// Base schematic snap/grid spacing in millimeters for this project.
    #[serde(default = "default_electronics_grid_step_mm")]
    pub electronics_schematic_grid_step_mm: f32,
    /// Base PCB snap/grid spacing in millimeters for this project.
    #[serde(default = "default_electronics_pcb_grid_step_mm")]
    pub electronics_pcb_grid_step_mm: f32,
    /// Whether Electronics placement and routing snap to the project grid.
    #[serde(default = "default_true")]
    pub electronics_snap_to_grid: bool,
}

/// Building assist style for the Game viewport editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BuildingStyle {
    /// Unconstrained authoring, identical to the historical behavior.
    Free,
    /// Grid-quantized movement with collision-aware clamping against walls.
    Organized,
}

impl Default for BuildingStyle {
    fn default() -> Self {
        Self::Free
    }
}

impl BuildingStyle {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Organized => "professional",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug {
            "free" => Some(Self::Free),
            "professional" => Some(Self::Organized),
            _ => None,
        }
    }
}

fn default_building_snap_step() -> f32 {
    1.0
}

/// A bounded render-resolution policy for the editor viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewportResolutionMode {
    /// Spend fewer GPU pixels and allow a lower resolution under pressure.
    Efficient,
    /// Keep native resolution unless measured frame cost requires scaling down.
    Adaptive,
    /// Keep the viewport at native resolution even when the frame budget is exceeded.
    FullResolution,
}

/// Balances curved-mesh tessellation against the amount of visible detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GeometryDetailMode {
    /// Always use the lowest-cost curved meshes.
    Efficient,
    /// Choose detail from projected size, with hysteresis at LOD boundaries.
    Adaptive,
    /// Always use the highest built-in curved-mesh detail.
    Detailed,
}

/// Hard image-dimension and residency caps for scene base-color textures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextureQualityMode {
    /// 256px maximum and an 8 MiB CPU/GPU texture-cache budget.
    Efficient,
    /// 512px maximum and a 24 MiB CPU/GPU texture-cache budget.
    Adaptive,
    /// 1024px maximum and a 64 MiB CPU/GPU texture-cache budget.
    Detailed,
}

impl Default for GeometryDetailMode {
    fn default() -> Self {
        Self::Adaptive
    }
}

impl Default for TextureQualityMode {
    fn default() -> Self {
        Self::Adaptive
    }
}

impl TextureQualityMode {
    pub const fn max_dimension(self) -> u32 {
        match self {
            Self::Efficient => 256,
            Self::Adaptive => 512,
            Self::Detailed => 1024,
        }
    }

    pub const fn cache_budget_bytes(self) -> u64 {
        match self {
            Self::Efficient => 16 * 1024 * 1024,
            Self::Adaptive => 48 * 1024 * 1024,
            Self::Detailed => 128 * 1024 * 1024,
        }
    }
}

impl Default for ViewportResolutionMode {
    fn default() -> Self {
        Self::Adaptive
    }
}

impl ViewportResolutionMode {
    /// Returns the minimum and maximum internal-resolution scale for this mode.
    pub const fn resolution_range(self) -> (f32, f32) {
        match self {
            Self::Efficient => (0.50, 0.85),
            Self::Adaptive => (0.60, 1.0),
            Self::FullResolution => (1.0, 1.0),
        }
    }
}

fn default_electronics_grid_step_mm() -> f32 {
    20.0
}

fn default_electronics_pcb_grid_step_mm() -> f32 {
    0.25
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            show_hierarchy_panel: true,
            runtime: crate::runtime_config::ProjectRuntimeSettings::default(),
            show_properties_panel: true,
            enable_console_commands: false,
            allow_gpu_features: false,
            enable_audio: true,
            enable_physics: true,
            pause_when_unfocused: true,
            linear_save: false,
            default_editor_view: EditorViewMode::View3d,
            viewport_resolution: ViewportResolutionMode::Adaptive,
            geometry_detail: GeometryDetailMode::Adaptive,
            texture_quality: TextureQualityMode::Adaptive,
            scene_packet_reuse: true,
            particle_runtime: crate::scene::ParticleRuntimeSettings::default(),
            depth_accurate: false,
            depth_resolution_scale: default_depth_resolution_scale(),
            world_streaming_enabled: false,
            world_stream_region_size: default_world_stream_region_size(),
            world_stream_load_radius: default_world_stream_load_radius(),
            world_stream_lod_bias: 0,
            default_scene_name: default_main_scene_name(),
            enable_scripting: true,
            allowed_script_languages: ScriptLanguageFlags::DEFAULT,
            script_execution_mode: ScriptExecutionMode::EditorOnly,
            auto_attach_scripts: false,
            building_style: BuildingStyle::Free,
            building_snap_step: default_building_snap_step(),
            electronics_schematic_grid_step_mm: default_electronics_grid_step_mm(),
            electronics_pcb_grid_step_mm: default_electronics_pcb_grid_step_mm(),
            electronics_snap_to_grid: true,
        }
    }
}

/// Metadata for a single AuraRafi project.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    /// Unique project identifier.
    pub id: Uuid,
    /// Human-readable project name.
    pub name: String,
    /// Project type (game or electronics).
    pub project_type: ProjectType,
    /// Absolute path to the project root directory.
    pub path: PathBuf,
    /// Date created.
    pub created_at: DateTime<Utc>,
    /// Date last modified.
    pub modified_at: DateTime<Utc>,
    /// Engine version used to create this project.
    pub engine_version: String,
    /// Project-specific runtime/editor settings.
    #[serde(default)]
    pub settings: ProjectSettings,
}

impl Project {
    /// Project metadata file name.
    pub const META_FILE: &'static str = "project.ron";

    /// Create a new project on disk. Creates the directory structure and
    /// writes the metadata file.
    pub fn create(
        name: &str,
        project_type: ProjectType,
        parent_dir: &Path,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        Self::create_in(parent_dir.join(name), name.to_string(), project_type)
    }

    /// Create a project and apply the authored editor camera preference before
    /// the editor opens it. Only Game projects expose this choice.
    pub fn create_with_initial_view(
        name: &str,
        project_type: ProjectType,
        parent_dir: &Path,
        initial_view: EditorViewMode,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let mut project = Self::create(name, project_type, parent_dir)?;
        if project_type != ProjectType::Game {
            return Ok(project);
        }
        let mut changed = false;
        if project.settings.default_editor_view != initial_view {
            project.settings.default_editor_view = initial_view;
            changed = true;
        }
        if initial_view.is_2d() {
            project.settings.runtime.view_mode = crate::runtime_config::RuntimeViewMode::TwoD;
            project.configure_initial_2d_camera()?;
            changed = true;
        }
        if changed {
            project.save()?;
        }
        Ok(project)
    }

    /// Turn an existing folder into an AuraRafi project. The folder becomes the
    /// project root, existing files are preserved, and the standard project
    /// structure is added next to them.
    pub fn adopt(
        project_dir: &Path,
        name: &str,
        project_type: ProjectType,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        if project_dir.join(Self::META_FILE).exists() {
            return Err(format!("project already exists: '{}'", project_dir.display()).into());
        }
        // Adoption must never overwrite files that already look like AuraRafi
        // project metadata. Arbitrary user files are left untouched.
        if project_dir.join(ProjectSessionRegistry::FILE_NAME).exists() {
            return Err(format!(
                "folder already contains AuraRafi project files: '{}'",
                project_dir.display()
            )
            .into());
        }
        if project_type == ProjectType::Game {
            let sessions = ProjectSessionRegistry::new(project_type);
            if let Some(active) = sessions.active() {
                let scene_path = active.path(project_dir, &active.scene_file);
                if scene_path.exists() {
                    return Err(format!(
                        "folder already contains a scene at '{}'",
                        scene_path.display()
                    )
                    .into());
                }
            }
        }
        Self::create_in(project_dir.to_path_buf(), name.to_string(), project_type)
    }

    fn create_in(
        project_dir: PathBuf,
        name: String,
        project_type: ProjectType,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        if project_dir.join(Self::META_FILE).exists() {
            return Err(format!("project already exists: '{}'", project_dir.display()).into());
        }
        create_project_directory(&project_dir, "project directory")?;
        create_project_directory(&project_dir.join("assets"), "assets directory")?;
        create_project_directory(&project_dir.join("scenes"), "scenes directory")?;
        create_project_directory(&project_dir.join("scripts"), "scripts directory")?;

        let now = Utc::now();
        let mut project = Self {
            id: Uuid::new_v4(),
            name,
            project_type,
            path: project_dir.clone(),
            created_at: now,
            modified_at: now,
            engine_version: env!("CARGO_PKG_VERSION").to_string(),
            settings: ProjectSettings::default(),
        };

        let sessions = ProjectSessionRegistry::new(project_type);
        sessions.save(&project_dir).map_err(|error| {
            format!(
                "could not initialize sessions in '{}': {error}",
                project_dir.display()
            )
        })?;
        if project_type == ProjectType::Game {
            // Seed an editable template, never a runtime fallback or controller.
            let mut scene = crate::scene::SceneGraph::new();
            let camera_id = scene.add_root("Camera");
            let camera = scene.get_mut(camera_id).expect("new camera entity");
            camera.game_camera = Some(crate::runtime_config::GameCamera::default());
            camera.position = glam::Vec3::new(0.0, 2.0, 6.0);
            camera.rotation.x = -15.0;
            project.settings.runtime.active_camera = Some(camera.uuid);
            let session = sessions.active().expect("new project has a Main session");
            let scene_path = session.path(&project_dir, &session.scene_file);
            scene.save_ron(&scene_path).map_err(|error| {
                format!(
                    "could not initialize Game scene '{}': {error}",
                    scene_path.display()
                )
            })?;
        }
        project.save().map_err(|error| {
            format!(
                "could not write project metadata '{}': {error}",
                project_dir.join(Self::META_FILE).display()
            )
        })?;
        Ok(project)
    }

    /// The Hub 2D option is not just an editor preference: it also prepares
    /// the seeded scene camera with the same front-facing orthographic framing
    /// the editor uses, then keeps it bound by UUID. No engine-owned camera is
    /// created at Play time.
    fn configure_initial_2d_camera(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let Some(uuid) = self.settings.runtime.active_camera else {
            return Ok(());
        };
        let sessions = ProjectSessionRegistry::load_or_legacy(&self.path, self.project_type);
        let session = sessions
            .active()
            .ok_or_else(|| "new 2D project has no active session".to_string())?;
        let scene_path = session.path(&self.path, &session.scene_file);
        let raw = std::fs::read_to_string(&scene_path).map_err(|error| {
            format!(
                "could not read initial 2D scene '{}': {error}",
                scene_path.display()
            )
        })?;
        let mut scene: crate::scene::SceneGraph = ron::from_str(&raw).map_err(|error| {
            format!(
                "could not parse initial 2D scene '{}': {error}",
                scene_path.display()
            )
        })?;
        let Some(id) = scene
            .iter()
            .find(|(_, node)| node.uuid == uuid)
            .map(|(id, _)| id)
        else {
            return Err(format!("initial camera {uuid} is missing from the seeded scene").into());
        };
        let camera = scene
            .get_mut(id)
            .ok_or_else(|| format!("initial camera {uuid} is missing from the seeded scene"))?;
        camera.name = "2D Camera".to_string();
        camera.position = glam::Vec3::new(0.0, 0.0, 10.0);
        camera.rotation = glam::Vec3::ZERO;
        camera.game_camera = Some(crate::runtime_config::GameCamera::two_d());
        scene.save_ron(&scene_path).map_err(|error| {
            format!(
                "could not initialize 2D camera in '{}': {error}",
                scene_path.display()
            )
        })?;
        Ok(())
    }

    /// Save the project metadata to its directory.
    pub fn save(&self) -> Result<(), Box<dyn std::error::Error>> {
        let meta_path = self.path.join(Self::META_FILE);
        let pretty = ron::ser::PrettyConfig::default();
        let data = ron::ser::to_string_pretty(self, pretty)?;
        crate::project_store::write_atomic(&meta_path, data.as_bytes())
            .map_err(|error| std::io::Error::other(error))?;
        Ok(())
    }

    /// Load a project from a directory. The directory is authoritative: a
    /// project that was moved or copied is opened from its new location even
    /// when the stored metadata still mentions the old path.
    pub fn load(project_dir: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let meta_path = project_dir.join(Self::META_FILE);
        let data = std::fs::read_to_string(meta_path)?;
        let mut project: Self = ron::from_str(&data)?;
        project.path = project_dir.to_path_buf();
        Ok(project)
    }
}

/// Registry of recent projects for the Project Hub.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RecentProjects {
    pub projects: Vec<RecentProjectEntry>,
    /// Paths the user explicitly removed from the Hub list. Discovery skips
    /// them so a removal survives restarts instead of reappearing on the next
    /// scan of the default projects folder. Opening the project again clears
    /// the entry through [`RecentProjects::add`].
    #[serde(default)]
    pub dismissed: Vec<PathBuf>,
}

/// A lightweight entry for the recent projects list.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentProjectEntry {
    pub name: String,
    pub path: PathBuf,
    pub project_type: ProjectType,
    #[serde(default = "default_utc_now")]
    pub created_at: DateTime<Utc>,
    #[serde(default = "default_utc_now")]
    pub modified_at: DateTime<Utc>,
    pub last_opened: DateTime<Utc>,
    /// Statistical metadata (e.g. number of nodes or components).
    #[serde(default)]
    pub n_elements: u32,
}

fn default_utc_now() -> DateTime<Utc> {
    Utc::now()
}

impl RecentProjects {
    pub const FILE_NAME: &'static str = "recent_projects.ron";

    /// Add or update a project in the recent list.
    pub fn add(&mut self, project: &Project) {
        // Opening a project makes it visible again even if it was dismissed.
        self.dismissed.retain(|path| path != &project.path);
        // Remove existing entry with same path if present.
        self.projects.retain(|p| p.path != project.path);

        self.projects.insert(
            0,
            RecentProjectEntry {
                name: project.name.clone(),
                path: project.path.clone(),
                project_type: project.project_type,
                created_at: project.created_at,
                modified_at: project.modified_at,
                last_opened: Utc::now(),
                n_elements: 0, // Placeholder
            },
        );

        // Keep a deeper recent history: projects outside the default folder are
        // only reachable through this registry, so a short cap hides them.
        self.projects.truncate(50);
    }

    /// Remove a project from the Hub list and remember the removal so the
    /// folder scan does not bring it back. The project on disk is untouched.
    pub fn dismiss(&mut self, path: &Path) {
        self.projects.retain(|entry| entry.path != path);
        if !self.dismissed.iter().any(|dismissed| dismissed == path) {
            self.dismissed.push(path.to_path_buf());
            if self.dismissed.len() > 200 {
                self.dismissed.remove(0);
            }
        }
    }

    /// Save to disk.
    pub fn save(&self, dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
        let path = dir.join(Self::FILE_NAME);
        let pretty = ron::ser::PrettyConfig::default();
        let data = ron::ser::to_string_pretty(self, pretty)?;
        std::fs::write(path, data)?;
        Ok(())
    }

    /// Load from disk. Returns empty if file doesn't exist.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join(Self::FILE_NAME);
        match std::fs::read_to_string(&path) {
            Ok(data) => ron::from_str(&data).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }
}

fn create_project_directory(
    path: &Path,
    description: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(path).map_err(|error| {
        format!(
            "could not create {description} '{}': {error}",
            path.display()
        )
        .into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_create_initializes_files_and_reports_the_failing_path() {
        let root = std::env::temp_dir().join(format!("raf-project-create-{}", Uuid::new_v4()));
        let project = Project::create("Working", ProjectType::Game, &root)
            .expect("project should be created in a writable directory");

        assert!(project.path.join(Project::META_FILE).is_file());
        assert!(project.path.join("assets").is_dir());
        assert!(project.path.join("scenes").is_dir());
        assert!(project.path.join("scripts").is_dir());
        assert!(project
            .path
            .join(ProjectSessionRegistry::FILE_NAME)
            .is_file());

        let sessions = ProjectSessionRegistry::load_or_legacy(&project.path, ProjectType::Game);
        let session = sessions.active().expect("Main session");
        let scene: crate::scene::SceneGraph = ron::from_str(
            &std::fs::read_to_string(session.path(&project.path, &session.scene_file)).unwrap(),
        )
        .expect("persisted Game template");
        assert_eq!(scene.len(), 1);
        let (_, camera) = scene.iter().next().unwrap();
        assert_eq!(camera.name, "Camera");
        assert_eq!(camera.primitive, crate::scene::Primitive::Empty);
        assert_eq!(camera.position, glam::Vec3::new(0.0, 2.0, 6.0));
        assert!(camera.scripts.is_empty());
        assert!(camera.game_camera.as_ref().unwrap().validate().is_ok());
        assert_eq!(project.settings.runtime.active_camera, Some(camera.uuid));
        assert_eq!(
            Project::load(&project.path)
                .unwrap()
                .settings
                .runtime
                .active_camera,
            Some(camera.uuid)
        );
        assert!(Project::create("Working", ProjectType::Game, &root).is_err());
        assert_eq!(Project::load(&project.path).unwrap().id, project.id);
        let electronics = Project::create("Circuit", ProjectType::Electronics, &root).unwrap();
        assert_eq!(electronics.settings.runtime.active_camera, None);
        let electronics_sessions =
            ProjectSessionRegistry::load_or_legacy(&electronics.path, ProjectType::Electronics);
        let electronics_main = electronics_sessions.active().unwrap();
        assert!(!electronics_main
            .path(&electronics.path, &electronics_main.scene_file)
            .exists());
        assert_eq!(crate::scene::SceneGraph::new().len(), 0);

        let blocked_parent = root.join("not-a-directory");
        std::fs::write(&blocked_parent, "blocker").expect("create blocker file");
        let expected_path = blocked_parent.join("Broken");
        let error = Project::create("Broken", ProjectType::Game, &blocked_parent)
            .expect_err("a file cannot be used as the parent directory")
            .to_string();

        assert!(error.contains("could not create project directory"));
        assert!(error.contains(&expected_path.to_string_lossy().to_string()));

        std::fs::remove_dir_all(&root).expect("remove isolated test project");
    }

    #[test]
    fn a_game_created_with_the_2d_initial_view_seeds_a_bound_orthographic_camera() {
        let root = std::env::temp_dir().join(format!("raf-project-2d-{}", Uuid::new_v4()));
        let project = Project::create_with_initial_view(
            "TwoD",
            ProjectType::Game,
            &root,
            EditorViewMode::View2d,
        )
        .expect("2D project should be created");

        assert_eq!(
            project.settings.runtime.view_mode,
            crate::runtime_config::RuntimeViewMode::TwoD
        );
        assert_eq!(project.settings.default_editor_view, EditorViewMode::View2d);
        assert_eq!(
            Project::load(&project.path)
                .unwrap()
                .settings
                .runtime
                .view_mode,
            crate::runtime_config::RuntimeViewMode::TwoD
        );
        let active = project
            .settings
            .runtime
            .active_camera
            .expect("2D project should bind its camera");

        let sessions = ProjectSessionRegistry::load_or_legacy(&project.path, ProjectType::Game);
        let session = sessions.active().expect("Main session");
        let scene: crate::scene::SceneGraph = ron::from_str(
            &std::fs::read_to_string(session.path(&project.path, &session.scene_file)).unwrap(),
        )
        .expect("2D template scene");
        assert_eq!(scene.len(), 1);
        let (_, camera) = scene.iter().next().unwrap();
        assert_eq!(camera.uuid, active);
        assert_eq!(camera.name, "2D Camera");
        assert_eq!(camera.position, glam::Vec3::new(0.0, 0.0, 10.0));
        assert_eq!(camera.rotation, glam::Vec3::ZERO);
        let lens = camera.game_camera.as_ref().expect("camera component");
        assert!(lens.orthographic);
        assert_eq!(lens.ortho_scale, 10.0);
        assert_eq!(
            crate::runtime_config::two_d_camera_issue(&scene, &project.settings.runtime),
            None
        );

        std::fs::remove_dir_all(&root).expect("remove isolated 2D project");
    }

    #[test]
    fn world_streaming_defaults_are_lightweight_and_persisted() {
        let settings = ProjectSettings::default();
        assert_eq!(
            settings.viewport_resolution,
            ViewportResolutionMode::Adaptive
        );
        assert_eq!(settings.default_editor_view, EditorViewMode::View3d);
        assert_eq!(settings.geometry_detail, GeometryDetailMode::Adaptive);
        assert_eq!(settings.texture_quality, TextureQualityMode::Adaptive);
        assert!(settings.scene_packet_reuse);
        assert_eq!(settings.runtime.script_budget_ms, 10);
        assert_eq!(settings.runtime.script_operation_limit, 100_000);
        assert_eq!(settings.runtime.fps_limit, 60);
        assert!(!settings.world_streaming_enabled);
        assert_eq!(settings.world_stream_region_size, 128.0);
        assert_eq!(settings.world_stream_load_radius, 3);
        assert_eq!(settings.world_stream_lod_bias, 0);

        let serialized = ron::ser::to_string(&settings).expect("settings serialize");
        let loaded: ProjectSettings = ron::from_str(&serialized).expect("settings deserialize");
        assert_eq!(loaded.viewport_resolution, ViewportResolutionMode::Adaptive);
        assert_eq!(loaded.default_editor_view, EditorViewMode::View3d);
        assert_eq!(loaded.geometry_detail, GeometryDetailMode::Adaptive);
        assert_eq!(loaded.texture_quality, TextureQualityMode::Adaptive);
        assert_eq!(loaded.runtime.fps_limit, 60);
        assert_eq!(loaded.world_stream_region_size, 128.0);
    }

    #[test]
    fn texture_quality_modes_keep_explicit_dimension_and_memory_caps() {
        assert_eq!(TextureQualityMode::Efficient.max_dimension(), 256);
        assert_eq!(
            TextureQualityMode::Efficient.cache_budget_bytes(),
            16 * 1024 * 1024
        );
        assert_eq!(TextureQualityMode::Adaptive.max_dimension(), 512);
        assert_eq!(
            TextureQualityMode::Adaptive.cache_budget_bytes(),
            48 * 1024 * 1024
        );
        assert_eq!(TextureQualityMode::Detailed.max_dimension(), 1024);
        assert_eq!(
            TextureQualityMode::Detailed.cache_budget_bytes(),
            128 * 1024 * 1024
        );
    }

    #[test]
    fn older_settings_files_receive_adaptive_geometry_detail() {
        let loaded: ProjectSettings = serde_json::from_str("{}").expect("legacy settings load");
        assert_eq!(loaded.geometry_detail, GeometryDetailMode::Adaptive);
        assert_eq!(loaded.default_editor_view, EditorViewMode::View3d);
    }

    #[test]
    fn electronics_pcb_grid_defaults_to_physical_spacing_and_preserves_authored_values() {
        let defaults = ProjectSettings::default();
        assert_eq!(defaults.electronics_schematic_grid_step_mm, 20.0);
        assert_eq!(defaults.electronics_pcb_grid_step_mm, 0.25);
        let missing: ProjectSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(missing.electronics_pcb_grid_step_mm, 0.25);
        let authored: ProjectSettings =
            serde_json::from_str(r#"{"electronics_pcb_grid_step_mm":20.0}"#).unwrap();
        assert_eq!(authored.electronics_pcb_grid_step_mm, 20.0);
    }

    #[test]
    fn dismissed_projects_stay_hidden_until_opened_again() {
        let root = std::env::temp_dir().join(format!("raf-dismiss-{}", Uuid::new_v4()));
        let project = Project::create("Hidden", ProjectType::Game, &root).expect("project create");
        let mut recent = RecentProjects::default();
        recent.add(&project);
        assert_eq!(recent.projects.len(), 1);

        recent.dismiss(&project.path);
        assert!(recent.projects.is_empty());
        assert_eq!(recent.dismissed, vec![project.path.clone()]);

        let serialized = ron::ser::to_string(&recent).expect("registry serialize");
        let loaded: RecentProjects = ron::from_str(&serialized).expect("registry deserialize");
        assert_eq!(loaded.dismissed, vec![project.path.clone()]);

        recent.add(&project);
        assert_eq!(recent.projects.len(), 1);
        assert!(recent.dismissed.is_empty());
    }

    #[test]
    fn adopt_keeps_existing_files_and_creates_the_project_structure() {
        let root = std::env::temp_dir().join(format!("raf-adopt-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("notes.txt"), "keep me").unwrap();

        let project = Project::adopt(&root, "Adopted", ProjectType::Game).expect("adopt");
        assert_eq!(project.path, root);
        assert_eq!(project.name, "Adopted");
        assert!(root.join(Project::META_FILE).is_file());
        assert!(root.join("assets").is_dir());
        assert_eq!(
            std::fs::read_to_string(root.join("notes.txt")).unwrap(),
            "keep me"
        );
        assert!(Project::adopt(&root, "Adopted", ProjectType::Game).is_err());
    }

    #[test]
    fn adopt_refuses_to_overwrite_existing_project_files() {
        let root = std::env::temp_dir().join(format!("raf-adopt-guard-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let registry = root.join(ProjectSessionRegistry::FILE_NAME);
        std::fs::create_dir_all(registry.parent().expect("registry folder")).unwrap();
        std::fs::write(&registry, "keep me").unwrap();

        assert!(Project::adopt(&root, "Adopted", ProjectType::Game).is_err());
        assert_eq!(std::fs::read_to_string(&registry).unwrap(), "keep me");
        assert!(!root.join(Project::META_FILE).exists());
    }

    #[test]
    fn load_uses_the_directory_it_was_asked_to_load() {
        let root = std::env::temp_dir().join(format!("raf-move-{}", Uuid::new_v4()));
        let project = Project::create("Original", ProjectType::Game, &root).expect("create");
        let moved = root.join("Moved");
        std::fs::rename(&project.path, &moved).expect("move");

        let loaded = Project::load(&moved).expect("load moved project");
        assert_eq!(loaded.path, moved);
    }
}
