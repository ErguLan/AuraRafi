//! Command result line filtering shared by Agent, CLI and MCP.
//!
//! Structured data is lossless: the harness never silently truncates arrays,
//! strings or fields. Only human-readable duplicate console lines are filtered.

use super::scene::display_name;
use serde_json::Value;

/// Returns complete structured command data. Kept as a compatibility name for
/// callers that historically expected a compacted projection; there is no
/// local ceiling or field dropping here.
pub fn compact_result_data(value: &Value) -> Value {
    value.clone()
}

/// Keep human/model-facing command lines useful without repeating renderer
/// dumps that already live in structured data. The full response remains
/// available to machine callers that explicitly request raw details.
pub fn compact_result_lines(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .filter(|line| {
            let normalized = line.trim().to_ascii_lowercase();
            !normalized.is_empty()
                && normalized != "command executed:"
                && !normalized.starts_with("json: {")
                && !normalized.starts_with("local_vertex")
                && !normalized.starts_with("vertex_")
                && !normalized.starts_with("mesh_indices")
                && !normalized.starts_with("mesh_vertices")
                && !normalized.starts_with("index_")
                && !normalized.starts_with("bounds_min")
                && !normalized.starts_with("bounds_max")
        })
        .map(|line| display_name(line))
        .collect()
}
