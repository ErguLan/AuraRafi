//! One-shot entrance motion for the native Agent surface.
//!
//! The persisted style lives in `EngineSettings`; hosts own the frame clock and
//! the retained surface. This module only produces paint values and a small
//! accent overlay, so an entrance never mutates project or scene state and
//! never schedules work after the tween settles.

use raf_core::config::AgentTransitionStyle;
use raf_render::api_graphic_basic::ui_surface::{
    UiFlow, UiLayout, UiNode, UiNodeKind, UiRect, UiStyle, UiSurface,
};
use raf_ui::{UiEasing, UiMotionSpec, UiTween, UiVisual};

/// Stable id of the transient accent layer. Hosts draw this node above the
/// Agent surface and remove it as soon as the tween settles.
pub(crate) const AGENT_ACCENT_OVERLAY_ID: &str = "agent.transition.accents";
/// Paint layer for the accent marks. It stays above the agent content and
/// its menus but below confirmation or settings overlays.
pub(crate) const AGENT_ACCENT_LAYER_Z: i16 = 25;

const SOFT_DURATION_SECONDS: f32 = 0.24;
const EXPRESSIVE_DURATION_SECONDS: f32 = 0.50;
/// The rainbow border is independent of the entrance style. It runs even
/// when the configured transition is `Off`, because it describes the Agent's
/// identity instead of moving the panel. Reduced motion still suppresses it.
const RAINBOW_DURATION_SECONDS: f32 = 1.35;
const MAX_ADVANCE_SECONDS: f32 = 0.1;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AgentTransitionPaint {
    pub opacity: f32,
    pub offset: [f32; 2],
    pub scale: f32,
}

impl AgentTransitionPaint {
    const SETTLED: Self = Self {
        opacity: 1.0,
        offset: [0.0, 0.0],
        scale: 1.0,
    };
}

/// Animated rainbow border state. `phase` advances in turns while `alpha`
/// fades the border in and out, so the panel settles without leaving paint
/// nodes behind.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AgentRainbowState {
    pub phase: f32,
    pub alpha: f32,
}

/// One accent mark expressed in normalized surface coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AgentAccentState {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub alpha: f32,
    pub star: bool,
}

#[derive(Debug, Clone, Copy)]
struct AccentSpec {
    x: f32,
    y: f32,
    delay: f32,
    life: f32,
    size: f32,
    star: bool,
}

const ACCENTS: [AccentSpec; 7] = [
    AccentSpec {
        x: 0.12,
        y: 0.08,
        delay: 0.02,
        life: 0.24,
        size: 3.5,
        star: false,
    },
    AccentSpec {
        x: 0.28,
        y: 0.04,
        delay: 0.08,
        life: 0.26,
        size: 9.0,
        star: true,
    },
    AccentSpec {
        x: 0.46,
        y: 0.12,
        delay: 0.14,
        life: 0.24,
        size: 4.0,
        star: false,
    },
    AccentSpec {
        x: 0.64,
        y: 0.05,
        delay: 0.05,
        life: 0.26,
        size: 3.0,
        star: false,
    },
    AccentSpec {
        x: 0.79,
        y: 0.10,
        delay: 0.11,
        life: 0.28,
        size: 8.0,
        star: true,
    },
    AccentSpec {
        x: 0.90,
        y: 0.20,
        delay: 0.18,
        life: 0.26,
        size: 3.5,
        star: false,
    },
    AccentSpec {
        x: 0.36,
        y: 0.22,
        delay: 0.16,
        life: 0.30,
        size: 2.5,
        star: false,
    },
];

const fn spec_for(style: AgentTransitionStyle) -> UiMotionSpec {
    match style {
        AgentTransitionStyle::Expressive => UiMotionSpec {
            duration_seconds: EXPRESSIVE_DURATION_SECONDS,
            easing: UiEasing::EaseOut,
        },
        AgentTransitionStyle::Off | AgentTransitionStyle::Soft => UiMotionSpec {
            duration_seconds: SOFT_DURATION_SECONDS,
            easing: UiEasing::EaseOut,
        },
    }
}

/// One-shot transition state. The host calls `begin` when the surface opens,
/// feeds its existing frame delta into `advance`, and paints while
/// `needs_paint` is true.
#[derive(Debug, Clone)]
pub(crate) struct AgentSurfaceTransition {
    style: AgentTransitionStyle,
    tween: UiTween,
    elapsed: f32,
    rainbow_elapsed: f32,
    active: bool,
    rainbow_active: bool,
    restore_pending: bool,
}

impl Default for AgentSurfaceTransition {
    fn default() -> Self {
        Self {
            style: AgentTransitionStyle::Soft,
            tween: UiTween::new(1.0, spec_for(AgentTransitionStyle::Soft)),
            elapsed: 0.0,
            rainbow_elapsed: 0.0,
            active: false,
            rainbow_active: false,
            restore_pending: false,
        }
    }
}

impl AgentSurfaceTransition {
    /// Starts a fresh one-shot entrance. `Off` keeps the panel settled but
    /// still runs the rainbow identity border; reduced motion suppresses both.
    pub fn begin(&mut self, style: AgentTransitionStyle, reduced_motion: bool) {
        self.style = style;
        self.elapsed = 0.0;
        self.rainbow_elapsed = 0.0;
        self.rainbow_active = !reduced_motion;
        self.restore_pending = false;
        if reduced_motion || style == AgentTransitionStyle::Off {
            self.tween = UiTween::new(1.0, spec_for(style));
            self.active = false;
            return;
        }
        self.tween = UiTween::new(0.0, spec_for(style));
        self.tween.set_target(1.0);
        self.active = true;
    }

    /// Cancels a running entrance. The host still receives one settled paint
    /// so opacity, offsets and accents return to their baseline.
    pub fn cancel(&mut self) {
        if self.active || self.rainbow_active || self.restore_pending {
            self.tween.set_immediate(1.0);
            self.active = false;
            self.rainbow_active = false;
            self.restore_pending = true;
        }
    }

    pub fn advance(&mut self, delta_seconds: f32, reduced_motion: bool) {
        if !self.active && !self.rainbow_active {
            return;
        }
        if reduced_motion {
            self.tween.set_immediate(1.0);
            self.active = false;
            self.rainbow_active = false;
            self.restore_pending = true;
            return;
        }
        let delta = delta_seconds.clamp(0.0, MAX_ADVANCE_SECONDS);
        if self.rainbow_active {
            self.rainbow_elapsed += delta;
            if self.rainbow_elapsed >= RAINBOW_DURATION_SECONDS {
                self.rainbow_elapsed = RAINBOW_DURATION_SECONDS;
                self.rainbow_active = false;
                self.restore_pending = true;
            }
        }
        if self.active {
            self.elapsed += delta;
            self.tween.advance(delta, false);
            if self.tween.is_settled() {
                self.active = false;
                self.restore_pending = true;
            }
        }
    }

    pub fn is_animating(&self) -> bool {
        self.active || self.rainbow_active
    }

    pub fn needs_paint(&self) -> bool {
        self.active || self.rainbow_active || self.restore_pending
    }

    /// Clears the one settled paint request after the host restored the
    /// surface. A running tween keeps painting.
    pub fn mark_painted(&mut self) {
        if !self.active && !self.rainbow_active {
            self.restore_pending = false;
        }
    }

    pub fn paint(&self) -> AgentTransitionPaint {
        if !self.active {
            return AgentTransitionPaint::SETTLED;
        }
        let progress = self.tween.value().clamp(0.0, 1.0);
        AgentTransitionPaint {
            opacity: progress,
            offset: [0.0, (1.0 - progress) * 9.0],
            scale: 0.985 + 0.015 * progress,
        }
    }

    /// The rainbow border runs for its own short window, independent of the
    /// entrance style. Returns `None` once the fade-out finishes.
    pub fn rainbow(&self) -> Option<AgentRainbowState> {
        if !self.rainbow_active {
            return None;
        }
        let progress = (self.rainbow_elapsed / RAINBOW_DURATION_SECONDS).clamp(0.0, 1.0);
        let alpha = (std::f32::consts::PI * progress).sin().max(0.0) * 0.9;
        if alpha <= 0.01 {
            return None;
        }
        Some(AgentRainbowState {
            phase: (self.rainbow_elapsed * 0.30).fract(),
            alpha,
        })
    }

    /// Accents only exist while the Expressive tween is running. Each mark has
    /// its own delay and life so the cluster reads as staggered without a
    /// second animation clock.
    pub fn accents(&self) -> Vec<AgentAccentState> {
        if !self.active || self.style != AgentTransitionStyle::Expressive {
            return Vec::new();
        }
        let fade = self.paint().opacity.clamp(0.0, 1.0);
        let mut accents = Vec::with_capacity(ACCENTS.len());
        for spec in ACCENTS {
            let local = (self.elapsed - spec.delay) / spec.life;
            if !(0.0..1.0).contains(&local) {
                continue;
            }
            let envelope = (std::f32::consts::PI * local).sin().max(0.0);
            let alpha = envelope * 0.85 * fade;
            if alpha <= 0.01 {
                continue;
            }
            accents.push(AgentAccentState {
                x: spec.x,
                y: (spec.y - local * 0.012).clamp(0.0, 1.0),
                size: spec.size * (0.7 + 0.45 * local),
                alpha,
                star: spec.star,
            });
        }
        accents
    }
}

/// Base snapshot of the retained Agent subtree. Capturing once per surface
/// build keeps opacity restoration exact: the transition never compounds its
/// own alpha across frames.
#[derive(Debug, Clone)]
pub(crate) struct AgentPaintScope {
    root_id: String,
    base_rect: UiRect,
    base_layout: Option<UiLayout>,
    opacities: Vec<(String, f32)>,
    valid: bool,
}

impl Default for AgentPaintScope {
    fn default() -> Self {
        Self {
            root_id: String::new(),
            base_rect: UiRect::new(0.0, 0.0, 0.0, 0.0),
            base_layout: None,
            opacities: Vec::new(),
            valid: false,
        }
    }
}

impl AgentPaintScope {
    pub fn is_valid(&self) -> bool {
        self.valid
    }

    pub fn clear(&mut self) {
        self.root_id.clear();
        self.base_rect = UiRect::new(0.0, 0.0, 0.0, 0.0);
        self.base_layout = None;
        self.opacities.clear();
        self.valid = false;
    }

    pub fn capture(&mut self, surface: &UiSurface, root_id: &str, base_rect: UiRect) -> bool {
        let Some(root) = surface.root.find(root_id) else {
            self.clear();
            return false;
        };
        self.root_id.clear();
        self.root_id.push_str(root_id);
        self.base_rect = base_rect;
        self.base_layout = Some(root.layout.clone());
        self.opacities.clear();
        collect_opacities(root, &mut self.opacities);
        self.valid = true;
        true
    }

    /// Applies paint without rebuilding the retained surface. `translate_root`
    /// moves the motion root (the dock wrapper) while the accent layer follows
    /// the same offset; hosts that scale the whole compositor layer pass
    /// `false` and translate there instead.
    pub fn apply(
        &self,
        surface: &mut UiSurface,
        paint: &AgentTransitionPaint,
        translate_root: bool,
        accents: &[AgentAccentState],
        rainbow: Option<AgentRainbowState>,
        overlay_z: i16,
    ) -> bool {
        if !self.valid || surface.root.find(&self.root_id).is_none() {
            return false;
        }
        let opacity = paint.opacity.clamp(0.0, 1.0);
        for (id, base) in &self.opacities {
            if let Some(node) = surface.root.find_mut(id) {
                node.style.opacity = ((*base) * opacity).clamp(0.0, 1.0);
            }
        }
        let mut panel_rect = self.base_rect;
        if translate_root {
            panel_rect = UiRect::new(
                self.base_rect.x + paint.offset[0],
                self.base_rect.y + paint.offset[1],
                self.base_rect.width,
                self.base_rect.height,
            );
            if let Some(layout) = self.base_layout.as_ref() {
                let mut layout = layout.clone();
                if let Some(rect) = layout.rect.as_mut() {
                    rect.x = panel_rect.x;
                    rect.y = panel_rect.y;
                }
                if let Some(root) = surface.root.find_mut(&self.root_id) {
                    root.layout = layout;
                }
            }
        }
        update_accent_overlay(surface, panel_rect, accents, rainbow, overlay_z);
        true
    }
}

fn collect_opacities(node: &UiNode, out: &mut Vec<(String, f32)>) {
    out.push((node.id.clone(), node.style.opacity));
    for child in &node.children {
        collect_opacities(child, out);
    }
}

fn update_accent_overlay(
    surface: &mut UiSurface,
    panel_rect: UiRect,
    accents: &[AgentAccentState],
    rainbow: Option<AgentRainbowState>,
    overlay_z: i16,
) {
    surface
        .root
        .children
        .retain(|child| child.id != AGENT_ACCENT_OVERLAY_ID);
    if accents.is_empty() && rainbow.is_none() {
        return;
    }
    let mut overlay = UiNode::new(AGENT_ACCENT_OVERLAY_ID, UiNodeKind::Root)
        .with_layout(
            UiLayout::absolute(UiRect::new(
                panel_rect.x,
                panel_rect.y,
                panel_rect.width,
                panel_rect.height,
            ))
            .with_z_index(overlay_z),
        )
        .with_style(UiStyle::transparent());
    if let Some(rainbow) = rainbow {
        overlay = overlay.with_child(rainbow_border(panel_rect, rainbow));
    }
    for (index, state) in accents.iter().enumerate() {
        let size = state.size.max(1.0);
        let x = state.x.clamp(0.0, 1.0) * (panel_rect.width - size).max(0.0);
        let y = state.y.clamp(0.0, 1.0) * (panel_rect.height - size).max(0.0);
        let alpha = state.alpha.clamp(0.0, 1.0);
        if state.star {
            let thickness = (size * 0.26).max(1.0);
            let center = (size - thickness) * 0.5;
            let mut horizontal_gradient = raf_ui::rainbow_gradient(index as f32 * 0.17);
            horizontal_gradient.direction = [1.0, 0.0];
            let mut vertical_gradient = raf_ui::rainbow_gradient(index as f32 * 0.17 + 0.18);
            vertical_gradient.direction = [0.0, 1.0];
            for gradient in [&mut horizontal_gradient, &mut vertical_gradient] {
                gradient.start[3] = (f32::from(gradient.start[3]) * alpha).round() as u8;
                gradient.end[3] = (f32::from(gradient.end[3]) * alpha).round() as u8;
            }
            let horizontal = UiNode::new(
                format!("{AGENT_ACCENT_OVERLAY_ID}.{index}.h"),
                UiNodeKind::Panel,
            )
            .with_layout(UiLayout::absolute(UiRect::new(
                0.0, center, size, thickness,
            )))
            .with_visual(UiVisual {
                gradient: Some(horizontal_gradient),
                corners: Some([thickness * 0.5; 4]),
                ..UiVisual::default()
            })
            .with_style(UiStyle::transparent());
            let vertical = UiNode::new(
                format!("{AGENT_ACCENT_OVERLAY_ID}.{index}.v"),
                UiNodeKind::Panel,
            )
            .with_layout(UiLayout::absolute(UiRect::new(
                center, 0.0, thickness, size,
            )))
            .with_visual(UiVisual {
                gradient: Some(vertical_gradient),
                corners: Some([thickness * 0.5; 4]),
                ..UiVisual::default()
            })
            .with_style(UiStyle::transparent());
            overlay = overlay.with_child(
                UiNode::new(
                    format!("{AGENT_ACCENT_OVERLAY_ID}.{index}"),
                    UiNodeKind::Panel,
                )
                .with_layout(UiLayout::absolute(UiRect::new(x, y, size, size)))
                .with_style(UiStyle::transparent())
                .with_child(horizontal)
                .with_child(vertical),
            );
        } else {
            let mut color = raf_ui::rainbow_color(index as f32 * 0.17);
            color[3] = (255.0 * alpha).round() as u8;
            overlay = overlay.with_child(
                UiNode::new(
                    format!("{AGENT_ACCENT_OVERLAY_ID}.{index}"),
                    UiNodeKind::Panel,
                )
                .with_layout(UiLayout::absolute(UiRect::new(x, y, size, size)))
                .with_style(UiStyle {
                    fill: color,
                    radius: size * 0.5,
                    ..UiStyle::transparent()
                }),
            );
        }
    }
    surface.root.children.push(overlay);
}

fn rainbow_border(panel_rect: UiRect, rainbow: AgentRainbowState) -> UiNode {
    let thickness = 2.0_f32.min(panel_rect.width.max(0.0) * 0.5).min(panel_rect.height.max(0.0) * 0.5);
    let mut border = UiNode::new(
        format!("{AGENT_ACCENT_OVERLAY_ID}.rainbow"),
        UiNodeKind::Panel,
    )
    .with_layout(UiLayout::fill(UiFlow::None))
    .with_style(UiStyle::transparent());
    let inner_height = (panel_rect.height - thickness * 2.0).max(0.0);
    let strips = [
        (
            "top",
            UiRect::new(0.0, 0.0, panel_rect.width, thickness),
            rainbow.phase,
            [1.0, 0.0],
        ),
        (
            "bottom",
            UiRect::new(
                0.0,
                (panel_rect.height - thickness).max(0.0),
                panel_rect.width,
                thickness,
            ),
            rainbow.phase + 0.5,
            [1.0, 0.0],
        ),
        (
            "left",
            UiRect::new(0.0, thickness, thickness, inner_height),
            rainbow.phase + 0.75,
            [0.0, 1.0],
        ),
        (
            "right",
            UiRect::new(
                (panel_rect.width - thickness).max(0.0),
                thickness,
                thickness,
                inner_height,
            ),
            rainbow.phase + 0.25,
            [0.0, 1.0],
        ),
    ];
    for (suffix, rect, phase, direction) in strips {
        let mut gradient = raf_ui::rainbow_gradient(phase);
        gradient.direction = direction;
        let alpha = rainbow.alpha.clamp(0.0, 1.0);
        gradient.start[3] = (f32::from(gradient.start[3]) * alpha).round() as u8;
        gradient.end[3] = (f32::from(gradient.end[3]) * alpha).round() as u8;
        border = border.with_child(
            UiNode::new(
                format!("{AGENT_ACCENT_OVERLAY_ID}.rainbow.{suffix}"),
                UiNodeKind::Panel,
            )
            .with_layout(UiLayout::absolute(rect))
            .with_visual(UiVisual {
                gradient: Some(gradient),
                corners: Some([thickness * 0.5; 4]),
                ..UiVisual::default()
            })
            .with_style(UiStyle::transparent()),
        );
    }
    border
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduced_motion_suppresses_the_entrance_and_rainbow() {
        let mut transition = AgentSurfaceTransition::default();
        transition.begin(AgentTransitionStyle::Expressive, true);
        assert!(!transition.is_animating());
        assert!(!transition.needs_paint());
        assert!(transition.accents().is_empty());
        assert!(transition.rainbow().is_none());
        assert_eq!(transition.paint(), AgentTransitionPaint::SETTLED);
    }

    #[test]
    fn off_keeps_the_panel_settled_but_still_runs_the_rainbow() {
        let mut transition = AgentSurfaceTransition::default();
        transition.begin(AgentTransitionStyle::Off, false);
        assert_eq!(transition.paint(), AgentTransitionPaint::SETTLED);
        assert!(transition.is_animating());
        assert!(transition.accents().is_empty());
        transition.advance(0.4, false);
        assert!(transition.rainbow().is_some());
        for _ in 0..20 {
            transition.advance(0.1, false);
        }
        assert!(!transition.is_animating());
        assert!(transition.needs_paint());
        assert!(transition.rainbow().is_none());
        transition.mark_painted();
        assert!(!transition.needs_paint());
    }

    #[test]
    fn soft_entrance_settles_once_and_never_emits_accents() {
        let mut transition = AgentSurfaceTransition::default();
        transition.begin(AgentTransitionStyle::Soft, false);
        assert!(transition.is_animating());
        assert!(transition.paint().opacity < 1.0);
        assert!(transition.accents().is_empty());
        for _ in 0..8 {
            transition.advance(0.05, false);
        }
        // The panel tween is settled; the rainbow border keeps its own clock.
        assert!(transition.is_animating());
        assert!(transition.rainbow().is_some());
        assert_eq!(transition.paint(), AgentTransitionPaint::SETTLED);
        assert!(transition.accents().is_empty());
        for _ in 0..20 {
            transition.advance(0.1, false);
        }
        assert!(!transition.is_animating());
        assert!(transition.needs_paint());
        assert_eq!(transition.paint(), AgentTransitionPaint::SETTLED);
        assert!(transition.accents().is_empty());
        transition.mark_painted();
        assert!(!transition.needs_paint());
    }

    #[test]
    fn expressive_accents_are_staggered_and_disappear_after_settle() {
        let mut transition = AgentSurfaceTransition::default();
        transition.begin(AgentTransitionStyle::Expressive, false);
        transition.advance(0.12, false);
        let first = transition.accents();
        assert!(!first.is_empty());
        assert!(first.len() <= ACCENTS.len());
        assert!(first.iter().all(|accent| accent.alpha > 0.0));
        for _ in 0..20 {
            transition.advance(0.1, false);
        }
        assert!(!transition.is_animating());
        assert!(transition.accents().is_empty());
    }
}
