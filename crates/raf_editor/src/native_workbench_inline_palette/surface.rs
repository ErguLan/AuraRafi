//! Retained RafUI surface for the contextual inline add palette.
//!
//! Every interactive node emits a semantic command; scene mutations stay in
//! the workbench controller and the shared command kernel.

use raf_core::config::Language;
use raf_render::api_graphic_basic::ui_surface::{StudioUiPalette, UiSurface};
use raf_ui::{
    UiAccessibilityRole, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiFontWeight, UiIcon,
    UiIconId, UiIconSize, UiJustify, UiLayout, UiNode, UiNodeKind, UiOverflow, UiSizeMode,
    UiSpacing, UiStyle, UiStylePatch, UiStyleRule, UiStyleRuleState, UiStyleSelector, UiStyleSheet,
    UiTextInput, UiTextOverflow, UiTextStyle,
};

use crate::editor_layout::EditorRect;

use super::registry::{
    matching_project_assets, particle_picker_items, InlinePalettePage, ParticlePickerItem,
    AUDIO_EXTENSIONS, IMAGE_EXTENSIONS, TOOLS,
};
#[cfg(test)]
use super::registry::PRIMITIVE_SPECS;
use super::state::InlinePaletteState;

pub const INLINE_PALETTE_WIDE_WIDTH: f32 = 332.0;
pub const INLINE_PALETTE_COMPACT_WIDTH: f32 = 288.0;
const INLINE_PALETTE_MAX_HEIGHT: f32 = 468.0;
const INLINE_PALETTE_COMPACT_MAX_HEIGHT: f32 = 404.0;
const INLINE_PALETTE_WIDE_BREAKPOINT: f32 = 760.0;
const INLINE_PALETTE_HEIGHT_BREAKPOINT: f32 = 650.0;

// Neutral graphite surfaces: the menu shares the editor's grayscale chrome
// instead of carrying a violet tint.
const PANEL_FILL: [u8; 4] = [40, 40, 41, 238];
const PANEL_BORDER: [u8; 4] = [130, 130, 133, 150];
const SURFACE_FILL: [u8; 4] = [56, 56, 58, 214];
const BUTTON_FILL: [u8; 4] = [70, 70, 73, 234];
const BUTTON_HOVER: [u8; 4] = [96, 96, 100, 246];
const BUTTON_BORDER: [u8; 4] = [108, 108, 112, 170];
const ACTIVE_FILL: [u8; 4] = [88, 88, 92, 238];
const ACTIVE_BORDER: [u8; 4] = [196, 196, 200, 230];
const TEXT: [u8; 4] = [240, 240, 242, 255];
pub(super) const MUTED: [u8; 4] = [172, 172, 176, 255];
const ACCENT: [u8; 4] = [210, 210, 214, 255];
const BETA_FILL: [u8; 4] = [68, 68, 71, 222];
const BETA_TEXT: [u8; 4] = [212, 212, 216, 255];
const TOOLBAR_FILL: [u8; 4] = [50, 50, 52, 170];
const TOOLBAR_BORDER: [u8; 4] = [96, 96, 100, 110];
const INPUT_FILL: [u8; 4] = [44, 44, 47, 240];
// Shared vertical rhythm so page heights and rows stay in sync.
const HEADER_HEIGHT: f32 = 57.0;
const HEADER_HEIGHT_NO_SELECTION: f32 = 73.0;
const TOOLBAR_HEIGHT: f32 = 36.0;
const ROW_HEIGHT: f32 = 38.0;
const ROW_GAP: f32 = 4.0;
const CONTENT_PADDING: f32 = 6.0;

#[derive(Debug, Clone, Copy)]
pub struct InlinePaletteLayout {
    pub rect: EditorRect,
    pub compact: bool,
}

pub struct InlinePaletteSurfaceParams<'a> {
    pub palette: StudioUiPalette,
    pub state: &'a InlinePaletteState,
    pub window: EditorRect,
    pub selected_name: Option<&'a str>,
    pub selected_count: usize,
    pub selected_locked: bool,
    pub can_paste: bool,
    pub assets: &'a [String],
    pub language: Language,
}

fn desired_height(
    state: &InlinePaletteState,
    assets: &[String],
    language: Language,
    has_selection: bool,
) -> f32 {
    let header = if has_selection {
        HEADER_HEIGHT
    } else {
        HEADER_HEIGHT_NO_SELECTION
    };
    let base = header + TOOLBAR_HEIGHT;
    if state.rename.is_some() {
        return base + 113.0;
    }
    match state.page() {
        // 7 rows, 6 gaps and the scroll content padding.
        InlinePalettePage::Root => base + 7.0 * ROW_HEIGHT + 6.0 * ROW_GAP + 2.0 * CONTENT_PADDING,
        InlinePalettePage::Primitives => {
            base + 5.0 * ROW_HEIGHT + 4.0 * ROW_GAP + 2.0 * CONTENT_PADDING
        }
        InlinePalettePage::Camera => base + 104.0,
        InlinePalettePage::Light => base + 146.0,
        InlinePalettePage::Audio => {
            let clips = matching_project_assets(assets, AUDIO_EXTENSIONS, &state.audio_query);
            let rows = clips.len().min(5) as f32;
            (base + 72.0 + rows * (ROW_HEIGHT + ROW_GAP))
                .min(INLINE_PALETTE_MAX_HEIGHT + 40.0)
        }
        InlinePalettePage::Particles => {
            let items = particle_picker_items(assets, &state.particle_query, language);
            let cards = items.len().min(8) as f32 * (72.0 + ROW_GAP);
            (base + 40.0 + cards).clamp(220.0, INLINE_PALETTE_MAX_HEIGHT + 120.0)
        }
        InlinePalettePage::Beta => base + 156.0,
        InlinePalettePage::FaceImage => {
            let images = matching_project_assets(assets, IMAGE_EXTENSIONS, &state.image_query);
            base + 46.0
                + images.len().min(5) as f32 * (ROW_HEIGHT + ROW_GAP)
                + if images.is_empty() { 22.0 } else { 0.0 }
        }
    }
}

pub fn place_inline_palette(
    window: EditorRect,
    anchor: [f32; 2],
    state: &InlinePaletteState,
    assets: &[String],
    language: Language,
    has_selection: bool,
) -> InlinePaletteLayout {
    let compact = window.width < INLINE_PALETTE_WIDE_BREAKPOINT
        || window.height < INLINE_PALETTE_HEIGHT_BREAKPOINT;
    let max_width = (window.width - 16.0).max(200.0);
    let preferred_width = if compact {
        INLINE_PALETTE_COMPACT_WIDTH
    } else {
        INLINE_PALETTE_WIDE_WIDTH
    };
    let width = preferred_width.min(max_width);
    let max_height = (window.height - 16.0).max(180.0).min(if compact {
        INLINE_PALETTE_COMPACT_MAX_HEIGHT
    } else {
        INLINE_PALETTE_MAX_HEIGHT
    });
    let desired = desired_height(state, assets, language, has_selection);
    let height = desired.min(max_height).max(180.0_f32.min(max_height));
    let trigger = raf_ui::UiRect::new(anchor[0], anchor[1], 1.0, 1.0);
    let bounds = raf_ui::UiRect::new(window.x, window.y, window.width, window.height);
    let placed = raf_ui::overlays::place_overlay(
        trigger,
        [width, height],
        bounds,
        raf_ui::overlays::UiPlacement::BottomStart,
        8.0,
    );
    let entrance = 1.0 - state.motion.value();
    let rect = EditorRect::new(
        placed.rect.x,
        (placed.rect.y + entrance * 6.0)
            .clamp(window.y, (window.y + window.height - height).max(window.y)),
        width,
        height,
    );
    InlinePaletteLayout { rect, compact }
}

fn text_style(color: [u8; 4], size: f32, weight: UiFontWeight) -> UiTextStyle {
    UiTextStyle {
        size_px: size,
        line_height_px: size + 4.0,
        weight,
        ..UiTextStyle::body(color)
    }
}

pub(super) fn label_key(id: impl Into<String>, key: &str, color: [u8; 4], size: f32) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(text_style(color, size, UiFontWeight::Medium))
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill))
}

/// Page title beside the palette back button. Kept fit-content so longer page
/// names ("Particle System") measure their full width instead of ellipsizing.
fn breadcrumb_title(id: impl Into<String>, key: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(UiTextStyle::panel_title(TEXT))
        .with_text_overflow(UiTextOverflow::Clip)
        .with_layout(UiLayout::fit_content())
}

fn label_value(
    id: impl Into<String>,
    value: impl Into<String>,
    color: [u8; 4],
    size: f32,
) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_value(value)
        .with_text_style(text_style(color, size, UiFontWeight::Medium))
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill))
}

fn icon_box(id: impl Into<String>, icon: UiIconId, size: f32, icon_size: u16) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_icon(
            UiIcon::new(icon)
                .with_size(UiIconSize::Custom(icon_size))
                .with_tint(ACCENT),
        )
        .with_layout(UiLayout::fixed(size, size))
        .with_style(UiStyle {
            fill: SURFACE_FILL,
            border: BUTTON_BORDER,
            text: TEXT,
            border_width: 1.0,
            radius: 7.0,
            opacity: 1.0,
        })
}

fn beta_badge(id: impl Into<String>) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key("inline_palette.beta_badge")
        .with_text_style(UiTextStyle {
            role: raf_ui::UiTextRole::Label,
            size_px: 8.0,
            line_height_px: 10.0,
            weight: UiFontWeight::Bold,
            color: BETA_TEXT,
            inherit_color: false,
        })
        .with_layout(UiLayout {
            justify_content: UiJustify::Center,
            align_items: UiAlign::Center,
            padding: UiSpacing::xy(4.0, 0.0),
            ..UiLayout::fixed(34.0, 14.0)
        })
        .with_style(UiStyle {
            fill: BETA_FILL,
            border: PANEL_BORDER,
            text: BETA_TEXT,
            border_width: 1.0,
            radius: 4.0,
            opacity: 1.0,
        })
}

fn button_style(active: bool, disabled: bool) -> UiStyle {
    UiStyle {
        fill: if active { ACTIVE_FILL } else { BUTTON_FILL },
        border: if active { ACTIVE_BORDER } else { BUTTON_BORDER },
        text: TEXT,
        border_width: 1.0,
        radius: 8.0,
        opacity: if disabled { 0.48 } else { 1.0 },
    }
}

fn input_style() -> UiStyle {
    UiStyle {
        fill: INPUT_FILL,
        border: BUTTON_BORDER,
        text: TEXT,
        border_width: 1.0,
        radius: 6.0,
        opacity: 1.0,
    }
}

pub(super) fn search_field(id: &str, placeholder_key: &str, value: &str) -> UiNode {
    UiNode::row(
        format!("{id}.row"),
        [
            UiNode::new(format!("{id}.icon"), UiNodeKind::Label)
                .with_icon(
                    UiIcon::new(UiIconId::Search)
                        .with_size(UiIconSize::Small)
                        .with_tint(MUTED),
                )
                .with_layout(UiLayout::fixed(20.0, 24.0)),
            {
                let mut input = UiNode::text_input(
                    format!("{id}.input"),
                    UiTextInput {
                        value_key: id.to_string(),
                        placeholder_key: Some(placeholder_key.to_string()),
                        max_length: 80,
                        multiline: false,
                        password: false,
                        submit_command: None,
                    },
                )
                .with_class("inline-palette-input")
                .with_style(input_style())
                .with_text_style(UiTextStyle::body(TEXT))
                .with_layout(UiLayout {
                    grow: 1.0,
                    height_mode: UiSizeMode::Fixed,
                    basis: [0.0, 26.0],
                    ..UiLayout::default()
                })
                .focusable();
                // An empty literal text value takes precedence over the
                // placeholder, so only pin the value once a query exists.
                if !value.is_empty() {
                    input = input.with_text_value(value.to_string());
                }
                input
            },
        ],
    )
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 3.0,
        padding: UiSpacing::xy(5.0, 0.0),
        ..UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)
    })
}

fn tool_button(
    tool: &super::registry::InlineToolSpec,
    size: f32,
    enabled: bool,
    tooltip_key: &str,
) -> UiNode {
    let mut node = UiNode::new(
        format!("inline.palette.tool.{}", tool.id),
        UiNodeKind::Button,
    )
    .with_class("inline-palette-icon")
    .with_layout(UiLayout::fixed(size, size))
    .with_style(button_style(false, !enabled))
    .with_icon(
        UiIcon::new(tool.icon)
            .with_size(UiIconSize::Custom(if size <= 26.0 { 13 } else { 15 }))
            .with_tint(if enabled { TEXT } else { MUTED }),
    )
    .with_tooltip_key(tooltip_key)
    .with_accessibility_label_key(tool.label_key)
    .with_accessibility_role(UiAccessibilityRole::Button)
    .focusable()
    .disabled(!enabled);
    if enabled {
        node = node.with_event(UiEventBinding::command(
            UiEventKind::Click,
            format!("inline-palette.tool:{}", tool.id),
        ));
    }
    node
}

pub(super) fn option_row(
    id: String,
    icon: UiIconId,
    text_key: Option<&str>,
    text_value: Option<&str>,
    description_key: &str,
    command: String,
    enabled: bool,
    beta: bool,
    compact: bool,
) -> UiNode {
    let title = match (text_key, text_value) {
        (Some(key), _) => label_key(format!("{id}.title"), key, TEXT, 12.0),
        (None, Some(value)) => label_value(format!("{id}.title"), value, TEXT, 12.0),
        _ => label_key(
            format!("{id}.title"),
            "inline_palette.entry.entity",
            TEXT,
            12.0,
        ),
    };
    let description = label_key(format!("{id}.desc"), description_key, MUTED, 9.5);
    let copy = UiNode::new(format!("{id}.copy"), UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 1.0,
            grow: 1.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(title)
        .with_child(description);
    let mut row = UiNode::new(id.clone(), UiNodeKind::Button)
        .with_class("inline-palette-action")
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: if compact { 7.0 } else { 8.0 },
            padding: UiSpacing::xy(7.0, 4.0),
            ..UiLayout::fixed(0.0, ROW_HEIGHT).with_width_mode(UiSizeMode::Fill)
        })
        .with_style(button_style(false, !enabled))
        .with_accessibility_label_key(
            text_key
                .map(str::to_string)
                .unwrap_or_else(|| "inline_palette.entry.entity".to_string()),
        )
        .with_accessibility_role(UiAccessibilityRole::Button)
        .focusable()
        .disabled(!enabled)
        .with_child(icon_box(
            format!("{id}.icon"),
            icon,
            if compact { 24.0 } else { 26.0 },
            if compact { 14 } else { 15 },
        ))
        .with_child(copy);
    if beta {
        row = row.with_child(beta_badge(format!("{id}.beta")));
    }
    if enabled {
        row = row.with_event(UiEventBinding::command(UiEventKind::Click, command));
    }
    row
}

fn mini_button(
    id: String,
    label_key: &str,
    command: String,
    enabled: bool,
    tooltip_key: &str,
    active: bool,
    grow: bool,
    compact: bool,
) -> UiNode {
    let width = if grow {
        0.0
    } else if compact {
        84.0
    } else {
        98.0
    };
    let mut layout = UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        justify_content: UiJustify::Center,
        padding: UiSpacing::xy(6.0, 0.0),
        ..UiLayout::fixed(width, 24.0)
    };
    if grow {
        layout.grow = 1.0;
        layout.width_mode = UiSizeMode::Fill;
    }
    let mut node = UiNode::new(id, UiNodeKind::Button)
        .with_class(if active {
            "inline-palette-mini inline-palette-active"
        } else {
            "inline-palette-mini"
        })
        .with_layout(layout)
        .with_style(button_style(active, !enabled))
        .with_text_key(label_key)
        .with_text_style(UiTextStyle {
            size_px: 10.5,
            line_height_px: 13.5,
            ..UiTextStyle::button(TEXT)
        })
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_tooltip_key(tooltip_key)
        .with_accessibility_label_key(label_key)
        .with_accessibility_role(UiAccessibilityRole::Button)
        .focusable()
        .disabled(!enabled);
    if enabled {
        node = node.with_event(UiEventBinding::command(UiEventKind::Click, command));
    }
    node
}

pub(super) fn mode_selector(
    has_selection: bool,
    _selected_name: Option<&str>,
    attach_active: bool,
    compact: bool,
) -> UiNode {
    let effective_attach = attach_active && has_selection;
    let row = UiNode::row(
        "inline.palette.mode",
        [
            mini_button(
                "inline.palette.mode.new".to_string(),
                "inline_palette.mode.new",
                "inline-palette.mode:new".to_string(),
                true,
                "inline_palette.mode.new_tip",
                !effective_attach,
                true,
                compact,
            ),
            mini_button(
                "inline.palette.mode.attach".to_string(),
                "inline_palette.mode.attach",
                "inline-palette.mode:attach".to_string(),
                has_selection,
                if has_selection {
                    "inline_palette.mode.attach_tip"
                } else {
                    "inline_palette.tool.requires_selection"
                },
                effective_attach,
                true,
                compact,
            ),
        ],
    )
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 4.0,
        padding: UiSpacing::xy(2.0, 1.0),
        ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill)
    });
    row
}

pub(crate) fn particle_picker_cards(
    id_prefix: &str,
    command_prefix: &str,
    asset_rows: &[String],
    query: &str,
    language: Language,
    has_selection: bool,
    compact: bool,
) -> Vec<UiNode> {
    particle_picker_items(asset_rows, query, language)
        .into_iter()
        .map(|item| match item {
            ParticlePickerItem::Template {
                slug,
                label_key,
                description_key,
            } => particle_card(
                format!("{id_prefix}.template.{slug}"),
                UiIconId::Particles,
                Some(label_key),
                None,
                description_key,
                format!("{command_prefix}.particle-template:{slug}:new"),
                format!("{command_prefix}.particle-template:{slug}:attach"),
                has_selection,
                compact,
            ),
            ParticlePickerItem::Asset { row, display_name } => particle_card(
                format!("{id_prefix}.asset.{row}"),
                UiIconId::Particles,
                None,
                Some(&display_name),
                "inline_palette.template.asset_desc",
                format!("{command_prefix}.particle-row:{row}:new"),
                format!("{command_prefix}.particle-row:{row}:attach"),
                has_selection,
                compact,
            ),
        })
        .collect()
}

fn particle_card(
    id: String,
    icon: UiIconId,
    text_key: Option<&str>,
    text_value: Option<&str>,
    description_key: &str,
    new_command: String,
    attach_command: String,
    has_selection: bool,
    compact: bool,
) -> UiNode {
    let title = match (text_key, text_value) {
        (Some(key), _) => label_key(format!("{id}.title"), key, TEXT, 12.0),
        (None, Some(value)) => label_value(format!("{id}.title"), value, TEXT, 12.0),
        _ => label_key(
            format!("{id}.title"),
            "inline_palette.entry.particles",
            TEXT,
            12.0,
        ),
    };
    let description = if has_selection {
        label_key(format!("{id}.desc"), description_key, MUTED, 9.5)
    } else {
        label_key(
            format!("{id}.desc"),
            "inline_palette.attach_disabled_short",
            MUTED,
            9.5,
        )
    };
    let copy = UiNode::new(format!("{id}.copy"), UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 1.0,
            grow: 1.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(title)
        .with_child(description);
    let header = UiNode::row(
        format!("{id}.header"),
        [icon_box(format!("{id}.icon"), icon, 24.0, 14), copy],
    )
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 7.0,
        ..UiLayout::fixed(0.0, 32.0).with_width_mode(UiSizeMode::Fill)
    });
    let actions = UiNode::row(
        format!("{id}.actions"),
        [
            mini_button(
                format!("{id}.new"),
                "inline_palette.action.new_entity",
                new_command,
                true,
                "inline_palette.action.new_entity_tip",
                false,
                true,
                compact,
            ),
            mini_button(
                format!("{id}.attach"),
                "inline_palette.action.attach",
                attach_command,
                has_selection,
                if has_selection {
                    "inline_palette.action.attach_tip"
                } else {
                    "inline_palette.tool.requires_selection"
                },
                false,
                true,
                compact,
            ),
        ],
    )
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 4.0,
        ..UiLayout::fixed(0.0, 24.0).with_width_mode(UiSizeMode::Fill)
    });
    UiNode::new(id, UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            padding: UiSpacing::same(6.0),
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_style(UiStyle {
            fill: SURFACE_FILL,
            border: BUTTON_BORDER,
            text: TEXT,
            border_width: 1.0,
            radius: 8.0,
            opacity: 1.0,
        })
        .with_child(header)
        .with_child(actions)
}

fn enabled_tools(has_selection: bool, locked: bool, can_paste: bool) -> Vec<(&'static str, bool)> {
    TOOLS
        .iter()
        .map(|tool| {
            let enabled = match tool.id {
                "add" => true,
                "paste" => can_paste,
                "copy" | "focus" => has_selection,
                "duplicate" | "rename" | "delete" | "snap_grid" => has_selection && !locked,
                _ => false,
            };
            (
                tool.id,
                enabled || (!tool.selection_required && tool.id != "paste"),
            )
        })
        .collect()
}

pub fn build_inline_palette_surface(params: &InlinePaletteSurfaceParams<'_>) -> UiSurface {
    let layout = place_inline_palette(
        params.window,
        params.state.anchor(),
        params.state,
        params.assets,
        params.language,
        params.selected_count > 0,
    );
    let compact = layout.compact;
    let has_selection = params.selected_count > 0;
    let mut panel = UiNode::new("inline.palette.panel", UiNodeKind::Panel)
        .with_class("inline-palette-panel")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 0.0,
            overflow: UiOverflow::Clip,
            ..UiLayout::fill(UiFlow::Column)
        })
        .with_style(UiStyle {
            fill: PANEL_FILL,
            border: PANEL_BORDER,
            text: TEXT,
            border_width: 1.0,
            radius: 10.0,
            opacity: 1.0,
        });

    // Header: selection context, breadcrumb/back, close action.
    let mut header =
        UiNode::new("inline.palette.header", UiNodeKind::Toolbar).with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 3.0,
            padding: UiSpacing::xy(8.0, 6.0),
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        });
    let mut top_line = UiNode::row(
        "inline.palette.header.top",
        [UiNode::new("inline.palette.header.dot", UiNodeKind::Label)
            .with_icon(
                UiIcon::new(UiIconId::World)
                    .with_size(UiIconSize::Custom(13))
                    .with_tint(ACCENT),
            )
            .with_layout(UiLayout::fixed(16.0, 20.0))],
    )
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 5.0,
        ..UiLayout::fixed(0.0, 20.0).with_width_mode(UiSizeMode::Fill)
    });
    let selection_copy = if has_selection {
        UiNode::new("inline.palette.selection", UiNodeKind::Panel)
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                gap: 4.0,
                grow: 1.0,
                ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
            })
            .with_child(
                label_key(
                    "inline.palette.selection.prefix",
                    "inline_palette.context.selected",
                    MUTED,
                    10.0,
                )
                .with_layout(UiLayout::fit_content()),
            )
            .with_child(label_value(
                "inline.palette.selection.name",
                params.selected_name.unwrap_or_default(),
                TEXT,
                11.0,
            ))
    } else {
        label_key(
            "inline.palette.selection.none",
            "inline_palette.context.no_selection",
            MUTED,
            10.0,
        )
    };
    top_line = top_line.with_child(selection_copy).with_child(
        UiNode::new("inline.palette.close", UiNodeKind::Button)
            .with_class("inline-palette-icon")
            .with_layout(UiLayout::fixed(22.0, 20.0))
            .with_style(button_style(false, false))
            .with_icon(
                UiIcon::new(UiIconId::Close)
                    .with_size(UiIconSize::Custom(12))
                    .with_tint(TEXT),
            )
            .with_tooltip_key("inline_palette.tool.close_tip")
            .with_accessibility_label_key("inline_palette.tool.close")
            .with_accessibility_role(UiAccessibilityRole::Button)
            .focusable()
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                "inline-palette.close",
            )),
    );
    let mut breadcrumb = UiNode::row(
        "inline.palette.breadcrumb",
        [breadcrumb_title(
            "inline.palette.breadcrumb.title",
            params.state.page().title_key(),
        )],
    )
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 5.0,
        ..UiLayout::fixed(0.0, 22.0).with_width_mode(UiSizeMode::Fill)
    });
    if params.state.page() != InlinePalettePage::Root {
        breadcrumb = UiNode::row(
            "inline.palette.breadcrumb",
            [
                UiNode::new("inline.palette.back", UiNodeKind::Button)
                    .with_class("inline-palette-icon")
                    .with_layout(UiLayout::fixed(22.0, 20.0))
                    .with_style(button_style(false, false))
                    .with_icon(
                        UiIcon::new(UiIconId::ChevronLeft)
                            .with_size(UiIconSize::Custom(12))
                            .with_tint(TEXT),
                    )
                    .with_tooltip_key("inline_palette.action.back")
                    .with_accessibility_label_key("inline_palette.action.back")
                    .with_accessibility_role(UiAccessibilityRole::Button)
                    .focusable()
                    .with_event(UiEventBinding::command(
                        UiEventKind::Click,
                        "inline-palette.back",
                    )),
                breadcrumb_title(
                    "inline.palette.breadcrumb.title",
                    params.state.page().title_key(),
                ),
            ],
        )
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 5.0,
            ..UiLayout::fixed(0.0, 22.0).with_width_mode(UiSizeMode::Fill)
        });
    }
    header = header.with_child(top_line).with_child(breadcrumb);
    if !has_selection {
        header = header.with_child(
            label_key(
                "inline.palette.context.attach_reason",
                "inline_palette.context.attach_disabled",
                ACCENT,
                9.5,
            )
            .with_layout(UiLayout::fixed(0.0, 13.0).with_width_mode(UiSizeMode::Fill)),
        );
    }
    panel = panel.with_child(header);

    // Quick entity action strip: compact square icons, no visible labels.
    let tool_size = if compact { 26.0 } else { 30.0 };
    let mut toolbar = UiNode::new("inline.palette.toolbar", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            justify_content: UiJustify::Center,
            gap: if compact { 2.0 } else { 3.0 },
            padding: UiSpacing::xy(6.0, 3.0),
            ..UiLayout::fixed(0.0, tool_size + 6.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_style(UiStyle {
            fill: TOOLBAR_FILL,
            border: TOOLBAR_BORDER,
            text: TEXT,
            border_width: 0.0,
            radius: 0.0,
            opacity: 1.0,
        });
    let is_rename = params.state.rename.is_some();
    for tool in TOOLS {
        let (_, enabled) = enabled_tools(has_selection, params.selected_locked, params.can_paste)
            .into_iter()
            .find(|(id, _)| *id == tool.id)
            .unwrap_or((tool.id, false));
        let tooltip = if enabled {
            tool.tooltip_key
        } else {
            tool.disabled_key
        };
        let mut button = tool_button(tool, tool_size, enabled && !is_rename, tooltip);
        if tool.id == "rename" && is_rename {
            button = button.with_class("inline-palette-active");
        }
        toolbar = toolbar.with_child(button);
    }
    panel = panel.with_child(toolbar);

    if let Some(rename) = params.state.rename.as_ref() {
        let field = UiNode::text_input(
            "inline.palette.rename.input",
            UiTextInput {
                value_key: "inline.palette.rename.value".to_string(),
                placeholder_key: Some("inline_palette.rename.placeholder".to_string()),
                max_length: 128,
                multiline: false,
                password: false,
                submit_command: Some("inline-palette.rename.commit".to_string()),
            },
        )
        .with_class("inline-palette-input")
        .with_style(input_style())
        .with_text_style(UiTextStyle::body(TEXT))
        .with_text_value(rename.value.clone())
        .with_layout(UiLayout::fixed(0.0, 26.0).with_width_mode(UiSizeMode::Fill))
        .focusable();
        let actions = UiNode::row(
            "inline.palette.rename.actions",
            [
                mini_button(
                    "inline.palette.rename.apply".to_string(),
                    "inline_palette.rename.apply",
                    "inline-palette.rename.commit".to_string(),
                    true,
                    "inline_palette.rename.apply_tip",
                    true,
                    true,
                    compact,
                ),
                mini_button(
                    "inline.palette.rename.cancel".to_string(),
                    "inline_palette.rename.cancel",
                    "inline-palette.rename.cancel".to_string(),
                    true,
                    "inline_palette.rename.cancel_tip",
                    false,
                    true,
                    compact,
                ),
            ],
        )
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 4.0,
            ..UiLayout::fixed(0.0, 26.0).with_width_mode(UiSizeMode::Fill)
        });
        let rename_panel = UiNode::new("inline.palette.rename", UiNodeKind::Panel)
            .with_layout(UiLayout {
                flow: UiFlow::Column,
                gap: 6.0,
                padding: UiSpacing::same(8.0),
                grow: 1.0,
                ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
            })
            .with_child(label_key(
                "inline.palette.rename.title",
                "inline_palette.rename.title",
                TEXT,
                11.0,
            ))
            .with_child(field)
            .with_child(label_key(
                "inline.palette.rename.hint",
                "inline_palette.rename.hint",
                MUTED,
                9.5,
            ))
            .with_child(actions);
        panel = panel.with_child(rename_panel);
    } else {
        panel = panel.with_child(super::pages::build_page_body(
            params,
            compact,
            has_selection,
        ));
    }

    let mut surface = UiSurface::new("editor.inline.palette", params.palette, panel);
    surface.style_sheet = inline_palette_style_sheet();
    surface.retained_tooltips = true;
    surface
}

fn inline_palette_style_sheet() -> UiStyleSheet {
    UiStyleSheet {
        rules: vec![
            UiStyleRule::new(
                UiStyleSelector::Class("inline-palette-action".to_string()),
                UiStylePatch {
                    fill: Some(BUTTON_HOVER),
                    border: Some(ACCENT),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Hovered),
            UiStyleRule::new(
                UiStyleSelector::Class("inline-palette-icon".to_string()),
                UiStylePatch {
                    fill: Some(BUTTON_HOVER),
                    border: Some(ACCENT),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Hovered),
            UiStyleRule::new(
                UiStyleSelector::Class("inline-palette-mini".to_string()),
                UiStylePatch {
                    fill: Some(BUTTON_HOVER),
                    border: Some(ACCENT),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Hovered),
            UiStyleRule::new(
                UiStyleSelector::Class("inline-palette-active".to_string()),
                UiStylePatch {
                    fill: Some(ACTIVE_FILL),
                    border: Some(ACTIVE_BORDER),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Always),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::primitive_create::{primitive_key, primitive_slug};
    use raf_core::scene::Primitive;

    #[test]
    fn every_primitive_spec_resolves_a_slug_and_label() {
        for spec in PRIMITIVE_SPECS {
            assert!(!primitive_slug(spec.primitive).is_empty());
            assert!(!primitive_key(spec.primitive).is_empty());
        }
        assert!(PRIMITIVE_SPECS
            .iter()
            .any(|spec| spec.primitive == Primitive::Cube));
    }

    #[test]
    fn placement_stays_inside_compact_window() {
        let state = InlinePaletteState::default();
        let window = EditorRect::new(0.0, 0.0, 320.0, 420.0);
        let layout = place_inline_palette(
            window,
            [310.0, 410.0],
            &state,
            &[],
            Language::English,
            false,
        );
        assert!(layout.compact);
        assert!(layout.rect.x >= window.x - 0.01);
        assert!(layout.rect.y >= window.y - 0.01);
        assert!(layout.rect.x + layout.rect.width <= window.width + 0.01);
        assert!(layout.rect.y + layout.rect.height <= window.height + 0.01);
    }
}
