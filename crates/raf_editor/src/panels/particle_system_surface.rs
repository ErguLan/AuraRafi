//! Particle system asset editor presentation.
//!
//! The surface is declarative: it renders a ParticleSystemAsset document plus
//! transient UI state into retained nodes and emits semantic value keys and
//! commands. The host (particle_system_host) owns seeding, parsing, file IO
//! and confirmation state, mirroring the lighting workbench pattern.

use raf_particles::{EmissionShape, ParticleSystemAsset};
use raf_render::api_graphic_basic::ui_surface::{StudioUiPalette, UiSurface};
use raf_ui::{
    color_field, color_field_rules, color_popover, number_field, number_field_rules, UiAlign,
    UiColorFieldSpec, UiCompactMode, UiEventBinding, UiEventKind, UiFlow, UiImage, UiImageFit,
    UiImageSource, UiLayout, UiLinearGradient, UiNode, UiNodeKind, UiNumberFieldSpec, UiScrollAxis,
    UiSizeMode, UiSpacing, UiStyleSheet, UiTextInput, UiTextOverflow, UiTextStyle, UiToggle,
    UiVisual,
};

/// Transient editor state that does not belong in the asset document.
#[derive(Debug, Clone, Default)]
pub struct ParticleEditorUiState {
    pub selected_emitter: usize,
    pub open_color: Option<String>,
    pub warnings: Vec<String>,
}

fn label(palette: StudioUiPalette, id: impl Into<String>, key: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(UiTextStyle::body(palette.tokens().text))
        .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill))
}

fn value_label(
    palette: StudioUiPalette,
    id: impl Into<String>,
    value: impl Into<String>,
) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_value(value)
        .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill))
}

fn action_button(
    palette: StudioUiPalette,
    id: impl Into<String>,
    key: &str,
    command: impl Into<String>,
    active: bool,
) -> UiNode {
    UiNode::new(id, UiNodeKind::Button)
        .with_class("particle-editor-action")
        .with_class(if active {
            "particle-editor-choice-active"
        } else {
            "particle-editor-choice"
        })
        .with_text_key(key)
        .with_text_style(UiTextStyle::button(palette.tokens().text))
        .with_tooltip_key(key)
        .with_accessibility_label_key(key)
        .with_accessibility_selected(active)
        .with_layout(UiLayout {
            min_size: [0.0, 26.0],
            ..UiLayout::fixed(0.0, 26.0)
        })
        .focusable()
        .with_event(UiEventBinding::command(UiEventKind::Click, command))
}

fn value_button(
    palette: StudioUiPalette,
    id: impl Into<String>,
    value: impl Into<String>,
    command: impl Into<String>,
    active: bool,
) -> UiNode {
    UiNode::new(id, UiNodeKind::Button)
        .with_class("particle-editor-action")
        .with_class(if active {
            "particle-editor-choice-active"
        } else {
            "particle-editor-choice"
        })
        .with_text_value(value)
        .with_text_style(UiTextStyle::button(palette.tokens().text))
        .with_layout(UiLayout {
            min_size: [0.0, 26.0],
            ..UiLayout::fixed(0.0, 26.0)
        })
        .focusable()
        .with_event(UiEventBinding::command(UiEventKind::Click, command))
}

fn text_row(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: &str,
    path: &str,
    value: &str,
) -> UiNode {
    let value_key = format!("particle_editor.value.{path}");
    UiNode::new(id, UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(label(
            palette,
            format!("particle_editor.label.{path}"),
            label_key,
        ))
        .with_child(
            UiNode::text_input(
                &value_key,
                UiTextInput {
                    value_key: value_key.clone(),
                    placeholder_key: None,
                    max_length: 256,
                    multiline: false,
                    password: false,
                    submit_command: Some(format!("particle_editor.commit:{path}")),
                },
            )
            .with_class("inspector-input")
            .with_text_value(value.to_string())
            .with_layout(UiLayout::fixed(0.0, 26.0).with_width_mode(UiSizeMode::Fill))
            .focusable(),
        )
}

fn toggle_row(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: &str,
    path: &str,
    value: bool,
) -> UiNode {
    let _ = palette;
    UiNode::toggle(
        id,
        UiToggle::new(format!("particle_editor.value.{path}"), value),
    )
    .with_text_key(label_key)
    .with_text_style(UiTextStyle::body(palette.tokens().text))
    .with_layout(UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill))
}

fn number(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: &str,
    path: &str,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
) -> UiNode {
    let mut spec = UiNumberFieldSpec::new(
        id,
        label_key,
        path,
        format!("particle_editor.value.{path}"),
        value,
        min,
        max,
        step,
    );
    spec.command_prefix = "particle_editor".to_string();
    number_field(palette, &spec)
}

fn section(palette: StudioUiPalette, id: &str, title_key: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            padding: UiSpacing::same(6.0),
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new(format!("{id}.title"), UiNodeKind::Label)
                .with_text_key(title_key)
                .with_text_style(UiTextStyle::panel_title(palette.tokens().text))
                .with_layout(UiLayout::fixed(0.0, 22.0).with_width_mode(UiSizeMode::Fill)),
        )
}

fn shape_slug(shape: &EmissionShape) -> &'static str {
    match shape {
        EmissionShape::Point => "point",
        EmissionShape::Sphere { .. } => "sphere",
        EmissionShape::Box { .. } => "box",
        EmissionShape::Cone { .. } => "cone",
        EmissionShape::Disc { .. } => "disc",
    }
}

pub fn editor_surface(
    palette: StudioUiPalette,
    asset: &ParticleSystemAsset,
    asset_path: &str,
    ui: &ParticleEditorUiState,
    texture_options: &[String],
) -> UiSurface {
    let mut root = UiNode::new("particle_editor.content", UiNodeKind::Panel)
        .with_style(palette.panel_style())
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 8.0,
            padding: UiSpacing::same(10.0),
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new("particle_editor.title", UiNodeKind::Label)
                .with_text_key("particle_editor.title")
                .with_text_style(UiTextStyle::panel_title(palette.tokens().text))
                .with_layout(UiLayout::fixed(0.0, 24.0).with_width_mode(UiSizeMode::Fill)),
        )
        .with_child(value_label(
            palette,
            "particle_editor.path",
            asset_path.to_string(),
        ))
        .with_child(text_row(
            palette,
            "particle_editor.name-row",
            "particle_editor.asset_name",
            "name",
            &asset.name,
        ));

    let budget = section(palette, "particle_editor.budget", "particle_editor.budget")
        .with_child(number(
            palette,
            "particle_editor.budget.max_particles",
            "particle_editor.max_particles",
            "budget.max_particles",
            asset.budget.max_particles as f32,
            0.0,
            1_000_000.0,
            50.0,
        ))
        .with_child(number(
            palette,
            "particle_editor.budget.max_sprites",
            "particle_editor.max_sprites",
            "budget.max_sprites",
            asset.budget.max_sprites as f32,
            0.0,
            1_000_000.0,
            50.0,
        ));
    root = root.with_child(budget);

    let mut emitters_header = UiNode::new("particle_editor.emitters-header", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(label(
            palette,
            "particle_editor.emitters-label",
            "particle_editor.emitters",
        ))
        .with_child(action_button(
            palette,
            "particle_editor.emitter.add",
            "particle_editor.add_emitter",
            "particle_editor.emitter.add",
            false,
        ));
    let _ = &mut emitters_header;
    root = root.with_child(emitters_header);

    if asset.emitters.is_empty() {
        root = root.with_child(label(
            palette,
            "particle_editor.no-emitters",
            "particle_editor.no_emitters",
        ));
    } else {
        let mut selector = UiNode::new("particle_editor.emitter-selector", UiNodeKind::Toolbar)
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                compact: UiCompactMode::Wrap,
                gap: 4.0,
                ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
            });
        for (index, emitter) in asset.emitters.iter().enumerate() {
            selector = selector.with_child(value_button(
                palette,
                format!("particle_editor.emitter.select.{index}"),
                emitter.name.clone(),
                format!("particle_editor.emitter.select:{index}"),
                ui.selected_emitter == index,
            ));
        }
        root = root.with_child(selector);
        let selected = ui.selected_emitter.min(asset.emitters.len() - 1);
        root = root.with_child(emitter_section(
            palette,
            asset,
            selected,
            ui,
            texture_options,
        ));
    }

    if !ui.warnings.is_empty() {
        let mut warnings = section(
            palette,
            "particle_editor.warnings",
            "particle_editor.warnings",
        );
        for (index, warning) in ui.warnings.iter().enumerate().take(16) {
            warnings = warnings.with_child(value_label(
                palette,
                format!("particle_editor.warning.{index}"),
                warning.clone(),
            ));
        }
        root = root.with_child(warnings);
    }

    root = root
        .with_child(label(
            palette,
            "particle_editor.save-hint",
            "particle_editor.save_hint",
        ))
        .with_child(action_button(
            palette,
            "particle_editor.save",
            "particle_editor.save",
            "particle_editor.save",
            false,
        ));

    let mut surface = UiSurface::new(
        "editor.particle.system",
        palette,
        UiNode::scroll_view("particle_editor.scroll", UiScrollAxis::Vertical)
            .with_style(palette.panel_style())
            .with_layout(UiLayout::fill(UiFlow::Column))
            .with_child(root),
    );
    surface.style_sheet = instrument_styles(palette);
    surface
}

fn emitter_section(
    palette: StudioUiPalette,
    asset: &ParticleSystemAsset,
    index: usize,
    ui: &ParticleEditorUiState,
    texture_options: &[String],
) -> UiNode {
    let emitter = &asset.emitters[index];
    let base = format!("emitter.{index}");
    let mut out = section(
        palette,
        &format!("particle_editor.emitter.{index}"),
        "particle_editor.emitters",
    )
    .with_child(text_row(
        palette,
        format!("particle_editor.emitter.{index}.name-row"),
        "particle_editor.name",
        &format!("{base}.name"),
        &emitter.name,
    ))
    .with_child(toggle_row(
        palette,
        format!("particle_editor.emitter.{index}.enabled"),
        "particle_editor.enabled",
        &format!("{base}.enabled"),
        emitter.enabled,
    ))
    .with_child(toggle_row(
        palette,
        format!("particle_editor.emitter.{index}.wind"),
        "particle_editor.wind_affects_drag",
        &format!("{base}.wind_affects_drag"),
        emitter.wind_affects_drag,
    ));

    // Texture: path text, catalog picker buttons and a bounded preview image.
    let texture_value = emitter.texture.clone().unwrap_or_default();
    out = out.with_child(text_row(
        palette,
        format!("particle_editor.emitter.{index}.texture-row"),
        "particle_editor.texture",
        &format!("{base}.texture"),
        &texture_value,
    ));
    if !texture_options.is_empty() {
        let mut picker = UiNode::new(
            format!("particle_editor.emitter.{index}.texture-picker"),
            UiNodeKind::Toolbar,
        )
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            compact: UiCompactMode::Wrap,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        });
        for (option_index, option) in texture_options.iter().enumerate() {
            let file_name = option.rsplit('/').next().unwrap_or(option.as_str());
            picker = picker.with_child(value_button(
                palette,
                format!("particle_editor.emitter.{index}.texture-option.{option_index}"),
                file_name.to_string(),
                format!("particle_editor.texture.pick:{index}:{option_index}"),
                emitter.texture.as_deref() == Some(option.as_str()),
            ));
        }
        out = out.with_child(picker);
    }
    if let Some(texture) = &emitter.texture {
        out = out
            .with_child(label(
                palette,
                format!("particle_editor.emitter.{index}.texture-preview-label"),
                "particle_editor.texture_preview",
            ))
            .with_child(
                UiNode::image(
                    format!("particle_editor.emitter.{index}.texture-preview"),
                    UiImage {
                        options: Default::default(),
                        source: UiImageSource::new(format!("assets/{texture}")),
                        fit: UiImageFit::Contain,
                        tint: None,
                    },
                )
                .with_layout(UiLayout::fixed(160.0, 96.0)),
            );
    }

    // Emission numbers.
    out = out
        .with_child(number(
            palette,
            format!("particle_editor.{base}.rate"),
            "particle_editor.rate",
            &format!("{base}.rate"),
            emitter.rate,
            0.0,
            100_000.0,
            1.0,
        ))
        .with_child(number(
            palette,
            format!("particle_editor.{base}.burst"),
            "particle_editor.burst",
            &format!("{base}.burst"),
            emitter.burst as f32,
            0.0,
            1_000_000.0,
            1.0,
        ))
        .with_child(number(
            palette,
            format!("particle_editor.{base}.max_particles"),
            "particle_editor.max_particles",
            &format!("{base}.max_particles"),
            emitter.max_particles as f32,
            0.0,
            1_000_000.0,
            10.0,
        ))
        .with_child(number(
            palette,
            format!("particle_editor.{base}.lifetime-min"),
            "particle_editor.lifetime_min",
            &format!("{base}.lifetime_min"),
            emitter.lifetime[0],
            0.0,
            3600.0,
            0.05,
        ))
        .with_child(number(
            palette,
            format!("particle_editor.{base}.lifetime-max"),
            "particle_editor.lifetime_max",
            &format!("{base}.lifetime_max"),
            emitter.lifetime[1],
            0.0,
            3600.0,
            0.05,
        ))
        .with_child(number(
            palette,
            format!("particle_editor.{base}.speed-min"),
            "particle_editor.speed_min",
            &format!("{base}.speed_min"),
            emitter.speed[0],
            0.0,
            10_000.0,
            0.1,
        ))
        .with_child(number(
            palette,
            format!("particle_editor.{base}.speed-max"),
            "particle_editor.speed_max",
            &format!("{base}.speed_max"),
            emitter.speed[1],
            0.0,
            10_000.0,
            0.1,
        ))
        .with_child(number(
            palette,
            format!("particle_editor.{base}.spread-x"),
            "particle_editor.spread_x",
            &format!("{base}.spread_x"),
            emitter.spread[0],
            0.0,
            180.0,
            1.0,
        ))
        .with_child(number(
            palette,
            format!("particle_editor.{base}.spread-y"),
            "particle_editor.spread_y",
            &format!("{base}.spread_y"),
            emitter.spread[1],
            0.0,
            180.0,
            1.0,
        ))
        .with_child(number(
            palette,
            format!("particle_editor.{base}.direction-x"),
            "particle_editor.direction_x",
            &format!("{base}.direction_x"),
            emitter.direction[0],
            -1.0,
            1.0,
            0.05,
        ))
        .with_child(number(
            palette,
            format!("particle_editor.{base}.direction-y"),
            "particle_editor.direction_y",
            &format!("{base}.direction_y"),
            emitter.direction[1],
            -1.0,
            1.0,
            0.05,
        ))
        .with_child(number(
            palette,
            format!("particle_editor.{base}.direction-z"),
            "particle_editor.direction_z",
            &format!("{base}.direction_z"),
            emitter.direction[2],
            -1.0,
            1.0,
            0.05,
        ))
        .with_child(number(
            palette,
            format!("particle_editor.{base}.gravity-x"),
            "particle_editor.gravity_x",
            &format!("{base}.gravity_x"),
            emitter.gravity[0],
            -100.0,
            100.0,
            0.1,
        ))
        .with_child(number(
            palette,
            format!("particle_editor.{base}.gravity-y"),
            "particle_editor.gravity_y",
            &format!("{base}.gravity_y"),
            emitter.gravity[1],
            -100.0,
            100.0,
            0.1,
        ))
        .with_child(number(
            palette,
            format!("particle_editor.{base}.gravity-z"),
            "particle_editor.gravity_z",
            &format!("{base}.gravity_z"),
            emitter.gravity[2],
            -100.0,
            100.0,
            0.1,
        ))
        .with_child(number(
            palette,
            format!("particle_editor.{base}.drag"),
            "particle_editor.drag",
            &format!("{base}.drag"),
            emitter.drag,
            0.0,
            1000.0,
            0.05,
        ));

    // Emission shape choice plus its parameters.
    let mut shapes = UiNode::new(
        format!("particle_editor.{base}.shapes"),
        UiNodeKind::Toolbar,
    )
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        compact: UiCompactMode::Wrap,
        gap: 4.0,
        ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
    });
    for (slug, key) in [
        ("point", "particle_editor.shape_point"),
        ("sphere", "particle_editor.shape_sphere"),
        ("box", "particle_editor.shape_box"),
        ("cone", "particle_editor.shape_cone"),
        ("disc", "particle_editor.shape_disc"),
    ] {
        shapes = shapes.with_child(action_button(
            palette,
            format!("particle_editor.{base}.shape.{slug}"),
            key,
            format!("particle_editor.shape:{index}:{slug}"),
            shape_slug(&emitter.shape) == slug,
        ));
    }
    out = out
        .with_child(label(
            palette,
            format!("particle_editor.{base}.shape-label"),
            "particle_editor.shape",
        ))
        .with_child(shapes);
    match &emitter.shape {
        EmissionShape::Point => {}
        EmissionShape::Sphere { radius } => {
            out = out.with_child(number(
                palette,
                format!("particle_editor.{base}.shape-radius"),
                "particle_editor.radius",
                &format!("{base}.shape_radius"),
                *radius,
                0.0,
                100_000.0,
                0.05,
            ));
        }
        EmissionShape::Box { half_extents } => {
            out = out
                .with_child(number(
                    palette,
                    format!("particle_editor.{base}.shape-half-x"),
                    "particle_editor.half_x",
                    &format!("{base}.shape_half_x"),
                    half_extents[0],
                    0.0,
                    100_000.0,
                    0.05,
                ))
                .with_child(number(
                    palette,
                    format!("particle_editor.{base}.shape-half-y"),
                    "particle_editor.half_y",
                    &format!("{base}.shape_half_y"),
                    half_extents[1],
                    0.0,
                    100_000.0,
                    0.05,
                ))
                .with_child(number(
                    palette,
                    format!("particle_editor.{base}.shape-half-z"),
                    "particle_editor.half_z",
                    &format!("{base}.shape_half_z"),
                    half_extents[2],
                    0.0,
                    100_000.0,
                    0.05,
                ));
        }
        EmissionShape::Cone { radius, height } => {
            out = out
                .with_child(number(
                    palette,
                    format!("particle_editor.{base}.shape-radius"),
                    "particle_editor.radius",
                    &format!("{base}.shape_radius"),
                    *radius,
                    0.0,
                    100_000.0,
                    0.05,
                ))
                .with_child(number(
                    palette,
                    format!("particle_editor.{base}.shape-height"),
                    "particle_editor.height",
                    &format!("{base}.shape_height"),
                    *height,
                    0.0,
                    100_000.0,
                    0.05,
                ));
        }
        EmissionShape::Disc { radius, inner } => {
            out = out
                .with_child(number(
                    palette,
                    format!("particle_editor.{base}.shape-radius"),
                    "particle_editor.radius",
                    &format!("{base}.shape_radius"),
                    *radius,
                    0.0,
                    100_000.0,
                    0.05,
                ))
                .with_child(number(
                    palette,
                    format!("particle_editor.{base}.shape-inner"),
                    "particle_editor.inner_radius",
                    &format!("{base}.shape_inner"),
                    *inner,
                    0.0,
                    100_000.0,
                    0.05,
                ));
        }
    }

    // Size and opacity key rows: t and value numbers plus remove, no canvas.
    for (curve, title_key, max_value) in [
        ("size", "particle_editor.size_curve", 100.0f32),
        ("opacity", "particle_editor.opacity_curve", 1.0f32),
    ] {
        let keys = if curve == "size" {
            &emitter.size.keys
        } else {
            &emitter.opacity.keys
        };
        let mut block = section(
            palette,
            &format!("particle_editor.{base}.{curve}"),
            title_key,
        )
        .with_child(action_button(
            palette,
            format!("particle_editor.{base}.{curve}.add"),
            "particle_editor.add_key",
            format!("particle_editor.curve.add:{index}:{curve}"),
            false,
        ));
        for (key_index, key) in keys.iter().enumerate() {
            let row = UiNode::new(
                format!("particle_editor.{base}.{curve}.key.{key_index}"),
                UiNodeKind::Panel,
            )
            .with_layout(UiLayout {
                flow: UiFlow::Column,
                gap: 2.0,
                ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
            })
            .with_child(number(
                palette,
                format!("particle_editor.{base}.{curve}.{key_index}.t"),
                "particle_editor.key_t",
                &format!("{base}.{curve}.{key_index}.t"),
                key.t,
                0.0,
                1.0,
                0.05,
            ))
            .with_child(number(
                palette,
                format!("particle_editor.{base}.{curve}.{key_index}.value"),
                "particle_editor.key_value",
                &format!("{base}.{curve}.{key_index}.value"),
                key.value,
                0.0,
                max_value,
                0.05,
            ))
            .with_child(action_button(
                palette,
                format!("particle_editor.{base}.{curve}.{key_index}.remove"),
                "particle_editor.remove_key",
                format!("particle_editor.curve.remove:{index}:{curve}:{key_index}"),
                false,
            ));
            block = block.with_child(row);
        }
        out = out.with_child(block);
    }

    // Color gradient stops with a live strip preview.
    let (first_color, last_color) = match (emitter.color.keys.first(), emitter.color.keys.last()) {
        (Some(first), Some(last)) => (first.color, last.color),
        (Some(only), None) => (only.color, only.color),
        (None, _) => ([255, 255, 255, 255], [255, 255, 255, 255]),
        _ => ([255, 255, 255, 255], [255, 255, 255, 255]),
    };
    let mut gradient = section(
        palette,
        &format!("particle_editor.{base}.color"),
        "particle_editor.color_gradient",
    )
    .with_child(
        UiNode::new(
            format!("particle_editor.{base}.color.strip"),
            UiNodeKind::Panel,
        )
        .with_layout(UiLayout::fixed(0.0, 18.0).with_width_mode(UiSizeMode::Fill))
        .with_visual(UiVisual {
            gradient: Some(UiLinearGradient {
                start: first_color,
                end: last_color,
                direction: [1.0, 0.0],
            }),
            corners: Some([3.0; 4]),
            ..UiVisual::default()
        }),
    )
    .with_child(action_button(
        palette,
        format!("particle_editor.{base}.color.add"),
        "particle_editor.add_key",
        format!("particle_editor.gradient.add:{index}"),
        false,
    ));
    for (key_index, key) in emitter.color.keys.iter().enumerate() {
        let path = format!("{base}.color.{key_index}.rgb");
        let mut spec = UiColorFieldSpec::new(
            format!("particle_editor.field.{path}"),
            "particle_editor.key_color",
            &path,
            [key.color[0], key.color[1], key.color[2]],
        );
        spec.command_prefix = "particle_editor.color".to_string();
        let spec = spec.with_open(ui.open_color.as_deref() == Some(path.as_str()));
        let row = UiNode::new(
            format!("particle_editor.{base}.color.key.{key_index}"),
            UiNodeKind::Panel,
        )
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 2.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(number(
            palette,
            format!("particle_editor.{base}.color.{key_index}.t"),
            "particle_editor.key_t",
            &format!("{base}.color.{key_index}.t"),
            key.t,
            0.0,
            1.0,
            0.05,
        ))
        .with_child(color_field(palette, &spec))
        .with_child(number(
            palette,
            format!("particle_editor.{base}.color.{key_index}.alpha"),
            "particle_editor.key_alpha",
            &format!("{base}.color.{key_index}.alpha"),
            key.color[3] as f32,
            0.0,
            255.0,
            1.0,
        ))
        .with_child(action_button(
            palette,
            format!("particle_editor.{base}.color.{key_index}.remove"),
            "particle_editor.remove_key",
            format!("particle_editor.gradient.remove:{index}:{key_index}"),
            false,
        ));
        gradient = gradient.with_child(row);
    }
    out = out.with_child(gradient);

    // Flipbook.
    let mut flipbook = section(
        palette,
        &format!("particle_editor.{base}.flipbook"),
        "particle_editor.flipbook",
    )
    .with_child(toggle_row(
        palette,
        format!("particle_editor.{base}.flipbook-enabled"),
        "particle_editor.flipbook_enabled",
        &format!("{base}.flipbook_enabled"),
        emitter.flipbook.is_some(),
    ));
    if let Some(flipbook_data) = &emitter.flipbook {
        flipbook = flipbook
            .with_child(number(
                palette,
                format!("particle_editor.{base}.flipbook-columns"),
                "particle_editor.flipbook_columns",
                &format!("{base}.flipbook_columns"),
                flipbook_data.columns as f32,
                1.0,
                1024.0,
                1.0,
            ))
            .with_child(number(
                palette,
                format!("particle_editor.{base}.flipbook-rows"),
                "particle_editor.flipbook_rows",
                &format!("{base}.flipbook_rows"),
                flipbook_data.rows as f32,
                1.0,
                1024.0,
                1.0,
            ))
            .with_child(number(
                palette,
                format!("particle_editor.{base}.flipbook-fps"),
                "particle_editor.flipbook_fps",
                &format!("{base}.flipbook_fps"),
                flipbook_data.fps,
                0.001,
                240.0,
                0.5,
            ))
            .with_child(toggle_row(
                palette,
                format!("particle_editor.{base}.flipbook-random"),
                "particle_editor.flipbook_start_random",
                &format!("{base}.flipbook_start_random"),
                flipbook_data.start_random,
            ));
    }
    out = out.with_child(flipbook);

    // Ground collision.
    let mut collision = section(
        palette,
        &format!("particle_editor.{base}.collision"),
        "particle_editor.collision",
    )
    .with_child(toggle_row(
        palette,
        format!("particle_editor.{base}.collision-enabled"),
        "particle_editor.collision_enabled",
        &format!("{base}.collision_enabled"),
        emitter.collision.is_some(),
    ));
    if let Some(collision_data) = &emitter.collision {
        collision = collision
            .with_child(number(
                palette,
                format!("particle_editor.{base}.collision-ground"),
                "particle_editor.ground_y",
                &format!("{base}.collision_ground_y"),
                collision_data.ground_y,
                -1000.0,
                1000.0,
                0.1,
            ))
            .with_child(number(
                palette,
                format!("particle_editor.{base}.collision-bounce"),
                "particle_editor.bounce",
                &format!("{base}.collision_bounce"),
                collision_data.bounce,
                0.0,
                1.0,
                0.05,
            ))
            .with_child(toggle_row(
                palette,
                format!("particle_editor.{base}.collision-kill"),
                "particle_editor.kill",
                &format!("{base}.collision_kill"),
                collision_data.kill,
            ));
    }
    out = out.with_child(collision);

    out.with_child(
        UiNode::new(
            format!("particle_editor.{base}.actions"),
            UiNodeKind::Toolbar,
        )
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            compact: UiCompactMode::Wrap,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(action_button(
            palette,
            format!("particle_editor.{base}.duplicate"),
            "particle_editor.duplicate_emitter",
            format!("particle_editor.emitter.duplicate:{index}"),
            false,
        ))
        .with_child(action_button(
            palette,
            format!("particle_editor.{base}.remove"),
            "particle_editor.remove_emitter",
            format!("particle_editor.emitter.remove:{index}"),
            false,
        )),
    )
}

pub fn color_popover_surface(
    palette: StudioUiPalette,
    asset: &ParticleSystemAsset,
    ui: &ParticleEditorUiState,
) -> Option<UiSurface> {
    let path = ui.open_color.as_ref()?;
    let parts: Vec<&str> = path.split('.').collect();
    if parts.len() != 5 || parts[0] != "emitter" || parts[2] != "color" || parts[4] != "rgb" {
        return None;
    }
    let emitter_index: usize = parts[1].parse().ok()?;
    let key_index: usize = parts[3].parse().ok()?;
    let key = asset
        .emitters
        .get(emitter_index)?
        .color
        .keys
        .get(key_index)?;
    let mut spec = UiColorFieldSpec::new(
        format!("particle_editor.field.{path}"),
        "particle_editor.key_color",
        path.clone(),
        [key.color[0], key.color[1], key.color[2]],
    );
    spec.command_prefix = "particle_editor.color".to_string();
    let spec = spec.with_open(true);
    let mut surface = UiSurface::new(
        "editor.particle.color-popover",
        palette,
        color_popover(palette, &spec),
    );
    surface.style_sheet = instrument_styles(palette);
    Some(surface)
}

fn instrument_styles(palette: StudioUiPalette) -> UiStyleSheet {
    let mut sheet = UiStyleSheet::default();
    sheet.rules.extend(number_field_rules(palette));
    sheet.rules.extend(color_field_rules(palette));
    sheet
}
