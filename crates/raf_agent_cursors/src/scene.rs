//! Overlay simulation state: visible agents, animation, click rings and
//! per-agent colors. Rendering receives this state and draws into a software
//! buffer; nothing here touches the editor process or scene documents.

use crate::model::{CursorPoint, FeedAgent, FeedEvent};
use std::time::{Duration, Instant};

pub const MOVE_DURATION: Duration = Duration::from_millis(450);
pub const ARRIVAL_RING_DURATION: Duration = Duration::from_millis(420);
pub const SMALL_RING_DURATION: Duration = Duration::from_millis(280);
pub const PULSE_DURATION: Duration = Duration::from_millis(240);
const IDLE_TTL_MS: u64 = 30_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

const fn rgba(r: u8, g: u8, b: u8) -> Rgba {
    Rgba { r, g, b, a: 255 }
}

const BASE_PALETTE: [Rgba; 8] = [
    rgba(34, 229, 255),  // cyan
    rgba(255, 72, 196),  // magenta
    rgba(255, 194, 48),  // amber
    rgba(146, 255, 72),  // lime
    rgba(166, 108, 255), // violet
    rgba(255, 110, 92),  // coral
    rgba(82, 168, 255),  // sky blue
    rgba(255, 142, 42),  // orange
];

/// Returns the active palette for a roster size. The first eight agents use
/// curated vivid colors; additional agents get deterministic generated hues
/// so the palette always matches the number of visible agents.
pub fn palette_for_count(count: usize) -> Vec<Rgba> {
    if count == 0 {
        return Vec::new();
    }
    let mut palette = Vec::with_capacity(count);
    for color in BASE_PALETTE.iter().take(count) {
        palette.push(*color);
    }
    let mut index = BASE_PALETTE.len();
    while palette.len() < count {
        let hue = (index as f32 * 137.508 + 25.0) % 360.0;
        palette.push(hsv_to_rgb(hue, 0.82, 0.98));
        index += 1;
    }
    palette
}

fn hsv_to_rgb(hue: f32, saturation: f32, value: f32) -> Rgba {
    let h = ((hue % 360.0) + 360.0) % 360.0 / 60.0;
    let c = value * saturation;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = value - c;
    let channel = |component: f32| ((component + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    rgba(channel(r), channel(g), channel(b))
}

/// Alive means either explicitly alive, or idle while its expiry/lease holds.
pub fn agent_is_alive(agent: &FeedAgent, now_ms: u64) -> bool {
    let state = agent.state.trim().to_ascii_lowercase();
    if state == "alive" {
        return true;
    }
    if state == "idle" {
        if agent.expires_at_ms > 0 {
            return now_ms <= agent.expires_at_ms;
        }
        return agent.last_seen_ms > 0 && now_ms <= agent.last_seen_ms.saturating_add(IDLE_TTL_MS);
    }
    false
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn seed_for(id: &str, name: &str, number: u32) -> u32 {
    let mut bytes = Vec::with_capacity(id.len() + name.len() + 4);
    bytes.extend_from_slice(id.as_bytes());
    bytes.push(b'|');
    bytes.extend_from_slice(name.as_bytes());
    bytes.push(b'|');
    bytes.extend_from_slice(&number.to_le_bytes());
    fnv1a(&bytes) as u32
}

/// Event target in normalized client coordinates. A missing, non-finite or
/// malformed cursor falls back to a deterministic viewport point derived from
/// the command/summary hash.
pub fn event_target(event: &FeedEvent) -> [f32; 2] {
    if let Some(CursorPoint { x, y }) = event.cursor {
        if x.is_finite() && y.is_finite() {
            return [(x as f32).clamp(0.0, 1.0), (y as f32).clamp(0.0, 1.0)];
        }
    }
    fallback_target(event)
}

fn fallback_target(event: &FeedEvent) -> [f32; 2] {
    let mut bytes = Vec::with_capacity(event.command.len() + event.summary.len() + 1);
    bytes.extend_from_slice(event.command.as_bytes());
    bytes.push(b'|');
    bytes.extend_from_slice(event.summary.as_bytes());
    let hash = fnv1a(&bytes);
    let rx = (hash & 0xffff) as f32 / 65535.0;
    let ry = ((hash >> 16) & 0xffff) as f32 / 65535.0;
    // Keep the fallback point inside a comfortable central viewport region.
    [0.18 + rx * 0.64, 0.18 + ry * 0.60]
}

#[derive(Debug, Clone, Copy)]
pub struct ClickRing {
    pub center: [f32; 2],
    pub start: Instant,
    pub duration: Duration,
    pub strong: bool,
}

#[derive(Debug, Clone)]
pub struct AgentCursor {
    pub id: String,
    pub number: u32,
    pub name: String,
    pub harness: String,
    pub state: String,
    pub color: Rgba,
    pos_from: [f32; 2],
    pos_to: [f32; 2],
    anim_start: Option<Instant>,
    anim_duration: Duration,
    arrival_ring_pending: bool,
    pub ring: Option<ClickRing>,
    pub pulse_start: Option<Instant>,
    pub last_event_at: Option<Instant>,
    pub seed: u32,
}

impl AgentCursor {
    fn new(agent: &FeedAgent, number: u32, color: Rgba) -> Self {
        let seed = seed_for(&agent.id, &agent.name, number);
        Self {
            id: agent.id.clone(),
            number,
            name: agent.name.clone(),
            harness: agent.harness.clone(),
            state: agent.state.clone(),
            color,
            pos_from: [0.0, 0.0],
            pos_to: [0.0, 0.0],
            anim_start: None,
            anim_duration: MOVE_DURATION,
            arrival_ring_pending: false,
            ring: None,
            pulse_start: None,
            last_event_at: None,
            seed,
        }
    }

    pub fn position_at(&self, now: Instant) -> [f32; 2] {
        if let Some(start) = self.anim_start {
            let denominator = self.anim_duration.as_secs_f32().max(0.0001);
            let t =
                (now.saturating_duration_since(start).as_secs_f32() / denominator).clamp(0.0, 1.0);
            let eased = 1.0 - (1.0 - t).powi(3);
            [
                self.pos_from[0] + (self.pos_to[0] - self.pos_from[0]) * eased,
                self.pos_from[1] + (self.pos_to[1] - self.pos_from[1]) * eased,
            ]
        } else {
            self.pos_to
        }
    }

    fn apply_move(&mut self, target: [f32; 2], now: Instant) {
        let current = self.position_at(now);
        self.pos_from = current;
        self.pos_to = target;
        self.last_event_at = Some(now);
        let dx = target[0] - current[0];
        let dy = target[1] - current[1];
        if (dx * dx + dy * dy).sqrt() < 0.002 {
            self.pos_from = target;
            self.anim_start = None;
            self.arrival_ring_pending = false;
            self.ring = Some(ClickRing {
                center: target,
                start: now,
                duration: ARRIVAL_RING_DURATION,
                strong: true,
            });
            self.pulse_start = Some(now);
        } else {
            self.anim_start = Some(now);
            self.anim_duration = MOVE_DURATION;
            self.arrival_ring_pending = true;
        }
    }

    fn trigger_small_pulse(&mut self, now: Instant) {
        let current = self.position_at(now);
        self.ring = Some(ClickRing {
            center: current,
            start: now,
            duration: SMALL_RING_DURATION,
            strong: false,
        });
        self.pulse_start = Some(now);
        self.last_event_at = Some(now);
    }

    pub fn pulse_scale(&self, now: Instant) -> f32 {
        let Some(start) = self.pulse_start else {
            return 1.0;
        };
        let elapsed = now.saturating_duration_since(start).as_secs_f32();
        let duration = PULSE_DURATION.as_secs_f32();
        if elapsed >= duration {
            return 1.0;
        }
        let t = (elapsed / duration).clamp(0.0, 1.0);
        1.0 + 0.12 * (std::f32::consts::PI * t).sin()
    }

    /// Subtle pixel-space drift for idle/relaxed cursors. It never fights an
    /// active transition and starts only after a cursor has received an event.
    pub fn drift_pixels(&self, now: Instant, scene_time_secs: f32) -> (f32, f32) {
        if self.anim_start.is_some() {
            return (0.0, 0.0);
        }
        let Some(last_event) = self.last_event_at else {
            return (0.0, 0.0);
        };
        let since = now.saturating_duration_since(last_event).as_secs_f32();
        let idle = self.state.trim().eq_ignore_ascii_case("idle");
        let delay = if idle { 0.4 } else { 1.6 };
        let ramp = smoothstep(0.0, 1.0, ((since - delay) / 1.4).clamp(0.0, 1.0));
        if ramp <= 0.0 {
            return (0.0, 0.0);
        }
        let amplitude = if idle { 3.2 } else { 1.6 };
        let phase = (self.seed % 628) as f32 / 100.0;
        let dx = amplitude
            * ramp
            * ((scene_time_secs * 0.85 + phase).sin()
                + 0.35 * (scene_time_secs * 1.7 + phase * 1.3).sin());
        let dy = amplitude * 0.6 * ramp * (scene_time_secs * 1.05 + phase * 1.7 + 1.3).sin();
        (dx, dy)
    }

    pub fn label_text(&self) -> String {
        let name = self.name.trim();
        let mut label = format!("Agent {}", self.number);
        if !name.is_empty() {
            label.push_str(" · ");
            label.push_str(name);
        }
        let harness = self.harness.trim();
        if !harness.is_empty() {
            label.push_str(" · BY ");
            label.push_str(&harness.to_uppercase());
        }
        label
    }
}

pub fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Debug)]
pub struct Scene {
    pub cursors: Vec<AgentCursor>,
    started_at: Instant,
    active: bool,
    last_seq: Option<u64>,
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}

impl Scene {
    pub fn new() -> Self {
        Self {
            cursors: Vec::new(),
            started_at: Instant::now(),
            active: false,
            last_seq: None,
        }
    }

    pub fn active(&self) -> bool {
        self.active
    }

    pub fn started_at(&self) -> Instant {
        self.started_at
    }

    /// Logical visibility gate. Going hidden clears transient cursor visuals
    /// while keeping the last processed sequence so a later enable does not
    /// replay old events.
    pub fn set_active(&mut self, active: bool) {
        if active {
            if !self.active {
                self.active = true;
                self.started_at = Instant::now();
            }
        } else {
            self.active = false;
            self.cursors.clear();
        }
    }

    /// Rebuilds the live roster while preserving cursor positions and
    /// animations for agents that stay alive. Colors follow sorted roster
    /// order; newly observed agents start at local (0, 0).
    pub fn sync_roster(&mut self, agents: &[FeedAgent], now_ms: u64) {
        if !self.active {
            self.cursors.clear();
            return;
        }
        let mut alive: Vec<&FeedAgent> = agents
            .iter()
            .filter(|agent| agent_is_alive(*agent, now_ms))
            .collect();
        if alive.len() < 2 {
            self.cursors.clear();
            return;
        }
        alive.sort_by(|left, right| {
            let left_number = if left.number == 0 {
                u32::MAX
            } else {
                left.number
            };
            let right_number = if right.number == 0 {
                u32::MAX
            } else {
                right.number
            };
            left_number
                .cmp(&right_number)
                .then_with(|| left.id.cmp(&right.id))
        });
        let palette = palette_for_count(alive.len());
        let mut old = std::mem::take(&mut self.cursors);
        let mut next = Vec::with_capacity(alive.len());
        for (index, agent) in alive.iter().enumerate() {
            let number = if agent.number == 0 {
                index as u32 + 1
            } else {
                agent.number
            };
            let color = palette
                .get(index)
                .copied()
                .unwrap_or_else(|| rgba(34, 229, 255));
            if let Some(previous_index) = old
                .iter()
                .position(|cursor| !agent.id.is_empty() && cursor.id == agent.id)
            {
                let mut cursor = old.swap_remove(previous_index);
                cursor.number = number;
                cursor.name = agent.name.clone();
                cursor.harness = agent.harness.clone();
                cursor.state = agent.state.clone();
                cursor.color = color;
                next.push(cursor);
            } else {
                next.push(AgentCursor::new(*agent, number, color));
            }
        }
        self.cursors = next;
    }

    /// Advances event processing. The first observed feed records the current
    /// newest sequence and skips all historical events. Returns one printable
    /// log line per processed/skipped event for `--print` diagnostics.
    pub fn observe_events(&mut self, events: &[FeedEvent], now: Instant) -> Vec<String> {
        let mut lines = Vec::new();
        if self.last_seq.is_none() {
            let max_seq = events.iter().map(|event| event.seq).max().unwrap_or(0);
            self.last_seq = Some(max_seq);
            if !events.is_empty() {
                lines.push(format!(
                    "[feed] initialized at seq {max_seq}; skipped {} historical event(s)",
                    events.len()
                ));
            }
            return lines;
        }
        let last = self.last_seq.unwrap_or(0);
        let mut pending: Vec<&FeedEvent> = events.iter().filter(|event| event.seq > last).collect();
        pending.sort_by_key(|event| event.seq);
        for event in pending {
            let current_last = self.last_seq.unwrap_or(0);
            if event.seq <= current_last {
                continue;
            }
            self.last_seq = Some(event.seq);
            let mut action = "ignored-inactive";
            if self.active {
                let index = self
                    .cursors
                    .iter()
                    .position(|cursor| cursor.id == event.agent_id)
                    .or_else(|| {
                        if event.agent_id.is_empty() {
                            self.cursors
                                .iter()
                                .position(|cursor| cursor.number == event.number)
                        } else {
                            None
                        }
                    });
                if let Some(index) = index {
                    let cursor = &mut self.cursors[index];
                    if event.ok && event.changed {
                        cursor.apply_move(event_target(event), now);
                        action = "move";
                    } else {
                        cursor.trigger_small_pulse(now);
                        action = "pulse";
                    }
                } else {
                    action = "ignored-unknown-agent";
                }
            }
            let cursor_info = event
                .cursor
                .map(|point| format!("({:.3},{:.3})", point.x, point.y))
                .unwrap_or_else(|| "(fallback)".to_string());
            let agent_id = if event.agent_id.is_empty() {
                "<none>"
            } else {
                event.agent_id.as_str()
            };
            lines.push(format!(
                "[event] seq={} agent={} ok={} changed={} command={} cursor={} action={}",
                event.seq,
                agent_id,
                event.ok,
                event.changed,
                if event.command.is_empty() {
                    "<none>"
                } else {
                    event.command.as_str()
                },
                cursor_info,
                action
            ));
        }
        lines
    }

    pub fn update(&mut self, now: Instant) {
        for cursor in &mut self.cursors {
            if let Some(start) = cursor.anim_start {
                if now.saturating_duration_since(start) >= cursor.anim_duration {
                    cursor.anim_start = None;
                    cursor.pos_from = cursor.pos_to;
                    if cursor.arrival_ring_pending {
                        cursor.arrival_ring_pending = false;
                        cursor.ring = Some(ClickRing {
                            center: cursor.pos_to,
                            start: now,
                            duration: ARRIVAL_RING_DURATION,
                            strong: true,
                        });
                        cursor.pulse_start = Some(now);
                    }
                }
            }
            if let Some(ring) = cursor.ring {
                if now >= ring.start + ring.duration {
                    cursor.ring = None;
                }
            }
            if let Some(pulse_start) = cursor.pulse_start {
                if now.saturating_duration_since(pulse_start) >= PULSE_DURATION {
                    cursor.pulse_start = None;
                }
            }
        }
    }
}
