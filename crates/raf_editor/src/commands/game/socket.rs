//! Named assembly sockets stored on scene nodes as authored variables.
use super::query::resolve_target;
use super::*;
use raf_core::scene::VariableValue;
use serde_json::json;

fn socket_key(name: &str) -> String {
    format!("socket.{name}")
}

fn required_target(
    command: &ParsedCommand,
    ctx: &GameCommandContext<'_>,
) -> Result<SceneNodeId, String> {
    resolve_target(command, ctx.scene, ctx.selection)
        .ok_or_else(|| "Socket command requires a live target.".to_string())
}

pub(super) fn execute(command: &ParsedCommand, ctx: &mut GameCommandContext<'_>) -> CommandOutput {
    let result = (|| -> Result<CommandOutput, String> {
        match command.name.as_str() {
            "assembly.socket.list" => {
                let id = required_target(command, ctx)?;
                let node = ctx.scene.get(id).ok_or("Socket target disappeared.")?;
                let sockets: Vec<_> = node
                    .variables
                    .iter()
                    .filter(|variable| variable.name.starts_with("socket."))
                    .map(|variable| {
                        json!({
                            "name": variable.name.trim_start_matches("socket."),
                            "value": variable.value,
                        })
                    })
                    .collect();
                Ok(CommandOutput::info(
                    format!("Sockets {}", node.name),
                    vec![format!("count: {}", sockets.len())],
                    json!({"ok": true, "target": node.name, "sockets": sockets}),
                ))
            }
            "assembly.socket.set" => {
                let id = required_target(command, ctx)?;
                let name = command
                    .arg("name")
                    .ok_or_else(|| "name is required.".to_string())?
                    .trim()
                    .to_string();
                if name.is_empty() {
                    return Err("Socket name must not be empty.".into());
                }
                let position = command.arg("position").unwrap_or("[0,0,0]");
                let rotation = command.arg("rotation_deg").unwrap_or("[0,0,0]");
                let payload = format!("{{\"position\":{position},\"rotation_deg\":{rotation}}}");
                let node = ctx.scene.get_mut(id).ok_or("Socket target disappeared.")?;
                node.set_variable(&socket_key(&name), VariableValue::Text(payload.clone()));
                Ok(CommandOutput::changed(
                    format!("Socket {name} set on {}", node.name),
                    vec![payload],
                    json!({"ok": true, "target": node.name, "socket": name}),
                ))
            }
            "assembly.socket.attach" => {
                let parent = command
                    .arg("parent")
                    .ok_or_else(|| "parent is required.".to_string())?;
                let child = command
                    .arg("child")
                    .or_else(|| command.arg("target"))
                    .ok_or_else(|| "child is required.".to_string())?;
                let socket = command
                    .arg("socket")
                    .ok_or_else(|| "socket is required.".to_string())?;
                let parent_id = resolve_agent_target(ctx.scene, parent)
                    .ok_or_else(|| format!("Invalid parent: {parent}"))?;
                let child_id = resolve_agent_target(ctx.scene, child)
                    .ok_or_else(|| format!("Invalid child: {child}"))?;
                let payload = ctx
                    .scene
                    .get(parent_id)
                    .and_then(|node| node.get_variable(&socket_key(socket)))
                    .and_then(|value| match value {
                        VariableValue::Text(text) => Some(text.clone()),
                        _ => None,
                    })
                    .ok_or_else(|| format!("Parent has no socket '{socket}'."))?;
                let parsed: Value = serde_json::from_str(&payload)
                    .map_err(|error| format!("Socket payload is invalid: {error}"))?;
                let position = parsed
                    .get("position")
                    .cloned()
                    .unwrap_or(json!([0.0, 0.0, 0.0]));
                if !ctx.scene.reparent_node(child_id, Some(parent_id)) {
                    return Err("Socket attach could not reparent the child.".into());
                }
                if let Some(node) = ctx.scene.get_mut(child_id) {
                    if let Some(values) = position.as_array() {
                        if values.len() == 3 {
                            node.position = glam::Vec3::new(
                                values[0].as_f64().unwrap_or(0.0) as f32,
                                values[1].as_f64().unwrap_or(0.0) as f32,
                                values[2].as_f64().unwrap_or(0.0) as f32,
                            );
                        }
                    }
                }
                Ok(CommandOutput::changed(
                    format!("Attached {child} to {parent}.{socket}"),
                    Vec::new(),
                    json!({"ok": true, "parent": parent, "child": child, "socket": socket}),
                ))
            }
            other => Err(format!("Unknown socket command '{other}'.")),
        }
    })();
    result.unwrap_or_else(|error| CommandOutput::error(&command.name, error))
}

pub(super) fn is_socket_command(name: &str) -> bool {
    matches!(
        name,
        "assembly.socket.list" | "assembly.socket.set" | "assembly.socket.attach"
    )
}
