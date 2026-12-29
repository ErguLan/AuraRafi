//! Proximity interaction configuration commands.

use super::query::*;
use super::*;

fn set_text(node: &mut SceneNode, key: &str, value: &str) {
    node.set_variable(
        key,
        raf_core::scene::VariableValue::Text(value.to_ascii_lowercase()),
    );
}

/// The player that owns the focus, or the selected node when it is a player.
fn player_node(ctx: &GameCommandContext<'_>) -> Option<SceneNodeId> {
    let selected = ctx
        .selection
        .selected_node
        .filter(|id| ctx.scene.is_valid_node(*id));
    if let Some(id) = selected {
        let is_player = ctx.scene.get(id).is_some_and(|node| {
            matches!(
                node.get_variable("starter_player"),
                Some(raf_core::scene::VariableValue::Bool(true))
            )
        });
        if is_player {
            return Some(id);
        }
    }
    ctx.scene
        .iter()
        .find(|(_, node)| {
            matches!(
                node.get_variable("starter_player"),
                Some(raf_core::scene::VariableValue::Bool(true))
            )
        })
        .map(|(id, _)| id)
}

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 16
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == ':' || c == '_' || c == '-')
}

pub(super) fn configure_interaction(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> CommandOutput {
    let result = (|| -> Result<CommandOutput, String> {
        let mode = text_argument(command, "mode");
        let max = command.arg("max").map(|raw| {
            raw.trim()
                .parse::<f32>()
                .map_err(|_| "max must be a number between 1 and 8.".to_string())
        });
        let extra_keys = text_argument(command, "extra_keys");
        let key = text_argument(command, "key");
        let extra_key = text_argument(command, "extra_key");
        if mode.is_none()
            && max.is_none()
            && extra_keys.is_none()
            && key.is_none()
            && extra_key.is_none()
        {
            return Err(
                "Provide mode, max, extra_keys, key or extra_key to configure interaction.".into(),
            );
        }
        let mut changed = Vec::new();
        let mut player_changed = false;
        if mode.is_some() || max.is_some() || extra_keys.is_some() {
            let id = player_node(ctx).ok_or("No player node owns the proximity interaction.")?;
            let node = ctx
                .scene
                .get_mut(id)
                .ok_or("The player node is no longer live.")?;
            if let Some(mode) = mode {
                let mode = mode.trim().to_ascii_lowercase();
                if mode != "focus" && mode != "all" {
                    return Err("mode must be focus or all.".into());
                }
                set_text(node, "interaction_mode", &mode);
                changed.push(format!("interaction_mode: {mode}"));
            }
            if let Some(max) = max {
                let max = max?;
                if !(1.0..=8.0).contains(&max) {
                    return Err("max must be between 1 and 8.".into());
                }
                node.set_variable(
                    "interaction_max",
                    raf_core::scene::VariableValue::Number(max),
                );
                changed.push(format!("interaction_max: {}", max as u32));
            }
            if let Some(keys) = extra_keys {
                let entries: Vec<String> = keys
                    .split(',')
                    .map(|key| key.trim().to_ascii_lowercase())
                    .filter(|key| !key.is_empty())
                    .collect();
                if entries.is_empty() || entries.len() > 8 {
                    return Err("extra_keys must list between 1 and 8 keys.".into());
                }
                if entries.iter().any(|key| !valid_key(key)) {
                    return Err("extra_keys accepts short key names only.".into());
                }
                set_text(node, "interaction_extra_keys", &entries.join(","));
                changed.push(format!("interaction_extra_keys: {}", entries.join(",")));
            }
            player_changed = true;
        }
        let mut target_changed = false;
        if key.is_some() || extra_key.is_some() {
            let target =
                resolve_target(command, ctx.scene, ctx.selection).ok_or("Target not found.")?;
            let node = ctx.scene.get_mut(target).ok_or("Target not found.")?;
            if let Some(key) = key {
                let key = key.trim().to_ascii_lowercase();
                if !valid_key(&key) {
                    return Err("key accepts short key names only.".into());
                }
                set_text(node, "key", &key);
                changed.push(format!("key: {key}"));
            }
            if let Some(extra_key) = extra_key {
                let extra_key = extra_key.trim().to_ascii_lowercase();
                if !valid_key(&extra_key) {
                    return Err("extra_key accepts short key names only.".into());
                }
                set_text(node, "extra_key", &extra_key);
                changed.push(format!("extra_key: {extra_key}"));
            }
            target_changed = true;
        }
        if !changed.is_empty() {
            return Ok(CommandOutput::changed(
                "Interaction configured",
                changed,
                serde_json::json!({"player": player_changed, "target": target_changed}),
            ));
        }
        Ok(CommandOutput::info(
            "Interaction configuration",
            vec!["Nothing changed.".into()],
            serde_json::json!({}),
        ))
    })();
    result.unwrap_or_else(|error| CommandOutput::error("Interaction", error))
}
