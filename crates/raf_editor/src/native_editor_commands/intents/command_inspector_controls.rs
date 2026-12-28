use super::*;

pub(super) fn handle_command(
    command: &String,
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    console_outputs: &mut Vec<CommandOutput>,
) -> bool {
    if let Some(raw) = command.strip_prefix("inspector.toggle:") {
        let mut parts = raw.splitn(3, ':');
        let key = parts.next().unwrap_or_default();
        let value = parts
            .next()
            .is_some_and(|value| matches!(value, "true" | "1" | "yes" | "on"));
        let Some(raw_id) = parts.next() else {
            return true;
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
                                "inspector.particle.looping" => component.looping = value,
                                "inspector.particle.visible" => component.visible = value,
                                _ => {}
                            }
                        }
                    }
                });
                return true;
            }
            if key.starts_with("inspector.billboard.") {
                crate::native_billboard_ui::handle_toggle(
                    runtime,
                    scene,
                    project,
                    key,
                    value,
                    id,
                    console_outputs,
                );
                return true;
            }
            if key == "inspector.physics.body_owner" {
                let parent = scene.get(id).and_then(|node| node.parent);
                let parent_uuid = parent
                    .filter(|parent| scene.is_valid_node(*parent))
                    .and_then(|parent| scene.get(parent))
                    .filter(|parent| {
                        parent.rigid_body.enabled && parent.collider.body_owner.is_none()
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
                let child_has_body = scene.get(id).is_some_and(|node| node.rigid_body.enabled);
                if value && (parent_uuid.is_none() || child_has_body) {
                    console_outputs.push(CommandOutput::error(
                        raf_core::i18n::t("app.physics", runtime.ui_language),
                        raf_core::i18n::t("runtime.invalid_compound_owner", runtime.ui_language),
                    ));
                    return true;
                }
                runtime.mutate_scene(scene, |scene| {
                    if let Some(node) = scene.get_mut(id) {
                        node.collider.body_owner = if value { parent_uuid } else { None };
                    }
                });
                return true;
            }
            if key == "inspector.physics.enabled"
                && value
                && scene
                    .get(id)
                    .is_some_and(|node| node.collider.body_owner.is_some())
            {
                console_outputs.push(CommandOutput::error(
                    raf_core::i18n::t("app.physics", runtime.ui_language),
                    raf_core::i18n::t("runtime.invalid_compound_owner", runtime.ui_language),
                ));
                return true;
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
                        raf_core::i18n::t("runtime.compound_owner_in_use", runtime.ui_language),
                    ));
                    return true;
                }
            }
            if matches!(
                key,
                "inspector.shadows.casts" | "inspector.shadows.receives"
            ) {
                let Some(node) = scene.get(id) else {
                    return true;
                };
                let property = if key.ends_with("casts") {
                    "casts_shadows"
                } else {
                    "receives_shadows"
                };
                let command = format!("/game.update target={} {property}={value}", node.uuid);
                let before = scene.clone();
                let output = apply_console_command(runtime, scene, project, &command);
                if output.changed {
                    runtime.record_scene_change(before, scene);
                }
                console_outputs.push(output);
                return true;
            }
            if key.starts_with("inspector.camera.") {
                let Some(node) = scene.get(id) else {
                    return true;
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
                return true;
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
                    "inspector.surface.double_sided" => node.surface.double_sided = value,
                    "inspector.light.enabled" => {
                        if value {
                            node.light.get_or_insert_with(Default::default);
                        } else {
                            node.light = None;
                        }
                    }
                    "inspector.physics.enabled" => node.rigid_body.enabled = value,
                    "inspector.physics.gravity" => node.rigid_body.use_gravity = value,
                    "inspector.physics.character" => node.rigid_body.is_character = value,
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
        return true;
    }
    if let Some(raw) = command.strip_prefix("inspector.color.hsv:") {
        let mut parts = raw.splitn(4, ':');
        let hue = parts.next().and_then(|value| value.parse::<f32>().ok());
        let saturation = parts.next().and_then(|value| value.parse::<f32>().ok());
        let value = parts.next().and_then(|value| value.parse::<f32>().ok());
        let Some(raw_id) = parts.next() else {
            return true;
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
        return true;
    }
    if let Some(raw) = command.strip_prefix("inspector.color.hue:") {
        let Some((raw_hue, raw_id)) = raw.split_once(':') else {
            return true;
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
        return true;
    }
    if let Some(kind) = command.strip_prefix("inspector.light.kind:") {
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
        return true;
    }
    if let Some(raw) = command.strip_prefix("inspector.appearance.opacity:") {
        let Some((raw_percentage, raw_id)) = raw.split_once(':') else {
            return true;
        };
        if let (Ok(percentage), Ok(id)) = (raw_percentage.parse::<f32>(), raw_id.parse::<usize>()) {
            if percentage.is_finite() {
                let alpha = (percentage.clamp(0.0, 100.0) / 100.0 * 255.0).round() as u8;
                let id = SceneNodeId(id);
                runtime.mutate_scene(scene, |scene| {
                    if let Some(node) = scene.get_mut(id) {
                        node.color.a = alpha;
                    }
                });
            }
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("inspector.color.range:") {
        let mut parts = raw.splitn(3, ':');
        let key = parts.next().unwrap_or_default();
        let value = parts
            .next()
            .and_then(|value| value.parse::<f32>().ok())
            .map(|value| value.round().clamp(0.0, 255.0) as u8);
        let Some(raw_id) = parts.next() else {
            return true;
        };
        let Some(channel) = key.strip_prefix("inspector.color.") else {
            return true;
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
        return true;
    }
    if let Some(raw) = command.strip_prefix("inspector.range:") {
        let mut parts = raw.splitn(3, ':');
        let key = parts.next().unwrap_or_default();
        let value = parts
            .next()
            .and_then(|value| value.parse::<f32>().ok())
            .filter(|value| value.is_finite());
        let Some(raw_id) = parts.next() else {
            return true;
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
                        component.max_particles = value.round().clamp(0.0, 250_000.0) as u32;
                    }
                } else if let Some(name) = key.strip_prefix("inspector.grid.") {
                    raf_core::scene::instance_grid::InstanceGrid::set(node, name, value);
                } else if let Some(name) = key.strip_prefix("inspector.material.factor.") {
                    if let Some(m) = node.material.as_mut().filter(|m| m.path.is_none()) {
                        let _ = m.asset.set_parameter(name, value);
                    }
                } else if let Some(field_name) = key.strip_prefix("inspector.material.highlight.") {
                    if let Some(material) = node.material.clone() {
                        let mut asset = material.asset.clone();
                        match field_name {
                            "intensity" => asset.highlight.intensity = value.clamp(0.0, 8.0),
                            "pulse_speed" => asset.highlight.pulse_speed = value.clamp(0.0, 16.0),
                            _ => return,
                        }
                        if asset.validate().is_ok() {
                            node.material = Some(raf_core::scene::MaterialRef {
                                path: material.path.clone(),
                                asset,
                            });
                        }
                    }
                } else if let Some(channel) = key.strip_prefix("inspector.particle.color_tint.") {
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
                } else if let Some(axis) = key.strip_prefix("inspector.surface.tiling.") {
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
        return true;
    }
    if let Some(raw) = command.strip_prefix("inspector.material.highlight.toggle:") {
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
                                node.material = Some(raf_core::scene::MaterialRef {
                                    path: material.path.clone(),
                                    asset,
                                });
                            }
                        }
                    }
                });
            }
        }
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("inspector.lock:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            let id = SceneNodeId(id);
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(id) {
                    node.locked = !node.locked;
                }
            });
        }
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("inspector.reset-transform:") {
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
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("inspector.reset-all:") {
        if let Ok(id) = raw_id.parse::<usize>() {
            let id = SceneNodeId(id);
            runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(id) {
                    node.position = glam::Vec3::ZERO;
                    node.rotation = glam::Vec3::ZERO;
                    node.scale = glam::Vec3::ONE;
                    node.color = raf_core::scene::NodeColor::for_primitive(node.primitive);
                }
            });
        }
        return true;
    }
    false
}
