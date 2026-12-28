//! Declarative circuit templates for the Electronics command surface and agents.
//!
//! Templates own their topology in the electronics model so every transport
//! (native editor, CLI, MCP and Agent tools) creates the same components, wires,
//! nets and electrical analysis. Parameters are validated before the schematic
//! is touched, so a rejected request cannot leave a partial circuit behind.

use glam::Vec2;
use uuid::Uuid;

use crate::component::{try_parse_capacitance, try_parse_resistance, ElectronicComponent};
use crate::schematic::{component_pin_world_position, Schematic, WireAnchor};

/// Smallest accepted supply voltage for generated circuits.
pub const MIN_SUPPLY_VOLTAGE: f64 = 0.1;
/// Largest accepted supply voltage for generated circuits.
pub const MAX_SUPPLY_VOLTAGE: f64 = 1000.0;

/// Supported declarative circuit kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CircuitKind {
    /// DC source, series current-limiting resistor, LED and ground return.
    Led,
    /// Two resistors across a DC source with the midpoint exposed as OUT.
    VoltageDivider,
    /// Series resistor and shunt capacitor with the midpoint exposed as OUT.
    RcLowPass,
}

impl Default for CircuitKind {
    fn default() -> Self {
        Self::Led
    }
}

impl CircuitKind {
    /// All template kinds in stable advertisement order.
    pub const ALL: [Self; 3] = [Self::Led, Self::VoltageDivider, Self::RcLowPass];

    /// Stable slug used by commands and JSON output.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Led => "led",
            Self::VoltageDivider => "voltage_divider",
            Self::RcLowPass => "rc_low_pass",
        }
    }

    /// Stable human title for command output.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Led => "Generated LED circuit",
            Self::VoltageDivider => "Generated voltage divider",
            Self::RcLowPass => "Generated RC low-pass filter",
        }
    }

    /// Human description of the generated wiring.
    pub const fn topology(self) -> &'static str {
        match self {
            Self::Led => "Battery positive -> resistor -> LED -> ground; battery negative -> ground",
            Self::VoltageDivider => {
                "Battery positive -> R1 -> OUT -> R2 -> ground; battery negative -> ground"
            }
            Self::RcLowPass => {
                "Battery positive -> resistor -> OUT -> capacitor -> ground; battery negative -> ground"
            }
        }
    }

    /// Parses a stable slug or common authoring alias.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "led" | "diode" => Some(Self::Led),
            "voltage_divider" | "divider" | "vdiv" => Some(Self::VoltageDivider),
            "rc_low_pass" | "rc_lowpass" | "low_pass" | "lowpass" | "rc" => Some(Self::RcLowPass),
            _ => None,
        }
    }
}

/// Parameters for one generated circuit. Missing values receive the template
/// defaults advertised by the command schema and documentation.
#[derive(Debug, Clone, Default)]
pub struct CircuitRequest {
    pub kind: CircuitKind,
    /// Supply voltage in volts. Defaults to 9 V.
    pub supply_voltage: Option<f64>,
    /// Primary resistor value (series resistor for LED/RC, R1 for divider).
    pub resistance: Option<String>,
    /// Second resistor value for the voltage divider.
    pub resistance_2: Option<String>,
    /// Capacitor value for the RC low-pass filter.
    pub capacitance: Option<String>,
}

impl CircuitRequest {
    pub fn for_kind(kind: CircuitKind) -> Self {
        Self {
            kind,
            ..Self::default()
        }
    }
}

/// Structured validation error. The message is transport-friendly English owned
/// by the electronics model, matching the existing DRC and export diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub enum CircuitGenerationError {
    UnsupportedKind(String),
    InvalidParameter { field: &'static str, detail: String },
}

impl CircuitGenerationError {
    /// Stable diagnostic code for JSON error payloads.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::UnsupportedKind(_) => "unsupported_kind",
            Self::InvalidParameter { .. } => "invalid_parameter",
        }
    }

    /// Parameter path for structured diagnostics, when applicable.
    pub fn field(&self) -> Option<&'static str> {
        match self {
            Self::UnsupportedKind(_) => None,
            Self::InvalidParameter { field, .. } => Some(field),
        }
    }
}

impl std::fmt::Display for CircuitGenerationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedKind(kind) => write!(
                f,
                "Unsupported circuit kind: {kind}. Supported kinds: {}",
                CircuitKind::ALL
                    .iter()
                    .map(|kind| kind.slug())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::InvalidParameter { field, detail } => write!(f, "{field}: {detail}"),
        }
    }
}

impl std::error::Error for CircuitGenerationError {}

/// One component created by a template.
#[derive(Debug, Clone, PartialEq)]
pub struct GeneratedComponent {
    pub index: usize,
    pub id: Uuid,
    pub designator: String,
    pub kind: String,
    pub value: String,
    pub position: Vec2,
}

/// DC analysis summary produced immediately after generation.
#[derive(Debug, Clone, PartialEq)]
pub struct CircuitSimulationSummary {
    pub converged: bool,
    pub messages: Vec<String>,
    /// Current through the generated LED, when the template has one.
    pub led_current_amps: Option<f64>,
    /// Voltage of the generated OUT net, when the template exposes one.
    pub output_voltage: Option<f64>,
}

/// Result of a successful template expansion against a schematic.
#[derive(Debug, Clone)]
pub struct GeneratedCircuit {
    pub kind: CircuitKind,
    pub components_created: usize,
    pub wires_created: usize,
    pub components: Vec<GeneratedComponent>,
    pub net_count: usize,
    pub drc_passed: bool,
    pub drc_errors: usize,
    pub drc_warnings: usize,
    pub drc_messages: Vec<String>,
    pub simulation: Option<CircuitSimulationSummary>,
    pub topology: &'static str,
}

/// Expands one template into the schematic. All validation runs before any
/// component or wire is inserted.
pub fn generate_circuit(
    schematic: &mut Schematic,
    request: &CircuitRequest,
) -> Result<GeneratedCircuit, CircuitGenerationError> {
    let supply_voltage = validate_supply(request.supply_voltage)?;
    let resistance = validate_resistance(
        "resistance",
        request.resistance.as_deref(),
        match request.kind {
            CircuitKind::VoltageDivider => "10k",
            CircuitKind::Led | CircuitKind::RcLowPass => "1k",
        },
    )?;
    let resistance_2 = match request.kind {
        CircuitKind::VoltageDivider => {
            validate_resistance("resistance_2", request.resistance_2.as_deref(), "10k")?
        }
        _ => "10k".to_string(),
    };
    let capacitance = match request.kind {
        CircuitKind::RcLowPass => {
            validate_capacitance("capacitance", request.capacitance.as_deref(), "100nF")?
        }
        _ => "100nF".to_string(),
    };

    let start = schematic.components.len();
    let led_index;
    match request.kind {
        CircuitKind::Led => {
            let mut battery = ElectronicComponent::dc_source(supply_voltage);
            battery.position = Vec2::new(0.0, 0.0);
            let mut resistor = ElectronicComponent::resistor(&resistance);
            resistor.position = Vec2::new(100.0, -40.0);
            let mut led = ElectronicComponent::led();
            led.position = Vec2::new(200.0, -40.0);
            let mut ground = ElectronicComponent::ground();
            ground.position = Vec2::new(200.0, 60.0);

            let v = battery.clone();
            let r = resistor.clone();
            let d = led.clone();
            let g = ground.clone();
            schematic.add_component(battery);
            schematic.add_component(resistor);
            schematic.add_component(led);
            schematic.add_component(ground);
            led_index = Some(start + 2);

            wire_pin_to_pin(schematic, &v, 0, &r, 0, "VCC");
            wire_pin_to_pin(schematic, &r, 1, &d, 0, "LED_A");
            wire_pin_to_pin(schematic, &d, 1, &g, 0, "GND");
            wire_pin_to_pin(schematic, &v, 1, &g, 0, "GND");
        }
        CircuitKind::VoltageDivider => {
            let mut battery = ElectronicComponent::dc_source(supply_voltage);
            battery.position = Vec2::new(0.0, 0.0);
            let mut r1 = ElectronicComponent::resistor(&resistance);
            r1.position = Vec2::new(100.0, -40.0);
            let mut r2 = ElectronicComponent::resistor(&resistance_2);
            r2.position = Vec2::new(200.0, -40.0);
            let mut ground = ElectronicComponent::ground();
            ground.position = Vec2::new(200.0, 60.0);

            let v = battery.clone();
            let a = r1.clone();
            let b = r2.clone();
            let g = ground.clone();
            schematic.add_component(battery);
            schematic.add_component(r1);
            schematic.add_component(r2);
            schematic.add_component(ground);
            led_index = None;

            wire_pin_to_pin(schematic, &v, 0, &a, 0, "VCC");
            wire_pin_to_pin(schematic, &a, 1, &b, 0, "OUT");
            wire_pin_to_pin(schematic, &b, 1, &g, 0, "GND");
            wire_pin_to_pin(schematic, &v, 1, &g, 0, "GND");
        }
        CircuitKind::RcLowPass => {
            let mut battery = ElectronicComponent::dc_source(supply_voltage);
            battery.position = Vec2::new(0.0, 0.0);
            let mut resistor = ElectronicComponent::resistor(&resistance);
            resistor.position = Vec2::new(100.0, -40.0);
            let mut capacitor = ElectronicComponent::capacitor(&capacitance);
            capacitor.position = Vec2::new(200.0, -40.0);
            let mut ground = ElectronicComponent::ground();
            ground.position = Vec2::new(200.0, 60.0);

            let v = battery.clone();
            let r = resistor.clone();
            let c = capacitor.clone();
            let g = ground.clone();
            schematic.add_component(battery);
            schematic.add_component(resistor);
            schematic.add_component(capacitor);
            schematic.add_component(ground);
            led_index = None;

            wire_pin_to_pin(schematic, &v, 0, &r, 0, "VCC");
            wire_pin_to_pin(schematic, &r, 1, &c, 0, "OUT");
            wire_pin_to_pin(schematic, &c, 1, &g, 0, "GND");
            wire_pin_to_pin(schematic, &v, 1, &g, 0, "GND");
        }
    }

    let wires_created = 4usize;
    let components: Vec<GeneratedComponent> = schematic.components[start..]
        .iter()
        .enumerate()
        .map(|(offset, component)| GeneratedComponent {
            index: start + offset,
            id: component.id,
            designator: component.designator.clone(),
            kind: component.kind_label().to_string(),
            value: component.value.clone(),
            position: component.position,
        })
        .collect();

    let netlist = schematic.netlist();
    let drc = schematic.run_drc();
    let drc_messages = drc
        .errors
        .iter()
        .map(|issue| format!("Error: {}: {}", issue.rule, issue.message))
        .chain(
            drc.warnings
                .iter()
                .map(|issue| format!("Warning: {}: {}", issue.rule, issue.message)),
        )
        .collect();
    let simulation = if schematic.components.is_empty() {
        None
    } else {
        let result = schematic.simulate_dc();
        let output_voltage = netlist
            .nets
            .iter()
            .find(|net| net.name == "OUT")
            .and_then(|net| result.node_voltages.get(&net.id).copied());
        let led_current_amps =
            led_index.and_then(|index| result.component_currents.get(&index).copied());
        Some(CircuitSimulationSummary {
            converged: result.converged,
            messages: result.messages,
            led_current_amps,
            output_voltage,
        })
    };

    Ok(GeneratedCircuit {
        kind: request.kind,
        components_created: components.len(),
        wires_created,
        components,
        net_count: netlist.nets.len(),
        drc_passed: drc.errors.is_empty() && drc.warnings.is_empty(),
        drc_errors: drc.errors.len(),
        drc_warnings: drc.warnings.len(),
        drc_messages,
        simulation,
        topology: request.kind.topology(),
    })
}

fn validate_supply(value: Option<f64>) -> Result<f64, CircuitGenerationError> {
    let voltage = value.unwrap_or(9.0);
    if !voltage.is_finite() || !(MIN_SUPPLY_VOLTAGE..=MAX_SUPPLY_VOLTAGE).contains(&voltage) {
        return Err(CircuitGenerationError::InvalidParameter {
            field: "voltage",
            detail: format!(
                "must be a finite number between {MIN_SUPPLY_VOLTAGE} and {MAX_SUPPLY_VOLTAGE} volts"
            ),
        });
    }
    Ok(voltage)
}

fn validate_resistance(
    field: &'static str,
    value: Option<&str>,
    default: &str,
) -> Result<String, CircuitGenerationError> {
    let raw = value.unwrap_or(default).trim();
    if raw.is_empty() || raw.len() > 32 {
        return Err(CircuitGenerationError::InvalidParameter {
            field,
            detail: "must be a non-empty resistor value up to 32 characters".to_string(),
        });
    }
    let ohms =
        try_parse_resistance(raw).ok_or_else(|| CircuitGenerationError::InvalidParameter {
            field,
            detail: format!(
                "'{raw}' is not a valid resistance value (examples: 220, 330, 1k, 4.7k)"
            ),
        })?;
    if !ohms.is_finite() || ohms <= 0.0 || ohms > 1.0e12 {
        return Err(CircuitGenerationError::InvalidParameter {
            field,
            detail: "must be a finite resistance greater than zero".to_string(),
        });
    }
    Ok(raw.to_string())
}

fn validate_capacitance(
    field: &'static str,
    value: Option<&str>,
    default: &str,
) -> Result<String, CircuitGenerationError> {
    let raw = value.unwrap_or(default).trim();
    if raw.is_empty() || raw.len() > 32 {
        return Err(CircuitGenerationError::InvalidParameter {
            field,
            detail: "must be a non-empty capacitor value up to 32 characters".to_string(),
        });
    }
    let farads =
        try_parse_capacitance(raw).ok_or_else(|| CircuitGenerationError::InvalidParameter {
            field,
            detail: format!("'{raw}' is not a valid capacitance value (examples: 100nF, 10u, 22p)"),
        })?;
    if !farads.is_finite() || farads <= 0.0 {
        return Err(CircuitGenerationError::InvalidParameter {
            field,
            detail: "must be a finite capacitance greater than zero".to_string(),
        });
    }
    Ok(raw.to_string())
}

fn wire_pin_to_pin(
    schematic: &mut Schematic,
    from: &ElectronicComponent,
    from_pin: usize,
    to: &ElectronicComponent,
    to_pin: usize,
    net: &str,
) {
    let (Some(from_pin_ref), Some(to_pin_ref)) = (from.pins.get(from_pin), to.pins.get(to_pin))
    else {
        return;
    };
    let start = component_pin_world_position(from, from_pin_ref);
    let end = component_pin_world_position(to, to_pin_ref);
    schematic.add_wire_anchored(
        start,
        end,
        net,
        Some(WireAnchor::Pin {
            component_id: from.id,
            pin_id: from_pin_ref.id,
        }),
        Some(WireAnchor::Pin {
            component_id: to.id,
            pin_id: to_pin_ref.id,
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn led_template_builds_connected_netlist_passes_erc_and_simulates() {
        let mut schematic = Schematic::new("LED");
        let generated = generate_circuit(
            &mut schematic,
            &CircuitRequest {
                kind: CircuitKind::Led,
                supply_voltage: Some(9.0),
                resistance: Some("330".to_string()),
                ..Default::default()
            },
        )
        .expect("led template");

        assert_eq!(generated.components_created, 4);
        assert_eq!(generated.wires_created, 4);
        assert_eq!(generated.net_count, 3);
        assert_eq!(generated.kind, CircuitKind::Led);
        assert!(generated.drc_passed, "{:?}", generated.drc_messages);
        let simulation = generated.simulation.expect("simulation summary");
        assert!(simulation.converged, "{:?}", simulation.messages);
        let current = simulation.led_current_amps.expect("LED current");
        assert!(
            current > 0.005 && current < 0.03,
            "unexpected current {current}"
        );
        assert_eq!(schematic.components.len(), 4);
        assert_eq!(schematic.wires.len(), 4);
    }

    #[test]
    fn voltage_divider_reports_the_expected_midpoint_voltage() {
        let mut schematic = Schematic::new("Divider");
        let generated = generate_circuit(
            &mut schematic,
            &CircuitRequest {
                kind: CircuitKind::VoltageDivider,
                supply_voltage: Some(9.0),
                resistance: Some("10k".to_string()),
                resistance_2: Some("10k".to_string()),
                ..Default::default()
            },
        )
        .expect("divider template");

        assert_eq!(generated.components_created, 4);
        assert_eq!(generated.net_count, 3);
        assert!(generated.drc_passed, "{:?}", generated.drc_messages);
        let simulation = generated.simulation.expect("simulation summary");
        assert!(simulation.converged, "{:?}", simulation.messages);
        let output = simulation.output_voltage.expect("OUT voltage");
        assert!(
            (output - 4.5).abs() < 0.05,
            "unexpected OUT voltage {output}"
        );
    }

    #[test]
    fn rc_low_pass_template_is_connected_and_passes_drc() {
        let mut schematic = Schematic::new("RC");
        let generated = generate_circuit(
            &mut schematic,
            &CircuitRequest {
                kind: CircuitKind::RcLowPass,
                capacitance: Some("100nF".to_string()),
                ..Default::default()
            },
        )
        .expect("rc template");

        assert_eq!(generated.components_created, 4);
        assert_eq!(generated.wires_created, 4);
        assert_eq!(generated.net_count, 3);
        assert!(generated.drc_passed, "{:?}", generated.drc_messages);
        assert!(generated.components.iter().any(|c| c.kind == "Capacitor"));
    }

    #[test]
    fn invalid_parameters_are_rejected_before_mutating_the_schematic() {
        let mut schematic = Schematic::new("Empty");
        let mut existing = ElectronicComponent::resistor("10k");
        existing.position = Vec2::new(40.0, 40.0);
        schematic.add_component(existing);

        for request in [
            CircuitRequest {
                kind: CircuitKind::Led,
                supply_voltage: Some(f64::NAN),
                ..Default::default()
            },
            CircuitRequest {
                kind: CircuitKind::Led,
                supply_voltage: Some(0.0),
                ..Default::default()
            },
            CircuitRequest {
                kind: CircuitKind::Led,
                resistance: Some("not-a-value".to_string()),
                ..Default::default()
            },
            CircuitRequest {
                kind: CircuitKind::RcLowPass,
                capacitance: Some("bogus".to_string()),
                ..Default::default()
            },
        ] {
            let error = generate_circuit(&mut schematic, &request).expect_err("must reject");
            assert_eq!(error.code(), "invalid_parameter");
            assert_eq!(schematic.components.len(), 1);
            assert!(schematic.wires.is_empty());
        }
        assert!(CircuitKind::parse("not-a-kind").is_none());
        assert!(CircuitKind::parse("low-pass").is_some_and(|kind| kind == CircuitKind::RcLowPass));
    }

    #[test]
    fn generated_components_use_existing_designator_sequence() {
        let mut schematic = Schematic::new("Existing");
        let mut resistor = ElectronicComponent::resistor("10k");
        resistor.designator = "R1".to_string();
        schematic.add_component(resistor);

        let generated = generate_circuit(
            &mut schematic,
            &CircuitRequest {
                kind: CircuitKind::Led,
                ..Default::default()
            },
        )
        .expect("template");
        let resistor = generated
            .components
            .iter()
            .find(|component| component.kind == "Resistor")
            .expect("generated resistor");
        assert_eq!(resistor.designator, "R2");
    }
}
