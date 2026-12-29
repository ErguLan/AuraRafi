//! One-shot cinematic scene assembly: terrain recipe, atmosphere, particles,
//! camera and an optional detail kit.
use serde_json::json;
use std::collections::BTreeMap;

use super::*;

fn parsed(name: &str, params: Value) -> ParsedCommand {
    let args = params
        .as_object()
        .map(|object| {
            object
                .iter()
                .map(|(key, value)| {
                    (
                        key.clone(),
                        value
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| value.to_string()),
                    )
                })
                .collect::<BTreeMap<_, _>>()
        })
        .unwrap_or_default();
    ParsedCommand {
        raw: format!("/{name}"),
        name: name.to_string(),
        args,
        positional: Vec::new(),
        structured_args: Some(params),
    }
}

fn require_ok(output: CommandOutput, label: &str) -> Result<CommandOutput, String> {
    if output.level == crate::commands::CommandLevel::Error {
        Err(output
            .lines
            .first()
            .cloned()
            .unwrap_or_else(|| format!("{label} failed")))
    } else {
        Ok(output)
    }
}

pub(super) fn execute(command: &ParsedCommand, ctx: &mut GameCommandContext<'_>) -> CommandOutput {
    let result = (|| -> Result<CommandOutput, String> {
        let preset = command
            .arg("preset")
            .unwrap_or("canyon")
            .trim()
            .to_ascii_lowercase();
        let recipe = match preset.as_str() {
            "valley" | "canyon" => "valley",
            "mountains" | "alpine" => "mountains",
            "hills" => "hills",
            other => {
                return Err(format!(
                    "Unknown cinematic preset '{other}'; use canyon, valley, mountains or hills."
                ))
            }
        };
        let include_vehicle = command
            .arg("vehicle")
            .map(|value| !matches!(value, "0" | "false" | "off"))
            .unwrap_or(true);
        let root = super::world::active_project_root();
        let terrain = crate::commands::terrain::execute_with_scene(
            &parsed(
                "terrain.recipe",
                json!({"action":"apply","recipe":recipe,"bake":true}),
            ),
            root.as_deref(),
            ctx.scene,
        );
        let terrain = require_ok(terrain, "terrain.recipe")?;
        let lighting = crate::commands::lighting::execute(
            &parsed(
                "lighting.set",
                json!({"shadows.enabled":true,"sky.mode":"clear"}),
            ),
            ctx.scene,
        );
        let _ = require_ok(lighting, "lighting.set");
        let dust = super::particles::execute(
            &parsed(
                "particles.generate",
                json!({"name":"cinematic_dust","template":"dust"}),
            ),
            ctx,
            false,
        )?;
        let dust_path = dust
            .json
            .get("asset_path")
            .or_else(|| dust.json.get("path"))
            .and_then(Value::as_str)
            .unwrap_or("particles/cinematic_dust.rafparticle")
            .to_string();
        let _ = super::particles::execute(
            &parsed(
                "particles.attach",
                json!({"asset": dust_path, "name":"CinematicDust","position":[0.0,1.4,0.0]}),
            ),
            ctx,
            false,
        );
        let mut operations = Vec::new();
        if include_vehicle {
            operations.push(json!({
                "op":"place",
                "kit":"vehicle.pickup",
                "name":"HeroPickup",
                "transform":{"position":[0.0,1.2,0.0]}
            }));
        }
        operations.push(json!({
            "op":"place",
            "kit":"rail.carriage",
            "name":"HeroCarriage",
            "transform":{"position":[8.0,1.2,-6.0]}
        }));
        let plan = require_ok(
            super::world::execute_plan(
                &parsed(
                    "game.plan",
                    json!({
                        "mode":"build",
                        "design_profile":"outdoor",
                        "operations": operations
                    }),
                ),
                ctx,
            ),
            "game.plan",
        )?;
        let plan_id = plan
            .json
            .get("plan_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "Cinematic plan did not return a plan_id.".to_string())?
            .to_string();
        let committed = require_ok(
            super::world::execute_commit(&parsed("game.commit", json!({"plan_id": plan_id})), ctx),
            "game.commit",
        )?;
        let camera = ctx.scene.add_root("CinematicCamera");
        if let Some(node) = ctx.scene.get_mut(camera) {
            node.position = glam::Vec3::new(6.5, 3.4, 9.0);
            node.rotation = glam::Vec3::new(-12.0, 32.0, 0.0);
            node.game_camera = Some(raf_core::runtime_config::GameCamera::default());
        }
        Ok(CommandOutput::changed(
            format!("Cinematic scene {preset}"),
            vec![
                format!("terrain_recipe: {recipe}"),
                "camera: CinematicCamera".into(),
                format!("vehicle: {include_vehicle}"),
            ],
            json!({
                "ok": true,
                "preset": preset,
                "terrain_recipe": recipe,
                "terrain": terrain.json,
                "plan_id": plan_id,
                "commit": committed.json,
            }),
        ))
    })();
    result.unwrap_or_else(|error| CommandOutput::error("scene.cinematic", error))
}
