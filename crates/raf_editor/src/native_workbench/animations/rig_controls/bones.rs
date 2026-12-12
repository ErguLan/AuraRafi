use super::*;
use std::collections::HashSet;

const MAX_VISIBLE_BONES: usize = 96;

pub(super) fn parse_key_command(action: &str) -> Result<(uuid::Uuid, AnimationChannel), String> {
    let mut parts = action.split(':');
    let kind = parts.next().ok_or("Missing animation key kind")?;
    let node = parts.next().ok_or("Missing animation key target")?;
    let value = parts.next().ok_or("Missing animation key channel")?;
    let channel = match (kind, value) {
        ("bone", "position") => AnimationChannel::Position,
        ("bone", "rotation") => AnimationChannel::Rotation,
        ("bone", "scale") => AnimationChannel::Scale,
        ("morph", slot) => {
            AnimationChannel::MorphWeight(slot.parse().map_err(|_| "Invalid expression index")?)
        }
        _ => return Err("Invalid animation key channel".into()),
    };
    let id = uuid::Uuid::parse_str(node).map_err(|error| error.to_string())?;
    Ok((id, channel))
}

pub(super) fn append_rows(
    panel: &mut UiNode,
    scene: &SceneGraph,
    owner: SceneNodeId,
    layer: Option<&AnimationLayer>,
    palette: StudioUiPalette,
) {
    let joints = bound_joints(scene, owner);
    let mut added = 0;
    for (id, node) in scene.iter().filter(|(_, node)| !node.name.is_empty()) {
        if (!joints.is_empty() && !joints.contains(&id)) || node.skin.is_some() {
            continue;
        }
        let Some(path) = relative_path(scene, owner, id) else {
            continue;
        };
        if added == MAX_VISIBLE_BONES {
            panel.children.push(
                UiNode::new("animations.rig.more_bones", UiNodeKind::Label)
                    .with_text_key("animation.more_bones")
                    .with_layout(UiLayout::fit_content()),
            );
            break;
        }
        added += 1;
        let name = if path.is_empty() {
            node.name.clone()
        } else {
            path.join(" / ")
        };
        let enabled = layer.is_some_and(|layer| layer.includes(&path));
        let mut bone = row(&format!("animations.rig.bone.{}", node.uuid)).with_child(label(
            &format!("animations.rig.bone-name.{}", node.uuid),
            &name,
            palette,
        ));
        for (channel, label) in [
            ("position", "animation.position"),
            ("rotation", "animation.rotation"),
            ("scale", "animation.scale"),
        ] {
            bone = bone.with_child(button(
                &format!("rig.bone:{}:{channel}", node.uuid),
                label,
                enabled,
                palette,
            ));
        }
        if path.len() >= 2 {
            bone = bone.with_child(button(
                &format!("rig.ik-tip:{}", node.uuid),
                "animation.ik_new",
                true,
                palette,
            ));
        }
        panel.children.push(bone);
    }
}

pub(super) fn bound_joints(scene: &SceneGraph, owner: SceneNodeId) -> HashSet<SceneNodeId> {
    let mut joints = HashSet::new();
    for (id, node) in scene.iter() {
        let Some(skin) = node.skin.as_ref().filter(|skin| !skin.joints.is_empty()) else {
            continue;
        };
        if relative_path(scene, owner, id).is_none() {
            continue;
        }
        if let Some(root) = node.parent {
            joints.extend(
                skin.joints
                    .iter()
                    .filter_map(|path| resolve_path(scene, root, path).ok()),
            );
        }
    }
    joints
}
