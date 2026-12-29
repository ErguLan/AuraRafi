//! Entity color and material texture commands.

use raf_assets::material_document::{
    create_material_document, load_material_document, normalize_material_asset,
    normalize_material_document_reference, save_material_document,
    validate_material_texture_for_slot, MaterialDocument, MaterialResolutionSource,
    MaterialTextureSlot,
};
use raf_core::scene::{
    HighlightMode, HighlightSettings, MaterialAlphaMode, MaterialAsset, MaterialBillboardMode,
    MaterialRef,
};

use super::query::{node_detail_lines, parse_json_argument, resolve_target, select_ids};
use super::*;

fn bounded_document_reference(reference: &str) -> Result<String, String> {
    let normalized = normalize_material_document_reference(reference)?;
    if normalized.len() > raf_core::scene::MAX_MATERIAL_TEXTURE_PATH_BYTES {
        return Err(format!(
            "Material document path exceeds {} bytes.",
            raf_core::scene::MAX_MATERIAL_TEXTURE_PATH_BYTES
        ));
    }
    Ok(normalized)
}

/// Load one .rafmat document and return its normalized reference plus the
/// canonical asset snapshot.
pub(crate) fn load_material_for_node(
    project_root: &Path,
    reference: &str,
) -> Result<(String, MaterialAsset), String> {
    let normalized = bounded_document_reference(reference)?;
    let document = load_material_document(project_root, &normalized)?;
    Ok((normalized, document.asset))
}

/// Atomically save a material asset as a project .rafmat document.
///
/// Returns the normalized reference and the canonicalized asset that was
/// written, including the refreshed content hash.
pub(crate) fn save_material_for_node(
    project_root: &Path,
    reference: &str,
    asset: &MaterialAsset,
    create_only: bool,
) -> Result<(String, MaterialAsset), String> {
    let normalized = bounded_document_reference(reference)?;
    let mut document = MaterialDocument::new(asset.clone());
    if !create_only {
        if let Ok(existing) = load_material_document(project_root, &normalized) {
            document.metadata = existing.metadata;
        }
    }
    let saved = if create_only {
        create_material_document(project_root, &normalized, &document)?
    } else {
        save_material_document(project_root, &normalized, &document)?
    };
    Ok((normalized, saved.asset))
}

fn persist_material(
    root: &Path,
    reference: &str,
    asset: &MaterialAsset,
    create_only: bool,
    preview: bool,
) -> Result<(String, MaterialAsset), String> {
    if !preview {
        return save_material_for_node(root, reference, asset, create_only);
    }
    let path = bounded_document_reference(reference)?;
    if create_only && root.join("assets").join(&path).exists() {
        return Err(format!("Material already exists: {path}"));
    }
    let mut asset = asset.clone();
    normalize_material_asset(&mut asset)?;
    Ok((path, asset))
}

/// Parse a texture slot label used by commands and the Inspector.
pub(crate) fn material_texture_slot_from_label(label: &str) -> Option<MaterialTextureSlot> {
    match label.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "base_color" | "basecolor" | "albedo" | "base" => Some(MaterialTextureSlot::BaseColor),
        "metallic_roughness" | "metallicroughness" | "metal_rough" => {
            Some(MaterialTextureSlot::MetallicRoughness)
        }
        "normal" | "normal_map" => Some(MaterialTextureSlot::Normal),
        "emissive" | "emission" => Some(MaterialTextureSlot::Emissive),
        "occlusion" | "ao" | "ambient_occlusion" => Some(MaterialTextureSlot::Occlusion),
        _ => None,
    }
}

/// Set or clear one texture slot on an inline or document-backed material.
///
/// Document-backed materials are written through to their .rafmat file using
/// the atomic save path so the resolved document stays authoritative. The
/// in-memory snapshot is refreshed from the canonical save result.
pub(crate) fn set_material_texture_slot(
    project_root: &Path,
    material: &mut MaterialRef,
    slot: MaterialTextureSlot,
    reference: Option<&str>,
) -> Result<MaterialResolutionSource, String> {
    edit_texture_slot(project_root, material, slot, reference, false)
}

fn edit_texture_slot(
    project_root: &Path,
    material: &mut MaterialRef,
    slot: MaterialTextureSlot,
    reference: Option<&str>,
    preview: bool,
) -> Result<MaterialResolutionSource, String> {
    let reference = match reference.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => {
            let image = validate_material_texture_for_slot(project_root, slot, value)?;
            Some(image.path)
        }
        None => None,
    };

    if let Some(path) = material.path.clone() {
        let mut document = load_material_document(project_root, &path)?;
        slot.set_reference(&mut document.asset, reference);
        normalize_material_asset(&mut document.asset)?;
        material.asset = if preview {
            document.asset
        } else {
            save_material_document(project_root, &path, &document)?.asset
        };
        Ok(MaterialResolutionSource::Document)
    } else {
        let mut asset = material.asset.clone();
        slot.set_reference(&mut asset, reference);
        normalize_material_asset(&mut asset)?;
        material.asset = asset;
        Ok(MaterialResolutionSource::Inline)
    }
}

fn source_label(source: MaterialResolutionSource) -> &'static str {
    match source {
        MaterialResolutionSource::Inline => "inline",
        MaterialResolutionSource::Document => "document",
        MaterialResolutionSource::InlineFallback => "inline_fallback",
    }
}

fn material_texture_json(asset: &MaterialAsset) -> Value {
    serde_json::json!({
        "base_color": asset.base_color_texture,
        "metallic_roughness": asset.metallic_roughness_texture,
        "normal": asset.normal_texture,
        "emissive": asset.emissive_texture,
        "occlusion": asset.occlusion_texture,
    })
}

/// Stable resolved-material summary shared by commands and Inspector commits.
pub(crate) fn resolved_material_json(
    path: Option<&str>,
    resolved: &MaterialAsset,
    source: MaterialResolutionSource,
    diagnostic: Option<&str>,
) -> Value {
    serde_json::json!({
        "path": path,
        "source": source_label(source),
        "resolved": serde_json::to_value(resolved).unwrap_or(Value::Null),
        "summary": {
            "name": resolved.name,
            "albedo": resolved.albedo,
            "metallic": resolved.metallic,
            "roughness": resolved.roughness,
            "reflectance": resolved.reflectance,
            "emissive_strength": resolved.emissive_strength,
            "alpha_mode": resolved.alpha_mode.gltf_label(),
            "alpha_cutoff": resolved.alpha_cutoff,
            "emissive": resolved.emissive,
            "normal_scale": resolved.normal_scale,
            "occlusion_strength": resolved.occlusion_strength,
            "double_sided": resolved.double_sided,
            "texture_tiling": resolved.texture_tiling,
            "textures": material_texture_json(resolved),
            "content_hash": resolved.content_hash,
        },
        "diagnostic": diagnostic,
    })
}

fn resolved_material_lines(
    path: Option<&str>,
    resolved: &MaterialAsset,
    source: MaterialResolutionSource,
) -> Vec<String> {
    vec![
        format!("source: {}", source_label(source)),
        format!("document: {}", path.unwrap_or("inline (no .rafmat path)")),
        format!(
            "albedo: [{:.3}, {:.3}, {:.3}, {:.3}]",
            resolved.albedo[0], resolved.albedo[1], resolved.albedo[2], resolved.albedo[3]
        ),
        format!("metallic: {:.3}", resolved.metallic),
        format!("roughness: {:.3}", resolved.roughness),
        format!("alpha_mode: {}", resolved.alpha_mode.gltf_label()),
    ]
}

pub(super) fn material_string_arg(command: &ParsedCommand, names: &[&str]) -> Option<String> {
    for name in names {
        if let Some(value) = command.structured_arg(name) {
            match value {
                Value::String(raw) => return Some(raw.clone()),
                Value::Number(number) => return Some(number.to_string()),
                _ => {}
            }
        }
        if let Some(raw) = command.arg(name) {
            return Some(raw.to_string());
        }
    }
    None
}

fn material_bool_arg(command: &ParsedCommand, name: &str) -> bool {
    if let Some(value) = command.structured_arg(name) {
        return match value {
            Value::Bool(value) => *value,
            Value::String(raw) => matches!(
                raw.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            ),
            Value::Number(number) => number.as_u64().is_some_and(|value| value != 0),
            _ => false,
        };
    }
    command.arg(name).is_some_and(|raw| {
        matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

fn material_target(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> Result<SceneNodeId, String> {
    resolve_target(command, ctx.scene, ctx.selection)
        .ok_or_else(|| "Target not found; select an entity or pass target=<node>.".to_string())
}

fn material_project_root() -> Result<PathBuf, String> {
    super::world::active_project_root().ok_or_else(|| {
        "game.material requires an active project so .rafmat documents stay project-relative."
            .to_string()
    })
}

fn with_resolution_output(
    id: SceneNodeId,
    path: Option<String>,
    asset: &MaterialAsset,
    source: MaterialResolutionSource,
    ctx: &mut GameCommandContext<'_>,
) -> CommandOutput {
    select_ids(ctx, vec![id]);
    let node = ctx.scene.get(id).expect("valid target");
    CommandOutput::changed(
        format!("Material updated {}", node.name),
        resolved_material_lines(path.as_deref(), asset, source),
        resolved_material_json(path.as_deref(), asset, source, None),
    )
}

fn assign_material(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
    require_document: bool,
) -> CommandOutput {
    let id = match material_target(command, ctx) {
        Ok(id) => id,
        Err(error) => return CommandOutput::error("game.material assign", error),
    };
    let reference = material_string_arg(command, &["path", "document", "document_path"])
        .filter(|value| !value.trim().is_empty());
    let inline = command
        .structured_arg("asset")
        .or_else(|| command.structured_arg("material"));

    if let Some(reference) = reference {
        let root = match material_project_root() {
            Ok(root) => root,
            Err(error) => return CommandOutput::error("game.material assign", error),
        };
        let (path, asset) = match load_material_for_node(&root, &reference) {
            Ok(result) => result,
            Err(error) => return CommandOutput::error("game.material load", error),
        };
        if let Some(node) = ctx.scene.get_mut(id) {
            node.material = Some(MaterialRef {
                path: Some(path.clone()),
                asset: asset.clone(),
            });
        }
        return with_resolution_output(
            id,
            Some(path),
            &asset,
            MaterialResolutionSource::Document,
            ctx,
        );
    }

    if require_document {
        return CommandOutput::error(
            "game.material load",
            "A project-relative .rafmat path is required.",
        );
    }
    let Some(value) = inline else {
        return CommandOutput::error(
            "game.material assign",
            "Pass path=<project-relative .rafmat> or asset={...} for an inline material.",
        );
    };
    let mut asset = match serde_json::from_value::<MaterialAsset>(value.clone()) {
        Ok(asset) => asset,
        Err(error) => {
            return CommandOutput::error(
                "game.material assign",
                format!("material asset is invalid: {error}"),
            )
        }
    };
    if let Err(error) = normalize_material_asset(&mut asset) {
        return CommandOutput::error("game.material assign", error);
    }
    if let Some(node) = ctx.scene.get_mut(id) {
        node.material = Some(MaterialRef::inline(asset.clone()));
    }
    with_resolution_output(id, None, &asset, MaterialResolutionSource::Inline, ctx)
}

fn save_material(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
    preview: bool,
) -> CommandOutput {
    let id = match material_target(command, ctx) {
        Ok(id) => id,
        Err(error) => return CommandOutput::error("game.material save", error),
    };
    let root = match material_project_root() {
        Ok(root) => root,
        Err(error) => return CommandOutput::error("game.material save", error),
    };
    let attached = ctx.scene.get(id).and_then(|node| node.material.clone());
    let asset = match command
        .structured_arg("asset")
        .or_else(|| command.structured_arg("material"))
    {
        Some(value) => match serde_json::from_value::<MaterialAsset>(value.clone()) {
            Ok(asset) => asset,
            Err(error) => {
                return CommandOutput::error(
                    "game.material save",
                    format!("material asset is invalid: {error}"),
                )
            }
        },
        None => match attached.as_ref() {
            Some(material) => material.asset.clone(),
            None => {
                return CommandOutput::error(
                    "game.material save",
                    "Attach a material or pass asset={...} before saving a document.",
                )
            }
        },
    };
    let reference = match material_string_arg(command, &["path", "document", "document_path"])
        .filter(|value| !value.trim().is_empty())
        .or_else(|| attached.and_then(|material| material.path))
    {
        Some(reference) => reference,
        None => {
            return CommandOutput::error(
                "game.material save",
                "A save destination is required: pass path=<project-relative .rafmat>.",
            )
        }
    };
    let create_only =
        material_bool_arg(command, "create_only") || material_bool_arg(command, "no_overwrite");
    let (path, asset) = match persist_material(&root, &reference, &asset, create_only, preview) {
        Ok(result) => result,
        Err(error) => return CommandOutput::error("game.material save", error),
    };
    if let Some(node) = ctx.scene.get_mut(id) {
        node.material = Some(MaterialRef {
            path: Some(path.clone()),
            asset: asset.clone(),
        });
    }
    with_resolution_output(
        id,
        Some(path),
        &asset,
        MaterialResolutionSource::Document,
        ctx,
    )
}

fn clear_material(command: &ParsedCommand, ctx: &mut GameCommandContext<'_>) -> CommandOutput {
    let id = match material_target(command, ctx) {
        Ok(id) => id,
        Err(error) => return CommandOutput::error("game.material clear", error),
    };
    let detach = material_bool_arg(command, "path_only") || material_bool_arg(command, "detach");
    let Some(node) = ctx.scene.get_mut(id) else {
        return CommandOutput::error("game.material clear", "Target not found.");
    };
    if detach {
        let Some(material) = node.material.as_mut() else {
            return CommandOutput::error("game.material clear", "No material is attached.");
        };
        material.path = None;
    } else {
        node.material = None;
    }
    select_ids(ctx, vec![id]);
    let node = ctx.scene.get(id).expect("valid target");
    CommandOutput::changed(
        format!("Material cleared {}", node.name),
        vec![format!(
            "material: {}",
            if detach {
                "inline snapshot (document detached)"
            } else {
                "removed"
            }
        )],
        serde_json::json!({
            "ok": true,
            "target": node.uuid.to_string(),
            "detached_document": detach,
            "material": node.material.as_ref().map(|material| serde_json::json!({
                "path": material.path,
                "asset": material.asset,
            })),
        }),
    )
}

fn set_material_texture(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
    preview: bool,
) -> CommandOutput {
    let id = match material_target(command, ctx) {
        Ok(id) => id,
        Err(error) => return CommandOutput::error("game.material texture", error),
    };
    let Some(slot_label) = material_string_arg(command, &["slot", "texture_slot"]) else {
        return CommandOutput::error(
            "game.material texture",
            "slot=base_color|metallic_roughness|normal|emissive|occlusion is required.",
        );
    };
    let Some(slot) = material_texture_slot_from_label(&slot_label) else {
        return CommandOutput::error(
            "game.material texture",
            format!("Unknown material texture slot '{slot_label}'."),
        );
    };
    let root = match material_project_root() {
        Ok(root) => root,
        Err(error) => return CommandOutput::error("game.material texture", error),
    };
    let reference = material_string_arg(command, &["path", "texture", "value"]);
    let Some(material) = ctx
        .scene
        .get_mut(id)
        .and_then(|node| node.material.as_mut())
    else {
        return CommandOutput::error(
            "game.material texture",
            "Attach a material before editing texture slots.",
        );
    };
    let source = match edit_texture_slot(&root, material, slot, reference.as_deref(), preview) {
        Ok(source) => source,
        Err(error) => return CommandOutput::error("game.material texture", error),
    };
    let path = material.path.clone();
    let asset = material.asset.clone();
    with_resolution_output(id, path, &asset, source, ctx)
}

fn material_f32_arg(command: &ParsedCommand, names: &[&str]) -> Result<Option<f32>, String> {
    match material_string_arg(command, names) {
        None => Ok(None),
        Some(raw) => raw
            .trim()
            .parse::<f32>()
            .map(Some)
            .map_err(|_| format!("Expected a numeric value for {}; got '{raw}'.", names[0])),
    }
}

fn parse_highlight_params(
    command: &ParsedCommand,
    base: &mut HighlightSettings,
) -> Result<(), String> {
    if command.structured_arg("highlight_enabled").is_some()
        || command.arg("highlight_enabled").is_some()
    {
        base.enabled = material_bool_arg(command, "highlight_enabled");
    } else if command.structured_arg("highlight").is_some() || command.arg("highlight").is_some() {
        base.enabled = material_bool_arg(command, "highlight");
    }
    if let Some(raw) = material_string_arg(command, &["highlight_color", "highlight_rgb"]) {
        let parts: Vec<&str> = raw.split(',').collect();
        if parts.len() != 3 {
            return Err("highlight_color must be r,g,b with values in 0..1.".to_string());
        }
        for (index, part) in parts.iter().enumerate() {
            base.color[index] = part
                .trim()
                .parse::<f32>()
                .map_err(|_| format!("highlight_color component '{part}' is not numeric."))?;
        }
    }
    if let Some(value) = material_f32_arg(command, &["highlight_intensity", "highlight_strength"])?
    {
        base.intensity = value;
    }
    if let Some(value) = material_f32_arg(command, &["highlight_pulse_speed", "highlight_pulse"])? {
        base.pulse_speed = value;
    }
    if let Some(raw) = material_string_arg(command, &["highlight_mode"]) {
        base.mode = HighlightMode::from_slug(&raw)
            .ok_or_else(|| format!("Unknown highlight mode '{raw}'; use emissive, rim or hull."))?;
    }
    base.validate()
}

fn parse_billboard_arg(
    command: &ParsedCommand,
    default: MaterialBillboardMode,
) -> Result<MaterialBillboardMode, String> {
    match material_string_arg(command, &["billboard_mode", "billboard"]) {
        None => Ok(default),
        Some(raw) => MaterialBillboardMode::from_slug(&raw).ok_or_else(|| {
            format!("Unknown billboard mode '{raw}'; use none, camera or camera_yaw.")
        }),
    }
}

fn parse_alpha_mode_arg(
    command: &ParsedCommand,
    detected: Option<bool>,
) -> Result<MaterialAlphaMode, String> {
    if let Some(raw) = material_string_arg(command, &["alpha_mode"]) {
        return match raw.trim().to_ascii_lowercase().as_str() {
            "opaque" => Ok(MaterialAlphaMode::Opaque),
            "mask" => Ok(MaterialAlphaMode::Mask),
            "blend" => Ok(MaterialAlphaMode::Blend),
            other => Err(format!(
                "Unknown alpha mode '{other}'; use opaque, mask or blend."
            )),
        };
    }
    Ok(if detected == Some(true) {
        // PNG color types 4/6 carry an alpha channel; Mask keeps the
        // silhouette without paying for straight-alpha sorting.
        MaterialAlphaMode::Mask
    } else {
        MaterialAlphaMode::Opaque
    })
}

/// Report whether a PNG header declares an alpha channel (color type 4/6).
///
/// Only the IHDR color-type byte is inspected; other formats report
/// None so callers fall back to opaque unless alpha_mode is explicit.
fn png_alpha_present(project_root: &Path, reference: &str) -> Option<bool> {
    let bytes = std::fs::read(project_root.join("assets").join(reference)).ok()?;
    if bytes.len() < 26 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    Some(matches!(bytes[25], 4 | 6))
}

fn create_material_from_texture(
    command: &ParsedCommand,
    _ctx: &mut GameCommandContext<'_>,
    preview: bool,
) -> CommandOutput {
    let root = match material_project_root() {
        Ok(root) => root,
        Err(error) => return CommandOutput::error("game.material create", error),
    };
    let Some(texture_raw) =
        material_string_arg(command, &["texture", "texture_path", "source", "image"])
    else {
        return CommandOutput::error(
            "game.material create",
            "texture=<project-relative image under assets/> is required.",
        );
    };
    let image = match validate_material_texture_for_slot(
        &root,
        MaterialTextureSlot::BaseColor,
        &texture_raw,
    ) {
        Ok(image) => image,
        Err(error) => return CommandOutput::error("game.material create", error),
    };
    let texture = image.path.clone();
    let alpha_detected = png_alpha_present(&root, &texture);
    let alpha_mode = match parse_alpha_mode_arg(command, alpha_detected) {
        Ok(mode) => mode,
        Err(error) => return CommandOutput::error("game.material create", error),
    };
    let stem = Path::new(&texture)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("material");
    let name = material_string_arg(command, &["name"])
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| stem.to_string());
    let mut asset = MaterialAsset::new(name);
    asset.base_color_texture = Some(texture.clone());
    asset.alpha_mode = alpha_mode;
    asset.double_sided = material_bool_arg(command, "double_sided");
    match parse_billboard_arg(command, MaterialBillboardMode::None) {
        Ok(mode) => asset.billboard_mode = mode,
        Err(error) => return CommandOutput::error("game.material create", error),
    }
    if let Err(error) = parse_highlight_params(command, &mut asset.highlight) {
        return CommandOutput::error("game.material create", error);
    }
    if let Err(error) = asset.validate() {
        return CommandOutput::error("game.material create", error);
    }
    let reference = material_string_arg(
        command,
        &["document", "document_path", "output", "destination", "path"],
    )
    .filter(|value| !value.trim().is_empty())
    .unwrap_or_else(|| format!("materials/{stem}.rafmat"));
    let create_only = !material_bool_arg(command, "overwrite");
    let (path, saved) = match persist_material(&root, &reference, &asset, create_only, preview) {
        Ok(result) => result,
        Err(error) => return CommandOutput::error("game.material create", error),
    };
    CommandOutput::changed(
        format!("Material created {path}"),
        vec![
            format!("texture: {texture}"),
            format!("alpha_mode: {}", saved.alpha_mode.gltf_label()),
            format!("billboard_mode: {}", saved.billboard_mode.slug()),
        ],
        serde_json::json!({
            "ok": true,
            "path": path,
            "texture": texture,
            "alpha_detected": alpha_detected,
            "asset": saved,
        }),
    )
}

fn create_sprite(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
    preview: bool,
) -> CommandOutput {
    let name = material_string_arg(command, &["name"])
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "Sprite".to_string());
    let width = match material_f32_arg(command, &["width", "w"]) {
        Ok(Some(value)) if value.is_finite() && value > 0.0 => value,
        Ok(Some(_)) => {
            return CommandOutput::error(
                "game.material sprite",
                "width must be finite and positive.",
            );
        }
        Ok(None) => 1.0,
        Err(error) => return CommandOutput::error("game.material sprite", error),
    };
    let height = match material_f32_arg(command, &["height", "h"]) {
        Ok(Some(value)) if value.is_finite() && value > 0.0 => value,
        Ok(Some(_)) => {
            return CommandOutput::error(
                "game.material sprite",
                "height must be finite and positive.",
            );
        }
        Ok(None) => 1.0,
        Err(error) => return CommandOutput::error("game.material sprite", error),
    };
    let axis = |names: &[&str]| -> Result<f64, String> {
        Ok(material_f32_arg(command, names)?.map_or(0.0, f64::from))
    };
    let (x, y, z) = match (axis(&["x"]), axis(&["y"]), axis(&["z"])) {
        (Ok(x), Ok(y), Ok(z)) if x.is_finite() && y.is_finite() && z.is_finite() => {
            (x as f32, y as f32, z as f32)
        }
        _ => {
            return CommandOutput::error(
                "game.material sprite",
                "position components x/y/z must be finite.",
            );
        }
    };
    let billboard = match parse_billboard_arg(command, MaterialBillboardMode::CameraYaw) {
        Ok(mode) => mode,
        Err(error) => return CommandOutput::error("game.material sprite", error),
    };
    let texture_raw = material_string_arg(command, &["texture", "texture_path", "source", "image"]);
    let document_raw = material_string_arg(
        command,
        &["document", "document_path", "output", "destination", "path"],
    )
    .filter(|value| !value.trim().is_empty());
    let mut asset = MaterialAsset::new(name.clone());
    asset.billboard_mode = billboard;
    asset.double_sided = true;
    let mut material_path: Option<String> = None;
    if let Err(error) = parse_highlight_params(command, &mut asset.highlight) {
        return CommandOutput::error("game.material sprite", error);
    }
    if let Err(error) = asset.validate() {
        return CommandOutput::error("game.material sprite", error);
    }
    if texture_raw.is_some() || document_raw.is_some() {
        let root = match material_project_root() {
            Ok(root) => root,
            Err(error) => return CommandOutput::error("game.material sprite", error),
        };
        let mut alpha_detected = None;
        if let Some(texture_ref) = texture_raw.as_deref() {
            match validate_material_texture_for_slot(
                &root,
                MaterialTextureSlot::BaseColor,
                texture_ref,
            ) {
                Ok(image) => {
                    alpha_detected = png_alpha_present(&root, &image.path);
                    asset.base_color_texture = Some(image.path);
                }
                Err(error) => return CommandOutput::error("game.material sprite", error),
            }
        }
        asset.alpha_mode = match parse_alpha_mode_arg(command, alpha_detected) {
            Ok(mode) => mode,
            Err(error) => return CommandOutput::error("game.material sprite", error),
        };
        if let Some(reference) = document_raw {
            let create_only = !material_bool_arg(command, "overwrite");
            match persist_material(&root, &reference, &asset, create_only, preview) {
                Ok((path, saved)) => {
                    material_path = Some(path);
                    asset = saved;
                }
                Err(error) => return CommandOutput::error("game.material sprite", error),
            }
        }
    }
    // Sphere2D is the camera-facing disc primitive. The billboard rotation
    // is composed around the node origin, so lifting the origin by half
    // the height puts the sprite pivot at bottom-center on the ground.
    let id = ctx
        .scene
        .add_root_with_primitive(&name, Primitive::Sphere2D);
    if let Some(node) = ctx.scene.get_mut(id) {
        node.position = glam::Vec3::new(x, y + height * 0.5, z);
        node.scale = glam::Vec3::new(width, height, 1.0);
        node.material = Some(match material_path {
            Some(path) => MaterialRef {
                path: Some(path),
                asset,
            },
            None => MaterialRef::inline(asset),
        });
    }
    select_ids(ctx, vec![id]);
    let node = ctx.scene.get(id).expect("created sprite");
    CommandOutput::changed(
        format!("Sprite created {}", node.name),
        vec![format!("billboard_mode: {}", billboard.slug())],
        serde_json::json!({
            "ok": true,
            "target": node.uuid.to_string(),
            "name": node.name,
            "position": [x, y, z],
            "material": node.material.as_ref().map(|material| serde_json::json!({
                "path": material.path,
                "asset": material.asset,
            })),
        }),
    )
}

/// Bounded .rafmat material document pipeline command.
pub(super) fn execute(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
    preview: bool,
) -> CommandOutput {
    let action_from_name = match command.name.as_str() {
        "material.create" => Some("create"),
        "material.assign" => Some("assign"),
        "sprite.create" => Some("sprite"),
        _ => None,
    };
    let Some(action) = material_string_arg(command, &["action", "op"])
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
        .or_else(|| action_from_name.map(str::to_string))
    else {
        return CommandOutput::error(
            "game.material",
            "action=load|assign|save|write|clear|texture|create|sprite is required.",
        );
    };
    match action.as_str() {
        "load" => assign_material(command, ctx, true),
        "assign" => assign_material(command, ctx, false),
        "save" | "write" => save_material(command, ctx, preview),
        "clear" | "remove" => clear_material(command, ctx),
        "texture" | "slot" => set_material_texture(command, ctx, preview),
        "create" | "create_from_texture" | "new" => create_material_from_texture(command, ctx, preview),
        "sprite" | "create_sprite" | "billboard" => create_sprite(command, ctx, preview),
        other => CommandOutput::error(
            "game.material",
            format!("Unknown material action '{other}'; use load, assign, save, write, clear, texture, create or sprite."),
        ),
    }
}

/// Normalizes a project asset reference to a path relative to `assets/`.
///
/// Authored values may include the `assets/` prefix. The renderer already
/// resolves all references from the project asset root, so keeping that prefix
/// would look for `assets/assets/...` and silently render the fallback.
pub(crate) fn normalize_asset_reference(value: &str) -> Result<String, String> {
    let mut normalized = value.trim().replace('\\', "/");
    while let Some(rest) = normalized.strip_prefix("./") {
        normalized = rest.to_string();
    }
    let mut components = normalized.split('/');
    if components
        .next()
        .is_some_and(|component| component.eq_ignore_ascii_case("assets"))
    {
        normalized = components.collect::<Vec<_>>().join("/");
    }
    if normalized.is_empty() {
        return Err("Asset path resolves to the assets root, not a file.".to_string());
    }
    Ok(normalized)
}

pub(super) fn validate_component_texture(
    value: &str,
    label: &str,
) -> Result<Option<String>, String> {
    let raw = value.trim().replace('\\', "/");
    if raw.is_empty() {
        return Ok(None);
    }
    let normalized = normalize_asset_reference(&raw)?;
    let normalized = validate_component_asset_path(
        &normalized,
        label,
        &["png", "jpg", "jpeg", "bmp", "tga", "webp"],
    )?;
    // Existence is checked only when a command dispatch is bound to a project;
    // previews and isolated command tests still validate the reference shape.
    if let Some(root) = super::world::active_project_root() {
        let path = root.join("assets").join(&normalized);
        if !path.is_file() {
            return Err(format!(
                "{label} texture '{value}' was not found under the project assets directory (resolved as assets/{normalized})."
            ));
        }
    }
    Ok(Some(normalized))
}

pub(super) fn validate_component_asset_path(
    value: &str,
    label: &str,
    extensions: &[&str],
) -> Result<String, String> {
    let normalized = value.trim().replace('\\', "/");
    if normalized.starts_with('/')
        || normalized.contains(':')
        || normalized
            .split('/')
            .any(|component| component.is_empty() || matches!(component, "." | ".."))
    {
        return Err(format!(
            "{label} path '{value}' must be project-relative without '.' or '..' components."
        ));
    }
    let extension = std::path::Path::new(&normalized)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
        .ok_or_else(|| format!("{label} path '{value}' requires a file extension."))?;
    if !extensions.iter().any(|allowed| *allowed == extension) {
        return Err(format!(
            "{label} path '{value}' has an unsupported extension; expected one of {}.",
            extensions.join(", ")
        ));
    }
    Ok(normalized)
}

pub(super) fn color_entity(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> CommandOutput {
    let Some(id) = resolve_target(command, ctx.scene, ctx.selection) else {
        return CommandOutput::error("Color entity", "Target not found.");
    };
    let color = match color_argument(command, NodeColor::rgb(255, 255, 255)) {
        Ok(Some(color)) => color,
        Ok(None) => {
            return CommandOutput::error(
                "Color entity",
                "A color value is required (for example color=#44AAFF).",
            )
        }
        Err(error) => return CommandOutput::error("Color entity", error),
    };
    if let Some(node) = ctx.scene.get_mut(id) {
        node.color = color;
    }
    select_ids(ctx, vec![id]);
    let node = ctx.scene.get(id).expect("valid node");
    CommandOutput::changed(
        format!("Color updated {}", node.name),
        node_detail_lines(id, node, ctx.scene),
        node_json(id, node, ctx.scene),
    )
}

pub(super) fn color_argument(
    command: &ParsedCommand,
    default: NodeColor,
) -> Result<Option<NodeColor>, String> {
    if let Some(value) = command
        .structured_arg("color")
        .or_else(|| command.structured_arg("color_rgba"))
    {
        return parse_color_value(value, "color").map(Some);
    }
    if let Some(raw) = command.arg("color").or_else(|| command.arg("color_rgba")) {
        return parse_color(raw).map(Some);
    }

    let has_channels = ["r", "g", "b", "a"]
        .iter()
        .any(|key| command.arg(key).is_some());
    if !has_channels {
        return Ok(None);
    }

    Ok(Some(NodeColor::rgba(
        parse_u8_component(command, "r", default.r)?,
        parse_u8_component(command, "g", default.g)?,
        parse_u8_component(command, "b", default.b)?,
        parse_u8_component(command, "a", default.a)?,
    )))
}

fn parse_u8_component(command: &ParsedCommand, key: &str, default: u8) -> Result<u8, String> {
    command
        .arg(key)
        .map(|raw| parse_u8_literal(raw, key))
        .unwrap_or(Ok(default))
}

fn parse_color(raw: &str) -> Result<NodeColor, String> {
    let raw = raw.trim();
    if let Some(hex) = raw.strip_prefix('#') {
        if hex.len() != 6 && hex.len() != 8 {
            return Err("color hex must use #RRGGBB or #RRGGBBAA.".to_string());
        }
        let r = u8::from_str_radix(&hex[0..2], 16)
            .map_err(|_| "color contains an invalid red channel.".to_string())?;
        let g = u8::from_str_radix(&hex[2..4], 16)
            .map_err(|_| "color contains an invalid green channel.".to_string())?;
        let b = u8::from_str_radix(&hex[4..6], 16)
            .map_err(|_| "color contains an invalid blue channel.".to_string())?;
        let a = if hex.len() == 8 {
            u8::from_str_radix(&hex[6..8], 16)
                .map_err(|_| "color contains an invalid alpha channel.".to_string())?
        } else {
            255
        };
        return Ok(NodeColor::rgba(r, g, b, a));
    }

    if raw.starts_with('[') || raw.starts_with('{') || raw.starts_with('"') {
        let value = parse_json_argument(raw, "color")?;
        return parse_color_value(&value, "color");
    }

    let parts = raw.split(',').map(str::trim).collect::<Vec<_>>();
    if parts.len() != 3 && parts.len() != 4 {
        return Err(
            "color must be #RRGGBB, #RRGGBBAA, or 3/4 comma-separated channels.".to_string(),
        );
    }
    let r = parse_u8_literal(parts[0], "color.r")?;
    let g = parse_u8_literal(parts[1], "color.g")?;
    let b = parse_u8_literal(parts[2], "color.b")?;
    let a = if parts.len() == 4 {
        parse_u8_literal(parts[3], "color.a")?
    } else {
        255
    };
    Ok(NodeColor::rgba(r, g, b, a))
}

fn parse_color_value(value: &Value, label: &str) -> Result<NodeColor, String> {
    match value {
        Value::Array(values) if values.len() == 3 || values.len() == 4 => {
            let r = parse_json_u8(&values[0], &format!("{label}[0]"))?;
            let g = parse_json_u8(&values[1], &format!("{label}[1]"))?;
            let b = parse_json_u8(&values[2], &format!("{label}[2]"))?;
            let a = values
                .get(3)
                .map(|value| parse_json_u8(value, &format!("{label}[3]")))
                .transpose()?
                .unwrap_or(255);
            Ok(NodeColor::rgba(r, g, b, a))
        }
        Value::Array(_) => Err(format!("{label} must contain 3 or 4 channels.")),
        Value::Object(object) => {
            if let Some(values) = object
                .get("values")
                .or_else(|| object.get("channels"))
                .or_else(|| object.get("items"))
            {
                return parse_color_value(values, label);
            }
            Ok(NodeColor::rgba(
                parse_json_object_u8(object, "r", &format!("{label}.r"))?,
                parse_json_object_u8(object, "g", &format!("{label}.g"))?,
                parse_json_object_u8(object, "b", &format!("{label}.b"))?,
                object
                    .get("a")
                    .map(|value| parse_json_u8(value, &format!("{label}.a")))
                    .transpose()?
                    .unwrap_or(255),
            ))
        }
        Value::String(raw) => parse_color(raw),
        _ => Err(format!(
            "{label} must be a color array, object, or literal."
        )),
    }
}

fn parse_json_u8(value: &Value, label: &str) -> Result<u8, String> {
    match value {
        Value::Number(number) => number
            .as_u64()
            .and_then(|value| u8::try_from(value).ok())
            .ok_or_else(|| format!("{label} must be an integer from 0 to 255.")),
        Value::String(raw) => parse_u8_literal(raw, label),
        _ => Err(format!("{label} must be an integer from 0 to 255.")),
    }
}

fn parse_json_object_u8(
    object: &serde_json::Map<String, Value>,
    key: &str,
    label: &str,
) -> Result<u8, String> {
    object
        .get(key)
        .ok_or_else(|| format!("{label} is required."))
        .and_then(|value| parse_json_u8(value, label))
}

fn parse_u8_literal(raw: &str, label: &str) -> Result<u8, String> {
    raw.trim()
        .parse::<u8>()
        .map_err(|_| format!("{label} must be an integer from 0 to 255."))
}

#[cfg(test)]
mod tests {
    use super::super::test_support::parsed_command;
    use super::*;
    use crate::commands::output::CommandLevel;

    fn temp_project() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "raf-material-doc-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(root.join("assets/materials")).unwrap();
        std::fs::create_dir_all(root.join("assets/textures")).unwrap();
        root
    }

    fn write_png(root: &Path, relative: &str) {
        let path = root.join("assets").join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 120, 60, 255]))
            .save(&path)
            .unwrap();
    }

    fn run_material(
        root: &Path,
        scene: &mut SceneGraph,
        target: SceneNodeId,
        command: ParsedCommand,
    ) -> CommandOutput {
        let _guard = crate::commands::game::bind_project_root(Some(root.to_path_buf()));
        let mut selection = SceneSelectionState {
            selected_node: Some(target),
            selected_nodes: vec![target],
        };
        let mut viewport = HeadlessGameViewportPort::default();
        let mut context = GameCommandContext {
            scene,
            selection: &mut selection,
            viewport: &mut viewport,
        };
        crate::commands::game::execute("game.material", &command, &mut context)
    }

    #[test]
    fn sprite_preview_keeps_document_unwritten_and_commit_preserves_highlight() {
        let root = temp_project();
        let _guard = bind_project_root(Some(root.clone()));
        let command = parsed_command(
            "sprite.create",
            serde_json::json!({
                "path": "materials/sign.rafmat",
                "highlight_enabled": true, "highlight_mode": "rim",
                "highlight_intensity": 0.75
            }),
        );
        for preview in [true, false] {
            let mut scene = SceneGraph::new();
            let mut selection = SceneSelectionState::default();
            let mut viewport = HeadlessGameViewportPort::default();
            let mut ctx = GameCommandContext {
                scene: &mut scene,
                selection: &mut selection,
                viewport: &mut viewport,
            };
            let output = execute_with_mode("sprite.create", &command, &mut ctx, preview);
            assert!(output.changed);
            assert_eq!(root.join("assets/materials/sign.rafmat").exists(), !preview);
        }
        let asset = load_material_document(&root, "materials/sign.rafmat")
            .unwrap()
            .asset;
        assert!(asset.highlight.enabled);
        assert_eq!(asset.highlight.mode, HighlightMode::Rim);
        assert_eq!(asset.highlight.intensity, 0.75);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn material_command_loads_document_and_document_path_wins_over_inline_snapshot() {
        let root = temp_project();
        let document = MaterialDocument::new(MaterialAsset {
            metallic: 0.9,
            roughness: 0.1,
            ..MaterialAsset::default()
        });
        save_material_document(&root, "materials/steel.rafmat", &document).unwrap();

        let mut scene = SceneGraph::new();
        let node = scene.add_root_with_primitive("Coated", Primitive::Cube);
        scene.get_mut(node).unwrap().material = Some(MaterialRef::inline(MaterialAsset {
            metallic: 0.1,
            roughness: 0.8,
            ..MaterialAsset::default()
        }));

        let output = run_material(
            &root,
            &mut scene,
            node,
            parsed_command(
                "game.material",
                serde_json::json!({
                    "action": "load",
                    "path": "assets/materials/steel.rafmat"
                }),
            ),
        );

        assert_eq!(output.level, CommandLevel::Info);
        assert!(output.changed);
        assert_eq!(output.json["source"], "document");
        assert_eq!(output.json["path"], "materials/steel.rafmat");
        assert!(
            (output.json["summary"]["metallic"]
                .as_f64()
                .expect("metallic summary is numeric")
                - 0.9)
                .abs()
                < 1e-5
        );
        let material = scene.get(node).unwrap().material.as_ref().unwrap();
        assert_eq!(material.path.as_deref(), Some("materials/steel.rafmat"));
        assert_eq!(material.asset.metallic, 0.9);
        assert_eq!(material.asset.roughness, 0.1);

        let before = scene.get(node).unwrap().material.clone();
        let output = run_material(
            &root,
            &mut scene,
            node,
            parsed_command(
                "game.material",
                serde_json::json!({
                    "action": "load",
                    "path": "../escape.rafmat"
                }),
            ),
        );
        assert_eq!(output.level, CommandLevel::Error);
        assert_eq!(scene.get(node).unwrap().material, before);

        let output = run_material(
            &root,
            &mut scene,
            node,
            parsed_command(
                "game.material",
                serde_json::json!({
                    "action": "load",
                    "path": "C:/absolute/steel.rafmat"
                }),
            ),
        );
        assert_eq!(output.level, CommandLevel::Error);
        assert_eq!(scene.get(node).unwrap().material, before);

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn material_command_saves_documents_atomically_and_clears_the_slot() {
        let root = temp_project();
        let mut scene = SceneGraph::new();
        let node = scene.add_root_with_primitive("Coated", Primitive::Cube);
        scene.get_mut(node).unwrap().material = Some(MaterialRef::inline(MaterialAsset {
            metallic: 0.42,
            roughness: 0.58,
            ..MaterialAsset::default()
        }));

        let output = run_material(
            &root,
            &mut scene,
            node,
            parsed_command(
                "game.material",
                serde_json::json!({"action": "save", "path": "../escape.rafmat"}),
            ),
        );
        assert_eq!(output.level, CommandLevel::Error);
        assert!(!root.join("escape.rafmat").exists());

        let output = run_material(
            &root,
            &mut scene,
            node,
            parsed_command(
                "game.material",
                serde_json::json!({
                    "action": "save",
                    "path": "materials/coated.rafmat",
                    "create_only": true
                }),
            ),
        );
        assert_eq!(output.level, CommandLevel::Info);
        assert!(output.changed);
        let saved_path = root.join("assets/materials/coated.rafmat");
        assert!(saved_path.is_file());
        let saved = load_material_document(&root, "materials/coated.rafmat").unwrap();
        assert_eq!(saved.asset.metallic, 0.42);
        assert_eq!(saved.asset.roughness, 0.58);
        assert!(saved.asset.content_hash.is_some());
        assert_eq!(
            scene
                .get(node)
                .unwrap()
                .material
                .as_ref()
                .unwrap()
                .path
                .as_deref(),
            Some("materials/coated.rafmat")
        );

        let output = run_material(
            &root,
            &mut scene,
            node,
            parsed_command(
                "game.material",
                serde_json::json!({"action": "save", "path": "materials/coated.rafmat", "create_only": true}),
            ),
        );
        assert_eq!(output.level, CommandLevel::Error);
        assert!(output.lines[0].contains("already exists"));

        let output = run_material(
            &root,
            &mut scene,
            node,
            parsed_command(
                "game.material",
                serde_json::json!({"action": "clear", "path_only": true}),
            ),
        );
        assert_eq!(output.level, CommandLevel::Info);
        let material = scene.get(node).unwrap().material.as_ref().unwrap();
        assert!(material.path.is_none());
        assert_eq!(material.asset.metallic, 0.42);

        let output = run_material(
            &root,
            &mut scene,
            node,
            parsed_command("game.material", serde_json::json!({"action": "clear"})),
        );
        assert_eq!(output.level, CommandLevel::Info);
        assert!(scene.get(node).unwrap().material.is_none());

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn material_texture_slots_set_and_clear_inline_and_document_materials() {
        let root = temp_project();
        write_png(&root, "textures/wall.png");
        write_png(&root, "textures/detail.png");

        let mut scene = SceneGraph::new();
        let inline = scene.add_root_with_primitive("Inline", Primitive::Cube);
        scene.get_mut(inline).unwrap().material =
            Some(MaterialRef::inline(MaterialAsset::default()));

        let output = run_material(
            &root,
            &mut scene,
            inline,
            parsed_command(
                "game.material",
                serde_json::json!({
                    "action": "texture",
                    "slot": "base_color",
                    "path": "assets/textures/wall.png"
                }),
            ),
        );
        assert_eq!(output.level, CommandLevel::Info);
        assert_eq!(output.json["source"], "inline");
        assert_eq!(
            scene
                .get(inline)
                .unwrap()
                .material
                .as_ref()
                .unwrap()
                .asset
                .base_color_texture
                .as_deref(),
            Some("textures/wall.png")
        );

        let output = run_material(
            &root,
            &mut scene,
            inline,
            parsed_command(
                "game.material",
                serde_json::json!({
                    "action": "texture",
                    "slot": "base_color",
                    "path": ""
                }),
            ),
        );
        assert_eq!(output.level, CommandLevel::Info);
        assert!(scene
            .get(inline)
            .unwrap()
            .material
            .as_ref()
            .unwrap()
            .asset
            .base_color_texture
            .is_none());

        let document = MaterialDocument::new(MaterialAsset::default());
        save_material_document(&root, "materials/detail.rafmat", &document).unwrap();
        let document_node = scene.add_root_with_primitive("Document", Primitive::Cube);
        scene.get_mut(document_node).unwrap().material =
            Some(MaterialRef::at_path("materials/detail.rafmat"));

        let output = run_material(
            &root,
            &mut scene,
            document_node,
            parsed_command(
                "game.material",
                serde_json::json!({
                    "action": "texture",
                    "slot": "normal",
                    "path": "textures/detail.png"
                }),
            ),
        );
        assert_eq!(output.level, CommandLevel::Info);
        assert_eq!(output.json["source"], "document");
        let saved = load_material_document(&root, "materials/detail.rafmat").unwrap();
        assert_eq!(
            saved.asset.normal_texture.as_deref(),
            Some("textures/detail.png")
        );
        assert_eq!(
            scene
                .get(document_node)
                .unwrap()
                .material
                .as_ref()
                .unwrap()
                .asset
                .normal_texture
                .as_deref(),
            Some("textures/detail.png")
        );

        let output = run_material(
            &root,
            &mut scene,
            document_node,
            parsed_command(
                "game.material",
                serde_json::json!({"action": "texture", "slot": "normal", "path": ""}),
            ),
        );
        assert_eq!(output.level, CommandLevel::Info);
        let saved = load_material_document(&root, "materials/detail.rafmat").unwrap();
        assert!(saved.asset.normal_texture.is_none());

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn material_command_assign_accepts_an_inline_asset() {
        let root = temp_project();
        let mut scene = SceneGraph::new();
        let node = scene.add_root_with_primitive("Inline", Primitive::Cube);

        let output = run_material(
            &root,
            &mut scene,
            node,
            parsed_command(
                "game.material",
                serde_json::json!({
                    "action": "assign",
                    "asset": {
                        "name": "Assigned",
                        "metallic": 0.25,
                        "roughness": 0.75,
                        "alpha_mode": "mask"
                    }
                }),
            ),
        );
        assert_eq!(output.level, CommandLevel::Info);
        assert_eq!(output.json["source"], "inline");
        let material = scene.get(node).unwrap().material.as_ref().unwrap();
        assert!(material.path.is_none());
        assert_eq!(material.asset.name, "Assigned");
        assert_eq!(material.asset.metallic, 0.25);
        assert_eq!(material.asset.roughness, 0.75);
        assert_eq!(
            material.asset.alpha_mode,
            raf_core::scene::MaterialAlphaMode::Mask
        );

        let output = run_material(
            &root,
            &mut scene,
            node,
            parsed_command(
                "game.material",
                serde_json::json!({"action": "assign", "asset": {"metallic": 2.0}}),
            ),
        );
        assert_eq!(output.level, CommandLevel::Error);
        assert_eq!(
            scene
                .get(node)
                .unwrap()
                .material
                .as_ref()
                .unwrap()
                .asset
                .metallic,
            0.25
        );

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn material_document_locales_are_valid_json_with_required_keys() {
        const KEYS: &[&str] = &[
            "app.material_document",
            "app.material_document_file",
            "app.material_document_none",
            "app.material_document_path",
            "app.material_document_hint",
            "app.material_document_error_hint",
            "app.material_source",
            "app.material_source_inline",
            "app.material_source_document",
            "app.material_source_inline_fallback",
            "app.material_load",
            "app.material_save_as",
            "app.material_detach_document",
            "app.material_preview",
            "app.material_albedo",
            "app.material_textures",
            "app.material_texture_base_color",
            "app.material_texture_metallic_roughness",
            "app.material_texture_normal",
            "app.material_texture_emissive",
            "app.material_texture_occlusion",
            "app.material_texture_embedded_hint",
            "runtime.invalid_material_document",
            "commands.game_material.desc",
            "commands.param.material_document",
        ];
        for source in [
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../raf_core/locales/en.json"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../raf_core/locales/es.json"
            )),
        ] {
            let locale: Value = serde_json::from_str(source).expect("locale file must stay valid");
            for key in KEYS {
                assert!(
                    locale.get(*key).and_then(Value::as_str).is_some(),
                    "locale is missing string key {key}"
                );
            }
        }
        let catalog: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/commands/catalog.json"
        )))
        .expect("command catalog must stay valid");
        assert!(catalog["commands"]
            .as_array()
            .is_some_and(|commands| commands
                .iter()
                .any(|command| command["name"] == "game.material")));
    }

    #[test]
    fn agent_harness_texture_asset_prefix_is_normalized_once_and_must_exist() {
        let root =
            std::env::temp_dir().join(format!("raf-texture-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(root.join("assets/generated")).unwrap();
        std::fs::write(root.join("assets/generated/wall.png"), b"png").unwrap();
        let _guard = crate::commands::game::bind_project_root(Some(root.clone()));

        assert_eq!(
            validate_component_texture("assets/generated/wall.png", "surface")
                .unwrap()
                .as_deref(),
            Some("generated/wall.png")
        );
        assert_eq!(
            validate_component_texture("./generated/wall.png", "surface")
                .unwrap()
                .as_deref(),
            Some("generated/wall.png")
        );
        let missing = validate_component_texture("assets/generated/missing.png", "surface")
            .expect_err("missing textures must not be accepted");
        assert!(missing.contains("was not found"));
        let double_prefix =
            validate_component_texture("assets/assets/generated/wall.png", "surface")
                .expect_err("a double prefix must not resolve from assets/assets");
        assert!(double_prefix.contains("was not found"));
        let _ = std::fs::remove_dir_all(root);
    }
}
