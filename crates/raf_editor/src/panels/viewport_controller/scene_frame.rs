use super::*;

impl NativeGameViewportController {
    pub fn build_scene_frame(&mut self, scene: &SceneGraph, size: [u32; 2]) -> SceneRenderFrame {
        let width = size[0].max(1);
        let height = size[1].max(1);
        let look_camera = self.look_through_camera(scene);
        if look_camera.is_none() {
            self.bridge
                .update_camera(self.mode == NativeViewportMode::View2d);
        }
        let focus = look_camera
            .as_ref()
            .map(|camera| camera.position)
            .unwrap_or_else(|| self.bridge.camera_target());
        self.sync_terrain_preview(scene, focus);
        let light_dir = raf_render::scene_renderer::SCENE_LIGHT_DIRECTION.normalize();
        let options = self.render_options();
        let terrain = self.terrain_frame_cache.frame(&self.terrain_preview);
        let mut frame = self.bridge.build_scene_frame_with_terrain(
            scene,
            width as f32,
            height as f32,
            &self.selected,
            raf_render::scene_renderer::SCENE_BACKGROUND,
            light_dir,
            options,
            false,
            look_camera.as_ref(),
            terrain,
        );
        if look_camera.is_some() {
            self.append_safe_frame(&mut frame);
        }
        if self.edit_mode == NativeViewportEditMode::Mesh {
            self.append_mesh_edit_overlay(scene, &mut frame);
        } else if self.bridge.gizmo().visible && !self.camera_navigation_active {
            self.camera_helpers.append_to(
                scene,
                &mut frame,
                &self.selected,
                self.camera_helper_pixel_scale,
            );
        }
        if self.edit_mode == NativeViewportEditMode::Object && !self.camera_navigation_active {
            self.append_renderer_owned_gizmo(scene, &mut frame);
        }
        self.append_collision_contact_outline(scene, &mut frame);
        if let Some(placement) = &self.placement {
            placement.append(&mut frame);
        }
        if self.navigation_debug_visible && !self.navigation_debug_lines.is_empty() {
            frame
                .commands
                .draw_line_batch(self.navigation_debug_lines.iter().copied(), true);
        }
        if self.navigation_debug_visible {
            for line in &self.navigation_agent_lines {
                frame.commands.draw_line(
                    line.start,
                    line.end,
                    line.color,
                    line.width,
                    true,
                    line.depth_bias,
                );
            }
        }
        self.vehicle_gizmo_lines.clear();
        crate::panels::vehicle_gizmos::build_vehicle_gizmos(
            scene,
            &self.selected,
            &self.vehicle_telemetry,
            &mut self.vehicle_gizmo_lines,
        );
        if !self.vehicle_gizmo_lines.is_empty() {
            frame
                .commands
                .draw_line_batch(self.vehicle_gizmo_lines.iter().copied(), true);
        }
        if let Some((cursor, viewport)) = self.terrain_brush.as_ref() {
            append_terrain_brush(&mut frame, cursor, *viewport);
        }
        frame
    }

    pub fn render(
        &mut self,
        runtime: &mut RenderRuntime,
        scene: &SceneGraph,
        size: [u32; 2],
    ) -> SceneFrameOutput {
        let frame = self.build_scene_frame(scene, size);
        runtime.render_scene_frame(&frame)
    }

    pub(super) fn render_options(&self) -> RenderOptions {
        let organized_gesture_grid = self.building_organized
            && self.gesture_active()
            && self.mode == NativeViewportMode::View3d;
        RenderOptions {
            environment_override: self.studio_environment.clone().or_else(||self
                .lighting_preview_neutral
                .then(raf_core::environment::EnvironmentSettings::default)),
            show_grid_3d: (self.grid_visible || organized_gesture_grid)
                && self.mode == NativeViewportMode::View3d,
            grid_spacing: self.grid_spacing,
            grid_load_distance: self.grid_load_distance.max(0.0),
            solid_show_surface_edges: self.solid_show_surface_edges,
            solid_xray_mode: self.solid_xray_mode,
            solid_face_tonality: self.solid_face_tonality,
            selection_outline: self.render_config.selection_outline,
            selection_outline_color: self.render_config.selection_outline_color,
            secondary_selection_outline_color: [255, 120, 20, 180],
            primary_selected: self.selected.first().map(|id| id.0 as u64),
            grid_y: GRID_Y,
            grid_no_depth_test: false,
            world_streaming_enabled: self.world_stream_config.enabled,
            world_stream_region_size: self.world_stream_config.region_size,
            world_stream_load_radius: self.world_stream_config.load_radius,
            geometry_detail: self.geometry_detail,
            texture_quality: self.texture_quality,
            particles: ParticleRenderOptions {
                enabled: self.particle_preview.enabled,
                paused: self.particle_preview.paused,
                frozen: self.particle_preview.frozen,
                stopped: self.particle_preview.stopped,
                time_scale: self.particle_preview.time_scale.clamp(0.0, 8.0),
                quality: raf_core::scene::ParticleQuality::Epic,
                max_sprites: self.particle_preview.max_sprites,
                wind: self.particle_preview.wind,
            },
            particle_dt: self.last_frame_seconds,
            camera_navigation: self.camera_navigation_active,
            stable_scene_packet: self.camera_navigation_active || self.scene_packet_reuse,
            scene_packet_reuse: self.scene_packet_reuse,
            focus_node: if self.edit_mode == NativeViewportEditMode::Mesh {
                self.selected.first().map(|id| id.0 as u64)
            } else {
                None
            },
        }
    }

    /// Camera framing guides: 90% action-safe frame plus rule-of-thirds lines.
    pub(super) fn append_safe_frame(&self, frame: &mut SceneRenderFrame) {
        let width = frame.width as f32;
        let height = frame.height as f32;
        if width <= 1.0 || height <= 1.0 {
            return;
        }
        let frame_color = [255, 255, 255, 92];
        let guide_color = [255, 255, 255, 42];
        let margin = 0.05;
        let left = width * margin;
        let right = width * (1.0 - margin);
        let top = height * margin;
        let bottom = height * (1.0 - margin);
        for (start, end) in [
            ([left, top], [right, top]),
            ([right, top], [right, bottom]),
            ([right, bottom], [left, bottom]),
            ([left, bottom], [left, top]),
        ] {
            push_screen_line(frame, start, end, frame_color, 1.0);
        }
        for step in 1..3 {
            let x = width * (step as f32 / 3.0);
            let y = height * (step as f32 / 3.0);
            push_screen_line(frame, [x, 0.0], [x, height], guide_color, 1.0);
            push_screen_line(frame, [0.0, y], [width, y], guide_color, 1.0);
        }
    }

    /// Tab Mode overlay: selected faces, wireframe and draggable vertex
    /// handles, all in target pixels so they stay readable at any distance.
    pub(super) fn append_mesh_edit_overlay(
        &self,
        scene: &SceneGraph,
        frame: &mut SceneRenderFrame,
    ) {
        if self.edit_mode != NativeViewportEditMode::Mesh {
            return;
        }
        let Some(overlay) = self.bridge.project_edit_overlay(
            scene,
            self.selected.first().copied(),
            &frame.view_proj,
            frame.width as f32,
            frame.height as f32,
        ) else {
            return;
        };
        for face in &overlay.faces {
            push_screen_triangle(frame, face.points, [255, 138, 24, 54]);
        }
        if overlay.edges.len() <= 4096 {
            for edge in &overlay.edges {
                let color = if edge.selected {
                    [255, 196, 92, 230]
                } else {
                    [255, 146, 32, 150]
                };
                push_screen_line(frame, edge.start, edge.end, color, 1.2);
            }
        }
        for vertex in &overlay.vertices {
            let fill = if vertex.selected {
                [255, 255, 255, 255]
            } else if vertex.hovered {
                [255, 216, 120, 255]
            } else {
                [255, 146, 32, 255]
            };
            push_screen_square(frame, vertex.position, 5.0, [26, 18, 10, 220]);
            push_screen_square(frame, vertex.position, 3.4, fill);
        }
    }

    pub(super) fn append_renderer_owned_gizmo(
        &self,
        scene: &SceneGraph,
        frame: &mut SceneRenderFrame,
    ) {
        if self.edit_mode != NativeViewportEditMode::Object
            || !self.bridge.gizmo().visible
            || self.selected.is_empty()
        {
            return;
        }
        if self.selected.len() > 1 {
            if !self.multi_select_gizmo_enabled {
                return;
            }
            if let Some((origin, scale_ref)) = self.gizmo_anchor(scene) {
                GizmoRenderSpec {
                    mode: self.bridge.gizmo().mode,
                    active_axis: self.bridge.highlighted_gizmo_axis(),
                    active_scale_sign: self.bridge.highlighted_gizmo_scale_sign(),
                    origin,
                    entity_scale: scale_ref,
                    entity_axes: [Vec3::X, Vec3::Y, Vec3::Z],
                    enabled_scale_axes: [true; 3],
                    presentation_scale: self.gizmo_presentation_scale(
                        origin,
                        &frame.view_proj,
                        [frame.width as f32, frame.height as f32],
                    ),
                }
                .append_to(frame);
            }
            return;
        }
        let id = self.selected[0];
        let Some(node) = scene.get(id) else {
            return;
        };
        let world = scene.world_matrix(id);
        let (entity_axes, entity_scale) = raf_render::picking::gizmo_scale_basis(world);
        GizmoRenderSpec {
            mode: self.bridge.gizmo().mode,
            active_axis: self.bridge.highlighted_gizmo_axis(),
            active_scale_sign: self.bridge.highlighted_gizmo_scale_sign(),
            origin: world.col(3).truncate(),
            entity_scale,
            entity_axes,
            enabled_scale_axes: if node.primitive == raf_core::scene::graph::Primitive::Plane {
                [true, false, true]
            } else {
                [true; 3]
            },
            presentation_scale: self.gizmo_presentation_scale(
                world.col(3).truncate(),
                &frame.view_proj,
                [frame.width as f32, frame.height as f32],
            ),
        }
        .append_to(frame);
    }

    /// Organized-building feedback: while a gesture presses against walls the
    /// moving selection gets an orange contact outline so the flush limit is
    /// visible instead of silent.
    pub(super) fn append_collision_contact_outline(
        &self,
        scene: &SceneGraph,
        frame: &mut SceneRenderFrame,
    ) {
        if !self.building_organized || !self.collision_contact || !self.gesture_active() {
            return;
        }
        let Some(gesture) = self.gesture_start.as_ref() else {
            return;
        };
        let mut union: Option<Aabb> = None;
        for mover in &gesture.movers {
            if let Some(bounds) = building_mode::mover_aabb(scene, mover.id) {
                union = Some(match union {
                    Some(current) => current.unite(bounds),
                    None => bounds,
                });
            }
        }
        let Some(bounds) = union else {
            return;
        };
        const CONTACT_COLOR: [u8; 4] = [255, 96, 32, 255];
        let corners = [
            Vec3::new(bounds.min.x, bounds.min.y, bounds.min.z),
            Vec3::new(bounds.max.x, bounds.min.y, bounds.min.z),
            Vec3::new(bounds.max.x, bounds.min.y, bounds.max.z),
            Vec3::new(bounds.min.x, bounds.min.y, bounds.max.z),
            Vec3::new(bounds.min.x, bounds.max.y, bounds.min.z),
            Vec3::new(bounds.max.x, bounds.max.y, bounds.min.z),
            Vec3::new(bounds.max.x, bounds.max.y, bounds.max.z),
            Vec3::new(bounds.min.x, bounds.max.y, bounds.max.z),
        ];
        let edges = [
            (0, 1),
            (1, 2),
            (2, 3),
            (3, 0),
            (4, 5),
            (5, 6),
            (6, 7),
            (7, 4),
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
        ];
        for (start, end) in edges {
            frame.commands.draw_line(
                corners[start],
                corners[end],
                CONTACT_COLOR,
                1.6,
                true,
                -0.98,
            );
        }
    }

    /// World scale that lands the gizmo on a constant on-screen size.
    ///
    /// The old formula compared the orbit distance against a hardcoded `5.0`
    /// reference, so it ignored the real distance to the selected object, the
    /// viewport size and the projection. Measuring pixels-per-world-unit
    /// through the real matrix keeps arrows, rings and their hit geometry
    /// identical in size at any distance.
    /// World point the gizmo is attached to, or `None` when it is not shown.
    pub(super) fn gizmo_origin(&self, scene: &SceneGraph) -> Option<Vec3> {
        if self.edit_mode != NativeViewportEditMode::Object || self.selected.is_empty() {
            return None;
        }
        if self.selected.len() == 1 {
            return scene.get(self.selected[0]).map(|node| node.position);
        }
        if !self.multi_select_gizmo_enabled {
            return None;
        }
        self.gizmo_anchor(scene).map(|(origin, _)| origin)
    }

    /// [`Self::gizmo_presentation_scale`] resolved for the current selection.
    pub(super) fn gizmo_scale_for_scene(
        &self,
        scene: &SceneGraph,
        view_proj: &Mat4,
        size: [f32; 2],
    ) -> f32 {
        match self.gizmo_origin(scene) {
            Some(origin) => self.gizmo_presentation_scale(origin, view_proj, size),
            None => 1.0,
        }
    }

    pub(super) fn gizmo_presentation_scale(
        &self,
        origin: Vec3,
        view_proj: &Mat4,
        size: [f32; 2],
    ) -> f32 {
        let (base_world, target_pixels) = match self.bridge.gizmo().mode {
            GizmoMode::Rotate => (
                raf_render::picking::GIZMO_ROTATION_RADIUS,
                raf_render::picking::GIZMO_TARGET_ROTATE_PIXELS,
            ),
            GizmoMode::Translate => (
                raf_render::picking::GIZMO_LENGTH,
                raf_render::picking::GIZMO_TARGET_TRANSLATE_PIXELS,
            ),
            // Scale handles are positioned by the object itself and their
            // radius is already screen-space, so there is nothing to scale.
            GizmoMode::Scale => return 1.0,
        };
        let pixels_per_unit =
            raf_render::picking::pixels_per_world_unit(view_proj, size[0], size[1], origin);
        if !pixels_per_unit.is_finite() || pixels_per_unit <= f32::EPSILON {
            return 1.0;
        }
        // `gizmo_growth_scale` is the user size multiplier on top of the
        // constant screen size: 0 keeps the standard size, 100 doubles it.
        let growth = 1.0 + self.gizmo_growth_scale.clamp(0.0, 100.0) / 100.0;
        let target = target_pixels * growth;
        (target / (base_world * pixels_per_unit)).clamp(0.02, 60.0)
    }
}
