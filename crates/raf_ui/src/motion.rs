//! Small time-based motion primitives shared by RafUI hosts.
//!
//! Motion is state, not a renderer concern. Hosts provide elapsed seconds and
//! decide whether reduced motion is active; the same tween then drives GPU and
//! CPU presentation consistently.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiEasing {
    Linear,
    EaseOut,
    EaseInOut,
}

impl UiEasing {
    pub fn sample(self, progress: f32) -> f32 {
        let progress = progress.clamp(0.0, 1.0);
        match self {
            Self::Linear => progress,
            Self::EaseOut => 1.0 - (1.0 - progress).powi(3),
            Self::EaseInOut => {
                if progress < 0.5 {
                    4.0 * progress.powi(3)
                } else {
                    1.0 - (-2.0 * progress + 2.0).powi(3) * 0.5
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct UiMotionSpec {
    pub duration_seconds: f32,
    pub easing: UiEasing,
}

impl UiMotionSpec {
    pub const fn tooltip() -> Self {
        Self {
            duration_seconds: 0.12,
            easing: UiEasing::EaseOut,
        }
    }

    pub const fn dock() -> Self {
        Self {
            duration_seconds: 0.22,
            easing: UiEasing::EaseOut,
        }
    }

    /// Structural layout transition used when dock tracks are created,
    /// removed, or rebalanced. Pointer-driven resizing remains immediate;
    /// this longer curve is reserved for committed layout changes.
    pub const fn layout() -> Self {
        Self {
            duration_seconds: 0.36,
            easing: UiEasing::EaseOut,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct UiTween {
    value: f32,
    start: f32,
    target: f32,
    elapsed_seconds: f32,
    spec: UiMotionSpec,
}

impl Default for UiTween {
    fn default() -> Self {
        Self::new(0.0, UiMotionSpec::tooltip())
    }
}

impl UiTween {
    pub const fn new(value: f32, spec: UiMotionSpec) -> Self {
        Self {
            value,
            start: value,
            target: value,
            elapsed_seconds: spec.duration_seconds,
            spec,
        }
    }

    pub fn value(&self) -> f32 {
        self.value
    }

    pub fn set_immediate(&mut self, value: f32) {
        self.value = value.clamp(0.0, 1.0);
        self.start = self.value;
        self.target = self.value;
        self.elapsed_seconds = self.spec.duration_seconds;
    }

    pub fn set_target(&mut self, target: f32) {
        let target = target.clamp(0.0, 1.0);
        if (target - self.target).abs() <= f32::EPSILON {
            return;
        }
        self.start = self.value;
        self.target = target;
        self.elapsed_seconds = 0.0;
    }

    pub fn advance(&mut self, delta_seconds: f32, reduced_motion: bool) -> f32 {
        if reduced_motion || self.spec.duration_seconds <= f32::EPSILON {
            self.set_immediate(self.target);
            return self.value;
        }
        self.elapsed_seconds =
            (self.elapsed_seconds + delta_seconds.max(0.0)).min(self.spec.duration_seconds);
        let progress = (self.elapsed_seconds / self.spec.duration_seconds).clamp(0.0, 1.0);
        let eased = self.spec.easing.sample(progress);
        self.value = self.start + (self.target - self.start) * eased;
        self.value
    }

    pub fn is_settled(&self) -> bool {
        (self.value - self.target).abs() <= f32::EPSILON
    }
}

/// Curve used by UI keyframe tweens and declarative state transitions.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum UiCurve {
    /// Cubic Bezier control points [x1, y1, x2, y2] with endpoints (0,0) and
    /// (1,1). X control points must stay in 0..=1.
    CubicBezier([f32; 4]),
    /// Damped spring response over normalized interval time.
    Spring {
        stiffness: f32,
        damping: f32,
        mass: f32,
    },
}

impl UiCurve {
    pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32) -> Self {
        Self::CubicBezier([x1, y1, x2, y2])
    }

    pub fn spring(stiffness: f32, damping: f32, mass: f32) -> Self {
        Self::Spring {
            stiffness,
            damping,
            mass,
        }
    }

    /// Validate finite curve parameters and positive spring constants.
    pub fn validate(&self) -> Result<(), String> {
        match *self {
            Self::CubicBezier(control) => {
                let [x1, y1, x2, y2] = control;
                if ![x1, y1, x2, y2].iter().all(|value| value.is_finite())
                    || !(0.0..=1.0).contains(&x1)
                    || !(0.0..=1.0).contains(&x2)
                {
                    return Err(
                        "UI cubic bezier requires finite values with x1 and x2 in 0..=1."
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
                        "UI spring requires finite positive stiffness, damping and mass."
                            .to_string(),
                    );
                }
            }
        }
        Ok(())
    }

    /// Sample this curve at normalized progress in 0..=1.
    ///
    /// The function is pure and returns 0 at 0 and 1 at 1. Spring curves can
    /// overshoot in between; callers clamp range-limited UI properties.
    pub fn sample(self, progress: f32) -> f32 {
        let progress = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if progress <= 0.0 {
            return 0.0;
        }
        if progress >= 1.0 {
            return 1.0;
        }
        match self {
            Self::CubicBezier([x1, y1, x2, y2]) => {
                if ![x1, y1, x2, y2].iter().all(|value| value.is_finite()) {
                    return progress;
                }
                ui_cubic_bezier_sample(x1, y1, x2, y2, progress)
            }
            Self::Spring {
                stiffness,
                damping,
                mass,
            } => ui_spring_sample(stiffness, damping, mass, progress),
        }
    }
}

/// One scalar UI keyframe. Its curve drives the segment to the next keyframe.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct UiKeyframe {
    pub time_seconds: f32,
    pub value: f32,
    pub curve: UiCurve,
}

impl UiKeyframe {
    pub fn new(time_seconds: f32, value: f32, curve: UiCurve) -> Self {
        Self {
            time_seconds,
            value,
            curve,
        }
    }
}

/// Pure scalar keyframe track with per-segment curves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiKeyframeTween {
    pub keyframes: Vec<UiKeyframe>,
}

impl Default for UiKeyframeTween {
    fn default() -> Self {
        Self {
            keyframes: Vec::new(),
        }
    }
}

impl UiKeyframeTween {
    /// Create a validated keyframe tween. Keyframes must be non-empty, finite
    /// and strictly increasing in time.
    pub fn new(keyframes: Vec<UiKeyframe>) -> Result<Self, String> {
        let tween = Self { keyframes };
        tween.validate()?;
        Ok(tween)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.keyframes.is_empty() {
            return Err("UI keyframe tween must contain at least one keyframe.".to_string());
        }
        let mut previous: Option<f32> = None;
        for keyframe in &self.keyframes {
            if !keyframe.time_seconds.is_finite() || keyframe.time_seconds < 0.0 {
                return Err("UI keyframe time must be finite and non-negative.".to_string());
            }
            if !keyframe.value.is_finite() {
                return Err("UI keyframe value must be finite.".to_string());
            }
            if previous.is_some_and(|prior| keyframe.time_seconds <= prior) {
                return Err("UI keyframes must be strictly sorted by time.".to_string());
            }
            keyframe.curve.validate()?;
            previous = Some(keyframe.time_seconds);
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.keyframes.is_empty()
    }

    pub fn duration_seconds(&self) -> f32 {
        self.keyframes
            .last()
            .map_or(0.0, |keyframe| keyframe.time_seconds)
    }

    /// Sample the keyframes at a time in seconds.
    pub fn sample(&self, time_seconds: f32) -> f32 {
        sample_keyframes(&self.keyframes, time_seconds)
    }
}

/// Pure keyframe sampler shared by UI hosts and keyframe tweens.
///
/// Keyframes are expected in strictly increasing time order. The curve stored
/// on a keyframe applies from that keyframe to the next one. Times before the
/// first key and after the last key hold the nearest key value.
pub fn sample_keyframes(keyframes: &[UiKeyframe], time_seconds: f32) -> f32 {
    if keyframes.is_empty() {
        return 0.0;
    }
    let first = keyframes[0];
    let last = keyframes[keyframes.len() - 1];
    let time = if time_seconds.is_finite() {
        time_seconds
    } else {
        first.time_seconds
    };
    if time <= first.time_seconds {
        return finite_or_zero(first.value);
    }
    if time >= last.time_seconds {
        return finite_or_zero(last.value);
    }
    let right = keyframes.partition_point(|keyframe| keyframe.time_seconds <= time);
    if right == 0 || right >= keyframes.len() {
        return finite_or_zero(if right == 0 { first.value } else { last.value });
    }
    let before = &keyframes[right - 1];
    let after = &keyframes[right];
    let span = after.time_seconds - before.time_seconds;
    let progress = if span > f32::EPSILON {
        ((time - before.time_seconds) / span).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let eased = before.curve.sample(progress);
    let value = before.value + (after.value - before.value) * eased;
    if value.is_finite() {
        value
    } else {
        finite_or_zero(before.value)
    }
}

fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

fn ui_cubic_bezier_sample(x1: f32, y1: f32, x2: f32, y2: f32, progress: f32) -> f32 {
    let x1 = f64::from(x1.clamp(0.0, 1.0));
    let x2 = f64::from(x2.clamp(0.0, 1.0));
    let x = f64::from(progress);
    let mut low = 0.0_f64;
    let mut high = 1.0_f64;
    for _ in 0..30 {
        let middle = (low + high) * 0.5;
        if ui_bezier_axis(x1, x2, middle) < x {
            low = middle;
        } else {
            high = middle;
        }
    }
    let u = (low + high) * 0.5;
    let y = ui_bezier_axis(f64::from(y1), f64::from(y2), u);
    if y.is_finite() {
        y as f32
    } else {
        progress
    }
}

fn ui_bezier_axis(p1: f64, p2: f64, u: f64) -> f64 {
    let inverse = 1.0 - u;
    3.0 * inverse * inverse * u * p1 + 3.0 * inverse * u * u * p2 + u * u * u
}

fn ui_spring_sample(stiffness: f32, damping: f32, mass: f32, progress: f32) -> f32 {
    if ![stiffness, damping, mass]
        .iter()
        .all(|value| value.is_finite() && *value > 0.0)
    {
        return progress;
    }
    if progress <= 0.0 {
        return 0.0;
    }
    if progress >= 1.0 {
        return 1.0;
    }
    let k = f64::from(stiffness);
    let c = f64::from(damping);
    let m = f64::from(mass);
    let natural = (k / m).sqrt();
    let damping_ratio = c / (2.0 * (k * m).sqrt());
    let time = f64::from(progress);
    let value = if damping_ratio < 1.0 {
        let damped = natural * (1.0 - damping_ratio * damping_ratio).sqrt();
        if damped <= f64::EPSILON {
            1.0 - (-natural * time).exp() * (1.0 + natural * time)
        } else {
            let decay = (-damping_ratio * natural * time).exp();
            let coefficient = damping_ratio * natural / damped;
            1.0 - decay
                * ((damped * time).cos() + coefficient * (damped * time).sin())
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
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tween_reaches_target_using_elapsed_time() {
        let mut tween = UiTween::new(0.0, UiMotionSpec::tooltip());
        tween.set_target(1.0);
        assert!(tween.advance(0.06, false) > 0.0);
        assert_eq!(tween.advance(0.10, false), 1.0);
        assert!(tween.is_settled());
    }

    #[test]
    fn reduced_motion_jumps_to_target() {
        let mut tween = UiTween::new(0.0, UiMotionSpec::tooltip());
        tween.set_target(1.0);
        assert_eq!(tween.advance(0.001, true), 1.0);
    }

    #[test]
    fn structural_layout_motion_uses_the_locked_long_transition() {
        let spec = UiMotionSpec::layout();
        assert_eq!(spec.duration_seconds, 0.36);
        assert_eq!(spec.easing, UiEasing::EaseOut);
    }
}

#[cfg(test)]
mod keyframe_tests {
    use super::*;

    fn linear() -> UiCurve {
        UiCurve::CubicBezier([1.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0])
    }

    #[test]
    fn curves_validate_and_sample_endpoints() {
        let curve = linear();
        curve.validate().unwrap();
        assert_eq!(curve.sample(0.0), 0.0);
        assert_eq!(curve.sample(1.0), 1.0);
        assert!((curve.sample(0.35) - 0.35).abs() < 1e-4);
        assert_eq!(curve.sample(f32::NAN), 0.0);
        assert!(UiCurve::cubic_bezier(1.5, 0.0, 0.2, 1.0)
            .validate()
            .is_err());
        assert!(UiCurve::spring(0.0, 4.0, 1.0).validate().is_err());
        assert!(UiCurve::spring(-10.0, 4.0, 1.0).validate().is_err());
    }

    #[test]
    fn spring_curve_settles_and_can_overshoot() {
        let spring = UiCurve::spring(400.0, 8.0, 1.0);
        spring.validate().unwrap();
        assert_eq!(spring.sample(0.0), 0.0);
        assert_eq!(spring.sample(1.0), 1.0);
        assert!(spring.sample(0.16) > 1.0);
        assert!(spring.sample(0.5).is_finite());
    }

    #[test]
    fn keyframe_tween_samples_segments_and_holds_edges() {
        let tween = UiKeyframeTween::new(vec![
            UiKeyframe::new(0.0, 0.0, linear()),
            UiKeyframe::new(1.0, 10.0, linear()),
            UiKeyframe::new(2.0, 20.0, linear()),
        ])
        .unwrap();
        assert_eq!(tween.sample(-1.0), 0.0);
        assert!((tween.sample(0.5) - 5.0).abs() < 1e-4);
        let middle = tween.sample(1.5);
        assert!((middle - 15.0).abs() < 1e-4);
        assert_eq!(tween.sample(3.0), 20.0);
        assert_eq!(tween.duration_seconds(), 2.0);
        assert_eq!(sample_keyframes(&[], 0.0), 0.0);
    }

    #[test]
    fn keyframe_tween_uses_outgoing_curve_and_rejects_bad_order() {
        let ease_in = UiCurve::cubic_bezier(1.0 / 3.0, 0.0, 2.0 / 3.0, 0.0);
        let tween = UiKeyframeTween::new(vec![
            UiKeyframe::new(0.0, 1.0, ease_in),
            UiKeyframe::new(1.0, 0.0, linear()),
        ])
        .unwrap();
        assert!((tween.sample(0.5) - 0.875).abs() < 1e-4);
        assert!(UiKeyframeTween::new(vec![
            UiKeyframe::new(1.0, 0.0, linear()),
            UiKeyframe::new(1.0, 2.0, linear()),
        ])
        .is_err());
        assert!(UiKeyframeTween::new(Vec::new()).is_err());
        assert!(UiKeyframeTween::new(vec![UiKeyframe::new(0.0, f32::NAN, linear())]).is_err());
    }

    #[test]
    fn step_free_keyframe_helper_is_pure() {
        let keyframes = vec![
            UiKeyframe::new(0.0, 2.0, linear()),
            UiKeyframe::new(4.0, 6.0, linear()),
        ];
        let value = sample_keyframes(&keyframes, 2.0);
        assert!((value - 4.0).abs() < 1e-4);
        assert_eq!(sample_keyframes(&keyframes, 2.0), value);
    }
}
