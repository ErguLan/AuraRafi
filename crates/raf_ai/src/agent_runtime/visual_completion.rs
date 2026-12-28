//! Revision-scoped visual acceptance for substantial modeling/world authoring.
//! A capture is evidence, never a claim that it was reviewed or passed.
use super::{AgentToolKind, AgentToolResult, ToolExecutionMode};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct VisualCompletion {
    required: bool,
    revision: Option<u64>,
    captures: BTreeMap<String, String>,
    passed: bool,
    /// The configured reviewer was unavailable for the current revision. The
    /// run may finish honestly as "built, visually unverified" instead of
    /// failing because no vision model is configured.
    reviewer_unavailable: bool,
    demands: u8,
}

pub(super) enum Decision {
    Ready,
    Demand(&'static str),
    /// The reviewer could not inspect the current captures. Completion is
    /// allowed with an explicit unverified warning.
    ReadyUnverified,
    Unverified,
}

impl VisualCompletion {
    pub(super) fn observe(
        &mut self,
        name: &str,
        args: &Value,
        kind: AgentToolKind,
        mode: ToolExecutionMode,
        result: &AgentToolResult,
    ) {
        if !result.ok || result.preview || mode != ToolExecutionMode::Apply {
            return;
        }
        let target = if name == "capabilities_call" {
            args.get("name")
                .or_else(|| args.get("command"))
                .and_then(Value::as_str)
                .unwrap_or(name)
        } else {
            name
        };
        let target = target.replace('.', "_");
        if kind == AgentToolKind::Mutation && result.changed {
            let substantial = matches!(
                target.as_str(),
                "mesh_generate"
                    | "mesh_bevel"
                    | "mesh_material"
                    | "scene_commit"
                    | "game_commit"
                    | "scene_build"
                    | "game_build"
                    | "scene_reconcile"
                    | "game_reconcile"
                    | "mesh_asset_place"
            ) || (target == "game_mesh"
                && args.get("action").and_then(Value::as_str) == Some("generate"));
            let affects_scene = target.starts_with("scene_")
                || target.starts_with("game_")
                || target.starts_with("mesh_")
                || target.starts_with("lighting_")
                || target.starts_with("light_");
            if substantial || (self.required && affects_scene) {
                self.required = true;
                self.revision = result.revision;
                self.captures.clear();
                self.passed = false;
                self.reviewer_unavailable = false;
            }
        }
        if !self.required || self.revision.is_none() || result.revision != self.revision {
            return;
        }
        if target == "viewport_capture" {
            if let Some(images) = result.data.get("visual_evidence").and_then(Value::as_array) {
                for image in images {
                    let Some(file) = image
                        .get("file")
                        .and_then(Value::as_str)
                        .filter(|p| p.ends_with(".png"))
                    else {
                        continue;
                    };
                    let view =
                        if args.get("preset").and_then(Value::as_str) == Some("contact_sheet") {
                            "contact_sheet"
                        } else {
                            args.get("view")
                                .and_then(Value::as_str)
                                .unwrap_or("current")
                        };
                    self.captures
                        .insert(file.replace('\\', "/"), view.to_string());
                }
            }
        }
        if target == "scene_visual_review"
            && matches!(
                result.data.get("status").and_then(Value::as_str),
                Some("unavailable" | "unstructured")
            )
        {
            self.reviewer_unavailable = true;
            self.passed = false;
            return;
        }
        if target == "scene_visual_review"
            && result.data.get("status").and_then(Value::as_str) == Some("reviewed")
        {
            if result.data.get("coverage").and_then(Value::as_str) == Some("partial") {
                self.passed = false;
                return;
            }
            let images = result.data.get("images").and_then(Value::as_array);
            let same_images = images.is_some_and(|images| {
                !images.is_empty()
                    && images.iter().all(|i| {
                        i.as_str()
                            .is_some_and(|s| self.captures.contains_key(&s.replace('\\', "/")))
                    })
            });
            let covered_views: BTreeSet<_> = images
                .into_iter()
                .flatten()
                .filter_map(|i| i.as_str())
                .filter_map(|s| self.captures.get(&s.replace('\\', "/")))
                .collect();
            let scores = result.data.get("scores").and_then(Value::as_object);
            let scores_valid = scores.is_some_and(|s| {
                ["composition", "scale", "lighting", "readability"]
                    .iter()
                    .all(|key| {
                        s.get(*key)
                            .and_then(Value::as_f64)
                            .is_some_and(|v| v.is_finite() && (1.0..=5.0).contains(&v))
                    })
            });
            let has_error = result
                .data
                .get("findings")
                .and_then(Value::as_array)
                .is_some_and(|a| {
                    a.iter()
                        .any(|f| f.get("severity").and_then(Value::as_str) == Some("error"))
                });
            self.passed = same_images
                && (covered_views
                    .iter()
                    .any(|view| view.as_str() == "contact_sheet")
                    || covered_views.len() >= 2)
                && scores_valid
                && !has_error
                && result.data.get("verdict").and_then(Value::as_str) == Some("pass");
        }
    }

    pub(super) fn completion(&mut self, current: Option<u64>) -> Decision {
        if !self.required {
            return Decision::Ready;
        }
        if current.is_some() && current != self.revision {
            self.passed = false;
            self.captures.clear();
            self.reviewer_unavailable = false;
            self.revision = current;
        }
        if self.passed {
            return Decision::Ready;
        }
        if self.reviewer_unavailable {
            return Decision::ReadyUnverified;
        }
        if self.demands >= 2 {
            return Decision::Unverified;
        }
        self.demands += 1;
        Decision::Demand("Visual acceptance gate: substantial modeling/world authoring changed the scene. Capture the CURRENT revision using viewport_capture preset=contact_sheet, or two distinct useful angles, then call scene_visual_review with those exact project capture paths. A screenshot alone does not prove quality. Repair needs_work/fail findings and recapture after the last change. Do not claim detailed/final/visually verified output without a structured passing review. If the reviewer is unavailable, preserve the work and report it as built but visually unverified.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn missing_review_is_not_success_after_demand_budget() {
        let mut gate = VisualCompletion::default();
        let mut result = AgentToolResult::success("created", json!({}));
        result.changed = true;
        result.revision = Some(7);
        gate.observe(
            "mesh_generate",
            &json!({}),
            AgentToolKind::Mutation,
            ToolExecutionMode::Apply,
            &result,
        );
        assert!(matches!(gate.completion(Some(7)), Decision::Demand(_)));
        assert!(matches!(gate.completion(Some(7)), Decision::Demand(_)));
        assert!(matches!(gate.completion(Some(7)), Decision::Unverified));
    }
    #[test]
    fn review_must_cover_current_captures_and_revision() {
        let mut gate = VisualCompletion::default();
        let mut mutation = AgentToolResult::success("created", json!({}));
        mutation.changed = true;
        mutation.revision = Some(9);
        gate.observe(
            "mesh_generate",
            &json!({}),
            AgentToolKind::Mutation,
            ToolExecutionMode::Apply,
            &mutation,
        );
        let mut capture = AgentToolResult::success(
            "capture",
            json!({"visual_evidence":[{"file":"evidence/current.png"}]}),
        );
        capture.revision = Some(9);
        gate.observe(
            "viewport_capture",
            &json!({"preset":"contact_sheet"}),
            AgentToolKind::Read,
            ToolExecutionMode::Apply,
            &capture,
        );
        let mut review = AgentToolResult::success(
            "review",
            json!({"status":"reviewed","verdict":"pass","images":["evidence/current.png"],"scores":{"composition":4,"scale":4,"lighting":4,"readability":4}}),
        );
        review.revision = Some(9);
        review.data["coverage"] = json!("partial");
        gate.observe(
            "scene_visual_review",
            &json!({}),
            AgentToolKind::Read,
            ToolExecutionMode::Apply,
            &review,
        );
        assert!(matches!(gate.completion(Some(9)), Decision::Demand(_)));
        review.data.as_object_mut().unwrap().remove("coverage");
        gate.observe(
            "scene_visual_review",
            &json!({}),
            AgentToolKind::Read,
            ToolExecutionMode::Apply,
            &review,
        );
        assert!(matches!(gate.completion(Some(9)), Decision::Ready));
        capture.data = json!({"visual_evidence":[{"file":"evidence/ordinary.png"}]});
        gate.observe(
            "viewport_capture",
            &json!({"view":"front"}),
            AgentToolKind::Read,
            ToolExecutionMode::Apply,
            &capture,
        );
        review.data["images"] = json!(["evidence/ordinary.png"]);
        gate.observe(
            "scene_visual_review",
            &json!({}),
            AgentToolKind::Read,
            ToolExecutionMode::Apply,
            &review,
        );
        assert!(!matches!(gate.completion(Some(9)), Decision::Ready));
        assert!(!matches!(gate.completion(Some(10)), Decision::Ready));
    }

    #[test]
    fn unavailable_reviewer_allows_honest_unverified_completion() {
        let mut gate = VisualCompletion::default();
        let mut mutation = AgentToolResult::success("created", json!({}));
        mutation.changed = true;
        mutation.revision = Some(12);
        gate.observe(
            "scene_reconcile",
            &json!({}),
            AgentToolKind::Mutation,
            ToolExecutionMode::Apply,
            &mutation,
        );
        let mut capture = AgentToolResult::success(
            "capture",
            json!({"visual_evidence":[{"file":"evidence/current.png"}]}),
        );
        capture.revision = Some(12);
        gate.observe(
            "viewport_capture",
            &json!({"preset":"contact_sheet"}),
            AgentToolKind::Read,
            ToolExecutionMode::Apply,
            &capture,
        );
        let mut unavailable = AgentToolResult::success(
            "review",
            json!({"status":"unavailable","images":["evidence/current.png"]}),
        );
        unavailable.revision = Some(12);
        unavailable.partial = true;
        gate.observe(
            "scene_visual_review",
            &json!({}),
            AgentToolKind::Read,
            ToolExecutionMode::Apply,
            &unavailable,
        );
        assert!(matches!(gate.completion(Some(12)), Decision::ReadyUnverified));
    }
}
