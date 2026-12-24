//! Deterministic terrain presets and CPU shaded-relief previews.
//!
//! Presets are expressed only with `TerrainBrushStroke` dabs. Sculpting a
//! preset and rendering its preview therefore share the same implementation;
//! there are no placeholder icons or renderer/AGB dependencies.

use std::sync::OnceLock;

use super::brush::{apply_height_brush, TerrainBrushFalloff, TerrainBrushMode, TerrainBrushStroke};
use super::regions::TerrainRegionBounds;

/// Smallest accepted preview edge, in pixels.
pub const TERRAIN_PREVIEW_MIN_PX: u32 = 128;
/// Largest accepted preview edge, in pixels.
pub const TERRAIN_PREVIEW_MAX_PX: u32 = 256;
/// Default preview edge, in pixels.
pub const TERRAIN_PREVIEW_DEFAULT_PX: u32 = 192;

/// One named terrain stamp built from brush dabs.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainPreset {
    pub id: &'static str,
    pub label: &'static str,
    /// Radius used by previews and as the default UI radius.
    pub default_radius_m: f32,
    /// Dabs in normalized local space (-1..=1), using `default_radius_m`.
    pub dabs: Vec<TerrainBrushStroke>,
}

impl TerrainPreset {
    /// Translate and scale the preset into world dabs. Heights scale with the
    /// radius ratio so a larger mountain remains mountain-shaped.
    pub fn stamp_at(
        &self,
        center_x: f32,
        center_z: f32,
        radius_m: f32,
        base_height_m: f32,
    ) -> Vec<TerrainBrushStroke> {
        let ratio = (radius_m / self.default_radius_m).clamp(0.1, 16.0);
        self.dabs
            .iter()
            .map(|dab| {
                let mut stroke = dab.clone();
                stroke.center_x = center_x + dab.center_x * radius_m;
                stroke.center_z = center_z + dab.center_z * radius_m;
                stroke.radius_m = (dab.radius_m * radius_m).max(0.01);
                stroke.symmetry_origin = [center_x, center_z];
                stroke.bounds = dab.bounds.map(|bounds| TerrainRegionBounds {
                    min_x: center_x + bounds.min_x * radius_m,
                    min_z: center_z + bounds.min_z * radius_m,
                    max_x: center_x + bounds.max_x * radius_m,
                    max_z: center_z + bounds.max_z * radius_m,
                });
                match &mut stroke.mode {
                    TerrainBrushMode::Raise | TerrainBrushMode::Lower => {
                        stroke.strength *= ratio;
                    }
                    TerrainBrushMode::Noise { amplitude_m, .. } => {
                        *amplitude_m *= ratio;
                    }
                    TerrainBrushMode::Flatten { target_height_m } => {
                        *target_height_m += base_height_m;
                    }
                    _ => {}
                }
                stroke
            })
            .collect()
    }
}

/// RGBA shaded-relief preview generated from the actual stamp dabs.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainPresetPreview {
    pub preset: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub min_height_m: f32,
    pub max_height_m: f32,
    pub hash: u64,
}

static PRESETS: OnceLock<Vec<TerrainPreset>> = OnceLock::new();

/// World-scale templates are explicitly deferred. They are not presets and
/// must not be exposed as placeholder commands until a roadmap item defines
/// their region layout, climate and layer stack.
pub const TERRAIN_DEFERRED_TEMPLATES: &[&str] = &[
    "island",
    "cordillera",
    "canon",
    "costa",
    "desierto",
    "valle_glacial",
];

/// Every supported preset id.
pub const TERRAIN_PRESET_IDS: &[&str] = &[
    "mountain",
    "hill",
    "plateau",
    "crater",
    "valley",
    "river",
    "cliff",
    "island",
    "plain",
    "flat_road",
];

/// All presets in stable UI order.
pub fn terrain_presets() -> &'static [TerrainPreset] {
    PRESETS.get_or_init(build_presets)
}

/// Resolve a preset by id or common alias.
pub fn terrain_preset(id: &str) -> Option<&'static TerrainPreset> {
    let normalized = id.trim().to_ascii_lowercase().replace([' ', '-'], "_");
    let normalized = match normalized.as_str() {
        "flatroad" | "road" => "flat_road",
        other => other,
    };
    terrain_presets()
        .iter()
        .find(|preset| preset.id == normalized)
}

/// Compact list for command responses and UI catalogs.
pub fn terrain_preset_rows() -> Vec<serde_json::Value> {
    terrain_presets()
        .iter()
        .map(|preset| {
            serde_json::json!({
                "id": preset.id,
                "label": preset.label,
                "default_radius_m": preset.default_radius_m,
                "dabs": preset.dabs.len(),
            })
        })
        .collect()
}

fn stroke(
    x: f32,
    z: f32,
    radius: f32,
    strength: f32,
    mode: TerrainBrushMode,
) -> TerrainBrushStroke {
    TerrainBrushStroke {
        center_x: x,
        center_z: z,
        radius_m: radius,
        strength,
        mode,
        ..TerrainBrushStroke::default()
    }
}

fn build_presets() -> Vec<TerrainPreset> {
    let smooth = TerrainBrushFalloff::Smooth;
    let sharp = TerrainBrushFalloff::Sharp;
    let linear = TerrainBrushFalloff::Linear;
    vec![
        TerrainPreset {
            id: "mountain",
            label: "Mountain",
            default_radius_m: 32.0,
            dabs: vec![
                stroke(0.0, 0.0, 1.0, 14.0, TerrainBrushMode::Raise).with_falloff(smooth.clone()),
                stroke(-0.2, 0.15, 0.62, 9.0, TerrainBrushMode::Raise).with_falloff(smooth.clone()),
                stroke(0.22, -0.18, 0.46, 7.0, TerrainBrushMode::Raise)
                    .with_falloff(smooth.clone()),
                stroke(
                    0.0,
                    0.0,
                    0.9,
                    1.4,
                    TerrainBrushMode::Noise {
                        amplitude_m: 1.4,
                        frequency: 0.16,
                        seed: 0x4A_11,
                    },
                )
                .with_falloff(linear.clone()),
                stroke(0.0, 0.0, 0.7, 0.35, TerrainBrushMode::Smooth).with_falloff(smooth.clone()),
            ],
        },
        TerrainPreset {
            id: "hill",
            label: "Hill",
            default_radius_m: 24.0,
            dabs: vec![
                stroke(0.0, 0.0, 1.0, 5.0, TerrainBrushMode::Raise).with_falloff(smooth.clone()),
                stroke(0.12, -0.1, 0.55, 1.8, TerrainBrushMode::Raise).with_falloff(smooth.clone()),
                stroke(
                    0.0,
                    0.0,
                    0.85,
                    0.35,
                    TerrainBrushMode::Noise {
                        amplitude_m: 0.35,
                        frequency: 0.35,
                        seed: 0xA2_02,
                    },
                ),
                stroke(0.0, 0.0, 0.8, 0.4, TerrainBrushMode::Smooth).with_falloff(smooth.clone()),
            ],
        },
        TerrainPreset {
            id: "plateau",
            label: "Plateau",
            default_radius_m: 28.0,
            dabs: vec![
                stroke(
                    0.0,
                    0.0,
                    1.0,
                    1.0,
                    TerrainBrushMode::Flatten {
                        target_height_m: 7.0,
                    },
                )
                .with_falloff(sharp.clone()),
                stroke(
                    0.0,
                    0.0,
                    1.0,
                    1.0,
                    TerrainBrushMode::Flatten {
                        target_height_m: 7.0,
                    },
                )
                .with_falloff(linear.clone()),
                stroke(
                    0.0,
                    0.0,
                    1.0,
                    0.5,
                    TerrainBrushMode::Terrace {
                        step_m: 0.5,
                        strength: 0.25,
                    },
                )
                .with_falloff(smooth.clone()),
            ],
        },
        TerrainPreset {
            id: "crater",
            label: "Crater",
            default_radius_m: 30.0,
            dabs: {
                let mut dabs = vec![
                    stroke(0.0, 0.0, 0.55, 9.0, TerrainBrushMode::Lower)
                        .with_falloff(smooth.clone()),
                    stroke(
                        0.0,
                        0.0,
                        0.9,
                        1.6,
                        TerrainBrushMode::Noise {
                            amplitude_m: 1.6,
                            frequency: 0.22,
                            seed: 0xC4_44,
                        },
                    )
                    .with_falloff(linear.clone()),
                ];
                for index in 0..10 {
                    let angle = index as f32 / 10.0 * std::f32::consts::TAU;
                    dabs.push(
                        stroke(
                            angle.cos() * 0.68,
                            angle.sin() * 0.68,
                            0.27,
                            5.2,
                            TerrainBrushMode::Raise,
                        )
                        .with_falloff(smooth.clone()),
                    );
                }
                dabs.push(
                    stroke(0.0, 0.0, 0.75, 0.35, TerrainBrushMode::Smooth)
                        .with_falloff(smooth.clone()),
                );
                dabs
            },
        },
        TerrainPreset {
            id: "valley",
            label: "Valley",
            default_radius_m: 34.0,
            dabs: vec![
                stroke(0.0, 0.0, 0.95, 7.0, TerrainBrushMode::Lower).with_falloff(smooth.clone()),
                stroke(-0.45, 0.0, 0.55, 4.5, TerrainBrushMode::Lower).with_falloff(smooth.clone()),
                stroke(0.45, 0.0, 0.55, 4.5, TerrainBrushMode::Lower).with_falloff(smooth.clone()),
                stroke(
                    0.0,
                    0.0,
                    1.0,
                    1.1,
                    TerrainBrushMode::Noise {
                        amplitude_m: 1.1,
                        frequency: 0.1,
                        seed: 0x7A_11,
                    },
                )
                .with_falloff(linear.clone()),
                stroke(0.0, 0.0, 0.9, 0.45, TerrainBrushMode::Smooth).with_falloff(smooth.clone()),
            ],
        },
        TerrainPreset {
            id: "river",
            label: "River",
            default_radius_m: 40.0,
            dabs: {
                let mut dabs = Vec::new();
                for index in 0..17 {
                    let t = index as f32 / 16.0;
                    let x = -0.9 + t * 1.8;
                    let z = (t * std::f32::consts::TAU).sin() * 0.22;
                    dabs.push(
                        stroke(x, z, 0.12, 2.8, TerrainBrushMode::Lower)
                            .with_falloff(smooth.clone()),
                    );
                }
                dabs.push(
                    stroke(0.0, 0.0, 1.0, 0.55, TerrainBrushMode::Smooth)
                        .with_falloff(smooth.clone()),
                );
                dabs
            },
        },
        TerrainPreset {
            id: "cliff",
            label: "Cliff",
            default_radius_m: 28.0,
            dabs: vec![
                {
                    let mut dab = stroke(
                        0.0,
                        0.0,
                        1.15,
                        1.0,
                        TerrainBrushMode::Flatten {
                            target_height_m: 9.0,
                        },
                    )
                    .with_falloff(sharp.clone());
                    dab.bounds = Some(TerrainRegionBounds::new(-1.2, -1.2, 0.0, 1.2));
                    dab
                },
                {
                    let mut dab = stroke(0.0, 0.0, 1.15, 4.0, TerrainBrushMode::Lower)
                        .with_falloff(linear.clone());
                    dab.bounds = Some(TerrainRegionBounds::new(0.0, -1.2, 1.2, 1.2));
                    dab
                },
                stroke(
                    0.0,
                    0.0,
                    0.35,
                    0.8,
                    TerrainBrushMode::Erode { strength: 0.8 },
                )
                .with_falloff(sharp.clone()),
            ],
        },
        TerrainPreset {
            id: "island",
            label: "Island",
            default_radius_m: 36.0,
            dabs: {
                let mut dabs = vec![
                    stroke(0.0, 0.0, 0.92, 8.0, TerrainBrushMode::Raise)
                        .with_falloff(smooth.clone()),
                    stroke(
                        0.0,
                        0.0,
                        0.95,
                        1.3,
                        TerrainBrushMode::Noise {
                            amplitude_m: 1.3,
                            frequency: 0.14,
                            seed: 0x15_1A,
                        },
                    )
                    .with_falloff(linear.clone()),
                    stroke(0.0, 0.0, 0.8, 0.35, TerrainBrushMode::Smooth)
                        .with_falloff(smooth.clone()),
                ];
                for index in 0..18 {
                    let angle = index as f32 / 18.0 * std::f32::consts::TAU;
                    dabs.push(
                        stroke(
                            angle.cos() * 0.95,
                            angle.sin() * 0.95,
                            0.2,
                            3.2,
                            TerrainBrushMode::Lower,
                        )
                        .with_falloff(smooth.clone()),
                    );
                }
                dabs
            },
        },
        TerrainPreset {
            id: "plain",
            label: "Plain",
            default_radius_m: 44.0,
            dabs: vec![
                stroke(
                    0.0,
                    0.0,
                    1.0,
                    1.0,
                    TerrainBrushMode::Flatten {
                        target_height_m: 0.0,
                    },
                )
                .with_falloff(linear.clone()),
                stroke(
                    0.0,
                    0.0,
                    1.0,
                    0.16,
                    TerrainBrushMode::Noise {
                        amplitude_m: 0.16,
                        frequency: 0.18,
                        seed: 0x9A_11,
                    },
                ),
            ],
        },
        TerrainPreset {
            id: "flat_road",
            label: "Flat Road",
            default_radius_m: 24.0,
            dabs: {
                let mut dabs = Vec::new();
                for index in 0..9 {
                    let x = -0.9 + index as f32 / 8.0 * 1.8;
                    let mut dab = stroke(
                        x,
                        0.0,
                        0.16,
                        1.0,
                        TerrainBrushMode::Flatten {
                            target_height_m: 0.0,
                        },
                    )
                    .with_falloff(linear.clone());
                    dab.bounds = Some(TerrainRegionBounds::new(-1.2, -0.16, 1.2, 0.16));
                    dabs.push(dab);
                }
                dabs.push(
                    stroke(0.0, 0.0, 0.2, 0.5, TerrainBrushMode::Smooth)
                        .with_falloff(smooth.clone()),
                );
                dabs
            },
        },
    ]
}

/// Render a deterministic CPU shaded-relief preview for one preset.
pub fn render_preset_preview(id: &str, size_px: u32) -> Result<TerrainPresetPreview, String> {
    let preset = terrain_preset(id).ok_or_else(|| format!("Unknown terrain preset '{id}'."))?;
    let size = size_px.clamp(TERRAIN_PREVIEW_MIN_PX, TERRAIN_PREVIEW_MAX_PX) as usize;
    let span = preset.default_radius_m * 3.2;
    let step = span / (size.saturating_sub(1)).max(1) as f32;
    let origin = -span * 0.5;
    let mut heights = vec![0.0f32; size * size];
    for dab in preset.stamp_at(0.0, 0.0, preset.default_radius_m, 0.0) {
        apply_height_brush(&mut heights, size, origin, origin, step, &dab)?;
    }

    let mut min_height = f32::INFINITY;
    let mut max_height = f32::NEG_INFINITY;
    for height in &heights {
        if height.is_finite() {
            min_height = min_height.min(*height);
            max_height = max_height.max(*height);
        }
    }
    if !min_height.is_finite() || !max_height.is_finite() {
        min_height = 0.0;
        max_height = 0.0;
    }
    let range = (max_height - min_height).max(1.0e-3);
    let light = normalize3([-0.48, 0.78, 0.4]);
    let mut rgba = Vec::with_capacity(size * size * 4);
    for iz in 0..size {
        for ix in 0..size {
            let height = heights[iz * size + ix];
            let left = heights[iz * size + ix.saturating_sub(1)];
            let right = heights[iz * size + (ix + 1).min(size - 1)];
            let back = heights[iz.saturating_sub(1) * size + ix];
            let front = heights[(iz + 1).min(size - 1) * size + ix];
            let normal = normalize3([
                (left - right) / (2.0 * step),
                1.0,
                (back - front) / (2.0 * step),
            ]);
            let diffuse = normal[0] * light[0] + normal[1] * light[1] + normal[2] * light[2];
            let sky = (normal[1] * 0.5 + 0.5).clamp(0.0, 1.0);
            let shade = (0.30 + 0.62 * diffuse.max(0.0) + 0.18 * sky).clamp(0.0, 1.35);
            let normalized = ((height - min_height) / range).clamp(0.0, 1.0);
            let slope = (1.0 - normal[1]).clamp(0.0, 1.0);
            let (r, g, b) = terrain_color(normalized, slope, height, min_height, range);
            let contour =
                if (height / 2.0).fract().abs() < 0.045 || (height / 2.0).fract().abs() > 0.955 {
                    0.90
                } else {
                    1.0
                };
            rgba.push((r as f32 * shade * contour).clamp(0.0, 255.0) as u8);
            rgba.push((g as f32 * shade * contour).clamp(0.0, 255.0) as u8);
            rgba.push((b as f32 * shade * contour).clamp(0.0, 255.0) as u8);
            rgba.push(255);
        }
    }
    let hash = fnv1a64(&rgba);
    Ok(TerrainPresetPreview {
        preset: preset.id.to_string(),
        width: size as u32,
        height: size as u32,
        rgba,
        min_height_m: min_height,
        max_height_m: max_height,
        hash,
    })
}

fn terrain_color(
    normalized: f32,
    slope: f32,
    height: f32,
    min_height: f32,
    range: f32,
) -> (u8, u8, u8) {
    let water = [48u8, 92, 122];
    let sand = [196u8, 180, 132];
    let grass = [82u8, 128, 72];
    let rock = [122u8, 116, 106];
    let snow = [238u8, 242, 246];
    let low = (height - min_height) / range;
    let mut color = if low < 0.08 {
        mix_color(water, sand, (low / 0.08).clamp(0.0, 1.0))
    } else if normalized < 0.45 {
        mix_color(sand, grass, ((normalized - 0.08) / 0.37).clamp(0.0, 1.0))
    } else if normalized < 0.72 {
        mix_color(grass, rock, ((normalized - 0.45) / 0.27).clamp(0.0, 1.0))
    } else {
        mix_color(rock, snow, ((normalized - 0.72) / 0.28).clamp(0.0, 1.0))
    };
    if slope > 0.28 {
        let rock_mix = ((slope - 0.28) / 0.55).clamp(0.0, 1.0) * 0.72;
        color = mix_color(color, rock, rock_mix);
    }
    (color[0], color[1], color[2])
}

fn mix_color(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        (a[0] as f32 + (b[0] as f32 - a[0] as f32) * t) as u8,
        (a[1] as f32 + (b[1] as f32 - a[1] as f32) * t) as u8,
        (a[2] as f32 + (b[2] as f32 - a[2] as f32) * t) as u8,
    ]
}

fn normalize3(value: [f32; 3]) -> [f32; 3] {
    let length_squared = value[0] * value[0] + value[1] * value[1] + value[2] * value[2];
    if length_squared <= f32::EPSILON || !length_squared.is_finite() {
        return [0.0, 1.0, 0.0];
    }
    let inverse = length_squared.sqrt().recip();
    [value[0] * inverse, value[1] * inverse, value[2] * inverse]
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
