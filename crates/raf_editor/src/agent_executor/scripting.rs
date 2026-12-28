//! Rhai script, behavior, and prefab authoring and validation routing.

use std::path::Path;

use raf_ai::agent_runtime::AgentToolKind;
use raf_ai::provider::AgentMode;
use raf_core::scene::SceneGraph;
use raf_core::Language;

use crate::commands::catalog::CommandCatalog;
use crate::commands::output::CommandOutput;
use crate::commands::parser::ParsedCommand;
use crate::commands::script::{self, ScriptCommandContext};

use super::AgentToolPack;

/// Script, behavior, prefab and assembly commands routed by the in-editor
/// Agent gateway. Keep this predicate aligned with [`execute`] and [`preview`].
pub(super) fn supports(name: &str) -> bool {
    name == "script.api.catalog"
        || name.starts_with("script.")
        || name.starts_with("behavior.")
        || name.starts_with("prefab.")
        || name.starts_with("assembly.")
}

const DEFAULT_API_CATALOG_LIMIT: usize = 0;

pub(super) fn execute(
    command: &ParsedCommand,
    scene: &mut SceneGraph,
    assets_root: Option<&Path>,
) -> Option<CommandOutput> {
    if !supports(&command.name) {
        return None;
    }
    if command.name == "script.api.catalog" {
        let host = command.arg("host");
        if let Some(raw_host) = host {
            let normalized = raw_host.trim().to_ascii_lowercase();
            if !normalized.is_empty()
                && !raf_script::api_catalog::VALID_HOSTS.contains(&normalized.as_str())
            {
                return Some(CommandOutput::error(
                    "Rhai API catalog",
                    format!(
                        "Unknown host '{}'. Valid host values are play and script.run. Omit host to search both.",
                        raw_host.trim()
                    ),
                ));
            }
        }
        let cursor = command
            .arg("cursor")
            .and_then(|value| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        let limit = command
            .arg("limit")
            .and_then(|value| value.trim().parse::<usize>().ok())
            .unwrap_or(DEFAULT_API_CATALOG_LIMIT);
        let catalog = raf_script::api_catalog::search_page(
            command.arg("query"),
            command.arg("domain"),
            host,
            cursor,
            limit,
        );
        let total = catalog["total"].as_u64().unwrap_or_default();
        let returned = catalog["returned"].as_u64().unwrap_or_default();
        let mut lines = vec![format!(
            "{returned} of {total} Rhai API entries returned."
        )];
        if cursor > 0 {
            lines.push(format!("cursor: {cursor}"));
        }
        if let Some(next) = catalog["next_cursor"].as_u64() {
            lines.push(format!("next_cursor: {next}"));
        }
        Some(CommandOutput::info("Rhai API catalog", lines, catalog))
    } else if command.name.starts_with("behavior.")
        || command.name.starts_with("prefab.")
        || command.name.starts_with("assembly.")
    {
        let mut context = ScriptCommandContext {
            scene,
            assets_root,
            editor_view: None,
        };
        Some(crate::commands::behavior::execute(
            command,
            &mut context,
            false,
        ))
    } else {
        let mut context = ScriptCommandContext {
            scene,
            assets_root,
            editor_view: None,
        };
        Some(script::execute(&command.name, command, &mut context))
    }
}

pub(super) fn preview(
    command: &ParsedCommand,
    scene: &SceneGraph,
    assets_root: Option<&Path>,
) -> Option<CommandOutput> {
    if command.name == "script.api.catalog" {
        return execute(command, &mut scene.clone(), assets_root);
    }
    if command.name.starts_with("behavior.")
        || command.name.starts_with("prefab.")
        || command.name.starts_with("assembly.")
    {
        let mut scene = (*scene).clone();
        let mut context = ScriptCommandContext {
            scene: &mut scene,
            assets_root,
            editor_view: None,
        };
        return Some(crate::commands::behavior::execute(
            command,
            &mut context,
            true,
        ));
    }
    if command.name == "script.write" {
        return Some(crate::commands::script::preview_write(command));
    }
    None
}

pub(super) fn add_game_scripting_tools(
    pack: &mut AgentToolPack,
    catalog: &CommandCatalog,
    language: Language,
    mode: AgentMode,
) {
    for name in [
        "script.create",
        "script.write",
        "script.attach",
        "script.detach",
        "script.validate",
        "script.run",
        "script.api.catalog",
        "behavior.attach",
        "behavior.detach",
        "behavior.parameter",
        "prefab.capture",
        "prefab.instantiate",
        "assembly.revert",
        "assembly.update",
        "assembly.make_unique",
    ] {
        if let Some(command) = catalog.find(name) {
            let kind = if matches!(
                name,
                "script.validate" | "script.run" | "script.api.catalog"
            ) {
                AgentToolKind::Read
            } else {
                AgentToolKind::Mutation
            };
            if kind == AgentToolKind::Read || mode != AgentMode::Inspect {
                pack.push_catalog(command, language, kind);
            }
        }
    }
}
