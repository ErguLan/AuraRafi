//! Headless Electronics/PCB command parity for the `raf` CLI and MCP host.
//!
//! The editor adapter executes these commands against the live native
//! document; this module executes the same catalog commands against the active
//! session's persisted RON documents so CLI, MCP and Agent callers share the
//! electronics model, project files and revision ledger.

use super::HeadlessEngine;
use raf_core::project::{Project, ProjectType};
use raf_core::session::ProjectSessionRegistry;
use raf_core::transaction::TransactionId;
use raf_core::{EngineCommandRequest, EngineCommandResponse};
use raf_electronics::component::{
    try_parse_capacitance, try_parse_resistance, ElectronicComponent,
};
use raf_electronics::storage::{
    load_pcb_document, load_schematic_document, save_pcb_document, save_schematic_document,
    DocumentLoad,
};
use raf_electronics::{
    export_bom_csv, export_netlist_text, BoardOutline, CircuitKind, CircuitRequest, PcbLayer,
    PcbLayout, Schematic,
};
use serde_json::{json, Value};
use std::path::PathBuf;

struct HeadlessElectronicsDocuments {
    schematic: Schematic,
    pcb: PcbLayout,
    schematic_path: PathBuf,
    pcb_path: PathBuf,
}

struct CommandResult {
    title: String,
    lines: Vec<String>,
    data: Value,
    changed: bool,
}

struct CommandFailure {
    title: String,
    code: &'static str,
    message: String,
    path: Option<&'static str>,
    suggestion: String,
}

impl CommandFailure {
    fn new(
        title: impl Into<String>,
        code: &'static str,
        message: impl Into<String>,
        path: Option<&'static str>,
        suggestion: impl Into<String>,
    ) -> Self {
        Self {
            title: title.into(),
            code,
            message: message.into(),
            path,
            suggestion: suggestion.into(),
        }
    }
}

fn param_str<'a>(params: &'a Value, names: &[&str]) -> Option<&'a str> {
    names
        .iter()
        .find_map(|name| params.get(*name).and_then(Value::as_str))
}

fn param_string(params: &Value, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| {
        params.get(*name).and_then(|value| match value {
            Value::String(text) => Some(text.trim().to_string()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })
    })
}

fn param_f64(params: &Value, names: &[&str]) -> Option<f64> {
    names.iter().find_map(|name| {
        let value = params.get(*name)?;
        value.as_f64().or_else(|| {
            value
                .as_str()
                .and_then(|raw| raw.trim().parse::<f64>().ok())
        })
    })
}

fn finite_f32(
    params: &Value,
    names: &[&str],
    default: f32,
    field: &'static str,
    title: &'static str,
) -> Result<f32, CommandFailure> {
    match param_f64(params, names) {
        Some(value)
            if value.is_finite() && value >= f32::MIN as f64 && value <= f32::MAX as f64 =>
        {
            Ok(value as f32)
        }
        Some(_) => Err(CommandFailure::new(
            title,
            "invalid_value",
            format!("{field} must be a finite number."),
            Some(field),
            "Use a finite number within the documented range.",
        )),
        None => Ok(default),
    }
}

fn is_read_only(name: &str) -> bool {
    matches!(
        name,
        "electronics.drc"
            | "electronics.diagnose"
            | "electronics.simulate"
            | "electronics.netlist"
            | "electronics.bom"
            | "electronics.describe"
            | "electronics.select"
            | "pcb.describe"
            | "pcb.view3d"
            | "pcb.view2d"
            | "pcb.view3d.describe"
    )
}

fn session_document_paths(project: &Project) -> (PathBuf, PathBuf) {
    let registry = ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
    match registry.active() {
        Some(session) => (
            session.path(&project.path, &session.schematic_file),
            session.path(&project.path, &session.pcb_file),
        ),
        None => (
            project.path.join("schematic.ron"),
            project.path.join("pcb_layout.ron"),
        ),
    }
}

fn load_documents(project: &Project) -> Result<HeadlessElectronicsDocuments, CommandFailure> {
    let (schematic_path, pcb_path) = session_document_paths(project);
    let schematic =
        match load_schematic_document(&schematic_path) {
            DocumentLoad::Missing => Schematic::new("Schematic"),
            DocumentLoad::Loaded(schematic) => schematic,
            DocumentLoad::Corrupt { backup, detail } => return Err(CommandFailure::new(
                "Electronics document",
                "document_corrupt",
                format!(
                    "{} could not be parsed: {detail}. A backup was kept at {}.",
                    schematic_path.display(),
                    backup
                        .as_ref()
                        .map(|path| path.display().to_string())
                        .unwrap_or_else(|| "unavailable".to_string())
                ),
                Some("schematic_file"),
                "Repair or restore the document before retrying; the original was left untouched.",
            )),
        };
    let pcb =
        match load_pcb_document(&pcb_path) {
            DocumentLoad::Missing => PcbLayout::new("PCB"),
            DocumentLoad::Loaded(pcb) => pcb,
            DocumentLoad::Corrupt { backup, detail } => return Err(CommandFailure::new(
                "PCB document",
                "document_corrupt",
                format!(
                    "{} could not be parsed: {detail}. A backup was kept at {}.",
                    pcb_path.display(),
                    backup
                        .as_ref()
                        .map(|path| path.display().to_string())
                        .unwrap_or_else(|| "unavailable".to_string())
                ),
                Some("pcb_file"),
                "Repair or restore the document before retrying; the original was left untouched.",
            )),
        };
    Ok(HeadlessElectronicsDocuments {
        schematic,
        pcb,
        schematic_path,
        pcb_path,
    })
}

fn designator_list(schematic: &Schematic) -> Vec<String> {
    schematic
        .components
        .iter()
        .map(|component| component.designator.clone())
        .collect()
}

fn document_diff(before: &[String], after: &[String]) -> Value {
    let created = after
        .iter()
        .filter(|designator| !before.contains(designator))
        .cloned()
        .collect::<Vec<_>>();
    let deleted = before
        .iter()
        .filter(|designator| !after.contains(designator))
        .cloned()
        .collect::<Vec<_>>();
    let updated = before
        .iter()
        .filter(|designator| after.contains(designator))
        .cloned()
        .collect::<Vec<_>>();
    json!({
        "created": created,
        "updated": updated,
        "deleted": deleted
    })
}

fn component_kind_from_request(params: &Value) -> String {
    param_str(params, &["kind", "type", "component"])
        .unwrap_or("resistor")
        .to_ascii_lowercase()
}

fn component_for_kind(params: &Value) -> Result<ElectronicComponent, CommandFailure> {
    let kind = component_kind_from_request(params);
    let value = param_string(params, &["value", "resistance", "capacitance"]);
    let component = match kind.as_str() {
        "capacitor" | "cap" => {
            let raw = value.unwrap_or_else(|| "100nF".to_string());
            if try_parse_capacitance(&raw).is_none() {
                return Err(CommandFailure::new(
                    "Add part",
                    "invalid_value",
                    format!("value: '{raw}' is not a valid capacitance value."),
                    Some("value"),
                    "Use a capacitance such as 100nF, 10u or 22p.",
                ));
            }
            ElectronicComponent::capacitor(&raw)
        }
        "led" | "diode" => ElectronicComponent::led(),
        "magnet" => {
            ElectronicComponent::magnet(param_str(params, &["value", "strength"]).unwrap_or("0.5T"))
        }
        "battery" | "source" | "dc" | "dc_source" => {
            let voltage = param_f64(params, &["voltage", "value"]).unwrap_or(9.0);
            if !voltage.is_finite() || voltage <= 0.0 || voltage > 1000.0 {
                return Err(CommandFailure::new(
                    "Add part",
                    "invalid_value",
                    "voltage must be a finite number between 0.1 and 1000 volts.",
                    Some("voltage"),
                    "Use a finite supply voltage between 0.1 and 1000 volts.",
                ));
            }
            ElectronicComponent::dc_source(voltage)
        }
        "ground" | "gnd" => ElectronicComponent::ground(),
        _ => {
            let raw = value.unwrap_or_else(|| "10k".to_string());
            if try_parse_resistance(&raw).is_none() {
                return Err(CommandFailure::new(
                    "Add part",
                    "invalid_value",
                    format!("value: '{raw}' is not a valid resistance value."),
                    Some("value"),
                    "Use a resistance such as 220, 330, 1k or 4.7k.",
                ));
            }
            ElectronicComponent::resistor(&raw)
        }
    };
    Ok(component)
}

fn resolve_component_index(schematic: &Schematic, params: &Value) -> Option<usize> {
    if let Some(index) = param_f64(params, &["index"]).map(|value| value as usize) {
        if index < schematic.components.len() {
            return Some(index);
        }
    }
    let target = param_string(params, &["target", "designator", "id", "component"])?;
    if let Ok(index) = target.parse::<usize>() {
        if index < schematic.components.len() {
            return Some(index);
        }
    }
    if let Ok(uuid) = uuid::Uuid::parse_str(&target) {
        return schematic
            .components
            .iter()
            .position(|component| component.id == uuid);
    }
    let lower = target.to_ascii_lowercase();
    schematic.components.iter().position(|component| {
        component.designator.eq_ignore_ascii_case(&target)
            || component.value.to_ascii_lowercase().contains(&lower)
            || component.kind_label().to_ascii_lowercase().contains(&lower)
    })
}

fn component_json(index: usize, component: &ElectronicComponent) -> Value {
    json!({
        "ok": true,
        "component": {
            "index": index,
            "id": component.id.to_string(),
            "designator": component.designator,
            "kind": component.kind_label(),
            "value": component.value,
            "footprint": component.footprint,
            "position": [component.position.x, component.position.y],
            "rotation_deg": component.rotation,
            "pins": component.pins.iter().map(|pin| json!({
                "id": pin.id.to_string(),
                "name": pin.name,
                "direction": format!("{:?}", pin.direction),
                "offset": [pin.offset.x, pin.offset.y],
                "net": pin.net
            })).collect::<Vec<_>>()
        }
    })
}

fn component_lines(index: usize, component: &ElectronicComponent) -> Vec<String> {
    let mut lines = vec![
        format!("index: {index}"),
        format!("id: {}", component.id),
        format!("designator: {}", component.designator),
        format!("kind: {}", component.kind_label()),
        format!("value: {}", component.value),
        format!("footprint: {}", component.footprint),
        format!(
            "position: [{:.3}, {:.3}]",
            component.position.x, component.position.y
        ),
        format!("rotation_deg: {:.3}", component.rotation),
        format!("pins: {}", component.pins.len()),
    ];
    for (pin_index, pin) in component.pins.iter().enumerate() {
        lines.push(format!(
            "pin_{pin_index}: {} {:?} local=[{:.3}, {:.3}] net={}",
            pin.name, pin.direction, pin.offset.x, pin.offset.y, pin.net
        ));
    }
    lines
}

fn execute_electronics_command(
    name: &str,
    params: &Value,
    schematic: &mut Schematic,
    pcb: &mut PcbLayout,
) -> Result<CommandResult, CommandFailure> {
    match name {
        "electronics.generate_circuit" => {
            let supported_kinds = CircuitKind::ALL
                .iter()
                .map(|kind| kind.slug())
                .collect::<Vec<_>>();
            let requested_kind = param_str(params, &["kind", "type"]).unwrap_or("led");
            let Some(kind) = CircuitKind::parse(requested_kind) else {
                return Err(CommandFailure::new(
                    "Generate circuit",
                    "unsupported_kind",
                    format!(
                        "Unsupported circuit kind: {requested_kind}. Supported kinds: {}.",
                        supported_kinds.join(", ")
                    ),
                    Some("kind"),
                    "Use kind=led, voltage_divider or rc_low_pass.",
                ));
            };
            let supply_voltage = match params.get("voltage").or_else(|| params.get("supply")) {
                None => None,
                Some(Value::Number(number)) => Some(number.as_f64().unwrap_or(f64::NAN)),
                Some(Value::String(raw)) => Some(raw.trim().parse::<f64>().map_err(|_| {
                    CommandFailure::new(
                        "Generate circuit",
                        "invalid_value",
                        "voltage must be a finite number between 0.1 and 1000 volts.",
                        Some("voltage"),
                        "Use a finite supply voltage between 0.1 and 1000 volts.",
                    )
                })?),
                Some(_) => {
                    return Err(CommandFailure::new(
                        "Generate circuit",
                        "invalid_value",
                        "voltage must be a finite number between 0.1 and 1000 volts.",
                        Some("voltage"),
                        "Use a finite supply voltage between 0.1 and 1000 volts.",
                    ))
                }
            };
            let request = CircuitRequest {
                kind,
                supply_voltage,
                resistance: param_string(params, &["resistance", "resistor", "value"]),
                resistance_2: param_string(params, &["resistance_2", "r2"]),
                capacitance: param_string(params, &["capacitance", "capacitor", "cap"]),
            };
            let generated = raf_electronics::generate_circuit(schematic, &request).map_err(
                |error| {
                    let code = match error.code() {
                        "unsupported_kind" => "unsupported_kind",
                        _ => "invalid_value",
                    };
                    CommandFailure::new(
                        "Generate circuit",
                        code,
                        error.to_string(),
                        match error {
                            raf_electronics::CircuitGenerationError::InvalidParameter {
                                field,
                                ..
                            } => Some(field),
                            _ => Some("kind"),
                        },
                        "Use the parameter names and ranges advertised by the generate_circuit schema.",
                    )
                },
            )?;
            let mut lines = vec![
                format!("kind: {}", generated.kind.slug()),
                format!("created_components: {}", generated.components_created),
                format!("created_wires: {}", generated.wires_created),
                format!("nets: {}", generated.net_count),
                format!("topology: {}", generated.topology),
                format!(
                    "drc: {} (errors: {}, warnings: {})",
                    if generated.drc_passed {
                        "passed"
                    } else {
                        "issues"
                    },
                    generated.drc_errors,
                    generated.drc_warnings
                ),
            ];
            for component in &generated.components {
                lines.push(format!(
                    "{}: {} {} at [{:.1}, {:.1}]",
                    component.kind,
                    component.designator,
                    component.value,
                    component.position.x,
                    component.position.y
                ));
            }
            for message in &generated.drc_messages {
                lines.push(message.clone());
            }
            let simulation_json = match &generated.simulation {
                Some(simulation) => {
                    lines.push(format!(
                        "simulation: {}",
                        if simulation.converged {
                            "converged"
                        } else {
                            "did not converge"
                        }
                    ));
                    if let Some(voltage) = simulation.output_voltage {
                        lines.push(format!("output_voltage: {voltage:.4} V"));
                    }
                    if let Some(current) = simulation.led_current_amps {
                        lines.push(format!("led_current: {current:.6} A"));
                    }
                    json!({
                        "converged": simulation.converged,
                        "messages": simulation.messages,
                        "led_current_amps": simulation.led_current_amps,
                        "output_voltage": simulation.output_voltage
                    })
                }
                None => Value::Null,
            };
            Ok(CommandResult {
                title: generated.kind.title().to_string(),
                lines,
                data: json!({
                    "ok": true,
                    "kind": generated.kind.slug(),
                    "supported_kinds": supported_kinds,
                    "components_created": generated.components_created,
                    "wires_created": generated.wires_created,
                    "nets": generated.net_count,
                    "topology": generated.topology,
                    "drc": {
                        "passed": generated.drc_passed,
                        "errors": generated.drc_errors,
                        "warnings": generated.drc_warnings,
                        "messages": generated.drc_messages
                    },
                    "simulation": simulation_json,
                    "components": generated.components.iter().map(|component| json!({
                        "index": component.index,
                        "id": component.id.to_string(),
                        "designator": component.designator,
                        "kind": component.kind,
                        "value": component.value,
                        "position": [component.position.x, component.position.y]
                    })).collect::<Vec<_>>()
                }),
                changed: true,
            })
        }
        "electronics.add_part" => {
            let mut component = component_for_kind(params)?;
            component.position = glam::Vec2::new(
                finite_f32(params, &["x"], 0.0, "x", "Add part")?,
                finite_f32(params, &["y"], 0.0, "y", "Add part")?,
            );
            let rotation = finite_f32(
                params,
                &["rotation", "degrees"],
                0.0,
                "rotation",
                "Add part",
            )?;
            component.rotation = rotation;
            schematic.add_component(component);
            let index = schematic.components.len().saturating_sub(1);
            let component = &schematic.components[index];
            Ok(CommandResult {
                title: format!("Placed {}", component.designator),
                lines: component_lines(index, component),
                data: component_json(index, component),
                changed: true,
            })
        }
        "electronics.wire" => {
            let x1 = finite_f32(params, &["x1"], 0.0, "x1", "Add wire")?;
            let y1 = finite_f32(params, &["y1"], 0.0, "y1", "Add wire")?;
            let x2 = finite_f32(params, &["x2"], 0.0, "x2", "Add wire")?;
            let y2 = finite_f32(params, &["y2"], 0.0, "y2", "Add wire")?;
            if params.get("x1").is_none()
                || params.get("y1").is_none()
                || params.get("x2").is_none()
                || params.get("y2").is_none()
            {
                return Err(CommandFailure::new(
                    "Add wire",
                    "missing_required_field",
                    "x1, y1, x2 and y2 are required to place a wire.",
                    Some("x1"),
                    "Provide both wire endpoints: x1, y1, x2 and y2.",
                ));
            }
            let net = param_str(params, &["net", "net_name"]).unwrap_or("");
            let id = schematic.add_wire(glam::Vec2::new(x1, y1), glam::Vec2::new(x2, y2), net);
            let index = schematic.wires.len().saturating_sub(1);
            let wire = &schematic.wires[index];
            Ok(CommandResult {
                title: format!("Added wire {id}"),
                lines: vec![
                    format!("wire_id: {}", wire.id),
                    format!("start: [{:.3}, {:.3}]", wire.start.x, wire.start.y),
                    format!("end: [{:.3}, {:.3}]", wire.end.x, wire.end.y),
                    format!("net: {}", wire.net),
                    format!("length: {:.3}", wire.start.distance(wire.end)),
                ],
                data: json!({
                    "ok": true,
                    "wire": {
                        "id": wire.id.to_string(),
                        "start": [wire.start.x, wire.start.y],
                        "end": [wire.end.x, wire.end.y],
                        "net": wire.net,
                        "length": wire.start.distance(wire.end)
                    }
                }),
                changed: true,
            })
        }
        "electronics.set_value" => {
            let index = resolve_component_index(schematic, params).ok_or_else(|| {
                CommandFailure::new(
                    "Set value",
                    "target_not_found",
                    "Component target not found.",
                    Some("target"),
                    "Use a component designator, index or UUID from electronics.describe.",
                )
            })?;
            if schematic.components[index].locked {
                return Err(CommandFailure::new(
                    "Set value",
                    "component_locked",
                    "Component is locked.",
                    Some("target"),
                    "Unlock the component before editing its value.",
                ));
            }
            let Some(value) = param_string(params, &["value"]) else {
                return Err(CommandFailure::new(
                    "Set value",
                    "missing_required_field",
                    "Missing value=<new value>.",
                    Some("value"),
                    "Provide the new component value.",
                ));
            };
            let component = &mut schematic.components[index];
            component.value = value;
            component.sync_sim_model_from_value();
            let component = &schematic.components[index];
            Ok(CommandResult {
                title: format!("Updated {}", component.designator),
                lines: component_lines(index, component),
                data: component_json(index, component),
                changed: true,
            })
        }
        "electronics.rotate" => {
            let index = resolve_component_index(schematic, params).ok_or_else(|| {
                CommandFailure::new(
                    "Rotate component",
                    "target_not_found",
                    "Component target not found.",
                    Some("target"),
                    "Use a component designator, index or UUID from electronics.describe.",
                )
            })?;
            if schematic.components[index].locked {
                return Err(CommandFailure::new(
                    "Rotate component",
                    "component_locked",
                    "Component is locked.",
                    Some("target"),
                    "Unlock the component before rotating it.",
                ));
            }
            let degrees = finite_f32(
                params,
                &["degrees", "rotation"],
                90.0,
                "degrees",
                "Rotate component",
            )?;
            schematic.components[index].rotation =
                (schematic.components[index].rotation + degrees).rem_euclid(360.0);
            schematic.sync_wire_anchors();
            let component = &schematic.components[index];
            Ok(CommandResult {
                title: format!("Rotated {}", component.designator),
                lines: component_lines(index, component),
                data: component_json(index, component),
                changed: true,
            })
        }
        "electronics.delete" => {
            let index = resolve_component_index(schematic, params).ok_or_else(|| {
                CommandFailure::new(
                    "Delete component",
                    "target_not_found",
                    "Component target not found.",
                    Some("target"),
                    "Use a component designator, index or UUID from electronics.describe.",
                )
            })?;
            if schematic.components[index].locked {
                return Err(CommandFailure::new(
                    "Delete component",
                    "component_locked",
                    "Component is locked.",
                    Some("target"),
                    "Unlock the component before deleting it.",
                ));
            }
            let component = schematic.components.remove(index);
            schematic.wires.retain(|wire| {
                !wire.start_anchor.is_some_and(|anchor| {
                    matches!(anchor, raf_electronics::schematic::WireAnchor::Pin { component_id, .. } if component_id == component.id)
                }) && !wire.end_anchor.is_some_and(|anchor| {
                    matches!(anchor, raf_electronics::schematic::WireAnchor::Pin { component_id, .. } if component_id == component.id)
                })
            });
            schematic.sync_wire_anchors();
            Ok(CommandResult {
                title: format!("Deleted {}", component.designator),
                lines: vec![
                    format!("removed_index: {index}"),
                    format!("removed_id: {}", component.id),
                    format!("removed_designator: {}", component.designator),
                ],
                data: json!({
                    "ok": true,
                    "removed": {
                        "index": index,
                        "id": component.id.to_string(),
                        "designator": component.designator
                    }
                }),
                changed: true,
            })
        }
        "electronics.select" => {
            let index = resolve_component_index(schematic, params).ok_or_else(|| {
                CommandFailure::new(
                    "Select component",
                    "target_not_found",
                    "Component target not found.",
                    Some("target"),
                    "Use a component designator, index or UUID from electronics.describe.",
                )
            })?;
            let component = &schematic.components[index];
            Ok(CommandResult {
                title: format!("Selected {}", component.designator),
                lines: component_lines(index, component),
                data: component_json(index, component),
                changed: false,
            })
        }
        "electronics.autolayout" => {
            let spacing = finite_f32(
                params,
                &["spacing"],
                80.0,
                "spacing",
                "Schematic autolayout",
            )?
            .max(20.0);
            let columns = finite_f32(params, &["columns"], 4.0, "columns", "Schematic autolayout")?
                .max(1.0) as usize;
            for (index, component) in schematic.components.iter_mut().enumerate() {
                let column = index % columns;
                let row = index / columns;
                if !component.locked {
                    component.position =
                        glam::Vec2::new(column as f32 * spacing, row as f32 * spacing);
                }
            }
            schematic.sync_wire_anchors();
            Ok(CommandResult {
                title: "Schematic autolayout".to_string(),
                lines: vec![
                    format!("components: {}", schematic.components.len()),
                    format!("spacing: {spacing:.3}"),
                    format!("columns: {columns}"),
                ],
                data: json!({
                    "ok": true,
                    "components": schematic.components.len(),
                    "spacing": spacing,
                    "columns": columns
                }),
                changed: true,
            })
        }
        "electronics.drc" => {
            let report = schematic.run_drc();
            let mut lines = vec![
                format!("passed: {}", report.passed()),
                format!("errors: {}", report.errors.len()),
                format!("warnings: {}", report.warnings.len()),
                format!("info: {}", report.info.len()),
            ];
            for issue in report.all_issues().iter().take(24) {
                lines.push(format!(
                    "{:?} {}: {}",
                    issue.severity, issue.rule, issue.message
                ));
            }
            Ok(CommandResult {
                title: "DRC report".to_string(),
                lines,
                data: json!({
                    "ok": true,
                    "passed": report.passed(),
                    "errors": report.errors.len(),
                    "warnings": report.warnings.len(),
                    "info": report.info.len()
                }),
                changed: false,
            })
        }
        "electronics.diagnose" => {
            let netlist = schematic.netlist();
            let report = schematic.run_drc();
            let simulation = schematic.simulate_dc();
            let components = schematic
                .components
                .iter()
                .enumerate()
                .map(|(component_index, component)| {
                    let pins = component
                        .pins
                        .iter()
                        .enumerate()
                        .map(|(pin_index, pin)| {
                            let net = netlist
                                .net_for_pin(component_index, pin_index)
                                .map(|net| net.name.clone());
                            json!({
                                "name": pin.name,
                                "direction": format!("{:?}", pin.direction),
                                "net": net
                            })
                        })
                        .collect::<Vec<_>>();
                    json!({
                        "index": component_index,
                        "designator": component.designator,
                        "value": component.value,
                        "position": [component.position.x, component.position.y],
                        "rotation": component.rotation,
                        "pins": pins
                    })
                })
                .collect::<Vec<_>>();
            let nets = netlist
                .nets
                .iter()
                .map(|net| {
                    let pins = net
                        .pins
                        .iter()
                        .filter_map(|(component_index, pin_index)| {
                            let component = schematic.components.get(*component_index)?;
                            let pin = component.pins.get(*pin_index)?;
                            Some(format!("{}.{}", component.designator, pin.name))
                        })
                        .collect::<Vec<_>>();
                    json!({"id": net.id, "name": net.name, "pins": pins})
                })
                .collect::<Vec<_>>();
            let issues = report
                .all_issues()
                .iter()
                .map(|issue| {
                    let designators = issue
                        .components
                        .iter()
                        .filter_map(|id| {
                            schematic
                                .components
                                .iter()
                                .find(|component| component.id == *id)
                                .map(|component| component.designator.clone())
                        })
                        .collect::<Vec<_>>();
                    json!({
                        "severity": format!("{:?}", issue.severity),
                        "rule": issue.rule,
                        "message": issue.message,
                        "components": designators
                    })
                })
                .collect::<Vec<_>>();
            let mut lines = vec![
                format!("components: {}", schematic.components.len()),
                format!("wires: {}", schematic.wires.len()),
                format!("nets: {}", netlist.nets.len()),
                format!("drc_passed: {}", report.passed()),
                format!("simulation_converged: {}", simulation.converged),
            ];
            for issue in report.all_issues().iter().take(24) {
                lines.push(format!(
                    "{:?} {}: {}",
                    issue.severity, issue.rule, issue.message
                ));
            }
            for message in simulation.messages.iter().take(12) {
                lines.push(format!("simulation: {message}"));
            }
            Ok(CommandResult {
                title: "Circuit diagnosis".to_string(),
                lines,
                data: json!({
                    "ok": true,
                    "summary": {
                        "components": schematic.components.len(),
                        "wires": schematic.wires.len(),
                        "nets": netlist.nets.len(),
                        "drc_passed": report.passed(),
                        "simulation_converged": simulation.converged
                    },
                    "components": components,
                    "nets": nets,
                    "issues": issues,
                    "simulation": {
                        "messages": simulation.messages,
                        "node_voltages": simulation.node_voltages,
                        "component_currents": simulation.component_currents,
                        "component_power": simulation.component_power
                    }
                }),
                changed: false,
            })
        }
        "electronics.simulate" => {
            let results = schematic.simulate_dc();
            let mut lines = vec![format!("converged: {}", results.converged)];
            for message in &results.messages {
                lines.push(format!("message: {message}"));
            }
            for net in schematic.netlist().nets {
                if let Some(voltage) = results.node_voltages.get(&net.id) {
                    lines.push(format!("net {}: {:.5} V", net.name, voltage));
                }
            }
            for (component_index, current) in &results.component_currents {
                if let Some(component) = schematic.components.get(*component_index) {
                    lines.push(format!(
                        "{} current: {:.8} A",
                        component.designator, current
                    ));
                }
            }
            Ok(CommandResult {
                title: "DC simulation".to_string(),
                lines,
                data: json!({
                    "ok": true,
                    "converged": results.converged,
                    "node_voltages": results.node_voltages,
                    "component_currents": results.component_currents,
                    "component_power": results.component_power,
                    "messages": results.messages
                }),
                changed: false,
            })
        }
        "electronics.netlist" => {
            let export = export_netlist_text(schematic);
            Ok(CommandResult {
                title: "Netlist".to_string(),
                lines: export
                    .content
                    .lines()
                    .take(24)
                    .map(str::to_string)
                    .collect(),
                data: json!({"ok": true, "extension": export.extension, "content": export.content}),
                changed: false,
            })
        }
        "electronics.bom" => {
            let export = export_bom_csv(schematic);
            Ok(CommandResult {
                title: "BOM".to_string(),
                lines: export
                    .content
                    .lines()
                    .take(24)
                    .map(str::to_string)
                    .collect(),
                data: json!({"ok": true, "extension": export.extension, "content": export.content}),
                changed: false,
            })
        }
        "electronics.describe" => {
            let netlist = schematic.netlist();
            let mut lines = vec![
                format!("name: {}", schematic.name),
                format!("components: {}", schematic.components.len()),
                format!("wires: {}", schematic.wires.len()),
                format!("nets: {}", netlist.nets.len()),
            ];
            for (index, component) in schematic.components.iter().enumerate().take(20) {
                lines.push(format!(
                    "#{index} {} {} at [{:.3}, {:.3}] rot {:.1}",
                    component.designator,
                    component.value,
                    component.position.x,
                    component.position.y,
                    component.rotation
                ));
            }
            Ok(CommandResult {
                title: "Schematic description".to_string(),
                lines,
                data: json!({
                    "ok": true,
                    "components": schematic.components.len(),
                    "wires": schematic.wires.len(),
                    "nets": netlist.nets.len()
                }),
                changed: false,
            })
        }
        "pcb.sync" => {
            let summary = pcb.sync_from_schematic(schematic);
            Ok(CommandResult {
                title: "PCB synced from schematic".to_string(),
                lines: vec![
                    format!("added_components: {}", summary.added_components),
                    format!("updated_components: {}", summary.updated_components),
                    format!("removed_components: {}", summary.removed_components),
                    format!("nets: {}", summary.nets),
                ],
                data: json!({
                    "ok": true,
                    "added_components": summary.added_components,
                    "updated_components": summary.updated_components,
                    "removed_components": summary.removed_components,
                    "nets": summary.nets
                }),
                changed: true,
            })
        }
        "pcb.route_airwire" => {
            let index = param_f64(params, &["index"]).unwrap_or(0.0).max(0.0) as usize;
            pcb.try_route_airwire(index).map_err(|error| {
                CommandFailure::new(
                    "Route airwire",
                    "command_failed",
                    error,
                    Some("index"),
                    "Inspect pcb.describe airwires and retry with a valid index.",
                )
            })?;
            let trace = pcb.traces.last().ok_or_else(|| {
                CommandFailure::new(
                    "Route airwire",
                    "command_failed",
                    "No trace was created for the airwire.",
                    Some("index"),
                    "Inspect pcb.describe and retry.",
                )
            })?;
            Ok(CommandResult {
                title: format!("Routed airwire {index}"),
                lines: vec![
                    format!("trace_id: {}", trace.id),
                    format!("net: {}", trace.net),
                    format!("layer: {:?}", trace.layer),
                    format!("width: {:.3}", trace.width),
                    format!("points: {}", trace.points.len()),
                ],
                data: json!({
                    "ok": true,
                    "trace_id": trace.id.to_string(),
                    "net": trace.net,
                    "points": trace.points.iter().map(|p| vec![p.x, p.y]).collect::<Vec<_>>()
                }),
                changed: true,
            })
        }
        "pcb.set_board" => {
            let width =
                finite_f32(params, &["width"], 420.0, "width", "PCB board outline")?.max(1.0);
            let height =
                finite_f32(params, &["height"], 280.0, "height", "PCB board outline")?.max(1.0);
            pcb.board_outline = BoardOutline::default_rect(width, height);
            Ok(CommandResult {
                title: "PCB board outline updated".to_string(),
                lines: vec![
                    format!("width: {width:.3}"),
                    format!("height: {height:.3}"),
                    "shape: rectangle".to_string(),
                    "outline_points: 5".to_string(),
                ],
                data: json!({
                    "ok": true,
                    "board": {
                        "width": width,
                        "height": height,
                        "points": pcb.board_outline.points.iter().map(|p| vec![p.x, p.y]).collect::<Vec<_>>()
                    }
                }),
                changed: true,
            })
        }
        "pcb.move" => {
            let index = resolve_pcb_component_index(pcb, params).ok_or_else(|| {
                CommandFailure::new(
                    "PCB move",
                    "target_not_found",
                    "PCB component target not found.",
                    Some("target"),
                    "Use a component designator or index from pcb.describe.",
                )
            })?;
            if pcb.components[index].locked {
                return Err(CommandFailure::new(
                    "PCB move",
                    "component_locked",
                    "Component is locked.",
                    Some("target"),
                    "Unlock the placement before moving it.",
                ));
            }
            let x = param_f64(params, &["x"]);
            let y = param_f64(params, &["y"]);
            let dx = finite_f32(params, &["dx"], 0.0, "dx", "PCB move")?;
            let dy = finite_f32(params, &["dy"], 0.0, "dy", "PCB move")?;
            if x.is_some_and(|value| !value.is_finite())
                || y.is_some_and(|value| !value.is_finite())
            {
                return Err(CommandFailure::new(
                    "PCB move",
                    "invalid_value",
                    "x and y must be finite numbers.",
                    Some("x"),
                    "Use finite board coordinates in millimetres.",
                ));
            }
            let component = &mut pcb.components[index];
            if let Some(x) = x {
                component.position.x = x as f32;
            }
            if let Some(y) = y {
                component.position.y = y as f32;
            }
            component.position += glam::Vec2::new(dx, dy);
            pcb.rebuild_airwires();
            let component = &pcb.components[index];
            Ok(CommandResult {
                title: format!("Moved PCB {}", component.designator),
                lines: pcb_component_lines(index, component),
                data: json!({
                    "ok": true,
                    "pcb_component": {
                        "index": index,
                        "component_id": component.component_id.to_string(),
                        "designator": component.designator,
                        "value": component.value,
                        "footprint": component.footprint,
                        "position": [component.position.x, component.position.y],
                        "rotation_deg": component.rotation,
                        "layer": layer_name(component.layer),
                        "locked": component.locked,
                        "pad_nets": component.pad_nets
                    }
                }),
                changed: true,
            })
        }
        "pcb.rotate" => {
            let index = resolve_pcb_component_index(pcb, params).ok_or_else(|| {
                CommandFailure::new(
                    "PCB rotate",
                    "target_not_found",
                    "PCB component target not found.",
                    Some("target"),
                    "Use a component designator or index from pcb.describe.",
                )
            })?;
            if pcb.components[index].locked {
                return Err(CommandFailure::new(
                    "PCB rotate",
                    "component_locked",
                    "Component is locked.",
                    Some("target"),
                    "Unlock the placement before rotating it.",
                ));
            }
            let degrees = finite_f32(
                params,
                &["degrees", "rotation"],
                90.0,
                "degrees",
                "PCB rotate",
            )?;
            pcb.components[index].rotation =
                (pcb.components[index].rotation + degrees).rem_euclid(360.0);
            pcb.rebuild_airwires();
            let component = &pcb.components[index];
            Ok(CommandResult {
                title: format!("Rotated PCB {}", component.designator),
                lines: pcb_component_lines(index, component),
                data: json!({
                    "ok": true,
                    "pcb_component": {
                        "index": index,
                        "component_id": component.component_id.to_string(),
                        "designator": component.designator,
                        "value": component.value,
                        "footprint": component.footprint,
                        "position": [component.position.x, component.position.y],
                        "rotation_deg": component.rotation,
                        "layer": layer_name(component.layer),
                        "locked": component.locked,
                        "pad_nets": component.pad_nets
                    }
                }),
                changed: true,
            })
        }
        "pcb.describe" => {
            let board_size = pcb.board_size();
            Ok(CommandResult {
                title: "PCB description".to_string(),
                lines: vec![
                    format!("name: {}", pcb.name),
                    format!("board_size: [{:.3}, {:.3}]", board_size.x, board_size.y),
                    format!("outline_closed: {}", pcb.outline_is_closed()),
                    format!("components: {}", pcb.components.len()),
                    format!("traces: {}", pcb.traces.len()),
                    format!("airwires: {}", pcb.airwires.len()),
                    format!("missing_footprints: {}", pcb.missing_footprints()),
                ],
                data: json!({
                    "ok": true,
                    "components": pcb.components.len(),
                    "traces": pcb.traces.len(),
                    "airwires": pcb.airwires.len(),
                    "board_size": [board_size.x, board_size.y],
                    "outline_closed": pcb.outline_is_closed(),
                    "missing_footprints": pcb.missing_footprints()
                }),
                changed: false,
            })
        }
        "pcb.view3d" | "pcb.view2d" | "pcb.view3d.describe" => {
            let projected = raf_electronics::project_pcb_scene(pcb);
            let view = if name == "pcb.view2d"
                || param_string(params, &["enabled"])
                    .is_some_and(|value| matches!(value.as_str(), "false" | "0" | "no" | "off"))
            {
                "2d"
            } else {
                "3d"
            };
            Ok(CommandResult {
                title: "PCB 3D projection".to_string(),
                lines: vec![
                    format!("view: {view}"),
                    format!("nodes: {}", projected.node_count()),
                    format!("components: {}", pcb.components.len()),
                    "viewport: headless".to_string(),
                ],
                data: json!({
                    "ok": true,
                    "view": view,
                    "viewport": "headless",
                    "nodes": projected.node_count(),
                    "components": pcb.components.len(),
                    "traces": pcb.traces.len(),
                    "vias": pcb.vias.len(),
                    "board_extent_m": projected.board_extent_m,
                    "units": "meters",
                    "source": "PcbLayout"
                }),
                changed: false,
            })
        }
        _ => Err(CommandFailure::new(
            "Electronics command",
            "unsupported_command",
            format!("Unknown electronics command: {name}"),
            Some("name"),
            "Call capabilities_search with domain=electronics for the supported command list.",
        )),
    }
}

fn resolve_pcb_component_index(pcb: &PcbLayout, params: &Value) -> Option<usize> {
    if let Some(index) = param_f64(params, &["index"]).map(|value| value as usize) {
        if index < pcb.components.len() {
            return Some(index);
        }
    }
    let target = param_string(params, &["target", "designator", "component_id", "id"])?;
    if let Ok(index) = target.parse::<usize>() {
        if index < pcb.components.len() {
            return Some(index);
        }
    }
    let lower = target.to_ascii_lowercase();
    pcb.components.iter().position(|component| {
        component.designator.eq_ignore_ascii_case(&target)
            || component.component_id.to_string() == target
            || component.value.to_ascii_lowercase().contains(&lower)
            || component.footprint.to_ascii_lowercase().contains(&lower)
    })
}

fn pcb_component_lines(
    index: usize,
    component: &raf_electronics::PcbComponentPlacement,
) -> Vec<String> {
    vec![
        format!("index: {index}"),
        format!("component_id: {}", component.component_id),
        format!("designator: {}", component.designator),
        format!("value: {}", component.value),
        format!("footprint: {}", component.footprint),
        format!(
            "position: [{:.3}, {:.3}]",
            component.position.x, component.position.y
        ),
        format!("rotation_deg: {:.3}", component.rotation),
        format!("layer: {}", layer_name(component.layer)),
        format!("locked: {}", component.locked),
        format!("pad_nets: {}", component.pad_nets.join(", ")),
    ]
}

fn layer_name(layer: PcbLayer) -> &'static str {
    match layer {
        PcbLayer::TopCopper => "TopCopper",
        PcbLayer::BottomCopper => "BottomCopper",
    }
}

impl HeadlessEngine {
    pub(super) fn execute_headless_electronics(
        &mut self,
        request: &EngineCommandRequest,
        name: &str,
    ) -> EngineCommandResponse {
        let Some(project) = self.project.as_ref() else {
            return EngineCommandResponse::error_structured(
                request.id,
                "Electronics command",
                "project_required",
                "No project is open; open or create an Electronics project first.",
                Some("project"),
                "Run project.open or project.create with type=electronics.",
            );
        };
        if project.project_type != ProjectType::Electronics {
            return EngineCommandResponse::error_structured(
                request.id,
                "Electronics command",
                "project_type_mismatch",
                format!("{name} requires an Electronics project."),
                Some("project"),
                "Open an Electronics project or use the command set for the current project type.",
            );
        }
        let mut documents = match load_documents(project) {
            Ok(documents) => documents,
            Err(failure) => {
                return self.electronics_failure(request, failure);
            }
        };
        if let Err(error) = self.ledger.check_expected(request.expected_revision) {
            let mut response = EngineCommandResponse::error_structured(
                request.id,
                "Revision conflict",
                "revision_conflict",
                error,
                Some("expected_revision"),
                "Inspect the current revision and changes since your base before retrying.",
            );
            response.revision = self.ledger.revision();
            return response;
        }
        if is_read_only(name) {
            let result = match execute_electronics_command(
                name,
                &request.params,
                &mut documents.schematic,
                &mut documents.pcb,
            ) {
                Ok(result) => result,
                Err(failure) => return self.electronics_failure(request, failure),
            };
            if request.dry_run {
                let mut response = self.response(
                    request.id,
                    format!("{} preview", result.title),
                    result.lines,
                    json!({
                        "preview": true,
                        "would_change": false,
                        "result": result.data,
                        "command": name
                    }),
                    false,
                    None,
                );
                response.changed = false;
                return response;
            }
            return self.response(
                request.id,
                result.title,
                result.lines,
                result.data,
                false,
                None,
            );
        }
        if request.dry_run {
            return match execute_electronics_command(
                name,
                &request.params,
                &mut documents.schematic,
                &mut documents.pcb,
            ) {
                Ok(result) => {
                    let mut response = self.response(
                        request.id,
                        format!("{} preview", result.title),
                        result.lines,
                        json!({
                            "preview": true,
                            "would_change": result.changed,
                            "result": result.data,
                            "command": name
                        }),
                        false,
                        None,
                    );
                    response.changed = false;
                    response.undo_available = false;
                    response.diff = result.changed.then(|| {
                        json!({
                            "preview": true,
                            "would_change": true,
                            "command": name
                        })
                    });
                    response
                }
                Err(failure) => self.electronics_failure(request, failure),
            };
        }
        if !request.confirm {
            let mut response = EngineCommandResponse::error_structured(
                request.id,
                "Confirmation required",
                "confirmation_required",
                "Electronics authoring requires confirm=true; use dry_run for preview.",
                Some("confirm"),
                "Pass confirm=true to write the electronics documents or dry_run=true for a preview.",
            );
            response.revision = self.ledger.revision();
            return response;
        }
        if let Some(existing) = self
            .ledger
            .find_idempotency_key(request.idempotency_key.as_deref())
        {
            return EngineCommandResponse {
                protocol: raf_core::COMMAND_PROTOCOL_VERSION,
                id: request.id,
                ok: true,
                changed: existing.changed,
                title: "Idempotent replay".to_string(),
                lines: vec![
                    "The idempotency key was already applied; the electronics documents were not written again."
                        .to_string(),
                ],
                data: json!({"replayed": true}),
                warnings: Vec::new(),
                diff: existing.diff.clone(),
                undo_available: false,
                revision: self.ledger.revision(),
                transaction_id: Some(existing.id),
                undo_token: None,
                artifacts: Vec::new(),
                metrics: json!({"headless": true, "replayed": true}),
                verification: None,
            };
        }
        let before = designator_list(&documents.schematic);
        let result = match execute_electronics_command(
            name,
            &request.params,
            &mut documents.schematic,
            &mut documents.pcb,
        ) {
            Ok(result) => result,
            Err(failure) => return self.electronics_failure(request, failure),
        };
        if result.changed {
            if let Err(error) =
                save_schematic_document(&documents.schematic_path, &documents.schematic)
            {
                return EngineCommandResponse::error_structured(
                    request.id,
                    "Electronics save",
                    "save_failed",
                    error,
                    Some("schematic_file"),
                    "Check project permissions and disk space, then retry.",
                );
            }
            if let Err(error) = save_pcb_document(&documents.pcb_path, &documents.pcb) {
                return EngineCommandResponse::error_structured(
                    request.id,
                    "Electronics save",
                    "save_failed",
                    error,
                    Some("pcb_file"),
                    "Check project permissions and disk space, then retry.",
                );
            }
        }
        let after = designator_list(&documents.schematic);
        let diff = document_diff(&before, &after);
        let record = self.ledger.record_without_undo(
            request.transaction_id.unwrap_or_else(TransactionId::new),
            result.changed,
            Some(diff),
            request.idempotency_key.clone(),
        );
        self.persist_ledger();
        let mut response = self.response(
            request.id,
            result.title,
            result.lines,
            result.data,
            result.changed,
            Some(&record),
        );
        response.verification = Some(raf_core::VerificationSummary {
            status: if result.changed {
                "applied"
            } else {
                "not_required"
            }
            .to_string(),
            checks: if result.changed {
                vec!["documents_saved".to_string(), "ledger_recorded".to_string()]
            } else {
                Vec::new()
            },
            failures: Vec::new(),
        });
        response
    }

    fn electronics_failure(
        &self,
        request: &EngineCommandRequest,
        failure: CommandFailure,
    ) -> EngineCommandResponse {
        let mut response = EngineCommandResponse::error_structured(
            request.id,
            failure.title,
            failure.code,
            failure.message,
            failure.path,
            failure.suggestion,
        );
        response.revision = self.ledger.revision();
        response
    }
}

pub(super) fn electronics_command_available(name: &str) -> bool {
    matches!(
        name,
        "electronics.generate_circuit"
            | "electronics.add_part"
            | "electronics.wire"
            | "electronics.set_value"
            | "electronics.rotate"
            | "electronics.delete"
            | "electronics.select"
            | "electronics.autolayout"
            | "electronics.drc"
            | "electronics.diagnose"
            | "electronics.simulate"
            | "electronics.netlist"
            | "electronics.bom"
            | "electronics.describe"
            | "pcb.sync"
            | "pcb.route_airwire"
            | "pcb.set_board"
            | "pcb.move"
            | "pcb.rotate"
            | "pcb.describe"
            | "pcb.view3d"
            | "pcb.view2d"
            | "pcb.view3d.describe"
    )
}
