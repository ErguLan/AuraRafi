//! Region authoring draft for the Terrain workspace.
//!
//! The terrain domain owns the confirmed region model: bounds, shape, records
//! and their pages. The editor keeps only an unconfirmed draft so the author
//! (or an Agent running the CLI) can type the bounds before the backend
//! applies them.

use raf_core::terrain::{TerrainRegionBounds, TerrainRegionShape};

/// Shape used to cut a terrain region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerrainRegionShapeKind {
    Rectangle,
    Polygon,
    Lasso,
}

impl Default for TerrainRegionShapeKind {
    fn default() -> Self {
        Self::Rectangle
    }
}

impl TerrainRegionShapeKind {
    pub const ALL: [Self; 3] = [Self::Rectangle, Self::Polygon, Self::Lasso];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Rectangle => "rectangle",
            Self::Polygon => "polygon",
            Self::Lasso => "lasso",
        }
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Rectangle => "terrain.region.shape.rectangle",
            Self::Polygon => "terrain.region.shape.polygon",
            Self::Lasso => "terrain.region.shape.lasso",
        }
    }

    pub const fn command(self) -> &'static str {
        match self {
            Self::Rectangle => "terrain.panel.region.shape.rectangle",
            Self::Polygon => "terrain.panel.region.shape.polygon",
            Self::Lasso => "terrain.panel.region.shape.lasso",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        let normalized = slug.trim().to_ascii_lowercase();
        Self::ALL
            .iter()
            .copied()
            .find(|shape| shape.slug() == normalized)
    }

    /// Builds the domain shape for this kind.
    pub fn to_domain(self, points: Vec<[f32; 2]>) -> TerrainRegionShape {
        match self {
            Self::Rectangle => TerrainRegionShape::Rect,
            Self::Polygon => TerrainRegionShape::Polygon { points },
            Self::Lasso => TerrainRegionShape::Lasso { points },
        }
    }
}

/// One terrain-local point captured over the terrain.
///
/// `y` is the authored surface height reported by `terrain.raycast`; the
/// backend only needs `x`/`z`, but the viewport overlay uses `y` to draw the
/// vertex on the real surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainPolygonPoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl TerrainPolygonPoint {
    pub fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    pub fn to_xz(self) -> [f32; 2] {
        [self.x, self.z]
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

/// Unconfirmed region draft owned by the editor.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainRegionDraft {
    shape: TerrainRegionShapeKind,
    bounds: TerrainRegionBounds,
    points: Vec<TerrainPolygonPoint>,
    submitted: bool,
}

impl Default for TerrainRegionDraft {
    fn default() -> Self {
        Self {
            shape: TerrainRegionShapeKind::Rectangle,
            bounds: TerrainRegionBounds::default(),
            points: Vec::new(),
            submitted: false,
        }
    }
}

impl TerrainRegionDraft {
    /// Builds a draft from the editor panel state.
    pub fn new(shape: TerrainRegionShapeKind, bounds: TerrainRegionBounds) -> Self {
        Self {
            shape,
            bounds,
            points: Vec::new(),
            submitted: false,
        }
    }

    pub fn shape(&self) -> TerrainRegionShapeKind {
        self.shape
    }

    /// Switching between a rectangle and a captured polygon drops the points:
    /// a rectangle split never consumes a stale polyline.
    pub fn set_shape(&mut self, shape: TerrainRegionShapeKind) -> bool {
        if self.shape == shape {
            return false;
        }
        self.shape = shape;
        self.points.clear();
        self.submitted = false;
        true
    }

    pub fn bounds(&self) -> &TerrainRegionBounds {
        &self.bounds
    }

    pub fn set_bounds(&mut self, bounds: TerrainRegionBounds) -> bool {
        if self.bounds == bounds {
            return false;
        }
        self.bounds = bounds;
        self.submitted = false;
        true
    }

    pub fn points(&self) -> &[TerrainPolygonPoint] {
        &self.points
    }

    /// Region-local `[x,z]` pairs expected by `terrain.region.split`.
    pub fn points_xz(&self) -> Vec<[f32; 2]> {
        self.points.iter().map(|point| point.to_xz()).collect()
    }

    /// Adds one picked point. Repeated picks of the same sample are ignored so
    /// a double click never creates a degenerate polygon.
    pub fn push_point(&mut self, point: TerrainPolygonPoint) -> bool {
        if !point.is_finite() {
            return false;
        }
        if let Some(previous) = self.points.last() {
            let dx = previous.x - point.x;
            let dz = previous.z - point.z;
            if (dx * dx + dz * dz).sqrt() <= f32::EPSILON * 64.0 {
                return false;
            }
        }
        self.points.push(point);
        self.submitted = false;
        true
    }

    pub fn pop_point(&mut self) -> Option<TerrainPolygonPoint> {
        self.submitted = false;
        self.points.pop()
    }

    /// Clears the captured polyline and returns true when something changed.
    pub fn clear_points(&mut self) -> bool {
        if self.points.is_empty() {
            return false;
        }
        self.points.clear();
        self.submitted = false;
        true
    }

    pub fn is_capture_shape(&self) -> bool {
        matches!(
            self.shape,
            TerrainRegionShapeKind::Polygon | TerrainRegionShapeKind::Lasso
        )
    }

    /// True when the captured polyline has enough vertices for a split.
    pub fn can_split_with_points(&self) -> bool {
        self.is_capture_shape() && self.points.len() >= 3
    }

    pub fn submitted(&self) -> bool {
        self.submitted
    }

    pub fn mark_submitted(&mut self) {
        self.submitted = true;
    }

    /// True when the draft can be sent to the backend.
    pub fn is_sendable(&self) -> bool {
        if self.is_capture_shape() {
            return self.can_split_with_points();
        }
        self.bounds.is_finite()
            && self.bounds.is_ordered()
            && self.bounds.width() > 0.0
            && self.bounds.height() > 0.0
    }

    /// Snaps the draft bounds to a grid step, in meters.
    pub fn snapped(&self, step_m: f32) -> TerrainRegionBounds {
        self.bounds.snapped(step_m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn degenerate_bounds_are_not_sendable() {
        let draft = TerrainRegionDraft::default();
        assert!(!draft.is_sendable());
    }

    #[test]
    fn shape_kinds_map_to_the_domain_shapes() {
        assert_eq!(
            TerrainRegionShapeKind::Rectangle.to_domain(Vec::new()),
            TerrainRegionShape::Rect
        );
        assert!(matches!(
            TerrainRegionShapeKind::Polygon.to_domain(vec![[0.0, 0.0]]),
            TerrainRegionShape::Polygon { .. }
        ));
    }

    #[test]
    fn captured_points_are_sent_as_region_local_pairs() {
        let mut draft = TerrainRegionDraft::new(
            TerrainRegionShapeKind::Polygon,
            TerrainRegionBounds::new(0.0, 0.0, 32.0, 32.0),
        );
        assert!(!draft.can_split_with_points());
        assert!(draft.push_point(TerrainPolygonPoint::new(2.0, 1.0, 3.0)));
        assert!(!draft.push_point(TerrainPolygonPoint::new(2.0, 1.0, 3.0)));
        assert!(draft.push_point(TerrainPolygonPoint::new(12.0, 1.0, 3.0)));
        assert!(draft.push_point(TerrainPolygonPoint::new(12.0, 1.0, 13.0)));
        assert!(draft.can_split_with_points());
        assert_eq!(
            draft.points_xz(),
            vec![[2.0, 3.0], [12.0, 3.0], [12.0, 13.0]]
        );
        assert_eq!(draft.pop_point().map(|point| point.z), Some(13.0));
        assert!(draft.clear_points());
        assert!(draft.points().is_empty());
    }

    #[test]
    fn switching_shape_clears_the_captured_polyline() {
        let mut draft = TerrainRegionDraft::new(
            TerrainRegionShapeKind::Lasso,
            TerrainRegionBounds::new(0.0, 0.0, 32.0, 32.0),
        );
        draft.push_point(TerrainPolygonPoint::new(1.0, 0.0, 1.0));
        assert!(draft.set_shape(TerrainRegionShapeKind::Rectangle));
        assert!(draft.points().is_empty());
        assert!(!draft.is_capture_shape());
    }
}
