use super::*;

/// The angles the world clock is actually driving right now. Clock mode
/// disables the manual angle inputs, so without this readout the panel gives
/// no clue where the Sun is.
pub(super) fn clock_position_row(
    palette: StudioUiPalette,
    id: impl Into<String>,
    env: &EnvironmentSettings,
) -> UiNode {
    let direction = env.sun_direction();
    let elevation = direction.y.clamp(-1.0, 1.0).asin().to_degrees();
    let azimuth = direction.x.atan2(direction.z).to_degrees();
    readout_row(
        palette,
        id,
        "lighting.sun_readout",
        ReadoutValue::Text(format!("{} / {}", degrees(elevation), degrees(azimuth))),
    )
}
/// Sky phase controls use the same indexed patch paths as commands.
pub(super) fn cycle_block(
    palette: StudioUiPalette,
    env: &EnvironmentSettings,
    ui: &LightingUiState<'_>,
) -> UiNode {
    let tokens = palette.tokens();
    let mut block = UiNode::new("lighting.cycle", UiNodeKind::Panel).with_layout(UiLayout {
        flow: UiFlow::Column,
        gap: 6.0,
        ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
    });
    block = block.with_child(
        UiNode::toggle(
            "lighting.control.cycle.enabled",
            UiToggle::new(value_key("cycle.enabled"), env.cycle.enabled),
        )
        .with_text_key("lighting.cycle_enabled")
        .with_text_style(UiTextStyle::body(tokens.text))
        .with_layout(UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)),
    );
    if !env.cycle.enabled {
        return block;
    }
    block = block.with_child(label(
        palette,
        "lighting.cycle.phases.title",
        "lighting.cycle_phases",
    ));
    let selected = selected_phase(env, ui);
    for (index, phase) in env.cycle.phases.iter().enumerate() {
        let mut row = UiNode::new(format!("lighting.cycle.phase.{index}"), UiNodeKind::Panel)
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                gap: 4.0,
                ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill)
            });
        let mut select = button(
            palette,
            format!("lighting.cycle.phase.{index}.select"),
            &phase.name_key,
            format!("lighting.cycle.phase_select:{index}"),
            index == selected,
        );
        select.text_key = None;
        select = select.with_child(
            UiNode::new(
                format!("lighting.cycle.phase.{index}.select.name"),
                UiNodeKind::Label,
            )
            .with_text_key(phase.name_key.clone())
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_text_style(UiTextStyle::button(tokens.text))
            .with_layout(UiLayout {
                grow: 1.0,
                ..UiLayout::fit_content()
            }),
        );
        let hour = phase.at_hour.clamp(0.0, 24.0);
        select = select.with_child(
            UiNode::new(
                format!("lighting.cycle.phase.{index}.select.hour"),
                UiNodeKind::Label,
            )
            .with_text_value(format!(
                "{:02}:{:02}",
                hour as u32 % 24,
                (hour.fract() * 60.0).round() as u32 % 60
            ))
            .with_text_style(UiTextStyle::body(tokens.text_muted)),
        );
        row = row.with_child(select);
        row = row.with_child(
            button(
                palette,
                format!("lighting.cycle.phase.{index}.duplicate"),
                "lighting.cycle_phase_duplicate",
                format!("lighting.cycle.phase_duplicate:{index}"),
                false,
            )
            .disabled(env.cycle.phases.len() >= 16)
            .with_layout(UiLayout::fixed(76.0, 28.0))
            .with_text_overflow(UiTextOverflow::Ellipsis),
        );
        row = row.with_child(
            button(
                palette,
                format!("lighting.cycle.phase.{index}.remove"),
                "lighting.cycle_phase_remove",
                format!("lighting.cycle.phase_remove:{index}"),
                false,
            )
            .with_layout(UiLayout::fixed(70.0, 28.0))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .disabled(env.cycle.phases.len() <= 1),
        );
        block = block.with_child(row);
    }
    block = block.with_child(
        button(
            palette,
            "lighting.cycle.phase.add",
            "lighting.cycle_phase_add",
            "lighting.cycle.phase_add",
            false,
        )
        .disabled(env.cycle.phases.len() >= 16),
    );
    if selected < env.cycle.phases.len() {
        for def in raf_core::environment::PHASE_FIELDS {
            let path = format!("cycle.phases.{selected}.{}", def.field);
            block = block.with_child(property_field(palette, env, ui, &path));
        }
    }
    block
}
pub(super) fn performance_summary(palette: StudioUiPalette, env: &EnvironmentSettings) -> UiNode {
    let mut rows = UiNode::new("lighting.summary", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 2.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new("lighting.summary.technology", UiNodeKind::Panel)
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    align_items: UiAlign::Center,
                    gap: 8.0,
                    ..UiLayout::fixed(0.0, 20.0).with_width_mode(UiSizeMode::Fill)
                })
                .with_child(
                    UiNode::new("lighting.summary.technology.label", UiNodeKind::Label)
                        .with_text_key("lighting.technology")
                        .with_text_style(UiTextStyle {
                            size_px: 10.0,
                            line_height_px: 13.0,
                            ..UiTextStyle::body(palette.tokens().text_muted)
                        })
                        .with_layout(UiLayout {
                            grow: 1.0,
                            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                        }),
                )
                .with_child(
                    UiNode::new("lighting.summary.technology.value", UiNodeKind::Label)
                        .with_text_key(match env.technology {
                            LightingTechnology::OptimizedCurrent => "lighting.summary_current",
                            LightingTechnology::OptimizedImproved => "lighting.summary_improved",
                        })
                        .with_text_overflow(UiTextOverflow::Clip)
                        .with_style(UiStyle {
                            fill: palette.tokens().surface_alt,
                            radius: 4.0,
                            ..UiStyle::transparent()
                        })
                        .with_text_style(UiTextStyle {
                            size_px: 10.0,
                            line_height_px: 13.0,
                            ..UiTextStyle::body(palette.tokens().text)
                        }),
                ),
        );
    let push_row = |rows: UiNode, id: &str, key: &'static str, value: ReadoutValue| -> UiNode {
        rows.with_child(readout_row(
            palette,
            format!("lighting.summary.{id}"),
            key,
            value,
        ))
    };
    rows = push_row(
        rows,
        "exposure",
        "lighting.exposure",
        ReadoutValue::Text(format!("{:.2}", env.exposure)),
    );
    rows = push_row(
        rows,
        "toon",
        "lighting.toon_enabled",
        ReadoutValue::Text(if env.sun.toon_enabled {
            format!("{:.0}", env.sun.toon_steps.ceil())
        } else {
            "-".to_string()
        }),
    );
    rows = push_row(
        rows,
        "mode",
        "lighting.mode",
        ReadoutValue::Choice(match env.mode {
            EnvironmentMode::Neutral => "lighting.summary_legacy",
            EnvironmentMode::Scene => "lighting.summary_scene",
        }),
    );
    rows = push_row(
        rows,
        "shadows",
        "lighting.shadow_enabled",
        ReadoutValue::Text(if env.shadows.enabled {
            format!("{:.0}", env.shadows.resolution)
        } else {
            "-".to_string()
        }),
    );
    rows = push_row(
        rows,
        "filter",
        "lighting.shadow_filter",
        ReadoutValue::Text(match (env.shadows.enabled, env.shadows.soft_filter) {
            (true, true) => "4".to_string(),
            (true, false) => "1".to_string(),
            (false, _) => "-".to_string(),
        }),
    );
    rows = push_row(
        rows,
        "sky",
        "lighting.sky_mode",
        ReadoutValue::Choice(match env.sky.mode {
            SkyMode::Solid => "lighting.summary_solid",
            SkyMode::Gradient => "lighting.summary_gradient",
        }),
    );
    rows = push_row(
        rows,
        "stars",
        "lighting.stars_enabled",
        ReadoutValue::Text(if env.sky.stars_enabled {
            format!("{:.2}", env.sky.stars_density)
        } else {
            "-".to_string()
        }),
    );
    rows
}
