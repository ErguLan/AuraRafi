//! Stretch an existing capsule from its parent pivot to a named rig joint.
//! Mesh buffers and material stay resident. Resolve roles once when binding the rig.
use super::*;
pub(super) struct Link {
    mesh: (Id, Uuid),
    end: (Id, Uuid),
    parent: Id,
    overlap: f32,
    centered: bool,
}
pub(super) fn collect(s: &SceneGraph, g: &Gameplay) -> Vec<Link> {
    let mut links = Vec::new();
    for (role, &(id, u, ..)) in &g.joints {
        let Some(n) = s.get(id) else { continue };
        let Some(parent) = n.parent else { continue };
        let legacy = match role.as_str() {
            "LeftHipSegment" => "LeftKnee",
            "RightHipSegment" => "RightKnee",
            "LeftKneeSegment" => "LeftFoot",
            "RightKneeSegment" => "RightFoot",
            "LeftShoulderSegment" => "LeftElbow",
            "RightShoulderSegment" => "RightElbow",
            "LeftElbowSegment" => "LeftHand",
            "RightElbowSegment" => "RightHand",
            "Torso" => "Neck",
            _ => "",
        };
        let target = text(n, "link_to", legacy);
        if target.is_empty() {
            continue;
        }
        let Some(&(end, uuid, ..)) = g.joints.get(target) else {
            continue;
        };
        if end == id {
            continue;
        }
        let overlap = if target.ends_with("Hand") {
            0.5
        } else if role == "Torso" {
            1.1
        } else {
            0.8
        };
        links.push(Link {
            mesh: (id, u),
            end: (end, uuid),
            parent,
            overlap,
            centered: match n.get_variable("link_center") {
                Some(V::Bool(v)) => *v,
                _ => role.ends_with("HipSegment") || role.ends_with("ShoulderSegment"),
            },
        });
    }
    links
}
impl Link {
    pub(super) fn fit(&self, s: &mut SceneGraph) {
        let Some(end) = s.get(self.end.0).filter(|n| n.uuid == self.end.1) else {
            return;
        };
        // Bring the inner tip onto the torso axis even when the pivot is offset.
        let origin = if self.centered {
            let Some(joint) = s.get(self.parent) else {
                return;
            };
            let pose = joint.local_matrix();
            if pose.determinant().abs() < 1e-10 {
                return;
            }
            pose.inverse().transform_point3(Vec3::Y * joint.position.y)
        } else {
            Vec3::ZERO
        };
        let tip = if end.parent == Some(self.parent) {
            end.position
        } else {
            let basis = s.world_matrix(self.parent);
            if basis.determinant().abs() < 1e-10 {
                return;
            }
            basis
                .inverse()
                .transform_point3(s.world_matrix(self.end.0).transform_point3(Vec3::ZERO))
        };
        let delta = tip - origin;
        let Some(axis) = delta.try_normalize() else {
            return;
        };
        let Some(n) = s
            .get_mut(self.mesh.0)
            .filter(|n| n.uuid == self.mesh.1 && n.parent == Some(self.parent))
        else {
            return;
        };
        let pad = value(n, "link_overlap", self.overlap).clamp(0., 2.)
            * n.scale.x.abs().max(n.scale.z.abs());
        n.position = origin + delta * 0.5;
        n.rotation =
            raf_core::scene::animation::degrees(Quat::from_rotation_arc(Vec3::NEG_Y, axis));
        n.scale.y = delta.length() * 0.5 + pad;
    }
}
