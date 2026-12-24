//! Bounded gameplay observation for the Agent runtime probe.
//!
//! The snapshot is a read-only view of one runtime world: the entities, the
//! variables a script owns, and the live interaction state. It never mutates
//! the world and it stays inside a compact result budget, so the total counts
//! are always reported next to the returned ones.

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
    let Some(world) = world else {
        return json!({
            "available": false,
            "reason": "world_not_ready",
            "entity_count": 0,
            "entity_limit": ENTITY_LIMIT,
            "variable_limit": VARIABLE_LIMIT,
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
    for (id, node) in scene.iter() {
        if !scene.is_valid_node(id)
            || node.is_folder
            || node.primitive == raf_core::scene::Primitive::Empty
        {
            continue;
        }
        if entities.len() < ENTITY_LIMIT {
            let position = scene.world_matrix(id).w_axis.truncate();
            entities.push(json!({
                "uuid": node.uuid,
                "name": node.name,
                "label": node.display_label(),
                "primitive": node.primitive.label(),
                "position": [position.x, position.y, position.z],
                "visible": node.visible,
                "tags": node.tags.iter().take(4).cloned().collect::<Vec<_>>(),
                "scripts": node.scripts.iter().take(4).cloned().collect::<Vec<_>>(),
            }));
        } else {
            entities_truncated = true;
        }
        // Variables are read from every entity, not only from the returned
        // sample: a script may own its state on an entity that the entity
        // budget left out.
        for variable in node.variables.iter().take(VARIABLE_PER_ENTITY_LIMIT) {
            if variables.len() >= VARIABLE_LIMIT {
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
    let agents: Vec<_> = bound.iter().take(ENTITY_LIMIT).map(|entry| json!({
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
        "entity_limit": ENTITY_LIMIT,
        "variable_limit": VARIABLE_LIMIT,
        "entities": entities,
        "variables": variables,
        "interaction": interaction,
    })
}
