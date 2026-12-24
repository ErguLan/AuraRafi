//! Road splines with centripetal Catmull-Rom sampling, arc-length lookups,
//! and terrain carving influence. No scene or runtime integration lives here.

use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// Maximum control points per spline.
pub const TERRAIN_MAX_ROAD_POINTS: usize = 4096;
/// Maximum arc-length samples generated for one spline.
pub const TERRAIN_MAX_ROAD_SAMPLES: usize = 262_144;
/// Maximum sample step used by the arc-length table builder.
pub const TERRAIN_MAX_ROAD_SAMPLE_STEP_M: f32 = 64.0;
/// Minimum sample step used by the arc-length table builder.
pub const TERRAIN_MIN_ROAD_SAMPLE_STEP_M: f32 = 0.05;
/// Maximum vertical carve depth supported by one road.
pub const TERRAIN_MAX_ROAD_CARVE_DEPTH_M: f32 = 1024.0;
/// Highest accepted road priority. The underlying field is `u16`; this bound
/// keeps authoring and future network budgets predictable.
pub const TERRAIN_MAX_ROAD_PRIORITY: u16 = 1024;

/// Serializable road centerline and carve settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoadSpline {
    /// Centerline control points on XZ. Consecutive duplicates are ignored.
    pub points: Vec<[f32; 2]>,
    /// Full paved width, in meters.
    pub width_m: f32,
    /// Smooth falloff outside the paved width, in meters.
    pub shoulder_m: f32,
    /// Higher priority roads win where carve regions overlap.
    pub priority: u16,
    /// Arc-length sampling step, in meters.
    pub sample_step_m: f32,
    /// Vertical depth removed at full carve weight, in meters.
    pub carve_depth_m: f32,
}

impl Default for RoadSpline {
    fn default() -> Self {
        Self {
            points: Vec::new(),
            width_m: 6.0,
            shoulder_m: 2.0,
            priority: 0,
            sample_step_m: 1.0,
            carve_depth_m: 2.0,
        }
    }
}

impl RoadSpline {
    /// Validate finite bounds and bounded dimensions before baking.
    pub fn validate(&self) -> Result<(), RoadError> {
        if self.points.len() < 2 {
            return Err(RoadError::Invalid(
                "Road spline needs at least two control points.".to_string(),
            ));
        }
        if self.points.len() > TERRAIN_MAX_ROAD_POINTS {
            return Err(RoadError::Invalid(format!(
                "Road spline exceeds {TERRAIN_MAX_ROAD_POINTS} control points."
            )));
        }
        for (index, point) in self.points.iter().enumerate() {
            if !point[0].is_finite()
                || !point[1].is_finite()
                || point[0].abs() > 1_000_000.0
                || point[1].abs() > 1_000_000.0
            {
                return Err(RoadError::Invalid(format!(
                    "Road point {index} must be finite and within ±1,000,000 m."
                )));
            }
        }
        if !self.width_m.is_finite() || !(0.1..=512.0).contains(&self.width_m) {
            return Err(RoadError::Invalid(
                "Road width_m must be finite and within 0.1..=512.".to_string(),
            ));
        }
        if !self.shoulder_m.is_finite() || !(0.0..=512.0).contains(&self.shoulder_m) {
            return Err(RoadError::Invalid(
                "Road shoulder_m must be finite and within 0.0..=512.".to_string(),
            ));
        }
        if !self.sample_step_m.is_finite()
            || !(TERRAIN_MIN_ROAD_SAMPLE_STEP_M..=TERRAIN_MAX_ROAD_SAMPLE_STEP_M)
                .contains(&self.sample_step_m)
        {
            return Err(RoadError::Invalid(format!(
                "Road sample_step_m must be within {TERRAIN_MIN_ROAD_SAMPLE_STEP_M}..={TERRAIN_MAX_ROAD_SAMPLE_STEP_M}."
            )));
        }
        if !self.carve_depth_m.is_finite()
            || !(0.0..=TERRAIN_MAX_ROAD_CARVE_DEPTH_M).contains(&self.carve_depth_m)
        {
            return Err(RoadError::Invalid(format!(
                "Road carve_depth_m must be finite and within 0.0..={TERRAIN_MAX_ROAD_CARVE_DEPTH_M}."
            )));
        }
        if self.priority > TERRAIN_MAX_ROAD_PRIORITY {
            return Err(RoadError::Invalid(format!(
                "Road priority exceeds {TERRAIN_MAX_ROAD_PRIORITY}."
            )));
        }
        let points = dedupe_points(&self.points);
        let mut estimated_samples = 1usize;
        for pair in points.windows(2) {
            let subdivisions = ((distance(pair[0], pair[1]) * 1.25) / self.sample_step_m)
                .ceil()
                .max(1.0) as usize;
            estimated_samples = estimated_samples.saturating_add(subdivisions + 1);
            if estimated_samples > TERRAIN_MAX_ROAD_SAMPLES {
                return Err(RoadError::Invalid(format!(
                    "Road spline would exceed {TERRAIN_MAX_ROAD_SAMPLES} arc-length samples; increase sample_step_m."
                )));
            }
        }
        Ok(())
    }

    /// Build the sampled centerline and arc-length table.
    pub fn bake(&self) -> Result<RoadPath, RoadError> {
        self.validate()?;
        let table = RoadArcLengthTable::build(self);
        if table.total_length_m <= 1e-3 {
            return Err(RoadError::Invalid(
                "Road spline has zero length after removing duplicate points.".to_string(),
            ));
        }
        if table.total_length_m > 1_000_000.0 {
            return Err(RoadError::Invalid(
                "Road spline exceeds the 1,000,000 m length budget.".to_string(),
            ));
        }
        Ok(RoadPath {
            spline: self.clone(),
            table: Arc::new(table),
        })
    }
}

/// Serializable road authored on a scene node.
///
/// The spline points are in the road node's local XZ plane. Runtime resolves
/// the nearest ancestor terrain and transforms the spline into terrain-local
/// coordinates before baking the per-terrain network.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoadComponent {
    pub spline: RoadSpline,
    /// Disabled roads stay serialized but do not carve or render.
    pub enabled: bool,
}

impl Default for RoadComponent {
    fn default() -> Self {
        Self {
            spline: RoadSpline::default(),
            enabled: true,
        }
    }
}

impl RoadComponent {
    pub fn new(spline: RoadSpline) -> Self {
        Self {
            spline,
            enabled: true,
        }
    }

    pub fn validate(&self) -> Result<(), RoadError> {
        self.spline.validate()
    }
}

/// One sampled centerline point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoadSample {
    pub position: [f32; 2],
    /// Normalized XZ direction at this sample.
    pub tangent: [f32; 2],
    pub distance_m: f32,
}

/// Arc-length table for one baked road.
#[derive(Debug, Clone, PartialEq)]
pub struct RoadArcLengthTable {
    samples: Vec<RoadSample>,
    total_length_m: f32,
}

impl RoadArcLengthTable {
    fn build(spline: &RoadSpline) -> Self {
        let points = dedupe_points(&spline.points);
        if points.len() < 2 {
            return Self {
                samples: Vec::new(),
                total_length_m: 0.0,
            };
        }
        let mut padded = Vec::with_capacity(points.len() + 2);
        padded.push(points[0]);
        padded.extend_from_slice(&points);
        padded.push(*points.last().unwrap_or(&points[0]));

        let mut raw_points: Vec<[f32; 2]> = Vec::new();
        for index in 0..points.len() - 1 {
            let p0 = padded[index];
            let p1 = padded[index + 1];
            let p2 = padded[index + 2];
            let p3 = padded[index + 3];
            let chord = distance(p1, p2);
            let estimate = (chord * 1.25).max(spline.sample_step_m);
            let subdivisions = (estimate / spline.sample_step_m).ceil().max(1.0) as usize;
            let subdivisions = subdivisions.min(4096);
            for step in 0..=subdivisions {
                if index > 0 && step == 0 {
                    continue;
                }
                let u = step as f64 / subdivisions as f64;
                let point = catmull_rom_centripetal(p0, p1, p2, p3, u);
                if raw_points
                    .last()
                    .map(|previous| distance(*previous, point) > 1e-4)
                    .unwrap_or(true)
                {
                    raw_points.push(point);
                }
            }
        }
        if raw_points.len() < 2 {
            return Self {
                samples: Vec::new(),
                total_length_m: 0.0,
            };
        }

        let mut cumulative = Vec::with_capacity(raw_points.len());
        let mut total = 0.0f32;
        for (index, point) in raw_points.iter().enumerate() {
            if index > 0 {
                total += distance(raw_points[index - 1], *point);
            }
            cumulative.push(total);
        }
        let samples: Vec<RoadSample> = raw_points
            .iter()
            .enumerate()
            .map(|(index, position)| {
                let previous = raw_points[index.saturating_sub(1)];
                let next = raw_points[(index + 1).min(raw_points.len() - 1)];
                let tangent = normalize2([next[0] - previous[0], next[1] - previous[1]]);
                RoadSample {
                    position: *position,
                    tangent,
                    distance_m: cumulative[index],
                }
            })
            .collect();
        Self {
            total_length_m: total,
            samples,
        }
    }

    pub fn samples(&self) -> &[RoadSample] {
        &self.samples
    }

    pub fn total_length_m(&self) -> f32 {
        self.total_length_m
    }

    /// Interpolated centerline sample at an arc-length distance.
    pub fn sample_at_distance(&self, distance_m: f32) -> Option<RoadSample> {
        if self.samples.is_empty() {
            return None;
        }
        let clamped = distance_m.clamp(0.0, self.total_length_m);
        let upper = self
            .samples
            .partition_point(|sample| sample.distance_m <= clamped);
        if upper == 0 {
            return self.samples.first().copied();
        }
        if upper >= self.samples.len() {
            return self.samples.last().copied();
        }
        let a = self.samples[upper - 1];
        let b = self.samples[upper];
        let span = (b.distance_m - a.distance_m).max(1e-6);
        let t = ((clamped - a.distance_m) / span).clamp(0.0, 1.0);
        let position = [
            a.position[0] + (b.position[0] - a.position[0]) * t,
            a.position[1] + (b.position[1] - a.position[1]) * t,
        ];
        Some(RoadSample {
            position,
            tangent: normalize2([
                a.tangent[0] + (b.tangent[0] - a.tangent[0]) * t,
                a.tangent[1] + (b.tangent[1] - a.tangent[1]) * t,
            ]),
            distance_m: clamped,
        })
    }

    /// Nearest point on the sampled centerline.
    pub fn nearest_point(&self, x: f32, z: f32) -> Option<RoadNearest> {
        if self.samples.len() < 2 {
            return None;
        }
        let mut best: Option<RoadNearest> = None;
        for pair in self.samples.windows(2) {
            let a = pair[0];
            let b = pair[1];
            let ab = [b.position[0] - a.position[0], b.position[1] - a.position[1]];
            let length_squared = ab[0] * ab[0] + ab[1] * ab[1];
            if length_squared <= 1e-12 {
                continue;
            }
            let ap = [x - a.position[0], z - a.position[1]];
            let t = ((ap[0] * ab[0] + ap[1] * ab[1]) / length_squared).clamp(0.0, 1.0);
            let position = [a.position[0] + ab[0] * t, a.position[1] + ab[1] * t];
            let distance = ((x - position[0]).powi(2) + (z - position[1]).powi(2)).sqrt();
            let candidate = RoadNearest {
                distance_m: distance,
                position,
                distance_along_m: a.distance_m + (b.distance_m - a.distance_m) * t,
                tangent: normalize2(ab),
            };
            if best
                .as_ref()
                .map(|current| candidate.distance_m < current.distance_m)
                .unwrap_or(true)
            {
                best = Some(candidate);
            }
        }
        best
    }
}

/// Baked road with an immutable arc-length table.
#[derive(Debug, Clone, PartialEq)]
pub struct RoadPath {
    spline: RoadSpline,
    table: Arc<RoadArcLengthTable>,
}

impl RoadPath {
    pub fn spline(&self) -> &RoadSpline {
        &self.spline
    }

    pub fn table(&self) -> &RoadArcLengthTable {
        &self.table
    }

    pub fn total_length_m(&self) -> f32 {
        self.table.total_length_m
    }

    pub fn sample_at_distance(&self, distance_m: f32) -> Option<RoadSample> {
        self.table.sample_at_distance(distance_m)
    }

    /// Carve influence at a world XZ position, or `None` outside the road and
    /// shoulder.
    pub fn carve_at(&self, x: f32, z: f32) -> Option<RoadCarve> {
        if !x.is_finite() || !z.is_finite() {
            return None;
        }
        let nearest = self.table.nearest_point(x, z)?;
        let half_width = self.spline.width_m * 0.5;
        let shoulder = self.spline.shoulder_m;
        let weight = if nearest.distance_m <= half_width {
            1.0
        } else if shoulder > 1e-6 && nearest.distance_m < half_width + shoulder {
            let t = 1.0 - (nearest.distance_m - half_width) / shoulder;
            smoothstep(t.clamp(0.0, 1.0))
        } else {
            return None;
        };
        Some(RoadCarve {
            priority: self.spline.priority,
            weight,
            distance_m: nearest.distance_m,
            depth_m: self.spline.carve_depth_m,
        })
    }
}

/// A carve contribution produced by one or more roads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoadCarve {
    pub priority: u16,
    /// 1 on the paved surface, smoothly falling to 0 at the shoulder edge.
    pub weight: f32,
    pub distance_m: f32,
    /// Depth authored on the winning spline, in meters.
    pub depth_m: f32,
}

/// Nearest-point result used by carving and runtime navigation later.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoadNearest {
    pub distance_m: f32,
    pub position: [f32; 2],
    pub distance_along_m: f32,
    pub tangent: [f32; 2],
}

/// A set of baked roads resolved by priority.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoadNetwork {
    paths: Vec<RoadPath>,
}

impl RoadNetwork {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, spline: &RoadSpline) -> Result<(), RoadError> {
        self.paths.push(spline.bake()?);
        Ok(())
    }

    pub fn add_path(&mut self, path: RoadPath) {
        self.paths.push(path);
    }

    pub fn paths(&self) -> &[RoadPath] {
        &self.paths
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// Inclusive XZ bounds `[min_x, min_z, max_x, max_z]` of every road
    /// centerline, expanded by its full width and shoulder.
    pub fn bounds(&self) -> Option<[f32; 4]> {
        let mut bounds: Option<[f32; 4]> = None;
        for path in &self.paths {
            let margin = path.spline.width_m * 0.5 + path.spline.shoulder_m;
            for sample in path.table.samples() {
                let min_x = sample.position[0] - margin;
                let min_z = sample.position[1] - margin;
                let max_x = sample.position[0] + margin;
                let max_z = sample.position[1] + margin;
                bounds = Some(match bounds {
                    Some(current) => [
                        current[0].min(min_x),
                        current[1].min(min_z),
                        current[2].max(max_x),
                        current[3].max(max_z),
                    ],
                    None => [min_x, min_z, max_x, max_z],
                });
            }
        }
        bounds
    }

    /// Carve influence from the highest-priority overlapping road.
    pub fn carve_at(&self, x: f32, z: f32) -> Option<RoadCarve> {
        let mut best: Option<RoadCarve> = None;
        for path in &self.paths {
            let Some(candidate) = path.carve_at(x, z) else {
                continue;
            };
            let replace = match best {
                None => true,
                Some(current) => {
                    candidate.priority > current.priority
                        || (candidate.priority == current.priority
                            && candidate.weight > current.weight)
                }
            };
            if replace {
                best = Some(candidate);
            }
        }
        best
    }

    /// Apply all roads to a height by subtracting the strongest carve at that
    /// position. The future runtime owns the final blend; this helper documents
    /// the intended contract.
    pub fn apply_to_height(&self, height_m: f32, x: f32, z: f32, depth_m: f32) -> f32 {
        match self.carve_at(x, z) {
            Some(carve) => height_m - depth_m.clamp(0.0, 1024.0) * carve.weight,
            None => height_m,
        }
    }
}

/// Road construction or validation error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoadError {
    Invalid(String),
}

impl fmt::Display for RoadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => write!(formatter, "Invalid road spline: {message}"),
        }
    }
}

impl std::error::Error for RoadError {}

fn dedupe_points(points: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut result: Vec<[f32; 2]> = Vec::with_capacity(points.len());
    for point in points {
        if result
            .last()
            .map(|previous| distance(*previous, *point) > 1e-4)
            .unwrap_or(true)
        {
            result.push(*point);
        }
    }
    result
}

fn catmull_rom_centripetal(
    p0: [f32; 2],
    p1: [f32; 2],
    p2: [f32; 2],
    p3: [f32; 2],
    u: f64,
) -> [f32; 2] {
    let p0 = [p0[0] as f64, p0[1] as f64];
    let p1 = [p1[0] as f64, p1[1] as f64];
    let p2 = [p2[0] as f64, p2[1] as f64];
    let p3 = [p3[0] as f64, p3[1] as f64];
    let t0 = 0.0;
    let t1 = t0 + knot_spacing(dist2(p0, p1));
    let t2 = t1 + knot_spacing(dist2(p1, p2));
    let t3 = t2 + knot_spacing(dist2(p2, p3));
    let t = t1 + (t2 - t1) * u.clamp(0.0, 1.0);

    let a1 = lerp2(
        p0,
        p1,
        (t1 - t) / (t1 - t0).max(1e-12),
        (t - t0) / (t1 - t0).max(1e-12),
    );
    let a2 = lerp2(
        p1,
        p2,
        (t2 - t) / (t2 - t1).max(1e-12),
        (t - t1) / (t2 - t1).max(1e-12),
    );
    let a3 = lerp2(
        p2,
        p3,
        (t3 - t) / (t3 - t2).max(1e-12),
        (t - t2) / (t3 - t2).max(1e-12),
    );
    let b1 = lerp2(
        a1,
        a2,
        (t2 - t) / (t2 - t0).max(1e-12),
        (t - t0) / (t2 - t0).max(1e-12),
    );
    let b2 = lerp2(
        a2,
        a3,
        (t3 - t) / (t3 - t1).max(1e-12),
        (t - t1) / (t3 - t1).max(1e-12),
    );
    let c = lerp2(
        b1,
        b2,
        (t2 - t) / (t2 - t1).max(1e-12),
        (t - t1) / (t2 - t1).max(1e-12),
    );
    [c[0] as f32, c[1] as f32]
}

fn lerp2(a: [f64; 2], b: [f64; 2], wa: f64, wb: f64) -> [f64; 2] {
    [a[0] * wa + b[0] * wb, a[1] * wa + b[1] * wb]
}

fn dist2(a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = b[0] - a[0];
    let dz = b[1] - a[1];
    (dx * dx + dz * dz).sqrt()
}

fn knot_spacing(chord: f64) -> f64 {
    chord.max(1e-4).sqrt().max(0.05)
}

fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = b[0] - a[0];
    let dz = b[1] - a[1];
    (dx * dx + dz * dz).sqrt()
}

fn normalize2(value: [f32; 2]) -> [f32; 2] {
    let length = (value[0] * value[0] + value[1] * value[1]).sqrt();
    if length <= 1e-8 || !length.is_finite() {
        return [0.0, 0.0];
    }
    [value[0] / length, value[1] / length]
}

fn smoothstep(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}
