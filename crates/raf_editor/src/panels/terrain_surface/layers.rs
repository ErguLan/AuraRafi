//! Paint layer stack for the Terrain Paint section.
//!
//! The stack shows the material layers authored by the terrain manifest: the
//! real preview colour, the real material document and the real automatic
//! rules. Layer selection, muting and locking are editor stack state; the
//! paint action itself always goes through the terrain command.

use raf_core::config::Language;
use raf_core::i18n::t;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiIcon, UiIconId, UiLayout,
    UiNode, UiNodeKind, UiStyle, UiTextOverflow, UiTextStyle,
};

use crate::terrain_authoring::{TerrainAutoRuleView, TerrainLayerView};

use super::widgets::{action_button, note_line, row};

/// Height of one layer row, in logical pixels.
pub const TERRAIN_LAYER_ROW_HEIGHT: f32 = 34.0;

/// Editor-side stack state for one material layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerrainLayerStackEntry {
    pub visible: bool,
    pub locked: bool,
}

impl Default for TerrainLayerStackEntry {
    fn default() -> Self {
        Self {
            visible: true,
            locked: false,
        }
    }
}

/// Builds the layer stack.
pub fn build_layer_stack(
    palette: StudioUiPalette,
    layers: &[TerrainLayerView],
    stack: &[TerrainLayerStackEntry],
    active: usize,
    width: f32,
) -> UiNode {
    let tokens = palette.tokens();
    let mut column = UiNode::new("terrain.paint.stack", UiNodeKind::Panel).with_layout(UiLayout {
        flow: UiFlow::Column,
        align_items: UiAlign::Stretch,
        gap: 3.0,
        ..UiLayout::fit_content().fill_width()
    });
    if layers.is_empty() {
        return column.with_child(
            UiNode::new("terrain.paint.stack.empty", UiNodeKind::Label)
                .with_text_key("terrain.brush.no_layers")
                .with_text_style(UiTextStyle::body(tokens.warning))
                .with_layout(UiLayout::fixed(0.0, 20.0).fill_width()),
        );
    }
    for layer in layers {
        let entry = stack.get(layer.index).copied().unwrap_or_default();
        column = column.with_child(layer_row(palette, layer, entry, active == layer.index));
    }
    let _ = width;
    column
}

fn layer_row(
    palette: StudioUiPalette,
    layer: &TerrainLayerView,
    entry: TerrainLayerStackEntry,
    active: bool,
) -> UiNode {
    let tokens = palette.tokens();
    let mut line = row(
        &format!("terrain.paint.layer.{}", layer.index),
        TERRAIN_LAYER_ROW_HEIGHT,
    );
    line = line.with_child(
        UiNode::new(
            format!("terrain.paint.layer.swatch.{}", layer.index),
            UiNodeKind::Panel,
        )
        .with_layout(UiLayout::fixed(22.0, 22.0))
        .with_style(UiStyle {
            fill: layer.preview_color,
            border: if active {
                tokens.accent
            } else {
                tokens.border
            },
            border_width: if active { 1.5 } else { 1.0 },
            text: tokens.text,
            radius: 3.0,
            opacity: if entry.visible { 1.0 } else { 0.4 },
        }),
    );
    let layer_name = UiNode::new(
        format!("terrain.paint.layer.name.{}", layer.index),
        UiNodeKind::Button,
    )
        .with_class(if active {
            "terrain-layer terrain-layer-active"
        } else {
            "terrain-layer"
        })
        .with_layout(UiLayout::fixed(0.0, 24.0).fill_width().grow(1.0))
        .with_text_style(UiTextStyle::button(if active {
            tokens.text
        } else {
            tokens.text_muted
        }))
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_tooltip_value(layer.material.clone())
        .with_accessibility_label_key("terrain.paint.layer")
        .with_accessibility_selected(active)
        .focusable()
        .with_event(UiEventBinding::command(
            UiEventKind::Click,
            format!("terrain.panel.layer.{}", layer.index),
        ));
    line = line.with_child(
        if let Some(key) =
            raf_assets::terrain::surface_palette::starter_layer_translation_key(&layer.material)
        {
            layer_name.with_text_key(key)
        } else {
            layer_name.with_text_value(layer.name.clone())
        },
    );
    line = line.with_child(icon_toggle(
        palette,
        &format!("terrain.paint.layer.visible.{}", layer.index),
        if entry.visible {
            UiIconId::Eye
        } else {
            UiIconId::EyeOff
        },
        "terrain.layer.visible",
        entry.visible,
        format!("terrain.panel.layer.visible.{}", layer.index),
    ));
    line = line.with_child(icon_toggle(
        palette,
        &format!("terrain.paint.layer.lock.{}", layer.index),
        if entry.locked {
            UiIconId::Lock
        } else {
            UiIconId::Unlock
        },
        "terrain.layer.lock",
        entry.locked,
        format!("terrain.panel.layer.lock.{}", layer.index),
    ));
    line
}

fn icon_toggle(
    palette: StudioUiPalette,
    id: &str,
    icon: UiIconId,
    label_key: &str,
    active: bool,
    command: String,
) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new(id, UiNodeKind::Button)
        .with_class("terrain-layer-icon")
        .with_layout(UiLayout::fixed(22.0, 22.0))
        .with_style(UiStyle {
            fill: [0, 0, 0, 0],
            border: [0, 0, 0, 0],
            border_width: 0.0,
            text: if active { tokens.accent } else { tokens.text_muted },
            radius: 3.0,
            opacity: 1.0,
        })
        .with_icon(UiIcon::new(icon).with_tint(if active {
            tokens.accent
        } else {
            tokens.text_muted
        }))
        .with_tooltip_key(label_key)
        .with_accessibility_label_key(label_key)
        .with_accessibility_checked(active)
        .focusable()
        .with_event(UiEventBinding::command(UiEventKind::Click, command))
}

/// Builds the paint mode row: weight paint, eraser and fill.
pub fn build_paint_modes(palette: StudioUiPalette, eraser: bool) -> UiNode {
    let mut modes = row("terrain.paint.modes", 28.0);
    modes = modes.with_child(action_button(
        "terrain.paint.weight",
        "terrain.paint.weight",
        "terrain.panel.paint.weight",
        palette,
        !eraser,
        84.0,
    ));
    modes = modes.with_child(action_button(
        "terrain.paint.eraser",
        "terrain.paint.eraser",
        "terrain.panel.paint.eraser",
        palette,
        eraser,
        84.0,
    ));
    modes.with_child(action_button(
        "terrain.paint.fill",
        "terrain.paint.fill",
        "terrain.panel.paint.fill",
        palette,
        false,
        84.0,
    ))
}

/// Builds the automatic rules block.
pub fn build_auto_rules(
    palette: StudioUiPalette,
    rules: &[TerrainAutoRuleView],
    language: Language,
) -> UiNode {
    let tokens = palette.tokens();
    let mut block = UiNode::new("terrain.paint.auto-rules", UiNodeKind::Panel).with_layout(
        UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Stretch,
            gap: 2.0,
            ..UiLayout::fit_content().fill_width()
        },
    );
    block = block.with_child(
        UiNode::new("terrain.paint.auto-rules.title", UiNodeKind::Label)
            .with_text_key("terrain.paint.auto_rules")
            .with_text_style(UiTextStyle::panel_title(tokens.text))
            .with_layout(UiLayout::fixed(0.0, 20.0).fill_width()),
    );
    if rules.is_empty() {
        return block.with_child(note_line(
            palette,
            "terrain.paint.auto-rules.empty",
            "terrain.paint.auto_rules.empty",
        ));
    }
    for rule in rules {
        block = block.with_child(
            UiNode::new(
                format!("terrain.paint.auto-rule.{}", rule.index),
                UiNodeKind::Label,
            )
            .with_text_value(format!(
                "{} {} \u{2014} {:.0}\u{00b0}\u{2013}{:.0}\u{00b0} / {:.0}\u{2013}{:.0} m",
                t("terrain.paint.auto_rule", language),
                rule.layer,
                rule.min_slope_deg,
                rule.max_slope_deg,
                rule.min_height_m,
                rule.max_height_m
            ))
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
        );
    }
    block
}
