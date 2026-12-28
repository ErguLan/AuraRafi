//! Lighting workbench presentation. World data, never synthetic hierarchy entities.
use raf_core::config::Language;
use raf_core::environment::{
    EnvironmentMode, EnvironmentPropertyKind as Kind, EnvironmentSettings, LightingTechnology,
    SkyMode, SunControl, ENVIRONMENT_PROPERTIES,
};
use raf_render::api_graphic_basic::ui_surface::{StudioUiPalette, UiSurface};
use raf_ui::{
    color_field, color_field_rules, number_field, number_field_rules, UiAlign, UiColorFieldSpec,
    UiEventBinding, UiEventKind, UiFlow, UiIcon, UiIconId, UiLayout, UiNode, UiNodeKind,
    UiNumberFieldSpec, UiPointerButton, UiScrollAxis, UiSizeMode, UiSpacing, UiStyle, UiStylePatch,
    UiStyleRule, UiStyleRuleState, UiStyleSelector, UiTextOverflow, UiTextStyle, UiToggle,
};

pub const SECTIONS: &[&str] = &[
    "overview",
    "technologies",
    "sun",
    "sky",
    "shadows",
    "time",
    "wind",
    "performance",
    "bake",
];
pub fn value_key(path: &str) -> String {
    format!("lighting.value.{path}")
}

/// Transient interaction state that does not belong in the policy model.
pub struct LightingUiState<'a> {
    pub phase: Option<usize>,
    pub open_color: Option<&'a str>,
    pub eyedropper: Option<&'a str>,
    pub recent_colors: &'a [[u8; 3]],
}

impl Default for LightingUiState<'_> {
    fn default() -> Self {
        Self {
            open_color: None,
            eyedropper: None,
            phase: None,
            recent_colors: &[],
        }
    }
}

mod controls;
mod cycle;
mod inspector_panel;
mod navigation_surface;
mod sky_view;
mod sun_dial;
mod value;
mod widgets;

use controls::*;
use cycle::*;
use sun_dial::*;
use widgets::*;

pub use inspector_panel::{inspector, inspector_with_state};
pub use navigation_surface::navigation;
pub use value::{color_popover_surface, display_value, parse_value, parse_value_clamped};

#[cfg(test)]
mod tests;
