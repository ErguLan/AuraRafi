//! Fixed-step transform animation and read-only authoring evaluation.

use crate::physics::PhysicsImpact;
use glam::{Mat4, Quat, Vec3};
use raf_core::scene::animation::{
    degrees, resolve_path, to_quat, AnimationChannel, AnimationRig, ImpactReaction,
};
use raf_core::scene::mesh_asset::MAX_MORPH_WEIGHT;
use raf_core::scene::{ColliderType, SceneGraph, SceneNode, SceneNodeId, WorldTransformCache};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

mod actions;
mod contacts;
pub(crate) use contacts::apply_chain;
mod impact_layers;
mod motion_matching;
mod physics_follow;
#[cfg(test)]
mod tests;

const MAX_SCENE_TRACKS: usize = 32_768;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct TransformChannels {
    pub position: Vec3,
    pub rotation: Vec3,
    pub scale: Vec3,
}

impl From<&SceneNode> for TransformChannels {
    fn from(node: &SceneNode) -> Self {
        Self {
            position: node.position,
            rotation: node.rotation,
            scale: node.scale,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct AnimationPose {
    pub node: SceneNodeId,
    pub rig: SceneNodeId,
    pub transform: TransformChannels,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub morph_weights: Vec<f32>,
}

struct Target {
    node: SceneNodeId,
    owner: SceneNodeId,
    uuid: Uuid,
    rest: TransformChannels,
    pose: TransformChannels,
    position: bool,
    rotation: bool,
    scale: bool,
    morph_rest: Vec<f32>,
    morph_pose: Vec<f32>,
}

struct Reaction {
    target: usize,
    source: Uuid,
    settings: ImpactReaction,
    displacement: Vec3,
    magnitude: f32,
    remaining: f32,
}

struct Rig {
    owner: SceneNodeId,
    motion_layers: usize,
    motion_match: Option<motion_matching::MotionSearch>,
    action: actions::ActionPlayback,
    authored: AnimationRig,
    bindings: Vec<Vec<usize>>,
    reaction: Option<Reaction>,
    pose_weights: Vec<f32>,
    impact_layers: Vec<Option<impact_layers::ImpactLayer>>,
}

#[derive(Default)]
pub struct AnimationPlayback {
    rigs: Vec<Rig>,
    targets: Vec<Target>,
    bones: Vec<(SceneNodeId, Uuid)>,
    contacts: Vec<contacts::BoundContact>,
    followers: Vec<physics_follow::BoundFollower>,
    preview_physics: Option<crate::physics::PhysicsWorld>,
    preview_up: Vec3,
    preview_disable_physics: bool,
    impact_strengths: HashMap<Uuid, f32>,
    has_impact_layers: bool,
}

impl AnimationPlayback {
    pub fn prepare(scene: &SceneGraph) -> Result<Self, String> {
        let mut playback = Self::default();
        let mut owned = HashSet::new();
        let mut protected = HashSet::new();
        let mut track_count = 0;
        let mut followed_bodies = HashSet::new();
        let mut rigs = scene
            .iter()
            .filter(|(_, node)| !node.name.is_empty())
            .filter_map(|(id, node)| node.animation.as_ref().map(|rig| (id, node, rig)))
            .peekable();
        if rigs.peek().is_none() {
            return Ok(playback);
        }
        for (id, node) in scene.iter() {
            if node.rigid_body.enabled || node.collider.collider_type != ColliderType::None {
                let mut current = Some(id);
                while let Some(id) = current.filter(|id| protected.insert(*id)) {
                    current = scene.get(id).and_then(|node| node.parent);
                }
            }
        }
        for (owner, node, rig) in rigs {
            rig.validate()
                .map_err(|err| format!("{}: {err}", node.name))?;
            let mut authored = rig.clone();
            for layer in &mut authored.layers {
                let mask = &layer.mask;
                if !mask.is_empty() {
                    layer
                        .tracks
                        .retain(|track| mask.iter().any(|prefix| track.path.starts_with(prefix)));
                }
            }
            let mut local = HashMap::new();
            let mut bind = |path: &[String], channel: AnimationChannel| -> Result<usize, String> {
                let id = resolve_path(scene, owner, path)?;
                let target = scene.get(id).ok_or("Missing animation target")?;
                if protected.contains(&id) && !matches!(channel, AnimationChannel::MorphWeight(_)) {
                    return Err(format!(
                        "Animation target {:?} moves a physics body or collider",
                        target.name
                    ));
                }
                let index = if let Some(&index) = local.get(&id) {
                    index
                } else {
                    if !owned.insert(id) {
                        return Err(format!(
                            "Animation target {:?} belongs to multiple rigs",
                            target.name
                        ));
                    }
                    let index = playback.targets.len();
                    let rest = TransformChannels::from(target);
                    playback.targets.push(Target {
                        node: id,
                        owner,
                        uuid: target.uuid,
                        rest,
                        pose: rest,
                        position: false,
                        rotation: false,
                        scale: false,
                        morph_rest: Vec::new(),
                        morph_pose: Vec::new(),
                    });
                    local.insert(id, index);
                    index
                };
                let target = &mut playback.targets[index];
                match channel {
                    AnimationChannel::Position => target.position = true,
                    AnimationChannel::Rotation => target.rotation = true,
                    AnimationChannel::Scale => target.scale = true,
                    AnimationChannel::MorphWeight(slot) => {
                        let binding = scene
                            .get(id)
                            .and_then(|node| node.skin.as_ref())
                            .filter(|binding| binding.morphs.get(usize::from(slot)).is_some())
                            .ok_or_else(|| {
                                format!(
                                    "Morph target {slot} is missing on {:?}",
                                    scene.get(id).map(|node| &node.name)
                                )
                            })?;
                        if target.morph_rest.is_empty() {
                            if binding.morphs.iter().any(|target| {
                                !(-MAX_MORPH_WEIGHT..=MAX_MORPH_WEIGHT).contains(&target.weight)
                            }) {
                                return Err("Invalid initial morph weight".into());
                            }
                            target.morph_rest =
                                binding.morphs.iter().map(|target| target.weight).collect();
                        }
                    }
                }
                Ok(index)
            };
            let mut bindings = Vec::with_capacity(rig.layers.len());
            for layer in &authored.layers {
                track_count += layer.tracks.len();
                if track_count > MAX_SCENE_TRACKS {
                    return Err("Scene exceeds the animation track budget".into());
                }
                bindings.push(
                    layer
                        .tracks
                        .iter()
                        .map(|track| bind(&track.path, track.channel))
                        .collect::<Result<Vec<_>, _>>()?,
                );
            }
            let reaction = rig
                .impact
                .as_ref()
                .map(|settings| {
                    Ok::<_, String>(Reaction {
                        target: bind(&settings.path, AnimationChannel::Position)?,
                        source: node.uuid,
                        settings: settings.clone(),
                        displacement: Vec3::ZERO,
                        magnitude: 0.0,
                        remaining: 0.0,
                    })
                })
                .transpose()?;
            for contact in &rig.contacts {
                let bound = contacts::BoundContact::bind(scene, owner, contact, &protected)?;
                for path in &contact.chain[..contact.chain.len() - 1] {
                    bind(path, AnimationChannel::Rotation)?;
                }
                playback.contacts.push(bound);
            }
            for follower in &rig.physics_follow {
                if !followed_bodies.insert(follower.body) {
                    return Err("Multiple animation rigs try to drive one physics body".into());
                }
                bind(&follower.path, AnimationChannel::Position)?;
                bind(&follower.path, AnimationChannel::Rotation)?;
                playback
                    .followers
                    .push(physics_follow::BoundFollower::bind(scene, owner, follower)?);
            }
            let motion_layers = rig
                .layers
                .iter()
                .take_while(|layer| layer.motion_speed.is_some())
                .count();
            let motion_match = rig
                .motion_match
                .as_ref()
                .map(|profile| {
                    motion_matching::MotionSearch::prepare(&rig.layers[..motion_layers], profile)
                })
                .transpose()?;
            let impact_layers: Vec<_> = rig
                .layers
                .iter()
                .map(|layer| {
                    layer
                        .impact_pose
                        .as_ref()
                        .map(|trigger| impact_layers::ImpactLayer::bind(scene, owner, trigger))
                        .transpose()
                })
                .collect::<Result<_, _>>()?;
            playback.has_impact_layers |= impact_layers.iter().any(Option::is_some);
            playback.rigs.push(Rig {
                owner,
                motion_layers,
                motion_match,
                action: Default::default(),
                authored,
                bindings,
                reaction,
                pose_weights: vec![0.0; rig.layers.len()],
                impact_layers,
            });
        }
        let mut bones = HashSet::new();
        for target in &playback.targets {
            if !(target.position || target.rotation || target.scale) {
                continue;
            }
            let mut cursor = Some(target.node);
            while let Some(id) = cursor.filter(|id| bones.insert(*id)) {
                let Some(node) = scene.get(id) else { break };
                if id == target.owner {
                    break;
                }
                playback.bones.push((id, node.uuid));
                cursor = node.parent;
            }
        }
        // IK rotates only the first two joints, but the overlay also needs the last link.
        for contact in &playback.contacts {
            let tip = contact.tip();
            if bones.insert(tip.0) {
                playback.bones.push(tip);
            }
        }
        Ok(playback)
    }

    pub fn bone_nodes(&self) -> &[(SceneNodeId, Uuid)] {
        &self.bones
    }

    pub fn set_preview_gravity(&mut self, gravity: Option<Vec3>) {
        self.preview_disable_physics = gravity.is_none();
        self.preview_up = gravity
            .and_then(|g| (-g).try_normalize())
            .unwrap_or(Vec3::Y);
    }

    pub fn preview_contacts(&mut self, scene: &mut SceneGraph, owner: SceneNodeId) {
        if self.contacts.is_empty() {
            return;
        }
        let mut physics = (!self.preview_disable_physics).then(|| {
            self.preview_physics
                .get_or_insert_with(|| crate::physics::PhysicsWorld::for_animation_preview(scene))
        });
        for contact in &mut self.contacts {
            contact.preview(
                scene,
                physics.as_deref_mut(),
                owner,
                self.preview_up.try_normalize().unwrap_or(Vec3::Y),
            );
        }
    }

    pub(crate) fn solve_unconstrained_contacts(&mut self, scene: &mut SceneGraph) {
        for contact in &mut self.contacts {
            contact.solve(scene, None, Vec3::Y);
        }
    }

    pub(crate) fn solve_contacts(
        &mut self,
        scene: &mut SceneGraph,
        physics: &mut crate::physics::PhysicsWorld,
        gravity: Vec3,
    ) {
        if self.contacts.is_empty() {
            return;
        }
        let up = (-gravity).try_normalize().unwrap_or(Vec3::Y);
        for contact in &mut self.contacts {
            contact.solve(scene, Some(physics), up);
        }
    }

    /// True when at least one authored rig is present. The fixed tick samples
    /// rigs even without scripts, so frame pacing must treat them as active.
    pub fn is_active(&self) -> bool {
        !self.rigs.is_empty()
    }

    pub(crate) fn drive_bodies(&self, scene: &mut SceneGraph) {
        for follower in &self.followers {
            follower.drive(scene);
        }
    }

    pub(crate) fn blend_physics(&mut self, scene: &mut SceneGraph) {
        for follower in &mut self.followers {
            follower.sample_goal(scene);
        }
        for follower in &self.followers {
            follower.apply(scene);
        }
    }

    pub fn sample(
        &mut self,
        seconds: f64,
        speed: f32,
    ) -> Result<impl Iterator<Item = AnimationPose> + '_, String> {
        if !seconds.is_finite() || seconds < 0.0 || !speed.is_finite() || speed < 0.0 {
            return Err("Animation sample time and speed must be finite and nonnegative".into());
        }
        self.evaluate(seconds, |_| speed, true);
        Ok(self.targets.iter().map(|target| AnimationPose {
            node: target.node,
            rig: target.owner,
            transform: target.pose,
            morph_weights: target.morph_pose.clone(),
        }))
    }

    fn evaluate(&mut self, seconds: f64, speed: impl Fn(SceneNodeId) -> f32, preview: bool) {
        for target in &mut self.targets {
            target.pose = target.rest;
            target.morph_pose.clone_from(&target.morph_rest);
        }
        for rig in &self.rigs {
            if let Some(search) = &rig.motion_match {
                motion_matching::apply(rig, search, seconds, speed(rig.owner), &mut self.targets);
            } else if rig.motion_layers != 0 {
                sample_motion(rig, seconds, speed(rig.owner), &mut self.targets);
            }
            for (index, (layer, bindings)) in rig
                .authored
                .layers
                .iter()
                .zip(&rig.bindings)
                .enumerate()
                .skip(rig.motion_layers)
            {
                let layer_sample =
                    if let Some(impact) = rig.impact_layers[index].as_ref().filter(|_| !preview) {
                        impact.sample(layer)
                    } else if !preview && !layer.pose_inputs.is_empty() {
                        let weight = rig.pose_weights[index];
                        (weight > 0.0).then_some((layer.duration, weight))
                    } else if !preview && layer.action.is_some() {
                        rig.action.sample(index, layer)
                    } else {
                        layer.sample_at(seconds)
                    };
                let Some((time, weight)) = layer_sample else {
                    continue;
                };
                for (track, &idx) in layer.tracks.iter().zip(bindings) {
                    let target = &mut self.targets[idx];
                    let pose = &mut target.pose;
                    let value = track.sample(time);
                    match (track.channel, layer.additive) {
                        (AnimationChannel::Position, false) => {
                            pose.position = pose.position.lerp(value, weight)
                        }
                        (AnimationChannel::Position, true) => pose.position += value * weight,
                        (AnimationChannel::Rotation, false) => {
                            pose.rotation =
                                degrees(to_quat(pose.rotation).slerp(to_quat(value), weight))
                        }
                        (AnimationChannel::Rotation, true) => {
                            pose.rotation = degrees(
                                to_quat(pose.rotation)
                                    * Quat::IDENTITY.slerp(to_quat(value), weight),
                            )
                        }
                        (AnimationChannel::Scale, false) => {
                            pose.scale = pose.scale.lerp(value, weight)
                        }
                        (AnimationChannel::Scale, true) => {
                            pose.scale *= Vec3::ONE.lerp(value, weight)
                        }
                        (AnimationChannel::MorphWeight(slot), additive) => {
                            let current = &mut target.morph_pose[usize::from(slot)];
                            let goal = if additive {
                                *current + value.x * weight
                            } else {
                                *current + (value.x - *current) * weight
                            };
                            *current = goal.clamp(-MAX_MORPH_WEIGHT, MAX_MORPH_WEIGHT);
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn tick(
        &mut self,
        scene: &mut SceneGraph,
        time: f64,
        dt: f32,
        impacts: &[PhysicsImpact],
        gravity: Option<Vec3>,
    ) {
        if self.rigs.is_empty() {
            return;
        }
        let up = gravity
            .and_then(|g| (-g).try_normalize())
            .unwrap_or(Vec3::Y);
        if self.has_impact_layers {
            self.impact_strengths.clear();
            for impact in impacts
                .iter()
                .filter(|hit| hit.normal_impulse.is_finite() && hit.normal_impulse > 0.0)
            {
                for id in [impact.body, impact.other] {
                    let strength = self.impact_strengths.entry(id).or_default();
                    *strength = (*strength).max(impact.normal_impulse);
                }
            }
        }
        for rig in &mut self.rigs {
            let owner = scene.get(rig.owner);
            rig.action.step(owner, &rig.authored.layers, dt);
            for (layer, impact) in rig.authored.layers.iter().zip(&mut rig.impact_layers) {
                if let Some(impact) = impact {
                    impact.step(
                        layer,
                        self.impact_strengths
                            .get(&impact.body)
                            .copied()
                            .unwrap_or(0.0),
                        dt,
                    );
                }
            }
            for (layer, weight) in rig.authored.layers.iter().zip(&mut rig.pose_weights) {
                if layer.pose_inputs.is_empty() {
                    continue;
                }
                *weight = layer.pose_inputs.iter().fold(layer.weight, |weight, name| {
                    let value = match owner.and_then(|node| node.get_variable(name)) {
                        Some(raf_core::scene::VariableValue::Number(value))
                            if value.is_finite() =>
                        {
                            value.clamp(0.0, 1.0)
                        }
                        _ => 0.0,
                    };
                    weight * value
                });
            }
            let Some(search) = &mut rig.motion_match else {
                continue;
            };
            let desired = scene
                .get(rig.owner)
                .filter(|node| node.rigid_body.enabled && gravity.is_some())
                .map(|node| node.rigid_body.velocity)
                .filter(|value| value.is_finite())
                .unwrap_or(Vec3::ZERO);
            let (_, orientation, _) = scene
                .world_matrix(rig.owner)
                .to_scale_rotation_translation();
            let local = orientation.inverse() * (desired - up * desired.dot(up));
            search.step(
                &rig.authored.layers,
                if local.is_finite() { local } else { Vec3::ZERO },
                dt,
            );
        }
        self.evaluate(
            time,
            |id| {
                let velocity = scene
                    .get(id)
                    .filter(|_| gravity.is_some())
                    .filter(|node| {
                        node.rigid_body.enabled
                            && node.rigid_body.body_type != raf_core::scene::RigidBodyType::Static
                    })
                    .map(|node| node.rigid_body.velocity)
                    .filter(|v| v.is_finite())
                    .unwrap_or(Vec3::ZERO);
                (velocity - up * velocity.dot(up)).length()
            },
            false,
        );
        let mut world_transforms = None;
        for rig in &mut self.rigs {
            let Some(reaction) = &mut rig.reaction else {
                continue;
            };
            reaction.remaining = (reaction.remaining - dt).max(0.0);
            let strongest = impacts
                .iter()
                .filter_map(|hit| {
                    let sign = if hit.body == reaction.source {
                        1.0
                    } else if hit.other == reaction.source {
                        -1.0
                    } else {
                        return None;
                    };
                    Some((hit.normal * sign, hit.normal_impulse))
                })
                .filter(|(_, impulse)| impulse.is_finite() && *impulse > 0.0)
                .max_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((normal, impulse)) = strongest {
                let magnitude = (impulse * reaction.settings.meters_per_impulse)
                    .min(reaction.settings.max_offset);
                let active =
                    reaction.magnitude * (reaction.remaining / reaction.settings.duration).powi(2);
                let target = self.targets[reaction.target].node;
                if active < magnitude && scene.is_valid_node(target) {
                    let parent = scene.get(target).and_then(|node| node.parent);
                    let transform = parent
                        .and_then(|id| {
                            world_transforms
                                .get_or_insert_with(|| WorldTransformCache::build(scene))
                                .world_matrix(id)
                        })
                        .unwrap_or(Mat4::IDENTITY);
                    let displacement = transform.inverse().transform_vector3(normal * magnitude);
                    if displacement.is_finite() {
                        reaction.displacement = displacement;
                        reaction.magnitude = magnitude;
                        reaction.remaining = reaction.settings.duration;
                    }
                }
            }
            self.targets[reaction.target].pose.position +=
                reaction.displacement * (reaction.remaining / reaction.settings.duration).powi(2);
        }
        for target in &self.targets {
            let Some(current) = scene
                .get(target.node)
                .filter(|node| node.uuid == target.uuid && !node.name.is_empty())
            else {
                continue;
            };
            let can_transform =
                !current.rigid_body.enabled && current.collider.collider_type == ColliderType::None;
            let pose = target.pose;
            let position = if can_transform && target.position {
                pose.position
            } else {
                current.position
            };
            let rotation = if can_transform && target.rotation {
                pose.rotation
            } else {
                current.rotation
            };
            let scale = if can_transform && target.scale {
                pose.scale
            } else {
                current.scale
            };
            let transform_changed = position.is_finite()
                && rotation.is_finite()
                && scale.is_finite()
                && [position, rotation, scale]
                    != [current.position, current.rotation, current.scale];
            let morph_changed = !target.morph_pose.is_empty()
                && current.skin.as_ref().is_some_and(|skin| {
                    skin.morphs.len() == target.morph_pose.len()
                        && skin
                            .morphs
                            .iter()
                            .zip(&target.morph_pose)
                            .any(|(morph, &weight)| morph.weight != weight)
                });
            if transform_changed || morph_changed {
                if let Some(node) = scene.get_mut(target.node) {
                    if transform_changed {
                        [node.position, node.rotation, node.scale] = [position, rotation, scale];
                    }
                    if morph_changed {
                        apply_morph_weights(node, &target.morph_pose);
                    }
                }
            }
        }
    }
}

pub fn apply_morph_weights(node: &mut SceneNode, weights: &[f32]) {
    if let Some(skin) = node
        .skin
        .as_mut()
        .filter(|skin| skin.morphs.len() == weights.len())
    {
        for (morph, &weight) in skin.morphs.iter_mut().zip(weights) {
            morph.weight = weight;
        }
    }
}

fn blend_value(target: &mut Target, channel: AnimationChannel, start: Vec3, end: Vec3, mix: f32) {
    match channel {
        AnimationChannel::Position => target.pose.position = start.lerp(end, mix),
        AnimationChannel::Rotation => {
            target.pose.rotation = degrees(to_quat(start).slerp(to_quat(end), mix));
        }
        AnimationChannel::Scale => target.pose.scale = start.lerp(end, mix),
        AnimationChannel::MorphWeight(slot) => {
            target.morph_pose[usize::from(slot)] = start.lerp(end, mix).x;
        }
    }
}

fn sample_motion(rig: &Rig, seconds: f64, speed: f32, targets: &mut [Target]) {
    let layers = &rig.authored.layers[..rig.motion_layers];
    let split = layers.partition_point(|layer| layer.motion_speed.unwrap_or(0.0) <= speed);
    let lower = split.saturating_sub(1);
    let upper = split.min(layers.len() - 1);
    let a = &layers[lower];
    let b = &layers[upper];
    let t = if lower == upper {
        0.0
    } else {
        let min = a.motion_speed.unwrap_or(0.0);
        let max = b.motion_speed.unwrap_or(0.0);
        ((speed - min) / (max - min)).clamp(0.0, 1.0)
    };
    let time = seconds.rem_euclid(f64::from(a.duration)) as f32;
    for ((a, b), &index) in a.tracks.iter().zip(&b.tracks).zip(&rig.bindings[lower]) {
        let start = a.sample(time);
        let end = if t == 0.0 { start } else { b.sample(time) };
        blend_value(&mut targets[index], a.channel, start, end, t);
    }
}
