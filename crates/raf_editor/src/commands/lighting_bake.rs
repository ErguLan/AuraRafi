//! Baked-lighting authoring command.
//!
//! The command validates a project-relative .raflight.ron output, bake quality,
//! rays, region and overwrite policy before touching the assets tree. Actual
//! bakes are executed on the editor worker (see lighting_bake_job); the
//! synchronous entry point exists for headless callers and tests.

use std::path::{Path, PathBuf};

use raf_assets::asset_paths;
use raf_assets::lighting::{
    bake_scene, BakeBudgets, BakeConfig, BakeRegion, BakeReport, BakeSettings, VisibilityChannel,
    VisibilityEncoding,
};
use raf_core::scene::SceneGraph;
use serde_json::{json, Value};

use super::{CommandOutput, ParsedCommand};

/// Project-relative suffix written by the lighting bake.
pub const LIGHTING_BAKE_SUFFIX: &str = ".raflight.ron";
/// Alias accepted from authoring surfaces.
pub const LIGHTING_BAKE_SHORT_SUFFIX: &str = ".raflight";

/// Bake densities exposed by the panel and command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LightingBakeQuality {
    Low,
    #[default]
    Medium,
    High,
}

impl LightingBakeQuality {
    pub const ALL: [Self; 3] = [Self::Low, Self::Medium, Self::High];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|quality| quality.slug() == slug.trim().to_ascii_lowercase())
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Low => "lighting.bake.quality.low",
            Self::Medium => "lighting.bake.quality.medium",
            Self::High => "lighting.bake.quality.high",
        }
    }

    pub fn settings(self) -> BakeSettings {
        let mut settings = BakeSettings::default();
        match self {
            Self::Low => {
                settings.texels_per_meter = 2.0;
                settings.rays = 32;
                settings.sky_rays = 8;
                settings.probe_spacing = 2.0;
            }
            Self::Medium => {
                settings.texels_per_meter = 4.0;
                settings.rays = 64;
                settings.sky_rays = 32;
                settings.bounce_rays = 8;
                settings.probe_spacing = 1.0;
            }
            Self::High => {
                settings.texels_per_meter = 8.0;
                settings.rays = 128;
                settings.sky_rays = 64;
                settings.bounce_rays = 32;
                settings.probe_spacing = 0.75;
            }
        }
        settings
    }
}

/// A fully validated bake request ready for a worker.
#[derive(Debug, Clone, PartialEq)]
pub struct LightingBakeRequest {
    /// Absolute project assets directory.
    pub assets_root: PathBuf,
    /// Project-relative bakeset path, always ending in .raflight.ron.
    pub reference: String,
    /// Project-relative prefix passed to the bake writer.
    pub prefix: String,
    /// Absolute path of the final bakeset document.
    pub bakeset_path: PathBuf,
    pub config: BakeConfig,
    pub quality: LightingBakeQuality,
    pub overwrite: bool,
    pub hardware_rays: bool,
}

impl LightingBakeRequest {
    pub(crate) fn control(&self, control: raf_assets::lighting::BakeControl) -> raf_assets::lighting::BakeControl {
        if self.hardware_rays {
            control.with_visibility(raf_render::api_graphic_basic::probe_visibility)
        } else {
            control
        }
    }

    pub fn config_json(&self) -> Value {
        json!({
            "scene_name": self.config.scene_name,
            "region": self.config.region.map(|region| {
                json!({"min": region.min, "max": region.max})
            }),
            "quality": self.quality.slug(),
            "texels_per_meter": self.config.settings.texels_per_meter,
            "rays": self.config.settings.rays,
            "sky_rays": self.config.settings.sky_rays,
            "hardware_rays": self.hardware_rays,
            "bounce_rays": self.config.settings.bounce_rays,
            "page_size": self.config.settings.atlas_page_size,
            "probe_spacing": self.config.settings.probe_spacing,
        })
    }
}

/// Compact output shown by the panel and returned by successful commands.
#[derive(Debug, Clone, PartialEq)]
pub struct LightingBakeSummary {
    pub reference: String,
    pub scene: String,
    pub probe_path: String,
    pub radiance_pages: Vec<String>,
    pub visibility_pages: Vec<String>,
    pub pages: u32,
    pub nodes: usize,
    pub texels: u64,
    pub rays: u64,
    pub probes: u64,
    pub triangles: usize,
    pub lights: usize,
    pub bytes: u64,
    pub input_hash: String,
    pub bounds: [[f32; 3]; 2],
    pub warnings: Vec<String>,
}

impl LightingBakeSummary {
    pub fn json(&self) -> Value {
        json!({
            "ok": true,
            "path": self.reference,
            "scene": self.scene,
            "probe": self.probe_path,
            "radiance_pages": self.radiance_pages,
            "visibility_pages": self.visibility_pages,
            "pages": self.pages,
            "nodes": self.nodes,
            "texels": self.texels,
            "rays": self.rays,
            "probes": self.probes,
            "triangles": self.triangles,
            "lights": self.lights,
            "bytes": self.bytes,
            "hash": self.input_hash,
            "bounds": self.bounds,
            "warnings": self.warnings,
        })
    }
}

/// Executes lighting.bake. A dry run validates the complete plan and returns
/// would-write counters without baking or writing files.
pub fn execute(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &SceneGraph,
) -> CommandOutput {
    match execute_inner(command, project_root, scene) {
        Ok(output) => output,
        Err(error) => CommandOutput::error(&command.name, error),
    }
}

fn execute_inner(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &SceneGraph,
) -> Result<CommandOutput, String> {
    let dry_run = bool_arg(command, &["dry_run", "dry-run"])?.unwrap_or(false);
    let request = request_from_command(command, project_root)?;
    let exists = request.bakeset_path.is_file();
    if exists && !request.overwrite && !dry_run {
        return Err(format!(
            "Bakeset '{}' already exists; pass overwrite=true to replace it.",
            request.reference
        ));
    }
    if dry_run {
        let data = json!({
            "ok": true,
            "dry_run": true,
            "would_bake": true,
            "path": request.reference,
            "exists": exists,
            "would_overwrite": exists && request.overwrite,
            "request": request.config_json(),
        });
        let lines = vec![format!(
            "Would bake '{}' at {} quality: {} rays, {} page, {:?} region",
            request.reference,
            request.quality.slug(),
            request.config.settings.rays,
            request.config.settings.atlas_page_size,
            request.config.region
        )];
        return Ok(CommandOutput::info(command.name.clone(), lines, data));
    }
    let report = bake_scene(
        scene,
        Some(request.assets_root.as_path()),
        &request.assets_root,
        &request.prefix,
        &request.config,
        &request.control(raf_assets::lighting::BakeControl::new()),
    )
    .map_err(|error| format!("Lighting bake failed: {error}"))?;
    let summary = summarize_report(&request.assets_root, &report)?;
    let lines = vec![
        format!(
            "Baked '{}': {} page(s), {} probe(s), {} bytes, hash {}",
            summary.reference, summary.pages, summary.probes, summary.bytes, summary.input_hash
        ),
        format!(
            "{} node(s), {} triangle(s), {} baked light(s)",
            summary.nodes, summary.triangles, summary.lights
        ),
    ];
    let mut data = summary.json();
    if let Some(object) = data.as_object_mut() {
        object.insert("dry_run".to_string(), json!(false));
    }
    Ok(CommandOutput::changed(command.name.clone(), lines, data))
}

/// Validates command arguments into a worker-safe request.
pub fn request_from_command(
    command: &ParsedCommand,
    project_root: Option<&Path>,
) -> Result<LightingBakeRequest, String> {
    let project_root = project_root.ok_or_else(|| {
        "lighting.bake requires an open project with an assets directory.".to_string()
    })?;
    let assets_root = project_root.join("assets");
    if !assets_root.is_dir() {
        return Err(format!(
            "Project assets directory '{}' does not exist.",
            assets_root.display()
        ));
    }
    let raw = reference_arg(command).ok_or_else(|| {
        "lighting.bake requires a project-relative .raflight.ron path.".to_string()
    })?;
    let (reference, prefix, bakeset_path) = resolve_output(project_root, raw)?;
    let overwrite = bool_arg(command, &["overwrite"])?.unwrap_or(false);
    let quality = quality_arg(command)?;
    let mut settings = quality.settings();
    if let Some(value) = f32_arg(command, &["texels_per_meter", "density"])? {
        settings.texels_per_meter = value;
    }
    if let Some(value) = u64_arg(command, &["rays"])? {
        settings.rays = value.min(u32::MAX as u64) as u32;
    }
    if let Some(value) = u64_arg(command, &["bounce_rays"])? {
        settings.bounce_rays = value.min(u32::MAX as u64) as u32;
    }
    if let Some(value) = u64_arg(command, &["sky_rays"])? {
        settings.sky_rays = value.min(u32::MAX as u64) as u32;
    }
    if let Some(value) = usize_arg(command, &["page_size", "atlas_page_size"])? {
        settings.atlas_page_size = value.min(u32::MAX as usize) as u32;
    }
    if let Some(value) = f32_arg(command, &["probe_spacing"])? {
        settings.probe_spacing = value;
    }
    if let Some(value) = f32_arg(command, &["rgbm_range"])? {
        settings.rgbm_range = value;
    }
    if let Some(value) = bool_arg(command, &["r8_visibility"])? {
        settings.visibility = if value {
            raf_assets::lighting::VisibilitySettings {
                encoding: VisibilityEncoding::R8,
                channel: VisibilityChannel::R,
            }
        } else {
            raf_assets::lighting::VisibilitySettings::default()
        };
    }
    settings
        .validate()
        .map_err(|error| format!("Invalid lighting bake settings: {error}"))?;
    let region = region_arg(command)?;
    if let Some(region) = region {
        region
            .validate()
            .map_err(|error| format!("Invalid bake region: {error}"))?;
    }
    let scene_name = scene_arg(command, project_root)?;
    let config = BakeConfig {
        scene_name,
        region,
        settings,
        budgets: BakeBudgets::default(),
    };
    config
        .validate()
        .map_err(|error| format!("Invalid lighting bake configuration: {error}"))?;
    let hardware_rays = bool_arg(command, &["hardware_rays"])?.unwrap_or(false);
    if hardware_rays && config.settings.rays == 0 {
        return Err("Hardware ray queries require at least one ray per probe".into());
    }
    Ok(LightingBakeRequest {
        hardware_rays,
        assets_root,
        reference,
        prefix,
        bakeset_path,
        config,
        quality,
        overwrite,
    })
}

/// Resolves a user path to a normalized bakeset reference and bake prefix.
pub fn resolve_output(project_root: &Path, raw: &str) -> Result<(String, String, PathBuf), String> {
    let mut normalized = asset_paths::normalize_reference(raw)
        .map_err(|error| format!("Invalid bakeset path '{raw}': {error}"))?;
    if normalized
        .to_ascii_lowercase()
        .ends_with(LIGHTING_BAKE_SHORT_SUFFIX)
    {
        normalized.push_str(".ron");
    }
    if !normalized
        .to_ascii_lowercase()
        .ends_with(LIGHTING_BAKE_SUFFIX)
    {
        return Err(format!(
            "Bakeset path '{raw}' must end with {LIGHTING_BAKE_SUFFIX}."
        ));
    }
    let prefix = normalized
        .strip_suffix(LIGHTING_BAKE_SUFFIX)
        .unwrap_or(&normalized)
        .to_string();
    if prefix.is_empty() {
        return Err("Bakeset path must include a file name.".to_string());
    }
    let path = asset_paths::join_normalized(&project_root.join("assets"), &normalized);
    Ok((normalized, prefix, path))
}

/// Reads page/probe sizes and derives warnings from a completed bake.
pub fn summarize_report(
    assets_root: &Path,
    report: &BakeReport,
) -> Result<LightingBakeSummary, String> {
    let mut bytes = file_bytes(assets_root, &report.bakeset_path)?;
    for path in report
        .radiance_pages
        .iter()
        .chain(&report.visibility_pages)
        .chain(std::iter::once(&report.probe_path))
    {
        bytes = bytes.saturating_add(file_bytes(assets_root, path)?);
    }
    let mut warnings = Vec::new();
    if report.triangles == 0 {
        warnings.push("The bake collected no triangles.".to_string());
    }
    if report.lights == 0 {
        warnings.push("No baked local lights contributed radiance.".to_string());
    }
    if report.probes == 0 {
        warnings.push("The bake produced no probes; dynamic nodes will fall back.".to_string());
    }
    if report.pages == 0 {
        warnings.push("The bake produced no atlas pages.".to_string());
    }
    if report.document.nodes.is_empty() {
        warnings.push("No scene nodes were recorded in the bakeset.".to_string());
    }
    Ok(LightingBakeSummary {
        reference: report.bakeset_path.clone(),
        scene: report.document.scene.clone(),
        probe_path: report.probe_path.clone(),
        radiance_pages: report.radiance_pages.clone(),
        visibility_pages: report.visibility_pages.clone(),
        pages: report.pages,
        nodes: report.nodes,
        texels: report.texels,
        rays: report.rays,
        probes: report.probes,
        triangles: report.triangles,
        lights: report.lights,
        bytes,
        input_hash: report.input_hash.clone(),
        bounds: [report.bounds.min, report.bounds.max],
        warnings,
    })
}

/// Validates an existing bakeset document and its files. Used by diagnostics.
pub fn validate_saved(assets_root: &Path, reference: &str) -> Result<LightingBakeSummary, String> {
    let (document, normalized) = raf_assets::lighting::load_bakeset(assets_root, reference)
        .map_err(|error| format!("Cannot load bakeset '{reference}': {error}"))?;
    document
        .validate_files_exist(assets_root)
        .map_err(|error| format!("Bakeset '{reference}' is incomplete: {error}"))?;
    let mut bytes = 0u64;
    for path in document
        .radiance_pages
        .iter()
        .map(|page| &page.path)
        .chain(document.visibility_pages.iter().map(|page| &page.path))
        .chain(std::iter::once(&document.probes.path))
        .chain(std::iter::once(&normalized))
    {
        bytes = bytes.saturating_add(file_bytes(assets_root, path)?);
    }
    Ok(LightingBakeSummary {
        reference: normalized,
        scene: document.scene.clone(),
        probe_path: document.probes.path.clone(),
        radiance_pages: document
            .radiance_pages
            .iter()
            .map(|page| page.path.clone())
            .collect(),
        visibility_pages: document
            .visibility_pages
            .iter()
            .map(|page| page.path.clone())
            .collect(),
        pages: document.radiance_pages.len() as u32,
        nodes: document.nodes.len(),
        texels: 0,
        rays: 0,
        probes: document
            .probes
            .dims
            .iter()
            .fold(1u64, |value, dim| value.saturating_mul(u64::from(*dim))),
        triangles: 0,
        lights: 0,
        bytes,
        input_hash: document.input_hash.clone(),
        bounds: [document.region.min, document.region.max],
        warnings: Vec::new(),
    })
}

fn file_bytes(assets_root: &Path, reference: &str) -> Result<u64, String> {
    let path = asset_paths::resolve_confined(assets_root, reference)
        .map_err(|error| format!("Invalid baked path '{reference}': {error}"))?;
    std::fs::metadata(&path)
        .map(|metadata| metadata.len())
        .map_err(|error| format!("Missing baked file '{}': {error}", path.display()))
}

fn region_arg(command: &ParsedCommand) -> Result<Option<BakeRegion>, String> {
    let value = command.structured_arg("region").cloned().or_else(|| {
        command
            .arg("region")
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
    });
    let Some(value) = value else {
        return Ok(None);
    };
    let region =
        match value {
            Value::Array(values) if values.len() == 6 => {
                let mut numbers = [0.0f32; 6];
                for (index, value) in values.iter().enumerate() {
                    numbers[index] = value
                        .as_f64()
                        .ok_or_else(|| "region array must contain six numbers.".to_string())?
                        as f32;
                }
                BakeRegion::new(
                    [numbers[0], numbers[1], numbers[2]],
                    [numbers[3], numbers[4], numbers[5]],
                )
            }
            Value::Object(object) => {
                let min = object
                    .get("min")
                    .and_then(Value::as_array)
                    .ok_or_else(|| "region.min must be [x, y, z].".to_string())?;
                let max = object
                    .get("max")
                    .and_then(Value::as_array)
                    .ok_or_else(|| "region.max must be [x, y, z].".to_string())?;
                let parse = |values: &[Value]| -> Result<[f32; 3], String> {
                    if values.len() != 3 {
                        return Err("region bounds must contain three numbers.".to_string());
                    }
                    Ok([
                        values[0]
                            .as_f64()
                            .ok_or_else(|| "region bound must be a number.".to_string())?
                            as f32,
                        values[1]
                            .as_f64()
                            .ok_or_else(|| "region bound must be a number.".to_string())?
                            as f32,
                        values[2]
                            .as_f64()
                            .ok_or_else(|| "region bound must be a number.".to_string())?
                            as f32,
                    ])
                };
                BakeRegion::new(parse(min)?, parse(max)?)
            }
            _ => return Err(
                "region must be [min_x, min_y, min_z, max_x, max_y, max_z] or {min:[..],max:[..]}."
                    .to_string(),
            ),
        };
    Ok(Some(region))
}

fn quality_arg(command: &ParsedCommand) -> Result<LightingBakeQuality, String> {
    let raw = string_arg(command, &["quality", "preset"]).unwrap_or_else(|| "medium".to_string());
    LightingBakeQuality::from_slug(&raw)
        .ok_or_else(|| format!("Unknown bake quality '{raw}'. Use low, medium or high."))
}

fn scene_arg(command: &ParsedCommand, project_root: &Path) -> Result<String, String> {
    if let Some(scene) = string_arg(command, &["scene", "scene_name"]) {
        validate_scene_name(&scene)?;
        return Ok(scene);
    }
    let fallback = project_root
        .file_name()
        .and_then(|name| name.to_str())
        .map(sanitize_scene_name)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "scene".to_string());
    Ok(fallback)
}

fn validate_scene_name(scene: &str) -> Result<(), String> {
    if scene.is_empty()
        || scene.len() > 256
        || !scene
            .bytes()
            .all(|byte| byte.is_ascii_graphic() || byte == b' ')
    {
        return Err("scene must be 1..=256 printable ASCII bytes.".to_string());
    }
    Ok(())
}

fn sanitize_scene_name(name: &str) -> String {
    let mut output: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_graphic() || character == ' ' {
                character
            } else {
                '_'
            }
        })
        .take(256)
        .collect();
    if output.is_empty() {
        output.push_str("scene");
    }
    output
}

fn reference_arg(command: &ParsedCommand) -> Option<&str> {
    command
        .arg("path")
        .or_else(|| command.arg("output"))
        .or_else(|| command.arg("asset"))
        .or_else(|| command.first_positional())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn string_arg(command: &ParsedCommand, names: &[&str]) -> Option<String> {
    for name in names {
        if let Some(value) = command.structured_arg(name) {
            if let Some(text) = value.as_str() {
                let text = text.trim();
                if !text.is_empty() {
                    return Some(text.to_string());
                }
            }
        }
        if let Some(value) = command.arg(name) {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn f32_arg(command: &ParsedCommand, names: &[&str]) -> Result<Option<f32>, String> {
    for name in names {
        if let Some(value) = command.structured_arg(name) {
            if value.is_null() {
                continue;
            }
            if let Some(number) = value.as_f64() {
                return Ok(Some(number as f32));
            }
            if let Some(text) = value.as_str() {
                return text
                    .trim()
                    .parse::<f32>()
                    .map(Some)
                    .map_err(|_| format!("{name} must be a number."));
            }
            return Err(format!("{name} must be a number."));
        }
        if let Some(text) = command.arg(name) {
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            return text
                .parse::<f32>()
                .map(Some)
                .map_err(|_| format!("{name} must be a number."));
        }
    }
    Ok(None)
}

fn u64_arg(command: &ParsedCommand, names: &[&str]) -> Result<Option<u64>, String> {
    for name in names {
        if let Some(value) = command.structured_arg(name) {
            if value.is_null() {
                continue;
            }
            if let Some(number) = value.as_u64() {
                return Ok(Some(number));
            }
            if let Some(text) = value.as_str() {
                return text
                    .trim()
                    .parse::<u64>()
                    .map(Some)
                    .map_err(|_| format!("{name} must be an unsigned integer."));
            }
            return Err(format!("{name} must be an unsigned integer."));
        }
        if let Some(text) = command.arg(name) {
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            return text
                .parse::<u64>()
                .map(Some)
                .map_err(|_| format!("{name} must be an unsigned integer."));
        }
    }
    Ok(None)
}

fn usize_arg(command: &ParsedCommand, names: &[&str]) -> Result<Option<usize>, String> {
    Ok(u64_arg(command, names)?.map(|value| value.min(usize::MAX as u64) as usize))
}

fn bool_arg(command: &ParsedCommand, names: &[&str]) -> Result<Option<bool>, String> {
    for name in names {
        if let Some(value) = command.structured_arg(name) {
            if value.is_null() {
                continue;
            }
            if let Some(flag) = value.as_bool() {
                return Ok(Some(flag));
            }
            if let Some(text) = value.as_str() {
                return parse_bool(name, text).map(Some);
            }
            return Err(format!("{name} must be a boolean."));
        }
        if let Some(text) = command.arg(name) {
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            return parse_bool(name, text).map(Some);
        }
    }
    Ok(None)
}

fn parse_bool(name: &str, text: &str) -> Result<bool, String> {
    match text.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(format!("{name} must be true or false.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::parse_console_input;
    use raf_assets::lighting::BAKE_SET_VERSION;
    use raf_core::scene::{Primitive, SceneLight};

    fn project() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "raf-editor-light-bake-command-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(root.join("assets/lightmaps")).unwrap();
        root
    }

    fn command(input: &str) -> ParsedCommand {
        match parse_console_input(input).unwrap() {
            crate::commands::ParsedInput::Command(command) => command,
            _ => panic!("expected command"),
        }
    }

    fn scene() -> SceneGraph {
        let mut scene = SceneGraph::new();
        let floor = scene.add_root_with_primitive("Floor", Primitive::Plane);
        scene.get_mut(floor).unwrap().scale = glam::Vec3::new(4.0, 1.0, 4.0);
        let lamp = scene.add_root("Lamp");
        {
            let node = scene.get_mut(lamp).unwrap();
            node.position = glam::Vec3::new(0.0, 3.0, 0.0);
            node.light = Some(SceneLight {
                baked: true,
                intensity: 4.0,
                range: 10.0,
                ..SceneLight::default()
            });
        }
        scene
    }

    #[test]
    fn lighting_bake_dry_run_validates_output_and_does_not_write() {
        let root = project();
        let output = execute(
            &command("/lighting.bake path=lightmaps/test.raflight quality=low rays=0 sky_rays=0 page_size=128 dry_run=true"),
            Some(root.as_path()),
            &scene(),
        );
        assert!(!output.changed);
        assert_eq!(output.json["dry_run"], json!(true));
        assert_eq!(output.json["path"], json!("lightmaps/test.raflight.ron"));
        assert!(!root.join("assets/lightmaps/test.raflight.ron").exists());
        let bad = execute(
            &command("/lighting.bake path=lightmaps/test.json"),
            Some(root.as_path()),
            &scene(),
        );
        assert_eq!(bad.level, crate::commands::CommandLevel::Error);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn lighting_bake_command_writes_pages_probes_and_a_bakeset() {
        let root = project();
        let output = execute(
            &command("/lighting.bake path=lightmaps/test.raflight quality=low rays=0 sky_rays=0 page_size=128 probe_spacing=2"),
            Some(root.as_path()),
            &scene(),
        );
        assert!(output.changed, "{output:?}");
        assert!(output.json["pages"].as_u64().unwrap() >= 1);
        assert!(output.json["bytes"].as_u64().unwrap() > 0);
        assert_eq!(
            output.json["hash"].as_str().unwrap().len(),
            32,
            "{output:?}"
        );
        assert!(root.join("assets/lightmaps/test.raflight.ron").is_file());
        assert!(root.join("assets/lightmaps/test_radiance_p0.png").is_file());
        assert!(root.join("assets/lightmaps/test.rafprobe").is_file());
        let (document, reference) =
            raf_assets::lighting::load_bakeset(&root.join("assets"), "lightmaps/test.raflight.ron")
                .unwrap();
        assert_eq!(reference, "lightmaps/test.raflight.ron");
        assert_eq!(document.version, BAKE_SET_VERSION);
        document.validate_files_exist(&root.join("assets")).unwrap();
        let overwrite = execute(
            &command("/lighting.bake path=lightmaps/test.raflight quality=low rays=0 sky_rays=0 page_size=128"),
            Some(root.as_path()),
            &scene(),
        );
        assert_eq!(overwrite.level, crate::commands::CommandLevel::Error);
        let overwrite = execute(
            &command("/lighting.bake path=lightmaps/test.raflight quality=low rays=0 sky_rays=0 page_size=128 overwrite=true"),
            Some(root.as_path()),
            &scene(),
        );
        assert!(overwrite.changed, "{overwrite:?}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn lighting_bake_region_is_validated_and_applied() {
        let root = project();
        let output = execute(
            &command("/lighting.bake path=lightmaps/region.raflight quality=low rays=0 sky_rays=0 page_size=128 region='[-4,-1,-4,4,6,4]'"),
            Some(root.as_path()),
            &scene(),
        );
        assert!(output.changed, "{output:?}");
        let (document, _) = raf_assets::lighting::load_bakeset(
            &root.join("assets"),
            "lightmaps/region.raflight.ron",
        )
        .unwrap();
        assert_eq!(document.region.min, [-4.0, -1.0, -4.0]);
        assert_eq!(document.region.max, [4.0, 6.0, 4.0]);
        let bad = execute(
            &command("/lighting.bake path=lightmaps/region2.raflight region='[4,4,4,-4,-4,-4]'"),
            Some(root.as_path()),
            &scene(),
        );
        assert_eq!(bad.level, crate::commands::CommandLevel::Error);
        let _ = std::fs::remove_dir_all(root);
    }
}
