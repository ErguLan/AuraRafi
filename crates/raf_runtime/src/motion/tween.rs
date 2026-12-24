//! Entity tweens for `MotionCommand::Tween`.

use raf_core::motion::{sample_easing, MotionEasing, MotionTarget};
use raf_core::scene::SceneGraph;
use serde_json::{json, Value};
use uuid::Uuid;

use super::util::apply_entity_property;

pub(crate) struct EntityTween {
    pub(crate) target: Uuid,
    pub(crate) property: String,
    pub(crate) start: [f32; 4],
    pub(crate) to: [f32; 4],
    pub(crate) duration: f32,
    pub(crate) elapsed: f32,
    pub(crate) easing: MotionEasing,
}

impl EntityTween {
    pub(crate) fn new(
        target: Uuid,
        property: String,
        start: [f32; 4],
        to: [f32; 4],
        duration: f32,
        easing: MotionEasing,
    ) -> Self {
        Self {
            target,
            property,
            start,
            to,
            duration,
            elapsed: 0.0,
            easing,
        }
    }

    pub(crate) fn advance(&mut self, dt: f32, scene: &mut SceneGraph) {
        let dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
        self.elapsed = (self.elapsed + dt).min(self.duration);
        self.apply(scene);
    }

    pub(crate) fn apply(&self, scene: &mut SceneGraph) {
        let progress = if self.duration > f32::EPSILON {
            (self.elapsed / self.duration).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let eased = sample_easing(self.easing, progress);
        let mut value = [0.0; 4];
        for index in 0..4 {
            value[index] = self.start[index] + (self.to[index] - self.start[index]) * eased;
        }
        apply_entity_property(scene, self.target, &self.property, value);
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.elapsed >= self.duration
    }

    pub(crate) fn matches(&self, target: &MotionTarget) -> bool {
        matches!(target, MotionTarget::Entity { uuid } if *uuid == self.target)
    }

    pub(crate) fn snapshot(&self) -> Value {
        json!({
            "target": self.target.to_string(),
            "property": self.property,
            "time": self.elapsed,
            "duration": self.duration,
        })
    }
}