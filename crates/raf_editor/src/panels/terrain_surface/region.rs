//! Region tool surface for the Terrain Region section.
//!
//! The bounds fields are the Agent and CLI contract: an automated run can
//! type the region bounds without touching the viewport. The confirmed region
//! records always come from the terrain manifest.

use raf_core::config::Language;
use raf_core::i18n::t;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiLayout, UiNode, UiNodeKind,
    UiTextOverflow, UiTextStyle,
};

use crate::terrain_authoring::TerrainRegionView;
use crate::terrain_workspace::{TerrainRegionDraft, TerrainRegionShapeKind};

use super::widgets::{action_button, note_line, number_field, row, section_title, stat_line};

/// Builds the region tool body.
pub fn build_region_body(
    palette: StudioUiPalette,
    draft: &TerrainRegionDraft,
    regions: &[TerrainRegionView],
    selected: Option<&str>,
    width: f32,
    language: Language,
) -> UiNode {
    let tokens = palette.tokens();
    let mut section = UiNode::new("terrain.region.section", UiNodeKind::Panel).with_layout(
        UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Stretch,
            gap: 5.0,
            ..UiLayout::fit_content().fill_width()
        },
    );

    section = section.with_child(section_title(
        palette,
        "terrain.region.shape.title",
        "terrain.region.shape",
    ));
    let mut shapes = row("terrain.region.shapes", 28.0);
    for shape in TerrainRegionShapeKind::ALL {
        let active = draft.shape() == shape;
        shapes = shapes.with_child(action_button(
            format!("terrain.region.shape.{}", shape.slug()),
            shape.label_key(),
            shape.command(),
            palette,
            active,
            92.0,
        ));
    }
    section = section.with_child(shapes);

    if draft.is_capture_shape() {
        section = section.with_child(stat_line(
            palette,
            "terrain.region.points",
            &format!(
                "{}: {} / {}",
                t("terrain.region.points", language),
                draft.points().len(),
                raf_core::terrain::TERRAIN_MAX_REGION_POLYGON_POINTS
            ),
        ));
        section = section.with_child(note_line(
            palette,
            "terrain.region.points.hint",
            "terrain.region.points_hint",
        ));
        let mut capture = row("terrain.region.points.actions", 28.0);
        capture = capture
            .with_child(action_button(
                "terrain.region.points.apply",
                "terrain.region.points_apply",
                "terrain.panel.region.points.apply",
                palette,
                false,
                120.0,
            ))
            .with_child(action_button(
                "terrain.region.points.cancel",
                "terrain.region.cancel",
                "terrain.panel.region.points.cancel",
                palette,
                false,
                104.0,
            ));
        section = section.with_child(capture);
    } else {
        section = section.with_child(note_line(
            palette,
            "terrain.region.capture_hint",
            "terrain.region.capture_hint",
        ));
    }

    section = section.with_child(section_title(
        palette,
        "terrain.region.bounds.title",
        "terrain.region.bounds",
    ));
    let bounds = draft.bounds();
    let mut bounds_row = row("terrain.region.bounds.row", 44.0);
    bounds_row = bounds_row
        .with_child(number_field(
            palette,
            "terrain.region.min_x",
            "terrain.region.min_x",
            &format!("{:.2}", bounds.min_x),
            82.0,
        ))
        .with_child(number_field(
            palette,
            "terrain.region.min_z",
            "terrain.region.min_z",
            &format!("{:.2}", bounds.min_z),
            82.0,
        ))
        .with_child(number_field(
            palette,
            "terrain.region.max_x",
            "terrain.region.max_x",
            &format!("{:.2}", bounds.max_x),
            82.0,
        ))
        .with_child(number_field(
            palette,
            "terrain.region.max_z",
            "terrain.region.max_z",
            &format!("{:.2}", bounds.max_z),
            82.0,
        ));
    section = section.with_child(bounds_row);
    section = section.with_child(note_line(
        palette,
        "terrain.region.bounds.hint",
        "terrain.region.bounds_hint",
    ));

    let mut actions = row("terrain.region.actions", 28.0);
    actions = actions
        .with_child(action_button(
            "terrain.region.apply",
            "terrain.region.apply",
            "terrain.panel.region.apply",
            palette,
            false,
            86.0,
        ))
        .with_child(action_button(
            "terrain.region.split",
            "terrain.region.split",
            "terrain.panel.region.split",
            palette,
            false,
            80.0,
        ))
        .with_child(action_button(
            "terrain.region.merge",
            "terrain.region.merge",
            "terrain.panel.region.merge",
            palette,
            false,
            80.0,
        ))
        .with_child(action_button(
            "terrain.region.resize",
            "terrain.region.resize",
            "terrain.panel.region.resize",
            palette,
            false,
            80.0,
        ))
        .with_child(action_button(
            "terrain.region.move",
            "terrain.region.move",
            "terrain.panel.region.move",
            palette,
            false,
            80.0,
        ));
    section = section.with_child(actions);

    section = section.with_child(section_title(
        palette,
        "terrain.region.list.title",
        "terrain.region.list",
    ));
    if regions.is_empty() {
        section = section.with_child(note_line(
            palette,
            "terrain.region.list.empty",
            "terrain.region.list.empty",
        ));
        return section;
    }
    for region in regions.iter().take(12) {
        let mut line = row(
            &format!("terrain.region.row.{}", region.id),
            22.0,
        );
        line = line.with_child(
            UiNode::new(
                format!("terrain.region.row.name.{}", region.id),
                UiNodeKind::Button,
            )
            .with_class(if selected == Some(region.id.as_str()) {
                "terrain-layer terrain-layer-active"
            } else {
                "terrain-layer"
            })
            .with_text_value(region.name.clone())
            .with_text_style(UiTextStyle::body(tokens.text))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(0.0, 20.0).fill_width().grow(1.0))
            .with_accessibility_label_key("terrain.region.list")
            .with_accessibility_selected(selected == Some(region.id.as_str()))
            .focusable()
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                format!("terrain.panel.region.select.{}", region.id),
            )),
        );
        line = line.with_child(
            UiNode::new(
                format!("terrain.region.row.bounds.{}", region.id),
                UiNodeKind::Label,
            )
            .with_text_value(format!(
                "{:.0}\u{00d7}{:.0} m",
                region.bounds.width(),
                region.bounds.height()
            ))
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(96.0, 20.0)),
        );
        line = line.with_child(
            UiNode::new(
                format!("terrain.region.row.state.{}", region.id),
                UiNodeKind::Label,
            )
            .with_text_value(if region.locked {
                t("terrain.region.locked", language)
            } else if region.visible {
                t("terrain.region.visible", language)
            } else {
                t("terrain.region.hidden", language)
            })
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(72.0, 20.0)),
        );
        section = section.with_child(line);
    }
    let _ = width;
    section
}
