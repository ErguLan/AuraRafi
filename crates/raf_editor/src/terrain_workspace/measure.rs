//! Measurement state for the Terrain Measure tool.
//!
//! The editor stores only the points returned by `terrain.raycast`. Distance,
//! delta and coordinates are derived from those two authoritative hits; the
//! workspace never invents a surface position when the ray misses.

/// One terrain-local hit returned by `terrain.raycast`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainMeasurePoint {
    /// Terrain-local `[x, y, z]` hit position.
    pub local: [f32; 3],
}

impl TerrainMeasurePoint {
    pub fn new(local: [f32; 3]) -> Self {
        Self { local }
    }

    pub fn is_finite(self) -> bool {
        self.local.iter().all(|value| value.is_finite())
    }
}

/// Derived measurement between the two picked points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainMeasureReport {
    pub distance_m: f32,
    pub delta_m: [f32; 3],
}

impl TerrainMeasureReport {
    pub fn between(first: TerrainMeasurePoint, second: TerrainMeasurePoint) -> Self {
        let delta = [
            second.local[0] - first.local[0],
            second.local[1] - first.local[1],
            second.local[2] - first.local[2],
        ];
        Self {
            distance_m: (delta[0] * delta[0]
                + delta[1] * delta[1]
                + delta[2] * delta[2])
                .sqrt(),
            delta_m: delta,
        }
    }
}

/// Editor-side state of the Measure tool.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TerrainMeasureState {
    points: Vec<TerrainMeasurePoint>,
    error: Option<String>,
}

impl TerrainMeasureState {
    /// Largest number of points kept: a measurement is a pair.
    pub const CAPACITY: usize = 2;

    pub fn points(&self) -> &[TerrainMeasurePoint] {
        &self.points
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn is_complete(&self) -> bool {
        self.points.len() >= Self::CAPACITY
    }

    /// Adds one real terrain hit.
    ///
    /// A third pick starts a new measurement instead of extending the old one,
    /// so the author can keep measuring without clearing first.
    pub fn push_point(&mut self, point: TerrainMeasurePoint) -> bool {
        if !point.is_finite() {
            return false;
        }
        if self.points.len() >= Self::CAPACITY {
            self.points.clear();
        }
        self.points.push(point);
        self.error = None;
        true
    }

    pub fn clear(&mut self) -> bool {
        let changed = !self.points.is_empty() || self.error.is_some();
        self.points.clear();
        self.error = None;
        changed
    }

    pub fn set_error(&mut self, error: impl Into<String>) -> bool {
        let error = error.into();
        if self.error.as_deref() == Some(error.as_str()) {
            return false;
        }
        self.error = Some(error);
        true
    }

    pub fn clear_error(&mut self) -> bool {
        self.error.take().is_some()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn report(&self) -> Option<TerrainMeasureReport> {
        match self.points.as_slice() {
            [first, second, ..] => Some(TerrainMeasureReport::between(*first, *second)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_third_pick_starts_a_new_measurement() {
        let mut measure = TerrainMeasureState::default();
        assert!(measure.push_point(TerrainMeasurePoint::new([0.0, 1.0, 0.0])));
        assert!(measure.push_point(TerrainMeasurePoint::new([3.0, 1.0, 4.0])));
        let report = measure.report().expect("a complete pair");
        assert!((report.distance_m - 5.0).abs() < 1e-4);
        assert_eq!(report.delta_m, [3.0, 0.0, 4.0]);
        assert!(measure.push_point(TerrainMeasurePoint::new([8.0, 2.0, 0.0])));
        assert_eq!(measure.points().len(), 1);
        assert!(measure.report().is_none());
        assert!(measure.clear());
        assert!(measure.is_empty());
    }
}
