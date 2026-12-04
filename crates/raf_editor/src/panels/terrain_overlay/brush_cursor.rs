//! Brush cursor for the Terrain viewport overlay.
//!
//! The cursor shows the real brush footprint over the terrain: an outer ring
//! for the radius, an inner ring for the falloff, the tool color and the
//! radius label. The rings are aligned to the terrain normal when the preview
//! reports one.

use raf_core::config::Language;
use raf_core::i18n::t;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiFlow, UiLayout, UiNode, UiNodeKind, UiSpacing, UiStyle,
};
use raf_ui::{UiRect, UiTextStyle};

use crate::terrain_workspace::{TerrainBrushCursor, TerrainTool};

/// Builds the cursor node from a projected hit.
///
/// The live cursor is presented by its dedicated retained layer (see the
/// terrain_overlay cursor_host module) so a pointer move never rebuilds the
/// workbench surface. This node tree stays the single paint source.
pub fn build_brush_cursor_node(
    palette: StudioUiPalette,
    cursor: Option<&TerrainBrushCursor>,
    language: Language,
) -> UiNode {
    let tokens = palette.tokens();
    let root = UiNode::new("terrain.brush.cursor", UiNodeKind::Overlay)
        .with_class("terrain-brush-cursor")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Start,
            gap: 0.0,
            padding: UiSpacing::same(0.0),
            overflow: raf_ui::UiOverflow::Visible,
            ..UiLayout::fill(UiFlow::None)
        })
        .with_style(UiStyle {
            fill: [0, 0, 0, 0],
            border: [0, 0, 0, 0],
            border_width: 0.0,
            text: tokens.text,
            radius: 0.0,
            opacity: 1.0,
        });
    let Some(cursor) = cursor.filter(|cursor| cursor.is_drawable()) else {
        return root;
    };
    let color = if cursor.off_region {
        palette.tokens().warning
    } else if cursor.stamp_preset.is_some() {
        palette.tokens().focus
    } else {
        tool_color(palette, cursor.tool)
    };
    if cursor.has_surface_footprint() {
        return build_surface_cursor(palette, cursor, language, color, root);
    }
    // The brush is radial, so the footprint is a circle. Keep it readable even
    // when the camera is far away, and draw the falloff and center so the
    // author can judge what the next dab will affect.
    let diameter = (cursor.outer_radius_px * 2.0).max(18.0);
    let inner = (cursor.inner_radius_px * 2.0)
        .max(8.0)
        .min((diameter - 4.0).max(4.0));
    let label = if cursor.off_region {
        t("terrain.cursor.no_target", language).to_string()
    } else {
        format!("{:.2} m", cursor.radius_m * 2.0)
    };
    let label_height = 18.0;
    let group_width = diameter.max(72.0).max(label.chars().count() as f32 * 7.0 + 16.0);
    let group_height = diameter + label_height + 6.0;
    let left = cursor.center[0] - group_width * 0.5;
    let top = cursor.center[1] - diameter * 0.5;
    let inner_left = (diameter - inner) * 0.5;
    let dot = 4.0;
    let dot_left = (diameter - dot) * 0.5;
    let mut ring_stack = UiNode::new("terrain.brush.cursor.rings", UiNodeKind::Panel)
        .with_layout(UiLayout::fixed(diameter, diameter))
        .with_style(UiStyle {
            fill: [color[0], color[1], color[2], 22],
            border: [8, 10, 14, 210],
            border_width: 3.0,
            text: color,
            radius: diameter * 0.5,
            opacity: 0.98,
        });
    ring_stack = ring_stack.with_child(
        UiNode::new("terrain.brush.cursor.ring", UiNodeKind::Panel)
            .with_layout(UiLayout::absolute(UiRect::new(
                1.5,
                1.5,
                (diameter - 3.0).max(1.0),
                (diameter - 3.0).max(1.0),
            )))
            .with_style(UiStyle {
                fill: [0, 0, 0, 0],
                border: color,
                border_width: 1.5,
                text: color,
                radius: (diameter - 3.0).max(1.0) * 0.5,
                opacity: 0.95,
            }),
    );
    ring_stack = ring_stack.with_child(
        UiNode::new("terrain.brush.cursor.falloff", UiNodeKind::Panel)
            .with_layout(UiLayout::absolute(UiRect::new(
                inner_left,
                inner_left,
                inner,
                inner,
            )))
            .with_style(UiStyle {
                fill: [color[0], color[1], color[2], 12],
                border: [color[0], color[1], color[2], 150],
                border_width: 1.0,
                text: color,
                radius: inner * 0.5,
                opacity: 0.9,
            }),
    );
    ring_stack = ring_stack.with_child(
        UiNode::new("terrain.brush.cursor.center", UiNodeKind::Panel)
            .with_layout(UiLayout::absolute(UiRect::new(
                dot_left,
                dot_left,
                dot,
                dot,
            )))
            .with_style(UiStyle {
                fill: [255, 255, 255, 235],
                border: [8, 10, 14, 220],
                border_width: 1.0,
                text: color,
                radius: dot * 0.5,
                opacity: 1.0,
            }),
    );
    let mut group = UiNode::new("terrain.brush.cursor.group", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Center,
            justify_content: raf_ui::UiJustify::Start,
            gap: 4.0,
            padding: UiSpacing::same(0.0),
            overflow: raf_ui::UiOverflow::Visible,
            ..UiLayout::absolute(UiRect::new(left, top, group_width, group_height))
        })
        .with_style(UiStyle {
            fill: [0, 0, 0, 0],
            border: [0, 0, 0, 0],
            border_width: 0.0,
            text: color,
            radius: 0.0,
            opacity: 1.0,
        });
    group = group.with_child(ring_stack);
    let mut chip = UiNode::new("terrain.brush.cursor.label.chip", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            justify_content: raf_ui::UiJustify::Center,
            gap: 0.0,
            padding: UiSpacing::xy(7.0, 2.0),
            ..UiLayout::fit_content()
        })
        .with_style(UiStyle {
            fill: [10, 12, 16, 220],
            border: [color[0], color[1], color[2], 140],
            border_width: 1.0,
            text: color,
            radius: 5.0,
            opacity: 1.0,
        });
    chip = chip.with_child(
        UiNode::new("terrain.brush.cursor.label", UiNodeKind::Label)
            .with_text_value(label)
            .with_text_style(UiTextStyle::body(color))
            .with_layout(UiLayout::fit_content())
            .with_tooltip_value(format!(
                "{} \u{2014} {:.2} m",
                t("terrain.brush.size", language),
                cursor.radius_m * 2.0
            )),
    );
    group = group.with_child(chip);
    root.with_child(group)
}

/// Builds the surface-following cursor.
///
/// The ring is a dotted polyline sampled from the real height field. Dots are
/// interpolated in screen space between angular samples so the outline stays
/// continuous on steep slopes without a filled screen-space disc.
fn build_surface_cursor(
    palette: StudioUiPalette,
    cursor: &TerrainBrushCursor,
    language: Language,
    color: [u8; 4],
    mut root: UiNode,
) -> UiNode {
    let tokens = palette.tokens();
    let mut min_y = f32::INFINITY;
    for (index, point) in cursor.outer_footprint().iter().enumerate() {
        let next = cursor.outer_footprint()
            [(index + 1) % cursor.outer_footprint().len().max(1)];
        let dx = next[0] - point[0];
        let dy = next[1] - point[1];
        let distance = (dx * dx + dy * dy).sqrt();
        let steps = ((distance / 4.5).ceil() as usize).clamp(1, 10);
        for step in 0..steps {
            let t = step as f32 / steps as f32;
            let x = point[0] + dx * t;
            let y = point[1] + dy * t;
            min_y = min_y.min(y);
            root = root.with_child(cursor_dot(
                format!("terrain.brush.cursor.footprint.{index}.{step}"),
                [x, y],
                4.4,
                color,
            ));
        }
    }
    for (index, point) in cursor.inner_footprint().iter().enumerate() {
        let next = cursor.inner_footprint()
            [(index + 1) % cursor.inner_footprint().len().max(1)];
        let dx = next[0] - point[0];
        let dy = next[1] - point[1];
        let distance = (dx * dx + dy * dy).sqrt();
        let steps = ((distance / 6.0).ceil() as usize).clamp(1, 6);
        for step in 0..steps {
            let t = step as f32 / steps as f32;
            root = root.with_child(cursor_dot(
                format!("terrain.brush.cursor.falloff.{index}.{step}"),
                [point[0] + dx * t, point[1] + dy * t],
                2.7,
                [color[0], color[1], color[2], 195],
            ));
        }
    }
    root = root.with_child(cursor_dot(
        "terrain.brush.cursor.center".to_string(),
        cursor.center,
        4.0,
        [255, 255, 255, 235],
    ));
    let preset_label = cursor.stamp_preset.map(|preset| {
        let key = format!("terrain.preset.{preset}");
        t(&key, language).to_string()
    });
    let mut label = preset_label
        .map(|preset| format!("{preset} \u{00b7} {:.1} m", cursor.radius_m * 2.0))
        .unwrap_or_else(|| format!("{:.2} m", cursor.radius_m * 2.0));
    if cursor.off_region {
        label.push_str(&format!(
            " \u{00b7} {}",
            t("terrain.cursor.outside_region", language)
        ));
    }
    let label_width = (label.chars().count() as f32 * 7.0 + 16.0).clamp(54.0, 260.0);
    let label_left = (cursor.center[0] - label_width * 0.5).max(2.0);
    let label_top = if min_y.is_finite() {
        (min_y - 24.0).max(2.0)
    } else {
        (cursor.center[1] - 24.0).max(2.0)
    };
    let mut chip = UiNode::new("terrain.brush.cursor.label.chip", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            justify_content: raf_ui::UiJustify::Center,
            gap: 0.0,
            padding: UiSpacing::xy(7.0, 2.0),
            ..UiLayout::absolute(UiRect::new(label_left, label_top, label_width, 18.0))
        })
        .with_style(UiStyle {
            fill: [10, 12, 16, 220],
            border: [color[0], color[1], color[2], 140],
            border_width: 1.0,
            text: color,
            radius: 5.0,
            opacity: 1.0,
        });
    chip = chip.with_child(
        UiNode::new("terrain.brush.cursor.label", UiNodeKind::Label)
            .with_text_value(label.clone())
            .with_text_style(UiTextStyle::body(color))
            .with_text_overflow(raf_ui::UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fit_content().fill_width())
            .with_tooltip_value(label),
    );
    root = root.with_child(chip);
    let _ = tokens;
    root
}

fn cursor_dot(
    id: String,
    center: [f32; 2],
    size: f32,
    color: [u8; 4],
) -> UiNode {
    UiNode::new(id, UiNodeKind::Panel)
        .with_layout(UiLayout::absolute(UiRect::new(
            center[0] - size * 0.5,
            center[1] - size * 0.5,
            size,
            size,
        )))
        .with_style(UiStyle {
            fill: color,
            border: [8, 10, 14, 200],
            border_width: 0.5,
            text: color,
            radius: size * 0.5,
            opacity: 1.0,
        })
}

/// Color used by the cursor and by the active tool state.
pub fn tool_color(palette: StudioUiPalette, tool: TerrainTool) -> [u8; 4] {
    let tokens = palette.tokens();
    match tool {
        TerrainTool::Select => tokens.text_muted,
        TerrainTool::Raise | TerrainTool::Lower => tokens.accent,
        TerrainTool::Smooth
        | TerrainTool::Flatten
        | TerrainTool::Noise
        | TerrainTool::Erosion
        | TerrainTool::Terrace => tokens.focus,
        TerrainTool::PaintLayer => tokens.positive,
        TerrainTool::Measure | TerrainTool::Region => tokens.warning,
    }
}
