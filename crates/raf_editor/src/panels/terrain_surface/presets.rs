//! Preset cards for the Terrain Asset section.
//!
//! Every card shows the real shaded-relief preview produced by the terrain
//! domain. While a preview is still being generated the card shows an
//! explicit loading state, never a placeholder picture.

use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiImage, UiImageFit,
    UiImageSource, UiLayout, UiNode, UiNodeKind, UiSpacing, UiStyle, UiTextOverflow,
    UiTextStyle,
};
use raf_ui::{UiImageOptions, UiSkeleton, UiSkeletonShape};

use crate::terrain_workspace::{presets, TerrainThumbnailCache, TerrainThumbnailState};

use super::widgets::row;

/// Width of one preset card, in logical pixels.
pub const TERRAIN_PRESET_CARD_WIDTH: f32 = 124.0;

/// Height of one preset card, in logical pixels.
pub const TERRAIN_PRESET_CARD_HEIGHT: f32 = 96.0;

/// Height of the thumbnail inside a card, in logical pixels.
pub const TERRAIN_PRESET_THUMBNAIL_HEIGHT: f32 = 66.0;

/// Builds the preset card grid.
pub fn build_preset_grid(
    palette: StudioUiPalette,
    cache: &TerrainThumbnailCache,
    width: f32,
    selected: Option<&str>,
) -> UiNode {
    let tokens = palette.tokens();
    let per_row = ((width / TERRAIN_PRESET_CARD_WIDTH).floor() as usize).max(2);
    let mut grid = UiNode::new("terrain.presets.grid", UiNodeKind::Panel).with_layout(UiLayout {
        flow: UiFlow::Column,
        align_items: UiAlign::Stretch,
        gap: 6.0,
        ..UiLayout::fit_content().fill_width()
    });
    let catalog = presets();
    for (row_index, chunk) in catalog.chunks(per_row).enumerate() {
        let mut line = row(
            &format!("terrain.presets.row.{row_index}"),
            TERRAIN_PRESET_CARD_HEIGHT,
        );
        for preset in chunk {
            let active = selected == Some(preset.id);
            line = line.with_child(preset_card(palette, cache, preset.id, active));
        }
        grid = grid.with_child(line);
    }
    let _ = tokens;
    grid
}

fn preset_card(
    palette: StudioUiPalette,
    cache: &TerrainThumbnailCache,
    preset_id: &str,
    active: bool,
) -> UiNode {
    let tokens = palette.tokens();
    let mut card = UiNode::new(
        format!("terrain.preset.card.{preset_id}"),
        UiNodeKind::Button,
    )
    .with_class(if active {
        "terrain-preset terrain-preset-active"
    } else {
        "terrain-preset"
    })
    .with_layout(UiLayout {
        flow: UiFlow::Column,
        align_items: UiAlign::Center,
        gap: 3.0,
        padding: UiSpacing::xy(4.0, 4.0),
        ..UiLayout::fixed(TERRAIN_PRESET_CARD_WIDTH, TERRAIN_PRESET_CARD_HEIGHT)
    })
    .with_style(UiStyle {
        fill: if active {
            tokens.selection
        } else {
            tokens.surface_alt
        },
        border: if active {
            tokens.accent
        } else {
            tokens.border
        },
        border_width: 1.0,
        text: if active { tokens.text } else { tokens.text_muted },
        radius: 5.0,
        opacity: 1.0,
    })
    .with_tooltip_key(format!("terrain.preset.desc.{preset_id}"))
    .with_accessibility_label_key(format!("terrain.preset.{preset_id}"))
    .with_accessibility_selected(active)
    .focusable()
    .with_event(UiEventBinding::command(
        UiEventKind::Click,
        format!("terrain.panel.preset.{preset_id}"),
    ));

    card = card.with_child(thumbnail(palette, cache, preset_id));
    card = card.with_child(
        UiNode::new(
            format!("terrain.preset.label.{preset_id}"),
            UiNodeKind::Label,
        )
        .with_text_key(format!("terrain.preset.{preset_id}"))
        .with_text_style(UiTextStyle::button(if active {
            tokens.text
        } else {
            tokens.text_muted
        }))
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_layout(UiLayout::fit_content().fill_width()),
    );
    card
}

fn thumbnail(
    palette: StudioUiPalette,
    cache: &TerrainThumbnailCache,
    preset_id: &str,
) -> UiNode {
    let tokens = palette.tokens();
    let frame = UiNode::new(
        format!("terrain.preset.thumb.{preset_id}"),
        UiNodeKind::Panel,
    )
    .with_layout(UiLayout {
        flow: UiFlow::Column,
        align_items: UiAlign::Center,
        justify_content: raf_ui::UiJustify::Center,
        gap: 0.0,
        padding: UiSpacing::same(0.0),
        ..UiLayout::fixed(
            TERRAIN_PRESET_CARD_WIDTH - 8.0,
            TERRAIN_PRESET_THUMBNAIL_HEIGHT,
        )
    })
    .with_style(UiStyle {
        fill: tokens.canvas,
        border: tokens.border,
        text: tokens.text_muted,
        border_width: 1.0,
        radius: 3.0,
        opacity: 1.0,
    });
    match cache.state(preset_id) {
        Some(TerrainThumbnailState::Ready { image_key, .. }) => frame.with_child(
            UiNode::image(
                format!("terrain.preset.image.{preset_id}"),
                UiImage {
                    source: UiImageSource::new(image_key.clone()),
                    fit: UiImageFit::Cover,
                    tint: None,
                    options: UiImageOptions {
                        alt_text_key: Some(format!("terrain.preset.{preset_id}")),
                        ..UiImageOptions::default()
                    },
                },
            )
            .with_layout(UiLayout::fixed(
                TERRAIN_PRESET_CARD_WIDTH - 8.0,
                TERRAIN_PRESET_THUMBNAIL_HEIGHT,
            )),
        ),
        Some(TerrainThumbnailState::Failed) => frame.with_child(
            UiNode::new(
                format!("terrain.preset.failed.{preset_id}"),
                UiNodeKind::Label,
            )
            .with_text_key("terrain.preset.failed")
            .with_text_style(UiTextStyle::body(tokens.warning))
            .with_layout(UiLayout::fit_content()),
        ),
        _ => frame.with_child(
            UiNode::skeleton(
                format!("terrain.preset.loading.{preset_id}"),
                UiSkeleton {
                    shape: UiSkeletonShape::Rectangle,
                    phase: 0.5,
                },
            )
            .with_layout(UiLayout::fixed(
                TERRAIN_PRESET_CARD_WIDTH - 8.0,
                TERRAIN_PRESET_THUMBNAIL_HEIGHT,
            ))
            .with_tooltip_key("terrain.preset.loading")
            .with_accessibility_label_key("terrain.preset.loading"),
        ),
    }
}
