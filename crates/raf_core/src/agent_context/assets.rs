//! Imported asset catalog projections and transparent intent ranking.

use super::scene::scene_item_reference;
use super::support::{page, paged_data, string_arg};
use super::AgentObservationResult;
use crate::scene::SceneGraph;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::collections::BTreeSet;

#[cfg(test)]
mod recommendation_tests;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AssetRecommendationMetadata {
    pub dimensions: Option<[f32; 3]>,
    pub triangles: Option<usize>,
    pub semantic_role: Option<String>,
    pub style: Option<String>,
    pub tags: Vec<String>,
    pub materials: Vec<String>,
    pub up_axis: Option<[f32; 3]>,
    pub forward_axis: Option<[f32; 3]>,
    pub support_points: Vec<[f32; 3]>,
    pub previews: Vec<AssetPreviewReference>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AssetPreviewReference {
    pub file: String,
    pub view: String,
}

mod placement;

pub fn asset_inspect(
    scene: &SceneGraph,
    assets: &[String],
    args: &Value,
    catalog_pending: bool,
    catalog_error: Option<&str>,
) -> AgentObservationResult {
    let target = string_arg(args, "target")
        .or_else(|| string_arg(args, "path"))
        .or_else(|| string_arg(args, "asset"));
    let Some(target) = target.map(str::trim).filter(|target| !target.is_empty()) else {
        let mut result = AgentObservationResult::new(
            "Asset inspect",
            "No asset target was provided.",
            json!({"found": false}),
        );
        result
            .warnings
            .push("Provide target as an asset path.".to_string());
        return result;
    };
    let target = normalize_asset_path(target);
    let Some(path) = assets.iter().find(|path| {
        let path = normalize_asset_path(path);
        path == target || path.ends_with(&target) || target.ends_with(&path)
    }) else {
        return AgentObservationResult::new(
            "Asset inspect",
            format!("Asset '{target}' was not found in the project catalog."),
            json!({"found": false, "target": target}),
        );
    };
    let used = used_assets(scene);
    let normalized = normalize_asset_path(path);
    let is_used = used.contains(&normalized)
        || used
            .iter()
            .any(|source| normalized.ends_with(source) || source.ends_with(&normalized));
    let mut result = AgentObservationResult::new(
        "Asset inspect",
        format!("Inspected asset '{}'.", path),
        json!({
            "found": true,
            "path": path,
            "name": path.rsplit(['/', '\\']).next().unwrap_or(path),
            "kind": asset_kind(path),
            "used": is_used,
            "references": scene_asset_references(scene, path),
            "catalog_pending": catalog_pending,
        }),
    );
    if let Some(error) = catalog_error {
        result
            .warnings
            .push(format!("Asset catalog warning: {error}"));
    } else if catalog_pending {
        result
            .warnings
            .push("The asset catalog is still indexing; results may be incomplete.".to_string());
    }
    result
}

pub fn assets_catalog(
    scene: &SceneGraph,
    assets: &[String],
    args: &Value,
    catalog_pending: bool,
    catalog_error: Option<&str>,
) -> AgentObservationResult {
    let query = string_arg(args, "query")
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let usage = string_arg(args, "usage")
        .unwrap_or("all")
        .trim()
        .to_ascii_lowercase();
    let kind = string_arg(args, "kind")
        .map(str::trim)
        .filter(|kind| !kind.is_empty())
        .map(str::to_ascii_lowercase);
    let used = used_assets(scene);
    let mut entries = assets
        .iter()
        .filter(|path| {
            let normalized = normalize_asset_path(path);
            let is_used = used.contains(&normalized)
                || used
                    .iter()
                    .any(|source| normalized.ends_with(source) || source.ends_with(&normalized));
            let usage_matches = match usage.as_str() {
                "used" => is_used,
                "unused" => !is_used,
                _ => true,
            };
            let kind_matches = kind
                .as_deref()
                .map(|requested| asset_kind_matches(path, requested))
                .unwrap_or(true);
            usage_matches && kind_matches && (query.is_empty() || normalized.contains(&query))
        })
        .map(|path| {
            let normalized = normalize_asset_path(path);
            let is_used = used.contains(&normalized)
                || used
                    .iter()
                    .any(|source| normalized.ends_with(source) || source.ends_with(&normalized));
            json!({
            "path": path,
            "name": path.rsplit(['/', '\\']).next().unwrap_or(path),
            "kind": asset_kind(path),
                "used": is_used,
                "references": scene_asset_references(scene, path),
            })
        })
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| left["path"].to_string().cmp(&right["path"].to_string()));
    let total = entries.len();
    let (offset, limit) = page(args);
    let items = entries
        .into_iter()
        .skip(offset)
        .take(limit)
        .collect::<Vec<_>>();
    let mut result = AgentObservationResult::new(
        "Assets catalog",
        format!("{} asset(s) matched; {} returned.", total, items.len()),
        paged_data(
            items,
            total,
            offset,
            limit,
            json!({"query": query, "usage": usage, "kind": kind, "catalog_pending": catalog_pending}),
        ),
    );
    if let Some(error) = catalog_error {
        result
            .warnings
            .push(format!("Asset catalog warning: {error}"));
    } else if catalog_pending {
        result
            .warnings
            .push("The asset catalog is still indexing; results may be incomplete.".to_string());
    }
    result
}

/// Rank imported assets for an authoring intent without invoking a model or
/// crawling workspace internals. This remains a transparent filename/type
/// heuristic and reports its reasons so the Agent can decide whether to use a
/// real asset or fall back to procedural primitives.
pub fn assets_recommend(
    scene: &SceneGraph,
    assets: &[String],
    args: &Value,
    catalog_pending: bool,
    catalog_error: Option<&str>,
) -> AgentObservationResult {
    assets_recommend_with_metadata(
        scene,
        assets,
        args,
        catalog_pending,
        catalog_error,
        &BTreeMap::new(),
    )
}

pub fn assets_recommend_with_metadata(
    scene: &SceneGraph,
    assets: &[String],
    args: &Value,
    catalog_pending: bool,
    catalog_error: Option<&str>,
    metadata: &BTreeMap<String, AssetRecommendationMetadata>,
) -> AgentObservationResult {
    let intent = string_arg(args, "intent").unwrap_or("").trim();
    let preferred_kind = string_arg(args, "kind")
        .map(str::trim)
        .filter(|kind| !kind.is_empty())
        .map(str::to_ascii_lowercase);
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .filter(|limit| *limit > 0)
        .map(|limit| limit.min(usize::MAX as u64) as usize)
        .unwrap_or(8);
    let mut tokens = semantic_tokens(intent);
    for (source, related) in [
        ("shelf", &["rack", "cabinet", "display", "estante"][..]),
        ("estante", &["shelf", "rack", "gondola"][..]),
        ("store", &["shop", "market", "retail", "tienda"][..]),
        ("tienda", &["store", "shop", "market", "retail"][..]),
        ("wall", &["pared", "panel"][..]),
        ("pared", &["wall", "panel"][..]),
    ] {
        if tokens.iter().any(|token| token == source) {
            tokens.extend(related.iter().map(|value| (*value).to_string()));
        }
    }
    tokens.sort();
    tokens.dedup();
    let used = used_assets(scene);
    let mut ranked = assets
        .iter()
        .filter_map(|path| {
            let normalized = normalize_asset_path(path);
            let kind = asset_kind(path);
            let is_used = used.contains(&normalized)
                || used
                    .iter()
                    .any(|source| normalized.ends_with(source) || source.ends_with(&normalized));
            let mut score = 0i32;
            let mut reasons = Vec::new();
            let info = metadata.get(path);
            let placement = info.and_then(|info|placement::suggest(info,args));
            let semantic = info
                .map(|m| {
                    format!(
                        "{} {} {} {}",
                        m.semantic_role.as_deref().unwrap_or(""),
                        m.style.as_deref().unwrap_or(""),
                        m.tags.join(" "),
                        m.materials.join(" ")
                    )
                    .to_lowercase()
                })
                .unwrap_or_default();
            for token in &tokens {
                if normalized.contains(token) {
                    score += 10;
                    reasons.push(format!("name/path matches '{token}'"));
                }
                if semantic.contains(token) {
                    score += 15;
                    reasons.push(format!("authored metadata matches '{token}'"));
                }
            }
            if let (Some(info), Some(requested)) = (
                info,
                args.get("dimensions")
                    .and_then(|v| serde_json::from_value::<[f32; 3]>(v.clone()).ok()),
            ) {
                if let Some(size) = placement.as_ref().and_then(|p|serde_json::from_value::<[f32;3]>(p["oriented_dimensions"].clone()).ok()).or(info.dimensions) {
                    if size
                        .iter()
                        .chain(requested.iter())
                        .all(|v| v.is_finite() && *v > 0.0)
                    {
                        let mismatch = size
                            .iter()
                            .zip(requested)
                            .map(|(a, b)| (a / b).ln().abs())
                            .sum::<f32>()
                            / 3.0;
                        let fit = (20.0 * (1.0 - mismatch.min(2.0))).round() as i32;
                        score += fit;
                        reasons.push(format!(
                            "dimension fit contributes {fit}; source dimensions {size:?}"
                        ));
                    }
                }
            }
            if let Some(style) = args.get("style").and_then(Value::as_str) {
                if info
                    .and_then(|m| m.style.as_deref())
                    .is_some_and(|s| s.eq_ignore_ascii_case(style))
                {
                    score += 20;
                    reasons.push("authored style matches".into());
                }
            }
            if placement.is_some(){score+=8;reasons.push("authored orientation supports a placement rotation".into());}
            if info.is_some_and(|m|!m.support_points.is_empty()) {score+=5;reasons.push("explicit local support points are available".into());}
            if info.is_some_and(|m|!m.previews.is_empty()) {score+=3;reasons.push("inspectable previews are available; visual suitability is not inferred from filenames".into());}
            if let (Some(count), Some(max)) = (
                info.and_then(|m| m.triangles),
                args.get("max_triangles").and_then(Value::as_u64),
            ) {
                if count as u64 > max {
                    score -= 30;
                    reasons.push("exceeds requested triangle budget".into());
                }
            }
            if preferred_kind
                .as_deref()
                .is_some_and(|preferred| preferred == kind)
            {
                score += 8;
                reasons.push(format!("preferred kind '{kind}'"));
            }
            if !is_used {
                score += 1;
                reasons.push("currently unused".to_string());
            }
            (score > 0 || tokens.is_empty()).then(|| {
                json!({
                    "path": path,
                    "name": path.rsplit(['/', '\\']).next().unwrap_or(path),
                    "kind": kind,
                    "used": is_used,
                    "score": score,
                    "reasons": reasons,
                    "references": scene_asset_references(scene, path)
                    ,"metadata":info,"metadata_available":info.is_some(),"suggested_placement":placement
                })
            })
        })
        .collect::<Vec<_>>();
    ranked.sort_by(|left, right| {
        right["score"]
            .as_i64()
            .cmp(&left["score"].as_i64())
            .then_with(|| left["path"].as_str().cmp(&right["path"].as_str()))
    });
    ranked.truncate(limit);
    let visual_evidence: Vec<Value> = if args
        .get("with_previews")
        .and_then(Value::as_bool)
        .unwrap_or(true)
    {
        ranked
            .iter()
            .filter_map(|item| item["metadata"]["previews"].as_array())
            .flatten()
            .filter(|p| p["file"].as_str().is_some_and(|s| s.ends_with(".png")))
            .take(4)
            .map(|p| json!({"file":p["file"],"label":p["view"]}))
            .collect()
    } else {
        Vec::new()
    };
    let mut result = AgentObservationResult::new(
        "Asset recommendations",
        format!(
            "Recommended {} imported asset(s) for '{}'.",
            ranked.len(),
            intent
        ),
        json!({
            "intent": intent,
            "kind": preferred_kind,
            "items": ranked,
            "catalog_pending": catalog_pending,
            "visual_evidence":visual_evidence,
            "visual_comparison_required":true,
            "strategy": "transparent name/type ranking enriched with available authored dimensions, roles, style, materials and triangle budgets; missing metadata is not inferred"
        }),
    );
    if let Some(error) = catalog_error {
        result
            .warnings
            .push(format!("Asset catalog warning: {error}"));
    } else if catalog_pending {
        result.warnings.push(
            "The asset catalog is still indexing; recommendations may be incomplete.".to_string(),
        );
    }
    result
}

fn semantic_tokens(value: &str) -> Vec<String> {
    value
        .split(|character: char| !character.is_alphanumeric())
        .map(str::trim)
        .filter(|token| token.chars().count() >= 3)
        .map(str::to_ascii_lowercase)
        .collect()
}

pub(super) fn asset_kind(path: &str) -> &'static str {
    if is_script_path(path) {
        return "script";
    }
    match path
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") | Some("jpg") | Some("jpeg") | Some("webp") | Some("gif") => "image",
        Some("glb") | Some("gltf") | Some("obj") | Some("fbx") => "model",
        Some("wav") | Some("mp3") | Some("ogg") => "audio",
        Some("ron") | Some("json") | Some("toml") => "data",
        _ => "file",
    }
}

fn asset_kind_matches(path: &str, requested: &str) -> bool {
    let requested = match requested {
        "texture" => "image",
        "other" => "file",
        value => value,
    };
    asset_kind(path) == requested
}

pub(super) fn is_script_path(path: &str) -> bool {
    matches!(
        path.rsplit_once('.')
            .map(|(_, extension)| extension.to_ascii_lowercase())
            .as_deref(),
        Some("rhai") | Some("rs") | Some("lua") | Some("js") | Some("ts") | Some("cpp")
    )
}

pub(super) fn normalize_asset_path(path: &str) -> String {
    path.trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_ascii_lowercase()
}

fn used_assets(scene: &SceneGraph) -> BTreeSet<String> {
    scene
        .iter()
        .flat_map(|(_, node)| {
            node.source_asset
                .iter()
                .chain(node.base_color_texture.iter())
                .chain(node.animation_asset.iter())
                .chain(node.mesh_asset.as_ref().map(|mesh| &mesh.path))
                .chain(std::iter::once(&node.audio_source.clip).filter(|clip| !clip.is_empty()))
                .chain(node.scripts.iter())
        })
        .map(|asset| normalize_asset_path(asset))
        .collect()
}

fn scene_asset_references(scene: &SceneGraph, asset: &str) -> Vec<Value> {
    let asset = normalize_asset_path(asset);
    scene
        .iter()
        .filter(|(_, node)| {
            node.source_asset
                .iter()
                .chain(node.base_color_texture.iter())
                .chain(node.animation_asset.iter())
                .chain(node.mesh_asset.as_ref().map(|mesh| &mesh.path))
                .chain(std::iter::once(&node.audio_source.clip).filter(|clip| !clip.is_empty()))
                .chain(node.scripts.iter())
                .any(|source| {
                    let source = normalize_asset_path(source);
                    source == asset || source.ends_with(&asset) || asset.ends_with(&source)
                })
        })
        .filter_map(|(id, _)| scene_item_reference(scene, id))
        .collect()
}
