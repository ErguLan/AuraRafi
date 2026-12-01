//! Shared presentation widgets for the Terrain panel.
//!
//! These builders keep the panel sections declarative and consistent: one
//! action row, one numeric field, one status line. They never mutate data.

use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiLayout, UiNode, UiNodeKind,
    UiSizeMode, UiStyle, UiTextInput, UiTextOverflow, UiTextStyle,
};

/// A vertical group of controls.
pub fn column(id: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Panel).with_layout(UiLayout {
        flow: UiFlow::Column,
        align_items: UiAlign::Stretch,
        gap: 5.0,
        ..UiLayout::fit_content().fill_width()
    })
}

/// A horizontal group of controls.
pub fn row(id: &str, height: f32) -> UiNode {
    UiNode::new(id, UiNodeKind::Panel).with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 6.0,
        ..UiLayout::fixed(0.0, height).with_width_mode(UiSizeMode::Fill)
    })
}

/// A group title.
pub fn section_title(palette: StudioUiPalette, id: &str, key: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(UiTextStyle::panel_title(palette.tokens().text))
        .with_layout(UiLayout::fixed(0.0, 20.0).fill_width())
}

/// A muted field caption.
pub fn field_label(palette: StudioUiPalette, id: &str, key: &str, width: f32) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
        .with_layout(UiLayout::fixed(width, 20.0))
}

/// A compact numeric field with its caption.
pub fn number_field(
    palette: StudioUiPalette,
    id: &str,
    key: &str,
    value: &str,
    width: f32,
) -> UiNode {
    let tokens = palette.tokens();
    let mut field = UiNode::new(format!("{id}.field"), UiNodeKind::Panel).with_layout(UiLayout {
        flow: UiFlow::Column,
        gap: 1.0,
        ..if width > 0.0 {
            UiLayout::fixed(width, 40.0)
        } else {
            UiLayout::fixed(0.0, 40.0).fill_width()
        }
    });
    field = field.with_child(field_label(palette, &format!("{id}.label"), key, width));
    field = field.with_child(
        UiNode::text_input(
            id,
            UiTextInput {
                value_key: id.to_string(),
                placeholder_key: None,
                max_length: 64,
                multiline: false,
                password: false,
                submit_command: None,
            },
        )
        .with_text_value(value.to_string())
        .with_text_style(UiTextStyle::body(tokens.text))
        .with_layout(
            UiLayout::fixed(0.0, 22.0)
                .fill_width()
                .with_text_safe_area(true),
        )
        .with_accessibility_label_key(key)
        .focusable(),
    );
    field
}

/// A command button.
pub fn action_button(
    id: impl Into<String>,
    label_key: &str,
    command: impl Into<String>,
    palette: StudioUiPalette,
    active: bool,
    width: f32,
) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new(id, UiNodeKind::Button)
        .with_class(if active {
            "terrain-action terrain-action-active"
        } else {
            "terrain-action"
        })
        .with_layout(UiLayout::fixed(width, 26.0).with_text_safe_area(true))
        .with_text_key(label_key)
        .with_text_style(UiTextStyle::button(if active {
            tokens.text
        } else {
            tokens.text_muted
        }))
        .with_tooltip_key(label_key)
        .with_accessibility_label_key(label_key)
        .with_accessibility_selected(active)
        .focusable()
        .with_event(UiEventBinding::command(UiEventKind::Click, command))
}

/// A muted statistic line.
pub fn stat_line(palette: StudioUiPalette, id: &str, value: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_value(value.to_string())
        .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_layout(UiLayout::fixed(0.0, 18.0).fill_width())
}

/// A muted explanation line.
pub fn note_line(palette: StudioUiPalette, id: &str, key: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_layout(UiLayout::fixed(0.0, 18.0).fill_width())
}

/// A horizontal separator.
pub fn separator(palette: StudioUiPalette, id: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Separator)
        .with_layout(UiLayout::fixed(0.0, 1.0).fill_width())
        .with_style(UiStyle {
            fill: palette.tokens().border,
            border: [0, 0, 0, 0],
            border_width: 0.0,
            text: palette.tokens().text,
            radius: 0.0,
            opacity: 0.6,
        })
}
