use super::sky_view::sky_preview;
use super::*;

pub fn inspector(
    palette: StudioUiPalette,
    env: &EnvironmentSettings,
    section: &str,
    neutral_preview: bool,
    error: bool,
) -> UiSurface {
    let bake = crate::panels::lighting_bake_section::LightingBakePanelHost::default();
    inspector_with_state(
        palette,
        env,
        section,
        neutral_preview,
        error,
        &LightingUiState::default(),
        &bake,
        Language::English,
    )
}

pub fn inspector_with_state(
    palette: StudioUiPalette,
    env: &EnvironmentSettings,
    section: &str,
    neutral_preview: bool,
    error: bool,
    ui: &LightingUiState<'_>,
    bake: &crate::panels::lighting_bake_section::LightingBakePanelHost,
    language: Language,
) -> UiSurface {
    let mut root = UiNode::new("lighting.inspector.content", UiNodeKind::Panel)
        .with_style(palette.panel_style())
        .with_layout(UiLayout {
            padding: UiSpacing {
                right: 24.0,
                ..UiSpacing::same(12.0)
            },
            gap: 10.0,
            ..UiLayout::column()
                .with_width_mode(UiSizeMode::Fill)
                .with_height_mode(UiSizeMode::FitContent)
        })
        .with_child(
            label(
                palette,
                "lighting.title",
                &format!("lighting.section_{section}"),
            )
            .with_icon(UiIcon::new(section_icon(section)).with_tint(palette.tokens().accent))
            .with_text_style(UiTextStyle::panel_title(palette.tokens().text))
            .with_layout(UiLayout {
                padding: UiSpacing::xy(0.0, 6.0),
                ..UiLayout::fixed(0.0, 32.0).with_width_mode(UiSizeMode::Fill)
            }),
        )
        .with_child(label(palette, "lighting.scope", "lighting.world_note"))
        .with_child(
            UiNode::toggle(
                "lighting.preview",
                UiToggle::new("lighting.preview_neutral", neutral_preview),
            )
            .with_text_key("lighting.preview_neutral")
            .with_text_style(UiTextStyle::body(palette.tokens().text))
            .with_layout(UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)),
        );
    if error {
        root = root.with_child(
            label(palette, "lighting.error", "lighting.invalid_value")
                .with_text_style(UiTextStyle::body(palette.tokens().danger)),
        );
    }
    if section == "technologies" {
        root = root.with_child(label(
            palette,
            "lighting.technology-note",
            "lighting.description_technology",
        ));
    }
    if section == "wind" {
        root = root.with_child(label(
            palette,
            "lighting.wind.hint",
            "lighting.wind_physics_hint",
        ));
    }
    if section == "shadows" || section == "performance" {
        root = root.with_child(label(
            palette,
            "lighting.status",
            if section == "shadows" {
                "lighting.shadows_note"
            } else {
                "lighting.performance_note"
            },
        ));
    }
    if section == "sky" {
        root = root.with_child(sky_preview(palette, env, ui));
        root = root.with_child(cycle_block(palette, env, ui));
    }
    if section == "sun" && env.sun.control == SunControl::Manual {
        root = root.with_child(sun_dial(palette, env));
    }
    if ui.eyedropper.is_some() {
        let mut hint = UiNode::new("lighting.eyedropper.hint", UiNodeKind::Toolbar)
            .with_class("lighting-eyedropper-hint")
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                gap: 8.0,
                padding: UiSpacing::xy(8.0, 4.0),
                ..UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)
            })
            .with_child(
                UiNode::new("lighting.eyedropper.hint.icon", UiNodeKind::Label)
                    .with_icon(
                        UiIcon::new(UiIconId::Eye)
                            .with_size(raf_ui::UiIconSize::Small)
                            .with_tint(palette.tokens().accent_hot),
                    )
                    .with_layout(UiLayout::fixed(18.0, 18.0)),
            )
            .with_child(
                UiNode::new("lighting.eyedropper.hint.label", UiNodeKind::Label)
                    .with_text_key("lighting.eyedropper_pick")
                    .with_text_style(UiTextStyle::body(palette.tokens().text))
                    .with_text_overflow(UiTextOverflow::Ellipsis)
                    .with_layout(UiLayout {
                        grow: 1.0,
                        ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                    }),
            );
        hint = hint.with_child(
            UiNode::new("lighting.eyedropper.cancel", UiNodeKind::Button)
                .with_class("lighting-action")
                .with_text_key("app.cancel")
                .with_text_style(UiTextStyle::button(palette.tokens().text))
                .with_layout(UiLayout::fixed(64.0, 22.0))
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "lighting.eyedropper.cancel",
                )),
        );
        root = root.with_child(hint);
    }
    if section == "sun" && env.sun.control == SunControl::Clock {
        root = root.with_child(clock_position_row(palette, "lighting.live.sun", env));
    }
    if section == "time" {
        let hours = env.clock.time_seconds / 3600.0;
        let clock_time = format!(
            "{:02}:{:02}",
            hours as u32 as i64 % 24,
            (hours.fract() * 60.0).round() as u32 % 60
        );
        root = root
            .with_child(readout_row(
                palette,
                "lighting.live.clock",
                "lighting.clock_readout",
                ReadoutValue::Text(clock_time),
            ))
            .with_child(clock_position_row(palette, "lighting.live.time.sun", env));
    }
    if section == "performance" {
        root = root.with_child(performance_summary(palette, env));
    }
    if section == "bake" {
        root = root.with_child(
            crate::panels::lighting_bake_section::build_lighting_bake_section(
                palette, bake, 320.0, language,
            ),
        );
    }
    if section == "technologies" {
        root = root.with_child(button(palette, "studio.open", "studio.title", "studio.open", false)
            .with_layout(UiLayout::fixed(0.,34.).with_width_mode(UiSizeMode::Fill)))
            .with_child(label(palette, "lighting.looks.title", "lighting.looks"));
        for (index, pair) in raf_core::environment::environment_presets()
            .chunks(2)
            .enumerate()
        {
            let mut row = UiNode::new(format!("lighting.looks.{index}"), UiNodeKind::Panel)
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    gap: 6.0,
                    ..UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)
                });
            for look in pair {
                let active = look.patch.iter().all(|(path, _)| {
                    env.get_property(path).ok() == look.settings.get_property(path).ok()
                });
                row = row.with_child(
                    button(
                        palette,
                        format!("lighting.look.{}", look.id),
                        &look.name_key,
                        format!("lighting.look:{}", look.id),
                        active,
                    )
                    .with_layout(UiLayout {
                        grow: 1.0,
                        width_mode: UiSizeMode::Fill,
                        ..UiLayout::fixed(0.0, 30.0)
                    })
                    .with_tooltip_key(look.description_key.clone())
                    .with_text_overflow(UiTextOverflow::Ellipsis),
                );
            }
            root = root.with_child(row);
        }
    }
    for property in ENVIRONMENT_PROPERTIES.iter().filter(|p| match section {
        "sun" => p.path.starts_with("sun.") || p.path.starts_with("cycle.moon_"),
        "sky" => {
            p.path.starts_with("sky.")
                && !(env.cycle.enabled
                    && matches!(
                        p.path,
                        "sky.top_color"
                            | "sky.horizon_color"
                            | "sky.ground_color"
                            | "sky.haze"
                            | "sky.stars_density"
                            | "sky.stars_intensity"
                    ))
                && !(env.sky.mode == SkyMode::Solid
                    && matches!(p.path, "sky.horizon_color" | "sky.ground_color"))
        }
        "shadows" => p.path.starts_with("shadows.") || p.path == "near_cascade",
        "time" => p.path.starts_with("clock.") || p.path == "sun.control",
        "wind" => p.path.starts_with("wind."),
        "technologies" => matches!(
            p.path,
            "technology"
                | "planar_reflections"
                | "reflection_height"
                | "ssao"
                | "screen_gi"
                | "volumetric_fog"
                | "auto_exposure"
                | "temporal"
                | "edge_filter"
                | "sky_reflections"
                | "thin_glass"
                | "filmic"
                | "contrast"
                | "saturation"
                | "vibrance"
                | "warmth"
                | "bloom"
                | "lift"
        ),
        "overview" => matches!(
            p.path,
            "mode" | "ambient_color" | "ambient_intensity" | "exposure"
        ),
        _ => false,
    }) {
        let path = property.path;
        if path == "cycle.moon_enabled" {
            root = root.with_child(label(
                palette,
                "lighting.sun.moon.title",
                "lighting.moon_title",
            ));
        }
        root = root.with_child(property_field(palette, env, ui, path));
    }

    let mut surface = UiSurface::new(
        "editor.lighting.inspector",
        palette,
        UiNode::scroll_view("lighting.inspector", UiScrollAxis::Vertical)
            .with_style(palette.panel_style())
            .with_layout(UiLayout::fill(UiFlow::Column))
            .with_child(root),
    );
    surface.style_sheet = instrument_styles(palette);
    surface
}
