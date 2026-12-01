//! Terrain material layers, automatic slope/height rules, and weight blending.

use serde::{Deserialize, Serialize};

use super::types::{
    validate_asset_path, TERRAIN_MAX_LAYERS, TERRAIN_MAX_SAMPLES_PER_CHUNK,
};

/// Audio extensions accepted for impact sound references.
pub const TERRAIN_IMPACT_SOUND_EXTENSIONS: &[&str] = &["wav", "ogg", "mp3", "flac"];
/// Material document extension accepted for terrain layers.
pub const TERRAIN_MATERIAL_EXTENSION: &str = "rafmat";

/// One material layer in a terrain asset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainLayerDef {
    /// Project-relative `.rafmat` document under `assets`.
    pub material: String,
    /// Texture tiling multiplier in world space.
    pub tiling: f32,
    /// Flat preview color used by tools before materials are resolved.
    pub preview_color: [u8; 4],
    /// Surface friction consumed by character/physics runtime later.
    pub friction: f32,
    /// Optional project-relative impact sound.
    pub impact_sound: Option<String>,
}

impl Default for TerrainLayerDef {
    fn default() -> Self {
        Self {
            material: String::new(),
            tiling: 1.0,
            preview_color: [150, 150, 150, 255],
            friction: 0.8,
            impact_sound: None,
        }
    }
}

impl TerrainLayerDef {
    pub fn validate(&self, index: usize) -> Result<(), String> {
        validate_asset_path(
            &self.material,
            &[TERRAIN_MATERIAL_EXTENSION],
            &format!("Layer {index} material"),
        )?;
        if !self.tiling.is_finite() || !(0.01..=512.0).contains(&self.tiling) {
            return Err(format!(
                "Layer {index} tiling must be finite and within 0.01..=512."
            ));
        }
        if !self.friction.is_finite() || !(0.0..=2.0).contains(&self.friction) {
            return Err(format!(
                "Layer {index} friction must be finite and within 0.0..=2.0."
            ));
        }
        if let Some(sound) = self.impact_sound.as_deref() {
            validate_asset_path(
                sound,
                TERRAIN_IMPACT_SOUND_EXTENSIONS,
                &format!("Layer {index} impact sound"),
            )?;
        }
        Ok(())
    }
}

/// Automatic layer selection based on surface slope and height.
///
/// Rules only add weight to their target layer; the first layer always keeps a
/// base weight so unmatched terrain has a defined material.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainAutoRule {
    /// Target layer index. Must reference an existing layer.
    pub layer: u16,
    pub min_slope_deg: f32,
    pub max_slope_deg: f32,
    pub min_height_m: f32,
    pub max_height_m: f32,
    /// Transition width inside both slope and height ranges, in degrees and
    /// meters respectively. Zero produces a hard threshold.
    pub feather: f32,
}

impl Default for TerrainAutoRule {
    fn default() -> Self {
        Self {
            layer: 0,
            min_slope_deg: 0.0,
            max_slope_deg: 90.0,
            min_height_m: -16_384.0,
            max_height_m: 16_384.0,
            feather: 4.0,
        }
    }
}

impl TerrainAutoRule {
    pub fn validate(&self, index: usize, layer_count: usize) -> Result<(), String> {
        if self.layer as usize >= layer_count {
            return Err(format!(
                "Auto rule {index} targets layer {}, but the asset has {layer_count} layers.",
                self.layer
            ));
        }
        if !self.min_slope_deg.is_finite()
            || !self.max_slope_deg.is_finite()
            || self.min_slope_deg < 0.0
            || self.max_slope_deg > 90.0
            || self.min_slope_deg >= self.max_slope_deg
        {
            return Err(format!(
                "Auto rule {index} slope range must be finite, ordered, and within 0..=90 degrees."
            ));
        }
        if !self.min_height_m.is_finite()
            || !self.max_height_m.is_finite()
            || self.min_height_m >= self.max_height_m
            || self.min_height_m.abs() > 32_768.0
            || self.max_height_m.abs() > 32_768.0
        {
            return Err(format!(
                "Auto rule {index} height range must be finite, ordered, and within ±32768 m."
            ));
        }
        if !self.feather.is_finite() || !(0.0..=4096.0).contains(&self.feather) {
            return Err(format!(
                "Auto rule {index} feather must be finite and within 0..=4096."
            ));
        }
        Ok(())
    }

    /// Blended match weight in `[0, 1]`.
    pub fn weight_at(&self, height_m: f32, slope_degrees: f32) -> f32 {
        if !height_m.is_finite() || !slope_degrees.is_finite() {
            return 0.0;
        }
        let slope = band_weight(
            slope_degrees,
            self.min_slope_deg,
            self.max_slope_deg,
            self.feather,
        );
        let height = band_weight(
            height_m,
            self.min_height_m,
            self.max_height_m,
            self.feather,
        );
        slope.min(height)
    }
}

/// Validate all layer definitions and rules in one place.
pub fn validate_layers(
    layers: &[TerrainLayerDef],
    rules: &[TerrainAutoRule],
) -> Result<(), String> {
    if layers.len() > TERRAIN_MAX_LAYERS {
        return Err(format!(
            "Terrain assets support at most {TERRAIN_MAX_LAYERS} layers."
        ));
    }
    for (index, layer) in layers.iter().enumerate() {
        layer.validate(index)?;
    }
    if rules.len() > 64 {
        return Err("Terrain assets support at most 64 automatic rules.".to_string());
    }
    for (index, rule) in rules.iter().enumerate() {
        rule.validate(index, layers.len())?;
    }
    Ok(())
}

/// Evaluate normalized per-layer weights for one surface sample.
pub fn evaluate_layer_weights(
    layer_count: usize,
    rules: &[TerrainAutoRule],
    height_m: f32,
    slope_degrees: f32,
) -> Vec<f32> {
    if layer_count == 0 {
        return Vec::new();
    }
    let mut weights = vec![0.0f32; layer_count.min(TERRAIN_MAX_LAYERS)];
    weights[0] = 1.0;
    for rule in rules {
        let index = rule.layer as usize;
        if index >= weights.len() {
            continue;
        }
        weights[index] += rule.weight_at(height_m, slope_degrees);
    }
    let total: f32 = weights.iter().copied().filter(|value| value.is_finite()).sum();
    if total > 1e-6 {
        for weight in &mut weights {
            *weight = (*weight / total).clamp(0.0, 1.0);
        }
    } else {
        weights.fill(0.0);
        weights[0] = 1.0;
    }
    weights
}

/// Quantize normalized layer weights into bytes. The values are scaled to sum
/// to 255 so a page sample does not lose energy after roundtrips.
pub fn quantize_layer_weights(weights: &[f32]) -> Vec<u8> {
    if weights.is_empty() {
        return Vec::new();
    }
    let mut bytes: Vec<u8> = weights
        .iter()
        .map(|weight| {
            if weight.is_finite() && *weight > 0.0 {
                (*weight * 255.0).round().clamp(0.0, 255.0) as u8
            } else {
                0
            }
        })
        .collect();
    let sum: i32 = bytes.iter().map(|value| *value as i32).sum();
    if sum == 0 {
        bytes[0] = 255;
        return bytes;
    }
    let difference = 255 - sum;
    if difference != 0 {
        if let Some((index, _)) = bytes
            .iter()
            .enumerate()
            .max_by_key(|(_, value)| **value)
        {
            bytes[index] = (bytes[index] as i32 + difference).clamp(0, 255) as u8;
        }
    }
    bytes
}

/// Decode byte weights back to normalized floats. A fully zero sample falls
/// back to the first layer so consumers always have a defined material.
pub fn decode_layer_weights(bytes: &[u8]) -> Vec<f32> {
    if bytes.is_empty() {
        return Vec::new();
    }
    let total: u32 = bytes.iter().map(|value| *value as u32).sum();
    if total == 0 {
        let mut weights = vec![0.0f32; bytes.len()];
        weights[0] = 1.0;
        return weights;
    }
    bytes
        .iter()
        .map(|value| *value as f32 / total as f32)
        .collect()
}

/// Number of samples in a layer-weight page, shared with the height page.
pub fn validate_layer_sample_count(samples: usize) -> Result<(), String> {
    if samples < 2 || samples > TERRAIN_MAX_SAMPLES_PER_CHUNK {
        return Err(format!(
            "Layer sample count must be within 2..={TERRAIN_MAX_SAMPLES_PER_CHUNK}."
        ));
    }
    Ok(())
}

fn band_weight(value: f32, min: f32, max: f32, feather: f32) -> f32 {
    if value < min || value > max {
        return 0.0;
    }
    if feather <= 1e-6 {
        return 1.0;
    }
    let lower = ((value - min) / feather).clamp(0.0, 1.0);
    let upper = ((max - value) / feather).clamp(0.0, 1.0);
    smoothstep(lower.min(upper))
}

fn smoothstep(value: f32) -> f32 {
    let t = value.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
