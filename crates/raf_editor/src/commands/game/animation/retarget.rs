//! Explicit rest-pose mapping for transform clips between scene hierarchies.

use raf_core::scene::animation::{degrees, resolve_path, to_quat, AnimationChannel, AnimationRig};
use raf_core::scene::{SceneGraph, SceneNodeId};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Binding {
    source: Vec<String>,
    target: Vec<String>,
    translation_ratio: Option<f32>,
}

pub(super) fn retarget(
    scene: &SceneGraph,
    source: SceneNodeId,
    destination: SceneNodeId,
    rig: &AnimationRig,
    mappings: &[Binding],
) -> Result<AnimationRig, String> {
    if mappings.is_empty() || mappings.len() > 512 {
        return Err("Retarget bindings are outside the allowed count".into());
    }
    let mut lookup = HashMap::new();
    let mut targets = HashSet::new();
    for mapping in mappings {
        let original = resolve_path(scene, source, &mapping.source)?;
        let mapped = resolve_path(scene, destination, &mapping.target)?;
        if lookup
            .insert(&mapping.source, (mapping, original, mapped))
            .is_some()
            || !targets.insert(mapped)
        {
            return Err("Retarget bindings must be one-to-one".into());
        }
    }
    rig.validate()?;
    let mut result = rig.clone();
    result.impact = None;
    for contact in &mut result.contacts {
        let mut joints = vec![(source, destination); contact.chain.len()];
        for (path, pair) in contact.chain.iter_mut().zip(&mut joints) {
            let (binding, original, mapped) = *lookup
                .get(path)
                .ok_or_else(|| format!("Missing retarget binding for IK joint {path:?}"))?;
            path.clone_from(&binding.target);
            *pair = (original, mapped);
        }
        if joints
            .windows(2)
            .any(|pair| scene.get(pair[1].1).and_then(|node| node.parent) != Some(pair[0].1))
        {
            return Err("Retargeted IK joints must form a direct chain".into());
        }
        // Carry the bend hint relative to the shoulder/hip in rig space.
        let local = |owner, joint| scene.world_matrix(owner).inverse() * scene.world_matrix(joint);
        let from = local(source, joints[0].0);
        let to = local(destination, joints[0].1);
        contact.pole = to.transform_point3(from.inverse().transform_point3(contact.pole));
    }
    result.physics_follow.clear();
    if let Some(search) = &mut result.motion_match {
        search.pose_path = lookup
            .get(&search.pose_path)
            .ok_or("Missing retarget path for the motion feature")?
            .0
            .target
            .clone();
    }
    for track in result.layers.iter_mut().flat_map(|layer| &mut layer.tracks) {
        let (binding, original, mapped) = *lookup
            .get(&track.path)
            .ok_or_else(|| format!("Missing retarget binding for {:?}", track.path))?;
        let from = scene.get(original).ok_or("Source joint was removed")?;
        let to = scene.get(mapped).ok_or("Target joint was removed")?;
        let length = from.position.length();
        let ratio = binding.translation_ratio.unwrap_or_else(|| {
            if !binding.source.is_empty() && length > 1e-4 {
                to.position.length() / length
            } else {
                1.0
            }
        });
        if !(0.0..=100.0).contains(&ratio) {
            return Err("Invalid retarget translation ratio".into());
        }
        if track.channel == AnimationChannel::Scale && from.scale.abs().min_element() <= 1e-6 {
            return Err("Retarget source has singular scale".into());
        }
        for key in &mut track.keys {
            key.value = match track.channel {
                AnimationChannel::Position => to.position + (key.value - from.position) * ratio,
                AnimationChannel::Rotation => degrees(
                    to_quat(to.rotation) * to_quat(from.rotation).inverse() * to_quat(key.value),
                ),
                AnimationChannel::Scale => to.scale * key.value / from.scale,
                AnimationChannel::MorphWeight(_) => key.value,
            };
        }
        if let AnimationChannel::MorphWeight(slot) = track.channel {
            let name = from
                .skin
                .as_ref()
                .and_then(|skin| skin.morphs.get(usize::from(slot)))
                .map(|morph| &morph.name)
                .ok_or("Source morph target was removed")?;
            let slot = to
                .skin
                .as_ref()
                .and_then(|skin| skin.morphs.iter().position(|morph| &morph.name == name))
                .ok_or_else(|| format!("Target has no morph named {name:?}"))?;
            track.channel = AnimationChannel::MorphWeight(
                u16::try_from(slot).map_err(|_| "Target morph index is too large")?,
            );
        }
        track.path.clone_from(&binding.target);
    }
    for path in result.layers.iter_mut().flat_map(|layer| &mut layer.mask) {
        *path = lookup
            .get(path)
            .ok_or("Missing retarget binding for a layer mask")?
            .0
            .target
            .clone();
    }
    for trigger in result
        .layers
        .iter_mut()
        .filter_map(|layer| layer.impact_pose.as_mut())
    {
        trigger.body_path = lookup
            .get(&trigger.body_path)
            .ok_or("Missing retarget binding for the impact body")?
            .0
            .target
            .clone();
    }
    result.validate()?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    #[test]
    fn animation_retarget_scales_motion_relative_to_the_two_rest_poses() {
        let mut scene = SceneGraph::new();
        let source = scene.add_root("Source");
        let foot = scene.add_child(source, "Foot");
        scene.get_mut(foot).unwrap().position = Vec3::Y;
        let destination = scene.add_root("Destination");
        let target = scene.add_child(destination, "Shoe");
        scene.get_mut(target).unwrap().position = 2.0 * Vec3::Y;
        let rig = serde_json::from_value(serde_json::json!({"layers":[{"name":"Walk","duration":1.0,"tracks":[{
            "path":["Foot"],"channel":"position","keys":[{"time":0.0,"value":[0,1,0]},{"time":1.0,"value":[0,2,0]}]
        }]}]})).unwrap();
        let mappings = vec![Binding {
            source: vec!["Foot".into()],
            target: vec!["Shoe".into()],
            translation_ratio: None,
        }];
        let result = retarget(&scene, source, destination, &rig, &mappings).unwrap();
        assert_eq!(result.layers[0].tracks[0].path, ["Shoe"]);
        assert_eq!(result.layers[0].tracks[0].sample(0.5), 3.0 * Vec3::Y);
        let baked =
            crate::commands::game::animation::bake_rig(&scene, destination, &result, 30).unwrap();
        assert_eq!(baked.layers[0].tracks[0].keys.len(), 31);
        assert_eq!(baked.layers[0].tracks[0].sample(0.5), 3.0 * Vec3::Y);
    }

    #[test]
    fn animation_retarget_preserves_ik_and_bake_keeps_the_solved_hand() {
        let mut scene = SceneGraph::new();
        let source = scene.add_root("Source");
        let destination = scene.add_root("Destination");
        let mut mappings = Vec::new();
        let mut paths = [Vec::new(), Vec::new()];
        let mut old = source;
        let mut new = destination;
        for (a, b) in [("A", "Arm"), ("B", "Elbow"), ("C", "Hand")] {
            old = scene.add_child(old, a);
            new = scene.add_child(new, b);
            if a != "A" {
                scene.get_mut(old).unwrap().position = Vec3::X;
                scene.get_mut(new).unwrap().position = Vec3::X;
            }
            paths[0].push(a.to_owned());
            paths[1].push(b.to_owned());
            mappings.push(Binding {
                source: paths[0].clone(),
                target: paths[1].clone(),
                translation_ratio: None,
            });
        }
        let goal = scene.add_root("Handle");
        scene.get_mut(goal).unwrap().position = Vec3::new(1., 1., 0.);
        let rig = serde_json::from_value(serde_json::json!({
            "layers":[{"name":"Reach","duration":1,"tracks":[{"path":["A"],"channel":"position","keys":[{"time":0,"value":[0,0,0]}]}]}],
            "contacts":[{"chain":[["A"],["A","B"],["A","B","C"]],
                "goal":{"target":{"entity":scene.get(goal).unwrap().uuid,"offset":[0,0,0]}},
                "pole":[0,0,1],"radius":0.02}]
        })).unwrap();
        assert!(retarget(&scene, source, destination, &rig, &mappings[..2]).is_err());
        let mapped = retarget(&scene, source, destination, &rig, &mappings).unwrap();
        assert_eq!(mapped.contacts[0].chain[2], paths[1]);
        let baked = super::super::bake_rig(&scene, destination, &mapped, 12).unwrap();
        assert!(baked.contacts.is_empty());
        assert_eq!(baked.layers[0].tracks.len(), 3);
        let (mut snapshot, mut playback) =
            super::super::prepare_preview(&scene, destination, &baked).unwrap();
        super::super::sample_preview(&mut snapshot, &mut playback, destination, 0.5).unwrap();
        assert!(snapshot
            .world_matrix(new)
            .w_axis
            .truncate()
            .abs_diff_eq(Vec3::new(1., 1., 0.), 0.001));
        assert_eq!(scene.world_matrix(new).w_axis.x, 2.);
    }
}
