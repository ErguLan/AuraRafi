//! Contextual emitter sections for the particle asset editor.

use raf_particles::{EmissionShape, ParticleSystemAsset};
use raf_render::api_graphic_basic::ui_surface::{StudioUiPalette, UiSurface};
use raf_ui::{
    color_field, color_field_rules, color_popover, UiColorFieldSpec, UiCompactMode, UiFlow,
    UiImage, UiImageFit, UiImageSource, UiLayout, UiLinearGradient, UiNode, UiNodeKind, UiSizeMode,
    UiSpacing, UiStyleSheet, UiVisual,
};

use super::particle_editor_fields::{
    action_button, collapsible_section, label, number, shape_slug, text_row, toggle_row,
    value_button,
};
use super::ParticleEditorUiState;

fn emission_body(
    palette: StudioUiPalette,
    emitter: &raf_particles::ParticleEmitter,
    index: usize,
    texture_options: &[String],
) -> Vec<UiNode> {
    let base = format!("emitter.{index}");
    let mut nodes = vec![
        text_row(
            palette,
            format!("particle_editor.emitter.{index}.name-row"),
            "particle_editor.name",
            &format!("{base}.name"),
            &emitter.name,
        ),
        toggle_row(
            palette,
            format!("particle_editor.emitter.{index}.enabled"),
            "particle_editor.enabled",
            &format!("{base}.enabled"),
            emitter.enabled,
        ),
        toggle_row(
            palette,
            format!("particle_editor.emitter.{index}.wind"),
            "particle_editor.wind_affects_drag",
            &format!("{base}.wind_affects_drag"),
            emitter.wind_affects_drag,
        ),
    ];
    let texture_value = emitter.texture.clone().unwrap_or_default();
    nodes.push(text_row(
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
        nodes.push(picker);
    }
    if let Some(texture) = &emitter.texture {
        nodes.push(
            label(
                palette,
                format!("particle_editor.emitter.{index}.texture-preview-label"),
                "particle_editor.texture_preview",
            )
            .with_layout(UiLayout::fixed(0.0, 18.0).with_width_mode(UiSizeMode::Fill)),
        );
        nodes.push(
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
    for (suffix, label_key, path, value, min, max, step) in [
        (
            "rate",
            "particle_editor.rate",
            "rate",
            emitter.rate,
            0.0,
            100_000.0,
            1.0,
        ),
        (
            "burst",
            "particle_editor.burst",
            "burst",
            emitter.burst as f32,
            0.0,
            1_000_000.0,
            1.0,
        ),
        (
            "max-particles",
            "particle_editor.max_particles",
            "max_particles",
            emitter.max_particles as f32,
            0.0,
            1_000_000.0,
            10.0,
        ),
        (
            "lifetime-min",
            "particle_editor.lifetime_min",
            "lifetime_min",
            emitter.lifetime[0],
            0.0,
            3600.0,
            0.05,
        ),
        (
            "lifetime-max",
            "particle_editor.lifetime_max",
            "lifetime_max",
            emitter.lifetime[1],
            0.0,
            3600.0,
            0.05,
        ),
        (
            "speed-min",
            "particle_editor.speed_min",
            "speed_min",
            emitter.speed[0],
            0.0,
            10_000.0,
            0.1,
        ),
        (
            "speed-max",
            "particle_editor.speed_max",
            "speed_max",
            emitter.speed[1],
            0.0,
            10_000.0,
            0.1,
        ),
        (
            "spread-x",
            "particle_editor.spread_x",
            "spread_x",
            emitter.spread[0],
            0.0,
            180.0,
            1.0,
        ),
        (
            "spread-y",
            "particle_editor.spread_y",
            "spread_y",
            emitter.spread[1],
            0.0,
            180.0,
            1.0,
        ),
        (
            "direction-x",
            "particle_editor.direction_x",
            "direction_x",
            emitter.direction[0],
            -1.0,
            1.0,
            0.05,
        ),
        (
            "direction-y",
            "particle_editor.direction_y",
            "direction_y",
            emitter.direction[1],
            -1.0,
            1.0,
            0.05,
        ),
        (
            "direction-z",
            "particle_editor.direction_z",
            "direction_z",
            emitter.direction[2],
            -1.0,
            1.0,
            0.05,
        ),
        (
            "gravity-x",
            "particle_editor.gravity_x",
            "gravity_x",
            emitter.gravity[0],
            -100.0,
            100.0,
            0.1,
        ),
        (
            "gravity-y",
            "particle_editor.gravity_y",
            "gravity_y",
            emitter.gravity[1],
            -100.0,
            100.0,
            0.1,
        ),
        (
            "gravity-z",
            "particle_editor.gravity_z",
            "gravity_z",
            emitter.gravity[2],
            -100.0,
            100.0,
            0.1,
        ),
        (
            "drag",
            "particle_editor.drag",
            "drag",
            emitter.drag,
            0.0,
            1000.0,
            0.05,
        ),
    ] {
        nodes.push(number(
            palette,
            format!("particle_editor.{base}.{suffix}"),
            label_key,
            &format!("{base}.{path}"),
            value,
            min,
            max,
            step,
        ));
    }
    nodes
}

fn shape_body(
    palette: StudioUiPalette,
    emitter: &raf_particles::ParticleEmitter,
    index: usize,
) -> Vec<UiNode> {
    let base = format!("emitter.{index}");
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
    let mut nodes = vec![
        label(
            palette,
            format!("particle_editor.{base}.shape-label"),
            "particle_editor.shape",
        ),
        shapes,
    ];
    match &emitter.shape {
        EmissionShape::Point => {}
        EmissionShape::Sphere { radius } => nodes.push(number(
            palette,
            format!("particle_editor.{base}.shape-radius"),
            "particle_editor.radius",
            &format!("{base}.shape_radius"),
            *radius,
            0.0,
            100_000.0,
            0.05,
        )),
        EmissionShape::Box { half_extents } => {
            for (suffix, label_key, path, value) in [
                (
                    "shape-half-x",
                    "particle_editor.half_x",
                    "shape_half_x",
                    half_extents[0],
                ),
                (
                    "shape-half-y",
                    "particle_editor.half_y",
                    "shape_half_y",
                    half_extents[1],
                ),
                (
                    "shape-half-z",
                    "particle_editor.half_z",
                    "shape_half_z",
                    half_extents[2],
                ),
            ] {
                nodes.push(number(
                    palette,
                    format!("particle_editor.{base}.{suffix}"),
                    label_key,
                    &format!("{base}.{path}"),
                    value,
                    0.0,
                    100_000.0,
                    0.05,
                ));
            }
        }
        EmissionShape::Cone { radius, height } => {
            nodes.push(number(
                palette,
                format!("particle_editor.{base}.shape-radius"),
                "particle_editor.radius",
                &format!("{base}.shape_radius"),
                *radius,
                0.0,
                100_000.0,
                0.05,
            ));
            nodes.push(number(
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
            nodes.push(number(
                palette,
                format!("particle_editor.{base}.shape-radius"),
                "particle_editor.radius",
                &format!("{base}.shape_radius"),
                *radius,
                0.0,
                100_000.0,
                0.05,
            ));
            nodes.push(number(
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
    nodes
}

fn curve_body(
    palette: StudioUiPalette,
    emitter: &raf_particles::ParticleEmitter,
    index: usize,
    curve: &str,
    title_key: &str,
    max_value: f32,
) -> Vec<UiNode> {
    let base = format!("emitter.{index}");
    let keys = if curve == "size" {
        &emitter.size.keys
    } else {
        &emitter.opacity.keys
    };
    let mut nodes = vec![action_button(
        palette,
        format!("particle_editor.{base}.{curve}.add"),
        "particle_editor.add_key",
        format!("particle_editor.curve.add:{index}:{curve}"),
        false,
    )];
    let _ = title_key;
    for (key_index, key) in keys.iter().enumerate() {
        let row = UiNode::new(
            format!("particle_editor.{base}.{curve}.key.{key_index}"),
            UiNodeKind::Panel,
        )
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 3.0,
            padding: UiSpacing::xy(4.0, 3.0),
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
        nodes.push(row);
    }
    nodes
}

fn gradient_body(
    palette: StudioUiPalette,
    emitter: &raf_particles::ParticleEmitter,
    index: usize,
    ui: &ParticleEditorUiState,
) -> Vec<UiNode> {
    let base = format!("emitter.{index}");
    let (first_color, last_color) = match (emitter.color.keys.first(), emitter.color.keys.last()) {
        (Some(first), Some(last)) => (first.color, last.color),
        (Some(only), None) => (only.color, only.color),
        (None, _) => ([255, 255, 255, 255], [255, 255, 255, 255]),
    };
    let mut nodes = vec![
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
        action_button(
            palette,
            format!("particle_editor.{base}.color.add"),
            "particle_editor.add_key",
            format!("particle_editor.gradient.add:{index}"),
            false,
        ),
    ];
    for (key_index, key) in emitter.color.keys.iter().enumerate() {
        let path = format!("{base}.color.{key_index}.rgb");
        let mut spec = UiColorFieldSpec::new(
            format!("particle_editor.field.{path}"),
            "particle_editor.key_color",
            &path,
            [key.color[0], key.color[1], key.color[2]],
        );
        spec.command_prefix = "particle_editor.color".to_string();
        spec.recent = ui.recent_colors.clone();
        let spec = spec.with_open(ui.open_color.as_deref() == Some(path.as_str()));
        let row = UiNode::new(
            format!("particle_editor.{base}.color.key.{key_index}"),
            UiNodeKind::Panel,
        )
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 3.0,
            padding: UiSpacing::xy(4.0, 3.0),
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
        nodes.push(row);
    }
    nodes
}

fn flipbook_body(
    palette: StudioUiPalette,
    emitter: &raf_particles::ParticleEmitter,
    index: usize,
) -> Vec<UiNode> {
    let base = format!("emitter.{index}");
    let mut nodes = vec![toggle_row(
        palette,
        format!("particle_editor.{base}.flipbook-enabled"),
        "particle_editor.flipbook_enabled",
        &format!("{base}.flipbook_enabled"),
        emitter.flipbook.is_some(),
    )];
    if let Some(flipbook) = &emitter.flipbook {
        for (suffix, label_key, path, value, min, max, step) in [
            (
                "flipbook-columns",
                "particle_editor.flipbook_columns",
                "flipbook_columns",
                flipbook.columns as f32,
                1.0,
                1024.0,
                1.0,
            ),
            (
                "flipbook-rows",
                "particle_editor.flipbook_rows",
                "flipbook_rows",
                flipbook.rows as f32,
                1.0,
                1024.0,
                1.0,
            ),
            (
                "flipbook-fps",
                "particle_editor.flipbook_fps",
                "flipbook_fps",
                flipbook.fps,
                0.001,
                240.0,
                0.5,
            ),
        ] {
            nodes.push(number(
                palette,
                format!("particle_editor.{base}.{suffix}"),
                label_key,
                &format!("{base}.{path}"),
                value,
                min,
                max,
                step,
            ));
        }
        nodes.push(toggle_row(
            palette,
            format!("particle_editor.{base}.flipbook-random"),
            "particle_editor.flipbook_start_random",
            &format!("{base}.flipbook_start_random"),
            flipbook.start_random,
        ));
    }
    nodes
}

fn collision_body(
    palette: StudioUiPalette,
    emitter: &raf_particles::ParticleEmitter,
    index: usize,
) -> Vec<UiNode> {
    let base = format!("emitter.{index}");
    let mut nodes = vec![toggle_row(
        palette,
        format!("particle_editor.{base}.collision-enabled"),
        "particle_editor.collision_enabled",
        &format!("{base}.collision_enabled"),
        emitter.collision.is_some(),
    )];
    if let Some(collision) = &emitter.collision {
        nodes.push(number(
            palette,
            format!("particle_editor.{base}.collision-ground"),
            "particle_editor.ground_y",
            &format!("{base}.collision_ground_y"),
            collision.ground_y,
            -1000.0,
            1000.0,
            0.1,
        ));
        nodes.push(number(
            palette,
            format!("particle_editor.{base}.collision-bounce"),
            "particle_editor.bounce",
            &format!("{base}.collision_bounce"),
            collision.bounce,
            0.0,
            1.0,
            0.05,
        ));
        nodes.push(toggle_row(
            palette,
            format!("particle_editor.{base}.collision-kill"),
            "particle_editor.kill",
            &format!("{base}.collision_kill"),
            collision.kill,
        ));
    }
    nodes
}

pub(super) fn emitter_section(
    palette: StudioUiPalette,
    asset: &ParticleSystemAsset,
    index: usize,
    ui: &ParticleEditorUiState,
    texture_options: &[String],
) -> UiNode {
    let emitter = &asset.emitters[index];
    let base = format!("emitter.{index}");
    let mut out = UiNode::new(
        format!("particle_editor.emitter.{index}"),
        UiNodeKind::Panel,
    )
    .with_layout(UiLayout {
        flow: UiFlow::Column,
        gap: 5.0,
        ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
    });
    out = out.with_child(collapsible_section(
        palette,
        format!("particle_editor.{base}.section.emission"),
        "particle_editor.emission",
        "emission",
        ui.collapsed("emission"),
        || emission_body(palette, emitter, index, texture_options),
    ));
    out = out.with_child(collapsible_section(
        palette,
        format!("particle_editor.{base}.section.shape"),
        "particle_editor.shape",
        "shape",
        ui.collapsed("shape"),
        || shape_body(palette, emitter, index),
    ));
    out = out.with_child(collapsible_section(
        palette,
        format!("particle_editor.{base}.size"),
        "particle_editor.size_curve",
        "size",
        ui.collapsed("size"),
        || {
            curve_body(
                palette,
                emitter,
                index,
                "size",
                "particle_editor.size_curve",
                100.0,
            )
        },
    ));
    out = out.with_child(collapsible_section(
        palette,
        format!("particle_editor.{base}.opacity"),
        "particle_editor.opacity_curve",
        "opacity",
        ui.collapsed("opacity"),
        || {
            curve_body(
                palette,
                emitter,
                index,
                "opacity",
                "particle_editor.opacity_curve",
                1.0,
            )
        },
    ));
    out = out.with_child(collapsible_section(
        palette,
        format!("particle_editor.{base}.color"),
        "particle_editor.color_gradient",
        "gradient",
        ui.collapsed("gradient"),
        || gradient_body(palette, emitter, index, ui),
    ));
    out = out.with_child(collapsible_section(
        palette,
        format!("particle_editor.{base}.flipbook"),
        "particle_editor.flipbook",
        "flipbook",
        ui.collapsed("flipbook"),
        || flipbook_body(palette, emitter, index),
    ));
    out = out.with_child(collapsible_section(
        palette,
        format!("particle_editor.{base}.collision"),
        "particle_editor.collision",
        "collision",
        ui.collapsed("collision"),
        || collision_body(palette, emitter, index),
    ));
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

pub(crate) fn color_popover_surface(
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
    spec.recent = ui.recent_colors.clone();
    let spec = spec.with_open(true);
    let _ = asset;
    let mut surface = UiSurface::new(
        "editor.particle.color-popover",
        palette,
        color_popover(palette, &spec),
    );
    let mut sheet = UiStyleSheet::default();
    sheet.rules.extend(color_field_rules(palette));
    surface.style_sheet = sheet;
    Some(surface)
}
