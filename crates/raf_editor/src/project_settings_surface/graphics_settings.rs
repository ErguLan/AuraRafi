use super::*;

pub(super) fn graphics(palette: StudioUiPalette, project: &Project) -> UiNode {
    section(palette, "project-settings.graphics", "app.graphics_policy")
        .with_child(segment_row(
            palette,
            "project-settings.viewport-resolution",
            "app.viewport_resolution",
            &[
                (
                    "app.graphics_efficiency",
                    "project-settings.viewport-resolution.efficient",
                    project.settings.viewport_resolution == ViewportResolutionMode::Efficient,
                ),
                (
                    "app.graphics_adaptive",
                    "project-settings.viewport-resolution.adaptive",
                    project.settings.viewport_resolution == ViewportResolutionMode::Adaptive,
                ),
                (
                    "app.graphics_full_resolution",
                    "project-settings.viewport-resolution.full",
                    project.settings.viewport_resolution == ViewportResolutionMode::FullResolution,
                ),
            ],
        ))
        .with_child(viewport_resolution_description(palette, project))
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
        .with_child(geometry_detail_description(palette, project))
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
        .with_child(texture_quality_description(palette, project))
        .with_child(toggle_row(
            palette,
            "project-settings.allow-gpu-features",
            "app.allow_gpu_features",
            "project-settings.allow-gpu-features",
            project.settings.allow_gpu_features,
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.scene-packet-reuse",
            "app.scene_packet_reuse",
            "project-settings.scene-packet-reuse",
            project.settings.scene_packet_reuse,
        ))
        .with_child(graphics_help_text(
            palette,
            "project-settings.scene-packet-reuse-description",
            "app.scene_packet_reuse_desc",
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.world-streaming",
            "app.large_scene_culling",
            "project-settings.world-streaming",
            project.settings.world_streaming_enabled,
        ))
        .with_child(graphics_help_text(
            palette,
            "project-settings.large-scene-culling-description",
            "app.large_scene_culling_desc",
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.particles-enabled",
            "app.particle_runtime_enabled",
            "project-settings.particles-enabled",
            project.settings.particle_runtime.enabled,
        ))
        .with_child(segment_row(
            palette,
            "project-settings.particle-quality",
            "app.particle_quality",
            &[
                (
                    "app.particle_quality.potato",
                    "project-settings.particle-quality.potato",
                    project.settings.particle_runtime.quality
                        == raf_core::scene::ParticleQuality::Potato,
                ),
                (
                    "app.particle_quality.low",
                    "project-settings.particle-quality.low",
                    project.settings.particle_runtime.quality
                        == raf_core::scene::ParticleQuality::Low,
                ),
                (
                    "app.particle_quality.medium",
                    "project-settings.particle-quality.medium",
                    project.settings.particle_runtime.quality
                        == raf_core::scene::ParticleQuality::Medium,
                ),
                (
                    "app.particle_quality.high",
                    "project-settings.particle-quality.high",
                    project.settings.particle_runtime.quality
                        == raf_core::scene::ParticleQuality::High,
                ),
                (
                    "app.particle_quality.epic",
                    "project-settings.particle-quality.epic",
                    project.settings.particle_runtime.quality
                        == raf_core::scene::ParticleQuality::Epic,
                ),
            ],
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.particle-max",
            "app.particle_runtime_max",
            "project-settings.particle-max",
            project.settings.particle_runtime.max_particles as f32,
            0.0,
            250_000.0,
            1_000.0,
            if project.settings.particle_runtime.max_particles == 0 {
                "asset budget".to_string()
            } else {
                project.settings.particle_runtime.max_particles.to_string()
            },
            false,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.particle-time-scale",
            "app.particle_runtime_time_scale",
            "project-settings.particle-time-scale",
            project.settings.particle_runtime.time_scale,
            0.0,
            4.0,
            0.05,
            format!("{:.2}x", project.settings.particle_runtime.time_scale),
            false,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.particle-wind-x",
            "app.particle_runtime_wind_x",
            "project-settings.particle-wind-x",
            project.settings.particle_runtime.wind[0],
            -20.0,
            20.0,
            0.1,
            format!("{:.2}", project.settings.particle_runtime.wind[0]),
            false,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.particle-wind-y",
            "app.particle_runtime_wind_y",
            "project-settings.particle-wind-y",
            project.settings.particle_runtime.wind[1],
            -20.0,
            20.0,
            0.1,
            format!("{:.2}", project.settings.particle_runtime.wind[1]),
            false,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.particle-wind-z",
            "app.particle_runtime_wind_z",
            "project-settings.particle-wind-z",
            project.settings.particle_runtime.wind[2],
            -20.0,
            20.0,
            0.1,
            format!("{:.2}", project.settings.particle_runtime.wind[2]),
            false,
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
        ))
}

pub(super) fn geometry_detail_description(palette: StudioUiPalette, project: &Project) -> UiNode {
    let key = match project.settings.geometry_detail {
        GeometryDetailMode::Efficient => "app.geometry_detail_efficiency_desc",
        GeometryDetailMode::Adaptive => "app.geometry_detail_adaptive_desc",
        GeometryDetailMode::Detailed => "app.geometry_detail_detailed_desc",
    };
    graphics_help_text(palette, "project-settings.geometry-detail-description", key)
}

pub(super) fn texture_quality_description(palette: StudioUiPalette, project: &Project) -> UiNode {
    let key = match project.settings.texture_quality {
        TextureQualityMode::Efficient => "app.texture_quality_efficiency_desc",
        TextureQualityMode::Adaptive => "app.texture_quality_adaptive_desc",
        TextureQualityMode::Detailed => "app.texture_quality_detailed_desc",
    };
    graphics_help_text(palette, "project-settings.texture-quality-description", key)
}

pub(super) fn viewport_resolution_description(
    palette: StudioUiPalette,
    project: &Project,
) -> UiNode {
    let key = match project.settings.viewport_resolution {
        ViewportResolutionMode::Efficient => "app.graphics_efficiency_desc",
        ViewportResolutionMode::Adaptive => "app.graphics_adaptive_desc",
        ViewportResolutionMode::FullResolution => "app.graphics_full_resolution_desc",
    };
    graphics_help_text(
        palette,
        "project-settings.viewport-resolution-description",
        key,
    )
}

pub(super) fn graphics_help_text(palette: StudioUiPalette, id: &str, key: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
        .with_layout(UiLayout::fixed(0.0, 44.0).with_width_mode(UiSizeMode::Fill))
}
