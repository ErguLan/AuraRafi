//! Shared presence model and in-process agent cursor overlay.
//!
//! One overlay layer draws Pilot's own cursor, CLI/MCP agents from the shared
//! presence feed, and ephemeral Guide annotations. Positions are projected
//! through the same editor camera view-projection used by the viewport; a
//! cursor never invents a reticle when its anchor cannot be resolved.

use std::time::{Duration, Instant};

use glam::{Mat4, Vec3};
use raf_core::scene::{SceneGraph, SceneNodeId};
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiFlow, UiIcon, UiIconId, UiIconSize, UiLayout, UiNode, UiNodeKind,
    UiSurface, UiTextOverflow, UiTextStyle,
};
use raf_ui::{UiRect, UiStyle};

use crate::editor_layout::EditorRect;

pub const PRESENCE_PALETTE: [[u8; 4]; 8] = [
    [34, 211, 238, 255],
    [244, 114, 182, 255],
    [251, 191, 36, 255],
    [163, 230, 53, 255],
    [167, 139, 250, 255],
    [251, 113, 133, 255],
    [56, 189, 248, 255],
    [251, 146, 60, 255],
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresenceKind {
    Pilot,
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresenceVisualState {
    Idle,
    Thinking,
    Acting,
    Holding,
    Playing,
    Error,
    Paused,
}

impl PresenceVisualState {
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Idle => "pilot.presence.idle",
            Self::Thinking => "pilot.presence.thinking",
            Self::Acting => "pilot.presence.acting",
            Self::Holding => "pilot.presence.holding",
            Self::Playing => "pilot.presence.playing",
            Self::Error => "pilot.presence.error",
            Self::Paused => "pilot.presence.paused",
        }
    }
}

#[derive(Debug, Clone)]
pub enum PresenceAnchor {
    Entity(SceneNodeId),
    World([f32; 3]),
    Viewport { x: f32, y: f32 },
    Screen { x: f32, y: f32 },
    None,
}

#[derive(Debug, Clone)]
pub struct PresenceActor {
    pub id: String,
    pub number: u32,
    pub name: String,
    #[allow(dead_code)]
    pub role: String,
    pub harness: String,
    pub kind: PresenceKind,
    pub color: [u8; 4],
    pub state: PresenceVisualState,
    pub caption: String,
    pub anchor: PresenceAnchor,
    pub last_action_at: Instant,
    pub pulse_until: Option<Instant>,
    pub input_chips: Vec<String>,
    pub action_count: u64,
}

impl PresenceAnchor {
    pub fn is_some(&self) -> bool {
        !matches!(self, Self::None)
    }
}

impl PresenceActor {
    pub fn new_pilot(color: [u8; 4], now: Instant) -> Self {
        Self {
            id: "pilot".to_string(),
            number: 1,
            name: "Pilot".to_string(),
            role: "operator".to_string(),
            harness: "editor".to_string(),
            kind: PresenceKind::Pilot,
            color,
            state: PresenceVisualState::Idle,
            caption: String::new(),
            anchor: PresenceAnchor::None,
            last_action_at: now,
            pulse_until: None,
            input_chips: Vec::new(),
            action_count: 0,
        }
    }

    pub fn pulse(&mut self, now: Instant) {
        self.last_action_at = now;
        self.pulse_until = Some(now + Duration::from_millis(520));
        self.action_count = self.action_count.saturating_add(1);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnotationKind {
    Arrow,
    Box,
    Circle,
    Label,
}

#[derive(Debug, Clone)]
pub struct PresenceAnnotation {
    pub id: u64,
    pub kind: AnnotationKind,
    pub anchor: PresenceAnchor,
    pub label: String,
    pub color: [u8; 4],
    #[allow(dead_code)]
    pub created_at: Instant,
    pub expires_at: Instant,
    pub step: u32,
}

impl PresenceAnnotation {
    pub fn expired(&self, now: Instant) -> bool {
        now >= self.expires_at
    }
}

pub fn palette_color(index: u32) -> [u8; 4] {
    PRESENCE_PALETTE[(index as usize) % PRESENCE_PALETTE.len()]
}

fn with_alpha(color: [u8; 4], alpha: u8) -> [u8; 4] {
    [color[0], color[1], color[2], alpha]
}

fn dark_outline() -> [u8; 4] {
    [8, 10, 14, 228]
}

fn fixed(id: &str, x: f32, y: f32, w: f32, h: f32, kind: UiNodeKind) -> UiNode {
    UiNode::new(id, kind).with_layout(UiLayout::absolute(UiRect::new(x, y, w.max(1.0), h.max(1.0))))
}

fn text_value(id: &str, value: &str, style: UiTextStyle, x: f32, y: f32, w: f32, h: f32, overflow: UiTextOverflow) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_value(value)
        .with_text_style(style)
        .with_text_overflow(overflow)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            gap: 4.0,
            ..UiLayout::absolute(UiRect::new(x, y, w.max(1.0), h.max(1.0)))
        })
}

fn projected_position(
    anchor: &PresenceAnchor,
    scene: Option<&SceneGraph>,
    view_projection: Option<Mat4>,
    canvas: EditorRect,
    window: EditorRect,
) -> Option<([f32; 2], bool)> {
    match anchor {
        PresenceAnchor::Screen { x, y } => Some((
            [
                window.x + x.clamp(0.0, 1.0) * window.width,
                window.y + y.clamp(0.0, 1.0) * window.height,
            ],
            true,
        )),
        PresenceAnchor::Viewport { x, y } => Some((
            [
                canvas.x + x.clamp(0.0, 1.0) * canvas.width,
                canvas.y + y.clamp(0.0, 1.0) * canvas.height,
            ],
            true,
        )),
        PresenceAnchor::World(point) => {
            project_or_edge(Vec3::from_array(*point), view_projection, canvas)
        }
        PresenceAnchor::Entity(id) => {
            let point = entity_center(scene?, *id)?;
            project_or_edge(point, view_projection, canvas)
        }
        PresenceAnchor::None => None,
    }
}

fn entity_center(scene: &SceneGraph, id: SceneNodeId) -> Option<Vec3> {
    if scene.get(id).is_none() {
        return None;
    }
    if let Some((min, max)) = raf_core::scene::geometry::node_geometry_bounds(scene, id) {
        return Some((min + max) * 0.5);
    }
    Some(scene.world_matrix(id).col(3).truncate())
}

fn project_or_edge(point: Vec3, view_projection: Option<Mat4>, canvas: EditorRect) -> Option<([f32; 2], bool)> {
    let vp = view_projection?;
    let clip = vp * point.extend(1.0);
    let center = [canvas.x + canvas.width * 0.5, canvas.y + canvas.height * 0.5];
    let project = |clip: glam::Vec4| -> Option<[f32; 2]> {
        if clip.w.abs() < 1e-5 {
            return None;
        }
        let ndc = clip.truncate() / clip.w;
        Some([
            canvas.x + (ndc.x * 0.5 + 0.5) * canvas.width,
            canvas.y + (0.5 - ndc.y * 0.5) * canvas.height,
        ])
    };
    if clip.w > 0.0 {
        let screen = project(clip)?;
        let on_screen = screen[0] >= canvas.x
            && screen[0] <= canvas.x + canvas.width
            && screen[1] >= canvas.y
            && screen[1] <= canvas.y + canvas.height;
        if on_screen {
            return Some((screen, true));
        }
        return Some((clamp_to_canvas_edge(center, screen, canvas), false));
    }
    // Behind the camera: use the flipped clip to derive an edge direction.
    let flipped = project(glam::Vec4::new(-clip.x, -clip.y, clip.z, -clip.w)).unwrap_or(center);
    Some((clamp_to_canvas_edge(center, flipped, canvas), false))
}

fn clamp_to_canvas_edge(center: [f32; 2], target: [f32; 2], canvas: EditorRect) -> [f32; 2] {
    let dx = target[0] - center[0];
    let dy = target[1] - center[1];
    let length = (dx * dx + dy * dy).sqrt().max(0.001);
    let nx = dx / length;
    let ny = dy / length;
    let half_w = (canvas.width * 0.5 - 26.0).max(4.0);
    let half_h = (canvas.height * 0.5 - 26.0).max(4.0);
    let scale_x = if nx.abs() > 1e-4 { half_w / nx.abs() } else { f32::INFINITY };
    let scale_y = if ny.abs() > 1e-4 { half_h / ny.abs() } else { f32::INFINITY };
    let t = scale_x.min(scale_y).max(0.0);
    [center[0] + nx * t, center[1] + ny * t]
}

fn state_color(state: PresenceVisualState, color: [u8; 4], palette: StudioUiPalette) -> [u8; 4] {
    let tokens = palette.tokens();
    match state {
        PresenceVisualState::Holding => tokens.warning,
        PresenceVisualState::Error => tokens.danger,
        PresenceVisualState::Idle | PresenceVisualState::Paused => with_alpha(color, 170),
        _ => color,
    }
}

fn state_icon(state: PresenceVisualState) -> UiIconId {
    match state {
        PresenceVisualState::Idle => UiIconId::Agent,
        PresenceVisualState::Thinking => UiIconId::Focus,
        PresenceVisualState::Acting => UiIconId::Move,
        PresenceVisualState::Holding => UiIconId::Lock,
        PresenceVisualState::Playing => UiIconId::Play,
        PresenceVisualState::Error => UiIconId::Error,
        PresenceVisualState::Paused => UiIconId::Pause,
    }
}

/// Builds the full-window presence overlay. The returned surface uses window
/// logical coordinates; its host is a pass-through layer that never processes
/// pointer input.
pub fn build_presence_surface(
    palette: StudioUiPalette,
    window: EditorRect,
    canvas: EditorRect,
    scene: Option<&SceneGraph>,
    view_projection: Option<Mat4>,
    actors: &[PresenceActor],
    annotations: &[PresenceAnnotation],
    now: Instant,
    language: raf_core::Language,
    show_cursors: bool,
    show_annotations: bool,
) -> UiSurface {
    let tokens = palette.tokens();
    // During minimize/restore transitions the OS can report a tiny logical
    // client rect for a frame. Never clamp a cursor into impossible bounds.
    if !window.width.is_finite()
        || !window.height.is_finite()
        || window.width < 64.0
        || window.height < 64.0
    {
        let empty = UiNode::new("presence.root", UiNodeKind::Root)
            .with_layout(UiLayout::fill(UiFlow::None))
            .with_style(UiStyle::transparent());
        return UiSurface::new("editor.agent.presence", palette, empty);
    }
    let mut root = fixed("presence.root", 0.0, 0.0, window.width, window.height, UiNodeKind::Root)
        .with_style(UiStyle::transparent());
    let active: Vec<&PresenceActor> = actors
        .iter()
        .filter(|actor| {
            !(actor.kind == PresenceKind::External
                && actors.iter().filter(|other| other.kind == PresenceKind::External).count() < 2
                && !actors.iter().any(|other| other.kind == PresenceKind::Pilot))
        })
        .collect();

    // Annotations sit beneath cursors so a pointer and nameplate stay legible.
    if show_annotations {
        for annotation in annotations {
            if annotation.expired(now) {
                continue;
            }
            let Some((pos, on_screen)) = projected_position(&annotation.anchor, scene, view_projection, canvas, window) else {
                continue;
            };
            let color = annotation.color;
            let prefix = format!("presence.annotation.{}", annotation.id);
            root = append_annotation(root, &prefix, annotation, pos, on_screen, color, tokens.text);
        }
    }

    if show_cursors {
        for (index, actor) in active.iter().enumerate() {
            let Some((pos, on_screen)) = projected_position(&actor.anchor, scene, view_projection, canvas, window) else {
                continue;
            };
            let color = state_color(actor.state, actor.color, palette);
            let alpha = if actor.state == PresenceVisualState::Idle || actor.state == PresenceVisualState::Paused {
                180
            } else {
                255
            };
            let min_x = window.x + 18.0;
            let max_x = window.x + window.width - 18.0;
            let min_y = window.y + 18.0;
            let max_y = window.y + window.height - 18.0;
            let px = if max_x >= min_x {
                pos[0].clamp(min_x, max_x)
            } else {
                window.x + window.width * 0.5
            };
            let py = if max_y >= min_y {
                pos[1].clamp(min_y, max_y)
            } else {
                window.y + window.height * 0.5
            };
            let prefix = format!("presence.actor.{}", actor.id);
            let pushing = actor
                .pulse_until
                .is_some_and(|until| now < until);
            // Soft dark outline ring.
            root = root.with_child(
                fixed(&format!("{prefix}.outline"), px - 20.0, py - 20.0, 40.0, 40.0, UiNodeKind::Panel)
                    .with_style(UiStyle {
                        fill: [0, 0, 0, 0],
                        border: with_alpha(dark_outline(), if alpha == 255 { 200 } else { 120 }),
                        text: tokens.text,
                        border_width: 3.0,
                        radius: 20.0,
                        opacity: 1.0,
                    }),
            );
            // Main reticle ring (circle radius 14).
            root = root.with_child(
                fixed(&format!("{prefix}.ring"), px - 14.0, py - 14.0, 28.0, 28.0, UiNodeKind::Panel)
                    .with_style(UiStyle {
                        fill: [0, 0, 0, 0],
                        border: with_alpha(color, alpha),
                        text: tokens.text,
                        border_width: 2.0,
                        radius: 14.0,
                        opacity: 1.0,
                    }),
            );
            // Precision ticks around the reticle.
            for (suffix, dx, dy, w, h) in [
                ("tick.n", 0.0, -19.0, 2.0, 6.0),
                ("tick.s", 0.0, 13.0, 2.0, 6.0),
                ("tick.w", -19.0, 0.0, 6.0, 2.0),
                ("tick.e", 13.0, 0.0, 6.0, 2.0),
            ] {
                root = root.with_child(
                    fixed(&format!("{prefix}.{suffix}"), px + dx - w * 0.5 + (if suffix == "tick.n" || suffix == "tick.s" { 1.0 } else { 0.0 }), py + dy - h * 0.5 + (if suffix == "tick.w" || suffix == "tick.e" { 1.0 } else { 0.0 }), w, h, UiNodeKind::Panel)
                        .with_style(UiStyle {
                            fill: with_alpha(color, alpha),
                            border: with_alpha(color, alpha),
                            text: tokens.text,
                            border_width: 0.0,
                            radius: 1.0,
                            opacity: 1.0,
                        }),
                );
            }
            // Exact hotspot dot.
            root = root.with_child(
                fixed(&format!("{prefix}.dot"), px - 3.5, py - 3.5, 7.0, 7.0, UiNodeKind::Panel)
                    .with_style(UiStyle {
                        fill: with_alpha(color, alpha),
                        border: with_alpha(dark_outline(), 230),
                        text: tokens.text,
                        border_width: 1.0,
                        radius: 3.5,
                        opacity: 1.0,
                    }),
            );
            if pushing {
                root = root.with_child(
                    fixed(&format!("{prefix}.pulse"), px - 25.0, py - 25.0, 50.0, 50.0, UiNodeKind::Panel)
                        .with_style(UiStyle {
                            fill: with_alpha(color, 28),
                            border: with_alpha(color, 190),
                            text: tokens.text,
                            border_width: 1.5,
                            radius: 25.0,
                            opacity: 1.0,
                        }),
                );
            }

            // Nameplate: index + short name + state icon.
            let title = if actor.kind == PresenceKind::Pilot && actor.harness.is_empty() {
                format!("{:02}  {}", actor.number, actor.name)
            } else {
                format!("{:02}  {}", actor.number, actor.name)
            };
            let estimated = (title.chars().count() as f32 * 6.4 + 44.0).clamp(86.0, 212.0);
            let plate_w = estimated;
            let plate_h = 24.0;
            let plate_x = (px + 20.0).min(window.x + window.width - plate_w - 8.0).max(window.x + 8.0);
            let plate_y = (py - 34.0).max(canvas.y + 8.0);
            root = root.with_child(
                fixed(&format!("{prefix}.plate.bg"), plate_x, plate_y, plate_w, plate_h, UiNodeKind::Panel)
                    .with_style(UiStyle {
                        fill: [14, 16, 22, if alpha == 255 { 236 } else { 188 }],
                        border: with_alpha(color, if alpha == 255 { 235 } else { 150 }),
                        text: tokens.text,
                        border_width: 1.0,
                        radius: 8.0,
                        opacity: 1.0,
                    }),
            );
            root = root.with_child(
                fixed(&format!("{prefix}.plate.accent"), plate_x, plate_y + 4.0, 3.0, plate_h - 8.0, UiNodeKind::Panel)
                    .with_style(UiStyle {
                        fill: with_alpha(color, alpha),
                        border: with_alpha(color, alpha),
                        text: tokens.text,
                        border_width: 0.0,
                        radius: 1.5,
                        opacity: 1.0,
                    }),
            );
            root = root.with_child(
                fixed(&format!("{prefix}.plate.icon"), plate_x + 8.0, plate_y + 4.0, 16.0, 16.0, UiNodeKind::Label)
                    .with_icon(UiIcon::new(state_icon(actor.state)).with_size(UiIconSize::Small).with_tint(with_alpha(color, alpha))),
            );
            let name_style = UiTextStyle::button([246, 248, 252, if alpha == 255 { 255 } else { 190 }]);
            root = root.with_child(text_value(
                &format!("{prefix}.plate.name"),
                &title,
                name_style,
                plate_x + 28.0,
                plate_y + 4.0,
                plate_w - 34.0,
                plate_h - 6.0,
                UiTextOverflow::Ellipsis,
            ));
            // Secondary line: state (localized key) + optional caption/input chips.
            let state_key = actor.state.label_key();
            let mut secondary_y = plate_y + plate_h + 3.0;
            let mut secondary = raf_core::i18n::t(state_key, language);
            if !actor.caption.is_empty() {
                secondary.push_str(" · ");
                secondary.push_str(&actor.caption);
            }
            let secondary_w = (secondary.chars().count() as f32 * 5.8 + 18.0).clamp(92.0, 220.0);
            root = root.with_child(
                fixed(&format!("{prefix}.plate.caption.bg"), plate_x, secondary_y, secondary_w, 20.0, UiNodeKind::Panel)
                    .with_style(UiStyle {
                        fill: [12, 14, 19, if alpha == 255 { 214 } else { 160 }],
                        border: with_alpha(color, 110),
                        text: tokens.text,
                        border_width: 1.0,
                        radius: 6.0,
                        opacity: 1.0,
                    }),
            );
            root = root
                .with_child(
                    UiNode::new(format!("{prefix}.plate.caption.key"), UiNodeKind::Label)
                        .with_text_key(state_key)
                        .with_text_style(UiTextStyle::label([224, 228, 236, 235]).with_size(10.5))
                        .with_text_overflow(UiTextOverflow::Clip)
                        .with_layout(UiLayout {
                            flow: UiFlow::Row,
                            align_items: raf_ui::UiAlign::Center,
                            ..UiLayout::absolute(UiRect::new(plate_x + 8.0, secondary_y, 78.0, 20.0))
                        }),
                );
            if !actor.caption.is_empty() {
                let caption_w = (secondary_w - 82.0).max(18.0);
                let caption_x = plate_x + 74.0;
                root = root.with_child(text_value(
                    &format!("{prefix}.plate.caption.value"),
                    &actor.caption,
                    UiTextStyle::label([176, 184, 196, 230]).with_size(10.5),
                    caption_x,
                    secondary_y + 2.0,
                    caption_w,
                    18.0,
                    UiTextOverflow::Ellipsis,
                ));
            }
            secondary_y += 23.0;
            for (chip_index, chip) in actor.input_chips.iter().take(5).enumerate() {
                let chip_w = (chip.chars().count() as f32 * 6.6 + 14.0).clamp(26.0, 112.0);
                let chip_x = plate_x + (chip_index as f32 * 4.0).min(12.0) + if chip_index == 0 { 0.0 } else { 0.0 };
                let offset_x = actor
                    .input_chips
                    .iter()
                    .take(chip_index)
                    .map(|text| (text.chars().count() as f32 * 6.6 + 14.0).clamp(26.0, 112.0) + 4.0)
                    .sum::<f32>();
                if plate_x + offset_x + chip_w > window.x + window.width - 8.0 {
                    break;
                }
                root = root.with_child(
                    fixed(&format!("{prefix}.input.{chip_index}"), plate_x + offset_x, secondary_y, chip_w, 19.0, UiNodeKind::Panel)
                        .with_style(UiStyle {
                            fill: [20, 22, 28, 224],
                            border: with_alpha(color, 180),
                            text: tokens.text,
                            border_width: 1.0,
                            radius: 5.0,
                            opacity: 1.0,
                        }),
                );
                root = root.with_child(text_value(
                    &format!("{prefix}.input.{chip_index}.text"),
                    chip,
                    UiTextStyle::button([238, 242, 248, 245]).with_size(10.0),
                    plate_x + offset_x + 5.0,
                    secondary_y + 2.0,
                    chip_w - 8.0,
                    16.0,
                    UiTextOverflow::Clip,
                ));
                let _ = chip_x;
            }
            if !on_screen {
                // Edge pin for off-viewport anchors: a small directional tag,
                // never a fake precision reticle.
                root = root.with_child(
                    fixed(&format!("{prefix}.edge"), px - 5.0, py - 5.0, 10.0, 10.0, UiNodeKind::Panel)
                        .with_style(UiStyle {
                            fill: with_alpha(color, 220),
                            border: with_alpha(dark_outline(), 220),
                            text: tokens.text,
                            border_width: 1.5,
                            radius: 5.0,
                            opacity: 1.0,
                        }),
                );
            }
            let _ = index;
        }
    }

    // Presence rail for multiple agents: compact numbered roster top-right.
    if active.len() >= 2 {
        let rail_h = 28.0;
        let mut total = 8.0;
        let chips: Vec<(&PresenceActor, String, f32)> = active
            .iter()
            .map(|actor| {
                let short = actor
                    .name
                    .split_whitespace()
                    .next()
                    .unwrap_or("Agent");
                let label = format!("{:02} {short}", actor.number);
                let width = (label.chars().count() as f32 * 6.4 + 22.0).clamp(44.0, 112.0);
                total += width + 6.0;
                (*actor, label, width)
            })
            .collect();
        let rail_x = canvas.x + canvas.width - total - 12.0;
        let rail_y = canvas.y + 12.0;
        if rail_x > canvas.x + 12.0 {
            root = root.with_child(
                fixed("presence.rail.bg", rail_x, rail_y, total + 2.0, rail_h, UiNodeKind::Panel)
                    .with_style(UiStyle {
                        fill: [12, 14, 19, 224],
                        border: [54, 60, 72, 220],
                        text: tokens.text,
                        border_width: 1.0,
                        radius: 14.0,
                        opacity: 1.0,
                    }),
            );
            let mut x = rail_x + 8.0;
            for (actor, label, width) in chips {
                let color = state_color(actor.state, actor.color, palette);
                root = root.with_child(
                    fixed(&format!("presence.rail.chip.{}", actor.id), x, rail_y + 4.0, width, 20.0, UiNodeKind::Panel)
                        .with_style(UiStyle {
                            fill: [22, 25, 33, 236],
                            border: with_alpha(color, 220),
                            text: tokens.text,
                            border_width: 1.0,
                            radius: 10.0,
                            opacity: 1.0,
                        }),
                );
                root = root.with_child(text_value(
                    &format!("presence.rail.chip.{}.text", actor.id),
                    &label,
                    UiTextStyle::button(color),
                    x + 6.0,
                    rail_y + 6.0,
                    width - 10.0,
                    16.0,
                    UiTextOverflow::Ellipsis,
                ));
                x += width + 6.0;
            }
        }
    }

    UiSurface::new("editor.agent.presence", palette, root)
}

fn append_annotation(
    mut root: UiNode,
    prefix: &str,
    annotation: &PresenceAnnotation,
    pos: [f32; 2],
    on_screen: bool,
    color: [u8; 4],
    text_color: [u8; 4],
) -> UiNode {
    if !on_screen {
        return root;
    }
    let (px, py) = (pos[0], pos[1]);
    let (w, h) = match annotation.kind {
        AnnotationKind::Box => (96.0, 68.0),
        AnnotationKind::Circle => (56.0, 56.0),
        AnnotationKind::Arrow => (18.0, 18.0),
        AnnotationKind::Label => (10.0, 10.0),
    };
    if matches!(annotation.kind, AnnotationKind::Box | AnnotationKind::Circle) {
        root = root.with_child(
            fixed(&format!("{prefix}.frame"), px - w * 0.5, py - h * 0.5, w, h, UiNodeKind::Panel)
                .with_style(UiStyle {
                    fill: with_alpha(color, 30),
                    border: with_alpha(color, 236),
                    text: text_color,
                    border_width: 2.0,
                    radius: if annotation.kind == AnnotationKind::Circle { w * 0.5 } else { 9.0 },
                    opacity: 1.0,
                }),
        );
    } else if annotation.kind == AnnotationKind::Arrow {
        // A dotted approach tail plus a bold head marker; never pretends to be
        // a full vector path while still reading as a pointer.
        for step in 0..5 {
            let t = step as f32 / 4.0;
            let dot_x = px - 34.0 * (1.0 - t);
            let dot_y = py + 26.0 * (1.0 - t);
            let size = 3.0 + t * 2.0;
            root = root.with_child(
                fixed(&format!("{prefix}.tail.{step}"), dot_x - size * 0.5, dot_y - size * 0.5, size, size, UiNodeKind::Panel)
                    .with_style(UiStyle {
                        fill: with_alpha(color, (140.0 + 100.0 * t) as u8),
                        border: [0, 0, 0, 0],
                        text: color,
                        border_width: 0.0,
                        radius: size * 0.5,
                        opacity: 1.0,
                    }),
            );
        }
    }
    root = root.with_child(
        fixed(&format!("{prefix}.anchor"), px - 5.0, py - 5.0, 10.0, 10.0, UiNodeKind::Panel)
            .with_style(UiStyle {
                fill: with_alpha(color, 235),
                border: with_alpha(dark_outline(), 230),
                text: color,
                border_width: 1.5,
                radius: 5.0,
                opacity: 1.0,
            }),
    );
    if !annotation.label.is_empty() {
        let label = if annotation.step > 0 {
            format!("{}. {}", annotation.step, annotation.label)
        } else {
            annotation.label.clone()
        };
        let chip_w = (label.chars().count() as f32 * 6.4 + 18.0).clamp(56.0, 236.0);
        let chip_x = (px - w * 0.5).max(6.0);
        let chip_y = (py - h * 0.5 - 26.0).max(30.0);
        root = root.with_child(
            fixed(&format!("{prefix}.label.bg"), chip_x, chip_y, chip_w, 22.0, UiNodeKind::Panel)
                .with_style(UiStyle {
                    fill: [12, 14, 19, 236],
                    border: with_alpha(color, 230),
                    text: text_color,
                    border_width: 1.0,
                    radius: 7.0,
                    opacity: 1.0,
                }),
        );
        root = root.with_child(text_value(
            &format!("{prefix}.label.text"),
            &label,
            UiTextStyle::button([244, 247, 252, 255]),
            chip_x + 8.0,
            chip_y + 3.0,
            chip_w - 12.0,
            17.0,
            UiTextOverflow::Ellipsis,
        ));
    }
    root
}
