//! Declarative RafUI Pilot bar and HUD surfaces.
//!
//! Pilot is an instrument, not a chat panel: a compact glass bar over the
//! viewport with mode, pacing, one intent field, live state, hold gate and
//! Play controls. This builder never executes commands; the host maps emitted
//! actions to the Pilot controller and the shared command kernel.

use raf_ai::pilot::{PilotMode, PilotPhase, PilotRisk};
use raf_core::config::{PilotPace, PilotPermission};
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAccessibilityRole, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiIcon,
    UiIconId, UiIconSize, UiJustify, UiLayout, UiNode, UiNodeKind, UiRect, UiSpacing, UiStyle,
    UiSurface, UiTextInput, UiTextOverflow, UiTextStyle,
};

use crate::editor_layout::EditorRect;

const BAR_MARGIN: f32 = 16.0;
const BAR_BOTTOM_MARGIN_COLLAPSED: f32 = 12.0;
/// Clear the viewport axis compass that lives at the bottom-left of the canvas.
const BAR_BOTTOM_MARGIN_OPEN: f32 = 92.0;
const BAR_MIN_OPEN_WIDTH: f32 = 640.0;
const BAR_MIN_OPEN_HEIGHT: f32 = 240.0;
const BAR_MAX_WIDTH: f32 = 820.0;
const BAR_COLLAPSED_WIDTH: f32 = 286.0;
const BAR_COLLAPSED_HEIGHT: f32 = 36.0;
const BAR_EXPANDED_HEIGHT: f32 = 120.0;
const BAR_HOLD_HEIGHT: f32 = 40.0;
const BAR_PADDING: f32 = 10.0;
const STATUS_LABEL_WIDTH: f32 = 66.0;
const MODE_BUTTON_WIDTH_BUILD: f32 = 66.0;
const MODE_BUTTON_WIDTH_GUIDE: f32 = 44.0;
const MODE_BUTTON_WIDTH_PLAY: f32 = 44.0;
const MODE_BUTTON_WIDTH_OPERATE: f32 = 54.0;
const MODE_BUTTON_WIDTH_STUDIO: f32 = 54.0;
const PACE_BUTTON_WIDTH: f32 = 62.0;
const PACE_BUTTON_WIDTH_COMPACT: f32 = 50.0;
const PERMISSION_BUTTON_WIDTH: f32 = 50.0;
const SMALL_BUTTON: f32 = 30.0;
const INPUT_ROW_HEIGHT: f32 = 36.0;

#[derive(Debug, Clone)]
pub struct PilotHoldView {
    pub command: String,
    pub risk: PilotRisk,
    pub seconds_left: u32,
    /// Localized hold summary built by the host from the risk and command.
    pub label: String,
}

#[derive(Debug, Clone)]
pub struct PilotBarView {
    pub open: bool,
    pub mode: PilotMode,
    pub pace: PilotPace,
    pub permission: PilotPermission,
    pub phase: PilotPhase,
    pub running: bool,
    pub input: String,
    pub status_line: String,
    pub status_is_error: bool,
    pub hold: Option<PilotHoldView>,
    pub budget_used: u32,
    pub budget_max: u32,
    pub play_active: bool,
    pub play_status: String,
    pub play_error: bool,
    pub play_ready: bool,
    pub user_control: bool,
    pub compact: bool,
    pub can_undo_gesture: bool,
    pub has_annotations: bool,
    pub studio_phase: String,
    pub studio_status_key: Option<&'static str>,
    pub can_continue_studio: bool,
    pub can_reset_studio: bool,
}

impl Default for PilotBarView {
    fn default() -> Self {
        Self {
            open: true,
            mode: PilotMode::Build,
            pace: PilotPace::Fluid,
            permission: PilotPermission::Balanced,
            phase: PilotPhase::Idle,
            running: false,
            input: String::new(),
            status_line: String::new(),
            status_is_error: false,
            hold: None,
            budget_used: 0,
            budget_max: raf_core::config::PILOT_ACTION_BUDGET_DEFAULT,
            play_active: false,
            play_status: String::new(),
            play_error: false,
            play_ready: false,
            user_control: false,
            compact: false,
            can_undo_gesture: false,
            has_annotations: false,
            studio_phase: String::new(),
            studio_status_key: None,
            can_continue_studio: false,
            can_reset_studio: false,
        }
    }
}

impl PilotBarView {
    /// Expanded state is only usable when the viewport has room; smaller
    /// viewports gracefully show the collapsed pill instead of clipping.
    pub fn effective_open(&self, canvas: EditorRect) -> bool {
        self.open && canvas.width >= BAR_MIN_OPEN_WIDTH && canvas.height >= BAR_MIN_OPEN_HEIGHT
    }

    pub fn height(&self, canvas: EditorRect) -> f32 {
        if !self.effective_open(canvas) {
            return BAR_COLLAPSED_HEIGHT;
        }
        BAR_EXPANDED_HEIGHT + if self.hold.is_some() { BAR_HOLD_HEIGHT } else { 0.0 }
    }
}

/// Logical rect of the Pilot bar inside the window. The bar is anchored to
/// the bottom-centre of the viewport canvas and never covers the top toolbar.
pub fn pilot_bar_rect(canvas: EditorRect, view: &PilotBarView) -> Option<EditorRect> {
    if canvas.width < BAR_COLLAPSED_WIDTH + BAR_MARGIN * 2.0
        || canvas.height < BAR_COLLAPSED_HEIGHT + BAR_BOTTOM_MARGIN_COLLAPSED * 2.0
    {
        return None;
    }
    let effective_open = view.effective_open(canvas);
    let height = view.height(canvas);
    let width = if effective_open {
        (canvas.width - 32.0).clamp(BAR_MIN_OPEN_WIDTH, BAR_MAX_WIDTH)
    } else {
        BAR_COLLAPSED_WIDTH.min(canvas.width - 16.0)
    };
    let bottom_margin = if effective_open {
        let free = (canvas.height - height - 8.0).max(BAR_BOTTOM_MARGIN_COLLAPSED);
        BAR_BOTTOM_MARGIN_OPEN.min(free)
    } else {
        BAR_BOTTOM_MARGIN_COLLAPSED
    };
    let x = canvas.x + (canvas.width - width).max(0.0) * 0.5;
    let y = canvas.y + canvas.height - height - bottom_margin;
    Some(EditorRect::new(x, y, width, height))
}

fn alpha(rgba: [u8; 4], alpha: u8) -> [u8; 4] {
    [rgba[0], rgba[1], rgba[2], alpha]
}

fn panel_style(palette: StudioUiPalette, fill_alpha: u8, border_alpha: u8, radius: f32) -> UiStyle {
    let tokens = palette.tokens();
    UiStyle {
        fill: alpha(tokens.surface_alt, fill_alpha),
        border: alpha(tokens.border, border_alpha),
        text: tokens.text,
        border_width: 1.0,
        radius,
        opacity: 1.0,
    }
}

fn fixed_node(id: &str, x: f32, y: f32, w: f32, h: f32, kind: UiNodeKind) -> UiNode {
    UiNode::new(id, kind).with_layout(UiLayout::absolute(UiRect::new(x, y, w, h)))
}

fn label_node(id: &str, text_key: &str, style: UiTextStyle, layout: UiLayout) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(text_key)
        .with_text_style(style)
        .with_text_overflow(UiTextOverflow::Clip)
        .with_layout(layout)
}

fn dynamic_label_node(id: &str, text: &str, style: UiTextStyle, layout: UiLayout) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_value(text)
        .with_text_style(style)
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_layout(layout)
}

fn chip_button(
    palette: StudioUiPalette,
    id: &str,
    label_key: &str,
    icon: Option<UiIconId>,
    command: &str,
    active: bool,
    width: f32,
    height: f32,
    tooltip_key: Option<&str>,
) -> UiNode {
    let tokens = palette.tokens();
    let fill = if active {
        alpha(tokens.accent, 214)
    } else {
        alpha(tokens.surface, 196)
    };
    let border = if active { tokens.accent_hot } else { alpha(tokens.border, 220) };
    let text = if active {
        [18, 16, 14, 255]
    } else {
        tokens.text
    };
    let mut node = UiNode::new(id, UiNodeKind::Button)
        .with_text_key(label_key)
        .with_text_style(UiTextStyle::button(text))
        .with_text_overflow(UiTextOverflow::Clip)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            justify_content: UiJustify::Center,
            gap: 4.0,
            padding: UiSpacing::xy(4.0, 0.0),
            ..UiLayout::absolute(UiRect::new(0.0, 0.0, width, height))
        })
        .with_style(UiStyle {
            fill,
            border,
            text,
            border_width: 1.0,
            radius: 8.0,
            opacity: 1.0,
        })
        .with_accessibility_role(UiAccessibilityRole::Button)
        .with_accessibility_label_key(label_key)
        .with_event(UiEventBinding::command(UiEventKind::Click, command))
        .focusable();
    if let Some(icon) = icon {
        node = node.with_icon(UiIcon::new(icon).with_size(UiIconSize::Small));
    }
    if let Some(tooltip) = tooltip_key {
        node = node.with_tooltip_key(tooltip);
    }
    node
}

fn absolute_button(mut node: UiNode, x: f32, y: f32) -> UiNode {
    let w = node.layout.basis[0];
    let h = node.layout.basis[1];
    node.layout = UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        justify_content: UiJustify::Center,
        gap: 4.0,
        padding: UiSpacing::xy(4.0, 0.0),
        ..UiLayout::absolute(UiRect::new(x, y, w, h))
    };
    node
}

pub fn build_pilot_bar_surface(palette: StudioUiPalette, view: &PilotBarView, canvas: EditorRect) -> Option<(UiSurface, EditorRect)> {
    let rect = pilot_bar_rect(canvas, view)?;
    let height = rect.height;
    let width = rect.width;
    let effective_open = view.effective_open(canvas);
    if !effective_open {
        return Some((build_collapsed_surface(palette, view, width, height), rect));
    }
    let tokens = palette.tokens();
    let mut root = fixed_node("pilot.bar.root", 0.0, 0.0, width, height, UiNodeKind::Root)
        .with_style(UiStyle::transparent());
    let mut background = fixed_node("pilot.bar.background", 0.0, 0.0, width, height, UiNodeKind::Panel);
    background.style = panel_style(palette, 242, 235, 14.0);
    root = root.with_child(background);

    // Row 1: identity, mode, pace, collapse.
    let row_y = 6.0;
    let row_h = 26.0;
    let mut x = BAR_PADDING;
    root = root.with_child(
        fixed_node("pilot.bar.brand", x, row_y + 2.0, 22.0, 22.0, UiNodeKind::Label)
            .with_icon(UiIcon::new(UiIconId::Agent).with_size(UiIconSize::Toolbar).with_tint(tokens.accent_hot)),
    );
    x += 26.0;
    let status_key = pilot_status_key(view);
    let status_color = if view.status_is_error || view.phase == PilotPhase::Error || view.studio_status_key == Some("pilot.studio.status.blocked") {
        tokens.danger
    } else if view.hold.is_some() || view.studio_status_key == Some("pilot.studio.status.review") {
        tokens.warning
    } else {
        tokens.text
    };
    root = root.with_child(
        label_node(
            "pilot.bar.status",
            status_key,
            UiTextStyle::button(status_color),
            UiLayout::absolute(UiRect::new(x, row_y + 3.0, STATUS_LABEL_WIDTH, row_h - 4.0)),
        )
        .with_accessibility_role(UiAccessibilityRole::Status),
    );
    x += STATUS_LABEL_WIDTH + 4.0;
    for mode in PilotMode::ALL {
        let active = view.mode == mode;
        let width = mode_button_width(mode);
        let button = chip_button(
            palette,
            &format!("pilot.mode.{}", mode.slug()),
            mode.label_key(),
            None,
            &format!("pilot.mode.{}", mode.slug()),
            active,
            width,
            row_h,
            Some(mode.description_key()),
        );
        root = root.with_child(absolute_button(button, x, row_y));
        x += width + 3.0;
    }
    x += 2.0;
    let pace_button_width = if view.compact { PACE_BUTTON_WIDTH_COMPACT } else { PACE_BUTTON_WIDTH };
    for pace in [PilotPace::Precise, PilotPace::Fluid, PilotPace::Turbo] {
        let active = view.pace == pace;
        let button = chip_button(
            palette,
            &format!("pilot.pace.{}", pace.slug()),
            pace.label_key(),
            None,
            &format!("pilot.pace.{}", pace.slug()),
            active,
            pace_button_width,
            row_h,
            Some("pilot.pace.tooltip"),
        );
        root = root.with_child(absolute_button(button, x, row_y));
        x += pace_button_width + 2.0;
    }
    x += 2.0;
    let permission = chip_button(
        palette,
        "pilot.bar.permission",
        view.permission.short_label_key(),
        None,
        "pilot.permission.cycle",
        true,
        PERMISSION_BUTTON_WIDTH,
        row_h,
        Some("pilot.permission.tooltip"),
    );
    root = root.with_child(absolute_button(permission, x, row_y));
    let collapse = chip_button(
        palette,
        "pilot.bar.collapse",
        "pilot.collapse",
        Some(UiIconId::ChevronDown),
        "pilot.collapse",
        false,
        SMALL_BUTTON,
        row_h,
        Some("pilot.collapse_tooltip"),
    );
    root = root.with_child(absolute_button(collapse, width - BAR_PADDING - SMALL_BUTTON, row_y));

    // Row 2: intent field + submit/stop.
    let input_y = 38.0;
    let send_width = 66.0;
    let input_width = (width - BAR_PADDING * 2.0 - send_width - 8.0).max(120.0);
    let input_node = UiNode::text_input(
        "pilot.input",
        UiTextInput {
            value_key: "pilot.input".to_string(),
            placeholder_key: Some(
                match view.mode {
                    PilotMode::Play => "pilot.input_placeholder_play",
                    PilotMode::Guide => "pilot.input_placeholder_guide",
                    PilotMode::Operate => "pilot.input_placeholder_operate",
                    PilotMode::Studio => "pilot.input_placeholder_studio",
                    PilotMode::Build => "pilot.input_placeholder",
                }
                .to_string(),
            ),
            max_length: raf_ai::pilot::PILOT_MAX_INTENT_CHARS,
            multiline: false,
            password: false,
            submit_command: Some("pilot.submit".to_string()),
        },
    )
    .with_layout(UiLayout::absolute(UiRect::new(BAR_PADDING, input_y, input_width, INPUT_ROW_HEIGHT)))
    .with_style(UiStyle {
        fill: alpha(tokens.background, 214),
        border: alpha(tokens.border, 235),
        text: tokens.text,
        border_width: 1.0,
        radius: 9.0,
        opacity: 1.0,
    })
    .with_accessibility_label_key("pilot.input_placeholder");
    root = root.with_child(input_node);
    let submit_command = if view.running { "pilot.stop" } else { "pilot.submit" };
    let submit_label = if view.running { "pilot.stop" } else { "pilot.send" };
    let submit_icon = if view.running { UiIconId::Stop } else { UiIconId::Play };
    let submit_button = chip_button(
        palette,
        "pilot.bar.submit",
        submit_label,
        Some(submit_icon),
        submit_command,
        view.running,
        send_width - 4.0,
        INPUT_ROW_HEIGHT,
        Some(if view.running { "pilot.stop_tooltip" } else { "pilot.send_tooltip" }),
    )
    .with_accessibility_label_key(submit_label);
    root = root.with_child(absolute_button(
        submit_button,
        width - BAR_PADDING - send_width + 4.0,
        input_y,
    ));

    // Row 3: live status / play lane status and budget.
    let footer_y = 80.0;
    let footer_h = 24.0;
    let mut right = width - BAR_PADDING;
    let budget_text = if view.budget_max == 0 {
        format!("{}/∞", view.budget_used)
    } else {
        format!("{}/{}", view.budget_used, view.budget_max)
    };
    let budget_color = if view.budget_max > 0 && view.budget_used >= view.budget_max {
        tokens.danger
    } else if view.budget_max > 0 && view.budget_used * 4 >= view.budget_max * 3 {
        tokens.warning
    } else {
        tokens.text_muted
    };
    root = root.with_child(
        dynamic_label_node(
            "pilot.bar.budget",
            &budget_text,
            UiTextStyle::label(budget_color).with_size(11.0),
            UiLayout {
                flow: UiFlow::Row,
                justify_content: UiJustify::End,
                align_items: UiAlign::Center,
                ..UiLayout::absolute(UiRect::new(right - 60.0, footer_y, 60.0, footer_h))
            },
        )
        .with_tooltip_key("pilot.budget_tooltip"),
    );
    right -= 68.0;
    if view.mode == PilotMode::Studio {
        if view.can_reset_studio {
            let reset = chip_button(
                palette,
                "pilot.bar.studio-reset",
                "pilot.studio.reset",
                Some(UiIconId::Close),
                "pilot.studio.reset",
                false,
                86.0,
                footer_h,
                Some("pilot.studio.reset_tooltip"),
            );
            root = root.with_child(absolute_button(reset, right - 90.0, footer_y));
            right -= 96.0;
        }
        if view.can_continue_studio {
            let resume = chip_button(
                palette,
                "pilot.bar.studio-continue",
                "pilot.studio.continue",
                Some(UiIconId::Play),
                "pilot.studio.continue",
                true,
                108.0,
                footer_h,
                Some("pilot.studio.continue_tooltip"),
            );
            root = root.with_child(absolute_button(resume, right - 112.0, footer_y));
            right -= 118.0;
        }
    }
    if view.can_undo_gesture {
        let undo = chip_button(
            palette,
            "pilot.bar.undo",
            "pilot.undo_gesture",
            Some(UiIconId::Undo),
            "pilot.undo.gesture",
            false,
            100.0,
            footer_h,
            Some("pilot.undo_gesture_tooltip"),
        );
        root = root.with_child(absolute_button(undo, right - 104.0, footer_y));
        right -= 110.0;
    }
    if view.mode == PilotMode::Play
        || (view.mode.is_unified() && (view.play_active || view.user_control))
    {
        let takeover_label = if view.user_control {
            "pilot.play.release"
        } else {
            "pilot.play.takeover"
        };
        let takeover_command = if view.user_control {
            "pilot.play.release"
        } else {
            "pilot.play.takeover"
        };
        let button = chip_button(
            palette,
            "pilot.bar.takeover",
            takeover_label,
            Some(UiIconId::Agent),
            takeover_command,
            view.user_control,
            116.0,
            footer_h,
            Some("pilot.play.takeover_tooltip"),
        );
        root = root.with_child(absolute_button(button, right - 120.0, footer_y));
        right -= 130.0;
    }
    if view.has_annotations {
        let clear = chip_button(
            palette,
            "pilot.bar.clear",
            "pilot.clear_annotations",
            Some(UiIconId::Close),
            "pilot.clear_annotations",
            false,
            94.0,
            footer_h,
            Some("pilot.clear_annotations_tooltip"),
        );
        root = root.with_child(absolute_button(clear, right - 98.0, footer_y));
        right -= 104.0;
    }
    let status_text = if view.mode == PilotMode::Studio && !view.studio_phase.is_empty() {
        if view.status_line.trim().is_empty() {
            view.studio_phase.clone()
        } else if view.status_line.contains(view.studio_phase.as_str()) {
            view.status_line.clone()
        } else {
            format!("{} · {}", view.studio_phase, view.status_line)
        }
    } else if view.mode.uses_play_lane() && !view.play_status.is_empty() {
        view.play_status.clone()
    } else {
        view.status_line.clone()
    };
    let status_text_color = if view.status_is_error || view.play_error {
        tokens.danger
    } else {
        tokens.text_muted
    };
    if !status_text.is_empty() {
        let available = (right - BAR_PADDING).max(80.0);
        root = root.with_child(dynamic_label_node(
            "pilot.bar.statusline",
            &status_text,
            UiTextStyle::label(status_text_color).with_size(11.0),
            UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                ..UiLayout::absolute(UiRect::new(BAR_PADDING, footer_y, available, footer_h))
            },
        ));
    }

    // Optional hold row: explicit user confirmation, timeout cancels.
    if let Some(hold) = view.hold.as_ref() {
        let hold_y = 110.0;
        let hold_h = 32.0;
        let mut hold_panel = fixed_node("pilot.bar.hold", BAR_PADDING, hold_y, width - BAR_PADDING * 2.0, hold_h, UiNodeKind::Panel);
        hold_panel.style = UiStyle {
            fill: [74, 52, 18, 206],
            border: [245, 184, 76, 230],
            text: tokens.text,
            border_width: 1.0,
            radius: 9.0,
            opacity: 1.0,
        };
        root = root.with_child(hold_panel);
        root = root.with_child(
            fixed_node("pilot.bar.hold.icon", BAR_PADDING + 8.0, hold_y + 7.0, 18.0, 18.0, UiNodeKind::Label)
                .with_icon(UiIcon::new(UiIconId::Lock).with_size(UiIconSize::Small).with_tint([255, 214, 132, 255])),
        );
        root = root.with_child(dynamic_label_node(
            "pilot.bar.hold.label",
            &hold.label,
            UiTextStyle::button([255, 236, 196, 255]),
            UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                ..UiLayout::absolute(UiRect::new(BAR_PADDING + 32.0, hold_y, width - BAR_PADDING * 2.0 - 32.0 - 168.0, hold_h))
            },
        ));
        let cancel = chip_button(
            palette,
            "pilot.bar.hold.cancel",
            "pilot.hold.cancel",
            Some(UiIconId::Close),
            "pilot.hold.cancel",
            false,
            78.0,
            hold_h - 8.0,
            Some("pilot.hold.cancel_tooltip"),
        );
        root = root.with_child(absolute_button(cancel, width - BAR_PADDING - 86.0 - 80.0, hold_y + 4.0));
        let confirm = chip_button(
            palette,
            "pilot.bar.hold.confirm",
            "pilot.hold.confirm",
            Some(UiIconId::Success),
            "pilot.hold.confirm",
            true,
            86.0,
            hold_h - 8.0,
            Some("pilot.hold.confirm_tooltip"),
        );
        root = root.with_child(absolute_button(confirm, width - BAR_PADDING - 86.0, hold_y + 4.0));
    }

    let surface = UiSurface::new("editor.viewport.pilot", palette, root);
    Some((surface, rect))
}

fn build_collapsed_surface(palette: StudioUiPalette, view: &PilotBarView, width: f32, height: f32) -> UiSurface {
    let tokens = palette.tokens();
    let mut root = fixed_node("pilot.pill.root", 0.0, 0.0, width, height, UiNodeKind::Root)
        .with_style(UiStyle::transparent());
    let mut background = fixed_node("pilot.pill.background", 0.0, 0.0, width, height, UiNodeKind::Panel);
    background.style = panel_style(palette, 238, 230, height * 0.5);
    root = root.with_child(background);
    let status_color = if view.status_is_error || view.phase == PilotPhase::Error {
        tokens.danger
    } else if view.running {
        tokens.accent_hot
    } else {
        tokens.text_muted
    };
    root = root.with_child(
        fixed_node("pilot.pill.icon", 10.0, 8.0, 20.0, 20.0, UiNodeKind::Label)
            .with_icon(UiIcon::new(UiIconId::Agent).with_size(UiIconSize::Small).with_tint(status_color)),
    );
    let status_key = pilot_status_key(view);
    root = root.with_child(
        label_node(
            "pilot.pill.status",
            status_key,
            UiTextStyle::button(tokens.text),
            UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                ..UiLayout::absolute(UiRect::new(36.0, 0.0, width - 36.0 - 98.0, height))
            },
        ),
    );
    let mode = chip_button(
        palette,
        "pilot.pill.mode",
        view.mode.label_key(),
        None,
        "pilot.expand",
        false,
        68.0,
        26.0,
        Some("pilot.expand_tooltip"),
    );
    root = root.with_child(absolute_button(mode, width - 68.0 - 28.0, 5.0));
    let expand = chip_button(
        palette,
        "pilot.pill.expand",
        "pilot.expand",
        Some(UiIconId::ChevronRight),
        "pilot.expand",
        false,
        24.0,
        26.0,
        Some("pilot.expand_tooltip"),
    )
    .with_accessibility_label_key("pilot.expand");
    root = root.with_child(absolute_button(expand, width - 26.0, 5.0));
    UiSurface::new("editor.viewport.pilot.pill", palette, root)
}

fn mode_button_width(mode: PilotMode) -> f32 {
    match mode {
        PilotMode::Build => MODE_BUTTON_WIDTH_BUILD,
        PilotMode::Guide => MODE_BUTTON_WIDTH_GUIDE,
        PilotMode::Play => MODE_BUTTON_WIDTH_PLAY,
        PilotMode::Operate => MODE_BUTTON_WIDTH_OPERATE,
        PilotMode::Studio => MODE_BUTTON_WIDTH_STUDIO,
    }
}

fn pilot_status_key(view: &PilotBarView) -> &'static str {
    if view.hold.is_some() {
        return "pilot.phase.hold";
    }
    if view.mode == PilotMode::Studio {
        if let Some(key) = view.studio_status_key {
            return key;
        }
    }
    if view.mode == PilotMode::Play {
        if view.user_control {
            return "pilot.presence.paused";
        }
        if view.play_error {
            return "pilot.phase.error";
        }
        if view.play_active {
            return "pilot.presence.playing";
        }
    }
    view.phase.label_key()
}

pub fn risk_label_key(risk: PilotRisk) -> &'static str {
    risk.label_key()
}
