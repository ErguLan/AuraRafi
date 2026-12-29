//! Shared command path for project billboard documents and scene instances.
use std::path::{Path, PathBuf};

use raf_assets::billboard_asset::{
    create_billboard_document, load_billboard_document, normalize_billboard_asset,
    normalize_billboard_document_reference, save_billboard_document, BillboardDocument,
};

use raf_assets::material_document::{validate_material_texture_for_slot, MaterialTextureSlot};
use raf_core::scene::billboard::{
    BillboardAsset, BillboardComponent, BILLBOARD_STARTER_TEXTURE, MAX_BILLBOARD_SIZE_METERS,
};
use raf_core::scene::MaterialBillboardMode;
use serde_json::{json, Value};

use super::query::{
    json_kind, parse_json_argument, resolve_target, resolve_text_target, select_ids,
};
use super::*;

fn string_arg(command: &ParsedCommand, names: &[&str]) -> Option<String> {
    for name in names {
        if let Some(value) = command.structured_arg(name) {
            match value {
                Value::String(raw) => return Some(raw.clone()),
                Value::Number(number) => return Some(number.to_string()),
                Value::Bool(value) => return Some(value.to_string()),
                _ => {}
            }
        }
        if let Some(raw) = command.arg(name) {
            return Some(raw.to_string());
        }
    }
    None
}

fn bool_arg(command: &ParsedCommand, name: &str) -> Option<bool> {
    if let Some(value) = command.structured_arg(name) {
        return match value {
            Value::Bool(value) => Some(*value),
            Value::String(raw) => parse_bool(raw),
            Value::Number(number) => number.as_u64().map(|value| value != 0),
            _ => None,
        };
    }
    command.arg(name).and_then(parse_bool)
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn f32_arg(command: &ParsedCommand, names: &[&str]) -> Result<Option<f32>, String> {
    match string_arg(command, names) {
        None => Ok(None),
        Some(raw) => raw
            .trim()
            .parse::<f32>()
            .map(Some)
            .map_err(|_| format!("Expected a numeric value for {}; got '{raw}'.", names[0])),
    }
}

fn split_numbers(raw: &str) -> Vec<&str> {
    raw.trim()
        .trim_start_matches(['[', '('])
        .trim_end_matches([']', ')'])
        .split([',', ' ', ';'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect()
}

fn vec2_arg(command: &ParsedCommand, name: &str) -> Result<Option<[f32; 2]>, String> {
    if let Some(value) = command.structured_arg(name) {
        if value.is_null() {
            return Ok(None);
        }
        if let Value::String(raw) = value {
            return parse_vec2_text(raw).map(Some);
        }
        let values: [f32; 2] = serde_json::from_value(value.clone())
            .map_err(|_| format!("{name} must be two numbers [x, y]."))?;
        return Ok(Some(values));
    }
    command.arg(name).map(parse_vec2_text).transpose()
}

fn parse_vec2_text(raw: &str) -> Result<[f32; 2], String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "center" | "centre" => return Ok([0.5, 0.5]),
        "base" | "bottom" => return Ok([0.5, 0.0]),
        "top" => return Ok([0.5, 1.0]),
        "left" => return Ok([0.0, 0.5]),
        "right" => return Ok([1.0, 0.5]),
        _ => {}
    }
    let parts = split_numbers(raw);
    if parts.len() != 2 {
        return Err("Expected two comma-separated numbers.".to_string());
    }
    let parsed = parts
        .iter()
        .map(|part| {
            part.parse::<f32>()
                .map_err(|_| format!("'{part}' is not numeric."))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok([parsed[0], parsed[1]])
}

fn vec4_arg(command: &ParsedCommand, name: &str) -> Result<Option<[f32; 4]>, String> {
    if let Some(value) = command.structured_arg(name) {
        if value.is_null() {
            return Ok(None);
        }
        if let Value::String(raw) = value {
            return parse_vec4_text(raw).map(Some);
        }
        let values: [f32; 4] = serde_json::from_value(value.clone())
            .map_err(|_| format!("{name} must be four numbers [r, g, b, a]."))?;
        return Ok(Some(values));
    }
    command.arg(name).map(parse_vec4_text).transpose()
}

fn parse_vec4_text(raw: &str) -> Result<[f32; 4], String> {
    let parts = split_numbers(raw);
    if parts.len() != 4 {
        return Err("Expected four comma-separated numbers.".to_string());
    }
    let parsed = parts
        .iter()
        .map(|part| {
            part.parse::<f32>()
                .map_err(|_| format!("'{part}' is not numeric."))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok([parsed[0], parsed[1], parsed[2], parsed[3]])
}

fn facing_arg(
    command: &ParsedCommand,
    default: MaterialBillboardMode,
) -> Result<MaterialBillboardMode, String> {
    match string_arg(command, &["facing", "billboard_mode", "billboard"]) {
        None => Ok(default),
        Some(raw) => match MaterialBillboardMode::from_slug(&raw) {
            Some(MaterialBillboardMode::Camera) => Ok(MaterialBillboardMode::Camera),
            Some(MaterialBillboardMode::CameraYaw) => Ok(MaterialBillboardMode::CameraYaw),
            _ => Err(format!(
                "Unknown billboard facing '{raw}'; use camera or camera_yaw."
            )),
        },
    }
}

fn alpha_mode_arg(
    command: &ParsedCommand,
) -> Result<Option<raf_core::scene::MaterialAlphaMode>, String> {
    let Some(raw) = string_arg(command, &["alpha_mode"]) else {
        return Ok(None);
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "opaque" => Ok(Some(raf_core::scene::MaterialAlphaMode::Opaque)),
        "mask" => Ok(Some(raf_core::scene::MaterialAlphaMode::Mask)),
        "blend" => Ok(Some(raf_core::scene::MaterialAlphaMode::Blend)),
        other => Err(format!(
            "Unknown alpha mode '{other}'; use opaque, mask or blend."
        )),
    }
}

fn project_root() -> Result<PathBuf, String> {
    world::active_project_root().ok_or_else(|| {
        "billboard requires an active project so .rafbillboard documents stay project-relative."
            .to_string()
    })
}

fn save_billboard_for_node(
    project_root: &Path,
    reference: &str,
    asset: &BillboardAsset,
    create_only: bool,
) -> Result<(String, BillboardAsset), String> {
    let normalized = normalize_billboard_document_reference(reference)?;
    let mut document = BillboardDocument::new(asset.clone());
    if !create_only {
        if let Ok(existing) = load_billboard_document(project_root, &normalized) {
            document.metadata = existing.metadata;
        }
    }
    let saved = if create_only {
        create_billboard_document(project_root, &normalized, &document)?
    } else {
        save_billboard_document(project_root, &normalized, &document)?
    };
    Ok((normalized, saved.asset))
}

/// Parse a BillboardComponent JSON value for Inspector commits.
pub(crate) fn parse_billboard_component(
    value: &Value,
    label: &str,
) -> Result<Option<BillboardComponent>, String> {
    match value {
        Value::Null => Ok(None),
        Value::Object(_) => {
            let mut component = serde_json::from_value::<BillboardComponent>(value.clone())
                .map_err(|error| format!("{label}.billboard is invalid: {error}"))?;
            component.asset = normalize_billboard_document_reference(&component.asset)
                .map_err(|error| format!("{label}.billboard.asset is invalid: {error}"))?;
            component
                .validate()
                .map_err(|error| format!("{label}.billboard is invalid: {error}"))?;
            Ok(Some(component))
        }
        other => Err(format!(
            "{label}.billboard must be a BillboardComponent object or null; received {}.",
            json_kind(other)
        )),
    }
}

fn parse_size(command: &ParsedCommand, current: [f32; 2]) -> Result<[f32; 2], String> {
    let size = vec2_arg(command, "size")?;
    let width = f32_arg(command, &["width", "w"])?;
    let height = f32_arg(command, &["height", "h"])?;
    if size.is_some() && (width.is_some() || height.is_some()) {
        return Err("Pass size or width/height, not both.".to_string());
    }
    let mut out = current;
    if let Some(size) = size {
        out = size;
    } else {
        if let Some(width) = width {
            out[0] = width;
        }
        if let Some(height) = height {
            out[1] = height;
        }
    }
    if out
        .iter()
        .any(|value| !value.is_finite() || *value <= 0.0 || *value > MAX_BILLBOARD_SIZE_METERS)
    {
        return Err(format!(
            "Billboard size must be finite and within 0..{MAX_BILLBOARD_SIZE_METERS} metres."
        ));
    }
    Ok(out)
}

fn apply_asset_patch(
    command: &ParsedCommand,
    asset: &mut BillboardAsset,
    root: &Path,
) -> Result<(), String> {
    if let Some(name) = string_arg(command, &["name"]).filter(|value| !value.trim().is_empty()) {
        asset.name = name.trim().to_string();
    }
    if let Some(texture) = string_arg(command, &["texture", "texture_path", "source", "image"])
        .filter(|value| !value.trim().is_empty())
    {
        let image =
            validate_material_texture_for_slot(root, MaterialTextureSlot::BaseColor, &texture)?;
        asset.texture = image.path;
    }
    if string_arg(command, &["facing", "billboard_mode", "billboard"]).is_some() {
        asset.facing = facing_arg(command, asset.facing)?;
    }
    asset.size = parse_size(command, asset.size)?;
    if let Some(pivot) = vec2_arg(command, "pivot")? {
        asset.pivot = pivot;
    }
    if let Some(tint) = vec4_arg(command, "tint")? {
        asset.tint = tint;
    }
    if let Some(alpha_mode) = alpha_mode_arg(command)? {
        asset.alpha_mode = alpha_mode;
    }
    if let Some(cutoff) = f32_arg(command, &["alpha_cutoff"])? {
        asset.alpha_cutoff = cutoff;
    }
    if let Some(double_sided) = bool_arg(command, "double_sided") {
        asset.double_sided = double_sided;
    }
    if let Some(lit) = bool_arg(command, "lit") {
        asset.lit = lit;
    }
    if let Some(flip_x) = bool_arg(command, "flip_x") {
        asset.flip_x = flip_x;
    }
    if let Some(flip_y) = bool_arg(command, "flip_y") {
        asset.flip_y = flip_y;
    }
    if let Some(columns) = f32_arg(command, &["atlas_columns", "columns"])? {
        asset.atlas_columns = columns.round().clamp(1.0, 64.0) as u32;
    }
    if let Some(rows) = f32_arg(command, &["atlas_rows", "rows"])? {
        asset.atlas_rows = rows.round().clamp(1.0, 64.0) as u32;
    }
    if let Some(fps) = f32_arg(command, &["atlas_fps", "fps"])? {
        asset.atlas_fps = fps;
    }
    if let Some(atlas_loop) = bool_arg(command, "atlas_loop") {
        asset.atlas_loop = atlas_loop;
    }
    if let Some(frame) = f32_arg(command, &["atlas_frame"])? {
        asset.atlas_frame = frame.round().max(0.0) as u32;
    }
    if let Some(layer) = f32_arg(command, &["sorting_layer"])? {
        asset.sorting_layer = layer.round() as i32;
    }
    if let Some(order) = f32_arg(command, &["sorting_order"])? {
        asset.sorting_order = order.round() as i32;
    }
    if let Some(depth_test) = bool_arg(command, "depth_test") {
        asset.depth_test = depth_test;
    }
    if let Some(depth_write) = bool_arg(command, "depth_write") {
        asset.depth_write = depth_write;
    }
    if let Some(casts_shadows) = bool_arg(command, "casts_shadows") {
        asset.casts_shadows = casts_shadows;
    }
    Ok(())
}

fn sync_billboard_instances(scene: &mut SceneGraph, normalized: &str, asset: &BillboardAsset) {
    let ids: Vec<SceneNodeId> = scene
        .iter()
        .filter(|(_, node)| {
            node.billboard.as_ref().is_some_and(|component| {
                normalize_billboard_document_reference(&component.asset)
                    .is_ok_and(|path| path == normalized)
            })
        })
        .map(|(id, _)| id)
        .collect();
    for id in ids {
        if let Some(component) = scene.get_mut(id).and_then(|node| node.billboard.as_mut()) {
            component.asset = normalized.to_string();
            component.snapshot = asset.clone();
        }
    }
}

fn create_billboard(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
    preview: bool,
) -> Result<CommandOutput, String> {
    let root = project_root()?;
    let name = string_arg(command, &["name"])
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "name is required for billboard.create.".to_string())?;
    let mut asset = BillboardAsset::new(name.clone());
    apply_asset_patch(command, &mut asset, &root)?;
    if string_arg(command, &["texture", "texture_path", "source", "image"])
        .filter(|value| !value.trim().is_empty())
        .is_none()
    {
        if !preview {
            crate::billboard_assets::ensure_starter_texture(&root)?;
        }
        asset.texture = BILLBOARD_STARTER_TEXTURE.to_string();
    }
    let stem = crate::billboard_assets::sanitize_stem(&name)?;
    let reference = string_arg(
        command,
        &["document", "document_path", "output", "destination", "path"],
    )
    .filter(|value| !value.trim().is_empty())
    .unwrap_or_else(|| format!("billboards/{stem}.rafbillboard"));
    let normalized = normalize_billboard_document_reference(&reference)?;
    let overwrite = bool_arg(command, "overwrite").unwrap_or(false);
    let saved = if preview {
        if !overwrite && root.join("assets").join(&normalized).exists() {
            return Err(format!("Billboard already exists: {normalized}"));
        }
        normalize_billboard_asset(&mut asset)?;
        asset
    } else {
        let saved = save_billboard_for_node(&root, &normalized, &asset, !overwrite)?.1;
        if overwrite {
            sync_billboard_instances(ctx.scene, &normalized, &saved);
        }
        saved
    };
    Ok(CommandOutput::changed(
        format!("Billboard created {normalized}"),
        vec![
            format!("texture: {}", saved.texture),
            format!("facing: {}", saved.facing.slug()),
            format!("size: [{:.3}, {:.3}]", saved.size[0], saved.size[1]),
        ],
        json!({
            "ok": true,
            "path": normalized,
            "asset": saved,
            "preview": preview,
        }),
    ))
}

fn update_billboard(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
    preview: bool,
) -> Result<CommandOutput, String> {
    let root = project_root()?;
    let reference = string_arg(command, &["asset", "path", "document", "file"])
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "asset=<project-relative .rafbillboard> is required.".to_string())?;
    let normalized = normalize_billboard_document_reference(&reference)?;
    let existing = load_billboard_document(&root, &normalized)?;
    let mut asset = if let Some(definition) = command.structured_arg("definition") {
        serde_json::from_value::<BillboardAsset>(definition.clone())
            .map_err(|error| format!("invalid billboard definition: {error}"))?
    } else if let Some(raw) = command.arg("definition") {
        let value: Value = parse_json_argument(raw, "billboard.definition")?;
        serde_json::from_value::<BillboardAsset>(value)
            .map_err(|error| format!("invalid billboard definition: {error}"))?
    } else {
        existing.asset.clone()
    };
    apply_asset_patch(command, &mut asset, &root)?;
    normalize_billboard_asset(&mut asset)?;
    let saved = if preview {
        asset
    } else {
        let mut document = existing;
        document.asset = asset;
        let saved = save_billboard_document(&root, &normalized, &document)?.asset;
        sync_billboard_instances(ctx.scene, &normalized, &saved);
        saved
    };
    Ok(CommandOutput::changed(
        format!("Billboard updated {normalized}"),
        vec![
            format!("texture: {}", saved.texture),
            format!("facing: {}", saved.facing.slug()),
            format!("size: [{:.3}, {:.3}]", saved.size[0], saved.size[1]),
        ],
        json!({
            "ok": true,
            "asset_path": normalized,
            "asset": saved,
            "preview": preview,
        }),
    ))
}

fn attach_billboard(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
    preview: bool,
) -> Result<CommandOutput, String> {
    let root = project_root()?;
    let reference = string_arg(command, &["asset", "path", "file"])
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "asset=<project-relative .rafbillboard> is required.".to_string())?;
    let normalized = normalize_billboard_document_reference(&reference)?;
    let document = load_billboard_document(&root, &normalized)?;
    let resolve = |key: &str| {
        string_arg(command, &[key])
            .map(|target| {
                resolve_text_target(&target, ctx.scene)
                    .ok_or_else(|| format!("Invalid {key}: {target}"))
            })
            .transpose()
    };
    let target = resolve("target")?;
    let parent = resolve("parent")?;
    if target.is_some() && parent.is_some() {
        return Err("parent only applies to new billboard instances.".to_string());
    }
    let mut component = target
        .and_then(|id| ctx.scene.get(id)?.billboard.clone())
        .unwrap_or_else(|| {
            BillboardComponent::resolved(normalized.clone(), document.asset.clone())
        });
    component.asset = normalized.clone();
    component.snapshot = document.asset.clone();
    if let Some(visible) = bool_arg(command, "visible") {
        component.visible = visible;
    }
    if let Some(frame) = f32_arg(command, &["frame", "atlas_frame"])? {
        component.frame = Some(frame.round().max(0.0) as u32);
    }
    if let Some(layer) = f32_arg(command, &["sorting_layer"])? {
        component.sorting_layer = Some(layer.round() as i32);
    }
    if let Some(order) = f32_arg(command, &["sorting_order"])? {
        component.sorting_order = Some(order.round() as i32);
    }
    let tint_value = if let Some(value) = command.structured_arg("color_tint") {
        Some(value.clone())
    } else {
        command
            .arg("color_tint")
            .map(|raw| parse_json_argument(raw, "billboard.color_tint"))
            .transpose()?
    };
    if let Some(value) = tint_value {
        component.tint = serde_json::from_value::<[u8; 4]>(value)
            .map_err(|error| format!("color_tint must be four u8 channels: {error}"))?;
    }
    let position = {
        let value = if let Some(value) = command.structured_arg("position") {
            Some(value.clone())
        } else {
            command
                .arg("position")
                .map(|raw| parse_json_argument(raw, "billboard.position"))
                .transpose()?
        };
        let position: Option<glam::Vec3> = match value {
            Some(value) => Some(glam::Vec3::from_array(
                serde_json::from_value::<[f32; 3]>(value)
                    .map_err(|error| format!("position must be [x, y, z]: {error}"))?,
            )),
            None => {
                let x = f32_arg(command, &["x"])?;
                let y = f32_arg(command, &["y"])?;
                let z = f32_arg(command, &["z"])?;
                if x.is_none() && y.is_none() && z.is_none() {
                    None
                } else {
                    Some(glam::Vec3::new(
                        x.unwrap_or(0.0),
                        y.unwrap_or(0.0),
                        z.unwrap_or(0.0),
                    ))
                }
            }
        };
        if position.is_some_and(|value| !value.is_finite()) {
            return Err("Nonfinite billboard position".to_string());
        }
        position
    };
    let name = string_arg(command, &["name"])
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| crate::billboard_assets::billboard_display_name(&normalized));
    let id = target.unwrap_or_else(|| match parent {
        Some(parent) => ctx.scene.add_child(parent, &name),
        None => ctx.scene.add_root(&name),
    });
    let node = ctx
        .scene
        .get_mut(id)
        .ok_or_else(|| "Invalid billboard target".to_string())?;
    if let Some(position) = position {
        node.position = position;
    }
    node.billboard = Some(component);
    if target.is_none() {
        node.source_asset = Some(normalized.clone());
    }
    select_ids(ctx, vec![id]);
    let node = ctx.scene.get(id).expect("billboard target");
    Ok(CommandOutput::changed(
        format!("Billboard attached {}", node.name),
        vec![
            format!("asset: {normalized}"),
            format!("facing: {}", document.asset.facing.slug()),
            format!(
                "visible: {}",
                node.billboard.as_ref().is_some_and(|c| c.visible)
            ),
        ],
        json!({
            "ok": true,
            "entity": id.0,
            "uuid": node.uuid.to_string(),
            "name": node.name,
            "asset": normalized,
            "snapshot": document.asset,
            "preview": preview,
        }),
    ))
}

fn detach_billboard(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> Result<CommandOutput, String> {
    let id = resolve_target(command, ctx.scene, ctx.selection)
        .ok_or_else(|| "Target not found; select an entity or pass target=<node>.".to_string())?;
    let node = ctx
        .scene
        .get_mut(id)
        .ok_or_else(|| "Target not found.".to_string())?;
    if node.billboard.take().is_none() {
        return Err("Target has no billboard component.".to_string());
    }
    let uuid = node.uuid;
    let name = node.name.clone();
    select_ids(ctx, vec![id]);
    Ok(CommandOutput::changed(
        format!("Billboard detached {name}"),
        vec![format!("entity: {}", id.0)],
        json!({
            "ok": true,
            "entity": id.0,
            "target": uuid.to_string(),
            "detached": true,
        }),
    ))
}

pub(super) fn execute(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
    preview: bool,
) -> CommandOutput {
    let result = match command.name.as_str() {
        "billboard.create" => create_billboard(command, ctx, preview),
        "billboard.update" => update_billboard(command, ctx, preview),
        "billboard.attach" => attach_billboard(command, ctx, preview),
        "billboard.detach" => detach_billboard(command, ctx),
        other => Err(format!("Unknown billboard command: {other}")),
    };
    result.unwrap_or_else(|error| CommandOutput::error(&command.name, error))
}

#[cfg(test)]
mod tests {
    use super::super::test_support::parsed_command;
    use super::*;
    use raf_core::scene::MaterialBillboardMode;

    #[test]
    fn billboard_preview_commit_update_attach_and_detach_are_consistent() {
        let root = std::env::temp_dir().join(format!("raf-billboard-command-{}", Uuid::new_v4()));
        let _guard = bind_project_root(Some(root.clone()));
        let mut scene = SceneGraph::new();
        let mut selection = SceneSelectionState::default();
        let mut viewport = HeadlessGameViewportPort::default();
        let mut ctx = GameCommandContext {
            scene: &mut scene,
            selection: &mut selection,
            viewport: &mut viewport,
        };
        let create = parsed_command("billboard.create", json!({"name":"ShopSign"}));
        let preview = execute(&create, &mut ctx, true);
        assert_eq!(preview.changed, true);
        assert!(
            !root.exists(),
            "preview must not write the starter texture or document"
        );
        let commit = execute(&create, &mut ctx, false);
        assert_eq!(commit.json["ok"].as_bool(), Some(true));
        let row = "billboards/ShopSign.rafbillboard";
        assert!(root.join("assets").join(row).is_file());
        assert!(root.join("assets/billboards/textures/soft.png").is_file());

        let attach = parsed_command(
            "billboard.attach",
            json!({"asset": row, "name": "ShopSign", "position": [1, 2, 3]}),
        );
        let attached = execute(&attach, &mut ctx, false);
        assert_eq!(attached.json["ok"].as_bool(), Some(true));
        let id = SceneNodeId(attached.json["entity"].as_u64().expect("entity id") as usize);
        {
            let node = ctx.scene.get(id).expect("billboard entity");
            assert_eq!(node.position.to_array(), [1.0, 2.0, 3.0]);
            assert_eq!(node.billboard.as_ref().map(|c| c.asset.as_str()), Some(row));
            assert_eq!(
                node.billboard.as_ref().map(|c| c.snapshot.facing),
                Some(MaterialBillboardMode::CameraYaw)
            );
        }

        let update = parsed_command(
            "billboard.update",
            json!({"asset": row, "facing": "camera", "width": 2.0}),
        );
        let updated = execute(&update, &mut ctx, false);
        assert_eq!(updated.json["ok"].as_bool(), Some(true));
        {
            let snapshot = &ctx
                .scene
                .get(id)
                .expect("billboard entity")
                .billboard
                .as_ref()
                .expect("component")
                .snapshot;
            assert_eq!(snapshot.facing, MaterialBillboardMode::Camera);
            assert_eq!(snapshot.size[0], 2.0);
        }

        let detach = parsed_command("billboard.detach", json!({"target": "ShopSign"}));
        let detached = execute(&detach, &mut ctx, false);
        assert_eq!(detached.json["ok"].as_bool(), Some(true));
        assert!(ctx
            .scene
            .get(id)
            .expect("entity preserved")
            .billboard
            .is_none());
        std::fs::remove_dir_all(root).ok();
    }
}
