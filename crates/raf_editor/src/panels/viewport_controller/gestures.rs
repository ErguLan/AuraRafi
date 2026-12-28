use super::*;

impl NativeGameViewportController {
    pub(super) fn update_primary_gesture(
        &mut self,
        input: ViewportInputFrame,
        scene: &mut SceneGraph,
        view_proj: &glam::Mat4,
        size: [f32; 2],
    ) -> bool {
        if !input.button_down(PointerButton::Primary) {
            return false;
        }
        let Some(pointer) = input.pointer_local else {
            return false;
        };
        if self.edit_mode == NativeViewportEditMode::Mesh {
            if !self.bridge.edit_session().is_dragging() {
                return false;
            }
            let changed = self.bridge.drag_selected_vertices(
                scene,
                self.move_sensitivity,
                pointer,
                self.mesh_axis,
            );
            if changed {
                self.refresh_mesh_status(scene);
            }
            return changed;
        }
        if self.bridge.active_drag_axis() != GizmoAxis::None {
            let multi = self
                .gesture_start
                .as_ref()
                .is_some_and(|gesture| gesture.movers.len() > 1);
            let changed = if multi {
                self.apply_group_axis_drag(
                    scene,
                    view_proj,
                    pointer,
                    input.modifiers.command_modifier(),
                    size,
                )
            } else {
                let moved = self.bridge.apply_transform_drag(
                    scene,
                    self.selected.first().copied(),
                    view_proj,
                    pointer,
                    self.uniform_scale_by_default,
                    input.modifiers.command_modifier(),
                    size[0],
                    size[1],
                );
                if moved {
                    if self.building_organized {
                        self.constrain_single_gizmo_drag(scene);
                    } else if self.snap_to_grid {
                        self.snap_single_gizmo_drag(scene);
                    }
                }
                moved
            };
            if changed {
                self.begin_scene_edit(scene);
            }
            return changed;
        }

        let Some(mut drag) = self.free_drag.take() else {
            return false;
        };
        let distance = ((pointer[0] - drag.pointer_start[0]).powi(2)
            + (pointer[1] - drag.pointer_start[1]).powi(2))
        .sqrt();
        if distance < 4.0 && !drag.moved {
            self.free_drag = Some(drag);
            return false;
        }
        let inverse = view_proj.inverse();
        let Some((start_origin, start_dir)) = raf_render::math::transform::screen_to_world_ray(
            drag.pointer_start[0],
            drag.pointer_start[1],
            size[0],
            size[1],
            &inverse,
        ) else {
            self.free_drag = Some(drag);
            return false;
        };
        let Some((current_origin, current_dir)) = raf_render::math::transform::screen_to_world_ray(
            pointer[0], pointer[1], size[0], size[1], &inverse,
        ) else {
            self.free_drag = Some(drag);
            return false;
        };
        let plane_normal = Vec3::Y;
        let start_t = raf_render::math::ray::ray_plane(
            &raf_render::math::ray::Ray::new(start_origin, start_dir),
            drag.plane_origin,
            plane_normal,
        )
        .unwrap_or(0.0);
        let current_t = raf_render::math::ray::ray_plane(
            &raf_render::math::ray::Ray::new(current_origin, current_dir),
            drag.plane_origin,
            plane_normal,
        )
        .unwrap_or(0.0);
        let delta =
            (current_origin + current_dir * current_t) - (start_origin + start_dir * start_t);
        let final_delta = if self.building_organized {
            let (resolved, clamped) = self.resolve_free_drag_delta(scene, &drag.members, delta);
            self.collision_contact |= clamped;
            resolved
        } else if self.snap_to_grid {
            Vec3::new(
                building_mode::snap_scalar(delta.x, self.grid_spacing),
                building_mode::snap_scalar(delta.y, self.grid_spacing),
                building_mode::snap_scalar(delta.z, self.grid_spacing),
            )
        } else {
            delta
        };
        for member in &drag.members {
            let parent = scene
                .get(member.id)
                .and_then(|node| node.parent)
                .map(|id| scene.world_matrix(id))
                .unwrap_or(Mat4::IDENTITY);
            if let Some(node) = scene.get_mut(member.id) {
                node.position =
                    member.local_start + parent.inverse().transform_vector3(final_delta);
            }
        }
        drag.moved = true;
        self.free_drag = Some(drag);
        true
    }

    pub(super) fn apply_pick_selection(
        &mut self,
        picked: Option<SceneNodeId>,
        additive: bool,
    ) -> bool {
        let before = self.selected.clone();
        match (picked, additive) {
            (Some(id), true) => {
                if let Some(index) = self.selected.iter().position(|selected| *selected == id) {
                    self.selected.remove(index);
                } else {
                    self.selected.push(id);
                }
            }
            (Some(id), false) if !self.selected.contains(&id) => self.selected = vec![id],
            (Some(_), false) => {}
            (None, false) => self.selected.clear(),
            (None, true) => {}
        }
        before != self.selected
    }

    pub(super) fn begin_free_drag(
        &mut self,
        scene: &SceneGraph,
        pointer: [f32; 2],
        picked: Option<SceneNodeId>,
    ) {
        let Some(picked) = picked else {
            self.free_drag = None;
            return;
        };
        let Some(node) = scene.get(picked).filter(|node| !node.locked) else {
            self.free_drag = None;
            return;
        };
        let members = if self.selected.len() > 1 && self.selected.contains(&picked) {
            self.selected
                .iter()
                .filter(|id| {
                    !self.selected.iter().any(|parent| {
                        *id != parent
                            && building_mode::is_descendant_of_any(scene, **id, &[*parent])
                    })
                })
                .filter_map(|id| {
                    scene
                        .get(*id)
                        .filter(|node| !node.locked)
                        .map(|node| FreeDragMember {
                            id: *id,
                            local_start: node.position,
                        })
                })
                .collect()
        } else {
            vec![FreeDragMember {
                id: picked,
                local_start: node.position,
            }]
        };
        if members.is_empty() {
            self.free_drag = None;
            return;
        }
        self.scene_edit_snapshot = Some(scene.clone());
        self.capture_gesture_start(scene);
        self.free_drag = Some(FreeDragGesture {
            pointer_start: pointer,
            plane_origin: scene.world_matrix(picked).col(3).truncate(),
            members,
            moved: false,
        });
    }

    pub(super) fn begin_scene_edit(&mut self, scene: &SceneGraph) {
        if self.scene_edit_snapshot.is_none() {
            self.scene_edit_snapshot = Some(scene.clone());
        }
    }

    /// Gizmo anchor used for hit-testing and rendering. Single selections
    /// anchor on the entity; groups anchor on the centroid of their
    /// transformable members and expose the primary entity's scale so the
    /// scale handles keep a familiar size.
    pub(super) fn gizmo_anchor(&self, scene: &SceneGraph) -> Option<(Vec3, Vec3)> {
        if self.edit_mode != NativeViewportEditMode::Object || self.selected.is_empty() {
            return None;
        }
        let single = self.selected.len() == 1;
        if !single && !self.multi_select_gizmo_enabled {
            return None;
        }
        let members = self.transform_member_ids(scene);
        if members.is_empty() {
            return None;
        }
        let mut count = 0.0f32;
        let mut sum = Vec3::ZERO;
        for id in &members {
            if scene.get(*id).is_some() {
                sum += scene.world_matrix(*id).transform_point3(Vec3::ZERO);
                count += 1.0;
            }
        }
        if count == 0.0 {
            return None;
        }
        let origin = if single { sum } else { sum / count };
        let scale_ref = scene
            .get(self.selected[0])
            .map(|node| node.scale)
            .unwrap_or(Vec3::ONE);
        Some((origin, scale_ref))
    }

    /// Selection members eligible for transform gestures. Groups drop locked
    /// entities; single selections preserve the historical behavior where the
    /// gizmo can still grab the one picked node.
    pub(super) fn transform_member_ids(&self, scene: &SceneGraph) -> Vec<SceneNodeId> {
        if self.selected.len() <= 1 {
            return self.selected.clone();
        }
        self.selected
            .iter()
            .copied()
            .filter(|id| scene.get(*id).is_some_and(|node| !node.locked))
            .filter(|id| {
                !self.selected.iter().any(|parent| {
                    parent != id && building_mode::is_descendant_of_any(scene, *id, &[*parent])
                })
            })
            .collect()
    }

    /// Records pre-gesture transforms plus the starting union AABB so every
    /// later frame can rebuild final transforms deterministically.
    pub(super) fn capture_gesture_start(&mut self, scene: &SceneGraph) {
        self.collision_contact = false;
        let ids = self.transform_member_ids(scene);
        let movers: Vec<GestureMover> = ids
            .iter()
            .filter_map(|id| {
                scene.get(*id).map(|node| GestureMover {
                    id: *id,
                    start_pos: node.position,
                    start_scale: node.scale,
                    start_rotation: node.rotation,
                })
            })
            .collect();
        if movers.is_empty() {
            self.gesture_start = None;
            return;
        }
        let pivot = movers
            .iter()
            .map(|m| scene.world_matrix(m.id).transform_point3(Vec3::ZERO))
            .sum::<Vec3>()
            / movers.len() as f32;
        let mut start_union: Option<Aabb> = None;
        for mover in &movers {
            if let Some(bounds) = building_mode::mover_aabb(scene, mover.id) {
                start_union = Some(match start_union {
                    Some(current) => current.unite(bounds),
                    None => bounds,
                });
            }
        }
        self.gesture_start = Some(GestureStart {
            movers,
            pivot,
            start_union,
        });
    }

    pub(super) fn organized_step(&self) -> f32 {
        self.building_snap_step.max(1e-3)
    }

    pub(super) fn gesture_active(&self) -> bool {
        self.bridge.active_drag_axis() != GizmoAxis::None || self.free_drag.is_some()
    }
}
