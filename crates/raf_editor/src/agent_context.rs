//! Compact, native project perception for the embedded Agent.
//!
//! These reads use the already-mounted scene and immutable worker-backed asset
//! catalog. They never crawl the workspace, mutate the document, or depend on
//! a renderer/window type.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use raf_ai::agent_runtime::AgentToolResult;
use raf_core::agent_context::{
    asset_inspect as core_asset_inspect, assets_catalog as core_assets_catalog, display_name,
    display_path, resolve_target as resolve_core_target,
    scene_check_overlaps as core_scene_check_overlaps, scripts_catalog as core_scripts_catalog,
    terrain_context as core_terrain_context, world_bounds, AgentObservationResult,
};
use raf_core::project::{Project, ProjectType};
use raf_core::scene::graph::{Primitive, SceneGraph, SceneNode, SceneNodeId};
use raf_core::{i18n::t, Language};
use serde::Serialize;
use serde_json::Value;

use crate::commands::game::SceneSelectionState;
use crate::script_support::scan_script_catalog;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentProjectSnapshot {
    pub project: Option<SnapshotProject>,
    pub active_session: String,
    pub revision: u64,
    pub scene: SnapshotScene,
    pub assets: SnapshotAssets,
    pub scripts: usize,
    pub terrain: Value,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SnapshotProject {
    pub id: String,
    pub name: String,
    pub project_type: &'static str,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SnapshotScene {
    pub entities: usize,
    pub folders: usize,
    pub reachable: usize,
    pub orphaned: usize,
    pub hidden: usize,
    pub up_axis: &'static str,
    pub units: &'static str,
    pub roots: Vec<SnapshotReference>,
    pub selected: Vec<SnapshotReference>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SnapshotAssets {
    pub imported: usize,
    pub used: usize,
    pub unused: usize,
    pub catalog_pending: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SnapshotReference {
    pub id: usize,
    pub uuid: String,
    pub name: String,
    pub path: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub semantic_role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stable_key: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

pub struct AgentObservationContext<'a> {
    pub scene: &'a SceneGraph,
    pub selection: &'a SceneSelectionState,
    pub project: Option<&'a Project>,
    pub assets: &'a [String],
    pub active_session: &'a str,
    pub revision: u64,
    pub catalog_pending: bool,
    pub catalog_error: Option<&'a str>,
}

impl AgentObservationContext<'_> {
    pub fn snapshot(&self) -> AgentProjectSnapshot {
        let used_assets = used_asset_keys(self.scene);
        let script_paths = script_paths(self.scene, self.assets);
        let live_ids = self.scene.all_live_ids();
        let reachable_ids = reachable_scene_ids(self.scene);
        let mut warnings = Vec::new();
        if self.catalog_pending {
            warnings.push("Asset catalog is refreshing; results may be incomplete.".to_string());
        }
        if let Some(error) = self.catalog_error {
            warnings.push(format!("Asset catalog: {error}"));
        }
        let orphaned_count = live_ids
            .iter()
            .filter(|id| !reachable_ids.contains(id))
            .count();
        if orphaned_count > 0 {
            warnings.push(format!(
                "{orphaned_count} live scene node(s) are not reachable from the scene roots."
            ));
        }
        AgentProjectSnapshot {
            project: self.project.map(|project| SnapshotProject {
                id: project.id.to_string(),
                name: project.name.clone(),
                project_type: project_type_name(project.project_type),
            }),
            active_session: self.active_session.to_string(),
            revision: self.revision,
            scene: SnapshotScene {
                entities: live_ids.len(),
                folders: live_ids
                    .iter()
                    .filter(|id| self.scene.get(**id).is_some_and(|node| node.is_folder))
                    .count(),
                reachable: reachable_ids.len(),
                orphaned: orphaned_count,
                hidden: live_ids
                    .iter()
                    .filter(|id| self.scene.get(**id).is_some_and(|node| !node.visible))
                    .count(),
                up_axis: "y",
                units: "engine_units",
                roots: self
                    .scene
                    .roots()
                    .iter()
                    .filter_map(|id| reference(self.scene, *id))
                    .collect(),
                selected: self
                    .selection
                    .selected_nodes
                    .iter()
                    .filter_map(|id| reference(self.scene, *id))
                    .collect(),
            },
            assets: SnapshotAssets {
                imported: self.assets.len(),
                used: self
                    .assets
                    .iter()
                    .filter(|asset| asset_is_used(asset, &used_assets))
                    .count(),
                unused: self
                    .assets
                    .iter()
                    .filter(|asset| !asset_is_used(asset, &used_assets))
                    .count(),
                catalog_pending: self.catalog_pending,
            },
            scripts: script_paths.len(),
            terrain: self
                .project
                .map(|project| {
                    core_terrain_context(
                        self.scene,
                        Some(project.path.as_path()),
                        &serde_json::json!({}),
                    )
                    .data
                })
                .unwrap_or(Value::Null),
            warnings,
        }
    }

    pub fn execute(&self, name: &str, arguments: &Value) -> Option<AgentToolResult> {
        match name {
            "project_summary" => Some(self.project_summary()),
            "scene_outline" => Some(self.scene_outline(arguments)),
            "scene_digest" => Some(self.scene_digest(arguments)),
            "scene_query" => Some(self.scene_query(arguments)),
            "scene_spatial_map" => Some(self.scene_spatial_map(arguments)),
            "scene_check_overlaps" => Some(self.scene_check_overlaps(arguments)),
            "scene_navigation_audit" => Some(self.scene_navigation_audit(arguments)),
            "scene_design_audit" => Some(self.scene_design_audit(arguments)),
            "scene_inspect" => Some(self.scene_inspect(arguments)),
            "selection_get" => Some(self.selection_get()),
            "assets_catalog" => Some(self.assets_catalog(arguments)),
            "assets_recommend" => Some(self.assets_recommend(arguments)),
            "asset_inspect" => Some(self.asset_inspect(arguments)),
            "scripts_catalog" => Some(self.scripts_catalog(arguments)),
            "terrain_summary" => Some(self.terrain_summary(arguments)),
            "project_health" => Some(self.project_health(arguments)),
            "game_completion_audit" => Some(self.game_completion_audit(arguments)),
            "scene_verify" => Some(self.scene_verify(arguments)),
            "game_validate_layout" => Some(self.validate_layout()),
            _ => None,
        }
    }

    fn project_summary(&self) -> AgentToolResult {
        let snapshot = self.snapshot();
        let summary = if let Some(project) = &snapshot.project {
            format!(
                "{} is open with {} scene entities, {} assets, and {} scripts.",
                project.name, snapshot.scene.entities, snapshot.assets.imported, snapshot.scripts
            )
        } else {
            "No project is currently open.".to_string()
        };
        AgentToolResult::success(
            summary,
            serde_json::to_value(snapshot).unwrap_or(Value::Null),
        )
    }

    fn scene_digest(&self, arguments: &Value) -> AgentToolResult {
        observation_to_tool_result(raf_core::agent_context::scene_digest(
            self.scene,
            self.assets,
            arguments,
            &self.selection.selected_nodes,
        ))
    }

    fn scene_outline(&self, arguments: &Value) -> AgentToolResult {
        observation_to_tool_result(raf_core::agent_context::scene_outline(
            self.scene,
            arguments,
            &self.selection.selected_nodes,
        ))
    }

    fn scene_query(&self, arguments: &Value) -> AgentToolResult {
        // Keep native Agent and CLI/MCP query semantics identical. The old
        // editor-only implementation silently ignored root scoping and did
        // not expose `has_more`, which made large scenes hard to navigate.
        let mut normalized = arguments.clone();
        if let Some(object) = normalized.as_object_mut() {
            if !object.contains_key("selected_only") {
                if let Some(selected) = object.remove("selected") {
                    object.insert("selected_only".to_string(), selected);
                }
            }
        }
        observation_to_tool_result(raf_core::agent_context::scene_query(
            self.scene,
            &normalized,
            &self.selection.selected_nodes,
        ))
    }

    fn scene_spatial_map(&self, arguments: &Value) -> AgentToolResult {
        observation_to_tool_result(raf_core::agent_context::scene_spatial_map(
            self.scene,
            arguments,
            &self.selection.selected_nodes,
        ))
    }

    fn scene_check_overlaps(&self, arguments: &Value) -> AgentToolResult {
        observation_to_tool_result(core_scene_check_overlaps(
            self.scene,
            arguments,
            &self.selection.selected_nodes,
        ))
    }

    fn scene_navigation_audit(&self, arguments: &Value) -> AgentToolResult {
        observation_to_tool_result(raf_core::agent_context::scene_navigation_audit(
            self.scene,
            arguments,
            &self.selection.selected_nodes,
        ))
    }

    fn scene_design_audit(&self, arguments: &Value) -> AgentToolResult {
        observation_to_tool_result(raf_core::agent_context::scene_design_audit(
            self.scene,
            arguments,
            &self.selection.selected_nodes,
        ))
    }

    fn scene_inspect(&self, arguments: &Value) -> AgentToolResult {
        let targets = target_values(arguments);
        let mut unresolved_targets = Vec::new();
        let ids: Vec<SceneNodeId> = if targets.is_empty() {
            self.selection
                .selected_nodes
                .iter()
                .copied()
                .filter(|id| self.scene.is_valid_node(*id))
                .collect()
        } else {
            let mut resolved = Vec::new();
            for target in &targets {
                match resolve_target(self.scene, self.selection, target) {
                    Some(id) => resolved.push(id),
                    None => unresolved_targets.push(target.clone()),
                }
            }
            resolved
        };
        let items = ids
            .iter()
            .copied()
            .filter_map(|id| node_detail(self.scene, id))
            .collect::<Vec<_>>();
        let partial = !ids.is_empty() && !unresolved_targets.is_empty();
        let found = !items.is_empty();
        let mut result = AgentToolResult::success(
            if unresolved_targets.is_empty() {
                format!("Inspected {} scene entities.", items.len())
            } else if partial {
                format!(
                    "Inspected {} scene entities; {} target(s) were not found.",
                    items.len(),
                    unresolved_targets.len()
                )
            } else {
                format!(
                    "None of the {} requested targets were found.",
                    unresolved_targets.len()
                )
            },
            serde_json::json!({
                "status": if partial { "partial" } else if items.is_empty() { "failed" } else { "ok" },
                "items": items,
                "unresolved": unresolved_targets.len(),
                "unresolved_targets": unresolved_targets.clone(),
            }),
        );
        // A partial read is useful evidence, not a total failure. Only a read
        // that resolved nothing is a failed tool call.
        result.ok = found;
        result.partial = partial;
        if !unresolved_targets.is_empty() {
            result.verification = Some(serde_json::json!({
                "status": if partial { "partial" } else { "failed" },
                "reason": "target_not_found",
                "unresolved": unresolved_targets.len(),
            }));
        }
        result.references = ids
            .iter()
            .filter_map(|id| {
                self.scene
                    .get(*id)
                    .map(|node| format!("entity:{}", node.uuid))
            })
            .collect();
        result
    }

    fn selection_get(&self) -> AgentToolResult {
        observation_to_tool_result(raf_core::agent_context::selection_info(
            self.scene,
            &self.selection.selected_nodes,
        ))
    }

    fn assets_catalog(&self, arguments: &Value) -> AgentToolResult {
        observation_to_tool_result(core_assets_catalog(
            self.scene,
            self.assets,
            arguments,
            self.catalog_pending,
            self.catalog_error,
        ))
    }

    fn assets_recommend(&self, arguments: &Value) -> AgentToolResult {
        let metadata = self
            .project
            .map(|p| raf_assets::recommendation::recommendation_metadata(&p.path, self.assets))
            .unwrap_or_default();
        observation_to_tool_result(raf_core::agent_context::assets_recommend_with_metadata(
            self.scene,
            self.assets,
            arguments,
            self.catalog_pending,
            self.catalog_error,
            &metadata,
        ))
    }

    fn asset_inspect(&self, arguments: &Value) -> AgentToolResult {
        observation_to_tool_result(core_asset_inspect(
            self.scene,
            self.assets,
            arguments,
            self.catalog_pending,
            self.catalog_error,
        ))
    }

    fn scripts_catalog(&self, arguments: &Value) -> AgentToolResult {
        observation_to_tool_result(core_scripts_catalog(self.scene, self.assets, arguments))
    }

    fn terrain_summary(&self, arguments: &Value) -> AgentToolResult {
        observation_to_tool_result(core_terrain_context(
            self.scene,
            self.project.map(|project| project.path.as_path()),
            arguments,
        ))
    }

    fn project_health(&self, arguments: &Value) -> AgentToolResult {
        observation_to_tool_result(raf_core::agent_context::project_health_scoped(
            self.scene,
            self.assets,
            arguments,
        ))
    }

    fn scene_verify(&self, arguments: &Value) -> AgentToolResult {
        let core_observation = raf_core::agent_context::scene_verify(
            self.scene,
            arguments,
            &self.selection.selected_nodes,
        );
        let mut result = observation_to_tool_result(core_observation);
        let targets = target_values(arguments);
        let found = if targets.is_empty() {
            self.selection
                .selected_nodes
                .iter()
                .copied()
                .filter(|id| self.scene.is_valid_node(*id))
                .collect::<Vec<_>>()
        } else {
            targets
                .iter()
                .filter_map(|target| resolve_target(self.scene, self.selection, target))
                .collect::<Vec<_>>()
        };
        if let Some(object) = result.data.as_object_mut() {
            object.insert(
                "target_details".to_string(),
                serde_json::json!(found
                    .iter()
                    .filter_map(|id| node_summary(self.scene, *id, true))
                    .collect::<Vec<_>>()),
            );
        }
        result.references = found
            .iter()
            .filter_map(|id| {
                self.scene
                    .get(*id)
                    .map(|node| format!("entity:{}", node.uuid))
            })
            .collect();
        if result.ok {
            result.summary = format!(
                "{} Target state matches the structural verification.",
                result.summary
            );
        }
        result
    }

    fn validate_layout(&self) -> AgentToolResult {
        let invalid = self
            .scene
            .iter()
            .filter(|(_, node)| {
                !node.position.is_finite()
                    || !node.rotation.is_finite()
                    || !node.scale.is_finite()
                    || node.scale.x.abs() < 0.0001
                    || node.scale.y.abs() < 0.0001
                    || node.scale.z.abs() < 0.0001
            })
            .filter_map(|(id, _)| node_summary(self.scene, id, false))
            .collect::<Vec<_>>();
        let passed = invalid.is_empty();
        let mut result = AgentToolResult::success(
            if passed {
                "Layout validation passed.".to_string()
            } else {
                format!(
                    "Layout validation found {} invalid transforms.",
                    invalid.len()
                )
            },
            serde_json::json!({"invalid_transforms": invalid}),
        );
        result.ok = passed;
        result.verification = Some(serde_json::json!({
            "status": if passed { "passed" } else { "failed" },
            "invalid_transforms": invalid.len()
        }));
        result
    }

    /// Evidence-oriented completion audit for game authoring.
    ///
    /// It does not claim that a game is fun or finished. It checks the
    /// objective foundation an Agent must not skip: visible geometry, a
    /// camera, authored lighting state, attached scripts, and gameplay
    /// signals in those scripts.
    pub(crate) fn game_completion_audit(&self, arguments: &Value) -> AgentToolResult {
        let include_scripts = arguments
            .get("include_scripts")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let live = self.scene.all_live_ids();
        let mut renderable = 0usize;
        let mut camera_nodes = 0usize;
        let mut attached_scripts = 0usize;
        let mut attached_script_paths = BTreeSet::new();
        let mut source_asset_entities = 0usize;
        for id in &live {
            let Some(node) = self.scene.get(*id) else {
                continue;
            };
            if !node.is_folder && node.visible && node.primitive != Primitive::Empty {
                renderable += 1;
            }
            if node.game_camera.is_some() {
                camera_nodes += 1;
            }
            if node.source_asset.is_some() {
                source_asset_entities += 1;
            }
            attached_scripts += node.scripts.len();
            for script in &node.scripts {
                attached_script_paths.insert(
                    script
                        .trim()
                        .trim_start_matches('/')
                        .replace('\\', "/"),
                );
            }
        }
        let startup_camera = self
            .project
            .and_then(|project| project.settings.runtime.active_camera)
            .and_then(|uuid| {
                live.iter().copied().find(|id| {
                    self.scene
                        .get(*id)
                        .is_some_and(|node| node.uuid == uuid && node.game_camera.is_some())
                })
            });
        let scripts = self
            .project
            .map(|project| {
                let assets = project.path.join("assets");
                let mut reports = Vec::new();
                for entry in scan_script_catalog(&assets) {
                    let source = std::fs::read_to_string(&entry.absolute_path).unwrap_or_default();
                    // Templates contain commented examples. Only executable
                    // lines count as gameplay evidence.
                    let active = source
                        .lines()
                        .filter(|line| !line.trim_start().starts_with("//"))
                        .collect::<Vec<_>>()
                        .join("\n")
                        .to_ascii_lowercase();
                    let signals = GAMEPLAY_SIGNALS
                        .iter()
                        .copied()
                        .filter(|marker| active.contains(marker))
                        .collect::<Vec<_>>();
                    let attached = attached_script_paths.contains(&entry.relative_path);
                    reports.push(serde_json::json!({
                        "path": entry.relative_path,
                        "attached": attached,
                        "language": entry.language.label(),
                        "has_on_start": entry.has_on_start,
                        "has_on_update": entry.has_on_update,
                        "gameplay_signals": signals,
                    }));
                }
                reports
            })
            .unwrap_or_default();
        // Only scripts attached to live entities prove gameplay intent. A
        // loose script in assets/ must not turn a geometry-only slate into
        // "playable_foundation".
        let gameplay_scripts = scripts
            .iter()
            .filter(|script| {
                script.get("attached").and_then(Value::as_bool) == Some(true)
                    && script
                        .get("gameplay_signals")
                        .and_then(Value::as_array)
                        .is_some_and(|signals| !signals.is_empty())
            })
            .count();
        let environment = self.scene.environment();
        let lighting = serde_json::json!({
            "mode": match environment.mode {
                raf_core::environment::EnvironmentMode::Neutral => "neutral",
                raf_core::environment::EnvironmentMode::Scene => "scene",
            },
            "sun_enabled": environment.sun.enabled,
            "sun_intensity": environment.sun.intensity,
            "shadows_enabled": environment.shadows.enabled,
            "ambient_intensity": environment.ambient_intensity,
        });
        let physics = self
            .project
            .map(|project| project.settings.enable_physics)
            .unwrap_or(false);
        let audio = self
            .project
            .map(|project| project.settings.enable_audio)
            .unwrap_or(false);
        let mut missing = Vec::new();
        if renderable == 0 {
            missing.push("renderable_geometry");
        }
        if startup_camera.is_none() && camera_nodes == 0 {
            missing.push("camera");
        }
        if attached_scripts == 0 {
            missing.push("attached_script");
        } else if gameplay_scripts == 0 {
            missing.push("gameplay_signal");
        }
        let verdict = if renderable == 0 {
            "empty_scene"
        } else if startup_camera.is_none() && camera_nodes == 0 {
            "needs_camera"
        } else if attached_scripts == 0 {
            "geometry_only"
        } else if gameplay_scripts == 0 {
            "scripted_without_gameplay_signals"
        } else {
            "playable_foundation"
        };
        let mut next_actions = Vec::new();
        if renderable == 0 {
            next_actions.push("Create the scene envelope and visible geometry first.");
        }
        if startup_camera.is_none() && camera_nodes == 0 {
            next_actions.push("Add a Camera entity and set it as the startup camera.");
        }
        if attached_scripts == 0 {
            next_actions
                .push("Write a Rhai gameplay script and attach it to the controller entity.");
        } else if gameplay_scripts == 0 {
            next_actions.push(
                "Add input, movement, collision, scoring, or event logic to the attached script.",
            );
        }
        if environment.mode == raf_core::environment::EnvironmentMode::Neutral {
            next_actions.push("If the game needs authored light, set lighting mode to Scene and tune Sun/Sky/Shadows.");
        }
        next_actions.push("Capture at least two angles with viewport_capture, inspect the images, and repair what the images reveal.");
        let passed = missing.is_empty();
        let summary = if passed {
            "Gameplay foundation detected: geometry, camera, and a script with gameplay signals are present. Visual review is still required.".to_string()
        } else {
            format!(
                "Gameplay foundation is incomplete ({}). This is evidence for the next pass, not a finished game.",
                missing.join(", ")
            )
        };
        let mut result = AgentToolResult::success(
            summary,
            serde_json::json!({
                "verdict": verdict,
                "counts": {
                    "live_entities": live.len(),
                    "renderable": renderable,
                    "camera_components": camera_nodes,
                    "attached_scripts": attached_scripts,
                    "attached_script_paths": attached_script_paths.iter().collect::<Vec<_>>(),
                    "scripts_with_gameplay_signals": gameplay_scripts,
                    "imported_assets": self.assets.len(),
                    "entities_with_source_asset": source_asset_entities,
                },
                "startup_camera": startup_camera.and_then(|id| node_summary(self.scene, id, false)).unwrap_or(Value::Null),
                "lighting": lighting,
                "systems": {"physics_enabled": physics, "audio_enabled": audio},
                "scripts_included": include_scripts,
                "scripts": if include_scripts { scripts } else { Vec::new() },
                "missing": missing,
                "next_actions": next_actions,
                "continue_required": !passed,
                "feature_rule": "Call engine.features before reporting that a renderer, script or runtime capability is absent.",
            }),
        );
        result.ok = passed;
        result.verification = Some(serde_json::json!({
            "status": if passed { "foundation_present" } else { "incomplete" },
            "verdict": verdict,
        }));
        result
    }
}

const GAMEPLAY_SIGNALS: &[&str] = &[
    "is_key_pressed",
    "is_key_down",
    "move_by",
    "set_world_position",
    "velocity",
    "jump",
    "score",
    "points",
    "send_event",
    "collision",
    "physics",
    "spawn",
    "health",
    "lives",
    "get_axis",
    "input_axis",
    "set_velocity",
];


fn observation_to_tool_result(observation: AgentObservationResult) -> AgentToolResult {
    let ok = observation.is_success();
    let mut result = AgentToolResult::success(observation.summary, observation.data);
    result.ok = ok;
    result.warnings = observation.warnings;
    result.verification = observation
        .verification
        .and_then(|verification| serde_json::to_value(verification).ok());
    result
}

const AGENTS_CONTRACT_FILE: &str = "AGENTS.md";
const ENGINE_AGENTS_MD: &str = include_str!("../../raf_ai/agent_contract/AGENTS.md");
const ENGINE_SKILLS_INDEX: &str = include_str!("../../raf_ai/agent_contract/skills/index.json");

#[derive(Debug, Clone)]
struct SkillIndexEntry {
    id: String,
    description: String,
    path: String,
    project_types: Vec<String>,
    intents: Vec<String>,
    triggers: Vec<String>,
    priority: i64,
}

fn project_relative(root: &Path, relative: &str) -> Option<std::path::PathBuf> {
    let normalized = relative.trim().replace('\\', "/");
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.contains(':')
        || normalized
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return None;
    }
    Some(root.join(normalized))
}

fn strip_frontmatter(source: &str) -> &str {
    let trimmed = source.trim_start();
    let Some(rest) = trimmed.strip_prefix("---") else {
        return source;
    };
    let Some(end) = rest.find("\n---") else {
        return source;
    };
    rest[end + 4..].trim_start_matches('\n')
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(|item| item.trim().to_string())
                .filter(|item| !item.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn parse_skill_index(source: &str) -> Vec<SkillIndexEntry> {
    let Ok(value) = serde_json::from_str::<Value>(source) else {
        return Vec::new();
    };
    let Some(skills) = value.get("skills").and_then(Value::as_array) else {
        return Vec::new();
    };
    skills
        .iter()
        .filter_map(|skill| {
            let id = skill.get("id")?.as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            Some(SkillIndexEntry {
                id: id.to_string(),
                description: skill
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                path: skill
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                project_types: string_list(skill.get("project_types")),
                intents: string_list(skill.get("intents")),
                triggers: string_list(skill.get("triggers")),
                priority: skill.get("priority").and_then(Value::as_i64).unwrap_or(0),
            })
        })
        .collect()
}

fn builtin_skill_body(id: &str) -> Option<&'static str> {
    match id {
        "raf-model-authoring" => Some(include_str!(
            "../../raf_ai/agent_contract/skills/raf-model-authoring.md"
        )),
        "raf-game-authoring" => Some(include_str!(
            "../../raf_ai/agent_contract/skills/raf-game-authoring.md"
        )),
        "raf-runtime-verify" => Some(include_str!(
            "../../raf_ai/agent_contract/skills/raf-runtime-verify.md"
        )),
        "raf-creative-ui-craftsmanship" => Some(include_str!(
            "../../raf_ai/agent_contract/skills/raf-creative-ui-craftsmanship.md"
        )),
        _ => None,
    }
}

fn skill_match_score(
    entry: &SkillIndexEntry,
    project_type: Option<ProjectType>,
    prompt_lower: &str,
) -> Option<i32> {
    let mut score = 0i32;
    let mut matched = false;
    for trigger in &entry.triggers {
        if prompt_lower.contains(&trigger.to_lowercase()) {
            score += 3;
            matched = true;
        }
    }
    for intent in &entry.intents {
        if prompt_lower.contains(&intent.to_lowercase()) {
            score += 1;
            matched = true;
        }
    }
    if let Some(kind) = project_type {
        let kind = match kind {
            ProjectType::Game => "game",
            ProjectType::Electronics => "electronics",
        };
        if entry
            .project_types
            .iter()
            .any(|value| value == kind || value == "any")
        {
            score += 1;
        }
    }
    if project_type == Some(ProjectType::Game) && entry.id == "raf-game-authoring" {
        score += 2;
        matched = true;
    }
    matched.then_some(score)
}

fn append_contract_section(buffer: &mut String, title: &str, body: &str) {
    if body.trim().is_empty() {
        return;
    }
    // Full contract fidelity: the editor never truncates AGENTS.md or skills.
    buffer.push_str("\n\n");
    buffer.push_str(title);
    buffer.push('\n');
    buffer.push_str(body.trim());
}

fn append_project_contract_file(buffer: &mut String, root: &Path, title: &str) {
    let Some(path) = project_relative(root, AGENTS_CONTRACT_FILE) else {
        return;
    };
    let source = std::fs::read_to_string(&path).unwrap_or_default();
    if !source.is_empty() {
        append_contract_section(buffer, title, &source);
    }
}

/// Builds the contract injected before every native Agent run.
///
/// The built-in engine contract and skills are compiled into the binary; the
/// `.ai` workspace is intentionally not read. A project may add its own
/// `AGENTS.md` and `agent/skills/index.json` with bodies under
/// `agent/skills/`. Every matching skill body is loaded in full; there is no
/// artificial length or count ceiling.
pub fn build_agent_contract(
    root: Option<&Path>,
    project_type: Option<ProjectType>,
    prompt: &str,
) -> String {
    build_agent_contract_with_limit(root, project_type, prompt, None)
}

/// Builds the contract injected before every native Agent run. When max_chars
/// is Some, the caller explicitly opted into the hidden contract-limit
/// setting: the contract is cut to that ceiling with a visible marker instead
/// of silently shrinking. None keeps full fidelity.
pub fn build_agent_contract_with_limit(
    root: Option<&Path>,
    project_type: Option<ProjectType>,
    prompt: &str,
    max_chars: Option<usize>,
) -> String {
    let contract = build_agent_contract_full(root, project_type, prompt);
    match max_chars {
        Some(limit) if contract.chars().count() > limit.max(1) => {
            let limit = limit.max(1);
            let mut truncated: String = contract.chars().take(limit).collect();
            truncated.push_str("\n\n[Contract truncated by the optional project contract limit in settings.]");
            truncated
        }
        _ => contract,
    }
}

fn build_agent_contract_full(
    root: Option<&Path>,
    project_type: Option<ProjectType>,
    prompt: &str,
) -> String {
    let mut contract = String::new();
    append_contract_section(
        &mut contract,
        "## Engine contract (built in)",
        ENGINE_AGENTS_MD,
    );
    if let Some(root) = root {
        append_project_contract_file(&mut contract, root, "## Project contract (AGENTS.md)");
    }
    let project_index = root.and_then(|root| {
        let agent_root = root.join("agent");
        let path = agent_root.join("skills").join("index.json");
        let source = std::fs::read_to_string(&path).unwrap_or_default();
        if source.is_empty() {
            None
        } else {
            Some((agent_root, parse_skill_index(&source)))
        }
    });
    let (skills, project_base) = match project_index {
        Some((base, skills)) if !skills.is_empty() => (skills, Some(base)),
        _ => (parse_skill_index(ENGINE_SKILLS_INDEX), None),
    };
    if skills.is_empty() {
        return contract;
    }
    let mut index = String::new();
    for skill in &skills {
        let description: String = skill.description.clone();
        index.push_str(&format!("- {}: {}\n", skill.id, description));
    }
    append_contract_section(
        &mut contract,
        "## Skill index (all matching skill bodies are included below)",
        &index,
    );
    let prompt_lower = prompt.to_lowercase();
    let mut ranked: Vec<(i32, i64, &SkillIndexEntry)> = skills
        .iter()
        .filter_map(|entry| {
            skill_match_score(entry, project_type, &prompt_lower)
                .map(|score| (score, entry.priority, entry))
        })
        .collect();
    ranked.sort_by(|left, right| right.0.cmp(&left.0).then(right.1.cmp(&left.1)));
    for (_, _, entry) in ranked {
        let title = format!("### Skill: {}", entry.id);
        if let Some(base) = project_base.as_deref() {
            let Some(path) = project_relative(base, &entry.path) else {
                continue;
            };
            let skills_root = base.join("skills");
            if !path.starts_with(&skills_root) {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap_or_default();
            if source.is_empty() {
                continue;
            }
            append_contract_section(&mut contract, &title, strip_frontmatter(&source));
        } else if let Some(body) = builtin_skill_body(&entry.id) {
            append_contract_section(&mut contract, &title, body);
        }
    }
    if contract.is_empty() {
        return contract;
    }
    format!(
        "Read the project contract before acting. All matching skill bodies are included below.{}",
        contract
    )
}

pub fn build_agent_system_prompt(
    _snapshot: &AgentProjectSnapshot,
    mode: &str,
    language: Language,
) -> String {
    format!(
        "{} {} {}",
        t("app.agent_system_prompt", language),
        t("app.agent_design_rules", language),
        t("app.agent_asset_rules", language)
    )
    .replace("{mode}", mode)
}

fn reference(scene: &SceneGraph, id: SceneNodeId) -> Option<SnapshotReference> {
    if !scene.is_valid_node(id) {
        return None;
    }
    let node = scene.get(id)?;
    Some(SnapshotReference {
        id: id.0,
        uuid: node.uuid.to_string(),
        name: presentation_name(id, node),
        path: display_path(scene, id),
        kind: node_kind(node).to_string(),
        semantic_role: node.semantic_role.clone(),
        stable_key: node.stable_key.clone(),
        tags: node.tags.clone(),
    })
}

fn presentation_name(id: SceneNodeId, node: &SceneNode) -> String {
    let cleaned = display_name(&node.name);
    if cleaned.is_empty() {
        format!("Entity_{}", id.0)
    } else {
        cleaned
    }
}

fn node_summary(scene: &SceneGraph, id: SceneNodeId, include_transform: bool) -> Option<Value> {
    if !scene.is_valid_node(id) {
        return None;
    }
    let node = scene.get(id)?;
    let world_position = scene.world_matrix(id).col(3).truncate();
    let half = node.primitive.descriptor().half_extents;
    let mut value = serde_json::json!({
        "id": id.0,
        "uuid": node.uuid,
        "ref": format!("entity:{}", node.uuid),
        "name": presentation_name(id, node),
        "path": display_path(scene, id),
        "kind": node_kind(node),
        "primitive": node.primitive.label(),
        "is_folder": node.is_folder,
        "orphaned": !is_reachable(scene, id),
        "parent_id": node.parent.map(|parent| parent.0),
        "parent_path": node.parent.map(|parent| display_path(scene, parent)),
        "children": node.children.len(),
        "child_names": node
            .children
            .iter()
            .filter_map(|child| {
                scene
                    .get(*child)
                    .map(|node| presentation_name(*child, node))
            })
            .collect::<Vec<_>>(),
        "source_asset": node.source_asset,
        "scripts": node.scripts,
        "semantic_role": node.semantic_role,
        "stable_key": node.stable_key,
        "tags": node.tags,
        "agent_origin": node.agent_origin,
        "color_rgba": [node.color.r, node.color.g, node.color.b, node.color.a],
        "visible": node.visible,
        "locked": node.locked
    });
    value["local_bounds"] = serde_json::json!({
        "min": [-half.x, -half.y, -half.z],
        "max": [half.x, half.y, half.z]
    });
    if let Some((min, max)) = world_bounds(scene, id) {
        value["world_bounds"] = serde_json::json!({
            "min": [min.x, min.y, min.z],
            "max": [max.x, max.y, max.z],
            "size": [max.x - min.x, max.y - min.y, max.z - min.z]
        });
    }
    if include_transform {
        value["transform"] = serde_json::json!({
            "position": [node.position.x, node.position.y, node.position.z],
            "rotation_deg": [node.rotation.x, node.rotation.y, node.rotation.z],
            "scale": [node.scale.x, node.scale.y, node.scale.z],
            "size": node.primitive.dimensions(node.scale).to_array(),
            "world_position": [world_position.x, world_position.y, world_position.z]
        });
    }
    Some(value)
}

fn node_detail(scene: &SceneGraph, id: SceneNodeId) -> Option<Value> {
    let node = scene.get(id)?;
    let mut value = node_summary(scene, id, true)?;
    value["visible"] = Value::Bool(node.visible);
    value["locked"] = Value::Bool(node.locked);
    value["color_rgba"] =
        serde_json::json!([node.color.r, node.color.g, node.color.b, node.color.a]);
    value["variables"] = serde_json::to_value(&node.variables).unwrap_or(Value::Null);
    value["child_ids"] = serde_json::json!(node.children.iter().map(|id| id.0).collect::<Vec<_>>());
    Some(value)
}

fn descendants(scene: &SceneGraph, root: SceneNodeId, max_depth: usize) -> Vec<SceneNodeId> {
    let mut output = Vec::new();
    let mut seen = HashSet::new();
    let mut pending = vec![(root, 0usize)];
    while let Some((id, depth)) = pending.pop() {
        if !scene.is_valid_node(id) || !seen.insert(id) {
            continue;
        }
        output.push(id);
        if depth >= max_depth {
            continue;
        }
        if let Some(node) = scene.get(id) {
            for child in node.children.iter().rev() {
                pending.push((*child, depth + 1));
            }
        }
    }
    output
}

fn reachable_scene_ids(scene: &SceneGraph) -> HashSet<SceneNodeId> {
    scene
        .roots()
        .iter()
        .flat_map(|root| descendants(scene, *root, usize::MAX))
        .collect()
}

fn is_reachable(scene: &SceneGraph, id: SceneNodeId) -> bool {
    if !scene.is_valid_node(id) {
        return false;
    }
    let roots = scene.roots();
    let mut current = Some(id);
    let mut seen = HashSet::new();
    while let Some(current_id) = current {
        if !seen.insert(current_id) || !scene.is_valid_node(current_id) {
            return false;
        }
        let Some(node) = scene.get(current_id) else {
            return false;
        };
        if let Some(parent) = node.parent {
            current = Some(parent);
        } else {
            return roots.contains(&current_id);
        }
    }
    false
}

pub(crate) fn resolve_target(
    scene: &SceneGraph,
    selection: &SceneSelectionState,
    target: &str,
) -> Option<SceneNodeId> {
    let target = target.trim();
    if target.is_empty() {
        return None;
    }
    if target.eq_ignore_ascii_case("selected") {
        return selection
            .selected_node
            .filter(|id| scene.is_valid_node(*id));
    }
    resolve_core_target(scene, target).or_else(|| {
        let normalized = display_name(target).to_ascii_lowercase();
        scene.iter().find_map(|(id, node)| {
            (scene.is_valid_node(id)
                && (node
                    .semantic_role
                    .as_deref()
                    .is_some_and(|role| role.eq_ignore_ascii_case(&normalized))
                    || node
                        .stable_key
                        .as_deref()
                        .is_some_and(|key| key.eq_ignore_ascii_case(&normalized))))
            .then_some(id)
        })
    })
}

fn target_values(arguments: &Value) -> Vec<String> {
    if let Some(targets) = arguments.get("targets").and_then(Value::as_array) {
        return targets
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
    }
    string_value(arguments, "target")
        .map(|target| vec![target.to_string()])
        .unwrap_or_default()
}

fn string_value<'a>(arguments: &'a Value, name: &str) -> Option<&'a str> {
    arguments.get(name).and_then(Value::as_str)
}

fn node_kind(node: &SceneNode) -> &'static str {
    if node.is_folder {
        "group"
    } else {
        match node.primitive {
            raf_core::scene::graph::Primitive::Empty => "empty",
            raf_core::scene::graph::Primitive::Cube => "cube",
            raf_core::scene::graph::Primitive::Sphere => "sphere",
            raf_core::scene::graph::Primitive::Plane => "plane",
            raf_core::scene::graph::Primitive::Cylinder => "cylinder",
            raf_core::scene::graph::Primitive::Capsule => "capsule",
            raf_core::scene::graph::Primitive::Wedge => "wedge",
            raf_core::scene::graph::Primitive::Torus => "torus",
            raf_core::scene::graph::Primitive::Prism => "prism",
            raf_core::scene::graph::Primitive::Sphere2D => "sphere2d",
        }
    }
}

fn project_type_name(project_type: ProjectType) -> &'static str {
    match project_type {
        ProjectType::Game => "game",
        ProjectType::Electronics => "electronics",
    }
}

fn normalize_asset(asset: &str) -> String {
    asset
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_ascii_lowercase()
}

fn used_asset_keys(scene: &SceneGraph) -> BTreeSet<String> {
    scene
        .iter()
        .filter_map(|(_, node)| node.source_asset.as_deref())
        .map(normalize_asset)
        .collect()
}

fn asset_is_used(asset: &str, used: &BTreeSet<String>) -> bool {
    let asset = normalize_asset(asset);
    used.iter()
        .any(|source| source == &asset || source.ends_with(&asset) || asset.ends_with(source))
}

fn script_paths(scene: &SceneGraph, assets: &[String]) -> Vec<String> {
    let mut scripts = BTreeSet::new();
    for asset in assets.iter().filter(|asset| is_script_path(asset)) {
        scripts.insert(asset.clone());
    }
    for (_, node) in scene.iter() {
        scripts.extend(node.scripts.iter().cloned());
    }
    scripts.into_iter().collect()
}

fn is_script_path(path: &str) -> bool {
    matches!(
        path.rsplit('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "rhai" | "lua" | "js" | "ts" | "py"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use raf_core::scene::graph::{NodeColor, Primitive};

    #[test]
    fn snapshot_exposes_names_paths_assets_and_scripts() {
        let mut scene = SceneGraph::new();
        let root = scene.add_root_folder("Store");
        let shelf = scene.add_child_with_primitive(root, "Shelf_Left", Primitive::Cube);
        scene.get_mut(shelf).unwrap().source_asset = Some("assets/shelf.glb".to_string());
        scene
            .get_mut(shelf)
            .unwrap()
            .scripts
            .push("assets/shelf.rhai".to_string());
        let assets = vec![
            "assets/shelf.glb".to_string(),
            "assets/unused.png".to_string(),
        ];
        let selection = SceneSelectionState {
            selected_node: Some(shelf),
            selected_nodes: vec![shelf],
        };
        let context = AgentObservationContext {
            scene: &scene,
            selection: &selection,
            project: None,
            assets: &assets,
            active_session: "Main",
            revision: 7,
            catalog_pending: false,
            catalog_error: None,
        };

        let snapshot = context.snapshot();
        assert_eq!(snapshot.scene.roots[0].name, "Store");
        assert_eq!(snapshot.scene.selected[0].path, "/Store/Shelf_Left");
        assert_eq!(snapshot.assets.used, 1);
        assert_eq!(snapshot.assets.unused, 1);
        assert_eq!(snapshot.scripts, 1);
    }

    #[test]
    fn scene_verify_reports_transform_and_color_mismatches() {
        let mut scene = SceneGraph::new();
        let id = scene.add_root_with_primitive("Shelf", Primitive::Cube);
        let node = scene.get_mut(id).expect("created node");
        node.position = glam::Vec3::new(1.0, 2.0, 3.0);
        node.scale = glam::Vec3::new(2.0, 1.0, 0.5);
        node.color = NodeColor::rgb(20, 30, 40);
        let selection = SceneSelectionState {
            selected_node: Some(id),
            selected_nodes: vec![id],
        };
        let context = AgentObservationContext {
            scene: &scene,
            selection: &selection,
            project: None,
            assets: &[],
            active_session: "Main",
            revision: 4,
            catalog_pending: false,
            catalog_error: None,
        };

        let result = context
            .execute(
                "scene_verify",
                &serde_json::json!({
                    "targets": [id.0.to_string()],
                    "expected_count": 1,
                    "expected": {
                        "primitive": "cube",
                        "transform": {
                            "position": [1.0, 2.0, 3.0],
                            "scale": [2.0, 1.0, 0.5]
                        },
                        "color_rgba": [20, 30, 40]
                    }
                }),
            )
            .expect("scene_verify tool");

        assert!(result.ok);
        assert_eq!(result.verification.unwrap()["status"], "passed");

        let mismatch = context
            .execute(
                "scene_verify",
                &serde_json::json!({
                    "targets": [id.0.to_string()],
                    "expected": {"transform": {"position": [9.0, 2.0, 3.0]}}
                }),
            )
            .expect("scene_verify tool");
        assert!(!mismatch.ok);
        assert_eq!(mismatch.verification.unwrap()["status"], "failed");
    }

    #[test]
    fn game_completion_audit_separates_geometry_from_playable_foundation() {
        let root = std::env::temp_dir().join(format!("raf-game-audit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut project = Project::create("Audit", ProjectType::Game, &root).unwrap();
        let scripts = project.path.join("assets/scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::write(
            scripts.join("player.rhai"),
            "fn on_update(dt) { if is_key_pressed(\"w\") { owner().move_by(0.0, 0.0, dt); } }",
        )
        .unwrap();
        let mut scene = SceneGraph::new();
        let player = scene.add_root_with_primitive("Player", Primitive::Cube);
        let camera = scene.add_root_with_primitive("Camera", Primitive::Empty);
        scene.get_mut(camera).unwrap().game_camera =
            Some(raf_core::runtime_config::GameCamera::default());
        project.settings.runtime.active_camera = Some(scene.get(camera).unwrap().uuid);
        scene
            .get_mut(player)
            .unwrap()
            .scripts
            .push("scripts/player.rhai".to_string());
        let selection = SceneSelectionState::default();
        let context = AgentObservationContext {
            scene: &scene,
            selection: &selection,
            project: Some(&project),
            assets: &["scripts/player.rhai".to_string()],
            active_session: "Main",
            revision: 2,
            catalog_pending: false,
            catalog_error: None,
        };

        let result = context
            .execute("game_completion_audit", &serde_json::json!({}))
            .expect("game completion audit");
        assert!(result.ok, "{}", result.summary);
        assert_eq!(result.data["verdict"], "playable_foundation");
        assert_eq!(result.data["counts"]["attached_scripts"], 1);
        assert_eq!(result.data["counts"]["scripts_with_gameplay_signals"], 1);
        assert_eq!(result.data["scripts_included"], false);
        assert!(result.data["scripts"].as_array().unwrap().is_empty());
        let with_scripts = context
            .execute(
                "game_completion_audit",
                &serde_json::json!({"include_scripts": true}),
            )
            .expect("game completion audit with scripts");
        assert_eq!(with_scripts.data["scripts_included"], true);
        assert_eq!(with_scripts.data["scripts"].as_array().unwrap().len(), 1);

        scene.get_mut(player).unwrap().scripts.clear();
        let context = AgentObservationContext {
            scene: &scene,
            selection: &selection,
            project: Some(&project),
            assets: &["scripts/player.rhai".to_string()],
            active_session: "Main",
            revision: 2,
            catalog_pending: false,
            catalog_error: None,
        };
        let incomplete = context
            .execute("game_completion_audit", &serde_json::json!({}))
            .expect("game completion audit");
        assert!(!incomplete.ok);
        assert_eq!(incomplete.data["verdict"], "geometry_only");

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn snapshot_excludes_soft_removed_scene_slots_from_counts() {
        let mut scene = SceneGraph::new();
        let removed = scene.add_root_with_primitive("Removed", Primitive::Cube);
        scene.add_root_with_primitive("Visible", Primitive::Sphere);
        assert!(scene.remove_node(removed));
        assert_eq!(scene.len(), 2);
        let selection = SceneSelectionState::default();

        let context = AgentObservationContext {
            scene: &scene,
            selection: &selection,
            project: None,
            assets: &[],
            active_session: "Main",
            revision: 1,
            catalog_pending: false,
            catalog_error: None,
        };

        let snapshot = context.snapshot();
        assert_eq!(snapshot.scene.entities, 1);
    }

    #[test]
    fn engine_contract_is_embedded_and_matches_gameplay_skills() {
        let contract = build_agent_contract(
            None,
            Some(ProjectType::Game),
            "probar el gameplay con un input tape",
        );
        assert!(contract.contains("## Engine contract (built in)"));
        assert!(contract.contains("### Skill: raf-game-authoring"));
        assert!(contract.contains("### Skill: raf-runtime-verify"));
        assert!(contract.contains("Keys are held only on the frames that list them"));
        assert!(contract.contains("gameplay"));
        assert!(
            !contract.contains(".ai/"),
            "engine contract must not read .ai"
        );
    }

    #[test]
    fn contract_limit_is_opt_in_and_never_silently_truncates() {
        let full = build_agent_contract(
            None,
            Some(ProjectType::Game),
            "probar el gameplay con un input tape",
        );
        assert_eq!(
            build_agent_contract_with_limit(
                None,
                Some(ProjectType::Game),
                "probar el gameplay con un input tape",
                None
            ),
            full
        );
        let limited = build_agent_contract_with_limit(
            None,
            Some(ProjectType::Game),
            "probar el gameplay con un input tape",
            Some(2_048),
        );
        assert!(limited.chars().count() < full.chars().count());
        assert!(limited.contains("Contract truncated by the optional project contract limit in settings."));
    }

    #[test]
    fn project_contract_replaces_the_skill_index_and_rejects_escapes() {
        let root =
            std::env::temp_dir().join(format!("raf-agent-contract-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("agent/skills")).unwrap();
        std::fs::write(root.join("AGENTS.md"), "Project rule: never invent.").unwrap();
        std::fs::write(
            root.join("agent/skills/index.json"),
            r#"{
                "skills": [
                    {
                        "id": "studio-check",
                        "description": "Project-specific check.",
                        "path": "skills/check.md",
                        "project_types": ["game"],
                        "intents": ["build"],
                        "triggers": ["level"],
                        "priority": 10
                    },
                    {
                        "id": "escape-check",
                        "description": "Must never load.",
                        "path": "../outside.md",
                        "project_types": ["game"],
                        "intents": ["build"],
                        "triggers": ["level"],
                        "priority": 20
                    }
                ]
            }"#,
        )
        .unwrap();
        std::fs::write(
            root.join("agent/skills/check.md"),
            "---\nname: studio-check\n---\n\nProject check body.",
        )
        .unwrap();
        std::fs::write(root.join("outside.md"), "Outside secret body.").unwrap();

        let contract = build_agent_contract(Some(&root), Some(ProjectType::Game), "build a level");

        assert!(contract.contains("Project rule: never invent."));
        assert!(contract.contains("### Skill: studio-check"));
        assert!(contract.contains("Project check body."));
        assert!(!contract.contains("### Skill: raf-game-authoring"));
        assert!(!contract.contains("Outside secret body."));
        let _ = std::fs::remove_dir_all(root);
    }
}
