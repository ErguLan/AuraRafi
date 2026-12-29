//! Gameplay observation for the Agent runtime probe.
//!
//! The snapshot is a read-only view of one runtime world: the entities, the
//! variables a script owns, and the live interaction state. It never mutates
//! the world. The default detail is full, so a large scene is not silently
//! reduced to a 32-entity sample. `detail=compact` keeps that short sample.

use raf_runtime::world::RuntimeWorld;
use serde_json::{json, Value};

/// Entities returned by one snapshot.
pub const ENTITY_LIMIT: usize = 32;
/// Variables returned by one snapshot.
pub const VARIABLE_LIMIT: usize = 64;
/// Variables read from one entity before the next one is visited.
pub const VARIABLE_PER_ENTITY_LIMIT: usize = 8;
/// Interaction rows and candidates returned by one snapshot.
pub const INTERACTION_LIMIT: usize = 16;

/// Selects how much of the runtime world one observation returns.
#[derive(Clone, Debug, Default)]
pub struct ObservationQuery {
    /// When true, keep the short entity and variable sample.
    pub compact: bool,
    /// Case-insensitive name, label or variable filter.
    pub query: Option<String>,
    pub entity_limit: Option<usize>,
    pub variable_limit: Option<usize>,
}

impl ObservationQuery {
    pub fn from_params(params: &serde_json::Value) -> Self {
        let detail = params
            .get("detail")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("full");
        let query = params
            .get("query")
            .or_else(|| params.get("entity"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        Self {
            compact: detail.eq_ignore_ascii_case("compact"),
            query,
            entity_limit: params
                .get("entity_limit")
                .and_then(serde_json::Value::as_u64)
                .map(|value| value as usize),
            variable_limit: params
                .get("variable_limit")
                .and_then(serde_json::Value::as_u64)
                .map(|value| value as usize),
        }
    }

    fn entity_cap(&self) -> usize {
        self.entity_limit.unwrap_or(if self.compact {
            ENTITY_LIMIT
        } else {
            usize::MAX
        })
    }

    fn variable_cap(&self) -> usize {
        self.variable_limit.unwrap_or(if self.compact {
            VARIABLE_LIMIT
        } else {
            usize::MAX
        })
    }

    fn variable_per_entity_cap(&self) -> usize {
        if self.compact && self.variable_limit.is_none() {
            VARIABLE_PER_ENTITY_LIMIT
        } else {
            usize::MAX
        }
    }

    fn matches(&self, name: &str, label: Option<&str>, variable: Option<&str>) -> bool {
        let Some(query) = self.query.as_deref() else {
            return true;
        };
        let query = query.to_ascii_lowercase();
        name.to_ascii_lowercase().contains(&query)
            || label.is_some_and(|label| label.to_ascii_lowercase().contains(&query))
            || variable.is_some_and(|variable| variable.to_ascii_lowercase().contains(&query))
    }
}

/// Position and velocity of the player actor, when the scene has one.
///
/// The starter drives the entity that carries the `starter_player` variable,
/// so the observation reports the same actor the runtime moves.
fn player_state(scene: &raf_core::scene::SceneGraph) -> Option<Value> {
    let (id, node) = scene.iter().find(|(id, node)| {
        scene.is_valid_node(*id)
            && (node
                .get_variable("starter_player")
                .is_some_and(|value| matches!(value, raf_core::scene::VariableValue::Bool(true)))
                || node.tags.iter().any(|tag| tag == "player"))
    })?;
    let position = scene.world_matrix(id).w_axis.truncate();
    let velocity = node.rigid_body.velocity;
    Some(json!({
        "uuid": node.uuid,
        "name": node.name,
        "position": [position.x, position.y, position.z],
        "velocity": [velocity.x, velocity.y, velocity.z],
        "rotation": [node.rotation.x, node.rotation.y, node.rotation.z],
        "grounded": node.character_controller.as_ref().is_some_and(|controller| controller.state.grounded),
    }))
}

/// Builds the gameplay observation of one world.
pub fn gameplay_snapshot(world: Option<&RuntimeWorld>) -> serde_json::Value {
    gameplay_snapshot_with(world, &ObservationQuery::default())
}

/// Builds the gameplay observation of one world with an explicit query.
pub fn gameplay_snapshot_with(
    world: Option<&RuntimeWorld>,
    query: &ObservationQuery,
) -> serde_json::Value {
    let Some(world) = world else {
        return json!({
            "available": false,
            "reason": "world_not_ready",
            "entity_count": 0,
            "entity_limit": query.entity_cap(),
            "variable_limit": query.variable_cap(),
            "detail": if query.compact { "compact" } else { "full" },
            "entities_truncated": false,
            "variables_truncated": false,
            "entities": [],
            "variables": [],
            "interaction": Value::Null,
        });
    };
    let scene = &world.scene;
    let total = scene.all_live_ids().len();
    let mut entities = Vec::new();
    let mut variables = Vec::new();
    let mut entities_truncated = false;
    let mut variables_truncated = false;
    let entity_cap = query.entity_cap();
    let variable_cap = query.variable_cap();
    let variable_per_entity = query.variable_per_entity_cap();
    for (id, node) in scene.iter() {
        if !scene.is_valid_node(id)
            || node.is_folder
            || node.primitive == raf_core::scene::Primitive::Empty
        {
            continue;
        }
        let label = node.display_label();
        let entity_matches = query.matches(&node.name, label.as_deref(), None);
        if entity_matches {
            if entities.len() < entity_cap {
                let position = scene.world_matrix(id).w_axis.truncate();
                entities.push(json!({
                    "uuid": node.uuid,
                    "name": node.name,
                    "label": label,
                    "primitive": node.primitive.label(),
                    "position": [position.x, position.y, position.z],
                    "visible": node.visible,
                    "tags": node.tags.iter().take(4).cloned().collect::<Vec<_>>(),
                    "scripts": node.scripts.iter().take(4).cloned().collect::<Vec<_>>(),
                }));
            } else {
                entities_truncated = true;
            }
        }
        // Variables are read from every entity, not only from the returned
        // sample: a script may own its state on an entity that the entity
        // budget left out.
        for variable in node.variables.iter().take(variable_per_entity) {
            if !query.matches(&node.name, label.as_deref(), Some(&variable.name)) {
                continue;
            }
            if variables.len() >= variable_cap {
                variables_truncated = true;
                break;
            }
            variables.push(json!({
                "entity": node.uuid,
                "name": variable.name,
                "value": variable.value,
            }));
        }
    }
    let bound = world.navigation().crowd_bound_agents();
    let agent_cap = if query.compact { ENTITY_LIMIT } else { bound.len() };
    let agents: Vec<_> = bound.iter().take(agent_cap).map(|entry| json!({
        "agent": entry.agent,
        "entity": entry.entity.to_string(),
        "state": entry.state,
        "speed": entry.speed,
        "target": entry.target.map(|target| [target.x, target.z]),
    })).collect();
    let interaction = world.interaction_prompt_with_labels().map(|prompt| {
        json!({
            "target": world.interaction_token(),
            "name": prompt.name,
            "action": prompt.action,
            "key": prompt.key,
            "close": prompt.close,
            "focused": prompt.focused,
            "auto": prompt.auto,
            "mode": prompt.mode.as_str(),
            "candidates": prompt
                .candidates
                .iter()
                .take(INTERACTION_LIMIT)
                .map(|candidate| json!({
                    "uuid": candidate.uuid,
                    "name": candidate.name,
                    "action": candidate.action,
                    "key": candidate.key,
                    "distance": candidate.distance,
                    "close": candidate.close,
                }))
                .collect::<Vec<_>>(),
            "rows": prompt
                .rows
                .iter()
                .take(INTERACTION_LIMIT)
                .map(|row| json!({
                    "label": row.label,
                    "keys": row.keys,
                    "target": row.target,
                }))
                .collect::<Vec<_>>(),
        })
    });
    json!({
        "available": true,
        "player": player_state(scene),
        "bound_agents": agents,
        "bound_agent_total": bound.len(),
        "entity_count": total,
        "returned_entities": entities.len(),
        "entities_truncated": entities_truncated,
        "variables_truncated": variables_truncated,
        "entity_limit": if entity_cap == usize::MAX { Value::Null } else { json!(entity_cap) },
        "variable_limit": if variable_cap == usize::MAX { Value::Null } else { json!(variable_cap) },
        "detail": if query.compact { "compact" } else { "full" },
        "query": query.query,
        "entities": entities,
        "variables": variables,
        "interaction": interaction,
    })
}
