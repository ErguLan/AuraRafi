//! Terrain root and region rows for the Terrain panel.
//!
//! The scene owns the Terrain Root and its region children. This module only
//! renders the rows: the root is never deletable through the generic node
//! deletion, the regions carry their visibility and lock state, and a double
//! click enters the sculpt session.
//!
//! Integration point: the rows are projected from the scene terrain nodes and
//! the region records published by the terrain manifest. Chunk nodes are never
//! listed.

use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiIcon, UiIconId, UiLayout,
    UiNode, UiNodeKind, UiSizeMode, UiSpacing, UiStyle, UiTextOverflow, UiTextStyle,
};

/// One terrain row projected for the panel.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainHierarchyRow {
    /// Scene node identity of the row.
    pub node_id: String,
    /// Display name of the row.
    pub name: String,
    /// True for the Terrain Root.
    pub is_root: bool,
    /// Region children of this row.
    pub regions: Vec<TerrainHierarchyRegion>,
    /// True when the row is visible in the viewport.
    pub visible: bool,
    /// True when the row is locked.
    pub locked: bool,
}

/// One region child projected for the panel.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainHierarchyRegion {
    pub id: String,
    pub name: String,
    pub visible: bool,
    pub locked: bool,
}

/// Builds the terrain hierarchy block.
pub fn build_terrain_hierarchy(
    palette: StudioUiPalette,
    rows: &[TerrainHierarchyRow],
    selected: Option<&str>,
) -> UiNode {
    let tokens = palette.tokens();
    let mut block = UiNode::new("terrain.hierarchy", UiNodeKind::Panel).with_layout(UiLayout {
        flow: UiFlow::Column,
        align_items: UiAlign::Stretch,
        gap: 2.0,
        ..UiLayout::fit_content().fill_width()
    });
    if rows.is_empty() {
        return block.with_child(
            UiNode::new("terrain.hierarchy.empty", UiNodeKind::Label)
                .with_text_key("terrain.hierarchy.empty")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 20.0).fill_width()),
        );
    }
    for entry in rows {
        block = block.with_child(root_row(
            palette,
            entry,
            selected == Some(entry.node_id.as_str()),
        ));
        for region in &entry.regions {
            block = block.with_child(region_row(palette, region));
        }
    }
    block
}

fn root_row(palette: StudioUiPalette, entry: &TerrainHierarchyRow, selected: bool) -> UiNode {
    let tokens = palette.tokens();
    let mut line = UiNode::new(
        format!("terrain.hierarchy.root.{}", entry.node_id),
        UiNodeKind::Button,
    )
    .with_class(if selected {
        "terrain-row terrain-row-selected"
    } else {
        "terrain-row"
    })
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 6.0,
        padding: UiSpacing::xy(6.0, 2.0),
        ..UiLayout::fixed(0.0, 26.0).with_width_mode(UiSizeMode::Fill)
    })
    .with_style(UiStyle {
        fill: if selected {
            tokens.selection
        } else {
            [0, 0, 0, 0]
        },
        border: if selected {
            tokens.accent
        } else {
            [0, 0, 0, 0]
        },
        border_width: if selected { 1.0 } else { 0.0 },
        text: if selected {
            tokens.text
        } else {
            tokens.text_muted
        },
        radius: 4.0,
        opacity: 1.0,
    })
    .with_tooltip_key("terrain.hierarchy.root_hint")
    .with_accessibility_label_key("terrain.hierarchy.root")
    .with_accessibility_selected(selected)
    .focusable()
    .with_event(UiEventBinding::command(
        UiEventKind::Click,
        format!("terrain.panel.select.{}", entry.node_id),
    ))
    .with_event(UiEventBinding::command(
        UiEventKind::DoubleClick,
        format!("terrain.panel.sculpt.{}", entry.node_id),
    ));
    line = line.with_child(
        UiNode::new(
            format!("terrain.hierarchy.root.icon.{}", entry.node_id),
            UiNodeKind::Label,
        )
        .with_icon(UiIcon::new(UiIconId::Grid).with_tint(tokens.accent))
        .with_layout(UiLayout::fixed(16.0, 16.0)),
    );
    line = line.with_child(
        UiNode::new(
            format!("terrain.hierarchy.root.name.{}", entry.node_id),
            UiNodeKind::Label,
        )
        .with_text_value(entry.name.clone())
        .with_text_style(UiTextStyle::button(tokens.text))
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_layout(UiLayout::fixed(0.0, 20.0).fill_width().grow(1.0)),
    );
    line = line.with_child(
        UiNode::new(
            format!("terrain.hierarchy.root.badge.{}", entry.node_id),
            UiNodeKind::Label,
        )
        .with_text_key("terrain.hierarchy.root_badge")
        .with_text_style(UiTextStyle::body(tokens.text_muted))
        .with_layout(UiLayout::fit_content()),
    );
    line
}

fn region_row(palette: StudioUiPalette, region: &TerrainHierarchyRegion) -> UiNode {
    let tokens = palette.tokens();
    let mut line = UiNode::new(
        format!("terrain.hierarchy.region.{}", region.id),
        UiNodeKind::Panel,
    )
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 6.0,
        padding: UiSpacing::xy(6.0, 2.0),
        ..UiLayout::fixed(0.0, 24.0).with_width_mode(UiSizeMode::Fill)
    })
    .with_style(UiStyle {
        fill: [0, 0, 0, 0],
        border: [0, 0, 0, 0],
        border_width: 0.0,
        text: tokens.text_muted,
        radius: 3.0,
        opacity: 1.0,
    });
    line = line.with_child(
        UiNode::new(
            format!("terrain.hierarchy.region.icon.{}", region.id),
            UiNodeKind::Label,
        )
        .with_icon(UiIcon::new(UiIconId::Frame).with_tint(tokens.text_muted))
        .with_layout(UiLayout::fixed(14.0, 14.0)),
    );
    line = line.with_child(
        UiNode::new(
            format!("terrain.hierarchy.region.name.{}", region.id),
            UiNodeKind::Label,
        )
        .with_text_value(region.name.clone())
        .with_text_style(UiTextStyle::body(tokens.text_muted))
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_layout(UiLayout::fixed(0.0, 18.0).fill_width().grow(1.0)),
    );
    line = line.with_child(
        UiNode::new(
            format!("terrain.hierarchy.region.visibility.{}", region.id),
            UiNodeKind::Label,
        )
        .with_icon(
            UiIcon::new(if region.visible {
                UiIconId::Eye
            } else {
                UiIconId::EyeOff
            })
            .with_tint(tokens.text_muted),
        )
        .with_layout(UiLayout::fixed(14.0, 14.0)),
    );
    if region.locked {
        line = line.with_child(
            UiNode::new(
                format!("terrain.hierarchy.region.lock.{}", region.id),
                UiNodeKind::Label,
            )
            .with_icon(UiIcon::new(UiIconId::Lock).with_tint(tokens.text_muted))
            .with_layout(UiLayout::fixed(14.0, 14.0)),
        );
    }
    line
}
