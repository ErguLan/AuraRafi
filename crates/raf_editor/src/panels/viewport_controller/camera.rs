use super::*;

impl NativeGameViewportController {
    /// Selects the explicit baked-lighting document rendered by the viewport.
    pub fn set_baked_reference(&mut self, reference: Option<String>) {
        self.bridge.set_baked_reference(reference);
    }

    /// Sets the scene identity used by baked-lighting discovery.
    pub fn set_baked_scene_name(&mut self, name: Option<String>) {
        self.bridge.set_baked_scene_name(name);
    }

    /// Decodes the visible project textures on worker threads before the first
    /// textured viewport frame. Loading used to decode each 1024px image on the
    /// UI thread as it became visible, which produced a burst of hitches while
    /// the gray scene filled in.
    pub fn prewarm_scene_textures(
        &mut self,
        scene: &raf_core::scene::graph::SceneGraph,
        quality: raf_core::project::TextureQualityMode,
    ) {
        self.bridge.prewarm_scene_textures(scene, quality);
    }

    pub fn bridge(&self) -> &ViewportBridge {
        &self.bridge
    }

    pub fn bridge_mut(&mut self) -> &mut ViewportBridge {
        &mut self.bridge
    }

    pub fn set_active(&mut self, active: bool) {
        self.viewport_active = active;
    }

    /// Applies the authored editor camera view without changing scene data.
    /// The 2D path keeps the fixed orthographic orientation and its own pan/zoom.
    pub fn set_editor_view_mode(&mut self, mode: EditorViewMode) {
        let next = NativeViewportMode::from(mode);
        if self.mode == next {
            return;
        }
        self.mode = next;
        self.bridge
            .update_camera(next == NativeViewportMode::View2d);
    }

    pub fn editor_view_mode(&self) -> EditorViewMode {
        self.mode.editor_view()
    }

    /// Render through an entity camera while keeping the editor orbit camera
    /// untouched. Escape or a removed/invalid camera returns to editor view.
    pub fn set_look_through(&mut self, scene: &SceneGraph, id: Option<SceneNodeId>) {
        self.look_through = id.filter(|id| {
            scene
                .get(*id)
                .is_some_and(|node| node.game_camera.is_some())
        });
        if self.look_through.is_none() && id.is_some() {
            self.mesh_status = Some("Look-through requires an entity with a Game camera.".into());
        }
    }

    pub fn look_through_active(&self) -> bool {
        self.look_through.is_some()
    }

    pub(super) fn look_through_camera(&self, scene: &SceneGraph) -> Option<raf_render::Camera> {
        let id = self.look_through?;
        let node = scene.get(id)?;
        let game_camera = node.game_camera.as_ref()?;
        let world = scene.world_matrix(id);
        let position = world.transform_point3(Vec3::ZERO);
        let forward = world.transform_vector3(-Vec3::Z);
        let up = world.transform_vector3(Vec3::Y);
        if !position.is_finite() || !forward.is_finite() || !up.is_finite() {
            return None;
        }
        Some(raf_render::Camera {
            position,
            target: position + forward,
            up,
            mode: if game_camera.orthographic {
                raf_render::camera::CameraMode::Orthographic
            } else {
                raf_render::camera::CameraMode::Perspective
            },
            fov: game_camera.fov_degrees,
            near: game_camera.near,
            far: game_camera.far,
            ortho_scale: game_camera.ortho_scale,
        })
    }

    pub(super) fn update_camera(&mut self, input: ViewportInputFrame) -> bool {
        // Look-through is a fixed entity viewpoint; orbit/fly input must not
        // desync the rendered camera from the selection/manipulation camera.
        if self.look_through.is_some() {
            self.camera_navigation_active = false;
            return false;
        }
        let primary_tool_owns_pointer = input.button_down(PointerButton::Primary);
        let secondary = input.button_down(PointerButton::Secondary);
        let middle = input.button_down(PointerButton::Middle);
        let mut fly = input.fly_axis();
        if self.invert_ws {
            fly[2] = -fly[2];
        }
        if input.modifiers.command_modifier() {
            fly = [0.0; 3];
        }

        if input.pointer_enabled
            && input.modifiers.command_modifier()
            && input.scroll_delta[1].abs() > 0.01
        {
            self.wasd_speed_boost =
                (self.wasd_speed_boost - input.scroll_delta[1] * 0.002).clamp(0.5, 5.0);
        }

        let pointer_camera_active = !primary_tool_owns_pointer && (secondary || middle);
        let keyboard_camera_active = input.keyboard_enabled && fly != [0.0; 3];
        let scroll_camera_active =
            !input.modifiers.command_modifier() && input.scroll_delta != [0.0; 2];
        let input_active = pointer_camera_active || keyboard_camera_active || scroll_camera_active;
        if input_active {
            self.navigation_grace_seconds = 0.30;
        } else {
            self.navigation_grace_seconds =
                (self.navigation_grace_seconds - input.delta_seconds.max(1.0 / 240.0)).max(0.0);
        }
        let was_navigating = self.camera_navigation_active;
        self.camera_navigation_active = input_active || self.navigation_grace_seconds > 0.0;
        if self.camera_navigation_active != was_navigating {
            tracing::debug!(
                active = self.camera_navigation_active,
                "camera navigation state changed"
            );
        }
        self.bridge.handle_camera_input(
            ViewportPointerInput {
                pointer_delta: if pointer_camera_active {
                    input.pointer_delta
                } else {
                    [0.0; 2]
                },
                scroll_delta_y: if input.modifiers.command_modifier() {
                    0.0
                } else {
                    input.scroll_delta[1]
                },
                drag_secondary: !primary_tool_owns_pointer && secondary,
                drag_middle: !primary_tool_owns_pointer && middle,
                // WASD is tied to active editor context, not cursor hover.
                hovered: input.keyboard_enabled,
                move_forward: fly[2],
                move_right: fly[0],
                move_up: fly[1],
                frame_time_s: input.delta_seconds.max(1.0 / 240.0),
            },
            self.mode == NativeViewportMode::View2d,
            ViewportNavigationConfig {
                invert_mouse_x: self.invert_mouse_x,
                invert_mouse_y: self.invert_mouse_y,
                move_sensitivity: self.move_sensitivity,
                wasd_speed: self.wasd_speed * self.wasd_speed_boost,
                rotate_sensitivity: self.rotate_sensitivity,
                scale_sensitivity: self.scale_sensitivity,
            },
        );
        self.bridge
            .update_camera(self.mode == NativeViewportMode::View2d);
        was_navigating || pointer_camera_active || keyboard_camera_active || scroll_camera_active
    }
}
