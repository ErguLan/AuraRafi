//! Entity creation, hierarchy, metadata and component commands.

use raf_assets::asset_paths;
use raf_assets::importer::ModelImportMetadata;
use raf_assets::mind_asset::normalize_mind_reference;
use raf_core::mind::MindComponent;
use raf_core::scene::MeshAssetRef;

use super::material::*;
use super::query::*;
use super::transform::*;
use super::*;

#[derive(Debug, Clone, Default)]
struct SemanticMetadataPatch {
    semantic_role: Option<Option<String>>,
    stable_key: Option<Option<String>>,
    tags: Option<Vec<String>>,
    agent_origin: Option<Option<String>>,
}

fn parse_semantic_metadata(command: &ParsedCommand) -> Result<SemanticMetadataPatch, String> {
    Ok(SemanticMetadataPatch {
        semantic_role: optional_metadata_text(command, "semantic_role", Some("role"))?,
        stable_key: optional_metadata_text(command, "stable_key", None)?,
        tags: optional_tags(command)?,
        agent_origin: optional_metadata_text(command, "agent_origin", None)?,
    })
}

fn optional_metadata_text(
    command: &ParsedCommand,
    name: &str,
    alias: Option<&str>,
) -> Result<Option<Option<String>>, String> {
    let structured = command
        .structured_arg(name)
        .or_else(|| alias.and_then(|alias| command.structured_arg(alias)));
    if let Some(value) = structured {
        return match value {
            Value::Null => Ok(Some(None)),
            Value::String(value) => {
                let value = display_name(value);
                Ok(Some((!value.is_empty()).then_some(value)))
            }
            _ => Err(format!("{name} must be a string or null.")),
        };
    }
    Ok(command
        .arg(name)
        .or_else(|| alias.and_then(|alias| command.arg(alias)))
        .map(display_name)
        .map(|value| (!value.is_empty()).then_some(value)))
}

fn optional_tags(command: &ParsedCommand) -> Result<Option<Vec<String>>, String> {
    let values = if let Some(value) = command.structured_arg("tags") {
        match value {
            Value::Null => return Ok(Some(Vec::new())),
            Value::Array(values) => values
                .iter()
                .map(|value| {
                    value
                        .as_str()
                        .map(display_name)
                        .ok_or_else(|| "tags must contain only strings.".to_string())
                })
                .collect::<Result<Vec<_>, _>>()?,
            Value::String(value) => value.split(',').map(display_name).collect(),
            _ => return Err("tags must be an array of strings or null.".to_string()),
        }
    } else if let Some(raw) = command.arg("tags") {
        serde_json::from_str::<Vec<String>>(raw)
            .unwrap_or_else(|_| raw.split(',').map(str::to_string).collect())
            .into_iter()
            .map(|value| display_name(&value))
            .collect()
    } else {
        return Ok(None);
    };
    let mut tags = values
        .into_iter()
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    tags.sort_unstable();
    tags.dedup();
    if tags.len() > 32 || tags.iter().any(|tag| tag.chars().count() > 64) {
        return Err("tags supports at most 32 values of 64 characters each.".to_string());
    }
    Ok(Some(tags))
}

fn apply_semantic_metadata(
    node: &mut raf_core::scene::graph::SceneNode,
    patch: &SemanticMetadataPatch,
) {
    if let Some(value) = &patch.semantic_role {
        node.semantic_role = value.clone();
    }
    if let Some(value) = &patch.stable_key {
        node.stable_key = value.clone();
    }
    if let Some(value) = &patch.tags {
        node.tags = value.clone();
    }
    if let Some(value) = &patch.agent_origin {
        node.agent_origin = value.clone();
    }
}

fn validate_semantic_metadata(
    scene: &SceneGraph,
    patch: &SemanticMetadataPatch,
    current: Option<SceneNodeId>,
) -> Result<(), String> {
    for (field, value) in [
        ("semantic_role", &patch.semantic_role),
        ("stable_key", &patch.stable_key),
        ("agent_origin", &patch.agent_origin),
    ] {
        if let Some(Some(value)) = value {
            if value.chars().count() > 128 {
                return Err(format!("{field} supports at most 128 characters."));
            }
        }
    }
    let Some(Some(stable_key)) = &patch.stable_key else {
        return Ok(());
    };
    if scene.iter().any(|(id, node)| {
        Some(id) != current
            && !node.name.is_empty()
            && node
                .stable_key
                .as_deref()
                .is_some_and(|key| key.eq_ignore_ascii_case(stable_key))
    }) {
        return Err(format!(
            "stable_key '{stable_key}' is already used by another entity."
        ));
    }
    Ok(())
}

pub(super) fn create_group(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> CommandOutput {
    let Some(name) = text_argument(command, "name") else {
        return CommandOutput::error("Create scene group", "Missing name for the group.");
    };
    let name = display_name(&name);
    if name.is_empty() {
        return CommandOutput::error("Create scene group", "The group name cannot be empty.");
    }
    let metadata = match parse_semantic_metadata(command) {
        Ok(metadata) => metadata,
        Err(error) => return CommandOutput::error("Create scene group", error),
    };
    if let Err(error) = validate_semantic_metadata(ctx.scene, &metadata, None) {
        return CommandOutput::error("Create scene group", error);
    }
    let parent = match parent_target(command, ctx.scene) {
        Ok(parent) => parent,
        Err(error) => return CommandOutput::error("Create scene group", error),
    };
    if let Some(parent_id) = parent {
        if !ctx.scene.get(parent_id).is_some_and(|node| node.is_folder) {
            return CommandOutput::error(
                "Create scene group",
                "Group parent must be another folder or group.",
            );
        }
    }
    let transform = match parse_transform_patch(command) {
        Ok(transform) => transform,
        Err(error) => return CommandOutput::error("Create scene group", error),
    };
    let id = parent
        .map(|parent_id| ctx.scene.add_child_folder(parent_id, &name))
        .unwrap_or_else(|| ctx.scene.add_root_folder(&name));
    if let Some(node) = ctx.scene.get_mut(id) {
        apply_transform_patch(node, transform);
        apply_semantic_metadata(node, &metadata);
    }
    select_ids(ctx, vec![id]);
    let node = ctx.scene.get(id).expect("new group exists");
    CommandOutput::changed(
        format!("Created group {}", node.name),
        node_detail_lines(id, node, ctx.scene),
        node_json(id, node, ctx.scene),
    )
}

/// Semantic component editing shared by `game.add`, `game.update`, semantic
/// batches and the World Program compiler. The Inspector already exposes these
/// properties; the Agent must be able to author the same object, not only its
/// primitive and color.
fn apply_scene_components(
    command: &ParsedCommand,
    node: &mut SceneNode,
    label: &str,
) -> Result<(), String> {
    if let Some(texture) =
        component_text(command, "texture").or_else(|| component_text(command, "base_color_texture"))
    {
        node.base_color_texture = validate_component_texture(&texture, label)?;
    }

    if let Some(value) =
        structured_or_json_value(command, "collider", &format!("{label}.collider"))?
    {
        apply_collider_component(&value, node, label)?;
    }
    if let Some(mut value) =
        structured_or_json_value(command, "rigid_body", &format!("{label}.rigid_body"))?
    {
        if let Some(object) = value.as_object_mut() {
            let body_type = object
                .get("body_type")
                .and_then(Value::as_str)
                .map(str::to_string);
            if let Some(body_type) = body_type {
                let normalized = match body_type.trim().to_ascii_lowercase().as_str() {
                    "static" => "Static",
                    "dynamic" => "Dynamic",
                    "kinematic" => "Kinematic",
                    _ => body_type.as_str(),
                };
                object.insert(
                    "body_type".to_string(),
                    Value::String(normalized.to_string()),
                );
            }
        }
        let wind_area = value.get("wind_area_m2");
        let mut body: RigidBody = if let Some(area) =
            wind_area.filter(|_| value.as_object().is_some_and(|body| body.len() == 1))
        {
            RigidBody {
                wind_area_m2: serde_json::from_value(area.clone()).map_err(|error| {
                    format!("{label}.rigid_body.wind_area_m2 is invalid: {error}")
                })?,
                ..node.rigid_body.clone()
            }
        } else {
            let preserve_wind = wind_area.is_none();
            let mut body: RigidBody = serde_json::from_value(value)
                .map_err(|error| format!("{label}.rigid_body is invalid: {error}"))?;
            if preserve_wind {
                body.wind_area_m2 = node.rigid_body.wind_area_m2;
            }
            body
        };
        body.mass = finite_component_f32(
            body.mass,
            &format!("{label}.rigid_body.mass"),
            0.0001,
            1_000_000.0,
        )?;
        body.damping = finite_component_f32(
            body.damping,
            &format!("{label}.rigid_body.damping"),
            0.0,
            100.0,
        )?;
        body.velocity =
            finite_component_vec3(body.velocity, &format!("{label}.rigid_body.velocity"))?;
        body.wind_area_m2 = finite_component_f32(
            body.wind_area_m2,
            &format!("{label}.rigid_body.wind_area_m2"),
            0.0,
            raf_core::environment::MAX_WIND_AREA_M2,
        )?;
        node.rigid_body = body;
    }
    if let Some(value) = structured_or_json_value(command, "audio", &format!("{label}.audio"))? {
        let mut audio: AudioSource = serde_json::from_value(value)
            .map_err(|error| format!("{label}.audio is invalid: {error}"))?;
        audio.volume =
            finite_component_f32(audio.volume, &format!("{label}.audio.volume"), 0.0, 1.0)?;
        if !audio.clip.trim().is_empty() {
            audio.clip =
                validate_component_asset_path(&audio.clip, label, &["mp3", "ogg", "wav", "flac"])?;
            audio.clip = raf_core::scene::normalize_reference(audio.clip);
        }
        audio
            .validate()
            .map_err(|error| format!("{label}.audio is invalid: {error}"))?;
        node.audio_source = audio;
    }
    if let Some(value) = structured_or_json_value(command, "camera", &format!("{label}.camera"))? {
        let camera: GameCamera = serde_json::from_value(value)
            .map_err(|error| format!("{label}.camera is invalid: {error}"))?;
        camera
            .validate()
            .map_err(|error| format!("{label}.camera is invalid: {error}"))?;
        node.game_camera = Some(camera);
    }
    if let Some(value) = component_value_including_null(command, "material", label)? {
        node.material = parse_material_component(&value, label)?;
    }
    if let Some(value) = component_value_including_null(command, "terrain", label)? {
        node.terrain = parse_terrain_component(&value, label)?;
    }
    if let Some(value) = structured_or_json_value(command, "light", &format!("{label}.light"))? {
        if value.is_null() {
            node.light = None;
        } else {
            let light: raf_core::scene::SceneLight = serde_json::from_value(value)
                .map_err(|error| format!("{label}.light is invalid: {error}"))?;
            light
                .validate()
                .map_err(|error| format!("{label}.light is invalid: {error}"))?;
            node.light = Some(light);
        }
    }
    apply_mesh_asset_component(command, node, label)?;
    if let Some(value) =
        structured_or_json_value(command, "mesh_recipe", &format!("{label}.mesh_recipe"))?
    {
        if node.mesh_asset.is_some() || node.is_folder {
            return Err(format!("{label}.mesh_recipe requires a non-folder without an imported mesh; clear mesh_asset explicitly first."));
        }
        let recipe: raf_core::scene::editable::procedural::MeshRecipe =
            serde_json::from_value(value)
                .map_err(|error| format!("{label}.mesh_recipe is invalid: {error}"))?;
        let previous = node.editable_mesh.as_ref().map_or(0, |m| m.revision);
        let mut mesh = recipe.generate()?;
        mesh.revision = previous.wrapping_add(1).max(1);
        node.editable_mesh = Some(mesh);
    }
    let slots = structured_or_json_value(command, "material_slots", label)?;
    let face_materials = structured_or_json_value(command, "face_materials", label)?;
    if slots.is_some() || face_materials.is_some() {
        let mesh = node
            .editable_mesh
            .as_mut()
            .ok_or("mesh.editable_required")?;
        if let Some(value) = slots {
            mesh.material_slots =
                serde_json::from_value(value).map_err(|_| "mesh.materials.invalid_assignment")?;
        }
        if let Some(value) = face_materials {
            mesh.face_materials =
                serde_json::from_value(value).map_err(|_| "mesh.materials.invalid_assignment")?;
        }
        mesh.validate()?;
        mesh.touch();
    }
    let surface_value = if let Some(value) = command.structured_arg("surface") {
        Some(value.clone())
    } else {
        command
            .arg("surface")
            .map(|raw| parse_json_argument(raw, &format!("{label}.surface")))
            .transpose()?
    };
    let tiling_argument = surface_tiling_argument(command, "tiling", &format!("{label}.tiling"))?;
    let unlit_argument = surface_bool_argument(command, "unlit", &format!("{label}.unlit"))?;
    let double_sided_argument =
        surface_bool_argument(command, "double_sided", &format!("{label}.double_sided"))?;
    if surface_value.is_some()
        || tiling_argument.is_some()
        || unlit_argument.is_some()
        || double_sided_argument.is_some()
    {
        let mut surface = node.surface;
        if let Some(value) = surface_value {
            if let Some(texture) = value.get("texture").and_then(Value::as_str) {
                node.base_color_texture = validate_component_texture(texture, label)?;
            }
            if let Some(opacity) = value.get("opacity").and_then(Value::as_f64) {
                if opacity.is_finite() {
                    node.color.a = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
                }
            }
            match &value {
                Value::Null => surface = raf_core::scene::SurfaceStyle::default(),
                Value::Object(object) => {
                    if let Some(tiling) = object.get("tiling") {
                        surface.texture_tiling = parse_surface_tiling(
                            tiling,
                            &format!("{label}.surface.tiling"),
                        )?;
                    }
                    if let Some(unlit) = object.get("unlit") {
                        surface.unlit =
                            parse_surface_bool(unlit, &format!("{label}.surface.unlit"))?;
                    }
                    if let Some(double_sided) = object.get("double_sided") {
                        surface.double_sided = parse_surface_bool(
                            double_sided,
                            &format!("{label}.surface.double_sided"),
                        )?;
                    }
                    if let Some(alpha_mode) = object.get("alpha_mode") {
                        surface.alpha_mode = parse_surface_alpha_mode(
                            alpha_mode,
                            &format!("{label}.surface.alpha_mode"),
                        )?;
                    }
                    if let Some(alpha_cutoff) = object.get("alpha_cutoff") {
                        surface.alpha_cutoff = parse_surface_f32(
                            alpha_cutoff,
                            &format!("{label}.surface.alpha_cutoff"),
                        )?;
                    }
                }
                other => {
                    return Err(format!(
                        "{label}.surface must be an object with texture, opacity, tiling, unlit, double_sided, alpha_mode and alpha_cutoff; received {}.",
                        json_kind(other)
                    ))
                }
            }
        }
        // Console-style calls may pass these next to `surface` instead of
        // nesting them. They win over the object so an explicit argument is
        // never silently ignored.
        if let Some(tiling) = tiling_argument {
            surface.texture_tiling = tiling;
        }
        if let Some(unlit) = unlit_argument {
            surface.unlit = unlit;
        }
        if let Some(double_sided) = double_sided_argument {
            surface.double_sided = double_sided;
        }
        surface
            .validate()
            .map_err(|error| format!("{label}.surface is invalid: {error}"))?;
        node.surface = surface;
    }
    let pivot_value = if let Some(value) = command.structured_arg("pivot") {
        Some(value.clone())
    } else {
        command.arg("pivot").map(|raw| {
            serde_json::from_str::<Value>(raw)
                .unwrap_or_else(|_| Value::String(raw.trim().to_string()))
        })
    };
    if let Some(value) = pivot_value {
        // Pivot presets are authoring metadata. The renderer compensates the
        // mesh geometry matrix instead of baking the offset into the node
        // transform, so gizmos, scripts and children stay on the node origin.
        let pivot = match &value {
            Value::Null => raf_core::scene::PivotMode::Center,
            Value::String(raw) => raf_core::scene::PivotMode::from_slug(raw).ok_or_else(|| {
                format!("{label}.pivot must be center, base or corner; received '{raw}'.")
            })?,
            other => {
                return Err(format!(
                    "{label}.pivot must be center, base or corner; received {}.",
                    json_kind(other)
                ))
            }
        };
        node.pivot = pivot;
    }
    if let Some(value) = structured_or_json_value(command, "scripts", &format!("{label}.scripts"))?
    {
        node.scripts = parse_component_scripts(&value, label)?;
    }
    if let Some(value) =
        structured_or_json_value(command, "variables", &format!("{label}.variables"))?
    {
        let variables: Vec<raf_core::scene::SceneVariable> = serde_json::from_value(value)
            .map_err(|error| format!("{label}.variables is invalid: {error}"))?;
        if variables.len() > 64 {
            return Err(format!("{label}.variables accepts at most 64 entries."));
        }
        node.variables = variables;
    }
    if let Some(value) = component_value_including_null(command, "mind", label)? {
        if value.is_null() {
            node.mind = None;
        } else {
            let mind: MindComponent = serde_json::from_value(value)
                .map_err(|error| format!("{label}.mind is invalid: {error}"))?;
            let profile = mind.profile.trim();
            if profile.is_empty() {
                node.mind = None;
            } else {
                let normalized = normalize_mind_reference(profile)
                    .map_err(|error| format!("{label}.mind profile is invalid: {error}"))?;
                node.mind = Some(MindComponent::new(normalized));
            }
        }
    }
    // Vehicles and constraints are staged before assignment so a bad entry
    // cannot leave a half-authored physics component behind.
    let vehicle = component_value_including_null(command, "vehicle", label)?
        .map(|value| parse_vehicle_component(&value, label))
        .transpose()?;
    let physics_joints = component_value_including_null(command, "physics_joints", label)?
        .map(|value| parse_physics_joints_component(&value, node.uuid, label))
        .transpose()?;
    if let Some(vehicle) = vehicle {
        node.vehicle = vehicle;
    }
    if let Some(physics_joints) = physics_joints {
        node.physics_joints = physics_joints;
    }
    Ok(())
}

/// Like [`structured_or_json_value`] but keeps an explicit structured `null` so
/// nullable components can be removed through the command path.
fn component_value_including_null(
    command: &ParsedCommand,
    name: &str,
    label: &str,
) -> Result<Option<Value>, String> {
    if let Some(value) = command.structured_arg(name) {
        return Ok(Some(value.clone()));
    }
    command
        .arg(name)
        .map(|raw| {
            if raw.trim().is_empty() {
                Ok(Value::Null)
            } else {
                parse_json_argument(raw, &format!("{label}.{name}"))
            }
        })
        .transpose()
}

/// Parses a Material v2 component. `null` clears the slot, a bare
/// [`raf_core::scene::MaterialAsset`] object becomes an inline material, and a
/// [`raf_core::scene::MaterialRef`] object keeps its optional `.rafmat`
/// reference. The inline asset is always authoritative; the document path is
/// validated but never loaded here.
pub(crate) fn parse_material_component(
    value: &Value,
    label: &str,
) -> Result<Option<raf_core::scene::MaterialRef>, String> {
    let Value::Object(object) = value else {
        return match value {
            Value::Null => Ok(None),
            other => Err(format!(
                "{label}.material must be a MaterialRef object, a MaterialAsset object or null; received {}.",
                json_kind(other)
            )),
        };
    };
    let is_reference = object.contains_key("asset") || object.contains_key("path");
    let mut material = if is_reference {
        serde_json::from_value::<raf_core::scene::MaterialRef>(value.clone())
            .map_err(|error| format!("{label}.material is invalid: {error}"))?
    } else {
        let asset = serde_json::from_value::<raf_core::scene::MaterialAsset>(value.clone())
            .map_err(|error| format!("{label}.material is invalid: {error}"))?;
        raf_core::scene::MaterialRef::inline(asset)
    };
    if let Some(path) = material.path.take() {
        let path = normalize_asset_reference(&path)
            .map_err(|error| format!("{label}.material.path is invalid: {error}"))?;
        material.path = Some(path);
    }
    for slot in [
        &mut material.asset.base_color_texture,
        &mut material.asset.metallic_roughness_texture,
        &mut material.asset.normal_texture,
        &mut material.asset.emissive_texture,
        &mut material.asset.occlusion_texture,
    ] {
        normalize_material_texture(slot, label)?;
    }
    material
        .validate()
        .map_err(|error| format!("{label}.material is invalid: {error}"))?;
    Ok(Some(material))
}

/// Parses a Terrain instance component. `null` clears the slot; an object is
/// deserialized as [`raf_core::terrain::TerrainComponent`], its `.rterrain`
/// path is normalized once to an assets-relative reference and the instance
/// bounds are validated. When a project is bound to the command dispatch the
/// document must already exist under `assets/`.
pub(crate) fn parse_terrain_component(
    value: &Value,
    label: &str,
) -> Result<Option<raf_core::terrain::TerrainComponent>, String> {
    let Value::Object(_) = value else {
        return match value {
            Value::Null => Ok(None),
            other => Err(format!(
                "{label}.terrain must be a TerrainComponent object or null; received {}.",
                json_kind(other)
            )),
        };
    };
    let mut terrain: raf_core::terrain::TerrainComponent = serde_json::from_value(value.clone())
        .map_err(|error| format!("{label}.terrain is invalid: {error}"))?;
    terrain.asset.path = normalize_terrain_asset_path(&terrain.asset.path, label)?;
    terrain
        .validate()
        .map_err(|error| format!("{label}.terrain is invalid: {error}"))?;
    Ok(Some(terrain))
}

/// Normalizes one `.rterrain` reference exactly once and rejects the common
/// `assets/assets/...` mistake before the prefix is stripped.
fn normalize_terrain_asset_path(value: &str, label: &str) -> Result<String, String> {
    let raw = value.trim().replace('\\', "/");
    if raw.is_empty() {
        return Err(format!(
            "{label}.terrain.asset must reference a project .rterrain file."
        ));
    }
    let mut components = raw.split('/');
    let first = components.next().unwrap_or_default();
    let second = components.next();
    if first.eq_ignore_ascii_case("assets")
        && second.is_some_and(|component| component.eq_ignore_ascii_case("assets"))
    {
        return Err(format!(
            "{label}.terrain.asset '{value}' resolves to assets/assets/...; remove the extra assets/ prefix."
        ));
    }
    let normalized = normalize_asset_reference(&raw)
        .map_err(|error| format!("{label}.terrain.asset is invalid: {error}"))?;
    if let Some(root) = super::world::active_project_root() {
        let path = root.join("assets").join(&normalized);
        if !path.is_file() {
            return Err(format!(
                "{label}.terrain.asset '{value}' was not found under the project assets directory (resolved as assets/{normalized})."
            ));
        }
    }
    Ok(normalized)
}

fn normalize_material_texture(slot: &mut Option<String>, label: &str) -> Result<(), String> {
    let Some(texture) = slot.clone() else {
        return Ok(());
    };
    let texture = texture.trim();
    if texture.is_empty() {
        return Err(format!(
            "{label}.material texture reference must not be empty."
        ));
    }
    if texture.starts_with("embedded:") {
        return Err(format!(
            "{label}.material texture '{texture}' uses an embedded image that the renderer cannot resolve. Export the image into the project assets folder and reference it by its project-relative path instead."
        ));
    }
    let normalized = normalize_asset_reference(texture)
        .map_err(|error| format!("{label}.material texture is invalid: {error}"))?;
    if normalized
        .split('/')
        .next()
        .is_some_and(|component| component.eq_ignore_ascii_case("assets"))
    {
        return Err(format!(
            "{label}.material texture '{texture}' resolves to assets/assets/...; remove the extra assets/ prefix."
        ));
    }
    *slot = Some(normalized);
    Ok(())
}

fn parse_vehicle_component(
    value: &Value,
    label: &str,
) -> Result<Option<raf_core::scene::joint::VehicleConfig>, String> {
    match value {
        Value::Null => Ok(None),
        Value::Object(_) => {
            let vehicle: raf_core::scene::joint::VehicleConfig =
                serde_json::from_value(value.clone())
                    .map_err(|error| format!("{label}.vehicle is invalid: {error}"))?;
            vehicle
                .validate()
                .map_err(|error| format!("{label}.vehicle is invalid: {error}"))?;
            Ok(Some(vehicle))
        }
        other => Err(format!(
            "{label}.vehicle must be an object or null; received {}.",
            json_kind(other)
        )),
    }
}

fn parse_physics_joints_component(
    value: &Value,
    owner: uuid::Uuid,
    label: &str,
) -> Result<Vec<raf_core::scene::joint::PhysicsJoint>, String> {
    let Value::Array(items) = value else {
        return Err(format!(
            "{label}.physics_joints must be an array; received {}.",
            json_kind(value)
        ));
    };
    if items.len() > raf_core::scene::joint::MAX_JOINTS_PER_BODY {
        return Err(format!(
            "{label}.physics_joints accepts at most {} entries.",
            raf_core::scene::joint::MAX_JOINTS_PER_BODY
        ));
    }
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let joint: raf_core::scene::joint::PhysicsJoint = serde_json::from_value(item.clone())
                .map_err(|error| format!("{label}.physics_joints[{index}] is invalid: {error}"))?;
            if joint.target == owner {
                return Err(format!(
                    "{label}.physics_joints[{index}] cannot target its own owner."
                ));
            }
            joint.validation_error().map_or(Ok(joint), |error| {
                Err(format!(
                    "{label}.physics_joints[{index}] is invalid: {error}."
                ))
            })
        })
        .collect()
}

fn mesh_asset_component(
    command: &ParsedCommand,
    label: &str,
) -> Result<Option<MeshAssetRef>, String> {
    if let Some(value) = command.structured_arg("mesh_asset") {
        if value.is_null() {
            return Ok(None);
        }
        let mut reference = match value {
            Value::String(path) => MeshAssetRef::new(path.clone()),
            Value::Object(_) => serde_json::from_value::<MeshAssetRef>(value.clone())
                .map_err(|error| format!("{label}.mesh_asset is invalid: {error}"))?,
            _ => {
                return Err(format!(
                    "{label}.mesh_asset must be a path string or a mesh_asset object."
                ))
            }
        };
        reference.path = raf_core::scene::normalize_reference(reference.path);
        reference
            .validate()
            .map_err(|error| format!("{label}.mesh_asset is invalid: {error}"))?;
        return Ok(Some(reference));
    }
    Ok(component_text(command, "mesh_asset").map(MeshAssetRef::new))
}

fn apply_mesh_asset_component(
    command: &ParsedCommand,
    node: &mut SceneNode,
    label: &str,
) -> Result<(), String> {
    let Some(mut reference) = mesh_asset_component(command, label)? else {
        return Ok(());
    };
    if let Some(root) = super::world::active_project_root() {
        if let Ok(file) = asset_paths::resolve_under_project(&root, &reference.path) {
            if file.is_file() {
                if let Some(metadata) = ModelImportMetadata::read_for_asset_file(&file) {
                    reference.bounds = Some([
                        metadata.bounds.min[0],
                        metadata.bounds.min[1],
                        metadata.bounds.min[2],
                        metadata.bounds.max[0],
                        metadata.bounds.max[1],
                        metadata.bounds.max[2],
                    ]);
                    reference.content_hash = Some(metadata.content_hash.clone());
                    reference.import_scale = metadata.import_scale;
                }
            }
        }
    }
    reference
        .validate()
        .map_err(|error| format!("{label}.mesh_asset is invalid: {error}"))?;
    // Switching the mesh must invalidate the old skin and editable geometry;
    // otherwise the renderer keeps resolving the previous asset path.
    node.skin = None;
    node.editable_mesh = None;
    node.mesh_asset = Some(reference.clone());
    node.source_asset = Some(reference.path);
    Ok(())
}

fn component_text(command: &ParsedCommand, name: &str) -> Option<String> {
    text_argument(command, name).filter(|value| !value.trim().is_empty())
}

fn apply_collider_component(
    value: &Value,
    node: &mut SceneNode,
    label: &str,
) -> Result<(), String> {
    let (kind, offset, visible_in_editor) = match value {
        Value::String(kind) => (kind.as_str(), Vec3::ZERO, true),
        Value::Object(object) => {
            let kind = object
                .get("type")
                .or_else(|| object.get("collider_type"))
                .and_then(Value::as_str)
                .unwrap_or("aabb");
            let offset = object
                .get("offset")
                .map(|value| parse_vec3_value(value, &format!("{label}.collider.offset")))
                .transpose()?
                .unwrap_or([0.0, 0.0, 0.0]);
            let visible = object
                .get("visible_in_editor")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            (kind, Vec3::from_array(offset), visible)
        }
        Value::Null => return Ok(()),
        other => {
            return Err(format!(
                "{label}.collider must be a type string or an object, received {}.",
                json_kind(other)
            ))
        }
    };
    let collider_type = match kind.trim().to_ascii_lowercase().as_str() {
        "none" => ColliderType::None,
        "aabb" => ColliderType::Aabb,
        "convex_hull" | "convexhull" | "convex hull" => ColliderType::ConvexHull,
        "mesh" | "mesh_collider" | "mesh collider" => ColliderType::MeshCollider,
        other => {
            return Err(format!(
                "{label}.collider.type is invalid ('{other}'). Use none, aabb, convex_hull or mesh."
            ))
        }
    };
    let size = node.primitive.dimensions(Vec3::ONE).abs() * 0.5;
    let aabb = Aabb {
        min: -size,
        max: size,
    };
    let convex_hull = (collider_type == ColliderType::ConvexHull).then(|| ConvexHull {
        points: aabb.corners().to_vec(),
    });
    node.collider = raf_core::scene::Collider {
        collider_type,
        aabb,
        convex_hull,
        mesh_collider: None,
        visible_in_editor,
        offset,
        ..raf_core::scene::Collider::default()
    };
    Ok(())
}

fn parse_component_scripts(value: &Value, label: &str) -> Result<Vec<String>, String> {
    let values = value.as_array().ok_or_else(|| {
        format!("{label}.scripts must be an array of project-relative .rhai paths.")
    })?;
    if values.len() > 32 {
        return Err(format!("{label}.scripts accepts at most 32 entries."));
    }
    values
        .iter()
        .map(|value| {
            let raw = value
                .as_str()
                .ok_or_else(|| format!("{label}.scripts entries must be strings."))?;
            let path = validate_component_asset_path(raw, label, &["rhai"])?;
            Ok(if path.starts_with("assets/") {
                path
            } else {
                format!("assets/{path}")
            })
        })
        .collect()
}

fn finite_component_f32(value: f32, label: &str, min: f32, max: f32) -> Result<f32, String> {
    if !value.is_finite() || value < min || value > max {
        return Err(format!(
            "{label} must be finite and between {min} and {max}."
        ));
    }
    Ok(value)
}

fn finite_component_vec3(value: Vec3, label: &str) -> Result<Vec3, String> {
    if !value.is_finite() {
        return Err(format!("{label} requires finite X/Y/Z values."));
    }
    Ok(value)
}

fn parse_surface_tiling(value: &Value, label: &str) -> Result<[f32; 2], String> {
    match value {
        Value::Array(values) => {
            if values.len() != 2 {
                return Err(format!(
                    "{label} expected [u, v] with exactly two numbers; received an array with {} values.",
                    values.len()
                ));
            }
            Ok([
                parse_surface_f32(&values[0], &format!("{label}[0]"))?,
                parse_surface_f32(&values[1], &format!("{label}[1]"))?,
            ])
        }
        Value::String(raw) => {
            let raw = raw.trim();
            if raw.starts_with('[') {
                let parsed: Value = serde_json::from_str(raw)
                    .map_err(|error| format!("{label} must be [u, v] or \"u,v\": {error}."))?;
                return parse_surface_tiling(&parsed, label);
            }
            let mut parts = raw.split(',');
            let (Some(u), Some(v), None) = (parts.next(), parts.next(), parts.next()) else {
                return Err(format!(
                    "{label} must be [u, v] or \"u,v\" with two values."
                ));
            };
            let u = u
                .trim()
                .parse::<f32>()
                .map_err(|_| format!("{label} must contain two finite positive numbers."))?;
            let v = v
                .trim()
                .parse::<f32>()
                .map_err(|_| format!("{label} must contain two finite positive numbers."))?;
            if !u.is_finite() || !v.is_finite() {
                return Err(format!("{label} must contain two finite positive numbers."));
            }
            Ok([u, v])
        }
        other => Err(format!(
            "{label} must be [u, v] or \"u,v\"; received {}.",
            json_kind(other)
        )),
    }
}

fn parse_surface_tiling_text(raw: &str, label: &str) -> Result<[f32; 2], String> {
    let raw = raw.trim();
    let value = if raw.starts_with('[') {
        serde_json::from_str::<Value>(raw)
            .map_err(|error| format!("{label} must be [u, v] or \"u,v\": {error}."))?
    } else {
        Value::String(raw.to_string())
    };
    parse_surface_tiling(&value, label)
}

fn parse_surface_f32(value: &Value, label: &str) -> Result<f32, String> {
    let value = value
        .as_f64()
        .ok_or_else(|| format!("{label} must be a number."))? as f32;
    if !value.is_finite() {
        return Err(format!("{label} must be finite."));
    }
    Ok(value)
}

fn parse_surface_bool(value: &Value, label: &str) -> Result<bool, String> {
    match value {
        Value::Bool(value) => Ok(*value),
        Value::String(raw) => parse_bool_literal(raw, label),
        other => Err(format!(
            "{label} must be true or false; received {}.",
            json_kind(other)
        )),
    }
}

fn parse_surface_alpha_mode(
    value: &Value,
    label: &str,
) -> Result<raf_core::scene::MaterialAlphaMode, String> {
    let raw = value
        .as_str()
        .ok_or_else(|| format!("{label} must be opaque, mask or blend."))?;
    match raw.trim().to_ascii_lowercase().as_str() {
        "opaque" => Ok(raf_core::scene::MaterialAlphaMode::Opaque),
        "mask" => Ok(raf_core::scene::MaterialAlphaMode::Mask),
        "blend" => Ok(raf_core::scene::MaterialAlphaMode::Blend),
        other => Err(format!(
            "{label} must be opaque, mask or blend; received '{other}'."
        )),
    }
}

fn surface_tiling_argument(
    command: &ParsedCommand,
    name: &str,
    label: &str,
) -> Result<Option<[f32; 2]>, String> {
    if let Some(value) = command.structured_arg(name) {
        return parse_surface_tiling(value, label).map(Some);
    }
    command
        .arg(name)
        .map(|raw| parse_surface_tiling_text(raw, label))
        .transpose()
}

fn surface_bool_argument(
    command: &ParsedCommand,
    name: &str,
    label: &str,
) -> Result<Option<bool>, String> {
    if let Some(value) = command.structured_arg(name) {
        return parse_surface_bool(value, label).map(Some);
    }
    command
        .arg(name)
        .map(|raw| parse_bool_literal(raw, label))
        .transpose()
}

pub(super) fn add_entity(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> CommandOutput {
    let primitive = match primitive_arg(command) {
        Some(primitive) => primitive,
        None if primitive_argument(command).is_none() => Primitive::Cube,
        None => {
            return CommandOutput::error(
                "Create entity",
                "Unsupported shape. Use empty, cube, sphere, plane, cylinder, or capsule.",
            )
        }
    };
    let transform = match parse_transform_patch(command)
        .and_then(|patch| dimensions_patch(command, primitive, Vec3::ONE, patch))
    {
        Ok(transform) => transform,
        Err(error) => return CommandOutput::error("Create entity", error),
    };
    let requested_color = match color_argument(command, NodeColor::for_primitive(primitive)) {
        Ok(color) => color,
        Err(error) => return CommandOutput::error("Create entity", error),
    };
    let parent = match parent_target(command, ctx.scene) {
        Ok(parent) => parent,
        Err(error) => return CommandOutput::error("Create entity", error),
    };
    let metadata = match parse_semantic_metadata(command) {
        Ok(metadata) => metadata,
        Err(error) => return CommandOutput::error("Create entity", error),
    };
    if let Err(error) = validate_semantic_metadata(ctx.scene, &metadata, None) {
        return CommandOutput::error("Create entity", error);
    }
    let name = command
        .arg("name")
        .map(display_name)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| default_entity_name(ctx.scene, primitive));
    let id = match PrimitiveModelManifest::builtin_for_primitive(primitive) {
        Ok(Some(manifest)) => match manifest.instantiate_single_root_into_scene(
            ctx.scene,
            Some(&name),
            primitive_asset_source(primitive),
        ) {
            Ok(id) => id,
            Err(error) => {
                return CommandOutput::error(
                    "Create entity",
                    format!("Could not import primitive asset: {error}"),
                );
            }
        },
        Ok(None) => ctx.scene.add_root_with_primitive(&name, primitive),
        Err(error) => {
            return CommandOutput::error(
                "Create entity",
                format!("Could not load primitive asset manifest: {error}"),
            );
        }
    };

    if let Some(node) = ctx.scene.get_mut(id) {
        node.position = transform.position_or(Vec3::ZERO);
        node.rotation = transform.rotation_or(Vec3::ZERO);
        node.scale = transform.scale_or(Vec3::ONE);
        if let Some(color) = requested_color {
            node.color = color;
        }
        apply_semantic_metadata(node, &metadata);
        if let Err(error) = apply_scene_components(command, node, "game.add") {
            ctx.scene.remove_node(id);
            return CommandOutput::error("Create entity", error);
        }
    }

    if let Some(parent) = parent {
        if !ctx.scene.reparent_node(id, Some(parent)) {
            ctx.scene.remove_node(id);
            return CommandOutput::error(
                "Create entity",
                "The requested parent is invalid or would create a hierarchy cycle.",
            );
        }
    }

    select_ids(ctx, vec![id]);
    let node = ctx.scene.get(id).expect("new node exists");
    CommandOutput::changed(
        format!("Created {}", node.name),
        node_detail_lines(id, node, ctx.scene),
        node_json(id, node, ctx.scene),
    )
}

fn primitive_asset_source(primitive: Primitive) -> Option<&'static str> {
    match primitive {
        Primitive::Cube => Some("builtin://primitive/cube"),
        Primitive::Sphere => Some("builtin://primitive/sphere"),
        Primitive::Capsule => Some("builtin://primitive/capsule"),
        Primitive::Wedge => Some("builtin://primitive/wedge"),
        Primitive::Torus => Some("builtin://primitive/torus"),
        Primitive::Prism => Some("builtin://primitive/prism"),
        Primitive::Sphere2D => Some("builtin://primitive/sphere2d"),
        Primitive::Cylinder => Some("builtin://primitive/cylinder"),
        Primitive::Plane => Some("builtin://primitive/plane"),
        Primitive::Empty => None,
    }
}

pub(super) fn select_entity(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> CommandOutput {
    let Some(id) = resolve_target(command, ctx.scene, ctx.selection) else {
        return CommandOutput::error("Select entity", "Target not found.");
    };
    select_ids(ctx, vec![id]);
    let node = ctx.scene.get(id).expect("valid node");
    CommandOutput::info(
        format!("Selected {}", node.name),
        node_detail_lines(id, node, ctx.scene),
        node_json(id, node, ctx.scene),
    )
}

pub(super) fn rename_entity(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> CommandOutput {
    let Some(id) = resolve_target(command, ctx.scene, ctx.selection) else {
        return CommandOutput::error("Rename entity", "Target not found.");
    };
    let Some(name) = text_argument(command, "name") else {
        return CommandOutput::error("Rename entity", "Missing name=<new name>.");
    };
    let name = display_name(&name);
    if name.is_empty() {
        return CommandOutput::error("Rename entity", "The entity name cannot be empty.");
    }
    if let Some(node) = ctx.scene.get_mut(id) {
        node.name = name;
    }
    select_ids(ctx, vec![id]);
    let node = ctx.scene.get(id).expect("valid node");
    CommandOutput::changed(
        format!("Renamed {}", node.name),
        node_detail_lines(id, node, ctx.scene),
        node_json(id, node, ctx.scene),
    )
}

pub(super) fn delete_entity(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> CommandOutput {
    let Some(id) = resolve_target(command, ctx.scene, ctx.selection) else {
        return CommandOutput::error("Delete entity", "Target not found.");
    };
    let name = ctx
        .scene
        .get(id)
        .map(|node| node.name.clone())
        .unwrap_or_default();
    if let Some(reason) = ctx.scene.terrain_deletion_block_reason(id) {
        return CommandOutput::error("Delete entity", reason);
    }
    if !ctx.scene.remove_node(id) {
        return CommandOutput::error("Delete entity", "Could not remove target.");
    }
    select_ids(ctx, Vec::new());
    CommandOutput::changed(
        format!("Deleted {name}"),
        vec![
            format!("removed_id: {}", id.0),
            format!("removed_name: {name}"),
        ],
        serde_json::json!({
            "ok": true,
            "removed": {"id": id.0, "name": name}
        }),
    )
}

pub(super) fn duplicate_entity(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> CommandOutput {
    let Some(id) = resolve_target(command, ctx.scene, ctx.selection) else {
        return CommandOutput::error("Duplicate entity", "Target not found.");
    };
    let source = ctx.scene.get(id).expect("resolved source exists").clone();
    let parent_specified = text_argument(command, "parent").is_some();
    let destination_parent = if parent_specified {
        match parent_target(command, ctx.scene) {
            Ok(parent) => parent,
            Err(error) => return CommandOutput::error("Duplicate entity", error),
        }
    } else {
        source.parent
    };
    if let Some(parent) = destination_parent {
        if !ctx.scene.get(parent).is_some_and(|node| node.is_folder) {
            return CommandOutput::error(
                "Duplicate entity",
                "parent must reference a live folder or group.",
            );
        }
    }
    let count = match usize_argument(command, "count", 1, 1, 128) {
        Ok(count) => count,
        Err(error) => return CommandOutput::error("Duplicate entity", error),
    };
    let offset = match structured_or_json_value(command, "offset", "offset") {
        Ok(Some(value)) => match parse_vec3_value(&value, "offset") {
            Ok([x, y, z]) => Vec3::new(x, y, z),
            Err(error) => return CommandOutput::error("Duplicate entity", error),
        },
        Ok(None) => Vec3::new(1.0, 0.0, 0.0),
        Err(error) => return CommandOutput::error("Duplicate entity", error),
    };
    let axis = match axis_vector(command.arg("axis").unwrap_or("x")) {
        Ok(axis) => axis,
        Err(error) => return CommandOutput::error("Duplicate entity", error),
    };
    let spacing = match finite_f32_argument(command, "spacing", 1.0) {
        Ok(value) => value,
        Err(error) => return CommandOutput::error("Duplicate entity", error),
    };
    let preserve_world = match bool_argument(command, "preserve_world", true) {
        Ok(value) => value,
        Err(error) => return CommandOutput::error("Duplicate entity", error),
    };
    let requested_name = text_argument(command, "name").map(|name| display_name(&name));
    let mut created = Vec::with_capacity(count);
    let mut entities = Vec::with_capacity(count);
    for index in 0..count {
        let Some(new_id) = ctx.scene.duplicate_node(id) else {
            return CommandOutput::error("Duplicate entity", "Could not duplicate target.");
        };
        if let Some(node) = ctx.scene.get_mut(new_id) {
            node.position = source.position;
        }
        if destination_parent != source.parent {
            let moved = if preserve_world {
                ctx.scene
                    .reparent_node_preserve_world_transform(new_id, destination_parent)
            } else {
                ctx.scene.reparent_node(new_id, destination_parent)
            };
            if !moved {
                return CommandOutput::error(
                    "Duplicate entity",
                    "The requested parent is invalid or would create a hierarchy cycle.",
                );
            }
        }
        if let Some(node) = ctx.scene.get_mut(new_id) {
            node.position += offset + axis * spacing * index as f32;
            if let Some(base) = requested_name.as_deref() {
                node.name = if count == 1 {
                    base.to_string()
                } else {
                    format!("{base} {}", index + 1)
                };
            }
        }
        let node = ctx.scene.get(new_id).expect("duplicate exists");
        entities.push(node_json(new_id, node, ctx.scene)["entity"].clone());
        created.push(new_id);
    }
    select_ids(ctx, created.clone());
    CommandOutput::changed(
        format!("Duplicated {} time(s)", created.len()),
        vec![
            format!("source: {}", presentation_name(id, &source)),
            format!("copies: {}", created.len()),
            format!(
                "parent: {}",
                destination_parent
                    .map(|id| id.0.to_string())
                    .unwrap_or_else(|| "root".to_string())
            ),
            format!(
                "offset: [{:.3}, {:.3}, {:.3}]",
                offset.x, offset.y, offset.z
            ),
            format!("spacing: {spacing:.3}"),
        ],
        serde_json::json!({
            "ok": true,
            "source": format!("entity:{}", source.uuid),
            "count": created.len(),
            "created_ids": created.iter().map(|id| id.0).collect::<Vec<_>>(),
            "entities": entities
        }),
    )
}

pub(super) fn update_entity(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> CommandOutput {
    let Some(id) = resolve_target(command, ctx.scene, ctx.selection) else {
        return CommandOutput::error("Update entity", "Target not found.");
    };
    let Some(current_node) = ctx.scene.get(id) else {
        return CommandOutput::error("Update entity", "Target not found.");
    };
    let transform = match parse_transform_patch(command).and_then(|patch| {
        dimensions_patch(command, current_node.primitive, current_node.scale, patch)
    }) {
        Ok(transform) => transform,
        Err(error) => return CommandOutput::error("Update entity", error),
    };
    let requested_color = match color_argument(command, current_node.color) {
        Ok(color) => color,
        Err(error) => return CommandOutput::error("Update entity", error),
    };
    let visible = match command
        .arg("visible")
        .map(|value| parse_bool_literal(value, "visible"))
        .transpose()
    {
        Ok(value) => value,
        Err(error) => return CommandOutput::error("Update entity", error),
    };
    let locked = match command
        .arg("locked")
        .map(|value| parse_bool_literal(value, "locked"))
        .transpose()
    {
        Ok(value) => value,
        Err(error) => return CommandOutput::error("Update entity", error),
    };
    let shadow_flags = ["casts_shadows", "receives_shadows"].map(|key| {
        command
            .arg(key)
            .map(|value| parse_bool_literal(value, key))
            .transpose()
    });
    let [casts_shadows, receives_shadows] = match shadow_flags {
        [Ok(casts), Ok(receives)] => [casts, receives],
        [Err(error), _] | [_, Err(error)] => return CommandOutput::error("Update entity", error),
    };
    let metadata = match parse_semantic_metadata(command) {
        Ok(metadata) => metadata,
        Err(error) => return CommandOutput::error("Update entity", error),
    };
    if let Err(error) = validate_semantic_metadata(ctx.scene, &metadata, Some(id)) {
        return CommandOutput::error("Update entity", error);
    }
    // Validate and stage components before touching the live node so a bad
    // collider/camera path cannot leave a half-updated entity behind.
    let mut staged_components = current_node.clone();
    if let Err(error) = apply_scene_components(command, &mut staged_components, "game.update") {
        return CommandOutput::error("Update entity", error);
    }
    let animation = match super::animation::update(command, ctx, id, &staged_components) {
        Ok(animation) => animation,
        Err(error) => return CommandOutput::error("Update entity", error),
    };
    let Some(node) = ctx.scene.get_mut(id) else {
        return CommandOutput::error("Update entity", "Target not found.");
    };
    if let Some(name) = text_argument(command, "name") {
        let name = display_name(&name);
        if name.is_empty() {
            return CommandOutput::error("Update entity", "The entity name cannot be empty.");
        }
        node.name = name;
    }
    apply_transform_patch(node, transform);
    if let Some(color) = requested_color {
        node.color = color;
    }
    if let Some(visible) = visible {
        node.visible = visible;
    }
    if let Some(locked) = locked {
        node.locked = locked;
    }
    if let Some(value) = casts_shadows {
        node.casts_shadows = value;
    }
    if let Some(value) = receives_shadows {
        node.receives_shadows = value;
    }
    apply_semantic_metadata(node, &metadata);
    node.base_color_texture = staged_components.base_color_texture;
    node.surface = staged_components.surface;
    node.material = staged_components.material;
    node.terrain = staged_components.terrain;
    node.pivot = staged_components.pivot;
    node.collider = staged_components.collider;
    node.rigid_body = staged_components.rigid_body;
    node.audio_source = staged_components.audio_source;
    node.game_camera = staged_components.game_camera;
    node.scripts = staged_components.scripts;
    node.variables = staged_components.variables;
    node.mind = staged_components.mind;
    node.vehicle = staged_components.vehicle;
    node.physics_joints = staged_components.physics_joints;
    node.editable_mesh = staged_components.editable_mesh;
    node.mesh_asset = staged_components.mesh_asset;
    node.skin = staged_components.skin;
    if let Some(animation) = animation {
        node.animation = animation.rig;
        node.animation_asset = animation.asset;
    }
    select_ids(ctx, vec![id]);
    let node = ctx.scene.get(id).expect("updated node exists");
    CommandOutput::changed(
        format!("Updated {}", node.name),
        node_detail_lines(id, node, ctx.scene),
        node_json(id, node, ctx.scene),
    )
}

pub(super) fn focus_entity(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> CommandOutput {
    let Some(id) = resolve_target(command, ctx.scene, ctx.selection) else {
        return CommandOutput::error("Focus entity", "Target not found.");
    };
    select_ids(ctx, vec![id]);
    ctx.viewport.focus_entity(ctx.scene, Some(id));
    let node = ctx.scene.get(id).expect("valid node");
    CommandOutput::info(
        format!("Focused {}", node.name),
        node_detail_lines(id, node, ctx.scene),
        node_json(id, node, ctx.scene),
    )
}

fn default_entity_name(scene: &SceneGraph, primitive: Primitive) -> String {
    let mut index = scene.all_live_ids().len().saturating_add(1);
    loop {
        let candidate = format!("{} {}", primitive.label(), index);
        if scene.find_node_by_name(&candidate).is_none() {
            return candidate;
        }
        index = index.saturating_add(1);
    }
}

pub(super) fn primitive_arg(command: &ParsedCommand) -> Option<Primitive> {
    let raw = primitive_argument(command)?;
    Primitive::from_slug(&raw)
}

fn primitive_argument(command: &ParsedCommand) -> Option<&str> {
    command
        .arg("primitive")
        .or_else(|| command.arg("type"))
        .or_else(|| command.arg("kind"))
        .or_else(|| command.arg("shape"))
        .or_else(|| command.first_positional())
}

#[cfg(test)]
mod tests {
    use super::*;
    use raf_core::scene::graph::SceneNode;
    use raf_core::scene::{PivotMode, SurfaceStyle};
    use std::collections::BTreeMap;

    fn structured_command(payload: serde_json::Value) -> ParsedCommand {
        ParsedCommand {
            raw: "/game.add".to_string(),
            name: "game.add".to_string(),
            args: BTreeMap::new(),
            positional: Vec::new(),
            structured_args: Some(payload),
        }
    }

    #[test]
    fn surface_component_assigns_rendering_fields_and_pivot() {
        let command = structured_command(serde_json::json!({
            "surface": {
                "tiling": "2,3",
                "unlit": true,
                "double_sided": true
            },
            "pivot": "base"
        }));
        let mut node = SceneNode::new("Surface");
        apply_scene_components(&command, &mut node, "game.add").expect("surface should parse");

        assert_eq!(node.surface.texture_tiling, [2.0, 3.0]);
        assert!(node.surface.unlit);
        assert!(node.surface.double_sided);
        assert_eq!(node.pivot, PivotMode::Base);
    }

    #[test]
    fn surface_component_accepts_json_arrays_and_overrides() {
        let command = structured_command(serde_json::json!({
            "surface": {
                "tiling": [0.5, 4.0],
                "unlit": false
            },
            "double_sided": true,
            "pivot": "corner"
        }));
        let mut node = SceneNode::new("Surface");
        apply_scene_components(&command, &mut node, "game.update").expect("surface should parse");

        assert_eq!(node.surface.texture_tiling, [0.5, 4.0]);
        assert!(!node.surface.unlit);
        assert!(node.surface.double_sided);
        assert_eq!(node.pivot, PivotMode::Corner);
    }

    #[test]
    fn surface_component_accepts_standalone_tiling_and_flags() {
        let command = structured_command(serde_json::json!({
            "tiling": "2,4",
            "unlit": true,
            "double_sided": true
        }));
        let mut node = SceneNode::new("Surface");
        apply_scene_components(&command, &mut node, "game.update").expect("surface should parse");

        assert_eq!(node.surface.texture_tiling, [2.0, 4.0]);
        assert!(node.surface.unlit);
        assert!(node.surface.double_sided);
    }

    #[test]
    fn surface_component_parses_alpha_modes_and_cutoff() {
        for (mode, expected) in [
            ("opaque", raf_core::scene::MaterialAlphaMode::Opaque),
            ("mask", raf_core::scene::MaterialAlphaMode::Mask),
            ("blend", raf_core::scene::MaterialAlphaMode::Blend),
        ] {
            let command = structured_command(serde_json::json!({
                "surface": {"alpha_mode": mode, "alpha_cutoff": 0.37}
            }));
            let mut node = SceneNode::new("Surface");
            apply_scene_components(&command, &mut node, "game.update")
                .expect("surface alpha should parse");
            assert_eq!(node.surface.alpha_mode, expected);
            assert_eq!(node.surface.alpha_cutoff, 0.37);
        }

        let invalid = structured_command(serde_json::json!({
            "surface": {"alpha_mode": "translucent"}
        }));
        let mut node = SceneNode::new("Surface");
        let error = apply_scene_components(&invalid, &mut node, "game.add")
            .expect_err("unknown surface alpha mode must fail");
        assert!(error.contains("surface.alpha_mode"));
        assert_eq!(
            node.surface.alpha_mode,
            raf_core::scene::MaterialAlphaMode::Opaque
        );
    }

    #[test]
    fn surface_component_rejects_alpha_cutoff_outside_unit_interval() {
        let command = structured_command(serde_json::json!({
            "surface": {"alpha_cutoff": 1.01}
        }));
        let mut node = SceneNode::new("Surface");
        let error = apply_scene_components(&command, &mut node, "game.add")
            .expect_err("out-of-range surface cutoff must fail");
        assert!(error.contains("surface is invalid"));
        assert_eq!(node.surface, SurfaceStyle::default());
    }

    #[test]
    fn surface_component_null_restores_the_default_style() {
        let command = structured_command(serde_json::json!({"surface": null}));
        let mut node = SceneNode::new("Surface");
        node.surface = SurfaceStyle {
            texture_tiling: [4.0, 4.0],
            unlit: true,
            double_sided: true,
            ..SurfaceStyle::default()
        };
        apply_scene_components(&command, &mut node, "game.update").expect("surface should reset");

        assert_eq!(node.surface, SurfaceStyle::default());
    }

    #[test]
    fn surface_component_rejects_invalid_tiling() {
        let command = structured_command(serde_json::json!({
            "surface": {"tiling": [0.0, 2.0]}
        }));
        let mut node = SceneNode::new("Surface");
        let error = apply_scene_components(&command, &mut node, "game.add")
            .expect_err("zero tiling must fail validation");

        assert!(error.contains("surface"));
        assert_eq!(node.surface, SurfaceStyle::default());
    }

    #[test]
    fn surface_component_rejects_invalid_pivot() {
        let command = structured_command(serde_json::json!({"pivot": "middle"}));
        let mut node = SceneNode::new("Surface");
        let error = apply_scene_components(&command, &mut node, "game.add")
            .expect_err("unknown pivot must fail");

        assert!(error.contains("pivot"));
        assert_eq!(node.pivot, PivotMode::Center);
    }

    #[test]
    fn material_component_attaches_updates_and_clears() {
        let attach = structured_command(serde_json::json!({
            "material": {
                "path": "assets/materials/steel.rafmat",
                "asset": {
                    "name": "Steel",
                    "albedo": [0.5, 0.5, 0.5, 1.0],
                    "metallic": 0.9,
                    "roughness": 0.25,
                    "alpha_mode": "mask",
                    "alpha_cutoff": 0.4,
                    "base_color_texture": "assets/textures/steel.png"
                }
            }
        }));
        let mut node = SceneNode::new("Material");
        apply_scene_components(&attach, &mut node, "game.add").expect("material should parse");

        let material = node.material.as_ref().expect("material attached");
        assert_eq!(material.path.as_deref(), Some("materials/steel.rafmat"));
        assert_eq!(
            material.asset.base_color_texture.as_deref(),
            Some("textures/steel.png")
        );
        assert_eq!(
            material.asset.alpha_mode,
            raf_core::scene::MaterialAlphaMode::Mask
        );
        assert_eq!(material.asset.alpha_cutoff, 0.4);

        let update = structured_command(serde_json::json!({
            "material": {"metallic": 0.35, "roughness": 0.65}
        }));
        apply_scene_components(&update, &mut node, "game.update").expect("material should update");
        let material = node.material.as_ref().expect("material remains attached");
        assert_eq!(material.asset.metallic, 0.35);
        assert_eq!(material.asset.roughness, 0.65);

        let clear = structured_command(serde_json::json!({"material": null}));
        apply_scene_components(&clear, &mut node, "game.update").expect("material should clear");
        assert!(node.material.is_none());
    }

    #[test]
    fn material_component_accepts_bare_asset_and_rejects_invalid_references() {
        let bare = structured_command(serde_json::json!({
            "material": {
                "albedo": [0.2, 0.4, 0.6, 1.0],
                "metallic": 0.3,
                "roughness": 0.7,
                "emissive": [0.1, 0.0, 0.0]
            }
        }));
        let mut node = SceneNode::new("Material");
        apply_scene_components(&bare, &mut node, "game.add")
            .expect("bare MaterialAsset should parse");
        let material = node.material.as_ref().expect("material attached");
        assert!(material.path.is_none());
        assert_eq!(material.asset.metallic, 0.3);
        assert_eq!(material.asset.emissive, [0.1, 0.0, 0.0]);

        let embedded = structured_command(serde_json::json!({
            "material": {"base_color_texture": "embedded:image/0"}
        }));
        let error = apply_scene_components(&embedded, &mut node, "game.update")
            .expect_err("embedded textures cannot be resolved");
        assert!(error.contains("embedded"));
        assert!(error.contains("cannot resolve"));

        let invalid_factor = structured_command(serde_json::json!({
            "material": {"metallic": 1.5}
        }));
        let error = apply_scene_components(&invalid_factor, &mut node, "game.update")
            .expect_err("metallic above one must fail");
        assert!(error.contains("metallic"));

        let invalid_alpha = structured_command(serde_json::json!({
            "material": {"alpha_mode": "invalid"}
        }));
        let error = apply_scene_components(&invalid_alpha, &mut node, "game.update")
            .expect_err("unknown alpha mode must fail");
        assert!(error.contains("material"));

        let double_assets = structured_command(serde_json::json!({
            "material": {"base_color_texture": "assets/assets/steel.png"}
        }));
        let error = apply_scene_components(&double_assets, &mut node, "game.update")
            .expect_err("double assets prefix must fail");
        assert!(error.contains("assets/assets"));
        assert_eq!(node.material.as_ref().unwrap().asset.metallic, 0.3);
    }

    #[test]
    fn material_locales_are_valid_json_with_required_keys() {
        const KEYS: &[&str] = &[
            "app.material_v2",
            "app.material_attached",
            "app.material_absent",
            "app.material_attach",
            "app.material_remove",
            "app.material_metallic",
            "app.material_roughness",
            "app.material_alpha_mode",
            "app.material_alpha_opaque",
            "app.material_alpha_mask",
            "app.material_alpha_blend",
            "runtime.material_json",
            "runtime.material_hint",
            "runtime.invalid_material",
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
    }

    #[test]
    fn terrain_locales_are_valid_json_with_required_keys() {
        const KEYS: &[&str] = &[
            "app.terrain",
            "app.terrain_attached",
            "app.terrain_absent",
            "app.terrain_attach",
            "app.terrain_remove",
            "app.terrain_asset",
            "runtime.terrain_json",
            "runtime.terrain_hint",
            "runtime.invalid_terrain",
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
    }

    #[test]
    fn terrain_component_attaches_updates_and_clears() {
        let attach = structured_command(serde_json::json!({
            "terrain": {
                "asset": "assets/terrain/hills.rterrain",
                "seed": 7,
                "lod_bias": 0.5,
                "view_distance_m": 512.0,
                "collision": false,
                "height_exaggeration": 1.5
            }
        }));
        let mut node = SceneNode::new("Terrain");
        apply_scene_components(&attach, &mut node, "game.add").expect("terrain should parse");

        let terrain = node.terrain.as_ref().expect("terrain attached");
        assert_eq!(terrain.asset.as_str(), "terrain/hills.rterrain");
        assert_eq!(terrain.seed, 7);
        assert_eq!(terrain.lod_bias, 0.5);
        assert_eq!(terrain.view_distance_m, 512.0);
        assert!(!terrain.collision);
        assert_eq!(terrain.height_exaggeration, 1.5);

        let update = structured_command(serde_json::json!({
            "terrain": {
                "asset": "terrain/hills.rterrain",
                "view_distance_m": 2048.0,
                "collision": true
            }
        }));
        apply_scene_components(&update, &mut node, "game.update").expect("terrain should update");
        let terrain = node.terrain.as_ref().expect("terrain remains attached");
        assert_eq!(terrain.asset.as_str(), "terrain/hills.rterrain");
        assert_eq!(terrain.view_distance_m, 2048.0);
        assert!(terrain.collision);

        let clear = structured_command(serde_json::json!({"terrain": null}));
        apply_scene_components(&clear, &mut node, "game.update").expect("terrain should clear");
        assert!(node.terrain.is_none());
    }

    #[test]
    fn terrain_component_rejects_invalid_references_and_bounds() {
        let mut node = SceneNode::new("Terrain");
        let double_assets = structured_command(serde_json::json!({
            "terrain": {"asset": "assets/assets/terrain/hills.rterrain"}
        }));
        let error = apply_scene_components(&double_assets, &mut node, "game.add")
            .expect_err("double assets prefix must fail");
        assert!(error.contains("assets/assets"));
        assert!(node.terrain.is_none());

        let wrong_extension = structured_command(serde_json::json!({
            "terrain": {"asset": "terrain/hills.json"}
        }));
        let error = apply_scene_components(&wrong_extension, &mut node, "game.add")
            .expect_err("only .rterrain documents are accepted");
        assert!(error.contains(".rterrain") || error.contains("must use one of"));

        let bad_bias = structured_command(serde_json::json!({
            "terrain": {"asset": "terrain/hills.rterrain", "lod_bias": 9.0}
        }));
        let error = apply_scene_components(&bad_bias, &mut node, "game.add")
            .expect_err("lod bias outside the supported range must fail");
        assert!(error.contains("lod_bias"));
    }

    #[test]
    fn terrain_component_requires_the_document_when_a_project_is_bound() {
        let root = std::env::temp_dir().join(format!(
            "raf-editor-terrain-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(root.join("assets").join("terrain")).unwrap();
        let _guard = crate::commands::game::bind_project_root(Some(root.clone()));
        let mut node = SceneNode::new("Terrain");

        let missing = structured_command(serde_json::json!({
            "terrain": {"asset": "terrain/missing.rterrain"}
        }));
        let error = apply_scene_components(&missing, &mut node, "game.add")
            .expect_err("a project-bound terrain asset must exist");
        assert!(error.contains("was not found"));
        assert!(node.terrain.is_none());

        std::fs::write(root.join("assets").join("terrain/hills.rterrain"), "{}").unwrap();
        let existing = structured_command(serde_json::json!({
            "terrain": {"asset": "assets/terrain/hills.rterrain"}
        }));
        apply_scene_components(&existing, &mut node, "game.add")
            .expect("an existing project terrain asset should attach");
        assert_eq!(
            node.terrain.as_ref().map(|terrain| terrain.asset.as_str()),
            Some("terrain/hills.rterrain")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    fn sample_joint(kind: &str, target: uuid::Uuid) -> serde_json::Value {
        serde_json::json!({
            "target": target.to_string(),
            "kind": kind,
            "local_anchor": [0.0, 0.0, 0.0],
            "target_anchor": [0.0, 0.0, 0.0],
            "local_axis": [1.0, 0.0, 0.0],
            "target_axis": [1.0, 0.0, 0.0],
            "limits": null,
            "motor": null,
            "rest_length": 2.0,
            "stiffness": 20.0,
            "damping": 2.0,
            "break_impulse": null,
            "motor_target": 0.25,
            "twist_limits": [-0.5, 0.5],
            "break_force": 100.0
        })
    }

    #[test]
    fn game_add_accepts_vehicle_and_extended_physics_joints() {
        let target = uuid::Uuid::new_v4();
        let vehicle =
            serde_json::to_value(raf_core::scene::joint::VehicleConfig::default()).unwrap();
        let command = structured_command(serde_json::json!({
            "vehicle": vehicle,
            "physics_joints": [
                sample_joint("Rope", target),
                sample_joint("ConeTwist", target),
                sample_joint("Breakable", target)
            ]
        }));
        let mut node = SceneNode::new("Car");
        apply_scene_components(&command, &mut node, "game.add").expect("vehicle and joints parse");

        let vehicle = node.vehicle.as_ref().expect("vehicle assigned");
        assert_eq!(vehicle.wheels.len(), 4);
        assert!(vehicle.wheels.iter().any(|wheel| wheel.steer));
        assert_eq!(node.physics_joints.len(), 3);
        assert_eq!(
            node.physics_joints[1].kind,
            raf_core::scene::joint::JointKind::ConeTwist
        );
        assert_eq!(node.physics_joints[0].motor_target, Some(0.25));
        assert_eq!(node.physics_joints[0].break_force, Some(100.0));
    }

    #[test]
    fn game_update_rejects_invalid_vehicle_and_physics_joints() {
        let mut node = SceneNode::new("Car");
        let bad_vehicle = structured_command(serde_json::json!({"vehicle": {"wheels": []}}));
        let error = apply_scene_components(&bad_vehicle, &mut node, "game.update")
            .expect_err("an empty wheel set must fail");
        assert!(error.contains("vehicle"));
        assert!(node.vehicle.is_none());

        let mut bad_joint = sample_joint("Rope", uuid::Uuid::new_v4());
        bad_joint["rest_length"] = serde_json::json!(-1.0);
        let bad_joints = structured_command(serde_json::json!({"physics_joints": [bad_joint]}));
        let error = apply_scene_components(&bad_joints, &mut node, "game.update")
            .expect_err("negative rest length must fail");
        assert!(error.contains("physics_joints"));
        assert!(node.physics_joints.is_empty());

        let own_uuid = node.uuid;
        let self_joint = structured_command(serde_json::json!({
            "physics_joints": [sample_joint("Fixed", own_uuid)]
        }));
        let error = apply_scene_components(&self_joint, &mut node, "game.update")
            .expect_err("self target must fail");
        assert!(error.contains("own owner"));

        let too_many = (0..raf_core::scene::joint::MAX_JOINTS_PER_BODY + 1)
            .map(|_| sample_joint("Fixed", uuid::Uuid::new_v4()))
            .collect::<Vec<_>>();
        let too_many = structured_command(serde_json::json!({"physics_joints": too_many}));
        let error = apply_scene_components(&too_many, &mut node, "game.update")
            .expect_err("joint budget must fail");
        assert!(error.contains("at most"));
    }
}
