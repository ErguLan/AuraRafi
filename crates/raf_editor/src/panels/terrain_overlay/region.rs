//! Region capture polyline for the Terrain viewport overlay.
//!
//! The points are screen projections of terrain-local points returned by
//! `terrain.raycast`. The overlay only draws them; the split itself goes
//! through `terrain.region.split` with the captured `[x,z]` pairs.

use raf_core::i18n::t;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiFlow, UiLayout, UiNode, UiNodeKind, UiSpacing, UiStyle,
};
use raf_ui::{UiRect, UiTextStyle};

use super::TerrainOverlayState;

/// Spacing between dots of the captured polyline, in logical pixels.
const POLYLINE_DOT_SPACING: f32 = 9.0;

/// Largest number of dots one segment contributes.
const POLYLINE_DOT_BUDGET: usize = 160;

/// Largest number of dots the whole captured polyline contributes.
const POLYLINE_TOTAL_DOT_BUDGET: usize = 720;

/// Builds the polyline overlay for the captured region points.
pub fn build_region_overlay(palette: StudioUiPalette, state: &TerrainOverlayState) -> UiNode {
    let tokens = palette.tokens();
    let color = tokens.warning;
    let mut root = UiNode::new("terrain.region.overlay", UiNodeKind::Overlay)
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
            text: color,
            radius: 0.0,
            opacity: 1.0,
        });
    if !state.region.is_drawable() {
        return root;
    }
    let points = &state.region.points;
    let mut dots_drawn = 0usize;
    for (index, pair) in points.windows(2).enumerate() {
        if dots_drawn >= POLYLINE_TOTAL_DOT_BUDGET {
            break;
        }
        for (dot_index, dot) in dotted_segment(pair[0], pair[1]).into_iter().enumerate() {
            if dots_drawn >= POLYLINE_TOTAL_DOT_BUDGET {
                break;
            }
            dots_drawn += 1;
            root = root.with_child(dot_node(
                palette,
                format!("terrain.region.overlay.segment.{index}.{dot_index}"),
                dot,
                3.0,
                color,
            ));
        }
    }
    if points.len() >= 3 && dots_drawn < POLYLINE_TOTAL_DOT_BUDGET {
        for (dot_index, dot) in dotted_segment(points[points.len() - 1], points[0])
            .into_iter()
            .enumerate()
        {
            if dots_drawn >= POLYLINE_TOTAL_DOT_BUDGET {
                break;
            }
            dots_drawn += 1;
            root = root.with_child(dot_node(
                palette,
                format!("terrain.region.overlay.close.{dot_index}"),
                dot,
                3.0,
                color,
            ));
        }
    }
    for (index, point) in points.iter().enumerate() {
        let size = if index == 0 { 9.0 } else { 7.0 };
        root = root.with_child(
            UiNode::new(
                format!("terrain.region.overlay.vertex.{index}"),
                UiNodeKind::Panel,
            )
            .with_layout(UiLayout::absolute(UiRect::new(
                point[0] - size * 0.5,
                point[1] - size * 0.5,
                size,
                size,
            )))
            .with_style(UiStyle {
                fill: if index == 0 { color } else { [0, 0, 0, 0] },
                border: color,
                border_width: 1.5,
                text: color,
                radius: size * 0.5,
                opacity: 1.0,
            }),
        );
    }
    if let Some(first) = points.first() {
        root = root.with_child(
            UiNode::new("terrain.region.overlay.count", UiNodeKind::Label)
                .with_text_value(format!(
                    "{}: {}",
                    t("terrain.region.points", state.language),
                    points.len()
                ))
                .with_text_style(UiTextStyle::body(color))
                .with_layout(UiLayout::absolute(UiRect::new(
                    first[0] + 12.0,
                    first[1] - 20.0,
                    140.0,
                    18.0,
                )))
                .with_tooltip_key("terrain.region.points_hint"),
        );
    }
    root
}

/// Samples a dotted segment between two screen points.
fn dotted_segment(start: [f32; 2], end: [f32; 2]) -> Vec<[f32; 2]> {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let length = (dx * dx + dy * dy).sqrt();
    if !length.is_finite() || length <= POLYLINE_DOT_SPACING {
        return Vec::new();
    }
    let steps = ((length / POLYLINE_DOT_SPACING).floor() as usize).min(POLYLINE_DOT_BUDGET);
    (1..steps)
        .map(|step| {
            let amount = step as f32 / steps as f32;
            [start[0] + dx * amount, start[1] + dy * amount]
        })
        .filter(|point| point[0].is_finite() && point[1].is_finite())
        .collect()
}

fn dot_node(
    palette: StudioUiPalette,
    id: String,
    point: [f32; 2],
    size: f32,
    color: [u8; 4],
) -> UiNode {
    let _ = palette;
    UiNode::new(id, UiNodeKind::Panel)
        .with_layout(UiLayout::absolute(UiRect::new(
            point[0] - size * 0.5,
            point[1] - size * 0.5,
            size,
            size,
        )))
        .with_style(UiStyle {
            fill: color,
            border: [0, 0, 0, 0],
            border_width: 0.0,
            text: color,
            radius: size * 0.5,
            opacity: 0.8,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotted_segments_respect_the_budget() {
        let dots = dotted_segment([0.0, 0.0], [10_000.0, 0.0]);
        assert_eq!(dots.len() + 1, POLYLINE_DOT_BUDGET);
    }
}
