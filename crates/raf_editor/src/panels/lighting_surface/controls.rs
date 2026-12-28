use super::*;

pub(super) fn field_header(
    palette: StudioUiPalette,
    path: &str,
    label_key: &str,
    modified: bool,
    disabled: bool,
) -> UiNode {
    let tokens = palette.tokens();
    let mut header = UiNode::new(format!("lighting.field-header.{path}"), UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 4.0,
            ..UiLayout::fixed(0.0, 24.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            label(palette, format!("lighting.label.{path}"), label_key)
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                }),
        );
    if modified {
        header = header.with_child(
            UiNode::new(format!("lighting.reset.{path}"), UiNodeKind::Button)
                .with_class("ui-field-icon")
                .with_layout(UiLayout::fixed(18.0, 18.0))
                .with_icon(
                    UiIcon::new(UiIconId::Refresh)
                        .with_size(raf_ui::UiIconSize::Custom(11))
                        .with_tint(tokens.text_muted),
                )
                .with_tooltip_key("lighting.reset")
                .with_accessibility_label_key("lighting.reset")
                .focusable()
                .disabled(disabled)
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    format!("lighting.reset:{path}"),
                )),
        );
    }
    header
}

pub(super) fn property_field(
    palette: StudioUiPalette,
    env: &EnvironmentSettings,
    ui: &LightingUiState<'_>,
    path: &str,
) -> UiNode {
    let property = raf_core::environment::environment_field(path).expect("Known lighting field");
    let value = env.get_property(path).expect("Core property catalog");
    let needs_improved = env.technology
        == raf_core::environment::LightingTechnology::OptimizedCurrent
        && matches!(
            property.path,
            "exposure"
                | "sun.toon_softness"
                | "filmic"
                | "edge_filter"
                | "planar_reflections"
                | "reflection_height"
                | "ssao"
                | "screen_gi"
                | "volumetric_fog"
                | "auto_exposure"
                | "temporal"
                | "sky_reflections"
                | "thin_glass"
                | "contrast"
                | "saturation"
                | "vibrance"
                | "warmth"
                | "bloom"
                | "lift"
        );
    let disabled = needs_improved
        || !env.temporal && path == "auto_exposure"
        || !env.sky_reflections && path == "thin_glass"
        || !env.filmic
            && matches!(
                path,
                "contrast" | "saturation" | "vibrance" | "warmth" | "bloom" | "lift"
            )
        || env.sky.mode == SkyMode::Solid && path == "sky.cloud_cover"
        || env.sun.control == SunControl::Clock && matches!(path, "sun.azimuth" | "sun.elevation");
    let modified = property_is_modified(env, path);
    let mut field =
        UiNode::new(format!("lighting.field.{path}"), UiNodeKind::Panel).with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 3.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        });
    match property.kind {
        Kind::Bool => {
            field = field.with_child(field_header(
                palette,
                path,
                property.label,
                modified,
                disabled,
            ));
            field = field.with_child(
                UiNode::toggle(
                    format!("lighting.control.{path}"),
                    UiToggle::new(value_key(path), value.as_bool().unwrap()),
                )
                .with_accessibility_label_key(property.label)
                .disabled(disabled)
                .with_layout(UiLayout::fixed(32.0, 26.0)),
            );
        }
        Kind::Choice(choices) => {
            field = field.with_child(field_header(
                palette,
                path,
                property.label,
                modified,
                disabled,
            ));
            let mut group = UiNode::new(format!("lighting.choices.{path}"), UiNodeKind::Panel)
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    gap: 4.0,
                    ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill)
                });
            for choice in choices {
                group = group.with_child(
                    button(
                        palette,
                        format!("lighting.choice.{path}.{choice}"),
                        &format!("lighting.choice_{choice}"),
                        format!("lighting.choose:{path}:{choice}"),
                        value.as_str() == Some(choice),
                    )
                    .with_layout(UiLayout {
                        grow: 1.0,
                        min_size: [48.0, 28.0],
                        width_mode: UiSizeMode::Fill,
                        ..UiLayout::fixed(0.0, 28.0)
                    })
                    .with_text_overflow(UiTextOverflow::Ellipsis)
                    .disabled(disabled),
                );
            }
            field = field.with_child(group);
        }
        Kind::Number { .. } if path == "shadows.resolution" => {
            field = field.with_child(field_header(
                palette,
                path,
                property.label,
                modified,
                disabled,
            ));
            let mut group = UiNode::new(format!("lighting.choices.{path}"), UiNodeKind::Panel)
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    gap: 4.0,
                    ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                });
            for resolution in [256, 512, 1024] {
                group = group.with_child(
                    button(
                        palette,
                        format!("lighting.resolution.{resolution}"),
                        &format!("lighting.choice_{resolution}"),
                        format!("lighting.choose:{path}:{resolution}"),
                        value.as_f64() == Some(resolution as f64),
                    )
                    .with_text_value(resolution.to_string())
                    .with_text_overflow(UiTextOverflow::Ellipsis)
                    .with_layout(UiLayout {
                        grow: 1.0,
                        min_size: [40.0, 28.0],
                        width_mode: UiSizeMode::Fill,
                        ..UiLayout::fixed(0.0, 28.0)
                    })
                    .disabled(disabled),
                );
            }
            field = field.with_child(group);
        }
        Kind::Number {
            min,
            max,
            display_scale,
            step,
        } => {
            let stored_step = (step / display_scale.max(f32::EPSILON)).max(1e-6);
            let spec = UiNumberFieldSpec::new(
                format!("lighting.field.{path}"),
                property.label,
                path,
                value_key(path),
                value.as_f64().unwrap_or(min as f64) as f32,
                min,
                max,
                stored_step,
            )
            .with_modified(modified)
            .with_disabled(disabled)
            .with_hint_key(unit_hint_key(path))
            .with_copy_text(display_value(env, path));
            field = field.with_child(number_field(palette, &spec));
        }
        Kind::Color => {
            let color = value_rgb(&value);
            let spec = UiColorFieldSpec::new(
                format!("lighting.field.{path}"),
                property.label,
                path,
                color,
            )
            .with_open(ui.open_color == Some(path))
            .with_modified(modified)
            .with_recent(ui.recent_colors.to_vec())
            .with_eyedropper_active(ui.eyedropper == Some(path));
            field = field.with_child(color_field(palette, &spec));
        }
    }
    if disabled {
        field = field.with_child(label(
            palette,
            format!("lighting.driver.{path}"),
            if needs_improved {
                "lighting.requires_improved"
            } else if path == "auto_exposure" {
                "lighting.requires_temporal"
            } else if path == "thin_glass" {
                "lighting.requires_reflections"
            } else if path == "sky.cloud_cover" {
                "lighting.requires_gradient"
            } else if !path.starts_with("sun.") {
                "lighting.requires_filmic"
            } else {
                "lighting.clock_controls_angles"
            },
        ));
    }
    field = field.with_child(
        UiNode::new(format!("lighting.divider.{path}"), UiNodeKind::Panel)
            .with_style(UiStyle {
                fill: palette.tokens().border,
                opacity: 0.35,
                ..UiStyle::transparent()
            })
            .with_layout(UiLayout::fixed(0.0, 1.0).with_width_mode(UiSizeMode::Fill)),
    );
    field
}

pub(super) fn property_is_modified(env: &EnvironmentSettings, path: &str) -> bool {
    let Ok(current) = env.get_property(path) else {
        return false;
    };
    let defaults = EnvironmentSettings::default();
    let Ok(default) = defaults.get_property(path) else {
        return false;
    };
    current != default
}

pub(super) fn value_rgb(value: &serde_json::Value) -> [u8; 3] {
    let array = value.as_array().expect("Color property is an array");
    [
        array[0].as_u64().unwrap_or(255) as u8,
        array[1].as_u64().unwrap_or(255) as u8,
        array[2].as_u64().unwrap_or(255) as u8,
    ]
}

pub(super) fn unit_hint_key(path: &str) -> &'static str {
    if path.contains("azimuth")
        || path.contains("elevation")
        || path.contains("radius")
        || path.contains("offset")
        || path.contains("moon_tilt")
        || path.contains("moon_size")
    {
        "lighting.unit_degrees"
    } else if path == "clock.time_seconds" || path.ends_with(".at_hour") {
        "lighting.unit_hours"
    } else if path == "clock.day_duration" {
        "lighting.unit_seconds"
    } else if path == "sun.toon_steps" {
        "lighting.unit_steps"
    } else if matches!(path, "shadows.distance" | "shadows.bias") {
        "lighting.unit_world"
    } else {
        "lighting.unit_factor"
    }
}

pub(super) fn step_decimals(step: f32) -> usize {
    if !step.is_finite() || step <= 0.0 {
        return 2;
    }
    (-step.log10()).ceil().clamp(0.0, 4.0) as usize
}
