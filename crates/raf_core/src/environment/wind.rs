use glam::Vec3;
use serde::{Deserialize, Serialize};

pub const MAX_WIND_AREA_M2: f32 = 1000.0;
pub const MAX_WIND_SPEED_MPS: f32 = 100.0;
pub const MAX_WIND_GUST_HZ: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WindSettings {
    pub enabled: bool,
    /// Clockwise from +Z toward +X, pointing where the air moves.
    pub direction_deg: f32,
    pub elevation_deg: f32,
    pub speed_mps: f32,
    pub gust_mps: f32,
    pub gust_hz: f32,
    pub affects_physics: bool,
}

impl Default for WindSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            direction_deg: 90.0,
            elevation_deg: 0.0,
            speed_mps: 6.0,
            gust_mps: 0.0,
            gust_hz: 0.2,
            affects_physics: true,
        }
    }
}

impl WindSettings {
    pub fn direction(self) -> Vec3 {
        let (azimuth_sin, azimuth_cos) = self.direction_deg.to_radians().sin_cos();
        let (elevation_sin, elevation_cos) = self.elevation_deg.to_radians().sin_cos();
        Vec3::new(
            azimuth_sin * elevation_cos,
            elevation_sin,
            azimuth_cos * elevation_cos,
        )
    }

    /// Shared world-space air velocity. Callers pass simulation time in seconds.
    pub fn velocity_at(self, position: Vec3, seconds: f64) -> Vec3 {
        if !self.enabled || !position.is_finite() || !seconds.is_finite() {
            return Vec3::ZERO;
        }
        let direction = self.direction();
        let gust = if self.gust_mps > 0.0 && self.gust_hz > 0.0 {
            const GUST_WAVELENGTH_M: f64 = 24.0;
            let distance = position.as_dvec3().dot(direction.as_dvec3());
            let cycle =
                (seconds * f64::from(self.gust_hz) - distance / GUST_WAVELENGTH_M).rem_euclid(1.0);
            self.gust_mps * (0.5 + 0.5 * (cycle * std::f64::consts::TAU).sin() as f32)
        } else {
            0.0
        };
        direction * (self.speed_mps + gust)
    }
}
