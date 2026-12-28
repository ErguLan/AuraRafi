//! Detection of provider tool calls serialized as plain assistant text.
//!
//! Some OpenAI-compatible models emit XML/JSON tool-call envelopes or vendor
//! markers inside `content` instead of the structured `tool_calls` field. The
//! harness never executes those as tools; it records the anomaly so the user
//! and the diagnostics panel can distinguish provider output from a real
//! completion, and gives the model one bounded corrective retry.

use crate::openai_client::OpenAiTool;

/// Strong vendor or protocol markers that indicate an unparsed tool-call
/// envelope. They are specific enough not to occur in normal prose.
const STRONG_MARKERS: &[&str] = &[
    "<]minimax[>",
    "<minimax",
    "</minimax",
    "<tool_call",
    "</tool_call",
    "<|tool_call|>",
    "<function_call",
    "</function_call",
    "<function=",
    "\"tool_calls\":",
    "\"tool_calls\" :",
];

/// Returns a short description of the detected anomaly, or `None` when the
/// content looks like ordinary assistant prose.
pub(super) fn detect_text_tool_call(content: &str, tools: &[OpenAiTool]) -> Option<String> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(marker) = STRONG_MARKERS
        .iter()
        .find(|marker| lower.contains(**marker))
    {
        let named = tools
            .iter()
            .find(|tool| lower.contains(&tool.function.name.to_ascii_lowercase()))
            .map(|tool| tool.function.name.as_str());
        return Some(match named {
            Some(tool) => format!("tool-call marker {marker} named '{tool}' in message content"),
            None => format!("tool-call marker {marker} in message content"),
        });
    }
    for tool in tools {
        let name = tool.function.name.as_str();
        let lower_name = name.to_ascii_lowercase();
        let xml_open = format!("<{lower_name}>");
        let xml_close = format!("</{lower_name}>");
        if lower.contains(&xml_open) && lower.contains(&xml_close) {
            return Some(format!(
                "XML-like envelope for tool '{name}' in message content"
            ));
        }
    }
    if trimmed.starts_with('{')
        && trimmed.ends_with('}')
        && lower.contains("\"arguments\"")
        && lower.contains("\"name\"")
    {
        if let Some(tool) = tools
            .iter()
            .find(|tool| {
                lower.contains(&format!(
                    "\"{}\"",
                    tool.function.name.to_ascii_lowercase()
                ))
            })
        {
            return Some(format!(
                "JSON tool invocation for '{}' in message content",
                tool.function.name
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::detect_text_tool_call;
    use crate::openai_client::{OpenAiFunction, OpenAiTool};
    use serde_json::json;

    fn tools() -> Vec<OpenAiTool> {
        vec![
            OpenAiTool {
                tool_type: "function".to_string(),
                function: OpenAiFunction {
                    name: "scene_reconcile".to_string(),
                    description: None,
                    parameters: json!({"type": "object"}),
                },
            },
            OpenAiTool {
                tool_type: "function".to_string(),
                function: OpenAiFunction {
                    name: "game_trigger".to_string(),
                    description: None,
                    parameters: json!({"type": "object"}),
                },
            },
        ]
    }

    #[test]
    fn detects_vendor_markers_and_xml_envelopes() {
        let content = "]<]minimax[>[<item>0.7]<]minimax[>[</item>]<]minimax[>[<scale>... scene_reconcile";
        assert!(detect_text_tool_call(content, &tools()).is_some());
        let xml = "<scene_reconcile>{\"groups\":[]}</scene_reconcile>";
        assert!(detect_text_tool_call(xml, &tools()).is_some());
        let json_call = r#"{"name":"scene_reconcile","arguments":{"entities":[]}}"#;
        assert!(detect_text_tool_call(json_call, &tools()).is_some());
    }

    #[test]
    fn ignores_ordinary_prose_that_mentions_a_tool_name() {
        let prose = "I will call scene_reconcile next, after checking the scene digest.";
        assert!(detect_text_tool_call(prose, &tools()).is_none());
        assert!(detect_text_tool_call("The scene now has a finish line.", &tools()).is_none());
    }
}
