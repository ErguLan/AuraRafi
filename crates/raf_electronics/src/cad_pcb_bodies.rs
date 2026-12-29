//! Shared PCB body glyphs for the 2D canvas and the 3D projection.
//!
//! Courtyard stays the placement envelope. The visible body is the physical
//! part: chip, LED, cell, magnet or pad. Both views read this module so a
//! footprint cannot look like one thing on the board and another in 3D.

use glam::Vec2;

use crate::cad_scene::CadShape;
use crate::pcb::{FootprintAsset, FootprintDefinition, PcbComponentPlacement};

/// Visible body of one placed footprint, in millimeters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PcbBodyGlyph {
    pub size: Vec2,
    pub shape: CadShape,
    pub color_rgba: [u8; 4],
    pub height_mm: f32,
    pub led_lens: bool,
}

/// True when this placement should read as an LED rather than a resistor.
pub fn is_led_placement(component: &PcbComponentPlacement) -> bool {
    component.designator.starts_with('D')
        || component.value.eq_ignore_ascii_case("LED")
        || component.footprint == "Raf_LED_0805_Generic"
}

/// Resolves the drawable body from the placement and its physical footprint.
pub fn pcb_body_glyph(
    component: &PcbComponentPlacement,
    footprint: &FootprintDefinition,
    asset: Option<&FootprintAsset>,
) -> PcbBodyGlyph {
    match component.footprint.as_str() {
        "0805" | "Raf_R_0805_Generic" | "Raf_LED_0805_Generic" if is_led_placement(component) => {
            PcbBodyGlyph {
                size: Vec2::new(2.0, 1.25),
                shape: CadShape::RoundRect {
                    corner_radius: 0.18,
                },
                color_rgba: [168, 36, 32, 255],
                height_mm: 0.7,
                led_lens: true,
            }
        }
        "0805" | "Raf_R_0805_Generic" | "Raf_LED_0805_Generic" => PcbBodyGlyph {
            size: Vec2::new(2.0, 1.25),
            shape: CadShape::RoundRect {
                corner_radius: 0.16,
            },
            color_rgba: [42, 42, 46, 255],
            height_mm: 0.55,
            led_lens: false,
        },
        "BAT-18650" => PcbBodyGlyph {
            size: Vec2::new(65.0, 18.0),
            shape: CadShape::Oval,
            color_rgba: [48, 48, 56, 255],
            height_mm: 18.0,
            led_lens: false,
        },
        "MAG-10x5" => PcbBodyGlyph {
            size: Vec2::splat(10.0),
            shape: CadShape::Circle,
            color_rgba: [92, 96, 104, 255],
            height_mm: 5.0,
            led_lens: false,
        },
        "TP-GND" => PcbBodyGlyph {
            size: Vec2::splat(1.6),
            shape: CadShape::Circle,
            color_rgba: [72, 120, 88, 255],
            height_mm: 0.2,
            led_lens: false,
        },
        _ => {
            let size = pad_union_size(footprint, asset)
                .unwrap_or(footprint.body_size)
                .max(Vec2::splat(0.8));
            PcbBodyGlyph {
                size,
                shape: CadShape::RoundRect {
                    corner_radius: size.min_element() * 0.12,
                },
                color_rgba: body_color_for_designator(&component.designator),
                height_mm: 1.2,
                led_lens: false,
            }
        }
    }
}

/// Courtyard or asset bounds used as the placement envelope.
pub fn pcb_courtyard_size(footprint: &FootprintDefinition, asset: Option<&FootprintAsset>) -> Vec2 {
    asset
        .and_then(|asset| asset.dimensions_mm())
        .map(|size| Vec2::new(size.width as f32, size.height as f32))
        .unwrap_or(footprint.body_size)
        .max(Vec2::splat(0.8))
}

fn pad_union_size(footprint: &FootprintDefinition, asset: Option<&FootprintAsset>) -> Option<Vec2> {
    if let Some(asset) = asset {
        let mut min = Vec2::splat(f32::INFINITY);
        let mut max = Vec2::splat(f32::NEG_INFINITY);
        for pad in &asset.pads {
            let half = Vec2::new(pad.size_mm.width as f32, pad.size_mm.height as f32) * 0.5;
            let center = Vec2::new(pad.position_mm.x as f32, pad.position_mm.y as f32);
            min = min.min(center - half);
            max = max.max(center + half);
        }
        return (min.is_finite() && max.is_finite()).then_some((max - min).max(Vec2::splat(0.8)));
    }
    if footprint.pads.is_empty() {
        return None;
    }
    let mut min = Vec2::splat(f32::INFINITY);
    let mut max = Vec2::splat(f32::NEG_INFINITY);
    for pad in &footprint.pads {
        let half = pad.size * 0.5;
        min = min.min(pad.offset - half);
        max = max.max(pad.offset + half);
    }
    (min.is_finite() && max.is_finite()).then_some((max - min).max(Vec2::splat(0.8)))
}

fn body_color_for_designator(designator: &str) -> [u8; 4] {
    if designator.starts_with('D') {
        [168, 36, 32, 255]
    } else if designator.starts_with('V') {
        [48, 48, 56, 255]
    } else {
        [36, 36, 40, 255]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pcb::footprint_definition;
    use uuid::Uuid;

    fn placement(footprint: &str, designator: &str, value: &str) -> PcbComponentPlacement {
        PcbComponentPlacement {
            component_id: Uuid::nil(),
            designator: designator.into(),
            value: value.into(),
            footprint: footprint.into(),
            position: Vec2::ZERO,
            rotation: 0.0,
            layer: crate::pcb::PcbLayer::TopCopper,
            locked: false,
            image_asset: None,
            pad_nets: vec!["A".into(), "B".into()],
        }
    }

    #[test]
    fn led_and_resistor_share_0805_but_not_the_same_body() {
        let footprint = footprint_definition("0805", 2);
        let resistor = pcb_body_glyph(&placement("0805", "R1", "1k"), &footprint, None);
        let led = pcb_body_glyph(&placement("0805", "D1", "LED"), &footprint, None);
        assert_ne!(resistor.color_rgba, led.color_rgba);
        assert!(led.led_lens);
        assert!(!resistor.led_lens);
        assert!(resistor.size.x < 3.2);
    }

    #[test]
    fn battery_body_is_the_cell_not_the_courtyard() {
        let footprint = footprint_definition("BAT-18650", 2);
        let glyph = pcb_body_glyph(&placement("BAT-18650", "V1", "3V7"), &footprint, None);
        assert_eq!(glyph.shape, CadShape::Oval);
        assert!(glyph.size.x < 70.0);
        assert!(pcb_courtyard_size(&footprint, None).x > glyph.size.x);
    }
}
