//! Self-describing engine capabilities shared by the CLI, MCP and Agent.
//!
//! The JSON catalog remains the single authoring source for editor commands.
//! This module gives headless clients a lightweight, renderer/UI-independent
//! view of that catalog without depending on `raf_editor` or a UI toolkit.

use serde::{Deserialize, Serialize};

const BUILTIN_CATALOG: &str = include_str!("../../../assets/commands/catalog.json");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CapabilityParameter {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub description_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CapabilityDefinition {
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub domain: String,
    pub category: String,
    pub description_key: String,
    #[serde(default)]
    pub parameters: Vec<CapabilityParameter>,
    #[serde(default)]
    pub examples: Vec<String>,
}

impl CapabilityDefinition {
    /// Conservative classification used by external clients before a
    /// project-specific executor is attached.
    pub fn is_read_only(&self) -> bool {
        let name = self.name.as_str();
        name == "help"
            || name == "commands"
            || name == "describe"
            || name == "engine.features"
            || name == "history"
            || name.ends_with(".info")
            || name.ends_with(".list")
            || name.ends_with(".describe")
            || name.contains(".describe_")
            || name.ends_with(".search")
            || name.ends_with(".outline")
            || name.ends_with(".inspect")
            || name.ends_with(".catalog")
            || name.ends_with(".health")
            || name.ends_with(".verify")
            || (name.ends_with(".capture") && name != "prefab.capture")
            || name == "scene.spatial_map"
            || name == "scene.digest"
            || name == "scene.design_audit"
            || name == "scene.navigation_audit"
            || name == "scene.visual_review"
            || name == "game.animation.sample"
            || name == "game.animation.bake"
            || name == "game.animation.retarget"
            || name == "game.plan"
            || name == "world.brief"
            || matches!(
                name,
                "scene.query"
                    | "scene.diff"
                    | "scene.visual_diff"
                    | "scene.overlaps"
                    | "scene.check_overlaps"
                    | "terrain.sample"
                    | "terrain.raycast"
                    | "terrain.brush_preview"
                    | "terrain.region.select"
                    | "terrain.stats"
                    | "terrain.cross_section"
                    | "terrain.sites"
                    | "terrain.map"
                    | "assets.recommend"
                    | "runtime.state"
                    | "runtime.probe"
                    | "ui.document.read"
                    | "terrain.debug"
                    | "script.validate"
                    | "scripts.search"
                    | "asset.image_status"
                    | "asset.job_status"
                    | "project.gameplay_audit"
                    | "pilot.status"
                    | "pilot.stop"
                    | "pilot.confirm"
                    | "pilot.cancel"
                    | "pilot.takeover"
                    | "pilot.release"
            )
            || name == "task.get"
            || name == "task.events"
            || name == "selection.get"
            || name == "performance.stats"
            || name == "performance.benchmark.status"
            || name == "performance.benchmark.compare"
            || name == "workspace.read"
            || name == "workspace.search"
    }

    pub fn risk(&self) -> &'static str {
        if self.is_read_only() {
            "read"
        } else if is_irreversible_command(&self.name) {
            "irreversible"
        } else if matches!(self.name.as_str(), "undo" | "redo" | "transaction.undo") {
            "reversible_write"
        } else {
            "write"
        }
    }

    pub fn is_irreversible(&self) -> bool {
        is_irreversible_command(&self.name)
    }
}

/// How a catalog command is reachable from the in-editor Agent.
///
/// This table is the single capability-level source of truth used by the
/// Agent capability search, describe and call surfaces. The in-editor script
/// runtime still owns the concrete domain dispatch; a Gateway entry means the
/// command is routed by the shared command kernel and must not be advertised
/// when no executor branch can mount it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentMount {
    /// Routed through the shared command gateway.
    Gateway,
    /// Executed by the named native Agent tool handler.
    NativeTool(&'static str),
    /// Handled by a dedicated capability-call adapter.
    Special,
    /// Not executable by the in-editor Agent; carries a stable reason code.
    Unavailable(&'static str),
}

/// Commands whose effect cannot be reverted through scene undo or whose
/// primary effect removes user-owned project data. Active mode still executes
/// them immediately (explicit product decision), but every result is labelled.
pub fn is_irreversible_command(name: &str) -> bool {
    matches!(
        normalize(name).as_str(),
        "assets.delete"
            | "session.remove"
            | "terrain.root.remove"
            | "terrain.pages.clear"
            | "terrain.region.remove"
            | "asset.studio_install"
            | "external_studio_install"
            | "project.close"
    )
}

/// Native observation commands mapped to the typed tool that implements them.
pub fn native_tool_for_catalog(name: &str) -> Option<&'static str> {
    match agent_mount(name) {
        AgentMount::NativeTool(tool) => Some(tool),
        _ => None,
    }
}

pub fn agent_mount(name: &str) -> AgentMount {
    let normalized = normalize(name);
    match normalized.as_str() {
        "project.settings.set" => return AgentMount::NativeTool("project_settings_set"),
        "assets.delete" | "assets.refresh" => return AgentMount::Special,
        "session.create" | "session.rename" | "session.duplicate" | "session.mount_ui" => {
            return AgentMount::Special
        }
        "runtime.capture" | "runtime.state" | "runtime.probe" | "runtime.play"
        | "runtime.resume" | "runtime.pause" | "runtime.step" | "runtime.stop" => {
            return AgentMount::Special
        }
        "help" | "commands" | "describe" | "engine.features" => return AgentMount::Special,
        "ui.document.read" | "ui.document.create" | "ui.document.apply" | "ui.document.undo"
        | "undo" | "redo" => return AgentMount::Gateway,
        _ => {}
    }
    let native = match normalized.as_str() {
        "project.info" => Some("project_summary"),
        "assets.catalog" => Some("assets_catalog"),
        "assets.inspect" => Some("asset_inspect"),
        "assets.recommend" => Some("assets_recommend"),
        "project.health" => Some("project_health"),
        "scene.check_overlaps" => Some("scene_check_overlaps"),
        "scene.design_audit" => Some("scene_design_audit"),
        "scene.diff" => Some("scene_diff"),
        "scene.digest" => Some("scene_digest"),
        "scene.inspect" => Some("scene_inspect"),
        "scene.navigation_audit" => Some("scene_navigation_audit"),
        "scene.outline" => Some("scene_outline"),
        "scene.query" => Some("scene_query"),
        "scene.spatial_map" => Some("scene_spatial_map"),
        "scene.verify" | "game.validate_layout" => Some("scene_verify"),
        "scene.visual_review" => Some("scene_visual_review"),
        "scripts.catalog" => Some("scripts_catalog"),
        "selection.get" => Some("selection_get"),
        "viewport.capture" => Some("viewport_capture"),
        "asset.generate_image" => Some("asset_generate_image"),
        "asset.generate_local_png" => Some("asset_generate_local_png"),
        "asset.studio_generate" => Some("external_studio_generate"),
        "asset.studio_install" => Some("external_studio_install"),
        "asset.import_source" => Some("external_studio_import_source"),
        "particles.generate" => Some("particles_generate"),
        "performance.stats" => Some("performance_stats"),
        "performance.benchmark.start" => Some("performance_benchmark_start"),
        "performance.benchmark.status" => Some("performance_benchmark_status"),
        "performance.benchmark.stop" => Some("performance_benchmark_stop"),
        "performance.benchmark.cancel" => Some("performance_benchmark_cancel"),
        "performance.benchmark.list" => Some("performance_benchmark_list"),
        "performance.benchmark.compare" => Some("performance_benchmark_compare"),
        _ => None,
    };
    if let Some(tool) = native {
        return AgentMount::NativeTool(tool);
    }
    if normalized.starts_with("terrain.")
        || normalized.starts_with("lighting.")
        || normalized.starts_with("game.")
        || normalized.starts_with("billboard.")
        || normalized.starts_with("electronics.")
        || normalized.starts_with("pcb.")
        || normalized.starts_with("script.")
        || normalized.starts_with("behavior.")
        || normalized.starts_with("prefab.")
        || normalized.starts_with("assembly.")
        || normalized.starts_with("world.")
        || normalized.starts_with("particles.")
        || normalized.starts_with("material.")
        || matches!(
            normalized.as_str(),
            "sprite.create" | "scene.visual_diff" | "scene.build" | "scene.reconcile"
                | "scene.repair" | "scene.plan" | "scene.commit" | "scene.cancel"
                | "scene.reparent" | "scene.snap" | "scene.recipe" | "scene.script"
                | "scene.cinematic" | "game.visual_diff"
        )
    {
        return AgentMount::Gateway;
    }
    let reason = match normalized.as_str() {
        "session.list" | "session.open" | "session.remove" => "session_registry_only_in_attached_host",
        "project.save" => "autosave_managed_by_editor",
        "transaction.undo" => "use_scene_undo_or_redo",
        "history" | "clear" => "console_only",
        "ui.performance" => "editor_chrome_only",
        "workspace.read" | "workspace.search" => "workspace_tools_only_in_attached_host",
        "task.list" | "task.get" | "task.events" | "task.cancel" => "task_manager_runtime_only",
        name if name.starts_with("pilot.") => "pilot_bar_only",
        name if name.starts_with("navigation.") => "navigation_only_in_attached_host",
        name if name.starts_with("asset.") => "asset_status_only_in_attached_host",
        name if name.starts_with("runtime.") => "unsupported_runtime_capability",
        _ => "not_mounted_in_editor_agent",
    };
    AgentMount::Unavailable(reason)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CapabilityCatalog {
    pub version: u32,
    pub capabilities: Vec<CapabilityDefinition>,
}

impl CapabilityCatalog {
    pub fn builtin() -> Self {
        let parsed: serde_json::Value = serde_json::from_str(BUILTIN_CATALOG)
            .expect("assets/commands/catalog.json must be valid JSON");
        let version = parsed
            .get("version")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or_default() as u32;
        let capabilities = parsed
            .get("commands")
            .cloned()
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default();
        Self {
            version,
            capabilities,
        }
    }

    pub fn find(&self, name: &str) -> Option<&CapabilityDefinition> {
        let normalized = normalize(name);
        self.capabilities.iter().find(|capability| {
            normalize(&capability.name) == normalized
                || capability
                    .aliases
                    .iter()
                    .any(|alias| normalize(alias) == normalized)
        })
    }

    pub fn search(&self, query: &str) -> Vec<&CapabilityDefinition> {
        let terms = search_terms(query);
        if terms.is_empty() {
            let mut all: Vec<_> = self.capabilities.iter().collect();
            all.sort_by(|left, right| left.name.cmp(&right.name));
            return all;
        }
        let mut scored: Vec<(usize, &CapabilityDefinition)> = self
            .capabilities
            .iter()
            .filter_map(|capability| {
                let matched = terms
                    .iter()
                    .filter(|term| capability_matches_term(capability, term))
                    .count();
                (matched > 0).then_some((matched, capability))
            })
            .collect();
        scored.sort_by(|left, right| {
            right
                .0
                .cmp(&left.0)
                .then_with(|| left.1.name.cmp(&right.1.name))
        });
        scored.into_iter().map(|(_, capability)| capability).collect()
    }

    pub fn for_domain(&self, domain: &str) -> Vec<&CapabilityDefinition> {
        self.capabilities
            .iter()
            .filter(|capability| capability.domain == "shared" || capability.domain == domain)
            .collect()
    }

    pub fn as_json(&self) -> serde_json::Value {
        serde_json::json!({
            "version": self.version,
            "capabilities": self.capabilities.iter().map(|capability| {
                serde_json::json!({
                    "name": capability.name,
                    "aliases": capability.aliases,
                    "domain": capability.domain,
                    "category": capability.category,
                    "description_key": capability.description_key,
                    "parameters": capability.parameters,
                    "examples": capability.examples,
                    "risk": capability.risk(),
                    "read_only": capability.is_read_only(),
                    "irreversible": capability.is_irreversible(),
                })
            }).collect::<Vec<_>>(),
        })
    }
}

fn normalize(value: &str) -> String {
    value
        .trim()
        .trim_start_matches('/')
        .to_ascii_lowercase()
        .replace('-', "_")
}

/// Tokenized search terms: separators split words and common joiners are
/// dropped so natural-language capability queries no longer return zero just
/// because they are not one exact catalog substring.
pub fn search_terms(query: &str) -> Vec<String> {
    const STOP_WORDS: &[&str] = &[
        "a", "an", "and", "any", "are", "can", "de", "del", "el", "en", "for", "how", "i",
        "in", "is", "la", "las", "los", "me", "of", "on", "or", "para", "por", "que", "show",
        "the", "to", "un", "una", "use", "with", "y",
    ];
    query
        .to_ascii_lowercase()
        .split(|character: char| {
            character.is_whitespace()
                || matches!(character, ',' | ';' | ':' | '?' | '!' | '(' | ')' | '/' | '|')
        })
        .map(|term| term.trim_matches(|character: char| !character.is_ascii_alphanumeric() && character != '_' && character != '.'))
        .filter(|term| !term.is_empty() && !STOP_WORDS.contains(term))
        .map(str::to_string)
        .collect()
}

pub fn capability_matches_term(capability: &CapabilityDefinition, term: &str) -> bool {
    let term_dotted = term.replace('_', ".");
    let term_underscored = term.replace('.', "_");
    capability.name.to_ascii_lowercase().contains(term)
        || capability.name.to_ascii_lowercase().contains(&term_dotted)
        || capability.name.to_ascii_lowercase().contains(&term_underscored)
        || capability
            .aliases
            .iter()
            .any(|alias| alias.to_ascii_lowercase().contains(term))
        || capability.domain.to_ascii_lowercase().contains(term)
        || capability.category.to_ascii_lowercase().contains(term)
        || capability
            .description_key
            .to_ascii_lowercase()
            .contains(term)
        || capability.parameters.iter().any(|parameter| {
            parameter.name.to_ascii_lowercase().contains(term)
                || parameter
                    .description_key
                    .as_deref()
                    .is_some_and(|key| key.to_ascii_lowercase().contains(term))
        })
        || capability
            .examples
            .iter()
            .any(|example| example.to_ascii_lowercase().contains(term))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_catalog_is_available_without_editor_or_ui() {
        let catalog = CapabilityCatalog::builtin();
        assert!(catalog.version >= 1);
        assert!(catalog.find("game.add").is_some());
        assert!(catalog.find("/game.add").is_some());
        assert!(catalog.find("game.plan").is_some());
        assert!(catalog.find("game.commit").is_some());
        assert!(catalog.find("scene.digest").is_some());
        assert!(catalog.find("scene.navigation_audit").is_some());
        assert!(catalog.find("scene.visual_review").is_some());
        assert!(catalog.find("world.brief").is_some());
        assert!(catalog.find("terrain.world.create").is_some());
        assert!(catalog.find("terrain.stats").unwrap().is_read_only());
        assert!(catalog.find("terrain.cross_section").unwrap().is_read_only());
        assert!(catalog.find("terrain.sites").unwrap().is_read_only());
        assert!(catalog.find("terrain.map").unwrap().is_read_only());
        assert!(catalog.find("terrain.recipe").is_some());
        assert!(!catalog.find("terrain.recipe").unwrap().is_read_only());
        assert!(catalog.find("game.plan").unwrap().is_read_only());
    }

    #[test]
    fn search_is_stable_and_classifies_risk() {
        let catalog = CapabilityCatalog::builtin();
        let results = catalog.search("scene");
        assert!(!results.is_empty());
        assert!(results.iter().any(|capability| capability.name == "scene.digest"));
        assert!(results.iter().any(|capability| capability.name == "game.describe_scene"));
        assert_eq!(catalog.find("game.describe_scene").unwrap().risk(), "read");
        assert_eq!(catalog.find("game.add").unwrap().risk(), "write");
        assert_eq!(catalog.find("assets.delete").unwrap().risk(), "irreversible");
    }

    #[test]
    fn tokenized_search_finds_multi_word_capability_queries() {
        let catalog = CapabilityCatalog::builtin();
        let results = catalog.search("trigger volume target schema");
        assert!(results.iter().any(|capability| capability.name == "game.trigger"));
        assert!(catalog.search("navigation bake").iter().any(|capability| capability.name == "navigation.bake"));
        assert!(catalog.search("catalog assets").iter().any(|capability| capability.name == "assets.catalog"));
        assert!(catalog.search("nonexistent capability xyz").is_empty());
    }

    #[test]
    fn agent_mount_is_honest_about_native_and_unavailable_capabilities() {
        assert_eq!(agent_mount("game.trigger"), AgentMount::Gateway);
        assert_eq!(agent_mount("world.recipe"), AgentMount::Gateway);
        assert_eq!(agent_mount("assembly.revert"), AgentMount::Gateway);
        assert_eq!(agent_mount("assets.catalog"), AgentMount::NativeTool("assets_catalog"));
        assert_eq!(agent_mount("describe"), AgentMount::Special);
        assert_eq!(agent_mount("ui.document.read"), AgentMount::Gateway);
        assert!(matches!(agent_mount("navigation.bake"), AgentMount::Unavailable(_)));
        assert!(matches!(agent_mount("ui.node.add"), AgentMount::Unavailable(_)));
    }
}
