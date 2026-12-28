use super::*;

/// World workspace inspector panel for project-backed world systems. The
/// controls keep their Project Settings identifiers so every change goes
/// through the existing validated project mutation path.
pub fn build_world_system_panel(
    palette: StudioUiPalette,
    system: WorldSystem,
    project: &Project,
    scene: &raf_core::scene::SceneGraph,
    language: Language,
) -> UiSurface {
    let tokens = palette.tokens();
    let mut root = UiNode::new(
        format!("world-system.{}.root", system.slug()),
        UiNodeKind::Root,
    )
    .with_class("project-settings-root")
    .with_layout(UiLayout {
        flow: UiFlow::Column,
        overflow: UiOverflow::Clip,
        ..UiLayout::fill(UiFlow::Column)
    })
    .with_style(palette.panel_style());
    let mut scroll = UiNode::scroll_view(
        format!("world-system.{}.scroll", system.slug()),
        UiScrollAxis::Vertical,
    )
    .with_layout(UiLayout {
        flow: UiFlow::Column,
        align_items: UiAlign::Stretch,
        gap: 12.0,
        padding: UiSpacing::same(12.0),
        overflow: UiOverflow::ScrollY,
        grow: 1.0,
        ..UiLayout::default()
    });
    match system {
        WorldSystem::Audio => {
            let sources = scene
                .iter()
                .filter(|(_, node)| !node.audio_source.clip.trim().is_empty())
                .count();
            scroll = scroll.with_child(
                section(palette, "world-system.audio.section", "world.audio")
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
                    .with_child(info_row(
                        palette,
                        "world.audio_scene_sources",
                        sources.to_string(),
                    )),
            );
        }
        WorldSystem::PostFx => {
            scroll = scroll.with_child(
                section(palette, "world-system.postfx.section", "world.post_fx")
                    .with_child(toggle_row(
                        palette,
                        "project-settings.allow-gpu-features",
                        "app.allow_gpu_features",
                        "project-settings.allow-gpu-features",
                        project.settings.allow_gpu_features,
                    ))
                    .with_child(segment_row(
                        palette,
                        "project-settings.viewport-resolution",
                        "app.viewport_resolution",
                        &[
                            (
                                "app.graphics_efficiency",
                                "project-settings.viewport-resolution.efficient",
                                project.settings.viewport_resolution
                                    == ViewportResolutionMode::Efficient,
                            ),
                            (
                                "app.graphics_adaptive",
                                "project-settings.viewport-resolution.adaptive",
                                project.settings.viewport_resolution
                                    == ViewportResolutionMode::Adaptive,
                            ),
                            (
                                "app.graphics_full_resolution",
                                "project-settings.viewport-resolution.full",
                                project.settings.viewport_resolution
                                    == ViewportResolutionMode::FullResolution,
                            ),
                        ],
                    ))
                    .with_child(segment_row(
                        palette,
                        "project-settings.geometry-detail",
                        "app.geometry_detail",
                        &[
                            (
                                "app.graphics_efficiency",
                                "project-settings.geometry-detail.efficient",
                                project.settings.geometry_detail == GeometryDetailMode::Efficient,
                            ),
                            (
                                "app.graphics_adaptive",
                                "project-settings.geometry-detail.adaptive",
                                project.settings.geometry_detail == GeometryDetailMode::Adaptive,
                            ),
                            (
                                "app.graphics_detailed",
                                "project-settings.geometry-detail.detailed",
                                project.settings.geometry_detail == GeometryDetailMode::Detailed,
                            ),
                        ],
                    ))
                    .with_child(segment_row(
                        palette,
                        "project-settings.texture-quality",
                        "app.texture_quality",
                        &[
                            (
                                "app.graphics_efficiency",
                                "project-settings.texture-quality.efficient",
                                project.settings.texture_quality == TextureQualityMode::Efficient,
                            ),
                            (
                                "app.graphics_adaptive",
                                "project-settings.texture-quality.adaptive",
                                project.settings.texture_quality == TextureQualityMode::Adaptive,
                            ),
                            (
                                "app.graphics_detailed",
                                "project-settings.texture-quality.detailed",
                                project.settings.texture_quality == TextureQualityMode::Detailed,
                            ),
                        ],
                    ))
                    .with_child(toggle_row(
                        palette,
                        "project-settings.scene-packet-reuse",
                        "app.scene_packet_reuse",
                        "project-settings.scene-packet-reuse",
                        project.settings.scene_packet_reuse,
                    )),
            );
        }
        WorldSystem::Physics => {
            scroll = scroll.with_child(
                section(palette, "world-system.physics.section", "world.physics")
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
                    .with_child(info_row(
                        palette,
                        "runtime.gravity_vector",
                        format!(
                            "[{:.2}, {:.2}, {:.2}]",
                            project.settings.runtime.gravity.x,
                            project.settings.runtime.gravity.y,
                            project.settings.runtime.gravity.z
                        ),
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
                    )),
            );
        }
        WorldSystem::Streaming => {
            scroll = scroll.with_child(
                section(palette, "world-system.streaming.section", "world.streaming")
                    .with_child(toggle_row(
                        palette,
                        "project-settings.world-streaming",
                        "app.large_scene_culling",
                        "project-settings.world-streaming",
                        project.settings.world_streaming_enabled,
                    ))
                    .with_child(info_row(
                        palette,
                        "app.large_scene_culling",
                        if project.settings.world_streaming_enabled {
                            raf_core::i18n::t("world.enabled", language)
                        } else {
                            raf_core::i18n::t("world.disabled", language)
                        },
                    ))
                    .with_child(range_row_disabled(
                        palette,
                        "project-settings.stream-region-size",
                        "app.world_stream_region_size",
                        "project-settings.stream-region-size",
                        project.settings.world_stream_region_size,
                        32.0,
                        512.0,
                        16.0,
                        format!("{:.0} m", project.settings.world_stream_region_size),
                        !project.settings.world_streaming_enabled,
                    ))
                    .with_child(range_row_disabled(
                        palette,
                        "project-settings.stream-radius",
                        "app.world_stream_radius",
                        "project-settings.stream-radius",
                        project.settings.world_stream_load_radius as f32,
                        1.0,
                        8.0,
                        1.0,
                        project.settings.world_stream_load_radius.to_string(),
                        !project.settings.world_streaming_enabled,
                    )),
            );
        }
        _ => {}
    }
    if scroll.children.is_empty() {
        scroll = scroll.with_child(
            UiNode::new(
                format!("world-system.{}.empty", system.slug()),
                UiNodeKind::Label,
            )
            .with_text_key(system.description_key())
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(0.0, 42.0).with_width_mode(UiSizeMode::Fill)),
        );
    }
    root = root.with_child(scroll);
    let mut surface = UiSurface::new(
        format!("editor.world.system.{}", system.slug()),
        palette,
        root,
    );
    surface.style_sheet = project_settings_style_sheet(palette);
    surface
}
