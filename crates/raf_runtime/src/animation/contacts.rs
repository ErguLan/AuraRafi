//! Analytic and FABRIK contact placement constrained by the physics spatial index.

use crate::physics::PhysicsWorld;
use glam::{Mat4, Quat, Vec3};
use raf_core::scene::animation::{
    degrees, resolve_path, ContactGoal, IkTarget, PoseContact, MAX_IK_SEGMENTS,
};
use raf_core::scene::{IkChain, SceneGraph, SceneNodeId};
use std::collections::HashSet;
use uuid::Uuid;

pub(super) struct BoundContact {
    owner: SceneNodeId,
    chain: Vec<(SceneNodeId, Uuid)>,
    target: Option<(SceneNodeId, Uuid)>,
    profile: PoseContact,
    previous: Option<Vec3>,
    solver: Option<IkChain>,
}

impl BoundContact {
    pub(super) fn tip(&self) -> (SceneNodeId, Uuid) {
        self.chain[self.chain.len() - 1]
    }

    pub(super) fn preview(
        &mut self,
        scene: &mut SceneGraph,
        physics: Option<&mut PhysicsWorld>,
        owner: SceneNodeId,
        up: Vec3,
    ) {
        if self.owner == owner {
            self.previous = None;
            self.solve(scene, physics, up);
        }
    }

    pub(super) fn bind(
        scene: &SceneGraph,
        owner: SceneNodeId,
        profile: &PoseContact,
        protected: &HashSet<SceneNodeId>,
    ) -> Result<Self, String> {
        let mut chain = vec![(owner, Uuid::nil()); profile.chain.len()];
        for (entry, path) in chain.iter_mut().zip(&profile.chain) {
            let id = resolve_path(scene, owner, path)?;
            let joint = scene.get(id).ok_or("Contact joint was removed")?;
            if protected.contains(&id) {
                return Err("An animation contact chain cannot drive a physics body".into());
            }
            *entry = (id, joint.uuid);
        }
        if chain
            .windows(2)
            .any(|pair| scene.get(pair[1].0).and_then(|node| node.parent) != Some(pair[0].0))
        {
            return Err("Animation contact requires a direct joint hierarchy".into());
        }
        let target = match profile.goal {
            ContactGoal::Target { entity, .. } => Some(
                scene
                    .iter()
                    .find(|(_, node)| !node.name.is_empty() && node.uuid == entity)
                    .map(|(id, _)| (id, entity))
                    .ok_or("Animation contact target was not found")?,
            ),
            ContactGoal::Ground { .. } => None,
        };
        Ok(Self {
            owner,
            chain,
            target,
            profile: profile.clone(),
            previous: None,
            solver: None,
        })
    }

    pub(super) fn solve(
        &mut self,
        scene: &mut SceneGraph,
        mut physics: Option<&mut PhysicsWorld>,
        up: Vec3,
    ) {
        let dynamic_early = dynamic_goal(scene, self.owner, self.chain[0].1);
        if (self.profile.weight == 0.0 && dynamic_early.is_none())
            || self.chain.iter().any(|&(id, uuid)| {
                !scene
                    .get(id)
                    .is_some_and(|node| node.uuid == uuid && !node.name.is_empty())
            })
        {
            return;
        }
        let tip = scene.world_matrix(self.tip().0).w_axis.truncate();
        let radius = self.profile.radius;
        let mut authored_target = || match self.profile.goal {
            ContactGoal::Ground {
                above,
                below,
                minimum_alignment,
            } => {
                let start = tip + up * above;
                let delta = -up * (above + below);
                physics
                    .as_deref_mut()?
                    .animation_cast(scene, self.owner, start, delta, radius)
                    .filter(|(_, normal)| normal.dot(up) >= minimum_alignment)
                    .map(|(time, _)| start + delta * (time - 0.0001).max(0.0))
            }
            ContactGoal::Target { offset, .. } => self.target.and_then(|(id, uuid)| {
                scene
                    .get(id)
                    .filter(|node| node.uuid == uuid && !node.name.is_empty())
                    .map(|_| scene.world_matrix(id).transform_point3(offset))
            }),
        };
        let (target, weight) = match dynamic_early {
            Some((position, weight)) => (Some(position), weight),
            None => (authored_target(), self.profile.weight),
        };
        if target.is_none() && physics.is_none() {
            self.previous = None;
            return;
        }
        let mut goal = tip.lerp(target.unwrap_or(tip), weight);
        let previous = self.previous.unwrap_or(tip);
        let delta = goal - previous;
        if let Some((time, _)) = physics
            .and_then(|world| world.animation_cast(scene, self.owner, previous, delta, radius))
        {
            goal = previous + delta * (time - 0.0001).max(0.0);
        }
        self.previous = Some(tip);
        if target.is_none() && goal.abs_diff_eq(tip, 1e-5) {
            return;
        }
        let pole = scene
            .world_matrix(self.owner)
            .transform_point3(self.profile.pole);
        if let Some(solved) = apply_chain(scene, &self.chain, &mut self.solver, goal, pole) {
            self.previous = Some(solved);
        }
    }
}

/// A deleted target or reused scene slot falls back to the authored contact.
fn dynamic_goal(scene: &SceneGraph, owner: SceneNodeId, root: Uuid) -> Option<(Vec3, f32)> {
    let entry = scene
        .get(owner)?
        .ik_overrides
        .iter()
        .find(|entry| entry.root == root)?;
    let position = match entry.target {
        IkTarget::Position(value) => value,
        IkTarget::Entity(id, uuid) => {
            if !scene.is_valid_node(id) || scene.get(id)?.uuid != uuid {
                return None;
            }
            scene.world_matrix(id).w_axis.truncate()
        }
    };
    (position.is_finite() && entry.weight.is_finite() && entry.weight > 0.0)
        .then_some((position, entry.weight.min(1.0)))
}

/// Convert solved segment directions back to local rotations without moving
/// the root or changing bone lengths. Commit only after every rotation validates.
pub(crate) fn apply_chain(
    scene: &mut SceneGraph,
    chain: &[(SceneNodeId, Uuid)],
    cache: &mut Option<IkChain>,
    goal: Vec3,
    pole: Vec3,
) -> Option<Vec3> {
    let mut originals = [Mat4::IDENTITY; MAX_IK_SEGMENTS + 1];
    for (pose, &(id, _)) in originals.iter_mut().zip(chain) {
        *pose = scene.world_matrix(id);
    }
    let mut points = [Vec3::ZERO; MAX_IK_SEGMENTS + 1];
    for (point, pose) in points.iter_mut().zip(&originals[..chain.len()]) {
        *point = pose.w_axis.truncate();
    }
    let points = &points[..chain.len()];
    let solver = match cache {
        Some(existing) => {
            existing.reset_pose(points).ok()?;
            existing
        }
        None => cache.insert(IkChain::new(points.to_vec()).ok()?),
    };
    if chain.len() == 3 {
        solver.solve_two_bone(goal, pole).ok()?;
    } else {
        solver.solve_fabrik_with_pole(goal, pole, 24, 0.0005).ok()?;
    }
    let mut parent = rigid_rotation(
        scene
            .get(chain[0].0)?
            .parent
            .map(|id| scene.world_matrix(id))
            .unwrap_or(Mat4::IDENTITY),
    )?;
    let mut correction = Quat::IDENTITY;
    let mut rotations = [Vec3::ZERO; MAX_IK_SEGMENTS];
    for (i, segment) in solver.joints().windows(2).enumerate() {
        let before = (originals[i + 1].w_axis - originals[i].w_axis)
            .truncate()
            .try_normalize()?;
        let after = (segment[1] - segment[0]).try_normalize()?;
        correction = (Quat::from_rotation_arc(correction * before, after) * correction).normalize();
        let world = correction * rigid_rotation(originals[i])?;
        rotations[i] = degrees(parent.inverse() * world);
        if !rotations[i].is_finite() {
            return None;
        }
        parent = world;
    }
    for (&(id, _), rotation) in chain[..chain.len() - 1].iter().zip(rotations) {
        scene.get_mut(id)?.rotation = rotation;
    }
    solver.joints().last().copied()
}

fn rigid_rotation(matrix: Mat4) -> Option<Quat> {
    let (scale, rotation, _) = matrix.to_scale_rotation_translation();
    (scale.min_element() > 0.0
        && scale.max_element() - scale.min_element() < scale.max_element() * 0.001
        && rotation.is_finite())
    .then_some(rotation)
}
