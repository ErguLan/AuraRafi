use super::*;

pub(super) fn find_terrain_node(
    scene: &SceneGraph,
    reference: &str,
) -> Result<SceneNodeId, String> {
    let normalized = if reference.trim().is_empty() {
        None
    } else {
        asset_paths::normalize_reference(reference).ok()
    };
    let mut matching = Vec::new();
    let mut terrains = Vec::new();
    for (id, node) in scene.iter() {
        let Some(terrain) = node.terrain.as_ref() else {
            continue;
        };
        terrains.push(id);
        let asset_match = normalized
            .as_deref()
            .is_some_and(|reference| terrain.asset.as_str() == reference);
        let name_match = !reference.trim().is_empty() && node.name == reference;
        let uuid_match = !reference.trim().is_empty()
            && node.uuid.to_string().eq_ignore_ascii_case(reference.trim());
        if asset_match || name_match || uuid_match {
            matching.push(id);
        }
    }
    match matching.len() {
        1 => Ok(matching[0]),
        0 if terrains.len() == 1 => Ok(terrains[0]),
        0 => Err(format!(
            "No terrain node matches '{reference}'. Select a terrain node or pass its asset path."
        )),
        _ => Err(format!(
            "Several terrain nodes match '{reference}'; use a node name or UUID."
        )),
    }
}

pub(super) fn find_road_node(
    scene: &SceneGraph,
    terrain: SceneNodeId,
    name: &str,
) -> Option<SceneNodeId> {
    let uuid = uuid::Uuid::parse_str(name.trim()).ok();
    scene.iter().find_map(|(id, node)| {
        if node.road.is_none() || node.parent != Some(terrain) {
            return None;
        }
        (node.name == name || uuid.is_some_and(|uuid| node.uuid == uuid)).then_some(id)
    })
}

pub(super) fn road_rows(scene: &SceneGraph, terrain: SceneNodeId) -> Vec<TerrainRoadRow> {
    let mut rows = Vec::new();
    for (_, node) in scene.iter() {
        if node.parent != Some(terrain) {
            continue;
        }
        let Some(road) = node.road.as_ref() else {
            continue;
        };
        rows.push(TerrainRoadRow {
            name: node.name.clone(),
            uuid: node.uuid.to_string(),
            points: road.spline.points.len(),
            width_m: road.spline.width_m,
            shoulder_m: road.spline.shoulder_m,
            priority: road.spline.priority,
            carve_depth_m: road.spline.carve_depth_m,
            enabled: road.enabled,
        });
    }
    rows.sort_by(|left, right| left.name.cmp(&right.name));
    rows
}

pub(super) fn road_report_json(
    report: &TerrainRoadReport,
    dry_run: bool,
    grades: &[Value],
    grade_limit: Option<f32>,
) -> Value {
    let grade_ok = grade_limit.map_or(true, |_| {
        !grades.is_empty()
            && grades.iter().all(|grade| {
                grade
                    .get("grade_ok")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            })
    });
    json!({
        "ok": true,
        "dry_run": dry_run,
        "operations": report.operations,
        "added": report.added,
        "updated": report.updated,
        "removed": report.removed,
        "changed": report.changed && !dry_run,
        "grade_limit_percent": grade_limit,
        "grade_ok": grade_ok,
        "roads": report.roads.iter().map(|road| {
            let grade = grades
                .iter()
                .find(|grade| grade.get("name").and_then(Value::as_str) == Some(road.name.as_str()))
                .cloned();
            json!({
                "name": road.name,
                "uuid": road.uuid,
                "points": road.points,
                "width_m": road.width_m,
                "shoulder_m": road.shoulder_m,
                "priority": road.priority,
                "carve_depth_m": road.carve_depth_m,
                "enabled": road.enabled,
                "grade": grade,
            })
        }).collect::<Vec<_>>(),
        "grades": grades,
    })
}
