//! Data-driven traffic core: lane graphs, intersections, signals, right of
//! way, car following, lane changes, parking and pedestrian crossings.
//!
//! This module contains no rendering or editor types. The simulation is
//! fixed-step and deterministic; lanes and signals are authored as plain data.

use std::collections::BTreeMap;

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::error::{NavError, NavResult};
use crate::math::{safe_normalize3, xz};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LaneId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct IntersectionId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SignalId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CrossingId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ParkingId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TrafficAgentId(pub u64);

/// Hard authoring budgets. Loaded documents are validated against them so a
/// corrupted file cannot create unbounded traffic collections.
pub const MAX_TRAFFIC_LANES: usize = 256;
pub const MAX_TRAFFIC_INTERSECTIONS: usize = 64;
pub const MAX_TRAFFIC_SIGNALS: usize = 64;
pub const MAX_TRAFFIC_CROSSINGS: usize = 128;
pub const MAX_TRAFFIC_PARKING: usize = 256;
pub const MAX_LANE_POINTS: usize = 128;
pub const MAX_SIGNAL_PHASES: usize = 16;
pub const MAX_SIGNAL_GREEN_LANES: usize = 64;
pub const MIN_LANE_WIDTH: f32 = 0.5;
pub const MAX_LANE_WIDTH: f32 = 20.0;
pub const MIN_LANE_SPEED: f32 = 0.5;
pub const MAX_LANE_SPEED: f32 = 80.0;
pub const MIN_SIGNAL_PHASE_SECONDS: f32 = 0.5;
pub const MAX_SIGNAL_PHASE_SECONDS: f32 = 300.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LaneKind {
    Road,
    Turn,
    Parking,
    Custom(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RightOfWay {
    Priority,
    Yield,
    Stop,
    Signal,
    Uncontrolled,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LaneConnection {
    pub to: LaneId,
    pub intersection: Option<IntersectionId>,
    /// Distance from the lane start where vehicles stop before the connection.
    pub stop_line: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lane {
    pub id: LaneId,
    pub points: Vec<Vec3>,
    pub width: f32,
    pub speed_limit: f32,
    pub kind: LaneKind,
    pub connections: Vec<LaneConnection>,
    pub left_lane: Option<LaneId>,
    pub right_lane: Option<LaneId>,
}

impl Lane {
    pub fn length(&self) -> f32 {
        self.points
            .windows(2)
            .map(|pair| xz(pair[1] - pair[0]).length())
            .sum()
    }

    pub fn direction_at(&self, distance: f32) -> Vec3 {
        let (a, b) = self.segment_at(distance);
        safe_normalize3(Vec3::new(b.x - a.x, 0.0, b.z - a.z))
    }

    pub fn position_at(&self, distance: f32) -> Vec3 {
        if self.points.is_empty() {
            return Vec3::ZERO;
        }
        if self.points.len() == 1 {
            return self.points[0];
        }
        let distance = distance.max(0.0);
        let mut travelled = 0.0;
        for pair in self.points.windows(2) {
            let segment = xz(pair[1] - pair[0]).length();
            if travelled + segment >= distance || segment <= 1.0e-6 {
                let t = if segment > 1.0e-6 {
                    ((distance - travelled) / segment).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                return pair[0].lerp(pair[1], t);
            }
            travelled += segment;
        }
        *self.points.last().unwrap()
    }

    pub fn segment_at(&self, distance: f32) -> (Vec3, Vec3) {
        if self.points.len() < 2 {
            let point = self.points.first().copied().unwrap_or(Vec3::ZERO);
            return (point, point);
        }
        let distance = distance.max(0.0);
        let mut travelled = 0.0;
        for pair in self.points.windows(2) {
            let segment = xz(pair[1] - pair[0]).length();
            if travelled + segment >= distance || segment <= 1.0e-6 {
                return (pair[0], pair[1]);
            }
            travelled += segment;
        }
        let last = self.points.len() - 2;
        (self.points[last], self.points[last + 1])
    }

    pub fn project_distance(&self, position: Vec3) -> f32 {
        let mut travelled = 0.0;
        let mut best_distance = f32::INFINITY;
        let mut best_s = 0.0;
        for pair in self.points.windows(2) {
            let ab = Vec3::new(pair[1].x - pair[0].x, 0.0, pair[1].z - pair[0].z);
            let length_sq = ab.length_squared();
            let segment = length_sq.sqrt();
            if segment <= 1.0e-6 {
                continue;
            }
            let t = ((position - pair[0]).dot(ab) / length_sq).clamp(0.0, 1.0);
            let point = pair[0] + ab * t;
            let distance = xz(position - point).length_squared();
            if distance < best_distance {
                best_distance = distance;
                best_s = travelled + segment * t;
            }
            travelled += segment;
        }
        best_s
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Intersection {
    pub id: IntersectionId,
    pub center: Vec3,
    pub radius: f32,
    pub signal: Option<SignalId>,
    pub right_of_way: RightOfWay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SignalPhaseKind {
    VehicleGreen,
    VehicleYellow,
    AllRed,
    PedestrianGreen,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SignalPhase {
    pub name: String,
    pub duration: f32,
    pub kind: SignalPhaseKind,
    pub green_lanes: Vec<LaneId>,
    pub crossing: Option<CrossingId>,
}

impl SignalPhase {
    pub fn green(name: impl Into<String>, duration: f32, lanes: Vec<LaneId>) -> Self {
        Self {
            name: name.into(),
            duration,
            kind: SignalPhaseKind::VehicleGreen,
            green_lanes: lanes,
            crossing: None,
        }
    }

    pub fn yellow(name: impl Into<String>, duration: f32, lanes: Vec<LaneId>) -> Self {
        Self {
            kind: SignalPhaseKind::VehicleYellow,
            ..Self::green(name, duration, lanes)
        }
    }

    pub fn all_red(name: impl Into<String>, duration: f32) -> Self {
        Self {
            name: name.into(),
            duration,
            kind: SignalPhaseKind::AllRed,
            green_lanes: Vec::new(),
            crossing: None,
        }
    }

    pub fn pedestrian(name: impl Into<String>, duration: f32, crossing: CrossingId) -> Self {
        Self {
            name: name.into(),
            duration,
            kind: SignalPhaseKind::PedestrianGreen,
            green_lanes: Vec::new(),
            crossing: Some(crossing),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LightState {
    Red,
    Yellow,
    Green,
    Pedestrian,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrafficSignal {
    pub id: SignalId,
    pub phases: Vec<SignalPhase>,
    pub phase_index: usize,
    pub elapsed: f32,
    pub pedestrian_requested: bool,
}

impl TrafficSignal {
    pub fn new(id: SignalId, phases: Vec<SignalPhase>) -> Self {
        Self {
            id,
            phases,
            phase_index: 0,
            elapsed: 0.0,
            pedestrian_requested: false,
        }
    }

    pub fn current_phase(&self) -> Option<&SignalPhase> {
        self.phases.get(self.phase_index)
    }

    pub fn phase_remaining(&self) -> f32 {
        self.current_phase()
            .map(|phase| (phase.duration - self.elapsed).max(0.0))
            .unwrap_or(0.0)
    }

    pub fn request_pedestrian(&mut self) {
        self.pedestrian_requested = true;
    }

    pub fn advance(&mut self, dt: f32) {
        if self.phases.is_empty() || !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.elapsed += dt;
        let mut guard = 0usize;
        while guard < 4096 {
            guard += 1;
            let Some(phase) = self.phases.get(self.phase_index) else {
                break;
            };
            let duration = phase.duration.max(0.01);
            if self.elapsed < duration {
                break;
            }
            self.elapsed -= duration;
            let leaving_pedestrian = phase.kind == SignalPhaseKind::PedestrianGreen;
            if leaving_pedestrian {
                self.pedestrian_requested = false;
            }
            self.phase_index = self.next_phase_index();
        }
    }

    fn next_phase_index(&self) -> usize {
        if self.phases.is_empty() {
            return 0;
        }
        if self.pedestrian_requested {
            if let Some(index) = self
                .phases
                .iter()
                .position(|phase| phase.kind == SignalPhaseKind::PedestrianGreen)
            {
                return index;
            }
        }
        let mut next = (self.phase_index + 1) % self.phases.len();
        let mut guard = 0usize;
        while self.phases[next].kind == SignalPhaseKind::PedestrianGreen
            && !self.pedestrian_requested
            && guard < self.phases.len()
        {
            next = (next + 1) % self.phases.len();
            guard += 1;
        }
        next
    }

    pub fn lane_state(&self, lane: LaneId) -> LightState {
        let Some(phase) = self.current_phase() else {
            return LightState::Red;
        };
        match phase.kind {
            SignalPhaseKind::VehicleGreen if phase.green_lanes.contains(&lane) => LightState::Green,
            SignalPhaseKind::VehicleYellow if phase.green_lanes.contains(&lane) => {
                LightState::Yellow
            }
            SignalPhaseKind::PedestrianGreen => LightState::Red,
            _ => LightState::Red,
        }
    }

    pub fn crossing_state(&self, crossing: CrossingId) -> LightState {
        let Some(phase) = self.current_phase() else {
            return LightState::Red;
        };
        if phase.kind == SignalPhaseKind::PedestrianGreen
            && (phase.crossing.is_none() || phase.crossing == Some(crossing))
        {
            LightState::Pedestrian
        } else {
            LightState::Red
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PedestrianCrossing {
    pub id: CrossingId,
    pub position: Vec3,
    pub width: f32,
    pub length: f32,
    pub signal: Option<SignalId>,
    pub waiting: u32,
    pub occupied: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParkingSpot {
    pub id: ParkingId,
    pub position: Vec3,
    pub heading: Vec3,
    pub width: f32,
    pub length: f32,
    pub lane: Option<LaneId>,
    pub occupied_by: Option<TrafficAgentId>,
}

/// Authorable lane network. All collections are ordered maps so iteration and
/// signal phase selection are deterministic.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LaneGraph {
    lanes: BTreeMap<LaneId, Lane>,
    intersections: BTreeMap<IntersectionId, Intersection>,
    signals: BTreeMap<SignalId, TrafficSignal>,
    crossings: BTreeMap<CrossingId, PedestrianCrossing>,
    parking: BTreeMap<ParkingId, ParkingSpot>,
    next_lane: u32,
    next_intersection: u32,
    next_signal: u32,
    next_crossing: u32,
    next_parking: u32,
}

impl Default for LaneGraph {
    fn default() -> Self {
        Self::new()
    }
}

impl LaneGraph {
    pub fn new() -> Self {
        Self {
            lanes: BTreeMap::new(),
            intersections: BTreeMap::new(),
            signals: BTreeMap::new(),
            crossings: BTreeMap::new(),
            parking: BTreeMap::new(),
            next_lane: 1,
            next_intersection: 1,
            next_signal: 1,
            next_crossing: 1,
            next_parking: 1,
        }
    }

    pub fn add_lane(&mut self, points: Vec<Vec3>, width: f32, speed_limit: f32) -> LaneId {
        let id = LaneId(self.next_lane);
        self.next_lane += 1;
        let lane = Lane {
            id,
            points,
            width: width.max(0.1),
            speed_limit: speed_limit.max(0.1),
            kind: LaneKind::Road,
            connections: Vec::new(),
            left_lane: None,
            right_lane: None,
        };
        self.lanes.insert(id, lane);
        id
    }

    pub fn lane(&self, id: LaneId) -> Option<&Lane> {
        self.lanes.get(&id)
    }

    pub fn lane_mut(&mut self, id: LaneId) -> Option<&mut Lane> {
        self.lanes.get_mut(&id)
    }

    pub fn lanes(&self) -> impl Iterator<Item = &Lane> {
        self.lanes.values()
    }

    pub fn lane_count(&self) -> usize {
        self.lanes.len()
    }

    pub fn set_lane_neighbours(&mut self, left: Option<LaneId>, right: Option<LaneId>) {
        if let Some(left) = left {
            if let Some(lane) = self.lanes.get_mut(&left) {
                lane.right_lane = right;
            }
        }
        if let Some(right) = right {
            if let Some(lane) = self.lanes.get_mut(&right) {
                lane.left_lane = left;
            }
        }
    }

    pub fn connect(
        &mut self,
        from: LaneId,
        to: LaneId,
        intersection: Option<IntersectionId>,
        stop_line: f32,
    ) -> bool {
        if !self.lanes.contains_key(&from) || !self.lanes.contains_key(&to) {
            return false;
        }
        let Some(lane) = self.lanes.get_mut(&from) else {
            return false;
        };
        if lane
            .connections
            .iter()
            .any(|connection| connection.to == to)
        {
            return false;
        }
        lane.connections.push(LaneConnection {
            to,
            intersection,
            stop_line,
        });
        lane.connections.sort_by_key(|connection| connection.to);
        true
    }

    pub fn add_intersection(
        &mut self,
        center: Vec3,
        radius: f32,
        right_of_way: RightOfWay,
    ) -> IntersectionId {
        let id = IntersectionId(self.next_intersection);
        self.next_intersection += 1;
        self.intersections.insert(
            id,
            Intersection {
                id,
                center,
                radius: radius.max(0.1),
                signal: None,
                right_of_way,
            },
        );
        id
    }

    pub fn intersection(&self, id: IntersectionId) -> Option<&Intersection> {
        self.intersections.get(&id)
    }

    pub fn intersections(&self) -> impl Iterator<Item = &Intersection> {
        self.intersections.values()
    }

    pub fn set_intersection_signal(
        &mut self,
        intersection: IntersectionId,
        signal: Option<SignalId>,
    ) {
        if let Some(entry) = self.intersections.get_mut(&intersection) {
            entry.signal = signal;
        }
    }

    pub fn add_signal(&mut self, phases: Vec<SignalPhase>) -> SignalId {
        let id = SignalId(self.next_signal);
        self.next_signal += 1;
        self.signals.insert(id, TrafficSignal::new(id, phases));
        id
    }

    pub fn signal(&self, id: SignalId) -> Option<&TrafficSignal> {
        self.signals.get(&id)
    }

    pub fn signal_mut(&mut self, id: SignalId) -> Option<&mut TrafficSignal> {
        self.signals.get_mut(&id)
    }

    pub fn signals(&self) -> impl Iterator<Item = &TrafficSignal> {
        self.signals.values()
    }

    pub fn signals_mut(&mut self) -> impl Iterator<Item = &mut TrafficSignal> {
        self.signals.values_mut()
    }

    pub fn add_crossing(
        &mut self,
        position: Vec3,
        width: f32,
        length: f32,
        signal: Option<SignalId>,
    ) -> CrossingId {
        let id = CrossingId(self.next_crossing);
        self.next_crossing += 1;
        self.crossings.insert(
            id,
            PedestrianCrossing {
                id,
                position,
                width: width.max(0.2),
                length: length.max(0.2),
                signal,
                waiting: 0,
                occupied: 0,
            },
        );
        id
    }

    pub fn crossing(&self, id: CrossingId) -> Option<&PedestrianCrossing> {
        self.crossings.get(&id)
    }

    pub fn crossing_mut(&mut self, id: CrossingId) -> Option<&mut PedestrianCrossing> {
        self.crossings.get_mut(&id)
    }

    /// Assigns or clears the signal controlling a crossing.
    pub fn try_set_crossing_signal(
        &mut self,
        id: CrossingId,
        signal: Option<SignalId>,
    ) -> NavResult<bool> {
        if let Some(signal) = signal {
            if !self.signals.contains_key(&signal) {
                return Err(NavError::Traffic(format!(
                    "signal {} does not exist",
                    signal.0
                )));
            }
        }
        let Some(crossing) = self.crossings.get_mut(&id) else {
            return Ok(false);
        };
        crossing.signal = signal;
        Ok(true)
    }

    pub fn crossings(&self) -> impl Iterator<Item = &PedestrianCrossing> {
        self.crossings.values()
    }

    pub fn add_parking(
        &mut self,
        position: Vec3,
        heading: Vec3,
        width: f32,
        length: f32,
        lane: Option<LaneId>,
    ) -> ParkingId {
        let id = ParkingId(self.next_parking);
        self.next_parking += 1;
        self.parking.insert(
            id,
            ParkingSpot {
                id,
                position,
                heading: safe_normalize3(heading),
                width: width.max(0.2),
                length: length.max(0.2),
                lane,
                occupied_by: None,
            },
        );
        id
    }

    pub fn parking(&self, id: ParkingId) -> Option<&ParkingSpot> {
        self.parking.get(&id)
    }

    pub fn parking_mut(&mut self, id: ParkingId) -> Option<&mut ParkingSpot> {
        self.parking.get_mut(&id)
    }

    pub fn parking_spots(&self) -> impl Iterator<Item = &ParkingSpot> {
        self.parking.values()
    }

    pub fn connection(&self, from: LaneId, to: LaneId) -> Option<LaneConnection> {
        self.lanes.get(&from).and_then(|lane| {
            lane.connections
                .iter()
                .find(|connection| connection.to == to)
                .cloned()
        })
    }

    pub fn intersection_count(&self) -> usize {
        self.intersections.len()
    }

    pub fn signal_count(&self) -> usize {
        self.signals.len()
    }

    pub fn crossing_count(&self) -> usize {
        self.crossings.len()
    }

    pub fn parking_count(&self) -> usize {
        self.parking.len()
    }

    /// Validated lane creation used by scripts, commands and persisted assets.
    /// Existing [`Self::add_lane`] remains the lenient in-memory constructor.
    pub fn try_add_lane(
        &mut self,
        points: Vec<Vec3>,
        width: f32,
        speed_limit: f32,
    ) -> NavResult<LaneId> {
        if self.lanes.len() >= MAX_TRAFFIC_LANES {
            return Err(NavError::Traffic(format!(
                "lane budget exceeded ({MAX_TRAFFIC_LANES})"
            )));
        }
        validate_lane_points(&points)?;
        validate_lane_width(width)?;
        validate_lane_speed(speed_limit)?;
        let id = self.next_lane.max(1);
        self.next_lane = id.saturating_add(1);
        self.lanes.insert(
            LaneId(id),
            Lane {
                id: LaneId(id),
                points,
                width,
                speed_limit,
                kind: LaneKind::Road,
                connections: Vec::new(),
                left_lane: None,
                right_lane: None,
            },
        );
        Ok(LaneId(id))
    }

    /// Updates one lane in place. `None` leaves that property unchanged.
    /// Returns `Ok(false)` when the lane does not exist.
    pub fn try_update_lane(
        &mut self,
        id: LaneId,
        points: Option<&[Vec3]>,
        width: Option<f32>,
        speed_limit: Option<f32>,
    ) -> NavResult<bool> {
        if id.0 == 0 {
            return Err(NavError::Traffic("lane id must be positive".into()));
        }
        if let Some(points) = points {
            validate_lane_points(points)?;
        }
        if let Some(width) = width {
            validate_lane_width(width)?;
        }
        if let Some(speed) = speed_limit {
            validate_lane_speed(speed)?;
        }
        let Some(lane) = self.lanes.get_mut(&id) else {
            return Ok(false);
        };
        if let Some(points) = points {
            lane.points = points.to_vec();
        }
        if let Some(width) = width {
            lane.width = width;
        }
        if let Some(speed) = speed_limit {
            lane.speed_limit = speed;
        }
        Ok(true)
    }

    pub fn try_set_lane_points(&mut self, id: LaneId, points: Vec<Vec3>) -> NavResult<bool> {
        self.try_update_lane(id, Some(&points), None, None)
    }

    pub fn try_set_lane_width(&mut self, id: LaneId, width: f32) -> NavResult<bool> {
        self.try_update_lane(id, None, Some(width), None)
    }

    pub fn try_set_lane_speed(&mut self, id: LaneId, speed_limit: f32) -> NavResult<bool> {
        self.try_update_lane(id, None, None, Some(speed_limit))
    }

    /// Removes one authored lane and every reference to it. Cleanup is a
    /// deterministic linear pass because the authored graph is bounded.
    pub fn try_remove_lane(&mut self, id: LaneId) -> NavResult<bool> {
        if id.0 == 0 {
            return Err(NavError::Traffic("lane id must be positive".into()));
        }
        if self.lanes.remove(&id).is_none() {
            return Ok(false);
        }
        for lane in self.lanes.values_mut() {
            lane.connections.retain(|connection| connection.to != id);
            if lane.left_lane == Some(id) {
                lane.left_lane = None;
            }
            if lane.right_lane == Some(id) {
                lane.right_lane = None;
            }
        }
        for signal in self.signals.values_mut() {
            for phase in &mut signal.phases {
                phase.green_lanes.retain(|lane| *lane != id);
            }
        }
        for spot in self.parking.values_mut() {
            if spot.lane == Some(id) {
                spot.lane = None;
            }
        }
        Ok(true)
    }

    /// Removes one signal and clears crossings/intersections that pointed at it.
    pub fn try_remove_signal(&mut self, id: SignalId) -> NavResult<bool> {
        if id.0 == 0 {
            return Err(NavError::Traffic("signal id must be positive".into()));
        }
        if self.signals.remove(&id).is_none() {
            return Ok(false);
        }
        for crossing in self.crossings.values_mut() {
            if crossing.signal == Some(id) {
                crossing.signal = None;
            }
        }
        for intersection in self.intersections.values_mut() {
            if intersection.signal == Some(id) {
                intersection.signal = None;
            }
        }
        Ok(true)
    }

    /// Removes one pedestrian crossing. Pedestrian phases that referenced it
    /// are dropped; a signal left without phases is removed as well.
    pub fn try_remove_crossing(&mut self, id: CrossingId) -> NavResult<bool> {
        if id.0 == 0 {
            return Err(NavError::Traffic("crossing id must be positive".into()));
        }
        if self.crossings.remove(&id).is_none() {
            return Ok(false);
        }
        let mut emptied_signals = Vec::new();
        for (signal_id, signal) in &mut self.signals {
            let before = signal.phases.len();
            signal.phases.retain(|phase| phase.crossing != Some(id));
            if signal.phases.len() != before {
                if signal.phases.is_empty() {
                    emptied_signals.push(*signal_id);
                } else if signal.phase_index >= signal.phases.len() {
                    signal.phase_index = 0;
                    signal.elapsed = 0.0;
                }
            }
        }
        for signal_id in emptied_signals {
            self.signals.remove(&signal_id);
            for crossing in self.crossings.values_mut() {
                if crossing.signal == Some(signal_id) {
                    crossing.signal = None;
                }
            }
            for intersection in self.intersections.values_mut() {
                if intersection.signal == Some(signal_id) {
                    intersection.signal = None;
                }
            }
        }
        Ok(true)
    }

    /// Validated lane connection. Returns `Ok(false)` for missing lanes or a
    /// duplicate connection.
    pub fn try_connect(
        &mut self,
        from: LaneId,
        to: LaneId,
        intersection: Option<IntersectionId>,
        stop_line: f32,
    ) -> NavResult<bool> {
        if !stop_line.is_finite() || stop_line < 0.0 || stop_line > 1_000_000.0 {
            return Err(NavError::Traffic(
                "stop_line must be finite and in [0, 1000000]".into(),
            ));
        }
        if let Some(intersection) = intersection {
            if !self.intersections.contains_key(&intersection) {
                return Err(NavError::Traffic(format!(
                    "intersection {} does not exist",
                    intersection.0
                )));
            }
        }
        if !self.lanes.contains_key(&from) || !self.lanes.contains_key(&to) {
            return Ok(false);
        }
        Ok(self.connect(from, to, intersection, stop_line))
    }

    pub fn try_add_intersection(
        &mut self,
        center: Vec3,
        radius: f32,
        right_of_way: RightOfWay,
    ) -> NavResult<IntersectionId> {
        if !center.is_finite() {
            return Err(NavError::Traffic(
                "intersection center must be finite".into(),
            ));
        }
        if !radius.is_finite() || !(0.1..=500.0).contains(&radius) {
            return Err(NavError::Traffic(
                "intersection radius must be in [0.1, 500]".into(),
            ));
        }
        if self.intersections.len() >= MAX_TRAFFIC_INTERSECTIONS {
            return Err(NavError::Traffic(format!(
                "intersection budget exceeded ({MAX_TRAFFIC_INTERSECTIONS})"
            )));
        }
        Ok(self.add_intersection(center, radius, right_of_way))
    }

    /// Validated signal creation. Phase durations, lane references and crossing
    /// references are checked before any mutation.
    pub fn try_add_signal(&mut self, phases: Vec<SignalPhase>) -> NavResult<SignalId> {
        if self.signals.len() >= MAX_TRAFFIC_SIGNALS {
            return Err(NavError::Traffic(format!(
                "signal budget exceeded ({MAX_TRAFFIC_SIGNALS})"
            )));
        }
        self.validate_signal_phases(&phases)?;
        Ok(self.add_signal(phases))
    }

    pub fn try_set_signal_phase(&mut self, id: SignalId, phase: usize) -> NavResult<bool> {
        let Some(signal) = self.signals.get_mut(&id) else {
            return Ok(false);
        };
        if phase >= signal.phases.len() {
            return Err(NavError::Traffic(format!(
                "signal phase {} is out of range ({} phases)",
                phase,
                signal.phases.len()
            )));
        }
        signal.phase_index = phase;
        signal.elapsed = 0.0;
        Ok(true)
    }

    pub fn try_set_signal_phase_duration(
        &mut self,
        id: SignalId,
        phase: usize,
        duration: f32,
    ) -> NavResult<bool> {
        validate_signal_duration(duration)?;
        let Some(signal) = self.signals.get_mut(&id) else {
            return Ok(false);
        };
        let Some(entry) = signal.phases.get_mut(phase) else {
            return Err(NavError::Traffic(format!(
                "signal phase {} is out of range",
                phase
            )));
        };
        entry.duration = duration;
        if signal.phase_index == phase && signal.elapsed > duration {
            signal.elapsed = duration;
        }
        Ok(true)
    }

    /// Validated pedestrian crossing creation.
    pub fn try_add_crossing(
        &mut self,
        position: Vec3,
        width: f32,
        length: f32,
        signal: Option<SignalId>,
    ) -> NavResult<CrossingId> {
        if !position.is_finite() {
            return Err(NavError::Traffic("crossing position must be finite".into()));
        }
        if !width.is_finite() || !(0.5..=50.0).contains(&width) {
            return Err(NavError::Traffic(
                "crossing width must be in [0.5, 50]".into(),
            ));
        }
        if !length.is_finite() || !(0.5..=200.0).contains(&length) {
            return Err(NavError::Traffic(
                "crossing length must be in [0.5, 200]".into(),
            ));
        }
        if let Some(signal) = signal {
            if !self.signals.contains_key(&signal) {
                return Err(NavError::Traffic(format!(
                    "signal {} does not exist",
                    signal.0
                )));
            }
        }
        if self.crossings.len() >= MAX_TRAFFIC_CROSSINGS {
            return Err(NavError::Traffic(format!(
                "crossing budget exceeded ({MAX_TRAFFIC_CROSSINGS})"
            )));
        }
        Ok(self.add_crossing(position, width, length, signal))
    }

    /// Validates the authored graph after deserialization or external edits.
    pub fn validate(&self) -> NavResult<()> {
        if self.lanes.len() > MAX_TRAFFIC_LANES {
            return Err(NavError::Traffic(format!(
                "lane budget exceeded ({MAX_TRAFFIC_LANES})"
            )));
        }
        if self.intersections.len() > MAX_TRAFFIC_INTERSECTIONS {
            return Err(NavError::Traffic("intersection budget exceeded".into()));
        }
        if self.signals.len() > MAX_TRAFFIC_SIGNALS {
            return Err(NavError::Traffic("signal budget exceeded".into()));
        }
        if self.crossings.len() > MAX_TRAFFIC_CROSSINGS {
            return Err(NavError::Traffic("crossing budget exceeded".into()));
        }
        if self.parking.len() > MAX_TRAFFIC_PARKING {
            return Err(NavError::Traffic("parking budget exceeded".into()));
        }
        for (id, lane) in &self.lanes {
            if id.0 == 0 {
                return Err(NavError::Traffic("lane id must be positive".into()));
            }
            validate_lane_points(&lane.points)?;
            validate_lane_width(lane.width)?;
            validate_lane_speed(lane.speed_limit)?;
            for connection in &lane.connections {
                if !self.lanes.contains_key(&connection.to) {
                    return Err(NavError::Traffic(format!(
                        "lane {} connects to missing lane {}",
                        id.0, connection.to.0
                    )));
                }
                if !connection.stop_line.is_finite() || connection.stop_line < 0.0 {
                    return Err(NavError::Traffic(format!(
                        "lane {} has an invalid stop_line",
                        id.0
                    )));
                }
            }
            if let Some(left) = lane.left_lane {
                if !self.lanes.contains_key(&left) {
                    return Err(NavError::Traffic(format!(
                        "lane {} references missing left lane {}",
                        id.0, left.0
                    )));
                }
            }
            if let Some(right) = lane.right_lane {
                if !self.lanes.contains_key(&right) {
                    return Err(NavError::Traffic(format!(
                        "lane {} references missing right lane {}",
                        id.0, right.0
                    )));
                }
            }
        }
        for (id, intersection) in &self.intersections {
            if !intersection.center.is_finite() || !intersection.radius.is_finite() {
                return Err(NavError::Traffic(format!(
                    "intersection {} is not finite",
                    id.0
                )));
            }
            if intersection
                .signal
                .is_some_and(|signal| !self.signals.contains_key(&signal))
            {
                return Err(NavError::Traffic(format!(
                    "intersection {} references a missing signal",
                    id.0
                )));
            }
        }
        for (id, signal) in &self.signals {
            if signal.phases.is_empty() {
                return Err(NavError::Traffic(format!("signal {} has no phases", id.0)));
            }
            if signal.phase_index >= signal.phases.len() {
                return Err(NavError::Traffic(format!(
                    "signal {} phase index is out of range",
                    id.0
                )));
            }
            self.validate_signal_phases(&signal.phases)?;
        }
        for (id, crossing) in &self.crossings {
            if !crossing.position.is_finite() || !crossing.width.is_finite() {
                return Err(NavError::Traffic(format!(
                    "crossing {} is not finite",
                    id.0
                )));
            }
            if crossing
                .signal
                .is_some_and(|signal| !self.signals.contains_key(&signal))
            {
                return Err(NavError::Traffic(format!(
                    "crossing {} references a missing signal",
                    id.0
                )));
            }
        }
        for (id, spot) in &self.parking {
            if !spot.position.is_finite() || !spot.heading.is_finite() {
                return Err(NavError::Traffic(format!("parking {} is not finite", id.0)));
            }
        }
        Ok(())
    }

    /// Repairs monotonically increasing counters after a document load. Authored
    /// ids remain stable; only the next-id allocator moves forward.
    pub fn ensure_next_ids(&mut self) {
        self.next_lane = self.next_lane.max(
            self.lanes
                .keys()
                .map(|id| id.0.saturating_add(1))
                .max()
                .unwrap_or(1),
        );
        self.next_intersection = self.next_intersection.max(
            self.intersections
                .keys()
                .map(|id| id.0.saturating_add(1))
                .max()
                .unwrap_or(1),
        );
        self.next_signal = self.next_signal.max(
            self.signals
                .keys()
                .map(|id| id.0.saturating_add(1))
                .max()
                .unwrap_or(1),
        );
        self.next_crossing = self.next_crossing.max(
            self.crossings
                .keys()
                .map(|id| id.0.saturating_add(1))
                .max()
                .unwrap_or(1),
        );
        self.next_parking = self.next_parking.max(
            self.parking
                .keys()
                .map(|id| id.0.saturating_add(1))
                .max()
                .unwrap_or(1),
        );
    }

    fn validate_signal_phases(&self, phases: &[SignalPhase]) -> NavResult<()> {
        if phases.is_empty() {
            return Err(NavError::Traffic(
                "a signal needs at least one phase".into(),
            ));
        }
        if phases.len() > MAX_SIGNAL_PHASES {
            return Err(NavError::Traffic(format!(
                "signal phase budget exceeded ({MAX_SIGNAL_PHASES})"
            )));
        }
        for phase in phases {
            if phase.name.is_empty() || phase.name.len() > 64 {
                return Err(NavError::Traffic(
                    "signal phase name must be 1..=64 bytes".into(),
                ));
            }
            validate_signal_duration(phase.duration)?;
            if phase.green_lanes.len() > MAX_SIGNAL_GREEN_LANES {
                return Err(NavError::Traffic(format!(
                    "signal phase green lane budget exceeded ({MAX_SIGNAL_GREEN_LANES})"
                )));
            }
            for lane in &phase.green_lanes {
                if !self.lanes.contains_key(lane) {
                    return Err(NavError::Traffic(format!(
                        "signal phase references missing lane {}",
                        lane.0
                    )));
                }
            }
            if let Some(crossing) = phase.crossing {
                if !self.crossings.contains_key(&crossing) {
                    return Err(NavError::Traffic(format!(
                        "signal phase references missing crossing {}",
                        crossing.0
                    )));
                }
            }
        }
        Ok(())
    }
}

fn validate_lane_points(points: &[Vec3]) -> NavResult<()> {
    if points.len() < 2 || points.len() > MAX_LANE_POINTS {
        return Err(NavError::Traffic(format!(
            "a lane needs 2..={MAX_LANE_POINTS} points"
        )));
    }
    if points.iter().any(|point| !point.is_finite()) {
        return Err(NavError::Traffic("lane points must be finite".into()));
    }
    let mut length = 0.0;
    for pair in points.windows(2) {
        let segment = xz(pair[1] - pair[0]).length();
        if segment <= 1.0e-4 {
            return Err(NavError::Traffic(
                "lane segments must have non-zero length".into(),
            ));
        }
        length += segment;
    }
    if !length.is_finite() || length > 1_000_000.0 {
        return Err(NavError::Traffic(
            "lane length must be finite and below 1000000".into(),
        ));
    }
    Ok(())
}

fn validate_lane_width(width: f32) -> NavResult<()> {
    if !width.is_finite() || !(MIN_LANE_WIDTH..=MAX_LANE_WIDTH).contains(&width) {
        return Err(NavError::Traffic(format!(
            "lane width must be in [{MIN_LANE_WIDTH}, {MAX_LANE_WIDTH}]"
        )));
    }
    Ok(())
}

fn validate_lane_speed(speed: f32) -> NavResult<()> {
    if !speed.is_finite() || !(MIN_LANE_SPEED..=MAX_LANE_SPEED).contains(&speed) {
        return Err(NavError::Traffic(format!(
            "lane speed must be in [{MIN_LANE_SPEED}, {MAX_LANE_SPEED}]"
        )));
    }
    Ok(())
}

fn validate_signal_duration(duration: f32) -> NavResult<()> {
    if !duration.is_finite()
        || !(MIN_SIGNAL_PHASE_SECONDS..=MAX_SIGNAL_PHASE_SECONDS).contains(&duration)
    {
        return Err(NavError::Traffic(format!(
            "signal phase duration must be in [{MIN_SIGNAL_PHASE_SECONDS}, {MAX_SIGNAL_PHASE_SECONDS}]"
        )));
    }
    Ok(())
}

/// Right-of-way rule: an agent must yield to traffic approaching from its
/// right. Headings are XZ directions in world space.
pub fn yields_to_right(center: Vec3, heading: Vec3, other_position: Vec3) -> bool {
    let forward = safe_normalize3(Vec3::new(heading.x, 0.0, heading.z));
    if forward.length_squared() <= 1.0e-8 {
        return false;
    }
    let right = Vec3::new(forward.z, 0.0, -forward.x);
    let to_other = Vec3::new(
        other_position.x - center.x,
        0.0,
        other_position.z - center.z,
    );
    to_other.dot(right) > 0.05
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrafficAgentState {
    Driving,
    WaitingAtSignal,
    Yielding,
    Parking,
    Parked,
    Finished,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrafficAgent {
    pub id: TrafficAgentId,
    pub lane: LaneId,
    pub distance: f32,
    pub speed: f32,
    pub max_speed: f32,
    pub length: f32,
    pub width: f32,
    pub acceleration: f32,
    pub comfort_decel: f32,
    pub min_gap: f32,
    pub time_headway: f32,
    pub destination: Option<LaneId>,
    pub desired_lane: Option<LaneId>,
    pub state: TrafficAgentState,
    pub parking: Option<ParkingId>,
    pub parked: bool,
}

impl TrafficAgent {
    pub fn position(&self, graph: &LaneGraph) -> Vec3 {
        if self.parked {
            return self
                .parking
                .and_then(|id| graph.parking(id))
                .map(|spot| spot.position)
                .unwrap_or(Vec3::ZERO);
        }
        graph
            .lane(self.lane)
            .map(|lane| lane.position_at(self.distance))
            .unwrap_or(Vec3::ZERO)
    }

    pub fn heading(&self, graph: &LaneGraph) -> Vec3 {
        graph
            .lane(self.lane)
            .map(|lane| lane.direction_at(self.distance))
            .unwrap_or(Vec3::Z)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrafficSim {
    graph: LaneGraph,
    agents: Vec<TrafficAgent>,
    index: BTreeMap<TrafficAgentId, usize>,
    next_agent: u64,
    time: f32,
}

impl TrafficSim {
    pub fn new(graph: LaneGraph) -> Self {
        Self {
            graph,
            agents: Vec::new(),
            index: BTreeMap::new(),
            next_agent: 1,
            time: 0.0,
        }
    }

    pub fn graph(&self) -> &LaneGraph {
        &self.graph
    }

    pub fn graph_mut(&mut self) -> &mut LaneGraph {
        &mut self.graph
    }

    pub fn time(&self) -> f32 {
        self.time
    }

    pub fn agents(&self) -> &[TrafficAgent] {
        &self.agents
    }

    pub fn agent(&self, id: TrafficAgentId) -> Option<&TrafficAgent> {
        let index = *self.index.get(&id)?;
        self.agents.get(index)
    }

    /// Removes an agent from the simulation. Occupied parking spots are
    /// released so they can be reused.
    pub fn remove_agent(&mut self, id: TrafficAgentId) -> bool {
        let Some(index) = self.index.remove(&id) else {
            return false;
        };
        if let Some(agent) = self.agents.get(index).cloned() {
            if let Some(parking) = agent.parking {
                if let Some(spot) = self.graph.parking_mut(parking) {
                    if spot.occupied_by == Some(id) {
                        spot.occupied_by = None;
                    }
                }
            }
        }
        self.agents.remove(index);
        self.index.clear();
        for (index, agent) in self.agents.iter().enumerate() {
            self.index.insert(agent.id, index);
        }
        true
    }

    pub fn spawn(&mut self, lane: LaneId, distance: f32, speed: f32) -> NavResult<TrafficAgentId> {
        if !self.graph.lanes.contains_key(&lane) {
            return Err(NavError::Traffic(format!("lane {lane:?} does not exist")));
        }
        let length = self
            .graph
            .lane(lane)
            .map(|lane| lane.length())
            .unwrap_or(0.0);
        let id = TrafficAgentId(self.next_agent);
        self.next_agent += 1;
        let agent = TrafficAgent {
            id,
            lane,
            distance: distance.clamp(0.0, length),
            speed: speed.max(0.0),
            max_speed: 13.9,
            length: 4.2,
            width: 1.8,
            acceleration: 1.6,
            comfort_decel: 2.0,
            min_gap: 2.0,
            time_headway: 1.2,
            destination: None,
            desired_lane: None,
            state: TrafficAgentState::Driving,
            parking: None,
            parked: false,
        };
        self.index.insert(id, self.agents.len());
        self.agents.push(agent);
        Ok(id)
    }

    pub fn set_destination(&mut self, id: TrafficAgentId, destination: Option<LaneId>) -> bool {
        let Some(agent) = self.agent_mut(id) else {
            return false;
        };
        agent.destination = destination;
        true
    }

    pub fn request_lane_change(&mut self, id: TrafficAgentId, lane: LaneId) -> bool {
        if !self.graph.lanes.contains_key(&lane) {
            return false;
        }
        let Some(agent) = self.agent_mut(id) else {
            return false;
        };
        agent.desired_lane = Some(lane);
        true
    }

    pub fn request_parking(&mut self, id: TrafficAgentId, parking: ParkingId) -> bool {
        let Some(agent_index) = self.index.get(&id).copied() else {
            return false;
        };
        let Some(spot) = self.graph.parking(parking) else {
            return false;
        };
        if spot
            .occupied_by
            .is_some_and(|occupant| occupant != self.agents[agent_index].id)
        {
            return false;
        }
        let Some(agent) = self.agent_mut(id) else {
            return false;
        };
        if agent.parked {
            return false;
        }
        agent.parking = Some(parking);
        agent.state = TrafficAgentState::Parking;
        true
    }

    pub fn request_pedestrian_crossing(&mut self, crossing: CrossingId) -> bool {
        let Some(entry) = self.graph.crossing_mut(crossing) else {
            return false;
        };
        entry.waiting = entry.waiting.saturating_add(1);
        if let Some(signal) = entry.signal {
            if let Some(entry) = self.graph.signals.get_mut(&signal) {
                entry.request_pedestrian();
            }
        }
        true
    }

    pub fn begin_pedestrian_crossing(&mut self, crossing: CrossingId) -> bool {
        let Some(entry) = self.graph.crossing(crossing).cloned() else {
            return false;
        };
        let allowed = match entry.signal.and_then(|signal| self.graph.signal(signal)) {
            Some(signal) => signal.crossing_state(crossing) == LightState::Pedestrian,
            None => true,
        };
        if !allowed {
            return false;
        }
        if let Some(entry) = self.graph.crossing_mut(crossing) {
            entry.waiting = entry.waiting.saturating_sub(1);
            entry.occupied = entry.occupied.saturating_add(1);
        }
        true
    }

    pub fn end_pedestrian_crossing(&mut self, crossing: CrossingId) -> bool {
        if let Some(entry) = self.graph.crossing_mut(crossing) {
            entry.occupied = entry.occupied.saturating_sub(1);
            true
        } else {
            false
        }
    }

    pub fn lane_light(&self, lane: LaneId) -> Option<LightState> {
        let lane_data = self.graph.lane(lane)?;
        for connection in &lane_data.connections {
            if let Some(intersection) = connection
                .intersection
                .and_then(|id| self.graph.intersection(id))
            {
                if let Some(signal) = intersection.signal.and_then(|id| self.graph.signal(id)) {
                    return Some(signal.lane_state(lane));
                }
            }
        }
        None
    }

    pub fn yield_required(&self, id: TrafficAgentId) -> bool {
        let Some(agent) = self.agent(id) else {
            return false;
        };
        let Some(lane) = self.graph.lane(agent.lane) else {
            return false;
        };
        let lane_length = lane.length();
        let mut nearest_intersection: Option<&Intersection> = None;
        for connection in &lane.connections {
            let Some(intersection) = connection
                .intersection
                .and_then(|id| self.graph.intersection(id))
            else {
                continue;
            };
            if connection.stop_line <= lane_length {
                nearest_intersection = Some(intersection);
                break;
            }
        }
        let Some(intersection) = nearest_intersection else {
            return false;
        };
        if intersection.right_of_way == RightOfWay::Priority {
            return false;
        }
        let heading = agent.heading(&self.graph);
        let center = intersection.center;
        for other in &self.agents {
            if other.id == id {
                continue;
            }
            let other_position = other.position(&self.graph);
            if xz(other_position - center).length() > intersection.radius * 2.3 {
                continue;
            }
            if xz(other_position - center).length() <= intersection.radius {
                return true;
            }
            if yields_to_right(center, heading, other_position) {
                return true;
            }
        }
        false
    }

    pub fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let dt = dt.min(0.25);
        self.time += dt;
        for signal in self.graph.signals.values_mut() {
            signal.advance(dt);
        }

        let positions: Vec<Vec3> = self
            .agents
            .iter()
            .map(|agent| agent.position(&self.graph))
            .collect();

        for index in 0..self.agents.len() {
            if self.agents[index].parked || self.agents[index].state == TrafficAgentState::Finished
            {
                continue;
            }
            self.step_agent(index, dt, &positions);
        }

        // Parking occupancy and lane changes are resolved after motion so all
        // agents observe the same pre-step positions.
        for index in 0..self.agents.len() {
            self.resolve_parking(index);
        }
    }

    fn step_agent(&mut self, index: usize, dt: f32, positions: &[Vec3]) {
        let id = self.agents[index].id;
        let Some(lane) = self.graph.lane(self.agents[index].lane).cloned() else {
            return;
        };
        let lane_length = lane.length();
        let current = &self.agents[index];
        let desired_speed = current.max_speed.min(lane.speed_limit);

        let mut leader_gap = f32::INFINITY;
        let mut leader_speed = 0.0;
        for (other_index, other) in self.agents.iter().enumerate() {
            if other_index == index || other.parked || other.lane != current.lane {
                continue;
            }
            let gap = other.distance - current.distance - other.length;
            if gap >= 0.0 && gap < leader_gap {
                leader_gap = gap;
                leader_speed = other.speed;
            }
        }

        let connection = self.choose_connection(&lane, current);
        let mut stop_distance: Option<f32> = None;
        let mut waiting_state = TrafficAgentState::Driving;
        if let Some(connection) = &connection {
            let stop_line = if connection.stop_line > 0.0 {
                connection.stop_line
            } else {
                (lane_length - 0.6).max(0.0)
            };
            let mut must_stop = false;
            if let Some(intersection) = connection
                .intersection
                .and_then(|id| self.graph.intersection(id))
            {
                if let Some(signal) = intersection.signal.and_then(|id| self.graph.signal(id)) {
                    let state = signal.lane_state(current.lane);
                    if state == LightState::Red || state == LightState::Pedestrian {
                        must_stop = true;
                        waiting_state = TrafficAgentState::WaitingAtSignal;
                    } else if state == LightState::Yellow && current.distance < stop_line {
                        must_stop = true;
                        waiting_state = TrafficAgentState::WaitingAtSignal;
                    }
                } else if intersection.right_of_way != RightOfWay::Priority
                    && self.intersection_blocked(intersection.id, id, current.lane, positions)
                {
                    must_stop = true;
                    waiting_state = TrafficAgentState::Yielding;
                }
            }
            // Only stop when approaching the line. An agent already committed
            // past it clears the intersection instead of teleporting backwards.
            if must_stop && current.distance < stop_line - 0.05 {
                stop_distance = Some(stop_line.min(lane_length));
            } else if must_stop {
                waiting_state = TrafficAgentState::WaitingAtSignal;
            }
        } else {
            stop_distance = Some((lane_length - 0.4).max(0.0));
        }

        // A parking request overrides normal lane end behaviour and clamps to
        // the projected parking position.
        if let Some(parking_id) = current.parking {
            if let Some(spot) = self.graph.parking(parking_id) {
                let stop = lane.project_distance(spot.position);
                stop_distance = Some(
                    stop_distance
                        .map(|current_stop| current_stop.min(stop))
                        .unwrap_or(stop),
                );
                waiting_state = TrafficAgentState::Parking;
            }
        }

        let stopping_gap = stop_distance
            .map(|stop| (stop - current.distance).max(0.0))
            .unwrap_or(f32::INFINITY);
        let gap = leader_gap.min(stopping_gap);
        let parking_approach = current.parking.is_some();
        let mut acceleration = if gap.is_finite() {
            if gap <= 0.25 {
                -6.0
            } else {
                let speed = current.speed;
                let free = current.acceleration * (1.0 - (speed / desired_speed.max(0.1)).powi(4));
                // Parking is a precision manoeuvre: do not keep a full traffic
                // headway from the stop point or the car would idle two metres
                // short of the bay forever.
                let min_gap = if parking_approach {
                    0.1
                } else {
                    current.min_gap
                };
                let headway = if parking_approach {
                    current.time_headway.min(0.2)
                } else {
                    current.time_headway
                };
                let desired_gap = min_gap
                    + speed * headway
                    + speed * (speed - leader_speed)
                        / (2.0 * (current.acceleration * current.comfort_decel).sqrt());
                let interaction = -current.acceleration * (desired_gap / gap).powi(2);
                free + interaction
            }
        } else {
            current.acceleration * (1.0 - (current.speed / desired_speed.max(0.1)).powi(4))
        };
        acceleration = acceleration.clamp(-9.0, current.acceleration);

        let mut speed = (current.speed + acceleration * dt).max(0.0);
        let mut distance = current.distance + speed * dt;
        let mut state = if speed > 0.05 {
            TrafficAgentState::Driving
        } else {
            waiting_state
        };

        if let Some(limit) = stop_distance {
            if distance >= limit - 1.0e-4 {
                distance = limit;
                speed = 0.0;
                state = waiting_state;
            }
        }

        if distance >= lane_length {
            let connection = connection.or_else(|| {
                lane.connections
                    .iter()
                    .min_by_key(|connection| connection.to)
                    .cloned()
            });
            if let Some(connection) = connection {
                let blocked =
                    self.connection_blocked(connection.intersection, current.lane, id, positions);
                if blocked {
                    distance = lane_length - 0.4;
                    speed = 0.0;
                    state = waiting_state;
                } else if self.graph.lanes.contains_key(&connection.to) {
                    distance = (distance - lane_length).max(0.0);
                    let new_lane = connection.to;
                    let new_length = self
                        .graph
                        .lane(new_lane)
                        .map(|lane| lane.length())
                        .unwrap_or(0.0);
                    self.agents[index].lane = new_lane;
                    self.agents[index].distance = distance.min(new_length);
                    self.agents[index].speed = speed;
                    self.agents[index].state = TrafficAgentState::Driving;
                    self.try_lane_change(index);
                    return;
                }
            } else {
                distance = lane_length - 0.4;
                speed = 0.0;
                state = TrafficAgentState::Finished;
            }
        }

        self.agents[index].distance = distance;
        self.agents[index].speed = speed;
        self.agents[index].state = state;
        self.try_lane_change(index);
    }

    fn choose_connection(&self, lane: &Lane, agent: &TrafficAgent) -> Option<LaneConnection> {
        if let Some(destination) = agent.destination {
            if let Some(connection) = lane.connections.iter().find(|c| c.to == destination) {
                return Some(connection.clone());
            }
        }
        lane.connections
            .iter()
            .min_by_key(|connection| connection.to)
            .cloned()
    }

    fn connection_blocked(
        &self,
        intersection: Option<IntersectionId>,
        lane: LaneId,
        agent_id: TrafficAgentId,
        positions: &[Vec3],
    ) -> bool {
        let Some(intersection) = intersection.and_then(|id| self.graph.intersection(id)) else {
            return false;
        };
        if let Some(signal) = intersection.signal.and_then(|id| self.graph.signal(id)) {
            return matches!(
                signal.lane_state(lane),
                LightState::Red | LightState::Pedestrian
            );
        }
        self.intersection_blocked(intersection.id, agent_id, lane, positions)
    }

    fn intersection_blocked(
        &self,
        intersection: IntersectionId,
        agent_id: TrafficAgentId,
        lane: LaneId,
        positions: &[Vec3],
    ) -> bool {
        let Some(intersection) = self.graph.intersection(intersection) else {
            return false;
        };
        if intersection.right_of_way == RightOfWay::Priority {
            return false;
        }
        let self_position = self
            .agent(agent_id)
            .map(|agent| agent.position(&self.graph))
            .unwrap_or(intersection.center);
        let heading = self
            .agent(agent_id)
            .map(|agent| agent.heading(&self.graph))
            .unwrap_or(Vec3::Z);
        for (index, other) in self.agents.iter().enumerate() {
            if other.id == agent_id || other.lane == lane {
                continue;
            }
            let position = positions
                .get(index)
                .copied()
                .unwrap_or(other.position(&self.graph));
            if xz(position - intersection.center).length() <= intersection.radius {
                return true;
            }
            if yields_to_right(intersection.center, heading, position)
                && xz(position - self_position).length() <= intersection.radius * 3.0
            {
                return true;
            }
        }
        false
    }

    fn try_lane_change(&mut self, index: usize) {
        let Some(target) = self.agents[index].desired_lane else {
            return;
        };
        if target == self.agents[index].lane || !self.graph.lanes.contains_key(&target) {
            self.agents[index].desired_lane = None;
            return;
        }
        let current_lane = self.agents[index].lane;
        let allowed = self
            .graph
            .lane(current_lane)
            .map(|lane| lane.left_lane == Some(target) || lane.right_lane == Some(target))
            .unwrap_or(false);
        if !allowed {
            self.agents[index].desired_lane = None;
            return;
        }
        let position = self
            .graph
            .lane(current_lane)
            .map(|lane| lane.position_at(self.agents[index].distance))
            .unwrap_or(Vec3::ZERO);
        let Some(target_lane) = self.graph.lane(target) else {
            self.agents[index].desired_lane = None;
            return;
        };
        let projected = target_lane.project_distance(position);
        let half_length = self.agents[index].length * 0.5 + 1.0;
        let blocked = self.agents.iter().enumerate().any(|(other_index, other)| {
            if other_index == index || other.parked || other.lane != target {
                return false;
            }
            (other.distance - projected).abs() <= half_length + other.length * 0.5
        });
        if blocked {
            return;
        }
        self.agents[index].lane = target;
        self.agents[index].distance = projected;
        self.agents[index].desired_lane = None;
    }

    fn resolve_parking(&mut self, index: usize) {
        let Some(parking_id) = self.agents[index].parking else {
            return;
        };
        if self.agents[index].parked {
            return;
        }
        let Some(lane) = self.graph.lane(self.agents[index].lane) else {
            return;
        };
        let Some(spot) = self.graph.parking(parking_id).cloned() else {
            return;
        };
        let target_distance = lane.project_distance(spot.position);
        if (self.agents[index].distance - target_distance).abs() <= 0.6
            && self.agents[index].speed <= 0.3
        {
            if let Some(spot) = self.graph.parking_mut(parking_id) {
                spot.occupied_by = Some(self.agents[index].id);
            }
            self.agents[index].parked = true;
            self.agents[index].speed = 0.0;
            self.agents[index].state = TrafficAgentState::Parked;
            self.agents[index].distance = target_distance;
        }
    }

    pub fn release_parking(&mut self, parking_id: ParkingId) -> bool {
        if let Some(spot) = self.graph.parking_mut(parking_id) {
            if let Some(agent_id) = spot.occupied_by.take() {
                if let Some(index) = self.index.get(&agent_id).copied() {
                    self.agents[index].parked = false;
                    self.agents[index].parking = None;
                    self.agents[index].state = TrafficAgentState::Driving;
                }
                return true;
            }
        }
        false
    }

    fn agent_mut(&mut self, id: TrafficAgentId) -> Option<&mut TrafficAgent> {
        let index = *self.index.get(&id)?;
        self.agents.get_mut(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn straight_lane(graph: &mut LaneGraph, length: f32) -> LaneId {
        graph.add_lane(vec![Vec3::ZERO, Vec3::new(length, 0.0, 0.0)], 3.5, 12.0)
    }

    #[test]
    fn lane_following_advances_distance() {
        let mut graph = LaneGraph::new();
        let lane = straight_lane(&mut graph, 40.0);
        let mut sim = TrafficSim::new(graph);
        let id = sim.spawn(lane, 0.0, 5.0).unwrap();
        for _ in 0..120 {
            sim.step(1.0 / 60.0);
        }
        let agent = sim.agent(id).unwrap();
        assert!(agent.distance > 5.0, "distance {}", agent.distance);
        assert!(agent.speed <= agent.max_speed);
    }

    #[test]
    fn following_keeps_a_gap() {
        let mut graph = LaneGraph::new();
        let lane = straight_lane(&mut graph, 400.0);
        let mut sim = TrafficSim::new(graph);
        let _lead = sim.spawn(lane, 20.0, 2.0).unwrap();
        let _follow = sim.spawn(lane, 5.0, 8.0).unwrap();
        for _ in 0..600 {
            sim.step(1.0 / 60.0);
        }
        let mut distances: Vec<f32> = sim.agents().iter().map(|a| a.distance).collect();
        distances.sort_by(|a, b| a.total_cmp(b));
        if distances.len() == 2 {
            assert!(
                distances[1] - distances[0] >= 1.5,
                "positions {distances:?}"
            );
        }
    }

    #[test]
    fn signal_cycles_and_prioritises_pedestrians() {
        let mut signal = TrafficSignal::new(
            SignalId(1),
            vec![
                SignalPhase::green("ns-green", 2.0, vec![LaneId(1)]),
                SignalPhase::yellow("ns-yellow", 1.0, vec![LaneId(1)]),
                SignalPhase::all_red("all-red", 1.0),
                SignalPhase::pedestrian("ped", 2.0, CrossingId(1)),
            ],
        );
        assert_eq!(signal.lane_state(LaneId(1)), LightState::Green);
        signal.advance(2.0);
        assert_eq!(signal.lane_state(LaneId(1)), LightState::Yellow);
        signal.advance(1.0);
        assert_eq!(signal.lane_state(LaneId(1)), LightState::Red);
        signal.request_pedestrian();
        signal.advance(1.0);
        assert_eq!(
            signal.current_phase().unwrap().kind,
            SignalPhaseKind::PedestrianGreen
        );
        assert_eq!(signal.lane_state(LaneId(1)), LightState::Red);
        assert_eq!(signal.crossing_state(CrossingId(1)), LightState::Pedestrian);
        signal.advance(2.0);
        assert_eq!(signal.crossing_state(CrossingId(1)), LightState::Red);
    }

    #[test]
    fn right_of_way_yields_to_the_right() {
        let center = Vec3::ZERO;
        let heading = Vec3::Z; // north
        assert!(yields_to_right(center, heading, Vec3::new(5.0, 0.0, 0.0)));
        assert!(!yields_to_right(center, heading, Vec3::new(-5.0, 0.0, 0.0)));
    }

    #[test]
    fn unsignalized_intersection_yields_to_occupant() {
        let mut graph = LaneGraph::new();
        let north_south = graph.add_lane(
            vec![Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 0.0, -10.0)],
            3.5,
            10.0,
        );
        let east_west = graph.add_lane(
            vec![Vec3::new(10.0, 0.0, 0.0), Vec3::new(-10.0, 0.0, 0.0)],
            3.5,
            10.0,
        );
        let intersection = graph.add_intersection(Vec3::ZERO, 4.0, RightOfWay::Yield);
        assert!(graph.connect(north_south, east_west, Some(intersection), 18.0));
        assert!(graph.connect(east_west, north_south, Some(intersection), 18.0));
        let mut sim = TrafficSim::new(graph);
        let approaching = sim.spawn(north_south, 4.0, 2.0).unwrap();
        let occupant = sim.spawn(east_west, 10.0, 0.0).unwrap();
        assert!(sim.yield_required(approaching));
        // Remove the occupant directly in this unit test and verify the
        // approach is clear.
        sim.agents.retain(|agent| agent.id != occupant);
        sim.index.clear();
        for (index, agent) in sim.agents.iter().enumerate() {
            sim.index.insert(agent.id, index);
        }
        assert!(!sim.yield_required(approaching));
    }

    #[test]
    fn parking_reserves_and_releases_a_spot() {
        let mut graph = LaneGraph::new();
        let lane = straight_lane(&mut graph, 40.0);
        let spot = graph.add_parking(Vec3::new(35.0, 0.0, 0.0), Vec3::X, 2.5, 5.0, Some(lane));
        let mut sim = TrafficSim::new(graph);
        let id = sim.spawn(lane, 20.0, 3.0).unwrap();
        assert!(sim.request_parking(id, spot));
        for _ in 0..1200 {
            sim.step(1.0 / 60.0);
            if sim.agent(id).map(|agent| agent.parked).unwrap_or(false) {
                break;
            }
        }
        assert!(sim.agent(id).unwrap().parked, "agent did not park");
        assert_eq!(sim.graph().parking(spot).unwrap().occupied_by, Some(id));
        assert!(sim.release_parking(spot));
        assert!(!sim.agent(id).unwrap().parked);
    }

    #[test]
    fn pedestrian_request_turns_vehicles_red() {
        let mut graph = LaneGraph::new();
        let lane = straight_lane(&mut graph, 40.0);
        let crossing = graph.add_crossing(Vec3::new(20.0, 0.0, 0.0), 4.0, 6.0, None);
        let signal = graph.add_signal(vec![
            SignalPhase::green("cars", 1.0, vec![lane]),
            SignalPhase::pedestrian("ped", 2.0, crossing),
        ]);
        if let Some(entry) = graph.crossing_mut(crossing) {
            entry.signal = Some(signal);
        }
        let mut sim = TrafficSim::new(graph);
        assert!(sim.request_pedestrian_crossing(crossing));
        for _ in 0..4 {
            sim.step(0.25);
        }
        assert_eq!(
            sim.graph().signal(signal).unwrap().lane_state(lane),
            LightState::Red
        );
        assert!(sim.begin_pedestrian_crossing(crossing));
        assert_eq!(sim.graph().crossing(crossing).unwrap().occupied, 1);
        assert!(sim.end_pedestrian_crossing(crossing));
        assert_eq!(sim.graph().crossing(crossing).unwrap().occupied, 0);
    }

    #[test]
    fn lane_change_is_gap_checked() {
        let mut graph = LaneGraph::new();
        let left = straight_lane(&mut graph, 50.0);
        let right = straight_lane(&mut graph, 50.0);
        graph.set_lane_neighbours(Some(left), Some(right));
        let mut sim = TrafficSim::new(graph);
        let id = sim.spawn(right, 10.0, 4.0).unwrap();
        let blocker = sim.spawn(left, 10.0, 0.0).unwrap();
        assert!(sim.request_lane_change(id, left));
        sim.step(1.0 / 60.0);
        assert_eq!(sim.agent(id).unwrap().lane, right);
        // Remove the blocker and retry.
        sim.agents.retain(|agent| agent.id != blocker);
        sim.index.clear();
        for (index, agent) in sim.agents.iter().enumerate() {
            sim.index.insert(agent.id, index);
        }
        assert!(sim.request_lane_change(id, left));
        sim.step(1.0 / 60.0);
        assert_eq!(sim.agent(id).unwrap().lane, left);
    }
}
