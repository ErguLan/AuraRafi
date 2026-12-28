use glam::Vec2;
use serde::{Deserialize, Serialize};

use super::builtin_footprints;
use super::footprint_asset::FootprintAsset;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FootprintPadDefinition {
    pub name: String,
    pub offset: Vec2,
    pub size: Vec2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FootprintDefinition {
    pub id: String,
    pub body_size: Vec2,
    pub pads: Vec<FootprintPadDefinition>,
    pub preview_asset: Option<String>,
}

/// Resolves a PCB footprint in millimeters.
///
/// Built-in schematic ids map onto the physical `FootprintAsset` catalog.
/// Unknown ids receive a compact generic land pattern, never the old canvas-unit
/// illustrations.
pub fn footprint_definition(id: &str, pin_count: usize) -> FootprintDefinition {
    if let Some(asset) = builtin_footprints::asset_for_id(id) {
        return definition_from_asset(id, &asset);
    }
    generic_footprint(id, pin_count.max(1))
}

pub fn definition_from_asset(id: &str, asset: &FootprintAsset) -> FootprintDefinition {
    let size = asset.dimensions_mm().unwrap_or_default();
    FootprintDefinition {
        id: id.to_string(),
        body_size: Vec2::new(size.width as f32, size.height as f32),
        pads: asset
            .pads
            .iter()
            .map(|pad| FootprintPadDefinition {
                name: pad.number.clone(),
                offset: Vec2::new(pad.position_mm.x as f32, pad.position_mm.y as f32),
                size: Vec2::new(pad.size_mm.width as f32, pad.size_mm.height as f32),
            })
            .collect(),
        preview_asset: preview_asset_for(id),
    }
}

fn preview_asset_for(id: &str) -> Option<String> {
    match id {
        "0805" => Some("footprints/0805.png".to_string()),
        "MAG-10x5" => Some("footprints/MAG-10x5.png".to_string()),
        "BAT-18650" => Some("footprints/BAT-18650.png".to_string()),
        "TP-GND" => Some("footprints/TP-GND.png".to_string()),
        _ => None,
    }
}

fn generic_footprint(id: &str, pin_count: usize) -> FootprintDefinition {
    let pads = if pin_count <= 2 {
        vec![
            FootprintPadDefinition {
                name: "1".to_string(),
                offset: Vec2::new(-1.27, 0.0),
                size: Vec2::new(1.6, 1.6),
            },
            FootprintPadDefinition {
                name: "2".to_string(),
                offset: Vec2::new(1.27, 0.0),
                size: Vec2::new(1.6, 1.6),
            },
        ]
    } else {
        let left_count = ((pin_count as f32) / 2.0).ceil() as usize;
        let right_count = pin_count.saturating_sub(left_count);
        let row_pitch = 2.54;
        let left_span = (left_count.saturating_sub(1)) as f32 * row_pitch;
        let right_span = (right_count.saturating_sub(1)) as f32 * row_pitch;
        let mut pads = Vec::with_capacity(pin_count);

        for idx in 0..left_count {
            pads.push(FootprintPadDefinition {
                name: (idx + 1).to_string(),
                offset: Vec2::new(-3.81, idx as f32 * row_pitch - left_span * 0.5),
                size: Vec2::new(1.6, 1.6),
            });
        }

        for idx in 0..right_count {
            pads.push(FootprintPadDefinition {
                name: (left_count + idx + 1).to_string(),
                offset: Vec2::new(3.81, idx as f32 * row_pitch - right_span * 0.5),
                size: Vec2::new(1.6, 1.6),
            });
        }

        pads
    };

    FootprintDefinition {
        id: id.to_string(),
        body_size: Vec2::new(7.62, (pin_count.max(2) as f32 * 2.54).max(5.08)),
        pads,
        preview_asset: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_ids_use_millimeter_bodies_not_canvas_illustrations() {
        let chip = footprint_definition("0805", 2);
        assert!(chip.body_size.x < 5.0 && chip.body_size.y < 4.0);
        assert!((chip.pads[0].offset.x + 0.95).abs() < 0.05);
        let battery = footprint_definition("BAT-18650", 2);
        assert!(battery.body_size.x < 90.0);
        assert!(battery.pads[0].offset.x > -40.0);
        let unknown = footprint_definition("DIP-8", 8);
        assert!(unknown.body_size.x < 20.0);
        assert_eq!(unknown.pads.len(), 8);
    }
}
