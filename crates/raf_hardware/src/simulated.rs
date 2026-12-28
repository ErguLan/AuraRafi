//! In-memory device transport for testing the real serial worker end to end.
//!
//! The simulated board speaks the same version 1 newline-delimited JSON
//! protocol as the reference firmware: it answers `identify` with a `hello`
//! frame including declared outputs and OTA metadata, accepts `set` commands
//! with ACK receipts, and emits timestamped telemetry samples into the same
//! shared state machine used by a physical USB serial port.

use crate::board::BoardProfile;
use crate::serial_session::{
    new_shared_state, Device, OtaCapability, Output, SerialSession, SerialTransport,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

const SIMULATED_OTA_MAX_IMAGE_BYTES: u64 = 1_310_720;
const MAX_SIMULATED_LINE: usize = 4096;

#[derive(Default)]
struct MockBus {
    host_to_device: VecDeque<u8>,
    device_to_host: VecDeque<u8>,
}

struct MockHostTransport {
    bus: Arc<Mutex<MockBus>>,
}

impl SerialTransport for MockHostTransport {
    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), String> {
        let mut bus = self
            .bus
            .lock()
            .map_err(|_| "simulated transport lock poisoned".to_string())?;
        bus.host_to_device.extend(bytes.iter().copied());
        Ok(())
    }

    fn read_bytes(&mut self, bytes: &mut [u8]) -> Result<usize, String> {
        let mut bus = self
            .bus
            .lock()
            .map_err(|_| "simulated transport lock poisoned".to_string())?;
        let mut count = 0;
        while count < bytes.len() {
            let Some(byte) = bus.device_to_host.pop_front() else {
                break;
            };
            bytes[count] = byte;
            count += 1;
        }
        Ok(count)
    }
}

/// Device-side endpoint paired with a [`SerialSession`]. Tests and tools call
/// [`Self::pump`] to let the simulated firmware consume host commands, and
/// [`Self::emit_sample`] to publish telemetry through the real parser.
pub struct SimulatedDevice {
    profile: BoardProfile,
    bus: Arc<Mutex<MockBus>>,
    line: Vec<u8>,
    outputs: BTreeMap<String, f64>,
    firmware: String,
}

impl SimulatedDevice {
    fn new(profile: BoardProfile, bus: Arc<Mutex<MockBus>>) -> Self {
        let mut outputs = BTreeMap::new();
        if profile.led_pin.is_some() {
            outputs.insert("led".to_string(), 0.0);
        }
        Self {
            profile,
            bus,
            line: Vec::with_capacity(192),
            outputs,
            firmware: "raf-lab-1".to_string(),
        }
    }

    /// Current simulated output values keyed by declared output id.
    pub fn outputs(&self) -> &BTreeMap<String, f64> {
        &self.outputs
    }

    /// Board profile this simulated device is running.
    pub fn profile(&self) -> &BoardProfile {
        &self.profile
    }

    /// Consumes complete newline-delimited commands from the host and writes
    /// any resulting responses back to the transport. Returns the number of
    /// frames handled in this call.
    pub fn pump(&mut self) -> usize {
        let incoming = {
            let Ok(mut bus) = self.bus.lock() else {
                return 0;
            };
            let mut bytes = Vec::new();
            while let Some(byte) = bus.host_to_device.pop_front() {
                bytes.push(byte);
            }
            bytes
        };
        let mut handled = 0;
        for byte in incoming {
            if byte == b'\n' {
                if !self.line.is_empty() {
                    let line = std::mem::take(&mut self.line);
                    if let Some(reply) = self.handle_line(&line) {
                        self.push_frame(reply);
                    }
                    handled += 1;
                }
                continue;
            }
            if self.line.len() < MAX_SIMULATED_LINE {
                self.line.push(byte);
            }
        }
        handled
    }

    /// Queues one telemetry sample on the device-to-host stream.
    pub fn emit_sample(&mut self, channel: &str, value: f64, unit: &str) -> Result<(), String> {
        if channel.is_empty() || channel.len() > 64 {
            return Err("simulated sample channel must be 1..=64 characters".into());
        }
        if unit.len() > 16 {
            return Err("simulated sample unit must be at most 16 characters".into());
        }
        if !value.is_finite() {
            return Err("simulated sample value must be finite".into());
        }
        self.push_frame(json!({
            "type": "sample",
            "channel": channel,
            "value": value,
            "unit": unit
        }));
        Ok(())
    }

    fn handle_line(&mut self, line: &[u8]) -> Option<Value> {
        let frame: Value = serde_json::from_slice(line).ok()?;
        match frame.get("type").and_then(Value::as_str) {
            Some("identify") => Some(self.hello_frame()),
            Some("set") => {
                let id = frame.get("id").and_then(Value::as_u64)?;
                let output = frame.get("output").and_then(Value::as_str).unwrap_or("");
                let value = frame.get("value").and_then(Value::as_f64);
                let accepted = match (self.outputs.contains_key(output), value) {
                    (true, Some(value)) if value == 0.0 || value == 1.0 => {
                        self.outputs.insert(output.to_string(), value);
                        true
                    }
                    _ => false,
                };
                Some(json!({"type": "ack", "id": id, "ok": accepted}))
            }
            _ => None,
        }
    }

    fn hello_frame(&self) -> Value {
        let outputs: Vec<Output> = self
            .outputs
            .keys()
            .map(|id| Output {
                id: id.clone(),
                min: 0.0,
                max: 1.0,
            })
            .collect();
        let ota = OtaCapability {
            target: self.profile.target.clone(),
            max_image_bytes: SIMULATED_OTA_MAX_IMAGE_BYTES,
        };
        let device = Device {
            board: self.profile.board_name.clone(),
            firmware: self.firmware.clone(),
            outputs,
            ota: Some(ota),
        };
        let mut hello = serde_json::to_value(&device).unwrap_or_else(|_| json!({}));
        if let Some(object) = hello.as_object_mut() {
            object.insert("type".to_string(), json!("hello"));
            object.insert("protocol".to_string(), json!(1));
        }
        hello
    }

    fn push_frame(&mut self, frame: Value) {
        let Ok(mut text) = serde_json::to_string(&frame) else {
            return;
        };
        text.push('\n');
        if let Ok(mut bus) = self.bus.lock() {
            bus.device_to_host.extend(text.as_bytes().iter().copied());
        }
    }
}

/// Opens a [`SerialSession`] backed by an in-memory [`SimulatedDevice`].
///
/// The returned session uses the real worker loop, frame parser, bounded
/// history, receipt correlation and telemetry snapshot. Calling
/// [`SerialSession::identify`] and pumping the device produces the same
/// handshake and ACK path as a physical board.
pub fn open(profile: &BoardProfile) -> Result<(SerialSession, SimulatedDevice), String> {
    if profile.baud == 0 {
        return Err("A simulated board requires a positive baud rate.".into());
    }
    let bus = Arc::new(Mutex::new(MockBus::default()));
    let transport_bus = Arc::clone(&bus);
    let session = SerialSession::spawn_with_factory(new_shared_state(), move || {
        Ok(Box::new(MockHostTransport { bus: transport_bus }))
    })?;
    Ok((session, SimulatedDevice::new(profile.clone(), bus)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serial_session::Receipt;
    use std::time::{Duration, Instant};

    fn wait_until(mut condition: impl FnMut() -> bool, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if condition() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn simulated_esp32_transport_exercises_handshake_telemetry_and_output_receipts() {
        let profile = BoardProfile::esp32_devkit();
        let (mut session, mut device) = open(&profile).expect("simulated session");
        session.identify().expect("identify command queued");
        assert!(
            wait_until(
                || {
                    device.pump();
                    session.telemetry_frame().is_some_and(|frame| {
                        frame.link == "open" && frame.board.as_deref() == Some("ESP32")
                    })
                },
                Duration::from_secs(2)
            ),
            "simulated device did not complete the hello handshake"
        );
        let frame = session.telemetry_frame().expect("telemetry frame");
        assert_eq!(frame.firmware.as_deref(), Some("raf-lab-1"));
        assert_eq!(frame.outputs.len(), 1);
        assert_eq!(frame.outputs[0].id, "led");
        assert_eq!(
            frame.ota.as_ref().map(|ota| ota.target.as_str()),
            Some("esp32")
        );
        assert!(frame.channels.is_empty());

        device
            .emit_sample("analog", 1.25, "V")
            .expect("sample queued");
        assert!(
            wait_until(
                || {
                    device.pump();
                    session.telemetry_frame().is_some_and(|frame| {
                        frame.channels.iter().any(|channel| {
                            channel.channel == "analog"
                                && (channel.value - 1.25).abs() < 1e-9
                                && channel.unit == "V"
                        })
                    })
                },
                Duration::from_secs(2)
            ),
            "simulated telemetry sample was not observed"
        );
        assert_eq!(session.history().expect("history").0, 1);

        let receipt = session
            .set_output("led", 1.0)
            .expect("in-range output command");
        assert_eq!(receipt, 1);
        assert!(wait_until(
            || {
                device.pump();
                session
                    .snapshot_after(0)
                    .is_some_and(|snapshot| snapshot.receipt == Some(Receipt::Accepted(1)))
            },
            Duration::from_secs(2)
        ));
        assert_eq!(device.outputs().get("led"), Some(&1.0));
        assert!(session.set_output("led", 2.0).is_err());

        let json = serde_json::to_value(session.telemetry_frame().expect("frame"))
            .expect("telemetry serializes");
        assert_eq!(json["board"], "ESP32");
        assert_eq!(json["channels"][0]["channel"], "analog");
    }

    #[test]
    fn simulated_arduino_profile_uses_uno_reference_and_advertises_led() {
        let profile = BoardProfile::arduino_uno();
        let (session, mut device) = open(&profile).expect("simulated session");
        session.identify().expect("identify");
        assert!(wait_until(
            || {
                device.pump();
                session
                    .telemetry_frame()
                    .is_some_and(|frame| frame.board.as_deref() == Some("Arduino Uno"))
            },
            Duration::from_secs(2)
        ));
        assert_eq!(device.outputs().get("led"), Some(&0.0));
        assert_eq!(profile.reference_volts, 5.0);
    }
}
