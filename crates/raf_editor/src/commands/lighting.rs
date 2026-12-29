//! World environment authoring shared by native UI, Console, Agent, CLI and MCP.
use super::{CommandOutput, ParsedCommand};
use raf_core::{
    environment::{EnvironmentPropertyKind, EnvironmentSettings, ENVIRONMENT_PROPERTIES},
    scene::SceneGraph,
};
use serde_json::{json, Map, Value};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct WindSampleQuery {
    position: [f32; 3],
    #[serde(default)]
    seconds: f32,
}
pub fn execute(command: &ParsedCommand, scene: &mut SceneGraph) -> CommandOutput {
    match execute_inner(command, scene) {
        Ok(output) => output,
        Err(error) => CommandOutput::error(&command.name, error),
    }
}
fn execute_inner(command: &ParsedCommand, scene: &mut SceneGraph) -> Result<CommandOutput, String> {
    let before = scene.environment().clone();
    let looks = raf_core::environment::environment_presets();
    let preset = command.arg("preset").map(|id| {
        looks.iter().find(|look| look.id == id).ok_or_else(|| format!("Unknown lighting preset {id}"))
    }).transpose()?;
    if command.name == "lighting.inspect" {
        let properties: Vec<_> = ENVIRONMENT_PROPERTIES
            .iter()
            .map(|p| {
                let kind = match p.kind {
                    EnvironmentPropertyKind::Bool => json!({"type":"boolean"}),
                    EnvironmentPropertyKind::Number { min, max, .. } => {
                        json!({"type":"number","min":min,"max":max})
                    }
                    EnvironmentPropertyKind::Color => {
                        json!({"type":"color","format":"[r,g,b] sRGB bytes"})
                    }
                    EnvironmentPropertyKind::Choice(choices) => {
                        json!({"type":"string","enum":choices})
                    }
                };
                json!({"property":p.path,"schema":kind})
            })
            .collect();
        let mut data = json!({"environment":before,"properties":properties,"scope":"world","technologies":["optimized_current","optimized_improved"],"shadows_supported":true,"shadow_resolutions":[256,512,1024],"shadow_cpu_max_resolution":256,"shadow_transparent_casters":false,"shadow_soft_filter_taps":{"optimized_current":4,"optimized_improved":9},"optimized_filter":{"samples":7,"flat_samples":5,"extra_rgba8_targets":1,"extra_hdr_targets":0,"budget_denial":"skip_filter_and_report"}});
        data["optional_effects"] = json!({
            "temporal": {"backends":["vulkan","dx12"],"requires_hdr":true,"history_limit_bytes":67108864,
                "bytes_per_pixel":16,"metering_bytes":16,"reprojection":"camera_depth"},
            "planar_reflections":{"backends":["vulkan","dx12"],"plane_y":"reflection_height","steps":12},
            "ssao":{"backends":["vulkan","dx12"],"requires":"hdr_depth","samples":8},
            "screen_gi":{"backends":["vulkan","dx12"],"requires":"hdr_depth","source":"visible_radiance"},
            "volumetric_fog":{"backends":["vulkan","dx12"],"requires":"hdr_depth","steps":6},
            "auto_exposure":{"requires":"temporal","meter_samples":48},
            "local_shadows":{"property":"casts_shadows","spot_capacity":16,"point_capacity":4,"shared_tiles":16,"tile_side":512,"atlas_side":2048},
            "near_cascade":{"backend":"vulkan","solar_tiles":2},
            "thin_glass":{"requires":"sky_reflections","alpha_mode":"blend","roughness_below":0.3,"metallic_below":0.1}
        });
        data["presets"] = json!(looks.iter().map(|look| &look.id).collect::<Vec<_>>());
        if let Some(look) = preset {
            data["preview"] = json!({"preset":look.id, "patch":look.patch, "after":before.patched(&look.patch)?});
        }
        let sample = if let Some(value) = command.structured_arg("wind_sample") {
            Some(serde_json::from_value::<WindSampleQuery>(value.clone()))
        } else {
            command
                .arg("wind_sample")
                .map(serde_json::from_str::<WindSampleQuery>)
        };
        if let Some(query) = sample {
            let query = query.map_err(|error| format!("Invalid wind_sample: {error}"))?;
            let position = glam::Vec3::from_array(query.position);
            if !position.is_finite() || !query.seconds.is_finite() || query.seconds < 0.0 {
                return Err(
                    "Wind sample requires a finite position and non-negative simulation time."
                        .into(),
                );
            }
            data["wind_sample"] = json!({
                "source": "authored",
                "position": query.position,
                "seconds": query.seconds,
                "velocity_mps": before.wind.velocity_at(position, f64::from(query.seconds)).to_array(),
            });
        }
        return Ok(CommandOutput::info("Lighting", vec!["World environment. Sun angles use radians; wind uses degrees and meters per second. One directional shadow map; GPU 256/512/1024, CPU capped at 256. Hard: one comparison; Soft: four in optimized_current, nine in optimized_improved. Shadow distance/bias use world units. Improved adds an optional budget-admitted directional scene filter (5–7 samples), not FXAA/MSAA.".into()], data));
    }
    let next = match command.name.as_str() {
        "lighting.set" => {
            let patch = if let Some(look) = preset {
                if ["property", "value", "patch"].iter().any(|k| command.arg(k).is_some() || command.structured_arg(k).is_some()) {
                    return Err("Use preset or an explicit lighting patch".into());
                }
                look.patch.clone()
            } else if let Some(patch) = command.structured_arg("patch") {
                patch
                    .as_object()
                    .cloned()
                    .ok_or("patch must be an object")?
            } else if let Some(patch) = command.arg("patch") {
                serde_json::from_str::<Map<String, Value>>(patch)
                    .map_err(|e| format!("Invalid patch JSON: {e}"))?
            } else {
                let path = command.arg("property").ok_or("Missing property or patch")?;
                let value = command
                    .structured_arg("value")
                    .cloned()
                    .or_else(|| {
                        command
                            .arg("value")
                            .and_then(|v| serde_json::from_str(v).ok())
                    })
                    .ok_or(
                        "value must be valid JSON: number, boolean, quoted choice, or [r,g,b]",
                    )?;
                Map::from_iter([(path.to_string(), value)])
            };
            before.patched(&patch)?
        }
        "lighting.reset" => {
            let defaults = EnvironmentSettings::default();
            if let Some(path) = command.arg("property") {
                before.patched(&Map::from_iter([(
                    path.to_string(),
                    defaults.get_property(path)?,
                )]))?
            } else {
                EnvironmentSettings {
                    wind: before.wind,
                    ..defaults
                }
            }
        }
        _ => return Err(format!("Unknown lighting command: {}", command.name)),
    };
    let changed = scene.set_environment(next.clone());
    let mut output = CommandOutput::info(
        &command.name,
        vec![if changed {
            "World lighting updated."
        } else {
            "Lighting unchanged."
        }
        .into()],
        json!({"before":before,"after":next,"scope":"world","shadows_supported":true}),
    );
    output.changed = changed;
    Ok(output)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{parse_console_input, ParsedInput};
    #[test]
    fn lighting_presets_preview_and_apply_without_touching_geometry() {
        let mut scene=SceneGraph::new();
        let original=scene.environment().clone();
        let geometry=scene.geometry_revision();
        let run=|scene:&mut SceneGraph, text:&str| {
            let ParsedInput::Command(cmd)=parse_console_input(text).unwrap() else {panic!()};
            execute(&cmd,scene)
        };
        let preview=run(&mut scene,"/lighting.inspect preset=commercial_interior");
        assert_eq!(scene.environment(), &original);
        assert!(run(&mut scene,"/lighting.set preset=commercial_interior").changed);
        assert_eq!(preview.json["preview"]["after"],json!(scene.environment()));
        assert!(scene.environment().filmic);
        assert_eq!(geometry,scene.geometry_revision());
        assert!(!run(&mut scene,"/lighting.set preset=missing").changed);
    }

    #[test]
    fn lighting_commands_are_atomic_persistent_and_do_not_touch_geometry() {
        let mut scene = SceneGraph::new();
        let geometry = scene.geometry_revision();
        let ParsedInput::Command(cmd) =
            parse_console_input("/lighting.set patch='{\"mode\":\"scene\",\"sun.intensity\":1.5,\"shadows.enabled\":true,\"shadows.resolution\":512}'")
                .unwrap()
        else {
            panic!()
        };
        assert!(execute(&cmd, &mut scene).changed);
        assert_eq!(scene.geometry_revision(), geometry);
        let roundtrip: SceneGraph = ron::from_str(&ron::to_string(&scene).unwrap()).unwrap();
        assert_eq!(scene.environment(), roundtrip.environment());
        let before = scene.environment().clone();
        let ParsedInput::Command(cmd) = parse_console_input(
            "/lighting.set patch='{\"sun.enabled\":false,\"sun.intensity\":-1}'",
        )
        .unwrap() else {
            panic!()
        };
        assert!(!execute(&cmd, &mut scene).changed);
        assert_eq!(scene.environment(), &before);
    }
    #[test]
    fn lighting_gateway_preview_confirm_diff_and_history_are_real() {
        use crate::commands::gateway::{CommandGateway, ParsedCommandExecutor};
        use raf_core::{CommandEndpoint, CommandSource, EngineCommandRequest};
        struct Executor {
            scene: SceneGraph,
        }
        impl ParsedCommandExecutor for Executor {
            fn execute_parsed(&mut self, c: &ParsedCommand) -> CommandOutput {
                execute(c, &mut self.scene)
            }
            fn preview_parsed(&mut self, c: &ParsedCommand) -> CommandOutput {
                execute(c, &mut self.scene.clone())
            }
        }
        let before = SceneGraph::new();
        let mut gateway = CommandGateway::new(Executor {
            scene: before.clone(),
        });
        let mut request = EngineCommandRequest::new(
            "lighting.set",
            json!({"patch":{"mode":"scene"}}),
            CommandSource::Mcp,
        );
        assert!(!gateway.execute(request.clone()).ok);
        request.dry_run = true;
        assert!(gateway.execute(request.clone()).ok);
        assert_eq!(gateway.executor.scene.environment(), before.environment());
        request.dry_run = false;
        request.confirm = true;
        let response = gateway.execute(request);
        assert!(response.ok && response.changed);
        let diff = raf_core::agent_context::scene_diff(
            &raf_core::agent_context::scene_fingerprint(&before),
            &raf_core::agent_context::scene_fingerprint(&gateway.executor.scene),
        )
        .unwrap();
        assert_eq!(diff["environment_changed"], json!(true));
        assert_eq!(diff["created"], json!([]));
        let mut history = crate::scene_history::SceneHistory::default();
        history.record_if_changed(before.clone(), &gateway.executor.scene);
        assert!(history.undo(&mut gateway.executor.scene));
        assert_eq!(gateway.executor.scene.environment(), before.environment());
        assert!(history.redo(&mut gateway.executor.scene));
        assert_ne!(gateway.executor.scene.environment(), before.environment());
    }
}
