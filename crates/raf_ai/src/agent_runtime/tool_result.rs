//! Provider-neutral Agent tool result and bounded model-facing compaction.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Provider-neutral result returned by every native Agent tool.
///
/// The compact JSON representation is sent back to the model and persisted in
/// chat history. Renderer/debug details stay in `details` and are intentionally
/// omitted when they would only duplicate `data`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentToolResult {
    pub ok: bool,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub data: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<String>,
    #[serde(default)]
    pub changed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<String>,
    #[serde(default)]
    pub preview: bool,
    /// True when some requested targets were resolved and others were not.
    /// Partial evidence is still useful and must not be reported as a total
    /// failure by the Agent, CLI or MCP.
    #[serde(default)]
    pub partial: bool,
    /// Project-scoped visual or file artifacts produced by the tool. The UI and
    /// MCP adapter can render these without re-parsing tool-specific data.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<Value>,
}

impl AgentToolResult {
    pub fn success(summary: impl Into<String>, data: Value) -> Self {
        Self {
            ok: true,
            summary: summary.into(),
            data,
            references: Vec::new(),
            changed: false,
            revision: None,
            diff: None,
            verification: None,
            warnings: Vec::new(),
            details: Vec::new(),
            preview: false,
            partial: false,
            artifacts: Vec::new(),
        }
    }

    /// Full, uncompacted model-facing representation. This is the default
    /// unless the user explicitly enables an optional result budget.
    pub(super) fn full_content(&self) -> String {
        self.encode()
    }

    /// Renders for the model: full fidelity with no local ceiling unless an
    /// optional result budget is configured.
    pub(super) fn render(&self, max_chars: Option<usize>) -> String {
        match max_chars {
            Some(limit) => self.model_content(limit),
            None => self.full_content(),
        }
    }

    pub(super) fn model_content(&self, max_chars: usize) -> String {
        let max_chars = max_chars.max(256);
        // Tier 0: normal projection.
        let normal_data = compact_json_value(self.data.clone(), 6, 64, 2_048);
        let normal = self.projected(normal_data, 6, 6, 8, 4, 2_048, true);
        let encoded = normal.encode();
        if encoded.chars().count() <= max_chars {
            return encoded;
        }

        // Tier 1: paged data is shortened honestly. `returned`, `next_cursor`
        // and `has_more` stay consistent so the model can continue paging
        // from the exact item where the budget stopped.
        let paged_key = paged_array_key(&self.data);
        if let (Some(key), Some(len)) = (
            paged_key,
            paged_key.and_then(|key| {
                self.data
                    .get(key)
                    .and_then(Value::as_array)
                    .map(Vec::len)
            }),
        ) {
            let keeps = paged_keep_candidates(len);
            for slim in [false, true] {
                let (details, warnings, refs, artifacts) = if slim {
                    (2, 4, 4, 2)
                } else {
                    (6, 6, 8, 4)
                };
                for keep in &keeps {
                    for string_cap in [2_048usize, 1_024, 512, 256] {
                        if slim && string_cap > 1_024 {
                            continue;
                        }
                        let (data, page_info) = trim_paged_data(&self.data, key, *keep);
                        let compacted =
                            compact_json_value(data, 8, (*keep).max(8), string_cap);
                        let mut candidate = self.projected(
                            compacted,
                            details,
                            warnings,
                            refs,
                            artifacts,
                            string_cap,
                            true,
                        );
                        candidate.data["truncated"] = Value::Bool(true);
                        if let Some((kept, next_cursor)) = page_info {
                            candidate.summary =
                                budget_summary(&self.summary, kept, next_cursor, max_chars);
                        }
                        let encoded = candidate.encode();
                        if encoded.chars().count() <= max_chars {
                            return encoded;
                        }
                    }
                }
            }
        }

        // Tier 2: compact structured data while keeping every key; only array
        // sizes and long strings shrink. A full data wipe is never used here.
        let levels = [
            (48usize, 2_048usize, 6usize, 6usize, 8usize),
            (32, 1_024, 6, 6, 8),
            (24, 768, 4, 6, 6),
            (16, 512, 4, 4, 6),
            (12, 384, 2, 4, 4),
            (8, 256, 2, 4, 4),
            (6, 192, 2, 3, 4),
            (4, 160, 1, 3, 2),
            (2, 128, 1, 2, 2),
            (1, 96, 0, 2, 2),
        ];
        for (array_cap, string_cap, details, warnings, refs) in levels {
            let mut compacted =
                compact_json_value(self.data.clone(), 8, array_cap, string_cap);
            mark_truncated(&mut compacted);
            let candidate =
                self.projected(compacted, details, warnings, refs, 2, string_cap, true);
            let encoded = candidate.encode();
            if encoded.chars().count() <= max_chars {
                return encoded;
            }
        }

        // Tier 3: keep only the essential structural keys (error, paging,
        // counts, verdict, plan id, first items) but still never a bare marker.
        let mut reduced = essential_data(&self.data, 2, 160);
        mark_truncated(&mut reduced);
        let candidate = self.projected(reduced, 0, 2, 2, 0, 160, false);
        let encoded = candidate.encode();
        if encoded.chars().count() <= max_chars {
            return encoded;
        }

        // Tier 4: absolute minimum that still fits the budget.
        let mut minimal = Self {
            ok: self.ok,
            summary: truncate_chars(self.summary.clone(), 160),
            data: serde_json::json!({"truncated": true, "reason": "result_budget"}),
            references: Vec::new(),
            changed: self.changed,
            revision: self.revision,
            diff: None,
            verification: self.verification.clone(),
            warnings: self
                .warnings
                .iter()
                .take(2)
                .map(|warning| truncate_chars(warning.clone(), 160))
                .collect(),
            details: Vec::new(),
            preview: self.preview,
            partial: self.partial,
            artifacts: Vec::new(),
        };
        let mut encoded = minimal.encode();
        if encoded.chars().count() <= max_chars {
            return encoded;
        }
        minimal.warnings.clear();
        minimal.verification = None;
        minimal.summary = truncate_chars(minimal.summary, max_chars.saturating_sub(120));
        encoded = minimal.encode();
        if encoded.chars().count() <= max_chars {
            return encoded;
        }
        truncate_tool_result(encoded, max_chars)
    }

    fn projected(
        &self,
        data: Value,
        details_cap: usize,
        warnings_cap: usize,
        references_cap: usize,
        artifacts_cap: usize,
        string_cap: usize,
        keep_diff: bool,
    ) -> Self {
        Self {
            ok: self.ok,
            summary: self.summary.clone(),
            data,
            references: self
                .references
                .iter()
                .take(references_cap)
                .cloned()
                .collect(),
            changed: self.changed,
            revision: self.revision,
            diff: if keep_diff {
                self.diff
                    .clone()
                    .map(|diff| compact_json_value(diff, 5, 32, string_cap.min(1_024)))
            } else {
                None
            },
            verification: self
                .verification
                .clone()
                .map(|verification| compact_json_value(verification, 5, 32, string_cap.min(512))),
            warnings: self
                .warnings
                .iter()
                .take(warnings_cap)
                .map(|warning| truncate_chars(warning.clone(), 240))
                .collect(),
            details: self
                .details
                .iter()
                .take(details_cap)
                .map(|detail| truncate_chars(detail.clone(), 240))
                .collect(),
            preview: self.preview,
            partial: self.partial,
            artifacts: self.artifacts.iter().take(artifacts_cap).cloned().collect(),
        }
    }

    fn encode(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|error| {
            format!(
                "{{\"ok\":false,\"summary\":\"Agent tool result serialization failed: {error}\"}}"
            )
        })
    }
}

fn paged_array_key(data: &Value) -> Option<&'static str> {
    let object = data.as_object()?;
    ["items", "functions"]
        .into_iter()
        .find(|key| object.get(*key).and_then(Value::as_array).is_some())
}

fn paged_keep_candidates(len: usize) -> Vec<usize> {
    let mut keeps = Vec::new();
    for keep in [len, 32, 24, 16, 12, 10, 8, 6, 4, 3, 2, 1] {
        if keep > 0 && keep <= len && !keeps.contains(&keep) {
            keeps.push(keep);
        }
    }
    keeps
}

/// Trim a paged array (items or functions) and keep its paging metadata
/// coherent with the shortened array.
fn trim_paged_data(original: &Value, key: &str, keep: usize) -> (Value, Option<(usize, Option<usize>)>) {
    let Some(object) = original.as_object() else {
        return (original.clone(), None);
    };
    let Some(array) = object.get(key).and_then(Value::as_array) else {
        return (original.clone(), None);
    };
    if keep >= array.len() {
        return (original.clone(), None);
    }
    let kept = keep.min(array.len());
    let cursor = object.get("cursor").and_then(Value::as_u64).unwrap_or(0) as usize;
    let total = object
        .get("total")
        .and_then(Value::as_u64)
        .map(|value| value as usize)
        .unwrap_or(array.len());
    let next = cursor.saturating_add(kept);
    let next_cursor = (next < total).then_some(next);
    let mut out = object.clone();
    out.insert(
        key.to_string(),
        Value::Array(array.iter().take(kept).cloned().collect()),
    );
    out.insert("returned".to_string(), Value::from(kept));
    out.insert("next_cursor".to_string(), serde_json::json!(next_cursor));
    out.insert("has_more".to_string(), Value::Bool(next_cursor.is_some()));
    (
        Value::Object(out),
        Some((kept, next_cursor)),
    )
}

fn budget_summary(
    original: &str,
    kept: usize,
    next_cursor: Option<usize>,
    max_chars: usize,
) -> String {
    let suffix = match next_cursor {
        Some(next) => format!(" [budget kept {kept} item(s); continue with cursor={next}]"),
        None => format!(" [budget kept {kept} item(s)]"),
    };
    let limit = max_chars
        .saturating_sub(suffix.chars().count() + 8)
        .max(32);
    format!("{}{}", truncate_chars(original.to_string(), limit), suffix)
}

fn mark_truncated(data: &mut Value) {
    match data {
        Value::Object(object) => {
            object.insert("truncated".to_string(), Value::Bool(true));
        }
        other => {
            let previous = std::mem::replace(other, Value::Null);
            *other = serde_json::json!({"value": previous, "truncated": true});
        }
    }
}

fn essential_data(data: &Value, keep_items: usize, string_cap: usize) -> Value {
    let Some(object) = data.as_object() else {
        return compact_json_value(data.clone(), 4, keep_items.max(1), string_cap);
    };
    let keep_keys = [
        "ok",
        "status",
        "error",
        "command",
        "params",
        "total",
        "returned",
        "cursor",
        "next_cursor",
        "has_more",
        "page_size",
        "counts",
        "components",
        "bounds",
        "verdict",
        "missing",
        "next_actions",
        "goal",
        "plan_id",
        "path",
        "query",
        "scope",
        "identity",
        "detail_hint",
        "hint",
        "valid",
        "found",
    ];
    let mut out = Map::new();
    for key in keep_keys {
        if let Some(value) = object.get(key) {
            out.insert(
                key.to_string(),
                compact_json_value(value.clone(), 5, 12, string_cap.min(512)),
            );
        }
    }
    for key in ["items", "functions", "scripts"] {
        if let Some(values) = object.get(key).and_then(Value::as_array) {
            let mut kept = values
                .iter()
                .take(keep_items)
                .map(|value| compact_json_value(value.clone(), 5, 12, string_cap))
                .collect::<Vec<_>>();
            if values.len() > keep_items {
                kept.push(serde_json::json!({
                    "__truncated__": {"remaining": values.len() - keep_items}
                }));
            }
            out.insert(key.to_string(), Value::Array(kept));
        }
    }
    Value::Object(out)
}

pub(super) fn truncate_tool_result(mut result: String, max_chars: usize) -> String {
    if result.chars().count() <= max_chars {
        return result;
    }

    let truncate_at = result
        .char_indices()
        .nth(max_chars)
        .map(|(index, _)| index)
        .unwrap_or(result.len());
    result.truncate(truncate_at);
    result.push_str("\n[Tool output truncated by the editor budget.]");
    result
}

pub(super) fn truncate_chars(value: String, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        return value;
    }
    let mut truncated = value.chars().take(max_chars).collect::<String>();
    truncated.push_str("...");
    truncated
}

pub(super) fn compact_json_value(value: Value, depth: usize, max_items: usize, max_string: usize) -> Value {
    if depth == 0 {
        return match value {
            Value::Array(values) => serde_json::json!({"count": values.len(), "truncated": true}),
            Value::Object(values) => {
                serde_json::json!({"fields": values.len(), "truncated": true})
            }
            Value::String(value) => Value::String(truncate_chars(value, max_string)),
            other => other,
        };
    }
    match value {
        Value::String(value) => Value::String(truncate_chars(value, max_string)),
        Value::Array(values) => {
            let total = values.len();
            let mut values = values
                .into_iter()
                .take(max_items)
                .map(|value| compact_json_value(value, depth - 1, max_items, max_string))
                .collect::<Vec<_>>();
            if total > max_items {
                values.push(serde_json::json!({
                    "truncated": true,
                    "remaining": total - max_items
                }));
            }
            Value::Array(values)
        }
        Value::Object(values) => {
            let total = values.len();
            let mut object = serde_json::Map::new();
            for (key, value) in values.into_iter().take(max_items) {
                object.insert(
                    key,
                    compact_json_value(value, depth - 1, max_items, max_string),
                );
            }
            if total > max_items {
                object.insert(
                    "__truncated__".to_string(),
                    serde_json::json!({"remaining": total - max_items}),
                );
            }
            Value::Object(object)
        }
        other => other,
    }
}
