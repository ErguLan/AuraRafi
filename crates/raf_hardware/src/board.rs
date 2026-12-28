//! Board profiles and pin maps for the Electronics laboratory firmware bridge.
//!
//! Profiles describe the physical limits the host must respect: ADC resolution
//! and reference voltage for calibrated voltage estimates, UART settings and
//! the pin roles exposed by the reference firmware. They are data, not a
//! hidden board-specific branch inside the serial session.

/// One physical pin and its role in the reference firmware.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinFunction {
    pub pin: String,
    pub role: String,
    pub capability: String,
    pub notes: String,
}

impl PinFunction {
    fn new(
        pin: impl Into<String>,
        role: impl Into<String>,
        capability: impl Into<String>,
        notes: impl Into<String>,
    ) -> Self {
        Self {
            pin: pin.into(),
            role: role.into(),
            capability: capability.into(),
            notes: notes.into(),
        }
    }
}

/// Hardware profile for one supported development board.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardProfile {
    /// Stable profile identifier used in commands and diagnostics.
    pub id: String,
    /// Board name advertised in the `hello` handshake.
    pub board_name: String,
    /// Firmware target slug (for example `esp32` or `avr`).
    pub target: String,
    /// Default serial baud rate.
    pub baud: u32,
    /// Pin sampled by the reference ADC telemetry loop.
    pub adc_pin: Option<String>,
    /// Full-scale ADC reading for the board.
    pub adc_max: u16,
    /// Reference voltage used by the reference sketch's estimate.
    pub reference_volts: f64,
    /// Pin used by the reference output `led`, when the board exposes one.
    pub led_pin: Option<u32>,
    /// Pin map exposed to authoring help and firmware tooling.
    pub pins: Vec<PinFunction>,
}

impl BoardProfile {
    /// Classic ESP32 development board profile (ESP32-WROOM, 3.3 V ADC).
    pub fn esp32_devkit() -> Self {
        Self {
            id: "esp32-devkit".to_string(),
            board_name: "ESP32".to_string(),
            target: "esp32".to_string(),
            baud: 115_200,
            adc_pin: Some("34".to_string()),
            adc_max: 4095,
            reference_volts: 3.3,
            led_pin: Some(2),
            pins: vec![
                PinFunction::new(
                    "34",
                    "analog_input",
                    "ADC1_CH6",
                    "input-only; 11 dB attenuation recommended",
                ),
                PinFunction::new("35", "analog_input", "ADC1_CH7", "input-only"),
                PinFunction::new("32", "analog_input", "ADC1_CH4", "input-only"),
                PinFunction::new("33", "analog_input", "ADC1_CH5", "input-only"),
                PinFunction::new(
                    "2",
                    "digital_output",
                    "GPIO",
                    "onboard LED on many DevKit boards",
                ),
                PinFunction::new("1", "uart_tx", "UART0", "USB serial bridge TX"),
                PinFunction::new("3", "uart_rx", "UART0", "USB serial bridge RX"),
                PinFunction::new(
                    "21",
                    "i2c_sda",
                    "I2C",
                    "default SDA; external pull-up required",
                ),
                PinFunction::new(
                    "22",
                    "i2c_scl",
                    "I2C",
                    "default SCL; external pull-up required",
                ),
                PinFunction::new("18", "spi_sck", "VSPI", "default VSPI clock"),
                PinFunction::new("19", "spi_miso", "VSPI", "default VSPI MISO"),
                PinFunction::new("23", "spi_mosi", "VSPI", "default VSPI MOSI"),
                PinFunction::new(
                    "4",
                    "analog_input",
                    "ADC1_CH0",
                    "shared with touch/strapping",
                ),
            ],
        }
    }

    /// Arduino Uno (ATmega328P, 5 V board with 10-bit ADC).
    pub fn arduino_uno() -> Self {
        Self {
            id: "arduino-uno".to_string(),
            board_name: "Arduino Uno".to_string(),
            target: "avr".to_string(),
            baud: 115_200,
            adc_pin: Some("A0".to_string()),
            adc_max: 1023,
            reference_volts: 5.0,
            led_pin: Some(13),
            pins: vec![
                PinFunction::new("A0", "analog_input", "ADC0", "10-bit ADC; 0-5 V typical"),
                PinFunction::new("A1", "analog_input", "ADC1", "10-bit ADC"),
                PinFunction::new("A2", "analog_input", "ADC2", "10-bit ADC"),
                PinFunction::new("A3", "analog_input", "ADC3", "10-bit ADC"),
                PinFunction::new("A4", "i2c_sda", "I2C", "external pull-up required"),
                PinFunction::new("A5", "i2c_scl", "I2C", "external pull-up required"),
                PinFunction::new("0", "uart_rx", "UART0", "USB serial bridge RX"),
                PinFunction::new("1", "uart_tx", "UART0", "USB serial bridge TX"),
                PinFunction::new("13", "digital_output", "GPIO", "onboard LED"),
                PinFunction::new("D2", "digital_input", "GPIO", "external interrupt capable"),
            ],
        }
    }

    /// Looks up a built-in profile by id, ignoring case and separators.
    pub fn find(id: &str) -> Option<Self> {
        let normalized = id.trim().to_ascii_lowercase().replace(['_', ' '], "-");
        match normalized.as_str() {
            "esp32" | "esp32-devkit" | "esp32-devkit-v1" | "esp32-devkitc" => {
                Some(Self::esp32_devkit())
            }
            "arduino" | "arduino-uno" | "uno" => Some(Self::arduino_uno()),
            _ => None,
        }
    }

    /// Every built-in profile in stable order.
    pub fn built_in() -> Vec<Self> {
        vec![Self::esp32_devkit(), Self::arduino_uno()]
    }

    /// Finds a pin description in this profile's pin map.
    pub fn pin(&self, pin: &str) -> Option<&PinFunction> {
        let needle = pin.trim();
        self.pins
            .iter()
            .find(|entry| entry.pin.eq_ignore_ascii_case(needle))
    }

    /// Firmware defines for the reference sketch. Only pins present on this
    /// profile are emitted so the sketch never claims an output the board does
    /// not provide.
    pub fn sketch_defines(&self) -> String {
        let mut defines = Vec::new();
        if let Some(adc_pin) = &self.adc_pin {
            defines.push(format!("#define RAF_ADC_PIN {adc_pin}"));
        }
        defines.push(format!(
            "#define RAF_ADC_REFERENCE_VOLTS {:.1}",
            self.reference_volts
        ));
        if let Some(led_pin) = self.led_pin {
            defines.push(format!("#define RAF_LED_PIN {led_pin}"));
        }
        defines.join("\n")
    }

    /// Validates that a pin exists and exposes the requested role.
    pub fn supports_role(&self, pin: &str, role: &str) -> bool {
        self.pin(pin)
            .is_some_and(|entry| entry.role.eq_ignore_ascii_case(role))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esp32_profile_exposes_adc_uart_output_and_ota_target() {
        let profile = BoardProfile::esp32_devkit();
        assert_eq!(profile.id, "esp32-devkit");
        assert_eq!(profile.board_name, "ESP32");
        assert_eq!(profile.target, "esp32");
        assert_eq!(profile.baud, 115_200);
        assert_eq!(profile.adc_pin.as_deref(), Some("34"));
        assert_eq!(profile.adc_max, 4095);
        assert_eq!(profile.reference_volts, 3.3);
        assert_eq!(profile.led_pin, Some(2));
        assert!(profile.supports_role("34", "analog_input"));
        assert!(profile.supports_role("2", "digital_output"));
        assert!(profile.supports_role("1", "uart_tx"));
        assert!(!profile.supports_role("34", "digital_output"));
        let defines = profile.sketch_defines();
        assert!(defines.contains("#define RAF_ADC_PIN 34"));
        assert!(defines.contains("#define RAF_ADC_REFERENCE_VOLTS 3.3"));
        assert!(defines.contains("#define RAF_LED_PIN 2"));
        assert!(BoardProfile::find("esp32").is_some());
        assert!(BoardProfile::find("ESP32_DevKit").is_some());
        assert!(BoardProfile::find("rp2040").is_none());
    }

    #[test]
    fn arduino_profile_uses_uno_adc_range_and_reference() {
        let profile = BoardProfile::arduino_uno();
        assert_eq!(profile.id, "arduino-uno");
        assert_eq!(profile.adc_pin.as_deref(), Some("A0"));
        assert_eq!(profile.adc_max, 1023);
        assert_eq!(profile.reference_volts, 5.0);
        assert_eq!(profile.led_pin, Some(13));
        assert!(profile.supports_role("A4", "i2c_sda"));
        assert_eq!(BoardProfile::built_in().len(), 2);
    }
}
