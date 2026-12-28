use super::*;

impl NativeGameViewportController {
    pub(super) fn update_asset_placement(
        &mut self,
        input: &InputSnapshot,
        rect: ViewportInputRect,
        scene: &mut SceneGraph,
    ) -> NativeViewportUpdate {
        let mut update = NativeViewportUpdate {
            needs_redraw: true,
            ..Default::default()
        };
        if input.key_pressed(InputKey::Escape) || !input.window_focused {
            self.placement = None;
            self.placement_notice = Some("assets.placement_cancelled");
            return update;
        }
        let mut placement = self.placement.take().unwrap();
        let point = input.pointer_position.filter(|p| rect.contains(*p));
        placement.valid = false;
        if let Some(pointer) = point {
            self.bridge
                .update_camera(self.mode == NativeViewportMode::View2d);
            let local = rect.to_local(pointer);
            let vp = self.bridge.view_projection(rect.size[0], rect.size[1]);
            let hit = self
                .bridge
                .pick_surface(scene, &vp, local, rect.size)
                .or_else(|| {
                    let (origin, dir) = raf_render::math::transform::screen_to_world_ray(
                        local[0],
                        local[1],
                        rect.size[0],
                        rect.size[1],
                        &vp.inverse(),
                    )?;
                    if dir.y.abs() < 1e-6 {
                        return None;
                    }
                    // The grid's visual depth offset is not the construction floor.
                    let t = -origin.y / dir.y;
                    (t >= 0.0).then_some((origin + dir * t, Vec3::Y))
                });
            if let Some((point, normal)) = hit {
                placement.support_at(point, normal);
            }
            placement.pressed |= input.button_pressed(PointerButton::Primary);
        }
        if input.button_released(PointerButton::Primary) && placement.pressed {
            if placement.valid {
                let before = scene.clone();
                match placement.commit(scene) {
                    Ok(id) => {
                        self.selected = vec![id];
                        self.completed_scene_edit_snapshot = Some(before);
                        update.scene_changed = true;
                        update.selection_changed = true;
                        update.gesture_finished = true;
                        self.placement_notice = Some("assets.placed");
                    }
                    Err(_) => {
                        *scene = before;
                        self.placement_notice = Some("assets.invalid_parent");
                    }
                }
            } else {
                self.placement_notice = Some("assets.placement_cancelled");
            }
        } else {
            self.placement = Some(placement);
        }
        update
    }

    pub fn take_completed_scene_edit_snapshot(&mut self) -> Option<SceneGraph> {
        self.completed_scene_edit_snapshot.take()
    }

    pub fn set_gizmo_mode(&mut self, mode: GizmoMode) {
        self.free_drag = None;
        self.bridge.end_transform_drag();
        self.bridge.gizmo_mut().visible = true;
        self.bridge.set_gizmo_mode(mode);
    }

    pub fn focus_selection(&mut self, scene: &SceneGraph) {
        self.bridge.focus_selected(
            scene,
            self.selected.first().copied(),
            self.mode == NativeViewportMode::View2d,
        );
    }

    pub fn transform_drag_active(&self) -> bool {
        self.gesture_active()
    }

    /// Smoothly focuses the editor camera on an entity without changing the
    /// user's selection. Pilot uses this as its optional camera follow while
    /// applying world actions; the existing viewport bridge owns the easing.
    pub fn focus_camera_entity(&mut self, scene: &SceneGraph, id: raf_core::scene::SceneNodeId) {
        if scene.get(id).is_some() {
            self.bridge
                .focus_selected(scene, Some(id), self.mode == NativeViewportMode::View2d);
        }
    }

    /// Frames a PCB board whose geometry is projected in meters.
    pub fn focus_pcb_board(&mut self, center: glam::Vec3, extent: f32) {
        self.mode = NativeViewportMode::View3d;
        if center.x.is_finite() && center.y.is_finite() && center.z.is_finite() {
            let distance = (extent.max(0.04) * 2.4).clamp(0.08, 1.2);
            self.bridge.focus_world_point(center, distance);
        }
    }

    /// Smoothly focuses the 3D editor camera on a world point with a bounded
    /// viewing distance. Used for transient targets and removed entities.
    pub fn focus_camera_world(&mut self, center: [f32; 3], extent: f32) {
        if self.mode == NativeViewportMode::View2d {
            return;
        }
        if center.iter().all(|value| value.is_finite()) {
            let distance = (extent.max(0.2) * 3.0).clamp(1.5, 40.0);
            self.bridge
                .focus_world_point(glam::Vec3::from_array(center), distance);
        }
    }

    /// Applies an orientation-gizmo snap through the same live camera bridge
    /// used by mouse orbiting and keyboard navigation.
    pub fn snap_compass_target(&mut self, target: ViewportCompassTarget) {
        if let Some(axis) = target.axis() {
            self.bridge.snap_view_to_axis(axis);
        } else {
            self.bridge.reset_isometric_view();
        }
        self.bridge
            .update_camera(self.mode == NativeViewportMode::View2d);
    }
}
