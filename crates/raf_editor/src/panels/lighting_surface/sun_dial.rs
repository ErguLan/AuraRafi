use super::*;

/// Direct sun placement on a top-down hemisphere. Radius maps elevation
/// (zenith at the center, horizon at the rim); angle maps azimuth clockwise
/// from north. Pointer handlers live in the workbench so the widget remains a
/// pure retained document.
pub(super) fn sun_dial(palette: StudioUiPalette, env: &EnvironmentSettings) -> UiNode {
    let tokens = palette.tokens();
    let size = 184.0;
    let center = size * 0.5;
    let radius = size * 0.5 - 12.0;
    let grid = [tokens.border[0], tokens.border[1], tokens.border[2], 70];
    let elevation = env.sun.elevation.clamp(-1.5708, 1.5708);
    let disk_radius = (1.0 - elevation / 1.5708).clamp(0.0, 1.0);
    let azimuth = env.sun.azimuth;
    let marker = [
        center + azimuth.sin() * disk_radius * radius,
        center - azimuth.cos() * disk_radius * radius,
    ];
    let line = |id: &str, x: f32, y: f32, width: f32, height: f32| {
        UiNode::new(id, UiNodeKind::Panel)
            .with_layout(UiLayout::absolute(raf_ui::UiRect::new(x, y, width, height)))
            .with_style(UiStyle {
                fill: grid,
                ..UiStyle::transparent()
            })
    };
    let cardinal = |id: &str, key: &str, x: f32, y: f32| {
        UiNode::new(id, UiNodeKind::Label)
            .with_text_key(key)
            .with_text_style(UiTextStyle {
                size_px: 10.0,
                line_height_px: 12.0,
                ..UiTextStyle::body(tokens.text_muted)
            })
            .with_layout(UiLayout::absolute(raf_ui::UiRect::new(x, y, 20.0, 12.0)))
    };
    let mut dial = UiNode::new("lighting.sun.dial", UiNodeKind::Button)
        .with_class("lighting-sun-dial")
        .with_layout(UiLayout::fixed(size, size).with_width_mode(UiSizeMode::Fixed))
        .with_style(UiStyle {
            fill: tokens.surface_alt,
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: size * 0.5,
            opacity: 1.0,
        })
        .focusable()
        .with_tooltip_key("lighting.sun_drag_hint")
        .with_accessibility_label_key("lighting.sun_position")
        .with_event(UiEventBinding::command(
            UiEventKind::PointerDown(UiPointerButton::Primary),
            "lighting.sun.dial.press",
        ))
        .with_event(UiEventBinding::command(
            UiEventKind::DragMove,
            "lighting.sun.dial.drag",
        ))
        .with_event(UiEventBinding::command(
            UiEventKind::PointerUp(UiPointerButton::Primary),
            "lighting.sun.dial.release",
        ))
        .with_event(UiEventBinding::command(
            UiEventKind::DragEnd,
            "lighting.sun.dial.release",
        ))
        .with_child(line("lighting.sun.dial.h", 12.0, center, size - 24.0, 1.0))
        .with_child(line("lighting.sun.dial.v", center, 12.0, 1.0, size - 24.0))
        .with_child(cardinal(
            "lighting.sun.dial.n",
            "lighting.cardinal_n",
            center - 10.0,
            2.0,
        ))
        .with_child(cardinal(
            "lighting.sun.dial.s",
            "lighting.cardinal_s",
            center - 10.0,
            size - 14.0,
        ))
        .with_child(cardinal(
            "lighting.sun.dial.e",
            "lighting.cardinal_e",
            size - 22.0,
            center - 6.0,
        ))
        .with_child(cardinal(
            "lighting.sun.dial.w",
            "lighting.cardinal_w",
            2.0,
            center - 6.0,
        ))
        .with_child(
            UiNode::new("lighting.sun.dial.marker", UiNodeKind::Panel)
                .with_layout(UiLayout::absolute(raf_ui::UiRect::new(
                    marker[0] - 9.0,
                    marker[1] - 9.0,
                    18.0,
                    18.0,
                )))
                .with_style(UiStyle {
                    fill: [env.sun.color[0], env.sun.color[1], env.sun.color[2], 255],
                    border: tokens.text,
                    text: [255; 4],
                    border_width: 2.0,
                    radius: 9.0,
                    opacity: 1.0,
                }),
        );
    dial = dial.with_child(
        UiNode::new("lighting.sun.dial.elevation-ring", UiNodeKind::Panel)
            .with_layout(UiLayout::absolute(raf_ui::UiRect::new(
                center - radius * 0.5,
                center - radius * 0.5,
                radius,
                radius,
            )))
            .with_style(UiStyle {
                fill: [0, 0, 0, 0],
                border: grid,
                text: tokens.text,
                border_width: 1.0,
                radius: radius * 0.5,
                opacity: 1.0,
            }),
    );
    UiNode::new("lighting.sun.dial.frame", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Center,
            gap: 5.0,
            padding: UiSpacing::xy(0.0, 4.0),
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(readout_row(
            palette,
            "lighting.sun.dial.readout",
            "lighting.sun_position",
            ReadoutValue::Text(format!(
                "{} / {}",
                degrees(env.sun.azimuth.to_degrees()),
                format!("{:.0}°", env.sun.elevation.to_degrees())
            )),
        ))
        .with_child(dial)
}
