//! Lightweight retained UI surface for ApiGraphicBasic.
//!
//! This is the retained UI contract for editor chrome and canvas
//! overlays. It stores layout and text keys as data, compiles one retained
//! paint list, and produces shared ApiGraphicBasic paint commands for the
//! native executors while the CPU recovery host consumes the same list.

mod application_menu;
mod authoring_gallery;
mod compilation;
mod cost_observation;
mod cpu_host;
mod cpu_renderer;
mod diagnostics;
mod direct_host;
mod effects;
mod flow_sizing;
#[cfg(not(target_arch = "wasm32"))]
mod host_frame_capture;
mod image_layout;
mod images;
mod inspection;
pub mod loading;
mod native_input;
#[cfg(not(target_arch = "wasm32"))]
mod native_window;
#[cfg(feature = "agb-probe-fixtures")]
pub mod native_workload;
mod paint_motion;
mod presentation;
mod presentation_lifecycle;
mod product_paint;
mod quality;
mod regional_layout;
mod regional_paint;
mod render;
mod text_atlas;

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

pub use application_menu::NativeWindowApplicationMenuAdapter;
pub use authoring_gallery::component_gallery;
pub use compilation::UiSurfaceCompileMetrics;
pub use cpu_host::{CpuUiSurfaceHost, DirectUiSurfaceCpuFrame};
pub use cpu_renderer::{UiSurfaceCpuMetrics, UiSurfaceCpuRenderer};
pub use diagnostics::UiSurfaceDiagnostics;
pub use direct_host::{DirectUiSurfaceFrame, DirectUiSurfaceHost};
pub use effects::{UiPaintEffects, UiPaintKey, UiRoundedClip, UiSurfaceEffects};
pub use images::{UiSurfaceImageData, UiSurfaceImageStore};
pub use inspection::{
    inspect_surface, UiAuthoringIssue, UiAuthoringIssueKind, UiImageInspection, UiNodeInspection,
    UiSurfaceInspection,
};
pub use native_input::NativeUiInputBridge;
pub use presentation::{
    UiSurfaceDrawList, UiSurfaceImageQuad, UiSurfacePaintCommand, UiSurfaceQuad, UiSurfaceStroke,
    UiSurfaceTextQuad,
};
pub use product_paint::UiPaintMetrics;
pub use quality::{cpu_quality_matrix, craftsmanship_gallery, UiSurfaceQualitySample};

// Native presentation, application menus and surface recovery name the native
// AuraRafi backend, which ApiGraphicBasic only compiles for non-web targets.
// `raf_web` builds this crate for wasm and never consumes these types.
#[cfg(not(target_arch = "wasm32"))]
pub use application_menu::NativeApplicationMenuAdapter;
#[cfg(not(target_arch = "wasm32"))]
pub use native_window::{
    NativeCursorLease, NativeGraphicsContext, NativePresentMode, NativeUiWindowConfig,
    NativeUiWindowHost, NativeWindowCommandResult,
};
#[cfg(not(target_arch = "wasm32"))]
pub use presentation_lifecycle::{
    PresentationDecision, PresentationFault, PresentationHealth, PresentationPolicy,
    PresentationRecovery,
};
pub use raf_ui::{
    BottomDockLayout, DockDropTarget, DockLayout, DockLayoutEntry, DockLayoutFrame, DockPanel,
    DockSide, DockTab, DockTabGroup, DockWorkspaceController, DockWorkspaceEvent, FloatingPanel,
    StudioUiPalette, UiAccessibilityRole, UiAction, UiAlign, UiColorMode, UiColorPicker,
    UiColorPickerHit, UiCompactMode, UiControl, UiControlState, UiCursorIcon, UiDensityContract,
    UiDispatchedAction, UiDocumentUpdate, UiDocumentUpdateError, UiEnvironment, UiEventBinding,
    UiEventKind, UiFlow, UiFocusPolicy, UiFocusState, UiFontWeight, UiGeometrySnap, UiGridLayout,
    UiHitRegion, UiHitResult, UiHitTestMode, UiIcon, UiIconId, UiIconSize, UiImage, UiImageFit,
    UiImageSource, UiInputState, UiInteractionState, UiJustify, UiLayout, UiNode, UiNodeKind,
    UiOverflow, UiPointerButton, UiPositionMode, UiRange, UiRangeOrientation, UiRect,
    UiResponsiveRule, UiSamplingMode, UiScrollAxis, UiSelect, UiSelectOption, UiSizeMode,
    UiSkeleton, UiSkeletonShape, UiSpacing, UiStyle, UiStylePatch, UiStyleRule, UiStyleRuleState,
    UiStyleSelector, UiStyleSheet, UiSurfaceMaterial, UiTextAtlasRequest, UiTextEditState,
    UiTextInput, UiTextOverflow, UiTextRole, UiTextStyle, UiTheme, UiThemeMetrics, UiToggle,
    UiTogglePresentation, UiTokens, UiTween, UiVirtualRange, UiVisualState,
    BOTTOM_DOCK_LAYOUT_VERSION, FLOATING_PANEL_RESIZE_HANDLE_SIZE, FLOATING_PANEL_TITLE_BAR_HEIGHT,
};
use render::effective_accessibility_role;
pub use render::{UiLayoutBox, UiScrollMetrics, UiSurfaceFrame};
pub use text_atlas::{UiTextAtlas, UiTextAtlasRect, UiTextAtlasSlot, UiTextAtlasSyncStats, UiTextFit};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiSurface {
    pub id: String,
    pub palette: StudioUiPalette,
    #[serde(default)]
    pub theme: UiTheme,
    pub root: UiNode,
    pub style_sheet: UiStyleSheet,
    #[serde(default = "default_retained_tooltips")]
    pub retained_tooltips: bool,
}

fn default_retained_tooltips() -> bool {
    true
}

impl UiSurface {
    pub fn new(id: impl Into<String>, palette: StudioUiPalette, root: UiNode) -> Self {
        // The graphite palette is a dark family of its own. Give its surfaces a
        // matching theme so implicit/default styles do not fall back to the
        // blue-tinted IndustrialDark tokens.
        let theme = if matches!(palette, StudioUiPalette::StudioGray) {
            UiTheme::raf_ui().with_dark_tokens(palette.tokens())
        } else {
            UiTheme::raf_ui()
        };
        Self {
            id: id.into(),
            palette,
            theme,
            root,
            style_sheet: UiStyleSheet::default(),
            retained_tooltips: true,
        }
    }

    pub fn from_document(document: &raf_ui::UiDocument, palette: StudioUiPalette) -> Self {
        Self::new(document.id.0.to_string(), palette, document.root.clone())
            .with_theme(document.theme.clone())
            .with_style_sheet(document.style_sheet.clone())
    }

    pub fn with_theme(mut self, theme: UiTheme) -> Self {
        self.theme = theme;
        self
    }

    pub fn with_style_sheet(mut self, style_sheet: UiStyleSheet) -> Self {
        self.style_sheet = style_sheet;
        self
    }

    pub fn with_retained_tooltips(mut self, enabled: bool) -> Self {
        self.retained_tooltips = enabled;
        self
    }

    pub fn theme_tokens(&self, environment: UiEnvironment) -> UiTokens {
        let system_dark = matches!(
            self.palette,
            StudioUiPalette::IndustrialDark | StudioUiPalette::StudioGray
        );
        self.theme.tokens_for(environment.color_mode, system_dark)
    }

    pub fn build_frame(&self, width: u32, height: u32, clear_color: [u8; 4]) -> UiSurfaceFrame {
        self.build_frame_with_visual_state(width, height, clear_color, UiVisualState::default())
    }

    pub fn build_frame_with_visual_state(
        &self,
        width: u32,
        height: u32,
        clear_color: [u8; 4],
        visual_state: UiVisualState<'_>,
    ) -> UiSurfaceFrame {
        self.build_frame_with_state(
            width,
            height,
            clear_color,
            visual_state,
            &UiControlState::default(),
        )
    }

    pub fn build_frame_with_state(
        &self,
        width: u32,
        height: u32,
        clear_color: [u8; 4],
        visual_state: UiVisualState<'_>,
        control_state: &UiControlState,
    ) -> UiSurfaceFrame {
        self.build_frame_with_state_and_tooltip_alpha(
            width,
            height,
            clear_color,
            visual_state,
            control_state,
            1.0,
        )
    }

    pub fn build_frame_with_state_and_tooltip_alpha(
        &self,
        width: u32,
        height: u32,
        clear_color: [u8; 4],
        visual_state: UiVisualState<'_>,
        control_state: &UiControlState,
        tooltip_alpha: f32,
    ) -> UiSurfaceFrame {
        self.build_frame_with_state_and_tooltip_alpha_and_pointer(
            width,
            height,
            clear_color,
            visual_state,
            control_state,
            tooltip_alpha,
            None,
        )
    }

    pub fn build_frame_with_state_and_tooltip_alpha_and_pointer(
        &self,
        width: u32,
        height: u32,
        clear_color: [u8; 4],
        visual_state: UiVisualState<'_>,
        control_state: &UiControlState,
        tooltip_alpha: f32,
        pointer_position: Option<[f32; 2]>,
    ) -> UiSurfaceFrame {
        self.build_frame_with_state_and_tooltip_alpha_and_pointer_with_text_scale(
            width,
            height,
            clear_color,
            visual_state,
            control_state,
            tooltip_alpha,
            pointer_position,
            1.0,
        )
    }

    pub(crate) fn build_frame_with_state_and_tooltip_alpha_and_pointer_with_text_scale(
        &self,
        width: u32,
        height: u32,
        clear_color: [u8; 4],
        visual_state: UiVisualState<'_>,
        control_state: &UiControlState,
        tooltip_alpha: f32,
        pointer_position: Option<[f32; 2]>,
        text_scale: f32,
    ) -> UiSurfaceFrame {
        let mut frame = render::build_surface_frame(
            &self.root,
            &self.style_sheet,
            visual_state,
            control_state,
            width,
            height,
            clear_color,
            text_scale,
        );
        frame.tokens = self.theme.tokens_for(
            match self.palette {
                StudioUiPalette::IndustrialDark | StudioUiPalette::StudioGray => UiColorMode::Dark,
                StudioUiPalette::PaperLight => UiColorMode::Light,
            },
            matches!(
                self.palette,
                StudioUiPalette::IndustrialDark | StudioUiPalette::StudioGray
            ),
        );
        if self.retained_tooltips {
            append_hover_tooltip(
                &mut frame,
                visual_state,
                self.palette,
                tooltip_alpha,
                pointer_position,
            );
        }
        frame
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn build_frame_with_intrinsic_sizes(
        &self,
        width: u32,
        height: u32,
        clear_color: [u8; 4],
        visual_state: UiVisualState<'_>,
        control_state: &UiControlState,
        tooltip_alpha: f32,
        pointer_position: Option<[f32; 2]>,
        intrinsic_sizes: &HashMap<String, [f32; 2]>,
    ) -> UiSurfaceFrame {
        self.build_frame_with_intrinsic_sizes_and_text_scale(
            width,
            height,
            clear_color,
            visual_state,
            control_state,
            tooltip_alpha,
            pointer_position,
            intrinsic_sizes,
            1.0,
        )
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn build_frame_with_intrinsic_sizes_and_text_scale(
        &self,
        width: u32,
        height: u32,
        clear_color: [u8; 4],
        visual_state: UiVisualState<'_>,
        control_state: &UiControlState,
        tooltip_alpha: f32,
        pointer_position: Option<[f32; 2]>,
        intrinsic_sizes: &HashMap<String, [f32; 2]>,
        text_scale: f32,
    ) -> UiSurfaceFrame {
        let mut frame = render::build_surface_frame_with_intrinsic_sizes(
            &self.root,
            &self.style_sheet,
            visual_state,
            control_state,
            width,
            height,
            clear_color,
            text_scale,
            intrinsic_sizes,
        );
        frame.tokens = self.theme.tokens_for(
            match self.palette {
                StudioUiPalette::IndustrialDark | StudioUiPalette::StudioGray => UiColorMode::Dark,
                StudioUiPalette::PaperLight => UiColorMode::Light,
            },
            matches!(
                self.palette,
                StudioUiPalette::IndustrialDark | StudioUiPalette::StudioGray
            ),
        );
        if self.retained_tooltips {
            append_hover_tooltip(
                &mut frame,
                visual_state,
                self.palette,
                tooltip_alpha,
                pointer_position,
            );
        }
        frame
    }

    pub fn hit_test<'a>(
        &'a self,
        layout_boxes: &'a [UiLayoutBox],
        point: [f32; 2],
    ) -> Option<&'a UiLayoutBox> {
        layout_boxes
            .iter()
            .enumerate()
            .filter(|(_, layout_box)| {
                layout_box.interactive
                    && !layout_box.disabled
                    && layout_box.rect.contains(point)
                    && layout_box.clip_rect.contains(point)
            })
            .max_by_key(|(sequence, layout_box)| (layout_box.z_index, *sequence))
            .map(|(_, layout_box)| layout_box)
    }

    pub fn hit_test_regions(
        &self,
        hit_regions: &[UiHitRegion],
        point: [f32; 2],
    ) -> Option<UiHitResult> {
        raf_ui::hit_test(hit_regions, point, UiHitTestMode::InteractiveOnly)
    }
}

fn tooltip_key_for_node(node: &UiNode, id: &str) -> Option<String> {
    if node.id == id {
        return node.tooltip_key.clone();
    }
    node.children
        .iter()
        .find_map(|child| tooltip_key_for_node(child, id))
}

fn tooltip_value_for_node(node: &UiNode, id: &str) -> Option<String> {
    if node.id == id {
        return node.tooltip_value.clone();
    }
    node.children
        .iter()
        .find_map(|child| tooltip_value_for_node(child, id))
}

fn append_hover_tooltip(
    frame: &mut UiSurfaceFrame,
    visual_state: UiVisualState<'_>,
    palette: StudioUiPalette,
    tooltip_alpha: f32,
    pointer_position: Option<[f32; 2]>,
) {
    if tooltip_alpha <= 0.001 {
        return;
    }
    let target_id = visual_state
        .hovered_id
        .filter(|id| !id.starts_with("__rafui.tooltip"));
    let Some(target_id) = target_id else { return };
    let Some(target) = frame
        .layout_boxes
        .iter()
        .find(|entry| {
            entry.id == target_id
                && entry.interactive
                && !entry.disabled
                && (entry.tooltip_key.is_some() || entry.tooltip_value.is_some())
        })
        .cloned()
    else {
        return;
    };
    let tooltip_key = target.tooltip_key.clone();
    let tooltip_value = target.tooltip_value.clone();
    if tooltip_key.is_none() && tooltip_value.is_none() {
        return;
    }
    let Some(bounds) = frame
        .layout_boxes
        .iter()
        .find(|entry| entry.kind == UiNodeKind::Root)
        .map(|entry| entry.rect)
    else {
        return;
    };

    let tooltip_size = [96.0_f32.min(bounds.width.max(1.0)), 24.0_f32];
    let gap = 8.0;
    let _ = pointer_position;
    let anchor = pointer_position
        .map(|point| UiRect::new(point[0], point[1], 1.0, 1.0))
        .unwrap_or(target.rect);
    frame.tooltip_anchor = Some(anchor);
    let anchor_x = anchor.x;
    let below_y = anchor.bottom() + gap;
    let above_y = anchor.y - tooltip_size[1] - gap;
    let y = if below_y + tooltip_size[1] <= bounds.bottom() - 4.0 {
        below_y
    } else {
        above_y
    };
    let rect = UiRect::new(anchor_x, y, tooltip_size[0], tooltip_size[1])
        .clamp_inside(bounds.shrink(UiSpacing::same(4.0)));
    let tooltip_alpha = tooltip_alpha.clamp(0.0, 1.0);
    let tokens = palette.tokens();
    let text_color = tokens.text;
    let tooltip_id = "__rafui.tooltip".to_string();
    frame.layout_boxes.push(UiLayoutBox {
        focused: false,
        visual: raf_ui::UiVisual::default(),
        rounded_clips: Vec::new(),
        id: tooltip_id.clone(),
        kind: UiNodeKind::Tooltip,
        text_key: tooltip_key.clone(),
        text_value: tooltip_value.clone(),
        tooltip_key: None,
        tooltip_value: None,
        rect,
        content_rect: rect,
        clip_rect: bounds,
        interactive: false,
        text_selectable: false,
        focusable: false,
        disabled: false,
        invalid: false,
        accessibility_label_key: None,
        accessibility_role: UiAccessibilityRole::Status,
        accessibility_description_key: None,
        accessibility_expanded: None,
        accessibility_checked: None,
        accessibility_selected: None,
        z_index: i16::MAX,
        width_mode: UiSizeMode::FitContent,
        height_mode: UiSizeMode::FitContent,
        material: UiSurfaceMaterial::TranslucentRaised,
        style: UiStyle {
            fill: tokens.surface_raised,
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: 4.0,
            opacity: tooltip_alpha,
        },
        text_style: Some(UiTextStyle {
            role: UiTextRole::Tooltip,
            size_px: 10.5,
            line_height_px: 14.0,
            weight: UiFontWeight::Regular,
            color: text_color,
            inherit_color: false,
        }),
        text_overflow: UiTextOverflow::Clip,
        icon: None,
        control: UiControl::None,
        text_edit: None,
        ime_preedit: None,
    });
    frame.text_requests.push(UiTextAtlasRequest::new(
        tooltip_id,
        tooltip_key
            .or(tooltip_value)
            .expect("tooltip has a key or literal value"),
        UiTextStyle {
            role: UiTextRole::Tooltip,
            size_px: 10.5,
            line_height_px: 14.0,
            weight: UiFontWeight::Regular,
            color: text_color,
            inherit_color: false,
        },
        (bounds.width - 8.0).max(1.0),
    ));
}

fn apply_high_contrast(frame: &mut UiSurfaceFrame, palette: StudioUiPalette) {
    let foreground = match palette {
        StudioUiPalette::IndustrialDark | StudioUiPalette::StudioGray => [255, 255, 255, 255],
        StudioUiPalette::PaperLight => [0, 0, 0, 255],
    };
    for layout in &mut frame.layout_boxes {
        if layout.interactive || layout.focusable {
            layout.style.border = foreground;
            layout.style.border_width = layout.style.border_width.max(1.0);
        }
        if layout.text_style.is_some() && layout.style.text[3] > 0 {
            layout.style.text = foreground;
        }
    }
    for request in &mut frame.text_requests {
        if request.style.color[3] > 0 {
            request.style.color = foreground;
        }
    }
}

/// Resolves semantic RafUI materials into concrete paint colors before the
/// shared draw list is built. This keeps alpha policy inside ApiGraphicBasic
/// and guarantees that GPU and CPU compositors consume identical results.
fn apply_surface_materials(
    frame: &mut UiSurfaceFrame,
    surface: &UiSurface,
    environment: UiEnvironment,
) {
    let palette = surface.palette;
    let tokens = surface.theme_tokens(environment);
    frame.tokens = tokens;
    for layout in &mut frame.layout_boxes {
        if layout.id.starts_with("__rafui.scrollbar.") {
            let active = layout.style.fill == [232, 133, 28, 255];
            if layout.id.ends_with(".thumb") {
                layout.style.fill = if active {
                    tokens.chrome().scrollbar_hover
                } else {
                    tokens.chrome().scrollbar
                };
                layout.style.border = tokens.chrome().divider;
            } else if layout.style.fill[3] > 0 {
                layout.style.fill = tokens.surface_raised;
            }
        }
    }
    let force_opaque = environment.high_contrast || environment.reduce_transparency;
    for layout in &mut frame.layout_boxes {
        let material = layout.material;
        if material == UiSurfaceMaterial::Opaque {
            continue;
        }

        if material == UiSurfaceMaterial::BackdropScrim {
            if layout.style.fill[3] == 0 {
                layout.style.fill = tokens.background;
            }
            let scrim_alpha = if force_opaque {
                224
            } else {
                match palette {
                    StudioUiPalette::IndustrialDark | StudioUiPalette::StudioGray => 176,
                    StudioUiPalette::PaperLight => 128,
                }
            };
            layout.style.fill[3] = layout.style.fill[3].min(scrim_alpha);
            continue;
        }

        let fill_alpha = if force_opaque {
            255
        } else {
            match (palette, material) {
                (
                    StudioUiPalette::IndustrialDark | StudioUiPalette::StudioGray,
                    UiSurfaceMaterial::TranslucentChrome,
                ) => 220,
                (
                    StudioUiPalette::IndustrialDark | StudioUiPalette::StudioGray,
                    UiSurfaceMaterial::TranslucentRaised,
                ) => 236,
                (
                    StudioUiPalette::IndustrialDark | StudioUiPalette::StudioGray,
                    UiSurfaceMaterial::ModalSurface,
                ) => 246,
                (StudioUiPalette::PaperLight, UiSurfaceMaterial::TranslucentChrome) => 244,
                (StudioUiPalette::PaperLight, UiSurfaceMaterial::TranslucentRaised) => 249,
                (StudioUiPalette::PaperLight, UiSurfaceMaterial::ModalSurface) => 252,
                _ => 255,
            }
        };
        if layout.style.fill[3] > 0 {
            layout.style.fill[3] = if force_opaque {
                fill_alpha
            } else {
                layout.style.fill[3].min(fill_alpha)
            };
        }

        if layout.style.border_width > 0.0 && layout.style.border[3] > 0 {
            let alpha = if force_opaque {
                255
            } else {
                match palette {
                    StudioUiPalette::IndustrialDark | StudioUiPalette::StudioGray => 72,
                    StudioUiPalette::PaperLight => 88,
                }
            };
            layout.style.border[3] = if force_opaque {
                alpha
            } else {
                layout.style.border[3].min(alpha)
            };
        }
    }
}

/// Applies the legacy experimental theme control as a small, global warmth
/// pass. Keeping it in the shared frame stage makes the preview consistent in
/// both ApiGraphicBasic composition and the CPU recovery path, while leaving
/// semantic accents (orange, status colors, and world axes) intact.
fn apply_experimental_tint(
    frame: &mut UiSurfaceFrame,
    palette: StudioUiPalette,
    strength_percent: f32,
) {
    let strength = (strength_percent / 100.0).clamp(0.0, 1.0);
    if strength <= f32::EPSILON {
        return;
    }
    let tokens = palette.tokens();
    let neutral_colors = [
        tokens.background,
        tokens.surface,
        tokens.surface_alt,
        tokens.surface_raised,
        tokens.canvas,
        tokens.border,
        tokens.text,
        tokens.text_muted,
    ];
    let tint = match palette {
        StudioUiPalette::IndustrialDark | StudioUiPalette::StudioGray => [118, 84, 49, 255],
        StudioUiPalette::PaperLight => [255, 238, 211, 255],
    };
    for layout in &mut frame.layout_boxes {
        layout.style.fill =
            tint_neutral_color(layout.style.fill, &neutral_colors, tint, strength * 0.18);
        layout.style.border =
            tint_neutral_color(layout.style.border, &neutral_colors, tint, strength * 0.28);
        layout.style.text =
            tint_neutral_color(layout.style.text, &neutral_colors, tint, strength * 0.1);
    }
    for request in &mut frame.text_requests {
        request.style.color =
            tint_neutral_color(request.style.color, &neutral_colors, tint, strength * 0.1);
    }
}

fn tint_neutral_color(
    color: [u8; 4],
    neutral_colors: &[[u8; 4]],
    tint: [u8; 4],
    amount: f32,
) -> [u8; 4] {
    if color[3] == 0 || !neutral_colors.contains(&color) {
        return color;
    }
    let amount = amount.clamp(0.0, 1.0);
    [
        blend_channel(color[0], tint[0], amount),
        blend_channel(color[1], tint[1], amount),
        blend_channel(color[2], tint[2], amount),
        color[3],
    ]
}

fn blend_channel(base: u8, target: u8, amount: f32) -> u8 {
    (f32::from(base) + (f32::from(target) - f32::from(base)) * amount)
        .round()
        .clamp(0.0, 255.0) as u8
}

/// Stateful companion for a retained `UiSurface`.
///
/// The surface itself stays serializable and declarative. This session owns
/// only frame-local interaction and text-cache state, so it can be recreated
/// when an editor workspace changes without invalidating persisted layouts.
#[derive(Debug, Clone, Default)]
pub struct UiSurfaceSession {
    regional_layout: regional_layout::UiRegionalLayoutCache,
    pub performance: raf_ui::UiPerformanceMonitor,
    pub text_atlas: UiTextAtlas,
    pub interaction: UiInteractionState,
    pub focus_policy: UiFocusPolicy,
    tooltip_motion: UiTween,
    paint_motion: paint_motion::UiPaintMotion,
    reduced_motion: bool,
    high_contrast: bool,
    last_input_time_seconds: f64,
    tooltip_input_seen: bool,
    tooltip_hover_pending: bool,
    last_raster_scale: f32,
    environment: UiEnvironment,
}

impl UiSurfaceSession {
    pub fn transient_motion_revision(&self) -> u32 {
        self.tooltip_motion.value().to_bits()
    }

    /// Monotonic revision of interpolated per-node paint state. Hosts use it in
    /// their produced-paint fingerprint so a live transition keeps requesting
    /// new commands while a settled surface stays reusable.
    pub fn paint_motion_revision(&self) -> u64 {
        self.paint_motion.revision()
    }

    /// True while RafUI still has a tooltip transition that needs another
    /// retained frame. Native hosts use this to keep event-driven rendering
    /// alive until the interaction settles.
    pub fn has_active_motion(&self) -> bool {
        // A tooltip waiting out its hover-intent delay still needs frames: the
        // delay is measured in input time, so an event-driven host that stops
        // rendering as soon as the hover tween settles would never reach it.
        self.tooltip_hover_pending
            || !self.tooltip_motion.is_settled()
            || self.paint_motion.has_active_motion()
    }

    /// Keeps an event-driven native host rendering while a text-editing key
    /// is held and RafUI's repeat timer is active.
    pub fn has_active_text_repeat(&self) -> bool {
        self.interaction.has_active_text_repeat()
    }

    /// Lets a native host honor `UiEnvironment::prefers_reduced_motion`
    /// without coupling the retained surface to a windowing API.
    pub fn set_reduced_motion(&mut self, reduced_motion: bool) {
        self.reduced_motion = reduced_motion;
        self.environment.prefers_reduced_motion = reduced_motion;
    }

    pub fn set_high_contrast(&mut self, high_contrast: bool) {
        self.high_contrast = high_contrast;
        self.environment.high_contrast = high_contrast;
    }

    pub fn environment(&self) -> UiEnvironment {
        self.environment
    }

    pub fn set_environment(&mut self, environment: UiEnvironment) {
        self.environment = environment;
        self.reduced_motion = environment.prefers_reduced_motion;
        self.high_contrast = environment.high_contrast;
    }

    pub fn high_contrast(&self) -> bool {
        self.high_contrast
    }

    pub fn reduce_transparency(&self) -> bool {
        self.environment.reduce_transparency
    }

    pub fn text_scale(&self) -> f32 {
        self.environment.text_scale()
    }

    pub fn environment_theme_experimental(&self) -> f32 {
        self.environment.theme_experimental.clamp(0.0, 100.0)
    }

    /// Resets transient interaction when a host swaps the document's logical
    /// content, such as changing Agent sessions or message pages.
    pub fn reset_interaction_for_surface_change(&mut self, scroll_id: Option<&str>) {
        self.interaction.reset_for_surface_change();
        if let Some(scroll_id) = scroll_id {
            self.interaction.controls.reset_scroll(scroll_id);
        }
        self.tooltip_motion.set_immediate(0.0);
        self.tooltip_hover_pending = false;
        self.paint_motion.reset();
        self.last_input_time_seconds = 0.0;
        self.tooltip_input_seen = false;
    }

    pub fn hovered_tooltip_key(&self, surface: &UiSurface) -> Option<String> {
        let hovered = self.interaction.focus.hovered.as_deref()?;
        tooltip_key_for_node(&surface.root, hovered)
    }

    pub fn hovered_tooltip_value(&self, surface: &UiSurface) -> Option<String> {
        let hovered = self.interaction.focus.hovered.as_deref()?;
        tooltip_value_for_node(&surface.root, hovered)
    }

    pub fn cursor_hint(&self, surface: &UiSurface) -> raf_ui::UiCursorIcon {
        self.interaction.cursor_hint(&surface.root)
    }

    pub fn captures_keyboard_input(&self, surface: &UiSurface) -> bool {
        self.interaction.captures_keyboard_input(&surface.root)
    }

    pub fn build_frame(
        &mut self,
        surface: &UiSurface,
        width: u32,
        height: u32,
        clear_color: [u8; 4],
    ) -> UiSurfaceFrame {
        let frame = self.build_layout_frame_at_scale(surface, width, height, clear_color, 1.0);
        self.text_atlas.sync(&frame.text_requests);
        frame
    }

    /// Builds only the retained layout and input data. Presentation hosts use
    /// this as their cacheable stage before resolving text and compiling paint
    /// geometry for a CPU or GPU target.
    pub fn build_layout_frame_at_scale(
        &mut self,
        surface: &UiSurface,
        width: u32,
        height: u32,
        clear_color: [u8; 4],
        raster_scale: f32,
    ) -> UiSurfaceFrame {
        if !surface.retained_tooltips {
            self.tooltip_hover_pending = false;
            self.tooltip_motion.set_immediate(0.0);
        }
        let raster_scale = raster_scale.clamp(1.0, 4.0);
        self.last_raster_scale = raster_scale;
        let tooltip_alpha = if !self.tooltip_input_seen && self.interaction.focus.hovered.is_some()
        {
            // Deterministic/headless callers may set a hover target directly
            // without sending a native input snapshot. Preserve that useful
            // API while real pointer input still uses the hover-intent delay.
            1.0
        } else {
            self.tooltip_motion.value()
        };
        let text_scale = self.text_scale();
        let mut frame = self.regional_layout.build(
            &surface.root,
            &surface.style_sheet,
            UiVisualState::from_focus(&self.interaction.focus),
            &self.interaction.controls,
            width,
            height,
            clear_color,
            text_scale,
            &HashMap::new(),
            &mut self.performance,
        );
        if surface.retained_tooltips {
            append_hover_tooltip(
                &mut frame,
                UiVisualState::from_focus(&self.interaction.focus),
                surface.palette,
                tooltip_alpha,
                self.interaction.pointer_position(),
            );
        }
        apply_experimental_tint(
            &mut frame,
            surface.palette,
            self.environment_theme_experimental(),
        );
        apply_surface_materials(&mut frame, surface, self.environment);
        if self.high_contrast {
            apply_high_contrast(&mut frame, surface.palette);
        }
        if raster_scale > 1.0 {
            frame.text_requests = frame
                .text_requests
                .iter()
                .map(|request| request.scaled_for_raster(raster_scale))
                .collect();
        }
        let has_intrinsic_sizing = frame.layout_boxes.iter().any(|layout| {
            matches!(
                layout.width_mode,
                UiSizeMode::FitContent | UiSizeMode::MinContent | UiSizeMode::MaxContent
            ) || matches!(
                layout.height_mode,
                UiSizeMode::FitContent | UiSizeMode::MinContent | UiSizeMode::MaxContent
            )
        });
        for metrics in &frame.scroll_metrics {
            if has_intrinsic_sizing {
                self.interaction
                    .controls
                    .set_scroll_metrics_preserving_offset(metrics.id.clone(), metrics.max_offset);
            } else {
                self.interaction
                    .controls
                    .set_scroll_metrics(metrics.id.clone(), metrics.max_offset);
            }
        }
        self.reconcile_focus(&frame);
        self.paint_motion
            .snap_to_current_styles(surface, UiVisualState::from_focus(&self.interaction.focus));
        frame
    }

    /// Refreshes current paint state over retained geometry. Focus, hover,
    /// caret, and selection changes may alter colors or text quads without
    /// rebuilding layout or replacing hit-region geometry.
    pub(super) fn refresh_paint_frame(
        &mut self,
        surface: &UiSurface,
        retained: &UiSurfaceFrame,
    ) -> UiSurfaceFrame {
        let mut frame = retained.clone();
        frame
            .layout_boxes
            .retain(|layout| layout.id != "__rafui.tooltip");
        frame
            .text_requests
            .retain(|request| request.node_id != "__rafui.tooltip");
        frame.tooltip_anchor = None;

        fn index_nodes<'a>(
            node: &'a UiNode,
            nodes: &mut std::collections::HashMap<&'a str, &'a UiNode>,
        ) {
            nodes.insert(node.id.as_str(), node);
            for child in &node.children {
                index_nodes(child, nodes);
            }
        }
        let mut nodes = std::collections::HashMap::new();
        index_nodes(&surface.root, &mut nodes);

        for layout in &mut frame.layout_boxes {
            let Some(&node) = nodes.get(layout.id.as_str()) else {
                continue;
            };
            layout.focused = self.interaction.focus.focused.as_deref() == Some(node.id.as_str());
            layout.visual = node.visual.clone();
            layout.kind = node.kind;
            layout.text_key = node.text_key.clone();
            layout.text_value = node.text_value.clone();
            layout.tooltip_key = node.tooltip_key.clone();
            layout.tooltip_value = node.tooltip_value.clone();
            layout.interactive = node.interactive;
            layout.text_selectable = node.text_selectable;
            layout.focusable = node.focusable;
            layout.disabled = node.disabled;
            layout.invalid = node.invalid;
            layout.accessibility_label_key =
                node.accessibility_label_key
                    .clone()
                    .or_else(|| match &node.control {
                        UiControl::Image(image) => image.options.alt_text_key.clone(),
                        _ => None,
                    });
            layout.accessibility_role = effective_accessibility_role(node);
            layout.accessibility_description_key = node.accessibility_description_key.clone();
            layout.accessibility_expanded = node
                .accessibility_expanded
                .or_else(|| node.control.select().map(|select| select.open));
            layout.accessibility_checked = node
                .accessibility_checked
                .or_else(|| node.control.toggle().map(|toggle| toggle.value));
            layout.accessibility_selected = node.accessibility_selected;
            layout.material = node.material;
            layout.text_style = node.text_style;
            layout.text_overflow = node.text_overflow;
            layout.icon = node.icon;
            layout.control = node.control.clone();
            layout.text_edit = if layout.focused {
                node.control
                    .text_input()
                    .map(|input| {
                        self.interaction
                            .controls
                            .text_edit(input.value_key.as_str())
                    })
                    .or_else(|| {
                        node.text_selectable.then(|| {
                            self.interaction.controls.selectable_text_edit(
                                node.id.as_str(),
                                node.text_value.as_deref().unwrap_or_default(),
                            )
                        })
                    })
            } else {
                None
            };
            layout.ime_preedit = node.control.text_input().and_then(|input| {
                layout
                    .focused
                    .then(|| {
                        self.interaction
                            .controls
                            .ime_preedit(input.value_key.as_str())
                            .to_string()
                    })
                    .filter(|value| !value.is_empty())
            });
        }

        for hit in &mut frame.hit_regions {
            if let Some(&node) = nodes.get(hit.id.as_str()) {
                hit.kind = node.kind;
                hit.interactive = node.interactive;
                hit.focusable = node.focusable;
                hit.disabled = node.disabled;
            }
        }
        frame.focus_order = frame
            .layout_boxes
            .iter()
            .filter(|layout| layout.focusable && !layout.disabled)
            .map(|layout| layout.id.clone())
            .collect();
        self.reconcile_focus(&frame);

        for layout in &mut frame.layout_boxes {
            layout.focused = self.interaction.focus.focused.as_deref() == Some(layout.id.as_str());
            if !layout.focused {
                layout.text_edit = None;
                layout.ime_preedit = None;
            }
        }

        let visual_state = UiVisualState::from_focus(&self.interaction.focus);
        let styles =
            self.paint_motion
                .resolve_styles(surface, visual_state, 0.0, self.reduced_motion);
        for layout in &mut frame.layout_boxes {
            if let Some(style) = styles.get(&layout.id) {
                layout.style = style.clone();
            }
        }

        // This is intentionally after state-style resolution and before
        // material/tint and text-color synchronization. It affects text color
        // only, never layout, borders, opacity, or hit regions.
        render::resolve_inherited_text(&mut frame, &surface.root);

        let tooltip_alpha = if !self.tooltip_input_seen && self.interaction.focus.hovered.is_some()
        {
            1.0
        } else {
            self.tooltip_motion.value()
        };
        if surface.retained_tooltips {
            append_hover_tooltip(
                &mut frame,
                visual_state,
                surface.palette,
                tooltip_alpha,
                self.interaction.pointer_position(),
            );
        }

        apply_experimental_tint(
            &mut frame,
            surface.palette,
            self.environment_theme_experimental(),
        );
        apply_surface_materials(&mut frame, surface, self.environment);
        refresh_text_request_colors(
            &mut frame,
            &self.interaction.controls,
            self.text_scale(),
            self.last_raster_scale,
        );
        if self.high_contrast {
            apply_high_contrast(&mut frame, surface.palette);
        }
        frame
    }

    pub fn build_frame_with_resolved_text<F>(
        &mut self,
        surface: &UiSurface,
        width: u32,
        height: u32,
        clear_color: [u8; 4],
        resolve: F,
    ) -> UiSurfaceFrame
    where
        F: FnMut(&str) -> String,
    {
        self.build_frame_with_resolved_text_at_scale(
            surface,
            width,
            height,
            clear_color,
            1.0,
            resolve,
        )
    }

    /// Builds logical layout coordinates while rasterizing text at the output
    /// density requested by a presentation host. The layout remains in points
    /// so pointer input and document metrics do not change with monitor DPI.
    pub fn build_frame_with_resolved_text_at_scale<F>(
        &mut self,
        surface: &UiSurface,
        width: u32,
        height: u32,
        clear_color: [u8; 4],
        raster_scale: f32,
        mut resolve: F,
    ) -> UiSurfaceFrame
    where
        F: FnMut(&str) -> String,
    {
        let frame =
            self.build_layout_frame_at_scale(surface, width, height, clear_color, raster_scale);
        let resolved_text = self.resolve_text_requests(&frame, |key| resolve(key));
        let intrinsic_sizes = self.intrinsic_sizes_for_frame(&frame, &resolved_text, raster_scale);
        if intrinsic_sizes.is_empty() {
            self.sync_resolved_text(&frame, &resolved_text);
            return frame;
        }
        let rebuilt = self.rebuild_layout_with_intrinsic_sizes(
            surface,
            width,
            height,
            clear_color,
            raster_scale,
            &intrinsic_sizes,
        );
        let resolved_text = if rebuilt.text_requests != frame.text_requests {
            self.resolve_text_requests(&rebuilt, |key| resolve(key))
        } else {
            resolved_text
        };
        self.sync_resolved_text(&rebuilt, &resolved_text);
        rebuilt
    }

    pub(super) fn intrinsic_sizes_for_frame(
        &self,
        frame: &UiSurfaceFrame,
        resolved_text: &[String],
        raster_scale: f32,
    ) -> HashMap<String, [f32; 2]> {
        let raster_scale = raster_scale.clamp(1.0, 4.0);
        let layouts = frame
            .layout_boxes
            .iter()
            .map(|layout| (layout.id.as_str(), layout))
            .collect::<HashMap<_, _>>();
        frame
            .text_requests
            .iter()
            .zip(resolved_text.iter())
            .filter_map(|(request, resolved)| {
                let layout = *layouts.get(request.node_id.as_str())?;
                if !matches!(
                    (layout.width_mode, layout.height_mode),
                    (UiSizeMode::FitContent, _)
                        | (UiSizeMode::MinContent, _)
                        | (UiSizeMode::MaxContent, _)
                        | (_, UiSizeMode::FitContent)
                        | (_, UiSizeMode::MinContent)
                        | (_, UiSizeMode::MaxContent)
                ) {
                    return None;
                }
                let [text_width, text_height] = self.text_atlas.slot_for(request, resolved)
                    .map(|slot| [f32::from(slot.rect.width), f32::from(slot.rect.height)])
                    .or_else(|| text_atlas::text_tile_size(request, resolved))?;
                Some((
                    request.node_id.clone(),
                    [
                        text_width / raster_scale
                            + (layout.rect.width - layout.content_rect.width).max(0.0)
                            + layout
                                .icon
                                .map(|icon| {
                                    f32::from(icon.size.logical_pixels())
                                        + layout.visual.content.gap.max(0.0)
                                })
                                .unwrap_or(0.0),
                        text_height / raster_scale
                            + (layout.rect.height - layout.content_rect.height).max(0.0),
                    ],
                ))
            })
            .collect()
    }

    pub(super) fn rebuild_layout_with_intrinsic_sizes(
        &mut self,
        surface: &UiSurface,
        width: u32,
        height: u32,
        clear_color: [u8; 4],
        raster_scale: f32,
        intrinsic_sizes: &HashMap<String, [f32; 2]>,
    ) -> UiSurfaceFrame {
        let tooltip_alpha = if !self.tooltip_input_seen && self.interaction.focus.hovered.is_some()
        {
            1.0
        } else {
            self.tooltip_motion.value()
        };
        let text_scale = self.text_scale();
        let mut frame = self.regional_layout.build(
            &surface.root,
            &surface.style_sheet,
            UiVisualState::from_focus(&self.interaction.focus),
            &self.interaction.controls,
            width,
            height,
            clear_color,
            text_scale,
            intrinsic_sizes,
            &mut self.performance,
        );
        if surface.retained_tooltips {
            append_hover_tooltip(
                &mut frame,
                UiVisualState::from_focus(&self.interaction.focus),
                surface.palette,
                tooltip_alpha,
                self.interaction.pointer_position(),
            );
        }
        apply_experimental_tint(
            &mut frame,
            surface.palette,
            self.environment_theme_experimental(),
        );
        apply_surface_materials(&mut frame, surface, self.environment);
        if self.high_contrast {
            apply_high_contrast(&mut frame, surface.palette);
        }
        let raster_scale = raster_scale.clamp(1.0, 4.0);
        if raster_scale > 1.0 {
            frame.text_requests = frame
                .text_requests
                .iter()
                .map(|request| request.scaled_for_raster(raster_scale))
                .collect();
        }
        for metrics in &frame.scroll_metrics {
            self.interaction
                .controls
                .set_scroll_metrics(metrics.id.clone(), metrics.max_offset);
        }
        self.reconcile_focus(&frame);
        frame
    }

    /// Resolves every text request in frame order exactly once. The returned
    /// values are consumed by both the atlas and `UiSurfaceDrawList` so a
    /// dynamic label or text input cannot diverge between the two stages.
    pub fn resolve_text_requests<F>(&self, frame: &UiSurfaceFrame, mut resolve: F) -> Vec<String>
    where
        F: FnMut(&str) -> String,
    {
        let layout_by_id = frame
            .layout_boxes
            .iter()
            .map(|layout| (layout.id.as_str(), layout))
            .collect::<HashMap<_, _>>();
        frame
            .text_requests
            .iter()
            .map(|request| {
                self.resolve_text_request_with_layout(
                    layout_by_id.get(request.node_id.as_str()).copied(),
                    request,
                    |key| resolve(key),
                )
            })
            .collect()
    }

    /// Synchronizes cached glyphs for values previously resolved by
    /// `resolve_text_requests`.
    pub fn sync_resolved_text(
        &mut self,
        frame: &UiSurfaceFrame,
        resolved_text: &[String],
    ) -> UiTextAtlasSyncStats {
        let visible: std::collections::HashSet<_> = frame.layout_boxes.iter()
            .filter(|node| !node.content_rect.intersection(node.clip_rect).is_empty())
            .map(|node| node.id.as_str())
            .collect();
        self.text_atlas.sync_resolved(frame.text_requests.iter().zip(resolved_text)
            .filter(|(request, text)| !text.is_empty() && visible.contains(request.node_id.as_str()))
            .map(|(request, text)| (request, text.as_str())))
    }

    /// Applies the measured atlas bounds to nodes authored with an intrinsic
    /// width or height. Localization is resolved before this pass, so a
    /// translated label no longer needs a hardcoded placeholder width.
    pub fn fit_intrinsic_text_to_resolved(
        &self,
        frame: &mut UiSurfaceFrame,
        resolved_text: &[String],
        raster_scale: f32,
    ) {
        let Some(bounds) = frame
            .layout_boxes
            .iter()
            .find(|entry| entry.kind == UiNodeKind::Root)
            .map(|entry| entry.rect)
        else {
            return;
        };
        let raster_scale = raster_scale.clamp(1.0, 4.0);
        let max_width = (bounds.width - 8.0).max(1.0);
        let max_height = (bounds.height - 8.0).max(22.0);
        for (request_index, request) in frame.text_requests.iter().enumerate() {
            let Some(resolved) = resolved_text.get(request_index) else {
                continue;
            };
            let Some(layout_index) = frame
                .layout_boxes
                .iter()
                .position(|entry| entry.id == request.node_id)
            else {
                continue;
            };
            let layout = &frame.layout_boxes[layout_index];
            let left_inset = layout.content_rect.x - layout.rect.x;
            let top_inset = layout.content_rect.y - layout.rect.y;
            let right_inset = layout.rect.right() - layout.content_rect.right();
            let bottom_inset = layout.rect.bottom() - layout.content_rect.bottom();
            if layout.width_mode != UiSizeMode::FitContent
                && layout.width_mode != UiSizeMode::MinContent
                && layout.width_mode != UiSizeMode::MaxContent
                && layout.height_mode != UiSizeMode::FitContent
                && layout.height_mode != UiSizeMode::MinContent
                && layout.height_mode != UiSizeMode::MaxContent
            {
                continue;
            }
            let Some(slot) = self.text_atlas.slot_for(request, resolved.as_str()) else {
                continue;
            };
            let text_width = f32::from(slot.rect.width) / raster_scale;
            let text_height = f32::from(slot.rect.height) / raster_scale;
            let mut rect = layout.rect;
            if matches!(
                layout.width_mode,
                UiSizeMode::FitContent | UiSizeMode::MinContent | UiSizeMode::MaxContent
            ) {
                rect.width = (text_width + 8.0).clamp(1.0, max_width);
            }
            if matches!(
                layout.height_mode,
                UiSizeMode::FitContent | UiSizeMode::MinContent | UiSizeMode::MaxContent
            ) {
                rect.height = (text_height + 5.0).clamp(1.0, max_height);
            }
            rect = rect.clamp_inside(bounds.shrink(UiSpacing::same(4.0)));
            frame.layout_boxes[layout_index].rect = rect;
            frame.layout_boxes[layout_index].content_rect = UiRect::new(
                rect.x + left_inset,
                rect.y + top_inset,
                (rect.width - left_inset - right_inset).max(0.0),
                (rect.height - top_inset - bottom_inset).max(0.0),
            );
            if let Some(hit) = frame
                .hit_regions
                .iter_mut()
                .find(|region| region.id == request.node_id)
            {
                hit.rect = rect;
            }
        }
        self.reposition_tooltip(frame, bounds);
    }

    fn reposition_tooltip(&self, frame: &mut UiSurfaceFrame, viewport: UiRect) {
        let Some(hovered_id) = self.interaction.focus.hovered.as_deref() else {
            return;
        };
        let anchor = frame.tooltip_anchor.unwrap_or_else(|| {
            frame
                .layout_boxes
                .iter()
                .find(|layout| layout.id == hovered_id)
                .map(|layout| layout.rect)
                .unwrap_or(UiRect::new(viewport.x, viewport.y, 1.0, 1.0))
        });
        let Some(tooltip_index) = frame
            .layout_boxes
            .iter()
            .position(|layout| layout.id == "__rafui.tooltip")
        else {
            return;
        };
        let tooltip = frame.layout_boxes[tooltip_index].rect;
        let placement = raf_ui::place_overlay(
            anchor,
            [tooltip.width, tooltip.height],
            viewport.shrink(UiSpacing::same(4.0)),
            raf_ui::UiPlacement::BottomStart,
            8.0,
        );
        frame.layout_boxes[tooltip_index].rect = placement.rect;
        frame.layout_boxes[tooltip_index].content_rect = placement.rect;
    }

    /// Compatibility name for callers that only need the tooltip behavior.
    pub fn fit_tooltip_to_resolved_text(
        &self,
        frame: &mut UiSurfaceFrame,
        resolved_text: &[String],
        raster_scale: f32,
    ) {
        self.fit_intrinsic_text_to_resolved(frame, resolved_text, raster_scale);
    }

    /// Resolves a request exactly as the text atlas did for the current
    /// session. Presentation backends reuse this for text inputs so an empty
    /// field displays its placeholder instead of looking up an unrelated key.
    pub fn resolve_text_request<F>(
        &self,
        frame: &UiSurfaceFrame,
        request: &UiTextAtlasRequest,
        resolve: F,
    ) -> String
    where
        F: FnMut(&str) -> String,
    {
        let layout = frame
            .layout_boxes
            .iter()
            .find(|layout| layout.id == request.node_id);
        self.resolve_text_request_with_layout(layout, request, resolve)
    }

    fn resolve_text_request_with_layout<F>(
        &self,
        layout: Option<&UiLayoutBox>,
        request: &UiTextAtlasRequest,
        mut resolve: F,
    ) -> String
    where
        F: FnMut(&str) -> String,
    {
        if let Some(value) = layout.and_then(|layout| layout.text_value.as_deref()) {
            return value.to_string();
        }
        let input = layout.and_then(|layout| layout.control.text_input());
        match input {
            Some(input)
                if !self.interaction.controls.text(&input.value_key).is_empty()
                    || !self
                        .interaction
                        .controls
                        .ime_preedit(&input.value_key)
                        .is_empty() =>
            {
                let value = self.interaction.controls.text(&input.value_key);
                let preedit = self.interaction.controls.ime_preedit(&input.value_key);
                let cursor = self.interaction.controls.text_edit(&input.value_key).cursor;
                let rendered = compose_ime_text(value, preedit, cursor);
                if input.password {
                    "•".repeat(rendered.chars().count())
                } else {
                    rendered
                }
            }
            Some(input) => input
                .placeholder_key
                .as_deref()
                .map(&mut resolve)
                .unwrap_or_default(),
            None => resolve(&request.text_key),
        }
    }

    pub fn process_input(
        &mut self,
        surface: &UiSurface,
        frame: &UiSurfaceFrame,
        input: &UiInputState,
    ) -> Vec<UiDispatchedAction> {
        let input_started = std::time::Instant::now();
        self.tooltip_input_seen = true;
        self.reconcile_focus(frame);
        // Keep metric lookup renderer-owned while editing state and pointer
        // gesture ownership remain in RafUI. No control-state clone is needed
        // because RafUI passes the current value to this callback.
        let atlas = &self.text_atlas;
        let raster_scale = self.last_raster_scale.max(1.0);
        let hit_regions = if let Some(point) = input.pointer_position.filter(|_| {
            frame
                .layout_boxes
                .iter()
                .any(|b| !b.rounded_clips.is_empty())
        }) {
            let masks = frame
                .layout_boxes
                .iter()
                .filter(|b| !b.rounded_clips.is_empty())
                .map(|b| (b.id.as_str(), &b.rounded_clips))
                .collect::<HashMap<_, _>>();
            std::borrow::Cow::Owned(
                frame
                    .hit_regions
                    .iter()
                    .filter(|region| {
                        masks
                            .get(region.id.as_str())
                            .is_none_or(|clips| effects::clip_coverage(clips, point) > 0.0)
                    })
                    .cloned()
                    .collect::<Vec<_>>(),
            )
        } else {
            std::borrow::Cow::Borrowed(frame.hit_regions.as_slice())
        };
        let actions = self.interaction.update_with_text_hit_test_and_vertical(
            &surface.root,
            &hit_regions,
            input,
            &self.focus_policy,
            |node_id, value, point| {
                text_input_index_at(frame, atlas, raster_scale, node_id, value, point)
            },
            |value_key, value| {
                frame
                    .layout_boxes
                    .iter()
                    .find(|layout| {
                        layout
                            .control
                            .text_input()
                            .is_some_and(|input| input.value_key.as_str() == value_key)
                    })
                    .and_then(|layout| {
                        frame
                            .text_requests
                            .iter()
                            .find(|request| request.node_id == layout.id)
                    })
                    .map(|request| {
                        text_atlas::visual_line_ranges(request, value)
                            .into_iter()
                            .map(|line| (line.start, line.end))
                            .collect()
                    })
                    .unwrap_or_default()
            },
        );
        if surface.retained_tooltips {
            let hovered = self.interaction.focus.hovered.clone();
            let hover_delay_elapsed = hovered.is_some()
                && self
                    .interaction
                    .hover_intent_progress(input.time_seconds, 0.32)
                    >= 1.0;
            let hovered_has_tooltip = hovered.as_deref().is_some_and(|id| {
                !id.starts_with("__rafui.tooltip")
                    && frame.layout_boxes.iter().any(|entry| {
                        entry.id == id
                            && entry.interactive
                            && !entry.disabled
                            && (entry.tooltip_key.is_some() || entry.tooltip_value.is_some())
                    })
            });
            self.tooltip_hover_pending = hovered_has_tooltip && !hover_delay_elapsed;
            self.tooltip_motion
                .set_target(if hover_delay_elapsed { 1.0 } else { 0.0 });
        } else {
            self.tooltip_hover_pending = false;
            self.tooltip_motion.set_immediate(0.0);
        }
        let delta_seconds = input.delta_seconds_since(self.last_input_time_seconds);
        self.tooltip_motion
            .advance(delta_seconds, self.reduced_motion);
        // Targets are resolved once during paint refresh. Input only advances
        // existing transitions; resolving the entire stylesheet here used to
        // duplicate that work on every hover/animation frame.
        self.paint_motion
            .advance(delta_seconds, self.reduced_motion);
        self.last_input_time_seconds = input.time_seconds;
        let input_cause = if input.scroll_delta.iter().any(|delta| *delta != 0.0) {
            raf_ui::UiWorkCause::Scroll
        } else {
            raf_ui::UiWorkCause::Visual
        };
        cost_observation::observe(
            &mut self.performance,
            &surface.id,
            raf_ui::UiWorkPhase::Input,
            input_cause,
            input_started.elapsed(),
            frame.hit_regions.len(),
            0,
            true,
        );
        actions
    }

    fn reconcile_focus(&mut self, frame: &UiSurfaceFrame) {
        self.interaction.focus.blur_if_removed(
            frame
                .hit_regions
                .iter()
                .filter(|region| region.focusable && !region.disabled)
                .map(|region| region.id.as_str()),
        );
    }
}

fn refresh_text_request_colors(
    frame: &mut UiSurfaceFrame,
    controls: &UiControlState,
    text_scale: f32,
    raster_scale: f32,
) {
    let layouts = frame
        .layout_boxes
        .iter()
        .map(|layout| (layout.id.as_str(), layout))
        .collect::<HashMap<_, _>>();
    for request in &mut frame.text_requests {
        let Some(&layout) = layouts.get(request.node_id.as_str()) else {
            continue;
        };
        request.text_key = layout
            .text_key
            .as_deref()
            .or(layout.text_value.as_deref())
            .or_else(|| {
                layout
                    .control
                    .text_input()
                    .map(|input| input.value_key.as_str())
            })
            .unwrap_or_default()
            .to_string();

        let mut style = layout
            .text_style
            .unwrap_or_else(|| UiTextStyle::body(layout.style.text))
            .scaled_for_ui(text_scale);
        if style.inherit_color || (layout.visual.inherit_text && layout.text_style.is_none()) {
            style.color = layout.style.text;
        }
        style.color = apply_text_opacity(style.color, layout.style.opacity);
        if let Some(input) = layout.control.text_input() {
            if controls.text(input.value_key.as_str()).is_empty()
                && controls.ime_preedit(input.value_key.as_str()).is_empty()
                && input.placeholder_key.is_some()
            {
                style.color[3] = style.color[3].min(156);
            }
        }
        request.style = style;
        if raster_scale > 1.0 {
            // max_width is already in physical pixels in a retained frame.
            // Only the style above was reconstructed in logical units.
            request.style.size_px *= raster_scale;
            request.style.line_height_px *= raster_scale;
            // The tooltip was appended above in logical units, not retained.
            if request.node_id == "__rafui.tooltip" {
                request.max_width *= raster_scale;
            }
        }
    }
}

fn apply_text_opacity(mut color: [u8; 4], opacity: f32) -> [u8; 4] {
    color[3] = (f32::from(color[3]) * opacity.clamp(0.0, 1.0))
        .round()
        .clamp(0.0, 255.0) as u8;
    color
}

fn text_input_index_at(
    frame: &UiSurfaceFrame,
    atlas: &UiTextAtlas,
    raster_scale: f32,
    node_id: &str,
    value: &str,
    point: [f32; 2],
) -> Option<usize> {
    let layout = frame
        .layout_boxes
        .iter()
        .find(|layout| layout.id == node_id)?;
    let input = layout.control.text_input();
    if input.is_none() && !layout.text_selectable {
        return None;
    }
    let request = frame
        .text_requests
        .iter()
        .find(|request| request.node_id == node_id)?;
    let rendered = if input.is_some_and(|input| input.password) {
        "•".repeat(value.chars().count())
    } else {
        value.to_string()
    };
    let characters = rendered.chars().collect::<Vec<_>>();
    let length = characters.len();
    if length == 0 {
        return Some(0);
    }
    let slot = atlas.slot_for(request, &rendered);
    let text_height = slot
        .map(|slot| f32::from(slot.rect.height) / raster_scale)
        .unwrap_or(layout.content_rect.height);
    let line_height = (request.style.line_height_px / raster_scale).max(1.0);
    let visual_lines = text_atlas::visual_line_ranges(request, &rendered);
    let line_count = visual_lines.len().max(1);
    let first_line = (layout.content_rect.y
        + ((layout.content_rect.height - text_height) * 0.5).max(0.0))
    .max(layout.content_rect.y);
    let line = ((point[1] - first_line) / line_height)
        .floor()
        .clamp(0.0, (line_count.saturating_sub(1)) as f32) as usize;
    let visual_line = visual_lines
        .get(line)
        .copied()
        .unwrap_or(text_atlas::UiTextVisualLine {
            start: 0,
            end: length,
            width: 0.0,
        });
    let line_start = visual_line.start.min(length);
    let line_end = visual_line.end.min(length).max(line_start);
    let line_text = characters[line_start..line_end].iter().collect::<String>();
    let origin_x =
        presentation::text_origin_x_for_layout(layout, request, &rendered, atlas, raster_scale);
    let target = point[0] - origin_x;
    if target <= 0.0 {
        return Some(line_start);
    }
    let width_at =
        |cursor: usize| atlas.measure_prefix_width(request, &line_text, cursor) / raster_scale;
    let line_length = line_text.chars().count();
    let full_width = width_at(line_length);
    if target >= full_width {
        return Some(line_end);
    }

    // Prefix width is monotonic for the single-line text inputs used by the
    // retained editor. Binary search avoids measuring every character during
    // a drag, which matters for long prompts and settings values.
    let mut low = 0;
    let mut high = line_length;
    while low < high {
        let middle = low + (high - low) / 2;
        if width_at(middle) < target {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    let right = low;
    let left = right.saturating_sub(1);
    let cursor = if target - width_at(left) <= width_at(right) - target {
        left
    } else {
        right
    };
    Some(line_start + cursor)
}

fn compose_ime_text(value: &str, preedit: &str, cursor: usize) -> String {
    if preedit.is_empty() {
        return value.to_string();
    }
    let value_length = value.chars().count();
    let cursor = cursor.min(value_length);
    let mut rendered = String::with_capacity(value.len() + preedit.len());
    for (index, character) in value.chars().enumerate() {
        if index == cursor {
            rendered.push_str(preedit);
        }
        rendered.push(character);
    }
    if cursor == value_length {
        rendered.push_str(preedit);
    }
    rendered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semantic_material_resolves_without_fading_text_and_honors_opaque_fallback() {
        let palette = StudioUiPalette::IndustrialDark;
        let tokens = palette.tokens();
        let root = UiNode::new("root", UiNodeKind::Root).with_child(
            UiNode::new("chrome", UiNodeKind::Toolbar)
                .with_material(UiSurfaceMaterial::TranslucentChrome)
                .with_layout(UiLayout::fixed(120.0, 32.0))
                .with_style(UiStyle {
                    fill: tokens.surface_raised,
                    border: tokens.border,
                    text: tokens.text,
                    border_width: 1.0,
                    radius: 4.0,
                    opacity: 1.0,
                }),
        );
        let surface = UiSurface::new("material", palette, root);
        let mut session = UiSurfaceSession::default();

        let translucent = session.build_frame(&surface, 160, 80, [0, 0, 0, 255]);
        let chrome = translucent
            .layout_boxes
            .iter()
            .find(|layout| layout.id == "chrome")
            .expect("chrome layout");
        assert_eq!(chrome.style.fill[3], 220);
        assert_eq!(chrome.style.text, tokens.text);

        let mut environment = UiEnvironment::new(160, 80);
        environment.reduce_transparency = true;
        session.set_environment(environment);
        let opaque = session.build_frame(&surface, 160, 80, [0, 0, 0, 255]);
        let chrome = opaque
            .layout_boxes
            .iter()
            .find(|layout| layout.id == "chrome")
            .expect("chrome layout");
        assert_eq!(chrome.style.fill[3], 255);
        assert_eq!(chrome.style.border, [38, 45, 54, 255]);
        assert_eq!(chrome.style.text, tokens.text);
    }

    #[test]
    fn light_material_uses_higher_alpha_and_preserves_authored_border_color() {
        let palette = StudioUiPalette::PaperLight;
        let tokens = palette.tokens();
        let root = UiNode::new("root", UiNodeKind::Root).with_child(
            UiNode::new("menu", UiNodeKind::Menu)
                .with_material(UiSurfaceMaterial::TranslucentRaised)
                .with_layout(UiLayout::fixed(120.0, 48.0))
                .with_style(UiStyle {
                    fill: tokens.surface_raised,
                    border: tokens.border,
                    text: tokens.text,
                    border_width: 1.0,
                    radius: 4.0,
                    opacity: 1.0,
                }),
        );
        let surface = UiSurface::new("material-light", palette, root);
        let mut session = UiSurfaceSession::default();
        let frame = session.build_frame(&surface, 160, 80, [255, 255, 255, 255]);
        let menu = frame
            .layout_boxes
            .iter()
            .find(|layout| layout.id == "menu")
            .expect("menu layout");

        assert_eq!(menu.style.fill[3], 249);
        assert_eq!(menu.style.border, [210, 210, 210, 88]);
        assert_eq!(menu.style.text, tokens.text);
    }

    #[test]
    fn document_surface_keeps_stylesheet_theme_and_authored_material_colors() {
        let mut tokens = StudioUiPalette::IndustrialDark.tokens();
        tokens.background = [13, 24, 35, 255];
        let theme = UiTheme::raf_ui().with_dark_tokens(tokens);
        let root = UiNode::new("root", UiNodeKind::Root)
            .with_child(
                UiNode::new("theme-fallback", UiNodeKind::Overlay)
                    .with_material(UiSurfaceMaterial::BackdropScrim)
                    .with_layout(UiLayout::fixed(48.0, 24.0))
                    .with_style(UiStyle::transparent()),
            )
            .with_child(
                UiNode::new("authored-color", UiNodeKind::Panel)
                    .with_material(UiSurfaceMaterial::TranslucentChrome)
                    .with_layout(UiLayout::fixed(48.0, 24.0))
                    .with_style(UiStyle {
                        fill: [71, 82, 93, 255],
                        border: [17, 28, 39, 190],
                        text: [240, 240, 240, 255],
                        border_width: 1.0,
                        radius: 0.0,
                        opacity: 1.0,
                    }),
            );
        let mut document = raf_ui::UiDocument::blank("Theme fidelity");
        document.theme = theme.clone();
        document.root = root;
        document.style_sheet.rules.push(UiStyleRule::new(
            UiStyleSelector::Id("authored-color".to_string()),
            UiStylePatch {
                text: Some([230, 230, 230, 255]),
                ..UiStylePatch::default()
            },
        ));

        let surface = UiSurface::from_document(&document, StudioUiPalette::IndustrialDark);
        assert_eq!(surface.style_sheet, document.style_sheet);
        assert_eq!(surface.theme, document.theme);

        let mut session = UiSurfaceSession::default();
        let frame = session.build_frame(&surface, 120, 64, [0, 0, 0, 255]);
        let fallback = frame
            .layout_boxes
            .iter()
            .find(|layout| layout.id == "theme-fallback")
            .expect("theme fallback layout");
        let authored = frame
            .layout_boxes
            .iter()
            .find(|layout| layout.id == "authored-color")
            .expect("authored material layout");

        assert_eq!(fallback.style.fill, [13, 24, 35, 176]);
        assert_eq!(authored.style.fill, [71, 82, 93, 220]);
        assert_eq!(authored.style.border, [17, 28, 39, 72]);
        assert_eq!(authored.style.text, [230, 230, 230, 255]);
    }

    #[test]
    fn column_layout_distributes_grow_child() {
        let palette = StudioUiPalette::IndustrialDark;
        let root = UiNode::new("root", UiNodeKind::Root)
            .with_style(palette.root_style())
            .with_layout(UiLayout {
                flow: UiFlow::Column,
                padding: UiSpacing::same(8.0),
                gap: 4.0,
                ..UiLayout::fill(UiFlow::Column)
            })
            .with_child(
                UiNode::new("toolbar", UiNodeKind::Toolbar)
                    .with_layout(UiLayout::fixed(0.0, 32.0))
                    .with_style(palette.panel_style()),
            )
            .with_child(
                UiNode::new("canvas", UiNodeKind::Canvas)
                    .with_layout(UiLayout {
                        grow: 1.0,
                        ..UiLayout::default()
                    })
                    .with_style(palette.panel_style())
                    .interactive(),
            );
        let surface = UiSurface::new("test", palette, root);
        let frame = surface.build_frame(320, 200, [0, 0, 0, 255]);

        let canvas = frame
            .layout_boxes
            .iter()
            .find(|layout_box| layout_box.id == "canvas")
            .expect("canvas layout box");
        assert_eq!(canvas.rect.x, 8.0);
        assert_eq!(canvas.rect.y, 44.0);
        assert_eq!(canvas.rect.width, 304.0);
        assert_eq!(canvas.rect.height, 148.0);
        assert_eq!(
            surface
                .hit_test(&frame.layout_boxes, [20.0, 60.0])
                .map(|hit| hit.id.as_str()),
            Some("canvas")
        );
    }

    #[test]
    fn ime_preedit_is_composed_at_the_caret_instead_of_appended() {
        assert_eq!(compose_ime_text("ab", "~", 1), "a~b");
        assert_eq!(compose_ime_text("ab", "~", 99), "ab~");
        assert_eq!(compose_ime_text("ab", "", 1), "ab");
    }

    #[test]
    fn session_uses_text_metrics_for_pointer_caret_positions() {
        let root = UiNode::new("root", UiNodeKind::Root).with_child(
            UiNode::text_input("query", UiTextInput::new("query.value"))
                .with_layout(UiLayout::fixed(220.0, 28.0))
                .focusable(),
        );
        let surface = UiSurface::new("text-hit-test", StudioUiPalette::IndustrialDark, root);
        let mut session = UiSurfaceSession::default();
        session
            .interaction
            .controls
            .set_text("query.value", "WW iii", 64);
        let frame = session
            .build_frame_with_resolved_text(&surface, 260, 80, [0; 4], |key| key.to_string());
        let layout = frame
            .layout_boxes
            .iter()
            .find(|layout| layout.id == "query")
            .expect("text input layout");
        let request = frame
            .text_requests
            .iter()
            .find(|request| request.node_id == "query")
            .expect("text input request");
        let x = layout.content_rect.x
            + session
                .text_atlas
                .measure_prefix_width(request, "WW iii", 2);
        session.process_input(
            &surface,
            &frame,
            &UiInputState {
                pointer_position: Some([x, layout.content_rect.y + 12.0]),
                pointer_down: true,
                time_seconds: 1.0,
                ..UiInputState::default()
            },
        );

        assert_eq!(
            session.interaction.controls.text_edit("query.value").cursor,
            2
        );
    }

    #[test]
    fn disabled_retained_tooltips_do_not_keep_motion_active() {
        let surface = UiSurface::new(
            "no-tooltip-motion",
            StudioUiPalette::IndustrialDark,
            UiNode::new("root", UiNodeKind::Root).with_child(
                UiNode::new("save", UiNodeKind::Button)
                    .with_tooltip_key("app.save")
                    .with_layout(UiLayout::fixed(80.0, 28.0)),
            ),
        )
        .with_retained_tooltips(false);
        let mut session = UiSurfaceSession::default();
        let frame = session.build_layout_frame_at_scale(&surface, 160, 80, [0; 4], 1.0);
        session.process_input(
            &surface,
            &frame,
            &UiInputState {
                pointer_position: Some([20.0, 20.0]),
                time_seconds: 1.0,
                ..UiInputState::default()
            },
        );

        assert!(!session.has_active_motion());
        assert_eq!(session.transient_motion_revision(), 0.0_f32.to_bits());
        assert!(!frame
            .layout_boxes
            .iter()
            .any(|entry| entry.kind == UiNodeKind::Tooltip));
    }

    #[test]
    fn session_caches_surface_text_requests() {
        let palette = StudioUiPalette::IndustrialDark;
        let root = UiNode::new("root", UiNodeKind::Root).with_child(
            UiNode::new("title", UiNodeKind::Label)
                .with_text_key("app.project_settings")
                .with_text_style(UiTextStyle::panel_title([255, 255, 255, 255])),
        );
        let surface = UiSurface::new("session", palette, root);
        let mut session = UiSurfaceSession::default();

        session.build_frame(&surface, 320, 200, [0, 0, 0, 255]);

        assert_eq!(session.text_atlas.slot_count(), 1);
    }

    #[test]
    fn surface_updates_preserve_existing_text_atlas_slots() {
        let palette = StudioUiPalette::IndustrialDark;
        let mut session = UiSurfaceSession::default();
        let first = UiSurface::new(
            "agent",
            palette,
            UiNode::new("root", UiNodeKind::Root).with_child(
                UiNode::new("message", UiNodeKind::Label)
                    .with_text_value("You")
                    .with_text_style(UiTextStyle::body([255, 255, 255, 255])),
            ),
        );
        let first_frame = session.build_layout_frame_at_scale(&first, 320, 120, [0; 4], 1.0);
        let first_text = session.resolve_text_requests(&first_frame, |_| String::new());
        let first_request = first_frame.text_requests[0].clone();
        session.sync_resolved_text(&first_frame, &first_text);
        assert!(session.text_atlas.slot_for(&first_request, "You").is_some());

        let second = UiSurface::new(
            "agent",
            palette,
            UiNode::new("root", UiNodeKind::Root).with_child(
                UiNode::new("message", UiNodeKind::Label)
                    .with_text_value("Agent")
                    .with_text_style(UiTextStyle::body([255, 255, 255, 255])),
            ),
        );
        let second_frame = session.build_layout_frame_at_scale(&second, 320, 120, [0; 4], 1.0);
        let second_text = session.resolve_text_requests(&second_frame, |_| String::new());
        session.sync_resolved_text(&second_frame, &second_text);

        assert!(session.text_atlas.slot_for(&first_request, "You").is_some());
        assert!(session
            .text_atlas
            .slot_for(&second_frame.text_requests[0], "Agent")
            .is_some());
    }

    #[test]
    fn draw_list_uses_the_same_placeholder_resolution_as_the_text_atlas() {
        let root = UiNode::new("root", UiNodeKind::Root).with_child(
            UiNode::text_input(
                "search",
                UiTextInput {
                    value_key: "search.value".to_string(),
                    placeholder_key: Some("search.placeholder".to_string()),
                    ..UiTextInput::new("search.value")
                },
            )
            .with_layout(UiLayout::fixed(240.0, 32.0)),
        );
        let surface = UiSurface::new("placeholder", StudioUiPalette::IndustrialDark, root);
        let mut session = UiSurfaceSession::default();
        let resolve = |key: &str| match key {
            "search.placeholder" => "Search projects".to_string(),
            _ => key.to_string(),
        };
        let frame =
            session.build_frame_with_resolved_text(&surface, 320, 80, [0, 0, 0, 255], resolve);
        let draw_list =
            UiSurfaceDrawList::build_with_resolved_text(&frame, &session.text_atlas, |request| {
                session.resolve_text_request(&frame, request, resolve)
            });

        assert_eq!(draw_list.text.len(), 1);
    }

    #[test]
    fn literal_text_bypasses_translation_fallbacks() {
        let root = UiNode::new("root", UiNodeKind::Root).with_child(
            UiNode::new("value", UiNodeKind::Label)
                .with_text_value("42 px | 50%")
                .with_layout(UiLayout::fit_content()),
        );
        let surface = UiSurface::new("literal-text", StudioUiPalette::IndustrialDark, root);
        let mut session = UiSurfaceSession::default();
        let frame =
            session.build_frame_with_resolved_text(&surface, 320, 80, [0, 0, 0, 255], |_| {
                "unexpected translation fallback".to_string()
            });
        let resolved = session.resolve_text_requests(&frame, |_| "unexpected".to_string());

        assert_eq!(resolved, vec!["42 px | 50%".to_string()]);
    }

    #[test]
    fn layout_honors_minimum_and_maximum_sizes_in_flow() {
        let palette = StudioUiPalette::IndustrialDark;
        let root = UiNode::new("root", UiNodeKind::Root)
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                ..UiLayout::fill(UiFlow::Row)
            })
            .with_child(
                UiNode::new("minimum", UiNodeKind::Panel).with_layout(UiLayout {
                    basis: [20.0, 0.0],
                    min_size: [96.0, 32.0],
                    ..UiLayout::default()
                }),
            )
            .with_child(
                UiNode::new("maximum", UiNodeKind::Panel).with_layout(UiLayout {
                    basis: [180.0, 0.0],
                    max_size: [72.0, 0.0],
                    ..UiLayout::default()
                }),
            );
        let surface = UiSurface::new("bounds", palette, root);
        let frame = surface.build_frame(320, 120, [0, 0, 0, 255]);

        let minimum = frame
            .layout_boxes
            .iter()
            .find(|entry| entry.id == "minimum")
            .unwrap();
        let maximum = frame
            .layout_boxes
            .iter()
            .find(|entry| entry.id == "maximum")
            .unwrap();
        assert_eq!(minimum.rect.width, 96.0);
        assert_eq!(maximum.rect.width, 72.0);
    }

    #[test]
    fn crowded_flow_compresses_without_sibling_overlap() {
        let palette = StudioUiPalette::IndustrialDark;
        let root = UiNode::new("root", UiNodeKind::Root)
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                gap: 8.0,
                ..UiLayout::fill(UiFlow::Row)
            })
            .with_child(
                UiNode::new("first", UiNodeKind::Panel).with_layout(UiLayout {
                    basis: [120.0, 20.0],
                    min_size: [60.0, 20.0],
                    ..UiLayout::default()
                }),
            )
            .with_child(
                UiNode::new("second", UiNodeKind::Panel).with_layout(UiLayout {
                    basis: [120.0, 20.0],
                    min_size: [60.0, 20.0],
                    ..UiLayout::default()
                }),
            );
        let surface = UiSurface::new("crowded", palette, root);
        let frame = surface.build_frame(188, 80, [0, 0, 0, 255]);
        let first = frame
            .layout_boxes
            .iter()
            .find(|entry| entry.id == "first")
            .unwrap();
        let second = frame
            .layout_boxes
            .iter()
            .find(|entry| entry.id == "second")
            .unwrap();

        assert!(first.rect.right() <= second.rect.x);
        assert!(second.rect.right() <= 188.0);
        assert!(first.rect.width >= 60.0);
        assert!(second.rect.width >= 60.0);
    }

    #[test]
    fn impossible_flow_minimums_overflow_without_sibling_overlap() {
        let palette = StudioUiPalette::IndustrialDark;
        let root = UiNode::new("root", UiNodeKind::Root)
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                gap: 8.0,
                ..UiLayout::fill(UiFlow::Row)
            })
            .with_child(
                UiNode::new("first", UiNodeKind::Panel).with_layout(UiLayout {
                    min_size: [120.0, 20.0],
                    ..UiLayout::default()
                }),
            )
            .with_child(
                UiNode::new("second", UiNodeKind::Panel).with_layout(UiLayout {
                    min_size: [120.0, 20.0],
                    ..UiLayout::default()
                }),
            );
        let surface = UiSurface::new("crowded-minimums", palette, root);
        let frame = surface.build_frame(180, 80, [0, 0, 0, 255]);
        let first = frame
            .layout_boxes
            .iter()
            .find(|entry| entry.id == "first")
            .unwrap();
        let second = frame
            .layout_boxes
            .iter()
            .find(|entry| entry.id == "second")
            .unwrap();

        assert!(first.rect.right() <= second.rect.x);
        assert!(first.rect.width >= 120.0);
        assert!(second.rect.width >= 120.0);
        // Authored minima are hit targets: an impossible row overflows the
        // host instead of shrinking below them (docs/RAF_UI.md).
        assert!(second.rect.right() > 180.0);
    }

    #[test]
    fn session_applies_hover_style_to_the_next_retained_frame() {
        let palette = StudioUiPalette::IndustrialDark;
        let root = UiNode::new("root", UiNodeKind::Root).with_child(
            UiNode::new("save", UiNodeKind::Button)
                .with_class("primary")
                .with_layout(UiLayout::fixed(80.0, 28.0)),
        );
        let mut surface = UiSurface::new("hover", palette, root);
        surface.style_sheet.rules = vec![
            UiStyleRule::new(
                UiStyleSelector::Class("primary".to_string()),
                UiStylePatch {
                    fill: Some([224, 116, 24, 255]),
                    ..UiStylePatch::default()
                },
            ),
            UiStyleRule::new(
                UiStyleSelector::Class("primary".to_string()),
                UiStylePatch {
                    fill: Some([255, 151, 46, 255]),
                    ..UiStylePatch::default()
                },
            )
            .when(UiStyleRuleState::Hovered),
        ];
        let mut session = UiSurfaceSession::default();
        session
            .interaction
            .focus
            .set_hovered(Some("save".to_string()));

        let frame = session.build_frame(&surface, 240, 120, [0, 0, 0, 255]);
        let save = frame
            .layout_boxes
            .iter()
            .find(|entry| entry.id == "save")
            .unwrap();

        assert_eq!(save.style.fill, [255, 151, 46, 255]);
    }

    #[test]
    fn hovered_control_adds_a_compact_clipped_tooltip_to_the_retained_frame() {
        let palette = StudioUiPalette::IndustrialDark;
        let root = UiNode::new("root", UiNodeKind::Root).with_child(
            UiNode::new("save", UiNodeKind::Button)
                .with_tooltip_key("app.save")
                .with_layout(UiLayout::fixed(80.0, 28.0))
                .focusable(),
        );
        let surface = UiSurface::new("tooltip", palette, root);
        let mut session = UiSurfaceSession::default();
        session.interaction.focus.request_focus("save");
        let focused_frame = session.build_frame(&surface, 160, 80, [0, 0, 0, 255]);
        assert!(!focused_frame
            .layout_boxes
            .iter()
            .any(|entry| entry.kind == UiNodeKind::Tooltip));

        session
            .interaction
            .focus
            .set_hovered(Some("save".to_string()));

        let frame = session.build_frame(&surface, 160, 80, [0, 0, 0, 255]);
        let tooltip = frame
            .layout_boxes
            .iter()
            .find(|entry| entry.kind == UiNodeKind::Tooltip)
            .expect("focused tooltip layout box");

        assert_eq!(tooltip.text_key.as_deref(), Some("app.save"));
        assert!(tooltip.rect.width <= 238.0);
        assert_eq!(tooltip.text_style.as_ref().unwrap().color[3], 255);
        assert!(tooltip.rect.right() <= 160.0);
        assert!(tooltip.rect.bottom() <= 80.0);
        assert!(frame
            .text_requests
            .iter()
            .any(|request| request.node_id == "__rafui.tooltip"));

        let fitted_frame =
            session.build_frame_with_resolved_text(&surface, 320, 80, [0, 0, 0, 255], |_| {
                "Save".to_string()
            });
        let fitted_tooltip = fitted_frame
            .layout_boxes
            .iter()
            .find(|entry| entry.kind == UiNodeKind::Tooltip)
            .expect("fitted tooltip layout box");
        assert!(fitted_tooltip.rect.width < 120.0);
    }

    #[test]
    fn literal_tooltip_value_is_rendered_without_i18n_resolution() {
        let root = UiNode::new("root", UiNodeKind::Root).with_child(
            UiNode::new("metadata", UiNodeKind::Label)
                .with_tooltip_value("World_Rafi")
                .with_layout(UiLayout::fixed(96.0, 24.0))
                .interactive(),
        );
        let surface = UiSurface::new("literal-tooltip", StudioUiPalette::IndustrialDark, root);
        let mut session = UiSurfaceSession::default();
        session
            .interaction
            .focus
            .set_hovered(Some("metadata".to_string()));

        let frame = session.build_frame(&surface, 180, 80, [0, 0, 0, 255]);
        let tooltip = frame
            .layout_boxes
            .iter()
            .find(|entry| entry.kind == UiNodeKind::Tooltip)
            .expect("literal tooltip layout box");

        assert_eq!(tooltip.text_value.as_deref(), Some("World_Rafi"));
        assert!(tooltip.text_key.is_none());
        assert!(frame.text_requests.iter().any(
            |request| request.node_id == "__rafui.tooltip" && request.text_key == "World_Rafi"
        ));
    }

    #[test]
    fn tooltip_waits_for_hover_intent_and_anchors_to_the_pointer() {
        let root = UiNode::new("root", UiNodeKind::Root).with_child(
            UiNode::new("grid", UiNodeKind::Button)
                .with_layout(UiLayout::absolute(UiRect::new(12.0, 12.0, 32.0, 32.0)))
                .with_tooltip_key("viewport.grid")
                .interactive(),
        );
        let surface = UiSurface::new("tooltip-delay", StudioUiPalette::IndustrialDark, root);
        let mut session = UiSurfaceSession::default();
        let mut frame = session.build_layout_frame_at_scale(&surface, 160, 100, [0; 4], 1.0);

        session.process_input(
            &surface,
            &frame,
            &UiInputState {
                pointer_position: Some([21.0, 31.0]),
                time_seconds: 0.0,
                ..UiInputState::default()
            },
        );
        frame = session.build_layout_frame_at_scale(&surface, 160, 100, [0; 4], 1.0);
        assert!(!frame
            .layout_boxes
            .iter()
            .any(|layout| layout.kind == UiNodeKind::Tooltip));

        session.process_input(
            &surface,
            &frame,
            &UiInputState {
                pointer_position: Some([21.0, 31.0]),
                time_seconds: 0.20,
                ..UiInputState::default()
            },
        );
        frame = session.build_layout_frame_at_scale(&surface, 160, 100, [0; 4], 1.0);
        assert!(!frame
            .layout_boxes
            .iter()
            .any(|layout| layout.kind == UiNodeKind::Tooltip));

        session.process_input(
            &surface,
            &frame,
            &UiInputState {
                pointer_position: Some([21.0, 31.0]),
                time_seconds: 0.34,
                ..UiInputState::default()
            },
        );
        frame = session.build_layout_frame_at_scale(&surface, 160, 100, [0; 4], 1.0);
        let tooltip = frame
            .layout_boxes
            .iter()
            .find(|layout| layout.kind == UiNodeKind::Tooltip)
            .expect("tooltip after hover intent delay");
        assert!(tooltip.rect.y >= 31.0);
        assert_eq!(
            frame.tooltip_anchor,
            Some(UiRect::new(21.0, 31.0, 1.0, 1.0))
        );
    }

    #[test]
    fn child_of_an_elevated_overlay_wins_hit_testing_over_base_canvas() {
        let palette = StudioUiPalette::IndustrialDark;
        let root = UiNode::new("root", UiNodeKind::Root)
            .with_child(
                UiNode::new("canvas", UiNodeKind::Canvas)
                    .with_layout(UiLayout::absolute(UiRect::new(0.0, 0.0, 240.0, 120.0)))
                    .interactive(),
            )
            .with_child(
                UiNode::new("menu-overlay", UiNodeKind::Overlay)
                    .with_layout(
                        UiLayout::absolute(UiRect::new(20.0, 20.0, 120.0, 70.0)).with_z_index(20),
                    )
                    .with_child(
                        UiNode::new("menu-action", UiNodeKind::Button)
                            .with_layout(UiLayout::fill(UiFlow::None))
                            .interactive(),
                    ),
            );
        let surface = UiSurface::new("overlay", palette, root);
        let frame = surface.build_frame(240, 120, [0, 0, 0, 255]);

        let hit = surface
            .hit_test_regions(&frame.hit_regions, [40.0, 40.0])
            .expect("overlay hit");
        assert_eq!(hit.id, "menu-action");
        assert_eq!(hit.z_index, 20);
    }

    #[test]
    fn compact_row_stacks_without_overlapping_when_space_runs_out() {
        let root = UiNode::new("root", UiNodeKind::Root)
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                compact: UiCompactMode::Stack,
                gap: 8.0,
                ..UiLayout::fill(UiFlow::Row)
            })
            .with_child(
                UiNode::new("first", UiNodeKind::Panel).with_layout(UiLayout::fixed(120.0, 32.0)),
            )
            .with_child(
                UiNode::new("second", UiNodeKind::Panel).with_layout(UiLayout::fixed(120.0, 32.0)),
            );
        let surface = UiSurface::new("compact", StudioUiPalette::IndustrialDark, root);
        let frame = surface.build_frame(160, 120, [0, 0, 0, 255]);
        let first = frame
            .layout_boxes
            .iter()
            .find(|layout| layout.id == "first")
            .unwrap();
        let second = frame
            .layout_boxes
            .iter()
            .find(|layout| layout.id == "second")
            .unwrap();

        assert!(second.rect.y >= first.rect.bottom());
    }

    #[test]
    fn automatic_grid_uses_multiple_columns_when_the_surface_allows_it() {
        let root = UiNode::new("root", UiNodeKind::Root)
            .with_layout(UiLayout {
                flow: UiFlow::Grid,
                gap: 10.0,
                grid: UiGridLayout {
                    columns: 0,
                    min_column_width: 180.0,
                    row_height: 48.0,
                },
                ..UiLayout::fill(UiFlow::Grid)
            })
            .with_child(UiNode::new("one", UiNodeKind::Panel))
            .with_child(UiNode::new("two", UiNodeKind::Panel));
        let surface = UiSurface::new("grid", StudioUiPalette::IndustrialDark, root);
        let frame = surface.build_frame(420, 120, [0, 0, 0, 255]);
        let one = frame
            .layout_boxes
            .iter()
            .find(|layout| layout.id == "one")
            .unwrap();
        let two = frame
            .layout_boxes
            .iter()
            .find(|layout| layout.id == "two")
            .unwrap();

        assert_eq!(one.rect.y, two.rect.y);
        assert!(two.rect.x > one.rect.x);
    }
}
