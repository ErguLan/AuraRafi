//! Deterministic evidence rules for gameplay mutations and runtime captures.
use super::{AgentToolKind, AgentToolResult, ToolExecutionMode};
use serde_json::Value;

/// Maximum number of deterministic evidence demands injected into one run.
pub(super) const MAX_EVIDENCE_GATE_PROMPTS: usize = 2;

/// Model-facing demand injected when a gameplay mutation has no runtime
/// evidence. It names the only two tools that can satisfy the gate.
pub(super) const EVIDENCE_GATE_DEMAND: &str = "Runtime evidence gate: this run changed gameplay state, but the current revision has no accepted runtime evidence. Run runtime_capture with frames >= 2 and an input tape that exercises the requested behavior. Include at least one expect check that observes the desired gameplay outcome (for example a gameplay variable, entity position or camera_ready), not only fixed ticks. Inspect the returned report and PNGs. If a check or capture fails, repair the cause and repeat the scenario, or report the specific blocker.";

/// Evidence observed from one executed tool.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct TurnEvidence {
    pub(super) mutated_gameplay: bool,
    pub(super) runtime_evidence: bool,
    pub(super) runtime_revision: Option<u64>,
    pub(super) runtime_rejected: bool,
    pub(super) runtime_assertions: bool,
}

impl TurnEvidence {
    pub(super) fn from_result(
        name: &str,
        arguments: &Value,
        kind: AgentToolKind,
        mode: ToolExecutionMode,
        result: &AgentToolResult,
    ) -> Self {
        Self {
            mutated_gameplay: tool_mutates_gameplay(name, arguments, kind, mode, result),
            runtime_evidence: tool_reports_runtime_evidence(name, arguments, result),
            runtime_revision: result.data.get("capture_revision").and_then(Value::as_u64),
            runtime_rejected: result
                .data
                .pointer("/assertions/passed")
                .and_then(Value::as_bool)
                == Some(false),
            runtime_assertions: result
                .data
                .pointer("/assertions/passed")
                .and_then(Value::as_bool)
                == Some(true),
        }
    }
}

/// Resolve the command a tool really executes. capabilities_call is the one
/// gateway whose advertised name hides the underlying command, so map it to
/// the exact command it requested before classifying the result.
pub(super) fn effective_tool_target(name: &str, arguments: &Value) -> String {
    let target = if name == "capabilities_call" {
        arguments
            .get("name")
            .or_else(|| arguments.get("command"))
            .and_then(Value::as_str)
            .unwrap_or(name)
    } else {
        name
    };
    target.trim().trim_start_matches('/').to_ascii_lowercase()
}

pub(super) fn has_gameplay_prefix(target: &str) -> bool {
    const PREFIXES: &[&str] = &["scene", "game", "script", "light", "camera", "mesh"];
    PREFIXES.iter().any(|prefix| {
        target.starts_with(*prefix)
            && target[prefix.len()..]
                .chars()
                .next()
                .is_some_and(|separator| separator == '_' || separator == '.')
    })
}

pub(super) fn tool_mutates_gameplay(
    name: &str,
    arguments: &Value,
    kind: AgentToolKind,
    mode: ToolExecutionMode,
    result: &AgentToolResult,
) -> bool {
    if mode != ToolExecutionMode::Apply
        || kind != AgentToolKind::Mutation
        || !result.ok
        || !result.changed
    {
        return false;
    }
    let target = effective_tool_target(name, arguments);
    // Plans, recipes and the world brief are authored documents, not scene or
    // script mutations, even when a write reports a changed file.
    const DOCUMENT_TOOLS: &[&str] = &[
        "scene_program",
        "scene_patch",
        "scene_cancel",
        "scene_recipe",
        "scene_authoring_script",
        "world_brief",
    ];
    let normalized = target.replace('.', "_");
    if DOCUMENT_TOOLS.contains(&normalized.as_str()) {
        return false;
    }
    has_gameplay_prefix(&target)
}

pub(super) fn tool_reports_runtime_evidence(name: &str, arguments: &Value, result: &AgentToolResult) -> bool {
    if !result.ok {
        return false;
    }
    let target = effective_tool_target(name, arguments);
    let target = target.replace('.', "_");
    if !matches!(
        target.as_str(),
        "runtime_capture" | "runtime_control" | "runtime_play" | "runtime_resume" | "runtime_step"
    ) || result.data.get("evidence_current").and_then(Value::as_bool) == Some(false)
        || result
            .data
            .pointer("/assertions/passed")
            .and_then(Value::as_bool)
            == Some(false)
        || result.data.get("camera_ready").and_then(Value::as_bool) == Some(false)
        || result.data.get("fixed_ticks").and_then(Value::as_u64) == Some(0)
    {
        return false;
    }
    if target == "runtime_control" {
        let action = arguments
            .get("action")
            .and_then(Value::as_str)
            .map(|action| action.trim().to_ascii_lowercase());
        if !matches!(action.as_deref(), Some("play") | Some("step")) {
            return false;
        }
    }
    // A simulation report proves tick execution. Image delivery and
    // structured visual review are tracked independently.
    result.data["fixed_ticks"].as_u64().is_some_and(|ticks| ticks > 0)
        && result.data["report_path"].as_str().is_some_and(|path| !path.is_empty())
}

pub(super) fn visual_evidence_from_result(result: &AgentToolResult) -> Vec<crate::chat_media::ChatImage> {
    let Some(items) = result.data.get("visual_evidence").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut images = Vec::new();
    for item in items {
        let Some(file) = item.get("file").and_then(Value::as_str) else {
            continue;
        };
        if !file.ends_with(".png") {
            continue;
        }
        let width = item.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
        let height = item.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
        if images
            .iter()
            .any(|image: &crate::chat_media::ChatImage| image.file == file)
        {
            continue;
        }
        images.push(crate::chat_media::ChatImage {
            file: file.to_string(),
            width,
            height,
        });
        if images.len() >= crate::chat_media::MAX_IMAGES {
            break;
        }
    }
    images
}
