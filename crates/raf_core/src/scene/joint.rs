//! Authored constraints between bodies. Anchors and axes are in local space.
//!
//! `JointKind::Fixed`, `Hinge`, `Slider` and `Ball` are solved by the original
//! impulse solver. `Spring`, `Rope`, `Weld`, `Motor`, `Distance`, `ConeTwist`
//! and `Breakable` carry the extended settings below and are solved by the
//! runtime constraint solver.
use glam::Vec3;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Joint count budget per authored entity. Matches the scripting/editor limit.
pub const MAX_JOINTS_PER_BODY: usize = 32;
/// Global authored joint budget consumed by the runtime solvers.
pub const MAX_JOINT_COUNT: usize = 16_384;
/// Upper bound accepted for authored spring stiffness (N/m or N m/rad).
pub const MAX_JOINT_STIFFNESS: f32 = 1.0e7;
/// Upper bound accepted for authored spring damping (N s/m or N m s/rad).
pub const MAX_JOINT_DAMPING: f32 = 1.0e6;
/// Upper bound accepted for a motor force/torque limit.
pub const MAX_JOINT_MOTOR_FORCE: f32 = 1.0e9;
/// Upper bound accepted for a one-step break impulse.
pub const MAX_JOINT_BREAK_IMPULSE: f32 = 1.0e9;
/// Upper bound accepted for a break force/torque.
pub const MAX_JOINT_BREAK_FORCE: f32 = 1.0e10;
/// Upper bound accepted for a rope/distance rest length.
pub const MAX_JOINT_REST_LENGTH: f32 = 1.0e5;

/// Vehicle budgets. The runtime keeps fixed-size wheel state, so this is a hard
/// bound rather than a display preference.
pub const MAX_VEHICLE_WHEELS: usize = 8;
/// Maximum number of authored points in an engine torque curve.
pub const MAX_ENGINE_TORQUE_POINTS: usize = 32;
/// Maximum number of forward gears.
pub const MAX_VEHICLE_GEARS: usize = 16;
/// Upper bound accepted for suspension spring stiffness (N/m).
pub const MAX_SUSPENSION_STIFFNESS: f32 = 1.0e8;
/// Upper bound accepted for suspension damping (N s/m).
pub const MAX_SUSPENSION_DAMPING: f32 = 1.0e7;
/// Upper bound accepted for tire friction.
pub const MAX_TIRE_FRICTION: f32 = 10.0;
/// Upper bound accepted for anti-roll stiffness.
pub const MAX_ANTI_ROLL_STIFFNESS: f32 = 1.0e8;
/// Upper bound accepted for the reverse gear ratio magnitude.
pub const MAX_REVERSE_GEAR_RATIO: f32 = 100.0;
/// Upper bound accepted for the automatic reverse speed limit in m/s.
pub const MAX_REVERSE_SPEED: f32 = 100.0;
/// Upper bound accepted for the tire slip angle at peak grip, in radians.
pub const MAX_TIRE_PEAK_SLIP_ANGLE: f32 = 1.5;
/// Maximum fraction of grip the simple slip curve may shed past the peak.
pub const MAX_TIRE_SLIP_FALLOFF: f32 = 0.9;
/// Upper bound accepted for the dimensionless load-transfer gain.
pub const MAX_TIRE_LOAD_TRANSFER: f32 = 2.0;
/// Upper bound accepted for the center-of-mass height used by load transfer.
pub const MAX_CENTER_OF_MASS_HEIGHT: f32 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JointKind {
    Fixed,
    Hinge,
    Slider,
    Ball,
    Spring,
    /// Maximum-distance link. It pulls when longer than `rest_length` and
    /// never pushes when slack.
    Rope,
    /// Rigid six-degree-of-freedom link.
    Weld,
    /// Hinge with an optional angular target or target velocity.
    Motor,
    /// Fixed-distance link. Pulls and pushes to hold `rest_length`.
    Distance,
    /// Ball joint with optional swing-cone and twist limits.
    ConeTwist,
    /// Rigid link that can be detached when its impulse/force threshold is hit.
    Breakable,
}

impl JointKind {
    /// Kinds handled by the extended deterministic solver.
    pub const fn uses_extended_solver(self) -> bool {
        matches!(
            self,
            Self::Spring
                | Self::Rope
                | Self::Weld
                | Self::Motor
                | Self::Distance
                | Self::ConeTwist
                | Self::Breakable
        )
    }

    /// Stable authoring labels used by inspectors and scripts.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Fixed => "fixed",
            Self::Hinge => "hinge",
            Self::Slider => "slider",
            Self::Ball => "ball",
            Self::Spring => "spring",
            Self::Rope => "rope",
            Self::Weld => "weld",
            Self::Motor => "motor",
            Self::Distance => "distance",
            Self::ConeTwist => "cone_twist",
            Self::Breakable => "breakable",
        }
    }

    pub const ALL: [Self; 11] = [
        Self::Fixed,
        Self::Hinge,
        Self::Slider,
        Self::Ball,
        Self::Spring,
        Self::Rope,
        Self::Weld,
        Self::Motor,
        Self::Distance,
        Self::ConeTwist,
        Self::Breakable,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct JointMotor {
    /// Target in rad/s for a hinge, or m/s for a slider.
    pub velocity: f32,
    /// Maximum torque in N m for a hinge, or force in N for a slider.
    pub max_force: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhysicsJoint {
    pub target: Uuid,
    pub kind: JointKind,
    pub local_anchor: Vec3,
    pub target_anchor: Vec3,
    pub local_axis: Vec3,
    pub target_axis: Vec3,
    /// Radians for a hinge or a cone swing angle, meters for a slider.
    pub limits: Option<[f32; 2]>,
    pub motor: Option<JointMotor>,
    pub rest_length: f32,
    pub stiffness: f32,
    pub damping: f32,
    /// Linear impulse threshold in N s or angular impulse threshold in N m s.
    pub break_impulse: Option<f32>,
    /// Optional angular target in radians for `JointKind::Motor`. When absent,
    /// `motor.velocity` is used as a target speed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motor_target: Option<f32>,
    /// Twist limits in radians for `JointKind::ConeTwist`, around the joint axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub twist_limits: Option<[f32; 2]>,
    /// Force threshold in N (linear) or N m (angular) used to detach the joint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub break_force: Option<f32>,
}

impl PhysicsJoint {
    pub fn new(target: Uuid, kind: JointKind, local_anchor: Vec3, target_anchor: Vec3) -> Self {
        Self {
            target,
            kind,
            local_anchor,
            target_anchor,
            local_axis: Vec3::X,
            target_axis: Vec3::X,
            limits: None,
            motor: None,
            rest_length: 0.0,
            stiffness: 20.0,
            damping: 2.0,
            break_impulse: None,
            motor_target: None,
            twist_limits: None,
            break_force: None,
        }
    }

    /// Convenience constructor for the distance-based extended links.
    pub fn link(
        target: Uuid,
        kind: JointKind,
        local_anchor: Vec3,
        target_anchor: Vec3,
        rest_length: f32,
    ) -> Self {
        let mut joint = Self::new(target, kind, local_anchor, target_anchor);
        joint.rest_length = rest_length;
        joint
    }

    /// First validation failure, or `None` when the joint is safe to solve.
    pub fn validation_error(&self) -> Option<&'static str> {
        if !self.local_anchor.is_finite() || !self.target_anchor.is_finite() {
            return Some("Joint anchors must be finite");
        }
        if self.local_axis.try_normalize().is_none()
            || self.target_axis.try_normalize().is_none()
        {
            return Some("Joint axes must be non-zero and finite");
        }
        if self
            .limits
            .is_some_and(|[min, max]| !min.is_finite() || !max.is_finite() || min > max)
        {
            return Some("Joint limits must be finite and ordered");
        }
        if self.twist_limits.is_some_and(|[min, max]| {
            !min.is_finite()
                || !max.is_finite()
                || min > max
                || min < -std::f32::consts::PI
                || max > std::f32::consts::PI
        }) {
            return Some("Joint twist limits must be finite, ordered and within +/-PI");
        }
        if self.motor.is_some_and(|motor| {
            !motor.velocity.is_finite()
                || !motor.max_force.is_finite()
                || motor.max_force < 0.0
                || motor.max_force > MAX_JOINT_MOTOR_FORCE
        }) {
            return Some("Joint motor speed/force is invalid");
        }
        if self
            .motor_target
            .is_some_and(|target| !target.is_finite())
        {
            return Some("Joint motor target must be finite");
        }
        if !nonnegative(self.rest_length) || self.rest_length > MAX_JOINT_REST_LENGTH {
            return Some("Joint rest length is outside the supported range");
        }
        if !nonnegative(self.stiffness) || self.stiffness > MAX_JOINT_STIFFNESS {
            return Some("Joint stiffness is outside the supported range");
        }
        if !nonnegative(self.damping) || self.damping > MAX_JOINT_DAMPING {
            return Some("Joint damping is outside the supported range");
        }
        if self.break_impulse.is_some_and(|value| {
            !value.is_finite() || value <= 0.0 || value > MAX_JOINT_BREAK_IMPULSE
        }) {
            return Some("Joint break impulse is outside the supported range");
        }
        if self.break_force.is_some_and(|value| {
            !value.is_finite() || value <= 0.0 || value > MAX_JOINT_BREAK_FORCE
        }) {
            return Some("Joint break force is outside the supported range");
        }
        None
    }

    pub fn is_valid(&self) -> bool {
        self.validation_error().is_none()
    }
}

fn nonnegative(value: f32) -> bool {
    value.is_finite() && value >= 0.0
}

/// One point of an engine torque curve. The runtime interpolates linearly
/// between points and clamps at the first/last point.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TorquePoint {
    pub rpm: f32,
    pub torque: f32,
}

/// Per-wheel vehicle authoring data. Local positions are relative to the body
/// origin. A wheel is attached by a raycast suspension, so no mesh collider is
/// required.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WheelConfig {
    /// Mount point in body-local space.
    pub local_position: Vec3,
    pub radius: f32,
    /// Distance from the mount to the wheel center at full droop.
    pub suspension_rest_length: f32,
    /// Maximum upward suspension compression from the rest length.
    pub suspension_travel: f32,
    pub suspension_stiffness: f32,
    pub suspension_damping: f32,
    pub tire_friction: f32,
    pub steer: bool,
    pub drive: bool,
    pub brake: bool,
    /// Anti-roll coefficient for the left/right wheel on the same axle.
    /// Zero disables the bar for this wheel.
    pub anti_roll: f32,
}

impl Default for WheelConfig {
    fn default() -> Self {
        Self {
            local_position: Vec3::ZERO,
            radius: 0.34,
            suspension_rest_length: 0.35,
            suspension_travel: 0.22,
            suspension_stiffness: 32_000.0,
            suspension_damping: 2_800.0,
            tire_friction: 1.0,
            steer: false,
            drive: false,
            brake: true,
            anti_roll: 0.0,
        }
    }
}

impl WheelConfig {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.local_position.is_finite() {
            return Err("Wheel local position must be finite");
        }
        if !self.radius.is_finite() || !(0.01..=5.0).contains(&self.radius) {
            return Err("Wheel radius must be within 0.01..5");
        }
        if !self.suspension_rest_length.is_finite()
            || !(0.01..=5.0).contains(&self.suspension_rest_length)
        {
            return Err("Wheel suspension rest length must be within 0.01..5");
        }
        if !self.suspension_travel.is_finite() || !(0.0..=5.0).contains(&self.suspension_travel) {
            return Err("Wheel suspension travel must be within 0..5");
        }
        if !self.suspension_stiffness.is_finite()
            || self.suspension_stiffness <= 0.0
            || self.suspension_stiffness > MAX_SUSPENSION_STIFFNESS
        {
            return Err("Wheel suspension stiffness is outside the supported range");
        }
        if !self.suspension_damping.is_finite()
            || self.suspension_damping < 0.0
            || self.suspension_damping > MAX_SUSPENSION_DAMPING
        {
            return Err("Wheel suspension damping is outside the supported range");
        }
        if !self.tire_friction.is_finite()
            || !(0.0..=MAX_TIRE_FRICTION).contains(&self.tire_friction)
        {
            return Err("Wheel tire friction is outside the supported range");
        }
        if !self.anti_roll.is_finite()
            || self.anti_roll < 0.0
            || self.anti_roll > MAX_ANTI_ROLL_STIFFNESS
        {
            return Err("Wheel anti-roll stiffness is outside the supported range");
        }
        Ok(())
    }
}

/// Data-driven vehicle. The runtime v1 uses raycast suspension and a simple
/// automatic gearbox; it never requires mesh colliders.
///
/// Mass is not authored here: the solver reads `RigidBody.mass` from the same
/// node and derives inertia from that mass plus the body/wheel geometry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VehicleConfig {
    /// Torque used when `torque_curve` is empty, or as the fallback value.
    pub base_torque: f32,
    pub torque_curve: Vec<TorquePoint>,
    /// Forward gear ratios, from first to highest.
    pub gears: Vec<f32>,
    pub final_drive: f32,
    pub wheelbase: f32,
    pub track: f32,
    pub max_steer_angle: f32,
    /// Steering rate in radians per second.
    pub steer_speed: f32,
    pub brake_torque: f32,
    pub handbrake_torque: f32,
    pub idle_rpm: f32,
    pub max_engine_rpm: f32,
    /// Positive magnitude of the reverse gear ratio. Reverse is automatic:
    /// holding the service brake at a standstill engages it, throttle releases
    /// it. No dedicated input key is consumed.
    pub reverse_ratio: f32,
    /// Upper bound for automatic reverse speed in m/s. Drive torque fades to
    /// zero at this speed instead of switching gears.
    pub reverse_max_speed: f32,
    /// Slip angle of peak lateral grip, in radians. The tire curve is linear
    /// until this angle and falls off smoothly beyond it.
    pub tire_peak_slip_angle: f32,
    /// Fraction of grip shed after the peak slip angle/force. `0.0` keeps a
    /// flat plateau; values near `0.9` model a strong falloff.
    pub tire_slip_falloff: f32,
    /// Dimensionless gain applied to lateral/longitudinal weight transfer.
    pub tire_load_transfer: f32,
    /// Center-of-mass height in meters used by the bounded load transfer.
    pub center_of_mass_height: f32,
    pub wheels: Vec<WheelConfig>,
}

impl Default for VehicleConfig {
    fn default() -> Self {
        let wheelbase = 2.7_f32;
        let track = 1.6_f32;
        let front = wheelbase * 0.5;
        let rear = -front;
        let half_track = track * 0.5;
        let wheel = |x: f32, z: f32, steer: bool, drive: bool| WheelConfig {
            local_position: Vec3::new(x, 0.0, z),
            steer,
            drive,
            anti_roll: 6_000.0,
            ..WheelConfig::default()
        };
        Self {
            base_torque: 300.0,
            torque_curve: Vec::new(),
            gears: vec![3.2, 2.1, 1.5, 1.15, 0.95],
            final_drive: 3.6,
            wheelbase,
            track,
            max_steer_angle: 0.55,
            steer_speed: 4.0,
            brake_torque: 1_800.0,
            handbrake_torque: 2_500.0,
            idle_rpm: 800.0,
            max_engine_rpm: 7_000.0,
            reverse_ratio: 2.8,
            reverse_max_speed: 8.0,
            tire_peak_slip_angle: 0.16,
            tire_slip_falloff: 0.18,
            tire_load_transfer: 0.35,
            center_of_mass_height: 0.45,
            wheels: vec![
                wheel(-half_track, front, true, false),
                wheel(half_track, front, true, false),
                wheel(-half_track, rear, false, true),
                wheel(half_track, rear, false, true),
            ],
        }
    }
}

impl VehicleConfig {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.base_torque.is_finite()
            || self.base_torque < 0.0
            || self.base_torque > 1.0e7
        {
            return Err("Vehicle base torque is outside the supported range");
        }
        if self.torque_curve.len() > MAX_ENGINE_TORQUE_POINTS {
            return Err("Vehicle torque curve exceeds the point budget");
        }
        let mut previous_rpm = f32::NEG_INFINITY;
        for point in &self.torque_curve {
            if !point.rpm.is_finite()
                || !point.torque.is_finite()
                || point.rpm < 0.0
                || point.rpm > self.max_engine_rpm
                || point.torque < 0.0
                || point.torque > 1.0e7
                || point.rpm <= previous_rpm
            {
                return Err("Vehicle torque curve must be ordered and within the engine range");
            }
            previous_rpm = point.rpm;
        }
        if self.gears.is_empty()
            || self.gears.len() > MAX_VEHICLE_GEARS
            || self.gears.iter().any(|gear| {
                !gear.is_finite() || *gear <= 0.0 || *gear > 100.0
            })
        {
            return Err("Vehicle gear ratios are invalid or exceed the gear budget");
        }
        if !self.final_drive.is_finite()
            || self.final_drive <= 0.0
            || self.final_drive > 100.0
        {
            return Err("Vehicle final drive must be within 0..100");
        }
        if !self.wheelbase.is_finite() || !(0.0..=100.0).contains(&self.wheelbase) {
            return Err("Vehicle wheelbase must be within 0..100");
        }
        if !self.track.is_finite() || !(0.0..=100.0).contains(&self.track) {
            return Err("Vehicle track must be within 0..100");
        }
        if !self.max_steer_angle.is_finite()
            || !(0.0..=std::f32::consts::FRAC_PI_2).contains(&self.max_steer_angle)
        {
            return Err("Vehicle steering limit must be within 0..PI/2");
        }
        if !self.steer_speed.is_finite() || self.steer_speed <= 0.0 || self.steer_speed > 100.0 {
            return Err("Vehicle steering speed must be within 0..100 rad/s");
        }
        if !self.brake_torque.is_finite()
            || self.brake_torque < 0.0
            || self.brake_torque > 1.0e7
            || !self.handbrake_torque.is_finite()
            || self.handbrake_torque < 0.0
            || self.handbrake_torque > 1.0e7
        {
            return Err("Vehicle brake torque is outside the supported range");
        }
        if !self.idle_rpm.is_finite()
            || self.idle_rpm <= 0.0
            || !self.max_engine_rpm.is_finite()
            || self.max_engine_rpm <= self.idle_rpm
            || self.max_engine_rpm > 100_000.0
        {
            return Err("Vehicle engine RPM range is invalid");
        }
        if !self.reverse_ratio.is_finite()
            || self.reverse_ratio <= 0.0
            || self.reverse_ratio > MAX_REVERSE_GEAR_RATIO
        {
            return Err("Vehicle reverse ratio is outside the supported range");
        }
        if !self.reverse_max_speed.is_finite()
            || self.reverse_max_speed <= 0.0
            || self.reverse_max_speed > MAX_REVERSE_SPEED
        {
            return Err("Vehicle reverse speed limit is outside the supported range");
        }
        if !self.tire_peak_slip_angle.is_finite()
            || !(0.01..=MAX_TIRE_PEAK_SLIP_ANGLE).contains(&self.tire_peak_slip_angle)
        {
            return Err("Vehicle tire peak slip angle is outside the supported range");
        }
        if !self.tire_slip_falloff.is_finite()
            || !(0.0..=MAX_TIRE_SLIP_FALLOFF).contains(&self.tire_slip_falloff)
        {
            return Err("Vehicle tire slip falloff is outside the supported range");
        }
        if !self.tire_load_transfer.is_finite()
            || !(0.0..=MAX_TIRE_LOAD_TRANSFER).contains(&self.tire_load_transfer)
        {
            return Err("Vehicle tire load transfer is outside the supported range");
        }
        if !self.center_of_mass_height.is_finite()
            || !(0.01..=MAX_CENTER_OF_MASS_HEIGHT).contains(&self.center_of_mass_height)
        {
            return Err("Vehicle center-of-mass height is outside the supported range");
        }
        if self.wheels.is_empty() || self.wheels.len() > MAX_VEHICLE_WHEELS {
            return Err("Vehicle wheel count is outside the supported range");
        }
        for wheel in &self.wheels {
            wheel.validate()?;
        }
        Ok(())
    }

    pub fn is_valid(&self) -> bool {
        self.validate().is_ok()
    }

    /// Clamped linear interpolation over `torque_curve`; falls back to
    /// `base_torque` when the curve is empty.
    pub fn torque_at_rpm(&self, rpm: f32) -> f32 {
        if !rpm.is_finite() || self.torque_curve.is_empty() {
            return self.base_torque;
        }
        let first = self.torque_curve[0];
        if rpm <= first.rpm {
            return first.torque;
        }
        for pair in self.torque_curve.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            if rpm <= b.rpm {
                let span = (b.rpm - a.rpm).max(f32::EPSILON);
                let t = ((rpm - a.rpm) / span).clamp(0.0, 1.0);
                return a.torque + (b.torque - a.torque) * t;
            }
        }
        self.torque_curve
            .last()
            .map(|point| point.torque)
            .unwrap_or(self.base_torque)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_joint_serialization_defaults_extended_fields() {
        let old = r#"{
            "target": "00000000-0000-0000-0000-000000000000",
            "kind": "Fixed",
            "local_anchor": [0.0, 0.0, 0.0],
            "target_anchor": [0.0, 0.0, 0.0],
            "local_axis": [1.0, 0.0, 0.0],
            "target_axis": [1.0, 0.0, 0.0],
            "limits": null,
            "motor": null,
            "rest_length": 0.0,
            "stiffness": 20.0,
            "damping": 2.0,
            "break_impulse": null
        }"#;
        let joint: PhysicsJoint = serde_json::from_str(old).unwrap();
        assert_eq!(joint.kind, JointKind::Fixed);
        assert_eq!(joint.motor_target, None);
        assert_eq!(joint.twist_limits, None);
        assert_eq!(joint.break_force, None);
        assert!(joint.is_valid());
    }

    #[test]
    fn extended_kinds_round_trip_and_are_solved_elsewhere() {
        for kind in JointKind::ALL {
            let mut joint = PhysicsJoint::new(Uuid::nil(), kind, Vec3::X, Vec3::Y);
            joint.motor_target = Some(0.5);
            joint.twist_limits = Some([-0.25, 0.25]);
            joint.break_force = Some(100.0);
            let encoded = ron::to_string(&joint).unwrap();
            let decoded: PhysicsJoint = ron::from_str(&encoded).unwrap();
            assert_eq!(decoded, joint, "{kind:?}");
            assert_eq!(kind.uses_extended_solver(), !matches!(
                kind,
                JointKind::Fixed | JointKind::Hinge | JointKind::Slider | JointKind::Ball
            ));
        }
    }

    #[test]
    fn joint_budget_validation_rejects_bad_settings() {
        let mut joint = PhysicsJoint::new(Uuid::nil(), JointKind::Rope, Vec3::ZERO, Vec3::ZERO);
        joint.rest_length = -1.0;
        assert!(joint.validation_error().is_some());
        joint.rest_length = 2.0;
        joint.stiffness = MAX_JOINT_STIFFNESS + 1.0;
        assert!(joint.validation_error().is_some());
        joint.stiffness = 20.0;
        joint.twist_limits = Some([0.5, -0.5]);
        assert!(joint.validation_error().is_some());
        joint.twist_limits = Some([-0.5, 0.5]);
        joint.motor = Some(JointMotor {
            velocity: 1.0,
            max_force: MAX_JOINT_MOTOR_FORCE * 2.0,
        });
        assert!(joint.validation_error().is_some());
    }

    #[test]
    fn vehicle_defaults_validate_and_expose_a_bounded_torque_curve() {
        let vehicle = VehicleConfig::default();
        assert!(vehicle.validate().is_ok());
        assert_eq!(vehicle.wheels.len(), 4);
        assert!(vehicle.wheels.iter().any(|wheel| wheel.steer));
        assert!(vehicle.wheels.iter().any(|wheel| wheel.drive));
        assert_eq!(vehicle.torque_at_rpm(1_000.0), vehicle.base_torque);

        let mut vehicle = VehicleConfig::default();
        vehicle.torque_curve = vec![
            TorquePoint {
                rpm: 1_000.0,
                torque: 100.0,
            },
            TorquePoint {
                rpm: 3_000.0,
                torque: 200.0,
            },
        ];
        assert!((vehicle.torque_at_rpm(2_000.0) - 150.0).abs() < 1e-4);
        assert_eq!(vehicle.torque_at_rpm(10.0), 100.0);
        assert_eq!(vehicle.torque_at_rpm(9_000.0), 200.0);
    }

    #[test]
    fn vehicle_config_has_no_duplicate_mass_source() {
        let value = serde_json::to_value(VehicleConfig::default()).unwrap();
        let object = value.as_object().expect("vehicle object");
        assert!(
            !object.contains_key("mass"),
            "RigidBody.mass is the only vehicle mass source"
        );
        assert!(object.contains_key("wheels"));
    }

    #[test]
    fn vehicle_validation_enforces_wheel_and_gear_budgets() {
        let mut vehicle = VehicleConfig::default();
        vehicle.gears.clear();
        assert!(vehicle.validate().is_err());
        vehicle = VehicleConfig::default();
        vehicle.wheels = vec![WheelConfig::default(); MAX_VEHICLE_WHEELS + 1];
        assert!(vehicle.validate().is_err());
        vehicle = VehicleConfig::default();
        vehicle.wheels[0].radius = 0.0;
        assert!(vehicle.validate().is_err());
        vehicle = VehicleConfig::default();
        vehicle.max_steer_angle = 2.0;
        assert!(vehicle.validate().is_err());
    }
}
