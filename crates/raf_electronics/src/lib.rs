//! # raf_electronics
//!
//! Electronic design subsystem: schematic editor, PCB layout,
//! simulation, DRC, export, and component library for AuraRafi.

pub mod cad_interaction;
pub mod cad_pcb_bodies;
pub mod cad_scene;
pub mod circuit_generator;
pub mod component;
pub mod drc;
pub mod export;
pub mod extensions;
pub mod fingerprint;
pub mod library;
pub mod netlist;
pub mod pcb;
pub mod schematic;
pub mod simulation;
pub mod storage;
pub mod symbol;

pub use cad_interaction::{
    pick as pick_cad_object, pick_editable as pick_editable_cad_object, CadInteractionState,
    CadPickHit, CadSelection,
};
pub use cad_scene::{
    orthogonal_wire_points, CadLayerKind, CadObject, CadObjectKind, CadPickPriority, CadRect,
    CadScene, CadSurfaceKind,
};
pub use circuit_generator::{
    generate_circuit, CircuitGenerationError, CircuitKind, CircuitRequest, GeneratedCircuit,
};
pub use component::{ElectronicComponent, PinDirection, SimModel};
pub use drc::{run_drc, DrcIssue, DrcReport, DrcSeverity};
pub use export::{
    export_bom_csv, export_gerber_layout, export_gerber_layout_stub, export_gerber_stub,
    export_netlist_text, export_svg, load_shared_circuit, share_circuit, ExportFormat,
    ExportResult, GerberTarget,
};
pub use extensions::{
    register_component_template, register_drc_rule, registered_extension_summary,
    ElectricalExtensionRegistry, ElectricalExtensionSummary, ElectricalRule,
};
pub use fingerprint::{pcb_fingerprint, schematic_fingerprint};
pub use library::{ComponentLibrary, ComponentTemplate, TemplateSource, ELECTRICAL_ASSETS_DIR};
pub use netlist::Netlist;
pub use pcb::{
    apply_component_pose, footprint_definition, project_pcb_scene, BoardOutline,
    FootprintDefinition, FootprintPadDefinition, PcbAirwire, PcbComponentPlacement, PcbLayer,
    PcbLayout, PcbProjectedScene, PcbSceneTarget, PcbSyncSummary, PcbTrace, PcbVia,
};
pub use schematic::Schematic;
pub use simulation::{simulate_dc, SimulationResults};
pub use symbol::{SymbolDefinition, SymbolPreset, SymbolPrimitive};
