//! Contextual vertical tool shelf for the Terrain workspace.
//!
//! Every terrain tool is present in the shelf and every entry has a real
//! command behind it.

use raf_core::i18n::t;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiFlow, UiLayout, UiNode, UiNodeKind, UiSpacing, UiStyle,
};
use raf_ui::{
    UiEventBinding, UiEventKind, UiImage, UiImageFit, UiImageOptions, UiImageSource, UiJustify,
    UiOverflow, UiRect,
};

use crate::terrain_workspace::{TerrainTool, TerrainToolGroup};

use super::{TerrainOverlayState, TERRAIN_TOOL_SHELF_OFFSET_X, TERRAIN_TOOL_SHELF_OFFSET_Y};

/// Width of the shelf, in logical pixels.
pub const TERRAIN_TOOL_SHELF_WIDTH: f32 = 38.0;

/// Height of one tool button, in logical pixels.
pub const TERRAIN_TOOL_SHELF_BUTTON: f32 = 30.0;

/// Size of the tool glyph, in logical pixels.
pub const TERRAIN_TOOL_SHELF_ICON: f32 = 18.0;

/// Locale keys used by the tool shelf.
pub const TERRAIN_TOOL_SHELF_LOCALE_KEYS: &[&str] = &[
    "terrain.tool.select",
    "terrain.tool.raise",
    "terrain.tool.lower",
    "terrain.tool.smooth",
    "terrain.tool.flatten",
    "terrain.tool.noise",
    "terrain.tool.erosion",
    "terrain.tool.terrace",
    "terrain.tool.paint_layer",
    "terrain.tool.region",
    "terrain.tool.delete",
    "terrain.tool.measure",
    "terrain.tool.desc.select",
    "terrain.tool.desc.raise",
    "terrain.tool.desc.lower",
    "terrain.tool.desc.smooth",
    "terrain.tool.desc.flatten",
    "terrain.tool.desc.noise",
    "terrain.tool.desc.erosion",
    "terrain.tool.desc.terrace",
    "terrain.tool.desc.paint_layer",
    "terrain.tool.desc.region",
    "terrain.tool.desc.delete",
    "terrain.tool.desc.measure",
];

/// Builds the vertical tool shelf.
pub fn build_tool_shelf(palette: StudioUiPalette, state: &TerrainOverlayState) -> UiNode {
    let tokens = palette.tokens();
    let mut shelf = UiNode::new("terrain.tool.shelf", UiNodeKind::Toolbar)
        .with_class("terrain-tool-shelf")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Center,
            gap: 2.0,
            padding: UiSpacing::xy(3.0, 4.0),
            overflow: UiOverflow::Visible,
            ..UiLayout::absolute(UiRect::new(
                TERRAIN_TOOL_SHELF_OFFSET_X,
                TERRAIN_TOOL_SHELF_OFFSET_Y,
                TERRAIN_TOOL_SHELF_WIDTH,
                shelf_height(state),
            ))
        })
        .with_style(UiStyle {
            fill: tokens.surface_raised,
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: 5.0,
            opacity: 1.0,
        });

    let mut previous_group: Option<TerrainToolGroup> = None;
    for tool in TerrainTool::ALL {
        let group = tool.group();
        if previous_group.is_some_and(|previous| previous != group) {
            shelf = shelf.with_child(separator(palette));
        }
        previous_group = Some(group);
        shelf = shelf.with_child(tool_button(palette, state, tool));
    }
    shelf
}

fn shelf_height(state: &TerrainOverlayState) -> f32 {
    let available = (state.viewport[1] - TERRAIN_TOOL_SHELF_OFFSET_Y - 16.0).max(120.0);
    let natural = TerrainTool::ALL.len() as f32 * (TERRAIN_TOOL_SHELF_BUTTON + 2.0)
        + TerrainToolGroup::ALL.len() as f32 * 7.0;
    natural.min(available)
}

fn tool_button(palette: StudioUiPalette, state: &TerrainOverlayState, tool: TerrainTool) -> UiNode {
    let tokens = palette.tokens();
    let active = state.tool == tool;
    let tint = if active {
        tokens.accent
    } else {
        tokens.text_muted
    };
    let button = UiNode::new(
        format!("terrain.tool.button.{}", tool.slug()),
        UiNodeKind::Button,
    )
    .with_class(if active {
        "terrain-tool terrain-tool-active"
    } else {
        "terrain-tool"
    })
    .with_layout(UiLayout {
        flow: UiFlow::Column,
        align_items: UiAlign::Center,
        justify_content: UiJustify::Center,
        gap: 0.0,
        padding: UiSpacing::same(0.0),
        ..UiLayout::fixed(TERRAIN_TOOL_SHELF_WIDTH - 8.0, TERRAIN_TOOL_SHELF_BUTTON)
    })
    .with_style(UiStyle {
        fill: if active {
            tokens.selection
        } else {
            [0, 0, 0, 0]
        },
        border: if active { tokens.accent } else { [0, 0, 0, 0] },
        border_width: if active { 1.0 } else { 0.0 },
        text: tint,
        radius: 4.0,
        opacity: 1.0,
    })
    .with_accessibility_label_key(tool.label_key())
    .with_accessibility_description_key(tool.description_key())
    .with_accessibility_selected(active)
    .with_tooltip_value(tooltip_for(tool, state))
    .focusable()
    .with_event(UiEventBinding::command(UiEventKind::Click, tool.command()));
    button.with_child(
        UiNode::image(
            format!("terrain.tool.icon.{}", tool.slug()),
            UiImage {
                source: UiImageSource::new(tool.image_key()),
                fit: UiImageFit::Contain,
                tint: Some(tint),
                options: UiImageOptions {
                    alt_text_key: Some(tool.label_key().to_string()),
                    ..UiImageOptions::default()
                },
            },
        )
        .with_layout(UiLayout::fixed(
            TERRAIN_TOOL_SHELF_ICON,
            TERRAIN_TOOL_SHELF_ICON,
        )),
    )
}

fn tooltip_for(tool: TerrainTool, state: &TerrainOverlayState) -> String {
    format!(
        "{} \u{2014} {}",
        t(tool.label_key(), state.language),
        t(tool.description_key(), state.language)
    )
}

fn separator(palette: StudioUiPalette) -> UiNode {
    UiNode::new("terrain.tool.separator", UiNodeKind::Separator)
        .with_layout(UiLayout::fixed(TERRAIN_TOOL_SHELF_WIDTH - 14.0, 1.0))
        .with_style(UiStyle {
            fill: palette.tokens().border,
            border: [0, 0, 0, 0],
            border_width: 0.0,
            text: palette.tokens().text,
            radius: 0.0,
            opacity: 0.7,
        })
}
