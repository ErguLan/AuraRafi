//! Capability discovery, description and the catalog escape hatch.
//!
//! `capabilities_search` is the tokenized catalog view that returns every match
//! by default with optional cursor/limit pagination;
//! `capabilities_describe` returns one command's schema; `capabilities_call`
//! executes only commands mounted by the in-editor Agent and reports the rest
//! honestly as unavailable.

use raf_ai::agent_runtime::{AgentToolKind, AgentToolResult, ToolExecutionMode};
use raf_core::capabilities::{
    agent_mount, capability_matches_term, search_terms, AgentMount,
};
use raf_core::i18n::t;
use raf_core::project::ProjectType;
use serde_json::Value;

use crate::commands::catalog::CommandDefinition;

use super::intent::catalog_tool_kind;
use super::schemas::{command_to_openai_tool, sanitize_tool_name};
use super::world_build::normalize_scene_arguments;
use super::AgentToolExecutor;

impl AgentToolExecutor<'_> {
    fn capability_route_tool(&self, command_name: &str, mount: AgentMount) -> Option<String> {
        let routed_name = agent_routed_command_name(command_name);
        if let Some((tool, _)) = self
            .routes
            .iter()
            .find(|(_, route)| route.command_name.as_deref() == Some(routed_name))
        {
            return Some(tool.clone());
        }
        if let AgentMount::NativeTool(tool) = mount {
            if self.routes.contains_key(tool) {
                return Some(tool.to_string());
            }
        }
        None
    }

    fn capability_description(&self, command: &CommandDefinition) -> String {
        let translated = t(&command.description_key, self.language);
        if translated == command.description_key {
            String::new()
        } else {
            translated
        }
    }

    fn capability_parameters_for_model(&self, command: &CommandDefinition) -> Vec<Value> {
        command
            .parameters
            .iter()
            .map(|parameter| {
                let description = parameter
                    .description_key
                    .as_deref()
                    .map(|key| t(key, self.language))
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| format!("{} ({})", parameter.name, parameter.kind));
                let mut item = serde_json::json!({
                    "name": parameter.name,
                    "kind": parameter.kind,
                    "required": parameter.required,
                    "description": description,
                });
                if let Some(default) = &parameter.default {
                    item["default"] = Value::String(default.clone());
                }
                item
            })
            .collect()
    }

    fn capability_search_score(
        &self,
        command: &CommandDefinition,
        terms: &[String],
    ) -> usize {
        if terms.is_empty() {
            return 1;
        }
        let description = self.capability_description(command).to_ascii_lowercase();
        let parameter_text = command
            .parameters
            .iter()
            .map(|parameter| {
                format!(
                    "{} {}",
                    parameter.name,
                    parameter
                        .description_key
                        .as_deref()
                        .map(|key| t(key, self.language))
                        .unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        let examples = command
            .examples
            .iter()
            .map(|example| example.to_ascii_lowercase())
            .collect::<Vec<_>>();
        let mut matched = 0usize;
        for term in terms {
            let normalized_term = term.replace('_', ".").replace('-', "_");
            let hit = capability_matches_term(command, term)
                || description.contains(term.as_str())
                || parameter_text.contains(term.as_str())
                || examples.iter().any(|example| example.contains(term.as_str()))
                || command.name.to_ascii_lowercase().contains(&normalized_term);
            if hit {
                matched += 1;
            }
        }
        if matched == 0 {
            return 0;
        }
        let exact_name_bonus = if command.name.to_ascii_lowercase() == terms.join(" ") {
            30
        } else {
            0
        };
        matched * 10 + exact_name_bonus
    }

    fn capability_suggestions(&self, terms: &[String]) -> Vec<String> {
        let project_domain = self.project_project_domain();
        let mut scored: Vec<(usize, String)> = self
            .catalog
            .commands
            .iter()
            .filter(|command| {
                command.domain == "shared"
                    || Some(command.domain.as_str()) == project_domain.as_deref()
            })
            .filter_map(|command| {
                let name = command.name.to_ascii_lowercase();
                let score = terms
                    .iter()
                    .map(|term| {
                        let mut prefix = 0usize;
                        for (left, right) in name.chars().zip(term.chars()) {
                            if left == right {
                                prefix += 1;
                            } else {
                                break;
                            }
                        }
                        let shared = term
                            .chars()
                            .filter(|character| name.contains(*character))
                            .count();
                        prefix * 2 + shared
                    })
                    .sum::<usize>();
                (score > 0).then_some((score, command.name.clone()))
            })
            .collect();
        scored.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
        scored.into_iter().take(4).map(|(_, name)| name).collect()
    }

    fn project_project_domain(&self) -> Option<String> {
        self.project.as_ref().map(|project| {
            match project.project_type {
                ProjectType::Game => "game",
                ProjectType::Electronics => "electronics",
            }
            .to_string()
        })
    }

    pub(super) fn capability_unavailable_result(
        &self,
        command_name: &str,
        reason: &str,
        suggestion: &str,
    ) -> AgentToolResult {
        let message = format!(
            "Capability '{}' is not executable by the in-editor Agent ({}).",
            command_name, reason
        );
        let mut result = AgentToolResult {
            ok: false,
            summary: message.clone(),
            data: serde_json::json!({
                "ok": false,
                "error": {
                    "code": "capability_unavailable",
                    "message": message,
                    "reason": reason,
                    "command": command_name,
                    "suggestion": suggestion,
                }
            }),
            references: Vec::new(),
            changed: false,
            revision: Some(self.ledger.revision()),
            diff: None,
            verification: Some(serde_json::json!({
                "status": "failed",
                "reason": "capability_unavailable"
            })),
            warnings: Vec::new(),
            details: Vec::new(),
            preview: false,
            partial: false,
            artifacts: Vec::new(),
        };
        result.details.push(suggestion.to_string());
        result
    }

    pub(super) fn execute_capabilities_call(
        &mut self,
        call_id: &str,
        arguments: &Value,
        mode: ToolExecutionMode,
    ) -> Result<AgentToolResult, String> {
        let command_name = arguments
            .get("name")
            .or_else(|| arguments.get("command"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| "capabilities_call requires a catalog command name.".to_string())?
            .trim_start_matches('/')
            .to_ascii_lowercase();
        let mut params = arguments
            .get("params")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        if !params.is_object() {
            return Err("capabilities_call.params must be a JSON object.".to_string());
        }
        match command_name.as_str() {
            "help" | "commands" => {
                return Ok(self.execute_capabilities_search(&params, mode));
            }
            "describe" => {
                let target = params
                    .get("command")
                    .or_else(|| params.get("name"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        "describe requires params.command naming a catalog command.".to_string()
                    })?;
                return Ok(self.execute_capabilities_describe(
                    &serde_json::json!({"name": target}),
                    mode,
                ));
            }
            _ => {}
        }
        match command_name.as_str() {
            "project.settings.set" => {
                return self.execute_project_settings_set(&params, mode);
            }
            "assets.delete" | "assets.refresh" => {
                if let Some(object) = params.as_object_mut() {
                    object.insert(
                        "action".to_string(),
                        serde_json::json!(if command_name == "assets.delete" {
                            "delete"
                        } else {
                            "refresh"
                        }),
                    );
                }
                return self.execute_assets_manage(&params, mode);
            }
            "session.create" | "session.rename" | "session.duplicate" | "session.mount_ui" => {
                let action = command_name.trim_start_matches("session.");
                if let Some(object) = params.as_object_mut() {
                    object.insert("action".to_string(), serde_json::json!(action));
                }
                return self.execute_session_manage(&params, mode);
            }
            "runtime.capture" => {
                return self.execute_runtime_capture(call_id, params);
            }
            "runtime.state" => {
                return Ok(self.execute_runtime_state());
            }
            "engine.features" => {
                let query = params
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let features = raf_core::engine_features::inventory_json(
                    query,
                    Some(self.scene.environment()),
                );
                let mut result = AgentToolResult::success(
                    format!(
                        "{} engine feature(s). A missing command is not a missing feature.",
                        features["returned"].as_u64().unwrap_or(0)
                    ),
                    features,
                );
                result.revision = Some(self.ledger.revision());
                return Ok(result);
            }
            "runtime.probe" => {
                return Ok(self.execute_runtime_probe(&params));
            }
            "runtime.play" | "runtime.resume" | "runtime.pause" | "runtime.step"
            | "runtime.stop" => {
                let action = if command_name == "runtime.resume" {
                    "play"
                } else {
                    command_name.trim_start_matches("runtime.")
                };
                if let Some(object) = params.as_object_mut() {
                    object.insert("action".to_string(), serde_json::json!(action));
                }
                return self.execute_runtime_control(call_id, &params, mode);
            }
            _ => {}
        }
        if command_name.starts_with("runtime.") {
            return Err(
                "Unsupported runtime capability. Use runtime.capture, runtime.state, runtime.probe, runtime.play, runtime.resume, runtime.pause, runtime.step or runtime.stop."
                    .to_string(),
            );
        }
        let command = self
            .catalog
            .find(&command_name)
            .ok_or_else(|| {
                format!(
                    "Unknown capability '{command_name}'. Call capabilities_search first; no command was executed."
                )
            })?
            .clone();
        let kind = catalog_tool_kind(&command);
        if kind == AgentToolKind::Mutation && mode == ToolExecutionMode::Inspect {
            return Err(format!(
                "Capability '{command_name}' is unavailable in Inspect mode."
            ));
        }
        // Validate catalog-required fields and apply documented defaults before
        // any executor sees the request. This turns argument guessing into one
        // actionable structured error instead of a deep domain failure.
        let mut missing_required: Vec<String> = Vec::new();
        if let Some(object) = params.as_object_mut() {
            for parameter in &command.parameters {
                let present = object
                    .get(&parameter.name)
                    .is_some_and(|value| !value.is_null());
                if present {
                    continue;
                }
                if let Some(default) = parameter.default.as_deref() {
                    object.insert(
                        parameter.name.clone(),
                        capability_default_value(default, &parameter.kind),
                    );
                } else if parameter.required {
                    missing_required.push(parameter.name.clone());
                }
            }
        }
        if !missing_required.is_empty() {
            let required = command
                .parameters
                .iter()
                .filter(|parameter| parameter.required)
                .map(|parameter| parameter.name.clone())
                .collect::<Vec<_>>();
            let example = command.examples.first().cloned().unwrap_or_default();
            let message = format!(
                "Missing required parameter(s) for {}: {}. Required: {}.",
                command.name,
                missing_required.join(", "),
                required.join(", ")
            );
            return Ok(AgentToolResult {
                ok: false,
                summary: message.clone(),
                data: serde_json::json!({
                    "ok": false,
                    "error": {
                        "code": "missing_required_field",
                        "message": message,
                        "missing": missing_required,
                        "required": required,
                        "example": example,
                        "suggestion": "Call capabilities_describe for the parameter schema, add the missing fields and retry."
                    }
                }),
                references: Vec::new(),
                changed: false,
                revision: Some(self.ledger.revision()),
                diff: None,
                verification: Some(serde_json::json!({
                    "status": "failed",
                    "reason": "missing_required_field"
                })),
                warnings: Vec::new(),
                details: Vec::new(),
                preview: false,
                partial: false,
                artifacts: Vec::new(),
            });
        }
        let mount = agent_mount(&command.name);
        match mount {
            AgentMount::Unavailable(reason) => {
                return Ok(self.capability_unavailable_result(
                    &command.name,
                    reason,
                    "Use an available alternative from capabilities_search; this capability is owned by another host surface.",
                ));
            }
            AgentMount::NativeTool(tool) => {
                if let Some(mut result) = self.observation_context().execute(tool, &params) {
                    result.revision = Some(self.ledger.revision());
                    return Ok(result);
                }
                match tool {
                    "viewport_capture" => return self.execute_viewport_capture(params),
                    "scene_visual_review" => {
                        return self.execute_visual_review(call_id, &params);
                    }
                    "asset_generate_image"
                    | "asset_generate_local_png"
                    | "external_studio_generate"
                    | "external_studio_install"
                    | "external_studio_import_source"
                    | "particles_generate" => {
                        return self.execute_asset_generation(call_id, tool, &params, mode);
                    }
                    _ if tool.starts_with("performance_") => {
                        return self.execute_performance(tool, &params);
                    }
                    "project_settings_set" => {
                        return self.execute_project_settings_set(&params, mode);
                    }
                    _ => {
                        return Ok(self.capability_unavailable_result(
                            &command.name,
                            "native_tool_unavailable",
                            "Call capabilities_search to inspect the current native tools.",
                        ));
                    }
                }
            }
            AgentMount::Special => {
                return Ok(self.capability_unavailable_result(
                    &command.name,
                    "special_adapter_unavailable",
                    "Call capabilities_search to confirm the supported capability names.",
                ));
            }
            AgentMount::Gateway => {}
        }
        if matches!(command.name.as_str(), "game.add" | "game.update") {
            normalize_scene_arguments(&mut params)?;
        }
        let routed_name = agent_routed_command_name(&command.name);
        self.execute_gateway(call_id, routed_name, params, kind, mode)
    }

    pub(super) fn execute_capabilities_describe(
        &self,
        arguments: &Value,
        mode: ToolExecutionMode,
    ) -> AgentToolResult {
        let Some(raw_name) = arguments
            .get("name")
            .or_else(|| arguments.get("command"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            return AgentToolResult {
                ok: false,
                summary: "capabilities_describe requires a catalog command name.".to_string(),
                data: serde_json::json!({
                    "error": {
                        "code": "missing_command_name",
                        "message": "Provide name=<exact catalog command>, for example game.trigger.",
                        "suggestion": "Call capabilities_search first and pass one of the returned command names."
                    }
                }),
                references: Vec::new(),
                changed: false,
                revision: Some(self.ledger.revision()),
                diff: None,
                verification: Some(serde_json::json!({"status": "failed"})),
                warnings: Vec::new(),
                details: Vec::new(),
                preview: false,
                partial: false,
                artifacts: Vec::new(),
            };
        };
        let normalized = raw_name.trim_start_matches('/').to_ascii_lowercase();
        let Some(command) = self.catalog.find(&normalized).cloned() else {
            let terms = search_terms(&normalized);
            let suggestions = self.capability_suggestions(&terms);
            return AgentToolResult {
                ok: false,
                summary: format!(
                    "Unknown capability '{}'. Call capabilities_search for exact catalog names.",
                    raw_name.trim()
                ),
                data: serde_json::json!({
                    "error": {
                        "code": "unknown_capability",
                        "message": format!("Unknown capability '{}'.", raw_name.trim()),
                        "suggestion": "Use capabilities_search to resolve the exact catalog command name."
                    },
                    "suggestions": suggestions,
                }),
                references: Vec::new(),
                changed: false,
                revision: Some(self.ledger.revision()),
                diff: None,
                verification: Some(serde_json::json!({"status": "failed", "reason": "unknown_capability"})),
                warnings: Vec::new(),
                details: Vec::new(),
                preview: false,
                partial: false,
                artifacts: Vec::new(),
            };
        };
        let mount = agent_mount(&command.name);
        let kind = catalog_tool_kind(&command);
        let enabled_tool = self.capability_route_tool(&command.name, mount);
        let execution = if enabled_tool.is_some() {
            "direct_tool"
        } else {
            match mount {
                AgentMount::Unavailable(_) => "unavailable",
                _ if kind == AgentToolKind::Mutation && mode == ToolExecutionMode::Inspect => {
                    "unavailable_in_inspect"
                }
                _ => "capabilities_call",
            }
        };
        let schema_tool = command_to_openai_tool(
            &sanitize_tool_name(&command.name),
            &command,
            self.language,
        );
        let description = self.capability_description(&command);
        let mount_label = match mount {
            AgentMount::Gateway => "gateway",
            AgentMount::NativeTool(_) => "native_tool",
            AgentMount::Special => "special",
            AgentMount::Unavailable(_) => "unavailable",
        };
        let unavailable_reason = match mount {
            AgentMount::Unavailable(reason) => Some(reason),
            _ => None,
        };
        let summary = if description.is_empty() {
            format!("Described {} ({}).", command.name, execution)
        } else {
            format!("Described {}: {}", command.name, description)
        };
        AgentToolResult::success(
            summary,
            serde_json::json!({
                "command": command.name,
                "aliases": command.aliases,
                "domain": command.domain,
                "category": command.category,
                "description": description,
                "kind": match kind {
                    AgentToolKind::Read => "read",
                    AgentToolKind::Mutation => "mutation",
                },
                "risk": command.risk(),
                "irreversible": command.is_irreversible(),
                "examples": command.examples,
                "parameters": self.capability_parameters_for_model(&command),
                "parameter_schema": schema_tool.function.parameters,
                "mount": mount_label,
                "unavailable_reason": unavailable_reason,
                "mounted_in_agent": !matches!(mount, AgentMount::Unavailable(_)),
                "tool": enabled_tool,
                "enabled_in_pack": enabled_tool.is_some(),
                "execution": execution,
                "how_to_call": if enabled_tool.is_some() {
                    "Call the advertised typed tool directly with these parameters."
                } else if execution == "capabilities_call" {
                    "Call capabilities_call with {name: this command, params: <object matching parameter_schema>}."
                } else {
                    "This capability cannot be executed right now in this mode or surface."
                },
            }),
        )
    }

    pub(super) fn execute_capabilities_search(
        &self,
        arguments: &Value,
        mode: ToolExecutionMode,
    ) -> AgentToolResult {
        let query = arguments
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let terms = search_terms(&query);
        let kind_filter = arguments
            .get("kind")
            .and_then(Value::as_str)
            .map(|value| value.trim().to_ascii_lowercase());
        let category_filter = arguments
            .get("category")
            .and_then(Value::as_str)
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty());
        let enabled_only = arguments
            .get("enabled_only")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let cursor = arguments
            .get("cursor")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        let limit = arguments
            .get("limit")
            .and_then(Value::as_u64)
            .filter(|value| *value > 0)
            .map(|value| value.min(usize::MAX as u64) as usize)
            .unwrap_or(usize::MAX);
        let project_domain = self.project_project_domain();

        let mut matches: Vec<(usize, &CommandDefinition, AgentMount, Option<String>)> = self
            .catalog
            .commands
            .iter()
            .filter(|command| {
                command.domain == "shared" || Some(command.domain.as_str()) == project_domain.as_deref()
            })
            .filter(|command| {
                let kind = catalog_tool_kind(command);
                kind_filter.as_deref().is_none_or(|filter| match filter {
                    "read" => kind == AgentToolKind::Read,
                    "mutation" | "write" => kind == AgentToolKind::Mutation,
                    _ => true,
                })
            })
            .filter(|command| {
                category_filter
                    .as_deref()
                    .is_none_or(|filter| command.category.to_ascii_lowercase() == filter)
            })
            .filter_map(|command| {
                let score = self.capability_search_score(command, &terms);
                if !terms.is_empty() && score == 0 {
                    return None;
                }
                let mount = agent_mount(&command.name);
                let tool = self.capability_route_tool(&command.name, mount);
                if enabled_only && tool.is_none() {
                    return None;
                }
                Some((score, command, mount, tool))
            })
            .collect();
        if terms.is_empty() && kind_filter.is_none() && category_filter.is_none() {
            matches.sort_by(|left, right| left.1.name.cmp(&right.1.name));
        } else {
            matches.sort_by(|left, right| {
                right
                    .0
                    .cmp(&left.0)
                    .then_with(|| left.1.name.cmp(&right.1.name))
            });
        }
        let total = matches.len();
        let enabled_count = matches
            .iter()
            .filter(|(_, _, _, tool)| tool.is_some())
            .count();
        let mounted_count = matches
            .iter()
            .filter(|(_, _, mount, _)| !matches!(mount, AgentMount::Unavailable(_)))
            .count();
        let start = cursor.min(total);
        let page_end = start.saturating_add(limit).min(total);
        let items: Vec<Value> = matches[start..page_end]
            .iter()
            .map(|(_, command, mount, tool)| {
                let kind = catalog_tool_kind(command);
                let unavailable = match mount {
                    AgentMount::Unavailable(reason) => Some(*reason),
                    _ => None,
                };
                let execution = if tool.is_some() {
                    "direct_tool"
                } else if unavailable.is_some() {
                    "unavailable"
                } else if kind == AgentToolKind::Mutation && mode == ToolExecutionMode::Inspect {
                    "unavailable_in_inspect"
                } else {
                    "capabilities_call"
                };
                serde_json::json!({
                    "tool": tool,
                    "command": command.name,
                    "aliases": command.aliases,
                    "domain": command.domain,
                    "category": command.category,
                    "description": self.capability_description(command),
                    "kind": match kind {
                        AgentToolKind::Read => "read",
                        AgentToolKind::Mutation => "mutation",
                    },
                    "risk": command.risk(),
                    "irreversible": command.is_irreversible(),
                    "parameters": self.capability_parameters_for_model(command),
                    "examples": command.examples.clone(),
                    "mounted_in_agent": unavailable.is_none(),
                    "unavailable_reason": unavailable,
                    "enabled_in_pack": tool.is_some(),
                    "execution": execution,
                })
            })
            .collect();
        let next_cursor = (page_end < total).then_some(page_end);
        let suggestions = if total == 0 && !terms.is_empty() {
            self.capability_suggestions(&terms)
        } else {
            Vec::new()
        };
        let summary = if total == 0 {
            if suggestions.is_empty() {
                format!(
                    "No capabilities matched '{}'. Try fewer or shorter keywords, or an empty query to list the catalog page by page.",
                    query
                )
            } else {
                format!(
                    "No capabilities matched '{}'. Related names: {}.",
                    query,
                    suggestions.join(", ")
                )
            }
        } else if next_cursor.is_some() {
            format!(
                "Found {} capability(ies); showing {}-{} of {}. {} are exposed as typed tools in this pack. Pass cursor={} for the next page.",
                total,
                start + 1,
                page_end,
                total,
                enabled_count,
                page_end
            )
        } else {
            format!(
                "Found {} capability(ies); {} exposed as typed tools and {} callable through capabilities_call or capabilities_describe.",
                total, enabled_count, mounted_count
            )
        };
        AgentToolResult::success(
            summary,
            serde_json::json!({
                "query": query,
                "terms": terms,
                "items": items,
                "total": total,
                "returned": items.len(),
                "cursor": start,
                "next_cursor": next_cursor,
                "enabled_count": enabled_count,
                "mounted_count": mounted_count,
                "suggestions": suggestions,
                "features": raf_core::engine_features::search(&query)
                    .into_iter()
                    .map(|feature| serde_json::json!({
                        "id": feature.id,
                        "area": feature.area,
                        "status": feature.status.as_str(),
                        "summary": feature.summary,
                    }))
                    .collect::<Vec<_>>(),
                "feature_rule": "A zero command match does not prove the engine feature is missing. Read features before reporting an absent capability.",
                "filters": {
                    "kind": kind_filter,
                    "category": category_filter,
                    "enabled_only": enabled_only,
                },
                "next": "Use capabilities_describe with an exact command name for its full schema, then capabilities_call with params for a capability not exposed as a typed tool. Unavailable commands are never executed by the in-editor Agent.",
            }),
        )
    }
}

/// Route a catalog command name to the command kernel name the editor executor
/// actually dispatches (material block creation has a legacy alias).
fn agent_routed_command_name(name: &str) -> &str {
    match name {
        "material.create_block" | "block.create" => "game.material.create_block",
        other => other,
    }
}

fn capability_default_value(default: &str, kind: &str) -> Value {
    match kind {
        "bool" | "boolean" => Value::Bool(default.trim().eq_ignore_ascii_case("true")),
        "usize" | "i32" | "i64" | "integer" => default
            .trim()
            .parse::<i64>()
            .map(Value::from)
            .unwrap_or_else(|_| Value::String(default.to_string())),
        "f32" | "f64" | "number" => default
            .trim()
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(default.to_string())),
        "json" | "array" | "object" => {
            serde_json::from_str(default).unwrap_or_else(|_| Value::String(default.to_string()))
        }
        _ => Value::String(default.to_string()),
    }
}
