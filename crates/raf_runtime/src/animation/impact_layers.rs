use raf_core::scene::animation::{resolve_path, AnimationLayer, ImpactPose};
use raf_core::scene::{ColliderType, SceneGraph, SceneNodeId};
use uuid::Uuid;

pub(super) struct ImpactLayer {
    pub(super) body: Uuid,
    impulse: [f32; 2],
    active: Option<(f32, f32)>,
}

impl ImpactLayer {
    pub(super) fn bind(
        scene: &SceneGraph,
        owner: SceneNodeId,
        trigger: &ImpactPose,
    ) -> Result<Self, String> {
        let id = resolve_path(scene, owner, &trigger.body_path)?;
        let node = scene
            .get(id)
            .filter(|node| node.collider.collider_type != ColliderType::None)
            .ok_or("An impact pose needs a body with a collider")?;
        Ok(Self {
            body: node.uuid,
            impulse: [trigger.minimum_impulse, trigger.full_impulse],
            active: None,
        })
    }

    pub(super) fn step(&mut self, layer: &AnimationLayer, impulse: f32, dt: f32) {
        self.active = self
            .active
            .map(|(elapsed, strength)| (elapsed + dt, strength))
            .filter(|(elapsed, _)| *elapsed < layer.duration);
        let [minimum, full] = self.impulse;
        if impulse <= minimum {
            return;
        }
        let strength = ((impulse - minimum) / (full - minimum)).min(1.0);
        if self.active.is_none_or(|(_, previous)| strength > previous) {
            self.active = Some((0.0, strength));
        }
    }

    pub(super) fn sample(&self, layer: &AnimationLayer) -> Option<(f32, f32)> {
        let (elapsed, strength) = self.active?;
        layer
            .sample_at(f64::from(elapsed))
            .map(|(time, weight)| (time, weight * strength))
    }
}
