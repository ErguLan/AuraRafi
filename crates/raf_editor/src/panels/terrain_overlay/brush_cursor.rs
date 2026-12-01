//! Brush cursor for the Terrain viewport overlay.
//!
//! The cursor shows the real brush footprint over the terrain: an outer ring
//! for the radius, an inner ring for the falloff, the tool color and the
//! radius label. The rings are aligned to the terrain normal when the preview
//! reports one.

use raf_core::i18n::t;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiFlow, UiLayout, UiNode, UiNodeKind, UiSpacing, UiStyle,
};
use raf_ui::{UiRect, UiTextStyle};

use crate::terrain_workspace::TerrainTool;

use super::TerrainOverlayState;

/// Builds the brush cursor.
pub fn build_brush_cursor(palette: StudioUiPalette, state: &TerrainOverlayState) -> UiNode {
    let tokens = palette.tokens();
    let root = UiNode::new("terrain.brush.cursor", UiNodeKind::Overlay)
        .with_class("terrain-brush-cursor")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Start,
            gap: 0.0,
            padding: UiSpacing::same(0.0),
            overflow: raf_ui::UiOverflow::Visible,
            ..UiLayout::absolute(UiRect::new(0.0, 0.0, 1.0, 1.0))
        })
        .with_style(UiStyle {
            fill: [0, 0, 0, 0],
            border: [0, 0, 0, 0],
            border_width: 0.0,
            text: tokens.text,
            radius: 0.0,
            opacity: 1.0,
        });
    let Some(cursor) = state.cursor.as_ref().filter(|cursor| cursor.is_drawable()) else {
        return root;
    };
    let color = tool_color(palette, cursor.tool);
    let diameter = cursor.outer_radius_px * 2.0;
    let inner = cursor.inner_radius_px * 2.0;
    let mut rings = UiNode::new("terrain.brush.cursor.rings", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Center,
            justify_content: raf_ui::UiJustify::Center,
            gap: 0.0,
            padding: UiSpacing::same(0.0),
            ..UiLayout::fixed(diameter, diameter)
        })
        .with_style(UiStyle {
            fill: [0, 0, 0, 0],
            border: color,
            border_width: 1.5,
            text: color,
            radius: diameter * 0.5,
            opacity: 0.95,
        });
    rings = rings.with_child(
        UiNode::new("terrain.brush.cursor.falloff", UiNodeKind::Panel)
            .with_layout(UiLayout::fixed(inner, inner))
            .with_style(UiStyle {
                fill: [0, 0, 0, 0],
                border: color,
                border_width: 1.0,
                text: color,
                radius: inner * 0.5,
                opacity: 0.55,
            }),
    );
    let mut group = UiNode::new("terrain.brush.cursor.group", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Center,
            justify_content: raf_ui::UiJustify::Center,
            gap: 2.0,
            padding: UiSpacing::same(0.0),
            ..UiLayout::absolute(UiRect::new(
                cursor.center[0] - diameter * 0.5,
                cursor.center[1] - diameter * 0.5,
                diameter,
                diameter,
            ))
        })
        .with_style(UiStyle {
            fill: [0, 0, 0, 0],
            border: [0, 0, 0, 0],
            border_width: 0.0,
            text: color,
            radius: 0.0,
            opacity: 1.0,
        });
    group = group.with_child(rings);
    group = group.with_child(
        UiNode::new("terrain.brush.cursor.label", UiNodeKind::Label)
            .with_text_value(format!("{:.2} m", cursor.radius_m))
            .with_text_style(UiTextStyle::body(color))
            .with_layout(UiLayout::fit_content())
            .with_tooltip_value(format!(
                "{} \u{2014} {:.2} m",
                t("terrain.brush.size", state.language),
                cursor.radius_m
            )),
    );
    root.with_child(group)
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
