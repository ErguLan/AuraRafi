//! Command translation for the native RafUI editor.
//!
//! This module is intentionally a boundary, not a second editor runtime. RafUI,
//! menus and context actions emit the same small set of intents; this file
//! translates those intents into operations owned by [`NativeEditorRuntime`].

use raf_core::project::{EditorViewMode, Project};
use raf_core::scene::{Primitive, SceneGraph, SceneNodeId};

use crate::color_math::{hsv_to_node_color, rgb_to_hsv, HsvColor};
use crate::commands::game::{GameCommandContext, GameViewportPort, SceneSelectionState};
use crate::commands::output::{CommandLevel, CommandOutput};
use crate::commands::parser::{parse_console_input, ParsedInput};
use crate::native_editor_runtime::NativeEditorRuntime;
use crate::native_project_controller::save_project_document;
use crate::native_workbench::NativeWorkbenchIntent;

fn apply_inspector_commit(
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    target: SceneNodeId,
    field: &str,
    value: &str,
) -> Option<CommandOutput> {
    if !scene.is_valid_node(target) {
        return None;
    }
    if let Some(field) = field.strip_prefix("particle.") {
        if field == "asset" {
            let path = value.trim().replace('\\', "/");
            let valid = !path.is_empty()
                && path.len() <= 256
                && !path.starts_with('/')
                && path.ends_with(".rafparticle")
                && !path.split('/').any(|part| part == ".." || part.is_empty());
            if !valid {
                return Some(CommandOutput::error(
                    raf_core::i18n::t("app.particle_system", runtime.ui_language),
                    "particle asset path must be a project-relative .rafparticle file",
                ));
            }
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(target) {
                    if let Some(component) = node.particle_system.as_mut() {
                        component.asset = path;
                    }
                }
            });
        }
        return None;
    }
    if let Some(field) = field.strip_prefix("physics.") {
        if field == "joints" {
            let joints: Option<Vec<raf_core::scene::joint::PhysicsJoint>> = (value.len() <= 32768)
                .then(|| serde_json::from_str(value).ok())
                .flatten();
            let owner = scene.get(target).map(|node| node.uuid)?;
            let valid = joints.as_ref().is_some_and(|joints| {
                joints.len() <= raf_core::scene::joint::MAX_JOINTS_PER_BODY
                    && joints.iter().all(|joint| {
                        joint.is_valid()
                            && joint.target != owner
                            && scene
                                .iter()
                                .filter(|(id, node)| {
                                    scene.is_valid_node(*id) && node.uuid == joint.target
                                })
                                .count()
                                == 1
                    })
            });
            if !valid {
                return Some(CommandOutput::error(
                    raf_core::i18n::t("app.physics", runtime.ui_language),
                    raf_core::i18n::t("runtime.invalid_physics_joints", runtime.ui_language),
                ));
            }
            let joints = joints.unwrap();
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(target) {
                    node.physics_joints = joints;
                }
            });
            return None;
        }
        if field == "vehicle" {
            let raw = value.trim();
            if raw.is_empty() || raw == "null" {
                runtime.mutate_scene(scene, |scene| {
                    if let Some(node) = scene.get_mut(target) {
                        node.vehicle = None;
                    }
                });
                return None;
            }
            if raw.len() > 32768 {
                return Some(CommandOutput::error(
                    raf_core::i18n::t("app.physics", runtime.ui_language),
                    raf_core::i18n::t("runtime.invalid_vehicle", runtime.ui_language),
                ));
            }
            let vehicle: raf_core::scene::joint::VehicleConfig = match serde_json::from_str(raw) {
                Ok(vehicle) => vehicle,
                Err(_) => {
                    return Some(CommandOutput::error(
                        raf_core::i18n::t("app.physics", runtime.ui_language),
                        raf_core::i18n::t("runtime.invalid_vehicle", runtime.ui_language),
                    ))
                }
            };
            if vehicle.validate().is_err() {
                return Some(CommandOutput::error(
                    raf_core::i18n::t("app.physics", runtime.ui_language),
                    raf_core::i18n::t("runtime.invalid_vehicle", runtime.ui_language),
                ));
            }
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(target) {
                    node.vehicle = Some(vehicle);
                }
            });
            return None;
        }
        let unsigned = value.trim().parse::<u32>().ok();
        let scalar = value.trim().parse::<f32>().ok().filter(|v| v.is_finite());
        let valid = match field {
            "mass" => scalar.is_some_and(|v| v > 0.0),
            "friction" => scalar.is_some_and(|v| (0.0..=4.0).contains(&v)),
            "restitution" => scalar.is_some_and(|v| (0.0..=1.0).contains(&v)),
            "angular_damping" => scalar.is_some_and(|v| (0.0..=10.0).contains(&v)),
            "gravity_scale" => scalar.is_some_and(|v| (-10.0..=10.0).contains(&v)),
            "wind_area_m2" => {
                scalar.is_some_and(|v| (0.0..=raf_core::environment::MAX_WIND_AREA_M2).contains(&v))
            }
            "collision_layer" | "collision_mask" => unsigned.is_some(),
            _ => false,
        };
        if !valid {
            return Some(CommandOutput::error(
                raf_core::i18n::t("app.physics", runtime.ui_language),
                raf_core::i18n::t("runtime.invalid_physics_field", runtime.ui_language),
            ));
        }
        runtime.mutate_scene(scene, |scene| {
            if let Some(node) = scene.get_mut(target) {
                match field {
                    "mass" => node.rigid_body.mass = scalar.unwrap(),
                    "friction" => node.rigid_body.friction = scalar.unwrap(),
                    "restitution" => node.rigid_body.restitution = scalar.unwrap(),
                    "angular_damping" => node.rigid_body.angular_damping = scalar.unwrap(),
                    "gravity_scale" => node.rigid_body.gravity_scale = scalar.unwrap(),
                    "wind_area_m2" => node.rigid_body.wind_area_m2 = scalar.unwrap(),
                    "collision_layer" => node.collider.collision_layer = unsigned.unwrap(),
                    "collision_mask" => node.collider.collision_mask = unsigned.unwrap(),
                    _ => {}
                }
            }
        });
        return None;
    }
    if field.starts_with("inventory.") {
        use raf_core::scene::inventory::{Container, ItemDefinition, ItemInstance, Slot};
        let node = scene.get(target)?;
        let mut item = node.item.clone();
        let mut container = node.container.clone();
        let invalid = || CommandOutput::error(
            raf_core::i18n::t("app.inventory_section", runtime.ui_language),
            raf_core::i18n::t("app.inventory_invalid", runtime.ui_language),
        );
        let raw = value.trim();
        match field {
            "inventory.item.remove" => item = None,
            "inventory.container.remove" => container = None,
            "inventory.item.attach" if item.is_none() => {
                item = Some(ItemInstance::with_definition(ItemDefinition::new(node.uuid.to_string()),1));
            }
            "inventory.container.attach" if container.is_none() => {
                container = Some(Container::new(vec![Slot::new("any",999)],true));
            }
            "inventory.definition" => {
                let current = item.as_mut()?;
                let definition = if raw.to_ascii_lowercase().ends_with(".rafitem") {
                    let Some(asset) = project.and_then(|p| raf_assets::item_document::load(&p.path,raw).ok()) else { return Some(invalid()); };
                    asset
                } else {
                    let mut definition = current.definition_data.clone().unwrap_or_default();
                    definition.id = raw.to_string();
                    definition
                };
                current.definition = definition.id.clone();
                current.definition_data = Some(definition);
            }
            "inventory.count" => {
                let Ok(count) = raw.parse() else { return Some(invalid()); };
                item.as_mut()?.count = count;
            }
            "inventory.price" => {
                let Ok(price) = raw.parse() else { return Some(invalid()); };
                let current = item.as_mut()?;
                current.definition_data.get_or_insert_with(|| ItemDefinition::new(current.definition.clone())).price = price;
            }
            _ => return None,
        }
        if item.as_ref().is_some_and(|v| v.validate().is_err()) { return Some(invalid()); }
        if item != node.item || container != node.container {
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(target) {
                    node.item = item;
                    node.container = container;
                }
            });
        }
        return None;
    }
    if field == "terrain" {
        let raw = value.trim();
        if raw.is_empty() || raw.eq_ignore_ascii_case("null") {
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(target) {
                    node.terrain = None;
                }
            });
            return None;
        }
        if raw.len() > 32768 {
            return Some(CommandOutput::error(
                raf_core::i18n::t("app.terrain", runtime.ui_language),
                raf_core::i18n::t("runtime.invalid_terrain", runtime.ui_language),
            ));
        }
        let parsed = match serde_json::from_str::<serde_json::Value>(raw) {
            Ok(parsed) => parsed,
            Err(_) => {
                return Some(CommandOutput::error(
                    raf_core::i18n::t("app.terrain", runtime.ui_language),
                    raf_core::i18n::t("runtime.invalid_terrain", runtime.ui_language),
                ))
            }
        };
        let terrain = match crate::commands::game::parse_terrain_component(&parsed, "inspector") {
            Ok(terrain) => terrain,
            Err(_) => {
                return Some(CommandOutput::error(
                    raf_core::i18n::t("app.terrain", runtime.ui_language),
                    raf_core::i18n::t("runtime.invalid_terrain", runtime.ui_language),
                ))
            }
        };
        runtime.mutate_scene(scene, |scene| {
            if let Some(node) = scene.get_mut(target) {
                node.terrain = terrain;
            }
        });
        return None;
    }
    if field == "material" {
        let raw = value.trim();
        if raw.is_empty() {
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(target) {
                    node.material = None;
                }
            });
            return None;
        }
        let parsed = match serde_json::from_str::<serde_json::Value>(raw) {
            Ok(parsed) if raw.len() <= 32768 => parsed,
            _ => {
                return Some(CommandOutput::error(
                    raf_core::i18n::t("app.material_v2", runtime.ui_language),
                    raf_core::i18n::t("runtime.invalid_material", runtime.ui_language),
                ))
            }
        };
        let material = match crate::commands::game::parse_material_component(&parsed, "inspector") {
            Ok(material) => material,
            Err(_) => {
                return Some(CommandOutput::error(
                    raf_core::i18n::t("app.material_v2", runtime.ui_language),
                    raf_core::i18n::t("runtime.invalid_material", runtime.ui_language),
                ))
            }
        };
        runtime.mutate_scene(scene, |scene| {
            if let Some(node) = scene.get_mut(target) {
                node.material = material;
            }
        });
        return None;
    }
    if field == "billboard" {
        return crate::native_billboard_ui::apply_inspector_commit(runtime, scene, target, value);
    }
    if let Some(slot_label) = field.strip_prefix("material.slot.") {
        let Some(slot) = crate::commands::game::material_texture_slot_from_label(slot_label) else {
            return Some(CommandOutput::error(
                raf_core::i18n::t("app.material_v2", runtime.ui_language),
                raf_core::i18n::t("runtime.invalid_material_document", runtime.ui_language),
            ));
        };
        let Some(project) = project else {
            return Some(CommandOutput::error(
                raf_core::i18n::t("app.material_v2", runtime.ui_language),
                raf_core::i18n::t("runtime.invalid_material_document", runtime.ui_language),
            ));
        };
        let Some(mut material) = scene.get(target).and_then(|node| node.material.clone()) else {
            return Some(CommandOutput::error(
                raf_core::i18n::t("app.material_v2", runtime.ui_language),
                raf_core::i18n::t("runtime.invalid_material_document", runtime.ui_language),
            ));
        };
        let reference = value.trim();
        let reference = (!reference.is_empty()).then_some(reference);
        return match crate::commands::game::set_material_texture_slot(
            &project.path,
            &mut material,
            slot,
            reference,
        ) {
            Ok(_) => {
                runtime.mutate_scene(scene, |scene| {
                    if let Some(node) = scene.get_mut(target) {
                        node.material = Some(material.clone());
                    }
                });
                None
            }
            Err(error) => Some(CommandOutput::error(
                raf_core::i18n::t("app.material_v2", runtime.ui_language),
                error,
            )),
        };
    }
    if field == "material.document" {
        let Some(project) = project else {
            return Some(CommandOutput::error(
                raf_core::i18n::t("app.material_v2", runtime.ui_language),
                raf_core::i18n::t("runtime.invalid_material_document", runtime.ui_language),
            ));
        };
        let reference = value.trim();
        if reference.is_empty() {
            if scene
                .get(target)
                .and_then(|node| node.material.as_ref())
                .is_some_and(|material| material.path.is_some())
            {
                runtime.mutate_scene(scene, |scene| {
                    if let Some(material) = scene
                        .get_mut(target)
                        .and_then(|node| node.material.as_mut())
                    {
                        material.path = None;
                    }
                });
            }
            return None;
        }
        return match crate::commands::game::load_material_for_node(&project.path, reference) {
            Ok((path, asset)) => {
                runtime.mutate_scene(scene, |scene| {
                    if let Some(node) = scene.get_mut(target) {
                        node.material = Some(raf_core::scene::MaterialRef {
                            path: Some(path.clone()),
                            asset: asset.clone(),
                        });
                    }
                });
                None
            }
            Err(error) => Some(CommandOutput::error(
                raf_core::i18n::t("app.material_v2", runtime.ui_language),
                error,
            )),
        };
    }
    if field == "material.save" {
        let Some(project) = project else {
            return Some(CommandOutput::error(
                raf_core::i18n::t("app.material_v2", runtime.ui_language),
                raf_core::i18n::t("runtime.invalid_material_document", runtime.ui_language),
            ));
        };
        let reference = value.trim();
        if reference.is_empty() {
            return Some(CommandOutput::error(
                raf_core::i18n::t("app.material_v2", runtime.ui_language),
                raf_core::i18n::t("runtime.invalid_material_document", runtime.ui_language),
            ));
        }
        let Some(asset) = scene
            .get(target)
            .and_then(|node| node.material.as_ref())
            .map(|material| material.asset.clone())
        else {
            return Some(CommandOutput::error(
                raf_core::i18n::t("app.material_v2", runtime.ui_language),
                raf_core::i18n::t("runtime.invalid_material_document", runtime.ui_language),
            ));
        };
        return match crate::commands::game::save_material_for_node(
            &project.path,
            reference,
            &asset,
            false,
        ) {
            Ok((path, asset)) => {
                runtime.mutate_scene(scene, |scene| {
                    if let Some(node) = scene.get_mut(target) {
                        node.material = Some(raf_core::scene::MaterialRef {
                            path: Some(path.clone()),
                            asset: asset.clone(),
                        });
                    }
                });
                None
            }
            Err(error) => Some(CommandOutput::error(
                raf_core::i18n::t("app.material_v2", runtime.ui_language),
                error,
            )),
        };
    }
    if let Some(axis) = field.strip_prefix("size.") {
        let node = scene.get(target)?;
        let axis = match axis {
            "x" => 0,
            "y" => 1,
            "z" => 2,
            _ => return None,
        };
        let mut size = node.primitive.dimensions(node.scale);
        let Some(dimension) = value.trim().parse::<f32>().ok().filter(|v| v.is_finite()) else {
            return Some(CommandOutput::error(
                raf_core::i18n::t("app.dimensions", runtime.ui_language),
                "commands.error.dimensions_invalid",
            ));
        };
        size[axis] = dimension;
        let command = format!(
            "/game.update target={} size=[{},{},{}]",
            node.uuid, size.x, size.y, size.z
        );
        let before = scene.clone();
        let output = apply_console_command(runtime, scene, None, &command);
        if output.changed {
            runtime.record_scene_change(before, scene);
        }
        return Some(output);
    }
    if let Some(field) = field.strip_prefix("audio.") {
        let mut source = scene
            .get(target)
            .map(|node| node.audio_source.clone())
            .unwrap_or_default();
        match field {
            "clip" => {
                let normalized = value.trim().replace('\\', "/");
                if !normalized.is_empty()
                    && (normalized.starts_with('/')
                        || normalized.contains(':')
                        || normalized
                            .split('/')
                            .any(|part| part.is_empty() || part == "." || part == "..")
                        || !matches!(
                            std::path::Path::new(&normalized)
                                .extension()
                                .and_then(|extension| extension.to_str())
                                .map(str::to_ascii_lowercase)
                                .as_deref(),
                            Some("wav") | Some("mp3") | Some("ogg") | Some("flac")
                        ))
                {
                    return Some(CommandOutput::error(
                        "Audio",
                        "Use a project-relative .wav/.mp3/.ogg/.flac path.",
                    ));
                }
                source.clip = raf_core::scene::normalize_reference(normalized);
                if !source.clip.is_empty() {
                    source.enabled = true;
                }
            }
            "bus" => {
                let Some(bus) = raf_core::scene::AudioBus::from_slug(&value) else {
                    return Some(CommandOutput::error(
                        "Audio",
                        "Bus must be master, music, sfx, voice or ambient.",
                    ));
                };
                source.bus = bus;
            }
            "min_distance" | "max_distance" => {
                let Some(value) = value
                    .trim()
                    .parse::<f32>()
                    .ok()
                    .filter(|value| value.is_finite())
                else {
                    return Some(CommandOutput::error("Audio", "Enter a finite distance."));
                };
                if field == "min_distance" {
                    source.min_distance = value;
                } else {
                    source.max_distance = value;
                }
            }
            _ => return None,
        }
        if let Err(error) = source.validate() {
            return Some(CommandOutput::error("Audio", error));
        }
        runtime.mutate_scene(scene, |scene| {
            if let Some(node) = scene.get_mut(target) {
                node.audio_source = source;
            }
        });
        return None;
    }
    if let Some(field) = field.strip_prefix("light.") {
        let mut light = scene
            .get(target)
            .and_then(|node| node.light.clone())
            .unwrap_or_default();
        match field {
            "intensity" | "range" => {
                let Some(value) = value.trim().parse::<f32>().ok().filter(|v| v.is_finite()) else {
                    return Some(CommandOutput::error(
                        "Light",
                        "Enter a finite numeric value.",
                    ));
                };
                if field == "intensity" {
                    light.intensity = value;
                } else {
                    light.range = value;
                }
            }
            "color" => {
                let Some(color) = parse_hex_light_color(value) else {
                    return Some(CommandOutput::error("Light", "Use #RRGGBB."));
                };
                light.color = color;
            }
            _ => return None,
        }
        if let Err(error) = light.validate() {
            return Some(CommandOutput::error("Light", error));
        }
        runtime.mutate_scene(scene, |scene| {
            if let Some(node) = scene.get_mut(target) {
                node.light = Some(light);
            }
        });
        return None;
    }
    if let Some(field) = field.strip_prefix("camera.") {
        let key = if field == "fov_degrees" { "fov" } else { field };
        let Some(value) = value.trim().parse::<f32>().ok().filter(|v| v.is_finite()) else {
            return Some(CommandOutput::error(
                "Camera lens",
                "Enter a finite numeric value.",
            ));
        };
        let command = format!(
            "/game.camera action=set target={} {key}={value}",
            scene.get(target).expect("live node").uuid
        );
        let before = scene.clone();
        let output = apply_console_command(runtime, scene, None, &command);
        if matches!(output.level, CommandLevel::Error) {
            return Some(output);
        } else {
            runtime.record_scene_change(before, scene);
        }
        return None;
    }
    let parsed = value.trim().parse::<f32>().ok();
    runtime.mutate_scene(scene, |scene| {
        let Some(node) = scene.get_mut(target) else {
            return;
        };
        match field {
            "name" => {
                let name = value.trim();
                if !name.is_empty() {
                    node.name = name.to_string();
                }
            }
            "color" => {
                if let Some(color) = parse_node_color(value) {
                    node.color = color;
                }
            }
            "position.x" => {
                if let Some(value) = parsed {
                    node.position.x = value;
                }
            }
            "position.y" => {
                if let Some(value) = parsed {
                    node.position.y = value;
                }
            }
            "position.z" => {
                if let Some(value) = parsed {
                    node.position.z = value;
                }
            }
            "rotation.x" => {
                if let Some(value) = parsed {
                    node.rotation.x = value;
                }
            }
            "rotation.y" => {
                if let Some(value) = parsed {
                    node.rotation.y = value;
                }
            }
            "rotation.z" => {
                if let Some(value) = parsed {
                    node.rotation.z = value;
                }
            }
            "velocity.x" => {
                if let Some(value) = parsed.filter(|value| value.is_finite()) {
                    node.rigid_body.velocity.x = value;
                }
            }
            "velocity.y" => {
                if let Some(value) = parsed.filter(|value| value.is_finite()) {
                    node.rigid_body.velocity.y = value;
                }
            }
            "velocity.z" => {
                if let Some(value) = parsed.filter(|value| value.is_finite()) {
                    node.rigid_body.velocity.z = value;
                }
            }
            "angular_velocity.x" => {
                if let Some(value) = parsed.filter(|value| value.is_finite()) {
                    node.rigid_body.angular_velocity.x = value;
                }
            }
            "angular_velocity.y" => {
                if let Some(value) = parsed.filter(|value| value.is_finite()) {
                    node.rigid_body.angular_velocity.y = value;
                }
            }
            "angular_velocity.z" => {
                if let Some(value) = parsed.filter(|value| value.is_finite()) {
                    node.rigid_body.angular_velocity.z = value;
                }
            }
            "scale.x" => {
                if let Some(value) = parsed.filter(|value| value.abs() > f32::EPSILON) {
                    node.scale.x = value;
                }
            }
            "scale.y" => {
                if let Some(value) = parsed.filter(|value| value.abs() > f32::EPSILON) {
                    node.scale.y = value;
                }
            }
            "scale.z" => {
                if let Some(value) = parsed.filter(|value| value.abs() > f32::EPSILON) {
                    node.scale.z = value;
                }
            }
            _ => {}
        }
    });
    None
}

fn parse_node_color(value: &str) -> Option<raf_core::scene::NodeColor> {
    let hex = value.trim().trim_start_matches('#');
    let digits = match hex.len() {
        6 | 8 => hex,
        _ => return None,
    };
    let parse = |range: std::ops::Range<usize>| u8::from_str_radix(&digits[range], 16).ok();
    Some(raf_core::scene::NodeColor::rgba(
        parse(0..2)?,
        parse(2..4)?,
        parse(4..6)?,
        if digits.len() == 8 { parse(6..8)? } else { 255 },
    ))
}

fn parse_hex_light_color(value: &str) -> Option<[u8; 3]> {
    let hex = value.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let parse = |range: std::ops::Range<usize>| u8::from_str_radix(&hex[range], 16).ok();
    Some([parse(0..2)?, parse(2..4)?, parse(4..6)?])
}

fn validate_project_texture_path(value: &str) -> Option<Option<String>> {
    if value.is_empty() {
        return Some(None);
    }
    let normalized = value.replace('\\', "/");
    if normalized.starts_with('/')
        || normalized.contains(':')
        || normalized
            .split('/')
            .any(|component| component.is_empty() || matches!(component, "." | ".."))
    {
        return None;
    }
    let extension = std::path::Path::new(&normalized)
        .extension()
        .and_then(|extension| extension.to_str())?
        .to_ascii_lowercase();
    matches!(
        extension.as_str(),
        "png" | "jpg" | "jpeg" | "bmp" | "tga" | "webp"
    )
    .then_some(Some(normalized))
}

fn parse_collider_type(value: &str) -> Option<raf_core::scene::ColliderType> {
    match value.trim().to_ascii_lowercase().as_str() {
        "none" => Some(raf_core::scene::ColliderType::None),
        "aabb" | "aabb collider" => Some(raf_core::scene::ColliderType::Aabb),
        "convexhull" | "convex hull" => Some(raf_core::scene::ColliderType::ConvexHull),
        "meshcollider" | "mesh collider" | "mesh" => {
            Some(raf_core::scene::ColliderType::MeshCollider)
        }
        _ => None,
    }
}

fn parse_body_type(value: &str) -> Option<raf_core::scene::RigidBodyType> {
    match value.trim().to_ascii_lowercase().as_str() {
        "static" => Some(raf_core::scene::RigidBodyType::Static),
        "dynamic" => Some(raf_core::scene::RigidBodyType::Dynamic),
        "kinematic" => Some(raf_core::scene::RigidBodyType::Kinematic),
        _ => None,
    }
}

fn apply_console_command(
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    raw: &str,
) -> CommandOutput {
    let parsed = match parse_console_input(raw) {
        Ok(ParsedInput::Command(command)) => command,
        Ok(ParsedInput::Message(message)) => {
            return CommandOutput::info(
                "Console",
                vec![message],
                serde_json::json!({"ok": true, "kind": "message"}),
            );
        }
        Err(error) => return CommandOutput::error("Console command", error),
    };

    if matches!(parsed.name.as_str(), "help" | "commands") {
        return CommandOutput::info(
            "Console commands",
            vec![
                "/game.describe_scene".to_string(),
                "/game.add primitive=cube".to_string(),
                "/game.camera action=create".to_string(),
                "/script.compile_nodes file=nodes.ron".to_string(),
                "/navigation.bake cell_size=0.4 tile_size=16".to_string(),
                "/terrain.bake path=terrain/hills.rterrain".to_string(),
                "/lighting.bake path=lightmaps/level.raflight.ron".to_string(),
                "/navigation.debug on".to_string(),
                "/game.select name=Player".to_string(),
                "/undo".to_string(),
                "/redo".to_string(),
            ],
            serde_json::json!({"ok": true}),
        );
    }

    let _project_root =
        crate::commands::game::bind_project_root(project.map(|project| project.path.clone()));
    let mut selection = SceneSelectionState {
        selected_node: runtime.game_viewport().selected.first().copied(),
        selected_nodes: runtime.game_viewport().selected.clone(),
    };
    let output = if crate::commands::ui::supports(&parsed.name) {
        let assets = project.map(|p| p.path.join("assets"));
        crate::commands::ui::execute(&parsed, assets.as_deref(), false)
    } else if parsed.name.starts_with("terrain.") {
        let root = project.map(|project| project.path.clone());
        let before = scene.clone();
        let output = crate::commands::terrain::execute_with_scene(&parsed, root.as_deref(), scene);
        if output.changed {
            if parsed.name == "terrain.road" {
                runtime.record_scene_change(before, scene);
            } else {
                runtime.game_viewport_mut().invalidate_terrain_preview();
                if let Some(path) = parsed
                    .arg("path")
                    .or_else(|| parsed.arg("asset"))
                    .or_else(|| parsed.arg("terrain"))
                {
                    runtime.terrain_mut().set_reference(path.to_string());
                    let _ = runtime.terrain_mut().refresh();
                }
            }
        } else if output.level == CommandLevel::Error {
            if let Some(message) = output.lines.first() {
                runtime.terrain_mut().set_error(message.clone());
            }
        }
        output
    } else if parsed.name == "lighting.bake" {
        apply_lighting_bake_command(runtime, scene, project, &parsed)
    } else if parsed.name.starts_with("lighting.") {
        let before = scene.clone();
        let output = crate::commands::lighting::execute(&parsed, scene);
        if output.changed {
            runtime.record_scene_change(before, scene);
        }
        output
    } else if parsed.name.starts_with("behavior.")
        || parsed.name.starts_with("prefab.")
        || parsed.name.starts_with("assembly.")
    {
        apply_behavior_command(runtime, scene, project, &parsed)
    } else if parsed.name.starts_with("game.")
        || parsed.name.starts_with("world.")
        || parsed.name.starts_with("particles.")
        || parsed.name.starts_with("billboard.")
        || parsed.name == "material.create"
        || parsed.name == "scene.visual_diff"
    {
        let viewport = runtime.game_viewport_mut();
        let mut context = GameCommandContext {
            scene,
            selection: &mut selection,
            viewport: viewport as &mut dyn GameViewportPort,
        };
        crate::commands::game::execute(&parsed.name, &parsed, &mut context)
    } else if parsed.name.starts_with("navigation.") {
        crate::navigation::execute_editor_command(runtime, scene, &parsed)
    } else if matches!(
        parsed.name.as_str(),
        "script.compile_nodes" | "script.run" | "script.validate" | "script.list"
    ) {
        let assets = project.map(|p| p.path.join("assets"));
        let editor_view = Some(runtime.editor_view_mode());
        let mut context = crate::commands::script::ScriptCommandContext {
            scene,
            assets_root: assets.as_deref(),
            editor_view,
        };
        let output = crate::commands::script::execute(&parsed.name, &parsed, &mut context);
        if output.json.get("status").and_then(|value| value.as_str()) == Some("ok") {
            if let Some(mode) = output
                .json
                .get("editor_view")
                .and_then(|value| value.as_str())
                .and_then(EditorViewMode::from_slug)
            {
                runtime.set_editor_view_mode(mode);
            }
        }
        output
    } else {
        CommandOutput::error(
            "Console command",
            format!("Unknown command '{}'. Use /help.", parsed.name),
        )
    };

    runtime.game_viewport_mut().selected = selection.selected_nodes;
    if let Some(selected) = selection.selected_node {
        if runtime.game_viewport().selected.is_empty() {
            runtime.game_viewport_mut().selected.push(selected);
        }
    }
    if output.changed || !matches!(output.level, CommandLevel::Error) {
        if parsed.name != "game.describe_scene" {
            runtime.request_canvas_frame();
        } else {
            runtime.request_ui_frame();
        }
    }
    output
}

fn apply_lighting_bake_command(
    runtime: &mut NativeEditorRuntime,
    scene: &SceneGraph,
    project: Option<&Project>,
    command: &crate::commands::ParsedCommand,
) -> CommandOutput {
    let Some(project) = project else {
        runtime
            .lighting_bake_mut()
            .set_error("Lighting bake requires an open project.");
        return CommandOutput::error(
            "lighting.bake",
            "Lighting bake requires an open project with an assets directory.",
        );
    };
    let dry_run = command
        .arg("dry_run")
        .is_some_and(|value| matches!(value, "true" | "1" | "yes" | "on"));
    if dry_run {
        let output =
            crate::commands::lighting_bake::execute(command, Some(project.path.as_path()), scene);
        if output.level == CommandLevel::Error {
            if let Some(message) = output.lines.first() {
                runtime.lighting_bake_mut().set_error(message.clone());
            }
        }
        return output;
    }
    let request = match crate::commands::lighting_bake::request_from_command(
        command,
        Some(project.path.as_path()),
    ) {
        Ok(request) => request,
        Err(error) => {
            runtime.lighting_bake_mut().set_error(error.clone());
            return CommandOutput::error("lighting.bake", error);
        }
    };
    if request.bakeset_path.is_file() && !request.overwrite {
        let error = format!(
            "Bakeset '{}' already exists; pass overwrite=true to replace it.",
            request.reference
        );
        runtime.lighting_bake_mut().set_error(error.clone());
        return CommandOutput::error("lighting.bake", error);
    }
    if runtime.lighting_bake().is_running() {
        return CommandOutput::error("lighting.bake", "A lighting bake is already running.");
    }
    if let Err(error) = runtime
        .lighting_bake_mut()
        .start(request.clone(), scene.clone())
    {
        runtime.lighting_bake_mut().set_error(error.clone());
        return CommandOutput::error("lighting.bake", error);
    }
    runtime
        .lighting_bake_mut()
        .set_reference(request.reference.clone());
    runtime
        .lighting_bake_mut()
        .set_scene(request.config.scene_name.clone());
    runtime.request_ui_frame();
    CommandOutput::info(
        "lighting.bake",
        vec![format!(
            "Baking '{}' on a worker; progress is available in the Lighting Bake panel.",
            request.reference
        )],
        serde_json::json!({
            "ok": true,
            "job": "lighting.bake",
            "started": true,
            "path": request.reference,
            "request": request.config_json(),
        }),
    )
}

fn apply_behavior_command(
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    command: &crate::commands::ParsedCommand,
) -> CommandOutput {
    let before = scene.clone();
    let assets = project.map(|p| p.path.join("assets"));
    let mut context = crate::commands::script::ScriptCommandContext {
        scene,
        assets_root: assets.as_deref(),
        editor_view: None,
    };
    let output = crate::commands::behavior::execute(command, &mut context, false);
    if output.changed {
        if command.name == "lighting.set" && runtime.environment_gesture_active() {
            runtime.record_environment_scene_change(before, scene);
        } else {
            runtime.record_scene_change(before, scene);
        }
        runtime.request_canvas_frame();
    }
    output
}

/// Tab Mode is a focused editor: scene mutation and selection commands from
/// other workbench panels must not compete with the active mesh session.
fn mesh_locks_out_command(command: &str) -> bool {
    [
        "hierarchy.",
        "scene.",
        "assets.",
        "inspector.",
        "animations.",
        "viewport.create-primitive",
    ]
    .iter()
    .any(|prefix| command.starts_with(prefix))
}

pub(crate) fn apply_workbench_intents(
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    intents: Vec<NativeWorkbenchIntent>,
) -> (Vec<CommandOutput>, bool) {
    let mut console_outputs = Vec::new();
    let mut saved_document = false;
    for intent in intents {
        let mesh_locked = runtime.game_viewport().edit_mode
            == crate::panels::viewport_controller::NativeViewportEditMode::Mesh;
        match intent {
            NativeWorkbenchIntent::Window(_) => {
                // The native application executes window commands after the
                // workbench releases its retained-input borrow.
            }
            NativeWorkbenchIntent::OpenSettings { .. } => {
                // Settings is a top-level RafUI overlay handled by the native
                // application, not a workbench domain command.
            }
            NativeWorkbenchIntent::ReturnToHub { .. } => {
                // The native application handles this transition after the
                // current input frame releases its runtime borrow.
            }
            NativeWorkbenchIntent::ProjectSettingToggle { .. } => {
                // Project settings are persisted by the native application
                // after the workbench releases its project borrow.
            }
            NativeWorkbenchIntent::ProjectSettingRange { .. } => {
                // Same ownership boundary as toggles: numeric project settings
                // are applied and saved by the native application.
            }
            NativeWorkbenchIntent::ProjectSettingText { .. } => {
                // Text project settings are persisted by the native
                // application after the workbench input boundary.
            }
            NativeWorkbenchIntent::ProjectSettingCommand(_) => {
                // Project setting commands are persisted by the native
                // application after the workbench input boundary.
            }
            NativeWorkbenchIntent::AgentSettingsChanged(_) => {
                // Agent settings are copied to the global settings store by
                // the native application after the workbench input boundary.
            }
            NativeWorkbenchIntent::RestartAttachHost => {
                // The native application rebinds the loopback attach listener
                // after the retained workbench releases its input borrow.
            }
            NativeWorkbenchIntent::EnvironmentGesture { active } => {
                runtime.set_environment_gesture(active);
            }
            NativeWorkbenchIntent::LightingPatch { patch } => {
                let before = scene.clone();
                if let Ok(next) = scene.environment().patched(&patch) {
                    if scene.set_environment(next) {
                        if runtime.environment_gesture_active() {
                            runtime.record_environment_scene_change(before, scene);
                        } else {
                            runtime.record_scene_change(before, scene);
                        }
                        runtime.request_canvas_frame();
                    }
                }
            }
            NativeWorkbenchIntent::ReplaceEnvironment { mut settings } => {
                let before = scene.clone();
                settings.wind = scene.environment().wind;
                if scene.set_environment(settings) {
                    if runtime.environment_gesture_active() {
                        runtime.record_environment_scene_change(before, scene);
                    } else {
                        runtime.record_scene_change(before, scene);
                    }
                    runtime.request_canvas_frame();
                }
            }
            NativeWorkbenchIntent::OpenProjectFolder => {
                // The native application opens the platform file manager after
                // the retained workbench releases its input borrow.
            }
            NativeWorkbenchIntent::ApplyStarter => {}
            NativeWorkbenchIntent::ImportAssetFile => {
                // The native application opens the platform file picker after
                // the retained workbench releases its input borrow.
            }
            NativeWorkbenchIntent::Viewport(action) if mesh_locked => {
                use crate::panels::viewport_toolbar_surface::ViewportToolbarAction;
                // Tab Mode owns the viewport; only render toggles stay live.
                match action {
                    ViewportToolbarAction::ToggleGrid => {
                        let viewport = runtime.game_viewport_mut();
                        viewport.grid_visible = !viewport.grid_visible;
                        runtime.request_canvas_frame();
                    }
                    ViewportToolbarAction::ToggleLabels => {
                        let viewport = runtime.game_viewport_mut();
                        viewport.show_labels = !viewport.show_labels;
                        runtime.request_canvas_frame();
                    }
                    ViewportToolbarAction::TogglePolygons => {
                        let viewport = runtime.game_viewport_mut();
                        viewport.solid_show_surface_edges = !viewport.solid_show_surface_edges;
                        runtime.request_canvas_frame();
                    }
                    _ => {}
                }
            }
            NativeWorkbenchIntent::Viewport(action) => {
                use crate::panels::viewport_toolbar_surface::ViewportToolbarAction;
                use raf_render::gizmo::GizmoMode;
                match action {
                    ViewportToolbarAction::Select => {
                        runtime.game_viewport_mut().bridge_mut().gizmo_mut().visible = false;
                    }
                    ViewportToolbarAction::Move => runtime
                        .game_viewport_mut()
                        .set_gizmo_mode(GizmoMode::Translate),
                    ViewportToolbarAction::Rotate => runtime
                        .game_viewport_mut()
                        .set_gizmo_mode(GizmoMode::Rotate),
                    ViewportToolbarAction::Scale => {
                        runtime.game_viewport_mut().set_gizmo_mode(GizmoMode::Scale)
                    }
                    ViewportToolbarAction::Focus => runtime.focus_selection(scene),
                    ViewportToolbarAction::Solid => {
                        runtime.game_viewport_mut().render_style =
                            crate::panels::viewport_controller::NativeViewportRenderStyle::Solid
                    }
                    ViewportToolbarAction::TogglePolygons => {
                        let viewport = runtime.game_viewport_mut();
                        viewport.solid_show_surface_edges = !viewport.solid_show_surface_edges
                    }
                    ViewportToolbarAction::ToggleGrid => {
                        let viewport = runtime.game_viewport_mut();
                        viewport.grid_visible = !viewport.grid_visible;
                    }
                    ViewportToolbarAction::ToggleLabels => {
                        let viewport = runtime.game_viewport_mut();
                        viewport.show_labels = !viewport.show_labels;
                    }
                    ViewportToolbarAction::View2d => {
                        runtime.set_editor_view_mode(EditorViewMode::View2d)
                    }
                    ViewportToolbarAction::View3d => {
                        runtime.set_editor_view_mode(EditorViewMode::View3d)
                    }
                    ViewportToolbarAction::ResetView => {
                        runtime
                            .game_viewport_mut()
                            .bridge_mut()
                            .reset_isometric_view();
                    }
                    ViewportToolbarAction::CreatePrimitive(primitive) => {
                        runtime.create_primitive(scene, primitive);
                    }
                    // Building style changes persist through the project
                    // settings path; the workbench already updated its own
                    // toolbar state before emitting this intent.
                    ViewportToolbarAction::SetBuildingStyle(_) => {}
                }
                runtime.request_canvas_frame();
            }
            NativeWorkbenchIntent::InspectorCommit {
                target,
                field,
                value,
            } if !mesh_locked => {
                // Terrain references validate against the active project's
                // assets folder, exactly like command-driven authoring.
                let _project_root = crate::commands::game::bind_project_root(
                    project.map(|project| project.path.clone()),
                );
                if let Some(output) =
                    apply_inspector_commit(runtime, scene, project, target, &field, &value)
                {
                    console_outputs.push(output);
                }
            }
            NativeWorkbenchIntent::InspectorCommit { .. } => {}
            NativeWorkbenchIntent::Navigation(action) => {
                console_outputs.push(crate::navigation_panel::apply_panel_action(
                    runtime, scene, action,
                ));
            }
            NativeWorkbenchIntent::Terrain(action) => {
                let quiet_brush = match &action {
                    crate::terrain_panel::TerrainPanelAction::Sculpt { request, .. } => {
                        !request.dry_run
                    }
                    crate::terrain_panel::TerrainPanelAction::Paint { dry_run, .. } => !dry_run,
                    _ => false,
                };
                let output = crate::terrain_panel::apply_panel_action(runtime, scene, action);
                // Brush feedback belongs to Terrain's own status panel. Keep
                // explicit previews and non-brush error diagnostics in Console.
                if !quiet_brush && !output.changed {
                    console_outputs.push(output);
                }
            }
            NativeWorkbenchIntent::LightingBake(action) => {
                console_outputs.push(crate::lighting_bake_panel::apply_panel_action(
                    runtime, scene, action,
                ));
            }
            NativeWorkbenchIntent::Command(command) => {
                if mesh_locked && mesh_locks_out_command(&command) {
                    continue;
                }
                if let Some(row) = command.strip_prefix("inline-palette.audio-new:") {
                    let row = row.trim().to_string();
                    let lower = row.to_ascii_lowercase();
                    let valid_clip = !row.is_empty()
                        && row.len() <= 256
                        && !row.starts_with('/')
                        && !row.split(['/', '\\']).any(|part| part == ".." || part.is_empty())
                        && [".wav", ".mp3", ".ogg", ".flac"]
                            .iter()
                            .any(|extension| lower.ends_with(extension));
                    if !valid_clip {
                        console_outputs.push(CommandOutput::error(
                            "Audio",
                            "invalid audio clip reference",
                        ));
                        continue;
                    }
                    let before = scene.clone();
                    let create = apply_console_command(
                        runtime,
                        scene,
                        project,
                        &format!(
                            "/game.add {}",
                            serde_json::json!({
                                "primitive": "empty",
                                "name": "Audio Source",
                            })
                        ),
                    );
                    if create.level == CommandLevel::Error {
                        console_outputs.push(create);
                        continue;
                    }
                    let Some(new_id) = runtime.game_viewport().selected.first().copied() else {
                        *scene = before;
                        console_outputs.push(CommandOutput::error(
                            "Audio",
                            "new audio entity was not selected",
                        ));
                        continue;
                    };
                    let Some(uuid) = scene.get(new_id).map(|node| node.uuid) else {
                        *scene = before;
                        console_outputs.push(CommandOutput::error(
                            "Audio",
                            "new audio entity is missing",
                        ));
                        continue;
                    };
                    let attach = apply_console_command(
                        runtime,
                        scene,
                        project,
                        &format!(
                            "/game.audio {}",
                            serde_json::json!({
                                "action": "attach",
                                "target": uuid.to_string(),
                                "clip": row,
                            })
                        ),
                    );
                    if attach.level == CommandLevel::Error {
                        *scene = before;
                        runtime.game_viewport_mut().selected.clear();
                        console_outputs.push(attach);
                        continue;
                    }
                    if attach.changed || create.changed {
                        runtime.record_scene_change(before, scene);
                    }
                    console_outputs.push(create);
                    console_outputs.push(attach);
                    continue;
                }
                if let Some(raw) = command.strip_prefix("inline-palette.face-image:") {
                    let Some((uuid_text, image_row)) = raw.split_once(':') else {
                        continue;
                    };
                    let image_row = image_row.trim().replace('\\', "/");
                    let image_lower = image_row.to_ascii_lowercase();
                    let valid_image = !image_row.is_empty()
                        && image_row.len() <= 256
                        && !image_row.starts_with('/')
                        && !image_row
                            .split('/')
                            .any(|part| part == ".." || part.is_empty())
                        && [".png", ".jpg", ".jpeg", ".bmp", ".tga", ".webp"]
                            .iter()
                            .any(|extension| image_lower.ends_with(extension));
                    if !valid_image {
                        console_outputs.push(CommandOutput::error(
                            "Face Image",
                            "invalid image asset reference",
                        ));
                        continue;
                    }
                    let target = scene
                        .iter()
                        .find(|(_, node)| node.uuid.to_string() == uuid_text)
                        .map(|(id, _)| id);
                    let Some(target) = target else {
                        console_outputs.push(CommandOutput::error(
                            "Face Image",
                            "target entity was not found",
                        ));
                        continue;
                    };
                    if scene.get(target).is_some_and(|node| node.locked) {
                        console_outputs.push(CommandOutput::error(
                            "Face Image",
                            "target entity is locked",
                        ));
                        continue;
                    }
                    let Some(project) = project else {
                        console_outputs.push(CommandOutput::error(
                            "Face Image",
                            "open a project before creating a face material",
                        ));
                        continue;
                    };
                    let before = scene.clone();
                    let mut outputs = Vec::new();
                    if scene
                        .get(target)
                        .and_then(|node| node.editable_mesh.as_ref())
                        .is_none()
                    {
                        let enter = apply_console_command(
                            runtime,
                            scene,
                            Some(project),
                            &format!(
                                "/game.mesh {}",
                                serde_json::json!({
                                    "action": "enter",
                                    "target": uuid_text,
                                })
                            ),
                        );
                        if enter.level == CommandLevel::Error {
                            *scene = before;
                            console_outputs.push(enter);
                            continue;
                        }
                        outputs.push(enter);
                    }
                    let raw_stem = std::path::Path::new(&image_row)
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or("texture");
                    let stem: String = raw_stem
                        .chars()
                        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
                        .take(48)
                        .collect();
                    let stem = if stem.is_empty() {
                        "texture".to_string()
                    } else {
                        stem
                    };
                    let mut document = None;
                    for index in 1..=999 {
                        let suffix = if index == 1 {
                            "_face".to_string()
                        } else {
                            format!("_face_{index}")
                        };
                        let candidate = format!("materials/{stem}{suffix}.rafmat");
                        if !project.path.join("assets").join(&candidate).exists() {
                            document = Some(candidate);
                            break;
                        }
                    }
                    let Some(document) = document else {
                        *scene = before;
                        console_outputs.push(CommandOutput::error(
                            "Face Image",
                            "no available material document name",
                        ));
                        continue;
                    };
                    let material = apply_console_command(
                        runtime,
                        scene,
                        Some(project),
                        &format!(
                            "/game.material {}",
                            serde_json::json!({
                                "action": "create",
                                "texture": image_row,
                                "name": format!("{stem} Face"),
                                "document": document,
                            })
                        ),
                    );
                    if material.level == CommandLevel::Error {
                        *scene = before;
                        console_outputs.push(material);
                        continue;
                    }
                    outputs.push(material.clone());
                    let material_path = material
                        .json
                        .get("path")
                        .and_then(|value| value.as_str())
                        .unwrap_or(&document)
                        .to_string();
                    let assign = apply_console_command(
                        runtime,
                        scene,
                        Some(project),
                        &format!(
                            "/game.mesh {}",
                            serde_json::json!({
                                "action": "material",
                                "target": uuid_text,
                                "face": 0,
                                "material": { "path": material_path },
                            })
                        ),
                    );
                    if assign.level == CommandLevel::Error {
                        *scene = before;
                        let _ = std::fs::remove_file(
                            project.path.join("assets").join(&material_path),
                        );
                        console_outputs.extend(outputs);
                        console_outputs.push(assign);
                        continue;
                    }
                    outputs.push(assign);
                    runtime.record_scene_change(before, scene);
                    console_outputs.extend(outputs);
                    continue;
                }
                if command.starts_with("navigation.") {
                    let parsed = crate::commands::parser::ParsedCommand {
                        raw: format!("/{command}"),
                        name: command.clone(),
                        args: std::collections::BTreeMap::new(),
                        positional: Vec::new(),
                        structured_args: None,
                    };
                    console_outputs.push(crate::navigation::execute_editor_command(
                        runtime, scene, &parsed,
                    ));
                    continue;
                }
                if crate::native_billboard_ui::handle_command(
                    runtime,
                    scene,
                    project,
                    command.as_str(),
                    &mut console_outputs,
                ) {
                    continue;
                }
                if let Some(raw) = command.strip_prefix("inspector.attach-particle:") {
                    let Some((raw_id, asset)) = raw.split_once(':') else {
                        continue;
                    };
                    let Ok(id) = raw_id.parse::<usize>() else {
                        continue;
                    };
                    let asset = asset.trim();
                    let valid = !asset.is_empty()
                        && asset.len() <= 256
                        && asset.ends_with(".rafparticle")
                        && !asset.starts_with('/')
                        && !asset.split(['/', '\\']).any(|part| part == ".." || part.is_empty());
                    if !valid {
                        console_outputs.push(CommandOutput::error(
                            "Particles",
                            "invalid particle asset path".to_string(),
                        ));
                        continue;
                    }
                    if runtime.attach_particle_system(scene, SceneNodeId(id), asset) {
                        console_outputs.push(CommandOutput::changed(
                            "Particle System",
                            vec![format!("{asset} -> {id}")],
                            serde_json::json!({"entity": id, "asset": asset}),
                        ));
                    } else {
                        console_outputs.push(CommandOutput::error(
                            "Particle System",
                            "target entity not found".to_string(),
                        ));
                    }
                    continue;
                }
                if let Some(raw) = command.strip_prefix("inspector.particle.") {
                    let Some((action, raw_id)) = raw.rsplit_once(':') else {
                        continue;
                    };
                    let Ok(id) = raw_id.parse::<usize>() else {
                        continue;
                    };
                    let id = SceneNodeId(id);
                    let (verb, slug) = action
                        .split_once(':')
                        .map_or((action, None), |(verb, slug)| (verb, Some(slug)));
                    runtime.mutate_scene(scene, |scene| {
                        let Some(node) = scene.get_mut(id) else {
                            return;
                        };
                        let Some(component) = node.particle_system.as_mut() else {
                            return;
                        };
                        match verb {
                            "play" => {
                                component.playback = raf_core::scene::ParticlePlayback::Playing
                            }
                            "pause" => {
                                component.playback = raf_core::scene::ParticlePlayback::Paused
                            }
                            "freeze" => {
                                component.playback = raf_core::scene::ParticlePlayback::Frozen
                            }
                            "stop" => {
                                component.playback = raf_core::scene::ParticlePlayback::Stopped
                            }
                            "quality" => {
                                component.quality = match slug {
                                    Some("potato") => raf_core::scene::ParticleQuality::Potato,
                                    Some("low") => raf_core::scene::ParticleQuality::Low,
                                    Some("medium") => raf_core::scene::ParticleQuality::Medium,
                                    Some("high") => raf_core::scene::ParticleQuality::High,
                                    Some("epic") => raf_core::scene::ParticleQuality::Epic,
                                    _ => return,
                                }
                            }
                            _ => {}
                        }
                    });
                    continue;
                }
                if let Some(target) =
                    crate::panels::viewport_compass::ViewportCompassTarget::from_command(&command)
                {
                    runtime.game_viewport_mut().snap_compass_target(target);
                    runtime.request_canvas_frame();
                } else if command == "animations.redraw" {
                    runtime.request_canvas_frame();
                } else if let Some(raw) = command.strip_prefix("animations.place-rig:") {
                    let result = (|| -> Result<_, String> {
                        let data: serde_json::Value =
                            serde_json::from_str(raw).map_err(|error| error.to_string())?;
                        let project =
                            project.ok_or("A project is required to place a skeletal model")?;
                        let asset = data["asset"].as_str().ok_or("Missing model asset")?;
                        let parent = data["parent"].as_u64().map(|id| SceneNodeId(id as usize));
                        let before = scene.clone();
                        let (id, _) = crate::commands::game::mesh_asset::place_rig(
                            scene,
                            &project.path,
                            asset,
                            parent,
                            None,
                        )?;
                        runtime.record_scene_change(before, scene);
                        runtime.select_node(scene, id);
                        Ok(())
                    })();
                    if let Err(error) = result {
                        console_outputs.push(CommandOutput::error(
                            raf_core::i18n::t("animation.import_rig", runtime.ui_language),
                            error,
                        ));
                    }
                } else if let Some(data) = command.strip_prefix("animations.bind:") {
                    if let Err(error) = bind_animation_asset(runtime, scene, project, data) {
                        console_outputs.push(CommandOutput::error(
                            raf_core::i18n::t("animation.tab", runtime.ui_language),
                            error,
                        ));
                    }
                } else if let Some(raw) = command.strip_prefix("hierarchy.reorder:") {
                    let parts = raw.split(':').collect::<Vec<_>>();
                    if parts.len() == 3 {
                        let ids = parts[0]
                            .split(',')
                            .filter_map(|id| id.parse::<usize>().ok().map(SceneNodeId))
                            .collect::<Vec<_>>();
                        let parent = parts[1].parse::<usize>().ok().map(SceneNodeId);
                        let before_id = parts[2].parse::<usize>().ok().map(SceneNodeId);
                        let before = scene.clone();
                        if scene.reparent_nodes_before(&ids, parent, before_id) {
                            runtime.record_scene_change(before, scene);
                            runtime.request_document_frame();
                        }
                    }
                } else if let Some(raw_resize) = command.strip_prefix("layout.resize.") {
                    if let Some((side, raw_value)) = raw_resize.split_once(':') {
                        if let Ok(value) = raw_value.parse::<f32>() {
                            match side {
                                "left" => runtime.resize_left_panel(value),
                                "right" => runtime.resize_right_panel(value),
                                "bottom" => runtime.resize_bottom_dock(value),
                                _ => {}
                            }
                        }
                    }
                } else if let Some(value) = command.strip_prefix("viewport.lighting-neutral:") {
                    runtime.game_viewport_mut().lighting_preview_neutral = value == "true";
                    runtime.request_canvas_frame();
                } else if let Some(raw_command) = command.strip_prefix("console.submit:") {
                    let before = scene.clone();
                    let output = apply_console_command(runtime, scene, project, raw_command);
                    let console_name = raw_command
                        .trim_start_matches('/')
                        .split_whitespace()
                        .next()
                        .unwrap_or_default();
                    if output.changed
                        && (console_name.starts_with("game.")
                            || console_name.starts_with("billboard.")
                            || console_name == "particles.attach")
                    {
                        runtime.record_scene_change(before, scene);
                    }
                    console_outputs.push(output);
                } else if command == "bottom.toggle-collapsed" {
                    runtime.toggle_bottom_dock();
                } else if command == crate::application_menu::command::VIEW_HIERARCHY {
                    runtime.toggle_left_panel();
                } else if command == crate::application_menu::command::VIEW_INSPECTOR {
                    runtime.toggle_right_panel();
                } else if let Some(raw) = command.strip_prefix("hierarchy.select.range:") {
                    let mut parts = raw.splitn(3, ':');
                    let Some(anchor) = parts.next().and_then(|value| value.parse::<usize>().ok())
                    else {
                        continue;
                    };
                    let Some(target) = parts.next().and_then(|value| value.parse::<usize>().ok())
                    else {
                        continue;
                    };
                    let ordered = parts
                        .next()
                        .unwrap_or_default()
                        .split(',')
                        .filter_map(|value| value.parse::<usize>().ok())
                        .map(SceneNodeId)
                        .collect::<Vec<_>>();
                    runtime.select_node_range(
                        scene,
                        &ordered,
                        SceneNodeId(anchor),
                        SceneNodeId(target),
                    );
                } else if let Some(raw_id) = command.strip_prefix("hierarchy.select:") {
                    let (raw_id, mode) = raw_id.split_once(':').unwrap_or((raw_id, "replace"));
                    if let Ok(id) = raw_id.parse::<usize>() {
                        runtime.select_node_with_modifier(scene, SceneNodeId(id), mode == "shift");
                    }
                } else if command == "hierarchy.clear-selection" {
                    runtime.game_viewport_mut().selected.clear();
                    runtime.request_overlay_frame();
                } else if let Some(raw_id) = command.strip_prefix("hierarchy.focus:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        runtime.select_node(scene, SceneNodeId(id));
                        runtime.focus_selection(scene);
                    }
                } else if let Some(raw_id) = command.strip_prefix("hierarchy.delete:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        runtime.select_node(scene, SceneNodeId(id));
                        runtime.delete_selected(scene);
                    }
                } else if let Some(raw_id) = command.strip_prefix("hierarchy.visibility:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        let id = SceneNodeId(id);
                        runtime.mutate_scene(scene, |scene| {
                            if let Some(node) = scene.get_mut(id) {
                                node.visible = !node.visible;
                            }
                        });
                    }
                } else if let Some(raw_id) = command.strip_prefix("hierarchy.lock:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        let id = SceneNodeId(id);
                        runtime.mutate_scene(scene, |scene| {
                            if let Some(node) = scene.get_mut(id) {
                                node.locked = !node.locked;
                            }
                        });
                    }
                } else if let Some(raw_id) = command.strip_prefix("hierarchy.copy:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        let id = SceneNodeId(id);
                        runtime.copy_node(id);
                        console_outputs.push(CommandOutput::info(
                            raf_core::i18n::t("inline_palette.console.copied", runtime.ui_language),
                            vec![format!("id: {}", id.0)],
                            serde_json::json!({"ok": true, "action": "copy", "id": id.0}),
                        ));
                    }
                } else if let Some(raw_id) = command.strip_prefix("hierarchy.paste:") {
                    let parent = raw_id
                        .parse::<usize>()
                        .ok()
                        .map(SceneNodeId)
                        .filter(|id| scene.is_valid_node(*id));
                    runtime.paste_into(scene, parent);
                    console_outputs.push(CommandOutput::info(
                        raf_core::i18n::t("inline_palette.console.pasted", runtime.ui_language),
                        Vec::new(),
                        serde_json::json!({"ok": true, "action": "paste"}),
                    ));
                } else if let Some(raw_id) = command.strip_prefix("hierarchy.select-children:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        runtime.select_children(scene, SceneNodeId(id));
                    }
                } else if let Some(raw_id) = command.strip_prefix("hierarchy.reparent-root:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        runtime.reparent_to_root(scene, SceneNodeId(id));
                    }
                } else if let Some(raw) = command.strip_prefix("hierarchy.reparent:") {
                    if let Some((raw_ids, raw_parent)) = raw.split_once(':') {
                        let ids = raw_ids
                            .split(',')
                            .filter_map(|value| value.parse::<usize>().ok())
                            .map(SceneNodeId)
                            .collect::<Vec<_>>();
                        if !ids.is_empty() {
                            let parent = (raw_parent != "root")
                                .then(|| raw_parent.parse::<usize>().ok().map(SceneNodeId))
                                .flatten()
                                .filter(|id| scene.is_valid_node(*id));
                            runtime.reparent_nodes(scene, &ids, parent);
                        }
                    }
                } else if let Some(raw_id) = command.strip_prefix("hierarchy.ungroup:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        runtime.ungroup(scene, SceneNodeId(id));
                    }
                } else if let Some(raw) = command.strip_prefix("hierarchy.create-primitive:root:") {
                    if let Some(primitive) = parse_primitive_slug(raw) {
                        runtime.create_primitive(scene, primitive);
                    }
                } else if let Some(raw) = command.strip_prefix("hierarchy.create-primitive:") {
                    if let Some((raw_id, raw_primitive)) = raw.split_once(':') {
                        if let (Ok(id), Some(primitive)) =
                            (raw_id.parse::<usize>(), parse_primitive_slug(raw_primitive))
                        {
                            runtime.create_primitive_under(scene, SceneNodeId(id), primitive);
                        }
                    }
                } else if let Some(parent) = command.strip_prefix("hierarchy.create-camera:") {
                    let parent = if parent == "root" {
                        Some("root".to_string())
                    } else {
                        parent
                            .parse::<usize>()
                            .ok()
                            .and_then(|id| scene.get(SceneNodeId(id)))
                            .map(|n| n.uuid.to_string())
                    };
                    if let Some(parent) = parent {
                        let before = scene.clone();
                        let output = apply_console_command(
                            runtime,
                            scene,
                            project,
                            &format!("/game.camera action=create parent={parent}"),
                        );
                        if output.changed {
                            runtime.record_scene_change(before, scene);
                        }
                        console_outputs.push(output);
                    }
                } else if let Some(raw) = command.strip_prefix("hierarchy.create-particle:") {
                    let Some((row, parent)) = raw.rsplit_once(':') else {
                        continue;
                    };
                    let valid = !row.is_empty()
                        && row.len() <= 256
                        && row.ends_with(".rafparticle")
                        && !row.starts_with('/')
                        && !row.split('/').any(|part| part == ".." || part.is_empty());
                    if !valid {
                        console_outputs.push(CommandOutput::error(
                            "Particle system",
                            "invalid particle asset path".to_string(),
                        ));
                        continue;
                    }
                    if parent == "root" {
                        runtime.create_particle_system(scene, row);
                    } else if let Ok(id) = parent.parse::<usize>() {
                        runtime.create_particle_system_under(scene, SceneNodeId(id), row);
                    }
                } else if let Some(raw) = command.strip_prefix("hierarchy.create-light:") {
                    let (raw_parent, kind) = raw
                        .split_once(':')
                        .map(|(parent, kind)| (parent, kind))
                        .unwrap_or(("root", raw));
                    let parent = if raw_parent == "root" {
                        None
                    } else {
                        raw_parent
                            .parse::<usize>()
                            .ok()
                            .filter(|id| scene.get(SceneNodeId(*id)).is_some())
                            .map(SceneNodeId)
                    };
                    let before = scene.clone();
                    let name = if kind == "spot" {
                        "Spot Light"
                    } else {
                        "Point Light"
                    };
                    let id = parent
                        .map(|parent| scene.add_child(parent, name))
                        .unwrap_or_else(|| scene.add_root(name));
                    if let Some(node) = scene.get_mut(id) {
                        let mut light = raf_core::scene::SceneLight::default();
                        light.kind = if kind == "spot" {
                            raf_core::scene::LightKind::Spot
                        } else {
                            raf_core::scene::LightKind::Point
                        };
                        light.color = [255, 226, 170];
                        node.light = Some(light);
                        node.position.y = 2.0;
                        node.source_asset = Some(format!("builtin://light/{kind}"));
                        node.color = raf_core::scene::NodeColor::rgb(255, 226, 170);
                    }
                    runtime.select_node(scene, id);
                    runtime.record_scene_change(before, scene);
                    console_outputs.push(CommandOutput::changed(
                        raf_core::i18n::t("app.light_component", runtime.ui_language),
                        vec![format!("created: {name}")],
                        serde_json::json!({"id": id.0, "kind": kind}),
                    ));
                } else if command == "hierarchy.create-entity:root" {
                    runtime.create_entity(scene);
                } else if let Some(raw_id) = command.strip_prefix("hierarchy.create-entity:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        runtime.create_entity_under(scene, SceneNodeId(id));
                    }
                } else if command == "hierarchy.create-folder:root" {
                    runtime.create_folder(scene);
                } else if let Some(raw_id) = command.strip_prefix("hierarchy.create-folder:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        runtime.create_folder_under(scene, SceneNodeId(id));
                    }
                } else if let Some(raw) = command.strip_prefix("inspector.primitive:") {
                    if let Some((raw_id, raw_primitive)) = raw.split_once(':') {
                        if let (Ok(id), Some(primitive)) =
                            (raw_id.parse::<usize>(), parse_primitive_slug(raw_primitive))
                        {
                            let id = SceneNodeId(id);
                            runtime.mutate_scene(scene, |scene| {
                                if let Some(node) = scene.get_mut(id) {
                                    node.primitive = primitive;
                                    node.source_asset = Some(format!(
                                        "builtin://primitive/{}",
                                        raw_primitive.to_ascii_lowercase()
                                    ));
                                }
                            });
                        }
                    }
                } else if let Some(raw) = command.strip_prefix("inspector.physics.joint.add:") {
                    let mut parts = raw.split(':');
                    let owner = parts
                        .next()
                        .and_then(|value| value.parse::<usize>().ok())
                        .map(SceneNodeId);
                    let target = parts
                        .next()
                        .and_then(|value| value.parse::<usize>().ok())
                        .map(SceneNodeId);
                    let kind = parts
                        .next()
                        .and_then(raf_script::joint_api::joint_kind_from_slug);
                    if let (Some(owner), Some(target), Some(kind)) = (owner, target, kind) {
                        if owner != target
                            && scene.is_valid_node(owner)
                            && scene.is_valid_node(target)
                        {
                            let owner_matrix = scene.world_matrix(owner);
                            let target_matrix = scene.world_matrix(target);
                            if target_matrix.determinant().is_finite()
                                && target_matrix.determinant().abs() > 1e-8
                            {
                                let inverse = target_matrix.inverse();
                                let target_anchor = inverse.transform_point3(
                                    owner_matrix.transform_point3(glam::Vec3::ZERO),
                                );
                                let target_axis = inverse
                                    .transform_vector3(
                                        owner_matrix.transform_vector3(glam::Vec3::X),
                                    )
                                    .normalize_or_zero();
                                let target_uuid = scene.get(target).unwrap().uuid;
                                let target_unique = scene
                                    .iter()
                                    .filter(|(id, node)| {
                                        scene.is_valid_node(*id) && node.uuid == target_uuid
                                    })
                                    .count()
                                    == 1;
                                let mut joint = raf_core::scene::joint::PhysicsJoint::new(
                                    target_uuid,
                                    kind,
                                    glam::Vec3::ZERO,
                                    target_anchor,
                                );
                                joint.target_axis = target_axis;
                                if target_unique
                                    && joint.is_valid()
                                    && scene.get(owner).is_some_and(|node| {
                                        node.physics_joints.len()
                                            < raf_core::scene::joint::MAX_JOINTS_PER_BODY
                                            && node.uuid != target_uuid
                                    })
                                {
                                    runtime.mutate_scene(scene, |scene| {
                                        if let Some(node) = scene.get_mut(owner) {
                                            node.physics_joints.push(joint);
                                        }
                                    });
                                }
                            }
                        }
                    }
                } else if let Some(raw_id) =
                    command.strip_prefix("inspector.physics.vehicle.attach:")
                {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        let id = SceneNodeId(id);
                        runtime.mutate_scene(scene, |scene| {
                            if let Some(node) = scene.get_mut(id) {
                                node.vehicle =
                                    Some(raf_core::scene::joint::VehicleConfig::default());
                            }
                        });
                    }
                } else if let Some(raw_id) =
                    command.strip_prefix("inspector.physics.vehicle.remove:")
                {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        let id = SceneNodeId(id);
                        runtime.mutate_scene(scene, |scene| {
                            if let Some(node) = scene.get_mut(id) {
                                node.vehicle = None;
                            }
                        });
                    }
                } else if let Some(raw_id) = command.strip_prefix("inspector.terrain.attach:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        let id = SceneNodeId(id);
                        runtime.mutate_scene(scene, |scene| {
                            if let Some(node) = scene.get_mut(id) {
                                if node.terrain.is_none() {
                                    node.terrain =
                                        Some(raf_core::terrain::TerrainComponent::default());
                                }
                            }
                        });
                    }
                } else if let Some(raw_id) = command.strip_prefix("inspector.terrain.remove:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        let id = SceneNodeId(id);
                        runtime.mutate_scene(scene, |scene| {
                            if let Some(node) = scene.get_mut(id) {
                                node.terrain = None;
                            }
                        });
                    }
                } else if let Some(raw_id) = command.strip_prefix("inspector.material.attach:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        let id = SceneNodeId(id);
                        runtime.mutate_scene(scene, |scene| {
                            if let Some(node) = scene.get_mut(id) {
                                node.material = Some(raf_core::scene::MaterialRef::default());
                            }
                        });
                    }
                } else if let Some(raw_id) = command.strip_prefix("inspector.material.remove:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        let id = SceneNodeId(id);
                        runtime.mutate_scene(scene, |scene| {
                            if let Some(node) = scene.get_mut(id) {
                                node.material = None;
                            }
                        });
                    }
                } else if let Some(raw) = command.strip_prefix("inspector.pivot:") {
                    let Some((raw_pivot, raw_id)) = raw.split_once(':') else {
                        continue;
                    };
                    if let (Some(pivot), Ok(id)) = (
                        raf_core::scene::PivotMode::from_slug(raw_pivot),
                        raw_id.parse::<usize>(),
                    ) {
                        runtime.mutate_scene(scene, |scene| {
                            if let Some(node) = scene.get_mut(SceneNodeId(id)) {
                                node.pivot = pivot;
                            }
                        });
                    }
                } else if let Some(raw) = command.strip_prefix("inspector.collider:") {
                    if let Some((raw_id, raw_kind)) = raw.split_once(':') {
                        if let (Ok(id), Some(collider_type)) =
                            (raw_id.parse::<usize>(), parse_collider_type(raw_kind))
                        {
                            runtime.mutate_scene(scene, |scene| {
                                if let Some(node) = scene.get_mut(SceneNodeId(id)) {
                                    node.collider.collider_type = collider_type;
                                }
                            });
                        }
                    }
                } else if let Some(raw) = command.strip_prefix("inspector.body-type:") {
                    if let Some((raw_id, raw_kind)) = raw.split_once(':') {
                        if let (Ok(id), Some(body_type)) =
                            (raw_id.parse::<usize>(), parse_body_type(raw_kind))
                        {
                            runtime.mutate_scene(scene, |scene| {
                                if let Some(node) = scene.get_mut(SceneNodeId(id)) {
                                    if body_type == raf_core::scene::RigidBodyType::Static
                                        && node.rigid_body.body_type != body_type
                                    {
                                        node.rigid_body.velocity = glam::Vec3::ZERO;
                                        node.rigid_body.angular_velocity = glam::Vec3::ZERO;
                                    }
                                    node.rigid_body.body_type = body_type;
                                }
                            });
                        }
                    }
                } else if let Some(raw) = command.strip_prefix("inspector.base-color-texture:") {
                    if let Some((raw_id, raw_path)) = raw.split_once(':') {
                        if let Ok(id) = raw_id.parse::<usize>() {
                            if let Some(path) = validate_project_texture_path(raw_path) {
                                let id = SceneNodeId(id);
                                runtime.mutate_scene(scene, |scene| {
                                    if let Some(node) = scene.get_mut(id) {
                                        node.base_color_texture = path;
                                    }
                                });
                            }
                        }
                    }
                } else if let Some(raw_id) = command.strip_prefix("inspector.visibility:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        let id = SceneNodeId(id);
                        runtime.mutate_scene(scene, |scene| {
                            if let Some(node) = scene.get_mut(id) {
                                node.visible = !node.visible;
                            }
                        });
                    }
                } else if let Some(raw) = command.strip_prefix("inspector.toggle:") {
                    let mut parts = raw.splitn(3, ':');
                    let key = parts.next().unwrap_or_default();
                    let value = parts
                        .next()
                        .is_some_and(|value| matches!(value, "true" | "1" | "yes" | "on"));
                    let Some(raw_id) = parts.next() else {
                        continue;
                    };
                    if let Ok(id) = raw_id.parse::<usize>() {
                        let id = SceneNodeId(id);
                        if key.starts_with("inspector.particle.") {
                            runtime.mutate_scene(scene, |scene| {
                                if let Some(node) = scene.get_mut(id) {
                                    if let Some(component) = node.particle_system.as_mut() {
                                        match key {
                                            "inspector.particle.play_on_start" => {
                                                component.play_on_start = value;
                                                component.playback = if value {
                                                    raf_core::scene::ParticlePlayback::Playing
                                                } else {
                                                    raf_core::scene::ParticlePlayback::Stopped
                                                };
                                            }
                                            "inspector.particle.looping" => {
                                                component.looping = value
                                            }
                                            "inspector.particle.visible" => {
                                                component.visible = value
                                            }
                                            _ => {}
                                        }
                                    }
                                }
                            });
                            continue;
                        }
                        if key.starts_with("inspector.billboard.") {
                            crate::native_billboard_ui::handle_toggle(
                                runtime,
                                scene,
                                project,
                                key,
                                value,
                                id,
                                &mut console_outputs,
                            );
                            continue;
                        }
                        if key == "inspector.physics.body_owner" {
                            let parent = scene.get(id).and_then(|node| node.parent);
                            let parent_uuid = parent
                                .filter(|parent| scene.is_valid_node(*parent))
                                .and_then(|parent| scene.get(parent))
                                .filter(|parent| {
                                    parent.rigid_body.enabled
                                        && parent.collider.body_owner.is_none()
                                })
                                .map(|parent| parent.uuid)
                                .filter(|uuid| {
                                    scene
                                        .iter()
                                        .filter(|(candidate, node)| {
                                            scene.is_valid_node(*candidate) && node.uuid == *uuid
                                        })
                                        .count()
                                        == 1
                                });
                            let child_has_body =
                                scene.get(id).is_some_and(|node| node.rigid_body.enabled);
                            if value && (parent_uuid.is_none() || child_has_body) {
                                console_outputs.push(CommandOutput::error(
                                    raf_core::i18n::t("app.physics", runtime.ui_language),
                                    raf_core::i18n::t(
                                        "runtime.invalid_compound_owner",
                                        runtime.ui_language,
                                    ),
                                ));
                                continue;
                            }
                            runtime.mutate_scene(scene, |scene| {
                                if let Some(node) = scene.get_mut(id) {
                                    node.collider.body_owner =
                                        if value { parent_uuid } else { None };
                                }
                            });
                            continue;
                        }
                        if key == "inspector.physics.enabled"
                            && value
                            && scene
                                .get(id)
                                .is_some_and(|node| node.collider.body_owner.is_some())
                        {
                            console_outputs.push(CommandOutput::error(
                                raf_core::i18n::t("app.physics", runtime.ui_language),
                                raf_core::i18n::t(
                                    "runtime.invalid_compound_owner",
                                    runtime.ui_language,
                                ),
                            ));
                            continue;
                        }
                        if key == "inspector.physics.enabled" && !value {
                            let owner = scene.get(id).map(|node| node.uuid);
                            let has_dependents = scene.iter().any(|(candidate, node)| {
                                scene.is_valid_node(candidate)
                                    && owner.is_some()
                                    && node.collider.body_owner == owner
                            });
                            if has_dependents {
                                console_outputs.push(CommandOutput::error(
                                    raf_core::i18n::t("app.physics", runtime.ui_language),
                                    raf_core::i18n::t(
                                        "runtime.compound_owner_in_use",
                                        runtime.ui_language,
                                    ),
                                ));
                                continue;
                            }
                        }
                        if matches!(
                            key,
                            "inspector.shadows.casts" | "inspector.shadows.receives"
                        ) {
                            let Some(node) = scene.get(id) else {
                                continue;
                            };
                            let property = if key.ends_with("casts") {
                                "casts_shadows"
                            } else {
                                "receives_shadows"
                            };
                            let command =
                                format!("/game.update target={} {property}={value}", node.uuid);
                            let before = scene.clone();
                            let output = apply_console_command(runtime, scene, project, &command);
                            if output.changed {
                                runtime.record_scene_change(before, scene);
                            }
                            console_outputs.push(output);
                            continue;
                        }
                        if key.starts_with("inspector.camera.") {
                            let Some(node) = scene.get(id) else {
                                continue;
                            };
                            let command = if key == "inspector.camera.enabled" {
                                format!(
                                    "/game.camera target={} action={}",
                                    node.uuid,
                                    if value { "add" } else { "remove" }
                                )
                            } else {
                                format!(
                                    "/game.camera target={} action=set orthographic={value}",
                                    node.uuid
                                )
                            };
                            let before = scene.clone();
                            let output = apply_console_command(runtime, scene, project, &command);
                            if output.changed {
                                runtime.record_scene_change(before, scene);
                            }
                            console_outputs.push(output);
                            continue;
                        }
                        runtime.mutate_scene(scene, |scene| {
                            let Some(node) = scene.get_mut(id) else {
                                return;
                            };
                            match key {
                                "inspector.audio.enabled" => node.audio_source.enabled = value,
                                "inspector.audio.autoplay" => node.audio_source.autoplay = value,
                                "inspector.audio.looping" => node.audio_source.looping = value,
                                "inspector.audio.spatial" => node.audio_source.spatial = value,
                                "inspector.surface.unlit" => node.surface.unlit = value,
                                "inspector.surface.double_sided" => {
                                    node.surface.double_sided = value
                                }
                                "inspector.light.enabled" => {
                                    if value {
                                        node.light.get_or_insert_with(Default::default);
                                    } else {
                                        node.light = None;
                                    }
                                }
                                "inspector.physics.enabled" => node.rigid_body.enabled = value,
                                "inspector.physics.gravity" => node.rigid_body.use_gravity = value,
                                "inspector.physics.character" => {
                                    node.rigid_body.is_character = value
                                }
                                "inspector.physics.translation_lock_x" => {
                                    node.rigid_body.translation_locks[0] = value
                                }
                                "inspector.physics.translation_lock_y" => {
                                    node.rigid_body.translation_locks[1] = value
                                }
                                "inspector.physics.translation_lock_z" => {
                                    node.rigid_body.translation_locks[2] = value
                                }
                                "inspector.physics.rotation_lock_x" => {
                                    node.rigid_body.rotation_locks[0] = value
                                }
                                "inspector.physics.rotation_lock_y" => {
                                    node.rigid_body.rotation_locks[1] = value
                                }
                                "inspector.physics.rotation_lock_z" => {
                                    node.rigid_body.rotation_locks[2] = value
                                }
                                "inspector.physics.trigger" => node.rigid_body.is_trigger = value,
                                _ => {}
                            }
                        });
                    }
                } else if let Some(raw) = command.strip_prefix("inspector.color.hsv:") {
                    let mut parts = raw.splitn(4, ':');
                    let hue = parts.next().and_then(|value| value.parse::<f32>().ok());
                    let saturation = parts.next().and_then(|value| value.parse::<f32>().ok());
                    let value = parts.next().and_then(|value| value.parse::<f32>().ok());
                    let Some(raw_id) = parts.next() else {
                        continue;
                    };
                    if let (Some(hue), Some(saturation), Some(value), Ok(id)) =
                        (hue, saturation, value, raw_id.parse::<usize>())
                    {
                        if hue.is_finite() && saturation.is_finite() && value.is_finite() {
                            let id = SceneNodeId(id);
                            runtime.mutate_scene(scene, |scene| {
                                if let Some(node) = scene.get_mut(id) {
                                    node.color = hsv_to_node_color(
                                        HsvColor {
                                            hue,
                                            saturation,
                                            value,
                                        },
                                        node.color.a,
                                    );
                                }
                            });
                        }
                    }
                } else if let Some(raw) = command.strip_prefix("inspector.color.hue:") {
                    let Some((raw_hue, raw_id)) = raw.split_once(':') else {
                        continue;
                    };
                    if let (Ok(hue), Ok(id)) = (raw_hue.parse::<f32>(), raw_id.parse::<usize>()) {
                        if hue.is_finite() {
                            let id = SceneNodeId(id);
                            runtime.mutate_scene(scene, |scene| {
                                if let Some(node) = scene.get_mut(id) {
                                    let mut hsv = rgb_to_hsv(node.color);
                                    hsv.hue = hue.rem_euclid(360.0);
                                    node.color = hsv_to_node_color(hsv, node.color.a);
                                }
                            });
                        }
                    }
                } else if let Some(kind) = command.strip_prefix("inspector.light.kind:") {
                    let kind = match kind {
                        "spot" => raf_core::scene::LightKind::Spot,
                        _ => raf_core::scene::LightKind::Point,
                    };
                    let selected = runtime.game_viewport().selected.first().copied();
                    if let Some(id) = selected {
                        runtime.mutate_scene(scene, |scene| {
                            if let Some(node) = scene.get_mut(id) {
                                let light = node.light.get_or_insert_with(Default::default);
                                light.kind = kind;
                            }
                        });
                    }
                } else if let Some(raw) = command.strip_prefix("inspector.appearance.opacity:") {
                    let Some((raw_percentage, raw_id)) = raw.split_once(':') else {
                        continue;
                    };
                    if let (Ok(percentage), Ok(id)) =
                        (raw_percentage.parse::<f32>(), raw_id.parse::<usize>())
                    {
                        if percentage.is_finite() {
                            let alpha =
                                (percentage.clamp(0.0, 100.0) / 100.0 * 255.0).round() as u8;
                            let id = SceneNodeId(id);
                            runtime.mutate_scene(scene, |scene| {
                                if let Some(node) = scene.get_mut(id) {
                                    node.color.a = alpha;
                                }
                            });
                        }
                    }
                } else if let Some(raw) = command.strip_prefix("inspector.color.range:") {
                    let mut parts = raw.splitn(3, ':');
                    let key = parts.next().unwrap_or_default();
                    let value = parts
                        .next()
                        .and_then(|value| value.parse::<f32>().ok())
                        .map(|value| value.round().clamp(0.0, 255.0) as u8);
                    let Some(raw_id) = parts.next() else {
                        continue;
                    };
                    let Some(channel) = key.strip_prefix("inspector.color.") else {
                        continue;
                    };
                    if let (Some(value), Ok(id)) = (value, raw_id.parse::<usize>()) {
                        let id = SceneNodeId(id);
                        runtime.mutate_scene(scene, |scene| {
                            if let Some(node) = scene.get_mut(id) {
                                match channel {
                                    "r" => node.color.r = value,
                                    "g" => node.color.g = value,
                                    "b" => node.color.b = value,
                                    "a" => node.color.a = value,
                                    _ => {}
                                }
                            }
                        });
                    }
                } else if let Some(raw) = command.strip_prefix("inspector.range:") {
                    let mut parts = raw.splitn(3, ':');
                    let key = parts.next().unwrap_or_default();
                    let value = parts
                        .next()
                        .and_then(|value| value.parse::<f32>().ok())
                        .filter(|value| value.is_finite());
                    let Some(raw_id) = parts.next() else {
                        continue;
                    };
                    if let (Some(value), Ok(id)) = (value, raw_id.parse::<usize>()) {
                        let id = SceneNodeId(id);
                        runtime.mutate_scene(scene, |scene| {
                            let Some(node) = scene.get_mut(id) else {
                                return;
                            };
                            if key == "inspector.audio.volume" {
                                node.audio_source.volume = value.clamp(0.0, 1.0);
                            } else if key == "inspector.particle.time_scale" {
                                if let Some(component) = node.particle_system.as_mut() {
                                    component.time_scale = value.clamp(0.0, 4.0);
                                }
                            } else if key == "inspector.particle.rate_scale" {
                                if let Some(component) = node.particle_system.as_mut() {
                                    component.rate_scale = value.clamp(0.0, 4.0);
                                }
                            } else if key == "inspector.particle.max_particles" {
                                if let Some(component) = node.particle_system.as_mut() {
                                    component.max_particles =
                                        value.round().clamp(0.0, 250_000.0) as u32;
                                }
                            } else if let Some(field_name) =
                                key.strip_prefix("inspector.material.highlight.")
                            {
                                if let Some(material) = node.material.clone() {
                                    let mut asset = material.asset.clone();
                                    match field_name {
                                        "intensity" => {
                                            asset.highlight.intensity = value.clamp(0.0, 8.0)
                                        }
                                        "pulse_speed" => {
                                            asset.highlight.pulse_speed = value.clamp(0.0, 16.0)
                                        }
                                        _ => return,
                                    }
                                    if asset.validate().is_ok() {
                                        node.material =
                                            Some(raf_core::scene::MaterialRef {
                                                path: material.path.clone(),
                                                asset,
                                            });
                                    }
                                }
                            } else if let Some(channel) =
                                key.strip_prefix("inspector.particle.color_tint.")
                            {
                                if let Some(component) = node.particle_system.as_mut() {
                                    let channel_value = value.round().clamp(0.0, 255.0) as u8;
                                    match channel {
                                        "r" => component.color_tint[0] = channel_value,
                                        "g" => component.color_tint[1] = channel_value,
                                        "b" => component.color_tint[2] = channel_value,
                                        "a" => component.color_tint[3] = channel_value,
                                        _ => return,
                                    }
                                }
                            } else if key == "inspector.physics.damping" {
                                node.rigid_body.damping = value.clamp(0.0, 1.0);
                            } else if let Some(axis) = key.strip_prefix("inspector.surface.tiling.")
                            {
                                let mut surface = node.surface;
                                let tiling = value.clamp(0.25, 128.0);
                                match axis {
                                    "x" => surface.texture_tiling[0] = tiling,
                                    "y" => surface.texture_tiling[1] = tiling,
                                    _ => return,
                                }
                                if surface.validate().is_ok() {
                                    node.surface = surface;
                                }
                            }
                        });
                    }
                } else if let Some(raw) = command.strip_prefix("inspector.material.highlight.toggle:") {
                    let mut parts = raw.splitn(2, ':');
                    let enabled = parts.next().unwrap_or_default() == "true";
                    if let Some(raw_id) = parts.next() {
                        if let Ok(id) = raw_id.parse::<usize>() {
                            runtime.mutate_scene(scene, |scene| {
                                if let Some(node) = scene.get_mut(SceneNodeId(id)) {
                                    if let Some(material) = node.material.clone() {
                                        let mut asset = material.asset.clone();
                                        asset.highlight.enabled = enabled;
                                        if asset.validate().is_ok() {
                                            node.material =
                                                Some(raf_core::scene::MaterialRef {
                                                    path: material.path.clone(),
                                                    asset,
                                                });
                                        }
                                    }
                                }
                            });
                        }
                    }
                } else if let Some(raw_id) = command.strip_prefix("inspector.lock:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        let id = SceneNodeId(id);
                        runtime.mutate_scene(scene, |scene| {
                            if let Some(node) = scene.get_mut(id) {
                                node.locked = !node.locked;
                            }
                        });
                    }
                } else if let Some(raw_id) = command.strip_prefix("inspector.reset-transform:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        let id = SceneNodeId(id);
                        runtime.mutate_scene(scene, |scene| {
                            if let Some(node) = scene.get_mut(id) {
                                node.position = glam::Vec3::ZERO;
                                node.rotation = glam::Vec3::ZERO;
                                node.scale = glam::Vec3::ONE;
                            }
                        });
                    }
                } else if let Some(raw_id) = command.strip_prefix("inspector.reset-all:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        let id = SceneNodeId(id);
                        runtime.mutate_scene(scene, |scene| {
                            if let Some(node) = scene.get_mut(id) {
                                node.position = glam::Vec3::ZERO;
                                node.rotation = glam::Vec3::ZERO;
                                node.scale = glam::Vec3::ONE;
                                node.color =
                                    raf_core::scene::NodeColor::for_primitive(node.primitive);
                            }
                        });
                    }
                } else if command == crate::application_menu::command::EDIT_UNDO {
                    runtime.undo_prefer_terrain(scene);
                } else if command == crate::application_menu::command::EDIT_REDO {
                    runtime.redo_prefer_terrain(scene);
                } else if command == crate::application_menu::command::EDIT_DUPLICATE {
                    runtime.duplicate_selected(scene);
                } else if command == crate::application_menu::command::EDIT_COPY {
                    runtime.copy_selected();
                } else if command == crate::application_menu::command::EDIT_PASTE {
                    runtime.paste_selected(scene);
                } else if command == crate::application_menu::command::EDIT_DELETE {
                    runtime.delete_selected(scene);
                } else if command == crate::application_menu::command::EDIT_SELECT_ALL {
                    runtime.select_all(scene);
                } else if command == crate::application_menu::command::PROJECT_SAVE {
                    if let Some(project) = project {
                        if let Err(error) =
                            save_project_document(project, scene, runtime.node_graph())
                        {
                            tracing::warn!(%error, "native project save failed");
                        } else {
                            saved_document = true;
                        }
                    }
                } else if command == crate::application_menu::command::VIEW_GRID {
                    let viewport = runtime.game_viewport_mut();
                    viewport.grid_visible = !viewport.grid_visible;
                } else if let Some(raw_id) = command.strip_prefix("hierarchy.duplicate:") {
                    if let Ok(id) = raw_id.parse::<usize>() {
                        runtime.select_node(scene, SceneNodeId(id));
                        runtime.duplicate_selected(scene);
                    }
                } else if let Some(raw) = command.strip_prefix("authoring.asset:") {
                    if let (Ok(args), Some(project)) =
                        (serde_json::from_str::<serde_json::Value>(raw), project)
                    {
                        let path = args["path"].as_str().unwrap_or("");
                        let parent = args["parent"].as_u64().map(|id| SceneNodeId(id as usize));
                        match crate::authoring_placement::AssetPlacement::prepare(
                            path,
                            &project.path,
                            parent,
                            args["drag"].as_bool().unwrap_or(false),
                        ) {
                            Ok(placement) => {
                                runtime.game_viewport_mut().placement = Some(placement);
                                runtime.request_canvas_frame();
                            }
                            Err(key) => console_outputs.push(CommandOutput::error(
                                raf_core::i18n::t("assets.insert", runtime.ui_language),
                                raf_core::i18n::t(&key, runtime.ui_language),
                            )),
                        }
                    }
                } else if let Some(path) = command.strip_prefix("assets.apply-texture:") {
                    let selected = runtime.game_viewport().selected.clone();
                    runtime.mutate_scene(scene, |scene| {
                        for id in &selected {
                            if let Some(node) = scene.get_mut(*id) {
                                if !node.locked
                                    && !node.is_folder
                                    && node.primitive != raf_core::scene::Primitive::Empty
                                {
                                    node.base_color_texture = Some(path.to_string());
                                }
                            }
                        }
                    });
                } else if let Some(slug) = command.strip_prefix("assets.create-primitive:") {
                    if let Some(primitive) = parse_primitive_slug(slug) {
                        runtime.create_primitive(scene, primitive);
                    }
                } else if let Some(raw) = command.strip_prefix("assets.create-script:") {
                    let mut parts = raw.splitn(2, ':');
                    let language = parts.next().unwrap_or("rhai");
                    let name = sanitize_asset_name(parts.next().unwrap_or("new_script"));
                    if let Some(project) = project {
                        if let Err(error) = create_asset_script(&project.path, language, &name) {
                            tracing::warn!(%error, "native asset script creation failed");
                            console_outputs.push(CommandOutput::error("Create script", error));
                        }
                    }
                } else if command == "assets.create-material" {
                    if let Some(project) = project {
                        let document =
                            raf_assets::material_document::MaterialDocument::default();
                        if let Err(error) = raf_assets::material_document::create_material_document(
                            &project.path,
                            "materials/material.rafmat",
                            &document,
                        ) {
                            tracing::warn!(%error, "native material asset creation failed");
                            console_outputs.push(CommandOutput::error(
                                raf_core::i18n::t("assets.create_material", runtime.ui_language),
                                error,
                            ));
                        }
                    }
                } else if command == "assets.create-sprite" {
                    runtime.mutate_scene(scene, |scene| {
                        let id = scene.add_root_with_primitive(
                            "Sprite",
                            raf_core::scene::Primitive::Sphere2D,
                        );
                        if let Some(node) = scene.get_mut(id) {
                            let mut reference = node.material.clone().unwrap_or_default();
                            reference.asset.name = "Sprite".to_string();
                            reference.asset.billboard_mode =
                                raf_core::scene::MaterialBillboardMode::CameraYaw;
                            if reference.asset.validate().is_ok() {
                                node.material = Some(reference);
                            }
                            node.position.y = 0.85;
                        }
                    });
                } else if let Some(raw) = command.strip_prefix("assets.create-billboard:") {
                    let (raw_name, texture) = raw
                        .rsplit_once(':')
                        .map(|(name, texture)| (name, Some(texture)))
                        .unwrap_or((raw, None));
                    let name = sanitize_asset_name(raw_name);
                    let texture = texture.filter(|value| !value.trim().is_empty());
                    if let Some(project) = project {
                        match crate::billboard_assets::create_billboard_asset(
                            &project.path,
                            &name,
                            texture,
                        ) {
                            Ok(row) => console_outputs.push(CommandOutput::changed(
                                raf_core::i18n::t("assets.create_billboard", runtime.ui_language),
                                vec![row],
                                serde_json::json!({"ok": true}),
                            )),
                            Err(error) => {
                                tracing::warn!(%error, "native billboard asset creation failed");
                                console_outputs.push(CommandOutput::error(
                                    raf_core::i18n::t("assets.create_billboard", runtime.ui_language),
                                    error,
                                ));
                            }
                        }
                    }
                } else if let Some(raw) = command.strip_prefix("assets.create-particle:") {
                    let mut parts = raw.splitn(2, ':');
                    let template = parts.next().unwrap_or("blank");
                    let name = sanitize_asset_name(parts.next().unwrap_or("new_particle"));
                    if let Some(project) = project {
                        if let Err(error) = crate::particle_assets::create_particle_asset(
                            &project.path,
                            template,
                            &name,
                        ) {
                            tracing::warn!(%error, "native particle asset creation failed");
                            console_outputs
                                .push(CommandOutput::error("Create particle asset", error));
                        }
                    }
                } else if let Some(raw) = command.strip_prefix("assets.create-file:") {
                    if let Some(project) = project {
                        let name = sanitize_asset_name(raw);
                        let path = project.path.join("assets").join(format!("{name}.txt"));
                        if let Err(error) = std::fs::create_dir_all(project.path.join("assets"))
                            .and_then(|_| std::fs::write(&path, ""))
                        {
                            tracing::warn!(%error, path = %path.display(), "native asset file creation failed");
                            console_outputs
                                .push(CommandOutput::error("Create file", error.to_string()));
                        }
                    }
                } else if let Some(raw) = command.strip_prefix("assets.rename:") {
                    let (row, new_name) = match raw.split_once(':') {
                        Some((row, new_name)) => (row, new_name),
                        None => (raw, ""),
                    };
                    if let Some(project) = project {
                        let result = if animation_asset_in_use(scene, row) {
                            Err(raf_core::i18n::t(
                                "animation.asset_in_use",
                                runtime.ui_language,
                            ))
                        } else if raf_assets::animation_asset::is_animation_asset(row)
                            && !raf_assets::animation_asset::is_animation_asset(new_name)
                        {
                            Err(raf_core::i18n::t(
                                "animation.keep_extension",
                                runtime.ui_language,
                            ))
                        } else {
                            rename_asset_file(&project.path, row, new_name)
                        };
                        if let Err(error) = result {
                            tracing::warn!(%error, row, "native asset rename failed");
                            console_outputs.push(CommandOutput::error("Rename asset", error));
                        }
                    }
                } else if let Some(row) = command.strip_prefix("assets.duplicate:") {
                    if let Some(project) = project {
                        if let Err(error) = duplicate_asset_file(&project.path, row) {
                            tracing::warn!(%error, row, "native asset duplication failed");
                            console_outputs.push(CommandOutput::error("Duplicate asset", error));
                        }
                    }
                } else if let Some(row) = command.strip_prefix("assets.delete:") {
                    if let Some(project) = project {
                        let result = if animation_asset_in_use(scene, row) {
                            Err(raf_core::i18n::t(
                                "animation.asset_in_use",
                                runtime.ui_language,
                            ))
                        } else {
                            delete_asset_file(&project.path, row)
                        };
                        if let Err(error) = result {
                            tracing::warn!(%error, row, "native asset deletion failed");
                            console_outputs.push(CommandOutput::error("Delete asset", error));
                        }
                    }
                } else if let Some(row) = command.strip_prefix("assets.reveal:") {
                    if let Some(path) =
                        project.and_then(|project| asset_absolute_path_of(&project.path, row))
                    {
                        if !crate::script_support::open_path_in_file_manager(&path) {
                            console_outputs.push(CommandOutput::error(
                                "Show in file manager",
                                "the system file manager could not be opened".to_string(),
                            ));
                        }
                    }
                } else if let Some(row) = command.strip_prefix("assets.open.manager:") {
                    if let Some(path) =
                        project.and_then(|project| asset_absolute_path_of(&project.path, row))
                    {
                        if !crate::script_support::open_path_in_file_manager(&path) {
                            console_outputs.push(CommandOutput::error(
                                "Show in file manager",
                                "the system file manager could not be opened".to_string(),
                            ));
                        }
                    }
                } else if let Some(row) = command.strip_prefix("assets.open.with:") {
                    if let Some(path) =
                        project.and_then(|project| asset_absolute_path_of(&project.path, row))
                    {
                        if !crate::script_support::open_with_system_dialog(&path) {
                            console_outputs.push(CommandOutput::error(
                                "Open with",
                                "no system application chooser is available".to_string(),
                            ));
                        }
                    }
                } else if let Some(row) = command.strip_prefix("assets.open.editor:") {
                    match project.and_then(|project| asset_absolute_path_of(&project.path, row)) {
                        Some(path)
                            if crate::script_support::open_script_in_external_editor(&path) => {}
                        _ => console_outputs.push(CommandOutput::error(
                            "Open in editor",
                            "no external editor could be launched for this asset".to_string(),
                        )),
                    }
                } else if let Some(row) = command.strip_prefix("assets.open.yoll:") {
                    let path =
                        project.and_then(|project| asset_absolute_path_of(&project.path, row));
                    if !crate::script_support::open_in_yoll_ide(path.as_deref()) {
                        console_outputs.push(CommandOutput::error(
                            "Open in Yoll IDE",
                            "Yoll IDE is not installed; its documentation was opened instead"
                                .to_string(),
                        ));
                    }
                } else if let Some(raw) = command.strip_prefix("nodes.add.at:") {
                    // Quick-add from the canvas palette: the spawn point is
                    // already in world units and snapped by the host. This must
                    // be tested before the plain `nodes.add.` prefix.
                    let mut parts = raw.split(':');
                    let (Some(slug), Some(raw_x), Some(raw_y)) =
                        (parts.next(), parts.next(), parts.next())
                    else {
                        continue;
                    };
                    if let (Some(mut node), (Ok(x), Ok(y))) = (
                        raf_nodes::catalog::create(slug),
                        (raw_x.trim().parse::<f32>(), raw_y.trim().parse::<f32>()),
                    ) {
                        if x.is_finite() && y.is_finite() {
                            node.position = [x, y];
                        }
                        runtime.add_graph_node(node);
                    }
                } else if let Some(slug) = command.strip_prefix("nodes.add.") {
                    if let Some(node) = raf_nodes::catalog::create(slug) {
                        runtime.add_graph_node(node);
                    }
                } else if let Some(raw) = command.strip_prefix("nodes.connect:") {
                    let mut parts = raw.splitn(4, ':');
                    let (
                        Some(raw_first_node),
                        Some(raw_first_pin),
                        Some(raw_second_node),
                        Some(raw_second_pin),
                    ) = (parts.next(), parts.next(), parts.next(), parts.next())
                    else {
                        continue;
                    };
                    let parsed = (
                        uuid::Uuid::parse_str(raw_first_node),
                        uuid::Uuid::parse_str(raw_first_pin),
                        uuid::Uuid::parse_str(raw_second_node),
                        uuid::Uuid::parse_str(raw_second_pin),
                    );
                    if let (Ok(first_node), Ok(first_pin), Ok(second_node), Ok(second_pin)) = parsed
                    {
                        if let Err(error) = runtime.connect_graph_pins(
                            raf_nodes::NodeId(first_node),
                            first_pin,
                            raf_nodes::NodeId(second_node),
                            second_pin,
                        ) {
                            tracing::warn!(%error, "native node connection rejected");
                        }
                    }
                } else if let Some(raw) = command.strip_prefix("nodes.disconnect.") {
                    if let Ok(connection_id) = uuid::Uuid::parse_str(raw) {
                        runtime.disconnect_graph_connection(connection_id);
                    }
                } else if let Some(raw) = command.strip_prefix("nodes.disconnect_all.") {
                    if let Ok(node_id) = uuid::Uuid::parse_str(raw) {
                        let node_id = raf_nodes::NodeId(node_id);
                        let connections_to_remove: Vec<uuid::Uuid> = runtime
                            .node_graph()
                            .connections
                            .iter()
                            .filter(|c| c.from_node == node_id || c.to_node == node_id)
                            .map(|c| c.id)
                            .collect();
                        for conn_id in connections_to_remove {
                            runtime.disconnect_graph_connection(conn_id);
                        }
                    }
                } else if let Some(raw) = command.strip_prefix("nodes.duplicate.") {
                    if let Ok(node_id) = uuid::Uuid::parse_str(raw) {
                        let node_id = raf_nodes::NodeId(node_id);
                        if let Some(node) = runtime.node_graph().node(node_id).cloned() {
                            let mut duplicate = node.clone();
                            duplicate.id = raf_nodes::NodeId::new();
                            duplicate.position = [node.position[0] + 28.0, node.position[1] + 28.0];
                            for pin in &mut duplicate.pins {
                                pin.id = uuid::Uuid::new_v4();
                            }
                            runtime.add_graph_node(duplicate);
                        }
                    }
                } else if let Some(raw) = command.strip_prefix("nodes.property.set:") {
                    let mut parts = raw.splitn(3, ':');
                    let (Some(raw_node), Some(key), Some(value)) =
                        (parts.next(), parts.next(), parts.next())
                    else {
                        continue;
                    };
                    if let Ok(node_id) = uuid::Uuid::parse_str(raw_node) {
                        runtime.update_graph_node_property(raf_nodes::NodeId(node_id), key, value);
                    }
                } else if let Some(raw) = command.strip_prefix("nodes.drag.start:") {
                    let mut parts = raw.split(':');
                    let (Some(raw_id), Some(raw_x), Some(raw_y)) =
                        (parts.next(), parts.next(), parts.next())
                    else {
                        continue;
                    };
                    if let (Ok(id), Ok(x), Ok(y)) = (
                        uuid::Uuid::parse_str(raw_id),
                        raw_x.parse::<f32>(),
                        raw_y.parse::<f32>(),
                    ) {
                        runtime.begin_graph_node_drag(raf_nodes::NodeId(id), [x, y]);
                    }
                } else if let Some(raw) = command.strip_prefix("nodes.drag.move:") {
                    let mut parts = raw.split(':');
                    let (Some(raw_id), Some(raw_x), Some(raw_y)) =
                        (parts.next(), parts.next(), parts.next())
                    else {
                        continue;
                    };
                    if let (Ok(id), Ok(x), Ok(y)) = (
                        uuid::Uuid::parse_str(raw_id),
                        raw_x.parse::<f32>(),
                        raw_y.parse::<f32>(),
                    ) {
                        runtime.move_graph_node_drag(raf_nodes::NodeId(id), [x, y]);
                    }
                } else if command == "nodes.drag.end" {
                    runtime.end_graph_node_drag();
                } else if let Some(raw_id) = command.strip_prefix("nodes.select.") {
                    if let Ok(id) = uuid::Uuid::parse_str(raw_id) {
                        runtime.select_graph_node(raf_nodes::NodeId(id));
                    }
                } else if let Some(raw_id) = command.strip_prefix("nodes.delete.") {
                    if let Ok(id) = uuid::Uuid::parse_str(raw_id) {
                        runtime.delete_graph_node(raf_nodes::NodeId(id));
                    }
                } else if command == "nodes.new-graph" {
                    runtime.reset_graph();
                } else if command == "nodes.undo" {
                    runtime.undo_node_graph();
                } else if command == "nodes.redo" {
                    runtime.redo_node_graph();
                } else if command == "nodes.clear-selection" {
                    runtime.clear_graph_selection();
                } else if command == "nodes.compile" {
                    let success = runtime.validate_node_graph();
                    if success {
                        match raf_nodes::runtime_compiler::to_rhai(runtime.node_graph()).and_then(
                            |source| {
                                let engine =
                                    raf_script::backends::rhai_backend::create_engine(100_000);
                                raf_script::backends::rhai_backend::compile_source(
                                    &engine,
                                    "session:nodes",
                                    &source,
                                )
                                .map(|_| source)
                                .map_err(|e| e.to_string())
                            },
                        ) {
                            Ok(source) => console_outputs.push(CommandOutput::info(
                                "Nodes",
                                vec!["Runtime graph compiled; Play will execute this snapshot."
                                    .into()],
                                serde_json::json!({"source":source}),
                            )),
                            Err(error) => {
                                console_outputs.push(CommandOutput::error("Nodes runtime", error))
                            }
                        }
                    }
                    tracing::info!(
                        nodes = runtime.node_graph().nodes.len(),
                        links = runtime.node_graph().connections.len(),
                        success,
                        "native node graph validation requested"
                    );
                } else {
                    tracing::debug!(command = %command, "native workbench command queued");
                }
            }
        }
    }
    (console_outputs, saved_document)
}

fn sanitize_asset_name(value: &str) -> String {
    let value = value.trim();
    let sanitized: String = value
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
        .take(64)
        .collect();
    if sanitized.is_empty() {
        "new_asset".to_string()
    } else {
        sanitized
    }
}

// ---------------------------------------------------------------------------
// Assets rows: one convention shared by the filesystem work and the panel
// expectation the workbench verifies against the next catalog.
// ---------------------------------------------------------------------------

/// Folder and extension a script creation publishes for `language`.
fn asset_script_target(language: &str) -> (&'static str, &'static str) {
    match language {
        "rust" => ("scripts", "rs"),
        "cpp" => ("scripts", "cpp"),
        _ => ("scripts", "rhai"),
    }
}

/// Catalog row a script creation would publish.
pub(crate) fn asset_script_row(language: &str, name: &str) -> String {
    let (folder, extension) = asset_script_target(language);
    format!("{folder}/{}.{extension}", sanitize_asset_name(name))
}

/// Catalog row a plain file creation would publish.
pub(crate) fn asset_file_row(name: &str) -> String {
    format!("{}.txt", sanitize_asset_name(name))
}

/// Catalog row a particle asset creation would publish.
pub(crate) fn asset_particle_row(name: &str) -> String {
    format!("particles/{}.rafparticle", sanitize_asset_name(name))
}

/// Catalog row a billboard asset creation would publish.
pub(crate) fn asset_billboard_row(name: &str) -> String {
    format!("billboards/{}.rafbillboard", sanitize_asset_name(name))
}

/// Catalog row a rename would publish, keeping the file in its current folder.
pub(crate) fn asset_rename_row(row: &str, new_name: &str) -> String {
    match row.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/{new_name}"),
        None => new_name.to_string(),
    }
}

/// Catalog row a duplication would publish, appending `_copy` to the stem.
pub(crate) fn asset_duplicate_row(row: &str) -> String {
    let (folder, file_name) = match row.rsplit_once('/') {
        Some((folder, file_name)) => (folder, file_name),
        None => ("", row),
    };
    let (stem, extension) = if raf_assets::animation_asset::is_animation_asset(file_name) {
        let suffix = raf_assets::animation_asset::SUFFIX;
        (
            &file_name[..file_name.len() - suffix.len()],
            Some(&suffix[1..]),
        )
    } else {
        match file_name.rsplit_once('.') {
            Some((stem, extension)) => (stem, Some(extension)),
            None => (file_name, None),
        }
    };
    let duplicated = match extension {
        Some(extension) => format!("{stem}_copy.{extension}"),
        None => format!("{stem}_copy"),
    };
    if folder.is_empty() {
        duplicated
    } else {
        format!("{folder}/{duplicated}")
    }
}

fn bind_animation_asset(
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    data: &str,
) -> Result<(), String> {
    #[derive(serde::Deserialize)]
    struct Binding {
        target: uuid::Uuid,
        asset: Option<String>,
    }
    let binding: Binding = serde_json::from_str(data).map_err(|error| error.to_string())?;
    let project = project.ok_or("Animation binding requires an open project")?;
    let id = scene
        .iter()
        .find(|(_, node)| !node.name.is_empty() && node.uuid == binding.target)
        .map(|(id, _)| id)
        .ok_or("Animation target was removed")?;
    crate::commands::game::animation::validate_link(
        scene,
        id,
        &project.path,
        binding.asset.as_deref(),
    )?;
    runtime.mutate_scene(scene, |scene| {
        if let Some(node) = scene.get_mut(id) {
            node.animation = None;
            node.animation_asset = binding.asset;
        }
    });
    Ok(())
}

fn animation_asset_in_use(scene: &SceneGraph, row: &str) -> bool {
    if !raf_assets::animation_asset::is_animation_asset(row) {
        return false;
    }
    let path = raf_assets::animation_asset::reference(row);
    scene.iter().any(|(_, node)| {
        !node.name.is_empty()
            && node.animation_asset.as_deref().is_some_and(|asset| {
                raf_assets::animation_asset::reference(asset).eq_ignore_ascii_case(&path)
            })
    })
}

/// Absolute path of a catalog row, or `None` for virtual built-in rows.
pub(crate) fn asset_absolute_path_of(
    project_root: &std::path::Path,
    row: &str,
) -> Option<std::path::PathBuf> {
    if row.starts_with("builtin://") {
        return None;
    }
    Some(project_root.join("assets").join(row))
}

/// Renames an asset file to a new name inside its current folder.
pub(crate) fn rename_asset_file(
    project_root: &std::path::Path,
    row: &str,
    new_name: &str,
) -> Result<(), String> {
    let source = asset_absolute_path_of(project_root, row).ok_or("builtin asset has no file")?;
    if !source.is_file() {
        return Err(format!("asset not found: {}", source.display()));
    }
    let sanitized = sanitize_asset_file_name(new_name);
    let target = source.with_file_name(&sanitized);
    if target == source {
        return Err("the new name matches the current name".to_string());
    }
    if target.exists() {
        return Err(format!("asset already exists: {}", target.display()));
    }
    std::fs::rename(&source, &target).map_err(|error| error.to_string())
}

/// Copies an asset file next to itself with a `_copy` suffix.
pub(crate) fn duplicate_asset_file(
    project_root: &std::path::Path,
    row: &str,
) -> Result<(), String> {
    let source = asset_absolute_path_of(project_root, row).ok_or("builtin asset has no file")?;
    if !source.is_file() {
        return Err(format!("asset not found: {}", source.display()));
    }
    let target_row = asset_duplicate_row(row);
    let target = asset_absolute_path_of(project_root, &target_row)
        .ok_or("duplicate target is not a file")?;
    if target.exists() {
        return Err(format!("asset already exists: {}", target.display()));
    }
    std::fs::copy(&source, &target).map_err(|error| error.to_string())?;
    Ok(())
}

/// Deletes an asset file from the project.
pub(crate) fn delete_asset_file(project_root: &std::path::Path, row: &str) -> Result<(), String> {
    let target = asset_absolute_path_of(project_root, row).ok_or("builtin asset has no file")?;
    if !target.is_file() {
        return Err(format!("asset not found: {}", target.display()));
    }
    std::fs::remove_file(&target).map_err(|error| error.to_string())
}

/// Keeps a user-typed file name but rejects separators and reserved characters.
fn sanitize_asset_file_name(value: &str) -> String {
    let value = value.trim();
    let sanitized: String = value
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.' | ' ')
        })
        .take(96)
        .collect();
    if sanitized.is_empty() {
        "new_asset".to_string()
    } else {
        sanitized
    }
}

fn create_asset_script(
    project_root: &std::path::Path,
    language: &str,
    name: &str,
) -> Result<(), String> {
    let (folder, extension, body) = match language {
        "rust" => (
            "scripts",
            "rs",
            "// AuraRafi script\npub fn on_update(delta_seconds: f32) { let _ = delta_seconds; }\n",
        ),
        "cpp" => (
            "scripts",
            "cpp",
            "// AuraRafi script\nvoid on_update(float delta_seconds) { (void)delta_seconds; }\n",
        ),
        _ => (
            "scripts",
            "rhai",
            "// AuraRafi script\nfn on_update(delta_seconds) { let _ = delta_seconds; }\n",
        ),
    };
    let directory = project_root.join("assets").join(folder);
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let path = directory.join(format!("{name}.{extension}"));
    if path.exists() {
        return Err(format!("asset already exists: {}", path.display()));
    }
    std::fs::write(path, body).map_err(|error| error.to_string())
}

pub(crate) fn parse_primitive_slug(value: &str) -> Option<Primitive> {
    Primitive::from_slug(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_rows_follow_the_catalog_convention_shared_with_the_panel() {
        assert_eq!(asset_script_row("rust", "player"), "scripts/player.rs");
        assert_eq!(asset_script_row("cpp", "level"), "scripts/level.cpp");
        assert_eq!(asset_script_row("rhai", "loop"), "scripts/loop.rhai");
        assert_eq!(asset_file_row("data"), "data.txt");
        assert_eq!(
            asset_rename_row("scripts/player.rs", "hero.rs"),
            "scripts/hero.rs"
        );
        assert_eq!(asset_rename_row("notes.txt", "readme.txt"), "readme.txt");
    }

    #[test]
    fn asset_creation_rows_sanitize_the_typed_name() {
        assert_eq!(asset_file_row("../evil name"), "evilname.txt");
        assert_eq!(asset_script_row("rust", "  "), "scripts/new_asset.rs");
    }

    #[test]
    fn asset_duplicate_rows_append_copy_to_the_stem() {
        assert_eq!(
            asset_duplicate_row("scripts/player.rs"),
            "scripts/player_copy.rs"
        );
        assert_eq!(asset_duplicate_row("notes.txt"), "notes_copy.txt");
        assert_eq!(asset_duplicate_row("README"), "README_copy");
    }

    #[test]
    fn builtin_rows_never_resolve_to_a_file_on_disk() {
        let root = std::path::Path::new("C:/project");
        assert!(asset_absolute_path_of(root, "builtin://primitive/cube").is_none());
        assert_eq!(
            asset_absolute_path_of(root, "scripts/player.rs"),
            Some(std::path::PathBuf::from(
                "C:/project/assets/scripts/player.rs"
            ))
        );
    }

    #[test]
    fn inventory_inspector_preserves_valid_data_on_rejected_edits() {
        let mut runtime = NativeEditorRuntime::new(
            crate::editor_layout::EditorLayoutRequest::game([1280.0, 720.0])
        );
        let mut scene = SceneGraph::new();
        let target = scene.add_root_with_primitive("Cup", Primitive::Cube);
        let commit = |field: &str, value: &str| NativeWorkbenchIntent::InspectorCommit {
            target,
            field: format!("inventory.{field}"),
            value: value.to_string(),
        };
        apply_workbench_intents(&mut runtime, &mut scene, None, vec![
            commit("item.attach", ""), commit("definition", "cup"),
            commit("count", "2"), commit("container.attach", ""),
            commit("count", "-1"), commit("definition", "missing.rafitem"),
        ]);
        let node = scene.get(target).unwrap();
        let item = node.item.as_ref().unwrap();
        assert_eq!(item.definition, "cup");
        assert_eq!(item.count, 2);
        assert!(node.container.is_some());
        apply_workbench_intents(&mut runtime, &mut scene, None, vec![commit("item.remove", "")]);
        let node = scene.get(target).unwrap();
        assert!(node.item.is_none() && node.container.is_some());
    }

    #[test]
    fn game_inspector_adds_every_joint_kind_and_toggles_vehicle() {
        let mut runtime =
            NativeEditorRuntime::new(crate::editor_layout::EditorLayoutRequest::game([
                1280.0, 720.0,
            ]));
        let mut scene = SceneGraph::new();
        let owner = scene.add_root_with_primitive("Owner", Primitive::Cube);
        let target = scene.add_root_with_primitive("Target", Primitive::Cube);

        let mut intents = raf_core::scene::joint::JointKind::ALL
            .iter()
            .map(|kind| {
                NativeWorkbenchIntent::Command(format!(
                    "inspector.physics.joint.add:{}:{}:{}",
                    owner.0,
                    target.0,
                    kind.slug()
                ))
            })
            .collect::<Vec<_>>();
        intents.push(NativeWorkbenchIntent::Command(format!(
            "inspector.physics.vehicle.attach:{}",
            owner.0
        )));
        apply_workbench_intents(&mut runtime, &mut scene, None, intents);

        let node = scene.get(owner).expect("owner exists");
        assert_eq!(
            node.physics_joints.len(),
            raf_core::scene::joint::JointKind::ALL.len()
        );
        for (joint, kind) in node
            .physics_joints
            .iter()
            .zip(raf_core::scene::joint::JointKind::ALL)
        {
            assert_eq!(joint.kind, kind);
        }
        assert_eq!(node.vehicle.as_ref().map(|v| v.wheels.len()), Some(4));

        apply_workbench_intents(
            &mut runtime,
            &mut scene,
            None,
            vec![NativeWorkbenchIntent::Command(format!(
                "inspector.physics.vehicle.remove:{}",
                owner.0
            ))],
        );
        assert!(scene.get(owner).unwrap().vehicle.is_none());

        let vehicle = raf_core::scene::joint::VehicleConfig::default();
        apply_workbench_intents(
            &mut runtime,
            &mut scene,
            None,
            vec![NativeWorkbenchIntent::InspectorCommit {
                target: owner,
                field: "physics.vehicle".to_string(),
                value: serde_json::to_string(&vehicle).unwrap(),
            }],
        );
        assert!(scene.get(owner).unwrap().vehicle.is_some());

        let (outputs, _) = apply_workbench_intents(
            &mut runtime,
            &mut scene,
            None,
            vec![NativeWorkbenchIntent::InspectorCommit {
                target: owner,
                field: "physics.vehicle".to_string(),
                value: serde_json::json!({"wheels": []}).to_string(),
            }],
        );
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0].level, CommandLevel::Error);
        assert!(scene.get(owner).unwrap().vehicle.is_some());
    }

    #[test]
    fn game_inspector_attaches_removes_and_commits_terrain() {
        let mut runtime =
            NativeEditorRuntime::new(crate::editor_layout::EditorLayoutRequest::game([
                1280.0, 720.0,
            ]));
        let mut scene = SceneGraph::new();
        let owner = scene.add_root_with_primitive("Ground", Primitive::Cube);

        apply_workbench_intents(
            &mut runtime,
            &mut scene,
            None,
            vec![NativeWorkbenchIntent::Command(format!(
                "inspector.terrain.attach:{}",
                owner.0
            ))],
        );
        assert!(scene
            .get(owner)
            .and_then(|node| node.terrain.as_ref())
            .is_some());

        let payload = serde_json::json!({
            "asset": "assets/terrain/hills.rterrain",
            "seed": 11,
            "lod_bias": 0.5,
            "view_distance_m": 768.0,
            "collision": true,
            "height_exaggeration": 1.25
        });
        apply_workbench_intents(
            &mut runtime,
            &mut scene,
            None,
            vec![NativeWorkbenchIntent::InspectorCommit {
                target: owner,
                field: "terrain".to_string(),
                value: payload.to_string(),
            }],
        );
        let terrain = scene
            .get(owner)
            .and_then(|node| node.terrain.clone())
            .expect("terrain committed");
        assert_eq!(terrain.asset.as_str(), "terrain/hills.rterrain");
        assert_eq!(terrain.seed, 11);
        assert_eq!(terrain.view_distance_m, 768.0);
        assert_eq!(terrain.height_exaggeration, 1.25);

        let (outputs, _) = apply_workbench_intents(
            &mut runtime,
            &mut scene,
            None,
            vec![NativeWorkbenchIntent::InspectorCommit {
                target: owner,
                field: "terrain".to_string(),
                value: serde_json::json!({
                    "asset": "terrain/hills.rterrain",
                    "lod_bias": 12.0
                })
                .to_string(),
            }],
        );
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0].level, CommandLevel::Error);
        assert_eq!(
            scene
                .get(owner)
                .and_then(|node| node.terrain.as_ref())
                .map(|terrain| terrain.lod_bias),
            Some(0.5),
            "a rejected commit must not mutate the attached component"
        );

        apply_workbench_intents(
            &mut runtime,
            &mut scene,
            None,
            vec![NativeWorkbenchIntent::Command(format!(
                "inspector.terrain.remove:{}",
                owner.0
            ))],
        );
        assert!(scene.get(owner).unwrap().terrain.is_none());
    }

    #[test]
    fn game_inspector_attaches_removes_and_commits_material() {
        let mut runtime =
            NativeEditorRuntime::new(crate::editor_layout::EditorLayoutRequest::game([
                1280.0, 720.0,
            ]));
        let mut scene = SceneGraph::new();
        let owner = scene.add_root_with_primitive("Coated", Primitive::Cube);

        apply_workbench_intents(
            &mut runtime,
            &mut scene,
            None,
            vec![NativeWorkbenchIntent::Command(format!(
                "inspector.material.attach:{}",
                owner.0
            ))],
        );
        let attached = scene
            .get(owner)
            .and_then(|node| node.material.clone())
            .expect("default material attached");
        assert!(attached.path.is_none());

        let payload = serde_json::json!({
            "path": "assets/materials/steel.rafmat",
            "asset": {
                "metallic": 0.8,
                "roughness": 0.2,
                "alpha_mode": "blend",
                "base_color_texture": "assets/textures/steel.png"
            }
        });
        apply_workbench_intents(
            &mut runtime,
            &mut scene,
            None,
            vec![NativeWorkbenchIntent::InspectorCommit {
                target: owner,
                field: "material".to_string(),
                value: payload.to_string(),
            }],
        );
        let material = scene
            .get(owner)
            .and_then(|node| node.material.clone())
            .expect("material committed");
        assert_eq!(material.path.as_deref(), Some("materials/steel.rafmat"));
        assert_eq!(
            material.asset.base_color_texture.as_deref(),
            Some("textures/steel.png")
        );
        assert_eq!(
            material.asset.alpha_mode,
            raf_core::scene::MaterialAlphaMode::Blend
        );

        let (outputs, _) = apply_workbench_intents(
            &mut runtime,
            &mut scene,
            None,
            vec![NativeWorkbenchIntent::InspectorCommit {
                target: owner,
                field: "material".to_string(),
                value: serde_json::json!({"metallic": 2.0}).to_string(),
            }],
        );
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0].level, CommandLevel::Error);
        assert!(scene.get(owner).unwrap().material.is_some());

        apply_workbench_intents(
            &mut runtime,
            &mut scene,
            None,
            vec![NativeWorkbenchIntent::Command(format!(
                "inspector.material.remove:{}",
                owner.0
            ))],
        );
        assert!(scene.get(owner).unwrap().material.is_none());
    }
}
