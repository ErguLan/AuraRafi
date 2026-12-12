//! Region operation boundary for the Terrain workspace.
//!
//! The region commands own the region model: bounds, pages, layer stacks and
//! the shared-page bookkeeping of split, merge, resize and move. The editor
//! only builds the request and reports the confirmed result.

use raf_core::terrain::TerrainRegionBounds;
use serde_json::{json, Value};

use crate::commands::output::CommandOutput;
use crate::native_editor_runtime::NativeEditorRuntime;

/// Region operations offered by the Terrain Region section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerrainRegionOperation {
    Create,
    Split,
    Merge,
    Resize,
    Move,
}

impl TerrainRegionOperation {
    pub const fn command(self) -> &'static str {
        match self {
            Self::Create => "terrain.region.create",
            Self::Split => "terrain.region.split",
            Self::Merge => "terrain.region.merge",
            Self::Resize => "terrain.region.resize",
            Self::Move => "terrain.region.move",
        }
    }
}

/// One region request authored by the editor.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainRegionRequest {
    pub operation: TerrainRegionOperation,
    pub bounds: TerrainRegionBounds,
    /// Captured terrain-local polygon/lasso points for a split.
    pub points: Option<Vec<[f32; 2]>>,
    /// True when the captured shape follows a freehand lasso.
    pub lasso: bool,
    /// Region the operation acts on.
    pub region: Option<String>,
    /// Region that receives the merged pages.
    pub target: Option<String>,
    /// Name used when a region is created.
    pub name: String,
}

impl TerrainRegionRequest {
    pub fn new(operation: TerrainRegionOperation) -> Self {
        Self {
            operation,
            bounds: TerrainRegionBounds::default(),
            points: None,
            lasso: false,
            region: None,
            target: None,
            name: "Terrain Region".to_string(),
        }
    }

    /// Builds the structured command arguments for this request.
    pub fn arguments(&self) -> Value {
        let mut args = json!({});
        let bounds = json!([
            self.bounds.min_x,
            self.bounds.min_z,
            self.bounds.max_x,
            self.bounds.max_z
        ]);
        match self.operation {
            TerrainRegionOperation::Create => {
                args["name"] = json!(self.name);
                args["bounds"] = bounds;
            }
            TerrainRegionOperation::Split => {
                if let Some(region) = self.region.as_ref() {
                    args["region"] = json!(region);
                }
                if let Some(points) = self.points.as_ref().filter(|points| !points.is_empty()) {
                    args["points"] = json!(points);
                    if self.lasso {
                        args["mode"] = json!("lasso");
                    }
                } else {
                    args["at"] =
                        json!(self.bounds.min_x + (self.bounds.max_x - self.bounds.min_x) * 0.5);
                }
            }
            TerrainRegionOperation::Merge => {
                if let Some(target) = self.target.as_ref() {
                    args["region"] = json!(target);
                }
                args["sources"] = json!(self
                    .region
                    .clone()
                    .map(|source| vec![source])
                    .unwrap_or_default());
            }
            TerrainRegionOperation::Resize => {
                if let Some(region) = self.region.as_ref() {
                    args["region"] = json!(region);
                }
                args["bounds"] = bounds;
            }
            TerrainRegionOperation::Move => {
                if let Some(region) = self.region.as_ref() {
                    args["region"] = json!(region);
                }
                args["dx"] = json!(self.bounds.min_x);
                args["dz"] = json!(self.bounds.min_z);
            }
        }
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_with_points_sends_a_polyline_and_lasso_flag() {
        let mut request = TerrainRegionRequest::new(TerrainRegionOperation::Split);
        request.points = Some(vec![[1.0, 2.0], [3.0, 2.0], [3.0, 4.0]]);
        request.lasso = true;
        let args = request.arguments();
        assert_eq!(
            args["points"].as_array().map(|points| points.len()),
            Some(3)
        );
        assert_eq!(args["mode"].as_str(), Some("lasso"));
        assert!(args.get("at").is_none());
    }

    #[test]
    fn split_without_points_keeps_the_rectangle_midpoint() {
        let mut request = TerrainRegionRequest::new(TerrainRegionOperation::Split);
        request.bounds = TerrainRegionBounds::new(0.0, 0.0, 32.0, 16.0);
        let args = request.arguments();
        assert_eq!(args["at"].as_f64(), Some(16.0));
        assert!(args.get("points").is_none());
    }
}

/// Executes one region request and records the scene change for undo.
pub fn apply_region_request(
    runtime: &mut NativeEditorRuntime,
    scene: &mut raf_core::scene::SceneGraph,
    project_root: &std::path::Path,
    request: &TerrainRegionRequest,
) -> CommandOutput {
    let command = crate::commands::ParsedCommand {
        raw: format!("/{}", request.operation.command()),
        name: request.operation.command().to_string(),
        args: std::collections::BTreeMap::new(),
        positional: Vec::new(),
        structured_args: Some(request.arguments()),
    };
    let before = scene.clone();
    let output = crate::commands::terrain::execute_with_scene(&command, Some(project_root), scene);
    if output.level == crate::commands::CommandLevel::Error {
        if let Some(error) = output
            .json
            .get("error")
            .and_then(|error| error.get("message"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| output.lines.first().cloned())
        {
            runtime.terrain_mut().set_error(error);
        }
        return output;
    }
    if output.json.get("scene_changed").and_then(Value::as_bool) == Some(true) {
        runtime.record_scene_change(before, scene);
    }
    runtime.terrain_mut().clear_error();
    let _ = runtime.terrain_mut().refresh();
    runtime.game_viewport_mut().invalidate_terrain_preview();
    runtime.request_canvas_frame();
    output
}
