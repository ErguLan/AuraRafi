//! Bounded metadata ingress for explicit recommendation requests, never panel drawing.
use raf_core::agent_context::AssetRecommendationMetadata;
use std::{collections::BTreeMap, io::Read, path::Path};
pub mod previews;

pub fn recommendation_metadata(
    project: &Path,
    assets: &[String],
) -> BTreeMap<String, AssetRecommendationMetadata> {
    let mut result = BTreeMap::new();
    let mut remaining = 2 * 1024 * 1024u64;
    let Ok(root) = project.canonicalize() else {
        return result;
    };
    for asset in assets
        .iter()
        .filter(|p| p.ends_with(".glb") || p.ends_with(".gltf"))
        .take(128)
    {
        if remaining == 0 {
            break;
        }
        let Ok(file) = crate::asset_paths::resolve_under_project(&root, asset) else {
            continue;
        };
        let mut info = AssetRecommendationMetadata::default();
        let mut found = false;
        for path in [
            crate::importer::ModelImportMetadata::sidecar_path(&file),
            file.with_extension("authoring.json"),
        ] {
            let Ok(path) = path.canonicalize() else {
                continue;
            };
            if !path.starts_with(root.join("assets")) {
                continue;
            }
            let Ok(handle) = std::fs::File::open(path) else {
                continue;
            };
            let limit = remaining.min(64 * 1024);
            let mut bytes = Vec::new();
            if handle.take(limit + 1).read_to_end(&mut bytes).is_err() {
                continue;
            }
            remaining = remaining.saturating_sub(bytes.len() as u64);
            if bytes.len() as u64 > limit {
                continue;
            }
            let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
                continue;
            };
            if let Ok(imported) =
                serde_json::from_value::<crate::importer::ModelImportMetadata>(value.clone())
            {
                if imported.validate().is_ok() {
                    info.dimensions = Some(imported.dimensions());
                    info.triangles = Some(imported.triangles);
                    info.materials = imported
                        .materials
                        .iter()
                        .take(32)
                        .map(|m| m.name.chars().take(128).collect())
                        .collect();
                    found = true;
                }
            }
            if let Ok(authored) = serde_json::from_value::<AssetRecommendationMetadata>(value) {
                if authored
                    .dimensions
                    .is_some_and(|d| d.iter().all(|v| v.is_finite() && *v >= 0.0))
                {
                    info.dimensions = authored.dimensions;
                    found = true;
                }
                if authored.triangles.is_some() {
                    info.triangles = authored.triangles;
                    found = true;
                }
                if authored.semantic_role.is_some() {
                    info.semantic_role = authored
                        .semantic_role
                        .map(|s| s.chars().take(128).collect());
                    found = true;
                }
                if authored.style.is_some() {
                    info.style = authored.style.map(|s| s.chars().take(128).collect());
                    found = true;
                }
                if !authored.tags.is_empty() {
                    info.tags = authored
                        .tags
                        .into_iter()
                        .take(32)
                        .map(|s| s.chars().take(128).collect())
                        .collect();
                    found = true;
                }
                if !authored.materials.is_empty() {
                    info.materials = authored
                        .materials
                        .into_iter()
                        .take(32)
                        .map(|s| s.chars().take(128).collect())
                        .collect();
                    found = true;
                }
                let axis=|a:[f32;3]| {let v=glam::Vec3::from_array(a);(v.is_finite()&&v.length_squared()>1e-10).then(||v.normalize().to_array())};
                info.up_axis=authored.up_axis.and_then(axis);
                info.forward_axis=authored.forward_axis.and_then(axis);
                info.support_points=authored.support_points.into_iter().filter(|p|p.iter().all(|v|v.is_finite()&&v.abs()<=100_000.0)).take(32).collect();
                info.previews=authored.previews.into_iter().filter(|p|previews::valid_reference(&root,&p.file)).take(4).map(|mut p|{p.view=p.view.chars().take(64).collect();p}).collect();
                found|=info.up_axis.is_some()||!info.support_points.is_empty()||!info.previews.is_empty();
            }
        }
        if let Some(preview)=previews::cached_reference(&root,asset){info.previews.push(preview);found=true;}
        if found {
            result.insert(asset.clone(), info);
        }
    }
    result
}
