//! Motion timeline documents, easing curves and pure key sampling.
//!
//! A clip is a bounded collection of tracks targeting scene entities or RafUI
//! nodes plus timed events. Validation is centralized here so asset loading and
//! runtime playback apply the same rules.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Only schema version understood by this build.
pub const MOTION_DOCUMENT_VERSION: u32 = 1;
/// Upper bound for one clip duration in seconds.
pub const MAX_MOTION_DURATION: f32 = 3_600.0;
/// Maximum tracks per clip.
pub const MAX_MOTION_TRACKS: usize = 256;
/// Maximum keys across every track in one clip.
pub const MAX_MOTION_KEYS: usize = 8192;
/// Maximum timed events per clip.
pub const MAX_MOTION_EVENTS: usize = 1024;
/// Maximum bytes for a clip, track, event or property name.
pub const MAX_MOTION_NAME_BYTES: usize = 128;
/// Maximum bytes for a track property identifier.
pub const MAX_MOTION_PROPERTY_BYTES: usize = 64;
/// Maximum bytes for an event payload.
pub const MAX_MOTION_PAYLOAD_BYTES: usize = 4096;

/// Entity properties a timeline track may drive. Values are local transforms
/// in meters and Euler degrees (YXZ), or simple RGBA channels in 0..=255.
pub const ENTITY_MOTION_PROPERTIES: &[&str] = &["position", "rotation", "scale", "color"];

/// UI properties a timeline track may drive. Scalar values are read from X.
pub const UI_MOTION_PROPERTIES: &[&str] = &["opacity", "offset_x", "offset_y", "visible"];

/// Serializable versioned .rafmotion document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionClipDocument {
    pub format_version: u32,
    pub clip: MotionClip,
}

impl MotionClipDocument {
    pub fn new(clip: MotionClip) -> Self {
        Self {
            format_version: MOTION_DOCUMENT_VERSION,
            clip,
        }
    }

    /// Validate the document version and the contained clip.
    pub fn validate(&self) -> Result<(), String> {
        if self.format_version != MOTION_DOCUMENT_VERSION {
            return Err(format!(
                "Unsupported motion document version {}; this build reads version {MOTION_DOCUMENT_VERSION}.",
                self.format_version
            ));
        }
        self.clip.validate()
    }
}

/// One timeline clip with tracks and timed events.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionClip {
    pub name: String,
    /// Length in seconds. Must be finite and in (0, 3600].
    pub duration: f32,
    #[serde(default)]
    pub looping: bool,
    #[serde(default)]
    pub tracks: Vec<MotionTrack>,
    #[serde(default)]
    pub events: Vec<MotionEvent>,
}

impl MotionClip {
    /// Count keys across all tracks.
    pub fn key_count(&self) -> usize {
        self.tracks.iter().map(|track| track.keys.len()).sum()
    }

    /// Validate names, duration, budgets, tracks and events.
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() || self.name.len() > MAX_MOTION_NAME_BYTES {
            return Err(format!(
                "Motion clip name must be 1..={MAX_MOTION_NAME_BYTES} bytes."
            ));
        }
        if !self.duration.is_finite() || self.duration <= 0.0 || self.duration > MAX_MOTION_DURATION
        {
            return Err(format!(
                "Motion clip duration must be finite and in (0, {MAX_MOTION_DURATION}]."
            ));
        }
        if self.tracks.len() > MAX_MOTION_TRACKS {
            return Err(format!(
                "Motion clip exceeds the {MAX_MOTION_TRACKS} track limit."
            ));
        }
        let mut keys = 0usize;
        for track in &self.tracks {
            track.validate(self.duration)?;
            keys = keys.saturating_add(track.keys.len());
            if keys > MAX_MOTION_KEYS {
                return Err(format!(
                    "Motion clip exceeds the {MAX_MOTION_KEYS} key limit."
                ));
            }
        }
        if self.events.len() > MAX_MOTION_EVENTS {
            return Err(format!(
                "Motion clip exceeds the {MAX_MOTION_EVENTS} event limit."
            ));
        }
        for event in &self.events {
            if !event.time.is_finite() || event.time < 0.0 || event.time > self.duration {
                return Err(
                    "Motion event time must be finite and inside the clip duration.".to_string(),
                );
            }
            if event.name.trim().is_empty() || event.name.len() > MAX_MOTION_NAME_BYTES {
                return Err(format!(
                    "Motion event name must be 1..={MAX_MOTION_NAME_BYTES} bytes."
                ));
            }
            if event.payload.len() > MAX_MOTION_PAYLOAD_BYTES {
                return Err(format!(
                    "Motion event payload exceeds {MAX_MOTION_PAYLOAD_BYTES} bytes."
                ));
            }
        }
        Ok(())
    }
}

/// Timeline or tween destination.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MotionTarget {
    Entity { uuid: Uuid },
    Ui { instance: String, node: String },
}

impl MotionTarget {
    /// True when the property is one of the documented properties for this target.
    pub fn supports_property(&self, property: &str) -> bool {
        match self {
            Self::Entity { .. } => ENTITY_MOTION_PROPERTIES.contains(&property),
            Self::Ui { .. } => UI_MOTION_PROPERTIES.contains(&property),
        }
    }
}

/// One property track with keys and an easing curve shared by its intervals.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionTrack {
    pub target: MotionTarget,
    pub property: String,
    pub keys: Vec<MotionKey>,
    pub easing: MotionEasing,
}

impl MotionTrack {
    /// Validate property, easing and keys against the clip duration.
    pub fn validate(&self, duration: f32) -> Result<(), String> {
        if !duration.is_finite() || duration <= 0.0 {
            return Err("Motion track duration must be finite and positive.".to_string());
        }
        if self.property.trim().is_empty() || self.property.len() > MAX_MOTION_PROPERTY_BYTES {
            return Err(format!(
                "Motion track property must be 1..={MAX_MOTION_PROPERTY_BYTES} bytes."
            ));
        }
        if !self.target.supports_property(&self.property) {
            return Err(format!(
                "Motion property '{}' is not supported for this target.",
                self.property
            ));
        }
        self.easing.validate()?;
        if self.keys.is_empty() {
            return Err("Motion track must contain at least one key.".to_string());
        }
        let mut previous: Option<f32> = None;
        for key in &self.keys {
            if !key.time.is_finite() || key.time < 0.0 || key.time > duration {
                return Err(format!(
                    "Motion key time {} is outside 0..={duration}.",
                    key.time
                ));
            }
            if previous.is_some_and(|prior| key.time <= prior) {
                return Err("Motion keys must be strictly sorted by time.".to_string());
            }
            if key.value.iter().any(|value| !value.is_finite()) {
                return Err("Motion key values must be finite.".to_string());
            }
            previous = Some(key.time);
        }
        Ok(())
    }
}

/// One keyframe with time in seconds and four-component value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MotionKey {
    pub time: f32,
    pub value: [f32; 4],
}

/// Timed clip event emitted when the playhead crosses its time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionEvent {
    pub time: f32,
    pub name: String,
    pub payload: String,
}

/// Easing applied between adjacent keys.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum MotionEasing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Step,
    CubicBezier {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
    Spring {
        stiffness: f32,
        damping: f32,
        mass: f32,
    },
}

impl MotionEasing {
    /// Validate curve parameters. Bezier X control points stay in 0..=1;
    /// spring stiffness, damping and mass must be finite and positive.
    pub fn validate(&self) -> Result<(), String> {
        match *self {
            Self::CubicBezier { x1, y1, x2, y2 } => {
                if ![x1, y1, x2, y2].iter().all(|value| value.is_finite())
                    || !(0.0..=1.0).contains(&x1)
                    || !(0.0..=1.0).contains(&x2)
                {
                    return Err(
                        "Cubic bezier easing requires finite values with x1 and x2 in 0..=1."
                            .to_string(),
                    );
                }
            }
            Self::Spring {
                stiffness,
                damping,
                mass,
            } => {
                if ![stiffness, damping, mass]
                    .iter()
                    .all(|value| value.is_finite() && *value > 0.0)
                {
                    return Err(
                        "Spring easing requires finite positive stiffness, damping and mass."
                            .to_string(),
                    );
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Sample this easing at normalized progress in 0..=1.
    pub fn sample(self, t01: f32) -> f32 {
        sample_easing(self, t01)
    }
}

/// Sample an easing curve at normalized progress in 0..=1.
///
/// The function is pure and tolerant of non-finite input. Every curve starts
/// at 0 and ends at 1; spring and bezier curves may overshoot in between.
pub fn sample_easing(easing: MotionEasing, t01: f32) -> f32 {
    let t = if t01.is_finite() {
        t01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    match easing {
        MotionEasing::Linear => t,
        MotionEasing::EaseIn => t * t * t,
        MotionEasing::EaseOut => {
            let inverse = 1.0 - t;
            1.0 - inverse * inverse * inverse
        }
        MotionEasing::EaseInOut => {
            if t < 0.5 {
                4.0 * t * t * t
            } else {
                let inverse = -2.0 * t + 2.0;
                1.0 - inverse * inverse * inverse * 0.5
            }
        }
        MotionEasing::Step => 0.0,
        MotionEasing::CubicBezier { x1, y1, x2, y2 } => cubic_bezier_sample(x1, y1, x2, y2, t),
        MotionEasing::Spring {
            stiffness,
            damping,
            mass,
        } => spring_sample(stiffness, damping, mass, t),
    }
}

/// Sample one track at a time in seconds. Times before the first key and after
/// the last key hold the nearest key value.
pub fn sample_track(track: &MotionTrack, time: f32) -> [f32; 4] {
    if track.keys.is_empty() {
        return [0.0; 4];
    }
    let time = if time.is_finite() {
        time
    } else {
        track.keys[0].time
    };
    let first = track.keys[0];
    let last = track.keys[track.keys.len() - 1];
    if time <= first.time {
        return first.value;
    }
    if time >= last.time {
        return last.value;
    }
    let right = track.keys.partition_point(|key| key.time <= time);
    let before = &track.keys[right - 1];
    let after = &track.keys[right];
    let span = after.time - before.time;
    let progress = if span > f32::EPSILON {
        ((time - before.time) / span).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let eased = sample_easing(track.easing, progress);
    let mut value = [0.0; 4];
    for (slot, (from, to)) in value
        .iter_mut()
        .zip(before.value.iter().zip(after.value.iter()))
    {
        *slot = *from + (*to - *from) * eased;
    }
    value
}

fn cubic_bezier_sample(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    if ![x1, y1, x2, y2].iter().all(|value| value.is_finite()) {
        return t;
    }
    let x1 = f64::from(x1.clamp(0.0, 1.0));
    let x2 = f64::from(x2.clamp(0.0, 1.0));
    let x = f64::from(t);
    let mut low = 0.0_f64;
    let mut high = 1.0_f64;
    for _ in 0..30 {
        let middle = (low + high) * 0.5;
        if bezier_axis(x1, x2, middle) < x {
            low = middle;
        } else {
            high = middle;
        }
    }
    let u = (low + high) * 0.5;
    let y = bezier_axis(f64::from(y1), f64::from(y2), u);
    if y.is_finite() {
        y as f32
    } else {
        t
    }
}

fn bezier_axis(p1: f64, p2: f64, u: f64) -> f64 {
    let inverse = 1.0 - u;
    3.0 * inverse * inverse * u * p1 + 3.0 * inverse * u * u * p2 + u * u * u
}

fn spring_sample(stiffness: f32, damping: f32, mass: f32, t: f32) -> f32 {
    if ![stiffness, damping, mass]
        .iter()
        .all(|value| value.is_finite() && *value > 0.0)
    {
        return t;
    }
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let k = f64::from(stiffness);
    let c = f64::from(damping);
    let m = f64::from(mass);
    let natural = (k / m).sqrt();
    let damping_ratio = c / (2.0 * (k * m).sqrt());
    let time = f64::from(t);
    let value = if damping_ratio < 1.0 {
        let damped = natural * (1.0 - damping_ratio * damping_ratio).sqrt();
        if damped <= f64::EPSILON {
            1.0 - (-natural * time).exp() * (1.0 + natural * time)
        } else {
            let decay = (-damping_ratio * natural * time).exp();
            let coefficient = damping_ratio * natural / damped;
            1.0 - decay * ((damped * time).cos() + coefficient * (damped * time).sin())
        }
    } else if (damping_ratio - 1.0).abs() <= 1.0e-6 {
        1.0 - (-natural * time).exp() * (1.0 + natural * time)
    } else {
        let root = (damping_ratio * damping_ratio - 1.0).sqrt();
        let first = -natural * (damping_ratio - root);
        let second = -natural * (damping_ratio + root);
        let denominator = second - first;
        if denominator.abs() <= f64::EPSILON {
            1.0 - (-natural * time).exp() * (1.0 + natural * time)
        } else {
            1.0 - (second * (first * time).exp() - first * (second * time).exp()) / denominator
        }
    };
    if value.is_finite() {
        value.clamp(-8.0, 8.0) as f32
    } else {
        1.0
    }
}
