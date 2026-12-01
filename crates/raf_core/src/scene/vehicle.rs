//! Runtime types shared by the vehicle solver, scripting and editor telemetry.
//!
//! Authoring data lives in [`crate::scene::joint::VehicleConfig`]. The body
//! mass is never duplicated here: [`crate::scene::RigidBody::mass`] is the
//! single mass source, and the solver derives inertia from that mass and the
//! body/wheel geometry.

use crate::scene::joint::MAX_VEHICLE_WHEELS;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Maximum number of simultaneously simulated / reported vehicles.
pub const MAX_VEHICLE_TELEMETRY: usize = 256;

/// Runtime vehicle input for one fixed step. Values are clamped by the solver.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VehicleControls {
    /// 0..1 forward throttle.
    pub throttle: f32,
    /// 0..1 service brake.
    pub brake: f32,
    /// 0..1 handbrake.
    pub handbrake: f32,
    /// -1 (left) .. 1 (right).
    pub steer: f32,
}

impl VehicleControls {
    /// Canonical project action/axis names consumed by the runtime.
    ///
    /// Steering also accepts the digital `wheeled.steer_left` and
    /// `wheeled.steer_right` actions when the analog axis is absent.
    pub const THROTTLE_ACTION: &'static str = "wheeled.throttle";
    pub const THROTTLE_AXIS: &'static str = "wheeled.throttle";
    pub const STEER_AXIS: &'static str = "wheeled.steer";
    pub const STEER_LEFT_ACTION: &'static str = "wheeled.steer_left";
    pub const STEER_RIGHT_ACTION: &'static str = "wheeled.steer_right";
    pub const BRAKE_ACTION: &'static str = "wheeled.brake";
    pub const BRAKE_AXIS: &'static str = "wheeled.brake";
    pub const HANDBRAKE_ACTION: &'static str = "wheeled.handbrake";

    pub const ALL_ACTIONS: [&'static str; 5] = [
        Self::THROTTLE_ACTION,
        Self::STEER_LEFT_ACTION,
        Self::STEER_RIGHT_ACTION,
        Self::BRAKE_ACTION,
        Self::HANDBRAKE_ACTION,
    ];

    /// Returns controls with every value finite and inside its documented range.
    pub fn sanitized(self) -> Self {
        Self {
            throttle: unit(self.throttle),
            brake: unit(self.brake),
            handbrake: unit(self.handbrake),
            steer: if self.steer.is_finite() {
                self.steer.clamp(-1.0, 1.0)
            } else {
                0.0
            },
        }
    }

    pub fn is_zero(self) -> bool {
        self.throttle == 0.0
            && self.brake == 0.0
            && self.handbrake == 0.0
            && self.steer == 0.0
    }

    /// Validates authored/script controls without silently clamping them.
    pub fn validate(self) -> Result<(), &'static str> {
        if !self.throttle.is_finite()
            || !self.brake.is_finite()
            || !self.handbrake.is_finite()
            || !self.steer.is_finite()
        {
            return Err("Vehicle controls must be finite");
        }
        if !(0.0..=1.0).contains(&self.throttle)
            || !(0.0..=1.0).contains(&self.brake)
            || !(0.0..=1.0).contains(&self.handbrake)
        {
            return Err("Vehicle throttle, brake and handbrake must be within 0..1");
        }
        if !(-1.0..=1.0).contains(&self.steer) {
            return Err("Vehicle steering must be within -1..1");
        }
        Ok(())
    }
}

fn unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Retained, serializable-by-host state for one vehicle simulation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VehicleState {
    pub wheel_count: usize,
    pub steering: f32,
    /// Selected forward gear index. Reverse keeps index 0 and sets 'reverse'.
    pub gear: usize,
    /// Automatic reverse state. There is no dedicated reverse key: holding the
    /// service brake at a standstill engages it, and throttle releases it.
    pub reverse: bool,
    pub engine_rpm: f32,
    /// Current body speed in m/s.
    pub speed: f32,
    /// Body velocity projected onto the vehicle forward axis.
    pub forward_speed: f32,
    /// Current suspension compression per wheel, clamped to its travel.
    pub wheel_compression: [f32; MAX_VEHICLE_WHEELS],
    /// Ground contact per wheel. This is the wheel "contact" flag telemetry.
    pub wheel_grounded: [bool; MAX_VEHICLE_WHEELS],
    /// Wheel surface angular speed in rad/s, derived from contact speed.
    pub wheel_angular_velocity: [f32; MAX_VEHICLE_WHEELS],
    pub suspension_force: [f32; MAX_VEHICLE_WHEELS],
    /// Tire normal load after bounded lateral/longitudinal load transfer.
    pub wheel_normal_force: [f32; MAX_VEHICLE_WHEELS],
}

impl Default for VehicleState {
    fn default() -> Self {
        Self {
            wheel_count: 0,
            steering: 0.0,
            gear: 0,
            reverse: false,
            engine_rpm: 0.0,
            speed: 0.0,
            forward_speed: 0.0,
            wheel_compression: [0.0; MAX_VEHICLE_WHEELS],
            wheel_grounded: [false; MAX_VEHICLE_WHEELS],
            wheel_angular_velocity: [0.0; MAX_VEHICLE_WHEELS],
            suspension_force: [0.0; MAX_VEHICLE_WHEELS],
            wheel_normal_force: [0.0; MAX_VEHICLE_WHEELS],
        }
    }
}

/// Why a vehicle component could not be simulated this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VehicleIssue {
    /// The body is static, disabled or a character controller.
    NotDynamic,
    /// `RigidBody.mass` is missing, non-finite or not positive.
    InvalidMass,
    /// The authored vehicle configuration failed validation.
    InvalidConfig,
    /// The rigid-body transform is non-finite.
    InvalidTransform,
    /// The global vehicle simulation budget was exceeded.
    BudgetExceeded,
}

impl VehicleIssue {
    /// Stable i18n key suffix; hosts map it to a localized message.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::NotDynamic => "not_dynamic",
            Self::InvalidMass => "invalid_mass",
            Self::InvalidConfig => "invalid_config",
            Self::InvalidTransform => "invalid_transform",
            Self::BudgetExceeded => "budget_exceeded",
        }
    }
}

/// Immutable telemetry snapshot for HUD, inspector and Rhai.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VehicleTelemetry {
    pub body: Uuid,
    /// `RigidBody.mass` used by the solver. Zero when the body mass is invalid.
    pub mass: f32,
    pub valid: bool,
    pub issue: Option<VehicleIssue>,
    pub wheel_count: usize,
    pub speed: f32,
    pub forward_speed: f32,
    pub engine_rpm: f32,
    pub gear: usize,
    pub reverse: bool,
    pub steering: f32,
    pub wheel_compression: [f32; MAX_VEHICLE_WHEELS],
    pub wheel_contact: [bool; MAX_VEHICLE_WHEELS],
    pub wheel_angular_velocity: [f32; MAX_VEHICLE_WHEELS],
    pub suspension_force: [f32; MAX_VEHICLE_WHEELS],
    pub wheel_normal_force: [f32; MAX_VEHICLE_WHEELS],
}

impl Default for VehicleTelemetry {
    fn default() -> Self {
        Self {
            body: Uuid::nil(),
            mass: 0.0,
            valid: false,
            issue: None,
            wheel_count: 0,
            speed: 0.0,
            forward_speed: 0.0,
            engine_rpm: 0.0,
            gear: 0,
            reverse: false,
            steering: 0.0,
            wheel_compression: [0.0; MAX_VEHICLE_WHEELS],
            wheel_contact: [false; MAX_VEHICLE_WHEELS],
            wheel_angular_velocity: [0.0; MAX_VEHICLE_WHEELS],
            suspension_force: [0.0; MAX_VEHICLE_WHEELS],
            wheel_normal_force: [0.0; MAX_VEHICLE_WHEELS],
        }
    }
}

impl VehicleTelemetry {
    pub fn from_state(body: Uuid, mass: f32, state: &VehicleState) -> Self {
        let wheel_count = state.wheel_count.min(MAX_VEHICLE_WHEELS);
        Self {
            body,
            mass,
            valid: true,
            issue: None,
            wheel_count,
            speed: state.speed,
            forward_speed: state.forward_speed,
            engine_rpm: state.engine_rpm,
            gear: state.gear,
            reverse: state.reverse,
            steering: state.steering,
            wheel_compression: state.wheel_compression,
            wheel_contact: state.wheel_grounded,
            wheel_angular_velocity: state.wheel_angular_velocity,
            suspension_force: state.suspension_force,
            wheel_normal_force: state.wheel_normal_force,
        }
    }

    /// Invalid/unsimulated snapshot. `wheel_count` is still authored data.
    pub fn invalid(body: Uuid, mass: f32, wheel_count: usize, issue: VehicleIssue) -> Self {
        Self {
            body,
            mass,
            valid: false,
            issue: Some(issue),
            wheel_count: wheel_count.min(MAX_VEHICLE_WHEELS),
            ..Self::default()
        }
    }

    pub fn is_finite(&self) -> bool {
        self.body != Uuid::nil()
            && self.mass.is_finite()
            && self.speed.is_finite()
            && self.forward_speed.is_finite()
            && self.engine_rpm.is_finite()
            && self.steering.is_finite()
            && self.wheel_compression.iter().all(|value| value.is_finite())
            && self
                .wheel_angular_velocity
                .iter()
                .all(|value| value.is_finite())
            && self.suspension_force.iter().all(|value| value.is_finite())
            && self
                .wheel_normal_force
                .iter()
                .all(|value| value.is_finite())
    }

    pub fn contact_count(&self) -> usize {
        self.wheel_contact
            .iter()
            .take(self.wheel_count.min(MAX_VEHICLE_WHEELS))
            .filter(|contact| **contact)
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::joint::{
        VehicleConfig, MAX_REVERSE_GEAR_RATIO, MAX_TIRE_LOAD_TRANSFER,
        MAX_TIRE_PEAK_SLIP_ANGLE, MAX_TIRE_SLIP_FALLOFF,
    };

    #[test]
    fn vehicle_defaults_expose_bounded_reverse_and_tire_settings() {
        let vehicle = VehicleConfig::default();
        assert!(vehicle.validate().is_ok());
        assert!(vehicle.reverse_ratio > 0.0);
        assert!(vehicle.reverse_ratio <= MAX_REVERSE_GEAR_RATIO);
        assert!(vehicle.reverse_max_speed > 0.0);
        assert!(vehicle.tire_peak_slip_angle > 0.0);
        assert!(vehicle.tire_peak_slip_angle <= MAX_TIRE_PEAK_SLIP_ANGLE);
        assert!(vehicle.tire_slip_falloff >= 0.0);
        assert!(vehicle.tire_slip_falloff <= MAX_TIRE_SLIP_FALLOFF);
        assert!(vehicle.tire_load_transfer >= 0.0);
        assert!(vehicle.tire_load_transfer <= MAX_TIRE_LOAD_TRANSFER);
        assert!(vehicle.center_of_mass_height > 0.0);
    }

    #[test]
    fn vehicle_validation_rejects_invalid_reverse_and_tire_settings() {
        let mut vehicle = VehicleConfig::default();
        vehicle.reverse_ratio = 0.0;
        assert!(vehicle.validate().is_err());
        vehicle.reverse_ratio = MAX_REVERSE_GEAR_RATIO * 2.0;
        assert!(vehicle.validate().is_err());

        vehicle = VehicleConfig::default();
        vehicle.reverse_max_speed = 0.0;
        assert!(vehicle.validate().is_err());
        vehicle.reverse_max_speed = f32::INFINITY;
        assert!(vehicle.validate().is_err());

        vehicle = VehicleConfig::default();
        vehicle.tire_peak_slip_angle = 0.0;
        assert!(vehicle.validate().is_err());
        vehicle.tire_peak_slip_angle = MAX_TIRE_PEAK_SLIP_ANGLE * 2.0;
        assert!(vehicle.validate().is_err());

        vehicle = VehicleConfig::default();
        vehicle.tire_slip_falloff = -0.1;
        assert!(vehicle.validate().is_err());
        vehicle.tire_slip_falloff = MAX_TIRE_SLIP_FALLOFF + 0.05;
        assert!(vehicle.validate().is_err());

        vehicle = VehicleConfig::default();
        vehicle.tire_load_transfer = -0.1;
        assert!(vehicle.validate().is_err());
        vehicle.tire_load_transfer = MAX_TIRE_LOAD_TRANSFER + 0.1;
        assert!(vehicle.validate().is_err());

        vehicle = VehicleConfig::default();
        vehicle.center_of_mass_height = 0.0;
        assert!(vehicle.validate().is_err());
        vehicle.center_of_mass_height = 10.0;
        assert!(vehicle.validate().is_err());
    }

    #[test]
    fn vehicle_telemetry_carries_reverse_and_normal_load() {
        let mut state = VehicleState {
            wheel_count: 4,
            reverse: true,
            ..VehicleState::default()
        };
        state.wheel_normal_force[0] = 1_500.0;
        let telemetry =
            VehicleTelemetry::from_state(Uuid::from_u128(1), 1_200.0, &state);
        assert!(telemetry.valid);
        assert!(telemetry.reverse);
        assert_eq!(telemetry.wheel_normal_force[0], 1_500.0);
        assert!(telemetry.is_finite());

        let invalid = VehicleTelemetry::invalid(
            Uuid::nil(),
            0.0,
            4,
            VehicleIssue::InvalidMass,
        );
        assert!(!invalid.valid);
        assert!(!invalid.reverse);
        assert_eq!(invalid.wheel_normal_force, [0.0; MAX_VEHICLE_WHEELS]);
    }
}
