use super::*;

/// Applies one JSON road batch to a cloned scene and swaps it in only when the
/// complete batch validates.
pub fn apply_road_operations(
    scene: &mut SceneGraph,
    terrain_reference: &str,
    value: &Value,
) -> Result<TerrainRoadReport, String> {
    let operations = road_operations(value)?;
    let mut working = scene.clone();
    let terrain = find_terrain_node(&working, terrain_reference)?;
    let mut report = TerrainRoadReport {
        operations: operations.len(),
        ..TerrainRoadReport::default()
    };
    for operation in &operations {
        match operation {
            RoadOperation::Add { name, component } => {
                if find_road_node(&working, terrain, name).is_some() {
                    return Err(format!("Road '{name}' already exists under this terrain."));
                }
                let id = working.add_child(terrain, name);
                let node = working
                    .get_mut(id)
                    .ok_or_else(|| "Cannot create road node.".to_string())?;
                node.road = Some(component.clone());
                node.primitive = raf_core::scene::Primitive::Empty;
                report.added += 1;
                report.changed = true;
            }
            RoadOperation::Update { name, component } => {
                let id = find_road_node(&working, terrain, name)
                    .ok_or_else(|| format!("Road '{name}' does not exist under this terrain."))?;
                let node = working
                    .get_mut(id)
                    .ok_or_else(|| format!("Road '{name}' is no longer available."))?;
                node.road = Some(component.clone());
                report.updated += 1;
                report.changed = true;
            }
            RoadOperation::Remove { name } => {
                let id = find_road_node(&working, terrain, name)
                    .ok_or_else(|| format!("Road '{name}' does not exist under this terrain."))?;
                if !working.remove_node(id) {
                    return Err(format!("Cannot remove road '{name}'."));
                }
                report.removed += 1;
                report.changed = true;
            }
            RoadOperation::List => {}
        }
    }
    report.roads = road_rows(&working, find_terrain_node(&working, terrain_reference)?);
    *scene = working;
    Ok(report)
}

#[derive(Debug, Clone)]
pub(super) enum RoadOperation {
    Add {
        name: String,
        component: RoadComponent,
    },
    Update {
        name: String,
        component: RoadComponent,
    },
    Remove {
        name: String,
    },
    List,
}

pub(super) fn road_operations(value: &Value) -> Result<Vec<RoadOperation>, String> {
    let values: Vec<&Value> = match value {
        Value::Array(items) => items.iter().collect(),
        Value::Object(_) => vec![value],
        other => {
            return Err(format!(
                "Road JSON must be an object or array of operations, received {other}."
            ))
        }
    };
    if values.is_empty() {
        return Err("Road JSON batch is empty.".to_string());
    }
    if values.len() > 64 {
        return Err("Road JSON batch exceeds 64 operations.".to_string());
    }
    let mut operations = Vec::with_capacity(values.len());
    let mut names: BTreeSet<String> = BTreeSet::new();
    for (index, value) in values.into_iter().enumerate() {
        let object = value
            .as_object()
            .ok_or_else(|| format!("Road operation {} must be an object.", index + 1))?;
        let op = object
            .get("op")
            .or_else(|| object.get("action"))
            .and_then(Value::as_str)
            .unwrap_or("add")
            .to_ascii_lowercase();
        match op.as_str() {
            "list" => operations.push(RoadOperation::List),
            "add" | "update" => {
                let name = object
                    .get("name")
                    .or_else(|| object.get("target"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .ok_or_else(|| format!("Road operation {} requires a name.", index + 1))?
                    .to_string();
                let component = road_component_value(value)?;
                if op == "add" {
                    if !names.insert(name.clone()) {
                        return Err(format!(
                            "Road '{name}' is added more than once in this batch."
                        ));
                    }
                    operations.push(RoadOperation::Add { name, component });
                } else {
                    operations.push(RoadOperation::Update { name, component });
                }
            }
            "remove" | "delete" => {
                let name = object
                    .get("name")
                    .or_else(|| object.get("target"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .ok_or_else(|| format!("Road operation {} requires a name.", index + 1))?
                    .to_string();
                operations.push(RoadOperation::Remove { name });
            }
            other => {
                return Err(format!(
                    "Unknown road operation '{other}'. Use add, update, remove or list."
                ))
            }
        }
    }
    Ok(operations)
}

pub(super) fn road_component_value(value: &Value) -> Result<RoadComponent, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "Road operation must be an object.".to_string())?;
    let component_value = if let Some(spline) = object.get("spline") {
        let mut component = serde_json::Map::new();
        component.insert("spline".to_string(), spline.clone());
        if let Some(enabled) = object.get("enabled") {
            component.insert("enabled".to_string(), enabled.clone());
        }
        Value::Object(component)
    } else if object.contains_key("points") {
        let spline = object
            .iter()
            .filter(|(key, _)| {
                matches!(
                    key.as_str(),
                    "points"
                        | "width_m"
                        | "shoulder_m"
                        | "priority"
                        | "sample_step_m"
                        | "carve_depth_m"
                )
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect::<serde_json::Map<_, _>>();
        let mut component = serde_json::Map::new();
        component.insert("spline".to_string(), Value::Object(spline));
        if let Some(enabled) = object.get("enabled") {
            component.insert("enabled".to_string(), enabled.clone());
        }
        Value::Object(component)
    } else {
        return Err(
            "Road JSON requires a 'spline' object or spline fields including 'points'.".to_string(),
        );
    };
    let component: RoadComponent = serde_json::from_value(component_value)
        .map_err(|error| format!("Invalid road component: {error}"))?;
    component
        .validate()
        .map_err(|error| format!("Invalid road spline: {error}"))?;
    Ok(component)
}
