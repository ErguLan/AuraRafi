use super::*;

pub(super) fn apply_inspector_commit(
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
        let invalid = || {
            CommandOutput::error(
                raf_core::i18n::t("app.inventory_section", runtime.ui_language),
                raf_core::i18n::t("app.inventory_invalid", runtime.ui_language),
            )
        };
        let raw = value.trim();
        match field {
            "inventory.item.remove" => item = None,
            "inventory.container.remove" => container = None,
            "inventory.item.attach" if item.is_none() => {
                item = Some(ItemInstance::with_definition(
                    ItemDefinition::new(node.uuid.to_string()),
                    1,
                ));
            }
            "inventory.container.attach" if container.is_none() => {
                container = Some(Container::new(vec![Slot::new("any", 999)], true));
            }
            "inventory.definition" => {
                let current = item.as_mut()?;
                let definition = if raw.to_ascii_lowercase().ends_with(".rafitem") {
                    let Some(asset) =
                        project.and_then(|p| raf_assets::item_document::load(&p.path, raw).ok())
                    else {
                        return Some(invalid());
                    };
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
                let Ok(count) = raw.parse() else {
                    return Some(invalid());
                };
                item.as_mut()?.count = count;
            }
            "inventory.price" => {
                let Ok(price) = raw.parse() else {
                    return Some(invalid());
                };
                let current = item.as_mut()?;
                current
                    .definition_data
                    .get_or_insert_with(|| ItemDefinition::new(current.definition.clone()))
                    .price = price;
            }
            _ => return None,
        }
        if item.as_ref().is_some_and(|v| v.validate().is_err()) {
            return Some(invalid());
        }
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

pub(super) fn parse_node_color(value: &str) -> Option<raf_core::scene::NodeColor> {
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

pub(super) fn parse_hex_light_color(value: &str) -> Option<[u8; 3]> {
    let hex = value.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let parse = |range: std::ops::Range<usize>| u8::from_str_radix(&hex[range], 16).ok();
    Some([parse(0..2)?, parse(2..4)?, parse(4..6)?])
}

pub(super) fn validate_project_texture_path(value: &str) -> Option<Option<String>> {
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

pub(super) fn parse_collider_type(value: &str) -> Option<raf_core::scene::ColliderType> {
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

pub(super) fn parse_body_type(value: &str) -> Option<raf_core::scene::RigidBodyType> {
    match value.trim().to_ascii_lowercase().as_str() {
        "static" => Some(raf_core::scene::RigidBodyType::Static),
        "dynamic" => Some(raf_core::scene::RigidBodyType::Dynamic),
        "kinematic" => Some(raf_core::scene::RigidBodyType::Kinematic),
        _ => None,
    }
}
