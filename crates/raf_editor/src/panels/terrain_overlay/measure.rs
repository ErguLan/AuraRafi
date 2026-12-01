//! Measurement overlay for the Terrain Measure tool.
//!
//! Both markers are screen projections of real `terrain.raycast` hits. The
//! label reports the derived distance and delta; it never invents a hit when
//! the ray missed.

use raf_core::i18n::t;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiFlow, UiLayout, UiNode, UiNodeKind, UiSpacing, UiStyle,
};
use raf_ui::{UiRect, UiTextStyle};

use super::TerrainOverlayState;

const MEASURE_DOT_SPACING: f32 = 10.0;
const MEASURE_DOT_BUDGET: usize = 160;

/// Builds the measure markers, the connecting line and the readout.
pub fn build_measure_overlay(palette: StudioUiPalette, state: &TerrainOverlayState) -> UiNode {
    let tokens = palette.tokens();
    let color = tokens.warning;
    let mut root = UiNode::new("terrain.measure.overlay", UiNodeKind::Overlay)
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
    if !state.measure.is_drawable() {
        return root;
    }
    if let Some(error) = state.measure.error.as_deref() {
        root = root.with_child(
            UiNode::new("terrain.measure.overlay.error", UiNodeKind::Label)
                .with_text_value(error.to_string())
                .with_text_style(UiTextStyle::body(tokens.danger))
                .with_layout(UiLayout::absolute(UiRect::new(18.0, 64.0, 420.0, 40.0))),
        );
    }
    let points = &state.measure.points;
    if points.len() == 2 {
        for (index, dot) in dotted_segment(points[0], points[1]).into_iter().enumerate() {
            root = root.with_child(
                UiNode::new(
                    format!("terrain.measure.overlay.segment.{index}"),
                    UiNodeKind::Panel,
                )
                .with_layout(UiLayout::absolute(UiRect::new(
                    dot[0] - 1.5,
                    dot[1] - 1.5,
                    3.0,
                    3.0,
                )))
                .with_style(UiStyle {
                    fill: color,
                    border: [0, 0, 0, 0],
                    border_width: 0.0,
                    text: color,
                    radius: 1.5,
                    opacity: 0.85,
                }),
            );
        }
    }
    for (index, point) in points.iter().enumerate() {
        root = root.with_child(
            UiNode::new(
                format!("terrain.measure.overlay.marker.{index}"),
                UiNodeKind::Panel,
            )
            .with_layout(UiLayout::absolute(UiRect::new(
                point[0] - 4.0,
                point[1] - 4.0,
                8.0,
                8.0,
            )))
            .with_style(UiStyle {
                fill: color,
                border: tokens.text,
                border_width: 1.0,
                text: color,
                radius: 4.0,
                opacity: 1.0,
            }),
        );
    }
    if let (Some(report), Some(last)) = (state.measure.report.as_ref(), points.last()) {
        let mut readout = UiNode::new("terrain.measure.overlay.readout", UiNodeKind::Panel)
            .with_layout(UiLayout {
                flow: UiFlow::Column,
                align_items: UiAlign::Start,
                gap: 1.0,
                padding: UiSpacing::xy(6.0, 4.0),
                ..UiLayout::absolute(UiRect::new(
                    (last[0] + 12.0).min(state.viewport[0] - 190.0).max(8.0),
                    last[1] + 10.0,
                    182.0,
                    50.0,
                ))
            })
            .with_style(UiStyle {
                fill: tokens.surface_raised,
                border: tokens.warning,
                border_width: 1.0,
                text: tokens.text,
                radius: 4.0,
                opacity: 0.96,
            });
        readout = readout.with_child(readout_line(
            palette,
            "terrain.measure.overlay.distance",
            format!(
                "{}: {:.2} m",
                t("terrain.measure.distance", state.language),
                report.distance_m
            ),
        ));
        readout = readout.with_child(readout_line(
            palette,
            "terrain.measure.overlay.delta",
            format!(
                "{}: {:.2}, {:.2}, {:.2} m",
                t("terrain.measure.delta", state.language),
                report.delta_m[0],
                report.delta_m[1],
                report.delta_m[2]
            ),
        ));
        root = root.with_child(readout);
    }
    root
}

fn readout_line(palette: StudioUiPalette, id: &str, text: String) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_value(text)
        .with_text_style(UiTextStyle::body(palette.tokens().text))
        .with_layout(UiLayout::fixed(0.0, 18.0).fill_width())
}

fn dotted_segment(start: [f32; 2], end: [f32; 2]) -> Vec<[f32; 2]> {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let length = (dx * dx + dy * dy).sqrt();
    if !length.is_finite() || length <= MEASURE_DOT_SPACING {
        return Vec::new();
    }
    let steps = ((length / MEASURE_DOT_SPACING).floor() as usize).min(MEASURE_DOT_BUDGET);
    (1..steps)
        .map(|step| {
            let amount = step as f32 / steps as f32;
            [start[0] + dx * amount, start[1] + dy * amount]
        })
        .filter(|point| point[0].is_finite() && point[1].is_finite())
        .collect()
}
