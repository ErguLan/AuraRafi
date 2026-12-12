//! Day-cycle phases, moon and elevation-based sky resolution.
//!
//! A cycle is a list of authored keyframes (`SkyPhase`) anchored to a time of
//! day. Resolution is driven by the *sun elevation* rather than by the hour,
//! so the same keyframes work with the manual Sun angles and with the world
//! clock: each phase hour maps to a reference elevation through the clock
//! curve, phases are ordered by that elevation, and the current elevation
//! selects a segment whose fields are blended with a smoothstep weight.
//! When the cycle is disabled nothing changes: every authored value in
//! `EnvironmentSettings` keeps its current meaning.
use super::{EnvironmentPropertyKind as Kind, EnvironmentSettings, SunControl};
use glam::{Mat3, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::f32::consts::{PI, TAU};

/// One keyframe of the day cycle. Colors are authored sRGB bytes, like the
/// rest of the environment contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SkyPhase {
    /// Locale key naming the phase (`lighting.cycle_phase_*`).
    pub name_key: String,
    /// Time of day this keyframe anchors to, in hours (0..24).
    pub at_hour: f32,
    pub sun_color: [u8; 3],
    pub sun_intensity: f32,
    pub sky_top_color: [u8; 3],
    pub sky_horizon_color: [u8; 3],
    pub sky_ground_color: [u8; 3],
    pub ambient_color: [u8; 3],
    pub ambient_intensity: f32,
    pub exposure: f32,
    pub haze: f32,
    pub stars_density: f32,
    pub stars_intensity: f32,
}
impl Default for SkyPhase {
    fn default() -> Self {
        Self {
            name_key: "lighting.cycle_phase_day".into(),
            at_hour: 12.0,
            sun_color: [255, 246, 230],
            sun_intensity: 1.1,
            sky_top_color: [70, 130, 205],
            sky_horizon_color: [200, 221, 240],
            sky_ground_color: [90, 100, 115],
            ambient_color: [255, 255, 255],
            ambient_intensity: 0.3,
            exposure: 1.0,
            haze: 0.35,
            stars_density: 0.0,
            stars_intensity: 0.0,
        }
    }
}

/// The four starter keyframes: dawn, day, dusk and night.
pub fn default_cycle_phases() -> Vec<SkyPhase> {
    vec![
        SkyPhase {
            name_key: "lighting.cycle_phase_dawn".into(),
            at_hour: 6.0,
            sun_color: [255, 190, 120],
            sun_intensity: 0.6,
            sky_top_color: [70, 110, 180],
            sky_horizon_color: [255, 180, 110],
            sky_ground_color: [80, 70, 70],
            ambient_color: [255, 210, 170],
            ambient_intensity: 0.35,
            exposure: 1.0,
            haze: 0.5,
            stars_density: 0.0,
            stars_intensity: 0.0,
        },
        SkyPhase::default(),
        SkyPhase {
            name_key: "lighting.cycle_phase_dusk".into(),
            at_hour: 18.0,
            sun_color: [255, 140, 80],
            sun_intensity: 0.9,
            sky_top_color: [40, 60, 120],
            sky_horizon_color: [255, 126, 84],
            sky_ground_color: [74, 48, 54],
            ambient_color: [255, 190, 150],
            ambient_intensity: 0.25,
            exposure: 1.05,
            haze: 0.58,
            stars_density: 0.15,
            stars_intensity: 0.6,
        },
        SkyPhase {
            name_key: "lighting.cycle_phase_night".into(),
            at_hour: 0.0,
            sun_color: [160, 185, 255],
            sun_intensity: 0.0,
            sky_top_color: [4, 8, 24],
            sky_horizon_color: [18, 28, 54],
            sky_ground_color: [6, 8, 14],
            ambient_color: [60, 80, 120],
            ambient_intensity: 0.18,
            exposure: 1.15,
            haze: 0.25,
            stars_density: 0.5,
            stars_intensity: 2.0,
        },
    ]
}

/// Cycle and moon settings. Disabled by default: the authored Sun/Sky values
/// render exactly as before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CycleSettings {
    pub enabled: bool,
    pub phases: Vec<SkyPhase>,
    pub moon_enabled: bool,
    pub moon_color: [u8; 3],
    pub moon_intensity: f32,
    /// Lunar angular diameter in degrees (the Sun diameter is ~0.53).
    pub moon_size_deg: f32,
    /// Inclination of the lunar direction away from the exact antipode of
    /// the Sun, in degrees.
    pub moon_tilt_deg: f32,
}
impl Default for CycleSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            phases: default_cycle_phases(),
            moon_enabled: false,
            moon_color: [203, 216, 255],
            moon_intensity: 0.35,
            moon_size_deg: 0.53,
            moon_tilt_deg: 12.0,
        }
    }
}

/// Blend result for one frame: every field the sky pass needs, already
/// resolved from the phase segment that contains the current elevation.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedSky {
    pub sun_color: [u8; 3],
    pub sun_intensity: f32,
    pub sky_top_color: [u8; 3],
    pub sky_horizon_color: [u8; 3],
    pub sky_ground_color: [u8; 3],
    pub ambient_color: [u8; 3],
    pub ambient_intensity: f32,
    pub exposure: f32,
    pub haze: f32,
    pub stars_density: f32,
    pub stars_intensity: f32,
    /// Index into `CycleSettings::phases` as authored (segment start).
    pub phase_index: usize,
    pub phase_name_key: String,
    /// 0 at solar midnight to 1 at solar noon, from the elevation alone.
    pub day_progress: f32,
    pub is_night: bool,
    pub night_factor: f32,
}

/// Scripting/UI view of the current phase, independent of the blend.
#[derive(Debug, Clone, PartialEq)]
pub struct PhaseInfo {
    pub phase_index: usize,
    pub phase_name_key: String,
    pub day_progress: f32,
    /// Sun elevation in radians (scripting angles are radians).
    pub sun_elevation: f32,
    pub is_night: bool,
    pub night_factor: f32,
}

/// Reference elevation for an hour of day on the clock curve (in clock mode
/// `sun_direction().y == sin((hour/24 - 0.25) * TAU)`).
pub fn clock_elevation_at_hour(hour: f32) -> f32 {
    let phase = (hour.rem_euclid(24.0) / 24.0 - 0.25) * TAU;
    phase.sin().asin()
}

/// 0 in full day, 1 deep in the night; smoothstep between +0.12 and -0.22 rad.
pub fn night_factor(elevation: f32) -> f32 {
    let t = ((0.12 - elevation) / 0.34).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp_color(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let mut out = [0u8; 3];
    for i in 0..3 {
        out[i] = (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    out
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Editable fields of one phase. The catalog kinds are reused so Inspector,
/// Console and scripting validate phase fields with the same rules as
/// top-level properties; paths are `cycle.phases.{index}.{field}`.
#[derive(Debug, Clone, Copy)]
pub struct PhaseFieldDef {
    pub field: &'static str,
    pub label: &'static str,
    pub kind: Kind,
}
pub const PHASE_FIELDS: &[PhaseFieldDef] = &[
    PhaseFieldDef {
        field: "at_hour",
        label: "lighting.cycle_phase_hour",
        kind: Kind::Number {
            min: 0.0,
            max: 24.0,
            display_scale: 1.0,
            step: 0.25,
        },
    },
    PhaseFieldDef {
        field: "sun_intensity",
        label: "lighting.sun_intensity",
        kind: Kind::Number {
            min: 0.0,
            max: 8.0,
            display_scale: 1.0,
            step: 0.05,
        },
    },
    PhaseFieldDef {
        field: "sun_color",
        label: "lighting.sun_color",
        kind: Kind::Color,
    },
    PhaseFieldDef {
        field: "sky_top_color",
        label: "lighting.top_color",
        kind: Kind::Color,
    },
    PhaseFieldDef {
        field: "sky_horizon_color",
        label: "lighting.horizon_color",
        kind: Kind::Color,
    },
    PhaseFieldDef {
        field: "sky_ground_color",
        label: "lighting.ground_color",
        kind: Kind::Color,
    },
    PhaseFieldDef {
        field: "ambient_color",
        label: "lighting.ambient_color",
        kind: Kind::Color,
    },
    PhaseFieldDef {
        field: "ambient_intensity",
        label: "lighting.ambient_intensity",
        kind: Kind::Number {
            min: 0.0,
            max: 2.0,
            display_scale: 1.0,
            step: 0.05,
        },
    },
    PhaseFieldDef {
        field: "exposure",
        label: "lighting.exposure",
        kind: Kind::Number {
            min: 0.1,
            max: 4.0,
            display_scale: 1.0,
            step: 0.05,
        },
    },
    PhaseFieldDef {
        field: "haze",
        label: "lighting.sky_haze",
        kind: Kind::Number {
            min: 0.0,
            max: 1.0,
            display_scale: 1.0,
            step: 0.05,
        },
    },
    PhaseFieldDef {
        field: "stars_density",
        label: "lighting.stars_density",
        kind: Kind::Number {
            min: 0.0,
            max: 1.0,
            display_scale: 1.0,
            step: 0.05,
        },
    },
    PhaseFieldDef {
        field: "stars_intensity",
        label: "lighting.stars_intensity",
        kind: Kind::Number {
            min: 0.0,
            max: 4.0,
            display_scale: 1.0,
            step: 0.1,
        },
    },
];

/// Parse `cycle.phases.{index}.{field}` against `PHASE_FIELDS`.
pub fn parse_phase_path(path: &str) -> Option<(usize, &'static PhaseFieldDef)> {
    let rest = path.strip_prefix("cycle.phases.")?;
    let (index, field) = rest.split_once('.')?;
    let index: usize = index.parse().ok()?;
    let def = PHASE_FIELDS.iter().find(|def| def.field == field)?;
    Some((index, def))
}

/// Current value of one phase field, for `get_property` and Inspector rows.
pub fn phase_field_value(phases: &[SkyPhase], index: usize, field: &str) -> Option<Value> {
    let phase = phases.get(index)?;
    Some(match field {
        "at_hour" => json!(phase.at_hour),
        "sun_intensity" => json!(phase.sun_intensity),
        "sun_color" => json!(phase.sun_color),
        "sky_top_color" => json!(phase.sky_top_color),
        "sky_horizon_color" => json!(phase.sky_horizon_color),
        "sky_ground_color" => json!(phase.sky_ground_color),
        "ambient_color" => json!(phase.ambient_color),
        "ambient_intensity" => json!(phase.ambient_intensity),
        "exposure" => json!(phase.exposure),
        "haze" => json!(phase.haze),
        "stars_density" => json!(phase.stars_density),
        "stars_intensity" => json!(phase.stars_intensity),
        _ => return None,
    })
}

impl CycleSettings {
    /// Phase indices ordered by reference elevation, then by hour. Dawn and
    /// dusk share an elevation on the clock curve; the hour tie-break keeps
    /// their order stable and the degenerate segment resolves to the first.
    pub fn sorted_phase_indices(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.phases.len()).collect();
        order.sort_by(|&a, &b| {
            let ea = clock_elevation_at_hour(self.phases[a].at_hour);
            let eb = clock_elevation_at_hour(self.phases[b].at_hour);
            ea.partial_cmp(&eb)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    self.phases[a]
                        .at_hour
                        .partial_cmp(&self.phases[b].at_hour)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        order
    }

    /// Segment start for an elevation: the authored index of the phase at or
    /// below the current elevation in elevation order.
    pub fn phase_index_at(&self, elevation: f32) -> usize {
        if self.phases.is_empty() {
            return 0;
        }
        let order = self.sorted_phase_indices();
        let mut current = order[0];
        for &index in &order {
            if clock_elevation_at_hour(self.phases[index].at_hour) <= elevation {
                current = index;
            } else {
                break;
            }
        }
        current
    }

    /// Blend the segment containing `elevation`. `None` when the cycle is
    /// disabled or has no phases, so callers keep the authored values.
    pub fn resolved_at(&self, elevation: f32) -> Option<ResolvedSky> {
        if !self.enabled || self.phases.is_empty() {
            return None;
        }
        let order = self.sorted_phase_indices();
        let elevations: Vec<f32> = order
            .iter()
            .map(|&i| clock_elevation_at_hour(self.phases[i].at_hour))
            .collect();
        let (from, to, weight) = if elevation <= elevations[0] {
            (order[0], order[0], 0.0)
        } else if elevation >= *elevations.last().unwrap() {
            let last = *order.last().unwrap();
            (last, last, 0.0)
        } else {
            let mut segment = (order[0], order[0], 0.0f32);
            for window in order.windows(2) {
                let (a, b) = (window[0], window[1]);
                let (ea, eb) = (
                    clock_elevation_at_hour(self.phases[a].at_hour),
                    clock_elevation_at_hour(self.phases[b].at_hour),
                );
                if elevation >= ea && elevation <= eb {
                    let span = eb - ea;
                    let raw = if span.abs() < 1e-4 {
                        0.0
                    } else {
                        (elevation - ea) / span
                    };
                    segment = (a, b, smoothstep(raw));
                    break;
                }
            }
            segment
        };
        self.blend(from, to, weight, elevation)
    }

    // The same solar elevation occurs twice a day. Clock keys form a circular
    // timeline, so 18:00 can have different colors from 06:00.
    fn clock_segment(&self, hour: f32) -> (usize, usize, f32) {
        let mut before = (0, f32::INFINITY);
        let mut after = (0, f32::INFINITY);
        for (i, phase) in self.phases.iter().enumerate() {
            let elapsed = (hour - phase.at_hour).rem_euclid(24.0);
            let remaining = (phase.at_hour - hour).rem_euclid(24.0);
            if elapsed < before.1 {
                before = (i, elapsed);
            }
            if remaining < after.1 {
                after = (i, remaining);
            }
        }
        let span = before.1 + after.1;
        let weight = if span > 0.0 {
            smoothstep(before.1 / span)
        } else {
            0.0
        };
        (before.0, after.0, weight)
    }

    fn blend(&self, from: usize, to: usize, weight: f32, elevation: f32) -> Option<ResolvedSky> {
        let (a, b) = (self.phases.get(from)?, self.phases.get(to)?);
        let night = night_factor(elevation);
        Some(ResolvedSky {
            sun_color: lerp_color(a.sun_color, b.sun_color, weight),
            sun_intensity: lerp(a.sun_intensity, b.sun_intensity, weight),
            sky_top_color: lerp_color(a.sky_top_color, b.sky_top_color, weight),
            sky_horizon_color: lerp_color(a.sky_horizon_color, b.sky_horizon_color, weight),
            sky_ground_color: lerp_color(a.sky_ground_color, b.sky_ground_color, weight),
            ambient_color: lerp_color(a.ambient_color, b.ambient_color, weight),
            ambient_intensity: lerp(a.ambient_intensity, b.ambient_intensity, weight),
            exposure: lerp(a.exposure, b.exposure, weight),
            haze: lerp(a.haze, b.haze, weight),
            stars_density: lerp(a.stars_density, b.stars_density, weight),
            stars_intensity: lerp(a.stars_intensity, b.stars_intensity, weight),
            phase_index: from,
            phase_name_key: a.name_key.clone(),
            day_progress: ((elevation + std::f32::consts::FRAC_PI_2) / PI).clamp(0.0, 1.0),
            is_night: night > 0.5,
            night_factor: night,
        })
    }

    /// Phase view for scripting/UI. Resolved even when disabled (the blend
    /// is informational only in that case); `hour` only feeds day progress
    /// in clock mode, callers without a clock pass the elevation-derived hour.
    pub fn phase_info(&self, hour: f32, elevation: f32) -> PhaseInfo {
        let index = self.clock_segment(hour).0;
        let night = night_factor(elevation);
        PhaseInfo {
            phase_index: index,
            phase_name_key: self
                .phases
                .get(index)
                .map(|phase| phase.name_key.clone())
                .unwrap_or_default(),
            day_progress: (hour.rem_euclid(24.0) / 24.0).clamp(0.0, 1.0),
            sun_elevation: elevation,
            is_night: night > 0.5,
            night_factor: night,
        }
    }

    /// Lunar direction: the antipode of the Sun, inclined by `moon_tilt_deg`
    /// around the horizontal axis perpendicular to it.
    pub fn moon_direction(&self, sun_direction: Vec3) -> Vec3 {
        let base = -sun_direction;
        if !self.moon_tilt_deg.is_finite() || self.moon_tilt_deg == 0.0 {
            return base.normalize_or_zero();
        }
        let axis = base.cross(Vec3::Y);
        let axis = if axis.length_squared() < 1e-8 {
            Vec3::X
        } else {
            axis.normalize()
        };
        (Mat3::from_axis_angle(axis, self.moon_tilt_deg.to_radians()) * base).normalize_or_zero()
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.phases.len() > 16 || (self.enabled && self.phases.is_empty()) {
            return Err("Active sky cycles require 1 to 16 phases".into());
        }
        for (index, phase) in self.phases.iter().enumerate() {
            if !phase.at_hour.is_finite() || !(0.0..=24.0).contains(&phase.at_hour) {
                return Err(format!("cycle.phases.{index}.at_hour outside 0..24"));
            }
            for (field, value) in [
                ("sun_intensity", phase.sun_intensity),
                ("ambient_intensity", phase.ambient_intensity),
                ("exposure", phase.exposure),
                ("haze", phase.haze),
                ("stars_density", phase.stars_density),
                ("stars_intensity", phase.stars_intensity),
            ] {
                if !value.is_finite() || value < 0.0 {
                    return Err(format!("cycle.phases.{index}.{field} must be finite"));
                }
            }
            if !(0.1..=4.0).contains(&phase.exposure) {
                return Err(format!("cycle.phases.{index}.exposure outside 0.1..4"));
            }
        }
        for (field, value, min, max) in [
            ("moon_intensity", self.moon_intensity, 0.0, 4.0),
            ("moon_size_deg", self.moon_size_deg, 0.0, 10.0),
            ("moon_tilt_deg", self.moon_tilt_deg, -90.0, 90.0),
        ] {
            if !value.is_finite() || value < min || value > max {
                return Err(format!("cycle.{field} outside allowed range"));
            }
        }
        Ok(())
    }

    /// Insert a copy of phase `index` right after it. Returns false when the
    /// index is out of range. Place the new key halfway to the next hour.
    pub fn duplicate_phase(&mut self, index: usize) -> bool {
        if self.phases.len() >= 16 {
            return false;
        }
        let Some(mut phase) = self.phases.get(index).cloned() else {
            return false;
        };
        let span = self
            .phases
            .iter()
            .map(|other| (other.at_hour - phase.at_hour).rem_euclid(24.0))
            .filter(|d| *d > 0.0)
            .fold(24.0_f32, f32::min);
        phase.at_hour = (phase.at_hour + span * 0.5).rem_euclid(24.0);
        self.phases.insert(index + 1, phase);
        true
    }

    /// Remove phase `index`. The last remaining phase is never removed.
    pub fn remove_phase(&mut self, index: usize) -> bool {
        if self.phases.len() <= 1 || index >= self.phases.len() {
            return false;
        }
        self.phases.remove(index);
        true
    }
}

impl EnvironmentSettings {
    /// Elevation-driven cycle resolution used by the sky frame. `None` when
    /// the cycle is disabled: authored Sun/Sky/ambient values then stand.
    pub fn resolved_environment(&self, elevation: f32) -> Option<ResolvedSky> {
        if !self.cycle.enabled {
            return None;
        }
        if self.sun.control == SunControl::Clock {
            let hour = self.clock.time_seconds / 3600.0;
            let (from, to, weight) = self.cycle.clock_segment(hour);
            let mut resolved = self.cycle.blend(from, to, weight, elevation)?;
            resolved.day_progress = hour.rem_euclid(24.0) / 24.0;
            Some(resolved)
        } else {
            self.cycle.resolved_at(elevation)
        }
    }

    /// Lunar direction for the current Sun direction (see `CycleSettings`).
    pub fn moon_direction(&self) -> Vec3 {
        self.cycle.moon_direction(self.sun_direction())
    }

    /// Current phase for scripting. In clock mode the hour comes from the
    /// world clock; with manual angles it is derived from the elevation
    /// (noon-centred approximation) because no hour exists.
    pub fn cycle_phase_info(&self) -> PhaseInfo {
        let elevation = self.sun_direction().y.clamp(-1.0, 1.0).asin();
        let hour = if self.sun.control == SunControl::Clock {
            self.clock.time_seconds / 3600.0
        } else {
            6.0 + elevation.to_degrees() / 15.0
        };
        let mut info = self.cycle.phase_info(hour, elevation);
        if self.sun.control != SunControl::Clock {
            info.phase_index = self.cycle.phase_index_at(elevation);
            info.phase_name_key = self
                .cycle
                .phases
                .get(info.phase_index)
                .map(|p| p.name_key.clone())
                .unwrap_or_default();
        }
        info
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lighting_cycle_distinguishes_morning_evening_and_midnight() {
        let mut env = EnvironmentSettings::default();
        env.sun.control = SunControl::Clock;
        env.cycle.enabled = true;
        for (hour, index) in [(6., 0), (12., 1), (18., 2), (24., 3)] {
            env.clock.time_seconds = hour * 3600.;
            let resolved = env
                .resolved_environment(env.sun_direction().y.asin())
                .unwrap();
            assert_eq!(resolved.phase_index, index);
            assert_eq!(env.cycle_phase_info().phase_index, index);
            assert_eq!(
                resolved.sky_top_color,
                env.cycle.phases[index].sky_top_color
            );
        }
        env.clock.time_seconds = 21. * 3600.;
        assert_eq!(
            env.resolved_environment(-0.8).unwrap().sky_top_color,
            [22, 34, 72]
        );
        assert!(env.cycle.duplicate_phase(2));
        assert_eq!(env.cycle.phases[3].at_hour, 21.);
    }

    #[test]
    fn lighting_cycle_presets_start_at_distinct_times() {
        for (id, night) in [("day_cycle", false), ("night_cycle", true)] {
            let env = &crate::environment::environment_presets()
                .iter()
                .find(|p| p.id == id)
                .unwrap()
                .settings;
            assert_eq!(env.cycle_phase_info().is_night, night);
            assert_ne!(env.advanced(1.).clock.time_seconds, env.clock.time_seconds);
        }
    }
}
