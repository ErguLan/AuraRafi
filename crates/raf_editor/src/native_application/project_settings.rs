//! Project setting mutations applied from the Settings surface and commands.

use glam::Vec3;
use raf_core::config::{ScriptExecutionMode, ScriptLanguage};
use raf_core::project::{
    BuildingStyle, EditorViewMode, GeometryDetailMode, ProjectSettings, TextureQualityMode,
    ViewportResolutionMode,
};
use raf_core::runtime_config::{GameCamera, RuntimeViewMode};
use raf_core::scene::ParticleQuality;

use super::layout::project_layout_request;
use super::NativeEditorApplication;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct ProjectSettingsMutation {
    pub(super) changed: bool,
    pub(super) layout_changed: bool,
    pub(super) view_changed: bool,
}

impl ProjectSettingsMutation {
    const fn changed(layout_changed: bool) -> Self {
        Self {
            changed: true,
            layout_changed,
            view_changed: false,
        }
    }

    const fn without_layout(changed: bool) -> Self {
        Self {
            changed,
            layout_changed: false,
            view_changed: false,
        }
    }

    const fn with_view(changed: bool) -> Self {
        Self {
            changed,
            layout_changed: false,
            view_changed: true,
        }
    }
}

pub(super) fn apply_project_setting_toggle(
    settings: &mut ProjectSettings,
    key: &str,
    value: bool,
) -> ProjectSettingsMutation {
    let mut layout_changed = false;
    let changed = match key {
        "project-settings.advanced-physics" => {
            let changed = settings.runtime.advanced_physics != value;
            settings.runtime.advanced_physics = value;
            changed
        }
        "project-settings.physics-debug-draw" if settings.enable_physics => {
            let changed = settings.runtime.physics_debug_draw != value;
            settings.runtime.physics_debug_draw = value;
            changed
        }
        "project-settings.animation-debug-draw" => {
            let changed = settings.runtime.animation_debug_draw != value;
            settings.runtime.animation_debug_draw = value;
            changed
        }
        "project-settings.spatial-audio" => {
            let changed = settings.runtime.audio.spatial_audio != value;
            settings.runtime.audio.spatial_audio = value;
            changed
        }
        "project-settings.progress-enabled" => {
            let changed = settings.runtime.progress.enabled != value;
            settings.runtime.progress.enabled = value;
            changed
        }
        "project-settings.progress-autosave" => {
            let changed = settings.runtime.progress.autosave != value;
            settings.runtime.progress.autosave = value;
            changed
        }
        "project-settings.show-hierarchy" => {
            layout_changed = settings.show_hierarchy_panel != value;
            settings.show_hierarchy_panel = value;
            layout_changed
        }
        "project-settings.show-properties" => {
            layout_changed = settings.show_properties_panel != value;
            settings.show_properties_panel = value;
            layout_changed
        }
        "project-settings.enable-console" => {
            let changed = settings.enable_console_commands != value;
            settings.enable_console_commands = value;
            changed
        }
        "project-settings.enable-audio" => {
            let changed = settings.enable_audio != value;
            settings.enable_audio = value;
            changed
        }
        "project-settings.proximity" => {
            let changed = settings.runtime.proximity != value;
            settings.runtime.proximity = value;
            changed
        }
        "project-settings.enable-physics" => {
            let changed = settings.enable_physics != value;
            settings.enable_physics = value;
            changed
        }
        "project-settings.pause-unfocused" => {
            let changed = settings.pause_when_unfocused != value;
            settings.pause_when_unfocused = value;
            changed
        }
        "project-settings.enable-scripting" => {
            let changed = settings.enable_scripting != value;
            settings.enable_scripting = value;
            changed
        }
        "project-settings.auto-attach-scripts" => {
            let changed = settings.auto_attach_scripts != value;
            settings.auto_attach_scripts = value;
            changed
        }
        "project-settings.allow-gpu-features" => {
            let changed = settings.allow_gpu_features != value;
            settings.allow_gpu_features = value;
            changed
        }
        "project-settings.depth-accurate" => {
            let changed = settings.depth_accurate != value;
            settings.depth_accurate = value;
            changed
        }
        "project-settings.world-streaming" => {
            let changed = settings.world_streaming_enabled != value;
            settings.world_streaming_enabled = value;
            changed
        }
        "project-settings.scene-packet-reuse" => {
            let changed = settings.scene_packet_reuse != value;
            settings.scene_packet_reuse = value;
            changed
        }
        "project-settings.particles-enabled" => {
            let changed = settings.particle_runtime.enabled != value;
            settings.particle_runtime.enabled = value;
            changed
        }
        "project-settings.electronics-snap-to-grid" => {
            let changed = settings.electronics_snap_to_grid != value;
            settings.electronics_snap_to_grid = value;
            changed
        }
        "project-settings.language.rhai" => {
            let before = settings.allowed_script_languages.has(ScriptLanguage::Rhai);
            settings
                .allowed_script_languages
                .set(ScriptLanguage::Rhai, value);
            before != value
        }
        "project-settings.language.cpp" => {
            let before = settings.allowed_script_languages.has(ScriptLanguage::Cpp);
            settings
                .allowed_script_languages
                .set(ScriptLanguage::Cpp, value);
            before != value
        }
        // Visual Nodes intentionally remains outside this pass. Its settings
        // contract is being replaced independently.
        "project-settings.language.nodes" => false,
        "project-settings.building-style.free" if value => {
            let changed = settings.building_style != BuildingStyle::Free;
            settings.building_style = BuildingStyle::Free;
            changed
        }
        "project-settings.building-style.professional" if value => {
            let changed = settings.building_style != BuildingStyle::Organized;
            settings.building_style = BuildingStyle::Organized;
            changed
        }
        _ => false,
    };
    ProjectSettingsMutation {
        changed,
        layout_changed,
        view_changed: false,
    }
}

pub(super) fn apply_project_setting_range(
    settings: &mut ProjectSettings,
    key: &str,
    value: f32,
) -> ProjectSettingsMutation {
    if !value.is_finite() {
        return ProjectSettingsMutation::default();
    }
    let snap = |value: f32, min: f32, max: f32, step: f32| {
        (min + ((value.clamp(min, max) - min) / step).round() * step).clamp(min, max)
    };
    let changed = match key {
        "project-settings.character-jump-height" => {
            let next = snap(value, 0.0, 20.0, 0.05);
            let changed = settings.runtime.character_jump_height != next;
            settings.runtime.character_jump_height = next;
            changed
        }
        "project-settings.character-speed" => {
            let next = snap(value, 0.0, 100.0, 0.1);
            let changed = settings.runtime.character_speed != next;
            settings.runtime.character_speed = next;
            changed
        }
        "project-settings.character-max-slope" => {
            let next = snap(value, 0.0, 89.0, 1.0);
            let changed = settings.runtime.character_max_slope_degrees != next;
            settings.runtime.character_max_slope_degrees = next;
            changed
        }
        "project-settings.progress-interval" => {
            let next = value.round().clamp(10.0, 3600.0) as u32;
            let changed = settings.runtime.progress.autosave_seconds != next;
            settings.runtime.progress.autosave_seconds = next;
            changed
        }
        "project-settings.audio-master" => {
            let next = snap(value, 0.0, 1.0, 0.01);
            let changed = settings.runtime.audio.master_volume != next;
            settings.runtime.audio.master_volume = next;
            changed
        }
        "project-settings.audio-music" => {
            let next = snap(value, 0.0, 1.0, 0.01);
            let changed = settings.runtime.audio.music_volume != next;
            settings.runtime.audio.music_volume = next;
            changed
        }
        "project-settings.audio-sfx" => {
            let next = snap(value, 0.0, 1.0, 0.01);
            let changed = settings.runtime.audio.sfx_volume != next;
            settings.runtime.audio.sfx_volume = next;
            changed
        }
        "project-settings.audio-voice" => {
            let next = snap(value, 0.0, 1.0, 0.01);
            let changed = settings.runtime.audio.voice_volume != next;
            settings.runtime.audio.voice_volume = next;
            changed
        }
        "project-settings.audio-ambient" => {
            let next = snap(value, 0.0, 1.0, 0.01);
            let changed = settings.runtime.audio.ambient_volume != next;
            settings.runtime.audio.ambient_volume = next;
            changed
        }
        "project-settings.runtime-fixed-hz" => {
            let next = value.round().clamp(15.0, 120.0) as u32;
            let changed = next != settings.runtime.fixed_hz;
            settings.runtime.fixed_hz = next;
            changed
        }
        "project-settings.runtime-fps-limit" => {
            let next = value.round().clamp(15.0, 120.0) as u32;
            let changed = next != settings.runtime.fps_limit;
            settings.runtime.fps_limit = next;
            changed
        }
        "project-settings.runtime-script-budget" => {
            let next = value.round().clamp(1.0, 100.0) as u32;
            let changed = next != settings.runtime.script_budget_ms;
            settings.runtime.script_budget_ms = next;
            changed
        }
        "project-settings.runtime-script-operation-limit" => {
            let next = value.round().clamp(1_000.0, 1_000_000.0) as u64;
            let changed = next != settings.runtime.script_operation_limit;
            settings.runtime.script_operation_limit = next;
            changed
        }
        "project-settings.runtime-max-entities" => {
            let next = value.round().clamp(100.0, 100_000.0) as usize;
            let changed = next != settings.runtime.max_entities;
            settings.runtime.max_entities = next;
            changed
        }
        "project-settings.particle-max" => {
            let next = value.round().clamp(0.0, 250_000.0) as u32;
            let changed = next != settings.particle_runtime.max_particles;
            settings.particle_runtime.max_particles = next;
            changed
        }
        "project-settings.particle-time-scale" => {
            let next = value.clamp(0.0, 4.0);
            let changed = (next - settings.particle_runtime.time_scale).abs() > f32::EPSILON;
            settings.particle_runtime.time_scale = next;
            changed
        }
        "project-settings.particle-wind-x" => {
            let next = value.clamp(-20.0, 20.0);
            let changed = (next - settings.particle_runtime.wind[0]).abs() > f32::EPSILON;
            settings.particle_runtime.wind[0] = next;
            changed
        }
        "project-settings.particle-wind-y" => {
            let next = value.clamp(-20.0, 20.0);
            let changed = (next - settings.particle_runtime.wind[1]).abs() > f32::EPSILON;
            settings.particle_runtime.wind[1] = next;
            changed
        }
        "project-settings.particle-wind-z" => {
            let next = value.clamp(-20.0, 20.0);
            let changed = (next - settings.particle_runtime.wind[2]).abs() > f32::EPSILON;
            settings.particle_runtime.wind[2] = next;
            changed
        }
        "project-settings.building-snap-step" => {
            let next = snap(value, 0.5, 2.0, 0.05);
            if (settings.building_snap_step - next).abs() <= f32::EPSILON {
                false
            } else {
                settings.building_snap_step = next;
                true
            }
        }
        "project-settings.electronics-schematic-grid-step" => {
            let next = snap(value, 1.0, 100.0, 1.0);
            if (settings.electronics_schematic_grid_step_mm - next).abs() <= f32::EPSILON {
                false
            } else {
                settings.electronics_schematic_grid_step_mm = next;
                true
            }
        }
        "project-settings.electronics-pcb-grid-step" => {
            let next = snap(value, 0.05, 100.0, 0.05);
            if (settings.electronics_pcb_grid_step_mm - next).abs() <= f32::EPSILON {
                false
            } else {
                settings.electronics_pcb_grid_step_mm = next;
                true
            }
        }
        "project-settings.depth-resolution-scale" => {
            let next = snap(value, 0.35, 1.0, 0.05);
            if (settings.depth_resolution_scale - next).abs() <= f32::EPSILON {
                false
            } else {
                settings.depth_resolution_scale = next;
                true
            }
        }
        "project-settings.stream-region-size" => {
            let next = snap(value, 32.0, 512.0, 16.0);
            if (settings.world_stream_region_size - next).abs() <= f32::EPSILON {
                false
            } else {
                settings.world_stream_region_size = next;
                true
            }
        }
        "project-settings.stream-radius" => {
            let next = snap(value, 1.0, 8.0, 1.0) as u32;
            if settings.world_stream_load_radius == next {
                false
            } else {
                settings.world_stream_load_radius = next;
                true
            }
        }
        "project-settings.stream-lod-bias" => {
            let next = snap(value, 0.0, 4.0, 1.0) as i8;
            if settings.world_stream_lod_bias == next {
                false
            } else {
                settings.world_stream_lod_bias = next;
                true
            }
        }
        _ => false,
    };
    ProjectSettingsMutation {
        changed,
        layout_changed: false,
        view_changed: false,
    }
}

pub(super) fn apply_project_setting_command(
    settings: &mut ProjectSettings,
    command: &str,
) -> ProjectSettingsMutation {
    match command {
        command if command.starts_with("project-settings.gravity-preset.") => {
            if !settings.enable_physics || !settings.runtime.advanced_physics {
                return ProjectSettingsMutation::default();
            }
            let (gravity, jump_height, speed, slope) = match command.rsplit('.').next() {
                Some("earth") => (glam::Vec3::new(0.0, -9.81, 0.0), 1.5, 4.0, 45.0),
                Some("moon") => (glam::Vec3::new(0.0, -1.62, 0.0), 1.5, 4.0, 45.0),
                Some("arcade") => (glam::Vec3::new(0.0, -20.0, 0.0), 2.5, 6.0, 50.0),
                _ => return ProjectSettingsMutation::default(),
            };
            let changed = settings.runtime.gravity != gravity
                || settings.runtime.character_jump_height != jump_height
                || settings.runtime.character_speed != speed
                || settings.runtime.character_max_slope_degrees != slope;
            settings.runtime.gravity = gravity;
            settings.runtime.character_jump_height = jump_height;
            settings.runtime.character_speed = speed;
            settings.runtime.character_max_slope_degrees = slope;
            ProjectSettingsMutation::without_layout(changed)
        }
        command if command.starts_with("project-settings.progress-location.") => {
            use raf_core::runtime_config::ProgressLocation;
            let location = match command.rsplit('.').next() {
                Some("appdata") => ProgressLocation::AppData,
                Some("portable") => ProgressLocation::Portable,
                Some("custom") => ProgressLocation::Custom,
                _ => return ProjectSettingsMutation::default(),
            };
            let changed = settings.runtime.progress.location != location;
            settings.runtime.progress.location = location;
            ProjectSettingsMutation::without_layout(changed)
        }
        "project-settings.default-view.2d" => {
            let changed = settings.default_editor_view != EditorViewMode::View2d;
            settings.default_editor_view = EditorViewMode::View2d;
            ProjectSettingsMutation::with_view(changed)
        }
        "project-settings.default-view.3d" => {
            let changed = settings.default_editor_view != EditorViewMode::View3d;
            settings.default_editor_view = EditorViewMode::View3d;
            ProjectSettingsMutation::with_view(changed)
        }
        "project-settings.reset-panels" => {
            let changed = !settings.show_hierarchy_panel || !settings.show_properties_panel;
            settings.show_hierarchy_panel = true;
            settings.show_properties_panel = true;
            if changed {
                ProjectSettingsMutation::changed(true)
            } else {
                ProjectSettingsMutation::default()
            }
        }
        "project-settings.save.standard" => {
            let changed = settings.linear_save;
            settings.linear_save = false;
            ProjectSettingsMutation::without_layout(changed)
        }
        "project-settings.save.linear" => {
            let changed = !settings.linear_save;
            settings.linear_save = true;
            ProjectSettingsMutation::without_layout(changed)
        }
        "project-settings.script-mode.disabled" if settings.enable_scripting => {
            let changed = settings.script_execution_mode != ScriptExecutionMode::Disabled;
            settings.script_execution_mode = ScriptExecutionMode::Disabled;
            ProjectSettingsMutation::without_layout(changed)
        }
        "project-settings.script-mode.editor" if settings.enable_scripting => {
            let changed = settings.script_execution_mode != ScriptExecutionMode::EditorOnly;
            settings.script_execution_mode = ScriptExecutionMode::EditorOnly;
            ProjectSettingsMutation::without_layout(changed)
        }
        "project-settings.script-mode.runtime" if settings.enable_scripting => {
            let changed = settings.script_execution_mode != ScriptExecutionMode::Runtime;
            settings.script_execution_mode = ScriptExecutionMode::Runtime;
            ProjectSettingsMutation::without_layout(changed)
        }
        "project-settings.viewport-resolution.efficient" => {
            let changed = settings.viewport_resolution != ViewportResolutionMode::Efficient;
            settings.viewport_resolution = ViewportResolutionMode::Efficient;
            ProjectSettingsMutation::without_layout(changed)
        }
        "project-settings.viewport-resolution.adaptive" => {
            let changed = settings.viewport_resolution != ViewportResolutionMode::Adaptive;
            settings.viewport_resolution = ViewportResolutionMode::Adaptive;
            ProjectSettingsMutation::without_layout(changed)
        }
        "project-settings.viewport-resolution.full" => {
            let changed = settings.viewport_resolution != ViewportResolutionMode::FullResolution;
            settings.viewport_resolution = ViewportResolutionMode::FullResolution;
            ProjectSettingsMutation::without_layout(changed)
        }
        "project-settings.geometry-detail.efficient" => {
            let changed = settings.geometry_detail != GeometryDetailMode::Efficient;
            settings.geometry_detail = GeometryDetailMode::Efficient;
            ProjectSettingsMutation::without_layout(changed)
        }
        "project-settings.geometry-detail.adaptive" => {
            let changed = settings.geometry_detail != GeometryDetailMode::Adaptive;
            settings.geometry_detail = GeometryDetailMode::Adaptive;
            ProjectSettingsMutation::without_layout(changed)
        }
        "project-settings.geometry-detail.detailed" => {
            let changed = settings.geometry_detail != GeometryDetailMode::Detailed;
            settings.geometry_detail = GeometryDetailMode::Detailed;
            ProjectSettingsMutation::without_layout(changed)
        }
        "project-settings.texture-quality.efficient" => {
            let changed = settings.texture_quality != TextureQualityMode::Efficient;
            settings.texture_quality = TextureQualityMode::Efficient;
            ProjectSettingsMutation::without_layout(changed)
        }
        "project-settings.texture-quality.adaptive" => {
            let changed = settings.texture_quality != TextureQualityMode::Adaptive;
            settings.texture_quality = TextureQualityMode::Adaptive;
            ProjectSettingsMutation::without_layout(changed)
        }
        "project-settings.texture-quality.detailed" => {
            let changed = settings.texture_quality != TextureQualityMode::Detailed;
            settings.texture_quality = TextureQualityMode::Detailed;
            ProjectSettingsMutation::without_layout(changed)
        }
        "project-settings.particle-quality.potato"
        | "project-settings.particle-quality.low"
        | "project-settings.particle-quality.medium"
        | "project-settings.particle-quality.high"
        | "project-settings.particle-quality.epic" => {
            let quality = match command {
                "project-settings.particle-quality.potato" => ParticleQuality::Potato,
                "project-settings.particle-quality.low" => ParticleQuality::Low,
                "project-settings.particle-quality.medium" => ParticleQuality::Medium,
                "project-settings.particle-quality.high" => ParticleQuality::High,
                _ => ParticleQuality::Epic,
            };
            let changed = settings.particle_runtime.quality != quality;
            settings.particle_runtime.quality = quality;
            ProjectSettingsMutation::without_layout(changed)
        }
        _ => ProjectSettingsMutation::default(),
    }
}

impl NativeEditorApplication {
    fn commit_project_settings_mutation(&mut self, mutation: ProjectSettingsMutation) {
        if !mutation.changed {
            return;
        }

        let layout_request = if mutation.layout_changed {
            match (self.runtime.as_ref(), self.project.as_ref()) {
                (Some(runtime), Some(project)) => {
                    let size = runtime.layout().window.logical_size();
                    Some(project_layout_request(
                        project.project_type,
                        [size[0] as f32, size[1] as f32],
                        Some(project),
                    ))
                }
                _ => None,
            }
        } else {
            None
        };

        if let Some(project) = self.project.as_mut() {
            if let Err(error) = project.save() {
                tracing::warn!(%error, "project settings save failed");
            }
        }
        if let Some(request) = layout_request {
            if let Some(runtime) = self.runtime.as_mut() {
                runtime.set_layout_request(request);
            }
        }
        self.apply_live_project_settings();
        if mutation.view_changed {
            let mode = self
                .project
                .as_ref()
                .filter(|project| project.project_type == raf_core::project::ProjectType::Game)
                .map(|project| project.settings.default_editor_view);
            if let (Some(mode), Some(runtime)) = (mode, self.runtime.as_mut()) {
                runtime.set_editor_view_mode(mode);
            }
        }
    }

    pub(super) fn apply_project_setting_toggle_intent(&mut self, key: String, value: bool) {
        // The project flag is intentionally subordinate to the global
        // command capability. The disabled UI never emits this path, but the
        // domain boundary also enforces it for automation and stale surfaces.
        if key == "project-settings.enable-console" && !self.settings_state.command_console_enabled
        {
            return;
        }
        let mutation = self
            .project
            .as_mut()
            .map(|project| apply_project_setting_toggle(&mut project.settings, &key, value))
            .unwrap_or_default();
        self.commit_project_settings_mutation(mutation);
    }

    pub(super) fn apply_project_setting_range_intent(&mut self, key: String, value: f32) {
        let mutation = self
            .project
            .as_mut()
            .map(|project| apply_project_setting_range(&mut project.settings, &key, value))
            .unwrap_or_default();
        self.commit_project_settings_mutation(mutation);
    }

    pub(super) fn apply_project_setting_text_intent(&mut self, key: String, value: String) {
        if let Some(field) = key.strip_prefix("project-settings.runtime.") {
            let result = self.project.as_mut().map(|project| -> Result<(), String> {
                if field == "gravity"
                    && (!project.settings.enable_physics
                        || !project.settings.runtime.advanced_physics)
                {
                    return Err("runtime.invalid_setting".into());
                }
                crate::runtime_project_settings::apply_text(
                    &mut project.settings.runtime,
                    field,
                    &value,
                )
            });
            match result {
                Some(Ok(())) => self.commit_project_settings_mutation(
                    ProjectSettingsMutation::without_layout(true),
                ),
                Some(Err(error)) => {
                    if let Some(workbench) = &mut self.workbench {
                        workbench.log_console_output(crate::commands::CommandOutput::error(
                            raf_core::i18n::t("app.project_settings", self.settings_state.language),
                            raf_core::i18n::t(
                                "runtime.invalid_setting",
                                self.settings_state.language,
                            ) + ": "
                                + error.as_str(),
                        ));
                    }
                }
                None => {}
            }
            return;
        }
        let mutation = if key == "project-settings.default_scene_name" {
            let value = value.trim();
            if value.is_empty() {
                ProjectSettingsMutation::default()
            } else if let Some(project) = self.project.as_mut() {
                if project.settings.default_scene_name == value {
                    ProjectSettingsMutation::default()
                } else {
                    project.settings.default_scene_name = value.to_string();
                    ProjectSettingsMutation::without_layout(true)
                }
            } else {
                ProjectSettingsMutation::default()
            }
        } else {
            ProjectSettingsMutation::default()
        };
        self.commit_project_settings_mutation(mutation);
    }

    pub(super) fn apply_project_setting_command_intent(&mut self, command: String) {
        if matches!(
            command.as_str(),
            "project-settings.progress-folder.choose" | "project-settings.progress-folder.revoke"
        ) {
            let Some(project) = &self.project else {
                return;
            };
            let id = project.id;
            if command.ends_with(".revoke") {
                self.settings_state.runtime_save_roots.remove(&id);
            } else {
                let current = self
                    .settings_state
                    .runtime_save_roots
                    .get(&id)
                    .unwrap_or(&project.path)
                    .display()
                    .to_string();
                let Some(path) = crate::folder_picker::pick_folder(&current) else {
                    return;
                };
                let Ok(path) = path.canonicalize() else {
                    return;
                };
                if !path.is_absolute() || !path.is_dir() {
                    return;
                }
                self.settings_state.runtime_save_roots.insert(id, path);
            }
            self.persist_settings();
            self.apply_committed_settings();
            return;
        }
        if command.starts_with("project-settings.game-view.")
            || command.starts_with("project-settings.game-camera.")
            || command == "project-settings.runtime.camera.selected"
            || command == "project-settings.runtime.camera.clear"
        {
            self.apply_game_camera_command(&command);
            return;
        }
        let mutation = self
            .project
            .as_mut()
            .map(|project| apply_project_setting_command(&mut project.settings, &command))
            .unwrap_or_default();
        self.commit_project_settings_mutation(mutation);
    }

    fn project_game_view_mode(&self) -> RuntimeViewMode {
        self.project
            .as_ref()
            .map(|project| project.settings.runtime.view_mode)
            .unwrap_or_default()
    }

    fn log_game_camera_error(&mut self, key: &str, detail: impl Into<String>) {
        let language = self.settings_state.language;
        let title = raf_core::i18n::t("app.project_game_camera", language);
        let detail = detail.into();
        let message = if detail.is_empty() {
            raf_core::i18n::t(key, language)
        } else {
            format!("{}: {}", raf_core::i18n::t(key, language), detail)
        };
        if let Some(workbench) = &mut self.workbench {
            workbench.log_console_output(crate::commands::CommandOutput::error(title, message));
        }
    }

    fn apply_game_camera_command(&mut self, command: &str) {
        if let Some(slug) = command.strip_prefix("project-settings.game-view.") {
            let Some(mode) = RuntimeViewMode::from_slug(slug) else {
                return;
            };
            if let Some(project) = &mut self.project {
                if project.settings.runtime.view_mode != mode {
                    project.settings.runtime.view_mode = mode;
                    self.commit_project_settings_mutation(ProjectSettingsMutation::without_layout(
                        true,
                    ));
                }
            }
            return;
        }

        if let Some(raw_uuid) = command.strip_prefix("project-settings.game-camera.bind:") {
            let uuid = match uuid::Uuid::parse_str(raw_uuid.trim()) {
                Ok(uuid) => uuid,
                Err(_) => {
                    self.log_game_camera_error(
                        "app.project_camera_bind_failed",
                        raw_uuid.to_string(),
                    );
                    return;
                }
            };
            let valid = self.scene.iter().any(|(id, node)| {
                self.scene.is_valid_node(id) && node.uuid == uuid && node.game_camera.is_some()
            });
            if !valid {
                self.log_game_camera_error("app.project_camera_bind_failed", uuid.to_string());
                return;
            }
            if let Some(project) = &mut self.project {
                project.settings.runtime.active_camera = Some(uuid);
            }
            self.commit_project_settings_mutation(ProjectSettingsMutation::without_layout(true));
            return;
        }

        if command == "project-settings.game-camera.clear"
            || command == "project-settings.runtime.camera.clear"
        {
            if let Some(project) = &mut self.project {
                project.settings.runtime.active_camera = None;
            }
            self.commit_project_settings_mutation(ProjectSettingsMutation::without_layout(true));
            return;
        }

        if command == "project-settings.game-camera.create" {
            let two_d = self.project_game_view_mode().is_2d();
            let mut created = None;
            if let Some(runtime) = &mut self.runtime {
                runtime.mutate_scene(&mut self.scene, |scene| {
                    let id = scene.add_root(if two_d { "2D Camera" } else { "Game Camera" });
                    if let Some(node) = scene.get_mut(id) {
                        node.game_camera = Some(if two_d {
                            GameCamera::two_d()
                        } else {
                            GameCamera::default()
                        });
                        node.position = if two_d {
                            Vec3::new(0.0, 0.0, 10.0)
                        } else {
                            Vec3::new(0.0, 2.0, 6.0)
                        };
                        node.rotation = if two_d {
                            Vec3::ZERO
                        } else {
                            Vec3::new(-15.0, 0.0, 0.0)
                        };
                        created = Some((id, node.uuid));
                    }
                });
                if let Some((id, _)) = created {
                    runtime.game_viewport_mut().selected = vec![id];
                }
            }
            if let Some((_, uuid)) = created {
                if let Some(project) = &mut self.project {
                    project.settings.runtime.active_camera = Some(uuid);
                }
                self.commit_project_settings_mutation(ProjectSettingsMutation::without_layout(
                    true,
                ));
            } else {
                self.log_game_camera_error(
                    "app.project_camera_create_failed",
                    "editor viewport unavailable",
                );
            }
            return;
        }

        if command == "project-settings.game-camera.orthographic" {
            let Some(uuid) = self
                .project
                .as_ref()
                .and_then(|project| project.settings.runtime.active_camera)
            else {
                self.log_game_camera_error("app.project_camera_unbound", "");
                return;
            };
            let Some(id) = self
                .scene
                .iter()
                .find(|(_, node)| node.uuid == uuid)
                .map(|(id, _)| id)
            else {
                self.log_game_camera_error("app.project_camera_missing", uuid.to_string());
                return;
            };
            let Some(runtime) = &mut self.runtime else {
                self.log_game_camera_error(
                    "app.project_camera_update_failed",
                    "editor viewport unavailable",
                );
                return;
            };
            let changed = runtime.mutate_scene(&mut self.scene, |scene| {
                if let Some(node) = scene.get_mut(id) {
                    if let Some(lens) = node.game_camera.as_mut() {
                        lens.orthographic = true;
                        if !lens.ortho_scale.is_finite() || lens.ortho_scale <= 0.0 {
                            lens.ortho_scale = 10.0;
                        }
                    }
                }
            });
            if changed {
                self.commit_project_settings_mutation(ProjectSettingsMutation::without_layout(
                    true,
                ));
            }
            return;
        }

        if command == "project-settings.game-camera.use-selection"
            || command == "project-settings.runtime.camera.selected"
        {
            let target = self
                .runtime
                .as_ref()
                .and_then(|runtime| runtime.game_viewport().selected.first().copied());
            let Some(id) = target else {
                self.log_game_camera_error("app.project_camera_select_entity", "");
                return;
            };
            let Some(uuid) = self
                .scene
                .get(id)
                .filter(|_| self.scene.is_valid_node(id))
                .map(|node| node.uuid)
            else {
                self.log_game_camera_error("app.project_camera_select_entity", "");
                return;
            };
            let two_d = self.project_game_view_mode().is_2d();
            let needs_component = self
                .scene
                .get(id)
                .is_some_and(|node| node.game_camera.is_none());
            if needs_component {
                let Some(runtime) = &mut self.runtime else {
                    self.log_game_camera_error(
                        "app.project_camera_update_failed",
                        "editor viewport unavailable",
                    );
                    return;
                };
                runtime.mutate_scene(&mut self.scene, |scene| {
                    if let Some(node) = scene.get_mut(id) {
                        if node.game_camera.is_none() {
                            node.game_camera = Some(if two_d {
                                GameCamera::two_d()
                            } else {
                                GameCamera::default()
                            });
                        }
                    }
                });
            }
            if let Some(project) = &mut self.project {
                project.settings.runtime.active_camera = Some(uuid);
            }
            self.commit_project_settings_mutation(ProjectSettingsMutation::without_layout(true));
            return;
        }
    }

    pub(super) fn apply_live_project_settings(&mut self) {
        let Some(project) = self.project.as_ref() else {
            return;
        };
        let project_settings = project.settings.clone();
        let global_settings = self.settings_state.clone();
        if let Some(runtime) = self.runtime.as_mut() {
            runtime.apply_engine_settings(&global_settings, project_settings.allow_gpu_features);
            runtime.apply_project_settings(&project_settings);
            runtime.set_project_asset_root(Some(project.path.as_path()));
            runtime.request_canvas_frame();
        }
        if let Some(editor) = self.electronics_editor.as_mut() {
            editor.apply_project_settings(&project_settings);
        }
    }
}
