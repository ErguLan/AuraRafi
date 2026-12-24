//! Deterministic CPU baked lighting for the static scene path.
//!
//! The bake produces three artefacts below the project `assets` root:
//!
//! - one or more shelf-packed radiance lightmap pages encoded as RGBM8 PNGs;
//! - matching sky-visibility pages encoded as R8 or RGBA8 PNGs;
//! - a `.rafprobe` binary grid with SH L1 static-light radiance and sky
//!   visibility.
//!
//! A versioned `.raflight.ron` document ties them to the scene, the UV rect of
//! every baked node and the deterministic input hash. The modules here are
//! deliberately CPU-only and backend-neutral: this crate never imports a
//! renderer, GPU type or editor surface. Runtime/GPU consumers are a separate
//! integration step.
//!
//! ## Scope
//!
//! Static local lights and emissives can contribute one diffuse bounce to
//! lightmaps and SH probes. The sun and ambient colour are not baked; the sky
//! pass records geometric visibility only so time-of-day changes do not
//! require a rebake.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub mod atlas;
pub mod bake;
pub mod bakeset;
pub mod bvh;
mod indirect;
mod reflection;
pub mod encode;
pub mod primitive_mesh;
pub mod probe;
pub mod sampling;
pub mod scene_soup;

pub use bake::{bake_scene, BakeConfig, BakeReport};
pub use bakeset::{
    load_bakeset, save_bakeset, BakeSetDocument, BakedChartEntry, BakedNodeEntry, ChartProjection,
    ProbeFileReference, RadiancePage, VisibilityPage, BAKE_SET_VERSION, MAX_BAKE_CHARTS,
};
pub use encode::{decode_rgbm8, encode_rgbm8};
pub use probe::{
    bake_probes, load_probe_grid, save_probe_grid, ProbeGrid, ProbeRecord, ProbeSample,
    PROBE_FILE_VERSION, PROBE_RECORD_BYTES,
};

/// Texel padding around every chart. Seam dilation is limited to this value so
/// a chart can never bleed into a neighbouring chart's content.
pub const TEXEL_PADDING: u32 = 4;

/// Maximum atlas page dimension accepted by the validator and by the writer.
pub const MAX_PAGE_SIZE: u32 = 4096;

/// Smallest page dimension accepted by the validator.
pub const MIN_PAGE_SIZE: u32 = 64;

/// Maximum number of atlas pages in one bake.
pub const MAX_ATLAS_PAGES: u32 = 16;

/// Maximum number of bakeable scene nodes in one bakeset.
pub const MAX_BAKE_NODES: u32 = 4096;

/// Maximum number of baked local lights considered by one bake.
pub const MAX_BAKED_LIGHTS: u32 = 256;

/// Number of atlas pages the writer may allocate for one bake.
pub const MAX_DOCUMENT_PROBES: u64 = 4_000_000;

/// Rectangular scene region covered by a bake, in world metres.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BakeRegion {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl BakeRegion {
    pub fn new(min: [f32; 3], max: [f32; 3]) -> Self {
        Self { min, max }
    }

    pub fn from_bounds(min: [f32; 3], max: [f32; 3]) -> Self {
        Self { min, max }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.min.iter().chain(self.max.iter()).all(|value| value.is_finite()) {
            return Err("Bake region must contain finite bounds.".to_string());
        }
        for axis in 0..3 {
            if self.min[axis] > self.max[axis] {
                return Err("Bake region requires min <= max on every axis.".to_string());
            }
        }
        Ok(())
    }

    pub fn size(&self) -> [f32; 3] {
        [
            (self.max[0] - self.min[0]).max(0.0),
            (self.max[1] - self.min[1]).max(0.0),
            (self.max[2] - self.min[2]).max(0.0),
        ]
    }

    pub fn intersects(&self, min: [f32; 3], max: [f32; 3]) -> bool {
        for axis in 0..3 {
            if max[axis] < self.min[axis] || min[axis] > self.max[axis] {
                return false;
            }
        }
        true
    }
}

/// How sky visibility is stored in the lightmap page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VisibilityEncoding {
    /// One unsigned byte per texel.
    R8,
    /// Four channels per texel; [`VisibilitySettings::channel`] selects the
    /// meaningful channel.
    #[default]
    Rgba8,
}

/// Channel used by [`VisibilityEncoding::Rgba8`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VisibilityChannel {
    #[default]
    R,
    G,
    B,
    A,
}

impl VisibilityChannel {
    pub(crate) fn index(self) -> usize {
        match self {
            Self::R => 0,
            Self::G => 1,
            Self::B => 2,
            Self::A => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VisibilitySettings {
    pub encoding: VisibilityEncoding,
    pub channel: VisibilityChannel,
}

impl Default for VisibilitySettings {
    fn default() -> Self {
        Self {
            encoding: VisibilityEncoding::Rgba8,
            channel: VisibilityChannel::R,
        }
    }
}

impl VisibilitySettings {
    pub fn validate(&self) -> Result<(), String> {
        if self.encoding == VisibilityEncoding::R8 && self.channel != VisibilityChannel::R {
            return Err("R8 visibility pages only support the red channel.".to_string());
        }
        Ok(())
    }
}

/// Authoring settings that affect the bake output and therefore its input hash.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BakeSettings {
    /// Target lightmap density. Clamped later when a chart cannot fit a page.
    pub texels_per_meter: f32,
    /// Hemisphere rays per probe. `0` skips probe sky visibility and stores
    /// fully visible probes.
    pub rays: u32,
    /// Sky-visibility rays per lightmap texel. `0` stores full visibility.
    pub sky_rays: u32,
    /// One diffuse bounce, with at most one shadow ray per sample.
    pub bounce_rays: u32,
    /// RGBM multiplier range. The reference range for this integration is 2.0.
    pub rgbm_range: f32,
    /// Square atlas page dimension.
    pub atlas_page_size: u32,
    /// Seam dilation passes. Must not exceed [`TEXEL_PADDING`].
    pub seam_dilation: u32,
    pub visibility: VisibilitySettings,
    /// World-space probe spacing in metres.
    pub probe_spacing: f32,
}

impl Default for BakeSettings {
    fn default() -> Self {
        Self {
            texels_per_meter: 4.0,
            rays: 64,
            sky_rays: 32,
            bounce_rays: 0,
            rgbm_range: 2.0,
            atlas_page_size: 1024,
            seam_dilation: TEXEL_PADDING,
            visibility: VisibilitySettings::default(),
            probe_spacing: 1.0,
        }
    }
}

impl BakeSettings {
    pub fn validate(&self) -> Result<(), String> {
        if !self.texels_per_meter.is_finite()
            || !(0.05..=64.0).contains(&self.texels_per_meter)
        {
            return Err("texels_per_meter must be finite and within 0.05..64.".to_string());
        }
        if self.rays > 4096 {
            return Err("rays must be within 0..=4096.".to_string());
        }
        if self.bounce_rays > 128 {
            return Err("bounce_rays must be within 0..=128.".into());
        }
        if self.sky_rays > 4096 {
            return Err("sky_rays must be within 0..=4096.".to_string());
        }
        if !self.rgbm_range.is_finite() || !(0.1..=16.0).contains(&self.rgbm_range) {
            return Err("rgbm_range must be finite and within 0.1..16.".to_string());
        }
        if self.atlas_page_size < MIN_PAGE_SIZE
            || self.atlas_page_size > MAX_PAGE_SIZE
            || !self.atlas_page_size.is_power_of_two()
        {
            return Err(format!(
                "atlas_page_size must be a power of two within {MIN_PAGE_SIZE}..={MAX_PAGE_SIZE}."
            ));
        }
        if self.seam_dilation > TEXEL_PADDING {
            return Err(format!(
                "seam_dilation must not exceed the {TEXEL_PADDING}-texel chart padding."
            ));
        }
        if !self.probe_spacing.is_finite() || !(0.05..=1000.0).contains(&self.probe_spacing) {
            return Err("probe_spacing must be finite and within 0.05..1000.".to_string());
        }
        self.visibility.validate()
    }
}

/// Hard limits applied before any large allocation or ray loop starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BakeBudgets {
    pub max_texels: u64,
    pub max_rays: u64,
    pub max_triangles: u64,
    pub max_nodes: u32,
    pub max_pages: u32,
    pub max_probes: u64,
    pub max_probe_rays: u64,
    pub max_memory_bytes: u64,
    pub max_lights: u32,
}

impl Default for BakeBudgets {
    fn default() -> Self {
        Self {
            max_texels: 16 * 1024 * 1024,
            max_rays: 64_000_000,
            max_triangles: 1_000_000,
            max_nodes: MAX_BAKE_NODES,
            max_pages: MAX_ATLAS_PAGES,
            max_probes: 262_144,
            max_probe_rays: 32_000_000,
            max_memory_bytes: 512 * 1024 * 1024,
            max_lights: MAX_BAKED_LIGHTS,
        }
    }
}

impl BakeBudgets {
    pub fn validate(&self) -> Result<(), String> {
        if self.max_texels == 0
            || self.max_rays == 0
            || self.max_triangles == 0
            || self.max_nodes == 0
            || self.max_pages == 0
            || self.max_probes == 0
            || self.max_probe_rays == 0
            || self.max_memory_bytes == 0
            || self.max_lights == 0
        {
            return Err("Every bake budget must be greater than zero.".to_string());
        }
        Ok(())
    }
}

/// Bake phase reported to the optional progress sink.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BakePhase {
    Collecting,
    BuildingBvh,
    Packing,
    Rasterizing,
    Encoding,
    Probing,
    Writing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BakeProgress {
    pub phase: BakePhase,
    pub completed: u64,
    pub total: u64,
}

/// A worker-local accelerator. Implementations must preserve input order.
pub type VisibilityQuery = dyn FnMut(&[[f32; 8]]) -> Result<Vec<u8>, BakeError>;
pub type VisibilityFactory = fn(&scene_soup::SceneSoup) -> Result<Box<VisibilityQuery>, BakeError>;

pub type ProgressSink = dyn Fn(BakeProgress) + Send + Sync;

/// Cancellation flag and optional progress callback shared by every bake stage.
#[derive(Clone, Default)]
pub struct BakeControl {
    cancel: Arc<AtomicBool>,
    progress: Option<Arc<ProgressSink>>,
    visibility: Option<VisibilityFactory>,
}

impl fmt::Debug for BakeControl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BakeControl")
            .field("cancelled", &self.is_cancelled())
            .finish_non_exhaustive()
    }
}

impl BakeControl {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_cancel_flag(flag: Arc<AtomicBool>) -> Self {
        Self {
            cancel: flag,
            progress: None,
            visibility: None,
        }
    }

    pub fn with_visibility(mut self, factory: VisibilityFactory) -> Self {
        self.visibility = Some(factory);
        self
    }

    pub fn with_progress<F>(mut self, sink: F) -> Self
    where
        F: Fn(BakeProgress) + Send + Sync + 'static,
    {
        self.progress = Some(Arc::new(sink));
        self
    }

    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn check(&self) -> Result<(), BakeError> {
        if self.is_cancelled() {
            Err(BakeError::cancelled())
        } else {
            Ok(())
        }
    }

    pub fn report(&self, phase: BakePhase, completed: u64, total: u64) {
        if let Some(sink) = &self.progress {
            sink(BakeProgress {
                phase,
                completed,
                total,
            });
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BakeErrorKind {
    InvalidInput,
    BudgetExceeded,
    Cancelled,
    Io,
    Encode,
}

/// A bake failure with one or more actionable diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BakeError {
    pub kind: BakeErrorKind,
    pub diagnostics: Vec<String>,
}

impl BakeError {
    pub fn new(kind: BakeErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            diagnostics: vec![message.into()],
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(BakeErrorKind::InvalidInput, message)
    }

    pub fn budget(message: impl Into<String>) -> Self {
        Self::new(BakeErrorKind::BudgetExceeded, message)
    }

    pub fn cancelled() -> Self {
        Self::new(BakeErrorKind::Cancelled, "Bake was cancelled.")
    }

    pub fn io(message: impl Into<String>) -> Self {
        Self::new(BakeErrorKind::Io, message)
    }

    pub fn encode(message: impl Into<String>) -> Self {
        Self::new(BakeErrorKind::Encode, message)
    }

    pub fn with_diagnostic(mut self, message: impl Into<String>) -> Self {
        self.diagnostics.push(message.into());
        self
    }

    pub fn into_message(self) -> String {
        self.diagnostics.join(" ")
    }
}

impl fmt::Display for BakeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self.kind {
            BakeErrorKind::InvalidInput => "invalid bake input",
            BakeErrorKind::BudgetExceeded => "bake budget exceeded",
            BakeErrorKind::Cancelled => "bake cancelled",
            BakeErrorKind::Io => "bake I/O error",
            BakeErrorKind::Encode => "bake encode error",
        };
        write!(formatter, "{label}: {}", self.diagnostics.join(" "))
    }
}

impl std::error::Error for BakeError {}

impl From<String> for BakeError {
    fn from(value: String) -> Self {
        BakeError::invalid(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_are_valid() {
        BakeSettings::default().validate().unwrap();
        BakeBudgets::default().validate().unwrap();
    }

    #[test]
    fn settings_reject_degenerate_pages_and_rays() {
        let mut settings = BakeSettings::default();
        settings.atlas_page_size = 100;
        assert!(settings.validate().is_err());
        settings.atlas_page_size = 512;
        settings.sky_rays = 9999;
        assert!(settings.validate().is_err());
        settings.sky_rays = 8;
        settings.seam_dilation = TEXEL_PADDING + 1;
        assert!(settings.validate().is_err());
    }

    #[test]
    fn cancellation_is_observed() {
        let control = BakeControl::new();
        control.cancel();
        assert_eq!(
            control.check().expect_err("cancelled bake").kind,
            BakeErrorKind::Cancelled
        );
    }
}
