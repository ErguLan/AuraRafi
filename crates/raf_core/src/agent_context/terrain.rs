//! Terrain scene and manifest perception for the Agent, CLI and MCP.
//!
//! The observer walks the live scene for Terrain Root and region nodes and
//! reads referenced .rterrain manifests directly as JSON. It deliberately has
//! no raf_assets, editor or renderer dependency so every adapter shares the
//! same compact contract.

use super::scene::{display_name, display_path};
use super::AgentObservationResult;
use crate::scene::{SceneGraph, SceneNodeId};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::Path;

const MANIFEST_EXTENSION: &str = ".rterrain";

/// Read terrain context from the live scene and the project's terrain assets.
pub fn terrain_context(
    scene: &SceneGraph,
    project_root: Option<&Path>,
    args: &Value,
) -> AgentObservationResult {
    let path_filter = args
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(|raw| match normalize_reference(raw) {
            Some(normalized) => Some(normalized),
            None => Some(raw.to_string()),
        });
    let region_filter = args
        .get("region")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);

    let mut warnings = Vec::new();
    let mut root_nodes = Vec::new();
    let mut region_nodes = Vec::new();
    // asset path -> (scene root node uuids, scene region uuids)
    let mut asset_nodes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut root_assets_by_uuid: BTreeMap<String, String> = BTreeMap::new();
    let live_ids = scene.all_live_ids();

    for id in &live_ids {
        let Some(node) = scene.get(*id) else {
            continue;
        };
        if !node.terrain_root && node.terrain.is_none() {
            continue;
        }
        let node_name = presentation_name(*id, node);
        let node_path = display_path(scene, *id);
        let position = [node.position.x, node.position.y, node.position.z];
        let asset = node.terrain.as_ref().and_then(|terrain| {
            let raw = terrain.asset.path.trim();
            if raw.is_empty() {
                None
            } else {
                Some(raw.to_string())
            }
        });
        if let Some(raw) = asset.as_deref() {
            if let Some(normalized) = normalize_reference(raw) {
                root_assets_by_uuid.insert(node.uuid.to_string(), normalized.clone());
                asset_nodes
                    .entry(normalized)
                    .or_default()
                    .push(node.uuid.to_string());
            }
        }
        root_nodes.push(json!({
            "id": id.0,
            "uuid": node.uuid.to_string(),
            "name": node_name,
            "path": node_path,
            "position": position,
            "asset": asset,
            "terrain_root": node.terrain_root,
        }));
    }
    for id in &live_ids {
        let Some(node) = scene.get(*id) else {
            continue;
        };
        let Some(region) = &node.terrain_region else {
            continue;
        };
        let root_uuid = region.root.to_string();
        let region_uuid = region.region.to_string();
        let asset = root_assets_by_uuid.get(&root_uuid).cloned();
        if let Some(raw) = asset.as_deref() {
            let nodes = asset_nodes.entry(raw.to_string()).or_default();
            if !nodes.contains(&node.uuid.to_string()) {
                nodes.push(node.uuid.to_string());
            }
        }
        region_nodes.push(json!({
            "id": id.0,
            "uuid": node.uuid.to_string(),
            "name": presentation_name(*id, node),
            "path": display_path(scene, *id),
            "position": [node.position.x, node.position.y, node.position.z],
            "root_uuid": root_uuid,
            "region_uuid": region_uuid,
            "asset": asset,
        }));
    }

    // Include assets referenced only by region nodes through their root UUID.
    let mut referenced_assets = asset_nodes;
    if let Some(filter) = path_filter.as_deref() {
        referenced_assets.retain(|path, _| path == filter);
        if referenced_assets.is_empty() {
            warnings.push(format!(
                "No terrain asset reference matched path filter '{}'.",
                filter
            ));
        }
    }

    let scene_has_terrain = !root_nodes.is_empty() || !region_nodes.is_empty();
    if !scene_has_terrain {
        warnings.push("No terrain roots in scene.".to_string());
    }

    let mut terrains = Vec::new();
    for (path, node_uuids) in &referenced_assets {
        let mut entry = Map::new();
        entry.insert("path".to_string(), json!(path));
        entry.insert("scene_node_uuids".to_string(), json!(node_uuids));
        match project_root {
            None => {
                entry.insert("project_available".to_string(), json!(false));
                entry.insert("manifest_loaded".to_string(), json!(false));
                entry.insert("valid".to_string(), json!(false));
                entry.insert("error".to_string(), json!("project root unavailable"));
            }
            Some(root) => {
                entry.insert("project_available".to_string(), json!(true));
                let target = root.join("assets").join(path);
                match std::fs::read_to_string(&target) {
                    Err(error) => {
                        entry.insert("manifest_loaded".to_string(), json!(false));
                        entry.insert("valid".to_string(), json!(false));
                        entry.insert("error".to_string(), json!(format!("manifest unreadable: {error}")));
                        warnings.push(format!("Terrain asset '{}' could not be read: {error}", path));
                    }
                    Ok(source) => match serde_json::from_str::<Value>(&source) {
                        Err(error) => {
                            entry.insert("manifest_loaded".to_string(), json!(true));
                            entry.insert("valid".to_string(), json!(false));
                            entry.insert("error".to_string(), json!(format!("invalid JSON: {error}")));
                            warnings.push(format!("Terrain asset '{}' is not valid JSON: {error}", path));
                        }
                        Ok(manifest) if !manifest.is_object() => {
                            entry.insert("manifest_loaded".to_string(), json!(true));
                            entry.insert("valid".to_string(), json!(false));
                            entry.insert("error".to_string(), json!("manifest root must be a JSON object"));
                            warnings.push(format!("Terrain asset '{}' must be a JSON object.", path));
                        }
                        Ok(manifest) => {
                            entry.insert("manifest_loaded".to_string(), json!(true));
                            entry.insert("valid".to_string(), json!(true));
                            summarize_manifest(&manifest, region_filter.as_deref(), &mut entry);
                        }
                    },
                }
            }
        }
        terrains.push(Value::Object(entry));
    }

    let terrain_count = terrains.len();
    let data = json!({
        "found": true,
        "terrain_found": scene_has_terrain || terrain_count > 0,
        "project_available": project_root.is_some(),
        "path_filter": path_filter,
        "region_filter": region_filter,
        "terrain_count": terrain_count,
        "terrains": terrains,
        "scene_nodes": {
            "roots": root_nodes,
            "regions": region_nodes,
        },
    });
    let summary = if !scene_has_terrain && terrain_count == 0 {
        "No terrain roots in scene.".to_string()
    } else {
        format!(
            "{} terrain asset(s) across {} Terrain Root node(s) and {} region node(s).",
            terrain_count,
            root_nodes.len(),
            region_nodes.len()
        )
    };
    let mut result = AgentObservationResult::new("Terrain context", summary, data);
    result.warnings = warnings;
    result
}

fn summarize_manifest(manifest: &Value, region_filter: Option<&str>, entry: &mut Map<String, Value>) {
    let extent = manifest
        .get("extent")
        .and_then(Value::as_str)
        .unwrap_or("bounded");
    let endless = extent.eq_ignore_ascii_case("endless");
    entry.insert("extent".to_string(), json!(extent));
    entry.insert("endless".to_string(), json!(endless));
    entry.insert(
        "size_m".to_string(),
        manifest.get("size_m").cloned().unwrap_or(Value::Null),
    );
    entry.insert(
        "seed".to_string(),
        manifest.get("seed").cloned().unwrap_or(Value::Null),
    );
    entry.insert(
        "generator".to_string(),
        object_or_empty(manifest.get("generator")),
    );
    entry.insert(
        "climate".to_string(),
        object_or_empty(manifest.get("climate")),
    );
    entry.insert(
        "collision".to_string(),
        manifest
            .get("collision")
            .and_then(Value::as_bool)
            .map(Value::Bool)
            .unwrap_or(Value::Null),
    );
    entry.insert(
        "procedural_surface".to_string(),
        json!(manifest
            .get("procedural_surface")
            .and_then(Value::as_bool)
            .unwrap_or(false)),
    );
    entry.insert(
        "region_model".to_string(),
        json!(manifest
            .get("region_model")
            .and_then(Value::as_bool)
            .unwrap_or(false)),
    );

    let layers = manifest
        .get("layers")
        .and_then(Value::as_array)
        .map(|layers| summarize_layers(layers))
        .unwrap_or_default();
    entry.insert("layer_count".to_string(), json!(layers.len()));
    entry.insert("layers".to_string(), Value::Array(layers));

    let regions_value = manifest.get("regions").and_then(Value::as_array);
    let mut regions = Vec::new();
    let mut page_records = 0usize;
    if let Some(regions_value) = regions_value {
        for region in regions_value {
            if let Some(filter) = region_filter {
                let matches_uuid = region
                    .get("uuid")
                    .and_then(Value::as_str)
                    .is_some_and(|uuid| uuid.eq_ignore_ascii_case(filter));
                let matches_name = region
                    .get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|name| name.eq_ignore_ascii_case(filter));
                if !matches_uuid && !matches_name {
                    continue;
                }
            }
            let pages = region
                .get("pages")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            let region_layers = region
                .get("layers")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            page_records += pages;
            let bounds = region
                .get("bounds")
                .map(|bounds| {
                    let number = |key: &str| {
                        bounds
                            .get(key)
                            .and_then(Value::as_f64)
                            .map(Value::from)
                            .unwrap_or(Value::Null)
                    };
                    json!([number("min_x"), number("min_z"), number("max_x"), number("max_z")])
                })
                .unwrap_or(Value::Null);
            regions.push(json!({
                "uuid": region.get("uuid").and_then(Value::as_str).map(str::to_string),
                "name": region.get("name").and_then(Value::as_str).map(str::to_string),
                "bounds": bounds,
                "seed": region.get("seed").cloned().unwrap_or(Value::Null),
                "has_generator": region.get("generator").is_some_and(|value| !value.is_null()),
                "has_climate": region.get("climate").is_some_and(|value| !value.is_null()),
                "layers": region_layers,
                "pages": pages,
                "empty": pages == 0,
                "visible": region.get("visible").and_then(Value::as_bool).unwrap_or(true),
                "is_default": region.get("is_default").and_then(Value::as_bool).unwrap_or(false),
            }));
        }
    }
    let total_regions = regions_value.map_or(0, Vec::len);
    entry.insert("region_count".to_string(), json!(total_regions));
    entry.insert("page_records".to_string(), json!(page_records));
    entry.insert("regions".to_string(), Value::Array(regions));
}

fn summarize_layers(layers: &[Value]) -> Vec<Value> {
    layers
        .iter()
        .enumerate()
        .map(|(index, layer)| {
            let material = layer
                .get("material")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let derived_name = Path::new(material)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("layer");
            let name = layer
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .unwrap_or(derived_name);
            let mut item = json!({
                "index": index,
                "name": name,
                "material": material,
            });
            if let Some(id) = layer
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
            {
                if let Some(object) = item.as_object_mut() {
                    object.insert("id".to_string(), json!(id));
                }
            }
            item
        })
        .collect()
}

fn object_or_empty(value: Option<&Value>) -> Value {
    match value {
        Some(value) if value.is_object() => value.clone(),
        _ => json!({}),
    }
}

fn presentation_name(id: SceneNodeId, node: &crate::scene::SceneNode) -> String {
    let cleaned = display_name(&node.name);
    if cleaned.is_empty() {
        format!("Entity_{}", id.0)
    } else {
        cleaned
    }
}

/// Normalize a project asset-relative .rterrain reference. Rejects absolute
/// paths and traversal segments and normalizes backslash separators.
pub fn normalize_reference(raw: &str) -> Option<String> {
    let mut normalized = raw.trim().replace('\\', "/");
    if normalized.is_empty() || normalized.starts_with('/') || normalized.contains(':') {
        return None;
    }
    while let Some(rest) = normalized.strip_prefix("./") {
        normalized = rest.to_string();
    }
    if let Some(rest) = normalized.strip_prefix("assets/") {
        normalized = rest.to_string();
    }
    if normalized.is_empty() || normalized.starts_with('/') || normalized.contains(':') {
        return None;
    }
    if normalized
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return None;
    }
    if !normalized.to_ascii_lowercase().ends_with(MANIFEST_EXTENSION) {
        return None;
    }
    Some(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::SceneGraph;
    use crate::terrain::{TerrainAssetRef, TerrainComponent, TerrainRegionComponent};
    use uuid::Uuid;

    #[test]
    fn terrain_context_summarizes_scene_roots_regions_and_manifest() {
        let root = std::env::temp_dir().join(format!(
            "raf-terrain-context-{}",
            Uuid::new_v4().simple()
        ));
        let assets = root.join("assets/terrain");
        std::fs::create_dir_all(&assets).unwrap();
        let manifest = json!({
            "schema_version": 2,
            "name": "Hills",
            "seed": 7,
            "size_m": 512.0,
            "extent": "bounded",
            "generator": {"kind": "fbm", "frequency": 0.01},
            "climate": {"enabled": true, "moisture": 0.5},
            "collision": true,
            "procedural_surface": false,
            "region_model": true,
            "layers": [{"material": "materials/grass.rafmat", "tiling": 2.0}],
            "regions": [{
                "uuid": Uuid::nil().to_string(),
                "name": "Valley",
                "bounds": {"min_x": 0.0, "min_z": 0.0, "max_x": 64.0, "max_z": 64.0},
                "seed": 3,
                "generator": null,
                "climate": {"enabled": true},
                "layers": [{"id": "layer_0", "name": "Grass", "material": "materials/grass.rafmat"}],
                "pages": [],
                "is_default": true,
                "visible": true
            }]
        });
        std::fs::write(assets.join("hills.rterrain"), manifest.to_string()).unwrap();

        let mut scene = SceneGraph::new();
        let root_id = scene.add_root("Terrain");
        let root_uuid = scene.get(root_id).unwrap().uuid;
        let root_node = scene.get_mut(root_id).unwrap();
        root_node.terrain_root = true;
        root_node.position = glam::Vec3::new(1.0, 2.0, 3.0);
        root_node.terrain = Some(TerrainComponent::new(TerrainAssetRef::new(
            "terrain/hills.rterrain",
        )));
        let region_id = scene.add_child(root_id, "Valley");
        scene.get_mut(region_id).unwrap().terrain_region =
            Some(TerrainRegionComponent::new(root_uuid, Uuid::nil()));

        let result = terrain_context(&scene, Some(&root), &json!({}));
        assert!(result.is_success());
        assert_eq!(result.title, "Terrain context");
        assert_eq!(result.data["terrain_count"], 1);
        let terrain = &result.data["terrains"][0];
        assert_eq!(terrain["path"], "terrain/hills.rterrain");
        assert_eq!(terrain["extent"], "bounded");
        assert_eq!(terrain["endless"], false);
        assert_eq!(terrain["seed"], 7);
        assert_eq!(terrain["region_count"], 1);
        assert_eq!(terrain["regions"][0]["name"], "Valley");
        assert_eq!(terrain["regions"][0]["bounds"], json!([0.0, 0.0, 64.0, 64.0]));
        assert_eq!(terrain["regions"][0]["empty"], true);
        assert_eq!(result.data["scene_nodes"]["roots"][0]["uuid"], root_uuid.to_string());
        assert_eq!(result.data["scene_nodes"]["regions"][0]["region_uuid"], Uuid::nil().to_string());

        let filtered = terrain_context(&scene, Some(&root), &json!({"region": "Missing"}));
        assert_eq!(filtered.data["terrains"][0]["regions"].as_array().unwrap().len(), 0);
        let missing = terrain_context(&scene, Some(&root), &json!({"path": "terrain/missing.rterrain"}));
        assert_eq!(missing.data["terrain_count"], 0);
        assert!(!missing.warnings.is_empty());

        let empty_scene = SceneGraph::new();
        let empty = terrain_context(&empty_scene, None, &json!({}));
        assert_eq!(empty.summary, "No terrain roots in scene.");
        assert!(empty.is_success());

        let _ = std::fs::remove_dir_all(root);
    }
}
