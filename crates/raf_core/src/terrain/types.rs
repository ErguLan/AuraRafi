//! Terrain asset references, instance data, and generator parameters.
//!
//! These types are deliberately independent from the scene graph: the scene
//! field that stores a [`TerrainComponent`] is added separately. The asset
//! document itself lives in `raf_assets::terrain::manifest`.

use serde::{Deserialize, Serialize};

/// File extension used by terrain asset documents.
pub const TERRAIN_MANIFEST_EXTENSION: &str = "rterrain";
/// Longest accepted project-relative asset reference.
pub const TERRAIN_MAX_ASSET_PATH_BYTES: usize = 512;
/// Practical half-range for authored region bounds in an Endless world, in
/// meters. Runtime streaming is not bounded by this; it only keeps authored
/// region coordinates representable in `f32` with sensible precision.
pub const TERRAIN_ENDLESS_MAX_COORD_M: f32 = 1_000_000.0;
/// Practical absolute chunk coordinate accepted by streamed Endless pages.
pub const TERRAIN_ENDLESS_MAX_CHUNK_COORD: i32 = 1_048_576;

/// Horizontal extent model of a terrain world.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerrainWorldExtent {
    /// Finite square grid authored inside `size_m`.
    #[default]
    Bounded,
    /// Infinite procedural terrain streamed across signed chunk coordinates.
    /// `size_m` stays as the nominal/home extent for authored regions.
    Endless,
}

impl TerrainWorldExtent {
    pub fn is_endless(self) -> bool {
        matches!(self, Self::Endless)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bounded => "bounded",
            Self::Endless => "endless",
        }
    }

    /// Accept the canonical names plus common user aliases.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "bounded" | "finite" | "fixed" => Some(Self::Bounded),
            "endless" | "infinite" | "infinito" | "sin_limite" | "sin limite" => {
                Some(Self::Endless)
            }
            _ => None,
        }
    }
}
/// Smallest supported chunk edge, in meters.
pub const TERRAIN_MIN_CHUNK_SIZE_M: f32 = 8.0;
/// Largest supported chunk edge, in meters.
pub const TERRAIN_MAX_CHUNK_SIZE_M: f32 = 256.0;
/// Smallest supported terrain edge, in meters.
pub const TERRAIN_MIN_SIZE_M: f32 = 16.0;
/// Largest supported terrain edge, in meters.
pub const TERRAIN_MAX_SIZE_M: f32 = 65_536.0;
/// Largest accepted chunk count per terrain axis.
pub const TERRAIN_MAX_CHUNKS_PER_SIDE: u32 = 1024;
/// Smallest supported height sample spacing, in meters.
pub const TERRAIN_MIN_HEIGHT_RESOLUTION_M: f32 = 0.25;
/// Largest supported height sample spacing, in meters.
pub const TERRAIN_MAX_HEIGHT_RESOLUTION_M: f32 = 16.0;
/// Largest accepted samples per chunk edge (cells plus one).
pub const TERRAIN_MAX_SAMPLES_PER_CHUNK: usize = 513;
/// Largest supported half-amplitude for generated heights, in meters.
pub const TERRAIN_MAX_HEIGHT_SCALE_M: f32 = 4096.0;
/// Largest absolute base height, in meters.
pub const TERRAIN_MAX_ABS_BASE_HEIGHT_M: f32 = 32_768.0;
/// Highest LOD level supported by pages and the streamer.
pub const TERRAIN_MAX_LOD: u8 = 4;
/// Maximum number of terrain layers stored in one weight page.
pub const TERRAIN_MAX_LAYERS: usize = 8;
/// Maximum number of automatic material rules per asset.
pub const TERRAIN_MAX_AUTO_RULES: usize = 64;
/// Maximum view distance accepted by a terrain instance.
pub const TERRAIN_MAX_VIEW_DISTANCE_M: f32 = 8192.0;
/// Minimum view distance accepted by a terrain instance.
pub const TERRAIN_MIN_VIEW_DISTANCE_M: f32 = 16.0;
/// Maximum absolute LOD bias accepted by a terrain instance.
pub const TERRAIN_MAX_LOD_BIAS: f32 = 4.0;
/// Maximum height exaggeration accepted by a terrain instance.
pub const TERRAIN_MAX_HEIGHT_EXAGGERATION: f32 = 8.0;
/// Minimum height exaggeration accepted by a terrain instance.
pub const TERRAIN_MIN_HEIGHT_EXAGGERATION: f32 = 0.05;

/// A project-relative reference to a `.rterrain` document.
///
/// References are relative to the project's `assets` directory and never
/// include the `assets/` prefix. Traversal and platform-specific path forms
/// are rejected during validation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TerrainAssetRef {
    pub path: String,
}

impl TerrainAssetRef {
    pub fn new(path: impl Into<String>) -> Self {
        Self { path: path.into() }
    }

    pub fn as_str(&self) -> &str {
        &self.path
    }

    pub fn validate(&self) -> Result<(), String> {
        validate_asset_path(&self.path, &[TERRAIN_MANIFEST_EXTENSION], "Terrain asset")
    }
}

/// Serializable terrain instance data. This is the payload intended for a
/// future `SceneNode` field; it does not reference scene or render types.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainComponent {
    /// Terrain asset document.
    pub asset: TerrainAssetRef,
    /// Per-instance seed. Zero keeps the asset seed unchanged; any other value
    /// is mixed into the asset seed deterministically.
    pub seed: u64,
    /// Positive values favor detail, negative values favor coarser pages.
    /// The streamer interprets this as an LOD distance multiplier.
    pub lod_bias: f32,
    /// Streamer view distance in meters.
    pub view_distance_m: f32,
    /// Whether runtime collision should query this terrain.
    pub collision: bool,
    /// Vertical multiplier applied around the terrain base height.
    pub height_exaggeration: f32,
}

impl Default for TerrainComponent {
    fn default() -> Self {
        Self {
            asset: TerrainAssetRef::default(),
            seed: 0,
            lod_bias: 0.0,
            view_distance_m: 1024.0,
            collision: true,
            height_exaggeration: 1.0,
        }
    }
}

/// Scene-side marker for a logical terrain region.
///
/// The authoritative record (bounds, seed, layers, pages) lives in the root's
/// `.rterrain` asset. The scene node only carries stable identity so hierarchy
/// selection, deletion guards and Agent queries agree with the asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerrainRegionComponent {
    /// UUID of the Terrain Root scene node that owns the asset.
    pub root: uuid::Uuid,
    /// UUID of the region record inside that asset.
    pub region: uuid::Uuid,
}

impl TerrainRegionComponent {
    pub fn new(root: uuid::Uuid, region: uuid::Uuid) -> Self {
        Self { root, region }
    }
}

impl TerrainComponent {
    pub fn new(asset: TerrainAssetRef) -> Self {
        Self {
            asset,
            ..Self::default()
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        self.asset.validate()?;
        if !self.lod_bias.is_finite() || self.lod_bias.abs() > TERRAIN_MAX_LOD_BIAS {
            return Err(format!(
                "Terrain lod_bias must be finite and within ±{TERRAIN_MAX_LOD_BIAS}."
            ));
        }
        if !self.view_distance_m.is_finite()
            || !(TERRAIN_MIN_VIEW_DISTANCE_M..=TERRAIN_MAX_VIEW_DISTANCE_M)
                .contains(&self.view_distance_m)
        {
            return Err(format!(
                "Terrain view_distance_m must be within {TERRAIN_MIN_VIEW_DISTANCE_M}..={TERRAIN_MAX_VIEW_DISTANCE_M} m."
            ));
        }
        if !self.height_exaggeration.is_finite()
            || !(TERRAIN_MIN_HEIGHT_EXAGGERATION..=TERRAIN_MAX_HEIGHT_EXAGGERATION)
                .contains(&self.height_exaggeration)
        {
            return Err(format!(
                "Terrain height_exaggeration must be within {TERRAIN_MIN_HEIGHT_EXAGGERATION}..={TERRAIN_MAX_HEIGHT_EXAGGERATION}."
            ));
        }
        Ok(())
    }

    /// Resolve the effective generation seed for this instance.
    ///
    /// A zero instance seed inherits the asset seed. A non-zero instance seed
    /// is mixed with the asset seed so each placement can vary without losing
    /// the asset author's intent.
    pub fn effective_seed(&self, asset_seed: u64) -> u64 {
        if self.seed == 0 {
            asset_seed
        } else {
            mix_seed(asset_seed, self.seed)
        }
    }

    /// Apply the instance exaggeration around a terrain base height.
    pub fn exaggerate_height_m(&self, height_m: f32, base_height_m: f32) -> f32 {
        base_height_m + (height_m - base_height_m) * self.height_exaggeration
    }
}

/// Deterministic 64-bit seed mixing shared by generators and instances.
pub fn mix_seed(a: u64, b: u64) -> u64 {
    let mut value = a ^ b.rotate_left(32) ^ 0x9E37_79B9_7F4A_7C15;
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

/// Noise family used to build the base height field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerrainNoiseKind {
    Fbm,
    RidgedFbm,
}

impl Default for TerrainNoiseKind {
    fn default() -> Self {
        Self::Fbm
    }
}

/// Domain-warp controls. Offsets are sampled before the main fbm pass.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainWarpParams {
    /// Maximum warp offset in meters.
    pub amplitude_m: f32,
    /// Warp noise frequency in cycles per meter.
    pub frequency: f32,
}

impl Default for TerrainWarpParams {
    fn default() -> Self {
        Self {
            amplitude_m: 16.0,
            frequency: 0.01,
        }
    }
}

/// Optional terrace shaping applied after fbm/ridged fbm.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainTerraceParams {
    /// Vertical step, in meters.
    pub step_m: f32,
    /// Blend from smooth terrain (0) to fully stepped terrain (1).
    pub strength: f32,
}

impl Default for TerrainTerraceParams {
    fn default() -> Self {
        Self {
            step_m: 4.0,
            strength: 0.6,
        }
    }
}

/// Bounded procedural parameters shared by the asset manifest and generator.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainGeneratorParams {
    pub kind: TerrainNoiseKind,
    /// Base noise frequency in cycles per meter.
    pub frequency: f32,
    pub octaves: u8,
    pub lacunarity: f32,
    pub gain: f32,
    pub warp: Option<TerrainWarpParams>,
    pub terrace: Option<TerrainTerraceParams>,
}

impl Default for TerrainGeneratorParams {
    fn default() -> Self {
        Self {
            kind: TerrainNoiseKind::Fbm,
            frequency: 0.02,
            octaves: 4,
            lacunarity: 2.0,
            gain: 0.5,
            warp: None,
            terrace: None,
        }
    }
}

impl TerrainGeneratorParams {
    pub fn validate(&self) -> Result<(), String> {
        if !self.frequency.is_finite() || !(0.0001..=1.0).contains(&self.frequency) {
            return Err(
                "generator.frequency must be finite and within 0.0001..=1.0 cycles/m.".to_string(),
            );
        }
        if !(1..=12).contains(&self.octaves) {
            return Err("generator.octaves must be within 1..=12.".to_string());
        }
        if !self.lacunarity.is_finite() || !(1.0..=4.0).contains(&self.lacunarity) {
            return Err("generator.lacunarity must be finite and within 1.0..=4.0.".to_string());
        }
        if !self.gain.is_finite() || !(0.0..=1.0).contains(&self.gain) {
            return Err("generator.gain must be finite and within 0.0..=1.0.".to_string());
        }
        if let Some(warp) = self.warp {
            if !warp.amplitude_m.is_finite() || !(0.0..=1024.0).contains(&warp.amplitude_m) {
                return Err(
                    "generator.warp.amplitude_m must be finite and within 0.0..=1024.".to_string(),
                );
            }
            if !warp.frequency.is_finite() || !(0.0001..=2.0).contains(&warp.frequency) {
                return Err(
                    "generator.warp.frequency must be finite and within 0.0001..=2.0 cycles/m."
                        .to_string(),
                );
            }
        }
        if let Some(terrace) = self.terrace {
            if !terrace.step_m.is_finite() || !(0.01..=2048.0).contains(&terrace.step_m) {
                return Err(
                    "generator.terrace.step_m must be finite and within 0.01..=2048.".to_string(),
                );
            }
            if !terrace.strength.is_finite() || !(0.0..=1.0).contains(&terrace.strength) {
                return Err(
                    "generator.terrace.strength must be finite and within 0.0..=1.0.".to_string(),
                );
            }
        }
        Ok(())
    }
}

/// Validate a project-relative asset reference and its extension.
///
/// The path must not be empty, must not contain control characters,
/// backslashes, drive prefixes, absolute roots, traversal components, or an
/// explicit `assets/` prefix, and must end with one of `allowed_extensions`.
pub fn validate_asset_path(
    reference: &str,
    allowed_extensions: &[&str],
    label: &str,
) -> Result<(), String> {
    if reference.is_empty() {
        return Err(format!("{label} reference must not be empty."));
    }
    if reference.len() > TERRAIN_MAX_ASSET_PATH_BYTES {
        return Err(format!(
            "{label} reference exceeds {TERRAIN_MAX_ASSET_PATH_BYTES} bytes."
        ));
    }
    if reference.chars().any(char::is_control) {
        return Err(format!("{label} reference contains control characters."));
    }
    if reference.starts_with('/')
        || reference.starts_with('~')
        || reference.contains('\\')
        || reference.contains(':')
    {
        return Err(format!(
            "{label} reference '{reference}' must be project-relative without roots or drive prefixes."
        ));
    }
    if reference
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(format!(
            "{label} reference '{reference}' contains empty or traversal components."
        ));
    }
    if reference
        .get(..7)
        .map(|prefix| prefix.eq_ignore_ascii_case("assets/"))
        .unwrap_or(false)
    {
        return Err(format!(
            "{label} reference '{reference}' must be relative to the assets folder, without an 'assets/' prefix."
        ));
    }
    if !allowed_extensions.is_empty() {
        let lower = reference.to_ascii_lowercase();
        let extension = lower.rsplit_once('.').map(|(_, extension)| extension);
        let accepted = extension
            .map(|extension| {
                allowed_extensions
                    .iter()
                    .any(|allowed| allowed.eq_ignore_ascii_case(extension))
            })
            .unwrap_or(false);
        if !accepted {
            return Err(format!(
                "{label} reference '{reference}' must use one of: {}.",
                allowed_extensions
                    .iter()
                    .map(|extension| format!(".{extension}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    Ok(())
}
