//! # raf_hardware
//!
//! Hardware integration layer for AuraRafi.
//!
//! Provides abstraction for communicating with external hardware
//! devices: serial ports (Arduino, ESP32, custom MCUs), sensors,
//! actuators, and future ML/robot control interfaces.
//!
//! ## Architecture
//!
//! - `serial_session` - The live bounded serial worker, JSON-line protocol,
//!   device identity, telemetry, output receipts and OTA capability discovery
//! - `sensor` - Sensor data model (temperature, distance, voltage, etc.)
//! - `actuator` - Output control (motors, servos, relays, LEDs)
//! - `robot` - Prepared robot-control types; not an active product path
//! - `ml` - Prepared training-data types; not an active product path

pub mod actuator;
pub mod board;
pub mod ml;
pub mod robot;
pub mod sensor;
pub mod serial_session;
pub mod simulated;

pub use actuator::{ActuatorCommand, ActuatorType};
pub use board::{BoardProfile, PinFunction};
pub use sensor::{SensorData, SensorType};
