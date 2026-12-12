//! Optional presentation requests. Documents never contain backend resources.
use serde::{Deserialize, Serialize};

/// Optional component colors; absent overrides derive from semantic theme tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiChromeTokens {
    pub icon: [u8; 4],
    pub icon_muted: [u8; 4],
    pub icon_accent: [u8; 4],
    pub icon_on_accent: [u8; 4],
    pub icon_disabled: [u8; 4],
    pub divider: [u8; 4],
    pub scrollbar: [u8; 4],
    pub scrollbar_hover: [u8; 4],
    pub focus_ring: [u8; 4],
    pub shadow: [u8; 4],
    pub overlay_scrim: [u8; 4],
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiContentAlign {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiIconPlacement {
    #[default]
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiContentLayout {
    pub align: UiContentAlign,
    pub icon_placement: UiIconPlacement,
    pub gap: f32,
}

impl Default for UiContentLayout {
    fn default() -> Self {
        Self {
            align: UiContentAlign::Start,
            icon_placement: UiIconPlacement::Start,
            gap: 6.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct UiLinearGradient {
    pub start: [u8; 4],
    pub end: [u8; 4],
    /// Normalized direction in local coordinates; [0, 1] is vertical.
    pub direction: [f32; 2],
}

/// Builds a two-stop rainbow gradient for an Agent identity accent.
///
/// `phase` is measured in turns. Passing elapsed time directly wraps here, so
/// hosts can animate the hue without keeping a separate normalized clock.
/// The result still uses the renderer's single linear gradient primitive.
pub fn rainbow_gradient(phase: f32) -> UiLinearGradient {
    let phase = phase.rem_euclid(1.0);
    UiLinearGradient {
        start: rainbow_color(phase),
        end: rainbow_color(phase + 0.25),
        direction: [1.0, 0.35],
    }
}

/// A saturated rainbow color at `phase` turns. Alpha stays opaque; callers
/// that need a fade apply it to the gradient stops they build.
pub fn rainbow_color(phase: f32) -> [u8; 4] {
    let (r, g, b) = hsv_to_rgb(phase.rem_euclid(1.0), 0.72, 1.0);
    [r, g, b, 255]
}

fn hsv_to_rgb(hue: f32, saturation: f32, value: f32) -> (u8, u8, u8) {
    let h = hue.rem_euclid(1.0) * 6.0;
    let sector = h.floor();
    let fraction = h - sector;
    let p = value * (1.0 - saturation);
    let q = value * (1.0 - saturation * fraction);
    let t = value * (1.0 - saturation * (1.0 - fraction));
    let (r, g, b) = match sector as i32 % 6 {
        0 => (value, t, p),
        1 => (q, value, p),
        2 => (p, value, t),
        3 => (p, q, value),
        4 => (t, p, value),
        _ => (value, p, q),
    };
    (
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct UiShadow {
    pub offset: [f32; 2],
    /// Bounded analytic edge falloff, not a framebuffer blur.
    pub softness: f32,
    pub spread: f32,
    pub color: [u8; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct UiFocusRing {
    pub width: f32,
    pub offset: f32,
    pub color: [u8; 4],
}

/// Corners are top-left, top-right, bottom-right, bottom-left. Border widths
/// are top, right, bottom, left. Opacity remains per primitive, not isolation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiVisual {
    /// Explicitly inherit the parent's resolved text/icon color. Geometry,
    /// borders and group opacity are never inherited implicitly.
    pub inherit_text: bool,
    pub corners: Option<[f32; 4]>,
    pub border_widths: Option<[f32; 4]>,
    pub gradient: Option<UiLinearGradient>,
    pub shadow: Option<UiShadow>,
    pub focus_ring: Option<UiFocusRing>,
    pub clip_children: bool,
    pub content: UiContentLayout,
}
