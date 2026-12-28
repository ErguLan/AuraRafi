use super::*;

impl NativeGameViewportController {
    pub fn process_input(
        &mut self,
        input: &InputSnapshot,
        router: &mut InputRouter,
        rect: ViewportInputRect,
        scene: &mut SceneGraph,
    ) -> NativeViewportUpdate {
        if self.placement.is_some() {
            return self.update_asset_placement(input, rect, scene);
        }
        self.selected.retain(|id| scene.is_valid_node(*id));
        let edit_mode_before = self.edit_mode;
        let mut update = NativeViewportUpdate::default();
        let size = [rect.size[0].max(1.0), rect.size[1].max(1.0)];
        if self.look_through.is_some() {
            let valid = self
                .look_through
                .and_then(|id| scene.get(id))
                .is_some_and(|node| node.game_camera.is_some());
            if !valid || input.key_pressed(InputKey::Escape) {
                self.look_through = None;
                update.needs_redraw = true;
            }
        }

        // Tool hotkeys are evaluated before camera movement, but never while
        // a primary gesture or command chord owns the frame. T is Scale; S is
        // permanently left to WASD navigation.
        let before_capture =
            ViewportInputFrame::from_snapshot(input, router, rect, self.viewport_active);
        update.scene_changed |= self.apply_tool_shortcuts(before_capture, scene);

        self.bridge
            .set_picking_policy(raf_render::bridge::PickingPolicy::for_render_config(
                &self.render_config,
            ));
        self.bridge
            .update_camera(self.mode == NativeViewportMode::View2d);
        let look_camera = self.look_through_camera(scene);
        let view_proj = look_camera
            .as_ref()
            .map(|camera| self.bridge.view_projection_for(camera, size[0], size[1]))
            .unwrap_or_else(|| self.bridge.view_projection(size[0], size[1]));
        let previous_hover = (
            self.bridge.highlighted_gizmo_axis(),
            self.bridge.highlighted_gizmo_scale_sign(),
        );

        if self.edit_mode == NativeViewportEditMode::Mesh {
            self.bridge.update_transform_hover(
                scene,
                None,
                &view_proj,
                [0.0, 0.0],
                size[0],
                size[1],
            );
            if let Some(pointer) = before_capture.pointer_local {
                self.bridge
                    .edit_session_mut()
                    .update_hover(scene, &view_proj, size[0], size[1], pointer);
                update.needs_redraw = true;
            }
        } else if self.edit_mode == NativeViewportEditMode::Object {
            if let Some(pointer) = before_capture.pointer_local {
                if self.selected.len() == 1 {
                    self.bridge.update_transform_hover_scaled(
                        scene,
                        self.selected.first().copied(),
                        &view_proj,
                        pointer,
                        size[0],
                        size[1],
                        self.gizmo_scale_for_scene(scene, &view_proj, size),
                    );
                } else if let Some((origin, scale_ref)) = self.gizmo_anchor(scene) {
                    self.bridge.update_transform_hover_world(
                        origin,
                        scale_ref,
                        &view_proj,
                        pointer,
                        size[0],
                        size[1],
                        self.gizmo_scale_for_scene(scene, &view_proj, size),
                    );
                } else {
                    self.bridge.update_transform_hover(
                        scene,
                        None,
                        &view_proj,
                        [0.0, 0.0],
                        size[0],
                        size[1],
                    );
                }
            } else {
                // CursorLeft must clear a stale gizmo highlight, but doing so
                // is still only a one-shot visual invalidation below. A
                // passive pointer leaving the viewport must never become a
                // continuous scene redraw source.
                self.bridge.update_transform_hover(
                    scene,
                    None,
                    &view_proj,
                    [0.0, 0.0],
                    size[0],
                    size[1],
                );
            }
        } else {
            self.bridge.update_transform_hover(
                scene,
                None,
                &view_proj,
                [0.0, 0.0],
                size[0],
                size[1],
            );
        }

        let mut mesh_poked = false;
        if self.edit_mode == NativeViewportEditMode::Mesh
            && input.button_pressed(PointerButton::Secondary)
        {
            if let Some(pointer) = input.pointer_position.map(|point| rect.to_local(point)) {
                let double = self
                    .mesh_last_secondary_click
                    .is_some_and(|(time, previous)| {
                        let dx = pointer[0] - previous[0];
                        let dy = pointer[1] - previous[1];
                        input.time_seconds - time <= 0.35 && (dx * dx + dy * dy).sqrt() <= 6.0
                    });
                self.mesh_last_secondary_click = Some((input.time_seconds, pointer));
                if double {
                    mesh_poked = self.mesh_poke_at(scene, &view_proj, size, pointer);
                    if mesh_poked {
                        update.scene_changed = true;
                        update.needs_redraw = true;
                    }
                }
            }
        }
        if input.button_pressed(PointerButton::Secondary) && !mesh_poked {
            let _ = try_capture_camera(router, input, rect, PointerButton::Secondary);
        }
        if input.button_pressed(PointerButton::Middle) {
            let _ = try_capture_camera(router, input, rect, PointerButton::Middle);
        }

        if input.button_pressed(PointerButton::Primary)
            && self.edit_mode == NativeViewportEditMode::Mesh
        {
            if try_capture_viewport_tool(router, input, rect) {
                if let Some(pointer) = input.pointer_position.map(|point| rect.to_local(point)) {
                    let selected = self.selected.first().copied();
                    self.bridge.handle_edit_selection_click(
                        scene,
                        selected,
                        &view_proj,
                        size[0],
                        size[1],
                        pointer,
                        input.modifiers.shift,
                    );
                    self.bridge
                        .begin_edit_drag(scene, selected, &view_proj, size[0], size[1], pointer);
                    if self.bridge.edit_session().is_dragging() {
                        self.begin_scene_edit(scene);
                    }
                    update.selection_changed = true;
                    update.needs_redraw = true;
                    self.refresh_mesh_status(scene);
                }
            }
        } else if input.button_pressed(PointerButton::Primary) {
            let anchor = self.gizmo_anchor(scene);
            let gizmo_hit = self.edit_mode == NativeViewportEditMode::Object
                && self.bridge.highlighted_gizmo_axis() != GizmoAxis::None
                && anchor.is_some();
            if try_capture_gizmo(router, input, rect, gizmo_hit) {
                if let (Some(pointer), Some((origin, scale_ref))) = (
                    input.pointer_position.map(|point| rect.to_local(point)),
                    anchor,
                ) {
                    self.begin_scene_edit(scene);
                    self.capture_gesture_start(scene);
                    let multi = self
                        .gesture_start
                        .as_ref()
                        .is_some_and(|gesture| gesture.movers.len() > 1);
                    if multi {
                        self.bridge.begin_transform_drag_world(
                            origin,
                            scale_ref,
                            &view_proj,
                            pointer,
                            size[0],
                            size[1],
                            self.gizmo_scale_for_scene(scene, &view_proj, size),
                        );
                    } else {
                        self.bridge.begin_transform_drag_scaled(
                            scene,
                            self.selected.first().copied(),
                            &view_proj,
                            pointer,
                            size[0],
                            size[1],
                            self.gizmo_scale_for_scene(scene, &view_proj, size),
                        );
                    }
                }
            } else if try_capture_viewport_tool(router, input, rect) {
                if let Some(pointer) = input.pointer_position.map(|point| rect.to_local(point)) {
                    let picked = self
                        .bridge
                        .pick_entity(scene, &view_proj, pointer[0], pointer[1], size[0], size[1]);
                    update.selection_changed |=
                        self.apply_pick_selection(picked, input.modifiers.shift);
                    self.begin_free_drag(scene, pointer, picked);
                }
            }
        }

        let routed = ViewportInputFrame::from_snapshot(input, router, rect, self.viewport_active);
        update.camera_motion = routed.has_camera_motion();
        update.scene_changed |= self.update_primary_gesture(routed, scene, &view_proj, size);
        update.needs_redraw |= self.update_camera(routed);

        if routed.button_released(PointerButton::Primary)
            || (!input.button_down(PointerButton::Primary)
                && matches!(
                    router.pointer_owner(PointerButton::Primary),
                    Some(InputOwner::ViewportGizmo | InputOwner::ViewportTool)
                ))
        {
            let mesh_drag = self.edit_mode == NativeViewportEditMode::Mesh
                && self.bridge.edit_session().is_dragging()
                && self.scene_edit_snapshot.is_some();
            let changed = self.free_drag.as_ref().is_some_and(|drag| drag.moved)
                || self.bridge.active_drag_axis() != GizmoAxis::None
                || mesh_drag;
            self.bridge.end_transform_drag();
            self.bridge.clear_edit_drag_state();
            self.free_drag = None;
            self.gesture_start = None;
            self.collision_contact = false;
            if changed {
                self.completed_scene_edit_snapshot = self.scene_edit_snapshot.take();
                update.gesture_finished = true;
            } else {
                self.scene_edit_snapshot = None;
            }
            if self.edit_mode == NativeViewportEditMode::Mesh {
                self.refresh_mesh_status(scene);
            }
        }

        let camera_transition_was_active = self.bridge.has_camera_transition();
        let camera_transition_active = self.bridge.update_camera_transitions(input.delta_seconds);
        update.camera_motion |= camera_transition_active;
        if camera_transition_active {
            self.camera_navigation_active = true;
        }
        let hover_changed = previous_hover.0 != self.bridge.highlighted_gizmo_axis()
            || (previous_hover.1 - self.bridge.highlighted_gizmo_scale_sign()).abs() > f32::EPSILON;
        update.needs_redraw |= update.scene_changed
            || update.selection_changed
            // Gizmos are part of the retained scene canvas today, so a real
            // hover transition needs one refresh. Repeated movement over the
            // same handle stays cached.
            || hover_changed
            || routed.requires_continuous_redraw()
            // Keep one final frame queued so the renderer and compass both
            // receive the exact settled orientation.
            || camera_transition_was_active
            || camera_transition_active;
        update.mesh_session_started = edit_mode_before != NativeViewportEditMode::Mesh
            && self.edit_mode == NativeViewportEditMode::Mesh;
        update.mesh_session_finished = edit_mode_before == NativeViewportEditMode::Mesh
            && self.edit_mode != NativeViewportEditMode::Mesh;
        update.mesh_session_cancelled =
            update.mesh_session_finished && self.mesh_last_exit_cancelled;
        self.mesh_last_exit_cancelled = false;
        self.last_frame_seconds = input.delta_seconds.clamp(1.0 / 240.0, 0.1);
        update
    }

    /// Replaces the transient navigation overlay. The caller already bounds the
    /// stream; this method enforces the same hard cap a second time.
    pub fn set_navigation_debug_lines(
        &mut self,
        static_lines: Vec<BasicLine>,
        agent_lines: Vec<BasicLine>,
    ) {
        const MAX_SEGMENTS: usize = 4096;
        self.navigation_debug_lines = static_lines;
        self.navigation_debug_lines.truncate(MAX_SEGMENTS);
        let remaining = MAX_SEGMENTS.saturating_sub(self.navigation_debug_lines.len());
        self.navigation_agent_lines = agent_lines;
        self.navigation_agent_lines.truncate(remaining);
        self.navigation_debug_visible =
            !self.navigation_debug_lines.is_empty() || !self.navigation_agent_lines.is_empty();
    }

    pub fn clear_navigation_debug_lines(&mut self) {
        self.navigation_debug_lines.clear();
        self.navigation_agent_lines.clear();
        self.navigation_debug_visible = false;
    }

    pub fn navigation_debug_segment_count(&self) -> usize {
        self.navigation_debug_lines.len() + self.navigation_agent_lines.len()
    }

    /// Optional live telemetry used to color selected-vehicle wheel gizmos.
    /// Editor authoring frames usually pass an empty slice.
    pub fn set_vehicle_telemetry(&mut self, telemetry: &[VehicleTelemetry]) {
        self.vehicle_telemetry.clear();
        self.vehicle_telemetry.extend(
            telemetry
                .iter()
                .take(raf_core::scene::vehicle::MAX_VEHICLE_TELEMETRY)
                .copied(),
        );
    }

    pub fn vehicle_gizmo_segment_count(&self) -> usize {
        self.vehicle_gizmo_lines.len()
    }
}
