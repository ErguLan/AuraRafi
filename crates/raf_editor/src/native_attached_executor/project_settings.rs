//! Project settings of the attached boundary.
//!
//! Only the whitelisted settings may change, and every value is validated
//! before the project file is written.

use super::*;

const PROJECT_SETTING_KEYS: &[&str] = &[
    "fixed_hz",
    "enable_physics",
    "enable_audio",
    "active_camera",
    "proximity",
    "startup_session",
    "world_streaming_enabled",
    "particle_runtime",
    "render_profile",
];

/// Applies only the project-settings whitelist and persists `project.ron`.
///
/// `render_profile` is the one composite entry: it maps to the existing
/// viewport resolution, geometry detail and texture quality policies instead of
pub(crate) fn apply_project_settings_patch(
    project: &mut Project,
    scene: &SceneGraph,
    patch: &Value,
) -> Result<Value, String> {
    let object = patch
        .as_object()
        .ok_or_else(|| "settings must be a JSON object.".to_string())?;
    if let Some(unknown) = object
        .keys()
        .find(|key| !PROJECT_SETTING_KEYS.contains(&key.as_str()))
    {
        return Err(format!(
            "Unsupported project setting '{unknown}'. Allowed: {}.",
            PROJECT_SETTING_KEYS.join(", ")
        ));
    }
    if object.is_empty() {
        return Err(format!(
            "At least one project setting is required. Allowed: {}.",
            PROJECT_SETTING_KEYS.join(", ")
        ));
    }
    let before = serde_json::to_value(&project.settings).unwrap_or(Value::Null);
    let mut changed_keys = Vec::new();

    if let Some(value) = object.get("fixed_hz") {
        let fixed_hz = value
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| "fixed_hz must be an integer from 15 to 120.".to_string())?;
        if !(15..=120).contains(&fixed_hz) {
            return Err(format!(
                "fixed_hz must be between 15 and 120, received {fixed_hz}."
            ));
        }
        if project.settings.runtime.fixed_hz != fixed_hz {
            project.settings.runtime.fixed_hz = fixed_hz;
            changed_keys.push("fixed_hz");
        }
    }
    for (key, changed_key) in [
        ("enable_physics", "enable_physics"),
        ("enable_audio", "enable_audio"),
        ("world_streaming_enabled", "world_streaming_enabled"),
    ] {
        let Some(value) = object.get(key) else {
            continue;
        };
        let value = value
            .as_bool()
            .ok_or_else(|| format!("{key} must be a boolean."))?;
        let changed = match key {
            "enable_physics" => std::mem::replace(&mut project.settings.enable_physics, value),
            "enable_audio" => std::mem::replace(&mut project.settings.enable_audio, value),
            _ => std::mem::replace(&mut project.settings.world_streaming_enabled, value),
        };
        if changed != value {
            changed_keys.push(changed_key);
        }
    }
    if let Some(value) = object.get("world_stream_region_size") {
        let value = value
            .as_f64()
            .ok_or_else(|| "world_stream_region_size must be a number.".to_string())?
            as f32;
        if !(8.0..=4096.0).contains(&value) {
            return Err(format!(
                "world_stream_region_size must be between 8 and 4096, received {value}."
            ));
        }
        let changed = std::mem::replace(&mut project.settings.world_stream_region_size, value);
        if (changed - value).abs() > f32::EPSILON {
            changed_keys.push("world_stream_region_size");
        }
    }
    if let Some(value) = object.get("world_stream_lod_bias") {
        let value = value
            .as_i64()
            .or_else(|| value.as_f64().map(|value| value.round() as i64))
            .ok_or_else(|| "world_stream_lod_bias must be an integer.".to_string())?;
        if !(-4..=4).contains(&value) {
            return Err(format!(
                "world_stream_lod_bias must be between -4 and 4, received {value}."
            ));
        }
        let value = value as i8;
        let changed = std::mem::replace(&mut project.settings.world_stream_lod_bias, value);
        if changed != value {
            changed_keys.push("world_stream_lod_bias");
        }
    }
    if let Some(value) = object.get("active_camera") {
        let target = match value {
            Value::Null => None,
            Value::String(value)
                if value.trim().is_empty()
                    || matches!(
                        value.trim().to_ascii_lowercase().as_str(),
                        "none" | "null" | "clear"
                    ) =>
            {
                None
            }
            Value::String(value) => Some(value.trim()),
            _ => {
                return Err(
                    "active_camera must be a camera target string, an empty string, or null."
                        .to_string(),
                )
            }
        };
        let camera = match target {
            Some(target) => {
                let id =
                    raf_core::agent_context::resolve_target(scene, target).ok_or_else(|| {
                        format!("active_camera target '{target}' was not found in the live scene.")
                    })?;
                let node = scene
                    .get(id)
                    .ok_or_else(|| "active_camera target is no longer valid.".to_string())?;
                if node.game_camera.is_none() {
                    return Err(format!(
                        "Entity '{}' has no Game camera component. Add one with game.camera action=add.",
                        node.name
                    ));
                }
                Some(node.uuid)
            }
            None => None,
        };
        if project.settings.runtime.active_camera != camera {
            project.settings.runtime.active_camera = camera;
            changed_keys.push("active_camera");
        }
    }
    if let Some(value) = object.get("proximity") {
        let enabled = value
            .as_bool()
            .ok_or_else(|| "proximity must be a boolean.".to_string())?;
        if project.settings.runtime.proximity != enabled {
            project.settings.runtime.proximity = enabled;
            changed_keys.push("proximity");
        }
    }
    if let Some(value) = object.get("startup_session") {
        let target = match value {
            Value::Null => None,
            Value::String(value) if value.trim().is_empty() => None,
            Value::String(value) => Some(value.trim().to_string()),
            _ => {
                return Err(
                    "startup_session must be a session id, a session name, or null.".to_string(),
                )
            }
        };
        let session = match target {
            Some(target) => {
                let registry =
                    ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
                Some(
                    registry
                        .sessions
                        .iter()
                        .find(|session| {
                            session.id.0.to_string() == target || session.name == target
                        })
                        .map(|session| session.id.0)
                        .ok_or_else(|| {
                            format!(
                                "startup_session '{target}' was not found in the session registry."
                            )
                        })?,
                )
            }
            None => None,
        };
        if project.settings.runtime.startup_session != session {
            project.settings.runtime.startup_session = session;
            changed_keys.push("startup_session");
        }
    }
    if let Some(value) = object.get("particle_runtime") {
        if let Some(enabled) = value.as_bool() {
            if project.settings.particle_runtime.enabled != enabled {
                project.settings.particle_runtime.enabled = enabled;
                changed_keys.push("particle_runtime.enabled");
            }
        } else {
            let object = value.as_object().ok_or_else(|| {
                "particle_runtime must be a boolean or an object with enabled, quality, max_particles, time_scale and wind.".to_string()
            })?;
            let mut settings = project.settings.particle_runtime.clone();
            if let Some(value) = object.get("enabled") {
                settings.enabled = value
                    .as_bool()
                    .ok_or_else(|| "particle_runtime.enabled must be a boolean.".to_string())?;
            }
            if let Some(value) = object.get("quality") {
                let raw = value
                    .as_str()
                    .ok_or_else(|| "particle_runtime.quality must be a string.".to_string())?
                    .trim()
                    .to_ascii_lowercase();
                settings.quality =
                    match raw.as_str() {
                        "potato" => ParticleQuality::Potato,
                        "low" => ParticleQuality::Low,
                        "medium" | "adaptive" => ParticleQuality::Medium,
                        "high" => ParticleQuality::High,
                        "epic" | "detailed" => ParticleQuality::Epic,
                        _ => return Err(
                            "particle_runtime.quality must be potato, low, medium, high or epic."
                                .to_string(),
                        ),
                    };
            }
            if let Some(value) = object.get("max_particles") {
                let max_particles = value
                    .as_u64()
                    .and_then(|value| u32::try_from(value).ok())
                    .ok_or_else(|| {
                        "particle_runtime.max_particles must be an integer from 0 to 250000."
                            .to_string()
                    })?;
                if max_particles > 250_000 {
                    return Err(
                        "particle_runtime.max_particles must be between 0 and 250000.".to_string(),
                    );
                }
                settings.max_particles = max_particles;
            }
            if let Some(value) = object.get("time_scale") {
                let time_scale = value.as_f64().ok_or_else(|| {
                    "particle_runtime.time_scale must be a finite number.".to_string()
                })? as f32;
                if !time_scale.is_finite() || !(0.0..=4.0).contains(&time_scale) {
                    return Err("particle_runtime.time_scale must be between 0 and 4.".to_string());
                }
                settings.time_scale = time_scale;
            }
            if let Some(value) = object.get("wind") {
                let wind = value.as_array().ok_or_else(|| {
                    "particle_runtime.wind must be a three-number array.".to_string()
                })?;
                if wind.len() != 3 {
                    return Err("particle_runtime.wind must contain 3 numbers.".to_string());
                }
                for (index, value) in wind.iter().enumerate() {
                    let component = value.as_f64().ok_or_else(|| {
                        "particle_runtime.wind must contain finite numbers.".to_string()
                    })? as f32;
                    if !component.is_finite() || !(-20.0..=20.0).contains(&component) {
                        return Err(format!(
                            "particle_runtime.wind[{index}] must be between -20 and 20."
                        ));
                    }
                    settings.wind[index] = component;
                }
            }
            if settings != project.settings.particle_runtime {
                project.settings.particle_runtime = settings;
                changed_keys.push("particle_runtime");
            }
        }
    }
    if let Some(value) = object.get("render_profile") {
        let profile = value
            .as_str()
            .ok_or_else(|| "render_profile must be a string.".to_string())?
            .trim()
            .to_ascii_lowercase();
        let (resolution, detail, texture) = match profile.as_str() {
            "efficient" | "performance" | "low" => (
                raf_core::project::ViewportResolutionMode::Efficient,
                raf_core::project::GeometryDetailMode::Efficient,
                raf_core::project::TextureQualityMode::Efficient,
            ),
            "adaptive" | "balanced" | "medium" => (
                raf_core::project::ViewportResolutionMode::Adaptive,
                raf_core::project::GeometryDetailMode::Adaptive,
                raf_core::project::TextureQualityMode::Adaptive,
            ),
            "detailed" | "quality" | "high" => (
                raf_core::project::ViewportResolutionMode::FullResolution,
                raf_core::project::GeometryDetailMode::Detailed,
                raf_core::project::TextureQualityMode::Detailed,
            ),
            _ => return Err("render_profile must be efficient, adaptive or detailed.".to_string()),
        };
        let changed = project.settings.viewport_resolution != resolution
            || project.settings.geometry_detail != detail
            || project.settings.texture_quality != texture;
        project.settings.viewport_resolution = resolution;
        project.settings.geometry_detail = detail;
        project.settings.texture_quality = texture;
        if changed {
            changed_keys.push("render_profile");
        }
    }

    if changed_keys
        .iter()
        .any(|key| key.starts_with("particle_runtime"))
    {
        changed_keys.retain(|key| !key.starts_with("particle_runtime"));
        changed_keys.push("particle_runtime");
    }

    if !changed_keys.is_empty() {
        crate::native_project_controller::save_project_settings(project)
            .map_err(|error| format!("Could not save project.ron: {error}"))?;
    }
    let after = serde_json::to_value(&project.settings).unwrap_or(Value::Null);
    Ok(serde_json::json!({
        "ok": true,
        "changed": !changed_keys.is_empty(),
        "changed_keys": changed_keys,
        "before": before,
        "settings": after,
        "render_profile": render_profile_name(&project.settings),
    }))
}

fn render_profile_name(settings: &raf_core::project::ProjectSettings) -> &'static str {
    use raf_core::project::{GeometryDetailMode, TextureQualityMode, ViewportResolutionMode};
    match (
        settings.viewport_resolution,
        settings.geometry_detail,
        settings.texture_quality,
    ) {
        (
            ViewportResolutionMode::Efficient,
            GeometryDetailMode::Efficient,
            TextureQualityMode::Efficient,
        ) => "efficient",
        (
            ViewportResolutionMode::FullResolution,
            GeometryDetailMode::Detailed,
            TextureQualityMode::Detailed,
        ) => "detailed",
        _ => "adaptive",
    }
}

pub(super) fn project_settings_patch_is_object(patch: &Value) -> Result<(), String> {
    if patch.is_object() {
        Ok(())
    } else {
        Err("settings must be a JSON object with whitelisted keys.".to_string())
    }
}
