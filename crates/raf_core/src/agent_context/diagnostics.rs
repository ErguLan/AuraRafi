//! Revision fingerprints, semantic diffs and scene verification diagnostics.

use super::scene::{
    aabb_overlaps, display_path, is_ancestor, node_kind, presentation_name, resolve_target,
    scene_item_reference, scoped_ids, world_bounds,
};
use super::support::{bool_arg, string_arg, string_array_arg};
use super::AgentObservationResult;
use crate::scene::{Primitive, SceneGraph, SceneNode, SceneNodeId};
use crate::transaction::VerificationSummary;
use glam::Vec3;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

const MAX_COLLISION_NODES: usize = 512;
const MAX_COLLISION_PAIRS: usize = 512;

/// Create a bounded semantic fingerprint for document-level change tracking.
/// It intentionally uses UUIDs instead of flat slot IDs, skips deleted slots,
/// and keeps only fields that matter to authoring, references and verification.
/// Mesh payloads participate through a revision/count summary rather than the
/// full vertex array, keeping the fingerprint small.
pub fn scene_fingerprint(scene: &SceneGraph) -> BTreeMap<String, Value> {
    let mut fingerprint: BTreeMap<String, Value> = scene
        .iter()
        .filter(|(id, _)| scene.is_valid_node(*id))
        .map(|(id, node)| {
            (
                node.uuid.to_string(),
                json!({
                    "id": id.0,
                    "name": presentation_name(id, node),
                    "path": display_path(scene, id),
                    "position": [node.position.x, node.position.y, node.position.z],
                    "rotation": [node.rotation.x, node.rotation.y, node.rotation.z],
                    "scale": [node.scale.x, node.scale.y, node.scale.z],
                    "primitive": node.primitive.label(),
                    "color_rgba": [node.color.r, node.color.g, node.color.b, node.color.a],
                    "visible": node.visible,
                    "casts_shadows": node.casts_shadows,
                    "receives_shadows": node.receives_shadows,
                    "locked": node.locked,
                    "is_folder": node.is_folder,
                    "parent": node.parent.map(|parent| parent.0),
                    "source_asset": node.source_asset,
                    "animation_asset": node.animation_asset,
                    "source_schema_version": node.source_schema_version,
                    "scripts": node.scripts,
                    "variables": node.variables,
                    "behavior_parameters": node.behavior_parameters,
                    "game_camera": node.game_camera,
                    "semantic_role": node.semantic_role,
                    "stable_key": node.stable_key,
                    "tags": node.tags,
                    "agent_origin": node.agent_origin,
                    "editable_mesh": node.editable_mesh.as_ref().map(|mesh| {
                        let (min, max) = mesh.bounds().unwrap_or((Vec3::ZERO, Vec3::ZERO));
                        json!({
                            "revision": mesh.revision,
                            "vertices": mesh.vertices.len(),
                            "faces": mesh.face_count(),
                            "bounds_min": [min.x, min.y, min.z],
                            "bounds_max": [max.x, max.y, max.z],
                        })
                    }),
                    "surface": node.surface,
                    "pivot": node.pivot.slug(),
                    "spawn_marker": node.spawn_marker,
                    "linked_assembly": node.linked_assembly,
                }),
            )
        })
        .collect();
    fingerprint.insert("$environment".into(), json!(scene.environment()));
    fingerprint
}

/// Compare two semantic scene fingerprints and return a compact document diff.
/// The arrays contain stable UUIDs, so callers can safely use them in undo,
/// telemetry and follow-up tool calls without exposing the full scene again.
pub fn scene_diff(
    before: &BTreeMap<String, Value>,
    after: &BTreeMap<String, Value>,
) -> Option<Value> {
    let environment_changed = before.get("$environment") != after.get("$environment");
    let created = after
        .keys()
        .filter(|key| key.as_str() != "$environment" && !before.contains_key(*key))
        .cloned()
        .collect::<Vec<_>>();
    let deleted = before
        .keys()
        .filter(|key| key.as_str() != "$environment" && !after.contains_key(*key))
        .cloned()
        .collect::<Vec<_>>();
    let updated = after
        .iter()
        .filter(|(key, value)| {
            key.as_str() != "$environment"
                && before.get(*key).is_some_and(|before| before != *value)
        })
        .map(|(key, _)| key.clone())
        .collect::<Vec<_>>();
    (environment_changed || !created.is_empty() || !deleted.is_empty() || !updated.is_empty()).then(
        || {
            json!({
                "created": created,
                "deleted": deleted,
                "updated": updated,
                "environment_changed": environment_changed
            })
        },
    )
}

/// `include_hidden` defaults to false; true restores the prior collision scan,
/// which included hidden nodes. `collider_only` uses explicit collider data and
/// `ignore_pairs` accepts two UUID/entity:<UUID> references per intentional pair.
pub fn scene_verify(
    scene: &SceneGraph,
    args: &Value,
    selected: &[SceneNodeId],
) -> AgentObservationResult {
    let mut checks = Vec::new();
    let mut failures = Vec::new();
    let root_target = string_arg(args, "root").or_else(|| string_arg(args, "scope"));
    let root = root_target.and_then(|target| resolve_target(scene, target));
    if root_target.is_some() && root.is_none() {
        failures.push("The requested verification root was not found.".to_string());
    }
    let scope_ids = if root_target.is_some() && root.is_none() {
        Vec::new()
    } else {
        scoped_ids(scene, root)
    };
    let scope_set = scope_ids.iter().copied().collect::<HashSet<_>>();
    let live_count = scene.all_live_ids().len();
    let checked_count = scope_ids.len();
    checks.push(format!(
        "Checked {checked_count} live node(s){}.",
        root.map(|_| " in the requested scope").unwrap_or("")
    ));
    let targets = string_array_arg(args, "targets");
    let target = string_arg(args, "target").map(str::to_string);
    let mut targets = targets;
    if let Some(target) = target {
        targets.push(target);
    }
    if targets.is_empty() && !selected.is_empty() {
        checks.push(
            "No explicit targets were provided; the requested scope was verified. Selection is available for an explicit target check."
                .to_string(),
        );
    }
    let mut resolved_targets = Vec::new();
    for target in &targets {
        if let Some(id) = resolve_target(scene, target) {
            if root.is_some() && !scope_set.contains(&id) {
                failures.push(format!("Target '{target}' is outside the requested scope."));
                continue;
            }
            resolved_targets.push(id);
            checks.push(format!("Target '{target}' resolves to a live entity."));
        } else {
            failures.push(format!("Target '{target}' was not found."));
        }
    }
    let expected_scope_count = if targets.is_empty() {
        checked_count
    } else {
        resolved_targets.len()
    };
    if let Some(expected) = args.get("expected_count").and_then(Value::as_u64) {
        if expected as usize == expected_scope_count {
            checks.push(format!("Expected entity count {expected} matches."));
        } else {
            failures.push(format!(
                "Expected {expected} entities for the requested verification, found {expected_scope_count}."
            ));
        }
    }
    for id in &scope_ids {
        let Some(node) = scene.get(*id) else { continue };
        let finite = [
            node.position.x,
            node.position.y,
            node.position.z,
            node.rotation.x,
            node.rotation.y,
            node.rotation.z,
            node.scale.x,
            node.scale.y,
            node.scale.z,
        ]
        .into_iter()
        .all(|value| value.is_finite());
        if !finite {
            failures.push(format!(
                "Entity '{}' has a non-finite transform.",
                presentation_name(*id, node)
            ));
        }
        if node.scale.x.abs() <= f32::EPSILON
            || node.scale.y.abs() <= f32::EPSILON
            || node.scale.z.abs() <= f32::EPSILON
        {
            failures.push(format!(
                "Entity '{}' has a zero scale axis.",
                presentation_name(*id, node)
            ));
        }
        if let Some(parent) = node.parent {
            if !scene.is_valid_node(parent) {
                failures.push(format!(
                    "Entity '{}' points to a missing parent.",
                    presentation_name(*id, node)
                ));
            } else if !scene
                .get(parent)
                .is_some_and(|parent_node| parent_node.children.contains(id))
            {
                failures.push(format!(
                    "Entity '{}' is not linked from its parent.",
                    presentation_name(*id, node)
                ));
            }
        }
        for child in &node.children {
            if !scene
                .get(*child)
                .is_some_and(|child_node| child_node.parent == Some(*id))
            {
                failures.push(format!(
                    "Entity '{}' has an inconsistent child link.",
                    presentation_name(*id, node)
                ));
            }
        }
    }
    if bool_arg(args, "strict", false) {
        let mut names = BTreeMap::<String, usize>::new();
        for id in &scope_ids {
            if let Some(node) = scene.get(*id) {
                *names
                    .entry(presentation_name(*id, node).to_ascii_lowercase())
                    .or_default() += 1;
            }
        }
        let duplicate_count = names.values().filter(|count| **count > 1).count();
        if duplicate_count > 0 {
            failures.push(format!(
                "{duplicate_count} duplicate name group(s) in scope."
            ));
        } else {
            checks.push("Names are unique within the requested scope.".to_string());
        }
    }
    let expected_names = string_array_arg(args, "expected_names");
    for expected_name in &expected_names {
        let found = scope_ids.iter().any(|id| {
            scene.get(*id).is_some_and(|node| {
                presentation_name(*id, node).eq_ignore_ascii_case(expected_name)
            })
        });
        if found {
            checks.push(format!("Expected entity '{expected_name}' exists."));
        } else {
            failures.push(format!("Expected entity '{expected_name}' was not found."));
        }
    }
    if let Some(expected) = args.get("expected") {
        let expected_targets = if !resolved_targets.is_empty() {
            resolved_targets.clone()
        } else {
            selected
                .iter()
                .copied()
                .filter(|id| scope_set.contains(id) && scene.is_valid_node(*id))
                .collect::<Vec<_>>()
        };
        if expected_targets.is_empty() {
            failures.push(
                "An expected state requires at least one resolved target or selected entity."
                    .to_string(),
            );
        } else {
            for id in expected_targets {
                if let Some(node) = scene.get(id) {
                    failures.extend(verify_expected_node_state(scene, id, node, expected));
                }
            }
        }
    }
    let check_collisions = bool_arg(args, "check_collisions", false);
    let include_hidden = bool_arg(args, "include_hidden", false);
    let collider_only = bool_arg(args, "collider_only", false);
    let mut ignored_pairs = parse_ignored_pairs(scene, args, &mut failures);
    let ignored_pair_keys = ignored_pairs
        .iter()
        .filter_map(|pair| {
            if pair.valid {
                Some(canonical_pair(pair.a_id?, pair.b_id?))
            } else {
                None
            }
        })
        .collect::<HashSet<_>>();
    let mut hidden_skipped = 0usize;
    let mut collider_skipped = 0usize;
    let mut collisions_truncated = false;
    let mut collisions = Vec::new();
    if check_collisions {
        let mut candidates = Vec::new();
        for id in &scope_ids {
            let Some(node) = scene.get(*id) else { continue };
            if node.is_folder {
                continue;
            }
            if collider_only {
                if node.collider.collider_type == crate::scene::ColliderType::None {
                    collider_skipped += 1;
                    continue;
                }
            } else if node.primitive == Primitive::Empty {
                continue;
            }
            if !include_hidden && !node.visible {
                hidden_skipped += 1;
                continue;
            }
            let bounds = if collider_only {
                collider_world_bounds(scene, *id)
            } else {
                collision_geometry_bounds(scene, *id, include_hidden)
            };
            let Some(bounds) = bounds else {
                if collider_only {
                    collider_skipped += 1;
                }
                continue;
            };
            candidates.push((*id, bounds));
        }
        if candidates.len() > MAX_COLLISION_NODES {
            collisions_truncated = true;
            candidates.truncate(MAX_COLLISION_NODES);
        }
        let candidate_ids = candidates
            .iter()
            .map(|(id, _)| *id)
            .collect::<HashSet<_>>();
        for pair in &mut ignored_pairs {
            pair.in_scope = pair.valid
                && pair
                    .a_id
                    .is_some_and(|id| candidate_ids.contains(&id))
                && pair
                    .b_id
                    .is_some_and(|id| candidate_ids.contains(&id));
        }
        'pairs: for (index, (left, left_bounds)) in candidates.iter().enumerate() {
            for (right, right_bounds) in candidates.iter().skip(index + 1) {
                if is_ancestor(scene, *left, *right) || is_ancestor(scene, *right, *left) {
                    continue;
                }
                if !aabb_overlaps(*left_bounds, *right_bounds) {
                    continue;
                }
                let key = canonical_pair(*left, *right);
                if ignored_pair_keys.contains(&key) {
                    for pair in ignored_pairs.iter_mut().filter(|pair| {
                        pair.valid
                            && pair
                                .a_id
                                .zip(pair.b_id)
                                .is_some_and(|(a, b)| canonical_pair(a, b) == key)
                    }) {
                        pair.collision_ignored = true;
                    }
                    continue;
                }
                if collisions.len() == MAX_COLLISION_PAIRS {
                    collisions_truncated = true;
                    break 'pairs;
                }
                collisions.push(json!({
                    "a": scene_item_reference(scene, *left),
                    "b": scene_item_reference(scene, *right),
                }));
            }
        }
        if collisions.is_empty() {
            checks.push("No renderable AABB collisions were found.".to_string());
        } else {
            failures.push(format!(
                "{} renderable AABB collision(s) found.",
                collisions.len()
            ));
        }
        if collisions_truncated {
            checks.push(format!(
                "Collision verification was truncated at {MAX_COLLISION_NODES} candidate nodes or {MAX_COLLISION_PAIRS} reported pairs."
            ));
        }
    }
    let ignored_pair_data = ignored_pairs
        .iter()
        .map(|pair| pair.to_value(scene))
        .collect::<Vec<_>>();
    let status = if failures.is_empty() {
        "passed"
    } else {
        "failed"
    };
    let mut result = AgentObservationResult::new(
        "Scene verification",
        if failures.is_empty() {
            format!("Scene verification passed with {} check(s).", checks.len())
        } else {
            format!(
                "Scene verification failed with {} issue(s).",
                failures.len()
            )
        },
        json!({
            "live_entity_count": live_count,
            "checked_entity_count": checked_count,
            "expected_scope_count": expected_scope_count,
            "scope": root.and_then(|id| scene_item_reference(scene, id)),
            "targets": targets,
            "resolved_targets": resolved_targets.iter().filter_map(|id| scene_item_reference(scene, *id)).collect::<Vec<_>>(),
            "expected_names": expected_names,
            "collisions": collisions,
            "include_hidden": include_hidden,
            "collider_only": collider_only,
            "ignored_pairs": ignored_pair_data,
            "hidden_skipped": hidden_skipped,
            "collider_skipped": collider_skipped,
            "max_pairs": MAX_COLLISION_PAIRS,
            "truncated": collisions_truncated,
            "collisions_truncated": collisions_truncated,
            "checks": checks,
            "failures": failures
        }),
    );
    result.verification = Some(VerificationSummary {
        status: status.to_string(),
        checks: checks.clone(),
        failures: failures.clone(),
    });
    if collisions_truncated {
        result
            .warnings
            .push(format!(
                "Collision verification was capped at {MAX_COLLISION_NODES} candidate nodes or {MAX_COLLISION_PAIRS} pairs."
            ));
    }
    result
}

#[derive(Debug)]
struct IgnoredPair {
    declared_a: Value,
    declared_b: Value,
    a_id: Option<SceneNodeId>,
    b_id: Option<SceneNodeId>,
    exists: bool,
    valid: bool,
    in_scope: bool,
    collision_ignored: bool,
}

impl IgnoredPair {
    fn invalid(declared_a: Value, declared_b: Value) -> Self {
        Self {
            declared_a,
            declared_b,
            a_id: None,
            b_id: None,
            exists: false,
            valid: false,
            in_scope: false,
            collision_ignored: false,
        }
    }

    fn to_value(&self, scene: &SceneGraph) -> Value {
        json!({
            "a": self.declared_a,
            "b": self.declared_b,
            "a_uuid": self.a_id.and_then(|id| scene.get(id).map(|node| node.uuid)),
            "b_uuid": self.b_id.and_then(|id| scene.get(id).map(|node| node.uuid)),
            "exists": self.exists,
            "valid": self.valid,
            "in_scope": self.in_scope,
            "collision_ignored": self.collision_ignored,
        })
    }
}

fn parse_ignored_pairs(
    scene: &SceneGraph,
    args: &Value,
    failures: &mut Vec<String>,
) -> Vec<IgnoredPair> {
    let Some(value) = args.get("ignore_pairs") else {
        return Vec::new();
    };
    let Some(pairs) = value.as_array() else {
        failures.push("ignore_pairs must be an array of two-entity pairs.".to_string());
        return Vec::new();
    };
    let mut output = Vec::with_capacity(pairs.len());
    for (index, pair) in pairs.iter().enumerate() {
        let (a_value, b_value) = if let Some(pair) = pair.as_array() {
            if pair.len() != 2 {
                failures.push(format!(
                    "ignore_pairs[{index}] must contain exactly two entity references."
                ));
                output.push(IgnoredPair::invalid(
                    pair.first().cloned().unwrap_or(Value::Null),
                    pair.get(1).cloned().unwrap_or(Value::Null),
                ));
                continue;
            }
            (pair.first(), pair.get(1))
        } else if let Some(pair) = pair.as_object() {
            (pair.get("a"), pair.get("b"))
        } else {
            (None, None)
        };
        let declared_a = a_value.cloned().unwrap_or(Value::Null);
        let declared_b = b_value.cloned().unwrap_or(Value::Null);
        let (Some(a), Some(b)) = (a_value.and_then(Value::as_str), b_value.and_then(Value::as_str))
        else {
            failures.push(format!(
                "ignore_pairs[{index}] must contain string UUIDs or entity:<UUID> references as a and b."
            ));
            output.push(IgnoredPair::invalid(declared_a, declared_b));
            continue;
        };
        let (Some(a_uuid), Some(b_uuid)) =
            (stable_entity_uuid(a), stable_entity_uuid(b))
        else {
            failures.push(format!(
                "ignore_pairs[{index}] must use UUIDs or entity:<UUID> references; names and ambiguous targets are not accepted."
            ));
            output.push(IgnoredPair::invalid(declared_a, declared_b));
            continue;
        };
        let a_id = find_scene_uuid(scene, a_uuid);
        let b_id = find_scene_uuid(scene, b_uuid);
        let exists = a_id.is_some() && b_id.is_some();
        let valid = exists && a_id != b_id;
        if !exists {
            failures.push(format!(
                "ignore_pairs[{index}] refers to an entity that no longer exists: '{a}' and '{b}'."
            ));
        } else if !valid {
            failures.push(format!(
                "ignore_pairs[{index}] must identify two distinct entities."
            ));
        }
        output.push(IgnoredPair {
            declared_a,
            declared_b,
            a_id,
            b_id,
            exists,
            valid,
            in_scope: false,
            collision_ignored: false,
        });
    }
    output
}

fn stable_entity_uuid(reference: &str) -> Option<uuid::Uuid> {
    let reference = reference.trim();
    let raw_uuid = reference.strip_prefix("entity:").unwrap_or(reference);
    uuid::Uuid::parse_str(raw_uuid).ok()
}

fn find_scene_uuid(scene: &SceneGraph, uuid: uuid::Uuid) -> Option<SceneNodeId> {
    scene
        .iter()
        .find(|(id, node)| scene.is_valid_node(*id) && node.uuid == uuid)
        .map(|(id, _)| id)
}

fn canonical_pair(a: SceneNodeId, b: SceneNodeId) -> (usize, usize) {
    if a.0 <= b.0 {
        (a.0, b.0)
    } else {
        (b.0, a.0)
    }
}

fn collision_geometry_bounds(
    scene: &SceneGraph,
    root: SceneNodeId,
    include_hidden: bool,
) -> Option<(Vec3, Vec3)> {
    if include_hidden {
        return world_bounds(scene, root);
    }
    let mut pending = vec![root];
    let mut visited = HashSet::new();
    let mut bounds: Option<(Vec3, Vec3)> = None;
    while let Some(id) = pending.pop() {
        if !visited.insert(id) {
            continue;
        }
        let Some(node) = scene.get(id) else { continue };
        if node.visible {
            if let Some((min, max)) = crate::scene::geometry::node_geometry_bounds(scene, id) {
                bounds = Some(bounds.map_or((min, max), |(current_min, current_max)| {
                    (current_min.min(min), current_max.max(max))
                }));
            }
        }
        pending.extend(node.children.iter().copied());
    }
    bounds
}

fn collider_world_bounds(scene: &SceneGraph, id: SceneNodeId) -> Option<(Vec3, Vec3)> {
    let node = scene.get(id)?;
    let collider = &node.collider;
    let bounds = match collider.collider_type {
        crate::scene::ColliderType::None => return None,
        crate::scene::ColliderType::Aabb => (collider.aabb.min, collider.aabb.max),
        crate::scene::ColliderType::ConvexHull => collider
            .convex_hull
            .as_ref()
            .and_then(|hull| points_bounds(&hull.points))
            .unwrap_or((collider.aabb.min, collider.aabb.max)),
        crate::scene::ColliderType::MeshCollider => collider
            .mesh_collider
            .as_ref()
            .and_then(|mesh| points_bounds(&mesh.vertices))
            .unwrap_or((collider.aabb.min, collider.aabb.max)),
    };
    transformed_collider_bounds(bounds, collider.offset, scene.world_matrix(id))
}

fn points_bounds(points: &[Vec3]) -> Option<(Vec3, Vec3)> {
    let (&first, rest) = points.split_first()?;
    if !first.is_finite() {
        return None;
    }
    let mut min = first;
    let mut max = first;
    for point in rest {
        if !point.is_finite() {
            return None;
        }
        min = min.min(*point);
        max = max.max(*point);
    }
    Some((min, max))
}

fn transformed_collider_bounds(
    bounds: (Vec3, Vec3),
    offset: Vec3,
    matrix: glam::Mat4,
) -> Option<(Vec3, Vec3)> {
    let (min, max) = bounds;
    if !min.is_finite()
        || !max.is_finite()
        || !offset.is_finite()
        || min.cmpgt(max).any()
    {
        return None;
    }
    let mut world_min = Vec3::splat(f32::INFINITY);
    let mut world_max = Vec3::splat(f32::NEG_INFINITY);
    for x in [min.x, max.x] {
        for y in [min.y, max.y] {
            for z in [min.z, max.z] {
                let point = matrix.transform_point3(Vec3::new(x, y, z) + offset);
                if !point.is_finite() {
                    return None;
                }
                world_min = world_min.min(point);
                world_max = world_max.max(point);
            }
        }
    }
    Some((world_min, world_max))
}

fn verify_expected_node_state(
    scene: &SceneGraph,
    id: SceneNodeId,
    node: &SceneNode,
    expected: &Value,
) -> Vec<String> {
    let Some(expected) = expected.as_object() else {
        return vec!["expected must be an object.".to_string()];
    };
    let name = presentation_name(id, node);
    let mut failures = Vec::new();
    if let Some(value) = expected.get("primitive") {
        let Some(kind) = value.as_str() else {
            failures.push("expected.primitive must be a string.".to_string());
            return failures;
        };
        let expected_kind = canonical_expected_kind(kind);
        if node_kind(node) != expected_kind.as_str() {
            failures.push(format!(
                "{name} has primitive {}, expected {expected_kind}.",
                node_kind(node)
            ));
        }
    }
    if let Some(transform) = expected.get("transform") {
        let Some(transform) = transform.as_object() else {
            failures.push("expected.transform must be an object.".to_string());
            return failures;
        };
        for (key, actual) in [
            ("position", node.position),
            ("rotation_deg", node.rotation),
            ("scale", node.scale),
        ] {
            if let Some(value) = transform.get(key) {
                match expected_vec3(value) {
                    Some(expected) if vec3_matches(actual, expected) => {}
                    Some(expected) => failures.push(format!(
                        "{name} {key} is [{:.3}, {:.3}, {:.3}], expected [{:.3}, {:.3}, {:.3}].",
                        actual.x, actual.y, actual.z, expected[0], expected[1], expected[2]
                    )),
                    None => failures.push(format!(
                        "expected.transform.{key} must contain 3 finite numbers."
                    )),
                }
            }
        }
    }
    if let Some(value) = expected.get("color_rgba") {
        let channels = value.as_array().and_then(|values| {
            (values.len() == 3 || values.len() == 4).then(|| {
                [
                    values.first().and_then(Value::as_u64),
                    values.get(1).and_then(Value::as_u64),
                    values.get(2).and_then(Value::as_u64),
                    if values.len() == 3 {
                        Some(255)
                    } else {
                        values.get(3).and_then(Value::as_u64)
                    },
                ]
            })
        });
        match channels {
            Some([Some(r), Some(g), Some(b), Some(a)])
                if [r, g, b, a]
                    == [
                        node.color.r as u64,
                        node.color.g as u64,
                        node.color.b as u64,
                        node.color.a as u64,
                    ] => {}
            Some(_) => failures.push(format!(
                "{name} color does not match expected RGBA channels."
            )),
            None => failures
                .push("expected.color_rgba must contain 3 or 4 integer channels.".to_string()),
        }
    }
    if let Some(value) = expected.get("parent") {
        let (expected_parent, unresolved) = match value {
            Value::Null => (None, false),
            Value::String(parent)
                if parent.trim().is_empty()
                    || matches!(
                        parent.trim().to_ascii_lowercase().as_str(),
                        "root" | "scene" | "none" | "null"
                    ) =>
            {
                (None, false)
            }
            Value::String(parent) => {
                let resolved = resolve_target(scene, parent);
                (resolved, resolved.is_none())
            }
            _ => (None, true),
        };
        if !matches!(value, Value::Null | Value::String(_)) {
            failures.push("expected.parent must be a target string or null.".to_string());
        } else if unresolved {
            failures.push("expected.parent target was not found.".to_string());
        } else if node.parent != expected_parent {
            failures.push(format!(
                "{name} parent is {:?}, expected {:?}.",
                node.parent, expected_parent
            ));
        }
    }
    failures
}

fn expected_vec3(value: &Value) -> Option<[f32; 3]> {
    let output = match value {
        Value::Array(values) if values.len() == 3 => [
            values.first()?.as_f64()? as f32,
            values.get(1)?.as_f64()? as f32,
            values.get(2)?.as_f64()? as f32,
        ],
        Value::Object(object) => [
            object.get("x")?.as_f64()? as f32,
            object.get("y")?.as_f64()? as f32,
            object.get("z")?.as_f64()? as f32,
        ],
        _ => return None,
    };
    output
        .iter()
        .all(|value| value.is_finite())
        .then_some(output)
}

fn vec3_matches(actual: Vec3, expected: [f32; 3]) -> bool {
    (actual.x - expected[0]).abs() <= 0.0001
        && (actual.y - expected[1]).abs() <= 0.0001
        && (actual.z - expected[2]).abs() <= 0.0001
}

fn canonical_expected_kind(kind: &str) -> String {
    match kind.trim().to_ascii_lowercase().as_str() {
        "box" | "block" => "cube".to_string(),
        "ball" | "circle" | "uv_sphere" => "sphere".to_string(),
        "floor" | "sprite" | "sprite2d" => "plane".to_string(),
        "group" | "folder" => "group".to_string(),
        "empty" => "empty".to_string(),
        _ => kind.trim().to_ascii_lowercase(),
    }
}
