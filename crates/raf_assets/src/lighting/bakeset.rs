//! Versioned `.raflight.ron` bakeset document.
//!
//! The document is the portable contract between the CPU bake and any future
//! runtime/GPU consumer. Every path is project-relative below the assets root,
//! every page is validated against the recorded settings, and node UV rects may
//! not overlap inside a page.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    BakeError, BakeRegion, BakeSettings, VisibilityChannel, VisibilityEncoding, MAX_PAGE_SIZE,
    MIN_PAGE_SIZE,
};
use crate::asset_paths;

pub const BAKE_SET_VERSION: u32 = 1;
const MAX_BAKE_SET_BYTES: u64 = 8 * 1024 * 1024;
const HASH_HEX_BYTES: usize = 32;

/// Hard bound for the optional per-node chart table.
pub const MAX_BAKE_CHARTS: u32 = 16_384;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RadianceEncoding {
    Rgbm8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RadiancePage {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub encoding: RadianceEncoding,
    pub range: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisibilityPage {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub encoding: VisibilityEncoding,
    pub channel: VisibilityChannel,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BakedNodeEntry {
    pub uuid: Uuid,
    pub mesh_hash: String,
    pub material_hash: String,
    /// Index into both `radiance_pages` and `visibility_pages`.
    pub page: u32,
    /// Normalized `[u0, v0, u1, v1]` block rect inside the page. The block
    /// includes the chart gutter, so it must not be used as a UV mapping on
    /// its own; `charts` carries the exact content rect. V grows downward,
    /// matching the PNG row order.
    pub uv_rect: [f32; 4],
}

/// How a chart maps node triangles into the atlas page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartProjection {
    /// The node UV0 layout normalized into the chart rect. A node with exactly
    /// one `Uv` chart can be sampled with its primary texture coordinates.
    Uv,
    /// A per-triangle dominant-axis planar projection. Sampling one of these
    /// charts requires a per-vertex chart index that this document does not
    /// carry; runtime consumers must fall back instead of guessing.
    Triangle,
}

/// One atlas chart written by the bake.
///
/// Older documents may omit the chart table entirely. Consumers must treat a
/// node without a `Uv` chart as lightmap-less instead of assuming the node
/// block rect is a valid UV mapping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BakedChartEntry {
    /// Node that owns the chart.
    pub uuid: Uuid,
    /// Atlas page index, matching the owning node entry.
    pub page: u32,
    /// Normalized content rect `[u0, v0, u1, v1]` inside the page. This
    /// excludes the seam-dilation gutter.
    pub uv_rect: [f32; 4],
    /// Node UV range covered by the chart. `Uv` charts map
    /// `(uv - uv_origin) / uv_size` into `uv_rect`; triangle charts use
    /// `[0, 0]` and `[1, 1]`.
    pub uv_origin: [f32; 2],
    pub uv_size: [f32; 2],
    /// First triangle inside the owning node's submitted triangle list.
    pub triangle_start: u32,
    /// Number of triangles covered by this chart.
    pub triangle_count: u32,
    pub projection: ChartProjection,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeFileReference {
    /// Optional capture point followed by three filtered six-face images.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reflection: Vec<[f32; 4]>,
    pub path: String,
    pub spacing: f32,
    pub dims: [u32; 3],
    pub origin: [f32; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BakeSetDocument {
    pub version: u32,
    pub scene: String,
    pub region: BakeRegion,
    pub input_hash: String,
    pub settings: BakeSettings,
    pub radiance_pages: Vec<RadiancePage>,
    pub visibility_pages: Vec<VisibilityPage>,
    pub nodes: Vec<BakedNodeEntry>,
    /// Optional chart table. Documents written before the table existed load
    /// with an empty list; their node block rects are not sampleable UVs.
    #[serde(default)]
    pub charts: Vec<BakedChartEntry>,
    pub probes: ProbeFileReference,
}

impl BakeSetDocument {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != BAKE_SET_VERSION {
            return Err(format!(
                "Unsupported bakeset version {}; this build writes version {BAKE_SET_VERSION}.",
                self.version
            ));
        }
        if self.scene.is_empty()
            || self.scene.len() > 256
            || !self.scene.bytes().all(|byte| byte.is_ascii_graphic() || byte == b' ')
        {
            return Err("Bakeset scene name must be 1..=256 printable ASCII bytes.".to_string());
        }
        self.region.validate()?;
        let cube = &self.probes.reflection;
        if !cube.is_empty() && (cube.len() != 1 + super::reflection::TEXELS
            || cube.iter().flatten().any(|c| !c.is_finite())
            || cube[1..].iter().any(|p| !(0.0..=1.0).contains(&p[3])
                || p[..3].iter().any(|c| !(0.0..=64.0).contains(c)))) {
            return Err("Invalid reflection probe image.".into());
        }
        validate_hash(&self.input_hash, "input_hash")?;
        self.settings.validate()?;

        if self.radiance_pages.is_empty() || self.visibility_pages.is_empty() {
            return Err("Bakeset requires at least one radiance and visibility page.".to_string());
        }
        if self.radiance_pages.len() > super::MAX_ATLAS_PAGES as usize {
            return Err(format!(
                "Bakeset declares {} pages; the limit is {}.",
                self.radiance_pages.len(),
                super::MAX_ATLAS_PAGES
            ));
        }
        if self.radiance_pages.len() != self.visibility_pages.len() {
            return Err("Radiance and visibility page counts must match.".to_string());
        }
        if self.nodes.len() > super::MAX_BAKE_NODES as usize {
            return Err(format!(
                "Bakeset declares {} nodes; the limit is {}.",
                self.nodes.len(),
                super::MAX_BAKE_NODES
            ));
        }
        let mut paths = HashSet::new();
        for (index, page) in self.radiance_pages.iter().enumerate() {
            validate_page_path(&page.path, "radiance page", &mut paths)?;
            validate_page_size(page.width, page.height)?;
            if page.encoding != RadianceEncoding::Rgbm8 {
                return Err(format!(
                    "Radiance page {index} must use RGBM8 encoding."
                ));
            }
            if !page.range.is_finite() || page.range <= 0.0 {
                return Err(format!("Radiance page {index} has an invalid RGBM range."));
            }
            if (page.range - self.settings.rgbm_range).abs() > 1.0e-6 {
                return Err(format!(
                    "Radiance page {index} range does not match bake settings."
                ));
            }
            if page.width != self.settings.atlas_page_size
                || page.height != self.settings.atlas_page_size
            {
                return Err(format!(
                    "Radiance page {index} dimensions do not match atlas_page_size."
                ));
            }
        }
        for (index, page) in self.visibility_pages.iter().enumerate() {
            validate_page_path(&page.path, "visibility page", &mut paths)?;
            validate_page_size(page.width, page.height)?;
            if page.encoding != self.settings.visibility.encoding
                || page.channel != self.settings.visibility.channel
            {
                return Err(format!(
                    "Visibility page {index} encoding/channel does not match bake settings."
                ));
            }
            if page.width != self.settings.atlas_page_size
                || page.height != self.settings.atlas_page_size
            {
                return Err(format!(
                    "Visibility page {index} dimensions do not match atlas_page_size."
                ));
            }
        }

        let mut uuids = HashSet::new();
        let mut per_page: BTreeMap<u32, Vec<[f32; 4]>> = BTreeMap::new();
        for (index, node) in self.nodes.iter().enumerate() {
            if !uuids.insert(node.uuid) {
                return Err(format!("Node entry {index} repeats UUID {}.", node.uuid));
            }
            validate_hash(&node.mesh_hash, "mesh_hash")?;
            validate_hash(&node.material_hash, "material_hash")?;
            if node.page as usize >= self.radiance_pages.len() {
                return Err(format!("Node entry {index} references a missing page."));
            }
            let rect = node.uv_rect;
            if !rect.iter().all(|value| value.is_finite())
                || rect[0] < 0.0
                || rect[1] < 0.0
                || rect[2] > 1.0
                || rect[3] > 1.0
                || rect[0] >= rect[2]
                || rect[1] >= rect[3]
            {
                return Err(format!(
                    "Node entry {index} UV rect must be a finite, ordered rect inside 0..1."
                ));
            }
            let page = &self.radiance_pages[node.page as usize];
            if (rect[2] - rect[0]) * (page.width as f32) < 1.0
                || (rect[3] - rect[1]) * (page.height as f32) < 1.0
            {
                return Err(format!("Node entry {index} UV rect is smaller than one texel."));
            }
            per_page.entry(node.page).or_default().push(rect);
        }
        for (page, rects) in per_page {
            validate_page_rects(page, &rects)?;
        }

        if self.charts.len() > MAX_BAKE_CHARTS as usize {
            return Err(format!(
                "Bakeset declares {} charts; the limit is {MAX_BAKE_CHARTS}.",
                self.charts.len()
            ));
        }
        let nodes_by_uuid: HashMap<Uuid, &BakedNodeEntry> = self
            .nodes
            .iter()
            .map(|node| (node.uuid, node))
            .collect();
        let mut chart_keys = HashSet::new();
        let mut chart_rects: BTreeMap<u32, Vec<[f32; 4]>> = BTreeMap::new();
        for (index, chart) in self.charts.iter().enumerate() {
            let node = nodes_by_uuid.get(&chart.uuid).ok_or_else(|| {
                format!("Chart entry {index} references a node that is not in the bakeset.")
            })?;
            if chart.page != node.page {
                return Err(format!(
                    "Chart entry {index} page does not match its node entry."
                ));
            }
            let rect = chart.uv_rect;
            if !rect.iter().all(|value| value.is_finite())
                || rect[0] < 0.0
                || rect[1] < 0.0
                || rect[2] > 1.0
                || rect[3] > 1.0
                || rect[0] >= rect[2]
                || rect[1] >= rect[3]
            {
                return Err(format!(
                    "Chart entry {index} UV rect must be a finite, ordered rect inside 0..1."
                ));
            }
            if !chart.uv_origin.iter().all(|value| value.is_finite())
                || !chart
                    .uv_size
                    .iter()
                    .all(|value| value.is_finite() && *value > 0.0)
            {
                return Err(format!(
                    "Chart entry {index} UV mapping must be finite with a positive size."
                ));
            }
            let block = node.uv_rect;
            let tolerance = 1.0e-5;
            if rect[0] < block[0] - tolerance
                || rect[1] < block[1] - tolerance
                || rect[2] > block[2] + tolerance
                || rect[3] > block[3] + tolerance
            {
                return Err(format!(
                    "Chart entry {index} rect lies outside its node block rect."
                ));
            }
            if chart.triangle_count == 0
                || chart
                    .triangle_start
                    .checked_add(chart.triangle_count)
                    .is_none()
            {
                return Err(format!(
                    "Chart entry {index} triangle range is empty or overflows."
                ));
            }
            if !chart_keys.insert((chart.uuid, chart.triangle_start)) {
                return Err(format!(
                    "Chart entry {index} repeats a triangle start for its node."
                ));
            }
            chart_rects.entry(chart.page).or_default().push(rect);
        }
        for (page, rects) in chart_rects {
            validate_page_rects(page, &rects)?;
        }

        validate_file_reference(&self.probes.path, ".rafprobe", "probe file")?;
        if !self.probes.spacing.is_finite() || self.probes.spacing <= 0.0 {
            return Err("Probe spacing must be finite and greater than zero.".to_string());
        }
        if self.probes.dims.iter().any(|dim| *dim == 0) {
            return Err("Probe dimensions must all be greater than zero.".to_string());
        }
        let probe_count = self
            .probes
            .dims
            .iter()
            .try_fold(1u64, |value, dim| value.checked_mul(u64::from(*dim)))
            .ok_or_else(|| "Probe grid dimensions overflow.".to_string())?;
        if probe_count > super::MAX_DOCUMENT_PROBES {
            return Err(format!(
                "Probe grid contains {probe_count} records; the document limit is {}.",
                super::MAX_DOCUMENT_PROBES
            ));
        }
        if !self.probes.origin.iter().all(|value| value.is_finite()) {
            return Err("Probe origin must be finite.".to_string());
        }
        if (self.probes.spacing - self.settings.probe_spacing).abs() > 1.0e-6 {
            return Err("Probe spacing does not match bake settings.".to_string());
        }
        Ok(())
    }

    /// Check that every referenced page and probe file exists below `assets_root`.
    ///
    /// PNG dimensions are read from the file header and compared with the
    /// recorded page size so a mismatched or swapped page is rejected.
    pub fn validate_files_exist(&self, assets_root: &Path) -> Result<(), String> {
        for page in &self.radiance_pages {
            require_png(assets_root, &page.path, page.width, page.height)?;
        }
        for page in &self.visibility_pages {
            require_png(assets_root, &page.path, page.width, page.height)?;
        }
        require_file(assets_root, &self.probes.path)
    }
}

fn validate_page_rects(page: u32, rects: &[[f32; 4]]) -> Result<(), String> {
    let mut ordered: Vec<[f32; 4]> = rects.to_vec();
    ordered.sort_by(|left, right| {
        left[0]
            .total_cmp(&right[0])
            .then_with(|| left[1].total_cmp(&right[1]))
    });
    let mut active: Vec<[f32; 4]> = Vec::new();
    for rect in ordered {
        active.retain(|other| other[2] > rect[0] + 1.0e-6);
        for other in &active {
            let overlaps = rect[0] < other[2] - 1.0e-6
                && other[0] < rect[2] - 1.0e-6
                && rect[1] < other[3] - 1.0e-6
                && other[1] < rect[3] - 1.0e-6;
            if overlaps {
                return Err(format!(
                    "Node UV rects overlap on atlas page {page}: {rect:?} and {other:?}."
                ));
            }
        }
        active.push(rect);
    }
    Ok(())
}

fn validate_page_path(
    path: &str,
    label: &str,
    paths: &mut HashSet<String>,
) -> Result<(), String> {
    validate_file_reference(path, ".png", label)?;
    if !paths.insert(path.to_string()) {
        return Err(format!("{label} path '{path}' is duplicated."));
    }
    Ok(())
}

fn validate_file_reference(path: &str, suffix: &str, label: &str) -> Result<(), String> {
    let normalized = asset_paths::normalize_relative(path)
        .map_err(|error| format!("Invalid {label} path '{path}': {error}"))?;
    if normalized != path {
        return Err(format!(
            "{label} path '{path}' is not normalized; expected '{normalized}'."
        ));
    }
    if path.len() > 512 {
        return Err(format!("{label} path exceeds 512 bytes."));
    }
    if !path.to_ascii_lowercase().ends_with(suffix) {
        return Err(format!("{label} path '{path}' must end with {suffix}."));
    }
    Ok(())
}

fn validate_page_size(width: u32, height: u32) -> Result<(), String> {
    if width != height
        || width < MIN_PAGE_SIZE
        || width > MAX_PAGE_SIZE
        || !width.is_power_of_two()
    {
        return Err(format!(
            "Atlas pages must be square powers of two within {MIN_PAGE_SIZE}..={MAX_PAGE_SIZE}."
        ));
    }
    Ok(())
}

fn validate_hash(hash: &str, label: &str) -> Result<(), String> {
    if hash.len() == HASH_HEX_BYTES
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        Ok(())
    } else {
        Err(format!(
            "{label} must be exactly {HASH_HEX_BYTES} lowercase hexadecimal characters."
        ))
    }
}

fn require_file(assets_root: &Path, reference: &str) -> Result<(), String> {
    let path = asset_paths::resolve_confined(assets_root, reference)?;
    let metadata = std::fs::metadata(&path)
        .map_err(|error| format!("Missing baked file '{}': {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("Baked path '{}' is not a file.", path.display()));
    }
    Ok(())
}

fn require_png(
    assets_root: &Path,
    reference: &str,
    width: u32,
    height: u32,
) -> Result<(), String> {
    let path = asset_paths::resolve_confined(assets_root, reference)?;
    let metadata = std::fs::metadata(&path)
        .map_err(|error| format!("Missing baked page '{}': {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("Baked page '{}' is not a file.", path.display()));
    }
    let dimensions = image::image_dimensions(&path)
        .map_err(|error| format!("Cannot read page '{}': {error}", path.display()))?;
    if dimensions != (width, height) {
        return Err(format!(
            "Baked page '{}' is {}x{} but the bakeset records {width}x{height}.",
            path.display(),
            dimensions.0,
            dimensions.1
        ));
    }
    Ok(())
}

/// Atomically write a validated bakeset. Returns the normalized reference.
pub fn save_bakeset(
    assets_root: &Path,
    reference: &str,
    document: &BakeSetDocument,
) -> Result<String, BakeError> {
    let normalized = asset_paths::normalize_reference(reference)
        .map_err(|error| BakeError::invalid(format!("Invalid bakeset path: {error}")))?;
    if !normalized.to_ascii_lowercase().ends_with(".raflight.ron") {
        return Err(BakeError::invalid(
            "Bakeset path must end with .raflight.ron.",
        ));
    }
    document.validate().map_err(BakeError::invalid)?;
    let pretty = ron::ser::PrettyConfig::default();
    let bytes = ron::ser::to_string_pretty(document, pretty)
        .map_err(|error| BakeError::encode(format!("Cannot serialize bakeset: {error}")))?;
    if bytes.len() as u64 > MAX_BAKE_SET_BYTES {
        return Err(BakeError::encode("Bakeset document exceeds 8 MiB."));
    }
    let target = asset_paths::join_normalized(assets_root, &normalized);
    asset_paths::write_atomic(&target, bytes.as_bytes())
        .map_err(|error| BakeError::io(format!("Cannot write bakeset: {error}")))?;
    Ok(normalized)
}

/// Load and structurally validate a bakeset.
pub fn load_bakeset(
    assets_root: &Path,
    reference: &str,
) -> Result<(BakeSetDocument, String), BakeError> {
    let normalized = asset_paths::normalize_reference(reference)
        .map_err(|error| BakeError::invalid(format!("Invalid bakeset path: {error}")))?;
    if !normalized.to_ascii_lowercase().ends_with(".raflight.ron") {
        return Err(BakeError::invalid(
            "Bakeset path must end with .raflight.ron.",
        ));
    }
    let path = asset_paths::join_normalized(assets_root, &normalized);
    let metadata = std::fs::metadata(&path)
        .map_err(|error| BakeError::io(format!("Cannot read bakeset: {error}")))?;
    if !metadata.is_file() || metadata.len() > MAX_BAKE_SET_BYTES {
        return Err(BakeError::invalid(
            "Bakeset is not a file or exceeds the 8 MiB document limit.",
        ));
    }
    let bytes =
        std::fs::read(&path).map_err(|error| BakeError::io(format!("Cannot read bakeset: {error}")))?;
    let document: BakeSetDocument = ron::from_str(
        std::str::from_utf8(&bytes)
            .map_err(|error| BakeError::invalid(format!("Bakeset is not UTF-8: {error}")))?,
    )
    .map_err(|error| BakeError::invalid(format!("Cannot parse bakeset: {error}")))?;
    document.validate().map_err(BakeError::invalid)?;
    Ok((document, normalized))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::{BakeSettings, VisibilityChannel, VisibilityEncoding};

    fn sample_document() -> BakeSetDocument {
        let settings = BakeSettings {
            atlas_page_size: 128,
            rgbm_range: 2.0,
            visibility: crate::lighting::VisibilitySettings {
                encoding: VisibilityEncoding::Rgba8,
                channel: VisibilityChannel::R,
            },
            ..BakeSettings::default()
        };
        BakeSetDocument {
            version: BAKE_SET_VERSION,
            scene: "scene".to_string(),
            region: BakeRegion::new([0.0; 3], [1.0; 3]),
            input_hash: "a".repeat(32),
            settings,
            radiance_pages: vec![RadiancePage {
                path: "lightmaps/test_radiance_p0.png".to_string(),
                width: 128,
                height: 128,
                encoding: RadianceEncoding::Rgbm8,
                range: 2.0,
            }],
            visibility_pages: vec![VisibilityPage {
                path: "lightmaps/test_visibility_p0.png".to_string(),
                width: 128,
                height: 128,
                encoding: VisibilityEncoding::Rgba8,
                channel: VisibilityChannel::R,
            }],
            nodes: vec![BakedNodeEntry {
                uuid: Uuid::from_u128(7),
                mesh_hash: "b".repeat(32),
                material_hash: "c".repeat(32),
                page: 0,
                uv_rect: [0.0, 0.0, 0.5, 0.5],
            }],
            charts: vec![BakedChartEntry {
                uuid: Uuid::from_u128(7),
                page: 0,
                uv_rect: [0.01, 0.01, 0.49, 0.49],
                uv_origin: [0.0, 0.0],
                uv_size: [1.0, 1.0],
                triangle_start: 0,
                triangle_count: 1,
                projection: ChartProjection::Uv,
            }],
            probes: ProbeFileReference {
                reflection: Vec::new(),
                path: "lightmaps/test.rafprobe".to_string(),
                spacing: 1.0,
                dims: [2, 2, 2],
                origin: [0.0; 3],
            },
        }
    }

    #[test]
    fn document_roundtrip_and_validation() {
        let document = sample_document();
        document.validate().unwrap();
        let text = ron::ser::to_string_pretty(&document, ron::ser::PrettyConfig::default()).unwrap();
        let decoded: BakeSetDocument = ron::from_str(&text).unwrap();
        assert_eq!(decoded, document);
    }

    #[test]
    fn chart_table_is_optional_and_validated() {
        let mut document = sample_document();
        document.charts.clear();
        document.validate().unwrap();

        let mut document = sample_document();
        document.charts[0].uuid = Uuid::from_u128(99);
        assert!(document.validate().is_err());

        let mut document = sample_document();
        document.charts[0].uv_rect = [0.4, 0.4, 0.6, 0.6];
        assert!(document.validate().is_err(), "chart must stay inside its node");

        let mut document = sample_document();
        document.charts[0].uv_size = [0.0, 1.0];
        assert!(document.validate().is_err());

        let mut document = sample_document();
        document.charts.push(document.charts[0].clone());
        assert!(document.validate().is_err(), "duplicate triangle starts");
    }

    #[test]
    fn overlapping_node_rects_are_rejected() {
        let mut document = sample_document();
        document.nodes.push(BakedNodeEntry {
            uuid: Uuid::from_u128(8),
            mesh_hash: "b".repeat(32),
            material_hash: "c".repeat(32),
            page: 0,
            uv_rect: [0.1, 0.1, 0.4, 0.4],
        });
        assert!(document.validate().is_err());
    }

    #[test]
    fn invalid_paths_hashes_and_page_sizes_are_rejected() {
        let mut document = sample_document();
        document.input_hash = "not-a-hash".to_string();
        assert!(document.validate().is_err());

        let mut document = sample_document();
        document.radiance_pages[0].path = "../escape.png".to_string();
        assert!(document.validate().is_err());

        let mut document = sample_document();
        document.nodes[0].uv_rect = [0.5, 0.5, 0.5, 0.5];
        assert!(document.validate().is_err());

        let mut document = sample_document();
        document.settings.atlas_page_size = 256;
        assert!(document.validate().is_err());
    }

    #[test]
    fn save_and_load_are_atomic_and_roundtrip() {
        let root = std::env::temp_dir().join(format!(
            "raf-bakeset-test-{}",
            Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let document = sample_document();
        let reference = save_bakeset(&root, "lightmaps/test.raflight.ron", &document).unwrap();
        let (loaded, normalized) = load_bakeset(&root, &reference).unwrap();
        assert_eq!(loaded, document);
        assert_eq!(normalized, reference);
        assert!(root.join(&reference).is_file());
        let _ = std::fs::remove_dir_all(&root);
    }
}
