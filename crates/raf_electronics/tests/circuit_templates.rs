//! End-to-end template flow: template -> netlist -> DRC/ERC -> PCB sync/route
//! -> fabrication output. Uses only public electronics APIs so the same flow
//! is available to the editor, CLI, MCP and Agent callers.

use raf_electronics::pcb::{builtin_footprints, export_manufacturing_files, parse_kicad_footprint};
use raf_electronics::{
    export_bom_csv, export_netlist_text, generate_circuit, BoardOutline, CircuitKind,
    CircuitRequest, PcbLayout, Schematic,
};

#[test]
fn voltage_divider_template_flows_from_netlist_to_fabrication_files() {
    let mut schematic = Schematic::new("DividerBoard");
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
    .expect("generate divider template");
    assert!(generated.drc_passed, "{:?}", generated.drc_messages);
    let netlist = schematic.netlist();
    assert_eq!(netlist.nets.len(), 3);
    assert!(netlist.nets.iter().any(|net| net.name == "OUT"));

    let netlist_text = export_netlist_text(&schematic);
    assert!(
        netlist_text.content.contains("OUT"),
        "{}",
        netlist_text.content
    );
    let bom = export_bom_csv(&schematic);
    assert!(bom.content.contains("R1"), "{}", bom.content);
    assert!(bom.content.contains("R2"), "{}", bom.content);

    // Physical fabrication requires explicit resolved footprints. Assign the
    // bundled generic land patterns and a one-pad ground footprint, exactly as
    // the editor footprint assignment workflow does.
    let built_in = builtin_footprints::assets();
    let resistor_asset = built_in[0].clone();
    let power_asset = built_in[2].clone();
    let ground_asset = parse_kicad_footprint(
        r#"(footprint "GroundPad" (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask")))"#,
    )
    .expect("ground footprint parses");
    {
        let components = &mut schematic.components;
        components[0].footprint = power_asset.id.clone();
        components[0]
            .footprint_pin_map
            .insert("+".to_string(), "1".to_string());
        components[0]
            .footprint_pin_map
            .insert("-".to_string(), "2".to_string());
        components[1].footprint = resistor_asset.id.clone();
        components[2].footprint = resistor_asset.id.clone();
        components[3].footprint = ground_asset.id.clone();
        components[3]
            .footprint_pin_map
            .insert("GND".to_string(), "1".to_string());
    }

    let mut layout = PcbLayout::new("DividerBoard");
    layout.board_outline = BoardOutline::default_rect(800.0, 600.0);
    layout
        .footprint_assets
        .insert(resistor_asset.id.clone(), resistor_asset);
    layout
        .footprint_assets
        .insert(power_asset.id.clone(), power_asset);
    layout
        .footprint_assets
        .insert(ground_asset.id.clone(), ground_asset);
    let sync = layout.sync_from_schematic(&schematic);
    assert_eq!(sync.added_components, 4);
    assert_eq!(sync.nets, 3);
    assert_eq!(layout.components.len(), 4);
    assert!(layout.outline_is_closed());

    // Spread the four footprints and orient pad pairs so the two-elbow router
    // can reach every net without crossing unrelated copper.
    for (component, (x, y, rotation)) in layout.components.iter_mut().zip([
        (80.0_f32, 300.0_f32, 90.0_f32),
        (240.0, 160.0, 0.0),
        (240.0, 440.0, 180.0),
        (80.0, 440.0, 0.0),
    ]) {
        component.position = glam::Vec2::new(x, y);
        component.rotation = rotation;
    }
    layout.rebuild_airwires();
    assert!(!layout.airwires.is_empty(), "PCB sync must create airwires");

    let mut routed = 0;
    while !layout.airwires.is_empty() && routed < 64 {
        if let Err(error) = layout.try_route_airwire(0) {
            panic!(
                "airwire {routed} failed: {error}; remaining {:?}; positions {:?}",
                layout.airwires,
                layout
                    .components
                    .iter()
                    .map(|c| (c.designator.clone(), c.position, c.rotation))
                    .collect::<Vec<_>>()
            );
        }
        routed += 1;
    }
    assert!(layout.airwires.is_empty(), "routed {routed} airwires");
    assert!(!layout.traces.is_empty());

    let manufacturing =
        export_manufacturing_files(&layout).expect("manufacturing export after template flow");
    assert!(!manufacturing.files.is_empty());
    assert!(manufacturing.files.contains_key("board-F_Cu.gbr"));
    assert!(manufacturing.files.contains_key("board-B_Cu.gbr"));
    assert!(manufacturing.files.contains_key("board-Edge_Cuts.gbr"));
    let total_bytes: usize = manufacturing.files.values().map(String::len).sum();
    assert!(
        total_bytes > 100,
        "manufacturing output must contain geometry"
    );
}
