use super::*;

pub(super) fn execute_attached_asset_admin(
    request: &EngineCommandRequest,
    project: Option<&Project>,
    scene: &SceneGraph,
    workbench: Option<&mut NativeGameWorkbench>,
    revision: u64,
) -> EngineCommandResponse {
    let Some(project) = project else {
        return EngineCommandResponse::error(
            request.id,
            "Assets",
            "No project is open in the attached editor.",
        );
    };
    let normalized = request.name.trim_start_matches('/').to_ascii_lowercase();
    if normalized == "assets.refresh" {
        let mut workbench = workbench;
        let refreshed = workbench
            .as_deref_mut()
            .map(|workbench| {
                workbench.refresh_asset_catalog();
                true
            })
            .unwrap_or(false);
        let count = workbench
            .as_deref()
            .map(|workbench| workbench.agent_assets().len())
            .unwrap_or_default();
        let mut response = metadata_response(
            request.id,
            "Asset catalog",
            vec![if refreshed {
                format!("Asset catalog refresh scheduled; {count} known asset(s).")
            } else {
                "The native workbench is not ready; the refresh was not scheduled.".to_string()
            }],
            serde_json::json!({
                "ok": true,
                "refreshed": refreshed,
                "assets": count,
                "catalog_pending": workbench
                    .as_deref()
                    .is_some_and(NativeGameWorkbench::agent_catalog_pending),
            }),
            revision,
        );
        response.warnings = (!refreshed)
            .then(|| "The asset catalog worker is unavailable in this host.".to_string())
            .into_iter()
            .collect();
        return response;
    }

    let target = request
        .params
        .get("path")
        .or_else(|| request.params.get("target"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let Some(target) = target else {
        return EngineCommandResponse::error(
            request.id,
            "Delete asset",
            "assets.delete requires path=<project-relative asset>.",
        );
    };
    let relative = match crate::commands::game::normalize_asset_reference(target) {
        Ok(relative) => relative,
        Err(error) => return EngineCommandResponse::error(request.id, "Delete asset", error),
    };
    if relative.starts_with('/') || relative.contains(':') {
        return EngineCommandResponse::error(
            request.id,
            "Delete asset",
            "Asset paths must be project-relative.",
        );
    }
    let assets_root = project.path.join("assets");
    let path = match raf_core::project_store::confined_path(&assets_root, Path::new(&relative)) {
        Ok(path) => path,
        Err(_) => {
            return EngineCommandResponse::error(
                request.id,
                "Delete asset",
                format!("Asset path '{target}' is outside the project assets directory."),
            )
        }
    };
    if !path.is_file() {
        return EngineCommandResponse::error(
            request.id,
            "Delete asset",
            format!(
                "Asset '{relative}' was not found under {}.",
                assets_root.display()
            ),
        );
    }
    let references = asset_scene_references(scene, &relative);
    let force = request
        .params
        .get("force")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !references.is_empty() && !force {
        return EngineCommandResponse::error(
            request.id,
            "Delete asset",
            format!(
                "Asset '{relative}' is still referenced by {} scene entit(ies): {}. Pass force=true to delete it anyway.",
                references.len(),
                references.join(", ")
            ),
        );
    }
    if request.dry_run {
        let mut response = metadata_response(
            request.id,
            "Delete asset preview",
            vec![format!("Would delete assets/{relative}.")],
            serde_json::json!({
                "ok": true,
                "preview": true,
                "path": relative,
                "references": references,
                "changed": false,
            }),
            revision,
        );
        response.diff = Some(serde_json::json!({
            "operation": "assets.delete",
            "path": relative,
            "preview": true,
        }));
        return response;
    }
    if !request.confirm {
        return EngineCommandResponse::error(
            request.id,
            "Delete asset",
            "assets.delete requires confirm=true.",
        );
    }
    if let Err(error) = std::fs::remove_file(&path) {
        return EngineCommandResponse::error(
            request.id,
            "Delete asset",
            format!("Could not delete assets/{relative}: {error}"),
        );
    }
    let refreshed = workbench
        .map(|workbench| {
            workbench.refresh_asset_catalog();
            true
        })
        .unwrap_or(false);
    let mut response = metadata_response(
        request.id,
        "Delete asset",
        vec![
            format!("Deleted assets/{relative}."),
            format!("Scene references: {}.", references.len()),
        ],
        serde_json::json!({
            "ok": true,
            "deleted": relative.clone(),
            "path": relative.clone(),
            "references": references,
            "catalog_refreshed": refreshed,
            "changed": true,
        }),
        revision,
    );
    response.changed = true;
    response.artifacts.push(ArtifactRef {
        id: relative.clone(),
        kind: "asset/deleted".to_string(),
        uri: format!("assets/{relative}"),
        label: Some("deleted_asset".to_string()),
    });
    response
}
