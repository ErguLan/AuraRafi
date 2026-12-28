use super::*;

/// Finds scene entities that still point at a project-relative asset.
pub(crate) fn asset_scene_references(scene: &SceneGraph, relative: &str) -> Vec<String> {
    let target = crate::commands::game::normalize_asset_reference(relative)
        .unwrap_or_else(|_| relative.replace('\\', "/"))
        .to_ascii_lowercase();
    let matches = |value: &str| {
        let value = crate::commands::game::normalize_asset_reference(value)
            .unwrap_or_else(|_| value.replace('\\', "/"))
            .to_ascii_lowercase();
        value == target || value.ends_with(&format!("/{target}"))
    };
    let mut references = Vec::new();
    for (_, node) in scene.iter() {
        let used = node
            .source_asset
            .as_deref()
            .is_some_and(|value| matches(value))
            || node
                .base_color_texture
                .as_deref()
                .is_some_and(|value| matches(value))
            || node
                .mesh_asset
                .as_ref()
                .is_some_and(|mesh| matches(&mesh.path))
            || node
                .animation_asset
                .as_deref()
                .is_some_and(|value| matches(value))
            || node
                .particle_system
                .as_ref()
                .is_some_and(|system| matches(&system.asset))
            || matches(&node.audio_source.clip)
            || node.scripts.iter().any(|script| matches(script));
        if used {
            references.push(node.name.clone());
        }
    }
    references.sort();
    references.dedup();
    references.truncate(64);
    references
}
