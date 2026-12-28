use super::*;

pub(super) fn runtime(
    palette: StudioUiPalette,
    project: &Project,
    global_console_commands_enabled: bool,
) -> UiNode {
    section(palette, "project-settings.runtime", "app.project_runtime")
        .with_child(range_row_disabled(
            palette,
            "project-settings.runtime-fps-limit",
            "runtime.fps_limit",
            "project-settings.runtime-fps-limit",
            project.settings.runtime.fps_limit as f32,
            15.0,
            120.0,
            1.0,
            format!("{} fps", project.settings.runtime.fps_limit),
            false,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.runtime-script-budget",
            "runtime.script_budget_ms",
            "project-settings.runtime-script-budget",
            project.settings.runtime.script_budget_ms as f32,
            1.0,
            100.0,
            1.0,
            format!("{} ms", project.settings.runtime.script_budget_ms),
            !project.settings.enable_scripting,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.runtime-script-operation-limit",
            "runtime.script_operation_limit",
            "project-settings.runtime-script-operation-limit",
            project.settings.runtime.script_operation_limit as f32,
            1_000.0,
            1_000_000.0,
            1_000.0,
            project.settings.runtime.script_operation_limit.to_string(),
            !project.settings.enable_scripting,
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.enable-audio",
            "app.enable_audio",
            "project-settings.enable-audio",
            project.settings.enable_audio,
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.spatial-audio",
            "app.audio_spatial_enabled",
            "project-settings.spatial-audio",
            project.settings.runtime.audio.spatial_audio,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.audio-master",
            "app.audio_master_volume",
            "project-settings.audio-master",
            project.settings.runtime.audio.master_volume,
            0.0,
            1.0,
            0.01,
            format!("{:.2}", project.settings.runtime.audio.master_volume),
            !project.settings.enable_audio,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.audio-music",
            "app.audio_music_volume",
            "project-settings.audio-music",
            project.settings.runtime.audio.music_volume,
            0.0,
            1.0,
            0.01,
            format!("{:.2}", project.settings.runtime.audio.music_volume),
            !project.settings.enable_audio,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.audio-sfx",
            "app.audio_sfx_volume",
            "project-settings.audio-sfx",
            project.settings.runtime.audio.sfx_volume,
            0.0,
            1.0,
            0.01,
            format!("{:.2}", project.settings.runtime.audio.sfx_volume),
            !project.settings.enable_audio,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.audio-voice",
            "app.audio_voice_volume",
            "project-settings.audio-voice",
            project.settings.runtime.audio.voice_volume,
            0.0,
            1.0,
            0.01,
            format!("{:.2}", project.settings.runtime.audio.voice_volume),
            !project.settings.enable_audio,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.audio-ambient",
            "app.audio_ambient_volume",
            "project-settings.audio-ambient",
            project.settings.runtime.audio.ambient_volume,
            0.0,
            1.0,
            0.01,
            format!("{:.2}", project.settings.runtime.audio.ambient_volume),
            !project.settings.enable_audio,
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.enable-physics",
            "app.enable_physics",
            "project-settings.enable-physics",
            project.settings.enable_physics,
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.proximity",
            "starter.proximity",
            "project-settings.proximity",
            project.settings.runtime.proximity,
        ))
        .with_child(toggle_row_disabled(
            palette,
            "project-settings.advanced-physics",
            "runtime.advanced_physics",
            "project-settings.advanced-physics",
            project.settings.runtime.advanced_physics,
            !project.settings.enable_physics,
        ))
        .with_child(toggle_row_disabled(
            palette,
            "project-settings.physics-debug-draw",
            "runtime.physics_debug_draw",
            "project-settings.physics-debug-draw",
            project.settings.runtime.physics_debug_draw,
            !project.settings.enable_physics,
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.animation-debug-draw",
            "runtime.animation_debug_draw",
            "project-settings.animation-debug-draw",
            project.settings.runtime.animation_debug_draw,
        ))
        .with_child(segment_row_disabled(
            palette,
            "project-settings.gravity-preset",
            "runtime.gravity_preset",
            &[
                (
                    "runtime.gravity_earth",
                    "project-settings.gravity-preset.earth",
                    project.settings.runtime.gravity == glam::Vec3::new(0.0, -9.81, 0.0)
                        && project.settings.runtime.character_jump_height == 1.5
                        && project.settings.runtime.character_speed == 4.0
                        && project.settings.runtime.character_max_slope_degrees == 45.0,
                ),
                (
                    "runtime.gravity_moon",
                    "project-settings.gravity-preset.moon",
                    project.settings.runtime.gravity == glam::Vec3::new(0.0, -1.62, 0.0)
                        && project.settings.runtime.character_jump_height == 1.5
                        && project.settings.runtime.character_speed == 4.0
                        && project.settings.runtime.character_max_slope_degrees == 45.0,
                ),
                (
                    "runtime.gravity_arcade",
                    "project-settings.gravity-preset.arcade",
                    project.settings.runtime.gravity == glam::Vec3::new(0.0, -20.0, 0.0)
                        && project.settings.runtime.character_jump_height == 2.5
                        && project.settings.runtime.character_speed == 6.0
                        && project.settings.runtime.character_max_slope_degrees == 50.0,
                ),
            ],
            !project.settings.enable_physics || !project.settings.runtime.advanced_physics,
        ))
        .with_child(runtime_text_row_disabled(
            palette,
            "gravity",
            "runtime.gravity_vector",
            128,
            !project.settings.enable_physics || !project.settings.runtime.advanced_physics,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.character-jump-height",
            "runtime.character_jump_height",
            "project-settings.character-jump-height",
            project.settings.runtime.character_jump_height,
            0.0,
            20.0,
            0.05,
            format!("{:.2}", project.settings.runtime.character_jump_height),
            !project.settings.enable_physics,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.character-speed",
            "runtime.character_speed",
            "project-settings.character-speed",
            project.settings.runtime.character_speed,
            0.0,
            100.0,
            0.1,
            format!("{:.2}", project.settings.runtime.character_speed),
            !project.settings.enable_physics,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.character-max-slope",
            "runtime.character_max_slope",
            "project-settings.character-max-slope",
            project.settings.runtime.character_max_slope_degrees,
            0.0,
            89.0,
            1.0,
            format!(
                "{:.0}",
                project.settings.runtime.character_max_slope_degrees
            ),
            !project.settings.enable_physics,
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.pause-unfocused",
            "app.pause_when_unfocused",
            "project-settings.pause-unfocused",
            project.settings.pause_when_unfocused,
        ))
        .with_child(toggle_row_disabled(
            palette,
            "project-settings.enable-console",
            "app.enable_console_commands",
            "project-settings.enable-console",
            project.settings.enable_console_commands && global_console_commands_enabled,
            !global_console_commands_enabled,
        ))
        .with_child(text_row(
            palette,
            "project-settings.default-scene",
            "app.default_scene_name",
            &project.settings.default_scene_name,
        ))
        .with_child(runtime_text_row(
            palette,
            "startup_session",
            "runtime.startup_session",
            64,
        ))
        .with_child(runtime_text_row(
            palette,
            "input_actions",
            "runtime.input_actions",
            8192,
        ))
        .with_child(runtime_text_row(
            palette,
            "input_axes",
            "runtime.input_axes",
            8192,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.runtime-fixed-hz",
            "runtime.fixed_hz",
            "project-settings.runtime-fixed-hz",
            project.settings.runtime.fixed_hz as f32,
            15.0,
            120.0,
            1.0,
            project.settings.runtime.fixed_hz.to_string(),
            false,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.runtime-max-entities",
            "runtime.max_entities",
            "project-settings.runtime-max-entities",
            project.settings.runtime.max_entities as f32,
            100.0,
            100_000.0,
            100.0,
            project.settings.runtime.max_entities.to_string(),
            false,
        ))
}

pub(super) fn runtime_text_row(
    palette: StudioUiPalette,
    field: &str,
    label: &str,
    max_length: usize,
) -> UiNode {
    runtime_text_row_disabled(
        palette,
        field,
        label,
        max_length,
        field == "progress_folder",
    )
}

pub(super) fn runtime_text_row_disabled(
    palette: StudioUiPalette,
    field: &str,
    label: &str,
    max_length: usize,
    disabled: bool,
) -> UiNode {
    row(
        palette,
        format!("project-settings.runtime-{field}"),
        label.to_owned(),
        UiNode::text_input(
            format!("project-settings.runtime-{field}.control"),
            UiTextInput {
                value_key: format!("project-settings.runtime.{field}"),
                placeholder_key: None,
                max_length,
                multiline: false,
                password: false,
                submit_command: Some(format!("project-settings.commit_text:runtime.{field}")),
            },
        )
        .disabled(disabled)
        .with_layout(UiLayout::fixed(CONTROL_WIDTH, 30.0)),
    )
}
