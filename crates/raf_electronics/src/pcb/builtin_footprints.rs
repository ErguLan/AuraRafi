//! Raf-authored generic land patterns, in mm. Explicit assignment is required
//! for fabrication sign-off; these do not identify or certify a manufacturer.
use super::{parse_kicad_footprint, FootprintAsset};

const R_0805: &str = r#"(footprint "Raf_R_0805_Generic" (descr "Generic 0805 resistor land pattern; verify against part datasheet")
        (pad "1" smd rect (at -0.95 0) (size 1.1 1.5) (layers "F.Cu" "F.Mask" "F.Paste"))
        (pad "2" smd rect (at 0.95 0) (size 1.1 1.5) (layers "F.Cu" "F.Mask" "F.Paste"))
        (fp_rect (start -1.6 -1.0) (end 1.6 1.0) (stroke (width 0.05) (type solid)) (fill none) (layer "F.CrtYd"))
        (fp_line (start -0.4 -0.7) (end 0.4 -0.7) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
        (fp_line (start -0.4 0.7) (end 0.4 0.7) (stroke (width 0.12) (type solid)) (layer "F.SilkS")))"#;

const LED_0805: &str = r#"(footprint "Raf_LED_0805_Generic" (descr "Generic 0805 LED land pattern; map A and K using the part datasheet")
        (pad "1" smd rect (at -0.95 0) (size 1.1 1.5) (layers "F.Cu" "F.Mask" "F.Paste"))
        (pad "2" smd rect (at 0.95 0) (size 1.1 1.5) (layers "F.Cu" "F.Mask" "F.Paste"))
        (fp_rect (start -1.6 -1.0) (end 1.6 1.0) (stroke (width 0.05) (type solid)) (fill none) (layer "F.CrtYd"))
        (fp_line (start -0.4 -0.7) (end 0.4 -0.7) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
        (fp_line (start -0.4 0.7) (end 0.4 0.7) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
        (fp_line (start 0.55 -0.35) (end 0.55 0.35) (stroke (width 0.12) (type solid)) (layer "F.SilkS")))"#;

const POWER_P254: &str = r#"(footprint "Raf_PowerInput_P2.54mm" (descr "Two wire power input; 2.54 mm pitch, 1 mm drills. Not an 18650 holder")
        (pad "1" thru_hole rect (at -1.27 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask"))
        (pad "2" thru_hole circle (at 1.27 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask"))
        (fp_rect (start -2.6 -1.6) (end 2.6 1.6) (stroke (width 0.05) (type solid)) (fill none) (layer "F.CrtYd")))"#;

const MAG_10X5: &str = r#"(footprint "MAG-10x5" (descr "Generic 10 mm by 5 mm two-pad magnet land pattern; verify against the part")
        (pad "N" thru_hole circle (at -3.5 0) (size 1.8 1.8) (drill 0.9) (layers "*.Cu" "*.Mask"))
        (pad "S" thru_hole circle (at 3.5 0) (size 1.8 1.8) (drill 0.9) (layers "*.Cu" "*.Mask"))
        (fp_rect (start -5.2 -2.7) (end 5.2 2.7) (stroke (width 0.05) (type solid)) (fill none) (layer "F.CrtYd"))
        (fp_circle (center 0 0) (end 5.0 0) (stroke (width 0.12) (type solid)) (fill none) (layer "F.SilkS")))"#;

const BAT_18650: &str = r#"(footprint "BAT-18650" (descr "Generic 18650 holder land pattern in millimeters; verify against the holder datasheet")
        (pad "+" thru_hole rect (at -32.0 0) (size 3.2 3.2) (drill 1.3) (layers "*.Cu" "*.Mask"))
        (pad "-" thru_hole circle (at 32.0 0) (size 3.2 3.2) (drill 1.3) (layers "*.Cu" "*.Mask"))
        (fp_rect (start -39.0 -11.0) (end 39.0 11.0) (stroke (width 0.05) (type solid)) (fill none) (layer "F.CrtYd"))
        (fp_rect (start -36.0 -9.0) (end 36.0 9.0) (stroke (width 0.12) (type solid)) (fill none) (layer "F.SilkS")))"#;

const TP_GND: &str = r#"(footprint "TP-GND" (descr "Generic 1.6 mm ground test pad")
        (pad "GND" smd circle (at 0 0) (size 1.6 1.6) (layers "F.Cu" "F.Mask"))
        (fp_circle (center 0 0) (end 1.2 0) (stroke (width 0.05) (type solid)) (fill none) (layer "F.CrtYd"))
        (fp_circle (center 0 0) (end 1.4 0) (stroke (width 0.12) (type solid)) (fill none) (layer "F.SilkS")))"#;

fn parse_builtin(source: &str) -> FootprintAsset {
    let mut asset = parse_kicad_footprint(source).expect("bundled physical footprint");
    asset.provenance.library = Some("Raf generic / project license".into());
    asset
}

fn with_id(mut asset: FootprintAsset, id: &str) -> FootprintAsset {
    asset.id = id.to_string();
    asset.name = id.to_string();
    asset
}

pub fn assets() -> Vec<FootprintAsset> {
    [R_0805, LED_0805, POWER_P254]
        .into_iter()
        .map(parse_builtin)
        .collect()
}

/// Physical millimeter asset for a schematic default footprint id.
///
/// The returned asset id matches the schematic footprint string so PCB sync
/// can embed it without renaming the component.
pub fn asset_for_id(id: &str) -> Option<FootprintAsset> {
    match id {
        "0805" => Some(with_id(parse_builtin(R_0805), "0805")),
        "Raf_R_0805_Generic" => Some(parse_builtin(R_0805)),
        "Raf_LED_0805_Generic" => Some(parse_builtin(LED_0805)),
        "Raf_PowerInput_P2.54mm" => Some(parse_builtin(POWER_P254)),
        "MAG-10x5" => Some(parse_builtin(MAG_10X5)),
        "BAT-18650" => Some(parse_builtin(BAT_18650)),
        "TP-GND" => Some(parse_builtin(TP_GND)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bundled_land_patterns_have_physical_geometry_and_stable_identity() {
        let assets = super::assets();
        assert_eq!(assets.len(), 3);
        for (a, b) in assets.iter().zip(super::assets()) {
            assert!(a.is_fabrication_ready(), "{:?}", a.validate());
            assert_eq!(a.id, b.id);
            assert_eq!(a.pads.len(), 2);
            assert!(a.dimensions_mm().unwrap().width < 8.0);
        }
    }

    #[test]
    fn schematic_default_ids_resolve_to_millimeter_assets() {
        for id in ["0805", "MAG-10x5", "BAT-18650", "TP-GND"] {
            let asset = super::asset_for_id(id).expect(id);
            assert_eq!(asset.id, id);
            assert!(asset.is_fabrication_ready(), "{id}: {:?}", asset.validate());
            let size = asset.dimensions_mm().expect(id);
            assert!(size.width < 90.0 && size.height < 30.0, "{id} {size:?}");
        }
        let chip = super::asset_for_id("0805").unwrap();
        assert!(chip.dimensions_mm().unwrap().width < 5.0);
    }
}
