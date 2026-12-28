use super::*;

impl NativeGameViewportController {
    /// Applies engine-wide viewport preferences to the live native controller.
    /// The settings surface owns the draft, while this controller owns the
    /// values consumed by camera and gizmo input, so they must be synchronized
    /// explicitly before processing a frame.
    pub fn apply_engine_settings(&mut self, settings: &EngineSettings) {
        self.grid_visible = settings.grid_visible;
        self.snap_to_grid = settings.snap_to_grid;
        self.grid_spacing = settings.grid_size.clamp(0.1, 10.0);
        self.grid_load_distance = settings.grid_load_distance.clamp(0.0, 500.0);
        self.show_labels = settings.show_viewport_labels;
        self.render_style = NativeViewportRenderStyle::Solid;
        self.solid_show_surface_edges = settings.solid_show_surface_edges;
        self.solid_xray_mode = settings.solid_xray_mode;
        self.solid_face_tonality = settings.solid_face_tonality;
        self.render_config = RenderConfig::editor_lightweight();
        self.invert_mouse_x = settings.invert_mouse_x;
        self.invert_mouse_y = settings.invert_mouse_y;
        self.invert_ws = settings.invert_ws;
        self.focus_lock_enabled = settings.focus_lock_enabled;
        self.wasd_speed = settings.wasd_speed.clamp(0.05, 5.0);
        self.move_sensitivity = settings.move_gizmo_sensitivity.clamp(0.25, 4.0);
        self.rotate_sensitivity = settings.rotate_gizmo_sensitivity.clamp(0.25, 4.0);
        self.scale_sensitivity = settings.scale_gizmo_sensitivity.clamp(0.25, 4.0);
        self.uniform_scale_by_default = settings.uniform_scale_by_default;
        self.multi_select_gizmo_enabled = settings.multi_select_gizmo_enabled;
        self.gizmo_growth_scale = settings.gizmo_growth_scale.clamp(0.0, 100.0);
        self.particle_preview = settings.particle_preview.clone();
        self.texture_quality = settings.texture_quality;
        self.scene_packet_reuse = settings.scene_packet_reuse;
    }

    /// Applies project-local runtime/render policy after the global engine
    /// preferences. Keeping this merge here makes Project Settings affect the
    /// same viewport path that already consumes the engine settings instead
    /// of leaving the controls as persisted-but-inert metadata.
    pub fn apply_project_settings(&mut self, settings: &ProjectSettings) {
        self.building_organized =
            settings.building_style == raf_core::project::BuildingStyle::Organized;
        self.building_snap_step = settings.building_snap_step.clamp(0.5, 2.0);

        // The editor intentionally stays on one lightweight profile during
        // renderer stabilization. Project presets remain persisted for future
        // runtime use but do not switch viewport behavior yet.
        self.render_config = RenderConfig::editor_lightweight();
        self.geometry_detail = settings.geometry_detail;
        self.world_stream_config = WorldStreamConfig::from_project_settings(settings);
    }
}
