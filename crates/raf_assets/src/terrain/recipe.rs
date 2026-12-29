//! Reusable terrain recipes shared by Quick Start, commands and Agents.
//!
//! A recipe is a portable JSON document describing generator, climate, layer
//! palette and optional logical regions. Applying a recipe always produces a
//! real validated manifest; there are no placeholder previews.

use std::path::Path;

use raf_core::terrain::{
    TerrainClimate, TerrainGeneratorParams, TerrainLayerDef, TerrainLayerPreset,
    TerrainRegionBounds, TerrainRegionRecord, TerrainRegionShape, TerrainWorldExtent,
    TERRAIN_REGION_BOUNDS_EPSILON,
};
use serde::{Deserialize, Serialize};

use super::manifest::{TerrainManifest, TerrainManifestError};
use super::surface_palette::starter_layers;

/// Built-in recipe ids in stable display order.
pub const TERRAIN_RECIPE_IDS: &[&str] =
    &["flat", "hills", "mountains", "islands", "valley", "endless"];

const BUILTIN_RECIPES: &[(&str, &str)] = &[
    (
        "flat",
        include_str!("../../../../assets/terrain/recipes/flat.json"),
    ),
    (
        "hills",
        include_str!("../../../../assets/terrain/recipes/hills.json"),
    ),
    (
        "mountains",
        include_str!("../../../../assets/terrain/recipes/mountains.json"),
    ),
    (
        "islands",
        include_str!("../../../../assets/terrain/recipes/islands.json"),
    ),
    (
        "valley",
        include_str!("../../../../assets/terrain/recipes/valley.json"),
    ),
    (
        "endless",
        include_str!("../../../../assets/terrain/recipes/endless.json"),
    ),
];

/// One logical region authored by a recipe.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainRecipeRegion {
    pub name: String,
    /// Explicit terrain-local bounds in meters.
    pub bounds: Option<TerrainRegionBounds>,
    /// Fractional bounds `[min_x, min_z, max_x, max_z]` in 0..=1 scaled by
    /// the world size. Ignored when `bounds` is present.
    pub bounds_fraction: Option<[f32; 4]>,
    pub shape: Option<TerrainRegionShape>,
    pub seed: Option<u64>,
    pub generator: Option<TerrainGeneratorParams>,
    pub climate: Option<TerrainClimate>,
    pub layers: Option<Vec<TerrainLayerPreset>>,
}

/// Portable terrain recipe.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainRecipe {
    pub name: String,
    pub label: String,
    pub description: String,
    pub size_m: Option<f32>,
    pub extent: Option<TerrainWorldExtent>,
    pub seed: Option<u64>,
    pub generator: Option<TerrainGeneratorParams>,
    pub height_scale_m: Option<f32>,
    pub base_height_m: Option<f32>,
    pub climate: Option<TerrainClimate>,
    pub layers: Option<Vec<TerrainLayerDef>>,
    pub starter_palette: bool,
    #[serde(default)]
    pub regions: Vec<TerrainRecipeRegion>,
    /// Ask callers to bake the generated surface after applying the recipe.
    pub bake: bool,
    /// LOD levels requested by `bake`; empty means LOD0 only.
    #[serde(default)]
    pub bake_lods: Vec<u8>,
}

impl TerrainRecipe {
    pub fn from_json_str(input: &str) -> Result<Self, String> {
        let recipe: Self =
            serde_json::from_str(input).map_err(|error| format!("Invalid recipe JSON: {error}"))?;
        recipe.validate()?;
        Ok(recipe)
    }

    pub fn to_json_string_pretty(&self) -> Result<String, String> {
        self.validate()?;
        serde_json::to_string_pretty(self).map_err(|error| error.to_string())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("Recipe name must not be empty.".to_string());
        }
        if self.name.chars().count() > 128 {
            return Err("Recipe name exceeds 128 characters.".to_string());
        }
        if let Some(generator) = &self.generator {
            generator
                .validate()
                .map_err(|error| format!("Recipe generator: {error}"))?;
        }
        if let Some(climate) = &self.climate {
            climate
                .validate()
                .map_err(|error| format!("Recipe climate: {error}"))?;
        }
        if let Some(height_scale) = self.height_scale_m {
            if !height_scale.is_finite() || height_scale <= 0.0 || height_scale > 4096.0 {
                return Err("Recipe height_scale_m must be within 0.01..=4096.".to_string());
            }
        }
        if let Some(base) = self.base_height_m {
            if !base.is_finite() || base.abs() > 32_768.0 {
                return Err("Recipe base_height_m must be finite and within +/-32768.".to_string());
            }
        }
        if let Some(size) = self.size_m {
            if !size.is_finite() || !(16.0..=65_536.0).contains(&size) {
                return Err("Recipe size_m must be within 16..=65536.".to_string());
            }
        }
        if let Some(layers) = &self.layers {
            if layers.len() > 8 {
                return Err("Recipe layers exceed the 8-layer format limit.".to_string());
            }
            for (index, layer) in layers.iter().enumerate() {
                layer
                    .validate(index)
                    .map_err(|error| format!("Recipe layer: {error}"))?;
            }
        }
        let mut names = std::collections::BTreeSet::new();
        for (index, region) in self.regions.iter().enumerate() {
            if region.name.trim().is_empty() {
                return Err(format!("Recipe region {index} needs a name."));
            }
            if !names.insert(region.name.clone()) {
                return Err(format!(
                    "Recipe region name '{}' is duplicated.",
                    region.name
                ));
            }
            if let Some(generator) = &region.generator {
                generator
                    .validate()
                    .map_err(|error| format!("Recipe region '{}': {error}", region.name))?;
            }
            if let Some(climate) = &region.climate {
                climate
                    .validate()
                    .map_err(|error| format!("Recipe region '{}': {error}", region.name))?;
            }
            if let Some(layers) = &region.layers {
                if layers.len() > 8 {
                    return Err(format!(
                        "Recipe region '{}' exceeds the 8-layer format limit.",
                        region.name
                    ));
                }
                for (layer_index, layer) in layers.iter().enumerate() {
                    layer
                        .validate(layer_index, &format!("Recipe region '{}'", region.name))
                        .map_err(|error| error.to_string())?;
                }
            }
            if let Some(fraction) = region.bounds_fraction {
                if fraction.iter().any(|value| !value.is_finite())
                    || fraction[0] < 0.0
                    || fraction[1] < 0.0
                    || fraction[2] > 1.0
                    || fraction[3] > 1.0
                    || fraction[0] >= fraction[2]
                    || fraction[1] >= fraction[3]
                {
                    return Err(format!(
                        "Recipe region '{}' bounds_fraction must be ordered within 0..=1.",
                        region.name
                    ));
                }
            } else if let Some(bounds) = region.bounds {
                bounds
                    .validate(&format!("Recipe region '{}'", region.name))
                    .map_err(|error| error.to_string())?;
            } else {
                return Err(format!(
                    "Recipe region '{}' needs bounds or bounds_fraction.",
                    region.name
                ));
            }
        }
        Ok(())
    }

    /// Apply world-level fields to a manifest. Regions are applied separately
    /// with [`Self::apply_regions`] so scene nodes can be synchronized.
    pub fn apply_manifest(&self, manifest: &mut TerrainManifest) -> Result<(), String> {
        self.validate()?;
        if let Some(size) = self.size_m {
            manifest.size_m = size;
        }
        if let Some(extent) = self.extent {
            manifest.extent = extent;
        }
        if let Some(seed) = self.seed {
            manifest.seed = seed;
        }
        if let Some(generator) = self.generator {
            manifest.generator = generator;
        }
        if let Some(height_scale) = self.height_scale_m {
            manifest.height_scale_m = height_scale;
        }
        if let Some(base) = self.base_height_m {
            manifest.base_height_m = base;
        }
        if let Some(climate) = self.climate {
            manifest.climate = climate;
        }
        if let Some(layers) = &self.layers {
            manifest.layers = layers.clone();
            manifest.layer_presets.clear();
            manifest.layer_presets_from_world_layers();
        } else if self.starter_palette && manifest.layers.is_empty() {
            manifest.layers = starter_layers();
            manifest.layer_presets.clear();
            manifest.layer_presets_from_world_layers();
        }
        manifest.region_model = true;
        if manifest.is_endless() {
            manifest.procedural_surface = true;
        }
        Ok(())
    }

    /// Replace the manifest's logical regions with the recipe regions.
    ///
    /// Existing page records are discarded; callers that need page data to
    /// survive must reject recipe region replacement beforehand.
    pub fn apply_regions(
        &self,
        manifest: &mut TerrainManifest,
    ) -> Result<Vec<TerrainRegionRecord>, String> {
        let mut records = Vec::new();
        for (index, region) in self.regions.iter().enumerate() {
            let bounds = if let Some(bounds) = region.bounds {
                bounds
            } else if let Some(fraction) = region.bounds_fraction {
                TerrainRegionBounds::new(
                    fraction[0] * manifest.size_m,
                    fraction[1] * manifest.size_m,
                    fraction[2] * manifest.size_m,
                    fraction[3] * manifest.size_m,
                )
            } else {
                return Err(format!("Recipe region '{}' has no bounds.", region.name));
            };
            let ordinal = index as u32;
            let mut record = TerrainRegionRecord::new(region.name.clone(), bounds, ordinal);
            record.uuid = manifest.deterministic_region_uuid(ordinal);
            record.seed = region.seed.unwrap_or(0);
            record.generator = region.generator;
            record.climate = region.climate;
            record.shape = region.shape.clone().unwrap_or(TerrainRegionShape::Rect);
            record.visible = true;
            record.locked = false;
            record.is_default = false;
            record.layers = if let Some(layers) = &region.layers {
                layers.clone()
            } else if !manifest.layer_presets.is_empty() {
                manifest.layer_presets.clone()
            } else if !manifest.layers.is_empty() {
                manifest
                    .layers
                    .iter()
                    .enumerate()
                    .map(|(layer_index, layer)| TerrainLayerPreset::from_def(layer_index, layer))
                    .collect()
            } else {
                Vec::new()
            };
            records.push(record);
        }
        if records.is_empty() {
            let region = manifest.default_region_record("Terrain Region");
            records.push(region);
        }
        manifest.regions = records.clone();
        manifest.region_model = true;
        if manifest.is_endless() {
            manifest.procedural_surface = true;
        }
        manifest
            .validate()
            .map_err(|error: TerrainManifestError| error.to_string())?;
        Ok(records)
    }
}

pub fn builtin_recipes() -> Vec<TerrainRecipe> {
    BUILTIN_RECIPES
        .iter()
        .filter_map(|(_, raw)| TerrainRecipe::from_json_str(raw).ok())
        .collect()
}

pub fn builtin_recipe(reference: &str) -> Option<TerrainRecipe> {
    let normalized = reference.trim().to_ascii_lowercase();
    let stem = normalized
        .strip_suffix(".json")
        .unwrap_or(&normalized)
        .rsplit('/')
        .next()
        .unwrap_or(&normalized);
    BUILTIN_RECIPES
        .iter()
        .find(|(id, _)| *id == stem)
        .and_then(|(_, raw)| TerrainRecipe::from_json_str(raw).ok())
}

/// Resolve a built-in id or a project recipe stored under `assets/terrain/recipes`.
pub fn resolve_recipe(
    project_root: &Path,
    reference: &str,
) -> Result<(TerrainRecipe, String), String> {
    let trimmed = reference.trim();
    if trimmed.is_empty() {
        return Err("A recipe id or path is required.".to_string());
    }
    if !trimmed.contains('/') && !trimmed.contains('\\') {
        if let Some(recipe) = builtin_recipe(trimmed) {
            let name = recipe.name.clone();
            return Ok((recipe, name));
        }
    }
    let candidate = if trimmed.to_ascii_lowercase().ends_with(".json") {
        trimmed.to_string()
    } else {
        format!("terrain/recipes/{trimmed}.json")
    };
    let normalized = crate::asset_paths::normalize_reference(&candidate)
        .map_err(|error| format!("Invalid recipe path '{reference}': {error}"))?;
    let path = crate::asset_paths::join_normalized(&project_root.join("assets"), &normalized);
    let raw = std::fs::read_to_string(&path)
        .map_err(|error| format!("Cannot read recipe '{normalized}': {error}"))?;
    let recipe = TerrainRecipe::from_json_str(&raw)?;
    Ok((recipe, normalized))
}

/// Validate that a recipe's regions fit inside a world and do not overlap.
pub fn validate_recipe_for_world(
    recipe: &TerrainRecipe,
    manifest: &TerrainManifest,
) -> Result<(), String> {
    let mut probe = manifest.clone();
    recipe.apply_manifest(&mut probe)?;
    probe.regions.clear();
    let mut records = Vec::new();
    for (index, region) in recipe.regions.iter().enumerate() {
        let bounds = region
            .bounds
            .or_else(|| {
                region.bounds_fraction.map(|fraction| {
                    TerrainRegionBounds::new(
                        fraction[0] * probe.size_m,
                        fraction[1] * probe.size_m,
                        fraction[2] * probe.size_m,
                        fraction[3] * probe.size_m,
                    )
                })
            })
            .ok_or_else(|| format!("Recipe region '{}' has no bounds.", region.name))?;
        let mut record = TerrainRegionRecord::new(region.name.clone(), bounds, index as u32);
        record.generator = region.generator;
        record.climate = region.climate;
        record.shape = region.shape.clone().unwrap_or(TerrainRegionShape::Rect);
        records.push(record);
    }
    if records.is_empty() {
        return Ok(());
    }
    if probe.is_endless() {
        for record in &records {
            record
                .bounds
                .validate(&format!("Recipe region '{}'", record.name))?;
            if record.bounds.min_x.abs() > 1_000_000.0
                || record.bounds.max_x.abs() > 1_000_000.0
                || record.bounds.min_z.abs() > 1_000_000.0
                || record.bounds.max_z.abs() > 1_000_000.0
            {
                return Err(format!(
                    "Recipe region '{}' is outside the authored Endless range.",
                    record.name
                ));
            }
        }
    } else {
        for record in &records {
            let bounds = record.bounds;
            if bounds.min_x < -TERRAIN_REGION_BOUNDS_EPSILON
                || bounds.min_z < -TERRAIN_REGION_BOUNDS_EPSILON
                || bounds.max_x > probe.size_m + TERRAIN_REGION_BOUNDS_EPSILON
                || bounds.max_z > probe.size_m + TERRAIN_REGION_BOUNDS_EPSILON
            {
                return Err(format!(
                    "Recipe region '{}' must stay inside the 0..={} m terrain.",
                    record.name, probe.size_m
                ));
            }
        }
    }
    for (left_index, left) in records.iter().enumerate() {
        for right in records.iter().skip(left_index + 1) {
            if left
                .bounds
                .overlaps_area(&right.bounds, TERRAIN_REGION_BOUNDS_EPSILON * 10.0)
            {
                return Err(format!(
                    "Recipe regions '{}' and '{}' overlap.",
                    left.name, right.name
                ));
            }
        }
    }
    Ok(())
}
