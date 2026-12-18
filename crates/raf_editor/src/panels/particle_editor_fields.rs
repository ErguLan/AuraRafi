//! Small retained field recipes for the contextual particle asset editor.

use raf_particles::EmissionShape;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiIcon, UiIconSize, UiSurfaceMaterial,
};
use raf_ui::{
    color_field_rules, number_field, number_field_rules, UiAccessibilityRole, UiAlign,
    UiEventBinding, UiEventKind, UiFlow, UiLayout, UiNode, UiNodeKind, UiNumberFieldSpec,
    UiSizeMode, UiSpacing, UiStyle, UiStyleSheet, UiTextOverflow, UiTextStyle, UiToggle,
};

pub(super) fn label(palette: StudioUiPalette, id: impl Into<String>, key: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(UiTextStyle::body(palette.tokens().text))
        .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill))
}

pub(super) fn value_label(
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

pub(super) fn action_button(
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

pub(super) fn value_button(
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

pub(super) fn text_row(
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
                raf_ui::UiTextInput {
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

pub(super) fn toggle_row(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: &str,
    path: &str,
    value: bool,
) -> UiNode {
    UiNode::toggle(
        id,
        UiToggle::new(format!("particle_editor.value.{path}"), value),
    )
    .with_text_key(label_key)
    .with_text_style(UiTextStyle::body(palette.tokens().text))
    .with_layout(UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill))
}

pub(super) fn number(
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

pub(super) fn collapsible_section(
    palette: StudioUiPalette,
    id: impl Into<String>,
    title_key: &str,
    slug: &str,
    collapsed: bool,
    build_body: impl FnOnce() -> Vec<UiNode>,
) -> UiNode {
    let id = id.into();
    let tokens = palette.tokens();
    let header = UiNode::new(format!("{id}.toggle"), UiNodeKind::Button)
        .with_class("particle-editor-section-toggle")
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            padding: UiSpacing::xy(7.0, 0.0),
            ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_style(UiStyle {
            fill: tokens.surface_alt,
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: 4.0,
            opacity: 1.0,
        })
        .with_material(UiSurfaceMaterial::TranslucentRaised)
        .with_accessibility_role(UiAccessibilityRole::Button)
        .with_accessibility_label_key(title_key.to_string())
        .with_accessibility_expanded(!collapsed)
        .focusable()
        .with_event(UiEventBinding::command(
            UiEventKind::Click,
            format!("particle_editor.section.toggle:{slug}"),
        ))
        .with_child(
            UiNode::new(format!("{id}.chevron"), UiNodeKind::Label)
                .with_icon(
                    UiIcon::new(if collapsed {
                        raf_ui::UiIconId::ChevronRight
                    } else {
                        raf_ui::UiIconId::ChevronDown
                    })
                    .with_size(UiIconSize::Small)
                    .with_tint(tokens.text_muted),
                )
                .with_layout(UiLayout::fixed(16.0, 16.0)),
        )
        .with_child(
            UiNode::new(format!("{id}.title"), UiNodeKind::Label)
                .with_text_key(title_key)
                .with_text_style(UiTextStyle::panel_title(tokens.text))
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fit_content()
                }),
        );
    let mut node = UiNode::new(id, UiNodeKind::Panel).with_layout(UiLayout {
        flow: UiFlow::Column,
        gap: 4.0,
        ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
    });
    node = node.with_child(header);
    if !collapsed {
        let mut body =
            UiNode::new("particle.section.body", UiNodeKind::Panel).with_layout(UiLayout {
                flow: UiFlow::Column,
                gap: 4.0,
                padding: UiSpacing::xy(7.0, 4.0),
                ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
            });
        for child in build_body() {
            body = body.with_child(child);
        }
        node = node.with_child(body);
    }
    node
}

pub(super) fn shape_slug(shape: &EmissionShape) -> &'static str {
    match shape {
        EmissionShape::Point => "point",
        EmissionShape::Sphere { .. } => "sphere",
        EmissionShape::Box { .. } => "box",
        EmissionShape::Cone { .. } => "cone",
        EmissionShape::Disc { .. } => "disc",
    }
}

pub(super) fn editor_styles(palette: StudioUiPalette) -> UiStyleSheet {
    let mut sheet = UiStyleSheet::default();
    sheet.rules.extend(number_field_rules(palette));
    sheet.rules.extend(color_field_rules(palette));
    sheet
}
