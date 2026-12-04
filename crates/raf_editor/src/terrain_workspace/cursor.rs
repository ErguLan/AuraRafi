//! Brush cursor projection for the Terrain viewport overlay.
//!
//! The cursor is a screen-space presentation of a real terrain hit: the
//! editor raycasts the terrain preview, projects the hit point and derives the
//! pixel radius from the camera. Nothing here invents a surface position.

use glam::{Mat4, Vec3};

use super::tools::TerrainTool;

/// Number of angular samples used by the projected outer footprint.
pub const TERRAIN_CURSOR_OUTER_SAMPLES: usize = 24;
/// Number of angular samples used by the projected falloff footprint.
pub const TERRAIN_CURSOR_INNER_SAMPLES: usize = 12;

/// Screen-space brush cursor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainBrushCursor {
    /// Viewport-local center, in logical pixels.
    pub center: [f32; 2],
    /// Outer radius of the brush footprint, in logical pixels.
    pub outer_radius_px: f32,
    /// Inner falloff radius, in logical pixels.
    pub inner_radius_px: f32,
    /// Terrain normal at the hit point.
    pub normal: [f32; 3],
    /// Tool that owns the cursor.
    pub tool: TerrainTool,
    /// Brush radius in meters, shown as the cursor label.
    pub radius_m: f32,
    /// True when the hit point was snapped to the grid.
    pub snapped: bool,
    /// Projected outer footprint sampled against the authored surface. The
    /// points follow the real height field instead of a screen-space circle.
    pub outer_footprint: [[f32; 2]; TERRAIN_CURSOR_OUTER_SAMPLES],
    /// Number of valid outer footprint points.
    pub outer_footprint_len: u8,
    /// Projected falloff footprint sampled against the authored surface.
    pub inner_footprint: [[f32; 2]; TERRAIN_CURSOR_INNER_SAMPLES],
    /// Number of valid inner footprint points.
    pub inner_footprint_len: u8,
    /// True when the hit falls outside every editable region.
    pub off_region: bool,
    /// Relief preset armed for the next stamp, when any.
    pub stamp_preset: Option<&'static str>,
}

impl TerrainBrushCursor {
    pub fn new(center: [f32; 2], tool: TerrainTool) -> Self {
        Self {
            center,
            outer_radius_px: 0.0,
            inner_radius_px: 0.0,
            normal: [0.0, 1.0, 0.0],
            tool,
            radius_m: 0.0,
            snapped: false,
            outer_footprint: [[0.0; 2]; TERRAIN_CURSOR_OUTER_SAMPLES],
            outer_footprint_len: 0,
            inner_footprint: [[0.0; 2]; TERRAIN_CURSOR_INNER_SAMPLES],
            inner_footprint_len: 0,
            off_region: false,
            stamp_preset: None,
        }
    }

    /// True when the cursor has enough geometry to be drawn.
    pub fn is_drawable(&self) -> bool {
        self.outer_radius_px > 1.0 && self.center[0].is_finite() && self.center[1].is_finite()
    }

    /// Projected outer footprint, when the surface sampler produced one.
    pub fn outer_footprint(&self) -> &[[f32; 2]] {
        &self.outer_footprint[..usize::from(self.outer_footprint_len)]
    }

    /// Projected falloff footprint, when the surface sampler produced one.
    pub fn inner_footprint(&self) -> &[[f32; 2]] {
        &self.inner_footprint[..usize::from(self.inner_footprint_len)]
    }

    /// True when the cursor carries a surface-following outline.
    pub fn has_surface_footprint(&self) -> bool {
        self.outer_footprint_len >= 3
    }
}

/// Projects a world point into viewport-local pixels.
///
/// Returns `None` when the point is behind the camera or the projection is
/// not finite, so the caller can hide the cursor instead of drawing it in the
/// wrong place.
pub fn project_to_viewport(
    view_projection: Mat4,
    point: Vec3,
    viewport: [f32; 2],
) -> Option<[f32; 2]> {
    let clip = view_projection * point.extend(1.0);
    let w = clip.w;
    if !w.is_finite() || w <= f32::EPSILON {
        return None;
    }
    let ndc_x = clip.x / w;
    let ndc_y = clip.y / w;
    if !ndc_x.is_finite() || !ndc_y.is_finite() {
        return None;
    }
    Some([
        (ndc_x * 0.5 + 0.5) * viewport[0],
        (0.5 - ndc_y * 0.5) * viewport[1],
    ])
}

/// Camera right axis in world space.
pub fn camera_right(position: Vec3, target: Vec3, up: Vec3) -> Vec3 {
    let forward = (target - position).normalize_or_zero();
    let right = forward.cross(up).normalize_or_zero();
    if right == Vec3::ZERO {
        Vec3::X
    } else {
        right
    }
}

/// Pixels covered by one meter at a world point.
pub fn pixels_per_meter(
    view_projection: Mat4,
    point: Vec3,
    right: Vec3,
    viewport: [f32; 2],
) -> Option<f32> {
    let origin = project_to_viewport(view_projection, point, viewport)?;
    let offset = project_to_viewport(view_projection, point + right, viewport)?;
    let dx = offset[0] - origin[0];
    let dy = offset[1] - origin[1];
    let distance = (dx * dx + dy * dy).sqrt();
    if distance.is_finite() && distance > f32::EPSILON {
        Some(distance)
    } else {
        None
    }
}

/// Builds the cursor for a terrain hit.
#[allow(clippy::too_many_arguments)]
pub fn cursor_from_hit(
    view_projection: Mat4,
    viewport: [f32; 2],
    right: Vec3,
    hit_point: Vec3,
    hit_normal: Vec3,
    radius_m: f32,
    tool: TerrainTool,
    snapped: bool,
) -> Option<TerrainBrushCursor> {
    let center = project_to_viewport(view_projection, hit_point, viewport)?;
    let scale = pixels_per_meter(view_projection, hit_point, right, viewport)?;
    let outer = (radius_m * scale).max(1.0);
    let mut cursor = TerrainBrushCursor::new(center, tool);
    cursor.outer_radius_px = outer;
    cursor.inner_radius_px = outer * 0.55;
    cursor.normal = [hit_normal.x, hit_normal.y, hit_normal.z];
    cursor.radius_m = radius_m;
    cursor.snapped = snapped;
    Some(cursor)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn perspective() -> Mat4 {
        Mat4::perspective_rh(60f32.to_radians(), 1.0, 0.1, 1000.0)
            * Mat4::look_at_rh(
                Vec3::new(0.0, 10.0, 10.0),
                Vec3::ZERO,
                Vec3::Y,
            )
    }

    #[test]
    fn projection_maps_the_camera_target_to_the_viewport_center() {
        let viewport = [800.0, 600.0];
        let projected = project_to_viewport(perspective(), Vec3::ZERO, viewport).unwrap();
        assert!((projected[0] - 400.0).abs() < 0.5);
        assert!((projected[1] - 300.0).abs() < 0.5);
    }

    #[test]
    fn points_behind_the_camera_are_rejected() {
        assert!(project_to_viewport(perspective(), Vec3::new(0.0, 10.0, 40.0), [800.0, 600.0]).is_none());
    }

    #[test]
    fn footprint_accessors_only_expose_valid_samples() {
        let mut cursor = TerrainBrushCursor::new([10.0, 10.0], TerrainTool::Raise);
        assert!(!cursor.has_surface_footprint());
        cursor.outer_footprint_len = 3;
        cursor.outer_footprint[0] = [0.0, 0.0];
        cursor.outer_footprint[1] = [1.0, 0.0];
        cursor.outer_footprint[2] = [0.0, 1.0];
        assert!(cursor.has_surface_footprint());
        assert_eq!(cursor.outer_footprint().len(), 3);
        assert!(cursor.inner_footprint().is_empty());
    }

    #[test]
    fn cursor_radius_scales_with_the_brush_size() {
        let viewport = [800.0, 600.0];
        let right = camera_right(Vec3::new(0.0, 10.0, 10.0), Vec3::ZERO, Vec3::Y);
        let small = cursor_from_hit(
            perspective(),
            viewport,
            right,
            Vec3::ZERO,
            Vec3::Y,
            1.0,
            TerrainTool::Raise,
            false,
        )
        .unwrap();
        let large = cursor_from_hit(
            perspective(),
            viewport,
            right,
            Vec3::ZERO,
            Vec3::Y,
            4.0,
            TerrainTool::Raise,
            false,
        )
        .unwrap();
        assert!(large.outer_radius_px > small.outer_radius_px * 3.0);
        assert!(small.is_drawable());
    }
}
