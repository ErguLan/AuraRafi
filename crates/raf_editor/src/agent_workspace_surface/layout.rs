//! Workspace tokens, chrome primitives, dividers and style sheet.

use super::*;
use crate::agent_workspace_layout::WorkspaceGeometry;

pub(crate) fn workspace_tokens(palette: StudioUiPalette) -> UiTokens {
    let mut tokens = palette.tokens();
    if matches!(
        palette,
        StudioUiPalette::IndustrialDark | StudioUiPalette::StudioGray
    ) {
        // Keep the Agent on the neutral gray ramp it used before. The panel
        // must not pick up a blue tint from the editor palette.
        tokens.background = [9, 9, 10, 255];
        tokens.surface = [14, 14, 15, 255];
        tokens.surface_alt = [21, 21, 23, 255];
        tokens.surface_raised = [28, 28, 31, 255];
        tokens.border = [44, 44, 48, 255];
        // Secondary text must stay readable at 12-13px on the dark base.
        tokens.text_muted = [186, 191, 200, 255];
    }
    tokens
}

/// Slightly lighter surface used for hover feedback without accent colour.
pub(crate) fn hover_fill(tokens: &UiTokens) -> [u8; 4] {
    let base = tokens.surface_raised;
    [
        base[0].saturating_add(12),
        base[1].saturating_add(12),
        base[2].saturating_add(13),
        255,
    ]
}

/// Soft semantic tint for status pills built on the dark base.
pub(crate) fn tinted_surface(tokens: &UiTokens, color: [u8; 4], alpha: u8) -> [u8; 4] {
    let a = f32::from(alpha) / 255.0;
    let mix = |base: u8, top: u8| -> u8 {
        (f32::from(base) * (1.0 - a) + f32::from(top) * a).round() as u8
    };
    [
        mix(tokens.surface_alt[0], color[0]),
        mix(tokens.surface_alt[1], color[1]),
        mix(tokens.surface_alt[2], color[2]),
        255,
    ]
}

/// Semantic outcome of a tool verification payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VerificationState {
    Verified,
    Incomplete,
    Failed,
    None,
}

/// Maps the verification payload status onto a single semantic scale so the
/// agent surface, tool rows and review panel never disagree.
pub(crate) fn verification_state(status: &str) -> VerificationState {
    match status.trim().to_ascii_lowercase().as_str() {
        "ok" | "passed" | "pass" | "success" | "reviewed" | "verified" | "foundation_present" => {
            VerificationState::Verified
        }
        "failed" | "error" | "errors" | "fail" | "validation_failed" => VerificationState::Failed,
        "incomplete" | "partial" | "partial_coverage" | "unverified" | "pending" | "skipped"
        | "missing" | "not_checked" | "no_change" => VerificationState::Incomplete,
        _ => VerificationState::None,
    }
}

/// Localized short label for a verification outcome.
pub(crate) fn verification_label_key(state: VerificationState) -> &'static str {
    match state {
        VerificationState::Verified => "agent_workspace.verified",
        VerificationState::Incomplete => "agent_workspace.incomplete",
        VerificationState::Failed => "agent_workspace.validation_failed",
        VerificationState::None => "agent_workspace.unverified",
    }
}

pub(crate) fn loading_ring(palette: StudioUiPalette, step: u8) -> UiNode {
    let tokens = workspace_tokens(palette);
    let mut ring = UiNode::new("agent.workspace.spinner", UiNodeKind::Panel)
        .with_layout(UiLayout::fixed(32.0, 32.0))
        .with_accessibility_role(UiAccessibilityRole::Status)
        .with_accessibility_label_key("agent_workspace.loading");
    for index in 0..12u8 {
        let angle = f32::from(index) * std::f32::consts::TAU / 12.0;
        let distance = (index + 12 - step % 12) % 12;
        let mut color = tokens.accent_hot;
        color[3] = (220.0 * (1.0 - f32::from(distance) / 15.0)).max(40.0) as u8;
        ring = ring.with_child(
            UiNode::new(
                format!("agent.workspace.spinner.{index}"),
                UiNodeKind::Panel,
            )
            .with_layout(UiLayout::absolute(UiRect::new(
                14.0 + angle.cos() * 11.0,
                14.0 + angle.sin() * 11.0,
                4.0,
                4.0,
            )))
            .with_style(UiStyle {
                fill: color,
                radius: 2.0,
                ..UiStyle::transparent()
            }),
        );
    }
    ring
}

/// Height of the indeterminate bar painted on rows with live Agent work.
pub(crate) const LOADING_BAR_HEIGHT: f32 = 2.0;

/// Thin indeterminate progress bar shown on project and conversation rows
/// while Agent work is live. `step` wraps through 12 phases; phase zero keeps a
/// static leading segment for reduced motion.
pub(crate) fn loading_bar(
    id: impl Into<String>,
    tokens: &UiTokens,
    width: f32,
    step: u8,
) -> UiNode {
    let id = id.into();
    let width = width.max(1.0);
    let segment = (width * 0.34).max(8.0_f32.min(width));
    let travel = (width - segment).max(0.0);
    let progress = f32::from(step % 12) / 11.0;
    UiNode::new(id.clone(), UiNodeKind::Panel)
        .with_layout(UiLayout::fixed(width, LOADING_BAR_HEIGHT))
        .with_style(UiStyle {
            fill: tokens.border,
            radius: LOADING_BAR_HEIGHT * 0.5,
            ..UiStyle::transparent()
        })
        .with_accessibility_role(UiAccessibilityRole::Status)
        .with_accessibility_label_key("agent_workspace.running")
        .with_child(
            UiNode::new(format!("{id}.fill"), UiNodeKind::Panel)
                .with_layout(UiLayout::absolute(UiRect::new(
                    travel * progress,
                    0.0,
                    segment,
                    LOADING_BAR_HEIGHT,
                )))
                .with_style(UiStyle {
                    fill: tokens.accent_hot,
                    radius: LOADING_BAR_HEIGHT * 0.5,
                    ..UiStyle::transparent()
                }),
        )
}

pub(crate) fn button(id: &str, label: &str, command: &str, tokens: &UiTokens) -> UiNode {
    UiNode::new(id, UiNodeKind::Button)
        .with_class("agent-workspace-button")
        .with_layout(UiLayout {
            padding: UiSpacing::xy(12.0, 7.0),
            min_size: [0.0, 32.0],
            ..UiLayout::fit_content()
        })
        .with_text_key(label)
        .with_text_style(UiTextStyle::button(tokens.text))
        .with_style(UiStyle {
            fill: tokens.surface_raised,
            radius: 6.0,
            ..UiStyle::transparent()
        })
        .with_accessibility_label_key(label)
        .focusable()
        .with_event(UiEventBinding::command(UiEventKind::Click, command))
}

pub(super) fn label(id: &str, key: &str, tokens: &UiTokens) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(UiTextStyle::body(tokens.text_muted))
        .with_layout(UiLayout::fit_content())
}

pub(super) fn append_dividers(
    mut root: UiNode,
    geometry: WorkspaceGeometry,
    tokens: &UiTokens,
    is_lab: bool,
) -> UiNode {
    for (divider, rect) in geometry.dividers().into_iter().filter(|_| !is_lab) {
        let name = match divider {
            WorkspaceDivider::Projects => "projects",
            WorkspaceDivider::Sessions => "sessions",
            WorkspaceDivider::Review => "review",
        };
        root = root.with_child(
            UiNode::new(
                format!("agent.workspace.divider.{name}"),
                UiNodeKind::Button,
            )
            .with_class("agent-workspace-divider")
            .with_layout(UiLayout::absolute(rect).with_z_index(50))
            .with_style(UiStyle::transparent())
            .with_accessibility_label_key("agent_workspace.resize")
            .with_tooltip_key("agent_workspace.resize")
            .focusable()
            .with_event(UiEventBinding::command(
                UiEventKind::KeyPress("ArrowLeft".into()),
                format!("agent.workspace.resize.{name}:-24"),
            ))
            .with_event(UiEventBinding::command(
                UiEventKind::KeyPress("ArrowRight".into()),
                format!("agent.workspace.resize.{name}:24"),
            ))
            .with_event(UiEventBinding::command(
                UiEventKind::KeyPress("Home".into()),
                format!("agent.workspace.resize.{name}:reset"),
            ))
            .with_child(
                UiNode::new(
                    format!("agent.workspace.divider.{name}.line"),
                    UiNodeKind::Panel,
                )
                .with_layout(UiLayout::absolute(UiRect::new(3.5, 0.0, 1.0, rect.height)))
                .with_style(UiStyle {
                    fill: tokens.border,
                    ..UiStyle::transparent()
                }),
            )
            .with_child(
                UiNode::new(
                    format!("agent.workspace.divider.{name}.grip"),
                    UiNodeKind::Panel,
                )
                .with_layout(UiLayout::absolute(UiRect::new(
                    3.0,
                    (rect.height * 0.5 - 18.0).max(4.0),
                    2.0,
                    36.0,
                )))
                .with_style(UiStyle {
                    fill: tokens.border,
                    radius: 1.0,
                    ..UiStyle::transparent()
                }),
            ),
        );
    }
    root
}

pub(super) fn apply_style_sheet(
    mut surface: UiSurface,
    mut rules: Vec<UiStyleRule>,
    tokens: &UiTokens,
    is_lab: bool,
) -> UiSurface {
    if is_lab {
        for class in ["lab.signal-target", "lab.nav", "lab.run-primary"] {
            rules.push(
                UiStyleRule::new(
                    UiStyleSelector::Class(class.into()),
                    UiStylePatch {
                        fill: Some(tokens.surface_raised),
                        ..Default::default()
                    },
                )
                .when(UiStyleRuleState::Hovered),
            );
        }
    }
    let hover = hover_fill(tokens);
    for class in ["agent-workspace-button", "agent-workspace-project"] {
        rules.push(
            UiStyleRule::new(
                UiStyleSelector::Class(class.into()),
                UiStylePatch {
                    fill: Some(hover),
                    ..Default::default()
                },
            )
            .when(UiStyleRuleState::Hovered),
        );
        rules.push(
            UiStyleRule::new(
                UiStyleSelector::Class(class.into()),
                UiStylePatch {
                    border: Some(tokens.focus),
                    border_width: Some(1.0),
                    ..Default::default()
                },
            )
            .when(UiStyleRuleState::Focused),
        );
    }
    surface.style_sheet.rules = rules;
    for state in [UiStyleRuleState::Hovered, UiStyleRuleState::Focused] {
        surface.style_sheet.rules.push(
            UiStyleRule::new(
                UiStyleSelector::Class("agent-workspace-divider".into()),
                UiStylePatch {
                    fill: Some([255, 255, 255, 14]),
                    ..Default::default()
                },
            )
            .when(state),
        );
    }
    surface
}
