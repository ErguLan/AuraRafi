//! Pilot world execution: host-side risk, catalog command gateway calls and
//! semantic anchor resolution for the presence layer.

use glam::Vec3;
use raf_ai::agent_runtime::AgentToolResult;
use raf_ai::pilot::PilotRisk;
use raf_core::capabilities::CapabilityDefinition;
use raf_core::project::Project;
use raf_core::scene::{SceneGraph, SceneNodeId};
use raf_core::session::ProjectSession;
use raf_core::{CommandSource, EngineCommandRequest, ExecutionBudget, TransactionLedger};
use serde_json::{json, Value};

use crate::agent_executor::{
    execute_command_request, response_to_tool_result, AgentEditorAction, AgentProjectContext,
};
use crate::commands::catalog::CommandCatalog;
use crate::commands::game::{GameViewportPort, SceneSelectionState};
use crate::electronics_controller::NativeElectronicsEditor;
use crate::pilot_presence::PresenceAnchor;
use crate::scene_history::SceneHistory;

pub struct PilotWorldCtx<'a> {
    pub project: &'a Project,
    pub session: &'a ProjectSession,
    pub scene: &'a mut SceneGraph,
    pub viewport: &'a mut dyn GameViewportPort,
    pub electronics: Option<&'a mut NativeElectronicsEditor>,
    pub ledger: &'a mut TransactionLedger,
    pub history: &'a mut SceneHistory,
    pub catalog: &'a CommandCatalog,
    pub assets: &'a [String],
}

#[derive(Debug, Clone)]
pub struct PilotCommandOutcome {
    pub result: AgentToolResult,
    pub risk: PilotRisk,
    pub scene_changed: bool,
    pub anchor: PresenceAnchor,
    pub anchor_label: String,
    pub caption: String,
    /// World-space camera focus requested by this action, with a radius extent.
    pub camera_world: Option<([f32; 3], f32)>,
}

impl PilotCommandOutcome {
    fn failure(risk: PilotRisk, summary: impl Into<String>, code: &str) -> Self {
        let summary = summary.into();
        let mut result = AgentToolResult::success(summary.clone(), json!({}));
        result.ok = false;
        result.data = json!({"error": {"code": code, "message": summary}});
        Self {
            result,
            risk,
            scene_changed: false,
            anchor: PresenceAnchor::None,
            anchor_label: String::new(),
            caption: String::new(),
            camera_world: None,
        }
    }
}

/// Host-computed risk for a catalog command. Read-only commands are observed
/// automatically; destructive names always hold; scene/lighting/billboard
/// edits are reversible; everything else is a broad edit controlled by the
/// review policy.
pub fn classify_command_risk(definition: &CapabilityDefinition, raw_name: &str) -> PilotRisk {
    let name = raw_name.trim().trim_start_matches('/').to_ascii_lowercase();
    if definition.is_read_only() {
        return PilotRisk::Observe;
    }
    let destructive = [
        ".delete",
        ".remove",
        ".clear",
        ".destroy",
        ".purge",
        ".overwrite",
        ".discard",
        ".revert",
    ]
    .iter()
    .any(|token| name.contains(token));
    if destructive {
        return PilotRisk::Destructive;
    }
    if name == "game.batch" {
        return PilotRisk::Broad;
    }
    if name.starts_with("game.")
        || name.starts_with("lighting.")
        || name.starts_with("billboard.")
        || name.starts_with("inventory.")
        || matches!(
            name.as_str(),
            "game.delete" | "undo" | "redo" | "transaction.undo"
        )
    {
        return PilotRisk::Reversible;
    }
    PilotRisk::Broad
}

pub fn resolve_entity_target(scene: &SceneGraph, raw: &str) -> Option<SceneNodeId> {
    let target = raw.trim().trim_start_matches('#');
    if target.is_empty() {
        return None;
    }
    if let Ok(id) = target.parse::<usize>() {
        let id = SceneNodeId(id);
        if scene.get(id).is_some() {
            return Some(id);
        }
    }
    if let Some((name_part, id_part)) = target.rsplit_once('#') {
        if let Ok(id) = id_part.trim().parse::<usize>() {
            let id = SceneNodeId(id);
            if scene.get(id).is_some() {
                return Some(id);
            }
        }
        if let Some(id) = resolve_entity_target(scene, name_part) {
            return Some(id);
        }
    }
    let lower = target.to_ascii_lowercase();
    let mut named = None;
    let mut by_uuid = None;
    for (id, node) in scene.iter() {
        if node.uuid.to_string().eq_ignore_ascii_case(target) {
            by_uuid = Some(id);
            break;
        }
        if named.is_none() && node.name.eq_ignore_ascii_case(target) {
            named = Some(id);
        } else if named.is_none() && node.name.to_ascii_lowercase() == lower {
            named = Some(id);
        }
    }
    by_uuid.or(named)
}

pub fn entity_world_center_extent(scene: &SceneGraph, id: SceneNodeId) -> Option<(Vec3, f32)> {
    if scene.get(id).is_none() {
        return None;
    }
    if let Some((min, max)) = raf_core::scene::geometry::node_geometry_bounds(scene, id) {
        let size = (max - min).max(Vec3::splat(0.0001));
        return Some(((min + max) * 0.5, size.length() * 0.5));
    }
    let matrix = scene.world_matrix(id);
    let extent = matrix
        .x_axis
        .truncate()
        .length()
        .max(matrix.y_axis.truncate().length())
        .max(matrix.z_axis.truncate().length())
        .max(0.2);
    Some((matrix.col(3).truncate(), extent))
}

fn target_hint_from_arguments(arguments: &Value) -> Option<String> {
    for key in ["target", "entity", "node", "name", "id"] {
        if let Some(value) = arguments.get(key) {
            if let Some(text) = value.as_str() {
                if !text.trim().is_empty() {
                    return Some(text.trim().to_string());
                }
            } else if let Some(number) = value.as_u64() {
                return Some(number.to_string());
            }
        }
    }
    None
}

fn target_from_result_data(data: &Value) -> Option<String> {
    if let Some(object) = data.as_object() {
        for key in ["entity", "entity_id", "id", "target", "node", "uuid"] {
            if let Some(value) = object.get(key) {
                if let Some(text) = value.as_str() {
                    if !text.trim().is_empty() {
                        return Some(text.trim().to_string());
                    }
                } else if let Some(number) = value.as_u64() {
                    return Some(number.to_string());
                }
            }
        }
    }
    None
}

/// Executes one catalog command through the shared gateway. Read-only
/// commands are rejected here because Pilot receives world observations in
/// its context instead of spending a tool round-trip on inspection commands.
pub fn execute_pilot_command(
    world: &mut PilotWorldCtx<'_>,
    call_id: &str,
    requested_name: Option<&str>,
    params_value: Option<&Value>,
    argument_error: Option<&str>,
    allow_read_only: bool,
) -> PilotCommandOutcome {
    let raw_name = requested_name.unwrap_or("").trim().trim_start_matches('/').to_ascii_lowercase();
    let Some(definition) = world.catalog.find(&raw_name).cloned() else {
        return PilotCommandOutcome::failure(
            PilotRisk::Observe,
            format!("Unknown catalog command '{}'. Use exact catalog names from the hints; no action was executed.", raw_name),
            "unknown_command",
        );
    };
    let risk = classify_command_risk(&definition, &raw_name);
    if let Some(error) = argument_error {
        return PilotCommandOutcome::failure(risk, error.to_string(), "invalid_tool_arguments");
    }
    let Some(params_value) = params_value else {
        return PilotCommandOutcome::failure(
            risk,
            "pilot_command requires params as a JSON object. No action was executed.",
            "missing_parameters",
        );
    };
    if !params_value.is_object() {
        return PilotCommandOutcome::failure(
            risk,
            "pilot_command.params must be a JSON object, not an array or scalar. Compare the catalog parameter names and retry.",
            "invalid_parameters",
        );
    }
    if definition.is_read_only() && !allow_read_only {
        return PilotCommandOutcome::failure(
            risk,
            format!(
                "Command '{}' is read-only and is not executed by pilot_command. Use pilot_query for read-only inspection or the [Pilot observation] supplied in context.",
                definition.name
            ),
            "read_only_observation",
        );
    }
    if !definition.is_read_only() && allow_read_only {
        return PilotCommandOutcome::failure(
            risk,
            format!(
                "Command '{}' mutates the project and is rejected by pilot_query. Use pilot_command and follow the permission profile.",
                definition.name
            ),
            "query_not_read_only",
        );
    }
    if allow_read_only {
        if let Some(result) = execute_editor_observation(world, &definition.name, params_value) {
            return PilotCommandOutcome {
                result,
                risk,
                scene_changed: false,
                anchor: PresenceAnchor::None,
                anchor_label: String::new(),
                caption: definition.name.clone(),
                camera_world: None,
            };
        }
    }
    let params = params_value.clone();
    let pre_target_text = target_hint_from_arguments(&params);
    let pre_entity = pre_target_text
        .as_deref()
        .and_then(|text| resolve_entity_target(world.scene, text));
    let pre_center = pre_entity.and_then(|id| entity_world_center_extent(world.scene, id));

    let _project_root = crate::commands::game::bind_project_root(Some(world.project.path.clone()));
    let selected_before = world.viewport.selected_ids();
    let mut selection = SceneSelectionState {
        selected_node: selected_before.first().copied(),
        selected_nodes: selected_before,
    };
    let before_scene = world.scene.clone();
    let mut editor_actions = Vec::new();
    let project_context = AgentProjectContext::from_project(Some(world.project));
    let mut request = EngineCommandRequest::new(definition.name.clone(), params.clone(), CommandSource::Agent);
    request.session = Some(world.session.id.0.to_string());
    request.confirm = true;
    request.dry_run = false;
    request.expected_revision = Some(world.ledger.revision());
    request.idempotency_key = Some(call_id.to_string());
    request.budget = Some(ExecutionBudget {
        max_tool_calls: None,
        max_milliseconds: None,
        max_scene_operations: Some(128),
        max_scene_entities: Some(2_048),
        max_result_bytes: None,
        profile: Some("pilot-stream".to_string()),
    });
    let response = execute_command_request(
        &mut *world.scene,
        &mut selection,
        &mut *world.viewport,
        world.electronics.as_deref_mut(),
        project_context.as_ref(),
        &mut editor_actions,
        &mut *world.ledger,
        request,
    );
    world.viewport.set_selected_ids(selection.selected_nodes.clone());
    let changed = response.ok && response.changed;
    let diff = response.diff.clone();
    let revision = response.revision;
    let data = response.data.clone();
    let transaction_id = response.transaction_id.clone();
    if let (Some(transaction_id), Some(diff)) = (transaction_id, diff.as_ref()) {
        world.ledger.attach_diff(transaction_id, diff.clone());
    }
    if changed {
        let _ = world.history.record_if_changed(before_scene, world.scene);
        world
            .ledger
            .observe_document(crate::scene_history::scene_fingerprint(world.scene));
    }
    let mut actions_changed = false;
    for action in editor_actions.drain(..) {
        actions_changed |= match action {
            AgentEditorAction::Undo => world.history.undo(world.scene),
            AgentEditorAction::Redo => world.history.redo(world.scene),
            AgentEditorAction::RefreshAssets => false,
            AgentEditorAction::CreateParticleSystem { asset } => {
                let before = world.scene.clone();
                let name = std::path::Path::new(&asset)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .filter(|stem| !stem.is_empty())
                    .map(|stem| format!("Particles {stem}"))
                    .unwrap_or_else(|| "Particles".to_string());
                let id = world.scene.add_root(&name);
                if let Some(node) = world.scene.get_mut(id) {
                    node.particle_system = Some(raf_core::scene::ParticleSystemComponent::new(&asset));
                }
                world.history.record_if_changed(before, world.scene)
            }
        };
    }
    let scene_changed = changed || actions_changed;
    let mut result = response_to_tool_result(response, false, diff);
    if scene_changed {
        result.changed = true;
        result.revision = Some(world.ledger.revision());
        if result.ok {
            result.verification = Some(json!({
                "status": "passed",
                "revision": world.ledger.revision(),
                "scene_changed": true,
                "scene_entities": world.scene.all_live_ids().len()
            }));
        }
    } else {
        result.changed = false;
    }
    if !result.ok {
        result.data["error"] = json!({
            "code": "command_failed",
            "message": result.summary,
            "command": definition.name,
        });
    }
    result.revision = Some(revision.max(world.ledger.revision()));

    let post_target = target_from_result_data(&data)
        .or_else(|| pre_target_text.clone());
    let post_entity = post_target
        .as_deref()
        .and_then(|text| resolve_entity_target(world.scene, text))
        .or_else(|| {
            if scene_changed && definition.name.starts_with("game.") {
                world.viewport.selected_ids().first().copied()
            } else {
                None
            }
        });
    let (anchor, anchor_label, camera_world) = if let Some(id) = post_entity {
        let label = world
            .scene
            .get(id)
            .map(|node| node.name.clone())
            .unwrap_or_default();
        let camera = entity_world_center_extent(world.scene, id).map(|(center, extent)| ([center.x, center.y, center.z], extent));
        (PresenceAnchor::Entity(id), label, camera)
    } else if definition.name.starts_with("lighting.") {
        (
            PresenceAnchor::Viewport { x: 0.5, y: 0.12 },
            "Environment".to_string(),
            None,
        )
    } else {
        let camera = if scene_changed {
            pre_center.map(|(center, extent)| ([center.x, center.y, center.z], extent))
        } else {
            None
        };
        let anchor = pre_center
            .map(|(center, _)| PresenceAnchor::World([center.x, center.y, center.z]))
            .unwrap_or(PresenceAnchor::None);
        let label = pre_target_text.clone().unwrap_or_default();
        (anchor, label, camera)
    };
    let caption = if anchor_label.is_empty() {
        definition.name.clone()
    } else {
        format!("{} · {}", definition.name, anchor_label)
    };
    PilotCommandOutcome {
        result,
        risk,
        scene_changed,
        anchor,
        anchor_label,
        caption,
        camera_world,
    }
}

/// Routes read-only scene, asset, script and project inspections that are
/// native editor observations instead of game gateway commands. Pilot shares
/// these semantics with the embedded Agent and attached CLI.
fn execute_editor_observation(
    world: &PilotWorldCtx<'_>,
    name: &str,
    params: &Value,
) -> Option<AgentToolResult> {
    let method = match name {
        "scene.outline" => "scene_outline",
        "scene.digest" => "scene_digest",
        "scene.query" => "scene_query",
        "scene.spatial_map" | "scene.spatial" => "scene_spatial_map",
        "scene.check_overlaps" | "scene.overlaps" => "scene_check_overlaps",
        "scene.navigation_audit" => "scene_navigation_audit",
        "scene.design_audit" | "scene.layout_audit" | "scene.design_check" => "scene_design_audit",
        "scene.inspect" => "scene_inspect",
        "selection.get" => "selection_get",
        "assets.catalog" | "assets.search" => "assets_catalog",
        "assets.recommend" => "assets_recommend",
        "assets.inspect" | "asset.inspect" => "asset_inspect",
        "scripts.catalog" | "scripts.search" => "scripts_catalog",
        "project.health" => "project_health",
        "project.info" => "project_summary",
        "scene.verify" | "game.validate_layout" => "scene_verify",
        "project.gameplay_audit" | "game.completion_audit" => "game_completion_audit",
        _ => return None,
    };
    let selected = world.viewport.selected_ids();
    let selection = SceneSelectionState {
        selected_node: selected.first().copied(),
        selected_nodes: selected,
    };
    let active_session = world.session.id.0.to_string();
    let observation = crate::agent_context::AgentObservationContext {
        scene: &*world.scene,
        selection: &selection,
        project: Some(world.project),
        assets: world.assets,
        active_session: &active_session,
        revision: world.ledger.revision(),
        catalog_pending: false,
        catalog_error: None,
    };
    let mut result = observation.execute(method, params)?;
    result.changed = false;
    result.revision = Some(world.ledger.revision());
    Some(result)
}

/// Short caption used by Guide annotations and presence labels.
pub fn short_caption(value: &str, max_chars: usize) -> String {
    let trimmed = value.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out = trimmed.chars().take(max_chars.saturating_sub(1)).collect::<String>();
    out.push('\u{2026}');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn definition(name: &str) -> CapabilityDefinition {
        CapabilityDefinition {
            name: name.to_string(),
            aliases: Vec::new(),
            domain: "game".to_string(),
            category: "test".to_string(),
            description_key: String::new(),
            parameters: Vec::new(),
            examples: Vec::new(),
        }
    }

    #[test]
    fn risk_classification_keeps_broad_and_destructive_commands_gated() {
        assert_eq!(
            classify_command_risk(&definition("scene.digest"), "scene.digest"),
            PilotRisk::Observe
        );
        assert_eq!(
            classify_command_risk(&definition("game.add"), "game.add"),
            PilotRisk::Reversible
        );
        assert_eq!(
            classify_command_risk(&definition("lighting.set"), "lighting.set"),
            PilotRisk::Reversible
        );
        assert_eq!(
            classify_command_risk(&definition("script.write"), "script.write"),
            PilotRisk::Broad
        );
        assert_eq!(
            classify_command_risk(&definition("game.delete"), "game.delete"),
            PilotRisk::Destructive
        );
    }
}
