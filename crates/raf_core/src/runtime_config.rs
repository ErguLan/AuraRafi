//! Persisted local runtime policy. Neither server transport nor editor state lives here.
use glam::Vec3;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeLaunchMode {
    #[default]
    SeparateWindow,
    SameWindow,
}
/// Backend contract for how the authored 2D game is presented at runtime.
///
/// This is deliberately independent from `EditorViewMode`: the editor always
/// remains the same 3D authoring environment, and the authoring camera can be
/// switched without changing the runtime contract.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeViewMode {
    #[default]
    ThreeD,
    TwoD,
}
impl RuntimeViewMode {
    pub const fn is_2d(self) -> bool {
        matches!(self, Self::TwoD)
    }
    pub const fn slug(self) -> &'static str {
        match self {
            Self::ThreeD => "3d",
            Self::TwoD => "2d",
        }
    }
    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "2d" | "view_2d" | "view2d" => Some(Self::TwoD),
            "3d" | "view_3d" | "view3d" => Some(Self::ThreeD),
            _ => None,
        }
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeErrorPolicy {
    #[default]
    Pause,
    DisableScript,
    Stop,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CursorCapture {
    #[default]
    Free,
    Locked,
    Confined,
}
impl CursorCapture {
    pub fn name(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Locked => "locked",
            Self::Confined => "confined",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuntimePreferences {
    pub launch_mode: RuntimeLaunchMode,
    pub max_instances: u32,
    pub window_size: [u32; 2],
    pub fps_limit: u32,
    pub script_budget_ms: u32,
    pub script_operation_limit: u64,
    pub hot_reload: bool,
    pub diagnostics: bool,
    pub error_policy: RuntimeErrorPolicy,
}
impl Default for RuntimePreferences {
    fn default() -> Self {
        Self {
            launch_mode: RuntimeLaunchMode::SeparateWindow,
            max_instances: 1,
            window_size: [960, 540],
            fps_limit: 60,
            script_budget_ms: 10,
            script_operation_limit: 100_000,
            hot_reload: true,
            diagnostics: true,
            // Script failures are logged and isolated by default; pausing the
            // whole world on a single script error is opt-in.
            error_policy: RuntimeErrorPolicy::DisableScript,
        }
    }
}
impl RuntimePreferences {
    pub fn normalized(&self) -> Self {
        let mut settings = self.clone();
        settings.max_instances = settings.max_instances.clamp(1, 4);
        settings.window_size = [
            settings.window_size[0].clamp(640, 1920),
            settings.window_size[1].clamp(360, 1080),
        ];
        settings.fps_limit = settings.fps_limit.clamp(15, 120);
        settings.script_budget_ms = settings.script_budget_ms.clamp(1, 100);
        settings.script_operation_limit = settings.script_operation_limit.clamp(1000, 1_000_000);
        settings
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeInputAction {
    pub name: String,
    pub keys: Vec<String>,
}
/// Bindings are data, not a built-in movement or camera controller.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeInputAxis {
    pub name: String,
    pub negative: String,
    pub positive: String,
    #[serde(default = "unit_scale")]
    pub scale: f32,
}
fn unit_scale() -> f32 {
    1.0
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProgressLocation {
    #[default]
    AppData,
    Portable,
    Custom,
}
/// Shared policy contains no machine-specific absolute paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProgressSettings {
    pub enabled: bool,
    pub location: ProgressLocation,
    pub schema_version: u32,
    pub max_slot_bytes: u32,
    pub max_slots: u32,
    pub autosave: bool,
    pub autosave_seconds: u32,
    pub autosave_slot: String,
}
impl Default for ProgressSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            location: ProgressLocation::AppData,
            schema_version: 1,
            max_slot_bytes: 256 * 1024,
            max_slots: 16,
            autosave: false,
            autosave_seconds: 120,
            autosave_slot: "autosave".into(),
        }
    }
}
impl ProgressSettings {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.schema_version == 0
            || !(1024..=4 * 1024 * 1024).contains(&self.max_slot_bytes)
            || !(1..=128).contains(&self.max_slots)
            || !(10..=86400).contains(&self.autosave_seconds)
            || !valid_storage_name(&self.autosave_slot)
        {
            return Err("Invalid progress policy: schema, size, slot count, interval or slot name");
        }
        Ok(())
    }
}
/// Portable identifiers only. They are never interpreted as filesystem paths.
pub fn valid_storage_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    let reserved = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && matches!(upper.as_bytes()[3], b'1'..=b'9'));
    !reserved
        && !name.is_empty()
        && name.len() <= 48
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectRuntimeSettings {
    /// Explicit world/session selection. None means the current unsaved world.
    pub startup_session: Option<Uuid>,
    /// Only this configured camera is used. Missing references never select another node.
    pub active_camera: Option<Uuid>,
    /// Runtime presentation contract. `TwoD` requires `active_camera` to point
    /// at a valid orthographic `GameCamera` entity.
    #[serde(default)]
    pub view_mode: RuntimeViewMode,
    pub fixed_hz: u32,
    /// Presentation frame cap for Play in this project. The editor keeps its
    /// own frame cap in the global editor settings.
    pub fps_limit: u32,
    /// Per-frame script execution budget for this project's Play runtime.
    pub script_budget_ms: u32,
    /// Per-frame script VM operation ceiling for this project's Play runtime.
    pub script_operation_limit: u64,
    /// Enables full dynamic simulation; basic mode retains character movement.
    pub advanced_physics: bool,
    pub physics_debug_draw: bool,
    #[serde(default)]
    pub proximity: bool,
    pub animation_debug_draw: bool,
    /// World-space gravitational acceleration in meters per second squared.
    pub gravity: Vec3,
    /// Defaults used by explicitly enabled character controllers.
    pub character_jump_height: f32,
    pub character_speed: f32,
    pub character_max_slope_degrees: f32,
    pub max_entities: usize,
    pub input_actions: Vec<RuntimeInputAction>,
    pub input_axes: Vec<RuntimeInputAxis>,
    pub progress: ProgressSettings,
    #[serde(default)]
    pub audio: AudioSettings,
}
impl Default for ProjectRuntimeSettings {
    fn default() -> Self {
        Self {
            startup_session: None,
            active_camera: None,
            view_mode: RuntimeViewMode::ThreeD,
            fixed_hz: 60,
            fps_limit: 60,
            script_budget_ms: 10,
            script_operation_limit: 100_000,
            advanced_physics: true,
            physics_debug_draw: false,
            proximity: false,
            animation_debug_draw: false,
            gravity: Vec3::new(0.0, -9.81, 0.0),
            character_jump_height: 1.5,
            character_speed: 4.0,
            character_max_slope_degrees: 45.0,
            max_entities: 10_000,
            input_actions: Vec::new(),
            input_axes: Vec::new(),
            progress: ProgressSettings::default(),
            audio: AudioSettings::default(),
        }
    }
}

/// Project-scoped audio mix. Values are linear gains in 0..1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    pub master_volume: f32,
    pub music_volume: f32,
    pub sfx_volume: f32,
    pub voice_volume: f32,
    pub ambient_volume: f32,
    pub spatial_audio: bool,
    pub max_voices: u8,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            master_volume: 0.9,
            music_volume: 0.7,
            sfx_volume: 0.9,
            voice_volume: 1.0,
            ambient_volume: 0.8,
            spatial_audio: true,
            // A game mixes engine, sirens, crowd, music, UI and weapons at
            // once. Eight voices was a conservative editor-era guard.
            max_voices: 32,
        }
    }
}

impl AudioSettings {
    pub fn validate(&self) -> Result<(), &'static str> {
        for value in [
            self.master_volume,
            self.music_volume,
            self.sfx_volume,
            self.voice_volume,
            self.ambient_volume,
        ] {
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return Err("Audio bus volumes must be within 0..1.");
            }
        }
        if !(1..=64).contains(&self.max_voices) {
            return Err("Audio max_voices must be within 1..64.");
        }
        Ok(())
    }

    pub fn bus_volume(&self, bus: crate::scene::AudioBus) -> f32 {
        use crate::scene::AudioBus;
        match bus {
            AudioBus::Master => 1.0,
            AudioBus::Music => self.music_volume,
            AudioBus::Sfx => self.sfx_volume,
            AudioBus::Voice => self.voice_volume,
            AudioBus::Ambient => self.ambient_volume,
        }
    }

    pub fn gain(&self, bus: crate::scene::AudioBus) -> f32 {
        self.master_volume * self.bus_volume(bus)
    }
}
impl ProjectRuntimeSettings {
    pub fn validate_input(&self) -> Result<(), String> {
        if !self.gravity.is_finite() || self.gravity.abs().max_element() > 1000.0 {
            return Err("runtime.invalid_gravity".into());
        }
        self.audio
            .validate()
            .map_err(|error| format!("runtime.invalid_audio: {error}"))?;
        if !self.character_jump_height.is_finite()
            || !(0.0..=20.0).contains(&self.character_jump_height)
            || !self.character_speed.is_finite()
            || !(0.0..=100.0).contains(&self.character_speed)
            || !self.character_max_slope_degrees.is_finite()
            || !(0.0..=89.0).contains(&self.character_max_slope_degrees)
        {
            return Err("runtime.invalid_character_settings".into());
        }
        if !(1..=100).contains(&self.script_budget_ms)
            || !(1_000..=1_000_000).contains(&self.script_operation_limit)
        {
            return Err("runtime.invalid_script_budget".into());
        }
        let mut actions = std::collections::HashSet::new();
        let mut axes = std::collections::HashSet::new();
        if self.input_actions.len() > 128
            || self.input_axes.len() > 128
            || self.input_actions.iter().any(|a| {
                a.name.is_empty()
                    || a.name.len() > 128
                    || !actions.insert(a.name.to_ascii_lowercase())
                    || a.keys.len() > 16
                    || a.keys.iter().any(|k| k.is_empty() || k.len() > 64)
            })
            || self.input_axes.iter().any(|a| {
                a.name.is_empty()
                    || a.name.len() > 128
                    || !axes.insert(a.name.to_ascii_lowercase())
                    || a.negative.len() > 64
                    || a.positive.len() > 64
                    || !a.scale.is_finite()
                    || a.scale.abs() > 100.0
            })
        {
            return Err("runtime.invalid_input_bindings".into());
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameCamera {
    pub orthographic: bool,
    pub fov_degrees: f32,
    pub near: f32,
    pub far: f32,
    pub ortho_scale: f32,
}
impl Default for GameCamera {
    fn default() -> Self {
        Self {
            orthographic: false,
            fov_degrees: 60.0,
            near: 0.1,
            far: 1000.0,
            ortho_scale: 10.0,
        }
    }
}
impl GameCamera {
    /// Lens profile used by projects authored as 2D. The editor 2D view uses
    /// the same front-facing orthographic framing.
    pub fn two_d() -> Self {
        Self {
            orthographic: true,
            fov_degrees: 60.0,
            near: 0.1,
            far: 1000.0,
            ortho_scale: 10.0,
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.fov_degrees.is_finite()
            || !(1.0..179.0).contains(&self.fov_degrees)
            || !self.near.is_finite()
            || !self.far.is_finite()
            || self.near <= 0.0
            || self.far <= self.near
            || self.far > 100_000.0
            || !self.ortho_scale.is_finite()
            || self.ortho_scale <= 0.0
        {
            return Err("Invalid camera lens: FOV 1..179, 0 < near < far <= 100000, scale > 0");
        }
        Ok(())
    }
}
/// Resolved pose in SI units. Render hosts translate it to their private camera type.
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeCameraPose {
    pub position: Vec3,
    pub forward: Vec3,
    pub up: Vec3,
    pub projection: GameCamera,
}

/// One actionable reason why the 2D runtime camera contract is not satisfied.
///
/// The validator is shared by the editor Play preflight and the runtime
/// preparation path, so both report the same condition and the editor can
/// localize it from a stable key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TwoDCameraIssue {
    Unbound,
    Missing { uuid: Uuid },
    Duplicate { uuid: Uuid },
    NotACamera { name: String, uuid: Uuid },
    Perspective { name: String, uuid: Uuid },
    InvalidLens { name: String, uuid: Uuid },
    InvalidTransform { name: String, uuid: Uuid },
}

impl TwoDCameraIssue {
    pub const fn code(&self) -> &'static str {
        self.message_key()
    }

    pub const fn message_key(&self) -> &'static str {
        match self {
            Self::Unbound => "runtime.camera.2d_unbound",
            Self::Missing { .. } => "runtime.camera.2d_missing",
            Self::Duplicate { .. } => "runtime.camera.2d_duplicate",
            Self::NotACamera { .. } => "runtime.camera.2d_not_camera",
            Self::Perspective { .. } => "runtime.camera.2d_perspective",
            Self::InvalidLens { .. } => "runtime.camera.2d_invalid_lens",
            Self::InvalidTransform { .. } => "runtime.camera.2d_invalid_transform",
        }
    }

    pub fn detail(&self) -> Option<String> {
        match self {
            Self::Unbound => None,
            Self::Missing { uuid } | Self::Duplicate { uuid } => Some(uuid.to_string()),
            Self::NotACamera { name, uuid }
            | Self::Perspective { name, uuid }
            | Self::InvalidLens { name, uuid }
            | Self::InvalidTransform { name, uuid } => Some(format!("{name} · {uuid}")),
        }
    }

    pub fn message(&self, language: crate::config::Language) -> String {
        crate::i18n::t(self.message_key(), language)
    }
}

/// Returns the first 2D camera contract violation, or `None` when the project
/// is 3D or its linked orthographic camera is valid.
pub fn two_d_camera_issue(
    scene: &crate::scene::SceneGraph,
    settings: &ProjectRuntimeSettings,
) -> Option<TwoDCameraIssue> {
    if !settings.view_mode.is_2d() {
        return None;
    }
    let Some(uuid) = settings.active_camera else {
        return Some(TwoDCameraIssue::Unbound);
    };
    let mut matches = scene
        .iter()
        .filter(|(id, node)| scene.is_valid_node(*id) && node.uuid == uuid);
    let Some((id, node)) = matches.next() else {
        return Some(TwoDCameraIssue::Missing { uuid });
    };
    if matches.next().is_some() {
        return Some(TwoDCameraIssue::Duplicate { uuid });
    }
    let Some(lens) = node.game_camera.as_ref() else {
        return Some(TwoDCameraIssue::NotACamera {
            name: node.name.clone(),
            uuid,
        });
    };
    if !lens.orthographic {
        return Some(TwoDCameraIssue::Perspective {
            name: node.name.clone(),
            uuid,
        });
    }
    if lens.validate().is_err() {
        return Some(TwoDCameraIssue::InvalidLens {
            name: node.name.clone(),
            uuid,
        });
    }
    let matrix = scene.world_matrix(id);
    let position = matrix.transform_point3(Vec3::ZERO);
    let forward = matrix.transform_vector3(-Vec3::Z).normalize_or_zero();
    let up = matrix.transform_vector3(Vec3::Y).normalize_or_zero();
    if !position.is_finite()
        || !forward.is_finite()
        || !up.is_finite()
        || forward.length_squared() < 0.5
        || up.length_squared() < 0.5
        || forward.cross(up).length_squared() < 0.001
    {
        return Some(TwoDCameraIssue::InvalidTransform {
            name: node.name.clone(),
            uuid,
        });
    }
    None
}

#[cfg(test)]
mod physics_settings_tests {
    use super::*;

    #[test]
    fn legacy_runtime_settings_restore_gravity_defaults() {
        let settings: ProjectRuntimeSettings = ron::from_str("(fixed_hz: 30)").unwrap();
        assert_eq!(settings.fixed_hz, 30);
        assert!(settings.advanced_physics);
        assert_eq!(settings.gravity, Vec3::new(0.0, -9.81, 0.0));
        assert_eq!(settings.character_jump_height, 1.5);
        assert_eq!(settings.character_speed, 4.0);
        assert_eq!(settings.character_max_slope_degrees, 45.0);
        assert!(settings.validate_input().is_ok());
    }

    #[test]
    fn invalid_gravity_is_rejected() {
        let mut settings = ProjectRuntimeSettings::default();
        settings.gravity = Vec3::splat(f32::NAN);
        assert!(settings.validate_input().is_err());
        settings.gravity = Vec3::new(0.0, -1001.0, 0.0);
        assert!(settings.validate_input().is_err());
    }

    #[test]
    fn script_budget_and_operation_limit_stay_inside_the_vm_budget() {
        let mut settings = ProjectRuntimeSettings::default();
        settings.script_budget_ms = 0;
        assert_eq!(
            settings.validate_input(),
            Err("runtime.invalid_script_budget".to_string())
        );

        settings.script_budget_ms = 10;
        settings.script_operation_limit = 999;
        assert_eq!(
            settings.validate_input(),
            Err("runtime.invalid_script_budget".to_string())
        );

        settings.script_operation_limit = 100_000;
        assert!(settings.validate_input().is_ok());
    }
}

#[cfg(test)]
mod two_d_camera_tests {
    use super::*;
    use crate::scene::SceneGraph;

    #[test]
    fn legacy_runtime_settings_default_to_three_d() {
        let settings: ProjectRuntimeSettings = ron::from_str("(fixed_hz: 30)").unwrap();
        assert_eq!(settings.view_mode, RuntimeViewMode::ThreeD);
        assert!(!settings.view_mode.is_2d());
    }

    #[test]
    fn the_two_d_contract_reports_actionable_failures_in_order() {
        let mut settings = ProjectRuntimeSettings::default();
        settings.view_mode = RuntimeViewMode::TwoD;
        let mut scene = SceneGraph::new();

        assert_eq!(
            two_d_camera_issue(&scene, &settings),
            Some(TwoDCameraIssue::Unbound)
        );

        let missing = Uuid::new_v4();
        settings.active_camera = Some(missing);
        assert_eq!(
            two_d_camera_issue(&scene, &settings),
            Some(TwoDCameraIssue::Missing { uuid: missing })
        );

        let id = scene.add_root("Camera");
        let uuid = scene.get(id).unwrap().uuid;
        settings.active_camera = Some(uuid);
        assert_eq!(
            two_d_camera_issue(&scene, &settings),
            Some(TwoDCameraIssue::NotACamera {
                name: "Camera".to_string(),
                uuid
            })
        );

        scene.get_mut(id).unwrap().game_camera = Some(GameCamera::default());
        assert_eq!(
            two_d_camera_issue(&scene, &settings),
            Some(TwoDCameraIssue::Perspective {
                name: "Camera".to_string(),
                uuid
            })
        );

        scene.get_mut(id).unwrap().game_camera = Some(GameCamera::two_d());
        assert_eq!(two_d_camera_issue(&scene, &settings), None);

        scene
            .get_mut(id)
            .unwrap()
            .game_camera
            .as_mut()
            .unwrap()
            .ortho_scale = 0.0;
        assert_eq!(
            two_d_camera_issue(&scene, &settings),
            Some(TwoDCameraIssue::InvalidLens {
                name: "Camera".to_string(),
                uuid
            })
        );

        scene.get_mut(id).unwrap().game_camera = Some(GameCamera::two_d());
        scene.get_mut(id).unwrap().scale = Vec3::ZERO;
        assert_eq!(
            two_d_camera_issue(&scene, &settings),
            Some(TwoDCameraIssue::InvalidTransform {
                name: "Camera".to_string(),
                uuid
            })
        );

        settings.view_mode = RuntimeViewMode::ThreeD;
        assert_eq!(two_d_camera_issue(&scene, &settings), None);
    }
}
