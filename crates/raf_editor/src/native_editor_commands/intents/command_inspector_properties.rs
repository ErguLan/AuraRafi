use super::*;

pub(super) fn handle_command(
    command: &String,
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    _project: Option<&Project>,
    _console_outputs: &mut Vec<CommandOutput>,
) -> bool {
    if let Some(raw) = command.strip_prefix("inspector.primitive:") {
        if let Some((raw_id, raw_primitive)) = raw.split_once(':') {
            if let (Ok(id), Some(primitive)) =
                (raw_id.parse::<usize>(), parse_primitive_slug(raw_primitive))
            {
                let id = SceneNodeId(id);
                runtime.mutate_scene(scene, |scene| {
                    if let Some(node) = scene.get_mut(id) {
                        node.primitive = primitive;
                        node.source_asset = Some(format!(
                            "builtin://primitive/{}",
                            raw_primitive.to_ascii_lowercase()
                        ));
                    }
                });
            }
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("inspector.physics.joint.add:") {
        let mut parts = raw.split(':');
        let owner = parts
            .next()
            .and_then(|value| value.parse::<usize>().ok())
            .map(SceneNodeId);
        let target = parts
            .next()
            .and_then(|value| value.parse::<usize>().ok())
            .map(SceneNodeId);
        let kind = parts
            .next()
            .and_then(raf_script::joint_api::joint_kind_from_slug);
        if let (Some(owner), Some(target), Some(kind)) = (owner, target, kind) {
            if owner != target && scene.is_valid_node(owner) && scene.is_valid_node(target) {
                let owner_matrix = scene.world_matrix(owner);
                let target_matrix = scene.world_matrix(target);
                if target_matrix.determinant().is_finite()
                    && target_matrix.determinant().abs() > 1e-8
                {
                    let inverse = target_matrix.inverse();
                    let target_anchor =
                        inverse.transform_point3(owner_matrix.transform_point3(glam::Vec3::ZERO));
                    let target_axis = inverse
                        .transform_vector3(owner_matrix.transform_vector3(glam::Vec3::X))
                        .normalize_or_zero();
                    let target_uuid = scene.get(target).unwrap().uuid;
                    let target_unique = scene
                        .iter()
                        .filter(|(id, node)| scene.is_valid_node(*id) && node.uuid == target_uuid)
                        .count()
                        == 1;
                    let mut joint = raf_core::scene::joint::PhysicsJoint::new(
                        target_uuid,
                        kind,
                        glam::Vec3::ZERO,
                        target_anchor,
                    );
                    joint.target_axis = target_axis;
                    if target_unique
                        && joint.is_valid()
                        && scene.get(owner).is_some_and(|node| {
                            node.physics_joints.len() < raf_core::scene::joint::MAX_JOINTS_PER_BODY
                                && node.uuid != target_uuid
                        })
                    {
                        runtime.mutate_scene(scene, |scene| {
                            if let Some(node) = scene.get_mut(owner) {
                                node.physics_joints.push(joint);
                            }
                        });
                    }
                }
            }
        }
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("inspector.physics.vehicle.attach:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            let id = SceneNodeId(id);
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(id) {
                    node.vehicle = Some(raf_core::scene::joint::VehicleConfig::default());
                }
            });
        }
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("inspector.physics.vehicle.remove:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            let id = SceneNodeId(id);
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(id) {
                    node.vehicle = None;
                }
            });
        }
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("inspector.terrain.attach:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            let id = SceneNodeId(id);
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(id) {
                    if node.terrain.is_none() {
                        node.terrain = Some(raf_core::terrain::TerrainComponent::default());
                    }
                }
            });
        }
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("inspector.terrain.remove:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            let id = SceneNodeId(id);
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(id) {
                    node.terrain = None;
                }
            });
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("inspector.grid.remove:") {
        let Ok(id) = raw.parse::<usize>() else {
            return true;
        };
        runtime.mutate_scene(scene, |scene| {
            if let Some(node) = scene.get_mut(SceneNodeId(id)) {
                raf_core::scene::instance_grid::InstanceGrid::clear(node);
            }
        });
        return true;
    }
    if let Some(raw) = command.strip_prefix("inspector.material.look:") {
        let Some((look, id)) = raw.split_once(':') else {
            return true;
        };
        let Ok(id) = id.parse::<usize>() else {
            return true;
        };
        runtime.mutate_scene(scene, |scene| {
            let Some(material) = scene
                .get_mut(SceneNodeId(id))
                .and_then(|n| n.material.as_mut())
                .filter(|m| m.path.is_none())
            else {
                return;
            };
            material.asset.apply_surface_look(look);
        });
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("inspector.material.attach:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            let id = SceneNodeId(id);
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(id) {
                    node.material = Some(raf_core::scene::MaterialRef::default());
                }
            });
        }
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("inspector.material.remove:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            let id = SceneNodeId(id);
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(id) {
                    node.material = None;
                }
            });
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("inspector.pivot:") {
        let Some((raw_pivot, raw_id)) = raw.split_once(':') else {
            return true;
        };
        if let (Some(pivot), Ok(id)) = (
            raf_core::scene::PivotMode::from_slug(raw_pivot),
            raw_id.parse::<usize>(),
        ) {
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(SceneNodeId(id)) {
                    node.pivot = pivot;
                }
            });
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("inspector.collider:") {
        if let Some((raw_id, raw_kind)) = raw.split_once(':') {
            if let (Ok(id), Some(collider_type)) =
                (raw_id.parse::<usize>(), parse_collider_type(raw_kind))
            {
                runtime.mutate_scene(scene, |scene| {
                    if let Some(node) = scene.get_mut(SceneNodeId(id)) {
                        node.collider.collider_type = collider_type;
                    }
                });
            }
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("inspector.body-type:") {
        if let Some((raw_id, raw_kind)) = raw.split_once(':') {
            if let (Ok(id), Some(body_type)) = (raw_id.parse::<usize>(), parse_body_type(raw_kind))
            {
                runtime.mutate_scene(scene, |scene| {
                    if let Some(node) = scene.get_mut(SceneNodeId(id)) {
                        if body_type == raf_core::scene::RigidBodyType::Static
                            && node.rigid_body.body_type != body_type
                        {
                            node.rigid_body.velocity = glam::Vec3::ZERO;
                            node.rigid_body.angular_velocity = glam::Vec3::ZERO;
                        }
                        node.rigid_body.body_type = body_type;
                    }
                });
            }
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("inspector.base-color-texture:") {
        if let Some((raw_id, raw_path)) = raw.split_once(':') {
            if let Ok(id) = raw_id.parse::<usize>() {
                if let Some(path) = validate_project_texture_path(raw_path) {
                    let id = SceneNodeId(id);
                    runtime.mutate_scene(scene, |scene| {
                        if let Some(node) = scene.get_mut(id) {
                            node.base_color_texture = path;
                        }
                    });
                }
            }
        }
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("inspector.visibility:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            let id = SceneNodeId(id);
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(id) {
                    node.visible = !node.visible;
                }
            });
        }
        return true;
    }
    false
}
