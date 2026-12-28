use super::*;

impl NativeGameViewportController {
    /// Applies one frame of gizmo drag to every group member using the
    /// renderer-resolved axis quantities, then runs organized constraints so
    /// the written transforms are already collision-free.
    pub(super) fn apply_group_axis_drag(
        &mut self,
        scene: &mut SceneGraph,
        view_proj: &glam::Mat4,
        pointer: [f32; 2],
        snap_to_ctrl: bool,
        size: [f32; 2],
    ) -> bool {
        let Some(outcome) = self
            .bridge
            .compute_axis_drag(view_proj, pointer, size[0], size[1])
        else {
            return false;
        };
        let Some(gesture) = self.gesture_start.clone() else {
            return false;
        };
        let mode = self.bridge.gizmo().mode;
        let axis = match self.bridge.active_drag_axis() {
            GizmoAxis::X => 0usize,
            GizmoAxis::Y => 1,
            _ => 2,
        };
        let multi = gesture.movers.len() > 1;
        let step = self.organized_step();
        let walls = if self.building_organized {
            let ids: Vec<SceneNodeId> = gesture.movers.iter().map(|m| m.id).collect();
            building_mode::wall_aabbs(scene, &ids)
        } else {
            Vec::new()
        };

        match mode {
            GizmoMode::Translate => {
                let mut delta = outcome.axis_delta;
                if self.building_organized {
                    delta = building_mode::snap_scalar(delta, step);
                    if let Some(start_union) = gesture.start_union {
                        delta = building_mode::clamp_translation(start_union, &walls, axis, delta);
                    }
                } else if snap_to_ctrl || self.snap_to_grid {
                    let step = if self.snap_to_grid {
                        self.grid_spacing
                    } else {
                        CTRL_TRANSLATE_SNAP
                    };
                    delta = building_mode::snap_scalar(delta, step);
                }
                let offset = axis_direction(axis) * delta;
                for mover in &gesture.movers {
                    let parent = scene
                        .get(mover.id)
                        .and_then(|n| n.parent)
                        .map(|id| scene.world_matrix(id))
                        .unwrap_or(Mat4::IDENTITY);
                    if let Some(node) = scene.get_mut(mover.id) {
                        node.position =
                            mover.start_pos + parent.inverse().transform_vector3(offset);
                    }
                }
            }
            GizmoMode::Rotate => {
                let mut theta = outcome.rotation_radians;
                if self.building_organized || snap_to_ctrl {
                    theta = building_mode::snap_scalar(theta, ROTATE_SNAP_STEP);
                }
                if self.building_organized {
                    if let Some(start_union) = gesture.start_union {
                        theta = building_mode::clamp_rotation(
                            start_union,
                            gesture.pivot,
                            axis,
                            theta,
                            &walls,
                        );
                    }
                }
                let rotation = rotation_quat(axis, theta);
                for mover in &gesture.movers {
                    let parent = scene
                        .get(mover.id)
                        .and_then(|n| n.parent)
                        .map(|id| scene.world_matrix(id))
                        .unwrap_or(Mat4::IDENTITY);
                    let start = Quat::from_euler(
                        glam::EulerRot::YXZ,
                        mover.start_rotation.y.to_radians(),
                        mover.start_rotation.x.to_radians(),
                        mover.start_rotation.z.to_radians(),
                    );
                    let desired = Mat4::from_translation(gesture.pivot)
                        * Mat4::from_quat(rotation)
                        * Mat4::from_translation(-gesture.pivot)
                        * parent
                        * Mat4::from_scale_rotation_translation(
                            mover.start_scale,
                            start,
                            mover.start_pos,
                        );
                    let (scale, orientation, position) =
                        (parent.inverse() * desired).to_scale_rotation_translation();
                    let (y, x, z) = orientation.to_euler(glam::EulerRot::YXZ);
                    if let Some(node) = scene.get_mut(mover.id) {
                        node.position = position;
                        node.rotation = Vec3::new(x.to_degrees(), y.to_degrees(), z.to_degrees());
                        node.scale = scale;
                    }
                }
            }
            GizmoMode::Scale => {
                let mut delta = outcome.axis_delta;
                if self.building_organized {
                    delta = building_mode::snap_scalar(delta, step);
                    if let Some(start_union) = gesture.start_union {
                        // Groups scale symmetrically around their centers;
                        // face compensation is a single-entity behavior.
                        let (allowed_min, allowed_max) = building_mode::clamp_growth(
                            start_union,
                            &walls,
                            axis,
                            -delta * 0.5,
                            delta * 0.5,
                        );
                        delta = (allowed_max - allowed_min) * delta.signum();
                    }
                } else if snap_to_ctrl {
                    delta = building_mode::snap_scalar(delta, CTRL_SCALE_SNAP);
                }
                let primary = match gesture.movers.first() {
                    Some(mover) => mover,
                    None => return false,
                };
                let start_axis = axis_of(primary.start_scale, axis).abs().max(0.01);
                let new_axis = (start_axis + delta).max(0.01);
                let uniform = self.uniform_scale_by_default;
                let factor = (new_axis / start_axis).max(0.05);
                for mover in &gesture.movers {
                    if let Some(node) = scene.get_mut(mover.id) {
                        if uniform {
                            node.scale = (mover.start_scale * factor).max(Vec3::splat(0.01));
                        } else {
                            let member_axis = axis_of(mover.start_scale, axis).abs().max(0.01);
                            let member_new = (member_axis + delta).max(0.01);
                            let mut next = mover.start_scale;
                            set_axis_of(&mut next, axis, member_new);
                            node.scale = next.max(Vec3::splat(0.01));
                        }
                    }
                }
                if uniform && multi {
                    for mover in &gesture.movers {
                        let parent = scene
                            .get(mover.id)
                            .and_then(|n| n.parent)
                            .map(|id| scene.world_matrix(id))
                            .unwrap_or(Mat4::IDENTITY);
                        let world = parent.transform_point3(mover.start_pos);
                        if let Some(node) = scene.get_mut(mover.id) {
                            node.position = parent
                                .inverse()
                                .transform_point3(gesture.pivot + (world - gesture.pivot) * factor);
                        }
                    }
                }
            }
        }
        true
    }

    /// Organized-style resolution for a single-entity gizmo drag: reads the
    /// desired parameter the bridge just wrote, snaps it to the calibrated
    /// step, clamps it against walls and rewrites the node flush with the
    /// blocking surface.
    pub(super) fn constrain_single_gizmo_drag(&mut self, scene: &mut SceneGraph) {
        if !self.building_organized {
            return;
        }
        let mode = self.bridge.gizmo().mode;
        let axis = self.bridge.active_drag_axis();
        self.constrain_axis_drag(scene, mode, axis);
    }

    pub(super) fn snap_single_gizmo_drag(&self, scene: &mut SceneGraph) {
        let Some(gesture) = self.gesture_start.as_ref() else {
            return;
        };
        let Some(mover) = gesture.movers.first() else {
            return;
        };
        let axis = match self.bridge.active_drag_axis() {
            GizmoAxis::X => 0usize,
            GizmoAxis::Y => 1usize,
            GizmoAxis::Z => 2usize,
            GizmoAxis::None => return,
        };
        let parent = scene
            .get(mover.id)
            .and_then(|node| node.parent)
            .map(|id| scene.world_matrix(id))
            .unwrap_or(Mat4::IDENTITY);
        let Some(node) = scene.get_mut(mover.id) else {
            return;
        };
        match self.bridge.gizmo().mode {
            GizmoMode::Translate => {
                let raw = axis_of(
                    parent.transform_vector3(node.position - mover.start_pos),
                    axis,
                );
                let snapped = building_mode::snap_scalar(raw, self.grid_spacing);
                node.position = mover.start_pos
                    + parent
                        .inverse()
                        .transform_vector3(axis_direction(axis) * snapped);
            }
            GizmoMode::Rotate | GizmoMode::Scale => {}
        }
    }

    /// Constraint core shared by the live gesture path and tests. `mode` and
    /// `axis` describe the active gizmo drag; gesture state must already be
    /// captured.
    pub(super) fn constrain_axis_drag(
        &mut self,
        scene: &mut SceneGraph,
        mode: GizmoMode,
        axis: GizmoAxis,
    ) {
        let Some(gesture) = self.gesture_start.clone() else {
            return;
        };
        let Some(mover) = gesture.movers.first().copied() else {
            return;
        };
        let axis_index = match axis {
            GizmoAxis::X => 0usize,
            GizmoAxis::Y => 1,
            _ => 2,
        };
        let walls = building_mode::wall_aabbs(scene, &[mover.id]);
        let Some(node) = scene.get(mover.id) else {
            return;
        };
        let step = self.organized_step();
        let start_union = gesture.start_union.unwrap_or_else(unbounded_aabb);
        match mode {
            GizmoMode::Translate => {
                let parent = node
                    .parent
                    .map(|id| scene.world_matrix(id))
                    .unwrap_or(Mat4::IDENTITY);
                let raw_desired = axis_of(
                    parent.transform_vector3(node.position - mover.start_pos),
                    axis_index,
                );
                // Quantize first so decimal pointer motion becomes fixed
                // meter steps, then stop flush against the closest wall.
                let snapped = building_mode::snap_scalar(raw_desired, step);
                let clamped =
                    building_mode::clamp_translation(start_union, &walls, axis_index, snapped);
                mark_contact(&mut self.collision_contact, clamped, snapped);
                if let Some(node) = scene.get_mut(mover.id) {
                    node.position = mover.start_pos
                        + parent
                            .inverse()
                            .transform_vector3(axis_direction(axis_index) * clamped);
                }
            }
            GizmoMode::Rotate => {
                let raw_degrees =
                    axis_of(node.rotation, axis_index) - axis_of(mover.start_rotation, axis_index);
                let snapped =
                    building_mode::snap_scalar(raw_degrees.to_radians(), ROTATE_SNAP_STEP);
                let clamped = building_mode::clamp_rotation(
                    start_union,
                    gesture.pivot,
                    axis_index,
                    snapped,
                    &walls,
                );
                mark_contact(&mut self.collision_contact, clamped, snapped);
                if let Some(node) = scene.get_mut(mover.id) {
                    set_axis_of(
                        &mut node.rotation,
                        axis_index,
                        axis_of(mover.start_rotation, axis_index) + clamped.to_degrees(),
                    );
                }
            }
            GizmoMode::Scale => {
                let primitive = node.primitive;
                let raw_scale = node.scale;
                let parent = node
                    .parent
                    .map(|id| scene.world_matrix(id))
                    .unwrap_or(Mat4::IDENTITY);
                let rotation = Quat::from_euler(
                    glam::EulerRot::YXZ,
                    mover.start_rotation.y.to_radians(),
                    mover.start_rotation.x.to_radians(),
                    mover.start_rotation.z.to_radians(),
                );
                let local_axis = rotation * axis_direction(axis_index);
                let unit = axis_of(primitive.descriptor().half_extents, axis_index) * 2.0;
                let meters_per_scale = unit * parent.transform_vector3(local_axis).length();
                if meters_per_scale <= 1e-6 {
                    return;
                }
                let raw = axis_of(raw_scale - mover.start_scale, axis_index);
                let delta =
                    building_mode::snap_scalar(raw * meters_per_scale, step) / meters_per_scale;
                let old = axis_of(mover.start_scale, axis_index);
                let next_axis = old.signum() * (old.abs() + delta * old.signum()).max(0.01);
                let mut desired = mover.start_scale;
                if self.uniform_scale_by_default {
                    desired *= next_axis / old;
                } else {
                    set_axis_of(&mut desired, axis_index, next_axis);
                }
                let sign = self.drag_face_sign();
                let initial_overlaps = walls
                    .iter()
                    .filter(|wall| building_mode::penetrates_one(start_union, wall))
                    .copied()
                    .collect::<Vec<_>>();
                let blockers = walls
                    .iter()
                    .filter(|wall| !initial_overlaps.contains(wall))
                    .copied()
                    .collect::<Vec<_>>();
                let mut lo = 0.0f32;
                let mut hi = 1.0f32;
                let mut amount = 1.0;
                let mut collision = false;
                for _ in 0..18 {
                    let scale = mover.start_scale + (desired - mover.start_scale) * amount;
                    if let Some(node) = scene.get_mut(mover.id) {
                        node.scale = scale;
                        node.position = if self.uniform_scale_by_default {
                            mover.start_pos
                        } else {
                            mover.start_pos
                                + local_axis
                                    * (axis_of(scale - mover.start_scale, axis_index)
                                        * unit
                                        * 0.5
                                        * sign)
                        };
                    }
                    let blocked = building_mode::mover_aabb(scene, mover.id)
                        .is_some_and(|bounds| building_mode::penetrating(bounds, &blockers));
                    if !blocked && amount == 1.0 {
                        break;
                    }
                    if blocked {
                        hi = amount;
                        collision = true;
                    } else {
                        lo = amount;
                    }
                    amount = (lo + hi) * 0.5;
                }
                let scale = mover.start_scale
                    + (desired - mover.start_scale) * if collision { lo } else { 1.0 };
                if let Some(node) = scene.get_mut(mover.id) {
                    node.scale = scale;
                    node.position = if self.uniform_scale_by_default {
                        mover.start_pos
                    } else {
                        mover.start_pos
                            + local_axis
                                * (axis_of(scale - mover.start_scale, axis_index)
                                    * unit
                                    * 0.5
                                    * sign)
                    };
                }
                self.collision_contact = collision;
            }
        }
    }

    pub(super) fn drag_face_sign(&self) -> f32 {
        let sign = self.bridge.highlighted_gizmo_scale_sign();
        if sign == 0.0 {
            1.0
        } else {
            sign.signum()
        }
    }

    /// Snaps and collision-clamps a free plane drag per axis so organized
    /// building stays on-grid and never enters walls.
    pub(super) fn resolve_free_drag_delta(
        &self,
        scene: &SceneGraph,
        members: &[FreeDragMember],
        desired: Vec3,
    ) -> (Vec3, bool) {
        let step = self.organized_step();
        let mut resolved = Vec3::new(
            building_mode::snap_scalar(desired.x, step),
            building_mode::snap_scalar(desired.y, step),
            building_mode::snap_scalar(desired.z, step),
        );
        let Some(gesture) = self.gesture_start.as_ref() else {
            return (resolved, false);
        };
        let Some(mut remaining) = gesture.start_union else {
            return (resolved, false);
        };
        let ids: Vec<SceneNodeId> = members.iter().map(|member| member.id).collect();
        let walls = building_mode::wall_aabbs(scene, &ids);
        let mut clamped = false;
        for axis in 0..3 {
            let want = axis_of(resolved, axis);
            if want.abs() <= f32::EPSILON {
                continue;
            }
            let allowed = building_mode::clamp_translation(remaining, &walls, axis, want);
            if (allowed - want).abs() > 1e-5 {
                clamped = true;
            }
            set_axis_of(&mut resolved, axis, allowed);
            remaining = shift_aabb(remaining, axis, allowed);
        }
        (resolved, clamped)
    }
}
