//! Top brush bar for the Terrain workspace.
//!
//! The bar is the single source of brush configuration. It shows the brush
//! size in meters, the strength, the falloff as a curve instead of a number,
//! the stroke spacing, the symmetry axes, the grid snap, the brush presets,
//! the stroke history and the page-saving status.

use raf_core::i18n::t;
use raf_core::terrain::TerrainBrushFalloff;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiIcon, UiIconId, UiLayout,
    UiNode, UiNodeKind, UiRange, UiSpacing, UiStyle, UiTextInput, UiTextOverflow, UiTextStyle,
    UiToggle,
};
use raf_ui::UiRect;

use crate::terrain_workspace::{BrushPreset, TerrainSaveState, TerrainTool};

/// The falloff curves the editor offers, in UI order.
pub const TERRAIN_FALLOFFS: [(&TerrainBrushFalloff, &str); 3] = [
    (&TerrainBrushFalloff::Linear, "terrain.falloff.linear"),
    (&TerrainBrushFalloff::Smooth, "terrain.falloff.smooth"),
    (&TerrainBrushFalloff::Sharp, "terrain.falloff.sharp"),
];

use super::{TerrainOverlayState, TERRAIN_BRUSH_BAR_OFFSET_Y};

/// Height of the brush bar, in logical pixels.
pub const TERRAIN_BRUSH_BAR_HEIGHT: f32 = 42.0;

/// Largest width of the brush bar, in logical pixels.
pub const TERRAIN_BRUSH_BAR_MAX_WIDTH: f32 = 1_120.0;

/// Minimum width of the brush bar, in logical pixels.
pub const TERRAIN_BRUSH_BAR_MIN_WIDTH: f32 = 560.0;

/// Locale keys used by the brush bar.
pub const TERRAIN_BRUSH_BAR_LOCALE_KEYS: &[&str] = &[
    "terrain.brush.size",
    "terrain.brush.size_hint",
    "terrain.brush.strength",
    "terrain.brush.spacing",
    "terrain.brush.spacing_hint",
    "terrain.brush.symmetry_x",
    "terrain.brush.symmetry_z",
    "terrain.brush.snap",
    "terrain.brush.amplitude",
    "terrain.brush.frequency",
    "terrain.brush.noise_seed",
    "terrain.brush.terrace_step",
    "terrain.brush.falloff",
    "terrain.brush.preset.soft",
    "terrain.brush.preset.hard",
    "terrain.brush.preset.detail",
    "terrain.brush.undo",
    "terrain.brush.redo",
    "terrain.brush.save_status",
    "terrain.falloff.linear",
    "terrain.falloff.smooth",
    "terrain.falloff.sharp",
];

/// Builds the brush bar.
pub fn build_brush_bar(palette: StudioUiPalette, state: &TerrainOverlayState) -> UiNode {
    let tokens = palette.tokens();
    let width = TERRAIN_BRUSH_BAR_MAX_WIDTH
        .min((state.viewport[0] - 120.0).max(TERRAIN_BRUSH_BAR_MIN_WIDTH))
        .max(TERRAIN_BRUSH_BAR_MIN_WIDTH);
    let mut bar = UiNode::new("terrain.brush.bar", UiNodeKind::Toolbar)
        .with_class("terrain-brush-bar")
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 8.0,
            padding: UiSpacing::xy(10.0, 5.0),
            overflow: raf_ui::UiOverflow::Visible,
            ..UiLayout::absolute(UiRect::new(
                ((state.viewport[0] - width) * 0.5).max(8.0),
                TERRAIN_BRUSH_BAR_OFFSET_Y,
                width,
                TERRAIN_BRUSH_BAR_HEIGHT,
            ))
        })
        .with_style(UiStyle {
            fill: tokens.surface_raised,
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: 6.0,
            opacity: 1.0,
        });

    bar = bar.with_child(shape_island(palette, state));
    if let Some(mode) = mode_island(palette, state) {
        bar = bar.with_child(divider(palette));
        bar = bar.with_child(mode);
    }
    bar = bar.with_child(divider(palette));
    bar = bar.with_child(stroke_island(palette, state));
    bar = bar.with_child(divider(palette));
    bar = bar.with_child(preset_island(palette, state));
    bar = bar.with_child(divider(palette));
    bar = bar.with_child(history_island(palette, state));
    bar
}

fn divider(palette: StudioUiPalette) -> UiNode {
    UiNode::new("terrain.brush.bar.divider", UiNodeKind::Separator)
        .with_layout(UiLayout::fixed(1.0, 22.0))
        .with_style(UiStyle {
            fill: palette.tokens().border,
            border: [0, 0, 0, 0],
            border_width: 0.0,
            text: palette.tokens().text,
            radius: 0.0,
            opacity: 0.8,
        })
}

fn island(id: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Panel).with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 6.0,
        ..UiLayout::fit_content()
    })
}

fn shape_island(palette: StudioUiPalette, state: &TerrainOverlayState) -> UiNode {
    let tokens = palette.tokens();
    let brush = &state.brush;
    let mut group = island("terrain.brush.bar.shape");
    group = group.with_child(
        UiNode::text_input(
            "terrain.brush.size",
            UiTextInput {
                value_key: "terrain.brush.size".to_string(),
                placeholder_key: Some("terrain.brush.size_hint".to_string()),
                max_length: 12,
                multiline: false,
                password: false,
                submit_command: None,
            },
        )
        .with_text_value(format!("{:.2}", brush.size_m()))
        .with_text_style(UiTextStyle::body(tokens.text))
        .with_layout(UiLayout::fixed(62.0, 24.0).with_text_safe_area(true))
        .with_tooltip_key("terrain.brush.size_hint")
        .with_accessibility_label_key("terrain.brush.size")
        .focusable(),
    );
    group = group.with_child(
        UiNode::range(
            "terrain.brush.strength",
            UiRange::new("terrain.brush.strength", brush.strength(), 0.0, 1.0, 0.05),
        )
        .with_layout(UiLayout::fixed(96.0, 24.0))
        .with_tooltip_key("terrain.brush.strength")
        .with_accessibility_label_key("terrain.brush.strength"),
    );
    group = group.with_child(falloff_selector(palette, state));
    group
}

/// Mode-specific numeric controls shown beside the shared brush controls.
///
/// Noise, erosion and terrace read real `terrain.sculpt` parameters. Erosion
/// only needs the normalized strength already shown by the shared slider, so
/// it produces no extra island.
fn mode_island(palette: StudioUiPalette, state: &TerrainOverlayState) -> Option<UiNode> {
    let settings = &state.sculpt;
    let mut group = island("terrain.brush.bar.mode");
    match state.tool {
        TerrainTool::Noise => {
            group = group.with_child(numeric_control(
                palette,
                "terrain.brush.amplitude",
                "terrain.brush.amplitude",
                &format!("{:.2}", settings.noise_amplitude_m()),
                66.0,
            ));
            group = group.with_child(numeric_control(
                palette,
                "terrain.brush.frequency",
                "terrain.brush.frequency",
                &format!("{:.3}", settings.noise_frequency()),
                66.0,
            ));
            group = group.with_child(numeric_control(
                palette,
                "terrain.brush.noise_seed",
                "terrain.brush.noise_seed",
                &settings.noise_seed().to_string(),
                70.0,
            ));
        }
        TerrainTool::Terrace => {
            group = group.with_child(numeric_control(
                palette,
                "terrain.brush.terrace_step",
                "terrain.brush.terrace_step",
                &format!("{:.2}", settings.terrace_step_m()),
                66.0,
            ));
        }
        _ => return None,
    }
    Some(group)
}

fn numeric_control(
    palette: StudioUiPalette,
    id: &str,
    label_key: &str,
    value: &str,
    width: f32,
) -> UiNode {
    let tokens = palette.tokens();
    UiNode::text_input(
        id,
        UiTextInput {
            value_key: id.to_string(),
            placeholder_key: Some(label_key.to_string()),
            max_length: if id == "terrain.brush.noise_seed" {
                20
            } else {
                16
            },
            multiline: false,
            password: false,
            submit_command: None,
        },
    )
    .with_text_value(value.to_string())
    .with_text_style(UiTextStyle::body(tokens.text))
    .with_layout(UiLayout::fixed(width, 24.0).with_text_safe_area(true))
    .with_tooltip_key(label_key)
    .with_accessibility_label_key(label_key)
    .focusable()
}

fn falloff_selector(palette: StudioUiPalette, state: &TerrainOverlayState) -> UiNode {
    let tokens = palette.tokens();
    let mut row = UiNode::new("terrain.brush.bar.falloff", UiNodeKind::Panel)
        .with_class("terrain-falloff-group")
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 3.0,
            ..UiLayout::fit_content()
        });
    for (falloff, label_key) in TERRAIN_FALLOFFS {
        let active = state.brush.falloff() == falloff;
        row = row.with_child(
            UiNode::new(
                format!("terrain.brush.falloff.{}", falloff_slug(falloff)),
                UiNodeKind::Button,
            )
            .with_class(if active {
                "terrain-falloff terrain-falloff-active"
            } else {
                "terrain-falloff"
            })
            .with_layout(UiLayout::fixed(26.0, 26.0))
            .with_style(UiStyle {
                fill: if active {
                    tokens.selection
                } else {
                    [0, 0, 0, 0]
                },
                border: if active {
                    tokens.accent
                } else {
                    [0, 0, 0, 0]
                },
                border_width: if active { 1.0 } else { 0.0 },
                text: tokens.text_muted,
                radius: 3.0,
                opacity: 1.0,
            })
            .with_tooltip_key(label_key)
            .with_accessibility_label_key(label_key)
            .with_accessibility_selected(active)
            .focusable()
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                format!("terrain.brush.falloff.{}", falloff_slug(falloff)),
            ))
            .with_child(falloff_curve(palette, falloff, active)),
        );
    }
    row
}

/// Stable slug of one falloff curve.
pub fn falloff_slug(falloff: &TerrainBrushFalloff) -> &'static str {
    match falloff {
        TerrainBrushFalloff::Linear => "linear",
        TerrainBrushFalloff::Smooth => "smooth",
        TerrainBrushFalloff::Sharp => "sharp",
        TerrainBrushFalloff::Custom { .. } => "custom",
    }
}

/// Samples one falloff curve for the compact preview.
///
/// The domain falloff measures `t` from the brush edge (0) to its centre (1).
/// The preview draws the profile from the centre outwards, so the samples are
/// reversed here.
pub fn falloff_profile(falloff: &TerrainBrushFalloff, samples: usize) -> Vec<f32> {
    let samples = samples.max(2);
    (0..samples)
        .map(|index| {
            let t = 1.0 - index as f32 / (samples - 1) as f32;
            falloff.weight(t)
        })
        .collect()
}

/// Draws one falloff profile as a compact bar chart.
///
/// The curve is presented as a shape: the author sees the edge behaviour
/// instead of reading a number.
fn falloff_curve(
    palette: StudioUiPalette,
    falloff: &TerrainBrushFalloff,
    active: bool,
) -> UiNode {
    let tokens = palette.tokens();
    let profile = falloff_profile(falloff, 11);
    let mut row = UiNode::new("terrain.brush.falloff.curve", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::End,
            gap: 1.0,
            padding: UiSpacing::xy(2.0, 2.0),
            ..UiLayout::fixed(20.0, 22.0)
        });
    for value in profile {
        let height = (value * 17.0).max(1.0);
        row = row.with_child(
            UiNode::new("terrain.brush.falloff.bar", UiNodeKind::Panel)
                .with_layout(UiLayout::fixed(1.0, height))
                .with_style(UiStyle {
                    fill: if active {
                        tokens.accent
                    } else {
                        tokens.text_muted
                    },
                    border: [0, 0, 0, 0],
                    border_width: 0.0,
                    text: tokens.text,
                    radius: 0.0,
                    opacity: 1.0,
                }),
        );
    }
    row
}

fn stroke_island(palette: StudioUiPalette, state: &TerrainOverlayState) -> UiNode {
    let tokens = palette.tokens();
    let brush = &state.brush;
    let mut group = island("terrain.brush.bar.stroke");
    group = group.with_child(
        UiNode::text_input(
            "terrain.brush.spacing",
            UiTextInput {
                value_key: "terrain.brush.spacing".to_string(),
                placeholder_key: Some("terrain.brush.spacing_hint".to_string()),
                max_length: 12,
                multiline: false,
                password: false,
                submit_command: None,
            },
        )
        .with_text_value(format!("{:.2}", brush.spacing_m()))
        .with_text_style(UiTextStyle::body(tokens.text))
        .with_layout(UiLayout::fixed(56.0, 24.0).with_text_safe_area(true))
        .with_tooltip_key("terrain.brush.spacing_hint")
        .with_accessibility_label_key("terrain.brush.spacing")
        .focusable(),
    );
    group = group.with_child(toggle(
        palette,
        "terrain.brush.symmetry_x",
        "terrain.brush.symmetry_x",
        brush.symmetry_x(),
    ));
    group = group.with_child(toggle(
        palette,
        "terrain.brush.symmetry_z",
        "terrain.brush.symmetry_z",
        brush.symmetry_z(),
    ));
    group = group.with_child(toggle(
        palette,
        "terrain.brush.snap",
        "terrain.brush.snap",
        brush.grid_snap(),
    ));
    group
}

fn toggle(
    palette: StudioUiPalette,
    id: &str,
    label_key: &str,
    value: bool,
) -> UiNode {
    UiNode::toggle(id, UiToggle::new(id, value))
        .with_class("terrain-brush-toggle")
        .with_text_key(label_key)
        .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
        .with_layout(UiLayout::fixed(0.0, 24.0).with_text_safe_area(true))
        .with_accessibility_label_key(label_key)
        .with_accessibility_checked(value)
}

fn preset_island(palette: StudioUiPalette, state: &TerrainOverlayState) -> UiNode {
    let tokens = palette.tokens();
    let mut group = island("terrain.brush.bar.presets");
    for preset in BrushPreset::ALL {
        let active = state.brush.falloff() == &preset.falloff()
            && (state.brush.strength() - preset.strength()).abs() <= f32::EPSILON;
        group = group.with_child(
            UiNode::new(
                format!("terrain.brush.preset.{}", preset.slug()),
                UiNodeKind::Button,
            )
            .with_class(if active {
                "terrain-brush-preset terrain-brush-preset-active"
            } else {
                "terrain-brush-preset"
            })
            .with_layout(UiLayout::fit_content())
            .with_style(UiStyle {
                fill: if active {
                    tokens.selection
                } else {
                    [0, 0, 0, 0]
                },
                border: if active {
                    tokens.accent
                } else {
                    [0, 0, 0, 0]
                },
                border_width: if active { 1.0 } else { 0.0 },
                text: if active { tokens.text } else { tokens.text_muted },
                radius: 3.0,
                opacity: 1.0,
            })
            .with_text_key(preset.label_key())
            .with_text_style(UiTextStyle::button(if active {
                tokens.text
            } else {
                tokens.text_muted
            }))
            .with_tooltip_key(preset.label_key())
            .with_accessibility_label_key(preset.label_key())
            .with_accessibility_selected(active)
            .focusable()
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                preset.command(),
            )),
        );
    }
    group
}

fn history_island(palette: StudioUiPalette, state: &TerrainOverlayState) -> UiNode {
    let tokens = palette.tokens();
    let mut group = island("terrain.brush.bar.history");
    group = group.with_child(icon_button(
        palette,
        "terrain.brush.undo",
        UiIconId::Undo,
        "terrain.brush.undo",
        state.can_undo_stroke,
    ));
    group = group.with_child(icon_button(
        palette,
        "terrain.brush.redo",
        UiIconId::Redo,
        "terrain.brush.redo",
        state.can_redo_stroke,
    ));
    group = group.with_child(
        UiNode::new("terrain.brush.save", UiNodeKind::Label)
            .with_text_value(save_status(state))
            .with_text_style(UiTextStyle::body(save_color(state.save_state, tokens)))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(96.0, 22.0).with_text_safe_area(true))
            .with_tooltip_key("terrain.brush.save_status")
            .with_accessibility_label_key("terrain.brush.save_status"),
    );
    group
}

fn icon_button(
    palette: StudioUiPalette,
    id: &str,
    icon: UiIconId,
    label_key: &str,
    enabled: bool,
) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new(id, UiNodeKind::Button)
        .with_class("terrain-brush-icon")
        .with_layout(UiLayout::fixed(26.0, 26.0))
        .with_style(UiStyle {
            fill: [0, 0, 0, 0],
            border: [0, 0, 0, 0],
            border_width: 0.0,
            text: tokens.text_muted,
            radius: 3.0,
            opacity: if enabled { 1.0 } else { 0.4 },
        })
        .with_icon(UiIcon::new(icon).with_tint(tokens.text_muted))
        .with_tooltip_key(label_key)
        .with_accessibility_label_key(label_key)
        .focusable()
        .with_event(UiEventBinding::command(UiEventKind::Click, id))
}

fn save_status(state: &TerrainOverlayState) -> String {
    let language = state.language;
    let label = t("terrain.brush.save_status", language);
    match state.save_state {
        TerrainSaveState::Idle => label,
        other => format!("{} \u{2014} {}", label, t(other.label_key(), language)),
    }
}

fn save_color(state: TerrainSaveState, tokens: raf_ui::UiTokens) -> [u8; 4] {
    match state {
        TerrainSaveState::Idle => tokens.text_muted,
        TerrainSaveState::Saving => tokens.warning,
        TerrainSaveState::Saved => tokens.positive,
        TerrainSaveState::Failed => tokens.danger,
    }
}
